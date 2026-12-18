use crate::{
    Error, Result, check,
    dispatch::{self, DeviceFns, GlobalFns, InstanceFns, Library},
    presentation::{ExtTimingFns, GoogleTimingFns, TimingDispatch, calibration_domain_bit},
    vk::*,
};
use std::{
    ffi::{CStr, c_void},
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};

/// The caller retains its native window, display, and any other platform
/// objects until the renderer is destroyed. A Vulkan surface owns neither.
#[derive(Clone, Copy, Debug)]
pub enum SurfaceTarget {
    Win32 {
        hwnd: *mut c_void,
        hinstance: *mut c_void,
    },
    Xlib {
        display: *mut c_void,
        window: core::ffi::c_ulong,
    },
    Wayland {
        display: *mut c_void,
        surface: *mut c_void,
    },
}
impl SurfaceTarget {
    fn extension(self) -> &'static CStr {
        match self {
            Self::Win32 { .. } => c"VK_KHR_win32_surface",
            Self::Xlib { .. } => c"VK_KHR_xlib_surface",
            Self::Wayland { .. } => c"VK_KHR_wayland_surface",
        }
    }
}

pub(crate) fn enumerate<T: Default + Clone>(
    operation: &'static str,
    mut get: impl FnMut(*mut u32, *mut T) -> VkResult,
) -> Result<Vec<T>> {
    // Only used during creation/rebuild. Retry driver enumeration on INCOMPLETE.
    for _ in 0..8 {
        let mut count = 0;
        check(get(&mut count, ptr::null_mut()), operation)?;
        if count > 65536 {
            return Err(Error::Invalid("unreasonable Vulkan enumeration size"));
        }
        let mut output = vec![T::default(); count as usize];
        let result = get(&mut count, output.as_mut_ptr());
        if result == VK_INCOMPLETE {
            continue;
        }
        check(result, operation)?;
        output.truncate(count as usize);
        return Ok(output);
    }
    Err(Error::Unavailable(operation))
}

static VALIDATION_ERRORS: AtomicUsize = AtomicUsize::new(0);
pub(crate) fn validation_errors() -> usize {
    VALIDATION_ERRORS.load(Ordering::Relaxed)
}
unsafe extern "system" fn validation_callback(
    severity: VkDebugUtilsMessageSeverityFlagBitsEXT,
    _: VkDebugUtilsMessageTypeFlagsEXT,
    data: *const VkDebugUtilsMessengerCallbackDataEXT,
    _: *mut c_void,
) -> VkBool32 {
    if severity & VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT != 0 {
        VALIDATION_ERRORS.fetch_add(1, Ordering::Relaxed);
        if !data.is_null() {
            let message = unsafe { (*data).pMessage };
            if !message.is_null() {
                eprintln!(
                    "Vulkan benchmark validation: {}",
                    unsafe { CStr::from_ptr(message) }.to_string_lossy()
                );
            }
        }
    }
    0
}

#[derive(Clone, Copy)]
struct TimingInstanceFns {
    features: PFN_vkGetPhysicalDeviceFeatures2KHR,
    surface: PFN_vkGetPhysicalDeviceSurfaceCapabilities2KHR,
}
fn extension_version(extensions: &[VkExtensionProperties], name: &CStr) -> u32 {
    extensions
        .iter()
        .find(|ext| unsafe { CStr::from_ptr(ext.extensionName.as_ptr()) } == name)
        .map_or(0, |ext| ext.specVersion)
}

