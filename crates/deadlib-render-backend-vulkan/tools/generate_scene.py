"""Emit the game scene's typed Vulkan ABI from Khronos vk.xml (SDK 1.4.309).
Developer tool only. Regenerate with python tools/generate_scene.py path/to/vk.xml.
"""
import argparse
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT.parent / "deadlib-render-backend-vulkan-preview" / "tools"))
from generate_vk import BASE, registry, vulkan

TABLES = {
    "Global": """CreateInstance EnumerateInstanceExtensionProperties EnumerateInstanceLayerProperties""",
    "Instance": """DestroyInstance CreateDevice GetDeviceProcAddr EnumeratePhysicalDevices
        EnumerateDeviceExtensionProperties GetPhysicalDeviceProperties GetPhysicalDeviceProperties2
        GetPhysicalDeviceFeatures2 GetPhysicalDeviceFormatProperties GetPhysicalDeviceQueueFamilyProperties
        GetPhysicalDeviceMemoryProperties DestroySurfaceKHR GetPhysicalDeviceSurfaceSupportKHR
        GetPhysicalDeviceSurfaceCapabilitiesKHR GetPhysicalDeviceSurfaceFormatsKHR
        GetPhysicalDeviceSurfacePresentModesKHR""",
    "DebugUtils": "CreateDebugUtilsMessengerEXT DestroyDebugUtilsMessengerEXT",
    "Timeline": "WaitSemaphores SignalSemaphore GetSemaphoreCounterValue",
    "Device": """DestroyDevice GetDeviceQueue DeviceWaitIdle QueueSubmit QueuePresentKHR
        CreateSwapchainKHR DestroySwapchainKHR GetSwapchainImagesKHR AcquireNextImageKHR
        CreateImageView DestroyImageView CreateRenderPass DestroyRenderPass
        CreateFramebuffer DestroyFramebuffer CreateShaderModule DestroyShaderModule
        CreatePipelineLayout DestroyPipelineLayout CreateGraphicsPipelines DestroyPipeline
        CreateDescriptorSetLayout DestroyDescriptorSetLayout CreateDescriptorPool DestroyDescriptorPool
        ResetDescriptorPool AllocateDescriptorSets FreeDescriptorSets UpdateDescriptorSets
        CreateSampler DestroySampler CreateBuffer DestroyBuffer GetBufferMemoryRequirements
        GetBufferMemoryRequirements2 GetImageMemoryRequirements2 AllocateMemory FreeMemory
        BindBufferMemory MapMemory UnmapMemory FlushMappedMemoryRanges InvalidateMappedMemoryRanges
        CreateImage DestroyImage BindImageMemory CreateCommandPool DestroyCommandPool ResetCommandPool
        AllocateCommandBuffers BeginCommandBuffer EndCommandBuffer CmdBeginRenderPass CmdEndRenderPass
        CmdBindPipeline CmdBindDescriptorSets CmdBindVertexBuffers CmdBindIndexBuffer CmdDraw CmdDrawIndexed
        CmdPipelineBarrier CmdCopyBufferToImage CmdCopyImageToBuffer CmdCopyBuffer CmdClearAttachments
        CmdClearColorImage CmdSetViewport CmdSetScissor CmdPushConstants CreateFence DestroyFence
        GetFenceStatus WaitForFences ResetFences CreateSemaphore DestroySemaphore""",
}
PLATFORMS = "Win32 Xlib Xcb Wayland Android Metal".split()
EXTRA = """DebugUtilsMessengerCallbackDataEXT PhysicalDevicePCIBusInfoPropertiesEXT PhysicalDeviceDriverProperties
    PhysicalDeviceTimelineSemaphoreFeatures MemoryDedicatedRequirements MemoryDedicatedAllocateInfo
    TimelineSemaphoreSubmitInfo SemaphoreTypeCreateInfo ValidationFeaturesEXT""".split()
# These types have no platform-specific fields that the renderer dereferences.
PRIMITIVES = {**BASE, "HINSTANCE": "isize", "HWND": "isize", "xcb_window_t": "u32",
              "xcb_connection_t": "c_void", "ANativeWindow": "c_void", "CAMetalLayer": "c_void",
              "PFN_vkDebugUtilsMessengerCallbackEXT": "DebugCallback", "PFN_vkVoidFunction": "*const c_void",
              "VkAllocationCallbacks": "c_void", "VkBool32": "u32", "VkDeviceSize": "u64",
              "VkSampleMask": "u32", "VkStructureType": "i32", "VkFlags": "u32"}
