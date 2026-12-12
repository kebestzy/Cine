use async_channel::Receiver;
use cine_mpv::{Event, Player};
use gio::prelude::*;
use serde_json::{json, Value};
use std::{cell::RefCell, collections::{HashMap, VecDeque}, ffi::c_void, fs::OpenOptions, io::Write, mem::{size_of, zeroed}, path::PathBuf, ptr::{null, null_mut}, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::{LibraryLoader::GetModuleHandleW, Power::*}, UI::{Controls::*, Controls::Dialogs::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*}};
use crate::{dialogs::{self, Action, Kind, Snapshot}, i18n::tr, paint::{Painter, Surface}, profile::Profile};
const TIMER:usize=1;
const OPEN:usize=101; const PLAY:usize=102; const SEEK:usize=103; const VOLUME:usize=104; const FULL:usize=105; const TIMES:usize=106; const STATUS:usize=107;
const PREV:usize=110;const NEXT:usize=111;const SUB:usize=112;const AUDIO:usize=113;const VIDEO:usize=114;const CHAPTER:usize=115;const SHUFFLE:usize=116;const AB:usize=117;const LOOP:usize=118;const PLAYLIST:usize=119;const OPTIONS:usize=120;const MENU:usize=121;const TITLE:usize=122;const MIN:usize=123;const MAX:usize=124;const CLOSE:usize=125;const HISTORY:usize=126;const FOLDER:usize=127;const URL:usize=128;const BRAND:usize=129;
const STARTOPEN:usize=130;
const VOLUME_SLIDER:usize=131;const MUTE:usize=132;const VOLUME_TEXT:usize=133;const BRAND_TITLE:usize=134;const FEEDBACK_TEXT:usize=135;const FEEDBACK_ICON:usize=136;const HOVER_TEXT:usize=137;
fn rtl_language()->bool{crate::i18n::is_rtl()}
fn shortcut_key(key:usize)->bool{unsafe{GetKeyState(VK_CONTROL as i32)<0||key as u16==VK_F11||key as u16==VK_ESCAPE}}
unsafe fn control_class(h:HWND)->String{let mut name=[0u16;64];let count=unsafe{GetClassNameW(h,name.as_mut_ptr(),64)};String::from_utf16_lossy(&name[..count.max(0)as usize])}
const SEEK_RANGE:usize=10_000;const TBM_GETPOS:u32=WM_USER;
// Static-control SDK aliases are omitted by windows-sys without SystemServices.
const SS_CENTER:u32=1;
const M_OPEN:usize=1001;const M_FOLDER:usize=1002;const M_URL:usize=1003;const M_ADD:usize=1004;const M_ADDFOLDER:usize=1005;const M_ADDURL:usize=1006;const M_SUB:usize=1007;const M_AUDIO:usize=1008;const M_HISTORY:usize=1009;const M_NEW:usize=1010;const M_PREF:usize=1011;const M_KEYS:usize=1012;const M_ABOUT:usize=1013;const M_CLEAR:usize=1014;const M_SAVE:usize=1015;const M_SAVECLOSE:usize=1016;const M_MUTE:usize=1017;
// Modal Windows APIs pump this thread. Never enter one while borrowing App.
enum PendingModal {
    Dialog(Kind),
    Files(usize),
    Popup { items: Vec<(usize, String)>, at: HWND },
}
struct PendingHistory {
    generation: u64,
    path: String,
    title: String,
    due: Instant,
}
struct ComApartment;
impl ComApartment {
    unsafe fn initialize() -> Result<Self, String> {
        // COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE; folder dialogs require STA.
        let result = unsafe { CoInitializeEx(null(), 0x2 | 0x4) };
        if result < 0 { Err(format!("Cannot initialize Windows COM apartment: {result:#x}")) }
        else { Ok(Self) }
    }
}
impl Drop for ComApartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
unsafe extern "C"{fn setlocale(category:i32,locale:*const i8)->*mut i8;}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
unsafe fn move_control(hwnd:HWND,x:i32,y:i32,width:i32,height:i32){
    // Synchronous repaint would reenter WM_DRAWITEM/NM_CUSTOMDRAW while App is
    // borrowed. Leave painting queued until the current mutation has returned.
    if hwnd.is_null(){return;}
    let mut current:RECT=unsafe{zeroed()};
    unsafe{GetWindowRect(hwnd,&mut current);MapWindowPoints(null_mut(),GetParent(hwnd),(&mut current as *mut RECT).cast(),2);}
    if current.left==x&&current.top==y&&current.right-current.left==width&&current.bottom-current.top==height{return;}
    unsafe{MoveWindow(hwnd,x,y,width,height,0);InvalidateRect(hwnd,null(),0);}
}
unsafe fn update_text(hwnd:HWND,text:&str){
    if hwnd.is_null(){return;}
    let length=unsafe{GetWindowTextLengthW(hwnd)}.max(0)as usize;let mut current=vec![0u16;length+1];let copied=unsafe{GetWindowTextW(hwnd,current.as_mut_ptr(),current.len()as i32)}.max(0)as usize;
    if !current[..copied].iter().copied().eq(text.encode_utf16()){unsafe{SetWindowTextW(hwnd,wide(text).as_ptr());}}
}
struct Args{media:Vec<String>,log:PathBuf,smoke:bool,exit_after:Option<u64>,profile:Option<PathBuf>,isolated:bool,new_window:bool}
fn args()->Result<Args,String>{let mut a=Args{media:Vec::new(),log:std::env::temp_dir().join("cine-native-experiment.log"),smoke:false,exit_after:None,profile:None,isolated:true,new_window:false};let mut it=std::env::args().skip(1);while let Some(s)=it.next(){match s.as_str(){"--smoke-test"=>a.smoke=true,"--log"=>a.log=PathBuf::from(it.next().ok_or("--log requires a path")?),"--profile"=>a.profile=Some(PathBuf::from(it.next().ok_or("--profile requires a path")?)),"--use-cine-profile"=>a.isolated=false,"--new-window"|"-n"=>a.new_window=true,"--exit-after"=>a.exit_after=Some(it.next().ok_or("--exit-after requires seconds")?.parse().map_err(|_|"invalid --exit-after")?),_ if s.starts_with("--")=>return Err(format!("Unknown option: {s}")),_=>a.media.push(s)}}Ok(a)}
fn log(path:&PathBuf,s:&str){if let Some(p)=path.parent(){let _=std::fs::create_dir_all(p);}if let Ok(mut f)=OpenOptions::new().create(true).append(true).open(path){let _=writeln!(f,"{s}");}}
struct App{owner:*const RefCell<App>,hwnd:HWND,host:HWND,overlay:HWND,header:HWND,volume_popup:HWND,feedback:HWND,hover_window:HWND,tooltip:HWND,tooltip_texts:Vec<Vec<u16>>,app_icons:Vec<HICON>,rtl:bool,hover_text:String,hovered_control:HWND,controls:Vec<(usize,HWND)>,font:HFONT,brush:HBRUSH,painter:Option<Painter>,scrim:Option<crate::scrim::Scrim>,profile:Option<Profile>,player:Option<Player>,events:Option<Receiver<Event>>,args:Args,properties:HashMap<String,Value>,started:Instant,closing:bool,worker_closed:bool,exit_code:i32,loaded:bool,loading:bool,paused:bool,position:f64,duration:f64,volume:f64,dragging:bool,resume_after_seek:bool,fullscreen:bool,placement:WINDOWPLACEMENT,previous_style:u32,last_pointer:POINT,last_motion:Instant,overlay_visible:bool,last_report:Instant,desired_pause:Option<bool>,menu_open:bool,history_due:Option<PendingHistory>,history_generation:u64,expected_playlist_id:Option<i64>,history_snapshot:bool,history_loaded:bool,history_recorded:bool,history_path:String,history_title:String,history_title_fresh:bool,history_writes:Vec<Receiver<Result<(),String>>>,space_down:Option<Instant>,space_speed:Option<f64>,click_due:Option<Instant>,toast:Option<(String,Instant)>,last_inhibit:Instant,preview:Option<crate::preview::Preview>,pending_modal:VecDeque<PendingModal>,modal_active:bool,focus_click:bool,suppress_click_up:bool,left_click_setting:i32,video_size:Option<(i32,i32)>}
impl Drop for App{fn drop(&mut self){unsafe{SetThreadExecutionState(ES_CONTINUOUS);if !self.font.is_null(){DeleteObject(self.font);}if !self.brush.is_null(){DeleteObject(self.brush);}for icon in self.app_icons.drain(..){DestroyIcon(icon);}}}}
impl App{
fn new(args:Args)->Self{Self{owner:null(),hwnd:null_mut(),host:null_mut(),overlay:null_mut(),header:null_mut(),volume_popup:null_mut(),feedback:null_mut(),hover_window:null_mut(),tooltip:null_mut(),tooltip_texts:Vec::new(),app_icons:Vec::new(),rtl:rtl_language(),hover_text:String::new(),hovered_control:null_mut(),controls:Vec::new(),font:null_mut(),brush:null_mut(),painter:None,scrim:None,profile:None,player:None,events:None,args,properties:HashMap::new(),started:Instant::now(),closing:false,worker_closed:false,exit_code:0,loaded:false,loading:false,paused:false,position:0.,duration:0.,volume:100.,dragging:false,resume_after_seek:false,fullscreen:false,placement:unsafe{zeroed()},previous_style:0,last_pointer:POINT{x:i32::MIN,y:i32::MIN},last_motion:Instant::now(),overlay_visible:true,last_report:Instant::now(),desired_pause:None,menu_open:false,history_due:None,history_generation:0,expected_playlist_id:None,history_snapshot:false,history_loaded:false,history_recorded:false,history_path:String::new(),history_title:String::new(),history_title_fresh:false,history_writes:Vec::new(),space_down:None,space_speed:None,click_due:None,toast:None,last_inhibit:Instant::now(),preview:None,pending_modal:VecDeque::new(),modal_active:false,focus_click:false,suppress_click_up:false,left_click_setting:2,video_size:None}}
fn value(&self,key:&str)->Value{self.properties.get(key).cloned().unwrap_or_default()}
fn boolean(&self,key:&str)->bool{self.profile.as_ref().is_some_and(|p|p.settings.boolean(key))}
fn history_file(&self)->Option<PathBuf>{
    self.value("watch-history-path").as_str().filter(|path|!path.is_empty()).map(PathBuf::from).or_else(||self.profile.as_ref().map(Profile::history_path))
}
fn item(&self,id:usize)->HWND{self.controls.iter().find(|(n,_)|*n==id).map(|(_,h)|*h).unwrap_or(null_mut())}
unsafe fn control(&mut self,parent:HWND,class:&str,title:&str,id:usize,style:u32)->Result<HWND,String>{let focusable=class!="STATIC"&&![BRAND,FEEDBACK_ICON].contains(&id);let h=unsafe{CreateWindowExW(if self.rtl{WS_EX_RTLREADING}else{0},wide(class).as_ptr(),wide(&tr(title)).as_ptr(),WS_CHILD|WS_VISIBLE|if focusable{WS_TABSTOP}else{0}|style,0,0,10,10,parent,id as HMENU,GetModuleHandleW(null()),null())};if h.is_null(){return Err(format!("Cannot create control {id}"));}unsafe{SendMessageW(h,WM_SETFONT,self.font as usize,1);SetWindowSubclass(h,Some(control_proc),1,self.owner as usize);}self.controls.push((id,h));Ok(h)}
unsafe fn add_tooltip(&mut self,control:HWND,text:&str){
    if self.tooltip.is_null(){return;}
    self.tooltip_texts.push(wide(&tr(text)));
    let mut tool:TTTOOLINFOW=unsafe{zeroed()};tool.cbSize=size_of::<TTTOOLINFOW>()as u32;tool.uFlags=TTF_IDISHWND|TTF_SUBCLASS|if self.rtl{TTF_RTLREADING}else{0};tool.hwnd=unsafe{GetParent(control)};tool.uId=control as usize;tool.lpszText=self.tooltip_texts.last_mut().unwrap().as_mut_ptr();
    unsafe{SendMessageW(self.tooltip,TTM_ADDTOOLW,0,(&tool as *const TTTOOLINFOW)as isize);}
}
unsafe fn popup_window(&self,interactive:bool)->Result<HWND,String>{
    let h=unsafe{CreateWindowExW(WS_EX_TOOLWINDOW|if interactive{0}else{WS_EX_NOACTIVATE},wide("CineNativeControls").as_ptr(),null(),WS_POPUP|WS_CLIPCHILDREN,0,0,1,1,self.hwnd,null_mut(),GetModuleHandleW(null()),self.owner.cast())};
    if h.is_null(){Err("Cannot create Cine popup".into())}else{unsafe{SetPropW(h,wide("CineSurface").as_ptr(),4usize as HANDLE);}Ok(h)}
}
unsafe fn initialize(&mut self)->Result<(),String>{
let root=std::env::current_exe().map_err(|e|e.to_string())?.parent().unwrap().to_path_buf();std::env::set_var("GSETTINGS_SCHEMA_DIR",root.join("share/glib-2.0/schemas"));crate::i18n::initialize(&root.join("share/locale"));self.rtl=rtl_language();
// DLLs and yt-dlp are resolved from this portable directory, then Windows.
let old=std::env::var_os("PATH").unwrap_or_default();let mut paths=vec![root.clone()];paths.extend(std::env::split_paths(&old));if let Ok(path)=std::env::join_paths(paths){std::env::set_var("PATH",path);}
std::env::set_var("FONTCONFIG_FILE",root.join("etc/fonts/fonts.conf"));std::env::set_var("FONTCONFIG_PATH",root.join("etc/fonts"));
self.profile=Some(Profile::open(self.args.profile.clone(),self.args.isolated)?);
if !self.args.isolated { unsafe { crate::instance::register(self.hwnd,crate::instance::token(&self.profile.as_ref().unwrap().directory)); } }
self.painter=Some(unsafe{Painter::new(&root.join("share/cine/icons"))}?);
self.brush=unsafe{CreateSolidBrush(0x00060505)};self.font=unsafe{CreateFontW(-16,0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,OUT_DEFAULT_PRECIS as u32,CLIP_DEFAULT_PRECIS as u32,CLEARTYPE_QUALITY as u32,DEFAULT_PITCH as u32,wide("Segoe UI").as_ptr())};
for (kind,size) in [(ICON_BIG,32),(ICON_SMALL,16)]{let icon=unsafe{LoadImageW(null_mut(),wide(&root.join("cine.ico").to_string_lossy()).as_ptr(),IMAGE_ICON,size,size,LR_LOADFROMFILE)}as HICON;if !icon.is_null(){unsafe{SendMessageW(self.hwnd,WM_SETICON,kind as usize,icon as isize);}self.app_icons.push(icon);}}
unsafe{SetPropW(self.hwnd,wide("CineSurface").as_ptr(),3usize as HANDLE);}
self.host=unsafe{CreateWindowExW(0,wide("STATIC").as_ptr(),null(),WS_CHILD|WS_VISIBLE|WS_CLIPCHILDREN|WS_CLIPSIBLINGS,0,0,800,600,self.hwnd,null_mut(),GetModuleHandleW(null()),null())};if self.host.is_null(){return Err("Cannot create video host".into());}
unsafe{SetWindowSubclass(self.host,Some(control_proc),1,self.owner as usize);}
self.scrim=Some(unsafe{crate::scrim::Scrim::new(self.hwnd)}?);
for top in [true,false]{let h=unsafe{CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE|WS_EX_LAYERED,wide("CineNativeControls").as_ptr(),null(),WS_POPUP|WS_CLIPCHILDREN,0,0,800,100,self.hwnd,null_mut(),GetModuleHandleW(null()),self.owner.cast())};if h.is_null(){return Err("Cannot create Cine overlay".into());}unsafe{SetLayeredWindowAttributes(h,0x00060505,255,LWA_COLORKEY);}if top{self.header=h;}else{self.overlay=h;}}
unsafe{
for(id,label)in[(OPEN,"Open"),(MENU,"Main Menu"),(MIN,"Minimize"),(MAX,"Maximize"),(CLOSE,"Close")]{self.control(self.header,"BUTTON",label,id,BS_OWNERDRAW as u32)?;}
self.control(self.header,"STATIC","Cine",TITLE,SS_CENTER as u32)?;
for(id,label)in[(PREV,"Previous"),(PLAY,"Play/Pause"),(NEXT,"Next"),(VOLUME,"Volume"),(SUB,"Subtitles"),(AUDIO,"Audio"),(VIDEO,"Video"),(CHAPTER,"Chapters"),(SHUFFLE,"Shuffle"),(AB,"A–B Loop"),(LOOP,"Repeat"),(PLAYLIST,"Playlist"),(OPTIONS,"Options"),(FULL,"Fullscreen")]{self.control(self.overlay,"BUTTON",label,id,BS_OWNERDRAW as u32)?;}
self.control(self.overlay,"msctls_trackbar32","Seek",SEEK,TBS_HORZ|TBS_NOTICKS)?;self.control(self.overlay,"BUTTON","0:00 / 0:00",TIMES,BS_OWNERDRAW as u32)?;
for(id,label)in[(HISTORY,"Watch History"),(STARTOPEN,"Open…"),(FOLDER,"Open Folder"),(URL,"Open URL"),(BRAND,"Cine")]{self.control(self.hwnd,"BUTTON",label,id,BS_OWNERDRAW as u32)?;}
self.control(self.hwnd,"STATIC","Drag and drop files here",STATUS,SS_CENTER as u32)?;
self.control(self.hwnd,"STATIC","Cine",BRAND_TITLE,SS_CENTER)?;
self.volume_popup=self.popup_window(true)?;self.feedback=self.popup_window(false)?;self.hover_window=self.popup_window(false)?;
self.control(self.volume_popup,"BUTTON","Mute/Unmute",MUTE,BS_OWNERDRAW as u32)?;
self.control(self.volume_popup,"msctls_trackbar32","Volume",VOLUME_SLIDER,TBS_HORZ|TBS_NOTICKS)?;
self.control(self.volume_popup,"STATIC","100%",VOLUME_TEXT,SS_CENTER)?;
self.control(self.feedback,"STATIC","",FEEDBACK_TEXT,SS_CENTER)?;
self.control(self.feedback,"BUTTON","",FEEDBACK_ICON,BS_OWNERDRAW as u32)?;
self.control(self.hover_window,"STATIC","",HOVER_TEXT,SS_CENTER)?;
SendMessageW(self.item(VOLUME_SLIDER),TBM_SETRANGEMAX,0,130);SendMessageW(self.item(VOLUME_SLIDER),TBM_SETPOS,0,self.volume as isize);InvalidateRect(self.item(VOLUME_SLIDER),null(),0);
for (control,property) in [(self.item(STARTOPEN),"CinePrimary"),(self.item(HISTORY),"CinePrimary"),(self.item(FOLDER),"CinePill"),(self.item(URL),"CinePill")] {SetPropW(control,wide(property).as_ptr(),1usize as HANDLE);}
self.tooltip=CreateWindowExW(WS_EX_TOPMOST|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,wide("tooltips_class32").as_ptr(),null(),WS_POPUP|TTS_ALWAYSTIP|TTS_NOPREFIX,CW_USEDEFAULT,CW_USEDEFAULT,CW_USEDEFAULT,CW_USEDEFAULT,self.hwnd,null_mut(),GetModuleHandleW(null()),null());
SendMessageW(self.tooltip,TTM_SETMAXTIPWIDTH,0,360);
for (id,label) in [(OPEN,"Open"),(MENU,"Main Menu"),(MIN,"Minimize"),(MAX,"Maximize"),(CLOSE,"Close"),(PREV,"Previous"),(PLAY,"Play/Pause"),(NEXT,"Next"),(VOLUME,"Volume"),(MUTE,"Mute/Unmute"),(VOLUME_SLIDER,"Volume"),(SUB,"Subtitles"),(AUDIO,"Audio"),(VIDEO,"Video"),(CHAPTER,"Chapters"),(SHUFFLE,"Shuffle Playlist"),(AB,"Set/Clear A-B Loop Points"),(LOOP,"Loop"),(PLAYLIST,"Playlist"),(OPTIONS,"Options"),(FULL,"Fullscreen"),(TIMES,"Toggle Elapsed/Remaining"),(HISTORY,"Watch History"),(FOLDER,"Open Folder"),(URL,"Open URL")] {self.add_tooltip(self.item(id),label);}
SendMessageW(self.item(SEEK),TBM_SETRANGEMAX,0,SEEK_RANGE as isize);DragAcceptFiles(self.hwnd,1);self.layout();
if setlocale(4,b"C\0".as_ptr().cast()).is_null(){return Err("Cannot set C numeric locale".into());}}
let mut options=self.profile.as_ref().unwrap().initial_options();options.push(("log-file".into(),self.args.log.with_extension("mpv.log").to_string_lossy().into_owned()));
let(player,events)=unsafe{Player::new_native_window(options,self.host as isize)}?;self.profile.as_ref().unwrap().initialize_player(&player);self.player=Some(player);self.events=Some(events);
if self.args.media.is_empty()&&self.boolean("save-session")&&!self.args.smoke&&!self.args.new_window{if let Ok(paths)=self.profile.as_ref().unwrap().restore_session(){self.restore_files(paths);}}else{self.open_files(self.args.media.clone(),false);}
if unsafe{SetTimer(self.hwnd,TIMER,50,None)}==0{return Err("Cannot start playback event timer".into());}unsafe{ShowWindow(self.header,SW_SHOWNOACTIVATE);}
log(&self.args.log,"native ready: Cine UI + Win32 D3D11; profile initialized");Ok(())}
fn command(&self,argv:&[&str]){if !self.closing{if let Some(p)=&self.player{p.command(argv);}}}
fn set(&self,name:&str,value:&str){if !self.closing{if let Some(p)=&self.player{p.set(name,value);}}}
fn pause_to(&mut self,paused:bool){self.desired_pause=Some(paused);self.set("pause",if paused{"yes"}else{"no"});}
fn toggle_pause(&mut self){self.pause_to(!self.desired_pause.unwrap_or(self.paused));}
fn open_files(&mut self,paths:Vec<String>,append:bool){if !paths.is_empty()&&!append{self.invalidate_history();self.history_path.clear();self.history_title.clear();self.history_title_fresh=false;}for(i,path)in paths.iter().enumerate(){self.command(&["loadfile",path,if append||i>0{"append-play"}else{"replace"}]);}self.last_motion=Instant::now();}
fn restore_files(&mut self,paths:Vec<String>){if paths.is_empty(){return;}self.invalidate_history();self.history_path.clear();self.history_title.clear();self.history_title_fresh=false;for(index,path)in paths.iter().enumerate(){self.command(&["loadfile",path,if index==0{"replace"}else{"append"}]);}self.last_motion=Instant::now();}
fn invalidate_history(&mut self){self.history_generation=self.history_generation.wrapping_add(1);self.history_due=None;self.expected_playlist_id=None;self.history_snapshot=false;self.history_loaded=false;self.history_recorded=false;}
fn schedule_history(&mut self){
    if !self.history_loaded||self.history_recorded||self.history_path.is_empty()||self.closing{return;}
    // LoadedMedia carries an owned snapshot captured in the worker before it
    // waits for another event. Late property/playlist observers must not reject it.
    if !self.history_snapshot{return;}
    let title=self.history_title.clone();
    self.history_due=Some(PendingHistory{generation:self.history_generation,path:self.history_path.clone(),title,due:Instant::now()+Duration::from_millis(100)});
}
unsafe fn resize_for_video(&mut self){
    if !self.boolean("auto-window-resize")||self.fullscreen||unsafe{IsZoomed(self.hwnd)}!=0{return;}
    let params=self.value("video-out-params");
    let(Some(width),Some(height))=(params["dw"].as_f64(),params["dh"].as_f64())else{return;};
    if !width.is_finite()||!height.is_finite()||width<=0.||height<=0.{return;}
    let mut monitor:MONITORINFO=unsafe{zeroed()};monitor.cbSize=size_of::<MONITORINFO>()as u32;
    if unsafe{GetMonitorInfoW(MonitorFromWindow(self.hwnd,MONITOR_DEFAULTTONEAREST),&mut monitor)}==0{return;}
    let dpi=unsafe{GetDpiForWindow(self.hwnd)}.max(96)as f64;
    let max_width=(monitor.rcWork.right-monitor.rcWork.left).max(1)as f64*0.85;
    let max_height=(monitor.rcWork.bottom-monitor.rcWork.top).max(1)as f64*0.85;
    let fit=(max_width/width).min(max_height/height).min(dpi/96.);
    let w=(width*fit).round().max(332.*dpi/96.).min(max_width).max(1.)as i32;
    let h=(height*fit).round().max(187.*dpi/96.).min(max_height).max(1.)as i32;
    if self.video_size==Some((w,h)){return;}self.video_size=Some((w,h));
    let mut rect:RECT=unsafe{zeroed()};unsafe{GetWindowRect(self.hwnd,&mut rect);}
    let x=rect.left.clamp(monitor.rcWork.left,(monitor.rcWork.right-w).max(monitor.rcWork.left));
    let y=rect.top.clamp(monitor.rcWork.top,(monitor.rcWork.bottom-h).max(monitor.rcWork.top));
    unsafe{SetWindowPos(self.hwnd,null_mut(),x,y,w,h,SWP_NOZORDER|SWP_NOACTIVATE);}
}
fn queue_modal(&mut self,request:PendingModal){if self.closing{return;}self.pending_modal.push_back(request);unsafe{PostMessageW(self.hwnd,WM_APP+3,0,0);}}
unsafe fn file_dialog(&mut self,mode:usize){self.queue_modal(PendingModal::Files(mode));}
fn notify(&mut self,text:&str){log(&self.args.log,text);self.toast=Some((text.into(),Instant::now()));}
unsafe fn relocate_surfaces(&mut self){
    let mut client:RECT=unsafe{zeroed()};let mut point=POINT{x:0,y:0};
    let mut header:RECT=unsafe{zeroed()};let mut overlay:RECT=unsafe{zeroed()};
    unsafe{GetClientRect(self.hwnd,&mut client);ClientToScreen(self.hwnd,&mut point);GetWindowRect(self.header,&mut header);GetWindowRect(self.overlay,&mut overlay);}
    let width=client.right.max(1);let height=client.bottom.max(1);let header_height=header.bottom-header.top;let controls_height=overlay.bottom-overlay.top;
    let visible=self.loaded&&self.value("idle-active")!=true&&self.overlay_visible&&unsafe{IsIconic(self.hwnd)}==0;
    if !self.modal_active{if let Some(scrim)=&mut self.scrim{unsafe{scrim.layout(point.x,point.y,width,height,header_height,controls_height);scrim.show(visible);}}}
    let flags=SWP_NOACTIVATE|SWP_NOSIZE|if self.modal_active{SWP_NOZORDER}else{0};
    unsafe{SetWindowPos(self.header,HWND_TOP,point.x,point.y,0,0,flags);SetWindowPos(self.overlay,HWND_TOP,point.x,point.y+height-controls_height,0,0,flags);}
    if unsafe{IsWindowVisible(self.volume_popup)}!=0{unsafe{self.position_volume();}}
}
unsafe fn layout(&mut self){
    let mut r:RECT=unsafe{zeroed()};unsafe{GetClientRect(self.hwnd,&mut r);}let w=r.right.max(1);let h=r.bottom.max(1);
    let dpi=unsafe{GetDpiForWindow(self.hwnd)}.max(96)as i32;let px=|n:i32|n*dpi/96;let logical=w*96/dpi;
    let mut row=vec![PREV,PLAY,NEXT,VOLUME,SUB,AUDIO];
    if self.value("track-list").as_array().is_some_and(|a|a.iter().filter(|t|t["type"]=="video"&&t["albumart"]!=true).count()>1){row.push(VIDEO);}
    if self.has_chapter_menu(){row.push(CHAPTER);}
    let left_count=row.len();if self.value("playlist-count").as_i64().unwrap_or(0)>1{row.push(SHUFFLE);}row.extend([AB,LOOP,PLAYLIST,OPTIONS,FULL]);
    let columns=((logical-26)/36).max(1)as usize;let rows=(row.len()+columns-1)/columns;let panel_h=px(44+rows as i32*37).min(h);
    let idle=!self.loaded||self.value("idle-active")==true;
    let mut p=POINT{x:0,y:0};unsafe{ClientToScreen(self.hwnd,&mut p);}
    if !self.modal_active{if let Some(scrim)=&mut self.scrim{unsafe{scrim.layout(p.x,p.y,w,h,px(46),panel_h);scrim.show(!idle&&self.overlay_visible&&IsIconic(self.hwnd)==0);}}}
    let popup_flags=SWP_NOACTIVATE|if self.modal_active{SWP_NOZORDER}else{0};
    unsafe{MoveWindow(self.host,0,0,w,h,0);SetWindowPos(self.header,HWND_TOP,p.x,p.y,w,px(46),popup_flags);SetWindowPos(self.overlay,HWND_TOP,p.x,p.y+h-panel_h,w,panel_h,popup_flags);}
    // Mirror logical start/end positions, not the video pixels or numeric seek direction.
    let place=|id:usize,x:i32,y:i32,ww:i32,hh:i32|unsafe{let ww=ww.max(1);move_control(self.item(id),if self.rtl{w-x-ww}else{x},y,ww,hh.max(1));};
    place(OPEN,px(8),px(5),px(80),px(34));place(TITLE,px(96),px(12),(w-px(262)).max(1),px(26));
    for(i,id)in[MENU,MIN,MAX,CLOSE].iter().enumerate(){place(*id,w-px(152-i as i32*36),px(5),px(32),px(32));}
    for id in [PREV,PLAY,NEXT,VOLUME,SUB,AUDIO,VIDEO,CHAPTER,SHUFFLE,AB,LOOP,PLAYLIST,OPTIONS,FULL]{let control=self.item(id);let visible=row.contains(&id);if (unsafe{IsWindowVisible(control)}!=0)!=visible{unsafe{ShowWindow(control,if visible{SW_SHOW}else{SW_HIDE});}}}
    for(i,id)in row.iter().enumerate(){let line=if rows==1{0}else{rows-1-i/columns};let col=i%columns;let n=(row.len()-i/columns*columns).min(columns);let x=if rows==1&&logical>566{if i<left_count{px(13+i as i32*36)}else{w-px(13+(row.len()-i)as i32*36)}}else{px(13)+(w-px(26)-px(32))*col as i32/(n.saturating_sub(1).max(1))as i32};place(*id,x,px(3+line as i32*37),px(32),px(32));}
    place(SEEK,px(6),panel_h-px(38),w-px(170),px(32));place(TIMES,w-px(159),panel_h-px(37),px(145),px(30));
    for id in [HISTORY,STARTOPEN,FOLDER,URL,BRAND,BRAND_TITLE,STATUS]{unsafe{ShowWindow(self.item(id),if idle{SW_SHOW}else{SW_HIDE});}}
    unsafe{ShowWindow(self.host,if idle{SW_HIDE}else{SW_SHOW});ShowWindow(self.item(OPEN),if idle{SW_HIDE}else{SW_SHOW});ShowWindow(self.item(TITLE),if idle{SW_HIDE}else{SW_SHOW});ShowWindow(self.overlay,if idle{SW_HIDE}else if self.overlay_visible{SW_SHOWNOACTIVATE}else{SW_HIDE});}
    let middle=w/2;let available=(h-px(48)).max(1);
    // Adw.StatusPage centers the artwork, title, description, primary/history
    // row, and secondary actions. At the minimum height secondary actions wrap
    // into one row; no control is pushed below the client rectangle.
    let compact=available<px(330);let tiny=available<px(210);
    let desired_icon=if tiny{0}else if compact{px(64)}else{px(112)};
    let button=if tiny{px(30)}else{px(40)};let gap=if tiny{px(3)}else{px(12)};
    let title_h=if tiny{px(22)}else{px(32)};let description_h=if tiny{px(18)}else{px(26)};
    let secondary=if compact{button}else{button*2+gap};
    let icon=desired_icon.min((available-title_h-description_h-gap-button-gap-secondary).max(0));
    let total=icon+title_h+description_h+gap+button+gap+secondary;
    let top=px(46)+(available-total).max(0)/2;let block_w=px(230).min(w-px(24));
    place(BRAND,middle-icon/2,top,icon.max(1),icon.max(1));unsafe{ShowWindow(self.item(BRAND),if idle&&icon>0{SW_SHOW}else{SW_HIDE});}
    let title_y=top+icon;place(BRAND_TITLE,middle-block_w/2,title_y,block_w,title_h);
    place(STATUS,px(12),title_y+title_h,w-px(24),description_h);
    let primary_y=title_y+title_h+description_h+gap;let history_w=button;let open_w=block_w-history_w-px(5);
    place(STARTOPEN,middle-block_w/2,primary_y,open_w,button);place(HISTORY,middle+block_w/2-history_w,primary_y,history_w,button);
    let secondary_y=primary_y+button+gap;
    if compact{let bw=(w-px(36))/2;place(FOLDER,px(12),secondary_y,bw,button);place(URL,px(24)+bw,secondary_y,bw,button);}else{place(FOLDER,middle-block_w/2,secondary_y,block_w,button);place(URL,middle-block_w/2,secondary_y+button+gap,block_w,button);}
    if unsafe{IsWindowVisible(self.volume_popup)}!=0{unsafe{self.position_volume();}}
    unsafe{InvalidateRect(self.hwnd,null(),0);InvalidateRect(self.header,null(),0);InvalidateRect(self.overlay,null(),0);}
}
unsafe fn position_volume(&self){
    let dpi=unsafe{GetDpiForWindow(self.hwnd)}.max(96)as i32;let px=|n:i32|n*dpi/96;
    let mut anchor:RECT=unsafe{zeroed()};let mut monitor:MONITORINFO=unsafe{zeroed()};monitor.cbSize=size_of::<MONITORINFO>()as u32;
    unsafe{GetWindowRect(self.item(VOLUME),&mut anchor);GetMonitorInfoW(MonitorFromWindow(self.hwnd,MONITOR_DEFAULTTONEAREST),&mut monitor);}
    let width=px(270);let height=px(56);let x=((anchor.left+anchor.right-width)/2).clamp(monitor.rcWork.left,(monitor.rcWork.right-width).max(monitor.rcWork.left));let y=(anchor.top-height-px(6)).max(monitor.rcWork.top);
    unsafe{SetWindowPos(self.volume_popup,HWND_TOP,x,y,width,height,SWP_NOACTIVATE);move_control(self.item(MUTE),px(8),px(10),px(36),px(36));move_control(self.item(VOLUME_SLIDER),px(48),px(9),px(166),px(38));move_control(self.item(VOLUME_TEXT),px(216),px(15),px(49),px(26));}
}
unsafe fn toggle_volume(&mut self){
    if unsafe{IsWindowVisible(self.volume_popup)}!=0{unsafe{ShowWindow(self.volume_popup,SW_HIDE);SetFocus(self.item(VOLUME));}}else{unsafe{self.position_volume();SendMessageW(self.item(VOLUME_SLIDER),TBM_SETPOS,0,self.volume.round().clamp(0.,130.)as isize);InvalidateRect(self.item(VOLUME_SLIDER),null(),0);ShowWindow(self.volume_popup,SW_SHOW);SetFocus(self.item(VOLUME_SLIDER));}}
    self.last_motion=Instant::now();unsafe{InvalidateRect(self.item(VOLUME),null(),0);}
}
unsafe fn navigate_tab(&self,reverse:bool){
    let ids:Vec<usize>=if unsafe{IsWindowVisible(self.volume_popup)}!=0{vec![MUTE,VOLUME_SLIDER]}else{let mut ids=vec![OPEN,MENU,MIN,MAX,CLOSE,STARTOPEN,HISTORY,FOLDER,URL,PREV,PLAY,NEXT,VOLUME,SUB,AUDIO,VIDEO,CHAPTER,SHUFFLE,AB,LOOP,PLAYLIST,OPTIONS,FULL,SEEK,TIMES];if self.rtl{ids.reverse();}ids};
    let targets:Vec<HWND>=ids.into_iter().map(|id|self.item(id)).filter(|h|unsafe{IsWindowVisible(*h)!=0&&IsWindowEnabled(*h)!=0}).collect();
    if targets.is_empty(){return;}
    let focus=unsafe{GetFocus()};let current=targets.iter().position(|h|*h==focus);let next=if reverse{current.map_or(targets.len()-1,|i|(i+targets.len()-1)%targets.len())}else{current.map_or(0,|i|(i+1)%targets.len())};
    unsafe{SendMessageW(GetParent(targets[next]),WM_CHANGEUISTATE,(UIS_CLEAR as usize)|((UISF_HIDEFOCUS as usize)<<16),0);SetFocus(targets[next]);}
}
fn has_chapter_menu(&self)->bool{self.value("chapter-list").as_array().is_some_and(|v|!v.is_empty())||self.value("edition-list").as_array().is_some_and(|v|v.len()>1)}
unsafe fn update_control_states(&self){
    let playlist=self.value("playlist");let count=playlist.as_array().map_or(0,Vec::len)as i64;let position=self.value("playlist-pos").as_i64().unwrap_or(-1);
    let looping=count>1&&position>=0&&!matches!(self.value("loop-playlist"),Value::Null|Value::Bool(false))&&self.value("loop-playlist")!="no";
    for (id,enabled) in [(PREV,looping||position>0),(NEXT,looping||(position>=0&&position+1<count)),(SEEK,self.duration.is_finite()&&self.duration>0.),(CHAPTER,self.has_chapter_menu()),(AUDIO,self.value("track-list").as_array().is_some_and(|v|v.iter().any(|t|t["type"]=="audio"))),(VIDEO,self.value("track-list").as_array().is_some_and(|v|v.iter().any(|t|t["type"]=="video"&&t["albumart"]!=true)))]{
        let hwnd=self.item(id);if unsafe{IsWindowEnabled(hwnd)}!=(enabled as i32){unsafe{EnableWindow(hwnd,enabled as i32);InvalidateRect(hwnd,null(),0);}}
    }
    // Subtitles stays enabled so an external subtitle can always be added.
}
unsafe fn update_feedback(&mut self,bounds:&RECT){
    let dpi=unsafe{GetDpiForWindow(self.hwnd)}.max(96)as i32;let px=|n:i32|n*dpi/96;
    if self.toast.as_ref().is_some_and(|(_,time)|time.elapsed()>=Duration::from_secs(4)){self.toast=None;}
    let loading=self.value("seeking")==true||self.value("paused-for-cache")==true||self.loading;
    let audio=self.loaded&&self.value("idle-active")!=true&&self.value("track-list").as_array().is_some_and(|v|v.iter().any(|t|t["type"]=="audio")&&!v.iter().any(|t|t["type"]=="video"&&t["albumart"]!=true));
    let text=if let Some((message,_))=&self.toast{message.clone()}else if loading{tr("Loading…")}else if audio{tr("Audio")}else{String::new()};
    if text.is_empty(){unsafe{ShowWindow(self.feedback,SW_HIDE);}return;}
    let toast=self.toast.is_some();let width=px(if toast{420}else{180}).min((bounds.right-bounds.left-px(20)).max(1));let height=px(if toast{48}else if audio{112}else{56});
    let x=(bounds.left+bounds.right-width)/2;let y=if toast{(bounds.bottom-px(155)-height).max(bounds.top+px(50))}else{(bounds.top+bounds.bottom-height)/2};
    unsafe{update_text(self.item(FEEDBACK_TEXT),&text);SetWindowPos(self.feedback,HWND_TOP,x,y,width,height,SWP_NOACTIVATE);ShowWindow(self.item(FEEDBACK_ICON),if audio&&!toast&&!loading{SW_SHOW}else{SW_HIDE});move_control(self.item(FEEDBACK_ICON),width/2-px(32),px(4),px(64),px(64));move_control(self.item(FEEDBACK_TEXT),px(8),if audio&&!toast&&!loading{px(75)}else{px(8)},width-px(16),px(32));ShowWindow(self.feedback,SW_SHOWNOACTIVATE);}
}

