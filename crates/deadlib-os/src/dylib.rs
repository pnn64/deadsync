//! Shared libraries opened at run time.
//!
//! Optional system services (PipeWire, PulseAudio, JACK, ALSA) are loaded here
//! instead of linked at build time: building needs no headers or link libraries,
//! and a machine without the library only loses that backend.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::NonNull;

// Musl provides these symbols in libc, including stubs in static executables.
// Other Linux libcs retain a separate libdl on supported older distributions.
#[cfg_attr(all(target_os = "linux", not(target_env = "musl")), link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *mut c_char;
}

const RTLD_LAZY: c_int = 1;
#[cfg(target_os = "macos")]
const RTLD_LOCAL: c_int = 4;
#[cfg(not(target_os = "macos"))]
const RTLD_LOCAL: c_int = 0;

/// An open shared library, closed when dropped. Addresses taken from it must
/// not be used after that.
pub struct Library {
    handle: NonNull<c_void>,
    name: String,
}

// SAFETY: dynamic-loader handles are process-wide; they may be used and closed
// from any thread.
unsafe impl Send for Library {}
// SAFETY: `dlsym` on a shared handle is thread-safe.
unsafe impl Sync for Library {}

impl Library {
    /// Opens the first of `names` that loads.
    ///
    /// # Errors
    ///
    /// Returns every loader message when none of the names load.
    pub fn open(names: &[&str]) -> Result<Self, String> {
        let mut failures = Vec::with_capacity(names.len());
        for &name in names {
            let Ok(c_name) = CString::new(name) else {
                failures.push(format!("{name}: contains NUL"));
                continue;
            };
            // SAFETY: `c_name` is NUL-terminated and outlives the call.
            let handle = unsafe { dlopen(c_name.as_ptr(), RTLD_LAZY | RTLD_LOCAL) };
            match NonNull::new(handle) {
                Some(handle) => {
                    return Ok(Self {
                        handle,
                        name: name.to_owned(),
                    });
                }
                None => failures.push(format!("{name}: {}", last_error())),
            }
        }
        if failures.is_empty() {
            return Err("no library names were provided".to_owned());
        }
        Err(failures.join("; "))
    }

    /// The name this library was opened by.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The address of a NUL-terminated symbol.
    ///
    /// # Errors
    ///
    /// Returns the loader message when the symbol is missing.
    pub fn symbol(&self, symbol: &[u8]) -> Result<NonNull<c_void>, String> {
        let name = CStr::from_bytes_with_nul(symbol)
            .map_err(|_| format!("{}: symbol name is not NUL-terminated", self.name))?;
        // Clear any stale message so a null result can be told apart.
        // SAFETY: `dlerror` only reads and resets this thread's loader message.
        unsafe { dlerror() };
        // SAFETY: the handle is open and `name` is NUL-terminated.
        let address = unsafe { dlsym(self.handle.as_ptr(), name.as_ptr()) };
        NonNull::new(address).ok_or_else(|| {
            format!(
                "{}: {}: {}",
                self.name,
                name.to_string_lossy(),
                last_error()
            )
        })
    }

    /// Look up an optional callable symbol without allocating a diagnostic.
    ///
    /// A null address cannot be called, even if the loader considers it a
    /// valid symbol. As with `symbol`, the address is valid only while this
    /// library remains open.
    #[must_use]
    pub fn symbol_address(&self, symbol: &CStr) -> Option<NonNull<c_void>> {
        // SAFETY: the library is open and the CStr is NUL-terminated.
        NonNull::new(unsafe { dlsym(self.handle.as_ptr(), symbol.as_ptr()) })
    }

    /// A function from this library, typed as `F`.
    ///
    /// # Safety
    ///
    /// `F` must be an `extern` function pointer type matching the symbol's
    /// actual signature, and it must not be called after this library drops.
    ///
    /// # Errors
    ///
    /// Returns the loader message when the symbol is missing.
    pub unsafe fn function<F: Copy>(&self, symbol: &[u8]) -> Result<F, String> {
        const {
            assert!(size_of::<F>() == size_of::<*mut c_void>());
        }
        let address = self.symbol(symbol)?.as_ptr();
        // SAFETY: `F` is a pointer-sized function type for this symbol, as the
        // caller guarantees.
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&address) })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the handle came from `dlopen` and is closed exactly once.
        unsafe { dlclose(self.handle.as_ptr()) };
    }
}

