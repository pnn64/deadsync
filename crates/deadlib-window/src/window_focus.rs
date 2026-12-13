//! Startup focus policy for unmanaged platform windows.

use crate::window::Window;

/// Give a newly shown window focus when no desktop window manager can do it.
///
/// Normal desktops retain control of focus. The fallback only acts on bare
/// X11, where no client owns `SubstructureRedirectMask` on the window's root.
#[must_use]
// The Unix implementation calls into X11 and cannot be `const`.
#[allow(clippy::missing_const_for_fn)]
pub fn focus_unmanaged_startup_window(window: &Window) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        window.focus_unmanaged()
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = window;
        false
    }
}
