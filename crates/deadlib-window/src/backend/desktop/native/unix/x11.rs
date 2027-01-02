//! Owner-thread Xlib events and RandR mode switching. XCB live queries
//! can run on a renderer thread, so they only borrow the Query subobject.
use super::*;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
mod abi;
use abi::*;

pub(crate) static API: Api = Api {
    open,
    close,
    outputs,
    create,
    destroy,
    command,
    pump,
};

#[derive(Clone, Copy)]
enum Atom {
    Protocols,
    Delete,
    Ping,
    NetState,
    Full,
    Hidden,
    NetName,
    Utf8,
    Icon,
    Pid,
    Type,
    Normal,
    Frame,
    Bypass,
}
use Atom::*;
const NAMES: [&CStr; 14] = [
    c"WM_PROTOCOLS",
    c"WM_DELETE_WINDOW",
    c"_NET_WM_PING",
    c"_NET_WM_STATE",
    c"_NET_WM_STATE_FULLSCREEN",
    c"_NET_WM_STATE_HIDDEN",
    c"_NET_WM_NAME",
    c"UTF8_STRING",
    c"_NET_WM_ICON",
    c"_NET_WM_PID",
    c"_NET_WM_WINDOW_TYPE",
    c"_NET_WM_WINDOW_TYPE_NORMAL",
    c"_NET_FRAME_EXTENTS",
    c"_NET_WM_BYPASS_COMPOSITOR",
];
const ATOM: Id = 4;
const CARDINAL: Id = 6;
const REDIRECT: i64 = 1 << 20;
const ROOT_EVENTS: i64 = REDIRECT | (1 << 19);

struct Libraries {
    x: Xlib,
    cb: Xcb,
    randr: Option<Randr>,
    connect: unsafe extern "C" fn(Ptr) -> Ptr,
    kb: &'static Keyboard,
}
impl Libraries {
    fn load() -> Option<&'static Self> {
        static LIBS: OnceLock<Option<Libraries>> = OnceLock::new();
        LIBS.get_or_init(|| unsafe {
            let x = Xlib::load()?;
            let bridge = Library::open(c"libX11-xcb.so.1")?;
            (x.XInitThreads)();
            Some(Self {
                x,
                cb: Xcb::load()?,
                randr: Randr::load(),
                connect: bridge.get(c"XGetXCBConnection")?,
                kb: Keyboard::load()?,
            })
        })
        .as_ref()
    }
}

#[derive(Default, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
#[derive(Clone, Copy)]
struct Screen {
    id: Id,
    rect: Rect,
    scale: f64,
}
struct Server {
    x: &'static Xlib,
    cb: &'static Xcb,
    kb: &'static Keyboard,
    rr: Option<&'static Randr>,
    d: Ptr,
    connection: Ptr,
    fd: i32,
    root: Id,
    screen: i32,
    randr_event: i32,
    atoms: [Id; NAMES.len()],
    compose: Ptr,
    blank: Id,
    head: *mut Window,
    outputs: Vec<Screen>,
    detectable: bool,
}
struct Query {
    cb: &'static Xcb,
    connection: Ptr,
    id: u32,
    root: u32,
    state: u32,
    hidden: u32,
    left: AtomicI32,
    top: AtomicI32,
}
struct Window {
    query: Query,
    owner: Owner,
}
struct Owner {
    next: *mut Window,
    server: *mut Server,
    rust: *const State,
    id: Id,
    map: Id,
    rect: Rect,
    saved: Option<Rect>,
    resizable: bool,
    visible: bool,
    fullscreen: bool,
    focused: bool,
    down: [bool; 256],
    crtc: Id,
    restore: Option<(Id, Id)>,
}
impl Server {
    fn atom(&self, a: Atom) -> Id {
        self.atoms[a as usize]
    }
    fn scale(&self, w: i32, h: i32, mmw: Id, mmh: Id) -> f64 {
        unsafe {
            let env = getenv(c"WINIT_X11_SCALE_FACTOR".as_ptr());
            if !env.is_null() {
                let v = atof(env);
                if v > 0. && v.is_finite() {
                    return v;
                }
                if CStr::from_ptr(env)
                    .to_bytes()
                    .eq_ignore_ascii_case(b"randr")
                {
                    if mmw == 0 || mmh == 0 {
                        return 1.;
                    }
                    let diagonal = |a: f64, b: f64| a * a + b * b;
                    let dpi = (diagonal(w.into(), h.into()) / diagonal(mmw as f64, mmh as f64))
                        .sqrt()
                        * 25.4;
                    return (dpi / 96. * 12.).round().max(12.) / 12.;
                }
            }
            let db = (self.x.XResourceManagerString)(self.d);
            if !db.is_null() {
                let p = strstr(db, c"Xft.dpi:".as_ptr());
                if !p.is_null() {
                    let dpi = atof(p.add(8));
                    if dpi > 0. {
                        return dpi / 96.;
                    }
                }
            }
            1.
        }
    }
    fn bare(&self) -> bool {
        let mut attr = MaybeUninit::uninit();
        unsafe {
            (self.x.XGetWindowAttributes)(self.d, self.root, attr.as_mut_ptr()) != 0
                && (*attr.as_ptr()).masks & REDIRECT == 0
        }
    }
}
fn rate(m: &abi::Mode) -> u32 {
    const RR_INTERLACE: Id = 0x10;
    const RR_DOUBLE_SCAN: Id = 0x20;
    let mut vtotal = m.vtotal as u128;
    if m.flags & RR_DOUBLE_SCAN != 0 {
        vtotal *= 2;
    }
    let pixels = m.htotal as u128 * vtotal;
    if pixels == 0 {
        return 0;
    }
    let mut clock = m.clock as u128 * 1000;
    if m.flags & RR_INTERLACE != 0 {
        clock *= 2;
    }
    ((clock + pixels / 2) / pixels).min(u32::MAX as u128) as u32
}
fn locate(w: &mut Owner, s: &Server) {
    let mut best = -1;
    for o in &s.outputs {
        let a = w.rect;
        let b = o.rect;
        let overlap = |x: i32, w: i32, y: i32, h: i32| {
            ((x as i64 + w as i64).min(y as i64 + h as i64) - x.max(y) as i64).max(0)
        };
        let area = overlap(a.x, a.w, b.x, b.w) * overlap(a.y, a.h, b.y, b.h);
        if area > best {
            best = area;
            w.crtc = o.id;
        }
    }
    if let Some(o) = s.outputs.iter().find(|o| o.id == w.crtc) {
        unsafe {
            dw_event(w.rust, SCREEN, o.id as i64, 0, null());
            dw_event(w.rust, SCALE, (o.scale * 120.).round() as i64, 0, null());
        }
    }
}

