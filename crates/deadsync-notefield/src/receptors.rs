use crate::draw_list::push_draw;
use crate::*;
use deadlib_math::Fma;
use deadlib_present::actors::{FlatDraw, FlatSprite, SpriteSource};
use deadlib_render_core::BlendMode;
use deadsync_noteskin::runtime::ReceptorOverlay;
use deadsync_noteskin::{
    NoteskinSlot, ReceptorGlowBehavior, ReceptorIdleGlow, ReceptorReverseBehavior,
};

pub(crate) fn receptor_row_center(
    field_center_x: f32,
    local_col: usize,
    receptor_y: f32,
    beat_factor_value: f32,
    elapsed: f32,
    col_offsets: &[f32],
    invert: &[f32],
    tornado: &[TornadoBounds],
    tornado_cache: &[TornadoLaneCache],
    move_x_offsets: &[f32],
    move_y_offset: f32,
    params: &NoteXParams,
    tiny_scale: f32,
    tipsy_offset: f32,
) -> [f32; 2] {
    let x = field_center_x
        + note_x_offset_cached(
            local_col,
            0.0,
            beat_factor_value,
            elapsed,
            col_offsets,
            invert,
            tornado,
            tornado_cache,
            move_x_offsets,
            params,
            tiny_scale,
        );
    let y = receptor_y + move_y_offset + tipsy_offset;
    [x, y]
}

pub(crate) fn hold_indicator_column_x(
    field_center_x: f32,
    local_col: usize,
    beat_factor_value: f32,
    elapsed: f32,
    col_offsets: &[f32],
    invert: &[f32],
    tornado: &[TornadoBounds],
    move_x: &[f32],
    params: &NoteXParams,
    tiny_zoom: f32,
) -> f32 {
    field_center_x
        + note_x_offset(
            local_col,
            0.0,
            beat_factor_value,
            elapsed,
            col_offsets,
            invert,
            tornado,
            move_x,
            params,
            tiny_zoom,
        )
}

/// Per-lane canonical receptor inputs supplied by a concrete gameplay screen.
pub(crate) struct ReceptorDrawRequest<'a, S> {
    /// Resolved lazily by the adapter so hidden targets preserve the old
    /// short-circuit behavior and never index the concrete noteskin slots.
    pub target_slot: Option<&'a S>,
    pub target_reverse: Option<ReceptorReverseBehavior>,
    pub idle_glow_slot: Option<&'a S>,
    pub overlays: &'a [ReceptorOverlay<S>],
    pub idle_glow_reverse: Option<ReceptorReverseBehavior>,
    pub idle_glow_shares_press: bool,
    pub hold_slot: Option<&'a S>,
    pub center: [f32; 2],
    pub hidden: bool,
    pub hide_targets: bool,
    pub reverse: bool,
    pub bop_zoom: f32,
    pub effect_zoom: f32,
    pub spline_zoom: [f32; 3],
    pub confusion_rotation_deg: f32,
    pub elapsed: f32,
    pub beat: f32,
    pub idle_glow_alpha: f32,
    pub press_visual: Option<(f32, f32)>,
    pub receptor_alpha: f32,
    pub field_zoom: f32,
    pub rotation_x_deg: f32,
    pub rotation_y_deg: f32,
    pub pulse_color: [f32; 4],
    pub idle_glow: ReceptorIdleGlow,
    pub press_behavior: ReceptorGlowBehavior,
}

/// Lazily resolved press-glow inputs, read only after hold composition succeeds.
pub(crate) struct ReceptorPress<'a, S> {
    pub slot: &'a S,
    pub reverse: Option<ReceptorReverseBehavior>,
    pub visual: (f32, f32),
}

struct ReceptorSpriteDraw {
    align: [f32; 2],
    center: [f32; 2],
    size: [f32; 2],
    zoom: [f32; 2],
    tint: [f32; 4],
    rotation_x_deg: f32,
    rotation_y_deg: f32,
    rotation_z_deg: f32,
    uv: [f32; 4],
    blend: BlendMode,
    z: i16,
}

