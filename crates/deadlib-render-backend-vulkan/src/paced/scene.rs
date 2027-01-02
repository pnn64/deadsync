//! Native main and offscreen command recorder for the engine's RenderFrame.
//! Both passes use the same shader/vertex contracts and ordered queue.
use super::{
    assets::{Assets, Lookup, Texture},
    context::{Context, Result},
    offscreen::Offscreen,
    pipelines::{Kind, Pipelines},
    queue::QueueSync,
    resources::Buffer,
    textures::{PixelData, TextureBinding, TextureUpdate, TextureUpload, Textures, UpdateStaging},
};
use crate::vk;
use deadlib_math::Mat4;
use deadlib_render_core::{
    DenseSlotMap, DepthMode, DrawOp, DrawStorageStats, RenderFrame, RenderTargetFrame, SamplerDesc,
    TMeshCacheKey, TextureHandle, TexturedMeshSource, TexturedMeshUploads, TexturedMeshVertex,
    draw_storage_stats, is_render_target_texture, render_target_viewport,
    resolve_render_target_textured_mesh_geometries, resolve_textured_meshes, texture_sampler_desc,
    upload::{as_bytes, bytes_of},
};
use std::{sync::Arc, time::Instant};

const CACHE_LIMIT: usize = 16 * 1024 * 1024;
const QUAD: [[f32; 4]; 4] = [
    [-0.5, -0.5, 0.0, 1.0],
    [0.5, -0.5, 1.0, 1.0],
    [0.5, 0.5, 1.0, 0.0],
    [-0.5, 0.5, 0.0, 0.0],
];
const INDICES: [u16; 6] = [0, 1, 2, 2, 3, 0];

const INITIAL_SLOT_BUFFER_BYTES: usize = 64 * 1024;

