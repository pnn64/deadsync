//! Xlib owns the event queue. Only consume replies addressed to this surface.
//! Use core XCB for descriptor passing so libxcb-shm is not a dependency.
use super::{Result, shared_file};
use deadlib_window::unix::Library;
use std::{
    ffi::{c_char, c_void},
    fs::File,
    io,
    os::fd::IntoRawFd,
    ptr::{null, null_mut},
    sync::OnceLock,
};

type Ptr = *mut c_void;
#[repr(C)]
struct Cookie {
    sequence: u32,
}
#[repr(C)]
struct Iter<T> {
    data: *const T,
    rem: i32,
    index: i32,
}
// Only the prefixes read here are needed. The XCB iterators advance the
// pointers, including variable-length screens and depth records.
#[repr(C)]
struct Format {
    depth: u8,
    bpp: u8,
}
#[repr(C)]
struct Visual {
    id: u32,
    class: u8,
    bits: u8,
    entries: u16,
    red: u32,
    green: u32,
    blue: u32,
}
#[repr(C)]
struct Geometry {
    response: u8,
    depth: u8,
}
#[repr(C)]
struct Attributes {
    head: [u8; 8],
    visual: u32,
}
#[repr(C)]
struct Extension {
    name: *const c_char,
    id: i32,
}
#[repr(C)]
struct Request {
    count: usize,
    extension: *mut Extension,
    opcode: u8,
    void: u8,
}
#[derive(Default)]
#[repr(C)]
struct IoVec {
    data: Ptr,
    len: usize,
}
// XCB assigns the global extension ID under its own lock. Never create
// a Rust reference to this mutable C object.
static mut SHM: Extension = Extension {
    name: c"MIT-SHM".as_ptr(),
    id: 0,
};
unsafe extern "C" {
    fn free(p: Ptr);
}

type SendFd = unsafe extern "C" fn(Ptr, i32, *mut IoVec, *const Request, u32, *mut i32) -> u32;
macro_rules! xcb {
    ($($name:ident:fn($($arg:ty),*) $(->$ret:ty)?),* $(,)?)=>{
        struct Api {
            $($name:unsafe extern "C" fn($($arg),*) $(->$ret)?,)*
            send_fd:Option<SendFd>,
            bridge:Option<unsafe extern "C" fn(Ptr)->Ptr>,
        }
        impl Api {
            fn get()->Option<&'static Self>{
                static API:OnceLock<Option<Api>>=OnceLock::new();
                // SAFETY: the symbols below follow the libxcb.so.1 ABI.
                API.get_or_init(||unsafe{
                    let lib=Library::open(c"libxcb.so.1")?;
                    Some(Self{
                        $($name:lib.get(std::ffi::CStr::from_bytes_with_nul(concat!("xcb_",stringify!($name),"\0").as_bytes()).unwrap())?,)*
                        send_fd:lib.get(c"xcb_send_request_with_fds"),
                        bridge:Library::open(c"libX11-xcb.so.1").and_then(|b|b.get(c"XGetXCBConnection")),
                    })
                }).as_ref()
            }
        }
    }
}
xcb! {
    connect:fn(*const c_char,*mut i32)->Ptr,
    disconnect:fn(Ptr),
    connection_has_error:fn(Ptr)->i32,
    generate_id:fn(Ptr)->u32,
    get_setup:fn(Ptr)->*const u8,
    setup_pixmap_formats_iterator:fn(*const u8)->Iter<Format>,
    format_next:fn(*mut Iter<Format>),
    setup_roots_iterator:fn(*const u8)->Iter<u8>,
    screen_next:fn(*mut Iter<u8>),
    screen_allowed_depths_iterator:fn(*const u8)->Iter<u8>,
    depth_next:fn(*mut Iter<u8>),
    depth_visuals_iterator:fn(*const u8)->Iter<Visual>,
    visualtype_next:fn(*mut Iter<Visual>),
    get_geometry:fn(Ptr,u32)->Cookie,
    get_geometry_reply:fn(Ptr,Cookie,*mut Ptr)->*mut Geometry,
    get_window_attributes:fn(Ptr,u32)->Cookie,
    get_window_attributes_reply:fn(Ptr,Cookie,*mut Ptr)->*mut Attributes,
    create_gc_checked:fn(Ptr,u32,u32,u32,*const u32)->Cookie,
    free_gc_checked:fn(Ptr,u32)->Cookie,
    request_check:fn(Ptr,Cookie)->Ptr,
    discard_reply:fn(Ptr,u32),
    get_extension_data:fn(Ptr,*mut Extension)->*const u8,
    prefetch_extension_data:fn(Ptr,*mut Extension),
    send_request:fn(Ptr,i32,*mut IoVec,*const Request)->u32,
    put_image_checked:fn(Ptr,u8,u32,u32,u16,u16,i16,i16,u8,u8,u32,*const u8)->Cookie,
    get_maximum_request_length:fn(Ptr)->u32,
    get_input_focus:fn(Ptr)->Cookie,
    get_input_focus_reply:fn(Ptr,Cookie,*mut Ptr)->Ptr,
}

