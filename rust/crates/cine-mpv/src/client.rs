use crate::{event, ffi, property, Event};
use async_channel::{Receiver, Sender};
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_void, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

const RENDERER: u8 = 1;
const CLOSING: u8 = 2;
const STOPPED: u8 = 4;
const COMMAND_BUDGET: usize = 32;
const EVENT_BUDGET: usize = 64;
const QUEUE_CAPACITY: usize = 256;
const WAIT: Duration = Duration::from_millis(50);

/// A cheap, thread-safe command sender. No client API calls run on its caller.
#[derive(Clone)]
pub struct Player {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    commands: mpsc::SyncSender<Control>,
}

struct Core {
    handle: AtomicPtr<c_void>,
    lifecycle: AtomicU8,
    shutdown_notified: AtomicBool,
    events: Sender<Event>,
}

impl Core {
    fn closing(&self) -> bool {
        self.lifecycle.load(Ordering::Acquire) & CLOSING != 0
    }

    fn close(&self) {
        self.lifecycle.fetch_or(CLOSING, Ordering::AcqRel);
    }

    fn notify_shutdown(&self) {
        if !self.shutdown_notified.swap(true, Ordering::AcqRel) {
            self.emit(Event::Shutdown);
        }
    }

    fn emit(&self, event: Event) {
        // Unbounded and nonblocking: preserve lifecycle/errors and owned values.
        if self.events.try_send(event).is_err() {
            self.close();
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // This only changes atomics/queues. Core destruction is always on worker.
        self.core.close();
        let _ = self.commands.try_send(Control::Wake);
    }
}

enum Control {
    Command(Vec<CString>),
    Set(CString, CString),
    Wake,
}

impl Player {
    /// Initialize on a worker and synchronously return its startup result.
    ///
    /// Options are applied in order using mpv_set_option_string. Config loading
    /// remains libmpv's responsibility. `vo=libmpv` and `osc=no` are enforced
    /// after initialization (including mpv.conf), before publishing the handle.
    /// Other configuration policy belongs to the application.
    pub fn new(options: Vec<(String, String)>) -> Result<(Self, Receiver<Event>), String> {
        let options: Vec<(CString, CString)> = options.into_iter()
            .map(|(name, value)| Ok((cstring(&name)?, cstring(&value)?)))
            .collect::<Result<_, String>>()?;
        let (events, receiver) = async_channel::unbounded();
        let core = Arc::new(Core {
            handle: AtomicPtr::new(ptr::null_mut()),
            lifecycle: AtomicU8::new(0),
            shutdown_notified: AtomicBool::new(false),
            events,
        });
        let (commands, command_receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let (ready, startup) = mpsc::sync_channel(1);
        let worker_core = Arc::clone(&core);
        // No raw pointer crosses threads: mpv_create and termination both happen
        // inside this closure. Only AtomicPtr publishes the renderer capability.
        thread::Builder::new().name("cine-mpv-client".into())
            .spawn(move || worker(worker_core, command_receiver, options, ready))
            .map_err(|e| format!("cannot start mpv worker: {e}"))?;
        startup.recv().map_err(|_| "mpv worker exited during initialization".to_string())??;
        Ok((Self { inner: Arc::new(Inner { core, commands }) }, receiver))
    }

    /// Queue an argv command without waiting. Errors arrive as Event::Error.
    /// Empty command lists and interior NULs are rejected; no shell parsing occurs.
    pub fn command(&self, args: &[&str]) {
        if args.is_empty() {
            self.emit_error("empty mpv command".into());
            return;
        }
        match args.iter().map(|s| cstring(s)).collect::<Result<Vec<_>, _>>() {
            Ok(args) => self.enqueue(Control::Command(args)),
            Err(error) => self.emit_error(error),
        }
    }

    /// Queue a string property write without waiting. mpv performs conversion.
    pub fn set(&self, name: &str, value: &str) {
        match cstring(name).and_then(|name| Ok((name, cstring(value)?))) {
            Ok((name, value)) => self.enqueue(Control::Set(name, value)),
            Err(error) => self.emit_error(error),
        }
    }

    /// Borrow the core pointer for render creation only; never destroy it or use
    /// normal client APIs. This does not acquire a renderer lease. A naked pointer
    /// may be invalidated by concurrent shutdown: use RenderContext::new, which
    /// acquires a lease before reading this pointer. Retaining a Player alone
    /// does not override an explicit shutdown request.
    pub fn raw_handle(&self) -> *mut c_void {
        self.inner.core.handle.load(Ordering::Acquire)
    }

    /// Reject new work and request asynchronous core termination. A live or
    /// currently-being-created RenderContext defers destruction until its Drop
    /// has freed the native renderer. No join or client call runs here.
    pub fn shutdown(&self) {
        self.inner.core.close();
        let _ = self.inner.commands.try_send(Control::Wake);
    }

    fn enqueue(&self, command: Control) {
        if self.inner.core.closing() {
            self.emit_error("mpv player is shutting down".into());
            return;
        }
        if let Err(error) = self.inner.commands.try_send(command) {
            let message = match error {
                mpsc::TrySendError::Full(_) => "mpv command queue is full",
                mpsc::TrySendError::Disconnected(_) => "mpv worker is stopped",
            };
            self.emit_error(message.into());
        }
    }

    pub(crate) fn emit_error(&self, error: String) {
        // After terminal Shutdown, do not append events from late UI senders.
        if self.inner.core.lifecycle.load(Ordering::Acquire) & STOPPED == 0 {
            self.inner.core.emit(Event::Error(error));
        }
    }

    pub(crate) fn lease_renderer(&self) -> Result<RendererLease, String> {
        self.inner.core.lifecycle.compare_exchange(0, RENDERER, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|state| if state & CLOSING != 0 {
                "mpv player is shutting down".to_string()
            } else {
                "mpv already has a renderer".to_string()
            })?;
        Ok(RendererLease { player: self.clone() })
    }
}

/// One exclusive lease covers native create, all renders, and native free.
/// It also keeps the final Player sender alive until renderer teardown finishes.
pub(crate) struct RendererLease {
    pub(crate) player: Player,
}

impl Drop for RendererLease {
    fn drop(&mut self) {
        self.player.inner.core.lifecycle.fetch_and(!RENDERER, Ordering::AcqRel);
        let _ = self.player.inner.commands.try_send(Control::Wake);
    }
}

fn cstring(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| "mpv argument contains an interior NUL".into())
}

struct Pending {
    next: u64,
    requests: HashMap<u64, String>,
}

impl Pending {
    fn new() -> Self {
        Self { next: 1, requests: HashMap::new() }
    }

