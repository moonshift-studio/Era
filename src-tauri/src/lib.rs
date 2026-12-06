mod audio_meter;
mod formats;
mod library;
mod settings;
mod thumbnail;
mod updates;
mod video_surface;
mod window_frame;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use glass_ui::{commands as glass_commands, MenuGlassManager};
use liquid_glass::install_activation_subclass;
use media_playback_engine::{
    audio::CpalAudioOutputConfig,
    core::{MediaTime, StreamKind},
    demuxer::{MediaSource, StreamSelection},
    engine::{EngineBuilder, EngineRuntime, PipelineBackends, PlaybackState},
    events::{MediaInfo, PlaybackEvent},
    renderer::LatestFrameRenderer,
};
use formats::MediaKind;
use library::{Playlist, PlaylistView, Profile, ProfileStore, TrackSig};
use serde::Serialize;
use settings::{Settings, SettingsStore, SubtitleStyle};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    sync::Arc,
    sync::Mutex,
    time::Duration,
};
use tauri::{
    App, AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use video_surface::{FrameFeed, VideoSurface};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::WindowsAndMessaging::{
        GetClientRect, GetCursorPos, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow,
    },
};

const CONTROL_WINDOW_LABEL: &str = "controls";
const SUBTITLE_WINDOW_LABEL: &str = "subtitles";
const QUICK_MENU_WINDOW_LABEL: &str = "quickmenu";
const NOTIFY_WINDOW_LABEL: &str = "notifications";
const PREVIEW_WINDOW_LABEL: &str = "preview";
const PREVIEW_CSS_WIDTH: f64 = 200.0;
const PREVIEW_LABEL_HEIGHT: f64 = 26.0;
const PREVIEW_GAP: f64 = 12.0;
struct PreviewState(Mutex<Option<thumbnail::Thumbnailer>>);
/// Screen-space slider bounds (left, top, right, bottom); the preview hides
/// when the cursor leaves them, even if the page never reports a pointer leave.
static PREVIEW_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PREVIEW_ZONE: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

fn spawn_preview_watchdog(app_handle: AppHandle) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(50));
        let Some((left, top, right, bottom)) = PREVIEW_ZONE.lock().ok().and_then(|zone| *zone)
        else {
            continue;
        };
        let mut cursor = POINT::default();
        let (outside, dragging) = unsafe {
            (
                GetCursorPos(&mut cursor).is_ok()
                    && (cursor.x < left || cursor.x > right || cursor.y < top || cursor.y > bottom),
                (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0,
            )
        };
        if outside && !dragging {
            if let Ok(mut zone) = PREVIEW_ZONE.lock() {
                *zone = None;
            }
            PREVIEW_EPOCH.fetch_add(1, Ordering::SeqCst);
            if let Some(hwnd) = app_handle
                .get_webview_window(PREVIEW_WINDOW_LABEL)
                .and_then(|window| window.hwnd().ok())
            {
                unsafe {
                    let _ = ShowWindow(HWND(hwnd.0 as *mut _), SW_HIDE);
                }
            }
        }
    });
}
const NOTIFY_WIDTH: f64 = 360.0;
const NOTIFY_HEIGHT: f64 = 260.0;
const NOTIFY_MARGIN: f64 = 16.0;
const QUICK_MENU_GAP: f64 = 10.0;
/// Transparent margin around the menu panel so its shadow isn't clipped.
const QUICK_MENU_PAD: f64 = 0.0;
static QUICK_MENU_OPEN: AtomicBool = AtomicBool::new(false);
static QUICK_MENU_ANCHOR: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));
static QUICK_MENU_KIND: Mutex<String> = Mutex::new(String::new());
static QUICK_MENU_LAST_HIDE: Mutex<Option<(std::time::Instant, String)>> = Mutex::new(None);
const CONTROL_WIDTH: f64 = 900.0;
const CONTROL_HEIGHT: f64 = 52.0;
const CONTROL_BOTTOM: f64 = 24.0;
const SETTINGS_WINDOW_LABEL: &str = "settings";
const CONTROL_SIDE_GUTTER: f64 = 24.0;

struct PlayerState {
    runtime: Mutex<EngineRuntime>,
    feed: FrameFeed,
}

struct ControlsWindowInitLock(Mutex<()>);

#[derive(Clone, Serialize)]
struct PlayerTime {
    position: f64,
    duration: f64,
}

impl PlayerState {
    fn new() -> Result<Self, String> {
        let feed = FrameFeed::default();
        let renderer = || {
            let signal = feed.signal.clone();
            Box::new(LatestFrameRenderer::with_slot(
                feed.slot.clone(),
                move || signal.wake(),
            ))
        };
        let runtime = match EngineBuilder::new()
            .with_renderer(renderer())
            .with_ffmpeg_cpal_audio_output(CpalAudioOutputConfig::default())
            .build()
        {
            Ok(runtime) => runtime,
            Err(audio_error) => {
                eprintln!(
                    "Audio output unavailable; falling back to silent playback: {audio_error}"
                );
                EngineBuilder::new()
                    .with_backends(PipelineBackends::ffmpeg_with_null_renderer())
                    .with_renderer(renderer())
                    .build()
                    .map_err(|error| format!("Could not initialize the media engine: {error}"))?
            }
        };
        Ok(Self {
            runtime: Mutex::new(runtime),
            feed,
        })
    }
}

/// Silent update check a while after boot so the Updates pane can show an
/// available version without delaying startup. Failures are swallowed.
fn spawn_startup_update_check(app_handle: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        if let Ok(status) = tauri::async_runtime::block_on(updates::run_check(&app_handle)) {
            if status.available {
                let _ = app_handle.emit("update://available", status);
            }
        }
    });
}

fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let store = SettingsStore::load(app.handle());
    let saved = store.get();
    DYNAMIC_FULLSCREEN.store(saved.dynamic_fullscreen, Ordering::Release);
    SUBTITLES_ENABLED.store(saved.subtitles_enabled, Ordering::Release);
    app.manage(store);
    app.manage(ProfileStore::load(app.handle()));

    // A launch with a media file argument ("Open with" / double click in
    // Explorer) plays that file. The short delay lets the main window's
    // webview attach its player event listeners before events fire.
    if let Some(source) = media_arg(&std::env::args().collect::<Vec<_>>()) {
        open_from_shell(app.handle().clone(), source, Duration::from_millis(700));
    }

    let app_handle = app.handle().clone();
    app.state::<MenuGlassManager>().set_group_emitter(move || {
        let _ = app_handle.emit("glass-group-ready", ());
    });

    let window = app
        .get_webview_window("main")
        .ok_or("the main Era window was not created")?;
    let hwnd = prepare_window(&window)?;
    install_activation_subclass(hwnd)?;
    window_frame::install_aspect_lock(hwnd)?;
    install_video_surface(app, &window, hwnd)?;
    track_bounds(&window, app.handle().clone());
    spawn_group_pump(app.handle().clone());
    spawn_media_event_pump(app.handle().clone());
    spawn_time_pump(app.handle().clone());
    audio_meter::start_monitor(app.handle().clone());
    spawn_controls_visibility_pump(app.handle().clone());
    spawn_subtitle_pump(app.handle().clone());
    spawn_key_pump(app.handle().clone());
    spawn_preview_watchdog(app.handle().clone());
    spawn_startup_update_check(app.handle().clone());
    Ok(())
}

fn install_video_surface(
    app: &App,
    window: &WebviewWindow,
    hwnd: isize,
) -> Result<(), Box<dyn std::error::Error>> {
    let feed = app.state::<PlayerState>().feed.clone();
    let fit_window = window.clone();
    let error_handle = app.handle().clone();
    let surface = Arc::new(VideoSurface::create(
        HWND(hwnd as *mut _),
        feed,
        move |width, height| {
            if let Err(error) = fit_window_to_video(&fit_window, width, height) {
                eprintln!("Could not fit the window to the video: {error}");
            }
        },
        move |message| {
            let _ = error_handle.emit("media-error", message);
        },
    )?);

    let layout_surface = surface.clone();
    window_frame::set_size_hook(move |parent, width, height| {
        layout_surface.layout(parent, width, height);
    });
    let mut client = RECT::default();
    unsafe { GetClientRect(HWND(hwnd as *mut _), &mut client)? };
    surface.layout(hwnd, client.right - client.left, client.bottom - client.top);
    app.manage(surface);
    Ok(())
}

