//! Scene dispatch over the same system loader as the standalone renderer.
//! Function tables are resolved once per owner, never during a draw.
use crate::vk::{self, *};
use deadlib_render_backend_vulkan_preview::VulkanLoader;
use std::{
    ffi::{CStr, c_char, c_void},
    ptr,
};

#[rustfmt::skip]
#[path="api/calls.rs"]
mod calls;

pub(crate) struct Entry {
    _library: VulkanLoader,
    resolve: unsafe extern "system" fn(*mut c_void, *const c_char) -> *const c_void,
    fns: GlobalFns,
}
pub(crate) struct Instance {
    handle: vk::Instance,
    fns: InstanceFns,
}
pub(crate) struct Device {
    handle: vk::Device,
    fns: DeviceFns,
}
pub(crate) struct Timeline {
    handle: vk::Device,
    fns: TimelineFns,
    pub core: bool,
}
pub(crate) struct DebugUtils {
    handle: vk::Instance,
    fns: DebugUtilsFns,
}

fn count<T>(items: &[T]) -> u32 {
    items.len().try_into().expect("Vulkan array count")
}

// A changing list (e.g. display modes) can outgrow the first count between
// calls. Never expose uninitialized elements or treat INCOMPLETE as success.
fn enumerate<T: Default + Clone>(
    mut get: impl FnMut(*mut u32, *mut T) -> vk::Result,
) -> VkResult<Vec<T>> {
    loop {
        let mut n = 0;
        get(&mut n, ptr::null_mut()).check()?;
        if n == 0 {
            return Ok(Vec::new());
        }
        let mut items = vec![T::default(); n as usize];
        let result = get(&mut n, items.as_mut_ptr());
        if result == vk::Result::INCOMPLETE {
            continue;
        }
        result.check()?;
        items.truncate(n as usize);
        return Ok(items);
    }
}

impl Entry {
    pub unsafe fn load() -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let library = VulkanLoader::open()?;
        let resolve = library.get_instance_proc_addr()?;
        let fns = unsafe { GlobalFns::load(|name| resolve(ptr::null_mut(), name.as_ptr()))? };
        Ok(Self {
            _library: library,
            resolve,
            fns,
        })
    }
    pub unsafe fn proc_addr(&self, instance: &Instance, name: &CStr) -> *const c_void {
        unsafe { (self.resolve)(instance.handle.as_raw() as *mut c_void, name.as_ptr()) }
    }
    pub unsafe fn try_enumerate_instance_version(&self) -> VkResult<Option<u32>> {
        let p = unsafe { (self.resolve)(ptr::null_mut(), c"vkEnumerateInstanceVersion".as_ptr()) };
        if p.is_null() {
            return Ok(None);
        }
        let get = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "system" fn(*mut u32) -> vk::Result>(
                p,
            )
        };
        let mut v = 0;
        unsafe { get(&mut v) }.check()?;
        Ok(Some(v))
    }
    pub unsafe fn enumerate_instance_layer_properties(&self) -> VkResult<Vec<LayerProperties>> {
        enumerate(|n, out| unsafe { (self.fns.vkEnumerateInstanceLayerProperties)(n, out) })
    }
    pub unsafe fn enumerate_instance_extension_properties(
        &self,
        layer: Option<&CStr>,
    ) -> VkResult<Vec<ExtensionProperties>> {
        let layer = layer.map_or(ptr::null(), CStr::as_ptr);
        enumerate(|n, out| unsafe {
            (self.fns.vkEnumerateInstanceExtensionProperties)(layer, n, out)
        })
    }
    pub unsafe fn create_instance(&self, info: &InstanceCreateInfo<'_>) -> VkResult<Instance> {
        let mut handle = vk::Instance::null();
        unsafe { (self.fns.vkCreateInstance)(info, ptr::null(), &mut handle) }.check()?;
        let get =
            |name: &CStr| unsafe { (self.resolve)(handle.as_raw() as *mut c_void, name.as_ptr()) };
        match unsafe { InstanceFns::load(get) } {
            Ok(fns) => Ok(Instance { handle, fns }),
            Err(e) => {
                let destroy = get(c"vkDestroyInstance");
                if !destroy.is_null() {
                    let destroy = unsafe {
                        std::mem::transmute::<
                            *const c_void,
                            unsafe extern "system" fn(vk::Instance, *const c_void),
                        >(destroy)
                    };
                    unsafe { destroy(handle, ptr::null()) };
                }
                Err(e)
            }
        }
    }
}

