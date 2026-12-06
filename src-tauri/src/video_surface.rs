//! Native video output: a child window under the title bar that the media
//! engine's Vulkan presenter draws into. The webview never touches video.

use media_playback_engine::renderer::{
    LatestFrameSlot, VulkanPresentConfig, VulkanPresentRenderer,
};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use std::{
    num::NonZeroIsize,
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::{
    core::w,
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, RegisterClassExW, SetWindowPos, ShowWindowAsync,
                HMENU, HTTRANSPARENT, HWND_TOP, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNA,
                WINDOW_EX_STYLE, WM_ERASEBKGND, WM_NCHITTEST, WNDCLASSEXW, WS_CHILD,
                WS_CLIPSIBLINGS,
            },
        },
    },
};


#[derive(Default)]
struct SignalState {
    frame: bool,
    resize: Option<(u32, u32)>,
    visibility: Option<bool>,
    stop: bool,
}

/// Wakes the render thread for new frames, size changes, or shutdown.
#[derive(Default)]
pub struct FrameSignal {
    state: Mutex<SignalState>,
    ready: Condvar,
}

impl FrameSignal {
    pub fn wake(&self) {
        self.update(|state| state.frame = true);
    }

    fn set_visible(&self, visible: bool) {
        self.update(|state| state.visibility = Some(visible));
    }

    fn resize(&self, width: u32, height: u32) {
        self.update(|state| state.resize = Some((width, height)));
    }

    fn stop(&self) {
        self.update(|state| state.stop = true);
    }

    fn update(&self, change: impl FnOnce(&mut SignalState)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        self.ready.notify_one();
    }

    fn wait(&self) -> SignalState {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self
            .ready
            .wait_while(guard, |state| {
                !(state.frame
                    || state.resize.is_some()
                    || state.visibility.is_some()
                    || state.stop)
            })
            .unwrap_or_else(PoisonError::into_inner);
        SignalState {
            frame: std::mem::take(&mut state.frame),
            resize: state.resize.take(),
            visibility: state.visibility.take(),
            stop: state.stop,
        }
    }
}

/// Where decoded frames arrive from the engine and how the surface is woken.
#[derive(Clone, Default)]
pub struct FrameFeed {
    pub slot: LatestFrameSlot,
    pub signal: Arc<FrameSignal>,
}

struct SurfaceHandle {
    hwnd: isize,
    hinstance: isize,
}

impl HasWindowHandle for SurfaceHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.hwnd).ok_or(HandleError::Unavailable)?;
        let mut handle = Win32WindowHandle::new(hwnd);
        handle.hinstance = NonZeroIsize::new(self.hinstance);
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

pub struct VideoSurface {
    hwnd: isize,
    signal: Arc<FrameSignal>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl VideoSurface {
    /// Creates the child window and starts the render thread. Must run on
    /// the thread that owns `parent`.
    pub fn create(
        parent: HWND,
        feed: FrameFeed,
        on_video_size: impl Fn(f64, f64) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<Self, String> {
        let (hwnd, hinstance) = unsafe {
            let module = GetModuleHandleW(None)
                .map_err(|error| format!("Could not get the module handle: {error}"))?;
            let hinstance = HINSTANCE(module.0);
            let class_name = w!("EraVideoSurface");
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(surface_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                return Err("Could not register the video surface window class.".to_string());
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                None,
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                parent,
                HMENU::default(),
                hinstance,
                None,
            )
            .map_err(|error| format!("Could not create the video surface: {error}"))?;
            (hwnd.0 as isize, hinstance.0 as isize)
        };

        let signal = feed.signal.clone();
        let thread = std::thread::Builder::new()
            .name("era-video-present".to_string())
            .spawn(move || {
                render_loop(
                    SurfaceHandle { hwnd, hinstance },
                    feed,
                    on_video_size,
                    on_error,
                )
            })
            .map_err(|error| format!("Could not start the video render thread: {error}"))?;

        Ok(Self {
            hwnd,
            signal,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Fits the surface to everything under the title bar and keeps it above
    /// the webview.
    pub fn layout(&self, parent: isize, width: i32, height: i32) {
        let scale = unsafe { GetDpiForWindow(HWND(parent as *mut _)) } as f64 / 96.0;
        let top = (crate::window_frame::visible_title_height() * scale).round() as i32;
        let width = width.max(1);
        let height = (height - top).max(1);
        unsafe {
            let _ = SetWindowPos(
                HWND(self.hwnd as *mut _),
                HWND_TOP,
                0,
                top,
                width,
                height,
                SWP_NOACTIVATE,
            );
        }
        self.signal.resize(width as u32, height as u32);
    }

    /// Shows or hides the surface. Hidden surfaces drop incoming frames, so an
    /// audio track opened after a video does not leave the old frame behind.
    pub fn set_visible(&self, visible: bool) {
        self.signal.set_visible(visible);
    }

    pub fn shutdown(&self) {
        self.signal.stop();
        let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(1);
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

fn render_loop(
    target: SurfaceHandle,
    feed: FrameFeed,
    on_video_size: impl Fn(f64, f64),
    on_error: impl Fn(String),
) {
    let mut renderer = match VulkanPresentRenderer::new(&target, VulkanPresentConfig::default()) {
        Ok(renderer) => renderer,
        Err(error) => {
            on_error(format!("Could not start the video renderer: {error}"));
            return;
        }
    };

    let mut last_frame = None;
    let mut shown = false;
    let mut visible = true;
    let mut last_size: Option<(f64, f64)> = None;

    loop {
        let signal = feed.signal.wait();
        if signal.stop {
            break;
        }

        if let Some(show) = signal.visibility {
            visible = show;
            if !show {
                shown = false;
                last_frame = None;
                unsafe {
                    let _ = ShowWindowAsync(HWND(target.hwnd as *mut _), SW_HIDE);
                }
            }
        }

        let mut redraw = false;
        if let Some((width, height)) = signal.resize {
            if let Err(error) = renderer.resize(width, height) {
                eprintln!("Video surface resize failed: {error}");
            }
            redraw = true;
        }
        if visible {
            if let Some(frame) = feed.slot.take() {
                let (num, den) = frame.sample_aspect_ratio;
                let sar = if num > 0 && den > 0 {
                    f64::from(num) / f64::from(den)
                } else {
                    1.0
                };
                let size = (f64::from(frame.width) * sar, f64::from(frame.height));
                if last_size != Some(size) {
                    last_size = Some(size);
                    on_video_size(size.0, size.1);
                }
                if !shown {
                    shown = true;
                    unsafe {
                        let _ = ShowWindowAsync(HWND(target.hwnd as *mut _), SW_SHOWNA);
                    }
                }
                last_frame = Some(frame);
                redraw = true;
            }
        } else {
            let _ = feed.slot.take();
        }
        if redraw && visible {
            if let Some(frame) = &last_frame {
                if let Err(error) = renderer.present_frame(frame) {
                    eprintln!("Video present failed: {error}");
                }
            }
        }
    }
}
