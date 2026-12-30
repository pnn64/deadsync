use super::*;
use deadlib_present::actors::SizeSpec;
use deadsync_gameplay::{
    GameplayReceptorGlowBehavior, GameplayReceptorGlowState, GameplayTween,
    receptor_glow_press_timers, receptor_glow_release_timers, receptor_glow_visual,
    tick_receptor_glow_timers,
};
use deadsync_noteskin::{
    NoteColorType, ReceptorStepBehavior, ReceptorStepBehaviors, TweenType,
};
use std::sync::Arc;

const CENTER: [f32; 2] = [100.0, 120.0];

fn dance_skin(name: &str) -> Arc<Noteskin> {
    crate::tests::init_paths();
    deadsync_assets::noteskin::load_itg_skin_cached(
        &deadsync_noteskin::Style {
            num_cols: 4,
            num_players: 1,
        },
        name,
    )
    .unwrap()
}

#[test]
fn thin_note_preview_keeps_authored_height_at_field_scale() {
    let mut skin = (*dance_skin("default")).clone();
    let mut slot = deadsync_assets::noteskin::test_model_slot();
    slot.model = None;
    slot.def.size = [64, 20];
    slot.source_size = [64, 20];
    skin.note_layers[0] = Arc::from([slot]);
    let mut actors = Vec::new();
    draw_noteskin_note(
        &mut actors,
        &skin,
        NoteAnimPart::Tap,
        0,
        0.0,
        CENTER,
        25.6,
        1.0,
        10,
        0.0,
        0.0,
    );
    assert_eq!(actors.len(), 1);
    assert!((sprite_height(&actors[0]) - 8.0).abs() < 0.001);
}

#[test]
fn field_receptor_underlay_keeps_alignment_and_stays_out_of_menu_icons() {
    let mut skin = (*dance_skin("default")).clone();
    let mut rail = deadsync_assets::noteskin::test_model_slot();
    rail.model = None;
    rail.def.size = [64, 1];
    rail.source_size = [64, 1];
    rail.model_draw.zoom[1] = 480.0;
    rail.model_draw.vert_align = 1.0;
    rail.model_draw.rot[2] = 180.0;
    skin.receptor_overlays[0] = Arc::from([deadsync_noteskin::runtime::ReceptorOverlay {
        slot: rail,
        reverse: Default::default(),
        before_target: true,
    }]);
    let mut actors = Vec::new();
    draw_receptor(
        &mut actors,
        &skin,
        0,
        CENTER,
        32.0,
        1.0,
        10,
        0.0,
        0.0,
        None,
        None,
    );
    let Actor::Sprite { offset, z, .. } = &actors[0] else {
        panic!("receptor underlay")
    };
    assert_eq!(*z, 8);
    assert!((offset[0] - CENTER[0]).abs() < 0.001);
    assert!((offset[1] - (CENTER[1] + 120.0)).abs() < 0.001);
    assert!((sprite_height(&actors[0]) - 240.0).abs() < 0.001);
    actors.clear();
    draw_receptor_note(&mut actors, &skin, 0, CENTER, 32.0, 1.0, 10, 0.0, 0.0);
    assert!(!actors.is_empty());
    assert!(actors.iter().all(|actor| match actor {
        Actor::Sprite { z, .. } => *z >= 10,
        _ => false,
    }));
}

fn sprite_rotation(actor: &Actor) -> f32 {
    let Actor::Sprite { rot_z_deg, .. } = actor else {
        panic!("noteskin sprite expected, got {actor:?}");
    };
    *rot_z_deg
}

fn sprite_height(actor: &Actor) -> f32 {
    let Actor::Sprite {
        size: [_, SizeSpec::Px(height)],
        scale,
        ..
    } = actor
    else {
        panic!("noteskin sprite expected, got {actor:?}");
    };
    height * scale[1].abs()
}

// Opposite columns face opposite ways and neighbours a quarter turn apart.
fn assert_dance_facings(rotations: [f32; 4]) {
    let turn = |a: f32, b: f32| (a - b).rem_euclid(360.0);
    assert_eq!(turn(rotations[0], rotations[3]), 180.0, "{rotations:?}");
    assert_eq!(turn(rotations[1], rotations[2]), 180.0, "{rotations:?}");
    assert_eq!(
        turn(rotations[0], rotations[1]) % 180.0,
        90.0,
        "{rotations:?}"
    );
}

