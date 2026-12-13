//! Windows.Gaming.Input ABI. Vtable order and IIDs follow the Windows SDK's
//! windows.gaming.input.h and windows.foundation.collections.h. Only unused
//! slots before the last called method need space in these prefixes.
mod com;
mod error;
mod hotplug;

use com::{Com, Factory, Guid, HString, Inspectable, Raw, Unknown, owned, succeeded};
use std::ptr::null_mut;

pub(super) use com::initialize;
pub(super) use error::Error;
pub(super) use hotplug::Handler;

#[repr(C)]
#[derive(Default)]
pub(super) struct Reading {
    pub timestamp: u64,
    pub buttons: u32,
    // Left/right triggers, left X/Y, right X/Y (six consecutive doubles).
    pub axes: [f64; 6],
}

type Property<T> = unsafe extern "system" fn(Raw, *mut T) -> i32;
type Subscribe = unsafe extern "system" fn(Raw, Raw, *mut i64) -> i32;
type Unsubscribe = unsafe extern "system" fn(Raw, i64) -> i32;

#[repr(C)]
struct RawStatics {
    base: Inspectable,
    added: Subscribe,
    remove_added: Unsubscribe,
    removed: Subscribe,
    remove_removed: Unsubscribe,
    controllers: Property<Raw>,
}
#[repr(C)]
struct PadStatics {
    base: Inspectable,
    from_controller: unsafe extern "system" fn(Raw, Raw, *mut Raw) -> i32,
}
#[repr(C)]
pub(super) struct ListTable {
    base: Inspectable,
    get_at: unsafe extern "system" fn(Raw, u32, *mut Raw) -> i32,
    size: Property<u32>,
}
#[repr(C)]
pub(super) struct RawTable {
    base: Inspectable,
    axes: Property<i32>,
    buttons: Property<i32>,
    motors: usize,
    product: Property<u16>,
    vendor: Property<u16>,
    switches: Property<i32>,
    button_label: usize,
    reading: unsafe extern "system" fn(
        Raw,
        u32,
        *mut bool,
        u32,
        *mut i32,
        u32,
        *mut f64,
        *mut u64,
    ) -> i32,
}
#[repr(C)]
struct DeviceInfo {
    base: Inspectable,
    haptics: usize,
    non_roamable_id: Property<Raw>,
    display_name: Property<Raw>,
}
#[repr(C)]
pub(super) struct PadTable {
    base: Inspectable,
    vibration: [usize; 2],
    reading: Property<Reading>,
}

// SAFETY: IRawGameControllerStatics and IGamepadStatics2 respectively.
static RAW: Factory<RawStatics> = unsafe {
    Factory::new(
        "Windows.Gaming.Input.RawGameController",
        Guid::new(0xeb8d0792_e95a_4b19_afc7_0a59f8bf759e),
    )
};
static PAD: Factory<PadStatics> = unsafe {
    Factory::new(
        "Windows.Gaming.Input.Gamepad",
        Guid::new(0x42676dc5_0856_47c4_9213_b395504c3a3c),
    )
};
const CONTROLLER: Guid = Guid::new(0x1baf6522_5f64_42c5_8267_b9fe2215bfbd);
const RAW2: Guid = Guid::new(0x43c0c035_bb73_4756_a787_3ed6bea617bd);

pub(super) type RawGameController = Com<RawTable>;
pub(super) type WgiGamepad = Com<PadTable>;
type List = Com<ListTable>;

// SAFETY: RawGameController is agile. Only this interface crosses the mpsc
// queue. Other COM interfaces remain local to the polling apartment.
unsafe impl Send for RawGameController {}

pub(super) fn subscribe(added: bool, handler: &Handler) -> Result<i64, Error> {
    RAW.with(|factory| {
        let table = factory.table();
        let register = if added { table.added } else { table.removed };
        let mut token = 0;
        // SAFETY: both events take EventHandler<RawGameController>.
        Error::check(unsafe { register(factory.as_raw(), handler.as_raw(), &mut token) })?;
        Ok(token)
    })
}

#[inline]
pub(super) fn controllers() -> Option<List> {
    RAW.with(|factory| {
        let mut p = null_mut();
        // SAFETY: RawGameControllers returns an owned IVectorView of controllers.
        unsafe {
            Error::check((factory.table().controllers)(factory.as_raw(), &mut p))?;
            owned(p)
        }
    })
    .ok()
}

impl List {
    #[inline]
    pub(super) fn size(&self) -> Option<u32> {
        let mut n = 0;
        // SAFETY: the live vector view writes a single UINT32.
        succeeded(unsafe { (self.table().size)(self.as_raw(), &mut n) }).then_some(n)
    }
    pub(super) fn get(&self, index: u32) -> Option<RawGameController> {
        let mut p = null_mut();
        // SAFETY: GetAt transfers a controller reference on success. A stale
        // index may fail if the list changes during enumeration.
        unsafe {
            if !succeeded((self.table().get_at)(self.as_raw(), index, &mut p)) {
                return None;
            }
            owned(p).ok()
        }
    }
}

impl RawGameController {
    fn property<T: Default>(&self, get: Property<T>) -> Option<T> {
        let mut value = T::default();
        // SAFETY: only called with scalar getters from this receiver's vtable.
        succeeded(unsafe { get(self.as_raw(), &mut value) }).then_some(value)
    }

    pub(super) fn vendor(&self) -> Option<u16> {
        self.property(self.table().vendor)
    }
    pub(super) fn product(&self) -> Option<u16> {
        self.property(self.table().product)
    }

