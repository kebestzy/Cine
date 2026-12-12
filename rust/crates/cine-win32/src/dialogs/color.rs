//! Opacity extension for the documented system RGB chooser.
//! This remains ChooseColorW, including its normal RGB editing and OK/Cancel.
use super::*;
use std::cell::Cell;

const STATE_PROPERTY: windows_sys::core::PCWSTR = windows_sys::core::w!("Cine.Color.OpacityState");
const LAYOUT: u32 = WM_APP + 73;
// Private child IDs, outside the system color dialog's dlgs.h control range.
const OPACITY_LABEL: usize = 0x7001;
const OPACITY_SLIDER: usize = 0x7002;
const OPACITY_PERCENT: usize = 0x7003;
// commctrl.h: TBM_GETPOS = WM_USER (0x0400). windows-sys 0.61.2 omits this alias.
const TBM_GETPOS: u32 = WM_USER;
// WinUser.h: SS_LEFT = 0, SS_NOPREFIX = 0x0080; the latter is not exported
// by the enabled windows-sys features. Literal '&' in translations stays text.
const LABEL_STYLE: u32 = 0x0080;

struct Picker {
    alpha: Cell<u8>,
    hwnd: Cell<HWND>,
    label: Cell<HWND>,
    slider: Cell<HWND>,
    percent: Cell<HWND>,
    // Original client height in 96-DPI units; never count our added row twice.
    content_height: Cell<i32>,
    ready: Cell<bool>,
    label_text: Vec<u16>,
}

/// Return RGB (COLORREF) and opacity only on OK. The caller must release any
/// App/Dialog borrow first: ChooseColorW dispatches the owner's thread messages.
pub(super) unsafe fn choose(owner: HWND, rgb: u32, alpha: u8) -> Option<(u32, u8)> {
    let init = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    if InitCommonControlsEx(&init) == 0 { return None; }
    let picker = Picker {
        alpha: Cell::new(alpha), hwnd: Cell::new(null_mut()),
        label: Cell::new(null_mut()), slider: Cell::new(null_mut()), percent: Cell::new(null_mut()),
        content_height: Cell::new(0), ready: Cell::new(false),
        label_text: wide(&tr("Opacity")),
    };
    let mut custom = [0u32; 16];
    let mut chooser: CHOOSECOLORW = zeroed();
    chooser.lStructSize = size_of::<CHOOSECOLORW>() as u32;
    chooser.hwndOwner = owner;
    chooser.rgbResult = rgb;
    chooser.lpCustColors = custom.as_mut_ptr();
    chooser.Flags = CC_FULLOPEN | CC_RGBINIT | CC_ENABLEHOOK;
    // ChooseColorW is synchronous. Neither picker nor custom moves until it
    // returns; only this UI thread accesses them. The hook holds shared refs
    // and uses Cells, never an exclusive Rust borrow across reentrant Win32.
    chooser.lCustData = (&picker as *const Picker) as LPARAM;
    chooser.lpfnHook = Some(color_hook);
    let accepted = ChooseColorW(&mut chooser) != 0 && picker.ready.get();
    // Normally WM_NCDESTROY already detached everything. Also handle an API
    // failure/early return without leaving a pointer into this stack frame.
    let hwnd = picker.hwnd.replace(null_mut());
    if !hwnd.is_null() && GetPropW(hwnd, STATE_PROPERTY) == (&picker as *const Picker) as HANDLE {
        RemovePropW(hwnd, STATE_PROPERTY);
        for child in [picker.label.replace(null_mut()), picker.slider.replace(null_mut()), picker.percent.replace(null_mut())] {
            if !child.is_null() { DestroyWindow(child); }
        }
    }
    accepted.then(|| (chooser.rgbResult, picker.alpha.get()))
}

