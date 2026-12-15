//! AppKit application icon selection on the event-loop thread.
use crate::appkit::*;
use std::path::PathBuf;

/// Resolve candidates lazily and stop after the first image AppKit can read.
pub fn set_from_files(paths: impl IntoIterator<Item = PathBuf>) {
    assert!(
        unsafe { pthread_main_np() } == 1,
        "AppKit icon setup requires the main thread"
    );
    for path in paths {
        // SAFETY: the NSString copies the borrowed bytes. AppKit retains the
        // selected image independently of our two alloc/init references.
        unsafe {
            let app = msg!(class!(NSApplication), "sharedApplication"; Id);
            let name = string(&path.to_string_lossy());
            let image =
                msg!(msg!(class!(NSImage), "alloc"; Id), "initWithContentsOfFile:", Id => name; Id);
            objc_release(name);
            if !image.is_null() {
                msg!(app, "setApplicationIconImage:", Id => image);
                objc_release(image);
                break;
            }
        }
    }
}