unsafe fn enumerate(s: &mut Server, rr: &Randr, list: List) {
    unsafe {
        let d = s.d;
        let r = (rr.XRRGetScreenResourcesCurrent)(d, s.root);
        if r.is_null() {
            return;
        }
        let primary = (rr.XRRGetOutputPrimary)(d, s.root);
        let mode = |id| {
            (0..(*r).nmode)
                .map(|i| &*(*r).modes.add(i as usize))
                .find(|m| m.id == id)
        };
        s.outputs.reserve_exact((*r).ncrtc.max(1) as usize);
        for i in 0..(*r).ncrtc {
            let id = *(*r).crtcs.add(i as usize);
            let crtc = (rr.XRRGetCrtcInfo)(d, r, id);
            if crtc.is_null() {
                continue;
            }
            let c = &*crtc;
            if c.count > 0 && c.width != 0 && c.height != 0 {
                let output = *c.outputs;
                let info = (rr.XRRGetOutputInfo)(d, r, output);
                if let Some(o) = info.as_ref() {
                    let rect = Rect {
                        x: c.x,
                        y: c.y,
                        w: c.width as i32,
                        h: c.height as i32,
                    };
                    let scale = s.scale(rect.w, rect.h, o.mmw, o.mmh);
                    let first = s.outputs.is_empty();
                    s.outputs.push(Screen { id, rect, scale });
                    // XRR names carry a length. Supply a terminator to dw_output.
                    let n = o.len.max(0) as usize;
                    let mut short = [0; 128];
                    let mut long;
                    let name = if n < short.len() {
                        &mut short[..]
                    } else {
                        long = vec![0; n + 1];
                        &mut long[..]
                    };
                    if n != 0 {
                        std::ptr::copy_nonoverlapping(o.name, name.as_mut_ptr(), n);
                    }
                    dw_output(
                        list,
                        id,
                        name.as_ptr(),
                        null(),
                        c.x,
                        c.y,
                        rect.w,
                        rect.h,
                        mode(c.mode).map_or(0, rate),
                        scale,
                        if primary == 0 {
                            first
                        } else {
                            primary == output
                        },
                    );
                    for j in 0..o.nmode {
                        if let Some(m) = mode(*o.modes.add(j as usize)) {
                            dw_video(list, m.id, m.width, m.height, rate(m));
                        }
                    }
                    (rr.XRRFreeOutputInfo)(info);
                }
            }
            (rr.XRRFreeCrtcInfo)(crtc);
        }
        (rr.XRRFreeScreenResources)(r);
    }
}
unsafe extern "C" fn outputs(ptr: usize, list: Ptr) {
    unsafe {
        let s = &mut *(ptr as *mut Server);
        s.outputs.clear();
        if let Some(rr) = s.rr {
            enumerate(s, rr, list.cast());
        }
        if s.outputs.is_empty() {
            let w = (s.x.XDisplayWidth)(s.d, s.screen);
            let h = (s.x.XDisplayHeight)(s.d, s.screen);
            let scale = s.scale(w, h, 0, 0);
            s.outputs.reserve_exact(1);
            s.outputs.push(Screen {
                id: 0,
                rect: Rect { x: 0, y: 0, w, h },
                scale,
            });
            dw_output(
                list.cast(),
                0,
                c"screen".as_ptr(),
                null(),
                0,
                0,
                w,
                h,
                0,
                scale,
                true,
            );
            dw_video(list.cast(), 0, w as u32, h as u32, 0);
        }
        let mut p = s.head;
        while !p.is_null() {
            let w = &mut (*p).owner;
            locate(w, s);
            p = w.next;
        }
    }
}
unsafe extern "C" fn open() -> usize {
    unsafe {
        let Some(lib) = Libraries::load() else {
            return 0;
        };
        let x = &lib.x;
        let d = (x.XOpenDisplay)(null());
        if d.is_null() {
            return 0;
        }
        let connection = (lib.connect)(d);
        if connection.is_null() {
            (x.XCloseDisplay)(d);
            return 0;
        }
        let root = (x.XDefaultRootWindow)(d);
        let mut atoms = [0; NAMES.len()];
        let names = NAMES.map(CStr::as_ptr);
        (x.XInternAtoms)(d, names.as_ptr(), names.len() as i32, 0, atoms.as_mut_ptr());
        let mut randr_event = 0;
        let rr = lib
            .randr
            .as_ref()
            .filter(|rr| (rr.XRRQueryExtension)(d, &mut randr_event, &mut 0) != 0);
        if let Some(r) = rr {
            (r.XRRSelectInput)(d, root, 7);
        }
        let mut detectable = 0;
        (x.XkbSetDetectableAutoRepeat)(d, 1, &mut detectable);
        let kb = lib.kb;
        let ctx = (kb.context)(0);
        let mut compose = null_mut();
        if !ctx.is_null() {
            compose = kb.new_compose(ctx);
            (kb.drop_context)(ctx);
        }
        let mut black = [0u64; 2];
        let color = black.as_mut_ptr().cast();
        let mask = (x.XCreateBitmapFromData)(d, root, c"".as_ptr(), 1, 1);
        let blank = (x.XCreatePixmapCursor)(d, mask, mask, color, color, 0, 0);
        (x.XFreePixmap)(d, mask);
        Box::into_raw(Box::new(Server {
            x,
            cb: &lib.cb,
            kb,
            rr,
            d,
            connection,
            fd: (x.XConnectionNumber)(d),
            root,
            screen: (x.XDefaultScreen)(d),
            randr_event,
            atoms,
            compose,
            blank,
            head: null_mut(),
            outputs: Vec::new(),
            detectable: detectable != 0,
        })) as usize
    }
}
unsafe extern "C" fn close(ptr: usize) {
    unsafe {
        let s = Box::from_raw(ptr as *mut Server);
        if !s.compose.is_null() {
            (s.kb.drop_compose)(s.compose);
        }
        (s.x.XFreeCursor)(s.d, s.blank);
        (s.x.XCloseDisplay)(s.d);
    }
}

