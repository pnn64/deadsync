//! Native Win32 window backend. Only the application thread dispatches events.

mod dpi;
mod event_loop;
mod keyboard;
mod monitor;
#[cfg(all(windows, target_pointer_width = "64", not(target_vendor = "win7")))]
mod refresh;
#[cfg(all(windows, target_pointer_width = "64", not(target_vendor = "win7")))]
pub use refresh::{RefreshSample, RefreshSampler};
mod taskbar;
mod window;

pub use event_loop::*;
pub use monitor::{MonitorHandle, VideoModeHandle};
pub use window::*;

macro_rules! os_error {
    ($name:ident) => {
        #[derive(Debug)]
        pub struct $name(std::io::Error);

        impl $name {
            fn last() -> Self {
                Self(std::io::Error::last_os_error())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }

        impl std::error::Error for $name {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
    };
}

os_error!(EventLoopError);
os_error!(OsError);
os_error!(NotSupportedError);

#[cfg(test)]
mod tests;
