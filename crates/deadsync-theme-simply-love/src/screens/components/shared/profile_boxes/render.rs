use super::*;

#[inline(always)]
pub(super) fn box_inner_alpha() -> f32 {
    use deadlib_present::{anim, runtime};
    static STEPS: std::sync::OnceLock<Vec<anim::Step>> = std::sync::OnceLock::new();

    let steps = STEPS.get_or_init(|| {
        vec![
            anim::sleep(FRAME_IN_CROP_DUR),
            anim::linear(OVERLAY_IN_DUR).x(1.0).build(),
        ]
    });

    let mut init = anim::TweenState::default();
    init.x = 0.0;
    const SITE_BASE: u64 = runtime::site_base(file!(), line!(), column!());
    let sid = runtime::site_id(SITE_BASE, 0x5345_4C50_524F_4649_u64); // "SELPROFI"
    runtime::materialize(sid, init, steps).x.clamp(0.0, 1.0)
}

pub(super) fn push_join_prompt(
    out: &mut Vec<Actor>,
    cx: f32,
    cy: f32,
    frame_h: f32,
    border_rgba: [f32; 4],
    inner_alpha: f32,
    time: f32,
    text: std::sync::Arc<str>,
) {
    // ITGmania diffuse_shift: period=1, color1=white, color2=gray.
    // f = sin((t + 0.25) * 2π) / 2 + 0.5
    let t = time.rem_euclid(1.0);
    let f = ((t + 0.25) * std::f32::consts::PI * 2.0)
        .sin()
        .mul_add(0.5, 0.5);
    let shade = 0.5f32.mul_add(f, 0.5);
    let salt = u64::from(cx.to_bits());

    out.push(act!(quad:
        tweensalt(salt):
        align(0.5, 0.5):
        xy(cx, cy):
        zoomto(FRAME_W_JOIN + FRAME_BORDER, frame_h + FRAME_BORDER):
        diffuse(border_rgba[0], border_rgba[1], border_rgba[2], border_rgba[3]):
        cropbottom(1.0):
        smooth(FRAME_IN_CROP_DUR): cropbottom(0.0):
        z(100)
    ));
    out.push(act!(quad:
        tweensalt(salt):
        align(0.5, 0.5):
        xy(cx, cy):
        zoomto(FRAME_W_JOIN, frame_h):
        diffuse(0.0, 0.0, 0.0, 1.0):
        cropbottom(1.0):
        smooth(FRAME_IN_CROP_DUR): cropbottom(0.0):
        z(101)
    ));
    out.push(act!(text:
        align(0.5, 0.5):
        xy(cx, cy):
        font("miso"):
        zoomtoheight(18.0):
        maxwidth(FRAME_W_JOIN - 20.0):
        settext(text):
        diffuse(shade, shade, shade, inner_alpha):
        z(103)
    ));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_scroller_frame(
    out: &mut Vec<Actor>,
    _asset_manager: &dyn AssetView,
    choices: &[Choice],
    selected_index: usize,
    scroll_anim: f32,
    preview_noteskin: Option<&Noteskin>,
    preview_col: usize,
    preview_time: f32,
    preview_beat: f32,
    frame_cx: f32,
    frame_cy: f32,
    frame_y0: f32,
    frame_h: f32,
    color_index: i32,
    inner_alpha: f32,
    border_rgba: [f32; 4],
    col_overlay: [f32; 4],
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    mut model_mesh_cache: Option<&mut ModelMeshCache>,
    retain_static_payloads: bool,
) {
    // Simply Love parity:
    // - Frame bg uses PlayerColor(P1) => SL.Colors[ActiveColorIndex]
    // - Top edge is LightenColor(c) (rgb * 1.25), producing a subtle vertical gradient
    // - Scroller highlight + info pane use semi-transparent black overlays (alpha 0.5)
    let col_frame = color::simply_love_rgba(color_index);
    let col_frame_top = color::lighten_rgba(col_frame);
    let salt = u64::from(frame_cx.to_bits());

    // Frame border.
    out.push(act!(quad:
        tweensalt(salt):
        align(0.5, 0.5):
        xy(frame_cx, frame_cy):
        zoomto(FRAME_W_SCROLLER + FRAME_BORDER, frame_h + FRAME_BORDER):
        diffuse(border_rgba[0], border_rgba[1], border_rgba[2], border_rgba[3]):
        cropbottom(1.0):
        smooth(FRAME_IN_CROP_DUR): cropbottom(0.0):
        z(100)
    ));
    // Base fill.
    out.push(act!(quad:
        tweensalt(salt):
        align(0.5, 0.5):
        xy(frame_cx, frame_cy):
        zoomto(FRAME_W_SCROLLER, frame_h):
        diffuse(col_frame[0], col_frame[1], col_frame[2], col_frame[3]):
        cropbottom(1.0):
        smooth(FRAME_IN_CROP_DUR): cropbottom(0.0):
        z(101)
    ));
    // Top-edge lighten gradient (approx for diffusetopedge()).
    out.push(act!(quad:
        tweensalt(salt):
        align(0.5, 0.5):
        xy(frame_cx, frame_cy):
        zoomto(FRAME_W_SCROLLER, frame_h):
        diffuse(col_frame_top[0], col_frame_top[1], col_frame_top[2], col_frame_top[3]):
        fadebottom(1.0):
        cropbottom(1.0):
        smooth(FRAME_IN_CROP_DUR): cropbottom(0.0):
        z(101)
    ));

    // Info pane background (semi-transparent black overlay).
    let info_x0 = frame_cx + INFO_X0_OFF;
    let info_text_x = INFO_PAD.mul_add(1.25, info_x0);
    let info_max_w = INFO_PAD.mul_add(-2.5, INFO_W);

    out.push(act!(quad:
        tweensalt(salt):
        align(0.0, 0.0):
        xy(info_x0, frame_y0):
        zoomto(INFO_W, frame_h):
        diffuse(0.0, 0.0, 0.0, 0.0):
        sleep(OVERLAY_IN_DELAY):
        linear(OVERLAY_IN_DUR): diffusealpha(col_overlay[3]):
        z(102)
    ));

    // Scroller highlight bar.
    let scroller_cx = frame_cx + SCROLLER_CX_OFF;
    out.push(act!(quad:
        tweensalt(salt):
        align(0.5, 0.5):
        xy(scroller_cx, frame_cy):
        zoomto(SCROLLER_W, ROW_H):
        diffuse(0.0, 0.0, 0.0, 0.0):
        sleep(OVERLAY_IN_DELAY):
        linear(OVERLAY_IN_DUR): diffusealpha(col_overlay[3]):
        z(102)
    ));

    // Scroller rows.
    let scroller_clip = [
        SCROLLER_W.mul_add(-0.5, scroller_cx),
        frame_y0,
        SCROLLER_W,
        frame_h,
    ];
    let rows_half = ROWS_VISIBLE / 2;
    // Render one extra row on each side so a row sliding in during the scroll tween
    // does not pop into existence at the clipped edge.
    for d in -(rows_half + 1)..=(rows_half + 1) {
        let idx_i = selected_index as i32 + d;
        if idx_i < 0 || idx_i >= choices.len() as i32 {
            continue;
        }
        let choice = &choices[idx_i as usize];
        let y = (d as f32 + scroll_anim).mul_add(ROW_H, frame_cy);

        let mut row = act!(text:
            align(0.5, 0.5):
            xy(scroller_cx, y):
            font("miso"):
            maxwidth(SCROLLER_TEXT_PAD_X.mul_add(-2.0, SCROLLER_W)):
            zoom(1.0):
            settext(choice.display_name.clone()):
            diffuse(1.0, 1.0, 1.0, inner_alpha):
            shadowlength(0.5):
            z(103):
            horizalign(center)
        );
        apply_clip_rect_to_actor(&mut row, scroller_clip);
        out.push(row);
    }

    let selected = choices.get(selected_index);
    let selected_is_local =
        selected.is_some_and(|c| matches!(&c.kind, profile_data::ActiveProfile::Local { .. }));

    // Avatar slot (SL-style): show profile.png if present, else heart + text.
    let avatar_dim = INFO_PAD.mul_add(-2.25, INFO_W);
    let avatar_x = info_x0 + AVATAR_X_OFF;
    let avatar_y = frame_cy + AVATAR_Y_OFF;

    if let Some(choice) = selected {
        let is_guest = matches!(&choice.kind, profile_data::ActiveProfile::Guest);
        let show_fallback = is_guest || choice.avatar_key.is_none();
        if show_fallback {
            let bg = deadlib_present::color::rgba_hex(AVATAR_BG_HEX);
            out.push(act!(quad:
                align(0.0, 0.0):
                xy(avatar_x, avatar_y):
                zoomto(avatar_dim, avatar_dim):
                diffuse(bg[0], bg[1], bg[2], bg[3] * inner_alpha):
                z(103)
            ));
            let texture = visual_policy.assets.select_color;
            let zoom = AVATAR_HEART_ZOOM
                * (566.0 / visual_policy.assets.select_color_size[1].max(1) as f32);
            let actor = if retain_static_payloads {
                act!(sprite_static(texture):
                    align(0.0, 0.0):
                    xy(avatar_x + AVATAR_HEART_X, avatar_y + AVATAR_HEART_Y):
                    zoom(zoom):
                    diffuse(1.0, 1.0, 1.0, 0.9 * inner_alpha):
                    z(104)
                )
            } else {
                act!(sprite(texture):
                    align(0.0, 0.0):
                    xy(avatar_x + AVATAR_HEART_X, avatar_y + AVATAR_HEART_Y):
                    zoom(zoom):
                    diffuse(1.0, 1.0, 1.0, 0.9 * inner_alpha):
                    z(104)
                )
            };
            out.push(actor);

            let label = if is_guest {
                tr("SelectProfile", "GuestLabel")
            } else {
                tr("SelectProfile", "NoAvatar")
            };
            out.push(act!(text:
                align(0.5, 0.0):
                xy(avatar_x + avatar_dim * 0.5, avatar_y + AVATAR_TEXT_Y):
                font("miso"):
                maxwidth(avatar_dim - 8.0):
                zoom(AVATAR_LABEL_ZOOM):
                settext(label):
                diffuse(1.0, 1.0, 1.0, 0.9 * inner_alpha):
                z(105):
                horizalign(center)
            ));
        } else if let Some(key) = &choice.avatar_key {
            out.push(act!(sprite(key.clone()):
                align(0.0, 0.0):
                xy(avatar_x, avatar_y):
                zoomto(avatar_dim, avatar_dim):
                diffusealpha(inner_alpha):
                z(104)
            ));
        }
    }

    if selected_is_local {
        out.push(act!(text:
            align(0.0, 0.0):
            xy(info_text_x, frame_cy):
            font("miso"):
            zoom(TOTAL_SONGS_ZOOM):
            maxwidth(info_max_w):
            settext(selected.unwrap().total_songs.clone()):
            diffuse(1.0, 1.0, 1.0, inner_alpha):
            z(103)
        ));
    }

    // Thin white line separating stats from mods (SL-style).
    out.push(act!(quad:
        align(0.0, 0.0):
        xy(INFO_PAD.mul_add(1.25, info_x0), frame_cy + INFO_LINE_Y_OFF):
        zoomto(info_max_w, 1.0):
        diffuse(1.0, 1.0, 1.0, 0.5 * inner_alpha):
        z(103)
    ));

    // NoteSkin + JudgmentGraphic previews (SL-style placement).
    if selected_is_local {
        let selected_mods = selected
            .map(|choice| Arc::clone(&choice.recent_mods))
            .unwrap_or_default();
        let preview_y = frame_cy + PREVIEW_Y_OFF;

        if let Some(ns) = preview_noteskin {
            let note_idx = preview_col * NUM_QUANTIZATIONS + Quantization::Q4th as usize;
            const TARGET_ARROW_PIXEL_SIZE: f32 = 40.0;
            const PREVIEW_SCALE: f32 = 0.4;
            let target_height = TARGET_ARROW_PIXEL_SIZE * PREVIEW_SCALE;
            let ns_x = INFO_W.mul_add(0.13, info_x0);
            let ns_y = preview_y - 10.0;
            let center = [ns_x, ns_y];
            let note_uv_phase = ns.tap_note_uv_phase(preview_time, preview_beat, 0.0);
            if let Some(note_slots) = ns.note_layers.get(note_idx) {
                let primary_h = note_slots
                    .first()
                    .map(|slot| slot.logical_size()[1].max(1.0))
                    .unwrap_or(1.0);
                let note_scale = if primary_h > f32::EPSILON {
                    target_height / primary_h
                } else {
                    PREVIEW_SCALE
                };
                for (layer_idx, note_slot) in note_slots.iter().enumerate() {
                    let draw = note_slot.model_draw_at(preview_time, preview_beat);
                    if !draw.visible {
                        continue;
                    }
                    let frame = note_slot.frame_index_from_phase(note_uv_phase);
                    let uv_elapsed = if note_slot.uv_uses_phase() {
                        note_uv_phase
                    } else {
                        preview_time
                    };
                    let uv = note_slot.uv_for_frame_at(frame, uv_elapsed);
                    let slot_size = note_slot.logical_size();
                    let base_size = [slot_size[0] * note_scale, slot_size[1] * note_scale];
                    let rot_rad = (-note_slot.def.rotation_deg as f32).to_radians();
                    let (sin_r, cos_r) = rot_rad.sin_cos();
                    let ox = draw.pos[0] * note_scale;
                    let oy = draw.pos[1] * note_scale;
                    let layer_center = [
                        center[0] + ox * cos_r - oy * sin_r,
                        center[1] + ox * sin_r + oy * cos_r,
                    ];
                    let size = [
                        base_size[0] * draw.zoom[0].max(0.0),
                        base_size[1] * draw.zoom[1].max(0.0),
                    ];
                    if size[0] <= f32::EPSILON || size[1] <= f32::EPSILON {
                        continue;
                    }
                    let color = [
                        draw.tint[0],
                        draw.tint[1],
                        draw.tint[2],
                        draw.tint[3] * inner_alpha,
                    ];
                    let blend = if draw.blend_add {
                        BlendMode::Add
                    } else {
                        BlendMode::Alpha
                    };
                    let z = 104 + layer_idx as i32;
                    let model_actor = model_mesh_cache.as_deref_mut().map_or_else(
                        || {
                            noteskin_model_actor_from_draw(
                                note_slot,
                                draw,
                                layer_center,
                                size,
                                uv,
                                -note_slot.def.rotation_deg as f32,
                                color,
                                blend,
                                z as i16,
                            )
                        },
                        |cache| {
                            noteskin_model_actor_from_draw_cached(
                                note_slot,
                                draw,
                                layer_center,
                                size,
                                uv,
                                -note_slot.def.rotation_deg as f32,
                                color,
                                blend,
                                z as i16,
                                cache,
                            )
                        },
                    );
                    if let Some(model_actor) = model_actor {
                        out.push(model_actor);
                    } else if draw.blend_add {
                        out.push(act!(sprite(note_slot.texture_key_shared()):
                            align(0.5, 0.5):
                            xy(layer_center[0], layer_center[1]):
                            setsize(size[0], size[1]):
                            rotationz(draw.rot[2] - note_slot.def.rotation_deg as f32):
                            customtexturerect(uv[0], uv[1], uv[2], uv[3]):
                            diffuse(color[0], color[1], color[2], color[3]):
                            blend(add):
                            z(z)
                        ));
                    } else {
                        out.push(act!(sprite(note_slot.texture_key_shared()):
                            align(0.5, 0.5):
                            xy(layer_center[0], layer_center[1]):
                            setsize(size[0], size[1]):
                            rotationz(draw.rot[2] - note_slot.def.rotation_deg as f32):
                            customtexturerect(uv[0], uv[1], uv[2], uv[3]):
                            diffuse(color[0], color[1], color[2], color[3]):
                            blend(normal):
                            z(z)
                        ));
                    }
                }
            } else if let Some(note_slot) = ns.notes.get(note_idx) {
                let frame = note_slot.frame_index_from_phase(note_uv_phase);
                let uv_elapsed = if note_slot.uv_uses_phase() {
                    note_uv_phase
                } else {
                    preview_time
                };
                let uv = note_slot.uv_for_frame_at(frame, uv_elapsed);
                let size = note_slot.logical_size();
                let width = size[0].max(1.0);
                let height = size[1].max(1.0);
                let scale = if height > 0.0 {
                    target_height / height
                } else {
                    PREVIEW_SCALE
                };
                let preview_size = [width * scale, target_height];
                let draw = note_slot.model_draw_at(preview_time, preview_beat);
                let model_actor = model_mesh_cache.map_or_else(
                    || {
                        noteskin_model_actor_from_draw(
                            note_slot,
                            draw,
                            center,
                            preview_size,
                            uv,
                            -note_slot.def.rotation_deg as f32,
                            [1.0, 1.0, 1.0, inner_alpha],
                            BlendMode::Alpha,
                            104,
                        )
                    },
                    |cache| {
                        noteskin_model_actor_from_draw_cached(
                            note_slot,
                            draw,
                            center,
                            preview_size,
                            uv,
                            -note_slot.def.rotation_deg as f32,
                            [1.0, 1.0, 1.0, inner_alpha],
                            BlendMode::Alpha,
                            104,
                            cache,
                        )
                    },
                );
                if let Some(model_actor) = model_actor {
                    out.push(model_actor);
                } else {
                    out.push(act!(sprite(note_slot.texture_key_shared()):
                        align(0.5, 0.5):
                        xy(center[0], center[1]):
                        setsize(preview_size[0], preview_size[1]):
                        rotationz(-note_slot.def.rotation_deg as f32):
                        customtexturerect(uv[0], uv[1], uv[2], uv[3]):
                        diffusealpha(inner_alpha):
                        z(104)
                    ));
                }
            }
        }

        let judgment_texture = selected.and_then(|choice| {
            if retain_static_payloads {
                choice.judgment_texture
            } else {
                deadsync_assets::textures::resolve_texture_choice_key(
                    choice.judgment.texture_key(),
                    deadsync_assets::textures::judgment_texture_choices(),
                )
            }
        });

        if let Some(texture) = judgment_texture {
            let jd_x = INFO_W.mul_add(0.61, info_x0);
            let jd_y = preview_y - 10.0;
            let actor = if retain_static_payloads {
                act!(sprite_static(texture):
                    align(0.5, 0.5):
                    xy(jd_x, jd_y):
                    setstate(0):
                    zoom(0.160):
                    diffusealpha(inner_alpha):
                    z(104)
                )
            } else {
                act!(sprite(texture):
                    align(0.5, 0.5):
                    xy(jd_x, jd_y):
                    setstate(0):
                    zoom(0.160):
                    diffusealpha(inner_alpha):
                    z(104)
                )
            };
            out.push(actor);
        }

        let mut mods_actor = act!(text:
            align(0.0, 0.0):
            xy(info_text_x, frame_cy + MODS_Y_OFF):
            font("miso"):
            zoom(MODS_ZOOM):
            wrapwidthpixels(info_max_w / MODS_ZOOM):
            maxwidth(info_max_w):
            settext(selected_mods):
            diffuse(1.0, 1.0, 1.0, inner_alpha):
            z(103)
        );
        apply_clip_rect_to_actor(&mut mods_actor, [info_x0, frame_y0, INFO_W, frame_h]);
        out.push(mods_actor);
    }
}

pub(super) fn push_box_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let mut model_mesh_cache = state.model_mesh_cache.borrow_mut();
    model_mesh_cache.begin_frame();
    push_box_actors_with_model_cache(
        actors,
        state,
        asset_manager,
        alpha_multiplier,
        visual_policy,
        Some(&mut model_mesh_cache),
        true,
    );
}

