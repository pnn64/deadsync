//! A private queue handles only compositor releases. Queue and slot
//! ownership move with Surface, so listeners must never borrow its address.
use super::Size;
use deadlib_window::unix::{Listener, Proxy, Wayland};
use std::{
    ffi::{CStr, c_char},
    io,
    ptr::{null, null_mut},
    sync::OnceLock,
};

// wl_argument is a C union. Use the array entry point for the three
// fixed requests per frame, avoiding varargs decoding in libwayland.
#[repr(C)]
union Argument {
    object: Proxy,
    int: i32,
}
struct Functions {
    marshal:
        unsafe extern "C" fn(Proxy, u32, *const std::ffi::c_void, u32, u32, *mut Argument) -> Proxy,
    wl: &'static Wayland,
    create: unsafe extern "C" fn(Proxy) -> Proxy,
    destroy: unsafe extern "C" fn(Proxy),
    wrap: unsafe extern "C" fn(Proxy) -> Proxy,
    unwrap: unsafe extern "C" fn(Proxy),
    set_queue: unsafe extern "C" fn(Proxy, Proxy),
    roundtrip: unsafe extern "C" fn(Proxy, Proxy) -> i32,
    pending: unsafe extern "C" fn(Proxy, Proxy) -> i32,
    dispatch: unsafe extern "C" fn(Proxy, Proxy) -> i32,
    data: unsafe extern "C" fn(Proxy) -> Proxy,
    set_data: unsafe extern "C" fn(Proxy, Proxy),
}
fn functions() -> Option<&'static Functions> {
    static API: OnceLock<Option<Functions>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let wl = Wayland::load()?;
        let lib = &wl.lib;
        Some(Functions {
            wl,
            marshal: lib.get(c"wl_proxy_marshal_array_flags")?,
            create: lib.get(c"wl_display_create_queue")?,
            destroy: lib.get(c"wl_event_queue_destroy")?,
            wrap: lib.get(c"wl_proxy_create_wrapper")?,
            unwrap: lib.get(c"wl_proxy_wrapper_destroy")?,
            set_queue: lib.get(c"wl_proxy_set_queue")?,
            roundtrip: lib.get(c"wl_display_roundtrip_queue")?,
            pending: lib.get(c"wl_display_dispatch_queue_pending")?,
            dispatch: lib.get(c"wl_display_dispatch_queue")?,
            data: lib.get(c"wl_proxy_get_user_data")?,
            set_data: lib.get(c"wl_proxy_set_user_data")?,
        })
    })
    .as_ref()
}
#[derive(Default)]
struct Slot {
    pool: Proxy,
    buffer: Proxy,
    capacity: i32,
}
pub(super) struct Queue {
    api: &'static Functions,
    display: Proxy,
    surface: Proxy,
    queue: Proxy,
    shm: Proxy,
    version: u32,
    slots: [Slot; 2],
}

unsafe extern "C" fn global(
    data: Proxy,
    registry: Proxy,
    id: u32,
    name: *const c_char,
    version: u32,
) {
    // SAFETY: the registry exists only during the synchronous roundtrip.
    let q = unsafe { &mut *data.cast::<Queue>() };
    if q.shm.is_null() && version != 0 && unsafe { CStr::from_ptr(name) } == c"wl_shm" {
        let wl = q.api.wl;
        q.shm =
            unsafe { (wl.marshal)(registry, 0, wl.shm, 1, 0, id, name, 1u32, null_mut::<()>()) };
    }
}
unsafe extern "C" fn removed(_: Proxy, _: Proxy, _: u32) {}
unsafe extern "C" fn release(_: Proxy, buffer: Proxy) {
    // A non-null user-data value is the in-flight flag, never dereferenced.
    unsafe { (functions().unwrap().set_data)(buffer, null_mut()) }
}
static REGISTRY: Listener<2> = Listener([global as _, removed as _]);
static BUFFER: Listener<1> = Listener([release as _]);

