"""Generate only the Vulkan ABI declarations used by WSI and the sprite benchmark.

Input: Khronos Vulkan SDK registry vk.xml. No build script or bindgen crate
is involved in normal Rust compilation. The output is checked in.
"""
import argparse
import pathlib
import re
import xml.etree.ElementTree as ET

GLOBAL = """vkGetInstanceProcAddr vkCreateInstance vkEnumerateInstanceExtensionProperties vkEnumerateInstanceLayerProperties""".split()
INSTANCE = """vkDestroyInstance vkCreateWin32SurfaceKHR vkCreateXlibSurfaceKHR vkCreateWaylandSurfaceKHR
vkDestroySurfaceKHR vkEnumeratePhysicalDevices vkGetPhysicalDeviceProperties
vkGetPhysicalDeviceQueueFamilyProperties vkGetPhysicalDeviceMemoryProperties
vkGetPhysicalDeviceSurfaceSupportKHR vkGetPhysicalDeviceSurfaceCapabilitiesKHR
vkGetPhysicalDeviceSurfaceFormatsKHR vkGetPhysicalDeviceSurfacePresentModesKHR
vkEnumerateDeviceExtensionProperties vkGetPhysicalDeviceFormatProperties vkCreateDevice
vkGetDeviceProcAddr vkCreateDebugUtilsMessengerEXT vkDestroyDebugUtilsMessengerEXT
vkGetPhysicalDeviceFeatures2KHR vkGetPhysicalDeviceSurfaceCapabilities2KHR vkGetPhysicalDeviceCalibrateableTimeDomainsKHR""".split()
DEVICE = """vkDestroyDevice vkGetDeviceQueue vkDeviceWaitIdle vkQueueSubmit vkQueuePresentKHR
vkCreateSwapchainKHR vkDestroySwapchainKHR vkGetSwapchainImagesKHR vkAcquireNextImageKHR
vkCreateImageView vkDestroyImageView vkCreateRenderPass vkDestroyRenderPass
vkCreateFramebuffer vkDestroyFramebuffer vkCreateShaderModule vkDestroyShaderModule
vkCreatePipelineLayout vkDestroyPipelineLayout vkCreateGraphicsPipelines vkDestroyPipeline
vkCreateDescriptorSetLayout vkDestroyDescriptorSetLayout vkCreateDescriptorPool vkDestroyDescriptorPool
vkAllocateDescriptorSets vkUpdateDescriptorSets vkCreateSampler vkDestroySampler
vkCreateBuffer vkDestroyBuffer vkGetBufferMemoryRequirements vkAllocateMemory vkFreeMemory
vkBindBufferMemory vkMapMemory vkUnmapMemory vkFlushMappedMemoryRanges vkInvalidateMappedMemoryRanges
vkCreateImage vkDestroyImage vkGetImageMemoryRequirements vkBindImageMemory
vkCreateCommandPool vkDestroyCommandPool vkAllocateCommandBuffers vkBeginCommandBuffer vkEndCommandBuffer
vkCmdBeginRenderPass vkCmdEndRenderPass vkCmdBindPipeline vkCmdBindDescriptorSets
vkCmdBindVertexBuffers vkCmdDrawIndirect vkCmdPipelineBarrier vkCmdCopyBufferToImage vkCmdCopyImageToBuffer
vkCreateFence vkDestroyFence vkGetFenceStatus vkWaitForFences vkResetFences
vkCreateSemaphore vkDestroySemaphore vkCreateQueryPool vkDestroyQueryPool vkCmdResetQueryPool vkCmdWriteTimestamp vkGetQueryPoolResults
vkSetSwapchainPresentTimingQueueSizeEXT vkGetSwapchainTimingPropertiesEXT vkGetSwapchainTimeDomainPropertiesEXT
vkGetPastPresentationTimingEXT vkGetRefreshCycleDurationGOOGLE vkGetPastPresentationTimingGOOGLE vkGetCalibratedTimestampsKHR""".split()

# pNext structures not directly named by a command signature.
EXTRA_TYPES = """
VkPhysicalDevicePresentTimingFeaturesEXT VkPhysicalDevicePresentId2FeaturesKHR
VkSurfaceCapabilitiesPresentId2KHR VkPresentTimingSurfaceCapabilitiesEXT
VkPresentId2KHR VkPresentTimingsInfoEXT VkPresentTimesInfoGOOGLE VkSwapchainCalibratedTimestampInfoEXT
""".split()

