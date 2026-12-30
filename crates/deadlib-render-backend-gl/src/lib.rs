//! Independent OpenGL renderer — no third-party or workspace dependencies.
//! Compact atlas and ordered sprite/mesh/attachment graph paths; independent of DeadSync.
pub mod cadence;
#[cfg(windows)]
pub mod dwm;
mod gl;
mod renderer;
pub mod scene;
pub mod waiter;
#[cfg(windows)]
mod wgl;
pub use renderer::{BorrowedSurface, Renderer};
use std::{fmt, time::Duration};
#[cfg(windows)]
pub use wgl::{
    LateSwapWait, SwapMethod, WglCapabilities, WglFormat, WglOptions, WglProfile, WglSyncSample,
};
/// Compact axis-aligned sprite in top-down normalized device coordinates.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Sprite {
    pub center: [f32; 2],
    pub size: [f32; 2],
    /// Left, top, right, bottom atlas coordinates.
    pub uv: [f32; 4],
    pub tint: [f32; 4],
}
const _: () = assert!(size_of::<Sprite>() == 48);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UploadMode {
    #[default]
    Auto,
    /// GL 4.4 / ARB_buffer_storage: persistent write-coherent mapping.
    Persistent,
    /// GL 3.3: fixed allocations, update only a fence-retired slot.
    SubData,
    /// GL 3.3: explicitly invalidate and map a retired range.
    Mapped,
    /// GL 3.3: driver-managed orphaning (comparison/fallback).
    Orphan,
}
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub width: u32,
    pub height: u32,
    pub max_sprites: usize,
    pub slots: usize,
    pub vsync: bool,
    pub upload: UploadMode,
    pub gpu_timing: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            width: 960,
            height: 540,
            max_sprites: 4096,
            slots: 2,
            vsync: false,
            upload: UploadMode::Auto,
            gpu_timing: false,
        }
    }
}
pub struct Atlas<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredReason {
    Suspended,
    GpuBusy,
}
#[derive(Clone, Copy, Debug)]
pub struct FrameReport {
    pub serial: u64,
    pub slot: usize,
    pub sprites: usize,
    /// Native VPF accounting: 4 per sprite, colored vertices, textured triangles.
    pub vertices: u64,
    pub wait_ns: u64,
    pub upload_ns: u64,
    pub record_ns: u64,
    pub present_ns: u64,
    pub swap_returned_at: std::time::Instant,
    /// Time elapsed in a prior submission when its slot was recycled.
    pub retired_gpu_ns: Option<u64>,
}
/// Presented means the swap request succeeded, not physical scanout.
#[derive(Clone, Copy, Debug)]
pub enum FrameOutcome {
    Presented(FrameReport),
    Deferred {
        reason: DeferredReason,
        wait_ns: u64,
    },
}
#[derive(Debug)]
pub enum Error {
    Unavailable(&'static str),
    Invalid(&'static str),
    Gl { operation: &'static str, code: u32 },
    Shader(String),
    Os(std::io::Error),
    Poisoned,
}
pub type Result<T> = std::result::Result<T, Error>;
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(s) => write!(f, "OpenGL capability unavailable: {s}"),
            Self::Invalid(s) => write!(f, "invalid OpenGL renderer request: {s}"),
            Self::Gl { operation, code } => write!(f, "{operation} failed: GL status 0x{code:04x}"),
            Self::Shader(s) => write!(f, "OpenGL shader: {s}"),
            Self::Os(e) => write!(f, "OpenGL surface: {e}"),
            Self::Poisoned => {
                f.write_str("OpenGL renderer must be recreated after a failed submission")
            }
        }
    }
}
impl std::error::Error for Error {}
#[inline]
pub(crate) fn nanos(d: Duration) -> u64 {
    d.as_nanos().min(u128::from(u64::MAX)) as u64
}
