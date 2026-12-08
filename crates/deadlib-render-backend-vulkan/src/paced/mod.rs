//! Native Vulkan renderer with the independently validated pacing and resource policy.
mod adapter;
mod assets;
mod backend;
mod clear;
mod completion;
mod context;
mod descriptors;
#[cfg(test)]
mod live_tests;
mod memory;
mod offscreen;
mod pipelines;
mod queue;
mod resources;
mod retire;
mod scene;
mod swapchain;
mod textures;
pub use assets::{Texture, TextureLookup};
pub use backend::State;
