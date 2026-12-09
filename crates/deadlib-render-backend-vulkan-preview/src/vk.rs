//! Generated from Vulkan SDK registry vk.xml by tools/generate_vk.py.
//! Vulkan API declarations are the Khronos MIT-licensed ABI (see LICENSE-Vulkan-Headers).
#![allow(non_camel_case_types, non_snake_case, dead_code)]

pub(crate) type PFN_vkDebugUtilsMessengerCallbackEXT = Option<unsafe extern "system" fn(VkDebugUtilsMessageSeverityFlagBitsEXT, VkDebugUtilsMessageTypeFlagsEXT, *const VkDebugUtilsMessengerCallbackDataEXT, *mut core::ffi::c_void) -> VkBool32>;
pub(crate) type PFN_vkVoidFunction = *const core::ffi::c_void;
pub(crate) type VkAccessFlags = VkFlags;

#[repr(C)] pub(crate) struct VkAllocationCallbacks { _opaque: [u8; 0] }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkApplicationInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) pApplicationName: *const core::ffi::c_char,
    pub(crate) applicationVersion: u32,
    pub(crate) pEngineName: *const core::ffi::c_char,
    pub(crate) engineVersion: u32,
    pub(crate) apiVersion: u32,
}
impl Default for VkApplicationInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkApplicationInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_APPLICATION_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkAttachmentDescription {
    pub(crate) flags: VkAttachmentDescriptionFlags,
    pub(crate) format: VkFormat,
    pub(crate) samples: VkSampleCountFlagBits,
    pub(crate) loadOp: VkAttachmentLoadOp,
    pub(crate) storeOp: VkAttachmentStoreOp,
    pub(crate) stencilLoadOp: VkAttachmentLoadOp,
    pub(crate) stencilStoreOp: VkAttachmentStoreOp,
    pub(crate) initialLayout: VkImageLayout,
    pub(crate) finalLayout: VkImageLayout,
}
impl Default for VkAttachmentDescription { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkAttachmentDescriptionFlags = VkFlags;

pub(crate) type VkAttachmentLoadOp = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkAttachmentReference {
    pub(crate) attachment: u32,
    pub(crate) layout: VkImageLayout,
}
impl Default for VkAttachmentReference { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkAttachmentStoreOp = i32;

pub(crate) type VkBlendFactor = i32;

pub(crate) type VkBlendOp = i32;

pub(crate) type VkBool32 = u32;

pub(crate) type VkBorderColor = i32;

pub(crate) type VkBuffer = u64;

pub(crate) type VkBufferCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkBufferCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkBufferCreateFlags,
    pub(crate) size: VkDeviceSize,
    pub(crate) usage: VkBufferUsageFlags,
    pub(crate) sharingMode: VkSharingMode,
    pub(crate) queueFamilyIndexCount: u32,
    pub(crate) pQueueFamilyIndices: *const u32,
}
impl Default for VkBufferCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkBufferCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkBufferImageCopy {
    pub(crate) bufferOffset: VkDeviceSize,
    pub(crate) bufferRowLength: u32,
    pub(crate) bufferImageHeight: u32,
    pub(crate) imageSubresource: VkImageSubresourceLayers,
    pub(crate) imageOffset: VkOffset3D,
    pub(crate) imageExtent: VkExtent3D,
}
impl Default for VkBufferImageCopy { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkBufferMemoryBarrier {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) srcAccessMask: VkAccessFlags,
    pub(crate) dstAccessMask: VkAccessFlags,
    pub(crate) srcQueueFamilyIndex: u32,
    pub(crate) dstQueueFamilyIndex: u32,
    pub(crate) buffer: VkBuffer,
    pub(crate) offset: VkDeviceSize,
    pub(crate) size: VkDeviceSize,
}
impl Default for VkBufferMemoryBarrier { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkBufferMemoryBarrier { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER, ..Self::default() } } }

pub(crate) type VkBufferUsageFlags = VkFlags;

pub(crate) type VkBufferView = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkCalibratedTimestampInfoKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) timeDomain: VkTimeDomainKHR,
}
impl Default for VkCalibratedTimestampInfoKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkCalibratedTimestampInfoKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_KHR, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) union VkClearColorValue {
    pub(crate) float32: [f32; 4],
    pub(crate) int32: [i32; 4],
    pub(crate) uint32: [u32; 4],
}
impl Default for VkClearColorValue { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkClearDepthStencilValue {
    pub(crate) depth: f32,
    pub(crate) stencil: u32,
}
impl Default for VkClearDepthStencilValue { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) union VkClearValue {
    pub(crate) color: VkClearColorValue,
    pub(crate) depthStencil: VkClearDepthStencilValue,
}
impl Default for VkClearValue { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkColorComponentFlags = VkFlags;

pub(crate) type VkColorSpaceKHR = i32;

pub(crate) type VkCommandBuffer = *mut core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkCommandBufferAllocateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) commandPool: VkCommandPool,
    pub(crate) level: VkCommandBufferLevel,
    pub(crate) commandBufferCount: u32,
}
impl Default for VkCommandBufferAllocateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkCommandBufferAllocateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkCommandBufferBeginInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkCommandBufferUsageFlags,
    pub(crate) pInheritanceInfo: *const VkCommandBufferInheritanceInfo,
}
impl Default for VkCommandBufferBeginInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkCommandBufferBeginInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkCommandBufferInheritanceInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) renderPass: VkRenderPass,
    pub(crate) subpass: u32,
    pub(crate) framebuffer: VkFramebuffer,
    pub(crate) occlusionQueryEnable: VkBool32,
    pub(crate) queryFlags: VkQueryControlFlags,
    pub(crate) pipelineStatistics: VkQueryPipelineStatisticFlags,
}
impl Default for VkCommandBufferInheritanceInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkCommandBufferInheritanceInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_INHERITANCE_INFO, ..Self::default() } } }

pub(crate) type VkCommandBufferLevel = i32;

pub(crate) type VkCommandBufferUsageFlags = VkFlags;

pub(crate) type VkCommandPool = u64;

pub(crate) type VkCommandPoolCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkCommandPoolCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkCommandPoolCreateFlags,
    pub(crate) queueFamilyIndex: u32,
}
impl Default for VkCommandPoolCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkCommandPoolCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkCompareOp = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkComponentMapping {
    pub(crate) r: VkComponentSwizzle,
    pub(crate) g: VkComponentSwizzle,
    pub(crate) b: VkComponentSwizzle,
    pub(crate) a: VkComponentSwizzle,
}
impl Default for VkComponentMapping { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkComponentSwizzle = i32;

pub(crate) type VkCompositeAlphaFlagBitsKHR = u32;

pub(crate) type VkCompositeAlphaFlagsKHR = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkCopyDescriptorSet {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) srcSet: VkDescriptorSet,
    pub(crate) srcBinding: u32,
    pub(crate) srcArrayElement: u32,
    pub(crate) dstSet: VkDescriptorSet,
    pub(crate) dstBinding: u32,
    pub(crate) dstArrayElement: u32,
    pub(crate) descriptorCount: u32,
}
impl Default for VkCopyDescriptorSet { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkCopyDescriptorSet { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_COPY_DESCRIPTOR_SET, ..Self::default() } } }

pub(crate) type VkCullModeFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDebugUtilsLabelEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) pLabelName: *const core::ffi::c_char,
    pub(crate) color: [f32; 4],
}
impl Default for VkDebugUtilsLabelEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDebugUtilsLabelEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DEBUG_UTILS_LABEL_EXT, ..Self::default() } } }

pub(crate) type VkDebugUtilsMessageSeverityFlagBitsEXT = u32;

pub(crate) type VkDebugUtilsMessageSeverityFlagsEXT = VkFlags;

pub(crate) type VkDebugUtilsMessageTypeFlagsEXT = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDebugUtilsMessengerCallbackDataEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkDebugUtilsMessengerCallbackDataFlagsEXT,
    pub(crate) pMessageIdName: *const core::ffi::c_char,
    pub(crate) messageIdNumber: i32,
    pub(crate) pMessage: *const core::ffi::c_char,
    pub(crate) queueLabelCount: u32,
    pub(crate) pQueueLabels: *const VkDebugUtilsLabelEXT,
    pub(crate) cmdBufLabelCount: u32,
    pub(crate) pCmdBufLabels: *const VkDebugUtilsLabelEXT,
    pub(crate) objectCount: u32,
    pub(crate) pObjects: *const VkDebugUtilsObjectNameInfoEXT,
}
impl Default for VkDebugUtilsMessengerCallbackDataEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDebugUtilsMessengerCallbackDataEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CALLBACK_DATA_EXT, ..Self::default() } } }

pub(crate) type VkDebugUtilsMessengerCallbackDataFlagsEXT = VkFlags;

pub(crate) type VkDebugUtilsMessengerCreateFlagsEXT = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDebugUtilsMessengerCreateInfoEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkDebugUtilsMessengerCreateFlagsEXT,
    pub(crate) messageSeverity: VkDebugUtilsMessageSeverityFlagsEXT,
    pub(crate) messageType: VkDebugUtilsMessageTypeFlagsEXT,
    pub(crate) pfnUserCallback: PFN_vkDebugUtilsMessengerCallbackEXT,
    pub(crate) pUserData: *mut core::ffi::c_void,
}
impl Default for VkDebugUtilsMessengerCreateInfoEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDebugUtilsMessengerCreateInfoEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT, ..Self::default() } } }

pub(crate) type VkDebugUtilsMessengerEXT = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDebugUtilsObjectNameInfoEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) objectType: VkObjectType,
    pub(crate) objectHandle: u64,
    pub(crate) pObjectName: *const core::ffi::c_char,
}
impl Default for VkDebugUtilsObjectNameInfoEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDebugUtilsObjectNameInfoEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DEBUG_UTILS_OBJECT_NAME_INFO_EXT, ..Self::default() } } }

pub(crate) type VkDependencyFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorBufferInfo {
    pub(crate) buffer: VkBuffer,
    pub(crate) offset: VkDeviceSize,
    pub(crate) range: VkDeviceSize,
}
impl Default for VkDescriptorBufferInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorImageInfo {
    pub(crate) sampler: VkSampler,
    pub(crate) imageView: VkImageView,
    pub(crate) imageLayout: VkImageLayout,
}
impl Default for VkDescriptorImageInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkDescriptorPool = u64;

pub(crate) type VkDescriptorPoolCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorPoolCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkDescriptorPoolCreateFlags,
    pub(crate) maxSets: u32,
    pub(crate) poolSizeCount: u32,
    pub(crate) pPoolSizes: *const VkDescriptorPoolSize,
}
impl Default for VkDescriptorPoolCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDescriptorPoolCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorPoolSize {
    pub(crate) type_: VkDescriptorType,
    pub(crate) descriptorCount: u32,
}
impl Default for VkDescriptorPoolSize { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkDescriptorSet = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorSetAllocateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) descriptorPool: VkDescriptorPool,
    pub(crate) descriptorSetCount: u32,
    pub(crate) pSetLayouts: *const VkDescriptorSetLayout,
}
impl Default for VkDescriptorSetAllocateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDescriptorSetAllocateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, ..Self::default() } } }

