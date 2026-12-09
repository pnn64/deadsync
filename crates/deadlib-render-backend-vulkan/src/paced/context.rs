//! Native Vulkan instance, surface, device and memory ownership.
use super::{
    adapter::{self, CompletionKind},
    memory::{Allocation, Allocator, Request},
};
use crate::native_surface;
use ash::{
    Device, Entry, Instance,
    ext::debug_utils,
    khr::{surface, swapchain, timeline_semaphore},
    vk::{self, Handle},
};
use deadlib_render_backend_vulkan_preview::interop::{self, ModernPresentation};
use deadlib_render_core::VulkanInstanceNames;
use deadlib_window::{
    raw_window_handle::{HasDisplayHandle, HasWindowHandle},
    window::Window,
};
use std::{
    error::Error,
    ffi::{CStr, c_void},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

pub(super) type Result<T> = std::result::Result<T, Box<dyn Error>>;
static VALIDATION_ERRORS: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn debug_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _: *mut c_void,
) -> vk::Bool32 {
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        VALIDATION_ERRORS.fetch_add(1, Ordering::Relaxed);
        if !data.is_null() {
            // SAFETY: Vulkan supplies this callback data and an associated
            // null-terminated message for the duration of the call.
            let msg = unsafe { CStr::from_ptr((*data).p_message) };
            eprintln!("native-wsi validation: {}", msg.to_string_lossy());
        }
    }
    vk::FALSE
}

#[cfg(test)]
pub(super) fn reset_validation_errors() {
    VALIDATION_ERRORS.store(0, Ordering::Relaxed);
}
#[cfg(test)]
pub(super) fn validation_errors() -> usize {
    VALIDATION_ERRORS.load(Ordering::Relaxed)
}

pub(super) enum CompletionApi {
    TimelineCore,
    TimelineKhr(timeline_semaphore::Device),
    Fences,
}
impl CompletionApi {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::TimelineCore => "timeline-core",
            Self::TimelineKhr(_) => "timeline-khr",
            Self::Fences => "fence-pool",
        }
    }
    pub(super) fn has_timeline(&self) -> bool {
        !matches!(self, Self::Fences)
    }
}

pub(super) struct Context {
    // Keep the dynamically loaded instance functions and the native window
    // alive until every dependent Vulkan handle has been destroyed.
    _entry: Entry,
    pub(super) instance: Instance,
    pub(super) surface_api: surface::Instance,
    surface: Mutex<Option<native_surface::CreatedSurface>>,
    device: Option<Device>,
    pub(super) physical: vk::PhysicalDevice,
    pub(super) queue: vk::Queue,
    pub(super) family: u32,
    pub(super) properties: vk::PhysicalDeviceProperties,
    memory_properties: vk::PhysicalDeviceMemoryProperties,
    memory: Mutex<Allocator>,
    pub(super) completion: CompletionApi,
    pub(super) preview_requested: bool,
    modern_present: Option<ModernPresentation>,
    #[cfg(test)]
    pub(super) validation_enabled: bool,
    debug: Option<(debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    _window: Arc<Window>,
}

fn modern_error(error: deadlib_render_backend_vulkan_preview::Error) -> Box<dyn Error> {
    match error {
        deadlib_render_backend_vulkan_preview::Error::Vulkan { code, .. } => {
            vk::Result::from_raw(code).into()
        }
        other => other.into(),
    }
}
impl Context {
    #[cfg(test)]
    pub(super) fn new(
        window: Arc<Window>,
        force_fences: bool,
        validation: bool,
    ) -> Result<Arc<Self>> {
        Self::new_with_instance_names(
            window,
            force_fences,
            validation,
            VulkanInstanceNames::default(),
        )
    }

