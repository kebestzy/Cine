//! Rendering and pointer handling for the native GTK-equivalent dialog surface.
//! Standard HWND controls retain keyboard/accessibility semantics. Events from
//! subclasses are queued: no modal menu/picker runs while Dialog is borrowed.
use super::*;

pub(super) unsafe extern "system" fn list_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,_data:usize)->LRESULT {
    if msg==WM_NCDESTROY {RemoveWindowSubclass(hwnd,Some(list_proc),1);return DefSubclassProc(hwnd,msg,wp,lp);}
    // Capture notifications can arrive synchronously while Dialog is borrowed.
    let queue=GetPropW(GetParent(hwnd),wide("Cine.Dialog.Queue").as_ptr()) as *const RefCell<VecDeque<Event>>;
    if let Some(queue)=queue.as_ref() {
        let x=(lp as u16) as i16 as i32;let y=((lp>>16) as u16) as i16 as i32;
        match msg {
            WM_LBUTTONDOWN|WM_LBUTTONUP|WM_MOUSEMOVE|WM_CAPTURECHANGED|WM_CANCELMODE=>{queue.borrow_mut().push_back(Event::Pointer(msg,x,y));if msg!=WM_MOUSEMOVE{return 0;}}
            WM_CONTEXTMENU=>{queue.borrow_mut().push_back(Event::Context(x,y));return 0;}
            WM_KEYDOWN if wp==VK_DELETE as usize=>{queue.borrow_mut().push_back(Event::Command(REMOVE,0));return 0;}
            _=>{}
        }
    }
    DefSubclassProc(hwnd,msg,wp,lp)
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
            let menu=CreatePopupMenu();for (id,text) in [(ADD_FILES,"Add Files"),(ADD_FOLDER,"Add Folder"),(ADD_URL,"Add URL")]{AppendMenuW(menu,MF_STRING,id,wide(&tr(text)).as_ptr());}
            let id=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY,at.x,at.y,0,owner,null()) as usize;DestroyMenu(menu);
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
            let menu=CreatePopupMenu();
            for (id,text,enabled) in [(PLAY,"Play",true),(LOCATION,"Open Item Location",local)]{AppendMenuW(menu,MF_STRING|if enabled{0}else{MF_GRAYED},id,wide(&tr(text)).as_ptr());}
            if matches!(kind,Kind::Playlist){for (id,text,enabled) in [(UP,"Move Up",can_up),(DOWN,"Move Down",can_down)]{AppendMenuW(menu,MF_STRING|if enabled{0}else{MF_GRAYED},id,wide(&tr(text)).as_ptr());}}
            AppendMenuW(menu,MF_SEPARATOR,0,null());AppendMenuW(menu,MF_STRING,REMOVE,wide(&tr(if matches!(kind,Kind::Playlist){"Remove from Playlist"}else{"Remove from History"})).as_ptr());
            let id=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY,x,y,0,owner,null()) as usize;DestroyMenu(menu);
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
                FieldType::Color=>{let(rgb,alpha)=parse_color(&text).unwrap_or((FG,255));let mut custom=[0u32;16];let mut chooser:CHOOSECOLORW=zeroed();chooser.lStructSize=size_of::<CHOOSECOLORW>() as u32;chooser.hwndOwner=owner;chooser.rgbResult=rgb;chooser.lpCustColors=custom.as_mut_ptr();chooser.Flags=CC_FULLOPEN|CC_RGBINIT;if ChooseColorW(&mut chooser)!=0{let c=chooser.rgbResult;Some(json!(format!("#{:02x}{:02x}{:02x}{:02x}",alpha,c&255,(c>>8)&255,(c>>16)&255)))}else{None}},
                FieldType::Font=>{let mut font:LOGFONTW=zeroed();let family=text.strip_suffix(" Semibold").or_else(||text.strip_suffix(" Bold")).or_else(||text.strip_suffix(" Italic")).unwrap_or(&text);for(dst,src)in font.lfFaceName.iter_mut().take(31).zip(family.encode_utf16()){*dst=src;}font.lfWeight=if text.ends_with("Semibold"){600}else if text.ends_with("Bold"){700}else{400};font.lfItalic=text.ends_with("Italic") as u8;font.lfHeight=-16;let mut chooser:CHOOSEFONTW=zeroed();chooser.lStructSize=size_of::<CHOOSEFONTW>() as u32;chooser.hwndOwner=owner;chooser.lpLogFont=&mut font;chooser.Flags=CF_SCREENFONTS|CF_INITTOLOGFONTSTRUCT|CF_NOSIZESEL;if ChooseFontW(&mut chooser)!=0{let end=font.lfFaceName.iter().position(|c|*c==0).unwrap_or(32);let mut name=String::from_utf16_lossy(&font.lfFaceName[..end]);if font.lfWeight>=700{name.push_str(" Bold");}else if font.lfWeight>=600{name.push_str(" Semibold");}if font.lfItalic!=0{name.push_str(" Italic");}Some(json!(name))}else{None}},
                _=>None,
            };if let Some(value)=value{state.borrow_mut().write_field(n,value);}
        }
        other=>state.borrow_mut().handle(other),
    }
}

