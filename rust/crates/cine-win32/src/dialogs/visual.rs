//! Rendering and pointer handling for the native GTK-equivalent dialog surface.
//! Standard HWND controls retain keyboard/accessibility semantics. Events from
//! subclasses are queued: no modal menu/picker runs while Dialog is borrowed.
use super::*;

/// The fixed header is an opaque sibling above scrolling controls. Let hit
/// testing reach the dialog so its caption dragging/resizing still works.
pub(super) unsafe extern "system" fn header_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,_data:usize)->LRESULT {
    if msg==WM_NCHITTEST {return HTTRANSPARENT as isize;}
    if msg==WM_NCDESTROY {RemoveWindowSubclass(hwnd,Some(header_proc),4);}
    DefSubclassProc(hwnd,msg,wp,lp)
}

/// WM_SETTEXT on a single-line EDIT need not emit EN_CHANGE. Read the real
/// HWND text after default processing as well as on normal user notifications.
/// This path holds no Dialog borrow and is safe for synchronous automation.
pub(super) unsafe fn sync_url_accept(owner:HWND) {
    let edit=GetDlgItem(owner,URL as i32);let accept=GetDlgItem(owner,ACCEPT as i32);
    if edit.is_null() || accept.is_null() {return;}
    let length=GetWindowTextLengthW(edit).clamp(0,65535) as usize;let mut text=vec![0u16;length+1];
    let length=GetWindowTextW(edit,text.as_mut_ptr(),text.len() as i32).max(0) as usize;
    let enabled=!String::from_utf16_lossy(&text[..length]).trim().is_empty();
    if (IsWindowEnabled(accept)!=0)!=enabled {EnableWindow(accept,enabled as i32);InvalidateRect(accept,null(),0);}
}
pub(super) unsafe extern "system" fn url_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,_data:usize)->LRESULT {
    if msg==WM_NCDESTROY {RemoveWindowSubclass(hwnd,Some(url_proc),3);return DefSubclassProc(hwnd,msg,wp,lp);}
    let result=DefSubclassProc(hwnd,msg,wp,lp);
    if msg==WM_SETTEXT {let owner=GetParent(hwnd);sync_url_accept(owner);PostMessageW(owner,WAKE,0,0);}
    result
}

/// Keep the system COMBOBOX for keyboard navigation, type-ahead and UIA. Only
/// its pixels are replaced; the popup remains the native owner-drawn list.
pub(super) unsafe extern "system" fn combo_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,_data:usize)->LRESULT {
    if msg==WM_NCDESTROY {RemoveWindowSubclass(hwnd,Some(combo_proc),2);return DefSubclassProc(hwnd,msg,wp,lp);}
    if matches!(msg,WM_PAINT|WM_PRINTCLIENT) {
        let mut ps:PAINTSTRUCT=zeroed();let dc=if msg==WM_PAINT{BeginPaint(hwnd,&mut ps)}else{wp as HDC};
        let saved=SaveDC(dc);let mut rect:RECT=zeroed();GetClientRect(hwnd,&mut rect);
        let brush=GetPropW(GetParent(hwnd),wide("Cine.Dialog.FieldBrush").as_ptr()) as HBRUSH;
        FillRect(dc,&rect,brush);let dpi=GetDpiForWindow(hwnd).max(96) as i32;let px=|n:i32|(n*dpi+48)/96;
        let enabled=IsWindowEnabled(hwnd)!=0;let foreground=if enabled{FG}else{0x009c9c9f};
        let border=CreateSolidBrush(if GetFocus()==hwnd{FG}else{0x005b5959});FrameRect(dc,&rect,border);DeleteObject(border);
        let selected=SendMessageW(hwnd,CB_GETCURSEL,0,0);
        if selected>=0 {
            let length=SendMessageW(hwnd,CB_GETLBTEXTLEN,selected as usize,0).max(0) as usize;let mut text=vec![0u16;length+1];
            SendMessageW(hwnd,CB_GETLBTEXT,selected as usize,text.as_mut_ptr() as isize);
            SelectObject(dc,SendMessageW(hwnd,WM_GETFONT,0,0) as HFONT);SetTextColor(dc,foreground);SetBkColor(dc,FIELD_BG);SetBkMode(dc,TRANSPARENT as i32);
            let mut bounds=RECT{left:px(8),top:0,right:rect.right-px(28),bottom:rect.bottom};DrawTextW(dc,text.as_ptr(),length as i32,&mut bounds,DT_SINGLELINE|DT_VCENTER|DT_END_ELLIPSIS|DT_NOPREFIX);
        }
        let pen=CreatePen(PS_SOLID,px(1).max(1),foreground);let old=SelectObject(dc,pen);let x=rect.right-px(15);let y=(rect.top+rect.bottom)/2;
        MoveToEx(dc,x-px(4),y-px(2),null_mut());LineTo(dc,x,y+px(2));LineTo(dc,x+px(4),y-px(2));SelectObject(dc,old);DeleteObject(pen);
        if GetFocus()==hwnd && SendMessageW(hwnd,CB_GETDROPPEDSTATE,0,0)==0 && SendMessageW(hwnd,WM_QUERYUISTATE,0,0)&UISF_HIDEFOCUS as isize==0 {let mut focus=rect;InflateRect(&mut focus,-px(3),-px(3));DrawFocusRect(dc,&focus);}
        RestoreDC(dc,saved);if msg==WM_PAINT{EndPaint(hwnd,&ps);}return 0;
    }
    if msg==WM_ERASEBKGND {return 1;}
    let result=DefSubclassProc(hwnd,msg,wp,lp);
    if matches!(msg,WM_SETFOCUS|WM_KILLFOCUS|WM_ENABLE|WM_UPDATEUISTATE|CB_SETCURSEL|CB_SHOWDROPDOWN) {InvalidateRect(hwnd,null(),0);}
    result
}

