//! Vulkan window-system interop for the handles provided by deadlib-window.
//! The platform mappings follow ash-window (LICENSE-ash-window-MIT); Apple
//! layer selection follows raw-window-metal (LICENSE-raw-window-metal-MIT).

use crate::{
    api::{Entry, Instance},
    vk::{self, VkResult},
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
            RawDisplayHandle::Windows(_) => c"VK_KHR_win32_surface",
            RawDisplayHandle::Wayland(_) => c"VK_KHR_wayland_surface",
            RawDisplayHandle::Xlib(_) => c"VK_KHR_xlib_surface",
            RawDisplayHandle::Xcb(_) => c"VK_KHR_xcb_surface",
            RawDisplayHandle::Android(_) => c"VK_KHR_android_surface",
            RawDisplayHandle::AppKit(_) | RawDisplayHandle::UiKit(_) => c"VK_EXT_metal_surface",
            _ => return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT),
        };
        Ok(Self {
            names: [
                c"VK_KHR_surface".as_ptr(),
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
    _layer: Option<apple::Layer>,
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
            unsafe { instance.create_win32_surface(entry, &info) }?
        }
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
            let info = vk::WaylandSurfaceCreateInfoKHR::default()
                .display(display.display.as_ptr())
                .surface(window.surface.as_ptr());
            unsafe { instance.create_wayland_surface(entry, &info) }?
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
            unsafe { instance.create_xlib_surface(entry, &info) }?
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
            unsafe { instance.create_xcb_surface(entry, &info) }?
        }
        (RawDisplayHandle::Android(_), RawWindowHandle::AndroidNdk(window)) => {
            let info =
                vk::AndroidSurfaceCreateInfoKHR::default().window(window.a_native_window.as_ptr());
            unsafe { instance.create_android_surface(entry, &info) }?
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
#[path = "native_surface/apple.rs"]
mod apple;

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
                c"VK_KHR_win32_surface",
            ),
            (
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(std::ptr::NonNull::dangling())),
                c"VK_KHR_wayland_surface",
            ),
            (
                RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
                c"VK_KHR_xlib_surface",
            ),
            (
                RawDisplayHandle::Xcb(XcbDisplayHandle::new(None, 0)),
                c"VK_KHR_xcb_surface",
            ),
            (
                RawDisplayHandle::Android(AndroidDisplayHandle::new()),
                c"VK_KHR_android_surface",
            ),
            (
                RawDisplayHandle::AppKit(AppKitDisplayHandle::new()),
                c"VK_EXT_metal_surface",
            ),
            (
                RawDisplayHandle::UiKit(UiKitDisplayHandle::new()),
                c"VK_EXT_metal_surface",
            ),
        ];
        for (display, platform) in cases {
            let mut names = InstanceExtensions::new(display).unwrap();
            assert_eq!(strings(&names), [c"VK_KHR_surface", platform]);
            names.push(c"VK_EXT_debug_utils");
            names.push(c"VK_KHR_portability_enumeration");
            assert_eq!(
                strings(&names),
                [
                    c"VK_KHR_surface",
                    platform,
                    c"VK_EXT_debug_utils",
                    c"VK_KHR_portability_enumeration"
                ]
            );
        }
        assert_eq!(
            InstanceExtensions::new(RawDisplayHandle::Web(WebDisplayHandle::new())).err(),
            Some(vk::Result::ERROR_EXTENSION_NOT_PRESENT)
        );
    }
}
