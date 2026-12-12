//! Exercise the real window-system Vulkan surface path and its lifetime.
//! Run on a Vulkan-capable desktop with `cargo run --release -p
//! deadlib-render-backend-vulkan --example surface_probe`.
#[path = "../src/native_surface.rs"]
mod native_surface;

#[path = "../src/api.rs"]
#[allow(dead_code)]
mod api;
#[path = "../src/vk.rs"]
mod vk;
use api::Entry;
use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, WebDisplayHandle},
    window::{Window, WindowId},
};

fn probe(window: &Window) {
    let display = window.display_handle().unwrap().as_raw();
    let native = window.window_handle().unwrap().as_raw();
    let mut extensions = native_surface::InstanceExtensions::new(display).unwrap();
    let mut flags = vk::InstanceCreateFlags::empty();
    if cfg!(target_os = "macos") {
        extensions.push(c"VK_KHR_portability_enumeration");
        flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
    }
    let entry = unsafe { Entry::load() }.expect("Vulkan loader");
    let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
    let info = vk::InstanceCreateInfo::default()
        .application_info(&app)
        .enabled_extension_names(extensions.as_slice())
        .flags(flags);
    let instance = unsafe { entry.create_instance(&info) }.unwrap();
    let loader = &instance;
    let devices = unsafe { instance.enumerate_physical_devices() }.unwrap();

    for _ in 0..32 {
        // SAFETY: the event loop keeps the native window alive. The surface
        // and any retained Metal layer are released before the instance.
        let created =
            unsafe { native_surface::create_surface(&entry, &instance, display, native) }.unwrap();
        let device = devices
            .iter()
            .copied()
            .find(|&device| {
                let families =
                    unsafe { instance.get_physical_device_queue_family_properties(device) };
                families.iter().enumerate().any(|(i, family)| {
                    family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                        && unsafe {
                            loader.get_physical_device_surface_support(
                                device,
                                i as u32,
                                created.handle,
                            )
                        }
                        .unwrap_or(false)
                })
            })
            .expect("graphics/presentation-capable Vulkan device");
        let formats =
            unsafe { loader.get_physical_device_surface_formats(device, created.handle) }.unwrap();
        let modes =
            unsafe { loader.get_physical_device_surface_present_modes(device, created.handle) }
                .unwrap();
        let caps =
            unsafe { loader.get_physical_device_surface_capabilities(device, created.handle) }
                .unwrap();
        assert!(!formats.is_empty());
        assert!(modes.contains(&vk::PresentModeKHR::FIFO));
        assert!(caps.min_image_count > 0);
        unsafe { loader.destroy_surface(created.handle) };
        drop(created);
    }
    // A mismatched display is rejected before any platform API call.
    let mismatch = unsafe {
        native_surface::create_surface(
            &entry,
            &instance,
            RawDisplayHandle::Web(WebDisplayHandle::new()),
            native,
        )
    };
    assert_eq!(
        mismatch.err(),
        Some(vk::Result::ERROR_EXTENSION_NOT_PRESENT)
    );

    #[cfg(windows)]
    if let deadlib_window::raw_window_handle::RawWindowHandle::Win32(mut handle) = native {
        handle.hinstance = None;
        let missing = unsafe {
            native_surface::create_surface(
                &entry,
                &instance,
                display,
                deadlib_window::raw_window_handle::RawWindowHandle::Win32(handle),
            )
        };
        assert_eq!(missing.err(), Some(vk::Result::ERROR_INITIALIZATION_FAILED));
    }
    unsafe { instance.destroy_instance() };
    println!("32 native Vulkan surfaces created, queried and destroyed; invalid handles rejected");
}

struct Probe;
impl ApplicationHandler for Probe {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("DeadSync Vulkan surface probe")
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(320, 240)),
            )
            .unwrap();
        probe(&window);
        event_loop.exit();
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}
}

fn main() {
    EventLoop::builder()
        .build()
        .unwrap()
        .run_app(&mut Probe)
        .unwrap();
}
