use crate::playlist::PlaylistEntry;
use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use serde_json::Value;
use std::collections::HashMap;

/// A valid watch-history JSONL object with convenient typed projections.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    /// Original path or URL, never canonicalized or decoded.
    pub path: String,
    /// Finite Unix timestamp in seconds; fractional seconds are significant for
    /// deletion. Parsed timestamps must fit chrono's supported date range.
    pub time: f64,
    /// String-valued title, if present. Non-string titles remain intact in `raw`.
    pub title: Option<String>,
    /// Complete original JSON object, including path/time/title and unknown
    /// fields. Arbitrary-precision JSON numbers preserve unknown numeric values.
    /// Serialization overlays edited typed fields, retaining original values of
    /// unedited fields (including integer timestamps and unusual title values).
    pub raw: Value,
}

impl HistoryEntry {
    /// Validate an original JSON object without discarding its unknown fields.
    pub fn from_raw(raw: Value) -> Option<Self> {
        let object = raw.as_object()?;
        let path = object.get("path")?.as_str()?.to_owned();
        let time = object.get("time")?.as_f64()?;
        timestamp(time)?;
        let title = object.get("title").and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            path,
            time,
            title,
            raw,
        })
    }

    /// History row title, matching Python: local stem, or title/full remote URL.
    pub fn display_title(&self) -> String {
        PlaylistEntry {
            filename: self.path.clone(),
            title: self.title.clone(),
        }
        .display_title()
        .to_owned()
    }

    fn json(&self) -> Value {
        let mut object = self.raw.as_object().cloned().unwrap_or_default();
        if object.get("path").and_then(Value::as_str) != Some(self.path.as_str()) {
            object.insert("path".into(), Value::String(self.path.clone()));
        }
        if object.get("time").and_then(Value::as_f64) != Some(self.time) {
            object.insert("time".into(), Value::from(self.time));
        }
        if object.get("title").and_then(Value::as_str) != self.title.as_deref() {
            match &self.title {
                Some(title) => {
                    object.insert("title".into(), Value::String(title.clone()));
                }
                None => {
                    object.remove("title");
                }
            }
        }
        Value::Object(object)
    }
}

// Flooring, rather than truncation, is necessary for negative fractional Unix
// timestamps. Calendar grouping needs only the containing second, not nanos.
fn timestamp(time: f64) -> Option<DateTime<Utc>> {
    if !time.is_finite() {
        return None;
    }
    DateTime::<Utc>::from_timestamp(time.floor() as i64, 0)
}

/// Parse independent JSONL records in file order. Skip blank, malformed,
/// non-object, missing-field, wrongly typed, and out-of-range timestamp records.
/// This function neither deduplicates nor rewrites the caller's history file.
pub fn parse_history(text: &str) -> Vec<HistoryEntry> {
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .filter_map(HistoryEntry::from_raw)
        .collect()
}

pub(crate) fn local_day(time: f64, offset_seconds: i32) -> Option<NaiveDate> {
    timestamp(time)?
        .naive_utc()
        .checked_add_signed(Duration::seconds(i64::from(offset_seconds)))
        .map(|date| date.date())
}

/// Keep the last input record for each (local calendar day, exact path), then
/// reverse surviving insertion order. This is intentionally not timestamp sort.
/// Match Python's `datetime.now().astimezone().tzinfo`: capture the current local
/// UTC offset once and apply that fixed offset even to older history records.
/// No 100-row GUI limit is applied and no persistence occurs.
pub fn deduplicate_history(entries: Vec<HistoryEntry>) -> Vec<HistoryEntry> {
    let offset = Local::now().offset().local_minus_utc();
    deduplicate_history_with_offset(entries, offset)
}

/// Deterministic variant of [`deduplicate_history`] using seconds east of UTC.
/// Useful for tests and for frontends supplying their own timezone context.
/// Offsets outside (-86400, 86400) yield no entries. Invalid manually constructed
/// timestamps and dates that overflow after offset adjustment are skipped.
pub fn deduplicate_history_with_offset(
    entries: Vec<HistoryEntry>,
    offset_seconds: i32,
) -> Vec<HistoryEntry> {
    if !(-86_399..=86_399).contains(&offset_seconds) {
        return Vec::new();
    }
    let mut last_index = HashMap::new();
    let mut keyed = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        if let Some(day) = local_day(entry.time, offset_seconds) {
            let key = (day, entry.path.clone());
            last_index.insert(key.clone(), index);
            keyed.push((index, key, entry));
        }
    }
    keyed
        .into_iter()
        .rev()
        .filter_map(|(index, key, entry)| {
            (last_index.get(&key) == Some(&index)).then_some(entry)
        })
        .collect()
}

/// Serialize JSONL in the supplied order, retaining unknown field values and
/// original known values unless their typed projections were edited. Each object
/// ends in a newline; an empty slice yields an empty string. JSON whitespace and
/// object key order are not retained. When persisting a deduplicated display
/// list, reverse it first to restore file insertion order.
///
/// Manually created/edited entries must have finite, supported timestamps and
/// `raw` should be an object (use [`HistoryEntry::from_raw`] for validation).
pub fn serialize_history(entries: &[HistoryEntry]) -> String {
    let mut text = String::new();
    for entry in entries {
        text.push_str(&entry.json().to_string());
        text.push('\n');
    }
    text
}

/// Remove all records matching the original exact path and numeric timestamp,
/// returning the number removed. Never use a rounded display time or day key:
/// two plays on the same day with different fractional timestamps are distinct.
/// Integer and floating representations of the same timestamp compare equal,
/// as in Python. Use the original parsed vector to retain hidden duplicates.
pub fn remove_history_entry(entries: &mut Vec<HistoryEntry>, path: &str, time: f64) -> usize {
    let before = entries.len();
    entries.retain(|entry| entry.path != path || entry.time != time);
    before - entries.len()
}
