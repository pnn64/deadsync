//! NSOpenGL's native drawable and context. No general-purpose GL surface
//! abstraction is needed: rendering and AppKit window management share the
//! event-loop thread.
#![allow(deprecated)]
use crate::{GlApi, Window};
use deadlib_os::dylib::Library;
use objc2::{
    AllocAnyThread, MainThreadMarker,
    rc::{Retained, autoreleasepool},
};
use objc2_app_kit::{
    NSAppKitVersionNumber, NSAppKitVersionNumber10_12, NSOpenGLCPSwapInterval, NSOpenGLContext,
    NSOpenGLPFAAllowOfflineRenderers, NSOpenGLPFAAlphaSize, NSOpenGLPFAColorSize,
    NSOpenGLPFADepthSize, NSOpenGLPFADoubleBuffer, NSOpenGLPFAMinimumPolicy,
    NSOpenGLPFAOpenGLProfile, NSOpenGLPFAStencilSize, NSOpenGLPixelFormat,
    NSOpenGLProfileVersion3_2Core, NSOpenGLProfileVersion4_1Core, NSOpenGLProfileVersionLegacy,
    NSView,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    error::Error,
    ffi::{CStr, c_void},
    io,
    ptr::NonNull,
    sync::{Arc, OnceLock},
};

pub(super) struct Context {
    context: Retained<NSOpenGLContext>,
    library: &'static Library,
    main: MainThreadMarker,
    _view: Retained<NSView>,
    _window: Arc<Window>,
}

impl Context {
    pub(super) fn new(
        window: Arc<Window>,
        _debug: bool,
        _width: u32,
        _height: u32,
    ) -> Result<(Self, GlApi), Box<dyn Error>> {
        let main = MainThreadMarker::new().ok_or_else(|| {
            io::Error::other("OpenGL drawable must be created on the AppKit event-loop thread")
        })?;
        static OPENGL: OnceLock<Result<Library, String>> = OnceLock::new();
        let library = OPENGL
            .get_or_init(|| Library::open(&["/System/Library/Frameworks/OpenGL.framework/OpenGL"]))
            .as_ref()
            .map_err(|message| io::Error::other(message.clone()))?;
        let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("CGL requires an AppKit view").into());
        };
        let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }
            .ok_or_else(|| io::Error::other("Missing AppKit view"))?;

        autoreleasepool(|_| {
            let mut attributes = [
                NSOpenGLPFAMinimumPolicy,
                NSOpenGLPFAAllowOfflineRenderers,
                NSOpenGLPFAColorSize,
                24,
                NSOpenGLPFAAlphaSize,
                0,
                NSOpenGLPFADepthSize,
                24,
                NSOpenGLPFAStencilSize,
                0,
                NSOpenGLPFADoubleBuffer,
                NSOpenGLPFAOpenGLProfile,
                NSOpenGLProfileVersion4_1Core,
                0,
            ];
            let format = [
                NSOpenGLProfileVersion4_1Core,
                NSOpenGLProfileVersion3_2Core,
                NSOpenGLProfileVersionLegacy,
            ]
            .into_iter()
            .find_map(|profile| {
                attributes[12] = profile;
                // The array contains the terminating zero required by AppKit.
                unsafe {
                    NSOpenGLPixelFormat::initWithAttributes(
                        NSOpenGLPixelFormat::alloc(),
                        NonNull::from(&mut attributes[0]),
                    )
                }
            })
            .ok_or_else(|| io::Error::other("No suitable CGL pixel format"))?;

            view.setWantsBestResolutionOpenGLSurface(true);
            // Keep a layer-backed view from being converted underneath its GL
            // drawable on Mojave and newer (the original backend's workaround).
            if unsafe { NSAppKitVersionNumber }.floor() > NSAppKitVersionNumber10_12 {
                view.setWantsLayer(true);
            }
            let context = NSOpenGLContext::initWithFormat_shareContext(
                NSOpenGLContext::alloc(),
                &format,
                None,
            )
            .ok_or_else(|| io::Error::other("Could not create NSOpenGLContext"))?;
            context.update(main);
            context.makeCurrentContext();
            context.setView(Some(&view), main);
            Ok((
                Self {
                    context,
                    library,
                    main,
                    _view: view,
                    _window: window,
                },
                GlApi::Desktop,
            ))
        })
    }

    pub(super) fn proc_address(&self, name: &CStr) -> *const c_void {
        self.library
            .symbol_address(name)
            .map_or(std::ptr::null(), |p| p.as_ptr())
    }

    #[inline]
    pub(super) fn swap_buffers(&self) -> io::Result<()> {
        autoreleasepool(|_| self.context.flushBuffer());
        Ok(())
    }

    pub(super) fn set_swap_interval(&self, enabled: bool) -> io::Result<()> {
        let interval = i32::from(enabled);
        // AppKit copies this scalar immediately, including on older SDKs.
        autoreleasepool(|_| unsafe {
            let _: () = objc2::msg_send![&*self.context, setValues: &interval as *const i32,
                forParameter: NSOpenGLCPSwapInterval];
        });
        Ok(())
    }

    pub(super) fn resize(&self, _width: u32, _height: u32) {
        self.context.update(self.main);
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            if NSOpenGLContext::currentContext().as_deref() == Some(&*self.context) {
                NSOpenGLContext::clearCurrentContext();
            }
            self.context.clearDrawable();
        });
    }
}
