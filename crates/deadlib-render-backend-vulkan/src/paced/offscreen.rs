//! Ordered actor-frame targets. Allocation is retained by graph slot, just
//! like the reference. Replaced targets are retired by queue completion.
use super::{
    context::{Context, Result},
    pipelines::Pipelines,
    resources::Image,
    retire::Retirement,
    textures::{TargetBinding, TextureBinding, Textures},
};
use crate::vk;
use deadlib_render_core::{DrawOp, RenderTargetFrame, TextureHandle, render_target_base_handle};
use std::sync::Arc;

const DEPTH_STAGES: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS.as_raw()
        | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS.as_raw(),
);
const DEPTH_ACCESS: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
        | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
);
const COLOR_ACCESS: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::COLOR_ATTACHMENT_READ.as_raw()
        | vk::AccessFlags::COLOR_ATTACHMENT_WRITE.as_raw(),
);

fn format(float: bool) -> vk::Format {
    if float {
        vk::Format::R16G16B16A16_SFLOAT
    } else {
        vk::Format::R8G8B8A8_UNORM
    }
}
fn pass_index(float: bool, depth: bool) -> usize {
    (float as usize) * 2 + depth as usize
}
struct PassFamily {
    ctx: Arc<Context>,
    clear: vk::RenderPass,
    preserve: vk::RenderPass,
    pipelines: [Option<Pipelines>; 2],
}
impl PassFamily {
    fn new(ctx: Arc<Context>, float: bool, depth: bool) -> Result<Self> {
        let mut result = Self {
            ctx,
            clear: vk::RenderPass::null(),
            preserve: vk::RenderPass::null(),
            pipelines: [None, None],
        };
        result.clear = result.make_pass(float, depth, false)?;
        result.preserve = result.make_pass(float, depth, true)?;
        for alpha in [false, true] {
            result.pipelines[alpha as usize] = Some(Pipelines::for_pass(
                Arc::clone(&result.ctx),
                result.clear,
                depth,
                alpha,
            )?);
        }
        Ok(result)
    }
    fn make_pass(&self, float: bool, depth: bool, preserve: bool) -> Result<vk::RenderPass> {
        let load = if preserve {
            vk::AttachmentLoadOp::LOAD
        } else {
            vk::AttachmentLoadOp::CLEAR
        };
        let attachments = [
            vk::AttachmentDescription::default()
                .format(format(float))
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(load)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
            vk::AttachmentDescription::default()
                .format(vk::Format::D16_UNORM)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(load)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
        ];
        let color = [vk::AttachmentReference::default()
            .attachment(0)
            .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
        let depth_ref = vk::AttachmentReference::default()
            .attachment(1)
            .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        let mut subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&color);
        if depth {
            subpass = subpass.depth_stencil_attachment(&depth_ref);
        }
        Ok(unsafe {
            self.ctx.device().create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&attachments[..1 + usize::from(depth)])
                    .subpasses(&[subpass]),
            )?
        })
    }
}
impl Drop for PassFamily {
    fn drop(&mut self) {
        self.pipelines[0].take();
        self.pipelines[1].take();
        unsafe {
            if self.clear != vk::RenderPass::null() {
                self.ctx.device().destroy_render_pass(self.clear);
            }
            if self.preserve != vk::RenderPass::null() {
                self.ctx.device().destroy_render_pass(self.preserve);
            }
        }
    }
}

