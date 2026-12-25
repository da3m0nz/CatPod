//! Frameless windows, after RoozPod: no title bar, rounded corners (Windows 11),
//! the window shadow kept, and round glass buttons for minimize, maximize and
//! close drawn by the window itself. Windows keeps its own snap, resize and
//! minimize behaviour because the window keeps its normal styles; only the
//! caption is taken away, in WM_NCCALCSIZE.

use super::gfx::{point, rect, Canvas, Palette};
use super::i18n::{t, S};
use crate::icons::Icon;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Diameter of a round button, and the gap between two, in DIPs.
pub const BUTTON: f32 = 32.0;
pub const GAP: f32 = 8.0;
/// How far in from the window edge the pointer resizes it.
const RESIZE: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Close,
    Maximize,
    Minimize,
    /// Opens the Settings window (as RoozPod's gear button).
    Settings,
}

impl Button {
    pub fn label(self, maximized: bool) -> &'static str {
        match self {
            Button::Close => t(S::WindowClose),
            Button::Maximize if maximized => t(S::WindowRestore),
            Button::Maximize => t(S::WindowMaximize),
            Button::Minimize => t(S::WindowMinimize),
            Button::Settings => t(S::Settings),
        }
    }
}

/// Called once after the window is created.
pub fn setup(hwnd: HWND) {
    unsafe {
        // Rounded corners on Windows 11 (ignored on Windows 10).
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        // A one-pixel frame keeps the shadow once the caption is gone.
        let margins = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        // Make Windows ask for the new frame now.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub fn is_maximized(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd).as_bool() }
}

/// Handles the frame messages. `caption` says whether a client point (in DIPs)
/// is empty space that drags the window. Returns `None` for other messages.
pub fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, resizable: bool, caption: impl Fn(f32, f32) -> bool) -> Option<LRESULT> {
    match message {
        WM_NCCALCSIZE if wparam.0 != 0 => {
            // The whole window is client area. A maximized window hangs over the
            // screen edge by its frame width, so pull it back in.
            if is_maximized(hwnd) {
                unsafe {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(hwnd).max(96);
                    let frame = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let r = &mut params.rgrc[0];
                    r.left += frame;
                    r.top += frame;
                    r.right -= frame;
                    r.bottom -= frame;
                }
            }
            Some(LRESULT(0))
        }
        WM_NCHITTEST => {
            let mut p = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
            let mut window = RECT::default();
            unsafe {
                let _ = GetWindowRect(hwnd, &mut window);
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
            }
            let scale = unsafe { GetDpiForWindow(hwnd).max(96) } as f32 / 96.0;
            let (x, y) = (p.x as f32 / scale, p.y as f32 / scale);
            let (w, h) = ((window.right - window.left) as f32 / scale, (window.bottom - window.top) as f32 / scale);
            if resizable && !is_maximized(hwnd) {
                let (left, right, top, bottom) = (x < RESIZE, x >= w - RESIZE, y < RESIZE, y >= h - RESIZE);
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, ..) => HTLEFT,
                    (_, true, ..) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (.., true) => HTBOTTOM,
                    _ => HTNOWHERE,
                };
                if hit != HTNOWHERE {
                    return Some(LRESULT(hit as isize));
                }
            }
            Some(LRESULT(if caption(x, y) { HTCAPTION } else { HTCLIENT } as isize))
        }
        // A window that can't be resized doesn't maximize on a double-click either.
        WM_NCLBUTTONDBLCLK if wparam.0 as u32 == HTCAPTION && !resizable => Some(LRESULT(0)),
        _ => None,
    }
}

/// Where the buttons go: a row at the top, at the logical end (right in
/// English, left in Persian once mirrored). `top` is the row's centre line.
pub fn button_rects(buttons: &[Button], width: f32, end_pad: f32, center_y: f32) -> Vec<(Button, D2D_RECT_F)> {
    let mut right = width - end_pad;
    buttons
        .iter()
        .map(|&b| {
            let r = rect(right - BUTTON, center_y - BUTTON / 2.0, right, center_y + BUTTON / 2.0);
            right -= BUTTON + GAP;
            (b, r)
        })
        .collect()
}

/// A round glass button with a Fluent icon. `r` is already mirrored.
pub fn draw_button(canvas: &Canvas, palette: &Palette, button: Button, r: D2D_RECT_F, hovered: bool, pressed: bool, maximized: bool) {
    let center = point((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let radius = (r.right - r.left) / 2.0;
    let close = button == Button::Close;
    let fill = if close && hovered {
        palette.error.alpha(if pressed { 0.32 } else { 0.2 })
    } else if pressed {
        palette.selected.alpha(palette.selected.1 * 1.8)
    } else if hovered {
        palette.selected.alpha(palette.selected.1 * 1.4)
    } else {
        palette.selected
    };
    canvas.disc(center, radius, fill);
    let icon = match button {
        Button::Close => Icon::Close,
        Button::Maximize if maximized => Icon::Restore,
        Button::Maximize => Icon::Maximize,
        Button::Minimize => Icon::Minimize,
        Button::Settings => Icon::Settings,
    };
    let color = if close && hovered { palette.error } else if hovered { palette.text } else { palette.muted };
    if button == Button::Minimize {
        // A thin dash is drawn as a line: some Direct2D builds drop a fill this flat.
        canvas.fill(rect(center.x - 5.5, center.y - 0.5, center.x + 5.5, center.y + 0.5), 0.0, color);
    } else {
        canvas.icon(icon, center, 16.0, color, false);
    }
}

/// Runs a button's action.
pub fn press(hwnd: HWND, button: Button, close: impl FnOnce()) {
    unsafe {
        match button {
            Button::Close => close(),
            Button::Maximize => {
                let _ = ShowWindow(hwnd, if is_maximized(hwnd) { SW_RESTORE } else { SW_MAXIMIZE });
            }
            Button::Minimize => {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
            Button::Settings => super::settings_window::show(),
        }
    }
}