# Enumerants deliberately limited to the operations used by WSI and the sprite benchmark.
CONSTANTS = """
VK_SWAPCHAIN_CREATE_PRESENT_TIMING_BIT_EXT VK_SWAPCHAIN_CREATE_PRESENT_ID_2_BIT_KHR
VK_PRESENT_STAGE_QUEUE_OPERATIONS_END_BIT_EXT VK_PRESENT_STAGE_REQUEST_DEQUEUED_BIT_EXT
VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_OUT_BIT_EXT VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_VISIBLE_BIT_EXT
VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR VK_TIME_DOMAIN_CLOCK_MONOTONIC_KHR VK_TIME_DOMAIN_CLOCK_MONOTONIC_RAW_KHR
VK_TIME_DOMAIN_SWAPCHAIN_LOCAL_EXT VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT
VK_PRESENT_TIMING_INFO_PRESENT_AT_RELATIVE_TIME_BIT_EXT VK_ERROR_PRESENT_TIMING_QUEUE_FULL_EXT
VK_QUERY_TYPE_TIMESTAMP VK_QUERY_RESULT_64_BIT VK_SUCCESS VK_NOT_READY VK_TIMEOUT VK_INCOMPLETE VK_SUBOPTIMAL_KHR
VK_ERROR_OUT_OF_DATE_KHR VK_ERROR_SURFACE_LOST_KHR VK_ERROR_DEVICE_LOST
VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU VK_PHYSICAL_DEVICE_TYPE_CPU
VK_QUEUE_GRAPHICS_BIT VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT VK_MEMORY_PROPERTY_HOST_COHERENT_BIT
VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT VK_MEMORY_PROPERTY_HOST_CACHED_BIT
VK_FORMAT_B8G8R8A8_UNORM VK_FORMAT_R8G8B8A8_UNORM VK_FORMAT_B8G8R8A8_SRGB
VK_FORMAT_R8G8B8A8_SRGB VK_FORMAT_UNDEFINED VK_FORMAT_R32G32_SFLOAT VK_FORMAT_R32G32B32A32_SFLOAT
VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT
VK_COLOR_SPACE_SRGB_NONLINEAR_KHR VK_PRESENT_MODE_FIFO_KHR VK_PRESENT_MODE_MAILBOX_KHR
VK_PRESENT_MODE_IMMEDIATE_KHR VK_PRESENT_MODE_FIFO_RELAXED_KHR
VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR
VK_COMPOSITE_ALPHA_POST_MULTIPLIED_BIT_KHR VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR
VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT
VK_IMAGE_USAGE_TRANSFER_DST_BIT VK_IMAGE_USAGE_TRANSFER_SRC_BIT VK_IMAGE_USAGE_SAMPLED_BIT
VK_IMAGE_TYPE_2D VK_IMAGE_VIEW_TYPE_2D VK_IMAGE_TILING_OPTIMAL VK_SHARING_MODE_EXCLUSIVE
VK_SAMPLE_COUNT_1_BIT VK_IMAGE_LAYOUT_UNDEFINED VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL
VK_IMAGE_LAYOUT_PRESENT_SRC_KHR VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL
VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL VK_IMAGE_ASPECT_COLOR_BIT VK_COMPONENT_SWIZZLE_IDENTITY
VK_ATTACHMENT_LOAD_OP_CLEAR VK_ATTACHMENT_STORE_OP_STORE VK_ATTACHMENT_LOAD_OP_DONT_CARE
VK_ATTACHMENT_STORE_OP_DONT_CARE VK_PIPELINE_BIND_POINT_GRAPHICS VK_SUBPASS_EXTERNAL
VK_SUBPASS_CONTENTS_INLINE VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT
VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT VK_PIPELINE_STAGE_TRANSFER_BIT VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT
VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT
VK_ACCESS_TRANSFER_WRITE_BIT VK_ACCESS_TRANSFER_READ_BIT VK_ACCESS_SHADER_READ_BIT
VK_PIPELINE_STAGE_HOST_BIT VK_ACCESS_HOST_READ_BIT VK_QUEUE_FAMILY_IGNORED VK_DEPENDENCY_BY_REGION_BIT
VK_SHADER_STAGE_VERTEX_BIT VK_SHADER_STAGE_FRAGMENT_BIT VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST
VK_VERTEX_INPUT_RATE_INSTANCE VK_POLYGON_MODE_FILL VK_CULL_MODE_NONE VK_FRONT_FACE_COUNTER_CLOCKWISE
VK_COMPARE_OP_ALWAYS VK_BLEND_FACTOR_SRC_ALPHA VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA VK_BLEND_FACTOR_ONE
VK_BLEND_FACTOR_ZERO VK_BLEND_OP_ADD VK_COLOR_COMPONENT_R_BIT VK_COLOR_COMPONENT_G_BIT
VK_COLOR_COMPONENT_B_BIT VK_COLOR_COMPONENT_A_BIT VK_LOGIC_OP_COPY
VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER VK_FILTER_NEAREST VK_FILTER_LINEAR
VK_SAMPLER_MIPMAP_MODE_NEAREST VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE
VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK VK_BUFFER_USAGE_VERTEX_BUFFER_BIT VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT
VK_BUFFER_USAGE_TRANSFER_SRC_BIT VK_BUFFER_USAGE_TRANSFER_DST_BIT
VK_COMMAND_BUFFER_LEVEL_PRIMARY VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT
VK_FENCE_CREATE_SIGNALED_BIT VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT
VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT
VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT VK_DEBUG_UTILS_MESSAGE_TYPE_PERFORMANCE_BIT_EXT
""".split()

