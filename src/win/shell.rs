//! Explorer integration: open, show in folder, the shell context menu,
//! drag and drop, clipboard, properties and file type icons.

use super::util::{pcwstr, wide};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Controls::HIMAGELIST;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// An absolute item ID list, freed on drop.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn from_path(path: &str) -> Option<Pidl> {
        let path = wide(path);
        let pidl = unsafe { ILCreateFromPathW(pcwstr(&path)) };
        (!pidl.is_null()).then_some(Pidl(pidl))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0)) }
    }
}

fn parent_of(path: &str) -> String {
    match path.trim_end_matches('\\').rfind('\\') {
        Some(i) if i <= 2 => path[..=i].to_owned(),
        Some(i) => path[..i].to_owned(),
        None => path.to_owned(),
    }
}

pub fn open(hwnd: HWND, path: &str) {
    let file = wide(path);
    let folder = wide(&parent_of(path));
    unsafe {
        ShellExecuteW(hwnd, PCWSTR::null(), pcwstr(&file), PCWSTR::null(), pcwstr(&folder), SW_SHOWNORMAL);
    }
}

/// Opens Explorer with the items selected. Items are grouped by folder.
pub fn show_in_folder(paths: &[String]) {
    let mut groups: Vec<(String, Vec<&String>)> = Vec::new();
    for path in paths {
        let parent = parent_of(path);
        match groups.iter_mut().find(|(p, _)| p.eq_ignore_ascii_case(&parent)) {
            Some((_, items)) => items.push(path),
            None => groups.push((parent, vec![path])),
        }
    }
    for (parent, items) in groups.iter().take(8) {
        let Some(folder) = Pidl::from_path(parent) else { continue };
        let children: Vec<Pidl> = items.iter().filter_map(|p| Pidl::from_path(p)).collect();
        let last: Vec<*const ITEMIDLIST> = children.iter().map(|c| unsafe { ILFindLastID(c.0) as *const _ }).collect();
        unsafe {
            if SHOpenFolderAndSelectItems(folder.0, Some(&last), 0).is_err() {
                if let Some(first) = children.first() {
                    let _ = SHOpenFolderAndSelectItems(first.0, None, 0);
                }
            }
        }
    }
}

pub fn properties(hwnd: HWND, path: &str) {
    let path = wide(path);
    unsafe {
        let _ = SHObjectProperties(hwnd, SHOP_FILEPATH, pcwstr(&path), PCWSTR::null());
    }
}

/// The items of one folder as shell objects: the folder, plus child IDs.
struct Selection {
    folder: IShellFolder,
    _pidls: Vec<Pidl>,
    children: Vec<*const ITEMIDLIST>,
}

fn selection(paths: &[String]) -> Option<Selection> {
    let first_parent = parent_of(paths.first()?);
    let pidls: Vec<Pidl> = paths
        .iter()
        .filter(|p| parent_of(p).eq_ignore_ascii_case(&first_parent))
        .take(512)
        .filter_map(|p| Pidl::from_path(p))
        .collect();
    let first = pidls.first()?;
    let folder: IShellFolder = unsafe { SHBindToParent(first.0, None).ok()? };
    let children = pidls.iter().map(|p| unsafe { ILFindLastID(p.0) as *const ITEMIDLIST }).collect();
    Some(Selection { folder, _pidls: pidls, children })
}

fn data_object(hwnd: HWND, paths: &[String]) -> Option<IDataObject> {
    let selection = selection(paths)?;
    unsafe { selection.folder.GetUIObjectOf(hwnd, &selection.children, None).ok() }
}

pub fn drag(hwnd: HWND, paths: &[String]) {
    if let Some(data) = data_object(hwnd, paths) {
        unsafe {
            let _ = SHDoDragDrop(hwnd, &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        }
    }
}

/// Puts the files on the clipboard, as Explorer's Copy does.
pub fn copy_files(hwnd: HWND, paths: &[String]) {
    if let Some(data) = data_object(hwnd, paths) {
        unsafe {
            if OleSetClipboard(&data).is_ok() {
                let _ = OleFlushClipboard();
            }
        }
    }
}

pub fn copy_text(hwnd: HWND, text: &str) {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) {
            let target = GlobalLock(memory) as *mut u16;
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                let _ = GlobalUnlock(memory);
                let _ = SetClipboardData(13, HANDLE(memory.0));
            }
        }
        let _ = CloseClipboard();
    }
}

thread_local! {
    static MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
    static ICONS: RefCell<HashMap<String, i32>> = RefCell::new(HashMap::new());
}

