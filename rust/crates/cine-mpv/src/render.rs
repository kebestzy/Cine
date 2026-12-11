use crate::client::RendererLease;
use crate::{event, ffi, Player};
use std::ffi::c_void;
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// C ABI GL resolver. Its first argument is null in this adapter.
/// Windows callers must reject WGL sentinel addresses and fall back to opengl32
/// exports; Linux callers must resolve for the actual current EGL/GLX context.
pub type GetProcAddress = ffi::GetProcAddress;

struct Callback {
    update: Box<dyn Fn() + Send + Sync + 'static>,
    pending: AtomicBool,
    enabled: AtomicBool,
    panicked: AtomicBool,
}

/// Owns one native renderer, callback userdata, and an exclusive core lease.
/// Explicitly !Send and !Sync, even on platforms where pointers are transferable.
///
/// Keep the original GL context current whenever creating, rendering, or
/// dropping this value. Drop unregisters callbacks and frees the renderer before
/// releasing the core lease. Core termination remains on the client worker.
pub struct RenderContext {
    context: NonNull<c_void>,
    callback: Box<Callback>,
    lease: RendererLease,
    _thread_bound: PhantomData<Rc<()>>,
}

impl RenderContext {
    /// Create before issuing any command that starts video playback.
    ///
    /// `update` must only schedule a render on the GL thread and return promptly.
    /// It must not call GTK, any libmpv API, or wait on locks/work owned by the
    /// render or client thread. Notifications are coalesced until render().
    /// The callback can run immediately, before this method returns.
    ///
    /// A valid compatible OpenGL context must be current now. Keep that SAME
    /// context alive and current for every render and Drop. The resolver must
    /// return valid entry points for it, obey the C ABI, accept null userdata,
    /// and never unwind into C. The caller owns the toolkit GL context lifecycle.
    pub fn new(
        player: Player,
        get_proc: GetProcAddress,
        update: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let lease = player.lease_renderer()?;
        // Acquire the core lease before reading the handle. A shutdown racing
        // this point must now wait for both create and free to finish.
        let handle = lease.player.raw_handle();
        if handle.is_null() {
            return Err("mpv core is unavailable".into());
        }
        let callback = Box::new(Callback {
            update: Box::new(update),
            pending: AtomicBool::new(false),
            enabled: AtomicBool::new(true),
            panicked: AtomicBool::new(false),
        });
        let mut gl_init = ffi::OpenGlInitParams {
            get_proc_address: get_proc,
            get_proc_address_ctx: ptr::null_mut(),
            extra_exts: ptr::null(),
        };
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_API_TYPE, data: b"opengl\0".as_ptr() as *mut c_void },
            ffi::RenderParam { kind: ffi::RENDER_OPENGL_INIT_PARAMS, data: (&mut gl_init as *mut ffi::OpenGlInitParams).cast() },
            // ADVANCED_CONTROL intentionally omitted: libmpv defaults to false.
            ffi::RenderParam::end(),
        ];
        let mut context = ptr::null_mut();
        let result = unsafe { ffi::mpv_render_context_create(&mut context, handle, params.as_mut_ptr()) };
        if result < 0 {
            // mpv promises null on failure; also clean up a non-null partial
            // result defensively, while the GL context and lease are valid.
            if !context.is_null() {
                unsafe { ffi::mpv_render_context_free(context) };
            }
            return Err(event::error("mpv_render_context_create", result));
        }
        let context = NonNull::new(context).ok_or("mpv returned a null render context")?;
        let owner = Self { context, callback, lease, _thread_bound: PhantomData };
        let userdata = (&*owner.callback as *const Callback).cast_mut().cast();
        unsafe { ffi::mpv_render_context_set_update_callback(owner.context.as_ptr(), Some(update_callback), userdata) };
        Ok(owner)
    }

    /// Render into GTK's actual bound FBO, using physical pixel dimensions.
    /// Zero/negative dimensions are skipped. The original GL context must be
    /// current, as promised to new(). The application owns toolkit GL state
    /// restoration and obtains the current FBO/scale factor itself.
    ///
    /// Renders even if update() reports no new frame, so GTK damage/resize can
    /// redraw paused video. Uses flip_y=true, matching Cine's Python GLArea.
    pub fn render(&mut self, fbo: i32, width: i32, height: i32) -> Result<(), String> {
        self.callback.pending.store(false, Ordering::Release);
        if self.callback.panicked.swap(false, Ordering::AcqRel) {
            self.lease.player.emit_error("mpv render update callback panicked and was disabled".into());
        }
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        let mut target = ffi::OpenGlFbo { fbo, w: width, h: height, internal_format: 0 };
        let mut flip: i32 = 1;
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_OPENGL_FBO, data: (&mut target as *mut ffi::OpenGlFbo).cast() },
            ffi::RenderParam { kind: ffi::RENDER_FLIP_Y, data: (&mut flip as *mut i32).cast() },
            ffi::RenderParam::end(),
        ];
        // The toolkit adapter keeps the original GL context current here.
        let result = unsafe {
            ffi::mpv_render_context_update(self.context.as_ptr());
            ffi::mpv_render_context_render(self.context.as_ptr(), params.as_mut_ptr())
        };
        if result < 0 {
            Err(event::error("mpv_render_context_render", result))
        } else {
            Ok(())
        }
    }
}

impl Drop for RenderContext {
    fn drop(&mut self) {
        self.callback.enabled.store(false, Ordering::Release);
        // mpv invokes update callbacks under update_lock; replacing the callback
        // takes the same lock and waits for an in-flight invocation to return.
        // Verified against mpv v0.40.0 video/out/vo_libmpv.c, update() and
        // mpv_render_context_set_update_callback(). Do not replace this with an
        // Arc::from_raw in the callback or free userdata before unregistration.
        // Keep the Box alive through context_free too: it releases all native
        // references to the callback before Rust fields are dropped.
        unsafe {
            ffi::mpv_render_context_set_update_callback(self.context.as_ptr(), None, ptr::null_mut());
            ffi::mpv_render_context_free(self.context.as_ptr());
        }
        if self.callback.panicked.swap(false, Ordering::AcqRel) {
            self.lease.player.emit_error("mpv render update callback panicked and was disabled".into());
        }
        // Field order retains lease/player through callback destruction, then
        // clears RENDERER. Only the worker can subsequently destroy the core.
    }
}

unsafe extern "C" fn update_callback(userdata: *mut c_void) {
    // mpv owns a borrow, never an owning Arc/Box. Owner unregisters and frees
    // the native context before the Box can be dropped. A null input is ignored.
    let Some(callback) = (unsafe { userdata.cast::<Callback>().as_ref() }) else { return };
    let result = catch_unwind(AssertUnwindSafe(|| {
        if callback.enabled.load(Ordering::Acquire)
            && !callback.pending.swap(true, Ordering::AcqRel)
        {
            (callback.update)();
        }
    }));
    if let Err(payload) = result {
        callback.enabled.store(false, Ordering::Release);
        callback.panicked.store(true, Ordering::Release);
        // Panic payload destructors may panic too; keep even that unwind out of C.
        std::mem::forget(payload);
    }
}
