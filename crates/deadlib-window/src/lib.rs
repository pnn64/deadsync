//! Window ownership, display management, and application event delivery.
//!
//! Native input capture and timekeeping live in deadlib-platform. The window
//! backend is private, and framebuffer owners borrow valid OS handles through
//! the native handle types in this crate.

mod backend;
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub use deadlib_platform::appkit;
pub mod display;
pub mod dpi;
pub mod event;
pub mod raw_window_handle;
#[cfg(all(unix, not(target_os = "macos")))]
#[doc(hidden)]
pub mod unix;
#[cfg(windows)]
mod win32;
pub mod window_focus;

pub mod application {
    pub use crate::event::ApplicationHandler;
}

pub mod event_loop {
    pub use crate::backend::{
        ActiveEventLoop, EventLoop, EventLoopBuilder, EventLoopClosed, EventLoopProxy,
    };
    pub use crate::event::ControlFlow;
}

pub mod error {
    pub use crate::backend::{EventLoopError, NotSupportedError, OsError};
}

pub mod monitor {
    #[cfg(any(
        all(windows, target_pointer_width = "64", not(target_vendor = "win7")),
        not(windows)
    ))]
    pub use crate::backend::{RefreshSample, RefreshSampler};
    #[cfg(not(windows))]
    pub use crate::backend::{
        PRESENTATION_FLAG_FIXED_RATE, PRESENTATION_FLAG_HW_CLOCK, PRESENTATION_FLAG_HW_COMPLETION,
        PRESENTATION_FLAG_VARIABLE_RATE, PRESENTATION_FLAG_VSYNC, PRESENTATION_FLAG_ZERO_COPY,
        PresentationFeedback,
    };
    pub use crate::backend::{MonitorHandle, VideoModeHandle};
}

pub mod window {
    pub use crate::backend::{BadIcon, Fullscreen, Icon, Window, WindowAttributes, WindowId};
}
