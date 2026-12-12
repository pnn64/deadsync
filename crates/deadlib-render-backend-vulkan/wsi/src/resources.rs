use crate::{Error, Result, check, context::Device, vk::*};
use std::{ffi::c_void, ptr, time::Duration};

#[derive(Default)]
pub(crate) struct Buffer {
    pub(crate) raw: VkBuffer,
    memory: VkDeviceMemory,
    pub(crate) mapped: *mut u8,
    coherent: bool,
    pub(crate) size: usize,
}
impl Buffer {
    pub(crate) fn new(device: &Device, size: usize, usage: u32, preferred: u32) -> Result<Self> {
        let f = &device.f;
        let d = device.raw;
        let mut buffer = Self {
            size,
            ..Self::default()
        };
        let result = (|| {
            let info = VkBufferCreateInfo {
                size: size as u64,
                usage,
                sharingMode: VK_SHARING_MODE_EXCLUSIVE,
                ..VkBufferCreateInfo::new()
            };
            check(
                unsafe { (f.vkCreateBuffer)(d, &info, ptr::null(), &mut buffer.raw) },
                "vkCreateBuffer",
            )?;
            let mut req = VkMemoryRequirements::default();
            unsafe {
                (f.vkGetBufferMemoryRequirements)(d, buffer.raw, &mut req);
            }
            let (index, flags) = device.memory_type(
                req.memoryTypeBits,
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT,
                preferred,
            )?;
            buffer.coherent = flags & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT != 0;
            let info = VkMemoryAllocateInfo {
                allocationSize: req.size,
                memoryTypeIndex: index,
                ..VkMemoryAllocateInfo::new()
            };
            check(
                unsafe { (f.vkAllocateMemory)(d, &info, ptr::null(), &mut buffer.memory) },
                "vkAllocateMemory buffer",
            )?;
            check(
                unsafe { (f.vkBindBufferMemory)(d, buffer.raw, buffer.memory, 0) },
                "vkBindBufferMemory",
            )?;
            let mut address: *mut c_void = ptr::null_mut();
            check(
                unsafe { (f.vkMapMemory)(d, buffer.memory, 0, u64::MAX, 0, &mut address) },
                "vkMapMemory",
            )?;
            buffer.mapped = address.cast();
            if buffer.mapped.is_null() {
                return Err(Error::Unavailable("mapped Vulkan memory"));
            }
            Ok(())
        })();
        if let Err(error) = result {
            buffer.destroy(device);
            return Err(error);
        }
        Ok(buffer)
    }

    #[inline]
    pub(crate) fn flush(&self, device: &Device) -> Result<()> {
        if self.coherent {
            return Ok(());
        }
        let range = VkMappedMemoryRange {
            memory: self.memory,
            offset: 0,
            size: u64::MAX,
            ..VkMappedMemoryRange::new()
        };
        check(
            unsafe { (device.f.vkFlushMappedMemoryRanges)(device.raw, 1, &range) },
            "vkFlushMappedMemoryRanges",
        )
    }
    pub(crate) fn invalidate(&self, device: &Device) -> Result<()> {
        if self.coherent {
            return Ok(());
        }
        let range = VkMappedMemoryRange {
            memory: self.memory,
            offset: 0,
            size: u64::MAX,
            ..VkMappedMemoryRange::new()
        };
        check(
            unsafe { (device.f.vkInvalidateMappedMemoryRanges)(device.raw, 1, &range) },
            "vkInvalidateMappedMemoryRanges",
        )
    }
    /// The caller has established the slot fence and size before writing.
    #[inline]
    pub(crate) unsafe fn write<T: Copy>(&self, offset: usize, values: &[T]) {
        let bytes = std::mem::size_of_val(values);
        debug_assert!(bytes <= self.size - offset);
        // Mapped addresses can be unaligned for T, so copy bytes.
        unsafe {
            ptr::copy_nonoverlapping(values.as_ptr().cast::<u8>(), self.mapped.add(offset), bytes);
        }
    }
    pub(crate) fn destroy(&mut self, device: &Device) {
        let f = &device.f;
        let d = device.raw;
        unsafe {
            if !self.mapped.is_null() {
                (f.vkUnmapMemory)(d, self.memory);
                self.mapped = ptr::null_mut();
            }
            if self.raw != 0 {
                (f.vkDestroyBuffer)(d, self.raw, ptr::null());
                self.raw = 0;
            }
            if self.memory != 0 {
                (f.vkFreeMemory)(d, self.memory, ptr::null());
                self.memory = 0;
            }
        }
    }
}