/// Appends a lane's target, idle glow, hold explosion, press glow, and trailing overlays.
pub(crate) fn compose_receptor_draws<'a, S, F, P>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    request: ReceptorDrawRequest<'a, S>,
    resolve_press: P,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: FnOnce() -> Option<ReceptorPress<'a, S>>,
{
    let targets_visible =
        !request.hidden && !request.hide_targets && request.receptor_alpha > f32::EPSILON;
    let idle_press_zoom = if request.idle_glow_shares_press {
        request.press_visual.map_or(1.0, |visual| visual.1)
    } else {
        1.0
    };
    if targets_visible {
        for overlay in request
            .overlays
            .iter()
            .filter(|overlay| overlay.before_target)
        {
            compose_receptor_overlay(
                draws,
                model_cache,
                &request,
                &overlay.slot,
                overlay.reverse,
                1.0,
                1.0,
                false,
                crate::style::RECEPTOR_Z - 2,
                sprite_source,
            );
        }
        let slot = request
            .target_slot
            .expect("visible receptor target must have a noteskin slot");
        let reverse = request
            .target_reverse
            .unwrap_or_default()
            .state(request.reverse);
        let rotation = slot.sprite_def().rotation_deg as f32 + reverse.base_rotation_z();
        let draw = model_cache.draw_at(slot, request.elapsed, request.beat);
        let base_size = effect_size(slot, request.field_zoom, request.effect_zoom);
        let size = [base_size[0] * draw.zoom[0], base_size[1] * draw.zoom[1]];
        let color = request.pulse_color;
        let alpha = color[3] * draw.tint[3] * request.receptor_alpha;
        if draw.visible
            && alpha > f32::EPSILON
            && size[0] * request.field_zoom.signum() > f32::EPSILON
            && size[1] * request.field_zoom.signum() > f32::EPSILON
        {
            let frame = slot.frame_index(request.elapsed, request.beat);
            let uv = slot.uv_for_frame_at(frame, request.elapsed);
            let center = draw_center(
                slot,
                request.center,
                draw.pos,
                request.field_zoom * request.effect_zoom,
                request.spline_zoom,
            );
            append_receptor_sprite(
                draws,
                slot,
                sprite_source,
                ReceptorSpriteDraw {
                    align: [0.5, reverse.vert_align.unwrap_or(draw.vert_align)],
                    center,
                    size,
                    zoom: mirrored_zoom(
                        slot,
                        request.bop_zoom * idle_press_zoom * request.effect_zoom.signum(),
                        request.spline_zoom,
                    ),
                    tint: [
                        color[0] * draw.tint[0],
                        color[1] * draw.tint[1],
                        color[2] * draw.tint[2],
                        alpha,
                    ],
                    rotation_x_deg: request.rotation_x_deg,
                    rotation_y_deg: request.rotation_y_deg,
                    rotation_z_deg: draw.rot[2] - rotation + request.confusion_rotation_deg,
                    uv,
                    blend: BlendMode::Alpha,
                    z: crate::style::RECEPTOR_Z,
                },
            );
        }
    }

    if targets_visible
        && request.idle_glow.is_visible()
        && let Some(slot) = request.idle_glow_slot
    {
        compose_receptor_overlay(
            draws,
            model_cache,
            &request,
            slot,
            request.idle_glow_reverse.unwrap_or_default(),
            request.idle_glow_alpha,
            idle_press_zoom,
            request.idle_glow_shares_press && request.press_behavior.blend_add,
            crate::style::RECEPTOR_GLOW_Z,
            sprite_source,
        );
    }

    if let Some(slot) = request.hold_slot {
        let draw = song_lua_note_model_draw(
            model_cache.draw_at(slot, request.elapsed, request.beat),
            [request.rotation_x_deg, request.rotation_y_deg],
        );
        let base_size = effect_size(slot, request.field_zoom, request.effect_zoom);
        let size = [
            base_size[0] * draw.zoom[0].max(0.0),
            base_size[1] * draw.zoom[1].max(0.0),
        ];
        if size[0].abs() <= f32::EPSILON || size[1].abs() <= f32::EPSILON {
            return;
        }
        let frame = slot.frame_index(request.elapsed, request.beat);
        let uv = slot.uv_for_frame_at(frame, request.elapsed);
        let final_rotation =
            slot.sprite_def().rotation_deg as f32 - draw.rot[2] - request.confusion_rotation_deg
                + if request.effect_zoom < 0.0 {
                    180.0
                } else {
                    0.0
                };
        let color = draw.tint;
        let glow = slot.model_glow_with_draw(draw, request.elapsed, request.beat, color[3]);
        let blend = if draw.blend_add {
            BlendMode::Add
        } else {
            BlendMode::Alpha
        };
        let mut model_draw = draw;
        for (zoom, spline) in model_draw.zoom.iter_mut().zip(request.spline_zoom) {
            *zoom *= spline;
        }
        if push_cached_model_draw(
            draws,
            slot,
            model_draw,
            request.center,
            size,
            uv,
            -final_rotation,
            color,
            blend,
            crate::style::HOLD_EXPLOSION_Z,
            0.0,
            model_cache,
            None,
            false,
        ) {
            if let Some(glow) = glow
                && let Some(FlatDraw::TexturedMesh(mesh)) = draws.last()
            {
                let mut mesh = mesh.clone();
                mesh.tint = model_tint(glow, draw);
                push_draw(draws, || FlatDraw::TexturedMesh(mesh));
            }
        } else {
            append_receptor_sprite(
                draws,
                slot,
                sprite_source,
                ReceptorSpriteDraw {
                    align: [0.5, 0.5],
                    center: request.center,
                    size,
                    zoom: [request.spline_zoom[0], request.spline_zoom[1]],
                    tint: color,
                    rotation_x_deg: request.rotation_x_deg,
                    rotation_y_deg: request.rotation_y_deg,
                    rotation_z_deg: -final_rotation,
                    uv,
                    blend,
                    z: crate::style::HOLD_EXPLOSION_Z,
                },
            );
            if let Some(glow) = glow {
                let Some(FlatDraw::Sprite(sprite)) = draws.last() else {
                    unreachable!("hold explosion sprite was appended above");
                };
                let mut sprite = sprite.clone();
                sprite.tint = glow;
                push_draw(draws, || FlatDraw::Sprite(sprite));
            }
        }
    }

    if targets_visible
        && !request.idle_glow_shares_press
        && let Some(press) = resolve_press()
    {
        let (alpha, zoom) = press.visual;
        let slot = press.slot;
        let alpha = alpha * request.receptor_alpha;
        if alpha > f32::EPSILON {
            let draw = model_cache.draw_at(slot, request.elapsed, request.beat);
            let base_size = effect_size(slot, request.field_zoom, request.effect_zoom);
            let reverse = press.reverse.unwrap_or_default().state(request.reverse);
            let rotation = slot.sprite_def().rotation_deg as f32 + reverse.base_rotation_z();
            let size = [
                base_size[0] * zoom * draw.zoom[0],
                base_size[1] * zoom * draw.zoom[1],
            ];
            if draw.visible
                && size[0] * request.field_zoom.signum() > f32::EPSILON
                && size[1] * request.field_zoom.signum() > f32::EPSILON
            {
                let frame = slot.frame_index(request.elapsed, request.beat);
                let uv = slot.uv_for_frame_at(frame, request.elapsed);
                let center = draw_center(
                    slot,
                    request.center,
                    draw.pos,
                    request.field_zoom * request.effect_zoom,
                    request.spline_zoom,
                );
                append_receptor_sprite(
                    draws,
                    slot,
                    sprite_source,
                    ReceptorSpriteDraw {
                        align: [0.5, reverse.vert_align.unwrap_or(draw.vert_align)],
                        center,
                        size,
                        zoom: mirrored_zoom(slot, request.bop_zoom * request.effect_zoom.signum(),
                            request.spline_zoom),
                        tint: [
                            draw.tint[0],
                            draw.tint[1],
                            draw.tint[2],
                            alpha * draw.tint[3],
                        ],
                        rotation_x_deg: request.rotation_x_deg,
                        rotation_y_deg: request.rotation_y_deg,
                        rotation_z_deg: draw.rot[2] - rotation + request.confusion_rotation_deg,
                        uv,
                        blend: if request.press_behavior.blend_add {
                            BlendMode::Add
                        } else {
                            BlendMode::Alpha
                        },
                        z: if request.press_behavior.draw_before_target {
                            crate::style::RECEPTOR_Z - 1
                        } else {
                            crate::style::RECEPTOR_GLOW_Z
                        },
                    },
                );
            }
        }
    }
    if targets_visible {
        for overlay in request
            .overlays
            .iter()
            .filter(|overlay| !overlay.before_target)
        {
            compose_receptor_overlay(
                draws,
                model_cache,
                &request,
                &overlay.slot,
                overlay.reverse,
                1.0,
                1.0,
                false,
                crate::style::RECEPTOR_GLOW_Z,
                sprite_source,
            );
        }
    }
}

