use std::{ffi::c_void, ptr};
type Handle = *mut c_void;
#[repr(C)]
struct WndClass {
    style: u32,
    proc: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
}
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct Msg {
    hwnd: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: Handle) -> i32;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: Handle,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn AdjustWindowRect(rect: *mut Rect, style: u32, menu: i32) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn IsIconic(hwnd: Handle) -> i32;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn ShowWindow(hwnd: Handle, cmd: i32) -> i32;
    fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn PeekMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
}
unsafe extern "system" fn proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
    // Keep HWND alive until the renderer is dropped.
    if msg == 0x0010 {
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
pub struct Window {
    hwnd: Handle,
    instance: Handle,
    name: Vec<u16>,
}
impl Window {
    pub fn new(w: u32, h: u32, visible: bool) -> Self {
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let name: Vec<u16> = "Deadlib DirectX Deadline Preview\0"
            .encode_utf16()
            .collect();
        let class = WndClass {
            style: 0x20,
            proc,
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: ptr::null_mut(),
            background: ptr::null_mut(),
            menu: ptr::null(),
            name: name.as_ptr(),
        };
        assert_ne!(unsafe { RegisterClassW(&class) }, 0);
        let style = 0x00cf0000;
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        assert_ne!(unsafe { AdjustWindowRect(&mut rect, style, 0) }, 0);
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                style,
                100,
                100,
                rect.right - rect.left,
                rect.bottom - rect.top,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        if visible {
            unsafe {
                ShowWindow(hwnd, 4);
            }
        }
        Self {
            hwnd,
            instance,
            name,
        }
    }
    pub fn topmost(&self) {
        // Diagnostic only, explicit CLI option. Keep keyboard focus on
        // the existing application while guaranteeing an unobscured window.
        assert_ne!(
            unsafe { SetWindowPos(self.hwnd, (-1isize) as Handle, 0, 0, 0, 0, 0x13) },
            0
        );
    }
    pub fn hwnd(&self) -> Handle {
        self.hwnd
    }
    pub fn resize(&self, w: u32, h: u32) {
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        assert_ne!(unsafe { AdjustWindowRect(&mut rect, 0x00cf0000, 0) }, 0);
        assert_ne!(
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    ptr::null_mut(),
                    0,
                    0,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    0x16,
                )
            },
            0
        );
    }
    pub fn size(&self) -> (u32, u32) {
        if unsafe { IsIconic(self.hwnd) } != 0 {
            return (0, 0);
        }
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        assert_ne!(unsafe { GetClientRect(self.hwnd, &mut rect) }, 0);
        (
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        )
    }
    pub fn pump(&self) -> bool {
        let mut msg: Msg = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) } != 0 {
            if msg.message == 0x0012 {
                return false;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.name.as_ptr(), self.instance);
        }
    }
}