struct Target {
    ctx: Arc<Context>,
    binding: TargetBinding,
    color: Image,
    depth: Option<Image>,
    framebuffer: vk::Framebuffer,
    extent: vk::Extent2D,
    handle: TextureHandle,
    float: bool,
    sampled: bool,
    initialized: bool,
}
impl Target {
    fn new(
        ctx: Arc<Context>,
        textures: &mut Textures,
        layout: vk::DescriptorSetLayout,
        pass: &PassFamily,
        frame: &RenderTargetFrame,
    ) -> Result<Self> {
        let extent = vk::Extent2D {
            width: frame.width.max(1),
            height: frame.height.max(1),
        };
        let color = Image::new(
            Arc::clone(&ctx),
            extent,
            format(frame.float_color),
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST,
            vk::ImageAspectFlags::COLOR,
        )?;
        let depth = if frame.depth {
            Some(Image::new(
                Arc::clone(&ctx),
                extent,
                vk::Format::D16_UNORM,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                vk::ImageAspectFlags::DEPTH,
            )?)
        } else {
            None
        };
        let binding = textures.target_binding(layout, color.view)?;
        let views = [
            color.view,
            depth
                .as_ref()
                .map_or(vk::ImageView::null(), |image| image.view),
        ];
        let framebuffer = unsafe {
            ctx.device().create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(pass.clear)
                    .attachments(&views[..1 + usize::from(frame.depth)])
                    .width(extent.width)
                    .height(extent.height)
                    .layers(1),
            )?
        };
        Ok(Self {
            ctx,
            binding,
            color,
            depth,
            framebuffer,
            extent,
            handle: frame.texture_handle,
            float: frame.float_color,
            sampled: false,
            initialized: false,
        })
    }
    fn matches(&self, frame: &RenderTargetFrame) -> bool {
        self.handle == frame.texture_handle
            && self.extent.width == frame.width.max(1)
            && self.extent.height == frame.height.max(1)
            && self.float == frame.float_color
            && self.depth.is_some() == frame.depth
    }
    fn initialize_color(&mut self, cmd: vk::CommandBuffer) {
        if self.sampled {
            return;
        }
        // Newly allocated targets can be sampled by an earlier pass, before
        // their first draw. WGPU initializes such reads to transparent zero.
        self.color.barrier(
            cmd,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::AccessFlags::empty(),
            vk::AccessFlags::TRANSFER_WRITE,
        );
        unsafe {
            self.ctx.device().cmd_clear_color_image(
                cmd,
                self.color.raw,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue { float32: [0.0; 4] },
                &[self.color.range],
            );
        }
        self.color.barrier(
            cmd,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::SHADER_READ,
        );
        self.sampled = true;
    }
    fn begin(&self, cmd: vk::CommandBuffer, pass: &PassFamily, frame: &RenderTargetFrame) {
        let (old, stage, access) = if self.sampled {
            (
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::AccessFlags::SHADER_READ,
            )
        } else {
            (
                vk::ImageLayout::UNDEFINED,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::AccessFlags::empty(),
            )
        };
        let mut barriers = [vk::ImageMemoryBarrier::default(); 2];
        let mut count = 1usize;
        barriers[0] = vk::ImageMemoryBarrier::default()
            .image(self.color.raw)
            .old_layout(old)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .subresource_range(self.color.range)
            .src_access_mask(access)
            .dst_access_mask(COLOR_ACCESS)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
        let mut src_stage = stage;
        let mut dst_stage = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
        if let Some(depth) = &self.depth {
            let (d_old, d_stage, d_access) = if self.initialized {
                (
                    vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                    DEPTH_STAGES,
                    DEPTH_ACCESS,
                )
            } else {
                (
                    vk::ImageLayout::UNDEFINED,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::AccessFlags::empty(),
                )
            };
            barriers[1] = vk::ImageMemoryBarrier::default()
                .image(depth.raw)
                .old_layout(d_old)
                .new_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .subresource_range(depth.range)
                .src_access_mask(d_access)
                .dst_access_mask(DEPTH_ACCESS)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            src_stage |= d_stage;
            dst_stage |= DEPTH_STAGES;
            count = 2;
        }
        unsafe {
            self.ctx.device().cmd_pipeline_barrier(
                cmd,
                src_stage,
                dst_stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &barriers[..count],
            );
        }
        let clear = [
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, if frame.alpha { 0.0 } else { 1.0 }],
                },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 1.0,
                    stencil: 0,
                },
            },
        ];
        let info = vk::RenderPassBeginInfo::default()
            .render_pass(if frame.preserve && self.initialized {
                pass.preserve
            } else {
                pass.clear
            })
            .framebuffer(self.framebuffer)
            // Attachment clears include padding outside the logical viewport.
            .render_area(vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent: self.extent,
            })
            .clear_values(&clear[..1 + usize::from(frame.depth)]);
        unsafe {
            self.ctx
                .device()
                .cmd_begin_render_pass(cmd, &info, vk::SubpassContents::INLINE);
        }
    }
    fn end(&mut self, cmd: vk::CommandBuffer) {
        unsafe {
            self.ctx.device().cmd_end_render_pass(cmd);
        }
        self.color.barrier(
            cmd,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            vk::AccessFlags::SHADER_READ,
        );
        self.initialized = true;
        self.sampled = true;
    }
}
impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            self.ctx.device().destroy_framebuffer(self.framebuffer);
        }
        // The pool is destroyed before the image views and memory by field order.
    }
}

