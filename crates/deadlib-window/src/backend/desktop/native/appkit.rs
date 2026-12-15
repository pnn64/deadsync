//! AppKit calls back into registered Rust methods. Callbacks publish owned
//! events only. The application sees them after sendEvent: has returned.
use super::{
    Api, CLOSE, CURSOR, FOCUS, FULLSCREEN, Handles, KEY, MINIMIZE, MINIMIZED, MODE, MOVE, OCCLUDED,
    OUTPUTS, Options, POSITION, REDRAW, RESIZE, SCALE, SCREEN, SIZE, State, TRANSPARENT, VISIBLE,
    dw_event, dw_output, dw_video,
};
use crate::appkit::*;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::null;
use std::sync::OnceLock;
mod callbacks;
mod display;

pub(super) static API: Api = Api {
    open,
    close,
    outputs: display::outputs,
    create,
    destroy,
    command,
    pump,
};

unsafe extern "C" {
    static NSApp: Id;
    static NSDefaultRunLoopMode: Id;
    fn objc_sync_enter(object: Id) -> i32;
    fn objc_sync_exit(object: Id) -> i32;
}

// Stored inline in the zero-initialized NSWindow allocation. All fields
// except state belong to the main thread. Detach must synchronize with
// event publication when the final renderer handle drops on a worker.
#[derive(Clone, Copy)]
#[repr(C)]
struct WindowData {
    state: *const State,
    previous: Id,
    captured: u32,
    last_size: Size,
    low_dpi: bool,
    hide_cursor: bool,
    cursor_hidden: bool,
    transition: bool,
    want_full: bool,
}
static WINDOW: OnceLock<Class> = OnceLock::new();
#[inline]
unsafe fn data(w: Id) -> *mut WindowData {
    unsafe { WINDOW.get().unwrap().data(w) }
}
#[inline]
unsafe fn emit(w: Id, kind: i32, a: i64, b: i64, text: *const c_char) {
    unsafe {
        objc_sync_enter(w);
        let state = (*data(w)).state;
        if !state.is_null() {
            dw_event(state, kind, a, b, text);
        }
        objc_sync_exit(w);
    }
}
unsafe fn scale(w: Id) -> f64 {
    unsafe {
        if (*data(w)).low_dpi {
            1.
        } else {
            msg!(w, "backingScaleFactor"; f64)
        }
    }
}
unsafe fn geometry(w: Id) {
    unsafe {
        let factor = scale(w);
        let screen = display::number(msg!(w, "screen"; Id));
        let frame = rect(w, sel!("frame"));
        let x = frame.origin.x * factor;
        let y = (display::top() - (frame.origin.y + frame.size.height)) * factor;
        let view = msg!(w, "contentView"; Id);
        let size = rect(view, sel!("bounds")).size;
        let pixels = Size {
            width: (size.width * factor).round(),
            height: (size.height * factor).round(),
        };
        // One lock for the complete batch. No AppKit calls while held.
        objc_sync_enter(w);
        let d = data(w);
        let state = (*d).state;
        if !state.is_null() {
            dw_event(state, SCREEN, screen.into(), 0, null());
            dw_event(state, SCALE, (factor * 120.).round() as i64, 0, null());
            dw_event(state, POSITION, x.round() as i64, y.round() as i64, null());
            if pixels != (*d).last_size {
                (*d).last_size = pixels;
                dw_event(
                    state,
                    SIZE,
                    pixels.width as i64,
                    pixels.height as i64,
                    null(),
                );
                dw_event(state, REDRAW, 0, 0, null());
            }
        }
        objc_sync_exit(w);
    }
}
unsafe fn update_cursor(w: Id) {
    unsafe {
        let d = data(w);
        let hide = (*d).hide_cursor && msg!(w, "isKeyWindow"; Bool) == flag(true);
        if hide != (*d).cursor_hidden {
            (*d).cursor_hidden = hide;
            if hide {
                msg!(class!(NSCursor), "hide");
            } else {
                msg!(class!(NSCursor), "unhide");
            }
        }
    }
}
unsafe fn apply_full(w: Id) {
    unsafe {
        let d = data(w);
        if !(*d).transition && (*d).want_full != (msg!(w, "styleMask"; usize) & (1 << 14) != 0) {
            (*d).transition = true;
            msg!(w, "toggleFullScreen:", Id => NIL);
        }
    }
}
unsafe fn menu(app: Id) {
    unsafe {
        let bar = msg!(class!(NSMenu), "new"; Id);
        let item = msg!(class!(NSMenuItem), "new"; Id);
        let menu = msg!(class!(NSMenu), "new"; Id);
        msg!(bar, "addItem:", Id => item);
        let add = |name: &str, action: Sel, key: &str| {
            let title = string(name);
            let shortcut = string(key);
            msg!(menu, "addItemWithTitle:action:keyEquivalent:", Id => title, Sel => action, Id => shortcut; Id);
            objc_release(shortcut);
            objc_release(title);
        };
        add("Hide Deadsync", sel!("hide:"), "h");
        let separator = msg!(class!(NSMenuItem), "separatorItem"; Id);
        msg!(menu, "addItem:", Id => separator);
        add("Quit Deadsync", sel!("terminate:"), "q");
        msg!(item, "setSubmenu:", Id => menu);
        msg!(app, "setMainMenu:", Id => bar);
        objc_release(menu);
        objc_release(item);
        objc_release(bar);
    }
}
unsafe extern "C" fn open() -> usize {
    pool(|| unsafe {
        let app = msg!(class!(NSApplication), "sharedApplication"; Id);
        msg!(app, "setActivationPolicy:", isize => 0; Bool);
        let delegate = msg!(callbacks::delegate(), "new"; Id);
        msg!(app, "setDelegate:", Id => delegate);
        if msg!(app, "mainMenu"; Id).is_null() {
            menu(app);
        }
        msg!(app, "finishLaunching");
        msg!(app, "activateIgnoringOtherApps:", Bool => flag(true));
        delegate as usize
    })
}

