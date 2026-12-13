//! Borrowed native handles for the render backends.
//!
//! The public names, field types, variant order and diagnostics follow
//! raw-window-handle 0.6.2 (see LICENSE-raw-window-handle-MIT). The records
//! contain no ownership or dispatch state. A renderer that retains a raw
//! pointer must also retain the owning window and respect OS thread rules.

use std::{
    borrow::Borrow,
    ffi::{c_int, c_ulong, c_void},
    fmt,
    marker::PhantomData,
    num::{NonZeroIsize, NonZeroU32},
    ptr::NonNull,
    rc::Rc,
    sync::Arc,
};

/// An unsupported handle or one unavailable in the current context.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum HandleError {
    NotSupported,
    Unavailable,
}

impl fmt::Display for HandleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotSupported => {
                "the underlying handle cannot be represented using the types in this crate"
            }
            Self::Unavailable => "the underlying handle is not available",
        })
    }
}
impl std::error::Error for HandleError {}

// Each entry defines a public record, its constructor and its raw variant.
// Fields after the constructor arguments are optional platform metadata.
macro_rules! records {
    ($raw:ident { $(
        $variant:ident => $record:ident($($arg:ident: $ty:ty),*)
            $({$($extra:ident: $kind:ty = $initial:expr),*})?;
    )* }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $raw {
            $($variant($record),)*
        }

        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
            #[non_exhaustive]
            pub struct $record {
                $(pub $arg: $ty,)*
                $($(pub $extra: $kind,)*)?
            }

            impl $record {
                #[inline]
                pub const fn new($($arg: $ty),*) -> Self {
                    Self { $($arg,)* $($($extra: $initial,)*)? }
                }
            }

            impl From<$record> for $raw {
                #[inline]
                fn from(value: $record) -> Self {
                    Self::$variant(value)
                }
            }
        )*
    };
}

records! {
    RawWindowHandle {
        UiKit => UiKitWindowHandle(ui_view: NonNull<c_void>) {ui_view_controller: Option<NonNull<c_void>> = None};
        AppKit => AppKitWindowHandle(ns_view: NonNull<c_void>);
        Orbital => OrbitalWindowHandle(window: NonNull<c_void>);
        OhosNdk => OhosNdkWindowHandle(native_window: NonNull<c_void>);
        Xlib => XlibWindowHandle(window: c_ulong) {visual_id: c_ulong = 0};
        Xcb => XcbWindowHandle(window: NonZeroU32) {visual_id: Option<NonZeroU32> = None};
        Wayland => WaylandWindowHandle(surface: NonNull<c_void>);
        Drm => DrmWindowHandle(plane: u32);
        Gbm => GbmWindowHandle(gbm_surface: NonNull<c_void>);
        Win32 => Win32WindowHandle(hwnd: NonZeroIsize) {hinstance: Option<NonZeroIsize> = None};
        WinRt => WinRtWindowHandle(core_window: NonNull<c_void>);
        Web => WebWindowHandle(id: u32);
        WebCanvas => WebCanvasWindowHandle(obj: NonNull<c_void>);
        WebOffscreenCanvas => WebOffscreenCanvasWindowHandle(obj: NonNull<c_void>);
        AndroidNdk => AndroidNdkWindowHandle(a_native_window: NonNull<c_void>);
        Haiku => HaikuWindowHandle(b_window: NonNull<c_void>) {b_direct_window: Option<NonNull<c_void>> = None};
    }
}

records! {
    RawDisplayHandle {
        UiKit => UiKitDisplayHandle();
        AppKit => AppKitDisplayHandle();
        Orbital => OrbitalDisplayHandle();
        Ohos => OhosDisplayHandle();
        Xlib => XlibDisplayHandle(display: Option<NonNull<c_void>>, screen: c_int);
        Xcb => XcbDisplayHandle(connection: Option<NonNull<c_void>>, screen: c_int);
        Wayland => WaylandDisplayHandle(display: NonNull<c_void>);
        Drm => DrmDisplayHandle(fd: i32);
        Gbm => GbmDisplayHandle(gbm_device: NonNull<c_void>);
        Windows => WindowsDisplayHandle();
        Web => WebDisplayHandle();
        Android => AndroidDisplayHandle();
        Haiku => HaikuDisplayHandle();
    }
}

// Forward through owners without cloning them or changing reference counts.
macro_rules! forward {
    ($provider:ident, $get:ident, $handle:ident, $($owner:ty),*) => {
        $(
            impl<T: $provider + ?Sized> $provider for $owner {
                #[inline]
                fn $get(&self) -> Result<$handle<'_>, HandleError> {
                    T::$get(self)
                }
            }
        )*
    };
}

