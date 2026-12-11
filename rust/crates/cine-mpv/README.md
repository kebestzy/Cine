# cine-mpv

Rust 2021 boundary around the libmpv client and OpenGL render APIs. Runtime
Rust dependencies are `serde_json = "1"` and `async-channel = "2"`. The build
script uses `pkg-config = "0.3"` to find and link `mpv` with client API >= 1.108
(mpv >= 0.33). There is no GTK dependency and no blanket unsafe Send/Sync impl.

```rust,ignore
pub enum Event {
    Property { name: String, value: serde_json::Value },
    Log(String),
    Shutdown,
    Error(String),
}

impl Player { // Clone + Send + Sync; cheap Arc clone
    pub fn new(options: Vec<(String, String)>)
        -> Result<(Player, async_channel::Receiver<Event>), String>;
    pub fn command(&self, args: &[&str]);
    pub fn set(&self, name: &str, value: &str);
    pub fn raw_handle(&self) -> *mut std::ffi::c_void;
    pub fn shutdown(&self);
}

pub type GetProcAddress = unsafe extern "C" fn(
    *mut std::ffi::c_void, *const std::ffi::c_char,
) -> *mut std::ffi::c_void;

impl RenderContext { // !Send + !Sync
    pub fn new(
        player: Player,
        get_proc: GetProcAddress,
        update: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String>;
    pub fn render(&mut self, fbo: i32, width: i32, height: i32)
        -> Result<(), String>;
}
```

`new` initializes on the client worker and waits for startup before returning.
Options are applied in the supplied order before initialization. Enable `config`
and provide `config-dir` explicitly when user config should be loaded (libmpv's
embedding defaults disable it). After config loading, the worker enforces
`vo=libmpv` and `osc=no` through synchronous properties before publishing the
handle. Do not supply options/config/scripts that start playback before the
application has created a renderer. Scripts still follow the caller's policy.

`command` and `set` validate/copy strings and use a bounded queue with try_send;
queue-full, shutdown, NUL validation, submission, and async reply errors become
`Event::Error`. No argv shell parsing is used. mpv command/property submissions,
observation, log subscription, and event reading all happen on the worker. The
worker uses 32-command/64-event budgets and waits at most 50 ms for events; UI
operations never call mpv_wakeup on a potentially destroyed handle. Async
request IDs associate errors with their command/property. Successful replies
are consumed without a separate public completion event. Overflow reports
unknown pending results and asynchronously refreshes all observed properties.

Properties in `src/property.rs::OBSERVED` include playback state, nested track/
playlist/chapter/video data, tracks, options controls, and effective settings.
Caller-supplied options also get `options/<name>` observations. Unavailable
properties become JSON null. Nested data is copied before the next event wait;
no mpv event allocation is freed by Rust. Nonfinite doubles become null, invalid
UTF-8 is replaced, and byte arrays become arrays of integer bytes. Depth and
aggregate element limits prevent runaway recursion/allocation from node lists.

Make GTK's GLArea context current, check its error state, and call the
render constructor before `loadfile`. The same GL context must remain alive and
be current for every render and Drop.
The resolver receives null userdata and must never unwind; the platform adapter
owns EGL/GLX selection or WGL sentinel filtering/opengl32 fallback. Pass GTK's
actual current FBO and physical pixel dimensions into render. The caller owns
any GL state restoration GTK requires. `advanced_control` remains disabled;
render calls update, redraws even paused frames, and uses flip_y=true.

The update callback may run immediately during registration and on native mpv
threads. Only send a nonblocking, coalesced notification to a GLib task which
queues the GTK render; do not touch GTK, enter mpv, or wait inside the callback.
Notifications coalesce until the next render call. Panics are caught and disable
the callback; an error is emitted on the next render or Drop. Even a panic
payload with a panicking destructor cannot unwind across C (the payload is
intentionally leaked on this exceptional path).

Shutdown is idempotent: request `player.shutdown()`, make the original GL context
current, then drop the renderer (dropping the renderer immediately before the
shutdown request is also supported). Commands already accepted, including
`write-watch-later-config`, are submitted and their async replies consumed before
core destruction. Native quit cancels remaining requests with an error because
that shutdown has already begun. An atomic exclusive lease protects both render
creation and teardown against concurrent shutdown. Callback userdata stays
allocated through callback unregistration and context free; the lease/player
are released afterward. mpv's callback invocation and replacement share its
update lock, so unregister waits for an in-flight call. This was checked against
upstream mpv v0.40.0 `video/out/vo_libmpv.c`. Native renderer free itself can wait
for native video teardown, as required by mpv. Core termination and its potentially
long wait happen only on the worker; there is no UI thread join. Unexpected
worker panics also defer destruction
until the renderer lease is released. `Event::Shutdown` signals that closing has
started so the UI can release its renderer; receiver closure after draining queued
events acknowledges completed core termination. The final Player Drop requests
the same asynchronous cleanup if shutdown was omitted. Forgetting a renderer
intentionally retains the lease/core rather than destroying live GL resources.

`raw_handle` is a borrowed escape hatch, not an independent lifetime guard. Use
`RenderContext::new` for creation: a naked pointer plus a Player clone does not
protect against an explicit concurrent shutdown. Do not use this pointer for
client calls, destroy it, or create an untracked renderer.

Ten unit fixtures cover owned nested nodes and property events, unavailable
values, int64 precision, floating point limits, lossy UTF-8, byte arrays, empty/
malformed lists, recursion limits, and unknown formats. They require libmpv
linking but do not create players or GL contexts. No installs, builds, or tests
were run locally. CI must compile/test this crate and verify callback teardown,
rapid open/close, command load, resize/orientation, GL state, and current-context
behavior with the actual packaged libmpv and Windows/Linux graphics drivers.
The adapter currently has no native Wayland/X11 display parameters for hwdec
interop; that integration remains to be qualified. Drain the unbounded event
channel continuously on a GLib task to avoid memory growth while playback runs.