/// Declares a table of C functions resolved by name from one [`Library`].
///
/// ```ignore
/// deadlib_os::library_api! {
///     /// libfoo entry points.
///     pub struct FooApi {
///         foo_open: fn(*const c_char) -> *mut c_void;
///         foo_close: fn(*mut c_void);
///         #[optional]
///         foo_newer_call: fn() -> c_int;
///     }
/// }
/// ```
///
/// Each field is named after its symbol and holds an `unsafe extern "C" fn`.
/// `#[optional]` fields, listed last, are `None` when the library lacks the
/// symbol. The table keeps the library open, so the functions stay valid as
/// long as it lives.
#[macro_export]
macro_rules! library_api {
    (
        $(#[$meta:meta])*
        $vis:vis struct $api:ident {
            $($name:ident: fn($($arg:ty),* $(,)?) $(-> $ret:ty)?;)*
            $(#[optional] $opt:ident: fn($($opt_arg:ty),* $(,)?) $(-> $opt_ret:ty)?;)*
        }
    ) => {
        $(#[$meta])*
        $vis struct $api {
            $(pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            $(pub $opt: ::core::option::Option<unsafe extern "C" fn($($opt_arg),*) $(-> $opt_ret)?>,)*
            _library: $crate::dylib::Library,
        }

        impl $api {
            /// Resolves every function from `library`, which the table keeps
            /// open.
            ///
            /// # Safety
            ///
            /// Each declared field type must be the C prototype of the symbol
            /// it is named after.
            ///
            /// # Errors
            ///
            /// Returns the loader message for the first missing required symbol.
            $vis unsafe fn load(
                library: $crate::dylib::Library,
            ) -> ::core::result::Result<Self, ::std::string::String> {
                ::core::result::Result::Ok(Self {
                    $(
                        // SAFETY: the caller vouches for the declared prototype.
                        $name: unsafe {
                            library.function(
                                ::core::concat!(::core::stringify!($name), "\0").as_bytes(),
                            )?
                        },
                    )*
                    $(
                        // SAFETY: the caller vouches for the declared prototype.
                        $opt: unsafe {
                            library.function(
                                ::core::concat!(::core::stringify!($opt), "\0").as_bytes(),
                            )
                        }
                        .ok(),
                    )*
                    _library: library,
                })
            }
        }
    };
}

fn last_error() -> String {
    // SAFETY: `dlerror` returns null or this thread's NUL-terminated message.
    let message = unsafe { dlerror() };
    if message.is_null() {
        return "unknown loader error".to_owned();
    }
    // SAFETY: non-null `dlerror` results are valid C strings until the next call.
    unsafe { CStr::from_ptr(message) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::Library;

    #[cfg(target_os = "linux")]
    const C_LIBRARY: &[&str] = &["libc.so.6", "libc.so"];
    #[cfg(target_os = "freebsd")]
    const C_LIBRARY: &[&str] = &["libc.so.7", "libc.so"];
    #[cfg(target_os = "macos")]
    const C_LIBRARY: &[&str] = &["/usr/lib/libSystem.B.dylib"];

    #[test]
    fn opens_libraries_and_calls_their_functions() {
        let library = Library::open(&["deadlib-os-missing-library.so.9", C_LIBRARY[0]])
            .expect("the C library loads");
        assert_eq!(library.name(), C_LIBRARY[0]);
        // SAFETY: `abs` has this signature in every C library.
        let abs: unsafe extern "C" fn(i32) -> i32 =
            unsafe { library.function(b"abs\0") }.expect("abs exists");
        // SAFETY: `abs` takes and returns plain integers.
        assert_eq!(unsafe { abs(-7) }, 7);
        assert_eq!(library.symbol_address(c"abs"), library.symbol(b"abs\0").ok());
        assert!(library.symbol_address(c"deadlib_os_missing_symbol").is_none());
        let missing = library.symbol(b"deadlib_os_missing_symbol\0").unwrap_err();
        assert!(missing.contains("deadlib_os_missing_symbol"), "{missing}");
        assert!(library.symbol(b"abs").is_err());
    }

    crate::library_api! {
        struct CLibrary {
            abs: fn(i32) -> i32;
            #[optional]
            deadlib_os_missing_symbol: fn();
        }
    }

    #[test]
    fn library_api_resolves_required_and_optional_functions() {
        let library = Library::open(C_LIBRARY).expect("the C library loads");
        // SAFETY: `abs` takes and returns an `int`; the missing symbol is never called.
        let api = unsafe { CLibrary::load(library) }.expect("abs exists");
        // SAFETY: `abs` takes and returns plain integers.
        assert_eq!(unsafe { (api.abs)(-3) }, 3);
        assert!(api.deadlib_os_missing_symbol.is_none());
    }

    #[test]
    fn reports_every_failed_name() {
        let error = Library::open(&["deadlib-a.so.1", "deadlib-b.so.1"])
            .err()
            .expect("neither library exists");
        assert!(
            error.contains("deadlib-a.so.1") && error.contains("deadlib-b.so.1"),
            "{error}"
        );
        assert!(Library::open(&[]).is_err());
    }
}