    pub(super) fn counts(&self) -> (usize, usize, usize) {
        let t = self.table();
        let count = |f| self.property(f).unwrap_or(0) as usize;
        (count(t.axes), count(t.buttons), count(t.switches))
    }

    fn text<T>(
        &self,
        select: impl FnOnce(&DeviceInfo) -> Property<Raw>,
        convert: impl FnOnce(&[u16]) -> T,
    ) -> Option<T> {
        // SAFETY: RAW2 is IRawGameController2. Both getters return an owned
        // HSTRING. Its UTF-16 slice cannot outlive this call.
        unsafe {
            let info = self.query::<DeviceInfo>(&RAW2)?;
            let mut s = HString::default();
            if !succeeded(select(info.table())(info.as_raw(), &mut s.0)) {
                return None;
            }
            Some(convert(s.wide()))
        }
    }
    pub(super) fn identity<T>(&self, convert: impl FnOnce(&[u16]) -> T) -> Option<T> {
        self.text(|info| info.non_roamable_id, convert)
    }
    pub(super) fn display_name(&self) -> Option<String> {
        self.text(
            |info| info.display_name,
            |wide| {
                if wide.iter().all(|&u| u <= 0x7f) {
                    let bytes = wide.iter().map(|&u| u as u8).collect();
                    // SAFETY: all code units are ASCII and fit in a byte.
                    unsafe { String::from_utf8_unchecked(bytes) }
                } else {
                    String::from_utf16_lossy(wide)
                }
            },
        )
    }

    pub(super) fn gamepad(&self) -> Option<WgiGamepad> {
        PAD.with(|factory| {
            // SAFETY: FromGameController expects IGameController, a different
            // interface from the default raw controller. Null indicates no mapping.
            unsafe {
                let controller = self.query::<Unknown>(&CONTROLLER);
                let mut p = null_mut();
                Error::check((factory.table().from_controller)(
                    factory.as_raw(),
                    controller.as_ref().map_or(null_mut(), Com::as_raw),
                    &mut p,
                ))?;
                owned(p)
            }
        })
        .ok()
    }

    #[inline(always)]
    pub(super) fn reading(
        &self,
        buttons: &mut [bool],
        switches: &mut [i32],
        axes: &mut [f64],
    ) -> Option<u64> {
        let mut timestamp = 0;
        // SAFETY: counts originate from signed 32-bit device properties. WGI
        // fills the three caller-owned arrays synchronously (boolean, enum, double).
        let hr = unsafe {
            (self.table().reading)(
                self.as_raw(),
                buttons.len().try_into().unwrap(),
                buttons.as_mut_ptr(),
                switches.len().try_into().unwrap(),
                switches.as_mut_ptr(),
                axes.len().try_into().unwrap(),
                axes.as_mut_ptr(),
                &mut timestamp,
            )
        };
        succeeded(hr).then_some(timestamp)
    }
}

impl WgiGamepad {
    #[inline(always)]
    pub(super) fn reading(&self) -> Option<Reading> {
        let mut reading = std::mem::MaybeUninit::<Reading>::uninit();
        // SAFETY: GetCurrentReading fills every field on success. A failed
        // read can leave this output untouched, so never load it on failure.
        unsafe {
            let hr = (self.table().reading)(self.as_raw(), reading.as_mut_ptr());
            if succeeded(hr) {
                Some(reading.assume_init())
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{mem::offset_of, sync::mpsc};

    #[test]
    fn sdk_layouts_and_slots() {
        let slot = size_of::<Raw>();
        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(size_of::<Reading>(), 64);
        assert_eq!(offset_of!(Reading, buttons), 8);
        assert_eq!(offset_of!(Reading, axes), 16);
        assert_eq!(offset_of!(RawTable, reading), 13 * slot);
        assert_eq!(offset_of!(PadTable, reading), 8 * slot);
        assert_eq!(offset_of!(RawStatics, controllers), 10 * slot);
        assert_eq!(offset_of!(ListTable, get_at), 6 * slot);
        assert_eq!(offset_of!(DeviceInfo, non_roamable_id), 7 * slot);
    }

    #[test]
    fn live_factories_register_and_revoke_both_events() {
        // WGI is available on Windows 10 and newer. Run on a dedicated
        // WinRT thread so this test never changes the runner's apartment.
        std::thread::spawn(|| {
            let _apartment = com::test_apartment();
            let Some(list) = controllers() else {
                // Older Windows installations may not provide the raw class.
                if RAW.with(|_| Ok(())).is_err() {
                    return;
                }
                panic!("could not enumerate controllers");
            };
            let count = list.size().expect("WGI vector size");
            for index in 0..count {
                let Some(c) = list.get(index) else {
                    continue;
                };
                let _ = (c.vendor(), c.product(), c.display_name(), c.counts());
                let _ = super::super::uuid_from_non_roamable_id(&c);
                if let Some(pad) = c.gamepad() {
                    let _ = pad.reading();
                }
            }
            PAD.with(|_| Ok(()))
                .unwrap_or_else(|e| panic!("gamepad factory: {e}"));
            let (tx, _rx) = mpsc::channel();
            for (added, handler) in [true, false].into_iter().zip(Handler::pair(tx)) {
                let token = subscribe(added, &handler).unwrap_or_else(|e| panic!("register: {e}"));
                RAW.with(|factory| {
                    let table = factory.table();
                    let revoke = if added {
                        table.remove_added
                    } else {
                        table.remove_removed
                    };
                    // SAFETY: this token was just returned by the matching event.
                    Error::check(unsafe { revoke(factory.as_raw(), token) })
                })
                .unwrap_or_else(|e| panic!("revoke: {e}"));
            }
        })
        .join()
        .unwrap();
    }
}