pub(super) struct Offscreen {
    ctx: Arc<Context>,
    handles: Vec<TextureHandle>,
    targets: Vec<Target>,
    retired: Retirement<Target>,
    passes: Vec<PassFamily>,
}
impl Offscreen {
    pub(super) fn new(ctx: Arc<Context>) -> Result<Self> {
        let mut passes = Vec::with_capacity(4);
        for float in [false, true] {
            for depth in [false, true] {
                passes.push(PassFamily::new(Arc::clone(&ctx), float, depth)?);
            }
        }
        Ok(Self {
            ctx,
            handles: Vec::new(),
            targets: Vec::new(),
            retired: Retirement::default(),
            passes,
        })
    }
    pub(super) fn ensure(
        &mut self,
        textures: &mut Textures,
        layout: vk::DescriptorSetLayout,
        frames: &[RenderTargetFrame],
        last: u64,
        completed: u64,
    ) -> Result<()> {
        self.retired.collect(completed);
        for (index, frame) in frames.iter().enumerate() {
            if self
                .targets
                .get(index)
                .is_some_and(|target| target.matches(frame))
            {
                continue;
            }
            if let Some(pos) = self.targets[index.min(self.targets.len())..]
                .iter()
                .position(|target| target.matches(frame))
            {
                let pos = index + pos;
                self.targets.swap(index, pos);
                self.handles.swap(index, pos);
                continue;
            }
            let pass = &self.passes[pass_index(frame.float_color, frame.depth)];
            let target = Target::new(Arc::clone(&self.ctx), textures, layout, pass, frame)?;
            if let Some(old) = self.targets.get_mut(index) {
                self.handles[index] = frame.texture_handle;
                self.retired.push(last, std::mem::replace(old, target));
            } else {
                self.handles.push(frame.texture_handle);
                self.targets.push(target);
            }
        }
        self.retired.collect(completed);
        Ok(())
    }
    pub(super) fn initialize(&mut self, cmd: vk::CommandBuffer, frames: &[RenderTargetFrame]) {
        for (index, target) in self.targets[..frames.len()].iter_mut().enumerate() {
            // On the ordinary path, the first use is the attachment clear.
            // Only a new target read by a preceding pass needs an explicit
            // zero initialization. Do not scan draw ops on warmed frames.
            if !target.sampled
                && frames[..index].iter().flat_map(|pass| &pass.ops).any(|op| {
                    let matches = |handle| render_target_base_handle(handle) == target.handle;
                    match op {
                        DrawOp::Sprite(run) => matches(run.texture_handle),
                        DrawOp::TexturedMesh(run) => {
                            matches(run.texture_handle) || matches(run.additive_texture)
                        }
                        DrawOp::Mesh(_) => false,
                    }
                })
            {
                target.initialize_color(cmd);
            }
        }
    }
    pub(super) fn begin(
        &self,
        cmd: vk::CommandBuffer,
        index: usize,
        frame: &RenderTargetFrame,
    ) -> &Pipelines {
        let pass = &self.passes[pass_index(frame.float_color, frame.depth)];
        self.targets[index].begin(cmd, pass, frame);
        pass.pipelines[frame.alpha as usize].as_ref().unwrap()
    }
    pub(super) fn end(&mut self, cmd: vk::CommandBuffer, index: usize) {
        self.targets[index].end(cmd);
    }
    #[inline]
    pub(super) fn get(&self, handle: TextureHandle) -> Option<&TextureBinding> {
        let handle = render_target_base_handle(handle);
        let index = self.handles.iter().position(|&h| h == handle)?;
        Some(&self.targets[index].binding.binding)
    }
    pub(super) fn collect(&mut self, completed: u64) {
        self.retired.collect(completed);
    }
    #[cfg(test)]
    pub(super) fn retired_count(&self) -> usize {
        self.retired.len()
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[test]
#[ignore = "requires native Vulkan and synchronization validation"]
fn target_retirement_waits_for_actual_gpu_completion() {
    use super::{
        context::{reset_validation_errors, validation_errors},
        queue::QueueSync,
    };
    use deadlib_render_core::render_target_texture_handle;
    use deadlib_window::{dpi::PhysicalSize, event_loop::EventLoop, window::Window};
    reset_validation_errors();
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(96, 96)),
            )
            .unwrap(),
    );
    let ctx = Context::new(window, false, true).unwrap();
    assert!(
        ctx.completion.has_timeline(),
        "gate test requires timeline semaphores"
    );
    assert!(ctx.validation_enabled);
    let mut queue = QueueSync::new(Arc::clone(&ctx)).unwrap();
    let mut targets = Offscreen::new(Arc::clone(&ctx)).unwrap();
    let layout = targets.passes[0].pipelines[0]
        .as_ref()
        .unwrap()
        .texture_layout;
    let mut textures = Textures::new(Arc::clone(&ctx), layout, &mut queue, &[]).unwrap();
    let mut frame = RenderTargetFrame {
        texture_handle: render_target_texture_handle(1),
        width: 64,
        height: 64,
        viewport: [64, 64],
        float_color: false,
        alpha: true,
        depth: false,
        preserve: false,
        cameras: Vec::new(),
        sprite_instances: Vec::new(),
        mesh_vertices: Vec::new(),
        tmesh_instances: Vec::new(),
        tmesh_geometries: Vec::new(),
        ops: Vec::new(),
    };
    targets
        .ensure(
            &mut textures,
            layout,
            std::slice::from_ref(&frame),
            queue.last(),
            queue.completed(),
        )
        .unwrap();
    // A separate, host-signaled timeline wait creates a genuine in-flight
    // submission without sleeping or depending on workload/driver timing.
    // Use an independent test-only timeline for the wait and completion.
    // RAII releases the gate before waiting for destruction.
    struct Gate {
        ctx: Arc<Context>,
        timeline: vk::Semaphore,
        pool: vk::CommandPool,
        released: bool,
    }
    impl Gate {
        fn release(&mut self) {
            if self.released {
                return;
            }
            let info = vk::SemaphoreSignalInfo::default()
                .semaphore(self.timeline)
                .value(1);
            unsafe {
                match &self.ctx.completion {
                    super::context::CompletionApi::Timeline(api) => api.signal_semaphore(&info),
                    super::context::CompletionApi::Fences => unreachable!(),
                }
                .unwrap();
            }
            self.released = true;
        }
    }
    impl Drop for Gate {
        fn drop(&mut self) {
            self.release();
            unsafe {
                let _ = self.ctx.wait_idle();
                self.ctx.device().destroy_command_pool(self.pool);
                self.ctx.device().destroy_semaphore(self.timeline);
            }
        }
    }
    let device = ctx.device();
    let mut kind =
        vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
    let timeline = unsafe {
        device
            .create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut kind))
            .unwrap()
    };
    let pool = unsafe {
        device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(ctx.family),
            )
            .unwrap()
    };
    let mut gate = Gate {
        ctx: Arc::clone(&ctx),
        timeline,
        pool,
        released: false,
    };
    let cmd = unsafe {
        device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .unwrap()
    }[0];
    unsafe {
        device
            .begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .unwrap();
    }
    targets.initialize(cmd, std::slice::from_ref(&frame));
    targets.begin(cmd, 0, &frame);
    targets.end(cmd, 0);
    unsafe {
        device.end_command_buffer(cmd).unwrap();
    }
    let mut values = vk::TimelineSemaphoreSubmitInfo::default()
        .wait_semaphore_values(&[1])
        .signal_semaphore_values(&[2]);
    let semaphores = [timeline];
    let commands = [cmd];
    let submit = vk::SubmitInfo::default()
        .wait_semaphores(&semaphores)
        .wait_dst_stage_mask(&[vk::PipelineStageFlags::TOP_OF_PIPE])
        .command_buffers(&commands)
        .signal_semaphores(&semaphores)
        .push_next(&mut values);
    unsafe {
        device
            .queue_submit(ctx.queue, &[submit], vk::Fence::null())
            .unwrap();
    }
    let completed = || unsafe {
        match &ctx.completion {
            super::context::CompletionApi::Timeline(api) => {
                api.get_semaphore_counter_value(timeline)
            }
            super::context::CompletionApi::Fences => unreachable!(),
        }
        .unwrap()
    };
    let pending = 2;
    assert!(completed() < pending, "GPU gate must prevent completion");
    frame.width += 2;
    targets
        .ensure(
            &mut textures,
            layout,
            std::slice::from_ref(&frame),
            pending,
            completed(),
        )
        .unwrap();
    assert_eq!(targets.retired_count(), 1);
    gate.release();
    let completion_value = [pending];
    let info = vk::SemaphoreWaitInfo::default()
        .semaphores(&semaphores)
        .values(&completion_value);
    unsafe {
        match &ctx.completion {
            super::context::CompletionApi::Timeline(api) => api.wait_semaphores(&info, u64::MAX),
            super::context::CompletionApi::Fences => unreachable!(),
        }
        .unwrap();
    }
    targets.collect(completed());
    assert_eq!(targets.retired_count(), 0);
    drop(gate);
    drop(targets);
    drop(textures);
    drop(queue);
    drop(ctx);
    assert_eq!(validation_errors(), 0);
}
