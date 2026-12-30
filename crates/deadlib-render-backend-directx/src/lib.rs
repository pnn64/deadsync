//! Native Direct3D 11 renderer with no Cargo dependencies or runtime shader compiler.
//! The renderer never advances the caller's simulation/audio clock.
#[cfg(windows)]
mod abi;
pub mod cadence;
#[cfg(windows)]
mod renderer;
pub mod scene;
pub mod waiter;
#[cfg(windows)]
pub use renderer::Renderer;
use std::fmt;
#[cfg(windows)]
use std::time::Duration;

/// Compact, axis-aligned, top-down normalized-device-coordinate sprite.
/// Matches the compact OpenGL sprite workload byte-for-byte.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub uv: [f32; 4],
    pub tint: [f32; 4],
}
const _: () = assert!(size_of::<Sprite>() == 48);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Geometry {
    #[default]
    Indexed,
    Strip,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UploadMode {
    #[default]
    Discard,
    /// After the slot's GPU event retires, overwrite the complete range.
    NoOverwrite,
    /// Fixed DEFAULT buffer, UpdateSubresource on a retired slot.
    Update,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FenceMode {
    /// Capability sweep, not an automatic performance recommendation.
    Auto,
    /// Original D3D11 runtime event queries; the measured default.
    #[default]
    EventQuery,
    /// D3D11.4 shared timeline fence: modern runtime/driver only.
    Native,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwapEffect {
    #[default]
    Auto,
    FlipDiscard,
    FlipSequential,
    /// Windows 7-compatible blit-model swap chain.
    Discard,
}
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub width: u32,
    pub height: u32,
    pub max_sprites: usize,
    pub slots: usize,
    pub buffers: u32,
    pub max_frame_latency: u32,
    pub vsync: bool,
    pub waitable: bool,
    pub nonblocking: bool,
    pub tearing: bool,
    pub swap_effect: SwapEffect,
    pub upload: UploadMode,
    pub geometry: Geometry,
    pub fence: FenceMode,
    pub gpu_timing: bool,
    /// Maximum requested device feature level (0xa000, 0xa100, 0xb000, 0xb100).
    pub max_feature_level: u32,
    /// Explicit diagnostic only, never silently switch hardware to WARP.
    pub warp: bool,
    pub debug: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            width: 960,
            height: 540,
            max_sprites: 4096,
            slots: 2,
            buffers: 2,
            max_frame_latency: 1,
            vsync: false,
            waitable: true,
            nonblocking: true,
            tearing: true,
            swap_effect: SwapEffect::Auto,
            upload: UploadMode::Discard,
            geometry: Geometry::Indexed,
            fence: FenceMode::EventQuery,
            gpu_timing: false,
            max_feature_level: 0xb100,
            warp: false,
            debug: false,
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
    QueueBusy,
    PresentBusy,
    Occluded,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameReport {
    /// A successful GPU submission may be retired even if Present was deferred.
    pub serial: u64,
    pub slot: usize,
    pub sprites: usize,
    pub vertices: u64,
    pub wait_ns: u64,
    pub queue_wait_ns: u64,
    pub upload_ns: u64,
    pub record_ns: u64,
    pub present_ns: u64,
    /// Successful window Present only. Offscreen submissions have no timestamp.
    pub present_returned_at: Option<std::time::Instant>,
    pub retired_serial: Option<u64>,
    pub retired_gpu_ns: Option<u64>,
}
#[derive(Clone, Copy, Debug)]
pub enum FrameOutcome {
    /// GPU command submission for offscreen, accepted DXGI present for a window.
    /// Neither is a physical display timestamp.
    Submitted(FrameReport),
    Deferred {
        reason: DeferredReason,
        report: FrameReport,
    },
}
#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    pub feature_level: u32,
    pub fence: FenceMode,
    pub swap_effect: SwapEffect,
    pub waitable: bool,
    pub tearing: bool,
    pub nonblocking: bool,
    pub max_frame_latency: Option<u32>,
}
/// DXGI-reported counters. The QPC sample describes refresh timing, not a
/// fabricated GPU-completion or per-frame physical scanout timestamp.
#[derive(Clone, Copy, Debug)]
pub struct PresentationStats {
    pub present_count: u32,
    pub present_refresh_count: u32,
    pub sync_refresh_count: u32,
    pub sync_qpc: i64,
}
#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Unavailable(&'static str),
    HResult { operation: &'static str, code: i32 },
    Os(std::io::Error),
    Timeout,
    Poisoned,
}
pub type Result<T> = std::result::Result<T, Error>;
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(s) => write!(f, "invalid DirectX request: {s}"),
            Self::Unavailable(s) => write!(f, "DirectX capability unavailable: {s}"),
            Self::HResult { operation, code } => {
                write!(f, "{operation}: HRESULT 0x{:08x}", *code as u32)
            }
            Self::Os(e) => write!(f, "DirectX Win32: {e}"),
            Self::Timeout => f.write_str("DirectX GPU wait timed out"),
            Self::Poisoned => {
                f.write_str("DirectX needs recreation after a failed operation")
            }
        }
    }
}
impl std::error::Error for Error {}
#[cfg(any(windows, test))]
fn valid_extent(w: u32, h: u32) -> bool {
    w <= 16384
        && h <= 16384
        && (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .is_some_and(|n| n <= isize::MAX as usize)
}
#[cfg(any(windows, test))]
fn validate(c: Config, a: &Atlas<'_>) -> Result<u32> {
    if !valid_extent(c.width, c.height)
        || !(1..=3).contains(&c.slots)
        || !(2..=3).contains(&c.buffers)
        || !(1..=3).contains(&c.max_frame_latency)
        || !matches!(c.max_feature_level, 0xa000 | 0xa100 | 0xb000 | 0xb100)
        || c.max_sprites == 0
    {
        return Err(Error::Invalid(
            "extent, buffers, latency, or sprite capacity",
        ));
    }
    if a.width == 0
        || a.height == 0
        || !valid_extent(a.width, a.height)
        || a.pixels.len() != a.width as usize * a.height as usize * 4
    {
        return Err(Error::Invalid("atlas extent/data mismatch"));
    }
    c.max_sprites
        .checked_mul(size_of::<Sprite>())
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| (n as usize) <= isize::MAX as usize)
        .ok_or(Error::Invalid("instance buffer overflow"))
}
#[cfg(windows)]
#[inline]
fn ns(d: Duration) -> u64 {
    d.as_nanos().min(u64::MAX as u128) as u64
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_texture_and_stream_sizes() {
        let a = Atlas {
            width: 1,
            height: 1,
            pixels: &[255; 4],
        };
        assert_eq!(validate(Config::default(), &a).unwrap(), 4096 * 48);
        for c in [
            Config {
                slots: 0,
                ..Default::default()
            },
            Config {
                buffers: 1,
                ..Default::default()
            },
            Config {
                max_sprites: usize::MAX,
                ..Default::default()
            },
            Config {
                width: 16385,
                ..Default::default()
            },
        ] {
            assert!(validate(c, &a).is_err());
        }
        assert!(validate(Config::default(), &Atlas { width: 2, ..a }).is_err());
    }
}
