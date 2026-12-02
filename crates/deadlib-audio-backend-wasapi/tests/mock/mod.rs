//! COM objects for tests, built by hand: a vtable pointer, a reference count,
//! the interfaces the object answers to, and its Rust state. The last release
//! drops the state.

use crate::com::{Com, Guid, IUnknown, IUnknownVtbl, Interface};
use deadlib_os::win32::HResult;
use std::cell::Cell;
use std::ffi::c_void;

#[repr(C)]
struct Object<T> {
    vtbl: *const c_void,
    refs: Cell<u32>,
    iids: &'static [Guid],
    state: T,
}

/// Wraps `state` in a COM object that answers `QueryInterface` for `iids`.
///
/// # Safety
///
/// `vtbl` is a vtable for `I` and for every interface in `iids`, its methods
/// expect an object holding a `T`, and it starts with [`unknown::<T>()`].
pub unsafe fn object<I: Interface, T, V>(
    state: T,
    vtbl: &'static V,
    iids: &'static [Guid],
) -> Com<I> {
    let object = Box::new(Object {
        vtbl: (vtbl as *const V).cast(),
        refs: Cell::new(1),
        iids,
        state,
    });
    // SAFETY: the new object holds one reference, handed over here.
    unsafe { Com::from_raw(Box::into_raw(object).cast()) }.expect("boxed object")
}

/// The state behind a method's `this` pointer.
///
/// # Safety
///
/// `this` came from [`object`] with state type `T` and is still referenced.
pub unsafe fn state<'a, T>(this: *mut c_void) -> &'a T {
    // SAFETY: as the caller guarantees.
    unsafe { &(*this.cast::<Object<T>>()).state }
}

/// The `IUnknown` part of a vtable for objects holding a `T`.
pub const fn unknown<T>() -> IUnknownVtbl {
    IUnknownVtbl {
        QueryInterface: query_interface::<T>,
        AddRef: add_ref::<T>,
        Release: release::<T>,
    }
}

unsafe extern "system" fn query_interface<T>(
    this: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> HResult {
    // SAFETY: COM passes a live object, a valid IID and a writable output.
    unsafe {
        let object = &*this.cast::<Object<T>>();
        if *iid == IUnknown::IID || object.iids.contains(&*iid) {
            object.refs.set(object.refs.get() + 1);
            *out = this;
            HResult::S_OK
        } else {
            *out = std::ptr::null_mut();
            HResult::E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref<T>(this: *mut c_void) -> u32 {
    // SAFETY: COM passes a live object.
    let object = unsafe { &*this.cast::<Object<T>>() };
    object.refs.set(object.refs.get() + 1);
    object.refs.get()
}

unsafe extern "system" fn release<T>(this: *mut c_void) -> u32 {
    // SAFETY: COM passes a live object; the last reference frees it once.
    unsafe {
        let refs = {
            let object = &*this.cast::<Object<T>>();
            object.refs.set(object.refs.get() - 1);
            object.refs.get()
        };
        if refs == 0 {
            drop(Box::from_raw(this.cast::<Object<T>>()));
        }
        refs
    }
}

/// An `E_NOTIMPL` method taking these parameters after `this`.
macro_rules! not_implemented {
    ($($arg:ty),* $(,)?) => {{
        unsafe extern "system" fn not_implemented(
            _: *mut ::std::ffi::c_void $(, _: $arg)*
        ) -> ::deadlib_os::win32::HResult {
            ::deadlib_os::win32::HResult::E_NOTIMPL
        }
        not_implemented
    }};
}

pub(crate) use not_implemented;