fn select_sync_output(mut names: Vec<String>, index: usize) -> Option<String> {
    if names.len() <= 1 {
        return None;
    }
    let clamped = index.min(names.len() - 1);
    let name = names.swap_remove(clamped);
    (!name.is_empty()).then_some(name)
}

/// Resolve the XRandR output name for `index` (matching `outputs()` order)
/// when running on a multi-monitor X11 session. Returns `None` on Wayland,
/// single-monitor setups, or when RandR is unavailable.
pub(crate) fn output_name_for_index(index: usize) -> Option<String> {
    let set = |key| std::env::var_os(key).is_some_and(|s| !s.is_empty());
    if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") || !set("DISPLAY") {
        return None;
    }
    let lib = Libraries::load()?;
    let rr = lib.randr.as_ref()?;
    unsafe {
        let d = (lib.x.XOpenDisplay)(null());
        if d.is_null() {
            return None;
        }
        let mut names = Vec::new();
        if (rr.XRRQueryExtension)(d, &mut 0, &mut 0) != 0 {
            let root = (lib.x.XDefaultRootWindow)(d);
            let r = (rr.XRRGetScreenResourcesCurrent)(d, root);
            if !r.is_null() {
                for i in 0..(*r).ncrtc {
                    let id = *(*r).crtcs.add(i as usize);
                    let crtc = (rr.XRRGetCrtcInfo)(d, r, id);
                    if crtc.is_null() {
                        continue;
                    }
                    let c = &*crtc;
                    if c.count > 0 && c.width != 0 && c.height != 0 {
                        let info = (rr.XRRGetOutputInfo)(d, r, *c.outputs);
                        if let Some(o) = info.as_ref() {
                            let n = o.len.max(0) as usize;
                            let bytes = if n != 0 && !o.name.is_null() {
                                std::slice::from_raw_parts(o.name.cast::<u8>(), n)
                            } else {
                                &[]
                            };
                            names.push(String::from_utf8_lossy(bytes).into_owned());
                            (rr.XRRFreeOutputInfo)(info);
                        }
                    }
                    (rr.XRRFreeCrtcInfo)(crtc);
                }
                (rr.XRRFreeScreenResources)(r);
            }
        }
        (lib.x.XCloseDisplay)(d);
        select_sync_output(names, index)
    }
}

