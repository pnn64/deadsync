//! Kernel32 process synchronization for the updater helper.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
use std::ffi::c_void;

pub type HANDLE = *mut c_void;

// Foundation
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const WAIT_OBJECT_0: u32 = 0;

// System / Threading
pub const PROCESS_SYNCHRONIZE: u32 = 1048576;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn CloseHandle(hobject: HANDLE) -> i32;
    pub fn OpenProcess(dwdesiredaccess: u32, binherithandle: i32, dwprocessid: u32) -> HANDLE;
    pub fn WaitForSingleObject(hhandle: HANDLE, dwmilliseconds: u32) -> u32;
}
