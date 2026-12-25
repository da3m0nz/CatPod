//! The search window: a search field, file type filters, a virtual result list
//! and a status line. Native controls carry focus, keyboard and accessibility;
//! everything visible is drawn with Direct2D in the YoRHa Software palette.

use super::app;
use super::chrome;
use super::gfx::{self, rect, Canvas, Color, Face, Graphics, Palette};
use super::i18n::{self, t, S};
use super::indexer::{self, Mode};
use super::runner::{self, Image};
use super::shell;
use super::util::{now_filetime, pcwstr, wide};
use crate::core::index::{Index, PathCache, UNKNOWN};
use crate::core::query::{civil_from_filetime, Clock, Filter, Options, Query};
use crate::core::search::{search, SortColumn};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "CatPod.Search";
const WM_SEARCH_DONE: u32 = WM_APP + 20;
const WM_METADATA_DONE: u32 = WM_APP + 21;
const TIMER_STATUS: usize = 10;
const ID_EDIT: usize = 100;
const ID_LIST: usize = 101;

const MENU_OPEN: u32 = 1;
const MENU_FOLDER: u32 = 2;
const MENU_COPY_PATH: u32 = 3;
const MENU_COPY_NAME: u32 = 4;

/// Layout in device-independent pixels on an 8 pt grid.
const PAD: f32 = 24.0;
const TOP: f32 = 20.0;
const TITLE_H: f32 = 32.0;
const FIELD_H: f32 = 40.0;
const FIELD_R: f32 = 12.0;
const CHIP_H: f32 = 32.0;
const HEADER_H: f32 = 32.0;
const ROW_H: f32 = 32.0;
const STATUS_H: f32 = 32.0;
const TOGGLE: f32 = 28.0;
const WINDOW_BUTTONS: [chrome::Button; 4] = [chrome::Button::Close, chrome::Button::Maximize, chrome::Button::Minimize, chrome::Button::Settings];
/// Where the search field starts, under the title.
const FIELD_TOP: f32 = TOP + TITLE_H + 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Toggle(usize),
    Help,
    Chip(usize),
    Header(usize),
    Divider(usize),
    ShowAll,
    Window(chrome::Button),
}

struct Request {
    generation: u64,
    text: String,
    options: Options,
    filter: Filter,
    sort: SortColumn,
    ascending: bool,
}

struct Outcome {
    generation: u64,
    results: Result<Vec<u32>, String>,
    highlights: Vec<(String, bool)>,
}

struct Worker {
    request: Mutex<Option<Request>>,
    signal: Condvar,
    cancel: AtomicBool,
    outcome: Mutex<Option<Outcome>>,
    hwnd: AtomicU64,
    metadata: Mutex<Vec<u32>>,
    metadata_signal: Condvar,
}

fn clock() -> Clock {
    let now = now_filetime();
    let utc = FILETIME { dwLowDateTime: now as u32, dwHighDateTime: (now >> 32) as u32 };
    let mut local = FILETIME::default();
    let offset = unsafe {
        if FileTimeToLocalFileTime(&utc, &mut local).is_ok() {
            super::util::filetime_to_i64(local) - now
        } else {
            0
        }
    };
    Clock { now_utc: now, utc_offset: offset }
}

impl Worker {
    fn start() -> Arc<Worker> {
        let worker = Arc::new(Worker {
            request: Mutex::new(None),
            signal: Condvar::new(),
            cancel: AtomicBool::new(false),
            outcome: Mutex::new(None),
            hwnd: AtomicU64::new(0),
            metadata: Mutex::new(Vec::new()),
            metadata_signal: Condvar::new(),
        });
        let searcher = worker.clone();
        std::thread::Builder::new().name("search".into()).spawn(move || searcher.search_loop()).ok();
        let loader = worker.clone();
        std::thread::Builder::new().name("metadata".into()).spawn(move || loader.metadata_loop()).ok();
        worker
    }

    fn submit(&self, request: Request) {
        self.cancel.store(true, Relaxed);
        *self.request.lock().unwrap() = Some(request);
        self.signal.notify_one();
    }

    fn post(&self, message: u32) {
        let hwnd = self.hwnd.load(Relaxed);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(hwnd as _), message, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn search_loop(&self) {
        loop {
            let request = {
                let mut slot = self.request.lock().unwrap();
                loop {
                    if let Some(request) = slot.take() {
                        break request;
                    }
                    slot = self.signal.wait(slot).unwrap();
                }
            };
            self.cancel.store(false, Relaxed);
            let outcome = match Query::parse(&request.text, request.options, request.filter, clock()) {
                Err(error) => Outcome { generation: request.generation, results: Err(error.0), highlights: Vec::new() },
                Ok(query) => {
                    let index = app::shared().index.index.read().unwrap();
                    match search(&index, &query, request.sort, request.ascending, &indexer::metadata, &self.cancel) {
                        Ok(results) => Outcome { generation: request.generation, results: Ok(results), highlights: query.highlights() },
                        Err(_) => continue,
                    }
                }
            };
            *self.outcome.lock().unwrap() = Some(outcome);
            self.post(WM_SEARCH_DONE);
        }
    }

    /// Sizes and dates are read from disk only for rows on screen.
    fn request_metadata(&self, entries: Vec<u32>) {
        *self.metadata.lock().unwrap() = entries;
        self.metadata_signal.notify_one();
    }

    fn metadata_loop(&self) {
        loop {
            let entries = {
                let mut slot = self.metadata.lock().unwrap();
                while slot.is_empty() {
                    slot = self.metadata_signal.wait(slot).unwrap();
                }
                std::mem::take(&mut *slot)
            };
            let paths: Vec<(u32, String, bool)> = {
                let index = app::shared().index.index.read().unwrap();
                let mut cache = PathCache::default();
                entries
                    .iter()
                    .filter(|&&e| (e as usize) < index.len() && !index.has_metadata(e))
                    .filter_map(|&e| index.full_path(e, &mut cache).map(|p| (e, p, index.is_directory(e))))
                    .collect()
            };
            if paths.is_empty() {
                continue;
            }
            let loaded: Vec<(u32, i64, i64)> = paths
                .iter()
                .map(|(e, path, directory)| {
                    let (size, modified) = indexer::metadata(path, *directory).unwrap_or((UNKNOWN, UNKNOWN));
                    (*e, size, modified)
                })
                .collect();
            {
                let index = app::shared().index.index.read().unwrap();
                for (e, size, modified) in loaded {
                    if (e as usize) < index.len() {
                        index.set_metadata(e, size, modified);
                    }
                }
            }
            self.post(WM_METADATA_DONE);
        }
    }
}

struct Formats {
    #[allow(dead_code)]
    field: Option<IDWriteTextFormat>,
    body: Option<IDWriteTextFormat>,
    body_medium: Option<IDWriteTextFormat>,
    content: Option<IDWriteTextFormat>,
    meta: Option<IDWriteTextFormat>,
    small: Option<IDWriteTextFormat>,
    small_medium: Option<IDWriteTextFormat>,
    title: Option<IDWriteTextFormat>,
    heading: Option<IDWriteTextFormat>,
    toggle: Option<IDWriteTextFormat>,
}

impl Formats {
    fn new(graphics: &Graphics, rtl: bool) -> Formats {
        Formats {
            field: graphics.format(15.0, Face::Regular, rtl),
            body: graphics.format(13.0, Face::Regular, rtl),
            body_medium: graphics.format(13.0, Face::Medium, rtl),
            content: graphics.format(13.0, Face::Regular, false),
            meta: graphics.format(12.5, Face::Regular, false),
            small: graphics.format(12.5, Face::Regular, rtl),
            small_medium: graphics.format(12.5, Face::Medium, rtl),
            title: graphics.format(15.0, Face::Semibold, rtl),
            heading: graphics.format(24.0, Face::Semibold, rtl),
            toggle: graphics.format(12.5, Face::Medium, false),
        }
    }
}

struct Ui {
    hwnd: HWND,
    edit: HWND,
    list: HWND,
    graphics: Graphics,
    formats: Formats,
    palette: Palette,
    scale: f32,
    rtl: bool,
    width: f32,
    height: f32,
    edit_font: HFONT,
    edit_brush: HBRUSH,
    worker: Arc<Worker>,
    generation: u64,
    shown_generation: u64,
    results: Vec<u32>,
    error: Option<String>,
    highlights: Vec<(String, bool)>,
    text: String,
    options: Options,
    filter: Filter,
    sort: SortColumn,
    ascending: bool,
    columns: [f32; 4],
    hover: Option<Hit>,
    pressed: Option<Hit>,
    drag: Option<(usize, f32, f32)>,
    hover_row: Option<usize>,
    help: bool,
    frames: Vec<Image>,
    frame: usize,
    path_cache: PathCache,
    clock: Clock,
}

static LIST_FOCUSED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|ui| ui.try_borrow_mut().ok().and_then(|mut ui| ui.as_mut().map(f)))
}

fn hwnd() -> Option<HWND> {
    UI.with(|ui| ui.try_borrow().ok().and_then(|ui| ui.as_ref().map(|u| u.hwnd)))
}

/// Builds the window ahead of time (hidden) so the hotkey shows it at once.
pub fn prepare() {
    if hwnd().is_none() {
        create();
    }
}

