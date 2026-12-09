//! Fixed-capacity, immutable command buffers for atlas-based 2D rendering.
use crate::{
    Error, Result, check,
    context::{Device, Instance, SurfaceTarget, enumerate, validation_errors},
    presentation::{FeedbackStatus, PresentationFeedback, SwapTiming},
    resources::*,
    vk::*,
};
use std::{
    ffi::CStr,
    ptr,
    time::{Duration, Instant},
};

/// NDC coordinates (right and down are positive), normalized atlas UVs and
/// straight-alpha RGBA tint. Size is the full width and height in NDC units.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Sprite {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub uv: [f32; 4],
    pub tint: [f32; 4],
}
const INDIRECT_BYTES: usize = 16;
const _: () = assert!(size_of::<Sprite>() == 48);
pub struct Atlas<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentMode {
    Fifo,
    Mailbox,
    Immediate,
}
impl PresentMode {
    fn raw(self) -> VkPresentModeKHR {
        match self {
            Self::Fifo => VK_PRESENT_MODE_FIFO_KHR,
            Self::Mailbox => VK_PRESENT_MODE_MAILBOX_KHR,
            Self::Immediate => VK_PRESENT_MODE_IMMEDIATE_KHR,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub width: u32,
    pub height: u32,
    pub max_sprites: usize,
    /// GPU submissions outstanding, not a count of presentation-engine images.
    pub frames_in_flight: u32,
    /// Requested WSI images; zero derives the count from frame slots and surface limits.
    pub requested_images: u32,
    pub present_mode: PresentMode,
    pub validation: bool,
    pub linear_filter: bool,
    /// Readback buffer and alternate commands allocated at initialization only.
    pub capture: bool,
    /// Optional GPU command-span telemetry, sampled after the slot fence.
    pub gpu_timing: bool,
    /// Optional driver-reported presentation stage timestamps.
    pub display_timing: bool,
    /// Use the optional modern presentation path without requiring timing collection.
    pub prefer_present_timing: bool,
    /// Optional minimum display duration (FIFO only, EXT_present_timing).
    pub relative_present_ns: u64,
    /// Experiment: select a distinct present queue in the graphics family.
    pub separate_present_queue: bool,
    pub clear_color: [f32; 4],
}
impl Default for Config {
    fn default() -> Self {
        Self {
            width: 960,
            height: 540,
            max_sprites: 8192,
            frames_in_flight: 1,
            requested_images: 0,
            present_mode: PresentMode::Mailbox,
            validation: false,
            linear_filter: false,
            capture: false,
            gpu_timing: false,
            display_timing: false,
            prefer_present_timing: true,
            relative_present_ns: 0,
            separate_present_queue: false,
            clear_color: [0.0, 0.0, 0.0, 1.0],
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredReason {
    FrameSlotInUse,
    SwapchainBusy,
    Suspended,
}
#[derive(Clone, Copy, Debug)]
pub struct FrameReport {
    pub id: u64,
    pub slot: usize,
    pub image: usize,
    pub suboptimal: bool,
    pub fence_wait_ns: u64,
    pub upload_ns: u64,
    pub acquire_ns: u64,
    pub submit_ns: u64,
    pub present_ns: u64,
    pub captured: bool,
    /// Completed previous frame in the same slot (if GPU timing supported).
    pub previous_gpu_ns: Option<u64>,
}
#[derive(Clone, Copy, Debug)]
pub enum FrameOutcome {
    /// Presentation request accepted, NOT an observation of physical scanout.
    Presented(FrameReport),
    Deferred {
        reason: DeferredReason,
        wait_ns: u64,
    },
    RebuildRequired {
        surface_lost: bool,
        submitted: bool,
    },
}
#[derive(Default)]
struct ImageSlot {
    image: VkImage,
    view: VkImageView,
    framebuffer: VkFramebuffer,
    // WSI owns the present wait until the same image is reacquired.
    render_done: VkSemaphore,
}
#[derive(Default)]
struct FrameSlot {
    fence: VkFence,
    acquired: VkSemaphore,
    upload: Buffer,
    capture: Buffer,
    queries: VkQueryPool,
    submitted: bool,
}
#[derive(Default)]
struct Swapchain {
    raw: VkSwapchainKHR,
    extent: VkExtent2D,
    format: VkFormat,
    mode: VkPresentModeKHR,
    pass: VkRenderPass,
    pipeline: VkPipeline,
    pool: VkCommandPool,
    images: Vec<ImageSlot>,
    slots: Vec<FrameSlot>,
    commands: Vec<VkCommandBuffer>,
    timing: SwapTiming,
}
fn pixel_bytes(width: u32, height: u32) -> Result<usize> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n <= isize::MAX as usize && n != 0)
        .ok_or(Error::Invalid("invalid image dimensions"))
}
impl Swapchain {
    fn build(
        &mut self,
        device: &Device,
        instance: &Instance,
        static_gpu: &StaticGpu,
        cfg: Config,
    ) -> Result<()> {
        let f = &device.f;
        let d = device.raw;
        let physical = device.physical;
        let surface = instance.surface;
        let mut caps = VkSurfaceCapabilitiesKHR::default();
        check(
            unsafe {
                (instance.f.vkGetPhysicalDeviceSurfaceCapabilitiesKHR)(physical, surface, &mut caps)
            },
            "surface capabilities",
        )?;
        let formats = enumerate("surface formats", |n, p| unsafe {
            (instance.f.vkGetPhysicalDeviceSurfaceFormatsKHR)(physical, surface, n, p)
        })?;
        let modes = enumerate("present modes", |n, p| unsafe {
            (instance.f.vkGetPhysicalDeviceSurfacePresentModesKHR)(physical, surface, n, p)
        })?;
        let formats: Vec<VkSurfaceFormatKHR> = formats;
        let modes: Vec<VkPresentModeKHR> = modes;
        let format = if formats.len() == 1 && formats[0].format == VK_FORMAT_UNDEFINED {
            VkSurfaceFormatKHR {
                format: VK_FORMAT_B8G8R8A8_UNORM,
                colorSpace: formats[0].colorSpace,
            }
        } else {
            [
                VK_FORMAT_B8G8R8A8_UNORM,
                VK_FORMAT_R8G8B8A8_UNORM,
                VK_FORMAT_B8G8R8A8_SRGB,
                VK_FORMAT_R8G8B8A8_SRGB,
            ]
            .into_iter()
            .find_map(|preferred| {
                formats.iter().copied().find(|v| {
                    v.format == preferred && v.colorSpace == VK_COLOR_SPACE_SRGB_NONLINEAR_KHR
                })
            })
            .ok_or(Error::Unavailable("8-bit RGBA swapchain format"))?
        };
        self.format = format.format;
        self.mode = if modes.contains(&cfg.present_mode.raw()) {
            cfg.present_mode.raw()
        } else {
            VK_PRESENT_MODE_FIFO_KHR
        };
        let extent = if caps.currentExtent.width != u32::MAX {
            caps.currentExtent
        } else {
            VkExtent2D {
                width: cfg
                    .width
                    .clamp(caps.minImageExtent.width, caps.maxImageExtent.width),
                height: cfg
                    .height
                    .clamp(caps.minImageExtent.height, caps.maxImageExtent.height),
            }
        };
        self.extent = extent;
        if extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        let bytes = pixel_bytes(extent.width, extent.height)?;
        let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT
            | if cfg.capture {
                VK_IMAGE_USAGE_TRANSFER_SRC_BIT
            } else {
                0
            };
        if caps.supportedUsageFlags & usage != usage {
            return Err(Error::Unavailable("requested swapchain image usage"));
        }
        let mut count = if cfg.requested_images == 0 {
            caps.minImageCount
                .saturating_add(1)
                .max(cfg.frames_in_flight + 1)
        } else {
            cfg.requested_images.max(caps.minImageCount)
        };
        if caps.maxImageCount != 0 {
            count = count.min(caps.maxImageCount);
        }
        let alpha = [
            VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
            VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR,
            VK_COMPOSITE_ALPHA_POST_MULTIPLIED_BIT_KHR,
            VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR,
        ]
        .into_iter()
        .find(|bit| caps.supportedCompositeAlpha & bit != 0)
        .ok_or(Error::Unavailable("surface composite alpha"))?;
        self.timing = SwapTiming::plan(
            device,
            instance,
            cfg.relative_present_ns,
            cfg.display_timing || cfg.relative_present_ns != 0,
            self.mode,
        )?;
        let info = VkSwapchainCreateInfoKHR {
            flags: self.timing.flags(),
            surface,
            minImageCount: count,
            imageFormat: format.format,
            imageColorSpace: format.colorSpace,
            imageExtent: extent,
            imageArrayLayers: 1,
            imageUsage: usage,
            imageSharingMode: VK_SHARING_MODE_EXCLUSIVE,
            preTransform: caps.currentTransform,
            compositeAlpha: alpha,
            presentMode: self.mode,
            clipped: 1,
            ..VkSwapchainCreateInfoKHR::new()
        };
        check(
            unsafe { (f.vkCreateSwapchainKHR)(d, &info, ptr::null(), &mut self.raw) },
            "vkCreateSwapchainKHR",
        )?;
        self.timing.initialize(device, self.raw)?;
        let images = enumerate("swapchain images", |n, p| unsafe {
            (f.vkGetSwapchainImagesKHR)(d, self.raw, n, p)
        })?;
        if images.is_empty() {
            return Err(Error::Unavailable("swapchain images"));
        }
        self.pass = render_pass(device, self.format)?;
        self.pipeline = pipeline(device, static_gpu.layout, self.pass, extent)?;
        for image in images {
            self.images.push(ImageSlot {
                image,
                ..ImageSlot::default()
            });
            let slot = self.images.last_mut().unwrap();
            slot.view = image_view(device, image, self.format)?;
            let info = VkFramebufferCreateInfo {
                renderPass: self.pass,
                attachmentCount: 1,
                pAttachments: &slot.view,
                width: extent.width,
                height: extent.height,
                layers: 1,
                ..VkFramebufferCreateInfo::new()
            };
            check(
                unsafe { (f.vkCreateFramebuffer)(d, &info, ptr::null(), &mut slot.framebuffer) },
                "vkCreateFramebuffer",
            )?;
            slot.render_done = semaphore(device)?;
        }
        for _ in 0..cfg.frames_in_flight {
            self.slots.push(FrameSlot::default());
            let slot = self.slots.last_mut().unwrap();
            slot.fence = fence(device, true)?;
            slot.acquired = semaphore(device)?;
            if cfg.gpu_timing && device.timestamp_bits != 0 {
                let info = VkQueryPoolCreateInfo {
                    queryType: VK_QUERY_TYPE_TIMESTAMP,
                    queryCount: 2,
                    ..VkQueryPoolCreateInfo::new()
                };
                check(
                    unsafe { (f.vkCreateQueryPool)(d, &info, ptr::null(), &mut slot.queries) },
                    "vkCreateQueryPool",
                )?;
            }
            slot.upload = Buffer::new(
                device,
                INDIRECT_BYTES + cfg.max_sprites * size_of::<Sprite>(),
                VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT | VK_BUFFER_USAGE_VERTEX_BUFFER_BIT,
                VK_MEMORY_PROPERTY_HOST_COHERENT_BIT | VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT,
            )?;
            // Touch the full bounded upload capacity before gameplay, not
            // during a sudden dense chart frame.
            unsafe {
                ptr::write_bytes(slot.upload.mapped, 0, slot.upload.size);
            }
            slot.upload.flush(device)?;
            if cfg.capture {
                slot.capture = Buffer::new(
                    device,
                    bytes,
                    VK_BUFFER_USAGE_TRANSFER_DST_BIT,
                    VK_MEMORY_PROPERTY_HOST_CACHED_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                )?;
            }
        }
        let variants = if cfg.capture { 2 } else { 1 };
        self.pool = create_pool(device)?;
        self.commands = allocate_commands(
            device,
            self.pool,
            self.images.len() * self.slots.len() * variants,
        )?;
        for (index, &command) in self.commands.iter().enumerate() {
            let slot = &self.slots[index / (self.images.len() * variants)];
            let image = &self.images[(index / variants) % self.images.len()];
            self.record(
                device,
                static_gpu,
                command,
                slot,
                image,
                cfg.clear_color,
                variants == 2 && index % 2 == 1,
            )?;
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn record(
        &self,
        device: &Device,
        gpu: &StaticGpu,
        cmd: VkCommandBuffer,
        slot: &FrameSlot,
        image: &ImageSlot,
        color: [f32; 4],
        capture: bool,
    ) -> Result<()> {
        let f = &device.f;
        check(
            unsafe { (f.vkBeginCommandBuffer)(cmd, &VkCommandBufferBeginInfo::new()) },
            "vkBeginCommandBuffer",
        )?;
        let clear = VkClearValue {
            color: VkClearColorValue { float32: color },
        };
        let begin = VkRenderPassBeginInfo {
            renderPass: self.pass,
            framebuffer: image.framebuffer,
            renderArea: VkRect2D {
                offset: VkOffset2D { x: 0, y: 0 },
                extent: self.extent,
            },
            clearValueCount: 1,
            pClearValues: &clear,
            ..VkRenderPassBeginInfo::new()
        };
        unsafe {
            if slot.queries != 0 {
                (f.vkCmdResetQueryPool)(cmd, slot.queries, 0, 2);
                (f.vkCmdWriteTimestamp)(cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, slot.queries, 0);
            }
            (f.vkCmdBeginRenderPass)(cmd, &begin, VK_SUBPASS_CONTENTS_INLINE);
            (f.vkCmdBindPipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, self.pipeline);
            (f.vkCmdBindDescriptorSets)(
                cmd,
                VK_PIPELINE_BIND_POINT_GRAPHICS,
                gpu.layout,
                0,
                1,
                &gpu.descriptor,
                0,
                ptr::null(),
            );
            (f.vkCmdBindVertexBuffers)(cmd, 0, 1, &slot.upload.raw, &(INDIRECT_BYTES as u64));
            (f.vkCmdDrawIndirect)(cmd, slot.upload.raw, 0, 1, INDIRECT_BYTES as u32);
            (f.vkCmdEndRenderPass)(cmd);
            if capture {
                let barrier = image_barrier(
                    image.image,
                    VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
                    VK_ACCESS_TRANSFER_READ_BIT,
                );
                (f.vkCmdPipelineBarrier)(
                    cmd,
                    VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
                    VK_PIPELINE_STAGE_TRANSFER_BIT,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    1,
                    &barrier,
                );
                (f.vkCmdCopyImageToBuffer)(
                    cmd,
                    image.image,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    slot.capture.raw,
                    1,
                    &region(self.extent.width, self.extent.height),
                );
                let buffer = VkBufferMemoryBarrier {
                    srcAccessMask: VK_ACCESS_TRANSFER_WRITE_BIT,
                    dstAccessMask: VK_ACCESS_HOST_READ_BIT,
                    srcQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                    dstQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                    buffer: slot.capture.raw,
                    offset: 0,
                    size: u64::MAX,
                    ..VkBufferMemoryBarrier::new()
                };
                (f.vkCmdPipelineBarrier)(
                    cmd,
                    VK_PIPELINE_STAGE_TRANSFER_BIT,
                    VK_PIPELINE_STAGE_HOST_BIT,
                    0,
                    0,
                    ptr::null(),
                    1,
                    &buffer,
                    0,
                    ptr::null(),
                );
                let barrier = image_barrier(
                    image.image,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
                    VK_ACCESS_TRANSFER_READ_BIT,
                    0,
                );
                (f.vkCmdPipelineBarrier)(
                    cmd,
                    VK_PIPELINE_STAGE_TRANSFER_BIT,
                    VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    1,
                    &barrier,
                );
            }
        }
        if slot.queries != 0 {
            unsafe {
                (f.vkCmdWriteTimestamp)(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, slot.queries, 1);
            }
        }
        check(unsafe { (f.vkEndCommandBuffer)(cmd) }, "vkEndCommandBuffer")
    }
    fn destroy(&mut self, device: &Device) {
        let f = &device.f;
        let d = device.raw;
        unsafe {
            if self.pool != 0 {
                (f.vkDestroyCommandPool)(d, self.pool, ptr::null());
            }
            if self.pipeline != 0 {
                (f.vkDestroyPipeline)(d, self.pipeline, ptr::null());
            }
            for image in &self.images {
                if image.framebuffer != 0 {
                    (f.vkDestroyFramebuffer)(d, image.framebuffer, ptr::null());
                }
                if image.view != 0 {
                    (f.vkDestroyImageView)(d, image.view, ptr::null());
                }
                if image.render_done != 0 {
                    (f.vkDestroySemaphore)(d, image.render_done, ptr::null());
                }
            }
            for slot in &mut self.slots {
                slot.upload.destroy(device);
                slot.capture.destroy(device);
                if slot.queries != 0 {
                    (f.vkDestroyQueryPool)(d, slot.queries, ptr::null());
                }
                if slot.fence != 0 {
                    (f.vkDestroyFence)(d, slot.fence, ptr::null());
                }
                if slot.acquired != 0 {
                    (f.vkDestroySemaphore)(d, slot.acquired, ptr::null());
                }
            }
            if self.pass != 0 {
                (f.vkDestroyRenderPass)(d, self.pass, ptr::null());
            }
            if self.raw != 0 {
                (f.vkDestroySwapchainKHR)(d, self.raw, ptr::null());
            }
        }
        *self = Self::default();
    }
}
fn render_pass(device: &Device, format: VkFormat) -> Result<VkRenderPass> {
    let attachment = VkAttachmentDescription {
        format,
        samples: VK_SAMPLE_COUNT_1_BIT,
        loadOp: VK_ATTACHMENT_LOAD_OP_CLEAR,
        storeOp: VK_ATTACHMENT_STORE_OP_STORE,
        stencilLoadOp: VK_ATTACHMENT_LOAD_OP_DONT_CARE,
        stencilStoreOp: VK_ATTACHMENT_STORE_OP_DONT_CARE,
        initialLayout: VK_IMAGE_LAYOUT_UNDEFINED,
        finalLayout: VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
        ..VkAttachmentDescription::default()
    };
    let reference = VkAttachmentReference {
        attachment: 0,
        layout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
    };
    let subpass = VkSubpassDescription {
        pipelineBindPoint: VK_PIPELINE_BIND_POINT_GRAPHICS,
        colorAttachmentCount: 1,
        pColorAttachments: &reference,
        ..VkSubpassDescription::default()
    };
    let dependency = VkSubpassDependency {
        srcSubpass: VK_SUBPASS_EXTERNAL,
        dstSubpass: 0,
        srcStageMask: VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
        dstStageMask: VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
        srcAccessMask: 0,
        dstAccessMask: VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
        dependencyFlags: VK_DEPENDENCY_BY_REGION_BIT,
    };
    let info = VkRenderPassCreateInfo {
        attachmentCount: 1,
        pAttachments: &attachment,
        subpassCount: 1,
        pSubpasses: &subpass,
        dependencyCount: 1,
        pDependencies: &dependency,
        ..VkRenderPassCreateInfo::new()
    };
    let mut pass = 0;
    check(
        unsafe { (device.f.vkCreateRenderPass)(device.raw, &info, ptr::null(), &mut pass) },
        "vkCreateRenderPass",
    )?;
    Ok(pass)
}
fn shader(device: &Device, bytes: &[u8]) -> Result<VkShaderModule> {
    let code: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let info = VkShaderModuleCreateInfo {
        codeSize: bytes.len(),
        pCode: code.as_ptr(),
        ..VkShaderModuleCreateInfo::new()
    };
    let mut shader = 0;
    check(
        unsafe { (device.f.vkCreateShaderModule)(device.raw, &info, ptr::null(), &mut shader) },
        "vkCreateShaderModule",
    )?;
    Ok(shader)
}
fn pipeline(
    device: &Device,
    layout: VkPipelineLayout,
    pass: VkRenderPass,
    extent: VkExtent2D,
) -> Result<VkPipeline> {
    let f = &device.f;
    let d = device.raw;
    let vert = shader(device, include_bytes!("../shaders/sprite.vert.spv"))?;
    let frag = match shader(device, include_bytes!("../shaders/sprite.frag.spv")) {
        Ok(v) => v,
        Err(e) => {
            unsafe {
                (f.vkDestroyShaderModule)(d, vert, ptr::null());
            }
            return Err(e);
        }
    };
    let stages = [
        VkPipelineShaderStageCreateInfo {
            stage: VK_SHADER_STAGE_VERTEX_BIT,
            module: vert,
            pName: c"main".as_ptr(),
            ..VkPipelineShaderStageCreateInfo::new()
        },
        VkPipelineShaderStageCreateInfo {
            stage: VK_SHADER_STAGE_FRAGMENT_BIT,
            module: frag,
            pName: c"main".as_ptr(),
            ..VkPipelineShaderStageCreateInfo::new()
        },
    ];
    let binding = VkVertexInputBindingDescription {
        binding: 0,
        stride: size_of::<Sprite>() as u32,
        inputRate: VK_VERTEX_INPUT_RATE_INSTANCE,
    };
    let attributes = [
        VkVertexInputAttributeDescription {
            location: 0,
            binding: 0,
            format: VK_FORMAT_R32G32_SFLOAT,
            offset: 0,
        },
        VkVertexInputAttributeDescription {
            location: 1,
            binding: 0,
            format: VK_FORMAT_R32G32_SFLOAT,
            offset: 8,
        },
        VkVertexInputAttributeDescription {
            location: 2,
            binding: 0,
            format: VK_FORMAT_R32G32B32A32_SFLOAT,
            offset: 16,
        },
        VkVertexInputAttributeDescription {
            location: 3,
            binding: 0,
            format: VK_FORMAT_R32G32B32A32_SFLOAT,
            offset: 32,
        },
    ];
    let input = VkPipelineVertexInputStateCreateInfo {
        vertexBindingDescriptionCount: 1,
        pVertexBindingDescriptions: &binding,
        vertexAttributeDescriptionCount: 4,
        pVertexAttributeDescriptions: attributes.as_ptr(),
        ..VkPipelineVertexInputStateCreateInfo::new()
    };
    let assembly = VkPipelineInputAssemblyStateCreateInfo {
        topology: VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,
        ..VkPipelineInputAssemblyStateCreateInfo::new()
    };
    let viewport = VkViewport {
        x: 0.,
        y: 0.,
        width: extent.width as f32,
        height: extent.height as f32,
        minDepth: 0.,
        maxDepth: 1.,
    };
    let scissor = VkRect2D {
        offset: VkOffset2D { x: 0, y: 0 },
        extent,
    };
    let view = VkPipelineViewportStateCreateInfo {
        viewportCount: 1,
        pViewports: &viewport,
        scissorCount: 1,
        pScissors: &scissor,
        ..VkPipelineViewportStateCreateInfo::new()
    };
    let raster = VkPipelineRasterizationStateCreateInfo {
        polygonMode: VK_POLYGON_MODE_FILL,
        cullMode: VK_CULL_MODE_NONE,
        frontFace: VK_FRONT_FACE_COUNTER_CLOCKWISE,
        lineWidth: 1.,
        ..VkPipelineRasterizationStateCreateInfo::new()
    };
    let samples = VkPipelineMultisampleStateCreateInfo {
        rasterizationSamples: VK_SAMPLE_COUNT_1_BIT,
        ..VkPipelineMultisampleStateCreateInfo::new()
    };
    let blend = VkPipelineColorBlendAttachmentState {
        blendEnable: 1,
        srcColorBlendFactor: VK_BLEND_FACTOR_SRC_ALPHA,
        dstColorBlendFactor: VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        colorBlendOp: VK_BLEND_OP_ADD,
        srcAlphaBlendFactor: VK_BLEND_FACTOR_ONE,
        dstAlphaBlendFactor: VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        alphaBlendOp: VK_BLEND_OP_ADD,
        colorWriteMask: VK_COLOR_COMPONENT_R_BIT
            | VK_COLOR_COMPONENT_G_BIT
            | VK_COLOR_COMPONENT_B_BIT
            | VK_COLOR_COMPONENT_A_BIT,
    };
    let blend_state = VkPipelineColorBlendStateCreateInfo {
        attachmentCount: 1,
        pAttachments: &blend,
        ..VkPipelineColorBlendStateCreateInfo::new()
    };
    let info = VkGraphicsPipelineCreateInfo {
        stageCount: 2,
        pStages: stages.as_ptr(),
        pVertexInputState: &input,
        pInputAssemblyState: &assembly,
        pViewportState: &view,
        pRasterizationState: &raster,
        pMultisampleState: &samples,
        pColorBlendState: &blend_state,
        layout,
        renderPass: pass,
        basePipelineIndex: -1,
        ..VkGraphicsPipelineCreateInfo::new()
    };
    let mut pipeline = 0;
    let result = check(
        unsafe { (f.vkCreateGraphicsPipelines)(d, 0, 1, &info, ptr::null(), &mut pipeline) },
        "vkCreateGraphicsPipelines",
    );
    unsafe {
        (f.vkDestroyShaderModule)(d, frag, ptr::null());
        (f.vkDestroyShaderModule)(d, vert, ptr::null());
    }
    if result.is_err() && pipeline != 0 {
        unsafe {
            (f.vkDestroyPipeline)(d, pipeline, ptr::null());
        }
    }
    result?;
    Ok(pipeline)
}
pub struct Renderer {
    swap: Swapchain,
    gpu: StaticGpu,
    device: Device,
    instance: Instance,
    config: Config,
    next_slot: usize,
    sequence: u64,
    swapchain_generation: u64,
    rebuild: Option<bool>,
    suspended: bool,
    poisoned: bool,
    validation_start: usize,
    capture: Option<(u64, usize)>,
}
impl Renderer {
    /// # Safety
    /// Native surface handles must remain valid and be exclusively owned for
    /// presentation by this renderer until it is dropped.
    pub unsafe fn new(target: SurfaceTarget, config: Config, atlas: Atlas<'_>) -> Result<Self> {
        if config.width == 0
            || config.height == 0
            || !(1..=3).contains(&config.frames_in_flight)
            || !(1..=1_000_000).contains(&config.max_sprites)
            || atlas.pixels.len() != pixel_bytes(atlas.width, atlas.height)?
        {
            return Err(Error::Invalid(
                "invalid dimensions, capacity, frame count or atlas",
            ));
        }
        let validation_start = validation_errors();
        let feedback = config.display_timing || config.relative_present_ns != 0;
        let timing = config.prefer_present_timing || feedback;
        let instance = unsafe { Instance::new(target, config.validation, timing) }?;
        let device = Device::new(
            &instance,
            config.linear_filter,
            timing,
            feedback,
            config.relative_present_ns != 0,
            config.separate_present_queue,
        )?;
        if atlas.width > device.properties.limits.maxImageDimension2D
            || atlas.height > device.properties.limits.maxImageDimension2D
        {
            return Err(Error::Invalid("atlas exceeds device limit"));
        }
        let mut renderer = Self {
            swap: Swapchain::default(),
            gpu: StaticGpu::default(),
            device,
            instance,
            config,
            next_slot: 0,
            sequence: 0,
            swapchain_generation: 1,
            rebuild: None,
            suspended: false,
            poisoned: false,
            validation_start,
            capture: None,
        };
        renderer.gpu.build(
            &renderer.device,
            atlas.width,
            atlas.height,
            atlas.pixels,
            config.linear_filter,
        )?;
        renderer
            .swap
            .build(&renderer.device, &renderer.instance, &renderer.gpu, config)?;
        renderer.suspended = renderer.swap.raw == 0;
        Ok(renderer)
    }
    pub fn device_name(&self) -> &str {
        unsafe { CStr::from_ptr(self.device.properties.deviceName.as_ptr()) }
            .to_str()
            .unwrap_or("unknown")
    }
    pub fn extent(&self) -> (u32, u32) {
        (self.swap.extent.width, self.swap.extent.height)
    }
    pub fn image_count(&self) -> usize {
        self.swap.images.len()
    }
    pub fn gpu_timing_available(&self) -> bool {
        self.config.gpu_timing && self.device.timestamp_bits != 0
    }
    pub fn separate_present_queue(&self) -> bool {
        self.device.queue != self.device.present_queue
    }
    /// Explicit, non-waiting driver timing query. Call from the renderer
    /// owner thread, preferably outside the submit/present deadline.
    pub fn poll_display_feedback(&mut self, out: &mut [PresentationFeedback]) -> Result<usize> {
        let count = self.swap.timing.poll(&self.device, self.swap.raw, out)?;
        for record in &mut out[..count] {
            record.swapchain_generation = self.swapchain_generation;
        }
        Ok(count)
    }
    /// Optional stage-specific native-host clock correlation. Never called
    /// during draw; unsupported/absent clocks return an explicit outcome.
    pub fn calibrate_display_clock(
        &self,
        clock: crate::host_clock::HostClock,
        stage: crate::DisplayStage,
    ) -> Result<crate::CalibrationOutcome> {
        self.swap.timing.calibrate(
            &self.device,
            self.swap.raw,
            self.swapchain_generation,
            clock,
            stage,
        )
    }
    pub fn swapchain_generation(&self) -> u64 {
        self.swapchain_generation
    }
    pub fn display_feedback_status(&self) -> FeedbackStatus {
        self.swap.timing.status()
    }
    pub fn last_submission_id(&self) -> u64 {
        self.sequence
    }
    pub fn selected_mode(&self) -> PresentMode {
        match self.swap.mode {
            VK_PRESENT_MODE_MAILBOX_KHR => PresentMode::Mailbox,
            VK_PRESENT_MODE_IMMEDIATE_KHR => PresentMode::Immediate,
            _ => PresentMode::Fifo,
        }
    }
    pub fn validation_error_count(&self) -> usize {
        validation_errors().saturating_sub(self.validation_start)
    }
    /// Wait only at explicitly requested lifecycle boundaries. Never called in draw().
    pub fn wait_idle(&self) -> Result<()> {
        check(
            unsafe { (self.device.f.vkDeviceWaitIdle)(self.device.raw) },
            "vkDeviceWaitIdle",
        )
    }
    /// Explicit lifecycle operation: may block and allocate. Zero extent suspends rendering.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            self.suspended = true;
            return Ok(());
        }
        if self.poisoned || self.rebuild == Some(true) {
            return Err(Error::Invalid("renderer must be recreated"));
        }
        self.wait_idle()?;
        self.capture = None;
        self.swap.destroy(&self.device);
        self.config.width = width;
        self.config.height = height;
        self.next_slot = 0;
        self.suspended = false;
        self.rebuild = Some(false);
        match self
            .swap
            .build(&self.device, &self.instance, &self.gpu, self.config)
        {
            Ok(()) => {
                self.rebuild = None;
                self.suspended = self.swap.raw == 0;
                self.swapchain_generation = self.swapchain_generation.wrapping_add(1);
                Ok(())
            }
            Err(e) => {
                self.swap.destroy(&self.device);
                Err(e)
            }
        }
    }
    /// Submits the latest caller-sampled scene. Only pre-acquire waits have a
    /// bounded timeout. Driver submission/presentation calls cannot be timed out
    /// by Vulkan 1.0; telemetry records their cost rather than hiding it.
    pub fn draw(
        &mut self,
        sprites: &[Sprite],
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        if self.poisoned {
            return Err(Error::Invalid("renderer must be recreated"));
        }
        if self.suspended {
            return Ok(FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                wait_ns: 0,
            });
        }
        if let Some(surface_lost) = self.rebuild {
            return Ok(FrameOutcome::RebuildRequired {
                surface_lost,
                submitted: false,
            });
        }
        if sprites.len() > self.config.max_sprites || (capture && !self.config.capture) {
            return Err(Error::Invalid("sprite capacity or capture unavailable"));
        }
        let f = &self.device.f;
        let d = self.device.raw;
        let slot_idx = self.next_slot;
        let slot = &mut self.swap.slots[slot_idx];
        let start = Instant::now();
        let mut result = unsafe { (f.vkGetFenceStatus)(d, slot.fence) };
        if result == VK_NOT_READY {
            let left = timeout_ns(deadline.saturating_duration_since(Instant::now()));
            result = if left == 0 {
                VK_TIMEOUT
            } else {
                unsafe { (f.vkWaitForFences)(d, 1, &slot.fence, 1, left) }
            };
            if result == VK_TIMEOUT {
                return Ok(FrameOutcome::Deferred {
                    reason: DeferredReason::FrameSlotInUse,
                    wait_ns: timeout_ns(start.elapsed()),
                });
            }
        }
        if result != VK_SUCCESS {
            self.poisoned = true;
            check(result, "frame slot fence")?;
        }
        let fence_wait_ns = timeout_ns(start.elapsed());
        let previous_gpu_ns = if slot.queries != 0 && slot.submitted {
            let mut ticks = [0u64; 2];
            let result = unsafe {
                (f.vkGetQueryPoolResults)(
                    d,
                    slot.queries,
                    0,
                    2,
                    size_of_val(&ticks),
                    ticks.as_mut_ptr().cast(),
                    8,
                    VK_QUERY_RESULT_64_BIT,
                )
            };
            match result {
                VK_SUCCESS => Some(timestamp_duration(
                    ticks,
                    self.device.timestamp_bits,
                    self.device.properties.limits.timestampPeriod,
                )),
                VK_NOT_READY => None,
                _ => {
                    self.poisoned = true;
                    return Err(Error::Vulkan {
                        operation: "vkGetQueryPoolResults",
                        code: result,
                    });
                }
            }
        } else {
            None
        };
        if self.capture.is_some_and(|(_, s)| s == slot_idx) {
            self.capture = None;
        }
        let start = Instant::now();
        unsafe {
            slot.upload.write(0, &[6u32, sprites.len() as u32, 0, 0]);
            slot.upload.write(INDIRECT_BYTES, sprites);
        }
        if let Err(e) = slot.upload.flush(&self.device) {
            self.poisoned = true;
            return Err(e);
        }
        let upload_ns = timeout_ns(start.elapsed());
        let start = Instant::now();
        let mut image_idx = 0u32;
        let acquired = unsafe {
            (f.vkAcquireNextImageKHR)(
                d,
                self.swap.raw,
                timeout_ns(deadline.saturating_duration_since(start)),
                slot.acquired,
                0,
                &mut image_idx,
            )
        };
        let acquire_ns = timeout_ns(start.elapsed());
        match acquired {
            VK_TIMEOUT | VK_NOT_READY => {
                return Ok(FrameOutcome::Deferred {
                    reason: DeferredReason::SwapchainBusy,
                    wait_ns: acquire_ns,
                });
            }
            VK_ERROR_OUT_OF_DATE_KHR | VK_ERROR_SURFACE_LOST_KHR => {
                let surface_lost = acquired == VK_ERROR_SURFACE_LOST_KHR;
                self.rebuild = Some(surface_lost);
                return Ok(FrameOutcome::RebuildRequired {
                    surface_lost,
                    submitted: false,
                });
            }
            VK_SUCCESS | VK_SUBOPTIMAL_KHR => {}
            _ => {
                self.poisoned = true;
                return Err(Error::Vulkan {
                    operation: "vkAcquireNextImageKHR",
                    code: acquired,
                });
            }
        }
        // From here, acquisition MUST be consumed or the renderer retired.
        let image_idx = image_idx as usize;
        let image = &self.swap.images[image_idx];
        let variants = if self.config.capture { 2 } else { 1 };
        let command = self.swap.commands
            [(slot_idx * self.swap.images.len() + image_idx) * variants + usize::from(capture)];
        let stage = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
        let submit = VkSubmitInfo {
            waitSemaphoreCount: 1,
            pWaitSemaphores: &slot.acquired,
            pWaitDstStageMask: &stage,
            commandBufferCount: 1,
            pCommandBuffers: &command,
            signalSemaphoreCount: 1,
            pSignalSemaphores: &image.render_done,
            ..VkSubmitInfo::new()
        };
        let start = Instant::now();
        self.poisoned = true;
        check(
            unsafe { (f.vkResetFences)(d, 1, &slot.fence) },
            "vkResetFences",
        )?;
        check(
            unsafe { (f.vkQueueSubmit)(self.device.queue, 1, &submit, slot.fence) },
            "vkQueueSubmit",
        )?;
        let submit_ns = timeout_ns(start.elapsed());
        slot.submitted = true;
        self.sequence = self.sequence.wrapping_add(1);
        self.next_slot = (slot_idx + 1) % self.swap.slots.len();
        if capture {
            self.capture = Some((self.sequence, slot_idx));
        }
        let idx = image_idx as u32;
        let present = VkPresentInfoKHR {
            waitSemaphoreCount: 1,
            pWaitSemaphores: &image.render_done,
            swapchainCount: 1,
            pSwapchains: &self.swap.raw,
            pImageIndices: &idx,
            ..VkPresentInfoKHR::new()
        };
        let start = Instant::now();
        let presented = self
            .swap
            .timing
            .present(&self.device, &present, self.sequence);
        let present_ns = timeout_ns(start.elapsed());
        match presented {
            VK_SUCCESS | VK_SUBOPTIMAL_KHR => {
                self.poisoned = false;
            }
            VK_ERROR_OUT_OF_DATE_KHR | VK_ERROR_SURFACE_LOST_KHR => {
                let surface_lost = presented == VK_ERROR_SURFACE_LOST_KHR;
                self.poisoned = false;
                self.rebuild = Some(surface_lost);
                return Ok(FrameOutcome::RebuildRequired {
                    surface_lost,
                    submitted: true,
                });
            }
            _ => {
                return Err(Error::Vulkan {
                    operation: "vkQueuePresentKHR",
                    code: presented,
                });
            }
        }
        Ok(FrameOutcome::Presented(FrameReport {
            id: self.sequence,
            slot: slot_idx,
            image: image_idx,
            suboptimal: acquired == VK_SUBOPTIMAL_KHR || presented == VK_SUBOPTIMAL_KHR,
            fence_wait_ns,
            upload_ns,
            acquire_ns,
            submit_ns,
            present_ns,
            captured: capture,
            previous_gpu_ns,
        }))
    }
    /// Optional correctness probe, not part of the paced hot path. Returns raw
    /// 8-bit RGBA swapchain values (sRGB-encoded if the selected format is sRGB).
    pub fn capture_last(&self, report: FrameReport, timeout: Duration) -> Result<Vec<u8>> {
        if !report.captured || self.capture != Some((report.id, report.slot)) {
            return Err(Error::Invalid("capture expired or unavailable"));
        }
        let slot = &self.swap.slots[report.slot];
        check(
            unsafe {
                (self.device.f.vkWaitForFences)(
                    self.device.raw,
                    1,
                    &slot.fence,
                    1,
                    timeout_ns(timeout),
                )
            },
            "capture fence",
        )?;
        slot.capture.invalidate(&self.device)?;
        let mut pixels =
            unsafe { std::slice::from_raw_parts(slot.capture.mapped, slot.capture.size) }.to_vec();
        if matches!(
            self.swap.format,
            VK_FORMAT_B8G8R8A8_UNORM | VK_FORMAT_B8G8R8A8_SRGB
        ) {
            for p in pixels.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
        }
        Ok(pixels)
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.wait_idle();
        self.swap.destroy(&self.device);
        self.gpu.destroy(&self.device);
    }
}

fn timestamp_duration(ticks: [u64; 2], bits: u32, period: f32) -> u64 {
    if bits == 0 {
        return 0;
    }
    let mask = u64::MAX >> (64 - bits.min(64));
    (((ticks[1].wrapping_sub(ticks[0]) & mask) as f64) * f64::from(period)) as u64
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamp_wraparound() {
        assert_eq!(timestamp_duration([254, 3], 8, 2.), 10);
        assert_eq!(timestamp_duration([u64::MAX - 2, 4], 64, 1.), 7);
    }
}
