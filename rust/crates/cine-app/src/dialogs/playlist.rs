use super::*;
use adw::{prelude::*,subclass::prelude::*};
use gtk::gdk;
use cine_core::PlaylistEntry;

#[derive(Clone)]
struct Item { entry: PlaylistEntry, index:u32, id:Option<i64>, playing:bool }
mod imp {
    use super::*;
    #[derive(Default,gtk::CompositeTemplate)]
    #[template(resource="/io/github/diegopvlk/Cine/playlist.ui")]
    pub struct Playlist {
        pub ctx:Context,
        pub store:RefCell<Option<gio::ListStore>>,
        pub filter:RefCell<Option<gtk::CustomFilter>>,
        pub filtered:RefCell<Option<gtk::FilterListModel>>,
        pub snapshot:RefCell<serde_json::Value>,
        pub timer:RefCell<Option<glib::SourceId>>,
        #[template_child] pub title_widget:TemplateChild<adw::WindowTitle>,
        #[template_child] pub toast_overlay:TemplateChild<adw::ToastOverlay>,
        #[template_child] pub spinner:TemplateChild<adw::Spinner>,
        #[template_child] pub playlist_clamp:TemplateChild<adw::ClampScrollable>,
        #[template_child] pub playlist_list_view:TemplateChild<gtk::ListView>,
        #[template_child] pub factory:TemplateChild<gtk::SignalListItemFactory>,
        #[template_child] pub drop_indicator_revealer:TemplateChild<gtk::Revealer>,
        #[template_child] pub search_btn:TemplateChild<gtk::ToggleButton>,
        #[template_child] pub search_bar:TemplateChild<gtk::SearchBar>,
        #[template_child] pub search_entry:TemplateChild<gtk::SearchEntry>,
        #[template_child] pub no_results_label:TemplateChild<gtk::Label>,
        #[template_child] pub save_playlist_btn:TemplateChild<gtk::Button>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Playlist {
        const NAME:&'static str="Playlist";
        type Type=super::Playlist;
        type ParentType=adw::Dialog;
        fn class_init(klass:&mut Self::Class) {
            klass.bind_template();
            template_scope!(klass,super::Playlist,["_on_list_item_activate","_on_factory_setup","_on_factory_bind","_on_factory_unbind","_on_save_playlist"]);
        }
        fn instance_init(obj:&glib::subclass::InitializingObject<Self>) {obj.init_template();}
    }
    impl ObjectImpl for Playlist {
        fn dispose(&self) {if let Some(timer)=self.timer.borrow_mut().take() {timer.remove();} self.dispose_template();}
    }
    impl WidgetImpl for Playlist {}
    impl AdwDialogImpl for Playlist {}
}
glib::wrapper! {
    pub struct Playlist(ObjectSubclass<imp::Playlist>) @extends gtk::Widget,adw::Dialog,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::ShortcutManager;
}
pub(super) fn present(ctx:Rc<UiContext>) {
    let dialog:Playlist=glib::Object::new(); dialog.attach(&ctx); dialog.present(Some(&ctx.window));
}
fn item(list_item:&gtk::ListItem)->Option<Item> {
    let obj=list_item.item()?.downcast::<glib::BoxedAnyObject>().ok()?;
    let result=obj.borrow::<Item>().clone(); Some(result)
}
fn resolve(ctx:&UiContext,item:&Item)->Option<u32> {
    let snapshot=ctx.value("playlist"); let list=snapshot.as_array()?;
    if let Some(id)=item.id {list.iter().position(|v|v["id"].as_i64()==Some(id)).map(|i|i as u32)}
    else {list.get(item.index as usize).filter(|v|v["filename"].as_str()==Some(&item.entry.filename)).map(|_|item.index)}
}
impl Playlist {
    fn attach(&self,ctx:&Rc<UiContext>) {
        let i=self.imp(); *i.ctx.borrow_mut()=Rc::downgrade(ctx);
        self.set_content_height(ctx.window.height().max(400));
        let store=gio::ListStore::new::<glib::BoxedAnyObject>();
        let weak=self.downgrade();
        let filter=gtk::CustomFilter::new(move |obj| {
            let Some(dialog)=weak.upgrade() else {return false;};
            let Some(obj)=obj.downcast_ref::<glib::BoxedAnyObject>() else {return false;};
            let row=obj.borrow::<Item>();
            normalized(row.entry.display_title()).contains(&normalized(dialog.imp().search_entry.text().trim()))
        });
        let filtered=gtk::FilterListModel::new(Some(store.clone()),Some(filter.clone()));
        let selection=gtk::NoSelection::new(Some(filtered.clone()));
        *i.store.borrow_mut()=Some(store); *i.filter.borrow_mut()=Some(filter); *i.filtered.borrow_mut()=Some(filtered.clone());
        i.playlist_list_view.set_model(Some(&selection)); i.playlist_list_view.remove_css_class("view");
        i.search_entry.set_placeholder_text(Some("Search…")); i.search_bar.connect_entry(&i.search_entry.get());
        let weak=self.downgrade();
        i.search_entry.connect_search_changed(move |_| {if let Some(obj)=weak.upgrade() {
            if let Some(filter)=obj.imp().filter.borrow().as_ref() {filter.changed(gtk::FilterChange::Different);}
            obj.count();
        }});
        let weak=self.downgrade();
        filtered.connect_items_changed(move |_,_,_,_| {if let Some(obj)=weak.upgrade() {obj.count();}});
        let weak=self.downgrade();
        i.search_btn.connect_toggled(move |btn| {if let Some(obj)=weak.upgrade() {obj.imp().search_bar.set_search_mode(btn.is_active());}});
        let weak=self.downgrade();
        i.search_bar.connect_search_mode_enabled_notify(move |bar| {if let Some(obj)=weak.upgrade() {obj.imp().search_btn.set_active(bar.is_search_mode());}});
        let shortcuts=gtk::ShortcutController::new();
        for (trigger,action) in [("<Control>f","search"),("<Control><Shift>o","win.add-playlist-files"),("<Control><Shift>i","win.add-playlist-folder"),("<Control><Shift>u","win.add-url")] {
            let Some(trigger)=gtk::ShortcutTrigger::parse_string(trigger) else {continue;};
            let weak=self.downgrade(); let action=action.to_owned();
            shortcuts.add_shortcut(gtk::Shortcut::new(Some(trigger),Some(gtk::CallbackAction::new(move |_,_| {
                if let Some(obj)=weak.upgrade() {
                    if action=="search" {let bar=&obj.imp().search_bar; bar.set_search_mode(!bar.is_search_mode());}
                    else if let Some(ctx)=context(&obj.imp().ctx) {let _=ctx.window.activate_action(&action,None);}
                }
                glib::Propagation::Stop
            }))));
        }
        self.add_controller(shortcuts);
        self.setup_external_drop(); self.refresh();
        let weak=self.downgrade();
        *i.timer.borrow_mut()=Some(glib::timeout_add_local(std::time::Duration::from_millis(250),move || {
            if let Some(obj)=weak.upgrade() {obj.refresh(); glib::ControlFlow::Continue} else {glib::ControlFlow::Break}
        }));
        self.connect_closed(|obj| {if let Some(timer)=obj.imp().timer.borrow_mut().take() {timer.remove();}});
    }
    fn refresh(&self) {
        let i=self.imp(); let Some(ctx)=context(&i.ctx) else {return;}; let value=ctx.value("playlist");
        if *i.snapshot.borrow()==value {self.count(); return;}
        *i.snapshot.borrow_mut()=value.clone();
        let pos=number(&ctx.value("playlist-pos"),-1.0) as i64;
        let rows:Vec<glib::BoxedAnyObject>=value.as_array().into_iter().flatten().enumerate().filter_map(|(index,v)| {
            Some(glib::BoxedAnyObject::new(Item {entry:PlaylistEntry {filename:v["filename"].as_str()?.into(),title:v["title"].as_str().map(str::to_owned)},index:index as u32,id:v["id"].as_i64(),playing:v["playing"].as_bool().unwrap_or(index as i64==pos)}))
        }).collect();
        if let Some(store)=i.store.borrow().as_ref() {store.splice(0,store.n_items(),&rows);}
        self.count();
    }
    fn count(&self) {
        let i=self.imp(); let n=i.filtered.borrow().as_ref().map_or(0,|m|m.n_items());
        i.title_widget.set_subtitle(&format!("{n} {}",if n==1 {"item"} else {"items"})); i.no_results_label.set_visible(n==0);
        i.save_playlist_btn.set_sensitive(i.store.borrow().as_ref().is_some_and(|m|m.n_items()>0));
    }
    fn dispatch(&self,name:&str,values:&[glib::Value]) {
        match name {
            "_on_factory_setup"=>if let Some(item)=values.get(1).and_then(|v|v.get::<gtk::ListItem>().ok()) {self.setup_row(&item);},
            "_on_factory_bind"=>if let Some(item)=values.get(1).and_then(|v|v.get::<gtk::ListItem>().ok()) {self.bind_row(&item);},
            "_on_factory_unbind"=>if let Some(item)=values.get(1).and_then(|v|v.get::<gtk::ListItem>().ok()) {
                if let Some(child)=item.child() {child.remove_css_class("playing-item-playlist"); child.set_tooltip_text(None);}
            },
            "_on_list_item_activate"=> {
                let Some(ctx)=context(&self.imp().ctx) else {return;};
                let Some(pos)=values.get(1).and_then(|v|v.get::<u32>().ok()) else {return;};
                let row=self.imp().filtered.borrow().as_ref().and_then(|m|m.item(pos)).and_then(|v|v.downcast::<glib::BoxedAnyObject>().ok());
                if let Some(row)=row {if let Some(index)=resolve(&ctx,&row.borrow::<Item>()) {set(&ctx,"playlist-pos",&index.to_string()); set(&ctx,"pause","no"); self.close();}}
            }
            "_on_save_playlist"=>self.export(),
            _=>{}
        }
    }
    fn setup_row(&self,list_item:&gtk::ListItem) {
        let row=gtk::Box::new(gtk::Orientation::Horizontal,0); row.set_height_request(46);
        let icon=gtk::Image::from_icon_name("cine-applications-multimedia-symbolic"); icon.set_margin_start(14);
        let title=gtk::Label::new(None); title.set_halign(gtk::Align::Start); title.set_valign(gtk::Align::Center); title.set_xalign(0.0);
        title.set_hexpand(true); title.set_margin_top(5); title.set_margin_bottom(5); title.set_margin_start(12); title.set_margin_end(12); title.set_ellipsize(gtk::pango::EllipsizeMode::End); title.add_css_class("title");
        let playing=gtk::Image::from_icon_name("cine-playback-start-symbolic"); playing.set_margin_end(14);
        row.append(&icon);row.append(&title);row.append(&playing);list_item.set_child(Some(&row));
        let gesture=gtk::GestureClick::new(); gesture.set_button(3);
        let weak=self.downgrade(); let weak_item=list_item.downgrade();
        gesture.connect_pressed(move |gesture,_,x,y| {if let (Some(obj),Some(item))=(weak.upgrade(),weak_item.upgrade()) {
            if let Some(row)=gesture.widget() {obj.row_menu(&item,&row,x,y);}
        }}); row.add_controller(gesture);
        let source=gtk::DragSource::new(); source.set_actions(gdk::DragAction::MOVE);
        let weak_item=list_item.downgrade();
        source.connect_prepare(move |_,_,_| {let row=item(&weak_item.upgrade()?)?;Some(gdk::ContentProvider::for_value(&row.index.to_value()))});
        row.add_controller(source);
        let target=gtk::DropTarget::new(u32::static_type(),gdk::DragAction::MOVE);
        let weak=self.downgrade();let weak_item=list_item.downgrade();
        target.connect_drop(move |_,value,_,_| {
            let (Some(obj),Some(list_item),Ok(source))=(weak.upgrade(),weak_item.upgrade(),value.get::<u32>()) else {return false;};
            let Some(ctx)=context(&obj.imp().ctx) else {return false;};let Some(row)=item(&list_item) else {return false;};
            let Some(dest)=resolve(&ctx,&row) else {return false;};
            if source!=dest {ctx.command(&["playlist-move",&source.to_string(),&(if source<dest {dest+1} else {dest}).to_string()]);}
            true
        });row.add_controller(target);
    }
    fn bind_row(&self,list_item:&gtk::ListItem) {
        let Some(item)=item(list_item) else {return;};let Some(row)=list_item.child() else {return;};
        let Some(icon)=row.first_child().and_then(|c|c.downcast::<gtk::Image>().ok()) else {return;};
        let Some(label)=icon.next_sibling().and_then(|c|c.downcast::<gtk::Label>().ok()) else {return;};
        label.set_label(item.entry.display_title());row.set_tooltip_text(Some(&item.entry.filename));
        icon.set_icon_name(Some(if !cine_core::is_local_path(&item.entry.filename) {"cine-globe-symbolic"} else if std::path::Path::new(&item.entry.filename).is_dir() {"cine-folder-symbolic"} else {"cine-applications-multimedia-symbolic"}));
        if let Some(playing)=label.next_sibling() {playing.set_visible(item.playing);}
        if item.playing {row.add_css_class("playing-item-playlist");} else {row.remove_css_class("playing-item-playlist");}
    }
    fn row_menu(&self,list_item:&gtk::ListItem,row:&gtk::Widget,x:f64,y:f64) {
        let Some(item)=item(list_item) else {return;};
        let popover=gtk::Popover::new();popover.set_has_arrow(false);popover.set_parent(row);popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32,y as i32,1,1)));
        let buttons=gtk::Box::new(gtk::Orientation::Vertical,0);
        for (label,action) in [("Open Item Location","location"),("Move Up","up"),("Move Down","down"),("Remove from Playlist","remove")] {
            let button=gtk::Button::with_label(label);button.add_css_class("flat");
            if action=="location" {button.set_sensitive(cine_core::is_local_path(&item.entry.filename));}
            let weak=self.downgrade();let weak_popover=popover.downgrade();let item=item.clone();
            button.connect_clicked(move |_| {
                if let Some(obj)=weak.upgrade() {if let Some(ctx)=context(&obj.imp().ctx) {
                    if action=="location" {open_location(&ctx,&item.entry.filename);} else if let Some(index)=resolve(&ctx,&item) {
                        let count=ctx.value("playlist").as_array().map_or(0,Vec::len) as u32;
                        match action {
                            "remove"=> {if index>0 && index+1==count && number(&ctx.value("playlist-pos"),-1.0)==index as f64 {set(&ctx,"playlist-pos",&(index-1).to_string());}ctx.command(&["playlist-remove",&index.to_string()]);}
                            "up" if index>0=>ctx.command(&["playlist-move",&index.to_string(),&(index-1).to_string()]),
                            "down" if index+1<count=>ctx.command(&["playlist-move",&index.to_string(),&(index+2).to_string()]),
                            _=>{}
                        }
                    }
                }}
                if let Some(popover)=weak_popover.upgrade() {popover.popdown();}
            });buttons.append(&button);
        }
        popover.set_child(Some(&buttons));popover.connect_closed(|p|p.unparent());
        let weak=popover.downgrade();row.connect_unrealize(move |_| {if let Some(p)=weak.upgrade() {p.unparent();}});popover.popup();
    }
    fn setup_external_drop(&self) {
        let target=gtk::DropTarget::new(gdk::FileList::static_type(),gdk::DragAction::COPY);target.set_types(&[gdk::FileList::static_type(),String::static_type()]);
        let weak=self.downgrade();target.connect_enter(move |_,_,_| {if let Some(obj)=weak.upgrade() {obj.imp().drop_indicator_revealer.set_reveal_child(true);}gdk::DragAction::COPY});
        let weak=self.downgrade();target.connect_leave(move |_| {if let Some(obj)=weak.upgrade() {obj.imp().drop_indicator_revealer.set_reveal_child(false);}});
        let weak=self.downgrade();target.connect_drop(move |_,value,_,_| {
            let Some(obj)=weak.upgrade() else {return false;};obj.imp().drop_indicator_revealer.set_reveal_child(false);
            let Some(ctx)=context(&obj.imp().ctx) else {return false;};
            let paths=if let Ok(files)=value.get::<gdk::FileList>() {files.files().iter().map(|f|f.path().map(|p|p.to_string_lossy().into_owned()).unwrap_or_else(||f.uri().into())).collect::<Vec<String>>()} else if let Ok(text)=value.get::<String>() {text.lines().map(str::trim).filter(|s|!s.is_empty() && !s.starts_with('#')).map(str::to_owned).collect()} else {return false;};
            if paths.is_empty() {return false;}ctx.open(&paths,true);true
        });self.add_controller(target);
    }
    fn export(&self) {
        let Some(ctx)=context(&self.imp().ctx) else {return;};
        let dialog=gtk::FileDialog::new();dialog.set_title("Save Playlist");dialog.set_initial_name(Some("Playlist.m3u8"));
        let filter=gtk::FileFilter::new();filter.set_name(Some("M3U8 Playlist"));filter.add_suffix("m3u8");
        let filters=gio::ListStore::new::<gtk::FileFilter>();filters.append(&filter);dialog.set_filters(Some(&filters));dialog.set_default_filter(Some(&filter));
        let weak=Rc::downgrade(&ctx);
        dialog.save(Some(&ctx.window),None::<&gio::Cancellable>,move |result| {
            let Some(ctx)=weak.upgrade() else {return;};
            match result {
                Ok(file)=> {
                    let entries:Vec<PlaylistEntry>=ctx.value("playlist").as_array().into_iter().flatten().filter_map(|v|serde_json::from_value(v.clone()).ok()).collect();
                    let contents=cine_core::export_m3u(&entries);
                    if let Err(error)=file.replace_contents(contents.as_bytes(),None,false,gio::FileCreateFlags::REPLACE_DESTINATION,None::<&gio::Cancellable>) {native_error(&ctx,error);} else {ctx.toast("Playlist saved");}
                }
                Err(error)=>native_error(&ctx,error)
            }
        });
    }
}
fn normalized(text:&str)->String {
    // GLib supplies Unicode normalization without adding a new crate dependency.
    glib::normalize(text,glib::NormalizeMode::All).chars().filter(|c|!matches!(*c as u32,0x0300..=0x036f|0x1ab0..=0x1aff|0x1dc0..=0x1dff)).flat_map(char::to_lowercase).collect()
}