pub fn toggle(force_show: bool) {
    prepare();
    let Some(hwnd) = hwnd() else { return };
    unsafe {
        let visible = IsWindowVisible(hwnd).as_bool();
        if visible && !force_show && GetForegroundWindow() == hwnd {
            hide();
            return;
        }
        if !visible {
            with_ui(|ui| ui.refresh_language());
            run_search(false);
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
        if let Some(edit) = with_ui(|ui| ui.edit) {
            let _ = SetFocus(edit);
            SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
        with_ui(|ui| ui.update_status_timer());
    }
}

pub fn show_help() {
    toggle(true);
    with_ui(|ui| {
        ui.help = true;
        ui.layout();
    });
}

fn hide() {
    let Some(hwnd) = hwnd() else { return };
    with_ui(|ui| ui.save_placement());
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = KillTimer(hwnd, TIMER_STATUS);
    }
}

pub fn destroy() {
    if let Some(hwnd) = hwnd() {
        with_ui(|ui| ui.save_placement());
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    UI.with(|ui| {
        if let Ok(mut ui) = ui.try_borrow_mut() {
            if let Some(ui) = ui.take() {
                unsafe {
                    let _ = DeleteObject(ui.edit_font);
                    let _ = DeleteObject(ui.edit_brush);
                }
            }
        }
    });
}

pub fn settings_changed() {
    with_ui(|ui| {
        ui.refresh_language();
        ui.apply_theme();
        ui.load_frames();
        ui.layout();
    });
}

pub fn index_changed() {
    let visible = hwnd().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() });
    if visible {
        run_search(true);
        with_ui(|ui| {
            ui.update_status_timer();
            ui.invalidate_status();
        });
    }
}

fn run_search(keep_position: bool) {
    with_ui(|ui| {
        ui.generation += 1;
        if !keep_position {
            ui.shown_generation = 0;
        }
        ui.worker.submit(Request {
            generation: ui.generation,
            text: ui.text.clone(),
            options: ui.options,
            filter: ui.filter,
            sort: ui.sort,
            ascending: ui.ascending,
        });
    });
}

fn create() {
    let settings = app::settings();
    let graphics = match Graphics::new() {
        Ok(g) => g,
        Err(error) => {
            super::util::log(&format!("graphics failed: {error}"));
            return;
        }
    };
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = wide(CLASS);
        let icon = LoadIconW(instance, PCWSTR(1 as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: pcwstr(&class),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            pcwstr(&class),
            windows::core::w!("CatPod"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            900,
            600,
            None,
            None,
            instance,
            None,
        )
        .unwrap_or_default();
        if hwnd.0.is_null() {
            return;
        }
        chrome::setup(hwnd);
        let worker = Worker::start();
        worker.hwnd.store(hwnd.0 as u64, Relaxed);
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let rtl = i18n::is_rtl();
        let formats = Formats::new(&graphics, rtl);
        let list = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::w!("SysListView32"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE((LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS | LVS_NOCOLUMNHEADER) as u32),
            0,
            0,
            0,
            0,
            hwnd,
            HMENU(ID_LIST as _),
            instance,
            None,
        )
        .unwrap_or_default();
        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            WPARAM(0),
            LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize),
        );
        for (i, label) in [S::ColumnName, S::ColumnFolder, S::ColumnSize, S::ColumnModified].iter().enumerate() {
            let mut text = wide(t(*label));
            let column = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH,
                cx: 100,
                pszText: windows::core::PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            SendMessageW(list, LVM_INSERTCOLUMNW, WPARAM(i), LPARAM(&column as *const _ as isize));
        }
        let _ = SetWindowSubclass(list, Some(list_proc), 1, 0);

        let columns = [
            settings.columns[0].max(120) as f32,
            0.0,
            settings.columns[2].clamp(64, 400) as f32,
            settings.columns[3].clamp(96, 400) as f32,
        ];
        let ui = Ui {
            hwnd,
            edit: HWND::default(),
            list,
            graphics,
            formats,
            palette: Palette::new(app::dark_ui(settings.theme)),
            scale,
            rtl,
            width: 0.0,
            height: 0.0,
            edit_font: HFONT::default(),
            edit_brush: HBRUSH::default(),
            worker,
            generation: 0,
            shown_generation: 0,
            results: Vec::new(),
            error: None,
            highlights: Vec::new(),
            text: String::new(),
            options: Options {
                match_case: settings.match_case,
                whole_word: settings.whole_word,
                match_path: settings.match_path,
                regex: settings.regex,
            },
            filter: Filter::ALL[settings.filter as usize % 8],
            sort: [SortColumn::Name, SortColumn::Path, SortColumn::Size, SortColumn::Modified][settings.sort_column as usize % 4],
            ascending: settings.sort_ascending,
            columns,
            hover: None,
            pressed: None,
            drag: None,
            hover_row: None,
            help: false,
            frames: Vec::new(),
            frame: 0,
            path_cache: PathCache::default(),
            clock: clock(),
        };
        UI.with(|cell| *cell.borrow_mut() = Some(ui));
        with_ui(|ui| {
            ui.create_edit(String::new());
            ui.apply_theme();
            ui.load_frames();
            ui.place(&settings.window);
            ui.layout();
        });
    }
}

impl Ui {
    fn pxi(&self, value: f32) -> i32 {
        (value * self.scale).round() as i32
    }

    /// Mirrors a rectangle (in DIPs) for right-to-left layouts.
    fn mirror(&self, r: D2D_RECT_F) -> D2D_RECT_F {
        if self.rtl {
            rect(self.width - r.right, r.top, self.width - r.left, r.bottom)
        } else {
            r
        }
    }

    fn logical_x(&self, x: f32) -> f32 {
        if self.rtl {
            self.width - x
        } else {
            x
        }
    }

    fn create_edit(&mut self, text: String) {
        unsafe {
            if !self.edit.0.is_null() {
                let _ = DestroyWindow(self.edit);
            }
            let mut ex = WINDOW_EX_STYLE::default();
            let mut style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
            if self.rtl {
                ex |= WS_EX_RTLREADING | WS_EX_RIGHT;
                style |= WINDOW_STYLE(ES_RIGHT as u32);
            }
            let text = wide(&text);
            let instance = GetModuleHandleW(None).unwrap_or_default();
            self.edit = CreateWindowExW(ex, windows::core::w!("EDIT"), pcwstr(&text), style, 0, 0, 0, 0, self.hwnd, HMENU(ID_EDIT as _), instance, None)
                .unwrap_or_default();
            self.update_edit_font();
            let cue = wide(t(S::SearchPlaceholder));
            SendMessageW(self.edit, EM_SETCUEBANNER, WPARAM(1), LPARAM(cue.as_ptr() as isize));
            SendMessageW(self.edit, EM_SETLIMITTEXT, WPARAM(1024), LPARAM(0));
            let _ = SetWindowSubclass(self.edit, Some(edit_proc), 2, 0);
        }
    }