fn build_controls_window(
    app: &AppHandle,
    main_window: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let main_config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .ok_or("the main Era window configuration was not found")?;
    let mut builder = WebviewWindowBuilder::new(
        app,
        CONTROL_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("Era Controls")
    .parent(main_window)?
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .focusable(false)
    .skip_taskbar(true)
    .resizable(false)
    .visible(false)
    .inner_size(CONTROL_WIDTH, CONTROL_HEIGHT);
    if let Some(args) = &main_config.additional_browser_args {
        builder = builder.additional_browser_args(args);
    }
    let controls = builder.build()?;

    position_controls(main_window, &controls)?;
    controls.show()?;
    build_subtitle_window(app, main_window)?;
    build_quick_menu_window(app, main_window)?;
    build_notification_window(app, main_window)?;
    build_preview_window(app, main_window)?;
    Ok(())
}

#[derive(Clone, Serialize)]
struct PreviewPayload {
    rgba_base64: String,
    width: u32,
    height: u32,
    seconds: f64,
}

fn build_preview_window(
    app: &AppHandle,
    main_window: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = WebviewWindowBuilder::new(
        app,
        PREVIEW_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("Era Preview")
    .parent(main_window)?
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .focusable(false)
    .skip_taskbar(true)
    .resizable(false)
    .visible(false)
    .inner_size(PREVIEW_CSS_WIDTH, 120.0);
    if let Some(args) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .and_then(|config| config.additional_browser_args.as_ref())
    {
        builder = builder.additional_browser_args(args);
    }
    let window = builder.build()?;
    window.set_ignore_cursor_events(true)?;
    Ok(())
}

/// Decodes the frame at `seconds` and shows it in the preview window above the
/// scrubber, centred on `client_x` (controls-window CSS px).
#[tauri::command]
async fn preview_at(
    app: AppHandle,
    state: State<'_, PreviewState>,
    source: String,
    seconds: f64,
    client_x: f64,
    slider_top: f64,
    slider_left: f64,
    slider_right: f64,
    slider_bottom: f64,
) -> Result<(), String> {
    let epoch = PREVIEW_EPOCH.load(Ordering::SeqCst);
    let frame = {
        let mut cached = state.0.lock().map_err(|_| "Preview state is unavailable.")?;
        if cached.as_ref().map(|t| t.source() != source).unwrap_or(true) {
            *cached = Some(thumbnail::Thumbnailer::open(&source)?);
        }
        cached
            .as_mut()
            .ok_or("Preview is unavailable.")?
            .frame_at(seconds)?
    };
    if PREVIEW_EPOCH.load(Ordering::SeqCst) != epoch {
        return Ok(());
    }
    let preview = app
        .get_webview_window(PREVIEW_WINDOW_LABEL)
        .ok_or("The preview window is unavailable.")?;
    let controls = app
        .get_webview_window(CONTROL_WINDOW_LABEL)
        .ok_or("The controls window is unavailable.")?;
    let scale = controls.scale_factor().map_err(|e| e.to_string())?;
    let origin = controls.outer_position().map_err(|e| e.to_string())?;

    let css_height = PREVIEW_CSS_WIDTH * frame.height as f64 / frame.width as f64;
    let window_width = (PREVIEW_CSS_WIDTH * scale).round();
    let window_height = ((css_height + PREVIEW_LABEL_HEIGHT) * scale).round();
    let mut x = origin.x as f64 + client_x * scale - window_width / 2.0;
    let y = origin.y as f64 + slider_top * scale - PREVIEW_GAP * scale - window_height;
    if let Some(main) = app.get_webview_window("main") {
        if let (Ok(position), Ok(size)) = (main.outer_position(), main.outer_size()) {
            x = x
                .max(position.x as f64)
                .min(position.x as f64 + size.width as f64 - window_width);
        }
    }
    preview
        .set_size(tauri::PhysicalSize::new(window_width as u32, window_height as u32))
        .map_err(|e| e.to_string())?;
    preview
        .set_position(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32))
        .map_err(|e| e.to_string())?;
    let hwnd = preview.hwnd().map_err(|e| e.to_string())?;
    let margin = 6.0 * scale;
    if let Ok(mut zone) = PREVIEW_ZONE.lock() {
        *zone = Some((
            (origin.x as f64 + slider_left * scale - margin) as i32,
            (origin.y as f64 + slider_top * scale - margin) as i32,
            (origin.x as f64 + slider_right * scale + margin) as i32,
            (origin.y as f64 + slider_bottom * scale + margin) as i32,
        ));
    }
    unsafe {
        let _ = ShowWindow(HWND(hwnd.0 as *mut _), SW_SHOWNOACTIVATE);
    }
    app.emit_to(
        PREVIEW_WINDOW_LABEL,
        "preview:frame",
        PreviewPayload {
            rgba_base64: BASE64.encode(&frame.rgba),
            width: frame.width,
            height: frame.height,
            seconds,
        },
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn hide_preview(app: AppHandle) {
    PREVIEW_EPOCH.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut zone) = PREVIEW_ZONE.lock() {
        *zone = None;
    }
    if let Some(hwnd) = app
        .get_webview_window(PREVIEW_WINDOW_LABEL)
        .and_then(|window| window.hwnd().ok())
    {
        // The window is shown with a raw ShowWindow, so tao still believes it
        // is hidden and would ignore window.hide().
        unsafe {
            let _ = ShowWindow(HWND(hwnd.0 as *mut _), SW_HIDE);
        }
    }
}

/// Toasts are drawn by a small transparent click-through window at the top
/// left of the video, because the native video surface covers the main webview.
fn build_notification_window(
    app: &AppHandle,
    main_window: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = WebviewWindowBuilder::new(
        app,
        NOTIFY_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("Era Notifications")
    .parent(main_window)?
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .focusable(false)
    .skip_taskbar(true)
    .resizable(false)
    .visible(false)
    .inner_size(NOTIFY_WIDTH, NOTIFY_HEIGHT);
    if let Some(args) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .and_then(|config| config.additional_browser_args.as_ref())
    {
        builder = builder.additional_browser_args(args);
    }
    let window = builder.build()?;
    window.set_ignore_cursor_events(true)?;
    Ok(())
}

fn place_notifications(
    window: &WebviewWindow,
    host: RECT,
    scale: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    let title = (window_frame::visible_title_height() * scale).round() as i32;
    let margin = (NOTIFY_MARGIN * scale).round() as i32;
    let hwnd = HWND(window.hwnd()?.0 as *mut _);
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            host.left + margin,
            host.top + title + margin,
            (NOTIFY_WIDTH * scale).round() as i32,
            (NOTIFY_HEIGHT * scale).round() as i32,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

fn notify(app: &AppHandle, message: &str, description: Option<String>) {
    let _ = app.emit_to(
        NOTIFY_WINDOW_LABEL,
        "app:notify",
        serde_json::json!({ "message": message, "description": description }),
    );
}

/// Shows or hides the notification window without activating it.
#[tauri::command]
fn set_notifications_visible(app: AppHandle, visible: bool) -> Result<(), String> {
    let (Some(window), Some(main)) = (
        app.get_webview_window(NOTIFY_WINDOW_LABEL),
        app.get_webview_window("main"),
    ) else {
        return Ok(());
    };
    if !visible {
        return window.hide().map_err(|e| e.to_string());
    }
    let mut bounds = RECT::default();
    let main_hwnd = main.hwnd().map_err(|e| e.to_string())?;
    unsafe { GetWindowRect(HWND(main_hwnd.0 as *mut _), &mut bounds) }.map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    place_notifications(&window, bounds, scale).map_err(|e| e.to_string())?;
    let hwnd = window.hwnd().map_err(|e| e.to_string())?;
    unsafe {
        let _ = ShowWindow(HWND(hwnd.0 as *mut _), SW_SHOWNOACTIVATE);
    }
    Ok(())
}

/// Keeps the subtitle window directly beneath the controls so the controller
/// is never covered by a cue.
fn keep_controls_above_subtitles(app: &AppHandle) {
    let (Some(controls), Some(subtitles)) = (
        app.get_webview_window(CONTROL_WINDOW_LABEL),
        app.get_webview_window(SUBTITLE_WINDOW_LABEL),
    ) else {
        return;
    };
    let (Ok(controls), Ok(subtitles)) = (controls.hwnd(), subtitles.hwnd()) else {
        return;
    };
    unsafe {
        let _ = SetWindowPos(
            HWND(subtitles.0 as *mut _),
            HWND(controls.0 as *mut _),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Hosts the quick-settings dropdown. It is a separate window because the
/// controls window is exactly the size of the pill and would clip a menu.
fn build_quick_menu_window(
    app: &AppHandle,
    main_window: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = WebviewWindowBuilder::new(
        app,
        QUICK_MENU_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("Era Quick Menu")
    .parent(main_window)?
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .skip_taskbar(true)
    .resizable(false)
    .visible(false)
    .inner_size(280.0, 120.0);
    if let Some(args) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .and_then(|config| config.additional_browser_args.as_ref())
    {
        builder = builder.additional_browser_args(args);
    }
    builder.build()?;
    Ok(())
}

/// Called by the controls buttons with the button's top-centre in the controls
/// window's CSS pixels; toggles the menu and asks the menu window to render.
#[tauri::command]
fn open_quick_menu(app: AppHandle, kind: String, anchor_x: f64, anchor_top: f64) -> Result<(), String> {
    let menu = app
        .get_webview_window(QUICK_MENU_WINDOW_LABEL)
        .ok_or("The quick menu is unavailable.")?;
    if menu.is_visible().unwrap_or(false) {
        return hide_quick_menu(app);
    }
    // Pressing the button blurs the menu first, which hides it; that same
    // click must not reopen it.
    if let Ok(last) = QUICK_MENU_LAST_HIDE.lock() {
        if let Some((at, hidden_kind)) = last.as_ref() {
            if *hidden_kind == kind && at.elapsed() < Duration::from_millis(400) {
                return Ok(());
            }
        }
    }
    *QUICK_MENU_KIND.lock().map_err(|_| "Quick menu state is unavailable.")? = kind.clone();
    let controls = app
        .get_webview_window(CONTROL_WINDOW_LABEL)
        .ok_or("The controls window is unavailable.")?;
    let origin = controls.outer_position().map_err(|e| e.to_string())?;
    let scale = controls.scale_factor().map_err(|e| e.to_string())?;
    *QUICK_MENU_ANCHOR.lock().map_err(|_| "Quick menu state is unavailable.")? = (
        origin.x as f64 + anchor_x * scale,
        origin.y as f64 + anchor_top * scale,
    );
    app.emit_to(QUICK_MENU_WINDOW_LABEL, "quickmenu:open", kind)
        .map_err(|e| e.to_string())
}

/// Sizes the menu window to its rendered content (logical px, panel only),
/// places it above the anchor and shows it.
#[tauri::command]
fn show_quick_menu(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    let menu = app
        .get_webview_window(QUICK_MENU_WINDOW_LABEL)
        .ok_or("The quick menu is unavailable.")?;
    let scale = menu.scale_factor().map_err(|e| e.to_string())?;
    let (anchor_x, anchor_top) = *QUICK_MENU_ANCHOR.lock().map_err(|_| "Quick menu state is unavailable.")?;
    let pad = QUICK_MENU_PAD * scale;
    let window_width = (width * scale + pad * 2.0).ceil();
    let window_height = (height * scale + pad * 2.0).ceil();
    let mut x = anchor_x - window_width / 2.0;
    let y = anchor_top - QUICK_MENU_GAP * scale - window_height + pad;
    if let Ok(Some(monitor)) = menu.current_monitor() {
        let left = monitor.position().x as f64;
        let right = left + monitor.size().width as f64;
        x = x.min(right - window_width + pad).max(left - pad);
    }
    menu.set_size(tauri::PhysicalSize::new(window_width as u32, window_height as u32))
        .map_err(|e| e.to_string())?;
    menu.set_position(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32))
        .map_err(|e| e.to_string())?;
    QUICK_MENU_OPEN.store(true, Ordering::Release);
    menu.show().map_err(|e| e.to_string())?;
    menu.set_focus().map_err(|e| e.to_string())
}

#[tauri::command]
fn hide_quick_menu(app: AppHandle) -> Result<(), String> {
    QUICK_MENU_OPEN.store(false, Ordering::Release);
    if let (Ok(kind), Ok(mut last)) = (QUICK_MENU_KIND.lock(), QUICK_MENU_LAST_HIDE.lock()) {
        *last = Some((std::time::Instant::now(), kind.clone()));
    }
    match app.get_webview_window(QUICK_MENU_WINDOW_LABEL) {
        Some(menu) => menu.hide().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// A transparent, click-through window over the video area that draws the
/// active subtitle cue (the native video surface sits above the main webview).
fn build_subtitle_window(
    app: &AppHandle,
    main_window: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = WebviewWindowBuilder::new(
        app,
        SUBTITLE_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("Era Subtitles")
    .parent(main_window)?
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .focusable(false)
    .skip_taskbar(true)
    .resizable(false)
    .visible(false)
    .inner_size(CONTROL_WIDTH, CONTROL_HEIGHT);
    if let Some(args) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .and_then(|config| config.additional_browser_args.as_ref())
    {
        builder = builder.additional_browser_args(args);
    }
    let subtitles = builder.build()?;
    subtitles.set_ignore_cursor_events(true)?;

    let main_hwnd = HWND(main_window.hwnd()?.0 as *mut _);
    let mut bounds = RECT::default();
    unsafe { GetWindowRect(main_hwnd, &mut bounds)? };
    place_subtitles(&subtitles, bounds, main_window.scale_factor()?)?;
    Ok(())
}

/// Covers the video area (the window minus the visible title bar).
fn place_subtitles(
    subtitles: &WebviewWindow,
    window: RECT,
    scale: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    let title = (window_frame::visible_title_height() * scale).round() as i32;
    let hwnd = HWND(subtitles.hwnd()?.0 as *mut _);
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            window.left,
            window.top + title,
            (window.right - window.left).max(1),
            (window.bottom - window.top - title).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

#[derive(Clone, Serialize, PartialEq)]
struct SubtitlePayload {
    text: String,
    bitmap: Option<SubtitleBitmapPayload>,
    video_width: u32,
    video_height: u32,
}

#[derive(Clone, Serialize, PartialEq)]
struct SubtitleBitmapPayload {
    rgba_base64: String,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
}

/// Mirrors the engine's active subtitle cue to the subtitle window on change.
fn spawn_subtitle_pump(app_handle: AppHandle) {
    std::thread::spawn(move || {
        let mut last_key: Option<(i64, i64, String)> = None;
        loop {
            std::thread::sleep(Duration::from_millis(80));
            let payload = {
                let state = app_handle.state::<PlayerState>();
                let Ok(runtime) = state.runtime.try_lock() else {
                    continue;
                };
                let cue = if SUBTITLES_ENABLED.load(Ordering::Acquire)
                    && current_kind() == MediaKind::Video
                {
                    runtime.active_subtitle()
                } else {
                    None
                };
                let key = cue
                    .as_ref()
                    .map(|cue| (cue.start_micros, cue.end_micros, cue.text.clone()));
                if key == last_key {
                    continue;
                }
                last_key = key;
                let (video_width, video_height) = runtime
                    .media_info()
                    .and_then(|info| info.video.map(|video| (video.width, video.height)))
                    .unwrap_or((0, 0));
                cue.map(|cue| SubtitlePayload {
                    text: cue.text,
                    bitmap: cue.bitmap.map(|bitmap| SubtitleBitmapPayload {
                        rgba_base64: BASE64.encode(&bitmap.rgba),
                        width: bitmap.width,
                        height: bitmap.height,
                        x: bitmap.x,
                        y: bitmap.y,
                    }),
                    video_width,
                    video_height,
                })
            };
            // A full-window transparent webview is costly to move and
            // composite, so it only exists on screen while a cue is shown.
            if let Some(subtitles) = app_handle.get_webview_window(SUBTITLE_WINDOW_LABEL) {
                if payload.is_some() {
                    if let Ok(hwnd) = app_handle
                        .get_webview_window("main")
                        .map(|main| main.hwnd())
                        .transpose()
                    {
                        let mut bounds = RECT::default();
                        if let Some(hwnd) = hwnd {
                            if unsafe { GetWindowRect(HWND(hwnd.0 as *mut _), &mut bounds) }.is_ok() {
                                let scale = subtitles.scale_factor().unwrap_or(1.0);
                                let _ = place_subtitles(&subtitles, bounds, scale);
                            }
                        }
                    }
                    // SW_SHOWNOACTIVATE: a plain show() activates the window and
                    // drags the player above other windows such as settings.
                    if let Ok(hwnd) = subtitles.hwnd() {
                        unsafe {
                            let _ = ShowWindow(HWND(hwnd.0 as *mut _), SW_SHOWNOACTIVATE);
                        }
                    }
                    keep_controls_above_subtitles(&app_handle);
                } else {
                    let _ = subtitles.hide();
                }
            }
            if let Err(error) = app_handle.emit_to(SUBTITLE_WINDOW_LABEL, "subtitle:cue", payload) {
                eprintln!("[subtitle] emit failed: {error}");
            }
        }
    });
}

fn position_controls(
    main_window: &WebviewWindow,
    controls: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let main_hwnd = HWND(main_window.hwnd()?.0 as *mut _);
    let mut bounds = RECT::default();
    unsafe { GetWindowRect(main_hwnd, &mut bounds)? };
    place_controls(controls, bounds, main_window.scale_factor()?)
}

/// Places the controls window with the same pixel layout the glass uses, in
/// one native call so size and position never land in separate steps.
fn place_controls(
    controls: &WebviewWindow,
    window: RECT,
    scale: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some([x, y, width, height]) = glass_layout(
        window.right - window.left,
        window.bottom - window.top,
        scale,
    ) else {
        return Err("The main window is too small to position the controls.".into());
    };
    let hwnd = HWND(controls.hwnd()?.0 as *mut _);
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            window.left + x as i32,
            window.top + y as i32,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

fn prepare_window(window: &WebviewWindow) -> Result<isize, Box<dyn std::error::Error>> {
    window.set_background_color(Some(tauri::window::Color(0, 0, 0, 255)))?;
    let hwnd = HWND(window.hwnd()?.0 as *mut _);
    Ok(hwnd.0 as isize)
}

fn glass_layout(width: i32, height: i32, scale: f64) -> Option<[f32; 4]> {
    let glass_width = (width as f64 - CONTROL_SIDE_GUTTER * 2.0 * scale)
        .min(CONTROL_WIDTH * scale)
        .floor();
    if glass_width <= 0.0 {
        return None;
    }
    let glass_height = (CONTROL_HEIGHT * scale).floor();
    Some([
        ((width as f64 - glass_width) / 2.0).floor() as f32,
        (height as f64 - glass_height - CONTROL_BOTTOM * scale).floor() as f32,
        glass_width as f32,
        glass_height as f32,
    ])
}

/// Wires the window's native resize hooks and events into glass-ui's host
/// follower, which keeps the controls window and glass locked to the window.
fn track_bounds(window: &WebviewWindow, app_handle: AppHandle) {
    let follower = glass_ui::HostFollower::new(
        app_handle.clone(),
        window.clone(),
        glass_layout,
        |app, bounds, scale| {
            if let Some(controls) = app.get_webview_window(CONTROL_WINDOW_LABEL) {
                if let Err(error) = place_controls(&controls, bounds, scale) {
                    eprintln!("Could not position the controls window: {error}");
                }
            }
            if let Some(subtitles) = app.get_webview_window(SUBTITLE_WINDOW_LABEL) {
                if let Err(error) = place_subtitles(&subtitles, bounds, scale) {
                    eprintln!("Could not position the subtitle window: {error}");
                }
                keep_controls_above_subtitles(app);
                if let Some(window) = app.get_webview_window(NOTIFY_WINDOW_LABEL) {
                    let _ = place_notifications(&window, bounds, scale);
                }
            }
        },
        window_frame::is_sizing,
    );
    let sizing = follower.clone();
    window_frame::set_sizing_hook(move |pending| sizing.on_sizing(pending));
    let finished = follower.clone();
    window_frame::set_sizing_finished_hook(move || finished.on_sizing_finished());
    let events = follower.clone();
    window.on_window_event(move |event| events.on_window_event(event));
    app_handle.manage(follower);
}

/// Resizes the window so its video area matches the video's aspect ratio and
/// locks later drags to it.
fn fit_window_to_video(window: &WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err("The video has no usable dimensions.".to_string());
    }
    let aspect = width / height;
    window_frame::set_aspect(aspect);
    if window.is_maximized().map_err(|e| e.to_string())?
        || window.is_fullscreen().map_err(|e| e.to_string())?
    {
        return Ok(());
    }

    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let title = (window_frame::TITLE_BAR_HEIGHT * scale).round();
    let current = window.inner_size().map_err(|e| e.to_string())?;
    let mut new_width = current.width as f64;
    let mut new_height = (new_width / aspect).round() + title;
    if let Some(monitor) = window.current_monitor().map_err(|e| e.to_string())? {
        let limit_width = monitor.size().width as f64 * 0.95;
        let limit_height = monitor.size().height as f64 * 0.9;
        if new_height > limit_height {
            new_height = limit_height;
            new_width = ((new_height - title) * aspect).round();
        }
        if new_width > limit_width {
            new_width = limit_width;
            new_height = (new_width / aspect).round() + title;
        }
    }
    let handle = window.app_handle().clone();
    let follower = handle.state::<glass_ui::HostFollower>();
    // Like a resize drag: the webview's layout pushes for the old size are
    // still in flight, so the follower ignores them and re-places the glass.
    follower.settle_after(&[500]);
    window
        .set_size(tauri::PhysicalSize::new(
            new_width as u32,
            new_height as u32,
        ))
        .map_err(|e| e.to_string())
}

fn spawn_group_pump(app_handle: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(50));
        app_handle.state::<MenuGlassManager>().check_pending_group();
    });
}

/// Shows the controller while the cursor moves over the player window or rests
/// on the controller, and hides it 3 seconds after the cursor goes idle or
/// leaves the window.
fn spawn_controls_visibility_pump(app_handle: AppHandle) {
    std::thread::spawn(move || {
        let mut visible = true;
        let mut last_active = std::time::Instant::now();
        let mut last_cursor = POINT::default();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let Some(main) = app_handle.get_webview_window("main") else {
                continue;
            };
            let Ok(hwnd) = main.hwnd() else {
                continue;
            };
            let mut bounds = RECT::default();
            let mut cursor = POINT::default();
            let inside = unsafe {
                GetWindowRect(HWND(hwnd.0 as *mut _), &mut bounds).is_ok()
                    && GetCursorPos(&mut cursor).is_ok()
                    && cursor.x >= bounds.left
                    && cursor.x < bounds.right
                    && cursor.y >= bounds.top
                    && cursor.y < bounds.bottom
            };
            let over_controls = inside
                && app_handle
                    .get_webview_window(CONTROL_WINDOW_LABEL)
                    .and_then(|controls| controls.hwnd().ok())
                    .map(|controls| {
                        let mut rect = RECT::default();
                        let found =
                            unsafe { GetWindowRect(HWND(controls.0 as *mut _), &mut rect).is_ok() };
                        found
                            && cursor.x >= rect.left
                            && cursor.x < rect.right
                            && cursor.y >= rect.top
                            && cursor.y < rect.bottom
                    })
                    .unwrap_or(false);
            if inside && (over_controls || cursor.x != last_cursor.x || cursor.y != last_cursor.y) {
                last_active = std::time::Instant::now();
            }
            last_cursor = cursor;
            let show = inside
                && (last_active.elapsed() < Duration::from_secs(3)
                    || QUICK_MENU_OPEN.load(Ordering::Acquire));
            if show != visible {
                visible = show;
                if let Some(controls) = app_handle.get_webview_window(CONTROL_WINDOW_LABEL) {
                    let _ = controls.set_ignore_cursor_events(!show);
                }
                // The glass is recreated on show and removed on hide; re-place
                // it from native geometry once the web UI has settled.
                app_handle
                    .state::<glass_ui::HostFollower>()
                    .settle_after(&[16, 60, 200, 600]);
                let _ = app_handle.emit("controls:visible", show);
            }
        }
    });
}

/// Keyboard shortcuts, polled natively: the webview or the video surface may
/// hold keyboard focus, so key events don't reliably reach the page. Only acts
/// while the player window is the foreground window.
fn spawn_key_pump(app_handle: AppHandle) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // (virtual key, repeats while held)
    const KEYS: [(i32, bool); 7] = [
        (0x20, false),
        (0x25, true),
        (0x27, true),
        (0xBC, true),
        (0xBE, true),
        (0x4E, false),
        (0x50, false),
    ];
    std::thread::spawn(move || {
        let mut held_since: [Option<std::time::Instant>; 7] = [None; 7];
        let mut last_fire: [Option<std::time::Instant>; 7] = [None; 7];
        loop {
            std::thread::sleep(Duration::from_millis(15));
            let Some(main) = app_handle.get_webview_window("main") else {
                continue;
            };
            let Ok(hwnd) = main.hwnd() else {
                continue;
            };
            let focused = unsafe { GetForegroundWindow() } == HWND(hwnd.0 as *mut _);
            let modifiers = unsafe {
                (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0
            };
            for (slot, (key, repeats)) in KEYS.iter().enumerate() {
                let down = focused
                    && !modifiers
                    && (unsafe { GetAsyncKeyState(*key) } as u16 & 0x8000) != 0;
                if !down {
                    held_since[slot] = None;
                    last_fire[slot] = None;
                    continue;
                }
                let now = std::time::Instant::now();
                let fire = match (held_since[slot], last_fire[slot]) {
                    (None, _) => {
                        held_since[slot] = Some(now);
                        true
                    }
                    (Some(start), last) => {
                        *repeats
                            && now.duration_since(start) > Duration::from_millis(400)
                            && last.map_or(true, |at| now.duration_since(at) > Duration::from_millis(100))
                    }
                };
                if !fire {
                    continue;
                }
                last_fire[slot] = Some(now);
                let state = app_handle.state::<PlayerState>();
                let result = match key {
                    0x20 => toggle_playback_impl(&state),
                    0x25 => seek_relative_impl(&state, -5_000_000, None),
                    0x27 => seek_relative_impl(&state, 5_000_000, None),
                    0xBC => seek_relative_impl(&state, 0, Some(-1)),
                    0x4E => {
                        advance_playlist(&app_handle, 1);
                        Ok(())
                    }
                    0x50 => {
                        advance_playlist(&app_handle, -1);
                        Ok(())
                    }
                    _ => seek_relative_impl(&state, 0, Some(1)),
                };
                eprintln!("[keys] vk {key:#x} -> {result:?}");
            }
        }
    });
}

fn spawn_media_event_pump(app_handle: AppHandle) {
    let events = match app_handle.state::<PlayerState>().runtime.lock() {
        Ok(runtime) => runtime.subscribe(),
        Err(_) => {
            eprintln!("Could not subscribe to media engine events: state lock poisoned");
            return;
        }
    };

    std::thread::spawn(move || {
        while let Ok(event) = events.recv() {
            let message = match event {
                PlaybackEvent::LoadFailed { source, message } => {
                    notify(
                        &app_handle,
                        &format!("Could not open {}", library::file_name(&source)),
                        Some(message),
                    );
                    // The demuxer never opened the file, so the player still
                    // shows the previous source; the provisional kind
                    // `open_source` announced for the failed file (say, image
                    // controls) would now describe nothing on screen. Restore
                    // the kind of the last source that actually probed.
                    if CURRENT_SOURCE
                        .lock()
                        .map(|current| *current == source)
                        .unwrap_or(false)
                    {
                        let kind = LAST_PROBED_KIND
                            .lock()
                            .map(|kind| *kind)
                            .unwrap_or(MediaKind::Video);
                        publish_kind(&app_handle, kind);
                    }
                    None
                }
                PlaybackEvent::WorkerError { worker, message } => {
                    Some(format!("Media {worker} failed: {message}"))
                }
                PlaybackEvent::SourceInfo(info) => {
                    on_source_probed(&app_handle, &info);
                    None
                }
                PlaybackEvent::StateChanged { to, .. } => {
                    if to == PlaybackState::Seeking || to == PlaybackState::Loading {
                        DEMUX_EOF.store(false, Ordering::Release);
                    }
                    match to {
                        PlaybackState::Playing => {
                            let _ = app_handle.emit("player:state", true);
                        }
                        PlaybackState::Seeking => {}
                        _ => {
                            let _ = app_handle.emit("player:state", false);
                        }
                    }
                    None
                }
                PlaybackEvent::Ended => {
                    // Ended only means the demuxer hit EOF; queued media
                    // keeps playing, so the time pump pauses once the clock stops.
                    DEMUX_EOF.store(true, Ordering::Release);
                    None
                }
                _ => None,
            };
            if let Some(message) = message {
                if let Err(error) = app_handle.emit("media-error", message) {
                    eprintln!("Could not report media engine error to the UI: {error}");
                }
            }
        }
    });
}

fn spawn_time_pump(app_handle: AppHandle) {
    std::thread::spawn(move || {
        let mut last_position = -1.0_f64;
        let mut still_ticks = 0;
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let mut finished = false;
            let time = {
                let state = app_handle.state::<PlayerState>();
                // A seek holds the lock while it flushes; skip that tick.
                let Ok(runtime) = state.runtime.try_lock() else {
                    continue;
                };
                // Until the fresh probe lands, `media_info` still describes
                // the previous file — its duration must not flash on the new
                // source's timeline.
                let current = CURRENT_SOURCE
                    .lock()
                    .map(|source| source.clone())
                    .unwrap_or_default();
                let time = runtime
                    .media_info()
                    .filter(|info| info.source_uri == current)
                    .map(|info| PlayerTime {
                        position: runtime.position().as_micros() as f64 / 1_000_000.0,
                        duration: info.duration_micros.unwrap_or(0) as f64 / 1_000_000.0,
                    });
                // After demuxer EOF, a clock that stops advancing means playback
                // has drained to the end.
                if let Some(time) = &time {
                    if (time.position - last_position).abs() < 0.001 {
                        still_ticks += 1;
                    } else {
                        still_ticks = 0;
                    }
                    last_position = time.position;
                    if DEMUX_EOF.load(Ordering::Acquire)
                        && (still_ticks >= 3
                            || (time.duration > 0.0 && time.position >= time.duration - 0.4))
                        && runtime.playback_state() != PlaybackState::Paused
                    {
                        DEMUX_EOF.store(false, Ordering::Release);
                        eprintln!("[autoplay] end reached at {:.2}/{:.2}", time.position, time.duration);
                        let _ = runtime.pause();
                        finished = true;
                    }
                }
                time
            };
            if finished
                && app_handle.state::<SettingsStore>().get().autoplay
                && current_kind() != MediaKind::Image
            {
                advance_playlist(&app_handle, 1);
            }
            if let Some(time) = time {
                let _ = app_handle.emit("player:time", time);
            }
        }
    });
}

static DEMUX_EOF: AtomicBool = AtomicBool::new(false);
/// Subtitles start off; the engine always decodes a default track, so "off"
/// is enforced by not displaying its cues.
static SUBTITLES_ENABLED: AtomicBool = AtomicBool::new(false);
fn handle_exit(app_handle: &AppHandle) {
    app_handle.state::<MenuGlassManager>().destroy();
    if let Ok(mut runtime) = app_handle.state::<PlayerState>().runtime.lock() {
        if let Err(error) = runtime.shutdown() {
            eprintln!("Media engine shutdown failed: {error}");
        }
    }
    app_handle.state::<Arc<VideoSurface>>().shutdown();
}

#[tauri::command]
async fn initialize_controls_window(
    app: AppHandle,
    init_lock: State<'_, ControlsWindowInitLock>,
) -> Result<(), String> {
    let _guard = init_lock
        .0
        .lock()
        .map_err(|_| "The controls window initialization lock is unavailable.".to_string())?;
    if app.get_webview_window(CONTROL_WINDOW_LABEL).is_some() {
        return Ok(());
    }
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "the main Era window was not created".to_string())?;
    build_controls_window(&app, &main_window)
        .map_err(|error| format!("Could not create the controls window: {error}"))
}

#[tauri::command]
async fn open_settings_window(app: AppHandle, pane: Option<String>) -> Result<(), String> {
    let pane = pane.unwrap_or_else(|| "playback".to_string());
    if let Some(existing) = app.get_webview_window(SETTINGS_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        let _ = existing.emit("settings:pane", pane);
        return Ok(());
    }
    // Not skip_taskbar: taskbar-hidden hosts are refused by local glass capture.
    let window = WebviewWindowBuilder::new(
        &app,
        SETTINGS_WINDOW_LABEL,
        WebviewUrl::App(format!("index.html#{pane}").into()),
    )
    .title("Era Settings")
    .inner_size(680.0, 620.0)
    .min_inner_size(560.0, 420.0)
    .center()
    .resizable(true)
    .additional_browser_args(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion --force-device-scale-factor=1",
    )
    .build()
    .map_err(|error| format!("Could not open the settings window: {error}"))?;

    let handle = app.clone();
    let tracked = window.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::Moved(_)
                | tauri::WindowEvent::Resized(_)
                | tauri::WindowEvent::Focused(true)
        ) {
            if let Ok(hwnd) = tracked.hwnd() {
                let host = hwnd.0 as isize;
                let manager = handle.state::<MenuGlassManager>();
                if !manager.try_sync_host_bounds(host) {
                    // A worker holds the glass locks; retry off the UI thread.
                    let retry = handle.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(40));
                        retry.state::<MenuGlassManager>().sync_host_bounds(host);
                    });
                }
            }
        }
    });
    Ok(())
}