    fn id(&mut self) -> u64 {
        // Never collide with a live request, even after integer wraparound.
        loop {
            let id = self.next;
            self.next = self.next.wrapping_add(1).max(1);
            if !self.requests.contains_key(&id) {
                return id;
            }
        }
    }

    fn submitted(&mut self, core: &Core, id: u64, description: String, status: i32) {
        if status < 0 {
            core.emit(Event::Error(event::error(&description, status)));
        } else {
            self.requests.insert(id, description);
        }
    }
}

fn worker(core: Arc<Core>, commands: mpsc::Receiver<Control>, options: Vec<(CString, CString)>, ready: mpsc::SyncSender<Result<(), String>>) {
    // All raw handles are local to this thread. Keep destruction outside the
    // panic boundary so an unexpected Rust panic cannot tear down a live GL core.
    let handle = unsafe { ffi::mpv_create() };
    if handle.is_null() {
        let _ = ready.send(Err("mpv_create failed".into()));
        return;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
        initialize(handle, &options)?;
        let observed = observed_names(&options);
        observe(handle, &core, &observed);
        core.handle.store(handle, Ordering::Release);
        if ready.send(Ok(())).is_err() {
            core.close();
        }
        run(handle, &core, &commands, &observed);
        Ok(())
    }));
    match result {
        Ok(Err(error)) => {
            let _ = ready.send(Err(error));
        }
        Err(payload) => {
            // A custom panic payload may itself panic in Drop.
            std::mem::forget(payload);
            let message = "mpv client worker panicked".to_string();
            let _ = ready.send(Err(message.clone()));
            core.emit(Event::Error(message));
        }
        Ok(Ok(())) => {}
    }
    core.close();
    core.notify_shutdown();
    // Also used on unexpected worker failures. Never use a timeout to free a
    // core with a renderer still attached. Receiver waits are off the UI thread.
    while core.lifecycle.load(Ordering::Acquire) & RENDERER != 0 {
        let _ = commands.recv_timeout(WAIT);
    }
    core.handle.store(ptr::null_mut(), Ordering::Release);
    core.lifecycle.fetch_or(STOPPED, Ordering::AcqRel);
    unsafe { ffi::mpv_terminate_destroy(handle) };
    core.events.close();
}

