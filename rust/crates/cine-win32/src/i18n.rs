//! Existing GNU gettext catalogs without initializing a UI toolkit.
//! libintl supplies catalog charset conversion, context and plural rules.
use std::{path::Path, sync::OnceLock};
static RTL: OnceLock<bool> = OnceLock::new();

pub fn initialize(root: &Path) {
    let language = std::env::var("LANGUAGE").ok().filter(|s| !s.is_empty())
        .or_else(|| std::env::var("LC_MESSAGES").ok().filter(|s| !s.is_empty()))
        .or_else(|| std::env::var("LANG").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(system_language);
    // GNU libintl honors LANGUAGE after locale initialization. Retain an
    // explicitly chosen environment language, including colon fallback lists.
    if std::env::var_os("LANGUAGE").is_none() { std::env::set_var("LANGUAGE", &language); }
    // gettext-rs uses POSIX LC_ALL=6 and plain CRT setlocale. Windows uses
    // LC_ALL=0; GNU libintl's wrapper also initializes its message locale.
    // gettext-system already links the GNU intl import library.
    #[link(name = "intl")]
    unsafe extern "C" {
        fn libintl_setlocale(category: i32, locale: *const i8) -> *mut i8;
    }
    unsafe { libintl_setlocale(0, b"\0".as_ptr().cast()); }
    let _ = gettextrs::bindtextdomain("cine", root);
    let _ = gettextrs::bind_textdomain_codeset("cine", "UTF-8");
    let _ = gettextrs::textdomain("cine");
    let _ = gettextrs::bindtextdomain("iso_639-2", root);
    let name = direction_language(root, &language);
    let _ = RTL.set(matches!(name.as_str(), "ar" | "he" | "fa" | "ur" | "ps" | "dv" | "yi"));
    // UCRT's LC_NUMERIC is category 4. POSIX category IDs from gettext-rs do
    // not match UCRT here; libmpv requires C before main/preview mpv_create.
    unsafe extern "C" { fn setlocale(category: i32, locale: *const i8) -> *mut i8; }
    unsafe { setlocale(4, b"C\0".as_ptr().cast()); }
}
// Direction follows the first usable catalog in GNU LANGUAGE fallback order.
// A missing prefix such as zz:ar must still mirror the selected Arabic UI.
fn direction_language(root: &Path, language: &str) -> String {
    for candidate in language.split(':').filter(|s| !s.is_empty()) {
        let locale = candidate.split('.').next().unwrap_or(candidate).replace('-', "_");
        let base = locale.split(['_', '@']).next().unwrap_or("en");
        if matches!(base, "en" | "C" | "POSIX") { return "en".into(); }
        if root.join(&locale).join("LC_MESSAGES/cine.mo").is_file()
            || root.join(base).join("LC_MESSAGES/cine.mo").is_file() {
            return base.to_owned();
        }
    }
    "en".into()
}
fn system_language() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" { fn GetUserDefaultLocaleName(buffer: *mut u16, len: i32) -> i32; }
    let mut buffer = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), 85) };
    if len > 0 { String::from_utf16_lossy(&buffer[..len as usize - 1]) } else { "en".into() }
}
pub fn tr(text: &str) -> String { gettextrs::gettext(text) }
pub fn plural(one: &str, many: &str, count: u32) -> String { gettextrs::ngettext(one, many, count) }
pub fn context(context: &str, text: &str) -> String { gettextrs::pgettext(context, text) }
pub fn is_rtl() -> bool { RTL.get().copied().unwrap_or(false) }