pub(crate) struct Instance {
    _loader: Library,
    pub(crate) raw: VkInstance,
    pub(crate) f: InstanceFns,
    pub(crate) surface: VkSurfaceKHR,
    debug: Option<(
        PFN_vkDestroyDebugUtilsMessengerEXT,
        VkDebugUtilsMessengerEXT,
    )>,
    get: PFN_vkGetInstanceProcAddr,
    timing: Option<TimingInstanceFns>,
}
impl Instance {
    /// The target's raw native handles must remain valid until Drop.
    pub(crate) unsafe fn new(
        target: SurfaceTarget,
        validation: bool,
        feedback: bool,
    ) -> Result<Self> {
        let loader = Library::open()?;
        let get = loader.get_instance_proc_addr()?;
        let g = unsafe { GlobalFns::load(|name| get(ptr::null_mut(), name.as_ptr())) }?;
        let available = enumerate("vkEnumerateInstanceExtensionProperties", |n, p| unsafe {
            (g.vkEnumerateInstanceExtensionProperties)(ptr::null(), n, p)
        })?;
        let mut extensions = [
            c"VK_KHR_surface".as_ptr(),
            target.extension().as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
        ];
        let mut extension_count = 2;
        let mut layer_count = 0;
        let mut validation_supports_timing = true;
        let layers = [c"VK_LAYER_KHRONOS_validation".as_ptr()];
        if validation {
            let available_layers =
                enumerate("vkEnumerateInstanceLayerProperties", |n, p| unsafe {
                    (g.vkEnumerateInstanceLayerProperties)(n, p)
                })?;
            let Some(layer)=available_layers.iter().find(|layer:& &VkLayerProperties|
                unsafe{CStr::from_ptr(layer.layerName.as_ptr())}==c"VK_LAYER_KHRONOS_validation") else {
                return Err(Error::Unavailable("VK_LAYER_KHRONOS_validation"));
            };
            // The original SDK layer predates present_timing rev. 3.
            // Keep that layer enabled, but use the legacy rendering path
            // rather than passing it structs/flags it cannot validate.
            validation_supports_timing = layer.specVersion >= ((1 << 22) | (4 << 12) | 341);
            extensions[2] = c"VK_EXT_debug_utils".as_ptr();
            extension_count = 3;
            layer_count = 1;
        }
        for &name in &extensions[..extension_count as usize] {
            let name = unsafe { CStr::from_ptr(name) };
            if !available.iter().any(|ext: &VkExtensionProperties|unsafe{CStr::from_ptr(ext.extensionName.as_ptr())}==name){
                return Err(Error::Unavailable("required instance surface/debug extension"));
            }
        }
        // These are optional Vulkan 1.0 instance extensions. No modern
        // presentation capability is a prerequisite for the base renderer.
        let timing_enabled = feedback
            && validation_supports_timing
            && extension_version(&available, c"VK_KHR_get_physical_device_properties2") != 0
            && extension_version(&available, c"VK_KHR_get_surface_capabilities2") != 0;
        if timing_enabled {
            extensions[extension_count as usize] =
                c"VK_KHR_get_physical_device_properties2".as_ptr();
            extension_count += 1;
            extensions[extension_count as usize] = c"VK_KHR_get_surface_capabilities2".as_ptr();
            extension_count += 1;
        }
        let app = VkApplicationInfo {
            pApplicationName: c"DeadSync Vulkan sprite benchmark".as_ptr(),
            pEngineName: c"DeadLib".as_ptr(),
            // Vulkan 1.0 core; no mandatory timeline, dynamic rendering,
            // descriptor indexing, synchronization2 or modern GPU feature.
            apiVersion: 1 << 22,
            ..VkApplicationInfo::new()
        };
        let debug_info = VkDebugUtilsMessengerCreateInfoEXT {
            messageSeverity: VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT,
            messageType: VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT
                | VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT,
            pfnUserCallback: Some(validation_callback),
            ..VkDebugUtilsMessengerCreateInfoEXT::new()
        };
        let info = VkInstanceCreateInfo {
            pNext: if validation {
                (&debug_info as *const VkDebugUtilsMessengerCreateInfoEXT).cast()
            } else {
                ptr::null()
            },
            pApplicationInfo: &app,
            enabledExtensionCount: extension_count,
            ppEnabledExtensionNames: extensions.as_ptr(),
            enabledLayerCount: layer_count,
            ppEnabledLayerNames: layers.as_ptr(),
            ..VkInstanceCreateInfo::new()
        };
        let mut raw = ptr::null_mut();
        check(
            unsafe { (g.vkCreateInstance)(&info, ptr::null(), &mut raw) },
            "vkCreateInstance",
        )?;
        let f = match unsafe { InstanceFns::load(|name| get(raw, name.as_ptr())) } {
            Ok(f) => f,
            Err(error) => {
                if let Ok(destroy) = unsafe {
                    dispatch::function::<PFN_vkDestroyInstance>(
                        get(raw, c"vkDestroyInstance".as_ptr()),
                        "vkDestroyInstance",
                    )
                } {
                    unsafe { destroy(raw, ptr::null()) };
                }
                return Err(error);
            }
        };
        let mut instance = Self {
            _loader: loader,
            raw,
            f,
            surface: 0,
            debug: None,
            get,
            timing: None,
        };
        if validation {
            let create = unsafe {
                instance.proc::<PFN_vkCreateDebugUtilsMessengerEXT>(
                    c"vkCreateDebugUtilsMessengerEXT",
                    "vkCreateDebugUtilsMessengerEXT",
                )
            }?;
            let destroy = unsafe {
                instance.proc::<PFN_vkDestroyDebugUtilsMessengerEXT>(
                    c"vkDestroyDebugUtilsMessengerEXT",
                    "vkDestroyDebugUtilsMessengerEXT",
                )
            }?;
            let mut debug = 0;
            check(
                unsafe { create(raw, &debug_info, ptr::null(), &mut debug) },
                "vkCreateDebugUtilsMessengerEXT",
            )?;
            instance.debug = Some((destroy, debug));
        }
        let result = unsafe {
            match target {
                SurfaceTarget::Win32 { hwnd, hinstance } => {
                    let create = instance.proc::<PFN_vkCreateWin32SurfaceKHR>(
                        c"vkCreateWin32SurfaceKHR",
                        "vkCreateWin32SurfaceKHR",
                    )?;
                    let info = VkWin32SurfaceCreateInfoKHR {
                        hwnd,
                        hinstance,
                        ..VkWin32SurfaceCreateInfoKHR::new()
                    };
                    create(raw, &info, ptr::null(), &mut instance.surface)
                }
                SurfaceTarget::Xlib { display, window } => {
                    let create = instance.proc::<PFN_vkCreateXlibSurfaceKHR>(
                        c"vkCreateXlibSurfaceKHR",
                        "vkCreateXlibSurfaceKHR",
                    )?;
                    let info = VkXlibSurfaceCreateInfoKHR {
                        dpy: display,
                        window,
                        ..VkXlibSurfaceCreateInfoKHR::new()
                    };
                    create(raw, &info, ptr::null(), &mut instance.surface)
                }
                SurfaceTarget::Wayland { display, surface } => {
                    let create = instance.proc::<PFN_vkCreateWaylandSurfaceKHR>(
                        c"vkCreateWaylandSurfaceKHR",
                        "vkCreateWaylandSurfaceKHR",
                    )?;
                    let info = VkWaylandSurfaceCreateInfoKHR {
                        display,
                        surface,
                        ..VkWaylandSurfaceCreateInfoKHR::new()
                    };
                    create(raw, &info, ptr::null(), &mut instance.surface)
                }
            }
        };
        check(result, "vkCreate platform surface")?;
        if timing_enabled {
            instance.timing = Some(TimingInstanceFns {
                features: unsafe {
                    instance.proc(
                        c"vkGetPhysicalDeviceFeatures2KHR",
                        "vkGetPhysicalDeviceFeatures2KHR",
                    )?
                },
                surface: unsafe {
                    instance.proc(
                        c"vkGetPhysicalDeviceSurfaceCapabilities2KHR",
                        "vkGetPhysicalDeviceSurfaceCapabilities2KHR",
                    )?
                },
            });
        }
        Ok(instance)
    }
    pub(crate) fn timing_caps(
        &self,
        physical: VkPhysicalDevice,
    ) -> Result<Option<VkPresentTimingSurfaceCapabilitiesEXT>> {
        let Some(f) = self.timing else {
            return Ok(None);
        };
        let mut timing = VkPresentTimingSurfaceCapabilitiesEXT::new();
        let mut id = VkSurfaceCapabilitiesPresentId2KHR {
            pNext: (&mut timing as *mut VkPresentTimingSurfaceCapabilitiesEXT).cast(),
            ..VkSurfaceCapabilitiesPresentId2KHR::new()
        };
        let mut caps = VkSurfaceCapabilities2KHR {
            pNext: (&mut id as *mut VkSurfaceCapabilitiesPresentId2KHR).cast(),
            ..VkSurfaceCapabilities2KHR::new()
        };
        let info = VkPhysicalDeviceSurfaceInfo2KHR {
            surface: self.surface,
            ..VkPhysicalDeviceSurfaceInfo2KHR::new()
        };
        check(
            unsafe { (f.surface)(physical, &info, &mut caps) },
            "vkGetPhysicalDeviceSurfaceCapabilities2KHR",
        )?;
        timing.pNext = ptr::null_mut();
        Ok((id.presentId2Supported != 0 && timing.presentTimingSupported != 0).then_some(timing))
    }
    unsafe fn proc<F: Copy>(&self, name: &CStr, label: &'static str) -> Result<F> {
        unsafe { dispatch::function((self.get)(self.raw, name.as_ptr()), label) }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            if self.surface != 0 {
                (self.f.vkDestroySurfaceKHR)(self.raw, self.surface, ptr::null());
            }
            if let Some((destroy, messenger)) = self.debug.take() {
                destroy(self.raw, messenger, ptr::null());
            }
            (self.f.vkDestroyInstance)(self.raw, ptr::null());
        }
    }
}

