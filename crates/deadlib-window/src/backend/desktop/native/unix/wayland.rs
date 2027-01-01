//! The owner thread alone dispatches the default queue. Listener data is
//! backed by stable Box allocations until its proxies are destroyed. Do not
//! hold references into those allocations across roundtrip or dispatch.
use super::*;
use crate::unix::{Interface, Listener, Wayland};
use std::ffi::CString;
use std::os::fd::{FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

pub(crate) static API: Api = Api {
    open,
    close,
    outputs,
    create,
    destroy,
    command,
    pump,
};

#[inline]
fn wl() -> &'static Wayland {
    Wayland::load().unwrap()
}
macro_rules! send {
 ($p:expr,$op:expr $(,$arg:expr)*)=>{{
    let p=$p;let api=wl();
    (api.marshal)(p,$op,null(),(api.version)(p),0 $(,$arg)*);
 }}
}
macro_rules! new_proxy {
 ($p:expr,$op:expr,$iface:expr $(,$arg:expr)*)=>{{
    let p=$p;let api=wl();
    (api.marshal)(p,$op,$iface,(api.version)(p),0,null::<c_void>() $(,$arg)*)
 }}
}
unsafe fn release(p: Ptr) {
    if !p.is_null() {
        unsafe {
            (wl().marshal)(p, 0, null(), (wl().version)(p), 1);
        }
    }
}
unsafe fn listen<T, const N: usize>(p: Ptr, table: &'static Listener<N>, data: *mut T) -> bool {
    !p.is_null() && unsafe { (wl().listen)(p, table.0.as_ptr(), data.cast()) == 0 }
}
mod frame;
mod input;
mod output;
mod protocol;
use protocol::*;

