//! An observer mirrors fractional bounds and contents scale. The surface
//! owns the observer and both layers until the observations are removed.
use deadlib_window::appkit::*;
use std::ffi::c_void;
use std::ptr::null;
use std::sync::OnceLock;

type Release = unsafe extern "C" fn(Id, *const c_void, usize);
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> Id;
    fn CGColorSpaceRelease(space: Id);
    fn CGDataProviderCreateWithData(
        info: Id,
        data: *const c_void,
        bytes: usize,
        release: Release,
    ) -> Id;
    fn CGDataProviderRelease(provider: Id);
    fn CGImageCreate(
        w: usize,
        h: usize,
        bpc: usize,
        bpp: usize,
        stride: usize,
        space: Id,
        format: u32,
        provider: Id,
        decode: *const f64,
        interpolate: bool,
        intent: i32,
    ) -> Id;
    fn CGImageRelease(image: Id);
}
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    static kCAGravityTopLeft: Id;
    static NSKeyValueChangeNewKey: Id;
}

static SCALE: Key = Key::new("contentsScale");
static BOUNDS: Key = Key::new("bounds");
static OBSERVER: OnceLock<Class> = OnceLock::new();

unsafe extern "C" fn observe(observer: Id, _: Sel, _key: Id, _object: Id, change: Id, context: Id) {
    // SAFETY: addObserver installs only the two contexts below and provides
    // initial values synchronously, after the child layer has been stored.
    unsafe {
        let value = msg!(change, "objectForKey:", Id => NSKeyValueChangeNewKey; Id);
        if value.is_null() {
            return;
        }
        let layer = *OBSERVER.get().unwrap().data::<Id>(observer);
        if context == SCALE.get() {
            let scale = msg!(value, "doubleValue"; f64);
            msg!(layer, "setContentsScale:", f64 => scale);
        } else if context == BOUNDS.get() {
            let frame = rect(value, sel!("rectValue"));
            msg!(layer, "setFrame:", Rect => frame);
        }
    }
}

type SetContents = unsafe extern "C" fn(Id, Sel, Id);
type SetFlag = unsafe extern "C" fn(Id, Sel, Bool);

pub(super) struct Layer {
    root: Id,
    child: Id,
    space: Id,
    observer: Id,
    // The transaction class and the private child are fixed for the
    // surface's lifetime. Only the root is subject to KVO subclassing.
    begin: Action,
    disable: (Sel, SetFlag),
    commit: Action,
    contents: (Sel, SetContents),
}
impl Layer {
    pub(super) unsafe fn new(view: Id) -> Option<Self> {
        // SAFETY: the caller keeps the NSView alive and enforces main-thread
        // ownership. The observer stores only a borrowed child pointer.
        unsafe {
            msg!(view, "setWantsLayer:", Bool => flag(true));
            let root = msg!(view, "layer"; Id);
            if root.is_null() {
                return None;
            }
            let space = CGColorSpaceCreateDeviceRGB();
            assert!(
                !space.is_null(),
                "unable to create software RGB color space"
            );
            let class = OBSERVER.get_or_init(|| {
                Class::register::<Id>(
                    class!(NSObject),
                    c"DeadlibSoftwareLayerObserver",
                    None,
                    &[Method(
                        sel!("observeValueForKeyPath:ofObject:change:context:"),
                        observe as _,
                        c"v@:@@@^v",
                    )],
                )
            });
            let observer = msg!(class.id, "new"; Id);
            let child = msg!(class!(CALayer), "new"; Id);
            *class.data::<Id>(observer) = child;
            objc_retain(root);
            msg!(root, "addSublayer:", Id => child);
            msg!(child, "setAnchorPoint:", Point => Point::default());
            msg!(child, "setGeometryFlipped:", Bool => flag(true));
            msg!(child, "setContentsGravity:", Id => kCAGravityTopLeft);
            for key in [SCALE.get(), BOUNDS.get()] {
                // NSKeyValueObservingOptionNew | NSKeyValueObservingOptionInitial
                msg!(root, "addObserver:forKeyPath:options:context:", Id => observer, Id => key, usize => 5, Id => key);
            }
            // methodForSelector: also sends a message to CATransaction
            // before we invoke the IMP, ensuring class initialization.
            let transaction = class!(CATransaction);
            let disable = sel!("setDisableActions:");
            let set_flag = msg!(transaction, "methodForSelector:", Sel => disable; *const c_void);
            let contents = sel!("setContents:");
            let set = msg!(child, "methodForSelector:", Sel => contents; *const c_void);
            assert!(!set.is_null() && !set_flag.is_null());
            Some(Self {
                root,
                child,
                space,
                observer,
                begin: Action::resolve(transaction, sel!("begin")),
                disable: (
                    disable,
                    std::mem::transmute::<*const c_void, SetFlag>(set_flag),
                ),
                contents: (
                    contents,
                    std::mem::transmute::<*const c_void, SetContents>(set),
                ),
                commit: Action::resolve(transaction, sel!("commit")),
            })
        }
    }

    pub(super) unsafe fn present(
        &self,
        width: usize,
        height: usize,
        pixels: *const c_void,
        bytes: usize,
        release: Release,
    ) -> i32 {
        // SAFETY: ownership of pixels transfers only on provider creation.
        // The layer retains the image, whose provider eventually runs release.
        unsafe {
            let data = CGDataProviderCreateWithData(NIL, pixels, bytes, release);
            if data.is_null() {
                return -1;
            }
            // kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst
            let image = CGImageCreate(
                width,
                height,
                8,
                32,
                width * 4,
                self.space,
                0x2006,
                data,
                null(),
                false,
                0,
            );
            CGDataProviderRelease(data);
            if !image.is_null() {
                let transaction = class!(CATransaction);
                self.begin.call(transaction);
                (self.disable.1)(transaction, self.disable.0, flag(true));
                (self.contents.1)(self.child, self.contents.0, image);
                self.commit.call(transaction);
                CGImageRelease(image);
            }
            i32::from(!image.is_null())
        }
    }
}
impl Drop for Layer {
    fn drop(&mut self) {
        // SAFETY: no callbacks can reach the child after both removals.
        unsafe {
            for key in [SCALE.get(), BOUNDS.get()] {
                msg!(self.root, "removeObserver:forKeyPath:", Id => self.observer, Id => key);
            }
            msg!(self.child, "removeFromSuperlayer");
            objc_release(self.observer);
            CGColorSpaceRelease(self.space);
            objc_release(self.child);
            objc_release(self.root);
        }
    }
}
