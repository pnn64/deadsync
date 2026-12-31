//! Ordered texture updates use a bounded pool of physical images. A logical
//! texture ID is stable; the newest contents persist when no update arrives.
use super::{Filter, Sampler, TextureData, TextureId, TextureUpdate, TextureVersions, Wrap};
use crate::{
    Error, Result,
    gl::{self, Gl},
    renderer::gl_check,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Rgba,
    Yuv,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    width: u32,
    height: u32,
    kind: Kind,
}
impl Shape {
    fn of(data: TextureData<'_>, max: u32) -> Result<Self> {
        let (width, height, kind) = match data {
            TextureData::Rgba { width, height, .. } => (width, height, Kind::Rgba),
            TextureData::Yuv420 { width, height, .. } => (width, height, Kind::Yuv),
        };
        if width == 0 || height == 0 || width > max || height > max {
            return Err(Error::Invalid("texture extent"));
        }
        let n = (width as usize)
            .checked_mul(height as usize)
            .ok_or(Error::Invalid("texture pixel count"))?;
        let valid = match data {
            TextureData::Rgba { pixels, .. } => n.checked_mul(4) == Some(pixels.len()),
            TextureData::Yuv420 { y, u, v, .. } => {
                width % 2 == 0
                    && height % 2 == 0
                    && y.len() == n
                    && u.len() == n / 4
                    && v.len() == n / 4
            }
        };
        if !valid {
            return Err(Error::Invalid("texture byte length or YUV420 dimensions"));
        }
        Ok(Self {
            width,
            height,
            kind,
        })
    }
    fn planes(self) -> usize {
        if self.kind == Kind::Yuv { 3 } else { 1 }
    }
}
#[derive(Clone, Copy, Default)]
struct Images {
    names: [u32; 3],
    last_use: u64,
    sampler: Sampler,
}
pub(super) struct Asset {
    shape: Shape,
    dynamic: bool,
    sampler: Sampler,
    logical_sampler: Sampler,
    current: usize,
    count: usize,
    images: [Images; 3],
    levels: [f32; 4],
    coeffs: [f32; 4],
}
impl Asset {
    fn update_coefficients(&mut self, data: TextureData<'_>) {
        if let TextureData::Yuv420 { levels, coeffs, .. } = data {
            self.levels = levels;
            self.coeffs = coeffs;
        }
    }
    fn choose(&self, completed: u64) -> Option<usize> {
        if self.count == 1 || self.images[self.current].last_use <= completed {
            Some(self.current)
        } else {
            self.images[..self.count]
                .iter()
                .position(|image| image.last_use <= completed)
        }
    }
    pub(super) fn authored_sampler(&self) -> Sampler {
        self.sampler
    }
    pub(super) fn change_sampler(&mut self, g: &Gl, wanted: Sampler) {
        super::apply_sampler(g, &mut self.images[self.current].sampler, wanted);
        self.logical_sampler = wanted;
    }
    pub(super) fn mark_and_get(&mut self, serial: u64) -> BoundTexture {
        let image = &mut self.images[self.current];
        image.last_use = serial;
        BoundTexture {
            names: image.names,
            kind: self.shape.kind,
            levels: self.levels,
            coeffs: self.coeffs,
        }
    }
    fn destroy(&mut self, g: &Gl) {
        for s in &mut self.images[..self.count] {
            unsafe {
                (g.delete_textures)(self.shape.planes() as i32, s.names.as_ptr());
            }
            s.names = [0; 3];
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct BoundTexture {
    pub names: [u32; 3],
    pub kind: Kind,
    pub levels: [f32; 4],
    pub coeffs: [f32; 4],
}
struct Entry {
    generation: u32,
    asset: Option<Asset>,
}
pub(super) struct TextureArena {
    entries: Vec<Entry>,
    free: Vec<usize>,
    max_extent: u32,
    versions: TextureVersions,
    slots: usize,
}
impl TextureArena {
    pub(super) fn new(
        capacity: usize,
        max_extent: u32,
        versions: TextureVersions,
        slots: usize,
    ) -> Self {
        let entries = (0..capacity)
            .map(|_| Entry {
                generation: 1,
                asset: None,
            })
            .collect::<Vec<_>>();
        Self {
            entries,
            free: (0..capacity).rev().collect(),
            max_extent,
            versions,
            slots,
        }
    }
    /// Loading-time capacity growth preserves every live index/generation and
    /// also reserves the free-list's eventual high water mark.
    pub(super) fn reserve_slots(&mut self, additional: usize) -> Result<usize> {
        if self.free.len() >= additional {
            return Ok(self.entries.len());
        }
        let old = self.entries.len();
        let need = old
            .checked_add(additional - self.free.len())
            .ok_or(Error::Invalid("texture slot capacity"))?;
        if need > u32::MAX as usize {
            return Err(Error::Invalid("texture slot capacity"));
        }
        let new = old.saturating_mul(2).max(need).min(u32::MAX as usize);
        self.entries
            .try_reserve_exact(new - old)
            .map_err(|_| Error::Unavailable("texture slot allocation"))?;
        self.free
            .try_reserve_exact(new - self.free.len())
            .map_err(|_| Error::Unavailable("texture free-list allocation"))?;
        self.entries.resize_with(new, || Entry {
            generation: 1,
            asset: None,
        });
        self.free.extend((old..new).rev());
        Ok(new)
    }
    pub(super) fn validate_immediate_update(&self, u: TextureUpdate<'_>) -> Result<()> {
        let asset = self.get(u.texture)?;
        let shape = Shape::of(u.data, self.max_extent)?;
        if !asset.dynamic
            || asset.count != 1
            || shape.kind != asset.shape.kind
            || shape.width > asset.shape.width
            || shape.height > asset.shape.height
        {
            return Err(Error::Invalid(
                "immediate upload requires matching single dynamic image",
            ));
        }
        Ok(())
    }
    pub(super) fn get(&self, id: TextureId) -> Result<&Asset> {
        self.entries
            .get(id.index as usize)
            .filter(|e| e.generation == id.generation)
            .and_then(|e| e.asset.as_ref())
            .ok_or(Error::Invalid("stale or invalid texture ID"))
    }
    pub(super) fn get_mut(&mut self, id: TextureId) -> Result<&mut Asset> {
        self.entries
            .get_mut(id.index as usize)
            .filter(|e| e.generation == id.generation)
            .and_then(|e| e.asset.as_mut())
            .ok_or(Error::Invalid("stale or invalid texture ID"))
    }
    pub(super) fn create(
        &mut self,
        g: &Gl,
        data: TextureData<'_>,
        sampler: Sampler,
        dynamic: bool,
    ) -> Result<TextureId> {
        let shape = Shape::of(data, self.max_extent)?;
        let index = *self
            .free
            .last()
            .ok_or(Error::Invalid("texture capacity exhausted"))?;
        let count = if dynamic && self.versions == TextureVersions::Ring {
            self.slots
        } else {
            1
        };
        let mut asset = Asset {
            shape,
            dynamic,
            sampler,
            logical_sampler: sampler,
            current: 0,
            count,
            images: [Images::default(); 3],
            levels: [0.; 4],
            coeffs: [0.; 4],
        };
        asset.update_coefficients(data);
        unsafe {
            (g.active_texture)(gl::TEXTURE0);
        }
        for image in &mut asset.images[..count] {
            image.sampler = sampler;
            unsafe {
                (g.gen_textures)(shape.planes() as i32, image.names.as_mut_ptr());
            }
            if image.names[..shape.planes()].contains(&0) {
                asset.destroy(g);
                return Err(Error::Unavailable("OpenGL texture allocation"));
            }
            for_planes(g, data, |i, w, h, format, internal, bytes| unsafe {
                (g.bind_texture)(gl::TEXTURE_2D, image.names[i]);
                let filter = match sampler.filter {
                    Filter::Nearest => gl::NEAREST,
                    Filter::Linear => gl::LINEAR,
                };
                let wrap = match sampler.wrap {
                    Wrap::Clamp => gl::CLAMP_TO_EDGE,
                    Wrap::Repeat => gl::REPEAT,
                };
                (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, filter);
                (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, filter);
                (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, wrap);
                (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, wrap);
                (g.texture_parameter)(gl::TEXTURE_2D, gl::BASE_LEVEL, 0);
                (g.texture_parameter)(gl::TEXTURE_2D, gl::MAX_LEVEL, 0);
                (g.tex_image_2d)(
                    gl::TEXTURE_2D,
                    0,
                    internal,
                    w as i32,
                    h as i32,
                    0,
                    format,
                    gl::UNSIGNED_BYTE,
                    bytes.as_ptr().cast(),
                );
            });
        }
        if let Err(e) = gl_check(g, "allocate texture versions") {
            asset.destroy(g);
            return Err(e);
        }
        self.free.pop();
        let e = &mut self.entries[index];
        e.asset = Some(asset);
        Ok(TextureId {
            index: index as u32,
            generation: e.generation,
        })
    }
    pub(super) fn validate_update(&self, u: TextureUpdate<'_>) -> Result<()> {
        let asset = self.get(u.texture)?;
        if !asset.dynamic || Shape::of(u.data, self.max_extent)? != asset.shape {
            return Err(Error::Invalid("update requires matching dynamic texture"));
        }
        Ok(())
    }
    /// The optional unpack buffer holds the validated planes in Y, U, V order.
    pub(super) fn update(
        &mut self,
        g: &Gl,
        u: TextureUpdate<'_>,
        completed: u64,
        unpack: Option<u32>,
    ) -> Result<()> {
        let asset = self.get_mut(u.texture)?;
        let version = asset
            .choose(completed)
            .ok_or(Error::Invalid("all texture versions still in flight"))?;
        let names = asset.images[version].names;
        if let Some(buffer) = unpack {
            unsafe { (g.bind_buffer)(gl::PIXEL_UNPACK_BUFFER, buffer) };
        }
        let mut offset = 0;
        for_planes(g, u.data, |i, w, h, format, _, bytes| unsafe {
            (g.bind_texture)(gl::TEXTURE_2D, names[i]);
            // Native additive sampling inherits the most recently applied
            // primary sampler. Keep that logical state when changing copies.
            if i == 0 && version != asset.current {
                super::apply_sampler(g, &mut asset.images[version].sampler, asset.logical_sampler);
            }
            let pixels = if unpack.is_some() {
                // GL interprets this parameter as a byte offset while a PBO is bound.
                let address = std::ptr::without_provenance(offset);
                offset += bytes.len();
                address
            } else {
                bytes.as_ptr().cast()
            };
            (g.tex_sub_image_2d)(
                gl::TEXTURE_2D,
                0,
                0,
                0,
                w as i32,
                h as i32,
                format,
                gl::UNSIGNED_BYTE,
                pixels,
            );
        });
        if unpack.is_some() {
            unsafe { (g.bind_buffer)(gl::PIXEL_UNPACK_BUFFER, 0) };
        }
        asset.current = version;
        asset.update_coefficients(u.data);
        Ok(())
    }
    pub(super) fn remove(&mut self, g: &Gl, id: TextureId) -> Result<()> {
        self.get(id)?;
        let e = &mut self.entries[id.index as usize];
        let mut asset = e.asset.take().unwrap();
        asset.destroy(g);
        // Never wrap the generation and alias an old logical ID.
        if let Some(next) = e.generation.checked_add(1) {
            e.generation = next;
            self.free.push(id.index as usize);
        }
        Ok(())
    }
    pub(super) fn destroy(&mut self, g: &Gl) {
        for e in &mut self.entries {
            if let Some(mut asset) = e.asset.take() {
                asset.destroy(g);
            }
        }
    }
}
fn for_planes(g: &Gl, data: TextureData<'_>, mut f: impl FnMut(usize, u32, u32, u32, i32, &[u8])) {
    match data {
        TextureData::Rgba {
            width,
            height,
            pixels,
        } => f(0, width, height, gl::RGBA, gl::RGBA8, pixels),
        TextureData::Yuv420 {
            width,
            height,
            y,
            u,
            v,
            ..
        } => {
            // Luminance textures expose the plane in .r on GL 2.1.
            let (format, internal) = if g.profile == gl::Profile::Compatibility {
                (gl::LUMINANCE, gl::LUMINANCE as i32)
            } else {
                (gl::RED, gl::R8)
            };
            f(0, width, height, format, internal, y);
            f(1, width / 2, height / 2, format, internal, u);
            f(2, width / 2, height / 2, format, internal, v);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_selection_preserves_reused_image() {
        let mut a = Asset {
            shape: Shape {
                width: 1,
                height: 1,
                kind: Kind::Rgba,
            },
            dynamic: true,
            sampler: Sampler::default(),
            logical_sampler: Sampler::default(),
            current: 0,
            count: 3,
            images: [
                Images {
                    last_use: 10,
                    ..Default::default()
                },
                Images {
                    last_use: 8,
                    ..Default::default()
                },
                Images {
                    last_use: 9,
                    ..Default::default()
                },
            ],
            levels: [0.; 4],
            coeffs: [0.; 4],
        };
        assert_eq!(a.choose(8), Some(1));
        assert_eq!(a.choose(7), None);
        a.current = 2;
        assert_eq!(a.choose(9), Some(2));
    }
    #[test]
    fn validate_texture_planes() {
        assert!(
            Shape::of(
                TextureData::Rgba {
                    width: 2,
                    height: 2,
                    pixels: &[0; 16]
                },
                8
            )
            .is_ok()
        );
        assert!(
            Shape::of(
                TextureData::Rgba {
                    width: 2,
                    height: 2,
                    pixels: &[0; 15]
                },
                8
            )
            .is_err()
        );
        assert!(
            Shape::of(
                TextureData::Yuv420 {
                    width: 3,
                    height: 2,
                    y: &[0; 6],
                    u: &[0; 1],
                    v: &[0; 1],
                    levels: [0.; 4],
                    coeffs: [0.; 4]
                },
                8
            )
            .is_err()
        );
    }
}
