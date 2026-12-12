//! Minimal WinRT ABI used by this backend. Slots include IUnknown (0..3)
//! and IInspectable (3..6). Interface IDs and method order follow the
//! Windows SDK windows.devices.bluetooth*.h and windows.devices.enumeration.h.
use super::*;
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::AtomicBool;

type Raw = *mut c_void;
pub type Result<T> = std::result::Result<T, i32>;
pub const FAIL: i32 = 0x80004005u32 as i32;
pub const TIMEOUT: i32 = 0x800705b4u32 as i32;
fn check(hr: i32) -> Result<()> {
    if hr < 0 { Err(hr) } else { Ok(()) }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Guid(u32, u16, u16, [u8; 8]);
impl Guid {
    pub const fn new(n: u128) -> Self {
        Self(
            (n >> 96) as u32,
            (n >> 80) as u16,
            (n >> 64) as u16,
            (n as u64).to_be_bytes(),
        )
    }
}

#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn RoInitialize(mode: i32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(name: Raw, iid: *const Guid, out: *mut Raw) -> i32;
    fn RoActivateInstance(name: Raw, out: *mut Raw) -> i32;
    fn WindowsCreateString(data: *const u16, n: u32, out: *mut Raw) -> i32;
    fn WindowsDeleteString(s: Raw) -> i32;
    fn WindowsGetStringRawBuffer(s: Raw, n: *mut u32) -> *const u16;
}
pub struct Apartment;
impl Apartment {
    pub fn new() -> Result<Self> {
        unsafe {
            check(RoInitialize(1))?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

#[repr(transparent)]
#[derive(Default)]
pub struct HString(Raw);
impl Drop for HString {
    fn drop(&mut self) {
        unsafe {
            WindowsDeleteString(self.0);
        }
    }
}
impl HString {
    fn new(name: &str) -> Result<Self> {
        let mut buf = [0u16; 128];
        let n = name.len();
        if n > buf.len() || !name.is_ascii() {
            return Err(FAIL);
        }
        for (c, b) in buf.iter_mut().zip(name.bytes()) {
            *c = u16::from(b);
        }
        let mut s = Self::default();
        unsafe {
            check(WindowsCreateString(buf.as_ptr(), n as u32, &mut s.0))?;
        }
        Ok(s)
    }
    pub fn text(&self) -> String {
        let mut n = 0;
        unsafe {
            let p = WindowsGetStringRawBuffer(self.0, &mut n);
            if n == 0 {
                String::new()
            } else {
                String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize))
            }
        }
    }
}

// Each Com owns exactly one reference. The caller must select the slot and
// parameter types for the precise interface returned by the preceding call.
#[repr(transparent)]
pub struct Com(NonNull<c_void>);
macro_rules! call{
    ($obj:expr,$slot:expr $(,$arg:expr => $ty:ty)*)=>{{
        let f:unsafe extern "system" fn(Raw,$($ty),*)->i32=std::mem::transmute($obj.slot($slot));
        check(f($obj.0.as_ptr(),$($arg),*))
    }};
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(Raw) -> u32 = std::mem::transmute(self.slot(2));
            release(self.0.as_ptr());
        }
    }
}
impl Com {
    unsafe fn slot(&self, index: usize) -> Raw {
        unsafe { *(*self.0.as_ptr().cast::<*const Raw>()).add(index) }
    }
    fn owned(p: Raw) -> Result<Self> {
        NonNull::new(p).map(Self).ok_or(FAIL)
    }
    pub fn factory(name: &str, iid: u128) -> Result<Self> {
        let mut p = null_mut();
        unsafe {
            check(RoGetActivationFactory(
                HString::new(name)?.0,
                &Guid::new(iid),
                &mut p,
            ))?;
        }
        Self::owned(p)
    }
    pub fn activate(name: &str) -> Result<Self> {
        let mut p = null_mut();
        unsafe {
            check(RoActivateInstance(HString::new(name)?.0, &mut p))?;
        }
        Self::owned(p)
    }
    pub fn query(&self, iid: u128) -> Result<Self> {
        let mut p = null_mut();
        unsafe {
            call!(self,0,&Guid::new(iid)=>*const Guid,&mut p=>*mut Raw)?;
        }
        Self::owned(p)
    }
    pub fn close(&self) {
        if let Ok(c) = self.query(0x30d5a8297fa4402683bbd75bae4ea99e) {
            unsafe {
                let _ = c.action(6);
            }
        }
    }
    pub unsafe fn action(&self, slot: usize) -> Result<()> {
        unsafe { call!(self, slot) }
    }
    pub unsafe fn set<T>(&self, slot: usize, v: T) -> Result<()> {
        unsafe { call!(self,slot,v=>T) }
    }
    pub unsafe fn get<T: Default>(&self, slot: usize) -> Result<T> {
        let mut out = T::default();
        unsafe {
            call!(self,slot,&mut out=>*mut T)?;
        }
        Ok(out)
    }
    pub unsafe fn object(&self, slot: usize) -> Result<Self> {
        Self::owned(unsafe { self.get(slot) }?)
    }
    pub unsafe fn with<T>(&self, slot: usize, val: T) -> Result<Self> {
        let mut p = null_mut();
        unsafe {
            call!(self,slot,val=>T,&mut p=>*mut Raw)?;
        }
        Self::owned(p)
    }
    pub unsafe fn find_all(&self, selector: &HString) -> Result<Self> {
        unsafe { self.with(10, selector.0) }
    }
    pub unsafe fn size(&self) -> Result<u32> {
        unsafe { self.get(7) }
    }
    pub unsafe fn at(&self, index: u32) -> Result<Self> {
        unsafe { self.with(6, index) }
    }
    pub unsafe fn guid(&self, index: u32) -> Result<Guid> {
        let mut g = Guid::new(0);
        unsafe {
            call!(self,6,index=>u32,&mut g=>*mut Guid)?;
        }
        Ok(g)
    }
    pub unsafe fn bytes(&self) -> Result<&[u8]> {
        let access = self.query(0x905a0fefbc5311df8c49001e4fc686da)?;
        unsafe {
            let n = self.get::<u32>(7)?;
            if n == 0 {
                return Ok(&[]);
            }
            let data = access.get::<*const u8>(3)?;
            if data.is_null() || n as usize > isize::MAX as usize {
                return Err(FAIL);
            }
            Ok(std::slice::from_raw_parts(data, n as usize))
        }
    }
    pub unsafe fn listen(
        &self,
        slot: usize,
        iid: u128,
        callback: impl Fn(&Com, Option<&Com>) + Send + Sync + 'static,
    ) -> Result<i64> {
        let mut token = 0;
        let handler = delegate(iid, callback);
        unsafe {
            call!(self,slot,handler.0.as_ptr()=>Raw,&mut token=>*mut i64)?;
        }
        Ok(token)
    }
}