pub(crate) type VkDescriptorSetLayout = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorSetLayoutBinding {
    pub(crate) binding: u32,
    pub(crate) descriptorType: VkDescriptorType,
    pub(crate) descriptorCount: u32,
    pub(crate) stageFlags: VkShaderStageFlags,
    pub(crate) pImmutableSamplers: *const VkSampler,
}
impl Default for VkDescriptorSetLayoutBinding { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkDescriptorSetLayoutCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDescriptorSetLayoutCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkDescriptorSetLayoutCreateFlags,
    pub(crate) bindingCount: u32,
    pub(crate) pBindings: *const VkDescriptorSetLayoutBinding,
}
impl Default for VkDescriptorSetLayoutCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDescriptorSetLayoutCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkDescriptorType = i32;

pub(crate) type VkDevice = *mut core::ffi::c_void;

pub(crate) type VkDeviceCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDeviceCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkDeviceCreateFlags,
    pub(crate) queueCreateInfoCount: u32,
    pub(crate) pQueueCreateInfos: *const VkDeviceQueueCreateInfo,
    pub(crate) enabledLayerCount: u32,
    pub(crate) ppEnabledLayerNames: *const *const core::ffi::c_char,
    pub(crate) enabledExtensionCount: u32,
    pub(crate) ppEnabledExtensionNames: *const *const core::ffi::c_char,
    pub(crate) pEnabledFeatures: *const VkPhysicalDeviceFeatures,
}
impl Default for VkDeviceCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDeviceCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkDeviceMemory = u64;

pub(crate) type VkDeviceQueueCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkDeviceQueueCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkDeviceQueueCreateFlags,
    pub(crate) queueFamilyIndex: u32,
    pub(crate) queueCount: u32,
    pub(crate) pQueuePriorities: *const f32,
}
impl Default for VkDeviceQueueCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkDeviceQueueCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkDeviceSize = u64;

pub(crate) type VkDynamicState = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkExtensionProperties {
    pub(crate) extensionName: [core::ffi::c_char; VK_MAX_EXTENSION_NAME_SIZE],
    pub(crate) specVersion: u32,
}
impl Default for VkExtensionProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkExtent2D {
    pub(crate) width: u32,
    pub(crate) height: u32,
}
impl Default for VkExtent2D { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkExtent3D {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth: u32,
}
impl Default for VkExtent3D { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkFence = u64;

pub(crate) type VkFenceCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkFenceCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkFenceCreateFlags,
}
impl Default for VkFenceCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkFenceCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkFilter = i32;

pub(crate) type VkFlags = u32;

pub(crate) type VkFormat = i32;

pub(crate) type VkFormatFeatureFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkFormatProperties {
    pub(crate) linearTilingFeatures: VkFormatFeatureFlags,
    pub(crate) optimalTilingFeatures: VkFormatFeatureFlags,
    pub(crate) bufferFeatures: VkFormatFeatureFlags,
}
impl Default for VkFormatProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkFramebuffer = u64;

pub(crate) type VkFramebufferCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkFramebufferCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkFramebufferCreateFlags,
    pub(crate) renderPass: VkRenderPass,
    pub(crate) attachmentCount: u32,
    pub(crate) pAttachments: *const VkImageView,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) layers: u32,
}
impl Default for VkFramebufferCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkFramebufferCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkFrontFace = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkGraphicsPipelineCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineCreateFlags,
    pub(crate) stageCount: u32,
    pub(crate) pStages: *const VkPipelineShaderStageCreateInfo,
    pub(crate) pVertexInputState: *const VkPipelineVertexInputStateCreateInfo,
    pub(crate) pInputAssemblyState: *const VkPipelineInputAssemblyStateCreateInfo,
    pub(crate) pTessellationState: *const VkPipelineTessellationStateCreateInfo,
    pub(crate) pViewportState: *const VkPipelineViewportStateCreateInfo,
    pub(crate) pRasterizationState: *const VkPipelineRasterizationStateCreateInfo,
    pub(crate) pMultisampleState: *const VkPipelineMultisampleStateCreateInfo,
    pub(crate) pDepthStencilState: *const VkPipelineDepthStencilStateCreateInfo,
    pub(crate) pColorBlendState: *const VkPipelineColorBlendStateCreateInfo,
    pub(crate) pDynamicState: *const VkPipelineDynamicStateCreateInfo,
    pub(crate) layout: VkPipelineLayout,
    pub(crate) renderPass: VkRenderPass,
    pub(crate) subpass: u32,
    pub(crate) basePipelineHandle: VkPipeline,
    pub(crate) basePipelineIndex: i32,
}
impl Default for VkGraphicsPipelineCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkGraphicsPipelineCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkImage = u64;

pub(crate) type VkImageAspectFlags = VkFlags;

pub(crate) type VkImageCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkImageCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkImageCreateFlags,
    pub(crate) imageType: VkImageType,
    pub(crate) format: VkFormat,
    pub(crate) extent: VkExtent3D,
    pub(crate) mipLevels: u32,
    pub(crate) arrayLayers: u32,
    pub(crate) samples: VkSampleCountFlagBits,
    pub(crate) tiling: VkImageTiling,
    pub(crate) usage: VkImageUsageFlags,
    pub(crate) sharingMode: VkSharingMode,
    pub(crate) queueFamilyIndexCount: u32,
    pub(crate) pQueueFamilyIndices: *const u32,
    pub(crate) initialLayout: VkImageLayout,
}
impl Default for VkImageCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkImageCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkImageLayout = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkImageMemoryBarrier {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) srcAccessMask: VkAccessFlags,
    pub(crate) dstAccessMask: VkAccessFlags,
    pub(crate) oldLayout: VkImageLayout,
    pub(crate) newLayout: VkImageLayout,
    pub(crate) srcQueueFamilyIndex: u32,
    pub(crate) dstQueueFamilyIndex: u32,
    pub(crate) image: VkImage,
    pub(crate) subresourceRange: VkImageSubresourceRange,
}
impl Default for VkImageMemoryBarrier { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkImageMemoryBarrier { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkImageSubresourceLayers {
    pub(crate) aspectMask: VkImageAspectFlags,
    pub(crate) mipLevel: u32,
    pub(crate) baseArrayLayer: u32,
    pub(crate) layerCount: u32,
}
impl Default for VkImageSubresourceLayers { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkImageSubresourceRange {
    pub(crate) aspectMask: VkImageAspectFlags,
    pub(crate) baseMipLevel: u32,
    pub(crate) levelCount: u32,
    pub(crate) baseArrayLayer: u32,
    pub(crate) layerCount: u32,
}
impl Default for VkImageSubresourceRange { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkImageTiling = i32;

pub(crate) type VkImageType = i32;

pub(crate) type VkImageUsageFlags = VkFlags;

pub(crate) type VkImageView = u64;

pub(crate) type VkImageViewCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkImageViewCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkImageViewCreateFlags,
    pub(crate) image: VkImage,
    pub(crate) viewType: VkImageViewType,
    pub(crate) format: VkFormat,
    pub(crate) components: VkComponentMapping,
    pub(crate) subresourceRange: VkImageSubresourceRange,
}
impl Default for VkImageViewCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkImageViewCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkImageViewType = i32;

pub(crate) type VkInstance = *mut core::ffi::c_void;

pub(crate) type VkInstanceCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkInstanceCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkInstanceCreateFlags,
    pub(crate) pApplicationInfo: *const VkApplicationInfo,
    pub(crate) enabledLayerCount: u32,
    pub(crate) ppEnabledLayerNames: *const *const core::ffi::c_char,
    pub(crate) enabledExtensionCount: u32,
    pub(crate) ppEnabledExtensionNames: *const *const core::ffi::c_char,
}
impl Default for VkInstanceCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkInstanceCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkLayerProperties {
    pub(crate) layerName: [core::ffi::c_char; VK_MAX_EXTENSION_NAME_SIZE],
    pub(crate) specVersion: u32,
    pub(crate) implementationVersion: u32,
    pub(crate) description: [core::ffi::c_char; VK_MAX_DESCRIPTION_SIZE],
}
impl Default for VkLayerProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkLogicOp = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkMappedMemoryRange {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) memory: VkDeviceMemory,
    pub(crate) offset: VkDeviceSize,
    pub(crate) size: VkDeviceSize,
}
impl Default for VkMappedMemoryRange { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkMappedMemoryRange { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkMemoryAllocateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) allocationSize: VkDeviceSize,
    pub(crate) memoryTypeIndex: u32,
}
impl Default for VkMemoryAllocateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkMemoryAllocateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkMemoryBarrier {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) srcAccessMask: VkAccessFlags,
    pub(crate) dstAccessMask: VkAccessFlags,
}
impl Default for VkMemoryBarrier { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkMemoryBarrier { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_MEMORY_BARRIER, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkMemoryHeap {
    pub(crate) size: VkDeviceSize,
    pub(crate) flags: VkMemoryHeapFlags,
}
impl Default for VkMemoryHeap { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkMemoryHeapFlags = VkFlags;

pub(crate) type VkMemoryMapFlags = VkFlags;

pub(crate) type VkMemoryPropertyFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkMemoryRequirements {
    pub(crate) size: VkDeviceSize,
    pub(crate) alignment: VkDeviceSize,
    pub(crate) memoryTypeBits: u32,
}
impl Default for VkMemoryRequirements { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkMemoryType {
    pub(crate) propertyFlags: VkMemoryPropertyFlags,
    pub(crate) heapIndex: u32,
}
impl Default for VkMemoryType { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkObjectType = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkOffset2D {
    pub(crate) x: i32,
    pub(crate) y: i32,
}
impl Default for VkOffset2D { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkOffset3D {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) z: i32,
}
impl Default for VkOffset3D { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPastPresentationTimingEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) presentId: u64,
    pub(crate) targetTime: u64,
    pub(crate) presentStageCount: u32,
    pub(crate) pPresentStages: *mut VkPresentStageTimeEXT,
    pub(crate) timeDomain: VkTimeDomainKHR,
    pub(crate) timeDomainId: u64,
    pub(crate) reportComplete: VkBool32,
}
impl Default for VkPastPresentationTimingEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPastPresentationTimingEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PAST_PRESENTATION_TIMING_EXT, ..Self::default() } } }

pub(crate) type VkPastPresentationTimingFlagsEXT = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPastPresentationTimingGOOGLE {
    pub(crate) presentID: u32,
    pub(crate) desiredPresentTime: u64,
    pub(crate) actualPresentTime: u64,
    pub(crate) earliestPresentTime: u64,
    pub(crate) presentMargin: u64,
}
impl Default for VkPastPresentationTimingGOOGLE { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPastPresentationTimingInfoEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPastPresentationTimingFlagsEXT,
    pub(crate) swapchain: VkSwapchainKHR,
}
impl Default for VkPastPresentationTimingInfoEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPastPresentationTimingInfoEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PAST_PRESENTATION_TIMING_INFO_EXT, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPastPresentationTimingPropertiesEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) timingPropertiesCounter: u64,
    pub(crate) timeDomainsCounter: u64,
    pub(crate) presentationTimingCount: u32,
    pub(crate) pPresentationTimings: *mut VkPastPresentationTimingEXT,
}
impl Default for VkPastPresentationTimingPropertiesEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPastPresentationTimingPropertiesEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PAST_PRESENTATION_TIMING_PROPERTIES_EXT, ..Self::default() } } }

