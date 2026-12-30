//! Native GPU resource ownership. The per-acquire-slot upload buffers are
//! mapped once and only overwritten after the slot's submission completes.
use super::{
    context::{Context, Result},
    memory::{Allocation, Request, Resource},
};
use crate::vk;
use std::{ptr::NonNull, sync::Arc};

pub(super) struct Buffer {
    ctx: Arc<Context>,
    pub(super) raw: vk::Buffer,
    allocation: Option<Allocation>,
    mapped: Option<NonNull<u8>>,
    coherent: bool,
    pub(super) capacity: usize,
}
impl Buffer {
    pub(super) fn new(
        ctx: Arc<Context>,
        capacity: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self> {
        Self::with_preference(ctx, capacity, usage, false)
    }
    /// Transfer pages can grow across a texture-loading burst. On a
    /// discrete GPU prefer system upload memory to avoid exhausting the
    /// typically much smaller host-visible device-local aperture.
    pub(super) fn upload_page(ctx: Arc<Context>, capacity: usize) -> Result<Self> {
        Self::with_preference(ctx, capacity, vk::BufferUsageFlags::TRANSFER_SRC, true)
    }
    fn with_preference(
        ctx: Arc<Context>,
        capacity: usize,
        usage: vk::BufferUsageFlags,
        system_upload: bool,
    ) -> Result<Self> {
        let capacity = capacity.max(4);
        let mut result = Self {
            ctx,
            raw: vk::Buffer::null(),
            allocation: None,
            mapped: None,
            coherent: false,
            capacity,
        };
        let device = result.ctx.device();
        result.raw = unsafe {
            device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(capacity as u64)
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
            )?
        };
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut output = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        unsafe {
            device.get_buffer_memory_requirements2(
                &vk::BufferMemoryRequirementsInfo2::default().buffer(result.raw),
                &mut output,
            );
        }
        let requirements = output.memory_requirements;
        let avoid = if system_upload
            && result.ctx.properties.device_type == vk::PhysicalDeviceType::DISCRETE_GPU
        {
            vk::MemoryPropertyFlags::DEVICE_LOCAL
        } else {
            vk::MemoryPropertyFlags::empty()
        };
        let allocation = result.ctx.allocate(Request {
            requirements,
            resource: Resource::Buffer(result.raw),
            dedicated: dedicated.requires_dedicated_allocation != 0
                || dedicated.prefers_dedicated_allocation != 0,
            required: vk::MemoryPropertyFlags::HOST_VISIBLE,
            preferred: vk::MemoryPropertyFlags::HOST_COHERENT
                | vk::MemoryPropertyFlags::DEVICE_LOCAL,
            avoid,
        })?;
        result.coherent = allocation.coherent;
        result.mapped = allocation.mapped;
        result.allocation = Some(allocation);
        let allocation = result.allocation.as_ref().unwrap();
        unsafe {
            device.bind_buffer_memory(result.raw, allocation.memory, allocation.offset)?;
        }
        if result.mapped.is_none() {
            return Err("Vulkan returned a null mapped resource".into());
        }
        Ok(result)
    }
    pub(super) fn initialized(
        ctx: Arc<Context>,
        data: &[u8],
        usage: vk::BufferUsageFlags,
    ) -> Result<Self> {
        let mut buffer = Self::new(ctx, data.len(), usage)?;
        buffer.write(0, data);
        buffer.flush()?;
        Ok(buffer)
    }
    // Caller owns the CPU write range and has waited for its last GPU use.
    pub(super) fn write(&mut self, offset: usize, data: &[u8]) {
        assert!(offset <= self.capacity && data.len() <= self.capacity - offset);
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.mapped.unwrap().as_ptr().add(offset),
                data.len(),
            );
        }
    }
    pub(super) fn flush(&self) -> Result<()> {
        self.flush_range(self.capacity)
    }
    pub(super) fn flush_range(&self, used_bytes: usize) -> Result<()> {
        if !self.coherent && used_bytes != 0 {
            // The allocator pads each noncoherent subrange to atom boundaries.
            // Clamp to the allocation's flush range while flushing only the
            // written prefix (aligned up to nonCoherentAtomSize).
            let allocation = self.allocation.as_ref().unwrap();
            let atom = self.ctx.properties.limits.non_coherent_atom_size.max(1);
            let aligned = (used_bytes as u64)
                .checked_add(atom - 1)
                .map_or(allocation.flush_size, |n| n & !(atom - 1));
            let size = if allocation.flush_size == vk::WHOLE_SIZE {
                let cap = self.capacity as u64;
                if aligned >= cap {
                    vk::WHOLE_SIZE
                } else {
                    aligned
                }
            } else {
                aligned.min(allocation.flush_size)
            };
            unsafe {
                self.ctx.device().flush_mapped_memory_ranges(&[
                    vk::MappedMemoryRange::default()
                        .memory(allocation.memory)
                        .offset(allocation.offset)
                        .size(size),
                ])?
            };
        }
        Ok(())
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        if self.raw != vk::Buffer::null() {
            unsafe {
                self.ctx.device().destroy_buffer(self.raw);
            }
        }
        if let Some(allocation) = self.allocation.take() {
            self.ctx.release(allocation);
        }
    }
}

