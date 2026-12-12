use crate::ffi;
use serde_json::{Map, Number, Value};
use std::ffi::{c_char, CStr};
use std::slice;

const MAX_DEPTH: usize = 64;
const MAX_VALUES: usize = 1_000_000;

/// Copy a borrowed mpv node recursively. Never free event-owned nodes.
///
/// # Safety
/// `node` and all pointers selected by its format must be valid and remain
/// readable for the call (normally until the next mpv_wait_event).
pub(crate) unsafe fn decode(node: &ffi::Node) -> Result<Value, String> {
    let mut budget = MAX_VALUES;
    unsafe { decode_inner(node, 0, &mut budget) }
}

unsafe fn decode_inner(node: &ffi::Node, depth: usize, budget: &mut usize) -> Result<Value, String> {
    if depth > MAX_DEPTH || *budget == 0 {
        return Err("mpv node exceeds decoding depth or size limit".into());
    }
    *budget -= 1;
    // SAFETY: libmpv selects the active union member through node.format.
    unsafe {
        match node.format {
            ffi::FORMAT_NONE => Ok(Value::Null),
            ffi::FORMAT_STRING | ffi::FORMAT_OSD_STRING => Ok(Value::String(text(node.u.string))),
            ffi::FORMAT_FLAG => Ok(Value::Bool(node.u.flag != 0)),
            ffi::FORMAT_INT64 => Ok(Value::Number(Number::from(node.u.int64))),
            // JSON has no infinities/NaN; use null rather than corrupting the stream.
            ffi::FORMAT_DOUBLE => Ok(Number::from_f64(node.u.double).map(Value::Number).unwrap_or(Value::Null)),
            ffi::FORMAT_NODE_ARRAY | ffi::FORMAT_NODE_MAP => {
                let list = node.u.list.as_ref().ok_or("null mpv node list")?;
                let count = usize::try_from(list.num).map_err(|_| "negative mpv node list length")?;
                if count > *budget {
                    return Err("mpv node list exceeds decoding size limit".into());
                }
                if count == 0 {
                    return Ok(if node.format == ffi::FORMAT_NODE_MAP {
                        Value::Object(Map::new())
                    } else {
                        Value::Array(Vec::new())
                    });
                }
                if list.values.is_null() {
                    return Err("null mpv node values".into());
                }
                let values = slice::from_raw_parts(list.values, count);
                if node.format == ffi::FORMAT_NODE_MAP {
                    if list.keys.is_null() {
                        return Err("null mpv node keys".into());
                    }
                    let keys = slice::from_raw_parts(list.keys, count);
                    let mut result = Map::new();
                    for (key, value) in keys.iter().zip(values) {
                        if key.is_null() {
                            return Err("null mpv map key".into());
                        }
                        result.insert(text(*key), decode_inner(value, depth + 1, budget)?);
                    }
                    Ok(Value::Object(result))
                } else {
                    values.iter().map(|n| decode_inner(n, depth + 1, budget))
                        .collect::<Result<Vec<_>, _>>().map(Value::Array)
                }
            }
            ffi::FORMAT_BYTE_ARRAY => {
                let bytes = node.u.byte_array.as_ref().ok_or("null mpv byte array")?;
                if bytes.size > *budget {
                    return Err("mpv byte array exceeds decoding size limit".into());
                }
                *budget -= bytes.size;
                if bytes.size == 0 {
                    return Ok(Value::Array(Vec::new()));
                }
                if bytes.data.is_null() {
                    return Err("null mpv byte array data".into());
                }
                Ok(Value::Array(slice::from_raw_parts(bytes.data.cast::<u8>(), bytes.size)
                    .iter().map(|&b| Value::Number(b.into())).collect()))
            }
            format => Err(format!("unsupported mpv node format {format}")),
        }
    }
}

/// Null strings are treated as absent/empty. Invalid UTF-8 is replaced, as
/// filesystem paths and metadata may contain arbitrary bytes on Unix.
/// # Safety
/// A non-null pointer must refer to a live NUL-terminated C string.
pub(crate) unsafe fn text(value: *const c_char) -> String {
    if value.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned()
    }
}

/// Properties observed as native nodes, including effective settings values.
pub(crate) const OBSERVED: &[&str] = &[
    "time-pos", "duration", "pause", "paused-for-cache", "volume", "mute", "idle-active",
    "media-title", "path", "track-list", "chapter-list", "playlist", "playlist-pos",
    "loop-file", "loop-playlist", "seeking", "eof-reached", "video-params",
    "video-out-params", "fullscreen", "speed", "video", "audio", "sub", "vo", "ao",
    "vid", "aid", "sid", "secondary-sid", "chapter", "edition-list", "current-edition",
    "playlist-count", "ab-loop-a", "ab-loop-b", "video-aspect-override", "video-crop",
    "video-rotate", "video-zoom", "video-pan-x", "video-pan-y", "video-unscaled",
    "panscan", "contrast", "brightness", "gamma", "saturation", "hue", "glsl-shaders",
    "sub-delay", "audio-delay", "sub-scale", "sub-visibility", "secondary-sub-visibility",
    "sub-font", "sub-font-size", "sub-color", "sub-border-color", "sub-back-color",
    "sub-border-size", "sub-shadow-offset", "sub-pos", "sub-ass-override",
    "alang", "slang", "hwdec", "hwdec-current", "audio-device", "audio-devices", "af", "vf",
    "input-bindings", "watch-history-path", "save-position-on-quit", "auto-window-resize",
    "sub-border-style", "sub-shadow-color", "protocol-list",
];

#[cfg(test)]
#[path = "property_tests.rs"]
mod tests;