pub(super) struct Connection {
    api: &'static Api,
    conn: Ptr,
    window: u32,
    gc: u32,
    pending: Cookie,
    segment: u32,
    max_words: u32,
    depth: u8,
    owned: bool,
    lost: bool,
}

impl Connection {
    fn supported(&self, visual: u32) -> bool {
        if !matches!(self.depth, 24 | 32) {
            return false;
        }
        let a = self.api;
        // SAFETY: the setup and all nested records live with the connection.
        unsafe {
            let setup = (a.get_setup)(self.conn);
            let mut f = (a.setup_pixmap_formats_iterator)(setup);
            while f.rem > 0 && !((*f.data).depth == self.depth && (*f.data).bpp == 32) {
                (a.format_next)(&mut f);
            }
            if f.rem == 0 {
                return false;
            }
            // xcb_setup_t.image_byte_order, byte 30 of the connection setup.
            let native = *setup.add(30) == u8::from(cfg!(target_endian = "big"));
            let masks = if native {
                (0xff0000, 0xff00, 0xff)
            } else {
                (0xff00, 0xff0000, 0xff000000)
            };
            let mut s = (a.setup_roots_iterator)(setup);
            while s.rem > 0 {
                let mut d = (a.screen_allowed_depths_iterator)(s.data);
                while d.rem > 0 {
                    if *d.data == self.depth {
                        let mut v = (a.depth_visuals_iterator)(d.data);
                        while v.rem > 0 {
                            let t = &*v.data;
                            if t.id == visual
                                && matches!(t.class, 4 | 5)
                                && (t.red, t.green, t.blue) == masks
                            {
                                return true;
                            }
                            (a.visualtype_next)(&mut v);
                        }
                    }
                    (a.depth_next)(&mut d);
                }
                (a.screen_next)(&mut s);
            }
        }
        false
    }

    fn request<const N: usize>(
        &self,
        opcode: u8,
        mut words: [u32; N],
        file: Option<File>,
        probe: bool,
    ) -> u32 {
        let req = Request {
            count: 1,
            extension: &raw mut SHM,
            opcode,
            void: 1,
        };
        let flags = if probe { 1 } else { 4 }; // CHECKED / DISCARD_REPLY
        let mut vec = [
            IoVec::default(),
            IoVec::default(),
            IoVec {
                data: words.as_mut_ptr().cast(),
                len: size_of_val(&words),
            },
        ];
        // SAFETY: all requests are whole words. XCB reserves the two
        // preceding iovecs, copies the request and consumes any descriptor.
        unsafe {
            if let Some(file) = file {
                let Some(send) = self.api.send_fd else {
                    return 0;
                };
                send(
                    self.conn,
                    flags,
                    vec.as_mut_ptr().add(2),
                    &req,
                    1,
                    &mut file.into_raw_fd(),
                )
            } else {
                (self.api.send_request)(self.conn, flags, vec.as_mut_ptr().add(2), &req)
            }
        }
    }
    fn check(&self, seq: u32) -> bool {
        if seq == 0 {
            return false;
        }
        let error = unsafe { (self.api.request_check)(self.conn, Cookie { sequence: seq }) };
        if error.is_null() {
            true
        } else {
            unsafe { free(error) };
            false
        }
    }

