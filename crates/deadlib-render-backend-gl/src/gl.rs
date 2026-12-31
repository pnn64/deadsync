//! Minimal OpenGL and GLES ABI. Resolve once for the lifetime of the context;
//! platform loaders own the function addresses. GL APIENTRY is system ABI.
use crate::{Error, Result};
use std::ffi::{CStr, c_char, c_void};
pub(crate) type Sync = *mut c_void;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Profile {
    Desktop,
    Es,
    Compatibility,
}

impl Profile {
    // GL_MAJOR_VERSION is itself an invalid query before desktop GL 3.0.
    fn parse(version: &str) -> Result<(Self, u32)> {
        let es = version.strip_prefix("OpenGL ES ");
        let mut parts = es.unwrap_or(version).split(|c: char| !c.is_ascii_digit());
        let mut next = || parts.next().and_then(|n| n.parse::<u32>().ok());
        match (es.is_some(), next(), next()) {
            (true, Some(major @ 3..), Some(_)) => Ok((Self::Es, major)),
            (false, Some(major @ 4..), Some(_)) | (false, Some(major @ 3), Some(3..)) => {
                Ok((Self::Desktop, major))
            }
            (false, Some(major @ 3), Some(_)) | (false, Some(major @ 2), Some(1..)) => {
                Ok((Self::Compatibility, major))
            }
            _ => Err(Error::Unavailable("desktop OpenGL 2.1 or OpenGL ES 3.0")),
        }
    }
}

