//! Desktop media controls and playback inhibition. Keep `Integration` alive for
//! the lifetime of the application, on the GTK main thread.

use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

use crate::{context::UiContext, window::CineWindow};

/// Owns the application signals, timers, bus exports, and inhibition request.
/// Dropping this value or shutting down the application releases all of them.
#[must_use = "Keep the integration alive until application shutdown"]
pub struct Integration {
    state: Rc<State>,
}

struct State {
    app: glib::WeakRef<adw::Application>,
    stopped: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    signals: RefCell<Vec<glib::SignalHandlerId>>,
    #[cfg(target_os = "linux")]
    inhibit_cookie: Cell<u32>,
    #[cfg(target_os = "linux")]
    cancellable: gio::Cancellable,
    #[cfg(target_os = "linux")]
    bus: RefCell<Option<mpris::Bus>>,
    #[cfg(target_os = "linux")]
    snapshot: RefCell<mpris::Properties>,
    #[cfg(windows)]
    inhibiting: Cell<bool>,
}

/// Attach once, after constructing the application. A missing session bus is
/// logged asynchronously; playback inhibition remains available independently.
pub fn attach(app: &adw::Application) -> Integration {
    let state = Rc::new(State {
        app: app.downgrade(),
        stopped: Cell::new(false),
        timer: RefCell::new(None),
        signals: RefCell::new(Vec::new()),
        #[cfg(target_os = "linux")]
        inhibit_cookie: Cell::new(0),
        #[cfg(target_os = "linux")]
        cancellable: gio::Cancellable::new(),
        #[cfg(target_os = "linux")]
        bus: RefCell::new(None),
        #[cfg(target_os = "linux")]
        snapshot: RefCell::new(mpris::player_properties(app)),
        #[cfg(windows)]
        inhibiting: Cell::new(false),
    });

    let weak = Rc::downgrade(&state);
    let signal = app.connect_shutdown(move |_| {
        callback((), || {
            if let Some(state) = weak.upgrade() { state.stop(); }
        });
    });
    state.signals.borrow_mut().push(signal);
    let weak = Rc::downgrade(&state);
    let signal = app.connect_active_window_notify(move |_| {
        callback((), || {
            if let Some(state) = weak.upgrade() { state.refresh(); }
        });
    });
    state.signals.borrow_mut().push(signal);

    #[cfg(any(target_os = "linux", windows))]
    {
        let weak = Rc::downgrade(&state);
        let interval = if cfg!(windows) { 1_000 } else { 500 };
        let timer = glib::timeout_add_local(Duration::from_millis(interval), move || {
            callback(glib::ControlFlow::Continue, || {
                let Some(state) = weak.upgrade() else { return glib::ControlFlow::Break };
                if state.stopped.get() { return glib::ControlFlow::Break; }
                state.refresh();
                glib::ControlFlow::Continue
            })
        });
        *state.timer.borrow_mut() = Some(timer);
    }
    state.refresh();
    #[cfg(target_os = "linux")]
    mpris::connect(&state);
    Integration { state }
}

impl Integration {
    /// Optional immediate refresh after a player event. The timer also refreshes
    /// automatically; callers never need to query mpv for this integration.
    pub fn refresh(&self) {
        callback((), || self.state.refresh());
    }
}

impl Drop for Integration {
    fn drop(&mut self) {
        callback((), || self.state.stop());
    }
}

// GTK/Gio call these closures through C. Neither an unexpected RefCell borrow
// nor a downstream UI callback is allowed to unwind through that boundary.
fn callback<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(_) => {
            crate::log("Platform integration callback panicked");
            fallback
        }
    }
}

fn active_window(app: &adw::Application) -> Option<CineWindow> {
    app.active_window()?.downcast::<CineWindow>().ok()
}

fn playing(ctx: &UiContext) -> bool {
    ctx.value("idle-active").as_bool() == Some(false)
        && ctx.value("pause").as_bool() == Some(false)
        && ctx.value("eof-reached").as_bool() != Some(true)
}

