//! Run via macos.py. The command line selects timing or allocation
//! counting. Both implementations run on the same AppKit thread.
extern crate self as deadlib_window;
#[cfg(rust_heap)]
mod allocations;
pub mod appkit;
mod desktop;
mod new_folder;
mod new_icon;
mod old_folder;
mod old_icon;

#[derive(Debug)]
struct DialogError;
impl DialogError {
    fn new(_: impl Into<String>) -> Self {
        Self
    }
}

static mut PANEL: Id = NIL;
#[unsafe(no_mangle)]
unsafe extern "C" fn probe_panel() -> Id {
    unsafe { PANEL }
}
#[unsafe(no_mangle)]
#[inline(never)]
extern "C" fn probe_cancel(panel: Id) -> isize {
    black_box(panel);
    black_box(0)
}

fn platform(run: &Run) {
    let title = "Choose Songs folder";
    unsafe {
        PANEL = msg!(class!(NSOpenPanel), "openPanel"; Id);
        assert!(!PANEL.is_null());
    }
    run.compare(
        "panel_cancel",
        32,
        || assert!(old_folder::pick_folder(black_box(title)).unwrap().is_none()),
        || assert!(new_folder::pick_folder(black_box(title)).unwrap().is_none()),
    );
    unsafe {
        PANEL = NIL;
    }
    let missing = "/dev/null/deadlib-icon.png";
    run.compare(
        "icon_miss",
        32,
        || pool(|| old_icon::set_from_files([missing.into()])),
        || pool(|| new_icon::set_from_files([missing.into()])),
    );
}

mod drawable;
mod layer;
use appkit::*;
use std::ffi::{CStr, c_char, c_void};
use std::hint::black_box;

include!("layout.rs");