fn tap(skin: &Noteskin, col: usize, quant: usize, lift: bool) -> Vec<Actor> {
    let mut actors = Vec::new();
    draw_tap(
        &mut actors,
        skin,
        col,
        quant,
        lift,
        CENTER,
        64.0,
        1.0,
        10,
        0.3,
        0.6,
        None,
    );
    actors
}

#[test]
fn taps_draw_every_layer_facing_their_columns() {
    let skin = dance_skin("default");
    let mut rotations = [0.0; 4];
    for (col, rotation) in rotations.iter_mut().enumerate() {
        for lift in [false, true] {
            let part = if lift {
                NoteAnimPart::Lift
            } else {
                NoteAnimPart::Tap
            };
            let actors = tap(&skin, col, 0, lift);
            let slots = preview_note_slots(&skin, part, col * NUM_QUANTIZATIONS);
            assert!(!actors.is_empty(), "col {col} lift {lift}");
            assert_eq!(actors.len(), slots.len(), "col {col} lift {lift}");
        }
        *rotation = sprite_rotation(&tap(&skin, col, 0, false)[0]);
    }
    assert_dance_facings(rotations);
    // A 64-pixel arrow at the field unit keeps its authored size.
    let primary = &preview_note_slots(&skin, NoteAnimPart::Tap, 0)[0];
    let arrow = &tap(&skin, 0, 0, false)[0];
    assert!((sprite_height(arrow) - primary.logical_size()[1]).abs() < 1e-3);
    assert_eq!(
        format!("{:?}", tap(&skin, 9, 0, false)),
        format!("{:?}", tap(&skin, 3, 0, false)),
        "columns clamp to the skin"
    );
}

#[test]
fn tap_quantization_selects_its_strip_and_clamps() {
    let skin = dance_skin("default");
    let uv = |quant| {
        let actors = tap(&skin, 1, quant, false);
        let Actor::Sprite { uv_rect, .. } = &actors[0] else {
            panic!("tap sprite");
        };
        uv_rect.expect("tap samples a texture rect")
    };
    assert_ne!(uv(0), uv(1), "8ths sample their own color strip");
    assert_ne!(uv(1), uv(3), "16ths sample their own color strip");
    assert_eq!(uv(99), uv(NUM_QUANTIZATIONS - 1), "quantization clamps");
}

#[test]
fn quant_note_beats_select_gameplay_denominator_colors() {
    let mut skin = (*dance_skin("default")).clone();
    let mut translate = skin.note_display_metrics.part_texture_translate(NoteAnimPart::Tap);
    translate.note_color_type = NoteColorType::Denominator;
    translate.note_color_count = 8;
    translate.note_color_spacing = [0.0, 0.125];
    translate.addition_offset = [0.0; 2];
    skin.note_display_metrics.set_part_texture_translate(NoteAnimPart::Tap, translate);
    for (quant, beat) in QUANT_NOTE_BEATS.iter().enumerate() {
        // Gameplay colors a Denominator note by min(quant, count - 1).
        assert_eq!(
            skin.part_uv_translation(NoteAnimPart::Tap, *beat, false),
            [0.0, 0.125 * quant.min(7) as f32],
            "quant {quant}"
        );
    }
}

#[test]
fn mines_draw_in_every_column() {
    let skin = dance_skin("default");
    for col in 0..4 {
        let mut actors = Vec::new();
        draw_mine(
            &mut actors,
            &skin,
            col,
            CENTER,
            64.0,
            1.0,
            10,
            0.3,
            0.6,
            None,
        );
        assert!(!actors.is_empty(), "col {col}");
    }
    let mut bare = (*skin).clone();
    bare.mine_layers.clear();
    let mut actors = Vec::new();
    draw_mine(&mut actors, &bare, 0, CENTER, 64.0, 1.0, 10, 0.3, 0.6, None);
    assert!(actors.is_empty(), "a skin without mines draws nothing");
}

fn receptor(skin: &Noteskin, col: usize, press_age: Option<f32>) -> Vec<Actor> {
    let mut actors = Vec::new();
    draw_receptor(
        &mut actors,
        skin,
        col,
        CENTER,
        64.0,
        1.0,
        10,
        0.25,
        0.5,
        press_age,
        None,
    );
    actors
}

