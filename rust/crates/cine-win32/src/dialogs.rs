//! Native modal dialogs. Playback changes are sent live through `Snapshot.player`;
//! persistence actions are returned to the caller, in order, after closing.
//! Call `update(&properties)` when the owner's mpv event pump receives properties
//! to keep an open playlist current. Never hold the owner's RefCell borrow while
//! calling `show`: this function dispatches messages for the entire UI thread.
use std::{cell::RefCell, collections::{BTreeMap, HashMap, VecDeque}, ffi::c_void, mem::{size_of, zeroed}, path::PathBuf, ptr::{null, null_mut}, rc::Rc, sync::mpsc};
use gio::prelude::*;
use serde_json::{json, Value};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::{Controls::{*, Dialogs::*}, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*}};
use crate::i18n::tr;
use crate::paint::Painter;
mod visual;
mod color;
use visual::dispatch_event;

#[derive(Clone, Copy, Debug)]
pub enum Kind { Playlist, History, Preferences, Options, Url { append: bool }, Shortcuts, About }
impl Kind {
    fn title(self)->&'static str {match self {Self::Playlist=>"Playlist",Self::History=>"Watch History",Self::Preferences=>"Preferences",Self::Options=>"Options",Self::Url{append:true}=>"Add URL",Self::Url{append:false}=>"Open URL",Self::Shortcuts=>"Keyboard Shortcuts",Self::About=>"About Cine"}}
    fn background(self)->u32 {if matches!(self,Self::Options){FIELD_BG}else{BG}}
}
#[derive(Clone)]
pub struct Snapshot {
    pub properties: HashMap<String, Value>,
    pub config_dir: PathBuf,
    pub settings: gio::Settings,
    pub player: cine_mpv::Player,
}
#[derive(Debug)]
pub enum Action {
    Command(Vec<String>), Set(String, String), Setting(String, Value),
    Open(Vec<String>, bool), SavePlaylist(PathBuf), RemoveHistory(String, f64),
    ClearHistory, OpenLocation(String),
}
const CLASS: &str = "Cine.Native.Dialogs.v1";
const BG: u32 = 0x00060505; // COLORREF: #050506
const FG: u32 = 0x00e5e5e5;
const CARD: u32 = 0x002b2929; // rgba(60,60,62,.66) over #050506
const FIELD_BG: u32 = 0x001b1919;
const WAKE: u32 = WM_APP + 41;
const LIST: usize = 100;
const HEADER_ADD: usize = 90;
const HEADER_SEARCH: usize = 91;
const EMPTY: usize = 92;
const HEADER_SURFACE: usize = 93;
// winuser.h static control style, absent from windows-sys 0.61 exports.
const SS_OWNERDRAW: u32 = 0x0000000d;
const FIELD_LABEL: usize = 6000;
const FIELD_HELP: usize = 7000;
const SEARCH: usize = 101;
const STATUS: usize = 102;
const PLAY: usize = 110;
const REMOVE: usize = 111;
const UP: usize = 112;
const DOWN: usize = 113;
const EXPORT: usize = 114;
const LOCATION: usize = 115;
const LOAD_ALL: usize = 116;
const CLEAR: usize = 117;
const ADD_FILES: usize = 118;
const ADD_URL: usize = 119;
const ADD_FOLDER: usize = 120;
const RESET_ALL: usize = 121;
const CONFIG: usize = 122;
const WEBSITE: usize = 123;
const URL: usize = 124;
const ACCEPT: usize = 1;
const CLOSE: usize = 2;
const FIRST_FIELD: usize = 1000;
const RESET_FIELD: usize = 2000;
const MINUS_FIELD: usize = 3000;
const PLUS_FIELD: usize = 4000;
const PICK_FIELD: usize = 5000;
const RATIOS: [&str; 10] = ["Original", "16:9", "4:3", "1:1", "16:10", "2.00:1", "2.21:1", "2.35:1", "2.39:1", "5:4"];
const RATIO_VALUES: [f64; 10] = [-1.0,16.0/9.0,4.0/3.0,1.0,1.6,2.0,2.21,2.35,2.39,1.25];
thread_local! { static ACTIVE: RefCell<Vec<*const RefCell<Dialog>>> = const { RefCell::new(Vec::new()) }; }

