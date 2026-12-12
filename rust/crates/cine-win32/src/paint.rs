//! GTK-free painting for standard Win32 buttons and trackbars.
//!
//! Keep BUTTON/BS_OWNERDRAW and msctls_trackbar32 HWNDs: this module only paints
//! WM_DRAWITEM / NM_CUSTOMDRAW and never handles input or touches the video HWND.
//! Call `background` for the parent surface before painting its children. A
//! child may override that surface with the `CineSurface` window property
//! (1=Header, 2=Controls, 3=Start, 4=Dialog). `CinePrimary` opts any button into
//! the start page's white primary style; `CinePill` opts into a filled pill.
//! `active` means checked/open, not pointer hover. The caller invalidates the
//! button on pointer enter/leave, focus, and checked-state changes.
//!
//! GDI paints keyed backing pixels for the header/control popups. Their parent
//! color key reveals the separate per-pixel gradient in scrim.rs above D3D11.
//! Other surfaces keep opaque backing; no video pixels enter this painter.

use std::{collections::HashMap, ffi::c_void, marker::PhantomData, os::windows::ffi::OsStrExt,
    path::{Path, PathBuf}, ptr::null_mut, rc::Rc};
use windows_sys::Win32::{
    Foundation::{HWND, LRESULT, POINT, RECT},
    Graphics::Gdi::*,
    UI::{Controls::*, HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled}, WindowsAndMessaging::*},
};

const BG: u32 = 0xff05_0506;
const POPUP: u32 = 0xff19_191b;
const FG: u32 = 0xffe5_e5e5;
const WHITE: u32 = 0xffff_ffff;
const TBM_GETPOS_: u32 = WM_USER;
const TBM_GETRANGEMIN_: u32 = WM_USER + 1;
const TBM_GETRANGEMAX_: u32 = WM_USER + 2;
const TBM_GETTHUMBRECT_: u32 = WM_USER + 25;
const TBM_GETCHANNELRECT_: u32 = WM_USER + 26;

/// A popup/dialog surface uses Cine's popover color. Other surfaces use
/// the near-black backing, keyed transparent for header and control popups.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Surface { Header, Controls, Start, Dialog }

impl Surface {
    fn color(self) -> u32 { if self == Self::Dialog { POPUP } else { BG } }
}

// GDI+ is deliberately declared here: no additional windows-sys feature or
// Cargo dependency is needed. Gp* handles are opaque pointers in the flat API.
#[repr(C)]
struct StartupInput {
    version: u32,
    debug_event_callback: Option<unsafe extern "system" fn(i32, *const i8)>,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}
#[link(name = "gdiplus")]
unsafe extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipLoadImageFromFile(filename: *const u16, image: *mut *mut c_void) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetInterpolationMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipDrawImageRectI(graphics: *mut c_void, image: *mut c_void, x: i32, y: i32, width: i32, height: i32) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> i32;
    fn GdipDeletePath(path: *mut c_void) -> i32;
    fn GdipAddPathArc(path: *mut c_void, x: f32, y: f32, width: f32, height: f32, start: f32, sweep: f32) -> i32;
    fn GdipClosePathFigure(path: *mut c_void) -> i32;
    fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> i32;
}

