//! NSScreen uses logical points and a bottom-left origin. Report physical
//! pixels with the desktop origin at the top of the first screen.
use super::*;

#[repr(C)]
struct Period {
    value: i64,
    scale: i32,
    flags: i32,
}
#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVDisplayLinkCreateWithCGDisplay(display: u32, link: *mut Id) -> i32;
    fn CVDisplayLinkGetNominalOutputVideoRefreshPeriod(link: Id) -> Period;
    fn CVDisplayLinkRelease(link: Id);
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: Id) -> isize;
    fn CFArrayGetValueAtIndex(array: Id, index: isize) -> Id;
    fn CFRelease(object: Id);
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCopyDisplayMode(display: u32) -> Id;
    fn CGDisplayModeGetRefreshRate(mode: Id) -> f64;
    fn CGDisplayModeRelease(mode: Id);
    fn CGDisplayCopyAllDisplayModes(display: u32, options: Id) -> Id;
    fn CGDisplayModeGetIODisplayModeID(mode: Id) -> i32;
    fn CGDisplayModeGetPixelWidth(mode: Id) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: Id) -> usize;
    fn CGDisplayBounds(display: u32) -> Rect;
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn CGDisplayPixelsHigh(display: u32) -> usize;
    fn CGDisplayModelNumber(display: u32) -> u32;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayCapture(display: u32) -> i32;
    fn CGDisplayRelease(display: u32) -> i32;
    fn CGDisplaySetDisplayMode(display: u32, mode: Id, options: Id) -> i32;
}

pub(super) unsafe fn number(screen: Id) -> u32 {
    static NUMBER: Key = Key::new("NSScreenNumber");
    unsafe {
        let dictionary = msg!(screen, "deviceDescription"; Id);
        let value = msg!(dictionary, "objectForKey:", Id => NUMBER.get(); Id);
        msg!(value, "unsignedIntValue"; u32)
    }
}
pub(super) unsafe fn find(id: u32) -> Id {
    unsafe {
        let screens = msg!(class!(NSScreen), "screens"; Id);
        for i in 0..msg!(screens, "count"; usize) {
            let s = msg!(screens, "objectAtIndex:", usize => i; Id);
            if number(s) == id {
                return s;
            }
        }
        msg!(class!(NSScreen), "mainScreen"; Id)
    }
}
pub(super) unsafe fn top() -> f64 {
    unsafe {
        let screens = msg!(class!(NSScreen), "screens"; Id);
        let first = msg!(screens, "firstObject"; Id);
        let r = rect(first, sel!("frame"));
        r.origin.y + r.size.height
    }
}

fn refresh(display: u32) -> u32 {
    unsafe {
        let mode = CGDisplayCopyDisplayMode(display);
        let mut hz = 0.;
        if !mode.is_null() {
            hz = CGDisplayModeGetRefreshRate(mode);
            CGDisplayModeRelease(mode);
        }
        if hz == 0. {
            let mut link = NIL;
            if CVDisplayLinkCreateWithCGDisplay(display, &mut link) == 0 {
                let period = CVDisplayLinkGetNominalOutputVideoRefreshPeriod(link);
                if period.value > 0 {
                    hz = period.scale as f64 / period.value as f64;
                }
                CVDisplayLinkRelease(link);
            }
        }
        (hz * 1000.).round() as u32
    }
}
fn modes(display: u32, mut visit: impl FnMut(Id, i32) -> bool) {
    unsafe {
        let array = CGDisplayCopyAllDisplayModes(display, NIL);
        if array.is_null() {
            return;
        }
        for i in 0..CFArrayGetCount(array) {
            let mode = CFArrayGetValueAtIndex(array, i);
            if visit(mode, CGDisplayModeGetIODisplayModeID(mode)) {
                break;
            }
        }
        CFRelease(array);
    }
}

pub(super) unsafe extern "C" fn outputs(_: usize, list: Id) {
    use std::io::Write;
    pool(|| unsafe {
        let screens = msg!(class!(NSScreen), "screens"; Id);
        for i in 0..msg!(screens, "count"; usize) {
            let screen = msg!(screens, "objectAtIndex:", usize => i; Id);
            let id = number(screen);
            let origin = CGDisplayBounds(id).origin;
            let scale = msg!(screen, "backingScaleFactor"; f64);
            let mut name = [0u8; 32];
            let _ = write!(&mut name[..], "Monitor #{}", CGDisplayModelNumber(id));
            let label = if msg!(screen, "respondsToSelector:", Sel => sel!("localizedName"); Bool)
                == flag(true)
            {
                msg!(msg!(screen, "localizedName"; Id), "UTF8String"; *const c_char)
            } else {
                null()
            };
            let rate = refresh(id);
            let pixels = |n: f64| (n * scale).round() as i32;
            dw_output(
                list.cast(),
                id.into(),
                name.as_ptr().cast(),
                label,
                pixels(origin.x),
                pixels(origin.y),
                pixels(CGDisplayPixelsWide(id) as f64),
                pixels(CGDisplayPixelsHigh(id) as f64),
                rate,
                scale,
                id == CGMainDisplayID(),
            );
            modes(id, |mode, mode_id| {
                let hz = CGDisplayModeGetRefreshRate(mode);
                // The original callback widened the signed IODisplayModeID directly.
                dw_video(
                    list.cast(),
                    mode_id as u64,
                    CGDisplayModeGetPixelWidth(mode) as u32,
                    CGDisplayModeGetPixelHeight(mode) as u32,
                    if hz > 0. {
                        (hz * 1000.).round() as u32
                    } else {
                        rate
                    },
                );
                false
            });
        }
    });
}

// The +1 previous mode belongs to the window until it exits exclusive
// mode, fails the transition or closes. Never capture without a restore mode.
pub(super) unsafe fn restore(w: Id) {
    unsafe {
        let state = data(w);
        let previous = (*state).previous;
        if previous.is_null() {
            return;
        }
        let id = (*state).captured;
        (*state).previous = NIL;
        CGDisplaySetDisplayMode(id, previous, NIL);
        CGDisplayModeRelease(previous);
        CGDisplayRelease(id);
    }
}
pub(super) unsafe fn set_mode(w: Id, kind: i32, id: u32, target: u32) {
    unsafe {
        restore(w);
        if kind != 0 && id != 0 && number(msg!(w, "screen"; Id)) != id {
            let origin = rect(find(id), sel!("frame")).origin;
            msg!(w, "setFrameOrigin:", Point => origin);
        }
        if kind == 2 {
            modes(id, |mode, candidate| {
                if candidate as u32 != target {
                    return false;
                }
                let prev = CGDisplayCopyDisplayMode(id);
                if !prev.is_null() {
                    if CGDisplayCapture(id) == 0 {
                        (*data(w)).previous = prev;
                        (*data(w)).captured = id;
                        if CGDisplaySetDisplayMode(id, mode, NIL) != 0 {
                            restore(w);
                        }
                    } else {
                        CGDisplayModeRelease(prev);
                    }
                }
                true
            });
        }
        (*data(w)).want_full = kind != 0;
        apply_full(w);
    }
}