#[tauri::command]
async fn get_material() -> serde_json::Value {
    serde_json::to_value(liquid_glass::broker::read_material()).unwrap_or_default()
}

/// Merges `patch` into the shared material file; the glass engine hot-reloads it.
#[tauri::command]
fn set_material(patch: serde_json::Value) -> Result<serde_json::Value, String> {
    let mut value = serde_json::to_value(liquid_glass::broker::read_material())
        .map_err(|error| error.to_string())?;
    if let (Some(fields), Some(changes)) = (value.as_object_mut(), patch.as_object()) {
        for (key, change) in changes {
            fields.insert(key.clone(), change.clone());
        }
    }
    let material: liquid_glass::Material =
        serde_json::from_value(value).map_err(|error| format!("Invalid material: {error}"))?;
    liquid_glass::broker::write_material(&material)?;
    serde_json::to_value(material).map_err(|error| error.to_string())
}

#[tauri::command]
fn reset_material() -> Result<serde_json::Value, String> {
    let material = liquid_glass::Material::default();
    liquid_glass::broker::write_material(&material)?;
    serde_json::to_value(material).map_err(|error| error.to_string())
}

/// Copies `list` with the supported `common` formats moved to the front,
/// keeping the remaining formats in their original order.
fn lead_common<'a>(list: &[&'a str], common: &[&'a str]) -> Vec<&'a str> {
    let mut ordered: Vec<&'a str> = common
        .iter()
        .filter(|entry| list.contains(entry))
        .copied()
        .collect();
    for entry in list {
        if !ordered.contains(entry) {
            ordered.push(entry);
        }
    }
    ordered
}

/// Opens the file picker without an owner window: an owner would be disabled
/// while the dialog runs, which races with the player's companion windows.
#[tauri::command]
async fn pick_video(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    // The engine hands container support to FFmpeg, so offer every extension
    // the linked build can demux, split into category filters. The combined
    // "All Media" filter leads (its first entry is the dialog's default
    // extension); "All Files" is the escape hatch for anything else FFmpeg
    // probes by content.
    const PREFERRED: &[&str] = &[
        "mp4", "mkv", "m4v", "mov", "webm", "avi", "flv", "wmv", "asf", "mpg", "mpeg", "m2ts",
        "mts", "ts", "vob", "ogv", "3gp", "3g2", "rm", "rmvb", "divx", "mxf", "nut", "gif",
    ];
    let supported = formats::media_extensions();
    let mut ordered: Vec<&str> = Vec::with_capacity(supported.len());
    for extension in PREFERRED {
        if supported
            .binary_search_by(|candidate| candidate.as_str().cmp(*extension))
            .is_ok()
        {
            ordered.push(extension);
        }
    }
    for extension in supported {
        if !PREFERRED.contains(&extension.as_str()) {
            ordered.push(extension.as_str());
        }
    }
    let mut video: Vec<&str> = Vec::new();
    let mut audio: Vec<&str> = Vec::new();
    let mut images: Vec<&str> = Vec::new();
    for extension in &ordered {
        if formats::is_audio_extension(extension) {
            audio.push(extension);
        } else if formats::is_image_extension(extension) {
            images.push(extension);
        } else {
            video.push(extension);
        }
    }
    // Lead each category filter with the everyday formats, then the long tail.
    let video = lead_common(&video, formats::COMMON_VIDEO_EXTENSIONS);
    let audio = lead_common(&audio, formats::COMMON_AUDIO_EXTENSIONS);
    let images = lead_common(&images, formats::COMMON_IMAGE_EXTENSIONS);
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut dialog = app.dialog().file().add_filter("All Media", &ordered);
    for (name, list) in [("Video", video), ("Audio", audio), ("Photos", images)] {
        if !list.is_empty() {
            dialog = dialog.add_filter(name, &list);
        }
    }
    dialog
        .add_filter("All Files", &["*"])
        .pick_file(move |path| {
            let _ = sender.send(path);
        });
    let picked = receiver.recv().map_err(|error| error.to_string())?;
    match picked {
        Some(path) => path
            .into_path()
            .map(|path| Some(path.to_string_lossy().into_owned()))
            .map_err(|error| error.to_string()),
        None => Ok(None),
    }
}

struct PlaylistState(Mutex<Playlist>);
static CURRENT_SOURCE: Mutex<String> = Mutex::new(String::new());
static CURRENT_KIND: Mutex<MediaKind> = Mutex::new(MediaKind::Video);
/// Kind of the last source the engine actually probed — the content that is
/// really on screen. The demuxer probe lands some time after `load`, so a
/// failed load has to roll the kind back to this.
static LAST_PROBED_KIND: Mutex<MediaKind> = Mutex::new(MediaKind::Video);
/// Source whose probe announcement and remembered-track inference were
/// already applied. Track/quality switches re-probe the same source and must
/// not re-run either.
static PROBED_SOURCE: Mutex<String> = Mutex::new(String::new());

fn current_kind() -> MediaKind {
    CURRENT_KIND
        .lock()
        .map(|kind| *kind)
        .unwrap_or(MediaKind::Video)
}

/// Applies `kind` to the shared state: emits `player:kind` when it changed
/// and toggles the native surface, so a video/image frame cannot linger
/// behind the audio visualizer (or the visualizer over a video).
fn publish_kind(app: &AppHandle, kind: MediaKind) {
    let changed = CURRENT_KIND
        .lock()
        .map(|mut current| {
            let changed = *current != kind;
            *current = kind;
            changed
        })
        .unwrap_or(false);
    if changed {
        let _ = app.emit("player:kind", kind);
    }
    app.state::<Arc<VideoSurface>>()
        .set_visible(kind != MediaKind::Audio);
}

/// The demuxer finished probing `info`: the source is really loaded. The
/// kind chosen in `open_source` was an extension guess that cannot see the
/// container's actual streams (an audio-only `.ogg`/`.mp4`/`.mkv` looks like
/// a video), so re-classify from the fresh probe and correct the UI when it
/// differs. The first probe of each source also announces the load and
/// applies remembered track choices — now against the file's own stream list
/// instead of the previous file's.
fn on_source_probed(app: &AppHandle, info: &MediaInfo) {
    if !CURRENT_SOURCE
        .lock()
        .map(|current| *current == info.source_uri)
        .unwrap_or(false)
    {
        // A newer load is already in flight; this probe is stale.
        return;
    }
    let kind = formats::classify(&info.source_uri, Some(info));
    if let Ok(mut last) = LAST_PROBED_KIND.lock() {
        *last = kind;
    }
    let first_probe = PROBED_SOURCE
        .lock()
        .map(|mut probed| {
            let first = *probed != info.source_uri;
            if first {
                *probed = info.source_uri.clone();
            }
            first
        })
        .unwrap_or(false);
    publish_kind(app, kind);
    if first_probe {
        notify(
            app,
            match kind {
                MediaKind::Video => "Video loaded",
                MediaKind::Audio => "Audio loaded",
                MediaKind::Image => "Image loaded",
            },
            Some(library::file_name(&info.source_uri)),
        );
        if kind == MediaKind::Video {
            apply_inferred_tracks(app, &info.source_uri);
        }
    }
}

/// Extracts a playable media path from process arguments. "Open with" and
/// double-click launches pass the file as a command-line argument; flag-like
/// arguments and anything that is not a supported media file are ignored.
fn media_arg(argv: &[String]) -> Option<String> {
    argv.iter()
        .skip(1)
        .map(|arg| arg.trim_matches('"').to_string())
        .find(|candidate| {
            if candidate.starts_with('-') {
                return false;
            }
            let path = Path::new(candidate);
            path.is_file() && formats::is_media_file(path)
        })
}

/// Opens a shell-provided media file off the calling thread, so the
/// single-instance callback and setup stay responsive. `startup_delay` lets
/// a fresh main window attach its player event listeners before events fire.
fn open_from_shell(app: AppHandle, source: String, startup_delay: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(startup_delay);
        if let Err(error) = open_source(&app, &source) {
            eprintln!("Could not open '{source}' from the shell: {error}");
        }
    });
}

