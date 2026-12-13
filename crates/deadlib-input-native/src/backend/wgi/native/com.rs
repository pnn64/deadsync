//! Ownership and activation for the two Windows.Gaming.Input runtime classes.
use super::error::Error;
use std::{
    ffi::{c_char, c_void},
    ptr::{NonNull, null_mut},
    sync::OnceLock,
};

pub(super) type Raw = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Guid(u32, u16, u16, [u8; 8]);

impl Guid {
    pub(super) const fn new(id: u128) -> Self {
        Self(
            (id >> 96) as u32,
            (id >> 80) as u16,
            (id >> 64) as u16,
            (id as u64).to_be_bytes(),
        )
    }
}

pub(super) const AGILE: Guid = Guid::new(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);
pub(super) const UNKNOWN: Guid = Guid::new(0x00000000_0000_0000_c000_000000000046);
pub(super) const MARSHAL: Guid = Guid::new(0x00000003_0000_0000_c000_000000000046);

#[repr(C)]
pub(super) struct Unknown {
    pub query: unsafe extern "system" fn(Raw, *const Guid, *mut Raw) -> i32,
    pub retain: unsafe extern "system" fn(Raw) -> u32,
    pub release: unsafe extern "system" fn(Raw) -> u32,
}

#[repr(C)]
pub(super) struct Inspectable {
    base: Unknown,
    // GetIids, GetRuntimeClassName, GetTrustLevel
    unused: [usize; 3],
}

/// One owned reference. V is the vtable for this specific interface pointer.
#[repr(transparent)]
pub(crate) struct Com<V>(NonNull<*const V>);

impl<V> Com<V> {
    /// SAFETY: p must transfer a live reference with vtable V.
    pub(crate) unsafe fn from_raw(p: Raw) -> Self {
        Self(NonNull::new(p.cast()).expect("null COM interface"))
    }

    pub(crate) fn as_raw(&self) -> Raw {
        self.0.as_ptr().cast()
    }

    #[inline(always)]
    pub(super) fn table(&self) -> &V {
        // SAFETY: every interface starts with its immutable vtable pointer.
        unsafe { &**self.0.as_ptr() }
    }

    fn unknown(&self) -> &Unknown {
        // SAFETY: every COM vtable begins with IUnknown.
        unsafe { &**self.as_raw().cast::<*const Unknown>() }
    }

    /// SAFETY: iid must name the interface with vtable T.
    pub(super) unsafe fn query<T>(&self, iid: &Guid) -> Option<Com<T>> {
        let mut p = null_mut();
        let hr = unsafe { (self.unknown().query)(self.as_raw(), iid, &mut p) };
        if !succeeded(hr) || p.is_null() {
            return None;
        }
        Some(unsafe { Com::from_raw(p) })
    }
}

impl<V> Drop for Com<V> {
    fn drop(&mut self) {
        // SAFETY: consume our single reference.
        unsafe {
            (self.unknown().release)(self.as_raw());
        }
    }
}

#[inline(always)]
pub(super) fn succeeded(hr: i32) -> bool {
    if hr >= 0 {
        return true;
    }
    // Consume this call's thread error even if the caller ignores the failure.
    Error::discard();
    false
}

#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn RoInitialize(mode: i32) -> i32;
    #[cfg(test)]
    fn RoUninitialize();
    fn RoGetActivationFactory(name: Raw, iid: *const Guid, out: *mut Raw) -> i32;
    fn WindowsCreateString(data: *const u16, len: u32, out: *mut Raw) -> i32;
    fn WindowsDeleteString(s: Raw) -> i32;
    fn WindowsGetStringRawBuffer(s: Raw, len: *mut u32) -> *const u16;
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoIncrementMTAUsage(cookie: *mut Raw) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExA(name: *const c_char, file: Raw, flags: u32) -> Raw;
    fn GetProcAddress(module: Raw, name: *const c_char) -> Raw;
    fn FreeLibrary(module: Raw) -> i32;
}

pub(crate) fn initialize() {
    // SAFETY: the process-lifetime polling thread requests RO_INIT_MULTITHREADED.
    // As before, tolerate an already initialized apartment.
    succeeded(unsafe { RoInitialize(1) });
}

#[cfg(test)]
pub(super) fn test_apartment() -> impl Drop {
    // The test threads exit, unlike the process-lifetime poller.
    struct Apartment(std::marker::PhantomData<*mut ()>);
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: this guard stays on the thread that initialized WinRT.
            unsafe { RoUninitialize() }
        }
    }
    assert!(succeeded(unsafe { RoInitialize(1) }));
    Apartment(std::marker::PhantomData)
}

#[derive(Default)]
pub(super) struct HString(pub Raw);

