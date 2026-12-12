//! GTK-compatible profile and player policy, independent of native windows.
//!
//! Isolated profiles always use an explicit memory GSettings backend. A supplied
//! directory owns all their files; otherwise a unique directory is created under
//! the OS temporary directory. Temporary directories are retained so queued
//! history writes cannot race profile destruction. The caller may remove them
//! after draining history completions and shutting down mpv.
use gio::prelude::*;
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const SCHEMA: &str = "io.github.diegopvlk.Cine";
const SESSION: &str = "last-playlist/last-playlist.m3u8";

pub struct Profile {
    pub settings: gio::Settings,
    pub directory: PathBuf,
    isolated: bool,
    screenshots: Option<PathBuf>,
}

impl Profile {
    /// Open the existing Cine schema and initialize the GTK profile layout.
    /// Missing schema data is returned as an error instead of aborting in GLib.
    /// `isolated=false` intentionally uses the same persistent settings as GTK;
    /// a directory override changes files, not the schema's fixed settings path.
    pub fn open(directory: Option<PathBuf>, isolated: bool) -> Result<Self, String> {
        let schema = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(SCHEMA, true))
            .ok_or_else(|| format!("GSettings schema {SCHEMA} is not installed"))?;
        let settings = if isolated {
            let backend = gio::memory_settings_backend_new();
            gio::Settings::new_full(&schema, Some(&backend), None)
        } else {
            gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None)
        };
        let directory = match directory {
            Some(directory) => directory,
            None if isolated => temporary_directory().map_err(|error| error.to_string())?,
            None => glib::user_config_dir().join("cine"),
        };
        initialize_config(&directory).map_err(|error| format!("{}: {error}", directory.display()))?;
        let screenshots = if isolated {
            Some(directory.join("screenshots"))
        } else {
            glib::user_special_dir(glib::UserDirectory::Pictures)
                .map(|directory| directory.join("Cine Screenshots"))
        };
        // GTK treats an unavailable screenshot directory as nonfatal too.
        if let Some(directory) = &screenshots { let _ = fs::create_dir_all(directory); }
        Ok(Self { settings, directory, isolated, screenshots })
    }

    pub fn is_isolated(&self) -> bool { self.isolated }
    pub fn session_path(&self) -> PathBuf { self.directory.join(SESSION) }
    pub fn history_path(&self) -> PathBuf { self.directory.join("watch_history.jsonl") }
    pub fn input_path(&self) -> PathBuf { self.directory.join("input.conf") }

    /// GTK's startup options. The Player backend chooses its own native VO.
    /// No session/history files are written by this method. mpv history writing
    /// remains disabled; call the shared history service on FileLoaded instead.
    pub fn initial_options(&self) -> Vec<(String, String)> {
        let mut options: Vec<_> = [
            ("terminal", "no"), ("input-default-bindings", "no"),
            ("video-timing-offset", "0"), ("config", "yes"),
            ("load-scripts", "yes"), ("osc", "no"), ("keep-open", "yes"),
            ("audio-display", "embedded-first"), ("audio-file-auto", "fuzzy"),
            ("sub-auto", "fuzzy"),
            ("sub-file-paths", "sub:subs:subtitles:Sub:Subs:Subtitles:srt:srts:Srt:Srts"),
            ("volume-max", "150"), ("ytdl", "yes"), ("autocreate-playlist", "filter"),
            ("save-watch-history", "no"), ("osd-bar", "no"),
            ("screenshot-template", "cine_%n"),
        ].into_iter().map(|(key, value)| (key.into(), value.into())).collect();
        let settings = &self.settings;
        let font = native_subtitle_font(settings.string("subtitle-font").as_str());
        options.extend([
            ("config-dir".into(), self.directory.to_string_lossy().into_owned()),
            ("watch-history-path".into(), self.history_path().to_string_lossy().into_owned()),
            ("input-conf".into(), self.input_path().to_string_lossy().into_owned()),
            ("volume".into(), settings.int("volume").to_string()),
            ("sub-font".into(), font),
            ("sub-scale".into(), settings.double("subtitle-scale").to_string()),
            ("sub-color".into(), settings.string("subtitle-color").to_string()),
            ("slang".into(), settings.string("subtitle-languages").to_string()),
            ("alang".into(), settings.string("audio-languages").to_string()),
            ("hwdec".into(), yes_auto(settings.boolean("hwdec")).into()),
            ("auto-window-resize".into(), yes_no(settings.boolean("auto-window-resize")).into()),

            ("save-position-on-quit".into(), yes_no(settings.boolean("save-video-position")).into()),
        ]);
        if self.isolated {
            options.push(("watch-later-directory".into(), self.directory.join("watch_later").to_string_lossy().into_owned()));
        }
        options.extend(self.live_options("subtitle-bg", None));
        options.extend(memory_options());
        if let Some(directory) = &self.screenshots {
            options.push(("screenshot-directory".into(), directory.to_string_lossy().into_owned()));
        }
        options
    }

    /// Call once after Player creation, before loading media. As in GTK, retain
    /// preferences from mpv.conf while enforcing the shared writer and RAM caps.
    /// Load built-in bindings first so the user's input.conf can override them.
    pub fn initialize_player(&self, player: &cine_mpv::Player) {
        player.set("save-watch-history", "no");
        if self.isolated {
            player.set("watch-later-directory", &self.directory.join("watch_later").to_string_lossy());
        }
        for (key, value) in memory_options() { player.set(&key, &value); }
        player.command(&["load-input-conf", &format!("memory://{}", include_str!("../../cine-app/src/input.conf"))]);
        player.command(&["load-input-conf", &self.input_path().to_string_lossy()]);
        for option in ["vid", "aid", "volume", "sub-scale", "ab-loop-a", "ab-loop-b"] {
            player.command(&["change-list", "watch-later-options", "remove", option]);
        }
        self.apply_loop(player);
        if self.settings.boolean("normalize-volume") {
            player.command(&["af", "add", "@cine_loudnorm:lavfi=[loudnorm=I=-20]"]);
        }
    }

    /// Apply one changed GSettings key using the GTK preference mappings.
    /// For hwdec, `current` is the latest observed hwdec string or string array.
    pub fn apply_setting(&self, player: &cine_mpv::Player, key: &str, current: Option<&Value>) {
        for (name, value) in self.live_options(key, current) { player.set(&name, &value); }
        if key == "normalize-volume" {
            // Remove the named filter before adding it, making full reapplication
            // idempotent without affecting the user's other audio filters.
            player.command(&["af", "remove", "@cine_loudnorm"]);
            if self.settings.boolean(key) {
                player.command(&["af", "add", "@cine_loudnorm:lavfi=[loudnorm=I=-20]"]);
            }
        }
        if key == "loop-state" { self.apply_loop(player); }
    }

    fn apply_loop(&self, player: &cine_mpv::Player) {
        let state = self.settings.string("loop-state");
        player.set("loop-playlist", if state == "playlist" { "inf" } else { "no" });
        player.set("loop-file", if state == "file" { "inf" } else { "no" });
    }

    fn live_options(&self, key: &str, current: Option<&Value>) -> Vec<(String, String)> {
        let settings = &self.settings;
        let pair = |key: &str, value: String| vec![(key.to_owned(), value)];
        match key {
            "subtitle-color" => pair("sub-color", settings.string(key).to_string()),
            "subtitle-font" => pair("sub-font", native_subtitle_font(settings.string(key).as_str())),
            "subtitle-scale" => pair("sub-scale", settings.double(key).to_string()),
            "subtitle-languages" => pair("slang", settings.string(key).to_string()),
            "audio-languages" => pair("alang", settings.string(key).to_string()),
            "volume" => pair("volume", settings.int(key).to_string()),
            "subtitle-bg" | "subtitle-bg-color" => {
                let bg = settings.boolean("subtitle-bg");
                let background = settings.string("subtitle-bg-color").to_string();
                let mut options = vec![
                    ("sub-border-style".into(), border_style(bg).into()),
                    ("sub-shadow-offset".into(), if bg { "8" } else { "0.6" }.into()),
                    ("sub-back-color".into(), if bg { background.clone() } else { "#97000000".into() }),
                    ("sub-border-color".into(), if bg { background } else { "#B6000000".into() }),
                ];
                if !bg { options.push(("sub-shadow-color".into(), "#97000000".into())); }
                options
            }
            "save-video-position" => pair("save-position-on-quit", yes_no(settings.boolean(key)).into()),
            "auto-window-resize" => pair("auto-window-resize", yes_no(settings.boolean(key)).into()),
            "hwdec" => {
                let mut drivers: Vec<String> = match current {
                    Some(Value::Array(values)) => values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect(),
                    Some(Value::String(value)) => value.split(',').filter(|driver| !driver.is_empty()).map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                drivers.retain(|driver| driver != "auto" && driver != "no");
                if settings.boolean(key) { drivers.push("auto".into()); } else { drivers.insert(0, "no".into()); }
                pair("hwdec", drivers.join(","))
            }
            _ => Vec::new(),
        }
    }

    /// Persist mpv's playlist JSON using the same filtering and M3U exporter as
    /// GTK. An empty playlist clears the file. After success the UI should queue
    /// `write-watch-later-config` on its Player, then display its session toast.
    pub fn save_session(&self, playlist: &Value) -> Result<(), String> {
        save_session(&self.session_path(), playlist).map_err(|error| error.to_string())
    }

    /// An unrelated or empty window must not overwrite an explicitly saved
    /// session. Like GTK, only that same playlist receives session watch-later.
    pub fn matches_saved_session(&self, playlist: &Value) -> bool {
        let Some(items) = playlist.as_array() else { return false; };
        let current: Vec<_> = items.iter().filter_map(|item|item["filename"].as_str()).collect();
        !current.is_empty() && self.restore_session().is_ok_and(|saved| saved == current)
    }

    pub fn clear_session(&self) -> Result<(), String> {
        self.save_session(&Value::Null)
    }

    /// Read ordered filenames, retaining duplicates, URLs and original spelling.
    /// The application decides whether this is the first window and whether the
    /// save-session setting permits automatic restoration.
    pub fn restore_session(&self) -> Result<Vec<String>, String> {
        match fs::read_to_string(self.session_path()) {
            Ok(text) => Ok(cine_core::parse_m3u(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Queue a loaded-media record. Drain the completion before process exit.
    /// mpv's save-watch-history must remain disabled in every Rust window.
    pub fn append_history(&self, entry: Value) -> async_channel::Receiver<Result<(), String>> {
        cine_core::history_store::append(self.history_path(), entry)
    }
}

fn native_subtitle_font(font: &str) -> String {
    if cfg!(windows) && font.starts_with("Adwaita Sans") { "Segoe UI Semibold".into() } else { font.into() }
}
fn yes_no(value: bool) -> &'static str { if value { "yes" } else { "no" } }
fn yes_auto(value: bool) -> &'static str { if value { "auto" } else { "no" } }
fn border_style(background: bool) -> &'static str {
    if background { "background-box" } else { "outline-and-shadow" }
}

fn memory_options() -> Vec<(String, String)> {
    let threads = std::thread::available_parallelism().map(|n| n.get().min(8)).unwrap_or(4);
    vec![
        ("demuxer-max-bytes".into(), "33554432".into()),
        ("demuxer-max-back-bytes".into(), "16777216".into()),
        ("vd-lavc-threads".into(), threads.to_string()),
    ]
}

// Keep this migration and non-truncating initialization aligned with GTK's
// context::initialize_config. Existing scripts, input and malformed history stay.
fn initialize_config(config: &Path) -> io::Result<()> {
    fs::create_dir_all(config.join("last-playlist"))?;
    let legacy = config.join("last-playlist.m3u8");
    let session = config.join(SESSION);
    if legacy.exists() && !session.exists() { fs::rename(legacy, &session)?; }
    for path in [config.join("mpv.conf"), config.join("input.conf"), config.join("watch_history.jsonl"), session] {
        OpenOptions::new().create(true).append(true).open(path)?;
    }
    Ok(())
}

fn temporary_directory() -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("cine-native-{}-{id}", std::process::id()));
        match fs::create_dir(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

fn save_session(path: &Path, playlist: &Value) -> io::Result<()> {
    let entries: Vec<cine_core::PlaylistEntry> = playlist.as_array().into_iter().flatten()
        .filter_map(|item| serde_json::from_value(item.clone()).ok()).collect();
    let output = if entries.is_empty() { String::new() } else { cine_core::export_m3u(&entries) };
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    fs::write(path, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Temp(PathBuf);
    impl Temp { fn new() -> Self { Self(temporary_directory().unwrap()) } }
    impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    #[test]
    fn config_migrates_legacy_session_and_never_truncates_files() {
        let temp = Temp::new();
        fs::write(temp.0.join("last-playlist.m3u8"), "#EXTM3U\nlegacy.mkv\n").unwrap();
        fs::write(temp.0.join("mpv.conf"), "volume=73\n").unwrap();
        fs::write(temp.0.join("input.conf"), "q quit\n").unwrap();
        fs::write(temp.0.join("watch_history.jsonl"), b"malformed\n\xff").unwrap();
        initialize_config(&temp.0).unwrap();
        assert!(!temp.0.join("last-playlist.m3u8").exists());
        assert_eq!(fs::read_to_string(temp.0.join(SESSION)).unwrap(), "#EXTM3U\nlegacy.mkv\n");
        fs::write(temp.0.join("last-playlist.m3u8"), "older.mkv").unwrap();
        initialize_config(&temp.0).unwrap();
        assert_eq!(fs::read_to_string(temp.0.join(SESSION)).unwrap(), "#EXTM3U\nlegacy.mkv\n");
        assert_eq!(fs::read_to_string(temp.0.join("last-playlist.m3u8")).unwrap(), "older.mkv");
        assert_eq!(fs::read_to_string(temp.0.join("mpv.conf")).unwrap(), "volume=73\n");
        assert_eq!(fs::read_to_string(temp.0.join("input.conf")).unwrap(), "q quit\n");
        assert_eq!(fs::read(temp.0.join("watch_history.jsonl")).unwrap(), b"malformed\n\xff");
    }

    #[test]
    fn session_exports_valid_items_and_preserves_paths_and_duplicates() {
        let temp = Temp::new();
        let path = temp.0.join(SESSION);
        let local = r"C:\映像\movie.mkv";
        let url = "https://example.org/watch?v=a&token=b";
        save_session(&path, &json!([
            {"filename":local,"id":1,"current":true},
            {"filename":url,"title":"Remote title"},
            {"filename":local}, {"missing":"filename"}, null
        ])).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(cine_core::parse_m3u(&text), vec![local, url, local]);
        assert!(text.contains("#EXTINF:-1,Remote title\n"));
        save_session(&path, &json!([])).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"");
        save_session(&path, &Value::Null).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"");
    }

    // Requires the same compiled schema shipped with the application. No test
    // changes process-wide GSETTINGS_BACKEND or accesses persistent settings.
    #[test]
    fn isolated_profiles_use_schema_defaults_and_independent_memory_backends() {
        let first_dir = Temp::new();
        let second_dir = Temp::new();
        let first = Profile::open(Some(first_dir.0.clone()), true).unwrap();
        first.settings.set_int("volume", 37).unwrap();
        first.settings.set_boolean("subtitle-bg", true).unwrap();
        first.settings.set_string("subtitle-bg-color", "#aa112233").unwrap();
        let second = Profile::open(Some(second_dir.0.clone()), true).unwrap();
        assert_eq!(second.settings.int("volume"), 100);
        assert!(!second.settings.boolean("subtitle-bg"));
        assert_eq!(first.settings.int("volume"), 37);
        let options: std::collections::HashMap<_, _> = first.initial_options().into_iter().collect();
        assert_eq!(options["config"], "yes");
        assert_eq!(options["save-watch-history"], "no");
        assert_eq!(options["volume"], "37");
        assert_eq!(options["sub-border-style"], "background-box");
        assert_eq!(options["sub-shadow-offset"], "8");
        assert_eq!(options["sub-border-color"], "#aa112233");
        assert_eq!(PathBuf::from(&options["config-dir"]), first_dir.0);
        assert_eq!(PathBuf::from(&options["watch-later-directory"]), first.directory.join("watch_later"));
        assert!(PathBuf::from(&options["screenshot-directory"]).starts_with(&first.directory));
        assert_eq!(PathBuf::from(&options["input-conf"]), first.input_path());
        let live: std::collections::HashMap<_, _> = first.live_options("subtitle-bg", None).into_iter().collect();
        assert_eq!(live["sub-border-style"], "background-box");
        assert_eq!(live["sub-back-color"], "#aa112233");
        assert_eq!(live["sub-border-color"], "#aa112233");
        let drivers = json!(["no", "d3d11va", "auto"]);
        assert_eq!(first.live_options("hwdec", Some(&drivers))[0].1, "d3d11va,auto");
        first.settings.set_boolean("hwdec", false).unwrap();
        assert_eq!(first.live_options("hwdec", Some(&drivers))[0].1, "no,d3d11va");
        first.save_session(&json!([{"filename":"movie.mkv"}])).unwrap();
        assert_eq!(first.restore_session().unwrap(), vec!["movie.mkv"]);
        assert!(first.matches_saved_session(&json!([{"filename":"movie.mkv"}])));
        assert!(!first.matches_saved_session(&json!([])));
        assert!(!first.matches_saved_session(&json!([{"filename":"other.mkv"}])));
        assert!(second.restore_session().unwrap().is_empty());
        first.clear_session().unwrap();
        assert!(first.restore_session().unwrap().is_empty());
        first.append_history(json!({"path":"movie.mkv","time":1.25}))
            .recv_blocking().unwrap().unwrap();
        assert!(fs::read(second.history_path()).unwrap().is_empty());
        assert_eq!(cine_core::parse_history(&fs::read_to_string(first.history_path()).unwrap()).len(), 1);
    }

    #[test]
    fn default_isolated_directory_is_unique_and_all_paths_stay_inside_it() {
        let first = Profile::open(None, true).unwrap();
        let first_temp = Temp(first.directory.clone());
        let second = Profile::open(None, true).unwrap();
        let second_temp = Temp(second.directory.clone());
        assert_ne!(first_temp.0, second_temp.0);
        assert_ne!(first.directory, glib::user_config_dir().join("cine"));
        assert!(first.session_path().starts_with(&first.directory));
        assert!(first.history_path().starts_with(&first.directory));
        assert!(first.input_path().starts_with(&first.directory));
        assert!(first.is_isolated());
    }
}
