//! The Settings window, in the style of the other YoRHa Software apps
//! (RoozPod's frameless window and round buttons, Yorify's colours): a page
//! head, section tabs, and cards of rows with switches and segmented choices.
//! Everything is drawn with Direct2D; the keyboard works throughout (Tab,
//! arrows, Space, Ctrl+Tab, Esc).

use super::app;
use super::chrome::{self, Button};
use super::gfx::{point, rect, Canvas, Color, Face, Graphics, Palette};
use super::i18n::{self, t, S};
use super::runner::{self, Image};
use super::settings::{tip, LanguageChoice, Settings, SpeedSource, Theme};
use super::util::{pcwstr, wide};
use crate::icons::Icon;
use std::cell::RefCell;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "CatPod.Settings";
const TIMER_ANIMATE: usize = 1;
const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 540.0;
const PAD: f32 = 24.0;
const TOP: f32 = 20.0;
const TITLE_H: f32 = 32.0;
const TABS_TOP: f32 = 72.0;
const TABS_H: f32 = 36.0;
const CONTENT_TOP: f32 = 128.0;
/// Page content scrolls under the tabs, from here down.
const VIEW_TOP: f32 = TABS_TOP + TABS_H + 8.0;
const WHEEL_STEP: f32 = 56.0;
const CARD_PAD: f32 = 16.0;
const CARD_R: f32 = 18.0;
const ROW: f32 = 52.0;
const SEGMENT_H: f32 = 32.0;
const BUTTON_H: f32 = 32.0;
const GAP: f32 = 16.0;
const WINDOW_BUTTONS: [Button; 2] = [Button::Close, Button::Minimize];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    General,
    Runner,
    Tooltip,
    Search,
    About,
}

const TABS: [Tab; 5] = [Tab::General, Tab::Runner, Tab::Tooltip, Tab::Search, Tab::About];

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::General => t(S::SectionGeneral),
            Tab::Runner => t(S::Runner),
            Tab::Tooltip => t(S::SectionTooltip),
            Tab::Search => t(S::SectionSearch),
            Tab::About => t(S::SectionAbout),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    Theme,
    Language,
    Temperature,
    Source,
    Fps,
}

impl Choice {
    fn options(self) -> Vec<String> {
        match self {
            Choice::Theme => vec![t(S::ThemeSystem).into(), t(S::ThemeLight).into(), t(S::ThemeDark).into()],
            Choice::Language => vec![t(S::LanguageSystem).into(), "English".into(), "فارسی".into()],
            Choice::Temperature => vec![t(S::Celsius).into(), t(S::Fahrenheit).into()],
            Choice::Source => vec![t(S::SourceCpu).into(), t(S::SourceGpu).into(), t(S::SourceMemory).into()],
            Choice::Fps => app::FPS.iter().map(|f| i18n::localize_digits(&format!("{f} fps"))).collect(),
        }
    }

    fn selected(self, s: &Settings) -> usize {
        match self {
            Choice::Theme => [Theme::System, Theme::Light, Theme::Dark].iter().position(|v| *v == s.theme).unwrap_or(0),
            Choice::Language => [LanguageChoice::System, LanguageChoice::English, LanguageChoice::Persian].iter().position(|v| *v == s.language).unwrap_or(0),
            Choice::Temperature => s.fahrenheit as usize,
            Choice::Source => [SpeedSource::Cpu, SpeedSource::Gpu, SpeedSource::Memory].iter().position(|v| *v == s.speed_source).unwrap_or(0),
            Choice::Fps => app::FPS.iter().position(|v| *v == s.max_fps).unwrap_or(0),
        }
    }