impl State {
    fn refresh(&self) {
        if self.stopped.get() { return; }
        let Some(app) = self.app.upgrade() else { return };
        #[cfg(any(target_os = "linux", windows))]
        {
            // A background window can still be playing while a dialog or another
            // player window is active. Inhibition must consider all players.
            let playing_window = app.windows().into_iter().find(|window| {
                window.downcast_ref::<CineWindow>()
                    .and_then(CineWindow::context)
                    .is_some_and(|ctx| playing(&ctx))
            });
            #[cfg(target_os = "linux")]
            {
                let cookie = self.inhibit_cookie.get();
                if let Some(window) = playing_window {
                    if cookie == 0 {
                        self.inhibit_cookie.set(app.inhibit(
                            Some(&window),
                            gtk::ApplicationInhibitFlags::IDLE | gtk::ApplicationInhibitFlags::SUSPEND,
                            Some("Playing media"),
                        ));
                    }
                } else if cookie != 0 {
                    self.inhibit_cookie.set(0);
                    app.uninhibit(cookie);
                }
            }
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Power::{
                    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
                };
                let inhibit = playing_window.is_some();
                // Refresh the current state every second on the GTK thread.
                // ES_CONTINUOUS also makes resetting on stop/drop mandatory.
                let flags = if inhibit {
                    ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                } else { ES_CONTINUOUS };
                let result = unsafe { SetThreadExecutionState(flags) };
                if result == 0 && inhibit && !self.inhibiting.get() {
                    crate::log("Could not inhibit Windows sleep during playback");
                }
                self.inhibiting.set(inhibit);
            }
        }
        #[cfg(target_os = "linux")]
        {
            let next = mpris::player_properties(&app);
            let changed: mpris::Properties = {
                let previous = self.snapshot.borrow();
                next.iter()
                    // MPRIS Position has EmitsChangedSignal=false. Clients
                    // extrapolate it; Seeked covers discontinuous movement.
                    .filter(|(key, value)| key.as_str() != "Position" && previous.get(*key) != Some(*value))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            };
            *self.snapshot.borrow_mut() = next;
            if !changed.is_empty() {
                if let Some(bus) = self.bus.borrow().as_ref() { bus.properties_changed(changed); }
            }
        }
    }

    fn stop(&self) {
        if self.stopped.replace(true) { return; }
        if let Some(timer) = self.timer.borrow_mut().take() { timer.remove(); }
        #[cfg(target_os = "linux")]
        {
            self.cancellable.cancel();
            // Drop unregisters the objects and releases the well-known name.
            self.bus.borrow_mut().take();
        }
        if let Some(app) = self.app.upgrade() {
            #[cfg(target_os = "linux")]
            {
                let cookie = self.inhibit_cookie.replace(0);
                if cookie != 0 { app.uninhibit(cookie); }
            }
            for signal in self.signals.borrow_mut().drain(..) { app.disconnect(signal); }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
            unsafe { SetThreadExecutionState(ES_CONTINUOUS); }
            self.inhibiting.set(false);
        }
    }
}

#[cfg(target_os = "linux")]
mod mpris {
    use super::*;
    use std::{collections::HashMap, hash::{Hash, Hasher}};
    use glib::variant::ObjectPath;

    const PATH: &str = "/org/mpris/MediaPlayer2";
    const ROOT: &str = "org.mpris.MediaPlayer2";
    const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
    const APP_ID: &str = "io.github.diegopvlk.Cine";
    pub(super) type Properties = HashMap<String, glib::Variant>;

