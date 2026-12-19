//! System Vulkan loader for the game renderer.
//! The optional standalone feature adds the sprite benchmark and clock tools.
#![deny(unsafe_op_in_unsafe_fn)]
#[cfg(any(test, feature = "standalone"))]
#[rustfmt::skip]
mod vk;
#[cfg(any(test, feature = "standalone"))]
pub mod cadence;
#[cfg(any(test, feature = "standalone"))]
mod context;
mod dispatch;
#[cfg(any(test, feature = "standalone"))]
pub mod host_clock;
#[cfg(any(test, feature = "standalone"))]
mod presentation;
#[cfg(any(test, feature = "standalone"))]
mod renderer;
#[cfg(any(test, feature = "standalone"))]
mod resources;
#[cfg(any(test, feature = "standalone"))]
pub mod scanout;
#[cfg(any(test, feature = "standalone"))]
pub use context::SurfaceTarget;
pub use dispatch::{GetInstanceProcAddr, Library as VulkanLoader};
#[cfg(any(test, feature = "standalone"))]
pub use presentation::{FeedbackBackend, FeedbackStatus, PresentationFeedback, TimeDomain};
#[cfg(any(test, feature = "standalone"))]
pub use renderer::{
    Atlas, Config, DeferredReason, FrameOutcome, FrameReport, PresentMode, Renderer, Sprite,
};
#[cfg(any(test, feature = "standalone"))]
pub use scanout::{CalibrationOutcome, DisplayClockCalibration, DisplayStage};

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Unavailable(&'static str),
    Invalid(&'static str),
    Vulkan { operation: &'static str, code: i32 },
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(name) => write!(f, "required Vulkan capability unavailable: {name}"),
            Self::Invalid(reason) => write!(f, "invalid Vulkan request: {reason}"),
            Self::Vulkan { operation, code } => write!(f, "{operation} failed: VkResult {code}"),
        }
    }
}
impl std::error::Error for Error {}
#[cfg(any(test, feature = "standalone"))]
#[inline]
pub(crate) fn check(code: i32, operation: &'static str) -> Result<()> {
    if code == vk::VK_SUCCESS {
        Ok(())
    } else {
        Err(Error::Vulkan { operation, code })
    }
}