unsafe fn show(&mut self,kind:Kind){self.queue_modal(PendingModal::Dialog(kind));}
fn apply_action(&mut self,action:Action){match action{Action::Command(args)=>self.command(&args.iter().map(String::as_str).collect::<Vec<_>>()),Action::Set(k,v)=>self.set(&k,&v),Action::Setting(k,v)=>{if let Some(p)=&self.profile{let s=&p.settings;match v{Value::Bool(b)=>{let _=s.set_boolean(&k,b);},Value::Number(n)=>{if s.value(&k).type_().as_str()=="d"{let _=s.set_double(&k,n.as_f64().unwrap_or(0.));}else{let _=s.set_int(&k,n.as_i64().unwrap_or(0)as i32);}},Value::String(v)=>{let _=s.set_string(&k,&v);},_=>{}}}},Action::Open(paths,append)=>self.open_files(paths,append),Action::SavePlaylist(path)=>{let entries:Vec<cine_core::PlaylistEntry>=self.value("playlist").as_array().into_iter().flatten().filter_map(|v|serde_json::from_value(v.clone()).ok()).collect();if let Err(e)=std::fs::write(path,cine_core::export_m3u(&entries)){self.notify(&e.to_string());}},Action::RemoveHistory(path,time)=>{if let Some(history)=self.history_file(){self.history_writes.push(cine_core::history_store::remove_visible(history,path,time));}},Action::ClearHistory=>{if let Some(history)=self.history_file(){self.history_writes.push(cine_core::history_store::clear(history));}},Action::OpenLocation(path)=>unsafe{self.location(&path);}}}
unsafe fn location(&self,path:&str){let arg=format!("/select,\"{path}\"");unsafe{ShellExecuteW(self.hwnd,wide("open").as_ptr(),wide("explorer.exe").as_ptr(),wide(&arg).as_ptr(),null(),SW_SHOWNORMAL);}}
unsafe fn popup(&mut self,items:&[(usize,String)],at:HWND){self.queue_modal(PendingModal::Popup{items:items.to_vec(),at});}
unsafe fn track_menu(&mut self,kind:&str,base:usize,at:HWND){let mut items=Vec::new();if kind=="sub"{items.push((M_SUB,"Add Subtitle Track".into()));}if kind=="audio"{items.push((M_AUDIO,"Add Audio Track".into()));}items.push((base,"None".into()));for t in self.value("track-list").as_array().into_iter().flatten(){if t["type"].as_str()==Some(kind){let id=t["id"].as_u64().unwrap_or(0)as usize;let title=t["title"].as_str().or_else(||t["lang"].as_str()).map(str::to_owned).unwrap_or_else(||format!("{} {id}",tr(kind)));items.push((base+id+1,title));}}unsafe{self.popup(&items,at);}}
unsafe fn action(&mut self,id:usize){match id{STARTOPEN=>unsafe{self.file_dialog(M_OPEN);},OPEN=>unsafe{self.popup(&[(M_OPEN,"Open Files".into()),(M_FOLDER,"Open Folder".into()),(M_URL,"Open URL".into()),(0,String::new()),(M_ADD,"Add Files".into()),(M_ADDFOLDER,"Add Folder".into()),(M_ADDURL,"Add URL".into()),(0,String::new()),(M_SUB,"Add Subtitle Track".into()),(M_AUDIO,"Add Audio Track".into()),(M_HISTORY,"Watch History".into())],self.item(OPEN));},MENU=>unsafe{self.popup(&[(M_NEW,"New Window".into()),(M_PREF,"Preferences".into()),(M_KEYS,"Keyboard Shortcuts".into()),(M_ABOUT,"About Cine".into()),(0,String::new()),(M_CLEAR,"Clear Session and Stop".into()),(0,String::new()),(M_SAVE,"Save Session".into()),(M_SAVECLOSE,"Save Session and Close".into())],self.item(MENU));},PLAY=>self.toggle_pause(),PREV=>self.command(&["playlist-prev","weak"]),NEXT=>self.command(&["playlist-next","weak"]),FULL=>unsafe{self.toggle_fullscreen();},MIN=>unsafe{ShowWindow(self.hwnd,SW_MINIMIZE);},MAX=>unsafe{ShowWindow(self.hwnd,if IsZoomed(self.hwnd)!=0{SW_RESTORE}else{SW_MAXIMIZE});},CLOSE=>self.begin_close(),M_OPEN|M_ADD|M_FOLDER|M_ADDFOLDER|M_SUB|M_AUDIO=>unsafe{self.file_dialog(id);},FOLDER=>unsafe{self.file_dialog(M_FOLDER);},URL|M_URL=>unsafe{self.show(Kind::Url{append:false});},M_ADDURL=>unsafe{self.show(Kind::Url{append:true});},HISTORY|M_HISTORY=>unsafe{self.show(Kind::History);},PLAYLIST=>unsafe{self.show(Kind::Playlist);},OPTIONS=>unsafe{self.show(Kind::Options);},M_PREF=>unsafe{self.show(Kind::Preferences);},M_KEYS=>unsafe{self.show(Kind::Shortcuts);},M_ABOUT|BRAND=>unsafe{self.show(Kind::About);},M_NEW=>{if let Ok(exe)=std::env::current_exe(){let mut cmd=std::process::Command::new(exe);cmd.arg("--new-window");if let Some(directory)=&self.args.profile{cmd.arg("--profile").arg(directory);}if !self.args.isolated{cmd.arg("--use-cine-profile");}let _=cmd.spawn();}},M_CLEAR=>{self.invalidate_history();if let Some(p)=&self.profile{if let Err(e)=p.clear_session(){self.notify(&e);return;}let _=p.settings.set_boolean("save-session",false);}self.command(&["stop"]);},M_SAVE|M_SAVECLOSE=>{if self.save_session(){if let Some(p)=&self.profile{let _=p.settings.set_boolean("save-session",true);}if id==M_SAVECLOSE{self.begin_close();}else{self.notify(&tr("Session Saved"));}}},VOLUME=>unsafe{self.toggle_volume();},MUTE|M_MUTE=>self.command(&["cycle","mute"]),SUB=>unsafe{self.track_menu("sub",2000,self.item(SUB));},AUDIO=>unsafe{self.track_menu("audio",3000,self.item(AUDIO));},VIDEO=>unsafe{self.track_menu("video",4000,self.item(VIDEO));},CHAPTER=>{let mut items=Vec::new();if let Some(editions)=self.value("edition-list").as_array().filter(|v|v.len()>1){for(i,e)in editions.iter().take(1000).enumerate(){let title=e["title"].as_str().filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(||format!("Edition {}",i+1));items.push((6000+i,title));}}if let Some(chapters)=self.value("chapter-list").as_array(){if !items.is_empty()&&!chapters.is_empty(){items.push((0,String::new()));}for(i,c)in chapters.iter().take(1000).enumerate(){let title=c["title"].as_str().filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(||format!("{} {}",tr("Chapter"),i+1));items.push((5000+i,title));}}unsafe{self.popup(&items,self.item(CHAPTER));}},SHUFFLE=>{let shuffled=self.value("cine-shuffled")==true;self.command(&[if shuffled{"playlist-unshuffle"}else{"playlist-shuffle"}]);self.properties.insert("cine-shuffled".into(),json!(!shuffled));},AB=>self.command(&["ab-loop"]),LOOP=>{if let Some(p)=&self.profile{let next=match p.settings.string("loop-state").as_str(){"off"=>"playlist","playlist"=>"file",_=>"off"};let _=p.settings.set_string("loop-state",next);if let Some(player)=&self.player{p.apply_setting(player,"loop-state",None);}}},TIMES=>{if let Some(p)=&self.profile{let _=p.settings.set_boolean("show-remaining",!p.settings.boolean("show-remaining"));}},2000..=2999=>{self.set("sub-visibility","yes");let value=if id==2000{"no".into()}else{let track=id-2001;self.set("sid",&track.saturating_sub(1).to_string());track.to_string()};self.set("sid",&value);},3000..=3999=>{let value=if id==3000{"no".into()}else{(id-3001).to_string()};self.set("aid",&value);},4000..=4999=>{let value=if id==4000{"no".into()}else{(id-4001).to_string()};self.set("vid",&value);},5000..=5999=>self.set("chapter",&(id-5000).to_string()),6000..=6999=>{let edition=self.value("edition-list").as_array().and_then(|v|v.get(id-6000)).map(|v|v["id"].as_u64().unwrap_or((id-6000)as u64));if let Some(edition)=edition{self.set("edition",&edition.to_string());}},11000..=11150=>self.set("volume",&(id-11000).to_string()),_=>{}}unsafe{InvalidateRect(self.overlay,null(),0);}}
fn save_session(&mut self)->bool{if let Some(p)=&self.profile{if let Err(e)=p.save_session(&self.value("playlist")){self.notify(&e);return false;}}self.command(&["write-watch-later-config"]);true}
unsafe fn toggle_fullscreen(&mut self){if !self.fullscreen{self.previous_style=unsafe{GetWindowLongPtrW(self.hwnd,GWL_STYLE)}as u32;self.placement.length=size_of::<WINDOWPLACEMENT>()as u32;unsafe{GetWindowPlacement(self.hwnd,&mut self.placement);}let mut info:MONITORINFO=unsafe{zeroed()};info.cbSize=size_of::<MONITORINFO>()as u32;if unsafe{GetMonitorInfoW(MonitorFromWindow(self.hwnd,MONITOR_DEFAULTTONEAREST),&mut info)}!=0{unsafe{SetWindowLongPtrW(self.hwnd,GWL_STYLE,(self.previous_style&!WS_OVERLAPPEDWINDOW)as isize);SetWindowPos(self.hwnd,null_mut(),info.rcMonitor.left,info.rcMonitor.top,info.rcMonitor.right-info.rcMonitor.left,info.rcMonitor.bottom-info.rcMonitor.top,SWP_FRAMECHANGED|SWP_NOZORDER|SWP_NOACTIVATE);}self.fullscreen=true;}}else{unsafe{SetWindowLongPtrW(self.hwnd,GWL_STYLE,self.previous_style as isize);SetWindowPlacement(self.hwnd,&self.placement);SetWindowPos(self.hwnd,null_mut(),0,0,0,0,SWP_FRAMECHANGED|SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE);}self.fullscreen=false;}self.set("fullscreen",if self.fullscreen{"yes"}else{"no"});self.last_motion=Instant::now();unsafe{self.layout();}}
unsafe fn key(&mut self,key:usize,down:bool,repeat:bool){if key as u16==VK_ESCAPE&&unsafe{IsWindowVisible(self.volume_popup)}!=0{if down{unsafe{self.toggle_volume();}}return;}let ctrl=unsafe{GetKeyState(VK_CONTROL as i32)}<0;let shift=unsafe{GetKeyState(VK_SHIFT as i32)}<0;let alt=unsafe{GetKeyState(VK_MENU as i32)}<0;if key as u16==VK_SPACE{if down{if !repeat&&self.space_down.is_none(){self.space_down=Some(Instant::now());}}else{self.release_space(true);}return;}if !down{return;}let action=if ctrl{match key as u16{0x4f=>Some(if shift{M_ADD}else{M_OPEN}),0x46 if !shift=>Some(M_FOLDER),0x49 if shift=>Some(M_ADDFOLDER),0xbf if shift=>Some(M_KEYS),0x55=>Some(if shift{M_ADDURL}else{M_URL}),0x50=>Some(PLAYLIST),0x48=>Some(HISTORY),0x4e=>Some(M_NEW),0xbc=>Some(M_PREF),0x57|0x51=>Some(CLOSE),_=>None}}else{None};if let Some(id)=action{unsafe{self.action(id);}return;}match key as u16{VK_F11=>unsafe{self.toggle_fullscreen();},VK_ESCAPE if self.fullscreen=>unsafe{self.toggle_fullscreen();},_=>{let name=match key as u16{VK_LEFT=>"LEFT".into(),VK_RIGHT=>"RIGHT".into(),VK_UP=>"UP".into(),VK_DOWN=>"DOWN".into(),VK_BACK=>"BS".into(),VK_DELETE=>"DEL".into(),VK_PRIOR=>"PGUP".into(),VK_NEXT=>"PGDWN".into(),VK_HOME=>"HOME".into(),VK_END=>"END".into(),VK_RETURN=>"ENTER".into(),0x41..=0x5a=>{let ch=char::from_u32(key as u32).unwrap();if shift{ch.to_string()}else{ch.to_ascii_lowercase().to_string()}},0x30..=0x39=>char::from_u32(key as u32).unwrap().to_string(),0xdb=>"[".into(),0xdd=>"]".into(),0xba=>if shift{":"}else{";"}.into(),0xbf=>if shift{"?"}else{"/"}.into(),0xbe=>".".into(),0xbc=>",".into(),0xbd=>"-".into(),0xbb=>if shift{"+"}else{"="}.into(),_=>return};let prefix=format!("{}{}{}",if ctrl{"Ctrl+"}else{""},if alt{"Alt+"}else{""},if shift&&name.len()>1{"Shift+"}else{""});self.command(&["keypress",&format!("{prefix}{name}")]);}}self.last_motion=Instant::now();}
fn release_space(&mut self,tap:bool){if let Some(speed)=self.space_speed.take(){self.set("speed",&speed.to_string());}else if tap&&self.space_down.is_some(){self.toggle_pause();}self.space_down=None;}
fn begin_close(&mut self){if self.closing{return;}if self.modal_active{unsafe{EndMenu();let popup=GetLastActivePopup(self.hwnd);if popup!=self.hwnd&&popup!=self.header&&popup!=self.overlay&&!popup.is_null(){PostMessageW(popup,WM_CLOSE,0,0);}}}self.release_space(false);self.invalidate_history();self.pending_modal.clear();self.click_due=None;unsafe{ShowWindow(self.volume_popup,SW_HIDE);ShowWindow(self.hover_window,SW_HIDE);ShowWindow(self.feedback,SW_HIDE);}if self.boolean("save-video-position")||(self.boolean("save-session")&&self.profile.as_ref().is_some_and(|p|p.matches_saved_session(&self.value("playlist")))){self.command(&["write-watch-later-config"]);}if let Some(p)=&self.profile{let _=p.settings.set_boolean("is-maximized",unsafe{IsZoomed(self.hwnd)}!=0);}if let Some(preview)=&mut self.preview{preview.close();}self.closing=true;if let Some(scrim)=&self.scrim{unsafe{scrim.show(false);}}unsafe{crate::instance::unregister(self.hwnd);}self.worker_closed=self.events.is_none();log(&self.args.log,"shutdown requested");if let Some(p)=&self.player{p.shutdown();}}
unsafe fn tick(&mut self){
// Native dialogs and common pickers dispatch WM_TIMER in their nested pumps.
// Keep GLib delivery alive there as well; a callback must not borrow App directly.
for _ in 0..32{let context=glib::MainContext::default();if !context.pending(){break;}context.iteration(false);}
for _ in 0..256{let event=self.events.as_ref().map(|r|r.try_recv());match event{Some(Ok(Event::Property{name,value}))=>{let path_changed=name=="path"&&value!=self.value("path");if path_changed{self.video_size=None;if let Some(preview)=&mut self.preview{preview.hide();}}match name.as_str(){"time-pos"=>self.position=value.as_f64().unwrap_or(0.),"duration"=>self.duration=value.as_f64().unwrap_or(0.),"pause"=>{self.paused=value.as_bool().unwrap_or(false);if self.desired_pause==Some(self.paused){self.desired_pause=None;}},"volume"=>{self.volume=value.as_f64().unwrap_or(100.);unsafe{if GetCapture()!=self.item(VOLUME_SLIDER){SendMessageW(self.item(VOLUME_SLIDER),TBM_SETPOS,0,self.volume.round().clamp(0.,130.)as isize);InvalidateRect(self.item(VOLUME_SLIDER),null(),0);}SetWindowTextW(self.item(VOLUME_TEXT),wide(&format!("{:.0}%",self.volume)).as_ptr());}if let Some(p)=&self.profile{let _=p.settings.set_int("volume",self.volume as i32);}},"media-title"=>{if !self.history_snapshot{self.history_title=value.as_str().unwrap_or("").to_owned();self.history_title_fresh=true;}if let Some(s)=value.as_str(){unsafe{SetWindowTextW(self.hwnd,wide(&format!("{s} — Cine")).as_ptr());SetWindowTextW(self.item(TITLE),wide(s).as_ptr());}}},"idle-active" if value==true=>{self.loading=false;self.video_size=None;},"fullscreen"=>{let requested=value.as_bool().unwrap_or(false);if requested!=self.fullscreen{unsafe{self.toggle_fullscreen();}}},"hwdec-current"=>log(&self.args.log,&format!("hwdec={}",value.as_str().unwrap_or("no"))),_=>{}}let layout=matches!(name.as_str(),"idle-active"|"track-list"|"playlist-count"|"chapter-list"|"edition-list");let resize=name=="video-out-params";self.properties.insert(name.clone(),value);dialogs::update(&self.properties);if matches!(name.as_str(),"pause"|"mute"|"volume"|"ab-loop-a"|"ab-loop-b"|"loop-file"|"loop-playlist"|"cine-shuffled"){unsafe{InvalidateRect(self.overlay,null(),0);InvalidateRect(self.volume_popup,null(),0);InvalidateRect(self.item(MUTE),null(),0);}}if resize{unsafe{self.resize_for_video();}}if layout{unsafe{self.layout();}}},Some(Ok(Event::StartFile{playlist_entry_id}))=>{self.loading=true;self.invalidate_history();self.expected_playlist_id=Some(playlist_entry_id);self.history_path.clear();self.history_title.clear();self.history_title_fresh=false;},Some(Ok(Event::LoadedMedia{playlist_entry_id,path,title}))=>{
    if self.expected_playlist_id.is_some()&&playlist_entry_id==self.expected_playlist_id{
        self.history_path=path;self.history_title=title;self.history_title_fresh=true;self.history_snapshot=true;self.history_loaded=true;self.history_recorded=false;self.schedule_history();
    }
},Some(Ok(Event::FileLoaded))=>{self.loading=false;self.loaded=true;if let Some(p)=&mut self.preview{p.hide();}log(&self.args.log,"file loaded");unsafe{self.layout();}},Some(Ok(Event::Error(e)))=>{self.loading=false;if self.args.smoke{self.exit_code=1;}self.notify(&format!("ERROR {e}"));},Some(Ok(Event::Log(s)))=>log(&self.args.log,&s),Some(Ok(Event::Shutdown))=>self.begin_close(),Some(Err(async_channel::TryRecvError::Closed))=>{self.player.take();self.events.take();self.worker_closed=true;break;},Some(Ok(_))=>continue,_=>break}}
self.history_writes.retain(|r|match r.try_recv(){Ok(Err(e))=>{log(&self.args.log,&e);false},Ok(Ok(()))|Err(async_channel::TryRecvError::Closed)=>false,Err(_)=>true});let preview_hwdec=self.boolean("hwdec");if let Some(preview)=&mut self.preview{preview.set_hwdec(preview_hwdec);preview.tick();}
if self.closing{if self.worker_closed&&self.history_writes.is_empty()&&!self.modal_active&&self.preview.as_ref().is_none_or(|p|p.is_closed()){if self.args.smoke{log(&self.args.log,"native smoke complete");}log(&self.args.log,"native shutdown complete");unsafe{DestroyWindow(self.volume_popup);DestroyWindow(self.feedback);DestroyWindow(self.hover_window);DestroyWindow(self.tooltip);DestroyWindow(self.overlay);DestroyWindow(self.header);DestroyWindow(self.hwnd);PostQuitMessage(self.exit_code);}}return;}
if self.history_due.as_ref().is_some_and(|entry|Instant::now()>=entry.due){
    let entry=self.history_due.take().expect("pending history checked");
    if entry.generation==self.history_generation&&entry.path==self.history_path&&self.history_snapshot&&self.history_loaded&&!self.history_recorded{
        if let Some(history)=self.history_file(){let time=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_secs_f64()).unwrap_or(0.);self.history_writes.push(cine_core::history_store::append(history,json!({"path":entry.path,"time":time,"title":entry.title})));self.history_recorded=true;}
    }
}
if self.space_down.is_some_and(|t|t.elapsed()>=Duration::from_millis(500))&&self.space_speed.is_none(){let speed=self.value("speed").as_f64().unwrap_or(1.);self.space_speed=Some(speed);self.set("speed",&(speed*2.).to_string());}
if self.click_due.is_some_and(|t|Instant::now()>=t){self.click_due=None;self.toggle_pause();}
if(self.args.smoke&&self.started.elapsed()>=Duration::from_secs(2))||self.args.exit_after.is_some_and(|s|self.started.elapsed().as_secs()>=s){self.begin_close();return;}
unsafe{self.update_control_states();}
if self.last_inhibit.elapsed()>=Duration::from_secs(1){unsafe{SetThreadExecutionState(if self.loaded&&!self.paused&&self.value("eof-reached")!=true{ES_CONTINUOUS|ES_DISPLAY_REQUIRED|ES_SYSTEM_REQUIRED}else{ES_CONTINUOUS});}self.last_inhibit=Instant::now();}
if self.modal_active{unsafe{ShowWindow(self.volume_popup,SW_HIDE);ShowWindow(self.feedback,SW_HIDE);ShowWindow(self.hover_window,SW_HIDE);}if let Some(preview)=&mut self.preview{preview.hide();}return;}
if unsafe{IsIconic(self.hwnd)}!=0{if let Some(scrim)=&self.scrim{unsafe{scrim.show(false);}}unsafe{ShowWindow(self.volume_popup,SW_HIDE);ShowWindow(self.feedback,SW_HIDE);ShowWindow(self.hover_window,SW_HIDE);}return;}if !self.dragging&&self.duration>0.{unsafe{SendMessageW(self.item(SEEK),TBM_SETPOS,0,(self.position/self.duration*SEEK_RANGE as f64)as isize);InvalidateRect(self.item(SEEK),null(),0);}}
let elapsed=if self.boolean("show-remaining"){format!("-{}",cine_core::format_time((self.duration-self.position).max(0.)))}else{cine_core::format_time(self.position)};unsafe{update_text(self.item(TIMES),&format!("{} / {}",elapsed,cine_core::format_time(self.duration)));}
if self.last_report.elapsed()>=Duration::from_secs(2){log(&self.args.log,&format!("playback time={:.3} duration={:.3} loaded={} paused={}",self.position,self.duration,self.loaded,self.paused));self.last_report=Instant::now();}
let mut p:POINT=unsafe{zeroed()};unsafe{GetCursorPos(&mut p);}let mut bounds:RECT=unsafe{zeroed()};unsafe{GetWindowRect(self.hwnd,&mut bounds);self.update_feedback(&bounds);}let inside=p.x>=bounds.left&&p.x<bounds.right&&p.y>=bounds.top&&p.y<bounds.bottom;if inside&&(p.x!=self.last_pointer.x||p.y!=self.last_pointer.y){self.last_motion=Instant::now();}self.last_pointer=p;let mut hover=false;for h in[self.header,self.overlay]{let mut r:RECT=unsafe{zeroed()};unsafe{GetWindowRect(h,&mut r);}hover|=p.x>=r.left&&p.x<r.right&&p.y>=r.top&&p.y<r.bottom;}
let visible=!self.loaded||self.dragging||self.menu_open||unsafe{IsWindowVisible(self.volume_popup)}!=0||hover||self.last_motion.elapsed()<Duration::from_secs(2);if visible!=self.overlay_visible{self.overlay_visible=visible;unsafe{ShowWindow(self.header,if visible{SW_SHOWNOACTIVATE}else{SW_HIDE});self.layout();}}
let mut seek:RECT=unsafe{zeroed()};unsafe{GetWindowRect(self.item(SEEK),&mut seek);}
let seek_hover=self.overlay_visible&&unsafe{IsWindowVisible(self.item(SEEK))}!=0&&!self.dragging&&p.x>=seek.left&&p.x<seek.right&&p.y>=seek.top&&p.y<seek.bottom&&self.duration>0.;
if seek_hover{
    let time=((p.x-seek.left)as f64/(seek.right-seek.left).max(1)as f64*self.duration).clamp(0.,self.duration);
    let chapter=self.value("chapter-list").as_array().and_then(|chapters|chapters.iter().rev().find(|chapter|chapter["time"].as_f64().is_some_and(|start|start<=time))).and_then(|chapter|chapter["title"].as_str()).unwrap_or("").to_owned();
    let text=if chapter.is_empty(){cine_core::format_time(time)}else{format!("{} — {}",cine_core::format_time(time),chapter)};
    if text!=self.hover_text{self.hover_text=text;unsafe{SetWindowTextW(self.item(HOVER_TEXT),wide(&self.hover_text).as_ptr());}}
    let dpi=unsafe{GetDpiForWindow(self.hwnd)}.max(96)as i32;let px=|n:i32|n*dpi/96;let width=px(if chapter.is_empty(){96}else{300}).min(bounds.right-bounds.left-px(12));let height=px(32);
    let x=(p.x-width/2).clamp(bounds.left,(bounds.right-width).max(bounds.left));let mut y=seek.top-height-px(5);
    let path=self.value("path");let path=path.as_str().unwrap_or("");
    if self.boolean("thumbnail-preview")&&cine_core::is_local_path(path)&&!path.is_empty(){
        if self.preview.is_none(){self.preview=unsafe{crate::preview::Preview::new(self.hwnd,self.boolean("hwdec"))}.ok();}
        if let Some(preview)=&mut self.preview{let preview_x=(p.x-px(120)).clamp(bounds.left,(bounds.right-px(240)).max(bounds.left));let preview_y=(seek.top-px(145)-height).max(bounds.top);preview.request(path,time,preview_x,preview_y);y=preview_y+px(135);}
    }else if let Some(preview)=&mut self.preview{preview.hide();}
    unsafe{SetWindowPos(self.hover_window,HWND_TOP,x,y,width,height,SWP_NOACTIVATE);move_control(self.item(HOVER_TEXT),0,0,width,height);ShowWindow(self.hover_window,SW_SHOWNOACTIVATE);}
}else{unsafe{ShowWindow(self.hover_window,SW_HIDE);}if let Some(preview)=&mut self.preview{preview.hide();}}
let hovered=unsafe{WindowFromPoint(p)};if hovered!=self.hovered_control{unsafe{if !self.hovered_control.is_null(){InvalidateRect(self.hovered_control,null(),0);}if self.controls.iter().any(|(_,h)|*h==hovered){InvalidateRect(hovered,null(),0);}}self.hovered_control=hovered;}
let(hover,under)=(unsafe{IsWindowVisible(self.volume_popup)}!=0,unsafe{WindowFromPoint(p)});
if hover&&unsafe{GetAsyncKeyState(VK_LBUTTON as i32)}<0&&under!=self.item(VOLUME)&&under!=self.volume_popup&&unsafe{IsChild(self.volume_popup,under)}==0{unsafe{ShowWindow(self.volume_popup,SW_HIDE);}}
if unsafe{IsWindowVisible(self.volume_popup)}!=0{let foreground=unsafe{GetForegroundWindow()};if ![self.hwnd,self.overlay,self.header,self.volume_popup].contains(&foreground){unsafe{ShowWindow(self.volume_popup,SW_HIDE);}}}
}
fn icon(&self,id:usize)->Option<&'static str>{Some(match id{PREV=>"cine-skip-backward-symbolic",PLAY=>if !self.loaded||self.paused{"cine-playback-start-symbolic"}else{"cine-playback-pause-symbolic"},NEXT=>"cine-skip-forward-symbolic",VOLUME=>if self.value("mute")==true||self.volume==0.{"cine-volume-mute-symbolic"}else if self.volume<33.{"cine-volume-low-symbolic"}else if self.volume<66.{"cine-volume-mid-symbolic"}else if self.volume>100.5{"cine-volume-overamp-symbolic"}else{"cine-volume-max-symbolic"},SUB=>"cine-subtitles-symbolic",AUDIO=>"cine-audio-symbolic",VIDEO=>"cine-video-symbolic",CHAPTER=>"cine-chapters-symbolic",SHUFFLE=>"cine-playlist-shuffle-symbolic",AB=>"cine-ab-loop-symbolic",LOOP=>if self.value("loop-file")=="inf"{"cine-repeat-file-symbolic"}else{"cine-playlist-repeat-symbolic"},PLAYLIST=>"cine-playlist-symbolic",OPTIONS=>"cine-options-symbolic",FULL=>if self.fullscreen{"cine-view-restore-symbolic"}else{"cine-view-fullscreen-symbolic"},MENU=>"open-menu-symbolic",HISTORY=>"document-open-recent-symbolic",MIN=>"window-minimize-symbolic",MAX=>"window-maximize-symbolic",CLOSE=>"window-close-symbolic",BRAND=>"app",MUTE=>"cine-volume-mute-symbolic",FEEDBACK_ICON=>"cine-audio-x-generic-symbolic",_=>return None})}
}
#[link(name="ole32")]unsafe extern "system"{fn CoTaskMemFree(p:*const c_void);fn CoInitializeEx(reserved:*const c_void,flags:u32)->i32;fn CoUninitialize();}
unsafe fn pick_files(owner:HWND,mode:usize)->Vec<Action>{
    if mode==M_FOLDER||mode==M_ADDFOLDER{
        let mut buffer=[0u16;260];let mut bi:BROWSEINFOW=unsafe{zeroed()};let title=wide(&tr("Open Folder"));
        bi.hwndOwner=owner;bi.pszDisplayName=buffer.as_mut_ptr();bi.lpszTitle=title.as_ptr();bi.ulFlags=BIF_RETURNONLYFSDIRS|BIF_NEWDIALOGSTYLE;
        let pidl=unsafe{SHBrowseForFolderW(&bi)};if pidl.is_null(){return Vec::new();}
        let mut path=vec![0u16;32768];let ok=unsafe{SHGetPathFromIDListEx(pidl,path.as_mut_ptr(),path.len()as u32,0)};unsafe{CoTaskMemFree(pidl.cast());}
        if ok==0{return Vec::new();}let end=path.iter().position(|&n|n==0).unwrap_or(0);
        return vec![Action::Open(vec![String::from_utf16_lossy(&path[..end])],mode==M_ADDFOLDER)];
    }
    let mut buffer=vec![0u16;65536];let mut ofn:OPENFILENAMEW=unsafe{zeroed()};
    let filter:Vec<u16>="Media files\0*.mp4;*.mkv;*.webm;*.avi;*.mov;*.mp3;*.flac;*.m3u;*.m3u8;*.srt;*.ass;*.ssa;*.vtt\0All files\0*.*\0\0".encode_utf16().collect();
    ofn.lStructSize=size_of::<OPENFILENAMEW>()as u32;ofn.hwndOwner=owner;ofn.lpstrFilter=filter.as_ptr();ofn.lpstrFile=buffer.as_mut_ptr();ofn.nMaxFile=buffer.len()as u32;
    ofn.Flags=OFN_FILEMUSTEXIST|OFN_PATHMUSTEXIST|OFN_EXPLORER|OFN_NOCHANGEDIR|OFN_ALLOWMULTISELECT;
    if unsafe{GetOpenFileNameW(&mut ofn)}==0{return Vec::new();}
    let mut strings=Vec::new();let mut start=0;for i in 0..buffer.len(){if buffer[i]==0{if i==start{break;}strings.push(String::from_utf16_lossy(&buffer[start..i]));start=i+1;}}
    let paths:Vec<String>=if strings.len()>1{strings[1..].iter().map(|p|PathBuf::from(&strings[0]).join(p).to_string_lossy().into_owned()).collect()}else{strings};
    if mode==M_SUB||mode==M_AUDIO{paths.into_iter().map(|p|Action::Command(vec![if mode==M_SUB{"sub-add".into()}else{"audio-add".into()},p,"select".into()])).collect()}
    else{vec![Action::Open(paths,mode==M_ADD)]}
}
// Called only after DispatchMessage returns and App's mutable borrow is released.
unsafe fn dispatch_modal(owner:&RefCell<App>){
    let request={let mut a=owner.borrow_mut();if a.modal_active||a.closing{return;}let Some(request)=a.pending_modal.pop_front()else{return;};a.modal_active=true;a.menu_open=true;request};
    let(hwnd,snapshot)={let a=owner.borrow();(a.hwnd,a.profile.as_ref().zip(a.player.as_ref()).map(|(p,player)|Snapshot{properties:a.properties.clone(),config_dir:p.directory.clone(),settings:p.settings.clone(),player:player.clone()}))};
    let auto_resize_before=owner.borrow().boolean("auto-window-resize");
    let actions=match request{
        PendingModal::Dialog(kind)=>snapshot.map(|s|unsafe{dialogs::show(hwnd,kind,&s)}).unwrap_or_default(),
        PendingModal::Files(mode)=>unsafe{pick_files(hwnd,mode)},
        PendingModal::Popup{items,at}=>{
            let mut entries=Vec::with_capacity(items.len());
            for(id,text)in items{let(shortcut,selected,enabled)={let a=owner.borrow();let checked=match id{2000=>a.value("sid")==false||a.value("sid")=="no",2001..=2999=>a.value("sid").as_u64()==Some((id-2001)as u64),3000=>a.value("aid")==false||a.value("aid")=="no",3001..=3999=>a.value("aid").as_u64()==Some((id-3001)as u64),4000=>a.value("vid")==false||a.value("vid")=="no",4001..=4999=>a.value("vid").as_u64()==Some((id-4001)as u64),5000..=5999=>a.value("chapter").as_u64()==Some((id-5000)as u64),6000..=6999=>{let editions=a.value("edition-list");let id=editions.as_array().and_then(|v|v.get(id-6000)).map(|e|e["id"].as_u64().unwrap_or((id-6000)as u64));id.is_some()&&a.value("current-edition").as_u64()==id},_=>false};let enabled=if id==PREV||id==NEXT{(unsafe{IsWindowEnabled(a.item(id))})!=0}else{true};let shortcut=match id{M_OPEN=>"Ctrl+O",M_FOLDER=>"Ctrl+F",M_URL=>"Ctrl+U",M_ADD=>"Ctrl+Shift+O",M_ADDFOLDER=>"Ctrl+Shift+I",M_ADDURL=>"Ctrl+Shift+U",M_PREF=>"Ctrl+,",M_HISTORY=>"Ctrl+H",PLAYLIST=>"Ctrl+P",M_NEW=>"Ctrl+N",_=>""};(shortcut,checked,enabled)};
                entries.push(crate::menu::Item{id,label:tr(&text).replace('&',"&&"),shortcut:shortcut.into(),checked:selected,enabled});
            }
            let rtl=owner.borrow().rtl;let mut rect:RECT=unsafe{zeroed()};unsafe{GetWindowRect(at,&mut rect);}
            let id=match crate::menu::Popup::new(hwnd,entries){Ok(menu)=>unsafe{menu.track(if rtl{rect.right}else{rect.left},rect.bottom,rtl)},Err(error)=>{owner.borrow_mut().notify(&error);0}};
            if id!=0{let mut a=owner.borrow_mut();if !a.closing{unsafe{a.action(id);}}}Vec::new()
        }
    };
    let mut a=owner.borrow_mut();a.modal_active=false;a.menu_open=false;
    if !a.closing{for action in actions{a.apply_action(action);}if auto_resize_before!=a.boolean("auto-window-resize"){a.video_size=None;unsafe{a.resize_for_video();}}}
    a.last_motion=Instant::now();if !a.closing{unsafe{a.layout();}}if !a.pending_modal.is_empty(){unsafe{PostMessageW(hwnd,WM_APP+3,0,0);}}
}
unsafe extern "system" fn control_proc(h:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_:usize,data:usize)->LRESULT{if (msg==WM_SYSKEYDOWN||msg==WM_SYSKEYUP)&&wp==VK_F4 as usize{return unsafe{DefSubclassProc(h,msg,wp,lp)};}if msg==WM_KILLFOCUS{unsafe{PostMessageW(GetAncestor(h,GA_ROOTOWNER),WM_APP+4,0,0);}}let owner=unsafe{&*(data as *const RefCell<App>)};let Ok(mut app)=owner.try_borrow_mut()else{return unsafe{DefSubclassProc(h,msg,wp,lp)}};
if msg==WM_GETDLGCODE&&h==app.item(VOLUME_SLIDER){drop(app);return unsafe{DefSubclassProc(h,msg,wp,lp)}|DLGC_WANTARROWS as isize;}
if msg==WM_PAINT&&[TITLE,STATUS,BRAND_TITLE,VOLUME_TEXT,FEEDBACK_TEXT,HOVER_TEXT].iter().any(|id|h==app.item(*id)){
    let mut ps:PAINTSTRUCT=unsafe{zeroed()};let dc=unsafe{BeginPaint(h,&mut ps)};let mut rect:RECT=unsafe{zeroed()};unsafe{GetClientRect(h,&mut rect);}let id=unsafe{GetDlgCtrlID(h)}as usize;
    let surface=if id==TITLE{Surface::Header}else if [STATUS,BRAND_TITLE].contains(&id){Surface::Start}else{Surface::Dialog};
    let count=unsafe{GetWindowTextLengthW(h)}.max(0)as usize;let mut text=vec![0u16;count+1];unsafe{GetWindowTextW(h,text.as_mut_ptr(),text.len()as i32);}
    if let Some(painter)=&mut app.painter{unsafe{painter.background(h,dc,&rect,surface);painter.text(h,dc,&rect,&String::from_utf16_lossy(&text[..count]),if id==BRAND_TITLE{24}else{14},id==BRAND_TITLE||id==TITLE,true,0xffe5e5e5);}}
    unsafe{EndPaint(h,&ps);}return 0;
}
if msg==WM_LBUTTONDOWN&&h==app.host{unsafe{SetFocus(h);}}
if h==app.host{match msg{WM_MOUSEACTIVATE=>{let active=unsafe{GetForegroundWindow()};app.focus_click=active!=app.hwnd&&active!=app.header&&active!=app.overlay;drop(app);return unsafe{DefSubclassProc(h,msg,wp,lp)};},WM_LBUTTONDOWN=>{app.left_click_setting=app.profile.as_ref().map(|p|p.settings.int("left-click")).unwrap_or(2);app.last_motion=Instant::now();return 0},WM_LBUTTONUP=>{if app.suppress_click_up{app.suppress_click_up=false;return 0;}let bypass=app.left_click_setting==2;let focus_only=app.left_click_setting==1&&app.focus_click;app.focus_click=false;if !focus_only{if bypass{app.command(&["keypress","MBTN_LEFT"]);}else{app.click_due=Some(Instant::now()+Duration::from_millis(unsafe{GetDoubleClickTime()}as u64));}}return 0},WM_LBUTTONDBLCLK=>{app.click_due=None;app.focus_click=false;app.suppress_click_up=true;app.command(&["keypress","MBTN_LEFT_DBL"]);return 0},WM_RBUTTONUP=>{let n=app.profile.as_ref().map(|p|p.settings.int("right-click")).unwrap_or(0);if n==0{app.toggle_pause();}else if n==1{unsafe{app.popup(&[(PLAY,"Play/Pause".into()),(PREV,"Previous".into()),(NEXT,"Next".into()),(0,String::new()),(M_OPEN,"Open Files".into()),(M_FOLDER,"Open Folder".into()),(M_URL,"Open URL".into()),(0,String::new()),(M_PREF,"Preferences".into()),(M_HISTORY,"Watch History".into()),(PLAYLIST,"Playlist".into())],h);}}return 0},WM_MBUTTONUP=>{app.command(&["keypress","MBTN_MID"]);return 0},WM_XBUTTONUP=>{app.command(&["keypress",if (wp>>16)&0xffff==1{"MBTN_BACK"}else{"MBTN_FORWARD"}]);return 1},WM_MOUSEHWHEEL=>{app.command(&["keypress",if(wp>>16)as u16 as i16>0{"WHEEL_RIGHT"}else{"WHEEL_LEFT"}]);return 0},WM_MOUSEWHEEL=>{let ctrl=unsafe{GetKeyState(VK_CONTROL as i32)}<0;let shift=unsafe{GetKeyState(VK_SHIFT as i32)}<0;let key=format!("{}{}{}",if ctrl{"Ctrl+"}else{""},if shift{"Shift+"}else{""},if(wp>>16)as u16 as i16>0{"WHEEL_UP"}else{"WHEEL_DOWN"});app.command(&["keypress",&key]);return 0},_=>{}}}
if msg==WM_KEYDOWN||msg==WM_KEYUP||msg==WM_SYSKEYDOWN||msg==WM_SYSKEYUP{
    let key=wp as u16;let down=msg==WM_KEYDOWN||msg==WM_SYSKEYDOWN;let class=unsafe{control_class(h)};
    if key==VK_TAB{if down{unsafe{app.navigate_tab(GetKeyState(VK_SHIFT as i32)<0);}}return 0;}
    if key==VK_ESCAPE&&unsafe{IsWindowVisible(app.volume_popup)}!=0{if down{unsafe{app.toggle_volume();}}return 0;}
    if h==app.host||shortcut_key(wp){unsafe{PostMessageW(app.hwnd,WM_APP+1,wp,if down{0}else{1});}return 0;}
    // Standard controls retain Space/Enter, trackbar arrows/Home/End/Page keys,
    // Alt mnemonics and dialog navigation. Only app shortcuts bypass them.
    if class=="Button"&&key==VK_RETURN{if down&&lp&(1<<30)==0{let id=unsafe{GetDlgCtrlID(h)}as usize;unsafe{PostMessageW(app.hwnd,WM_COMMAND,id,h as isize);}}return 0;}
    drop(app);return unsafe{DefSubclassProc(h,msg,wp,lp)};
}
if matches!(msg,WM_SETFOCUS|WM_KILLFOCUS|WM_MOUSEMOVE|WM_MOUSELEAVE){unsafe{InvalidateRect(h,null(),0);}}
let parent=unsafe{GetParent(h)};
if msg==WM_KILLFOCUS&&parent==app.volume_popup{
    let target=wp as HWND;if target!=app.item(VOLUME_SLIDER)&&target!=app.item(MUTE){unsafe{ShowWindow(app.volume_popup,SW_HIDE);}}
}
if msg==WM_LBUTTONDOWN&&h!=app.item(VOLUME)&&parent!=app.volume_popup{unsafe{ShowWindow(app.volume_popup,SW_HIDE);}}
if h==app.item(SEEK)&&msg==WM_LBUTTONDOWN{app.dragging=true;app.resume_after_seek=!app.desired_pause.unwrap_or(app.paused);app.pause_to(true);}drop(app);let result=unsafe{DefSubclassProc(h,msg,wp,lp)};let Ok(mut app)=owner.try_borrow_mut()else{return result};if h==app.item(SEEK)&&(msg==WM_LBUTTONUP||msg==WM_CAPTURECHANGED)&&app.dragging{let value=unsafe{SendMessageW(h,TBM_GETPOS,0,0)}as f64;app.command(&["seek",&(value/SEEK_RANGE as f64*app.duration).to_string(),"absolute+exact"]);app.dragging=false;let restore=!app.resume_after_seek;app.pause_to(restore);}result}
unsafe extern "system" fn window_proc(h:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{if let Some(result)=unsafe{crate::menu::handle_message(msg,wp,lp)}{return result;}if msg==WM_NCCALCSIZE&&wp!=0&&unsafe{control_class(h)}=="CineNativeMain"{return 0;}if msg==WM_ACTIVATEAPP&&wp==0{unsafe{PostMessageW(h,WM_APP+4,0,0);}}if msg==WM_NCCREATE{let cs=unsafe{&*(lp as *const CREATESTRUCTW)};unsafe{SetWindowLongPtrW(h,GWLP_USERDATA,cs.lpCreateParams as isize);}}let p=unsafe{GetWindowLongPtrW(h,GWLP_USERDATA)}as *const RefCell<App>;if p.is_null(){return unsafe{DefWindowProcW(h,msg,wp,lp)}}let owner=unsafe{&*p};let Ok(mut app)=owner.try_borrow_mut()else{if msg==WM_CLOSE{unsafe{PostMessageW(h,WM_CLOSE,0,0);}return 0;}if msg==WM_SIZE||msg==WM_MOVE{unsafe{PostMessageW(h,WM_APP+2,0,0);}return 0;}return unsafe{DefWindowProcW(h,msg,wp,lp)}};let main=h==app.hwnd;
match msg{WM_COPYDATA if main=>{if app.closing{return 0;}if let Some(paths)=unsafe{crate::instance::receive(lp)}{app.open_files(paths,false);1}else{0}},WM_NCCALCSIZE if main&&wp!=0=>0,WM_NCHITTEST if main=>{drop(app);let result=unsafe{DefWindowProcW(h,msg,wp,lp)};if result!=HTCLIENT as isize{return result;}let a=owner.borrow();let mut r:RECT=unsafe{zeroed()};unsafe{GetWindowRect(h,&mut r);}let x=lp as u16 as i16 as i32;let y=(lp>>16)as u16 as i16 as i32;let edge=8;if !a.fullscreen&&unsafe{IsZoomed(h)}==0{let l=x<r.left+edge;let rr=x>=r.right-edge;let t=y<r.top+edge;let b=y>=r.bottom-edge;return match(l,rr,t,b){(true,_,true,_)=>HTTOPLEFT as isize,(_,true,true,_)=>HTTOPRIGHT as isize,(true,_,_,true)=>HTBOTTOMLEFT as isize,(_,true,_,true)=>HTBOTTOMRIGHT as isize,(true,_,_,_)=>HTLEFT as isize,(_,true,_,_)=>HTRIGHT as isize,(_,_,true,_)=>HTTOP as isize,(_,_,_,true)=>HTBOTTOM as isize,_=>HTCLIENT as isize};}HTCLIENT as isize},WM_CLOSE=>{app.begin_close();0},WM_DESTROY if main=>{unsafe{PostQuitMessage(app.exit_code);}0},WM_ERASEBKGND=>1,WM_CTLCOLORSTATIC|WM_CTLCOLORBTN=>{let popup=unsafe{GetParent(lp as HWND)};let dialog=popup==app.volume_popup||popup==app.feedback||popup==app.hover_window;unsafe{SetTextColor(wp as HDC,0x00e5e5e5);SetBkColor(wp as HDC,if dialog{0x001b1919}else{0x00060505});SetBkMode(wp as HDC,TRANSPARENT as i32);}(unsafe{GetStockObject(NULL_BRUSH)})as isize},WM_DRAWITEM=>{let draw=unsafe{&*(lp as *const DRAWITEMSTRUCT)};let icon=app.icon(draw.CtlID as usize);let active=match draw.CtlID as usize{VOLUME=>(unsafe{IsWindowVisible(app.volume_popup)})!=0,MUTE=>app.value("mute")==true,AB=>app.value("ab-loop-a").as_f64().is_some_and(|n|n>=0.),LOOP=>app.value("loop-file")=="inf"||app.value("loop-playlist")=="inf",SHUFFLE=>app.value("cine-shuffled")==true,_=>false};if let Some(p)=&mut app.painter{if draw.CtlID as usize==BRAND{unsafe{p.image(draw.hDC,&draw.rcItem,"app");}}else if draw.CtlID as usize==FEEDBACK_ICON{unsafe{p.background(draw.hwndItem,draw.hDC,&draw.rcItem,Surface::Dialog);p.image(draw.hDC,&draw.rcItem,"cine-audio-x-generic-symbolic");}}else{unsafe{p.button(draw,icon,active);}}}1},WM_NOTIFY=>{let header=unsafe{&*(lp as *const NMHDR)};if header.code==NM_CUSTOMDRAW&&(header.hwndFrom==app.item(SEEK)||header.hwndFrom==app.item(VOLUME_SLIDER)){if let Some(p)=&mut app.painter{if let Some(result)=unsafe{p.slider(lp as *mut NMCUSTOMDRAW)}{return result;}}}drop(app);unsafe{DefWindowProcW(h,msg,wp,lp)}},WM_PAINT=>{let mut ps:PAINTSTRUCT=unsafe{zeroed()};let dc=unsafe{BeginPaint(h,&mut ps)};let mut r:RECT=unsafe{zeroed()};unsafe{GetClientRect(h,&mut r);}let surface=if main{Surface::Start}else if h==app.header{Surface::Header}else if h==app.overlay{Surface::Controls}else{Surface::Dialog};if let Some(p)=&mut app.painter{unsafe{p.background(h,dc,&r,surface);}}unsafe{EndPaint(h,&ps);}0},WM_MOVE if main=>{if !app.host.is_null()&&unsafe{IsIconic(h)}==0{unsafe{app.relocate_surfaces();}}0},WM_SIZE if main=>{if unsafe{IsIconic(h)}!=0{app.overlay_visible=false;if let Some(scrim)=&app.scrim{unsafe{scrim.show(false);}}unsafe{ShowWindow(app.header,SW_HIDE);ShowWindow(app.overlay,SW_HIDE);ShowWindow(app.volume_popup,SW_HIDE);ShowWindow(app.feedback,SW_HIDE);ShowWindow(app.hover_window,SW_HIDE);}}else if !app.host.is_null(){if !app.overlay_visible{app.last_motion=Instant::now();}app.overlay_visible=true;unsafe{app.layout();ShowWindow(app.header,SW_SHOWNOACTIVATE);}}0},WM_DPICHANGED if main=>{let r=unsafe{&*(lp as *const RECT)};unsafe{SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);app.layout();}0},WM_GETMINMAXINFO if main=>{let m=unsafe{&mut*(lp as *mut MINMAXINFO)};let dpi=unsafe{GetDpiForWindow(h)}.max(96)as i32;m.ptMinTrackSize=POINT{x:332*dpi/96,y:187*dpi/96};0},WM_TIMER if main&&wp==TIMER=>{unsafe{app.tick();}0},WM_ACTIVATE if h==app.volume_popup&&(wp&0xffff)==WA_INACTIVE as usize=>{unsafe{ShowWindow(h,SW_HIDE);InvalidateRect(app.item(VOLUME),null(),0);}0},WM_KEYDOWN|WM_KEYUP=>{unsafe{app.key(wp,msg==WM_KEYDOWN,lp&(1<<30)!=0);}0},WM_KILLFOCUS=>{app.release_space(false);drop(app);unsafe{DefWindowProcW(h,msg,wp,lp)}},WM_LBUTTONDOWN if h==app.header=>{unsafe{ShowWindow(app.volume_popup,SW_HIDE);}let owner=app.hwnd;drop(app);unsafe{ReleaseCapture();SendMessageW(owner,WM_NCLBUTTONDOWN,HTCAPTION as usize,0);}0},WM_LBUTTONDBLCLK if h==app.header=>{unsafe{app.action(MAX);}0},x if x==WM_APP+1=>{unsafe{app.key(wp,lp==0,false);}0},x if x==WM_APP+2=>{if main&&!app.host.is_null(){unsafe{app.layout();}}0},x if x==WM_APP+3=>0,x if x==WM_APP+4=>{app.release_space(false);0},WM_MOUSEACTIVATE if main=>{let active=unsafe{GetForegroundWindow()};app.focus_click=active!=app.hwnd&&active!=app.header&&active!=app.overlay;drop(app);unsafe{DefWindowProcW(h,msg,wp,lp)}},WM_COMMAND=>{unsafe{app.action(wp&0xffff);}0},WM_HSCROLL=>{if lp as HWND==app.item(VOLUME_SLIDER){let volume=unsafe{SendMessageW(lp as HWND,TBM_GETPOS,0,0)}.clamp(0,130);app.volume=volume as f64;app.set("volume",&volume.to_string());unsafe{SetWindowTextW(app.item(VOLUME_TEXT),wide(&format!("{volume}%")).as_ptr());InvalidateRect(app.item(VOLUME),null(),0);}}else if lp as HWND==app.item(SEEK)&&!app.dragging{let pos=unsafe{SendMessageW(lp as HWND,TBM_GETPOS,0,0)}as f64;app.command(&["seek",&(pos/SEEK_RANGE as f64*app.duration).to_string(),"absolute+exact"]);}0},WM_DROPFILES if main=>{let drop=wp as HDROP;let count=unsafe{DragQueryFileW(drop,u32::MAX,null_mut(),0)};let mut paths=Vec::new();for i in 0..count{let n=unsafe{DragQueryFileW(drop,i,null_mut(),0)};let mut b=vec![0u16;n as usize+1];unsafe{DragQueryFileW(drop,i,b.as_mut_ptr(),n+1);}paths.push(String::from_utf16_lossy(&b[..n as usize]));}unsafe{DragFinish(drop);}if paths.len()==1&&PathBuf::from(&paths[0]).extension().is_some_and(|e|["srt","ass","ssa","vtt","sub"].contains(&e.to_string_lossy().to_lowercase().as_str())){app.command(&["sub-add",&paths[0],"select"]);}else{app.open_files(paths,false);}0},_=>{drop(app);unsafe{DefWindowProcW(h,msg,wp,lp)}}}}
unsafe fn drain_before_exit(owner:&RefCell<App>){
    // Even WM_QUIT/GetMessage failure must not drop the host while mpv owns it.
    owner.borrow_mut().begin_close();
    while unsafe{IsWindow(owner.borrow().hwnd)}!=0{
        let mut msg:MSG=unsafe{zeroed()};
        for _ in 0..128{if unsafe{PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)}==0{break;}if msg.message!=WM_QUIT{unsafe{TranslateMessage(&msg);DispatchMessageW(&msg);}}}
        unsafe{owner.borrow_mut().tick();}
        if unsafe{IsWindow(owner.borrow().hwnd)}!=0{std::thread::sleep(Duration::from_millis(10));}
    }
}
pub fn run()->i32{let args=match args(){Ok(a)=>a,Err(e)=>{unsafe{MessageBoxW(null_mut(),wide(&e).as_ptr(),wide("Cine").as_ptr(),MB_ICONERROR);}return 1}};if !args.isolated&&!args.new_window&&!args.smoke&&!args.media.is_empty(){if let Ok(exe)=std::env::current_exe(){if let Some(root)=exe.parent(){std::env::set_var("GSETTINGS_SCHEMA_DIR",root.join("share/glib-2.0/schemas"));}}let directory=args.profile.clone().unwrap_or_else(||glib::user_config_dir().join("cine"));if let Ok(profile)=Profile::open(Some(directory.clone()),false){if !profile.settings.boolean("open-new-windows")&&unsafe{crate::instance::forward(crate::instance::token(&directory),&args.media)}{return 0;}}}let _com=match unsafe{ComApartment::initialize()}{Ok(apartment)=>apartment,Err(error)=>{log(&args.log,&error);return 1;}};let app=Box::new(RefCell::new(App::new(args)));let owner:*const RefCell<App>=&*app;app.borrow_mut().owner=owner;unsafe{SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);let init=INITCOMMONCONTROLSEX{dwSize:size_of::<INITCOMMONCONTROLSEX>()as u32,dwICC:ICC_BAR_CLASSES|ICC_STANDARD_CLASSES|ICC_LISTVIEW_CLASSES};InitCommonControlsEx(&init);let instance=GetModuleHandleW(null());for name in["CineNativeMain","CineNativeControls"]{let n=wide(name);let class=WNDCLASSEXW{cbSize:size_of::<WNDCLASSEXW>()as u32,style:CS_DBLCLKS,lpfnWndProc:Some(window_proc),hInstance:instance,hCursor:LoadCursorW(null_mut(),IDC_ARROW),hbrBackground:GetStockObject(BLACK_BRUSH)as HBRUSH,lpszClassName:n.as_ptr(),..zeroed()};if RegisterClassExW(&class)==0{return 1;}}let dpi=GetDpiForSystem().max(96)as i32;let hwnd=CreateWindowExW(0,wide("CineNativeMain").as_ptr(),wide("Cine").as_ptr(),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,CW_USEDEFAULT,CW_USEDEFAULT,800*dpi/96,600*dpi/96,null_mut(),null_mut(),instance,owner.cast());if hwnd.is_null(){return 1;}app.borrow_mut().hwnd=hwnd;let initialized=app.borrow_mut().initialize();if let Err(e)=initialized{log(&app.borrow().args.log,&format!("ERROR startup: {e}"));if !app.borrow().args.smoke{MessageBoxW(hwnd,wide(&e).as_ptr(),wide("Cine").as_ptr(),MB_ICONERROR);}app.borrow_mut().exit_code=1;drain_before_exit(&app);return 1;}SetWindowPos(hwnd,null_mut(),0,0,0,0,SWP_FRAMECHANGED|SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE);let show=if app.borrow().boolean("is-maximized"){SW_MAXIMIZE}else{SW_SHOW};ShowWindow(hwnd,show);UpdateWindow(hwnd);let mut msg:MSG=zeroed();loop{let rc=GetMessageW(&mut msg,null_mut(),0,0);if rc==0{let incomplete=!app.borrow().worker_closed;if incomplete{app.borrow_mut().exit_code=msg.wParam as i32;}break;}if rc<0{app.borrow_mut().exit_code=1;break;}while glib::MainContext::default().pending(){glib::MainContext::default().iteration(false);}let volume=app.borrow().volume_popup;let(overlay,header,seek)={let a=app.borrow();(a.overlay,a.header,a.item(SEEK))};if msg.message==WM_KEYDOWN||msg.message==WM_KEYUP{
    let key=msg.wParam as u16;let control=control_class(msg.hwnd);let main_or_video={let a=app.borrow();msg.hwnd==a.hwnd||msg.hwnd==a.host};
    let managed=main_or_video||msg.hwnd==overlay||msg.hwnd==header||msg.hwnd==volume||app.borrow().controls.iter().any(|(_,h)|*h==msg.hwnd);
    if managed&&key==VK_TAB{if msg.message==WM_KEYDOWN{app.borrow().navigate_tab(GetKeyState(VK_SHIFT as i32)<0);}dispatch_modal(&app);continue;}
    let escape_volume=key==VK_ESCAPE&&IsWindowVisible(volume)!=0;
    if managed&&(shortcut_key(msg.wParam)||escape_volume||(main_or_video&&key!=VK_TAB)){
        app.borrow_mut().key(msg.wParam,msg.message==WM_KEYDOWN,msg.lParam&(1<<30)!=0);dispatch_modal(&app);continue;
    }
    if managed&&control=="Button"&&key==VK_RETURN{
        if msg.message==WM_KEYDOWN&&msg.lParam&(1<<30)==0{let id=GetDlgCtrlID(msg.hwnd)as usize;app.borrow_mut().action(id);}dispatch_modal(&app);continue;
    }
}
let _=seek;
// Only ask the dialog manager about the focused popup. Passing every popup
// unconditionally steals Tab/Space from controls in a different surface.
let focus=GetFocus();let container=if focus==volume||IsChild(volume,focus)!=0{volume}else if focus==overlay||IsChild(overlay,focus)!=0{overlay}else if focus==header||IsChild(header,focus)!=0{header}else{hwnd};
if IsDialogMessageW(container,&msg)==0{TranslateMessage(&msg);DispatchMessageW(&msg);}unsafe{dispatch_modal(&app);}}drain_before_exit(&app);}let code=app.borrow().exit_code;code}