    const XML: &str = r#"<node>
      <interface name="org.mpris.MediaPlayer2">
        <method name="Raise"/><method name="Quit"/>
        <property name="Identity" type="s" access="read"/>
        <property name="DesktopEntry" type="s" access="read"/>
        <property name="CanQuit" type="b" access="read"/>
        <property name="CanRaise" type="b" access="read"/>
        <property name="HasTrackList" type="b" access="read"/>
        <property name="SupportedUriSchemes" type="as" access="read"/>
        <property name="SupportedMimeTypes" type="as" access="read"/>
      </interface>
      <interface name="org.mpris.MediaPlayer2.Player">
        <method name="Next"/><method name="Previous"/><method name="Pause"/>
        <method name="PlayPause"/><method name="Stop"/><method name="Play"/>
        <method name="Seek"><arg name="Offset" direction="in" type="x"/></method>
        <method name="SetPosition">
          <arg name="TrackId" direction="in" type="o"/>
          <arg name="Position" direction="in" type="x"/>
        </method>
        <method name="OpenUri"><arg name="Uri" direction="in" type="s"/></method>
        <signal name="Seeked"><arg name="Position" type="x"/></signal>
        <property name="PlaybackStatus" type="s" access="read"/>
        <property name="Rate" type="d" access="readwrite"/>
        <property name="MinimumRate" type="d" access="read"/>
        <property name="MaximumRate" type="d" access="read"/>
        <property name="LoopStatus" type="s" access="readwrite"/>
        <property name="Shuffle" type="b" access="readwrite"/>
        <property name="Metadata" type="a{sv}" access="read"/>
        <property name="Volume" type="d" access="readwrite"/>
        <property name="Position" type="x" access="read">
          <annotation name="org.freedesktop.DBus.Property.EmitsChangedSignal" value="false"/>
        </property>
        <property name="CanGoNext" type="b" access="read"/>
        <property name="CanGoPrevious" type="b" access="read"/>
        <property name="CanPlay" type="b" access="read"/>
        <property name="CanPause" type="b" access="read"/>
        <property name="CanSeek" type="b" access="read"/>
        <property name="CanControl" type="b" access="read"/>
      </interface>
    </node>"#;

