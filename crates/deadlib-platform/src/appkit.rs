//! Small, shared AppKit ABI for the platform, window and drawable crates.
//! Objects are borrowed unless a caller explicitly takes a +1 retain.
//! Every message send must match the method's exact native signature.
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{addr_of, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};

pub type Id = *mut c_void;
pub type Sel = *const c_void;
pub const NIL: Id = null_mut();
#[cfg(target_arch = "x86_64")]
pub type Bool = i8;
#[cfg(target_arch = "aarch64")]
pub type Bool = bool;
#[inline]
pub fn flag(value: bool) -> Bool {
    #[cfg(target_arch = "aarch64")]
    {
        value
    }
    #[cfg(target_arch = "x86_64")]
    {
        i8::from(value)
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, PartialEq, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Default, Copy, Clone, PartialEq, Debug)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}
#[repr(C)]
#[derive(Default, Copy, Clone, Debug)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}
#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_msgSend();
    fn sel_registerName(name: *const c_char) -> Sel;
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    pub fn objc_retain(p: Id) -> Id;
    pub fn objc_release(p: Id);
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(p: Id);
    fn objc_allocateClassPair(parent: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn objc_getProtocol(name: *const c_char) -> Id;
    fn class_addProtocol(class: Id, protocol: Id) -> Bool;
    fn class_addMethod(
        class: Id,
        selector: Sel,
        method: *const c_void,
        types: *const c_char,
    ) -> Bool;
    fn class_addIvar(
        class: Id,
        name: *const c_char,
        size: usize,
        alignment: u8,
        encoding: *const c_char,
    ) -> Bool;
    fn class_getInstanceVariable(class: Id, name: *const c_char) -> Id;
    fn ivar_getOffset(ivar: Id) -> isize;
    pub fn pthread_main_np() -> i32;
    static _dispatch_main_q: c_void;
    pub fn dispatch_sync_f(queue: Id, context: Id, callback: unsafe extern "C" fn(Id));
    pub fn dispatch_async_f(queue: Id, context: Id, callback: unsafe extern "C" fn(Id));
}
pub fn main_queue() -> Id {
    addr_of!(_dispatch_main_q).cast_mut()
}

// The runtime interns selectors process-wide. The message macro caches
// those immutable names and leaves method dispatch to the receiver.
pub struct Selector(AtomicPtr<c_void>);
impl Selector {
    pub const fn empty() -> Self {
        Self(AtomicPtr::new(NIL))
    }
    #[inline]
    pub fn get(&self, name: &'static CStr) -> Sel {
        let p = self.0.load(Ordering::Relaxed);
        if p.is_null() { self.register(name) } else { p }
    }
    #[cold]
    fn register(&self, name: &CStr) -> Sel {
        let p = unsafe { sel_registerName(name.as_ptr()) };
        self.0.store(p.cast_mut(), Ordering::Relaxed);
        p
    }
}

#[macro_export]
#[doc(hidden)]
macro_rules! appkit_sel {
    ($name:literal) => {{
        static SLOT: $crate::appkit::Selector = $crate::appkit::Selector::empty();
        const NAME: &::std::ffi::CStr =
            match ::std::ffi::CStr::from_bytes_with_nul(concat!($name, "\0").as_bytes()) {
                Ok(name) => name,
                Err(_) => panic!("invalid selector"),
            };
        SLOT.get(NAME)
    }};
}
#[macro_export]
#[doc(hidden)]
macro_rules! appkit_class {
    ($name:ident) => {{
        unsafe extern "C" {
            #[link_name=concat!("OBJC_CLASS_$_",stringify!($name))]
            static CLASS: ::std::ffi::c_void;
        }
        ::std::ptr::addr_of!(CLASS).cast_mut()
    }};
}
#[macro_export]
#[doc(hidden)]
macro_rules! appkit_msg {
    ($receiver:expr, $name:literal $(, $ty:ty => $value:expr)* ; $ret:ty) => {{
        let send = ::std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn($crate::appkit::Id, $crate::appkit::Sel $(, $ty)*) -> $ret,
        >($crate::appkit::objc_msgSend);
        send($receiver, $crate::appkit_sel!($name) $(, $value)*)
    }};
    ($receiver:expr, $name:literal $(, $ty:ty => $value:expr)*) => {
        $crate::appkit_msg!($receiver, $name $(, $ty => $value)*; ())
    };
}
pub use crate::{appkit_class as class, appkit_msg as msg, appkit_sel as sel};

