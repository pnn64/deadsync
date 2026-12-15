//! Methods installed on our NSWindow, NSView and application delegate.
//! AppKit can reenter any of these during a message send. Never hold
//! mutable references to instance storage across such calls.
use super::*;

#[cfg(target_arch = "x86_64")]
const BOOL0: &CStr = c"c@:";
#[cfg(target_arch = "x86_64")]
const BOOL1: &CStr = c"c@:@";
#[cfg(target_arch = "aarch64")]
const BOOL0: &CStr = c"B@:";
#[cfg(target_arch = "aarch64")]
const BOOL1: &CStr = c"B@:@";

pub(super) fn window() -> Id {
    WINDOW
        .get_or_init(|| unsafe {
            Class::register::<WindowData>(
                class!(NSWindow),
                c"DeadlibWindow",
                Some(c"NSWindowDelegate"),
                &[
                    Method(sel!("windowDidResize:"), geometry_changed as _, c"v@:@"),
                    Method(sel!("windowDidMove:"), geometry_changed as _, c"v@:@"),
                    Method(
                        sel!("windowDidChangeScreen:"),
                        geometry_changed as _,
                        c"v@:@",
                    ),
                    Method(
                        sel!("windowDidChangeBackingProperties:"),
                        geometry_changed as _,
                        c"v@:@",
                    ),
                    Method(sel!("windowDidBecomeKey:"), focus as _, c"v@:@"),
                    Method(sel!("windowDidResignKey:"), focus as _, c"v@:@"),
                    Method(sel!("windowDidMiniaturize:"), minimize as _, c"v@:@"),
                    Method(sel!("windowDidDeminiaturize:"), minimize as _, c"v@:@"),
                    Method(
                        sel!("windowDidChangeOcclusionState:"),
                        occlusion as _,
                        c"v@:@",
                    ),
                    Method(sel!("windowShouldClose:"), should_close as _, BOOL1),
                    Method(sel!("sendEvent:"), send_event as _, c"v@:@"),
                    Method(
                        sel!("windowWillEnterFullScreen:"),
                        will_change as _,
                        c"v@:@",
                    ),
                    Method(sel!("windowWillExitFullScreen:"), will_change as _, c"v@:@"),
                    Method(sel!("windowDidEnterFullScreen:"), did_change as _, c"v@:@"),
                    Method(sel!("windowDidExitFullScreen:"), did_change as _, c"v@:@"),
                    Method(
                        sel!("windowDidFailToEnterFullScreen:"),
                        failed as _,
                        c"v@:@",
                    ),
                    Method(sel!("windowDidFailToExitFullScreen:"), failed as _, c"v@:@"),
                ],
            )
        })
        .id
}
pub(super) fn view() -> Id {
    static VIEW: OnceLock<Class> = OnceLock::new();
    VIEW.get_or_init(|| unsafe {
        Class::register::<()>(
            class!(NSView),
            c"DeadlibView",
            None,
            &[
                Method(sel!("acceptsFirstResponder"), accepts as _, BOOL0),
                Method(
                    sel!("drawRect:"),
                    draw as _,
                    c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}",
                ),
            ],
        )
    })
    .id
}
pub(super) fn delegate() -> Id {
    static DELEGATE: OnceLock<Class> = OnceLock::new();
    DELEGATE
        .get_or_init(|| unsafe {
            Class::register::<()>(
                class!(NSObject),
                c"DeadlibApplicationDelegate",
                Some(c"NSApplicationDelegate"),
                &[
                    Method(sel!("applicationShouldTerminate:"), terminate as _, c"Q@:@"),
                    Method(
                        sel!("applicationDidChangeScreenParameters:"),
                        screens_changed as _,
                        c"v@:@",
                    ),
                ],
            )
        })
        .id
}
unsafe extern "C" fn accepts(_: Id, _: Sel) -> Bool {
    flag(true)
}
unsafe extern "C" fn draw(view: Id, _: Sel, _: Rect) {
    unsafe {
        let w = msg!(view, "window"; Id);
        if !w.is_null() && msg!(w, "isKindOfClass:", Id => window(); Bool) == flag(true) {
            emit(w, REDRAW, 0, 0, null());
        }
    }
}
unsafe extern "C" fn geometry_changed(w: Id, _: Sel, _: Id) {
    unsafe { geometry(w) }
}
unsafe extern "C" fn focus(w: Id, selector: Sel, _: Id) {
    unsafe {
        update_cursor(w);
        emit(
            w,
            FOCUS,
            (selector == sel!("windowDidBecomeKey:")).into(),
            0,
            null(),
        );
    }
}
unsafe extern "C" fn minimize(w: Id, selector: Sel, _: Id) {
    unsafe {
        emit(
            w,
            MINIMIZED,
            (selector == sel!("windowDidMiniaturize:")).into(),
            0,
            null(),
        );
    }
}
unsafe extern "C" fn occlusion(w: Id, _: Sel, _: Id) {
    unsafe {
        let hidden = msg!(w, "occlusionState"; usize) & 2 == 0;
        emit(w, OCCLUDED, hidden.into(), 0, null());
    }
}
unsafe extern "C" fn should_close(w: Id, _: Sel, _: Id) -> Bool {
    unsafe {
        emit(w, CLOSE, 0, 0, null());
    }
    flag(false)
}

