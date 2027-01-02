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
use deadlib_render_core::{
    DrawOp, RenderTargetFrame, TextureHandle, is_render_target_texture, render_target_base_handle,
};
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
    fn push_pre_barriers(
        &self,
        frame: &RenderTargetFrame,
        barriers: &mut Vec<vk::ImageMemoryBarrier<'static>>,
        src_stage: &mut vk::PipelineStageFlags,
        dst_stage: &mut vk::PipelineStageFlags,
    ) {
        // When clearing, discard prior color/depth contents with old_layout =
        // UNDEFINED. For WAR from SHADER_READ_ONLY_OPTIMAL, an execution
        // dependency on FRAGMENT_SHADER (src_access = empty) suffices since
        // prior reads do not dirty caches and prior writes were already
        // flushed by the preceding COLOR_ATTACHMENT -> SHADER_READ barrier.
        let preserve_existing = frame.preserve && self.initialized;
        let (old, stage) = if self.sampled {
            (
                if preserve_existing {
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
                } else {
                    vk::ImageLayout::UNDEFINED
                },
                vk::PipelineStageFlags::FRAGMENT_SHADER,
            )
        } else {
            (
                vk::ImageLayout::UNDEFINED,
                vk::PipelineStageFlags::TOP_OF_PIPE,
            )
        };
        barriers.push(
            vk::ImageMemoryBarrier::default()
                .image(self.color.raw)
                .old_layout(old)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .subresource_range(self.color.range)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(COLOR_ACCESS)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
        );
        *src_stage |= stage;
        *dst_stage |= vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
        if let Some(depth) = &self.depth {
            let (d_old, d_stage, d_access) = if self.initialized {
                (
                    if preserve_existing {
                        vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL
                    } else {
                        vk::ImageLayout::UNDEFINED
                    },
                    DEPTH_STAGES,
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                )
            } else {
                (
                    vk::ImageLayout::UNDEFINED,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::AccessFlags::empty(),
                )
            };
            barriers.push(
                vk::ImageMemoryBarrier::default()
                    .image(depth.raw)
                    .old_layout(d_old)
                    .new_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                    .subresource_range(depth.range)
                    .src_access_mask(d_access)
                    .dst_access_mask(DEPTH_ACCESS)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
            );
            *src_stage |= d_stage;
            *dst_stage |= DEPTH_STAGES;
        }
    }
    fn push_post_barrier(&self, barriers: &mut Vec<vk::ImageMemoryBarrier<'static>>) {
        barriers.push(
            vk::ImageMemoryBarrier::default()
                .image(self.color.raw)
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .subresource_range(self.color.range)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
        );
    }
    fn begin_render_pass(&self, cmd: vk::CommandBuffer, pass: &PassFamily, frame: &RenderTargetFrame) {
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
    fn end_render_pass(&mut self, cmd: vk::CommandBuffer) {
        unsafe {
            self.ctx.device().cmd_end_render_pass(cmd);
        }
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

fn plan_dependencies(
    handles: &[TextureHandle],
    frames: &[RenderTargetFrame],
    read_before: &mut Vec<bool>,
    first_later_reader: &mut Vec<u32>,
) {
    let count = frames.len();
    read_before.clear();
    read_before.resize(count, false);
    first_later_reader.clear();
    first_later_reader.resize(count, u32::MAX);
    if count <= 1 {
        return;
    }
    let active_handles = &handles[..count];
    for (pass_idx, frame) in frames.iter().enumerate() {
        let mut observe = |handle: TextureHandle| {
            if !is_render_target_texture(handle) {
                return;
            }
            let base = render_target_base_handle(handle);
            let Some(target_idx) = active_handles.iter().position(|&h| h == base) else {
                return;
            };
            if target_idx > pass_idx {
                read_before[target_idx] = true;
            } else if target_idx < pass_idx {
                let slot = &mut first_later_reader[target_idx];
                *slot = (*slot).min(pass_idx as u32);
            }
        };
        for op in &frame.ops {
            match op {
                DrawOp::Sprite(run) => observe(run.texture_handle),
                DrawOp::TexturedMesh(run) => {
                    observe(run.texture_handle);
                    observe(run.additive_texture);
                }
                DrawOp::Mesh(_) => {}
            }
        }
    }
}

pub(super) struct Offscreen {
    ctx: Arc<Context>,
    handles: Vec<TextureHandle>,
    targets: Vec<Target>,
    retired: Retirement<Target>,
    passes: Vec<PassFamily>,
    // Reusable per-frame barrier planning scratch (zero warmed allocations).
    read_before: Vec<bool>,
    first_later_reader: Vec<u32>,
    init_indices: Vec<usize>,
    barriers: Vec<vk::ImageMemoryBarrier<'static>>,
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
            read_before: Vec::with_capacity(16),
            first_later_reader: Vec::with_capacity(16),
            init_indices: Vec::with_capacity(16),
            barriers: Vec::with_capacity(32),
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
    pub(super) fn begin_frame(&mut self, cmd: vk::CommandBuffer, frames: &[RenderTargetFrame]) {
        plan_dependencies(
            &self.handles,
            frames,
            &mut self.read_before,
            &mut self.first_later_reader,
        );
        // Newly allocated targets sampled by an earlier pass must first be
        // zero-initialized (matching WGPU's transparent-zero behavior).
        self.init_indices.clear();
        for (index, target) in self.targets[..frames.len()].iter().enumerate() {
            if !target.sampled && self.read_before[index] {
                self.init_indices.push(index);
            }
        }
        if !self.init_indices.is_empty() {
            self.barriers.clear();
            for &index in &self.init_indices {
                let color = &self.targets[index].color;
                self.barriers.push(
                    vk::ImageMemoryBarrier::default()
                        .image(color.raw)
                        .old_layout(vk::ImageLayout::UNDEFINED)
                        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .subresource_range(color.range)
                        .src_access_mask(vk::AccessFlags::empty())
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
                );
            }
            let device = self.ctx.device();
            unsafe {
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &self.barriers,
                );
                for &index in &self.init_indices {
                    let color = &self.targets[index].color;
                    device.cmd_clear_color_image(
                        cmd,
                        color.raw,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        &vk::ClearColorValue { float32: [0.0; 4] },
                        &[color.range],
                    );
                }
            }
            self.barriers.clear();
            for &index in &self.init_indices {
                let target = &mut self.targets[index];
                self.barriers.push(
                    vk::ImageMemoryBarrier::default()
                        .image(target.color.raw)
                        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .subresource_range(target.color.range)
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::SHADER_READ)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
                );
                target.sampled = true;
            }
            unsafe {
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &self.barriers,
                );
            }
        }
        // Batch pre-pass attachment transitions for every target not read by
        // an earlier offscreen pass into a single pipeline barrier before
        // Pass 0 so independent AFT passes run without inter-pass bubbles.
        self.barriers.clear();
        let mut src_stage = vk::PipelineStageFlags::empty();
        let mut dst_stage = vk::PipelineStageFlags::empty();
        for (index, frame) in frames.iter().enumerate() {
            if !self.read_before[index] {
                self.targets[index].push_pre_barriers(
                    frame,
                    &mut self.barriers,
                    &mut src_stage,
                    &mut dst_stage,
                );
            }
        }
        if !self.barriers.is_empty() {
            unsafe {
                self.ctx.device().cmd_pipeline_barrier(
                    cmd,
                    src_stage,
                    dst_stage,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &self.barriers,
                );
            }
        }
    }
    pub(super) fn prepare_pass(
        &mut self,
        cmd: vk::CommandBuffer,
        index: usize,
        frame: &RenderTargetFrame,
    ) {
        // Emit a mid-loop barrier only when an earlier target is first read by
        // this pass (RAW) or this target was deferred because an earlier pass
        // sampled its previous frame (WAR), combining both into one barrier.
        self.barriers.clear();
        let mut src_stage = vk::PipelineStageFlags::empty();
        let mut dst_stage = vk::PipelineStageFlags::empty();
        for prev in 0..index {
            if self.first_later_reader[prev] == index as u32 {
                self.targets[prev].push_post_barrier(&mut self.barriers);
                src_stage |= vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
                dst_stage |= vk::PipelineStageFlags::FRAGMENT_SHADER;
            }
        }
        if self.read_before[index] {
            self.targets[index].push_pre_barriers(
                frame,
                &mut self.barriers,
                &mut src_stage,
                &mut dst_stage,
            );
        }
        if !self.barriers.is_empty() {
            unsafe {
                self.ctx.device().cmd_pipeline_barrier(
                    cmd,
                    src_stage,
                    dst_stage,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &self.barriers,
                );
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
        self.targets[index].begin_render_pass(cmd, pass, frame);
        pass.pipelines[frame.alpha as usize].as_ref().unwrap()
    }
    pub(super) fn end(&mut self, cmd: vk::CommandBuffer, index: usize) {
        self.targets[index].end_render_pass(cmd);
    }
    pub(super) fn finish_frame(&mut self, cmd: vk::CommandBuffer, count: usize) {
        // Transition every target not already transitioned for an intra-frame
        // offscreen reader to SHADER_READ_ONLY_OPTIMAL in one batched barrier.
        self.barriers.clear();
        for index in 0..count {
            if self.first_later_reader[index] == u32::MAX {
                self.targets[index].push_post_barrier(&mut self.barriers);
            }
        }
        if !self.barriers.is_empty() {
            unsafe {
                self.ctx.device().cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &self.barriers,
                );
            }
        }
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
    targets.begin_frame(cmd, std::slice::from_ref(&frame));
    targets.prepare_pass(cmd, 0, &frame);
    targets.begin(cmd, 0, &frame);
    targets.end(cmd, 0);
    targets.finish_frame(cmd, 1);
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

#[test]
fn offscreen_dependency_plan_batches_independent_and_tracks_raw_war() {
    use deadlib_render_core::{BlendMode, SpriteRun, render_target_texture_handle};
    let make_frame = |id: u64, reads: &[u64]| RenderTargetFrame {
        texture_handle: render_target_texture_handle(id),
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
        ops: reads
            .iter()
            .map(|&target| {
                DrawOp::Sprite(SpriteRun {
                    texture_handle: render_target_texture_handle(target),
                    blend: BlendMode::Alpha,
                    camera: 0,
                    instance_start: 0,
                    instance_count: 1,
                })
            })
            .collect(),
    };
    let handles = [
        render_target_texture_handle(1),
        render_target_texture_handle(2),
        render_target_texture_handle(3),
    ];
    let mut read_before = Vec::new();
    let mut first_later = Vec::new();

    // 3 independent passes: all batched pre-Pass-0 and post-Pass-2.
    let independent = [make_frame(1, &[]), make_frame(2, &[]), make_frame(3, &[])];
    plan_dependencies(&handles, &independent, &mut read_before, &mut first_later);
    assert_eq!(read_before, [false, false, false]);
    assert_eq!(first_later, [u32::MAX, u32::MAX, u32::MAX]);

    // Chained + feedback: Pass 0 reads T2's previous frame; Pass 1 reads T0;
    // Pass 2 reads T0 and T1.
    let mixed = [make_frame(1, &[3]), make_frame(2, &[1]), make_frame(3, &[1, 2])];
    plan_dependencies(&handles, &mixed, &mut read_before, &mut first_later);
    assert_eq!(read_before, [false, false, true]);
    assert_eq!(first_later, [1, 2, u32::MAX]);
}
