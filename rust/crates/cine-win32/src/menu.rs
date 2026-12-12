//! Dark, owner-drawn native popup menus. No application state is borrowed here.
//!
//! Integration: declare `mod menu;` and call `handle_message` at the start of
//! both owner window procedures, BEFORE borrowing App/Dialog or dispatching
//! control WM_DRAWITEM/WM_MEASUREITEM messages. Return its result when Some.
//! Construct and track the popup after releasing all App/Dialog borrows;
//! TrackPopupMenu runs a nested message loop. Dispatch the returned command
//! after tracking ends (zero means cancellation). Keep existing accelerator
//! handling; shortcut strings here are display/accessibility text, not bindings.
//!
//! Labels use Win32 mnemonic syntax (`&Open`, `Save && Close`); callers converting
//! GTK labels must convert mnemonic syntax/escape literal ampersands themselves.
//! A temporary owner subclass supplies WM_MENUCHAR matching for owner-drawn
//! items, including duplicate-letter cycling and first-letter selection.
//!
//! All resources and registry entries stay on the creating UI thread. Recreate
//! a popup after the owner's DPI changes. Only item interiors/background are
//! themed: the documented HMENU API leaves the frame, shadow and scroll arrows
//! to Windows. No undocumented dark-menu functions or video HWND changes.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    mem::size_of,
    ptr::{null, null_mut},
    rc::{Rc, Weak},
};
use windows_sys::Win32::{
    Foundation::{COLORREF, HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::{
        Controls::{
            DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_CHECKED, ODS_DISABLED,
            ODS_FOCUS, ODS_GRAYED, ODS_HOTLIGHT, ODS_NOACCEL, ODS_NOFOCUSRECT,
            ODS_SELECTED, ODT_MENU,
        },
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

// COLORREF is 0x00bbggrr.
const BACKGROUND: COLORREF = 0x001b1919;
const FOREGROUND: COLORREF = 0x00e5e5e5;
const HOVER: COLORREF = 0x00373535;
const MUTED: COLORREF = 0x008f8d8d;
const RULE: COLORREF = 0x00494747;

pub struct Item {
    /// Zero inserts a separator. Other IDs must fit a Win32 UINT and be unique.
    pub id: usize,
    pub label: String,
    pub shortcut: String,
    pub checked: bool,
    pub enabled: bool,
}

struct GdiObject(HGDIOBJ);

impl GdiObject {
    fn checked(handle: HGDIOBJ, what: &str) -> Result<Self, String> {
        if handle.is_null() {
            Err(win_error(what))
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for GdiObject {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0); }
    }
}

struct OwnedMenu(HMENU);

impl Drop for OwnedMenu {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DestroyMenu(self.0); }
        }
    }
}

struct WindowDc {
    owner: HWND,
    dc: HDC,
}

impl Drop for WindowDc {
    fn drop(&mut self) {
        unsafe { ReleaseDC(self.owner, self.dc); }
    }
}

/// Restore font, colors, layout and clipping even on an early return.
struct SavedDc(HDC, i32);

impl SavedDc {
    unsafe fn new(dc: HDC) -> Option<Self> {
        let saved = SaveDC(dc);
        (saved != 0).then_some(Self(dc, saved))
    }
}

impl Drop for SavedDc {
    fn drop(&mut self) {
        unsafe { RestoreDC(self.0, self.1); }
    }
}

struct MenuItem {
    token: usize,
    id: u32,
    label: Vec<u16>,
    shortcut: Vec<u16>,
    native_text: Vec<u16>,
    mnemonic: Option<char>,
    first_letter: Option<char>,
}

struct PopupData {
    menu: HMENU,
    // Boxes keep each item stable until after DestroyMenu, including all nested
    // tracking callbacks. itemData is a token, never an untrusted raw pointer.
    items: Vec<Box<MenuItem>>,
    font: GdiObject,
    background: GdiObject,
    hover: GdiObject,
    rule: GdiObject,
    check: GdiObject,
    disabled_check: GdiObject,
    dpi: u32,
    width: i32,
    height: i32,
    shortcut_width: i32,
    rtl: Cell<bool>,
    tracking: Cell<bool>,
}

impl PopupData {
    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.dpi)
    }
}

#[derive(Clone)]
struct Registered {
    popup: Weak<PopupData>,
    index: usize,
}

struct Registry {
    items: HashMap<usize, Registered>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry {
        items: HashMap::new(),
    });
}

