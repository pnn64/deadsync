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
    pending_epoch: u64,
}
struct UploadData<'a> {
    extent: vk::Extent2D,
    planes: [(vk::Extent2D, &'a [u8]); 3],
    count: usize,
    params: [[f32; 4]; 2],
    bytes: usize,
}
impl<'a> UploadData<'a> {
    fn parse(data: &PixelData<'a>, align: usize) -> Result<Self> {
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
        let ubo_bytes = if count == 3 {
            32usize
                .checked_next_multiple_of(align)
                .ok_or("native pending upload overflow")?
        } else {
            0
        };
        let bytes = planes[..count]
            .iter()
            .try_fold(ubo_bytes, |sum, (_, data)| {
                sum.checked_add(data.len().checked_next_multiple_of(align)?)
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

#[derive(Clone, Copy)]
struct ImageCopyOp {
    source: vk::Buffer,
    offset: u64,
    image: vk::Image,
    range: vk::ImageSubresourceRange,
    extent: vk::Extent2D,
    initial: bool,
    discard: bool,
}

#[derive(Clone, Copy)]
struct BufferCopyOp {
    source: vk::Buffer,
    offset: u64,
    destination: vk::Buffer,
    size: u64,
}

#[inline]
fn copy_offset_alignment(ctx: &Context) -> usize {
    (ctx.properties.limits.optimal_buffer_copy_offset_alignment as usize).max(4)
}

// One mapped page arena per pending upload batch. Pixel data is staged into
// mapped pages immediately and coalesced into the main frame command buffer
// with a single pre-barrier, back-to-back copies, and a single post-barrier.
struct Page {
    buffer: Buffer,
    used: usize,
}
struct Batch {
    ctx: Arc<Context>,
    pages: Vec<Page>,
    page: usize,
    last: u64,
    allocated: usize,
    image_copies: Vec<ImageCopyOp>,
    buffer_copies: Vec<BufferCopyOp>,
    wave_splits: Vec<(usize, usize)>,
}
impl Batch {
    fn new(ctx: Arc<Context>) -> Self {
        Self {
            ctx,
            pages: Vec::new(),
            page: 0,
            last: 0,
            allocated: 0,
            image_copies: Vec::with_capacity(16),
            buffer_copies: Vec::with_capacity(4),
            wave_splits: Vec::new(),
        }
    }
    fn begin(&mut self) {
        self.page = 0;
        for page in &mut self.pages {
            page.used = 0;
        }
        self.image_copies.clear();
        self.buffer_copies.clear();
        self.wave_splits.clear();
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
            const FOUR_MIB: usize = 4 * 1024 * 1024;
            const TWO_MIB: usize = 2 * 1024 * 1024;
            let capacity = if bytes <= FOUR_MIB {
                bytes
                    .max(1024 * 1024)
                    .checked_next_power_of_two()
                    .ok_or("native upload page overflow")?
            } else {
                bytes
                    .checked_next_multiple_of(TWO_MIB)
                    .ok_or("native upload page overflow")?
            };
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
    fn write(&mut self, data: &[u8], align: usize) -> (vk::Buffer, u64) {
        let page = &mut self.pages[self.page];
        let offset = page.used;
        page.buffer.write(offset, data);
        page.used += data.len().next_multiple_of(align);
        (page.buffer.raw, offset as u64)
    }
    fn flush_pages(&self) -> Result<()> {
        for page in &self.pages {
            if page.used != 0 {
                page.buffer.flush_range(page.used)?;
            }
        }
        Ok(())
    }
    fn stage_upload(
        &mut self,
        asset: &mut Asset,
        data: &UploadData<'_>,
        initial: bool,
        align: usize,
        epoch: &mut u64,
    ) -> Result<()> {
        // Reserve the entire operation before staging any GPU references.
        // Allocation failure cannot leave commands referencing a failed asset.
        self.reserve(data.bytes)?;
        if asset.pending_epoch == *epoch {
            // Rare case: the same asset is uploaded multiple times before the
            // next draw. Split into a separate barrier wave to prevent WAW.
            self.wave_splits
                .push((self.image_copies.len(), self.buffer_copies.len()));
            *epoch = epoch.wrapping_add(1).max(1);
        }
        asset.pending_epoch = *epoch;
        let discard = initial || data.extent == asset.extent;
        for (index, &(extent, pixels)) in data.planes[..data.count].iter().enumerate() {
            if pixels.is_empty() {
                continue;
            }
            let (source, offset) = self.write(pixels, align);
            let image = &asset.planes[index];
            self.image_copies.push(ImageCopyOp {
                source,
                offset,
                image: image.raw,
                range: image.range,
                extent,
                initial,
                discard,
            });
        }
        if data.yuv() && asset.params != data.params {
            let (source, offset) = self.write(as_bytes(&data.params), align);
            let destination = asset.conversion.as_ref().unwrap().raw;
            self.buffer_copies.push(BufferCopyOp {
                source,
                offset,
                destination,
                size: 32,
            });
            asset.params = data.params;
        }
        Ok(())
    }
}

struct BarrierScratch {
    pre_images: Vec<vk::ImageMemoryBarrier<'static>>,
    post_images: Vec<vk::ImageMemoryBarrier<'static>>,
    pre_buffers: Vec<vk::BufferMemoryBarrier<'static>>,
    post_buffers: Vec<vk::BufferMemoryBarrier<'static>>,
}
impl BarrierScratch {
    fn new() -> Self {
        Self {
            pre_images: Vec::with_capacity(16),
            post_images: Vec::with_capacity(16),
            pre_buffers: Vec::with_capacity(4),
            post_buffers: Vec::with_capacity(4),
        }
    }
    fn record_wave(
        &mut self,
        device: &crate::api::Device,
        cmd: vk::CommandBuffer,
        images: &[ImageCopyOp],
        buffers: &[BufferCopyOp],
    ) {
        if images.is_empty() && buffers.is_empty() {
            return;
        }
        self.pre_images.clear();
        self.post_images.clear();
        self.pre_buffers.clear();
        self.post_buffers.clear();
        let mut any_existing = false;
        for &op in images {
            let old = if op.discard {
                vk::ImageLayout::UNDEFINED
            } else {
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
            };
            any_existing |= !op.initial;
            self.pre_images.push(
                vk::ImageMemoryBarrier::default()
                    .image(op.image)
                    .old_layout(old)
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .subresource_range(op.range)
                    .src_access_mask(vk::AccessFlags::empty())
                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
            );
            self.post_images.push(
                vk::ImageMemoryBarrier::default()
                    .image(op.image)
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .subresource_range(op.range)
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
            );
        }
        for &op in buffers {
            any_existing = true;
            let base = vk::BufferMemoryBarrier::default()
                .buffer(op.destination)
                .size(op.size)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            self.pre_buffers.push(
                base.src_access_mask(vk::AccessFlags::empty())
                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE),
            );
            self.post_buffers.push(
                base.src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::UNIFORM_READ),
            );
        }
        let pre_stage = if any_existing {
            vk::PipelineStageFlags::FRAGMENT_SHADER
        } else {
            vk::PipelineStageFlags::TOP_OF_PIPE
        };
        unsafe {
            device.cmd_pipeline_barrier(
                cmd,
                pre_stage,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &self.pre_buffers,
                &self.pre_images,
            );
            for &op in images {
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(op.offset)
                    .image_subresource(
                        vk::ImageSubresourceLayers::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .layer_count(1),
                    )
                    .image_extent(vk::Extent3D {
                        width: op.extent.width,
                        height: op.extent.height,
                        depth: 1,
                    });
                device.cmd_copy_buffer_to_image(
                    cmd,
                    op.source,
                    op.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[region],
                );
            }
            for &op in buffers {
                device.cmd_copy_buffer(
                    cmd,
                    op.source,
                    op.destination,
                    &[vk::BufferCopy::default()
                        .src_offset(op.offset)
                        .size(op.size)],
                );
            }
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &self.post_buffers,
                &self.post_images,
            );
        }
    }
}

pub(super) struct Assets {
    ctx: Arc<Context>,
    owner: Arc<Owner>,
    next_id: u64,
    epoch: u64,
    copy_align: usize,
    live: FastU64Map<Asset>,
    retired: Retirement<Asset>,
    pending_retired: Vec<Asset>,
    dropped: Vec<u64>,
    batches: Vec<Batch>,
    active: Option<usize>,
    oversized: bool,
    scratch: BarrierScratch,
    // Lazy standalone command buffer used only when wait_idle() flushes
    // pending uploads with no main frame command buffer.
    flush_cmd: Option<(vk::CommandPool, vk::CommandBuffer)>,
}
impl Assets {
    pub(super) fn new(ctx: Arc<Context>) -> Self {
        let copy_align = copy_offset_alignment(&ctx);
        Self {
            ctx,
            owner: Arc::default(),
            next_id: 1,
            epoch: 1,
            copy_align,
            live: FastU64Map::default(),
            retired: Retirement::default(),
            pending_retired: Vec::new(),
            dropped: Vec::new(),
            batches: Vec::new(),
            active: None,
            oversized: false,
            scratch: BarrierScratch::new(),
            flush_cmd: None,
        }
    }
    fn owns(&self, texture: &Texture) -> bool {
        Arc::ptr_eq(&self.owner, &texture.owner)
    }
    pub(super) fn has_reusable_batch(&self, completed: u64) -> bool {
        self.active.is_some() || self.batches.iter().any(|batch| batch.last <= completed)
    }
    fn active_batch(&mut self, completed: u64) -> usize {
        if let Some(index) = self.active {
            return index;
        }
        let index = if let Some(index) = self
            .batches
            .iter()
            .position(|batch| batch.last <= completed)
        {
            index
        } else {
            self.batches.push(Batch::new(Arc::clone(&self.ctx)));
            self.batches.len() - 1
        };
        self.batches[index].trim_burst();
        self.batches[index].begin();
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.active = Some(index);
        index
    }
    pub(super) fn create(
        &mut self,
        textures: &mut Textures,
        layout: vk::DescriptorSetLayout,
        sampler: SamplerDesc,
        data: PixelData<'_>,
        completed: u64,
    ) -> Result<Texture> {
        let data = UploadData::parse(&data, self.copy_align)?;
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
            pending_epoch: 0,
        };
        let index = self.active_batch(completed);
        let align = self.copy_align;
        self.batches[index].stage_upload(&mut asset, &data, true, align, &mut self.epoch)?;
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
        let data = UploadData::parse(&data, self.copy_align)?;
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
        let index = self.active_batch(completed);
        let align = self.copy_align;
        let asset = self.live.get_mut(&texture.id).unwrap();
        self.batches[index].stage_upload(asset, &data, false, align, &mut self.epoch)?;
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
    /// Record all staged asset uploads directly into the caller's command
    /// buffer, coalescing barriers across textures and eliminating a separate
    /// command buffer submission.
    pub(super) fn record_pending(&mut self, cmd: vk::CommandBuffer) -> Result<()> {
        let Some(index) = self.active else {
            return Ok(());
        };
        let batch = &self.batches[index];
        batch.flush_pages()?;
        let device = self.ctx.device();
        if batch.wave_splits.is_empty() {
            self.scratch
                .record_wave(device, cmd, &batch.image_copies, &batch.buffer_copies);
        } else {
            let mut img_start = 0usize;
            let mut buf_start = 0usize;
            for &(img_end, buf_end) in &batch.wave_splits {
                self.scratch.record_wave(
                    device,
                    cmd,
                    &batch.image_copies[img_start..img_end],
                    &batch.buffer_copies[buf_start..buf_end],
                );
                img_start = img_end;
                buf_start = buf_end;
            }
            self.scratch.record_wave(
                device,
                cmd,
                &batch.image_copies[img_start..],
                &batch.buffer_copies[buf_start..],
            );
        }
        Ok(())
    }
    /// Standalone flush command buffer used only by wait_idle() when pending
    /// uploads exist without an enclosing draw command buffer.
    pub(super) fn finish_pending(&mut self) -> Result<Option<vk::CommandBuffer>> {
        if self.active.is_none() {
            return Ok(None);
        }
        let device = self.ctx.device();
        let (pool, cmd) = match self.flush_cmd {
            Some(pair) => pair,
            None => {
                let pool = unsafe {
                    device.create_command_pool(
                        &vk::CommandPoolCreateInfo::default()
                            .queue_family_index(self.ctx.family)
                            .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                    )?
                };
                let cmd = match unsafe {
                    device.allocate_command_buffers(
                        &vk::CommandBufferAllocateInfo::default()
                            .command_pool(pool)
                            .level(vk::CommandBufferLevel::PRIMARY)
                            .command_buffer_count(1),
                    )
                } {
                    Ok(cmds) => cmds[0],
                    Err(e) => {
                        unsafe {
                            device.destroy_command_pool(pool);
                        }
                        return Err(e.into());
                    }
                };
                self.flush_cmd = Some((pool, cmd));
                (pool, cmd)
            }
        };
        unsafe {
            device.reset_command_pool(pool, vk::CommandPoolResetFlags::empty())?;
            device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
        }
        self.record_pending(cmd)?;
        unsafe {
            self.ctx.device().end_command_buffer(cmd)?;
        }
        Ok(Some(cmd))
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
impl Drop for Assets {
    fn drop(&mut self) {
        if let Some((pool, _)) = self.flush_cmd.take() {
            unsafe {
                self.ctx.device().destroy_command_pool(pool);
            }
        }
    }
}
