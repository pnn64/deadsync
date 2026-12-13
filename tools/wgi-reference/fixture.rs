//! COM-shaped fixtures. Each object lives until both probes have dropped.
use std::{
    cell::{Cell, UnsafeCell},
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicU32, Ordering},
};

pub type Ptr = *mut c_void;
#[repr(C)]
#[derive(Default, Copy, Clone)]
pub struct Reading {
    pub timestamp: u64,
    pub buttons: u32,
    pub axes: [f64; 6],
}
#[derive(Default, Copy, Clone)]
pub struct Frame {
    pub pad: Reading,
    pub buttons: [bool; 32],
    pub switches: [i32; 2],
    pub axes: [f64; 8],
    pub failed: bool,
}
impl Frame {
    pub fn from_seed(mut n: u64) -> Self {
        let mut next = || {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1);
            (n >> 32) as u32
        };
        let mut f = Self::default();
        f.pad.timestamp = next().into();
        f.pad.buttons = next();
        f.buttons = std::array::from_fn(|_| next() & 1 != 0);
        f.switches = std::array::from_fn(|_| (next() % 12) as i32);
        f.axes = std::array::from_fn(|_| match next() % 32 {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => -0.0,
            3 => f64::NEG_INFINITY,
            4 => 16000.0 / 32767.0,
            5 => -16000.0 / 32767.0,
            _ => f64::from(next() as i32) / 1_700_000_000.0,
        });
        f.pad.axes.copy_from_slice(&f.axes[..6]);
        f
    }
}
#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn WindowsCreateString(data: *const u16, n: u32, out: *mut Ptr) -> i32;
    fn WindowsDuplicateString(s: Ptr, out: *mut Ptr) -> i32;
    fn WindowsDeleteString(s: Ptr) -> i32;
}

#[repr(C)]
struct Info {
    table: *const usize,
    refs: AtomicU32,
    text: Ptr,
    _slots: Box<[usize; 9]>,
}
#[repr(C)]
struct Prefix {
    table: *const usize,
    refs: AtomicU32,
}
unsafe extern "system" fn unused() {
    std::process::abort()
}

#[repr(C)]
pub struct Device {
    table: *const usize,
    refs: AtomicU32,
    frames: UnsafeCell<[Frame; 2]>,
    pub at: Cell<usize>,
    info: Info,
    // Keep storage stable even if the fixture moves.
    _slots: Box<[usize; 15]>,
}

impl Device {
    pub fn new(mapped: bool, text: &[u16]) -> Self {
        let mut t = Box::new([unused as *const () as usize; 15]);
        t[0] = query as *const () as usize;
        t[1] = retain as *const () as usize;
        t[2] = release as *const () as usize;
        if mapped {
            t[8] = pad as *const () as usize;
        } else {
            t[6] = axes as *const () as usize;
            t[7] = buttons as *const () as usize;
            t[9] = product as *const () as usize;
            t[10] = vendor as *const () as usize;
            t[11] = switches as *const () as usize;
            t[13] = raw as *const () as usize;
        }
        let mut s = ptr::null_mut();
        assert_eq!(
            unsafe { WindowsCreateString(text.as_ptr(), text.len() as u32, &mut s) },
            0
        );
        let mut v2 = Box::new([unused as *const () as usize; 9]);
        v2[..3].copy_from_slice(&t[..3]);
        v2[7] = get_string as *const () as usize;
        v2[8] = get_string as *const () as usize;
        let info = Info {
            table: v2.as_ptr(),
            refs: AtomicU32::new(1),
            text: s,
            _slots: v2,
        };
        Self {
            table: t.as_ptr(),
            refs: AtomicU32::new(1),
            frames: UnsafeCell::new([Frame::default(), Frame::from_seed(23)]),
            at: Cell::new(0),
            info,
            _slots: t,
        }
    }
    pub fn borrowed(&self) -> Ptr {
        ptr::from_ref(self).cast_mut().cast()
    }
    pub fn owned(&self) -> Ptr {
        let p = self.borrowed();
        unsafe { retain(p) };
        p
    }
    // Single-threaded driver. Writes occur only between ABI calls.
    pub fn set(&self, f: Frame) {
        unsafe {
            (*self.frames.get())[0] = f;
        }
    }
    fn current(&self) -> &Frame {
        unsafe { &(*self.frames.get())[self.at.get()] }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        assert_eq!(*self.refs.get_mut(), 1);
        assert_eq!(*self.info.refs.get_mut(), 1);
        unsafe {
            WindowsDeleteString(self.info.text);
        }
    }
}

