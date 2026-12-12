use super::*;
use crate::{event, Event};
use serde_json::json;
use std::ffi::CString;
use std::ptr;

fn integer(value: i64) -> ffi::Node {
    ffi::Node { u: ffi::NodeData { int64: value }, format: ffi::FORMAT_INT64 }
}

#[test]
fn nested_track_list_is_owned_after_all_native_storage_is_dropped() {
    let decoded = {
        let kind = CString::new("audio").unwrap();
        let id = CString::new("id").unwrap();
        let type_key = CString::new("type").unwrap();
        let selected = CString::new("selected").unwrap();
        let mut keys = [id.as_ptr() as *mut c_char, type_key.as_ptr() as *mut c_char, selected.as_ptr() as *mut c_char];
        let mut fields = [
            integer(7),
            ffi::Node { u: ffi::NodeData { string: kind.as_ptr() as *mut c_char }, format: ffi::FORMAT_STRING },
            ffi::Node { u: ffi::NodeData { flag: 1 }, format: ffi::FORMAT_FLAG },
        ];
        let mut map = ffi::NodeList { num: 3, values: fields.as_mut_ptr(), keys: keys.as_mut_ptr() };
        let mut values = [ffi::Node { u: ffi::NodeData { list: &mut map }, format: ffi::FORMAT_NODE_MAP }];
        let mut list = ffi::NodeList { num: 1, values: values.as_mut_ptr(), keys: ptr::null_mut() };
        let node = ffi::Node { u: ffi::NodeData { list: &mut list }, format: ffi::FORMAT_NODE_ARRAY };
        unsafe { decode(&node) }.unwrap()
    };
    assert_eq!(decoded, json!([{"id": 7, "type": "audio", "selected": true}]));
}

#[test]
fn event_property_copies_name_and_node() {
    let owned = {
        let name = CString::new("playlist-pos").unwrap();
        let mut node = integer(4);
        let mut data = ffi::EventProperty {
            name: name.as_ptr(), format: ffi::FORMAT_NODE,
            data: (&mut node as *mut ffi::Node).cast(),
        };
        let event = ffi::MpvEvent { event_id: ffi::EVENT_PROPERTY_CHANGE, error: 0,
            reply_userdata: 42, data: (&mut data as *mut ffi::EventProperty).cast() };
        unsafe { event::decode(&event) }.unwrap().unwrap()
    };
    assert_eq!(owned, Event::Property { name: "playlist-pos".into(), value: json!(4) });
}

#[test]
fn start_file_copies_playlist_identity_and_rejects_null_payload() {
    let mut start = ffi::EventStartFile { playlist_entry_id: 42 };
    let mut raw = ffi::MpvEvent { event_id: ffi::EVENT_START_FILE, error: 0,
        reply_userdata: 0, data: (&mut start as *mut ffi::EventStartFile).cast() };
    let owned = unsafe { event::decode(&raw) }.unwrap();
    start.playlist_entry_id = 99;
    assert_eq!(owned, Some(Event::StartFile { playlist_entry_id: 42 }));
    raw.data = ptr::null_mut();
    assert!(unsafe { event::decode(&raw) }.unwrap_err().contains("null"));
}

#[test]
fn unavailable_event_never_reads_invalid_data() {
    let name = CString::new("time-pos").unwrap();
    let mut data = ffi::EventProperty { name: name.as_ptr(), format: ffi::FORMAT_NONE, data: ptr::null_mut() };
    let event = ffi::MpvEvent { event_id: ffi::EVENT_PROPERTY_CHANGE, error: 0,
        reply_userdata: 0, data: (&mut data as *mut ffi::EventProperty).cast() };
    assert_eq!(unsafe { event::decode(&event) }.unwrap(), Some(Event::Property {
        name: "time-pos".into(), value: Value::Null,
    }));
}

#[test]
fn scalar_formats_preserve_integer_precision_and_replace_nonfinite_numbers() {
    assert_eq!(unsafe { decode(&integer(i64::MAX)) }.unwrap(), json!(i64::MAX));
    assert_eq!(unsafe { decode(&integer(i64::MIN)) }.unwrap(), json!(i64::MIN));
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let node = ffi::Node { u: ffi::NodeData { double: number }, format: ffi::FORMAT_DOUBLE };
        assert_eq!(unsafe { decode(&node) }.unwrap(), Value::Null);
    }
    let node = ffi::Node { u: ffi::NodeData { double: 0.125 }, format: ffi::FORMAT_DOUBLE };
    assert_eq!(unsafe { decode(&node) }.unwrap(), json!(0.125));
    let node = ffi::Node { u: ffi::NodeData { flag: 0 }, format: ffi::FORMAT_NONE };
    assert_eq!(unsafe { decode(&node) }.unwrap(), Value::Null);
}

#[test]
fn invalid_utf8_is_lossy_but_owned() {
    let decoded = {
        let bytes = CString::new(vec![b'a', 0xff, b'b']).unwrap();
        let node = ffi::Node { u: ffi::NodeData { string: bytes.as_ptr() as *mut c_char }, format: ffi::FORMAT_STRING };
        unsafe { decode(&node) }.unwrap()
    };
    assert_eq!(decoded, json!("a\u{fffd}b"));
}

#[test]
fn byte_array_is_copied_as_json_byte_values() {
    let decoded = {
        let mut bytes = [0_u8, 128, 255];
        let mut array = ffi::ByteArray { data: bytes.as_mut_ptr().cast(), size: bytes.len() };
        let node = ffi::Node { u: ffi::NodeData { byte_array: &mut array }, format: ffi::FORMAT_BYTE_ARRAY };
        unsafe { decode(&node) }.unwrap()
    };
    assert_eq!(decoded, json!([0, 128, 255]));
}

#[test]
fn empty_lists_accept_null_storage_and_keep_their_shape() {
    let mut list = ffi::NodeList { num: 0, values: ptr::null_mut(), keys: ptr::null_mut() };
    for (format, expected) in [(ffi::FORMAT_NODE_ARRAY, json!([])), (ffi::FORMAT_NODE_MAP, json!({}))] {
        let node = ffi::Node { u: ffi::NodeData { list: &mut list }, format };
        assert_eq!(unsafe { decode(&node) }.unwrap(), expected);
    }
}

#[test]
fn null_and_negative_lists_are_reported_without_dereferencing_storage() {
    let node = ffi::Node { u: ffi::NodeData { list: ptr::null_mut() }, format: ffi::FORMAT_NODE_ARRAY };
    assert!(unsafe { decode(&node) }.unwrap_err().contains("null"));
    let mut list = ffi::NodeList { num: -1, values: ptr::null_mut(), keys: ptr::null_mut() };
    let node = ffi::Node { u: ffi::NodeData { list: &mut list }, format: ffi::FORMAT_NODE_ARRAY };
    assert!(unsafe { decode(&node) }.unwrap_err().contains("negative"));
}

#[test]
fn depth_limit_terminates_a_cyclic_node_graph() {
    let mut node = integer(0);
    let mut list = ffi::NodeList { num: 1, values: &mut node, keys: ptr::null_mut() };
    node = ffi::Node { u: ffi::NodeData { list: &mut list }, format: ffi::FORMAT_NODE_ARRAY };
    assert!(unsafe { decode(&node) }.unwrap_err().contains("depth"));
}

#[test]
fn unknown_formats_are_reported() {
    let node = ffi::Node { u: ffi::NodeData { int64: 0 }, format: 999 };
    assert!(unsafe { decode(&node) }.unwrap_err().contains("999"));
}