fn load_source(app: &AppHandle, source: &str) -> Result<(), String> {
    if source.trim().is_empty() {
        return Err("Choose a media source first.".to_string());
    }
    let source_lower = source.to_ascii_lowercase();
    if !source_lower.starts_with("http://") && !source_lower.starts_with("https://") {
        if !Path::new(source).is_file() {
            return Err(format!("Media file does not exist: {source}"));
        }
    }
    // The mov demuxer opens HEIF containers, but this build cannot assemble a
    // tiled HEIC image: the engine would render one 512x512 grid tile of the
    // photo instead of the picture. Refuse it honestly instead.
    if matches!(
        formats::extension(source).as_deref(),
        Some("heic") | Some("heif")
    ) {
        return Err(
            "HEIC images are not supported by this build; convert the photo to JPG or PNG."
                .to_string(),
        );
    }
    let state = app.state::<PlayerState>();
    state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?
        .load(MediaSource::new(source.to_string()))
        .map_err(|error| format!("Could not load the media source: {error}"))?;
    Ok(())
}

type Tracks = Vec<(usize, TrackSig)>;

fn collect_tracks(runtime: &EngineRuntime) -> (Tracks, Tracks) {
    let (mut audio, mut subtitles) = (Vec::new(), Vec::new());
    if let Some(info) = runtime.media_info() {
        for stream in info.streams {
            let sig = TrackSig::new(stream.language, stream.title);
            match stream.kind {
                StreamKind::Audio => audio.push((stream.stream_index, sig)),
                StreamKind::Subtitle => subtitles.push((stream.stream_index, sig)),
                StreamKind::Video => {}
            }
        }
    }
    (audio, subtitles)
}