pub(crate) type VkPhysicalDevice = *mut core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceFeatures {
    pub(crate) robustBufferAccess: VkBool32,
    pub(crate) fullDrawIndexUint32: VkBool32,
    pub(crate) imageCubeArray: VkBool32,
    pub(crate) independentBlend: VkBool32,
    pub(crate) geometryShader: VkBool32,
    pub(crate) tessellationShader: VkBool32,
    pub(crate) sampleRateShading: VkBool32,
    pub(crate) dualSrcBlend: VkBool32,
    pub(crate) logicOp: VkBool32,
    pub(crate) multiDrawIndirect: VkBool32,
    pub(crate) drawIndirectFirstInstance: VkBool32,
    pub(crate) depthClamp: VkBool32,
    pub(crate) depthBiasClamp: VkBool32,
    pub(crate) fillModeNonSolid: VkBool32,
    pub(crate) depthBounds: VkBool32,
    pub(crate) wideLines: VkBool32,
    pub(crate) largePoints: VkBool32,
    pub(crate) alphaToOne: VkBool32,
    pub(crate) multiViewport: VkBool32,
    pub(crate) samplerAnisotropy: VkBool32,
    pub(crate) textureCompressionETC2: VkBool32,
    pub(crate) textureCompressionASTC_LDR: VkBool32,
    pub(crate) textureCompressionBC: VkBool32,
    pub(crate) occlusionQueryPrecise: VkBool32,
    pub(crate) pipelineStatisticsQuery: VkBool32,
    pub(crate) vertexPipelineStoresAndAtomics: VkBool32,
    pub(crate) fragmentStoresAndAtomics: VkBool32,
    pub(crate) shaderTessellationAndGeometryPointSize: VkBool32,
    pub(crate) shaderImageGatherExtended: VkBool32,
    pub(crate) shaderStorageImageExtendedFormats: VkBool32,
    pub(crate) shaderStorageImageMultisample: VkBool32,
    pub(crate) shaderStorageImageReadWithoutFormat: VkBool32,
    pub(crate) shaderStorageImageWriteWithoutFormat: VkBool32,
    pub(crate) shaderUniformBufferArrayDynamicIndexing: VkBool32,
    pub(crate) shaderSampledImageArrayDynamicIndexing: VkBool32,
    pub(crate) shaderStorageBufferArrayDynamicIndexing: VkBool32,
    pub(crate) shaderStorageImageArrayDynamicIndexing: VkBool32,
    pub(crate) shaderClipDistance: VkBool32,
    pub(crate) shaderCullDistance: VkBool32,
    pub(crate) shaderFloat64: VkBool32,
    pub(crate) shaderInt64: VkBool32,
    pub(crate) shaderInt16: VkBool32,
    pub(crate) shaderResourceResidency: VkBool32,
    pub(crate) shaderResourceMinLod: VkBool32,
    pub(crate) sparseBinding: VkBool32,
    pub(crate) sparseResidencyBuffer: VkBool32,
    pub(crate) sparseResidencyImage2D: VkBool32,
    pub(crate) sparseResidencyImage3D: VkBool32,
    pub(crate) sparseResidency2Samples: VkBool32,
    pub(crate) sparseResidency4Samples: VkBool32,
    pub(crate) sparseResidency8Samples: VkBool32,
    pub(crate) sparseResidency16Samples: VkBool32,
    pub(crate) sparseResidencyAliased: VkBool32,
    pub(crate) variableMultisampleRate: VkBool32,
    pub(crate) inheritedQueries: VkBool32,
}
impl Default for VkPhysicalDeviceFeatures { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceFeatures2 {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) features: VkPhysicalDeviceFeatures,
}
impl Default for VkPhysicalDeviceFeatures2 { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPhysicalDeviceFeatures2 { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceLimits {
    pub(crate) maxImageDimension1D: u32,
    pub(crate) maxImageDimension2D: u32,
    pub(crate) maxImageDimension3D: u32,
    pub(crate) maxImageDimensionCube: u32,
    pub(crate) maxImageArrayLayers: u32,
    pub(crate) maxTexelBufferElements: u32,
    pub(crate) maxUniformBufferRange: u32,
    pub(crate) maxStorageBufferRange: u32,
    pub(crate) maxPushConstantsSize: u32,
    pub(crate) maxMemoryAllocationCount: u32,
    pub(crate) maxSamplerAllocationCount: u32,
    pub(crate) bufferImageGranularity: VkDeviceSize,
    pub(crate) sparseAddressSpaceSize: VkDeviceSize,
    pub(crate) maxBoundDescriptorSets: u32,
    pub(crate) maxPerStageDescriptorSamplers: u32,
    pub(crate) maxPerStageDescriptorUniformBuffers: u32,
    pub(crate) maxPerStageDescriptorStorageBuffers: u32,
    pub(crate) maxPerStageDescriptorSampledImages: u32,
    pub(crate) maxPerStageDescriptorStorageImages: u32,
    pub(crate) maxPerStageDescriptorInputAttachments: u32,
    pub(crate) maxPerStageResources: u32,
    pub(crate) maxDescriptorSetSamplers: u32,
    pub(crate) maxDescriptorSetUniformBuffers: u32,
    pub(crate) maxDescriptorSetUniformBuffersDynamic: u32,
    pub(crate) maxDescriptorSetStorageBuffers: u32,
    pub(crate) maxDescriptorSetStorageBuffersDynamic: u32,
    pub(crate) maxDescriptorSetSampledImages: u32,
    pub(crate) maxDescriptorSetStorageImages: u32,
    pub(crate) maxDescriptorSetInputAttachments: u32,
    pub(crate) maxVertexInputAttributes: u32,
    pub(crate) maxVertexInputBindings: u32,
    pub(crate) maxVertexInputAttributeOffset: u32,
    pub(crate) maxVertexInputBindingStride: u32,
    pub(crate) maxVertexOutputComponents: u32,
    pub(crate) maxTessellationGenerationLevel: u32,
    pub(crate) maxTessellationPatchSize: u32,
    pub(crate) maxTessellationControlPerVertexInputComponents: u32,
    pub(crate) maxTessellationControlPerVertexOutputComponents: u32,
    pub(crate) maxTessellationControlPerPatchOutputComponents: u32,
    pub(crate) maxTessellationControlTotalOutputComponents: u32,
    pub(crate) maxTessellationEvaluationInputComponents: u32,
    pub(crate) maxTessellationEvaluationOutputComponents: u32,
    pub(crate) maxGeometryShaderInvocations: u32,
    pub(crate) maxGeometryInputComponents: u32,
    pub(crate) maxGeometryOutputComponents: u32,
    pub(crate) maxGeometryOutputVertices: u32,
    pub(crate) maxGeometryTotalOutputComponents: u32,
    pub(crate) maxFragmentInputComponents: u32,
    pub(crate) maxFragmentOutputAttachments: u32,
    pub(crate) maxFragmentDualSrcAttachments: u32,
    pub(crate) maxFragmentCombinedOutputResources: u32,
    pub(crate) maxComputeSharedMemorySize: u32,
    pub(crate) maxComputeWorkGroupCount: [u32; 3],
    pub(crate) maxComputeWorkGroupInvocations: u32,
    pub(crate) maxComputeWorkGroupSize: [u32; 3],
    pub(crate) subPixelPrecisionBits: u32,
    pub(crate) subTexelPrecisionBits: u32,
    pub(crate) mipmapPrecisionBits: u32,
    pub(crate) maxDrawIndexedIndexValue: u32,
    pub(crate) maxDrawIndirectCount: u32,
    pub(crate) maxSamplerLodBias: f32,
    pub(crate) maxSamplerAnisotropy: f32,
    pub(crate) maxViewports: u32,
    pub(crate) maxViewportDimensions: [u32; 2],
    pub(crate) viewportBoundsRange: [f32; 2],
    pub(crate) viewportSubPixelBits: u32,
    pub(crate) minMemoryMapAlignment: usize,
    pub(crate) minTexelBufferOffsetAlignment: VkDeviceSize,
    pub(crate) minUniformBufferOffsetAlignment: VkDeviceSize,
    pub(crate) minStorageBufferOffsetAlignment: VkDeviceSize,
    pub(crate) minTexelOffset: i32,
    pub(crate) maxTexelOffset: u32,
    pub(crate) minTexelGatherOffset: i32,
    pub(crate) maxTexelGatherOffset: u32,
    pub(crate) minInterpolationOffset: f32,
    pub(crate) maxInterpolationOffset: f32,
    pub(crate) subPixelInterpolationOffsetBits: u32,
    pub(crate) maxFramebufferWidth: u32,
    pub(crate) maxFramebufferHeight: u32,
    pub(crate) maxFramebufferLayers: u32,
    pub(crate) framebufferColorSampleCounts: VkSampleCountFlags,
    pub(crate) framebufferDepthSampleCounts: VkSampleCountFlags,
    pub(crate) framebufferStencilSampleCounts: VkSampleCountFlags,
    pub(crate) framebufferNoAttachmentsSampleCounts: VkSampleCountFlags,
    pub(crate) maxColorAttachments: u32,
    pub(crate) sampledImageColorSampleCounts: VkSampleCountFlags,
    pub(crate) sampledImageIntegerSampleCounts: VkSampleCountFlags,
    pub(crate) sampledImageDepthSampleCounts: VkSampleCountFlags,
    pub(crate) sampledImageStencilSampleCounts: VkSampleCountFlags,
    pub(crate) storageImageSampleCounts: VkSampleCountFlags,
    pub(crate) maxSampleMaskWords: u32,
    pub(crate) timestampComputeAndGraphics: VkBool32,
    pub(crate) timestampPeriod: f32,
    pub(crate) maxClipDistances: u32,
    pub(crate) maxCullDistances: u32,
    pub(crate) maxCombinedClipAndCullDistances: u32,
    pub(crate) discreteQueuePriorities: u32,
    pub(crate) pointSizeRange: [f32; 2],
    pub(crate) lineWidthRange: [f32; 2],
    pub(crate) pointSizeGranularity: f32,
    pub(crate) lineWidthGranularity: f32,
    pub(crate) strictLines: VkBool32,
    pub(crate) standardSampleLocations: VkBool32,
    pub(crate) optimalBufferCopyOffsetAlignment: VkDeviceSize,
    pub(crate) optimalBufferCopyRowPitchAlignment: VkDeviceSize,
    pub(crate) nonCoherentAtomSize: VkDeviceSize,
}
impl Default for VkPhysicalDeviceLimits { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceMemoryProperties {
    pub(crate) memoryTypeCount: u32,
    pub(crate) memoryTypes: [VkMemoryType; VK_MAX_MEMORY_TYPES],
    pub(crate) memoryHeapCount: u32,
    pub(crate) memoryHeaps: [VkMemoryHeap; VK_MAX_MEMORY_HEAPS],
}
impl Default for VkPhysicalDeviceMemoryProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDevicePresentId2FeaturesKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) presentId2: VkBool32,
}
impl Default for VkPhysicalDevicePresentId2FeaturesKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPhysicalDevicePresentId2FeaturesKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PRESENT_ID_2_FEATURES_KHR, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDevicePresentTimingFeaturesEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) presentTiming: VkBool32,
    pub(crate) presentAtAbsoluteTime: VkBool32,
    pub(crate) presentAtRelativeTime: VkBool32,
}
impl Default for VkPhysicalDevicePresentTimingFeaturesEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPhysicalDevicePresentTimingFeaturesEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PRESENT_TIMING_FEATURES_EXT, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceProperties {
    pub(crate) apiVersion: u32,
    pub(crate) driverVersion: u32,
    pub(crate) vendorID: u32,
    pub(crate) deviceID: u32,
    pub(crate) deviceType: VkPhysicalDeviceType,
    pub(crate) deviceName: [core::ffi::c_char; VK_MAX_PHYSICAL_DEVICE_NAME_SIZE],
    pub(crate) pipelineCacheUUID: [u8; VK_UUID_SIZE],
    pub(crate) limits: VkPhysicalDeviceLimits,
    pub(crate) sparseProperties: VkPhysicalDeviceSparseProperties,
}
impl Default for VkPhysicalDeviceProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceSparseProperties {
    pub(crate) residencyStandard2DBlockShape: VkBool32,
    pub(crate) residencyStandard2DMultisampleBlockShape: VkBool32,
    pub(crate) residencyStandard3DBlockShape: VkBool32,
    pub(crate) residencyAlignedMipSize: VkBool32,
    pub(crate) residencyNonResidentStrict: VkBool32,
}
impl Default for VkPhysicalDeviceSparseProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPhysicalDeviceSurfaceInfo2KHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) surface: VkSurfaceKHR,
}
impl Default for VkPhysicalDeviceSurfaceInfo2KHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPhysicalDeviceSurfaceInfo2KHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SURFACE_INFO_2_KHR, ..Self::default() } } }