pub(super) unsafe extern "system" fn list_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,_data:usize)->LRESULT {
    if msg==WM_NCDESTROY {RemoveWindowSubclass(hwnd,Some(list_proc),1);return DefSubclassProc(hwnd,msg,wp,lp);}
    // Capture notifications can arrive synchronously while Dialog is borrowed.
    let queue=GetPropW(GetParent(hwnd),wide("Cine.Dialog.Queue").as_ptr()) as *const RefCell<VecDeque<Event>>;
    if let Some(queue)=queue.as_ref() {
        let x=(lp as u16) as i16 as i32;let y=((lp>>16) as u16) as i16 as i32;
        match msg {
            WM_LBUTTONDOWN|WM_LBUTTONUP|WM_MOUSEMOVE|WM_CAPTURECHANGED|WM_CANCELMODE=>{queue.borrow_mut().push_back(Event::Pointer(msg,x,y));PostMessageW(GetParent(hwnd),WAKE,0,0);if msg!=WM_MOUSEMOVE{return 0;}}
            WM_CONTEXTMENU=>{queue.borrow_mut().push_back(Event::Context(x,y));PostMessageW(GetParent(hwnd),WAKE,0,0);return 0;}
            WM_KEYDOWN if wp==VK_DELETE as usize=>{queue.borrow_mut().push_back(Event::Command(REMOVE,0));PostMessageW(GetParent(hwnd),WAKE,0,0);return 0;}
            _=>{}
        }
    }
    DefSubclassProc(hwnd,msg,wp,lp)
}

unsafe fn track_menu(owner:HWND,items:Vec<(usize,&str,bool)>,x:i32,y:i32)->usize {
    let items=items.into_iter().map(|(id,label,enabled)|crate::menu::Item{id,label:tr(label).replace('&',"&&"),shortcut:String::new(),checked:false,enabled}).collect();
    match crate::menu::Popup::new(owner,items){Ok(menu)=>menu.track(x,y,crate::i18n::is_rtl()),Err(error)=>{eprintln!("Popup: {error}");0}}
}

