//! Application-owned texture tokens and render-thread-owned Vulkan resources.
//! The pending transfer command is submitted with the next drawing batch,
//! exactly as the reference queue's pending writes are.
use super::{
    context::{Context, Result},
    resources::{Buffer, Image},
    retire::Retirement,
    textures::{PixelData, TargetBinding, TextureBinding, Textures},
};
use crate::vk;
use deadlib_render_core::{FastU64Map, SamplerDesc, TextureHandle, upload::as_bytes};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct Owner {
    dirty: AtomicBool,
    dropped: Mutex<Vec<u64>>,
}

/// Opaque app texture. Handles stay Send + Sync; Vulkan resource ownership,
/// writes and destruction remain confined to the render thread.
pub struct Texture {
    owner: Arc<Owner>,
    id: u64,
    binding: TextureBinding,
}
impl Texture {
    pub const fn is_yuv420(&self) -> bool {
        self.binding.yuv
    }
}
impl Drop for Texture {
    fn drop(&mut self) {
        self.owner
            .dropped
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(self.id);
        self.owner.dirty.store(true, Ordering::Release);
    }
}
pub trait TextureLookup {
    fn native_texture(&self, handle: TextureHandle) -> Option<&Texture>;
}

// Statically dispatch fixture and application lookup. The hot application
// lookup indexes the caller's texture map once; no registry hash or Arc clone.
pub(super) trait Lookup {
    fn binding<'a>(
        &'a self,
        assets: &Assets,
        fixtures: &'a Textures,
        handle: TextureHandle,
    ) -> Option<&'a TextureBinding>;
}
#[cfg(test)]
pub(super) struct LocalLookup;
#[cfg(test)]
impl Lookup for LocalLookup {
    fn binding<'a>(
        &'a self,
        _: &Assets,
        fixtures: &'a Textures,
        handle: TextureHandle,
    ) -> Option<&'a TextureBinding> {
        fixtures.get(handle)
    }
}
pub(super) struct AppLookup<'a, T: ?Sized>(pub &'a T);
impl<T: TextureLookup + ?Sized> Lookup for AppLookup<'_, T> {
    fn binding<'a>(
        &'a self,
        assets: &Assets,
        _: &'a Textures,
        handle: TextureHandle,
    ) -> Option<&'a TextureBinding> {
        let texture = self.0.native_texture(handle)?;
        assets.owns(texture).then_some(&texture.binding)
    }
}