pub(super) struct Image {
    ctx: Arc<Context>,
    pub(super) raw: vk::Image,
    allocation: Option<Allocation>,
    pub(super) view: vk::ImageView,
    pub(super) range: vk::ImageSubresourceRange,
}
impl Image {
    pub(super) fn new(
        ctx: Arc<Context>,
        extent: vk::Extent2D,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        aspect: vk::ImageAspectFlags,
    ) -> Result<Self> {
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(aspect)
            .level_count(1)
            .layer_count(1);
        let mut resource = Self {
            ctx,
            raw: vk::Image::null(),
            allocation: None,
            view: vk::ImageView::null(),
            range,
        };
        let device = resource.ctx.device();
        resource.raw = unsafe {
            device.create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width: extent.width,
                        height: extent.height,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
            )?
        };
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut output = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        unsafe {
            device.get_image_memory_requirements2(
                &vk::ImageMemoryRequirementsInfo2::default().image(resource.raw),
                &mut output,
            );
        }
        let requirements = output.memory_requirements;
        let avoid = if resource.ctx.properties.device_type == vk::PhysicalDeviceType::DISCRETE_GPU {
            vk::MemoryPropertyFlags::HOST_VISIBLE
        } else {
            vk::MemoryPropertyFlags::empty()
        };
        resource.allocation = Some(resource.ctx.allocate(Request {
            requirements,
            resource: Resource::Image(resource.raw),
            dedicated: dedicated.requires_dedicated_allocation != 0
                || dedicated.prefers_dedicated_allocation != 0,
            required: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            preferred: vk::MemoryPropertyFlags::empty(),
            avoid,
        })?);
        let allocation = resource.allocation.as_ref().unwrap();
        unsafe {
            device.bind_image_memory(resource.raw, allocation.memory, allocation.offset)?;
        }
        resource.view = unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(resource.raw)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(range),
            )?
        };
        Ok(resource)
    }
    pub(super) fn barrier(
        &self,
        cmd: vk::CommandBuffer,
        old: vk::ImageLayout,
        new: vk::ImageLayout,
        src_stage: vk::PipelineStageFlags,
        dst_stage: vk::PipelineStageFlags,
        src_access: vk::AccessFlags,
        dst_access: vk::AccessFlags,
    ) {
        let barrier = vk::ImageMemoryBarrier::default()
            .image(self.raw)
            .old_layout(old)
            .new_layout(new)
            .subresource_range(self.range)
            .src_access_mask(src_access)
            .dst_access_mask(dst_access)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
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
}
impl Drop for Image {
    fn drop(&mut self) {
        let device = self.ctx.device();
        unsafe {
            if self.view != vk::ImageView::null() {
                device.destroy_image_view(self.view);
            }
            if self.raw != vk::Image::null() {
                device.destroy_image(self.raw);
            }
        }
        if let Some(allocation) = self.allocation.take() {
            self.ctx.release(allocation);
        }
    }
}
