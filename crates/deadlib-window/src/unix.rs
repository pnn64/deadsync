//! Run-time Unix desktop bindings used by the window and software surface.
//! Library handles live for the process so callbacks and render threads
//! can continue using their function tables after the event loop returns.
use std::ffi::{CStr, c_char, c_void};
use std::ptr::NonNull;

#[cfg_attr(target_os = "linux", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub struct Library(NonNull<c_void>);
impl Library {
    /// # Safety
    /// The caller must trust the library and its initialization routines.
    pub unsafe fn open(name: &CStr) -> Option<Self> {
        // RTLD_NOW | RTLD_LOCAL on Linux and FreeBSD.
        NonNull::new(unsafe { dlopen(name.as_ptr(), 2) }).map(Self)
    }

    /// # Safety
    /// T must be the exact function or data pointer type of the symbol.
    pub unsafe fn get<T: Copy>(&self, name: &CStr) -> Option<T> {
        const {
            assert!(size_of::<T>() == size_of::<*mut c_void>());
        }
        let ptr = NonNull::new(unsafe { dlsym(self.0.as_ptr(), name.as_ptr()) })?;
        Some(unsafe { std::mem::transmute_copy(&ptr) })
    }
}

// The client and software presenter share one immutable function table,
// but never dispatch each other's queues.
pub type Proxy = *mut c_void;
pub type Interface = *const c_void;
type Name = *const c_char;

pub struct Wayland {
    pub connect: unsafe extern "C" fn(Name) -> Proxy,
    pub disconnect: unsafe extern "C" fn(Proxy),
    pub roundtrip: unsafe extern "C" fn(Proxy) -> i32,
    pub fd: unsafe extern "C" fn(Proxy) -> i32,
    pub flush: unsafe extern "C" fn(Proxy) -> i32,
    pub prepare: unsafe extern "C" fn(Proxy) -> i32,
    pub cancel: unsafe extern "C" fn(Proxy),
    pub read: unsafe extern "C" fn(Proxy) -> i32,
    pub pending: unsafe extern "C" fn(Proxy) -> i32,
    pub version: unsafe extern "C" fn(Proxy) -> u32,
    pub marshal: unsafe extern "C" fn(Proxy, u32, Interface, u32, u32, ...) -> Proxy,
    pub listen: unsafe extern "C" fn(Proxy, *const *const c_void, Proxy) -> i32,
    pub destroy: unsafe extern "C" fn(Proxy),
    pub registry: Interface,
    pub surface: Interface,
    pub compositor: Interface,
    pub output: Interface,
    pub seat: Interface,
    pub pointer: Interface,
    pub keyboard: Interface,
    pub region: Interface,
    pub subcompositor: Interface,
    pub subsurface: Interface,
    pub shm: Interface,
    pub pool: Interface,
    pub buffer: Interface,
    pub lib: Library,
}

// SAFETY: this contains only process-lifetime symbols and immutable
// interface descriptors. No display, queue or proxy is stored here.
unsafe impl Send for Wayland {}
unsafe impl Sync for Wayland {}

impl Wayland {
    pub fn load() -> Option<&'static Self> {
        static TABLE: std::sync::OnceLock<Option<Wayland>> = std::sync::OnceLock::new();
        // SAFETY: signatures and interface objects follow libwayland-client.so.0.
        TABLE
            .get_or_init(|| unsafe {
                let lib = Library::open(c"libwayland-client.so.0")?;
                Some(Self {
                    connect: lib.get(c"wl_display_connect")?,
                    disconnect: lib.get(c"wl_display_disconnect")?,
                    roundtrip: lib.get(c"wl_display_roundtrip")?,
                    fd: lib.get(c"wl_display_get_fd")?,
                    flush: lib.get(c"wl_display_flush")?,
                    prepare: lib.get(c"wl_display_prepare_read")?,
                    cancel: lib.get(c"wl_display_cancel_read")?,
                    read: lib.get(c"wl_display_read_events")?,
                    pending: lib.get(c"wl_display_dispatch_pending")?,
                    version: lib.get(c"wl_proxy_get_version")?,
                    marshal: lib.get(c"wl_proxy_marshal_flags")?,
                    listen: lib.get(c"wl_proxy_add_listener")?,
                    destroy: lib.get(c"wl_proxy_destroy")?,
                    registry: lib.get(c"wl_registry_interface")?,
                    surface: lib.get(c"wl_surface_interface")?,
                    compositor: lib.get(c"wl_compositor_interface")?,
                    output: lib.get(c"wl_output_interface")?,
                    seat: lib.get(c"wl_seat_interface")?,
                    pointer: lib.get(c"wl_pointer_interface")?,
                    keyboard: lib.get(c"wl_keyboard_interface")?,
                    region: lib.get(c"wl_region_interface")?,
                    subcompositor: lib.get(c"wl_subcompositor_interface")?,
                    subsurface: lib.get(c"wl_subsurface_interface")?,
                    shm: lib.get(c"wl_shm_interface")?,
                    pool: lib.get(c"wl_shm_pool_interface")?,
                    buffer: lib.get(c"wl_buffer_interface")?,
                    lib,
                })
            })
            .as_ref()
    }
}

/// A static listener table. Each entry has the signature of the corresponding
/// event in the interface descriptor and remains live through proxy destruction.
#[repr(transparent)]
pub struct Listener<const N: usize>(pub [*const c_void; N]);
// SAFETY: static tables contain function addresses, never callback state.
unsafe impl<const N: usize> Sync for Listener<N> {}
