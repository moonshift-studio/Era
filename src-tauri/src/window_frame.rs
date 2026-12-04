use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    OnceLock,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{GetClientRect, GetWindowRect, WM_EXITSIZEMOVE, WM_SIZE, WM_SIZING},
    },
};

pub const TITLE_BAR_HEIGHT: f64 = 32.0;

const SUBCLASS_ID: usize = 0x4552_4131;
const WMSZ_LEFT: u32 = 1;
const WMSZ_RIGHT: u32 = 2;
const WMSZ_TOP: u32 = 3;
const WMSZ_TOPLEFT: u32 = 4;
const WMSZ_TOPRIGHT: u32 = 5;
const WMSZ_BOTTOM: u32 = 6;

static ASPECT_BITS: AtomicU64 = AtomicU64::new(0);
static SIZING: AtomicBool = AtomicBool::new(false);
static SIZING_HOOK: OnceLock<Box<dyn Fn(RECT) + Send + Sync>> = OnceLock::new();
static SIZING_FINISHED_HOOK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

static SIZE_HOOK: OnceLock<Box<dyn Fn(isize, i32, i32) + Send + Sync>> = OnceLock::new();

/// Registers a callback receiving the window handle and new client size
/// after every size change, on the window's own thread.
pub fn set_size_hook(hook: impl Fn(isize, i32, i32) + Send + Sync + 'static) {
    let _ = SIZE_HOOK.set(Box::new(hook));
}

pub fn is_sizing() -> bool {
    SIZING.load(Ordering::Relaxed)
}

/// Registers a callback run once a resize drag has ended and the window has
/// its final geometry.
pub fn set_sizing_finished_hook(hook: impl Fn() + Send + Sync + 'static) {
    let _ = SIZING_FINISHED_HOOK.set(Box::new(hook));
}

/// Registers a callback receiving the window rect a resize drag is about to
/// apply, so dependent native windows can move in the same step.
pub fn set_sizing_hook(hook: impl Fn(RECT) + Send + Sync + 'static) {
    let _ = SIZING_HOOK.set(Box::new(hook));
}

pub fn set_aspect(aspect: f64) {
    ASPECT_BITS.store(aspect.to_bits(), Ordering::Relaxed);
}

static FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Fullscreen hides the title bar, so the video takes the whole client area.
pub fn set_fullscreen_layout(fullscreen: bool) {
    FULLSCREEN.store(fullscreen, Ordering::Relaxed);
}

pub fn visible_title_height() -> f64 {
    if FULLSCREEN.load(Ordering::Relaxed) {
        0.0
    } else {
        TITLE_BAR_HEIGHT
    }
}

pub fn fullscreen_layout() -> bool {
    FULLSCREEN.load(Ordering::Relaxed)
}

fn aspect() -> Option<f64> {
    let aspect = f64::from_bits(ASPECT_BITS.load(Ordering::Relaxed));
    (aspect.is_finite() && aspect > 0.0).then_some(aspect)
}

/// Adjusts a window rect being dragged so its video area keeps `aspect`.
/// `chrome_*` is everything that is not video: borders plus the title bar.
fn constrain(rect: &mut RECT, edge: u32, aspect: f64, chrome_w: i32, chrome_h: i32) {
    let content_w = (rect.right - rect.left - chrome_w).max(1);
    let content_h = (rect.bottom - rect.top - chrome_h).max(1);
    let height_for_width = (content_w as f64 / aspect).round() as i32 + chrome_h;
    let width_for_height = (content_h as f64 * aspect).round() as i32 + chrome_w;

    match edge {
        WMSZ_LEFT | WMSZ_RIGHT => rect.bottom = rect.top + height_for_width,
        WMSZ_TOP | WMSZ_BOTTOM => rect.right = rect.left + width_for_height,
        _ => {
            // A corner follows whichever dimension the user dragged further.
            if content_h as f64 > content_w as f64 / aspect {
                if matches!(edge, WMSZ_TOPLEFT | 7) {
                    rect.left = rect.right - width_for_height;
                } else {
                    rect.right = rect.left + width_for_height;
                }
            } else if matches!(edge, WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
                rect.top = rect.bottom - height_for_width;
            } else {
                rect.bottom = rect.top + height_for_width;
            }
        }
    }
}

unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    _ref_data: usize,
) -> LRESULT {
    if message == WM_SIZE {
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        let width = (lparam.0 & 0xFFFF) as i32;
        let height = ((lparam.0 >> 16) & 0xFFFF) as i32;
        if width > 0 && height > 0 {
            if let Some(hook) = SIZE_HOOK.get() {
                hook(hwnd.0 as isize, width, height);
            }
        }
        return result;
    }
    if message == WM_EXITSIZEMOVE && SIZING.swap(false, Ordering::Relaxed) {
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if let Some(hook) = SIZING_FINISHED_HOOK.get() {
            hook();
        }
        return result;
    }
    if message == WM_SIZING {
        SIZING.store(true, Ordering::Relaxed);
        let sizing = &mut *(lparam.0 as *mut RECT);
        if let Some(aspect) = aspect() {
            let mut window = RECT::default();
            let mut client = RECT::default();
            if GetWindowRect(hwnd, &mut window).is_ok() && GetClientRect(hwnd, &mut client).is_ok()
            {
                let scale = GetDpiForWindow(hwnd) as f64 / 96.0;
                let title = (visible_title_height() * scale).round() as i32;
                let chrome_w = (window.right - window.left) - (client.right - client.left);
                let chrome_h = (window.bottom - window.top) - (client.bottom - client.top) + title;
                constrain(sizing, wparam.0 as u32, aspect, chrome_w, chrome_h);
            }
        }
        if let Some(hook) = SIZING_HOOK.get() {
            hook(*sizing);
        }
        return LRESULT(1);
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

pub fn install_aspect_lock(hwnd: isize) -> Result<(), String> {
    unsafe {
        SetWindowSubclass(HWND(hwnd as *mut _), Some(frame_proc), SUBCLASS_ID, 0)
            .ok()
            .map_err(|error| format!("Could not subclass the player window: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(width: i32, height: i32) -> RECT {
        RECT {
            left: 100,
            top: 100,
            right: 100 + width,
            bottom: 100 + height,
        }
    }

    #[test]
    fn side_edges_derive_height_from_width() {
        let mut dragged = rect(1600, 500);
        constrain(&mut dragged, WMSZ_RIGHT, 16.0 / 9.0, 0, 32);
        assert_eq!(dragged.bottom - dragged.top, 900 + 32);
    }

    #[test]
    fn vertical_edges_derive_width_from_video_height() {
        let mut dragged = rect(500, 932);
        constrain(&mut dragged, WMSZ_BOTTOM, 16.0 / 9.0, 0, 32);
        assert_eq!(dragged.right - dragged.left, 1600);
    }

    #[test]
    fn top_corners_keep_the_bottom_edge_fixed() {
        let mut dragged = rect(1600, 500);
        constrain(&mut dragged, WMSZ_TOPRIGHT, 16.0 / 9.0, 0, 32);
        assert_eq!(dragged.bottom, 600);
        assert_eq!(dragged.bottom - dragged.top, 932);
    }
}