#[repr(C)]
struct Super {
    receiver: Id,
    superclass: Id,
}
unsafe extern "C" {
    fn objc_msgSendSuper(receiver: *mut Super, selector: Sel, event: Id);
}
unsafe extern "C" fn send_event(w: Id, selector: Sel, event: Id) {
    unsafe {
        let kind = msg!(event, "type"; usize);
        match kind {
            10 | 11 => {
                let down = kind == 10;
                let mut key = msg!(event, "keyCode"; u16);
                let chars = msg!(event, "characters"; Id);
                let first = if msg!(chars, "length"; usize) > 0 {
                    msg!(chars, "characterAtIndex:", usize => 0; u16)
                } else {
                    0
                };
                if (0xf718..=0xf71b).contains(&first) {
                    key = 128 + (first - 0xf718);
                }
                let text = if !down || first == 0 || (0xf700..=0xf8ff).contains(&first) {
                    null()
                } else if msg!(event, "modifierFlags"; usize) & ((1 << 20) | (1 << 18)) != 0 {
                    msg!(msg!(event, "charactersIgnoringModifiers"; Id), "UTF8String"; *const c_char)
                } else if key == 51 {
                    c"\x08".as_ptr()
                } else if key == 117 {
                    c"\x7f".as_ptr()
                } else {
                    msg!(chars, "UTF8String"; *const c_char)
                };
                let flags = if !down {
                    0
                } else if msg!(event, "isARepeat"; Bool) == flag(true) {
                    3
                } else {
                    1
                };
                emit(w, KEY, key.into(), flags, text);
            }
            12 => {
                // Device-specific bits distinguish the left and right modifiers.
                const MASK: [usize; 10] = [
                    0x10,
                    0x08,
                    0x02,
                    1 << 16,
                    0x20,
                    0x01,
                    0x04,
                    0x40,
                    0x2000,
                    1 << 23,
                ];
                let key = msg!(event, "keyCode"; u16);
                if let Some(mask) = MASK.get(key.wrapping_sub(54) as usize) {
                    let down = msg!(event, "modifierFlags"; usize) & mask != 0;
                    emit(w, KEY, key.into(), down.into(), null());
                }
            }
            _ => objc_msgSendSuper(
                &mut Super {
                    receiver: w,
                    superclass: class!(NSWindow),
                },
                selector,
                event,
            ),
        }
    }
}

unsafe extern "C" fn will_change(w: Id, selector: Sel, _: Id) {
    unsafe {
        let d = data(w);
        if !(*d).transition {
            (*d).want_full = selector == sel!("windowWillEnterFullScreen:");
        }
        (*d).transition = true;
    }
}
unsafe extern "C" fn did_change(w: Id, selector: Sel, _: Id) {
    unsafe {
        let full = selector == sel!("windowDidEnterFullScreen:");
        let d = data(w);
        (*d).transition = false;
        if (*d).want_full == full {
            if !full {
                display::restore(w);
            }
            emit(w, FULLSCREEN, full.into(), 0, null());
        }
        apply_full(w);
    }
}
unsafe extern "C" fn failed(w: Id, selector: Sel, _: Id) {
    unsafe {
        let full = selector == sel!("windowDidFailToExitFullScreen:");
        let d = data(w);
        (*d).transition = false;
        (*d).want_full = full;
        if !full {
            display::restore(w);
        }
        emit(w, FULLSCREEN, full.into(), 0, null());
    }
}

unsafe fn notify(app: Id, kind: i32) {
    unsafe {
        let windows = msg!(app, "windows"; Id);
        for i in 0..msg!(windows, "count"; usize) {
            let w = msg!(windows, "objectAtIndex:", usize => i; Id);
            if msg!(w, "isKindOfClass:", Id => window(); Bool) == flag(true) {
                emit(w, kind, 0, 0, null());
                if kind == OUTPUTS {
                    break;
                }
            }
        }
    }
}
unsafe extern "C" fn terminate(_: Id, _: Sel, app: Id) -> usize {
    unsafe {
        notify(app, CLOSE);
    }
    0 // NSTerminateCancel, application code handles CloseRequested.
}
unsafe extern "C" fn screens_changed(_: Id, _: Sel, _: Id) {
    unsafe {
        notify(NSApp, OUTPUTS);
    }
}
