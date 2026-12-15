//! Both display systems use the owner thread's wake descriptor and XKB
//! compose state. Renderer threads only borrow handles and query XCB.
use super::{Api, Handles, MonitorHandle, Options, State, dw_event, dw_output, dw_video};
use crate::unix::Library;
use std::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
    sync::OnceLock,
};

pub(super) mod wayland;
pub(super) mod x11;
type Ptr = *mut c_void;
type Name = *const c_char;
type List = *mut Vec<MonitorHandle>;

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}
#[repr(C)]
struct Timespec {
    seconds: i64,
    nanos: i64,
}
#[cfg(target_os = "freebsd")]
type Count = u32;
#[cfg(not(target_os = "freebsd"))]
type Count = usize;
unsafe extern "C" {
    fn ppoll(fds: *mut PollFd, count: Count, timeout: *const Timespec, mask: *const c_void) -> i32;
    fn getenv(key: Name) -> Name;
}

const INPUT: i16 = 1;
const OUTPUT: i16 = 4;
const FAILURE: i16 = 8 | 16;
fn poll(display: i32, wake: i32, events: i16, ns: i64) -> std::io::Result<(i16, i32)> {
    let mut fds = [
        PollFd {
            fd: display,
            events,
            revents: 0,
        },
        PollFd {
            fd: wake,
            events: INPUT,
            revents: 0,
        },
    ];
    let time = Timespec {
        seconds: ns / 1_000_000_000,
        nanos: ns % 1_000_000_000,
    };
    // SAFETY: ppoll consumes two records and an optional relative timeout.
    if unsafe {
        ppoll(
            fds.as_mut_ptr(),
            2,
            if ns < 0 { null() } else { &time },
            null(),
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok((fds[0].revents, i32::from(fds[1].revents & INPUT)))
}

struct Keyboard {
    context: unsafe extern "C" fn(u32) -> Ptr,
    drop_context: unsafe extern "C" fn(Ptr),
    state: unsafe extern "C" fn(Ptr) -> Ptr,
    drop_state: unsafe extern "C" fn(Ptr),
    mask: unsafe extern "C" fn(Ptr, u32, u32, u32, u32, u32, u32) -> u32,
    utf8: unsafe extern "C" fn(u32, *mut c_char, usize) -> i32,
    symbol: unsafe extern "C" fn(Ptr, u32) -> u32,
    repeats: unsafe extern "C" fn(Ptr, u32) -> i32,
    keymap: unsafe extern "C" fn(Ptr, Name, u32, u32) -> Ptr,
    drop_keymap: unsafe extern "C" fn(Ptr),
    table: unsafe extern "C" fn(Ptr, Name, u32) -> Ptr,
    drop_table: unsafe extern "C" fn(Ptr),
    compose: unsafe extern "C" fn(Ptr, u32) -> Ptr,
    drop_compose: unsafe extern "C" fn(Ptr),
    feed: unsafe extern "C" fn(Ptr, u32) -> u32,
    status: unsafe extern "C" fn(Ptr) -> u32,
    text: unsafe extern "C" fn(Ptr, *mut c_char, usize) -> i32,
    reset: unsafe extern "C" fn(Ptr),
}
impl Keyboard {
    fn load() -> Option<&'static Self> {
        static API: OnceLock<Option<Keyboard>> = OnceLock::new();
        // SAFETY: signatures match the xkbcommon and compose APIs.
        API.get_or_init(|| unsafe {
            let l = Library::open(c"libxkbcommon.so.0")?;
            Some(Self {
                context: l.get(c"xkb_context_new")?,
                drop_context: l.get(c"xkb_context_unref")?,
                state: l.get(c"xkb_state_new")?,
                drop_state: l.get(c"xkb_state_unref")?,
                mask: l.get(c"xkb_state_update_mask")?,
                utf8: l.get(c"xkb_keysym_to_utf8")?,
                symbol: l.get(c"xkb_state_key_get_one_sym")?,
                repeats: l.get(c"xkb_keymap_key_repeats")?,
                keymap: l.get(c"xkb_keymap_new_from_string")?,
                drop_keymap: l.get(c"xkb_keymap_unref")?,
                table: l.get(c"xkb_compose_table_new_from_locale")?,
                drop_table: l.get(c"xkb_compose_table_unref")?,
                compose: l.get(c"xkb_compose_state_new")?,
                drop_compose: l.get(c"xkb_compose_state_unref")?,
                feed: l.get(c"xkb_compose_state_feed")?,
                status: l.get(c"xkb_compose_state_get_status")?,
                text: l.get(c"xkb_compose_state_get_utf8")?,
                reset: l.get(c"xkb_compose_state_reset")?,
            })
        })
        .as_ref()
    }
    unsafe fn new_compose(&self, ctx: Ptr) -> Ptr {
        unsafe {
            let locale = [c"LC_ALL", c"LC_CTYPE", c"LANG"]
                .into_iter()
                .map(|k| getenv(k.as_ptr()))
                .find(|&v| !v.is_null() && *v != 0)
                .unwrap_or(c"C".as_ptr());
            let table = (self.table)(ctx, locale, 0);
            if table.is_null() {
                return null_mut();
            }
            let state = (self.compose)(table, 0);
            (self.drop_table)(table);
            state
        }
    }

    // Only the first press feeds compose. Use the layout keysym on both
    // edges, including printable characters in Control shortcuts.
    unsafe fn emit(&self, rust: *const State, compose: Ptr, sym: u32, key: u32, flags: i64) {
        unsafe {
            let status = if !compose.is_null() && flags == 1 {
                (self.feed)(compose, sym);
                (self.status)(compose)
            } else {
                0
            };
            let mut short = [0 as c_char; 64];
            let mut long = Vec::new();
            let mut text = short.as_mut_ptr();
            if status == 2 {
                let n = (self.text)(compose, text, short.len());
                if n >= short.len() as i32 {
                    let len = n as usize + 1;
                    if long.try_reserve_exact(len).is_ok() {
                        long.resize(len, 0);
                        text = long.as_mut_ptr();
                        (self.text)(compose, text, len);
                    } else {
                        text = null_mut();
                    }
                }
            } else if status == 0 {
                (self.utf8)(sym, text, short.len());
            }
            if matches!(status, 2 | 3) {
                (self.reset)(compose);
            }
            dw_event(
                rust,
                7,
                key.into(),
                flags,
                if text.is_null() || *text == 0 {
                    null()
                } else {
                    text
                },
            );
        }
    }
}

// Matches the narrow AppKit callback ABI in native.h.
const CLOSE: i32 = 0;
const SIZE: i32 = 1;
const FOCUS: i32 = 2;
const OCCLUDED: i32 = 3;
const REDRAW: i32 = 4;
const POSITION: i32 = 5;
const SCALE: i32 = 6;
const SCREEN: i32 = 8;
const MINIMIZED: i32 = 9;
const OUTPUTS: i32 = 10;
const FULLSCREEN: i32 = 11;

const RESIZE: i32 = 0;
const MOVE: i32 = 1;
const MINIMIZE: i32 = 2;
const VISIBLE: i32 = 3;
const TRANSPARENT: i32 = 4;
const CURSOR: i32 = 5;
const MODE: i32 = 6;
const FOCUS_BARE: i32 = 7;