PRIMITIVES = {k: v.replace("core::ffi::", "") for k, v in PRIMITIVES.items()}
# Short aliases local to the pipeline and adapter code.
ALIASES = {"FormatFeatureFlags": "Q", "Format": "F", "BlendFactor": "F", "BlendOp": "O", "PhysicalDeviceType": "T"}
SPECIAL = {"type": "ty", "sType": "s_type", "pNext": "p_next", "pfnUserCallback": "pfn_user_callback"}

def snake(name):
    if name in SPECIAL:
        return SPECIAL[name]
    name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
    return name.lower().replace("2_d", "2d").replace("3_d", "3d").replace("1_d", "1d")

MANUAL = "CreateDevice GetDeviceProcAddr EnumeratePhysicalDevices EnumerateDeviceExtensionProperties GetPhysicalDeviceQueueFamilyProperties GetPhysicalDeviceSurfaceFormatsKHR GetPhysicalDeviceSurfacePresentModesKHR GetPhysicalDeviceSurfaceSupportKHR GetPhysicalDeviceFeatures2 GetPhysicalDeviceProperties2 GetBufferMemoryRequirements2 GetImageMemoryRequirements2 QueuePresentKHR GetSwapchainImagesKHR AcquireNextImageKHR AllocateCommandBuffers AllocateDescriptorSets CreateGraphicsPipelines MapMemory GetFenceStatus".split()

