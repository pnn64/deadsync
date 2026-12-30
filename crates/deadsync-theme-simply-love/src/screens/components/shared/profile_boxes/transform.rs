use super::*;

#[inline(always)]
pub(super) fn exit_anim_t(exiting: bool) -> f32 {
    static STEPS: std::sync::OnceLock<Vec<deadlib_present::anim::Step>> =
        std::sync::OnceLock::new();
    super::transitions::linear_elapsed(
        exiting,
        EXIT_ANIM_DURATION,
        &STEPS,
        0x5345_4C50_5245_5849_u64, // "SELPREXI"
    )
}

#[inline(always)]
pub(super) fn exit_zoom(exit_t: f32) -> f32 {
    let p = deadlib_present::anim::bouncebegin_p(
        (exit_t / PLAYERFRAME_EXIT_ZOOM_OUT_DURATION).clamp(0.0, 1.0),
    );
    (1.0 - p).max(0.0)
}

#[inline(always)]
pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    (b - a).mul_add(t, a)
}

#[inline(always)]
pub(super) fn join_pulse_zoom(join_t: f32) -> f32 {
    if join_t >= JOIN_PULSE_DURATION {
        return 1.0;
    }
    let p = deadlib_present::anim::bounceend_p((join_t / JOIN_PULSE_DURATION).clamp(0.0, 1.0));
    lerp(JOIN_PULSE_ZOOM_IN, 1.0, p).max(0.0)
}

#[inline(always)]
pub(super) fn shake_x(shake_t: f32) -> f32 {
    if shake_t >= SHAKE_DUR {
        return 0.0;
    }
    let p = deadlib_present::anim::bounceend_p((shake_t / SHAKE_STEP_DUR).clamp(0.0, 1.0));
    if shake_t < SHAKE_STEP_DUR {
        lerp(0.0, 5.0, p)
    } else if shake_t < SHAKE_STEP_DUR * 2.0 {
        let t = (shake_t - SHAKE_STEP_DUR).clamp(0.0, SHAKE_STEP_DUR);
        let p = deadlib_present::anim::bounceend_p((t / SHAKE_STEP_DUR).clamp(0.0, 1.0));
        lerp(5.0, -5.0, p)
    } else {
        let t = SHAKE_STEP_DUR
            .mul_add(-2.0, shake_t)
            .clamp(0.0, SHAKE_STEP_DUR);
        let p = deadlib_present::anim::bounceend_p((t / SHAKE_STEP_DUR).clamp(0.0, 1.0));
        lerp(-5.0, 0.0, p)
    }
}

#[inline(always)]
pub(super) fn scale_about(v: f32, pivot: f32, zoom: f32) -> f32 {
    (v - pivot).mul_add(zoom, pivot)
}