fn compose_receptor_overlay<S, F>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    request: &ReceptorDrawRequest<'_, S>,
    slot: &S,
    reverse: ReceptorReverseBehavior,
    opacity: f32,
    press_zoom: f32,
    force_add: bool,
    z: i16,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let reverse = reverse.state(request.reverse);
    let rotation = slot.sprite_def().rotation_deg as f32 + reverse.base_rotation_z();
    let draw = model_cache.draw_at(slot, request.elapsed, request.beat);
    let base_size = effect_size(slot, request.field_zoom, request.effect_zoom);
    let size = [base_size[0] * draw.zoom[0], base_size[1] * draw.zoom[1]];
    let alpha = opacity * draw.tint[3] * request.receptor_alpha;
    if draw.visible
        && alpha > f32::EPSILON
        && size[0] * request.field_zoom.signum() > f32::EPSILON
        && size[1] * request.field_zoom.signum() > f32::EPSILON
    {
        let frame = slot.frame_index(request.elapsed, request.beat);
        let uv = slot.uv_for_frame_at(frame, request.elapsed);
        let center = draw_center(
            slot,
            request.center,
            draw.pos,
            request.field_zoom * request.effect_zoom,
            request.spline_zoom,
        );
        append_receptor_sprite(
            draws,
            slot,
            sprite_source,
            ReceptorSpriteDraw {
                align: [0.5, reverse.vert_align.unwrap_or(draw.vert_align)],
                center,
                size,
                zoom: mirrored_zoom(
                    slot,
                    request.bop_zoom * press_zoom * request.effect_zoom.signum(),
                    request.spline_zoom,
                ),
                tint: [draw.tint[0], draw.tint[1], draw.tint[2], alpha],
                rotation_x_deg: request.rotation_x_deg,
                rotation_y_deg: request.rotation_y_deg,
                rotation_z_deg: draw.rot[2] - rotation + request.confusion_rotation_deg,
                uv,
                blend: if draw.blend_add || force_add {
                    BlendMode::Add
                } else {
                    BlendMode::Alpha
                },
                z,
            },
        );
    }
}

fn effect_size<S: NoteskinSlot>(slot: &S, field_zoom: f32, effect_zoom: f32) -> [f32; 2] {
    let size = slot.logical_size();
    // Effect inversion has its own rotation/UV handling below. Mini is the
    // parent scale and must retain its sign in the geometry, including Models.
    [
        (size[0] * field_zoom * effect_zoom).abs() * field_zoom.signum(),
        (size[1] * field_zoom * effect_zoom).abs() * field_zoom.signum(),
    ]
}

fn draw_center<S: NoteskinSlot>(
    slot: &S,
    center: [f32; 2],
    position: [f32; 3],
    scale: f32,
    spline_zoom: [f32; 3],
) -> [f32; 2] {
    let [sin_r, cos_r] = slot.base_rot_sin_cos();
    let x = position[0] * scale * spline_zoom[0];
    let y = position[1] * scale * spline_zoom[1];
    let offset = [y.fma(-sin_r, x * cos_r), y.fma(cos_r, x * sin_r)];
    [center[0] + offset[0], center[1] + offset[1]]
}

fn mirrored_zoom<S: NoteskinSlot>(slot: &S, zoom: f32, spline_zoom: [f32; 3]) -> [f32; 2] {
    [
        spline_zoom[0] * if slot.sprite_def().mirror_h { -zoom } else { zoom },
        spline_zoom[1] * if slot.sprite_def().mirror_v { -zoom } else { zoom },
    ]
}

