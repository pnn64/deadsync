use super::{
    clear::Readback,
    context::{Context, Result},
    resources::Image,
};
use crate::vk;
use deadlib_image::RgbaImage;
use std::sync::Arc;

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

    pub(super) fn finish(&self, command: vk::CommandBuffer) {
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
    }

    pub(super) fn capture(&self) -> Result<RgbaImage> {
        self.readback.snapshot_image(self.format, self.extent)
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