/// Selects the tracks a similar, previously configured video used.
fn apply_inferred_tracks(app: &AppHandle, source: &str) {
    if current_kind() != MediaKind::Video {
        return;
    }
    let state = app.state::<PlayerState>();
    let Ok(runtime) = state.runtime.lock() else {
        return;
    };
    let (audio, subtitles) = collect_tracks(&runtime);
    let Some((inferred, _series)) = app
        .state::<ProfileStore>()
        .infer(source, &audio, &subtitles)
    else {
        return;
    };
    if inferred.audio.is_some() || inferred.subtitle.is_some() {
        let _ = runtime.switch_streams(StreamSelection {
            audio: inferred.audio,
            subtitle: inferred.subtitle,
            ..Default::default()
        });
    }
    let mut parts = Vec::new();
    if let Some(label) = inferred.audio.and_then(|index| stream_label(&runtime, index)) {
        parts.push(label);
    }
    if let Some(enabled) = inferred.subtitles_on {
        SUBTITLES_ENABLED.store(enabled, Ordering::Release);
        app.state::<SettingsStore>()
            .update(app, |settings| settings.subtitles_enabled = enabled);
        if enabled {
            if let Some(label) = inferred.subtitle.and_then(|index| stream_label(&runtime, index)) {
                parts.push(format!("Subs: {label}"));
            }
        } else {
            parts.push("Subtitles off".to_string());
        }
    }
    if !parts.is_empty() {
        notify(app, "Tracks matched to similar video", Some(parts.join(" · ")));
    }
}

