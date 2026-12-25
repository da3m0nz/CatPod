//! The tray menu, after RoozPod's: a native popup menu whose items CatPod
//! draws itself (Vazirmatn, the app's colours, Quit in red), headed by a
//! panel of system readings with small bars.

use super::gfx::{point, rect, Canvas, Color, Face, Graphics, Palette};
use super::i18n::{self, t, S};
use super::metrics::Snapshot;
use crate::icons::Icon;
use std::cell::RefCell;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Menu width and item heights, in DIPs (RoozPod: 196 wide, 32 high, 9 for a
/// separator; CatPod's is wider for the readings).
const WIDTH: f32 = 300.0;
const ITEM: f32 = 34.0;
const SEPARATOR: f32 = 9.0;
const PAD: f32 = 16.0;
const ROW: f32 = 34.0;
const ROW_BAR: f32 = 44.0;
const PANEL_TOP: f32 = 8.0;
const PANEL_BOTTOM: f32 = 6.0;

pub enum Entry {
    Panel,
    Item { id: u32, label: String, shortcut: Option<String>, danger: bool },
    Separator,
}

/// One reading in the panel.
struct Row {
    icon: Icon,
    label: String,
    detail: String,
    value: String,
    /// How full the bar is (0 to 1) and its colour; none for rates and times.
    bar: Option<(f32, Color)>,
    /// A second line in place of the bar: rates, each with an optional icon.
    pair: Vec<(Option<Icon>, String)>,
}

struct Menu {
    entries: Vec<Entry>,
    rows: Vec<Row>,
    palette: Palette,
    scale: f32,
    rtl: bool,
}

thread_local! {
    static GRAPHICS: RefCell<Option<Graphics>> = const { RefCell::new(None) };
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn base(p: &Palette) -> Color {
    p.elevated
}

/// Shows the menu at the pointer and returns the chosen command (0 for none).
pub fn track(hwnd: HWND, entries: Vec<Entry>, snapshot: &Snapshot, fahrenheit: bool, dark: bool) -> u32 {
    let palette = Palette::new(dark);
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) } as f32 / 96.0;
    let rows = rows(snapshot, fahrenheit, &palette);
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        for (i, entry) in entries.iter().enumerate() {
            let (id, state, separator) = match entry {
                Entry::Panel => (0, MFS_DISABLED, false),
                Entry::Item { id, .. } => (*id, MENU_ITEM_STATE(0), false),
                Entry::Separator => (0, MENU_ITEM_STATE(0), true),
            };
            let info = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE,
                fType: MFT_OWNERDRAW | if separator { MFT_SEPARATOR } else { MENU_ITEM_TYPE(0) },
                fState: state,
                wID: id,
                dwItemData: i,
                ..Default::default()
            };
            let _ = InsertMenuItemW(menu, i as u32, true, &info);
        }
        // The menu's own background (its edges and margins) in the same colour.
        let brush = CreateSolidBrush(COLORREF(base(&palette).colorref()));
        let info = MENUINFO { cbSize: std::mem::size_of::<MENUINFO>() as u32, fMask: MIM_BACKGROUND, hbrBack: brush, ..Default::default() };
        let _ = SetMenuInfo(menu, &info);
        let rtl = i18n::is_rtl();
        MENU.with(|m| *m.borrow_mut() = Some(Menu { entries, rows, palette, scale, rtl }));

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(hwnd);
        let flags = TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY | if rtl { TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
        let command = TrackPopupMenuEx(menu, flags.0, cursor.x, cursor.y, hwnd, None).0 as u32;
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        let _ = DeleteObject(brush);
        MENU.with(|m| m.borrow_mut().take());
        command
    }
}

fn percent_whole(value: f32) -> String {
    let text = i18n::localize_digits(&format!("{}%", value.round() as i32));
    if i18n::is_rtl() {
        text.replace('%', "٪")
    } else {
        text
    }
}

fn rate(bytes: u64) -> String {
    t(S::PerSecond).replace("{value}", &i18n::bytes(bytes))
}