/// Forwards owner-draw and submenu messages to the open shell menu ("Send to", "Open with").
pub fn handle_menu_message(message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    MENU.with(|menu| {
        let menu = menu.try_borrow().ok()?;
        let menu = menu.as_ref()?;
        unsafe {
            if let Ok(menu3) = menu.cast::<IContextMenu3>() {
                let mut result = LRESULT(0);
                menu3.HandleMenuMsg2(message, wparam, lparam, Some(&mut result)).ok()?;
                return Some(result);
            }
            if let Ok(menu2) = menu.cast::<IContextMenu2>() {
                menu2.HandleMenuMsg(message, wparam, lparam).ok()?;
                return Some(LRESULT(0));
            }
        }
        None
    })
}

/// Only menu messages go to the shell menu.
pub fn handle_menu_message_filter(message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    match message {
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => handle_menu_message(message, wparam, lparam),
        _ => None,
    }
}

pub enum MenuChoice {
    None,
    Own(u32),
}

const FIRST_SHELL: u32 = 1000;

/// Shows the Explorer context menu for the items, with `own` items appended.
/// Returns the id of one of `own` when chosen; shell commands run here.
pub fn context_menu(hwnd: HWND, paths: &[String], point: POINT, own: &[(u32, String)], rtl: bool) -> MenuChoice {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return MenuChoice::None };
        let selection = selection(paths);
        let shell: Option<IContextMenu> = selection.as_ref().and_then(|s| s.folder.GetUIObjectOf(hwnd, &s.children, None).ok());
        if let Some(shell) = &shell {
            let _ = shell.QueryContextMenu(menu, 0, FIRST_SHELL, 0x7FFF, CMF_NORMAL);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        for (id, label) in own {
            let label = wide(label);
            let _ = AppendMenuW(menu, MF_STRING, *id as usize, pcwstr(&label));
        }
        MENU.with(|m| *m.borrow_mut() = shell.clone());
        let mut flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        if rtl {
            flags |= TPM_LAYOUTRTL | TPM_RIGHTALIGN;
        }
        let command = TrackPopupMenuEx(menu, flags.0, point.x, point.y, hwnd, None).0 as u32;
        MENU.with(|m| *m.borrow_mut() = None);
        let choice = if command >= FIRST_SHELL {
            if let Some(shell) = &shell {
                let mut info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: 0x4000 | CMIC_MASK_PTINVOKE,
                    hwnd,
                    lpVerb: PCSTR((command - FIRST_SHELL) as usize as *const u8),
                    lpVerbW: PCWSTR((command - FIRST_SHELL) as usize as *const u16),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: point,
                    ..Default::default()
                };
                if windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 {
                    info.fMask |= CMIC_MASK_CONTROL_DOWN;
                }
                if windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0 {
                    info.fMask |= CMIC_MASK_SHIFT_DOWN;
                }
                let _ = shell.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
            }
            MenuChoice::None
        } else if command != 0 {
            MenuChoice::Own(command)
        } else {
            MenuChoice::None
        };
        let _ = DestroyMenu(menu);
        choice
    }
}

/// The system's small icon for a file type, looked up by extension only (no disk access).
pub fn icon_index(name: &str, directory: bool) -> Option<(HIMAGELIST, i32)> {
    let key = if directory {
        "\\folder".to_owned()
    } else {
        match name.rfind('.') {
            Some(i) => name[i..].to_ascii_lowercase(),
            None => String::new(),
        }
    };
    let list = system_image_list()?;
    let cached = ICONS.with(|icons| icons.borrow().get(&key).copied());
    if let Some(index) = cached {
        return Some((list, index));
    }
    let probe = if directory { wide("folder") } else { wide(&format!("file{key}")) };
    let attributes = if directory { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    let mut info = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            pcwstr(&probe),
            attributes,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if ok == 0 {
        return None;
    }
    ICONS.with(|icons| icons.borrow_mut().insert(key, info.iIcon));
    Some((list, info.iIcon))
}

fn system_image_list() -> Option<HIMAGELIST> {
    thread_local! {
        static LIST: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }
    let cached = LIST.with(|l| l.get());
    if cached != 0 {
        return Some(HIMAGELIST(cached));
    }
    let probe = wide("file.txt");
    let mut info = SHFILEINFOW::default();
    let list = unsafe {
        SHGetFileInfoW(
            pcwstr(&probe),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
        )
    } as isize;
    if list == 0 {
        return None;
    }
    LIST.with(|l| l.set(list));
    Some(HIMAGELIST(list))
}

/// The system image list of small icons, for drawing icons found with `file_icon`.
pub fn image_list() -> Option<HIMAGELIST> {
    system_image_list()
}

/// The icon of one file (a program's own icon), as an index in the system image list.
/// Reads the file, so call it off the UI thread for many files.
pub fn file_icon(path: &str) -> Option<i32> {
    let path = wide(path);
    let mut info = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(pcwstr(&path), windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON)
    };
    (ok != 0).then_some(info.iIcon)
}