macro_rules! surface {
    ($method:ident, $name:expr, $command:ty, $info:ident) => {
        pub unsafe fn $method(&self, entry: &Entry, info: &$info<'_>) -> VkResult<SurfaceKHR> {
            let p = unsafe { entry.proc_addr(self, $name) };
            if p.is_null() {
                return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT);
            }
            let create = unsafe { std::mem::transmute::<*const c_void, $command>(p) };
            let mut out = SurfaceKHR::null();
            unsafe { create(self.handle, info, ptr::null(), &mut out) }.check()?;
            Ok(out)
        }
    };
}
impl Instance {
    surface!(
        create_win32_surface,
        c"vkCreateWin32SurfaceKHR",
        CreateWin32Surface,
        Win32SurfaceCreateInfoKHR
    );
    surface!(
        create_wayland_surface,
        c"vkCreateWaylandSurfaceKHR",
        CreateWaylandSurface,
        WaylandSurfaceCreateInfoKHR
    );
    surface!(
        create_xcb_surface,
        c"vkCreateXcbSurfaceKHR",
        CreateXcbSurface,
        XcbSurfaceCreateInfoKHR
    );
    surface!(
        create_xlib_surface,
        c"vkCreateXlibSurfaceKHR",
        CreateXlibSurface,
        XlibSurfaceCreateInfoKHR
    );
    surface!(
        create_android_surface,
        c"vkCreateAndroidSurfaceKHR",
        CreateAndroidSurface,
        AndroidSurfaceCreateInfoKHR
    );
    #[cfg(target_vendor = "apple")]
    surface!(
        create_metal_surface,
        c"vkCreateMetalSurfaceEXT",
        CreateMetalSurface,
        MetalSurfaceCreateInfoEXT
    );
    pub unsafe fn debug_utils(&self, entry: &Entry) -> VkResult<DebugUtils> {
        Ok(DebugUtils {
            handle: self.handle,
            fns: unsafe { DebugUtilsFns::load(|name| entry.proc_addr(self, name))? },
        })
    }
    pub unsafe fn enumerate_physical_devices(&self) -> VkResult<Vec<PhysicalDevice>> {
        enumerate(|n, out| unsafe { (self.fns.vkEnumeratePhysicalDevices)(self.handle, n, out) })
    }
    pub unsafe fn enumerate_device_extension_properties(
        &self,
        device: PhysicalDevice,
    ) -> VkResult<Vec<ExtensionProperties>> {
        enumerate(|n, out| unsafe {
            (self.fns.vkEnumerateDeviceExtensionProperties)(device, ptr::null(), n, out)
        })
    }
    pub unsafe fn get_physical_device_surface_formats(
        &self,
        device: PhysicalDevice,
        surface: SurfaceKHR,
    ) -> VkResult<Vec<SurfaceFormatKHR>> {
        enumerate(|n, out| unsafe {
            (self.fns.vkGetPhysicalDeviceSurfaceFormatsKHR)(device, surface, n, out)
        })
    }
    pub unsafe fn get_physical_device_surface_present_modes(
        &self,
        device: PhysicalDevice,
        surface: SurfaceKHR,
    ) -> VkResult<Vec<PresentModeKHR>> {
        enumerate(|n, out| unsafe {
            (self.fns.vkGetPhysicalDeviceSurfacePresentModesKHR)(device, surface, n, out)
        })
    }
    pub unsafe fn get_physical_device_surface_support(
        &self,
        device: PhysicalDevice,
        family: u32,
        surface: SurfaceKHR,
    ) -> VkResult<bool> {
        let mut supported = 0;
        unsafe {
            (self.fns.vkGetPhysicalDeviceSurfaceSupportKHR)(device, family, surface, &mut supported)
        }
        .check()?;
        Ok(supported != 0)
    }
    pub unsafe fn get_physical_device_queue_family_properties(
        &self,
        device: PhysicalDevice,
    ) -> Vec<QueueFamilyProperties> {
        let get = self.fns.vkGetPhysicalDeviceQueueFamilyProperties;
        let mut n = 0;
        unsafe { get(device, &mut n, ptr::null_mut()) };
        let mut props = vec![QueueFamilyProperties::default(); n as usize];
        if n != 0 {
            unsafe { get(device, &mut n, props.as_mut_ptr()) };
        }
        props.truncate(n as usize);
        props
    }
    pub unsafe fn get_physical_device_features2(
        &self,
        device: PhysicalDevice,
        out: &mut PhysicalDeviceFeatures2<'_>,
    ) {
        unsafe { (self.fns.vkGetPhysicalDeviceFeatures2)(device, out) }
    }
    pub unsafe fn get_physical_device_properties2(
        &self,
        device: PhysicalDevice,
        out: &mut PhysicalDeviceProperties2<'_>,
    ) {
        unsafe { (self.fns.vkGetPhysicalDeviceProperties2)(device, out) }
    }
    pub unsafe fn create_device(
        &self,
        physical: PhysicalDevice,
        info: &DeviceCreateInfo<'_>,
    ) -> VkResult<Device> {
        let mut handle = vk::Device::null();
        unsafe { (self.fns.vkCreateDevice)(physical, info, ptr::null(), &mut handle) }.check()?;
        let get = |name: &CStr| unsafe { (self.fns.vkGetDeviceProcAddr)(handle, name.as_ptr()) };
        match unsafe { DeviceFns::load(get) } {
            Ok(fns) => Ok(Device { handle, fns }),
            Err(e) => {
                let destroy = get(c"vkDestroyDevice");
                if !destroy.is_null() {
                    let destroy = unsafe {
                        std::mem::transmute::<
                            *const c_void,
                            unsafe extern "system" fn(vk::Device, *const c_void),
                        >(destroy)
                    };
                    unsafe { destroy(handle, ptr::null()) };
                }
                Err(e)
            }
        }
    }
    pub unsafe fn timeline(&self, device: &Device, core: bool) -> VkResult<Timeline> {
        let handle = device.handle;
        let fns = unsafe {
            TimelineFns::load(|name| {
                let suffix;
                let name = if core {
                    name
                } else {
                    suffix =
                        std::ffi::CString::new(format!("{}KHR", name.to_string_lossy())).unwrap();
                    suffix.as_c_str()
                };
                (self.fns.vkGetDeviceProcAddr)(handle, name.as_ptr())
            })?
        };
        Ok(Timeline { handle, fns, core })
    }
}

