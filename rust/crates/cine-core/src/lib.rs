//! Data helpers shared by Cine frontends, plus serialized watch-history storage.
//!
//! Playlist behavior follows `src/save_session.py` and `src/playlist.py`; history
//! follows `src/history.py`, with invalid JSONL records skipped safely. Callers
//! decide explicitly when to persist a serialized result. File mutations live
//! exclusively in [`history_store`].

// Keep the shared history service identical to the GTK source while allowing
// its existing `cine_core::` paths to resolve inside this crate too.
extern crate self as cine_core;

pub mod history;
pub mod history_store;
pub mod playlist;
pub mod time;

pub use history::{
    deduplicate_history, deduplicate_history_with_offset, parse_history,
    remove_history_entry, serialize_history, HistoryEntry,
};
pub use playlist::{export_m3u, is_local_path, parse_m3u, same_playlist, PlaylistEntry};
pub use time::format_time;