/// Stores the tracks in use as this kind of video's preference. The overrides
/// cover a switch that the engine may not report yet.
fn remember_choice(
    app: &AppHandle,
    runtime: &EngineRuntime,
    audio_override: Option<usize>,
    subtitle_override: Option<usize>,
) {
    if current_kind() != MediaKind::Video {
        return;
    }
    let source = CURRENT_SOURCE.lock().map(|source| source.clone()).unwrap_or_default();
    if source.is_empty() {
        return;
    }
    let (audio, subtitles) = collect_tracks(runtime);
    let selection = runtime.stream_selection().unwrap_or_default();
    let default_audio = runtime
        .media_info()
        .and_then(|info| info.audio.map(|audio| audio.stream_index));
    let audio_index = audio_override.or(selection.audio).or(default_audio);
    let subtitle_index = subtitle_override.or(selection.subtitle);
    let sig_for = |list: &Tracks, index: Option<usize>| {
        index.and_then(|index| {
            list.iter()
                .find(|(candidate, _)| *candidate == index)
                .map(|(_, sig)| sig.clone())
        })
    };
    app.state::<ProfileStore>().remember(
        &source,
        Profile {
            name_key: String::new(),
            folder: String::new(),
            audio_layout: audio.iter().map(|(_, sig)| sig.clone()).collect(),
            subtitle_layout: subtitles.iter().map(|(_, sig)| sig.clone()).collect(),
            audio: sig_for(&audio, audio_index),
            subtitle: sig_for(&subtitles, subtitle_index),
            subtitles_on: SUBTITLES_ENABLED.load(Ordering::Acquire),
            updated: 0,
        },
    );
}

