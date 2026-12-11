use cine_core::{
    deduplicate_history, deduplicate_history_with_offset, export_m3u, format_time,
    is_local_path, parse_history, parse_m3u, remove_history_entry, same_playlist,
    serialize_history, HistoryEntry, PlaylistEntry,
};
use serde_json::{json, Value};

fn item(filename: &str, title: Option<&str>) -> PlaylistEntry {
    PlaylistEntry { filename: filename.into(), title: title.map(str::to_owned) }
}

fn history(path: &str, time: f64, marker: &str) -> HistoryEntry {
    HistoryEntry::from_raw(json!({ "path": path, "time": time, "marker": marker })).unwrap()
}

fn markers(entries: &[HistoryEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.raw["marker"].as_str().unwrap()).collect()
}

#[test]
fn export_matches_python_extended_m3u8_bytes_and_preserves_unicode() {
    let entries = vec![
        item("/films/千と千尋.mkv", Some("Ignored local metadata")),
        item(r"C:\Films\Amélie.2001.mp4", Some("Also ignored")),
        item("https://example.org/watch?v=42", Some("Live, café")),
        item("https://example.org/film.webm", None),
    ];
    let expected = concat!(
        "#EXTM3U\n",
        "#EXTINF:-1,千と千尋\n/films/千と千尋.mkv\n",
        "#EXTINF:-1,Amélie.2001\nC:\\Films\\Amélie.2001.mp4\n",
        "#EXTINF:-1,Live, café\nhttps://example.org/watch?v=42\n",
        "#EXTINF:-1,film\nhttps://example.org/film.webm\n",
    );
    assert_eq!(export_m3u(&entries).as_bytes(), expected.as_bytes());
    assert!(same_playlist(expected, &entries));
    assert_eq!(export_m3u(&[]), "#EXTM3U\n");
}

#[test]
fn parse_and_session_equality_use_ordered_filenames_not_titles_or_sets() {
    let saved = "#EXTM3U\r\n\r\n#EXTINF:123,Old title\r\n /a.mkv \r\n/b.mp4\r\n/a.mkv\r\n";
    assert_eq!(parse_m3u(saved), ["/a.mkv", "/b.mp4", "/a.mkv"]);
    let entries = vec![item("/a.mkv", None), item("/b.mp4", Some("New")), item("/a.mkv", None)];
    assert!(same_playlist(saved, &entries));
    assert!(!same_playlist(saved, &entries[..2]));
    let mut reordered = entries.clone();
    reordered.swap(0, 1);
    assert!(!same_playlist(saved, &reordered));
    assert!(same_playlist("", &[]));
    assert!(same_playlist("#EXTM3U\n", &[]));
    // Python checks startswith before strip: indented '#' is a filename.
    assert_eq!(parse_m3u("#comment\n  #literal\n\t\nrelative.mp4\n"), ["#literal", "relative.mp4"]);
}

#[test]
fn titles_follow_local_and_url_fallback_rules_on_either_host_os() {
    for (path, expected) in [
        ("/home/me/film.cut.mkv", "film.cut"),
        (r"D:\Videos\film.cut.mkv", "film.cut"),
        (r"\\server\share\film.mkv", "film"),
        ("file:///home/me/film.mkv", "film"),
        ("relative/no_extension", "no_extension"),
        ("/tmp/.hidden", ".hidden"),
        ("/tmp/...hidden", "...hidden"),
        ("/tmp/.hidden.ext", ".hidden"),
        ("/tmp/trailing.", "trailing"),
    ] {
        let entry = item(path, Some("Ignore for local paths"));
        assert_eq!(entry.display_title(), expected, "{path}");
        assert_eq!(entry.export_title(), expected, "{path}");
    }
    let url = "https://example.org/film.mp4?token=abc";
    assert_eq!(item(url, None).display_title(), url);
    assert_eq!(item(url, Some("")).export_title(), "film");
    assert_eq!(item(url, Some("Remote title")).display_title(), "Remote title");
    assert_eq!(item(url, Some("Remote title")).export_title(), "Remote title");
    assert_eq!(history("/tmp/file.mkv", 1.0, "x").display_title(), "file");
    assert_eq!(history(url, 1.0, "x").display_title(), url);
}