/// Forward the latest owner properties while a modal dialog is open. Call only
/// on the UI thread. This copies values and queues work, never reenters Win32.
pub fn update(properties: &HashMap<String, Value>) {
    ACTIVE.with(|active| unsafe {
        for pointer in active.borrow().iter() {
            if let Some(cell) = pointer.as_ref() {
                if let Ok(mut d) = cell.try_borrow_mut() {
                    let changed = d.snapshot.properties.get("playlist") != properties.get("playlist") || d.snapshot.properties.get("playlist-pos") != properties.get("playlist-pos");
                    d.snapshot.properties = properties.clone();
                    if changed { d.events.borrow_mut().push_back(Event::Refresh); }
                }
            }
        }
    });
}
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
fn normalize_url_input(text: &str, protocols: Option<&Value>) -> Option<String> {
    let text = text.trim();
    if text.is_empty() { return None; }
    let bytes = text.as_bytes();
    let windows_absolute = text.starts_with(r"\\") ||
        (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/'));
    let supported = text.split_once(':').is_some_and(|(scheme, _)| {
        protocols.and_then(Value::as_array).is_some_and(|list| list.iter().any(|p| p.as_str().is_some_and(|p| p.eq_ignore_ascii_case(scheme)))) ||
            matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "file")
    });
    Some(if windows_absolute || PathBuf::from(text).exists() || supported { text.into() } else { format!("https://{text}") })
}
fn numeric(v: &Value, default: f64) -> f64 { v.as_f64().or_else(|| v.as_str().and_then(|s|s.parse().ok())).filter(|n|n.is_finite()).unwrap_or(default) }
fn normalized(s: &str) -> String { glib::normalize(s, glib::NormalizeMode::All).chars().filter(|c| !matches!(*c as u32, 0x0300..=0x036f|0x1ab0..=0x1aff|0x1dc0..=0x1dff)).flat_map(char::to_lowercase).collect() }
#[derive(Clone)]
enum FieldType { Bool, Number { min:f64, max:f64, step:f64 }, Text, Choice(Vec<String>), Color, Font }
#[derive(Clone)]
struct Field { key: &'static str, kind: FieldType, setting: bool, default: Value, value: Value }
struct Control { hwnd: HWND, id:usize, x:i32, y:i32, w:i32, h:i32, stretch:bool, bottom:bool }
enum Event { Command(usize,u16), Resize, Scroll(u16), Wheel(i16), Refresh, Tick, Close, Drop(HDROP), UrlDialog, Pointer(u32,i32,i32), Context(i32,i32), AddMenu }
#[derive(Clone)]
struct DragRow { id:Option<i64>, path:String, index:usize, x:i32, y:i32, target:usize, active:bool, moved:bool, remove:bool }
struct PlaylistRow { index:usize, id:Option<i64>, path:String, title:String, playing:bool }
struct Dialog {
    hwnd: HWND, owner: HWND, pointer: *const RefCell<Dialog>, snapshot: Snapshot, kind:Kind,
    brush:HBRUSH, card_brush:HBRUSH, field_brush:HBRUSH, font:HFONT, controls:Vec<Control>, fields:Vec<Field>, actions:Vec<Action>, events:Rc<RefCell<VecDeque<Event>>>,
    scroll:i32, content_height:i32, dpi:i32, playlist:Vec<PlaylistRow>, rows:Vec<Option<usize>>,
    history:Vec<cine_core::HistoryEntry>, history_rx:Option<mpsc::Receiver<Result<Vec<cine_core::HistoryEntry>,String>>>,
    all:bool, closed:bool, ready:bool,
    painter:Option<Painter>, groups:Vec<(i32,i32)>, reflow:Vec<(i32,i32)>, arranged:HashMap<usize,(i32,i32)>, drag:Option<DragRow>, search_open:bool,
}
impl Drop for Dialog { fn drop(&mut self) { unsafe { if !self.font.is_null() {DeleteObject(self.font);} for brush in [self.brush,self.card_brush,self.field_brush] {if !brush.is_null() {DeleteObject(brush);}} } } }
struct OwnerGuard { owner:HWND, enabled:bool, focus:HWND }
impl Drop for OwnerGuard { fn drop(&mut self) { unsafe { if IsWindow(self.owner)!=0 { if self.enabled {EnableWindow(self.owner,1); SetActiveWindow(self.owner);} if IsWindow(self.focus)!=0 {SetFocus(self.focus);} } } } }
struct ActiveGuard;
impl Drop for ActiveGuard { fn drop(&mut self) { ACTIVE.with(|a| {a.borrow_mut().pop();}); } }

/// Show a responsive, owned modal window. Invalid/destroyed owners and failed
/// window creation return no actions. Escape/caption close preserve live edits.
/// The caller must not hold a mutable state borrow across this call.
/// # Safety
/// `owner` must be a window on the calling UI thread or null. All UI and `update`
/// calls must occur on that thread; the snapshot's Player must still be alive.
pub unsafe fn show(owner: HWND, kind: Kind, snapshot: &Snapshot) -> Vec<Action> {
    if !owner.is_null() && IsWindow(owner)==0 {return Vec::new();}
    let instance=GetModuleHandleW(null());
    let class=wide(CLASS);
    let wc=WNDCLASSW { lpfnWndProc:Some(window_proc), hInstance:instance, lpszClassName:class.as_ptr(), hCursor:LoadCursorW(null_mut(),IDC_ARROW), ..zeroed() };
    if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS {return Vec::new();}
    let dpi=if owner.is_null() {96} else {GetDpiForWindow(owner).max(96)} as i32;
    let brush=CreateSolidBrush(kind.background());
    let font=CreateFontW(-(14*dpi+48)/96,0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,OUT_DEFAULT_PRECIS as u32,CLIP_DEFAULT_PRECIS as u32,CLEARTYPE_QUALITY as u32,DEFAULT_PITCH as u32,wide("Segoe UI").as_ptr());
    let mut state=Box::new(RefCell::new(Dialog { hwnd:null_mut(),owner,pointer:null(),snapshot:snapshot.clone(),kind,brush,card_brush:CreateSolidBrush(CARD),field_brush:CreateSolidBrush(FIELD_BG),font,controls:Vec::new(),fields:Vec::new(),actions:Vec::new(),events:Rc::new(RefCell::new(VecDeque::new())),scroll:0,content_height:0,dpi,playlist:Vec::new(),rows:Vec::new(),history:Vec::new(),history_rx:None,all:false,closed:false,ready:false,painter:std::env::current_exe().ok().and_then(|p|p.parent().map(|p|p.to_path_buf())).and_then(|p|Painter::new(&p).ok()),groups:Vec::new(),reflow:Vec::new(),arranged:HashMap::new(),drag:None,search_open:false }));
    let pointer=&*state as *const RefCell<Dialog>;
    state.get_mut().pointer=pointer;
    let title=kind.title();
    let (width,height)=match kind {Kind::Url{..}=>(514,250),Kind::About=>(514,420),Kind::Playlist=>(610,640),Kind::History=>(514,640),Kind::Shortcuts=>(660,640),Kind::Options=>(430,600),Kind::Preferences=>(514,600)};
    let mut area:RECT=zeroed();
    let monitor=MonitorFromWindow(owner,MONITOR_DEFAULTTONEAREST);
    let mut monitor_info:MONITORINFO=zeroed();monitor_info.cbSize=size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor,&mut monitor_info)!=0 {area=monitor_info.rcWork;} else {SystemParametersInfoW(SPI_GETWORKAREA,0,(&mut area as *mut RECT).cast(),0);}
    let mut parent_rect=area;
    if !owner.is_null() {
        let mut client:RECT=zeroed();
        if GetClientRect(owner,&mut client)!=0 && client.right>0 && client.bottom>0 {
            MapWindowPoints(owner,null_mut(),(&mut client as *mut RECT).cast(),2);
            let mut visible:RECT=zeroed();
            if IntersectRect(&mut visible,&client,&area)!=0 {parent_rect=visible;}
        }
    }
    let margin=12*dpi/96;
    let w=(width*dpi/96).min((parent_rect.right-parent_rect.left-2*margin).max(1));
    let h=(height*dpi/96).min((parent_rect.bottom-parent_rect.top-2*margin).max(1));
    let x=(parent_rect.left+(parent_rect.right-parent_rect.left-w)/2).clamp(area.left,(area.right-w).max(area.left));
    let y=(parent_rect.top+(parent_rect.bottom-parent_rect.top-h)/2).clamp(area.top,(area.bottom-h).max(area.top));
    let hwnd=CreateWindowExW(WS_EX_CONTROLPARENT|if crate::i18n::is_rtl(){WS_EX_LAYOUTRTL|WS_EX_RTLREADING}else{0},class.as_ptr(),wide(&tr(title)).as_ptr(),WS_POPUP|WS_SYSMENU|WS_THICKFRAME|WS_CLIPCHILDREN|WS_VSCROLL,x,y,w,h,owner,null_mut(),instance,pointer.cast());
    if hwnd.is_null() {return Vec::new();}
    state.get_mut().hwnd=hwnd;
    SetPropW(hwnd,wide("Cine.Dialog.InitialWidth").as_ptr(),w as usize as HANDLE);
    SetPropW(hwnd,wide("Cine.Dialog.InitialHeight").as_ptr(),h as usize as HANDLE);
    // DWM's immersive dark attribute is available independently of visual styles.
    dark_title(hwnd);
    SetWindowTheme(hwnd,wide("DarkMode_Explorer").as_ptr(),null());
    SetWindowPos(hwnd,null_mut(),0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE|SWP_FRAMECHANGED);
    if let Err(error)=state.get_mut().build() { MessageBoxW(owner,wide(&error).as_ptr(),wide(&tr("Cine")).as_ptr(),MB_OK|MB_ICONERROR); DestroyWindow(hwnd); return Vec::new(); }
    SetPropW(hwnd,wide("Cine.Dialog.Queue").as_ptr(),Rc::as_ptr(&state.get_mut().events) as HANDLE);
    SetPropW(hwnd,wide("Cine.Dialog.Brush").as_ptr(),brush);
    SetPropW(hwnd,wide("Cine.Dialog.CardBrush").as_ptr(),state.get_mut().card_brush);
    SetPropW(hwnd,wide("Cine.Dialog.FieldBrush").as_ptr(),state.get_mut().field_brush);
    state.get_mut().ready=true;
    state.get_mut().events.borrow_mut().clear();
    state.get_mut().layout();
    let _owner_guard=OwnerGuard {owner,enabled:!owner.is_null()&&IsWindowEnabled(owner)!=0,focus:GetFocus()};
    if !owner.is_null() {EnableWindow(owner,0);}
    ACTIVE.with(|a|a.borrow_mut().push(pointer));let _active=ActiveGuard;
    SetTimer(hwnd,1,100,None);
    ShowWindow(hwnd,SW_SHOW);SetForegroundWindow(hwnd);
    let first=if matches!(kind,Kind::Url{..}) {state.borrow().item(URL)} else {GetNextDlgTabItem(hwnd,null_mut(),0)};
    if !first.is_null() {SetFocus(first);}
    let mut quit=None;
    let mut previous_focus=null_mut();
    while IsWindow(hwnd)!=0 && !state.borrow().closed {
        let mut msg:MSG=zeroed();let result=GetMessageW(&mut msg,null_mut(),0,0);
        if result<=0 {if result==0 {quit=Some(msg.wParam as i32);}break;}
        let belongs=msg.hwnd==hwnd || IsChild(hwnd,msg.hwnd)!=0;
            if belongs && msg.message==WM_KEYDOWN && msg.wParam==VK_F as usize && GetKeyState(VK_CONTROL as i32)<0 && matches!(kind,Kind::Playlist){state.borrow().events.borrow_mut().push_back(Event::Command(HEADER_SEARCH,0));}
        else if belongs && msg.message==WM_KEYDOWN && msg.wParam==VK_ESCAPE as usize { let mut d=state.borrow_mut();if !d.cancel_drag() {if d.search_open {d.search_open=false;d.set_text(SEARCH,"");d.layout();}else{d.closed=true;}} }
        else if belongs && msg.message==WM_KEYDOWN && msg.wParam==VK_RETURN as usize && (matches!(kind,Kind::Url{..}) || msg.hwnd==state.borrow().item(LIST)) {
            state.borrow().events.borrow_mut().push_back(Event::Command(if matches!(kind,Kind::Url{..}) {ACCEPT}else{PLAY},0));
        } else if IsDialogMessageW(hwnd,&msg)==0 {TranslateMessage(&msg);DispatchMessageW(&msg);}
        // No borrow survives DispatchMessage/DefWindowProc. Reentrant standard
        // control notifications are queued by window_proc with try_borrow_mut.
        loop {
            let event={let d=state.borrow();let event=d.events.borrow_mut().pop_front();event};
            let Some(event)=event else {break;};
            dispatch_event(&state,event);
        }
        // Keep keyboard navigation visible in the long preferences/options form.
        let focus=GetFocus();
        if focus!=previous_focus && IsChild(hwnd,focus)!=0 {state.borrow_mut().reveal_focus(focus);}
        previous_focus=focus;
        if !owner.is_null()&&IsWindow(owner)==0 {break;}
    }
    if IsWindow(hwnd)!=0 {state.borrow_mut().commit_editable_fields();}
    if IsWindow(hwnd)!=0 {KillTimer(hwnd,1);DestroyWindow(hwnd);}
    if let Some(code)=quit {PostQuitMessage(code);}
    std::mem::take(&mut state.get_mut().actions)
}
#[link(name="dwmapi")]
unsafe extern "system" { fn DwmSetWindowAttribute(hwnd:HWND,attribute:u32,value:*const c_void,size:u32)->i32; }
#[link(name="uxtheme")]
unsafe extern "system" { fn SetWindowTheme(hwnd:HWND,sub_app:*const u16,sub_id:*const u16)->i32; }
unsafe fn dark_title(hwnd:HWND) {let enabled=1i32;DwmSetWindowAttribute(hwnd,20,(&enabled as *const i32).cast(),4);}
unsafe extern "system" fn window_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT {
    if let Some(result)=crate::menu::handle_message(msg,wp,lp){return result;}
    // Frame calculation can reenter during creation/layout while Dialog is borrowed.
    // Retain native side/bottom borders and scrollbar space, but give the caption
    // area to our header. WS_THICKFRAME/WS_SYSMENU retain resizing and Alt+F4.
    if msg==WM_NCCALCSIZE {
        // No mutable reference into NCCALCSIZE_PARAMS survives default handling.
        let top=if wp!=0 {(*(lp as *const NCCALCSIZE_PARAMS)).rgrc[0].top} else {(*(lp as *const RECT)).top};
        let result=DefWindowProcW(hwnd,msg,wp,lp);
        let rect=if wp!=0 {&mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0]} else {&mut *(lp as *mut RECT)};
        rect.top=top;return result;
    }
    if msg==WAKE {return 0;}
    if msg==WM_MEASUREITEM {
        let measure=&mut *(lp as *mut MEASUREITEMSTRUCT);
        if measure.CtlType==ODT_COMBOBOX {measure.itemHeight=(28*GetDpiForWindow(hwnd).max(96)+48)/96;return 1;}
    }
    if msg==WM_NCCREATE {let create=&*(lp as *const CREATESTRUCTW);SetWindowLongPtrW(hwnd,GWLP_USERDATA,create.lpCreateParams as isize);}
    let pointer=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const RefCell<Dialog>;
    if !pointer.is_null() {
        if msg==WM_DRAWITEM {if let Ok(mut d)=(*pointer).try_borrow_mut(){return d.draw_item(&*(lp as *const DRAWITEMSTRUCT));}}
        if msg==WM_PAINT {if let Ok(mut d)=(*pointer).try_borrow_mut(){d.paint_surface();return 0;}}
        if msg==WM_GETMINMAXINFO {let limits=&mut *(lp as *mut MINMAXINFO);let dpi=GetDpiForWindow(hwnd).max(96) as i32;limits.ptMinTrackSize=POINT{x:(352*dpi/96).min((GetPropW(hwnd,wide("Cine.Dialog.InitialWidth").as_ptr()) as i32).max(1)),y:(200*dpi/96).min((GetPropW(hwnd,wide("Cine.Dialog.InitialHeight").as_ptr()) as i32).max(1))};return 0;}
        if msg==WM_NCHITTEST {
            let hit=DefWindowProcW(hwnd,msg,wp,lp);let mut r:RECT=zeroed();GetWindowRect(hwnd,&mut r);
            let x=(lp as u16) as i16 as i32;let y=((lp>>16) as u16) as i16 as i32;let dpi=GetDpiForWindow(hwnd).max(96) as i32;let edge=(6*dpi/96).max(1);
            let l=x<r.left+edge;let right=x>=r.right-edge;let t=y<r.top+edge;let b=y>=r.bottom-edge;
            let resize=match(l,right,t,b){(true,_,true,_)=>HTTOPLEFT,(_,true,true,_)=>HTTOPRIGHT,(true,_,_,true)=>HTBOTTOMLEFT,(_,true,_,true)=>HTBOTTOMRIGHT,(true,_,_,_)=>HTLEFT,(_,true,_,_)=>HTRIGHT,(_,_,true,_)=>HTTOP,(_,_,_,true)=>HTBOTTOM,_=>HTNOWHERE};
            if resize!=HTNOWHERE {return resize as isize;}
            if hit==HTCLIENT as isize {let mut p=POINT{x,y};ScreenToClient(hwnd,&mut p);if p.y<52*dpi/96 {return HTCAPTION as isize;}}return hit;
        }
        if matches!(msg,WM_CTLCOLORSTATIC|WM_CTLCOLOREDIT|WM_CTLCOLORLISTBOX|WM_CTLCOLORBTN|WM_ERASEBKGND) {
            let child=lp as HWND;
            let card=msg==WM_CTLCOLORSTATIC && GetPropW(child,wide("Cine.Dialog.Card").as_ptr()) as usize==1;
            let field=msg==WM_CTLCOLOREDIT || msg==WM_CTLCOLORLISTBOX || GetPropW(child,wide("Cine.Dialog.Field").as_ptr()) as usize==1;
            let color=if field{FIELD_BG}else if card{CARD}else{(*pointer).try_borrow().map(|d|d.kind.background()).unwrap_or(BG)};
            let property=if field{"Cine.Dialog.FieldBrush"}else if card{"Cine.Dialog.CardBrush"}else{"Cine.Dialog.Brush"};
            let brush=GetPropW(hwnd,wide(property).as_ptr()) as HBRUSH;
            if !brush.is_null() {let dc=wp as HDC;if msg==WM_ERASEBKGND {return 1;}let secondary=GetDlgCtrlID(child)>=FIELD_HELP as i32;SetTextColor(dc,if IsWindowEnabled(child)==0{0x009c9c9f}else if secondary{0x00b5b5b8}else{FG});SetBkColor(dc,color);SetBkMode(dc,if field{OPAQUE}else{TRANSPARENT} as i32);return brush as isize;}
        }
        // Sent WM_SETTEXT notifications must update the button before returning
        // to automation/accessibility callers, without borrowing Dialog.
        if msg==WM_COMMAND && wp&0xffff==URL && ((wp>>16)&0xffff)==EN_CHANGE as usize {visual::sync_url_accept(hwnd);}
        if msg==WM_COMMAND && ((wp>>16)&0xffff)==CBN_SELCHANGE as usize && lp!=0 {InvalidateRect(lp as HWND,null(),0);}
        let event=match msg {WM_COMMAND=>Some(Event::Command(wp&0xffff,((wp>>16)&0xffff) as u16)),WM_SIZE=>Some(Event::Resize),WM_VSCROLL=>Some(Event::Scroll((wp&0xffff) as u16)),WM_MOUSEWHEEL=>Some(Event::Wheel(((wp>>16)&0xffff) as i16)),WM_TIMER=>Some(Event::Tick),WM_CLOSE=>Some(Event::Close),WM_DROPFILES=>Some(Event::Drop(wp as HDROP)),_=>None};
        if let Some(event)=event {let queue=GetPropW(hwnd,wide("Cine.Dialog.Queue").as_ptr()) as *const RefCell<VecDeque<Event>>;if let Some(queue)=queue.as_ref() {queue.borrow_mut().push_back(event);PostMessageW(hwnd,WAKE,0,0);}return 0;}
        if msg==WM_NCDESTROY {RemovePropW(hwnd,wide("Cine.Dialog.Queue").as_ptr());RemovePropW(hwnd,wide("Cine.Dialog.Brush").as_ptr());RemovePropW(hwnd,wide("Cine.Dialog.CardBrush").as_ptr());RemovePropW(hwnd,wide("Cine.Dialog.FieldBrush").as_ptr());RemovePropW(hwnd,wide("Cine.Dialog.InitialWidth").as_ptr());RemovePropW(hwnd,wide("Cine.Dialog.InitialHeight").as_ptr());SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);}
    }
    DefWindowProcW(hwnd,msg,wp,lp)
}
impl Dialog {
    fn item(&self,id:usize)->HWND {self.controls.iter().find(|c|c.id==id).map(|c|c.hwnd).unwrap_or(null_mut())}
    unsafe fn control(&mut self,class:&str,text:&str,id:usize,style:u32,x:i32,y:i32,w:i32,h:i32,stretch:bool)->Result<HWND,String> {
        let child_ex=if class=="EDIT"{WS_EX_CLIENTEDGE|if id==URL{WS_EX_NOINHERITLAYOUT}else{0}}else{0};
        let hwnd=CreateWindowExW(child_ex,wide(class).as_ptr(),wide(&tr(text)).as_ptr(),WS_CHILD|WS_VISIBLE|WS_CLIPSIBLINGS|style,x,y,w,h,self.hwnd,id as HMENU,GetModuleHandleW(null()),null());
        if hwnd.is_null() {return Err(format!("Could not create {}: {}",text,GetLastError()));}
        SendMessageW(hwnd,WM_SETFONT,self.font as usize,0);
        if matches!(self.kind,Kind::Preferences) && class=="STATIC" && id>=FIELD_LABEL {SetPropW(hwnd,wide("Cine.Dialog.Card").as_ptr(),1usize as HANDLE);}
        if matches!(class,"EDIT"|"COMBOBOX") {SetPropW(hwnd,wide("Cine.Dialog.Field").as_ptr(),1usize as HANDLE);}
        if class!="STATIC" {SetWindowTheme(hwnd,wide("DarkMode_Explorer").as_ptr(),null());}
        if class=="COMBOBOX" {
            SetWindowSubclass(hwnd,Some(visual::combo_proc),2,0);
            let mut info:COMBOBOXINFO=zeroed();info.cbSize=size_of::<COMBOBOXINFO>() as u32;
            if GetComboBoxInfo(hwnd,&mut info)!=0 {SetWindowTheme(info.hwndList,wide("DarkMode_Explorer").as_ptr(),null());}
        }
        if class=="EDIT" && id==URL {SetWindowSubclass(hwnd,Some(visual::url_proc),3,0);}
        self.controls.push(Control {hwnd,id,x,y,w,h,stretch,bottom:false});Ok(hwnd)
    }
    unsafe fn label(&mut self,text:&str,x:i32,y:i32,w:i32,h:i32)->Result<(),String> {self.control("STATIC",text,0,0,x,y,w,h,false)?;Ok(())}
    unsafe fn button(&mut self,text:&str,id:usize,x:i32,y:i32,w:i32)->Result<(),String> {
        let h=self.control("BUTTON",text,id,WS_TABSTOP|BS_OWNERDRAW as u32,x,y,w,34,false)?;
        SetPropW(h,wide("CineSurface").as_ptr(),4usize as HANDLE);
        let color=if matches!(self.kind,Kind::Preferences)&&id>=RESET_FIELD&&id<FIELD_LABEL{CARD}else{self.kind.background()};
        let argb=0xff000000|((color&255)<<16)|(color&0xff00)|((color>>16)&255);
        SetPropW(h,wide("CineBackground").as_ptr(),argb as usize as HANDLE);Ok(())
    }
    unsafe fn text(&self,id:usize)->String {let h=self.item(id);let n=GetWindowTextLengthW(h).clamp(0,65535) as usize;let mut v=vec![0u16;n+1];let len=GetWindowTextW(h,v.as_mut_ptr(),v.len() as i32).max(0) as usize;String::from_utf16_lossy(&v[..len])}
    unsafe fn set_text(&self,id:usize,s:&str) {SetWindowTextW(self.item(id),wide(s).as_ptr());}
    unsafe fn status(&self,s:&str) {self.set_text(STATUS,s);}
    fn value(&self,key:&str)->Value {self.snapshot.properties.get(key).cloned().unwrap_or(Value::Null)}
    fn set(&mut self,key:&str,value:&str) {self.snapshot.player.set(key,value);self.snapshot.properties.insert(key.into(),serde_json::from_str(value).unwrap_or_else(|_|value.into()));}
    fn command(&self,args:&[&str]) {self.snapshot.player.command(args);}
    unsafe fn build(&mut self)->Result<(),String> {
        match self.kind {
            Kind::Playlist|Kind::History=> {
                if matches!(self.kind,Kind::Playlist) {
                    self.button("Add",HEADER_ADD,14,9,34)?;
                    self.button("Search",HEADER_SEARCH,52,9,34)?;
                    self.button("Save Playlist",EXPORT,90,9,34)?;
                    self.control("EDIT","",SEARCH,WS_TABSTOP|ES_AUTOHSCROLL as u32,18,56,574,32,true)?;
                    SendMessageW(self.item(SEARCH),EM_SETCUEBANNER,0,wide(&tr("Search…")).as_ptr() as isize);
                    DragAcceptFiles(self.hwnd,1);
                }else{self.button("Clear All",CLEAR,14,9,34)?;self.read_history();}
                let list=self.control("LISTBOX","",LIST,WS_TABSTOP|WS_VSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32|LBS_OWNERDRAWFIXED as u32|LBS_HASSTRINGS as u32,12,58,586,420,true)?;
                SendMessageW(list,LB_SETITEMHEIGHT,0,48*self.dpi as isize/96);
                SetWindowSubclass(list,Some(visual::list_proc),1,self.pointer as usize);
                self.button("",EMPTY,18,130,400)?;
                EnableWindow(self.item(EMPTY),0);
                if matches!(self.kind,Kind::History){self.button("Load All",LOAD_ALL,18,500,160)?;EnableWindow(list,0);EnableWindow(self.item(CLEAR),0);}
                self.content_height=558;
            }
            Kind::Preferences=>self.preferences()?,Kind::Options=>self.options()?,
            Kind::Url{..}=> {self.label("URL",18,68,90,24)?;let h=self.control("EDIT","",URL,WS_TABSTOP|ES_AUTOHSCROLL as u32,18,98,672,32,true)?;SendMessageW(h,EM_SETCUEBANNER,0,wide("https://").as_ptr() as isize);self.button(if matches!(self.kind,Kind::Url{append:true}) {"Add"} else {"Open"},ACCEPT,18,145,100)?;EnableWindow(self.item(ACCEPT),0);self.content_height=190;}
            Kind::Shortcuts=>self.shortcuts()?,
            Kind::About=> {
                self.label("Cine",24,26,640,36)?;
                self.label(&format!("{} {}",tr("Version"),env!("CARGO_PKG_VERSION")),24,70,640,26)?;
                self.label("Diego Povliuk and Cine contributors",24,110,640,30)?;
                self.label("GNU General Public License, version 3",24,152,640,30)?;
                self.label("A modern media player powered by mpv.",24,194,640,46)?;
                self.button("Website",WEBSITE,24,252,150)?;self.content_height=306;
            }
        }
        self.control("STATIC","",STATUS,0,18,self.content_height,672,36,true)?;
        self.content_height+=48;
        if !matches!(self.kind,Kind::Playlist|Kind::History) {
            let header=self.control("STATIC","",HEADER_SURFACE,SS_OWNERDRAW as u32,0,0,1,52,true)?;
            SetWindowSubclass(header,Some(visual::header_proc),4,0);
        }
        self.button(if matches!(self.kind,Kind::Url{..}) {"Cancel"}else{"Close"},CLOSE,18,0,100)?;
        if let Some(c)=self.controls.last_mut() {c.bottom=!matches!(self.kind,Kind::Playlist|Kind::History);}
        if matches!(self.kind,Kind::History) {self.status(&tr("Loading…"));}else if matches!(self.kind,Kind::Playlist) {self.refresh_playlist();}
self.sync_resets();self.empty_state();
        Ok(())
    }
    unsafe fn layout(&mut self) {
        let mut r:RECT=zeroed();GetClientRect(self.hwnd,&mut r);
        self.arrange(r.right*96/self.dpi,r.bottom*96/self.dpi);
        InvalidateRect(self.hwnd,null(),1);
    }
    unsafe fn reveal_focus(&mut self,focus:HWND) {
        if !self.controls.iter().any(|c|c.hwnd==focus&&!c.bottom&&c.id!=CLOSE) || matches!(self.kind,Kind::Playlist|Kind::History) {return;}
        let mut client:RECT=zeroed();GetClientRect(self.hwnd,&mut client);
        // A fully scrolled-out HWND is parked above the client. Use its intended
        // layout position so Tab can still reveal it at the correct scroll offset.
        let Some(&(y,height))=self.arranged.get(&(focus as usize)) else{return;};
        let rect_top=y*self.dpi/96;let rect_bottom=(y+height)*self.dpi/96;
        let top=52*self.dpi/96;let bottom=client.bottom-8*self.dpi/96;
        let delta=if rect_top<top {rect_top-top}else if rect_bottom>bottom {rect_bottom-bottom}else{0};
        if delta!=0 {let offset=if delta>0 {(delta*96+self.dpi-1)/self.dpi}else{(delta*96-self.dpi+1)/self.dpi};self.scroll+=offset;self.layout();}
    }
    unsafe fn add_field(&mut self,key:&'static str,label:&str,kind:FieldType,setting:bool,default:Value,y:i32)->Result<(),String> {
        let value=if setting {let v=self.snapshot.settings.value(key);if let Some(b)=v.get::<bool>() {json!(b)}else if let Some(n)=v.get::<i32>() {json!(n)}else if let Some(n)=v.get::<u32>() {json!(n)}else if let Some(n)=v.get::<f64>() {json!(n)}else {json!(v.str().unwrap_or(""))}}else{let v=self.value(key);if v.is_null() {default.clone()}else{v}};
        let n=self.fields.len();let id=FIRST_FIELD+n;
        match &kind {
            FieldType::Bool=> {let h=self.control("BUTTON",label,id,WS_TABSTOP|WS_CLIPSIBLINGS|BS_OWNERDRAW as u32,18,y,540,42,false)?;SendMessageW(h,BM_SETCHECK,if value.as_bool().unwrap_or(false){BST_CHECKED as usize}else{BST_UNCHECKED as usize},0);}
            FieldType::Choice(choices)=> {
                self.control("STATIC",label,FIELD_LABEL+n,0,18,y+5,280,28,false)?;
                let h=self.control("COMBOBOX","",id,WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32|CBS_OWNERDRAWFIXED as u32|CBS_HASSTRINGS as u32,304,y,250,300,false)?;
                SendMessageW(h,CB_SETITEMHEIGHT,usize::MAX,30*self.dpi as isize/96);
                SendMessageW(h,CB_SETITEMHEIGHT,0,28*self.dpi as isize/96);
                for s in choices {SendMessageW(h,CB_ADDSTRING,0,wide(&tr(s)).as_ptr() as isize);}
                let selected=if key=="loop-state" {match value.as_str().unwrap_or("off") {"playlist"=>1,"file"=>2,_=>0}}else if key=="video-aspect-override" {RATIO_VALUES.iter().position(|r|(*r-numeric(&value,-1.0)).abs()<0.001).unwrap_or(0)}else if key=="video-crop" {value.as_str().and_then(|s|s.split_once('x')).and_then(|(w,h)|Some(w.parse::<f64>().ok()?/h.split('+').next()?.parse::<f64>().ok()?)).and_then(|r|RATIO_VALUES.iter().position(|v|(*v-r).abs()<0.01)).unwrap_or(0)}else{value.as_u64().unwrap_or(0) as usize};
                SendMessageW(h,CB_SETCURSEL,selected.min(choices.len().saturating_sub(1)),0);
            }
            _=> {
                self.control("STATIC",label,FIELD_LABEL+n,0,18,y+5,280,28,false)?;
                let text=value.as_str().map(str::to_owned).unwrap_or_else(||value.to_string());
                self.control("EDIT","",id,WS_TABSTOP|ES_AUTOHSCROLL as u32,304,y,if matches!(kind,FieldType::Number{..}) {138}else{250},30,false)?;
                // Values are data and must never go through gettext.
                self.set_text(id,&text);
                if matches!(kind,FieldType::Number{..}) {self.button("−",MINUS_FIELD+n,450,y,46)?;self.button("+",PLUS_FIELD+n,504,y,50)?;}
                if matches!(kind,FieldType::Color|FieldType::Font) {self.button("Choose…",PICK_FIELD+n,562,y,112)?;}
            }
        }
        if !setting || matches!(key,"subtitle-color"|"subtitle-font") {self.button("Reset",RESET_FIELD+n,562,y,34)?;}
        self.fields.push(Field {key,kind,setting,default,value});Ok(())
    }
    unsafe fn preferences(&mut self)->Result<(),String> {
        self.sync_preferences();
        let mut y=68;let top=y;
        for (key,label,default,help) in [
            ("open-new-windows","Open New Window for New Files",true,""),
            ("thumbnail-preview","Seek Bar Thumbnail",false,""),
            ("normalize-volume","Normalize Volume",false,""),
            ("auto-window-resize","Auto Window Resize",true,"Adapt window size when changing videos"),
            ("graphics-offload","Graphics Offload",false,"Reduces resource usage; disable if you encounter playback issues"),
            ("hwdec","Hardware Acceleration",true,"Use GPU for video decoding when available"),
            ("save-session","Restore Saved Session",false,"Pick up where you left off after saving from the menu"),
            ("save-video-position","Save Video Position on Close",false,"Also save options like brightness, subtitle delay, etc."),
        ] {let n=self.fields.len();self.add_field(key,label,FieldType::Bool,true,json!(default),y)?;let row_height=if help.is_empty(){52}else{76};if let Some(c)=self.controls.iter_mut().find(|c|c.id==FIRST_FIELD+n){c.h=row_height;}if !help.is_empty(){self.control("STATIC",help,FIELD_HELP+n,0,32,y+32,420,36,true)?;}y+=row_height;}
        self.groups.push((top,y));y+=24;let top=y;
        for (key,label,kind,default) in [
            ("subtitle-color","Subtitle Color",FieldType::Color,json!("#ebebeb")),
            ("subtitle-font","Subtitle Font",FieldType::Font,json!("Segoe UI Semibold")),
            ("subtitle-scale","Subtitle Scale",FieldType::Number{min:0.1,max:3.0,step:0.05},json!(1.0)),
            ("subtitle-bg","Subtitle Background",FieldType::Bool,json!(false)),
            ("subtitle-bg-color","Subtitle Background",FieldType::Color,json!("#97000000")),
        ]{self.add_field(key,label,kind,true,default,y)?;if key=="subtitle-bg"{if let Some(c)=self.controls.iter_mut().find(|c|c.id==FIRST_FIELD+self.fields.len()-1){c.h=54;}}if key=="subtitle-bg-color"{SetWindowTextW(self.item(PICK_FIELD+self.fields.len()-1),wide(&tr("Subtitle Background")).as_ptr());}if key!="subtitle-bg"{y+=54;}}
        self.groups.push((top,y));y+=24;let top=y;
        for (key,label,choices,default) in [
            ("left-click","Primary Click",vec!["Play/Pause".into(),"Focus/Play/Pause".into(),"Bypass".into()],2),
            ("right-click","Secondary Click",vec!["Play/Pause".into(),"Context Menu".into(),"Bypass".into()],0),
        ]{self.add_field(key,label,FieldType::Choice(choices),true,json!(default),y)?;y+=56;}
        self.groups.push((top,y));y+=24;let top=y;
        for (key,label) in [("subtitle-languages","Preferred Subtitle Languages"),("audio-languages","Preferred Audio Languages")]{self.add_field(key,label,FieldType::Text,true,json!(""),y)?;y+=76;}
        self.groups.push((top,y));y+=24;
        self.button("Open Config Folder",CONFIG,24,y,470)?;self.content_height=y+60;Ok(())
    }
    unsafe fn options(&mut self)->Result<(),String> {
        self.button("Reset All",RESET_ALL,18,58,420)?;let mut y=104;
        self.add_field("video-aspect-override","Aspect Ratio",FieldType::Choice(RATIOS.iter().map(|s|s.to_string()).collect()),false,json!(-1.0),y)?;y+=44;
        self.add_field("video-crop","Crop",FieldType::Choice(RATIOS.iter().map(|s|s.to_string()).collect()),false,json!(""),y)?;y+=44;
        self.label("Rotate",18,y+5,250,30)?;self.button("Rotate Left",130,304,y,120)?;self.button("Rotate Right",131,434,y,120)?;self.button("Reset",132,562,y,112)?;y+=44;
        self.label("Flip",18,y+5,250,30)?;self.button("Horizontal",133,304,y,120)?;self.button("Vertical",134,434,y,120)?;self.button("Reset",135,562,y,112)?;y+=44;
        for (key,label,min,max,step,default) in [("video-zoom","Zoom",-3.0,3.0,0.05,0.0),("contrast","Contrast",-100.0,100.0,1.0,0.0),("brightness","Brightness",-100.0,100.0,1.0,0.0),("gamma","Gamma",-100.0,100.0,1.0,0.0),("saturation","Saturation",-100.0,100.0,1.0,0.0),("hue","Hue",-100.0,100.0,1.0,0.0),("sub-delay","Subtitle Delay",-999.9,999.9,0.1,0.0),("audio-delay","Audio Delay",-999.9,999.9,0.1,0.0),("speed","Playback Speed",0.25,10.0,0.25,1.0)] {self.add_field(key,label,FieldType::Number{min,max,step},false,json!(default),y)?;y+=44;}
        self.content_height=y+16;Ok(())
    }
    unsafe fn refresh_playlist(&mut self) {
        // Keep the pressed row and drop targets stable until the gesture ends.
        if self.drag.is_some(){return;}
        let h=self.item(LIST);let top=SendMessageW(h,LB_GETTOPINDEX,0,0).max(0) as usize;
        let top_id=self.rows.get(top).copied().flatten().and_then(|n|self.playlist.get(n)).and_then(|r|r.id);
        let selected=self.selected().and_then(|n|self.playlist.get(n)).and_then(|r|r.id);
        let query=normalized(self.text(SEARCH).trim());
        let playlist=self.value("playlist");let pos=numeric(&self.value("playlist-pos"),-1.0) as i64;
        self.playlist=playlist.as_array().into_iter().flatten().enumerate().filter_map(|(i,v)| {
            let path=v["filename"].as_str()?.to_owned();let entry=cine_core::PlaylistEntry {filename:path.clone(),title:v["title"].as_str().map(str::to_owned)};
            Some(PlaylistRow {index:i,id:v["id"].as_i64(),path,title:entry.display_title().into(),playing:v["playing"].as_bool().unwrap_or(i as i64==pos)})
        }).collect();
        SendMessageW(h,WM_SETREDRAW,0,0);SendMessageW(h,LB_RESETCONTENT,0,0);self.rows.clear();
        let mut select=None;let mut restore_top=None;
        for (i,row) in self.playlist.iter().enumerate() {if !normalized(&row.title).contains(&query) {continue;}if selected.is_some()&&selected==row.id {select=Some(self.rows.len());}if top_id.is_some()&&top_id==row.id {restore_top=Some(self.rows.len());}let label=row.title.clone();SendMessageW(h,LB_ADDSTRING,0,wide(&label).as_ptr() as isize);self.rows.push(Some(i));}
        if let Some(n)=select {SendMessageW(h,LB_SETCURSEL,n,0);}
        if !self.rows.is_empty() {SendMessageW(h,LB_SETTOPINDEX,restore_top.unwrap_or(top.min(self.rows.len()-1)),0);}
        SendMessageW(h,WM_SETREDRAW,1,0);InvalidateRect(h,null(),1);
        SendMessageW(h,LB_SETHORIZONTALEXTENT,1400*self.dpi as usize/96,0);
        self.status(&if self.rows.is_empty() {tr("No Results Found")}else{format!("{} {}",self.rows.len(),crate::i18n::plural("item","items",self.rows.len() as u32))});
        EnableWindow(self.item(EXPORT),(!self.playlist.is_empty()) as i32);self.empty_state();self.selection_changed();
    }
    unsafe fn selected(&self)->Option<usize> {let n=SendMessageW(self.item(LIST),LB_GETCURSEL,0,0);if n<0 {None}else{self.rows.get(n as usize).copied().flatten()}}
    unsafe fn selection_changed(&self) {
        let selected=self.selected();for id in [PLAY,REMOVE,LOCATION,UP,DOWN] {let h=self.item(id);if !h.is_null() {EnableWindow(h,selected.is_some() as i32);}}
        if let Some(n)=selected {let path=if matches!(self.kind,Kind::Playlist) {self.playlist.get(n).map(|r|r.path.as_str())}else{self.history.get(n).map(|r|r.path.as_str())};EnableWindow(self.item(LOCATION),path.is_some_and(cine_core::is_local_path) as i32);
            if let Some(row)=self.playlist.get(n) {EnableWindow(self.item(UP),(row.index>0) as i32);EnableWindow(self.item(DOWN),(row.index+1<self.value("playlist").as_array().map_or(0,Vec::len)) as i32);}
        }
    }
    fn read_history(&mut self) {
        let path=self.value("watch-history-path").as_str().map(PathBuf::from).unwrap_or_else(||self.snapshot.config_dir.join("watch_history.jsonl"));
        let(tx,rx)=mpsc::channel();self.history_rx=Some(rx);
        let _=std::thread::Builder::new().name("cine-native-history".into()).spawn(move || {let result=match std::fs::read(&path) {Ok(bytes)=>Ok(cine_core::deduplicate_history(bytes.split(|b|*b==b'\n').filter_map(|line|serde_json::from_slice(line).ok()).filter_map(cine_core::HistoryEntry::from_raw).collect())),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(Vec::new()),Err(e)=>Err(e.to_string())};let _=tx.send(result);});
    }
    unsafe fn populate_history(&mut self) {
        let h=self.item(LIST);SendMessageW(h,WM_SETREDRAW,0,0);SendMessageW(h,LB_RESETCONTENT,0,0);self.rows.clear();
        let offset=glib::DateTime::now_local().map(|d|d.utc_offset().as_microseconds()/1_000_000).unwrap_or(0);
        let mut groups=BTreeMap::<String,(String,Vec<usize>)>::new();
        for (n,e) in self.history.iter().enumerate().take(if self.all {usize::MAX}else{100}) {
            if let Some(date)=glib::DateTime::from_unix_utc(e.time.floor() as i64).ok().and_then(|d|d.add_seconds(offset as f64).ok()) {let day=date.format("%Y-%m-%d").map(|s|s.to_string()).unwrap_or_default();let label=date.format("%x").map(|s|s.to_string()).unwrap_or_default();groups.entry(day).or_insert_with(||(label,Vec::new())).1.push(n);}
        }
        for (_, (day,items)) in groups.into_iter().rev() {SendMessageW(h,LB_ADDSTRING,0,wide(&day).as_ptr() as isize);self.rows.push(None);for n in items {SendMessageW(h,LB_ADDSTRING,0,wide(&self.history[n].display_title()).as_ptr() as isize);self.rows.push(Some(n));}}
        SendMessageW(h,WM_SETREDRAW,1,0);InvalidateRect(h,null(),1);SendMessageW(h,LB_SETHORIZONTALEXTENT,1400*self.dpi as usize/96,0);
        EnableWindow(self.item(LIST),1);
        self.status(&if self.history.is_empty(){tr("No Watch History")}else{format!("{} {}",self.history.len(),crate::i18n::plural("item","items",self.history.len() as u32))});
        EnableWindow(self.item(CLEAR),(!self.history.is_empty()) as i32);EnableWindow(self.item(LOAD_ALL),(!self.all&&self.history.len()>100) as i32);
        self.set_text(LOAD_ALL,&if !self.all&&self.history.len()>100 {format!("{} (+{})",tr("Load All"),self.history.len()-100)}else{tr("Load All")});self.empty_state();self.selection_changed();
    }
    unsafe fn handle(&mut self,event:Event) {
        match event {
            Event::UrlDialog|Event::AddMenu=>{},
            Event::Pointer(msg,x,y)=>self.list_pointer(msg,x,y),Event::Context(_,_)=>{},
            Event::Close=>self.closed=true,Event::Resize=>self.layout(),
            Event::Scroll(code)=> {let mut info:SCROLLINFO=zeroed();info.cbSize=size_of::<SCROLLINFO>() as u32;info.fMask=SIF_ALL;GetScrollInfo(self.hwnd,SB_VERT,&mut info);let page=info.nPage as i32;self.scroll=match code as i32 {SB_LINEUP=>self.scroll-44,SB_LINEDOWN=>self.scroll+44,SB_PAGEUP=>self.scroll-page,SB_PAGEDOWN=>self.scroll+page,SB_THUMBTRACK|SB_THUMBPOSITION=>info.nTrackPos,SB_TOP=>0,SB_BOTTOM=>self.content_height,_=>self.scroll};self.layout();}
            Event::Wheel(delta)=> {self.scroll-=delta as i32*132/120;self.layout();}
            Event::Refresh=>if matches!(self.kind,Kind::Playlist) {self.refresh_playlist();},
            Event::Tick=> {
                if self.history_rx.is_some() {let result=self.history_rx.as_ref().unwrap().try_recv();match result {Ok(result)=> {self.history_rx=None;match result {Ok(entries)=> {self.history=entries;self.populate_history();self.layout();},Err(e)=>self.status(&format!("{}: {e}",tr("Could not read history")))}} ,Err(mpsc::TryRecvError::Disconnected)=>{self.history_rx=None;self.status(&tr("Could not read history"));},Err(mpsc::TryRecvError::Empty)=>{}}}
            }
            Event::Drop(drop)=> {let count=DragQueryFileW(drop,u32::MAX,null_mut(),0);let mut paths=Vec::new();for n in 0..count {let len=DragQueryFileW(drop,n,null_mut(),0);let mut buffer=vec![0;len as usize+1];DragQueryFileW(drop,n,buffer.as_mut_ptr(),len+1);paths.push(String::from_utf16_lossy(&buffer[..len as usize]));}DragFinish(drop);if !paths.is_empty() {self.open_live(&paths,true);}}
            Event::Command(id,notification)=>self.on_command(id,notification),
        }
    }
    fn open_live(&self,paths:&[String],append:bool) {for (n,path) in paths.iter().enumerate() {self.command(&["loadfile",path,if append||n>0 {"append-play"}else{"replace"}]);}}
    unsafe fn on_command(&mut self,id:usize,notification:u16) {
        if !self.ready {return;}
        if id>=FIRST_FIELD&&id<FIRST_FIELD+self.fields.len() {let n=id-FIRST_FIELD;let field=self.fields[n].clone();if (matches!(field.kind,FieldType::Bool)&&notification==BN_CLICKED as u16) {let next=!self.fields[n].value.as_bool().unwrap_or(false);self.write_field(n,json!(next));return;}if (matches!(field.kind,FieldType::Choice(_))&&notification==CBN_SELCHANGE as u16)||(!matches!(field.kind,FieldType::Bool|FieldType::Choice(_))&&notification==EN_KILLFOCUS as u16) {self.commit_field(n);}return;}
        for (base,op) in [(RESET_FIELD,0),(MINUS_FIELD,-1),(PLUS_FIELD,1),(PICK_FIELD,2)] {if id>=base&&id<base+self.fields.len() {let n=id-base;if op==0 {let value=self.fields[n].default.clone();self.write_field(n,value);}else if op==2 {}else if let FieldType::Number{min,max,step}=self.fields[n].kind {let old=self.text(FIRST_FIELD+n).parse::<f64>().unwrap_or(numeric(&self.fields[n].value,0.0));let next=((old+step*op as f64).clamp(min,max)*10000.0).round()/10000.0;self.write_field(n,json!(next));}return;}}
        match id {
            CLOSE=> {self.commit_editable_fields();self.closed=true;}
            HEADER_ADD=>self.events.borrow_mut().push_back(Event::AddMenu),
            HEADER_SEARCH=>{self.search_open=!self.search_open;if !self.search_open{self.set_text(SEARCH,"");self.refresh_playlist();}self.layout();if self.search_open{SetFocus(self.item(SEARCH));}},
            SEARCH if notification==EN_CHANGE as u16=>self.refresh_playlist(),
            URL if notification==EN_CHANGE as u16=>visual::sync_url_accept(self.hwnd),
            ACCEPT if matches!(self.kind,Kind::Url{..})=> {if let Some(text)=normalize_url_input(&self.text(URL),self.snapshot.properties.get("protocol-list")) {if let Kind::Url{append}=self.kind {self.actions.push(Action::Open(vec![text],append));self.closed=true;}}}
            LIST if notification==LBN_SELCHANGE as u16=>self.selection_changed(),
            LIST if notification==LBN_DBLCLK as u16=>self.play(),PLAY=>self.play(),
            REMOVE=>self.remove(),UP|DOWN=>self.reorder(id==DOWN),
            LOCATION=> {if let Some(n)=self.selected() {let path=if matches!(self.kind,Kind::Playlist) {self.playlist.get(n).map(|r|r.path.clone())}else{self.history.get(n).map(|r|r.path.clone())};if let Some(path)=path {self.actions.push(Action::OpenLocation(path));self.closed=true;}}}
            EXPORT|CLEAR|ADD_FILES|ADD_FOLDER=>{},
            ADD_URL=>self.events.borrow_mut().push_back(Event::UrlDialog),
            LOAD_ALL=> {self.all=true;self.populate_history();self.layout();}
            CONFIG=>match std::fs::create_dir_all(&self.snapshot.config_dir) {Ok(())=>{let path=wide(&self.snapshot.config_dir.to_string_lossy());let result=ShellExecuteW(self.hwnd,wide("open").as_ptr(),path.as_ptr(),null(),null(),SW_SHOWNORMAL);if result as isize<=32 {self.status(&tr("Could not open config folder"));}},Err(e)=>self.status(&e.to_string())},
            WEBSITE=> {ShellExecuteW(self.hwnd,wide("open").as_ptr(),wide("https://github.com/kebestzy/Cine").as_ptr(),null(),null(),SW_SHOWNORMAL);}
            125|126=> {let key=if id==125 {"subtitle-color"}else{"subtitle-font"};if let Some(n)=self.fields.iter().position(|f|f.key==key) {self.write_field(n,self.fields[n].default.clone());}}
            RESET_ALL=> {self.set("video-aspect-override","no");self.set("video-crop","");self.set("video-rotate","0");self.flip(None);for n in 0..self.fields.len() {self.write_field(n,self.fields[n].default.clone());}}
            130|131|132=> {let old=numeric(&self.value("video-rotate"),0.0) as i32;let next=if id==132 {0}else{(old+if id==130 {-90}else{90}).rem_euclid(360)};self.set("video-rotate",&next.to_string());}
            133=>self.flip(Some(0)),134=>self.flip(Some(1)),135=>self.flip(None),_=>{}
        }
    }
    fn resolve_playlist_row(&self,row:&PlaylistRow)->Option<usize> {
        let list=self.snapshot.properties.get("playlist")?.as_array()?;
        if let Some(id)=row.id {list.iter().position(|v|v["id"].as_i64()==Some(id))}else{list.get(row.index).filter(|v|v["filename"].as_str()==Some(row.path.as_str())).map(|_|row.index)}
    }
    unsafe fn play(&mut self) {let Some(n)=self.selected() else{return;};if matches!(self.kind,Kind::Playlist) {if let Some(index)=self.playlist.get(n).and_then(|row|self.resolve_playlist_row(row)) {self.set("playlist-pos",&index.to_string());self.set("pause","no");self.closed=true;}}else if let Some(row)=self.history.get(n) {self.actions.push(Action::Open(vec![row.path.clone()],false));self.actions.push(Action::Set("pause".into(),"no".into()));self.closed=true;}}
    unsafe fn remove(&mut self) {let Some(n)=self.selected() else{return;};if matches!(self.kind,Kind::Playlist) {let Some(index)=self.playlist.get(n).and_then(|row|self.resolve_playlist_row(row)) else{return;};let mut list=self.value("playlist").as_array().cloned().unwrap_or_default();let pos=numeric(&self.value("playlist-pos"),-1.0) as i64;if index>0&&index+1==list.len()&&pos==index as i64 {self.set("playlist-pos",&(index-1).to_string());}self.command(&["playlist-remove",&index.to_string()]);list.remove(index);self.snapshot.properties.insert("playlist".into(),json!(list));self.refresh_playlist();}else if n<self.history.len() {let entry=self.history.remove(n);self.actions.push(Action::RemoveHistory(entry.path,entry.time));self.populate_history();}}
    unsafe fn reorder(&mut self,down:bool) {let Some(n)=self.selected() else{return;};let Some(index)=self.playlist.get(n).and_then(|row|self.resolve_playlist_row(row)) else{return;};let mut list=self.value("playlist").as_array().cloned().unwrap_or_default();if (!down&&index==0)||(down&&index+1>=list.len()) {return;}let target=if down {index+1}else{index-1};self.command(&["playlist-move",&index.to_string(),&(if down {index+2}else{index-1}).to_string()]);list.swap(index,target);self.snapshot.properties.insert("playlist".into(),json!(list));self.refresh_playlist();}
    unsafe fn commit_editable_fields(&mut self) {
        for n in 0..self.fields.len() {if matches!(self.fields[n].kind,FieldType::Text|FieldType::Number{..}|FieldType::Color|FieldType::Font) {self.commit_field(n);}}
    }
    unsafe fn commit_field(&mut self,n:usize) {
        let f=self.fields[n].clone();let id=FIRST_FIELD+n;
        let value=match f.kind {
            FieldType::Bool=>f.value.clone(),
            FieldType::Choice(_)=> {let selected=SendMessageW(self.item(id),CB_GETCURSEL,0,0).max(0) as usize;if f.key=="loop-state" {json!(["off","playlist","file"].get(selected).unwrap_or(&"off"))}else if f.key=="video-aspect-override" {json!(RATIO_VALUES.get(selected).copied().unwrap_or(-1.0))}else if f.key=="video-crop" {if selected==0 {json!("")}else {let params=self.value("video-params");let w=numeric(&self.value("video-params/w"),numeric(&params["w"],0.0));let h=numeric(&self.value("video-params/h"),numeric(&params["h"],0.0));if w<=0.0||h<=0.0 {self.status(&tr("Crop is available after a video has loaded"));self.refresh_field(n);return;}let ratio=RATIO_VALUES.get(selected).copied().unwrap_or(1.0);let (w,h)=if w/h>ratio {((h*ratio).floor(),h)}else{(w,(w/ratio).floor())};json!(format!("{}x{}",w.max(1.0) as u32,h.max(1.0) as u32))}}else{json!(selected)}},
            FieldType::Number{min,max,..}=>match self.text(id).trim().parse::<f64>() {Ok(v) if v.is_finite()&&(min..=max).contains(&v)=>if f.key=="volume" {json!(v.round() as i32)}else{json!(v)},_=>{self.status(&format!("{}: {}–{}",tr("Enter a number in the range"),min,max));self.refresh_field(n);return;}},
            FieldType::Color=> {let text=self.text(id).trim().to_owned();if parse_color(&text).is_none() {self.status(&tr("Enter a color as #RRGGBB or #AARRGGBB"));self.refresh_field(n);return;}json!(text)},
            _=>json!(self.text(id).trim()),
        };
        if value!=f.value {self.write_field(n,value);}
    }
    unsafe fn refresh_field(&self,n:usize) {let f=&self.fields[n];let h=self.item(FIRST_FIELD+n);match &f.kind {FieldType::Bool=>{SendMessageW(h,BM_SETCHECK,if f.value.as_bool().unwrap_or(false){BST_CHECKED as usize}else{BST_UNCHECKED as usize},0);},FieldType::Choice(_)=>{let selected=if f.key=="loop-state" {match f.value.as_str().unwrap_or("off") {"playlist"=>1,"file"=>2,_=>0}}else if f.key=="video-aspect-override" {RATIO_VALUES.iter().position(|r|(*r-numeric(&f.value,-1.0)).abs()<0.001).unwrap_or(0)}else if f.key=="video-crop" {f.value.as_str().and_then(|s|s.split_once('x')).and_then(|(w,h)|Some(w.parse::<f64>().ok()?/h.parse::<f64>().ok()?)).and_then(|r|RATIO_VALUES.iter().position(|v|(*v-r).abs()<0.01)).unwrap_or(0)}else{f.value.as_u64().unwrap_or(0) as usize};SendMessageW(h,CB_SETCURSEL,selected,0);},_=>self.set_text(FIRST_FIELD+n,&f.value.as_str().map(str::to_owned).unwrap_or_else(||f.value.to_string()))}}
    unsafe fn write_field(&mut self,n:usize,value:Value) {
        let key=self.fields[n].key;
        if self.fields[n].setting {
            let settings=&self.snapshot.settings;
            let result=match &value {
                Value::Bool(v)=>settings.set_boolean(key,*v),
                Value::Number(v)=>if settings.value(key).type_().as_str()=="d" {settings.set_double(key,v.as_f64().unwrap_or(0.0))}else{settings.set_int(key,v.as_i64().unwrap_or(0) as i32)},
                Value::String(v)=>settings.set_string(key,v),
                _=>Err(glib::bool_error!("Unsupported setting value")),
            };
            if let Err(error)=result {self.refresh_field(n);self.status(&format!("{} ({key}): {error}",tr("Could not save setting")));return;}
        }
        self.fields[n].value=value.clone();self.refresh_field(n);
        if self.fields[n].setting {self.apply_setting(key,&value);}else {let text=if key=="video-aspect-override"&&numeric(&value,-1.0)<0.0 {"no".into()}else{value.as_str().map(str::to_owned).unwrap_or_else(||value.to_string())};self.set(key,&text);}
        self.status("");self.sync_resets();InvalidateRect(self.hwnd,null(),0);
    }
    fn apply_setting(&mut self,key:&str,v:&Value) {
        let text=v.as_str().map(str::to_owned).unwrap_or_else(||v.to_string());let enabled=v.as_bool().unwrap_or(false);
        match key {
            "subtitle-color"=>self.set("sub-color",&text),"subtitle-font"=>self.set("sub-font",if cfg!(windows)&&text.starts_with("Adwaita Sans") {"Segoe UI Semibold"}else{&text}),"subtitle-scale"=>self.set("sub-scale",&text),"subtitle-languages"=>self.set("slang",&text),"audio-languages"=>self.set("alang",&text),"volume"=>self.set("volume",&text),
            "subtitle-bg"|"subtitle-bg-color"=>{let field=|key:&str|self.fields.iter().find(|f|f.key==key).map(|f|f.value.clone()).unwrap_or(Value::Null);let enabled=field("subtitle-bg").as_bool().unwrap_or(false);let color=field("subtitle-bg-color");let color=color.as_str().unwrap_or("#97000000");self.set("sub-border-style",if enabled {"background-box"}else{"outline-and-shadow"});self.set("sub-shadow-offset",if enabled {"8"}else{"0.6"});self.set("sub-back-color",if enabled {color}else{"#97000000"});self.set("sub-border-color",if enabled {color}else{"#B6000000"});if !enabled {self.set("sub-shadow-color","#97000000");}}
            "save-video-position"=>self.set("save-position-on-quit",if enabled {"yes"}else{"no"}),"auto-window-resize"=>self.set("auto-window-resize",if enabled {"yes"}else{"no"}),
            "hwdec"=>{let current=self.value("hwdec");let mut drivers:Vec<String>=if let Some(a)=current.as_array() {a.iter().filter_map(|v|v.as_str().map(str::to_owned)).collect()}else{current.as_str().unwrap_or("").split(',').filter(|s|!s.is_empty()).map(str::to_owned).collect()};drivers.retain(|s|s!="auto"&&s!="no");if enabled {drivers.push("auto".into());}else{drivers.insert(0,"no".into());}self.set("hwdec",&drivers.join(","));}
            "normalize-volume"=>if enabled {self.command(&["af","add","@cine_loudnorm:lavfi=[loudnorm=I=-20]"]);}else{self.command(&["af","remove","@cine_loudnorm"]);},
            "loop-state"=>{self.set("loop-playlist",if text=="playlist" {"inf"}else{"no"});self.set("loop-file",if text=="file" {"inf"}else{"no"});},_=>{}
        }
    }
    unsafe fn flip(&mut self,index:Option<usize>) {
        let paths=[self.snapshot.config_dir.join("shaders/cine-flip-h.glsl"),self.snapshot.config_dir.join("shaders/cine-flip-v.glsl")];
        if let Some(n)=index {let source=if n==0 {include_str!("../../../../src/shaders/flip-h.glsl")}else{include_str!("../../../../src/shaders/flip-v.glsl")};if let Err(e)=std::fs::create_dir_all(paths[n].parent().unwrap()).and_then(|_|std::fs::write(&paths[n],source)) {self.status(&format!("{}: {e}",tr("Could not prepare flip shader")));return;}}
        let mut shaders:Vec<String>=self.value("glsl-shaders").as_array().into_iter().flatten().filter_map(|v|v.as_str().map(str::to_owned)).collect();
        for (n,path) in paths.iter().enumerate() {if index.is_some_and(|i|i!=n){continue;}let path=path.to_string_lossy();self.command(&["change-list","glsl-shaders",if index.is_some(){"toggle"}else{"remove"},&path]);if let Some(i)=shaders.iter().position(|p|p==path.as_ref()) {shaders.remove(i);}else if index.is_some(){shaders.push(path.into_owned());}}
        self.snapshot.properties.insert("glsl-shaders".into(),json!(shaders));
    }
    unsafe fn shortcuts(&mut self)->Result<(),String> {
        let mut lines=Vec::<String>::new();lines.push(tr("General"));
        for (label,key) in [("New Window","Ctrl+N"),("Open Files","Ctrl+O"),("Open Folder","Ctrl+F"),("Open URL","Ctrl+U"),("Add Files to Playlist","Ctrl+Shift+O"),("Add Folder to Playlist","Ctrl+Shift+I"),("Add URL to Playlist","Ctrl+Shift+U"),("Watch History","Ctrl+H"),("Playlist","Ctrl+P"),("Preferences","Ctrl+,"),("Fullscreen","F11"),("Show Shortcuts","Ctrl+?"),("Close Window","Ctrl+W"),("Quit","Ctrl+Q")] {lines.push(format!("{key:20}  {}",tr(label)));}
        let bindings=self.value("input-bindings");let mut active=BTreeMap::<String,Value>::new();
        for b in bindings.as_array().into_iter().flatten() {let Some(key)=b["key"].as_str() else{continue;};if key.contains("MBTN")||key.contains("WHEEL")||b["cmd"]=="ignore"||b["is_weak"].as_bool()==Some(true) {continue;}let priority=b["priority"].as_i64().unwrap_or(0);if active.get(key).is_none_or(|old|old["priority"].as_i64().unwrap_or(0)<=priority) {active.insert(key.into(),b.clone());}}
        let mut groups=BTreeMap::<(usize,String),Vec<String>>::new();
        for (key,b) in active {let cmd=b["cmd"].as_str().unwrap_or("");let title=b["comment"].as_str().filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(||{let text=cmd.split(';').next().unwrap_or(cmd).trim().replace('-'," ");let mut c=text.chars();c.next().map(|first|first.to_uppercase().collect::<String>()+c.as_str()).unwrap_or_default()});if !title.is_empty(){groups.entry((category(cmd),title)).or_default().push(key);}}
        for (n,section) in ["Subtitles","Audio & Volume","Navigation","Display & Video","Playback","Miscellaneous"].iter().enumerate() {let entries:Vec<_>=groups.iter().filter(|((i,_),_)|*i==n).collect();if entries.is_empty(){continue;}lines.push(String::new());lines.push(tr(section));for ((_,label),keys) in entries {lines.push(format!("{}    {}",keys.join(", "),tr(label)));}}
        self.control("EDIT","",LIST,WS_TABSTOP|WS_VSCROLL|WS_HSCROLL|ES_READONLY as u32|ES_MULTILINE as u32|ES_AUTOVSCROLL as u32|ES_AUTOHSCROLL as u32,18,18,672,500,true)?;self.set_text(LIST,&lines.join("\r\n"));self.content_height=530;Ok(())
    }
}
fn category(cmd:&str)->usize {let cmd=cmd.to_lowercase();if cmd.contains("screenshot"){return 5;}let words:Vec<_>=cmd.split(|c:char|!c.is_alphanumeric()).collect();for (section,keys) in [(3,&["video","fullscreen","contrast","brightness","gamma","saturation","hue","panscan","zoom","rotate","aspect","vf"][..]),(0,&["sub","sid"][..]),(1,&["volume","mute","audio","aid","af","ao"][..]),(2,&["seek","chapter","playlist","frame","revert"][..]),(4,&["pause","stop","quit","speed","loop"][..])] {if keys.iter().any(|k|words.contains(k)) {return section;}}5}
fn parse_color(text:&str)->Option<(u32,u8)> {let s=text.strip_prefix('#')?;if !s.is_ascii()||!matches!(s.len(),6|8) {return None;}let n=u32::from_str_radix(s,16).ok()?;Some((((n>>16)&255)|(n&0xff00)|((n&255)<<16),if s.len()==8{(n>>24) as u8}else{255}))}
unsafe fn save_path(owner:HWND)->Option<PathBuf> {let mut buffer=vec![0u16;32768];let initial=wide("Playlist.m3u8");buffer[..initial.len()].copy_from_slice(&initial);let filter=wide(&format!("{}\0*.m3u8\0\0",tr("M3U8 Playlist")));let mut dialog:OPENFILENAMEW=zeroed();dialog.lStructSize=size_of::<OPENFILENAMEW>() as u32;dialog.hwndOwner=owner;dialog.lpstrFile=buffer.as_mut_ptr();dialog.nMaxFile=buffer.len() as u32;dialog.lpstrFilter=filter.as_ptr();let extension=wide("m3u8");dialog.lpstrDefExt=extension.as_ptr();dialog.Flags=OFN_OVERWRITEPROMPT|OFN_PATHMUSTEXIST|OFN_NOCHANGEDIR;let title=wide(&tr("Save Playlist"));dialog.lpstrTitle=title.as_ptr();if GetSaveFileNameW(&mut dialog)==0 {None}else{let n=buffer.iter().position(|c|*c==0).unwrap_or(buffer.len());Some(PathBuf::from(String::from_utf16_lossy(&buffer[..n])))}}
unsafe fn open_files(owner:HWND)->Option<Vec<String>> {let mut buffer=vec![0u16;65536];let mut dialog:OPENFILENAMEW=zeroed();dialog.lStructSize=size_of::<OPENFILENAMEW>() as u32;dialog.hwndOwner=owner;dialog.lpstrFile=buffer.as_mut_ptr();dialog.nMaxFile=buffer.len() as u32;dialog.Flags=OFN_EXPLORER|OFN_ALLOWMULTISELECT|OFN_FILEMUSTEXIST|OFN_NOCHANGEDIR;let title=wide(&tr("Add Files"));dialog.lpstrTitle=title.as_ptr();if GetOpenFileNameW(&mut dialog)==0 {return None;}let strings:Vec<String>=buffer.split(|c|*c==0).take_while(|s|!s.is_empty()).map(String::from_utf16_lossy).collect();if strings.len()<2 {Some(strings)}else{Some(strings[1..].iter().map(|s|PathBuf::from(&strings[0]).join(s).to_string_lossy().into_owned()).collect())}}
unsafe fn choose_folder(owner:HWND)->Option<String> {
    let apartment=initialize_apartment(null(),2);
    let title=wide(&tr("Add Folder"));let mut display=[0u16;260];
    let info=FolderBrowser {owner,root:null(),display:display.as_mut_ptr(),title:title.as_ptr(),flags:BIF_RETURNONLYFSDIRS|BIF_NEWDIALOGSTYLE,callback:None,data:0,image:0};
    let pidl=browse_folder(&info);
    let result=if pidl.is_null() {None}else{let mut path=[0u16;260];let success=folder_path(pidl,path.as_mut_ptr());free_task_memory(pidl);if success==0 {None}else{let n=path.iter().position(|c|*c==0).unwrap_or(path.len());Some(String::from_utf16_lossy(&path[..n]))}};
    if apartment>=0 {uninitialize_apartment();}result
}
// Avoid requiring Win32_UI_Shell_Common/Win32_System_Com solely for a picker.
#[repr(C)]
struct FolderBrowser {owner:HWND,root:*const c_void,display:*mut u16,title:*const u16,flags:u32,callback:Option<unsafe extern "system" fn(HWND,u32,LPARAM,LPARAM)->i32>,data:LPARAM,image:i32}
#[link(name="shell32")]
unsafe extern "system" {
    #[link_name="SHBrowseForFolderW"] fn browse_folder(info:*const FolderBrowser)->*mut c_void;
    #[link_name="SHGetPathFromIDListW"] fn folder_path(pidl:*const c_void,path:*mut u16)->i32;
}
#[link(name="ole32")]
unsafe extern "system" {
    #[link_name="CoTaskMemFree"] fn free_task_memory(memory:*const c_void);
    #[link_name="CoInitializeEx"] fn initialize_apartment(reserved:*const c_void,flags:u32)->i32;
    #[link_name="CoUninitialize"] fn uninitialize_apartment();
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn accepted_url_preserves_protocols_and_paths_and_expands_hostnames() {
        let protocols = json!(["https", "file", "rtsp", "memory"]);
        for address in ["https://example.org/映像.mp4", "RTSP://host/video", "memory://test", "file:///C:/映像.mp4", r"C:\映像\movie.mp4", r"\\server\share\movie.mp4"] {
            assert_eq!(normalize_url_input(address, Some(&protocols)), Some(address.into()));
        }
        assert_eq!(normalize_url_input("  example.org/映像.mp4  ", Some(&protocols)), Some("https://example.org/映像.mp4".into()));
        assert_eq!(normalize_url_input("example.org:8080/video", Some(&protocols)), Some("https://example.org:8080/video".into()));
        assert_eq!(normalize_url_input("   ", Some(&protocols)), None);
        let existing = std::env::current_dir().unwrap();
        assert_eq!(normalize_url_input(&existing.to_string_lossy(), Some(&protocols)), Some(existing.to_string_lossy().into_owned()));
    }
}
