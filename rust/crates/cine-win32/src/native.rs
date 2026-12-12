use async_channel::Receiver;
use cine_mpv::{Event, Player};
use std::{cell::RefCell, ffi::c_void, fs::OpenOptions, io::Write, mem::{size_of, zeroed}, path::PathBuf, ptr::{null, null_mut}, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, Controls::Dialogs::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const TIMER: usize = 1;
const OPEN: usize = 101;
const PLAY: usize = 102;
const SEEK: usize = 103;
const VOLUME: usize = 104;
const FULL: usize = 105;
const TIMES: usize = 106;
const STATUS: usize = 107;
const TEST: usize = 108;
const SEEK_RANGE: usize = 10_000;
// TBM_GETPOS equals WM_USER; windows-sys does not emit this SDK alias.
const TBM_GETPOS: u32 = WM_USER;

unsafe extern "C" { fn setlocale(category: i32, locale: *const i8) -> *mut i8; }
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

struct Args { media: Vec<String>, log: PathBuf, smoke: bool, exit_after: Option<u64> }
fn args() -> Result<Args, String> {
    let mut a = Args { media: Vec::new(), log: std::env::temp_dir().join("cine-native-experiment.log"), smoke: false, exit_after: None };
    let mut it = std::env::args().skip(1);
    while let Some(s) = it.next() {
        match s.as_str() {
            "--smoke-test" => a.smoke = true,
            "--log" => a.log = PathBuf::from(it.next().ok_or("--log requires a path")?),
            "--exit-after" => a.exit_after = Some(it.next().ok_or("--exit-after requires seconds")?.parse().map_err(|_| "invalid --exit-after")?),
            _ if s.starts_with("--") => return Err(format!("Unknown option: {s}")),
            _ => a.media.push(s),
        }
    }
    Ok(a)
}
fn log(path: &PathBuf, s: &str) {
    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) { let _ = writeln!(f, "{s}"); }
}

