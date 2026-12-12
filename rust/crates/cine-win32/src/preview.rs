//! A small native D3D11 player for local-file seek thumbnails.
//!
//! All methods, including Drop, must run on the thread that owns `owner`. Keep
//! that owner alive, call `tick` every 50 ms, and call `close` before shutting
//! down the main player. Continue pumping messages/ticking until `is_closed`.
//! Coordinates passed to `request` are screen pixels at the popup's top left;
//! the video area itself is 240 x 135 logical pixels at the owner's current DPI.

use async_channel::{Receiver, TryRecvError};
use cine_mpv::{Event, Player};
use std::{
    marker::PhantomData,
    path::Path,
    ptr::{null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND},
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
// WinUser.h STATIC style, not exposed by this windows-sys feature set.
const SS_BLACKRECT: u32 = 4;
const EVENT_BUDGET: usize = 512;

struct Request {
    path: String,
    seconds: f64,
}

/// An owned, nonactivating popup and its second, paused, silent mpv core.
///
/// Idle teardown is reversible: the next request recreates both resources once
/// the old worker has completely terminated. `close` is permanent and idempotent.
/// This type deliberately cannot move to another thread or be shared across threads.
pub struct Preview {
    owner: HWND,
    host: HWND,
    player: Option<Player>,
    events: Option<Receiver<Event>>,
    pending: Option<Request>,
    path: Option<String>,
    ready: bool,
    seeking: bool,
    stopping: bool,
    closing: bool,
    hidden_since: Option<Instant>,
    x: i32,
    y: i32,
    _ui_thread: PhantomData<Rc<()>>,
}

impl Preview {
    /// Create a hidden popup and initialize native mpv output on its worker.
    /// The application must have configured the C numeric locale for libmpv.
    ///
    /// # Safety
    /// `owner` must be a live HWND owned by the calling thread, and must remain
    /// alive until `close` followed by `is_closed`, or until this value is dropped.
    pub unsafe fn new(owner: HWND) -> Result<Self, String> {
        if owner.is_null() || unsafe { IsWindow(owner) } == 0 {
            return Err("Thumbnail owner HWND is not a live window".into());
        }
        let mut preview = Self {
            owner,
            host: null_mut(),
            player: None,
            events: None,
            pending: None,
            path: None,
            ready: false,
            seeking: false,
            stopping: false,
            closing: false,
            hidden_since: Some(Instant::now()),
            x: 0,
            y: 0,
            _ui_thread: PhantomData,
        };
        preview.start()?;
        Ok(preview)
    }

    /// Retain only the latest hover request. Remote URLs, missing files and
    /// nonfinite times dismiss the popup. Negative times seek to the beginning.
    /// Actual loads/seeks are submitted by `tick`, after queued events are drained.
    pub fn request(&mut self, path: &str, seconds: f64, x: i32, y: i32) {
        if self.closing {
            return;
        }
        if !seconds.is_finite()
            || path.contains('\0')
            || !cine_core::is_local_path(path)
            || !Path::new(path).is_file()
        {
            self.hide();
            return;
        }
        // An absolute filename also prevents mpv interpreting relative names
        // such as "-" as an input protocol instead of an ordinary local file.
        let path = if Path::new(path).is_absolute() {
            path.to_owned()
        } else {
            match std::env::current_dir() {
                Ok(directory) => directory.join(path).to_string_lossy().into_owned(),
                Err(_) => {
                    self.hide();
                    return;
                }
            }
        };
        self.pending = Some(Request { path, seconds: seconds.max(0.0) });
        self.x = x;
        self.y = y;
        self.hidden_since = None;
        // Never reuse a host that still belongs to a terminating core.
        if !self.stopping && !self.host.is_null() {
            self.show();
        }
    }

    /// Dismiss immediately; repeated hides do not extend the ten-second timeout.
    pub fn hide(&mut self) {
        self.pending = None;
        self.hidden_since.get_or_insert_with(Instant::now);
        if !self.host.is_null() {
            unsafe { ShowWindow(self.host, SW_HIDE); }
        }
    }

    /// Drain worker events, retire idle resources and submit at most one latest
    /// load or seek. Call on the UI thread every 50 ms, including during close.
    pub fn tick(&mut self) {
        if !self.stopping
            && self.hidden_since.is_some_and(|time| time.elapsed() >= IDLE_TIMEOUT)
        {
            self.stop();
        }

        // Dispatch only after the entire backlog is drained. In particular, an
        // old seeking=false in that backlog must not acknowledge a new seek.
        let mut drained = self.events.is_none();
        for _ in 0..EVENT_BUDGET {
            let Some(events) = self.events.as_ref() else { break };
            match events.try_recv() {
                Ok(Event::StartFile { .. }) => {}
                Ok(Event::LoadedMedia { .. }) => {}
                Ok(Event::Shutdown) => self.stop(),
                Ok(Event::FileLoaded) if !self.stopping => {
                    self.ready = true;
                    self.seeking = false;
                }
                Ok(Event::Property { name, value }) if !self.stopping && name == "seeking" => {
                    if value.as_bool() == Some(false) {
                        self.seeking = false;
                    }
                }
                Ok(Event::Error(error)) if !self.stopping => {
                    eprintln!("Thumbnail: {error}");
                    if error.starts_with("command seek:") {
                        self.seeking = false;
                    } else if error.starts_with("command loadfile:") || error.starts_with("playback:") {
                        // Failed loads need not produce FileLoaded. Clear the
                        // failed request so it cannot be retried on every tick.
                        self.ready = false;
                        self.seeking = false;
                        let failed = self.path.take();
                        if self.pending.as_ref().is_some_and(|r| Some(&r.path) == failed.as_ref()) {
                            self.hide();
                        }
                    } else if error.contains("queue is full") || error.contains("event queue overflow") {
                        // The accepted command set is uncertain. Restart only
                        // after channel closure, retaining the latest request.
                        self.stop();
                    }
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    drained = true;
                    break;
                }
                Err(TryRecvError::Closed) => {
                    // This, rather than Shutdown or Receiver::is_closed, is the
                    // acknowledgement that native mpv has released the HWND.
                    self.finish_stop();
                    drained = true;
                    break;
                }
            }
        }
        if !drained || self.stopping || self.closing || self.hidden_since.is_some() {
            return;
        }
        if self.player.is_none() && self.pending.is_some() {
            if let Err(error) = self.start() {
                eprintln!("Thumbnail: {error}");
                self.hide();
                return;
            }
            self.show();
            // Drain the new core's initial property events before dispatching.
            return;
        }
        self.flush();
    }

    /// Begin permanent asynchronous teardown. Keep ticking and pumping Windows
    /// messages until `is_closed` before destroying the owner/main player.
    pub fn close(&mut self) {
        self.closing = true;
        self.hide();
        self.stop();
    }

    /// True only when no native player or popup remains. An idle preview may
    /// also be closed this way, and can restart unless `close` was called.
    pub fn is_closed(&self) -> bool {
        self.host.is_null() && self.player.is_none() && self.events.is_none()
    }

    fn start(&mut self) -> Result<(), String> {
        debug_assert!(self.is_closed());
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let (width, height) = self.size();
        let host = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(), null(),
                WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | SS_BLACKRECT,
                self.x, self.y, width, height, self.owner,
                null_mut(), GetModuleHandleW(null()), null(),
            )
        };
        if host.is_null() {
            return Err(format!("Cannot create thumbnail host: {}", unsafe { GetLastError() }));
        }
        self.host = host;
        let options = [
            ("config", "no"), ("load-scripts", "no"), ("ytdl", "no"),
            ("audio", "no"), ("sub", "no"), ("pause", "yes"),
            ("keep-open", "yes"), ("hwdec", "auto"), ("vd-lavc-threads", "2"),
            ("demuxer-max-bytes", "131072"), ("demuxer-max-back-bytes", "0"),
            ("demuxer-readahead-secs", "0"), ("video-timing-offset", "0"),
            ("osc", "no"), ("terminal", "no"), ("osd-level", "0"),
            ("input-default-bindings", "no"), ("input-vo-keyboard", "no"),
            ("auto-window-resize", "no"), ("save-position-on-quit", "no"),
        ].into_iter().map(|(name, value)| (name.into(), value.into())).collect();
        // Native startup errors are returned only after core teardown, so even
        // this failure path can safely destroy the newly created host.
        match unsafe { Player::new_native_window(options, host as isize) } {
            Ok((player, events)) => {
                self.player = Some(player);
                self.events = Some(events);
                self.stopping = false;
                Ok(())
            }
            Err(error) => {
                self.finish_stop();
                Err(error)
            }
        }
    }

    fn flush(&mut self) {
        if self.seeking {
            return;
        }
        let (Some(player), Some(request)) = (&self.player, &self.pending) else { return };
        if self.path.as_deref() != Some(request.path.as_str()) {
            // Do not replace an in-progress load; its FileLoaded would otherwise
            // be indistinguishable from completion of the newer file's load.
            if self.path.is_some() && !self.ready {
                return;
            }
            self.path = Some(request.path.clone());
            self.ready = false;
            player.command(&["loadfile", &request.path, "replace"]);
        } else if self.ready {
            let request = self.pending.take().expect("pending request checked above");
            self.seeking = true;
            player.command(&["seek", &request.seconds.to_string(), "absolute+keyframes"]);
        }
    }

    fn size(&self) -> (i32, i32) {
        let dpi = unsafe { GetDpiForWindow(self.owner) };
        let dpi = if dpi == 0 { 96 } else { dpi } as i32;
        ((240 * dpi + 48) / 96, (135 * dpi + 48) / 96)
    }

    fn show(&self) {
        let (width, height) = self.size();
        unsafe {
            SetWindowPos(self.host, HWND_TOP, self.x, self.y, width, height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    fn stop(&mut self) {
        if !self.host.is_null() {
            unsafe { ShowWindow(self.host, SW_HIDE); }
        }
        self.stopping = self.events.is_some();
        if let Some(player) = &self.player {
            player.shutdown();
        }
    }

    // Call only after recv reports closure, or after a failed native constructor.
    fn finish_stop(&mut self) {
        self.events.take();
        self.player.take();
        self.path = None;
        self.ready = false;
        self.seeking = false;
        self.stopping = false;
        if !self.host.is_null() {
            unsafe { DestroyWindow(self.host); }
            self.host = null_mut();
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.close();
        // Fallback for callers that omit the asynchronous close/tick protocol.
        // There is no GL renderer lease to release: native core teardown runs
        // entirely on mpv's worker. Keep the HWND alive for that whole wait.
        // Driver teardown can take time; normal UI shutdown should use close.
        if let Some(events) = &self.events {
            while events.recv_blocking().is_ok() {}
        }
        self.finish_stop();
    }
}
