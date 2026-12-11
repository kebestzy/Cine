fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // mpv.pc versions the client API, not the mpv application release.
    // 1.108 corresponds to mpv 0.33; API 2.x is also supported.
    pkg_config::Config::new()
        .atleast_version("1.108.0")
        .probe("mpv")
        .expect("libmpv >= client API 1.108 is required (provide mpv.pc via PKG_CONFIG_PATH)");
}
