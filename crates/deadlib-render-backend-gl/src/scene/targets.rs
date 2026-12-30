//! Native AFT attachment slots, retained across frames in producer order.
//! Allocation only on a new/changed attachment; ordinary passes reuse FBOs.
use super::{OffscreenPass, Sampler, TextureRef, apply_sampler};
use crate::{
    Error, Result,
    gl::{self, Gl},
    renderer::gl_check,
};
use std::ptr;

pub(super) struct Target {
    pub handle: u64,
    width: u32,
    height: u32,
    float_color: bool,
    pub texture: u32,
    pub framebuffer: u32,
    depth: u32,
    pub initialized: bool,
    sampler: Sampler,
}
impl Target {
    fn new(g: &Gl, p: &OffscreenPass<'_>) -> Result<Self> {
        Self::allocate(g, p, p.float_color && g.fb().float_texture)
    }

    fn allocate(g: &Gl, p: &OffscreenPass<'_>, float: bool) -> Result<Self> {
        let mut t = Self {
            handle: p.handle,
            width: p.width.max(1),
            height: p.height.max(1),
            float_color: p.float_color,
            texture: 0,
            framebuffer: 0,
            depth: 0,
            initialized: false,
            sampler: Sampler::default(),
        };
        unsafe {
            (g.gen_textures)(1, &mut t.texture);
            (g.bind_texture)(gl::TEXTURE_2D, t.texture);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR);
            (g.tex_image_2d)(
                gl::TEXTURE_2D,
                0,
                if float { gl::RGBA16F } else { gl::RGBA8 },
                t.width as i32,
                t.height as i32,
                0,
                gl::RGBA,
                if float { gl::FLOAT } else { gl::UNSIGNED_BYTE },
                ptr::null(),
            );
            (g.fb().gen_framebuffers)(1, &mut t.framebuffer);
            (g.fb().bind_framebuffer)(gl::FRAMEBUFFER, t.framebuffer);
            (g.fb().framebuffer_texture)(
                gl::FRAMEBUFFER,
                gl::COLOR_ATTACHMENT0,
                gl::TEXTURE_2D,
                t.texture,
                0,
            );
            if p.depth {
                (g.fb().gen_renderbuffers)(1, &mut t.depth);
                (g.fb().bind_renderbuffer)(gl::RENDERBUFFER, t.depth);
                (g.fb().renderbuffer_storage)(
                    gl::RENDERBUFFER,
                    gl::DEPTH_COMPONENT16,
                    t.width as i32,
                    t.height as i32,
                );
                (g.fb().framebuffer_renderbuffer)(
                    gl::FRAMEBUFFER,
                    gl::DEPTH_ATTACHMENT,
                    gl::RENDERBUFFER,
                    t.depth,
                );
            }
        }
        let complete = t.texture != 0
            && t.framebuffer != 0
            && (!p.depth || t.depth != 0)
            && unsafe { (g.fb().framebuffer_status)(gl::FRAMEBUFFER) } == gl::FRAMEBUFFER_COMPLETE;
        if !complete {
            t.destroy(g);
            unsafe { (g.fb().bind_framebuffer)(gl::FRAMEBUFFER, 0) };
            gl_check(g, "allocate AFT")?;
            // ES 3.0 and older desktop drivers may sample half-float textures
            // without supporting them as color attachments. Keep the requested
            // format in the cache key so the fallback is allocated only once.
            if float && g.profile != gl::Profile::Desktop {
                return Self::allocate(g, p, false);
            }
            return Err(Error::Unavailable("AFT framebuffer incomplete"));
        }
        // A later-in-order attachment may be sampled before its first pass.
        // Define its initial contents instead of exposing uninitialized VRAM.
        unsafe {
            (g.color_mask)(1, 1, 1, 1);
            (g.depth_mask)(1);
            (g.clear_color)(0., 0., 0., 0.);
            (g.clear)(gl::COLOR_BUFFER_BIT | if p.depth { gl::DEPTH_BUFFER_BIT } else { 0 });
            (g.fb().bind_framebuffer)(gl::FRAMEBUFFER, 0);
        }
        if let Err(e) = gl_check(g, "allocate AFT") {
            t.destroy(g);
            return Err(e);
        }
        Ok(t)
    }
pub(super) fn matches(&self, p: &OffscreenPass<'_>) -> bool {
        self.handle == p.handle
            && self.width == p.width.max(1)
            && self.height == p.height.max(1)
            && self.float_color == p.float_color
            && (self.depth != 0) == p.depth
    }
    pub(super) fn begin(&self, g: &Gl, p: &OffscreenPass<'_>) {
        unsafe {
            (g.fb().bind_framebuffer)(gl::FRAMEBUFFER, self.framebuffer);
            (g.viewport)(
                0,
                0,
                p.viewport[0].clamp(1, self.width) as i32,
                p.viewport[1].clamp(1, self.height) as i32,
            );
            (g.color_mask)(1, 1, 1, 1);
            (g.front_face)(gl::CW);
            (g.depth_mask)(1);
            if !p.preserve || !self.initialized {
                (g.clear_color)(0., 0., 0., if p.alpha { 0. } else { 1. });
                (g.clear)(gl::COLOR_BUFFER_BIT | if p.depth { gl::DEPTH_BUFFER_BIT } else { 0 });
            }
            if !p.alpha {
                (g.color_mask)(1, 1, 1, 0);
            }
        }
    }
    fn destroy(self, g: &Gl) {
        unsafe {
            (g.fb().delete_framebuffers)(1, &self.framebuffer);
            (g.delete_textures)(1, &self.texture);
            if self.depth != 0 {
                (g.fb().delete_renderbuffers)(1, &self.depth);
            }
        }
    }
    pub(super) fn bind_sampler(
        &mut self,
        g: &Gl,
        reference: TextureRef,
        mesh: bool,
        override_sampler: super::MeshSampler,
    ) {
        let wanted = reference.sampler(Sampler::default(), mesh, override_sampler);
        apply_sampler(g, &mut self.sampler, wanted);
    }
    pub(super) fn bind(
        &mut self,
        g: &Gl,
        reference: TextureRef,
        mesh: bool,
        override_sampler: super::MeshSampler,
    ) {
        unsafe {
            (g.bind_texture)(gl::TEXTURE_2D, self.texture);
        }
        self.bind_sampler(g, reference, mesh, override_sampler);
    }
}

/// Returns `true` if any target was newly allocated (mutating GL texture/FBO bindings).
pub(super) fn ensure<'a>(
    g: &Gl,
    targets: &mut Vec<Target>,
    passes: impl Iterator<Item = OffscreenPass<'a>>,
) -> Result<bool> {
    let mut allocated = false;
    for (i, p) in passes.enumerate() {
        if targets.get(i).is_some_and(|t| t.matches(&p)) {
            continue;
        }
        if let Some(pos) = targets[i.min(targets.len())..]
            .iter()
            .position(|t| t.matches(&p))
        {
            targets.swap(i, i + pos);
            continue;
        }
        let t = Target::new(g, &p)?;
        allocated = true;
        if let Some(old) = targets.get_mut(i) {
            std::mem::replace(old, t).destroy(g);
        } else {
            targets.push(t);
        }
    }
    Ok(allocated)
}
pub(super) fn destroy(g: &Gl, targets: &mut Vec<Target>) {
    for t in targets.drain(..) {
        t.destroy(g);
    }
}