// Exact LPCCHOOKPROC ABI in the SDK/windows-sys 0.61.2: CALLBACK ("system"),
// HWND, UINT, WPARAM, LPARAM -> UINT_PTR (usize), NOT LRESULT (isize).
unsafe extern "system" fn color_hook(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> usize {
    if msg == WM_INITDIALOG {
        let chooser = lp as *const CHOOSECOLORW;
        if chooser.is_null() { return 0; }
        let pointer = (*chooser).lCustData as *const Picker;
        let Some(picker) = pointer.as_ref() else { return 0; };
        picker.hwnd.set(hwnd);
        if SetPropW(hwnd, STATE_PROPERTY, pointer as HANDLE) == 0 {
            PostMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0);
        } else {
            // The common dialog may finish opening its RGB extension after
            // WM_INITDIALOG. Measure it only after that default processing.
            PostMessageW(hwnd, LAYOUT, 0, 0);
        }
        return 0;
    }
    let Some(picker) = (GetPropW(hwnd, STATE_PROPERTY) as *const Picker).as_ref() else { return 0; };
    match msg {
        LAYOUT => {
            if !picker.arrange(hwnd) {
                picker.ready.set(false);
                PostMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0);
            }
            return 1;
        }
        WM_HSCROLL if !picker.slider.get().is_null() && lp as HWND == picker.slider.get() => {
            // Read the control, not HIWORD(wParam): keyboard, page, and end
            // notifications do not all include a thumb position there.
            let alpha = SendMessageW(picker.slider.get(), TBM_GETPOS, 0, 0).clamp(0, 255) as u8;
            picker.alpha.set(alpha);
            picker.update_percent();
            return 1;
        }
        WM_COMMAND if wp & 0xffff == IDOK as usize && !picker.ready.get() => return 1,
        WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            // Let the system chooser handle DPI/fonts first, then measure its
            // actual controls again. No stale HFONT is retained across a move.
            PostMessageW(hwnd, LAYOUT, 0, 0);
        }
        WM_NCDESTROY => {
            RemovePropW(hwnd, STATE_PROPERTY);
            picker.hwnd.set(null_mut());
            picker.label.set(null_mut());
            picker.slider.set(null_mut());
            picker.percent.set(null_mut());
        }
        _ => {}
    }
    // Leave all RGB editing, focus navigation, OK, Cancel, and painting to the
    // documented common-dialog procedure. Hook procedures do not call DefDlgProc.
    0
}

impl Picker {
    unsafe fn update_percent(&self) {
        let text = wide(&format!("{}%", (u32::from(self.alpha.get()) * 100 + 127) / 255));
        SetWindowTextW(self.percent.get(), text.as_ptr());
    }