pub(crate) type VkPhysicalDeviceType = i32;

pub(crate) type VkPipeline = u64;

pub(crate) type VkPipelineBindPoint = i32;

pub(crate) type VkPipelineCache = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineColorBlendAttachmentState {
    pub(crate) blendEnable: VkBool32,
    pub(crate) srcColorBlendFactor: VkBlendFactor,
    pub(crate) dstColorBlendFactor: VkBlendFactor,
    pub(crate) colorBlendOp: VkBlendOp,
    pub(crate) srcAlphaBlendFactor: VkBlendFactor,
    pub(crate) dstAlphaBlendFactor: VkBlendFactor,
    pub(crate) alphaBlendOp: VkBlendOp,
    pub(crate) colorWriteMask: VkColorComponentFlags,
}
impl Default for VkPipelineColorBlendAttachmentState { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkPipelineColorBlendStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineColorBlendStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineColorBlendStateCreateFlags,
    pub(crate) logicOpEnable: VkBool32,
    pub(crate) logicOp: VkLogicOp,
    pub(crate) attachmentCount: u32,
    pub(crate) pAttachments: *const VkPipelineColorBlendAttachmentState,
    pub(crate) blendConstants: [f32; 4],
}
impl Default for VkPipelineColorBlendStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineColorBlendStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineCreateFlags = VkFlags;

pub(crate) type VkPipelineDepthStencilStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineDepthStencilStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineDepthStencilStateCreateFlags,
    pub(crate) depthTestEnable: VkBool32,
    pub(crate) depthWriteEnable: VkBool32,
    pub(crate) depthCompareOp: VkCompareOp,
    pub(crate) depthBoundsTestEnable: VkBool32,
    pub(crate) stencilTestEnable: VkBool32,
    pub(crate) front: VkStencilOpState,
    pub(crate) back: VkStencilOpState,
    pub(crate) minDepthBounds: f32,
    pub(crate) maxDepthBounds: f32,
}
impl Default for VkPipelineDepthStencilStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineDepthStencilStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineDynamicStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineDynamicStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineDynamicStateCreateFlags,
    pub(crate) dynamicStateCount: u32,
    pub(crate) pDynamicStates: *const VkDynamicState,
}
impl Default for VkPipelineDynamicStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineDynamicStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineInputAssemblyStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineInputAssemblyStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineInputAssemblyStateCreateFlags,
    pub(crate) topology: VkPrimitiveTopology,
    pub(crate) primitiveRestartEnable: VkBool32,
}
impl Default for VkPipelineInputAssemblyStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineInputAssemblyStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineLayout = u64;

pub(crate) type VkPipelineLayoutCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineLayoutCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineLayoutCreateFlags,
    pub(crate) setLayoutCount: u32,
    pub(crate) pSetLayouts: *const VkDescriptorSetLayout,
    pub(crate) pushConstantRangeCount: u32,
    pub(crate) pPushConstantRanges: *const VkPushConstantRange,
}
impl Default for VkPipelineLayoutCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineLayoutCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineMultisampleStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineMultisampleStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineMultisampleStateCreateFlags,
    pub(crate) rasterizationSamples: VkSampleCountFlagBits,
    pub(crate) sampleShadingEnable: VkBool32,
    pub(crate) minSampleShading: f32,
    pub(crate) pSampleMask: *const VkSampleMask,
    pub(crate) alphaToCoverageEnable: VkBool32,
    pub(crate) alphaToOneEnable: VkBool32,
}
impl Default for VkPipelineMultisampleStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineMultisampleStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineRasterizationStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineRasterizationStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineRasterizationStateCreateFlags,
    pub(crate) depthClampEnable: VkBool32,
    pub(crate) rasterizerDiscardEnable: VkBool32,
    pub(crate) polygonMode: VkPolygonMode,
    pub(crate) cullMode: VkCullModeFlags,
    pub(crate) frontFace: VkFrontFace,
    pub(crate) depthBiasEnable: VkBool32,
    pub(crate) depthBiasConstantFactor: f32,
    pub(crate) depthBiasClamp: f32,
    pub(crate) depthBiasSlopeFactor: f32,
    pub(crate) lineWidth: f32,
}
impl Default for VkPipelineRasterizationStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineRasterizationStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineShaderStageCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineShaderStageCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineShaderStageCreateFlags,
    pub(crate) stage: VkShaderStageFlagBits,
    pub(crate) module: VkShaderModule,
    pub(crate) pName: *const core::ffi::c_char,
    pub(crate) pSpecializationInfo: *const VkSpecializationInfo,
}
impl Default for VkPipelineShaderStageCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineShaderStageCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineStageFlagBits = u32;

pub(crate) type VkPipelineStageFlags = VkFlags;

pub(crate) type VkPipelineTessellationStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineTessellationStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineTessellationStateCreateFlags,
    pub(crate) patchControlPoints: u32,
}
impl Default for VkPipelineTessellationStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineTessellationStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_TESSELLATION_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineVertexInputStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineVertexInputStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineVertexInputStateCreateFlags,
    pub(crate) vertexBindingDescriptionCount: u32,
    pub(crate) pVertexBindingDescriptions: *const VkVertexInputBindingDescription,
    pub(crate) vertexAttributeDescriptionCount: u32,
    pub(crate) pVertexAttributeDescriptions: *const VkVertexInputAttributeDescription,
}
impl Default for VkPipelineVertexInputStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineVertexInputStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPipelineViewportStateCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPipelineViewportStateCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPipelineViewportStateCreateFlags,
    pub(crate) viewportCount: u32,
    pub(crate) pViewports: *const VkViewport,
    pub(crate) scissorCount: u32,
    pub(crate) pScissors: *const VkRect2D,
}
impl Default for VkPipelineViewportStateCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPipelineViewportStateCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkPolygonMode = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentId2KHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) swapchainCount: u32,
    pub(crate) pPresentIds: *const u64,
}
impl Default for VkPresentId2KHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPresentId2KHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PRESENT_ID_2_KHR, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentInfoKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) waitSemaphoreCount: u32,
    pub(crate) pWaitSemaphores: *const VkSemaphore,
    pub(crate) swapchainCount: u32,
    pub(crate) pSwapchains: *const VkSwapchainKHR,
    pub(crate) pImageIndices: *const u32,
    pub(crate) pResults: *mut VkResult,
}
impl Default for VkPresentInfoKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPresentInfoKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PRESENT_INFO_KHR, ..Self::default() } } }

pub(crate) type VkPresentModeKHR = i32;

pub(crate) type VkPresentStageFlagsEXT = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentStageTimeEXT {
    pub(crate) stage: VkPresentStageFlagsEXT,
    pub(crate) time: u64,
}
impl Default for VkPresentStageTimeEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentTimeGOOGLE {
    pub(crate) presentID: u32,
    pub(crate) desiredPresentTime: u64,
}
impl Default for VkPresentTimeGOOGLE { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentTimesInfoGOOGLE {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) swapchainCount: u32,
    pub(crate) pTimes: *const VkPresentTimeGOOGLE,
}
impl Default for VkPresentTimesInfoGOOGLE { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPresentTimesInfoGOOGLE { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PRESENT_TIMES_INFO_GOOGLE, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentTimingInfoEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkPresentTimingInfoFlagsEXT,
    pub(crate) targetTime: u64,
    pub(crate) timeDomainId: u64,
    pub(crate) presentStageQueries: VkPresentStageFlagsEXT,
    pub(crate) targetTimeDomainPresentStage: VkPresentStageFlagsEXT,
}
impl Default for VkPresentTimingInfoEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPresentTimingInfoEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PRESENT_TIMING_INFO_EXT, ..Self::default() } } }

pub(crate) type VkPresentTimingInfoFlagsEXT = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentTimingSurfaceCapabilitiesEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) presentTimingSupported: VkBool32,
    pub(crate) presentAtAbsoluteTimeSupported: VkBool32,
    pub(crate) presentAtRelativeTimeSupported: VkBool32,
    pub(crate) presentStageQueries: VkPresentStageFlagsEXT,
}
impl Default for VkPresentTimingSurfaceCapabilitiesEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPresentTimingSurfaceCapabilitiesEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PRESENT_TIMING_SURFACE_CAPABILITIES_EXT, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPresentTimingsInfoEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) swapchainCount: u32,
    pub(crate) pTimingInfos: *const VkPresentTimingInfoEXT,
}
impl Default for VkPresentTimingsInfoEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkPresentTimingsInfoEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_PRESENT_TIMINGS_INFO_EXT, ..Self::default() } } }

pub(crate) type VkPrimitiveTopology = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkPushConstantRange {
    pub(crate) stageFlags: VkShaderStageFlags,
    pub(crate) offset: u32,
    pub(crate) size: u32,
}
impl Default for VkPushConstantRange { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkQueryControlFlags = VkFlags;

pub(crate) type VkQueryPipelineStatisticFlags = VkFlags;

pub(crate) type VkQueryPool = u64;

pub(crate) type VkQueryPoolCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkQueryPoolCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkQueryPoolCreateFlags,
    pub(crate) queryType: VkQueryType,
    pub(crate) queryCount: u32,
    pub(crate) pipelineStatistics: VkQueryPipelineStatisticFlags,
}
impl Default for VkQueryPoolCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkQueryPoolCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkQueryResultFlags = VkFlags;

pub(crate) type VkQueryType = i32;

pub(crate) type VkQueue = *mut core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkQueueFamilyProperties {
    pub(crate) queueFlags: VkQueueFlags,
    pub(crate) queueCount: u32,
    pub(crate) timestampValidBits: u32,
    pub(crate) minImageTransferGranularity: VkExtent3D,
}
impl Default for VkQueueFamilyProperties { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkQueueFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkRect2D {
    pub(crate) offset: VkOffset2D,
    pub(crate) extent: VkExtent2D,
}
impl Default for VkRect2D { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkRefreshCycleDurationGOOGLE {
    pub(crate) refreshDuration: u64,
}
impl Default for VkRefreshCycleDurationGOOGLE { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkRenderPass = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkRenderPassBeginInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) renderPass: VkRenderPass,
    pub(crate) framebuffer: VkFramebuffer,
    pub(crate) renderArea: VkRect2D,
    pub(crate) clearValueCount: u32,
    pub(crate) pClearValues: *const VkClearValue,
}
impl Default for VkRenderPassBeginInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkRenderPassBeginInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO, ..Self::default() } } }

