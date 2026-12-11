use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// An mpv playlist item, retaining its filename/URL without normalization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistEntry {
    /// Original mpv `filename`, including its spelling, separators, and URL query.
    pub filename: String,
    /// Optional mpv metadata title. Empty strings behave like a missing title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl PlaylistEntry {
    /// Row title: local file stem, or a remote title falling back to the full URL.
    /// Unlike export, remote rows preserve the full URL when no title is known.
    pub fn display_title(&self) -> &str {
        if is_local_path(&self.filename) {
            file_stem(&self.filename)
        } else {
            self.title
                .as_deref()
                .filter(|title| !title.is_empty())
                .unwrap_or(&self.filename)
        }
    }

    /// Extended M3U title: local stem, or remote metadata title/stem fallback.
    pub fn export_title(&self) -> &str {
        if !is_local_path(&self.filename) {
            if let Some(title) = self.title.as_deref().filter(|title| !title.is_empty()) {
                return title;
            }
        }
        file_stem(&self.filename)
    }
}

/// Python `utils.is_local_path` semantics: absent, `file`, or one-letter schemes
/// are local. Drive-letter paths therefore work independently of the host OS.
pub fn is_local_path(path: &str) -> bool {
    let path = path.trim_start_matches(|ch: char| ch <= ' ');
    let Some((scheme, _)) = path.split_once(':') else {
        return true;
    };
    let valid_scheme = scheme
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && scheme
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"+-.".contains(&ch));
    !valid_scheme || scheme.len() == 1 || scheme.eq_ignore_ascii_case("file")
}

// os.path.splitext semantics for leading dots, with either OS's path separator.
// Deliberately do not URL-decode or strip queries: the Python exporter applies
// basename/splitext directly to the original filename string, including URLs.
fn file_stem(filename: &str) -> &str {
    let basename = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    match basename.rfind('.') {
        Some(dot) if basename[..dot].chars().any(|ch| ch != '.') => &basename[..dot],
        _ => basename,
    }
}

/// Export UTF-8 extended M3U8 text, including `#EXTM3U`, unknown duration `-1`,
/// and a trailing newline. Empty playlists produce just the header. As in Python,
/// titles and filenames are written verbatim; embedded newlines cannot roundtrip.
pub fn export_m3u(entries: &[PlaylistEntry]) -> String {
    let mut text = String::from("#EXTM3U\n");
    for entry in entries {
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "#EXTINF:-1,{}\n{}",
            entry.export_title(),
            entry.filename
        );
    }
    text
}

/// Parse saved-session filenames in order, retaining duplicates. Like Python's
/// comparison helper, trim each nonempty filename but recognize comments only
/// when `#` is the very first character of the original line. No file I/O occurs.
pub fn parse_m3u(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Compare only ordered filenames, ignoring titles and extended M3U metadata.
/// The caller handles the save-session setting and missing-file errors.
pub fn same_playlist(saved: &str, entries: &[PlaylistEntry]) -> bool {
    parse_m3u(saved)
        .iter()
        .map(String::as_str)
        .eq(entries.iter().map(|entry| entry.filename.as_str()))
}
