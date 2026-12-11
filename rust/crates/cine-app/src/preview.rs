use gtk::{glib, prelude::*};
use std::{cell::{Cell, RefCell}, rc::Rc};

/// A second, paused libmpv core. Seeks are serialized and only the most recent
/// pending hover position is retained. No GTK operation runs in an mpv callback.
pub struct Preview {
    pub popover: gtk::Popover,
    video: crate::video::Video,
    player: cine_mpv::Player,
    pending: Rc<Cell<Option<f64>>>,
    seeking: Rc<Cell<bool>>,
    ready: Rc<Cell<bool>>,
    pub path: String,
}

impl Preview {
    pub fn new(parent: &gtk::Scale, path: String, hwdec: bool) -> Result<Self, String> {
        let options = [
            ("vo","libmpv"),("config","no"),("load-scripts","no"),
            ("video-timing-offset","0"),
            ("audio","no"),("sub","no"),("pause","yes"),("osc","no"),
            ("terminal","no"),("ytdl","no"),("vd-lavc-threads","2"),
            ("vd-lavc-fast","yes"),("vd-lavc-skiploopfilter","all"),
            ("demuxer-readahead-secs","0"),("demuxer-max-bytes","128KiB"),
            ("hr-seek","no"),("hwdec",if hwdec{"auto"}else{"no"}),
        ].into_iter().map(|(key,value)|(key.into(),value.into())).collect();
        crate::ensure_c_numeric_locale();
        let (player,events)=cine_mpv::Player::new(options)?;
        let pending=Rc::new(Cell::new(None));
        let seeking=Rc::new(Cell::new(false));
        let ready=Rc::new(Cell::new(false));
        let initial_player=player.clone();
        let initial_path=path.clone();
        let video=crate::video::Video::new(player.clone(),move||{
            initial_player.command(&["loadfile",&initial_path,"replace"]);
        },|error|crate::log(&format!("Thumbnail: {error}")));
        video.area.set_size_request(240,135);
        let popover=gtk::Popover::builder().has_arrow(false).can_focus(false).autohide(false).build();
        popover.set_child(Some(&video.area));
        popover.set_parent(parent);
        let queued=pending.clone();let busy=seeking.clone();let alive=ready.clone();let worker=player.clone();
        glib::spawn_future_local(async move{
            while let Ok(event)=events.recv().await{
                match event{
                    cine_mpv::Event::FileLoaded=>{alive.set(true);busy.set(false);flush(&worker,&queued,&busy,&alive);}
                    cine_mpv::Event::Property{name,value} if name=="seeking"=>{
                        if value.as_bool()==Some(false){busy.set(false);flush(&worker,&queued,&busy,&alive);}
                    }
                    cine_mpv::Event::Error(error)=>{crate::log(&format!("Thumbnail: {error}"));busy.set(false);}
                    _=>{}
                }
            }
        });
        Ok(Self{popover,video,player,pending,seeking,ready,path})
    }
    pub fn seek(&self,time:f64,x:i32){
        self.pending.set(Some(time));
        self.popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x,0,1,1)));
        self.popover.popup();
        flush(&self.player,&self.pending,&self.seeking,&self.ready);
    }
    pub fn hide(&self){self.popover.popdown();}
}
fn flush(player:&cine_mpv::Player,pending:&Cell<Option<f64>>,seeking:&Cell<bool>,ready:&Cell<bool>){
    if !ready.get()||seeking.get(){return;}
    if let Some(time)=pending.take(){seeking.set(true);player.command(&["seek",&time.to_string(),"absolute+keyframes"]);}
}
impl Drop for Preview{
    fn drop(&mut self){
        self.popover.popdown();
        self.video.release();
        self.player.shutdown();
        self.popover.unparent();
    }
}

pub type PreviewSlot = RefCell<Option<Preview>>;
