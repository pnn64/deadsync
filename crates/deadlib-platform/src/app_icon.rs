//! AppKit application icon selection on the event-loop thread.
use std::path::PathBuf;

unsafe extern "C" {
    fn pthread_main_np() -> i32;
    fn deadlib_set_app_icon(path: *const u8, length: usize) -> bool;
}

/// Resolve candidates lazily and stop after the first image AppKit can read.
pub fn set_from_files(paths: impl IntoIterator<Item = PathBuf>) {
    // SAFETY: pthread_main_np has no preconditions.
    assert!(
        unsafe { pthread_main_np() } == 1,
        "AppKit icon setup requires the main thread"
    );
    for path in paths {
        let path = path.to_string_lossy();
        // SAFETY: AppKit copies the UTF-8 bytes synchronously on the main thread.
        if unsafe { deadlib_set_app_icon(path.as_ptr(), path.len()) } {
            break;
        }
    }
}