pub(crate) fn image_view(device: &Device, image: VkImage, format: VkFormat) -> Result<VkImageView> {
    let info = VkImageViewCreateInfo {
        image,
        viewType: VK_IMAGE_VIEW_TYPE_2D,
        format,
        subresourceRange: color_range(),
        ..VkImageViewCreateInfo::new()
    };
    let mut view = 0;
    check(
        unsafe { (device.f.vkCreateImageView)(device.raw, &info, ptr::null(), &mut view) },
        "vkCreateImageView",
    )?;
    Ok(view)
}
pub(crate) fn color_range() -> VkImageSubresourceRange {
    VkImageSubresourceRange {
        aspectMask: VK_IMAGE_ASPECT_COLOR_BIT,
        baseMipLevel: 0,
        levelCount: 1,
        baseArrayLayer: 0,
        layerCount: 1,
    }
}
pub(crate) fn color_layers() -> VkImageSubresourceLayers {
    VkImageSubresourceLayers {
        aspectMask: VK_IMAGE_ASPECT_COLOR_BIT,
        mipLevel: 0,
        baseArrayLayer: 0,
        layerCount: 1,
    }
}
pub(crate) fn region(width: u32, height: u32) -> VkBufferImageCopy {
    VkBufferImageCopy {
        imageSubresource: color_layers(),
        imageExtent: VkExtent3D {
            width,
            height,
            depth: 1,
        },
        ..VkBufferImageCopy::default()
    }
}
pub(crate) fn image_barrier(
    image: VkImage,
    old: VkImageLayout,
    new: VkImageLayout,
    src: u32,
    dst: u32,
) -> VkImageMemoryBarrier {
    VkImageMemoryBarrier {
        srcAccessMask: src,
        dstAccessMask: dst,
        oldLayout: old,
        newLayout: new,
        srcQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
        dstQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
        image,
        subresourceRange: color_range(),
        ..VkImageMemoryBarrier::new()
    }
}
pub(crate) fn create_pool(device: &Device) -> Result<VkCommandPool> {
    let info = VkCommandPoolCreateInfo {
        queueFamilyIndex: device.family,
        ..VkCommandPoolCreateInfo::new()
    };
    let mut pool = 0;
    check(
        unsafe { (device.f.vkCreateCommandPool)(device.raw, &info, ptr::null(), &mut pool) },
        "vkCreateCommandPool",
    )?;
    Ok(pool)
}
pub(crate) fn allocate_commands(
    device: &Device,
    pool: VkCommandPool,
    count: usize,
) -> Result<Vec<VkCommandBuffer>> {
    let mut buffers = vec![ptr::null_mut(); count];
    let info = VkCommandBufferAllocateInfo {
        commandPool: pool,
        level: VK_COMMAND_BUFFER_LEVEL_PRIMARY,
        commandBufferCount: count as u32,
        ..VkCommandBufferAllocateInfo::new()
    };
    check(
        unsafe { (device.f.vkAllocateCommandBuffers)(device.raw, &info, buffers.as_mut_ptr()) },
        "vkAllocateCommandBuffers",
    )?;
    Ok(buffers)
}
pub(crate) fn fence(device: &Device, signaled: bool) -> Result<VkFence> {
    let mut fence = 0;
    let info = VkFenceCreateInfo {
        flags: if signaled {
            VK_FENCE_CREATE_SIGNALED_BIT
        } else {
            0
        },
        ..VkFenceCreateInfo::new()
    };
    check(
        unsafe { (device.f.vkCreateFence)(device.raw, &info, ptr::null(), &mut fence) },
        "vkCreateFence",
    )?;
    Ok(fence)
}
pub(crate) fn semaphore(device: &Device) -> Result<VkSemaphore> {
    let mut semaphore = 0;
    check(
        unsafe {
            (device.f.vkCreateSemaphore)(
                device.raw,
                &VkSemaphoreCreateInfo::new(),
                ptr::null(),
                &mut semaphore,
            )
        },
        "vkCreateSemaphore",
    )?;
    Ok(semaphore)
}