struct CachedGeometry {
    buffer: Buffer,
    count: u32,
}
struct Slot {
    buffer: Buffer,
    offsets: [u64; 4],
    offscreen_offsets: [u64; 4],
    staging: UpdateStaging,
}
impl Slot {
    fn new(ctx: Arc<Context>, initial_capacity: usize) -> Result<Self> {
        Ok(Self {
            buffer: Buffer::new(
                ctx,
                initial_capacity.max(INITIAL_SLOT_BUFFER_BYTES),
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?,
            offsets: [0; 4],
            offscreen_offsets: [0; 4],
            staging: UpdateStaging::default(),
        })
    }
    fn upload_all(
        &mut self,
        ctx: &Arc<Context>,
        main_sections: [&[u8]; 4],
        targets: &[RenderTargetFrame],
        offscreen_geometry: &[TexturedMeshVertex],
    ) -> Result<()> {
        let main_total = main_sections
            .iter()
            .try_fold(0usize, |sum, bytes| sum.checked_add(bytes.len()))
            .ok_or("native vertex upload overflow")?;
        if targets.is_empty() {
            self.ensure_capacity(ctx, main_total)?;
            let mut offset = 0usize;
            for (i, bytes) in main_sections.into_iter().enumerate() {
                self.offsets[i] = offset as u64;
                if !bytes.is_empty() {
                    self.buffer.write(offset, bytes);
                    offset += bytes.len();
                }
            }
            return self.buffer.flush_range(offset);
        }
        let mut sizes = [0usize; 4];
        for pass in targets {
            for (size, n) in sizes.iter_mut().zip([
                std::mem::size_of_val(pass.sprite_instances.as_slice()),
                std::mem::size_of_val(pass.mesh_vertices.as_slice()),
                std::mem::size_of_val(pass.tmesh_instances.as_slice()),
            ]) {
                *size = size
                    .checked_add(n)
                    .ok_or("native offscreen upload overflow")?;
            }
        }
        sizes[3] = std::mem::size_of_val(offscreen_geometry);
        let offscreen_total = sizes
            .iter()
            .try_fold(0usize, |sum, &n| sum.checked_add(n))
            .ok_or("native offscreen upload overflow")?;
        let total = main_total
            .checked_add(offscreen_total)
            .ok_or("native vertex upload overflow")?;
        self.ensure_capacity(ctx, total)?;
        let mut offset = 0usize;
        for (i, bytes) in main_sections.into_iter().enumerate() {
            self.offsets[i] = offset as u64;
            if !bytes.is_empty() {
                self.buffer.write(offset, bytes);
                offset += bytes.len();
            }
        }
        for (i, size) in sizes.into_iter().enumerate() {
            self.offscreen_offsets[i] = offset as u64;
            offset += size;
        }
        let mut dst = self.offscreen_offsets;
        for pass in targets {
            for (pos, data) in dst.iter_mut().zip([
                as_bytes(&pass.sprite_instances),
                as_bytes(&pass.mesh_vertices),
                as_bytes(&pass.tmesh_instances),
            ]) {
                if !data.is_empty() {
                    self.buffer.write(*pos as usize, data);
                    *pos += data.len() as u64;
                }
            }
        }
        let off_geom_bytes = as_bytes(offscreen_geometry);
        if !off_geom_bytes.is_empty() {
            self.buffer
                .write(self.offscreen_offsets[3] as usize, off_geom_bytes);
        }
        self.buffer.flush_range(total)
    }
    fn ensure_capacity(&mut self, ctx: &Arc<Context>, total: usize) -> Result<()> {
        if total > self.buffer.capacity {
            let capacity = total
                .checked_next_power_of_two()
                .ok_or("native vertex capacity overflow")?;
            self.buffer = Buffer::new(
                Arc::clone(ctx),
                capacity,
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?;
        }
        Ok(())
    }
}

fn ensure_cached(
    ctx: &Arc<Context>,
    cached: &mut DenseSlotMap<CachedGeometry>,
    cached_bytes: &mut usize,
    key: TMeshCacheKey,
    vertices: &[TexturedMeshVertex],
) -> Option<u64> {
    if let Some((slot, entry)) = cached.get(key) {
        return (entry.count == vertices.len() as u32).then_some(slot);
    }
    let bytes = as_bytes(vertices);
    if cached_bytes.saturating_add(bytes.len()) > CACHE_LIMIT {
        return None;
    }
    let buffer =
        Buffer::initialized(Arc::clone(ctx), bytes, vk::BufferUsageFlags::VERTEX_BUFFER).ok()?;
    *cached_bytes += bytes.len();
    Some(cached.insert(
        key,
        CachedGeometry {
            buffer,
            count: vertices.len() as u32,
        },
    ))
}

struct DrawData<'a> {
    cameras: &'a [Mat4],
    ops: &'a [DrawOp],
    sources: &'a [TexturedMeshSource],
    offsets: [u64; 4],
    has_depth: bool,
    pipelines: &'a Pipelines,
}
pub(super) struct Scene {
    ctx: Arc<Context>,
    assets: Assets,
    projection: Mat4,
    offscreen: Offscreen,
    offscreen_uploads: TexturedMeshUploads,
    // Destroy descriptor sets before pipeline layouts.
    textures: Textures,
    pipelines: Pipelines,
    quad: Buffer,
    indices: Buffer,
    slots: Vec<Slot>,
    uploads: TexturedMeshUploads,
    cached: DenseSlotMap<CachedGeometry>,
    cached_bytes: usize,
}
impl Scene {
    pub(super) fn new(
        ctx: Arc<Context>,
        pass: vk::RenderPass,
        queue: &mut QueueSync,
        slot_count: usize,
        textures: &[TextureUpload<'_>],
    ) -> Result<Self> {
        let pipelines = Pipelines::new(Arc::clone(&ctx), pass)?;
        let textures = Textures::new(Arc::clone(&ctx), pipelines.texture_layout, queue, textures)?;
        let quad = Buffer::initialized(
            Arc::clone(&ctx),
            as_bytes(&QUAD),
            vk::BufferUsageFlags::VERTEX_BUFFER,
        )?;
        let indices = Buffer::initialized(
            Arc::clone(&ctx),
            as_bytes(&INDICES),
            vk::BufferUsageFlags::INDEX_BUFFER,
        )?;
        let slots = (0..slot_count)
            .map(|_| Slot::new(Arc::clone(&ctx), INITIAL_SLOT_BUFFER_BYTES))
            .collect::<Result<Vec<_>>>()?;
        let offscreen = Offscreen::new(Arc::clone(&ctx))?;
        Ok(Self {
            assets: Assets::new(Arc::clone(&ctx)),
            projection: Mat4::IDENTITY,
            ctx,
            offscreen,
            offscreen_uploads: TexturedMeshUploads::with_capacity(256, 32),
            textures,
            pipelines,
            quad,
            indices,
            slots,
            // Match the WGPU renderer's initial CPU-side mesh stores. Starting
            // empty forced additional Vec growth during the live Lua chart,
            // even after ordinary noteskin and gameplay prewarming.
            uploads: TexturedMeshUploads::with_capacity(1024, 64),
            cached: DenseSlotMap::with_capacity(256),
            cached_bytes: 0,
        })
    }
    pub(super) fn ensure_slots(&mut self, count: usize) -> Result<()> {
        // Reconfiguration has waited for device idle. Preserve all warmed
        // upload capacity and inherit it into newly added slots (e.g. when
        // expanding 2 -> 4 slots on Wayland fullscreen toggle).
        let capacity = self
            .slots
            .iter()
            .map(|slot| slot.buffer.capacity)
            .max()
            .unwrap_or(INITIAL_SLOT_BUFFER_BYTES);
        while self.slots.len() < count {
            self.slots.push(Slot::new(Arc::clone(&self.ctx), capacity)?);
        }
        Ok(())
    }
    pub(super) fn set_projection(&mut self, projection: Mat4) {
        self.projection = projection;
    }
    pub(super) fn rebuild_main(&mut self, pass: vk::RenderPass) -> Result<()> {
        self.pipelines = Pipelines::new(Arc::clone(&self.ctx), pass)?;
        Ok(())
    }
    pub(super) fn create_asset(
        &mut self,
        sampler: SamplerDesc,
        data: PixelData<'_>,
        completed: u64,
    ) -> Result<Texture> {
        self.assets.create(
            &mut self.textures,
            self.pipelines.texture_layout,
            sampler,
            data,
            completed,
        )
    }
    pub(super) fn update_asset(
        &mut self,
        texture: &Texture,
        data: PixelData<'_>,
        completed: u64,
    ) -> Result<()> {
        self.assets.update(texture, data, completed)
    }
    pub(super) fn has_reusable_asset_batch(&self, completed: u64) -> bool {
        self.assets.has_reusable_batch(completed)
    }
    pub(super) fn collect_assets(&mut self, last: u64, completed: u64) {
        self.assets.collect(last, completed);
    }
    pub(super) fn record_pending_assets(&mut self, cmd: vk::CommandBuffer) -> Result<()> {
        self.assets.record_pending(cmd)
    }
    pub(super) fn finish_pending(&mut self) -> Result<Option<vk::CommandBuffer>> {
        self.assets.finish_pending()
    }
    pub(super) fn submitted_assets(&mut self, value: u64) {
        self.assets.submitted(value);
    }
    #[cfg(test)]
    pub(super) fn asset_counts(&self) -> (usize, usize, usize) {
        self.assets.counts()
    }
    #[cfg(test)]
    pub(super) fn max_staging_bytes(&self) -> usize {
        self.assets.max_staging_bytes()
    }
    #[cfg(test)]
    pub(super) fn descriptor_slabs(&self) -> usize {
        self.textures.live_slabs()
    }
    // The acquire-slot wait is the lifetime boundary for command buffers
    // AND their mutable mapped vertex data. Retained meshes never change.
    pub(super) fn prepare(
        &mut self,
        slot: usize,
        frame: &RenderFrame,
        last: u64,
        completed: u64,
    ) -> Result<(u64, u64, DrawStorageStats)> {
        let started = Instant::now();
        self.offscreen.ensure(
            &mut self.textures,
            self.pipelines.texture_layout,
            &frame.render_targets,
            last,
            completed,
        )?;
        let cached = &mut self.cached;
        let cached_bytes = &mut self.cached_bytes;
        let ctx = &self.ctx;
        if !frame.render_targets.is_empty() {
            resolve_render_target_textured_mesh_geometries(
                &frame.render_targets,
                &mut self.offscreen_uploads,
                |key, vertices| ensure_cached(ctx, cached, cached_bytes, key, vertices),
            );
        }
        resolve_textured_meshes(frame, &mut self.uploads, |key, vertices| {
            ensure_cached(ctx, cached, cached_bytes, key, vertices)
        });
        let mut storage = draw_storage_stats(frame, Some(&self.uploads));
        storage.capacities[1] = storage.capacities[1].saturating_add(
            self.offscreen_uploads
                .vertices
                .capacity()
                .min(u32::MAX as usize) as u32,
        );
        storage.capacities[4] = storage.capacities[4].saturating_add(
            self.offscreen_uploads
                .sources
                .capacity()
                .min(u32::MAX as usize) as u32,
        );
        let upload_started = Instant::now();
        let prepare_ns = upload_started.duration_since(started).as_nanos() as u64;
        self.slots[slot].upload_all(
            ctx,
            [
                as_bytes(&frame.sprite_instances),
                as_bytes(&frame.mesh_vertices),
                as_bytes(&frame.tmesh_instances),
                as_bytes(&self.uploads.vertices),
            ],
            &frame.render_targets,
            &self.offscreen_uploads.vertices,
        )?;
        Ok((prepare_ns, upload_started.elapsed().as_nanos() as u64, storage))
    }

    /// Record all offscreen AFT passes directly into the main command buffer
    /// before the main render pass. Eliminates a second vkQueueSubmit, a
    /// separate command pool reset, and an inter-submit TOP_OF_PIPE relay.
    pub(super) fn record_offscreen(
        &mut self,
        cmd: vk::CommandBuffer,
        slot_index: usize,
        frame: &RenderFrame,
        lookup: &impl Lookup,
    ) -> u32 {
        if frame.render_targets.is_empty() {
            return 0;
        }
        self.offscreen.begin_frame(cmd, &frame.render_targets);
        let mut vertices = 0u32;
        let mut offsets = self.slots[slot_index].offscreen_offsets;
        let mut geometry = 0usize;
        for (index, target) in frame.render_targets.iter().enumerate() {
            let [width, height] = render_target_viewport(target);
            self.offscreen.prepare_pass(cmd, index, target);
            let pipelines = self.offscreen.begin(cmd, index, target);
            let sources =
                &self.offscreen_uploads.sources[geometry..geometry + target.tmesh_geometries.len()];
            vertices = vertices.saturating_add(self.record_pass(
                cmd,
                vk::Extent2D { width, height },
                &self.slots[slot_index],
                DrawData {
                    cameras: &target.cameras,
                    ops: &target.ops,
                    sources,
                    offsets,
                    has_depth: target.depth,
                    pipelines,
                },
                lookup,
            ));
            self.offscreen.end(cmd, index);
            geometry += target.tmesh_geometries.len();
            offsets[0] += std::mem::size_of_val(target.sprite_instances.as_slice()) as u64;
            offsets[1] += std::mem::size_of_val(target.mesh_vertices.as_slice()) as u64;
            offsets[2] += std::mem::size_of_val(target.tmesh_instances.as_slice()) as u64;
        }
        self.offscreen.finish_frame(cmd, frame.render_targets.len());
        vertices
    }

    fn texture<'a>(
        &'a self,
        handle: TextureHandle,
        lookup: &'a impl Lookup,
    ) -> Option<&'a TextureBinding> {
        if is_render_target_texture(handle) {
            self.offscreen.get(handle)
        } else {
            lookup.binding(&self.assets, &self.textures, handle)
        }
    }
    pub(super) fn validate_updates(&self, updates: &[TextureUpdate<'_>]) -> Result<usize> {
        self.textures.validate_updates(updates)
    }
    pub(super) fn record_main_updates(
        &mut self,
        cmd: vk::CommandBuffer,
        slot: usize,
        updates: &[TextureUpdate<'_>],
        bytes: usize,
    ) -> Result<()> {
        self.textures
            .record_updates(cmd, &mut self.slots[slot].staging, updates, bytes)
    }
    pub(super) fn collect_retired(&mut self, completed: u64) {
        self.offscreen.collect(completed);
    }
    #[cfg(test)]
    pub(super) fn retired_count(&self) -> usize {
        self.offscreen.retired_count()
    }

    pub(super) fn record(
        &self,
        cmd: vk::CommandBuffer,
        extent: vk::Extent2D,
        slot: usize,
        frame: &RenderFrame,
        lookup: &impl Lookup,
    ) -> u32 {
        let slot = &self.slots[slot];
        self.record_pass(
            cmd,
            extent,
            slot,
            DrawData {
                cameras: &frame.cameras,
                ops: &frame.ops,
                sources: &self.uploads.sources,
                offsets: slot.offsets,
                has_depth: true,
                pipelines: &self.pipelines,
            },
            lookup,
        )
    }

    fn record_pass(
        &self,
        cmd: vk::CommandBuffer,
        extent: vk::Extent2D,
        slot: &Slot,
        data: DrawData<'_>,
        lookup: &impl Lookup,
    ) -> u32 {
        let device = self.ctx.device();
        let pipelines = data.pipelines;
        let viewport = vk::Viewport {
            x: 0.0,
            y: extent.height as f32,
            width: extent.width as f32,
            height: -(extent.height as f32),
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let rect = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        let mut bound = Bindings::default();
        let mut vertices = 0u64;
        unsafe {
            device.cmd_set_viewport(cmd, 0, &[viewport]);
            device.cmd_set_scissor(cmd, 0, &[rect]);
            for op in data.ops {
                if data.has_depth && matches!(op, DrawOp::TexturedMesh(run) if run.clear_depth) {
                    device.cmd_clear_attachments(
                        cmd,
                        &[vk::ClearAttachment::default()
                            .aspect_mask(vk::ImageAspectFlags::DEPTH)
                            .clear_value(vk::ClearValue {
                                depth_stencil: vk::ClearDepthStencilValue {
                                    depth: 1.0,
                                    stencil: 0,
                                },
                            })],
                        &[vk::ClearRect::default().rect(rect).layer_count(1)],
                    );
                }
                match op {
                    DrawOp::Sprite(run) => {
                        let Some(texture) = self.texture(run.texture_handle, lookup) else {
                            continue;
                        };
                        let kind = if texture.yuv { Kind::Yuv } else { Kind::Sprite };
                        bound.pipeline(device, cmd, pipelines.get(kind, DepthMode::Off, run.blend));
                        bound.camera(
                            device,
                            cmd,
                            pipelines.layout,
                            data.cameras,
                            run.camera,
                            &self.projection,
                        );
                        let group = texture.group(texture_sampler_desc(
                            texture.sampler,
                            run.texture_handle,
                            false,
                            None,
                        ));
                        // sprite.wgsl and yuv.wgsl only sample @group(0).
                        bound.texture(device, cmd, pipelines.layout, 0, group);
                        bound.vertex_pair(
                            device,
                            cmd,
                            (self.quad.raw, 0),
                            (slot.buffer.raw, data.offsets[0]),
                        );
                        if !bound.index {
                            device.cmd_bind_index_buffer(
                                cmd,
                                self.indices.raw,
                                0,
                                vk::IndexType::UINT16,
                            );
                            bound.index = true;
                        }
                        device.cmd_draw_indexed(
                            cmd,
                            6,
                            run.instance_count,
                            0,
                            0,
                            run.instance_start,
                        );
                        vertices += u64::from(run.instance_count) * 4;
                    }
                    DrawOp::Mesh(run) => {
                        if run.vertex_count == 0 {
                            continue;
                        }
                        bound.pipeline(
                            device,
                            cmd,
                            pipelines.get(Kind::Mesh, DepthMode::Off, run.blend),
                        );
                        bound.camera(
                            device,
                            cmd,
                            pipelines.layout,
                            data.cameras,
                            run.camera,
                            &self.projection,
                        );
                        bound.vertex(device, cmd, 0, slot.buffer.raw, data.offsets[1]);
                        device.cmd_draw(cmd, run.vertex_count, 1, run.vertex_start, 0);
                        vertices += u64::from(run.vertex_count);
                    }
                    DrawOp::TexturedMesh(run) => {
                        let Some(source) = data.sources.get(run.geometry as usize).copied() else {
                            continue;
                        };
                        if source.vertex_count() == 0 || run.instance_count == 0 {
                            continue;
                        }
                        let Some(texture) = self.texture(run.texture_handle, lookup) else {
                            continue;
                        };
                        bound.pipeline(
                            device,
                            cmd,
                            pipelines.get(
                                Kind::Textured,
                                if data.has_depth {
                                    run.depth_mode()
                                } else {
                                    DepthMode::Off
                                },
                                run.blend,
                            ),
                        );
                        bound.camera(
                            device,
                            cmd,
                            pipelines.layout,
                            data.cameras,
                            run.camera,
                            &self.projection,
                        );
                        let set0 = texture.group(texture_sampler_desc(
                            texture.sampler,
                            run.texture_handle,
                            true,
                            run.sampler,
                        ));
                        let additive = self
                            .texture(run.additive_texture, lookup)
                            .unwrap_or(texture);
                        let set1 = additive.group(texture_sampler_desc(
                            additive.sampler,
                            run.additive_texture,
                            true,
                            None,
                        ));
                        bound.texture_pair(device, cmd, pipelines.layout, set0, set1);
                        let (buffer, offset) = if let Some(key) = source.buffer_key() {
                            (
                                self.cached
                                    .get_slot(key)
                                    .expect("retained geometry")
                                    .buffer
                                    .raw,
                                0,
                            )
                        } else {
                            (slot.buffer.raw, data.offsets[3])
                        };
                        bound.vertex_pair(
                            device,
                            cmd,
                            (buffer, offset),
                            (slot.buffer.raw, data.offsets[2]),
                        );
                        device.cmd_draw(
                            cmd,
                            source.vertex_count(),
                            run.instance_count,
                            source.vertex_start(),
                            run.instance_start,
                        );
                        vertices +=
                            u64::from(source.vertex_count() / 3) * u64::from(run.instance_count);
                    }
                }
            }
        }
        vertices.min(u64::from(u32::MAX)) as u32
    }
}

// All native pipelines share a compatible layout, so push constants and
// descriptor sets can be retained even across the untextured mesh pipeline.
#[derive(Default)]
struct Bindings {
    pipeline: vk::Pipeline,
    camera: Option<u8>,
    textures: [vk::DescriptorSet; 2],
    vertices: [(vk::Buffer, u64); 2],
    index: bool,
}
impl Bindings {
    fn pipeline(&mut self, d: &crate::api::Device, cmd: vk::CommandBuffer, pipeline: vk::Pipeline) {
        if self.pipeline != pipeline {
            unsafe {
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            }
            self.pipeline = pipeline;
        }
    }
    fn camera(
        &mut self,
        d: &crate::api::Device,
        cmd: vk::CommandBuffer,
        layout: vk::PipelineLayout,
        cameras: &[Mat4],
        camera: u8,
        fallback: &Mat4,
    ) {
        if self.camera != Some(camera) {
            let matrix = cameras.get(camera as usize).unwrap_or(fallback);
            unsafe {
                d.cmd_push_constants(
                    cmd,
                    layout,
                    vk::ShaderStageFlags::VERTEX,
                    0,
                    bytes_of::<[f32; 16]>(matrix.as_ref()),
                );
            }
            self.camera = Some(camera);
        }
    }
    fn texture(
        &mut self,
        d: &crate::api::Device,
        cmd: vk::CommandBuffer,
        layout: vk::PipelineLayout,
        index: usize,
        set: vk::DescriptorSet,
    ) {
        if self.textures[index] != set {
            unsafe {
                d.cmd_bind_descriptor_sets(
                    cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    layout,
                    index as u32,
                    &[set],
                    &[],
                );
            }
            self.textures[index] = set;
        }
    }
    #[inline]
    fn texture_pair(
        &mut self,
        d: &crate::api::Device,
        cmd: vk::CommandBuffer,
        layout: vk::PipelineLayout,
        set0: vk::DescriptorSet,
        set1: vk::DescriptorSet,
    ) {
        match (self.textures[0] != set0, self.textures[1] != set1) {
            (true, true) => {
                unsafe {
                    d.cmd_bind_descriptor_sets(
                        cmd,
                        vk::PipelineBindPoint::GRAPHICS,
                        layout,
                        0,
                        &[set0, set1],
                        &[],
                    );
                }
                self.textures = [set0, set1];
            }
            (true, false) => self.texture(d, cmd, layout, 0, set0),
            (false, true) => self.texture(d, cmd, layout, 1, set1),
            (false, false) => {}
        }
    }
    #[inline]
    fn vertex(
        &mut self,
        d: &crate::api::Device,
        cmd: vk::CommandBuffer,
        binding: usize,
        buffer: vk::Buffer,
        offset: u64,
    ) {
        if self.vertices[binding] != (buffer, offset) {
            unsafe {
                d.cmd_bind_vertex_buffers(cmd, binding as u32, &[buffer], &[offset]);
            }
            self.vertices[binding] = (buffer, offset);
        }
    }
    #[inline]
    fn vertex_pair(
        &mut self,
        d: &crate::api::Device,
        cmd: vk::CommandBuffer,
        b0: (vk::Buffer, u64),
        b1: (vk::Buffer, u64),
    ) {
        match (self.vertices[0] != b0, self.vertices[1] != b1) {
            (true, true) => {
                unsafe {
                    d.cmd_bind_vertex_buffers(cmd, 0, &[b0.0, b1.0], &[b0.1, b1.1]);
                }
                self.vertices = [b0, b1];
            }
            (true, false) => self.vertex(d, cmd, 0, b0.0, b0.1),
            (false, true) => self.vertex(d, cmd, 1, b1.0, b1.1),
            (false, false) => {}
        }
    }
}