pub(super) fn apply_zoom_to_actor(actor: &mut Actor, pivot: [f32; 2], zoom: f32) {
    match actor {
        Actor::Sprite {
            offset,
            size,
            scale,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            scale[0] *= zoom;
            scale[1] *= zoom;
        }
        Actor::Mesh {
            offset,
            size,
            vertices,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            let mut out: Vec<deadlib_render_core::MeshVertex> = Vec::with_capacity(vertices.len());
            for v in vertices.iter() {
                out.push(deadlib_render_core::MeshVertex {
                    pos: [v.pos[0] * zoom, v.pos[1] * zoom],
                    color: v.color,
                });
            }
            *vertices = std::sync::Arc::from(out);
        }
        Actor::ReusableMesh {
            offset,
            size,
            vertices,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            let mut out = Vec::with_capacity(vertices.len());
            for v in vertices.iter() {
                out.push(deadlib_render_core::MeshVertex {
                    pos: [v.pos[0] * zoom, v.pos[1] * zoom],
                    color: v.color,
                });
            }
            *vertices = std::sync::Arc::new(out);
        }
        Actor::TexturedMesh {
            offset,
            size,
            vertices,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            let mut out: Vec<deadlib_render_core::TexturedMeshVertex> =
                Vec::with_capacity(vertices.len());
            for v in vertices.iter() {
                out.push(deadlib_render_core::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [v.pos[0] * zoom, v.pos[1] * zoom, v.pos[2] * zoom],
                    uv: v.uv,
                    tex_matrix_scale: v.tex_matrix_scale,
                    color: v.color,
                });
            }
            *vertices = std::sync::Arc::from(out);
        }
        Actor::ReusableTexturedMesh {
            offset,
            size,
            local_transform,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            *local_transform *= deadlib_math::Mat4::from_scale(deadlib_math::Vec3::splat(zoom));
        }
        Actor::Text {
            offset,
            scale,
            max_width,
            max_height,
            max_w_pre_zoom,
            max_h_pre_zoom,
            clip,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            scale[0] *= zoom;
            scale[1] *= zoom;

            if let Some(r) = clip.as_mut() {
                r[0] = scale_about(r[0], pivot[0], zoom);
                r[1] = scale_about(r[1], pivot[1], zoom);
                r[2] *= zoom;
                r[3] *= zoom;
            }

            if !*max_w_pre_zoom && let Some(w) = max_width {
                *max_width = Some(*w * zoom);
            }
            if !*max_h_pre_zoom && let Some(h) = max_height {
                *max_height = Some(*h * zoom);
            }
        }
        Actor::Frame {
            offset,
            size,
            children,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            for child in children {
                apply_zoom_to_actor(child, pivot, zoom);
            }
        }
        Actor::SharedFrame {
            offset,
            size,
            children,
            ..
        } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
            if let Some(children) = std::sync::Arc::get_mut(children) {
                for child in children {
                    apply_zoom_to_actor(child, pivot, zoom);
                }
            }
        }
        Actor::SharedTransform { transform, .. } => {
            let world_pivot = deadlib_math::Vec3::new(
                pivot[0] - screen_center_x(),
                screen_center_y() - pivot[1],
                0.0,
            );
            *transform = deadlib_math::Mat4::from_translation(world_pivot)
                * deadlib_math::Mat4::from_scale(deadlib_math::Vec3::new(zoom, zoom, 1.0))
                * deadlib_math::Mat4::from_translation(-world_pivot)
                * *transform;
        }
        Actor::RetainedFrame { offset, size, .. } => {
            offset[0] = scale_about(offset[0], pivot[0], zoom);
            offset[1] = scale_about(offset[1], pivot[1], zoom);
            for s in size.iter_mut() {
                if let actors::SizeSpec::Px(v) = s {
                    *v *= zoom;
                }
            }
        }
        Actor::Camera { children, .. } => {
            for child in children {
                apply_zoom_to_actor(child, pivot, zoom);
            }
        }
        Actor::SharedCamera { children, .. } => {
            if let Some(children) = std::sync::Arc::get_mut(children) {
                for child in children {
                    apply_zoom_to_actor(child, pivot, zoom);
                }
            }
        }
        Actor::CameraPush { .. } | Actor::CameraPop => {}
        Actor::Shadow { len, child, .. } => {
            len[0] *= zoom;
            len[1] *= zoom;
            apply_zoom_to_actor(child, pivot, zoom);
        }
    }
}

