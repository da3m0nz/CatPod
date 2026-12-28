//! The Tasks window: what the computer is doing, and the controls to change it.
//! Pages: Processes, History, Startup Apps, Services, Connections and File Locks.
//! It follows the Settings window (frameless, a page head, tabs as a segmented
//! control) and draws a sortable list with Direct2D. Lists load on worker
//! threads, so the window never waits on Windows; changes that need
//! administrator rights go through `admin`.

use super::admin::{self, Outcome, Request};
use super::app;
use super::chrome::{self, Button};
use super::gfx::{point, rect, Canvas, Color, Face, Graphics, Palette};
use super::i18n::{self, t, S};
use super::locks::{self, Found};
use super::menu::{self, Entry};
use super::net::{self, Connection, Protocol, TcpState};
use super::procs::{self, Process, Sampler};
use super::recorder;
use super::services::{self, Action as ServiceAction, Service, StartType, State as ServiceState};
use super::shell;
use super::startup::{self, Item as StartupItem, Location};
use super::util::{pcwstr, wide};
use crate::core::query::Clock;
use crate::history::{History, Metric};
use crate::icons::Icon;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{IDWriteTextFormat, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_WRAP};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "CatPod.Tasks";
const WM_LOADED: u32 = WM_APP + 40;
const TIMER_REFRESH: usize = 1;
const TIMER_NOTICE: usize = 2;
const ID_FILTER: usize = 100;

const PAD: f32 = 24.0;
const TOP: f32 = 20.0;
const TITLE_H: f32 = 32.0;
const TABS_TOP: f32 = 72.0;
const TABS_H: f32 = 36.0;
const TOOL_TOP: f32 = 124.0;
const TOOL_H: f32 = 32.0;
const FIELD_W: f32 = 264.0;
const HEAD_H: f32 = 32.0;
const ROW_H: f32 = 36.0;
const CELL_PAD: f32 = 10.0;
const ICON_SLOT: f32 = 26.0;
const WHEEL_STEP: f32 = ROW_H * 3.0;
const DEFAULT_W: f32 = 960.0;
const DEFAULT_H: f32 = 640.0;
const MIN_W: f32 = 760.0;
const MIN_H: f32 = 500.0;
const WINDOW_BUTTONS: [Button; 3] = [Button::Close, Button::Maximize, Button::Minimize];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Processes,
    History,
    Startup,
    Services,
    Connections,
    Locks,
}

const TABS: [Tab; 6] = [Tab::Processes, Tab::History, Tab::Startup, Tab::Services, Tab::Connections, Tab::Locks];

impl Tab {
    fn label(self) -> &'static str {
        t(match self {
            Tab::Processes => S::TabProcesses,
            Tab::History => S::TabHistory,
            Tab::Startup => S::TabStartup,
            Tab::Services => S::TabServices,
            Tab::Connections => S::TabConnections,
            Tab::Locks => S::TabLocks,
        })
    }

    fn index(self) -> usize {
        TABS.iter().position(|t| *t == self).unwrap_or(0)
    }

    fn has_filter(self) -> bool {
        matches!(self, Tab::Processes | Tab::Startup | Tab::Services | Tab::Connections)
    }

    /// Default sort: (column, ascending).
    fn default_sort(self) -> (usize, bool) {
        match self {
            Tab::Processes => (2, false),
            Tab::History => (1, false),
            _ => (0, true),
        }
    }

    fn columns(self) -> Vec<Column> {
        let c = |label, fixed, flex, end| Column { label, fixed, flex, end };
        match self {
            Tab::Processes => vec![c(S::ColumnName, 0.0, 1.0, false), c(S::ColumnPid, 80.0, 0.0, true), c(S::ColumnCpu, 84.0, 0.0, true), c(S::ColumnMemory, 112.0, 0.0, true), c(S::ColumnDisk, 112.0, 0.0, true)],
            Tab::History => vec![c(S::ColumnName, 0.0, 1.0, false), c(S::ColumnCpu, 96.0, 0.0, true), c(S::ColumnMemory, 120.0, 0.0, true)],
            Tab::Startup => vec![c(S::ColumnName, 0.0, 1.0, false), c(S::ColumnCommand, 0.0, 1.6, false), c(S::ColumnLocation, 200.0, 0.0, false), c(S::ColumnStatus, 84.0, 0.0, false)],
            Tab::Services => vec![c(S::ColumnName, 0.0, 1.0, false), c(S::ColumnStatus, 120.0, 0.0, false), c(S::ColumnStartType, 190.0, 0.0, false), c(S::ColumnPid, 80.0, 0.0, true)],
            Tab::Connections => vec![
                c(S::ColumnProcess, 0.0, 1.0, false),
                c(S::ColumnPid, 72.0, 0.0, true),
                c(S::ColumnProtocol, 84.0, 0.0, false),
                c(S::ColumnLocal, 0.0, 1.0, false),
                c(S::ColumnRemote, 0.0, 1.0, false),
                c(S::ColumnState, 150.0, 0.0, false),
            ],
            Tab::Locks => vec![c(S::ColumnName, 0.0, 1.0, false), c(S::ColumnPid, 80.0, 0.0, true), c(S::ColumnType, 140.0, 0.0, false)],
        }
    }
}

struct Column {
    label: S,
    fixed: f32,
    flex: f32,
    /// Numbers: aligned to the end.
    end: bool,
}

#[derive(Clone, Debug)]
enum Key {
    Text(String),
    Num(f64),
}

#[derive(Clone, PartialEq, Debug)]
enum RowId {
    Process(u32, i64),
    Startup(Location, String),
    Service(String),
    Connection(Protocol, String, String, u32),
    Lock(u32, i64),
    Busy(String),
}

struct Row {
    id: RowId,
    cells: Vec<String>,
    /// Muted text after the first cell (the program file next to its description).
    sub: Option<String>,
    keys: Vec<Key>,
    icon: Option<i32>,
    /// Off or stopped.
    dim: bool,
}

#[derive(Clone)]
struct ProcInfo {
    p: Process,
    path: Option<String>,
    title: String,
    icon: Option<i32>,
}

/// Kept between refreshes on the worker: the sampler (for rates) and what was
/// looked up once per process (its file, description and icon).
struct ProcCache {
    sampler: Sampler,
    details: HashMap<(u32, i64), (Option<String>, String, Option<i32>)>,
    descriptions: HashMap<String, Option<String>>,
}

impl ProcCache {
    fn load(&mut self) -> Vec<ProcInfo> {
        let list = self.sampler.refresh();
        let mut kept = HashMap::with_capacity(list.len());
        let mut out = Vec::with_capacity(list.len());
        for p in list {
            let key = (p.pid, p.created);
            let details = match self.details.remove(&key) {
                Some(d) => d,
                None => {
                    let path = procs::image_path(p.pid);
                    let description = match &path {
                        Some(path) => self.descriptions.entry(path.clone()).or_insert_with(|| procs::description(path)).clone(),
                        None => None,
                    };
                    let icon = path.as_deref().and_then(shell::file_icon);
                    (path, description.unwrap_or_else(|| p.name.clone()), icon)
                }
            };
            kept.insert(key, details.clone());
            out.push(ProcInfo { path: details.0, title: details.1, icon: details.2, p });
        }
        self.details = kept;
        out
    }
}

