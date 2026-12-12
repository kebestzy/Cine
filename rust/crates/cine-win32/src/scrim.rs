//! A click-through, per-pixel black scrim above native video.
//!
//! Call every method (and Drop) on the owner's UI thread. `layout` accepts screen
//! coordinates and physical pixel sizes; pass the DPI-scaled 46-logical-pixel
//! header height and current controls height. Lay out header/control popups AFTER
//! this popup to place their interactive contents above the scrim. No video pixels
//! are read: the only uploaded image is the gradient's premultiplied black BGRA.

use std::{
    cell::Cell,
    marker::PhantomData,
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
    Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
        AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        BLENDFUNCTION, DIB_RGB_COLORS,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

const CLASS: &[u16] = &[
    67, 105, 110, 101, 78, 97, 116, 105, 118, 101, 83, 99, 114, 105, 109, 0,
]; // CineNativeScrim
const BASE: &[(f64, f64)] = &[
    (0.0, 0.32), (0.05, 0.16), (0.17, 0.0),
    (0.65, 0.0), (0.90, 0.24), (1.0, 0.43),
];
const HEADER: &[(f64, f64)] = &[(0.0, 0.14), (0.4, 0.08), (1.0, 0.0)];
// Measured upwards from the bottom, matching the CSS 0deg controls gradient.
const CONTROLS: &[(f64, f64)] = &[(0.0, 0.20), (0.4, 0.10), (1.0, 0.0)];

type ImageKey = (i32, i32, i32, i32);

/// Owned, nonactivating layered popup. Deliberately neither Send nor Sync.
///
/// The stable allocation lets WM_NCDESTROY invalidate the HWND even when Windows
/// destroys owned popups automatically during owner teardown. It prevents later
/// Drop/layout/show calls from acting on a recycled HWND.
pub struct Scrim {
    window: Box<Cell<HWND>>,
    image: Option<ImageKey>,
    _ui_thread: PhantomData<Rc<()>>,
}

impl Scrim {
    /// Create a hidden scrim owned by the main window.
    ///
    /// # Safety
    /// `owner` must be a live window on the calling UI thread. All subsequent
    /// calls and Drop must run on that thread. The owner may be destroyed first.
    pub unsafe fn new(owner: HWND) -> Result<Self, String> {
        if owner.is_null() || unsafe { IsWindow(owner) } == 0 {
            return Err("Scrim owner HWND is not a live window".into());
        }
        let instance = unsafe { GetModuleHandleW(null()) };
        if instance.is_null() {
            return Err(last_error("GetModuleHandleW"));
        }
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS.as_ptr(),
            ..Default::default()
        };
        let mut existing = WNDCLASSW::default();
        if unsafe { GetClassInfoW(instance, CLASS.as_ptr(), &mut existing) } == 0
            && unsafe { RegisterClassW(&class) } == 0
            && unsafe { GetClassInfoW(instance, CLASS.as_ptr(), &mut existing) } == 0
        {
            return Err(last_error("RegisterClassW(scrim)"));
        }
        let scrim = Self {
            window: Box::new(Cell::new(null_mut())),
            image: None,
            _ui_thread: PhantomData,
        };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                CLASS.as_ptr(), null(), WS_POPUP,
                0, 0, 0, 0, owner, null_mut(), instance,
                (&*scrim.window as *const Cell<HWND>).cast(),
            )
        };
        if hwnd.is_null() {
            return Err(last_error("CreateWindowExW(scrim)"));
        }
        Ok(scrim)
    }

    /// Move above video; the caller must position header/controls afterwards.
    /// Upload only when dimensions or effective gradient heights change. Movement
    /// uses SetWindowPos and never allocates a bitmap or copies video output.
    /// Nonpositive dimensions hide the popup until a later layout/show pair.
    ///
    /// # Safety
    /// Call on the owner's UI thread, including after the owner has been destroyed.
    pub unsafe fn layout(
        &mut self, x: i32, y: i32, width: i32, height: i32,
        header_height: i32, controls_height: i32,
    ) {
        let hwnd = self.window.get();
        if hwnd.is_null() {
            return;
        }
        if width <= 0 || height <= 0 {
            unsafe { ShowWindow(hwnd, SW_HIDE); }
            self.image = None;
            return;
        }
        let key = (
            width, height, header_height.clamp(0, height),
            controls_height.clamp(0, height),
        );
        if self.image != Some(key) {
            if let Err(error) = unsafe { upload(hwnd, x, y, key) } {
                eprintln!("Scrim: {error}");
                unsafe { ShowWindow(hwnd, SW_HIDE); }
                self.image = None;
                return;
            }
            self.image = Some(key);
        }
        unsafe {
            SetWindowPos(hwnd, HWND_TOP, x, y, width, height,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }

    /// Change visibility without activating or changing the popup's z order.
    /// Call after a successful layout; an uninitialized scrim remains hidden.
    ///
    /// # Safety
    /// Call on the owner's UI thread.
    pub unsafe fn show(&self, visible: bool) {
        let hwnd = self.window.get();
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, if visible && self.image.is_some() {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_HIDE
                });
            }
        }
    }

    /// Idempotent explicit cleanup, also safe after automatic owner teardown.
    ///
    /// # Safety
    /// Call on the owner's UI thread.
    pub unsafe fn destroy(&mut self) {
        let hwnd = self.window.replace(null_mut());
        self.image = None;
        if !hwnd.is_null() {
            // Detach the pointer before destruction, including its synchronous
            // message dispatch, so no callback can outlive the stable allocation.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Scrim {
    fn drop(&mut self) {
        unsafe { self.destroy(); }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCREATE => {
            let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
            let state = create.lpCreateParams.cast::<Cell<HWND>>();
            if state.is_null() {
                return 0;
            }
            unsafe {
                (*state).set(hwnd);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            }
            1
        }
        WM_NCDESTROY => {
            let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
                as *const Cell<HWND>;
            if !state.is_null() {
                unsafe {
                    (*state).set(null_mut());
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Piecewise-linear CSS alpha interpolation. Call only for normalized positions.
fn interpolate(stops: &[(f64, f64)], position: f64) -> f64 {
    for pair in stops.windows(2) {
        let [(start, a), (end, b)] = [pair[0], pair[1]];
        if position <= end {
            return a + (b - a) * ((position - start) / (end - start));
        }
    }
    stops[stops.len() - 1].1
}

fn row_alpha(row: i32, height: i32, header: i32, controls: i32) -> u8 {
    let position = row as f64 / (height - 1).max(1) as f64;
    let mut transparency = 1.0 - interpolate(BASE, position);
    if header > 0 && row < header {
        transparency *= 1.0 - interpolate(HEADER,
            row as f64 / (header - 1).max(1) as f64);
    }
    let from_bottom = height - 1 - row;
    if controls > 0 && from_bottom < controls {
        transparency *= 1.0 - interpolate(CONTROLS,
            from_bottom as f64 / (controls - 1).max(1) as f64);
    }
    ((1.0 - transparency) * 255.0).round() as u8
}

/// All GDI resources are temporary: UpdateLayeredWindow retains the image.
unsafe fn upload(hwnd: HWND, x: i32, y: i32, key: ImageKey) -> Result<(), String> {
    let (width, height, header, controls) = key;
    let pixels = (width as usize).checked_mul(height as usize)
        .filter(|count| *count <= isize::MAX as usize / size_of::<u32>())
        .ok_or("Scrim bitmap dimensions overflow addressable memory")?;
    let dc = unsafe { CreateCompatibleDC(null_mut()) };
    if dc.is_null() {
        return Err(last_error("CreateCompatibleDC(scrim)"));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // Top-down, tightly packed 32-bit BGRA rows.
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    let bitmap = unsafe {
        CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0)
    };
    if bitmap.is_null() || bits.is_null() {
        let error = last_error("CreateDIBSection(scrim)");
        unsafe {
            if !bitmap.is_null() { DeleteObject(bitmap); }
            DeleteDC(dc);
        }
        return Err(error);
    }
    let old = unsafe { SelectObject(dc, bitmap) };
    // SelectObject returns NULL for bitmap failure (HGDI_ERROR for some objects).
    if old.is_null() || old as isize == -1 {
        let error = last_error("SelectObject(scrim)");
        unsafe { DeleteDC(dc); DeleteObject(bitmap); }
        return Err(error);
    }
    let image = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u32>(), pixels) };
    for (row, output) in image.chunks_exact_mut(width as usize).enumerate() {
        // Black's premultiplied RGB remains zero at every alpha. Windows is LE:
        // 0xAA000000 is BGRA [0, 0, 0, alpha], with no video readback involved.
        output.fill((row_alpha(row as i32, height, header, controls) as u32) << 24);
    }
    let destination = POINT { x, y };
    let size = SIZE { cx: width, cy: height };
    let source = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let result = unsafe {
        UpdateLayeredWindow(hwnd, null_mut(), &destination, &size, dc,
            &source, 0, &blend, ULW_ALPHA)
    };
    let error = if result == 0 { Some(last_error("UpdateLayeredWindow(scrim)")) } else { None };
    unsafe {
        SelectObject(dc, old);
        DeleteDC(dc);
        DeleteObject(bitmap);
    }
    match error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn last_error(operation: &str) -> String {
    format!("{operation} failed: {}", unsafe { GetLastError() })
}
