//! Borrowed-device bridge for the first feature-complete DeadSync preview.
//! A caller can keep its existing scene/texture implementation and use the
//! same modern presentation negotiation as the standalone raw-Vulkan path.
//! This module owns no Vulkan objects and has no dependency on Ash or the game.
use crate::{Result, check, dispatch, vk::*};
use std::{
    ffi::{CStr, c_void},
    ptr,
};

pub const SURFACE_CAPABILITIES_EXTENSION: &CStr = c"VK_KHR_get_surface_capabilities2";
pub const DEVICE_EXTENSIONS: [&CStr; 3] = [
    c"VK_KHR_present_id2",
    c"VK_KHR_calibrated_timestamps",
    c"VK_EXT_present_timing",
];
pub const MIN_VALIDATION_VERSION: u32 = (1 << 22) | (4 << 12) | 341;
pub const MODERN_SWAPCHAIN_FLAGS: u32 =
    VK_SWAPCHAIN_CREATE_PRESENT_ID_2_BIT_KHR | VK_SWAPCHAIN_CREATE_PRESENT_TIMING_BIT_EXT;

/// Device extension versions must advertise the revision of the ABI we use.
pub fn supports_device_extensions(mut version: impl FnMut(&CStr) -> u32) -> bool {
    version(DEVICE_EXTENSIONS[0]) != 0
        && version(DEVICE_EXTENSIONS[1]) != 0
        && version(DEVICE_EXTENSIONS[2]) >= 3
}