macro_rules! table {
    ($table:ident { $(pub $extra:ident: $ty:ty,)* }
        $( $field:ident : $name:literal ($($arg:ty),*) $(-> $ret:ty)?; )*) => {
        pub(crate) struct $table {
            $(pub $extra: $ty,)*
            $(pub $field: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)*
        }
        impl $table {
            unsafe fn resolve(resolve: &mut impl FnMut(&CStr)->*const c_void, $( $extra: $ty, )*) -> Result<Self> {
                Ok(Self {
                    $($extra,)*
                    $($field: {
                        let p=resolve(CStr::from_bytes_with_nul(concat!($name,"\0").as_bytes()).unwrap());
                        if p.is_null(){return Err(Error::Unavailable($name));}
                        unsafe {std::mem::transmute::<*const c_void,unsafe extern "system" fn($($arg),*) $(-> $ret)?>(p)}
                    },)*
                })
            }
        }
    }
}
table! { Modern {
    pub buffer_storage: Option<unsafe extern "system" fn(u32,isize,*const c_void,u32)>,
    pub draw_arrays_base_instance: Option<unsafe extern "system" fn(u32,i32,i32,i32,u32)>,
    pub draw_base_instance: Option<unsafe extern "system" fn(u32,i32,u32,*const c_void,i32,u32)>,
}
    get_string_i: "glGetStringi"(u32,u32) -> *const c_char;
    map_buffer_range: "glMapBufferRange"(u32,isize,isize,u32) -> *mut c_void;
    unmap_buffer: "glUnmapBuffer"(u32) -> u8;
    gen_vaos: "glGenVertexArrays"(i32,*mut u32);
    delete_vaos: "glDeleteVertexArrays"(i32,*const u32);
    bind_vao: "glBindVertexArray"(u32);
    attrib_divisor: "glVertexAttribDivisor"(u32,u32);
    draw_arrays_instanced: "glDrawArraysInstanced"(u32,i32,i32,i32);
    draw_elements_instanced: "glDrawElementsInstanced"(u32,i32,u32,*const c_void,i32);
    fence: "glFenceSync"(u32,u32) -> Sync;
    client_wait: "glClientWaitSync"(Sync,u32,u64) -> u32;
    delete_sync: "glDeleteSync"(Sync);
}
table! { Framebuffers { pub float_texture: bool, }
    gen_framebuffers: "glGenFramebuffers"(i32,*mut u32);
    delete_framebuffers: "glDeleteFramebuffers"(i32,*const u32);
    bind_framebuffer: "glBindFramebuffer"(u32,u32);
    framebuffer_texture: "glFramebufferTexture2D"(u32,u32,u32,u32,i32);
    framebuffer_status: "glCheckFramebufferStatus"(u32) -> u32;
    gen_renderbuffers: "glGenRenderbuffers"(i32,*mut u32);
    delete_renderbuffers: "glDeleteRenderbuffers"(i32,*const u32);
    bind_renderbuffer: "glBindRenderbuffer"(u32,u32);
    renderbuffer_storage: "glRenderbufferStorage"(u32,u32,i32,i32);
    framebuffer_renderbuffer: "glFramebufferRenderbuffer"(u32,u32,u32,u32);
}
table! { Timers {}
    get_query: "glGetQueryiv"(u32,u32,*mut i32);
    gen_queries: "glGenQueries"(i32,*mut u32);
    delete_queries: "glDeleteQueries"(i32,*const u32);
    begin_query: "glBeginQuery"(u32,u32);
    end_query: "glEndQuery"(u32);
    query_available: "glGetQueryObjectuiv"(u32,u32,*mut u32);
    query_result: "glGetQueryObjectui64v"(u32,u32,*mut u64);
}
table! { Gl {
    pub profile: Profile,
    pub modern: Option<Modern>,
    pub fb: Option<Framebuffers>,
    pub timers: Option<Timers>,
}
    get_string: "glGetString"(u32) -> *const c_char;
    get_integer: "glGetIntegerv"(u32,*mut i32);
    get_error: "glGetError"() -> u32;
    enable: "glEnable"(u32);
    disable: "glDisable"(u32);
    viewport: "glViewport"(i32,i32,i32,i32);
    clear_color: "glClearColor"(f32,f32,f32,f32);
    clear: "glClear"(u32);
    depth_mask: "glDepthMask"(u8);
    depth_func: "glDepthFunc"(u32);
    front_face: "glFrontFace"(u32);
    color_mask: "glColorMask"(u8,u8,u8,u8);
    blend_func_separate: "glBlendFuncSeparate"(u32,u32,u32,u32);
    blend_equation: "glBlendEquation"(u32);
    active_texture: "glActiveTexture"(u32);
    gen_textures: "glGenTextures"(i32,*mut u32);
    delete_textures: "glDeleteTextures"(i32,*const u32);
    bind_texture: "glBindTexture"(u32,u32);
    texture_parameter: "glTexParameteri"(u32,u32,i32);
    tex_sub_image_2d: "glTexSubImage2D"(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void);
    tex_image_2d: "glTexImage2D"(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void);
    pixel_store: "glPixelStorei"(u32,i32);
    create_shader: "glCreateShader"(u32) -> u32;
    shader_source: "glShaderSource"(u32,i32,*const *const c_char,*const i32);
    compile_shader: "glCompileShader"(u32);
    get_shader: "glGetShaderiv"(u32,u32,*mut i32);
    shader_log: "glGetShaderInfoLog"(u32,i32,*mut i32,*mut c_char);
    delete_shader: "glDeleteShader"(u32);
    create_program: "glCreateProgram"() -> u32;
    attach_shader: "glAttachShader"(u32,u32);
    link_program: "glLinkProgram"(u32);
    get_program: "glGetProgramiv"(u32,u32,*mut i32);
    program_log: "glGetProgramInfoLog"(u32,i32,*mut i32,*mut c_char);
    use_program: "glUseProgram"(u32);
    delete_program: "glDeleteProgram"(u32);
    get_uniform: "glGetUniformLocation"(u32,*const c_char) -> i32;
    uniform_4fv: "glUniform4fv"(i32,i32,*const f32);
    uniform_matrix4fv: "glUniformMatrix4fv"(i32,i32,u8,*const f32);
    uniform_1i: "glUniform1i"(i32,i32);
    gen_buffers: "glGenBuffers"(i32,*mut u32);
    delete_buffers: "glDeleteBuffers"(i32,*const u32);
    bind_buffer: "glBindBuffer"(u32,u32);
    buffer_data: "glBufferData"(u32,isize,*const c_void,u32);
    buffer_subdata: "glBufferSubData"(u32,isize,isize,*const c_void);
    attrib_pointer: "glVertexAttribPointer"(u32,i32,u32,u8,i32,*const c_void);
    disable_attrib: "glDisableVertexAttribArray"(u32);
    enable_attrib: "glEnableVertexAttribArray"(u32);
    draw_arrays: "glDrawArrays"(u32,i32,i32);
    finish: "glFinish"();
    read_buffer: "glReadBuffer"(u32);
    read_pixels: "glReadPixels"(i32,i32,i32,i32,u32,u32,*mut c_void);
    bind_attrib: "glBindAttribLocation"(u32,u32,*const c_char);
}

