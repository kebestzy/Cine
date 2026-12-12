use adw::{prelude::*, subclass::prelude::*};
use gtk::{gdk, gio, glib};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc};
use crate::{context::UiContext, dialogs::OptionsMenuButton};

mod imp {
    use super::*;
    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/diegopvlk/Cine/window.ui")]
    pub struct CineWindow {
        #[template_child] pub toast_overlay: gtk::TemplateChild<adw::ToastOverlay>,
        #[template_child] pub video_overlay: gtk::TemplateChild<gtk::Overlay>,
        #[template_child] pub start_page: gtk::TemplateChild<adw::StatusPage>,
        #[template_child] pub controls_box: gtk::TemplateChild<gtk::Box>,
        #[template_child] pub revealer_ui: gtk::TemplateChild<gtk::Revealer>,
        #[template_child] pub title_widget: gtk::TemplateChild<adw::WindowTitle>,
        #[template_child] pub spinner: gtk::TemplateChild<adw::Spinner>,
        #[template_child] pub play_pause_btn: gtk::TemplateChild<gtk::Button>,
        #[template_child] pub previous_btn: gtk::TemplateChild<gtk::Button>,
        #[template_child] pub next_btn: gtk::TemplateChild<gtk::Button>,
        #[template_child] pub fullscreen_btn: gtk::TemplateChild<gtk::Button>,
        #[template_child] pub video_progress_scale: gtk::TemplateChild<gtk::Scale>,
        #[template_child] pub time_elapsed_label: gtk::TemplateChild<gtk::Label>,
        #[template_child] pub time_total_label: gtk::TemplateChild<gtk::Label>,
        #[template_child] pub volume_scale: gtk::TemplateChild<gtk::Scale>,
        #[template_child] pub mute_toggle_btn: gtk::TemplateChild<gtk::ToggleButton>,
        #[template_child] pub ab_loop_btn: gtk::TemplateChild<gtk::ToggleButton>,
        #[template_child] pub loop_btn: gtk::TemplateChild<gtk::ToggleButton>,
        #[template_child] pub shuffle_toggle_btn: gtk::TemplateChild<gtk::ToggleButton>,
        #[template_child] pub subtitles_menu: gtk::TemplateChild<gio::Menu>,
        #[template_child] pub audio_tracks_menu: gtk::TemplateChild<gio::Menu>,
        #[template_child] pub video_tracks_menu: gtk::TemplateChild<gio::Menu>,
        #[template_child] pub chapters_menu: gtk::TemplateChild<gio::Menu>,
        #[template_child] pub audio_only_icon: gtk::TemplateChild<gtk::Image>,
        #[template_child] pub options_menu_btn: gtk::TemplateChild<OptionsMenuButton>,
        #[template_child] pub context_popover_menu: gtk::TemplateChild<gtk::PopoverMenu>,
        pub context: RefCell<Option<Rc<UiContext>>>,
        pub video: RefCell<Option<crate::video::Video>>,
        pub preview: crate::preview::PreviewSlot,
        pub preview_idle: RefCell<Option<glib::SourceId>>,
        pub syncing: Cell<bool>,
        pub dragging: Cell<bool>,
        pub was_paused: Cell<bool>,
        pub ready: Cell<bool>,
        pub history_generation: Cell<u64>,
        pub history_writes: Cell<u32>,
        pub closing: Cell<bool>,
        pub remaining: Cell<bool>,
        pub pending: RefCell<Vec<String>>,
        pub hide_ui: RefCell<Option<glib::SourceId>>,
        pub pointer_over_controls: Cell<bool>,
        pub single_click: RefCell<Option<glib::SourceId>>,
        pub hold: RefCell<Option<glib::SourceId>>,
        pub speed_before_hold: Cell<f64>,
        pub holding: Cell<bool>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for CineWindow {
        const NAME: &'static str = "CineWindow";
        type Type = super::CineWindow;
        type ParentType = adw::ApplicationWindow;
        fn class_init(klass: &mut Self::Class) {
            OptionsMenuButton::static_type();
            klass.bind_template();
            let scope = gtk::BuilderRustScope::new();
            for handler in ["on_previous_clicked", "_cycle_pause", "on_next_clicked", "_sync_chapter_menu_selected", "_on_shuffle_toggled", "_toggle_elapsed_remaining"] {
                scope.add_callback(handler, move |values| {
                    if let Some(window) = values.last().and_then(|v| v.get::<super::CineWindow>().ok()) {
                        window.template_action(handler);
                    }
                    None
                });
            }
            klass.set_template_scope(&scope);
        }
        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) { obj.init_template(); }
    }
    impl ObjectImpl for CineWindow {
        fn dispose(&self) {
            if let Some(source) = self.hide_ui.borrow_mut().take() { source.remove(); }
            if let Some(source) = self.single_click.borrow_mut().take() { source.remove(); }
            if let Some(source) = self.hold.borrow_mut().take() { source.remove(); }
            if let Some(source) = self.preview_idle.borrow_mut().take() { source.remove(); }
            self.preview.borrow_mut().take();
            if let Some(video) = self.video.borrow_mut().take() { video.release(); }
            if let Some(context) = self.context.borrow_mut().take() { context.player.shutdown(); }
            self.dispose_template();
        }
    }
    impl WidgetImpl for CineWindow {}
    impl WindowImpl for CineWindow {
        fn close_request(&self) -> glib::Propagation {
            self.obj().begin_close();
            glib::Propagation::Stop
        }
    }
    impl ApplicationWindowImpl for CineWindow {}
    impl AdwApplicationWindowImpl for CineWindow {}
}