/// Borrowed instance dispatch, valid as long as the owning instance/loader.
/// No handles are destroyed here. Runtime flags are always rechecked for
/// each new surface; a recovered surface may have a different contract.
#[derive(Clone, Copy)]
pub struct ModernPresentation {
    surface_query: PFN_vkGetPhysicalDeviceSurfaceCapabilities2KHR,
}
pub(crate) fn surface_caps(
    query: PFN_vkGetPhysicalDeviceSurfaceCapabilities2KHR,
    physical: VkPhysicalDevice,
    surface: VkSurfaceKHR,
) -> Result<Option<VkPresentTimingSurfaceCapabilitiesEXT>> {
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
        surface,
        ..VkPhysicalDeviceSurfaceInfo2KHR::new()
    };
    check(
        unsafe { query(physical, &info, &mut caps) },
        "vkGetPhysicalDeviceSurfaceCapabilities2KHR",
    )?;
    timing.pNext = ptr::null_mut();
    Ok((id.presentId2Supported != 0 && timing.presentTimingSupported != 0).then_some(timing))
}
impl ModernPresentation {
    /// # Safety
    /// The caller has enabled VK_KHR_get_surface_capabilities2 and has
    /// Vulkan 1.1 core or VK_KHR_get_physical_device_properties2. The
    /// physical device/surface and resolved Vulkan commands must belong
    /// to the same live instance. Required device extensions have been
    /// checked with supports_device_extensions before entering this call.
    pub unsafe fn probe(
        physical: *mut c_void,
        surface: u64,
        mut resolve: impl FnMut(&CStr) -> *const c_void,
    ) -> Result<Option<Self>> {
        let mut features = resolve(c"vkGetPhysicalDeviceFeatures2");
        if features.is_null() {
            features = resolve(c"vkGetPhysicalDeviceFeatures2KHR");
        }
        let query_features: PFN_vkGetPhysicalDeviceFeatures2KHR =
            unsafe { dispatch::function(features, "vkGetPhysicalDeviceFeatures2")? };
        let surface_query = unsafe {
            dispatch::function(
                resolve(c"vkGetPhysicalDeviceSurfaceCapabilities2KHR"),
                "vkGetPhysicalDeviceSurfaceCapabilities2KHR",
            )?
        };
        let mut timing = VkPhysicalDevicePresentTimingFeaturesEXT::new();
        let mut id = VkPhysicalDevicePresentId2FeaturesKHR {
            pNext: (&mut timing as *mut VkPhysicalDevicePresentTimingFeaturesEXT).cast(),
            ..VkPhysicalDevicePresentId2FeaturesKHR::new()
        };
        let mut features = VkPhysicalDeviceFeatures2 {
            pNext: (&mut id as *mut VkPhysicalDevicePresentId2FeaturesKHR).cast(),
            ..VkPhysicalDeviceFeatures2::new()
        };
        unsafe {
            query_features(physical, &mut features);
        }
        if id.presentId2 == 0
            || timing.presentTiming == 0
            || surface_caps(surface_query, physical, surface)?.is_none()
        {
            return Ok(None);
        }
        Ok(Some(Self { surface_query }))
    }
    /// Construct the two feature structs on the stack, with the caller's
    /// already-prepared feature chain as the tail. The callback must use
    /// the resulting chain synchronously for device creation only.
    ///
    /// # Safety
    /// The tail must be a valid device feature chain for this physical device;
    /// DEVICE_EXTENSIONS must be enabled. Do not retain the callback pointer.
    pub unsafe fn with_device_features<R>(
        self,
        tail: *const c_void,
        create: impl FnOnce(*const c_void) -> R,
    ) -> R {
        let mut timing = VkPhysicalDevicePresentTimingFeaturesEXT {
            pNext: tail.cast_mut(),
            presentTiming: 1,
            ..VkPhysicalDevicePresentTimingFeaturesEXT::new()
        };
        let id = VkPhysicalDevicePresentId2FeaturesKHR {
            pNext: (&mut timing as *mut VkPhysicalDevicePresentTimingFeaturesEXT).cast(),
            presentId2: 1,
            ..VkPhysicalDevicePresentId2FeaturesKHR::new()
        };
        create((&id as *const VkPhysicalDevicePresentId2FeaturesKHR).cast())
    }
    /// # Safety
    /// The negotiated device/instance remain live; physical and surface are
    /// valid handles belonging to that instance and device.
    pub unsafe fn swapchain_flags(self, physical: *mut c_void, surface: u64) -> Result<u32> {
        Ok(
            if surface_caps(self.surface_query, physical, surface)?.is_some() {
                MODERN_SWAPCHAIN_FLAGS
            } else {
                0
            },
        )
    }
}
/// Keep a spare presentation image without requiring additional GPU
/// submissions. The caller must enforce the surface's valid count limits.
pub fn preview_image_count(minimum: u32, maximum: u32, legacy: u32) -> u32 {
    let count = minimum.saturating_add(1).max(3).max(legacy);
    if maximum != 0 {
        count.min(maximum)
    } else {
        count
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modern_extension_and_image_policy() {
        assert!(supports_device_extensions(|n| {
            if n == DEVICE_EXTENSIONS[2] { 3 } else { 1 }
        }));
        assert!(!supports_device_extensions(|_| 1));
        assert_eq!(preview_image_count(2, 8, 2), 3);
        assert_eq!(preview_image_count(2, 2, 2), 2);
        assert_eq!(preview_image_count(4, 0, 4), 5);
    }
    #[test]
    fn feature_chain_preserves_existing_tail() {
        // Query is not invoked by the feature-chain builder.
        unsafe extern "system" fn dummy(
            _: VkPhysicalDevice,
            _: *const VkPhysicalDeviceSurfaceInfo2KHR,
            _: *mut VkSurfaceCapabilities2KHR,
        ) -> VkResult {
            VK_SUCCESS
        }
        let probe = ModernPresentation {
            surface_query: dummy,
        };
        let tail = (&0u64 as *const u64).cast();
        unsafe {
            probe.with_device_features(tail, |head| {
                let id = &*head.cast::<VkPhysicalDevicePresentId2FeaturesKHR>();
                assert_eq!(id.presentId2, 1);
                let timing = &*id.pNext.cast::<VkPhysicalDevicePresentTimingFeaturesEXT>();
                assert_eq!(timing.presentTiming, 1);
                assert_eq!(timing.presentAtAbsoluteTime, 0);
                assert_eq!(timing.presentAtRelativeTime, 0);
                assert_eq!(timing.pNext.cast_const(), tail);
            });
        }
    }
}