    pub(super) fn new_with_instance_names(
        window: Arc<Window>,
        force_fences: bool,
        validation: bool,
        names: VulkanInstanceNames<'_>,
    ) -> Result<Arc<Self>> {
        Self::new_with_mode(window, force_fences, validation, names, false)
    }
    pub(super) fn new_preview(
        window: Arc<Window>,
        force_fences: bool,
        validation: bool,
        names: VulkanInstanceNames<'_>,
    ) -> Result<Arc<Self>> {
        Self::new_with_mode(window, force_fences, validation, names, true)
    }
    fn new_with_mode(
        window: Arc<Window>,
        force_fences: bool,
        validation: bool,
        names: VulkanInstanceNames<'_>,
        preview_requested: bool,
    ) -> Result<Arc<Self>> {
        let entry = unsafe { Entry::load()? };
        let loader_version =
            unsafe { entry.try_enumerate_instance_version()? }.unwrap_or(vk::API_VERSION_1_0);
        if loader_version < vk::API_VERSION_1_1 {
            return Err("Vulkan requires a Vulkan 1.1 loader".into());
        }
        let api_version = loader_version.min(vk::API_VERSION_1_3);
        let mut base = native_surface::InstanceExtensions::new(window.display_handle()?.as_raw())?;
        let mut flags = vk::InstanceCreateFlags::empty();
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            base.push(ash::khr::portability_enumeration::NAME);
            flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
        }
        let mut extensions = base.as_slice().to_vec();
        let layer = c"VK_LAYER_KHRONOS_validation";
        let instance_layers = if validation || cfg!(target_os = "linux") {
            unsafe { entry.enumerate_instance_layer_properties()? }
        } else {
            Vec::new()
        };
        let has_layer = |name: &CStr| {
            instance_layers
                .iter()
                .any(|l| l.layer_name_as_c_str().is_ok_and(|n| n == name))
        };
        let validation_enabled = validation && has_layer(layer);
        let has_nv_optimus = cfg!(target_os = "linux") && has_layer(c"VK_LAYER_NV_optimus");
        let instance_exts = unsafe { entry.enumerate_instance_extension_properties(None)? };
        let instance_has = |name: &CStr| {
            instance_exts
                .iter()
                .any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name))
        };
        for &name in &extensions {
            // InstanceExtensions supplies static null-terminated Vulkan names.
            let name = unsafe { CStr::from_ptr(name) };
            if !instance_has(name) {
                return Err(format!(
                    "required Vulkan instance extension {} unavailable",
                    name.to_string_lossy()
                )
                .into());
            }
        }
        // Preview-only instance extension. Older validation layers do not
        // understand the rev-3 extension and continue validating legacy WSI.
        let preview_probe = preview_requested
            && instance_has(interop::SURFACE_CAPABILITIES_EXTENSION)
            && (!validation_enabled
                || instance_layers.iter().any(|l| {
                    l.layer_name_as_c_str().is_ok_and(|n| n == layer)
                        && l.spec_version >= interop::MIN_VALIDATION_VERSION
                }));
        if preview_probe {
            extensions.push(interop::SURFACE_CAPABILITIES_EXTENSION.as_ptr());
        }
        // Match the reference's optional surface color-space exposure.
        if instance_has(ash::ext::swapchain_colorspace::NAME) {
            extensions.push(ash::ext::swapchain_colorspace::NAME.as_ptr());
        }
        let debug_enabled = validation_enabled
            && instance_exts.iter().any(|e| {
                e.extension_name_as_c_str()
                    .is_ok_and(|n| n == debug_utils::NAME)
            });
        if debug_enabled {
            extensions.push(debug_utils::NAME.as_ptr());
        }
        if validation && !debug_enabled {
            return Err("requested Vulkan validation/debug messenger unavailable".into());
        }
        let sync_validation = validation_enabled
            && unsafe { entry.enumerate_instance_extension_properties(Some(layer))? }
                .iter()
                .any(|e| {
                    e.extension_name_as_c_str()
                        .is_ok_and(|n| n == ash::ext::validation_features::NAME)
                });
        if sync_validation {
            extensions.push(ash::ext::validation_features::NAME.as_ptr());
        }
        let validation_modes = [vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION];
        let mut validation_features =
            vk::ValidationFeaturesEXT::default().enabled_validation_features(&validation_modes);
        let layer_ptrs = [layer.as_ptr()];
        let app = application_info(names, api_version);
        let mut info = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&extensions)
            .enabled_layer_names(&layer_ptrs[..usize::from(validation_enabled)])
            .flags(flags);
        if sync_validation {
            info = info.push_next(&mut validation_features);
        }
        let instance = unsafe { entry.create_instance(&info, None)? };
        let surface_api = surface::Instance::new(&entry, &instance);
        // From this point the partially initialized context owns every live
        // handle, so errors clean up in the same order as a normal shutdown.
        let mut context = Self {
            _entry: entry,
            instance,
            surface_api,
            surface: Mutex::new(None),
            device: None,
            physical: vk::PhysicalDevice::null(),
            queue: vk::Queue::null(),
            family: 0,
            properties: vk::PhysicalDeviceProperties::default(),
            memory_properties: vk::PhysicalDeviceMemoryProperties::default(),
            memory: Mutex::new(Allocator::default()),
            completion: CompletionApi::Fences,
            preview_requested,
            modern_present: None,
            #[cfg(test)]
            validation_enabled,
            debug: None,
            _window: window,
        };
        if debug_enabled {
            let api = debug_utils::Instance::new(&context._entry, &context.instance);
            let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
                .message_severity(
                    vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                        | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
                )
                .message_type(
                    vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                        | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                        | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
                )
                .pfn_user_callback(Some(debug_callback));
            let messenger = unsafe { api.create_debug_utils_messenger(&info, None)? };
            context.debug = Some((api, messenger));
        }
        *context.surface.get_mut().unwrap() = Some(unsafe {
            native_surface::create_surface(
                &context._entry,
                &context.instance,
                context._window.display_handle()?.as_raw(),
                context._window.window_handle()?.as_raw(),
            )?
        });
        let selected = adapter::select(
            &context.instance,
            &context.surface_api,
            context.surface(),
            api_version,
            force_fences,
            has_nv_optimus,
        )?;
        let physical = selected.physical;
        let props = selected.properties;
        context.physical = physical;
        context.properties = props;
        context.memory_properties = selected.memory;
        if preview_probe {
            let available = unsafe {
                context
                    .instance
                    .enumerate_device_extension_properties(physical)?
            };
            if interop::supports_device_extensions(|name| {
                available
                    .iter()
                    .find(|ext| ext.extension_name_as_c_str().is_ok_and(|n| n == name))
                    .map_or(0, |ext| ext.spec_version)
            }) {
                // Both caller handles belong to the instance retained by Context.
                context.modern_present = unsafe {
                    ModernPresentation::probe(
                        physical.as_raw() as usize as *mut c_void,
                        context.surface().as_raw(),
                        |name| {
                            context
                                ._entry
                                .get_instance_proc_addr(context.instance.handle(), name.as_ptr())
                                .map_or(std::ptr::null(), |f| f as *const c_void)
                        },
                    )
                }
                .map_err(modern_error)?;
            }
        }
        if preview_requested {
            if context.modern_present.is_some() {
                deadlib_log::info!("Vulkan (Preview): modern presentation driver path enabled");
            } else {
                deadlib_log::warn!(
                    "Vulkan (Preview): modern presentation unsupported; retaining native legacy WSI"
                );
            }
        }
        let enable_timeline = selected.completion != CompletionKind::Fences;
        let mut device_exts = [swapchain::NAME.as_ptr(); 6];
        let mut extension_count = 1;
        if selected.portability_subset {
            device_exts[extension_count] = ash::khr::portability_subset::NAME.as_ptr();
            extension_count += 1;
        }
        if selected.completion == CompletionKind::Extension {
            device_exts[extension_count] = timeline_semaphore::NAME.as_ptr();
            extension_count += 1;
        }
        if context.modern_present.is_some() {
            for name in interop::DEVICE_EXTENSIONS {
                device_exts[extension_count] = name.as_ptr();
                extension_count += 1;
            }
        }
        let priorities = [1.0];
        let queue_info = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(0)
            .queue_priorities(&priorities)];
        let mut timeline_feature = vk::PhysicalDeviceTimelineSemaphoreFeatures::default()
            .timeline_semaphore(enable_timeline);
        let mut create = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_info)
            .enabled_extension_names(&device_exts[..extension_count]);
        if enable_timeline {
            create = create.push_next(&mut timeline_feature);
        }
        let device = if let Some(modern) = context.modern_present {
            // The stack feature chain is consumed synchronously; the
            // existing timeline feature remains chained as its tail.
            unsafe {
                modern.with_device_features(create.p_next, |head| {
                    let mut info = create;
                    info.p_next = head;
                    context.instance.create_device(physical, &info, None)
                })?
            }
        } else {
            unsafe { context.instance.create_device(physical, &create, None)? }
        };
        context.queue = unsafe { device.get_device_queue(0, 0) };
        context.completion = match selected.completion {
            CompletionKind::Core => CompletionApi::TimelineCore,
            CompletionKind::Extension => CompletionApi::TimelineKhr(
                timeline_semaphore::Device::new(&context.instance, &device),
            ),
            CompletionKind::Fences => CompletionApi::Fences,
        };
        context.device = Some(device);
        let device_name = props.device_name_as_c_str()?.to_string_lossy();
        let driver_name = selected
            .driver
            .as_ref()
            .and_then(|d| d.driver_name_as_c_str().ok())
            .map_or_else(|| "?".into(), CStr::to_string_lossy);
        let driver_info = selected
            .driver
            .as_ref()
            .and_then(|d| d.driver_info_as_c_str().ok())
            .map_or_else(|| "?".into(), CStr::to_string_lossy);
        let pci = selected.pci.map_or_else(
            || "?".to_owned(),
            |p| {
                format!(
                    "{:04x}:{:02x}:{:02x}.{}",
                    p.pci_domain, p.pci_bus, p.pci_device, p.pci_function
                )
            },
        );
        println!(
            "native-wsi context adapter={} api={}.{} family={} completion={} validation={} sync_validation={} vendor=0x{:04x} device=0x{:04x} pci={} driver={} driver_info={}",
            device_name,
            vk::api_version_major(props.api_version),
            vk::api_version_minor(props.api_version),
            context.family,
            context.completion.name(),
            validation_enabled,
            sync_validation,
            props.vendor_id,
            props.device_id,
            pci,
            driver_name,
            driver_info
        );
        deadlib_log::info!(
            "Vulkan adapter: {} [{}], driver {}, vendor=0x{:04x}, device=0x{:04x}, PCI {}, type={:?}, queue family={}, completion={}",
            device_name,
            driver_name,
            driver_info,
            props.vendor_id,
            props.device_id,
            pci,
            props.device_type,
            context.family,
            context.completion.name()
        );
        Ok(Arc::new(context))
    }

    pub(super) fn device(&self) -> &Device {
        self.device.as_ref().expect("live native device")
    }
    pub(super) fn surface(&self) -> vk::SurfaceKHR {
        self.surface
            .lock()
            .unwrap()
            .as_ref()
            .expect("live native surface")
            .handle
    }
    pub(super) fn allocate(&self, request: Request) -> Result<Allocation> {
        self.memory.lock().unwrap().allocate(
            self.device(),
            &self.memory_properties,
            &self.properties.limits,
            request,
        )
    }
    pub(super) fn release(&self, allocation: Allocation) {
        self.memory
            .lock()
            .unwrap()
            .release(self.device(), allocation)
    }
    #[cfg(test)]
    pub(super) fn memory_stats(&self) -> super::memory::MemoryStats {
        self.memory.lock().unwrap().stats()
    }
    pub(super) fn has_surface(&self) -> bool {
        self.surface.lock().unwrap().is_some()
    }
    pub(super) fn modern_swapchain_flags(&self) -> Result<vk::SwapchainCreateFlagsKHR> {
        let Some(modern) = self.modern_present else {
            return Ok(vk::SwapchainCreateFlagsKHR::empty());
        };
        let flags = unsafe {
            modern.swapchain_flags(
                self.physical.as_raw() as usize as *mut c_void,
                self.surface().as_raw(),
            )
        }
        .map_err(modern_error)?;
        Ok(vk::SwapchainCreateFlagsKHR::from_raw(flags))
    }
    pub(super) fn window_extent(&self) -> vk::Extent2D {
        let size = self._window.inner_size();
        vk::Extent2D {
            width: size.width,
            height: size.height,
        }
    }
    /// Caller has destroyed all swapchains associated with the old surface
    /// and waited for their use. Device-owned resources remain untouched.
    pub(super) fn recreate_surface(&self) -> Result<()> {
        let mut surface = self.surface.lock().unwrap();
        if let Some(old) = surface.take() {
            unsafe {
                self.surface_api.destroy_surface(old.handle, None);
            }
        }
        let next = unsafe {
            native_surface::create_surface(
                &self._entry,
                &self.instance,
                self._window.display_handle()?.as_raw(),
                self._window.window_handle()?.as_raw(),
            )?
        };
        let supported = unsafe {
            self.surface_api.get_physical_device_surface_support(
                self.physical,
                self.family,
                next.handle,
            )
        };
        match supported {
            Ok(true) => {
                *surface = Some(next);
                Ok(())
            }
            other => {
                unsafe {
                    self.surface_api.destroy_surface(next.handle, None);
                }
                match other {
                    Ok(false) => Err("recreated surface is not supported by selected queue".into()),
                    Err(e) => Err(e.into()),
                    Ok(true) => unreachable!(),
                }
            }
        }
    }
    pub(super) fn wait_idle(&self) -> Result<()> {
        unsafe { self.device().device_wait_idle()? };
        Ok(())
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: children retain an Arc<Context>; on the last release all
        // their Vulkan handles have been destroyed or retired. Handle
        // partial initialization as well as device loss.
        unsafe {
            if let Some(device) = self.device.take() {
                let _ = device.device_wait_idle();
                self.memory.get_mut().unwrap().destroy(&device);
                device.destroy_device(None);
            }
            if let Some(surface) = self.surface.get_mut().unwrap().take() {
                self.surface_api.destroy_surface(surface.handle, None);
            }
            if let Some((api, messenger)) = self.debug.take() {
                api.destroy_debug_utils_messenger(messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

fn application_info(names: VulkanInstanceNames<'_>, api_version: u32) -> vk::ApplicationInfo<'_> {
    vk::ApplicationInfo::default()
        .application_name(names.application_name)
        .application_version(vk::make_api_version(0, 1, 0, 0))
        .engine_name(names.engine_name)
        .engine_version(vk::make_api_version(0, 1, 0, 0))
        .api_version(api_version)
}

#[cfg(test)]
#[test]
fn application_info_uses_host_instance_names() {
    let app = std::ffi::CString::new("Planetarium").unwrap();
    let engine = std::ffi::CString::new("Observatory Engine").unwrap();
    let names = VulkanInstanceNames {
        application_name: app.as_c_str(),
        engine_name: engine.as_c_str(),
    };
    let info = application_info(names, vk::API_VERSION_1_1);
    assert_eq!(info.p_application_name, app.as_ptr());
    assert_eq!(info.p_engine_name, engine.as_ptr());
    assert_eq!(info.api_version, vk::API_VERSION_1_1);
    let names = VulkanInstanceNames::default();
    assert_eq!(names.application_name, c"Application");
    assert_eq!(names.engine_name, c"DeadLib");
}