/// Bar colour: gold, coral when nearly full.
fn level(p: &Palette, fraction: f32) -> Color {
    if fraction >= 0.9 {
        p.error
    } else {
        p.accent
    }
}

fn rows(s: &Snapshot, fahrenheit: bool, p: &Palette) -> Vec<Row> {
    let mut rows = Vec::new();
    let dot = "  ·  ";
    let cpu = &s.cpu;
    rows.push(Row {
        icon: Icon::Cpu,
        label: t(S::Cpu).into(),
        detail: format!("{} {}{dot}{} {}", t(S::User), percent_whole(cpu.user), t(S::Kernel), percent_whole(cpu.kernel)),
        value: i18n::percent(cpu.total),
        bar: Some((cpu.total / 100.0, level(p, cpu.total / 100.0))),
        pair: Vec::new(),
    });
    if let Some(gpu) = s.gpu {
        rows.push(Row { icon: Icon::Gpu, label: t(S::Gpu).into(), detail: String::new(), value: i18n::percent(gpu), bar: Some((gpu / 100.0, level(p, gpu / 100.0))), pair: Vec::new() });
    }
    let memory = &s.memory;
    rows.push(Row {
        icon: Icon::Memory,
        label: t(S::Memory).into(),
        detail: format!("{} / {}", i18n::bytes(memory.used), i18n::bytes(memory.total)),
        value: i18n::percent(memory.load),
        bar: Some((memory.load / 100.0, level(p, memory.load / 100.0))),
        pair: Vec::new(),
    });
    for drive in &s.drives {
        let used = if drive.total > 0 { 1.0 - drive.free as f32 / drive.total as f32 } else { 0.0 };
        rows.push(Row {
            icon: Icon::Storage,
            label: drive.name.trim_end_matches('\\').to_owned(),
            detail: t(S::FreeOf).replace("{free}", &i18n::bytes(drive.free)).replace("{total}", &i18n::bytes(drive.total)),
            value: percent_whole(used * 100.0),
            bar: Some((used, level(p, used))),
            pair: Vec::new(),
        });
    }
    if let Some(disk) = s.disk {
        rows.push(Row {
            icon: Icon::Disk,
            label: t(S::Disk).into(),
            detail: String::new(),
            value: String::new(),
            bar: None,
            pair: vec![(None, format!("{} {}", t(S::Read), rate(disk.read_per_second))), (None, format!("{} {}", t(S::Write), rate(disk.write_per_second)))],
        });
    }
    if let Some(network) = s.network {
        rows.push(Row {
            icon: Icon::Network,
            label: t(S::Network).into(),
            detail: String::new(),
            value: String::new(),
            bar: None,
            pair: vec![(Some(Icon::ArrowUp), rate(network.sent_per_second)), (Some(Icon::ArrowDown), rate(network.received_per_second))],
        });
    }
    if let Some(celsius) = s.temperature {
        let fraction = (celsius / 100.0).clamp(0.0, 1.0);
        let value = if fahrenheit { format!("{:.1}°F", celsius * 9.0 / 5.0 + 32.0) } else { format!("{celsius:.1}°C") };
        rows.push(Row {
            icon: Icon::Temperature,
            label: t(S::Temperature).into(),
            detail: String::new(),
            value: i18n::localize_digits(&value),
            bar: Some((fraction, if celsius >= 85.0 { p.error } else { p.accent })),
            pair: Vec::new(),
        });
    }
    if let Some(battery) = s.battery {
        let detail = if battery.charging {
            t(S::Charging).to_owned()
        } else if battery.plugged {
            t(S::PluggedIn).to_owned()
        } else if let Some(seconds) = battery.seconds_left {
            t(S::TimeLeft).replace("{time}", &i18n::duration(seconds as u64))
        } else {
            t(S::OnBattery).to_owned()
        };
        let fraction = battery.percent / 100.0;
        let color = if battery.charging || battery.plugged {
            p.success
        } else if fraction <= 0.15 {
            p.error
        } else {
            p.accent
        };
        rows.push(Row {
            icon: if battery.charging { Icon::BatteryCharge } else { Icon::Battery },
            label: t(S::Battery).into(),
            detail,
            value: percent_whole(battery.percent),
            bar: Some((fraction, color)),
            pair: Vec::new(),
        });
    }
    rows.push(Row { icon: Icon::Uptime, label: t(S::Uptime).into(), detail: String::new(), value: i18n::duration(s.uptime_seconds), bar: None, pair: Vec::new() });
    rows
}