struct Image { raw: *mut c_void, width: u32, height: u32 }
impl Drop for Image {
    fn drop(&mut self) { unsafe { GdipDisposeImage(self.raw); } }
}
struct Graphics(*mut c_void);
impl Graphics {
    unsafe fn new(hdc: HDC) -> Option<Self> { unsafe {
        let mut graphics = null_mut();
        if GdipCreateFromHDC(hdc, &mut graphics) != 0 || graphics.is_null() { return None; }
        GdipSetSmoothingMode(graphics, 4); // SmoothingModeAntiAlias
        GdipSetInterpolationMode(graphics, 7); // HighQualityBicubic
        GdipSetPixelOffsetMode(graphics, 4); // PixelOffsetModeHalf
        Some(Self(graphics))
    } }
    /// Rounded geometry with an optional inset stroke. Every temporary GDI+
    /// resource is released even if an allocation fails.
    unsafe fn rounded(&self, rect: &RECT, radius: f32, color: u32, border: Option<(u32, f32)>) { unsafe {
        let width = (rect.right - rect.left) as f32;
        let height = (rect.bottom - rect.top) as f32;
        if width <= 0.0 || height <= 0.0 { return; }
        let inset = border.map_or(0.0, |(_, weight)| weight / 2.0);
        let x = rect.left as f32 + inset;
        let y = rect.top as f32 + inset;
        let width = width - inset * 2.0;
        let height = height - inset * 2.0;
        let diameter = (radius * 2.0).min(width).min(height).max(0.1);
        let mut path = null_mut();
        if GdipCreatePath(0, &mut path) != 0 || path.is_null() { return; }
        for (left, top, angle) in [
            (x, y, 180.0), (x + width - diameter, y, 270.0),
            (x + width - diameter, y + height - diameter, 0.0),
            (x, y + height - diameter, 90.0),
        ] { GdipAddPathArc(path, left, top, diameter, diameter, angle, 90.0); }
        GdipClosePathFigure(path);
        if color >> 24 != 0 {
            let mut brush = null_mut();
            if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
                GdipFillPath(self.0, brush, path);
                GdipDeleteBrush(brush);
            }
        }
        if let Some((color, weight)) = border {
            let mut pen = null_mut();
            if GdipCreatePen1(color, weight, 2, &mut pen) == 0 && !pen.is_null() { // UnitPixel
                GdipDrawPath(self.0, pen, path);
                GdipDeletePen(pen);
            }
        }
        GdipDeletePath(path);
    } }
}
impl Drop for Graphics {
    fn drop(&mut self) { unsafe { GdipDeleteGraphics(self.0); } }
}

/// Owns GDI+ startup, decoded PNGs, and DPI-specific Segoe UI fonts. Create,
/// paint, and drop it on the UI thread, after all paint callbacks have ended.
/// Its !Send/!Sync marker prevents moving GDI resources to another thread.
pub struct Painter {
    token: usize,
    asset_dir: PathBuf,
    images: HashMap<String, Option<Image>>,
    fonts: HashMap<(u32, i32, bool), HFONT>,
    surfaces: HashMap<usize, Surface>,
    _ui_thread: PhantomData<Rc<()>>,
}

impl Painter {
    /// `asset_dir` is share/cine/icons, or the distribution root containing it.
    /// Missing individual icons fall back to the button's accessible text.
    ///
    /// # Safety
    /// Construct and use on the UI thread; all supplied HWNDs/HDCs must remain
    /// valid for the duration of each call. No GTK initialization occurs.
    pub unsafe fn new(asset_dir: &Path) -> Result<Self, String> { unsafe {
        let nested = asset_dir.join("share/cine/icons");
        let asset_dir = if nested.is_dir() { nested } else { asset_dir.to_path_buf() };
        if !asset_dir.is_dir() {
            return Err(format!("Native icon directory is missing: {}", asset_dir.display()));
        }
        let input = StartupInput { version: 1, debug_event_callback: None,
            suppress_background_thread: 0, suppress_external_codecs: 0 };
        let mut token = 0;
        let status = GdiplusStartup(&mut token, &input, null_mut());
        if status != 0 { return Err(format!("GDI+ initialization failed ({status})")); }
        Ok(Self { token, asset_dir, images: HashMap::new(), fonts: HashMap::new(),
            surfaces: HashMap::new(), _ui_thread: PhantomData })
    } }

