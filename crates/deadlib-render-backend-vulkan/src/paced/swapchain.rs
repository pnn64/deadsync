//! Native VkSwapchainKHR acquisition and presentation ownership.
//! No handle is borrowed from wgpu and no fixed three-frame ring is used.
use super::{
    context::{Context, Result},
    queue::QueueSync,
};
use crate::vk;
use deadlib_render_core::vulkan_surface_policy as surface_policy;
use deadlib_render_core::{PresentModePolicy, vulkan_surface_policy::Mode};
use std::sync::Arc;

const ACQUIRE_TIMEOUT_NS: u64 = 1_000_000_000;
#[cfg(feature = "offline-screenshot")]
const SURFACE_PREFERENCES: [vk::Format; 4] = [
    vk::Format::R8G8B8A8_UNORM,
    vk::Format::B8G8R8A8_UNORM,
    vk::Format::R8G8B8A8_SRGB,
    vk::Format::B8G8R8A8_SRGB,
];
#[cfg(not(feature = "offline-screenshot"))]
const SURFACE_PREFERENCES: [vk::Format; 4] = [
    vk::Format::B8G8R8A8_UNORM,
    vk::Format::R8G8B8A8_UNORM,
    vk::Format::B8G8R8A8_SRGB,
    vk::Format::R8G8B8A8_SRGB,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Acquired {
    pub(super) slot: usize,
    pub(super) image: usize,
    pub(super) suboptimal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AcquireOutcome {
    Frame(Acquired),
    Timeout,
    Outdated,
    Lost,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PresentOutcome {
    Presented,
    Suboptimal,
    Outdated,
    Lost,
}

#[derive(Clone, Copy, Debug)]
struct Active {
    frame: Acquired,
    submissions: usize,
}

/// A pure state machine shared by the actual Vulkan calls and deterministic
/// tests. The acquire slot and the image index are intentionally distinct.
struct FrameTracker {
    previous: Vec<u64>,
    next: usize,
    active: Option<Active>,
}
impl FrameTracker {
    fn new(count: usize) -> Self {
        Self {
            previous: vec![0; count],
            next: 0,
            active: None,
        }
    }
    fn next_slot(&self) -> Result<(usize, u64)> {
        if self.active.is_some() {
            return Err("previous surface frame is still acquired".into());
        }
        Ok((self.next, self.previous[self.next]))
    }
    fn acquired(&mut self, image: usize, suboptimal: bool) -> Result<Acquired> {
        let (slot, _) = self.next_slot()?;
        if image >= self.previous.len() {
            return Err("driver returned invalid swapchain image index".into());
        }
        let frame = Acquired {
            slot,
            image,
            suboptimal,
        };
        self.active = Some(Active {
            frame,
            submissions: 0,
        });
        self.next += 1;
        if self.next == self.previous.len() {
            self.next = 0;
        }
        Ok(frame)
    }
    fn submitting(&self) -> Result<Active> {
        self.active
            .ok_or_else(|| "no acquired surface frame".into())
    }
    fn submitted(&mut self, value: u64) {
        let active = self.active.as_mut().unwrap();
        self.previous[active.frame.slot] = value;
        active.submissions += 1;
    }
    fn presenting(&mut self) -> Result<Active> {
        let active = self.submitting()?;
        if active.submissions == 0 {
            return Err("present requires at least one surface submission".into());
        }
        // Reset before vkQueuePresentKHR, including its error paths.
        self.active = None;
        Ok(active)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Config {
    pub(super) format: vk::Format,
    pub(super) color_space: vk::ColorSpaceKHR,
    pub(super) extent: vk::Extent2D,
    pub(super) mode: vk::PresentModeKHR,
    pub(super) alpha: vk::CompositeAlphaFlagsKHR,
    pub(super) usage: vk::ImageUsageFlags,
    pub(super) requested_images: u32,
    pub(super) minimum_images: u32,
    pub(super) maximum_images: u32,
    pub(super) acquire_fence: bool,
    pub(super) wayland_fullscreen: bool,
}

fn mode_from_vk(mode: vk::PresentModeKHR) -> Option<Mode> {
    Some(match mode {
        vk::PresentModeKHR::FIFO => Mode::Fifo,
        vk::PresentModeKHR::FIFO_RELAXED => Mode::FifoRelaxed,
        vk::PresentModeKHR::MAILBOX => Mode::Mailbox,
        vk::PresentModeKHR::IMMEDIATE => Mode::Immediate,
        _ => return None,
    })
}
fn mode_to_vk(mode: Mode) -> vk::PresentModeKHR {
    match mode {
        Mode::Fifo => vk::PresentModeKHR::FIFO,
        Mode::FifoRelaxed => vk::PresentModeKHR::FIFO_RELAXED,
        Mode::Mailbox => vk::PresentModeKHR::MAILBOX,
        Mode::Immediate => vk::PresentModeKHR::IMMEDIATE,
        // Vulkan exposes concrete modes only, as does the original HAL.
        Mode::AutoVsync | Mode::AutoNoVsync => unreachable!(),
    }
}
fn accepted_format(f: vk::Format) -> bool {
    matches!(
        f,
        vk::Format::B8G8R8A8_UNORM
            | vk::Format::B8G8R8A8_SRGB
            | vk::Format::R8G8B8A8_SNORM
            | vk::Format::R8G8B8A8_UNORM
            | vk::Format::R8G8B8A8_SRGB
            | vk::Format::R16G16B16A16_SNORM
            | vk::Format::R16G16B16A16_UNORM
            | vk::Format::R16G16B16A16_SFLOAT
            | vk::Format::A2B10G10R10_UNORM_PACK32
    )
}
fn accepted_color_space(c: vk::ColorSpaceKHR) -> bool {
    matches!(
        c,
        vk::ColorSpaceKHR::SRGB_NONLINEAR
            | vk::ColorSpaceKHR::PASS_THROUGH_EXT
            | vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT
            | vk::ColorSpaceKHR::EXTENDED_SRGB_NONLINEAR_EXT
            | vk::ColorSpaceKHR::DISPLAY_P3_NONLINEAR_EXT
            | vk::ColorSpaceKHR::HDR10_ST2084_EXT
            | vk::ColorSpaceKHR::HDR10_HLG_EXT
    )
}
fn auto_color_space(
    format: vk::Format,
    pairs: &[vk::SurfaceFormatKHR],
) -> Option<vk::ColorSpaceKHR> {
    let has = |color| {
        pairs
            .iter()
            .any(|p| p.format == format && p.color_space == color)
    };
    if format == vk::Format::R16G16B16A16_SFLOAT && has(vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT)
    {
        Some(vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT)
    } else if has(vk::ColorSpaceKHR::SRGB_NONLINEAR) {
        Some(vk::ColorSpaceKHR::SRGB_NONLINEAR)
    } else {
        None
    }
}
/// The device-selection probe and actual swapchain construction must agree
/// about surface eligibility. Do not test the transient window dimensions
/// here; they can change before the selected device creates its swapchain.
pub(super) fn surface_contract(
    caps: vk::SurfaceCapabilitiesKHR,
    pairs: &[vk::SurfaceFormatKHR],
    modes: &[vk::PresentModeKHR],
) -> Result<(vk::Format, vk::ColorSpaceKHR, vk::CompositeAlphaFlagsKHR)> {
    if caps.min_image_count == 0
        || (caps.max_image_count != 0 && caps.max_image_count < caps.min_image_count)
    {
        return Err("invalid Vulkan image count capabilities".into());
    }
    if !caps
        .supported_transforms
        .contains(vk::SurfaceTransformFlagsKHR::IDENTITY)
    {
        return Err("prototype requires the reference's identity surface transform".into());
    }
    if !caps
        .supported_usage_flags
        .contains(vk::ImageUsageFlags::COLOR_ATTACHMENT)
    {
        return Err("surface has no color attachment usage".into());
    }
    let mut formats = Vec::new();
    // HAL groups by format in driver order, then core exposes only those
    // with a supported Auto color-space choice. Preserve that order.
    for pair in pairs {
        if accepted_format(pair.format)
            && accepted_color_space(pair.color_space)
            && !formats.contains(&pair.format)
        {
            formats.push(pair.format);
        }
    }
    formats.retain(|&f| auto_color_space(f, pairs).is_some());
    if formats.is_empty() {
        return Err("no reference-compatible surface format/color space".into());
    }
    let format = surface_policy::choose_format(&formats, &SURFACE_PREFERENCES, |f| {
        matches!(f, vk::Format::B8G8R8A8_SRGB | vk::Format::R8G8B8A8_SRGB)
    });
    let color_space = auto_color_space(format, pairs).unwrap();
    if !modes
        .iter()
        .copied()
        .any(|mode| mode_from_vk(mode).is_some())
    {
        return Err("no reference-compatible Vulkan present mode".into());
    }
    let alphas = [
        vk::CompositeAlphaFlagsKHR::OPAQUE,
        vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
        vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
        vk::CompositeAlphaFlagsKHR::INHERIT,
    ];
    let alpha = alphas
        .into_iter()
        .find(|a| caps.supported_composite_alpha.contains(*a))
        .ok_or("surface has no alpha mode")?;
    Ok((format, color_space, alpha))
}

fn choose_config(
    caps: vk::SurfaceCapabilitiesKHR,
    pairs: &[vk::SurfaceFormatKHR],
    modes: &[vk::PresentModeKHR],
    size: vk::Extent2D,
    vsync: bool,
    policy: PresentModePolicy,
    wayland_fullscreen: bool,
) -> Result<Config> {
    if size.width == 0 || size.height == 0 {
        return Err("zero native WSI extent".into());
    }
    if size.width < caps.min_image_extent.width
        || size.width > caps.max_image_extent.width
        || size.height < caps.min_image_extent.height
        || size.height > caps.max_image_extent.height
    {
        return Err("requested native WSI extent outside surface limits".into());
    }
    if caps.current_extent.width != u32::MAX
        && caps.current_extent.height != u32::MAX
        && caps.current_extent != size
    {
        return Err("native WSI surface extent changed before configuration".into());
    }
    let (format, color_space, alpha) = surface_contract(caps, pairs, modes)?;
    let modes = modes
        .iter()
        .copied()
        .filter_map(mode_from_vk)
        .collect::<Vec<_>>();
    let chosen = surface_policy::choose_mode(&modes, vsync, policy, |m| m);
    let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT
        | (caps.supported_usage_flags & vk::ImageUsageFlags::TRANSFER_SRC);
    Ok(Config {
        format,
        color_space,
        extent: size,
        mode: mode_to_vk(chosen),
        alpha,
        usage,
        requested_images: surface_policy::native_min_image_count(
            caps.min_image_count,
            caps.max_image_count,
            surface_policy::native_desired_frame_latency(wayland_fullscreen, chosen),
        ),
        minimum_images: caps.min_image_count,
        maximum_images: caps.max_image_count,
        acquire_fence: surface_policy::native_fifo_acquire_fence(
            cfg!(target_os = "windows"),
            chosen,
        ),
        wayland_fullscreen,
    })
}

// A native drawable can become temporarily unavailable between the resize
// notification and a surface query. Fixed extents are authoritative; a zero
// extent means suspend, not a fatal allocation/configuration error.
fn drawable_extent(
    caps: vk::SurfaceCapabilitiesKHR,
    requested: vk::Extent2D,
) -> Option<vk::Extent2D> {
    if requested.width == 0
        || requested.height == 0
        || caps.max_image_extent.width == 0
        || caps.max_image_extent.height == 0
    {
        return None;
    }
    let extent = if caps.current_extent.width != u32::MAX && caps.current_extent.height != u32::MAX
    {
        caps.current_extent
    } else {
        requested
    };
    (extent.width != 0 && extent.height != 0).then_some(extent)
}

#[test]
fn transient_drawable_extent_uses_native_size_or_suspends() {
    let requested = vk::Extent2D {
        width: 960,
        height: 540,
    };
    let actual = vk::Extent2D {
        width: 641,
        height: 359,
    };
    let mut caps = vk::SurfaceCapabilitiesKHR::default()
        .current_extent(actual)
        .min_image_extent(actual)
        .max_image_extent(actual);
    assert_eq!(drawable_extent(caps, requested), Some(actual));
    caps.current_extent = vk::Extent2D::default();
    caps.max_image_extent = vk::Extent2D::default();
    assert_eq!(drawable_extent(caps, requested), None);
    caps.current_extent = vk::Extent2D {
        width: u32::MAX,
        height: u32::MAX,
    };
    caps.max_image_extent = vk::Extent2D {
        width: 4096,
        height: 4096,
    };
    assert_eq!(drawable_extent(caps, requested), Some(requested));
    assert_eq!(drawable_extent(caps, vk::Extent2D::default()), None);
}

pub(super) struct Swapchain {
    ctx: Arc<Context>,
    pub(super) raw: vk::SwapchainKHR,
    pub(super) config: Config,
    pub(super) images: Vec<vk::Image>,
    // One rotating acquire semaphore per ACTUAL image, and separate
    // per-image present semaphore pools. The image returned by acquire
    // need not match the slot used to acquire it.
    acquire: Vec<vk::Semaphore>,
    present: Vec<Vec<vk::Semaphore>>,
    fifo_fence: vk::Fence,
    tracker: FrameTracker,
    // Keep FIFO queue depth bounded to at most 2 in-flight submissions even on
    // drivers that return 3+ swapchain images, preventing multi-refresh lag.
    recent_fifo_submissions: [u64; 2],
    poisoned: bool,
}
impl Swapchain {
    pub(super) fn new(
        ctx: Arc<Context>,
        size: vk::Extent2D,
        vsync: bool,
        policy: PresentModePolicy,
        old: vk::SwapchainKHR,
    ) -> Result<Option<Self>> {
        let caps = unsafe {
            ctx.instance
                .get_physical_device_surface_capabilities(ctx.physical, ctx.surface())?
        };
        let Some(size) = drawable_extent(caps, size) else {
            return Ok(None);
        };
        let pairs = unsafe {
            ctx.instance
                .get_physical_device_surface_formats(ctx.physical, ctx.surface())?
        };
        let modes = unsafe {
            ctx.instance
                .get_physical_device_surface_present_modes(ctx.physical, ctx.surface())?
        };
        let config = choose_config(
            caps,
            &pairs,
            &modes,
            size,
            vsync,
            policy,
            ctx.is_wayland_fullscreen(),
        )?;
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(ctx.surface())
            .min_image_count(config.requested_images)
            .image_format(config.format)
            .image_color_space(config.color_space)
            .image_extent(config.extent)
            .image_array_layers(1)
            .image_usage(config.usage)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
            .composite_alpha(config.alpha)
            .present_mode(config.mode)
            .clipped(true)
            .old_swapchain(old);
        let raw = unsafe { ctx.device().create_swapchain(&info)? };
        // Own the handle before other allocations, including on failure.
        let mut sc = Self {
            ctx,
            raw,
            config,
            images: Vec::new(),
            acquire: Vec::new(),
            present: Vec::new(),
            fifo_fence: vk::Fence::null(),
            tracker: FrameTracker::new(0),
            recent_fifo_submissions: [0; 2],
            poisoned: false,
        };
        sc.images = unsafe { sc.ctx.device().get_swapchain_images(raw)? };
        if sc.images.len() < config.requested_images as usize {
            return Err("driver allocated too few swapchain images".into());
        }
        // A driver can return more images than requested. Size all rotating
        // resources from that actual count, including after a mode change.
        sc.tracker = FrameTracker::new(sc.images.len());
        sc.acquire.reserve_exact(sc.images.len());
        sc.present.reserve_exact(sc.images.len());
        for _ in &sc.images {
            sc.acquire.push(unsafe {
                sc.ctx
                    .device()
                    .create_semaphore(&vk::SemaphoreCreateInfo::default())?
            });
            sc.present.push(Vec::with_capacity(2));
        }
        if config.acquire_fence {
            sc.fifo_fence = unsafe {
                sc.ctx
                    .device()
                    .create_fence(&vk::FenceCreateInfo::default())?
            };
        }
        println!(
            "native-wsi swapchain mode={:?} format={:?} extent={}x{} min={} max={} requested={} actual={} fifo_fence={} slots={}",
            config.mode,
            config.format,
            size.width,
            size.height,
            config.minimum_images,
            config.maximum_images,
            config.requested_images,
            sc.images.len(),
            config.acquire_fence,
            sc.acquire.len()
        );
        deadlib_log::info!(
            "Vulkan: using standard swapchain presentation, mode={:?} requested={} actual={} slots={}",
            config.mode,
            config.requested_images,
            sc.images.len(),
            sc.acquire.len()
        );
        Ok(Some(sc))
    }

    pub(super) fn acquire(&mut self, queue: &mut QueueSync) -> Result<AcquireOutcome> {
        if self.poisoned {
            return Err("native swapchain must be recreated".into());
        }
        let (slot, previous) = self.tracker.next_slot()?;
        let fifo_capped = matches!(
            self.config.mode,
            vk::PresentModeKHR::FIFO | vk::PresentModeKHR::FIFO_RELAXED
        ) && self.images.len() > 2;
        let wait_value = if fifo_capped {
            previous.max(self.recent_fifo_submissions[0])
        } else {
            previous
        };
        if !queue.wait(wait_value, ACQUIRE_TIMEOUT_NS)? {
            return Ok(AcquireOutcome::Timeout);
        }
        // Both the submission which consumed the semaphore and the command
        // buffers associated with this acquire slot have retired.
        let result = unsafe {
            self.ctx.device().acquire_next_image(
                self.raw,
                ACQUIRE_TIMEOUT_NS,
                self.acquire[slot],
                self.fifo_fence,
            )
        };
        let (image, suboptimal) = match result {
            Ok(pair) => pair,
            Err(vk::Result::TIMEOUT) => return Ok(AcquireOutcome::Timeout),
            Err(vk::Result::NOT_READY | vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                return Ok(AcquireOutcome::Outdated);
            }
            Err(vk::Result::ERROR_SURFACE_LOST_KHR) => return Ok(AcquireOutcome::Lost),
            Err(e) => {
                self.poisoned = true;
                return Err(e.into());
            }
        };
        if self.fifo_fence != vk::Fence::null() {
            let device = self.ctx.device();
            // Windows FIFO's dedicated acquisition fence is waited and
            // reset immediately, separately from queue submission values.
            if let Err(e) = unsafe {
                device
                    .wait_for_fences(&[self.fifo_fence], true, ACQUIRE_TIMEOUT_NS)
                    .and_then(|_| device.reset_fences(&[self.fifo_fence]))
            } {
                self.poisoned = true;
                return Err(e.into());
            }
        }
        // A successful acquire consumes the slot; don't advance on a
        // timeout/outdated failure. Android's pre-rotation workaround
        // is outside the first desktop prototype.
        // The reference treats nonsensical acquired indices on Intel as
        // out-of-date. The semaphore may have been signaled, so retire the
        // swapchain rather than attempting to reuse that acquire slot.
        if self.ctx.properties.vendor_id == 0x8086 && image > 0x100 {
            self.poisoned = true;
            return Ok(AcquireOutcome::Outdated);
        }
        match self.tracker.acquired(image as usize, suboptimal) {
            Ok(frame) => Ok(AcquireOutcome::Frame(frame)),
            Err(e) => {
                self.poisoned = true;
                Err(e)
            }
        }
    }

    /// commands reference this frame's image and must remain live until
    /// the returned value completes. Values increase on every submission,
    /// not only submissions which use a swapchain image.
    pub(super) unsafe fn submit(
        &mut self,
        queue: &mut QueueSync,
        commands: &[vk::CommandBuffer],
    ) -> Result<u64> {
        if self.poisoned {
            return Err("native swapchain must be recreated".into());
        }
        let active = self.tracker.submitting()?;
        let acquire = if active.submissions == 0 {
            Some(self.acquire[active.frame.slot])
        } else {
            None
        };
        let pool = &mut self.present[active.frame.image];
        if active.submissions == pool.len() {
            pool.push(unsafe {
                self.ctx
                    .device()
                    .create_semaphore(&vk::SemaphoreCreateInfo::default())?
            });
        }
        let signal = pool[active.submissions];
        match unsafe { queue.submit(commands, acquire, Some(signal)) } {
            Ok(value) => {
                self.tracker.submitted(value);
                if active.submissions == 0 {
                    self.recent_fifo_submissions[0] = self.recent_fifo_submissions[1];
                }
                self.recent_fifo_submissions[1] = value;
                Ok(value)
            }
            Err(e) => {
                self.poisoned = true;
                Err(e)
            }
        }
    }

    pub(super) fn present(&mut self) -> Result<PresentOutcome> {
        if self.poisoned {
            return Err("native swapchain must be recreated".into());
        }
        let active = self.tracker.presenting()?;
        let swapchains = [self.raw];
        let indices = [active.frame.image as u32];
        let waits = &self.present[active.frame.image][..active.submissions];
        let info = vk::PresentInfoKHR::default()
            .swapchains(&swapchains)
            .image_indices(&indices)
            .wait_semaphores(waits);
        // WSI semaphores are reused only when the SAME image is acquired
        // again, which proves the presentation engine consumed the waits.
        // The active-frame bookkeeping was reset before the call, as in HAL.
        match unsafe { self.ctx.device().queue_present(self.ctx.queue, &info) } {
            Ok(false) => Ok(PresentOutcome::Presented),
            Ok(true) => Ok(PresentOutcome::Suboptimal),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.poisoned = true;
                Ok(PresentOutcome::Outdated)
            }
            Err(vk::Result::ERROR_SURFACE_LOST_KHR) => {
                self.poisoned = true;
                Ok(PresentOutcome::Lost)
            }
            Err(e) => {
                self.poisoned = true;
                Err(e.into())
            }
        }
    }
}

impl Drop for Swapchain {
    fn drop(&mut self) {
        unsafe {
            let device = self.ctx.device();
            let _ = device.device_wait_idle();
            // Swapchain dependent views/framebuffers belong to the caller
            // and must have been destroyed before this owner is dropped.
            if self.fifo_fence != vk::Fence::null() {
                device.destroy_fence(self.fifo_fence);
            }
            for sem in self.acquire.drain(..) {
                device.destroy_semaphore(sem);
            }
            for pool in self.present.drain(..) {
                for sem in pool {
                    device.destroy_semaphore(sem);
                }
            }
            self.ctx.device().destroy_swapchain(self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_returned_image_adds_a_rotating_slot() {
        for count in [2, 3, 4] {
            let mut tracker = FrameTracker::new(count);
            assert!(tracker.acquired(count, false).is_err());
            for i in 0..count * 2 {
                let slot = i % count;
                let last = if i < count { 0 } else { slot as u64 + 1 };
                assert_eq!(tracker.next_slot().unwrap(), (slot, last));
                // Acquisition order is independent of the slot rotation.
                let image = (slot + 1) % count;
                let frame = tracker.acquired(image, false).unwrap();
                assert_eq!((frame.slot, frame.image), (slot, image));
                tracker.submitted(i as u64 + 1);
                tracker.presenting().unwrap();
            }
        }
    }

    #[test]
    fn rotating_acquire_slot_is_independent_of_image_and_waits_last_submission() {
        let mut t = FrameTracker::new(2);
        assert_eq!(t.next_slot().unwrap(), (0, 0));
        // Timeout does not call acquired; the same slot is selected.
        assert_eq!(t.next_slot().unwrap(), (0, 0));
        let frame = t.acquired(1, false).unwrap();
        assert_eq!(frame.slot, 0);
        assert_eq!(t.submitting().unwrap().submissions, 0);
        assert!(t.next_slot().is_err());
        assert!(t.presenting().is_err());
        t.submitted(6);
        assert_eq!(t.submitting().unwrap().submissions, 1);
        t.submitted(7);
        assert_eq!(t.presenting().unwrap().submissions, 2);
        assert!(t.presenting().is_err());
        let frame = t.acquired(0, true).unwrap();
        assert_eq!(frame.slot, 1);
        t.submitted(9);
        assert!(t.presenting().unwrap().frame.suboptimal);
        assert_eq!(t.next_slot().unwrap(), (0, 7));
        assert_eq!(t.acquired(1, false).unwrap().slot, 0);
        assert_eq!(t.submitting().unwrap().submissions, 0);
        t.submitted(10);
        t.presenting().unwrap();
        assert_eq!(t.next_slot().unwrap(), (1, 9));
    }

    #[test]
    fn native_choices_match_reference_order_and_latency() {
        let caps = vk::SurfaceCapabilitiesKHR {
            min_image_count: 2,
            max_image_count: 8,
            current_extent: vk::Extent2D {
                width: 960,
                height: 540,
            },
            min_image_extent: vk::Extent2D {
                width: 1,
                height: 1,
            },
            max_image_extent: vk::Extent2D {
                width: 4096,
                height: 4096,
            },
            supported_usage_flags: vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::TRANSFER_SRC,
            supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY,
            supported_composite_alpha: vk::CompositeAlphaFlagsKHR::OPAQUE
                | vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
            ..Default::default()
        };
        let pairs = [
            vk::SurfaceFormatKHR {
                format: vk::Format::R8G8B8A8_UNORM,
                color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
            },
            vk::SurfaceFormatKHR {
                format: vk::Format::B8G8R8A8_UNORM,
                color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
            },
        ];
        let modes = [
            vk::PresentModeKHR::FIFO,
            vk::PresentModeKHR::MAILBOX,
            vk::PresentModeKHR::IMMEDIATE,
        ];
        #[cfg(feature = "offline-screenshot")]
        let expected_format = vk::Format::R8G8B8A8_UNORM;
        #[cfg(not(feature = "offline-screenshot"))]
        let expected_format = vk::Format::B8G8R8A8_UNORM;
        for (vsync, policy, expected) in [
            (true, PresentModePolicy::Mailbox, vk::PresentModeKHR::FIFO),
            (
                false,
                PresentModePolicy::Mailbox,
                vk::PresentModeKHR::MAILBOX,
            ),
            (
                false,
                PresentModePolicy::Immediate,
                vk::PresentModeKHR::IMMEDIATE,
            ),
        ] {
            let cfg = choose_config(
                caps,
                &pairs,
                &modes,
                caps.current_extent,
                vsync,
                policy,
                false,
            )
            .unwrap();
            assert_eq!(cfg.requested_images, 2);
            assert_eq!(cfg.format, expected_format);
            assert_eq!(cfg.mode, expected);
            assert_eq!(cfg.alpha, vk::CompositeAlphaFlagsKHR::OPAQUE);
            assert_eq!(cfg.acquire_fence, cfg!(target_os = "windows") && vsync);
            assert!(!cfg.wayland_fullscreen);
        }
        for (vsync, policy, expected_mode, expected_images) in [
            (
                true,
                PresentModePolicy::Mailbox,
                vk::PresentModeKHR::FIFO,
                2,
            ),
            (
                false,
                PresentModePolicy::Mailbox,
                vk::PresentModeKHR::MAILBOX,
                4,
            ),
            (
                false,
                PresentModePolicy::Immediate,
                vk::PresentModeKHR::IMMEDIATE,
                3,
            ),
        ] {
            let cfg = choose_config(
                caps,
                &pairs,
                &modes,
                caps.current_extent,
                vsync,
                policy,
                true,
            )
            .unwrap();
            assert_eq!(cfg.mode, expected_mode);
            assert_eq!(cfg.requested_images, expected_images);
            assert!(cfg.wayland_fullscreen);
        }
        let cfg = choose_config(
            caps,
            &pairs,
            &[vk::PresentModeKHR::FIFO],
            caps.current_extent,
            false,
            PresentModePolicy::Immediate,
            false,
        )
        .unwrap();
        assert_eq!(cfg.mode, vk::PresentModeKHR::FIFO);
        // Minimized/fixed extents are separate from the adapter's immutable
        // surface contract. Format and mode failure still rejects the adapter.
        let mut suspended = caps;
        suspended.current_extent = vk::Extent2D {
            width: 0,
            height: 0,
        };
        assert!(surface_contract(suspended, &pairs, &modes).is_ok());
        assert!(surface_contract(caps, &[], &modes).is_err());
        assert!(surface_contract(caps, &pairs, &[]).is_err());
        let mut invalid = caps;
        invalid.supported_usage_flags = vk::ImageUsageFlags::TRANSFER_SRC;
        assert!(surface_contract(invalid, &pairs, &modes).is_err());
        invalid = caps;
        invalid.supported_transforms = vk::SurfaceTransformFlagsKHR::ROTATE_90;
        assert!(surface_contract(invalid, &pairs, &modes).is_err());
    }

    #[test]
    fn native_surface_fallbacks_match_reference_color_space_and_alpha_rules() {
        let caps = vk::SurfaceCapabilitiesKHR {
            min_image_count: 3,
            max_image_count: 0,
            current_extent: vk::Extent2D {
                width: 641,
                height: 359,
            },
            min_image_extent: vk::Extent2D {
                width: 1,
                height: 1,
            },
            max_image_extent: vk::Extent2D {
                width: 4096,
                height: 4096,
            },
            supported_usage_flags: vk::ImageUsageFlags::COLOR_ATTACHMENT,
            supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY,
            supported_composite_alpha: vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED
                | vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
            ..Default::default()
        };
        let pairs = [
            // Auto cannot choose HDR10 for an eight-bit format.
            vk::SurfaceFormatKHR {
                format: vk::Format::B8G8R8A8_UNORM,
                color_space: vk::ColorSpaceKHR::HDR10_ST2084_EXT,
            },
            vk::SurfaceFormatKHR {
                format: vk::Format::R16G16B16A16_SFLOAT,
                color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
            },
            vk::SurfaceFormatKHR {
                format: vk::Format::R16G16B16A16_SFLOAT,
                color_space: vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT,
            },
        ];
        let cfg = choose_config(
            caps,
            &pairs,
            &[vk::PresentModeKHR::FIFO_RELAXED],
            caps.current_extent,
            true,
            PresentModePolicy::Mailbox,
            false,
        )
        .unwrap();
        assert_eq!(cfg.format, vk::Format::R16G16B16A16_SFLOAT);
        assert_eq!(cfg.color_space, vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT);
        assert_eq!(cfg.alpha, vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED);
        assert_eq!(cfg.requested_images, 3);
        assert_eq!(cfg.usage, vk::ImageUsageFlags::COLOR_ATTACHMENT);
        assert_eq!(cfg.mode, vk::PresentModeKHR::FIFO_RELAXED);
        assert_eq!(cfg.acquire_fence, cfg!(target_os = "windows"));
        assert!(
            choose_config(
                caps,
                &pairs[..1],
                &[vk::PresentModeKHR::FIFO],
                caps.current_extent,
                true,
                PresentModePolicy::Mailbox,
                false,
            )
            .is_err()
        );
        assert!(
            choose_config(
                caps,
                &pairs,
                &[vk::PresentModeKHR::FIFO],
                vk::Extent2D::default(),
                false,
                PresentModePolicy::Mailbox,
                false,
            )
            .is_err()
        );
    }
}
