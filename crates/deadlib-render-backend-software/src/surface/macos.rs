//! Core Animation presentation. The compositor retains each frame's pixels
//! through a CGDataProvider; its release callback frees the allocation.

use super::{Result, pixel_count};
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGImageComponentInfo, CGImagePixelFormatInfo,
};
use objc2_foundation::{
    NSDictionary, NSKeyValueChangeKey, NSKeyValueChangeNewKey, NSKeyValueObservingOptions,
    NSNumber, NSObject, NSObjectNSKeyValueObserverRegistration, NSString, NSValue, ns_string,
};
use objc2_quartz_core::{CALayer, CATransaction, kCAGravityTopLeft};
use std::{
    ffi::c_void,
    io,
    num::NonZeroU32,
    ptr::{self, NonNull},
    sync::Arc,
};

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "DeadSyncSoftwareLayerObserver"]
    #[ivars = Retained<CALayer>]
    struct LayerObserver;

    impl LayerObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(&self, key_path: Option<&NSString>, _object: Option<&AnyObject>, change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>, _context: *mut c_void) {
            let layer = self.ivars();
            let Some(value) = change.and_then(|c| c.objectForKey(unsafe { NSKeyValueChangeNewKey })) else { return; };
            if key_path == Some(ns_string!("contentsScale")) {
                layer.setContentsScale(value.downcast::<NSNumber>().unwrap().as_cgfloat());
            } else if key_path == Some(ns_string!("bounds")) {
                layer.setFrame(value.downcast::<NSValue>().unwrap().get_rect().unwrap());
            }
        }
    }
);

impl LayerObserver {
    fn new(layer: &CALayer) -> Retained<Self> {
        let this = Self::alloc().set_ivars(layer.retain());
        unsafe { msg_send![super(this), init] }
    }
}

pub(crate) struct Surface {
    layer: Retained<CALayer>,
    root: Retained<CALayer>,
    observer: Retained<LayerObserver>,
    color_space: CFRetained<CGColorSpace>,
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    _window: Arc<Window>,
    // AppKit views and observer registration stay on their originating thread.
    _main_thread: MainThreadMarker,
}

impl Surface {
    pub(crate) fn new(window: Arc<Window>) -> Result<Self> {
        let _main = MainThreadMarker::new()
            .ok_or_else(|| io::Error::other("software renderer requires the AppKit main thread"))?;
        let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("software renderer requires an AppKit window").into());
        };
        // SAFETY: AppKit's NSView is valid for the lifetime of the window and
        // accessed only from its main thread.
        let view: &NSObject = unsafe { handle.ns_view.cast().as_ref() };
        let root = unsafe {
            let _: () = msg_send![view, setWantsLayer: Bool::YES];
            let layer: Option<Retained<CALayer>> = msg_send![view, layer];
            layer.ok_or_else(|| io::Error::other("unable to create AppKit software layer"))?
        };
        let layer = CALayer::new();
        root.addSublayer(&layer);
        layer.setAnchorPoint(CGPoint::new(0.0, 0.0));
        layer.setGeometryFlipped(true);
        layer.setContentsGravity(unsafe { kCAGravityTopLeft });
        let observer = LayerObserver::new(&layer);
        // Mirror the root layer's bounds and backing scale instead of using
        // the auto-resizing mask, which does not propagate fractional bounds
        // correctly on recent macOS versions.
        unsafe {
            let options = NSKeyValueObservingOptions::New | NSKeyValueObservingOptions::Initial;
            root.addObserver_forKeyPath_options_context(
                &observer,
                ns_string!("contentsScale"),
                options,
                ptr::null_mut(),
            );
            root.addObserver_forKeyPath_options_context(
                &observer,
                ns_string!("bounds"),
                options,
                ptr::null_mut(),
            );
        }
        Ok(Self {
            layer,
            root,
            observer,
            color_space: CGColorSpace::new_device_rgb().unwrap(),
            width: 0,
            height: 0,
            pixels: Vec::new(),
            _window: window,
            _main_thread: _main,
        })
    }

    pub(crate) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        pixel_count(width.get(), height.get())?;
        self.width = width.get() as usize;
        self.height = height.get() as usize;
        Ok(())
    }

    pub(crate) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        // A previous CGImage may still be in use by the compositor. Never
        // mutate published pixels; ownership of each allocation moves into
        // its provider. The renderer will overwrite the entire slice.
        self.pixels = vec![0; self.width * self.height];
        Ok(&mut self.pixels)
    }

    pub(crate) fn present(&mut self) -> Result<()> {
        unsafe extern "C-unwind" fn release(
            _info: *mut c_void,
            data: NonNull<c_void>,
            bytes: usize,
        ) {
            // SAFETY: exactly the boxed slice transferred to the provider.
            let pixels = ptr::slice_from_raw_parts_mut(
                data.cast::<u32>().as_ptr(),
                bytes / size_of::<u32>(),
            );
            drop(unsafe { Box::from_raw(pixels) });
        }
        let bytes = self.pixels.len() * size_of::<u32>();
        let pixels =
            Box::into_raw(std::mem::take(&mut self.pixels).into_boxed_slice()).cast::<c_void>();
        let provider =
            unsafe { CGDataProvider::with_data(ptr::null_mut(), pixels, bytes, Some(release)) }
                .expect("unable to create software framebuffer data provider");
        let format = CGBitmapInfo(
            CGImageAlphaInfo::NoneSkipFirst.0
                | CGImageComponentInfo::Integer.0
                | CGImageByteOrderInfo::Order32Little.0
                | CGImagePixelFormatInfo::Packed.0,
        );
        let image = unsafe {
            CGImage::new(
                self.width,
                self.height,
                8,
                32,
                self.width * 4,
                Some(&self.color_space),
                format,
                Some(&provider),
                ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
        .ok_or_else(|| io::Error::other("unable to create software framebuffer image"))?;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        unsafe { self.layer.setContents(Some(image.as_ref())) };
        CATransaction::commit();
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: unregister before the observer or root layer is released.
        unsafe {
            self.root
                .removeObserver_forKeyPath(&self.observer, ns_string!("contentsScale"));
            self.root
                .removeObserver_forKeyPath(&self.observer, ns_string!("bounds"));
        }
        self.layer.removeFromSuperlayer();
    }
}