/// # Safety
/// The receiver must accept a no-argument method returning NSRect.
#[inline]
pub unsafe fn rect(receiver: Id, selector: Sel) -> Rect {
    if receiver.is_null() {
        return Rect::default();
    }
    // Four doubles are returned indirectly on Intel and in registers on arm64.
    #[cfg(target_arch = "x86_64")]
    let entry = objc_msgSend_stret as unsafe extern "C" fn();
    #[cfg(target_arch = "aarch64")]
    let entry = objc_msgSend as unsafe extern "C" fn();
    let call = unsafe {
        std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(Id, Sel) -> Rect>(entry)
    };
    unsafe { call(receiver, selector) }
}

#[inline]
pub fn pool<T>(body: impl FnOnce() -> T) -> T {
    struct Pool(Id);
    impl Drop for Pool {
        #[inline]
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }
    let _pool = Pool(unsafe { objc_autoreleasePoolPush() });
    body()
}

/// # Safety
/// Use on an AppKit thread and release the returned NSString once.
pub unsafe fn string(text: &str) -> Id {
    unsafe {
        let s = msg!(class!(NSString),"alloc";Id);
        msg!(s,"initWithBytes:length:encoding:",*const u8=>text.as_ptr(),usize=>text.len(),usize=>4;Id)
    }
}

/// A no-argument, void-returning method on a fixed receiver. For private
/// rendering objects whose class and method table stay fixed after setup.
pub struct Action {
    selector: Sel,
    invoke: unsafe extern "C" fn(Id, Sel),
}
impl Action {
    /// # Safety
    /// The receiver must implement the selector with the signature above.
    pub unsafe fn resolve(receiver: Id, selector: Sel) -> Self {
        unsafe {
            let method = msg!(receiver, "methodForSelector:", Sel => selector; *const c_void);
            assert!(!method.is_null());
            Self {
                selector,
                invoke: std::mem::transmute::<*const c_void, unsafe extern "C" fn(Id, Sel)>(method),
            }
        }
    }

    /// # Safety
    /// Pass the same live receiver on its owning thread.
    #[inline]
    pub unsafe fn call(&self, receiver: Id) {
        unsafe { (self.invoke)(receiver, self.selector) }
    }
}

pub struct Method(pub Sel, pub *const c_void, pub &'static CStr);
pub struct Class {
    pub id: Id,
    offset: isize,
}
// SAFETY: only metadata for a permanently registered class is shared.
unsafe impl Send for Class {}
unsafe impl Sync for Class {}
impl Class {
    /// # Safety
    /// Register once before creating any instances. Each IMP must match its
    /// selector and encoding. T must be zero-initializable, plain storage.
    pub unsafe fn register<T: Copy>(
        parent: Id,
        name: &CStr,
        protocol: Option<&CStr>,
        methods: &[Method],
    ) -> Self {
        unsafe {
            let id = objc_allocateClassPair(parent, name.as_ptr(), 0);
            assert!(!id.is_null(), "AppKit class registration failed: {name:?}");
            if let Some(p) = protocol {
                let protocol = objc_getProtocol(p.as_ptr());
                if !protocol.is_null() {
                    class_addProtocol(id, protocol);
                }
            }
            let field = c"_deadlibState".as_ptr();
            if size_of::<T>() != 0 {
                // Describe the whole opaque storage to the runtime. In
                // particular, it owns no strong Objective-C references.
                use std::io::Write;
                let mut encoding = [0u8; 24];
                write!(&mut encoding[..], "[{}C]", size_of::<T>()).unwrap();
                assert!(
                    class_addIvar(
                        id,
                        field,
                        size_of::<T>(),
                        align_of::<T>().trailing_zeros() as u8,
                        encoding.as_ptr().cast()
                    ) == flag(true)
                );
            }
            for &Method(selector, imp, types) in methods {
                assert!(class_addMethod(id, selector, imp, types.as_ptr()) == flag(true));
            }
            objc_registerClassPair(id);
            let offset = if size_of::<T>() == 0 {
                0
            } else {
                ivar_getOffset(class_getInstanceVariable(id, field))
            };
            Self { id, offset }
        }
    }
    /// # Safety
    /// Object is a live instance of this class. T is the type registered above.
    #[inline]
    pub unsafe fn data<T>(&self, object: Id) -> *mut T {
        unsafe { object.byte_offset(self.offset).cast() }
    }
}

// Keys used for the life of the process. Cache the immutable NSString
// once so screen and observer callbacks never allocate a temporary key.
pub struct Key(std::sync::OnceLock<usize>, &'static str);
impl Key {
    pub const fn new(text: &'static str) -> Self {
        Self(std::sync::OnceLock::new(), text)
    }
    pub fn get(&'static self) -> Id {
        *self.0.get_or_init(|| unsafe { string(self.1) as usize }) as Id
    }
}
