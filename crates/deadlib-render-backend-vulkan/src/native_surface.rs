//! Vulkan window-system interop for the handles provided by deadlib-window.
//! The platform mappings follow ash-window (LICENSE-ash-window-MIT); Apple
//! layer selection follows raw-window-metal (LICENSE-raw-window-metal-MIT).

use ash::{
    Entry, Instance,
    ext::metal_surface,
    khr::{android_surface, surface, wayland_surface, win32_surface, xcb_surface, xlib_surface},
    prelude::VkResult,
    vk,
};
use deadlib_window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::{
    ffi::{CStr, c_char},
    ptr,
};

/// Two required extensions, followed by at most debug-utils and portability.
/// All of the names are static; no heap allocation is needed for either list.
pub(super) struct InstanceExtensions {
    names: [*const c_char; 4],
    len: usize,
}

impl InstanceExtensions {
    #[inline]
    pub(super) fn new(display: RawDisplayHandle) -> VkResult<Self> {
        let platform = match display {
            RawDisplayHandle::Windows(_) => win32_surface::NAME,
            RawDisplayHandle::Wayland(_) => wayland_surface::NAME,
            RawDisplayHandle::Xlib(_) => xlib_surface::NAME,
            RawDisplayHandle::Xcb(_) => xcb_surface::NAME,
            RawDisplayHandle::Android(_) => android_surface::NAME,
            RawDisplayHandle::AppKit(_) | RawDisplayHandle::UiKit(_) => metal_surface::NAME,
            _ => return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT),
        };
        Ok(Self {
            names: [
                surface::NAME.as_ptr(),
                platform.as_ptr(),
                ptr::null(),
                ptr::null(),
            ],
            len: 2,
        })
    }

    #[inline]
    pub(super) fn push(&mut self, extension: &'static CStr) {
        self.names[self.len] = extension.as_ptr();
        self.len += 1;
    }

    #[inline]
    pub(super) fn as_slice(&self) -> &[*const c_char] {
        &self.names[..self.len]
    }
}

pub(super) struct CreatedSurface {
    pub(super) handle: vk::SurfaceKHR,
    // Metal surfaces refer to the actual layer, not just the NSView. Keep
    // an owning reference until the renderer has destroyed its VkSurfaceKHR.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(super) _layer: Option<objc2::rc::Retained<objc2_quartz_core::CAMetalLayer>>,
}