    pub(super) struct Bus {
        connection: gio::DBusConnection,
        registrations: Vec<gio::RegistrationId>,
        name: Option<gio::OwnerId>,
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            if let Some(name) = self.name.take() { gio::bus_unown_name(name); }
            for id in self.registrations.drain(..) {
                let _ = self.connection.unregister_object(id);
            }
            // This is the shared session connection: never close it here.
        }
    }

    impl Bus {
        fn signal(&self, interface: &str, name: &str, args: glib::Variant) {
            if let Err(error) = self.connection.emit_signal(None, PATH, interface, name, Some(&args)) {
                crate::log(&format!("MPRIS {name}: {error}"));
            }
        }
        pub(super) fn properties_changed(&self, changed: Properties) {
            self.signal("org.freedesktop.DBus.Properties", "PropertiesChanged",
                (PLAYER, changed, Vec::<String>::new()).to_variant());
        }
    }

    pub(super) fn connect(state: &Rc<State>) {
        let weak = Rc::downgrade(state);
        gio::bus_get(gio::BusType::Session, Some(&state.cancellable), move |result| {
            callback((), || {
                let Some(state) = weak.upgrade() else { return };
                if state.stopped.get() { return; }
                match result {
                    Ok(connection) => match register(&state, connection) {
                        Ok(bus) => { *state.bus.borrow_mut() = Some(bus); state.refresh(); }
                        Err(error) => crate::log(&format!("Could not export MPRIS: {error}")),
                    },
                    Err(error) => crate::log(&format!("MPRIS session bus unavailable: {error}")),
                }
            });
        });
    }

    fn register(state: &Rc<State>, connection: gio::DBusConnection) -> Result<Bus, String> {
        let info = gio::DBusNodeInfo::for_xml(XML).map_err(|e| e.to_string())?;
        let mut bus = Bus { connection, registrations: Vec::new(), name: None };
        for interface in [ROOT, PLAYER] {
            let interface_info = info.lookup_interface(interface)
                .ok_or_else(|| format!("Missing MPRIS interface {interface}"))?;
            let method_state = Rc::downgrade(state);
            let get_state = Rc::downgrade(state);
            let set_state = Rc::downgrade(state);
            let id = bus.connection.register_object(PATH, &interface_info)
                .method_call(move |_, _, _, interface, method, parameters, invocation| {
                    let result = callback(Err("MPRIS method failed".to_owned()), || {
                        let state = method_state.upgrade().ok_or("Application is unavailable")?;
                        if state.stopped.get() { return Err("Application is shutting down".into()); }
                        handle_method(&state, interface.unwrap_or(""), method, &parameters)?;
                        state.refresh();
                        Ok(())
                    });
                    match result {
                        Ok(()) => invocation.return_value(None),
                        Err(error) => invocation.return_dbus_error("org.freedesktop.DBus.Error.Failed", &error),
                    }
                })
                .property(move |_, _, _, interface, property| {
                    // No player calls, refreshes, or emissions in Get/GetAll.
                    // Even clients that spam D-Bus only read a small snapshot.
                    let fallback = default_property(interface, property);
                    callback(fallback.clone(), || {
                        if interface == ROOT { return fallback; }
                        get_state.upgrade()
                            .and_then(|state| state.snapshot.borrow().get(property).cloned())
                            .unwrap_or(fallback)
                    })
                })
                .set_property(move |_, _, _, interface, property, value| {
                    callback(false, || {
                        let Some(state) = set_state.upgrade() else { return false };
                        if state.stopped.get() || interface != PLAYER { return false; }
                        let accepted = set_property(&state, property, &value);
                        if accepted { state.refresh(); }
                        accepted
                    })
                })
                .build().map_err(|e| e.to_string())?;
            bus.registrations.push(id);
        }
        // org.mpris is required by the MPRIS discovery protocol. The instance
        // suffix lets independent Cine processes coexist on the session bus.
        let name = format!("org.mpris.MediaPlayer2.cine.instance{}", std::process::id());
        bus.name = Some(gio::bus_own_name_on_connection(
            &bus.connection, &name, gio::BusNameOwnerFlags::NONE,
            |_, _| {},
            |_, name| { callback((), || crate::log(&format!("MPRIS name unavailable: {name}"))); },
        ));
        Ok(bus)
    }

    fn default_property(interface: &str, property: &str) -> glib::Variant {
        if interface == ROOT {
            return match property {
                "Identity" => "Cine".to_variant(),
                "DesktopEntry" => APP_ID.to_variant(),
                "CanQuit" | "CanRaise" => true.to_variant(),
                "HasTrackList" => false.to_variant(),
                "SupportedUriSchemes" => vec!["file", "http", "https", "ftp", "rtsp", "smb"].to_variant(),
                "SupportedMimeTypes" => Vec::<String>::new().to_variant(),
                _ => ().to_variant(),
            };
        }
        match property {
            "PlaybackStatus" => "Stopped".to_variant(),
            "LoopStatus" => "None".to_variant(),
            "Metadata" => Properties::new().to_variant(),
            "Rate" => 1.0_f64.to_variant(),
            "MinimumRate" => 0.01_f64.to_variant(),
            "MaximumRate" => 100.0_f64.to_variant(),
            "Volume" => 0.0_f64.to_variant(),
            "Position" => 0_i64.to_variant(),
            _ => false.to_variant(),
        }
    }

    fn micros(seconds: f64) -> i64 {
        if seconds.is_finite() { (seconds.max(0.0) * 1_000_000.0) as i64 } else { 0 }
    }

    fn loaded(ctx: &UiContext) -> bool {
        ctx.value("idle-active").as_bool() == Some(false)
    }

    fn can_seek(ctx: &UiContext) -> bool {
        loaded(ctx) && ctx.value("seekable").as_bool().unwrap_or(true)
    }

    fn track_id(ctx: &UiContext) -> Option<ObjectPath> {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        ctx.value("path").as_str().unwrap_or("").hash(&mut hash);
        let playlist = ctx.value("playlist");
        let position = ctx.value("playlist-pos").as_i64().unwrap_or(-1);
        let item = playlist.as_array().and_then(|items| usize::try_from(position).ok().and_then(|p| items.get(p)));
        if let Some(id) = item.and_then(|item| item["id"].as_i64()) {
            // mpv's entry ID survives shuffle/reordering. Do not change a
            // track's object path merely because its playlist index changes.
            id.hash(&mut hash);
        } else {
            position.hash(&mut hash);
        }
        if let Some(item) = item { item["filename"].as_str().hash(&mut hash); }
        // Include the window identity: the same file in another player is a
        // different MPRIS track, and stale SetPosition calls must be ignored.
        let path = format!("{PATH}/Track/w{:x}_t{:x}", ctx.window.as_ptr() as usize, hash.finish());
        ObjectPath::try_from(path).ok()
    }

    // Use the existing toggle so D-Bus and pointer/keyboard controls share the
    // same playlist shuffle behavior, without exposing the window's imp type.
    fn shuffle_button(widget: &gtk::Widget) -> Option<gtk::ToggleButton> {
        if widget.buildable_id().as_deref() == Some("shuffle_toggle_btn") {
            return widget.clone().downcast().ok();
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            if let Some(button) = shuffle_button(&current) { return Some(button); }
            child = current.next_sibling();
        }
        None
    }

    fn metadata(ctx: &UiContext) -> Properties {
        let mut result = Properties::new();
        if !loaded(ctx) { return result; }
        if let Some(id) = track_id(ctx) { result.insert("mpris:trackid".into(), id.to_variant()); }
        result.insert("mpris:length".into(), micros(ctx.value("duration").as_f64().unwrap_or(0.0)).to_variant());
        let title = ctx.value("media-title");
        if let Some(title) = title.as_str().filter(|s| !s.is_empty()) {
            result.insert("xesam:title".into(), title.to_variant());
        } else if let Some(title) = ctx.window.title() {
            result.insert("xesam:title".into(), title.as_str().to_variant());
        }
        // The player observer must publish `metadata` in UiContext.properties;
        // never synchronously query mpv from this integration.
        if let Some(tags) = ctx.value("metadata").as_object() {
            if let Some(artist) = tags.iter().find(|(key, _)| key.eq_ignore_ascii_case("artist"))
                .and_then(|(_, value)| value.as_str()).filter(|s| !s.is_empty()) {
                result.insert("xesam:artist".into(), vec![artist].to_variant());
            }
        }
        if let Some(path) = ctx.value("path").as_str().filter(|s| !s.is_empty()) {
            result.insert("xesam:url".into(), gio::File::for_commandline_arg(path).uri().as_str().to_variant());
        }
        result
    }

    pub(super) fn player_properties(app: &adw::Application) -> Properties {
        let mut properties: Properties = [
            "PlaybackStatus", "LoopStatus", "Metadata", "Rate", "MinimumRate", "MaximumRate",
            "Volume", "Position", "Shuffle", "CanGoNext", "CanGoPrevious", "CanPlay", "CanPause",
            "CanSeek", "CanControl",
        ].into_iter().map(|name| (name.to_owned(), default_property(PLAYER, name))).collect();
        let Some(window) = active_window(app) else { return properties };
        let Some(ctx) = window.context() else { return properties };
        let loaded = loaded(&ctx);
        let status = if !loaded { "Stopped" }
            else if ctx.value("pause").as_bool().unwrap_or(true) || ctx.value("eof-reached").as_bool() == Some(true) { "Paused" }
            else { "Playing" };
        let loop_status = if ctx.value("loop-file").as_str() == Some("inf") { "Track" }
            else if ctx.value("loop-playlist").as_str() == Some("inf") { "Playlist" } else { "None" };
        let playlist = ctx.value("playlist");
        let count = playlist.as_array().map_or(0, Vec::len);
        let position = ctx.value("playlist-pos").as_i64().unwrap_or(-1);
        let can_next = position >= 0 && (position as u64).saturating_add(1) < count as u64;
        let shuffle = shuffle_button(window.upcast_ref()).is_some_and(|button| button.is_active());
        for (name, value) in [
            ("PlaybackStatus", status.to_variant()),
            ("LoopStatus", loop_status.to_variant()),
            ("Metadata", metadata(&ctx).to_variant()),
            ("Rate", ctx.value("speed").as_f64().unwrap_or(1.0).to_variant()),
            ("Volume", (ctx.value("volume").as_f64().unwrap_or(0.0) / 100.0).to_variant()),
            ("Position", micros(ctx.value("time-pos").as_f64().unwrap_or(0.0)).to_variant()),
            ("Shuffle", shuffle.to_variant()),
            ("CanGoNext", can_next.to_variant()),
            ("CanGoPrevious", (position > 0).to_variant()),
            ("CanPlay", (loaded || count > 0).to_variant()),
            ("CanPause", loaded.to_variant()),
            ("CanSeek", can_seek(&ctx).to_variant()),
            ("CanControl", true.to_variant()),
        ] { properties.insert(name.to_owned(), value); }
        properties
    }

    fn handle_method(state: &State, interface: &str, method: &str, parameters: &glib::Variant) -> Result<(), String> {
        let app = state.app.upgrade().ok_or("Application is unavailable")?;
        if interface == ROOT {
            match method {
                "Raise" => if let Some(window) = app.active_window() { window.present(); } else { app.activate(); },
                "Quit" => app.quit(),
                _ => return Err(format!("Unknown MPRIS root method: {method}")),
            }
            return Ok(());
        }
        if interface != PLAYER { return Err("Unknown MPRIS interface".into()); }
        if method == "OpenUri" {
            let (uri,) = parameters.get::<(String,)>().ok_or("Invalid URI argument")?;
            if uri.is_empty() || !uri.contains(':') { return Err("An absolute URI is required".into()); }
            if let Some(window) = active_window(&app) { window.open(&[uri], false); }
            else { app.open(&[gio::File::for_uri(&uri)], ""); }
            return Ok(());
        }
        let Some(window) = active_window(&app) else { return Ok(()) };
        let Some(ctx) = window.context() else { return Ok(()) };
        match method {
            "Play" => {
                if !loaded(&ctx) { ctx.command(&["playlist-play-index", "current"]); }
                else if ctx.value("eof-reached").as_bool() == Some(true) { seek(state, &ctx, 0); }
                ctx.set("pause", "no");
            }
            "Pause" => ctx.set("pause", "yes"),
            "PlayPause" => {
                if !loaded(&ctx) { ctx.command(&["playlist-play-index", "current"]); ctx.set("pause", "no"); }
                else if ctx.value("eof-reached").as_bool() == Some(true) {
                    seek(state, &ctx, 0);
                    ctx.set("pause", "no");
                } else { ctx.command(&["cycle", "pause"]); }
            }
            "Stop" => ctx.command(&["stop"]),
            "Next" => ctx.command(&["playlist-next", "weak"]),
            "Previous" => ctx.command(&["playlist-prev", "weak"]),
            "Seek" => {
                let (offset,) = parameters.get::<(i64,)>().ok_or("Invalid Seek arguments")?;
                if can_seek(&ctx) {
                    let position = micros(ctx.value("time-pos").as_f64().unwrap_or(0.0));
                    let target = position.saturating_add(offset).max(0);
                    let duration = micros(ctx.value("duration").as_f64().unwrap_or(0.0));
                    if duration > 0 && target > duration { ctx.command(&["playlist-next", "weak"]); }
                    else { seek(state, &ctx, target); }
                }
            }
            "SetPosition" => {
                let (id, target) = parameters.get::<(ObjectPath, i64)>().ok_or("Invalid SetPosition arguments")?;
                let duration = micros(ctx.value("duration").as_f64().unwrap_or(0.0));
                if can_seek(&ctx) && track_id(&ctx).as_ref() == Some(&id)
                    && target >= 0 && (duration == 0 || target <= duration) {
                    seek(state, &ctx, target);
                }
            }
            _ => return Err(format!("Unknown MPRIS player method: {method}")),
        }
        Ok(())
    }

    fn seek(state: &State, ctx: &UiContext, target: i64) {
        ctx.command(&["seek", &(target as f64 / 1_000_000.0).to_string(), "absolute+exact"]);
        if let Some(bus) = state.bus.borrow().as_ref() {
            bus.signal(PLAYER, "Seeked", (target,).to_variant());
        }
    }

    fn set_property(state: &State, property: &str, value: &glib::Variant) -> bool {
        let Some(app) = state.app.upgrade() else { return false };
        let Some(window) = active_window(&app) else { return false };
        let Some(ctx) = window.context() else { return false };
        match property {
            "Volume" => {
                let Some(volume) = value.get::<f64>().filter(|v| v.is_finite()) else { return false };
                // MPRIS specifies clamping negative volume to zero. mpv's
                // configured volume-max determines its own upper limit.
                ctx.set("volume", &(volume.max(0.0).min(f64::MAX / 100.0) * 100.0).to_string());
            }
            "Rate" => {
                let Some(rate) = value.get::<f64>().filter(|v| v.is_finite() && (0.01..=100.0).contains(v)) else { return false };
                ctx.set("speed", &rate.to_string());
            }
            "LoopStatus" => {
                let Some(status) = value.get::<String>() else { return false };
                let setting = match status.as_str() { "None" => "off", "Track" => "file", "Playlist" => "playlist", _ => return false };
                ctx.set("loop-file", if setting == "file" { "inf" } else { "no" });
                ctx.set("loop-playlist", if setting == "playlist" { "inf" } else { "no" });
                let _ = ctx.settings.set_string("loop-state", setting);
            }
            "Shuffle" => {
                let Some(shuffle) = value.get::<bool>() else { return false };
                let Some(button) = shuffle_button(window.upcast_ref()) else { return false };
                button.set_active(shuffle);
            }
            _ => return false,
        }
        true
    }
}
