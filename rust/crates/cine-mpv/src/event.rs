use crate::{ffi, property};
use serde_json::Value;
use std::ffi::CStr;

/// Every payload is owned; it remains valid across later libmpv calls.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Property { name: String, value: Value },
    Log(String),
    FileLoaded,
    /// Native file lifecycle identity, copied before the next mpv_wait_event.
    StartFile { playlist_entry_id: i64 },
    /// Worker snapshot at FileLoaded. Path/title are read before another event
    /// is consumed, so frontends need not attribute stale observer properties.
    LoadedMedia { playlist_entry_id: Option<i64>, path: String, title: String },
    /// Shutdown has started. Release the renderer on its GL context; receiver
    /// closure after draining queued events acknowledges completed core teardown.
    Shutdown,
    Error(String),
}

pub(crate) fn error(operation: &str, code: i32) -> String {
    // mpv_error_string has no handle parameter and returns static storage.
    let description = unsafe {
        let ptr = ffi::mpv_error_string(code);
        if ptr.is_null() {
            "unknown libmpv error".into()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    };
    format!("{operation}: {description} ({code})")
}

/// # Safety
/// Event data is borrowed from mpv_wait_event and must not have been invalidated.
pub(crate) unsafe fn decode(event: &ffi::MpvEvent) -> Result<Option<Event>, String> {
    unsafe {
        match event.event_id {
            ffi::EVENT_PROPERTY_CHANGE | ffi::EVENT_GET_PROPERTY_REPLY => {
                let data = event.data.cast::<ffi::EventProperty>().as_ref()
                    .ok_or("null mpv property event")?;
                let name = property::text(data.name);
                let value = if data.format == ffi::FORMAT_NONE {
                    Value::Null
                } else if data.format == ffi::FORMAT_NODE {
                    let node = data.data.cast::<ffi::Node>().as_ref()
                        .ok_or("null mpv property node")?;
                    property::decode(node)?
                } else {
                    return Err(format!("property {name}: expected NODE, received format {}", data.format));
                };
                Ok(Some(Event::Property { name, value }))
            }
            ffi::EVENT_LOG_MESSAGE => {
                let log = event.data.cast::<ffi::EventLogMessage>().as_ref()
                    .ok_or("null mpv log event")?;
                Ok(Some(Event::Log(format!("[{}] {}: {}", property::text(log.prefix),
                    property::text(log.level), property::text(log.text).trim_end()))))
            }
            ffi::EVENT_START_FILE => {
                let start = event.data.cast::<ffi::EventStartFile>().as_ref()
                    .ok_or("null mpv start-file event")?;
                Ok(Some(Event::StartFile { playlist_entry_id: start.playlist_entry_id }))
            }
            ffi::EVENT_FILE_LOADED => Ok(Some(Event::FileLoaded)),
            ffi::EVENT_END_FILE => {
                let end = event.data.cast::<ffi::EventEndFile>().as_ref()
                    .ok_or("null mpv end-file event")?;
                Ok((end.error < 0).then(|| Event::Error(error("playback", end.error))))
            }
            _ => Ok(None),
        }
    }
}