pub(crate) struct Device {
    pub(crate) raw: VkDevice,
    pub(crate) f: DeviceFns,
    pub(crate) physical: VkPhysicalDevice,
    pub(crate) queue: VkQueue,
    pub(crate) present_queue: VkQueue,
    pub(crate) timing: TimingDispatch,
    pub(crate) family: u32,
    pub(crate) timestamp_bits: u32,
    pub(crate) properties: VkPhysicalDeviceProperties,
    pub(crate) memory: VkPhysicalDeviceMemoryProperties,
}
impl Device {
    pub(crate) fn new(
        instance: &Instance,
        linear: bool,
        timing: bool,
        feedback: bool,
        relative: bool,
        split_queue: bool,
    ) -> Result<Self> {
        let f = &instance.f;
        let devices = enumerate("vkEnumeratePhysicalDevices", |n, p| unsafe {
            (f.vkEnumeratePhysicalDevices)(instance.raw, n, p)
        })?;
        let mut best = None;
        for physical in devices {
            let mut properties = VkPhysicalDeviceProperties::default();
            unsafe {
                (f.vkGetPhysicalDeviceProperties)(physical, &mut properties);
            }
            if properties.limits.maxVertexInputAttributes < 4
                || properties.limits.maxDrawIndirectCount == 0
            {
                continue;
            }
            let extensions = enumerate("vkEnumerateDeviceExtensionProperties", |n, p| unsafe {
                (f.vkEnumerateDeviceExtensionProperties)(physical, ptr::null(), n, p)
            })?;
            if !extensions.iter().any(|ext:&VkExtensionProperties|unsafe{CStr::from_ptr(ext.extensionName.as_ptr())}==c"VK_KHR_swapchain"){continue;}
            let mut n = 0;
            unsafe {
                (f.vkGetPhysicalDeviceQueueFamilyProperties)(physical, &mut n, ptr::null_mut());
            }
            if n == 0 || n > 65536 {
                continue;
            }
            let mut families = vec![VkQueueFamilyProperties::default(); n as usize];
            unsafe {
                (f.vkGetPhysicalDeviceQueueFamilyProperties)(
                    physical,
                    &mut n,
                    families.as_mut_ptr(),
                );
            }
            let family = (0..n as usize).find(|&index| {
                let family = families[index];
                if family.queueCount == 0 || family.queueFlags & VK_QUEUE_GRAPHICS_BIT == 0 {
                    return false;
                }
                let mut supported = 0;
                unsafe {
                    (f.vkGetPhysicalDeviceSurfaceSupportKHR)(
                        physical,
                        index as u32,
                        instance.surface,
                        &mut supported,
                    ) == VK_SUCCESS
                        && supported != 0
                }
            });
            let Some(family) = family else {
                continue;
            };
            let mut format = VkFormatProperties::default();
            unsafe {
                (f.vkGetPhysicalDeviceFormatProperties)(
                    physical,
                    VK_FORMAT_R8G8B8A8_UNORM,
                    &mut format,
                );
            }
            let required = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT
                | if linear {
                    VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT
                } else {
                    0
                };
            if format.optimalTilingFeatures & required != required {
                continue;
            }
            let mut memory = VkPhysicalDeviceMemoryProperties::default();
            unsafe {
                (f.vkGetPhysicalDeviceMemoryProperties)(physical, &mut memory);
            }
            if !memory.memoryTypes[..memory.memoryTypeCount as usize]
                .iter()
                .any(|m| m.propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT != 0)
            {
                continue;
            }
            let rank = match properties.deviceType {
                VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU => 3,
                VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU => 2,
                VK_PHYSICAL_DEVICE_TYPE_CPU => 0,
                _ => 1,
            };
            if best
                .as_ref()
                .is_none_or(|(old, _, _, _, _, _, _)| rank > *old)
            {
                best = Some((
                    rank,
                    physical,
                    family as u32,
                    properties,
                    memory,
                    families[family].timestampValidBits,
                    families[family].queueCount,
                ));
            }
        }
        let (_, physical, family, properties, memory, timestamp_bits, queue_count) =
            best.ok_or(Error::Unavailable("graphics/present Vulkan device"))?;
        let priorities = [1.0f32, 1.0];
        let queues = if split_queue && queue_count >= 2 {
            2
        } else {
            1
        };
        let queue_info = VkDeviceQueueCreateInfo {
            queueFamilyIndex: family,
            queueCount: queues,
            pQueuePriorities: priorities.as_ptr(),
            ..VkDeviceQueueCreateInfo::new()
        };
        let mut extensions = [
            c"VK_KHR_swapchain".as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
        ];
        let mut extension_count = 1;
        let mut timing_feature = VkPhysicalDevicePresentTimingFeaturesEXT::new();
        let mut id_feature = VkPhysicalDevicePresentId2FeaturesKHR::new();
        let mut modern = false;
        let mut calibration_domains = 0u32;
        let mut google = false;
        if timing {
            let available = enumerate("presentation device extensions", |n, p| unsafe {
                (f.vkEnumerateDeviceExtensionProperties)(physical, ptr::null(), n, p)
            })?;
            if let Some(timing) = instance.timing
                && extension_version(&available, c"VK_EXT_present_timing") >= 3
                && extension_version(&available, c"VK_KHR_present_id2") != 0
                && extension_version(&available, c"VK_KHR_calibrated_timestamps") != 0
            {
                id_feature.pNext =
                    (&mut timing_feature as *mut VkPhysicalDevicePresentTimingFeaturesEXT).cast();
                let mut features = VkPhysicalDeviceFeatures2 {
                    pNext: (&mut id_feature as *mut VkPhysicalDevicePresentId2FeaturesKHR).cast(),
                    ..VkPhysicalDeviceFeatures2::new()
                };
                unsafe {
                    (timing.features)(physical, &mut features);
                }
                modern = id_feature.presentId2 != 0
                    && timing_feature.presentTiming != 0
                    && instance.timing_caps(physical)?.is_some();
            }
            if modern {
                if feedback {
                    let domains = unsafe {
                        instance.proc::<PFN_vkGetPhysicalDeviceCalibrateableTimeDomainsKHR>(
                            c"vkGetPhysicalDeviceCalibrateableTimeDomainsKHR",
                            "vkGetPhysicalDeviceCalibrateableTimeDomainsKHR",
                        )?
                    };
                    let values: Vec<VkTimeDomainKHR> =
                        enumerate("calibratable time domains", |n, p| unsafe {
                            domains(physical, n, p)
                        })?;
                    for domain in values {
                        calibration_domains |= calibration_domain_bit(domain);
                    }
                }
                // Query all capabilities, enable only the required features.
                timing_feature.presentAtAbsoluteTime = 0;
                timing_feature.presentAtRelativeTime &= u32::from(relative);
                extensions[1] = c"VK_KHR_present_id2".as_ptr();
                extensions[2] = c"VK_KHR_calibrated_timestamps".as_ptr();
                extensions[3] = c"VK_EXT_present_timing".as_ptr();
                extension_count = 4;
            } else if feedback && extension_version(&available, c"VK_GOOGLE_display_timing") != 0 {
                extensions[1] = c"VK_GOOGLE_display_timing".as_ptr();
                extension_count = 2;
                google = true;
            }
        }
        let info = VkDeviceCreateInfo {
            pNext: if modern {
                (&id_feature as *const VkPhysicalDevicePresentId2FeaturesKHR).cast()
            } else {
                ptr::null()
            },
            queueCreateInfoCount: 1,
            pQueueCreateInfos: &queue_info,
            enabledExtensionCount: extension_count,
            ppEnabledExtensionNames: extensions.as_ptr(),
            ..VkDeviceCreateInfo::new()
        };
        let mut raw = ptr::null_mut();
        check(
            unsafe { (f.vkCreateDevice)(physical, &info, ptr::null(), &mut raw) },
            "vkCreateDevice",
        )?;
        let get = f.vkGetDeviceProcAddr;
        let f = match unsafe { DeviceFns::load(|name| get(raw, name.as_ptr())) } {
            Ok(f) => f,
            Err(error) => {
                if let Ok(destroy) = unsafe {
                    dispatch::function::<PFN_vkDestroyDevice>(
                        get(raw, c"vkDestroyDevice".as_ptr()),
                        "vkDestroyDevice",
                    )
                } {
                    unsafe { destroy(raw, ptr::null()) };
                }
                return Err(error);
            }
        };
        let mut queue = ptr::null_mut();
        unsafe {
            (f.vkGetDeviceQueue)(raw, family, 0, &mut queue);
        }
        let mut present_queue = queue;
        if queues == 2 {
            unsafe {
                (f.vkGetDeviceQueue)(raw, family, 1, &mut present_queue);
            }
        }
        // Construct the RAII device before any optional symbol lookups so
        // failure still releases the created device.
        let mut device = Self {
            raw,
            f,
            physical,
            queue,
            present_queue,
            family,
            properties,
            memory,
            timestamp_bits,
            timing: TimingDispatch::None,
        };
        device.timing = if modern {
            TimingDispatch::Ext(unsafe {
                ExtTimingFns::load(
                    get,
                    raw,
                    timing_feature.presentAtRelativeTime != 0,
                    calibration_domains,
                )?
            })
        } else if google {
            TimingDispatch::Google(unsafe { GoogleTimingFns::load(get, raw)? })
        } else {
            TimingDispatch::None
        };
        Ok(device)
    }
    pub(crate) fn memory_type(
        &self,
        bits: u32,
        required: u32,
        preferred: u32,
    ) -> Result<(u32, u32)> {
        let mut best = None;
        for index in 0..self.memory.memoryTypeCount {
            let flags = self.memory.memoryTypes[index as usize].propertyFlags;
            if bits & (1 << index) == 0 || flags & required != required {
                continue;
            }
            let score = (flags & preferred).count_ones();
            if best.is_none_or(|(old, _, _)| score > old) {
                best = Some((score, index, flags));
            }
        }
        best.map(|(_, index, flags)| (index, flags))
            .ok_or(Error::Unavailable("suitable Vulkan memory type"))
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            (self.f.vkDestroyDevice)(self.raw, ptr::null());
        }
    }
}
