//! Vulkan loader and presentation negotiation shared with the full scene
//! renderer, plus the standalone sprite renderer. No Cargo dependencies.
#![deny(unsafe_op_in_unsafe_fn)]
#[rustfmt::skip]
mod vk;
pub mod cadence;
mod context;
mod dispatch;
pub mod host_clock;
pub mod interop;
mod presentation;
mod renderer;
mod resources;
pub mod scanout;
pub use context::SurfaceTarget;
pub use dispatch::Library as VulkanLoader;
pub use presentation::{FeedbackBackend, FeedbackStatus, PresentationFeedback, TimeDomain};
pub use renderer::{
    Atlas, Config, DeferredReason, FrameOutcome, FrameReport, PresentMode, Renderer, Sprite,
};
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
            Self::Invalid(reason) => write!(f, "invalid preview request: {reason}"),
            Self::Vulkan { operation, code } => write!(f, "{operation} failed: VkResult {code}"),
        }
    }
}
impl std::error::Error for Error {}
#[inline]
pub(crate) fn check(code: i32, operation: &'static str) -> Result<()> {
    if code == vk::VK_SUCCESS {
        Ok(())
    } else {
        Err(Error::Vulkan { operation, code })
    }
}