struct App {
    owner: *const RefCell<App>,
    hwnd: HWND, host: HWND, overlay: HWND, controls: Vec<(usize, HWND)>, font: HFONT, brush: HBRUSH,
    player: Option<Player>, events: Option<Receiver<Event>>, args: Args,
    started: Instant, closing: bool, exit_code: i32, loaded: bool, paused: bool,
    position: f64, duration: f64, volume: f64, dragging: bool, resume_after_seek: bool,
    fullscreen: bool, placement: WINDOWPLACEMENT, previous_style: u32,
    last_pointer: POINT, last_motion: Instant, overlay_visible: bool, last_report: Instant,
    desired_pause: Option<bool>,
}
impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            if !self.font.is_null() { DeleteObject(self.font); }
            if !self.brush.is_null() { DeleteObject(self.brush); }
        }
    }
}
impl App {
    fn new(args: Args) -> Self {
        Self { owner: null(), hwnd: null_mut(), host: null_mut(), overlay: null_mut(), controls: Vec::new(), font: null_mut(), brush: null_mut(),
            player: None, events: None, args, started: Instant::now(), closing: false, exit_code: 0, loaded: false, paused: false,
            position: 0.0, duration: 0.0, volume: 100.0, dragging: false, resume_after_seek: false,
            fullscreen: false, placement: unsafe { zeroed() }, previous_style: 0,
            last_pointer: POINT { x: i32::MIN, y: i32::MIN }, last_motion: Instant::now(), overlay_visible: true, last_report: Instant::now(), desired_pause: None }
    }
    unsafe fn control(&mut self, class: &str, title: &str, id: usize, style: u32) -> Result<HWND, String> {
        let h = unsafe { CreateWindowExW(0, wide(class).as_ptr(), wide(title).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
            0, 0, 10, 10, self.overlay, id as HMENU, GetModuleHandleW(null()), null()) };
        if h.is_null() { return Err(format!("Cannot create control {id}: {}", unsafe { GetLastError() })); }
        unsafe { SendMessageW(h, WM_SETFONT, self.font as usize, 1); }
        self.controls.push((id, h)); Ok(h)
    }
    fn item(&self, id: usize) -> HWND { self.controls.iter().find(|(n, _)| *n == id).map(|(_, h)| *h).unwrap_or(null_mut()) }
    unsafe fn initialize(&mut self) -> Result<(), String> {
        self.brush = unsafe { CreateSolidBrush(0x001c1c1c) };
        self.font = unsafe { CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, DEFAULT_PITCH as u32, wide("Segoe UI").as_ptr()) };
        self.host = unsafe { CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0, 0, 900, 600, self.hwnd, null_mut(), GetModuleHandleW(null()), null()) };
        if self.host.is_null() { return Err("Cannot create video host".into()); }
        self.overlay = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, wide("CineNativeControls").as_ptr(), null(),
            WS_POPUP | WS_CLIPCHILDREN, 0, 0, 900, 100, self.hwnd, null_mut(), GetModuleHandleW(null()), self.owner as *const c_void) };
        if self.overlay.is_null() { return Err("Cannot create controls overlay".into()); }
        unsafe { SetLayeredWindowAttributes(self.overlay, 0, 238, LWA_ALPHA); }
        unsafe {
            self.control("BUTTON", "Open…", OPEN, BS_PUSHBUTTON as u32)?;
            self.control("BUTTON", "Pause", PLAY, BS_PUSHBUTTON as u32)?;
            self.control("msctls_trackbar32", "Seek", SEEK, TBS_HORZ | TBS_NOTICKS)?;
            self.control("msctls_trackbar32", "Volume", VOLUME, TBS_HORZ | TBS_NOTICKS)?;
            self.control("BUTTON", "Fullscreen", FULL, BS_PUSHBUTTON as u32)?;
            self.control("STATIC", "0:00 / 0:00", TIMES, 0)?;
            self.control("STATIC", "Open a video or drop files here", STATUS, 0)?;
            self.control("STATIC", "", TEST, 0)?;
            SendMessageW(self.item(SEEK), TBM_SETRANGEMAX, 0, SEEK_RANGE as isize);
            SendMessageW(self.item(VOLUME), TBM_SETRANGEMAX, 0, 150);
            SendMessageW(self.item(VOLUME), TBM_SETPOS, 1, 100);
            SetWindowSubclass(self.item(SEEK), Some(control_proc), 1, self.owner as usize);
            for (id, h) in &self.controls { if *id != SEEK { SetWindowSubclass(*h, Some(control_proc), 1, self.owner as usize); } }
            DragAcceptFiles(self.hwnd, 1);
            self.layout();
            if setlocale(4, b"C\0".as_ptr().cast()).is_null() { return Err("Cannot set numeric locale".into()); }
        }
        let mut options: Vec<(String, String)> = [
            ("config", "no"), ("terminal", "no"), ("input-default-bindings", "no"), ("keep-open", "yes"),
            ("hwdec", "auto"), ("demuxer-max-bytes", "33554432"), ("demuxer-max-back-bytes", "16777216"),
            ("video-timing-offset", "0"), ("auto-window-resize", "no"), ("autocreate-playlist", "no"),
            ("save-watch-history", "no"), ("save-position-on-quit", "no"), ("osd-bar", "no"),
        ].into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        options.push(("vd-lavc-threads".into(), std::thread::available_parallelism().map(|n| n.get().min(8)).unwrap_or(4).to_string()));
        let mpv_log = self.args.log.with_extension("mpv.log");
        options.push(("log-file".into(), mpv_log.to_string_lossy().into_owned()));
        let (player, events) = unsafe { Player::new_native_window(options, self.host as isize) }?;
        self.player = Some(player); self.events = Some(events);
        self.open_files(self.args.media.clone());
        unsafe { SetTimer(self.hwnd, TIMER, 50, None); ShowWindow(self.overlay, SW_SHOWNOACTIVATE); }
        log(&self.args.log, "native ready: Win32 controls + mpv D3D11; isolated experiment");
        Ok(())
    }
    fn command(&self, argv: &[&str]) { if !self.closing { if let Some(p) = &self.player { p.command(argv); } } }
    fn set(&self, name: &str, value: &str) { if !self.closing { if let Some(p) = &self.player { p.set(name, value); } } }
    fn pause_to(&mut self, paused: bool) { self.desired_pause = Some(paused); self.set("pause", if paused { "yes" } else { "no" }); }
    fn toggle_pause(&mut self) { self.pause_to(!self.desired_pause.unwrap_or(self.paused)); }
    fn open_files(&mut self, paths: Vec<String>) {
        for (i, path) in paths.iter().enumerate() { self.command(&["loadfile", path, if i == 0 { "replace" } else { "append" }]); }
        if !paths.is_empty() { self.pause_to(false); self.last_motion = Instant::now(); }
    }
    unsafe fn layout(&self) {
        let mut r: RECT = unsafe { zeroed() }; unsafe { GetClientRect(self.hwnd, &mut r); }
        let width = r.right.max(1); let height = r.bottom.max(1);
        unsafe { MoveWindow(self.host, 0, 0, width, height, 1); }
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32;
        let px = |n: i32| n * dpi / 96;
        let panel_h = px(112);
        let mut origin = POINT { x: 0, y: height - panel_h }; unsafe { ClientToScreen(self.hwnd, &mut origin); }
        unsafe { SetWindowPos(self.overlay, HWND_TOP, origin.x, origin.y, width, panel_h, SWP_NOACTIVATE); }
        let place = |id: usize, x: i32, y: i32, w: i32, h: i32| unsafe { MoveWindow(self.item(id), x, y, w.max(1), h, 1); };
        let m = px(16); let gap = px(8); let bh = px(30);
        place(SEEK, m, px(6), width - m * 2, px(26));
        place(OPEN, m, px(40), px(80), bh);
        place(PLAY, m + px(80) + gap, px(40), px(76), bh);
        place(TIMES, m + px(80 + 76) + gap * 2, px(47), px(160), px(22));
        place(FULL, width - m - px(104), px(40), px(104), bh);
        place(VOLUME, width - m - px(104 + 130) - gap, px(42), px(130), px(26));
        place(STATUS, m, px(82), width - m * 2, px(22));
        unsafe { InvalidateRect(self.overlay, null(), 0); }
    }
    unsafe fn dialog(&mut self) {
        let mut buffer = vec![0u16; 32768]; let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
        let filter: Vec<u16> = "Media files\0*.mp4;*.mkv;*.webm;*.avi;*.mov;*.mp3;*.flac;*.m3u;*.m3u8\0All files\0*.*\0\0".encode_utf16().collect();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32; ofn.hwndOwner = self.hwnd;
        ofn.lpstrFilter = filter.as_ptr(); ofn.lpstrFile = buffer.as_mut_ptr(); ofn.nMaxFile = buffer.len() as u32;
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR;
        if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
            let end = buffer.iter().position(|&v| v == 0).unwrap_or(buffer.len()); self.open_files(vec![String::from_utf16_lossy(&buffer[..end])]);
        }
        self.last_motion = Instant::now();
    }
    unsafe fn toggle_fullscreen(&mut self) {
        if !self.fullscreen {
            self.previous_style = unsafe { GetWindowLongPtrW(self.hwnd, GWL_STYLE) } as u32;
            self.placement.length = size_of::<WINDOWPLACEMENT>() as u32;
            unsafe { GetWindowPlacement(self.hwnd, &mut self.placement); }
            let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut info: MONITORINFO = unsafe { zeroed() }; info.cbSize = size_of::<MONITORINFO>() as u32;
            if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
                unsafe { SetWindowLongPtrW(self.hwnd, GWL_STYLE, (self.previous_style & !WS_OVERLAPPEDWINDOW) as isize);
                    SetWindowPos(self.hwnd, null_mut(), info.rcMonitor.left, info.rcMonitor.top, info.rcMonitor.right - info.rcMonitor.left,
                        info.rcMonitor.bottom - info.rcMonitor.top, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE); }
                self.fullscreen = true;
            }
        } else {
            unsafe { SetWindowLongPtrW(self.hwnd, GWL_STYLE, self.previous_style as isize); SetWindowPlacement(self.hwnd, &self.placement);
                SetWindowPos(self.hwnd, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
            self.fullscreen = false;
        }
        self.last_motion = Instant::now(); unsafe { self.layout(); }
    }
    unsafe fn key(&mut self, key: usize) {
        match key as u16 {
            VK_SPACE => self.toggle_pause(),
            VK_LEFT => self.command(&["seek", "-5", "relative"]),
            VK_RIGHT => self.command(&["seek", "5", "relative"]),
            VK_UP => self.command(&["add", "volume", "5"]),
            VK_DOWN => self.command(&["add", "volume", "-5"]),
            VK_F11 => unsafe { self.toggle_fullscreen(); },
            VK_ESCAPE if self.fullscreen => unsafe { self.toggle_fullscreen(); },
            0x4f if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => unsafe { self.dialog(); },
            _ => {}
        }
        self.last_motion = Instant::now();
    }
    fn begin_close(&mut self) {
        if !self.closing { self.closing = true; log(&self.args.log, "shutdown requested"); if let Some(p) = &self.player { p.shutdown(); } }
    }
    unsafe fn tick(&mut self) {
        for _ in 0..256 {
            let event = self.events.as_ref().map(|r| r.try_recv());
            match event {
                Some(Ok(Event::Property { name, value })) => match name.as_str() {
                    "time-pos" => self.position = value.as_f64().unwrap_or(0.0),
                    "duration" => self.duration = value.as_f64().unwrap_or(0.0),
                    "pause" => { self.paused = value.as_bool().unwrap_or(false); if self.desired_pause == Some(self.paused) { self.desired_pause = None; } unsafe { SetWindowTextW(self.item(PLAY), wide(if self.paused { "Play" } else { "Pause" }).as_ptr()); } },
                    "volume" => { self.volume = value.as_f64().unwrap_or(100.0); unsafe { SendMessageW(self.item(VOLUME), TBM_SETPOS, 1, self.volume as isize); } },
                    "media-title" => if let Some(s) = value.as_str() { unsafe { SetWindowTextW(self.hwnd, wide(&format!("{s} — Cine Native Experiment")).as_ptr()); } },
                    "hwdec-current" => { let s = value.as_str().unwrap_or("no"); log(&self.args.log, &format!("hwdec={s}")); unsafe { SetWindowTextW(self.item(STATUS), wide(&format!("Hardware decoding: {s}")).as_ptr()); } },
                    _ => {}
                },
                Some(Ok(Event::FileLoaded)) => { self.loaded = true; log(&self.args.log, "file loaded"); },
                Some(Ok(Event::Error(s))) => { log(&self.args.log, &format!("ERROR {s}")); unsafe { SetWindowTextW(self.item(STATUS), wide(&s).as_ptr()); } if self.args.smoke { self.exit_code = 1; } },
                Some(Ok(Event::Log(s))) => log(&self.args.log, &s),
                Some(Ok(Event::Shutdown)) => self.begin_close(),
                Some(Err(async_channel::TryRecvError::Closed)) => {
                    self.player.take(); self.events.take();
                    if self.args.smoke { log(&self.args.log, "native smoke complete"); }
                    log(&self.args.log, "native shutdown complete");
                    unsafe { DestroyWindow(self.overlay); DestroyWindow(self.hwnd); PostQuitMessage(self.exit_code); } return;
                },
                _ => break,
            }
        }
        if self.closing { if self.events.is_none() { unsafe { DestroyWindow(self.overlay); DestroyWindow(self.hwnd); PostQuitMessage(self.exit_code); } } return; }
        if unsafe { IsIconic(self.hwnd) } != 0 { return; }
        if !self.dragging && self.duration > 0.0 { unsafe { SendMessageW(self.item(SEEK), TBM_SETPOS, 1, (self.position / self.duration * SEEK_RANGE as f64) as isize); } }
        let times = format!("{} / {}", cine_core::format_time(self.position), cine_core::format_time(self.duration));
        unsafe { SetWindowTextW(self.item(TIMES), wide(&times).as_ptr()); }
        if self.last_report.elapsed() >= Duration::from_secs(2) { log(&self.args.log, &format!("playback time={:.3} duration={:.3} loaded={} paused={}", self.position, self.duration, self.loaded, self.paused)); self.last_report = Instant::now(); }
        let mut pointer: POINT = unsafe { zeroed() }; unsafe { GetCursorPos(&mut pointer); }
        if pointer.x != self.last_pointer.x || pointer.y != self.last_pointer.y { self.last_motion = Instant::now(); self.last_pointer = pointer; }
        let mut bounds: RECT = unsafe { zeroed() }; unsafe { GetWindowRect(self.overlay, &mut bounds); }
        let over_controls = pointer.x >= bounds.left && pointer.x < bounds.right && pointer.y >= bounds.top && pointer.y < bounds.bottom;
        let visible = !self.loaded || self.paused || self.dragging || over_controls || self.last_motion.elapsed() < Duration::from_secs(3);
        if visible != self.overlay_visible { self.overlay_visible = visible; unsafe { ShowWindow(self.overlay, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }); } }
        if (self.args.smoke && self.started.elapsed() >= Duration::from_secs(2)) || self.args.exit_after.is_some_and(|s| self.started.elapsed().as_secs() >= s) { self.begin_close(); }
    }
}