impl Gl {
    /// Every non-null address must have the declared OpenGL ABI.
    pub(crate) unsafe fn load(mut resolve: impl FnMut(&CStr) -> *const c_void) -> Result<Self> {
        let address = resolve(c"glGetString");
        if address.is_null() {
            return Err(Error::Unavailable("glGetString"));
        }
        let string = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "system" fn(u32) -> *const c_char>(
                address,
            )
        };
        let get = |key| {
            let p = unsafe { string(key) };
            if p.is_null() {
                ""
            } else {
                unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
            }
        };
        let (profile, major) = Profile::parse(get(VERSION))?;
        let modern = if profile == Profile::Compatibility {
            None
        } else {
            macro_rules! optional {
                ($name:expr, $ty:ty) => {{
                    let p = resolve($name);
                    if profile != Profile::Desktop || p.is_null() {
                        None
                    } else {
                        Some(unsafe { std::mem::transmute::<*const c_void, $ty>(p) })
                    }
                }};
            }
            let storage = optional!(
                c"glBufferStorage",
                unsafe extern "system" fn(u32, isize, *const c_void, u32)
            );
            let arrays = optional!(
                c"glDrawArraysInstancedBaseInstance",
                unsafe extern "system" fn(u32, i32, i32, i32, u32)
            );
            let elements = optional!(
                c"glDrawElementsInstancedBaseInstance",
                unsafe extern "system" fn(u32, i32, u32, *const c_void, i32, u32)
            );
            Some(unsafe { Modern::resolve(&mut resolve, storage, arrays, elements)? })
        };
        let extensions = if major == 2 { get(EXTENSIONS) } else { "" };
        let has = |name| extensions.split_ascii_whitespace().any(|e| e == name);
        let fb = if major >= 3 || has("GL_ARB_framebuffer_object") {
            Some(unsafe {
                Framebuffers::resolve(&mut resolve, major >= 3 || has("GL_ARB_texture_float"))?
            })
        } else if has("GL_EXT_framebuffer_object") {
            Some(unsafe {
                Framebuffers::resolve(
                    &mut |name| {
                        let mut ext = name.to_bytes().to_vec();
                        ext.extend_from_slice(b"EXT\0");
                        resolve(CStr::from_bytes_with_nul(&ext).unwrap())
                    },
                    has("GL_ARB_texture_float"),
                )?
            })
        } else {
            None
        };
        let timers = if profile == Profile::Desktop {
            Some(unsafe { Timers::resolve(&mut resolve)? })
        } else {
            None
        };
        unsafe { Self::resolve(&mut resolve, profile, modern, fb, timers) }
    }
    pub fn modern(&self) -> &Modern {
        self.modern.as_ref().expect("instanced GL profile")
    }
    pub fn timers(&self) -> &Timers {
        self.timers.as_ref().expect("enabled desktop timer queries")
    }
    pub fn fb(&self) -> &Framebuffers {
        self.fb.as_ref().expect("validated offscreen target")
    }
}

