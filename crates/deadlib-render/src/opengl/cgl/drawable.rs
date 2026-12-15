use deadlib_window::appkit::*;
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSAppKitVersionNumber: f64;
}

pub(super) struct Drawable {
    context: Id,
    view: Id,
    flush: Action,
    update: Action,
}
impl Drawable {
    pub(super) unsafe fn new(view: Id, high_dpi: bool) -> Option<Self> {
        pool(|| unsafe {
            // NSOpenGLPixelFormatAttribute, first 4.1 core then legacy.
            for profile in [0x4100, 0x1000] {
                let attrs: [u32; 14] = [51, 96, 8, 24, 11, 0, 12, 24, 13, 0, 5, 99, profile, 0];
                let format = msg!(msg!(class!(NSOpenGLPixelFormat), "alloc"; Id),
                    "initWithAttributes:", *const u32 => attrs.as_ptr(); Id);
                if format.is_null() {
                    continue;
                }
                let ctx = msg!(msg!(class!(NSOpenGLContext), "alloc"; Id),
                    "initWithFormat:shareContext:", Id => format, Id => NIL; Id);
                objc_release(format);
                if ctx.is_null() {
                    continue;
                }
                msg!(view, "setWantsBestResolutionOpenGLSurface:", Bool => flag(high_dpi));
                // Avoid layer conversion under an active drawable after 10.12.
                if NSAppKitVersionNumber.floor() > 1504.0 {
                    msg!(view, "setWantsLayer:", Bool => flag(true));
                }
                msg!(ctx, "update");
                msg!(ctx, "makeCurrentContext");
                msg!(ctx, "setView:", Id => view);
                objc_retain(view);
                return Some(Self {
                    context: ctx,
                    view,
                    flush: Action::resolve(ctx, sel!("flushBuffer")),
                    update: Action::resolve(ctx, sel!("update")),
                });
            }
            None
        })
    }

    #[inline]
    pub(super) fn swap_buffers(&self) {
        // SAFETY: self owns a live context on its AppKit thread.
        pool(|| unsafe { self.flush.call(self.context) });
    }

    pub(super) fn set_swap_interval(&self, enabled: bool) {
        // SAFETY: AppKit copies the interval during the call.
        let interval = i32::from(enabled);
        pool(|| unsafe {
            msg!(self.context, "setValues:forParameter:", *const i32 => &interval, isize => 222)
        });
    }

    pub(super) fn update(&self) {
        // SAFETY: both the context and its drawable are live.
        unsafe { self.update.call(self.context) };
    }
}

impl Drop for Drawable {
    fn drop(&mut self) {
        // SAFETY: consumes both retains once, before the window is released.
        unsafe {
            let context = self.context;
            pool(|| {
                let current = msg!(class!(NSOpenGLContext), "currentContext"; Id);
                if msg!(current, "isEqual:", Id => context; Bool) == flag(true) {
                    msg!(class!(NSOpenGLContext), "clearCurrentContext");
                }
                msg!(context, "clearDrawable");
            });
            objc_release(context);
            objc_release(self.view);
        }
    }
}
