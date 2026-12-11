use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

#[derive(Clone)]
pub struct UiContext {
    pub window: gtk::Window,
    pub player: cine_mpv::Player,
    pub settings: gio::Settings,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub properties: Rc<RefCell<HashMap<String, serde_json::Value>>>,
}

impl UiContext {
    pub fn command(&self, args: &[&str]) {
        self.player.command(args);
    }
    pub fn set(&self, name: &str, value: &str) {
        self.player.set(name, value);
    }
    pub fn value(&self, name: &str) -> serde_json::Value {
        self.properties.borrow().get(name).cloned().unwrap_or_default()
    }
    pub fn toast(&self, message: &str) {
        if let Some(window) = self.window.downcast_ref::<crate::window::CineWindow>() {
            window.toast(message);
        }
    }
    pub fn open(&self, paths: &[String], append: bool) {
        if !append {
            if let Some(app) = self.window.application() {
                for window in app.windows() {
                    if window != self.window {
                        if let Some(other) = window.downcast_ref::<crate::window::CineWindow>() {
                            other.pause();
                        }
                    }
                }
            }
        }
        for (index, path) in paths.iter().enumerate() {
            let mode = if append || index > 0 { "append-play" } else { "replace" };
            self.command(&["loadfile", path, mode]);
        }
        self.window.present();
    }
    pub fn save_session(&self) {
        let entries = self.value("playlist").as_array().cloned().unwrap_or_default();
        let mut output = String::new();
        if !entries.is_empty() {
            output.push_str("#EXTM3U\n");
            for item in entries {
                let Some(path) = item["filename"].as_str() else { continue };
                let title = item["title"].as_str().unwrap_or(path);
                output.push_str(&format!("#EXTINF:-1,{}\n{}\n", title.replace(['\r', '\n'], " "), path));
            }
        }
        let directory = self.config_dir.join("last-playlist");
        if let Err(error) = std::fs::create_dir_all(&directory).and_then(|_| std::fs::write(directory.join("last-playlist.m3u8"), output)) {
            self.toast(&format!("Could not save session: {error}"));
        } else {
            self.command(&["write-watch-later-config"]);
            self.toast(&gettextrs::gettext("Session Saved"));
        }
    }
    pub fn clear_session(&self) {
        if let Err(error) = std::fs::write(self.config_dir.join("last-playlist/last-playlist.m3u8"), "") {
            self.toast(&format!("Could not clear session: {error}"));
            return;
        }
        self.command(&["stop"]);
    }
}

pub fn paths() -> (PathBuf, PathBuf) {
    let config = glib::user_config_dir().join("cine");
    let executable = std::env::current_exe().unwrap_or_default();
    let root = executable.parent().and_then(|p| p.parent()).unwrap_or_else(|| std::path::Path::new("."));
    let data = if cfg!(windows) { root.join("share") } else {
        std::env::var_os("CINE_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/usr/share"))
    };
    (config, data)
}

pub fn initialize_config(config: &std::path::Path) -> std::io::Result<()> {
    use std::fs::{create_dir_all, OpenOptions};
    create_dir_all(config.join("last-playlist"))?;
    let legacy = config.join("last-playlist.m3u8");
    let session = config.join("last-playlist/last-playlist.m3u8");
    if legacy.exists() && !session.exists() { std::fs::rename(legacy, &session)?; }
    for path in [config.join("mpv.conf"), config.join("input.conf"), config.join("watch_history.jsonl"), session] {
        OpenOptions::new().create(true).append(true).open(path)?;
    }
    Ok(())
}
