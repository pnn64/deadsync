use crate::{GlApi, Window};
use std::{error::Error, ffi::CStr, sync::Arc};

#[cfg(windows)]
#[path = "native_context/wgl.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "native_context/cgl.rs"]
mod platform;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "native_context/egl.rs"]
mod platform;

pub(super) struct NativeContext(platform::Context);

impl NativeContext {
    pub(super) fn create(
        window: Arc<Window>,
        width: u32,
        height: u32,
        debug: bool,
        vsync: bool,
    ) -> Result<(Self, glow::Context, GlApi), Box<dyn Error>> {
        let (width, height) = surface_extent(width, height);
        let (context, api) = platform::Context::new(window, debug, width, height)?;
        let context = Self(context);
        if let Err(error) = context.set_swap_interval(vsync) {
            deadlib_log::warn!("Failed to set OpenGL swap interval (VSync): {error:?}");
        }
        // The native context owns the window, driver lifetime and current GL
        // context; glow's function pointers are valid until it is dropped.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name: &CStr| context.0.proc_address(name))
        };
        Ok((context, gl, api))
    }
    #[inline]
    pub(super) fn swap_buffers(&self) -> std::io::Result<()> {
        self.0.swap_buffers()
    }
    #[inline]
    pub(super) fn resize(&self, width: u32, height: u32) {
        let (width, height) = surface_extent(width, height);
        self.0.resize(width, height);
    }
    pub(super) fn set_swap_interval(&self, enabled: bool) -> std::io::Result<()> {
        self.0.set_swap_interval(enabled)
    }
}

#[inline(always)]
const fn surface_extent(width: u32, height: u32) -> (u32, u32) {
    (
        if width == 0 { 1 } else { width },
        if height == 0 { 1 } else { height },
    )
}

#[cfg(test)]
#[test]
fn surface_extent_clamps_zero_dims() {
    assert_eq!(surface_extent(0, 0), (1, 1));
    assert_eq!(surface_extent(1920, 1080), (1920, 1080));
}