fn append_receptor_sprite<S, F>(
    draws: &mut Vec<FlatDraw>,
    slot: &S,
    sprite_source: &F,
    draw: ReceptorSpriteDraw,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let signed_size = [
        draw.size[0] * draw.zoom[0].abs(),
        draw.size[1] * draw.zoom[1].abs(),
    ];
    let size = signed_size.map(f32::abs);
    let offset = [
        (0.5 - draw.align[0]) * signed_size[0],
        (0.5 - draw.align[1]) * signed_size[1],
    ];
    let (sin, cos) = draw.rotation_z_deg.to_radians().sin_cos();
    let source = sprite_source(slot);
    push_draw(draws, || {
        FlatDraw::Sprite(FlatSprite {
            vertex_color_encoding: Default::default(),
            center: [
                draw.center[0] + cos * offset[0] - sin * offset[1],
                draw.center[1] + sin * offset[0] + cos * offset[1],
            ],
            world_z: 0.0,
            size,
            source,
            tint: draw.tint,
            glow: [1.0, 1.0, 1.0, 0.0],
            uv_rect: draw.uv,
            flip_x: (draw.zoom[0] < 0.0) ^ (signed_size[0] < 0.0),
            flip_y: (draw.zoom[1] < 0.0) ^ (signed_size[1] < 0.0),
            fade: [0.0; 4],
            blend: draw.blend,
            rot_x_deg: draw.rotation_x_deg,
            rot_y_deg: draw.rotation_y_deg,
            rot_z_deg: draw.rotation_z_deg,
            z: draw.z,
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_present::actors::FlatDraw;
    use deadsync_noteskin::{
        ModelDrawState, ModelMesh, ModelVertex, ReceptorPulse, ReceptorReverseState,
        SpriteDefinition,
    };
    use std::cell::Cell;
    use std::sync::Arc;

    struct TestSlot {
        def: SpriteDefinition,
        logical_size: [f32; 2],
        model: Option<ModelMesh>,
        draw: ModelDrawState,
        glow: Option<[f32; 4]>,
        texture: Arc<str>,
        frame_samples: Cell<usize>,
        uv_samples: Cell<usize>,
    }

    impl TestSlot {
        fn sprite(key: &str) -> Self {
            Self {
                def: SpriteDefinition {
                    size: [64, 64],
                    ..SpriteDefinition::default()
                },
                logical_size: [64.0, 64.0],
                model: None,
                draw: ModelDrawState::default(),
                glow: None,
                texture: Arc::from(key),
                frame_samples: Cell::new(0),
                uv_samples: Cell::new(0),
            }
        }

        fn model(key: &str) -> Self {
            let mut slot = Self::sprite(key);
            slot.model = Some(ModelMesh {
                material: None,
                vertices: Arc::from([ModelVertex {
                    normal: [0.0, 0.0, 1.0],
                    pos: [0.0, 0.0, 0.0],
                    uv: [0.0, 0.0],
                    tex_matrix_scale: [1.0, 1.0],
                }]),
                bounds: [0.0, 0.0, 0.0, 64.0, 64.0, 0.0],
            });
            slot
        }
    }

    impl NoteskinSlot for TestSlot {
        fn sprite_def(&self) -> &SpriteDefinition {
            &self.def
        }

        fn source_size(&self) -> [i32; 2] {
            [self.logical_size[0] as i32, self.logical_size[1] as i32]
        }

        fn logical_size(&self) -> [f32; 2] {
            self.logical_size
        }

        fn texture_key_shared(&self) -> Arc<str> {
            self.texture.clone()
        }

        fn model(&self) -> Option<&ModelMesh> {
            self.model.as_ref()
        }

        fn base_rot_sin_cos(&self) -> [f32; 2] {
            [0.0, 1.0]
        }

        fn frame_index(&self, _time: f32, _beat: f32) -> usize {
            self.frame_samples.set(self.frame_samples.get() + 1);
            0
        }

        fn frame_index_from_phase(&self, _phase: f32) -> usize {
            0
        }

        fn uv_for_frame_at(&self, _frame_index: usize, _elapsed: f32) -> [f32; 4] {
            self.uv_samples.set(self.uv_samples.get() + 1);
            [0.1, 0.2, 0.8, 0.9]
        }

        fn model_draw_at(&self, _time: f32, _beat: f32) -> ModelDrawState {
            self.draw
        }

        fn model_glow_with_draw(
            &self,
            _draw: ModelDrawState,
            _time: f32,
            _beat: f32,
            _diffuse_alpha: f32,
        ) -> Option<[f32; 4]> {
            self.glow
        }

        fn model_uv_params(&self, uv: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
            ([uv[2] - uv[0], uv[3] - uv[1]], [uv[0], uv[1]], [0.0, 0.0])
        }
    }

    fn pulse() -> ReceptorPulse {
        ReceptorPulse {
            effect_color1: [1.0; 4],
            effect_color2: [1.0; 4],
            effect_period: 1.0,
            ramp_to_half: 0.0,
            hold_at_half: 0.0,
            ramp_to_full: 0.0,
            hold_at_full: 0.0,
            hold_at_zero: 0.0,
            effect_offset: 0.0,
        }
    }

    fn request<'a>(
        target: Option<&'a TestSlot>,
        hold: Option<&'a TestSlot>,
        pulse: &'a ReceptorPulse,
    ) -> ReceptorDrawRequest<'a, TestSlot> {
        ReceptorDrawRequest {
            target_slot: target,
            target_reverse: None,
            idle_glow_slot: None,
            overlays: &[],
            idle_glow_reverse: None,
            idle_glow_shares_press: false,
            hold_slot: hold,
            center: [10.0, 20.0],
            hidden: false,
            hide_targets: false,
            reverse: false,
            bop_zoom: 1.0,
            effect_zoom: 1.0,
            spline_zoom: [1.0; 3],
            confusion_rotation_deg: 0.0,
            elapsed: 2.0,
            beat: 3.0,
            idle_glow_alpha: 0.0,
            press_visual: None,
            receptor_alpha: 1.0,
            field_zoom: 1.0,
            rotation_x_deg: 0.0,
            rotation_y_deg: 0.0,
            pulse_color: pulse.color_for_beat(3.0),
            idle_glow: ReceptorIdleGlow::None,
            press_behavior: ReceptorGlowBehavior::default(),
        }
    }

    fn texture_source(slot: &TestSlot) -> SpriteSource {
        SpriteSource::TextureHandle {
            key: slot.texture.clone(),
            handle: 77,
            generation: 9,
        }
    }

    fn assert_sprite(draw: &FlatDraw, key: &str, z: i16, blend: BlendMode) {
        let FlatDraw::Sprite(sprite) = draw else {
            panic!("expected sprite draw, got {draw:?}");
        };
        let FlatSprite {
            source,
            z: actual_z,
            blend: actual_blend,
            ..
        } = sprite;
        assert_eq!(*actual_z, z);
        assert_eq!(*actual_blend, blend);
        assert!(matches!(
            source,
            SpriteSource::TextureHandle {
                key: actual_key,
                handle: 77,
                generation: 9,
            } if actual_key.as_ref() == key
        ));
    }

    #[test]
    fn lane_sequence_preserves_actor_order_z_and_cached_sources() {
        let target = TestSlot::sprite("target");
        let mut hold = TestSlot::sprite("hold");
        hold.draw.blend_add = true;
        hold.glow = Some([0.2, 0.3, 0.4, 0.5]);
        let press = TestSlot::sprite("press");
        let pulse = pulse();
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request(Some(&target), Some(&hold), &pulse),
            || {
                Some(ReceptorPress {
                    slot: &press,
                    reverse: None,
                    visual: (0.75, 1.25),
                })
            },
            &texture_source,
        );

        assert_eq!(actors.len(), 4);
        assert_sprite(&actors[0], "target", 100, BlendMode::Alpha);
        assert_sprite(&actors[1], "hold", 145, BlendMode::Add);
        assert_sprite(&actors[2], "hold", 145, BlendMode::Add);
        assert_sprite(&actors[3], "press", 105, BlendMode::Add);
    }

    #[test]
    fn pump_idle_glow_uses_beat_alpha_and_additive_layer() {
        let target = TestSlot::sprite("target");
        let glow = TestSlot::sprite("glow");
        let pulse = pulse();
        let mut request = request(Some(&target), None, &pulse);
        request.idle_glow = ReceptorIdleGlow::BeatFade;
        request.idle_glow_slot = Some(&glow);
        request.idle_glow_shares_press = true;
        request.beat = 0.25;
        request.idle_glow_alpha = request.idle_glow.alpha(request.beat, false);
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request,
            || panic!("idle beat glow must not use the press-only path"),
            &texture_source,
        );

        assert_eq!(actors.len(), 2);
        assert_eq!(glow.frame_samples.get(), 1);
        assert_eq!(glow.uv_samples.get(), 1);
        assert_sprite(&actors[1], "glow", 105, BlendMode::Add);
        let FlatDraw::Sprite(FlatSprite { tint, .. }) = &actors[1] else {
            panic!("expected idle glow sprite");
        };
        assert_eq!(*tint, [1.0, 1.0, 1.0, 0.5]);
    }

    #[test]
    fn pump_idle_glow_hides_during_second_half_beat_and_delay_boundary() {
        let target = TestSlot::sprite("target");
        let glow = TestSlot::sprite("glow");
        let pulse = pulse();

        for (beat, is_in_delay) in [(0.75, false), (4.0, true)] {
            let mut request = request(Some(&target), None, &pulse);
            request.idle_glow = ReceptorIdleGlow::BeatFade;
            request.idle_glow_slot = Some(&glow);
            request.idle_glow_shares_press = true;
            request.beat = beat;
            request.idle_glow_alpha = request.idle_glow.alpha(beat, is_in_delay);
            let mut actors = Vec::new();

            compose_receptor_draws(
                &mut actors,
                &mut ModelMeshCache::default(),
                request,
                || None,
                &texture_source,
            );

            assert_eq!(actors.len(), 1, "beat={beat}, delay={is_in_delay}");
            assert_eq!(glow.frame_samples.get(), 0);
            assert_eq!(glow.uv_samples.get(), 0);
            assert_sprite(&actors[0], "target", 100, BlendMode::Alpha);
        }
    }

    #[test]
    fn actor_effect_idle_layer_does_not_suppress_distinct_press_glow() {
        let target = TestSlot::sprite("target");
        let idle = TestSlot::sprite("idle");
        let press = TestSlot::sprite("press");
        let pulse = pulse();
        let mut request = request(Some(&target), None, &pulse);
        request.idle_glow = ReceptorIdleGlow::ActorEffect;
        request.idle_glow_alpha = request.idle_glow.alpha(request.beat, false);
        request.idle_glow_slot = Some(&idle);
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request,
            || {
                Some(ReceptorPress {
                    slot: &press,
                    reverse: None,
                    visual: (0.6, 1.0),
                })
            },
            &texture_source,
        );

        assert_eq!(actors.len(), 3);
        assert_sprite(&actors[0], "target", 100, BlendMode::Alpha);
        assert_sprite(&actors[1], "idle", 105, BlendMode::Alpha);
        assert_sprite(&actors[2], "press", 105, BlendMode::Add);
    }

    #[test]
    fn receptor_underlay_and_press_light_stay_below_visible_target() {
        let target = TestSlot::sprite("target");
        let press = TestSlot::sprite("press");
        let mut rail = TestSlot::sprite("rail");
        rail.logical_size = [64.0, 1.0];
        rail.draw.zoom = [1.0, 480.0, 1.0];
        rail.draw.vert_align = 1.0;
        rail.draw.rot[2] = 180.0;
        let overlays = [ReceptorOverlay {
            slot: rail,
            reverse: Default::default(),
            before_target: true,
        }];
        let pulse = pulse();
        for pressed in [false, true] {
            let mut request = request(Some(&target), None, &pulse);
            request.overlays = &overlays;
            request.press_behavior.draw_before_target = true;
            let mut draws = Vec::new();
            compose_receptor_draws(
                &mut draws,
                &mut ModelMeshCache::default(),
                request,
                || {
                    pressed.then_some(ReceptorPress {
                        slot: &press,
                        reverse: None,
                        visual: (1.0, 1.0),
                    })
                },
                &texture_source,
            );
            assert_eq!(draws.len(), if pressed { 3 } else { 2 });
            assert_sprite(&draws[0], "rail", 98, BlendMode::Alpha);
            assert_sprite(&draws[1], "target", 100, BlendMode::Alpha);
            if pressed {
                assert_sprite(&draws[2], "press", 99, BlendMode::Add);
            }
            let FlatDraw::Sprite(rail) = &draws[0] else {
                panic!("rail sprite")
            };
            assert_eq!(rail.size, [64.0, 480.0]);
            assert!((rail.center[0] - 10.0).abs() < 0.001);
            assert!(
                (rail.center[1] - 260.0).abs() < 0.001,
                "bottom alignment must rotate around the receptor pivot"
            );
        }
    }

    #[test]
    fn trailing_receptor_overlays_preserve_order_rotation_and_visibility() {
        let target = TestSlot::sprite("target");
        let idle = TestSlot::sprite("idle");
        let press = TestSlot::sprite("press");
        let mut sparkle = TestSlot::sprite("sparkle");
        sparkle.def.rotation_deg = 90;
        sparkle.draw.tint[3] = 0.25;
        sparkle.draw.blend_add = true;
        let mut hidden = TestSlot::sprite("hidden");
        hidden.draw.visible = false;
        let overlays = [
            ReceptorOverlay {
                before_target: false,
                slot: sparkle,
                reverse: ReceptorReverseBehavior {
                    reverse_on: ReceptorReverseState {
                        base_rotation_z: Some(180.0),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
            ReceptorOverlay {
                before_target: false,
                slot: hidden,
                reverse: Default::default(),
            },
        ];
        let pulse = pulse();
        for reverse in [false, true] {
            for hide_targets in [false, true] {
                let mut request = request(Some(&target), None, &pulse);
                request.idle_glow = ReceptorIdleGlow::ActorEffect;
                request.idle_glow_alpha = 1.0;
                request.idle_glow_slot = Some(&idle);
                request.overlays = &overlays;
                request.reverse = reverse;
                request.hide_targets = hide_targets;
                request.receptor_alpha = 0.5;
                let mut draws = Vec::new();
                compose_receptor_draws(
                    &mut draws,
                    &mut ModelMeshCache::default(),
                    request,
                    || {
                        Some(ReceptorPress {
                            slot: &press,
                            reverse: None,
                            visual: (0.6, 1.0),
                        })
                    },
                    &texture_source,
                );
                if hide_targets {
                    assert!(draws.is_empty());
                    continue;
                }
                assert_eq!(draws.len(), 4);
                assert_sprite(&draws[0], "target", 100, BlendMode::Alpha);
                assert_sprite(&draws[1], "idle", 105, BlendMode::Alpha);
                assert_sprite(&draws[2], "press", 105, BlendMode::Add);
                assert_sprite(&draws[3], "sparkle", 105, BlendMode::Add);
                let FlatDraw::Sprite(sprite) = &draws[3] else {
                    panic!("overlay sprite")
                };
                assert_eq!(sprite.tint[3], 0.125);
                assert_eq!(sprite.rot_z_deg, if reverse { -270.0 } else { -90.0 });
            }
        }
    }

    #[test]
    fn receptor_layers_face_their_columns() {
        let pulse = pulse();
        for (rotation, expected) in [
            (90, [-1.0, 0.0]),
            (0, [0.0, -1.0]),
            (180, [0.0, 1.0]),
            (-90, [1.0, 0.0]),
        ] {
            let mut slot = TestSlot::sprite("receptor");
            slot.def.rotation_deg = rotation;
            let mut overlay = TestSlot::sprite("overlay");
            overlay.def.rotation_deg = rotation;
            let overlays = [ReceptorOverlay {
                before_target: false,
                slot: overlay,
                reverse: Default::default(),
            }];
            let mut request = request(Some(&slot), None, &pulse);
            request.idle_glow = ReceptorIdleGlow::ActorEffect;
            request.idle_glow_alpha = 1.0;
            request.idle_glow_slot = Some(&slot);
            request.overlays = &overlays;
            let mut draws = Vec::new();
            compose_receptor_draws(
                &mut draws,
                &mut ModelMeshCache::default(),
                request,
                || {
                    Some(ReceptorPress {
                        slot: &slot,
                        reverse: None,
                        visual: (1.0, 1.0),
                    })
                },
                &texture_source,
            );
            assert_eq!(draws.len(), 4, "target, idle, press, and overlay");
            for draw in draws {
                let FlatDraw::Sprite(sprite) = draw else {
                    panic!("receptor sprite");
                };
                let tip = deadlib_math::Mat2::from_angle(sprite.rot_z_deg.to_radians()) * deadlib_math::Vec2::NEG_Y;
                assert!((tip - deadlib_math::Vec2::from(expected)).length() < 1e-6);
            }
        }
    }

    #[test]
    fn target_preserves_reverse_mirror_bop_and_authored_transform() {
        let mut target = TestSlot::sprite("target");
        target.def.rotation_deg = 30;
        target.def.mirror_h = true;
        target.def.mirror_v = true;
        target.logical_size = [64.0, 32.0];
        target.draw.pos = [2.0, 3.0, 0.0];
        target.draw.rot[2] = 7.0;
        target.draw.zoom = [1.5, 0.5, 1.0];
        let pulse = pulse();
        let mut request = request(Some(&target), None, &pulse);
        request.target_reverse = Some(ReceptorReverseBehavior {
            reverse_on: ReceptorReverseState {
                base_rotation_z: Some(180.0),
                vert_align: Some(1.0),
            },
            ..ReceptorReverseBehavior::default()
        });
        request.reverse = true;
        request.bop_zoom = 1.25;
        request.field_zoom = 2.0;
        request.effect_zoom = 0.5;
        request.confusion_rotation_deg = 4.0;
        request.rotation_y_deg = 12.0;
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request,
            || None,
            &texture_source,
        );

        let FlatDraw::Sprite(FlatSprite {
            center,
            size,
            flip_x,
            flip_y,
            rot_y_deg,
            rot_z_deg,
            ..
        }) = &actors[0]
        else {
            panic!("expected target sprite");
        };
        // Alignment is applied in the actor's rotated local coordinates.
        assert!((center[0] - 15.25568).abs() < 0.0001);
        assert!((center[1] - 32.455185).abs() < 0.0001);
        assert_eq!(*size, [120.0, 20.0]);
        assert!(*flip_x && *flip_y);
        assert_eq!(*rot_y_deg, 12.0);
        assert_eq!(*rot_z_deg, -199.0);
    }

    #[test]
    fn press_preserves_reverse_geometry_tint_and_normal_blend() {
        let target = TestSlot::sprite("target");
        let mut press = TestSlot::sprite("press");
        press.def.rotation_deg = 20;
        press.def.mirror_h = true;
        press.logical_size = [10.0, 20.0];
        press.draw.pos = [4.0, -2.0, 0.0];
        press.draw.rot[2] = 5.0;
        press.draw.zoom = [0.5, 2.0, 1.0];
        press.draw.tint = [0.2, 0.4, 0.6, 0.8];
        let pulse = pulse();
        let mut request = request(Some(&target), None, &pulse);
        request.bop_zoom = 0.8;
        request.field_zoom = 1.5;
        request.effect_zoom = 2.0;
        request.confusion_rotation_deg = 3.0;
        request.rotation_y_deg = 7.0;
        request.receptor_alpha = 0.6;
        request.reverse = true;
        request.press_behavior.blend_add = false;
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request,
            || {
                Some(ReceptorPress {
                    slot: &press,
                    reverse: Some(ReceptorReverseBehavior {
                        reverse_on: ReceptorReverseState {
                            base_rotation_z: Some(90.0),
                            vert_align: Some(0.25),
                        },
                        ..ReceptorReverseBehavior::default()
                    }),
                    visual: (0.5, 1.25),
                })
            },
            &texture_source,
        );

        let FlatDraw::Sprite(FlatSprite {
            center,
            size,
            source,
            tint,
            uv_rect,
            flip_x,
            flip_y,
            blend,
            rot_y_deg,
            rot_z_deg,
            ..
        }) = &actors[1]
        else {
            panic!("expected press sprite");
        };
        assert!((center[0] - 51.34443).abs() < 0.0001);
        assert!((center[1] - 7.7626514).abs() < 0.0001);
        assert_eq!(*size, [15.0, 120.0]);
        assert!(matches!(
            source,
            SpriteSource::TextureHandle {
                key,
                handle: 77,
                generation: 9,
            } if key.as_ref() == "press"
        ));
        assert_eq!(*tint, [0.2, 0.4, 0.6, 0.240_000_01]);
        assert_eq!(*uv_rect, [0.1, 0.2, 0.8, 0.9]);
        assert!(*flip_x);
        assert!(!*flip_y);
        assert_eq!(*blend, BlendMode::Alpha);
        assert_eq!(*rot_y_deg, 7.0);
        assert_eq!(*rot_z_deg, -102.0);
    }

    #[test]
    fn receptor_and_hold_geometry_preserve_small_signed_mini_scale() {
        let target = TestSlot::sprite("target");
        let hold = TestSlot::model("hold");
        let pulse = pulse();
        for zoom in [0.0, 0.005, -0.005] {
            let mut request = request(Some(&target), Some(&hold), &pulse);
            request.field_zoom = zoom;
            let mut draws = Vec::new();
            compose_receptor_draws(
                &mut draws,
                &mut ModelMeshCache::default(),
                request,
                || None,
                &texture_source,
            );
            if zoom == 0.0 {
                assert!(draws.is_empty(), "collapsed feedback keeps zero-area culling");
                continue;
            }
            let [FlatDraw::Sprite(receptor), FlatDraw::TexturedMesh(held)] = draws.as_slice() else {
                panic!("one receptor and one retained hold Model expected: {draws:?}")
            };
            assert_eq!(receptor.center, [10.0, 20.0]);
            assert_eq!(receptor.size, [64.0 * zoom.abs(); 2]);
            assert_eq!((receptor.flip_x, receptor.flip_y), (zoom < 0.0, zoom < 0.0));
            let basis = held.local_transform.transform_vector3(deadlib_math::Vec3::new(1.0, 2.0, 3.0));
            let expected = deadlib_math::Vec3::new(zoom, -2.0 * zoom, 3.0 * zoom);
            assert!((basis - expected).abs().max_element() < 0.000001);
        }
    }

    #[test]
    fn zero_size_hold_returns_before_resolving_press() {
        let target = TestSlot::sprite("target");
        let mut hold = TestSlot::sprite("hold");
        hold.draw.zoom[0] = 0.0;
        let pulse = pulse();
        let resolved = Cell::new(0);
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request(Some(&target), Some(&hold), &pulse),
            || {
                resolved.set(resolved.get() + 1);
                None
            },
            &texture_source,
        );

        assert_eq!(resolved.get(), 0);
        assert_eq!(hold.frame_samples.get(), 0);
        assert_eq!(hold.uv_samples.get(), 0);
        assert_eq!(actors.len(), 1);
        assert_sprite(&actors[0], "target", 100, BlendMode::Alpha);
    }

    #[test]
    fn hold_sprite_glow_preserves_tint_geometry_and_cached_source() {
        for model_fallback in [false, true] {
            for glow in [None, Some([0.2, 0.4, 0.6, 0.5]), Some([0.0; 4])] {
                let mut hold = if model_fallback {
                    let mut slot = TestSlot::model("hold-glow");
                    slot.model.as_mut().expect("model").vertices = Arc::from([]);
                    slot.draw.visible = false;
                    slot
                } else {
                    TestSlot::sprite("hold-glow")
                };
                hold.draw.tint = [0.3, 0.5, 0.7, 0.9];
                hold.draw.zoom = [0.5, 0.75, 1.0];
                hold.draw.rot[2] = 7.0;
                hold.draw.blend_add = true;
                hold.def.rotation_deg = 13;
                hold.glow = glow;
                let pulse = pulse();
                let mut request = request(None, Some(&hold), &pulse);
                request.hide_targets = true;
                request.field_zoom = 0.5;
                request.effect_zoom = -2.0;
                request.confusion_rotation_deg = 11.0;
                request.rotation_y_deg = 19.0;
                let source_calls = Cell::new(0);
                let mut draws = Vec::new();

                compose_receptor_draws(
                    &mut draws,
                    &mut ModelMeshCache::default(),
                    request,
                    || None,
                    &|slot| {
                        source_calls.set(source_calls.get() + 1);
                        texture_source(slot)
                    },
                );

                assert_eq!(draws.len(), 1 + usize::from(glow.is_some()));
                assert_eq!(source_calls.get(), 1);
                for (index, draw) in draws.iter().enumerate() {
                    assert_sprite(draw, "hold-glow", 145, BlendMode::Add);
                    let FlatDraw::Sprite(sprite) = draw else {
                        unreachable!()
                    };
                    assert_eq!(sprite.center, [10.0, 20.0]);
                    assert_eq!(sprite.size, [32.0, 48.0]);
                    assert_eq!(sprite.world_z, 0.0);
                    assert_eq!(
                        sprite.tint,
                        if index == 0 {
                            hold.draw.tint
                        } else {
                            glow.unwrap()
                        }
                    );
                    assert_eq!(sprite.glow, [1.0, 1.0, 1.0, 0.0]);
                    assert_eq!(sprite.uv_rect, [0.1, 0.2, 0.8, 0.9]);
                    assert_eq!((sprite.flip_x, sprite.flip_y), (false, false));
                    assert_eq!(sprite.fade, [0.0; 4]);
                    // GhostArrowRow uses the same native receptor X/Y rotation.
                    assert_eq!(sprite.rot_y_deg, 19.0);
                    assert_eq!(sprite.rot_z_deg, -175.0);
                }
            }
        }
    }

    #[test]
    fn hold_model_reuses_geometry_and_preserves_squared_tint() {
        let target = TestSlot::sprite("target");
        let mut hold = TestSlot::model("hold-model");
        hold.draw.tint = [0.5, 0.25, 0.75, 0.8];
        hold.draw.rot = [13.0, 27.0, 31.0];
        hold.draw.zoom = [0.8, 1.2, 0.6];
        hold.draw.pos = [1.0, 2.0, 3.0];
        hold.glow = Some([0.2, 0.4, 0.6, 0.5]);
        let pulse = pulse();
        let mut actors = Vec::new();
        let mut cache = ModelMeshCache::default();
        cache.begin_hit_stats(true);

        compose_receptor_draws(
            &mut actors,
            &mut cache,
            request(Some(&target), Some(&hold), &pulse),
            || None,
            &texture_source,
        );

        assert_eq!(actors.len(), 3);
        let (FlatDraw::TexturedMesh(diffuse), FlatDraw::TexturedMesh(glow)) =
            (&actors[1], &actors[2])
        else {
            panic!("expected diffuse and glow model actors");
        };
        for (actual, expected) in diffuse.tint.iter().zip([0.25, 0.0625, 0.5625, 0.64]) {
            assert!((actual - expected).abs() <= 1e-6);
        }
        for (actual, expected) in glow.tint.iter().zip([0.1, 0.1, 0.45, 0.4]) {
            assert!((actual - expected).abs() <= 1e-6);
        }
        assert_eq!(
            glow.local_transform.to_cols_array().map(f32::to_bits),
            diffuse.local_transform.to_cols_array().map(f32::to_bits)
        );
        assert_eq!(glow.offset, diffuse.offset);
        assert_eq!(glow.world_z.to_bits(), diffuse.world_z.to_bits());
        assert_eq!(glow.uv_scale, diffuse.uv_scale);
        assert_eq!(glow.uv_offset, diffuse.uv_offset);
        assert_eq!(glow.uv_tex_shift, diffuse.uv_tex_shift);
        assert_eq!(glow.geom_cache_key, diffuse.geom_cache_key);
        assert_eq!(glow.texture, diffuse.texture);
        assert_eq!(glow.blend, diffuse.blend);
        assert_eq!(glow.depth_test, diffuse.depth_test);
        assert_eq!(glow.z, diffuse.z);
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 1,
                misses: 1,
                saturated_misses: 0,
            }
        );
    }

    #[test]
    fn invisible_empty_model_falls_through_to_cached_sprite_source() {
        let target = TestSlot::sprite("target");
        let mut hold = TestSlot::model("hold-fallback");
        hold.model.as_mut().expect("model").vertices = Arc::from([]);
        hold.draw.visible = false;
        let pulse = pulse();
        let mut actors = Vec::new();

        compose_receptor_draws(
            &mut actors,
            &mut ModelMeshCache::default(),
            request(Some(&target), Some(&hold), &pulse),
            || None,
            &texture_source,
        );

        assert_eq!(actors.len(), 2);
        assert_sprite(&actors[1], "hold-fallback", 145, BlendMode::Alpha);
    }
}
