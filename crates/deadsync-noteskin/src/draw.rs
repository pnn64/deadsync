use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub enum TweenType {
    Linear,
    Accelerate,
    Decelerate,
    Smooth,
}

impl TweenType {
    #[must_use]
    pub fn ease(self, progress: f32) -> f32 {
        let t = progress.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Accelerate => t * t,
            Self::Decelerate => (1.0 - t).mul_add(-(1.0 - t), 1.0),
            // ITG's Actor:smooth uses the 1D cubic Bezier [0, 0, 1, 1].
            Self::Smooth => t * t * (3.0 - 2.0 * t),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ModelVertex {
    pub normal: [f32; 3],
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub tex_matrix_scale: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct ModelMesh {
    pub vertices: Arc<[ModelVertex]>,
    pub bounds: [f32; 6], // min_x, min_y, min_z, max_x, max_y, max_z
    pub material: Option<ModelMaterial>,
}

#[derive(Debug, Clone, Copy, PartialEq, bincode::Encode, bincode::Decode)]
pub struct ModelMaterial {
    pub ambient: [f32; 4],
    pub diffuse: [f32; 4],
    pub specular: [f32; 4],
    pub emissive: [f32; 4],
    pub shininess: f32,
    /// MilkShape stores this separately; ITG's draw uses diffuse alpha.
    pub transparency: f32,
    /// Model::DrawPrimitives does not tint meshes with material index -1.
    pub modulate: bool,
}

impl ModelMaterial {
    pub const fn unassigned() -> Self {
        Self {
            ambient: [0.2, 0.2, 0.2, 1.0],
            diffuse: [0.7, 0.7, 0.7, 1.0],
            specular: [0.2, 0.2, 0.2, 1.0],
            emissive: [0.0; 4],
            shininess: 1.0,
            transparency: 1.0,
            modulate: false,
        }
    }
}

/// Model::DrawPrimitives and RageDisplay_Legacy::SetMaterial with lighting off.
/// Clamp the final color before texture modulation, as fixed-function GL does.
pub fn model_unlit_color(material: Option<ModelMaterial>, tint: [f32; 4]) -> [f32; 4] {
    let Some(material) = material else {
        return tint;
    };
    let tint = if material.modulate { tint } else { [1.0; 4] };
    let mut color = [0.0; 4];
    for axis in 0..3 {
        color[axis] = (material.diffuse[axis] * tint[axis]
            + (material.emissive[axis] * tint[axis] + material.ambient[axis] * tint[axis]))
            .clamp(0.0, 1.0);
    }
    color[3] = (material.diffuse[3] * tint[3]).clamp(0.0, 1.0);
    color
}

impl ModelMesh {
    #[inline(always)]
    #[must_use]
    pub fn size(&self) -> [f32; 2] {
        [
            (self.bounds[3] - self.bounds[0]).max(0.0),
            (self.bounds[4] - self.bounds[1]).max(0.0),
        ]
    }
}

#[inline(always)]
#[must_use]
pub fn model_texture_uv_params(
    uv_rect: [f32; 4],
    src: [i32; 2],
    atlas_tex_dims: Option<(u32, u32)>,
) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let uv_scale = [uv_rect[2] - uv_rect[0], uv_rect[3] - uv_rect[1]];
    let uv_offset = [uv_rect[0], uv_rect[1]];
    let uv_tex_shift = if let Some((tw, th)) = atlas_tex_dims {
        let tw = tw.max(1) as f32;
        let th = th.max(1) as f32;
        let base_u0 = src[0] as f32 / tw;
        let base_v0 = src[1] as f32 / th;
        [uv_offset[0] - base_u0, uv_offset[1] - base_v0]
    } else {
        [0.0, 0.0]
    };
    (uv_scale, uv_offset, uv_tex_shift)
}

/// Computes model UV parameters from a cached normalized atlas origin.
#[inline(always)]
#[must_use]
pub fn model_texture_uv_params_cached(
    uv_rect: [f32; 4],
    atlas_origin: Option<[f32; 2]>,
) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let uv_scale = [uv_rect[2] - uv_rect[0], uv_rect[3] - uv_rect[1]];
    let uv_offset = [uv_rect[0], uv_rect[1]];
    let uv_tex_shift = atlas_origin.map_or([0.0, 0.0], |origin| {
        [uv_offset[0] - origin[0], uv_offset[1] - origin[1]]
    });
    (uv_scale, uv_offset, uv_tex_shift)
}

#[derive(Debug, Clone, Copy)]
pub struct ModelDrawState {
    /// Material animation clock, separate from transform/effect clocks.
    pub texture_seconds: f32,
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub zoom: [f32; 3],
    pub tint: [f32; 4],
    pub glow: [f32; 4],
    /// Edge fades in left, right, top, bottom order.
    pub fade: [f32; 4],
    pub vert_align: f32,
    pub blend_add: bool,
    pub visible: bool,
}

impl Default for ModelDrawState {
    fn default() -> Self {
        Self {
            texture_seconds: 0.0,
            pos: [0.0, 0.0, 0.0],
            rot: [0.0, 0.0, 0.0],
            zoom: [1.0, 1.0, 1.0],
            tint: [1.0, 1.0, 1.0, 1.0],
            glow: [1.0, 1.0, 1.0, 0.0],
            fade: [0.0; 4],
            vert_align: 0.5,
            blend_add: false,
            visible: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ModelTweenSegment {
    pub start: f32,
    pub duration: f32,
    pub tween: TweenType,
    pub from: ModelDrawState,
    pub to: ModelDrawState,
}

/// Monotonic cursor for a compiled model tween timeline.
///
/// Backward time movement resets it to the first segment, preserving seek
/// correctness without allocating or rebuilding timeline state.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelTweenCursor {
    next_segment: usize,
    last_time: f32,
    initialized: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ModelAutoRotKey {
    pub frame: f32,
    pub z_deg: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelEffectClock {
    Time,
    Beat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelEffectMode {
    None,
    DiffuseRamp,
    DiffuseShift,
    GlowShift,
    Rainbow,
    Pulse,
    Bob,
    Bounce,
    Wag,
    Spin,
}

#[derive(Clone, Copy, Debug)]
pub struct ModelEffectState {
    pub clock: ModelEffectClock,
    pub mode: ModelEffectMode,
    pub color1: [f32; 4],
    pub color2: [f32; 4],
    pub period: f32,
    pub offset: f32,
    // ITGmania Actor::SetEffectTiming():
    // ramp_to_half, hold_at_half, ramp_to_full, hold_at_full, hold_at_zero.
    pub timing: [f32; 5],
    pub magnitude: [f32; 3],
}

impl Default for ModelEffectState {
    fn default() -> Self {
        Self {
            clock: ModelEffectClock::Time,
            mode: ModelEffectMode::None,
            color1: [1.0, 1.0, 1.0, 1.0],
            color2: [1.0, 1.0, 1.0, 1.0],
            period: 1.0,
            offset: 0.0,
            timing: [0.5, 0.0, 0.5, 0.0, 0.0],
            magnitude: [1.0, 1.0, 1.0],
        }
    }
}

#[inline(always)]
#[must_use]
pub const fn model_effect_clock_units(effect: ModelEffectState, time: f32, beat: f32) -> f32 {
    match effect.clock {
        ModelEffectClock::Time => time,
        ModelEffectClock::Beat => beat,
    }
}

#[inline(always)]
#[must_use]
pub fn model_effect_mix(effect: ModelEffectState, time: f32, beat: f32) -> Option<f32> {
    model_effect_mix_impl(effect, time, beat, true)
}

#[inline(always)]
fn model_effect_mix_impl(
    effect: ModelEffectState,
    time: f32,
    beat: f32,
    canonical_fast_path: bool,
) -> Option<f32> {
    if !matches!(
        effect.mode,
        ModelEffectMode::DiffuseRamp
            | ModelEffectMode::DiffuseShift
            | ModelEffectMode::GlowShift
            | ModelEffectMode::Rainbow
            | ModelEffectMode::Pulse
            | ModelEffectMode::Bob
            | ModelEffectMode::Bounce
            | ModelEffectMode::Wag
    ) {
        return None;
    }
    // ITG's default curve consists of equal half-cycle ramps with no holds.
    const CANONICAL_EFFECT_TIMING: [f32; 5] = [0.5, 0.0, 0.5, 0.0, 0.0];
    let units = model_effect_clock_units(effect, time, beat) + effect.offset;
    if canonical_fast_path && effect.timing == CANONICAL_EFFECT_TIMING {
        let through = units.rem_euclid(1.0);
        return Some(if through.is_finite() { through } else { 0.0 });
    }
    let t = effect.timing;
    let total = (t[0] + t[1] + t[2] + t[3] + t[4]).max(1e-6);
    let x = units.rem_euclid(total);

    // ITGmania Actor::PreDraw() fPercentThroughEffect semantics.
    let rup_plus_ath = t[0] + t[1];
    let rupath_plus_rdown = rup_plus_ath + t[2];
    let rupathrdown_plus_atf = rupath_plus_rdown + t[3];
    let p = if x < t[0] {
        if t[0] > f32::EPSILON {
            x / t[0] * 0.5
        } else {
            0.5
        }
    } else if x < rup_plus_ath {
        0.5
    } else if x < rupath_plus_rdown {
        if t[2] > f32::EPSILON {
            ((x - rup_plus_ath) / t[2]).mul_add(0.5, 0.5)
        } else {
            1.0
        }
    } else if x < rupathrdown_plus_atf {
        1.0
    } else {
        0.0
    };
    Some(p.clamp(0.0, 1.0))
}

#[inline(always)]
#[must_use]
pub fn glowshift_mix(through: f32) -> f32 {
    ((through + 0.25) * 2.0 * std::f32::consts::PI)
        .sin()
        .mul_add(0.5, 0.5)
        .clamp(0.0, 1.0)
}

#[inline(always)]
#[must_use]
pub fn model_auto_rot_z_at(total_frames: f32, keys: &[ModelAutoRotKey], time: f32) -> Option<f32> {
    model_auto_rot_z_at_impl(total_frames, keys, time, true)
}

#[inline(always)]
fn model_auto_rot_z_at_impl(
    total_frames: f32,
    keys: &[ModelAutoRotKey],
    time: f32,
    small_key_fast_paths: bool,
) -> Option<f32> {
    if total_frames <= f32::EPSILON {
        return None;
    }
    let first = *keys.first()?;
    if small_key_fast_paths && keys.len() == 1 {
        return Some(first.z_deg);
    }
    let frame = (time * 30.0).rem_euclid(total_frames);
    if !frame.is_finite() {
        return Some(first.z_deg);
    }
    if frame <= first.frame {
        return Some(first.z_deg);
    }
    if small_key_fast_paths && keys.len() == 2 && first.frame <= keys[1].frame {
        let next = keys[1];
        if frame > next.frame {
            return Some(next.z_deg);
        }
        let span = (next.frame - first.frame).max(1e-6);
        let t = ((frame - first.frame) / span).clamp(0.0, 1.0);
        return Some((next.z_deg - first.z_deg).mul_add(t, first.z_deg));
    }
    let next_idx = keys.partition_point(|key| key.frame < frame);
    if next_idx >= keys.len() {
        return Some(keys[keys.len() - 1].z_deg);
    }
    let prev = keys[next_idx - 1];
    let next = keys[next_idx];
    let span = (next.frame - prev.frame).max(1e-6);
    let t = ((frame - prev.frame) / span).clamp(0.0, 1.0);
    Some((next.z_deg - prev.z_deg).mul_add(t, prev.z_deg))
}

#[must_use]
pub fn model_draw_at(
    base_draw: ModelDrawState,
    timeline: &[ModelTweenSegment],
    effect: ModelEffectState,
    auto_rot_total_frames: f32,
    auto_rot_z_keys: &[ModelAutoRotKey],
    time: f32,
    beat: f32,
) -> ModelDrawState {
    model_draw_at_impl(
        base_draw,
        timeline,
        effect,
        auto_rot_total_frames,
        auto_rot_z_keys,
        time,
        beat,
        true,
    )
}

#[inline]
fn interpolate_model_draw(from: &ModelDrawState, to: &ModelDrawState, p: f32) -> ModelDrawState {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection includes CPU and OS support for FMA.
        // The specialized body uses only safe field operations.
        return unsafe { interpolate_model_draw_fma(from, to, p) };
    }
    interpolate_model_draw_samples(from, to, p)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
unsafe fn interpolate_model_draw_fma(
    from: &ModelDrawState,
    to: &ModelDrawState,
    p: f32,
) -> ModelDrawState {
    interpolate_model_draw_samples(from, to, p)
}

#[inline(always)]
fn interpolate_model_draw_samples(
    from: &ModelDrawState,
    to: &ModelDrawState,
    p: f32,
) -> ModelDrawState {
    #[inline(always)]
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        (b - a).mul_add(t, a)
    }

    let mut s = *from;
    for i in 0..3 {
        s.pos[i] = lerp(from.pos[i], to.pos[i], p);
        s.rot[i] = lerp(from.rot[i], to.rot[i], p);
        s.zoom[i] = lerp(from.zoom[i], to.zoom[i], p);
    }
    for i in 0..4 {
        s.tint[i] = lerp(from.tint[i], to.tint[i], p);
        s.glow[i] = lerp(from.glow[i], to.glow[i], p);
        s.fade[i] = lerp(from.fade[i], to.fade[i], p);
    }
    s.vert_align = lerp(from.vert_align, to.vert_align, p);
    s.blend_add = if p >= 1.0 {
        to.blend_add
    } else {
        from.blend_add
    };
    s.visible = if p >= 1.0 { to.visible } else { from.visible };
    s
}

/// Whether the draw state is independent of time and beat, apart from the
/// texture clock. Glow effects are evaluated separately.
#[inline]
#[must_use]
pub fn model_draw_is_fixed(
    timeline: &[ModelTweenSegment],
    effect: ModelEffectState,
    auto_rot_total_frames: f32,
    auto_rot_z_keys: &[ModelAutoRotKey],
) -> bool {
    timeline.is_empty()
        && (auto_rot_total_frames <= f32::EPSILON || auto_rot_z_keys.is_empty())
        && matches!(
            effect.mode,
            ModelEffectMode::None
                | ModelEffectMode::GlowShift
                | ModelEffectMode::Bob
                | ModelEffectMode::Bounce
                | ModelEffectMode::Wag
        )
}

fn model_draw_at_impl(
    base_draw: ModelDrawState,
    timeline: &[ModelTweenSegment],
    effect: ModelEffectState,
    auto_rot_total_frames: f32,
    auto_rot_z_keys: &[ModelAutoRotKey],
    time: f32,
    beat: f32,
    optimized: bool,
) -> ModelDrawState {
    #[inline(always)]
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        (b - a).mul_add(t, a)
    }

    if optimized && model_draw_is_fixed(timeline, effect, auto_rot_total_frames, auto_rot_z_keys) {
        return sanitize_model_draw(ModelDrawState {
            texture_seconds: time,
            ..base_draw
        });
    }

    let mut out = base_draw;
    let local = time.max(0.0);

    for seg in timeline {
        let start = seg.start.max(0.0);
        let duration = seg.duration.max(0.0);
        if local < start {
            break;
        }
        if duration <= f32::EPSILON {
            out = seg.to;
            continue;
        }
        let elapsed = local - start;
        if elapsed >= duration {
            out = seg.to;
            continue;
        }
        let p = seg.tween.ease(elapsed / duration);
        out = interpolate_model_draw(&seg.from, &seg.to, p);
        break;
    }

    if let Some(rot_z) = model_auto_rot_z_at(auto_rot_total_frames, auto_rot_z_keys, time) {
        out.rot[2] = (out.rot[2] + rot_z).rem_euclid(360.0);
    }

    if matches!(effect.mode, ModelEffectMode::Spin) {
        let clock = model_effect_clock_units(effect, time, beat);
        out.rot[0] = effect.magnitude[0]
            .mul_add(clock, out.rot[0])
            .rem_euclid(360.0);
        out.rot[1] = effect.magnitude[1]
            .mul_add(clock, out.rot[1])
            .rem_euclid(360.0);
        out.rot[2] = effect.magnitude[2]
            .mul_add(clock, out.rot[2])
            .rem_euclid(360.0);
    }
    if (!optimized
        || matches!(
            effect.mode,
            ModelEffectMode::DiffuseRamp
                | ModelEffectMode::DiffuseShift
                | ModelEffectMode::Rainbow
                | ModelEffectMode::Pulse
        ))
        && let Some(percent) = model_effect_mix(effect, time, beat)
    {
        match effect.mode {
            ModelEffectMode::DiffuseRamp => {
                let mut c = [0.0; 4];
                for (i, out) in c.iter_mut().enumerate() {
                    *out = lerp(effect.color2[i], effect.color1[i], percent).clamp(0.0, 1.0);
                }
                out.tint[0] *= c[0];
                out.tint[1] *= c[1];
                out.tint[2] *= c[2];
                out.tint[3] *= c[3];
            }
            ModelEffectMode::DiffuseShift => {
                let between = glowshift_mix(percent);
                let mut c = [0.0; 4];
                for (i, out) in c.iter_mut().enumerate() {
                    *out = lerp(effect.color2[i], effect.color1[i], between).clamp(0.0, 1.0);
                }
                out.tint[0] *= c[0];
                out.tint[1] *= c[1];
                out.tint[2] *= c[2];
                out.tint[3] *= c[3];
            }
            ModelEffectMode::Rainbow => {
                // Actor::PreDraw uses the sine-eased color phase, replaces RGB,
                // and retains diffuse alpha (including any in-progress tween).
                let angle = glowshift_mix(percent) * 2.0 * std::f32::consts::PI;
                out.tint[0] = angle.cos() * 0.5 + 0.5;
                out.tint[1] = (angle + std::f32::consts::PI * 2.0 / 3.0).cos() * 0.5 + 0.5;
                out.tint[2] = (angle + std::f32::consts::PI * 4.0 / 3.0).cos() * 0.5 + 0.5;
            }
            ModelEffectMode::Pulse => {
                let offset = (percent * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                let zoom = lerp(effect.magnitude[0], effect.magnitude[1], offset).max(0.0);
                let sx = lerp(effect.color2[0], effect.color1[0], offset).max(0.0);
                let sy = lerp(effect.color2[1], effect.color1[1], offset).max(0.0);
                let sz = lerp(effect.color2[2], effect.color1[2], offset).max(0.0);
                out.zoom[0] *= zoom * sx;
                out.zoom[1] *= zoom * sy;
                out.zoom[2] *= zoom * sz;
            }
            // ITG applies glowshift to the separate glow channel.
            ModelEffectMode::GlowShift => {}
            ModelEffectMode::Bob => {}
            ModelEffectMode::Bounce => {}
            ModelEffectMode::Wag => {}
            ModelEffectMode::Spin => {}
            ModelEffectMode::None => {}
        }
    }

    out.texture_seconds = time;
    sanitize_model_draw(out)
}

/// Evaluates a compiled model tween timeline without revisiting segments that
/// completed at an earlier monotonic timestamp.
pub fn model_draw_at_cursor(
    base_draw: ModelDrawState,
    timeline: &[ModelTweenSegment],
    effect: ModelEffectState,
    auto_rot_total_frames: f32,
    auto_rot_z_keys: &[ModelAutoRotKey],
    clock: [f32; 2],
    cursor: &mut ModelTweenCursor,
) -> ModelDrawState {
    let [time, beat] = clock;
    let local = time.max(0.0);
    if !cursor.initialized || local < cursor.last_time || cursor.next_segment > timeline.len() {
        cursor.next_segment = 0;
    }
    while let Some(seg) = timeline.get(cursor.next_segment) {
        let start = seg.start.max(0.0);
        let duration = seg.duration.max(0.0);
        if local < start || (duration > f32::EPSILON && local - start < duration) {
            break;
        }
        cursor.next_segment += 1;
    }
    cursor.last_time = local;
    cursor.initialized = true;
    let base_draw = cursor
        .next_segment
        .checked_sub(1)
        .map_or(base_draw, |index| timeline[index].to);
    model_draw_at(
        base_draw,
        &timeline[cursor.next_segment..],
        effect,
        auto_rot_total_frames,
        auto_rot_z_keys,
        time,
        beat,
    )
}

#[inline(always)]
#[must_use]
pub fn model_glow_with_draw(
    draw: ModelDrawState,
    effect: ModelEffectState,
    time: f32,
    beat: f32,
    diffuse_alpha: f32,
) -> Option<[f32; 4]> {
    model_glow_with_draw_impl(draw, effect, time, beat, diffuse_alpha, true)
}

#[inline(always)]
fn model_glow_with_draw_impl(
    draw: ModelDrawState,
    effect: ModelEffectState,
    time: f32,
    beat: f32,
    diffuse_alpha: f32,
    transparent_fast_path: bool,
) -> Option<[f32; 4]> {
    let mut glow = draw.glow;
    let glow_shifts = matches!(effect.mode, ModelEffectMode::GlowShift);
    if transparent_fast_path
        && !glow_shifts
        && glow[3].partial_cmp(&f32::EPSILON) != Some(std::cmp::Ordering::Greater)
    {
        return None;
    }
    if glow_shifts {
        let through = model_effect_mix(effect, time, beat)?;
        let mix = glowshift_mix(through);
        for (i, out) in glow.iter_mut().enumerate() {
            *out = (effect.color1[i] - effect.color2[i]).mul_add(mix, effect.color2[i]);
        }
        glow[3] *= diffuse_alpha;
    }
    glow[0] = glow[0].clamp(0.0, 1.0);
    glow[1] = glow[1].clamp(0.0, 1.0);
    glow[2] = glow[2].clamp(0.0, 1.0);
    glow[3] = glow[3].clamp(0.0, 1.0);
    (glow[3] > f32::EPSILON).then_some(glow)
}

#[inline(always)]
#[must_use]
pub fn model_glow_at(
    base_draw: ModelDrawState,
    timeline: &[ModelTweenSegment],
    effect: ModelEffectState,
    auto_rot_total_frames: f32,
    auto_rot_z_keys: &[ModelAutoRotKey],
    time: f32,
    beat: f32,
    diffuse_alpha: f32,
) -> Option<[f32; 4]> {
    model_glow_with_draw(
        model_draw_at(
            base_draw,
            timeline,
            effect,
            auto_rot_total_frames,
            auto_rot_z_keys,
            time,
            beat,
        ),
        effect,
        time,
        beat,
        diffuse_alpha,
    )
}

fn sanitize_model_draw(mut out: ModelDrawState) -> ModelDrawState {
    out.zoom[0] = out.zoom[0].max(0.0);
    out.zoom[1] = out.zoom[1].max(0.0);
    out.zoom[2] = out.zoom[2].max(0.0);
    out.tint[0] = out.tint[0].clamp(0.0, 1.0);
    out.tint[1] = out.tint[1].clamp(0.0, 1.0);
    out.tint[2] = out.tint[2].clamp(0.0, 1.0);
    out.tint[3] = out.tint[3].clamp(0.0, 1.0);
    out.glow[0] = out.glow[0].clamp(0.0, 1.0);
    out.glow[1] = out.glow[1].clamp(0.0, 1.0);
    out.glow[2] = out.glow[2].clamp(0.0, 1.0);
    out.glow[3] = out.glow[3].clamp(0.0, 1.0);
    for fade in &mut out.fade {
        *fade = fade.clamp(0.0, 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        ModelAutoRotKey, ModelDrawState, ModelEffectClock, ModelEffectMode, ModelEffectState,
        ModelTweenCursor, ModelTweenSegment, TweenType, glowshift_mix, model_auto_rot_z_at,
        model_draw_at, model_draw_at_cursor, model_effect_clock_units, model_effect_mix,
        model_glow_with_draw, model_texture_uv_params,
    };

    fn assert_draw_bits_eq(actual: ModelDrawState, expected: ModelDrawState) {
        for (actual, expected) in actual.pos.into_iter().zip(expected.pos) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
        for (actual, expected) in actual.rot.into_iter().zip(expected.rot) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
        for (actual, expected) in actual.zoom.into_iter().zip(expected.zoom) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
        for (actual, expected) in actual.tint.into_iter().zip(expected.tint) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
        for (actual, expected) in actual.glow.into_iter().zip(expected.glow) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
        for (actual, expected) in actual.fade.into_iter().zip(expected.fade) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
        assert_eq!(actual.vert_align.to_bits(), expected.vert_align.to_bits());
        assert_eq!(actual.blend_add, expected.blend_add);
        assert_eq!(actual.visible, expected.visible);
    }

    #[test]
    fn model_tween_dispatch_preserves_fused_bits_and_flags_without_allocations() {
        let mut seed = 0x1937_4682_u32;
        let mut state = || {
            let mut draw = ModelDrawState::default();
            for value in draw
                .pos
                .iter_mut()
                .chain(&mut draw.rot)
                .chain(&mut draw.zoom)
                .chain(&mut draw.tint)
                .chain(&mut draw.glow)
                .chain(&mut draw.fade)
                .chain([&mut draw.vert_align, &mut draw.texture_seconds])
            {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *value = f32::from_bits(seed);
            }
            draw.blend_add = seed & 1 != 0;
            draw.visible = seed & 2 != 0;
            draw
        };
        for _ in 0..4096 {
            let from = state();
            let to = state();
            for p in [0.0, f32::EPSILON, 0.5, 1.0_f32.next_down(), 1.0] {
                let expected = super::interpolate_model_draw_samples(&from, &to, p);
                crate::perf::assert_no_churn(|| {
                    let actual = super::interpolate_model_draw(&from, &to, p);
                    assert_draw_bits_eq(actual, expected);
                    assert_eq!(
                        actual.texture_seconds.to_bits(),
                        from.texture_seconds.to_bits()
                    );
                });
            }
        }
    }

    #[test]
    fn model_effect_clock_units_select_time_or_beat() {
        let mut effect = ModelEffectState::default();
        assert_eq!(model_effect_clock_units(effect, 2.0, 8.0), 2.0);
        effect.clock = ModelEffectClock::Beat;
        assert_eq!(model_effect_clock_units(effect, 2.0, 8.0), 8.0);
    }

    #[test]
    fn model_effect_mix_samples_itg_timing_curve() {
        let effect = ModelEffectState {
            mode: ModelEffectMode::Pulse,
            timing: [0.25, 0.25, 0.25, 0.25, 0.0],
            ..ModelEffectState::default()
        };

        assert_eq!(model_effect_mix(effect, 0.125, 0.0), Some(0.25));
        assert_eq!(model_effect_mix(effect, 0.375, 0.0), Some(0.5));
        assert_eq!(model_effect_mix(effect, 0.625, 0.0), Some(0.75));
        assert_eq!(model_effect_mix(effect, 0.875, 0.0), Some(1.0));
    }

    #[test]
    fn model_effect_mix_ignores_non_mixing_modes() {
        let effect = ModelEffectState {
            mode: ModelEffectMode::Spin,
            ..ModelEffectState::default()
        };

        assert_eq!(model_effect_mix(effect, 0.5, 0.0), None);
    }

    #[test]
    fn glowshift_mix_uses_sine_phase() {
        assert!((glowshift_mix(0.0) - 1.0).abs() <= f32::EPSILON);
        assert!((glowshift_mix(0.5) - 0.0).abs() <= 1e-6);
    }

    #[test]
    fn model_auto_rot_interpolates_and_wraps() {
        let keys = [
            ModelAutoRotKey {
                frame: 10.0,
                z_deg: 20.0,
            },
            ModelAutoRotKey {
                frame: 40.0,
                z_deg: 80.0,
            },
        ];

        assert_eq!(model_auto_rot_z_at(80.0, &keys, 0.0), Some(20.0));
        assert!((model_auto_rot_z_at(80.0, &keys, 25.0 / 30.0).unwrap() - 50.0).abs() <= 1e-6);
        assert_eq!(model_auto_rot_z_at(80.0, &keys, 40.0 / 30.0), Some(80.0));
        assert_eq!(model_auto_rot_z_at(80.0, &keys, 80.0 / 30.0), Some(20.0));
    }

    #[test]
    fn model_texture_uv_params_preserve_atlas_shift_only() {
        let uv_rect = [0.25, 0.5, 0.75, 1.0];

        assert_eq!(
            model_texture_uv_params(uv_rect, [64, 32], Some((256, 64))),
            ([0.5, 0.5], [0.25, 0.5], [0.0, 0.0])
        );
        assert_eq!(
            model_texture_uv_params(uv_rect, [64, 32], None),
            ([0.5, 0.5], [0.25, 0.5], [0.0, 0.0])
        );
        assert_eq!(
            model_texture_uv_params([0.5, 0.25, 0.75, 0.75], [64, 32], Some((256, 64))),
            ([0.25, 0.5], [0.5, 0.25], [0.25, -0.25])
        );
    }

    #[test]
    fn model_draw_at_applies_timeline_spin_and_clamps() {
        let from = ModelDrawState {
            tint: [2.0, -1.0, 0.5, 1.0],
            ..ModelDrawState::default()
        };
        let to = ModelDrawState {
            pos: [10.0, 0.0, 0.0],
            rot: [0.0, 0.0, 90.0],
            zoom: [2.0, 2.0, 2.0],
            tint: [0.5, 0.5, 0.5, 0.5],
            ..ModelDrawState::default()
        };
        let timeline = [ModelTweenSegment {
            start: 0.0,
            duration: 2.0,
            tween: TweenType::Linear,
            from,
            to,
        }];
        let effect = ModelEffectState {
            mode: ModelEffectMode::Spin,
            magnitude: [0.0, 0.0, 30.0],
            ..ModelEffectState::default()
        };

        let draw = model_draw_at(
            ModelDrawState::default(),
            &timeline,
            effect,
            0.0,
            &[],
            1.0,
            0.0,
        );

        assert_eq!(draw.pos[0], 5.0);
        assert_eq!(draw.rot[2], 75.0);
        assert_eq!(draw.zoom[0], 1.5);
        assert_eq!(draw.tint, [1.0, 0.0, 0.5, 0.75]);
    }

    #[test]
    fn cursor_draw_is_bit_exact_across_frames_and_backward_seeks() {
        let base = ModelDrawState::default();
        let first = ModelDrawState {
            pos: [8.0, -2.0, 1.0],
            rot: [5.0, 10.0, 20.0],
            tint: [0.8, 0.7, 0.6, 0.9],
            ..base
        };
        let second = ModelDrawState {
            pos: [12.0, 4.0, -3.0],
            rot: [15.0, 30.0, 60.0],
            zoom: [1.25, 0.75, 2.0],
            glow: [0.1, 0.2, 0.3, 0.4],
            ..first
        };
        let third = ModelDrawState {
            visible: false,
            blend_add: true,
            ..second
        };
        let timeline = [
            ModelTweenSegment {
                start: 0.0,
                duration: 1.0,
                tween: TweenType::Accelerate,
                from: base,
                to: first,
            },
            ModelTweenSegment {
                start: 1.0,
                duration: 2.0,
                tween: TweenType::Decelerate,
                from: first,
                to: second,
            },
            ModelTweenSegment {
                start: 3.0,
                duration: 0.0,
                tween: TweenType::Linear,
                from: second,
                to: third,
            },
        ];
        let effect = ModelEffectState {
            mode: ModelEffectMode::Spin,
            magnitude: [2.0, 3.0, 4.0],
            ..ModelEffectState::default()
        };
        let auto_rot = [ModelAutoRotKey {
            frame: 0.0,
            z_deg: 11.0,
        }];
        let mut cursor = ModelTweenCursor::default();

        for time in [-1.0, 0.0, 0.25, 1.0, 1.75, 3.0, 5.0, 1.25, 4.0] {
            let expected =
                model_draw_at(base, &timeline, effect, 30.0, &auto_rot, time, time * 4.0);
            let actual = model_draw_at_cursor(
                base,
                &timeline,
                effect,
                30.0,
                &auto_rot,
                [time, time * 4.0],
                &mut cursor,
            );
            assert_draw_bits_eq(actual, expected);
        }
    }

    #[test]
    fn model_glow_with_draw_samples_glowshift_channel() {
        let draw = ModelDrawState {
            glow: [1.0, 1.0, 1.0, 1.0],
            ..ModelDrawState::default()
        };
        let effect = ModelEffectState {
            mode: ModelEffectMode::GlowShift,
            color1: [1.0, 0.0, 0.0, 1.0],
            color2: [0.0, 0.0, 1.0, 0.5],
            ..ModelEffectState::default()
        };

        let glow = model_glow_with_draw(draw, effect, 0.0, 0.0, 0.25).unwrap();

        assert_eq!(glow, [1.0, 0.0, 0.0, 0.25]);
    }
}