// TypedEventHandler and AsyncOperationCompletedHandler are IUnknown delegates.
// Arc keeps the closure alive if WinRT finishes a callback after cancellation.
#[repr(C)]
struct Delegate<F> {
    table: &'static Table,
    iid: Guid,
    callback: F,
}
#[repr(C)]
struct Table {
    query: unsafe extern "system" fn(Raw, &Guid, *mut Raw) -> i32,
    add: unsafe extern "system" fn(Raw) -> u32,
    release: unsafe extern "system" fn(Raw) -> u32,
    invoke: *const (),
}
// SAFETY: immutable function pointers only.
unsafe impl Sync for Table {}
unsafe extern "system" fn query<F>(p: Raw, iid: &Guid, out: *mut Raw) -> i32 {
    unsafe {
        let d = &*p.cast::<Delegate<F>>();
        if *iid == d.iid
            || *iid == Guid::new(0x0000000000000000c000000000000046)
            || *iid == Guid::new(0x94ea2b94e9cc49e0c0ffee64ca8f5b90)
        {
            *out = p;
            add::<F>(p);
            0
        } else {
            *out = null_mut();
            0x80004002u32 as i32
        }
    }
}
unsafe extern "system" fn add<F>(p: Raw) -> u32 {
    unsafe {
        let arc = std::mem::ManuallyDrop::new(Arc::from_raw(p.cast::<Delegate<F>>()));
        Arc::increment_strong_count(p.cast::<Delegate<F>>());
        Arc::strong_count(&arc) as u32
    }
}
unsafe extern "system" fn release<F>(p: Raw) -> u32 {
    let arc = unsafe { Arc::from_raw(p.cast::<Delegate<F>>()) };
    (Arc::strong_count(&arc) - 1) as u32
}
unsafe extern "system" fn invoke<F: Fn(&Com, Option<&Com>)>(p: Raw, sender: Raw, args: Raw) -> i32 {
    if !sender.is_null() {
        // Borrow the two interface pointers for the duration of Invoke.
        unsafe {
            ((*p.cast::<Delegate<F>>()).callback)(
                &*(&sender as *const Raw).cast::<Com>(),
                (!args.is_null()).then(|| &*(&args as *const Raw).cast::<Com>()),
            );
        }
    }
    0
}
fn delegate<F: Fn(&Com, Option<&Com>) + Send + Sync + 'static>(iid: u128, callback: F) -> Com {
    let table = &Table {
        query: query::<F>,
        add: add::<F>,
        release: release::<F>,
        invoke: invoke::<F> as *const (),
    };
    wrap(iid, callback, table)
}
fn wrap<F: Send + Sync + 'static>(iid: u128, callback: F, table: &'static Table) -> Com {
    let d = Arc::new(Delegate {
        table,
        iid: Guid::new(iid),
        callback,
    });
    Com::owned(Arc::into_raw(d).cast_mut().cast()).unwrap()
}
struct Wake {
    done: AtomicBool,
    thread: thread::Thread,
}
unsafe extern "system" fn complete(p: Raw, _operation: Raw, _status: i32) -> i32 {
    let wake = unsafe { &(*p.cast::<Delegate<Wake>>()).callback };
    wake.done.store(true, Ordering::Release);
    wake.thread.unpark();
    0
}
pub struct Async {
    operation: Com,
    wake: Arc<Delegate<Wake>>,
    until: Instant,
}
impl Async {
    pub unsafe fn start(operation: Com, iid: u128, timeout: Duration) -> Result<Self> {
        // The delegate itself owns the wake state. Share that one allocation
        // with WinRT until both the waiter and the callback release it.
        let wake = Arc::new(Delegate {
            table: &Table {
                query: query::<Wake>,
                add: add::<Wake>,
                release: release::<Wake>,
                invoke: complete as *const (),
            },
            iid: Guid::new(iid),
            callback: Wake {
                done: AtomicBool::new(false),
                thread: thread::current(),
            },
        });
        let handler = Com::owned(Arc::into_raw(wake.clone()).cast_mut().cast())?;
        unsafe {
            operation.set(6, handler.0.as_ptr())?;
        }
        Ok(Self {
            operation,
            wake,
            until: Instant::now() + timeout,
        })
    }
    pub fn finish(&self) -> Result<Option<&Com>> {
        if self.wake.callback.done.load(Ordering::Acquire) {
            Ok(Some(&self.operation))
        } else if Instant::now() >= self.until {
            Err(TIMEOUT)
        } else {
            Ok(None)
        }
    }
    pub fn wait(&self) -> Result<&Com> {
        loop {
            if let Some(op) = self.finish()? {
                return Ok(op);
            }
            thread::park_timeout(self.until.saturating_duration_since(Instant::now()));
        }
    }
}
impl Drop for Async {
    fn drop(&mut self) {
        if !self.wake.callback.done.load(Ordering::Acquire)
            && let Ok(info) = self.operation.query(0x0000003600000000c000000000000046)
        {
            unsafe {
                let _ = info.action(9);
            }
        }
    }
}
