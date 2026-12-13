//! Windows.Foundation.EventHandler<RawGameController> is an IUnknown
//! delegate (no IInspectable prefix). WGI may invoke it on arbitrary threads.
use super::super::Msg;
use super::RawGameController;
use super::com::{AGILE, Com, Guid, MARSHAL, Raw, UNKNOWN, Unknown};
use std::ptr::null_mut;
use std::sync::{
    atomic::{AtomicPtr, AtomicU32, Ordering, fence},
    mpsc::Sender,
};

const EVENT: Guid = Guid::new(0x00621c22_42e8_529f_9270_836b32931d72);

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateFreeThreadedMarshaler(outer: Raw, inner: *mut Raw) -> i32;
}

#[repr(C)]
pub(crate) struct EventTable {
    base: Unknown,
    invoke: unsafe extern "system" fn(Raw, Raw, Raw) -> i32,
}

#[repr(C)]
struct Endpoint {
    table: &'static EventTable,
    inner: AtomicPtr<std::ffi::c_void>,
}

// Both events live for the lifetime of the poller. Share one allocation,
// sender and reference count, with a separate COM identity for each event.
#[repr(C)]
struct Handlers {
    added: Endpoint,
    removed: Endpoint,
    tx: Sender<Msg>,
    refs: AtomicU32,
}

pub(crate) type Handler = Com<EventTable>;

impl Handler {
    pub(crate) fn pair(tx: Sender<Msg>) -> [Self; 2] {
        const fn table<const ADDED: bool>() -> EventTable {
            EventTable {
                base: Unknown {
                    query,
                    retain: retain::<ADDED>,
                    release: release::<ADDED>,
                },
                invoke: invoke::<ADDED>,
            }
        }
        static ADDED: EventTable = table::<true>();
        static REMOVED: EventTable = table::<false>();
        let endpoint = |table| Endpoint {
            table,
            inner: AtomicPtr::new(null_mut()),
        };
        let pair = Box::into_raw(Box::new(Handlers {
            added: endpoint(&ADDED),
            removed: endpoint(&REMOVED),
            tx,
            refs: AtomicU32::new(2),
        }));
        // SAFETY: Each Endpoint begins with its vtable and owns one initial
        // reference. WGI takes its own reference on subscription.
        unsafe {
            [
                Self::from_raw((&raw mut (*pair).added).cast()),
                Self::from_raw((&raw mut (*pair).removed).cast()),
            ]
        }
    }
}

// SAFETY: called only from the matching Endpoint vtable, while the caller
// holds a reference to the containing allocation.
#[inline]
unsafe fn owner<const ADDED: bool>(this: Raw) -> *mut Handlers {
    let offset = if ADDED {
        0
    } else {
        std::mem::offset_of!(Handlers, removed)
    };
    unsafe { this.byte_sub(offset).cast() }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let p = *self.inner.get_mut();
        if !p.is_null() {
            // SAFETY: the installed non-delegating IUnknown is owned by us.
            drop(unsafe { Com::<Unknown>::from_raw(p) });
        }
    }
}

unsafe extern "system" fn query(this: Raw, iid: *const Guid, out: *mut Raw) -> i32 {
    if iid.is_null() || out.is_null() {
        return 0x80004003u32 as i32;
    }
    // SAFETY: COM guarantees a live receiver, readable IID and writable output.
    unsafe {
        *out = null_mut();
        match *iid {
            UNKNOWN | AGILE | EVENT => {
                ((*this.cast::<Endpoint>()).table.base.retain)(this);
                *out = this;
                0
            }
            MARSHAL => {
                // Aggregate the system free-threaded marshaler. Its IMarshal
                // delegates identity and lifetime to this object.
                let slot = &(*this.cast::<Endpoint>()).inner;
                let mut p = slot.load(Ordering::Acquire);
                if p.is_null() {
                    let hr = CoCreateFreeThreadedMarshaler(this, &mut p);
                    if hr < 0 {
                        return hr;
                    }
                    if let Err(existing) =
                        slot.compare_exchange(null_mut(), p, Ordering::AcqRel, Ordering::Acquire)
                    {
                        drop(Com::<Unknown>::from_raw(p));
                        p = existing;
                    }
                }
                ((**p.cast::<*const Unknown>()).query)(p, iid, out)
            }
            _ => 0x80004002u32 as i32,
        }
    }
}

unsafe extern "system" fn retain<const ADDED: bool>(this: Raw) -> u32 {
    // SAFETY: the caller holds a reference throughout AddRef.
    let prev = unsafe { &(*owner::<ADDED>(this)).refs }.fetch_add(1, Ordering::Relaxed);
    if prev >= i32::MAX as u32 {
        std::process::abort();
    }
    prev + 1
}
unsafe extern "system" fn release<const ADDED: bool>(this: Raw) -> u32 {
    let p = unsafe { owner::<ADDED>(this) };
    // SAFETY: only the last Release reconstructs the original allocation.
    let left = unsafe { &(*p).refs }.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        fence(Ordering::Acquire);
        drop(unsafe { Box::from_raw(p) });
    }
    left
}

unsafe extern "system" fn invoke<const ADDED: bool>(
    this: Raw,
    _sender: Raw,
    controller: Raw,
) -> i32 {
    if !controller.is_null() {
        // SAFETY: the event lends the default IRawGameController pointer only
        // until Invoke returns. The queue needs an independent reference.
        let tx = unsafe { &(*owner::<ADDED>(this)).tx };
        unsafe { send::<ADDED>(tx, controller) };
    }
    0
}

#[inline(always)]
unsafe fn send<const ADDED: bool>(tx: &Sender<Msg>, controller: Raw) {
    let c = unsafe {
        ((**controller.cast::<*const Unknown>()).retain)(controller);
        RawGameController::from_raw(controller)
    };
    let _ = tx.send(if ADDED {
        Msg::Added(c)
    } else {
        Msg::Removed(c)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn delegate_identity_marshaling_and_final_release() {
        std::thread::spawn(|| {
            let _apartment = super::super::com::test_apartment();
            for added in [true, false] {
                let (tx, rx) = mpsc::channel();
                let [a, r] = Handler::pair(tx);
                assert_ne!(a.as_raw(), r.as_raw());
                let d = if added {
                    drop(r);
                    a
                } else {
                    drop(a);
                    r
                };
                // SAFETY: all queried interfaces have the IUnknown prefix.
                unsafe {
                    for iid in [UNKNOWN, AGILE, EVENT] {
                        let interface = d.query::<Unknown>(&iid).unwrap();
                        assert_eq!(interface.as_raw(), d.as_raw());
                    }
                    assert!(d.query::<Unknown>(&Guid::new(0)).is_none());
                    assert_eq!((d.table().invoke)(d.as_raw(), null_mut(), null_mut()), 0);
                    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
                    let marshal = d.query::<Unknown>(&MARSHAL).unwrap();
                    let identity = marshal.query::<Unknown>(&UNKNOWN).unwrap();
                    assert_eq!(identity.as_raw(), d.as_raw());
                    drop(identity);
                    drop(d);
                    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
                    drop(marshal);
                    assert!(matches!(
                        rx.try_recv(),
                        Err(mpsc::TryRecvError::Disconnected)
                    ));
                }
            }
        })
        .join()
        .unwrap();
    }
}
