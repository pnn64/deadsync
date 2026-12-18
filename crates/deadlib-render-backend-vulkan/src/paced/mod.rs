//! Native Vulkan renderer with the independently validated pacing and resource policy.
mod adapter;
mod assets;
mod backend;
mod clear;
mod completion;
mod context;
mod descriptors;
#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
mod live_tests;
mod memory;
mod offscreen;
mod pipelines;
mod queue;
mod resources;
mod retire;
mod scene;
mod screenshot;
mod swapchain;
mod textures;
pub use assets::{Texture, TextureLookup};
pub use backend::State;