pub(crate) type VkRenderPassCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkRenderPassCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkRenderPassCreateFlags,
    pub(crate) attachmentCount: u32,
    pub(crate) pAttachments: *const VkAttachmentDescription,
    pub(crate) subpassCount: u32,
    pub(crate) pSubpasses: *const VkSubpassDescription,
    pub(crate) dependencyCount: u32,
    pub(crate) pDependencies: *const VkSubpassDependency,
}
impl Default for VkRenderPassCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkRenderPassCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkResult = i32;

pub(crate) type VkSampleCountFlagBits = u32;

pub(crate) type VkSampleCountFlags = VkFlags;

pub(crate) type VkSampleMask = u32;

pub(crate) type VkSampler = u64;

pub(crate) type VkSamplerAddressMode = i32;

pub(crate) type VkSamplerCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSamplerCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkSamplerCreateFlags,
    pub(crate) magFilter: VkFilter,
    pub(crate) minFilter: VkFilter,
    pub(crate) mipmapMode: VkSamplerMipmapMode,
    pub(crate) addressModeU: VkSamplerAddressMode,
    pub(crate) addressModeV: VkSamplerAddressMode,
    pub(crate) addressModeW: VkSamplerAddressMode,
    pub(crate) mipLodBias: f32,
    pub(crate) anisotropyEnable: VkBool32,
    pub(crate) maxAnisotropy: f32,
    pub(crate) compareEnable: VkBool32,
    pub(crate) compareOp: VkCompareOp,
    pub(crate) minLod: f32,
    pub(crate) maxLod: f32,
    pub(crate) borderColor: VkBorderColor,
    pub(crate) unnormalizedCoordinates: VkBool32,
}
impl Default for VkSamplerCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSamplerCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkSamplerMipmapMode = i32;

pub(crate) type VkSemaphore = u64;

pub(crate) type VkSemaphoreCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSemaphoreCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkSemaphoreCreateFlags,
}
impl Default for VkSemaphoreCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSemaphoreCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkShaderModule = u64;

pub(crate) type VkShaderModuleCreateFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkShaderModuleCreateInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkShaderModuleCreateFlags,
    pub(crate) codeSize: usize,
    pub(crate) pCode: *const u32,
}
impl Default for VkShaderModuleCreateInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkShaderModuleCreateInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, ..Self::default() } } }

pub(crate) type VkShaderStageFlagBits = u32;

pub(crate) type VkShaderStageFlags = VkFlags;

pub(crate) type VkSharingMode = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSpecializationInfo {
    pub(crate) mapEntryCount: u32,
    pub(crate) pMapEntries: *const VkSpecializationMapEntry,
    pub(crate) dataSize: usize,
    pub(crate) pData: *const core::ffi::c_void,
}
impl Default for VkSpecializationInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSpecializationMapEntry {
    pub(crate) constantID: u32,
    pub(crate) offset: u32,
    pub(crate) size: usize,
}
impl Default for VkSpecializationMapEntry { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkStencilOp = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkStencilOpState {
    pub(crate) failOp: VkStencilOp,
    pub(crate) passOp: VkStencilOp,
    pub(crate) depthFailOp: VkStencilOp,
    pub(crate) compareOp: VkCompareOp,
    pub(crate) compareMask: u32,
    pub(crate) writeMask: u32,
    pub(crate) reference: u32,
}
impl Default for VkStencilOpState { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkStructureType = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSubmitInfo {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) waitSemaphoreCount: u32,
    pub(crate) pWaitSemaphores: *const VkSemaphore,
    pub(crate) pWaitDstStageMask: *const VkPipelineStageFlags,
    pub(crate) commandBufferCount: u32,
    pub(crate) pCommandBuffers: *const VkCommandBuffer,
    pub(crate) signalSemaphoreCount: u32,
    pub(crate) pSignalSemaphores: *const VkSemaphore,
}
impl Default for VkSubmitInfo { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSubmitInfo { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SUBMIT_INFO, ..Self::default() } } }

pub(crate) type VkSubpassContents = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSubpassDependency {
    pub(crate) srcSubpass: u32,
    pub(crate) dstSubpass: u32,
    pub(crate) srcStageMask: VkPipelineStageFlags,
    pub(crate) dstStageMask: VkPipelineStageFlags,
    pub(crate) srcAccessMask: VkAccessFlags,
    pub(crate) dstAccessMask: VkAccessFlags,
    pub(crate) dependencyFlags: VkDependencyFlags,
}
impl Default for VkSubpassDependency { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSubpassDescription {
    pub(crate) flags: VkSubpassDescriptionFlags,
    pub(crate) pipelineBindPoint: VkPipelineBindPoint,
    pub(crate) inputAttachmentCount: u32,
    pub(crate) pInputAttachments: *const VkAttachmentReference,
    pub(crate) colorAttachmentCount: u32,
    pub(crate) pColorAttachments: *const VkAttachmentReference,
    pub(crate) pResolveAttachments: *const VkAttachmentReference,
    pub(crate) pDepthStencilAttachment: *const VkAttachmentReference,
    pub(crate) preserveAttachmentCount: u32,
    pub(crate) pPreserveAttachments: *const u32,
}
impl Default for VkSubpassDescription { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkSubpassDescriptionFlags = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSurfaceCapabilities2KHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) surfaceCapabilities: VkSurfaceCapabilitiesKHR,
}
impl Default for VkSurfaceCapabilities2KHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSurfaceCapabilities2KHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_2_KHR, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSurfaceCapabilitiesKHR {
    pub(crate) minImageCount: u32,
    pub(crate) maxImageCount: u32,
    pub(crate) currentExtent: VkExtent2D,
    pub(crate) minImageExtent: VkExtent2D,
    pub(crate) maxImageExtent: VkExtent2D,
    pub(crate) maxImageArrayLayers: u32,
    pub(crate) supportedTransforms: VkSurfaceTransformFlagsKHR,
    pub(crate) currentTransform: VkSurfaceTransformFlagBitsKHR,
    pub(crate) supportedCompositeAlpha: VkCompositeAlphaFlagsKHR,
    pub(crate) supportedUsageFlags: VkImageUsageFlags,
}
impl Default for VkSurfaceCapabilitiesKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSurfaceCapabilitiesPresentId2KHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) presentId2Supported: VkBool32,
}
impl Default for VkSurfaceCapabilitiesPresentId2KHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSurfaceCapabilitiesPresentId2KHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_PRESENT_ID_2_KHR, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSurfaceFormatKHR {
    pub(crate) format: VkFormat,
    pub(crate) colorSpace: VkColorSpaceKHR,
}
impl Default for VkSurfaceFormatKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkSurfaceKHR = u64;

pub(crate) type VkSurfaceTransformFlagBitsKHR = u32;

pub(crate) type VkSurfaceTransformFlagsKHR = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSwapchainCalibratedTimestampInfoEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) swapchain: VkSwapchainKHR,
    pub(crate) presentStage: VkPresentStageFlagsEXT,
    pub(crate) timeDomainId: u64,
}
impl Default for VkSwapchainCalibratedTimestampInfoEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSwapchainCalibratedTimestampInfoEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SWAPCHAIN_CALIBRATED_TIMESTAMP_INFO_EXT, ..Self::default() } } }

pub(crate) type VkSwapchainCreateFlagsKHR = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSwapchainCreateInfoKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkSwapchainCreateFlagsKHR,
    pub(crate) surface: VkSurfaceKHR,
    pub(crate) minImageCount: u32,
    pub(crate) imageFormat: VkFormat,
    pub(crate) imageColorSpace: VkColorSpaceKHR,
    pub(crate) imageExtent: VkExtent2D,
    pub(crate) imageArrayLayers: u32,
    pub(crate) imageUsage: VkImageUsageFlags,
    pub(crate) imageSharingMode: VkSharingMode,
    pub(crate) queueFamilyIndexCount: u32,
    pub(crate) pQueueFamilyIndices: *const u32,
    pub(crate) preTransform: VkSurfaceTransformFlagBitsKHR,
    pub(crate) compositeAlpha: VkCompositeAlphaFlagBitsKHR,
    pub(crate) presentMode: VkPresentModeKHR,
    pub(crate) clipped: VkBool32,
    pub(crate) oldSwapchain: VkSwapchainKHR,
}
impl Default for VkSwapchainCreateInfoKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSwapchainCreateInfoKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR, ..Self::default() } } }

pub(crate) type VkSwapchainKHR = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSwapchainTimeDomainPropertiesEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) timeDomainCount: u32,
    pub(crate) pTimeDomains: *mut VkTimeDomainKHR,
    pub(crate) pTimeDomainIds: *mut u64,
}
impl Default for VkSwapchainTimeDomainPropertiesEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSwapchainTimeDomainPropertiesEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SWAPCHAIN_TIME_DOMAIN_PROPERTIES_EXT, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkSwapchainTimingPropertiesEXT {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *mut core::ffi::c_void,
    pub(crate) refreshDuration: u64,
    pub(crate) refreshInterval: u64,
}
impl Default for VkSwapchainTimingPropertiesEXT { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkSwapchainTimingPropertiesEXT { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_SWAPCHAIN_TIMING_PROPERTIES_EXT, ..Self::default() } } }

pub(crate) type VkTimeDomainKHR = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkVertexInputAttributeDescription {
    pub(crate) location: u32,
    pub(crate) binding: u32,
    pub(crate) format: VkFormat,
    pub(crate) offset: u32,
}
impl Default for VkVertexInputAttributeDescription { fn default() -> Self { unsafe { core::mem::zeroed() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkVertexInputBindingDescription {
    pub(crate) binding: u32,
    pub(crate) stride: u32,
    pub(crate) inputRate: VkVertexInputRate,
}
impl Default for VkVertexInputBindingDescription { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkVertexInputRate = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkViewport {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) minDepth: f32,
    pub(crate) maxDepth: f32,
}
impl Default for VkViewport { fn default() -> Self { unsafe { core::mem::zeroed() } } }

pub(crate) type VkWaylandSurfaceCreateFlagsKHR = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkWaylandSurfaceCreateInfoKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkWaylandSurfaceCreateFlagsKHR,
    pub(crate) display: *mut core::ffi::c_void,
    pub(crate) surface: *mut core::ffi::c_void,
}
impl Default for VkWaylandSurfaceCreateInfoKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkWaylandSurfaceCreateInfoKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR, ..Self::default() } } }

pub(crate) type VkWin32SurfaceCreateFlagsKHR = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkWin32SurfaceCreateInfoKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkWin32SurfaceCreateFlagsKHR,
    pub(crate) hinstance: *mut core::ffi::c_void,
    pub(crate) hwnd: *mut core::ffi::c_void,
}
impl Default for VkWin32SurfaceCreateInfoKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkWin32SurfaceCreateInfoKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR, ..Self::default() } } }

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkWriteDescriptorSet {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) dstSet: VkDescriptorSet,
    pub(crate) dstBinding: u32,
    pub(crate) dstArrayElement: u32,
    pub(crate) descriptorCount: u32,
    pub(crate) descriptorType: VkDescriptorType,
    pub(crate) pImageInfo: *const VkDescriptorImageInfo,
    pub(crate) pBufferInfo: *const VkDescriptorBufferInfo,
    pub(crate) pTexelBufferView: *const VkBufferView,
}
impl Default for VkWriteDescriptorSet { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkWriteDescriptorSet { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, ..Self::default() } } }