/// Loads `source`, applies the saved playback settings, and starts playing.
/// Shared by the file picker, the playlist and autoplay. The probe of the new
/// source lands later as a `SourceInfo` event (see `on_source_probed`), which
/// announces the load, finalizes the media kind and applies remembered tracks.
fn open_source(app: &AppHandle, source: &str) -> Result<(), String> {
    let settings = app.state::<SettingsStore>().get();
    // Load failures — an unsupported format, a missing file — surface as a
    // notification instead of the controller's error strip, so a bad file
    // never reads as a broken player.
    if let Err(error) = load_source(app, source) {
        notify(
            app,
            &format!("Could not open {}", library::file_name(source)),
            Some(error),
        );
        return Ok(());
    }
    // The engine's load is asynchronous: the demuxer probe lands as a
    // `SourceInfo` event, so `media_info` here still describes the PREVIOUS
    // file (an mp4 opened after an mp3 would classify as audio and the audio
    // screen would stick). Classify from the extension alone — exact for
    // images and audio — and let the probe finalize the kind.
    let kind = formats::classify(source, None);
    if let Ok(mut current) = CURRENT_KIND.lock() {
        *current = kind;
    }
    let _ = app.emit("player:kind", kind);
    // Audio has no video output; hide the native surface so the previous
    // video/image frame cannot linger behind the audio visualizer.
    app.state::<Arc<VideoSurface>>()
        .set_visible(kind != MediaKind::Audio);
    // Arm the probe announcement: re-opening the same file must announce
    // again even though `PROBED_SOURCE` still names it from the last time.
    if let Ok(mut probed) = PROBED_SOURCE.lock() {
        probed.clear();
    }
    if let Ok(mut playlist) = app.state::<PlaylistState>().0.lock() {
        playlist.focus(source);
    }
    if let Ok(mut current) = CURRENT_SOURCE.lock() {
        *current = source.to_string();
    }
    {
        let state = app.state::<PlayerState>();
        let runtime = state
            .runtime
            .lock()
            .map_err(|_| "Media engine state is unavailable.".to_string())?;
        runtime
            .set_volume(settings.volume)
            .map_err(|error| format!("Could not change volume: {error}"))?;
        runtime
            .set_muted(false)
            .map_err(|error| format!("Could not change mute state: {error}"))?;
        let _ = app.emit("player:source", source);
        runtime
            .play()
            .map_err(|error| format!("Could not start playback: {error}"))?;
        runtime
            .set_playback_rate(settings.playback_speed)
            .map_err(|error| format!("Could not change playback speed: {error}"))?;
        // A seek after the first load flushes the subtitle path; without it the
        // default subtitle track stays silent until the tracks are reloaded.
        // Still images have no subtitle or timeline, and the seek would race
        // the freshly decoded single frame out of the pipeline, so skip it.
        if kind != MediaKind::Image {
            runtime
                .seek(MediaTime::from_micros(0), true)
                .map_err(|error| format!("Could not seek: {error}"))?;
        }
    }
    let _ = app.emit("player:opened", source);
    Ok(())
}

#[tauri::command]
async fn open_media(app: AppHandle, source: String) -> Result<(), String> {
    open_source(&app, &source)
}

/// Opens the video `delta` places away in the folder playlist, off-thread.
fn advance_playlist(app: &AppHandle, delta: i64) {
    let handle = app.clone();
    std::thread::spawn(move || {
        let target = handle
            .state::<PlaylistState>()
            .0
            .lock()
            .ok()
            .and_then(|playlist| playlist.neighbour(delta));
        match target {
            Some(path) => {
                if let Err(error) = open_source(&handle, &path) {
                    let _ = handle.emit("media-error", error);
                }
            }
            None => notify(
                &handle,
                if delta > 0 { "No next video" } else { "No previous video" },
                None,
            ),
        }
    });
}

#[tauri::command]
fn get_playlist(playlist: State<'_, PlaylistState>) -> PlaylistView {
    playlist.0.lock().map(|playlist| playlist.view()).unwrap_or_default()
}

#[tauri::command]
fn playlist_step(app: AppHandle, delta: i64) {
    advance_playlist(&app, delta);
}

#[tauri::command]
async fn play_playlist_item(app: AppHandle, index: usize) -> Result<(), String> {
    let target = app
        .state::<PlaylistState>()
        .0
        .lock()
        .map_err(|_| "The playlist is unavailable.".to_string())?
        .at(index);
    match target {
        Some(path) => open_source(&app, &path),
        None => Err("That playlist entry no longer exists.".to_string()),
    }
}

#[tauri::command]
fn set_autoplay(app: AppHandle, store: State<'_, SettingsStore>, enabled: bool) {
    store.update(&app, |settings| settings.autoplay = enabled);
    notify(&app, if enabled { "Autoplay on" } else { "Autoplay off" }, None);
}

#[tauri::command]
fn forget_track_memory(app: AppHandle, profiles: State<'_, ProfileStore>) {
    profiles.forget_all();
    notify(&app, "Remembered track choices cleared", None);
}

#[tauri::command]
async fn play_media(state: State<'_, PlayerState>) -> Result<(), String> {
    state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?
        .play()
        .map_err(|error| format!("Could not start playback: {error}"))
}

#[tauri::command]
async fn pause_media(state: State<'_, PlayerState>) -> Result<(), String> {
    state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?
        .pause()
        .map_err(|error| format!("Could not pause playback: {error}"))
}

#[tauri::command]
async fn seek_media(state: State<'_, PlayerState>, position_micros: i64) -> Result<(), String> {
    if position_micros < 0 {
        return Err("Seek position cannot be negative.".to_string());
    }
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    runtime
        .seek(
            MediaTime::from_micros(position_micros),
            runtime.playback_state() == PlaybackState::Playing,
        )
        .map_err(|error| format!("Could not seek: {error}"))
}

#[tauri::command]
async fn toggle_playback(state: State<'_, PlayerState>) -> Result<(), String> {
    toggle_playback_impl(&state)
}

fn toggle_playback_impl(state: &PlayerState) -> Result<(), String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    if runtime.playback_state() == PlaybackState::Playing {
        runtime.pause().map_err(|error| format!("Could not pause playback: {error}"))
    } else {
        runtime.play().map_err(|error| format!("Could not start playback: {error}"))
    }
}

/// Seeks relative to the current position. `frames` steps by whole video
/// frames (pausing first); otherwise `delta_micros` is used.
#[tauri::command]
async fn seek_relative(
    state: State<'_, PlayerState>,
    delta_micros: i64,
    frames: Option<i64>,
) -> Result<(), String> {
    seek_relative_impl(&state, delta_micros, frames)
}

fn seek_relative_impl(
    state: &PlayerState,
    delta_micros: i64,
    frames: Option<i64>,
) -> Result<(), String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    let Some(info) = runtime.media_info() else {
        return Ok(());
    };
    let mut delta = delta_micros;
    let mut playing = runtime.playback_state() == PlaybackState::Playing;
    if let Some(frames) = frames {
        let fps = info
            .video
            .as_ref()
            .and_then(|video| video.frame_rate)
            .filter(|fps| fps.is_finite() && *fps > 0.0)
            .unwrap_or(24.0);
        delta = (frames as f64 * 1_000_000.0 / fps).round() as i64;
        if playing {
            runtime.pause().map_err(|error| format!("Could not pause playback: {error}"))?;
            playing = false;
        }
    }
    let mut target = runtime.position().as_micros() + delta;
    if let Some(duration) = info.duration_micros {
        target = target.min(duration);
    }
    eprintln!("[keys] seek {} -> {}", runtime.position().as_micros(), target);
    runtime
        .seek(MediaTime::from_micros(target.max(0)), playing)
        .map_err(|error| format!("Could not seek: {error}"))
}

#[tauri::command]
async fn set_muted(state: State<'_, PlayerState>, muted: bool) -> Result<(), String> {
    state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?
        .set_muted(muted)
        .map_err(|error| format!("Could not change mute state: {error}"))
}

#[tauri::command]
async fn set_volume(
    app: AppHandle,
    store: State<'_, SettingsStore>,
    state: State<'_, PlayerState>,
    volume: f32,
) -> Result<(), String> {
    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
        return Err("Volume must be between 0 and 1.".to_string());
    }
    store.update(&app, |settings| settings.volume = volume);
    state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?
        .set_volume(volume)
        .map_err(|error| format!("Could not change volume: {error}"))
}

#[derive(Serialize)]
struct TrackEntry {
    index: usize,
    codec: Option<String>,
    language: Option<String>,
    title: Option<String>,
    selected: bool,
}