fn row_height(row: &Row) -> f32 {
    if row.bar.is_some() || !row.pair.is_empty() {
        ROW_BAR
    } else {
        ROW
    }
}

fn entry_height(menu: &Menu, entry: &Entry) -> f32 {
    match entry {
        Entry::Panel => PANEL_TOP + menu.rows.iter().map(row_height).sum::<f32>() + PANEL_BOTTOM,
        Entry::Item { .. } => ITEM,
        Entry::Separator => SEPARATOR,
    }
}

/// WM_MEASUREITEM. Returns false if it isn't for this menu.
pub fn measure(lparam: LPARAM) -> bool {
    let m = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
    if m.CtlType != ODT_MENU {
        return false;
    }
    MENU.with(|cell| {
        let menu = cell.borrow();
        let Some(menu) = menu.as_ref() else { return false };
        let Some(entry) = menu.entries.get(m.itemData) else { return false };
        // Windows adds room for a check mark to the width; leave it out.
        let check = unsafe { GetSystemMetrics(SM_CXMENUCHECK) } as u32;
        m.itemWidth = ((WIDTH * menu.scale) as u32).saturating_sub(check);
        m.itemHeight = (entry_height(menu, entry) * menu.scale).round() as u32;
        true
    })
}

/// WM_DRAWITEM. Returns false if it isn't for this menu.
pub fn draw(lparam: LPARAM) -> bool {
    let d = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    if d.CtlType != ODT_MENU {
        return false;
    }
    MENU.with(|cell| {
        let menu = cell.borrow();
        let Some(menu) = menu.as_ref() else { return false };
        let Some(entry) = menu.entries.get(d.itemData) else { return false };
        GRAPHICS.with(|g| {
            let mut g = g.borrow_mut();
            if g.is_none() {
                *g = Graphics::new().ok();
            }
            let Some(graphics) = g.as_ref() else { return };
            let r = d.rcItem;
            let Some(canvas) = graphics.begin(d.hDC, &r) else { return };
            unsafe {
                canvas.target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: menu.scale, M12: 0.0, M21: 0.0, M22: menu.scale, M31: 0.0, M32: 0.0 });
            }
            let width = (r.right - r.left) as f32 / menu.scale;
            let height = (r.bottom - r.top) as f32 / menu.scale;
            let selected = (d.itemState.0 & ODS_SELECTED.0) != 0;
            paint(graphics, &canvas, menu, entry, width, height, selected);
            canvas.end();
        });
        true
    })
}

