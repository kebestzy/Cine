# cine-core

Rust 2021 data helpers for the Rust rewrite of Cine. This crate has no GTK,
libmpv, file I/O, or UI dependency. Source semantics were checked against
`src/save_session.py`, `src/playlist.py`, `src/history.py`, and `src/utils.py`.

The crate root exports:

- `PlaylistEntry { filename: String, title: Option<String> }`, with
  `display_title()` and `export_title()`. Local metadata titles are ignored;
  Windows and Linux separators work on either host. Remote row fallback is the
  full URL; remote export fallback is the basename without its final extension,
  matching the different Python code paths. Filenames are never normalized.
- `export_m3u(&[PlaylistEntry]) -> String`, `parse_m3u(&str) -> Vec<String>`, and
  `same_playlist(&str, &[PlaylistEntry]) -> bool`. Export is extended UTF-8 M3U8
  with duration `-1`; session equality checks ordered filenames and duplicates.
- `HistoryEntry { path: String, time: f64, title: Option<String>, raw: Value }`,
  `HistoryEntry::from_raw(Value) -> Option<HistoryEntry>`, and
  `HistoryEntry::display_title() -> String`. `raw` retains the full original
  object, including fields that future versions of mpv may add.
- `parse_history(&str) -> Vec<HistoryEntry>` skips invalid JSONL records, retains
  valid records in file order, and performs no compaction or persistence.
- `deduplicate_history(Vec<HistoryEntry>) -> Vec<HistoryEntry>` keeps the last
  record per local-day/path and returns surviving records in reverse insertion
  order, without the GUI's 100-row cap. It uses the current fixed local UTC
  offset, matching Python's `datetime.now().astimezone().tzinfo`, rather than
  applying historical daylight-saving rules. The deterministic variant
  `deduplicate_history_with_offset(entries, offset_seconds)` accepts seconds
  east of UTC.
- `serialize_history(&[HistoryEntry]) -> String` emits JSONL in supplied order.
  Unknown values, including arbitrary-precision numbers, survive. Typed field
  edits overlay the original object; unchanged original time/title values keep
  their JSON types. Formatting and key order may change. To save a deduplicated
  GUI list in file order, reverse it explicitly before serialization. Reading
  or deduplicating alone never causes a save.
- `remove_history_entry(&mut Vec<HistoryEntry>, path: &str, time: f64) -> usize`
  removes all original path/time matches. Pass the selected entry's original
  fractional timestamp and the original parsed records, not the day key or a
  rounded time.
- `format_time(f64) -> String` follows Python's truncation and minute/hour/day
  layout, including its negative modulo behavior. Non-finite input yields
  `0:00`; finite values beyond i64 seconds saturate.

`chrono = "0.4"` supplies local UTC offsets and checked calendar conversion;
`serde_json`'s `arbitrary_precision` feature prevents rounding unknown numeric
metadata. No other direct dependencies besides `serde` are used.

`tests/data_semantics.rs` covers exported bytes, Unicode, ordered session
comparison, path/URL title rules, malformed records, unknown nested and numeric
values, field edits, insertion-order deduplication, offset/day boundaries,
fractional identity deletion, and time formatting. Test execution is left to
parent CI, as requested; no local Rust toolchain commands were run.

Compatibility limits: timestamps outside chrono's calendar range are rejected;
typed timestamps and deletion identity use f64 precision as requested. Embedded
newlines in playlist paths/titles retain Python's verbatim export behavior and
cannot roundtrip through line-oriented M3U. The old Python dialog's implicit
history rewrite on display is intentionally absent from this pure parsing API.