impl HString {
    pub(super) fn wide(&self) -> &[u16] {
        let mut n = 0;
        // SAFETY: HSTRINGs are immutable, and their data lives until DeleteString.
        let p = unsafe { WindowsGetStringRawBuffer(self.0, &mut n) };
        if n == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(p, n as usize) }
        }
    }
}
impl Drop for HString {
    fn drop(&mut self) {
        // SAFETY: this is an owned HSTRING or the null empty string.
        unsafe {
            WindowsDeleteString(self.0);
        }
    }
}

// Only cache a factory after QueryInterface(IAgileObject) succeeds.
struct Agile<V>(Com<V>);
// SAFETY: agile objects support calls and reference management in any apartment.
unsafe impl<V> Send for Agile<V> {}
unsafe impl<V> Sync for Agile<V> {}

pub(super) struct Factory<V> {
    name: &'static str,
    iid: Guid,
    cache: OnceLock<Agile<V>>,
}

impl<V> Factory<V> {
    /// SAFETY: iid must identify V on the named runtime class.
    pub(super) const unsafe fn new(name: &'static str, iid: Guid) -> Self {
        Self {
            name,
            iid,
            cache: OnceLock::new(),
        }
    }

    #[inline]
    pub(super) fn with<T>(
        &self,
        call: impl FnOnce(&Com<V>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if let Some(shared) = self.cache.get() {
            return call(&shared.0);
        }
        let factory = self.load()?;
        // SAFETY: IAgileObject has just the IUnknown prefix.
        if unsafe { factory.query::<Unknown>(&AGILE) }.is_none() {
            return call(&factory);
        }
        let shared = self.cache.get_or_init(|| Agile(factory));
        call(&shared.0)
    }

    #[cold]
    fn load(&self) -> Result<Com<V>, Error> {
        let mut buffer = [0u16; 64];
        let len = self.name.len();
        for (out, byte) in buffer[..len].iter_mut().zip(self.name.bytes()) {
            *out = u16::from(byte);
        }
        let mut name = HString::default();
        let mut out = null_mut();
        // SAFETY: class names are fixed ASCII literals. Activation transfers
        // an owned reference for the requested IID to the caller.
        unsafe {
            Error::check(WindowsCreateString(
                buffer.as_ptr(),
                len as u32,
                &mut name.0,
            ))?;
            let mut hr = RoGetActivationFactory(name.0, &self.iid, &mut out);
            if hr == 0x800401f0u32 as i32 {
                // CO_E_NOTINITIALIZED
                let mut cookie = null_mut();
                succeeded(CoIncrementMTAUsage(&mut cookie));
                hr = RoGetActivationFactory(name.0, &self.iid, &mut out);
            }
            if !out.is_null() {
                return Ok(Com::from_raw(out));
            }
            if hr == 0x80040154u32 as i32 {
                // REGDB_E_CLASSNOTREG
                return self.unregistered(&name).unwrap_or(Err(Error::code(hr)));
            }
            Err(Error::code(hr))
        }
    }

    // Match WinRT registration-free activation for the two fixed WGI names.
    // A module exporting a live factory must remain loaded for the process.
    fn unregistered(&self, name: &HString) -> Option<Result<Com<V>, Error>> {
        type Activate = unsafe extern "system" fn(Raw, *mut Raw) -> i32;
        for dll in [
            c"Windows.Gaming.Input.dll",
            c"Windows.Gaming.dll",
            c"Windows.dll",
        ] {
            // SAFETY: fixed names, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, and the
            // WinRT DllGetActivationFactory entry point with its SDK signature.
            unsafe {
                let module = LoadLibraryExA(dll.as_ptr(), null_mut(), 0x1000);
                if module.is_null() {
                    continue;
                }
                let p = GetProcAddress(module, c"DllGetActivationFactory".as_ptr());
                if p.is_null() {
                    FreeLibrary(module);
                    continue;
                }
                let activate: Activate = std::mem::transmute(p);
                let mut factory = null_mut();
                if !succeeded(activate(name.0, &mut factory)) || factory.is_null() {
                    continue;
                }
                let factory = Com::<Unknown>::from_raw(factory);
                let mut out = null_mut();
                let hr = (factory.table().query)(factory.as_raw(), &self.iid, &mut out);
                return Some(Error::check(hr).and_then(|_| owned(out)));
            }
        }
        None
    }
}

/// SAFETY: a non-null result must be an owned V interface.
pub(super) unsafe fn owned<V>(p: Raw) -> Result<Com<V>, Error> {
    if p.is_null() {
        Err(Error::code(0x80004003u32 as i32))
    } else {
        Ok(unsafe { Com::from_raw(p) })
    }
}
