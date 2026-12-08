//! Cold adapter negotiation for the native WGPU-style renderer. Match the
//! reference's high-performance ordering and family-zero presentation rule;
//! require only the features actually consumed by this native renderer.
use super::{context::Result, swapchain::surface_contract};
use ash::{
    Instance,
    khr::{self, surface, swapchain},
    vk,
};
use std::ffi::CStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompletionKind {
    Core,
    Extension,
    Fences,
}

pub(super) struct Adapter {
    pub(super) physical: vk::PhysicalDevice,
    pub(super) properties: vk::PhysicalDeviceProperties,
    pub(super) memory: vk::PhysicalDeviceMemoryProperties,
    pub(super) driver: Option<vk::PhysicalDeviceDriverProperties<'static>>,
    pub(super) pci: Option<vk::PhysicalDevicePCIBusInfoPropertiesEXT<'static>>,
    pub(super) completion: CompletionKind,
    pub(super) portability_subset: bool,
}

// WGPU 31 HighPerformance, including the less common Other/Virtual order.
fn preference(kind: vk::PhysicalDeviceType) -> u8 {
    match kind {
        vk::PhysicalDeviceType::DISCRETE_GPU => 0,
        vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
        vk::PhysicalDeviceType::VIRTUAL_GPU => 3,
        vk::PhysicalDeviceType::CPU => 4,
        _ => 2,
    }
}

// Keep enumeration order for equal ranks. Once a usable higher-ranked
// adapter is found, a later inferior candidate cannot win; skip its expensive
// surface, extension, driver and format queries.
fn preferred_to(kind: vk::PhysicalDeviceType, best: Option<vk::PhysicalDeviceType>) -> bool {
    best.is_none_or(|best| preference(kind) < preference(best))
}

fn has_extension(extensions: &[vk::ExtensionProperties], name: &CStr) -> bool {
    extensions
        .iter()
        .any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name))
}

fn conformant(driver: Option<&vk::PhysicalDeviceDriverProperties<'_>>) -> bool {
    driver.is_none_or(|driver| {
        driver.conformance_version.major != 0 || driver.driver_id == vk::DriverId::MOLTENVK
    })
}

fn old_intel_mesa(info: &str) -> bool {
    info.split_once("Mesa ").is_some_and(|(_, version)| {
        let mut parts = version.split('.');
        let number = |part: Option<&str>| part.and_then(|n| n.parse::<u8>().ok());
        let version = number(parts.next())
            .zip(number(parts.next()))
            .unwrap_or((0, 0));
        version < (21, 2)
    })
}

fn optimus_blocks_presentation(
    hybrid: bool,
    properties: &vk::PhysicalDeviceProperties,
    driver: Option<&vk::PhysicalDeviceDriverProperties<'_>>,
) -> bool {
    hybrid
        && properties.vendor_id == 0x8086
        && properties.device_type == vk::PhysicalDeviceType::INTEGRATED_GPU
        && driver
            .and_then(|d| d.driver_info_as_c_str().ok())
            .and_then(|s| s.to_str().ok())
            .is_some_and(old_intel_mesa)
}

