//! Tell the Windows shell which windows really occupy the entire monitor.
use std::{cell::RefCell, ffi::c_void, ptr};
use windows_sys::{
    Win32::{Foundation::HWND, System::Com::*},
    core::{BOOL, GUID, HRESULT},
};

const CLSID_TASKBAR: GUID = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
const IID_TASKBAR2: GUID = GUID::from_u128(0x602d4995_b13a_429b_a66e_1935e44f4317);

// ITaskbarList2 extends ITaskbarList (five methods) and IUnknown (three).
#[repr(C)]
struct Vtable {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut Taskbar) -> u32,
    init: unsafe extern "system" fn(*mut Taskbar) -> HRESULT,
    add_tab: usize,
    delete_tab: usize,
    activate_tab: usize,
    set_active_alt: usize,
    mark_fullscreen: unsafe extern "system" fn(*mut Taskbar, HWND, BOOL) -> HRESULT,
}
#[repr(C)]
struct Taskbar {
    vtable: *const Vtable,
}

struct Interface {
    raw: *mut Taskbar,
    uninitialize: bool,
}

impl Interface {
    fn new() -> Option<Self> {
        unsafe {
            let result = CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut interface = Self {
                raw: ptr::null_mut(),
                uninitialize: result >= 0,
            };
            if CoCreateInstance(
                &CLSID_TASKBAR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_TASKBAR2,
                (&mut interface.raw as *mut *mut Taskbar).cast::<*mut c_void>(),
            ) < 0
            {
                return None;
            }
            if interface.raw.is_null() || ((*(*interface.raw).vtable).init)(interface.raw) < 0 {
                return None;
            }
            Some(interface)
        }
    }
}
impl Drop for Interface {
    fn drop(&mut self) {
        unsafe {
            if !self.raw.is_null() {
                ((*(*self.raw).vtable).release)(self.raw);
            }
            if self.uninitialize {
                CoUninitialize();
            }
        }
    }
}

pub(super) fn mark_fullscreen(hwnd: HWND, fullscreen: bool) {
    thread_local! { static TASKBAR: RefCell<Option<Interface>> = const { RefCell::new(None) }; }
    TASKBAR.with(|taskbar| {
        // COM might dispatch messages while connecting to the shell. Avoid
        // recursively borrowing the same interface during a window callback.
        let Ok(mut taskbar) = taskbar.try_borrow_mut() else {
            return;
        };
        if taskbar.is_none() {
            *taskbar = Interface::new();
        }
        if let Some(interface) = taskbar.as_ref() {
            unsafe {
                ((*(*interface.raw).vtable).mark_fullscreen)(interface.raw, hwnd, fullscreen.into())
            };
        }
    });
}