#[test]
fn receptors_face_their_columns_and_respond_to_hits() {
    let skin = dance_skin("default");
    let mut rotations = [0.0; 4];
    for (col, rotation) in rotations.iter_mut().enumerate() {
        *rotation = sprite_rotation(&receptor(&skin, col, None)[0]);
    }
    assert_dance_facings(rotations);
    let idle = format!("{:?}", receptor(&skin, 2, None));
    assert_ne!(
        format!("{:?}", receptor(&skin, 2, Some(0.0))),
        idle,
        "a hit presses the receptor"
    );
    assert_eq!(
        format!("{:?}", receptor(&skin, 2, Some(5.0))),
        idle,
        "the press decays back to idle"
    );
    assert_eq!(
        format!("{:?}", receptor(&skin, 2, Some(-1.0))),
        idle,
        "a hit that has not happened yet does not press"
    );
}

#[test]
fn receptor_hit_applies_the_w1_step_zoom() {
    let mut skin = (*dance_skin("default")).clone();
    let identity = ReceptorStepBehavior::identity();
    let w1 = ReceptorStepBehavior {
        duration: 0.11,
        delay: 0.0,
        zoom_start: 0.75,
        zoom_end: 1.0,
        tween: TweenType::Linear,
        interrupts: true,
    };
    skin.receptor_step_behaviors = vec![
        ReceptorStepBehaviors::new(
            ReceptorStepBehavior::default(),
            identity,
            [w1, identity, identity, identity, identity],
        );
        4
    ];
    // Without a press glow layer only the step zoom changes the receptor.
    skin.receptor_glow = vec![None; 4];
    skin.receptor_idle_glow_layers = vec![None; 4];
    let idle = sprite_height(&receptor(&skin, 1, None)[0]);
    let hit = sprite_height(&receptor(&skin, 1, Some(0.0))[0]);
    assert!((hit - idle * 0.75).abs() < 1e-3, "idle {idle}, hit {hit}");
    let settled = sprite_height(&receptor(&skin, 1, Some(0.11))[0]);
    assert!(
        (settled - idle).abs() < 1e-3,
        "idle {idle}, settled {settled}"
    );
}

#[test]
fn receptor_preview_samples_single_layer_press_after_judgment() {
    let mut skin = (*dance_skin("default")).clone();
    let identity = ReceptorStepBehavior::identity();
    let press = ReceptorStepBehavior {
        duration: 5.0 / 60.0,
        delay: 1.0 / 60.0,
        zoom_start: 0.9,
        zoom_end: 1.0,
        tween: TweenType::Linear,
        interrupts: true,
    };
    let step = ReceptorStepBehavior::default();
    skin.receptor_step_behaviors = vec![
        ReceptorStepBehaviors::new(step, identity, [step; 5])
            .with_press_lift(press, identity);
        4
    ];
    for (age, zoom) in [(0.0, 0.9), (1.0 / 60.0, 0.9), (3.0 / 60.0, 0.95), (5.0 / 60.0, 1.0)] {
        let actual = ReceptorPress::after_hit(&skin, 0, age).bop_zoom;
        assert!((actual - zoom).abs() < 1e-6, "{age}: {actual} != {zoom}");
    }
}

