//! Existing GNU gettext catalogs, without initializing a UI toolkit.
use std::{collections::HashMap, path::Path, sync::OnceLock};
static CATALOG: OnceLock<HashMap<String,String>> = OnceLock::new();
pub fn initialize(root:&Path) {
    let language=std::env::var("LANGUAGE").or_else(|_|std::env::var("LC_MESSAGES")).or_else(|_|std::env::var("LANG")).unwrap_or_else(|_|system_language());
    let mut catalog=HashMap::new();
    for candidate in language.split(':') {
        let name=candidate.split('.').next().unwrap_or(candidate).replace('-',"_");
        for tag in [name.clone(),name.split('_').next().unwrap_or(&name).to_owned()] {
            if let Ok(bytes)=std::fs::read(root.join(tag).join("LC_MESSAGES/cine.mo")) { if let Some(parsed)=parse(&bytes) {catalog=parsed;break;} }
        }
        if !catalog.is_empty(){break;}
    }
    let _=CATALOG.set(catalog);
}
fn system_language()->String {
    #[link(name="kernel32")] unsafe extern "system" {fn GetUserDefaultLocaleName(buffer:*mut u16,len:i32)->i32;}
    let mut buffer=[0u16;85];let len=unsafe{GetUserDefaultLocaleName(buffer.as_mut_ptr(),85)};
    if len>0 {String::from_utf16_lossy(&buffer[..len as usize-1])}else{"en".into()}
}
pub fn tr(text:&str)->String { CATALOG.get().and_then(|c|c.get(text)).cloned().unwrap_or_else(||text.into()) }
fn parse(bytes:&[u8])->Option<HashMap<String,String>> {
    let magic=u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);let little=match magic{0x950412de=>true,0xde120495=>false,_=>return None};
    let read=|at:usize|->Option<usize>{let word: [u8;4]=bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;Some(if little{u32::from_le_bytes(word)}else{u32::from_be_bytes(word)} as usize)};
    let count=read(8)?;let originals=read(12)?;let translations=read(16)?;if count>100_000{return None;}
    let text=|table:usize,index:usize|->Option<&str>{let at=table.checked_add(index.checked_mul(8)?)?;let len=read(at)?;let offset=read(at+4)?;std::str::from_utf8(bytes.get(offset..offset.checked_add(len)?)?).ok()};
    let mut map=HashMap::new();for i in 0..count {let from=text(originals,i)?.split('\0').next()?;let to=text(translations,i)?.split('\0').next()?;if !from.is_empty()&&!to.is_empty(){map.insert(from.into(),to.into());}}
    Some(map)
}
#[cfg(test)]mod tests{use super::*;#[test]fn rejects_truncated_and_unbounded_catalogs(){assert!(parse(&[]).is_none());assert!(parse(&[0;28]).is_none());let mut data=vec![0;28];data[..4].copy_from_slice(&0x950412deu32.to_le_bytes());data[8..12].copy_from_slice(&u32::MAX.to_le_bytes());assert!(parse(&data).is_none());}}