BASE = {
    "void": "core::ffi::c_void", "char": "core::ffi::c_char", "float": "f32",
    "double": "f64", "int": "core::ffi::c_int", "uint32_t": "u32",
    "int32_t": "i32", "uint64_t": "u64", "int64_t": "i64",
    "uint16_t": "u16", "int16_t": "i16", "uint8_t": "u8", "int8_t": "i8",
    "size_t": "usize", "uintptr_t": "usize",
    "HINSTANCE": "*mut core::ffi::c_void", "HWND": "*mut core::ffi::c_void",
    "Display": "core::ffi::c_void", "Window": "core::ffi::c_ulong",
    "wl_display": "core::ffi::c_void", "wl_surface": "core::ffi::c_void",
}
OPAQUE = {"VkAllocationCallbacks"}
SPECIAL = {"PFN_vkVoidFunction", "PFN_vkDebugUtilsMessengerCallbackEXT"}

def vulkan(e):
    return "vulkan" in e.get("api", "vulkan").split(",")

def registry(xml):
    root=ET.parse(xml).getroot()
    types={(e.get("name") or e.findtext("name")):e for e in root.findall("types/type") if vulkan(e)}
    cmds={e.findtext("proto/name"):e for e in root.findall("commands/command") if e.find("proto") is not None and vulkan(e)}
    for e in root.findall("commands/command"):
        if e.get("alias") and vulkan(e):
            cmds[e.get("name")] = cmds[e.get("alias")]
    enum={}
    for group in root.findall("enums"):
        for e in group.findall("enum"):
            enum[e.get("name")]=(e,group.get("name"),None)
    for ext in root.findall("extensions/extension"):
        for e in ext.findall("require/enum"):
            if e.get("value") is not None or e.get("offset") is not None or e.get("alias") is not None or e.get("bitpos") is not None:
                enum.setdefault(e.get("name"),(e,e.get("extends"),ext.get("number")))
    for f in root.findall("feature"):
        for e in f.findall("require/enum"):
            if any(e.get(k) is not None for k in ("value","offset","alias","bitpos")):
                enum.setdefault(e.get("name"),(e,e.get("extends"),None))
    def val(name):
        e,group,ext=enum[name]
        if e.get("alias"):return val(e.get("alias"))
        if e.get("bitpos"):return 1<<int(e.get("bitpos"))
        if e.get("offset"):
            v=1000000000+(int(e.get("extnumber",ext))-1)*1000+int(e.get("offset"))
            return -v if e.get("dir")=="-" else v
        v=e.get("value")
        if v == "(~0U)": return 0xffffffff
        if v == "(~0ULL)": return 0xffffffffffffffff
        return int(v.rstrip("uUlL"),0)
    return types, cmds, enum, val

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("xml", type=pathlib.Path)
    parser.add_argument("--out",type=pathlib.Path,default=pathlib.Path(__file__).resolve().parents[1]/"src"/"vk.rs")
    a=parser.parse_args()
    types, cmds, enum, val = registry(a.xml)
    used=set()
    arrays=set()
    stypes=set()
    def members(t):
        return [m for m in t.findall("member") if vulkan(m)]
    def visit(n):
        if n in BASE or n in used:return
        used.add(n)
        if n in OPAQUE or n in SPECIAL:return
        t=types[n]
        if t.get("alias"):visit(t.get("alias"));return
        if t.get("category") in ("struct","union"):
            for m in members(t):
                visit(m.findtext("type"))
                if m.get("values") and m.findtext("name")=="sType":stypes.add(m.get("values"))
        elif t.get("category") in ("bitmask","basetype"):
            visit(t.findtext("type"))
        elif t.get("category")=="handle" or t.get("category")=="enum":pass
        else:raise ValueError((n,t.attrib))
    def decl(e):
        n=e.findtext("type")
        # XML inserts comments after the declaration: ignore them.
        text=e.text or ""
        for ch in e:
            if ch.tag=="comment":break
            text+=(ch.text or "")+(ch.tail or "")
        name=e.findtext("name")
        before,after=text.split(n,1)
        between,tail=after.rsplit(name,1)
        ty=BASE.get(n,n)
        qualifiers=between.split("*")
        const="const" in before or "const" in qualifiers[0]
        for qual in qualifiers[1:]:
            ty=("*const " if const else "*mut ")+ty
            const="const" in qual
        for count in reversed(re.findall(r"\[([^\]]+)\]",tail)):
            count=count.strip()
            if not count.isdigit():arrays.add(count)
            ty=f"[{ty}; {count}]"
        return ty
    for name in GLOBAL+INSTANCE+DEVICE:
        c=cmds[name]
        visit(c.findtext("proto/type"))
        for e in c.findall("param"):
            if vulkan(e):visit(e.findtext("type"))
    for n in EXTRA_TYPES: visit(n)
    # Debug callback signature uses the callback data struct explicitly.
    if "PFN_vkDebugUtilsMessengerCallbackEXT" in used:
        visit("VkDebugUtilsMessengerCallbackDataEXT")
        visit("VkDebugUtilsMessageSeverityFlagBitsEXT")
        visit("VkDebugUtilsMessageTypeFlagsEXT")
    lines=["//! Generated from Vulkan SDK registry vk.xml by tools/generate_vk.py.",
           "//! Vulkan API declarations are the Khronos MIT-licensed ABI (see LICENSE-Vulkan-Headers).",
           "#![allow(non_camel_case_types, non_snake_case, dead_code)]",""]
    for n in sorted(used):
        if n in OPAQUE:
            lines.extend([f"#[repr(C)] pub(crate) struct {n} {{ _opaque: [u8; 0] }}",""])
            continue
        if n=="PFN_vkVoidFunction":
            lines.append(f"pub(crate) type {n} = *const core::ffi::c_void;");continue
        if n=="PFN_vkDebugUtilsMessengerCallbackEXT":
            lines.append(f"pub(crate) type {n} = Option<unsafe extern \"system\" fn(VkDebugUtilsMessageSeverityFlagBitsEXT, VkDebugUtilsMessageTypeFlagsEXT, *const VkDebugUtilsMessengerCallbackDataEXT, *mut core::ffi::c_void) -> VkBool32>;");continue
        t=types[n];kind=t.get("category")
        if t.get("alias"):lines.append(f"pub(crate) type {n} = {t.get('alias')};")
        elif kind=="handle":
            ty="*mut core::ffi::c_void" if t.findtext("type")=="VK_DEFINE_HANDLE" else "u64"
            lines.append(f"pub(crate) type {n} = {ty};")
        elif kind=="enum":
            ty="u32" if "FlagBits" in n else "i32"
            lines.append(f"pub(crate) type {n} = {ty};")
        elif kind in ("bitmask","basetype"):
            b=t.findtext("type")
            lines.append(f"pub(crate) type {n} = {BASE.get(b,b)};")
        elif kind in ("struct","union"):
            lines.append("#[repr(C)]")
            lines.append("#[derive(Clone, Copy)]")
            lines.append(f"pub(crate) {kind} {n} {{")
            for m in members(t):
                name=m.findtext("name"); name += "_" if name in {"type"} else ""
                lines.append(f"    pub(crate) {name}: {decl(m)},")
            lines.append("}")
            # Only plain raw values (incl Option<fn>) are emitted; zero is a valid bit pattern.
            lines.append(f"impl Default for {n} {{ fn default() -> Self {{ unsafe {{ core::mem::zeroed() }} }} }}")
            st=next((m.get("values") for m in members(t) if m.findtext("name")=="sType"),None)
            if st:
                lines.append(f"impl {n} {{ pub(crate) fn new() -> Self {{ Self {{ sType: {st}, ..Self::default() }} }} }}")
        else:raise ValueError((n,kind))
        lines.append("")
    for name in sorted(set(CONSTANTS)|stypes|arrays):
        v=val(name);_,group,_=enum[name]
        if name in arrays:ty="usize"
        elif group=="VkResult" or group=="VkStructureType" or (group and "FlagBits" not in group and group!="API Constants"):ty="i32"
        else:ty="u32"
        lines.append(f"pub(crate) const {name}: {ty} = {v};")
    lines.append("")
    for name in GLOBAL+INSTANCE+DEVICE:
        c=cmds[name];r=c.findtext("proto/type")
        ps=[decl(e) for e in c.findall("param") if vulkan(e)]
        ret="" if r=="void" else f" -> {BASE.get(r,r)}"
        lines.append(f"pub(crate) type PFN_{name} = unsafe extern \"system\" fn({', '.join(ps)}){ret};")
    a.out.write_text("\n".join(lines)+"\n",encoding="utf-8",newline="\n")
    print(len(used),"ABI types",len(GLOBAL+INSTANCE+DEVICE),"functions",len(set(CONSTANTS)|stypes|arrays),"constants")
if __name__=="__main__":main()