    pub(super) unsafe fn new(
        display: Ptr,
        xlib: bool,
        window: u32,
        visual: &mut u32,
    ) -> Result<(Self, bool)> {
        let failed = || io::Error::from_raw_os_error(5);
        let a = Api::get().ok_or_else(failed)?;
        // SAFETY: a non-null display is borrowed for the lifetime of the
        // retained window. Only a separate connection is ours to close.
        unsafe {
            let owned = display.is_null();
            let c = if owned {
                (a.connect)(null(), null_mut())
            } else if xlib {
                a.bridge.ok_or_else(failed)?(display)
            } else {
                display
            };
            if c.is_null() {
                return Err(failed().into());
            }
            let mut s = Self {
                api: a,
                conn: c,
                window,
                gc: 0,
                pending: Cookie { sequence: 0 },
                segment: 0,
                max_words: 0,
                depth: 0,
                owned,
                lost: false,
            };
            if (a.connection_has_error)(c) != 0 {
                return Err(failed().into());
            }
            let gc = (a.generate_id)(c);
            if gc == u32::MAX {
                return Err(failed().into());
            }
            if a.send_fd.is_some() {
                (a.prefetch_extension_data)(c, &raw mut SHM);
            }
            let created = (a.create_gc_checked)(c, gc, window, 1 << 16, &0);
            let mut probe = None;
            if a.send_fd.is_some() {
                let info = (a.get_extension_data)(c, &raw mut SHM);
                // Only open a probe file if the server advertises MIT-SHM.
                if !info.is_null()
                    && *info.add(8) != 0
                    && let Ok(file) = shared_file(4096)
                {
                    let id = (a.generate_id)(c);
                    if id != u32::MAX {
                        let attach = s.request(6, [0, id, 0], Some(file), true);
                        let detach = s.request(2, [0, id], None, true);
                        probe = Some((attach, detach));
                    }
                }
            }
            // The geometry reply also fences the checked requests above.
            // Reading it first avoids a separate XCB synchronization request.
            let attrs = (*visual == 0).then(|| (a.get_window_attributes)(c, window));
            let geometry = (a.get_geometry)(c, window);
            let g = (a.get_geometry_reply)(c, geometry, null_mut());
            if !g.is_null() {
                s.depth = (*g).depth;
                free(g.cast());
            }
            if let Some(cookie) = attrs {
                let r = (a.get_window_attributes_reply)(c, cookie, null_mut());
                if !r.is_null() {
                    *visual = (*r).visual;
                    free(r.cast());
                }
            }
            if s.check(created.sequence) {
                s.gc = gc;
            }
            // Consume both checked replies even if the first request failed.
            let shared = probe.is_some_and(|(attach, detach)| s.check(attach) & s.check(detach));
            if s.gc == 0 || s.depth == 0 || *visual == 0 || (a.connection_has_error)(c) != 0 {
                return Err(failed().into());
            }
            if !s.supported(*visual) {
                return Err(
                    io::Error::other(format!("unsupported X11 pixel visual 0x{visual:x}")).into(),
                );
            }
            if !shared {
                s.max_words = (a.get_maximum_request_length)(c);
            }
            Ok((s, shared))
        }
    }

    pub(super) fn replace(&mut self, file: File) -> bool {
        let id = unsafe { (self.api.generate_id)(self.conn) };
        if id == u32::MAX
            || self.request(
                6,
                [0, id, u32::from_ne_bytes([1, 0, 0, 0])],
                Some(file),
                false,
            ) == 0
        {
            return false;
        }
        if self.segment != 0 {
            self.request(2, [0, self.segment], None, false);
        }
        self.segment = id;
        true
    }

    #[inline]
    pub(super) fn wait(&mut self) -> Result<()> {
        if self.pending.sequence != 0 {
            let pending = std::mem::replace(&mut self.pending, Cookie { sequence: 0 });
            let reply = unsafe { (self.api.get_input_focus_reply)(self.conn, pending, null_mut()) };
            self.lost |= reply.is_null();
            unsafe {
                free(reply);
            }
        }
        if self.lost {
            Err(io::Error::other("X11 buffer synchronization failed").into())
        } else {
            Ok(())
        }
    }

    pub(super) unsafe fn present(&mut self, w: u16, h: u16, pixels: *const u32) -> bool {
        let a = self.api;
        if !pixels.is_null() {
            let count = u32::from(w) * u32::from(h);
            // PutImage has a 24-byte header plus a possible BIG-REQUESTS word.
            let words = count + 6;
            if count > u32::MAX / 4 || words + u32::from(words > 65535) > self.max_words {
                return false;
            }
            let put = unsafe {
                (a.put_image_checked)(
                    self.conn,
                    2,
                    self.window,
                    self.gc,
                    w,
                    h,
                    0,
                    0,
                    0,
                    self.depth,
                    count * 4,
                    pixels.cast(),
                )
            };
            if put.sequence == 0 {
                return false;
            }
            unsafe {
                (a.discard_reply)(self.conn, put.sequence);
            }
            return true;
        }
        if self.wait().is_err() {
            return false;
        }
        // MIT-SHM PutImage, native byte order, source and destination at zero.
        let [a0, a1] = w.to_ne_bytes();
        let [b0, b1] = h.to_ne_bytes();
        let size = u32::from_ne_bytes([a0, a1, b0, b1]);
        let format = u32::from_ne_bytes([self.depth, 2, 0, 0]);
        let put = [
            0,
            self.window,
            self.gc,
            size,
            0,
            size,
            0,
            format,
            self.segment,
            0,
        ];
        // Fence the shared image read before returning the mapping to Rust.
        if self.request(3, put, None, false) != 0 {
            self.pending = unsafe { (a.get_input_focus)(self.conn) };
            if self.pending.sequence != 0 {
                return true;
            }
        }
        self.lost = true;
        false
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.wait();
        if self.segment != 0 {
            self.request(2, [0, self.segment], None, false);
        }
        unsafe {
            if self.gc != 0 {
                let cookie = (self.api.free_gc_checked)(self.conn, self.gc);
                (self.api.discard_reply)(self.conn, cookie.sequence);
            }
            if self.owned {
                (self.api.disconnect)(self.conn);
            }
        }
    }
}