fn change_mode(s: &Server, crtc: Id, mode: Id) -> Option<(Id, Id)> {
    let rr = s.rr?;
    if crtc == 0 || mode == 0 {
        return None;
    }
    unsafe {
        let r = (rr.XRRGetScreenResourcesCurrent)(s.d, s.root);
        if r.is_null() {
            return None;
        }
        let c = (rr.XRRGetCrtcInfo)(s.d, r, crtc);
        let mut old = None;
        if !c.is_null() {
            if (*c).mode != mode
                && (rr.XRRSetCrtcConfig)(
                    s.d,
                    r,
                    crtc,
                    0,
                    (*c).x,
                    (*c).y,
                    mode,
                    (*c).rotation,
                    (*c).outputs,
                    (*c).count,
                ) == 0
            {
                old = Some((crtc, (*c).mode));
            }
            (rr.XRRFreeCrtcInfo)(c);
        }
        (rr.XRRFreeScreenResources)(r);
        old
    }
}
fn restore(s: &Server, w: &mut Owner) {
    if let Some((id, mode)) = w.restore.take() {
        change_mode(s, id, mode);
    }
}
fn hints(s: &Server, w: &Owner, width: i32, height: i32, positioned: bool) {
    let mut h = Hints::default();
    if !w.resizable {
        h.flags = 16 | 32;
        h.min = [width, height];
        h.max = h.min;
    }
    if positioned {
        h.flags |= 4;
        h.x = w.rect.x;
        h.y = w.rect.y;
    }
    unsafe {
        (s.x.XSetWMNormalHints)(s.d, w.id, &mut h);
    }
}
fn property(s: &Server, id: Id, index: Atom, kind: Id, data: &[Id]) {
    unsafe {
        (s.x.XChangeProperty)(
            s.d,
            id,
            s.atom(index),
            kind,
            32,
            0,
            data.as_ptr().cast(),
            data.len() as i32,
        );
    }
}
fn target_screen_in(outputs: &[Screen], monitor: Id, fallback: Id) -> Option<Screen> {
    let id = if monitor == 0 { fallback } else { monitor };
    outputs
        .iter()
        .find(|o| o.id == id)
        .or_else(|| outputs.first())
        .copied()
}
fn target_screen(s: &Server, monitor: Id, fallback: Id) -> Option<Screen> {
    target_screen_in(&s.outputs, monitor, fallback)
}
fn send_net_state(s: &Server, id: Id, action: Id, atom: Id) {
    let mut event = Event { pad: [0; 24] };
    event.client = Client {
        header: Header {
            kind: 33,
            window: id,
            ..Header::default()
        },
        message: s.atom(NetState),
        format: 32,
        data: [action, atom, 0, 1, 0],
    };
    unsafe {
        (s.x.XSendEvent)(s.d, s.root, 0, ROOT_EVENTS, &mut event);
    }
}
fn fullscreen(s: &Server, w: &mut Owner, kind: i32, monitor: Id, mode: Id) {
    restore(s, w);
    let screen = target_screen(s, monitor, w.crtc);
    let enabled = kind != 0;
    let x = s.x;
    let full = s.atom(Full);
    unsafe {
        if enabled {
            w.saved.get_or_insert(w.rect);
            if let Some(o) = screen {
                if kind == 2 {
                    w.restore = change_mode(s, o.id, mode);
                }
                if !w.visible {
                    w.rect.x = o.rect.x;
                    w.rect.y = o.rect.y;
                    hints(s, w, w.rect.w, w.rect.h, true);
                    (x.XMoveWindow)(s.d, w.id, o.rect.x, o.rect.y);
                } else {
                    if w.fullscreen && o.id != w.crtc {
                        send_net_state(s, w.id, 0, full);
                    }
                    if !w.fullscreen || o.id != w.crtc {
                        (x.XMoveWindow)(s.d, w.id, o.rect.x, o.rect.y);
                    }
                }
            }
        }
        if !w.visible {
            property(
                s,
                w.id,
                NetState,
                ATOM,
                if enabled {
                    std::slice::from_ref(&full)
                } else {
                    &[]
                },
            );
        } else {
            send_net_state(s, w.id, enabled as Id, full);
        }
        w.fullscreen = enabled;
        let target = if !enabled {
            w.saved.take()
        } else if s.bare() {
            screen.map(|o| o.rect)
        } else {
            None
        };
        if let Some(r) = target {
            (x.XMoveResizeWindow)(s.d, w.id, r.x, r.y, r.w as u32, r.h as u32);
        }
    }
}

