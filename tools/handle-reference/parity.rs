//! Compare the complete set of public records with the pinned reference.
//! Synthetic records are only inspected as data, never passed to an OS.
use super::{native, old};
use std::fmt::Debug;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::{NonZeroIsize, NonZeroU32};
use std::ptr::NonNull;

fn hash(value: impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

pub fn same(a: impl Debug + Hash, b: impl Debug + Hash) {
    assert_eq!(size_of_val(&a), size_of_val(&b));
    assert_eq!(align_of_val(&a), align_of_val(&b));
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
    assert_eq!(hash(a), hash(b));
}

pub fn check() {
    let p = NonNull::from(&0u8).cast();
    macro_rules! records {
        ($raw:ident: $($ty:ident($($arg:expr),*)),+ $(,)?) => {
            $(
                let a = old::$ty::new($($arg),*);
                let b = native::$ty::new($($arg),*);
                same(a,b);
                same(old::$raw::from(a),native::$raw::from(b));
            )+
        };
    }
    records! { RawWindowHandle:
        UiKitWindowHandle(p), AppKitWindowHandle(p), OrbitalWindowHandle(p),
        OhosNdkWindowHandle(p), XlibWindowHandle(0), XlibWindowHandle(!0),
        XcbWindowHandle(NonZeroU32::MAX), WaylandWindowHandle(p),
        DrmWindowHandle(u32::MAX), GbmWindowHandle(p), Win32WindowHandle(NonZeroIsize::MIN),
        WinRtWindowHandle(p), WebWindowHandle(u32::MAX), WebCanvasWindowHandle(p),
        WebOffscreenCanvasWindowHandle(p), AndroidNdkWindowHandle(p), HaikuWindowHandle(p),
    }
    records! { RawDisplayHandle:
        UiKitDisplayHandle(), AppKitDisplayHandle(), OrbitalDisplayHandle(), OhosDisplayHandle(),
        XlibDisplayHandle(None,0), XlibDisplayHandle(Some(p),i32::MAX),
        XcbDisplayHandle(None,-1), XcbDisplayHandle(Some(p),7), WaylandDisplayHandle(p),
        DrmDisplayHandle(-1), GbmDisplayHandle(p), WindowsDisplayHandle(),
        WebDisplayHandle(), AndroidDisplayHandle(), HaikuDisplayHandle(),
    }
    for (a, b) in [
        (
            old::HandleError::NotSupported,
            native::HandleError::NotSupported,
        ),
        (
            old::HandleError::Unavailable,
            native::HandleError::Unavailable,
        ),
    ] {
        assert_eq!(a.to_string(), b.to_string());
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    }
}
