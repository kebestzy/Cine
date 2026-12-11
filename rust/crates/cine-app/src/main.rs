#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod context;
mod history_store;
mod dialogs;
mod video;
mod preview;
mod platform;
mod window;

use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::Cell, fs::OpenOptions, io::Write, rc::Rc};

const APP_ID: &str = "io.github.diegopvlk.Cine";

#[cfg(windows)]
extern "C" {
    fn setlocale(category: std::ffi::c_int, locale: *const std::ffi::c_char) -> *mut std::ffi::c_char;
}

/// libmpv's `mpv_create()` rejects any non-C `LC_NUMERIC` locale. GTK/GLib
/// initialization may reset the locale after `main()` runs, so call this
/// immediately before creating a player. On Windows the UCRT category value
/// for `LC_NUMERIC` is 4, unlike the POSIX value used by gettext-rs.
pub(crate) fn ensure_c_numeric_locale() {
    #[cfg(windows)]
    unsafe {
        if setlocale(4, b"C\0".as_ptr().cast()).is_null() {
            log("Failed to set C numeric locale required by libmpv");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = gettextrs::setlocale(gettextrs::LocaleCategory::LcNumeric, "C");
    }
}

pub fn log(message: &str) {
    let (config, _) = context::paths();
    let _ = std::fs::create_dir_all(&config);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(config.join("cine-rust.log")) {
        let _ = writeln!(file, "{message}");
    }
}

fn main() -> glib::ExitCode {
    std::panic::set_hook(Box::new(|info| log(&format!("PANIC: {info}"))));
    if std::env::var_os("GSK_RENDERER").is_none() { std::env::set_var("GSK_RENDERER", "gl"); }
    let (_, data) = context::paths();
    let _ = gettextrs::setlocale(gettextrs::LocaleCategory::LcAll, "");
    ensure_c_numeric_locale();
    let _ = gettextrs::bindtextdomain("cine", data.join("locale"));
    let _ = gettextrs::bind_textdomain_codeset("cine", "UTF-8");
    let _ = gettextrs::textdomain("cine");
    let _ = gettextrs::bindtextdomain("iso_639-2", data.join("locale"));
    let resource = gio::Resource::from_data(&glib::Bytes::from_static(include_bytes!(concat!(env!("OUT_DIR"), "/cine.gresource")))).expect("embedded Cine resources");
    gio::resources_register(&resource);
    let application = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    application.add_main_option("new-window", glib::Char::from(b'n'), glib::OptionFlags::NONE, glib::OptionArg::None, "Open a new window", None);
    application.add_main_option("smoke-test", glib::Char::from(b'\0'), glib::OptionFlags::NONE, glib::OptionArg::None, "Validate templates and exit", None);
    let force_new = Rc::new(Cell::new(false));
    let smoke = Rc::new(Cell::new(std::env::var_os("CINE_SMOKE_TEST").is_some()));
    let new_flag=force_new.clone();let smoke_flag=smoke.clone();
    application.connect_handle_local_options(move|_,options| {
        new_flag.set(options.contains("new-window"));
        smoke_flag.set(smoke_flag.get()||options.contains("smoke-test"));
        std::ops::ControlFlow::Continue(())
    });
    let integration = Rc::new(std::cell::RefCell::new(None::<platform::Integration>));
    let owner = integration.clone();
    application.connect_startup(move |app| {
        *owner.borrow_mut() = Some(platform::attach(app));
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        dialogs::register_types();
        window::CineWindow::static_type();
        let provider=gtk::CssProvider::new();
        provider.load_from_resource("/io/github/diegopvlk/Cine/style.css");
        if let Some(display)=gtk::gdk::Display::default(){
            gtk::style_context_add_provider_for_display(&display,&provider,gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            gtk::IconTheme::for_display(&display).add_resource_path("/io/github/diegopvlk/Cine/icons");
        }
        for(name,keys)in[("win.clear-and-add",vec!["<Control>o"]),("win.open-folder",vec!["<Control>f"]),("win.open-url",vec!["<Control>u"]),("win.close",vec!["<Control>w"]),("app.quit",vec!["<Control>q"]),("app.new-window",vec!["<Control>n"]),("app.preferences",vec!["<Control>comma"]),("win.open-playlist-dialog",vec!["<Control>p"]),("win.open-history",vec!["<Control>h"]),("win.fullscreen",vec!["F11"]) ]{app.set_accels_for_action(name,&keys);}
        for name in ["quit","new-window","preferences","about"] {
            let action=gio::SimpleAction::new(name,None);
            let weak=app.downgrade();
            action.connect_activate(move|_,_|{let Some(app)=weak.upgrade()else{return};match name{
                "quit"=>for window in app.windows(){window.close();},
                "new-window"=>{create_window(&app,Vec::new());},
                "preferences"=>if let Some(window)=app.active_window().and_downcast::<window::CineWindow>(){if let Some(ctx)=window.context(){dialogs::preferences(ctx);}},
                "about"=>{
                    let dialog=adw::AboutDialog::builder().application_name("Cine").application_icon(APP_ID).version(env!("CARGO_PKG_VERSION")).developer_name("Diego Povliuk and Cine contributors").website("https://github.com/kebestzy/Cine").license_type(gtk::License::Gpl30).build();
                    dialog.present(app.active_window().as_ref());
                }
                _=>{}
            }});
            app.add_action(&action);
        }
    });
    let first=Rc::new(Cell::new(true));
    let initial=first.clone();let smoke_flag=smoke.clone();
    application.connect_activate(move|app|{
        let Some(window)=create_window(app,Vec::new())else{app.quit();return};
        if smoke_flag.get(){
            // Opening every dialog exercises GType registration and template scopes.
            if let Some(ctx)=window.context(){
                dialogs::preferences(ctx.clone());
                dialogs::playlist(ctx.clone());
                dialogs::history(ctx.clone());
                dialogs::shortcuts(ctx);
            }
            log("[smoke] Rust window and all dialog templates constructed");
            let weak=app.downgrade();
            glib::timeout_add_local_once(std::time::Duration::from_secs(3),move||{if let Some(app)=weak.upgrade(){for window in app.windows(){window.close();}app.quit();}});
            return;
        }
        if initial.replace(false){
            let settings=gio::Settings::new(APP_ID);
            if settings.boolean("save-session"){
                let(config,_)=context::paths();let path=config.join("last-playlist/last-playlist.m3u8");
                if path.metadata().is_ok_and(|m|m.len()>0){window.open(&[path.to_string_lossy().into_owned()],false);}
            }
        }
    });
    let new_flag=force_new.clone();
    application.connect_open(move|app,files,_|{
        let paths=files.iter().map(|f|f.path().map(|p|p.to_string_lossy().into_owned()).unwrap_or_else(||f.uri().to_string())).collect::<Vec<_>>();
        let settings=gio::Settings::new(APP_ID);
        if !new_flag.get()&&!settings.boolean("open-new-windows"){
            if let Some(window)=app.active_window().and_downcast::<window::CineWindow>(){window.open(&paths,false);return;}
        }
        create_window(app,paths);
    });
    application.run()
}

fn create_window(app:&adw::Application,files:Vec<String>)->Option<window::CineWindow>{
    match window::CineWindow::new(app,&gio::Settings::new(APP_ID),files){
        Ok(window)=>{window.present();Some(window)}
        Err(error)=>{log(&format!("Startup failed: {error}"));eprintln!("Cine startup failed: {error}");None}
    }
}