fn initialize(handle: *mut c_void, options: &[(CString, CString)]) -> Result<(), String> {
    // libmpv copies all option strings during each call.
    for (name, value) in options {
        let result = unsafe { ffi::mpv_set_option_string(handle, name.as_ptr(), value.as_ptr()) };
        if result < 0 {
            return Err(event::error(&format!("option {}", name.to_string_lossy()), result));
        }
    }
    let result = unsafe { ffi::mpv_initialize(handle) };
    if result < 0 {
        return Err(event::error("mpv_initialize", result));
    }
    // Apply after config loading to keep embedding constraints authoritative.
    // This is still startup, before a GL renderer can exist or media can load.
    for (name, value) in [("vo", "libmpv"), ("osc", "no")] {
        let name = cstring(name)?;
        let value = cstring(value)?;
        let result = unsafe { ffi::mpv_set_property_string(handle, name.as_ptr(), value.as_ptr()) };
        if result < 0 {
            return Err(event::error(&format!("embedding option {}", name.to_string_lossy()), result));
        }
    }
    let result = unsafe { ffi::mpv_request_log_messages(handle, b"warn\0".as_ptr().cast()) };
    if result < 0 {
        return Err(event::error("mpv_request_log_messages", result));
    }
    Ok(())
}

fn observed_names(options: &[(CString, CString)]) -> Vec<CString> {
    let mut names: BTreeSet<String> = property::OBSERVED.iter().map(|s| (*s).into()).collect();
    // Also expose effective values for caller-supplied options (including those
    // without a short property alias). A missing option is reported on observe.
    for (name, _) in options {
        names.insert(format!("options/{}", name.to_string_lossy()));
    }
    names.into_iter().map(|s| CString::new(s).expect("validated option name")).collect()
}

fn observe(handle: *mut c_void, core: &Core, names: &[CString]) {
    for (index, name) in names.iter().enumerate() {
        let result = unsafe { ffi::mpv_observe_property(handle, index as u64 + 1, name.as_ptr(), ffi::FORMAT_NODE) };
        if result < 0 {
            core.emit(Event::Error(event::error(&format!("observe {}", name.to_string_lossy()), result)));
        }
    }
}

fn submit(handle: *mut c_void, core: &Core, pending: &mut Pending, control: Control) {
    match control {
        Control::Command(args) => {
            let id = pending.id();
            let description = format!("command {}", args[0].to_string_lossy());
            let pointers: Vec<_> = args.iter().map(|s| s.as_ptr()).chain(std::iter::once(ptr::null())).collect();
            let result = unsafe { ffi::mpv_command_async(handle, id, pointers.as_ptr()) };
            pending.submitted(core, id, description, result);
        }
        Control::Set(name, value) => {
            let id = pending.id();
            let description = format!("set {}", name.to_string_lossy());
            // FORMAT_STRING uses char **, not char *. mpv copies the data before
            // returning, so these owned CStrings may then be released.
            let mut pointer = value.as_ptr();
            let result = unsafe { ffi::mpv_set_property_async(handle, id, name.as_ptr(), ffi::FORMAT_STRING,
                (&mut pointer as *mut *const std::ffi::c_char).cast()) };
            pending.submitted(core, id, description, result);
        }
        Control::Wake => {}
    }
}

