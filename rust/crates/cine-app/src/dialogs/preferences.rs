use super::*;
use std::cell::Cell;
use adw::{prelude::*, subclass::prelude::*};
use gtk::gdk;

mod imp {
    use super::*;
    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/diegopvlk/Cine/preferences.ui")]
    pub struct Preferences {
        pub ctx: Context,
        pub syncing: Cell<bool>,
        pub settings_handlers: RefCell<Vec<(gio::Settings,glib::SignalHandlerId)>>,
        #[template_child] pub warning_header_btn: TemplateChild<gtk::MenuButton>,
        #[template_child] pub about_permissions_label: TemplateChild<gtk::Label>,
        #[template_child] pub cmd_label: TemplateChild<gtk::Label>,
        #[template_child] pub copy_cmd_button: TemplateChild<gtk::Button>,
        #[template_child] pub open_new_row: TemplateChild<adw::SwitchRow>,
        #[template_child] pub thumb_preview_row: TemplateChild<adw::SwitchRow>,
        #[template_child] pub auto_resize_row: TemplateChild<adw::SwitchRow>,
        #[template_child] pub offload_row: TemplateChild<adw::SwitchRow>,
        #[template_child] pub hwdec_row: TemplateChild<adw::SwitchRow>,
        #[template_child] pub normalize_volume_row: TemplateChild<adw::SwitchRow>,
        #[template_child] pub save_session_switch: TemplateChild<gtk::Switch>,
        #[template_child] pub save_position_switch: TemplateChild<gtk::Switch>,
        #[template_child] pub sub_color_row: TemplateChild<adw::ActionRow>,
        #[template_child] pub reset_sub_color: TemplateChild<gtk::Button>,
        #[template_child] pub reset_sub_font: TemplateChild<gtk::Button>,
        #[template_child] pub font_row: TemplateChild<adw::ActionRow>,
        #[template_child] pub font_label: TemplateChild<gtk::Label>,
        #[template_child] pub subtitle_scale_row: TemplateChild<adw::SpinRow>,
        #[template_child] pub sub_color_btn: TemplateChild<gtk::ColorDialogButton>,
        #[template_child] pub sub_bg_color_btn: TemplateChild<gtk::ColorDialogButton>,
        #[template_child] pub primary_click_row: TemplateChild<adw::ComboRow>,
        #[template_child] pub secondary_click_row: TemplateChild<adw::ComboRow>,
        #[template_child] pub subtitle_bg_switch: TemplateChild<gtk::Switch>,
        #[template_child] pub subtitle_lang_row: TemplateChild<adw::EntryRow>,
        #[template_child] pub audio_lang_row: TemplateChild<adw::EntryRow>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Preferences {
        const NAME: &'static str = "Preferences";
        type Type = super::Preferences;
        type ParentType = adw::Dialog;
        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            template_scope!(klass, super::Preferences, ["_on_open_config_dir","_on_btn_warning_map","_on_warning_header_btn_map","_on_copy_cmd_btn_clicked","_on_warning_popover_closed"]);
        }
        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {obj.init_template();}
    }
    impl ObjectImpl for Preferences {
        fn dispose(&self) {
            for (settings,id) in self.settings_handlers.borrow_mut().drain(..) {settings.disconnect(id);}
            self.dispose_template();
        }
    }
    impl WidgetImpl for Preferences {}
    impl AdwDialogImpl for Preferences {}
}
glib::wrapper! {
    pub struct Preferences(ObjectSubclass<imp::Preferences>) @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}
