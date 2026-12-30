//! Native sampled-image creation and descriptor ownership. The upload batch
//! retains staging allocations until the queue completion value is reached.
use super::{
    context::{Context, Result},
    descriptors::{Pools, Sets},
    queue::QueueSync,
    resources::{Buffer, Image},
};
use crate::vk;
use deadlib_render_core::{
    DenseSlotMap, SamplerCache, SamplerDesc, SamplerFilter, SamplerWrap, TextureHandle,
    Yuv420Upload, texture_sampler_variants, upload::as_bytes,
};
use std::{cell::Cell, sync::Arc};

pub(super) enum PixelData<'a> {
    Rgba {
        extent: vk::Extent2D,
        pixels: &'a [u8],
    },
    Yuv(Yuv420Upload<'a>),
}
pub(super) struct TextureUpload<'a> {
    pub(super) handle: TextureHandle,
    pub(super) sampler: SamplerDesc,
    pub(super) data: PixelData<'a>,
}
pub(super) struct TextureUpdate<'a> {
    pub(super) handle: TextureHandle,
    pub(super) data: PixelData<'a>,
}

/// Each command slot retains its staging allocation until that slot's
/// completion value is reached. Updates share the first draw submission.
#[derive(Default)]
pub(super) struct UpdateStaging {
    buffer: Option<Buffer>,
    offset: usize,
}
impl UpdateStaging {
    fn prepare(&mut self, ctx: &Arc<Context>, bytes: usize) -> Result<()> {
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| buffer.capacity < bytes)
        {
            let capacity = bytes
                .max(4096)
                .checked_next_power_of_two()
                .ok_or("native texture staging overflow")?;
            self.buffer = Some(Buffer::new(
                Arc::clone(ctx),
                capacity,
                vk::BufferUsageFlags::TRANSFER_SRC,
            )?);
        }
        self.offset = 0;
        Ok(())
    }
    fn write(&mut self, data: &[u8]) -> (vk::Buffer, u64) {
        let buffer = self.buffer.as_mut().unwrap();
        let offset = self.offset;
        buffer.write(offset, data);
        self.offset += data.len().next_multiple_of(4);
        (buffer.raw, offset as u64)
    }
    fn flush(&self) -> Result<()> {
        self.buffer.as_ref().unwrap().flush_range(self.offset)
    }
}

struct UploadBatch {
    ctx: Arc<Context>,
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
    staging: Vec<Buffer>,
    in_flight: bool,
}
impl UploadBatch {
    fn new(ctx: Arc<Context>) -> Result<Self> {
        let pool = unsafe {
            ctx.device().create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(ctx.family)
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            )?
        };
        let mut result = Self {
            ctx,
            pool,
            command: vk::CommandBuffer::null(),
            staging: Vec::new(),
            in_flight: false,
        };
        let device = result.ctx.device();
        result.command = unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?
        }[0];
        unsafe {
            device.begin_command_buffer(
                result.command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?
        };
        Ok(result)
    }
    fn image(&mut self, extent: vk::Extent2D, format: vk::Format, pixels: &[u8]) -> Result<Image> {
        let channels = if format == vk::Format::R8_UNORM { 1 } else { 4 };
        if extent.width == 0
            || extent.height == 0
            || (extent.width as usize)
                .checked_mul(extent.height as usize)
                .and_then(|size| size.checked_mul(channels))
                != Some(pixels.len())
        {
            return Err("invalid native image upload size".into());
        }
        let image = Image::new(
            Arc::clone(&self.ctx),
            extent,
            format,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            vk::ImageAspectFlags::COLOR,
        )?;
        let buffer = Buffer::initialized(
            Arc::clone(&self.ctx),
            pixels,
            vk::BufferUsageFlags::TRANSFER_SRC,
        )?;
        image.barrier(
            self.command,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::AccessFlags::empty(),
            vk::AccessFlags::TRANSFER_WRITE,
        );
        let region = vk::BufferImageCopy::default()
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
            self.ctx.device().cmd_copy_buffer_to_image(
                self.command,
                buffer.raw,
                image.raw,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
        image.barrier(
            self.command,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::SHADER_READ,
        );
        self.staging.push(buffer);
        Ok(image)
    }
    fn finish(mut self, queue: &mut QueueSync) -> Result<()> {
        unsafe { self.ctx.device().end_command_buffer(self.command)? };
        self.in_flight = true;
        let value = unsafe { queue.submit(&[self.command], None, None)? };
        if !queue.wait(value, u64::MAX)? {
            return Err("native image upload timed out".into());
        }
        self.in_flight = false;
        queue.poll_completed()?;
        Ok(())
    }
}
impl Drop for UploadBatch {
    fn drop(&mut self) {
        if self.in_flight {
            let _ = self.ctx.wait_idle();
        }
        unsafe {
            self.ctx.device().destroy_command_pool(self.pool);
        }
    }
}