impl Dialog {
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
        let empty=self.rows.is_empty();ShowWindow(self.item(EMPTY),if empty{SW_SHOW}else{SW_HIDE});
        let label=if self.history_rx.is_some(){tr("Loading…")}else if matches!(self.kind,Kind::History){tr("No Watch History")}else{tr("No Results Found")};SetWindowTextW(self.item(EMPTY),wide(&label).as_ptr());
        ShowWindow(self.item(LOAD_ALL),if matches!(self.kind,Kind::History)&&!self.all&&self.history.len()>100{SW_SHOW}else{SW_HIDE});
    }
    pub(super) unsafe fn arrange(&mut self,cw:i32,ch:i32){
        let scale=|n:i32|n*self.dpi/96;let list_kind=matches!(self.kind,Kind::Playlist|Kind::History);
        if list_kind{
            ShowScrollBar(self.hwnd,SB_VERT,0);let top=if self.search_open&&matches!(self.kind,Kind::Playlist){100}else{58};
            for c in &self.controls{let (x,y,w,h)=match c.id{
                LIST=>(12,top,cw-24,(ch-top-28).max(60)),SEARCH=>(18,56,cw-36,32),CLOSE=>(cw-48,9,34,34),
                EMPTY=>((cw-260)/2,top+(ch-top-130).max(0)/2,260,112),LOAD_ALL=>((cw-180)/2,ch-64,180,34),
                STATUS=>(18,ch-25,cw-36,20),_=>(c.x,c.y,c.w,c.h)};
                MoveWindow(c.hwnd,scale(x),scale(y),scale(w.max(1)),scale(h),1);
                if c.id==SEARCH{ShowWindow(c.hwnd,if self.search_open{SW_SHOW}else{SW_HIDE});}
            }self.empty_state();return;
        }
        let viewport=(ch-58).max(1);self.scroll=self.scroll.clamp(0,(self.content_height-viewport).max(0));
        let info=SCROLLINFO{cbSize:size_of::<SCROLLINFO>() as u32,fMask:SIF_RANGE|SIF_PAGE|SIF_POS,nMin:0,nMax:self.content_height-1,nPage:viewport as u32,nPos:self.scroll,nTrackPos:0};SetScrollInfo(self.hwnd,SB_VERT,&info,1);
        let compact=matches!(self.kind,Kind::Options);let right=(cw-28).max(280);
        for c in &self.controls{
            let mut x=c.x;let mut y=if c.bottom{ch-46}else{c.y-self.scroll};let mut w=if c.stretch{(cw-x-24).max(80)}else{c.w};let mut h=c.h;
            if c.id==CLOSE{x=cw-48;y=9;w=34;h=34;}
            if matches!(self.kind,Kind::About|Kind::Shortcuts)&&c.id!=CLOSE{y+=48;}
            if matches!(self.kind,Kind::Url{..})&&c.id==URL{w=cw-36;}
            if c.id==RESET_ALL{x=18;w=cw-36;}
            if c.id==CONFIG{x=24;w=cw-48;}
            if c.id>=FIELD_HELP&&c.id<FIELD_HELP+self.fields.len(){x=32;w=(cw-110).max(160);}
            if c.id>=FIELD_LABEL&&c.id<FIELD_LABEL+self.fields.len(){let n=c.id-FIELD_LABEL;let f=&self.fields[n];x=if compact{58}else{32};w=if matches!(f.kind,FieldType::Text){cw-70}else{(cw/2-46).max(100)};}
            if c.id>=FIRST_FIELD&&c.id<FIRST_FIELD+self.fields.len(){let f=&self.fields[c.id-FIRST_FIELD];match f.kind{
                FieldType::Bool=>{x=24;w=cw-48;h=42;}
                FieldType::Text=>{x=32;y+=30;w=cw-64;h=30;}
                FieldType::Number{..}=>{x=right-150;w=54;h=30;}
                FieldType::Choice(_)=>{x=right-156;w=156;}
                FieldType::Color|FieldType::Font=>{x=right-208;w=128;h=30;}
            }}
            if c.id>=RESET_FIELD&&c.id<RESET_FIELD+self.fields.len(){x=if compact{18}else{right-30};w=30;h=30;}
            if c.id>=MINUS_FIELD&&c.id<MINUS_FIELD+self.fields.len(){x=right-92;w=42;h=30;}
            if c.id>=PLUS_FIELD&&c.id<PLUS_FIELD+self.fields.len(){x=right-46;w=42;h=30;}
            if c.id>=PICK_FIELD&&c.id<PICK_FIELD+self.fields.len(){x=right-76;w=38;h=30;}
            if matches!(c.id,130|133){x=right-108;w=48;}
            if matches!(c.id,131|134){x=right-52;w=48;}
            if matches!(c.id,132|135){x=18;w=30;}
            if compact&&c.id==0{x=58;w=(cw-220).max(110);}
            MoveWindow(c.hwnd,scale(x),scale(y),scale(w.max(1)),scale(h),1);
        }self.sync_resets();
    }
    pub(super) unsafe fn paint_surface(&mut self){
        let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(self.hwnd,&mut ps);let mut r:RECT=zeroed();GetClientRect(self.hwnd,&mut r);
        FillRect(dc,&r,self.brush);let px=|n:i32|n*self.dpi/96;
        // Preferences groups follow the exact row grouping of preferences.blp.
        for(top,bottom)in &self.groups{let card=RECT{left:px(24),right:r.right-px(24),top:px(top-self.scroll-4),bottom:px(bottom-self.scroll)};let brush=CreateSolidBrush(0x002b2b2d);let old=SelectObject(dc,brush);let pen=CreatePen(PS_SOLID,1,0x00131315);let oldpen=SelectObject(dc,pen);RoundRect(dc,card.left,card.top,card.right,card.bottom,px(16),px(16));SelectObject(dc,oldpen);SelectObject(dc,old);DeleteObject(pen);DeleteObject(brush);}
        let header=RECT{left:0,top:0,right:r.right,bottom:px(52)};FillRect(dc,&header,self.brush);
        let title=match self.kind{Kind::Playlist=>"Playlist",Kind::History=>"Watch History",Kind::Preferences=>"Preferences",Kind::Options=>"Options",Kind::Url{..}=>"Open URL",Kind::Shortcuts=>"Keyboard Shortcuts",Kind::About=>"About Cine"};
        if let Some(p)=&mut self.painter{let bounds=RECT{left:px(if matches!(self.kind,Kind::Playlist){138}else{64}),right:r.right-px(58),top:px(8),bottom:px(43)};p.text(self.hwnd,dc,&bounds,&tr(title),16,true,true,0xffe5e5e5);}
        EndPaint(self.hwnd,&ps);
    }
    pub(super) unsafe fn draw_item(&mut self,draw:&DRAWITEMSTRUCT)->LRESULT{
        if draw.CtlID==LIST as u32 {self.draw_row(draw);return 1;}
        let id=draw.CtlID as usize;
        if id>=FIRST_FIELD&&id<FIRST_FIELD+self.fields.len()&&matches!(self.fields[id-FIRST_FIELD].kind,FieldType::Bool){
            let field=&self.fields[id-FIRST_FIELD];let on=field.value.as_bool().unwrap_or(false);let px=|n:i32|n*self.dpi/96;let r=draw.rcItem;
            let card=CreateSolidBrush(0x002b2b2d);FillRect(draw.hDC,&r,card);DeleteObject(card);
            if let Some(p)=&mut self.painter{let title={let length=GetWindowTextLengthW(draw.hwndItem).max(0) as usize;let mut b=vec![0u16;length+1];GetWindowTextW(draw.hwndItem,b.as_mut_ptr(),b.len() as i32);String::from_utf16_lossy(&b[..length])};let text=RECT{left:r.left+px(10),top:r.top,right:r.right-px(62),bottom:r.bottom};p.text(draw.hwndItem,draw.hDC,&text,&title,14,false,false,0xffe5e5e5);}
            let rect=RECT{left:r.right-px(54),right:r.right-px(12),top:(r.top+r.bottom)/2-px(12),bottom:(r.top+r.bottom)/2+px(12)};
            let brush=CreateSolidBrush(if on{FG}else{0x00575759});let old=SelectObject(draw.hDC,brush);let pen=CreatePen(PS_SOLID,1,if on{FG}else{0x00575759});let oldp=SelectObject(draw.hDC,pen);RoundRect(draw.hDC,rect.left,rect.top,rect.right,rect.bottom,px(24),px(24));SelectObject(draw.hDC,oldp);SelectObject(draw.hDC,old);DeleteObject(pen);DeleteObject(brush);
            let knob=CreateSolidBrush(if on{0x00151517}else{FG});let old=SelectObject(draw.hDC,knob);let x=if on{rect.right-px(21)}else{rect.left+px(3)};Ellipse(draw.hDC,x,rect.top+px(3),x+px(18),rect.bottom-px(3));SelectObject(draw.hDC,old);DeleteObject(knob);
            if draw.itemState&ODS_FOCUS!=0{let mut focus=r;InflateRect(&mut focus,-px(3),-px(3));DrawFocusRect(draw.hDC,&focus);}return 1;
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