fn lookup(token: usize) -> Option<(Rc<PopupData>, usize)> {
    // Release the registry borrow BEFORE using data or making any Win32 call.
    let entry = REGISTRY.with(|registry| registry.borrow().items.get(&token).cloned())?;
    Some((entry.popup.upgrade()?, entry.index))
}

/// Owns an HMENU, stable item storage and GDI resources. Rc deliberately makes
/// this type !Send and !Sync: create, track and drop on the owner's UI thread.
pub struct Popup {
    owner: HWND,
    menu: OwnedMenu,
    data: Rc<PopupData>,
}

impl Popup {
    /// Call on the owner's UI thread with a live owner. The returned popup is
    /// independent of application borrows, including during construction.
    pub fn new(owner: HWND, items: Vec<Item>) -> Result<Self, String> {
        unsafe {
            if owner.is_null() || IsWindow(owner) == 0 {
                return Err("Popup requires a live owner window".into());
            }
            // WM_MENUCHAR encodes the item position in a 16-bit return field.
            if items.len() > u16::MAX as usize + 1 {
                return Err("Too many popup items for native keyboard navigation".into());
            }
            let mut ids = HashSet::new();
            for item in &items {
                if item.id > u32::MAX as usize || (item.id != 0 && !ids.insert(item.id)) {
                    return Err("Popup command IDs must be unique nonzero UINTs".into());
                }
                if item.label.contains('\0') || item.shortcut.contains('\0') {
                    return Err("Popup text must not contain NUL characters".into());
                }
                if item.label.encode_utf16().count() > i32::MAX as usize
                    || item.shortcut.encode_utf16().count() > i32::MAX as usize
                {
                    return Err("Popup text exceeds Win32 text length limits".into());
                }
            }
            let raw_menu = CreatePopupMenu();
            if raw_menu.is_null() {
                return Err(win_error("CreatePopupMenu"));
            }
            let menu = OwnedMenu(raw_menu);
            let dpi = GetDpiForWindow(owner);
            let dpi = if dpi == 0 { 96 } else { dpi };
            let font = GdiObject::checked(CreateFontW(
                -scale(14, dpi), 0, 0, 0, 400, 0, 0, 0,
                DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32, windows_sys::core::w!("Segoe UI"),
            ), "CreateFontW")?;
            let background = GdiObject::checked(CreateSolidBrush(BACKGROUND), "CreateSolidBrush")?;
            let hover = GdiObject::checked(CreateSolidBrush(HOVER), "CreateSolidBrush")?;
            let rule = GdiObject::checked(CreateSolidBrush(RULE), "CreateSolidBrush")?;
            let check = GdiObject::checked(CreatePen(PS_SOLID, scale(2, dpi), FOREGROUND), "CreatePen")?;
            let disabled_check = GdiObject::checked(CreatePen(PS_SOLID, scale(2, dpi), MUTED), "CreatePen")?;
            let dc = WindowDc { owner, dc: GetDC(owner) };
            if dc.dc.is_null() {
                return Err(win_error("GetDC"));
            }
            let _saved = SavedDc::new(dc.dc).ok_or_else(|| win_error("SaveDC"))?;
            SetLayout(dc.dc, 0);
            SelectObject(dc.dc, font.0);
            let mut label_width = 0;
            let mut shortcut_width = 0;
            let mut line_height = scale(14, dpi);
            let mut storage = Vec::with_capacity(items.len());
            for item in &items {
                let label: Vec<u16> = item.label.encode_utf16().collect();
                let shortcut: Vec<u16> = item.shortcut.encode_utf16().collect();
                if item.id != 0 {
                    let (width, height) = text_size(dc.dc, &label, false)?;
                    label_width = label_width.max(width);
                    line_height = line_height.max(height);
                    let (width, height) = text_size(dc.dc, &shortcut, true)?;
                    shortcut_width = shortcut_width.max(width);
                    line_height = line_height.max(height);
                }
                let native_text = if item.shortcut.is_empty() {
                    item.label.clone()
                } else {
                    format!("{}\t{}", item.label, item.shortcut)
                }.encode_utf16().chain(Some(0)).collect();
                let (mnemonic, first_letter) = letters(&item.label);
                let mut stored = Box::new(MenuItem {
                    token: 0, id: item.id as u32,
                    label, shortcut, native_text, mnemonic, first_letter,
                });
                // An allocation address is unique among live items and avoids
                // colliding with ordinary small integer application itemData.
                // Only registry lookup uses this value; nobody casts it back.
                stored.token = (&*stored as *const MenuItem) as usize;
                storage.push(stored);
            }
            let gap = if shortcut_width == 0 { 0 } else { scale(24, dpi) };
            let width = scale(12 + 16 + 8 + 12, dpi)
                .saturating_add(label_width).saturating_add(gap)
                .saturating_add(shortcut_width);
            // Unselect the font before transferring ownership to PopupData.
            drop(_saved);
            drop(dc);
            let data = Rc::new(PopupData {
                menu: menu.0, items: storage, font, background, hover, rule,
                check, disabled_check, dpi, width,
                height: line_height.saturating_add(scale(16, dpi)),
                shortcut_width, rtl: Cell::new(false), tracking: Cell::new(false),
            });
            let popup = Self { owner, menu, data };
            REGISTRY.with(|registry| {
                let mut registry = registry.borrow_mut();
                for (index, item) in popup.data.items.iter().enumerate() {
                    registry.items.insert(item.token, Registered {
                        popup: Rc::downgrade(&popup.data), index,
                    });
                }
            });
            let info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND | MIM_STYLE,
                // Our check column is drawn inside each item, without a second
                // native bitmap/check gutter added to the measured width.
                dwStyle: MNS_NOCHECK,
                hbrBack: popup.data.background.0,
                ..Default::default()
            };
            if SetMenuInfo(popup.menu.0, &info) == 0 {
                return Err(win_error("SetMenuInfo"));
            }
            for (position, (item, source)) in popup.data.items.iter().zip(&items).enumerate() {
                let info = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_DATA,
                    fType: MFT_OWNERDRAW | if item.id == 0 { MFT_SEPARATOR } else { MFT_STRING },
                    fState: (if source.checked { MFS_CHECKED } else { MFS_UNCHECKED })
                        | if source.enabled && item.id != 0 { MFS_ENABLED } else { MFS_DISABLED },
                    wID: item.id,
                    dwItemData: item.token,
                    ..Default::default()
                };
                if InsertMenuItemW(popup.menu.0, position as u32, 1, &info) == 0 {
                    return Err(win_error("InsertMenuItemW"));
                }
                // Store the actual UTF-16 string separately from MIIM_DATA.
                // Windows copies it; it remains queryable for accessibility.
                let text = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_STRING,
                    dwTypeData: item.native_text.as_ptr() as *mut u16,
                    cch: (item.native_text.len() - 1) as u32,
                    ..Default::default()
                };
                if SetMenuItemInfoW(popup.menu.0, position as u32, 1, &text) == 0 {
                    return Err(win_error("SetMenuItemInfoW(MIIM_STRING)"));
                }
            }
            Ok(popup)
        }
    }

    /// Track in screen pixel coordinates, returning the command ID or zero.
    ///
    /// # Safety
    /// Call on the live owner's UI thread, with all application RefCell borrows
    /// released. Route measure/draw messages as documented above. The owner must
    /// remain valid through this call. This function pumps window messages.
    pub unsafe fn track(&self, x: i32, y: i32, rtl: bool) -> usize {
        if self.data.items.is_empty() || self.data.tracking.replace(true) {
            return 0;
        }
        let _tracking = Tracking(&self.data.tracking);
        self.data.rtl.set(rtl);
        // One subclass per active HMENU; dwrefdata is a registry token. No raw
        // Rust pointer crosses the subclass boundary or needs dereferencing.
        let subclass = self.menu.0 as usize;
        if SetWindowSubclass(self.owner, Some(menu_subclass), subclass, self.data.items[0].token) == 0 {
            return 0;
        }
        let _subclass = Subclass { owner: self.owner, id: subclass };
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON
            | if rtl { TPM_LAYOUTRTL | TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
        // BOOL is signed in the binding, but TPM_RETURNCMD returns a UINT ID.
        TrackPopupMenu(self.menu.0, flags, x, y, 0, self.owner, null()) as u32 as usize
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // Windows may still consult menu data during destruction. Keep every
        // item and the menu background brush alive until DestroyMenu returns.
        unsafe { DestroyMenu(self.menu.0); }
        self.menu.0 = null_mut();
        REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            for item in &self.data.items {
                registry.items.remove(&item.token);
            }
        });
    }
}