// WGPU checks for an exposed NVIDIA discrete GPU before testing its surface.
// Inspect only when the Optimus layer exists, and don't confuse inability to
// present to this particular surface with absence of the discrete adapter.
#[cfg(target_os = "linux")]
fn reference_exposes_nvidia(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    instance_version: u32,
) -> bool {
    let properties = unsafe { instance.get_physical_device_properties(physical) };
    if properties.vendor_id != 0x10de
        || properties.device_type != vk::PhysicalDeviceType::DISCRETE_GPU
    {
        return false;
    }
    let queues = unsafe { instance.get_physical_device_queue_family_properties(physical) };
    if queues
        .first()
        .is_none_or(|q| q.queue_count == 0 || !q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
    {
        return false;
    }
    let Ok(extensions) = (unsafe { instance.enumerate_device_extension_properties(physical) })
    else {
        return false;
    };
    let version = properties.api_version.min(instance_version);
    if version < vk::API_VERSION_1_1
        && (!has_extension(&extensions, khr::maintenance1::NAME)
            || !has_extension(&extensions, khr::storage_buffer_storage_class::NAME))
    {
        return false;
    }
    if instance_version >= vk::API_VERSION_1_1
        && (version >= vk::API_VERSION_1_2
            || has_extension(&extensions, khr::driver_properties::NAME))
    {
        let mut driver = vk::PhysicalDeviceDriverProperties::default();
        let mut queried = vk::PhysicalDeviceProperties2::default().push_next(&mut driver);
        unsafe {
            instance.get_physical_device_properties2(physical, &mut queried);
        }
        conformant(Some(&driver))
    } else {
        true
    }
}

// Follow the actual reference's known timeline-driver exclusions. Arm's old
// proprietary releases leak on signals; unknown release strings are unsafe.
fn arm_timeline_fixed(info: &str) -> bool {
    let Some(release) = info.strip_prefix("v1.") else {
        return false;
    };
    let Some((number, min)) = release
        .strip_prefix('r')
        .map(|n| (n, 46))
        .or_else(|| release.strip_prefix('g').map(|n| (n, 24)))
    else {
        return false;
    };
    number
        .split_once('p')
        .is_some_and(|(n, _)| n.parse::<u32>().is_ok_and(|n| n >= min))
}

fn timeline_allowed(vendor: u32, driver: Option<&vk::PhysicalDeviceDriverProperties<'_>>) -> bool {
    vendor != 0x10002 // VK_VENDOR_ID_VSI, not a PCI vendor ID.
        && driver.is_none_or(|driver| match driver.driver_id {
            vk::DriverId::IMAGINATION_PROPRIETARY => false,
            vk::DriverId::ARM_PROPRIETARY => driver.driver_info_as_c_str().ok()
                .and_then(|info| info.to_str().ok()).is_some_and(arm_timeline_fixed),
            _ => true,
        })
}

fn completion_kind(
    api_version: u32,
    extension: bool,
    feature: bool,
    allowed: bool,
) -> CompletionKind {
    if !allowed || !feature {
        CompletionKind::Fences
    } else if api_version >= vk::API_VERSION_1_2 {
        CompletionKind::Core
    } else if extension {
        CompletionKind::Extension
    } else {
        CompletionKind::Fences
    }
}

fn limits_supported(limits: &vk::PhysicalDeviceLimits) -> bool {
    // Aligned mapped allocations rely on power-of-two atoms, and the native
    // pipeline has two descriptor sets and a 64-byte camera push constant.
    // These are the actual graphics requirements, not unrelated WebGPU
    // compute/storage-buffer limits.
    limits.min_uniform_buffer_offset_alignment.is_power_of_two()
        && limits.min_storage_buffer_offset_alignment.is_power_of_two()
        && limits.non_coherent_atom_size.is_power_of_two()
        && limits.max_push_constants_size >= 64
        && limits.max_vertex_input_attributes >= 16
        && limits.max_vertex_input_bindings >= 2
        && limits.max_vertex_input_binding_stride >= 176
        && limits.max_vertex_input_attribute_offset >= 160
        && limits.max_bound_descriptor_sets >= 2
        && limits.max_per_stage_descriptor_samplers >= 2
        && limits.max_per_stage_descriptor_sampled_images >= 6
        && limits.max_per_stage_descriptor_uniform_buffers >= 2
        && limits.max_per_stage_resources >= 10
        && limits.max_descriptor_set_samplers >= 2
        && limits.max_descriptor_set_sampled_images >= 6
        && limits.max_descriptor_set_uniform_buffers >= 2
        && limits.max_uniform_buffer_range >= 32
}

fn memory_supported(memory: &vk::PhysicalDeviceMemoryProperties) -> bool {
    let types = &memory.memory_types[..memory.memory_type_count as usize];
    let has = |flag| types.iter().any(|ty| ty.property_flags.contains(flag));
    has(vk::MemoryPropertyFlags::DEVICE_LOCAL) && has(vk::MemoryPropertyFlags::HOST_VISIBLE)
}

fn require_formats(
    surface_format: vk::Format,
    surface_usage: vk::ImageUsageFlags,
    mut features: impl FnMut(vk::Format) -> vk::FormatFeatureFlags,
) -> Result<()> {
    use vk::{Format as F, FormatFeatureFlags as Q};
    let sampled = Q::SAMPLED_IMAGE | Q::SAMPLED_IMAGE_FILTER_LINEAR | Q::TRANSFER_DST;
    let color = Q::COLOR_ATTACHMENT | Q::COLOR_ATTACHMENT_BLEND;
    let depth = Q::DEPTH_STENCIL_ATTACHMENT;
    let surface_features = color
        | if surface_usage.contains(vk::ImageUsageFlags::TRANSFER_SRC) {
            Q::TRANSFER_SRC
        } else {
            Q::empty()
        };
    let mut check = |format, flags: Q| -> Result<()> {
        let available = features(format);
        if available.contains(flags) {
            Ok(())
        } else {
            Err(format!("format {format:?} lacks {:?}", flags & !available).into())
        }
    };
    // The selected surface can also be one of the required offscreen formats.
    // Query each format exactly once, including when RGBA8/float is selected.
    let mut surface_checked = false;
    for (format, mut flags) in [
        (F::R8_UNORM, sampled),
        (F::R8G8B8A8_UNORM, sampled | color),
        (F::R16G16B16A16_SFLOAT, sampled | color),
        (F::D16_UNORM, depth),
        (F::D32_SFLOAT, depth),
    ] {
        if format == surface_format {
            flags |= surface_features;
            surface_checked = true;
        }
        check(format, flags)?;
    }
    if !surface_checked {
        check(surface_format, surface_features)?;
    }
    Ok(())
}

fn probe(
    instance: &Instance,
    surface_api: &surface::Instance,
    surface: vk::SurfaceKHR,
    physical: vk::PhysicalDevice,
    properties: vk::PhysicalDeviceProperties,
    instance_version: u32,
    force_fences: bool,
    optimus_hybrid: bool,
) -> Result<Adapter> {
    let version = properties.api_version.min(instance_version);
    if version < vk::API_VERSION_1_1 {
        return Err("native SPIR-V and memory requirements2 need Vulkan 1.1".into());
    }
    if !limits_supported(&properties.limits) {
        return Err("native graphics pipeline or alignment limits unavailable".into());
    }
    let queues = unsafe { instance.get_physical_device_queue_family_properties(physical) };
    if queues
        .first()
        .is_none_or(|q| q.queue_count == 0 || !q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
    {
        return Err("queue family zero has no graphics queue".into());
    }
    if !unsafe { surface_api.get_physical_device_surface_support(physical, 0, surface)? } {
        return Err("queue family zero cannot present to this surface".into());
    }
    let extensions = unsafe { instance.enumerate_device_extension_properties(physical)? };
    if !has_extension(&extensions, swapchain::NAME) {
        return Err("VK_KHR_swapchain unavailable".into());
    }
    let has_driver =
        version >= vk::API_VERSION_1_2 || has_extension(&extensions, khr::driver_properties::NAME);
    let has_pci = has_extension(&extensions, ash::ext::pci_bus_info::NAME);
    let mut driver = vk::PhysicalDeviceDriverProperties::default();
    let mut pci = vk::PhysicalDevicePCIBusInfoPropertiesEXT::default();
    if has_driver || has_pci {
        let mut queried = vk::PhysicalDeviceProperties2::default();
        if has_driver {
            queried = queried.push_next(&mut driver);
        }
        if has_pci {
            queried = queried.push_next(&mut pci);
        }
        unsafe {
            instance.get_physical_device_properties2(physical, &mut queried);
        }
    }
    // These are retained property values, not a retained Vulkan pNext chain.
    driver.p_next = std::ptr::null_mut();
    pci.p_next = std::ptr::null_mut();
    let driver = has_driver.then_some(driver);
    // The reference omits an all-zero (bus/device) report. Record PCI topology
    // when available to distinguish two identical adapters in diagnostics.
    let pci = (has_pci && (pci.pci_bus != 0 || pci.pci_device != 0)).then_some(pci);
    if !conformant(driver.as_ref()) {
        return Err("driver reports no Vulkan conformance (reference excludes it)".into());
    }
    if optimus_blocks_presentation(optimus_hybrid, &properties, driver.as_ref()) {
        return Err(
            "Intel Mesa before 21.2 cannot present with NVIDIA Optimus (reference workaround)"
                .into(),
        );
    }
    let caps = unsafe { surface_api.get_physical_device_surface_capabilities(physical, surface)? };
    let formats = unsafe { surface_api.get_physical_device_surface_formats(physical, surface)? };
    let modes =
        unsafe { surface_api.get_physical_device_surface_present_modes(physical, surface)? };
    let (format, _, _) = surface_contract(caps, &formats, &modes)?;
    require_formats(format, caps.supported_usage_flags, |format| unsafe {
        instance.get_physical_device_format_properties(physical, format)
    }.optimal_tiling_features)?;
    let memory = unsafe { instance.get_physical_device_memory_properties(physical) };
    if !memory_supported(&memory) {
        return Err("required device-local or host-visible memory unavailable".into());
    }
    let timeline_ext = has_extension(&extensions, khr::timeline_semaphore::NAME);
    let allowed = !force_fences && timeline_allowed(properties.vendor_id, driver.as_ref());
    let feature = if allowed && (version >= vk::API_VERSION_1_2 || timeline_ext) {
        let mut timeline = vk::PhysicalDeviceTimelineSemaphoreFeatures::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut timeline);
        unsafe {
            instance.get_physical_device_features2(physical, &mut features);
        }
        timeline.timeline_semaphore == vk::TRUE
    } else {
        false
    };
    Ok(Adapter {
        physical,
        properties,
        memory,
        driver,
        pci,
        completion: completion_kind(version, timeline_ext, feature, allowed),
        portability_subset: has_extension(&extensions, khr::portability_subset::NAME),
    })
}

pub(super) fn select(
    instance: &Instance,
    surface_api: &surface::Instance,
    surface: vk::SurfaceKHR,
    instance_version: u32,
    force_fences: bool,
    has_nv_optimus: bool,
) -> Result<Adapter> {
    let devices = unsafe { instance.enumerate_physical_devices()? };
    #[cfg(target_os = "linux")]
    let optimus_hybrid = has_nv_optimus
        && devices
            .iter()
            .copied()
            .any(|device| reference_exposes_nvidia(instance, device, instance_version));
    #[cfg(not(target_os = "linux"))]
    let optimus_hybrid = {
        let _ = has_nv_optimus;
        false
    };
    let mut best: Option<Adapter> = None;
    let mut rejected = String::new();
    for physical in devices {
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        if !preferred_to(
            properties.device_type,
            best.as_ref().map(|a| a.properties.device_type),
        ) {
            continue;
        }
        match probe(
            instance,
            surface_api,
            surface,
            physical,
            properties,
            instance_version,
            force_fences,
            optimus_hybrid,
        ) {
            Ok(adapter) => best = Some(adapter),
            Err(error) => {
                // These represent failure of the shared surface or system,
                // not an incompatible adapter. Preserve the original error.
                if error.downcast_ref::<vk::Result>().is_some_and(|e| {
                    matches!(
                        *e,
                        vk::Result::ERROR_SURFACE_LOST_KHR
                            | vk::Result::ERROR_OUT_OF_HOST_MEMORY
                            | vk::Result::ERROR_DEVICE_LOST
                    )
                }) {
                    return Err(error);
                }
                use std::fmt::Write;
                let name = properties
                    .device_name_as_c_str()
                    .map_or_else(|_| "?".into(), CStr::to_string_lossy);
                let _ = write!(rejected, "; {name}: {error}");
                deadlib_log::debug!("Native Vulkan adapter rejected: {name}: {error}");
            }
        }
    }
    best.ok_or_else(|| {
        format!("no compatible native Vulkan graphics/present adapter{rejected}").into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimus_workaround_matches_reference_on_old_intel_mesa_only() {
        for (info, old) in [
            ("Mesa 20.3.4", true),
            ("Mesa 21.1.9", true),
            ("Mesa 21.2.0", false),
            ("Mesa 25.1.0-devel", false),
            ("Intel Mesa unknown", true),
            ("Mesa 21", true),
            ("Intel 610.88", false),
        ] {
            assert_eq!(old_intel_mesa(info), old);
        }
        let mut properties = vk::PhysicalDeviceProperties {
            device_type: vk::PhysicalDeviceType::INTEGRATED_GPU,
            vendor_id: 0x8086,
            ..Default::default()
        };
        let mut driver = vk::PhysicalDeviceDriverProperties::default();
        for (dst, byte) in driver.driver_info.iter_mut().zip(b"Mesa 21.1.0") {
            *dst = *byte as _;
        }
        assert!(optimus_blocks_presentation(
            true,
            &properties,
            Some(&driver)
        ));
        assert!(!optimus_blocks_presentation(
            false,
            &properties,
            Some(&driver)
        ));
        assert!(!optimus_blocks_presentation(true, &properties, None));
        properties.vendor_id = 0x1002;
        assert!(!optimus_blocks_presentation(
            true,
            &properties,
            Some(&driver)
        ));
        properties.vendor_id = 0x8086;
        properties.device_type = vk::PhysicalDeviceType::DISCRETE_GPU;
        assert!(!optimus_blocks_presentation(
            true,
            &properties,
            Some(&driver)
        ));
    }

    #[test]
    fn high_performance_selection_matches_stable_reference_order() {
        use vk::PhysicalDeviceType as T;
        let kinds = [
            T::CPU,
            T::VIRTUAL_GPU,
            T::OTHER,
            T::INTEGRATED_GPU,
            T::DISCRETE_GPU,
            T::DISCRETE_GPU,
        ];
        // Exhaustive eligible subsets and all rotations exercise equal ranks,
        // unsupported first candidates, and Other preferred over Virtual.
        for shift in 0..kinds.len() {
            for mask in 0..(1 << kinds.len()) {
                let candidates = kinds
                    .iter()
                    .cycle()
                    .skip(shift)
                    .take(kinds.len())
                    .copied()
                    .enumerate();
                let mut reference = candidates
                    .clone()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .collect::<Vec<_>>();
                reference.sort_by_key(|(_, kind)| match *kind {
                    T::DISCRETE_GPU => 1,
                    T::INTEGRATED_GPU => 2,
                    T::OTHER => 3,
                    T::VIRTUAL_GPU => 4,
                    _ => 5,
                });
                let mut best = None;
                for (index, kind) in candidates {
                    if preferred_to(kind, best.map(|(_, k)| k)) && mask & (1 << index) != 0 {
                        best = Some((index, kind));
                    }
                }
                assert_eq!(best, reference.first().copied());
            }
        }
    }

    #[test]
    fn completion_negotiation_respects_core_extension_feature_and_driver() {
        for api in [
            vk::API_VERSION_1_1,
            vk::API_VERSION_1_2,
            vk::API_VERSION_1_3,
        ] {
            for ext in [false, true] {
                for feature in [false, true] {
                    for allowed in [false, true] {
                        let expect = if !feature || !allowed {
                            CompletionKind::Fences
                        } else if api >= vk::API_VERSION_1_2 {
                            CompletionKind::Core
                        } else if ext {
                            CompletionKind::Extension
                        } else {
                            CompletionKind::Fences
                        };
                        assert_eq!(completion_kind(api, ext, feature, allowed), expect);
                    }
                }
            }
        }
        for (info, fixed) in [
            ("v1.r45p0", false),
            ("v1.r46p0", true),
            ("v1.g23p0", false),
            ("v1.g24p0", true),
            ("v1.r46", false),
            ("v1.rp0", false),
            ("unknown", false),
            ("v1.r100p0", true),
        ] {
            assert_eq!(arm_timeline_fixed(info), fixed);
        }
        assert!(!timeline_allowed(0x10002, None));
        let driver = vk::PhysicalDeviceDriverProperties::default()
            .driver_id(vk::DriverId::IMAGINATION_PROPRIETARY);
        assert!(!timeline_allowed(0, Some(&driver)));
        let driver =
            vk::PhysicalDeviceDriverProperties::default().driver_id(vk::DriverId::MOLTENVK);
        assert!(conformant(Some(&driver)));
        let driver =
            vk::PhysicalDeviceDriverProperties::default().driver_id(vk::DriverId::ARM_PROPRIETARY);
        assert!(!conformant(Some(&driver)));
        assert!(!timeline_allowed(0, Some(&driver)));
        assert!(conformant(None));
    }

    #[test]
    fn renderer_limits_and_memory_contract_are_checked_before_device_open() {
        let mut limits = vk::PhysicalDeviceLimits {
            min_uniform_buffer_offset_alignment: 256,
            min_storage_buffer_offset_alignment: 256,
            non_coherent_atom_size: 64,
            max_push_constants_size: 64,
            max_vertex_input_attributes: 16,
            max_vertex_input_bindings: 2,
            max_vertex_input_binding_stride: 176,
            max_vertex_input_attribute_offset: 160,
            max_bound_descriptor_sets: 2,
            max_per_stage_descriptor_samplers: 2,
            max_per_stage_descriptor_sampled_images: 6,
            max_per_stage_descriptor_uniform_buffers: 2,
            max_per_stage_resources: 10,
            max_descriptor_set_samplers: 2,
            max_descriptor_set_sampled_images: 6,
            max_descriptor_set_uniform_buffers: 2,
            max_uniform_buffer_range: 32,
            ..Default::default()
        };
        assert!(limits_supported(&limits));
        limits.max_vertex_input_attributes = 15;
        assert!(!limits_supported(&limits));
        limits.max_vertex_input_attributes = 16;
        limits.non_coherent_atom_size = 63;
        assert!(!limits_supported(&limits));
        limits.non_coherent_atom_size = 64;
        limits.max_push_constants_size = 63;
        assert!(!limits_supported(&limits));
        limits.max_push_constants_size = 64;
        limits.max_per_stage_descriptor_sampled_images = 5;
        assert!(!limits_supported(&limits));
        let mut memory = vk::PhysicalDeviceMemoryProperties {
            memory_type_count: 2,
            ..Default::default()
        };
        memory.memory_types[0].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        assert!(!memory_supported(&memory));
        memory.memory_types[1].property_flags = vk::MemoryPropertyFlags::HOST_VISIBLE;
        assert!(memory_supported(&memory)); // coherent memory is optional.
        memory.memory_type_count = 1;
        assert!(!memory_supported(&memory));
        memory.memory_types[0].property_flags |= vk::MemoryPropertyFlags::HOST_VISIBLE;
        assert!(memory_supported(&memory)); // UMA may expose a single type.
    }

    #[test]
    fn required_format_queries_cover_video_float_aft_depth_and_readback() {
        use vk::{Format as F, FormatFeatureFlags as Q, ImageUsageFlags as U};
        let sampled = Q::SAMPLED_IMAGE | Q::SAMPLED_IMAGE_FILTER_LINEAR | Q::TRANSFER_DST;
        let color = Q::COLOR_ATTACHMENT | Q::COLOR_ATTACHMENT_BLEND;
        let available = |format| match format {
            F::R8_UNORM => sampled,
            F::R8G8B8A8_UNORM | F::R16G16B16A16_SFLOAT => sampled | color,
            F::D16_UNORM | F::D32_SFLOAT => Q::DEPTH_STENCIL_ATTACHMENT,
            F::B8G8R8A8_UNORM => color | Q::TRANSFER_SRC,
            _ => Q::empty(),
        };
        for surface in [F::R8G8B8A8_UNORM, F::R16G16B16A16_SFLOAT, F::B8G8R8A8_UNORM] {
            let mut seen = Vec::new();
            require_formats(surface, U::COLOR_ATTACHMENT, |format| {
                assert!(!seen.contains(&format));
                seen.push(format);
                available(format)
            })
            .unwrap();
            assert_eq!(seen.len(), if surface == F::B8G8R8A8_UNORM { 6 } else { 5 });
        }
        assert!(
            require_formats(
                F::R8G8B8A8_UNORM,
                U::COLOR_ATTACHMENT | U::TRANSFER_SRC,
                available
            )
            .is_err()
        );
        assert!(
            require_formats(
                F::B8G8R8A8_UNORM,
                U::COLOR_ATTACHMENT | U::TRANSFER_SRC,
                available
            )
            .is_ok()
        );
        for (format, missing) in [
            (F::R8_UNORM, Q::SAMPLED_IMAGE_FILTER_LINEAR),
            (F::R16G16B16A16_SFLOAT, Q::COLOR_ATTACHMENT_BLEND),
            (F::D32_SFLOAT, Q::DEPTH_STENCIL_ATTACHMENT),
        ] {
            assert!(
                require_formats(F::B8G8R8A8_UNORM, U::COLOR_ATTACHMENT, |f| {
                    if f == format {
                        available(f) & !missing
                    } else {
                        available(f)
                    }
                })
                .is_err()
            );
        }
    }
}