pub(super) fn push_box_actors_with_model_cache(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    mut model_mesh_cache: Option<&mut ModelMeshCache>,
    retain_static_payloads: bool,
) {
    if alpha_multiplier <= 0.0 {
        return;
    }
    actors.reserve(96);
    let box_start = actors.len();
    let inner_alpha = box_inner_alpha();
    let exit_t = exit_anim_t(state.exit_anim);
    let exit_zoom = if state.exit_anim {
        exit_zoom(exit_t)
    } else {
        1.0
    };

    let frame_h = FRAME_H;
    let cx = screen_center_x();
    let cy = screen_center_y();

    let frame_y0 = frame_h.mul_add(-0.5, cy);

    // IMPORTANT: Apply shake as a post-transform so the frame's explicit tween salt
    // stays stable and the crop-in tweens do not restart every frame.
    let p1_cx = cx - FRAME_CX_OFF;
    let p2_cx = cx + FRAME_CX_OFF;
    let p1_shake_dx = shake_x(state.p1_shake_t);
    let p2_shake_dx = shake_x(state.p2_shake_t);

    let col_overlay = [0.0, 0.0, 0.0, 0.5];
    let border_rgba = [1.0, 1.0, 1.0, 1.0];
    let preview_col = preview_col(state.noteskin_cache.style);

    let [p1, p2] = state.seats.states();

    // P1: keep both frames alive (visibility via alpha) so tween state doesn't reset.
    {
        let side_start = actors.len();
        let show_scroller = p1 == PickerSeat::Choosing;
        let show_join = !show_scroller;
        let show_selected_name = p1 == PickerSeat::Ready;

        let scroller_start = actors.len();
        push_scroller_frame(
            actors,
            asset_manager,
            &state.choices,
            state.p1_selected_index,
            state.p1_scroll_anim,
            state.p1_preview_noteskin.as_deref(),
            preview_col,
            state.preview_time,
            state.preview_beat,
            p1_cx,
            cy,
            frame_y0,
            frame_h,
            state.active_color_index,
            inner_alpha,
            border_rgba,
            col_overlay,
            visual_policy,
            model_mesh_cache.as_deref_mut(),
            retain_static_payloads,
        );
        for a in &mut actors[scroller_start..] {
            a.mul_alpha(if show_scroller { 1.0 } else { 0.0 });
        }

        let join_start = actors.len();
        let join_text = if retain_static_payloads {
            Arc::clone(if p1 == PickerSeat::Ready {
                &state.waiting_text
            } else {
                &state.join_text
            })
        } else if p1 == PickerSeat::Ready {
            tr("SelectProfile", "WaitingText")
        } else {
            tr("SelectProfile", "JoinText")
        };
        push_join_prompt(
            actors,
            p1_cx,
            cy,
            frame_h,
            border_rgba,
            inner_alpha,
            state.preview_time,
            join_text,
        );
        for a in &mut actors[join_start..] {
            a.mul_alpha(if show_join { 1.0 } else { 0.0 });
        }

        if show_selected_name {
            let name = state.choices.get(state.p1_selected_index).map_or_else(
                || tr("SelectProfile", "GuestLabel"),
                |c| c.display_name.clone(),
            );
            let a = act!(text:
                align(0.5, 0.5):
                xy(p1_cx, cy + SELECTED_NAME_Y_OFF):
                font("miso"):
                zoom(SELECTED_NAME_ZOOM):
                maxwidth(FRAME_W_SCROLLER):
                settext(name):
                diffuse(1.0, 1.0, 1.0, inner_alpha):
                shadowlength(0.5):
                z(106):
                horizalign(center)
            );
            actors.push(a);
        }

        let zoom = exit_zoom * join_pulse_zoom(state.p1_join_pulse_t);
        if (zoom - 1.0).abs() > f32::EPSILON {
            for a in &mut actors[side_start..] {
                apply_zoom_to_actor(a, [p1_cx, cy], zoom);
            }
        }
        if p1_shake_dx != 0.0 {
            for a in &mut actors[side_start..] {
                apply_offset_to_actor(a, p1_shake_dx, 0.0);
            }
        }
    }

    // P2
    {
        let side_start = actors.len();
        let show_scroller = p2 == PickerSeat::Choosing;
        let show_join = !show_scroller;
        let show_selected_name = p2 == PickerSeat::Ready;

        let scroller_start = actors.len();
        push_scroller_frame(
            actors,
            asset_manager,
            &state.choices,
            state.p2_selected_index,
            state.p2_scroll_anim,
            state.p2_preview_noteskin.as_deref(),
            preview_col,
            state.preview_time,
            state.preview_beat,
            p2_cx,
            cy,
            frame_y0,
            frame_h,
            state.active_color_index - 2,
            inner_alpha,
            border_rgba,
            col_overlay,
            visual_policy,
            model_mesh_cache,
            retain_static_payloads,
        );
        for a in &mut actors[scroller_start..] {
            a.mul_alpha(if show_scroller { 1.0 } else { 0.0 });
        }

        let join_start = actors.len();
        let join_text = if retain_static_payloads {
            Arc::clone(if p2 == PickerSeat::Ready {
                &state.waiting_text
            } else {
                &state.join_text
            })
        } else if p2 == PickerSeat::Ready {
            tr("SelectProfile", "WaitingText")
        } else {
            tr("SelectProfile", "JoinText")
        };
        push_join_prompt(
            actors,
            p2_cx,
            cy,
            frame_h,
            border_rgba,
            inner_alpha,
            state.preview_time,
            join_text,
        );
        for a in &mut actors[join_start..] {
            a.mul_alpha(if show_join { 1.0 } else { 0.0 });
        }

        if show_selected_name {
            let name = state.choices.get(state.p2_selected_index).map_or_else(
                || tr("SelectProfile", "GuestLabel"),
                |c| c.display_name.clone(),
            );
            let a = act!(text:
                align(0.5, 0.5):
                xy(p2_cx, cy + SELECTED_NAME_Y_OFF):
                font("miso"):
                zoom(SELECTED_NAME_ZOOM):
                maxwidth(FRAME_W_SCROLLER):
                settext(name):
                diffuse(1.0, 1.0, 1.0, inner_alpha):
                shadowlength(0.5):
                z(106):
                horizalign(center)
            );
            actors.push(a);
        }

        let zoom = exit_zoom * join_pulse_zoom(state.p2_join_pulse_t);
        if (zoom - 1.0).abs() > f32::EPSILON {
            for a in &mut actors[side_start..] {
                apply_zoom_to_actor(a, [p2_cx, cy], zoom);
            }
        }
        if p2_shake_dx != 0.0 {
            for a in &mut actors[side_start..] {
                apply_offset_to_actor(a, p2_shake_dx, 0.0);
            }
        }
    }

    for a in &mut actors[box_start..] {
        a.mul_alpha(alpha_multiplier);
    }
}