unsafe extern "C" fn create(
    ptr: usize,
    state: *const c_void,
    options: *const Options,
    out: *mut Handles,
) -> bool {
    unsafe {
        let server = ptr as *mut Server;
        let s = &mut *server;
        let o = &*options;
        let (x, d) = (s.x, s.d);
        let mut info = MaybeUninit::uninit();
        let (visual, depth) =
            if o.transparent && (x.XMatchVisualInfo)(d, s.screen, 32, 4, info.as_mut_ptr()) != 0 {
                let v = info.assume_init();
                (v.visual, v.depth)
            } else {
                (
                    (x.XDefaultVisual)(d, s.screen),
                    (x.XDefaultDepth)(d, s.screen),
                )
            };
        let target = (o.fullscreen != 0)
            .then(|| target_screen(s, o.monitor, 0))
            .flatten();
        let (x0, y0) = target.map_or((o.x, o.y), |m| (m.rect.x, m.rect.y));
        let map = (x.XCreateColormap)(d, s.root, visual, 0);
        let mut attrs = SetAttributes::default();
        attrs.colormap = map;
        // Key edges, exposure, visibility, structure, focus and properties.
        attrs.event_mask = 3 | (1 << 15) | (1 << 16) | (1 << 17) | (1 << 21) | (1 << 22);
        let mask = (1 << 13) | (1 << 3) | (1 << 1) | (1 << 11);
        let id = (x.XCreateWindow)(
            d, s.root, x0, y0, o.width, o.height, 0, depth, 1, visual, mask, &mut attrs,
        );
        if id == 0 {
            (x.XFreeColormap)(d, map);
            return false;
        }
        let rect = Rect {
            x: x0,
            y: y0,
            w: o.width as i32,
            h: o.height as i32,
        };
        let mut w = Owner {
            next: s.head,
            server,
            rust: state.cast(),
            id,
            map,
            rect,
            saved: None,
            resizable: o.resizable,
            visible: false,
            fullscreen: false,
            focused: false,
            down: [false; 256],
            crtc: 0,
            restore: None,
        };
        (x.XStoreName)(d, id, o.title);
        (x.XChangeProperty)(
            d,
            id,
            s.atom(NetName),
            s.atom(Utf8),
            8,
            0,
            o.title.cast(),
            CStr::from_ptr(o.title).count_bytes() as i32,
        );
        let class = c"deadsync".as_ptr();
        let name = getenv(c"RESOURCE_NAME".as_ptr());
        (x.XSetClassHint)(
            d,
            id,
            [if name.is_null() { class } else { name }, class].as_ptr(),
        );
        property(s, id, Pid, CARDINAL, &[std::process::id().into()]);
        property(s, id, Type, ATOM, &[s.atom(Normal)]);
        property(s, id, Bypass, CARDINAL, &[1]);
        (x.XSetWMProtocols)(d, id, [s.atom(Delete), s.atom(Ping)].as_ptr(), 2);
        hints(s, &w, rect.w, rect.h, o.positioned || target.is_some());
        let n = o.icon_width as usize * o.icon_height as usize;
        if !o.icon.is_null() && n != 0 {
            let mut image = Vec::new();
            if image.try_reserve_exact(n + 2).is_ok() {
                image.extend([o.icon_width as Id, o.icon_height as Id]);
                let pixels = std::slice::from_raw_parts(o.icon.cast::<[u8; 4]>(), n);
                image.extend(
                    pixels
                        .iter()
                        .map(|&[r, g, b, a]| u32::from_be_bytes([a, r, g, b]) as Id),
                );
                property(s, id, Icon, CARDINAL, &image);
            }
        }
        locate(&mut w, s);
        if o.fullscreen != 0 {
            fullscreen(s, &mut w, o.fullscreen, o.monitor, o.mode);
        }
        if o.visible {
            w.visible = true;
            (x.XMapWindow)(d, id);
        }
        (x.XSync)(d, 0);
        let query = Query {
            cb: s.cb,
            connection: s.connection,
            id: id as u32,
            root: s.root as u32,
            state: s.atom(NetState) as u32,
            hidden: s.atom(Hidden) as u32,
            left: AtomicI32::new(0),
            top: AtomicI32::new(0),
        };
        s.head = Box::into_raw(Box::new(Window { query, owner: w }));
        *out = Handles {
            owner: s.head as usize,
            display: d as usize,
            window: id as usize,
            visual: (x.XVisualIDFromVisual)(visual) as usize,
            screen: s.screen,
        };
        true
    }
}
unsafe extern "C" fn destroy(ptr: usize) {
    unsafe {
        let p = ptr as *mut Window;
        let mut window = Box::from_raw(p);
        let w = &mut window.owner;
        let s = &mut *w.server;
        let mut link = &mut s.head;
        while !link.is_null() && *link != p {
            link = &mut (**link).owner.next;
        }
        if *link == p {
            *link = w.next;
        }
        restore(s, w);
        (s.x.XDestroyWindow)(s.d, w.id);
        (s.x.XFreeColormap)(s.d, w.map);
        (s.x.XFlush)(s.d);
    }
}