pub(crate) const VERSION: u32 = 0x1F02;
pub(crate) const RENDERER: u32 = 0x1F01;
pub(crate) const EXTENSIONS: u32 = 0x1F03;
pub(crate) const NUM_EXTENSIONS: u32 = 0x821D;
pub(crate) const MAJOR_VERSION: u32 = 0x821B;
pub(crate) const MINOR_VERSION: u32 = 0x821C;
pub(crate) const MAX_TEXTURE_SIZE: u32 = 0x0D33;
pub(crate) const MAX_VIEWPORT_DIMS: u32 = 0x0D3A;
pub(crate) const COLOR_BUFFER_BIT: u32 = 0x4000;
pub(crate) const BLEND: u32 = 0x0BE2;
pub(crate) const DEPTH_TEST: u32 = 0x0B71;
pub(crate) const CULL_FACE: u32 = 0x0B44;
pub(crate) const SCISSOR_TEST: u32 = 0x0C11;
pub(crate) const STENCIL_TEST: u32 = 0x0B90;
pub(crate) const FRAMEBUFFER_SRGB: u32 = 0x8DB9;
pub(crate) const SRC_ALPHA: u32 = 0x0302;
pub(crate) const ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
pub(crate) const FUNC_ADD: u32 = 0x8006;
pub(crate) const TEXTURE_2D: u32 = 0x0DE1;
pub(crate) const TEXTURE0: u32 = 0x84C0;
pub(crate) const TEXTURE_MIN_FILTER: u32 = 0x2801;
pub(crate) const TEXTURE_MAG_FILTER: u32 = 0x2800;
pub(crate) const TEXTURE_WRAP_S: u32 = 0x2802;
pub(crate) const TEXTURE_WRAP_T: u32 = 0x2803;
pub(crate) const NEAREST: i32 = 0x2600;
pub(crate) const CLAMP_TO_EDGE: i32 = 0x812F;
pub(crate) const RGBA8: i32 = 0x8058;
pub(crate) const RGBA: u32 = 0x1908;
pub(crate) const UNSIGNED_BYTE: u32 = 0x1401;
pub(crate) const UNSIGNED_SHORT: u32 = 0x1403;
pub(crate) const FLOAT: u32 = 0x1406;
pub(crate) const UNPACK_ALIGNMENT: u32 = 0x0CF5;
pub(crate) const PACK_ALIGNMENT: u32 = 0x0D05;
pub(crate) const VERTEX_SHADER: u32 = 0x8B31;
pub(crate) const FRAGMENT_SHADER: u32 = 0x8B30;
pub(crate) const COMPILE_STATUS: u32 = 0x8B81;
pub(crate) const LINK_STATUS: u32 = 0x8B82;
pub(crate) const INFO_LOG_LENGTH: u32 = 0x8B84;
pub(crate) const ARRAY_BUFFER: u32 = 0x8892;
pub(crate) const PIXEL_UNPACK_BUFFER: u32 = 0x88ec;
pub(crate) const ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
pub(crate) const STREAM_DRAW: u32 = 0x88E0;
pub(crate) const STATIC_DRAW: u32 = 0x88E4;
pub(crate) const MAP_WRITE: u32 = 0x0002;
pub(crate) const MAP_INVALIDATE_RANGE: u32 = 0x0004;
pub(crate) const MAP_UNSYNCHRONIZED: u32 = 0x0020;
pub(crate) const MAP_PERSISTENT: u32 = 0x0040;
pub(crate) const MAP_COHERENT: u32 = 0x0080;
pub(crate) const TRIANGLES: u32 = 0x0004;
pub(crate) const SYNC_GPU_COMMANDS_COMPLETE: u32 = 0x9117;
pub(crate) const SYNC_FLUSH_COMMANDS_BIT: u32 = 1;
pub(crate) const ALREADY_SIGNALED: u32 = 0x911A;
pub(crate) const TIMEOUT_EXPIRED: u32 = 0x911B;
pub(crate) const CONDITION_SATISFIED: u32 = 0x911C;
pub(crate) const TIME_ELAPSED: u32 = 0x88BF;
pub(crate) const QUERY_COUNTER_BITS: u32 = 0x8864;
pub(crate) const QUERY_RESULT: u32 = 0x8866;
pub(crate) const QUERY_RESULT_AVAILABLE: u32 = 0x8867;
pub(crate) const BACK: u32 = 0x0405;

pub(crate) const FUNC_REVERSE_SUBTRACT: u32 = 0x800B;
pub(crate) const DST_COLOR: u32 = 0x0306;
pub(crate) const LINEAR: i32 = 0x2601;
pub(crate) const REPEAT: i32 = 0x2901;
pub(crate) const BASE_LEVEL: u32 = 0x813C;
pub(crate) const MAX_LEVEL: u32 = 0x813D;
pub(crate) const LUMINANCE: u32 = 0x1909;
pub(crate) const R8: i32 = 0x8229;
pub(crate) const RED: u32 = 0x1903;

pub(crate) const DEPTH_BUFFER_BIT: u32 = 0x0100;
pub(crate) const LEQUAL: u32 = 0x0203;
pub(crate) const GREATER: u32 = 0x0204;
pub(crate) const ALWAYS: u32 = 0x0207;
pub(crate) const CW: u32 = 0x0900;
pub(crate) const CCW: u32 = 0x0901;
pub(crate) const FRAMEBUFFER: u32 = 0x8D40;
pub(crate) const RENDERBUFFER: u32 = 0x8D41;
pub(crate) const MAX_RENDERBUFFER_SIZE: u32 = 0x84E8;
pub(crate) const COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub(crate) const DEPTH_ATTACHMENT: u32 = 0x8D00;
pub(crate) const DEPTH_COMPONENT16: u32 = 0x81A5;
pub(crate) const FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub(crate) const RGBA16F: i32 = 0x881A;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_selects_the_scene_path() {
        for (text, profile) in [
            ("2.1.0 - Build 8.15.10.2555", Profile::Compatibility),
            ("3.2 Mesa", Profile::Compatibility),
            ("3.3 (Core Profile) Mesa", Profile::Desktop),
            ("4.6.0 NVIDIA", Profile::Desktop),
            ("OpenGL ES 3.0 Mesa", Profile::Es),
            ("OpenGL ES 3.2 vendor", Profile::Es),
        ] {
            assert_eq!(Profile::parse(text).unwrap().0, profile);
        }
        for text in ["2.0", "OpenGL ES 2.0", "OpenGL ES-CM 1.1", "unknown"] {
            assert!(Profile::parse(text).is_err());
        }
    }
}