pub(super) fn present(ctx: Rc<UiContext>) {
    let dialog: Preferences=glib::Object::new();
    dialog.attach(&ctx);
    dialog.present(Some(&ctx.window));
}
fn rgba(value: &str) -> Option<gdk::RGBA> {
    let hex=value.strip_prefix('#')?;
    if hex.len()==8 && hex.is_ascii() {
        let a=u8::from_str_radix(&hex[0..2],16).ok()?;
        let r=u8::from_str_radix(&hex[2..4],16).ok()?;
        let g=u8::from_str_radix(&hex[4..6],16).ok()?;
        let b=u8::from_str_radix(&hex[6..8],16).ok()?;
        Some(gdk::RGBA::new(r as f32/255.0,g as f32/255.0,b as f32/255.0,a as f32/255.0))
    } else {gdk::RGBA::parse(value).ok()}
}
fn mpv_color(color: &gdk::RGBA) -> String {
    let c=|v:f32| (v.clamp(0.0,1.0)*255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}",c(color.alpha()),c(color.red()),c(color.green()),c(color.blue()))
}
impl Preferences {
    fn attach(&self,ctx: &Rc<UiContext>) {
        let i=self.imp(); *i.ctx.borrow_mut()=Rc::downgrade(ctx);
        self.sync_back(ctx);
        let settings=&ctx.settings;
        macro_rules! bind {($key:literal,$child:ident,$property:literal)=>{settings.bind($key,&i.$child.get(),$property).build();};}
        bind!("open-new-windows",open_new_row,"active");
        bind!("thumbnail-preview",thumb_preview_row,"active");
        bind!("normalize-volume",normalize_volume_row,"active");
        bind!("auto-window-resize",auto_resize_row,"active");
        bind!("graphics-offload",offload_row,"active");
        bind!("hwdec",hwdec_row,"active");
        bind!("save-session",save_session_switch,"active");
        bind!("save-video-position",save_position_switch,"active");
        bind!("subtitle-scale",subtitle_scale_row,"value");
        bind!("subtitle-bg",subtitle_bg_switch,"active");
        bind!("left-click",primary_click_row,"selected");
        bind!("right-click",secondary_click_row,"selected");
        bind!("subtitle-languages",subtitle_lang_row,"text");
        bind!("audio-languages",audio_lang_row,"text");
        self.refresh_colors(settings);
        i.font_label.set_label(&settings.string("subtitle-font"));
        for key in ["subtitle-color","subtitle-bg-color","subtitle-scale","subtitle-font","subtitle-languages","subtitle-bg","audio-languages","hwdec","normalize-volume","save-video-position","auto-window-resize","graphics-offload"] {
            let weak=self.downgrade();
            let id=settings.connect_changed(Some(key),move |settings,key| {if let Some(obj)=weak.upgrade() {obj.setting_changed(settings,key);}});
            i.settings_handlers.borrow_mut().push((settings.clone(),id));
        }
        let weak=self.downgrade();
        i.sub_color_btn.connect_rgba_notify(move |btn| {if let Some(obj)=weak.upgrade() {obj.save_color("subtitle-color",btn);}});
        let weak=self.downgrade();
        i.sub_bg_color_btn.connect_rgba_notify(move |btn| {if let Some(obj)=weak.upgrade() {obj.save_color("subtitle-bg-color",btn);}});
        let weak=self.downgrade();
        i.reset_sub_color.connect_clicked(move |_| {if let Some(obj)=weak.upgrade() {if let Some(ctx)=context(&obj.imp().ctx) {obj.write_setting(&ctx,"subtitle-color","#ebebeb");}}});
        let weak=self.downgrade();
        i.reset_sub_font.connect_clicked(move |_| {if let Some(obj)=weak.upgrade() {if let Some(ctx)=context(&obj.imp().ctx) {
            obj.write_setting(&ctx,"subtitle-font",if cfg!(windows) {"Segoe UI Semibold"} else {"Adwaita Sans SemiBold"});
        }}});
        let weak=self.downgrade();
        i.font_row.connect_activated(move |_| {if let Some(obj)=weak.upgrade() {obj.choose_font();}});
        self.connect_closed(|obj| {for (settings,id) in obj.imp().settings_handlers.borrow_mut().drain(..) {settings.disconnect(id);}});
        // Window state belongs to the main window; reflect the actual state into
        // the existing setting rather than changing it when opening this dialog.
        if let Err(e)=settings.set_boolean("is-maximized",ctx.window.is_maximized()) {ctx.toast(&e.to_string());}
    }
    fn write_setting(&self,ctx:&UiContext,key:&str,value:&str) {
        if let Err(e)=ctx.settings.set_string(key,value) {ctx.toast(&e.to_string());}
    }
    fn sync_back(&self,ctx:&UiContext) {
        for (key,prop) in [("subtitle-color","sub-color"),("subtitle-font","sub-font"),("subtitle-bg-color","sub-back-color")] {
            if let Some(value)=ctx.value(prop).as_str() {self.write_setting(ctx,key,value);}
        }
        for (key,prop) in [("audio-languages","alang"),("subtitle-languages","slang")] {
            let val=ctx.value(prop);
            let text=val.as_str().map(str::to_owned).or_else(|| val.as_array().map(|a| a.iter().filter_map(|s|s.as_str()).collect::<Vec<_>>().join(",")));
            if let Some(text)=text {self.write_setting(ctx,key,&text);}
        }
        for (key,prop) in [("save-video-position","save-position-on-quit"),("auto-window-resize","auto-window-resize")] {
            let val=ctx.value(prop); if let Some(value)=val.as_bool().or_else(||val.as_str().map(|s|s=="yes")) {
                if let Err(e)=ctx.settings.set_boolean(key,value) {ctx.toast(&e.to_string());}
            }
        }
        if let Some(volume)=ctx.value("volume").as_f64() {if let Err(e)=ctx.settings.set_int("volume",volume.round().clamp(0.0,i32::MAX as f64) as i32) {ctx.toast(&e.to_string());}}
        if let Some(scale)=ctx.value("sub-scale").as_f64() {if let Err(e)=ctx.settings.set_double("subtitle-scale",scale) {ctx.toast(&e.to_string());}}
        if let Some(style)=ctx.value("sub-border-style").as_str() {if let Err(e)=ctx.settings.set_boolean("subtitle-bg",style=="background-box") {ctx.toast(&e.to_string());}}
    }
    fn refresh_colors(&self,settings:&gio::Settings) {
        let i=self.imp(); i.syncing.set(true);
        if let Some(color)=rgba(&settings.string("subtitle-color")) {i.sub_color_btn.set_rgba(&color);}
        if let Some(color)=rgba(&settings.string("subtitle-bg-color")) {i.sub_bg_color_btn.set_rgba(&color);}
        i.syncing.set(false);
    }
    fn save_color(&self,key:&str,button:&gtk::ColorDialogButton) {
        if self.imp().syncing.get() {return;}
        if let Some(ctx)=context(&self.imp().ctx) {self.write_setting(&ctx,key,&mpv_color(&button.rgba()));}
    }
    fn setting_changed(&self,settings:&gio::Settings,key:&str) {
        let Some(ctx)=context(&self.imp().ctx) else {return;};
        match key {
            "subtitle-color" => {set(&ctx,"sub-color",&settings.string(key)); self.refresh_colors(settings);}
            "subtitle-font" => {let value=settings.string(key); set(&ctx,"sub-font",&value); self.imp().font_label.set_label(&value);}
            "subtitle-scale" => set(&ctx,"sub-scale",&settings.double(key).to_string()),
            "subtitle-languages" => set(&ctx,"slang",&settings.string(key)),
            "audio-languages" => set(&ctx,"alang",&settings.string(key)),
            "subtitle-bg-color" | "subtitle-bg" => {
                let bg=settings.boolean("subtitle-bg");
                let background=settings.string("subtitle-bg-color");
                set(&ctx,"sub-border-style",if bg {"background-box"} else {"outline-and-shadow"});
                set(&ctx,"sub-shadow-offset",if bg {"8"} else {"0.6"});
                set(&ctx,"sub-back-color",if bg {background.as_str()} else {"#97000000"});
                set(&ctx,"sub-border-color",if bg {background.as_str()} else {"#B6000000"});
                if !bg {set(&ctx,"sub-shadow-color","#97000000");}
                self.refresh_colors(settings);
            }
            "save-video-position" => set(&ctx,"save-position-on-quit",if settings.boolean(key) {"yes"} else {"no"}),
            "auto-window-resize" => set(&ctx,"auto-window-resize",if settings.boolean(key) {"yes"} else {"no"}),
            "normalize-volume" => if settings.boolean(key) {ctx.command(&["af","add","@cine_loudnorm:lavfi=[loudnorm=I=-20]"]);} else {ctx.command(&["af","remove","@cine_loudnorm"]);},
            "hwdec" => {
                let value=ctx.value("hwdec");
                let mut drivers:Vec<String>=if let Some(list)=value.as_array() {list.iter().filter_map(|v|v.as_str().map(str::to_owned)).collect()} else {value.as_str().unwrap_or("").split(',').filter(|s|!s.is_empty()).map(str::to_owned).collect()};
                drivers.retain(|s|s!="no" && s!="auto");
                if settings.boolean(key) {drivers.push("auto".into());} else {drivers.insert(0,"no".into());}
                set(&ctx,"hwdec",&drivers.join(","));
            }
            "graphics-offload" => update_offload(ctx.window.upcast_ref(),settings.boolean(key)),
            _=>{}
        }
    }
    fn choose_font(&self) {
        let Some(ctx)=context(&self.imp().ctx) else {return;};
        let chooser=gtk::FontDialog::new();
        let initial=gtk::pango::FontDescription::from_string(&ctx.settings.string("subtitle-font"));
        let weak=self.downgrade();
        chooser.choose_font(Some(&ctx.window),Some(&initial),None::<&gio::Cancellable>,move |result| {
            let Some(obj)=weak.upgrade() else {return;}; let Some(ctx)=context(&obj.imp().ctx) else {return;};
            match result {
                Ok(mut font)=> {font.unset_fields(gtk::pango::FontMask::SIZE); obj.write_setting(&ctx,"subtitle-font",&font.to_string());}
                Err(error)=>native_error(&ctx,error)
            }
        });
    }
    fn dispatch(&self,name:&str,values:&[glib::Value]) {
        let i=self.imp(); let Some(ctx)=context(&i.ctx) else {return;};
        match name {
            "_on_open_config_dir"=> {
                if let Err(e)=std::fs::create_dir_all(&ctx.config_dir) {ctx.toast(&e.to_string()); return;}
                let launcher=gtk::FileLauncher::new(Some(&gio::File::for_path(&ctx.config_dir)));
                let weak=Rc::downgrade(&ctx);
                launcher.launch(Some(&ctx.window),None::<&gio::Cancellable>,move |result| {if let (Some(ctx),Err(e))=(weak.upgrade(),result) {native_error(&ctx,e);}});
            }
            "_on_btn_warning_map"=> {
                if let Some(button)=values.first().and_then(|v|v.get::<gtk::MenuButton>().ok()) {button.set_visible(flatpak_restricted());}
            }
            "_on_warning_header_btn_map"=> {
                i.warning_header_btn.set_visible(std::env::var_os("FLATPAK_ID").is_some());
                i.about_permissions_label.set_text(if flatpak_restricted() {"Some features need access to folders containing your media. Use Flatseal to choose folders, or grant access using the command below."} else {"Access to media folders is enabled."});
                i.cmd_label.set_visible(flatpak_restricted()); i.copy_cmd_button.set_visible(flatpak_restricted());
            }
            "_on_copy_cmd_btn_clicked"=> {self.clipboard().set_text(&i.cmd_label.text()); i.copy_cmd_button.set_label("Copied"); i.copy_cmd_button.remove_css_class("suggested-action");}
            "_on_warning_popover_closed"=> {i.copy_cmd_button.set_label("Copy"); i.copy_cmd_button.add_css_class("suggested-action");}
            _=>{}
        }
    }
}
fn flatpak_restricted()->bool {
    if std::env::var_os("FLATPAK_ID").is_none() && std::env::var("container").ok().as_deref()!=Some("flatpak") {return false;}
    !std::fs::read_to_string("/.flatpak-info").ok().is_some_and(|text|text.lines().any(|line|line.strip_prefix("filesystems=").is_some_and(|list|list.split(';').any(|p|p=="host" || p=="host:rw"))))
}
fn update_offload(widget:&gtk::Widget,enabled:bool) {
    if let Some(offload)=widget.downcast_ref::<gtk::GraphicsOffload>() {offload.set_enabled(if enabled {gtk::GraphicsOffloadEnabled::Enabled} else {gtk::GraphicsOffloadEnabled::Disabled});}
    let mut child=widget.first_child();
    while let Some(widget)=child {child=widget.next_sibling(); update_offload(&widget,enabled);}
}
