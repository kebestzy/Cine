//! Minimal declarations from libmpv client.h, render.h, and render_gl.h.
//! C enums use c_int; opaque objects are only accessed through pointers.
use std::ffi::{c_char, c_double, c_int, c_void};

pub const FORMAT_NONE: c_int = 0;
pub const FORMAT_STRING: c_int = 1;
pub const FORMAT_OSD_STRING: c_int = 2;
pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;
pub const FORMAT_NODE: c_int = 6;
pub const FORMAT_NODE_ARRAY: c_int = 7;
pub const FORMAT_NODE_MAP: c_int = 8;
pub const FORMAT_BYTE_ARRAY: c_int = 9;

pub const EVENT_NONE: c_int = 0;
pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_LOG_MESSAGE: c_int = 2;
pub const EVENT_GET_PROPERTY_REPLY: c_int = 3;
pub const EVENT_SET_PROPERTY_REPLY: c_int = 4;
pub const EVENT_COMMAND_REPLY: c_int = 5;
pub const EVENT_START_FILE: c_int = 6;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_PROPERTY_CHANGE: c_int = 22;
pub const EVENT_QUEUE_OVERFLOW: c_int = 24;

pub const RENDER_API_TYPE: c_int = 1;
pub const RENDER_OPENGL_INIT_PARAMS: c_int = 2;
pub const RENDER_OPENGL_FBO: c_int = 3;
pub const RENDER_FLIP_Y: c_int = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub union NodeData {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double: c_double,
    pub list: *mut NodeList,
    pub byte_array: *mut ByteArray,
}

#[repr(C)]
pub struct Node {
    pub u: NodeData,
    pub format: c_int,
}

#[repr(C)]
pub struct NodeList {
    pub num: c_int,
    pub values: *mut Node,
    pub keys: *mut *mut c_char,
}

#[repr(C)]
pub struct ByteArray {
    pub data: *mut c_void,
    pub size: usize,
}

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct EventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct EventLogMessage {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

#[repr(C)]
pub struct EventStartFile {
    pub playlist_entry_id: i64,
}

#[repr(C)]
pub struct EventEndFile {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}

impl RenderParam {
    pub fn end() -> Self {
        Self { kind: 0, data: std::ptr::null_mut() }
    }
}

pub type GetProcAddress = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;

#[repr(C)]
pub struct OpenGlInitParams {
    pub get_proc_address: GetProcAddress,
    pub get_proc_address_ctx: *mut c_void,
    // Reserved/deprecated trailing field in client API 1.x. API 2.x consumes
    // only the identical two-field prefix, so retaining a null tail is safe.
    pub extra_exts: *const c_char,
}

#[repr(C)]
pub struct OpenGlFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

extern "C" {
    pub fn mpv_create() -> *mut c_void;
    pub fn mpv_initialize(handle: *mut c_void) -> c_int;
    pub fn mpv_terminate_destroy(handle: *mut c_void);
    pub fn mpv_error_string(error: c_int) -> *const c_char;
    pub fn mpv_set_option_string(handle: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    pub fn mpv_set_property_string(handle: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    pub fn mpv_request_log_messages(handle: *mut c_void, level: *const c_char) -> c_int;
    pub fn mpv_observe_property(handle: *mut c_void, userdata: u64, name: *const c_char, format: c_int) -> c_int;
    pub fn mpv_command_async(handle: *mut c_void, userdata: u64, args: *const *const c_char) -> c_int;
    pub fn mpv_set_property_async(handle: *mut c_void, userdata: u64, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    pub fn mpv_get_property(handle: *mut c_void, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    pub fn mpv_free_node_contents(node: *mut Node);
    pub fn mpv_get_property_async(handle: *mut c_void, userdata: u64, name: *const c_char, format: c_int) -> c_int;
    pub fn mpv_wait_event(handle: *mut c_void, timeout: c_double) -> *mut MpvEvent;
    pub fn mpv_render_context_create(result: *mut *mut c_void, handle: *mut c_void, params: *mut RenderParam) -> c_int;
    pub fn mpv_render_context_set_update_callback(ctx: *mut c_void, callback: Option<unsafe extern "C" fn(*mut c_void)>, userdata: *mut c_void);
    pub fn mpv_render_context_update(ctx: *mut c_void) -> u64;
    pub fn mpv_render_context_render(ctx: *mut c_void, params: *mut RenderParam) -> c_int;
    pub fn mpv_render_context_free(ctx: *mut c_void);
}
