// Use the same caller bodies with each set of imports. Keep a callable
// boundary so identical code folding can be checked in the release binary.
use std::ptr::null_mut;

#[inline(never)]
pub fn thread() -> u32 {
    unsafe { GetCurrentThreadId() }
}
#[inline(never)]
pub fn console() -> u32 {
    unsafe { GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) }
}
#[inline(never)]
pub fn key() -> u32 {
    unsafe { MapVirtualKeyW(VK_SHIFT.into(), MAPVK_VK_TO_VSC_EX) }
}
#[inline(never)]
pub fn queue() -> i32 {
    let mut msg = MSG::default();
    unsafe { PeekMessageW(&mut msg, null_mut(), WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE) }
}
#[inline(never)]
pub fn hit_test(x: i32) -> i32 {
    let rect = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    };
    unsafe { PtInRect(&rect, POINT { x, y: 120 }) }
}
#[inline(never)]
pub fn devices() -> (u32, u32) {
    let mut count = 0;
    let status = unsafe {
        GetRawInputDeviceList(
            null_mut(),
            &mut count,
            size_of::<RAWINPUTDEVICELIST>() as u32,
        )
    };
    (status, count)
}
#[inline(never)]
pub fn serial_error() -> i32 {
    let mut state = DCB::default();
    state.DCBlength = size_of::<DCB>() as u32;
    unsafe { GetCommState(INVALID_HANDLE_VALUE, &mut state) }
}
#[inline(never)]
pub fn wait() -> u32 {
    // The current process cannot signal while we are running. Never block.
    unsafe { WaitForSingleObject(-1isize as *mut std::ffi::c_void, 0) }
}
#[inline(never)]
pub fn blit(dc: *mut std::ffi::c_void) -> i32 {
    unsafe { BitBlt(dc, 0, 0, 1, 1, dc, 0, 0, SRCCOPY) }
}

#[inline(never)]
pub fn timer(handle: *mut std::ffi::c_void) -> i32 {
    // Replace a distant one-shot without firing a completion callback.
    unsafe { SetWaitableTimer(handle, &-600_000_000, 0, None, std::ptr::null(), 0) }
}