#[derive(Default, Debug, PartialEq)]
struct State {
    count: u64,
    hash: u64,
}
impl State {
    fn record(&mut self, values: &[i64]) {
        self.count += 1;
        for &v in values {
            self.hash = (self.hash ^ v as u64).wrapping_mul(0x100000001b3);
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn dw_event(p: *const State, event: i32, a: i64, b: i64, text: *const c_char) {
    unsafe {
        let s = &mut *p.cast_mut();
        s.record(&[event.into(), a, b]);
        if !text.is_null() {
            for &b in CStr::from_ptr(text).to_bytes() {
                s.record(&[b.into()]);
            }
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn dw_output(
    p: *mut State,
    id: u64,
    name: *const c_char,
    label: *const c_char,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    rate: u32,
    scale: f64,
    primary: bool,
) {
    unsafe {
        (*p).record(&[
            id as i64,
            x.into(),
            y.into(),
            w.into(),
            h.into(),
            rate.into(),
            scale.to_bits() as i64,
            primary.into(),
        ]);
        for s in [name, label] {
            if !s.is_null() {
                for &b in CStr::from_ptr(s).to_bytes() {
                    (*p).record(&[b.into()]);
                }
            }
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn dw_video(p: *mut State, id: u64, w: u32, h: u32, rate: u32) {
    unsafe {
        (*p).record(&[id as i64, w.into(), h.into(), rate.into()]);
    }
}

type Release = unsafe extern "C" fn(Id, *const c_void, usize);
type Logger = unsafe extern "C" fn(u32, usize, usize, usize, usize, u32);
unsafe extern "C" {
    static dw_appkit: Api;
    fn dw_wake();
    fn deadlib_cgl_create(view: Id, high_dpi: bool, owned: *mut Id) -> Id;
    fn deadlib_cgl_swap(ctx: Id);
    fn deadlib_cgl_interval(ctx: Id, n: i32);
    fn deadlib_cgl_update(ctx: Id);
    fn deadlib_cgl_destroy(ctx: Id, view: Id);
    fn deadlib_layer_create(view: Id, out: *mut Id) -> i32;
    fn deadlib_layer_present(
        state: Id,
        w: usize,
        h: usize,
        pixels: *const c_void,
        bytes: usize,
        release: Release,
    ) -> i32;
    fn deadlib_layer_destroy(state: Id);
    fn CGImageGetDataProvider(image: Id) -> Id;
    fn CGDataProviderCopyData(provider: Id) -> Id;
    fn CFDataGetLength(data: Id) -> isize;
    fn CFDataGetBytePtr(data: Id) -> *const u8;
    fn CFRelease(data: Id);
    fn proc_pid_rusage(pid: i32, flavor: i32, out: *mut u64) -> i32;
    static mut malloc_logger: Option<Logger>;
}

fn cycles() -> u64 {
    // rusage_info_v4. ri_cycles is at byte 256 in the 296-byte record.
    let mut info = [0u64; 37];
    assert_eq!(
        unsafe { proc_pid_rusage(std::process::id() as i32, 4, info.as_mut_ptr()) },
        0
    );
    info[32]
}

#[derive(Default, Clone, Copy)]
struct Counts {
    calls: usize,
    bytes: usize,
    reallocs: usize,
    growth: usize,
    unknown: usize,
}
static mut COUNTS: Counts = Counts {
    calls: 0,
    bytes: 0,
    reallocs: 0,
    growth: 0,
    unknown: 0,
};
static mut ACTIVE: bool = false;
static mut SIZES: [(usize, usize); 32768] = [(0, 0); 32768];
// Only installed in this standalone probe. No allocation inside the hook.
// Keep requested sizes for reallocations originating within the batch.
unsafe extern "C" fn log_heap(
    kind: u32,
    _zone: usize,
    a: usize,
    b: usize,
    result: usize,
    _skip: u32,
) {
    unsafe {
        if pthread_main_np() != 1 || !ACTIVE || kind & 2 == 0 || result == 0 {
            return;
        }
        let slot = |p: usize| (p >> 4) & 32767;
        let n = if kind & 4 == 0 { a } else { b };
        if kind & 4 != 0 && a != 0 {
            COUNTS.reallocs += 1;
            let (p, before) = SIZES[slot(a)];
            if p == a {
                COUNTS.growth += n.saturating_sub(before);
            } else {
                COUNTS.unknown += 1;
            }
        } else {
            COUNTS.calls += 1;
            COUNTS.bytes += n;
        }
        SIZES[slot(result)] = (result, n);
    }
}
fn count(n: usize, f: &mut dyn FnMut()) -> Counts {
    unsafe {
        (&raw mut SIZES).write_bytes(0, 1);
        COUNTS = Counts::default();
        ACTIVE = true;
        for _ in 0..n {
            f();
        }
        ACTIVE = false;
        COUNTS
    }
}
fn batch(n: usize, f: &mut dyn FnMut()) -> u64 {
    let start = cycles();
    for _ in 0..n {
        f();
    }
    cycles() - start
}
struct Run {
    heap: bool,
    pairs: usize,
}
impl Run {
    fn compare(&self, name: &str, n: usize, mut old: impl FnMut(), mut new: impl FnMut()) {
        for _ in 0..n.min(24) {
            old();
            new();
        }
        #[cfg(rust_heap)]
        {
            allocations::measure(name, "old", n, &mut old);
            allocations::measure(name, "new", n, &mut new);
        }
        #[cfg(not(rust_heap))]
        if self.heap {
            for i in 0..self.pairs {
                let mut runs = [("old", &mut old as &mut dyn FnMut()), ("new", &mut new)];
                if i % 2 == 1 {
                    runs.reverse();
                }
                for (side, f) in runs {
                    let c = count(n, f);
                    println!(
                        "{name},{i},{side},{n},{},{},{},{},{}",
                        c.calls, c.bytes, c.reallocs, c.growth, c.unknown
                    );
                }
            }
        } else {
            for i in 0..self.pairs {
                let (a, b);
                if i % 2 == 0 {
                    a = batch(n, &mut old);
                    b = batch(n, &mut new);
                } else {
                    b = batch(n, &mut new);
                    a = batch(n, &mut old);
                }
                println!("{name},{i},{n},{a},{b}");
            }
        }
    }
}

unsafe fn create(api: &Api, server: usize, state: *mut State) -> Handles {
    let o = Options {
        title: c"DeadSync probe".as_ptr(),
        x: 120,
        y: 84,
        width: 320,
        height: 240,
        positioned: true,
        resizable: true,
        visible: false,
        transparent: false,
        low_dpi: false,
        icon: std::ptr::null(),
        icon_width: 0,
        icon_height: 0,
        monitor: 0,
        mode: 0,
        fullscreen: 0,
    };
    let mut h = Handles::default();
    assert!(unsafe { (api.create)(server, state.cast(), &o, &mut h) });
    h
}
unsafe fn key(w: Id, kind: usize, code: u16, chars: Id, mods: usize, repeat: bool) -> Id {
    unsafe {
        let num = msg!(w, "windowNumber"; isize);
        msg!(class!(NSEvent), "keyEventWithType:location:modifierFlags:timestamp:windowNumber:context:characters:charactersIgnoringModifiers:isARepeat:keyCode:",
        usize => kind, Point => Point::default(), usize => mods, f64 => 1., isize => num, Id => NIL, Id => chars, Id => chars, Bool => flag(repeat), u16 => code; Id)
    }
}
unsafe fn events(
    run: &Run,
    old: &Api,
    new: &Api,
    a: &Handles,
    b: &Handles,
    sa: *mut State,
    sb: *mut State,
) {
    unsafe {
        let (wa, wb) = (a.owner as Id, b.owner as Id);
        *sa = State::default();
        *sb = State::default();
        for (kind, code, text, mods, repeat) in [
            (10, 0, "a", 0, false),
            (10, 0, "a", 0, true),
            (11, 0, "a", 0, false),
            (10, 51, "x", 0, false),
            (10, 117, "x", 0, false),
            (10, 1, "ß", 1 << 20, false),
            (10, 0, "\u{f718}", 0, false),
            (10, 0, "\u{f71b}", 0, false),
            (12, 56, "", 2, false),
            (12, 56, "", 0, false),
        ] {
            let text = string(text);
            for w in [wa, wb] {
                let e = key(w, kind, code, text, mods, repeat);
                msg!(w, "sendEvent:", Id => e);
            }
            objc_release(text);
            assert_eq!(*sa, *sb);
        }
        for (op, x, y) in [
            (MOVE, 80, 100),
            (RESIZE, 513, 257),
            (RESIZE, 96, 72),
            (RESIZE, 320, 240),
            (CURSOR, 0, 0),
            (CURSOR, 1, 0),
            (TRANSPARENT, 1, 0),
            (TRANSPARENT, 0, 0),
        ] {
            (old.command)(a.owner, op, x, y, 0);
            (new.command)(b.owner, op, x, y, 0);
            assert_eq!(*sa, *sb, "window command {op}");
        }
        for w in [wa, wb] {
            assert!(msg!(w, "windowShouldClose:", Id => w; Bool) == flag(false));
            msg!(w, "windowDidMiniaturize:", Id => NIL);
            msg!(w, "windowDidDeminiaturize:", Id => NIL);
        }
        assert_eq!(*sa, *sb);
        assert!((*sa).count > 20);
        eprintln!("Matched keyboard and window event trace {:?}", *sa);
        let text = string("A");
        let ea = key(wa, 10, 0, text, 0, false);
        let eb = key(wb, 10, 0, text, 0, false);
        objc_release(text);
        run.compare(
            "key",
            4096,
            || msg!(wa, "sendEvent:", Id => ea),
            || msg!(wb, "sendEvent:", Id => eb),
        );
        run.compare(
            "geometry",
            256,
            || msg!(wa, "windowDidResize:", Id => NIL),
            || msg!(wb, "windowDidResize:", Id => NIL),
        );
        run.compare(
            "cursor",
            512,
            || {
                (old.command)(a.owner, CURSOR, 1, 0, 0);
            },
            || {
                (new.command)(b.owner, CURSOR, 1, 0, 0);
            },
        );
    }
}

unsafe extern "C" fn release(_: Id, _: *const c_void, _: usize) {}
unsafe fn pixels(view: Id, expected: &[u32]) {
    unsafe {
        let root = msg!(view, "layer"; Id);
        let child = msg!(msg!(root, "sublayers"; Id), "lastObject"; Id);
        let image = msg!(child, "contents"; Id);
        assert!(!image.is_null());
        let data = CGDataProviderCopyData(CGImageGetDataProvider(image));
        assert_eq!(CFDataGetLength(data) as usize, size_of_val(expected));
        assert!(
            std::slice::from_raw_parts(CFDataGetBytePtr(data).cast::<u32>(), expected.len())
                == expected
        );
        CFRelease(data);
        let r = Rect {
            origin: Point::default(),
            size: Size {
                width: 351.25,
                height: 123.75,
            },
        };
        msg!(root, "setBounds:", Rect => r);
        msg!(root, "setContentsScale:", f64 => 1.5);
        assert_eq!(rect(child, sel!("frame")).size, r.size);
        assert_eq!(msg!(child, "contentsScale"; f64), 1.5);
    }
}
unsafe fn layers(run: &Run, a: Id, b: Id) {
    unsafe {
        let mut old = NIL;
        assert_eq!(deadlib_layer_create(a, &mut old), 1);
        let new = layer::Layer::new(b).unwrap();
        // Immutable for the entire process, even if the compositor retains it.
        let data = Vec::leak(
            (0..854 * 480u32)
                .map(|x| x.wrapping_mul(0x1279) & 0xffffff)
                .collect::<Vec<_>>(),
        );
        for (w, h) in [(320, 240), (513, 257), (96, 72), (854, 480)] {
            let p = data.as_ptr().cast();
            let size = w * h * 4;
            let before = || {
                assert_eq!(deadlib_layer_present(old, w, h, p, size, release), 1);
            };
            let after = || {
                assert_eq!(new.present(w, h, p, size, release), 1);
            };
            before();
            after();
            pixels(a, &data[..w * h]);
            pixels(b, &data[..w * h]);
            if w == 320 || w == 854 {
                run.compare(&format!("present{w}"), 128, before, after);
            }
        }
        // Also include the unchanged Surface allocation and actual transfer
        // to the provider, across growth and shrinkage in each sequence.
        unsafe extern "C" fn free_pixels(_: Id, data: *const c_void, bytes: usize) {
            let ptr = std::ptr::slice_from_raw_parts_mut(data.cast_mut().cast::<u32>(), bytes / 4);
            drop(unsafe { Box::from_raw(ptr) });
        }
        let frames = |present: &mut dyn FnMut(usize, usize, *const c_void, usize) -> i32| {
            for (w, h) in [(96, 72), (320, 240), (513, 257), (854, 480)] {
                let pixels = Box::into_raw(vec![0u32; w * h].into_boxed_slice()).cast();
                assert_eq!(present(w, h, pixels, w * h * 4), 1);
            }
        };
        run.compare(
            "resize_frames",
            4,
            || frames(&mut |w, h, p, n| deadlib_layer_present(old, w, h, p, n, free_pixels)),
            || frames(&mut |w, h, p, n| new.present(w, h, p, n, free_pixels)),
        );
        deadlib_layer_destroy(old);
        drop(new);
        eprintln!("Matched CGImage data, fractional bounds and contents scale");
    }
}
unsafe fn gl(run: &Run, a: Id, b: Id) {
    unsafe {
        let mut view = NIL;
        let ctx = deadlib_cgl_create(a, true, &mut view);
        assert!(!ctx.is_null());
        let draw = drawable::Drawable::new(b, true).unwrap();
        let other = msg!(class!(NSOpenGLContext), "currentContext"; Id);
        assert!(!other.is_null() && other != ctx);
        // Use the same current context for both sides. A switch of GPU
        // context would obscure any difference between the two wrappers.
        run.compare(
            "interval",
            512,
            || deadlib_cgl_interval(other, 0),
            || draw.set_swap_interval(false),
        );
        run.compare(
            "update",
            128,
            || deadlib_cgl_update(other),
            || draw.update(),
        );
        run.compare(
            "swap",
            16,
            || deadlib_cgl_swap(other),
            || draw.swap_buffers(),
        );
        drop(draw);
        assert!(msg!(class!(NSOpenGLContext), "currentContext"; Id).is_null());
        deadlib_cgl_destroy(ctx, view);
        eprintln!("OpenGL context lifecycle passed");
    }
}
fn main() {
    let heap = !cfg!(rust_heap) && std::env::args().nth(1).as_deref() == Some("heap");
    let pairs = std::env::args()
        .nth(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(32);
    let run = Run { heap, pairs };
    unsafe {
        if heap {
            assert!((&raw const malloc_logger).read().is_none());
            malloc_logger = Some(log_heap);
            let sample = count(1, &mut || {
                let mut v = Vec::<u8>::with_capacity(256);
                black_box(&mut v).reserve_exact(1024);
                black_box(&v);
            });
            eprintln!(
                "calibration {} {} {} {} {}",
                sample.calls, sample.bytes, sample.reallocs, sample.growth, sample.unknown
            );
            assert_eq!(
                (
                    sample.calls,
                    sample.bytes,
                    sample.reallocs,
                    sample.growth,
                    sample.unknown
                ),
                (1, 256, 1, 768, 0)
            );
            println!("label,pair,side,n,calls,bytes,reallocs,growth,unknown");
        } else {
            if cfg!(rust_heap) {
                println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
            } else {
                assert!(cycles() > 0);
                println!("label,pair,n,old_cycles,new_cycles");
            }
        }
        let old = &dw_appkit;
        let new = &desktop::API;
        let server = (new.open)();
        assert_ne!(server, 0);
        pool(|| {
            platform(&run);
            let sa = &raw mut *Box::leak(Box::new(State::default()));
            let sb = &raw mut *Box::leak(Box::new(State::default()));
            (old.outputs)(server, sa.cast());
            (new.outputs)(server, sb.cast());
            assert_eq!(*sa, *sb);
            assert!((*sa).count > 0);
            eprintln!("Matched monitor and mode records {:?}", *sa);
            run.compare(
                "outputs",
                8,
                || (old.outputs)(server, sa.cast()),
                || (new.outputs)(server, sb.cast()),
            );
            let a = create(old, server, sa);
            let b = create(new, server, sb);
            events(&run, old, new, &a, &b, sa, sb);
            run.compare(
                "poll",
                128,
                || {
                    (old.pump)(server, -1, 0);
                },
                || {
                    (new.pump)(server, -1, 0);
                },
            );
            run.compare(
                "wake_poll",
                32,
                || {
                    dw_wake();
                    (old.pump)(server, -1, 0);
                },
                || {
                    desktop::wake();
                    (new.pump)(server, -1, 0);
                },
            );
            layers(&run, a.window as Id, b.window as Id);
            gl(&run, a.window as Id, b.window as Id);
            (old.destroy)(a.owner);
            (new.destroy)(b.owner);
            drop(Box::from_raw(sa));
            drop(Box::from_raw(sb));
        });
        (new.close)(server);
        if heap {
            malloc_logger = None;
        }
    }
}
