//! The endless game window: the cat runs along the road and jumps over sprouts.
//! The rules live in `crate::game`; this file only shows them.

use super::app;
use super::chrome::{self, Button};
use super::gfx::{self, rect, Canvas, Color, Face, Graphics, Palette};
use super::i18n::{self, t, S};
use super::runner::{self, Image};
use super::util::{pcwstr, wide};
use crate::game::{Cat, Game, Road, Status, ROAD_TILES};
use std::cell::RefCell;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "CatPod.Game";
const TIMER_TICK: usize = 1;
const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 264.0;
const ROAD_TOP: f32 = 208.0;
const CAT_LEFT: f32 = 120.0;
const CAT_TOP: f32 = 138.0;
/// The window's own head: the title and the round buttons, above the road.
const HEAD: f32 = 64.0;
const BUTTONS: [Button; 2] = [Button::Close, Button::Minimize];

const RUNNING: [&[u8]; 5] = [
    include_bytes!("../../assets/game/cat_running_0.png"),
    include_bytes!("../../assets/game/cat_running_1.png"),
    include_bytes!("../../assets/game/cat_running_2.png"),
    include_bytes!("../../assets/game/cat_running_3.png"),
    include_bytes!("../../assets/game/cat_running_4.png"),
];
const JUMPING: [&[u8]; 10] = [
    include_bytes!("../../assets/game/cat_jumping_0.png"),
    include_bytes!("../../assets/game/cat_jumping_1.png"),
    include_bytes!("../../assets/game/cat_jumping_2.png"),
    include_bytes!("../../assets/game/cat_jumping_3.png"),
    include_bytes!("../../assets/game/cat_jumping_4.png"),
    include_bytes!("../../assets/game/cat_jumping_5.png"),
    include_bytes!("../../assets/game/cat_jumping_6.png"),
    include_bytes!("../../assets/game/cat_jumping_7.png"),
    include_bytes!("../../assets/game/cat_jumping_8.png"),
    include_bytes!("../../assets/game/cat_jumping_9.png"),
];
const ROADS: [&[u8]; 4] = [
    include_bytes!("../../assets/game/road_flat.png"),
    include_bytes!("../../assets/game/road_hill.png"),
    include_bytes!("../../assets/game/road_crater.png"),
    include_bytes!("../../assets/game/road_sprout.png"),
];

struct Art {
    running: Vec<Image>,
    jumping: Vec<Image>,
    roads: Vec<Image>,
}

impl Art {
    /// The art is drawn in black; it takes the text colour so it reads in light and dark.
    fn new(color: Color) -> Art {
        let rgb = [(color.0 >> 16) as u8, (color.0 >> 8) as u8, color.0 as u8];
        let load = |frames: &[&[u8]]| frames.iter().filter_map(|b| runner::decode_png(b)).map(|i| runner::tint(&i, rgb)).collect();
        Art { running: load(&RUNNING), jumping: load(&JUMPING), roads: load(&ROADS) }
    }
}

struct Window {
    hwnd: HWND,
    graphics: Graphics,
    palette: Palette,
    art: Art,
    game: Game,
    saved_best: u32,
    scale: f32,
    hover: Option<Button>,
    pressed: Option<Button>,
}

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    WINDOW.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

