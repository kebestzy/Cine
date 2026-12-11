use super::*;
use std::cell::Cell;
use gtk::subclass::prelude::*;

// GtkMenuButton is derivable at runtime (GTK uses G_DEFINE_TYPE_WITH_CODE),
// but gtk-rs does not expose its private C instance/class layouts or an impl
// trait. Reserve an opaque prefix larger than those layouts and let the normal
// Widget subclass machinery chain all vfuncs. Never access that opaque storage.
// The query below checks the bound against the installed GTK before use.
#[repr(C)]
pub struct OptionsInstance { parent_storage: [usize; 128] }
unsafe impl glib::subclass::types::InstanceStruct for OptionsInstance { type Type = imp::OptionsMenuButton; }
#[repr(C)]
pub struct OptionsClass { parent_storage: [usize; 256] }
unsafe impl glib::subclass::types::ClassStruct for OptionsClass { type Type = imp::OptionsMenuButton; }
impl std::ops::Deref for OptionsClass {
    type Target = glib::Class<OptionsMenuButton>;
    fn deref(&self) -> &Self::Target { unsafe { &*(self as *const Self as *const Self::Target) } }
}
impl std::ops::DerefMut for OptionsClass {
    fn deref_mut(&mut self) -> &mut Self::Target { unsafe { &mut *(self as *mut Self as *mut Self::Target) } }
}
unsafe impl glib::subclass::types::IsSubclassable<imp::OptionsMenuButton> for gtk::MenuButton {}

mod imp {
    use super::*;
    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/diegopvlk/Cine/options.ui")]
    pub struct OptionsMenuButton {
        pub ctx: Context,
        pub syncing: Cell<bool>,
        #[template_child] pub popover: TemplateChild<gtk::Popover>,
        #[template_child] pub aspect_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub crop_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub rotate_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub flip_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub zoom_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub contrast_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub brightness_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub gamma_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub saturation_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub hue_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub sub_delay_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub audio_delay_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub speed_reset_btn: TemplateChild<gtk::Button>,
        #[template_child] pub aspect_dropdown: TemplateChild<gtk::DropDown>,
        #[template_child] pub aspect_list: TemplateChild<gtk::StringList>,
        #[template_child] pub crop_dropdown: TemplateChild<gtk::DropDown>,
        #[template_child] pub crop_list: TemplateChild<gtk::StringList>,
        #[template_child] pub zoom_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub contrast_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub brightness_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub gamma_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub saturation_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub hue_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub sub_delay_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub audio_delay_spin: TemplateChild<gtk::SpinButton>,
        #[template_child] pub speed_spin: TemplateChild<gtk::SpinButton>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for OptionsMenuButton {
        const NAME: &'static str = "OptionsMenuButton";
        type Type = super::OptionsMenuButton;
        type ParentType = gtk::MenuButton;
        type Instance = super::OptionsInstance;
        type Class = super::OptionsClass;
        fn class_init(klass: &mut Self::Class) {
            use glib::translate::IntoGlib;
            let mut query = std::mem::MaybeUninit::<glib::gobject_ffi::GTypeQuery>::uninit();
            unsafe {
                glib::gobject_ffi::g_type_query(gtk::MenuButton::static_type().into_glib(), query.as_mut_ptr());
                let query = query.assume_init();
                assert!(query.instance_size as usize <= std::mem::size_of::<super::OptionsInstance>());
                assert!(query.class_size as usize <= std::mem::size_of::<super::OptionsClass>());
            }
            klass.bind_template();
            template_scope!(klass, super::OptionsMenuButton, [
                "_on_reset_all_options", "_on_aspect_changed", "_on_aspect_reset", "_on_crop_changed", "_on_crop_reset",
                "_on_rotate_left", "_on_rotate_right", "_on_rotate_reset", "_on_flip_horiz", "_on_flip_vert", "_on_flip_reset",
                "_on_zoom_changed", "_on_zoom_reset", "_on_contrast_changed", "_on_contrast_reset",
                "_on_brightness_changed", "_on_brightness_reset", "_on_gamma_changed", "_on_gamma_reset",
                "_on_saturation_changed", "_on_saturation_reset", "_on_hue_changed", "_on_hue_reset",
                "_on_sub_delay_changed", "_on_sub_delay_reset", "_on_audio_delay_changed", "_on_audio_delay_reset", "_on_speed_changed", "_on_speed_reset"
            ]);
        }
        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) { obj.init_template(); }
    }
    impl ObjectImpl for OptionsMenuButton {
        fn constructed(&self) {
            self.parent_constructed();
            let weak = self.obj().downgrade();
            self.obj().connect_active_notify(move |button| {
                if button.is_active() { if let Some(obj) = weak.upgrade() { obj.sync(); } }
            });
            for (_, spin, _, _) in self.obj().controls() {
                spin.set_alignment(1.0);
                let mut child = spin.first_child();
                while let Some(widget) = child {
                    child = widget.next_sibling();
                    if let Ok(button) = widget.downcast::<gtk::Button>() {
                        button.add_css_class("button");
                        button.set_width_request(50);
                    }
                }
            }
        }
        fn dispose(&self) { self.dispose_template(); }
    }
    impl WidgetImpl for OptionsMenuButton {}
}
glib::wrapper! {
    pub struct OptionsMenuButton(ObjectSubclass<imp::OptionsMenuButton>)
        @extends gtk::Widget, gtk::MenuButton,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}
