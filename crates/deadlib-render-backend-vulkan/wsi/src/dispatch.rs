#[cfg(any(test, feature = "standalone"))]
use crate::vk::*;
use crate::{Error, Result};
use std::ffi::{CStr, c_char, c_void};

pub type GetInstanceProcAddr =
    unsafe extern "system" fn(*mut c_void, *const c_char) -> *const c_void;

/// Keeps the system loader and its function addresses live until drop.
pub struct Library(*mut c_void);

// SAFETY: LoadLibrary/dlopen handles are process-wide. The immutable handle
// is used only for symbol lookup and closed once, by its final owner.
// Vulkan device/queue synchronization remains the caller's responsibility.
unsafe impl Send for Library {}
unsafe impl Sync for Library {}

#[cfg(windows)]
mod os {
    use super::*;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }
    pub(super) fn open() -> *mut c_void {
        // System Vulkan loader; no import library or third-party wrapper.
        const DLL: [u16; 13] = [118, 117, 108, 107, 97, 110, 45, 49, 46, 100, 108, 108, 0];
        unsafe { LoadLibraryW(DLL.as_ptr()) }
    }
    pub(super) fn symbol(handle: *mut c_void, name: &CStr) -> *const c_void {
        unsafe { GetProcAddress(handle, name.as_ptr()) }
    }
    pub(super) fn close(handle: *mut c_void) {
        unsafe {
            FreeLibrary(handle);
        }
    }
}

#[cfg(unix)]
mod os {
    use super::*;
    #[cfg_attr(all(target_os = "linux", not(target_env = "musl")), link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *const c_void;
        fn dlclose(handle: *mut c_void) -> i32;
    }
    pub(super) fn open() -> *mut c_void {
        #[cfg(target_os = "macos")]
        let names = [c"libvulkan.1.dylib", c"libvulkan.dylib"];
        #[cfg(not(target_os = "macos"))]
        let names = [c"libvulkan.so.1", c"libvulkan.so"];
        for name in names {
            let handle = unsafe { dlopen(name.as_ptr(), 1) };
            if !handle.is_null() {
                return handle;
            }
        }
        std::ptr::null_mut()
    }
    pub(super) fn symbol(handle: *mut c_void, name: &CStr) -> *const c_void {
        unsafe { dlsym(handle, name.as_ptr()) }
    }
    pub(super) fn close(handle: *mut c_void) {
        unsafe {
            dlclose(handle);
        }
    }
}

impl Library {
    pub fn open() -> Result<Self> {
        let handle = os::open();
        if handle.is_null() {
            Err(Error::Unavailable("Vulkan system loader"))
        } else {
            Ok(Self(handle))
        }
    }
    pub(crate) fn symbol(&self, name: &CStr) -> *const c_void {
        os::symbol(self.0, name)
    }
    /// Only call the returned function and addresses it resolves while this
    /// library and the corresponding Vulkan objects are alive.
    pub fn get_instance_proc_addr(&self) -> Result<GetInstanceProcAddr> {
        unsafe {
            function(
                self.symbol(c"vkGetInstanceProcAddr"),
                "vkGetInstanceProcAddr",
            )
        }
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        os::close(self.0)
    }
}

// Only called for an exact PFN_ typedef generated from the same Vulkan
// registry as the named symbol. A null address never becomes a Rust fn.
pub(crate) unsafe fn function<F: Copy>(address: *const c_void, name: &'static str) -> Result<F> {
    const {
        assert!(size_of::<F>() == size_of::<*const c_void>());
    }
    if address.is_null() {
        Err(Error::Unavailable(name))
    } else {
        Ok(unsafe { std::mem::transmute_copy(&address) })
    }
}

