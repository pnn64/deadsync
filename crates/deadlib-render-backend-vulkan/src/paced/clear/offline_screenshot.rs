use super::Image;
use super::{
    AppLookup, Context, Lookup, NativeClear, Readback, Result, Stats, TextureLookup, TextureUpdate,
};
use crate::vk;
use deadlib_image::RgbaImage;
use deadlib_render_core::RenderFrame;
use std::{collections::VecDeque, sync::Arc, time::Instant};

pub(super) const CAPTURE_QUEUE_DEPTH: usize = 10;

pub(super) struct ScreenshotTarget {
    ctx: Arc<Context>,
    extent: vk::Extent2D,
    format: vk::Format,
    color: Image,
    readback: Readback,
    framebuffer: vk::Framebuffer,
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
    last_submission: u64,
}

impl ScreenshotTarget {
    pub(super) fn new(
        ctx: Arc<Context>,
        pass: vk::RenderPass,
        extent: vk::Extent2D,
        format: vk::Format,
        depth: Option<vk::ImageView>,
    ) -> Result<Self> {
        if !matches!(
            format,
            vk::Format::R8G8B8A8_UNORM
                | vk::Format::R8G8B8A8_SRGB
                | vk::Format::B8G8R8A8_UNORM
                | vk::Format::B8G8R8A8_SRGB
        ) {
            return Err("offline Vulkan screenshots require an 8-bit RGBA surface format".into());
        }
        let source_features = unsafe {
            ctx.instance
                .get_physical_device_format_properties(ctx.physical, format)
        }
        .optimal_tiling_features;
        if !source_features.contains(vk::FormatFeatureFlags::TRANSFER_SRC) {
            return Err("offline screenshot source format does not support readback".into());
        }
        let color = Image::new(
            Arc::clone(&ctx),
            extent,
            format,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            vk::ImageAspectFlags::COLOR,
        )?;
        let readback = Readback::new(Arc::clone(&ctx), extent.width, extent.height)?;
        let mut target = Self {
            ctx,
            extent,
            format,
            color,
            readback,
            framebuffer: vk::Framebuffer::null(),
            pool: vk::CommandPool::null(),
            command: vk::CommandBuffer::null(),
            last_submission: 0,
        };
        let views = [target.color.view, depth.unwrap_or(vk::ImageView::null())];
        target.framebuffer = unsafe {
            target.ctx.device().create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(pass)
                    .attachments(&views[..1 + usize::from(depth.is_some())])
                    .width(extent.width)
                    .height(extent.height)
                    .layers(1),
            )?
        };
        target.pool = unsafe {
            target.ctx.device().create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(target.ctx.family)
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            )?
        };
        target.command = unsafe {
            target.ctx.device().allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(target.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?
        }[0];
        Ok(target)
    }

    pub(super) fn begin(&self) -> Result<vk::CommandBuffer> {
        unsafe {
            self.ctx
                .device()
                .reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())?;
            self.ctx.device().begin_command_buffer(
                self.command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
        }
        Ok(self.command)
    }

    pub(super) fn framebuffer(&self) -> vk::Framebuffer {
        self.framebuffer
    }

    pub(super) fn image(&self) -> vk::Image {
        self.color.raw
    }

    pub(super) fn last_submission(&self) -> u64 {
        self.last_submission
    }

    pub(super) fn set_last_submission(&mut self, submission: u64) {
        self.last_submission = submission;
    }

    pub(super) fn finish(&self, command: vk::CommandBuffer) -> Result<()> {
        self.color.barrier(
            command,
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
                width: self.extent.width,
                height: self.extent.height,
                depth: 1,
            });
        unsafe {
            self.ctx.device().cmd_copy_image_to_buffer(
                command,
                self.color.raw,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                self.readback.buffer,
                &[copy],
            );
            self.ctx.device().cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[],
                &[vk::BufferMemoryBarrier::default()
                    .buffer(self.readback.buffer)
                    .offset(0)
                    .size(vk::WHOLE_SIZE)
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)],
                &[],
            );
        }
        Ok(())
    }

    pub(super) fn capture(&self) -> Result<RgbaImage> {
        self.readback.snapshot_image(self.format, self.extent)
    }
}

