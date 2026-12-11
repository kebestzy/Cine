//! Blueprint-backed dialogs. Call `register_types()` after registering resources and
//! before constructing the main window, then attach its OptionsMenuButton once.
use std::{cell::RefCell, rc::{Rc, Weak}};
use gtk::{gio, glib, prelude::*};
use crate::context::UiContext;

// Blueprint signals are not swapped. BuilderRustScope appends the template
// instance after emitter + signal arguments (including notify's ParamSpec).
macro_rules! template_scope {
    ($klass:ident, $ty:ty, [$($name:literal),* $(,)?]) => {{
        let scope = gtk::BuilderRustScope::new();
        $(scope.add_callback($name, |values| {
            if let Some(obj) = values.last().and_then(|v| v.get::<$ty>().ok()) {
                obj.dispatch($name, values);
            }
            None
        });)*
        $klass.set_template_scope(&scope);
    }};
}

mod options;
mod preferences;
mod playlist;
mod history;
mod shortcuts;
pub use options::OptionsMenuButton;
pub use preferences::Preferences;
pub use playlist::Playlist;
pub use history::HistoryDialog;

pub fn register_types() {
    OptionsMenuButton::ensure_type();
    Preferences::ensure_type();
    Playlist::ensure_type();
    HistoryDialog::ensure_type();
}
pub fn preferences(ctx: Rc<UiContext>) { preferences::present(ctx); }
pub fn playlist(ctx: Rc<UiContext>) { playlist::present(ctx); }
pub fn history(ctx: Rc<UiContext>) { history::present(ctx); }
pub fn shortcuts(ctx: Rc<UiContext>) { shortcuts::present(ctx); }

type Context = RefCell<Weak<UiContext>>;
fn context(slot: &Context) -> Option<Rc<UiContext>> { slot.borrow().upgrade() }
fn number(value: &serde_json::Value, default: f64) -> f64 {
    value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok())).filter(|v| v.is_finite()).unwrap_or(default)
}
fn set(ctx: &UiContext, key: &str, value: &str) {
    ctx.set(key, value);
    // Keep repeated clicks responsive while the mpv worker returns its next snapshot.
    ctx.properties.borrow_mut().insert(key.into(), serde_json::from_str(value).unwrap_or_else(|_| value.into()));
}
fn native_error(ctx: &UiContext, error: glib::Error) {
    if !error.matches(gtk::DialogError::Dismissed) && !error.matches(gtk::DialogError::Cancelled)
        && !error.matches(gio::IOErrorEnum::Cancelled) {
        ctx.toast(&error.to_string());
    }
}
fn file(path: &str) -> gio::File {
    if path.starts_with("file:") || !cine_core::is_local_path(path) { gio::File::for_uri(path) }
    else { gio::File::for_path(path) }
}
fn open_location(ctx: &Rc<UiContext>, path: &str) {
    let launcher = gtk::FileLauncher::new(Some(&file(path)));
    let weak = Rc::downgrade(ctx);
    launcher.open_containing_folder(Some(&ctx.window), None::<&gio::Cancellable>, move |result| {
        if let (Some(ctx), Err(error)) = (weak.upgrade(), result) { native_error(&ctx, error); }
    });
}