#[cfg(any(test, feature = "standalone"))]
macro_rules! dispatch {
    ($table:ident { $($name:ident : $ty:ty),* $(,)? })=>{
        #[allow(non_snake_case)]
        pub(crate) struct $table { $(pub(crate) $name: $ty,)* }
        impl $table {
            pub(crate) unsafe fn load(mut get:impl FnMut(&CStr)->*const c_void)->Result<Self>{
                Ok(Self{
                    $($name:unsafe{
                        let name=CStr::from_bytes_with_nul_unchecked(concat!(stringify!($name),"\0").as_bytes());
                        function(get(name),stringify!($name))?
                    },)*
                })
            }
        }
    }
}

#[cfg(any(test, feature = "standalone"))]
dispatch! { GlobalFns {
    vkCreateInstance: PFN_vkCreateInstance,
    vkEnumerateInstanceExtensionProperties: PFN_vkEnumerateInstanceExtensionProperties,
    vkEnumerateInstanceLayerProperties: PFN_vkEnumerateInstanceLayerProperties,
} }

#[cfg(any(test, feature = "standalone"))]
dispatch! { InstanceFns {
    vkDestroyInstance: PFN_vkDestroyInstance,
    vkDestroySurfaceKHR: PFN_vkDestroySurfaceKHR,
    vkEnumeratePhysicalDevices: PFN_vkEnumeratePhysicalDevices,
    vkGetPhysicalDeviceProperties: PFN_vkGetPhysicalDeviceProperties,
    vkGetPhysicalDeviceQueueFamilyProperties: PFN_vkGetPhysicalDeviceQueueFamilyProperties,
    vkGetPhysicalDeviceMemoryProperties: PFN_vkGetPhysicalDeviceMemoryProperties,
    vkGetPhysicalDeviceSurfaceSupportKHR: PFN_vkGetPhysicalDeviceSurfaceSupportKHR,
    vkGetPhysicalDeviceSurfaceCapabilitiesKHR: PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR,
    vkGetPhysicalDeviceSurfaceFormatsKHR: PFN_vkGetPhysicalDeviceSurfaceFormatsKHR,
    vkGetPhysicalDeviceSurfacePresentModesKHR: PFN_vkGetPhysicalDeviceSurfacePresentModesKHR,
    vkEnumerateDeviceExtensionProperties: PFN_vkEnumerateDeviceExtensionProperties,
    vkGetPhysicalDeviceFormatProperties: PFN_vkGetPhysicalDeviceFormatProperties,
    vkCreateDevice: PFN_vkCreateDevice,
    vkGetDeviceProcAddr: PFN_vkGetDeviceProcAddr,
} }