fn rgba_bytes(format: vk::Format, data: &[u8]) -> Vec<u8> {
    let mut bytes = data.to_vec();
    if matches!(
        format,
        vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB
    ) {
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_swizzles_only_bgra_sources() {
        let bgra = [10, 20, 30, 40];
        let rgba = [10, 20, 30, 40];
        assert_eq!(
            rgba_bytes(vk::Format::B8G8R8A8_UNORM, &bgra),
            [30, 20, 10, 40]
        );
        assert_eq!(
            rgba_bytes(vk::Format::R8G8B8A8_UNORM, &rgba),
            [10, 20, 30, 40]
        );
    }
}

impl Drop for ScreenshotTarget {
    fn drop(&mut self) {
        unsafe {
            if self.pool != vk::CommandPool::null() {
                self.ctx.device().destroy_command_pool(self.pool);
            }
            if self.framebuffer != vk::Framebuffer::null() {
                self.ctx.device().destroy_framebuffer(self.framebuffer);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct CaptureState {
    targets: Option<Vec<ScreenshotTarget>>,
    ready: VecDeque<RgbaImage>,
    pending: VecDeque<PendingScreenshot>,
    next_target: usize,
}

impl CaptureState {
    fn ensure_targets(
        &mut self,
        ctx: Arc<Context>,
        pass: vk::RenderPass,
        extent: vk::Extent2D,
        format: vk::Format,
        depth: Option<vk::ImageView>,
    ) -> Result<()> {
        if self.targets.is_none() {
            let mut targets = Vec::with_capacity(CAPTURE_QUEUE_DEPTH);
            for _ in 0..CAPTURE_QUEUE_DEPTH {
                targets.push(ScreenshotTarget::new(
                    Arc::clone(&ctx),
                    pass,
                    extent,
                    format,
                    depth,
                )?);
            }
            self.targets = Some(targets);
        }
        Ok(())
    }

    pub(super) fn clear_targets(&mut self) {
        self.targets.take();
        self.next_target = 0;
    }
}

struct PendingScreenshot {
    target: usize,
    submission: u64,
}

impl Readback {
    fn snapshot_image(&self, format: vk::Format, extent: vk::Extent2D) -> Result<RgbaImage> {
        let device = self.ctx.device();
        let address = unsafe {
            device.map_memory(self.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
        };
        if !self.coherent {
            let range = vk::MappedMemoryRange::default()
                .memory(self.memory)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            if let Err(error) = unsafe { device.invalidate_mapped_memory_ranges(&[range]) } {
                unsafe { device.unmap_memory(self.memory) };
                return Err(error.into());
            }
        }
        let data = unsafe { std::slice::from_raw_parts(address.cast::<u8>(), self.bytes) };
        let bytes = rgba_bytes(format, data);
        unsafe { device.unmap_memory(self.memory) };
        RgbaImage::from_raw(extent.width, extent.height, bytes)
            .ok_or("native screenshot size mismatch".into())
    }
}

impl NativeClear {
    pub(in crate::paced) fn take_offline_capture(&mut self) -> Result<RgbaImage> {
        if let Some(image) = self.offline_screenshots.ready.pop_front() {
            return Ok(image);
        }
        self.capture_pending_screenshot()
    }

    pub(in crate::paced) fn draw_offline_app(
        &mut self,
        frame: &RenderFrame,
        textures: &(impl TextureLookup + ?Sized),
    ) -> Result<Stats> {
        let mut stats = Stats::default();
        if let Some((_, scene)) = &mut self.scene {
            scene.collect_assets(self.queue.last(), self.queue.completed());
        }
        if self.suspended {
            return Ok(stats);
        }

        let lookup = AppLookup(textures);
        let updates: &[TextureUpdate<'_>] = &[];
        let renderer = &mut self.scene.as_mut().ok_or("Vulkan scene unavailable")?.1;
        let upload_bytes = renderer.validate_updates(updates)?;
        let result =
            renderer.draw_offscreen(&mut self.queue, frame, updates, upload_bytes, &lookup)?;
        stats.vertices = result.vertices;
        stats.submit_ns = result.submit_ns;
        stats.prepare_ns = result.prepare_ns;
        stats.upload_ns = result.upload_ns;
        stats.setup_ns = result.setup_ns;
        stats.record_ns = result.record_ns;
        if !frame.render_targets.is_empty() {
            self.completion.observe(self.queue.completed());
        }
        let upload_bytes = if frame.render_targets.is_empty() {
            upload_bytes
        } else {
            0
        };
        self.draw_offline_screenshot(stats, frame, updates, upload_bytes, &lookup)
            .map(|(stats, _)| stats)
    }

    pub(super) fn draw_offline_screenshot(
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
        let target_index = self.offline_screenshots.next_target;
        // Swapchain frames and captures track completion independently. Keep their
        // mapped uploads disjoint until the swapchain is rebuilt at device idle.
        let first_capture_slot = sc.images.len();
        let scene_slot = first_capture_slot + target_index;
        let resources = self
            .resources
            .as_ref()
            .ok_or("Vulkan resources unavailable")?;
        self.offline_screenshots.ensure_targets(
            Arc::clone(&resources.ctx),
            resources.pass,
            extent,
            format,
            resources.depth.as_ref().map(|image| image.view),
        )?;
        while self
            .offline_screenshots
            .pending
            .iter()
            .any(|pending| pending.target == target_index)
        {
            let image = self.capture_pending_screenshot()?;
            self.offline_screenshots.ready.push_back(image);
        }
        self.scene
            .as_mut()
            .ok_or("Vulkan scene unavailable")?
            .1
            .ensure_slots(first_capture_slot + CAPTURE_QUEUE_DEPTH)?;
        let target_last = self
            .offline_screenshots
            .targets
            .as_ref()
            .and_then(|targets| targets.get(target_index))
            .ok_or("offline screenshot target unavailable")?
            .last_submission();
        if target_last > self.queue.completed() && !self.queue.wait(target_last, u64::MAX)? {
            return Err("offline screenshot slot wait timed out".into());
        }
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        let (command, image, framebuffer) = {
            let target = &self
                .offline_screenshots
                .targets
                .as_ref()
                .and_then(|targets| targets.get(target_index))
                .ok_or("offline screenshot target unavailable")?;
            let command = target.begin()?;
            (command, target.image(), target.framebuffer())
        };
        let (prepare, upload, storage) = {
            let scene = &mut self.scene.as_mut().ok_or("Vulkan scene unavailable")?.1;
            scene.collect_assets(self.queue.last(), self.queue.completed());
            scene.prepare(scene_slot, frame)?
        };
        stats.prepare_ns += prepare;
        stats.upload_ns += upload;
        stats.storage = storage;
        if upload_bytes != 0 {
            self.scene
                .as_mut()
                .ok_or("Vulkan scene unavailable")?
                .1
                .record_main_updates(command, scene_slot, updates, upload_bytes)?;
        }
        let record_started = Instant::now();
        stats.vertices = stats
            .vertices
            .saturating_add(self.resources.as_ref().unwrap().record(
                command,
                image,
                framebuffer,
                scene_slot,
                extent,
                Some((
                    &self.scene.as_ref().ok_or("Vulkan scene unavailable")?.1,
                    frame,
                )),
                lookup,
            ));
        self.offline_screenshots
            .targets
            .as_ref()
            .and_then(|targets| targets.get(target_index))
            .ok_or("offline screenshot target unavailable")?
            .finish(command)?;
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
        self.offline_screenshots
            .targets
            .as_mut()
            .and_then(|targets| targets.get_mut(target_index))
            .ok_or("offline screenshot target unavailable")?
            .set_last_submission(submission);
        self.offline_screenshots
            .pending
            .push_back(PendingScreenshot {
                target: target_index,
                submission,
            });
        self.offline_screenshots.next_target = (target_index + 1) % CAPTURE_QUEUE_DEPTH;
        let completed = self.queue.completed();
        self.completion.observe(completed);
        stats.submission = submission;
        stats.completed = completed;
        stats.present_deferred = true;
        Ok((stats, None))
    }

    pub(super) fn drain_offline_screenshots(&mut self) -> Result<()> {
        while !self.offline_screenshots.pending.is_empty() {
            let image = self.capture_pending_screenshot()?;
            self.offline_screenshots.ready.push_back(image);
        }
        Ok(())
    }

    fn capture_pending_screenshot(&mut self) -> Result<RgbaImage> {
        let pending = self
            .offline_screenshots
            .pending
            .pop_front()
            .ok_or("no native Vulkan screenshot captured")?;
        if !self.queue.wait(pending.submission, u64::MAX)? {
            return Err("offline screenshot readback timed out".into());
        }
        let completed = self.queue.poll_completed()?;
        self.completion.observe(completed);
        let targets = self
            .offline_screenshots
            .targets
            .as_ref()
            .ok_or("offline screenshot resources unavailable")?;
        let image = targets
            .get(pending.target)
            .ok_or("offline screenshot target unavailable")?
            .capture()?;
        Ok(image)
    }
}