pub fn push_box_actors_with_z(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    z_offset: i16,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let start = actors.len();
    actors.reserve(96);
    push_box_actors(
        actors,
        state,
        asset_manager,
        alpha_multiplier,
        visual_policy,
    );
    if z_offset != 0 {
        for actor in &mut actors[start..] {
            apply_z_offset(actor, z_offset);
        }
    }
}

#[cfg(test)]
pub(super) fn get_box_actors_with_z(
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    z_offset: i16,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(96);
    push_box_actors_with_z(
        &mut actors,
        state,
        asset_manager,
        alpha_multiplier,
        z_offset,
        visual_policy,
    );
    actors
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(160);

    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );

    let fg = [1.0, 1.0, 1.0, 1.0];
    let title = tr("ScreenTitles", "SelectProfile");
    actors.push(screen_bar::build(ScreenBarParams {
        title: &title,
        title_placement: ScreenBarTitlePlacement::Left,
        position: ScreenBarPosition::Top,
        transparent: false,
        fg_color: fg,
        left_text: None,
        center_text: None,
        right_text: None,
        left_avatar: None,
        right_avatar: None,
        visual_policy,
    }));

    let press_start = tr("Common", "PressStart");
    let not_present = tr("SelectProfile", "NotPresent");
    let (footer_left, footer_right) = match state.seats.states().map(PickerSeat::joined) {
        [false, false] => (Some(press_start.as_ref()), Some(press_start.as_ref())),
        [true, false] => (None, Some(not_present.as_ref())),
        [false, true] => (Some(not_present.as_ref()), None),
        [true, true] => (None, None),
    };
    let event_mode = tr("Common", "EventMode");
    actors.push(screen_bar::build(ScreenBarParams {
        title: &event_mode,
        title_placement: ScreenBarTitlePlacement::Center,
        position: ScreenBarPosition::Bottom,
        transparent: false,
        fg_color: fg,
        left_text: footer_left,
        center_text: None,
        right_text: footer_right,
        left_avatar: None,
        right_avatar: None,
        visual_policy,
    }));
    push_box_actors(
        actors,
        state,
        asset_manager,
        alpha_multiplier,
        visual_policy,
    );
}