macro_rules! borrowed {
    ($handle:ident, $raw:ident, $provider:ident, $get:ident, $legacy:ident, $get_raw:ident) => {
        /// A copyable view tied to the lifetime of the owner.
        #[repr(transparent)]
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $handle<'a>($raw, PhantomData<&'a ()>);

        impl<'a> $handle<'a> {
            /// # Safety
            /// The owner must keep all pointers in the raw handle valid for
            /// the full borrow. Native thread and display restrictions apply.
            #[inline]
            pub const unsafe fn borrow_raw(raw: $raw) -> Self {
                Self(raw, PhantomData)
            }

            #[inline]
            pub const fn as_raw(&self) -> $raw {
                self.0
            }
        }

        impl fmt::Debug for $handle<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_tuple(stringify!($handle)).field(&self.0).finish()
            }
        }

        impl AsRef<$raw> for $handle<'_> {
            #[inline]
            fn as_ref(&self) -> &$raw {
                &self.0
            }
        }

        impl Borrow<$raw> for $handle<'_> {
            #[inline]
            fn borrow(&self) -> &$raw {
                &self.0
            }
        }

        impl From<$handle<'_>> for $raw {
            #[inline]
            fn from(value: $handle<'_>) -> Self {
                value.0
            }
        }

        pub trait $provider {
            fn $get(&self) -> Result<$handle<'_>, HandleError>;
        }

        impl $provider for $handle<'_> {
            #[inline]
            fn $get(&self) -> Result<Self, HandleError> {
                Ok(*self)
            }
        }
        forward!($provider, $get, $handle, &T, &mut T, Box<T>, Rc<T>, Arc<T>);

        /// # Safety
        /// Implementors must supply stable native handles valid for the owner.
        #[deprecated(note = "Use the borrowed handle interface")]
        pub unsafe trait $legacy {
            fn $get_raw(&self) -> Result<$raw, HandleError>;
        }

        // SAFETY: the provider already guarantees a valid borrowed view.
        #[allow(deprecated)]
        unsafe impl<T: $provider + ?Sized> $legacy for T {
            #[inline]
            fn $get_raw(&self) -> Result<$raw, HandleError> {
                self.$get().map(Into::into)
            }
        }
    };
}

borrowed!(
    WindowHandle,
    RawWindowHandle,
    HasWindowHandle,
    window_handle,
    HasRawWindowHandle,
    raw_window_handle
);
borrowed!(
    DisplayHandle,
    RawDisplayHandle,
    HasDisplayHandle,
    display_handle,
    HasRawDisplayHandle,
    raw_display_handle
);

// These displays have no per-connection state, so the borrow is static.
macro_rules! stateless {
    ($($method:ident => $record:ident),*) => {
        $(
            impl Default for $record {
                fn default() -> Self {
                    Self::new()
                }
            }
            impl DisplayHandle<'static> {
                #[inline]
                pub fn $method() -> Self {
                    Self($record::new().into(), PhantomData)
                }
            }
        )*
    };
}

stateless! {
    uikit => UiKitDisplayHandle,
    appkit => AppKitDisplayHandle,
    orbital => OrbitalDisplayHandle,
    ohos => OhosDisplayHandle,
    windows => WindowsDisplayHandle,
    web => WebDisplayHandle,
    android => AndroidDisplayHandle,
    haiku => HaikuDisplayHandle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_identifiers_preserve_optional_metadata() {
        let xid = NonZeroU32::new(u32::MAX).unwrap();
        let mut xcb = XcbWindowHandle::new(xid);
        assert!(xcb.visual_id.is_none());
        xcb.visual_id = Some(xid);
        assert_eq!(RawWindowHandle::from(xcb), RawWindowHandle::Xcb(xcb));
        assert_eq!(XlibWindowHandle::new(c_ulong::MAX).visual_id, 0);
        let win = Win32WindowHandle::new(NonZeroIsize::new(-1).unwrap());
        assert_eq!(win.hwnd.get(), -1);
        assert!(win.hinstance.is_none());
    }

    #[test]
    fn owners_forward_borrows_without_cloning_or_hiding_errors() {
        struct Unavailable;
        impl HasWindowHandle for Unavailable {
            fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
                Err(HandleError::Unavailable)
            }
        }
        let window: Arc<dyn HasWindowHandle> = Arc::new(Unavailable);
        assert!(matches!(
            window.window_handle(),
            Err(HandleError::Unavailable)
        ));
        let display = Rc::new(DisplayHandle::windows());
        let borrowed = display.display_handle().unwrap();
        assert_eq!(Rc::strong_count(&display), 1);
        let raw: &RawDisplayHandle = borrowed.borrow();
        assert_eq!(*raw, WindowsDisplayHandle::new().into());
        assert_eq!(borrowed.as_raw(), *borrowed.as_ref());
    }
}
