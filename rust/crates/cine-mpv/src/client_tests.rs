use super::*;
use std::collections::BTreeMap;

fn strings(options: &[(CString, CString)]) -> Vec<(String, String)> {
    options.iter().map(|(name, value)| (
        name.to_str().unwrap().into(), value.to_str().unwrap().into(),
    )).collect()
}

fn input(options: &[(&str, &str)]) -> Vec<(String, String)> {
    options.iter().map(|(name, value)| ((*name).into(), (*value).into())).collect()
}

#[test]
fn default_keeps_caller_order_before_init_and_enforces_only_existing_constraints_after_config() {
    let caller = input(&[
        ("vo", "gpu"), ("osc", "yes"), ("vo", "null"),
        ("gpu-api", "opengl"), ("wid", "42"), ("config", "yes"),
    ]);
    let policy = StartupOptions::new(caller.clone(), Backend::RenderApi).unwrap();
    assert_eq!(strings(&policy.before_init), caller);
    assert_eq!(strings(&policy.after_config), input(&[("vo", "libmpv"), ("osc", "no")]));
    assert!(Backend::RenderApi.check_renderer().is_ok());
}

#[test]
fn native_constraints_override_conflicting_caller_options_before_init_and_config_afterwards() {
    let caller = input(&[
        ("vo", "libmpv"), ("gpu-api", "opengl"), ("gpu-context", "win"),
        ("wid", "0"), ("osc", "yes"), ("vo", "null"), ("volume", "37"),
    ]);
    let policy = StartupOptions::new(caller.clone(), Backend::native_window(12345).unwrap()).unwrap();
    assert_eq!(&strings(&policy.before_init)[..caller.len()], caller.as_slice());
    let expected = input(&[
        ("vo", "gpu"), ("gpu-api", "d3d11"), ("gpu-context", "d3d11"),
        ("wid", "12345"), ("osc", "no"),
    ]);
    let mut effective: BTreeMap<_, _> = strings(&policy.before_init).into_iter().collect();
    for (name, value) in &expected {
        assert_eq!(effective.get(name), Some(value), "pre-init constraint {name}");
        // Model mpv.conf replacing each embedding setting during initialize.
        effective.insert(name.clone(), "from-config".into());
    }
    assert_eq!(strings(&policy.after_config), expected.iter()
        .map(|(name, value)| (format!("options/{name}"), value.clone()))
        .collect::<Vec<_>>());
    for (name, value) in strings(&policy.after_config) {
        let option = name.strip_prefix("options/").expect("effective option property");
        effective.insert(option.into(), value);
    }
    for (name, value) in expected {
        assert_eq!(effective.get(&name), Some(&value), "post-config constraint {name}");
    }
    assert_eq!(effective.get("volume").map(String::as_str), Some("37"));
    let observed = observed_names(&policy.before_init);
    for name in ["vo", "gpu-api", "gpu-context", "wid", "osc"] {
        assert!(observed.contains(&cstring(&format!("options/{name}")).unwrap()));
    }
}

#[test]
fn native_hwnd_rejects_zero_and_preserves_pointer_sized_values() {
    assert!(Backend::native_window(0).err().unwrap().contains("zero"));
    for hwnd in [1, isize::MAX, isize::MIN] {
        let policy = StartupOptions::new(Vec::new(), Backend::native_window(hwnd).unwrap()).unwrap();
        assert!(strings(&policy.before_init).contains(&("wid".into(), hwnd.to_string())));
        assert!(strings(&policy.after_config).contains(&("options/wid".into(), hwnd.to_string())));
    }
}

#[test]
fn both_backends_reject_nul_names_and_values_before_starting_a_worker() {
    for backend in [Backend::RenderApi, Backend::native_window(1).unwrap()] {
        for options in [input(&[("vo\0", "gpu")]), input(&[("vo", "gpu\0")])] {
            assert!(StartupOptions::new(options, backend).err().unwrap().contains("NUL"));
        }
    }
}

// Pure Rust lifecycle fixtures: the non-null marker is never dereferenced or
// passed to libmpv, and no worker, native window, or GL context is created.
fn player(backend: Backend) -> (Player, mpsc::Receiver<Control>, Receiver<Event>) {
    let (events, receiver) = async_channel::unbounded();
    let core = Arc::new(Core {
        backend,
        handle: AtomicPtr::new(ptr::NonNull::<u8>::dangling().as_ptr().cast()),
        lifecycle: AtomicU8::new(0),
        shutdown_notified: AtomicBool::new(false),
        events,
    });
    let (commands, commands_receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
    (Player { inner: Arc::new(Inner { core, commands }) }, commands_receiver, receiver)
}

#[test]
fn native_backend_rejects_renderer_leases_and_hides_raw_handle_without_changing_lifecycle() {
    let (player, _commands, _events) = player(Backend::native_window(1).unwrap());
    assert!(!player.inner.core.handle.load(Ordering::Acquire).is_null());
    for state in [0, CLOSING, CLOSING | STOPPED] {
        player.inner.core.lifecycle.store(state, Ordering::Release);
        assert!(player.lease_renderer().err().unwrap().contains("native window"));
        assert!(player.raw_handle().is_null());
        assert_eq!(player.inner.core.lifecycle.load(Ordering::Acquire), state);
    }
}

#[test]
fn default_renderer_lease_stays_exclusive_and_shutdown_survives_lease_drop() {
    let (player, _commands, _events) = player(Backend::RenderApi);
    assert!(!player.raw_handle().is_null());
    let lease = player.lease_renderer().unwrap();
    assert!(player.lease_renderer().err().unwrap().contains("already has a renderer"));
    drop(lease);
    let lease = player.lease_renderer().unwrap();
    player.shutdown();
    assert_eq!(player.inner.core.lifecycle.load(Ordering::Acquire), RENDERER | CLOSING);
    drop(lease);
    assert_eq!(player.inner.core.lifecycle.load(Ordering::Acquire), CLOSING);
    assert!(player.lease_renderer().err().unwrap().contains("shutting down"));
}