/// # Safety
/// The instance must have the required extensions enabled. Both native
/// handles must belong to the same live window/display, which outlive the
/// surface. The caller destroys the surface before destroying the instance.
pub(super) unsafe fn create_surface(
    entry: &Entry,
    instance: &Instance,
    display: RawDisplayHandle,
    window: RawWindowHandle,
) -> VkResult<CreatedSurface> {
    let handle = match (display, window) {
        (RawDisplayHandle::Windows(_), RawWindowHandle::Win32(window)) => {
            let info = vk::Win32SurfaceCreateInfoKHR::default()
                .hwnd(window.hwnd.get())
                .hinstance(
                    window
                        .hinstance
                        .ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)?
                        .get(),
                );
            unsafe {
                win32_surface::Instance::new(entry, instance).create_win32_surface(&info, None)
            }?
        }
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
            let info = vk::WaylandSurfaceCreateInfoKHR::default()
                .display(display.display.as_ptr())
                .surface(window.surface.as_ptr());
            unsafe {
                wayland_surface::Instance::new(entry, instance).create_wayland_surface(&info, None)
            }?
        }
        (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(window)) => {
            let info = vk::XlibSurfaceCreateInfoKHR::default()
                .dpy(
                    display
                        .display
                        .ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)?
                        .as_ptr(),
                )
                .window(window.window);
            unsafe {
                xlib_surface::Instance::new(entry, instance).create_xlib_surface(&info, None)
            }?
        }
        (RawDisplayHandle::Xcb(display), RawWindowHandle::Xcb(window)) => {
            let info = vk::XcbSurfaceCreateInfoKHR::default()
                .connection(
                    display
                        .connection
                        .ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)?
                        .as_ptr(),
                )
                .window(window.window.get());
            unsafe { xcb_surface::Instance::new(entry, instance).create_xcb_surface(&info, None) }?
        }
        (RawDisplayHandle::Android(_), RawWindowHandle::AndroidNdk(window)) => {
            let info =
                vk::AndroidSurfaceCreateInfoKHR::default().window(window.a_native_window.as_ptr());
            unsafe {
                android_surface::Instance::new(entry, instance).create_android_surface(&info, None)
            }?
        }
        #[cfg(target_os = "macos")]
        (RawDisplayHandle::AppKit(_), RawWindowHandle::AppKit(window)) => {
            let layer = unsafe { apple::appkit_layer(window) }?;
            return unsafe { apple::create_metal_surface(entry, instance, layer) };
        }
        #[cfg(target_os = "ios")]
        (RawDisplayHandle::UiKit(_), RawWindowHandle::UiKit(window)) => {
            let layer = unsafe { apple::uikit_layer(window) }?;
            return unsafe { apple::create_metal_surface(entry, instance, layer) };
        }
        _ => return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT),
    };
    Ok(CreatedSurface {
        handle,
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        _layer: None,
    })
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple {
    use super::*;
    use objc2::{MainThreadMarker, Message, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_core_foundation::{CGFloat, CGRect};
    use objc2_quartz_core::{CALayer, CAMetalLayer};

    #[cfg(target_os = "macos")]
    pub(super) unsafe fn appkit_layer(
        handle: deadlib_window::raw_window_handle::AppKitWindowHandle,
    ) -> VkResult<Retained<CAMetalLayer>> {
        let _main_thread =
            MainThreadMarker::new().ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)?;
        // SAFETY: The handle borrows a live AppKit view on its main thread.
        let view: &AnyObject = unsafe { handle.ns_view.cast().as_ref() };
        if let Some(layer) = view.downcast_ref::<CAMetalLayer>() {
            return Ok(layer.retain());
        }
        let existing: Option<Retained<CALayer>> = unsafe { msg_send![view, layer] };
        if let Some(layer) = existing.and_then(|layer| layer.downcast::<CAMetalLayer>().ok()) {
            return Ok(layer);
        }
        let layer = CAMetalLayer::new();
        unsafe {
            let _: () = msg_send![view, setLayer: &*layer];
            let _: () = msg_send![view, setWantsLayer: objc2::runtime::Bool::YES];
            let bounds: CGRect = msg_send![view, bounds];
            layer.setBounds(bounds);
            let window: Option<Retained<AnyObject>> = msg_send![view, window];
            if let Some(window) = window {
                let scale: CGFloat = msg_send![&*window, backingScaleFactor];
                layer.setContentsScale(scale);
            }
        }
        Ok(layer)
    }

    #[cfg(target_os = "ios")]
    pub(super) unsafe fn uikit_layer(
        handle: deadlib_window::raw_window_handle::UiKitWindowHandle,
    ) -> VkResult<Retained<CAMetalLayer>> {
        let _main_thread =
            MainThreadMarker::new().ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)?;
        let view: &AnyObject = unsafe { handle.ui_view.cast().as_ref() };
        let main: Retained<CALayer> = unsafe { msg_send![view, layer] };
        let layer = match main.downcast::<CAMetalLayer>() {
            Ok(layer) => layer,
            Err(main) => {
                let layer = CAMetalLayer::new();
                layer.setFrame(main.bounds());
                main.addSublayer(&layer);
                layer
            }
        };
        unsafe {
            let window: Option<Retained<AnyObject>> = msg_send![view, window];
            if let Some(window) = window {
                let screen: Retained<AnyObject> = msg_send![&*window, screen];
                let scale: CGFloat = msg_send![&*screen, nativeScale];
                let _: () = msg_send![view, setContentScaleFactor: scale];
            }
        }
        Ok(layer)
    }

    pub(super) unsafe fn create_metal_surface(
        entry: &Entry,
        instance: &Instance,
        layer: Retained<CAMetalLayer>,
    ) -> VkResult<CreatedSurface> {
        let info = vk::MetalSurfaceCreateInfoEXT::default().layer(Retained::as_ptr(&layer).cast());
        let handle = unsafe {
            metal_surface::Instance::new(entry, instance).create_metal_surface(&info, None)
        }?;
        Ok(CreatedSurface {
            handle,
            _layer: Some(layer),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_window::raw_window_handle::{
        AndroidDisplayHandle, AppKitDisplayHandle, UiKitDisplayHandle, WaylandDisplayHandle,
        WebDisplayHandle, WindowsDisplayHandle, XcbDisplayHandle, XlibDisplayHandle,
    };

    #[test]
    fn native_extension_order_and_optional_extensions() {
        // Constants can be duplicated by the linker; compare their C string
        // contents rather than assuming pointer identity across code units.
        fn strings(names: &InstanceExtensions) -> Vec<&'static CStr> {
            names
                .as_slice()
                .iter()
                .map(|&name| unsafe { CStr::from_ptr(name) })
                .collect()
        }
        let cases = [
            (
                RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
                win32_surface::NAME,
            ),
            (
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(std::ptr::NonNull::dangling())),
                wayland_surface::NAME,
            ),
            (
                RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
                xlib_surface::NAME,
            ),
            (
                RawDisplayHandle::Xcb(XcbDisplayHandle::new(None, 0)),
                xcb_surface::NAME,
            ),
            (
                RawDisplayHandle::Android(AndroidDisplayHandle::new()),
                android_surface::NAME,
            ),
            (
                RawDisplayHandle::AppKit(AppKitDisplayHandle::new()),
                metal_surface::NAME,
            ),
            (
                RawDisplayHandle::UiKit(UiKitDisplayHandle::new()),
                metal_surface::NAME,
            ),
        ];
        for (display, platform) in cases {
            let mut names = InstanceExtensions::new(display).unwrap();
            assert_eq!(strings(&names), [surface::NAME, platform]);
            names.push(ash::ext::debug_utils::NAME);
            names.push(ash::khr::portability_enumeration::NAME);
            assert_eq!(
                strings(&names),
                [
                    surface::NAME,
                    platform,
                    ash::ext::debug_utils::NAME,
                    ash::khr::portability_enumeration::NAME
                ]
            );
        }
        assert_eq!(
            InstanceExtensions::new(RawDisplayHandle::Web(WebDisplayHandle::new())).err(),
            Some(vk::Result::ERROR_EXTENSION_NOT_PRESENT)
        );
    }
}
