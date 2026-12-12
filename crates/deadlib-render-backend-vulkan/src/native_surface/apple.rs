//! Apple surface ownership for VK_EXT_metal_surface. The layer remains
//! retained until the Vulkan surface has been destroyed. This code only
//! runs during window setup and recovery on the main thread.
use super::{CreatedSurface, Entry, Instance, VkResult, vk};
use std::ffi::{c_char, c_void};
use std::ptr::NonNull;

type Id = *mut c_void;
type Sel = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn objc_retain(object: Id) -> Id;
    fn objc_release(object: Id);
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    fn pthread_main_np() -> i32;
}

// Each call uses the exact argument and return types of its selector.
// This module is compiled only for the 64-bit Vulkan targets.
macro_rules! message {
    ($receiver:expr, $selector:expr $(, $arg:expr => $ty:ty)* ; $result:ty) => {{
        let send = std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(Id, Sel, $($ty,)*) -> $result>(objc_msgSend);
        send($receiver, sel_registerName($selector.as_ptr()), $($arg,)*)
    }};
}

unsafe fn bounds(view: Id) -> Rect {
    // Intel returns CGRect indirectly. On ARM64 it is a homogeneous
    // floating-point aggregate returned in four registers.
    #[cfg(target_arch = "x86_64")]
    let entry = objc_msgSend_stret;
    #[cfg(not(target_arch = "x86_64"))]
    let entry = objc_msgSend;
    unsafe {
        let send = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> Rect,
        >(entry);
        send(view, sel_registerName(c"bounds".as_ptr()))
    }
}

pub(super) struct Layer(NonNull<c_void>);
impl Drop for Layer {
    fn drop(&mut self) {
        unsafe { objc_release(self.0.as_ptr()) };
    }
}

fn required(object: Id) -> VkResult<NonNull<c_void>> {
    NonNull::new(object).ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)
}
fn metal_class() -> VkResult<Id> {
    if unsafe { pthread_main_np() } == 0 {
        return Err(vk::Result::ERROR_INITIALIZATION_FAILED);
    }
    Ok(required(unsafe { objc_getClass(c"CAMetalLayer".as_ptr()) })?.as_ptr())
}
unsafe fn existing(object: Id, class: Id) -> Option<Layer> {
    if object.is_null() || unsafe { message!(object,c"isKindOfClass:",class => Id; c_char) } == 0 {
        return None;
    }
    NonNull::new(unsafe { objc_retain(object) }).map(Layer)
}
unsafe fn new_layer(class: Id) -> VkResult<Layer> {
    Ok(Layer(required(unsafe { message!(class,c"new";Id) })?))
}

#[cfg(target_os = "macos")]
pub(super) unsafe fn appkit_layer(
    handle: deadlib_window::raw_window_handle::AppKitWindowHandle,
) -> VkResult<Layer> {
    let class = metal_class()?;
    let view = handle.ns_view.as_ptr();
    // The calling window owns the view, its layer and its window throughout.
    unsafe {
        if let Some(layer) = existing(view, class) {
            return Ok(layer);
        }
        if let Some(layer) = existing(message!(view,c"layer";Id), class) {
            return Ok(layer);
        }
        let layer = new_layer(class)?;
        let raw = layer.0.as_ptr();
        message!(view,c"setLayer:",raw => Id; ());
        message!(view,c"setWantsLayer:",1 => c_char; ());
        message!(raw,c"setBounds:",bounds(view) => Rect; ());
        let window = message!(view,c"window";Id);
        if !window.is_null() {
            let scale = message!(window,c"backingScaleFactor";f64);
            message!(raw,c"setContentsScale:",scale => f64; ());
        }
        Ok(layer)
    }
}

#[cfg(target_os = "ios")]
pub(super) unsafe fn uikit_layer(
    handle: deadlib_window::raw_window_handle::UiKitWindowHandle,
) -> VkResult<Layer> {
    let class = metal_class()?;
    let view = handle.ui_view.as_ptr();
    unsafe {
        let parent = required(message!(view,c"layer";Id))?.as_ptr();
        let layer = if let Some(layer) = existing(parent, class) {
            layer
        } else {
            let layer = new_layer(class)?;
            message!(layer.0.as_ptr(),c"setFrame:",bounds(parent) => Rect; ());
            message!(parent,c"addSublayer:",layer.0.as_ptr() => Id; ());
            layer
        };
        let window = message!(view,c"window";Id);
        if !window.is_null() {
            let screen = required(message!(window,c"screen";Id))?.as_ptr();
            let scale = message!(screen,c"nativeScale";f64);
            message!(view,c"setContentScaleFactor:",scale => f64; ());
        }
        Ok(layer)
    }
}

pub(super) unsafe fn create_metal_surface(
    entry: &Entry,
    instance: &Instance,
    layer: Layer,
) -> VkResult<CreatedSurface> {
    let info = vk::MetalSurfaceCreateInfoEXT::default().layer(layer.0.as_ptr());
    let handle = unsafe { instance.create_metal_surface(entry, &info) }?;
    Ok(CreatedSurface {
        handle,
        _layer: Some(layer),
    })
}