unsafe extern "C" fn command(ptr: usize, cmd: i32, a: i64, b: i64, c: i64) -> bool {
    unsafe {
        let w = &mut (*(ptr as *mut Window)).owner;
        let s = &*w.server;
        let (x, d, id) = (s.x, s.d, w.id);
        match cmd {
            RESIZE => {
                if !w.resizable {
                    hints(s, w, a as i32, b as i32, false);
                }
                (x.XResizeWindow)(d, id, a as u32, b as u32);
            }
            MOVE => {
                (x.XMoveWindow)(d, id, a as i32, b as i32);
            }
            MINIMIZE => {
                if a != 0 {
                    (x.XIconifyWindow)(d, id, s.screen);
                } else {
                    (x.XMapRaised)(d, id);
                }
            }
            VISIBLE => {
                w.visible = a != 0;
                if w.visible {
                    (x.XMapRaised)(d, id);
                } else {
                    (x.XUnmapWindow)(d, id);
                }
            }
            CURSOR => {
                if a != 0 {
                    (x.XUndefineCursor)(d, id);
                } else {
                    (x.XDefineCursor)(d, id, s.blank);
                }
            }
            MODE => fullscreen(s, w, a as i32, b as Id, c as Id),
            FOCUS_BARE => {
                if !w.visible || !s.bare() {
                    return false;
                }
                (x.XSetInputFocus)(d, id, 1, 0);
                (x.XSync)(d, 0);
                return true;
            }
            _ => {}
        }
        (x.XFlush)(d);
        false
    }
}
unsafe fn key(s: &Server, w: &mut Owner, e: &Key, pressed: bool) {
    unsafe {
        let k = e.code;
        if !(8..256).contains(&k) {
            return;
        }
        if !pressed && !s.detectable && (s.x.XPending)(s.d) != 0 {
            let mut next = Event { pad: [0; 24] };
            (s.x.XPeekEvent)(s.d, &mut next);
            if next.header.kind == 2 && next.key.code == k && next.key.time == e.time {
                return;
            }
        }
        let down = &mut w.down[k as usize];
        let flags = if !pressed {
            0
        } else if *down {
            3
        } else {
            1
        };
        *down = pressed;
        let mut sym = 0;
        (s.x.XkbLookupKeySym)(s.d, k as u8, e.state, &mut 0, &mut sym);
        s.kb.emit(w.rust, s.compose, sym as u32, k - 8, flags);
    }
}
fn position(w: &Owner, q: &Query) {
    let x = w.rect.x.wrapping_sub(q.left.load(Relaxed));
    let y = w.rect.y.wrapping_sub(q.top.load(Relaxed));
    unsafe {
        dw_event(w.rust, POSITION, x.into(), y.into(), null());
    }
}
unsafe fn frame_extents(s: &Server, w: &Owner, q: &Query) {
    unsafe {
        let mut buf = null_mut();
        let mut n = 0;
        let mut format = 0;
        let ok = (s.x.XGetWindowProperty)(
            s.d,
            w.id,
            s.atom(Frame),
            0,
            4,
            0,
            CARDINAL,
            &mut 0,
            &mut format,
            &mut n,
            &mut 0,
            &mut buf,
        ) == 0;
        let (left, top) = if ok && format == 32 && n == 4 && !buf.is_null() {
            let items = buf.cast::<Id>();
            (*items as i32, *items.add(2) as i32)
        } else {
            (0, 0)
        };
        q.left.store(left, Relaxed);
        q.top.store(top, Relaxed);
        if !buf.is_null() {
            (s.x.XFree)(buf.cast());
        }
        position(w, q);
    }
}
unsafe fn sync_position(s: &Server, w: &mut Owner, q: &Query) {
    unsafe {
        let (mut px, mut py) = (w.rect.x, w.rect.y);
        if (s.x.XTranslateCoordinates)(s.d, w.id, s.root, 0, 0, &mut px, &mut py, &mut 0) != 0 {
            w.rect.x = px;
            w.rect.y = py;
            position(w, q);
            locate(w, s);
        }
    }
}
unsafe fn net_wm_state(s: &Server, w: &mut Owner) {
    unsafe {
        let mut buf = null_mut();
        let mut n = 0;
        let mut format = 0;
        let ok = (s.x.XGetWindowProperty)(
            s.d,
            w.id,
            s.atom(NetState),
            0,
            32,
            0,
            ATOM,
            &mut 0,
            &mut format,
            &mut n,
            &mut 0,
            &mut buf,
        ) == 0;
        if ok {
            let atoms = if format == 32 && n > 0 && !buf.is_null() {
                std::slice::from_raw_parts(buf.cast::<Id>(), n as usize)
            } else {
                &[]
            };
            let full = atoms.contains(&s.atom(Full));
            let hidden = atoms.contains(&s.atom(Hidden));
            w.fullscreen = full;
            dw_event(w.rust, FULLSCREEN, full.into(), 0, null());
            dw_event(w.rust, MINIMIZED, hidden.into(), 0, null());
        }
        if !buf.is_null() {
            (s.x.XFree)(buf.cast());
        }
    }
}
// SAFETY: XNextEvent fills the union variant selected by its type tag.
// Window nodes remain linked for the duration of dispatch.
unsafe fn process(s: &Server, e: &mut Event) {
    unsafe {
        let (x, d) = (s.x, s.d);
        let kind = e.header.kind;
        if kind == 34 {
            (x.XRefreshKeyboardMapping)(e);
            return;
        }
        let mut p = s.head;
        if s.randr_event != 0 && (kind == s.randr_event || kind == s.randr_event + 1) {
            if !p.is_null() {
                dw_event((*p).owner.rust, OUTPUTS, 0, 0, null());
            }
            return;
        }
        while !p.is_null() && (*p).owner.id != e.header.window {
            p = (*p).owner.next;
        }
        if p.is_null() {
            return;
        }
        let w = &mut (*p).owner;
        let q = &(*p).query;
        let state = w.rust;
        match kind {
            33 if e.client.message == s.atom(Protocols) => {
                let item = e.client.data[0];
                if item == s.atom(Delete) {
                    dw_event(state, CLOSE, 0, 0, null());
                }
                if item == s.atom(Ping) {
                    e.client.header.window = s.root;
                    (x.XSendEvent)(d, s.root, 0, ROOT_EVENTS, e);
                    (x.XFlush)(d);
                }
            }
            12 if e.details.values[4] == 0 => dw_event(state, REDRAW, 0, 0, null()),
            19 | 21 => sync_position(s, w, q),
            22 => {
                let c = &e.configure;
                let (mut px, mut py) = (c.x, c.y);
                if e.header.sent == 0 {
                    (x.XTranslateCoordinates)(d, w.id, s.root, 0, 0, &mut px, &mut py, &mut 0);
                }
                let changed = w.rect.w != c.width || w.rect.h != c.height;
                w.rect = Rect {
                    x: px,
                    y: py,
                    w: c.width,
                    h: c.height,
                };
                position(w, q);
                locate(w, s);
                if changed {
                    dw_event(state, SIZE, c.width.into(), c.height.into(), null());
                }
            }
            9 | 10 if e.details.values[1] != 2 && w.focused != (kind == 9) => {
                w.focused = kind == 9;
                if !w.focused {
                    w.down.fill(false);
                    if !s.compose.is_null() {
                        (s.kb.reset)(s.compose);
                    }
                }
                dw_event(state, FOCUS, w.focused.into(), 0, null());
            }
            2 | 3 => key(s, w, &e.key, kind == 2),
            15 => dw_event(
                state,
                OCCLUDED,
                (e.details.values[0] == 2).into(),
                0,
                null(),
            ),
            28 if e.property.atom == s.atom(Frame) => frame_extents(s, w, q),
            28 if e.property.atom == s.atom(NetState) && w.visible => net_wm_state(s, w),
            _ => {}
        }
    }
}