#[derive(Default)]
pub(crate) struct StaticGpu {
    atlas: VkImage,
    memory: VkDeviceMemory,
    view: VkImageView,
    sampler: VkSampler,
    pub(crate) layout: VkPipelineLayout,
    descriptor_layout: VkDescriptorSetLayout,
    descriptor_pool: VkDescriptorPool,
    pub(crate) descriptor: VkDescriptorSet,
}
impl StaticGpu {
    pub(crate) fn build(
        &mut self,
        device: &Device,
        width: u32,
        height: u32,
        pixels: &[u8],
        linear: bool,
    ) -> Result<()> {
        let f = &device.f;
        let d = device.raw;
        let image = VkImageCreateInfo {
            imageType: VK_IMAGE_TYPE_2D,
            format: VK_FORMAT_R8G8B8A8_UNORM,
            extent: VkExtent3D {
                width,
                height,
                depth: 1,
            },
            mipLevels: 1,
            arrayLayers: 1,
            samples: VK_SAMPLE_COUNT_1_BIT,
            tiling: VK_IMAGE_TILING_OPTIMAL,
            usage: VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT,
            sharingMode: VK_SHARING_MODE_EXCLUSIVE,
            initialLayout: VK_IMAGE_LAYOUT_UNDEFINED,
            ..VkImageCreateInfo::new()
        };
        check(
            unsafe { (f.vkCreateImage)(d, &image, ptr::null(), &mut self.atlas) },
            "vkCreateImage atlas",
        )?;
        let mut req = VkMemoryRequirements::default();
        unsafe {
            (f.vkGetImageMemoryRequirements)(d, self.atlas, &mut req);
        }
        let (memory_index, _) =
            device.memory_type(req.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, 0)?;
        let allocate = VkMemoryAllocateInfo {
            allocationSize: req.size,
            memoryTypeIndex: memory_index,
            ..VkMemoryAllocateInfo::new()
        };
        check(
            unsafe { (f.vkAllocateMemory)(d, &allocate, ptr::null(), &mut self.memory) },
            "vkAllocateMemory atlas",
        )?;
        check(
            unsafe { (f.vkBindImageMemory)(d, self.atlas, self.memory, 0) },
            "vkBindImageMemory atlas",
        )?;
        self.view = image_view(device, self.atlas, VK_FORMAT_R8G8B8A8_UNORM)?;
        self.upload(device, width, height, pixels)?;
        let filter = if linear {
            VK_FILTER_LINEAR
        } else {
            VK_FILTER_NEAREST
        };
        let sampler = VkSamplerCreateInfo {
            magFilter: filter,
            minFilter: filter,
            mipmapMode: VK_SAMPLER_MIPMAP_MODE_NEAREST,
            addressModeU: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
            addressModeV: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
            addressModeW: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
            maxAnisotropy: 1.0,
            compareOp: VK_COMPARE_OP_ALWAYS,
            borderColor: VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK,
            ..VkSamplerCreateInfo::new()
        };
        check(
            unsafe { (f.vkCreateSampler)(d, &sampler, ptr::null(), &mut self.sampler) },
            "vkCreateSampler",
        )?;
        let binding = VkDescriptorSetLayoutBinding {
            binding: 0,
            descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            descriptorCount: 1,
            stageFlags: VK_SHADER_STAGE_FRAGMENT_BIT,
            pImmutableSamplers: ptr::null(),
        };
        let info = VkDescriptorSetLayoutCreateInfo {
            bindingCount: 1,
            pBindings: &binding,
            ..VkDescriptorSetLayoutCreateInfo::new()
        };
        check(
            unsafe {
                (f.vkCreateDescriptorSetLayout)(d, &info, ptr::null(), &mut self.descriptor_layout)
            },
            "vkCreateDescriptorSetLayout",
        )?;
        let poolsize = VkDescriptorPoolSize {
            type_: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            descriptorCount: 1,
        };
        let pool = VkDescriptorPoolCreateInfo {
            maxSets: 1,
            poolSizeCount: 1,
            pPoolSizes: &poolsize,
            ..VkDescriptorPoolCreateInfo::new()
        };
        check(
            unsafe { (f.vkCreateDescriptorPool)(d, &pool, ptr::null(), &mut self.descriptor_pool) },
            "vkCreateDescriptorPool",
        )?;
        let allocate = VkDescriptorSetAllocateInfo {
            descriptorPool: self.descriptor_pool,
            descriptorSetCount: 1,
            pSetLayouts: &self.descriptor_layout,
            ..VkDescriptorSetAllocateInfo::new()
        };
        check(
            unsafe { (f.vkAllocateDescriptorSets)(d, &allocate, &mut self.descriptor) },
            "vkAllocateDescriptorSets",
        )?;
        let image = VkDescriptorImageInfo {
            sampler: self.sampler,
            imageView: self.view,
            imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        };
        let write = VkWriteDescriptorSet {
            dstSet: self.descriptor,
            dstBinding: 0,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            pImageInfo: &image,
            ..VkWriteDescriptorSet::new()
        };
        unsafe {
            (f.vkUpdateDescriptorSets)(d, 1, &write, 0, ptr::null());
        }
        let layout = VkPipelineLayoutCreateInfo {
            setLayoutCount: 1,
            pSetLayouts: &self.descriptor_layout,
            ..VkPipelineLayoutCreateInfo::new()
        };
        check(
            unsafe { (f.vkCreatePipelineLayout)(d, &layout, ptr::null(), &mut self.layout) },
            "vkCreatePipelineLayout",
        )?;
        Ok(())
    }
    fn upload(&self, device: &Device, width: u32, height: u32, pixels: &[u8]) -> Result<()> {
        let f = &device.f;
        let d = device.raw;
        let mut staging = Buffer::new(
            device,
            pixels.len(),
            VK_BUFFER_USAGE_TRANSFER_SRC_BIT,
            VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
        )?;
        let mut pool = 0;
        let mut ready = 0;
        let result = (|| {
            unsafe {
                staging.write(0, pixels);
            }
            staging.flush(device)?;
            pool = create_pool(device)?;
            let cmd = allocate_commands(device, pool, 1)?[0];
            ready = fence(device, false)?;
            let begin = VkCommandBufferBeginInfo {
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                ..VkCommandBufferBeginInfo::new()
            };
            check(
                unsafe { (f.vkBeginCommandBuffer)(cmd, &begin) },
                "vkBeginCommandBuffer upload",
            )?;
            let barrier = image_barrier(
                self.atlas,
                VK_IMAGE_LAYOUT_UNDEFINED,
                VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                0,
                VK_ACCESS_TRANSFER_WRITE_BIT,
            );
            unsafe {
                (f.vkCmdPipelineBarrier)(
                    cmd,
                    VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
                    VK_PIPELINE_STAGE_TRANSFER_BIT,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    1,
                    &barrier,
                );
                (f.vkCmdCopyBufferToImage)(
                    cmd,
                    staging.raw,
                    self.atlas,
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    1,
                    &region(width, height),
                );
                let barrier = image_barrier(
                    self.atlas,
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
                    VK_ACCESS_TRANSFER_WRITE_BIT,
                    VK_ACCESS_SHADER_READ_BIT,
                );
                (f.vkCmdPipelineBarrier)(
                    cmd,
                    VK_PIPELINE_STAGE_TRANSFER_BIT,
                    VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    1,
                    &barrier,
                );
            }
            check(
                unsafe { (f.vkEndCommandBuffer)(cmd) },
                "vkEndCommandBuffer upload",
            )?;
            let submit = VkSubmitInfo {
                commandBufferCount: 1,
                pCommandBuffers: &cmd,
                ..VkSubmitInfo::new()
            };
            check(
                unsafe { (f.vkQueueSubmit)(device.queue, 1, &submit, ready) },
                "vkQueueSubmit upload",
            )?;
            check(
                unsafe { (f.vkWaitForFences)(d, 1, &ready, 1, u64::MAX) },
                "vkWaitForFences upload",
            )
        })();
        // Initialization only; an error after submission cannot free resources
        // while the driver might still be using them.
        if result.is_err() {
            unsafe {
                (f.vkDeviceWaitIdle)(d);
            }
        }
        unsafe {
            if ready != 0 {
                (f.vkDestroyFence)(d, ready, ptr::null());
            }
            if pool != 0 {
                (f.vkDestroyCommandPool)(d, pool, ptr::null());
            }
        }
        staging.destroy(device);
        result
    }
    pub(crate) fn destroy(&mut self, device: &Device) {
        let f = &device.f;
        let d = device.raw;
        unsafe {
            if self.layout != 0 {
                (f.vkDestroyPipelineLayout)(d, self.layout, ptr::null());
            }
            if self.descriptor_pool != 0 {
                (f.vkDestroyDescriptorPool)(d, self.descriptor_pool, ptr::null());
            }
            if self.descriptor_layout != 0 {
                (f.vkDestroyDescriptorSetLayout)(d, self.descriptor_layout, ptr::null());
            }
            if self.sampler != 0 {
                (f.vkDestroySampler)(d, self.sampler, ptr::null());
            }
            if self.view != 0 {
                (f.vkDestroyImageView)(d, self.view, ptr::null());
            }
            if self.atlas != 0 {
                (f.vkDestroyImage)(d, self.atlas, ptr::null());
            }
            if self.memory != 0 {
                (f.vkFreeMemory)(d, self.memory, ptr::null());
            }
        }
        *self = Self::default();
    }
}

pub(crate) fn timeout_ns(duration: Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}