    unsafe fn load(&mut self, name: &str, size: i32) -> Option<&Image> { unsafe {
        // Icon keys are asset names, never arbitrary filesystem paths.
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) {
            return None;
        }
        let name = name.strip_suffix(".png").unwrap_or(name);
        let resolution = if size > 32 { 48 } else { 32 };
        let key = format!("{name}-{resolution}");
        if !self.images.contains_key(&key) {
            let mut loaded = None;
            for filename in [format!("{key}.png"), format!("{name}.png")] {
                let path: Vec<u16> = self.asset_dir.join(filename).as_os_str().encode_wide().chain(Some(0)).collect();
                let mut raw = null_mut();
                if GdipLoadImageFromFile(path.as_ptr(), &mut raw) == 0 && !raw.is_null() {
                    let mut width = 0; let mut height = 0;
                    if GdipGetImageWidth(raw, &mut width) == 0 && GdipGetImageHeight(raw, &mut height) == 0 && width > 0 && height > 0 {
                        loaded = Some(Image { raw, width, height });
                        break;
                    }
                    GdipDisposeImage(raw);
                }
            }
            // Cache failures too: paint must not hammer the filesystem.
            self.images.insert(key.clone(), loaded);
        }
        self.images.get(&key).and_then(Option::as_ref)
    } }

    unsafe fn surface(&self, hwnd: HWND) -> Surface { unsafe {
        let property = wide("CineSurface");
        let mut current = hwnd;
        for _ in 0..8 {
            if current.is_null() { break; }
            match GetPropW(current, property.as_ptr()) as usize {
                1 => return Surface::Header, 2 => return Surface::Controls,
                3 => return Surface::Start, 4 => return Surface::Dialog, _ => {},
            }
            if let Some(surface) = self.surfaces.get(&(current as usize)) { return *surface; }
            current = GetParent(current);
        }
        Surface::Controls
    } }

    unsafe fn font(&mut self, dpi: u32, size: i32, bold: bool) -> HFONT { unsafe {
        *self.fonts.entry((dpi, size, bold)).or_insert_with(|| {
            CreateFontW(-((size as i64 * dpi as i64 + 48) / 96) as i32, 0, 0, 0,
                400, 0, 0, 0, DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32, DEFAULT_PITCH as u32,
                wide(if bold { "Segoe UI Semibold" } else { "Segoe UI" }).as_ptr())
        })
    } }

    /// Paint an owner-drawn BUTTON. Use normal control text for its accessible
    /// name even when an icon hides that text visually. `active` is checked/open.
    ///
    /// # Safety
    /// `draw` must come from the current WM_DRAWITEM; its DC is borrowed.
    pub unsafe fn button(&mut self, draw: &DRAWITEMSTRUCT, icon: Option<&str>, active: bool) { unsafe {
        if draw.CtlType != ODT_BUTTON { return; }
        let hwnd = draw.hwndItem;
        let dc = draw.hDC;
        if dc.is_null() { return; }
        let saved = SaveDC(dc);
        if saved == 0 { return; }
        IntersectClipRect(dc, draw.rcItem.left, draw.rcItem.top, draw.rcItem.right, draw.rcItem.bottom);
        let surface = self.surface(hwnd);
        let backing = GetPropW(hwnd, wide("CineBackground").as_ptr()) as usize as u32;
        let background = if backing >> 24 == 255 { backing } else { surface.color() };
        fill(dc, &draw.rcItem, background);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let px = |n: i32| scale(n, dpi);
        let text = window_text(hwnd);
        let label = String::from_utf16_lossy(&text);
        let primary = has_property(hwnd, "CinePrimary") || (surface == Surface::Start &&
            (matches!(label.trim(), "Open…" | "Open..." | "Open" | "Open Files") ||
                matches!(icon, Some("history" | "document-open-recent-symbolic"))));
        let pill = has_property(hwnd, "CinePill") || (surface == Surface::Start && !primary);
        let disabled = draw.itemState & ODS_DISABLED != 0 || IsWindowEnabled(hwnd) == 0;
        let pressed = draw.itemState & ODS_SELECTED != 0;
        let mut cursor = POINT { x: 0, y: 0 };
        let hovered = if GetCursorPos(&mut cursor) != 0 && ScreenToClient(hwnd, &mut cursor) != 0 {
            cursor.x >= draw.rcItem.left && cursor.x < draw.rcItem.right &&
                cursor.y >= draw.rcItem.top && cursor.y < draw.rcItem.bottom
        } else { false } || draw.itemState & ODS_HOTLIGHT != 0;
        let mut face = draw.rcItem;
        inset(&mut face, px(2));
        let radius = if icon.is_some() || primary || pill {
            ((face.bottom - face.top).max(1) / 2) as f32
        } else { px(7) as f32 };
        let color = if primary {
            if disabled { blend(background, FG, 110) }
            else if pressed { 0xffcc_cccc } else if hovered { WHITE } else { FG }
        } else if !disabled && pressed { blend(background, WHITE, 77) }
        else if !disabled && (hovered || active) { blend(background, WHITE, 51) }
        else if pill { blend(background, WHITE, 38) } else { 0 };
        if let Some(graphics) = Graphics::new(dc) {
            let border = if active && !primary { Some((0x40ff_ffff, px(1).max(1) as f32)) } else { None };
            graphics.rounded(&face, radius, color, border);
        }
        let foreground = if primary { 0xff00_0000 } else if disabled { blend(background, FG, 125) }
            else if surface == Surface::Dialog || surface == Surface::Start { FG } else { WHITE };
        let has_image = if let Some(name) = icon {
            let size = px(16).min(face.right - face.left - px(8)).min(face.bottom - face.top - px(8)).max(1);
            let image_rect = RECT {
                left: (face.left + face.right - size) / 2, top: (face.top + face.bottom - size) / 2,
                right: (face.left + face.right - size) / 2 + size,
                bottom: (face.top + face.bottom - size) / 2 + size,
            };
            if primary {
                // White source PNGs use a dark mask for white primary buttons.
                self.masked_icon(dc, &image_rect, name, color, 0xff00_0000)
            } else if disabled {
                self.masked_icon(dc, &image_rect, name, background, foreground)
            } else { self.image(dc, &image_rect, name) }
        } else { false };
        if !has_image {
            self.text(hwnd, dc, &face, &label, 14, true, true, foreground);
        }
        if draw.itemState & ODS_FOCUS != 0 && draw.itemState & ODS_NOFOCUSRECT == 0 {
            // A visible, rounded keyboard cue, drawn inside the control clip.
            let mut focus = face; inset(&mut focus, px(2));
            if let Some(graphics) = Graphics::new(dc) {
                let ring = if primary { 0xff40_4040 } else { FG };
                graphics.rounded(&focus, (radius - px(2) as f32).max(1.0), 0,
                    Some((ring, px(1).max(1) as f32)));
            }
        }
        RestoreDC(dc, saved);
    } }

    /// Process trackbar NM_CUSTOMDRAW. Return None for notifications the caller
    /// should pass to default handling; return Some(result) as the notify result.
    /// Native range, thumb placement, mouse and keyboard behavior stay intact.
    ///
    /// # Safety
    /// `custom` is a valid trackbar NMCUSTOMDRAW pointer for this notification.
    pub unsafe fn slider(&mut self, custom: *mut NMCUSTOMDRAW) -> Option<LRESULT> { unsafe {
        let custom = custom.as_ref()?;
        if custom.hdr.code != NM_CUSTOMDRAW { return None; }
        match custom.dwDrawStage {
            CDDS_PREPAINT => {
                let dc = custom.hdc;
                if dc.is_null() { return None; }
                let hwnd = custom.hdr.hwndFrom;
                let saved = SaveDC(dc);
                if saved == 0 { return None; }
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                fill(dc, &client, self.surface(hwnd).color());
                // Draw the whole native range once and suppress themed ticks,
                // channel and thumb. GETTHUMBRECT tracks drag/keyboard position.
                let mut channel: RECT = std::mem::zeroed();
                let mut thumb: RECT = std::mem::zeroed();
                SendMessageW(hwnd, TBM_GETCHANNELRECT_, 0, (&mut channel as *mut RECT) as isize);
                SendMessageW(hwnd, TBM_GETTHUMBRECT_, 0, (&mut thumb as *mut RECT) as isize);
                let dpi = GetDpiForWindow(hwnd).max(96);
                let px = |n: i32| scale(n, dpi);
                let vertical = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & TBS_VERT != 0;
                let disabled = IsWindowEnabled(hwnd) == 0;
                let foreground = if disabled { 0xff88_8888 } else { WHITE };
                let mut track = channel;
                let center = if vertical { (thumb.top + thumb.bottom) / 2 } else { (thumb.left + thumb.right) / 2 };
                if vertical {
                    // For vertical trackbars the SDK channel RECT has its axes
                    // transposed. The native thumb gives the cross-axis center.
                    let x = (thumb.left + thumb.right) / 2;
                    track = RECT { left: x - px(2), right: x + px(2), top: channel.left, bottom: channel.right };
                } else {
                    let y = (thumb.top + thumb.bottom) / 2;
                    track.top = y - px(2); track.bottom = y + px(2);
                }
                let minimum = SendMessageW(hwnd, TBM_GETRANGEMIN_, 0, 0) as i32;
                let maximum = SendMessageW(hwnd, TBM_GETRANGEMAX_, 0, 0) as i32;
                let position = SendMessageW(hwnd, TBM_GETPOS_, 0, 0) as i32;
                if let Some(graphics) = Graphics::new(dc) {
                    graphics.rounded(&track, px(2) as f32,
                        blend(self.surface(hwnd).color(), WHITE, if disabled { 40 } else { 77 }), None);
                    if maximum > minimum && position > minimum {
                        let mut progress = track;
                        if vertical { progress.bottom = center.clamp(track.top, track.bottom); }
                        else { progress.right = center.clamp(track.left, track.right); }
                        graphics.rounded(&progress, px(2) as f32, foreground, None);
                    }
                    let radius = px(6);
                    let (x, y) = if vertical { ((thumb.left + thumb.right) / 2, center) }
                        else { (center, (thumb.top + thumb.bottom) / 2) };
                    let dot = RECT { left: x - radius, right: x + radius, top: y - radius, bottom: y + radius };
                    graphics.rounded(&dot, radius as f32, foreground, None);
                    let ui_state = SendMessageW(hwnd, WM_QUERYUISTATE, 0, 0) as u32;
                    if GetFocus() == hwnd && ui_state & UISF_HIDEFOCUS == 0 {
                        let mut ring = dot;
                        inset(&mut ring, -px(3));
                        graphics.rounded(&ring, (radius + px(3)) as f32, 0,
                            Some((FG, px(1).max(1) as f32)));
                    }
                }
                RestoreDC(dc, saved);
                Some(CDRF_SKIPDEFAULT as LRESULT)
            }
            _ => None,
        }
    } }

    /// Paint only this HWND's UI surface; never pass the D3D11 video HWND.
    /// `rect` is the invalidated client rectangle, not a window/screen rectangle.
    ///
    /// # Safety
    /// `hwnd` and `hdc` must be valid for this paint callback.
    pub unsafe fn background(&mut self, hwnd: HWND, hdc: HDC, rect: &RECT, kind: Surface) { unsafe {
        self.surfaces.insert(hwnd as usize, kind);
        fill(hdc, rect, kind.color());
    } }

    /// Paint an existing PNG, preserving its aspect ratio, centered in `rect`.
    /// Returns false when the asset cannot be loaded (no icon glyph substitute).
    ///
    /// # Safety
    /// `hdc` must be valid for drawing and `rect` must use its coordinate space.
    pub unsafe fn image(&mut self, hdc: HDC, rect: &RECT, name: &str) -> bool { unsafe {
        let size = (rect.right - rect.left).max(rect.bottom - rect.top);
        let Some(image) = self.load(name, size) else { return false; };
        let Some(graphics) = Graphics::new(hdc) else { return false; };
        let fit = ((rect.right - rect.left) as f64 / image.width as f64)
            .min((rect.bottom - rect.top) as f64 / image.height as f64);
        if fit <= 0.0 { return false; }
        let width = (image.width as f64 * fit).round() as i32;
        let height = (image.height as f64 * fit).round() as i32;
        GdipDrawImageRectI(graphics.0, image.raw, (rect.left + rect.right - width) / 2,
            (rect.top + rect.bottom - height) / 2, width, height) == 0
    } }

    // White masks can be tinted on an opaque background without requiring a
    // GDI+ image-attributes binding. Composite on black in a compatible bitmap,
    // then use the resulting luminance as coverage for the requested tint.
    unsafe fn masked_icon(&mut self, dc: HDC, rect: &RECT, name: &str, background: u32, tint: u32) -> bool { unsafe {
        let width = rect.right - rect.left; let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 { return false; }
        let memory = CreateCompatibleDC(dc);
        if memory.is_null() { return false; }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width; info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1; info.bmiHeader.biBitCount = 32; info.bmiHeader.biCompression = BI_RGB;
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        if bitmap.is_null() || pixels.is_null() {
            if !bitmap.is_null() { DeleteObject(bitmap); }
            DeleteDC(memory); return false;
        }
        let previous = SelectObject(memory, bitmap);
        let local = RECT { left: 0, top: 0, right: width, bottom: height };
        fill(memory, &local, 0xff00_0000);
        let painted = self.image(memory, &local, name);
        if painted {
            GdiFlush();
            let data = std::slice::from_raw_parts_mut(pixels as *mut u32, (width * height) as usize);
            for pixel in data {
                let alpha = (*pixel & 0xff) as u32;
                *pixel = blend(background, tint, alpha) & 0x00ff_ffff;
            }
            BitBlt(dc, rect.left, rect.top, width, height, memory, 0, 0, SRCCOPY);
        }
        SelectObject(memory, previous); DeleteObject(bitmap); DeleteDC(memory);
        painted
    } }

    /// Draw a single line using DPI-scaled Segoe UI, clipping/ellipsizing long
    /// translated text. `color` is 0xAARRGGBB; alpha is ignored by GDI text.
    ///
    /// # Safety
    /// `hwnd`/`hdc` must be live UI handles for the current paint callback.
    pub unsafe fn text(&mut self, hwnd: HWND, hdc: HDC, rect: &RECT, value: &str,
        size: i32, bold: bool, centered: bool, color: u32) { unsafe {
        if value.is_empty() { return; }
        let saved = SaveDC(hdc);
        if saved == 0 { return; }
        let font = self.font(GetDpiForWindow(hwnd).max(96), size, bold);
        if !font.is_null() { SelectObject(hdc, font); }
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, colorref(color));
        let mut bounds = *rect;
        let text: Vec<u16> = value.encode_utf16().collect();
        DrawTextW(hdc, text.as_ptr(), text.len() as i32, &mut bounds,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX |
                if centered { DT_CENTER } else { DT_LEFT });
        RestoreDC(hdc, saved);
    } }
}