const RATIOS: [f64; 10] = [-1.0,16.0/9.0,4.0/3.0,1.0,1.6,2.0,2.21,2.35,2.39,1.25];
impl OptionsMenuButton {
    pub fn attach(&self, ctx: Rc<UiContext>) { *self.imp().ctx.borrow_mut() = Rc::downgrade(&ctx); self.sync(); }
    fn controls(&self) -> Vec<(&'static str, gtk::SpinButton, gtk::Button, f64)> {
        let i = self.imp();
        vec![
            ("video-zoom",i.zoom_spin.get(),i.zoom_reset_btn.get(),0.0),
            ("contrast",i.contrast_spin.get(),i.contrast_reset_btn.get(),0.0),
            ("brightness",i.brightness_spin.get(),i.brightness_reset_btn.get(),0.0),
            ("gamma",i.gamma_spin.get(),i.gamma_reset_btn.get(),0.0),
            ("saturation",i.saturation_spin.get(),i.saturation_reset_btn.get(),0.0),
            ("hue",i.hue_spin.get(),i.hue_reset_btn.get(),0.0),
            ("sub-delay",i.sub_delay_spin.get(),i.sub_delay_reset_btn.get(),0.0),
            ("audio-delay",i.audio_delay_spin.get(),i.audio_delay_reset_btn.get(),0.0),
            ("speed",i.speed_spin.get(),i.speed_reset_btn.get(),1.0),
        ]
    }
    fn reset_state(button: &gtk::Button, enabled: bool) {
        // Preserve the original workaround for pointer tracking around disabled resets.
        button.set_can_target(enabled); button.set_can_focus(enabled); button.set_opacity(if enabled {1.0} else {0.4});
    }
    fn shader_paths(ctx: &UiContext) -> [std::path::PathBuf; 2] {
        [ctx.config_dir.join("shaders/cine-flip-h.glsl"), ctx.config_dir.join("shaders/cine-flip-v.glsl")]
    }
    fn has_flip(ctx: &UiContext) -> bool {
        let paths = Self::shader_paths(ctx);
        ctx.value("glsl-shaders").as_array().is_some_and(|list| list.iter().any(|v| {
            v.as_str().is_some_and(|s| paths.iter().any(|p| p.to_string_lossy() == s))
        }))
    }
    fn sync(&self) {
        let i = self.imp(); let Some(ctx) = context(&i.ctx) else { return; };
        i.syncing.set(true);
        let aspect = number(&ctx.value("video-aspect-override"),-1.0);
        i.aspect_dropdown.set_selected(RATIOS.iter().position(|r| (*r - aspect).abs()<0.001).unwrap_or(0) as u32);
        Self::reset_state(&i.aspect_reset_btn,aspect>0.0);
        let crop = ctx.value("video-crop"); let crop = crop.as_str().unwrap_or("");
        let ratio = crop.split_once('x').and_then(|(w,h)| Some(w.parse::<f64>().ok()? / h.split('+').next()?.parse::<f64>().ok()?));
        i.crop_dropdown.set_selected(ratio.and_then(|v| RATIOS.iter().position(|r| (*r-v).abs()<0.01)).unwrap_or(0) as u32);
        Self::reset_state(&i.crop_reset_btn,!crop.is_empty());
        Self::reset_state(&i.rotate_reset_btn, number(&ctx.value("video-rotate"),0.0)!=0.0);
        Self::reset_state(&i.flip_reset_btn,Self::has_flip(&ctx));
        for (key,spin,reset,default) in self.controls() {
            let val = number(&ctx.value(key),default); spin.set_value(val); Self::reset_state(&reset,(val-default).abs()>0.001);
        }
        i.syncing.set(false);
    }
    fn flip(&self, ctx: &UiContext, index: Option<usize>) {
        let paths = Self::shader_paths(ctx);
        if let Some(n) = index {
            let source = if n==0 { include_str!("../../../../../src/shaders/flip-h.glsl") } else { include_str!("../../../../../src/shaders/flip-v.glsl") };
            if let Err(error) = std::fs::create_dir_all(paths[n].parent().unwrap()).and_then(|_| std::fs::write(&paths[n],source)) {
                ctx.toast(&format!("Could not prepare flip shader: {error}")); return;
            }
        }
        let mut shaders: Vec<String> = ctx.value("glsl-shaders").as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        for (n,path) in paths.iter().enumerate() {
            if index.is_some_and(|i| i!=n) {continue;}
            let path = path.to_string_lossy();
            let action = if index.is_some() {"toggle"} else {"remove"};
            ctx.command(&["change-list","glsl-shaders",action,&path]);
            if let Some(pos) = shaders.iter().position(|s| s==path.as_ref()) { shaders.remove(pos); }
            else if index.is_some() { shaders.push(path.into_owned()); }
        }
        ctx.properties.borrow_mut().insert("glsl-shaders".into(),serde_json::json!(shaders));
        Self::reset_state(&self.imp().flip_reset_btn,Self::has_flip(ctx));
    }
    fn dispatch(&self, name: &str, _values: &[glib::Value]) {
        let i=self.imp(); if i.syncing.get() {return;} let Some(ctx)=context(&i.ctx) else {return;};
        match name {
            "_on_reset_all_options" => {
                set(&ctx,"video-aspect-override","no"); set(&ctx,"video-crop",""); set(&ctx,"video-rotate","0"); self.flip(&ctx,None);
                for (key,_,_,default) in self.controls() {set(&ctx,key,&default.to_string());}
                self.sync();
            }
            "_on_aspect_changed" => { let n=i.aspect_dropdown.selected(); let val=i.aspect_list.string(n); set(&ctx,"video-aspect-override",if n==0 {"no"} else {val.as_deref().unwrap_or("no")}); Self::reset_state(&i.aspect_reset_btn,n!=0); }
            "_on_aspect_reset" => {set(&ctx,"video-aspect-override","no"); self.sync();}
            "_on_crop_reset" => {set(&ctx,"video-crop",""); self.sync();}
            "_on_crop_changed" => {
                let n=i.crop_dropdown.selected() as usize;
                if n==0 {set(&ctx,"video-crop","");} else if let Some(ratio)=RATIOS.get(n) {
                    let params=ctx.value("video-params");
                    let w=number(&ctx.value("video-params/w"),number(&params["w"],0.0));
                    let h=number(&ctx.value("video-params/h"),number(&params["h"],0.0));
                    if w<=0.0 || h<=0.0 {ctx.toast("Crop is available after a video has loaded"); self.sync(); return;}
                    let (w,h)=if w/h>*ratio {((h*ratio).floor(),h)} else {(w,(w/ratio).floor())};
                    set(&ctx,"video-crop",&format!("{}x{}",w.max(1.0) as u32,h.max(1.0) as u32));
                }
                Self::reset_state(&i.crop_reset_btn,n!=0);
            }
            "_on_rotate_left" | "_on_rotate_right" | "_on_rotate_reset" => {
                let old=number(&ctx.value("video-rotate"),0.0) as i32;
                let new=match name {"_on_rotate_left"=>(old-90).rem_euclid(360),"_on_rotate_right"=>(old+90).rem_euclid(360),_=>0};
                set(&ctx,"video-rotate",&new.to_string()); Self::reset_state(&i.rotate_reset_btn,new!=0);
            }
            "_on_flip_horiz" => self.flip(&ctx,Some(0)),
            "_on_flip_vert" => self.flip(&ctx,Some(1)),
            "_on_flip_reset" => self.flip(&ctx,None),
            _ => {
                for (key,spin,reset,default) in self.controls() {
                    let suffix=if key=="video-zoom" {"zoom".to_owned()} else {key.replace('-',"_")};
                    if name==format!("_on_{suffix}_reset") {
                        set(&ctx,key,&default.to_string()); i.syncing.set(true); spin.set_value(default); i.syncing.set(false); Self::reset_state(&reset,false); return;
                    }
                    if name==format!("_on_{suffix}_changed") {
                        let value=(spin.value()*10000.0).round()/10000.0; set(&ctx,key,&value.to_string()); Self::reset_state(&reset,(value-default).abs()>0.001); return;
                    }
                }
            }
        }
    }
}