    fn apply(self, index: usize) {
        match self {
            Choice::Theme => app::set_theme([Theme::System, Theme::Light, Theme::Dark][index.min(2)]),
            Choice::Language => app::set_language([LanguageChoice::System, LanguageChoice::English, LanguageChoice::Persian][index.min(2)]),
            Choice::Temperature => app::set_fahrenheit(index == 1),
            Choice::Source => app::set_speed_source([SpeedSource::Cpu, SpeedSource::Gpu, SpeedSource::Memory][index.min(2)]),
            Choice::Fps => app::set_max_fps(app::FPS[index.min(app::FPS.len() - 1)]),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Switch {
    Login,
    Updates,
    History,
    Tip(u32),
}

impl Switch {
    fn on(self, s: &Settings) -> bool {
        match self {
            Switch::Login => s.open_at_login,
            Switch::Updates => s.check_updates,
            Switch::History => s.keep_history,
            Switch::Tip(bit) => s.tooltip & bit != 0,
        }
    }

    fn toggle(self, s: &Settings) {
        let on = !self.on(s);
        match self {
            Switch::Login => app::set_open_at_login(on),
            Switch::Updates => app::set_check_updates(on),
            Switch::History => app::set_keep_history(on),
            Switch::Tip(bit) => app::set_tooltip_item(bit, on),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    AddRunner,
    Rebuild,
    Tips,
}

/// Anything that reacts to the pointer or the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Control {
    Window(Button),
    Tab(usize),
    Choice(Choice, usize),
    Switch(Switch),
    Runner(usize),
    Action(Action),
}

/// What the page shows, in left-to-right coordinates (mirrored when drawn).
enum Element {
    Card(D2D_RECT_F),
    Divider(f32, f32, f32),
    Label { text: String, icon: Option<Icon>, r: D2D_RECT_F },
    Text { text: String, r: D2D_RECT_F, size: f32, face: Face, muted: bool, center: bool },
    Track(D2D_RECT_F),
    Segment { control: Control, text: String, on: bool, r: D2D_RECT_F },
    Switch { control: Control, on: bool, r: D2D_RECT_F },
    Runner { control: Control, index: usize, name: String, on: bool, r: D2D_RECT_F },
    Button { control: Control, text: String, r: D2D_RECT_F },
    Keycap { text: String, r: D2D_RECT_F },
    Hero(D2D_RECT_F),
}

impl Element {
    fn bottom(&self) -> f32 {
        match self {
            Element::Card(r) | Element::Track(r) | Element::Hero(r) | Element::Label { r, .. } | Element::Text { r, .. } | Element::Keycap { r, .. } => r.bottom,
            Element::Segment { r, .. } | Element::Switch { r, .. } | Element::Runner { r, .. } | Element::Button { r, .. } => r.bottom,
            Element::Divider(y, _, _) => *y + 1.0,
        }
    }

    fn control(&self) -> Option<(Control, D2D_RECT_F)> {
        match self {
            Element::Segment { control, r, .. } | Element::Switch { control, r, .. } | Element::Runner { control, r, .. } | Element::Button { control, r, .. } => {
                Some((*control, *r))
            }
            _ => None,
        }
    }
}

struct RunnerArt {
    key: String,
    name: String,
    frames: Vec<Image>,
}

struct Window {
    hwnd: HWND,
    graphics: Graphics,
    palette: Palette,
    scale: f32,
    rtl: bool,
    tab: Tab,
    runners: Vec<RunnerArt>,
    frame: usize,
    /// How far the page is scrolled, in DIPs.
    scroll: f32,
    hover: Option<Control>,
    pressed: Option<Control>,
    focus: Option<Control>,
    /// The focus ring shows only after a key press, as in browsers.
    focus_visible: bool,
}

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    WINDOW.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

fn rgb(color: Color) -> [u8; 3] {
    [(color.0 >> 16) as u8, (color.0 >> 8) as u8, color.0 as u8]
}

fn load_runners(color: Color) -> Vec<RunnerArt> {
    app::runners()
        .into_iter()
        .map(|(key, name)| {
            let frames = runner::Art::load(&key).tinted(rgb(color));
            RunnerArt { key, name, frames }
        })
        .collect()
}

/// Opens the window, or brings it to the front.
pub fn show() {
    if let Some(hwnd) = with(|w| w.hwnd) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let Ok(graphics) = Graphics::new() else { return };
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
        let title = wide(t(S::Settings));
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            pcwstr(&class),
            pcwstr(&title),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            560,
            540,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        let palette = Palette::new(app::dark_ui(app::settings().theme));
        let window = Window {
            hwnd,
            graphics,
            palette,
            scale: GetDpiForWindow(hwnd).max(96) as f32 / 96.0,
            rtl: i18n::is_rtl(),
            tab: Tab::General,
            runners: load_runners(palette.text),
            frame: 0,
            scroll: 0.0,
            hover: None,
            pressed: None,
            focus: None,
            focus_visible: false,
        };
        WINDOW.with(|w| *w.borrow_mut() = Some(window));
        chrome::setup(hwnd);
        with(|w| {
            w.apply_theme();
            w.fit();
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        SetTimer(hwnd, TIMER_ANIMATE, 100, None);
    }
}

/// Called when any setting changes, here or elsewhere.
pub fn settings_changed() {
    with(|w| {
        w.apply_theme();
        w.scroll_to(w.scroll);
        unsafe {
            let _ = InvalidateRect(w.hwnd, None, false);
        }
    });
}

impl Window {
    fn apply_theme(&mut self) {
        let palette = Palette::new(app::dark_ui(app::settings().theme));
        if palette.text.0 != self.palette.text.0 || self.runners.is_empty() {
            self.runners = load_runners(palette.text);
        }
        self.palette = palette;
        self.rtl = i18n::is_rtl();
        unsafe {
            let dark = BOOL::from(palette.dark);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let title = wide(t(S::Settings));
            let _ = SetWindowTextW(self.hwnd, pcwstr(&title));
        }
    }

    /// WIDTH × HEIGHT DIPs, centred on the monitor under the pointer.
    fn fit(&self) {
        unsafe {
            let (w, h) = ((WIDTH * self.scale) as i32, (HEIGHT * self.scale) as i32);
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let work = info.rcWork;
            let x = work.left + (work.right - work.left - w) / 2;
            let y = work.top + (work.bottom - work.top - h) / 2;
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER);
        }
    }

    fn mirror(&self, r: D2D_RECT_F) -> D2D_RECT_F {
        if self.rtl {
            rect(WIDTH - r.right, r.top, WIDTH - r.left, r.bottom)
        } else {
            r
        }
    }

    fn text_width(&self, text: &str, size: f32, face: Face) -> f32 {
        self.graphics.format(size, face, self.rtl).map_or(text.chars().count() as f32 * 7.0, |f| self.graphics.text_width(text, &f))
    }

    fn window_buttons(&self) -> Vec<(Button, D2D_RECT_F)> {
        chrome::button_rects(&WINDOW_BUTTONS, WIDTH, PAD - 4.0, TOP + TITLE_H / 2.0)
    }

    fn tab_rects(&self) -> Vec<D2D_RECT_F> {
        let w = (WIDTH - 2.0 * PAD) / TABS.len() as f32;
        (0..TABS.len()).map(|i| rect(PAD + i as f32 * w, TABS_TOP, PAD + (i + 1) as f32 * w, TABS_TOP + TABS_H)).collect()
    }

    /// A card of rows; each row is a label (with an optional icon) and a control at the end.
    fn card(&self, out: &mut Vec<Element>, top: f32, rows: Vec<(String, Option<Icon>, RowControl)>) -> f32 {
        let left = PAD;
        let right = WIDTH - PAD;
        let bottom = top + rows.len() as f32 * ROW;
        out.push(Element::Card(rect(left, top, right, bottom)));
        let settings = app::settings();
        for (i, (label, icon, control)) in rows.into_iter().enumerate() {
            let y = top + i as f32 * ROW;
            if i > 0 {
                out.push(Element::Divider(y, left + CARD_PAD, right - CARD_PAD));
            }
            let middle = y + ROW / 2.0;
            let control_left;
            match control {
                RowControl::Choice(choice) => {
                    let options = choice.options();
                    let selected = choice.selected(&settings);
                    let widths: Vec<f32> = options.iter().map(|o| self.text_width(o, 13.0, Face::Medium) + 28.0).collect();
                    let total: f32 = widths.iter().sum::<f32>() + 4.0;
                    let track = rect(right - CARD_PAD - total, middle - SEGMENT_H / 2.0, right - CARD_PAD, middle + SEGMENT_H / 2.0);
                    out.push(Element::Track(track));
                    let mut x = track.left + 2.0;
                    for (index, (text, w)) in options.into_iter().zip(widths).enumerate() {
                        let r = rect(x, track.top + 2.0, x + w, track.bottom - 2.0);
                        out.push(Element::Segment { control: Control::Choice(choice, index), text, on: index == selected, r });
                        x += w;
                    }
                    control_left = track.left;
                }
                RowControl::Switch(switch) => {
                    let r = rect(right - CARD_PAD - 40.0, middle - 11.0, right - CARD_PAD, middle + 11.0);
                    out.push(Element::Switch { control: Control::Switch(switch), on: switch.on(&settings), r });
                    control_left = r.left;
                }
                RowControl::Button(action, text) => {
                    let w = self.text_width(&text, 13.0, Face::Medium) + 32.0;
                    let r = rect(right - CARD_PAD - w, middle - BUTTON_H / 2.0, right - CARD_PAD, middle + BUTTON_H / 2.0);
                    out.push(Element::Button { control: Control::Action(action), text, r });
                    control_left = r.left;
                }
                RowControl::Keycap(text) => {
                    let w = self.text_width(&text, 12.5, Face::Medium) + 20.0;
                    let r = rect(right - CARD_PAD - w, middle - 13.0, right - CARD_PAD, middle + 13.0);
                    out.push(Element::Keycap { text, r });
                    control_left = r.left;
                }
            }
            let label_left = left + CARD_PAD + if icon.is_some() { 28.0 } else { 0.0 };
            out.push(Element::Label { text: label, icon, r: rect(label_left, y, control_left - 12.0, y + ROW) });
        }
        bottom
    }

    /// The current tab's page, scrolled.
    fn elements(&self) -> Vec<Element> {
        self.layout(self.scroll)
    }

    /// How far the page can scroll: its height below the tabs, less the window's.
    fn max_scroll(&self) -> f32 {
        let bottom = self.layout(0.0).iter().map(Element::bottom).fold(0.0, f32::max);
        (bottom + PAD - HEIGHT).max(0.0)
    }

    fn scroll_to(&mut self, value: f32) {
        let value = value.clamp(0.0, self.max_scroll());
        if value != self.scroll {
            self.scroll = value;
            self.invalidate();
        }
    }

    /// Scrolls just enough to show the focused control.
    fn reveal_focus(&mut self) {
        let Some(focus) = self.focus else { return };
        let elements = self.elements();
        let Some(r) = elements.iter().filter_map(Element::control).find(|(c, _)| *c == focus).map(|(_, r)| r) else { return };
        if r.top < VIEW_TOP + 8.0 {
            self.scroll_to(self.scroll - (VIEW_TOP + 8.0 - r.top));
        } else if r.bottom > HEIGHT - 16.0 {
            self.scroll_to(self.scroll + (r.bottom - (HEIGHT - 16.0)));
        }
    }

    /// Lays out the current tab's page, moved up by `scroll`.
    fn layout(&self, scroll: f32) -> Vec<Element> {
        let mut out = Vec::new();
        let mut y = CONTENT_TOP - scroll;
        match self.tab {
            Tab::General => {
                y = self.card(
                    &mut out,
                    y,
                    vec![
                        (t(S::Theme).into(), None, RowControl::Choice(Choice::Theme)),
                        (t(S::LanguageMenu).into(), None, RowControl::Choice(Choice::Language)),
                        (t(S::TemperatureUnit).into(), None, RowControl::Choice(Choice::Temperature)),
                    ],
                ) + GAP;
                self.card(
                    &mut out,
                    y,
                    vec![
                        (t(S::OpenAtLogin).into(), None, RowControl::Switch(Switch::Login)),
                        (t(S::CheckUpdates).into(), None, RowControl::Switch(Switch::Updates)),
                        (t(S::KeepHistory).into(), None, RowControl::Switch(Switch::History)),
                    ],
                );
            }
            Tab::Runner => {
                let settings = app::settings();
                const COLUMNS: usize = 5;
                let gap = 12.0;
                let w = (WIDTH - 2.0 * PAD - gap * (COLUMNS as f32 - 1.0)) / COLUMNS as f32;
                let h = 96.0;
                for (i, art) in self.runners.iter().enumerate() {
                    let (col, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
                    let r = rect(PAD + col * (w + gap), y + row * (h + gap), PAD + col * (w + gap) + w, y + row * (h + gap) + h);
                    out.push(Element::Runner { control: Control::Runner(i), index: i, name: art.name.clone(), on: art.key == settings.runner, r });
                }
                let rows = self.runners.len().div_ceil(COLUMNS).max(1) as f32;
                y += rows * (h + gap) + 4.0;
                let text = t(S::OpenRunnersFolder).to_owned();
                let bw = self.text_width(&text, 13.0, Face::Medium) + 32.0;
                out.push(Element::Button { control: Control::Action(Action::AddRunner), text, r: rect(PAD, y, PAD + bw, y + BUTTON_H) });
                out.push(Element::Text {
                    text: t(S::RunnerHint).into(),
                    r: rect(PAD + bw + 12.0, y, WIDTH - PAD, y + BUTTON_H),
                    size: 12.5,
                    face: Face::Regular,
                    muted: true,
                    center: false,
                });
                y += BUTTON_H + GAP + 4.0;
                self.card(
                    &mut out,
                    y,
                    vec![
                        (t(S::SpeedSource).into(), None, RowControl::Choice(Choice::Source)),
                        (t(S::FrameRate).into(), None, RowControl::Choice(Choice::Fps)),
                    ],
                );
            }
            Tab::Tooltip => {
                out.push(Element::Text { text: t(S::TooltipHint).into(), r: rect(PAD + 4.0, y - 6.0, WIDTH - PAD, y + 18.0), size: 13.0, face: Face::Regular, muted: true, center: false });
                y += 24.0;
                let items = [
                    (S::Cpu, Icon::Cpu, tip::CPU),
                    (S::Gpu, Icon::Gpu, tip::GPU),
                    (S::Memory, Icon::Memory, tip::MEMORY),
                    (S::Disk, Icon::Disk, tip::DISK),
                    (S::Network, Icon::Network, tip::NETWORK),
                    (S::Temperature, Icon::Temperature, tip::TEMPERATURE),
                    (S::Battery, Icon::Battery, tip::BATTERY),
                ];
                let rows = items.iter().map(|(label, icon, bit)| (t(*label).to_owned(), Some(*icon), RowControl::Switch(Switch::Tip(*bit)))).collect();
                self.card(&mut out, y, rows);
            }
            Tab::Search => {
                self.card(
                    &mut out,
                    y,
                    vec![
                        (t(S::Shortcut).into(), Some(Icon::Keyboard), RowControl::Keycap("Ctrl+Alt+Space".into())),
                        (t(S::RebuildIndex).into(), Some(Icon::Rebuild), RowControl::Button(Action::Rebuild, t(S::Rebuild).into())),
                        (t(S::Help).into(), Some(Icon::Help), RowControl::Button(Action::Tips, t(S::SearchTipsOpen).into())),
                    ],
                );
            }
            Tab::About => {
                let center = WIDTH / 2.0;
                out.push(Element::Hero(rect(center - 48.0, y + 8.0, center + 48.0, y + 88.0)));
                y += 100.0;
                let line = |out: &mut Vec<Element>, y: f32, h: f32, text: String, size: f32, face: Face, muted: bool| {
                    out.push(Element::Text { text, r: rect(PAD, y, WIDTH - PAD, y + h), size, face, muted, center: true });
                };
                line(&mut out, y, 36.0, t(S::AppName).into(), 24.0, Face::Semibold, false);
                let version = t(S::Version).replace("{version}", &i18n::localize_digits(env!("CARGO_PKG_VERSION")));
                line(&mut out, y + 36.0, 22.0, version, 13.0, Face::Regular, true);
                line(&mut out, y + 72.0, 22.0, t(S::Tagline).into(), 14.0, Face::Regular, false);
                line(&mut out, y + 108.0, 22.0, t(S::Credits).into(), 13.0, Face::Regular, true);
                line(&mut out, y + 132.0, 22.0, t(S::LicenseText).into(), 13.0, Face::Regular, true);
                line(&mut out, y + 156.0, 22.0, "© YoRHa Software".into(), 13.0, Face::Regular, true);
            }
        }
        out
    }

    /// Every control in reading order: the window buttons, the tabs, then the page.
    fn controls(&self, elements: &[Element]) -> Vec<(Control, D2D_RECT_F)> {
        let mut list: Vec<(Control, D2D_RECT_F)> = self.window_buttons().into_iter().map(|(b, r)| (Control::Window(b), r)).collect();
        list.extend(self.tab_rects().into_iter().enumerate().map(|(i, r)| (Control::Tab(i), r)));
        list.extend(elements.iter().filter_map(Element::control));
        list
    }

    /// Tab stops: a segmented choice is one stop, at its selected option.
    fn stops(&self) -> Vec<Control> {
        let settings = app::settings();
        let elements = self.elements();
        let current = TABS.iter().position(|t| *t == self.tab).unwrap_or(0);
        self.controls(&elements)
            .into_iter()
            .map(|(c, _)| c)
            .filter(|c| match c {
                Control::Choice(choice, i) => choice.selected(&settings) == *i,
                Control::Tab(i) => *i == current,
                _ => true,
            })
            .collect()
    }

    fn control_at(&self, x: f32, y: f32) -> Option<Control> {
        let elements = self.elements();
        self.controls(&elements).into_iter().find(|(c, r)| {
            let on_page = !matches!(c, Control::Window(_) | Control::Tab(_));
            let r = self.mirror(*r);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom && !(on_page && y < VIEW_TOP)
        })
        .map(|(c, _)| c)
    }

    fn is_caption(&self, x: f32, y: f32) -> bool {
        y < TABS_TOP - 4.0 && self.control_at(x, y).is_none()
    }

    fn invalidate(&self) {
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
            canvas.target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: self.scale, M12: 0.0, M21: 0.0, M22: self.scale, M31: 0.0, M32: 0.0 });
        }
        let p = self.palette;
        canvas.clear(p.background);
        let rtl = self.rtl;
        // Head: title and round buttons.
        if let Some(format) = self.graphics.format(24.0, Face::Semibold, rtl) {
            canvas.text_side(t(S::Settings), &format, self.mirror(rect(PAD, TOP - 2.0, WIDTH - 120.0, TOP + TITLE_H + 2.0)), p.text, rtl, rtl);
        }
        for (button, r) in self.window_buttons() {
            let control = Control::Window(button);
            let hovered = self.hover == Some(control);
            chrome::draw_button(&canvas, &p, button, self.mirror(r), hovered, hovered && self.pressed == Some(control), false);
            self.ring(&canvas, control, self.mirror(r), (r.right - r.left) / 2.0);
        }
        // Section tabs: a segmented control across the window.
        let tabs = self.tab_rects();
        let track = rect(tabs[0].left, tabs[0].top, tabs[tabs.len() - 1].right, tabs[0].bottom);
        canvas.fill(track, TABS_H / 2.0, p.selected);
        let tab_format = self.graphics.format(13.5, Face::Medium, rtl);
        for (i, r) in tabs.iter().enumerate() {
            let on = TABS[i] == self.tab;
            let control = Control::Tab(i);
            let inner = self.mirror(rect(r.left + 3.0, r.top + 3.0, r.right - 3.0, r.bottom - 3.0));
            if on {
                canvas.fill(inner, (TABS_H - 6.0) / 2.0, p.accent);
            } else if self.hover == Some(control) {
                canvas.fill(inner, (TABS_H - 6.0) / 2.0, p.hover);
            }
            if let Some(format) = &tab_format {
                let color = if on { p.on_accent } else { p.text };
                canvas.text(TABS[i].label(), format, inner, color, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            self.ring(&canvas, control, inner, (TABS_H - 6.0) / 2.0);
        }
        // The page, clipped under the tabs so it can scroll.
        unsafe {
            canvas.target.PushAxisAlignedClip(&rect(0.0, VIEW_TOP, WIDTH, HEIGHT), windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        for element in self.elements() {
            self.draw(&canvas, &element);
        }
        unsafe {
            canvas.target.PopAxisAlignedClip();
        }
        // A thin scroll indicator when the page is taller than the window.
        let max = self.max_scroll();
        if max > 0.0 {
            let view = HEIGHT - VIEW_TOP - 12.0;
            let total = view + max;
            let thumb = (view * view / total).max(32.0);
            let top = VIEW_TOP + 4.0 + (view - thumb) * (self.scroll / max);
            let bar = self.mirror(rect(WIDTH - 9.0, top, WIDTH - 5.0, top + thumb));
            canvas.fill(bar, 2.0, p.muted.alpha(0.45));
        }
        canvas.end();
    }

    /// The keyboard focus ring.
    fn ring(&self, canvas: &Canvas, control: Control, r: D2D_RECT_F, radius: f32) {
        if self.focus_visible && self.focus == Some(control) {
            let r = rect(r.left - 3.0, r.top - 3.0, r.right + 3.0, r.bottom + 3.0);
            canvas.stroke(r, radius + 3.0, self.palette.accent, 2.0);
        }
    }

    fn draw(&self, canvas: &Canvas, element: &Element) {
        let p = self.palette;
        let rtl = self.rtl;
        let card = p.elevated;
        match element {
            Element::Card(r) => {
                canvas.fill(self.mirror(*r), CARD_R, card);
                canvas.stroke(self.mirror(*r), CARD_R, p.border, 1.0);
            }
            Element::Divider(y, x0, x1) => {
                let r = self.mirror(rect(*x0, *y, *x1, *y + 1.0));
                canvas.fill(r, 0.0, p.border);
            }
            Element::Label { text, icon, r } => {
                if let Some(icon) = icon {
                    let middle = (r.top + r.bottom) / 2.0;
                    let at = self.mirror(rect(r.left - 28.0, middle - 8.0, r.left - 12.0, middle + 8.0));
                    canvas.icon(*icon, point((at.left + at.right) / 2.0, middle), 18.0, p.muted, false);
                }
                if let Some(format) = self.graphics.format(14.0, Face::Regular, rtl) {
                    canvas.text_side(text, &format, self.mirror(*r), p.text, rtl, rtl);
                }
            }
            Element::Text { text, r, size, face, muted, center } => {
                if let Some(format) = self.graphics.format(*size, *face, rtl) {
                    let color = if *muted { p.muted } else { p.text };
                    if *center {
                        canvas.text(text, &format, *r, color, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
                    } else {
                        canvas.text_side(text, &format, self.mirror(*r), color, rtl, rtl);
                    }
                }
            }
            Element::Track(r) => canvas.fill(self.mirror(*r), SEGMENT_H / 2.0, p.selected),
            Element::Segment { control, text, on, r } => {
                let r = self.mirror(*r);
                let radius = (r.bottom - r.top) / 2.0;
                if *on {
                    canvas.fill(r, radius, p.accent);
                } else if self.hover == Some(*control) {
                    canvas.fill(r, radius, p.hover);
                }
                if let Some(format) = self.graphics.format(13.0, Face::Medium, rtl) {
                    let color = if *on { p.on_accent } else { p.text };
                    canvas.text(text, &format, r, color, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
                }
                self.ring(canvas, *control, r, radius);
            }
            Element::Switch { control, on, r } => {
                let r = self.mirror(*r);
                let track = if *on { p.accent } else { card.mix(p.text, if p.dark { 0.28 } else { 0.22 }) };
                let track = if self.hover == Some(*control) { track.mix(p.text, 0.08) } else { track };
                canvas.fill(r, 11.0, track);
                // The knob sits at the "on" end: right in English, left in Persian.
                let on_right = *on != rtl;
                let cx = if on_right { r.right - 11.0 } else { r.left + 11.0 };
                // A light knob on either track, so an off switch still reads in dark mode.
                let knob = if *on || !p.dark { Color::hex(0xFFFFFF) } else { p.text.mix(card, 0.25) };
                canvas.disc(point(cx, (r.top + r.bottom) / 2.0), 8.0, knob);
                self.ring(canvas, *control, r, 11.0);
            }
            Element::Runner { control, index, name, on, r } => {
                let r = self.mirror(*r);
                let hovered = self.hover == Some(*control);
                canvas.fill(r, CARD_R, if hovered { card.mix(p.text, 0.04) } else { card });
                if *on {
                    canvas.stroke(r, CARD_R, p.accent, 2.0);
                } else {
                    canvas.stroke(r, CARD_R, p.border, 1.0);
                }
                if let Some(art) = self.runners.get(*index) {
                    if !art.frames.is_empty() {
                        // The chosen runner runs; the others stand still.
                        let frame = if *on || hovered { &art.frames[self.frame % art.frames.len()] } else { &art.frames[0] };
                        let size = 40.0;
                        let cx = (r.left + r.right) / 2.0;
                        let aspect = frame.width as f32 / frame.height.max(1) as f32;
                        let (w, h) = if aspect >= 1.0 { (size, size / aspect) } else { (size * aspect, size) };
                        let top = r.top + 14.0 + (size - h) / 2.0;
                        canvas.bitmap(frame, rect(cx - w / 2.0, top, cx + w / 2.0, top + h), 1.0);
                    }
                }
                if let Some(format) = self.graphics.format(13.0, if *on { Face::Semibold } else { Face::Regular }, rtl) {
                    let color = if *on { p.accent_text } else { p.text };
                    canvas.text(name, &format, rect(r.left + 4.0, r.bottom - 32.0, r.right - 4.0, r.bottom - 10.0), color, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
                }
                self.ring(canvas, *control, r, CARD_R);
            }
            Element::Button { control, text, r } => {
                let r = self.mirror(*r);
                let radius = (r.bottom - r.top) / 2.0;
                let hovered = self.hover == Some(*control);
                let pressed = hovered && self.pressed == Some(*control);
                let fill = if pressed {
                    p.selected.alpha(p.selected.1 * 1.8)
                } else if hovered {
                    p.selected.alpha(p.selected.1 * 1.4)
                } else {
                    p.selected
                };
                canvas.fill(r, radius, fill);
                if let Some(format) = self.graphics.format(13.0, Face::Medium, rtl) {
                    canvas.text(text, &format, r, p.text, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
                }
                self.ring(canvas, *control, r, radius);
            }
            Element::Keycap { text, r } => {
                let r = self.mirror(*r);
                canvas.fill(r, 8.0, p.selected);
                canvas.stroke(r, 8.0, p.border, 1.0);
                if let Some(format) = self.graphics.format(12.5, Face::Medium, false) {
                    canvas.text(text, &format, r, p.text, windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
                }
            }
            Element::Hero(r) => {
                let chosen = app::settings().runner;
                let art = self.runners.iter().find(|a| a.key == chosen).or(self.runners.first());
                if let Some(frame) = art.and_then(|a| (!a.frames.is_empty()).then(|| &a.frames[self.frame % a.frames.len()])) {
                    let aspect = frame.width as f32 / frame.height.max(1) as f32;
                    let h = r.bottom - r.top;
                    let w = (h * aspect).min(r.right - r.left);
                    let cx = (r.left + r.right) / 2.0;
                    canvas.bitmap(frame, rect(cx - w / 2.0, r.top, cx + w / 2.0, r.top + w / aspect), 1.0);
                }
            }
        }
    }

    fn move_focus(&mut self, forward: bool) {
        let stops = self.stops();
        if stops.is_empty() {
            return;
        }
        let at = self.focus.and_then(|f| stops.iter().position(|s| *s == f));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => stops.len() - 1,
            (Some(i), true) => (i + 1) % stops.len(),
            (Some(i), false) => (i + stops.len() - 1) % stops.len(),
        };
        self.focus = Some(stops[next]);
        self.focus_visible = true;
        self.reveal_focus();
        self.invalidate();
    }

    fn switch_tab(&mut self, index: usize) {
        self.tab = TABS[index % TABS.len()];
        self.scroll = 0.0;
        self.hover = None;
        self.focus = if self.focus_visible { Some(Control::Tab(index % TABS.len())) } else { None };
        self.invalidate();
    }
}

enum RowControl {
    Choice(Choice),
    Switch(Switch),
    Button(Action, String),
    Keycap(String),
}

/// Runs a control. Called outside `with`, because the settings it changes
/// call back into this window.
fn activate(hwnd: HWND, control: Control) {
    match control {
        Control::Window(button) => chrome::press(hwnd, button, || unsafe {
            let _ = DestroyWindow(hwnd);
        }),
        Control::Tab(i) => {
            with(|w| w.switch_tab(i));
        }
        Control::Choice(choice, index) => {
            choice.apply(index);
            with(|w| w.focus = w.focus.map(|f| if matches!(f, Control::Choice(c, _) if c == choice) { Control::Choice(choice, index) } else { f }));
        }
        Control::Switch(switch) => switch.toggle(&app::settings()),
        Control::Runner(i) => {
            if let Some(key) = with(|w| w.runners.get(i).map(|r| r.key.clone())).flatten() {
                app::set_runner(key);
            }
        }
        Control::Action(Action::AddRunner) => app::open_runners_folder(),
        Control::Action(Action::Rebuild) => app::rebuild_index(),
        Control::Action(Action::Tips) => super::ui::show_help(),
    }
    with(|w| w.invalidate());
}

/// Left and Right on a segmented choice or the tabs: the next option the way the arrow points.
fn step(control: Control, toward_right: bool, rtl: bool) -> Option<Control> {
    let forward = toward_right != rtl;
    match control {
        Control::Choice(choice, i) => {
            let n = choice.options().len();
            let next = if forward { (i + 1).min(n - 1) } else { i.saturating_sub(1) };
            (next != i).then_some(Control::Choice(choice, next))
        }
        Control::Tab(i) => {
            let next = if forward { (i + 1).min(TABS.len() - 1) } else { i.saturating_sub(1) };
            (next != i).then_some(Control::Tab(next))
        }
        _ => None,
    }
}

fn mouse(lparam: LPARAM, scale: f32) -> (f32, f32) {
    ((lparam.0 & 0xFFFF) as i16 as f32 / scale, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale)
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let caption = |x: f32, y: f32| WINDOW.with(|cell| cell.try_borrow().ok().and_then(|w| w.as_ref().map(|w| w.is_caption(x, y)))).unwrap_or(false);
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
            WM_TIMER if wparam.0 == TIMER_ANIMATE => {
                with(|w| {
                    if matches!(w.tab, Tab::Runner | Tab::About) && !IsIconic(hwnd).as_bool() {
                        w.frame = w.frame.wrapping_add(1);
                        w.invalidate();
                    }
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    let hover = w.control_at(x, y);
                    if hover != w.hover {
                        w.hover = hover;
                        w.invalidate();
                    }
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut track);
                });
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let notches = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / WHEEL_DELTA as f32;
                with(|w| {
                    w.scroll_to(w.scroll - notches * WHEEL_STEP);
                    // The pointer is now over something else.
                    let mut at = POINT::default();
                    let _ = GetCursorPos(&mut at);
                    let _ = ScreenToClient(hwnd, &mut at);
                    w.hover = w.control_at(at.x as f32 / w.scale, at.y as f32 / w.scale);
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with(|w| {
                    w.hover = None;
                    w.invalidate();
                });
                LRESULT(0)
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let over = with(|w| w.hover.is_some()).unwrap_or(false);
                SetCursor(LoadCursorW(None, if over { IDC_HAND } else { IDC_ARROW }).unwrap_or_default());
                LRESULT(1)
            }
            WM_LBUTTONDOWN => {
                with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    w.pressed = w.control_at(x, y);
                    w.focus_visible = false;
                    w.focus = w.pressed;
                    w.invalidate();
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let click = with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    let pressed = w.pressed.take();
                    (pressed.is_some() && pressed == w.control_at(x, y)).then_some(pressed).flatten()
                })
                .flatten();
                if let Some(control) = click {
                    activate(hwnd, control);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                if key == VK_ESCAPE {
                    let _ = DestroyWindow(hwnd);
                } else if key == VK_TAB && ctrl {
                    with(|w| {
                        let current = TABS.iter().position(|t| *t == w.tab).unwrap_or(0);
                        w.focus_visible = true;
                        w.switch_tab(if shift { current + TABS.len() - 1 } else { current + 1 });
                    });
                } else if key == VK_TAB {
                    with(|w| w.move_focus(!shift));
                } else if key == VK_NEXT || key == VK_PRIOR {
                    let page = HEIGHT - VIEW_TOP - 48.0;
                    with(|w| w.scroll_to(w.scroll + if key == VK_NEXT { page } else { -page }));
                } else if key == VK_HOME || key == VK_END {
                    with(|w| w.scroll_to(if key == VK_END { f32::MAX } else { 0.0 }));
                } else if key == VK_SPACE || key == VK_RETURN {
                    if let Some(control) = with(|w| w.focus).flatten() {
                        activate(hwnd, control);
                    }
                } else if key == VK_LEFT || key == VK_RIGHT {
                    let next = with(|w| w.focus.and_then(|f| step(f, key == VK_RIGHT, w.rtl))).flatten();
                    if let Some(next) = next {
                        with(|w| {
                            w.focus = Some(next);
                            w.focus_visible = true;
                        });
                        activate(hwnd, next);
                    }
                }
                LRESULT(0)
            }
            WM_GETDLGCODE => LRESULT(DLGC_WANTALLKEYS as isize),
            WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE => {
                let _ = SetFocus(hwnd);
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
                let _ = KillTimer(hwnd, TIMER_ANIMATE);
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
