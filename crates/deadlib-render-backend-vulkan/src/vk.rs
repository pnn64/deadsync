//! Vulkan 1.1 scene ABI. Only the types and commands used by this renderer
//! are generated. The game never needs headers, a build script or an SDK.
#![allow(dead_code)]
use std::ffi::{CStr, c_char, c_ulong, c_void};
pub type Bool32 = u32;
pub const FALSE: u32 = 0;
pub const TRUE: u32 = 1;
pub const QUEUE_FAMILY_IGNORED: u32 = u32::MAX;
pub const SUBPASS_EXTERNAL: u32 = u32::MAX;
pub const WHOLE_SIZE: u64 = u64::MAX;
pub const fn make_api_version(variant: u32, major: u32, minor: u32, patch: u32) -> u32 {
    variant << 29 | major << 22 | minor << 12 | patch
}
pub fn api_version_major(v: u32) -> u32 {
    (v >> 22) & 127
}
pub fn api_version_minor(v: u32) -> u32 {
    (v >> 12) & 1023
}
pub const API_VERSION_1_0: u32 = make_api_version(0, 1, 0, 0);
pub const API_VERSION_1_1: u32 = make_api_version(0, 1, 1, 0);
pub const API_VERSION_1_2: u32 = make_api_version(0, 1, 2, 0);
pub const API_VERSION_1_3: u32 = make_api_version(0, 1, 3, 0);
type DebugCallback = Option<
    unsafe extern "system" fn(
        DebugUtilsMessageSeverityFlagsEXT,
        DebugUtilsMessageTypeFlagsEXT,
        *const DebugUtilsMessengerCallbackDataEXT<'_>,
        *mut c_void,
    ) -> Bool32,
>;

macro_rules! handle {
    ($name:ident, $ty:ty) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
        #[repr(transparent)]
        pub(crate) struct $name($ty);
        impl $name {
            pub const fn null() -> Self {
                Self(0)
            }
            pub const fn as_raw(self) -> $ty {
                self.0
            }
        }
    };
}
// Unknown values returned by newer drivers must also be valid Rust values.
macro_rules! values {
    ($name:ident { $($item:ident = $value:expr,)* }) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(transparent)]
        pub(crate) struct $name(i32);
        impl $name {
            $(pub const $item: Self = Self($value);)*
            pub const fn from_raw(n:i32)->Self { Self(n) }
            pub const fn as_raw(self)->i32 { self.0 }
        }
        impl std::fmt::Debug for $name {
            fn fmt(&self, f:&mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match *self {
                    $(Self::$item => f.write_str(stringify!($item)),)*
                    _ => self.0.fmt(f)
                }
            }
        }
    };
}
macro_rules! flags {
    ($name:ident { $($item:ident = $value:expr,)* }) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
        #[repr(transparent)]
        pub(crate) struct $name(u32);
        impl $name {
            $(pub const $item: Self = Self($value);)*
            pub const fn empty()->Self { Self(0) }
            pub const fn from_raw(bits:u32)->Self { Self(bits) }
            pub const fn as_raw(self)->u32 { self.0 }
            pub const fn contains(self,other:Self)->bool { self.0 & other.0 == other.0 }
            pub const fn intersects(self,other:Self)->bool { self.0 & other.0 != 0 }
            pub const fn is_empty(self)->bool { self.0==0 }
        }
        impl std::ops::Not for $name {
            type Output = Self;
            fn not(self)->Self {Self(!self.0)}
        }
        impl std::ops::BitOr for $name {
            type Output = Self;
            fn bitor(self,r:Self)->Self {Self(self.0 | r.0)}
        }
        impl std::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, r:Self) { self.0 |= r.0; }
        }
        impl std::ops::BitAnd for $name {
            type Output = Self;
            fn bitand(self,r:Self)->Self {Self(self.0 & r.0)}
        }
    };
}
macro_rules! zeroed {
    ($name:ty $(,$tag:expr)?) => {
        impl Default for $name {
            fn default()->Self {
                // All fields are plain numbers, raw pointers, nullable callbacks
                // or records composed of these. No Rust enum discriminants.
                #[allow(unused_mut)]
                let mut value: Self = unsafe { std::mem::zeroed() };
                $(value.s_type = $tag;)?
                value
            }
        }
    };
}
macro_rules! opaque_debug {
    ($name:ty) => {
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(stringify!($name))
            }
        }
    };
}
macro_rules! set {
    ($method:ident,$field:ident,$ty:ty) => {
        pub fn $method(mut self, v: $ty) -> Self {
            self.$field = v;
            self
        }
    };
}
macro_rules! boolean {
    ($field:ident) => {
        pub fn $field(mut self, v: bool) -> Self {
            self.$field = u32::from(v);
            self
        }
    };
}
macro_rules! slice {
    ($method:ident,$field:ident,$count:ident,$ty:ty) => {
        pub fn $method(mut self, v: &'a [$ty]) -> Self {
            self.$count = v.len().try_into().expect("Vulkan array count");
            self.$field = v.as_ptr();
            self
        }
    };
}
macro_rules! reference {
    ($method:ident,$field:ident,$ty:ty) => {
        pub fn $method(mut self, v: &'a $ty) -> Self {
            self.$field = v;
            self
        }
    };
}
macro_rules! string {
    ($method:ident,$field:ident) => {
        pub fn $method(mut self, v: &'a CStr) -> Self {
            self.$field = v.as_ptr();
            self
        }
    };
}
macro_rules! c_string {
    ($method:ident,$field:ident) => {
        pub fn $method(&self) -> std::result::Result<&CStr, std::ffi::FromBytesUntilNulError> {
            // Vulkan character arrays have fixed size, including a trailing NUL.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.$field.as_ptr().cast(), self.$field.len())
            };
            CStr::from_bytes_until_nul(bytes)
        }
    };
}
macro_rules! shader_words {
    () => {
        pub fn code(mut self, words: &'a [u32]) -> Self {
            self.code_size = size_of_val(words);
            self.p_code = words.as_ptr();
            self
        }
    };
}
macro_rules! commands {
    ($table:ident { $($name:ident: $ty:ty,)* }) => {
        #[allow(non_snake_case)]
        pub(crate) struct $table {$(pub $name:$ty,)*}
        impl $table {
            // The resolver must return the Vulkan command named by each
            // registry declaration for the live instance or device.
            pub unsafe fn load(mut resolve:impl FnMut(&CStr)->*const c_void)->VkResult<Self> {
                Ok(Self {
                    $($name: {
                        let name=CStr::from_bytes_with_nul(concat!(stringify!($name),"\0").as_bytes()).unwrap();
                        let ptr=resolve(name);
                        if ptr.is_null() {return Err(Result::ERROR_EXTENSION_NOT_PRESENT);}
                        unsafe {std::mem::transmute::<*const c_void,$ty>(ptr)}
                    },)*
                })
            }
        }
    };
}