enum Loaded {
    Processes(Vec<ProcInfo>),
    Services(Vec<Service>),
    Startup(Vec<StartupItem>, HashMap<String, i32>),
    Connections(Vec<Connection>),
    Locks(u64, Found),
    History(History),
    Done(Outcome),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Job {
    Processes,
    Services,
    Startup,
    Connections,
    Locks,
    History,
    Change,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    /// The page's main button (End Task, Turn Off, Start…).
    Primary,
    Listening,
    Metric(usize),
    Range(usize),
    ChooseFile,
    ChooseFolder,
    ClearHistory,
    TurnOnHistory,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Window(Button),
    Tab(usize),
    Field,
    Tool(Tool),
    Header(usize),
    Row(usize),
    Chart,
    ConfirmYes,
    ConfirmNo,
}

struct Confirm {
    title: String,
    text: String,
    button: String,
    request: Request,
}

const METRICS: [Metric; 4] = [Metric::Cpu, Metric::Memory, Metric::Disk, Metric::Network];
/// History ranges, in seconds.
const RANGES: [i64; 4] = [3_600, 86_400, 7 * 86_400, 30 * 86_400];

struct Formats {
    title: Option<IDWriteTextFormat>,
    tab: Option<IDWriteTextFormat>,
    body: Option<IDWriteTextFormat>,
    medium: Option<IDWriteTextFormat>,
    small: Option<IDWriteTextFormat>,
    header: Option<IDWriteTextFormat>,
    heading: Option<IDWriteTextFormat>,
    big: Option<IDWriteTextFormat>,
    wrap: Option<IDWriteTextFormat>,
}

impl Formats {
    fn new(g: &Graphics, rtl: bool) -> Formats {
        let wrap = g.format(14.0, Face::Regular, rtl);
        if let Some(f) = &wrap {
            unsafe {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
        }
        Formats {
            title: g.format(24.0, Face::Semibold, rtl),
            tab: g.format(13.5, Face::Medium, rtl),
            body: g.format(14.0, Face::Regular, rtl),
            medium: g.format(14.0, Face::Medium, rtl),
            small: g.format(12.5, Face::Regular, rtl),
            header: g.format(12.5, Face::Medium, rtl),
            heading: g.format(15.0, Face::Semibold, rtl),
            big: g.format(20.0, Face::Semibold, rtl),
            wrap,
        }
    }
}

struct Window {
    hwnd: HWND,
    edit: HWND,
    edit_font: HFONT,
    edit_brush: HBRUSH,
    graphics: Graphics,
    formats: Formats,
    palette: Palette,
    scale: f32,
    rtl: bool,
    /// Client size in DIPs.
    w: f32,
    h: f32,
    tab: Tab,
    filter: String,
    sort: [(usize, bool); 6],
    rows: Vec<Row>,
    selected: Option<RowId>,
    scroll: f32,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    focus_list: bool,
    // Data, as last loaded.
    processes: Vec<ProcInfo>,
    services: Vec<Service>,
    startup: Vec<StartupItem>,
    startup_icons: HashMap<String, i32>,
    connections: Vec<Connection>,
    listening_only: bool,
    locks_target: Vec<String>,
    locks: Option<Found>,
    locks_generation: u64,
    history: Option<History>,
    metric: usize,
    range: usize,
    /// The moment picked on the chart (Unix seconds); none means the latest.
    moment: Option<i64>,
    loaded: [bool; 6],
    busy: Vec<Job>,
    cache: Arc<Mutex<ProcCache>>,
    sender: Sender<Loaded>,
    receiver: Receiver<Loaded>,
    confirm: Option<Confirm>,
    notice: Option<String>,
    clock: Clock,
}

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    WINDOW.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

/// Opens the window, or brings it to the front.
pub fn show() {
    open(None);
}

/// Opens the File Locks page and checks `paths`.
pub fn show_locks(paths: Vec<String>) {
    open(Some(Tab::Locks));
    with(|w| w.check_locks(paths));
}

fn open(tab: Option<Tab>) {
    if let Some(hwnd) = with(|w| w.hwnd) {
        if let Some(tab) = tab {
            with(|w| w.switch_tab(tab.index()));
        }
        unsafe {
            let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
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
        let title = wide(t(S::Tasks));
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
            pcwstr(&class),
            pcwstr(&title),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            DEFAULT_W as i32,
            DEFAULT_H as i32,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        let settings = app::settings();
        let palette = Palette::new(app::dark_ui(settings.theme));
        let rtl = i18n::is_rtl();
        let (sender, receiver) = channel();
        let start = tab.unwrap_or(TABS[(settings.tasks_tab as usize).min(TABS.len() - 1)]);
        let window = Window {
            hwnd,
            edit: HWND::default(),
            edit_font: HFONT::default(),
            edit_brush: HBRUSH::default(),
            formats: Formats::new(&graphics, rtl),
            graphics,
            palette,
            scale: GetDpiForWindow(hwnd).max(96) as f32 / 96.0,
            rtl,
            w: DEFAULT_W,
            h: DEFAULT_H,
            tab: start,
            filter: String::new(),
            sort: TABS.map(Tab::default_sort),
            rows: Vec::new(),
            selected: None,
            scroll: 0.0,
            hover: None,
            pressed: None,
            focus_list: true,
            processes: Vec::new(),
            services: Vec::new(),
            startup: Vec::new(),
            startup_icons: HashMap::new(),
            connections: Vec::new(),
            listening_only: false,
            locks_target: Vec::new(),
            locks: None,
            locks_generation: 0,
            history: None,
            metric: 0,
            range: 1,
            moment: None,
            loaded: [false; 6],
            busy: Vec::new(),
            cache: Arc::new(Mutex::new(ProcCache { sampler: Sampler::new(), details: HashMap::new(), descriptions: HashMap::new() })),
            sender,
            receiver,
            confirm: None,
            notice: None,
            clock: super::ui::clock(),
        };
        WINDOW.with(|w| *w.borrow_mut() = Some(window));
        chrome::setup(hwnd);
        with(|w| {
            w.create_edit();
            w.apply_theme();
            w.fit();
            w.size_changed();
            w.tab_opened();
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        SetTimer(hwnd, TIMER_REFRESH, 2000, None);
    }
}

/// Called when any setting changes, here or elsewhere.
pub fn settings_changed() {
    with(|w| {
        let rtl = i18n::is_rtl();
        if rtl != w.rtl {
            w.rtl = rtl;
            w.formats = Formats::new(&w.graphics, rtl);
            w.create_edit();
        }
        w.apply_theme();
        w.rebuild();
        w.layout_edit();
        w.invalidate();
    });
}

fn percent(value: f32) -> String {
    if value < 0.0005 {
        let text = i18n::localize_digits("0%");
        return if i18n::is_rtl() { text.replace('%', "٪") } else { text };
    }
    i18n::percent(value * 100.0)
}

fn rate(bytes: f64) -> String {
    t(S::PerSecond).replace("{value}", &i18n::bytes(bytes.max(0.0) as u64))
}

fn digits(value: u32) -> String {
    i18n::localize_digits(&value.to_string())
}

fn start_type_label(kind: StartType) -> &'static str {
    t(match kind {
        StartType::Automatic => S::StartAutomatic,
        StartType::AutomaticDelayed => S::StartDelayed,
        StartType::Manual => S::StartManual,
        StartType::Disabled => S::StartDisabled,
        StartType::Other => S::StartOther,
    })
}

fn location_label(location: Location) -> String {
    let who = t(if location.for_everyone() { S::AllUsers } else { S::ThisUser });
    let place = t(if matches!(location, Location::UserFolder | Location::CommonFolder) { S::StartupFolder } else { S::Registry });
    format!("{who} · {place}")
}

fn matches(row: &Row, needle: &str) -> bool {
    needle.is_empty() || row.cells.iter().chain(row.sub.iter()).any(|c| c.to_lowercase().contains(needle))
}

impl Window {
    fn apply_theme(&mut self) {
        let palette = Palette::new(app::dark_ui(app::settings().theme));
        self.palette = palette;
        unsafe {
            let dark = BOOL::from(palette.dark);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let title = wide(t(S::Tasks));
            let _ = SetWindowTextW(self.hwnd, pcwstr(&title));
            if !self.edit_brush.is_invalid() {
                let _ = DeleteObject(self.edit_brush);
            }
            self.edit_brush = CreateSolidBrush(COLORREF(palette.solid(palette.selected).colorref()));
            let cue = wide(t(S::FilterPlaceholder));
            SendMessageW(self.edit, EM_SETCUEBANNER, WPARAM(1), LPARAM(cue.as_ptr() as isize));
            let _ = InvalidateRect(self.edit, None, true);
        }
    }

    fn create_edit(&mut self) {
        unsafe {
            if !self.edit.0.is_null() {
                let _ = DestroyWindow(self.edit);
            }
            let mut ex = WINDOW_EX_STYLE::default();
            let mut style = WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
            if self.rtl {
                ex |= WS_EX_RTLREADING | WS_EX_RIGHT;
                style |= WINDOW_STYLE(ES_RIGHT as u32);
            }
            let text = wide(&self.filter);
            let instance = GetModuleHandleW(None).unwrap_or_default();
            self.edit = CreateWindowExW(ex, windows::core::w!("EDIT"), pcwstr(&text), style, 0, 0, 0, 0, self.hwnd, HMENU(ID_FILTER as _), instance, None).unwrap_or_default();
            let family = if self.graphics.has_brand_fonts() { super::gfx::FAMILY } else { "Segoe UI" };
            let face = wide(family);
            let mut name = [0u16; 32];
            name[..face.len().min(31)].copy_from_slice(&face[..face.len().min(31)]);
            let font = CreateFontIndirectW(&LOGFONTW {
                lfHeight: -((14.0 * self.scale).round() as i32),
                lfWeight: 400,
                lfCharSet: DEFAULT_CHARSET,
                lfQuality: CLEARTYPE_QUALITY,
                lfFaceName: name,
                ..Default::default()
            });
            SendMessageW(self.edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            if !self.edit_font.is_invalid() {
                let _ = DeleteObject(self.edit_font);
            }
            self.edit_font = font;
            let cue = wide(t(S::FilterPlaceholder));
            SendMessageW(self.edit, EM_SETCUEBANNER, WPARAM(1), LPARAM(cue.as_ptr() as isize));
            SendMessageW(self.edit, EM_SETLIMITTEXT, WPARAM(256), LPARAM(0));
            let _ = SetWindowSubclass(self.edit, Some(edit_proc), 3, 0);
        }
    }

    fn field_rect(&self) -> D2D_RECT_F {
        rect(PAD, TOOL_TOP, PAD + FIELD_W, TOOL_TOP + TOOL_H)
    }

    fn layout_edit(&self) {
        let r = self.mirror(self.field_rect());
        let s = self.scale;
        let text_h = (20.0 * s).round() as i32;
        let (left, right) = if self.rtl { (r.left + 12.0, r.right - 36.0) } else { (r.left + 36.0, r.right - 12.0) };
        unsafe {
            let _ = SetWindowPos(
                self.edit,
                None,
                (left * s) as i32,
                (((r.top + r.bottom) / 2.0) * s) as i32 - text_h / 2,
                ((right - left) * s) as i32,
                text_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.edit, if self.tab.has_filter() && self.confirm.is_none() { SW_SHOWNA } else { SW_HIDE });
        }
    }

    /// DEFAULT_W × DEFAULT_H DIPs, centred on the monitor under the pointer.
    fn fit(&self) {
        unsafe {
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let work = info.rcWork;
            let w = ((DEFAULT_W * self.scale) as i32).min(work.right - work.left);
            let h = ((DEFAULT_H * self.scale) as i32).min(work.bottom - work.top);
            let x = work.left + (work.right - work.left - w) / 2;
            let y = work.top + (work.bottom - work.top - h) / 2;
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER);
        }
    }

    fn size_changed(&mut self) {
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        self.w = client.right as f32 / self.scale;
        self.h = client.bottom as f32 / self.scale;
        self.scroll_to(self.scroll);
        self.layout_edit();
    }

    fn mirror(&self, r: D2D_RECT_F) -> D2D_RECT_F {
        if self.rtl {
            rect(self.w - r.right, r.top, self.w - r.left, r.bottom)
        } else {
            r
        }
    }

    fn mirror_x(&self, x: f32) -> f32 {
        if self.rtl {
            self.w - x
        } else {
            x
        }
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn width_of(&self, text: &str, format: &Option<IDWriteTextFormat>) -> f32 {
        format.as_ref().map_or(text.chars().count() as f32 * 7.5, |f| self.graphics.text_width(text, f))
    }

    // ---- Loading ----

    fn spawn(&mut self, job: Job, work: impl FnOnce() -> Loaded + Send + 'static) {
        if self.busy.contains(&job) {
            return;
        }
        self.busy.push(job);
        let sender = self.sender.clone();
        let hwnd = self.hwnd.0 as isize;
        std::thread::Builder::new()
            .name("tasks".into())
            .spawn(move || {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                }
                let result = work();
                let _ = sender.send(result);
                unsafe {
                    let _ = PostMessageW(HWND(hwnd as _), WM_LOADED, WPARAM(job as usize), LPARAM(0));
                }
            })
            .ok();
    }

    fn load_processes(&mut self) {
        let cache = self.cache.clone();
        self.spawn(Job::Processes, move || Loaded::Processes(cache.lock().map(|mut c| c.load()).unwrap_or_default()));
    }

    fn load(&mut self, tab: Tab) {
        match tab {
            Tab::Processes => self.load_processes(),
            Tab::Services => self.spawn(Job::Services, || Loaded::Services(services::list())),
            Tab::Startup => self.spawn(Job::Startup, || {
                let items = startup::list();
                let mut icons = HashMap::new();
                for item in &items {
                    if let Some(program) = &item.program {
                        if let Some(icon) = shell::file_icon(program) {
                            icons.insert(program.clone(), icon);
                        }
                    }
                }
                Loaded::Startup(items, icons)
            }),
            Tab::Connections => {
                self.spawn(Job::Connections, || Loaded::Connections(net::list()));
                // Names and icons come from the process list.
                self.load_processes();
            }
            Tab::History => {
                self.spawn(Job::History, || Loaded::History(History::read(&std::fs::read(recorder::path()).unwrap_or_default())));
                if self.processes.is_empty() {
                    self.load_processes();
                }
            }
            Tab::Locks => {
                if self.processes.is_empty() {
                    self.load_processes();
                }
            }
        }
    }

    fn tab_opened(&mut self) {
        if !self.loaded[self.tab.index()] || matches!(self.tab, Tab::Processes | Tab::Connections | Tab::History) {
            self.load(self.tab);
        }
        self.rebuild();
        self.layout_edit();
    }

    fn timer(&mut self) {
        if unsafe { IsIconic(self.hwnd).as_bool() || !IsWindowVisible(self.hwnd).as_bool() } {
            return;
        }
        match self.tab {
            Tab::Processes | Tab::Connections => self.load(self.tab),
            // The recorder writes every 15 seconds; there is no hurry.
            Tab::History => {
                self.clock = super::ui::clock();
                if recorder::unix_now() % 30 < 2 {
                    self.load(Tab::History);
                }
            }
            _ => {}
        }
    }

    fn received(&mut self, job: Job) {
        self.busy.retain(|j| *j != job);
        while let Ok(loaded) = self.receiver.try_recv() {
            match loaded {
                Loaded::Processes(list) => {
                    self.processes = list;
                    self.loaded[Tab::Processes.index()] = true;
                }
                Loaded::Services(list) => {
                    self.services = list;
                    self.loaded[Tab::Services.index()] = true;
                }
                Loaded::Startup(list, icons) => {
                    self.startup = list;
                    self.startup_icons = icons;
                    self.loaded[Tab::Startup.index()] = true;
                }
                Loaded::Connections(list) => {
                    self.connections = list;
                    self.loaded[Tab::Connections.index()] = true;
                }
                Loaded::Locks(generation, found) => {
                    if generation == self.locks_generation {
                        self.locks = Some(found);
                        self.loaded[Tab::Locks.index()] = true;
                    }
                }
                Loaded::History(history) => {
                    self.history = Some(history);
                    self.loaded[Tab::History.index()] = true;
                }
                Loaded::Done(outcome) => {
                    match outcome {
                        Outcome::Done | Outcome::Cancelled => {}
                        Outcome::Failed => self.show_notice(t(S::ChangeFailed)),
                    }
                    // Show how things are now.
                    let tab = self.tab;
                    self.load(tab);
                    if tab == Tab::Locks {
                        let target = self.locks_target.clone();
                        self.check_locks(target);
                    }
                }
            }
        }
        self.rebuild();
        self.invalidate();
    }

    fn show_notice(&mut self, text: &str) {
        self.notice = Some(text.to_owned());
        unsafe {
            SetTimer(self.hwnd, TIMER_NOTICE, 5000, None);
        }
    }

    fn check_locks(&mut self, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        self.locks_target = paths.clone();
        self.locks = None;
        self.locks_generation += 1;
        let generation = self.locks_generation;
        // A new check may start while an old one runs; the old answer is ignored.
        self.busy.retain(|j| *j != Job::Locks);
        self.spawn(Job::Locks, move || Loaded::Locks(generation, locks::find(&paths)));
        self.rebuild();
        self.invalidate();
    }

    fn change(&mut self, request: Request) {
        self.spawn(Job::Change, move || Loaded::Done(admin::perform(&request)));
    }

    // ---- Rows ----

    fn process_name(&self, pid: u32) -> (String, Option<i32>) {
        match self.processes.iter().find(|p| p.p.pid == pid) {
            Some(p) => (p.title.clone(), p.icon),
            None if pid == 0 => ("System Idle Process".into(), None),
            None => (String::new(), None),
        }
    }

    fn history_samples(&self) -> (i64, i64) {
        let to = recorder::unix_now();
        (to - RANGES[self.range], to)
    }

    /// The sample the busy list shows: the picked moment, or the latest one.
    fn moment_sample(&self) -> Option<&crate::history::Sample> {
        let history = self.history.as_ref()?;
        let (from, to) = self.history_samples();
        match self.moment {
            Some(time) => history.nearest(time, (RANGES[self.range] / 120).max(30)),
            None => history.range(from, to).last(),
        }
    }

    fn rebuild(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        let mut rows: Vec<Row> = match self.tab {
            Tab::Processes => self
                .processes
                .iter()
                .map(|p| {
                    let sub = (!p.title.eq_ignore_ascii_case(&p.p.name)).then(|| p.p.name.clone());
                    Row {
                        id: RowId::Process(p.p.pid, p.p.created),
                        cells: vec![
                            p.title.clone(),
                            digits(p.p.pid),
                            percent(p.p.cpu),
                            i18n::bytes(p.p.memory),
                            if p.p.io >= 1.0 { rate(p.p.io) } else { String::new() },
                        ],
                        sub,
                        keys: vec![Key::Text(p.title.to_lowercase()), Key::Num(p.p.pid as f64), Key::Num(p.p.cpu as f64), Key::Num(p.p.memory as f64), Key::Num(p.p.io)],
                        icon: p.icon,
                        dim: false,
                    }
                })
                .collect(),
            Tab::History => {
                let mut rows = Vec::new();
                if let (Some(history), Some(sample)) = (self.history.as_ref(), self.moment_sample()) {
                    for b in &sample.busy {
                        let name = history.name(b.name).to_owned();
                        let known = self.processes.iter().find(|p| p.p.name.eq_ignore_ascii_case(&name));
                        let title = known.map_or(name.clone(), |p| p.title.clone());
                        rows.push(Row {
                            id: RowId::Busy(name.clone()),
                            sub: (!title.eq_ignore_ascii_case(&name)).then(|| name.clone()),
                            cells: vec![title.clone(), percent(b.cpu), i18n::bytes(b.memory)],
                            keys: vec![Key::Text(title.to_lowercase()), Key::Num(b.cpu as f64), Key::Num(b.memory as f64)],
                            icon: known.and_then(|p| p.icon).or_else(|| shell::icon_index(&name, false).map(|(_, i)| i)),
                            dim: false,
                        });
                    }
                }
                rows
            }
            Tab::Startup => self
                .startup
                .iter()
                .map(|item| Row {
                    id: RowId::Startup(item.location, item.name.clone()),
                    cells: vec![item.name.clone(), item.command.clone(), location_label(item.location), t(if item.enabled { S::On } else { S::Off }).to_owned()],
                    sub: None,
                    keys: vec![
                        Key::Text(item.name.to_lowercase()),
                        Key::Text(item.command.to_lowercase()),
                        Key::Text(location_label(item.location)),
                        Key::Num(item.enabled as u8 as f64),
                    ],
                    icon: item.program.as_ref().and_then(|p| self.startup_icons.get(p).copied()),
                    dim: !item.enabled,
                })
                .collect(),
            Tab::Services => self
                .services
                .iter()
                .map(|s| {
                    let status = t(match s.state {
                        ServiceState::Running => S::Running,
                        ServiceState::Stopped => S::Stopped,
                        ServiceState::Changing => S::Changing,
                    });
                    let label = services::label(s).to_owned();
                    Row {
                        id: RowId::Service(s.name.clone()),
                        sub: (!label.eq_ignore_ascii_case(&s.name)).then(|| s.name.clone()),
                        cells: vec![label.clone(), status.to_owned(), start_type_label(s.start).to_owned(), if s.pid != 0 { digits(s.pid) } else { String::new() }],
                        keys: vec![Key::Text(label.to_lowercase()), Key::Text(status.to_owned()), Key::Text(start_type_label(s.start).to_owned()), Key::Num(s.pid as f64)],
                        icon: None,
                        dim: s.state == ServiceState::Stopped,
                    }
                })
                .collect(),
            Tab::Connections => self
                .connections
                .iter()
                .filter(|c| !self.listening_only || c.state == Some(TcpState::Listening) || c.protocol == Protocol::Udp)
                .map(|c| {
                    let (name, icon) = self.process_name(c.pid);
                    let local = net::address(c.local);
                    let remote = c.remote.map(net::address).unwrap_or_default();
                    let state = match c.state {
                        Some(TcpState::Listening) => t(S::Listening),
                        Some(TcpState::Established) => t(S::Established),
                        Some(TcpState::Other(_)) => t(S::Closing),
                        None => "",
                    };
                    let protocol = match (c.protocol, c.local.0.is_ipv6()) {
                        (Protocol::Tcp, false) => "TCP",
                        (Protocol::Tcp, true) => "TCPv6",
                        (Protocol::Udp, false) => "UDP",
                        (Protocol::Udp, true) => "UDPv6",
                    };
                    Row {
                        id: RowId::Connection(c.protocol, local.clone(), remote.clone(), c.pid),
                        cells: vec![name.clone(), digits(c.pid), protocol.into(), local.clone(), remote.clone(), state.into()],
                        sub: None,
                        keys: vec![
                            Key::Text(name.to_lowercase()),
                            Key::Num(c.pid as f64),
                            Key::Text(protocol.into()),
                            Key::Num(c.local.1 as f64),
                            Key::Text(remote),
                            Key::Text(state.into()),
                        ],
                        icon,
                        dim: false,
                    }
                })
                .collect(),
            Tab::Locks => self
                .locks
                .as_ref()
                .map(|found| {
                    found
                        .users
                        .iter()
                        .map(|u| {
                            let known = self.processes.iter().find(|p| p.p.pid == u.pid);
                            let name = if u.name.is_empty() { known.map_or(String::new(), |p| p.title.clone()) } else { u.name.clone() };
                            let kind = t(match u.kind {
                                locks::Kind::App => S::KindApp,
                                locks::Kind::Service => S::KindService,
                                locks::Kind::Explorer => S::KindExplorer,
                                locks::Kind::Other => S::KindOther,
                            });
                            Row {
                                id: RowId::Lock(u.pid, u.created),
                                cells: vec![name.clone(), digits(u.pid), kind.into()],
                                sub: known.map(|p| p.p.name.clone()).filter(|n| !n.eq_ignore_ascii_case(&name)),
                                keys: vec![Key::Text(name.to_lowercase()), Key::Num(u.pid as f64), Key::Text(kind.into())],
                                icon: known.and_then(|p| p.icon),
                                dim: false,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        if self.tab.has_filter() {
            rows.retain(|r| matches(r, &needle));
        }
        let (column, ascending) = self.sort[self.tab.index()];
        rows.sort_by(|a, b| {
            let order = match (a.keys.get(column), b.keys.get(column)) {
                (Some(Key::Num(x)), Some(Key::Num(y))) => x.total_cmp(y),
                (Some(Key::Text(x)), Some(Key::Text(y))) => x.cmp(y),
                _ => std::cmp::Ordering::Equal,
            };
            let order = if ascending { order } else { order.reverse() };
            order.then_with(|| a.cells[0].to_lowercase().cmp(&b.cells[0].to_lowercase()))
        });
        self.rows = rows;
        self.scroll_to(self.scroll);
    }

    fn selected_index(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.rows.iter().position(|r| &r.id == id)
    }

    // ---- Geometry ----

    fn window_buttons(&self) -> Vec<(Button, D2D_RECT_F)> {
        chrome::button_rects(&WINDOW_BUTTONS, self.w, PAD - 4.0, TOP + TITLE_H / 2.0)
    }

    fn tab_rects(&self) -> Vec<D2D_RECT_F> {
        let w = (self.w - 2.0 * PAD) / TABS.len() as f32;
        (0..TABS.len()).map(|i| rect(PAD + i as f32 * w, TABS_TOP, PAD + (i + 1) as f32 * w, TABS_TOP + TABS_H)).collect()
    }

    fn chart_rect(&self) -> D2D_RECT_F {
        let top = TOOL_TOP + TOOL_H + 16.0;
        let available = self.h - top - 16.0;
        let height = (available * 0.5).clamp(180.0, 340.0);
        rect(PAD, top, self.w - PAD, top + height)
    }

    /// Where the column header starts.
    fn list_top(&self) -> f32 {
        match self.tab {
            Tab::History => self.chart_rect().bottom + 16.0 + 32.0,
            _ => TOOL_TOP + TOOL_H + 16.0,
        }
    }

    fn rows_top(&self) -> f32 {
        self.list_top() + HEAD_H
    }

    fn rows_bottom(&self) -> f32 {
        self.h - 12.0
    }

    fn page_rows(&self) -> usize {
        (((self.rows_bottom() - self.rows_top()) / ROW_H).floor() as usize).max(1)
    }

    fn max_scroll(&self) -> f32 {
        (self.rows.len() as f32 * ROW_H - (self.rows_bottom() - self.rows_top())).max(0.0)
    }

    fn scroll_to(&mut self, value: f32) {
        let value = value.clamp(0.0, self.max_scroll());
        if (value - self.scroll).abs() > 0.01 {
            self.scroll = value;
            self.invalidate();
        }
    }

    fn reveal(&mut self, index: usize) {
        let top = index as f32 * ROW_H;
        let view = self.rows_bottom() - self.rows_top();
        if top < self.scroll {
            self.scroll_to(top);
        } else if top + ROW_H > self.scroll + view {
            self.scroll_to(top + ROW_H - view);
        }
    }

    /// Left and right of each column, before mirroring.
    fn column_edges(&self) -> Vec<(f32, f32)> {
        let columns = self.tab.columns();
        let (left, right) = (PAD, self.w - PAD);
        let fixed: f32 = columns.iter().map(|c| c.fixed).sum();
        let flex: f32 = columns.iter().map(|c| c.flex).sum::<f32>().max(0.001);
        let spare = (right - left - fixed).max(0.0);
        let mut x = left;
        columns
            .iter()
            .map(|c| {
                let w = c.fixed + spare * c.flex / flex;
                let edge = (x, x + w);
                x += w;
                edge
            })
            .collect()
    }

    /// The page's buttons and chips, before mirroring, with their labels and whether each is on or usable.
    fn tools(&self) -> Vec<(Tool, D2D_RECT_F, String, bool)> {
        let chip = |label: &str| self.width_of(label, &self.formats.tab) + 28.0;
        let mut start: Vec<(Tool, String, bool)> = Vec::new();
        let mut end: Vec<(Tool, String, bool)> = Vec::new();
        let selected = self.selected_index().map(|i| &self.rows[i].id);
        match self.tab {
            Tab::Processes => end.push((Tool::Primary, t(S::EndTask).into(), matches!(selected, Some(RowId::Process(..))))),
            Tab::Startup => {
                let item = selected.and_then(|id| self.startup_item(id));
                let label = if item.is_some_and(|i| !i.enabled) { S::TurnOn } else { S::TurnOff };
                end.push((Tool::Primary, t(label).into(), item.is_some()));
            }
            Tab::Services => {
                let service = selected.and_then(|id| self.service(id));
                let label = if service.is_some_and(|s| s.state == ServiceState::Running) { S::Stop } else { S::Start };
                end.push((Tool::Primary, t(label).into(), service.is_some_and(|s| s.state != ServiceState::Changing && (s.state == ServiceState::Running || s.start != StartType::Disabled))));
            }
            Tab::Connections => {
                end.push((Tool::Listening, t(S::ShowListening).into(), self.listening_only));
                let closable = selected.and_then(|id| self.connection(id)).is_some_and(|c| c.can_close());
                end.push((Tool::Primary, t(S::CloseConnection).into(), closable));
            }
            Tab::History => {
                for (i, m) in METRICS.iter().enumerate() {
                    start.push((Tool::Metric(i), metric_label(*m).into(), self.metric == i));
                }
                for (i, s) in [S::RangeHour, S::RangeDay, S::RangeWeek, S::RangeMonth].iter().enumerate() {
                    end.push((Tool::Range(i), t(*s).into(), self.range == i));
                }
            }
            Tab::Locks => {
                if !self.locks_target.is_empty() {
                    end.push((Tool::ChooseFile, t(S::ChooseFile).into(), true));
                    end.push((Tool::ChooseFolder, t(S::ChooseFolder).into(), true));
                }
            }
        }
        let mut out = Vec::new();
        let mut x = PAD;
        for (tool, label, on) in start {
            let w = chip(&label);
            out.push((tool, rect(x, TOOL_TOP, x + w, TOOL_TOP + TOOL_H), label, on));
            x += w + 8.0;
        }
        let mut x = self.w - PAD;
        for (tool, label, on) in end.into_iter().rev() {
            let w = chip(&label);
            out.push((tool, rect(x - w, TOOL_TOP, x, TOOL_TOP + TOOL_H), label, on));
            x -= w + 8.0;
        }
        out
    }

    /// Buttons inside empty states and the History caption.
    fn inline_tools(&self) -> Vec<(Tool, D2D_RECT_F, String)> {
        let mut out = Vec::new();
        let chip = |label: &str| self.width_of(label, &self.formats.tab) + 32.0;
        match self.tab {
            Tab::Locks if self.locks_target.is_empty() => {
                let (a, b) = (t(S::ChooseFile), t(S::ChooseFolder));
                let (wa, wb) = (chip(a), chip(b));
                let total = wa + 12.0 + wb;
                let x = (self.w - total) / 2.0;
                let y = self.empty_center() + 72.0;
                out.push((Tool::ChooseFile, rect(x, y, x + wa, y + TOOL_H), a.into()));
                out.push((Tool::ChooseFolder, rect(x + wa + 12.0, y, x + total, y + TOOL_H), b.into()));
            }
            Tab::History if !app::settings().keep_history => {
                let label = t(S::TurnOn);
                let w = chip(label);
                let y = self.empty_center() + 72.0;
                out.push((Tool::TurnOnHistory, rect((self.w - w) / 2.0, y, (self.w + w) / 2.0, y + TOOL_H), label.into()));
            }
            Tab::History => {
                let label = t(S::ClearHistory);
                let w = chip(label);
                let top = self.chart_rect().bottom + 16.0;
                out.push((Tool::ClearHistory, rect(self.w - PAD - w, top - 2.0, self.w - PAD, top + 28.0), label.into()));
            }
            _ => {}
        }
        out
    }

    fn empty_center(&self) -> f32 {
        match self.tab {
            Tab::Locks if self.locks_target.is_empty() => (TOOL_TOP + self.h) / 2.0 - 48.0,
            Tab::History => (TOOL_TOP + self.h) / 2.0 - 48.0,
            _ => (self.rows_top() + self.rows_bottom()) / 2.0 - 24.0,
        }
    }

    fn history_off(&self) -> bool {
        self.tab == Tab::History && !app::settings().keep_history
    }

    fn shows_list(&self) -> bool {
        match self.tab {
            Tab::Locks => !self.locks_target.is_empty(),
            Tab::History => !self.history_off(),
            _ => true,
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let inside = |r: D2D_RECT_F| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if let Some(_confirm) = &self.confirm {
            let (yes, no) = self.confirm_buttons();
            return if inside(self.mirror(yes)) {
                Some(Hit::ConfirmYes)
            } else if inside(self.mirror(no)) {
                Some(Hit::ConfirmNo)
            } else {
                None
            };
        }
        for (button, r) in self.window_buttons() {
            if inside(self.mirror(r)) {
                return Some(Hit::Window(button));
            }
        }
        for (i, r) in self.tab_rects().into_iter().enumerate() {
            if inside(self.mirror(r)) {
                return Some(Hit::Tab(i));
            }
        }
        for (tool, r, _, _) in self.tools() {
            if inside(self.mirror(r)) {
                return Some(Hit::Tool(tool));
            }
        }
        for (tool, r, _) in self.inline_tools() {
            if inside(self.mirror(r)) {
                return Some(Hit::Tool(tool));
            }
        }
        if self.tab.has_filter() && inside(self.mirror(self.field_rect())) {
            return Some(Hit::Field);
        }
        if self.tab == Tab::History && !self.history_off() && inside(self.chart_plot()) {
            return Some(Hit::Chart);
        }
        if !self.shows_list() {
            return None;
        }
        let top = self.list_top();
        if y >= top && y < top + HEAD_H && x >= PAD && x < self.w - PAD {
            for (i, (l, r)) in self.column_edges().into_iter().enumerate() {
                if inside(self.mirror(rect(l, top, r, top + HEAD_H))) {
                    return Some(Hit::Header(i));
                }
            }
        }
        if y >= self.rows_top() && y < self.rows_bottom() && x >= PAD && x < self.w - PAD {
            let index = ((y - self.rows_top() + self.scroll) / ROW_H) as usize;
            if index < self.rows.len() {
                return Some(Hit::Row(index));
            }
        }
        None
    }

    fn is_caption(&self, x: f32, y: f32) -> bool {
        self.confirm.is_none() && y < TABS_TOP - 4.0 && self.hit(x, y).is_none()
    }

    // ---- Lookups for the selected row ----

    fn process(&self, id: &RowId) -> Option<&ProcInfo> {
        match id {
            RowId::Process(pid, created) | RowId::Lock(pid, created) => self.processes.iter().find(|p| p.p.pid == *pid && p.p.created == *created),
            _ => None,
        }
    }

    fn startup_item(&self, id: &RowId) -> Option<&StartupItem> {
        match id {
            RowId::Startup(location, name) => self.startup.iter().find(|i| i.location == *location && &i.name == name),
            _ => None,
        }
    }

    fn service(&self, id: &RowId) -> Option<&Service> {
        match id {
            RowId::Service(name) => self.services.iter().find(|s| &s.name == name),
            _ => None,
        }
    }

    fn connection(&self, id: &RowId) -> Option<&Connection> {
        match id {
            RowId::Connection(protocol, local, remote, pid) => self
                .connections
                .iter()
                .find(|c| c.protocol == *protocol && c.pid == *pid && &net::address(c.local) == local && &c.remote.map(net::address).unwrap_or_default() == remote),
            _ => None,
        }
    }

    // ---- Painting ----

    fn paint(&self, hdc: HDC) {
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        if client.right <= 0 || client.bottom <= 0 {
            return;
        }
        // Drawn off screen first, so icons and text appear together without flicker.
        unsafe {
            let memory = CreateCompatibleDC(hdc);
            let bitmap = CreateCompatibleBitmap(hdc, client.right, client.bottom);
            let old = SelectObject(memory, bitmap);
            if let Some(canvas) = self.graphics.begin(memory, &client) {
                canvas.target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: self.scale, M12: 0.0, M21: 0.0, M22: self.scale, M31: 0.0, M32: 0.0 });
                self.draw(&canvas);
                canvas.end();
                // Under the confirmation sheet the list is dimmed; its icons are left out.
                if self.confirm.is_none() {
                    self.draw_icons(memory);
                }
            }
            let _ = BitBlt(hdc, 0, 0, client.right, client.bottom, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(memory);
        }
    }

    fn draw(&self, canvas: &Canvas) {
        let p = self.palette;
        let rtl = self.rtl;
        let f = &self.formats;
        canvas.clear(p.background);
        // Head.
        if let Some(format) = &f.title {
            canvas.text_side(t(S::Tasks), format, self.mirror(rect(PAD, TOP - 2.0, self.w - 160.0, TOP + TITLE_H + 2.0)), p.text, rtl, rtl);
        }
        let maximized = chrome::is_maximized(self.hwnd);
        for (button, r) in self.window_buttons() {
            let hovered = self.hover == Some(Hit::Window(button));
            chrome::draw_button(canvas, &p, button, self.mirror(r), hovered, hovered && self.pressed == Some(Hit::Window(button)), maximized);
        }
        // Tabs.
        let tabs = self.tab_rects();
        let track = rect(tabs[0].left, tabs[0].top, tabs[tabs.len() - 1].right, tabs[0].bottom);
        canvas.fill(self.mirror(track), TABS_H / 2.0, p.selected);
        for (i, r) in tabs.iter().enumerate() {
            let on = TABS[i] == self.tab;
            let inner = self.mirror(rect(r.left + 3.0, r.top + 3.0, r.right - 3.0, r.bottom - 3.0));
            if on {
                canvas.fill(inner, (TABS_H - 6.0) / 2.0, p.accent);
            } else if self.hover == Some(Hit::Tab(i)) {
                canvas.fill(inner, (TABS_H - 6.0) / 2.0, p.hover);
            }
            if let Some(format) = &f.tab {
                canvas.text(TABS[i].label(), format, inner, if on { p.on_accent } else { p.text }, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }
        // Toolbar.
        if self.tab.has_filter() {
            let field = self.mirror(self.field_rect());
            canvas.fill(field, 12.0, p.solid(p.selected));
            if self.hover == Some(Hit::Field) {
                canvas.stroke(field, 12.0, p.border, 1.0);
            }
            let icon_x = if rtl { field.right - 20.0 } else { field.left + 20.0 };
            canvas.icon(Icon::Search, point(icon_x, (field.top + field.bottom) / 2.0), 16.0, p.muted, rtl);
            let count = if self.rows.len() == 1 { t(S::OneItem).to_owned() } else { t(S::Items).replace("{count}", &i18n::number(self.rows.len() as u64)) };
            if let Some(format) = &f.small {
                let start = PAD + FIELD_W + 16.0;
                canvas.text_side(&count, format, self.mirror(rect(start, TOOL_TOP, start + 200.0, TOOL_TOP + TOOL_H)), p.muted, rtl, rtl);
            }
        }
        if self.tab == Tab::Locks && !self.locks_target.is_empty() {
            let tools_start = self.tools().iter().map(|(_, r, _, _)| r.left).fold(self.w - PAD, f32::min);
            let mut text = self.locks_target.join("  ·  ");
            if let Some(found) = &self.locks {
                let count = match (found.partial, found.files_checked) {
                    (false, 1) => t(S::OneFileChecked).to_owned(),
                    (partial, n) => t(if partial { S::FilesCheckedPartial } else { S::FilesChecked }).replace("{count}", &i18n::number(n as u64)),
                };
                // The Persian words first, so the line reads right to left.
                text = if rtl { format!("{count}  ·  {text}") } else { format!("{text}  ·  {count}") };
            }
            if let Some(format) = &f.small {
                canvas.text_side(&text, format, self.mirror(rect(PAD, TOOL_TOP, tools_start - 16.0, TOOL_TOP + TOOL_H)), p.muted, rtl, rtl);
            }
        }
        for (tool, r, label, on) in self.tools() {
            let r = self.mirror(r);
            let hovered = self.hover == Some(Hit::Tool(tool));
            let toggle = matches!(tool, Tool::Metric(_) | Tool::Range(_) | Tool::Listening);
            let enabled = toggle || on || !matches!(tool, Tool::Primary);
            let (fill, color) = if toggle && on {
                (p.accent, p.on_accent)
            } else if !enabled {
                (p.selected.alpha(p.selected.1 * 0.6), p.muted.alpha(0.6))
            } else if hovered {
                (p.hover, p.text)
            } else {
                (p.selected, p.text)
            };
            canvas.fill(r, TOOL_H / 2.0, fill);
            if let Some(format) = &f.tab {
                canvas.text(&label, format, r, color, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }
        // The page.
        match self.tab {
            Tab::History => self.draw_history(canvas),
            Tab::Locks if self.locks_target.is_empty() => self.empty_state(canvas, Some(Icon::Folder), t(S::LocksTitle), t(S::LocksHint)),
            _ => {}
        }
        if self.shows_list() {
            self.draw_list(canvas);
        }
        for (tool, r, label) in self.inline_tools() {
            let r = self.mirror(r);
            let hovered = self.hover == Some(Hit::Tool(tool));
            let quiet = tool == Tool::ClearHistory;
            let fill = if quiet && !hovered { Color(0, 0.0) } else if hovered { p.hover } else { p.selected };
            canvas.fill(r, (r.bottom - r.top) / 2.0, fill);
            if let Some(format) = if quiet { &f.small } else { &f.tab } {
                canvas.text(&label, format, r, if quiet { p.muted } else { p.text }, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }
        // A quiet notice at the bottom, when a change didn't work.
        if let (Some(notice), Some(format)) = (&self.notice, &f.body) {
            let w = self.width_of(notice, &f.body) + 40.0;
            let r = rect((self.w - w) / 2.0, self.h - 64.0, (self.w + w) / 2.0, self.h - 24.0);
            canvas.fill(r, 20.0, p.solid(p.elevated));
            canvas.stroke(r, 20.0, p.border, 1.0);
            canvas.text(notice, format, r, p.text, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        if self.confirm.is_some() {
            self.draw_confirm(canvas);
        }
    }

    fn empty_state(&self, canvas: &Canvas, icon: Option<Icon>, title: &str, hint: &str) {
        let p = self.palette;
        let f = &self.formats;
        let center = self.empty_center();
        if let Some(icon) = icon {
            canvas.icon(icon, point(self.w / 2.0, center - 48.0), 32.0, p.muted, false);
        }
        if let Some(format) = &f.big {
            canvas.text(title, format, rect(PAD, center - 24.0, self.w - PAD, center + 8.0), p.text, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        if let Some(format) = &f.wrap {
            let width = 480.0_f32.min(self.w - 2.0 * PAD);
            canvas.text(hint, format, rect((self.w - width) / 2.0, center + 8.0, (self.w + width) / 2.0, center + 52.0), p.muted, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
    }

    fn draw_list(&self, canvas: &Canvas) {
        let p = self.palette;
        let rtl = self.rtl;
        let f = &self.formats;
        let columns = self.tab.columns();
        let edges = self.column_edges();
        let top = self.list_top();
        let (sort_column, ascending) = self.sort[self.tab.index()];
        // Header.
        for (i, ((l, r), column)) in edges.iter().zip(&columns).enumerate() {
            let cell = rect(*l, top, *r, top + HEAD_H);
            if self.hover == Some(Hit::Header(i)) {
                canvas.fill(self.mirror(rect(l + 2.0, top + 2.0, r - 2.0, top + HEAD_H - 2.0)), 8.0, p.hover);
            }
            let label = t(column.label);
            let end = column.end;
            let inner = rect(l + CELL_PAD + if i == 0 && self.has_icons() { ICON_SLOT } else { 0.0 }, top, r - CELL_PAD, top + HEAD_H);
            if let Some(format) = &f.header {
                canvas.text_side(label, format, self.mirror(inner), if i == sort_column { p.text } else { p.muted }, end != rtl, rtl);
                if i == sort_column {
                    let w = self.width_of(label, &f.header);
                    let x = if end { inner.right - w - 12.0 } else { inner.left + w + 12.0 };
                    let x = if end { x.max(cell.left + 8.0) } else { x.min(cell.right - 8.0) };
                    // A small caret, drawn with lines: thin icon shapes drop out at this size.
                    let (cx, cy) = (self.mirror_x(x), top + HEAD_H / 2.0);
                    let d = if ascending { -1.0 } else { 1.0 };
                    canvas.line(point(cx - 4.0, cy - 2.0 * d), point(cx, cy + 2.0 * d), p.text, 1.5);
                    canvas.line(point(cx, cy + 2.0 * d), point(cx + 4.0, cy - 2.0 * d), p.text, 1.5);
                }
            }
        }
        canvas.line(point(PAD, top + HEAD_H - 0.5), point(self.w - PAD, top + HEAD_H - 0.5), p.border, 1.0);
        // Rows.
        let (view_top, view_bottom) = (self.rows_top(), self.rows_bottom());
        unsafe {
            canvas.target.PushAxisAlignedClip(&rect(0.0, view_top, self.w, view_bottom), windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        let first = (self.scroll / ROW_H) as usize;
        let selected = self.selected_index();
        for (i, row) in self.rows.iter().enumerate().skip(first) {
            let y = view_top + i as f32 * ROW_H - self.scroll;
            if y > view_bottom {
                break;
            }
            let band = self.mirror(rect(PAD, y + 1.0, self.w - PAD, y + ROW_H - 1.0));
            if selected == Some(i) {
                canvas.fill(band, 8.0, p.selected);
                if self.focus_list && unsafe { GetFocus() } == self.hwnd {
                    canvas.stroke(band, 8.0, p.accent.alpha(0.6), 1.0);
                }
            } else if self.hover == Some(Hit::Row(i)) {
                canvas.fill(band, 8.0, p.hover);
            }
            let color = if row.dim { p.muted } else { p.text };
            for (c, ((l, r), column)) in edges.iter().zip(&columns).enumerate() {
                let Some(text) = row.cells.get(c) else { continue };
                let mut left = l + CELL_PAD;
                if c == 0 && self.has_icons() {
                    left += ICON_SLOT;
                }
                let right = r - CELL_PAD;
                if right <= left {
                    continue;
                }
                let format = if c == 0 { &f.medium } else { &f.body };
                let Some(format) = format else { continue };
                if c == 0 {
                    if let Some(sub) = &row.sub {
                        let w = self.width_of(text, &f.medium).min(right - left);
                        canvas.text_side(text, format, self.mirror(rect(left, y, left + w + 1.0, y + ROW_H)), color, rtl, rtl);
                        if let Some(small) = &f.small {
                            if left + w + 8.0 < right {
                                canvas.text_side(sub, small, self.mirror(rect(left + w + 8.0, y, right, y + ROW_H)), p.muted, rtl, rtl);
                            }
                        }
                        continue;
                    }
                }
                let cell_color = if c > 0 && !column.end { p.muted.mix(color, 0.35) } else { color };
                canvas.text_side(text, format, self.mirror(rect(left, y, right, y + ROW_H)), cell_color, column.end != rtl, rtl);
            }
        }
        unsafe {
            canvas.target.PopAxisAlignedClip();
        }
        // Scroll indicator.
        let max = self.max_scroll();
        if max > 0.0 {
            let view = view_bottom - view_top - 8.0;
            let total = view + max;
            let thumb = (view * view / total).max(32.0);
            let y = view_top + 4.0 + (view - thumb) * (self.scroll / max);
            let bar = self.mirror(rect(self.w - PAD + 8.0, y, self.w - PAD + 12.0, y + thumb));
            canvas.fill(bar, 2.0, p.muted.alpha(0.45));
        }
        // Nothing to show.
        if self.rows.is_empty() {
            let loading = !self.loaded[self.tab.index()] || (self.tab == Tab::Locks && self.locks.is_none());
            let (title, hint) = if self.tab == Tab::Locks && loading {
                (t(S::Checking), "")
            } else if loading {
                (t(S::Loading), "")
            } else if self.tab == Tab::Locks {
                (t(S::NotInUse), t(S::NotInUseHint))
            } else if self.tab == Tab::History {
                if self.history.as_ref().is_some_and(|h| !h.samples.is_empty()) {
                    ("", if self.moment.is_some() { t(S::HistoryGap) } else { t(S::HistoryPick) })
                } else {
                    ("", "")
                }
            } else if self.filter.trim().is_empty() {
                (t(S::NothingHere), "")
            } else {
                (t(S::NoneMatch), "")
            };
            if self.tab == Tab::History {
                if let Some(format) = &f.body {
                    canvas.text(hint, format, rect(PAD, view_top, self.w - PAD, view_top + 48.0), p.muted, DWRITE_TEXT_ALIGNMENT_CENTER);
                }
            } else {
                self.empty_state(canvas, None, title, hint);
            }
        }
    }

    fn has_icons(&self) -> bool {
        !matches!(self.tab, Tab::Services)
    }

    /// Program icons, drawn by GDI after Direct2D has finished.
    fn draw_icons(&self, hdc: HDC) {
        if !self.shows_list() || !self.has_icons() {
            return;
        }
        let Some(list) = shell::image_list() else { return };
        let s = self.scale;
        let (view_top, view_bottom) = (self.rows_top(), self.rows_bottom());
        let edges = self.column_edges();
        let Some(&(left, _)) = edges.first() else { return };
        unsafe {
            let (mut size, mut cy) = (16, 16);
            let _ = ImageList_GetIconSize(list, Some(&mut size), Some(&mut cy));
            let _ = IntersectClipRect(hdc, 0, (view_top * s) as i32, (self.w * s) as i32, (view_bottom * s) as i32);
            let first = (self.scroll / ROW_H) as usize;
            for (i, row) in self.rows.iter().enumerate().skip(first) {
                let y = view_top + i as f32 * ROW_H - self.scroll;
                if y > view_bottom {
                    break;
                }
                let icon = row.icon.or_else(|| matches!(row.id, RowId::Process(..) | RowId::Lock(..) | RowId::Connection(..)).then(|| shell::icon_index("x.exe", false).map(|(_, i)| i)).flatten());
                let Some(icon) = icon else { continue };
                let cx = self.mirror_x(left + CELL_PAD + 8.0) * s;
                let cy_mid = (y + ROW_H / 2.0) * s;
                let _ = ImageList_Draw(list, icon, hdc, cx as i32 - size / 2, cy_mid as i32 - size / 2, ILD_TRANSPARENT);
            }
            SelectClipRgn(hdc, None);
        }
    }

    fn chart_plot(&self) -> D2D_RECT_F {
        let c = self.chart_rect();
        rect(c.left + 16.0, c.top + 48.0, c.right - 16.0, c.bottom - 32.0)
    }

    fn draw_history(&self, canvas: &Canvas) {
        let p = self.palette;
        let rtl = self.rtl;
        let f = &self.formats;
        if self.history_off() {
            self.empty_state(canvas, Some(Icon::Uptime), t(S::HistoryOff), t(S::HistoryOffHint));
            return;
        }
        let card = self.chart_rect();
        canvas.fill(card, 18.0, p.elevated);
        canvas.stroke(card, 18.0, p.border, 1.0);
        let metric = METRICS[self.metric];
        let (from, to) = self.history_samples();
        let plot = self.chart_plot();
        let count = (((plot.right - plot.left) / 5.0) as usize).clamp(24, 288);
        let buckets = self.history.as_ref().map(|h| h.buckets(from, to, count, metric)).unwrap_or_default();
        let values: Vec<f32> = buckets.iter().flatten().copied().collect();
        let percent_metric = matches!(metric, Metric::Cpu | Metric::Memory);
        let top_value = if percent_metric { 1.0 } else { values.iter().copied().fold(1024.0, f32::max) * 1.1 };
        let show = |v: f32| if percent_metric { percent(v) } else { rate(v as f64) };
        // Caption: the reading and its average and peak.
        if let Some(format) = &f.heading {
            canvas.text_side(metric_label(metric), format, self.mirror(rect(card.left + 16.0, card.top + 12.0, card.right - 16.0, card.top + 40.0)), p.text, rtl, rtl);
        }
        if !values.is_empty() {
            let average = values.iter().sum::<f32>() / values.len() as f32;
            let peak = values.iter().copied().fold(0.0, f32::max);
            let text = format!("{}  ·  {}", t(S::Average).replace("{value}", &show(average)), t(S::Peak).replace("{value}", &show(peak)));
            if let Some(format) = &f.small {
                canvas.text_side(&text, format, self.mirror(rect(card.left + 16.0, card.top + 12.0, card.right - 16.0, card.top + 40.0)), p.muted, !rtl, rtl);
            }
        }
        // Grid.
        for k in 0..=2 {
            let y = plot.bottom - (plot.bottom - plot.top) * k as f32 / 2.0;
            canvas.line(point(plot.left, y), point(plot.right, y), p.border.alpha(if k == 0 { 1.0 } else { 0.6 }), 1.0);
        }
        if values.is_empty() {
            let (title, hint) = (t(S::HistoryEmpty), t(S::HistoryEmptyHint));
            if let Some(format) = &f.heading {
                canvas.text(title, format, rect(plot.left, plot.top + 10.0, plot.right, plot.top + 40.0), p.text, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            if let Some(format) = &f.wrap {
                canvas.text(hint, format, rect(plot.left + 24.0, plot.top + 40.0, plot.right - 24.0, plot.bottom), p.muted, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        } else {
            let step = (plot.right - plot.left) / count as f32;
            for (i, value) in buckets.iter().enumerate() {
                let Some(value) = value else { continue };
                let h = ((value / top_value).clamp(0.0, 1.0) * (plot.bottom - plot.top)).max(1.0);
                let x = plot.left + i as f32 * step;
                let bar = self.mirror(rect(x + 0.5, plot.bottom - h, x + step - 0.5, plot.bottom));
                canvas.fill(bar, 1.0, p.accent.alpha(0.85));
            }
        }
        // The picked moment.
        if let Some(sample) = self.moment_sample() {
            if self.moment.is_some() {
                let x = plot.left + (sample.time - from) as f32 / (to - from) as f32 * (plot.right - plot.left);
                let x = self.mirror_x(x);
                canvas.line(point(x, plot.top - 4.0), point(x, plot.bottom), p.text.alpha(0.7), 1.5);
                canvas.disc(point(x, plot.top - 4.0), 3.5, p.text);
            }
        }
        // Time along the bottom.
        if let Some(format) = &f.small {
            for k in 0..4 {
                let fraction = k as f32 / 3.0;
                let time = from + ((to - from) as f32 * fraction) as i64;
                let label = self.axis_label(time);
                let x = plot.left + (plot.right - plot.left) * fraction;
                let r = match k {
                    0 => rect(plot.left, plot.bottom + 4.0, plot.left + 160.0, plot.bottom + 28.0),
                    3 => rect(plot.right - 160.0, plot.bottom + 4.0, plot.right, plot.bottom + 28.0),
                    _ => rect(x - 80.0, plot.bottom + 4.0, x + 80.0, plot.bottom + 28.0),
                };
                let r = self.mirror(r);
                match k {
                    0 => canvas.text_side(&label, format, r, p.muted, rtl, rtl),
                    3 => canvas.text_side(&label, format, r, p.muted, !rtl, rtl),
                    _ => canvas.text(&label, format, r, p.muted, DWRITE_TEXT_ALIGNMENT_CENTER),
                }
            }
        }
        // Caption of the list below.
        let top = card.bottom + 16.0;
        let caption = match self.moment_sample() {
            Some(sample) => t(S::HistoryAt).replace("{time}", &super::ui::format_date(sample.time * 10_000_000 + 116_444_736_000_000_000, self.clock)),
            None => String::new(),
        };
        if let Some(format) = &f.heading {
            canvas.text_side(&caption, format, self.mirror(rect(PAD, top - 2.0, self.w - PAD - 160.0, top + 28.0)), p.text, rtl, rtl);
        }
    }

    fn axis_label(&self, unix: i64) -> String {
        let filetime = unix * 10_000_000 + 116_444_736_000_000_000 + self.clock.utc_offset;
        let (year, month, day, hour, minute) = crate::core::query::civil_from_filetime(filetime);
        let text = if RANGES[self.range] <= 86_400 {
            format!("\u{200E}{hour:02}:{minute:02}\u{200E}")
        } else if self.rtl {
            let (_, jm, jd) = super::ui::jalali(year, month, day);
            format!("\u{200E}{jm:02}/{jd:02}\u{200E}")
        } else {
            format!("{month:02}-{day:02}")
        };
        i18n::localize_digits(&text)
    }

    fn confirm_card(&self) -> D2D_RECT_F {
        let w = 440.0_f32.min(self.w - 48.0);
        let h = 180.0;
        rect((self.w - w) / 2.0, (self.h - h) / 2.0, (self.w + w) / 2.0, (self.h + h) / 2.0)
    }

    /// (confirm, cancel), before mirroring.
    fn confirm_buttons(&self) -> (D2D_RECT_F, D2D_RECT_F) {
        let card = self.confirm_card();
        let label = self.confirm.as_ref().map_or(String::new(), |c| c.button.clone());
        let yes_w = self.width_of(&label, &self.formats.tab) + 40.0;
        let no_w = self.width_of(t(S::Cancel), &self.formats.tab) + 40.0;
        let y = card.bottom - 24.0 - TOOL_H;
        let yes = rect(card.right - 24.0 - yes_w, y, card.right - 24.0, y + TOOL_H);
        let no = rect(yes.left - 8.0 - no_w, y, yes.left - 8.0, y + TOOL_H);
        (yes, no)
    }

    fn draw_confirm(&self, canvas: &Canvas) {
        let Some(confirm) = &self.confirm else { return };
        let p = self.palette;
        let rtl = self.rtl;
        let f = &self.formats;
        canvas.fill(rect(0.0, 0.0, self.w, self.h), 0.0, Color(0x000000, if p.dark { 0.5 } else { 0.28 }));
        let card = self.confirm_card();
        canvas.fill(card, 18.0, p.solid(p.elevated));
        canvas.stroke(card, 18.0, p.border, 1.0);
        if let Some(format) = &f.heading {
            canvas.text_side(&confirm.title, format, self.mirror(rect(card.left + 24.0, card.top + 20.0, card.right - 24.0, card.top + 48.0)), p.text, rtl, rtl);
        }
        if let Some(format) = &f.wrap {
            let r = self.mirror(rect(card.left + 24.0, card.top + 52.0, card.right - 24.0, card.bottom - 72.0));
            if let Some(layout) = self.graphics.layout(&confirm.text, format, r.right - r.left, r.bottom - r.top) {
                unsafe {
                    let _ = layout.SetParagraphAlignment(windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                    if rtl {
                        let _ = layout.SetReadingDirection(windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                    }
                }
                canvas.layout(&layout, point(r.left, r.top), p.muted);
            }
        }
        let (yes, no) = self.confirm_buttons();
        let hover_yes = self.hover == Some(Hit::ConfirmYes);
        let hover_no = self.hover == Some(Hit::ConfirmNo);
        canvas.fill(self.mirror(no), TOOL_H / 2.0, if hover_no { p.hover } else { p.selected });
        canvas.fill(self.mirror(yes), TOOL_H / 2.0, if hover_yes { p.error } else { p.error.alpha(0.88) });
        if let Some(format) = &f.tab {
            canvas.text(t(S::Cancel), format, self.mirror(no), p.text, DWRITE_TEXT_ALIGNMENT_CENTER);
            canvas.text(&confirm.button, format, self.mirror(yes), Color::hex(0xFFFFFF), DWRITE_TEXT_ALIGNMENT_CENTER);
        }
    }

    // ---- Changes ----

    fn switch_tab(&mut self, index: usize) {
        let tab = TABS[index % TABS.len()];
        if tab == self.tab {
            return;
        }
        self.tab = tab;
        self.clear_filter();
        self.selected = None;
        self.scroll = 0.0;
        self.hover = None;
        app::update_settings(|s| s.tasks_tab = index as u32 % TABS.len() as u32);
        self.tab_opened();
        self.invalidate();
    }

    fn sort_by(&mut self, column: usize) {
        let entry = &mut self.sort[self.tab.index()];
        if entry.0 == column {
            entry.1 = !entry.1;
        } else {
            let numeric = self.tab.columns()[column].end;
            *entry = (column, !numeric);
        }
        self.rebuild();
        self.invalidate();
    }

    fn select(&mut self, index: usize) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.id.clone());
            self.reveal(index);
            self.invalidate();
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let current = self.selected_index().map_or(-1, |i| i as isize);
        let next = if current < 0 && delta > 0 { 0 } else { (current + delta).clamp(0, self.rows.len() as isize - 1) };
        self.select(next as usize);
    }

    fn pick_moment(&mut self, x: f32) {
        let plot = self.chart_plot();
        let x = if self.rtl { self.w - x } else { x };
        let fraction = ((x - plot.left) / (plot.right - plot.left)).clamp(0.0, 1.0);
        let (from, to) = self.history_samples();
        self.moment = Some(from + ((to - from) as f32 * fraction) as i64);
        self.selected = None;
        self.scroll = 0.0;
        self.rebuild();
        self.invalidate();
    }

    /// What the main button does for the selected row; `None` when it needs a confirmation first.
    fn primary(&mut self) {
        let Some(index) = self.selected_index() else { return };
        let id = self.rows[index].id.clone();
        match self.tab {
            Tab::Processes => self.end(&id, false),
            Tab::Startup => {
                if let Some(item) = self.startup_item(&id) {
                    let request = Request::Startup { location: item.location, name: item.name.clone(), enabled: !item.enabled };
                    self.change(request);
                }
            }
            Tab::Services => {
                if let Some(service) = self.service(&id) {
                    let action = if service.state == ServiceState::Running { ServiceAction::Stop } else { ServiceAction::Start };
                    let request = Request::Service { name: service.name.clone(), action };
                    self.change(request);
                }
            }
            Tab::Connections => self.close_connection(&id),
            _ => {}
        }
    }

    fn end(&mut self, id: &RowId, tree: bool) {
        let (pid, created) = match id {
            RowId::Process(pid, created) | RowId::Lock(pid, created) => (*pid, *created),
            RowId::Connection(_, _, _, pid) => match self.processes.iter().find(|p| p.p.pid == *pid) {
                Some(p) => (p.p.pid, p.p.created),
                None => return,
            },
            _ => return,
        };
        if pid <= 4 {
            return;
        }
        let list: Vec<Process> = self.processes.iter().map(|p| p.p.clone()).collect();
        let Some(info) = self.processes.iter().find(|p| p.p.pid == pid) else {
            // Not in the list yet (a file lock found it first): end it as asked.
            self.change(Request::End(vec![(pid, created)]));
            return;
        };
        let name = info.title.clone();
        let critical = procs::is_critical(&info.p.name);
        let targets: Vec<(u32, i64)> = if tree { procs::tree(&list, pid).iter().map(|p| (p.pid, p.created)).collect() } else { vec![(pid, created)] };
        let request = Request::End(targets.clone());
        if critical || (tree && targets.len() > 1) {
            let text = if critical {
                t(S::EndCritical).to_owned()
            } else if targets.len() == 2 {
                t(S::EndTreeTextOne).to_owned()
            } else {
                t(S::EndTreeText).replace("{count}", &i18n::number(targets.len() as u64 - 1))
            };
            self.confirm = Some(Confirm {
                title: t(S::EndTitle).replace("{name}", &name),
                text,
                button: t(if tree { S::EndTree } else { S::EndTask }).into(),
                request,
            });
            self.hover = None;
            self.layout_edit();
            unsafe {
                let _ = SetFocus(self.hwnd);
            }
            self.invalidate();
        } else {
            self.change(request);
        }
    }

    fn close_connection(&mut self, id: &RowId) {
        let Some(c) = self.connection(id) else { return };
        if let (std::net::IpAddr::V4(local), Some((std::net::IpAddr::V4(remote), remote_port))) = (c.local.0, c.remote) {
            let request = Request::CloseTcp { local: (local, c.local.1), remote: (remote, remote_port) };
            self.change(request);
        }
    }

    fn answer_confirm(&mut self, yes: bool) {
        if let Some(confirm) = self.confirm.take() {
            if yes {
                self.change(confirm.request);
            }
        }
        self.layout_edit();
        self.invalidate();
    }

    /// Empties the filter. The edit control's change notice arrives while this
    /// window is borrowed and is dropped, so the filter is cleared here first.
    fn clear_filter(&mut self) -> bool {
        if self.filter.is_empty() {
            return false;
        }
        self.filter.clear();
        unsafe {
            let _ = SetWindowTextW(self.edit, windows::core::w!(""));
        }
        self.rebuild();
        self.invalidate();
        true
    }
}

fn metric_label(metric: Metric) -> &'static str {
    t(match metric {
        Metric::Cpu => S::Cpu,
        Metric::Memory => S::Memory,
        Metric::Disk => S::Disk,
        Metric::Network => S::Network,
    })
}

// ---- Menus and dialogs (outside `with`, because they run their own message loops) ----

const M_END: u32 = 1;
const M_END_TREE: u32 = 2;
const M_LOCATION: u32 = 3;
const M_PROPERTIES: u32 = 4;
const M_COPY_NAME: u32 = 5;
const M_TOGGLE: u32 = 6;
const M_START: u32 = 10;
const M_STOP: u32 = 11;
const M_RESTART: u32 = 12;
const M_SET_AUTO: u32 = 13;
const M_SET_DELAYED: u32 = 14;
const M_SET_MANUAL: u32 = 15;
const M_SET_DISABLED: u32 = 16;
const M_CLOSE: u32 = 20;
const M_COPY_ADDRESS: u32 = 21;
const M_COPY_COMMAND: u32 = 22;

struct MenuPlan {
    entries: Vec<Entry>,
    id: RowId,
    path: Option<String>,
    copy: Vec<(u32, String)>,
}

fn plan_menu(w: &Window, index: usize) -> Option<MenuPlan> {
    let row = w.rows.get(index)?;
    let id = row.id.clone();
    let item = |id: u32, s: S| Entry::Item { id, label: t(s).to_owned(), shortcut: None, danger: false };
    let danger = |id: u32, s: S| Entry::Item { id, label: t(s).to_owned(), shortcut: None, danger: true };
    let mut entries = Vec::new();
    let mut copy = vec![(M_COPY_NAME, row.cells[0].clone())];
    let mut path = None;
    match &id {
        RowId::Process(..) | RowId::Lock(..) => {
            path = w.process(&id).and_then(|p| p.path.clone());
            entries.push(danger(M_END, S::EndTask));
            if matches!(id, RowId::Process(..)) {
                entries.push(danger(M_END_TREE, S::EndTree));
            }
        }
        RowId::Startup(..) => {
            let item_ = w.startup_item(&id)?;
            path = item_.program.clone();
            entries.push(item(M_TOGGLE, if item_.enabled { S::TurnOff } else { S::TurnOn }));
            copy.push((M_COPY_COMMAND, item_.command.clone()));
        }
        RowId::Service(..) => {
            let s = w.service(&id)?;
            if s.state == ServiceState::Running {
                entries.push(item(M_STOP, S::Stop));
                entries.push(item(M_RESTART, S::Restart));
            } else if s.start != StartType::Disabled {
                entries.push(item(M_START, S::Start));
            }
            entries.push(Entry::Separator);
            for (m, label, kind) in [
                (M_SET_AUTO, S::SetAutomatic, StartType::Automatic),
                (M_SET_DELAYED, S::SetDelayed, StartType::AutomaticDelayed),
                (M_SET_MANUAL, S::SetManual, StartType::Manual),
                (M_SET_DISABLED, S::SetDisabled, StartType::Disabled),
            ] {
                if s.start != kind {
                    entries.push(item(m, label));
                }
            }
        }
        RowId::Connection(_, local, remote, pid) => {
            let c = w.connection(&id)?;
            if c.can_close() {
                entries.push(item(M_CLOSE, S::CloseConnection));
            }
            if *pid > 4 {
                entries.push(danger(M_END, S::EndTask));
            }
            path = w.processes.iter().find(|p| p.p.pid == *pid).and_then(|p| p.path.clone());
            copy.push((M_COPY_ADDRESS, if remote.is_empty() { local.clone() } else { remote.clone() }));
        }
        RowId::Busy(name) => {
            path = w.processes.iter().find(|p| p.p.name.eq_ignore_ascii_case(name)).and_then(|p| p.path.clone());
        }
    }
    if path.is_some() {
        if !entries.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.push(item(M_LOCATION, S::OpenFileLocation));
        entries.push(item(M_PROPERTIES, S::Properties));
    }
    if !entries.is_empty() {
        entries.push(Entry::Separator);
    }
    entries.push(item(M_COPY_NAME, S::CopyName));
    if copy.iter().any(|(m, _)| *m == M_COPY_ADDRESS) {
        entries.push(item(M_COPY_ADDRESS, S::CopyAddress));
    }
    if copy.iter().any(|(m, _)| *m == M_COPY_COMMAND) {
        entries.push(item(M_COPY_COMMAND, S::ColumnCommand));
    }
    Some(MenuPlan { entries, id, path, copy })
}

fn row_menu(hwnd: HWND, index: usize) {
    let Some(plan) = with(|w| {
        w.select(index);
        plan_menu(w, index)
    })
    .flatten() else {
        return;
    };
    let dark = app::dark_ui(app::settings().theme);
    let command = menu::track(hwnd, plan.entries, &Default::default(), false, dark);
    let id = plan.id;
    match command {
        0 => {}
        M_LOCATION => {
            if let Some(path) = plan.path {
                shell::show_in_folder(&[path]);
            }
        }
        M_PROPERTIES => {
            if let Some(path) = plan.path {
                shell::properties(hwnd, &path);
            }
        }
        M_COPY_NAME | M_COPY_ADDRESS | M_COPY_COMMAND => {
            if let Some((_, text)) = plan.copy.iter().find(|(m, _)| *m == command) {
                shell::copy_text(hwnd, text);
            }
        }
        M_END => {
            with(|w| w.end(&id, false));
        }
        M_END_TREE => {
            with(|w| w.end(&id, true));
        }
        M_TOGGLE => {
            with(|w| w.primary());
        }
        M_CLOSE => {
            with(|w| w.close_connection(&id));
        }
        M_START | M_STOP | M_RESTART | M_SET_AUTO | M_SET_DELAYED | M_SET_MANUAL | M_SET_DISABLED => {
            if let RowId::Service(name) = id {
                let action = match command {
                    M_START => ServiceAction::Start,
                    M_STOP => ServiceAction::Stop,
                    M_RESTART => ServiceAction::Restart,
                    M_SET_AUTO => ServiceAction::SetStart(StartType::Automatic),
                    M_SET_DELAYED => ServiceAction::SetStart(StartType::AutomaticDelayed),
                    M_SET_MANUAL => ServiceAction::SetStart(StartType::Manual),
                    _ => ServiceAction::SetStart(StartType::Disabled),
                };
                with(|w| w.change(Request::Service { name, action }));
            }
        }
        _ => {}
    }
}

/// The Windows file (or folder) picker.
fn choose(hwnd: HWND, folder: bool) -> Option<String> {
    use windows::Win32::System::Com::*;
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut options = dialog.GetOptions().ok()?;
        options |= FOS_FORCEFILESYSTEM | FOS_NODEREFERENCELINKS;
        if folder {
            options |= FOS_PICKFOLDERS;
        }
        dialog.SetOptions(options).ok()?;
        dialog.Show(hwnd).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        text
    }
}

fn activate(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Window(button) => chrome::press(hwnd, button, || unsafe {
            let _ = DestroyWindow(hwnd);
        }),
        Hit::Tab(i) => {
            with(|w| w.switch_tab(i));
        }
        Hit::Field => {
            if let Some(edit) = with(|w| w.edit) {
                unsafe {
                    let _ = SetFocus(edit);
                }
            }
        }
        Hit::Header(i) => {
            with(|w| w.sort_by(i));
        }
        Hit::Row(i) => {
            with(|w| {
                w.focus_list = true;
                w.select(i)
            });
        }
        Hit::Chart => {}
        Hit::ConfirmYes | Hit::ConfirmNo => {
            with(|w| w.answer_confirm(hit == Hit::ConfirmYes));
        }
        Hit::Tool(tool) => match tool {
            Tool::Primary => {
                with(|w| w.primary());
            }
            Tool::Listening => {
                with(|w| {
                    w.listening_only = !w.listening_only;
                    w.rebuild();
                    w.invalidate();
                });
            }
            Tool::Metric(i) => {
                with(|w| {
                    w.metric = i;
                    w.invalidate();
                });
            }
            Tool::Range(i) => {
                with(|w| {
                    w.range = i;
                    w.moment = None;
                    w.rebuild();
                    w.invalidate();
                });
            }
            Tool::ChooseFile | Tool::ChooseFolder => {
                if let Some(path) = choose(hwnd, tool == Tool::ChooseFolder) {
                    with(|w| w.check_locks(vec![path]));
                }
            }
            Tool::ClearHistory => {
                recorder::clear();
                with(|w| {
                    w.history = Some(History::default());
                    w.moment = None;
                    w.rebuild();
                    w.invalidate();
                });
            }
            Tool::TurnOnHistory => {
                app::set_keep_history(true);
                with(|w| {
                    w.load(Tab::History);
                    w.invalidate();
                });
            }
        },
    }
}

fn mouse(lparam: LPARAM, scale: f32) -> (f32, f32) {
    ((lparam.0 & 0xFFFF) as i16 as f32 / scale, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale)
}

fn dropped(drop: HDROP) -> Vec<String> {
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::new();
        for i in 0..count.min(64) {
            let length = DragQueryFileW(drop, i, None) as usize;
            let mut buffer = vec![0u16; length + 1];
            DragQueryFileW(drop, i, Some(&mut buffer));
            paths.push(String::from_utf16_lossy(&buffer[..length]));
        }
        DragFinish(drop);
        paths
    }
}

extern "system" fn edit_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        if message == WM_KEYDOWN {
            let key = VIRTUAL_KEY(wparam.0 as u16);
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if matches!(key, VK_DOWN | VK_UP | VK_NEXT | VK_PRIOR | VK_ESCAPE | VK_RETURN | VK_F5) || (key == VK_TAB && ctrl) {
                if let Ok(parent) = GetParent(hwnd) {
                    if key == VK_DOWN || key == VK_UP {
                        let _ = SetFocus(parent);
                    }
                    SendMessageW(parent, WM_KEYDOWN, wparam, lparam);
                }
                return LRESULT(0);
            }
        }
        // No beep for Esc and Enter.
        if message == WM_CHAR && (wparam.0 == 0x1B || wparam.0 == 0x0D) {
            return LRESULT(0);
        }
        if message == WM_SETFOCUS || message == WM_KILLFOCUS {
            if let Ok(parent) = GetParent(hwnd) {
                let _ = InvalidateRect(parent, None, false);
            }
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let caption = |x: f32, y: f32| WINDOW.with(|cell| cell.try_borrow().ok().and_then(|w| w.as_ref().map(|w| w.is_caption(x, y)))).unwrap_or(false);
    if let Some(result) = chrome::handle(hwnd, message, wparam, lparam, true, caption) {
        return result;
    }
    // The owner-drawn row menu is measured and drawn by its owner window.
    if message == WM_MEASUREITEM && menu::measure(lparam) || message == WM_DRAWITEM && menu::draw(lparam) {
        return LRESULT(1);
    }
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                WINDOW.with(|cell| {
                    if let Ok(w) = cell.try_borrow() {
                        if let Some(w) = w.as_ref() {
                            w.paint(hdc);
                        }
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                with(|w| {
                    w.size_changed();
                    w.invalidate();
                });
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                info.ptMinTrackSize = POINT { x: (MIN_W * scale) as i32, y: (MIN_H * scale) as i32 };
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_REFRESH => {
                with(|w| w.timer());
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_NOTICE => {
                let _ = KillTimer(hwnd, TIMER_NOTICE);
                with(|w| {
                    w.notice = None;
                    w.invalidate();
                });
                LRESULT(0)
            }
            WM_LOADED => {
                let job = match wparam.0 {
                    0 => Job::Processes,
                    1 => Job::Services,
                    2 => Job::Startup,
                    3 => Job::Connections,
                    4 => Job::Locks,
                    5 => Job::History,
                    _ => Job::Change,
                };
                with(|w| w.received(job));
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                let code = (wparam.0 >> 16) as u32;
                if id == ID_FILTER && code == EN_CHANGE {
                    with(|w| {
                        let length = GetWindowTextLengthW(w.edit) as usize;
                        let mut buffer = vec![0u16; length + 1];
                        GetWindowTextW(w.edit, &mut buffer);
                        w.filter = String::from_utf16_lossy(&buffer[..length]);
                        w.scroll = 0.0;
                        w.rebuild();
                        w.invalidate();
                    });
                }
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as _);
                let colors = with(|w| (w.palette.text.colorref(), w.palette.solid(w.palette.selected).colorref(), w.edit_brush));
                if let Some((text, background, brush)) = colors {
                    SetTextColor(hdc, COLORREF(text));
                    SetBkColor(hdc, COLORREF(background));
                    return LRESULT(brush.0 as isize);
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_MOUSEMOVE => {
                with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    let hover = w.hit(x, y);
                    if hover != w.hover {
                        w.hover = hover;
                        w.invalidate();
                    }
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut track);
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
            WM_MOUSEWHEEL => {
                let notches = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / WHEEL_DELTA as f32;
                with(|w| {
                    if w.confirm.is_none() {
                        w.scroll_to(w.scroll - notches * WHEEL_STEP);
                        let mut at = POINT::default();
                        let _ = GetCursorPos(&mut at);
                        let _ = ScreenToClient(hwnd, &mut at);
                        w.hover = w.hit(at.x as f32 / w.scale, at.y as f32 / w.scale);
                    }
                });
                LRESULT(0)
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let cursor = with(|w| match w.hover {
                    Some(Hit::Field) => IDC_IBEAM,
                    Some(Hit::Row(_)) | None => IDC_ARROW,
                    Some(Hit::Chart) => IDC_CROSS,
                    Some(_) => IDC_HAND,
                })
                .unwrap_or(IDC_ARROW);
                SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
                LRESULT(1)
            }
            WM_LBUTTONDOWN => {
                let chart_x = with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    w.pressed = w.hit(x, y);
                    if w.pressed != Some(Hit::Field) {
                        let _ = SetFocus(hwnd);
                    }
                    if let Some(Hit::Row(i)) = w.pressed {
                        w.focus_list = true;
                        w.select(i);
                    }
                    (w.pressed == Some(Hit::Chart)).then_some(x)
                })
                .flatten();
                if let Some(x) = chart_x {
                    with(|w| w.pick_moment(x));
                    let _ = SetCapture(hwnd);
                }
                with(|w| w.invalidate());
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let click = with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    let pressed = w.pressed.take();
                    let now = w.hit(x, y);
                    match pressed {
                        Some(Hit::Row(_)) | Some(Hit::Chart) => None,
                        Some(hit) if Some(hit) == now => Some(hit),
                        _ => None,
                    }
                })
                .flatten();
                if let Some(hit) = click {
                    activate(hwnd, hit);
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => LRESULT(0),
            WM_RBUTTONUP => {
                let row = with(|w| {
                    let (x, y) = mouse(lparam, w.scale);
                    match w.hit(x, y) {
                        Some(Hit::Row(i)) if w.confirm.is_none() => Some(i),
                        _ => None,
                    }
                })
                .flatten();
                if let Some(i) = row {
                    row_menu(hwnd, i);
                }
                LRESULT(0)
            }
            WM_CONTEXTMENU if lparam.0 == -1 => {
                // From the keyboard: the selected row.
                if let Some(i) = with(|w| w.selected_index()).flatten() {
                    row_menu(hwnd, i);
                }
                LRESULT(0)
            }
            WM_DROPFILES => {
                let paths = dropped(HDROP(wparam.0 as _));
                if !paths.is_empty() {
                    with(|w| {
                        w.switch_tab(Tab::Locks.index());
                        w.check_locks(paths);
                    });
                    let _ = SetForegroundWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let confirming = with(|w| w.confirm.is_some()).unwrap_or(false);
                if confirming {
                    if key == VK_ESCAPE || key == VK_RETURN {
                        with(|w| w.answer_confirm(key == VK_RETURN));
                    }
                    return LRESULT(0);
                }
                match key {
                    VK_ESCAPE => {
                        let cleared = with(|w| w.clear_filter()).unwrap_or(false);
                        if !cleared {
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                    VK_TAB if ctrl => {
                        with(|w| {
                            let current = w.tab.index();
                            w.switch_tab(if shift { current + TABS.len() - 1 } else { current + 1 });
                        });
                    }
                    VK_F if ctrl => {
                        if let Some((edit, has)) = with(|w| (w.edit, w.tab.has_filter())) {
                            if has {
                                let _ = SetFocus(edit);
                                SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
                            }
                        }
                    }
                    VK_F5 => {
                        with(|w| {
                            let tab = w.tab;
                            w.load(tab);
                            if tab == Tab::Locks {
                                let target = w.locks_target.clone();
                                w.check_locks(target);
                            }
                        });
                    }
                    VK_DOWN | VK_UP => {
                        with(|w| {
                            w.focus_list = true;
                            w.move_selection(if key == VK_DOWN { 1 } else { -1 });
                        });
                    }
                    VK_NEXT | VK_PRIOR => {
                        with(|w| {
                            let page = w.page_rows() as isize;
                            w.move_selection(if key == VK_NEXT { page } else { -page });
                        });
                    }
                    VK_HOME | VK_END => {
                        with(|w| {
                            if !w.rows.is_empty() {
                                w.select(if key == VK_HOME { 0 } else { w.rows.len() - 1 });
                            }
                        });
                    }
                    VK_DELETE => {
                        with(|w| {
                            if matches!(w.tab, Tab::Processes | Tab::Locks) {
                                if let Some(i) = w.selected_index() {
                                    let id = w.rows[i].id.clone();
                                    w.end(&id, shift);
                                }
                            }
                        });
                    }
                    VK_RETURN => {
                        if with(|w| w.tab == Tab::Locks && w.locks_target.is_empty()).unwrap_or(false) {
                            activate(hwnd, Hit::Tool(Tool::ChooseFile));
                        }
                    }
                    VK_APPS => {
                        if let Some(i) = with(|w| w.selected_index()).flatten() {
                            row_menu(hwnd, i);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_SYSKEYDOWN if wparam.0 == VK_F10.0 as usize && GetKeyState(VK_SHIFT.0 as i32) < 0 => {
                if let Some(i) = with(|w| w.selected_index()).flatten() {
                    row_menu(hwnd, i);
                }
                LRESULT(0)
            }
            WM_GETDLGCODE => LRESULT(DLGC_WANTALLKEYS as isize),
            WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE => {
                let edit_focused = with(|w| GetFocus() == w.edit).unwrap_or(false);
                if !edit_focused {
                    let _ = SetFocus(hwnd);
                }
                LRESULT(0)
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                with(|w| w.invalidate());
                LRESULT(0)
            }
            WM_DPICHANGED => {
                with(|w| {
                    w.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                    w.create_edit();
                    let suggested = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(hwnd, None, suggested.left, suggested.top, suggested.right - suggested.left, suggested.bottom - suggested.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    w.size_changed();
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(hwnd, TIMER_REFRESH);
                let _ = KillTimer(hwnd, TIMER_NOTICE);
                WINDOW.with(|w| {
                    if let Ok(mut w) = w.try_borrow_mut() {
                        if let Some(w) = w.take() {
                            let _ = DeleteObject(w.edit_font);
                            let _ = DeleteObject(w.edit_brush);
                        }
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