unsafe extern "C" {
    fn mmap(addr: Ptr, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> Ptr;
    fn munmap(addr: Ptr, len: usize) -> i32;
}
#[derive(Default)]
struct Window {
    next: *mut Window,
    server: *mut Server,
    rust: *const State,
    surface: Ptr,
    xdg: Ptr,
    top: Ptr,
    deco: Ptr,
    fraction: Ptr,
    view: Ptr,
    entered: Vec<*mut Output>,
    strips: [Ptr; 4],
    roles: [Ptr; 4],
    client: bool,
    maximized: bool,
    game_title: bool,
    last_click: u32,
    width: i32,
    height: i32,
    pending: (i32, i32),
    normal: (i32, i32),
    scale: i32,
    configured: bool,
    fixed: bool,
    fullscreen: bool,
    constrained: bool,
    transparent: bool,
    cursor: bool,
}
#[derive(Default, Clone, Copy, PartialEq)]
struct Mode {
    width: i32,
    height: i32,
    rate: i32,
}
#[derive(Default)]
struct Output {
    next: *mut Output,
    server: *mut Server,
    proxy: Ptr,
    logical: Ptr,
    has_position: bool,
    id: u32,
    x: i32,
    y: i32,
    scale: i32,
    current: Mode,
    modes: Vec<Mode>,
    name: Option<CString>,
}
#[derive(Default)]
struct Server {
    d: Ptr,
    fd: i32,
    registry: Ptr,
    wm: Ptr,
    compositor: Ptr,
    seat: Ptr,
    keyboard: Ptr,
    pointer: Ptr,
    decoration: Ptr,
    fractional: Ptr,
    viewporter: Ptr,
    shapes: Ptr,
    shape: Ptr,
    logical_manager: Ptr,
    shm: Ptr,
    subcompositor: Ptr,
    arrow: Ptr,
    mouse_x: i32,
    mouse_y: i32,
    strip: usize,
    outputs: *mut Output,
    head: *mut Window,
    focus: *mut Window,
    hover: *mut Window,
    context: Ptr,
    keymap: Ptr,
    keys: Ptr,
    compose: Ptr,
    serial: u32,
    repeat: u32,
    delay: i32,
    rate: i32,
    next: Option<Instant>,
}
use output::outputs;

unsafe extern "C" fn ping(_: Ptr, p: Ptr, serial: u32) {
    unsafe {
        send!(p, 3, serial);
    }
}
static WM_EVENTS: Listener<1> = Listener([ping as _]);
static REGISTRY_EVENTS: Listener<2> = Listener([global as _, output::remove as _]);

unsafe extern "C" fn global(s: *mut Server, reg: Ptr, id: u32, name: Name, v: u32) {
    unsafe {
        let api = wl();
        let bind = |iface, limit| {
            let version = v.min(limit);
            (api.marshal)(
                reg,
                0,
                iface,
                version,
                0,
                id,
                name,
                version,
                null::<c_void>(),
            )
        };
        match CStr::from_ptr(name).to_bytes() {
            b"wl_compositor" => (*s).compositor = bind(api.compositor, 4),
            b"wl_shm" => (*s).shm = bind(api.shm, 1),
            b"wl_subcompositor" => (*s).subcompositor = bind(api.subcompositor, 1),
            b"xdg_wm_base" => {
                (*s).wm = bind(WM.ptr(), 5);
                listen((*s).wm, &WM_EVENTS, s);
            }
            b"wl_seat" if (*s).seat.is_null() => {
                (*s).seat = bind(api.seat, 4);
                listen((*s).seat, &input::SEAT, s);
            }
            b"wl_output" => output::add(s, id, bind(api.output, 4)),
            b"zxdg_output_manager_v1" => {
                (*s).logical_manager = bind(OUTPUT_MANAGER.ptr(), 3);
                let mut p = (*s).outputs;
                while !p.is_null() {
                    output::logical(p);
                    p = (*p).next;
                }
            }
            b"zxdg_decoration_manager_v1" => (*s).decoration = bind(DECORATIONS.ptr(), 1),
            b"wp_fractional_scale_manager_v1" => (*s).fractional = bind(FRACTIONS.ptr(), 1),
            b"wp_viewporter" => (*s).viewporter = bind(VIEWPORTER.ptr(), 1),
            b"wp_cursor_shape_manager_v1" => (*s).shapes = bind(SHAPES.ptr(), 1),
            _ => {}
        }
    }
}

unsafe extern "C" fn close(ptr: usize) {
    unsafe {
        let s = Box::from_raw(ptr as *mut Server);
        let mut p = s.outputs;
        while !p.is_null() {
            let next = (*p).next;
            output::free(p);
            p = next;
        }
        release(s.logical_manager);
        for p in [
            s.arrow,
            s.shm,
            s.subcompositor,
            s.shape,
            s.keyboard,
            s.pointer,
            s.seat,
            s.shapes,
            s.fractional,
            s.viewporter,
            s.decoration,
            s.wm,
            s.compositor,
            s.registry,
        ] {
            if !p.is_null() {
                (wl().destroy)(p);
            }
        }
        let kb = Keyboard::load().unwrap();
        if !s.compose.is_null() {
            (kb.drop_compose)(s.compose);
        }
        if !s.keys.is_null() {
            (kb.drop_state)(s.keys);
        }
        if !s.keymap.is_null() {
            (kb.drop_keymap)(s.keymap);
        }
        if !s.context.is_null() {
            (kb.drop_context)(s.context);
        }
        (wl().disconnect)(s.d);
    }
}
unsafe extern "C" fn open() -> usize {
    unsafe {
        let (Some(api), Some(kb)) = (Wayland::load(), Keyboard::load()) else {
            return 0;
        };
        let d = (api.connect)(null());
        if d.is_null() {
            return 0;
        }
        let context = (kb.context)(0);
        if context.is_null() {
            (api.disconnect)(d);
            return 0;
        }
        let registry = (api.marshal)(d, 1, api.registry, 1, 0, null::<c_void>());
        let s = Box::into_raw(Box::new(Server {
            d,
            fd: (api.fd)(d),
            context,
            compose: kb.new_compose(context),
            registry,
            ..Server::default()
        }));
        if !listen(registry, &REGISTRY_EVENTS, s)
            || (api.roundtrip)(d) < 0
            || (*s).wm.is_null()
            || (*s).compositor.is_null()
            || (api.roundtrip)(d) < 0
        {
            close(s as usize);
            return 0;
        }
        s as usize
    }
}

fn opaque(w: &Window) {
    unsafe {
        let mut region = null_mut();
        if !w.transparent {
            region = new_proxy!((*w.server).compositor, 1, wl().region);
            if !region.is_null() {
                send!(region, 1, 0, 0, w.width, w.height);
            }
        }
        send!(w.surface, 4, region);
        release(region);
    }
}
fn resize(w: &mut Window, width: i32, height: i32) {
    w.width = width.max(1);
    w.height = height.max(1);
    if !w.constrained {
        w.normal = (w.width, w.height);
    }
    unsafe {
        if !w.view.is_null() {
            send!(w.view, 2, w.width, w.height);
        } else if (wl().version)(w.surface) >= 3 {
            send!(w.surface, 8, w.scale / 120);
        }
        let bar = frame::draw(w);
        let height = w.height.saturating_add(bar);
        send!(w.xdg, 3, 0, -bar, w.width, height);
        if w.fixed && !w.constrained {
            send!(w.top, 7, w.width, height);
            send!(w.top, 8, w.width, height);
        }
        opaque(w);
        let physical = |v: i32| (v as i64 * w.scale as i64 + 60) / 120;
        dw_event(w.rust, SIZE, physical(w.width), physical(w.height), null());
        dw_event(w.rust, REDRAW, 0, 0, null());
    }
}
unsafe extern "C" fn configure(w: *mut Window, surface: Ptr, serial: u32) {
    unsafe {
        send!(surface, 4, serial);
        let w = &mut *w;
        let (pw, ph) = std::mem::take(&mut w.pending);
        let (mut width, mut height) = if w.constrained {
            (w.width, w.height)
        } else {
            w.normal
        };
        let client = frame::enabled(w);
        if pw > 0 {
            width = pw;
        }
        if ph > 0 {
            height = if client {
                (ph - frame::HEADER).max(1)
            } else {
                ph
            };
        }
        if !w.configured
            || width != w.width
            || height != w.height
            || client == w.strips[0].is_null()
        {
            resize(w, width, height);
        }
        w.configured = true;
    }
}
#[repr(C)]
struct Array {
    size: usize,
    alloc: usize,
    data: *const u32,
}
unsafe extern "C" fn top_configure(
    w: *mut Window,
    _: Ptr,
    width: i32,
    height: i32,
    states: *const Array,
) {
    unsafe {
        let w = &mut *w;
        w.maximized = false;
        w.fullscreen = false;
        w.constrained = false;
        for i in 0..(*states).size / 4 {
            let state = *(*states).data.add(i);
            w.maximized |= state == 1;
            w.fullscreen |= state == 2;
            w.constrained |= matches!(state, 1 | 2 | 5..=8);
        }
        dw_event(w.rust, FULLSCREEN, w.fullscreen.into(), 0, null());
        w.pending = (width, height);
    }
}
unsafe extern "C" fn top_close(w: *mut Window, _: Ptr) {
    unsafe {
        dw_event((*w).rust, CLOSE, 0, 0, null());
    }
}
unsafe extern "C" fn bounds(_: Ptr, _: Ptr, _: i32, _: i32) {}
unsafe extern "C" fn caps(_: Ptr, _: Ptr, _: *const Array) {}
unsafe extern "C" fn decoration(w: *mut Window, _: Ptr, mode: u32) {
    unsafe {
        (*w).client = mode == 1;
    }
}
static TOP_EVENTS: Listener<4> =
    Listener([top_configure as _, top_close as _, bounds as _, caps as _]);
static XDG_EVENTS: Listener<1> = Listener([configure as _]);
static DECO_EVENTS: Listener<1> = Listener([decoration as _]);

unsafe extern "C" fn command(ptr: usize, cmd: i32, a: i64, b: i64, _: i64) -> bool {
    unsafe {
        let p = ptr as *mut Window;
        let w = &mut *p;
        let s = w.server;
        match cmd {
            RESIZE => {
                if !w.constrained {
                    let scale = w.scale as i64;
                    let logical = |n: i64| ((n * 120 + scale / 2) / scale) as i32;
                    resize(w, logical(a), logical(b));
                }
                return true;
            }
            MINIMIZE if a != 0 => send!(w.top, 13),
            MODE if a == 0 => send!(w.top, 12),
            MODE if a == 1 => {
                let mut o = (*s).outputs;
                while !o.is_null() && i64::from((*o).id) != b {
                    o = (*o).next;
                }
                // KWin keeps an already-fullscreen surface on its old output
                // unless we leave fullscreen before requesting the new one.
                if w.fullscreen && !o.is_null() && !w.entered.contains(&o) {
                    send!(w.top, 12);
                }
                let proxy = if o.is_null() { null_mut() } else { (*o).proxy };
                send!(w.top, 11, proxy);
            }
            TRANSPARENT => {
                w.transparent = a != 0;
                opaque(w);
            }
            CURSOR => {
                w.cursor = a != 0;
                if (*s).hover == p {
                    input::cursor(&mut *s);
                }
            }
            _ => {}
        }
        false
    }
}
unsafe extern "C" fn destroy(ptr: usize) {
    unsafe {
        let p = ptr as *mut Window;
        let mut w = Box::from_raw(p);
        let s = &mut *w.server;
        let mut link = &mut s.head;
        while *link != p {
            link = &mut (**link).next;
        }
        *link = w.next;
        if s.focus == p {
            s.focus = null_mut();
            s.repeat = 0;
        }
        if s.hover == p {
            s.hover = null_mut();
        }
        let display = s.d;
        frame::clear(&mut w);
        for proxy in [w.deco, w.fraction, w.view, w.top, w.xdg, w.surface] {
            release(proxy);
        }
        (wl().flush)(display);
    }
}
unsafe fn setup(p: *mut Window, o: &Options) -> bool {
    unsafe {
        let w = &mut *p;
        let s = &*w.server;
        w.surface = new_proxy!(s.compositor, 0, wl().surface);
        if !listen(w.surface, &output::SURFACE_EVENTS, p) {
            return false;
        }
        if !s.fractional.is_null() && !s.viewporter.is_null() {
            w.fraction = new_proxy!(s.fractional, 1, FRACTION.ptr(), w.surface);
            w.view = new_proxy!(s.viewporter, 1, VIEW.ptr(), w.surface);
            if w.view.is_null() || !listen(w.fraction, &output::FRACTION_EVENTS, p) {
                return false;
            }
        }
        w.xdg = new_proxy!(s.wm, 2, SURFACE.ptr(), w.surface);
        if !listen(w.xdg, &XDG_EVENTS, p) {
            return false;
        }
        w.top = new_proxy!(w.xdg, 1, TOP.ptr());
        if !listen(w.top, &TOP_EVENTS, p) {
            return false;
        }
        send!(w.top, 2, o.title);
        send!(w.top, 3, c"deadsync".as_ptr());
        if !s.decoration.is_null() {
            w.deco = new_proxy!(s.decoration, 1, DECORATION.ptr(), w.top);
            if listen(w.deco, &DECO_EVENTS, p) {
                send!(w.deco, 1, 2u32);
            }
        }
        true
    }
}
unsafe extern "C" fn create(
    ptr: usize,
    state: *const c_void,
    options: *const Options,
    out: *mut Handles,
) -> bool {
    unsafe {
        let s = ptr as *mut Server;
        let o = &*options;
        let d = (*s).d;
        let (width, height) = (o.width as i32, o.height as i32);
        let w = Box::into_raw(Box::new(Window {
            server: s,
            rust: state.cast(),
            next: (*s).head,
            fixed: !o.resizable,
            transparent: o.transparent,
            client: (*s).decoration.is_null(),
            game_title: CStr::from_ptr(o.title) == c"DeadSync",
            cursor: true,
            width,
            height,
            normal: (width, height),
            scale: 120,
            ..Window::default()
        }));
        (*s).head = w;
        if !setup(w, o) {
            destroy(w as usize);
            return false;
        }
        if o.fullscreen != 0 {
            command(
                w as usize,
                MODE,
                o.fullscreen.into(),
                o.monitor as i64,
                o.mode as i64,
            );
        }
        send!((*w).surface, 6);
        // The xdg_surface.configure listener runs inside roundtrip.
        loop {
            if (*w).configured {
                break;
            }
            if (wl().roundtrip)(d) < 0 {
                destroy(w as usize);
                return false;
            }
        }
        *out = Handles {
            owner: w as usize,
            display: d as usize,
            window: (*w).surface as usize,
            ..Handles::default()
        };
        true
    }
}

unsafe extern "C" fn pump(ptr: usize, wake: i32, mut ns: i64) -> i32 {
    unsafe {
        let s = ptr as *mut Server;
        let d = (*s).d;
        let api = wl();
        while (api.prepare)(d) != 0 {
            if (api.pending)(d) < 0 {
                return -1;
            }
            ns = 0;
        }
        // A successful prepare must be paired with exactly one read or cancel.
        let mut events = INPUT;
        if (api.flush)(d) < 0 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::WouldBlock {
                (api.cancel)(d);
                return -1;
            }
            events |= OUTPUT;
        }
        if (*s).repeat != 0 {
            let delay = (*s)
                .next
                .unwrap()
                .saturating_duration_since(Instant::now())
                .as_nanos() as i64;
            if ns < 0 || ns > delay {
                ns = delay;
            }
        }
        let (ready, woken) = match poll((*s).fd, wake, events, ns) {
            Ok(pair) => pair,
            Err(e) => {
                (api.cancel)(d);
                return if e.kind() == std::io::ErrorKind::Interrupted {
                    0
                } else {
                    -1
                };
            }
        };
        if ready & (INPUT | FAILURE) != 0 {
            if (api.read)(d) < 0 {
                return -1;
            }
        } else {
            (api.cancel)(d);
        }
        if (api.pending)(d) < 0 {
            return -1;
        }
        if (*s).repeat != 0 && Instant::now() >= (*s).next.unwrap() {
            input::emit(&*s, (*s).repeat, 3);
            (*s).next =
                Some(Instant::now() + Duration::from_nanos(1_000_000_000 / (*s).rate as u64));
        }
        woken
    }
}
