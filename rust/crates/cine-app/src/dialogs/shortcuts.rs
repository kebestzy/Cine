use super::*;
use adw::prelude::*;
use std::collections::BTreeMap;

pub(super) fn present(ctx:Rc<UiContext>) {
    let builder=gtk::Builder::new();
    if let Err(error)=builder.add_from_resource("/io/github/diegopvlk/Cine/shortcuts-dialog.ui") {ctx.toast(&format!("Could not load shortcuts: {error}"));return;}
    let Some(dialog)=builder.object::<adw::ShortcutsDialog>("shortcuts_dialog") else {ctx.toast("The shortcuts dialog resource is missing its dialog");return;};
    if let Some(bindings)=ctx.value("input-bindings").as_array() {
        let mut active=BTreeMap::<String,serde_json::Value>::new();
        for binding in bindings {
            let Some(key)=binding["key"].as_str() else {continue;};
            if key.contains("MBTN") || key.contains("WHEEL") || binding["cmd"]=="ignore" || binding["is_weak"].as_bool()==Some(true) {continue;}
            let priority=binding["priority"].as_i64().unwrap_or(0);
            if active.get(key).is_none_or(|old|old["priority"].as_i64().unwrap_or(0)<=priority) {active.insert(key.into(),binding.clone());}
        }
        let mut groups=BTreeMap::<(usize,String),Vec<String>>::new();
        for (key,binding) in active {
            let Some(accel)=accelerator(&key) else {continue;};
            let cmd=binding["cmd"].as_str().unwrap_or("");
            let title=binding["comment"].as_str().filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                let text=cmd.split(';').next().unwrap_or(cmd).trim().replace('-'," ");
                let mut chars=text.chars();chars.next().map(|c|c.to_uppercase().collect::<String>()+chars.as_str()).unwrap_or_default()
            });
            if !title.is_empty() {groups.entry((category(cmd),title)).or_default().push(accel);}
        }
        let titles=["Subtitles","Audio & Volume","Navigation","Display & Video","Playback","Miscellaneous"];
        for (index,title) in titles.into_iter().enumerate() {
            let items:Vec<_>=groups.iter().filter(|((section,_),_)|*section==index).collect();
            if items.is_empty() {continue;}
            let section=adw::ShortcutsSection::new(Some(&gettextrs::gettext(title)));
            for ((_,label),keys) in items {section.add(adw::ShortcutsItem::new(label,&keys.join(" ")));}
            dialog.add(section);
        }
    }
    dialog.present(Some(&ctx.window));
}
fn category(cmd:&str)->usize {
    let cmd=cmd.to_lowercase();if cmd.contains("screenshot") {return 5;}
    let words:Vec<_>=cmd.split(|c:char|!c.is_alphanumeric()).collect();
    for (section,keys) in [
        (3,&["video","fullscreen","contrast","brightness","gamma","saturation","hue","panscan","zoom","rotate","aspect","vf"][..]),
        (0,&["sub","sid"][..]),(1,&["volume","mute","audio","aid","af","ao"][..]),
        (2,&["seek","chapter","playlist","frame","revert"][..]),(4,&["pause","stop","quit","speed","loop"][..])
    ] {if keys.iter().any(|key|words.contains(key)) {return section;}}
    5
}
fn accelerator(key:&str)->Option<String> {
    let mut rest=key;let mut modifiers=String::new();
    loop {
        let Some((prefix,tail))=rest.split_once('+') else {break;};
        match prefix.to_ascii_lowercase().as_str() {"ctrl"=>modifiers.push_str("<Control>"),"alt"=>modifiers.push_str("<Alt>"),"shift"=>modifiers.push_str("<Shift>"),"meta"=>modifiers.push_str("<Meta>"),_=>break}
        rest=tail;
    }
    let base=if rest.chars().count()==1 {
        let ch=rest.chars().next()?;
        if ch.is_uppercase() {modifiers.push_str("<Shift>");}
        let lowered=ch.to_lowercase().next()?;
        let key:gtk::gdk::Key=unsafe {glib::translate::from_glib(gtk::gdk::ffi::gdk_unicode_to_keyval(lowered as u32))};
        key.name()?.to_string()
    } else {
        match rest.to_ascii_uppercase().as_str() {
            "ESC"=>"Escape","ENTER"=>"Return","BS"=>"BackSpace","TAB"=>"Tab","PGUP"=>"Page_Up","PGDWN"=>"Page_Down",
            "LEFT"=>"Left","RIGHT"=>"Right","UP"=>"Up","DOWN"=>"Down","HOME"=>"Home","END"=>"End","INS"=>"Insert","DEL"=>"Delete","SPACE"=>"space",
            "KP_ADD"=>"KP_Add","KP_SUBTRACT"=>"KP_Subtract","KP_DIVIDE"=>"KP_Divide","KP_MULTIPLY"=>"KP_Multiply","KP_ENTER"=>"KP_Enter","KP_DEC"=>"KP_Decimal",
            _=>rest
        }.to_owned()
    };
    modifiers.push_str(&base);
    gtk::accelerator_parse(&modifiers).map(|_|modifiers)
}
