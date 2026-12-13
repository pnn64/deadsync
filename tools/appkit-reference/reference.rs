#![allow(deprecated)]
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSOpenGLCPSwapInterval, NSOpenGLContext};
use objc2_quartz_core::{CALayer, CATransaction};
#[unsafe(no_mangle)]
pub extern "C" fn old_swap(context: &NSOpenGLContext) {
    autoreleasepool(|_| context.flushBuffer());
}
#[unsafe(no_mangle)]
pub extern "C" fn old_update(context: &NSOpenGLContext) {
    context.update(unsafe { objc2::MainThreadMarker::new_unchecked() });
}
#[unsafe(no_mangle)]
pub extern "C" fn old_interval(context: &NSOpenGLContext, interval: i32) {
    autoreleasepool(|_| unsafe {
        let _: () = objc2::msg_send![context, setValues: &interval as *const i32, forParameter: NSOpenGLCPSwapInterval];
    });
}
#[unsafe(no_mangle)]
pub extern "C" fn old_publish(layer: &CALayer, image: &AnyObject) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    unsafe { layer.setContents(Some(image)) };
    CATransaction::commit();
}
unsafe extern "C" {
    fn panel(title: *const u8, len: usize) -> isize;
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn old_panel(ptr: *const u8, len: usize) -> isize {
    let title = unsafe { std::slice::from_raw_parts(ptr, len) };
    dispatch2::run_on_main(|_| autoreleasepool(|_| unsafe { panel(title.as_ptr(), title.len()) }))
}