unsafe extern "system" fn control_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, data: usize) -> LRESULT {
    let owner = unsafe { &*(data as *const RefCell<App>) };
    let Ok(mut app) = owner.try_borrow_mut() else { return unsafe { DefSubclassProc(h, msg, wp, lp) }; };
    if msg == WM_KEYDOWN && [VK_SPACE, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_F11, VK_ESCAPE].contains(&(wp as u16)) {
        // Arrow keys on trackbars retain standard native keyboard interaction.
        let slider = h == app.item(SEEK) || h == app.item(VOLUME);
        if !slider || ![VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].contains(&(wp as u16)) { unsafe { PostMessageW(app.hwnd, WM_APP + 1, wp, 0); } return 0; }
    }
    if h == app.item(SEEK) && msg == WM_LBUTTONDOWN { app.dragging = true; app.resume_after_seek = !app.desired_pause.unwrap_or(app.paused); app.pause_to(true); }
    drop(app);
    let result = unsafe { DefSubclassProc(h, msg, wp, lp) };
    let Ok(mut app) = owner.try_borrow_mut() else { return result; };
    if h == app.item(SEEK) && (msg == WM_LBUTTONUP || msg == WM_CAPTURECHANGED) && app.dragging {
        let value = unsafe { SendMessageW(h, TBM_GETPOS, 0, 0) } as f64;
        app.command(&["seek", &(value / SEEK_RANGE as f64 * app.duration).to_string(), "absolute+exact"]);
        app.dragging = false; let restore = !app.resume_after_seek; app.pause_to(restore);
    }
    result
}

