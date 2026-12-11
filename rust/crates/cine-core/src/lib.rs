//! Pure data helpers shared by Cine frontends. No function opens or writes files.
//!
//! Playlist behavior follows `src/save_session.py` and `src/playlist.py`; history
//! follows `src/history.py`, with invalid JSONL records skipped safely. Callers
//! decide explicitly when to persist a serialized result.

pub mod history;
pub mod playlist;
pub mod time;

pub use history::{
    deduplicate_history, deduplicate_history_with_offset, parse_history,
    remove_history_entry, serialize_history, HistoryEntry,
};
pub use playlist::{export_m3u, is_local_path, parse_m3u, same_playlist, PlaylistEntry};
pub use time::format_time;