#[test]
fn local_path_classification_keeps_python_drive_and_scheme_rules() {
    for local in ["/a", "relative", r"C:\a", "C:/a", "x:anything", "file:///a", "FILE:///a", r"\\host\a", "1invalid:value"] {
        assert!(is_local_path(local), "{local}");
    }
    for remote in ["https://example.org/a", "rtsp://host/live", "magnet:?xt=x", "ytdl://id", "smb://host/a"] {
        assert!(!is_local_path(remote), "{remote}");
    }
}

#[test]
fn history_skips_bad_records_without_losing_later_valid_lines() {
    let source = concat!(
        "\nnot-json\n[]\nnull\n42\ntrue\n\"string\"\n",
        "{}\n{\"path\":\"a\"}\n{\"time\":1}\n",
        "{\"path\":null,\"time\":1}\n{\"path\":42,\"time\":1}\n",
        "{\"path\":\"a\",\"time\":\"1\"}\n",
        "{\"path\":\"a\",\"time\":true}\n",
        "{\"path\":\"a\",\"time\":null}\n",
        "{\"path\":\"a\",\"time\":1e9999}\n",
        "{\"path\":\"a\",\"time\":1e20}\n",
        "{\"path\":\"/valid.mkv\",\"time\":1700000000.125,\"title\":\"Valid\"}\n",
        "{broken}\n{\"path\":\"\",\"time\":-0.25}",
    );
    let entries = parse_history(source);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].path, "/valid.mkv");
    assert_eq!(entries[0].time, 1700000000.125);
    assert_eq!(entries[0].title.as_deref(), Some("Valid"));
    // Empty strings are string paths; do not silently impose a new path policy.
    assert_eq!(entries[1].path, "");
    assert_eq!(entries[1].time, -0.25);
}

#[test]
fn history_roundtrip_preserves_unknown_values_and_original_known_types() {
    let source = concat!(
        "{\"path\":\"D:\\\\Films\\\\雪.mkv\",\"time\":1700000000,",
        "\"title\":{\"unexpected\":true},\"position\":12.5,",
        "\"nested\":{\"a\":[null,true,\"é\",{\"x\":-12}]},",
        "\"huge\":1234567890123456789012345678901234567890,",
        "\"precise\":0.123456789012345678901234567890}\n",
        "{\"path\":\"https://host/a\",\"time\":1700000000.125,\"title\":null}\n",
        "{\"path\":\"/no-title\",\"time\":0}\n",
    );
    let before: Vec<Value> = source.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let entries = parse_history(source);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].title, None);
    let serialized = serialize_history(&entries);
    let after: Vec<Value> = serialized.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(before, after);
    assert!(serialized.contains("1234567890123456789012345678901234567890"));
    assert!(serialized.contains("0.123456789012345678901234567890"));
    assert!(serialized.contains('雪'));
    assert!(after[0]["time"].is_i64());
    assert!(after[1]["title"].is_null());
    assert!(after[2].get("title").is_none());
    assert!(serialized.ends_with('\n'));
    assert_eq!(serialize_history(&[]), "");
}

#[test]
fn history_edits_overlay_typed_fields_without_dropping_unknown_metadata() {
    let mut entries = parse_history("{\"path\":\"old\",\"time\":1,\"title\":\"Old\",\"extra\":{\"position\":42}}\n");
    entries[0].path = "new".into();
    entries[0].time = 2.125;
    entries[0].title = Some("New".into());
    let value: Value = serde_json::from_str(serialize_history(&entries).trim()).unwrap();
    assert_eq!(value, json!({"path":"new","time":2.125,"title":"New","extra":{"position":42}}));
    entries[0].title = None;
    let value: Value = serde_json::from_str(serialize_history(&entries).trim()).unwrap();
    assert!(value.get("title").is_none());
    assert_eq!(value["extra"], json!({"position":42}));
}