fn snapshot(handle: *mut c_void, core: &Core, pending: &mut Pending, observed: &[CString]) {
    for name in observed {
        let id = pending.id();
        let result = unsafe { ffi::mpv_get_property_async(handle, id, name.as_ptr(), ffi::FORMAT_NODE) };
        pending.submitted(core, id, format!("snapshot {}", name.to_string_lossy()), result);
    }
}

fn run(handle: *mut c_void, core: &Core, commands: &mpsc::Receiver<Control>, observed: &[CString]) {
    let mut pending = Pending::new();
    let mut native_shutdown = false;
    loop {
        if core.events.is_closed() {
            core.close();
        }
        if core.closing() {
            // A native quit/script must notify GTK before we wait for its GL
            // renderer to be released. Channel closure acknowledges completion.
            core.notify_shutdown();
        }
        let mut consumed = 0;
        let mut queue_drained = false;
        for _ in 0..COMMAND_BUDGET {
            match commands.try_recv() {
                Ok(control) => {
                    consumed += 1;
                    if native_shutdown {
                        if !matches!(control, Control::Wake) {
                            core.emit(Event::Error("queued mpv command cancelled because the native core exited".into()));
                        }
                    } else {
                        // Explicit shutdown rejects new submissions but preserves
                        // already accepted commands, notably write-watch-later-config.
                        submit(handle, core, &mut pending, control);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    queue_drained = true;
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    core.close();
                    queue_drained = true;
                    break;
                }
            }
        }
        let state = core.lifecycle.load(Ordering::Acquire);
        if state & CLOSING != 0 && state & RENDERER == 0
            && queue_drained && pending.requests.is_empty()
        {
            break;
        }
        for index in 0..EVENT_BUDGET {
            let timeout = if index == 0 && consumed < COMMAND_BUDGET { WAIT.as_secs_f64() } else { 0.0 };
            // This is the only event reader. Decode/copy before the next wait.
            let event = unsafe { ffi::mpv_wait_event(handle, timeout).as_ref() };
            let Some(event) = event else {
                core.emit(Event::Error("mpv_wait_event returned null".into()));
                core.close();
                break;
            };
            match event.event_id {
                ffi::EVENT_NONE => break,
                ffi::EVENT_SHUTDOWN => {
                    native_shutdown = true;
                    if !pending.requests.is_empty() {
                        core.emit(Event::Error(format!("native mpv shutdown cancelled {} pending requests", pending.requests.len())));
                        pending.requests.clear();
                    }
                    core.close();
                    core.notify_shutdown();
                }
                ffi::EVENT_QUEUE_OVERFLOW => {
                    core.emit(Event::Error("mpv event queue overflow; refreshing observed properties; pending command results are unknown".into()));
                    pending.requests.clear();
                    if !core.closing() {
                        snapshot(handle, core, &mut pending, observed);
                    }
                }
                ffi::EVENT_COMMAND_REPLY | ffi::EVENT_SET_PROPERTY_REPLY | ffi::EVENT_GET_PROPERTY_REPLY => {
                    let description = pending.requests.remove(&event.reply_userdata)
                        .unwrap_or_else(|| format!("mpv request {}", event.reply_userdata));
                    // Property-unavailable is normal during idle/unload; decode
                    // its NONE-format payload as null to clear stale UI values.
                    if event.error < 0 && !(event.event_id == ffi::EVENT_GET_PROPERTY_REPLY && event.error == -10) {
                        core.emit(Event::Error(event::error(&description, event.error)));
                        continue;
                    }
                }
                _ => {}
            }
            match unsafe { event::decode(event) } {
                Ok(Some(event)) => core.emit(event),
                Ok(None) => {}
                Err(error) => core.emit(Event::Error(error)),
            }
        }
    }
}