def main(xml):
    types, cmds, enum, val = registry(xml)
    sources = [ROOT / "src" / f for f in ["vertex_input.rs", "native_surface.rs"]]
    sources += sorted((ROOT / "src" / "paced").glob("*.rs"))
    sources += sorted((ROOT / "src" / "native_surface").glob("*.rs"))
    code = "\n".join(p.read_text(encoding="utf-8") for p in sources)
    methods = set(re.findall(r"\.(\w+)\(", code))
    used = set()
    lifetimes = set()

    def members(t):
        return [m for m in t.findall("member") if vulkan(m)]

    def visit(name):
        if name in PRIMITIVES or name in used:
            return
        t = types[name]
        used.add(name)
        for m in members(t):
            visit(m.findtext("type"))
            if "*" in (m.find("type").tail or "") or m.findtext("type") in lifetimes:
                lifetimes.add(name)

    commands = [f"vk{name}" for names in TABLES.values() for name in names.split()]
    commands += [f"vkCreate{name}Surface{'EXT' if name == 'Metal' else 'KHR'}" for name in PLATFORMS]
    for name in commands:
        cmd = cmds[name]
        for m in [cmd.find("proto"), *cmd.findall("param")]:
            if vulkan(m):
                visit(m.findtext("type"))
    for name in EXTRA:
        visit("Vk" + name)

    def rust_type(t, lifetime="'a"):
        if t in PRIMITIVES:
            return PRIMITIVES[t]
        if "FlagBits" in t:
            return t[2:].replace("FlagBits", "Flags")
        return t[2:] + (f"<{lifetime}>" if t in lifetimes else "")

    def decl(m, lifetime="'a"):
        name = m.findtext("type")
        ty = rust_type(name, lifetime)
        suffix = m.find("type").tail or ""
        if "*" in suffix:
            ty = ("*const " if "const" in (m.text or "") else "*mut ") + ty
            if suffix.count("*") == 2:
                ty = ("*const " if "const" in suffix else "*mut ") + ty
        if "[" in (m.find("name").tail or ""):
            length = m.findtext("enum")
            size = val(length) if length else int(m.find("name").tail.strip("[]"))
            ty = f"[{ty}; {size}]"
        return ty

    lines = ["//! Generated by tools/generate_scene.py from the Khronos Vulkan registry.",
             "//! See ../deadlib-render-backend-vulkan-preview/LICENSE-Vulkan-Headers.", "use super::*;", ""]
    emit = lines.append
    records = []
    for name in sorted(used):
        t = types[name]
        kind = t.get("category")
        ty = rust_type(name)
        if "FlagBits" in name:
            continue
        if kind == "handle":
            raw = "usize" if t.findtext("type") == "VK_DEFINE_HANDLE" else "u64"
            emit(f"handle!({ty}, {raw});")
        elif kind in ("enum", "bitmask"):
            flags = kind == "bitmask"
            if flags:
                assert t.findtext("type") == "VkFlags"
            group = name.replace("Flags", "FlagBits") if flags else name
            prefix = re.sub(r"(FlagBits)?(KHR|EXT)?$", "", group[2:])
            prefix = "VK_" + ("" if prefix == "Result" else snake(prefix).upper() + "_")
            choices = {}
            for key, (_, owner, _) in enum.items():
                if owner != group or not key.startswith(prefix):
                    continue
                tag = key[len(prefix):].replace("_BIT_", "_").removesuffix("_BIT")
                for ext in ["KHR", "EXT"]:
                    if group.endswith(ext):
                        tag = tag.removesuffix("_" + ext)
                if tag and tag[0].isdigit():
                    tag = "TYPE_" + tag
                choices[tag] = key
            tags = set(re.findall(rf"vk::{ty}::([A-Z][A-Z_0-9]*)", code))
            if ty in ALIASES:
                tags.update(set(re.findall(rf"\b{ALIASES[ty]}::([A-Z_0-9]+)", code)) & choices.keys())
            if ty == "Result":
                tags.update("SUCCESS INCOMPLETE SUBOPTIMAL_KHR ERROR_UNKNOWN ERROR_LAYER_NOT_PRESENT ERROR_FEATURE_NOT_PRESENT".split())
            macro = "flags" if flags else "values"
            emit(f"{macro}!({ty} {{")
            for tag in sorted(tags):
                if tag not in choices:
                    raise ValueError((ty, tag, prefix, list(choices)[:5]))
                emit(f"    {tag} = {val(choices[tag])},")
            emit("});")
        elif kind in ("struct", "union"):
            records.append(name)
        else:
            raise ValueError((name, kind))
    for name in records:
        t = types[name]
        ty = rust_type(name)
        kind = t.get("category")
        setters = []
        tag = None
        marker = name in lifetimes
        emit("")
        emit("#[repr(C)]")
        emit("#[derive(Clone, Copy" + (", PartialEq, Eq" if name == "VkExtent2D" else "") + (", Debug" if kind == "struct" else "") + ")]")
        emit(f"pub(crate) {kind} {ty} {{")
        for m in members(t):
            field = snake(m.findtext("name"))
            item = decl(m)
            emit(f"    pub {field}: {item},")
            if field == "s_type":
                tag = val(m.get("values"))
                continue
            if kind == "union" or field == "p_next":
                continue
            method = re.sub(r"^pp?_", "", field)
            if field in {"device_name", "extension_name", "layer_name", "driver_info", "driver_name"}:
                setters.append(f"    c_string!({field}_as_c_str, {field});")
            if method not in methods or item.startswith("["):
                continue
            if field in ("p_code", "p_application_name", "p_engine_name", "p_name"):
                if field == "p_code":
                    setters.append("    shader_words!();")
                else:
                    setters.append(f"    string!({method}, {field});")
            elif item.startswith("*const ") and field.startswith("p_") and item != "*const c_void":
                count = m.get("len")
                target = item[7:]
                if count:
                    if not count.isidentifier():
                        continue
                    setters.append(f"    slice!({method}, {field}, {snake(count)}, {target});")
                else:
                    setters.append(f"    reference!({method}, {field}, {target});")
            elif field.startswith("pp_"):
                setters.append(f"    slice!({method}, {field}, {snake(m.get('len').split(',')[0])}, {item[7:]});")
            elif m.findtext("type") == "VkBool32":
                setters.append(f"    boolean!({method});")
            else:
                setters.append(f"    set!({method}, {field}, {item});")
        if marker:
            emit("    _borrow: std::marker::PhantomData<&'a ()>,")
        emit("}")
        if kind == "union":
            emit(f"opaque_debug!({ty});")
        plain = rust_type(name, "'_")
        emit(f"zeroed!({plain}" + (f", {tag}" if tag else "") + ");")
        if setters:
            generic = "<'a>" if marker else ""
            emit(f"impl{generic} {ty} {{")
            lines.extend(setters)
            emit("}")

    def signature(name):
        cmd = cmds[name]
        args = ", ".join(decl(m, "'_") for m in cmd.findall("param") if vulkan(m))
        result = cmd.findtext("proto/type")
        ret = "" if result == "void" else " -> " + rust_type(result)
        return f'unsafe extern "system" fn({args}){ret}'

    for table, names in TABLES.items():
        emit(f"\ncommands!({table}Fns {{")
        for name in names.split():
            emit(f"    vk{name}: {signature('vk' + name)},")
        emit("});")
    for platform in PLATFORMS:
        fn = f"vkCreate{platform}Surface{'EXT' if platform == 'Metal' else 'KHR'}"
        emit(f"pub(crate) type Create{platform}Surface = {signature(fn)};")
    out = ROOT / "src" / "vk" / "generated.rs"
    out.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

    # Produce slice-based calls for single-output and simple void commands.
    # Enumeration, WSI status codes and partial allocations are handled in api.rs.
    wrappers = ["//! Generated by tools/generate_scene.py.", "use super::*;", ""]
    for owner in ["Instance", "Device", "Timeline", "DebugUtils"]:
        wrappers.append(f"impl {owner} {{")
        for name in TABLES[owner].split():
            if name in MANUAL:
                continue
            command = cmds["vk"+name]
            args = [p for p in command.findall("param") if vulkan(p)]
            inputs, passed, checks = [], [], []
            output = None
            fallible = command.findtext("proto/type") == "VkResult"
            if args[0].findtext("type") in ("VkDevice", "VkInstance"):
                args.pop(0)
                passed.append("self.handle")
            if args and decl(args[-1]).startswith("*mut "):
                assert not args[-1].get("len"), name
                output = decl(args.pop())[5:]
            counts = {p.get("len"): snake(p.findtext("name")).removeprefix("p_")
                      for p in reversed(args) if p.get("len")}
            for p in args:
                key = p.findtext("name")
                arg = snake(key).removeprefix("p_")
                ty = decl(p, "'_")
                if key == "pAllocator":
                    passed.append("std::ptr::null()")
                    continue
                if key in counts:
                    passed.append(f"count({counts[key]})")
                    continue
                if p.get("len"):
                    first = counts[p.get("len")]
                    if arg != first:
                        checks.append(f"assert_eq!({arg}.len(), {first}.len());")
                    byte_slice = ty == "*const c_void"
                    ty = "&[u8]" if byte_slice else f"&[{ty[7:]}]"
                    passed.append(arg+".as_ptr()" + (".cast()" if byte_slice else ""))
                elif ty.startswith("*const "):
                    ty = "&" + ty[7:]
                    passed.append(arg)
                elif ty.startswith("*mut "):
                    ty = "&mut " + ty[5:]
                    passed.append(arg)
                else:
                    passed.append(arg)
                if p.findtext("type") == "VkBool32":
                    ty = "bool"
                    passed[-1] = f"u32::from({arg})"
                inputs.append(f"{arg}: {ty}")
            if output:
                checks.append(f"let mut out = {output}::default();")
                passed.append("&mut out")
            result = output or "()"
            if fallible:
                result = f"VkResult<{result}>"
            method = snake(name.removesuffix("KHR").removesuffix("EXT"))
            sig = ", ".join(["&self"] + inputs)
            if name == "SignalSemaphore":
                wrappers.append("    #[cfg(test)]")
            if len(inputs) > 6:
                wrappers.append("    #[allow(clippy::too_many_arguments)]")
            wrappers.append(f"    #[inline] pub unsafe fn {method}({sig})" +
                            ("" if result == "()" else f" -> {result}") + " {")
            for line in checks:
                wrappers.append("        "+line)
            call = f"unsafe {{ (self.fns.vk{name})({', '.join(passed)}) }}"
            if fallible:
                call += ".check()"
            if output:
                call += "?;\n        Ok(out)" if fallible else ";\n        out"
            wrappers.extend(["        " + call, "    }"])
        wrappers.append("}")
    (ROOT / "src/api/calls.rs").write_text("\n".join(wrappers)+"\n", encoding="utf-8", newline="\n")

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("xml", type=pathlib.Path)
    main(parser.parse_args().xml)
