//! Surface frame ownership shared by the clear and native scene prototypes.
#[cfg(test)]
use super::assets::LocalLookup;
use super::{
    assets::{AppLookup, Lookup, Texture, TextureLookup},
    completion::Completions,
    context::{Context, Result},
    queue::QueueSync,
    resources::Image,
    scene::Scene,
    screenshot::ScreenshotTarget,
    swapchain::{AcquireOutcome, PresentOutcome, Swapchain},
    textures::{PixelData, TextureUpdate, TextureUpload},
};
use crate::vk;
use deadlib_image::RgbaImage;
use deadlib_render_core::{
    DrawStorageStats, PresentModePolicy, PresentStats, ProjectionMatrix, RenderFrame, SamplerDesc,
};
use std::{collections::VecDeque, sync::Arc, time::Instant};

pub(super) const CLEAR: [f32; 4] = [0.125, 0.375, 0.625, 1.0];
fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .base_mip_level(0)
        .level_count(1)
        .base_array_layer(0)
        .layer_count(1)
}

pub(super) struct Readback {
    ctx: Arc<Context>,
    pub(super) buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    bytes: usize,
    coherent: bool,
}
impl Readback {
    pub(super) fn new(ctx: Arc<Context>, width: u32, height: u32) -> Result<Self> {
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("readback overflow")?;
        let mut r = Self {
            ctx,
            buffer: vk::Buffer::null(),
            memory: vk::DeviceMemory::null(),
            bytes,
            coherent: false,
        };
        let device = r.ctx.device();
        let info = vk::BufferCreateInfo::default()
            .size(bytes as u64)
            .usage(vk::BufferUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        r.buffer = unsafe { device.create_buffer(&info)? };
        let requirements = unsafe { device.get_buffer_memory_requirements(r.buffer) };
        let properties = unsafe {
            r.ctx
                .instance
                .get_physical_device_memory_properties(r.ctx.physical)
        };
        let types = &properties.memory_types[..properties.memory_type_count as usize];
        let selected = types
            .iter()
            .enumerate()
            .filter(|&(i, t)| {
                requirements.memory_type_bits & (1 << i) != 0
                    && t.property_flags
                        .contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
            })
            .max_by_key(|(_, t)| {
                u8::from(
                    t.property_flags
                        .contains(vk::MemoryPropertyFlags::HOST_COHERENT),
                ) * 2
                    + u8::from(
                        t.property_flags
                            .contains(vk::MemoryPropertyFlags::HOST_CACHED),
                    )
            })
            .ok_or("no host-visible readback memory type")?;
        r.coherent = selected
            .1
            .property_flags
            .contains(vk::MemoryPropertyFlags::HOST_COHERENT);
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(selected.0 as u32);
        r.memory = unsafe { device.allocate_memory(&allocation)? };
        unsafe { device.bind_buffer_memory(r.buffer, r.memory, 0)? };
        Ok(r)
    }
    pub(super) fn snapshot(
        &self,
        format: vk::Format,
        extent: vk::Extent2D,
        expect_uniform: bool,
    ) -> Result<((u64, [u8; 4]), RgbaImage)> {
        let bgra = matches!(
            format,
            vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB
        );
        self.with_mapped_data(|data| {
            let mut first = [0; 4];
            let mut hash = 0xcbf29ce484222325u64;
            let mut uniform = true;
            #[cfg(test)]
            let capture_dir =
                std::env::var_os("DEADLIB_NATIVE_SCENE_CAPTURE_DIR").filter(|_| !expect_uniform);
            let mut rgba_bytes = Vec::with_capacity(self.bytes);
            for (i, pixel) in data.chunks_exact(4).enumerate() {
                let rgba = if bgra {
                    [pixel[2], pixel[1], pixel[0], pixel[3]]
                } else {
                    [pixel[0], pixel[1], pixel[2], pixel[3]]
                };
                if i == 0 {
                    first = rgba;
                } else {
                    uniform &= first == rgba;
                }
                for c in rgba {
                    hash = (hash ^ u64::from(c)).wrapping_mul(0x100000001b3);
                }
                rgba_bytes.extend_from_slice(&rgba);
            }
            if expect_uniform && !uniform {
                return Err("native clear readback is not uniform".into());
            }
            #[cfg(test)]
            if let Some(dir) = capture_dir {
                std::fs::write(
                    std::path::PathBuf::from(dir).join(format!("{hash:016x}.rgba")),
                    &rgba_bytes,
                )?;
            }
            let image = RgbaImage::from_raw(extent.width, extent.height, rgba_bytes)
                .ok_or("native screenshot size mismatch")?;
            Ok(((hash, first), image))
        })
    }

    pub(super) fn snapshot_image(
        &self,
        format: vk::Format,
        extent: vk::Extent2D,
    ) -> Result<RgbaImage> {
        let bgra = matches!(
            format,
            vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB
        );
        self.with_mapped_data(|data| {
            let mut rgba_bytes = data.to_vec();
            if bgra {
                for pixel in rgba_bytes.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            }
            RgbaImage::from_raw(extent.width, extent.height, rgba_bytes)
                .ok_or("native screenshot size mismatch".into())
        })
    }

    fn with_mapped_data<T>(&self, read: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let device = self.ctx.device();
        // Caller has waited for the submission which copied this buffer.
        let address = unsafe {
            device.map_memory(self.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
        };
        if !self.coherent {
            let range = vk::MappedMemoryRange::default()
                .memory(self.memory)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            if let Err(e) = unsafe { device.invalidate_mapped_memory_ranges(&[range]) } {
                unsafe { device.unmap_memory(self.memory) };
                return Err(e.into());
            }
        }
        let data = unsafe { std::slice::from_raw_parts(address.cast::<u8>(), self.bytes) };
        let result = read(data);
        unsafe { device.unmap_memory(self.memory) };
        result
    }
}
impl Drop for Readback {
    fn drop(&mut self) {
        unsafe {
            let device = self.ctx.device();
            if self.buffer != vk::Buffer::null() {
                device.destroy_buffer(self.buffer);
            }
            if self.memory != vk::DeviceMemory::null() {
                device.free_memory(self.memory);
            }
        }
    }
}

struct SlotCommands {
    pool: vk::CommandPool,
    buffers: [vk::CommandBuffer; 2],
}
struct ClearResources {
    ctx: Arc<Context>,
    pass: vk::RenderPass,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    commands: Vec<SlotCommands>,
    readback: Option<Readback>,
    depth: Option<Image>,
    screenshots: Option<Vec<ScreenshotTarget>>,
}
impl ClearResources {
    fn new(ctx: Arc<Context>, sc: &Swapchain, with_depth: bool) -> Result<Self> {
        let mut r = Self {
            ctx,
            pass: vk::RenderPass::null(),
            views: Vec::new(),
            framebuffers: Vec::new(),
            commands: Vec::new(),
            readback: None,
            depth: None,
            screenshots: None,
        };
        let device = r.ctx.device();
        let cfg = sc.config;
        let attachment = [
            vk::AttachmentDescription::default()
                .format(cfg.format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
            vk::AttachmentDescription::default()
                .format(vk::Format::D32_SFLOAT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
        ];
        let reference = [vk::AttachmentReference::default()
            .attachment(0)
            .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
        let depth_reference = vk::AttachmentReference::default()
            .attachment(1)
            .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        let mut subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&reference);
        if with_depth {
            r.depth = Some(Image::new(
                Arc::clone(&r.ctx),
                cfg.extent,
                vk::Format::D32_SFLOAT,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                vk::ImageAspectFlags::DEPTH,
            )?);
            subpass = subpass.depth_stencil_attachment(&depth_reference);
        }
        let subpasses = [subpass];
        let info = vk::RenderPassCreateInfo::default()
            .attachments(&attachment[..1 + usize::from(r.depth.is_some())])
            .subpasses(&subpasses);
        r.pass = unsafe { device.create_render_pass(&info)? };
        for &image in &sc.images {
            let view_info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(cfg.format)
                .subresource_range(color_range());
            let view = unsafe { device.create_image_view(&view_info)? };
            r.views.push(view);
            let views = [
                view,
                r.depth
                    .as_ref()
                    .map_or(vk::ImageView::null(), |depth| depth.view),
            ];
            let framebuffer = vk::FramebufferCreateInfo::default()
                .render_pass(r.pass)
                .attachments(&views[..1 + usize::from(r.depth.is_some())])
                .width(cfg.extent.width)
                .height(cfg.extent.height)
                .layers(1);
            r.framebuffers
                .push(unsafe { device.create_framebuffer(&framebuffer)? });
        }
        for _ in 0..sc.slot_count() {
            let pool_info = vk::CommandPoolCreateInfo::default()
                .queue_family_index(r.ctx.family)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT);
            let pool = unsafe { device.create_command_pool(&pool_info)? };
            // Record ownership before allocating buffers.
            r.commands.push(SlotCommands {
                pool,
                buffers: [vk::CommandBuffer::null(); 2],
            });
            let allocation = vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(2);
            let buffers = unsafe { device.allocate_command_buffers(&allocation)? };
            r.commands
                .last_mut()
                .unwrap()
                .buffers
                .copy_from_slice(&buffers);
        }
        if cfg.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC)
            && matches!(
                cfg.format,
                vk::Format::B8G8R8A8_UNORM
                    | vk::Format::B8G8R8A8_SRGB
                    | vk::Format::R8G8B8A8_UNORM
                    | vk::Format::R8G8B8A8_SRGB
            )
        {
            r.readback = Some(Readback::new(
                Arc::clone(&r.ctx),
                cfg.extent.width,
                cfg.extent.height,
            )?);
        }
        Ok(r)
    }

    fn transition(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        old: vk::ImageLayout,
        new: vk::ImageLayout,
        src_stage: vk::PipelineStageFlags,
        dst_stage: vk::PipelineStageFlags,
        src_access: vk::AccessFlags,
        dst_access: vk::AccessFlags,
    ) {
        let barrier = vk::ImageMemoryBarrier::default()
            .image(image)
            .old_layout(old)
            .new_layout(new)
            .src_access_mask(src_access)
            .dst_access_mask(dst_access)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .subresource_range(color_range());
        unsafe {
            self.ctx.device().cmd_pipeline_barrier(
                cmd,
                src_stage,
                dst_stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }
    fn record(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        framebuffer: vk::Framebuffer,
        slot: usize,
        extent: vk::Extent2D,
        scene: Option<(&Scene, &RenderFrame)>,
        lookup: &impl Lookup,
    ) -> u32 {
        let device = self.ctx.device();
        // This clear discards the previous contents. The acquire semaphore
        // is waited at TOP_OF_PIPE before the first image transition.
        self.transition(
            cmd,
            image,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags::empty(),
            if scene.is_some() {
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::COLOR_ATTACHMENT_READ
            } else {
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE
            },
        );
        if let Some(depth) = &self.depth {
            depth.barrier(
                cmd,
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
                    | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS,
                vk::AccessFlags::empty(),
                vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
                    | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
            );
        }
        let mut clear = scene.map_or(CLEAR, |(_, frame)| frame.clear_color);
        clear[3] = 1.0;
        let colors = [
            vk::ClearValue {
                color: vk::ClearColorValue { float32: clear },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 1.0,
                    stencil: 0,
                },
            },
        ];
        let info = vk::RenderPassBeginInfo::default()
            .render_pass(self.pass)
            .framebuffer(framebuffer)
            .render_area(vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent,
            })
            .clear_values(&colors[..1 + usize::from(self.depth.is_some())]);
        unsafe {
            device.cmd_begin_render_pass(cmd, &info, vk::SubpassContents::INLINE);
            let vertices = scene.map_or(0, |(scene, frame)| {
                scene.record(cmd, extent, slot, frame, lookup)
            });
            device.cmd_end_render_pass(cmd);
            vertices
        }
    }

    fn finish_image(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        extent: vk::Extent2D,
        capture: bool,
    ) -> Result<()> {
        let device = self.ctx.device();
        if capture {
            let readback = self
                .readback
                .as_ref()
                .ok_or("native surface cannot be captured as RGBA8")?;
            self.transition(
                cmd,
                image,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                vk::AccessFlags::TRANSFER_READ,
            );
            let copy = vk::BufferImageCopy::default()
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .layer_count(1),
                )
                .image_extent(vk::Extent3D {
                    width: extent.width,
                    height: extent.height,
                    depth: 1,
                });
            unsafe {
                device.cmd_copy_image_to_buffer(
                    cmd,
                    image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    readback.buffer,
                    &[copy],
                );
            }
            let host = vk::BufferMemoryBarrier::default()
                .buffer(readback.buffer)
                .offset(0)
                .size(vk::WHOLE_SIZE)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            unsafe {
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[host],
                    &[],
                );
            }
            self.transition(
                cmd,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::ImageLayout::PRESENT_SRC_KHR,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::AccessFlags::TRANSFER_READ,
                vk::AccessFlags::empty(),
            );
        } else {
            self.transition(
                cmd,
                image,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::ImageLayout::PRESENT_SRC_KHR,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                vk::AccessFlags::empty(),
            );
        }
        Ok(())
    }