#[rustfmt::skip]
#[path = "vk/generated.rs"]
mod generated;
pub(crate) use generated::*;
pub(crate) type VkResult<T> = std::result::Result<T, Result>;
impl std::fmt::Display for Result {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Vulkan {self:?} ({})", self.as_raw())
    }
}
impl std::error::Error for Result {}
impl Result {
    pub fn check(self) -> VkResult<()> {
        if self == Self::SUCCESS {
            Ok(())
        } else {
            Err(self)
        }
    }
}

// Limit stack extension chains to relationships used by this renderer.
// The borrowed extension cannot move while the parent can still be submitted.
pub trait ExtensionOf<P> {
    fn link(&mut self, previous: *const c_void);
}
macro_rules! chain {
    ($parent:ident: $($child:ident),+) => {
        $(impl ExtensionOf<$parent<'_>> for $child<'_> {
            fn link(&mut self, previous:*const c_void) { self.p_next=previous.cast_mut(); }
        })+
        impl<'a> $parent<'a> {
            pub fn push_next<T:ExtensionOf<Self>>(mut self, extension:&'a mut T)->Self {
                extension.link(self.p_next);
                self.p_next=std::ptr::from_mut(extension).cast();
                self
            }
        }
    };
}
chain!(InstanceCreateInfo: ValidationFeaturesEXT);
chain!(DeviceCreateInfo: PhysicalDeviceTimelineSemaphoreFeatures);
chain!(PhysicalDeviceFeatures2: PhysicalDeviceTimelineSemaphoreFeatures);
chain!(PhysicalDeviceProperties2: PhysicalDeviceDriverProperties, PhysicalDevicePCIBusInfoPropertiesEXT);
chain!(MemoryAllocateInfo: MemoryDedicatedAllocateInfo);
chain!(MemoryRequirements2: MemoryDedicatedRequirements);
chain!(SemaphoreCreateInfo: SemaphoreTypeCreateInfo);
chain!(SubmitInfo: TimelineSemaphoreSubmitInfo);