pub(crate) type VkXlibSurfaceCreateFlagsKHR = VkFlags;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VkXlibSurfaceCreateInfoKHR {
    pub(crate) sType: VkStructureType,
    pub(crate) pNext: *const core::ffi::c_void,
    pub(crate) flags: VkXlibSurfaceCreateFlagsKHR,
    pub(crate) dpy: *mut core::ffi::c_void,
    pub(crate) window: core::ffi::c_ulong,
}
impl Default for VkXlibSurfaceCreateInfoKHR { fn default() -> Self { unsafe { core::mem::zeroed() } } }
impl VkXlibSurfaceCreateInfoKHR { pub(crate) fn new() -> Self { Self { sType: VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR, ..Self::default() } } }

pub(crate) const VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT: u32 = 256;
pub(crate) const VK_ACCESS_HOST_READ_BIT: u32 = 8192;
pub(crate) const VK_ACCESS_SHADER_READ_BIT: u32 = 32;
pub(crate) const VK_ACCESS_TRANSFER_READ_BIT: u32 = 2048;
pub(crate) const VK_ACCESS_TRANSFER_WRITE_BIT: u32 = 4096;
pub(crate) const VK_ATTACHMENT_LOAD_OP_CLEAR: i32 = 1;
pub(crate) const VK_ATTACHMENT_LOAD_OP_DONT_CARE: i32 = 2;
pub(crate) const VK_ATTACHMENT_STORE_OP_DONT_CARE: i32 = 1;
pub(crate) const VK_ATTACHMENT_STORE_OP_STORE: i32 = 0;
pub(crate) const VK_BLEND_FACTOR_ONE: i32 = 1;
pub(crate) const VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA: i32 = 7;
pub(crate) const VK_BLEND_FACTOR_SRC_ALPHA: i32 = 6;
pub(crate) const VK_BLEND_FACTOR_ZERO: i32 = 0;
pub(crate) const VK_BLEND_OP_ADD: i32 = 0;
pub(crate) const VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK: i32 = 0;
pub(crate) const VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT: u32 = 256;
pub(crate) const VK_BUFFER_USAGE_TRANSFER_DST_BIT: u32 = 2;
pub(crate) const VK_BUFFER_USAGE_TRANSFER_SRC_BIT: u32 = 1;
pub(crate) const VK_BUFFER_USAGE_VERTEX_BUFFER_BIT: u32 = 128;
pub(crate) const VK_COLOR_COMPONENT_A_BIT: u32 = 8;
pub(crate) const VK_COLOR_COMPONENT_B_BIT: u32 = 4;
pub(crate) const VK_COLOR_COMPONENT_G_BIT: u32 = 2;
pub(crate) const VK_COLOR_COMPONENT_R_BIT: u32 = 1;
pub(crate) const VK_COLOR_SPACE_SRGB_NONLINEAR_KHR: i32 = 0;
pub(crate) const VK_COMMAND_BUFFER_LEVEL_PRIMARY: i32 = 0;
pub(crate) const VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT: u32 = 1;
pub(crate) const VK_COMPARE_OP_ALWAYS: i32 = 7;
pub(crate) const VK_COMPONENT_SWIZZLE_IDENTITY: i32 = 0;
pub(crate) const VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR: u32 = 8;
pub(crate) const VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR: u32 = 1;
pub(crate) const VK_COMPOSITE_ALPHA_POST_MULTIPLIED_BIT_KHR: u32 = 4;
pub(crate) const VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR: u32 = 2;
pub(crate) const VK_CULL_MODE_NONE: u32 = 0;
pub(crate) const VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT: u32 = 4096;
pub(crate) const VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT: u32 = 256;
pub(crate) const VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT: u32 = 1;
pub(crate) const VK_DEBUG_UTILS_MESSAGE_TYPE_PERFORMANCE_BIT_EXT: u32 = 4;
pub(crate) const VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT: u32 = 2;
pub(crate) const VK_DEPENDENCY_BY_REGION_BIT: u32 = 1;
pub(crate) const VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER: i32 = 1;
pub(crate) const VK_ERROR_DEVICE_LOST: i32 = -4;
pub(crate) const VK_ERROR_OUT_OF_DATE_KHR: i32 = -1000001004;
pub(crate) const VK_ERROR_PRESENT_TIMING_QUEUE_FULL_EXT: i32 = -1000208000;
pub(crate) const VK_ERROR_SURFACE_LOST_KHR: i32 = -1000000000;
pub(crate) const VK_FENCE_CREATE_SIGNALED_BIT: u32 = 1;
pub(crate) const VK_FILTER_LINEAR: i32 = 1;
pub(crate) const VK_FILTER_NEAREST: i32 = 0;
pub(crate) const VK_FORMAT_B8G8R8A8_SRGB: i32 = 50;
pub(crate) const VK_FORMAT_B8G8R8A8_UNORM: i32 = 44;
pub(crate) const VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT: u32 = 1;
pub(crate) const VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT: u32 = 4096;
pub(crate) const VK_FORMAT_R32G32B32A32_SFLOAT: i32 = 109;
pub(crate) const VK_FORMAT_R32G32_SFLOAT: i32 = 103;
pub(crate) const VK_FORMAT_R8G8B8A8_SRGB: i32 = 43;
pub(crate) const VK_FORMAT_R8G8B8A8_UNORM: i32 = 37;
pub(crate) const VK_FORMAT_UNDEFINED: i32 = 0;
pub(crate) const VK_FRONT_FACE_COUNTER_CLOCKWISE: i32 = 0;
pub(crate) const VK_IMAGE_ASPECT_COLOR_BIT: u32 = 1;
pub(crate) const VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL: i32 = 2;
pub(crate) const VK_IMAGE_LAYOUT_PRESENT_SRC_KHR: i32 = 1000001002;
pub(crate) const VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL: i32 = 5;
pub(crate) const VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL: i32 = 7;
pub(crate) const VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL: i32 = 6;
pub(crate) const VK_IMAGE_LAYOUT_UNDEFINED: i32 = 0;
pub(crate) const VK_IMAGE_TILING_OPTIMAL: i32 = 0;
pub(crate) const VK_IMAGE_TYPE_2D: i32 = 1;
pub(crate) const VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT: u32 = 16;
pub(crate) const VK_IMAGE_USAGE_SAMPLED_BIT: u32 = 4;
pub(crate) const VK_IMAGE_USAGE_TRANSFER_DST_BIT: u32 = 2;
pub(crate) const VK_IMAGE_USAGE_TRANSFER_SRC_BIT: u32 = 1;
pub(crate) const VK_IMAGE_VIEW_TYPE_2D: i32 = 1;
pub(crate) const VK_INCOMPLETE: i32 = 5;
pub(crate) const VK_LOGIC_OP_COPY: i32 = 3;
pub(crate) const VK_MAX_DESCRIPTION_SIZE: usize = 256;
pub(crate) const VK_MAX_EXTENSION_NAME_SIZE: usize = 256;
pub(crate) const VK_MAX_MEMORY_HEAPS: usize = 16;
pub(crate) const VK_MAX_MEMORY_TYPES: usize = 32;
pub(crate) const VK_MAX_PHYSICAL_DEVICE_NAME_SIZE: usize = 256;
pub(crate) const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: u32 = 1;
pub(crate) const VK_MEMORY_PROPERTY_HOST_CACHED_BIT: u32 = 8;
pub(crate) const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: u32 = 4;
pub(crate) const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: u32 = 2;
pub(crate) const VK_NOT_READY: i32 = 1;
pub(crate) const VK_PHYSICAL_DEVICE_TYPE_CPU: i32 = 4;
pub(crate) const VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU: i32 = 2;
pub(crate) const VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: i32 = 1;
pub(crate) const VK_PIPELINE_BIND_POINT_GRAPHICS: i32 = 0;
pub(crate) const VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT: u32 = 8192;
pub(crate) const VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT: u32 = 1024;
pub(crate) const VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT: u32 = 128;
pub(crate) const VK_PIPELINE_STAGE_HOST_BIT: u32 = 16384;
pub(crate) const VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT: u32 = 1;
pub(crate) const VK_PIPELINE_STAGE_TRANSFER_BIT: u32 = 4096;
pub(crate) const VK_POLYGON_MODE_FILL: i32 = 0;
pub(crate) const VK_PRESENT_MODE_FIFO_KHR: i32 = 2;
pub(crate) const VK_PRESENT_MODE_FIFO_RELAXED_KHR: i32 = 3;
pub(crate) const VK_PRESENT_MODE_IMMEDIATE_KHR: i32 = 0;
pub(crate) const VK_PRESENT_MODE_MAILBOX_KHR: i32 = 1;
pub(crate) const VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_OUT_BIT_EXT: u32 = 4;
pub(crate) const VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_VISIBLE_BIT_EXT: u32 = 8;
pub(crate) const VK_PRESENT_STAGE_QUEUE_OPERATIONS_END_BIT_EXT: u32 = 1;
pub(crate) const VK_PRESENT_STAGE_REQUEST_DEQUEUED_BIT_EXT: u32 = 2;
pub(crate) const VK_PRESENT_TIMING_INFO_PRESENT_AT_RELATIVE_TIME_BIT_EXT: u32 = 1;
pub(crate) const VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST: i32 = 3;
pub(crate) const VK_QUERY_RESULT_64_BIT: u32 = 1;
pub(crate) const VK_QUERY_TYPE_TIMESTAMP: i32 = 2;
pub(crate) const VK_QUEUE_FAMILY_IGNORED: u32 = 4294967295;
pub(crate) const VK_QUEUE_GRAPHICS_BIT: u32 = 1;
pub(crate) const VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE: i32 = 2;
pub(crate) const VK_SAMPLER_MIPMAP_MODE_NEAREST: i32 = 0;
pub(crate) const VK_SAMPLE_COUNT_1_BIT: u32 = 1;
pub(crate) const VK_SHADER_STAGE_FRAGMENT_BIT: u32 = 16;
pub(crate) const VK_SHADER_STAGE_VERTEX_BIT: u32 = 1;
pub(crate) const VK_SHARING_MODE_EXCLUSIVE: i32 = 0;
pub(crate) const VK_STRUCTURE_TYPE_APPLICATION_INFO: i32 = 0;
pub(crate) const VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO: i32 = 12;
pub(crate) const VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER: i32 = 44;
pub(crate) const VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_KHR: i32 = 1000184000;
pub(crate) const VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO: i32 = 40;
pub(crate) const VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO: i32 = 42;
pub(crate) const VK_STRUCTURE_TYPE_COMMAND_BUFFER_INHERITANCE_INFO: i32 = 41;
pub(crate) const VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO: i32 = 39;
pub(crate) const VK_STRUCTURE_TYPE_COPY_DESCRIPTOR_SET: i32 = 36;
pub(crate) const VK_STRUCTURE_TYPE_DEBUG_UTILS_LABEL_EXT: i32 = 1000128002;
pub(crate) const VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CALLBACK_DATA_EXT: i32 = 1000128003;
pub(crate) const VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT: i32 = 1000128004;
pub(crate) const VK_STRUCTURE_TYPE_DEBUG_UTILS_OBJECT_NAME_INFO_EXT: i32 = 1000128000;
pub(crate) const VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO: i32 = 33;
pub(crate) const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO: i32 = 34;
pub(crate) const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: i32 = 32;
pub(crate) const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: i32 = 3;
pub(crate) const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: i32 = 2;
pub(crate) const VK_STRUCTURE_TYPE_FENCE_CREATE_INFO: i32 = 8;
pub(crate) const VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO: i32 = 37;
pub(crate) const VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO: i32 = 28;
pub(crate) const VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO: i32 = 14;
pub(crate) const VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER: i32 = 45;
pub(crate) const VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO: i32 = 15;
pub(crate) const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: i32 = 1;
pub(crate) const VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE: i32 = 6;
pub(crate) const VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO: i32 = 5;
pub(crate) const VK_STRUCTURE_TYPE_MEMORY_BARRIER: i32 = 46;
pub(crate) const VK_STRUCTURE_TYPE_PAST_PRESENTATION_TIMING_EXT: i32 = 1000208007;
pub(crate) const VK_STRUCTURE_TYPE_PAST_PRESENTATION_TIMING_INFO_EXT: i32 = 1000208005;
pub(crate) const VK_STRUCTURE_TYPE_PAST_PRESENTATION_TIMING_PROPERTIES_EXT: i32 = 1000208006;
pub(crate) const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2: i32 = 1000059000;
pub(crate) const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PRESENT_ID_2_FEATURES_KHR: i32 = 1000479002;
pub(crate) const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PRESENT_TIMING_FEATURES_EXT: i32 = 1000208000;
pub(crate) const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SURFACE_INFO_2_KHR: i32 = 1000119000;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO: i32 = 26;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO: i32 = 25;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO: i32 = 27;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO: i32 = 20;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO: i32 = 30;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO: i32 = 24;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO: i32 = 23;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: i32 = 18;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_TESSELLATION_STATE_CREATE_INFO: i32 = 21;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO: i32 = 19;
pub(crate) const VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO: i32 = 22;
pub(crate) const VK_STRUCTURE_TYPE_PRESENT_ID_2_KHR: i32 = 1000479001;
pub(crate) const VK_STRUCTURE_TYPE_PRESENT_INFO_KHR: i32 = 1000001001;
pub(crate) const VK_STRUCTURE_TYPE_PRESENT_TIMES_INFO_GOOGLE: i32 = 1000092000;
pub(crate) const VK_STRUCTURE_TYPE_PRESENT_TIMINGS_INFO_EXT: i32 = 1000208003;
pub(crate) const VK_STRUCTURE_TYPE_PRESENT_TIMING_INFO_EXT: i32 = 1000208004;
pub(crate) const VK_STRUCTURE_TYPE_PRESENT_TIMING_SURFACE_CAPABILITIES_EXT: i32 = 1000208008;
pub(crate) const VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO: i32 = 11;
pub(crate) const VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO: i32 = 43;
pub(crate) const VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO: i32 = 38;
pub(crate) const VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO: i32 = 31;
pub(crate) const VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO: i32 = 9;
pub(crate) const VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO: i32 = 16;
pub(crate) const VK_STRUCTURE_TYPE_SUBMIT_INFO: i32 = 4;
pub(crate) const VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_2_KHR: i32 = 1000119001;
pub(crate) const VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_PRESENT_ID_2_KHR: i32 = 1000479000;
pub(crate) const VK_STRUCTURE_TYPE_SWAPCHAIN_CALIBRATED_TIMESTAMP_INFO_EXT: i32 = 1000208009;
pub(crate) const VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR: i32 = 1000001000;
pub(crate) const VK_STRUCTURE_TYPE_SWAPCHAIN_TIME_DOMAIN_PROPERTIES_EXT: i32 = 1000208002;
pub(crate) const VK_STRUCTURE_TYPE_SWAPCHAIN_TIMING_PROPERTIES_EXT: i32 = 1000208001;
pub(crate) const VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR: i32 = 1000006000;
pub(crate) const VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR: i32 = 1000009000;
pub(crate) const VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET: i32 = 35;
pub(crate) const VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR: i32 = 1000004000;
pub(crate) const VK_SUBOPTIMAL_KHR: i32 = 1000001003;
pub(crate) const VK_SUBPASS_CONTENTS_INLINE: i32 = 0;
pub(crate) const VK_SUBPASS_EXTERNAL: u32 = 4294967295;
pub(crate) const VK_SUCCESS: i32 = 0;
pub(crate) const VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR: u32 = 1;
pub(crate) const VK_SWAPCHAIN_CREATE_PRESENT_ID_2_BIT_KHR: u32 = 64;
pub(crate) const VK_SWAPCHAIN_CREATE_PRESENT_TIMING_BIT_EXT: u32 = 512;
pub(crate) const VK_TIMEOUT: i32 = 2;
pub(crate) const VK_TIME_DOMAIN_CLOCK_MONOTONIC_KHR: i32 = 1;
pub(crate) const VK_TIME_DOMAIN_CLOCK_MONOTONIC_RAW_KHR: i32 = 2;
pub(crate) const VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT: i32 = 1000208000;
pub(crate) const VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR: i32 = 3;
pub(crate) const VK_TIME_DOMAIN_SWAPCHAIN_LOCAL_EXT: i32 = 1000208001;
pub(crate) const VK_UUID_SIZE: usize = 16;
pub(crate) const VK_VERTEX_INPUT_RATE_INSTANCE: i32 = 1;

