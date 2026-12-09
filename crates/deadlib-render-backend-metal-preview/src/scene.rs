//! Dependency-free full native Metal scene contract. The original specialized sprite API remains available.
use crate::Config;
#[cfg(target_os = "macos")]
pub use crate::renderer::SceneRenderer;
pub use crate::{Blend, Filter, IDENTITY, Matrix, Sprite as FullSprite, Wrap};
#[cfg(any(target_os = "macos", test))]
use crate::{Error, Result};
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}
const _: () = assert!(size_of::<FullSprite>() == 100 && size_of::<MeshVertex>() == 24);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sampler {
    pub filter: Filter,
    pub wrap: Wrap,
    pub mipmaps: bool,
}
/// Renderer-local, generation-checked logical texture ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}
/// Renderer-local image, or a logical AFT reference carrying its sprite filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureRef {
    Image(TextureId),
    Target {
        handle: u64,
        nearest: bool,
    },
    /// No image: skip a primary draw; for an additive material use the primary.
    Missing,
}
impl From<TextureId> for TextureRef {
    fn from(id: TextureId) -> Self {
        Self::Image(id)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshSampler {
    #[default]
    DefaultRepeat,
    Texture,
    Override(Sampler),
}
impl TextureRef {
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn sampler(self, mut authored: Sampler, mesh: bool, policy: MeshSampler) -> Sampler {
        if let MeshSampler::Override(s) = policy {
            return Sampler {
                mipmaps: authored.mipmaps && s.filter == Filter::Linear,
                ..s
            };
        }
        if mesh && policy == MeshSampler::DefaultRepeat {
            authored.wrap = Wrap::Repeat;
        }
        if matches!(self, Self::Target { nearest: true, .. }) {
            authored.filter = Filter::Nearest;
            authored.mipmaps = false;
        }
        authored
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TexturedVertex {
    pub normal: [f32; 4],
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub tex_matrix_scale: [f32; 2],
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TexturedInstance {
    pub model_col0: [f32; 4],
    pub model_col1: [f32; 4],
    pub model_col2: [f32; 4],
    pub model_col3: [f32; 4],
    pub tint: [f32; 4],
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    pub uv_tex_shift: [f32; 2],
    pub texture_mask: f32,
    pub cull_mode: f32,
    pub sphere_rows: [[f32; 4]; 3],
    pub additive_uv: [f32; 4],
    /// Producer metadata, not read by the GPU; additive image is on the run.
    pub additive_texture: u64,
}
const _: () = assert!(size_of::<TexturedVertex>() == 60 && size_of::<TexturedInstance>() == 184);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeometryId(pub(crate) u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geometry {
    Transient { first: u32, count: u32 },
    Retained(GeometryId),
}
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Depth {
    #[default]
    Off,
    Write,
    Test,
    TestWrite,
    TestFail,
    TestFailWrite,
}
impl Depth {
    pub const fn from_flags(test: bool, write: bool, fail: bool) -> Self {
        match (test, write, fail) {
            (false, false, _) => Self::Off,
            (false, true, _) => Self::Write,
            (true, false, false) => Self::Test,
            (true, true, false) => Self::TestWrite,
            (true, false, true) => Self::TestFail,
            (true, true, true) => Self::TestFailWrite,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexturedRun {
    pub first: u32,
    pub count: u32,
    pub geometry: Geometry,
    pub texture: TextureRef,
    pub additive: TextureRef,
    pub blend: Blend,
    pub camera: u8,
    pub sampler: MeshSampler,
    pub depth: Depth,
    pub clear_depth: bool,
}
/// Each pass draws ranges in the frame's shared streams; cameras are local.
/// Retained attachment slots follow native Metal producer order.
/// Handles are unique among active passes. Direct self-sampling is invalid;
/// earlier/later active targets may be sampled in producer order. The existing
/// native Metal backend always uses BGRA8, the full allocation viewport and
/// freshly cleared depth, even when the producer requests other modes; this
/// preview preserves that contract for now. Forward samples of newly allocated
/// targets are initialized to their defined clear color rather than stale
/// private allocation data.
#[derive(Clone, Copy)]
pub struct OffscreenPass<'a> {
    pub handle: u64,
    pub width: u32,
    pub height: u32,
    pub viewport: [u32; 2],
    pub float_color: bool,
    pub alpha: bool,
    pub depth: bool,
    pub preserve: bool,
    pub cameras: &'a [Matrix],
    pub ops: &'a [DrawOp],
}
#[derive(Clone, Copy, Debug)]
pub enum TextureData<'a> {
    Rgba {
        width: u32,
        height: u32,
        pixels: &'a [u8],
    },
    Yuv420 {
        width: u32,
        height: u32,
        y: &'a [u8],
        u: &'a [u8],
        v: &'a [u8],
        levels: [f32; 4],
        coeffs: [f32; 4],
    },
}
#[derive(Clone, Copy, Debug)]
pub struct TextureUpdate<'a> {
    pub texture: TextureId,
    pub data: TextureData<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpriteRun {
    pub first: u32,
    pub count: u32,
    pub texture: TextureRef,
    pub blend: Blend,
    pub camera: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshRun {
    pub first: u32,
    pub count: u32,
    pub blend: Blend,
    pub camera: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawOp {
    Sprite(SpriteRun),
    Mesh(MeshRun),
    Textured(TexturedRun),
}
/// All operations are in final painter order. Texture updates are applied
/// before any of the draws, only after a frame slot retires. All inputs are
/// checked before updating; invalid or deferred frames leave textures intact.
/// Passing no update reuses the latest logical texture contents. All run
/// ranges address these shared streams, including offscreen runs, and the
/// capacity limits apply to their sums. Offscreen passes execute before ops.
pub struct SceneFrame<'a> {
    pub clear_color: [f32; 4],
    pub projection: Matrix,
    pub cameras: &'a [Matrix],
    pub sprites: &'a [FullSprite],
    pub mesh: &'a [MeshVertex],
    pub textured_vertices: &'a [TexturedVertex],
    pub textured_instances: &'a [TexturedInstance],
    pub targets: &'a [OffscreenPass<'a>],
    pub ops: &'a [DrawOp],
    pub updates: &'a [TextureUpdate<'a>],
}

/// Fixed capacity limits. Allocating, changing targets or admitting retained
/// resources is a cold path; dynamic image upload capacity is per frame slot.
#[derive(Clone, Copy, Debug)]
pub struct SceneConfig {
    pub surface: Config,
    /// Precompile both sprite geometry paths. Use the non-indexed path for
    /// simple frames, indexed quads for offscreen-composed scenes. Disable to
    /// select the fixed `surface.geometry` policy.
    pub adaptive_geometry: bool,
    pub max_mesh_vertices: usize,
    pub max_textured_vertices: usize,
    pub max_textured_instances: usize,
    pub max_retained_geometries: usize,
    pub max_retained_bytes: usize,
    pub max_targets: usize,
    pub max_textures: usize,
    pub max_upload_bytes: usize,
}
impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            // The full graph has materially more GPU exposure than the
            // compact sprite renderer. Three stores were more reliable on
            // the older Intel GPU, without increasing the drawable pool.
            surface: Config {
                slots: 3,
                ..Config::default()
            },
            adaptive_geometry: true,
            max_mesh_vertices: 8192,
            max_textured_vertices: 32768,
            max_textured_instances: 4096,
            max_retained_geometries: 4096,
            max_retained_bytes: 16 * 1024 * 1024,
            max_targets: 64,
            max_textures: 1024,
            max_upload_bytes: 16 * 1024 * 1024,
        }
    }
}
impl Depth {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Write,
        Self::Test,
        Self::TestWrite,
        Self::TestFail,
        Self::TestFailWrite,
    ];
    pub const fn tests(self) -> bool {
        !matches!(self, Self::Off | Self::Write)
    }
    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::TestWrite | Self::TestFailWrite)
    }
    pub const fn on_fail(self) -> bool {
        matches!(self, Self::TestFail | Self::TestFailWrite)
    }
}
impl Sampler {
    #[cfg(target_os = "macos")]
    pub(crate) fn slot(self) -> usize {
        usize::from(self.filter == Filter::Nearest)
            | (usize::from(self.wrap == Wrap::Repeat) << 1)
            | (usize::from(self.mipmaps) << 2)
    }
}
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub width: u32,
    pub height: u32,
    pub yuv: bool,
}
#[cfg(any(target_os = "macos", test))]
impl TextureData<'_> {
    pub(crate) fn shape(self) -> Result<Shape> {
        let (w, h, yuv, valid) = match self {
            Self::Rgba {
                width,
                height,
                pixels,
            } => (
                width,
                height,
                false,
                crate::extent_bytes(width, height) == Some(pixels.len()),
            ),
            Self::Yuv420 {
                width,
                height,
                y,
                u,
                v,
                ..
            } => {
                let n = (width as usize).checked_mul(height as usize);
                (
                    width,
                    height,
                    true,
                    width % 2 == 0
                        && height % 2 == 0
                        && n == Some(y.len())
                        && n.map(|x| x / 4) == Some(u.len())
                        && u.len() == v.len(),
                )
            }
        };
        if w == 0 || h == 0 || !valid {
            return Err(Error::Invalid("texture planes or extent"));
        }
        Ok(Shape {
            width: w,
            height: h,
            yuv,
        })
    }
    /// Tight pixel rows; each plane starts at a pixel-aligned offset.
    pub(crate) fn upload_end(self, offset: usize) -> Result<usize> {
        self.shape()?;
        let add = |start: usize, len: usize| {
            start
                .checked_add(3)
                .map(|x| x & !3)
                .and_then(|x| x.checked_add(len))
                .filter(|&x| x <= isize::MAX as usize)
                .ok_or(Error::Invalid("texture upload overflow"))
        };
        match self {
            Self::Rgba { pixels, .. } => add(offset, pixels.len()),
            Self::Yuv420 { y, u, v, .. } => add(add(add(offset, y.len())?, u.len())?, v.len()),
        }
    }
}
#[cfg(any(target_os = "macos", test))]
pub(crate) fn valid_range(first: u32, count: u32, len: usize) -> bool {
    u64::from(first) + u64::from(count) <= len as u64
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tight_planes_and_alignment() {
        let p = TextureData::Yuv420 {
            width: 2,
            height: 2,
            y: &[1; 4],
            u: &[2],
            v: &[3],
            levels: [0.; 4],
            coeffs: [0.; 4],
        };
        assert_eq!(p.upload_end(1).unwrap(), 13);
        assert!(
            TextureData::Yuv420 {
                width: 3,
                height: 2,
                y: &[0; 6],
                u: &[0],
                v: &[0],
                levels: [0.; 4],
                coeffs: [0.; 4]
            }
            .shape()
            .is_err()
        );
        assert!(
            TextureData::Rgba {
                width: 0,
                height: 1,
                pixels: &[]
            }
            .shape()
            .is_err()
        );
        assert!(!valid_range(u32::MAX, 2, 8));
    }
    #[test]
    fn sampling_policy_matches_native() {
        let s = Sampler {
            filter: Filter::Linear,
            wrap: Wrap::Clamp,
            mipmaps: true,
        };
        let r = TextureRef::Missing.sampler(s, true, MeshSampler::DefaultRepeat);
        assert_eq!(r.wrap, Wrap::Repeat);
        assert!(r.mipmaps);
        let n = TextureRef::Target {
            handle: 1,
            nearest: true,
        }
        .sampler(s, false, MeshSampler::Texture);
        assert_eq!(n.filter, Filter::Nearest);
        assert!(!n.mipmaps);
        assert!(
            !TextureRef::Missing
                .sampler(
                    s,
                    true,
                    MeshSampler::Override(Sampler {
                        filter: Filter::Nearest,
                        ..s
                    })
                )
                .mipmaps
        );
    }
}