#[derive(Serialize)]
struct TrackList {
    audio: Vec<TrackEntry>,
    subtitles: Vec<TrackEntry>,
    subtitles_enabled: bool,
}

#[tauri::command]
fn set_subtitles_enabled(app: AppHandle, store: State<'_, SettingsStore>, enabled: bool) {
    SUBTITLES_ENABLED.store(enabled, Ordering::Release);
    store.update(&app, |settings| settings.subtitles_enabled = enabled);
    notify(&app, if enabled { "Subtitles on" } else { "Subtitles off" }, None);
    // Off the UI thread: the runtime lock may be held by a seek.
    std::thread::spawn(move || {
        let state = app.state::<PlayerState>();
        let guard = state.runtime.lock();
        if let Ok(runtime) = &guard {
            remember_choice(&app, runtime, None, None);
        }
    });
}

fn stream_label(runtime: &EngineRuntime, index: usize) -> Option<String> {
    let stream = runtime
        .media_info()?
        .streams
        .into_iter()
        .find(|stream| stream.stream_index == index)?;
    let label = match (stream.title, stream.language) {
        (Some(title), Some(language)) => format!("{title} ({language})"),
        (Some(value), None) | (None, Some(value)) => value,
        (None, None) => stream.codec.unwrap_or_else(|| format!("Track {}", index + 1)),
    };
    Some(label)
}

#[tauri::command]
fn get_media_kind() -> MediaKind {
    current_kind()
}

#[tauri::command]
async fn get_tracks(state: State<'_, PlayerState>) -> Result<TrackList, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    let kind = current_kind();
    let subtitles_enabled = SUBTITLES_ENABLED.load(Ordering::Acquire) && kind == MediaKind::Video;
    let mut list = TrackList {
        audio: Vec::new(),
        subtitles: Vec::new(),
        subtitles_enabled,
    };
    let Some(info) = runtime.media_info() else {
        return Ok(list);
    };
    let selection = runtime.stream_selection().unwrap_or_default();
    let active_audio = selection
        .audio
        .or_else(|| info.audio.as_ref().map(|audio| audio.stream_index));
    for stream in info.streams {
        match stream.kind {
            StreamKind::Audio => list.audio.push(TrackEntry {
                index: stream.stream_index,
                codec: stream.codec,
                language: stream.language,
                title: stream.title,
                selected: active_audio == Some(stream.stream_index),
            }),
            StreamKind::Subtitle if kind == MediaKind::Video => list.subtitles.push(TrackEntry {
                index: stream.stream_index,
                codec: stream.codec,
                language: stream.language,
                title: stream.title,
                selected: subtitles_enabled && selection.subtitle == Some(stream.stream_index),
            }),
            StreamKind::Subtitle | StreamKind::Video => {}
        }
    }
    Ok(list)
}

#[tauri::command]
async fn select_audio_track(
    app: AppHandle,
    state: State<'_, PlayerState>,
    index: usize,
) -> Result<(), String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    runtime
        .switch_streams(StreamSelection {
            audio: Some(index),
            ..Default::default()
        })
        .map_err(|error| format!("Could not switch audio track: {error}"))?;
    notify(&app, "Audio track switched", stream_label(&runtime, index));
    remember_choice(&app, &runtime, Some(index), None);
    Ok(())
}

#[tauri::command]
async fn select_subtitle_track(
    app: AppHandle,
    store: State<'_, SettingsStore>,
    state: State<'_, PlayerState>,
    index: usize,
) -> Result<(), String> {
    SUBTITLES_ENABLED.store(true, Ordering::Release);
    store.update(&app, |settings| settings.subtitles_enabled = true);
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    runtime
        .switch_streams(StreamSelection {
            subtitle: Some(index),
            ..Default::default()
        })
        .map_err(|error| format!("Could not switch subtitle track: {error}"))?;
    notify(&app, "Subtitles on", stream_label(&runtime, index));
    remember_choice(&app, &runtime, None, Some(index));
    Ok(())
}

#[tauri::command]
async fn get_playback_speed(state: State<'_, PlayerState>) -> Result<f32, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?;
    Ok(runtime.clock().playback_rate())
}

#[tauri::command]
async fn set_playback_speed(
    app: AppHandle,
    store: State<'_, SettingsStore>,
    state: State<'_, PlayerState>,
    rate: f32,
) -> Result<(), String> {
    if !rate.is_finite() || !(0.25..=4.0).contains(&rate) {
        return Err("Speed must be between 0.25x and 4x.".to_string());
    }
    let changed = (store.get().playback_speed - rate).abs() > 0.001;
    store.update(&app, |settings| settings.playback_speed = rate);
    state
        .runtime
        .lock()
        .map_err(|_| "Media engine state is unavailable.".to_string())?
        .set_playback_rate(rate)
        .map_err(|error| format!("Could not change playback speed: {error}"))?;
    if changed {
        notify(&app, "Playback speed", Some(format!("{rate}×")));
    }
    Ok(())
}

/// When set, the fullscreen button hides the title bar at the window's current
/// size instead of entering true fullscreen.
static DYNAMIC_FULLSCREEN: AtomicBool = AtomicBool::new(false);
static ENTERED_DYNAMIC: AtomicBool = AtomicBool::new(false);

#[tauri::command]
fn get_settings(store: State<'_, SettingsStore>) -> Settings {
    store.get()
}

#[tauri::command]
fn set_subtitle_style(app: AppHandle, store: State<'_, SettingsStore>, style: SubtitleStyle) {
    store.update(&app, |settings| settings.subtitle_style = style);
}

#[tauri::command]
fn get_dynamic_fullscreen() -> bool {
    DYNAMIC_FULLSCREEN.load(Ordering::Acquire)
}

#[tauri::command]
fn set_dynamic_fullscreen(app: AppHandle, store: State<'_, SettingsStore>, enabled: bool) {
    DYNAMIC_FULLSCREEN.store(enabled, Ordering::Release);
    store.update(&app, |settings| settings.dynamic_fullscreen = enabled);
    notify(&app, if enabled { "Dynamic fullscreen on" } else { "Dynamic fullscreen off" }, None);
}

#[tauri::command]
fn exit_fullscreen(app: tauri::AppHandle) -> Result<(), String> {
    if window_frame::fullscreen_layout() {
        toggle_fullscreen(app)?;
    }
    Ok(())
}

#[tauri::command]
fn toggle_fullscreen(app: tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "The player window is unavailable.".to_string())?;
    let entering = !window_frame::fullscreen_layout();
    let follower = app.state::<glass_ui::HostFollower>();
    follower.settle_after(&[250, 400]);
    window_frame::set_fullscreen_layout(entering);
    let _ = app.emit("player:fullscreen", entering);
    // The mode chosen on entry decides how to leave, even if the setting changed.
    if entering {
        ENTERED_DYNAMIC.store(DYNAMIC_FULLSCREEN.load(Ordering::Acquire), Ordering::Release);
    }
    if ENTERED_DYNAMIC.load(Ordering::Acquire) {
        // Same window rect, no title bar: re-fit the video surface to it.
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        let mut client = RECT::default();
        unsafe { GetClientRect(HWND(hwnd.0 as *mut _), &mut client) }
            .map_err(|e| e.to_string())?;
        app.state::<Arc<VideoSurface>>().layout(
            hwnd.0 as isize,
            client.right - client.left,
            client.bottom - client.top,
        );
        Ok(())
    } else {
        window.set_fullscreen(entering).map_err(|e| e.to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let state = PlayerState::new().expect("failed to initialize Era media engine");
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch ("Open with" on a media file while Era runs)
            // hands its command line here; route the file into the player.
            if let Some(source) = media_arg(&argv) {
                open_from_shell(app.clone(), source, Duration::ZERO);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .manage(PreviewState(Mutex::new(None)))
        .manage(PlaylistState(Mutex::new(Playlist::default())))
        .manage(ControlsWindowInitLock(Mutex::new(())))
        .manage(MenuGlassManager::new())
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            initialize_controls_window,
            open_media,
            get_playlist,
            playlist_step,
            play_playlist_item,
            forget_track_memory,
            set_autoplay,
            pick_video,
            play_media,
            pause_media,
            seek_media,
            toggle_playback,
            seek_relative,
            set_muted,
            set_volume,
            toggle_fullscreen,
            exit_fullscreen,
            get_dynamic_fullscreen,
            get_settings,
            get_media_kind,
            set_subtitle_style,
            set_dynamic_fullscreen,
            get_tracks,
            select_audio_track,
            select_subtitle_track,
            set_subtitles_enabled,
            set_playback_speed,
            get_playback_speed,
            open_settings_window,
            updates::check_for_update,
            updates::install_update,
            open_quick_menu,
            show_quick_menu,
            hide_quick_menu,
            set_notifications_visible,
            preview_at,
            hide_preview,
            get_material,
            set_material,
            reset_material,
            glass_commands::position_menu_glass,
            glass_commands::animate_menu_glass,
            glass_commands::sync_menu_glasses,
            glass_commands::prewarm_menu_glass,
            glass_commands::set_ui_hit_rects,
            glass_commands::log_message,
        ])
        .build(tauri::generate_context!())
        .expect("failed to start Era");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            handle_exit(app_handle);
        }
    });
}