#[test]
fn receptor_glow_matches_gameplay_press_and_release() {
    let behaviors = [
        ReceptorGlowBehavior::default(),
        ReceptorGlowBehavior {
            press_duration: 0.05,
            press_alpha_start: 1.0,
            press_alpha_end: 0.6,
            press_zoom_start: 1.2,
            press_zoom_end: 1.0,
            tween: TweenType::Linear,
            ..ReceptorGlowBehavior::default()
        },
        ReceptorGlowBehavior {
            press_duration: 0.25,
            press_alpha_start: 1.0,
            press_alpha_end: 0.5,
            lift_interrupts_press: false,
            duration: 0.15,
            tween: TweenType::Linear,
            ..ReceptorGlowBehavior::default()
        },
        ReceptorGlowBehavior {
            press_duration: 0.2,
            press_alpha_start: 0.4,
            press_alpha_end: 1.0,
            lift_finishes_press: true,
            lift_zoom_start: Some(1.5),
            duration: 0.0,
            tween: TweenType::Linear,
            ..ReceptorGlowBehavior::default()
        },
    ];
    let tween = |tween| match tween {
        TweenType::Linear => GameplayTween::Linear,
        TweenType::Decelerate => GameplayTween::Decelerate,
        other => panic!("untested tween {other:?}"),
    };
    for behavior in behaviors {
        let gameplay = GameplayReceptorGlowBehavior {
            press_duration: behavior.press_duration,
            press_alpha_start: behavior.press_alpha_start,
            press_alpha_end: behavior.press_alpha_end,
            press_zoom_start: behavior.press_zoom_start,
            press_zoom_end: behavior.press_zoom_end,
            press_tween: tween(behavior.press_tween),
            lift_interrupts_press: behavior.lift_interrupts_press,
            lift_finishes_press: behavior.lift_finishes_press,
            lift_alpha_start: behavior.lift_alpha_start,
            lift_zoom_start: behavior.lift_zoom_start,
            duration: behavior.duration,
            alpha_start: behavior.alpha_start,
            alpha_end: behavior.alpha_end,
            zoom_start: behavior.zoom_start,
            zoom_end: behavior.zoom_end,
            tween: tween(behavior.tween),
            blend_add: behavior.blend_add,
        };
        // Step gameplay's timers through a press held for the preview's
        // hold time and its release edge, then compare away from the
        // frame-quantized transitions.
        let dt = 1.0 / 2000.0;
        let mut timers = receptor_glow_press_timers(gameplay);
        for frame in 0..1000 {
            let age = frame as f32 * dt;
            let lane_pressed = age < RECEPTOR_PRESS_HOLD_SECONDS;
            let expected = receptor_glow_visual(
                gameplay,
                GameplayReceptorGlowState {
                    press_timer: timers.press_timer,
                    lift_timer: timers.lift_timer,
                    lift_start_alpha: timers.lift_start_alpha,
                    lift_start_zoom: timers.lift_start_zoom,
                    lane_pressed,
                },
            );
            let actual = receptor_glow_after_hit(behavior, age);
            let next_pressed = age + dt < RECEPTOR_PRESS_HOLD_SECONDS;
            if lane_pressed && !next_pressed {
                timers = receptor_glow_release_timers(gameplay, timers.press_timer);
            }
            timers = tick_receptor_glow_timers(gameplay, timers, next_pressed, dt);
            let lift_at = if behavior.lift_interrupts_press {
                RECEPTOR_PRESS_HOLD_SECONDS
            } else {
                RECEPTOR_PRESS_HOLD_SECONDS.max(behavior.press_duration)
            };
            let lift = if behavior.duration > 0.0 {
                behavior.duration
            } else {
                deadsync_gameplay::RECEPTOR_GLOW_DURATION
            };
            let edges = [
                RECEPTOR_PRESS_HOLD_SECONDS,
                behavior.press_duration,
                lift_at + lift,
            ];
            if edges.iter().any(|edge| (age - edge).abs() < 4.0 * dt) {
                continue;
            }
            match (expected, actual) {
                (None, None) => {}
                (Some(expected), Some(actual)) => {
                    assert!(
                        (expected.0 - actual.0).abs() < 0.02
                            && (expected.1 - actual.1).abs() < 0.02,
                        "{behavior:?} at {age}: gameplay {expected:?}, preview {actual:?}"
                    );
                }
                _ => panic!("{behavior:?} at {age}: gameplay {expected:?}, preview {actual:?}"),
            }
        }
    }
}

#[test]
fn explosions_face_their_columns_and_stop_when_finished() {
    let skin = dance_skin("default");
    let draw = |col, age| {
        let mut actors = Vec::new();
        draw_explosion(&mut actors, &skin, col, CENTER, 64.0, 10, age, 0.5, None);
        actors
    };
    let mut rotations = [0.0; 4];
    for (col, rotation) in rotations.iter_mut().enumerate() {
        let duration = explosion_duration(&skin, col);
        assert!(duration > 0.0, "col {col}");
        let actors = draw(col, 0.0);
        assert!(!actors.is_empty(), "col {col}");
        *rotation = sprite_rotation(&actors[0]);
        assert!(!draw(col, duration * 0.5).is_empty(), "col {col}");
        for age in [duration, duration + 0.5, -0.01, f32::NAN] {
            assert!(draw(col, age).is_empty(), "col {col} age {age}");
        }
    }
    assert_dance_facings(rotations);
}