glib::wrapper! {
    pub struct CineWindow(ObjectSubclass<imp::CineWindow>)
        @extends gtk::Widget, gtk::Window, gtk::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl CineWindow {
    pub fn new(app: &adw::Application, settings: &gio::Settings, files: Vec<String>) -> Result<Self,String> {
        let window: Self = glib::Object::builder().property("application", app).build();
        let (config_dir, data_dir) = crate::context::paths();
        crate::context::initialize_config(&config_dir).map_err(|e| e.to_string())?;
        let config = config_dir.to_string_lossy().into_owned();
        let history = config_dir.join("watch_history.jsonl").to_string_lossy().into_owned();
        let screenshots = glib::user_special_dir(glib::UserDirectory::Pictures).map(|p| p.join("Cine Screenshots"));
        if let Some(path) = &screenshots { let _ = std::fs::create_dir_all(path); }
        let mut font = settings.string("subtitle-font").to_string();
        if cfg!(windows) && font.starts_with("Adwaita Sans") { font = "Segoe UI Semibold".into(); }
        let mut options:Vec<(String,String)> = [
            ("vo", "libmpv"), ("terminal", "no"), ("input-default-bindings", "no"),
            // GTK renders on its UI thread. Let mpv schedule frames at their
            // presentation time instead of sleeping inside the render callback.
            ("video-timing-offset", "0"),
            ("config", "yes"), ("load-scripts", "yes"), ("osc", "no"),
            ("keep-open", "yes"), ("audio-display", "embedded-first"),
            ("audio-file-auto", "fuzzy"), ("sub-auto", "fuzzy"),
            ("sub-file-paths", "sub:subs:subtitles:Sub:Subs:Subtitles:srt:srts:Srt:Srts"),
            ("volume-max", "150"), ("ytdl", "yes"), ("autocreate-playlist", "filter"),
            ("save-watch-history", "no"), ("osd-bar", "no"),
            ("screenshot-template", "cine_%n"),
        ].into_iter().map(|(k,v)|(k.into(),v.into())).collect();
        // Bound memory hungry mpv defaults (150MiB forward + 50MiB back cache,
        // unbounded decoder frame threading) without changing any feature.
        let decoder_threads = std::thread::available_parallelism().map(|n| n.get().min(8)).unwrap_or(4);
        options.extend([
            ("config-dir".into(),config), ("watch-history-path".into(),history),
            ("volume".into(),settings.int("volume").to_string()),
            ("sub-font".into(),font), ("sub-scale".into(),settings.double("subtitle-scale").to_string()),
            ("sub-color".into(),settings.string("subtitle-color").to_string()),
            ("slang".into(),settings.string("subtitle-languages").to_string()),
            ("alang".into(),settings.string("audio-languages").to_string()),
            ("hwdec".into(),if settings.boolean("hwdec") {"auto"} else {"no"}.into()),
            ("auto-window-resize".into(),if settings.boolean("auto-window-resize") {"yes"} else {"no"}.into()),
            ("sub-back-color".into(),settings.string("subtitle-bg-color").to_string()),
            ("sub-border-style".into(),if settings.boolean("subtitle-bg") {"background-box"} else {"outline-and-shadow"}.into()),
            ("save-position-on-quit".into(),if settings.boolean("save-video-position") {"yes"} else {"no"}.into()),
            ("demuxer-max-bytes".into(),"33554432".into()),
            ("demuxer-max-back-bytes".into(),"16777216".into()),
            ("vd-lavc-threads".into(),decoder_threads.to_string()),
        ]);
        if let Some(path) = screenshots { options.push(("screenshot-directory".into(),path.to_string_lossy().into_owned())); }
        crate::ensure_c_numeric_locale();
        let (player, events) = cine_mpv::Player::new(options)?;
        // All Rust windows share one serialized history writer.
        player.set("save-watch-history", "no");
        // Re-apply after mpv.conf loading so the RAM caps hold regardless of config.
        player.set("demuxer-max-bytes", "33554432");
        player.set("demuxer-max-back-bytes", "16777216");
        player.set("vd-lavc-threads", &decoder_threads.to_string());
        player.command(&["load-input-conf", &format!("memory://{}", include_str!("input.conf"))]);
        player.command(&["load-input-conf", &config_dir.join("input.conf").to_string_lossy()]);
        for option in ["vid", "aid", "volume", "sub-scale", "ab-loop-a", "ab-loop-b"] {
            player.command(&["change-list", "watch-later-options", "remove", option]);
        }
        player.set("loop-playlist", if settings.string("loop-state")=="playlist" { "inf" } else { "no" });
        player.set("loop-file", if settings.string("loop-state")=="file" { "inf" } else { "no" });
        if settings.boolean("normalize-volume") { player.command(&["af", "add", "@cine_loudnorm:lavfi=[loudnorm=I=-20]"]); }
        let context = Rc::new(UiContext {
            window: window.clone().upcast(), player, settings:settings.clone(), config_dir, data_dir,
            properties:Rc::new(RefCell::new(HashMap::new())),
        });
        let imp = window.imp();
        imp.remaining.set(settings.boolean("show-remaining"));
        *imp.context.borrow_mut() = Some(context.clone());
        *imp.pending.borrow_mut() = files;
        imp.options_menu_btn.attach(context.clone());
        window.install_actions();
        window.connect_controls();
        let weak = window.downgrade();
        let error_window = window.downgrade();
        let video = crate::video::Video::new(context.player.clone(), move || {
            if let Some(window) = weak.upgrade() {
                window.imp().ready.set(true);
                let files = window.imp().pending.take();
                if let Some(ctx) = window.context() { ctx.open(&files, false); }
            }
        }, move |error| { if let Some(window)=error_window.upgrade() { window.toast(&format!("Video initialization failed: {error}")); } });
        imp.video_overlay.set_child(Some(&video.area));
        *imp.video.borrow_mut() = Some(video);
        imp.revealer_ui.set_reveal_child(true);
        let weak = window.downgrade();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(event) = events.recv().await {
                let Some(window) = weak.upgrade() else { break };
                match event {
                    cine_mpv::Event::Property{name,value} => window.update_property(&name,value),
                    cine_mpv::Event::Error(error) => window.toast(&error),
                    cine_mpv::Event::Log(message) => crate::log(&message),
                    cine_mpv::Event::FileLoaded => window.record_history(),
                    cine_mpv::Event::StartFile { .. } | cine_mpv::Event::LoadedMedia { .. } => {},
                    cine_mpv::Event::Shutdown => window.begin_close(),
                }
            }
            if let Some(window) = weak.upgrade() {
                while window.imp().history_writes.get()>0 {
                    glib::timeout_future(std::time::Duration::from_millis(10)).await;
                }
                window.imp().context.borrow_mut().take();
                window.destroy();
            }
        });
        if settings.boolean("is-maximized") { window.maximize(); }
        Ok(window)
    }
    pub fn context(&self)->Option<Rc<UiContext>> { self.imp().context.borrow().clone() }
    pub fn pause(&self) { if let Some(ctx)=self.context(){ctx.set("pause","yes");} }
    pub fn toast(&self,message:&str) {
        crate::log(message);
        self.imp().toast_overlay.add_toast(adw::Toast::new(message));
    }
    pub fn open(&self,files:&[String],append:bool) {
        if self.imp().ready.get() { if let Some(ctx)=self.context(){ctx.open(files,append);} }
        else { self.imp().pending.borrow_mut().extend_from_slice(files); }
    }
    fn template_action(&self,name:&str) {
        let Some(ctx)=self.context() else {return};
        match name {
            "on_previous_clicked"=>ctx.command(&["playlist-prev","weak"]),
            "on_next_clicked"=>ctx.command(&["playlist-next","weak"]),
            "_cycle_pause"=>ctx.command(&["cycle","pause"]),
            "_on_shuffle_toggled" if !self.imp().syncing.get()=>ctx.command(&[if self.imp().shuffle_toggle_btn.is_active(){"playlist-shuffle"}else{"playlist-unshuffle"}]),
            "_toggle_elapsed_remaining"=>{
                self.imp().remaining.set(!self.imp().remaining.get());
                let _=ctx.settings.set_boolean("show-remaining",self.imp().remaining.get());
                self.update_time();
            }
            _=>{}
        }
    }
    fn install_actions(&self) {
        for name in ["clear-and-add","open-folder","open-url","add-playlist-files","add-playlist-folder","add-url","add-sub-tracks","add-audio-tracks","open-history","open-playlist-dialog","custom-shortcuts","play-pause","previous","next","save-session","save-session-close","clear-session","fullscreen","close"] {
            let action=gio::SimpleAction::new(name,None);
            let weak=self.downgrade();
            let name=name.to_owned();
            action.connect_activate(move|_,_|{if let Some(win)=weak.upgrade(){win.action(&name)}});
            self.add_action(&action);
        }
        for (name,property) in [("audio-track","aid"),("subtitle-track","sid"),("video-track","vid"),("chapter","chapter"),("edition","edition")] {
            let action=gio::SimpleAction::new_stateful(name,Some(glib::VariantTy::INT32),&(-1_i32).to_variant());
            let weak=self.downgrade();
            action.connect_activate(move|action,value|{
                if let (Some(win),Some(id))=(weak.upgrade(),value.and_then(|v|v.get::<i32>())) {
                    if let Some(ctx)=win.context(){ctx.set(property,&if id<0{"no".into()}else{id.to_string()});}
                    action.set_state(&id.to_variant());
                }
            });
            self.add_action(&action);
        }
    }
    fn action(&self,name:&str) {
        let Some(ctx)=self.context()else{return};
        match name {
            "clear-and-add"|"add-playlist-files"|"open-folder"|"add-playlist-folder"|"add-sub-tracks"|"add-audio-tracks"=>self.file_dialog(name),
            "open-url"|"add-url"=>self.url_dialog(name=="add-url"),
            "open-history"=>crate::dialogs::history(ctx),
            "open-playlist-dialog"=>crate::dialogs::playlist(ctx),
            "custom-shortcuts"=>crate::dialogs::shortcuts(ctx),
            "play-pause"=>ctx.command(&["cycle","pause"]),
            "previous"=>ctx.command(&["playlist-prev","weak"]),
            "next"=>ctx.command(&["playlist-next","weak"]),
            "fullscreen"=>if self.is_fullscreen(){self.unfullscreen()}else{self.fullscreen()},
            "save-session"=>ctx.save_session(),
            "save-session-close"=>{ctx.save_session();self.close();},
            "clear-session"=>ctx.clear_session(),
            "close"=>self.close(),
            _=>{}
        }
    }
    fn file_dialog(&self,action:&str) {
        let dialog=gtk::FileDialog::builder().modal(true).build();
        let ctx=self.context().unwrap();
        let action=action.to_owned();
        glib::MainContext::default().spawn_local(async move {
            let result:Result<Vec<gio::File>,glib::Error>=if action.contains("folder") {
                dialog.select_folder_future(Some(&ctx.window)).await.map(|f|vec![f])
            }else{
                dialog.open_multiple_future(Some(&ctx.window)).await.map(|files| (0..files.n_items()).filter_map(|i|files.item(i).and_downcast::<gio::File>()).collect())
            };
            match result {
                Ok(files)=>{
                    let paths:Vec<String>=files.iter().map(|file|file.path().map(|p|p.to_string_lossy().into_owned()).unwrap_or_else(||file.uri().to_string())).collect();
                    if action=="add-sub-tracks"||action=="add-audio-tracks" {
                        for path in paths{ctx.command(&[if action=="add-sub-tracks"{"sub-add"}else{"audio-add"},&path,"select"]);}
                    }else{ctx.open(&paths,action.starts_with("add-"));}
                }
                Err(error)=>if !error.matches(gtk::DialogError::Dismissed)&&!error.matches(gtk::DialogError::Cancelled){ctx.toast(&error.to_string());}
            }
        });
    }
    fn url_dialog(&self,append:bool){
        let dialog=adw::AlertDialog::builder().heading(gettextrs::gettext("Open URL")).build();
        let entry=gtk::Entry::builder().placeholder_text("https://").activates_default(true).build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel",&gettextrs::gettext("Cancel"));
        dialog.add_response("open",&gettextrs::gettext("Open"));
        dialog.set_response_appearance("open",adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("open"));
        dialog.set_close_response("cancel");
        let ctx=self.context().unwrap();
        dialog.connect_response(None,move|_,response|{if response=="open"&&!entry.text().trim().is_empty(){ctx.open(&[entry.text().trim().to_owned()],append);}});
        dialog.present(Some(self));
    }
    fn connect_controls(&self){
        let imp=self.imp();
        let weak=self.downgrade();
        imp.fullscreen_btn.connect_clicked(move |_|{if let Some(win)=weak.upgrade(){win.action("fullscreen")}});
        let weak=self.downgrade();
        imp.volume_scale.connect_value_changed(move|scale|{if let Some(win)=weak.upgrade(){if !win.imp().syncing.get(){if let Some(ctx)=win.context(){ctx.set("volume",&scale.value().to_string());}}}});
        let weak=self.downgrade();
        imp.mute_toggle_btn.connect_toggled(move|button|{if let Some(win)=weak.upgrade(){if !win.imp().syncing.get(){if let Some(ctx)=win.context(){ctx.set("mute",if button.is_active(){"yes"}else{"no"});}}}});
        let weak=self.downgrade();
        imp.ab_loop_btn.connect_clicked(move |_|{if let Some(win)=weak.upgrade(){if let Some(ctx)=win.context(){ctx.command(&["ab-loop"]);}}});
        let weak=self.downgrade();
        imp.loop_btn.connect_clicked(move |_|{
            if let Some(win)=weak.upgrade(){if let Some(ctx)=win.context(){
                let next=match ctx.settings.string("loop-state").as_str(){"off"=>"playlist","playlist"=>"file",_=>"off"};
                ctx.set("loop-playlist",if next=="playlist"{"inf"}else{"no"});
                ctx.set("loop-file",if next=="file"{"inf"}else{"no"});
                let _=ctx.settings.set_string("loop-state",next);
                win.imp().loop_btn.set_icon_name(if next=="file"{"cine-repeat-file-symbolic"}else{"cine-playlist-repeat-symbolic"});
            }}
        });
        let hover=gtk::EventControllerMotion::new();
        let weak=self.downgrade();
        hover.connect_motion(move|_,x,_|{
            let Some(win)=weak.upgrade()else{return};
            if let Some(source)=win.imp().preview_idle.borrow_mut().take(){source.remove();}
            let Some(ctx)=win.context()else{return};
            let duration=ctx.value("duration").as_f64().unwrap_or(0.0);
            let width=win.imp().video_progress_scale.width().max(1) as f64;
            let time=(x/width*duration).clamp(0.0,duration.max(0.0));
            win.imp().video_progress_scale.set_tooltip_text(Some(&cine_core::format_time(time)));
            if !ctx.settings.boolean("thumbnail-preview")||win.imp().dragging.get(){win.imp().preview.borrow_mut().take();return;}
            let path=ctx.value("path").as_str().unwrap_or_default().to_owned();
            if path.is_empty()||!cine_core::is_local_path(&path){return;}
            let mut preview=win.imp().preview.borrow_mut();
            if preview.as_ref().is_some_and(|p|p.path!=path){preview.take();}
            if preview.is_none(){
                match crate::preview::Preview::new(&win.imp().video_progress_scale,path,ctx.settings.boolean("hwdec")){
                    Ok(value)=>*preview=Some(value),
                    Err(error)=>crate::log(&error),
                }
            }
            if let Some(preview)=preview.as_ref(){preview.seek(time,x as i32);}
        });
        let weak=self.downgrade();
        hover.connect_leave(move|_|{
            let Some(win)=weak.upgrade()else{return};
            if let Some(preview)=win.imp().preview.borrow().as_ref(){preview.hide();}
            // Free the second mpv core after 10s idle; motion cancels this.
            if let Some(source)=win.imp().preview_idle.borrow_mut().take(){source.remove();}
            let weak2=win.downgrade();
            *win.imp().preview_idle.borrow_mut()=Some(glib::timeout_add_local_once(std::time::Duration::from_secs(10),move||{
                if let Some(win)=weak2.upgrade(){
                    win.imp().preview_idle.borrow_mut().take();
                    win.imp().preview.borrow_mut().take();
                }
            }));
        });
        imp.video_progress_scale.add_controller(hover);
        let click=gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak=self.downgrade();
        click.connect_pressed(move|_,_,_,_|{if let Some(win)=weak.upgrade(){win.imp().dragging.set(true);if let Some(ctx)=win.context(){win.imp().was_paused.set(ctx.value("pause").as_bool().unwrap_or(false));ctx.set("pause","yes");}}});
        let weak=self.downgrade();
        click.connect_released(move|_,_,_,_|{if let Some(win)=weak.upgrade(){if let Some(ctx)=win.context(){ctx.command(&["seek",&win.imp().video_progress_scale.value().to_string(),"absolute+exact"]);ctx.set("pause",if win.imp().was_paused.get(){"yes"}else{"no"});}win.imp().dragging.set(false);}});
        imp.video_progress_scale.add_controller(click);
        let weak=self.downgrade();
        imp.video_progress_scale.connect_change_value(move|_,_,value|{if let Some(win)=weak.upgrade(){if !win.imp().syncing.get(){if let Some(ctx)=win.context(){ctx.command(&["seek",&value.to_string(),"absolute+exact"]);}}}glib::Propagation::Proceed});
        let keys=gtk::EventControllerKey::new();
        let weak=self.downgrade();
        keys.connect_key_pressed(move|_,key,_,modifiers|{
            let Some(win)=weak.upgrade()else{return glib::Propagation::Proceed};
            if gtk::prelude::GtkWindowExt::focus(&win).is_some_and(|widget|widget.is::<gtk::Text>()||widget.is::<gtk::Entry>()){return glib::Propagation::Proceed;}
            let Some(ctx)=win.context()else{return glib::Propagation::Proceed};
            if key==gdk::Key::space {
                if win.imp().hold.borrow().is_none()&&!win.imp().holding.get(){
                    let weak=win.downgrade();
                    *win.imp().hold.borrow_mut()=Some(glib::timeout_add_local_once(std::time::Duration::from_millis(500),move||{
                        if let Some(win)=weak.upgrade(){win.imp().hold.borrow_mut().take();win.imp().holding.set(true);if let Some(ctx)=win.context(){let speed=ctx.value("speed").as_f64().unwrap_or(1.0);win.imp().speed_before_hold.set(speed);ctx.set("speed",&(speed*2.0).to_string());}}
                    }));
                }
                return glib::Propagation::Stop;
            }
            let name=match key{
                gdk::Key::Left=>"LEFT".into(),gdk::Key::Right=>"RIGHT".into(),gdk::Key::Up=>"UP".into(),gdk::Key::Down=>"DOWN".into(),
                gdk::Key::Escape=>{win.unfullscreen();return glib::Propagation::Stop;},
                gdk::Key::Return=>"ENTER".into(),gdk::Key::BackSpace=>"BS".into(),
                _=>key.to_unicode().map(|v|v.to_string()).unwrap_or_else(||key.name().map(|s|s.to_string()).unwrap_or_default()),
            };
            if name.is_empty(){return glib::Propagation::Proceed;}
            let mut combo=String::new();
            if modifiers.contains(gdk::ModifierType::CONTROL_MASK){combo.push_str("Ctrl+");}
            if modifiers.contains(gdk::ModifierType::ALT_MASK){combo.push_str("Alt+");}
            if modifiers.contains(gdk::ModifierType::SHIFT_MASK)&&key.to_unicode().is_none(){combo.push_str("Shift+");}
            combo.push_str(&name);
            ctx.command(&["keypress",&combo]);
            glib::Propagation::Stop
        });
        let weak=self.downgrade();
        keys.connect_key_released(move|_,key,_,_|{if key==gdk::Key::space{if let Some(win)=weak.upgrade(){win.release_space(true);}}});
        self.add_controller(keys);
        let weak=self.downgrade();
        self.connect_is_active_notify(move|win|{if !win.is_active(){if let Some(win)=weak.upgrade(){win.release_space(false);}}});
        let motion=gtk::EventControllerMotion::new();
        let weak=self.downgrade();
        motion.connect_motion(move|_,_,y|{if let Some(win)=weak.upgrade(){
            win.imp().pointer_over_controls.set(y<70.0||y>win.height() as f64-150.0);
            win.show_controls();
        }});
        imp.video_overlay.add_controller(motion);
        let click=gtk::GestureClick::new();
        click.set_button(0);
        let weak=self.downgrade();
        click.connect_released(move|gesture,count,x,y|{
            let Some(win)=weak.upgrade()else{return};
            let imp=win.imp();
            // Overlay controls handle their own pointer events.
            if y<65.0||(imp.controls_box.is_visible()&&y>win.height() as f64-140.0){return;}
            if let Some(ctx)=win.context(){
                match gesture.current_button(){
                    1 if count==2=>{
                        if let Some(source)=imp.single_click.borrow_mut().take(){source.remove();}
                        win.action("fullscreen");
                    },
                    1 if ctx.settings.int("left-click")<2=>{
                        if let Some(source)=imp.single_click.borrow_mut().take(){source.remove();}
                        let weak=win.downgrade();
                        *imp.single_click.borrow_mut()=Some(glib::timeout_add_local_once(std::time::Duration::from_millis(250),move||{
                            if let Some(win)=weak.upgrade(){win.imp().single_click.borrow_mut().take();if let Some(ctx)=win.context(){ctx.command(&["cycle","pause"]);}}
                        }));
                    },
                    1=>ctx.command(&["keypress","MBTN_LEFT"]),
                    2=>ctx.command(&["keypress","MBTN_MID"]),
                    8=>ctx.command(&["keypress","MBTN_BACK"]),
                    9=>ctx.command(&["keypress","MBTN_FORWARD"]),
                    3 if ctx.settings.int("right-click")==1=>{imp.context_popover_menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32,y as i32,1,1)));imp.context_popover_menu.popup();},
                    3 if ctx.settings.int("right-click")==0=>ctx.command(&["cycle","pause"]),
                    _=>{}
                }
            }
        });
        imp.video_overlay.add_controller(click);
        let drop=gtk::DropTarget::new(gdk::FileList::static_type(),gdk::DragAction::COPY);
        let weak=self.downgrade();
        drop.connect_drop(move|_,value,_,_|{
            let (Some(win),Ok(list))=(weak.upgrade(),value.get::<gdk::FileList>())else{return false};
            let paths:Vec<String>=list.files().iter().map(|f|f.path().map(|p|p.to_string_lossy().into_owned()).unwrap_or_else(||f.uri().to_string())).collect();
            if paths.len()==1&&std::path::Path::new(&paths[0]).extension().and_then(|s|s.to_str()).is_some_and(|s|["srt","ass","ssa","vtt","sub"].contains(&s.to_lowercase().as_str())){
                if let Some(ctx)=win.context(){ctx.command(&["sub-add",&paths[0],"select"]);}
            }else{win.open(&paths,false);}
            true
        });
        self.add_controller(drop);
    }
    fn show_controls(&self){
        self.set_cursor_from_name(None);
        self.imp().revealer_ui.set_reveal_child(true);
        if let Some(source)=self.imp().hide_ui.borrow_mut().take(){source.remove();}
        let weak=self.downgrade();
        *self.imp().hide_ui.borrow_mut()=Some(glib::timeout_add_local_once(std::time::Duration::from_secs(2),move||{
            let Some(win)=weak.upgrade()else{return};
            win.imp().hide_ui.borrow_mut().take();
            let idle=win.context().is_none_or(|ctx|ctx.value("idle-active").as_bool()!=Some(false));
            fn menu_open(widget:&gtk::Widget)->bool{
                if widget.downcast_ref::<gtk::MenuButton>().is_some_and(|button|button.is_active()){return true;}
                let mut child=widget.first_child();
                while let Some(value)=child{child=value.next_sibling();if menu_open(&value){return true;}}
                false
            }
            if !idle&&!win.imp().pointer_over_controls.get()&&!menu_open(win.imp().revealer_ui.upcast_ref())&&!win.imp().context_popover_menu.is_visible(){
                win.imp().revealer_ui.set_reveal_child(false);
                if let Some(preview)=win.imp().preview.borrow().as_ref(){preview.hide();}
                if win.is_fullscreen(){win.set_cursor_from_name(Some("none"));}
            }
        }));
    }
    fn resize_for_video(&self,params:&serde_json::Value){
        let Some(ctx)=self.context()else{return};
        if !ctx.settings.boolean("auto-window-resize")||self.is_maximized()||self.is_fullscreen(){return;}
        let (Some(width),Some(height))=(params["dw"].as_f64(),params["dh"].as_f64())else{return};
        if width<=0.0||height<=0.0{return;}
        let monitor=self.surface().and_then(|surface|gtk::prelude::RootExt::display(self).monitor_at_surface(&surface));
        let (max_width,max_height)=monitor.map(|m|{let r=m.geometry();(r.width() as f64*0.85,r.height() as f64*0.85)}).unwrap_or((1200.0,800.0));
        let fit=(max_width/width).min(max_height/height).min(1.0);
        self.set_default_size((width*fit).round().max(332.0) as i32,(height*fit).round().max(187.0) as i32);
    }
    fn release_space(&self,toggle:bool){
        if let Some(source)=self.imp().hold.borrow_mut().take(){source.remove();if toggle{if let Some(ctx)=self.context(){ctx.command(&["cycle","pause"]);}}}
        if self.imp().holding.replace(false){if let Some(ctx)=self.context(){ctx.set("speed",&self.imp().speed_before_hold.get().to_string());}}
    }
    fn update_property(&self,name:&str,value:serde_json::Value){
        let Some(ctx)=self.context()else{return};
        ctx.properties.borrow_mut().insert(name.into(),value.clone());
        let imp=self.imp();
        imp.syncing.set(true);
        match name{
            "pause"=>imp.play_pause_btn.set_icon_name(if value.as_bool().unwrap_or(false){"cine-playback-start-symbolic"}else{"cine-playback-pause-symbolic"}),
            "idle-active"=>{let idle=value.as_bool().unwrap_or(true);imp.start_page.set_visible(idle);imp.controls_box.set_visible(!idle);},
            "media-title"=>{let title=value.as_str().unwrap_or("Cine");self.set_title(Some(title));imp.title_widget.set_title(title);imp.title_widget.set_visible(!title.is_empty()&&title!="Cine");},
            "duration"=>{imp.video_progress_scale.set_range(0.0,value.as_f64().unwrap_or(1.0).max(1.0));self.update_time();},
            "time-pos"=>{if !imp.dragging.get(){imp.video_progress_scale.set_value(value.as_f64().unwrap_or(0.0));}self.update_time();},
            "volume"=>{let volume=value.as_f64().unwrap_or(100.0);imp.volume_scale.set_value(volume);let _=ctx.settings.set_int("volume",volume as i32);},
            "mute"=>imp.mute_toggle_btn.set_active(value.as_bool().unwrap_or(false)),
            "seeking"|"paused-for-cache"=>imp.spinner.set_visible(value.as_bool().unwrap_or(false)),
            "track-list"=>self.update_tracks(&value),
            "chapter-list"=>self.update_chapters(&value),
            "path"=>{self.imp().preview.borrow_mut().take();},
            "playlist"|"playlist-pos"=>{let position=ctx.value("playlist-pos").as_i64().unwrap_or(-1);let len=ctx.value("playlist").as_array().map_or(0,|v|v.len());imp.previous_btn.set_sensitive(position>0);imp.next_btn.set_sensitive(position>=0&&(position as usize)+1<len);},
            "video-out-params"=>self.resize_for_video(&value),
            "video-params"=>imp.audio_only_icon.set_visible(value.is_null()),
            "fullscreen"=>if value.as_bool().unwrap_or(false){self.fullscreen()}else{self.unfullscreen()},
            _=>{}
        }
        imp.syncing.set(false);
    }
    fn update_time(&self){
        if let Some(ctx)=self.context(){let position=ctx.value("time-pos").as_f64().unwrap_or(0.0);let duration=ctx.value("duration").as_f64().unwrap_or(0.0);
            self.imp().time_total_label.set_label(&cine_core::format_time(duration));
            self.imp().time_elapsed_label.set_label(&if self.imp().remaining.get(){format!("-{}",cine_core::format_time((duration-position).max(0.0)))}else{cine_core::format_time(position)});
        }
    }
    fn update_tracks(&self,value:&serde_json::Value){
        let imp=self.imp();
        for (menu,kind,action) in [(&*imp.subtitles_menu,"sub","win.subtitle-track"),(&*imp.audio_tracks_menu,"audio","win.audio-track"),(&*imp.video_tracks_menu,"video","win.video-track")]{
            menu.remove_all();
            let none=gio::MenuItem::new(Some(&gettextrs::gettext("None")),None);none.set_action_and_target_value(Some(action),Some(&(-1_i32).to_variant()));menu.append_item(&none);
            if let Some(tracks)=value.as_array(){for track in tracks{if track["type"].as_str()!=Some(kind){continue;}
                let id=track["id"].as_i64().unwrap_or(0) as i32;
                let label=track["title"].as_str().or_else(||track["lang"].as_str()).map(str::to_owned).unwrap_or_else(||format!("{} {}",kind,id));
                let item=gio::MenuItem::new(Some(&label),None);item.set_action_and_target_value(Some(action),Some(&id.to_variant()));menu.append_item(&item);
                if track["selected"].as_bool()==Some(true){if let Some(action)=self.lookup_action(action.trim_start_matches("win.")).and_downcast::<gio::SimpleAction>(){action.set_state(&id.to_variant());}}
            }}
        }
    }
    fn update_chapters(&self,value:&serde_json::Value){
        self.imp().chapters_menu.remove_all();
        if let Some(chapters)=value.as_array(){for(index,chapter)in chapters.iter().enumerate(){
            let title=chapter["title"].as_str().map(str::to_owned).unwrap_or_else(||format!("Chapter {}",index+1));
            let item=gio::MenuItem::new(Some(&title),None);item.set_action_and_target_value(Some("win.chapter"),Some(&(index as i32).to_variant()));self.imp().chapters_menu.append_item(&item);
        }}
    }
    fn record_history(&self) {
        let generation=self.imp().history_generation.get().wrapping_add(1);
        self.imp().history_generation.set(generation);
        let weak=self.downgrade();
        // Let the owned property events accompanying FILE_LOADED reach GTK first.
        glib::timeout_add_local_once(std::time::Duration::from_millis(100),move||{
            let Some(window)=weak.upgrade()else{return};
            if window.imp().closing.get()||window.imp().history_generation.get()!=generation{return;}
            let Some(ctx)=window.context()else{return};
            let path=ctx.value("path").as_str().unwrap_or_default().to_owned();
            if path.is_empty(){return;}
            let time=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_secs_f64()).unwrap_or(0.0);
            let entry=serde_json::json!({"path":path,"time":time,"title":ctx.value("media-title").as_str().unwrap_or_default()});
            let history=ctx.value("watch-history-path").as_str().map(std::path::PathBuf::from).unwrap_or_else(||ctx.config_dir.join("watch_history.jsonl"));
            let completion=crate::history_store::append(history,entry);
            window.imp().history_writes.set(window.imp().history_writes.get()+1);
            let weak=window.downgrade();
            glib::spawn_future_local(async move{
                if let Ok(Err(error))=completion.recv().await{crate::log(&error);}
                if let Some(window)=weak.upgrade(){window.imp().history_writes.set(window.imp().history_writes.get().saturating_sub(1));}
            });
        });
    }
    fn begin_close(&self){
        if self.imp().closing.replace(true){return;}
        self.release_space(false);
        if let Some(ctx)=self.context(){
            if ctx.settings.boolean("save-session") { ctx.persist_session(false); }
            let _=ctx.settings.set_boolean("is-maximized",self.is_maximized());
            if ctx.settings.boolean("save-video-position"){ctx.command(&["write-watch-later-config"]);}
            self.imp().preview.borrow_mut().take();
            if let Some(video)=self.imp().video.borrow_mut().take(){video.release();}
            ctx.player.shutdown();
        }
    }
}
