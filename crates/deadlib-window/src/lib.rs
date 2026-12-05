//! Window ownership, display management, and application event delivery.
//!
//! Native input capture and timekeeping live in deadlib-platform. The window
//! backend is private, and framebuffer owners borrow valid OS handles through
//! the standard raw-window-handle contract.

mod backend;
pub mod display;
pub mod dpi;
pub mod event;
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
    pub use crate::backend::{MonitorHandle, VideoModeHandle};
}

pub mod window {
    pub use crate::backend::{BadIcon, Fullscreen, Icon, Window, WindowAttributes, WindowId};
}

pub use raw_window_handle;
