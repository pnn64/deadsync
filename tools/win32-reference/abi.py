"""Generate compile-time checks against the pinned SDK projection in the scratch workspace."""
import re

PRELUDE = """
use std::{ffi::c_void, mem::{align_of, offset_of, size_of}};
use windows_sys::{core::*, Win32::{
    Devices::{Communication::*, Display::*, HumanInterfaceDevice::*}, Foundation::*,
    Graphics::{Dwm::*, Gdi::*}, Media::*, Security::*, Storage::FileSystem::*,
    System::{Com::*, Console::*, LibraryLoader::*, Threading::*},
    UI::{Input::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
}};
"""

# Local names for the SDK's anonymous unions and their members.
RECORDS = {
    "DeviceInfo": "RID_DEVICE_INFO_0",
    "UsageInfo": "HIDP_VALUE_CAPS_0",
    "UsageRange": "HIDP_VALUE_CAPS_0_0",
    "SingleUsage": "HIDP_VALUE_CAPS_0_1",
}
DISPLAY = {
    "dmPosition": "Anonymous1.Anonymous2.dmPosition",
    "dmDisplayOrientation": "Anonymous1.Anonymous2.dmDisplayOrientation",
    "dmDisplayFixedOutput": "Anonymous1.Anonymous2.dmDisplayFixedOutput",
    "dmDisplayFlags": "Anonymous2.dmDisplayFlags",
}
# The production declarations leave these pointers opaque.
POINTERS = {
    ("CreateFileW", 3): "SECURITY_ATTRIBUTES",
    ("CreateWaitableTimerExW", 0): "SECURITY_ATTRIBUTES",
    ("CreateDIBSection", 1): "BITMAPINFO",
    ("ValidateRect", 1): "RECT",
}


def checks(sources):
    lines = [PRELUDE]
    runtime = ["pub fn verify() {"]
    for module, text in sources.items():
        local = f"crate::{module}::"
        for name, body in re.findall(r"pub (?:struct|union) (\w+) \{([^}]*)\}", text):
            reference = RECORDS.get(name, name)
            lines.append("const _: () = {")
            for prop in ("size_of", "align_of"):
                lines.append(f"assert!({prop}::<{local}{name}>() == {prop}::<{reference}>());")
            for field in re.findall(r"pub ([\w#]+):", body):
                other = DISPLAY.get(field, field)
                lines.append(f"assert!(offset_of!({local}{name}, {field}) == offset_of!({reference}, {other}));")
            lines.append("};")
        for name, ty in re.findall(r"pub(?:\(crate\))? const (\w+): (\w+) =", text):
            if ty == "GUID":
                runtime.append(f"assert!(unsafe {{ std::mem::transmute::<_, [u8; 16]>({local}{name}) == std::mem::transmute::<_, [u8; 16]>({name}) }});")
            elif ty in ("HANDLE", "HWND", "PCWSTR"):
                runtime.append(f"assert_eq!({local}{name} as usize, {name} as usize);")
            else:
                lines.append(f"const _: () = assert!({local}{name} == {name});")
        # Assign the SDK function to the native signature, substituting SDK
        # records whose layouts were checked above. This also checks the ABI.
        functions = re.findall(r'pub(?:\(crate\))? fn (\w+)\(([^)]*)\)([^;]*);', text)
        if len(functions) != len(re.findall(r"pub(?:\(crate\))? fn ", text)):
            raise ValueError(f"unrecognized declaration in {module}")
        for name, params, ret in functions:
            args = []
            for entry in params.split(","):
                if not entry.strip():
                    continue
                ty = entry.split(":")[1].strip()
                opaque = POINTERS.get((name, len(args)))
                if opaque:
                    ty = ty.replace("c_void", opaque)
                args.append(ty)
            if name in ("GetWindowLongPtrW", "SetWindowLongPtrW"):
                lines.append('#[cfg(target_pointer_width = "64")]')
            lines.append(f'const _: unsafe extern "system" fn({", ".join(args)}){ret} = {name};')
    return "\n".join(lines + runtime + ["}"])