#[test]
fn dedup_is_last_line_wins_then_reverse_insertion_not_timestamp_sort() {
    let entries = vec![
        history("A", 10.0, "old A"),
        history("B", 20.0, "B"),
        history("A", 5.0, "last A with older timestamp"),
        history("A", 86_401.0, "A next day"),
        history("C", 1.0, "last inserted"),
    ];
    let result = deduplicate_history_with_offset(entries, 0);
    assert_eq!(markers(&result), ["last inserted", "A next day", "last A with older timestamp", "B"]);
    assert_eq!(result[2].time, 5.0);
    // Explicit save order is the reverse of the GUI list, retaining last-wins semantics.
    let file_order: Vec<_> = result.into_iter().rev().collect();
    let reparsed = parse_history(&serialize_history(&file_order));
    assert_eq!(markers(&deduplicate_history_with_offset(reparsed, 0)), ["last inserted", "A next day", "last A with older timestamp", "B"]);
}

#[test]
fn local_day_boundaries_use_fixed_offset_and_floor_negative_fractional_seconds() {
    let pair = || vec![history("same", 0.0, "first"), history("same", 3_600.0, "second")];
    assert_eq!(deduplicate_history_with_offset(pair(), 0).len(), 1);
    // UTC-00:30 puts the first event on the preceding local calendar day.
    assert_eq!(markers(&deduplicate_history_with_offset(pair(), -1_800)), ["second", "first"]);
    let pair = vec![history("same", -0.25, "before epoch"), history("same", 0.25, "after epoch")];
    assert_eq!(deduplicate_history_with_offset(pair.clone(), 0).len(), 2);
    assert_eq!(deduplicate_history_with_offset(pair, 3_600).len(), 1);
    assert!(deduplicate_history_with_offset(Vec::new(), 86_400).is_empty());
}

#[test]
fn dedup_preserves_exact_paths_and_does_not_apply_the_gui_100_row_limit() {
    let mut entries: Vec<_> = (0..125).map(|i| history(&format!("/film/{i}"), 1.0, "item")).collect();
    entries.push(history("/FILM/0", 1.0, "case distinct"));
    entries.push(history(r"\film\0", 1.0, "separator distinct"));
    let result = deduplicate_history(entries);
    assert_eq!(result.len(), 127);
    assert_eq!(result[0].path, r"\film\0");
    assert_eq!(result[1].path, "/FILM/0");
}

#[test]
fn parse_is_lossless_with_respect_to_duplicates_and_does_not_implicitly_compact() {
    let source = String::from("{\"path\":\"same\",\"time\":1}\n{\"path\":\"same\",\"time\":2}\n");
    let original = source.clone();
    let parsed = parse_history(&source);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].time, 1.0);
    assert_eq!(source, original);
    assert_eq!(deduplicate_history_with_offset(parsed, 0).len(), 1);
}

#[test]
fn deletion_matches_original_path_and_fractional_time_only() {
    let mut entries = parse_history(concat!(
        "{\"path\":\"A\",\"time\":1700000000.125,\"unknown\":1}\n",
        "{\"path\":\"A\",\"time\":1700000000.5,\"unknown\":2}\n",
        "{\"path\":\"B\",\"time\":1700000000.125,\"unknown\":3}\n",
        "{\"path\":\"A\",\"time\":1700000000.125,\"unknown\":4}\n",
        "{\"path\":\"A\",\"time\":1700000000,\"unknown\":5}\n",
        "{\"path\":\"A\",\"time\":1700000000.0,\"unknown\":6}\n",
    ));
    assert_eq!(remove_history_entry(&mut entries, "A", 1700000000.125), 2);
    assert_eq!(entries.iter().map(|entry| entry.raw["unknown"].as_u64().unwrap()).collect::<Vec<_>>(), [2, 3, 5, 6]);
    assert_eq!(remove_history_entry(&mut entries, "A", 1700000000.0), 2);
    assert_eq!(remove_history_entry(&mut entries, "missing", 1700000000.5), 0);
    assert_eq!(entries.len(), 2);
}

#[test]
fn format_time_matches_python_truncation_and_day_hour_boundaries() {
    for (seconds, expected) in [
        (0.0, "0:00"), (0.999, "0:00"), (59.999, "0:59"),
        (60.0, "1:00"), (3_599.9, "59:59"), (3_600.0, "1:00:00"),
        (86_399.9, "23:59:59"), (86_400.0, "1:00:00:00"),
        (183_845.9, "2:03:04:05"), (-0.5, "0:00"), (-1.9, "23:59:59"),
        (-86_400.0, "0:00"),
    ] {
        assert_eq!(format_time(seconds), expected, "{seconds}");
    }
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(format_time(invalid), "0:00");
    }
}