pub(super) struct TextureBinding {
    pub(super) sampler: SamplerDesc,
    pub(super) yuv: bool,
    groups: SamplerCache<vk::DescriptorSet>,
}
impl TextureBinding {
    pub(super) fn group(&self, desc: SamplerDesc) -> vk::DescriptorSet {
        *self.groups.get(desc).expect("prebuilt sampler variant")
    }
    pub(super) fn copy_binding(&self) -> Self {
        let mut groups = SamplerCache::default();
        for desc in texture_sampler_variants(self.sampler) {
            if let Some(&group) = self.groups.get(desc) {
                groups.insert(desc, group);
            }
        }
        Self {
            sampler: self.sampler,
            yuv: self.yuv,
            groups,
        }
    }
}
struct Texture {
    binding: TargetBinding,
    extent: vk::Extent2D,
    planes: Vec<Image>,
    conversion: Buffer,
    params: Cell<[[f32; 4]; 2]>,
}

/// A resource owns its individual sets from a reusable descriptor slab.
pub(super) struct TargetBinding {
    _sets: Sets,
    pub(super) binding: TextureBinding,
}
pub(super) struct Textures {
    ctx: Arc<Context>,
    pools: Pools,
    samplers: SamplerCache<vk::Sampler>,
    textures: DenseSlotMap<Texture>,
    dummy_conversion: Buffer,
}
impl Textures {
    pub(super) fn new(
        ctx: Arc<Context>,
        layout: vk::DescriptorSetLayout,
        queue: &mut QueueSync,
        uploads: &[TextureUpload<'_>],
    ) -> Result<Self> {
        let dummy_conversion = Buffer::initialized(
            Arc::clone(&ctx),
            &[0; 32],
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?;
        let pools = Pools::new(Arc::clone(&ctx));
        let mut result = Self {
            ctx,
            pools,
            samplers: SamplerCache::default(),
            textures: DenseSlotMap::with_capacity(uploads.len()),
            dummy_conversion,
        };
        let mut batch = UploadBatch::new(Arc::clone(&result.ctx))?;
        for upload in uploads {
            if upload.handle == 0 || result.textures.get(upload.handle).is_some() {
                return Err("invalid or duplicate native texture handle".into());
            }
            let (planes, params, yuv) = match &upload.data {
                PixelData::Rgba { extent, pixels } => (
                    vec![batch.image(*extent, vk::Format::R8G8B8A8_UNORM, pixels)?],
                    [[0.0f32; 4]; 2],
                    false,
                ),
                PixelData::Yuv(data) => {
                    if !data.is_valid() {
                        return Err("invalid native YUV420 planes".into());
                    }
                    let full = vk::Extent2D {
                        width: data.width,
                        height: data.height,
                    };
                    let half = vk::Extent2D {
                        width: data.width / 2,
                        height: data.height / 2,
                    };
                    (
                        vec![
                            batch.image(full, vk::Format::R8_UNORM, data.y)?,
                            batch.image(half, vk::Format::R8_UNORM, data.u)?,
                            batch.image(half, vk::Format::R8_UNORM, data.v)?,
                        ],
                        [data.levels, data.coeffs],
                        true,
                    )
                }
            };
            let conversion = Buffer::initialized(
                Arc::clone(&result.ctx),
                as_bytes(&params),
                vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
            )?;
            let views = [
                planes[0].view,
                planes.get(1).unwrap_or(&planes[0]).view,
                planes.get(2).unwrap_or(&planes[0]).view,
            ];
            let binding = result.groups(layout, upload.sampler, views, conversion.raw, yuv)?;
            result.textures.insert(
                upload.handle,
                Texture {
                    binding,
                    extent: match &upload.data {
                        PixelData::Rgba { extent, .. } => *extent,
                        PixelData::Yuv(data) => vk::Extent2D {
                            width: data.width,
                            height: data.height,
                        },
                    },
                    planes,
                    conversion,
                    params: Cell::new(params),
                },
            );
        }
        batch.finish(queue)?;
        Ok(result)
    }
    fn groups(
        &mut self,
        layout: vk::DescriptorSetLayout,
        sampler_desc: SamplerDesc,
        views: [vk::ImageView; 3],
        conversion: vk::Buffer,
        yuv: bool,
    ) -> Result<TargetBinding> {
        let mut descs = [SamplerDesc::default(); 8];
        let mut sampler_infos = [vk::DescriptorImageInfo::default(); 8];
        let mut count = 0;
        for desc in texture_sampler_variants(sampler_desc) {
            if descs[..count].contains(&desc) {
                continue;
            }
            descs[count] = desc;
            sampler_infos[count] = vk::DescriptorImageInfo::default().sampler(self.sampler(desc)?);
            count += 1;
        }
        let sets = self.pools.allocate(layout, count)?;
        let images = views.map(|view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
        });
        let conversion_info = [vk::DescriptorBufferInfo::default()
            .buffer(conversion)
            .range(32)];
        let mut writes = [vk::WriteDescriptorSet::default(); 40];
        let mut groups = SamplerCache::default();
        for (i, &group) in sets.raw().iter().enumerate() {
            writes[i * 5..i * 5 + 5].copy_from_slice(&[
                vk::WriteDescriptorSet::default()
                    .dst_set(group)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::SAMPLER)
                    .image_info(&sampler_infos[i..i + 1]),
                vk::WriteDescriptorSet::default()
                    .dst_set(group)
                    .dst_binding(1)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&images[0]),
                vk::WriteDescriptorSet::default()
                    .dst_set(group)
                    .dst_binding(2)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&images[1]),
                vk::WriteDescriptorSet::default()
                    .dst_set(group)
                    .dst_binding(3)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&images[2]),
                vk::WriteDescriptorSet::default()
                    .dst_set(group)
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .buffer_info(&conversion_info),
            ]);
            groups.insert(descs[i], group);
        }
        unsafe {
            self.ctx
                .device()
                .update_descriptor_sets(&writes[..count * 5], &[]);
        }
        Ok(TargetBinding {
            _sets: sets,
            binding: TextureBinding {
                sampler: sampler_desc,
                yuv,
                groups,
            },
        })
    }
    pub(super) fn target_binding(
        &mut self,
        layout: vk::DescriptorSetLayout,
        view: vk::ImageView,
    ) -> Result<TargetBinding> {
        self.asset_binding(
            layout,
            SamplerDesc::default(),
            [view; 3],
            self.dummy_conversion.raw,
            false,
        )
    }
    pub(super) fn dummy_conversion(&self) -> vk::Buffer {
        self.dummy_conversion.raw
    }
    pub(super) fn asset_binding(
        &mut self,
        layout: vk::DescriptorSetLayout,
        sampler: SamplerDesc,
        views: [vk::ImageView; 3],
        conversion: vk::Buffer,
        yuv: bool,
    ) -> Result<TargetBinding> {
        self.groups(layout, sampler, views, conversion, yuv)
    }
    #[cfg(test)]
    pub(super) fn live_slabs(&self) -> usize {
        self.pools.live_slabs()
    }
    fn sampler(&mut self, desc: SamplerDesc) -> Result<vk::Sampler> {
        if let Some(&sampler) = self.samplers.get(desc) {
            return Ok(sampler);
        }
        let filter = match desc.filter {
            SamplerFilter::Linear => vk::Filter::LINEAR,
            SamplerFilter::Nearest => vk::Filter::NEAREST,
        };
        let address = match desc.wrap {
            SamplerWrap::Clamp => vk::SamplerAddressMode::CLAMP_TO_EDGE,
            SamplerWrap::Repeat => vk::SamplerAddressMode::REPEAT,
        };
        let sampler = unsafe {
            self.ctx.device().create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(filter)
                    .min_filter(filter)
                    .mipmap_mode(if desc.mipmaps && desc.filter == SamplerFilter::Linear {
                        vk::SamplerMipmapMode::LINEAR
                    } else {
                        vk::SamplerMipmapMode::NEAREST
                    })
                    .address_mode_u(address)
                    .address_mode_v(address)
                    .address_mode_w(address)
                    .max_lod(32.0),
            )?
        };
        self.samplers.insert(desc, sampler);
        Ok(sampler)
    }
    #[cfg(test)]
    pub(super) fn get(&self, handle: TextureHandle) -> Option<&TextureBinding> {
        self.textures
            .get(handle)
            .map(|(_, texture)| &texture.binding.binding)
    }
}
impl Textures {
    pub(super) fn validate_updates(&self, updates: &[TextureUpdate<'_>]) -> Result<usize> {
        let mut needed = 0usize;
        let mut add = |n: usize| -> Result<()> {
            needed = needed
                .checked_add(
                    n.checked_next_multiple_of(4)
                        .ok_or("native texture staging overflow")?,
                )
                .ok_or("native texture staging overflow")?;
            Ok(())
        };
        for update in updates {
            let (_, texture) = self
                .textures
                .get(update.handle)
                .ok_or("unknown native texture update handle")?;
            let extent = match &update.data {
                PixelData::Rgba { extent, pixels } => {
                    if texture.binding.binding.yuv
                        || (extent.width as usize)
                            .checked_mul(extent.height as usize)
                            .and_then(|n| n.checked_mul(4))
                            != Some(pixels.len())
                    {
                        return Err("invalid native RGBA update".into());
                    }
                    add(pixels.len())?;
                    *extent
                }
                PixelData::Yuv(data) => {
                    if !texture.binding.binding.yuv || !data.is_valid() {
                        return Err("invalid native YUV420 update".into());
                    }
                    for bytes in [data.y, data.u, data.v] {
                        add(bytes.len())?;
                    }
                    // Reserve conversion data even when unchanged, avoiding a
                    // second state-dependent sizing pass for repeated updates.
                    add(32)?;
                    vk::Extent2D {
                        width: data.width,
                        height: data.height,
                    }
                }
            };
            if extent.width > texture.extent.width || extent.height > texture.extent.height {
                return Err("native texture update exceeds allocation".into());
            }
        }
        Ok(needed)
    }

    // All input sizes and texture kinds are validated before acquisition.
    // The prior queue relay orders these writes after previous sampling.
    pub(super) fn record_updates(
        &self,
        cmd: vk::CommandBuffer,
        staging: &mut UpdateStaging,
        updates: &[TextureUpdate<'_>],
        bytes: usize,
    ) -> Result<()> {
        if bytes == 0 {
            return Ok(());
        }
        staging.prepare(&self.ctx, bytes)?;
        for update in updates {
            let (_, texture) = self
                .textures
                .get(update.handle)
                .expect("validated texture update");
            match &update.data {
                PixelData::Rgba { extent, pixels } => {
                    if !pixels.is_empty() {
                        self.update_plane(cmd, staging, &texture.planes[0], *extent, pixels);
                    }
                }
                PixelData::Yuv(data) => {
                    let full = vk::Extent2D {
                        width: data.width,
                        height: data.height,
                    };
                    let half = vk::Extent2D {
                        width: data.width / 2,
                        height: data.height / 2,
                    };
                    let planes = [(full, data.y), (half, data.u), (half, data.v)];
                    let mut pre_barriers = [vk::ImageMemoryBarrier::default(); 3];
                    let mut post_barriers = [vk::ImageMemoryBarrier::default(); 3];
                    let mut writes = [(vk::Buffer::null(), 0u64, vk::Extent2D::default(), vk::Image::null()); 3];
                    for (i, &(extent, pixels)) in planes.iter().enumerate() {
                        let (source, offset) = staging.write(pixels);
                        let image = &texture.planes[i];
                        pre_barriers[i] = vk::ImageMemoryBarrier::default()
                            .image(image.raw)
                            .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                            .subresource_range(image.range)
                            .src_access_mask(
                                vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_WRITE,
                            )
                            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
                        post_barriers[i] = vk::ImageMemoryBarrier::default()
                            .image(image.raw)
                            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                            .subresource_range(image.range)
                            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .dst_access_mask(vk::AccessFlags::SHADER_READ)
                            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
                        writes[i] = (source, offset, extent, image.raw);
                    }
                    let device = self.ctx.device();
                    unsafe {
                        device.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::FRAGMENT_SHADER
                                | vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &[],
                            &[],
                            &pre_barriers,
                        );
                        for &(source, offset, extent, image) in &writes {
                            let copy = vk::BufferImageCopy::default()
                                .buffer_offset(offset)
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
                            device.cmd_copy_buffer_to_image(
                                cmd,
                                source,
                                image,
                                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                                &[copy],
                            );
                        }
                        device.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::FRAGMENT_SHADER,
                            vk::DependencyFlags::empty(),
                            &[],
                            &[],
                            &post_barriers,
                        );
                    }
                    let params = [data.levels, data.coeffs];
                    if texture.params.get() != params {
                        let device = self.ctx.device();
                        let destination = texture.conversion.raw;
                        let (source, offset) = staging.write(as_bytes(&params));
                        let barrier = vk::BufferMemoryBarrier::default()
                            .buffer(destination)
                            .size(32)
                            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
                        unsafe {
                            device.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::FRAGMENT_SHADER
                                    | vk::PipelineStageFlags::TRANSFER,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::DependencyFlags::empty(),
                                &[],
                                &[barrier
                                    .src_access_mask(
                                        vk::AccessFlags::UNIFORM_READ
                                            | vk::AccessFlags::TRANSFER_WRITE,
                                    )
                                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)],
                                &[],
                            );
                            device.cmd_copy_buffer(
                                cmd,
                                source,
                                destination,
                                &[vk::BufferCopy::default().src_offset(offset).size(32)],
                            );
                            device.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::PipelineStageFlags::FRAGMENT_SHADER,
                                vk::DependencyFlags::empty(),
                                &[],
                                &[barrier
                                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                    .dst_access_mask(vk::AccessFlags::UNIFORM_READ)],
                                &[],
                            );
                        }
                        texture.params.set(params);
                    }
                }
            }
        }
        staging.flush()
    }

    fn update_plane(
        &self,
        cmd: vk::CommandBuffer,
        staging: &mut UpdateStaging,
        image: &Image,
        extent: vk::Extent2D,
        pixels: &[u8],
    ) {
        let (source, offset) = staging.write(pixels);
        image.barrier(
            cmd,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::TRANSFER,
            vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::TRANSFER_WRITE,
        );
        let copy = vk::BufferImageCopy::default()
            .buffer_offset(offset)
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
            self.ctx.device().cmd_copy_buffer_to_image(
                cmd,
                source,
                image.raw,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            );
        }
        image.barrier(
            cmd,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::SHADER_READ,
        );
    }
}
impl Drop for Textures {
    fn drop(&mut self) {
        self.textures.clear();
        self.pools.clear();
        let device = self.ctx.device();
        unsafe {
            for &sampler in self.samplers.values() {
                device.destroy_sampler(sampler);
            }
        }
    }
}