/// This function is called by the outer pump, after all state borrows ended.
/// File/color/font/menu dialogs pump the owner thread, so borrowed state must
/// never cross one of those calls.
pub(super) unsafe fn dispatch_event(state:&RefCell<Dialog>,event:Event) {
    match event {
        Event::UrlDialog=>{
            let (owner,snapshot)={let d=state.borrow();(d.hwnd,d.snapshot.clone())};
            let actions=show(owner,Kind::Url{append:true},&snapshot);
            let mut d=state.borrow_mut();for action in actions {if let Action::Open(paths,append)=action{d.open_live(&paths,append);}else{d.actions.push(action);}}d.refresh_playlist();
        }
        Event::AddMenu=>{
            let owner=state.borrow().hwnd;let mut at=POINT{x:18,y:48};ClientToScreen(owner,&mut at);
            let id=track_menu(owner,vec![(ADD_FILES,"Add Files",true),(ADD_FOLDER,"Add Folder",true),(ADD_URL,"Add URL",true)],at.x,at.y);
            if id!=0 {dispatch_event(state,Event::Command(id,0));}
        }
        Event::Context(mut x,mut y)=>{
            let (owner,list,kind,local,can_up,can_down)={
                let d=state.borrow();let list=d.item(LIST);
                if x!=-1||y!=-1 {let mut pt=POINT{x,y};ScreenToClient(list,&mut pt);let hit=SendMessageW(list,LB_ITEMFROMPOINT,0,((pt.y as u16 as u32)<<16|pt.x as u16 as u32) as isize);if (hit as usize>>16)!=0{return;}SendMessageW(list,LB_SETCURSEL,hit as usize&0xffff,0);}
                let Some(n)=d.selected() else{return;};
                let path=if matches!(d.kind,Kind::Playlist){d.playlist.get(n).map(|r|r.path.as_str())}else{d.history.get(n).map(|r|r.path.as_str())};
                (d.hwnd,list,d.kind,path.is_some_and(cine_core::is_local_path),n>0,n+1<d.playlist.len())
            };
            if x==-1&&y==-1 {let selected=SendMessageW(list,LB_GETCURSEL,0,0);let mut r:RECT=zeroed();SendMessageW(list,LB_GETITEMRECT,selected as usize,(&mut r as *mut RECT) as isize);let mut p=POINT{x:r.left+24,y:r.bottom};ClientToScreen(list,&mut p);x=p.x;y=p.y;}
            let mut items=vec![(PLAY,"Play",true),(LOCATION,"Open Item Location",local)];
            if matches!(kind,Kind::Playlist){items.extend([(UP,"Move Up",can_up),(DOWN,"Move Down",can_down)]);}
            items.extend([(0,"",false),(REMOVE,if matches!(kind,Kind::Playlist){"Remove from Playlist"}else{"Remove from History"},true)]);
            let id=track_menu(owner,items,x,y);
            if id!=0{dispatch_event(state,Event::Command(id,0));}
        }
        Event::Command(id,_) if matches!(id,ADD_FILES|ADD_FOLDER|EXPORT|CLEAR)=>{
            let owner=state.borrow().hwnd;
            match id {
                ADD_FILES=>if let Some(paths)=open_files(owner){state.borrow().open_live(&paths,true);},
                ADD_FOLDER=>if let Some(path)=choose_folder(owner){state.borrow().open_live(&[path],true);},
                EXPORT=>if let Some(path)=save_path(owner){let mut d=state.borrow_mut();let entries:Vec<cine_core::PlaylistEntry>=d.value("playlist").as_array().into_iter().flatten().filter_map(|v|serde_json::from_value(v.clone()).ok()).collect();match std::fs::write(path,cine_core::export_m3u(&entries)){Ok(())=>d.status(&tr("Playlist saved")),Err(error)=>d.status(&error.to_string())}},
                CLEAR=>if MessageBoxW(owner,wide(&tr("This will permanently remove all watch history.")).as_ptr(),wide(&tr("Clear Watch History?")).as_ptr(),MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2)==IDYES {let mut d=state.borrow_mut();d.actions.push(Action::ClearHistory);d.history.clear();d.populate_history();},
                _=>{}
            }
        }
        Event::Command(id,_) if id>=PICK_FIELD&&id<PICK_FIELD+state.borrow().fields.len()=>{
            let n=id-PICK_FIELD;let (owner,kind,text)={let d=state.borrow();(d.hwnd,d.fields[n].kind.clone(),d.text(FIRST_FIELD+n))};
            let value=match kind {
                FieldType::Color=>{let(rgb,alpha)=parse_color(&text).unwrap_or((FG,255));color::choose(owner,rgb,alpha).map(|(c,alpha)|json!(format!("#{:02x}{:02x}{:02x}{:02x}",alpha,c&255,(c>>8)&255,(c>>16)&255)))},
                FieldType::Font=>{let mut font:LOGFONTW=zeroed();let family=text.strip_suffix(" Semibold").or_else(||text.strip_suffix(" Bold")).or_else(||text.strip_suffix(" Italic")).unwrap_or(&text);for(dst,src)in font.lfFaceName.iter_mut().take(31).zip(family.encode_utf16()){*dst=src;}font.lfWeight=if text.ends_with("Semibold"){600}else if text.ends_with("Bold"){700}else{400};font.lfItalic=text.ends_with("Italic") as u8;font.lfHeight=-14;let mut chooser:CHOOSEFONTW=zeroed();chooser.lStructSize=size_of::<CHOOSEFONTW>() as u32;chooser.hwndOwner=owner;chooser.lpLogFont=&mut font;chooser.Flags=CF_SCREENFONTS|CF_INITTOLOGFONTSTRUCT|CF_NOSIZESEL;if ChooseFontW(&mut chooser)!=0{let end=font.lfFaceName.iter().position(|c|*c==0).unwrap_or(32);let mut name=String::from_utf16_lossy(&font.lfFaceName[..end]);if font.lfWeight>=700{name.push_str(" Bold");}else if font.lfWeight>=600{name.push_str(" Semibold");}if font.lfItalic!=0{name.push_str(" Italic");}Some(json!(name))}else{None}},
                _=>None,
            };if let Some(value)=value{state.borrow_mut().write_field(n,value);}
        }
        other=>state.borrow_mut().handle(other),
    }
}

