//! Full ordered scene contract. Independent of Deadsync and its dependency graph.
use crate::Config;
#[cfg(windows)]
pub use crate::renderer::SceneRenderer;
#[cfg(any(windows, test))]
use crate::{Error, Result};
pub type Matrix = [f32; 16];
pub const IDENTITY: Matrix = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
/// Full native sprite data contract; world coordinates use Y up, and the
/// projection is a column-major OpenGL matrix. No per-sprite trigonometry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FullSprite {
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
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}
const _: () = assert!(size_of::<FullSprite>() == 100 && size_of::<MeshVertex>() == 24);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Alpha,
    Add,
    Multiply,
    Subtract,
    NoEffect,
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
    #[cfg(any(windows, test))]
    pub(crate) fn sampler(self, mut authored: Sampler, mesh: bool, policy: MeshSampler) -> Sampler {
        if let MeshSampler::Override(s) = policy {
            return Sampler {
                mipmaps: authored.mipmaps
                    && s.filter == Filter::Linear
                    && !matches!(self, Self::Target { .. }),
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
/// Retained attachment slots follow producer order, matching native GL.
/// Handles are unique among active passes. Direct self-sampling is invalid;
/// earlier/later and inactive targets may be sampled in producer order.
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
/// A single ordered GPU scene. Shared streams include all target passes.
/// Updates are validated before queue admission. A draw deferred before
/// recording consumes no updates; a DXGI busy result *after* recording
/// may have applied updates without presenting that scene.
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
/// Constant buffer ranges are optional on old runtimes. The fallback
/// binds preallocated small buffers, never requires a D3D11.1 interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraMode {
    #[default]
    Auto,
    Offset,
    Small,
}
#[derive(Clone, Copy, Debug)]
pub struct SceneConfig {
    pub surface: Config,
    pub max_mesh_vertices: usize,
    pub max_textured_vertices: usize,
    pub max_textured_instances: usize,
    pub max_retained_geometries: usize,
    pub max_retained_bytes: usize,
    pub max_targets: usize,
    pub max_textures: usize,
    pub max_camera_matrices: usize,
    pub cameras: CameraMode,
}
impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            surface: Config {
                max_sprites: 16384,
                ..Default::default()
            },
            max_mesh_vertices: 8192,
            max_textured_vertices: 32768,
            max_textured_instances: 4096,
            max_retained_geometries: 4096,
            max_retained_bytes: 16 * 1024 * 1024,
            max_targets: 64,
            max_textures: 1024,
            max_camera_matrices: 1024,
            cameras: CameraMode::Auto,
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
    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::TestWrite | Self::TestFailWrite)
    }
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
impl Sampler {
    #[cfg(windows)]
    pub(crate) fn slot(self) -> usize {
        usize::from(self.filter == Filter::Nearest)
            | (usize::from(self.wrap == Wrap::Repeat) << 1)
            | (usize::from(self.mipmaps) << 2)
    }
}
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub width: u32,
    pub height: u32,
    pub yuv: bool,
}
#[cfg(any(windows, test))]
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
                crate::valid_extent(width, height)
                    && pixels.len() == width as usize * height as usize * 4,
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
                    crate::valid_extent(width, height)
                        && width % 2 == 0
                        && height % 2 == 0
                        && n == Some(y.len())
                        && n.map(|n| n / 4) == Some(u.len())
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
}
#[cfg(any(windows, test))]
pub(crate) fn valid_range(first: u32, count: u32, len: usize) -> bool {
    u64::from(first) + u64::from(count) <= len as u64
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scene_layout_and_shape() {
        assert_eq!(size_of::<FullSprite>(), 100);
        assert_eq!(size_of::<TexturedInstance>(), 184);
        assert!(
            TextureData::Rgba {
                width: 1,
                height: 1,
                pixels: &[255; 4]
            }
            .shape()
            .is_ok()
        );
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
        assert!(!valid_range(u32::MAX, 1, 8));
        assert_eq!(
            TextureRef::Missing
                .sampler(
                    Sampler {
                        mipmaps: true,
                        ..Default::default()
                    },
                    true,
                    MeshSampler::DefaultRepeat
                )
                .wrap,
            Wrap::Repeat
        );
    }
}
