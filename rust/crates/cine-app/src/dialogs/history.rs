use super::*;
use adw::{prelude::*,subclass::prelude::*};

// mpv owns the append stream. Rewriting from a UI snapshot could lose entries
// written by this or another process, so this dialog never rewrites history.
const READ_ONLY:&str="History deletion is unavailable while playback may be writing history.";
mod imp {
    use super::*;
    #[derive(Default,gtk::CompositeTemplate)]
    #[template(resource="/io/github/diegopvlk/Cine/history.ui")]
    pub struct HistoryDialog {
        pub ctx:Context,
        pub groups:RefCell<Vec<adw::PreferencesGroup>>,
        pub entries:RefCell<Vec<cine_core::HistoryEntry>>,
        #[template_child] pub toast_overlay:TemplateChild<adw::ToastOverlay>,
        #[template_child] pub clear_btn:TemplateChild<gtk::Button>,
        #[template_child] pub hist_box:TemplateChild<gtk::Box>,
        #[template_child] pub spinner:TemplateChild<adw::Spinner>,
        #[template_child] pub history_prefs_page:TemplateChild<adw::PreferencesPage>,
        #[template_child] pub placeholder_img:TemplateChild<gtk::Image>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for HistoryDialog {
        const NAME:&'static str="HistoryDialog";
        type Type=super::HistoryDialog;
        type ParentType=adw::Dialog;
        fn class_init(klass:&mut Self::Class) {klass.bind_template();template_scope!(klass,super::HistoryDialog,["_on_clear_history"]);}
        fn instance_init(obj:&glib::subclass::InitializingObject<Self>) {obj.init_template();}
    }
    impl ObjectImpl for HistoryDialog {fn dispose(&self) {self.dispose_template();}}
    impl WidgetImpl for HistoryDialog {}
    impl AdwDialogImpl for HistoryDialog {}
}
glib::wrapper! {
    pub struct HistoryDialog(ObjectSubclass<imp::HistoryDialog>) @extends gtk::Widget,adw::Dialog,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::ShortcutManager;
}
pub(super) fn present(ctx:Rc<UiContext>) {
    let dialog:HistoryDialog=glib::Object::new(); *dialog.imp().ctx.borrow_mut()=Rc::downgrade(&ctx);
    let snapshot=ctx.value("watch-history-path");
    let path=snapshot.as_str().map(std::path::PathBuf::from).unwrap_or_else(||ctx.config_dir.join("watch_history.jsonl"));
    dialog.imp().clear_btn.set_sensitive(false);dialog.imp().clear_btn.set_tooltip_text(Some(READ_ONLY));
    dialog.imp().spinner.set_visible(true);dialog.imp().placeholder_img.set_visible(false);
    dialog.present(Some(&ctx.window));
    let (sender,receiver)=async_channel::bounded(1);
    std::thread::spawn(move || {let result=match std::fs::read_to_string(path) {
        Ok(text)=>Ok(cine_core::deduplicate_history(cine_core::parse_history(&text))),
        Err(error) if error.kind()==std::io::ErrorKind::NotFound=>Ok(Vec::new()),
        Err(error)=>Err(error.to_string())
    };let _=sender.send_blocking(result);});
    let weak=dialog.downgrade();
    glib::spawn_future_local(async move {
        let Ok(result)=receiver.recv().await else {return;};let Some(dialog)=weak.upgrade() else {return;};
        match result {
            Ok(entries)=> {*dialog.imp().entries.borrow_mut()=entries;dialog.populate(false);}
            Err(error)=> {dialog.imp().spinner.set_visible(false);dialog.imp().placeholder_img.set_visible(true);dialog.imp().toast_overlay.add_toast(adw::Toast::new(&format!("Could not read history: {error}")));}
        }
    });
}
impl HistoryDialog {
    fn dispatch(&self,_name:&str,_values:&[glib::Value]) {self.imp().toast_overlay.add_toast(adw::Toast::new(READ_ONLY));}
    fn populate(&self,all:bool) {
        let i=self.imp();
        for group in i.groups.borrow_mut().drain(..) {i.history_prefs_page.remove(&group);}
        let entries=i.entries.borrow();let total=entries.len();
        let mut groups=std::collections::BTreeMap::<String,adw::PreferencesGroup>::new();
        // Match core/Python's fixed current UTC offset for all displayed days.
        let offset=glib::DateTime::now_local().map(|d|d.utc_offset().as_microseconds()/1_000_000).unwrap_or(0);
        for entry in entries.iter().take(if all {total} else {100}) {
            let Some(date)=glib::DateTime::from_unix_utc(entry.time.floor() as i64).ok().and_then(|d|d.add_seconds(offset as f64).ok()) else {continue;};
            let day=date.format("%Y-%m-%d").map(|v|v.to_string()).unwrap_or_default();
            let group=groups.entry(day).or_insert_with(|| {let group=adw::PreferencesGroup::new();group.set_title(&date.format("%x").map(|v|v.to_string()).unwrap_or_default());group});
            let row=adw::ActionRow::new();row.set_title(&glib::markup_escape_text(&entry.display_title()));row.set_title_lines(1);row.set_tooltip_text(Some(&entry.path));row.set_activatable(true);row.add_css_class("row-history");
            let remove=gtk::Button::from_icon_name("edit-delete-symbolic");remove.add_css_class("flat");remove.add_css_class("circular");remove.set_valign(gtk::Align::Center);remove.set_sensitive(false);remove.set_tooltip_text(Some(READ_ONLY));row.add_suffix(&remove);
            let path=entry.path.clone();let weak=self.downgrade();
            row.connect_activated(move |_| {if let Some(obj)=weak.upgrade() {if let Some(ctx)=context(&obj.imp().ctx) {ctx.open(&[path.clone()],false);set(&ctx,"pause","no");obj.close();}}});
            if cine_core::is_local_path(&entry.path) {
                let gesture=gtk::GestureClick::new();gesture.set_button(3);let path=entry.path.clone();let weak=self.downgrade();
                gesture.connect_pressed(move |gesture,_,x,y| {
                    let Some(obj)=weak.upgrade() else {return;};let Some(row)=gesture.widget() else {return;};
                    let popover=gtk::Popover::new();popover.set_parent(&row);popover.set_has_arrow(false);popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32,y as i32,1,1)));
                    let button=gtk::Button::with_label("Open Item Location");button.add_css_class("flat");let path=path.clone();let weak=obj.downgrade();let weak_popover=popover.downgrade();
                    button.connect_clicked(move |_| {if let Some(obj)=weak.upgrade() {if let Some(ctx)=context(&obj.imp().ctx) {open_location(&ctx,&path);}}if let Some(p)=weak_popover.upgrade() {p.popdown();}});
                    popover.set_child(Some(&button));popover.connect_closed(|p|p.unparent());let weak=popover.downgrade();row.connect_unrealize(move |_|{if let Some(p)=weak.upgrade() {p.unparent();}});popover.popup();
                });row.add_controller(gesture);
            }
            group.add(&row);
        }
        for (_,group) in groups.into_iter().rev() {i.history_prefs_page.add(&group);i.groups.borrow_mut().push(group);}
        if !all && total>100 {
            let group=adw::PreferencesGroup::new();let load=gtk::Button::with_label(&format!("Load All (+{})",total-100));load.add_css_class("pill");load.set_halign(gtk::Align::Center);
            let weak=self.downgrade();load.connect_clicked(move |_|{if let Some(obj)=weak.upgrade() {obj.populate(true);}});group.add(&load);i.history_prefs_page.add(&group);i.groups.borrow_mut().push(group);
        }
        i.spinner.set_visible(false);i.placeholder_img.set_visible(total==0);i.history_prefs_page.set_visible(total>0);
    }
}