unsafe extern "system" fn query(p: Ptr, iid: *const u8, out: *mut Ptr) -> i32 {
    // IRawGameController2 is the only requested extension in the ID probe.
    let id = unsafe { std::slice::from_raw_parts(iid, 16) };
    assert_eq!(
        id,
        [
            0x35, 0xc0, 0xc0, 0x43, 0x73, 0xbb, 0x56, 0x47, 0xa7, 0x87, 0x3e, 0xd6, 0xbe, 0xa6,
            0x17, 0xbd
        ]
    );
    let info = unsafe { ptr::addr_of_mut!((*p.cast::<Device>()).info).cast() };
    unsafe {
        retain(info);
        out.write(info);
    }
    0
}
unsafe extern "system" fn retain(p: Ptr) -> u32 {
    unsafe { &*p.cast::<Prefix>() }
        .refs
        .fetch_add(1, Ordering::Relaxed)
        + 1
}
unsafe extern "system" fn release(p: Ptr) -> u32 {
    unsafe { &*p.cast::<Prefix>() }
        .refs
        .fetch_sub(1, Ordering::Release)
        - 1
}
unsafe extern "system" fn get_string(p: Ptr, out: *mut Ptr) -> i32 {
    unsafe { WindowsDuplicateString((*p.cast::<Info>()).text, out) }
}
#[inline(never)]
unsafe extern "system" fn pad(p: Ptr, out: *mut Reading) -> i32 {
    let f = unsafe { &*p.cast::<Device>() }.current();
    if f.failed {
        return -2147467259;
    }
    unsafe { out.write(f.pad) };
    0
}
#[inline(never)]
unsafe extern "system" fn raw(
    p: Ptr,
    b: u32,
    buttons: *mut bool,
    s: u32,
    switches: *mut i32,
    a: u32,
    axes: *mut f64,
    time: *mut u64,
) -> i32 {
    let f = unsafe { &*p.cast::<Device>() }.current();
    if f.failed {
        return -2147467259;
    }
    assert!(b <= 32 && s <= 2 && a <= 8);
    unsafe {
        ptr::copy_nonoverlapping(f.buttons.as_ptr(), buttons, b as usize);
        ptr::copy_nonoverlapping(f.switches.as_ptr(), switches, s as usize);
        ptr::copy_nonoverlapping(f.axes.as_ptr(), axes, a as usize);
        time.write(f.pad.timestamp);
    }
    0
}

pub unsafe fn invoke(handler: Ptr, device: Ptr) {
    type Invoke = unsafe extern "system" fn(Ptr, Ptr, Ptr) -> i32;
    unsafe {
        let f: Invoke = std::mem::transmute(*(*handler.cast::<*const usize>()).add(3));
        assert_eq!(f(handler, ptr::null_mut(), device), 0);
    }
}

macro_rules! property {
    ($name:ident,$ty:ty,$value:expr) => {
        unsafe extern "system" fn $name(_: Ptr, out: *mut $ty) -> i32 {
            unsafe { out.write($value) };
            0
        }
    };
}
property!(axes, i32, 8);
property!(buttons, i32, 32);
property!(switches, i32, 2);
property!(vendor, u16, 0xabcd);
property!(product, u16, 0x7654);