// The Arc holding the native handle keeps both the node and XCB connection
// alive. The pump changes only the two atomic offsets in this subobject.
pub(crate) unsafe fn query(ptr: usize, field: i32) -> u64 {
    unsafe {
        let q = &(*(ptr as *const Window)).query;
        let (x, c, id) = (q.cb, q.connection, q.id);
        let mut result = 0;
        match field {
            SIZE => {
                let p = (x.xcb_get_geometry_reply)(c, (x.xcb_get_geometry)(c, id), null_mut());
                if !p.is_null() {
                    result = (((*p).w as u64) << 32) | (*p).h as u64;
                    free(p.cast());
                }
            }
            POSITION => {
                let p = (x.xcb_translate_coordinates_reply)(
                    c,
                    (x.xcb_translate_coordinates)(c, id, q.root, 0, 0),
                    null_mut(),
                );
                if !p.is_null() {
                    let a = i32::from((*p).x).wrapping_sub(q.left.load(Relaxed));
                    let b = i32::from((*p).y).wrapping_sub(q.top.load(Relaxed));
                    result = ((a as u64) << 32) | b as u32 as u64;
                    free(p.cast());
                }
            }
            MINIMIZED => {
                let cookie = (x.xcb_get_property)(c, 0, id, q.state, ATOM as u32, 0, u32::MAX);
                let p = (x.xcb_get_property_reply)(c, cookie, null_mut());
                if !p.is_null() {
                    if (*p).format == 32 && (*p).count > 0 {
                        let items = std::slice::from_raw_parts(
                            (x.xcb_get_property_value)(p),
                            (*p).count as usize,
                        );
                        result = items.contains(&q.hidden) as u64;
                    }
                    free(p.cast());
                }
            }
            _ => {}
        }
        result
    }
}

