#![allow(dead_code, unused_imports)]
use std::hint::black_box;
use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, GdiFlush};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Threading::{CreateWaitableTimerExW, TIMER_ALL_ACCESS},
};

#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;

pub mod old {
    use windows_sys::Win32::{
        Devices::Communication::*,
        Foundation::*,
        Graphics::Gdi::*,
        Storage::FileSystem::*,
        System::{Console::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, Input::*, WindowsAndMessaging::*},
    };
    include!("probes.rs");
}
include!("modules.rs");

fn main() {
    let verify = std::env::args().nth(1).as_deref() == Some("verify");
    if verify {
        abi::verify();
    }
    macro_rules! case {
        ($name:ident, $n:expr $(, $arg:expr)*) => {{
            if verify {
                assert_eq!(old::$name($($arg),*), new::$name($($arg),*));
                println!("{} same code address = {}", stringify!($name),
                    std::ptr::eq(old::$name as *const (), new::$name as *const ()));
            } else {
                compare(stringify!($name), $n,
                    || { black_box(old::$name($($arg),*)); },
                    || { black_box(new::$name($($arg),*)); });
            }
        }};
    }
    case!(thread, 32768);
    case!(console, 4096);
    case!(key, 8192);
    case!(queue, 2048);
    case!(hit_test, 16384, black_box(23));
    case!(devices, 1024);
    case!(serial_error, 1024);
    case!(wait, 2048);
    let timer =
        unsafe { CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 0, TIMER_ALL_ACCESS) };
    assert!(!timer.is_null());
    assert_ne!(old::timer(timer), 0);
    case!(timer, 2048, timer);
    unsafe {
        CloseHandle(timer);
    }
    // A compatible memory DC starts with a 1x1 monochrome bitmap.
    let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    assert!(!dc.is_null());
    assert_ne!(old::blit(dc), 0);
    case!(blit, 1024, dc);
    unsafe {
        GdiFlush();
        DeleteDC(dc);
    }
}