fn paint(graphics: &Graphics, canvas: &Canvas, menu: &Menu, entry: &Entry, width: f32, height: f32, selected: bool) {
    let p = &menu.palette;
    let base = base(p);
    let rtl = menu.rtl;
    // Mirrors a rectangle for right-to-left layouts.
    let m = |r: D2D_RECT_F| if rtl { rect(width - r.right, r.top, width - r.left, r.bottom) } else { r };
    match entry {
        Entry::Separator => {
            canvas.clear(base);
            let y = (height / 2.0).floor() + 0.5;
            canvas.line(point(10.0, y), point(width - 10.0, y), base.mix(p.text, 0.14), 1.0);
        }
        Entry::Item { label, shortcut, danger, .. } => {
            // RoozPod's hover: the base moved toward gold.
            canvas.clear(if selected { base.mix(p.accent, if p.dark { 0.30 } else { 0.16 }) } else { base });
            if let Some(format) = graphics.format(15.0, Face::Regular, rtl) {
                let color = if *danger { p.error } else { p.text };
                canvas.text_side(label, &format, m(rect(PAD, 0.0, width - PAD, height)), color, rtl, rtl);
            }
            if let (Some(shortcut), Some(format)) = (shortcut, graphics.format(12.5, Face::Regular, false)) {
                canvas.text_side(shortcut, &format, m(rect(PAD, 0.0, width - PAD, height)), p.muted, !rtl, false);
            }
        }
        Entry::Panel => {
            canvas.clear(base);
            let (Some(label_format), Some(detail_format), Some(value_format)) =
                (graphics.format(13.0, Face::Medium, rtl), graphics.format(12.0, Face::Regular, rtl), graphics.format(13.0, Face::Semibold, rtl))
            else {
                return;
            };
            let text_left = PAD + 26.0;
            let right = width - PAD;
            let mut y = PANEL_TOP;
            for row in &menu.rows {
                let h = row_height(row);
                let line = if row.bar.is_some() || !row.pair.is_empty() { rect(0.0, y + 4.0, width, y + 26.0) } else { rect(0.0, y, width, y + h) };
                let middle = (line.top + line.bottom) / 2.0;
                let icon = m(rect(PAD, middle - 8.0, PAD + 16.0, middle + 8.0));
                canvas.icon(row.icon, point((icon.left + icon.right) / 2.0, middle), 18.0, p.muted, false);
                let value_width = if row.value.is_empty() { 0.0 } else { graphics.text_width(&row.value, &value_format) + 1.0 };
                if !row.value.is_empty() {
                    canvas.text_side(&row.value, &value_format, m(rect(right - value_width - 2.0, line.top, right, line.bottom)), p.text, !rtl, rtl);
                }
                let label_width = graphics.text_width(&row.label, &label_format) + 1.0;
                canvas.text_side(&row.label, &label_format, m(rect(text_left, line.top, text_left + label_width + 2.0, line.bottom)), p.text, rtl, rtl);
                if !row.detail.is_empty() {
                    let detail_left = text_left + label_width + 10.0;
                    let detail_right = if value_width > 0.0 { right - value_width - 12.0 } else { right };
                    if detail_right > detail_left + 12.0 {
                        // Rates and times read best next to their label; with no value they sit at the end.
                        let at_end = row.value.is_empty();
                        canvas.text_side(&row.detail, &detail_format, m(rect(detail_left, line.top, detail_right, line.bottom)), p.muted, at_end != rtl, rtl);
                    }
                }
                if !row.pair.is_empty() {
                    // The second line: each rate after its icon, from the start side.
                    let mut x = text_left;
                    let line = rect(0.0, y + 24.0, width, y + 40.0);
                    let middle = (line.top + line.bottom) / 2.0;
                    for (icon, text) in &row.pair {
                        if let Some(icon) = icon {
                            let r = m(rect(x, middle - 7.0, x + 14.0, middle + 7.0));
                            canvas.icon(*icon, point((r.left + r.right) / 2.0, middle), 14.0, p.accent_text, false);
                            x += 18.0;
                        }
                        let w = graphics.text_width(text, &detail_format) + 2.0;
                        canvas.text_side(text, &detail_format, m(rect(x, line.top - 2.0, x + w, line.bottom + 2.0)), p.muted, rtl, rtl);
                        x += w + 18.0;
                    }
                }
                if let Some((fraction, color)) = row.bar {
                    let track = rect(text_left, y + 30.0, right, y + 34.0);
                    canvas.fill(m(track), 2.0, base.mix(p.text, if p.dark { 0.16 } else { 0.10 }));
                    let fraction = fraction.clamp(0.0, 1.0);
                    if fraction > 0.0 {
                        let fill_width = ((track.right - track.left) * fraction).max(4.0);
                        canvas.fill(m(rect(track.left, track.top, track.left + fill_width, track.bottom)), 2.0, color);
                    }
                }
                y += h;
            }
        }
    }
}
