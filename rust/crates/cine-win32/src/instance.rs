//! Win32 file-open dispatch for the explicit shared Cine profile.
//! Isolated development runs deliberately do not discover other instances.
use std::{ffi::c_void, ptr::null_mut};
use windows_sys::{core::BOOL, Win32::{Foundation::*, UI::WindowsAndMessaging::*}};
const TAG: usize = 0x4349_4e45;
const PROPERTY: &str = "Cine.Native.Profile.OpenTarget";
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
#[repr(C)]
struct CopyData { tag:usize, bytes:u32, data:*const c_void }
struct Search { token:usize, window:HWND }
unsafe extern "system" fn visit(hwnd:HWND, parameter:LPARAM)->BOOL {
    let search=&mut *(parameter as *mut Search);
    let mut name=[0u16;64];let length=GetClassNameW(hwnd,name.as_mut_ptr(),name.len() as i32);
    if length>0&&String::from_utf16_lossy(&name[..length as usize])=="CineNativeMain"&&GetPropW(hwnd,wide(PROPERTY).as_ptr()) as usize==search.token {
        search.window=hwnd;return 0;
    }1
}
/// Token uses a stable hash of the config directory. It scopes discovery to the
/// chosen profile; it is an identity hint, never an authentication boundary.
pub fn token(directory:&std::path::Path)->usize {
    let mut hash=0xcbf29ce484222325u64;
    for byte in directory.to_string_lossy().to_lowercase().bytes(){hash^=byte as u64;hash=hash.wrapping_mul(0x100000001b3);}
    (hash as usize).max(1)
}
pub unsafe fn register(hwnd:HWND, token:usize) {SetPropW(hwnd,wide(PROPERTY).as_ptr(),token as HANDLE);}
pub unsafe fn unregister(hwnd:HWND) {RemovePropW(hwnd,wide(PROPERTY).as_ptr());}
/// Return true only after the receiving UI copied and accepted the request.
pub unsafe fn forward(token:usize, paths:&[String])->bool {
    if paths.is_empty(){return false;}
    let mut search=Search{token,window:null_mut()};EnumWindows(Some(visit),&mut search as *mut Search as LPARAM);
    if search.window.is_null(){return false;}
    let paths:Vec<String>=paths.iter().map(|path| {
        if cine_core::is_local_path(path)&&!path.to_ascii_lowercase().starts_with("file:")&&!std::path::Path::new(path).is_absolute(){
            std::path::absolute(path).map(|p|p.to_string_lossy().into_owned()).unwrap_or_else(|_|path.clone())
        }else{path.clone()}
    }).collect();
    let Ok(payload)=serde_json::to_vec(&paths)else{return false;};
    if payload.len()>1_048_576{return false;}
    let data=CopyData{tag:TAG,bytes:payload.len() as u32,data:payload.as_ptr().cast()};let mut reply=0usize;
    let sent=SendMessageTimeoutW(search.window,WM_COPYDATA,0,&data as *const CopyData as LPARAM,SMTO_ABORTIFHUNG|SMTO_BLOCK,2000,&mut reply);
    if sent!=0&&reply==1{ShowWindow(search.window,SW_RESTORE);SetForegroundWindow(search.window);true}else{false}
}
/// Copy the entire bounded payload before returning from WM_COPYDATA.
pub unsafe fn receive(lp:LPARAM)->Option<Vec<String>> {
    if lp==0{return None;}let data=&*(lp as *const CopyData);
    if data.tag!=TAG||data.bytes==0||data.bytes>1_048_576||data.data.is_null(){return None;}
    let bytes=std::slice::from_raw_parts(data.data.cast::<u8>(),data.bytes as usize);
    let paths:Vec<String>=serde_json::from_slice(bytes).ok()?;
    if paths.is_empty()||paths.len()>4096||paths.iter().any(|p|p.is_empty()||p.contains('\0')){return None;}Some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copied_paths_survive_sender_buffer() {
        let paths = {
            let payload = serde_json::to_vec(&vec!["D:/影片/movie.mp4", "https://example.org/a"]).unwrap();
            let data = CopyData { tag: TAG, bytes: payload.len() as u32, data: payload.as_ptr().cast() };
            unsafe { receive(&data as *const CopyData as LPARAM) }.unwrap()
        };
        assert_eq!(paths, vec!["D:/影片/movie.mp4", "https://example.org/a"]);
    }
    #[test]
    fn rejects_invalid_dispatch() {
        assert!(unsafe { receive(0) }.is_none());
        for payload in [b"[]".as_slice(), b"[\"\"]", b"[\"a\\u0000b\"]", b"{}", b"broken"] {
            let data = CopyData { tag: TAG, bytes: payload.len() as u32, data: payload.as_ptr().cast() };
            assert!(unsafe { receive(&data as *const CopyData as LPARAM) }.is_none());
        }
        let oversized = CopyData { tag: TAG, bytes: 1_048_577, data: std::ptr::NonNull::<u8>::dangling().as_ptr().cast() };
        assert!(unsafe { receive(&oversized as *const CopyData as LPARAM) }.is_none());
    }
}