// Transfer the existing +1 reference to the callback. dispatch_async_f
// takes the object directly, without allocating a captured block.
unsafe fn on_main(object: Id, callback: unsafe extern "C" fn(Id)) {
    unsafe {
        if pthread_main_np() == 1 {
            callback(object);
        } else {
            dispatch_async_f(main_queue(), object, callback);
        }
    }
}
unsafe extern "C" fn close(ptr: usize) {
    unsafe extern "C" fn finish(delegate: Id) {
        unsafe {
            if msg!(NSApp, "delegate"; Id) == delegate {
                msg!(NSApp, "setDelegate:", Id => NIL);
            }
            objc_release(delegate);
        }
    }
    unsafe {
        on_main(ptr as Id, finish);
    }
}
unsafe extern "C" fn command(ptr: usize, cmd: i32, a: i64, b: i64, c: i64) -> bool {
    let w = ptr as Id;
    pool(|| unsafe {
        match cmd {
            RESIZE => {
                let factor = scale(w);
                let size = Size {
                    width: a as f64 / factor,
                    height: b as f64 / factor,
                };
                msg!(w, "setContentSize:", Size => size);
                geometry(w);
            }
            MOVE => {
                let factor = scale(w);
                let point = Point {
                    x: a as f64 / factor,
                    y: display::top() - b as f64 / factor,
                };
                msg!(w, "setFrameTopLeftPoint:", Point => point);
                geometry(w);
            }
            MINIMIZE if a != 0 => msg!(w, "miniaturize:", Id => NIL),
            MINIMIZE => msg!(w, "deminiaturize:", Id => NIL),
            VISIBLE if a != 0 => msg!(w, "makeKeyAndOrderFront:", Id => NIL),
            VISIBLE => msg!(w, "orderOut:", Id => NIL),
            TRANSPARENT => {
                msg!(w, "setOpaque:", Bool => flag(a==0));
                let color = if a != 0 {
                    msg!(class!(NSColor), "clearColor"; Id)
                } else {
                    msg!(class!(NSColor), "windowBackgroundColor"; Id)
                };
                msg!(w, "setBackgroundColor:", Id => color);
            }
            CURSOR => {
                (*data(w)).hide_cursor = a == 0;
                update_cursor(w);
            }
            MODE => display::set_mode(w, a as i32, b as u32, c as u32),
            _ => {}
        }
    });
    false
}