/// Opens the game, or brings it to the front if it is already open.
pub fn show() {
    if let Some(hwnd) = with(|w| w.hwnd) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let Ok(graphics) = Graphics::new() else { return };
    let settings = app::settings();
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = wide(CLASS);
        let icon = LoadIconW(instance, PCWSTR(1 as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: pcwstr(&class),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = wide(t(S::Game));
        // Normal styles (so Windows still minimizes and animates it); the
        // caption itself is removed in WM_NCCALCSIZE.
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            pcwstr(&class),
            pcwstr(&title),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            600,
            300,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        let dark = app::dark_ui(settings.theme);
        let palette = Palette::new(dark);
        let seed = super::util::now_filetime() as u64;
        let window = Window {
            hwnd,
            graphics,
            palette,
            art: Art::new(palette.text),
            game: Game::new(settings.high_score, seed),
            saved_best: settings.high_score,
            scale: GetDpiForWindow(hwnd).max(96) as f32 / 96.0,
            hover: None,
            pressed: None,
        };
        chrome::setup(hwnd);
        WINDOW.with(|w| *w.borrow_mut() = Some(window));
        with(|w| {
            w.apply_theme();
            w.fit();
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        SetTimer(hwnd, TIMER_TICK, 100, None);
    }
}

pub fn settings_changed() {
    with(|w| w.apply_theme());
}

impl Window {
    fn apply_theme(&mut self) {
        self.palette = Palette::new(app::dark_ui(app::settings().theme));
        self.art = Art::new(self.palette.text);
        let p = self.palette;
        unsafe {
            let dark = BOOL::from(p.dark);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let caption = p.background.colorref();
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let text = p.text.colorref();
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_TEXT_COLOR, &text as *const _ as _, 4);
            let title = wide(t(S::Game));
            let _ = SetWindowTextW(self.hwnd, pcwstr(&title));
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    /// Sizes the window so its client area is 600 × 264 DIPs, centred on its monitor.
    fn fit(&self) {
        unsafe {
            // Frameless: the window is all client area.
            let (w, h) = ((WIDTH * self.scale) as i32, ((HEAD + HEIGHT) * self.scale) as i32);
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let work = info.rcWork;
            let x = work.left + (work.right - work.left - w) / 2;
            let y = work.top + (work.bottom - work.top - h) / 2;
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER);
        }
    }

    /// The round buttons, mirrored for right-to-left layouts.
    fn button_rects(&self) -> Vec<(Button, windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F)> {
        let rtl = i18n::is_rtl();
        chrome::button_rects(&BUTTONS, WIDTH, 20.0, HEAD / 2.0 + 4.0)
            .into_iter()
            .map(|(b, r)| (b, if rtl { rect(WIDTH - r.right, r.top, WIDTH - r.left, r.bottom) } else { r }))
            .collect()
    }

    fn button_at(&self, x: f32, y: f32) -> Option<Button> {
        self.button_rects().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(b, _)| b)
    }

    fn tick(&mut self) {
        if self.game.tick() && self.game.best > self.saved_best {
            self.saved_best = self.game.best;
            let best = self.game.best;
            app::update_settings(|s| s.high_score = best);
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn press(&mut self) {
        let starting = self.game.status != Status::Playing;
        self.game.press();
        if starting {
            self.saved_best = self.saved_best.max(self.game.best);
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn paint(&self, hdc: HDC) {
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let Some(canvas) = self.graphics.begin(hdc, &client) else { return };
        unsafe {
            canvas.target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 {
                M11: self.scale,
                M12: 0.0,
                M21: 0.0,
                M22: self.scale,
                M31: 0.0,
                M32: 0.0,
            });
        }
        let p = self.palette;
        canvas.clear(p.background);
        self.draw_head(&canvas);
        unsafe {
            canvas.target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 {
                M11: self.scale,
                M12: 0.0,
                M21: 0.0,
                M22: self.scale,
                M31: 0.0,
                M32: HEAD * self.scale,
            });
        }
        for (i, road) in self.game.roads.iter().take(ROAD_TILES).enumerate() {
            let index = match road {
                Road::Flat => 0,
                Road::Hill => 1,
                Road::Crater => 2,
                Road::Sprout => 3,
            };
            if let Some(image) = self.art.roads.get(index) {
                let x = i as f32 * 30.0;
                canvas.bitmap(image, rect(x, ROAD_TOP, x + 30.0, ROAD_TOP + 50.0), 1.0);
            }
        }
        let frame = match self.game.cat {
            Cat::Running(f) => self.art.running.get(f as usize),
            Cat::Jumping(f) => self.art.jumping.get(f as usize),
        };
        if let Some(image) = frame {
            canvas.bitmap(image, rect(CAT_LEFT, CAT_TOP, CAT_LEFT + 120.0, CAT_TOP + 100.0), 1.0);
        }
        self.draw_score(&canvas);
        if self.game.status != Status::Playing {
            self.draw_message(&canvas);
        }
        canvas.end();
    }

    fn draw_head(&self, canvas: &Canvas) {
        let p = self.palette;
        let rtl = i18n::is_rtl();
        if let Some(format) = self.graphics.format(20.0, Face::Semibold, rtl) {
            canvas.text_side(t(S::Game), &format, rect(24.0, 20.0, WIDTH - 24.0, HEAD + 4.0), p.text, rtl, rtl);
        }
        for (button, r) in self.button_rects() {
            let hovered = self.hover == Some(button);
            chrome::draw_button(canvas, &p, button, r, hovered, hovered && self.pressed == Some(button), false);
        }
    }

    fn draw_score(&self, canvas: &Canvas) {
        let p = self.palette;
        let score = i18n::localize_digits(&format!("{:03}", self.game.score));
        let text = if self.game.status == Status::GameOver || self.game.best > 0 {
            let best = i18n::localize_digits(&format!("{:03}", self.game.best));
            format!("{} {best}   {score}", t(S::GameBest))
        } else {
            score
        };
        let Some(format) = self.graphics.format(15.0, Face::Medium, i18n::is_rtl()) else { return };
        let r = rect(24.0, 16.0, WIDTH - 24.0, 48.0);
        let Some(layout) = self.graphics.layout(&text, &format, r.right - r.left, r.bottom - r.top) else { return };
        gfx::literal(&self.graphics, &layout, text.encode_utf16().count() as u32, true);
        unsafe {
            let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
        }
        canvas.layout(&layout, gfx::point(r.left, r.top), p.text);
    }

    fn draw_message(&self, canvas: &Canvas) {
        let p = self.palette;
        canvas.fill(rect(0.0, 0.0, WIDTH, HEIGHT), 0.0, p.background.alpha(0.82));
        let (title, hint) = match self.game.status {
            Status::GameOver if self.game.score > 0 && self.game.score >= self.game.best => (t(S::GameRecord), t(S::GamePress)),
            Status::GameOver => (t(S::GameOver), t(S::GamePress)),
            _ => (t(S::GamePress), t(S::GameHint)),
        };
        let rtl = i18n::is_rtl();
        let middle = HEIGHT / 2.0;
        if let Some(format) = self.graphics.format(17.0, Face::Semibold, rtl) {
            canvas.text(title, &format, rect(24.0, middle - 32.0, WIDTH - 24.0, middle), p.text, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        if let Some(format) = self.graphics.format(13.0, Face::Regular, rtl) {
            canvas.text(hint, &format, rect(24.0, middle + 4.0, WIDTH - 24.0, middle + 28.0), p.muted, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
    }
}

fn mouse(lparam: LPARAM, scale: f32) -> (f32, f32) {
    ((lparam.0 & 0xFFFF) as i16 as f32 / scale, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale)
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let caption = |x: f32, y: f32| {
        WINDOW.with(|cell| cell.try_borrow().ok().and_then(|w| w.as_ref().map(|w| y < HEAD && w.button_at(x, y).is_none()))).unwrap_or(false)
    };
    if let Some(result) = chrome::handle(hwnd, message, wparam, lparam, false, caption) {
        return result;
    }
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                with(|w| w.paint(hdc));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_TIMER if wparam.0 == TIMER_TICK => {
                with(|w| w.tick());
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                if key == VK_SPACE || key == VK_UP || key == VK_RETURN {
                    with(|w| w.press());
                } else if key == VK_ESCAPE {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE => {
                let _ = SetFocus(hwnd);
                LRESULT(0)
            }
            WM_GETDLGCODE => LRESULT(DLGC_WANTALLKEYS as isize),
            WM_MOUSEMOVE => {
                with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    let hover = w.button_at(x, y);
                    if hover != w.hover {
                        w.hover = hover;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut track);
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with(|w| {
                    w.hover = None;
                    let _ = InvalidateRect(hwnd, None, false);
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(hwnd);
                with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    match w.button_at(x, y) {
                        Some(button) => w.pressed = Some(button),
                        None if y >= HEAD => w.press(),
                        None => {}
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let click = with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    let pressed = w.pressed.take();
                    (pressed.is_some() && pressed == w.button_at(x, y)).then_some(pressed).flatten()
                })
                .flatten();
                if let Some(button) = click {
                    chrome::press(hwnd, button, || {
                        let _ = DestroyWindow(hwnd);
                    });
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                with(|w| {
                    w.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                    w.fit();
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(hwnd, TIMER_TICK);
                WINDOW.with(|w| {
                    if let Ok(mut w) = w.try_borrow_mut() {
                        w.take();
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
