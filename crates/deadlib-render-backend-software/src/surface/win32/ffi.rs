//! GDI declarations for DIB presentation. The bitmap info pointer includes trailing channel masks.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
use std::ffi::c_void;

pub type HANDLE = *mut c_void;
pub type HBITMAP = HANDLE;
pub type HDC = HANDLE;
pub type HGDIOBJ = HANDLE;
pub type HWND = HANDLE;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}

// Graphics / Gdi
pub const BI_BITFIELDS: u32 = 3;
pub const DIB_RGB_COLORS: u32 = 0;
pub const SRCCOPY: u32 = 13369376;

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn BitBlt(
        hdc: HDC,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdcsrc: HDC,
        x1: i32,
        y1: i32,
        rop: u32,
    ) -> i32;
    pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
    pub fn CreateDIBSection(
        hdc: HDC,
        pbmi: *const c_void,
        usage: u32,
        ppvbits: *mut *mut c_void,
        hsection: HANDLE,
        offset: u32,
    ) -> HBITMAP;
    pub fn DeleteDC(hdc: HDC) -> i32;
    pub fn DeleteObject(ho: HGDIOBJ) -> i32;
    pub fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn GetDC(hwnd: HWND) -> HDC;
    pub fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    pub fn ValidateRect(hwnd: HWND, lprect: *const c_void) -> i32;
}