    fn ensure_screenshot_target(&mut self, extent: vk::Extent2D, format: vk::Format) -> Result<()> {
        if self.screenshots.is_none() {
            let mut screenshots = Vec::with_capacity(super::screenshot::CAPTURE_QUEUE_DEPTH);
            for _ in 0..super::screenshot::CAPTURE_QUEUE_DEPTH {
                screenshots.push(ScreenshotTarget::new(
                    Arc::clone(&self.ctx),
                    self.pass,
                    extent,
                    format,
                    self.depth.as_ref().map(|image| image.view),
                )?);
            }
            self.screenshots = Some(screenshots);
        }
        Ok(())
    }
}
impl Drop for ClearResources {
    fn drop(&mut self) {
        self.screenshots.take();
        unsafe {
            let device = self.ctx.device();
            let _ = device.device_wait_idle();
            for slot in self.commands.drain(..) {
                device.destroy_command_pool(slot.pool);
            }
            for fb in self.framebuffers.drain(..) {
                device.destroy_framebuffer(fb);
            }
            for view in self.views.drain(..) {
                device.destroy_image_view(view);
            }
            if self.pass != vk::RenderPass::null() {
                device.destroy_render_pass(self.pass);
            }
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Stats {
    pub(super) vertices: u32,
    pub(super) present_stats: PresentStats,
    pub(super) present_deferred: bool,
    pub(super) prepare_ns: u64,
    pub(super) upload_ns: u64,
    pub(super) setup_ns: u64,
    pub(super) record_ns: u64,
    pub(super) storage: DrawStorageStats,
    pub(super) acquire_ns: u64,
    pub(super) submit_ns: u64,
    pub(super) present_ns: u64,
    pub(super) wait_ns: u64,
    pub(super) submission: u64,
    pub(super) completed: u64,
    pub(super) slot: usize,
    pub(super) image: usize,
    pub(super) presented: bool,
    pub(super) outdated: bool,
    pub(super) lost: bool,
    pub(super) suboptimal: bool,
}
struct PendingScreenshot {
    target: usize,
    submission: u64,
}
pub(super) struct NativeClear {
    ctx: Arc<Context>,
    resources: Option<ClearResources>,
    sc: Option<Swapchain>,
    queue: QueueSync,
    scene: Option<(vk::Format, Scene)>,
    suspended: bool,
    completion: Completions,
    captured: Option<RgbaImage>,
    ready_captures: VecDeque<RgbaImage>,
    pending_screenshots: VecDeque<PendingScreenshot>,
    next_screenshot: usize,
}
impl NativeClear {
    pub(super) fn new(ctx: Arc<Context>) -> Result<Self> {
        Ok(Self {
            queue: QueueSync::new(Arc::clone(&ctx))?,
            ctx,
            resources: None,
            sc: None,
            scene: None,
            suspended: true,
            completion: Completions::default(),
            captured: None,
            ready_captures: VecDeque::new(),
            pending_screenshots: VecDeque::new(),
            next_screenshot: 0,
        })
    }
    #[cfg(test)]
    pub(super) fn configure(
        &mut self,
        extent: vk::Extent2D,
        vsync: bool,
        policy: PresentModePolicy,
    ) -> Result<()> {
        self.configure_inner(extent, vsync, policy, None)
    }
    pub(super) fn configure_scene(
        &mut self,
        extent: vk::Extent2D,
        vsync: bool,
        policy: PresentModePolicy,
        uploads: &[TextureUpload<'_>],
    ) -> Result<()> {
        self.configure_inner(extent, vsync, policy, Some(uploads))
    }
    fn configure_inner(
        &mut self,
        extent: vk::Extent2D,
        vsync: bool,
        policy: PresentModePolicy,
        uploads: Option<&[TextureUpload<'_>]>,
    ) -> Result<()> {
        if extent.width == 0 || extent.height == 0 {
            self.suspended = true;
            return Ok(());
        }
        self.drain_offline_screenshots()?;
        self.suspended = true;
        self.ctx.wait_idle()?;
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), completed);
            scene.collect_retired(completed);
        }
        self.resources.take();
        self.next_screenshot = 0;
        if !self.ctx.has_surface() {
            self.sc.take();
            self.ctx.recreate_surface()?;
        }
        let old = self
            .sc
            .as_ref()
            .map_or(vk::SwapchainKHR::null(), |sc| sc.raw);
        let next = match Swapchain::new(
            Arc::clone(&self.ctx),
            extent,
            vsync,
            policy,
            old,
        ) {
            Ok(Some(next)) => next,
            Ok(None) => return Ok(()),
            Err(error)
                if error.downcast_ref::<vk::Result>().is_some_and(|&e| {
                    e == vk::Result::ERROR_OUT_OF_DATE_KHR || e == vk::Result::NOT_READY
                }) =>
            {
                self.sc.take();
                return Ok(());
            }
            Err(error) => {
                self.sc.take();
                return Err(error);
            }
        };
        self.sc = Some(next);
        self.resources = Some(ClearResources::new(
            Arc::clone(&self.ctx),
            self.sc.as_ref().unwrap(),
            uploads.is_some(),
        )?);
        if let Some(uploads) = uploads {
            let sc = self.sc.as_ref().unwrap();
            // Compatible render passes have the same format, sample count
            // and attachment references. Extent and mode changes must not
            // invalidate immutable textures, pipelines or cached meshes.
            // These prototype uploads define the session asset set.
            if let Some((format, scene)) = &mut self.scene {
                if *format != sc.config.format {
                    scene.rebuild_main(self.resources.as_ref().unwrap().pass)?;
                    *format = sc.config.format;
                }
                scene.ensure_slots(sc.slot_count())?;
            } else {
                self.scene = Some((
                    sc.config.format,
                    Scene::new(
                        Arc::clone(&self.ctx),
                        self.resources.as_ref().unwrap().pass,
                        &mut self.queue,
                        sc.slot_count(),
                        uploads,
                    )?,
                ));
            }
        } else {
            self.scene.take();
        }
        self.suspended = false;
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn extent(&self) -> vk::Extent2D {
        if self.suspended {
            return vk::Extent2D::default();
        }
        self.sc
            .as_ref()
            .map_or(vk::Extent2D::default(), |sc| sc.config.extent)
    }
    pub(super) fn recover_surface(
        &mut self,
        extent: vk::Extent2D,
        vsync: bool,
        policy: PresentModePolicy,
    ) -> Result<()> {
        self.suspended = true;
        self.ctx.wait_idle()?;
        self.resources.take();
        self.sc.take();
        self.ctx.recreate_surface()?;
        self.configure_scene(extent, vsync, policy, &[])
    }
    pub(super) fn window_extent(&self) -> vk::Extent2D {
        self.ctx.window_extent()
    }
    pub(super) fn is_suspended(&self) -> bool {
        self.suspended
    }
    pub(super) fn has_scene(&self) -> bool {
        self.scene.is_some()
    }

    #[cfg(test)]
    pub(super) fn format(&self) -> vk::Format {
        self.sc.as_ref().expect("configured surface").config.format
    }

    /// Exercise optional offscreen/non-surface submission and multiple
    /// submissions using one acquired image. The regular benchmark does
    /// exactly one surface submit per clear frame.
    #[cfg(test)]
    pub(super) fn draw(
        &mut self,
        pressure: bool,
        capture: bool,
        split: bool,
        offscreen: bool,
    ) -> Result<(Stats, Option<(u64, [u8; 4])>)> {
        self.draw_inner(
            pressure,
            capture,
            split,
            offscreen,
            false,
            None,
            &[],
            &LocalLookup,
        )
    }
    #[cfg(test)]
    pub(super) fn draw_scene(
        &mut self,
        frame: &RenderFrame,
        pressure: bool,
        capture: bool,
        split: bool,
        offscreen: bool,
    ) -> Result<(Stats, Option<(u64, [u8; 4])>)> {
        self.draw_inner(
            pressure,
            capture,
            split,
            offscreen,
            false,
            Some(frame),
            &[],
            &LocalLookup,
        )
    }
    #[cfg(test)]
    pub(super) fn draw_scene_updates(
        &mut self,
        frame: &RenderFrame,
        updates: &[TextureUpdate<'_>],
        pressure: bool,
        capture: bool,
        split: bool,
        offscreen: bool,
    ) -> Result<(Stats, Option<(u64, [u8; 4])>)> {
        self.draw_inner(
            pressure,
            capture,
            split,
            offscreen,
            false,
            Some(frame),
            updates,
            &LocalLookup,
        )
    }
    pub(super) fn create_asset(
        &mut self,
        sampler: SamplerDesc,
        data: PixelData<'_>,
    ) -> Result<Texture> {
        let scene = &mut self.scene.as_mut().ok_or("Vulkan scene unavailable")?.1;
        scene.collect_assets(self.queue.last(), self.queue.completed());
        scene.create_asset(sampler, data, self.queue.completed())
    }
    pub(super) fn update_asset(&mut self, texture: &Texture, data: PixelData<'_>) -> Result<()> {
        self.scene
            .as_mut()
            .ok_or("Vulkan scene unavailable")?
            .1
            .update_asset(texture, data, self.queue.completed())
    }
    pub(super) fn set_projection(&mut self, projection: ProjectionMatrix) {
        if let Some((_, scene)) = &mut self.scene {
            scene.set_projection(projection);
        }
    }
    pub(super) fn can_capture(&self) -> bool {
        self.resources
            .as_ref()
            .is_some_and(|resources| resources.readback.is_some())
    }
    pub(super) fn take_capture(&mut self) -> Result<RgbaImage> {
        if let Some(image) = self.captured.take() {
            return Ok(image);
        }
        if let Some(image) = self.ready_captures.pop_front() {
            return Ok(image);
        }
        self.capture_pending_screenshot()
    }
    pub(super) fn draw_app(
        &mut self,
        frame: &RenderFrame,
        textures: &(impl TextureLookup + ?Sized),
        pressure: bool,
        capture: bool,
        offline_capture: bool,
    ) -> Result<Stats> {
        self.draw_inner(
            pressure,
            capture,
            false,
            false,
            offline_capture,
            Some(frame),
            &[],
            &AppLookup(textures),
        )
        .map(|(stats, _)| stats)
    }
    #[cfg(test)]
    pub(super) fn asset_counts(&self) -> (usize, usize, usize) {
        self.scene.as_ref().unwrap().1.asset_counts()
    }
    #[cfg(test)]
    pub(super) fn max_staging_bytes(&self) -> usize {
        self.scene.as_ref().unwrap().1.max_staging_bytes()
    }
    #[cfg(test)]
    pub(super) fn allocator_stats(&self) -> (super::memory::MemoryStats, usize) {
        (
            self.ctx.memory_stats(),
            self.scene.as_ref().unwrap().1.descriptor_slabs(),
        )
    }
    fn draw_inner(
        &mut self,
        pressure: bool,
        capture: bool,
        split: bool,
        offscreen: bool,
        offline_capture: bool,
        scene: Option<&RenderFrame>,
        updates: &[TextureUpdate<'_>],
        lookup: &impl Lookup,
    ) -> Result<(Stats, Option<(u64, [u8; 4])>)> {
        let mut stats = Stats::default();
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), self.queue.completed());
        }
        if self.suspended {
            return Ok((stats, None));
        }
        if offscreen {
            unsafe { self.queue.submit(&[], None, None)? };
            self.completion.observe(self.queue.completed());
        }
        let mut upload_bytes = 0;
        if let Some(frame) = scene {
            let renderer = &mut self.scene.as_mut().expect("configured scene").1;
            upload_bytes = renderer.validate_updates(updates)?;
            let result =
                renderer.draw_offscreen(&mut self.queue, frame, updates, upload_bytes, lookup)?;
            stats.vertices = result.vertices;
            stats.submit_ns = result.submit_ns;
            stats.prepare_ns = result.prepare_ns;
            stats.upload_ns = result.upload_ns;
            stats.setup_ns = result.setup_ns;
            stats.record_ns = result.record_ns;
            if !frame.render_targets.is_empty() {
                self.completion.observe(self.queue.completed());
            }
            if !frame.render_targets.is_empty() {
                upload_bytes = 0;
            }
        }
        if offline_capture {
            let frame = scene.ok_or("offline screenshot requires a render frame")?;
            return self.draw_offline(stats, frame, updates, upload_bytes, lookup);
        }
        let sc = self.sc.as_mut().unwrap();
        let resources = self.resources.as_ref().unwrap();
        let started = Instant::now();
        let result = sc.acquire(&mut self.queue)?;
        stats.acquire_ns = started.elapsed().as_nanos() as u64;
        let frame = match result {
            AcquireOutcome::Frame(frame) => frame,
            AcquireOutcome::Timeout => return Ok((stats, None)),
            AcquireOutcome::Outdated => {
                stats.outdated = true;
                return Ok((stats, None));
            }
            AcquireOutcome::Lost => {
                stats.lost = true;
                return Ok((stats, None));
            }
        };
        stats.slot = frame.slot;
        stats.image = frame.image;
        stats.suboptimal = frame.suboptimal;
        if let Some(scene) = scene {
            let renderer = &mut self.scene.as_mut().expect("configured scene").1;
            let (prepare, upload, storage) = renderer.prepare(frame.slot, scene)?;
            stats.prepare_ns += prepare;
            stats.upload_ns += upload;
            stats.storage = storage;
        }
        let device = self.ctx.device();
        let setup_started = Instant::now();
        let commands = &resources.commands[frame.slot];
        // Slot acquisition already waited for the latest submission which
        // used its command pool. No reset of an in-flight command buffer.
        unsafe {
            device.reset_command_pool(commands.pool, vk::CommandPoolResetFlags::empty())?;
        }
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let image = sc.images[frame.image];
        let extent = sc.config.extent;
        let cmd = commands.buffers[0];
        unsafe {
            device.begin_command_buffer(cmd, &begin)?;
        }
        stats.setup_ns += setup_started.elapsed().as_nanos() as u64;
        let record_started = Instant::now();
        if upload_bytes != 0 {
            self.scene
                .as_mut()
                .expect("configured scene")
                .1
                .record_main_updates(cmd, frame.slot, updates, upload_bytes)?;
        }
        stats.vertices = stats.vertices.saturating_add(resources.record(
            cmd,
            image,
            resources.framebuffers[frame.image],
            frame.slot,
            extent,
            scene.map(|frame| (&self.scene.as_ref().expect("configured scene").1, frame)),
            lookup,
        ));
        if !split {
            resources.finish_image(cmd, image, extent, capture)?;
        }
        unsafe {
            device.end_command_buffer(cmd)?;
        }
        stats.record_ns += record_started.elapsed().as_nanos() as u64;
        let started = Instant::now();
        let pending = match &self.scene {
            Some((_, scene)) => scene.finish_pending()?,
            None => None,
        };
        let commands_to_submit = [pending.unwrap_or(vk::CommandBuffer::null()), cmd];
        stats.submission = unsafe {
            sc.submit(
                &mut self.queue,
                &commands_to_submit[usize::from(pending.is_none())..],
            )?
        };
        if let Some((_, scene)) = &mut self.scene {
            scene.submitted_assets(stats.submission);
            scene.collect_assets(self.queue.last(), self.queue.completed());
        }
        self.completion.observe(self.queue.completed());
        stats.submit_ns += started.elapsed().as_nanos() as u64;
        if split {
            let cmd = commands.buffers[1];
            unsafe {
                device.begin_command_buffer(cmd, &begin)?;
            }
            resources.finish_image(cmd, image, extent, capture)?;
            unsafe {
                device.end_command_buffer(cmd)?;
            }
            let started = Instant::now();
            stats.submission = unsafe { sc.submit(&mut self.queue, &[cmd])? };
            stats.submit_ns += started.elapsed().as_nanos() as u64;
            self.completion.observe(self.queue.completed());
        }
        let present_id = self.completion.register(stats.submission);
        let started = Instant::now();
        match sc.present()? {
            PresentOutcome::Presented => stats.presented = true,
            PresentOutcome::Suboptimal => {
                stats.presented = true;
                stats.suboptimal = true;
            }
            PresentOutcome::Outdated => stats.outdated = true,
            PresentOutcome::Lost => stats.lost = true,
        }
        stats.present_ns = started.elapsed().as_nanos() as u64;
        if pressure || capture {
            let started = Instant::now();
            assert!(self.queue.wait(stats.submission, u64::MAX)?);
            self.queue.poll_completed()?;
            stats.wait_ns = started.elapsed().as_nanos() as u64;
            self.completion.observe(self.queue.completed());
        }
        stats.completed = self.queue.completed();
        stats.present_stats = self.completion.stats(
            sc.config.mode,
            present_id,
            (stats.acquire_ns / 1000).min(u32::MAX as u64) as u32,
            (stats.wait_ns / 1000).min(u32::MAX as u64) as u32,
            pressure,
            capture,
            stats.suboptimal,
        );
        let pixels = if capture {
            let (digest, image) = resources
                .readback
                .as_ref()
                .ok_or("no readback buffer")?
                .snapshot(sc.config.format, extent, scene.is_none())?;
            self.captured = Some(image);
            Some(digest)
        } else {
            None
        };
        Ok((stats, pixels))
    }

    fn draw_offline(
        &mut self,
        mut stats: Stats,
        frame: &RenderFrame,
        updates: &[TextureUpdate<'_>],
        upload_bytes: usize,
        lookup: &impl Lookup,
    ) -> Result<(Stats, Option<(u64, [u8; 4])>)> {
        let sc = self.sc.as_ref().ok_or("Vulkan swapchain unavailable")?;
        let extent = sc.config.extent;
        let format = sc.config.format;
        let target_index = self.next_screenshot;
        self.resources
            .as_mut()
            .ok_or("Vulkan resources unavailable")?
            .ensure_screenshot_target(extent, format)?;
        while self
            .pending_screenshots
            .iter()
            .any(|pending| pending.target == target_index)
        {
            let image = self.capture_pending_screenshot()?;
            self.ready_captures.push_back(image);
        }
        self.scene
            .as_mut()
            .ok_or("Vulkan scene unavailable")?
            .1
            .ensure_slots(super::screenshot::CAPTURE_QUEUE_DEPTH)?;
        let target_last = self
            .resources
            .as_ref()
            .unwrap()
            .screenshots
            .as_ref()
            .unwrap()[target_index]
            .last_submission();
        if target_last > self.queue.completed() && !self.queue.wait(target_last, u64::MAX)? {
            return Err("offline screenshot slot wait timed out".into());
        }
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        let (command, image, framebuffer) = {
            let target = &self
                .resources
                .as_mut()
                .unwrap()
                .screenshots
                .as_mut()
                .unwrap()[target_index];
            let command = target.begin()?;
            (command, target.image(), target.framebuffer())
        };
        let (prepare, upload, storage) = {
            let scene = &mut self.scene.as_mut().ok_or("Vulkan scene unavailable")?.1;
            scene.collect_assets(self.queue.last(), self.queue.completed());
            scene.prepare(target_index, frame)?
        };
        stats.prepare_ns += prepare;
        stats.upload_ns += upload;
        stats.storage = storage;
        if upload_bytes != 0 {
            self.scene
                .as_mut()
                .ok_or("Vulkan scene unavailable")?
                .1
                .record_main_updates(command, target_index, updates, upload_bytes)?;
        }
        let record_started = Instant::now();
        stats.vertices = stats
            .vertices
            .saturating_add(self.resources.as_ref().unwrap().record(
                command,
                image,
                framebuffer,
                target_index,
                extent,
                Some((
                    &self.scene.as_ref().ok_or("Vulkan scene unavailable")?.1,
                    frame,
                )),
                lookup,
            ));
        self.resources
            .as_ref()
            .unwrap()
            .screenshots
            .as_ref()
            .unwrap()[target_index]
            .finish(command);
        unsafe {
            self.ctx.device().end_command_buffer(command)?;
        }
        stats.record_ns += record_started.elapsed().as_nanos() as u64;

        let pending = self
            .scene
            .as_ref()
            .ok_or("Vulkan scene unavailable")?
            .1
            .finish_pending()?;
        let commands = [pending.unwrap_or(vk::CommandBuffer::null()), command];
        let submit_started = Instant::now();
        let submission = unsafe {
            self.queue
                .submit(&commands[usize::from(pending.is_none())..], None, None)?
        };
        stats.submit_ns += submit_started.elapsed().as_nanos() as u64;
        if let Some((_, scene)) = &mut self.scene {
            scene.submitted_assets(submission);
            scene.collect_assets(self.queue.last(), self.queue.completed());
        }
        self.resources
            .as_mut()
            .unwrap()
            .screenshots
            .as_mut()
            .unwrap()[target_index]
            .set_last_submission(submission);
        self.pending_screenshots.push_back(PendingScreenshot {
            target: target_index,
            submission,
        });
        self.next_screenshot = (target_index + 1) % super::screenshot::CAPTURE_QUEUE_DEPTH;
        let completed = self.queue.completed();
        self.completion.observe(completed);
        stats.submission = submission;
        stats.completed = completed;
        stats.present_deferred = true;
        Ok((stats, None))
    }

    fn capture_pending_screenshot(&mut self) -> Result<RgbaImage> {
        let pending = self
            .pending_screenshots
            .pop_front()
            .ok_or("no native Vulkan screenshot captured")?;
        if !self.queue.wait(pending.submission, u64::MAX)? {
            return Err("offline screenshot readback timed out".into());
        }
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        let screenshots = self
            .resources
            .as_ref()
            .and_then(|resources| resources.screenshots.as_ref())
            .ok_or("offline screenshot resources unavailable")?;
        let image = screenshots
            .get(pending.target)
            .ok_or("offline screenshot target unavailable")?
            .capture()?;
        Ok(image)
    }

    fn drain_offline_screenshots(&mut self) -> Result<()> {
        while !self.pending_screenshots.is_empty() {
            let image = self.capture_pending_screenshot()?;
            self.ready_captures.push_back(image);
        }
        Ok(())
    }
    pub(super) fn wait_idle(&mut self) -> Result<()> {
        // Explicit idle/cleanup also flushes pending uploads with no drawable.
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), self.queue.completed());
            if let Some(command) = scene.finish_pending()? {
                let submission = unsafe { self.queue.submit(&[command], None, None)? };
                scene.submitted_assets(submission);
            }
        }
        self.ctx.wait_idle()?;
        assert!(self.queue.wait(self.queue.last(), u64::MAX)?);
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_retired(completed);
            scene.collect_assets(self.queue.last(), completed);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn retired_targets(&self) -> usize {
        self.scene
            .as_ref()
            .map_or(0, |(_, scene)| scene.retired_count())
    }
}
impl Drop for NativeClear {
    fn drop(&mut self) {
        let _ = self.ctx.wait_idle();
        self.resources.take();
        self.sc.take();
        self.scene.take();
    }
}
