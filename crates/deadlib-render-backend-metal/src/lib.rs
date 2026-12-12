//! Standalone Metal renderer. Only the OS-provided Objective-C runtime and
//! Metal/QuartzCore frameworks; no Cargo dependencies or build script.
#[cfg(target_os = "macos")]
pub mod appkit;
pub mod cadence;
pub mod presentation;
pub use presentation::{AcquireMode, AcquireStats, PresentationStats, PresentedSample};
#[cfg(target_os = "macos")]
mod objc;
#[cfg(target_os = "macos")]
mod renderer;
pub mod scene;
#[cfg(target_os = "macos")]
pub use renderer::Renderer;
use std::fmt;

pub type Matrix = [f32; 16];
pub const IDENTITY: Matrix = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
/// Full native sprite input layout, in Y-up world coordinates. The checked-in
/// Metal shader reads initialized packed float lanes, not Rust internals.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    pub center: [f32; 4],
    pub size: [f32; 2],
    pub rot_sin_cos: [f32; 2],
    pub tint: [f32; 4],
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    pub local_offset: [f32; 2],
    pub local_offset_rot_sin_cos: [f32; 2],
    pub edge_fade: [f32; 4],
    pub texture_mask: f32,
}
const _: () = assert!(size_of::<Sprite>() == 100);
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Alpha,
    Add,
    Multiply,
    Subtract,
    NoEffect,
}
impl Blend {
    pub const ALL: [Self; 5] = [
        Self::Alpha,
        Self::Add,
        Self::Multiply,
        Self::Subtract,
        Self::NoEffect,
    ];
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    #[default]
    Linear,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
    #[default]
    Clamp,
    Repeat,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Geometry {
    Indexed,
    #[default]
    NonIndexed,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaitMode {
    #[default]
    Adaptive,
    Spin,
}
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub width: u32,
    pub height: u32,
    pub max_sprites: usize,
    /// GPU upload slots, independent of the CAMetalLayer drawable pool.
    pub slots: usize,
    pub drawables: usize,
    pub vsync: bool,
    pub geometry: Geometry,
    pub wait: WaitMode,
    /// Drawable acquisition strategy; worker policies never queue scenes.
    pub acquire: AcquireMode,
    /// Opt-in Core Animation presentation callbacks (diagnostic).
    pub present_feedback: bool,
    pub filter: Filter,
    pub wrap: Wrap,
    /// Allow blitting the window drawable. Offscreen capture is always available.
    pub capture: bool,
    /// Read optional retired command-buffer GPU timing, not a display timestamp.
    pub gpu_timing: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            width: 960,
            height: 540,
            max_sprites: 16384,
            slots: 2,
            drawables: 3,
            vsync: false,
            geometry: Geometry::NonIndexed,
            wait: WaitMode::Adaptive,
            acquire: AcquireMode::Direct,
            present_feedback: false,
            filter: Filter::Linear,
            wrap: Wrap::Clamp,
            capture: false,
            gpu_timing: false,
        }
    }
}
pub struct Atlas<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub first: u32,
    pub count: u32,
    pub blend: Blend,
    pub camera: u8,
}
pub struct Frame<'a> {
    pub sprites: &'a [Sprite],
    pub runs: &'a [Run],
    pub cameras: &'a [Matrix],
    pub projection: Matrix,
    pub clear: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredReason {
    Suspended,
    GpuBusy,
    DrawableUnavailable,
    /// One native acquire is still in progress on the worker.
    DrawablePending,
}
#[derive(Clone, Copy, Debug)]
pub struct FrameReport {
    pub serial: u64,
    pub slot: usize,
    pub sprites: u64,
    pub vertices: u64,
    pub wait_ns: u64,
    pub upload_ns: u64,
    pub acquire_ns: u64,
    /// Driver call on the acquisition worker, distinct from render-thread wait.
    pub drawable_worker_ns: Option<u64>,
    /// Time between a worker returning the drawable and consuming it.
    pub drawable_held_ns: u64,
    pub record_ns: u64,
    pub submit_ns: u64,
    /// Serial of the retired slot, if one was recycled.
    pub retired_serial: Option<u64>,
    pub retired_gpu_ns: Option<u64>,
}
#[derive(Clone, Copy, Debug)]
pub enum FrameOutcome {
    Submitted(FrameReport),
    Deferred {
        reason: DeferredReason,
        wait_ns: u64,
        acquire_ns: u64,
    },
}
#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Unavailable(&'static str),
    Driver(String),
    Poisoned,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(x) => write!(f, "invalid Metal renderer request: {x}"),
            Self::Unavailable(x) => write!(f, "Metal capability unavailable: {x}"),
            Self::Driver(x) => write!(f, "Metal driver: {x}"),
            Self::Poisoned => f.write_str("Metal renderer command stream failed"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
#[cfg(any(target_os = "macos", test))]
fn extent_bytes(w: u32, h: u32) -> Option<usize> {
    (w as usize)
        .checked_mul(h as usize)?
        .checked_mul(4)
        .filter(|&n| n <= isize::MAX as usize)
}
#[cfg(any(target_os = "macos", test))]
fn validate_config(c: Config, a: &Atlas<'_>) -> Result<usize> {
    if extent_bytes(c.width, c.height).is_none()
        || c.max_sprites == 0
        || c.max_sprites > u32::MAX as usize
        || !(1..=3).contains(&c.slots)
        || !(2..=3).contains(&c.drawables)
        || a.width == 0
        || a.height == 0
        || extent_bytes(a.width, a.height) != Some(a.rgba.len())
    {
        return Err(Error::Invalid("configuration or atlas"));
    }
    c.max_sprites
        .checked_mul(size_of::<Sprite>())
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or(Error::Invalid("sprite capacity"))
}
#[cfg(any(target_os = "macos", test))]
fn validate_frame(frame: &Frame<'_>, capacity: usize) -> Result<u64> {
    if frame.sprites.len() > capacity {
        return Err(Error::Invalid("sprite capacity exceeded"));
    }
    let mut count = 0u64;
    for r in frame.runs {
        if u64::from(r.first) + u64::from(r.count) > frame.sprites.len() as u64 {
            return Err(Error::Invalid("sprite range"));
        }
        count = count.saturating_add(u64::from(r.count));
    }
    Ok(count)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_layout() {
        assert_eq!(std::mem::offset_of!(Sprite, center), 0);
        assert_eq!(std::mem::offset_of!(Sprite, tint), 32);
        assert_eq!(std::mem::offset_of!(Sprite, uv_scale), 48);
        assert_eq!(std::mem::offset_of!(Sprite, local_offset), 64);
        assert_eq!(std::mem::offset_of!(Sprite, edge_fade), 80);
        assert_eq!(std::mem::offset_of!(Sprite, texture_mask), 96);
    }
    #[test]
    fn invalid_frame_does_not_wrap() {
        let sprites = [Sprite::default(); 2];
        let runs = [Run {
            first: u32::MAX,
            count: 2,
            blend: Blend::Alpha,
            camera: 0,
        }];
        let f = Frame {
            sprites: &sprites,
            runs: &runs,
            cameras: &[],
            projection: IDENTITY,
            clear: [0.; 4],
        };
        assert!(validate_frame(&f, 2).is_err());
        assert!(validate_frame(&f, 1).is_err());
    }
    #[test]
    fn config_and_texture_bounds() {
        let atlas = Atlas {
            width: 1,
            height: 1,
            rgba: &[255; 4],
        };
        assert_eq!(
            validate_config(
                Config {
                    max_sprites: 8,
                    ..Default::default()
                },
                &atlas
            )
            .unwrap(),
            800
        );
        assert!(
            validate_config(
                Config {
                    slots: 0,
                    ..Default::default()
                },
                &atlas
            )
            .is_err()
        );
        assert!(validate_config(Config::default(), &Atlas { width: 2, ..atlas }).is_err());
    }
}