unsafe extern "system" fn window_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lp as *const CREATESTRUCTW) }; unsafe { SetWindowLongPtrW(h, GWLP_USERDATA, cs.lpCreateParams as isize); }
    }
    let p = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *const RefCell<App>;
    if p.is_null() { return unsafe { DefWindowProcW(h, msg, wp, lp) }; }
    let owner = unsafe { &*p };
    let Ok(mut app) = owner.try_borrow_mut() else {
        // Win32 dispatches synchronously inside layout/control calls. Never
        // create an aliased &mut App or recursively mutate in-progress state.
        if msg == WM_CLOSE { unsafe { PostMessageW(h, WM_CLOSE, 0, 0); } return 0; }
        if msg == WM_SIZE || msg == WM_MOVE { unsafe { PostMessageW(h, WM_APP + 2, 0, 0); } return 0; }
        if msg == WM_KEYDOWN { unsafe { PostMessageW(h, WM_APP + 1, wp, 0); } return 0; }
        return unsafe { DefWindowProcW(h, msg, wp, lp) };
    };
    let main = h == app.hwnd;
    match msg {
        WM_CLOSE => { app.begin_close(); 0 },
        WM_DESTROY if main => { unsafe { PostQuitMessage(app.exit_code); } 0 },
        WM_ERASEBKGND => 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => { unsafe { SetTextColor(wp as HDC, 0x00f0f0f0); SetBkColor(wp as HDC, 0x001c1c1c); } app.brush as isize },
        WM_PAINT if !main => { let mut paint: PAINTSTRUCT = unsafe { zeroed() }; let dc = unsafe { BeginPaint(h, &mut paint) }; unsafe { FillRect(dc, &paint.rcPaint, app.brush); EndPaint(h, &paint); } 0 },
        WM_SIZE if main => { if wp == SIZE_MINIMIZED as usize { app.overlay_visible = false; unsafe { ShowWindow(app.overlay, SW_HIDE); } } else if !app.host.is_null() { app.overlay_visible = true; unsafe { app.layout(); ShowWindow(app.overlay, SW_SHOWNOACTIVATE); } } 0 },
        WM_MOVE if main && !app.host.is_null() => { unsafe { app.layout(); } 0 },
        WM_DPICHANGED if main => { let r = unsafe { &*(lp as *const RECT) }; unsafe { SetWindowPos(h, null_mut(), r.left, r.top, r.right-r.left, r.bottom-r.top, SWP_NOZORDER | SWP_NOACTIVATE); app.layout(); } 0 },
        WM_GETMINMAXINFO if main => { let m = unsafe { &mut *(lp as *mut MINMAXINFO) }; m.ptMinTrackSize = POINT { x: 680, y: 320 }; 0 },
        WM_TIMER if main && wp == TIMER => { unsafe { app.tick(); } 0 },
        WM_KEYDOWN => { unsafe { PostMessageW(app.hwnd, WM_APP + 1, wp, 0); } 0 },
        x if x == WM_APP + 1 => { unsafe { app.key(wp); } 0 },
        x if x == WM_APP + 2 => { if main && !app.host.is_null() { if unsafe { IsIconic(h) } != 0 { app.overlay_visible = false; unsafe { ShowWindow(app.overlay, SW_HIDE); } } else { app.overlay_visible = true; unsafe { app.layout(); ShowWindow(app.overlay, SW_SHOWNOACTIVATE); } } } 0 },
        WM_COMMAND => { match wp & 0xffff { OPEN => unsafe { app.dialog(); }, PLAY => app.toggle_pause(), FULL => unsafe { app.toggle_fullscreen(); }, _ => {} } 0 },
        WM_HSCROLL => {
            let slider = lp as HWND;
            if slider == app.item(VOLUME) { app.set("volume", &unsafe { SendMessageW(slider, TBM_GETPOS, 0, 0) }.to_string()); }
            else if slider == app.item(SEEK) && !app.dragging { app.command(&["seek", &(unsafe { SendMessageW(slider, TBM_GETPOS, 0, 0) } as f64 / SEEK_RANGE as f64 * app.duration).to_string(), "absolute+exact"]); }
            0
        },
        WM_DROPFILES if main => {
            let drop = wp as HDROP; let count = unsafe { DragQueryFileW(drop, u32::MAX, null_mut(), 0) }; let mut files = Vec::new();
            for i in 0..count { let len = unsafe { DragQueryFileW(drop, i, null_mut(), 0) }; let mut buf = vec![0; len as usize+1]; unsafe { DragQueryFileW(drop, i, buf.as_mut_ptr(), len+1); } files.push(String::from_utf16_lossy(&buf[..len as usize])); }
            unsafe { DragFinish(drop); } app.open_files(files); 0
        },
        _ => { drop(app); unsafe { DefWindowProcW(h, msg, wp, lp) } },
    }
}