impl Drop for Painter {
    fn drop(&mut self) { unsafe {
        // Dispose images before shutting down the GDI+ instance that owns them.
        self.images.clear();
        for (_, font) in self.fonts.drain() { if !font.is_null() { DeleteObject(font); } }
        GdiplusShutdown(self.token);
    } }
}

fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain(Some(0)).collect() }
fn scale(value: i32, dpi: u32) -> i32 { (value as i64 * dpi as i64 / 96) as i32 }
fn inset(rect: &mut RECT, amount: i32) {
    rect.left += amount; rect.top += amount; rect.right -= amount; rect.bottom -= amount;
}
fn colorref(argb: u32) -> u32 { ((argb >> 16) & 0xff) | (argb & 0xff00) | ((argb & 0xff) << 16) }
fn blend(background: u32, foreground: u32, alpha: u32) -> u32 {
    let component = |shift: u32| -> u32 { (((background >> shift) & 255u32) * (255u32 - alpha) +
        ((foreground >> shift) & 255u32) * alpha + 127u32) / 255u32 };
    0xff00_0000 | (component(16) << 16) | (component(8) << 8) | component(0)
}
unsafe fn fill(dc: HDC, rect: &RECT, color: u32) { unsafe {
    if dc.is_null() { return; }
    let brush = CreateSolidBrush(colorref(color));
    if !brush.is_null() { FillRect(dc, rect, brush); DeleteObject(brush); }
} }
unsafe fn has_property(hwnd: HWND, name: &str) -> bool { unsafe { !GetPropW(hwnd, wide(name).as_ptr()).is_null() } }
unsafe fn window_text(hwnd: HWND) -> Vec<u16> { unsafe {
    let length = GetWindowTextLengthW(hwnd).max(0).min(32767);
    let mut text = vec![0; length as usize + 1];
    let copied = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
    text.truncate(copied.max(0) as usize); text
} }