unsafe extern "C" fn pump(ptr: usize, wake: i32, ns: i64) -> i32 {
    unsafe {
        let s = &*(ptr as *const Server);
        let mut pending = (s.x.XPending)(s.d);
        let mut ready = 0;
        if pending == 0 && ns != 0 {
            match poll(s.fd, wake, INPUT, ns) {
                Ok((events, r)) if events & FAILURE == 0 => ready = r,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => return -1,
            }
            pending = (s.x.XPending)(s.d);
        }
        let mut e = Event { pad: [0; 24] };
        // Drain one snapshot. Continuous motion must not keep refilling the
        // batch ahead of redraws. The next pump checks XPending before sleep.
        for _ in 0..pending {
            (s.x.XNextEvent)(s.d, &mut e);
            process(s, &mut e);
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_output_requires_multi_monitor_and_clamps_index() {
        assert_eq!(select_sync_output(vec![], 0), None);
        assert_eq!(select_sync_output(vec!["DP-0".into()], 0), None);
        let list = || vec!["DVI-D-0".into(), "DP-0".into(), "HDMI-0".into()];
        assert_eq!(select_sync_output(list(), 0).as_deref(), Some("DVI-D-0"));
        assert_eq!(select_sync_output(list(), 1).as_deref(), Some("DP-0"));
        assert_eq!(select_sync_output(list(), 2).as_deref(), Some("HDMI-0"));
        assert_eq!(select_sync_output(list(), 9).as_deref(), Some("HDMI-0"));
        assert_eq!(select_sync_output(vec!["DVI-D-0".into(), String::new()], 1), None);
    }

    #[test]
    fn target_screen_resolves_explicit_fallback_and_first() {
        let outputs = [
            Screen {
                id: 10,
                rect: Rect {
                    x: 1920,
                    y: 0,
                    w: 1920,
                    h: 1080,
                },
                scale: 1.0,
            },
            Screen {
                id: 20,
                rect: Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                },
                scale: 1.0,
            },
        ];
        assert_eq!(target_screen_in(&outputs, 20, 10).map(|s| s.id), Some(20));
        assert_eq!(target_screen_in(&outputs, 0, 20).map(|s| s.id), Some(20));
        assert_eq!(target_screen_in(&outputs, 99, 0).map(|s| s.id), Some(10));
        assert_eq!(target_screen_in(&[], 20, 10).map(|s| s.id), None);
    }
}