struct Tracking<'a>(&'a Cell<bool>);
impl Drop for Tracking<'_> {
    fn drop(&mut self) { self.0.set(false); }
}

struct Subclass { owner: HWND, id: usize }
impl Drop for Subclass {
    fn drop(&mut self) {
        unsafe { RemoveWindowSubclass(self.owner, Some(menu_subclass), self.id); }
    }
}

/// Handle only our registered menu items. Unrelated controls/menus return None.
/// No itemData value is ever treated as an address.
///
/// # Safety
/// `lp` must be the live, correctly aligned structure supplied by Windows for
/// the specified message. Call before borrowing application state. Other
/// messages (and a null lp) are ignored without reading lp.
pub unsafe fn handle_message(msg: u32, wp: usize, lp: isize) -> Option<isize> {
    if lp == 0 || wp != 0 {
        return None;
    }
    match msg {
        WM_MEASUREITEM => {
            let measure = &mut *(lp as *mut MEASUREITEMSTRUCT);
            if measure.CtlType != ODT_MENU { return None; }
            let (data, index) = lookup(measure.itemData)?;
            let item = &data.items[index];
            if item.id != measure.itemID { return None; }
            measure.itemWidth = data.width as u32;
            measure.itemHeight = if item.id == 0 { data.px(9) } else { data.height } as u32;
            Some(1)
        }
        WM_DRAWITEM => {
            let draw = &*(lp as *const DRAWITEMSTRUCT);
            if draw.CtlType != ODT_MENU { return None; }
            let (data, index) = lookup(draw.itemData)?;
            let item = &data.items[index];
            if item.id != draw.itemID || draw.hwndItem as HMENU != data.menu { return None; }
            draw_item(&data, item, draw);
            Some(1)
        }
        _ => None,
    }
}