impl Device {
    pub unsafe fn get_buffer_memory_requirements2(
        &self,
        info: &BufferMemoryRequirementsInfo2<'_>,
        out: &mut MemoryRequirements2<'_>,
    ) {
        unsafe { (self.fns.vkGetBufferMemoryRequirements2)(self.handle, info, out) }
    }
    pub unsafe fn get_image_memory_requirements2(
        &self,
        info: &ImageMemoryRequirementsInfo2<'_>,
        out: &mut MemoryRequirements2<'_>,
    ) {
        unsafe { (self.fns.vkGetImageMemoryRequirements2)(self.handle, info, out) }
    }
    pub unsafe fn map_memory(
        &self,
        memory: DeviceMemory,
        offset: u64,
        size: u64,
        flags: MemoryMapFlags,
    ) -> VkResult<*mut c_void> {
        let mut out = ptr::null_mut();
        unsafe { (self.fns.vkMapMemory)(self.handle, memory, offset, size, flags, &mut out) }
            .check()?;
        Ok(out)
    }
    pub unsafe fn get_fence_status(&self, fence: Fence) -> VkResult<bool> {
        match unsafe { (self.fns.vkGetFenceStatus)(self.handle, fence) } {
            vk::Result::SUCCESS => Ok(true),
            vk::Result::NOT_READY => Ok(false),
            other => Err(other),
        }
    }
    pub unsafe fn allocate_command_buffers(
        &self,
        info: &CommandBufferAllocateInfo<'_>,
    ) -> VkResult<Vec<CommandBuffer>> {
        let mut out = vec![CommandBuffer::null(); info.command_buffer_count as usize];
        unsafe { (self.fns.vkAllocateCommandBuffers)(self.handle, info, out.as_mut_ptr()) }
            .check()?;
        Ok(out)
    }
    pub unsafe fn allocate_descriptor_sets(
        &self,
        info: &DescriptorSetAllocateInfo<'_>,
    ) -> VkResult<Vec<DescriptorSet>> {
        let mut out = vec![DescriptorSet::null(); info.descriptor_set_count as usize];
        unsafe { (self.fns.vkAllocateDescriptorSets)(self.handle, info, out.as_mut_ptr()) }
            .check()?;
        Ok(out)
    }
    pub unsafe fn create_graphics_pipeline(
        &self,
        info: &GraphicsPipelineCreateInfo<'_>,
    ) -> VkResult<Pipeline> {
        let mut out = Pipeline::null();
        let status = unsafe {
            (self.fns.vkCreateGraphicsPipelines)(
                self.handle,
                PipelineCache::null(),
                1,
                info,
                ptr::null(),
                &mut out,
            )
        };
        if let Err(e) = status.check() {
            if out != Pipeline::null() {
                unsafe { self.destroy_pipeline(out) }
            }
            return Err(e);
        }
        Ok(out)
    }
    pub unsafe fn get_swapchain_images(&self, sc: SwapchainKHR) -> VkResult<Vec<Image>> {
        enumerate(|n, out| unsafe { (self.fns.vkGetSwapchainImagesKHR)(self.handle, sc, n, out) })
    }
    pub unsafe fn acquire_next_image(
        &self,
        sc: SwapchainKHR,
        timeout: u64,
        sem: Semaphore,
        fence: Fence,
    ) -> VkResult<(u32, bool)> {
        let mut index = 0;
        let status = unsafe {
            (self.fns.vkAcquireNextImageKHR)(self.handle, sc, timeout, sem, fence, &mut index)
        };
        Ok((index, suboptimal(status)?))
    }
    pub unsafe fn queue_present(&self, queue: Queue, info: &PresentInfoKHR<'_>) -> VkResult<bool> {
        suboptimal(unsafe { (self.fns.vkQueuePresentKHR)(queue, info) })
    }
}
fn suboptimal(status: vk::Result) -> VkResult<bool> {
    match status {
        vk::Result::SUCCESS => Ok(false),
        vk::Result::SUBOPTIMAL_KHR => Ok(true),
        other => Err(other),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enumeration_retries_growth_and_truncates_short_writes() {
        let mut round = 0;
        let values = enumerate(|n, out: *mut u32| {
            round += 1;
            if out.is_null() {
                unsafe { *n = round };
            } else if round == 2 {
                return vk::Result::INCOMPLETE;
            } else {
                unsafe {
                    *n = 1;
                    *out = 7;
                }
            }
            vk::Result::SUCCESS
        })
        .unwrap();
        assert_eq!(values, [7]);
        assert_eq!(round, 4);
    }
    #[test]
    fn presentation_distinguishes_valid_suboptimal_images_from_errors() {
        assert_eq!(suboptimal(vk::Result::SUCCESS), Ok(false));
        assert_eq!(suboptimal(vk::Result::SUBOPTIMAL_KHR), Ok(true));
        for err in [
            vk::Result::NOT_READY,
            vk::Result::TIMEOUT,
            vk::Result::ERROR_OUT_OF_DATE_KHR,
        ] {
            assert_eq!(suboptimal(err), Err(err));
        }
    }
}