pub fn run() -> i32 {
    let args = match args() { Ok(a) => a, Err(e) => { unsafe { MessageBoxW(null_mut(), wide(&e).as_ptr(), wide("Cine Native Experiment").as_ptr(), MB_ICONERROR); } return 1; } };
    let app = Box::new(RefCell::new(App::new(args)));
    let owner: *const RefCell<App> = &*app;
    app.borrow_mut().owner = owner;
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let init = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES };
        InitCommonControlsEx(&init);
        let instance = GetModuleHandleW(null());
        for name in ["CineNativeMain", "CineNativeControls"] {
            let class = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(window_proc),
                hInstance: instance, hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
                lpszClassName: null(), ..zeroed() };
            // Class registration copies the class name before this temporary dies.
            let name_wide = wide(name); let class = WNDCLASSEXW { lpszClassName: name_wide.as_ptr(), ..class };
            if RegisterClassExW(&class) == 0 { log(&app.borrow().args.log, "ERROR register window class"); return 1; }
        }
        let hwnd = CreateWindowExW(0, wide("CineNativeMain").as_ptr(), wide("Cine Native Experiment").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 900, 600, null_mut(), null_mut(), instance, owner as *const c_void);
        if hwnd.is_null() { log(&app.borrow().args.log, "ERROR create main window"); return 1; }
        app.borrow_mut().hwnd = hwnd;
        let initialized = app.borrow_mut().initialize();
        if let Err(e) = initialized { log(&app.borrow().args.log, &format!("ERROR startup: {e}")); if !app.borrow().args.smoke { MessageBoxW(hwnd, wide(&e).as_ptr(), wide("Cine Native Experiment").as_ptr(), MB_ICONERROR); } DestroyWindow(app.borrow().overlay); DestroyWindow(hwnd); return 1; }
        ShowWindow(hwnd, SW_SHOW); UpdateWindow(hwnd);
        let mut msg: MSG = zeroed();
        loop { let rc = GetMessageW(&mut msg, null_mut(), 0, 0); if rc == 0 { break; } if rc < 0 { app.borrow_mut().exit_code = 1; break; }
            let (overlay, seek, volume) = { let a = app.borrow(); (a.overlay, a.item(SEEK), a.item(VOLUME)) };
            if msg.message == WM_KEYDOWN {
                let k = msg.wParam as u16;
                let arrow_slider = (msg.hwnd == seek || msg.hwnd == volume) && [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].contains(&k);
                if !arrow_slider && ([VK_SPACE, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_F11, VK_ESCAPE].contains(&k) || (k == 0x4f && GetKeyState(VK_CONTROL as i32) < 0)) {
                    app.borrow_mut().key(msg.wParam); continue;
                }
            }
            if IsDialogMessageW(overlay, &msg) == 0 { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
    }
    let code = app.borrow().exit_code;
    code
}