    fn update_edit_font(&mut self) {
        unsafe {
            let family = if self.graphics.has_brand_fonts() { gfx::FAMILY } else { "Segoe UI" };
            let face = wide(family);
            let mut name = [0u16; 32];
            name[..face.len().min(31)].copy_from_slice(&face[..face.len().min(31)]);
            let font = CreateFontIndirectW(&LOGFONTW {
                lfHeight: -self.pxi(15.0),
                lfWeight: 400,
                lfCharSet: DEFAULT_CHARSET,
                lfQuality: CLEARTYPE_QUALITY,
                lfFaceName: name,
                ..Default::default()
            });
            SendMessageW(self.edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            if !self.edit_font.0.is_null() {
                let _ = DeleteObject(self.edit_font);
            }
            self.edit_font = font;
        }
    }

    fn refresh_language(&mut self) {
        let rtl = i18n::is_rtl();
        if rtl != self.rtl {
            self.rtl = rtl;
            self.formats = Formats::new(&self.graphics, rtl);
            let text = self.text.clone();
            self.create_edit(text);
            unsafe {
                let style = GetWindowLongPtrW(self.list, GWL_EXSTYLE);
                let style = if rtl { style | WS_EX_LEFTSCROLLBAR.0 as isize } else { style & !(WS_EX_LEFTSCROLLBAR.0 as isize) };
                SetWindowLongPtrW(self.list, GWL_EXSTYLE, style);
                let _ = SetWindowPos(self.list, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            }
            self.layout();
        } else {
            let cue = wide(t(S::SearchPlaceholder));
            unsafe {
                SendMessageW(self.edit, EM_SETCUEBANNER, WPARAM(1), LPARAM(cue.as_ptr() as isize));
            }
        }
        unsafe {
            for (i, label) in [S::ColumnName, S::ColumnFolder, S::ColumnSize, S::ColumnModified].iter().enumerate() {
                let mut text = wide(t(*label));
                let column = LVCOLUMNW { mask: LVCF_TEXT, pszText: windows::core::PWSTR(text.as_mut_ptr()), ..Default::default() };
                SendMessageW(self.list, LVM_SETCOLUMNW, WPARAM(i), LPARAM(&column as *const _ as isize));
            }
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn apply_theme(&mut self) {
        let settings = app::settings();
        self.palette = Palette::new(app::dark_ui(settings.theme));
        let p = self.palette;
        unsafe {
            let dark = BOOL::from(p.dark);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let caption = p.background.colorref();
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let text = p.text.colorref();
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_TEXT_COLOR, &text as *const _ as _, 4);
            let border = p.solid(p.border).colorref();
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
            let theme = if p.dark { windows::core::w!("DarkMode_Explorer") } else { windows::core::w!("Explorer") };
            let _ = SetWindowTheme(self.list, theme, PCWSTR::null());
            SendMessageW(self.list, LVM_SETBKCOLOR, WPARAM(0), LPARAM(p.background.colorref() as isize));
            if !self.edit_brush.0.is_null() {
                let _ = DeleteObject(self.edit_brush);
            }
            self.edit_brush = CreateSolidBrush(COLORREF(p.solid(p.selected).colorref()));
            let _ = InvalidateRect(self.hwnd, None, false);
            let _ = InvalidateRect(self.list, None, false);
            let _ = InvalidateRect(self.edit, None, true);
        }
    }

    fn load_frames(&mut self) {
        let key = app::settings().runner;
        let mut frames = runner::load_frames(&key);
        if frames.is_empty() {
            frames = runner::load_frames("cat");
        }
        let custom = !runner::BUILT_IN.iter().any(|(k, _)| *k == key);
        let muted = self.palette.solid(self.palette.muted).0;
        let rgb = [(muted >> 16) as u8, (muted >> 8) as u8, muted as u8];
        self.frames = frames.iter().map(|f| if custom { runner::resize(f, 32) } else { runner::tint(&runner::resize(f, 32), rgb) }).collect();
        self.frame = 0;
    }

    fn place(&mut self, saved: &[i32; 4]) {
        unsafe {
            let (w, h) = (self.pxi(880.0), self.pxi(560.0));
            let mut target = RECT { left: saved[0], top: saved[1], right: saved[0] + saved[2], bottom: saved[1] + saved[3] };
            let valid = saved[2] >= 400 && saved[3] >= 300 && {
                let monitor = MonitorFromRect(&target, MONITOR_DEFAULTTONULL);
                !monitor.is_invalid()
            };
            if !valid {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
                let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(monitor, &mut info);
                let work = info.rcWork;
                let left = work.left + (work.right - work.left - w) / 2;
                let top = work.top + (work.bottom - work.top - h) / 3;
                target = RECT { left, top, right: left + w, bottom: top + h };
            }
            let _ = SetWindowPos(
                self.hwnd,
                None,
                target.left,
                target.top,
                target.right - target.left,
                target.bottom - target.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn save_placement(&self) {
        let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe {
            let _ = GetWindowPlacement(self.hwnd, &mut placement);
        }
        let r = placement.rcNormalPosition;
        let columns = self.columns;
        let options = self.options;
        let filter = Filter::ALL.iter().position(|f| *f == self.filter).unwrap_or(0) as u32;
        let sort = self.sort as u32;
        let ascending = self.ascending;
        app::update_settings(|s| {
            s.window = [r.left, r.top, r.right - r.left, r.bottom - r.top];
            s.columns = [columns[0] as i32, 0, columns[2] as i32, columns[3] as i32];
            s.match_case = options.match_case;
            s.whole_word = options.whole_word;
            s.match_path = options.match_path;
            s.regex = options.regex;
            s.filter = filter;
            s.sort_column = sort;
            s.sort_ascending = ascending;
        });
    }

    // Geometry, in DIPs and logical (left-to-right) coordinates.

    fn field_rect(&self) -> D2D_RECT_F {
        rect(PAD, FIELD_TOP, self.width - PAD, FIELD_TOP + FIELD_H)
    }

    fn window_button_rects(&self) -> Vec<(chrome::Button, D2D_RECT_F)> {
        chrome::button_rects(&WINDOW_BUTTONS, self.width, PAD - 4.0, TOP + TITLE_H / 2.0)
    }

    /// Empty space in the page head drags the window, as a title bar would.
    fn is_caption(&self, x: f32, y: f32) -> bool {
        let lx = self.logical_x(x);
        y < FIELD_TOP - 4.0 && !self.window_button_rects().iter().any(|(_, r)| lx >= r.left - 2.0 && lx < r.right + 2.0 && y >= r.top - 2.0 && y < r.bottom + 2.0)
    }

    fn toggle_rects(&self) -> Vec<(Hit, D2D_RECT_F)> {
        let field = self.field_rect();
        let top = field.top + (FIELD_H - TOGGLE) / 2.0;
        let mut x = field.right - 8.0 - TOGGLE;
        let mut out = vec![(Hit::Help, rect(x, top, x + TOGGLE, top + TOGGLE))];
        x -= 8.0 + 1.0 + 8.0;
        for i in (0..4).rev() {
            x -= TOGGLE;
            out.push((Hit::Toggle(i), rect(x, top, x + TOGGLE, top + TOGGLE)));
            x -= 4.0;
        }
        out
    }

    fn chip_rects(&self) -> Vec<(usize, D2D_RECT_F)> {
        let top = FIELD_TOP + FIELD_H + 12.0;
        let mut x = PAD;
        let format = if self.rtl { &self.formats.small } else { &self.formats.small };
        Filter::ALL
            .iter()
            .enumerate()
            .map(|(i, filter)| {
                let label = t(filter_label(*filter));
                let width = format.as_ref().map_or(60.0, |f| self.graphics.text_width(label, f)) + 32.0;
                let r = rect(x, top, x + width, top + CHIP_H);
                x += width + 8.0;
                (i, r)
            })
            .collect()
    }

    fn header_top(&self) -> f32 {
        FIELD_TOP + FIELD_H + 12.0 + CHIP_H + 12.0
    }

    fn list_top(&self) -> f32 {
        self.header_top() + HEADER_H
    }

    fn list_bottom(&self) -> f32 {
        self.height - STATUS_H
    }

    fn scrollbar(&self) -> f32 {
        unsafe { system_metric(SM_CXVSCROLL, self.scale) }
    }

    /// Column edges (logical): name, folder (takes the rest), size, modified.
    fn column_edges(&self) -> [(f32, f32); 4] {
        let left = 8.0;
        let right = self.width - 8.0 - self.scrollbar();
        let [name, _, size, modified] = self.columns;
        let available = right - left;
        let fixed_right = size + modified;
        let name = name.min((available - fixed_right - 120.0).max(120.0));
        let folder = (available - name - fixed_right).max(80.0);
        let mut x = left;
        let mut edges = [(0.0, 0.0); 4];
        for (i, w) in [name, folder, size, modified].iter().enumerate() {
            edges[i] = (x, x + w);
            x += w;
        }
        edges
    }

    fn show_list(&self) -> bool {
        !self.help && self.error.is_none() && !self.results.is_empty()
    }

    fn layout(&mut self) {
        unsafe {
            let mut client = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut client);
            self.width = client.right as f32 / self.scale;
            self.height = client.bottom as f32 / self.scale;
            let field = self.mirror(self.field_rect());
            let toggles = self.toggle_rects();
            let first_toggle = toggles.iter().map(|(_, r)| r.left).fold(f32::MAX, f32::min);
            let logical = rect(PAD + 40.0, FIELD_TOP, first_toggle - 8.0, FIELD_TOP + FIELD_H);
            let edit = self.mirror(logical);
            let edit_h = 24.0;
            let _ = SetWindowPos(
                self.edit,
                None,
                self.pxi(edit.left),
                self.pxi(field.top + (FIELD_H - edit_h) / 2.0),
                self.pxi(edit.right - edit.left),
                self.pxi(edit_h),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let top = self.list_top();
            let bottom = self.list_bottom();
            let _ = SetWindowPos(
                self.list,
                None,
                0,
                self.pxi(top),
                client.right,
                (self.pxi(bottom) - self.pxi(top)).max(0),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.list, if self.show_list() { SW_SHOWNA } else { SW_HIDE });
            // Row height comes from the small image list.
            let rows = ImageList_Create(1, self.pxi(ROW_H), ILC_COLOR32, 1, 0);
            let old = SendMessageW(self.list, LVM_SETIMAGELIST, WPARAM(LVSIL_SMALL as usize), LPARAM(rows.0));
            if old.0 != 0 {
                let _ = ImageList_Destroy(HIMAGELIST(old.0));
            }
            // Native columns mirror the drawn ones, for screen readers.
            let edges = self.column_edges();
            for (i, (l, r)) in edges.iter().enumerate() {
                let width = if i == 0 { self.pxi(r - l + 8.0) } else { self.pxi(r - l) };
                SendMessageW(self.list, LVM_SETCOLUMNWIDTH, WPARAM(i), LPARAM(width as isize));
            }
            let _ = InvalidateRect(self.hwnd, None, false);
            let _ = InvalidateRect(self.list, None, false);
        }
    }

    fn invalidate_status(&self) {
        let r = RECT {
            left: 0,
            top: self.pxi(self.list_bottom()),
            right: self.pxi(self.width),
            bottom: self.pxi(self.height),
        };
        unsafe {
            let _ = InvalidateRect(self.hwnd, Some(&r), false);
            // The file count in the page head changes as the index grows.
            let head = RECT { left: 0, top: 0, right: self.pxi(self.width), bottom: self.pxi(TOP + TITLE_H) };
            let _ = InvalidateRect(self.hwnd, Some(&head), false);
            if !self.show_list() {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    fn update_status_timer(&self) {
        let indexing = app::shared().index.indexing.load(Relaxed);
        unsafe {
            if indexing && IsWindowVisible(self.hwnd).as_bool() {
                SetTimer(self.hwnd, TIMER_STATUS, 120, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_STATUS);
            }
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        let lx = self.logical_x(x);
        let inside = |r: &D2D_RECT_F| lx >= r.left && lx < r.right && y >= r.top && y < r.bottom;
        for (button, r) in self.window_button_rects() {
            if inside(&r) {
                return Some(Hit::Window(button));
            }
        }
        for (hit, r) in self.toggle_rects() {
            if inside(&r) {
                return Some(hit);
            }
        }
        for (i, r) in self.chip_rects() {
            if inside(&r) {
                return Some(Hit::Chip(i));
            }
        }
        let header = self.header_top();
        if y >= header && y < header + HEADER_H && self.show_list() {
            let edges = self.column_edges();
            for i in 0..3 {
                if (lx - edges[i].1).abs() <= 4.0 {
                    return Some(Hit::Divider(i));
                }
            }
            for (i, (l, r)) in edges.iter().enumerate() {
                if lx >= *l && lx < *r {
                    return Some(Hit::Header(i));
                }
            }
        }
        if let Some(r) = self.show_all_rect() {
            if inside(&r) {
                return Some(Hit::ShowAll);
            }
        }
        None
    }

    fn show_all_rect(&self) -> Option<D2D_RECT_F> {
        if self.help || self.error.is_some() || !self.results.is_empty() || self.filter == Filter::All || self.text.is_empty() {
            return None;
        }
        let center = self.width / 2.0;
        let top = self.list_top() + (self.list_bottom() - self.list_top()) / 2.0 + 28.0;
        let width = self.formats.body_medium.as_ref().map_or(160.0, |f| self.graphics.text_width(t(S::ShowAllTypes), f)) + 32.0;
        Some(rect(center - width / 2.0, top, center + width / 2.0, top + 36.0))
    }

    fn click(&mut self, hit: Hit) {
        match hit {
            Hit::Toggle(i) => {
                match i {
                    0 => self.options.match_case = !self.options.match_case,
                    1 => self.options.whole_word = !self.options.whole_word,
                    2 => self.options.match_path = !self.options.match_path,
                    _ => self.options.regex = !self.options.regex,
                }
                self.after_change();
            }
            Hit::Help => {
                self.help = !self.help;
                self.layout();
            }
            Hit::Chip(i) => {
                self.filter = Filter::ALL[i];
                self.after_change();
            }
            Hit::ShowAll => {
                self.filter = Filter::All;
                self.after_change();
            }
            Hit::Header(i) => {
                let column = [SortColumn::Name, SortColumn::Path, SortColumn::Size, SortColumn::Modified][i];
                if self.sort == column {
                    self.ascending = !self.ascending;
                } else {
                    self.sort = column;
                    self.ascending = matches!(column, SortColumn::Name | SortColumn::Path);
                }
                self.after_change();
            }
            Hit::Divider(_) | Hit::Window(_) => {}
        }
    }

    fn after_change(&mut self) {
        self.help = false;
        self.layout();
        self.save_placement();
        let hwnd = self.hwnd;
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP + 30, WPARAM(0), LPARAM(0));
        }
    }

    fn search_done(&mut self) {
        let Some(outcome) = self.worker.outcome.lock().unwrap().take() else { return };
        if outcome.generation != self.generation {
            return;
        }
        let keep = self.shown_generation != 0;
        self.shown_generation = outcome.generation;
        self.clock = clock();
        self.path_cache = PathCache::default();
        unsafe {
            // Keep the focused file focused when results refresh in place.
            let focused_key = if keep {
                let focused = SendMessageW(self.list, LVM_GETNEXTITEM, WPARAM(usize::MAX), LPARAM(LVNI_FOCUSED as isize)).0;
                (focused >= 0)
                    .then(|| self.results.get(focused as usize).copied())
                    .flatten()
                    .map(|e| app::shared().index.index.read().unwrap().key(e))
            } else {
                None
            };
            match outcome.results {
                Ok(results) => {
                    self.results = results;
                    self.error = None;
                }
                Err(error) => {
                    self.results.clear();
                    self.error = Some(error);
                }
            }
            self.highlights = outcome.highlights;
            let flags = if keep { LVSICF_NOSCROLL | LVSICF_NOINVALIDATEALL } else { 0 };
            SendMessageW(self.list, LVM_SETITEMCOUNT, WPARAM(self.results.len()), LPARAM(flags as isize));
            if !keep {
                let clear = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
                SendMessageW(self.list, LVM_SETITEMSTATE, WPARAM(usize::MAX), LPARAM(&clear as *const _ as isize));
                SendMessageW(self.list, LVM_ENSUREVISIBLE, WPARAM(0), LPARAM(0));
            } else if let Some(key) = focused_key {
                let index = app::shared().index.index.read().unwrap();
                if let Some(position) = self.results.iter().position(|&e| (e as usize) < index.len() && index.key(e) == key) {
                    drop(index);
                    let state = LVITEMW { stateMask: LVIS_FOCUSED, state: LVIS_FOCUSED, ..Default::default() };
                    SendMessageW(self.list, LVM_SETITEMSTATE, WPARAM(position), LPARAM(&state as *const _ as isize));
                }
            }
            let _ = ShowWindow(self.list, if self.show_list() { SW_SHOWNA } else { SW_HIDE });
            let _ = InvalidateRect(self.list, None, false);
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn selected(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let mut item = -1isize;
        unsafe {
            loop {
                item = SendMessageW(self.list, LVM_GETNEXTITEM, WPARAM(item as usize), LPARAM(LVNI_SELECTED as isize)).0;
                if item < 0 || out.len() >= 10_000 {
                    break;
                }
                if let Some(&e) = self.results.get(item as usize) {
                    out.push(e);
                }
            }
        }
        out
    }

    /// The selected files, or the top result when nothing is selected.
    fn targets(&self, fallback_top: bool) -> Vec<String> {
        let mut entries = self.selected();
        if entries.is_empty() && fallback_top {
            entries.extend(self.results.first().copied());
        }
        let index = app::shared().index.index.read().unwrap();
        let mut cache = PathCache::default();
        entries
            .iter()
            .filter(|&&e| (e as usize) < index.len())
            .filter_map(|&e| index.full_path(e, &mut cache))
            .collect()
    }

    // Drawing.

    fn paint(&mut self, hdc: HDC) {
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let Some(canvas) = self.graphics.begin(hdc, &client) else { return };
        let target = canvas.target;
        unsafe {
            target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: self.scale, M12: 0.0, M21: 0.0, M22: self.scale, M31: 0.0, M32: 0.0 });
        }
        let p = self.palette;
        canvas.clear(p.background);
        self.draw_title(&canvas);
        self.draw_field(&canvas);
        self.draw_chips(&canvas);
        if self.show_list() {
            self.draw_header(&canvas);
        } else if self.help {
            self.draw_help(&canvas);
        } else {
            self.draw_empty(&canvas);
        }
        self.draw_status(&canvas);
        canvas.end();
    }

    fn text(&self, canvas: &Canvas, text: &str, format: &Option<IDWriteTextFormat>, r: D2D_RECT_F, color: Color, align: Align) {
        let Some(format) = format else { return };
        let r = self.mirror(r);
        let Some(layout) = self.graphics.layout(text, format, r.right - r.left, r.bottom - r.top) else { return };
        self.align(&layout, text, align);
        canvas.layout(&layout, gfx::point(r.left, r.top), color);
    }

    /// Sets reading direction from the text and alignment from the layout side.
    fn align(&self, layout: &IDWriteTextLayout, text: &str, align: Align) {
        let rtl_text = gfx::first_strong_is_rtl(text) || (self.rtl && !text.chars().any(|c| c.is_alphabetic()));
        if rtl_text {
            gfx::rtl_reading(layout);
        }
        let physical_right = match align {
            Align::Start => self.rtl,
            Align::End => !self.rtl,
            Align::Center => {
                unsafe {
                    let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                }
                return;
            }
        };
        let alignment = match (physical_right, rtl_text) {
            (false, false) | (true, true) => DWRITE_TEXT_ALIGNMENT_LEADING,
            _ => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        unsafe {
            let _ = layout.SetTextAlignment(alignment);
        }
    }

    /// Page head, as in Yorify: a large title, then a quiet count beside it.
    fn draw_title(&self, canvas: &Canvas) {
        let p = self.palette;
        let row = rect(PAD, TOP, self.width - PAD, TOP + TITLE_H);
        let title = t(S::SearchTitle);
        self.text(canvas, title, &self.formats.heading, row, p.text, Align::Start);
        let shared = &app::shared().index;
        let sub = if self.error.is_none() && self.shown_generation != 0 && !self.text.is_empty() {
            i18n::results(self.results.len())
        } else {
            format!("{} {}", i18n::number(shared.progress.load(Relaxed) as u64), t(S::FilesIndexed))
        };
        let width = self.formats.heading.as_ref().map_or(80.0, |f| self.graphics.text_width(title, f));
        // Sit on the title's baseline: the heading is 24 px, the count 13 px.
        let buttons = self.window_button_rects();
        let buttons_left = buttons.iter().map(|(_, r)| r.left).fold(self.width, f32::min);
        let sub_row = rect(PAD + width + 12.0, TOP + 9.0, buttons_left - 12.0, TOP + TITLE_H);
        self.text(canvas, &sub, &self.formats.body, sub_row, p.muted, Align::Start);
        let maximized = chrome::is_maximized(self.hwnd);
        for (button, r) in buttons {
            let hovered = self.hover == Some(Hit::Window(button));
            let pressed = hovered && self.pressed == Some(Hit::Window(button));
            chrome::draw_button(canvas, &p, button, self.mirror(r), hovered, pressed, maximized);
        }
    }

    fn draw_field(&self, canvas: &Canvas) {
        let p = self.palette;
        let field = self.field_rect();
        canvas.fill(self.mirror(field), FIELD_R, p.solid(p.selected));
        let focused = unsafe { GetFocus() } == self.edit;
        if focused {
            canvas.stroke(self.mirror(field), FIELD_R, p.accent, 1.5);
        }
        // Magnifier (line icon, 16 px).
        let icon = self.mirror(rect(field.left + 14.0, field.top + 12.0, field.left + 30.0, field.top + 28.0));
        let center = gfx::point(icon.left + 7.0, icon.top + 7.0);
        canvas.circle(center, 5.0, p.muted, 1.5);
        canvas.line(gfx::point(center.x + 3.8, center.y + 3.8), gfx::point(icon.left + 15.0, icon.top + 15.0), p.muted, 1.5);

        let labels = ["Aa", "ab", "", ".*"];
        let states = [self.options.match_case, self.options.whole_word, self.options.match_path, self.options.regex];
        let toggles = self.toggle_rects();
        for (hit, r) in &toggles {
            let hovered = self.hover == Some(*hit);
            match hit {
                Hit::Toggle(i) => {
                    let on = states[*i];
                    let m = self.mirror(*r);
                    if on {
                        canvas.fill(m, TOGGLE / 2.0, p.accent);
                    } else if hovered {
                        canvas.fill(m, TOGGLE / 2.0, p.hover);
                    }
                    let color = if on { p.on_accent } else if hovered { p.text } else { p.muted };
                    if *i == 2 {
                        // Folder outline for "search in folder names".
                        let (x, y) = (m.left + 7.0, m.top + 9.0);
                        canvas.line(gfx::point(x, y + 10.0), gfx::point(x, y), color, 1.4);
                        canvas.line(gfx::point(x, y), gfx::point(x + 5.0, y), color, 1.4);
                        canvas.line(gfx::point(x + 5.0, y), gfx::point(x + 6.5, y + 2.0), color, 1.4);
                        canvas.line(gfx::point(x + 6.5, y + 2.0), gfx::point(x + 14.0, y + 2.0), color, 1.4);
                        canvas.line(gfx::point(x + 14.0, y + 2.0), gfx::point(x + 14.0, y + 10.0), color, 1.4);
                        canvas.line(gfx::point(x + 14.0, y + 10.0), gfx::point(x, y + 10.0), color, 1.4);
                    } else if let Some(format) = &self.formats.toggle {
                        canvas.text(labels[*i], format, m, color, DWRITE_TEXT_ALIGNMENT_CENTER);
                    }
                }
                Hit::Help => {
                    let m = self.mirror(*r);
                    if self.help {
                        canvas.fill(m, TOGGLE / 2.0, p.accent);
                    } else if hovered {
                        canvas.fill(m, TOGGLE / 2.0, p.hover);
                    }
                    let color = if self.help { p.on_accent } else if hovered { p.text } else { p.muted };
                    canvas.circle(gfx::point((m.left + m.right) / 2.0, (m.top + m.bottom) / 2.0), 7.5, color, 1.4);
                    if let Some(format) = &self.formats.toggle {
                        canvas.text("?", format, m, color, DWRITE_TEXT_ALIGNMENT_CENTER);
                    }
                }
                _ => {}
            }
        }
        // Hairline between the option toggles and help.
        if let Some((_, help)) = toggles.first() {
            let x = help.left - 8.5;
            let line = self.mirror(rect(x, help.top + 6.0, x + 1.0, help.bottom - 6.0));
            canvas.fill(line, 0.0, p.border);
        }
    }

    fn draw_chips(&self, canvas: &Canvas) {
        let p = self.palette;
        for (i, r) in self.chip_rects() {
            let filter = Filter::ALL[i];
            let selected = filter == self.filter;
            let hovered = self.hover == Some(Hit::Chip(i));
            let m = self.mirror(r);
            let radius = CHIP_H / 2.0;
            if selected {
                canvas.fill(m, radius, p.accent);
            } else {
                canvas.fill(m, radius, if hovered { p.hover } else { p.selected });
                if hovered {
                    canvas.stroke(m, radius, p.border, 1.0);
                }
            }
            let (format, color) = if selected { (&self.formats.small_medium, p.on_accent) } else { (&self.formats.small_medium, p.text) };
            if let Some(format) = format {
                canvas.text(t(filter_label(filter)), format, m, color, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }
    }

    fn draw_header(&self, canvas: &Canvas) {
        let p = self.palette;
        let top = self.header_top();
        let edges = self.column_edges();
        let sort_index = self.sort as usize;
        for (i, (l, r)) in edges.iter().enumerate() {
            let label = t([S::ColumnName, S::ColumnFolder, S::ColumnSize, S::ColumnModified][i]);
            let numeric = i >= 2;
            let inset = if i == 0 { 32.0 } else { 8.0 };
            let cell = rect(l + inset, top, r - 8.0, top + HEADER_H);
            let hovered = self.hover == Some(Hit::Header(i));
            let color = if sort_index == i || hovered { p.text } else { p.muted };
            let align = if numeric { Align::End } else { Align::Start };
            self.text(canvas, label, &self.formats.small_medium, cell, color, align);
            if sort_index == i {
                // Chevron next to the label of the sorted column.
                let width = self.formats.small_medium.as_ref().map_or(30.0, |f| self.graphics.text_width(label, f));
                let x = if numeric { cell.right - width - 14.0 } else { cell.left + width + 6.0 };
                let cx = x + 4.0;
                let cy = top + HEADER_H / 2.0;
                let dy = if self.ascending { -2.0 } else { 2.0 };
                let left = self.mirror(rect(cx - 4.0, cy - dy, cx - 4.0, cy - dy));
                let mid = self.mirror(rect(cx, cy + dy, cx, cy + dy));
                let right = self.mirror(rect(cx + 4.0, cy - dy, cx + 4.0, cy - dy));
                canvas.line(gfx::point(left.left, left.top), gfx::point(mid.left, mid.top), color, 1.4);
                canvas.line(gfx::point(mid.left, mid.top), gfx::point(right.left, right.top), color, 1.4);
            }
        }
        let line = rect(0.0, top + HEADER_H - 1.0, self.width, top + HEADER_H);
        canvas.fill(line, 0.0, p.border);
    }

    fn draw_empty(&self, canvas: &Canvas) {
        let p = self.palette;
        let top = self.list_top();
        let middle = top + (self.list_bottom() - top) / 2.0;
        let line = rect(0.0, top - 1.0, self.width, top);
        canvas.fill(line, 0.0, p.border);
        let indexing = app::shared().index.indexing.load(Relaxed);
        let empty_index = app::shared().index.progress.load(Relaxed) == 0;
        if let Some(error) = &self.error {
            self.text(canvas, t(S::InvalidQuery), &self.formats.title, rect(PAD, middle - 32.0, self.width - PAD, middle - 8.0), p.text, Align::Center);
            self.text(canvas, error, &self.formats.content, rect(PAD, middle, self.width - PAD, middle + 24.0), p.error, Align::Center);
            return;
        }
        if indexing && empty_index {
            if let Some(frame) = self.frames.get(self.frame % self.frames.len().max(1)) {
                let x = self.width / 2.0 - 16.0;
                canvas.bitmap(frame, rect(x, middle - 64.0, x + 32.0, middle - 32.0), 1.0);
            }
            self.text(canvas, t(S::Indexing), &self.formats.title, rect(PAD, middle - 20.0, self.width - PAD, middle + 4.0), p.text, Align::Center);
            return;
        }
        if self.shown_generation == 0 {
            return;
        }
        self.text(canvas, t(S::NoResultsTitle), &self.formats.title, rect(PAD, middle - 32.0, self.width - PAD, middle - 8.0), p.text, Align::Center);
        self.text(canvas, t(S::NoResultsHint), &self.formats.body, rect(PAD, middle - 4.0, self.width - PAD, middle + 20.0), p.muted, Align::Center);
        if let Some(button) = self.show_all_rect() {
            let hovered = self.hover == Some(Hit::ShowAll);
            let radius = (button.bottom - button.top) / 2.0;
            canvas.fill(button, radius, if hovered { p.hover } else { p.selected });
            if hovered {
                canvas.stroke(button, radius, p.border, 1.0);
            }
            if let Some(format) = &self.formats.body_medium {
                canvas.text(t(S::ShowAllTypes), format, button, p.text, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }
    }

    fn draw_help(&self, canvas: &Canvas) {
        let p = self.palette;
        let top = self.list_top();
        let line = rect(0.0, top - 1.0, self.width, top);
        canvas.fill(line, 0.0, p.border);
        let mut y = top + 8.0;
        let code_width = 168.0;
        for raw in t(S::HelpText).lines() {
            if y > self.list_bottom() - 22.0 {
                break;
            }
            if raw.trim().is_empty() {
                y += 6.0;
                continue;
            }
            let split = raw.find("  ").filter(|_| !raw.contains(" · "));
            match split {
                Some(i) => {
                    let (code, description) = (raw[..i].trim(), raw[i..].trim());
                    self.text(canvas, code, &self.formats.content, rect(PAD + 8.0, y, PAD + 8.0 + code_width, y + 24.0), p.text, Align::Start);
                    self.text(canvas, description, &self.formats.body, rect(PAD + 8.0 + code_width, y, self.width - PAD, y + 24.0), p.muted, Align::Start);
                }
                None => {
                    self.text(canvas, raw.trim(), &self.formats.body, rect(PAD + 8.0, y, self.width - PAD, y + 22.0), p.muted, Align::Start);
                }
            }
            y += 22.0;
        }
    }

    fn draw_status(&self, canvas: &Canvas) {
        let p = self.palette;
        let top = self.list_bottom();
        canvas.fill(rect(0.0, top, self.width, top + 1.0), 0.0, p.border);
        let row = rect(PAD, top, self.width - PAD, top + STATUS_H);
        let shared = &app::shared().index;
        let files = shared.progress.load(Relaxed) as u64;
        let indexing = shared.indexing.load(Relaxed);
        let mode = *shared.mode.lock().unwrap();
        let text = if indexing {
            format!("{} · {} {}", t(S::Indexing), i18n::number(files), t(S::FilesIndexed))
        } else {
            let mode = match mode {
                Mode::Ntfs | Mode::Mixed => format!(" · {}", t(S::ModeNtfs)),
                Mode::Scan => format!(" · {}", t(S::ModeScan)),
                Mode::Starting => String::new(),
            };
            format!("{} {}{mode}", i18n::number(files), t(S::FilesIndexed))
        };
        let width = self.formats.small.as_ref().map_or(200.0, |f| self.graphics.text_width(&text, f));
        self.text(canvas, &text, &self.formats.small, row, p.muted, Align::End);
        if indexing && !self.frames.is_empty() {
            let frame = &self.frames[self.frame % self.frames.len()];
            let x = row.right - width - 8.0 - 20.0;
            let icon = self.mirror(rect(x, top + 6.0, x + 20.0, top + 26.0));
            canvas.bitmap(frame, icon, 1.0);
        }
    }

    /// Draws one result row inside the list (list coordinates, in pixels).
    fn draw_row(&mut self, hdc: HDC, item: usize, bounds: RECT, selected: bool, focused: bool) {
        let Some(&entry) = self.results.get(item) else { return };
        let index_lock = app::shared().index.index.read().unwrap();
        let index: &Index = &index_lock;
        if entry as usize >= index.len() {
            return;
        }
        let name = index.name(entry).to_owned();
        let directory = index.is_directory(entry);
        let folder = index.directory_path(entry, &mut self.path_cache).unwrap_or_default();
        let (size, modified) = (index.size(entry), index.modified(entry));
        let folded = index.folded_name(entry).to_vec();
        drop(index_lock);

        let p = self.palette;
        let width = (bounds.right - bounds.left) as f32 / self.scale;
        let height = (bounds.bottom - bounds.top) as f32 / self.scale;
        let Some(canvas) = self.graphics.begin(hdc, &bounds) else { return };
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
        canvas.clear(p.background);
        let row_w = self.width - self.scrollbar();
        let mirror = |r: D2D_RECT_F| if self.rtl { rect(row_w - r.right, r.top, row_w - r.left, r.bottom) } else { r };
        let _ = width;
        let fill = rect(8.0, 1.0, row_w - 8.0, height - 1.0);
        if selected {
            canvas.fill(fill, 8.0, p.selected);
        } else if self.hover_row == Some(item) {
            canvas.fill(fill, 8.0, p.hover);
        }
        if focused && unsafe { GetFocus() } == self.list {
            canvas.stroke(fill, 8.0, p.accent, 1.5);
        }
        let edges = self.column_edges();
        // Name, with the matched part highlighted.
        let name_rect = mirror(rect(edges[0].0 + 32.0, 0.0, edges[0].1 - 8.0, height));
        if let (Some(format), Some(medium)) = (&self.formats.content, &self.formats.body_medium) {
            let _ = medium;
            if let Some(layout) = self.graphics.layout(&name, format, name_rect.right - name_rect.left, height) {
                gfx::literal(&self.graphics, &layout, name.encode_utf16().count() as u32, false);
                self.align(&layout, &name, Align::Start);
                let ranges = highlight_ranges(&name, &folded, &self.highlights);
                for &(start, length) in &ranges {
                    for b in gfx::hit_box(&layout, start, length) {
                        let r = rect(name_rect.left + b.left - 1.0, (height - 20.0) / 2.0, name_rect.left + b.right + 1.0, (height + 20.0) / 2.0);
                        canvas.fill(r, 3.0, p.highlight);
                    }
                    gfx::set_range_weight(&layout, start, length, DWRITE_FONT_WEIGHT_SEMI_BOLD);
                }
                canvas.layout(&layout, gfx::point(name_rect.left, 0.0), p.text);
            }
        }
        let folder_rect = rect(edges[1].0 + 8.0, 0.0, edges[1].1 - 8.0, height);
        self.row_text(&canvas, &folder, &self.formats.content, mirror(folder_rect), p.muted, Align::Start, false);
        if !directory && size != UNKNOWN && size >= 0 {
            let size_rect = rect(edges[2].0 + 8.0, 0.0, edges[2].1 - 8.0, height);
            self.row_text(&canvas, &i18n::bytes(size as u64), &self.formats.meta, mirror(size_rect), p.muted, Align::End, true);
        }
        if modified != UNKNOWN && modified > 0 {
            let date_rect = rect(edges[3].0 + 8.0, 0.0, edges[3].1 - 8.0, height);
            let text = format_date(modified, self.clock);
            self.row_text(&canvas, &text, &self.formats.meta, mirror(date_rect), p.muted, Align::End, true);
        }
        canvas.end();
        // File type icon (system image list, drawn by GDI on top).
        if let Some((list, icon)) = shell::icon_index(&name, directory) {
            let icon_size = unsafe {
                let (mut cx, mut cy) = (16, 16);
                let _ = ImageList_GetIconSize(list, Some(&mut cx), Some(&mut cy));
                cx
            };
            let slot = mirror(rect(edges[0].0 + 8.0, 0.0, edges[0].0 + 24.0, height));
            let x = bounds.left + self.pxi((slot.left + slot.right) / 2.0) - icon_size / 2;
            let y = bounds.top + (bounds.bottom - bounds.top - icon_size) / 2;
            unsafe {
                let _ = ImageList_Draw(list, icon, hdc, x, y, ILD_TRANSPARENT);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row_text(&self, canvas: &Canvas, text: &str, format: &Option<IDWriteTextFormat>, r: D2D_RECT_F, color: Color, align: Align, numbers: bool) {
        let Some(format) = format else { return };
        let Some(layout) = self.graphics.layout(text, format, (r.right - r.left).max(1.0), r.bottom - r.top) else { return };
        gfx::literal(&self.graphics, &layout, text.encode_utf16().count() as u32, numbers);
        self.align(&layout, text, align);
        canvas.layout(&layout, gfx::point(r.left, r.top), color);
    }

    fn row_hit(&self, x: i32, y: i32) -> Option<usize> {
        let mut info = LVHITTESTINFO { pt: POINT { x, y }, ..Default::default() };
        let item = unsafe { SendMessageW(self.list, LVM_HITTEST, WPARAM(0), LPARAM(&mut info as *mut _ as isize)).0 };
        (item >= 0).then_some(item as usize)
    }

    fn set_hover_row(&mut self, row: Option<usize>) {
        if row == self.hover_row {
            return;
        }
        for item in [self.hover_row, row].into_iter().flatten() {
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
            unsafe {
                SendMessageW(self.list, LVM_GETITEMRECT, WPARAM(item), LPARAM(&mut r as *mut _ as isize));
                let _ = InvalidateRect(self.list, Some(&r), false);
            }
        }
        self.hover_row = row;
    }
}

#[derive(Clone, Copy)]
enum Align {
    Start,
    End,
    Center,
}

fn filter_label(filter: Filter) -> S {
    match filter {
        Filter::All => S::FilterAll,
        Filter::Audio => S::FilterAudio,
        Filter::Compressed => S::FilterCompressed,
        Filter::Document => S::FilterDocument,
        Filter::Executable => S::FilterExecutable,
        Filter::Folder => S::FilterFolder,
        Filter::Picture => S::FilterPicture,
        Filter::Video => S::FilterVideo,
    }
}

unsafe fn system_metric(metric: SYSTEM_METRICS_INDEX, scale: f32) -> f32 {
    let dpi = (scale * 96.0).round() as u32;
    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(metric, dpi) as f32 / scale
}

/// UTF-16 ranges of `name` that match any highlight needle.
fn highlight_ranges(name: &str, folded: &[u8], needles: &[(String, bool)]) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    for (needle, case) in needles {
        if needle.is_empty() {
            continue;
        }
        let haystack = if *case { name.as_bytes() } else { folded };
        let mut from = 0;
        while let Some(found) = memchr::memmem::find(&haystack[from..], needle.as_bytes()) {
            let start = from + found;
            let end = start + needle.len();
            if name.is_char_boundary(start) && name.is_char_boundary(end) {
                let utf16_start = name[..start].encode_utf16().count() as u32;
                let utf16_length = name[start..end].encode_utf16().count() as u32;
                ranges.push((utf16_start, utf16_length));
            }
            from = end;
            if ranges.len() > 16 {
                break;
            }
        }
    }
    ranges
}

/// Gregorian dates in English, Solar Hijri dates in Persian.
fn format_date(modified: i64, clock: Clock) -> String {
    let local = modified + clock.utc_offset;
    let now = clock.now_utc + clock.utc_offset;
    let (year, month, day, hour, minute) = civil_from_filetime(local);
    let day_number = local.div_euclid(864_000_000_000);
    let today = now.div_euclid(864_000_000_000);
    // Left-to-right marks keep "20:42" and "1405/09/23" in order inside Persian text.
    let time = format!("\u{200E}{hour:02}:{minute:02}\u{200E}");
    let text = if day_number == today {
        format!("{} {time}", t(S::Today))
    } else if day_number == today - 1 {
        format!("{} {time}", t(S::Yesterday))
    } else if i18n::is_rtl() {
        let (jy, jm, jd) = jalali(year, month, day);
        format!("\u{200E}{jy}/{jm:02}/{jd:02}\u{200E} {time}")
    } else {
        format!("{year}-{month:02}-{day:02} {time}")
    };
    i18n::localize_digits(&text)
}

fn jalali(gy: i64, gm: i64, gd: i64) -> (i64, i64, i64) {
    const DAYS_BEFORE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let gy2 = if gm > 2 { gy + 1 } else { gy };
    let mut days = 355_666 + 365 * gy + (gy2 + 3) / 4 - (gy2 + 99) / 100 + (gy2 + 399) / 400 + gd + DAYS_BEFORE[(gm - 1) as usize];
    let mut jy = -1595 + 33 * (days / 12_053);
    days %= 12_053;
    jy += 4 * (days / 1461);
    days %= 1461;
    if days > 365 {
        jy += (days - 1) / 365;
        days = (days - 1) % 365;
    }
    let (jm, jd) = if days < 186 { (1 + days / 31, 1 + days % 31) } else { (7 + (days - 186) / 30, 1 + (days - 186) % 30) };
    (jy, jm, jd)
}

fn open_targets(folder: bool) {
    let Some((hwnd, paths)) = with_ui(|ui| (ui.hwnd, ui.targets(true))) else { return };
    if paths.is_empty() {
        return;
    }
    if folder {
        shell::show_in_folder(&paths);
    } else {
        for path in paths.iter().take(16) {
            shell::open(hwnd, path);
        }
    }
}

fn copy_paths() {
    if let Some((hwnd, paths)) = with_ui(|ui| (ui.hwnd, ui.targets(false))) {
        if !paths.is_empty() {
            shell::copy_text(hwnd, &paths.join("\r\n"));
        }
    }
}

fn copy_names() {
    if let Some((hwnd, paths)) = with_ui(|ui| (ui.hwnd, ui.targets(false))) {
        let names: Vec<&str> = paths.iter().map(|p| p.rsplit('\\').next().unwrap_or(p)).collect();
        if !names.is_empty() {
            shell::copy_text(hwnd, &names.join("\r\n"));
        }
    }
}

fn context_menu(point: Option<POINT>) {
    let Some((hwnd, paths, rtl, list)) = with_ui(|ui| (ui.hwnd, ui.targets(false), ui.rtl, ui.list)) else { return };
    if paths.is_empty() {
        return;
    }
    let point = point.unwrap_or_else(|| unsafe {
        let focused = SendMessageW(list, LVM_GETNEXTITEM, WPARAM(usize::MAX), LPARAM(LVNI_FOCUSED as isize)).0.max(0) as usize;
        let mut r = RECT { left: LVIR_LABEL as i32, ..Default::default() };
        SendMessageW(list, LVM_GETITEMRECT, WPARAM(focused), LPARAM(&mut r as *mut _ as isize));
        let mut p = POINT { x: r.left + 24, y: r.bottom };
        let _ = ClientToScreen(list, &mut p);
        p
    });
    let own = vec![
        (MENU_FOLDER, t(S::OpenFolder).to_owned()),
        (MENU_COPY_PATH, t(S::CopyPath).to_owned()),
        (MENU_COPY_NAME, t(S::CopyName).to_owned()),
    ];
    match shell::context_menu(hwnd, &paths, point, &own, rtl) {
        shell::MenuChoice::Own(MENU_OPEN) => open_targets(false),
        shell::MenuChoice::Own(MENU_FOLDER) => shell::show_in_folder(&paths),
        shell::MenuChoice::Own(MENU_COPY_PATH) => copy_paths(),
        shell::MenuChoice::Own(MENU_COPY_NAME) => copy_names(),
        _ => {}
    }
}

fn focus_edit() {
    if let Some(edit) = with_ui(|ui| ui.edit) {
        unsafe {
            let _ = SetFocus(edit);
            SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
    }
}

fn focus_list(select_first: bool) {
    let Some((list, count)) = with_ui(|ui| (ui.list, ui.results.len())) else { return };
    if count == 0 {
        return;
    }
    unsafe {
        let _ = SetFocus(list);
        let focused = SendMessageW(list, LVM_GETNEXTITEM, WPARAM(usize::MAX), LPARAM(LVNI_FOCUSED as isize)).0;
        if select_first || focused < 0 {
            let clear = LVITEMW { stateMask: LVIS_SELECTED, ..Default::default() };
            SendMessageW(list, LVM_SETITEMSTATE, WPARAM(usize::MAX), LPARAM(&clear as *const _ as isize));
            let state = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
            SendMessageW(list, LVM_SETITEMSTATE, WPARAM(0), LPARAM(&state as *const _ as isize));
            SendMessageW(list, LVM_ENSUREVISIBLE, WPARAM(0), LPARAM(0));
        }
    }
}

fn key_down(key: u16) -> bool {
    unsafe { GetKeyState(key as i32) < 0 }
}

/// Keyboard shortcuts for the whole window, before controls see the keys.
pub fn pre_translate(message: &MSG) -> bool {
    let Some((hwnd, edit, list, help)) = UI.with(|ui| ui.try_borrow().ok().and_then(|u| u.as_ref().map(|u| (u.hwnd, u.edit, u.list, u.help)))) else {
        return false;
    };
    if message.hwnd != hwnd && message.hwnd != edit && message.hwnd != list {
        return false;
    }
    let ctrl = key_down(VK_CONTROL.0);
    let shift = key_down(VK_SHIFT.0);
    match message.message {
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(message.wParam.0 as u16);
            match key {
                VK_ESCAPE => {
                    if help {
                        with_ui(|ui| {
                            ui.help = false;
                            ui.layout();
                        });
                    } else {
                        hide();
                    }
                    true
                }
                VK_F1 => {
                    with_ui(|ui| ui.click(Hit::Help));
                    true
                }
                VK_RETURN => {
                    open_targets(ctrl);
                    true
                }
                VK_TAB => {
                    if message.hwnd == list {
                        focus_edit();
                    } else {
                        focus_list(false);
                    }
                    true
                }
                VK_DOWN | VK_NEXT if message.hwnd == edit => {
                    focus_list(true);
                    true
                }
                VK_UP if message.hwnd == list => {
                    let focused = unsafe { SendMessageW(list, LVM_GETNEXTITEM, WPARAM(usize::MAX), LPARAM(LVNI_FOCUSED as isize)).0 };
                    if focused <= 0 {
                        focus_edit();
                        return true;
                    }
                    false
                }
                VK_F if ctrl => {
                    focus_edit();
                    true
                }
                VK_L if ctrl => {
                    focus_edit();
                    true
                }
                VK_F3 => {
                    focus_edit();
                    true
                }
                VK_C if ctrl && message.hwnd == list => {
                    if shift {
                        copy_paths();
                    } else if let Some((hwnd, paths)) = with_ui(|ui| (ui.hwnd, ui.targets(false))) {
                        shell::copy_files(hwnd, &paths);
                    }
                    true
                }
                VK_A if ctrl && message.hwnd == edit => {
                    unsafe {
                        SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
                    }
                    true
                }
                VK_BACK if ctrl && message.hwnd == edit => {
                    delete_word(edit);
                    true
                }
                VK_APPS => {
                    context_menu(None);
                    true
                }
                VK_F10 if shift => {
                    context_menu(None);
                    true
                }
                k if ctrl && (0x31..=0x38).contains(&k.0) => {
                    let i = (k.0 - 0x31) as usize;
                    with_ui(|ui| ui.click(Hit::Chip(i)));
                    true
                }
                _ => false,
            }
        }
        WM_SYSKEYDOWN if message.wParam.0 as u16 == VK_RETURN.0 => {
            if let Some((hwnd, paths)) = with_ui(|ui| (ui.hwnd, ui.targets(true))) {
                if let Some(path) = paths.first() {
                    shell::properties(hwnd, path);
                }
            }
            true
        }
        WM_CHAR if message.hwnd == list => {
            let c = message.wParam.0 as u32;
            if c >= 0x20 && !ctrl {
                unsafe {
                    let _ = SetFocus(edit);
                    let length = GetWindowTextLengthW(edit);
                    SendMessageW(edit, EM_SETSEL, WPARAM(length as usize), LPARAM(length as isize));
                    SendMessageW(edit, WM_CHAR, message.wParam, message.lParam);
                }
                return true;
            }
            false
        }
        WM_MOUSEMOVE if message.hwnd == list => {
            let x = (message.lParam.0 & 0xFFFF) as i16 as i32;
            let y = ((message.lParam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_ui(|ui| {
                let row = ui.row_hit(x, y);
                ui.set_hover_row(row);
            });
            unsafe {
                let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: list, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
            }
            false
        }
        WM_MOUSELEAVE if message.hwnd == list => {
            with_ui(|ui| ui.set_hover_row(None));
            false
        }
        _ => false,
    }
}

fn delete_word(edit: HWND) {
    unsafe {
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(edit, EM_GETSEL, WPARAM(&mut start as *mut _ as usize), LPARAM(&mut end as *mut _ as isize));
        let length = GetWindowTextLengthW(edit) as usize;
        let mut buffer = vec![0u16; length + 1];
        GetWindowTextW(edit, &mut buffer);
        let text: Vec<u16> = buffer[..length].to_vec();
        let mut cut = start as usize;
        while cut > 0 && text[cut - 1] == b' ' as u16 {
            cut -= 1;
        }
        while cut > 0 && text[cut - 1] != b' ' as u16 {
            cut -= 1;
        }
        SendMessageW(edit, EM_SETSEL, WPARAM(cut), LPARAM(end as isize));
        let empty = [0u16];
        SendMessageW(edit, EM_REPLACESEL, WPARAM(1), LPARAM(empty.as_ptr() as isize));
    }
}

extern "system" fn edit_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        if message == WM_SETFOCUS || message == WM_KILLFOCUS {
            if let Some(parent) = with_ui(|ui| ui.hwnd) {
                let _ = InvalidateRect(parent, None, false);
            }
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

extern "system" fn list_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        if message == WM_SETFOCUS || message == WM_KILLFOCUS {
            let _ = InvalidateRect(hwnd, None, false);
            LIST_FOCUSED.store(message == WM_SETFOCUS, Relaxed);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

fn on_notify(header: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
    let list = with_ui(|ui| ui.list)?;
    if header.hwndFrom != list {
        return None;
    }
    unsafe {
        match header.code {
            NM_CUSTOMDRAW => {
                let draw = &mut *(lparam.0 as *mut NMLVCUSTOMDRAW);
                match draw.nmcd.dwDrawStage {
                    CDDS_PREPAINT => Some(LRESULT(CDRF_NOTIFYITEMDRAW as isize)),
                    CDDS_ITEMPREPAINT => {
                        let item = draw.nmcd.dwItemSpec;
                        let state = SendMessageW(list, LVM_GETITEMSTATE, WPARAM(item), LPARAM((LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0)).0 as isize)).0 as u32;
                        let mut bounds = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
                        SendMessageW(list, LVM_GETITEMRECT, WPARAM(item), LPARAM(&mut bounds as *mut _ as isize));
                        let mut client = RECT::default();
                        let _ = GetClientRect(list, &mut client);
                        bounds.left = 0;
                        bounds.right = client.right;
                        let hdc = draw.nmcd.hdc;
                        with_ui(|ui| ui.draw_row(hdc, item, bounds, state & LVIS_SELECTED.0 != 0, state & LVIS_FOCUSED.0 != 0));
                        Some(LRESULT(CDRF_SKIPDEFAULT as isize))
                    }
                    _ => Some(LRESULT(CDRF_DODEFAULT as isize)),
                }
            }
            LVN_GETDISPINFOW => {
                let info = &mut *(lparam.0 as *mut NMLVDISPINFOW);
                if info.item.mask & LVIF_TEXT == LVIF_TEXT && info.item.cchTextMax > 0 {
                    let text = with_ui(|ui| {
                        let entry = *ui.results.get(info.item.iItem as usize)?;
                        let index = app::shared().index.index.read().unwrap();
                        if entry as usize >= index.len() {
                            return None;
                        }
                        Some(match info.item.iSubItem {
                            0 => index.name(entry).to_owned(),
                            1 => index.directory_path(entry, &mut ui.path_cache).unwrap_or_default(),
                            2 if index.size(entry) >= 0 && !index.is_directory(entry) => i18n::bytes(index.size(entry) as u64),
                            3 if index.modified(entry) > 0 => format_date(index.modified(entry), ui.clock),
                            _ => String::new(),
                        })
                    })
                    .flatten()
                    .unwrap_or_default();
                    let units: Vec<u16> = text.encode_utf16().take(info.item.cchTextMax as usize - 1).collect();
                    std::ptr::copy_nonoverlapping(units.as_ptr(), info.item.pszText.0, units.len());
                    *info.item.pszText.0.add(units.len()) = 0;
                }
                Some(LRESULT(0))
            }
            LVN_ODCACHEHINT => {
                let hint = &*(lparam.0 as *const NMLVCACHEHINT);
                with_ui(|ui| {
                    let from = hint.iFrom.max(0) as usize;
                    let to = (hint.iTo.max(0) as usize + 1).min(ui.results.len());
                    if from < to {
                        ui.worker.request_metadata(ui.results[from..to].to_vec());
                    }
                });
                Some(LRESULT(0))
            }
            LVN_ODFINDITEMW => Some(LRESULT(-1)),
            NM_DBLCLK => {
                open_targets(false);
                Some(LRESULT(0))
            }
            NM_RCLICK => {
                let mut point = POINT::default();
                let _ = GetCursorPos(&mut point);
                context_menu(Some(point));
                Some(LRESULT(0))
            }
            LVN_BEGINDRAG | LVN_BEGINRDRAG => {
                if let Some((hwnd, paths)) = with_ui(|ui| (ui.hwnd, ui.targets(false))) {
                    shell::drag(hwnd, &paths);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

fn mouse_point(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
    (x, y)
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if let Some(result) = shell::handle_menu_message_filter(message, wparam, lparam) {
        return result;
    }
    let caption = |x: f32, y: f32| UI.with(|cell| cell.try_borrow().ok().and_then(|ui| ui.as_ref().map(|ui| ui.is_caption(x, y)))).unwrap_or(false);
    if let Some(result) = chrome::handle(hwnd, message, wparam, lparam, true, caption) {
        return result;
    }
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                with_ui(|ui| ui.paint(hdc));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                // The maximize button changes to restore.
                with_ui(|ui| ui.layout());
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                info.ptMinTrackSize = POINT { x: (600.0 * scale) as i32, y: (380.0 * scale) as i32 };
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let suggested = &*(lparam.0 as *const RECT);
                with_ui(|ui| {
                    ui.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                    ui.update_edit_font();
                });
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                with_ui(|ui| ui.layout());
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as _);
                let colors = with_ui(|ui| (ui.palette.text.colorref(), ui.palette.solid(ui.palette.selected).colorref(), ui.edit_brush));
                if let Some((text, background, brush)) = colors {
                    SetTextColor(hdc, COLORREF(text));
                    SetBkColor(hdc, COLORREF(background));
                    return LRESULT(brush.0 as isize);
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                let code = (wparam.0 >> 16) as u32;
                if id == ID_EDIT && code == EN_CHANGE {
                    let text = with_ui(|ui| {
                        let length = GetWindowTextLengthW(ui.edit) as usize;
                        let mut buffer = vec![0u16; length + 1];
                        GetWindowTextW(ui.edit, &mut buffer);
                        String::from_utf16_lossy(&buffer[..length])
                    });
                    if let Some(text) = text {
                        with_ui(|ui| {
                            ui.text = text;
                            if ui.help {
                                ui.help = false;
                                ui.layout();
                            }
                        });
                        run_search(false);
                    }
                }
                LRESULT(0)
            }
            WM_NOTIFY => {
                let header = &*(lparam.0 as *const NMHDR);
                on_notify(header, lparam).unwrap_or_else(|| DefWindowProcW(hwnd, message, wparam, lparam))
            }
            m if m == WM_APP + 30 => {
                run_search(false);
                LRESULT(0)
            }
            WM_SEARCH_DONE => {
                with_ui(|ui| ui.search_done());
                LRESULT(0)
            }
            WM_METADATA_DONE => {
                if let Some(list) = with_ui(|ui| ui.list) {
                    let _ = InvalidateRect(list, None, false);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_STATUS => {
                with_ui(|ui| {
                    ui.frame = ui.frame.wrapping_add(1);
                    ui.invalidate_status();
                    ui.update_status_timer();
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                with_ui(|ui| {
                    let (x, y) = mouse_point(lparam, ui.scale);
                    if let Some((column, start_x, start_width)) = ui.drag {
                        let delta = ui.logical_x(x) - start_x;
                        match column {
                            0 => ui.columns[0] = (start_width + delta).max(120.0),
                            1 => ui.columns[2] = (start_width - delta).clamp(64.0, 400.0),
                            _ => ui.columns[3] = (start_width - delta).clamp(96.0, 400.0),
                        }
                        ui.layout();
                        return;
                    }
                    let hit = ui.hit_test(x, y);
                    if hit != ui.hover {
                        ui.hover = hit;
                        let _ = InvalidateRect(ui.hwnd, None, false);
                    }
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: ui.hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut track);
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_ui(|ui| {
                    if ui.hover.take().is_some() {
                        let _ = InvalidateRect(ui.hwnd, None, false);
                    }
                });
                LRESULT(0)
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT && HWND(wparam.0 as _) == hwnd => {
                let hit = with_ui(|ui| {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(ui.hwnd, &mut p);
                    if ui.drag.is_some() {
                        return Some(Hit::Divider(0));
                    }
                    ui.hit_test(p.x as f32 / ui.scale, p.y as f32 / ui.scale)
                })
                .flatten();
                let cursor = match hit {
                    Some(Hit::Divider(_)) => IDC_SIZEWE,
                    Some(_) => IDC_HAND,
                    None => IDC_ARROW,
                };
                SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
                LRESULT(1)
            }
            WM_LBUTTONDOWN => {
                with_ui(|ui| {
                    let (x, y) = mouse_point(lparam, ui.scale);
                    let hit = ui.hit_test(x, y);
                    if let Some(Hit::Divider(i)) = hit {
                        let width = match i {
                            0 => ui.columns[0],
                            1 => ui.columns[2],
                            _ => ui.columns[3],
                        };
                        ui.drag = Some((i, ui.logical_x(x), width));
                        SetCapture(ui.hwnd);
                    } else {
                        ui.pressed = hit;
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let click = with_ui(|ui| {
                    if ui.drag.take().is_some() {
                        let _ = ReleaseCapture();
                        ui.save_placement();
                        return None;
                    }
                    let (x, y) = mouse_point(lparam, ui.scale);
                    let hit = ui.hit_test(x, y);
                    let pressed = ui.pressed.take();
                    (hit.is_some() && hit == pressed).then_some(hit).flatten()
                })
                .flatten();
                match click {
                    // Outside `with_ui`: closing hides the window, which uses it too.
                    Some(Hit::Window(button)) => chrome::press(hwnd, button, hide),
                    Some(hit) => {
                        with_ui(|ui| ui.click(hit));
                    }
                    None => {}
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE {
                    if let Some((edit, list)) = with_ui(|ui| (ui.edit, ui.list)) {
                        let _ = SetFocus(if LIST_FOCUSED.load(Relaxed) { list } else { edit });
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                hide();
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
