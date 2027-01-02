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
    swapchain::{AcquireOutcome, Acquired, PresentOutcome, Swapchain},
    textures::{PixelData, TextureUpdate, TextureUpload},
};
#[cfg(feature = "offline-screenshot")]
#[path = "clear/offline_screenshot.rs"]
pub(super) mod offline_screenshot;
use crate::vk;
use deadlib_image::RgbaImage;
use deadlib_render_core::{
    DrawStorageStats, PresentModePolicy, PresentStats, ProjectionMatrix, RenderFrame, SamplerDesc,
};
use std::{sync::Arc, time::Instant};

pub(super) const CLEAR: [f32; 4] = [0.125, 0.375, 0.625, 1.0];
fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .base_mip_level(0)
        .level_count(1)
        .base_array_layer(0)
        .layer_count(1)
}

struct Readback {
    ctx: Arc<Context>,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    bytes: usize,
    coherent: bool,
}
impl Readback {
    fn new(ctx: Arc<Context>, width: u32, height: u32) -> Result<Self> {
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
    fn snapshot(
        &self,
        format: vk::Format,
        extent: vk::Extent2D,
        expect_uniform: bool,
    ) -> Result<((u64, [u8; 4]), RgbaImage)> {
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
        let bgra = matches!(
            format,
            vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB
        );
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
        unsafe { device.unmap_memory(self.memory) };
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
    /// Pipeline-compatible main pass ending directly in PRESENT_SRC_KHR so
    /// ordinary frames need zero manual layout-transition barriers.
    pass: vk::RenderPass,
    /// Pipeline-compatible pass ending in COLOR_ATTACHMENT_OPTIMAL for
    /// capture, split-submit stress, and offline screenshots.
    capture_pass: vk::RenderPass,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    commands: Vec<SlotCommands>,
    can_capture: bool,
    readback: Option<Readback>,
    depth: Option<Image>,
}
impl ClearResources {
    fn create_main_pass(
        device: &crate::api::Device,
        format: vk::Format,
        with_depth: bool,
        final_layout: vk::ImageLayout,
    ) -> Result<vk::RenderPass> {
        let attachment = [
            vk::AttachmentDescription::default()
                .format(format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(final_layout),
            vk::AttachmentDescription::default()
                .format(vk::Format::D32_SFLOAT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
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
            subpass = subpass.depth_stencil_attachment(&depth_reference);
        }
        let depth_stages = vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
            | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
        let depth_access = vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
            | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE;
        let color_access =
            vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE;
        // Chain the acquire semaphore wait (at COLOR_ATTACHMENT_OUTPUT) into
        // the automatic UNDEFINED -> COLOR_ATTACHMENT_OPTIMAL layout transition,
        // and serialize shared-depth reuse across consecutive frames.
        const SUBPASS_EXTERNAL: u32 = !0u32;
        let deps = [
            vk::SubpassDependency {
                src_subpass: SUBPASS_EXTERNAL,
                dst_subpass: 0,
                src_stage_mask: if with_depth {
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | depth_stages
                } else {
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                },
                dst_stage_mask: if with_depth {
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | depth_stages
                } else {
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                },
                src_access_mask: if with_depth {
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE
                } else {
                    vk::AccessFlags::empty()
                },
                dst_access_mask: if with_depth {
                    color_access | depth_access
                } else {
                    color_access
                },
                dependency_flags: vk::DependencyFlags::empty(),
            },
            vk::SubpassDependency {
                src_subpass: 0,
                dst_subpass: SUBPASS_EXTERNAL,
                src_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                dst_stage_mask: vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                src_access_mask: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                dst_access_mask: vk::AccessFlags::empty(),
                dependency_flags: vk::DependencyFlags::empty(),
            },
        ];
        let subpasses = [subpass];
        let mut info = vk::RenderPassCreateInfo::default()
            .attachments(&attachment[..1 + usize::from(with_depth)])
            .subpasses(&subpasses);
        info.dependency_count = deps.len() as u32;
        info.p_dependencies = deps.as_ptr();
        Ok(unsafe { device.create_render_pass(&info)? })
    }
    fn new(ctx: Arc<Context>, sc: &Swapchain, with_depth: bool) -> Result<Self> {
        let mut r = Self {
            ctx,
            pass: vk::RenderPass::null(),
            capture_pass: vk::RenderPass::null(),
            views: Vec::new(),
            framebuffers: Vec::new(),
            commands: Vec::new(),
            can_capture: false,
            readback: None,
            depth: None,
        };
        let device = r.ctx.device();
        let cfg = sc.config;
        if with_depth {
            r.depth = Some(Image::new(
                Arc::clone(&r.ctx),
                cfg.extent,
                vk::Format::D32_SFLOAT,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                vk::ImageAspectFlags::DEPTH,
            )?);
        }
        r.pass = Self::create_main_pass(
            device,
            cfg.format,
            with_depth,
            vk::ImageLayout::PRESENT_SRC_KHR,
        )?;
        r.capture_pass = Self::create_main_pass(
            device,
            cfg.format,
            with_depth,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        )?;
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
        r.can_capture = cfg.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC)
            && matches!(
                cfg.format,
                vk::Format::B8G8R8A8_UNORM
                    | vk::Format::B8G8R8A8_SRGB
                    | vk::Format::R8G8B8A8_UNORM
                    | vk::Format::R8G8B8A8_SRGB
            );
        Ok(r)
    }
    fn ensure_readback(&mut self, extent: vk::Extent2D) -> Result<&Readback> {
        if !self.can_capture {
            return Err("native surface cannot be captured as RGBA8".into());
        }
        if self.readback.is_none() {
            self.readback = Some(Readback::new(
                Arc::clone(&self.ctx),
                extent.width,
                extent.height,
            )?);
        }
        Ok(self.readback.as_ref().unwrap())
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
        framebuffer: vk::Framebuffer,
        slot: usize,
        extent: vk::Extent2D,
        direct_present: bool,
        scene: Option<(&Scene, &RenderFrame)>,
        lookup: &impl Lookup,
    ) -> u32 {
        let device = self.ctx.device();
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
            .render_pass(if direct_present {
                self.pass
            } else {
                self.capture_pass
            })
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
        &mut self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        extent: vk::Extent2D,
        capture: bool,
    ) -> Result<()> {
        if capture {
            let readback_buffer = self.ensure_readback(extent)?.buffer;
            let device = self.ctx.device();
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
                    readback_buffer,
                    &[copy],
                );
            }
            let host = vk::BufferMemoryBarrier::default()
                .buffer(readback_buffer)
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
}
impl Drop for ClearResources {
    fn drop(&mut self) {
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
            if self.capture_pass != vk::RenderPass::null() {
                device.destroy_render_pass(self.capture_pass);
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
    pub(super) present_returned_at: Option<Instant>,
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
pub(super) struct NativeClear {
    ctx: Arc<Context>,
    resources: Option<ClearResources>,
    sc: Option<Swapchain>,
    queue: QueueSync,
    scene: Option<(vk::Format, Scene)>,
    suspended: bool,
    pending_acquired: Option<(Acquired, u64)>,
    completion: Completions,
    captured: Option<RgbaImage>,
    #[cfg(feature = "offline-screenshot")]
    offline_screenshots: offline_screenshot::CaptureState,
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
            pending_acquired: None,
            completion: Completions::default(),
            captured: None,
            #[cfg(feature = "offline-screenshot")]
            offline_screenshots: offline_screenshot::CaptureState::default(),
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
        self.drain_before_resource_clear()?;
        self.suspended = true;
        self.pending_acquired = None;
        self.ctx.wait_idle()?;
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), completed);
            scene.collect_retired(completed);
        }
        self.clear_resources();
        if !self.ctx.has_surface() {
            self.sc.take();
            self.ctx.recreate_surface()?;
        }
        let old = self
            .sc
            .as_ref()
            .map_or(vk::SwapchainKHR::null(), |sc| sc.raw);
        let next = match Swapchain::new(Arc::clone(&self.ctx), extent, vsync, policy, old) {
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
                scene.ensure_slots(sc.images.len())?;
            } else {
                self.scene = Some((
                    sc.config.format,
                    Scene::new(
                        Arc::clone(&self.ctx),
                        self.resources.as_ref().unwrap().pass,
                        &mut self.queue,
                        sc.images.len(),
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
        self.drain_before_resource_clear()?;
        self.suspended = true;
        self.pending_acquired = None;
        self.ctx.wait_idle()?;
        self.clear_resources();
        self.sc.take();
        self.ctx.recreate_surface()?;
        self.configure_scene(extent, vsync, policy, &[])
    }
    fn drain_before_resource_clear(&mut self) -> Result<()> {
        #[cfg(feature = "offline-screenshot")]
        self.drain_offline_screenshots()?;
        Ok(())
    }
    fn clear_resources(&mut self) {
        #[cfg(feature = "offline-screenshot")]
        self.offline_screenshots.clear_targets();
        self.resources.take();
    }
    pub(super) fn window_extent(&self) -> vk::Extent2D {
        self.ctx.window_extent()
    }
    #[inline]
    pub(super) fn wayland_fullscreen_changed(&self) -> bool {
        self.sc
            .as_ref()
            .is_some_and(|sc| sc.config.wayland_fullscreen != self.ctx.is_wayland_fullscreen())
    }
    pub(super) fn is_suspended(&self) -> bool {
        self.suspended
    }
    pub(super) fn has_scene(&self) -> bool {
        self.scene.is_some()
    }

    #[cfg(test)]
    pub(super) fn swapchain(&self) -> &Swapchain {
        self.sc.as_ref().expect("configured surface")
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
        self.draw_inner(pressure, capture, split, offscreen, None, &[], &LocalLookup)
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
        let needs_poll = self.queue.completed() < self.queue.last()
            && self
                .scene
                .as_ref()
                .is_some_and(|(_, scene)| !scene.has_reusable_asset_batch(self.queue.completed()));
        if needs_poll {
            let _ = self.queue.poll_completed();
        }
        let scene = &mut self.scene.as_mut().ok_or("Vulkan scene unavailable")?.1;
        scene.collect_assets(self.queue.last(), self.queue.completed());
        scene.create_asset(sampler, data, self.queue.completed())
    }
    pub(super) fn update_asset(&mut self, texture: &Texture, data: PixelData<'_>) -> Result<()> {
        let needs_poll = self.queue.completed() < self.queue.last()
            && self
                .scene
                .as_ref()
                .is_some_and(|(_, scene)| !scene.has_reusable_asset_batch(self.queue.completed()));
        if needs_poll {
            let _ = self.queue.poll_completed();
        }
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
            .is_some_and(|resources| resources.can_capture)
    }
    /// Acquire the next swapchain slot before gameplay simulation and scene
    /// composition so VSync/FIFO waits happen prior to sampling audio time.
    pub(super) fn prepare_frame(&mut self) -> Result<(bool, bool)> {
        if self.suspended || self.pending_acquired.is_some() {
            return Ok((false, false));
        }
        let Some(sc) = self.sc.as_mut() else {
            return Ok((false, false));
        };
        let started = Instant::now();
        let outcome = sc.acquire(&mut self.queue)?;
        let acquire_ns = started.elapsed().as_nanos() as u64;
        if self.queue.completed() < self.queue.last() {
            let _ = self.queue.poll_completed();
        }
        self.completion.observe(self.queue.completed());
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), self.queue.completed());
        }
        match outcome {
            AcquireOutcome::Frame(frame) => {
                self.pending_acquired = Some((frame, acquire_ns));
                Ok((false, false))
            }
            AcquireOutcome::Timeout => Ok((false, false)),
            AcquireOutcome::Outdated => Ok((true, false)),
            AcquireOutcome::Lost => Ok((false, true)),
        }
    }
    pub(super) fn take_capture(&mut self) -> Option<RgbaImage> {
        self.captured.take()
    }
    pub(super) fn draw_app(
        &mut self,
        frame: &RenderFrame,
        textures: &(impl TextureLookup + ?Sized),
        pressure: bool,
        capture: bool,
    ) -> Result<Stats> {
        self.draw_inner(
            pressure,
            capture,
            false,
            false,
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
        scene: Option<&RenderFrame>,
        updates: &[TextureUpdate<'_>],
        lookup: &impl Lookup,
    ) -> Result<(Stats, Option<(u64, [u8; 4])>)> {
        let mut stats = Stats::default();
        if self.suspended {
            if let Some((_, scene)) = &mut self.scene {
                scene.collect_assets(self.queue.last(), self.queue.completed());
            }
            return Ok((stats, None));
        }
        if offscreen {
            unsafe { self.queue.submit(&[], None, None)? };
            self.completion.observe(self.queue.completed());
        }
        let upload_bytes = if scene.is_some() {
            self.scene
                .as_ref()
                .expect("configured scene")
                .1
                .validate_updates(updates)?
        } else {
            0
        };
        let sc = self.sc.as_mut().unwrap();
        let frame = if let Some((acquired, acquire_ns)) = self.pending_acquired.take() {
            stats.acquire_ns = acquire_ns;
            acquired
        } else {
            let started = Instant::now();
            let result = sc.acquire(&mut self.queue)?;
            stats.acquire_ns = started.elapsed().as_nanos() as u64;
            if self.queue.completed() < self.queue.last() {
                let _ = self.queue.poll_completed();
            }
            match result {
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
            }
        };
        self.completion.observe(self.queue.completed());
        stats.slot = frame.slot;
        stats.image = frame.image;
        stats.suboptimal = frame.suboptimal;
        if let Some(scene) = scene {
            let renderer = &mut self.scene.as_mut().expect("configured scene").1;
            let (prepare, upload, storage) =
                renderer.prepare(frame.slot, scene, self.queue.last(), self.queue.completed())?;
            stats.prepare_ns += prepare;
            stats.upload_ns += upload;
            stats.storage = storage;
        }
        let resources = self.resources.as_mut().unwrap();
        let device = self.ctx.device();
        let setup_started = Instant::now();
        let pool = resources.commands[frame.slot].pool;
        let cmd = resources.commands[frame.slot].buffers[0];
        let split_cmd = resources.commands[frame.slot].buffers[1];
        // Slot acquisition already waited for the latest submission which
        // used its command pool. No reset of an in-flight command buffer.
        unsafe {
            device.reset_command_pool(pool, vk::CommandPoolResetFlags::empty())?;
        }
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let image = sc.images[frame.image];
        let extent = sc.config.extent;
        unsafe {
            device.begin_command_buffer(cmd, &begin)?;
        }
        let record_started = Instant::now();
        stats.setup_ns += record_started.duration_since(setup_started).as_nanos() as u64;
        if let Some((_, renderer)) = &mut self.scene {
            renderer.record_pending_assets(cmd)?;
        }
        if upload_bytes != 0 {
            self.scene
                .as_mut()
                .expect("configured scene")
                .1
                .record_main_updates(cmd, frame.slot, updates, upload_bytes)?;
        }
        if let Some(scene_frame) = scene
            && !scene_frame.render_targets.is_empty()
        {
            let renderer = &mut self.scene.as_mut().expect("configured scene").1;
            stats.vertices = stats.vertices.saturating_add(renderer.record_offscreen(
                cmd,
                frame.slot,
                scene_frame,
                lookup,
            ));
        }
        let direct_present = !capture && !split;
        stats.vertices = stats.vertices.saturating_add(resources.record(
            cmd,
            resources.framebuffers[frame.image],
            frame.slot,
            extent,
            direct_present,
            scene.map(|frame| (&self.scene.as_ref().expect("configured scene").1, frame)),
            lookup,
        ));
        if !split && !direct_present {
            resources.finish_image(cmd, image, extent, capture)?;
        }
        unsafe {
            device.end_command_buffer(cmd)?;
        }
        let submit_started = Instant::now();
        stats.record_ns += submit_started.duration_since(record_started).as_nanos() as u64;
        stats.submission = unsafe { sc.submit(&mut self.queue, &[cmd])? };
        if let Some((_, scene)) = &mut self.scene {
            scene.submitted_assets(stats.submission);
        }
        let after_submit = Instant::now();
        stats.submit_ns += after_submit.duration_since(submit_started).as_nanos() as u64;
        let present_started = if split {
            let cmd = split_cmd;
            unsafe {
                device.begin_command_buffer(cmd, &begin)?;
            }
            resources.finish_image(cmd, image, extent, capture)?;
            unsafe {
                device.end_command_buffer(cmd)?;
            }
            let split_started = Instant::now();
            stats.submission = unsafe { sc.submit(&mut self.queue, &[cmd])? };
            let after_split = Instant::now();
            stats.submit_ns += after_split.duration_since(split_started).as_nanos() as u64;
            after_split
        } else {
            after_submit
        };
        let present_id = self.completion.register(stats.submission);
        match sc.present()? {
            PresentOutcome::Presented => stats.presented = true,
            PresentOutcome::Suboptimal => {
                stats.presented = true;
                stats.suboptimal = true;
            }
            PresentOutcome::Outdated => stats.outdated = true,
            PresentOutcome::Lost => stats.lost = true,
        }
        let after_present = Instant::now();
        stats.present_returned_at = stats.presented.then_some(after_present);
        stats.present_ns = after_present.duration_since(present_started).as_nanos() as u64;
        if pressure || capture {
            assert!(self.queue.wait(stats.submission, u64::MAX)?);
            stats.wait_ns = after_present.elapsed().as_nanos() as u64;
        }
        let completed = self.queue.completed();
        self.completion.observe(completed);
        // Reclaim retired targets, dropped assets, and burst staging pages
        // AFTER present (and post-present wait) so destruction never sits on
        // the submit -> present critical path and sees the freshest completion.
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), completed);
            scene.collect_retired(completed);
        }
        stats.completed = completed;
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
        let completed = self.queue.completed();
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
        self.clear_resources();
        self.sc.take();
        self.scene.take();
    }
}