    unsafe fn arrange(&self, hwnd: HWND) -> bool {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let px = |n: i32| (n * dpi + 48) / 96;
        let mut client: RECT = zeroed();
        let mut window: RECT = zeroed();
        if GetClientRect(hwnd, &mut client) == 0 || GetWindowRect(hwnd, &mut window) == 0 { return false; }
        if self.content_height.get() == 0 {
            self.content_height.set((client.bottom * 96 + dpi - 1) / dpi);
        }
        // Inspect direct children only; no undocumented color-dialog IDs or
        // template geometry. The row clears every original child, even hidden
        // controls, and preserves the entire original client area.
        let mut bottom = 0;
        let mut right = 0;
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            if ![self.label.get(), self.slider.get(), self.percent.get()].contains(&child) {
                let mut rect: RECT = zeroed();
                if GetWindowRect(child, &mut rect) != 0 {
                    MapWindowPoints(null_mut(), hwnd, (&mut rect as *mut RECT).cast(), 2);
                    bottom = bottom.max(rect.bottom);
                    right = right.max(rect.right);
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        let mut work: RECT = zeroed();
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) != 0 {
            work = info.rcWork;
        } else if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0 {
            return false;
        }
        let frame_w = (window.right - window.left) - client.right;
        let frame_h = (window.bottom - window.top) - client.bottom;
        let margin = px(12);
        let gap = px(8);
        let row_y = px(self.content_height.get()).max(bottom + gap);
        // Borrow the chooser's font (or its OK button's), never DeleteObject it.
        // DEFAULT_GUI_FONT is also a borrowed stock object, used only as fallback.
        let mut font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
        if font.is_null() { font = SendMessageW(GetDlgItem(hwnd, IDOK), WM_GETFONT, 0, 0) as HFONT; }
        if font.is_null() { font = GetStockObject(DEFAULT_GUI_FONT) as HFONT; }
        let dc = GetDC(hwnd);
        if dc.is_null() { return false; }
        let old_font = SelectObject(dc, font);
        let mut label_bounds: RECT = zeroed();
        DrawTextW(dc, self.label_text.as_ptr(), -1, &mut label_bounds, DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE);
        let mut percent_bounds: RECT = zeroed();
        DrawTextW(dc, wide("100%").as_ptr(), -1, &mut percent_bounds, DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE);
        let percent_w = (percent_bounds.right + px(4)).max(px(40));
        let min_slider_w = px(80);
        let max_client_w = work.right - work.left - frame_w;
        let min_client_w = right.max(2 * margin + px(24) + 2 * gap + min_slider_w + percent_w);
        let desired_w = client.right.max(min_client_w).max(2 * margin + label_bounds.right + 2 * gap + px(140) + percent_w);
        let width = desired_w.min(max_client_w);
        let label_w = label_bounds.right.min(width - 2 * margin - 2 * gap - min_slider_w - percent_w).max(1);
        label_bounds = RECT { left: 0, top: 0, right: label_w, bottom: 0 };
        DrawTextW(dc, self.label_text.as_ptr(), -1, &mut label_bounds, DT_CALCRECT | DT_NOPREFIX | DT_WORDBREAK);
        SelectObject(dc, old_font);
        ReleaseDC(hwnd, dc);
        let row_h = px(32).max(label_bounds.bottom).max(percent_bounds.bottom);
        let height = row_y + row_h + margin;
        // A system chooser cannot shrink/reflow its existing controls. On a
        // work area too small for them plus the row, cancel instead of hiding
        // controls or overlapping the opacity slider with RGB/OK/Cancel.
        if width < min_client_w || height + frame_h > work.bottom - work.top { return false; }
        let outer_w = width + frame_w;
        let outer_h = height + frame_h;
        let x = window.left.clamp(work.left, work.right - outer_w);
        let y = window.top.clamp(work.top, work.bottom - outer_h);
        if SetWindowPos(hwnd, null_mut(), x, y, outer_w, outer_h, SWP_NOZORDER | SWP_NOACTIVATE) == 0 { return false; }
        if self.slider.get().is_null() {
            let instance = GetModuleHandleW(null());
            self.label.set(CreateWindowExW(0, wide("STATIC").as_ptr(), self.label_text.as_ptr(), WS_CHILD | LABEL_STYLE,
                0, 0, 0, 0, hwnd, OPACITY_LABEL as HMENU, instance, null()));
            // The preceding static supplies the standard accessible label;
            // also set the trackbar's own text. Tab, arrows, Home/End and
            // PageUp/PageDown retain the system trackbar's native behavior.
            self.slider.set(CreateWindowExW(0, TRACKBAR_CLASSW, self.label_text.as_ptr(), WS_CHILD | WS_TABSTOP | TBS_HORZ | TBS_NOTICKS,
                0, 0, 0, 0, hwnd, OPACITY_SLIDER as HMENU, instance, null()));
            self.percent.set(CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_CHILD | LABEL_STYLE,
                0, 0, 0, 0, hwnd, OPACITY_PERCENT as HMENU, instance, null()));
            if self.label.get().is_null() || self.slider.get().is_null() || self.percent.get().is_null() { return false; }
            SendMessageW(self.slider.get(), TBM_SETRANGEMIN, 0, 0);
            SendMessageW(self.slider.get(), TBM_SETRANGEMAX, 0, 255);
            SendMessageW(self.slider.get(), TBM_SETPAGESIZE, 0, 16);
            SendMessageW(self.slider.get(), TBM_SETPOS, 1, self.alpha.get() as LPARAM);
        }
        let slider_x = margin + label_w + gap;
        let percent_x = width - margin - percent_w;
        for (control, x, y, w, h) in [
            (self.label.get(), margin, row_y + (row_h - label_bounds.bottom) / 2, label_w, label_bounds.bottom),
            (self.slider.get(), slider_x, row_y, percent_x - gap - slider_x, row_h),
            (self.percent.get(), percent_x, row_y + (row_h - percent_bounds.bottom) / 2, percent_w, percent_bounds.bottom),
        ] {
            SendMessageW(control, WM_SETFONT, font as WPARAM, 1);
            MoveWindow(control, x, y, w, h, 1);
            ShowWindow(control, SW_SHOW);
        }
        self.update_percent();
        self.ready.set(true);
        true
    }
}