unsafe fn draw_item(data: &PopupData, item: &MenuItem, draw: &DRAWITEMSTRUCT) {
    let Some(_saved) = SavedDc::new(draw.hDC) else { return; };
    // Use physical rectangles and mirror columns explicitly once, even if the
    // native RTL menu supplies a mirrored DC. Restore its layout on return.
    SetLayout(draw.hDC, 0);
    let rect = draw.rcItem;
    IntersectClipRect(draw.hDC, rect.left, rect.top, rect.right, rect.bottom);
    let selected = draw.itemState & (ODS_SELECTED | ODS_HOTLIGHT) != 0;
    let disabled = draw.itemState & (ODS_DISABLED | ODS_GRAYED) != 0;
    FillRect(draw.hDC, &rect, if selected && !disabled && item.id != 0 {
        data.hover.0
    } else { data.background.0 });
    let pad = data.px(12);
    if item.id == 0 {
        let y = (rect.top + rect.bottom) / 2;
        let line = RECT { left: rect.left + pad, right: rect.right - pad,
            top: y, bottom: y + data.px(1) };
        FillRect(draw.hDC, &line, data.rule.0);
        return;
    }
    let rtl = data.rtl.get();
    SelectObject(draw.hDC, data.font.0);
    SetBkMode(draw.hDC, TRANSPARENT as i32);
    SetTextColor(draw.hDC, if disabled { MUTED } else { FOREGROUND });
    let check_width = data.px(16);
    let label_start = pad + check_width + data.px(8);
    let gap = if data.shortcut_width == 0 { 0 } else { data.px(24) };
    let mut label_rect = RECT {
        left: rect.left + label_start,
        right: rect.right - pad - data.shortcut_width - gap,
        top: rect.top, bottom: rect.bottom,
    };
    let mut shortcut_rect = RECT {
        left: rect.right - pad - data.shortcut_width,
        right: rect.right - pad, top: rect.top, bottom: rect.bottom,
    };
    let mut check_rect = RECT { left: rect.left + pad,
        right: rect.left + pad + check_width, top: rect.top, bottom: rect.bottom };
    if rtl {
        mirror(&mut label_rect, &rect);
        mirror(&mut shortcut_rect, &rect);
        mirror(&mut check_rect, &rect);
    }
    let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
    let reading = if rtl { DT_RIGHT | DT_RTLREADING } else { DT_LEFT };
    let prefix = if draw.itemState & ODS_NOACCEL != 0 { DT_HIDEPREFIX } else { 0 };
    // DrawTextW probes the pointer even with a zero character count on Windows.
    // An empty Vec has only a dangling sentinel pointer, so never pass it to GDI.
    if !item.label.is_empty() {
        DrawTextW(draw.hDC, item.label.as_ptr(), item.label.len() as i32,
            &mut label_rect, flags | reading | prefix);
    }
    // Shortcut strings are literal (an ampersand is never a mnemonic) and
    // retain their original ordering, e.g. Ctrl+Shift+O in an RTL menu.
    if !item.shortcut.is_empty() {
        DrawTextW(draw.hDC, item.shortcut.as_ptr(), item.shortcut.len() as i32,
            &mut shortcut_rect, flags | DT_NOPREFIX | if rtl { DT_LEFT } else { DT_RIGHT });
    }
    if draw.itemState & ODS_CHECKED != 0 {
        SelectObject(draw.hDC, if disabled { data.disabled_check.0 } else { data.check.0 });
        let cx = (check_rect.left + check_rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let points = [
            POINT { x: cx - data.px(5), y: cy },
            POINT { x: cx - data.px(1), y: cy + data.px(4) },
            POINT { x: cx + data.px(6), y: cy - data.px(4) },
        ];
        Polyline(draw.hDC, points.as_ptr(), points.len() as i32);
    }
    if draw.itemState & ODS_FOCUS != 0 && draw.itemState & ODS_NOFOCUSRECT == 0 {
        let inset = data.px(2);
        let focus = RECT { left: rect.left + inset, top: rect.top + inset,
            right: rect.right - inset, bottom: rect.bottom - inset };
        DrawFocusRect(draw.hDC, &focus);
    }
}

unsafe extern "system" fn menu_subclass(
    hwnd: HWND, msg: u32, wp: usize, lp: isize, id: usize, token: usize,
) -> isize {
    if msg == WM_MENUCHAR {
        if let Some((data, _)) = lookup(token) {
            if lp as HMENU == data.menu {
                return menu_char(&data, wp);
            }
        }
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(menu_subclass), id);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe fn menu_char(data: &PopupData, wp: usize) -> isize {
    let Some(key) = char::from_u32((wp & 0xffff) as u32).map(fold) else {
        return (MNC_IGNORE << 16) as isize;
    };
    let mut explicit = Vec::new();
    let mut initial = Vec::new();
    let mut highlighted = None;
    for (position, item) in data.items.iter().enumerate() {
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STATE,
            ..Default::default()
        };
        if GetMenuItemInfoW(data.menu, position as u32, 1, &mut info) == 0 { continue; }
        if info.fState & MFS_HILITE != 0 { highlighted = Some(position); }
        if item.id == 0 || info.fState & MFS_DISABLED != 0 { continue; }
        if item.mnemonic == Some(key) { explicit.push(position); }
        if item.first_letter == Some(key) { initial.push(position); }
    }
    let matches = if explicit.is_empty() { &initial } else { &explicit };
    if matches.is_empty() { return (MNC_IGNORE << 16) as isize; }
    let position = highlighted.and_then(|current| matches.iter().copied().find(|p| *p > current))
        .unwrap_or(matches[0]);
    let action = if matches.len() == 1 { MNC_EXECUTE } else { MNC_SELECT };
    ((action << 16) | position as u32) as isize
}

fn letters(label: &str) -> (Option<char>, Option<char>) {
    let mut chars = label.chars();
    let mut mnemonic = None;
    let mut first = None;
    while let Some(mut ch) = chars.next() {
        if ch == '&' {
            let Some(next) = chars.next() else { break; };
            ch = next;
            if ch != '&' && mnemonic.is_none() { mnemonic = Some(fold(ch)); }
        }
        if first.is_none() && !ch.is_whitespace() { first = Some(fold(ch)); }
    }
    (mnemonic, first)
}

fn fold(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

fn mirror(rect: &mut RECT, bounds: &RECT) {
    let left = bounds.left + bounds.right - rect.right;
    rect.right = bounds.left + bounds.right - rect.left;
    rect.left = left;
}

fn scale(logical: i32, dpi: u32) -> i32 {
    ((logical as i64 * dpi as i64 + 48) / 96).clamp(1, i32::MAX as i64) as i32
}

unsafe fn text_size(dc: HDC, text: &[u16], literal: bool) -> Result<(i32, i32), String> {
    if text.is_empty() { return Ok((0, 0)); }
    let mut rect = RECT::default();
    let flags = DT_CALCRECT | DT_SINGLELINE | if literal { DT_NOPREFIX } else { 0 };
    if DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, flags) == 0 {
        return Err(win_error("DrawTextW(DT_CALCRECT)"));
    }
    Ok((rect.right - rect.left, rect.bottom - rect.top))
}

fn win_error(operation: &str) -> String {
    format!("{operation}: {}", std::io::Error::last_os_error())
}