unsafe extern "C" fn create(
    _: usize,
    state: *const c_void,
    options: *const Options,
    out: *mut Handles,
) -> bool {
    pool(|| unsafe {
        let o = &*options;
        let screen = display::find(o.monitor as u32);
        let scale = if o.low_dpi {
            1.
        } else {
            msg!(screen, "backingScaleFactor"; f64)
        };
        if scale <= 0. {
            return false;
        }
        let frame = Rect {
            origin: Point::default(),
            size: Size {
                width: o.width as f64 / scale,
                height: o.height as f64 / scale,
            },
        };
        // Titled, closable and miniaturizable, with optional resizing.
        let style = 7 | ((o.resizable as usize) << 3);
        let allocated = msg!(callbacks::window(), "alloc"; Id);
        let w = msg!(allocated, "initWithContentRect:styleMask:backing:defer:screen:",
            Rect => frame, usize => style, usize => 2, Bool => flag(false), Id => screen; Id);
        if w.is_null() {
            return false;
        }
        msg!(w, "setReleasedWhenClosed:", Bool => flag(false));
        (*data(w)).low_dpi = o.low_dpi;
        let title = msg!(class!(NSString), "stringWithUTF8String:", *const c_char => o.title; Id);
        msg!(w, "setTitle:", Id => title);
        msg!(w, "setCollectionBehavior:", usize => 1 << 7);
        let view = msg!(msg!(callbacks::view(), "alloc"; Id), "initWithFrame:", Rect => frame; Id);
        if view.is_null() {
            objc_release(w);
            return false;
        }
        msg!(view, "setWantsBestResolutionOpenGLSurface:", Bool => flag(!o.low_dpi));
        msg!(w, "setContentView:", Id => view);
        msg!(w, "makeFirstResponder:", Id => view; Bool);
        objc_release(view); // now retained by the window
        (*data(w)).state = state.cast();
        msg!(w, "setDelegate:", Id => w);
        let owner = w as usize;
        if o.positioned {
            command(owner, MOVE, o.x.into(), o.y.into(), 0);
        } else {
            msg!(w, "center");
        }
        if o.transparent {
            command(owner, TRANSPARENT, 1, 0, 0);
        }
        if o.visible {
            msg!(w, "makeKeyAndOrderFront:", Id => NIL);
        }
        if o.fullscreen != 0 {
            command(
                owner,
                MODE,
                o.fullscreen.into(),
                o.monitor as i64,
                o.mode as i64,
            );
        }
        geometry(w);
        *out = Handles {
            owner,
            window: view as usize,
            ..Handles::default()
        };
        true
    })
}
unsafe extern "C" fn destroy(ptr: usize) {
    unsafe extern "C" fn finish(w: Id) {
        unsafe {
            pool(|| {
                msg!(w, "setDelegate:", Id => NIL);
                (*data(w)).hide_cursor = false;
                update_cursor(w);
                display::restore(w);
                msg!(w, "close");
            });
            objc_release(w);
        }
    }
    unsafe {
        let w = ptr as Id;
        objc_sync_enter(w);
        (*data(w)).state = null();
        objc_sync_exit(w);
        on_main(w, finish);
    }
}
pub(crate) unsafe fn wake() {
    pool(|| unsafe {
        let event = msg!(class!(NSEvent), "otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:",
            usize => 15, Point => Point::default(), usize => 0, f64 => 0.,
            isize => 0, Id => NIL, i16 => 0, isize => 0, isize => 0; Id);
        msg!(NSApp, "postEvent:atStart:", Id => event, Bool => flag(false));
    })
}
unsafe extern "C" fn pump(_: usize, _: i32, ns: i64) -> i32 {
    pool(|| unsafe {
        // The nonblocking deadline is immutable and shared across pumps.
        // Reuse it when draining a burst of events as well as on idle polls.
        static PAST: OnceLock<usize> = OnceLock::new();
        let past = *PAST
            .get_or_init(|| objc_retain(msg!(class!(NSDate), "distantPast"; Id)) as usize)
            as Id;
        let mut until = match ns {
            ..0 => msg!(class!(NSDate), "distantFuture"; Id),
            0 => past,
            _ => msg!(class!(NSDate), "dateWithTimeIntervalSinceNow:", f64 => ns as f64 / 1e9; Id),
        };
        loop {
            let event = msg!(NSApp, "nextEventMatchingMask:untilDate:inMode:dequeue:",
                usize => usize::MAX, Id => until, Id => NSDefaultRunLoopMode, Bool => flag(true); Id);
            if event.is_null() {
                break;
            }
            msg!(NSApp, "sendEvent:", Id => event);
            until = past;
        }
        msg!(NSApp, "updateWindows");
    });
    0
}
