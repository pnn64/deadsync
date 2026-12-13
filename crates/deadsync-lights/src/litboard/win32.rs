//! Serial line state and timeouts from winbase.h.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
use std::ffi::c_void;

pub type HANDLE = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct COMMTIMEOUTS {
    pub ReadIntervalTimeout: u32,
    pub ReadTotalTimeoutMultiplier: u32,
    pub ReadTotalTimeoutConstant: u32,
    pub WriteTotalTimeoutMultiplier: u32,
    pub WriteTotalTimeoutConstant: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DCB {
    pub DCBlength: u32,
    pub BaudRate: u32,
    pub _bitfield: u32,
    pub wReserved: u16,
    pub XonLim: u16,
    pub XoffLim: u16,
    pub ByteSize: u8,
    pub Parity: u8,
    pub StopBits: u8,
    pub XonChar: i8,
    pub XoffChar: i8,
    pub ErrorChar: i8,
    pub EofChar: i8,
    pub EvtChar: i8,
    pub wReserved1: u16,
}

// Devices / Communication
pub const NOPARITY: u8 = 0;
pub const ONESTOPBIT: u8 = 0;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetCommState(hfile: HANDLE, lpdcb: *mut DCB) -> i32;
    pub fn SetCommState(hfile: HANDLE, lpdcb: *const DCB) -> i32;
    pub fn SetCommTimeouts(hfile: HANDLE, lpcommtimeouts: *const COMMTIMEOUTS) -> i32;
}
