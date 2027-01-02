//! LP64 Xlib and RandR records, and the reply prefixes read from XCB.
//! Xlib XIDs are unsigned long, while XCB uses 32-bit wire IDs.
use super::{CStr, Library, Name, Ptr};
use std::ffi::{c_char, c_long, c_ulong};
pub(super) type Id = c_ulong;
#[derive(Default)]
#[repr(C)]
pub(super) struct SetAttributes {
    pixmaps: [Id; 4],
    gravity_store: [i32; 3],
    backing: [Id; 2],
    save: i32,
    pub event_mask: c_long,
    propagate: c_long,
    redirect: i32,
    pub colormap: Id,
    cursor: Id,
}
#[repr(C)]
pub(super) struct Attributes {
    rect: [i32; 6],
    visual: Ptr,
    root: Id,
    class_gravity_store: [i32; 4],
    backing: [Id; 2],
    save: i32,
    map: Id,
    installed: i32,
    state: i32,
    pub masks: c_long,
    other_masks: [c_long; 2],
    redirect: i32,
    screen: Ptr,
}
#[derive(Default)]
#[repr(C)]
pub(super) struct Hints {
    pub flags: c_long,
    pub x: i32,
    pub y: i32,
    size: [i32; 2],
    pub min: [i32; 2],
    pub max: [i32; 2],
    other: [i32; 9],
}
#[repr(C)]
pub(super) struct VisualInfo {
    pub visual: Ptr,
    id: Id,
    screen: i32,
    pub depth: i32,
    class: i32,
    masks: [Id; 3],
    size: i32,
    bits: i32,
}
#[repr(C)]
pub(super) struct Mode {
    pub id: Id,
    pub width: u32,
    pub height: u32,
    pub clock: Id,
    hsync: [u32; 2],
    pub htotal: u32,
    skew: u32,
    vsync: [u32; 2],
    pub vtotal: u32,
    name: Name,
    len: u32,
    pub flags: Id,
}
#[repr(C)]
pub(super) struct Resources {
    times: [Id; 2],
    pub ncrtc: i32,
    pub crtcs: *const Id,
    noutput: i32,
    outputs: *const Id,
    pub nmode: i32,
    pub modes: *const Mode,
}
#[repr(C)]
pub(super) struct Crtc {
    timestamp: Id,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub mode: Id,
    pub rotation: u16,
    pub count: i32,
    pub outputs: *mut Id,
}
#[repr(C)]
pub(super) struct Output {
    timestamp: Id,
    crtc: Id,
    pub name: Name,
    pub len: i32,
    pub mmw: Id,
    pub mmh: Id,
    connection: u16,
    subpixel: u16,
    ncrtc: i32,
    crtcs: *const Id,
    nclone: i32,
    clones: *const Id,
    pub nmode: i32,
    preferred: i32,
    pub modes: *const Id,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct Header {
    pub kind: i32,
    pub serial: Id,
    pub sent: i32,
    pub display: Ptr,
    pub window: Id,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct Client {
    pub header: Header,
    pub message: Id,
    pub format: i32,
    pub data: [Id; 5],
}
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Key {
    header: Header,
    root: Id,
    subwindow: Id,
    pub time: Id,
    coords: [i32; 4],
    pub state: u32,
    pub code: u32,
}
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Configure {
    header: Header,
    window: Id,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Details {
    header: Header,
    pub values: [i32; 5],
}
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Property {
    header: Header,
    pub atom: Id,
}
#[repr(C)]
pub(super) union Event {
    pub header: Header,
    pub client: Client,
    pub key: Key,
    pub configure: Configure,
    pub details: Details,
    pub property: Property,
    pub pad: [c_long; 24],
}
#[repr(C)]
pub(super) struct Cookie {
    seq: u32,
}
#[repr(C)]
pub(super) struct Geometry {
    head: [u8; 16],
    pub w: u16,
    pub h: u16,
}
#[repr(C)]
pub(super) struct Translation {
    head: [u8; 12],
    pub x: i16,
    pub y: i16,
}
#[repr(C)]
pub(super) struct Reply {
    kind: u8,
    pub format: u8,
    rest: [u8; 14],
    pub count: u32,
}

macro_rules! library {
    ($table:ident,$lib:expr,{$($symbol:ident:fn($($arg:ty),*) $(->$ret:ty)?),* $(,)?})=>{
        #[allow(non_snake_case)]
        pub(super) struct $table{$(pub $symbol:unsafe extern "C" fn($($arg),*) $(->$ret)?,)*}
        impl $table{
            pub fn load()->Option<Self>{
                // SAFETY: signatures below follow the named library ABI. All
                // addresses stay valid through process termination.
                unsafe{
                    let lib=Library::open($lib)?;
                    Some(Self{$($symbol:lib.get(CStr::from_bytes_with_nul(concat!(stringify!($symbol),"\0").as_bytes()).unwrap())?,)*})
                }
            }
        }
    }
}
library!(Xlib,c"libX11.so.6",{
    XInitThreads:fn()->i32,
    XOpenDisplay:fn(Name)->Ptr,
    XCloseDisplay:fn(Ptr)->i32,
    XConnectionNumber:fn(Ptr)->i32,
    XDefaultScreen:fn(Ptr)->i32,
    XDefaultRootWindow:fn(Ptr)->Id,
    XDefaultVisual:fn(Ptr,i32)->Ptr,
    XDefaultDepth:fn(Ptr,i32)->i32,
    XDisplayWidth:fn(Ptr,i32)->i32,
    XDisplayHeight:fn(Ptr,i32)->i32,
    XResourceManagerString:fn(Ptr)->Name,
    XInternAtoms:fn(Ptr,*const Name,i32,i32,*mut Id)->i32,
    XkbSetDetectableAutoRepeat:fn(Ptr,i32,*mut i32)->i32,
    XkbLookupKeySym:fn(Ptr,u8,u32,*mut u32,*mut Id)->i32,
    XCreateBitmapFromData:fn(Ptr,Id,Name,u32,u32)->Id,
    XCreatePixmapCursor:fn(Ptr,Id,Id,Ptr,Ptr,u32,u32)->Id,
    XFreePixmap:fn(Ptr,Id)->i32,
    XFreeCursor:fn(Ptr,Id)->i32,
    XFreeColormap:fn(Ptr,Id)->i32,
    XCreateColormap:fn(Ptr,Id,Ptr,i32)->Id,
    XCreateWindow:fn(Ptr,Id,i32,i32,u32,u32,u32,i32,u32,Ptr,Id,*mut SetAttributes)->Id,
    XDestroyWindow:fn(Ptr,Id)->i32,
    XMatchVisualInfo:fn(Ptr,i32,i32,i32,*mut VisualInfo)->i32,
    XVisualIDFromVisual:fn(Ptr)->Id,
    XSetWMNormalHints:fn(Ptr,Id,*mut Hints),
    XSetWMProtocols:fn(Ptr,Id,*const Id,i32)->i32,
    XSetClassHint:fn(Ptr,Id,*const Name)->i32,
    XStoreName:fn(Ptr,Id,Name)->i32,
    XChangeProperty:fn(Ptr,Id,Id,Id,i32,i32,*const u8,i32)->i32,
    XGetWindowAttributes:fn(Ptr,Id,*mut Attributes)->i32,
    XGetWindowProperty:fn(Ptr,Id,Id,c_long,c_long,i32,Id,*mut Id,*mut i32,*mut Id,*mut Id,*mut *mut u8)->i32,
    XFree:fn(Ptr)->i32,
    XSendEvent:fn(Ptr,Id,i32,c_long,*mut Event)->i32,
    XFlush:fn(Ptr)->i32,
    XSync:fn(Ptr,i32)->i32,
    XMapWindow:fn(Ptr,Id)->i32,
    XMapRaised:fn(Ptr,Id)->i32,
    XUnmapWindow:fn(Ptr,Id)->i32,
    XIconifyWindow:fn(Ptr,Id,i32)->i32,
    XSetInputFocus:fn(Ptr,Id,i32,Id)->i32,
    XDefineCursor:fn(Ptr,Id,Id)->i32,
    XUndefineCursor:fn(Ptr,Id)->i32,
    XMoveWindow:fn(Ptr,Id,i32,i32)->i32,
    XResizeWindow:fn(Ptr,Id,u32,u32)->i32,
    XMoveResizeWindow:fn(Ptr,Id,i32,i32,u32,u32)->i32,
    XNextEvent:fn(Ptr,*mut Event)->i32,
    XPeekEvent:fn(Ptr,*mut Event)->i32,
    XPending:fn(Ptr)->i32,
    XRefreshKeyboardMapping:fn(*mut Event)->i32,
    XTranslateCoordinates:fn(Ptr,Id,Id,i32,i32,*mut i32,*mut i32,*mut Id)->i32,
});
library!(Randr,c"libXrandr.so.2",{
    XRRQueryExtension:fn(Ptr,*mut i32,*mut i32)->i32,
    XRRSelectInput:fn(Ptr,Id,i32),
    XRRGetScreenResourcesCurrent:fn(Ptr,Id)->*mut Resources,
    XRRFreeScreenResources:fn(*mut Resources),
    XRRGetOutputPrimary:fn(Ptr,Id)->Id,
    XRRGetCrtcInfo:fn(Ptr,*mut Resources,Id)->*mut Crtc,
    XRRFreeCrtcInfo:fn(*mut Crtc),
    XRRGetOutputInfo:fn(Ptr,*mut Resources,Id)->*mut Output,
    XRRFreeOutputInfo:fn(*mut Output),
    XRRSetCrtcConfig:fn(Ptr,*mut Resources,Id,Id,i32,i32,Id,u16,*mut Id,i32)->i32,
});
library!(Xcb,c"libxcb.so.1",{
    xcb_get_geometry:fn(Ptr,u32)->Cookie,
    xcb_get_geometry_reply:fn(Ptr,Cookie,*mut Ptr)->*mut Geometry,
    xcb_translate_coordinates:fn(Ptr,u32,u32,i16,i16)->Cookie,
    xcb_translate_coordinates_reply:fn(Ptr,Cookie,*mut Ptr)->*mut Translation,
    xcb_get_property:fn(Ptr,u8,u32,u32,u32,u32,u32)->Cookie,
    xcb_get_property_reply:fn(Ptr,Cookie,*mut Ptr)->*mut Reply,
    xcb_get_property_value:fn(*const Reply)->*const u32,
});
unsafe extern "C" {
    pub fn free(p: Ptr);
    pub fn atof(p: *const c_char) -> f64;
    pub fn strstr(s: Name, needle: Name) -> Name;
}

// Guard the records passed by address and the fields read from event and
// reply prefixes against layout drift. Offsets from the LP64 X11 headers.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<SetAttributes>() == 112);
    assert!(offset_of!(SetAttributes, event_mask) == 72);
    assert!(offset_of!(SetAttributes, colormap) == 96);
    assert!(size_of::<Attributes>() == 136);
    assert!(offset_of!(Attributes, masks) == 96);
    assert!(size_of::<Hints>() == 80 && offset_of!(Hints, min) == 24);
    assert!(size_of::<VisualInfo>() == 64 && offset_of!(VisualInfo, depth) == 20);
    assert!(size_of::<Mode>() == 80 && offset_of!(Mode, vtotal) == 48);
    assert!(offset_of!(Resources, modes) == 56);
    assert!(offset_of!(Crtc, outputs) == 40);
    assert!(offset_of!(Output, modes) == 88);
    assert!(size_of::<Event>() == 192);
    assert!(offset_of!(Client, data) == 56);
    assert!(offset_of!(Key, code) == 84);
    assert!(offset_of!(Configure, x) == 48);
    assert!(offset_of!(Details, values) == 40);
    assert!(offset_of!(Property, atom) == 40);
    assert!(offset_of!(Geometry, w) == 16);
    assert!(offset_of!(Translation, x) == 12);
    assert!(offset_of!(Reply, count) == 16);
};