/// Every piece the field helpers draw, in every column and quantization,
/// pressed and idle, with or without a model cache.
fn field_actors(skin: &Noteskin, mut cache: Option<&mut ModelMeshCache>) -> Vec<Actor> {
    let mut actors = Vec::new();
    for col in 0..4 {
        for quant in 0..NUM_QUANTIZATIONS {
            for lift in [false, true] {
                draw_tap(
                    &mut actors,
                    skin,
                    col,
                    quant,
                    lift,
                    CENTER,
                    32.0,
                    1.0,
                    10,
                    0.3,
                    0.6,
                    cache.as_deref_mut(),
                );
            }
        }
        for (quant, roll, active) in [(0, false, false), (3, true, false), (1, false, true)] {
            draw_hold(
                &mut actors,
                skin,
                col,
                quant,
                roll,
                active,
                CENTER,
                CENTER[1] + 150.0,
                [CENTER[1], CENTER[1] + 400.0],
                32.0,
                1.0,
                10,
                0.3,
                0.6,
                cache.as_deref_mut(),
            );
        }
        draw_mine(
            &mut actors,
            skin,
            col,
            CENTER,
            32.0,
            1.0,
            10,
            0.3,
            0.6,
            cache.as_deref_mut(),
        );
        for press_age in [None, Some(0.0), Some(0.05), Some(0.2)] {
            draw_receptor(
                &mut actors,
                skin,
                col,
                CENTER,
                32.0,
                1.0,
                10,
                0.3,
                0.6,
                press_age,
                cache.as_deref_mut(),
            );
        }
        for age in [0.0, explosion_duration(skin, col) * 0.5] {
            draw_explosion(
                &mut actors,
                skin,
                col,
                CENTER,
                32.0,
                10,
                age,
                0.6,
                cache.as_deref_mut(),
            );
        }
    }
    actors
}

/// The field slots are the whole of what a field samples, so a caller that
/// readies only those never draws a texture it did not load.
#[test]
fn the_field_slots_cover_every_texture_a_field_draws() {
    for name in ["default", "cyber"] {
        let skin = dance_skin(name);
        let mut keys: Vec<Arc<str>> = Vec::new();
        for_each_field_slot(&skin, 4, |slot| {
            keys.push(slot.texture_key_shared());
        });
        let actors = field_actors(&skin, None);
        assert!(!actors.is_empty(), "{name}");
        for actor in &actors {
            let key = match actor {
                Actor::Sprite { source, .. } => source.texture_key(),
                Actor::TexturedMesh { texture, .. } => texture.texture_key(),
                _ => None,
            }
            .unwrap_or_else(|| panic!("{name}: an untextured piece {actor:?}"));
            assert!(
                keys.iter().any(|known| known.as_ref() == key),
                "{name}: '{key}' is drawn but not a field slot's"
            );
        }
        // and only that: top caps, other judgments' explosions and the
        // like are left for gameplay to load.
        let mut all: Vec<Arc<str>> = Vec::new();
        skin.for_each_slot(|slot| all.push(slot.texture_key_shared()));
        for list in [&mut keys, &mut all] {
            list.sort_unstable();
            list.dedup();
        }
        assert!(
            keys.len() < all.len(),
            "{name}: {} of {}",
            keys.len(),
            all.len()
        );
    }
}

