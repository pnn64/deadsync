//! Small typed ABI boundary. Each caller supplies the actual Objective-C
//! method's argument/return types; no Foundation wrapper, runtime registry,
//! or per-message selector lookup on the hot path. No aggregate returns.
use crate::{Error, Result};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr::NonNull,
};
pub(crate) type Id = *mut c_void;
pub(crate) type Sel = *mut c_void;
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_retain(object: Id) -> Id;
    fn objc_release(object: Id);
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(pool: Id);
}
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}
#[inline]
pub(crate) fn class(name: &CStr) -> Result<Id> {
    let c = unsafe { objc_getClass(name.as_ptr()) };
    if c.is_null() {
        Err(Error::Unavailable("Objective-C class"))
    } else {
        Ok(c)
    }
}
#[inline]
pub(crate) fn sel(name: &CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}
macro_rules! send_fn {($name:ident $(,$type:ident:$arg:ident)*)=>{
    #[inline(always)]
    #[allow(clippy::too_many_arguments)] // The native method fixes the ABI.
    pub(crate) unsafe fn $name<R,$($type,)*>(obj:Id,selector:Sel,$($arg:$type,)*)->R {
        // SAFETY: caller must select the exact method ABI. All used returns
        // are scalar/object and all aggregates are C-layout arguments.
        let f=unsafe {std::mem::transmute::<unsafe extern "C" fn(),unsafe extern "C" fn(Id,Sel,$($type,)*)->R>(objc_msgSend)};
        unsafe{f(obj,selector,$($arg,)*)}
    }
};}
send_fn!(send0);
send_fn!(send1,A:a);
send_fn!(send2,A:a,B:b);
send_fn!(send3,A:a,B:b,C:c);
send_fn!(send4,A:a,B:b,C:c,D:d);
send_fn!(send6,A:a,B:b,C:c,D:d,E:e,F:f);
send_fn!(send9,A:a,B:b,C:c,D:d,E:e,F:f,G:g,H:h,I:i);
pub(crate) struct Obj(NonNull<c_void>);
impl Obj {
    /// Takes ownership of a retained (+1) Objective-C object.
    pub(crate) unsafe fn owned(p: Id, what: &'static str) -> Result<Self> {
        NonNull::new(p).map(Self).ok_or(Error::Unavailable(what))
    }
    /// Retains an autoreleased/borrowed (+0) object.
    pub(crate) unsafe fn retained(p: Id, what: &'static str) -> Result<Self> {
        if p.is_null() {
            return Err(Error::Unavailable(what));
        }
        unsafe { Self::owned(objc_retain(p), what) }
    }
    pub(crate) fn id(&self) -> Id {
        self.0.as_ptr()
    }
}
impl Drop for Obj {
    fn drop(&mut self) {
        unsafe {
            objc_release(self.id());
        }
    }
}
pub(crate) struct Pool(Id);
impl Pool {
    pub(crate) fn new() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        unsafe {
            objc_autoreleasePoolPop(self.0);
        }
    }
}
pub(crate) fn new_object(name: &CStr) -> Result<Obj> {
    let c = class(name)?;
    unsafe { Obj::owned(send0::<Id>(c, sel(c"new")), "Objective-C allocation") }
}
pub(crate) fn string(s: &str) -> Result<Id> {
    let c = CString::new(s).map_err(|_| Error::Invalid("string contains NUL"))?;
    let p: Id = unsafe {
        send1(
            class(c"NSString")?,
            sel(c"stringWithUTF8String:"),
            c.as_ptr(),
        )
    };
    if p.is_null() {
        Err(Error::Unavailable("NSString"))
    } else {
        Ok(p)
    }
}
pub(crate) fn describe(p: Id) -> String {
    if p.is_null() {
        return "unknown driver error".to_owned();
    }
    let c: *const c_char = unsafe { send0(p, sel(c"UTF8String")) };
    if c.is_null() {
        "unknown driver error".to_owned()
    } else {
        unsafe { CStr::from_ptr(c) }.to_string_lossy().into_owned()
    }
}
pub(crate) fn error(p: Id) -> Error {
    if p.is_null() {
        Error::Driver("no NSError returned".to_owned())
    } else {
        Error::Driver(describe(unsafe { send0(p, sel(c"localizedDescription")) }))
    }
}
pub(crate) fn responds(obj: Id, s: Sel) -> bool {
    unsafe { send1::<u8, _>(obj, sel(c"respondsToSelector:"), s) != 0 }
}