pub fn with_screen_view(
    state: &State,
    alpha: f32,
    draw: impl FnOnce(ProfilePickerScreenView<'_>),
) {
    let seats = state.seats.states();
    let indices = [state.p1_selected_index, state.p2_selected_index];
    let invalid_times = [state.p1_shake_t, state.p2_shake_t];
    let panels = std::array::from_fn(|player| {
        let index = indices[player];
        let choice = state.choices.get(index);
        let names = std::array::from_fn(|row| {
            let offset = row as isize - (PROFILE_PICKER_VISIBLE_ROWS / 2) as isize;
            let neighbor = index.checked_add_signed(offset)?;
            state.choices.get(neighbor).map(|entry| &entry.display_name)
        });
        ProfilePickerPanel {
            joined: seats[player].joined(),
            ready: seats[player] == PickerSeat::Ready,
            names,
            avatar: choice.and_then(|entry| entry.avatar_key.as_ref()),
            songs_played: choice.map(|entry| &entry.total_songs),
            invalid_choice: invalid_times[player] < SHAKE_DUR,
        }
    });
    let title = tr("ScreenTitles", "SelectProfile");
    let exit_alpha = 1.0 - exit_anim_t(state.exit_anim) / EXIT_ANIM_DURATION;
    draw(ProfilePickerScreenView {
        title: &title,
        join_text: &state.join_text,
        waiting_text: &state.waiting_text,
        panels,
        alpha: alpha * exit_alpha,
    });
}

pub fn get_actors(
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(160);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        alpha_multiplier,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

