//! Native Vulkan renderer. The paced implementation owns the device,
//! queue, swapchain and all GPU resources.

#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
mod api;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
mod native_surface;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
mod paced;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
mod vertex_input;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
mod vk;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
pub use paced::{State, Texture, TextureLookup};

#[cfg(all(test, not(target_pointer_width = "32"), not(target_vendor = "win7")))]
#[path = "../../../tests/support/allocations.rs"]
#[allow(dead_code)]
mod perf;