pub(super) fn apply_offset_to_actor(actor: &mut Actor, dx: f32, dy: f32) {
    match actor {
        Actor::Sprite { offset, .. } => {
            offset[0] += dx;
            offset[1] += dy;
        }
        Actor::Mesh { offset, .. } | Actor::ReusableMesh { offset, .. } => {
            offset[0] += dx;
            offset[1] += dy;
        }
        Actor::TexturedMesh { offset, .. } | Actor::ReusableTexturedMesh { offset, .. } => {
            offset[0] += dx;
            offset[1] += dy;
        }
        Actor::Text { offset, clip, .. } => {
            offset[0] += dx;
            offset[1] += dy;
            if let Some(r) = clip.as_mut() {
                r[0] += dx;
                r[1] += dy;
            }
        }
        // Frame children are already in the frame's coordinate space; shifting the
        // frame moves the whole subtree in compose.
        Actor::Frame { offset, .. } => {
            offset[0] += dx;
            offset[1] += dy;
        }
        Actor::SharedFrame { offset, .. } | Actor::RetainedFrame { offset, .. } => {
            offset[0] += dx;
            offset[1] += dy;
        }
        Actor::SharedTransform { transform, .. } => {
            *transform = deadlib_math::Mat4::from_translation(deadlib_math::Vec3::new(dx, -dy, 0.0)) * *transform;
        }
        Actor::Camera { children, .. } => {
            for child in children {
                apply_offset_to_actor(child, dx, dy);
            }
        }
        Actor::SharedCamera { children, .. } => {
            if let Some(children) = std::sync::Arc::get_mut(children) {
                for child in children {
                    apply_offset_to_actor(child, dx, dy);
                }
            }
        }
        Actor::CameraPush { .. } | Actor::CameraPop => {}
        Actor::Shadow { child, .. } => apply_offset_to_actor(child, dx, dy),
    }
}

pub(super) fn apply_z_offset(actor: &mut Actor, dz: i16) {
    match actor {
        Actor::Sprite { z, .. }
        | Actor::Text { z, .. }
        | Actor::Mesh { z, .. }
        | Actor::ReusableMesh { z, .. }
        | Actor::TexturedMesh { z, .. }
        | Actor::ReusableTexturedMesh { z, .. }
        | Actor::Frame { z, .. }
        | Actor::SharedFrame { z, .. }
        | Actor::SharedTransform { z, .. }
        | Actor::RetainedFrame { z, .. } => *z = z.saturating_add(dz),
        Actor::Camera { .. }
        | Actor::SharedCamera { .. }
        | Actor::CameraPush { .. }
        | Actor::CameraPop
        | Actor::Shadow { .. } => {}
    }
    match actor {
        Actor::Frame { children, .. } | Actor::Camera { children, .. } => {
            for child in children {
                apply_z_offset(child, dz);
            }
        }
        Actor::SharedFrame { children, .. }
        | Actor::SharedTransform { children, .. }
        | Actor::SharedCamera { children, .. } => {
            if let Some(children) = std::sync::Arc::get_mut(children) {
                for child in children {
                    apply_z_offset(child, dz);
                }
            }
        }
        Actor::Shadow { child, .. } => apply_z_offset(child, dz),
        Actor::RetainedFrame { .. } | Actor::CameraPush { .. } | Actor::CameraPop => {}
        _ => {}
    }
}

pub(super) fn apply_clip_rect_to_actor(actor: &mut Actor, rect: [f32; 4]) {
    match actor {
        Actor::Text { clip, .. } => *clip = Some(rect),
        Actor::Frame { children, .. } => {
            for child in children {
                apply_clip_rect_to_actor(child, rect);
            }
        }
        Actor::SharedFrame { children, .. }
        | Actor::SharedTransform { children, .. }
        | Actor::SharedCamera { children, .. } => {
            if let Some(children) = std::sync::Arc::get_mut(children) {
                for child in children {
                    apply_clip_rect_to_actor(child, rect);
                }
            }
        }
        Actor::Camera { children, .. } => {
            for child in children {
                apply_clip_rect_to_actor(child, rect);
            }
        }
        Actor::Shadow { child, .. } => apply_clip_rect_to_actor(child, rect),
        Actor::Sprite { .. }
        | Actor::Mesh { .. }
        | Actor::ReusableMesh { .. }
        | Actor::TexturedMesh { .. }
        | Actor::ReusableTexturedMesh { .. }
        | Actor::RetainedFrame { .. }
        | Actor::CameraPush { .. }
        | Actor::CameraPop => {}
    }
}