#[cfg(any(test, feature = "standalone"))]
dispatch! { DeviceFns {
    vkDestroyDevice: PFN_vkDestroyDevice,
    vkGetDeviceQueue: PFN_vkGetDeviceQueue,
    vkDeviceWaitIdle: PFN_vkDeviceWaitIdle,
    vkQueueSubmit: PFN_vkQueueSubmit,
    vkQueuePresentKHR: PFN_vkQueuePresentKHR,
    vkCreateSwapchainKHR: PFN_vkCreateSwapchainKHR,
    vkDestroySwapchainKHR: PFN_vkDestroySwapchainKHR,
    vkGetSwapchainImagesKHR: PFN_vkGetSwapchainImagesKHR,
    vkAcquireNextImageKHR: PFN_vkAcquireNextImageKHR,
    vkCreateImageView: PFN_vkCreateImageView,
    vkDestroyImageView: PFN_vkDestroyImageView,
    vkCreateRenderPass: PFN_vkCreateRenderPass,
    vkDestroyRenderPass: PFN_vkDestroyRenderPass,
    vkCreateFramebuffer: PFN_vkCreateFramebuffer,
    vkDestroyFramebuffer: PFN_vkDestroyFramebuffer,
    vkCreateShaderModule: PFN_vkCreateShaderModule,
    vkDestroyShaderModule: PFN_vkDestroyShaderModule,
    vkCreatePipelineLayout: PFN_vkCreatePipelineLayout,
    vkDestroyPipelineLayout: PFN_vkDestroyPipelineLayout,
    vkCreateGraphicsPipelines: PFN_vkCreateGraphicsPipelines,
    vkDestroyPipeline: PFN_vkDestroyPipeline,
    vkCreateDescriptorSetLayout: PFN_vkCreateDescriptorSetLayout,
    vkDestroyDescriptorSetLayout: PFN_vkDestroyDescriptorSetLayout,
    vkCreateDescriptorPool: PFN_vkCreateDescriptorPool,
    vkDestroyDescriptorPool: PFN_vkDestroyDescriptorPool,
    vkAllocateDescriptorSets: PFN_vkAllocateDescriptorSets,
    vkUpdateDescriptorSets: PFN_vkUpdateDescriptorSets,
    vkCreateSampler: PFN_vkCreateSampler,
    vkDestroySampler: PFN_vkDestroySampler,
    vkCreateBuffer: PFN_vkCreateBuffer,
    vkDestroyBuffer: PFN_vkDestroyBuffer,
    vkGetBufferMemoryRequirements: PFN_vkGetBufferMemoryRequirements,
    vkAllocateMemory: PFN_vkAllocateMemory,
    vkFreeMemory: PFN_vkFreeMemory,
    vkBindBufferMemory: PFN_vkBindBufferMemory,
    vkMapMemory: PFN_vkMapMemory,
    vkUnmapMemory: PFN_vkUnmapMemory,
    vkFlushMappedMemoryRanges: PFN_vkFlushMappedMemoryRanges,
    vkInvalidateMappedMemoryRanges: PFN_vkInvalidateMappedMemoryRanges,
    vkCreateImage: PFN_vkCreateImage,
    vkDestroyImage: PFN_vkDestroyImage,
    vkGetImageMemoryRequirements: PFN_vkGetImageMemoryRequirements,
    vkBindImageMemory: PFN_vkBindImageMemory,
    vkCreateCommandPool: PFN_vkCreateCommandPool,
    vkDestroyCommandPool: PFN_vkDestroyCommandPool,
    vkAllocateCommandBuffers: PFN_vkAllocateCommandBuffers,
    vkBeginCommandBuffer: PFN_vkBeginCommandBuffer,
    vkEndCommandBuffer: PFN_vkEndCommandBuffer,
    vkCmdBeginRenderPass: PFN_vkCmdBeginRenderPass,
    vkCmdEndRenderPass: PFN_vkCmdEndRenderPass,
    vkCmdBindPipeline: PFN_vkCmdBindPipeline,
    vkCmdBindDescriptorSets: PFN_vkCmdBindDescriptorSets,
    vkCmdBindVertexBuffers: PFN_vkCmdBindVertexBuffers,
    vkCmdDrawIndirect: PFN_vkCmdDrawIndirect,
    vkCmdPipelineBarrier: PFN_vkCmdPipelineBarrier,
    vkCmdCopyBufferToImage: PFN_vkCmdCopyBufferToImage,
    vkCmdCopyImageToBuffer: PFN_vkCmdCopyImageToBuffer,
    vkCreateFence: PFN_vkCreateFence,
    vkDestroyFence: PFN_vkDestroyFence,
    vkGetFenceStatus: PFN_vkGetFenceStatus,
    vkWaitForFences: PFN_vkWaitForFences,
    vkResetFences: PFN_vkResetFences,
    vkCreateSemaphore: PFN_vkCreateSemaphore,
    vkDestroySemaphore: PFN_vkDestroySemaphore,
    vkCreateQueryPool: PFN_vkCreateQueryPool,
    vkDestroyQueryPool: PFN_vkDestroyQueryPool,
    vkCmdResetQueryPool: PFN_vkCmdResetQueryPool,
    vkCmdWriteTimestamp: PFN_vkCmdWriteTimestamp,
    vkGetQueryPoolResults: PFN_vkGetQueryPoolResults,
} }