impl Dialog {
    fn reflow_y(&self,y:i32)->i32 {y+self.reflow.iter().filter(|(at,_)|y>=*at).map(|(_,extra)|extra).sum::<i32>()}
    pub(super) unsafe fn sync_preferences(&mut self){
        for(key,prop)in [("subtitle-color","sub-color"),("subtitle-font","sub-font"),("subtitle-bg-color","sub-back-color"),("audio-languages","alang"),("subtitle-languages","slang")]{let value=self.value(prop);let text=value.as_str().map(str::to_owned).or_else(||value.as_array().map(|a|a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(",")));if let Some(text)=text{let _=self.snapshot.settings.set_string(key,&text);}}
        if let Some(scale)=self.value("sub-scale").as_f64(){let _=self.snapshot.settings.set_double("subtitle-scale",scale.clamp(0.1,3.0));}
        for(key,prop)in [("save-video-position","save-position-on-quit"),("auto-window-resize","auto-window-resize")]{let v=self.value(prop);if let Some(b)=v.as_bool().or_else(||v.as_str().map(|s|s=="yes")){let _=self.snapshot.settings.set_boolean(key,b);}}
        if let Some(style)=self.value("sub-border-style").as_str(){let _=self.snapshot.settings.set_boolean("subtitle-bg",style=="background-box");}
    }
    pub(super) unsafe fn sync_resets(&self){
        for(n,field)in self.fields.iter().enumerate(){let h=self.item(RESET_FIELD+n);if !h.is_null(){EnableWindow(h,(field.value!=field.default) as i32);InvalidateRect(h,null(),0);}}
        if matches!(self.kind,Kind::Preferences){let enabled=self.fields.iter().find(|f|f.key=="subtitle-bg").is_some_and(|f|f.value.as_bool()==Some(true));if let Some(n)=self.fields.iter().position(|f|f.key=="subtitle-bg-color"){EnableWindow(self.item(FIRST_FIELD+n),enabled as i32);EnableWindow(self.item(PICK_FIELD+n),enabled as i32);}}
    }
    pub(super) unsafe fn empty_state(&self){
        if !matches!(self.kind,Kind::Playlist|Kind::History){return;}
        let empty=self.rows.is_empty();ShowWindow(self.item(LIST),if empty{SW_HIDE}else{SW_SHOW});ShowWindow(self.item(EMPTY),if empty{SW_SHOW}else{SW_HIDE});
        let label=if self.history_rx.is_some(){tr("Loading…")}else if matches!(self.kind,Kind::History){tr("No Watch History")}else{tr("No Results Found")};SetWindowTextW(self.item(EMPTY),wide(&label).as_ptr());
        ShowWindow(self.item(LOAD_ALL),if matches!(self.kind,Kind::History)&&!self.all&&self.history.len()>100{SW_SHOW}else{SW_HIDE});
    }
    pub(super) unsafe fn arrange(&mut self,cw:i32,ch:i32){
        let scale=|n:i32|n*self.dpi/96;let list_kind=matches!(self.kind,Kind::Playlist|Kind::History);
        if list_kind{
            ShowScrollBar(self.hwnd,SB_VERT,0);let top=if self.search_open&&matches!(self.kind,Kind::Playlist){100}else{58};
            let footer=if matches!(self.kind,Kind::History)&&!self.all&&self.history.len()>100{78}else{28};
            for c in &self.controls{let (x,y,w,h)=match c.id{
                LIST=>(12,top,cw-24,(ch-top-footer).max(1)),SEARCH=>(18,56,cw-36,32),CLOSE=>(cw-48,9,34,34),
                EMPTY=>((cw-260)/2,top+(ch-top-130).max(0)/2,260,112),LOAD_ALL=>((cw-180)/2,ch-64,180,34),
                STATUS=>(18,ch-25,cw-36,20),_=>(c.x,c.y,c.w,c.h)};
                MoveWindow(c.hwnd,scale(x),scale(y),scale(w.max(1)),scale(h),1);
                if c.id==SEARCH{ShowWindow(c.hwnd,if self.search_open{SW_SHOW}else{SW_HIDE});}
            }self.empty_state();return;
        }
        // Measure wrapped help text against the actual card width and reserve
        // extra row space. Small owners also stack preference value controls.
        self.reflow.clear();self.arranged.clear();let mut help_heights=HashMap::new();let narrow=cw<430;
        if matches!(self.kind,Kind::Preferences) {
            let dc=GetDC(self.hwnd);let old=SelectObject(dc,self.font);
            for c in &self.controls {
                if c.id>=FIELD_HELP&&c.id<FIELD_HELP+self.fields.len() {
                    let text=wide(&self.text(c.id));let mut bounds=RECT{left:0,top:0,right:((cw-112).max(80)*self.dpi/96).max(1),bottom:0};
                    DrawTextW(dc,text.as_ptr(),-1,&mut bounds,DT_CALCRECT|DT_WORDBREAK|DT_NOPREFIX);
                    let height=((bounds.bottom*96+self.dpi-1)/self.dpi).max(c.h);help_heights.insert(c.id,height);
                    if height>c.h {self.reflow.push((c.y+c.h+8,height-c.h));}
                }
                if narrow&&c.id>=FIRST_FIELD&&c.id<FIRST_FIELD+self.fields.len()&&!matches!(self.fields[c.id-FIRST_FIELD].kind,FieldType::Bool|FieldType::Text)&&self.fields[c.id-FIRST_FIELD].key!="subtitle-bg-color" {self.reflow.push((c.y+44,18));}
            }
            SelectObject(dc,old);ReleaseDC(self.hwnd,dc);
        }
        // Positions include the fixed header already. The scroll range covers
        // only the body so short dialogs do not gain a spurious scrollbar.
        let viewport=(ch-58).max(1);let content=(self.reflow_y(self.content_height)-52+if matches!(self.kind,Kind::About|Kind::Shortcuts){48}else{0}).max(0);
        self.scroll=self.scroll.clamp(0,(content-viewport).max(0));
        let info=SCROLLINFO{cbSize:size_of::<SCROLLINFO>() as u32,fMask:SIF_RANGE|SIF_PAGE|SIF_POS,nMin:0,nMax:(content-1).max(0),nPage:viewport as u32,nPos:self.scroll,nTrackPos:0};SetScrollInfo(self.hwnd,SB_VERT,&info,1);
        let compact=matches!(self.kind,Kind::Options);let right=cw-28;

        for c in &self.controls{
            let mut x=c.x;let mut y=if c.bottom{ch-46}else{self.reflow_y(c.y)-self.scroll};let mut w=if c.stretch{(cw-x-24).max(80)}else{c.w};let mut h=c.h;
            if c.id==CLOSE{x=cw-48;y=9;w=34;h=34;}
            if c.id==HEADER_SURFACE{x=0;y=0;w=cw;h=52;}
            if matches!(self.kind,Kind::About|Kind::Shortcuts)&&!matches!(c.id,CLOSE|HEADER_SURFACE){y+=48;}
            if matches!(self.kind,Kind::Url{..})&&c.id==URL{w=cw-36;}
            if c.id==RESET_ALL{x=18;w=cw-36;}
            if c.id==CONFIG{x=24;w=cw-48;}
            if c.id>=FIELD_HELP&&c.id<FIELD_HELP+self.fields.len(){x=34;w=(cw-112).max(80);h=help_heights.get(&c.id).copied().unwrap_or(c.h);}
            if c.id>=FIELD_LABEL&&c.id<FIELD_LABEL+self.fields.len(){let n=c.id-FIELD_LABEL;let f=&self.fields[n];x=if compact{58}else{32};w=if matches!(f.kind,FieldType::Text)||(!compact&&narrow){cw-x-32}else if compact{(right-164-x).max(40)}else{(right-216-x).max(60)};h=if compact{34}else{28};}
            if c.id>=FIRST_FIELD&&c.id<FIRST_FIELD+self.fields.len(){let f=&self.fields[c.id-FIRST_FIELD];match f.kind{
                FieldType::Bool=>{x=24;w=cw-48;h=c.h-1;if let Some(help)=help_heights.get(&(FIELD_HELP+c.id-FIRST_FIELD)){h+=(*help-36).max(0);}}
                FieldType::Text=>{x=32;y+=30;w=cw-64;h=30;}
                FieldType::Number{..}=>{x=right-150;w=54;h=30;if !compact&&narrow{y+=28;}}
                FieldType::Choice(_)=>{x=right-156;w=156;if !compact&&narrow{y+=28;}}
                FieldType::Color|FieldType::Font=>{x=right-208;w=128;h=30;if !compact&&narrow{y+=28;}}
            }}
            if c.id>=RESET_FIELD&&c.id<RESET_FIELD+self.fields.len(){x=if compact{18}else{right-30};w=30;h=30;}
            if c.id>=MINUS_FIELD&&c.id<MINUS_FIELD+self.fields.len(){x=right-92;w=42;h=30;}
            if c.id>=PLUS_FIELD&&c.id<PLUS_FIELD+self.fields.len(){x=right-46;w=42;h=30;}
            if c.id>=PICK_FIELD&&c.id<PICK_FIELD+self.fields.len(){x=right-76;w=38;h=30;}
            if matches!(c.id,130|133){x=right-108;w=48;}
            if matches!(c.id,131|134){x=right-52;w=48;}
            if matches!(c.id,132|135){x=18;w=30;}
            if !compact&&narrow&&((c.id>=RESET_FIELD&&c.id<RESET_FIELD+self.fields.len())||(c.id>=MINUS_FIELD&&c.id<MINUS_FIELD+self.fields.len())||(c.id>=PLUS_FIELD&&c.id<PLUS_FIELD+self.fields.len())||(c.id>=PICK_FIELD&&c.id<PICK_FIELD+self.fields.len())){y+=28;}
            let background_color=self.fields.iter().position(|f|f.key=="subtitle-bg-color");
            if matches!(self.kind,Kind::Preferences)&&background_color.is_some_and(|n|c.id==FIELD_LABEL+n||c.id==FIRST_FIELD+n){ShowWindow(c.hwnd,SW_HIDE);continue;}
            if matches!(self.kind,Kind::Preferences)&&background_color.is_some_and(|n|c.id==PICK_FIELD+n){x=right-88;y=self.reflow_y(c.y)-self.scroll+6;w=34;h=34;}
            if compact&&c.id==0{x=58;w=(right-116-x).max(40);}
            if matches!(self.kind,Kind::Preferences)&&background_color.is_some_and(|n|c.id==PICK_FIELD+n){SetWindowPos(c.hwnd,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);}
            if c.id>=FIELD_HELP&&c.id<FIELD_HELP+self.fields.len(){SetWindowPos(c.hwnd,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);}
            self.arranged.insert(c.hwnd as usize,(y,h));
            // Keep tab stops alive, but put fully clipped children above the
            // client boundary. Empty window regions alone still leave visible
            // control pixels on the tested Windows/DWM path.
            let physical_y=if !matches!(c.id,CLOSE|HEADER_SURFACE)&&y+h<=52 {-h-2}else{y};
            MoveWindow(c.hwnd,scale(x),scale(physical_y),scale(w.max(1)),scale(h),0);
            // Child windows otherwise paint over the fixed header when scrolled.
            // A region clips pixels while retaining visible/tab-stop semantics.
            let clip=CreateRectRgn(0,scale((52-y).clamp(0,h.max(0))),scale(w.max(1)),scale(h));
            if SetWindowRgn(c.hwnd,if matches!(c.id,CLOSE|HEADER_SURFACE){null_mut()}else{clip},1)==0 || matches!(c.id,CLOSE|HEADER_SURFACE) {DeleteObject(clip);}
            InvalidateRect(c.hwnd,null(),1);
        }
        // Sibling clipping provides a hard boundary even for partially visible
        // controls. The close button remains above the opaque header surface.
        for id in [HEADER_SURFACE,CLOSE] {let h=self.item(id);if !h.is_null(){SetWindowPos(h,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);InvalidateRect(h,null(),1);}}
        self.sync_resets();
    }
    pub(super) unsafe fn paint_surface(&mut self){
        let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(self.hwnd,&mut ps);let mut r:RECT=zeroed();GetClientRect(self.hwnd,&mut r);
        FillRect(dc,&r,self.brush);let px=|n:i32|n*self.dpi/96;
        // Preferences groups follow the exact row grouping of preferences.blp.
        for(top,bottom)in &self.groups{let card=RECT{left:px(24),right:r.right-px(24),top:px(self.reflow_y(*top)-self.scroll-4),bottom:px(self.reflow_y(*bottom)-self.scroll)};let brush=CreateSolidBrush(CARD);let old=SelectObject(dc,brush);let pen=CreatePen(PS_SOLID,1,0x00131315);let oldpen=SelectObject(dc,pen);RoundRect(dc,card.left,card.top,card.right,card.bottom,px(16),px(16));SelectObject(dc,oldpen);SelectObject(dc,old);DeleteObject(pen);DeleteObject(brush);}
        if matches!(self.kind,Kind::Preferences) {
            let pen=CreatePen(PS_SOLID,1,0x00404042);let old=SelectObject(dc,pen);
            let mut rows:Vec<i32>=self.controls.iter().filter(|c|c.id>=FIRST_FIELD&&c.id<FIRST_FIELD+self.fields.len()).map(|c|c.y).collect();rows.sort_unstable();rows.dedup();
            for y in rows {if self.groups.iter().any(|(top,bottom)|y>*top&&y<*bottom){let y=px(self.reflow_y(y)-self.scroll)-1;MoveToEx(dc,px(32),y,null_mut());LineTo(dc,r.right-px(32),y);}}
            SelectObject(dc,old);DeleteObject(pen);
        }
        let header=RECT{left:0,top:0,right:r.right,bottom:px(52)};self.paint_header(dc,&header);
        EndPaint(self.hwnd,&ps);
    }
    unsafe fn paint_header(&mut self,dc:HDC,r:&RECT){
        FillRect(dc,r,self.brush);let px=|n:i32|n*self.dpi/96;
        let title=self.kind.title();
        if let Some(p)=&mut self.painter{let bounds=RECT{left:px(if matches!(self.kind,Kind::Playlist){138}else{64}),right:r.right-px(58),top:px(8),bottom:px(43)};p.text(self.hwnd,dc,&bounds,&tr(title),16,true,true,0xffe5e5e5);}
    }
    pub(super) unsafe fn draw_item(&mut self,draw:&DRAWITEMSTRUCT)->LRESULT{
        if draw.CtlID==HEADER_SURFACE as u32 {self.paint_header(draw.hDC,&draw.rcItem);return 1;}
        if draw.CtlType==ODT_COMBOBOX {
            let dc=draw.hDC;let saved=SaveDC(dc);let selected=draw.itemState&ODS_SELECTED!=0;
            let brush=CreateSolidBrush(if selected{0x0046464c}else{FIELD_BG});FillRect(dc,&draw.rcItem,brush);DeleteObject(brush);
            SetTextColor(dc,if draw.itemState&ODS_DISABLED!=0{0x009c9c9f}else{FG});SetBkColor(dc,FIELD_BG);SetBkMode(dc,TRANSPARENT as i32);SelectObject(dc,self.font);
            if draw.itemID!=u32::MAX {let length=SendMessageW(draw.hwndItem,CB_GETLBTEXTLEN,draw.itemID as usize,0).max(0) as usize;let mut text=vec![0u16;length+1];SendMessageW(draw.hwndItem,CB_GETLBTEXT,draw.itemID as usize,text.as_mut_ptr() as isize);let mut bounds=draw.rcItem;bounds.left+=8*self.dpi/96;bounds.right-=8*self.dpi/96;DrawTextW(dc,text.as_ptr(),length as i32,&mut bounds,DT_SINGLELINE|DT_VCENTER|DT_END_ELLIPSIS|DT_NOPREFIX);}
            if draw.itemState&ODS_FOCUS!=0&&draw.itemState&ODS_NOFOCUSRECT==0{let mut focus=draw.rcItem;InflateRect(&mut focus,-2,-2);DrawFocusRect(dc,&focus);}
            RestoreDC(dc,saved);return 1;
        }
        if draw.CtlID==LIST as u32 {self.draw_row(draw);return 1;}
        let id=draw.CtlID as usize;
        if id>=FIRST_FIELD&&id<FIRST_FIELD+self.fields.len()&&matches!(self.fields[id-FIRST_FIELD].kind,FieldType::Bool){
            let field=&self.fields[id-FIRST_FIELD];let on=field.value.as_bool().unwrap_or(false);let px=|n:i32|n*self.dpi/96;let r=draw.rcItem;
            let card=CreateSolidBrush(CARD);FillRect(draw.hDC,&r,card);DeleteObject(card);
            if let Some(p)=&mut self.painter{let title={let length=GetWindowTextLengthW(draw.hwndItem).max(0) as usize;let mut b=vec![0u16;length+1];GetWindowTextW(draw.hwndItem,b.as_mut_ptr(),b.len() as i32);String::from_utf16_lossy(&b[..length])};let help=self.controls.iter().any(|c|c.id==FIELD_HELP+id-FIRST_FIELD);let text=RECT{left:r.left+px(10),top:r.top,right:r.right-px(if field.key=="subtitle-bg"{104}else{62}),bottom:if help{r.top+px(36)}else{r.bottom}};p.text(draw.hwndItem,draw.hDC,&text,&title,14,false,false,0xffe5e5e5);}
            let rect=RECT{left:r.right-px(54),right:r.right-px(12),top:(r.top+r.bottom)/2-px(12),bottom:(r.top+r.bottom)/2+px(12)};
            let brush=CreateSolidBrush(if on{FG}else{0x00575759});let old=SelectObject(draw.hDC,brush);let pen=CreatePen(PS_SOLID,1,if on{FG}else{0x00575759});let oldp=SelectObject(draw.hDC,pen);RoundRect(draw.hDC,rect.left,rect.top,rect.right,rect.bottom,px(24),px(24));SelectObject(draw.hDC,oldp);SelectObject(draw.hDC,old);DeleteObject(pen);DeleteObject(brush);
            let knob=CreateSolidBrush(if on{0x00151517}else{FG});let old=SelectObject(draw.hDC,knob);let x=if on{rect.right-px(21)}else{rect.left+px(3)};Ellipse(draw.hDC,x,rect.top+px(3),x+px(18),rect.bottom-px(3));SelectObject(draw.hDC,old);DeleteObject(knob);
            if draw.itemState&ODS_FOCUS!=0{let mut focus=r;InflateRect(&mut focus,-px(3),-px(3));DrawFocusRect(draw.hDC,&focus);}return 1;
        }
        if id>=PICK_FIELD&&id<PICK_FIELD+self.fields.len()&&self.fields[id-PICK_FIELD].key=="subtitle-bg-color" {
            let(rgb,_)=parse_color(self.fields[id-PICK_FIELD].value.as_str().unwrap_or("#97000000")).unwrap_or((FG,255));
            let dc=draw.hDC;FillRect(dc,&draw.rcItem,self.card_brush);let px=|n:i32|n*self.dpi/96;let r=draw.rcItem;
            let fill=CreateSolidBrush(rgb);let old=SelectObject(dc,fill);let pen=CreatePen(PS_SOLID,px(1).max(1),if draw.itemState&ODS_DISABLED!=0{0x00606062}else{FG});let oldpen=SelectObject(dc,pen);
            RoundRect(dc,r.left+px(4),r.top+px(4),r.right-px(4),r.bottom-px(4),px(8),px(8));SelectObject(dc,oldpen);SelectObject(dc,old);DeleteObject(pen);DeleteObject(fill);
            if draw.itemState&ODS_FOCUS!=0&&draw.itemState&ODS_NOFOCUSRECT==0 {let mut focus=r;InflateRect(&mut focus,-px(1),-px(1));DrawFocusRect(dc,&focus);}return 1;
        }
        if id==EMPTY{
            if let Some(p)=&mut self.painter{let r=draw.rcItem;let center=(r.left+r.right)/2;let icon=RECT{left:center-24,top:r.top+8,right:center+24,bottom:r.top+56};p.image(draw.hDC,&icon,if matches!(self.kind,Kind::History){"document-open-recent-symbolic"}else{"system-search-symbolic"});let text=if self.history_rx.is_some(){tr("Loading…")}else if matches!(self.kind,Kind::History){tr("No Watch History")}else{tr("No Results Found")};let bounds=RECT{left:r.left,top:r.top+64,right:r.right,bottom:r.bottom};p.text(draw.hwndItem,draw.hDC,&bounds,&text,16,true,true,0xffb0b0b5);}return 1;
        }
        if let Some(p)=&mut self.painter{let icon=match id{HEADER_ADD=>Some("list-add-symbolic"),HEADER_SEARCH=>Some("system-search-symbolic"),EXPORT=>Some("document-save-symbolic"),CLEAR=>Some("edit-clear-all-symbolic"),CLOSE=>Some("window-close-symbolic"),130=>Some("object-rotate-left-symbolic"),131=>Some("object-rotate-right-symbolic"),133=>Some("object-flip-horizontal-symbolic"),134=>Some("object-flip-vertical-symbolic"),id if id>=RESET_FIELD&&id<RESET_FIELD+self.fields.len()||matches!(id,132|135)=>Some("edit-undo-symbolic"),_=>None};p.button(draw,icon,id==HEADER_SEARCH&&self.search_open);}1
    }
    unsafe fn draw_row(&mut self,draw:&DRAWITEMSTRUCT){
        let Some(row)=self.rows.get(draw.itemID as usize).copied() else{return;};let dc=draw.hDC;let r=draw.rcItem;let px=|n:i32|n*self.dpi/96;
        FillRect(dc,&r,self.brush);let selected=draw.itemState&ODS_SELECTED!=0;
        let playing=row.and_then(|n|self.playlist.get(n)).is_some_and(|r|r.playing)&&matches!(self.kind,Kind::Playlist);
        if let Some(n)=row{
            let brush=CreateSolidBrush(if selected||playing{0x0046464c}else{0x0029292c});let old=SelectObject(dc,brush);let pen=CreatePen(PS_SOLID,1,0x00111113);let oldpen=SelectObject(dc,pen);RoundRect(dc,r.left+px(2),r.top,r.right-px(2),r.bottom+px(1),px(12),px(12));SelectObject(dc,oldpen);SelectObject(dc,old);DeleteObject(pen);DeleteObject(brush);
            let(title,path)=if matches!(self.kind,Kind::Playlist){let Some(e)=self.playlist.get(n)else{return;};(e.title.clone(),e.path.clone())}else{let Some(e)=self.history.get(n)else{return;};(e.display_title(),e.path.clone())};
            if let Some(p)=&mut self.painter{
                let icon=if matches!(self.kind,Kind::History){None}else if !cine_core::is_local_path(&path){Some("cine-globe-symbolic")}else if PathBuf::from(&path).is_dir(){Some("cine-folder-symbolic")}else{Some("cine-applications-multimedia-symbolic")};
                let image=RECT{left:r.left+px(14),right:r.left+px(30),top:(r.top+r.bottom)/2-px(8),bottom:(r.top+r.bottom)/2+px(8)};if let Some(icon)=icon{p.image(dc,&image,icon);}
                let text=RECT{left:r.left+px(if matches!(self.kind,Kind::History){16}else{42}),right:r.right-px(44),top:r.top,bottom:r.bottom};p.text(draw.hwndItem,dc,&text,&title,14,playing,false,0xffe5e5e5);
                if matches!(self.kind,Kind::History)||playing{let suffix=RECT{left:r.right-px(30),right:r.right-px(14),top:image.top,bottom:image.bottom};p.image(dc,&suffix,if playing{"cine-playback-start-symbolic"}else{"edit-delete-symbolic"});}
            }
        }else{
            let len=SendMessageW(draw.hwndItem,LB_GETTEXTLEN,draw.itemID as usize,0).max(0) as usize;let mut text=vec![0u16;len+1];SendMessageW(draw.hwndItem,LB_GETTEXT,draw.itemID as usize,text.as_mut_ptr() as isize);if let Some(p)=&mut self.painter{let bounds=RECT{left:r.left+px(8),top:r.top+px(10),right:r.right,bottom:r.bottom};p.text(draw.hwndItem,dc,&bounds,&String::from_utf16_lossy(&text[..len]),13,true,false,0xffb5b5bc);}
        }
        if self.drag.as_ref().is_some_and(|d|d.active&&d.target==draw.itemID as usize){let marker=RECT{left:r.left+px(2),right:r.right-px(2),top:r.top,bottom:r.top+px(2)};let brush=CreateSolidBrush(FG);FillRect(dc,&marker,brush);DeleteObject(brush);}
        if draw.itemState&ODS_FOCUS!=0{let mut focus=r;InflateRect(&mut focus,-px(4),-px(4));DrawFocusRect(dc,&focus);}
    }
    pub(super) unsafe fn cancel_drag(&mut self)->bool {
        let canceled=self.drag.take().is_some();
        if canceled {if GetCapture()==self.item(LIST) {ReleaseCapture();}if matches!(self.kind,Kind::Playlist) {self.refresh_playlist();}InvalidateRect(self.item(LIST),null(),0);}
        canceled
    }
    pub(super) unsafe fn list_pointer(&mut self,msg:u32,x:i32,y:i32){
        let list=self.item(LIST);let hit=SendMessageW(list,LB_ITEMFROMPOINT,0,(((y as u16 as u32)<<16)|(x as u16 as u32)) as isize);let visible=(hit as usize&0xffff).min(self.rows.len().saturating_sub(1));
        let mut bounds:RECT=zeroed();GetClientRect(list,&mut bounds);
        let remove=matches!(self.kind,Kind::History)&&x>=bounds.right-44*self.dpi/96;
        let threshold=6*self.dpi/96;
        match msg{
            WM_LBUTTONDOWN=>{if self.cancel_drag(){return;}if (hit as usize>>16)!=0||self.rows.is_empty(){return;}SetFocus(list);SendMessageW(list,LB_SETCURSEL,visible,0);if let Some(n)=self.rows[visible]{if matches!(self.kind,Kind::Playlist){let row=&self.playlist[n];self.drag=Some(DragRow{id:row.id,path:row.path.clone(),index:row.index,x,y,target:visible,active:false,moved:false,remove:false});}else{self.drag=Some(DragRow{id:None,path:self.history[n].path.clone(),index:n,x,y,target:visible,active:false,moved:false,remove});}SetCapture(list);}}
            WM_MOUSEMOVE=>{if let Some(drag)=&mut self.drag{drag.moved|=(x-drag.x).abs()+(y-drag.y).abs()>threshold;drag.active=drag.moved&&matches!(self.kind,Kind::Playlist);drag.target=visible;if drag.active{let top=SendMessageW(list,LB_GETTOPINDEX,0,0).max(0) as usize;if y<16{SendMessageW(list,LB_SETTOPINDEX,top.saturating_sub(1),0);}else if y>bounds.bottom-16{SendMessageW(list,LB_SETTOPINDEX,(top+1).min(self.rows.len().saturating_sub(1)),0);}}InvalidateRect(list,null(),0);}}
            WM_LBUTTONUP=>{let drag=self.drag.take();if GetCapture()==list {ReleaseCapture();}if let Some(drag)=drag{
                if drag.active {if (hit as usize>>16)==0 {let source=self.playlist.iter().position(|r|drag.id.map_or(r.index==drag.index&&r.path==drag.path,|id|r.id==Some(id)));let target=self.rows.get(visible).copied().flatten();if let(Some(source),Some(target))=(source,target){self.move_row(source,target);}}}
                else if !drag.moved&&(x-drag.x).abs()+(y-drag.y).abs()<=threshold&&(hit as usize>>16)==0&&drag.remove==remove {
                    if let Some(n)=self.rows.get(visible).copied().flatten() {
                        let same=if matches!(self.kind,Kind::History){self.history.get(n).is_some_and(|r|n==drag.index&&r.path==drag.path)}else{self.playlist.get(n).is_some_and(|r|drag.id.map_or(r.index==drag.index&&r.path==drag.path,|id|r.id==Some(id)))};
                        if same {SendMessageW(list,LB_SETCURSEL,visible,0);if remove {self.remove();}else{self.play();}}
                    }
                }
            }if matches!(self.kind,Kind::Playlist) {self.refresh_playlist();}InvalidateRect(list,null(),0);}
            WM_CAPTURECHANGED|WM_CANCELMODE=>{self.cancel_drag();}
            _=>{}
        }
    }
    unsafe fn move_row(&mut self,source:usize,target:usize){
        let Some(source_row)=self.playlist.get(source)else{return;};let Some(target_row)=self.playlist.get(target)else{return;};
        let(Some(from),Some(to))=(self.resolve_playlist_row(source_row),self.resolve_playlist_row(target_row))else{return;};if from==to{return;}
        let mut list=self.value("playlist").as_array().cloned().unwrap_or_default();
        self.command(&["playlist-move",&from.to_string(),&(if from<to{to+1}else{to}).to_string()]);let row=list.remove(from);list.insert(to,row);self.snapshot.properties.insert("playlist".into(),json!(list));self.refresh_playlist();
    }
}
