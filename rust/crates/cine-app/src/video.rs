use gtk::{glib, prelude::*};
use std::{cell::RefCell, ffi::{c_char, c_void}, rc::Rc};

#[cfg(windows)]
unsafe extern "C" fn get_proc(_: *mut c_void, name: *const c_char) -> *mut c_void {
    use windows_sys::Win32::{Graphics::OpenGL::wglGetProcAddress, System::LibraryLoader::{GetModuleHandleA, GetProcAddress}};
    let address = wglGetProcAddress(name.cast()).map(|function| function as *const () as usize).unwrap_or(0);
    if address > 3 && address != usize::MAX { return address as *mut c_void; }
    let module = GetModuleHandleA(c"opengl32.dll".as_ptr().cast());
    GetProcAddress(module, name.cast()).map(|function| function as *const () as *mut c_void).unwrap_or(std::ptr::null_mut())
}

#[cfg(windows)]
unsafe fn framebuffer() -> i32 {
    use windows_sys::Win32::Graphics::OpenGL::glGetIntegerv;
    let mut fbo = 0;
    glGetIntegerv(0x8CA6, &mut fbo);
    fbo
}

#[cfg(unix)]
unsafe extern "C" fn get_proc(_: *mut c_void, name: *const c_char) -> *mut c_void {
    type Resolver = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    // Keep libraries loaded: function pointers and the GL driver must outlive the context.
    static EGL: std::sync::OnceLock<libloading::Library> = std::sync::OnceLock::new();
    let library = EGL.get_or_init(|| libloading::Library::new("libEGL.so.1").expect("libEGL"));
    let resolver: libloading::Symbol<Resolver> = library.get(b"eglGetProcAddress\0").unwrap();
    let address = resolver(name);
    if !address.is_null() { return address; }
    static GL: std::sync::OnceLock<libloading::Library> = std::sync::OnceLock::new();
    let library = GL.get_or_init(|| libloading::Library::new("libGL.so.1").expect("libGL"));
    library.get::<*mut c_void>(std::ffi::CStr::from_ptr(name).to_bytes_with_nul()).map(|symbol| *symbol).unwrap_or(std::ptr::null_mut())
}

#[cfg(unix)]
unsafe fn framebuffer() -> i32 {
    let address = get_proc(std::ptr::null_mut(), c"glGetIntegerv".as_ptr());
    let get: unsafe extern "C" fn(u32, *mut i32) = std::mem::transmute(address);
    let mut fbo = 0;
    get(0x8CA6, &mut fbo);
    fbo
}

pub struct Video {
    pub area: gtk::GLArea,
    render: Rc<RefCell<Option<cine_mpv::RenderContext>>>,
}

impl Video {
    pub fn new(player: cine_mpv::Player, on_ready: impl Fn() + 'static, on_error: impl Fn(String) + 'static) -> Self {
        let area = gtk::GLArea::builder().auto_render(false).hexpand(true).vexpand(true).build();
        area.set_required_version(3, 3);
        area.set_use_es(false);
        let render = Rc::new(RefCell::new(None::<cine_mpv::RenderContext>));
        let (sender, receiver) = async_channel::bounded::<()>(1);
        let weak = area.downgrade();
        glib::MainContext::default().spawn_local(async move {
            while receiver.recv().await.is_ok() {
                let Some(area) = weak.upgrade() else { break };
                area.queue_render();
            }
        });
        let owner = render.clone();
        area.connect_realize(move |area| {
            area.make_current();
            if let Some(error) = area.error() { on_error(error.to_string()); return; }
            let wake = sender.clone();
            // GLArea has made this exact context current and owns it through unrealize.
            match unsafe { cine_mpv::RenderContext::new(player.clone(), get_proc, move || { let _ = wake.try_send(()); }) } {
                Ok(context) => { *owner.borrow_mut() = Some(context); on_ready(); }
                Err(error) => on_error(error),
            }
        });
        let owner = render.clone();
        area.connect_render(move |area, _| {
            let width = area.width() * area.scale_factor();
            let height = area.height() * area.scale_factor();
            if width <= 0 || height <= 0 { return glib::Propagation::Proceed; }
            if let Some(context) = owner.borrow_mut().as_mut() {
                if let Err(error) = context.render(unsafe { framebuffer() }, width, height) { crate::log(&error); }
                glib::Propagation::Stop
            } else { glib::Propagation::Proceed }
        });
        let owner = render.clone();
        area.connect_unrealize(move |area| {
            area.make_current();
            owner.borrow_mut().take();
        });
        Self { area, render }
    }
    pub fn release(&self) {
        self.area.make_current();
        self.render.borrow_mut().take();
    }
}