struct Asset {
    binding: TargetBinding,
    planes: Vec<Image>,
    conversion: Option<Buffer>,
    params: [[f32; 4]; 2],
    extent: vk::Extent2D,
}
struct UploadData<'a> {
    extent: vk::Extent2D,
    planes: [(vk::Extent2D, &'a [u8]); 3],
    count: usize,
    params: [[f32; 4]; 2],
    bytes: usize,
}
impl<'a> UploadData<'a> {
    fn parse(data: &PixelData<'a>) -> Result<Self> {
        let absent = (vk::Extent2D::default(), &[][..]);
        let (extent, planes, count, params) = match data {
            PixelData::Rgba { extent, pixels } => {
                if (extent.width as usize)
                    .checked_mul(extent.height as usize)
                    .and_then(|n| n.checked_mul(4))
                    != Some(pixels.len())
                {
                    return Err("invalid native RGBA upload size".into());
                }
                (
                    *extent,
                    [(*extent, *pixels), absent, absent],
                    1,
                    [[0.0; 4]; 2],
                )
            }
            PixelData::Yuv(upload) => {
                if !upload.is_valid() {
                    return Err("invalid native YUV420 planes".into());
                }
                let extent = vk::Extent2D {
                    width: upload.width,
                    height: upload.height,
                };
                let half = vk::Extent2D {
                    width: upload.width / 2,
                    height: upload.height / 2,
                };
                (
                    extent,
                    [(extent, upload.y), (half, upload.u), (half, upload.v)],
                    3,
                    [upload.levels, upload.coeffs],
                )
            }
        };
        let bytes = planes[..count]
            .iter()
            .try_fold(if count == 3 { 32usize } else { 0 }, |sum, (_, data)| {
                sum.checked_add(data.len().checked_next_multiple_of(4)?)
            })
            .ok_or("native pending upload overflow")?;
        Ok(Self {
            extent,
            planes,
            count,
            params,
            bytes,
        })
    }
    fn yuv(&self) -> bool {
        self.count == 3
    }
}

// One mapped page arena per pending command buffer. When a page fills,
// append/reuse the next page instead of copying already staged image data.
struct Page {
    buffer: Buffer,
    used: usize,
}
struct Batch {
    ctx: Arc<Context>,
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
    pages: Vec<Page>,
    page: usize,
    last: u64,
    allocated: usize,
}
impl Batch {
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
            pages: Vec::new(),
            page: 0,
            last: 0,
            allocated: 0,
        };
        result.command = unsafe {
            result.ctx.device().allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?
        }[0];
        Ok(result)
    }
    fn begin(&mut self) -> Result<()> {
        self.page = 0;
        for page in &mut self.pages {
            page.used = 0;
        }
        let device = self.ctx.device();
        unsafe {
            device.reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())?;
            device.begin_command_buffer(
                self.command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
        }
        Ok(())
    }
    fn reserve(&mut self, bytes: usize) -> Result<()> {
        if let Some(page) = self.pages.get(self.page)
            && page.buffer.capacity - page.used < bytes
            && page.used != 0
        {
            self.page += 1;
        }
        if self
            .pages
            .get(self.page)
            .is_none_or(|page| page.buffer.capacity < bytes)
        {
            let capacity = bytes
                .max(1024 * 1024)
                .checked_next_power_of_two()
                .ok_or("native upload page overflow")?;
            let page = Page {
                buffer: Buffer::upload_page(Arc::clone(&self.ctx), capacity)?,
                used: 0,
            };
            if self.page == self.pages.len() {
                self.pages.push(page);
            } else {
                self.allocated -= self.pages[self.page].buffer.capacity;
                self.pages[self.page] = page;
            }
            self.allocated += capacity;
        }
        Ok(())
    }
    fn trim_burst(&mut self) {
        // Keep the two largest pages (large recurring video frames) and
        // up to 32 MiB total of burst capacity. Only run after completion.
        const RETAIN: usize = 32 * 1024 * 1024;
        if self.allocated <= RETAIN || self.pages.len() <= 2 {
            return;
        }
        self.pages
            .sort_unstable_by_key(|page| std::cmp::Reverse(page.buffer.capacity));
        let mut kept = 0;
        let mut count = 0;
        for page in &self.pages {
            if count >= 2 && kept + page.buffer.capacity > RETAIN {
                break;
            }
            kept += page.buffer.capacity;
            count += 1;
        }
        self.pages.truncate(count);
        self.allocated = kept;
    }
    fn write(&mut self, data: &[u8]) -> (vk::Buffer, u64) {
        let page = &mut self.pages[self.page];
        let offset = page.used;
        page.buffer.write(offset, data);
        page.used += data.len().next_multiple_of(4);
        (page.buffer.raw, offset as u64)
    }
    fn finish(&self) -> Result<vk::CommandBuffer> {
        for page in &self.pages {
            if page.used != 0 {
                page.buffer.flush_range(page.used)?;
            }
        }
        unsafe {
            self.ctx.device().end_command_buffer(self.command)?;
        }
        Ok(self.command)
    }
    fn upload(&mut self, asset: &mut Asset, data: &UploadData<'_>, initial: bool) -> Result<()> {
        // Reserve the entire operation before recording any GPU references.
        // Allocation failure cannot leave commands referencing a failed asset.
        self.reserve(data.bytes)?;
        let cmd = self.command;
        let (old, pre_stage, pre_access) = if initial {
            (
                vk::ImageLayout::UNDEFINED,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::AccessFlags::empty(),
            )
        } else {
            (
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_WRITE,
            )
        };
        let mut pre_barriers = [vk::ImageMemoryBarrier::default(); 3];
        let mut post_barriers = [vk::ImageMemoryBarrier::default(); 3];
        let mut writes = [(vk::Buffer::null(), 0u64, vk::Extent2D::default(), vk::Image::null()); 3];
        let mut active = 0usize;
        for (index, &(extent, pixels)) in data.planes[..data.count].iter().enumerate() {
            if pixels.is_empty() {
                continue;
            }
            let (source, offset) = self.write(pixels);
            let image = &asset.planes[index];
            pre_barriers[active] = vk::ImageMemoryBarrier::default()
                .image(image.raw)
                .old_layout(old)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .subresource_range(image.range)
                .src_access_mask(pre_access)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            post_barriers[active] = vk::ImageMemoryBarrier::default()
                .image(image.raw)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .subresource_range(image.range)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            writes[active] = (source, offset, extent, image.raw);
            active += 1;
        }
        if active != 0 {
            let device = self.ctx.device();
            unsafe {
                device.cmd_pipeline_barrier(
                    cmd,
                    pre_stage,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &pre_barriers[..active],
                );
                for &(source, offset, extent, image) in &writes[..active] {
                    let region = vk::BufferImageCopy::default()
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
                        &[region],
                    );
                }
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &post_barriers[..active],
                );
            }
        }
        if data.yuv() && asset.params != data.params {
            let (source, offset) = self.write(as_bytes(&data.params));
            let destination = asset.conversion.as_ref().unwrap().raw;
            let barrier = vk::BufferMemoryBarrier::default()
                .buffer(destination)
                .size(32)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            let device = self.ctx.device();
            unsafe {
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[barrier
                        .src_access_mask(
                            vk::AccessFlags::UNIFORM_READ | vk::AccessFlags::TRANSFER_WRITE,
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
            asset.params = data.params;
        }
        Ok(())
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        unsafe {
            self.ctx.device().destroy_command_pool(self.pool);
        }
    }
}

pub(super) struct Assets {
    ctx: Arc<Context>,
    owner: Arc<Owner>,
    next_id: u64,
    live: FastU64Map<Asset>,
    retired: Retirement<Asset>,
    pending_retired: Vec<Asset>,
    dropped: Vec<u64>,
    batches: Vec<Batch>,
    active: Option<usize>,
    oversized: bool,
}
impl Assets {
    pub(super) fn new(ctx: Arc<Context>) -> Self {
        Self {
            ctx,
            owner: Arc::default(),
            next_id: 1,
            live: FastU64Map::default(),
            retired: Retirement::default(),
            pending_retired: Vec::new(),
            dropped: Vec::new(),
            batches: Vec::new(),
            active: None,
            oversized: false,
        }
    }
    fn owns(&self, texture: &Texture) -> bool {
        Arc::ptr_eq(&self.owner, &texture.owner)
    }
    fn active_batch(&mut self, completed: u64) -> Result<usize> {
        if let Some(index) = self.active {
            return Ok(index);
        }
        let index = if let Some(index) = self
            .batches
            .iter()
            .position(|batch| batch.last <= completed)
        {
            index
        } else {
            self.batches.push(Batch::new(Arc::clone(&self.ctx))?);
            self.batches.len() - 1
        };
        self.batches[index].trim_burst();
        self.batches[index].begin()?;
        self.active = Some(index);
        Ok(index)
    }
    pub(super) fn create(
        &mut self,
        textures: &mut Textures,
        layout: vk::DescriptorSetLayout,
        sampler: SamplerDesc,
        data: PixelData<'_>,
        completed: u64,
    ) -> Result<Texture> {
        let data = UploadData::parse(&data)?;
        if data.extent.width == 0 || data.extent.height == 0 {
            return Err("zero-sized native texture".into());
        }
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or("native texture identity overflow")?;
        let format = if data.yuv() {
            vk::Format::R8_UNORM
        } else {
            vk::Format::R8G8B8A8_UNORM
        };
        let planes = data.planes[..data.count]
            .iter()
            .map(|(extent, _)| {
                Image::new(
                    Arc::clone(&self.ctx),
                    *extent,
                    format,
                    vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
                    vk::ImageAspectFlags::COLOR,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let conversion = if data.yuv() {
            Some(Buffer::initialized(
                Arc::clone(&self.ctx),
                as_bytes(&data.params),
                vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
            )?)
        } else {
            None
        };
        let views = [
            planes[0].view,
            planes.get(1).unwrap_or(&planes[0]).view,
            planes.get(2).unwrap_or(&planes[0]).view,
        ];
        let binding = textures.asset_binding(
            layout,
            sampler,
            views,
            conversion
                .as_ref()
                .map_or(textures.dummy_conversion(), |buffer| buffer.raw),
            data.yuv(),
        )?;
        let mut asset = Asset {
            binding,
            planes,
            conversion,
            params: data.params,
            extent: data.extent,
        };
        let index = self.active_batch(completed)?;
        self.batches[index].upload(&mut asset, &data, true)?;
        self.oversized |=
            self.batches[index].allocated > 32 * 1024 * 1024 && self.batches[index].pages.len() > 2;
        let token = Texture {
            owner: Arc::clone(&self.owner),
            id,
            binding: asset.binding.binding.copy_binding(),
        };
        self.live.insert(id, asset);
        Ok(token)
    }
    pub(super) fn update(
        &mut self,
        texture: &Texture,
        data: PixelData<'_>,
        completed: u64,
    ) -> Result<()> {
        if !self.owns(texture) {
            return Err("texture/backend mismatch".into());
        }
        let data = UploadData::parse(&data)?;
        if data.bytes == 0 {
            let asset = self.live.get(&texture.id).ok_or("unknown native texture")?;
            if asset.binding.binding.yuv != data.yuv()
                || data.extent.width > asset.extent.width
                || data.extent.height > asset.extent.height
            {
                return Err("native texture update exceeds allocation or has wrong format".into());
            }
            return Ok(());
        }
        // Single lookup: validate before acquiring or mutating the active batch.
        {
            let asset = self.live.get(&texture.id).ok_or("unknown native texture")?;
            if asset.binding.binding.yuv != data.yuv()
                || data.extent.width > asset.extent.width
                || data.extent.height > asset.extent.height
            {
                return Err("native texture update exceeds allocation or has wrong format".into());
            }
        }
        let index = self.active_batch(completed)?;
        let asset = self.live.get_mut(&texture.id).unwrap();
        self.batches[index].upload(asset, &data, false)?;
        self.oversized |=
            self.batches[index].allocated > 32 * 1024 * 1024 && self.batches[index].pages.len() > 2;
        Ok(())
    }
    pub(super) fn collect(&mut self, last: u64, completed: u64) {
        // No lock, allocation or scanning of live assets on ordinary frames.
        if self.owner.dirty.load(Ordering::Acquire)
            && self.owner.dirty.swap(false, Ordering::AcqRel)
        {
            std::mem::swap(
                &mut self.dropped,
                &mut *self.owner.dropped.lock().unwrap_or_else(|e| e.into_inner()),
            );
            for id in self.dropped.drain(..) {
                if let Some(asset) = self.live.remove(&id) {
                    if self.active.is_some() {
                        self.pending_retired.push(asset);
                    } else {
                        self.retired.push(last, asset);
                    }
                }
            }
        }
        self.retired.collect(completed);
        if self.oversized {
            self.oversized = false;
            for (index, batch) in self.batches.iter_mut().enumerate() {
                if self.active != Some(index) && batch.last <= completed {
                    batch.trim_burst();
                }
                self.oversized |= batch.allocated > 32 * 1024 * 1024 && batch.pages.len() > 2;
            }
        }
    }
    pub(super) fn finish_pending(&self) -> Result<Option<vk::CommandBuffer>> {
        self.active
            .map(|index| self.batches[index].finish())
            .transpose()
    }
    pub(super) fn submitted(&mut self, value: u64) {
        if let Some(index) = self.active.take() {
            self.batches[index].last = value;
            for asset in self.pending_retired.drain(..) {
                self.retired.push(value, asset);
            }
        }
    }
    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize, usize) {
        (
            self.live.len(),
            self.retired.len() + self.pending_retired.len(),
            self.batches.len(),
        )
    }
    #[cfg(test)]
    pub(super) fn max_staging_bytes(&self) -> usize {
        self.batches
            .iter()
            .map(|batch| batch.allocated)
            .max()
            .unwrap_or(0)
    }
}