pub(crate) type PFN_vkGetInstanceProcAddr = unsafe extern "system" fn(VkInstance, *const core::ffi::c_char) -> PFN_vkVoidFunction;
pub(crate) type PFN_vkCreateInstance = unsafe extern "system" fn(*const VkInstanceCreateInfo, *const VkAllocationCallbacks, *mut VkInstance) -> VkResult;
pub(crate) type PFN_vkEnumerateInstanceExtensionProperties = unsafe extern "system" fn(*const core::ffi::c_char, *mut u32, *mut VkExtensionProperties) -> VkResult;
pub(crate) type PFN_vkEnumerateInstanceLayerProperties = unsafe extern "system" fn(*mut u32, *mut VkLayerProperties) -> VkResult;
pub(crate) type PFN_vkDestroyInstance = unsafe extern "system" fn(VkInstance, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateWin32SurfaceKHR = unsafe extern "system" fn(VkInstance, *const VkWin32SurfaceCreateInfoKHR, *const VkAllocationCallbacks, *mut VkSurfaceKHR) -> VkResult;
pub(crate) type PFN_vkCreateXlibSurfaceKHR = unsafe extern "system" fn(VkInstance, *const VkXlibSurfaceCreateInfoKHR, *const VkAllocationCallbacks, *mut VkSurfaceKHR) -> VkResult;
pub(crate) type PFN_vkCreateWaylandSurfaceKHR = unsafe extern "system" fn(VkInstance, *const VkWaylandSurfaceCreateInfoKHR, *const VkAllocationCallbacks, *mut VkSurfaceKHR) -> VkResult;
pub(crate) type PFN_vkDestroySurfaceKHR = unsafe extern "system" fn(VkInstance, VkSurfaceKHR, *const VkAllocationCallbacks);
pub(crate) type PFN_vkEnumeratePhysicalDevices = unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
pub(crate) type PFN_vkGetPhysicalDeviceProperties = unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties);
pub(crate) type PFN_vkGetPhysicalDeviceQueueFamilyProperties = unsafe extern "system" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);
pub(crate) type PFN_vkGetPhysicalDeviceMemoryProperties = unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceMemoryProperties);
pub(crate) type PFN_vkGetPhysicalDeviceSurfaceSupportKHR = unsafe extern "system" fn(VkPhysicalDevice, u32, VkSurfaceKHR, *mut VkBool32) -> VkResult;
pub(crate) type PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR = unsafe extern "system" fn(VkPhysicalDevice, VkSurfaceKHR, *mut VkSurfaceCapabilitiesKHR) -> VkResult;
pub(crate) type PFN_vkGetPhysicalDeviceSurfaceFormatsKHR = unsafe extern "system" fn(VkPhysicalDevice, VkSurfaceKHR, *mut u32, *mut VkSurfaceFormatKHR) -> VkResult;
pub(crate) type PFN_vkGetPhysicalDeviceSurfacePresentModesKHR = unsafe extern "system" fn(VkPhysicalDevice, VkSurfaceKHR, *mut u32, *mut VkPresentModeKHR) -> VkResult;
pub(crate) type PFN_vkEnumerateDeviceExtensionProperties = unsafe extern "system" fn(VkPhysicalDevice, *const core::ffi::c_char, *mut u32, *mut VkExtensionProperties) -> VkResult;
pub(crate) type PFN_vkGetPhysicalDeviceFormatProperties = unsafe extern "system" fn(VkPhysicalDevice, VkFormat, *mut VkFormatProperties);
pub(crate) type PFN_vkCreateDevice = unsafe extern "system" fn(VkPhysicalDevice, *const VkDeviceCreateInfo, *const VkAllocationCallbacks, *mut VkDevice) -> VkResult;
pub(crate) type PFN_vkGetDeviceProcAddr = unsafe extern "system" fn(VkDevice, *const core::ffi::c_char) -> PFN_vkVoidFunction;
pub(crate) type PFN_vkCreateDebugUtilsMessengerEXT = unsafe extern "system" fn(VkInstance, *const VkDebugUtilsMessengerCreateInfoEXT, *const VkAllocationCallbacks, *mut VkDebugUtilsMessengerEXT) -> VkResult;
pub(crate) type PFN_vkDestroyDebugUtilsMessengerEXT = unsafe extern "system" fn(VkInstance, VkDebugUtilsMessengerEXT, *const VkAllocationCallbacks);
pub(crate) type PFN_vkGetPhysicalDeviceFeatures2KHR = unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceFeatures2);
pub(crate) type PFN_vkGetPhysicalDeviceSurfaceCapabilities2KHR = unsafe extern "system" fn(VkPhysicalDevice, *const VkPhysicalDeviceSurfaceInfo2KHR, *mut VkSurfaceCapabilities2KHR) -> VkResult;
pub(crate) type PFN_vkGetPhysicalDeviceCalibrateableTimeDomainsKHR = unsafe extern "system" fn(VkPhysicalDevice, *mut u32, *mut VkTimeDomainKHR) -> VkResult;
pub(crate) type PFN_vkDestroyDevice = unsafe extern "system" fn(VkDevice, *const VkAllocationCallbacks);
pub(crate) type PFN_vkGetDeviceQueue = unsafe extern "system" fn(VkDevice, u32, u32, *mut VkQueue);
pub(crate) type PFN_vkDeviceWaitIdle = unsafe extern "system" fn(VkDevice) -> VkResult;
pub(crate) type PFN_vkQueueSubmit = unsafe extern "system" fn(VkQueue, u32, *const VkSubmitInfo, VkFence) -> VkResult;
pub(crate) type PFN_vkQueuePresentKHR = unsafe extern "system" fn(VkQueue, *const VkPresentInfoKHR) -> VkResult;
pub(crate) type PFN_vkCreateSwapchainKHR = unsafe extern "system" fn(VkDevice, *const VkSwapchainCreateInfoKHR, *const VkAllocationCallbacks, *mut VkSwapchainKHR) -> VkResult;
pub(crate) type PFN_vkDestroySwapchainKHR = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, *const VkAllocationCallbacks);
pub(crate) type PFN_vkGetSwapchainImagesKHR = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, *mut u32, *mut VkImage) -> VkResult;
pub(crate) type PFN_vkAcquireNextImageKHR = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, u64, VkSemaphore, VkFence, *mut u32) -> VkResult;
pub(crate) type PFN_vkCreateImageView = unsafe extern "system" fn(VkDevice, *const VkImageViewCreateInfo, *const VkAllocationCallbacks, *mut VkImageView) -> VkResult;
pub(crate) type PFN_vkDestroyImageView = unsafe extern "system" fn(VkDevice, VkImageView, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateRenderPass = unsafe extern "system" fn(VkDevice, *const VkRenderPassCreateInfo, *const VkAllocationCallbacks, *mut VkRenderPass) -> VkResult;
pub(crate) type PFN_vkDestroyRenderPass = unsafe extern "system" fn(VkDevice, VkRenderPass, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateFramebuffer = unsafe extern "system" fn(VkDevice, *const VkFramebufferCreateInfo, *const VkAllocationCallbacks, *mut VkFramebuffer) -> VkResult;
pub(crate) type PFN_vkDestroyFramebuffer = unsafe extern "system" fn(VkDevice, VkFramebuffer, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateShaderModule = unsafe extern "system" fn(VkDevice, *const VkShaderModuleCreateInfo, *const VkAllocationCallbacks, *mut VkShaderModule) -> VkResult;
pub(crate) type PFN_vkDestroyShaderModule = unsafe extern "system" fn(VkDevice, VkShaderModule, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreatePipelineLayout = unsafe extern "system" fn(VkDevice, *const VkPipelineLayoutCreateInfo, *const VkAllocationCallbacks, *mut VkPipelineLayout) -> VkResult;
pub(crate) type PFN_vkDestroyPipelineLayout = unsafe extern "system" fn(VkDevice, VkPipelineLayout, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateGraphicsPipelines = unsafe extern "system" fn(VkDevice, VkPipelineCache, u32, *const VkGraphicsPipelineCreateInfo, *const VkAllocationCallbacks, *mut VkPipeline) -> VkResult;
pub(crate) type PFN_vkDestroyPipeline = unsafe extern "system" fn(VkDevice, VkPipeline, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateDescriptorSetLayout = unsafe extern "system" fn(VkDevice, *const VkDescriptorSetLayoutCreateInfo, *const VkAllocationCallbacks, *mut VkDescriptorSetLayout) -> VkResult;
pub(crate) type PFN_vkDestroyDescriptorSetLayout = unsafe extern "system" fn(VkDevice, VkDescriptorSetLayout, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateDescriptorPool = unsafe extern "system" fn(VkDevice, *const VkDescriptorPoolCreateInfo, *const VkAllocationCallbacks, *mut VkDescriptorPool) -> VkResult;
pub(crate) type PFN_vkDestroyDescriptorPool = unsafe extern "system" fn(VkDevice, VkDescriptorPool, *const VkAllocationCallbacks);
pub(crate) type PFN_vkAllocateDescriptorSets = unsafe extern "system" fn(VkDevice, *const VkDescriptorSetAllocateInfo, *mut VkDescriptorSet) -> VkResult;
pub(crate) type PFN_vkUpdateDescriptorSets = unsafe extern "system" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const VkCopyDescriptorSet);
pub(crate) type PFN_vkCreateSampler = unsafe extern "system" fn(VkDevice, *const VkSamplerCreateInfo, *const VkAllocationCallbacks, *mut VkSampler) -> VkResult;
pub(crate) type PFN_vkDestroySampler = unsafe extern "system" fn(VkDevice, VkSampler, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateBuffer = unsafe extern "system" fn(VkDevice, *const VkBufferCreateInfo, *const VkAllocationCallbacks, *mut VkBuffer) -> VkResult;
pub(crate) type PFN_vkDestroyBuffer = unsafe extern "system" fn(VkDevice, VkBuffer, *const VkAllocationCallbacks);
pub(crate) type PFN_vkGetBufferMemoryRequirements = unsafe extern "system" fn(VkDevice, VkBuffer, *mut VkMemoryRequirements);
pub(crate) type PFN_vkAllocateMemory = unsafe extern "system" fn(VkDevice, *const VkMemoryAllocateInfo, *const VkAllocationCallbacks, *mut VkDeviceMemory) -> VkResult;
pub(crate) type PFN_vkFreeMemory = unsafe extern "system" fn(VkDevice, VkDeviceMemory, *const VkAllocationCallbacks);
pub(crate) type PFN_vkBindBufferMemory = unsafe extern "system" fn(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize) -> VkResult;
pub(crate) type PFN_vkMapMemory = unsafe extern "system" fn(VkDevice, VkDeviceMemory, VkDeviceSize, VkDeviceSize, VkMemoryMapFlags, *mut *mut core::ffi::c_void) -> VkResult;
pub(crate) type PFN_vkUnmapMemory = unsafe extern "system" fn(VkDevice, VkDeviceMemory);
pub(crate) type PFN_vkFlushMappedMemoryRanges = unsafe extern "system" fn(VkDevice, u32, *const VkMappedMemoryRange) -> VkResult;
pub(crate) type PFN_vkInvalidateMappedMemoryRanges = unsafe extern "system" fn(VkDevice, u32, *const VkMappedMemoryRange) -> VkResult;
pub(crate) type PFN_vkCreateImage = unsafe extern "system" fn(VkDevice, *const VkImageCreateInfo, *const VkAllocationCallbacks, *mut VkImage) -> VkResult;
pub(crate) type PFN_vkDestroyImage = unsafe extern "system" fn(VkDevice, VkImage, *const VkAllocationCallbacks);
pub(crate) type PFN_vkGetImageMemoryRequirements = unsafe extern "system" fn(VkDevice, VkImage, *mut VkMemoryRequirements);
pub(crate) type PFN_vkBindImageMemory = unsafe extern "system" fn(VkDevice, VkImage, VkDeviceMemory, VkDeviceSize) -> VkResult;
pub(crate) type PFN_vkCreateCommandPool = unsafe extern "system" fn(VkDevice, *const VkCommandPoolCreateInfo, *const VkAllocationCallbacks, *mut VkCommandPool) -> VkResult;
pub(crate) type PFN_vkDestroyCommandPool = unsafe extern "system" fn(VkDevice, VkCommandPool, *const VkAllocationCallbacks);
pub(crate) type PFN_vkAllocateCommandBuffers = unsafe extern "system" fn(VkDevice, *const VkCommandBufferAllocateInfo, *mut VkCommandBuffer) -> VkResult;
pub(crate) type PFN_vkBeginCommandBuffer = unsafe extern "system" fn(VkCommandBuffer, *const VkCommandBufferBeginInfo) -> VkResult;
pub(crate) type PFN_vkEndCommandBuffer = unsafe extern "system" fn(VkCommandBuffer) -> VkResult;
pub(crate) type PFN_vkCmdBeginRenderPass = unsafe extern "system" fn(VkCommandBuffer, *const VkRenderPassBeginInfo, VkSubpassContents);
pub(crate) type PFN_vkCmdEndRenderPass = unsafe extern "system" fn(VkCommandBuffer);
pub(crate) type PFN_vkCmdBindPipeline = unsafe extern "system" fn(VkCommandBuffer, VkPipelineBindPoint, VkPipeline);
pub(crate) type PFN_vkCmdBindDescriptorSets = unsafe extern "system" fn(VkCommandBuffer, VkPipelineBindPoint, VkPipelineLayout, u32, u32, *const VkDescriptorSet, u32, *const u32);
pub(crate) type PFN_vkCmdBindVertexBuffers = unsafe extern "system" fn(VkCommandBuffer, u32, u32, *const VkBuffer, *const VkDeviceSize);
pub(crate) type PFN_vkCmdDrawIndirect = unsafe extern "system" fn(VkCommandBuffer, VkBuffer, VkDeviceSize, u32, u32);
pub(crate) type PFN_vkCmdPipelineBarrier = unsafe extern "system" fn(VkCommandBuffer, VkPipelineStageFlags, VkPipelineStageFlags, VkDependencyFlags, u32, *const VkMemoryBarrier, u32, *const VkBufferMemoryBarrier, u32, *const VkImageMemoryBarrier);
pub(crate) type PFN_vkCmdCopyBufferToImage = unsafe extern "system" fn(VkCommandBuffer, VkBuffer, VkImage, VkImageLayout, u32, *const VkBufferImageCopy);
pub(crate) type PFN_vkCmdCopyImageToBuffer = unsafe extern "system" fn(VkCommandBuffer, VkImage, VkImageLayout, VkBuffer, u32, *const VkBufferImageCopy);
pub(crate) type PFN_vkCreateFence = unsafe extern "system" fn(VkDevice, *const VkFenceCreateInfo, *const VkAllocationCallbacks, *mut VkFence) -> VkResult;
pub(crate) type PFN_vkDestroyFence = unsafe extern "system" fn(VkDevice, VkFence, *const VkAllocationCallbacks);
pub(crate) type PFN_vkGetFenceStatus = unsafe extern "system" fn(VkDevice, VkFence) -> VkResult;
pub(crate) type PFN_vkWaitForFences = unsafe extern "system" fn(VkDevice, u32, *const VkFence, VkBool32, u64) -> VkResult;
pub(crate) type PFN_vkResetFences = unsafe extern "system" fn(VkDevice, u32, *const VkFence) -> VkResult;
pub(crate) type PFN_vkCreateSemaphore = unsafe extern "system" fn(VkDevice, *const VkSemaphoreCreateInfo, *const VkAllocationCallbacks, *mut VkSemaphore) -> VkResult;
pub(crate) type PFN_vkDestroySemaphore = unsafe extern "system" fn(VkDevice, VkSemaphore, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCreateQueryPool = unsafe extern "system" fn(VkDevice, *const VkQueryPoolCreateInfo, *const VkAllocationCallbacks, *mut VkQueryPool) -> VkResult;
pub(crate) type PFN_vkDestroyQueryPool = unsafe extern "system" fn(VkDevice, VkQueryPool, *const VkAllocationCallbacks);
pub(crate) type PFN_vkCmdResetQueryPool = unsafe extern "system" fn(VkCommandBuffer, VkQueryPool, u32, u32);
pub(crate) type PFN_vkCmdWriteTimestamp = unsafe extern "system" fn(VkCommandBuffer, VkPipelineStageFlagBits, VkQueryPool, u32);
pub(crate) type PFN_vkGetQueryPoolResults = unsafe extern "system" fn(VkDevice, VkQueryPool, u32, u32, usize, *mut core::ffi::c_void, VkDeviceSize, VkQueryResultFlags) -> VkResult;
pub(crate) type PFN_vkSetSwapchainPresentTimingQueueSizeEXT = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, u32) -> VkResult;
pub(crate) type PFN_vkGetSwapchainTimingPropertiesEXT = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, *mut VkSwapchainTimingPropertiesEXT, *mut u64) -> VkResult;
pub(crate) type PFN_vkGetSwapchainTimeDomainPropertiesEXT = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, *mut VkSwapchainTimeDomainPropertiesEXT, *mut u64) -> VkResult;
pub(crate) type PFN_vkGetPastPresentationTimingEXT = unsafe extern "system" fn(VkDevice, *const VkPastPresentationTimingInfoEXT, *mut VkPastPresentationTimingPropertiesEXT) -> VkResult;
pub(crate) type PFN_vkGetRefreshCycleDurationGOOGLE = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, *mut VkRefreshCycleDurationGOOGLE) -> VkResult;
pub(crate) type PFN_vkGetPastPresentationTimingGOOGLE = unsafe extern "system" fn(VkDevice, VkSwapchainKHR, *mut u32, *mut VkPastPresentationTimingGOOGLE) -> VkResult;
pub(crate) type PFN_vkGetCalibratedTimestampsKHR = unsafe extern "system" fn(VkDevice, u32, *const VkCalibratedTimestampInfoKHR, *mut u64, *mut u64) -> VkResult;