/// A hold's body is tiles of its texture's own height at the field's zoom,
/// counted from the tail: whole ones end on it, and the head's is a part
/// one cut from the texture's top. Clipped short of the tail, the last
/// tile keeps its place in the pattern; the cap hangs under the tail only
/// while the tail is in bounds.
#[test]
fn a_hold_body_is_tiled_from_its_tail() {
    let skin = dance_skin("default");
    let visuals = skin.hold_visuals_for_col(0, false);
    let body = visuals.body_inactive.as_ref().expect("a body");
    let cap = visuals.bottomcap_inactive.as_ref().expect("a cap");
    let (body_key, cap_key) = (body.texture_key_shared(), cap.texture_key_shared());
    assert_ne!(body_key, cap_key);
    let tile = body.source_size()[1] as f32 * 0.5;
    let cap_h = cap.source_size()[1] as f32 * 0.5;
    let phase = skin.part_uv_phase(NoteAnimPart::HoldBody, 0.0, 0.0, 0.0);
    let [_, top, _, bottom] = body.uv_for_note_at(
        body.frame_index_from_phase(phase),
        0.0,
        skin.part_uv_translation(NoteAnimPart::HoldBody, 0.0, false),
    );
    let v = |at: f32| (bottom - top).mul_add(at, top);
    // (top, bottom, v0, v1) of each piece drawn from `key`, top down
    let pieces = |head: f32, tail: f32, bounds: [f32; 2], key: &str| {
        let mut actors = Vec::new();
        draw_hold(
            &mut actors,
            &skin,
            0,
            0,
            false,
            false,
            [50.0, head],
            tail,
            bounds,
            32.0,
            1.0,
            10,
            0.0,
            0.0,
            None,
        );
        let mut pieces: Vec<[f32; 4]> = actors
            .iter()
            .filter_map(|actor| match actor {
                Actor::Sprite {
                    offset,
                    size: [_, SizeSpec::Px(height)],
                    source,
                    uv_rect: Some(uv),
                    ..
                } if source.texture_key() == Some(key) => Some([
                    offset[1] - height * 0.5,
                    offset[1] + height * 0.5,
                    uv[1],
                    uv[3],
                ]),
                _ => None,
            })
            .collect();
        pieces.sort_by(|a, b| a[0].total_cmp(&b[0]));
        pieces
    };
    #[track_caller]
    fn close(actual: &[[f32; 4]], expected: &[[f32; 4]]) {
        assert_eq!(actual.len(), expected.len(), "{actual:?} vs {expected:?}");
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                a.iter().zip(e).all(|(a, e)| (a - e).abs() < 1e-3),
                "{actual:?} vs {expected:?}"
            );
        }
    }

    let (head, tail) = (100.0, tile.mul_add(2.5, 100.0));
    let open = [0.0, 1000.0];
    close(
        &pieces(head, tail, open, &body_key),
        &[
            [head, tile.mul_add(0.5, head), v(0.5), v(1.0)],
            [
                tile.mul_add(0.5, head),
                tile.mul_add(1.5, head),
                v(0.0),
                v(1.0),
            ],
            [tile.mul_add(1.5, head), tail, v(0.0), v(1.0)],
        ],
    );
    let caps = pieces(head, tail, open, &cap_key);
    assert_eq!(caps.len(), 1);
    assert!((caps[0][0] - tail).abs() < 1e-3 && (caps[0][1] - (tail + cap_h)).abs() < 1e-3);

    let clipped = [tile.mul_add(0.25, head), tile.mul_add(2.0, head)];
    close(
        &pieces(head, tail, clipped, &body_key),
        &[
            [clipped[0], tile.mul_add(0.5, head), v(0.75), v(1.0)],
            [
                tile.mul_add(0.5, head),
                tile.mul_add(1.5, head),
                v(0.0),
                v(1.0),
            ],
            [tile.mul_add(1.5, head), clipped[1], v(0.0), v(0.5)],
        ],
    );
    assert!(pieces(head, tail, clipped, &cap_key).is_empty());
}

/// A model cache changes how geometry is kept, never what is drawn: the
/// same actors as building it per draw, with one shared buffer per slot
/// under a stable key.
#[test]
fn a_model_cache_shares_geometry_without_changing_the_picture() {
    let skin = dance_skin("cyber");
    let mut cache = ModelMeshCache::default();
    let cached = field_actors(&skin, Some(&mut cache));
    let again = field_actors(&skin, Some(&mut cache));
    let built = field_actors(&skin, None);
    assert_eq!(cached.len(), built.len());
    assert_eq!(again.len(), built.len());
    let keyless = |actor: &Actor| {
        let mut actor = actor.clone();
        if let Actor::TexturedMesh { geom_cache_key, .. } = &mut actor {
            *geom_cache_key = deadlib_render_core::INVALID_TMESH_CACHE_KEY;
        }
        format!("{actor:?}")
    };
    let mut meshes = 0;
    for ((cached, again), built) in cached.iter().zip(&again).zip(&built) {
        assert_eq!(keyless(cached), keyless(built));
        if let (
            Actor::TexturedMesh {
                vertices,
                geom_cache_key,
                ..
            },
            Actor::TexturedMesh {
                vertices: next,
                geom_cache_key: next_key,
                ..
            },
        ) = (cached, again)
        {
            meshes += 1;
            assert!(Arc::ptr_eq(vertices, next), "built once, then shared");
            assert_eq!(geom_cache_key, next_key);
            assert_ne!(
                *geom_cache_key,
                deadlib_render_core::INVALID_TMESH_CACHE_KEY
            );
        }
    }
    assert!(meshes > 0, "cyber draws its notes as models");
}