impl Queue {
    pub(super) unsafe fn new(display: Proxy, surface: Proxy) -> io::Result<Self> {
        #[cfg(target_os = "freebsd")]
        const ENOSYS: i32 = 78;
        #[cfg(not(target_os = "freebsd"))]
        const ENOSYS: i32 = 38;
        let api = functions().ok_or_else(|| io::Error::from_raw_os_error(ENOSYS))?;
        let wl = api.wl;
        // SAFETY: Window owns display and surface. Create a wrapper so the
        // registry inherits our queue before the event thread can see it.
        unsafe {
            let mut q = Self {
                api,
                display,
                surface,
                queue: (api.create)(display),
                shm: null_mut(),
                version: (wl.version)(surface),
                slots: Default::default(),
            };
            let fail = || io::Error::from_raw_os_error(5);
            if q.queue.is_null() {
                return Err(fail());
            }
            let wrapper = (api.wrap)(display);
            if wrapper.is_null() {
                return Err(fail());
            }
            (api.set_queue)(wrapper, q.queue);
            let reg = (wl.marshal)(wrapper, 1, wl.registry, 1, 0, null_mut::<()>());
            (api.unwrap)(wrapper);
            if reg.is_null() {
                return Err(fail());
            }
            let ok = (wl.listen)(reg, REGISTRY.0.as_ptr(), (&raw mut q).cast()) == 0
                && (api.roundtrip)(display, q.queue) >= 0;
            (wl.destroy)(reg);
            if !ok || q.shm.is_null() {
                return Err(fail());
            }
            Ok(q)
        }
    }

    pub(super) fn wait(&mut self, index: usize) -> io::Result<()> {
        let buffer = self.slots[index].buffer;
        // SAFETY: only this thread dispatches the private queue.
        unsafe {
            while !(self.api.data)(buffer).is_null() {
                if (self.api.dispatch)(self.display, self.queue) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }

    pub(super) fn resize(&mut self, index: usize, fd: i32, size: Size) -> bool {
        let slot = &mut self.slots[index];
        let wl = self.api.wl;
        // SAFETY: the file is sized before attaching. Retain the old buffer
        // until its replacement and release listener both exist.
        unsafe {
            if !slot.buffer.is_null() && !(self.api.data)(slot.buffer).is_null() {
                return false;
            }
            if slot.pool.is_null() {
                slot.pool = (wl.marshal)(
                    self.shm,
                    0,
                    wl.pool,
                    1,
                    0,
                    null_mut::<()>(),
                    fd,
                    size.capacity,
                );
                if slot.pool.is_null() {
                    return false;
                }
                slot.capacity = size.capacity;
            } else if size.capacity > slot.capacity {
                (wl.marshal)(slot.pool, 2, null(), 1, 0, size.capacity);
                slot.capacity = size.capacity;
            }
            // wl_shm_pool.create_buffer, offset zero, XRGB8888.
            let next = (wl.marshal)(
                slot.pool,
                0,
                wl.buffer,
                1,
                0,
                null_mut::<()>(),
                0,
                size.width,
                size.height,
                size.stride,
                1u32,
            );
            if next.is_null() {
                return false;
            }
            if (wl.listen)(next, BUFFER.0.as_ptr(), null_mut()) != 0 {
                (wl.marshal)(next, 0, null(), 1, 1);
                return false;
            }
            if !slot.buffer.is_null() {
                (wl.marshal)(slot.buffer, 0, null(), 1, 1);
            }
            slot.buffer = next;
        }
        true
    }

    pub(super) fn present(&mut self, index: usize, size: Size) {
        let api = self.api;
        let wl = api.wl;
        let buffer = self.slots[index].buffer;
        // SAFETY: the pool stays mapped until release. Use damage_buffer on
        // v4 surfaces and damage the entire logical surface on older ones.
        unsafe {
            (api.pending)(self.display, self.queue);
            (api.set_data)(buffer, buffer);
            let mut attach = [
                Argument { object: buffer },
                Argument { int: 0 },
                Argument { int: 0 },
            ];
            let (opcode, width, height) = if self.version >= 4 {
                (9, size.width, size.height)
            } else {
                (2, i32::MAX, i32::MAX)
            };
            let mut damage = [
                Argument { int: 0 },
                Argument { int: 0 },
                Argument { int: width },
                Argument { int: height },
            ];
            (api.marshal)(
                self.surface,
                1,
                null(),
                self.version,
                0,
                attach.as_mut_ptr(),
            );
            (api.marshal)(
                self.surface,
                opcode,
                null(),
                self.version,
                0,
                damage.as_mut_ptr(),
            );
            (api.marshal)(self.surface, 6, null(), self.version, 0, null_mut());
            (wl.flush)(self.display);
        }
    }

    pub(super) fn clear(&mut self) {
        for slot in &mut self.slots {
            // wl_buffer.destroy and wl_shm_pool.destroy consume their proxies.
            unsafe {
                if !slot.buffer.is_null() {
                    (self.api.wl.marshal)(slot.buffer, 0, null(), 1, 1);
                }
                if !slot.pool.is_null() {
                    (self.api.wl.marshal)(slot.pool, 1, null(), 1, 1);
                }
            }
            *slot = Slot::default();
        }
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        self.clear();
        unsafe {
            if !self.shm.is_null() {
                (self.api.wl.destroy)(self.shm);
            }
            if !self.queue.is_null() {
                (self.api.destroy)(self.queue);
            }
        }
    }
}
