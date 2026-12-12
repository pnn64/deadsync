//! OpenGL 2.1 uses per-draw uniforms and a fixed quad. The common scene
//! recorder still owns painter order, textures, cameras and offscreen passes.
use super::{FullSprite, Gl, SceneFrame, SpriteRun, TexturedRun, gl};
use std::ptr;

#[derive(Clone, Copy)]
pub(super) struct Uniforms {
    pub sprites: i32,
    pub models: i32,
}

pub(super) struct Draws<'a> {
    pub uniforms: Uniforms,
    pub frame: &'a SceneFrame<'a>,
    pub quad: u32,
}

pub(super) fn upload_quad(g: &Gl, buffer: u32) {
    const CORNERS: [[f32; 2]; 4] = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
    let quad = super::INDEXES.map(|i| CORNERS[i as usize]);
    unsafe {
        (g.bind_buffer)(gl::ARRAY_BUFFER, buffer);
        (g.buffer_data)(
            gl::ARRAY_BUFFER,
            size_of_val(&quad) as isize,
            quad.as_ptr().cast(),
            gl::STATIC_DRAW,
        );
    }
}

// Without VAOs these bindings belong to the context. Disable unused arrays
// on every layout change so no stale stream can be read by the next draw.
pub(super) fn bind_vertices(g: &Gl, buffer: u32, mesh: bool) {
    unsafe {
        (g.bind_buffer)(gl::ARRAY_BUFFER, buffer);
        for i in (if mesh { 2 } else { 1 })..5 {
            (g.disable_attrib)(i);
        }
        (g.enable_attrib)(0);
        (g.attrib_pointer)(0, 2, gl::FLOAT, 0, if mesh { 24 } else { 8 }, ptr::null());
        if mesh {
            (g.enable_attrib)(1);
            (g.attrib_pointer)(1, 4, gl::FLOAT, 0, 24, 8usize as *const _);
        }
    }
}

impl Draws<'_> {
    pub fn sprites(&self, g: &Gl, run: SpriteRun) {
        let start = run.first as usize;
        for instance in &self.frame.sprites[start..start + run.count as usize] {
            // The final mask occupies one float. Pad the last vec4 locally
            // instead of reading beyond the 100-byte producer record.
            let mut values = [0.0f32; 28];
            unsafe {
                ptr::copy_nonoverlapping(
                    ptr::from_ref::<FullSprite>(instance).cast::<f32>(),
                    values.as_mut_ptr(),
                    25,
                );
                (g.uniform_4fv)(self.uniforms.sprites, 7, values.as_ptr());
                (g.draw_arrays)(gl::TRIANGLES, 0, 6);
            }
        }
    }
    pub fn models(&self, g: &Gl, run: TexturedRun, first: u32, count: u32) {
        let start = run.first as usize;
        for instance in &self.frame.textured_instances[start..start + run.count as usize] {
            // repr(C) starts with 11 vec4s. The trailing texture ID is CPU-only.
            unsafe {
                (g.uniform_4fv)(self.uniforms.models, 11, ptr::from_ref(instance).cast());
                (g.draw_arrays)(gl::TRIANGLES, first as i32, count as i32);
            }
        }
    }
}
