use deadsync_assets::song_lua::MEDIA_PROBES;
use super::*;

mod native_vertex_colors {
    include!("native_vertex_colors.rs");
}
mod manual_color_inheritance {
    include!("manual_color_inheritance.rs");
}
mod manual_target_space {
    include!("manual_target_space.rs");
}
use deadlib_assets::AssetView;
use deadlib_render_core::BackendType;
use deadsync_assets::noteskin::SpriteSlot;
use deadsync_assets::song_lua::{
    CompiledSongLua, SongLuaOverlayActor, SongLuaOverlayKind, compile_song_lua,
    compile_song_lua_layers,
};
use deadsync_chart::ChartData;
use deadsync_gameplay::{GameplayConfig, GameplaySession, GameplayViewport};
use deadsync_profile as profile_data;
use deadsync_rules::{scroll::ScrollSpeedSetting, timing::TimingData};
type GameplayCoreState =
    super::GameplayCoreState<deadsync_profile_gameplay::GameplayProfile, SpriteSlot>;
type AssetManager = deadlib_assets::AssetManager<()>;

use deadlib_present::actors::{ActorResourceArena, RetainedActorFrame};
use deadlib_present::compose::ComposeScratch;
use deadlib_present::space::current_window_px;

use deadlib_present::actors::TextAttribute;

use deadlib_present::compose::{
    NullTextureContext,
    build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources,
};

use deadlib_present::dsl::TextBuilder;

use deadlib_render_core::frame_compare::compare_render_frames_semantic;

use deadsync_song_lua::{SongLuaOverlayStateDelta, SongLuaOverlayUpdateTarget};

fn manual_player_frame(screen_offset: [f32; 2], ordered: bool) -> deadlib_render_core::RenderFrame {
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let overlays: Vec<SongLuaOverlayActor> = vec![SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorFrame,
        name: Some("caller".into()),
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    }];
    let frames = Arc::from([SongLuaDrawFrame {
        second: 0.0,
        immediate: false,
        owners: vec![0],
        owner_ends: vec![3],
        ops: [100.0, if ordered { 105.0 } else { 300.0 }, 500.0]
            .map(|x| SongLuaDrawOp::Draw {
                source: SongLuaDrawSource::Player(0),
                state: SongLuaOverlayState {
                    x,
                    y: 240.0,
                    diffuse: [1.0, 1.0, 1.0, if x == 500.0 { 0.0 } else { 1.0 }],
                    ..Default::default()
                },
                parents: Arc::from([
                    SongLuaOverlayState {
                        x: screen_offset[0],
                        y: screen_offset[1],
                        ..Default::default()
                    },
                    SongLuaOverlayState {
                        x: 10.0,
                        y: 20.0,
                        ..Default::default()
                    },
                ]),
                camera: None,
                inherited_diffuse: [1.0; 4],
                inherited_glow: [0.0; 4],
                vertices: None,
            })
            .to_vec()
            .into(),
    }]);
    let mut scratch = SongLuaManualScratch::with_frames(&overlays, frames);
    let quad = |size: f32, color: [f32; 4], z: i16| Actor::Frame {
        align: [0.0; 2],
        offset: [320.0 - size * 0.5, 240.0 - size * 0.5],
        size: [SizeSpec::Px(size); 2],
        children: Vec::new(),
        background: Some(deadlib_present::actors::Background::Color(color)),
        z,
    };
    let hud = if ordered {
        vec![
            quad(24.0, [1.0, 0.0, 0.0, 1.0], 90),
            quad(8.0, [0.0, 0.0, 1.0, 1.0], 200),
        ]
    } else {
        vec![quad(10.0, [1.0; 4], 90)]
    };
    let field = ordered.then(|| [Arc::from([quad(16.0, [0.0, 1.0, 0.0, 1.0], 140)])]);
    let mut source_scratch = SongLuaProxyActorScratch::new(1);
    let raw = capture_manual_player(
        field,
        &hud,
        1,
        [320.0, 240.0],
        NotefieldCameraCache::default(),
        &mut source_scratch.banks[0].players[0],
    );
    let sources = SongLuaScreenProxySources {
        manual_players: [Some(&raw), None],
        ..Default::default()
    };
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut actors = Vec::new();
    song_lua_draw_owner(
        &mut actors,
        &mut Vec::new(),
        &overlays,
        &[Default::default()],
        &topology,
        &mut scratch,
        0,
        0,
        &sources,
        &AssetManager::new(),
        [640.0, 480.0],
        [0.0; 2],
        0.0,
        0,
    );
    deadlib_present::compose::build_passes(
        std::iter::once(ActorSegment::new(&actors).with_offset(screen_offset)),
        &[],
        [0.0; 4],
        &metrics,
        &font::FontMap::default(),
        0.0,
        &mut TextLayoutCache::default(),
        &mut ComposeScratch::default(),
        &CaptureTextureContext,
        None,
    )
}

#[test]
fn manual_player_draws_keep_recorded_poses() {
    for offset in [[0.0; 2], [31.0, -9.0]] {
        let frame = manual_player_frame(offset, false);
        assert_eq!(frame.sprite_instances.len(), 2);
        for (op, expected) in frame.ops.iter().zip([110.0, 310.0]) {
            let deadlib_render_core::DrawOp::Sprite(run) = op else {
                panic!("quad remains a sprite");
            };
            let instance = &frame.sprite_instances[run.instance_start as usize];
            let position = frame.cameras[run.camera as usize]
                * Vector4::new(
                    instance.center[0],
                    instance.center[1],
                    instance.center[2],
                    1.0,
                );
            let x = (position.x / position.w + 1.0) * 320.0;
            let y = (1.0 - position.y / position.w) * 240.0;
            assert!((x - expected - offset[0]).abs() < 0.001);
            assert!((y - 260.0 - offset[1]).abs() < 0.001);
        }
    }
}

#[cfg(all(
    target_os = "windows",
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]
#[test]
#[ignore = "requires a local Vulkan device and window"]
fn manual_player_draws_keep_recorded_pixels() {
    deadlib_present::space::set_current_window_px(640, 480);
    let event_loop = deadlib_window::event_loop::EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap();
    #[allow(deprecated)]
    let window = Arc::new(
        event_loop
            .create_window(
                deadlib_window::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(deadlib_window::dpi::PhysicalSize::new(640, 480)),
            )
            .unwrap(),
    );
    let mut backend = deadlib_render::create_backend(
        BackendType::preferred_vulkan(),
        window,
        deadlib_present::space::Metrics::centered(640.0, 480.0).projection(),
        false,
        deadlib_render_core::PresentModePolicy::Immediate,
        false,
        true,
    )
    .unwrap();
    let mut textures = deadlib_render::TextureHandleMap::default();
    textures.insert(
        1,
        backend
            .create_texture(
                &deadlib_assets::white_texture_image().image,
                Default::default(),
            )
            .unwrap(),
    );
    for offset in [[0.0; 2], [31.0, -9.0]] {
        let frame = manual_player_frame(offset, false);
        backend.request_screenshot();
        backend.draw(&frame, &textures, false).unwrap();
        let image = backend.capture_frame().unwrap();
        let pixel = |x: i32| {
            (
                (x + offset[0] as i32) as u32,
                (260 + offset[1] as i32) as u32,
            )
        };
        for x in [110, 310] {
            let (x, y) = pixel(x);
            assert_eq!(&image.get_pixel(x, y).0[..3], &[255; 3], "draw at {x},{y}");
        }
        for x in [320, 510] {
            let (x, y) = pixel(x);
            assert_eq!(&image.get_pixel(x, y).0[..3], &[0; 3], "no copy at {x},{y}");
        }
        let frame = manual_player_frame(offset, true);
        backend.request_screenshot();
        backend.draw(&frame, &textures, false).unwrap();
        let image = backend.capture_frame().unwrap();
        for x in [115] {
            for (dx, color) in [(10, [255, 0, 0]), (6, [0, 255, 0]), (0, [0, 0, 255])] {
                let (x, y) = pixel(x + dx);
                assert_eq!(
                    &image.get_pixel(x, y).0[..3],
                    &color,
                    "combo below field below judgment at {x},{y}"
                );
            }
        }
        let (x, y) = pixel(110);
        assert_eq!(
            &image.get_pixel(x, y).0[..3],
            &[0, 255, 0],
            "the second field covers the first judgment where copies overlap"
        );
    }
}

#[test]
fn player_segments_keep_underlay_and_native_child_order() {
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let colors = [
        [1.0, 1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    ];
    let quad = |color| Actor::Frame {
        align: [0.0; 2],
        offset: [10.0; 2],
        size: [SizeSpec::Px(10.0); 2],
        children: Vec::new(),
        background: Some(deadlib_present::actors::Background::Color(color)),
        z: 0,
    };
    for captured in [false, true] {
        let mut scratch = FrameScratch::default();
        scratch.notefield_underlay_actors[0].push(quad(colors[0]));
        scratch.notefield_hud_actor_scratch[0].extend([quad(colors[1]), quad(colors[3])]);
        scratch.notefield_actor_scratch[0].push(quad(colors[2]));
        let assembly = if captured {
            let mut source = SongLuaProxyActorScratch::new(1);
            let transform = SongLuaCaptureTransform {
                z_shift: 0,
                tint: [1.0; 4],
                blend: None,
                playfield_center_x: 320.0,
                target_x: 320.0,
                target_y: 240.0,
                rotation_x: 0.0,
                rotation_y: 0.0,
                rotation_z: 0.0,
                skew_x: 0.0,
                skew_y: 0.0,
                zoom_x: 1.0,
                zoom_y: 1.0,
                zoom_z: 1.0,
                target_z: 0.0,
                wrappers: Matrix4::IDENTITY,
                field_camera_parts: None,
            };
            capture_player_source(
                &mut scratch.notefield_actor_scratch[0],
                &mut scratch.notefield_hud_actor_scratch[0],
                1,
                transform,
                &mut source.banks[source.active_bank].players[0][SONG_LUA_PLAYER_PROXY_SOURCE],
            );
            scratch.song_lua_proxy_actor_scratch = Some(source);
            PlayerActorAssembly::Captured
        } else {
            PlayerActorAssembly::DirectZ { z_shift: 0 }
        };
        let segments = GameplayActorSegments {
            insert: 0,
            screen_actor_end: 0,
            direct_proxy_len: 0,
            underlay_visible: true,
            screen_projection: Matrix4::IDENTITY,
            players: [
                Some(PlayerActorSegment {
                    player: 0,
                    assembly,
                    field_camera: None,
                    field_screen_projection: Matrix4::IDENTITY,
                    captured_field_range: None,
                    manual_hud_draw: false,
                    hud_parts: deadsync_notefield::NotefieldHudParts {
                        combo_actors: 1,
                        ..Default::default()
                    },
                }),
                None,
            ],
        };
        let frame = deadlib_present::compose::build_passes(
            segments.segments(&scratch, &[]),
            &[],
            [0.0; 4],
            &metrics,
            &font::FontMap::default(),
            0.0,
            &mut TextLayoutCache::default(),
            &mut ComposeScratch::default(),
            &CaptureTextureContext,
            None,
        );
        let actual: Vec<_> = frame
            .ops
            .iter()
            .flat_map(|op| {
                let deadlib_render_core::DrawOp::Sprite(run) = op else {
                    panic!("marker stays a sprite")
                };
                frame.sprite_instances[run.instance_start as usize
                    ..(run.instance_start + run.instance_count) as usize]
                    .iter()
                    .map(|instance| instance.tint)
            })
            .collect();
        assert_eq!(
            actual, colors,
            "Underlay, combo, field, judgment; captured={captured}"
        );
    }
}

#[test]
fn manual_player_compositor_matches_native_geometry() {
    crate::tests::init_paths();
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    deadlib_present::space::set_current_window_px(640, 480);
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-song-lua-micro/manual-player-native.json"
    )))
    .expect("local native manual-player geometry");
    let native_actors = native["samples"][0]["actors"]
        .as_array()
        .expect("current native manual-player actor capture");
    assert_eq!(native["samples"].as_array().unwrap().len(), 1);
    let song = Arc::new(
        deadsync_simfile::app_runtime::parse_song_for_test(
            &workspace_root().join("tests/fixtures/song_lua/manual-player.ssc"),
            0.0,
        )
        .unwrap(),
    );
    let chart = Arc::new(song.charts[0].clone());
    let charts = [chart.clone(), chart];
    let gameplay_chart = Arc::new(
        crate::tests::load_gameplay_charts(&song, &[0], 0.0)
            .unwrap()
            .remove(0),
    );
    let gameplay_charts = [gameplay_chart.clone(), gameplay_chart];
    let profiles = std::array::from_fn(|_| profile_data::Profile::default());
    let scroll = [ScrollSpeedSetting::XMod(1.0); MAX_PLAYERS];
    let viewport = GameplayViewport::new(640.0, 480.0);
    let session = GameplaySession::default();
    let config = GameplayConfig::default();
    let mut prepared = prepare_fixture(
        &song,
        &charts,
        std::array::from_fn(|p| &gameplay_charts[p].timing),
        &profiles,
        &scroll,
        1.0,
        viewport,
        (640, 480),
        &session,
        &config,
        BackendType::preferred_vulkan(),
    );
    let compiled = prepared.primary.as_mut().expect("manual fixture compiled");
    assert!(!compiled.compiled.player_actors[0].initial_state.visible);
    assert_eq!(
        compiled.compiled.player_actors[0].initial_state.diffuse[3],
        0.0
    );
    assert_eq!(compiled.compiled.player_actors[0].initial_state.zoom, 0.0);
    assert_eq!(compiled.compiled.info.unsupported_perframes, 0);
    assert!(!compiled.compiled.draw_frames.is_empty());
    assert!(
        compiled
            .compiled
            .draw_frames
            .iter()
            .any(|frame| frame.ops.iter().any(|op| {
                matches!(
                    op,
                    SongLuaDrawOp::Draw {
                        source: SongLuaDrawSource::Player(0),
                        ..
                    }
                )
            })),
        "Player source: {:?}",
        compiled.compiled.draw_frames[0].ops
    );
    // The native capture draws the actor tree explicitly at the sample
    // times below. Keep the fixture foreground visible across that window.
    compiled.compiled.foreground_beats = Some(0.0..=2.0);
    let sounds = song_lua_sound_paths(&prepared);
    let mut state: GameplayCoreState = deadsync_gameplay::init_gameplay_runtime(
        song,
        charts,
        gameplay_charts,
        viewport,
        session,
        config,
        deadsync_chart::SyncPref::Default,
        Default::default(),
        Default::default(),
        prepared,
        |_, _, _, _, _| Vec::new(),
        5,
        1.0,
        scroll,
        profiles.map(deadsync_profile_gameplay::GameplayProfile::from),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        [deadsync_gameplay::CourseLifeConfig::Bar; MAX_PLAYERS],
        false,
        [0; MAX_PLAYERS],
    );
    let mut media = SongMedia::new(&state, sounds);
    let assets = AssetManager::new();
    let mut scratch = FrameScratch::new(&state);
    let mut captured_fields =
        std::array::from_fn::<_, 2, _>(|_| SharedActorFrameScratch::with_capacity(3));
    let options = FrameOptions {
        play_style: deadsync_gameplay::GameplayInputPlayStyle::Single,
        player_side: deadsync_gameplay::GameplayInputPlayerSide::P1,
        hide_song_bg: [false; MAX_PLAYERS],
        notefield: ViewOverride::default(),
        hide_gameplay_hud: false,
        keep_notefield_hud: false,
        apply_attacks: true,
        show_song_visuals: true,
        uptime_seconds: 0.0,
    };
    let verify = |ops: &[deadlib_render_core::DrawOp],
                  instances: &[deadlib_render_core::SpriteInstanceRaw],
                  cameras: &[Matrix4],
                  prefix: &str| {
        assert_eq!(
            instances.len(),
            if prefix == "main" { 13 } else { 11 },
            "{prefix} retains Underlay, In and every explicit Player child draw"
        );
        for (index, op) in ops.iter().enumerate() {
            let deadlib_render_core::DrawOp::Sprite(run) = op else {
                panic!("fixture quads stay on the sprite stream");
            };
            assert_eq!(run.instance_count, 1);
            let instance = &instances[run.instance_start as usize];
            assert_eq!(instance.tint, [1.0; 4], "Player diffuse is not inherited");
            let underlay_count = if prefix == "main" { 2 } else { 1 };
            let name = if prefix == "main" && index == 12 {
                "ordinary-stage".to_string()
            } else if index == underlay_count {
                format!("{prefix}-stage")
            } else if index < underlay_count {
                if prefix == "main" && index == 0 {
                    "ordinary-underlay".to_string()
                } else {
                    format!("{prefix}-underlay")
                }
            } else {
                let player_index = index - underlay_count - 1;
                let child = ["hud", "field", "judgment"][player_index % 3];
                format!("{prefix}{}-{child}", player_index / 3)
            };
            let expected = native_actors.iter()
                .find(|actor| actor["name"] == name)
                .expect("native draw for each compositor actor")["draws"][0]["vertices"]
                .as_array().unwrap();
            for [x, y] in [[-0.5, -0.5], [-0.5, 0.5], [0.5, -0.5], [0.5, 0.5]] {
                let clip = cameras[run.camera as usize]
                    * Vector4::new(
                        instance.center[0] + x * instance.size[0],
                        instance.center[1] + y * instance.size[1],
                        instance.center[2],
                        1.0,
                    );
                assert!(
                    expected.iter().any(|vertex| (0..4).all(|axis| {
                        (clip[axis] - vertex["clip"][axis].as_f64().unwrap() as f32).abs() < 0.001
                    })),
                    "{name}: unmatched native clip {clip:?}"
                );
            }
        }
    };
    let mut retained = None;
    for (frame_index, now) in [0.25, 0.5, 1.0, 0.25, 0.5].into_iter().enumerate() {
        state.boundary.total_elapsed_in_screen = 10.0 + now;
        state.set_current_music_time_ns(deadsync_core::song_time::song_time_ns_from_seconds(now));
        media.refresh_foreground(&state);
        let mut actors = Vec::new();
        let segments = compose_frame(
            &mut actors,
            &state,
            &media,
            &mut scratch,
            &assets,
            options,
            |layer, actors, _| {
                if matches!(layer, ScreenLayer::Stage) {
                    let mut sprite = deadlib_present::dsl::SpriteBuilder::solid();
                    sprite.xy(610.0, 450.0);
                    sprite.size(10.0, 4.0);
                    let mut actor = sprite.build(0);
                    if let Actor::Sprite { z, .. } = &mut actor {
                        *z = 2000;
                    }
                    actors.push(actor);
                }
            },
            |request, cameras, field, _, hud, _| {
                assert!(
                    request.capture.player && request.capture.note_field,
                    "capture at {now}: {:?}",
                    request.capture
                );
                assert!(!request.capture.direct_note_field);
                field.clear();
                hud.clear();
                let quad = |position: [f32; 3], size: [f32; 2], layer: i16| {
                    let mut sprite = deadlib_present::dsl::SpriteBuilder::solid();
                    sprite.xy(position[0], position[1]);
                    sprite.size(size[0], size[1]);
                    let mut actor = sprite.build(0);
                    if let Actor::Sprite { world_z, z, .. } = &mut actor {
                        *world_z = position[2];
                        *z = layer;
                    }
                    actor
                };
                hud.push(quad([600.0, 440.0, 0.0], [12.0, 6.0], 85));
                hud.push(quad([300.0, 205.0, 25.0], [14.0, 10.0], 90));
                hud.push(quad([330.0, 220.0, -15.0], [16.0, 8.0], 200));
                let camera = cameras[request.player]
                    .resolve(640.0, 480.0, 320.0, 250.0, 0.4, -0.1, false)
                    .unwrap();
                field.push(Actor::CameraPush { view_proj: camera });
                field.push(quad([350.0, 130.0, 90.0], [18.0, 12.0], 140));
                field.push(Actor::CameraPop);
                let source = captured_fields[frame_index % 2]
                    .refill([0.0; 2], |out| {
                        out.extend(field.iter().cloned());
                    })
                    .unwrap();
                deadsync_notefield::BuiltNotefield {
                    layout_center_x: 320.0,
                    field_camera: Some(camera),
                    field_camera_generation: cameras[request.player].generation(),
                    field_actors: Some([source]),
                    field_draw_range: None,
                    judgment_actors: None,
                    judgment_draw_range: None,
                    combo_actors: None,
                    combo_draw_range: None,
                    hud_parts: deadsync_notefield::NotefieldHudParts {
                        underlay_actors: 1,
                        combo_actors: 1,
                        ..Default::default()
                    },
                }
            },
        );
        let frame = deadlib_present::compose::build_passes(
            segments.segments(&scratch, &actors),
            scratch.render_targets(),
            [0.0; 4],
            &metrics,
            &font::FontMap::default(),
            now,
            &mut TextLayoutCache::default(),
            &mut ComposeScratch::default(),
            &CaptureTextureContext,
            None,
        );
        verify(&frame.ops, &frame.sprite_instances, &frame.cameras, "main");
        assert_eq!(frame.render_targets.len(), 1);
        let target = &frame.render_targets[0];
        assert_eq!(target.viewport, [640, 480]);
        verify(
            &target.ops,
            &target.sprite_instances,
            &target.cameras,
            "capture",
        );
        if frame_index == 0 {
            retained = Some(frame);
        }
    }
    let retained = retained.expect("first composed frame retained across banks and seeks");
    verify(
        &retained.ops,
        &retained.sprite_instances,
        &retained.cameras,
        "main",
    );
    let target = &retained.render_targets[0];
    verify(
        &target.ops,
        &target.sprite_instances,
        &target.cameras,
        "capture",
    );
    for bank in &scratch.song_lua_proxy_actor_scratch.as_ref().unwrap().banks {
        for index in [
            SONG_LUA_MANUAL_COMBO_SOURCE,
            SONG_LUA_MANUAL_FIELD_SOURCE,
            SONG_LUA_MANUAL_JUDGMENT_SOURCE,
        ] {
            let stats = bank.players[0][index].stats();
            assert_eq!(stats.growths, 0, "manual source is pre-sized at song load");
            assert_eq!(
                stats.replacements, 0,
                "old consumers release before source reuse"
            );
        }
    }
    for source in &captured_fields {
        assert_eq!(source.stats().growths, 0);
        assert_eq!(source.stats().replacements, 0);
    }
    for bank in &scratch.song_lua_aft_capture_scratch.manual.banks {
        for slot in bank {
            assert_eq!(slot.capture.stats().growths, 0);
            assert_eq!(slot.capture.stats().replacements, 0);
        }
    }
}

#[test]
fn compiled_custom_draw_skips_native_empty_and_waiting_actors() {
    crate::tests::init_paths();
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("default.lua");
    std::fs::write(&entry, r#"
return Def.ActorFrame {
    OnCommand=function(self)
        local screen = SCREENMAN:GetTopScreen()
        local player = screen:GetChild('PlayerP1')
        player:visible(false)
        self:SetDrawFunction(function(self)
            for _, name in ipairs({'Cancel', 'Out', 'Debug', 'LyricDisplay',
                'OniGameOverP1', 'Header', 'Footer'}) do
                screen:GetChild(name):Draw()
            end
            self:GetChild('Glowing'):Draw()
            player:visible(true):Draw()
            player:visible(false)
        end)
    end,
    Def.Quad { Name='Glowing', InitCommand=function(self) self:diffusealpha(0):glow(1,0,0,1) end },
}
"#).unwrap();
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(dir.path(), "Native draw traversal");
    context.music_length_seconds = 1.0;
    context.song_timing_bpms = vec![(0.0, 120.0)];
    let compiled = compile_song_lua(&entry, &context).expect("bake native draw traversal");
    assert!(compiled.live_scene.is_none(), "compilation releases the Lua VM");
    let glowing = compiled.overlays.iter().position(|actor| actor.name.as_deref() == Some("Glowing")).unwrap();
    assert!(!compiled.draw_frames.is_empty());
    for frame in &compiled.draw_frames {
        assert_eq!(frame.ops.len(), 2, "only glow and player draw: {frame:?}");
        assert!(matches!(&frame.ops.get(0).unwrap(), SongLuaDrawOp::Draw { source: SongLuaDrawSource::Overlay(index), .. } if *index == glowing));
        assert!(matches!(&frame.ops.get(1).unwrap(), SongLuaDrawOp::Draw { source: SongLuaDrawSource::Player(0), .. }));
    }
}

#[test]
fn compiled_manual_amv_draws_keep_frozen_native_samplers() {
    use deadlib_render_core::{
        DrawOp, SamplerDesc, SamplerFilter, SamplerWrap, is_render_target_texture,
        texture_sampler_desc,
    };

    crate::tests::init_paths();
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("default.lua");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255; 4]))
        .save(dir.path().join("ordinary.png")).unwrap();
    std::fs::write(&entry, r#"
local vertices = {
    {{-8,-8,0},{1,1,1,1},{0,0}},
    {{8,-8,0},{1,1,1,1},{1,0}},
    {{0,8,0},{1,1,1,1},{.5,1}},
}
local function draw(self)
    for _, name in ipairs({'AftMesh', 'ImageMesh'}) do
        local mesh = self:GetChild(name)
        mesh:Draw() -- Native defaults: filtering enabled, wrapping disabled.
        mesh:SetTextureFiltering(false):texturewrapping(false):Draw()
        mesh:SetTextureFiltering(false):texturewrapping(true):Draw()
        mesh:SetTextureFiltering(true):texturewrapping(true):Draw()
        -- Later mutation must not change any of the four recorded samplers.
        mesh:SetTextureFiltering(true):texturewrapping(false)
    end
end
return Def.ActorFrame {
    OnCommand=function(self)
        self:GetChild('AftMesh'):SetTexture(self:GetChild('Capture'):GetTexture())
        self:GetChild('ImageMesh'):SetTexture(self:GetChild('Image'):GetTexture())
        self:SetDrawFunction(draw)
        self:Draw() -- One immediate parent draw, then the normal callback.
    end,
    Def.ActorFrameTexture {
        Name='Capture', InitCommand=function(self)
            self:SetWidth(8):SetHeight(8):SetTextureName('manual-sampler'):Create()
        end,
    },
    Def.ActorMultiVertex {
        Name='AftMesh', InitCommand=function(self)
            self:SetDrawState{Mode='DrawMode_Triangles'}:SetVertices(vertices)
        end,
    },
    Def.ActorMultiVertex {
        Name='ImageMesh', InitCommand=function(self)
            self:SetDrawState{Mode='DrawMode_Triangles'}:SetVertices(vertices)
        end,
    },
    Def.Sprite {
        Name='Image', Texture='ordinary.png',
        InitCommand=function(self) self:visible(false) end,
    },
}
"#).unwrap();
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(dir.path(), "Manual AMV samplers");
    context.music_length_seconds = 0.1;
    context.song_timing_bpms = vec![(0.0, 120.0)];
    let compiled = compile_song_lua(&entry, &context).expect("compile authored manual AMV draws");
    assert_eq!(compiled.info.unsupported_perframes, 0);
    let index = |name| compiled.overlays.iter()
        .position(|actor| actor.name.as_deref() == Some(name)).unwrap();
    let meshes = [index("AftMesh"), index("ImageMesh")];
    let states = compiled.overlays.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
    let expected = [(true, false), (false, false), (false, true), (true, true)];
    let mut composer = actor_conformance::WholeSongComposer::new(&compiled.overlays, MEDIA_PROBES.movie_dimensions);
    for immediate in [true, false] {
        let frozen = compiled.draw_frames.iter()
            .find(|frame| frame.immediate == immediate && !frame.ops.is_empty())
            .expect("authored immediate and normal manual draws are both captured");
        assert_eq!(frozen.ops.len(), 8, "immediate={immediate}: {frozen:?}");
        for (ordinal, op) in frozen.ops.iter().enumerate() {
            let SongLuaDrawOp::Draw {
                source: SongLuaDrawSource::Overlay(index), state, vertices, ..
            } = op else { panic!("expected recorded AMV draw: {op:?}") };
            assert_eq!(index, meshes[ordinal / 4]);
            assert_eq!((state.texture_filtering, state.texture_wrapping), expected[ordinal % 4]);
            assert_eq!(vertices.as_ref().expect("frozen AMV vertices").len(), 3);
        }
        let rendered = composer.render_recorded_frame(
            &compiled.overlays, &states, frozen, [640., 480.], frozen.second, frozen.second * 2.,
        );
        assert_eq!(rendered.len(), 8, "immediate={immediate}");
        for (ordinal, (index, frame)) in rendered.iter().enumerate() {
            assert_eq!(*index, meshes[ordinal / 4]);
            let [DrawOp::TexturedMesh(run)] = frame.ops.as_slice() else {
                panic!("expected one manual AMV mesh: {:?}", frame.ops);
            };
            assert_eq!(is_render_target_texture(run.texture_handle), ordinal < 4);
            let (filtering, wrapping) = expected[ordinal % 4];
            assert_eq!(
                texture_sampler_desc(SamplerDesc::default(), run.texture_handle, true, run.sampler),
                SamplerDesc {
                    filter: if filtering { SamplerFilter::Linear } else { SamplerFilter::Nearest },
                    wrap: if wrapping { SamplerWrap::Repeat } else { SamplerWrap::Clamp },
                    mipmaps: false,
                },
                "frozen manual sampler: immediate={immediate}, ordinal={ordinal}, run={run:?}",
            );
        }
    }
}

#[test]
fn manual_rgb_passes_keep_geometry_and_preserve_flags() {
    crate::tests::init_paths();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/song-lua");
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&dir, "Manual RGB");
    context.music_length_seconds = 2.0;
    context.song_timing_bpms = vec![(0.0, 60.0)];
    let compiled = compile_song_lua(&dir.join("manual-rgb.lua"), &context).unwrap();
    assert_eq!(compiled.info.unsupported_perframes, 0);
    let mut overlays = compiled.overlays;
    overlays.push(SongLuaOverlayActor {
        kind: SongLuaOverlayKind::UpdateTracks {
            tracks: Vec::new(),
            draw_frames: compiled.draw_frames.into(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    });
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut scratch = SongLuaAftCaptureScratch::new(&overlays, &topology);
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut mesh = song_lua_projected_mesh_scratch_for(&overlays);
    let states: Vec<_> = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect();
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    deadlib_present::space::set_current_window_px(640, 480);
    let mut actors = Vec::new();
    let mut targets = Vec::new();
    let mut retained = None;
    for seconds in [0.0, 1.0, 1.5, 0.0] {
        actors.clear();
        targets.clear();
        push_song_lua_layer_actors(
            &mut actors,
            &mut targets,
            &overlays,
            &mut order,
            &topology,
            &states,
            &states,
            SongLuaOverlayState::default(),
            None,
            &mut Vec::new(),
            None,
            &SongLuaScreenProxySources::default(),
            None,
            None,
            &AssetManager::new(),
            640.0,
            480.0,
            seconds,
            seconds,
            seconds,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut scratch,
            &mut mesh,
            SONG_LUA_FOREGROUND_DEPTH,
        );
        assert!(
            actors.is_empty(),
            "custom owner replaces regular child drawing"
        );
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].preserve, seconds >= 1.0);
        assert!(targets[0].alpha && targets[0].depth && targets[0].float_color);
        let frame = deadlib_present::compose::build_passes(
            std::iter::once(ActorSegment::new(&actors)),
            &targets,
            [0.0; 4],
            &metrics,
            &font::FontMap::default(),
            seconds,
            &mut TextLayoutCache::default(),
            &mut ComposeScratch::default(),
            &CaptureTextureContext,
            None,
        );
        let target = &frame.render_targets[0];
        assert!(target.float_color);
        assert_eq!((target.width, target.height), (1024, 512));
        assert_eq!(target.viewport, [640, 480]);
        assert_eq!(target.tmesh_instances.len(), 3);
        assert_eq!(
            target.tmesh_geometries.len(),
            if seconds == 0.0 { 1 } else { 2 },
            "RGB submissions share unchanged vertices and keep the blue pass mutation"
        );
        for pass in 0..3 {
            let instance = &target.tmesh_instances[pass];
            let color =
                std::array::from_fn::<_, 4, _>(
                    |axis| if axis == pass || axis == 3 { 1.0 } else { 0.0 },
                );
            assert_eq!(instance.tint, color);
            let position =
                target.cameras[0] * instance.transform() * Vector4::new(0.0, 0.0, 0.0, 1.0);
            let x = (position.x / position.w + 1.0) * 320.0;
            assert!(
                (x - (seconds + 20.0 * pass as f32)).abs() < 0.001,
                "pass {pass}: {x}"
            );
        }
        if seconds == 1.0 {
            retained = Some(frame);
        }
    }
    let retained = retained.expect("retained earlier frame");
    assert_eq!(
        retained.render_targets[0].tmesh_geometries.last().unwrap().vertices[0].pos[1],
        1.0
    );
}

#[test]
fn startup_clock_keeps_native_residual_on_seek() {
    crate::tests::init_paths();
    let song_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/song-lua");
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Fade clock");
    context.screen_width = 854.0;
    context.music_length_seconds = 4.0;
    context.song_timing_bpms = vec![(0.0, 60.0)];
    let entry = song_dir.join("fade-clock.lua");
    let compiled = compile_song_lua_layers(&[entry.as_path()], 0, &context).unwrap();
    let flash = compiled[0]
        .overlays
        .iter()
        .find(|actor| actor.name.as_deref() == Some("Flash"))
        .expect("native flash actor");
    let command_index = flash
        .message_commands
        .iter()
        .position(|command| command.message == "__songlua_actor_startup")
        .expect("startup tween command");
    let blocks = &flash.message_commands[command_index].blocks;
    assert!(blocks.iter().any(|block| block.progress.is_some()));
    let events = [SongLuaOverlayMessageRuntime {
        event_second: 0.0,
        command_index,
    }];
    let mut cache = SongLuaMessageStateCache::default();
    for seconds in (0..=240)
        .map(|frame| frame as f32 / 60.0)
        .chain([1.6, 1.3, 0.0, 1.6, 4.0])
    {
        let current = song_lua_message_state_cached(
            seconds,
            flash.initial_state,
            &flash.message_commands,
            Some(&events),
            &mut cache,
        );
        let uncached =
            deadsync_song_lua::overlay_state_after_blocks(flash.initial_state, blocks, seconds);
        assert_eq!(current, uncached, "cached startup at {seconds}");
        if seconds == 1.6 {
            // Actual Actor::UpdateTweening retains this positive alpha on the
            // last fade frame; the native fixture records one Sprite draw.
            assert_eq!(current.diffuse[3], 5.1259995e-6);
        }
    }
}

#[test]
fn song_lua_queued_bounce_matches_native_playback() {
    crate::tests::init_paths();
    let song_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/song-lua")
        .canonicalize()
        .unwrap();
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-actors/queued-bounce.json"
    )))
    .unwrap();
    let timing = TimingData::from_segments(
        0.0,
        0.0,
        &deadsync_rules::timing::TimingSegments {
            bpms: vec![(0.0, 210.0)],
            ..Default::default()
        },
        &[],
    );
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Queued bounce");
    context.song_display_bpms = [210.0; 2];
    context.song_timing = Some(timing.clone());
    context.music_length_seconds = 22.0 / 7.0;
    let entry = song_dir.join("queued-bounce.lua");
    let compiled = compile_song_lua_layers(&[entry.as_path()], 0, &context).unwrap();
    for layer in compiled {
        for offset in [0.0, 0.25] {
            let tracks = deadsync_song_lua::gameplay::build_song_lua_overlay_update_tracks(
                &layer, &timing, offset,
            );
            let mut overlays = layer.overlays.clone();
            overlays.push(SongLuaOverlayActor {
                kind: SongLuaOverlayKind::UpdateTracks {
                    tracks,
                    draw_frames: Arc::from([]),
                },
                name: None,
                parent_index: None,
                initial_state: SongLuaOverlayState::default(),
                message_commands: Vec::new(),
            });
            let ranges = vec![0..0; overlays.len()];
            let events = vec![Vec::new(); overlays.len()];
            let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
            let (mut caches, mut local, mut composed) = (Vec::new(), Vec::new(), Vec::new());
            let samples = native["samples"].as_array().unwrap();
            assert_eq!(samples.len(), 106);
            // Include a backward seek through the two different first bounces.
            for sample in samples.iter().chain(samples.iter().take(48)) {
                let name = sample["name"].as_str().unwrap();
                let index = overlays
                    .iter()
                    .position(|actor| actor.name.as_deref() == Some(name))
                    .unwrap();
                let second = sample["second"].as_f64().unwrap() as f32;
                song_lua_overlay_state_sets_from_into::<SpriteSlot>(
                    second - offset,
                    &overlays,
                    &events,
                    &[],
                    &ranges,
                    854.0,
                    480.0,
                    &mut order,
                    &mut caches,
                    &mut local,
                    &mut composed,
                    [0.0; 2],
                );
                for (axis, actual) in [local[index].x, local[index].y].into_iter().enumerate() {
                    let expected = sample["position"][axis].as_f64().unwrap() as f32;
                    assert!(
                        (actual - expected).abs() < 0.002,
                        "{name} at {second}, offset {offset}: {actual} vs {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn song_lua_paused_updates_match_native_playback() {
    use deadsync_rules::timing::{DelaySegment, StopSegment, TimingSegments, WarpSegment};
    crate::tests::init_paths();
    let song_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/song-lua")
        .canonicalize()
        .unwrap();
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-actors/paused-updates.json"
    )))
    .unwrap();
    let timing = TimingData::from_segments(
        -0.125,
        0.0,
        &TimingSegments {
            bpms: vec![(0.0, 60.0)],
            stops: vec![StopSegment {
                beat: 2.0,
                duration: 0.4,
            }],
            delays: vec![DelaySegment {
                beat: 4.0,
                duration: 0.3,
            }],
            warps: vec![WarpSegment {
                beat: 6.0,
                length: 1.0,
            }],
            ..Default::default()
        },
        &[],
    );
    let origin = timing.get_time_for_beat_exact(0.0);
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Paused updates");
    context.screen_width = 854.0;
    context.song_display_bpms = [60.0, 60.0];
    context.song_timing = Some(timing.clone());
    context.music_length_seconds = 12.0;
    let entry = song_dir.join("paused-updates.lua");
    // Two layers must retain the sampled clock when global actor indices split.
    let compiled =
        compile_song_lua_layers(&[entry.as_path(), entry.as_path()], 1, &context).unwrap();
    for layer in compiled {
        assert_eq!(
            layer.overlay_update_unit,
            deadsync_song_lua::SongLuaTimeUnit::Second
        );
        for offset in [0.0, 0.25] {
            let tracks = deadsync_song_lua::gameplay::build_song_lua_overlay_update_tracks(
                &layer, &timing, offset,
            );
            let walker = layer
                .overlays
                .iter()
                .position(|actor| actor.name.as_deref() == Some("Walker"))
                .unwrap();
            let pause = tracks
                .iter()
                .find(|track| {
                    track.overlay_index == walker && track.target == SongLuaOverlayUpdateTarget::X
                })
                .unwrap();
            assert!(
                pause
                    .samples
                    .iter()
                    .filter(|sample| (2.0 + origin - offset..2.4 + origin - offset)
                        .contains(&sample.second))
                    .count()
                    > 10
            );
            let mut overlays = layer.overlays.clone();
            overlays.push(SongLuaOverlayActor {
                kind: SongLuaOverlayKind::UpdateTracks {
                    tracks,
                    draw_frames: Arc::from([]),
                },
                name: None,
                parent_index: None,
                initial_state: SongLuaOverlayState::default(),
                message_commands: Vec::new(),
            });
            let ranges = vec![0..0; overlays.len()];
            let events = vec![Vec::new(); overlays.len()];
            let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
            let (mut caches, mut local, mut composed) = (Vec::new(), Vec::new(), Vec::new());
            // Rewind after the last sample to exercise cached cursor recovery.
            let samples = native["samples"].as_array().unwrap();
            for sample in samples.iter().chain(samples.iter().take(12)) {
                let name = sample["name"].as_str().unwrap();
                let index = overlays
                    .iter()
                    .position(|actor| actor.name.as_deref() == Some(name))
                    .unwrap();
                let second = sample["second"].as_f64().unwrap() as f32;
                song_lua_overlay_state_sets_from_into::<SpriteSlot>(
                    second + origin - offset,
                    &overlays,
                    &events,
                    &[],
                    &ranges,
                    854.0,
                    480.0,
                    &mut order,
                    &mut caches,
                    &mut local,
                    &mut composed,
                    [0.0; 2],
                );
                for (axis, actual) in [local[index].x, local[index].y].into_iter().enumerate() {
                    let expected = sample["position"][axis].as_f64().unwrap() as f32;
                    assert!(
                        (actual - expected).abs() < 0.001,
                        "{name} at {second}, offset {offset}: {actual} vs {expected}"
                    );
                }
            }
        }
    }
    for rate in [1.0, 0.5, 1.5] {
        context.song_music_rate = rate;
        let compiled = compile_song_lua(&song_dir.join("paused-transforms.lua"), &context).unwrap();
        let offset = 0.25;
        let (players, unsupported) =
            deadsync_song_lua::gameplay::build_song_lua_ease_windows_for_player(
                &compiled,
                &timing,
                0,
                offset,
                &[],
            );
        assert_eq!(unsupported, 0);
        let columns = deadsync_song_lua::gameplay::build_song_lua_column_offset_windows_for_player(
            &compiled, &timing, 0, offset,
        );
        for second in [2.0, 2.05, 2.2, 2.35] {
            let now = second + origin - offset;
            let player = players
                .iter()
                .filter(|window| window.target == deadsync_gameplay::SongLuaEaseMaskTarget::PlayerX)
                .filter_map(|window| deadsync_gameplay::song_lua_ease_window_value(window, now))
                .next_back()
                .unwrap();
            let (column, splines) = deadsync_gameplay::song_lua_column_transforms(&columns, 4, now);
            let column_y = column[1][0] + splines[0].receptor(2.0)[1];
            assert!(
                (player - (200.0 + second / rate * 10.0)).abs() < 0.001,
                "player at {second}, rate {rate}: {player}"
            );
            assert!(
                (column_y - second / rate * 3.0).abs() < 0.001,
                "column at {second}, rate {rate}: {}",
                column_y
            );
        }
    }
}

#[test]
#[cfg(feature = "test-support")]
fn song_lua_background_fit_and_smooth_match_native_actors() {
    crate::tests::init_paths();
    let song_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/song-lua")
        .canonicalize()
        .unwrap();
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-actors/background-fit-smooth.json"
    )))
    .unwrap();
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Background Fit");
    context.screen_width = 854.0;
    context.song_display_bpms = [60.0, 60.0];
    context.music_length_seconds = 4.0;
    let compiled = compile_song_lua(&song_dir.join("background-fit-smooth.lua"), &context).unwrap();
    let index_for = |name| {
        compiled
            .overlays
            .iter()
            .position(|actor| actor.name.as_deref() == Some(name))
            .unwrap()
    };
    let fit = index_for("Fit");
    let cover = index_for("Cover");
    let seconds = compiled
        .messages
        .iter()
        .map(|message| Some(message.beat))
        .collect::<Vec<_>>();
    let events = deadsync_song_lua::gameplay::build_song_lua_overlay_message_events_with_seconds(
        &compiled, &seconds,
    );
    let timing = TimingData::from_segments(
        0.0,
        0.0,
        &deadsync_rules::timing::TimingSegments {
            bpms: vec![(0.0, 60.0)],
            ..Default::default()
        },
        &[],
    );
    let tracks =
        deadsync_song_lua::gameplay::build_song_lua_overlay_update_tracks(&compiled, &timing, 0.0);
    let command_index = compiled.overlays[cover]
        .message_commands
        .iter()
        .position(|command| command.message == "Fade")
        .unwrap();
    let fade_events = [SongLuaOverlayMessageRuntime {
        event_second: 1.0 / 60.0,
        command_index,
    }];
    let mut command_cache = SongLuaMessageStateCache::default();
    let mut overlays = compiled.overlays.clone();
    overlays.push(SongLuaOverlayActor {
        kind: SongLuaOverlayKind::UpdateTracks {
            tracks,
            draw_frames: Arc::from([]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    });
    let ranges = vec![0..0; overlays.len()];
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut caches = Vec::new();
    let mut local = Vec::new();
    let mut composed = Vec::new();
    // Native scalar Bezier {0, 0, 1, 1}; 2.5s is still inside the fade.
    for (sample, time, alpha) in [
        (0, 0.0, 0.0),
        (1, 91.0 / 60.0, 0.15625),
        (2, 121.0 / 60.0, 0.5),
        (3, 151.0 / 60.0, 0.84375),
        (4, 3.5, 1.0),
        (1, 91.0 / 60.0, 0.15625),
    ] {
        song_lua_overlay_state_sets_from_into::<SpriteSlot>(
            time,
            &overlays,
            &events,
            &[],
            &ranges,
            854.0,
            480.0,
            &mut order,
            &mut caches,
            &mut local,
            &mut composed,
            [0.0; 2],
        );
        let expected = native["samples"][sample]["actors"][3]["current"]["diffuse"][0][3]
            .as_f64()
            .unwrap() as f32;
        assert!((expected - alpha).abs() < 1e-6);
        assert!(
            (local[cover].diffuse[3] - expected).abs() < 1e-6,
            "cached at {time}: {:?}",
            local[cover]
        );
        let uncached = replay_song_lua_message_state(
            time,
            compiled.overlays[cover].initial_state,
            &compiled.overlays[cover].message_commands,
            Some(&fade_events),
        );
        let cached_command = song_lua_message_state_cached(
            time,
            compiled.overlays[cover].initial_state,
            &compiled.overlays[cover].message_commands,
            Some(&fade_events),
            &mut command_cache,
        );
        assert!(
            (cached_command.diffuse[3] - expected).abs() < 1e-6,
            "cached command at {time}"
        );
        assert!(
            (uncached.diffuse[3] - expected).abs() < 1e-6,
            "uncached at {time}"
        );
    }
    // FullScreen may be represented by native size/zoom and alignment rather
    // than a deferred stretch rectangle. Compare its resulting bounds.
    let cover_state = local[cover];
    let [sx, sy] = song_lua_overlay_axis_scale(cover_state);
    let [w, h] = cover_state.size.unwrap_or([1.0; 2]);
    let [w, h] = [w * sx, h * sy];
    let bounds = [cover_state.x - cover_state.halign * w,
        cover_state.y - cover_state.valign * h,
        cover_state.x + (1.0 - cover_state.halign) * w,
        cover_state.y + (1.0 - cover_state.valign) * h];
    for (actual, expected) in bounds.into_iter().zip([0.0, 0.0, 854.0, 480.0]) {
        assert!((actual - expected).abs() < 0.001, "native fullscreen bounds: {bounds:?}");
    }
    use deadsync_song_lua::playback::actor_conformance as actor;
    let state = composed[fit];
    let [sx, sy] = deadsync_song_lua::overlay_state_axis_scale(state);
    let matrix = actor::sprite_matrix(
        [state.x, state.y, state.z],
        [state.rot_x_deg, state.rot_y_deg, state.rot_z_deg],
        [0.0; 3],
        [sx, sy, deadsync_song_lua::overlay_state_z_scale(state)],
        [1.0; 3],
        [64.0, 32.0],
        [state.halign, state.valign],
        [state.skew_x, state.skew_y],
    );
    let vertices = native["samples"][0]["actors"][2]["draws"][0]["vertices"]
        .as_array()
        .unwrap();
    assert_eq!(vertices.len(), 4);
    for point in [[-32.0, -16.0], [32.0, -16.0], [-32.0, 16.0], [32.0, 16.0]] {
        let actual = actor::project_world(matrix, [point[0], point[1], 0.0, 1.0]);
        assert!(
            vertices.iter().any(|vertex| (0..2).all(|axis| (actual[axis]
                - vertex["screen"][axis].as_f64().unwrap() as f32)
                .abs()
                < 1e-4)),
            "actual {actual:?}"
        );
    }
}

#[test]
fn song_lua_deferred_messages_render_each_broadcast_value() {
    crate::tests::init_paths();
    let song_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/song-lua")
        .canonicalize()
        .unwrap();
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Deferred Messages");
    context.song_display_bpms = [60.0, 60.0];
    context.music_length_seconds = 3.0;
    let compiled = compile_song_lua(&song_dir.join("deferred-message.lua"), &context).unwrap();
    let receiver = compiled
        .overlays
        .iter()
        .position(|actor| actor.name.as_deref() == Some("Receiver"))
        .unwrap();
    let target = compiled
        .overlays
        .iter()
        .position(|actor| actor.name.as_deref() == Some("Target"))
        .unwrap();
    let seconds = compiled
        .messages
        .iter()
        .map(|message| Some(message.beat))
        .collect::<Vec<_>>();
    let events = deadsync_song_lua::gameplay::build_song_lua_overlay_message_events_with_seconds(
        &compiled, &seconds,
    );
    let mut tracks = compiled
        .overlay_updates
        .iter()
        .map(
            |track| deadsync_song_lua::SongLuaOverlayRuntimeUpdateTrack {
                overlay_index: track.overlay_index,
                target: track.target,
                samples: track
                    .samples
                    .iter()
                    .map(
                        |sample| deadsync_song_lua::SongLuaOverlayRuntimeUpdateSample {
                            second: sample.time,
                            value: sample.value.clone(),
                        },
                    )
                    .collect(),
            },
        )
        .collect::<Vec<_>>();
    tracks.sort_by_key(|track| track.overlay_index);
    let mut overlays = compiled.overlays;
    overlays.push(SongLuaOverlayActor {
        kind: SongLuaOverlayKind::UpdateTracks {
            tracks,
            draw_frames: Arc::from([]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    });
    let ranges = vec![0..0; overlays.len()];
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut caches = Vec::new();
    let mut local = Vec::new();
    let mut composed = Vec::new();
    // Fixed native writes: .4 at the first broadcast, .8 at the second. The
    // successful late static probe sees .8 and must not replace the first call.
    for (beat, alpha, rotation) in [(0.75, 1.0, 0.0), (1.5, 0.4, 15.0), (2.5, 0.8, 15.0)] {
        song_lua_overlay_state_sets_from_into::<SpriteSlot>(
            beat,
            &overlays,
            &events,
            &[],
            &ranges,
            640.0,
            480.0,
            &mut order,
            &mut caches,
            &mut local,
            &mut composed,
            [0.0; 2],
        );
        assert!(
            (local[receiver].diffuse[3] - alpha).abs() < 1e-6,
            "alpha at {beat}: {:?}",
            local[receiver]
        );
        assert_eq!(
            local[receiver].zoom_x, 1.0,
            "unbroadcast commands must stay idle"
        );
        assert_eq!(local[target].rot_z_deg, rotation);
    }
}

#[test]
fn song_lua_tap_glow_clock_survives_repeated_hits_and_music_rate() {
    let initial = SongLuaOverlayState::default();
    let overlays = vec![SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: initial,
        message_commands: vec![SongLuaOverlayMessageCommand {
            frame_advance: 0.0,
            message: "__songlua_tap_1_3_W1".into(),
            blocks: vec![SongLuaOverlayCommandBlock {
                progress: None,
                queued: false,
                start: 0.0,
                duration: 0.0,
                easing: None,
                opt1: None,
                opt2: None,
                delta: SongLuaOverlayStateDelta {
                    effect_mode: Some(deadlib_present::anim::EffectMode::GlowShift),
                    effect_period: Some(0.05),
                    effect_color1: Some([1.0, 1.0, 1.0, 0.0]),
                    effect_color2: Some([1.0, 1.0, 1.0, 0.5]),
                    ..Default::default()
                },
            }],
        }],
    }];
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut feedback = deadsync_gameplay::GameplayVisualFeedbackState::default();
    for (at, now, music) in [(10.037, 10.0495, 8.0), (10.416, 10.4495, 8.6)] {
        feedback.last_tap_judgments[2] = Some(deadsync_gameplay::ColumnTapJudgment {
            grade: JudgeGrade::Fantastic,
            blue_fantastic: false,
            at_screen_s: at,
        });
        let mut local = vec![initial];
        let mut composed = vec![initial];
        apply_song_lua_taps(
            &feedback,
            4,
            now,
            music,
            &overlays,
            &mut order,
            &mut local,
            &mut composed,
            [854.0, 480.0],
            [0.0; 2],
        );
        let effect = song_lua_proxy_effect(composed[0], music, 0.0, 0);
        assert!(
            (effect.glow[3] - 0.25).abs() < 0.00005,
            "same timer phase across hits and playback rates: {:?}",
            effect.glow
        );
    }
}

#[test]
fn song_lua_tap_commands_follow_player_grade_and_judgment_time() {
    let initial = SongLuaOverlayState {
        diffuse: [1.0, 1.0, 1.0, 0.0],
        ..Default::default()
    };
    let overlays = vec![SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: initial,
        message_commands: vec![SongLuaOverlayMessageCommand {
            frame_advance: 0.0,
            message: "__songlua_tap_2_1_W1".into(),
            blocks: [(0.0, 1.0), (0.5, 0.0)]
                .into_iter()
                .map(|(duration, alpha)| SongLuaOverlayCommandBlock {
                    progress: None,
                    queued: false,
                    start: 0.0,
                    duration,
                    easing: Some("linear".into()),
                    opt1: None,
                    opt2: None,
                    delta: SongLuaOverlayStateDelta {
                        diffuse: Some([1.0, 1.0, 1.0, alpha]),
                        ..Default::default()
                    },
                })
                .collect(),
        }],
    }];
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut feedback = deadsync_gameplay::GameplayVisualFeedbackState::default();
    for (column, grade, at, now, alpha) in [
        (0, JudgeGrade::Fantastic, 1.0, 1.0, 0.0),
        (4, JudgeGrade::Excellent, 1.0, 1.0, 0.0),
        (4, JudgeGrade::Fantastic, 1.0, 0.9, 0.0),
        (4, JudgeGrade::Fantastic, 1.0, 1.0, 1.0),
        (4, JudgeGrade::Fantastic, 1.0, 1.25, 0.5),
        (4, JudgeGrade::Fantastic, 1.0, 1.5, 0.0),
        (4, JudgeGrade::Fantastic, 1.3, 1.3, 1.0),
    ] {
        feedback.last_tap_judgments.fill(None);
        feedback.last_tap_judgments[column] = Some(deadsync_gameplay::ColumnTapJudgment {
            grade,
            blue_fantastic: false,
            at_screen_s: at,
        });
        let mut local = vec![initial];
        let mut composed = vec![initial];
        apply_song_lua_taps(
            &feedback,
            4,
            now,
            now,
            &overlays,
            &mut order,
            &mut local,
            &mut composed,
            [854.0, 480.0],
            [0.0; 2],
        );
        assert_eq!(local[0].diffuse[3], alpha);
        assert_eq!(composed[0].diffuse[3], alpha);
    }
}

#[test]
fn completed_parent_exit_culls_one_sprite_sheet_cell() {
    crate::tests::init_paths();
    let fixture = tempfile::tempdir().unwrap();
    let corpus = fixture.path();
    std::fs::create_dir_all(corpus.join("bg")).unwrap();
    std::fs::create_dir_all(corpus.join("lua")).unwrap();
    std::fs::create_dir_all(corpus.join("cagney")).unwrap();
    image::RgbaImage::new(1152, 1056)
        .save(corpus.join("cagney/idle 4x3.png")).unwrap();
    std::fs::write(corpus.join("bg/default.lua"), "return Def.ActorFrame {}\n").unwrap();
    std::fs::write(corpus.join("lua/default.lua"),
        include_str!("../../../../tests/fixtures/song_lua/parent-exit-cell-culling.lua")).unwrap();
    let entries = [corpus.join("bg/default.lua"), corpus.join("lua/default.lua")];
    let entry_paths = entries.iter().map(std::path::PathBuf::as_path).collect::<Vec<_>>();
    let mut context = deadsync_assets::song_lua::SongLuaCompileContext::new(
        corpus, "Parent exit cell culling".to_owned());
    context.song_timing_bpms = vec![(0.0, 60.0)];
    context.music_length_seconds = 2.1;
    context.screen_width = 854.0;
    context.screen_height = 480.0;
    context.players = std::array::from_fn(|_| deadsync_assets::song_lua::SongLuaPlayerContext {
        enabled: true,
        ..Default::default()
    });
    let compiled_layers = compile_song_lua_layers(&entry_paths, 1, &context)
        .expect("generated background and foreground Lua should compile together");
    let compiled = &compiled_layers[1];
    let idle = compiled
        .overlays
        .iter()
        .position(|actor| {
            matches!(
                &actor.kind,
                SongLuaOverlayKind::Sprite { texture_path, .. }
                    if texture_path.to_string_lossy().replace('\\', "/").contains("/cagney/idle")
            )
        })
        .expect("fixture should contain the sheet sprite");
    let SongLuaOverlayKind::Sprite {
        texture_key: idle_texture_key,
        ..
    } = &compiled.overlays[idle].kind
    else {
        unreachable!("Cagney idle was selected from sprite overlays");
    };
    let idle_texture_key = Arc::clone(idle_texture_key);
    let seconds = compiled
        .messages
        .iter()
        .map(|message| Some(message.beat))
        .collect::<Vec<_>>();
    let events = deadsync_song_lua::gameplay::build_song_lua_overlay_message_events_with_seconds(
        &compiled, &seconds,
    );
    let mut overlays = compiled.overlays.clone();
    let mut tracks = compiled
        .overlay_updates
        .iter()
        .map(
            |track| deadsync_song_lua::SongLuaOverlayRuntimeUpdateTrack {
                overlay_index: track.overlay_index,
                target: track.target,
                samples: track
                    .samples
                    .iter()
                    .map(
                        |sample| deadsync_song_lua::SongLuaOverlayRuntimeUpdateSample {
                            second: sample.time,
                            value: sample.value.clone(),
                        },
                    )
                    .collect(),
            },
        )
        .collect::<Vec<_>>();
    tracks.sort_by_key(|track| track.overlay_index);
    overlays.push(SongLuaOverlayActor {
        kind: SongLuaOverlayKind::UpdateTracks {
            tracks,
            draw_frames: Arc::from([]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    });
    let ranges = vec![0..0; overlays.len()];
    let mut order_cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut caches = Vec::new();
    let mut local = Vec::new();
    let mut composed = Vec::new();
    const AFTER_EXIT_SECOND: u32 = 2;
    for beat in 0..=AFTER_EXIT_SECOND {
        song_lua_overlay_state_sets_from_into::<SpriteSlot>(
            beat as f32,
            &overlays,
            &events,
            &[],
            &ranges,
            854.0,
            480.0,
            &mut order_cache,
            &mut caches,
            &mut local,
            &mut composed,
            [0.0; 2],
        );
    }

    assert!(
        local[idle].visible,
        "ITG keeps the idle sprite locally visible"
    );
    let idle_parent = overlays[idle]
        .parent_index
        .expect("Cagney idle should retain its ActorFrame parent");
    assert!(
        (local[idle].x - 587.0).abs() <= 0.01,
        "sprite-local position must survive the parent exit tween"
    );
    assert!(
        (local[idle_parent].x - 427.0).abs() <= 0.01,
        "parent must retain its completed exit tween"
    );
    assert!(
        (composed[idle].x - 1_014.0).abs() <= 0.01,
        "parent exit pose must persist after its tween"
    );
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(
        idle_texture_key.to_string(),
        deadlib_image::RgbaImage::new(1_152, 1_056),
    );
    assert_eq!(
        song_lua_overlay_sprite_size(
            composed[idle],
            asset_manager
                .texture_context()
                .bind_texture(&idle_texture_key)
                .unwrap()
        ),
        Some([288.0, 352.0]),
        "culling must use one 4x3 sheet cell, not the whole texture"
    );
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let camera_state = topology.camera_state(&composed, idle);
    assert!(camera_state.is_none(), "Cagney must remain in screen space");
    assert!(
        build_song_lua_overlay_actor(
            &overlays[idle],
            composed[idle],
            camera_state,
            &asset_manager,
            0,
            854.0,
            480.0,
            AFTER_EXIT_SECOND as f32,
            AFTER_EXIT_SECOND as f32,
            AFTER_EXIT_SECOND as f32,
        )
        .is_none(),
        "sprite drew after the completed parent tween moved it fully offscreen"
    );
}

fn workspace_root() -> std::path::PathBuf {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if manifest.join("Cargo.lock").is_file() && manifest.join("assets").is_dir() {
        manifest
    } else {
        manifest.join("../..")
    }
}

fn empty_text_attributes() -> Arc<[TextAttribute]> {
    Arc::from([])
}

use deadlib_present::actors::{SizeSpec, TextAlign};

#[test]
fn aft_sprite_nonuniform_scale_keeps_native_scale_before_skew() {
    let state = SongLuaOverlayState { x: 200.0, y: 150.0,
        basezoom_x: 2.0, basezoom_y: 0.5, rot_z_deg: 30.0,
        skew_x: 0.375, skew_y: -0.25, ..SongLuaOverlayState::default() };
    let actors = build_song_lua_aft_sprite_actor(state, render_target_texture_handle(17),
        [64.0,32.0], 0, screen_width(),screen_height(), 0.0,0.0,0.0,None).unwrap();
    let Actor::Sprite { skew, rot_z_deg, .. } = actors[0] else { panic!("AFT sprite") };
    let rotation=Matrix2::from_angle(rot_z_deg.to_radians());
    let scale=Matrix2::from_diagonal(Vector2::new(2.0,0.5));
    let native_skew=Matrix2::from_cols_array(&[1.0,0.0,-0.375,1.0])
        * Matrix2::from_cols_array(&[1.0,0.25,0.0,1.0]);
    let emitted_skew=Matrix2::from_cols_array(&[1.0,0.0,skew[0],1.0])
        * Matrix2::from_cols_array(&[1.0,skew[1],0.0,1.0]);
    for point in [Vector2::new(-32.0,-16.0),Vector2::new(32.0,-16.0),
                  Vector2::new(32.0,16.0),Vector2::new(-32.0,16.0)] {
        let expected=rotation*scale*native_skew*point;
        let actual=rotation*emitted_skew*scale*point;
        assert!((actual-expected).length()<0.0001,"{actual:?} != {expected:?}");
    }
}

#[test]
fn aft_sprite_reflects_song_lua_in_plane_transform_into_world_space() {
    let state = SongLuaOverlayState {
        x: 0.5 * screen_width(),
        y: 0.5 * screen_height(),
        rot_z_deg: 30.0,
        skew_x: 0.375,
        skew_y: -0.25,
        ..SongLuaOverlayState::default()
    };
    let actors = build_song_lua_aft_sprite_actor(
        state,
        render_target_texture_handle(17),
        [screen_width(), screen_height()],
        0,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
        None,
    )
    .expect("visible AFT sprite should render");

    assert!(matches!(
        actors.first(),
        Some(Actor::Sprite {
            rot_z_deg: -30.0,
            skew: [-0.375, 0.25],
            ..
        })
    ));
}

#[test]
fn song_lua_screen_layers_hide_matching_native_hud() {
    assert_eq!(
        hidden_gameplay_hud_layers(false, [false, false], [false; 2]),
        [false, false]
    );
    assert_eq!(
        hidden_gameplay_hud_layers(false, [true, false], [false; 2]),
        [true, false]
    );
    assert_eq!(
        hidden_gameplay_hud_layers(false, [false, true], [false; 2]),
        [false, true]
    );
    assert_eq!(
        hidden_gameplay_hud_layers(true, [false, false], [false; 2]),
        [true, true]
    );
    assert_eq!(
        hidden_gameplay_hud_layers(false, [true, true], [true, true]),
        [false, false],
        "hidden targets must still populate the Underlay/Overlay proxies"
    );
    assert_eq!(
        hidden_gameplay_hud_layers(false, [true, true], [true, false]),
        [false, true]
    );
    assert_eq!(
        hidden_gameplay_hud_layers(true, [true, true], [true, true]),
        [true, true],
        "the explicit HUD override still applies"
    );
}

#[test]
fn song_lua_hidden_judgment_and_combo_remain_capturable() {
    let child = SongLuaCapturedChildActor {
        initial_state: SongLuaOverlayState {
            visible: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut cache = SongLuaMessageStateCache::default();
    for captured in [false, true, false, true] {
        assert_eq!(
            song_lua_child_render(18.0, [18.0, 36.0], &child, &[], &mut cache, captured).1,
            captured
        );
        assert!(
            !child.initial_state.visible,
            "proxy capture must not unhide the original"
        );
    }
}

#[test]
fn song_lua_hud_wrapper_chain_preserves_order_tint_and_capture_visibility() {
    let mut child = SongLuaCapturedChildActor {
        render_frames: vec![crate::SongLuaNoteFieldFrame {
            second: 0.0,
            wrappers: Arc::from([
                SongLuaOverlayState {
                    x: 10.0,
                    y: 20.0,
                    rot_z_deg: 90.0,
                    diffuse: [0.5, 1.0, 0.75, 0.8],
                    ..Default::default()
                },
                SongLuaOverlayState {
                    x: 30.0,
                    ..Default::default()
                },
                SongLuaOverlayState {
                    y: -30.0,
                    zoom_x: 0.5,
                    zoom_y: 0.25,
                    visible: false,
                    diffuse: [1.0, 0.5, 1.0, 0.5],
                    ..Default::default()
                },
            ]),
        }],
        ..Default::default()
    };
    let mut cache = SongLuaMessageStateCache::default();
    for captured in [false, true] {
        let (transform, visible) =
            song_lua_child_render(1.0, [1.0, 2.0], &child, &[], &mut cache, captured);
        assert_eq!(visible, captured);
        let transform = transform.expect("native child chain");
        let point = transform.matrix.transform_point3(Vector3::ZERO);
        assert!((point - Vector3::new(40.0, 50.0, 0.0)).length() < 0.00001);
        assert_eq!(transform.tint, [0.5, 0.5, 0.75, 0.4]);
    }
    Arc::get_mut(&mut child.render_frames[0].wrappers).unwrap()[0].visible = false;
    assert!(
        !song_lua_child_render(1.0, [1.0, 2.0], &child, &[], &mut cache, true).1,
        "ActorProxy bypasses the child's visibility, not its wrapper's Draw gate"
    );
}

fn test_sprite_kind(key: &str) -> SongLuaOverlayKind {
    SongLuaOverlayKind::Sprite {
        texture_path: std::path::PathBuf::from(key),
        texture_key: Arc::from(key),
        states: Arc::from([]),
        textures: Arc::from([]),
    }
}

fn test_sprite_path_kind(path: std::path::PathBuf) -> SongLuaOverlayKind {
    let texture_key = Arc::from(path.to_string_lossy().into_owned());
    SongLuaOverlayKind::Sprite {
        texture_path: path,
        texture_key,
        states: Arc::from([]),
        textures: Arc::from([]),
    }
}

fn test_message_command(delta: SongLuaOverlayStateDelta) -> SongLuaOverlayMessageCommand {
    SongLuaOverlayMessageCommand {
        frame_advance: 0.0,
        message: String::new(),
        blocks: vec![SongLuaOverlayCommandBlock {
            progress: None,
            queued: false,
            start: 0.0,
            duration: 0.75,
            easing: Some("inOutQuad".to_string()),
            opt1: None,
            opt2: None,
            delta,
        }],
    }
}

#[test]
fn song_lua_message_advance_matches_native() {
    crate::tests::init_paths();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut context =
        deadsync_song_lua::SongLuaCompileContext::new(&dir.join("song-lua"), "Phase Update");
    context.screen_width = 854.0;
    context.music_length_seconds = 4.0;
    context.song_display_bpms = [60.0; 2];
    context.song_timing_bpms = vec![(0.0, 60.0)];
    let compiled = compile_song_lua(&dir.join("song-lua/phase-update.lua"), &context).unwrap();
    let native: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join("itgmania-song-lua-micro/phase-update.json")).unwrap(),
    )
    .unwrap();
    let mut checks = 0;
    for (name, id, advance) in [
        ("Before", "def-0002", 0.0),
        ("After", "def-0004", 1.0 / 60.0),
    ] {
        let actor = compiled
            .overlays
            .iter()
            .find(|actor| actor.name.as_deref() == Some(name))
            .unwrap();
        let command_index = actor
            .message_commands
            .iter()
            .position(|command| command.message == "Kick")
            .unwrap();
        assert!((actor.message_commands[command_index].frame_advance - advance).abs() < 1e-7);
        let events = compiled
            .messages
            .iter()
            .filter(|event| event.message == "Kick")
            .map(|event| SongLuaOverlayMessageRuntime {
                event_second: deadsync_song_lua::song_elapsed_seconds_at(event.beat, &context),
                command_index,
            })
            .collect::<Vec<_>>();
        let track = native["projected_vertex_tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|track| track["actor"] == id)
            .unwrap();
        let samples = track["samples"].as_array().unwrap();
        let mut cache = SongLuaMessageStateCache::default();
        for sample in samples.iter().chain(samples.iter().rev()) {
            let time = sample[1].as_f64().unwrap() as f32;
            let expected = ((sample[6][0][0].as_f64().unwrap() + sample[6][1][0].as_f64().unwrap())
                * 0.5) as f32;
            let cached = song_lua_message_state_cached(
                time,
                actor.initial_state,
                &actor.message_commands,
                Some(&events),
                &mut cache,
            );
            let replay = replay_song_lua_message_state(
                time,
                actor.initial_state,
                &actor.message_commands,
                Some(&events),
            );
            for actual in [cached, replay] {
                assert!(
                    (actual.x - expected).abs() < 1e-4,
                    "{name} at {time}: {} vs {expected}",
                    actual.x
                );
                checks += 1;
            }
        }
    }
    assert!(checks >= 20);
}

#[test]
fn song_lua_tween_playback_matches_native() {
    crate::tests::init_paths();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut checks = 0;
    for name in [
        "phase-update",
        "retarget-update",
        "queued-effects",
        "queued-fade",
        "queued-chain",
        "callback-phase",
        "finish-queue",
        "late-texture",
        "spin-update",
    ] {
        let mut context =
            deadsync_song_lua::SongLuaCompileContext::new(&dir.join("song-lua"), name);
        context.screen_width = 854.0;
        context.music_length_seconds = 4.0;
        context.song_display_bpms = [60.0; 2];
        context.song_timing_bpms = vec![(0.0, 60.0)];
        let compiled =
            compile_song_lua(&dir.join(format!("song-lua/{name}.lua")), &context).unwrap();
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(dir.join(format!("itgmania-song-lua-micro/{name}.json"))).unwrap(),
        )
        .unwrap();
        for track in native["projected_vertex_tracks"].as_array().unwrap() {
            let definition = native["actor_definitions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["id"] == track["definition_id"])
                .unwrap();
            let Some(actor_name) = definition["name"].as_str() else {
                continue;
            };
            let Some(index) = compiled
                .overlays
                .iter()
                .position(|a| a.name.as_deref() == Some(actor_name))
            else {
                continue;
            };
            let actor = &compiled.overlays[index];
            let events = compiled
                .messages
                .iter()
                .filter_map(|event| {
                    actor
                        .message_commands
                        .iter()
                        .position(|c| c.message == event.message)
                        .map(|command_index| SongLuaOverlayMessageRuntime {
                            event_second: deadsync_song_lua::song_elapsed_seconds_at(
                                event.beat, &context,
                            ),
                            command_index,
                        })
                })
                .collect::<Vec<_>>();
            let updates = compiled
                .overlay_updates
                .iter()
                .filter(|t| t.overlay_index == index)
                .map(|t| deadsync_song_lua::SongLuaOverlayRuntimeUpdateTrack {
                    overlay_index: index,
                    target: t.target,
                    samples: t
                        .samples
                        .iter()
                        .map(|s| deadsync_song_lua::SongLuaOverlayRuntimeUpdateSample {
                            second: deadsync_song_lua::song_elapsed_seconds_at(s.time, &context),
                            value: s.value.clone(),
                        })
                        .collect(),
                })
                .collect::<Vec<_>>();
            let mut cursors = vec![0; updates.len()];
            let mut cache = SongLuaMessageStateCache::default();
            let samples = track["samples"].as_array().unwrap();
            for sample in samples.iter().chain(samples.iter().rev()) {
                let time = sample[1].as_f64().unwrap() as f32;
                let mut state = song_lua_message_state_cached(
                    time,
                    actor.initial_state,
                    &actor.message_commands,
                    Some(&events),
                    &mut cache,
                );
                apply_song_lua_overlay_runtime_updates_for(
                    time,
                    &updates,
                    0..updates.len(),
                    &mut cursors,
                    &mut state,
                );
                let visible = state.sprite_texture && state.visible && state.diffuse[3] > 0.000_001;
                assert_eq!(
                    visible,
                    sample[2].as_bool().unwrap(),
                    "{name}/{actor_name} at {time}"
                );
                checks += 1;
                if !visible {
                    continue;
                }
                if name == "spin-update" {
                    let rendered = song_lua_proxy_effect(state, time, time, 0);
                    // Quad begins at 1x1; ZoomTo changes its zoom axes.
                    let size = rendered.size.unwrap_or([1.0; 2]);
                    let matrix =
                        Matrix4::from_translation(Vector3::new(rendered.x, rendered.y, rendered.z))
                            * song_lua_overlay_local_transform(
                                [rendered.rot_x_deg, rendered.rot_y_deg, rendered.rot_z_deg],
                                0.0,
                                0.0,
                            )
                            * Matrix4::from_scale(Vector3::new(
                                rendered.zoom_x,
                                rendered.zoom_y,
                                rendered.zoom_z,
                            ));
                    for (corner, [x, y]) in [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
                        .into_iter()
                        .enumerate()
                    {
                        let actual =
                            matrix.transform_point3(Vector3::new(x * size[0], y * size[1], 0.0));
                        for (axis, actual) in [actual.x, actual.y].into_iter().enumerate() {
                            let expected = sample[6][corner][axis].as_f64().unwrap() as f32;
                            assert!(
                                (actual - expected).abs() < 0.002,
                                "{actor_name} at {time}: {actual} vs {expected}, rotation {} (rendered {}), baked {}",
                                state.rot_z_deg,
                                rendered.rot_z_deg,
                                state.spin_baked,
                            );
                            checks += 1;
                        }
                    }
                    assert!((state.diffuse[3] - sample[3].as_f64().unwrap() as f32).abs() < 0.001);
                    if actor_name != "StaticReceiver" {
                        assert!(state.spin_baked);
                    }
                    continue;
                }
                let vertices = sample[6].as_array().unwrap();
                let number =
                    |vertex: usize, axis: usize| vertices[vertex][axis].as_f64().unwrap() as f32;
                let expected = [
                    (number(0, 0) + number(1, 0)) * 0.5,
                    (number(0, 1) + number(2, 1)) * 0.5,
                    number(1, 0) - number(0, 0),
                    number(2, 1) - number(0, 1),
                ];
                let size = state.size.unwrap_or_else(|| {
                    [
                        track["texture_size"][0].as_f64().unwrap() as f32,
                        track["texture_size"][1].as_f64().unwrap() as f32,
                    ]
                });
                let actual = [
                    state.x,
                    state.y,
                    size[0] * state.zoom_x * state.basezoom_x,
                    size[1] * state.zoom_y * state.basezoom_y,
                ];
                for (actual, expected) in actual.into_iter().zip(expected) {
                    assert!(
                        (actual - expected).abs() < 0.001,
                        "{name}/{actor_name} at {time}: {actual} vs {expected}"
                    );
                    checks += 1;
                }
                assert!(
                    (state.diffuse[3] - sample[3].as_f64().unwrap() as f32).abs() < 0.001,
                    "{name}/{actor_name} alpha at {time}"
                );
                if name == "late-texture" {
                    assert!(
                        !actor.initial_state.sprite_texture,
                        "late sprite must remain untextured before its binding"
                    );
                    let mut initial = actor.initial_state;
                    apply_song_lua_overlay_runtime_updates_for(
                        0.19,
                        &updates,
                        0..updates.len(),
                        &mut cursors,
                        &mut initial,
                    );
                    assert!(!initial.sprite_texture, "texture appears before Bind");
                }
            }
        }
    }
    assert!(checks > 500);
}

#[test]
fn song_lua_message_state_cache_matches_replay_across_advances_and_seeks() {
    let commands = vec![
        test_message_command(SongLuaOverlayStateDelta {
            x: Some(100.0),
            draw_order: Some(5),
            ..SongLuaOverlayStateDelta::default()
        }),
        test_message_command(SongLuaOverlayStateDelta {
            y: Some(-40.0),
            z: Some(12.0),
            ..SongLuaOverlayStateDelta::default()
        }),
    ];
    let events = (0..128)
        .map(|index| SongLuaOverlayMessageRuntime {
            event_second: index as f32 * 0.5,
            command_index: index % commands.len(),
        })
        .collect::<Vec<_>>();
    let initial = SongLuaOverlayState {
        x: 7.0,
        y: 11.0,
        ..SongLuaOverlayState::default()
    };
    let mut cache = SongLuaMessageStateCache::default();

    for now in [-1.0, 0.0, 0.125, 1.0, 7.25, 31.75, 63.75, 24.25, 24.5, 63.9] {
        let expected = replay_song_lua_message_state(now, initial, &commands, Some(&events));
        let actual =
            song_lua_message_state_cached(now, initial, &commands, Some(&events), &mut cache);
        assert_eq!(actual, expected, "now={now}");
    }
}

#[test]
fn song_lua_cached_tween_applies_terminal_flags_and_rewinds() {
    let commands = [SongLuaOverlayMessageCommand {
        frame_advance: 0.0,
        message: "show".to_owned(),
        blocks: vec![SongLuaOverlayCommandBlock {
            progress: None,
            queued: false,
            start: 0.0,
            duration: 1.0,
            easing: Some("instant".to_owned()),
            opt1: None,
            opt2: None,
            delta: SongLuaOverlayStateDelta {
                texture_filtering: Some(false),
                depth_test: Some(true),
                ..SongLuaOverlayStateDelta::default()
            },
        }],
    }];
    let events = [SongLuaOverlayMessageRuntime {
        event_second: 1.0,
        command_index: 0,
    }];
    let initial = SongLuaOverlayState::default();
    let mut cache = SongLuaMessageStateCache::default();
    // An instant curve reaches its terminal factor while the block is
    // still active, exercising interpolation rather than completed deltas.
    for (now, filtering, depth) in [
        (0.5, true, false),
        (1.0, false, true),
        (1.5, false, true),
        (2.0, false, true),
        (0.5, true, false),
        (1.25, false, true),
    ] {
        let actual =
            song_lua_message_state_cached(now, initial, &commands, Some(&events), &mut cache);
        assert_eq!(actual.texture_filtering, filtering, "now={now}");
        assert_eq!(actual.depth_test, depth, "now={now}");
    }
}

#[test]
fn song_lua_static_overlay_state_skips_runtime_caches() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Actor,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            x: 123.0,
            y: -45.0,
            diffuse: [0.25, 0.5, 0.75, 0.875],
            draw_order: 17,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let events = vec![Vec::new()];
    let ranges = vec![0..0];
    let mut dynamic_cache = SongLuaMessageStateCache::default();
    let mut static_cache = SongLuaMessageStateCache::default();
    let mut dynamic_cursors = Vec::new();
    let mut static_cursors = Vec::new();

    for now in [-1.0, 0.0, 42.0, 10_000.0] {
        let expected = song_lua_overlay_render_state_dynamic(
            now,
            0,
            &overlay,
            Some(&events[0]),
            &[],
            &ranges,
            &[],
            0..0,
            &mut dynamic_cursors,
            &mut dynamic_cache,
        );
        let actual = song_lua_overlay_render_state_from(
            now,
            0,
            &overlay,
            &events,
            &[],
            &ranges,
            &[],
            0..0,
            &mut static_cursors,
            &mut static_cache,
        );
        assert_eq!(actual, expected, "now={now}");
    }
    assert!(dynamic_cache.initialized);
    assert!(!static_cache.initialized);
}

#[test]
fn song_lua_overlay_update_track_restores_cropped_state() {
    use deadsync_song_lua::{
        SongLuaOverlayRuntimeUpdateSample, SongLuaOverlayRuntimeUpdateTrack,
        SongLuaOverlayUpdateTarget, SongLuaOverlayUpdateValue,
    };
    let tracks = vec![SongLuaOverlayRuntimeUpdateTrack {
        overlay_index: 0,
        target: SongLuaOverlayUpdateTarget::CropTop,
        samples: vec![
            SongLuaOverlayRuntimeUpdateSample {
                second: 0.0,
                value: SongLuaOverlayUpdateValue::F32(0.0),
            },
            SongLuaOverlayRuntimeUpdateSample {
                second: 1.0,
                value: SongLuaOverlayUpdateValue::F32(0.8),
            },
            SongLuaOverlayRuntimeUpdateSample {
                second: 2.0,
                value: SongLuaOverlayUpdateValue::F32(0.0),
            },
        ],
    }];
    let mut cursors = vec![0; tracks.len()];
    let mut active = SongLuaOverlayState::default();
    apply_song_lua_overlay_runtime_updates_for(1.5, &tracks, 0..1, &mut cursors, &mut active);
    assert!((active.croptop - 0.4).abs() <= f32::EPSILON);

    let mut restored = SongLuaOverlayState {
        croptop: 0.9,
        ..SongLuaOverlayState::default()
    };
    apply_song_lua_overlay_runtime_updates_for(
        3.0,
        &tracks,
        0..1,
        &mut cursors,
        &mut restored,
    );
    assert_eq!(restored.croptop, 0.0);
}

#[test]
fn song_lua_overlay_visibility_keeps_unrelated_slice_interpolation() {
    use deadsync_song_lua::{
        SongLuaOverlayRuntimeUpdateSample as Sample, SongLuaOverlayRuntimeUpdateTrack as Track,
        SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Value,
    };
    let tracks = vec![
        Track {
            overlay_index: 0,
            target: Target::CropBottom,
            samples: vec![
                Sample {
                    second: 0.0,
                    value: Value::F32(0.0),
                },
                Sample {
                    second: 0.1,
                    value: Value::F32(0.8),
                },
                Sample {
                    second: 0.2,
                    value: Value::F32(0.0),
                },
            ],
        },
        Track {
            overlay_index: 1,
            target: Target::Visible,
            samples: vec![
                Sample {
                    second: 0.0,
                    value: Value::Bool(false),
                },
                Sample {
                    second: 0.1,
                    value: Value::Bool(true),
                },
                Sample {
                    second: 0.2,
                    value: Value::Bool(false),
                },
            ],
        },
    ];

    let mut cursors = vec![0; tracks.len()];
    for (now, expected_crop, expected_visible) in [
        (0.05, 0.4, false),
        (0.1, 0.8, true),
        (0.15, 0.4, true),
        (0.2, 0.0, false),
    ] {
        let mut crop = SongLuaOverlayState::default();
        let mut visible = SongLuaOverlayState::default();
        apply_song_lua_overlay_runtime_updates_for(now, &tracks, 0..1, &mut cursors, &mut crop);
        apply_song_lua_overlay_runtime_updates_for(
            now, &tracks, 1..2, &mut cursors, &mut visible,
        );
        assert!((crop.cropbottom - expected_crop).abs() < 0.000_001);
        assert_eq!(visible.visible, expected_visible, "visibility at {now}");
    }
}

#[test]
fn song_lua_dormant_visibility_track_stays_hidden_until_trigger() {
    use deadsync_song_lua::{
        SongLuaOverlayRuntimeUpdateSample as Sample, SongLuaOverlayRuntimeUpdateTrack as Track,
        SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Value,
    };
    let tracks = vec![Track {
        overlay_index: 0,
        target: Target::Visible,
        samples: vec![
            Sample {
                second: 0.0,
                value: Value::Bool(false),
            },
            Sample {
                second: 60.0,
                value: Value::Bool(true),
            },
        ],
    }];
    let mut cursors = vec![0];
    let mut state = SongLuaOverlayState {
        visible: false,
        ..SongLuaOverlayState::default()
    };
    apply_song_lua_overlay_runtime_updates_for(1.0, &tracks, 0..1, &mut cursors, &mut state);
    assert!(!state.visible);
}

#[test]
fn song_lua_empty_overlay_state_clears_reused_outputs() {
    let mut message_caches = vec![SongLuaMessageStateCache::default()];
    let mut local_states = vec![SongLuaOverlayState::default()];
    let mut states = vec![SongLuaOverlayState::default()];
    let mut order_cache = SongLuaOverlayOrderCache::default();

    song_lua_overlay_state_sets_from_into::<SpriteSlot>(
        42.0,
        &[],
        &[],
        &[],
        &[],
        640.0,
        480.0,
        &mut order_cache,
        &mut message_caches,
        &mut local_states,
        &mut states,
        [0.0; 2],
    );

    assert!(message_caches.is_empty());
    assert!(local_states.is_empty());
    assert!(states.is_empty());
}

#[test]
fn song_lua_proxy_free_analysis_skips_capture_visits() {
    let overlays = vec![SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    }];
    let states = vec![SongLuaOverlayState::default()];
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let sources = [SongLuaPlayerProxySources::default(); 2];

    assert_eq!(
        song_lua_proxy_requests_indexed(&overlays, &states, &index, &mut visit_scratch),
        SongLuaScreenProxyRequests::default()
    );
    assert_eq!(
        song_lua_replacement_active_players_indexed(
            &overlays,
            &states,
            &sources,
            &index,
            &mut visit_scratch,
        ),
        [false; 2]
    );
    assert_eq!(visit_scratch.generation, 0);
}

#[test]
fn song_lua_empty_captured_timeline_returns_initial_state() {
    let actor = SongLuaCapturedActor {
        initial_state: SongLuaOverlayState {
            x: 123.0,
            y: -45.0,
            draw_order: 17,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
        manual_hud_draw: false,
        ..SongLuaCapturedActor::default()
    };
    let mut expected_cache = SongLuaMessageStateCache::default();
    let mut fast_cache = SongLuaMessageStateCache::default();

    for now in [-1.0, 0.0, 42.0, 10_000.0] {
        let expected = song_lua_message_state_cached(
            now,
            actor.initial_state,
            &actor.message_commands,
            Some(&[]),
            &mut expected_cache,
        );
        let actual = song_lua_captured_actor_state_from(now, &actor, Some(&[]), &mut fast_cache);
        assert_eq!(actual, expected, "now={now}");
    }
    assert!(!fast_cache.initialized);
}

#[test]
fn empty_song_lua_layer_skips_preparation_without_changing_output() {
    let mut actors = vec![Actor::CameraPop];
    let mut order_cache = SongLuaOverlayOrderCache::default();
    let mut order = vec![7];
    let mut aft = SongLuaAftCaptureScratch::default();
    assert_eq!(
        prepare_song_lua_layer::<SpriteSlot>(
            &mut actors,
            &[],
            &[],
            SongLuaOverlayState::default(),
            &mut order_cache,
            &mut order,
            &mut aft,
            SONG_LUA_FOREGROUND_DEPTH,
        ),
        None
    );

    assert!(matches!(actors.as_slice(), [Actor::CameraPop]));
    assert!(order.is_empty());
}

#[test]
fn delayed_foreground_hide_skips_layer_and_survives_seek() {
    crate::tests::init_paths();
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut context = crate::SongLuaCompileContext::new(&dir, "Foreground Delay");
    context.song_display_bpms = [60.0; 2];
    context.music_length_seconds = 4.0;
    let compiled = compile_song_lua(&dir.join("foreground-delay.lua"), &context).unwrap();
    let seconds = compiled
        .messages
        .iter()
        .map(|message| Some(message.beat))
        .collect::<Vec<_>>();
    let events = crate::gameplay::build_song_lua_actor_message_events_for_commands(
        &compiled.messages,
        &seconds,
        &compiled.song_foreground.message_commands,
    );
    let mut cache = SongLuaMessageStateCache::default();
    let states = compiled
        .overlays
        .iter()
        .map(|actor| actor.initial_state)
        .collect::<Vec<_>>();
    let mut order_cache = song_lua_overlay_order_cache_from(&compiled.overlays, &[]);
    let topology = SongLuaOverlayTopologyIndex::new(&compiled.overlays);
    let mut order = Vec::new();
    let mut aft = SongLuaAftCaptureScratch::new(&compiled.overlays, &topology);
    let mut projected = song_lua_projected_mesh_scratch_for(&compiled.overlays);
    let assets = AssetManager::new();
    for (now, visible) in [
        (0.0, true),
        (2.9, true),
        (3.1, false),
        (4.0, false),
        (0.0, true),
    ] {
        let layer = song_lua_song_foreground_state_from(
            now,
            &compiled.song_foreground,
            &events,
            &mut cache,
        );
        assert_eq!(layer.visible, visible, "time={now}");
        let mut actors = Vec::new();
        let mut targets = Vec::new();
        push_song_lua_layer_actors(
            &mut actors,
            &mut targets,
            &compiled.overlays,
            &mut order_cache,
            &topology,
            &states,
            &states,
            layer,
            None,
            &mut Vec::new(),
            None,
            &SongLuaScreenProxySources::default(),
            None,
            None,
            &assets,
            854.0,
            480.0,
            now,
            now,
            now,
            &mut order,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut aft,
            &mut projected,
            SONG_LUA_FOREGROUND_DEPTH,
        );
        assert_eq!(!actors.is_empty(), visible, "time={now}");
        assert!(targets.is_empty());
        if visible {
            assert!(
                actors.iter().any(|actor| matches!(actor,
                    Actor::Sprite { offset, tint, .. }
                        if *offset == [262.0, 242.0] && (tint[3] - 0.6).abs() < 0.0001
                )),
                "foreground transform and tint at time={now}"
            );
        }
        if !visible {
            assert!(order.is_empty());
        }
    }
}

#[test]
fn song_lua_message_block_cursor_matches_replay_across_block_rewinds() {
    let command = SongLuaOverlayMessageCommand {
        frame_advance: 0.0,
        message: "LongCommand".to_string(),
        blocks: (0..128)
            .map(|index| SongLuaOverlayCommandBlock {
                progress: None,
                queued: false,
                start: index as f32 * 0.25,
                duration: 0.2,
                easing: Some("inOutQuad".to_string()),
                opt1: None,
                opt2: None,
                delta: SongLuaOverlayStateDelta {
                    x: Some(index as f32 * 3.0),
                    y: (index % 5 == 0).then_some(-(index as f32)),
                    ..SongLuaOverlayStateDelta::default()
                },
            })
            .collect(),
    };
    let commands = vec![command];
    let events = vec![SongLuaOverlayMessageRuntime {
        event_second: 1.0,
        command_index: 0,
    }];
    let initial = SongLuaOverlayState {
        x: 11.0,
        y: 7.0,
        ..SongLuaOverlayState::default()
    };
    let mut cache = SongLuaMessageStateCache::default();

    for now in [0.0, 1.0, 1.1, 8.75, 24.4, 32.8, 9.25, 9.3, 31.0] {
        let expected = replay_song_lua_message_state(now, initial, &commands, Some(&events));
        let actual =
            song_lua_message_state_cached(now, initial, &commands, Some(&events), &mut cache);
        assert_eq!(actual, expected, "now={now}");
    }
}

#[test]
fn song_lua_wrappers_preserve_owner_draw_order() {
    let actor = |kind, parent, draw_order| SongLuaOverlayActor {
        kind,
        name: None,
        parent_index: parent,
        initial_state: SongLuaOverlayState {
            draw_order,
            ..Default::default()
        },
        message_commands: Vec::new(),
    };
    let mut overlays = vec![
        actor(SongLuaOverlayKind::WrapperState, None, 100),
        actor(SongLuaOverlayKind::WrapperState, Some(0), -100),
        actor(SongLuaOverlayKind::Quad, Some(1), -1),
        actor(SongLuaOverlayKind::Quad, None, 0),
    ];
    overlays[2]
        .message_commands
        .push(deadsync_song_lua::SongLuaOverlayMessageCommand {
            frame_advance: 0.0,
            message: "Reorder".into(),
            blocks: vec![deadsync_song_lua::SongLuaOverlayCommandBlock {
                progress: None,
                queued: false,
                start: 0.0,
                duration: 0.0,
                easing: None,
                opt1: None,
                opt2: None,
                delta: SongLuaOverlayStateDelta {
                    draw_order: Some(2),
                    ..Default::default()
                },
            }],
        });
    let mut cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    assert_eq!(cache.child_lists[0], [0, 3]);
    assert!(cache.dynamic_draw_order[0]);
    let mut states = overlays.iter().map(|a| a.initial_state).collect::<Vec<_>>();
    states[2].draw_order = 2;
    song_lua_overlay_order_into(&overlays, &states, &mut cache, None, &mut Vec::new());
    assert_eq!(cache.child_lists[0], [3, 0]);
    states[2].draw_order = -1;
    song_lua_overlay_order_into(&overlays, &states, &mut cache, None, &mut Vec::new());
    assert_eq!(cache.child_lists[0], [0, 3]);
}

#[test]
fn song_lua_late_wrappers_preserve_composition_order_and_capture_handles() {
    let actor = |kind, parent_index, initial_state| SongLuaOverlayActor {
        kind, parent_index, initial_state, name: None, message_commands: Vec::new(),
    };
    let mut overlays = vec![
        actor(SongLuaOverlayKind::ActorFrame, None, SongLuaOverlayState {
            x: 320., y: 240., fov: Some(90.), ..Default::default()
        }),
        actor(SongLuaOverlayKind::Quad, Some(0), SongLuaOverlayState {
            x: 5., y: 10., size: Some([128.; 2]), rot_z_deg: 90., rot_x_deg: 45.,
            ..Default::default()
        }),
        actor(SongLuaOverlayKind::Quad, Some(0), SongLuaOverlayState {
            size: Some([8.; 2]), ..Default::default()
        }),
        actor(SongLuaOverlayKind::ActorFrameTexture {
            capture_name: "retained".into(), capture_size: Some([64.; 2]),
            alpha_buffer: true, depth_buffer: false, float_buffer: false,
        }, None, SongLuaOverlayState { aft_created: true, ..Default::default() }),
        actor(SongLuaOverlayKind::Quad, Some(3), SongLuaOverlayState {
            size: Some([8.; 2]), ..Default::default()
        }),
    ];
    let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
    let handle = composer.capture_handle(3).unwrap();
    let local = overlays.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
    let composed = actor_conformance::compose_overlay_states(&overlays, &local, [640.,480.], [0.;2]);
    let before = composer.render_overlay(&overlays, &composed, 1, [640.,480.], 0., 0.);
    assert!(!before.ops.is_empty());

    let mut scratch = FrameScratch {
        song_lua_overlay_order: song_lua_overlay_order_cache_from(&overlays, &[]),
        song_lua_proxy_request_index: SongLuaProxyRequestIndex::new(&overlays),
        song_lua_aft_capture_scratch: SongLuaAftCaptureScratch::new(&overlays,
            &SongLuaOverlayTopologyIndex::new(&overlays)),
        song_lua_projected_mesh_scratch: song_lua_projected_mesh_scratch_for(&overlays),
        song_lua_local_state_scratch: local,
        song_lua_overlay_state_scratch: composed,
        ..Default::default()
    };
    scratch.enable_dynamic_scene();
    let gameplay_handle = scratch.song_lua_proxy_request_index.topology.aft_texture_handles[3];
    scratch.song_lua_aft_capture_scratch.active_bank = 1;
    let banks = scratch.song_lua_aft_capture_scratch.slots[3].as_mut().unwrap();
    let retained = banks[0].refill([0.;2], |actors| actors.push(Actor::Frame {
        align: [0.;2], offset: [0.;2], size: [SizeSpec::Px(8.);2],
        children: Vec::new(), background: None, z: 0,
    })).unwrap();
    let bank_stats = banks[0].stats();
    let history: Arc<[SongLuaDrawFrame]> = Arc::from([SongLuaDrawFrame {
        second: 0., immediate: true, owners: vec![1], owner_ends: vec![0], ops: Default::default(),
    }]);
    scratch.song_lua_aft_capture_scratch.manual =
        SongLuaManualScratch::with_frames(&overlays, history.clone());
    scratch.song_lua_aft_capture_scratch.manual.immediate_cursor = 1;
    scratch.song_lua_aft_capture_scratch.manual.immediate_second = 0.25;

    overlays[1].parent_index = Some(5);
    overlays.push(actor(SongLuaOverlayKind::WrapperState, Some(6), SongLuaOverlayState {
        y: -100., zoom_x: 4., zoom_y: 4., ..Default::default()
    }));
    overlays.push(actor(SongLuaOverlayKind::WrapperState, Some(0), SongLuaOverlayState {
        x: 6., ..Default::default()
    }));
    let local = overlays.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
    let composed = actor_conformance::compose_overlay_states(&overlays, &local, [640.,480.], [0.;2]);
    assert_eq!((composed[1].x, composed[1].y), (346., 180.));
    let expected_matrix = actor_conformance::multiply_matrices(
        actor_conformance::actor_matrix([326., 140., 0.], [0.;3], [4.,4.,1.], [0.;2]),
        actor_conformance::actor_matrix([5.,10.,0.], [45.,0.,90.], [1.;3], [0.;2]),
    );
    let actual_matrix = actor_conformance::overlay_sprite_matrix(composed[1], [128.;2]);
    for (actual, expected) in actual_matrix.iter().flatten().zip(expected_matrix.iter().flatten()) {
        assert!((actual - expected).abs() < 0.001, "{actual_matrix:?} != {expected_matrix:?}");
    }
    let after = composer.render_overlay(&overlays, &composed, 1, [640.,480.], 0., 0.);
    assert_eq!(composer.capture_handle(3), Some(handle), "retained composer preserves its AFT identity");
    assert_ne!(compare_render_frames_semantic(&before, &after), Ok(()));
    let permutation = [0,6,5,1,2,3,4];
    let mut remap = [0;7];
    for (new, &old) in permutation.iter().enumerate() { remap[old] = new; }
    let prepared = permutation.map(|old| {
        let mut actor = overlays[old].clone();
        actor.parent_index = actor.parent_index.map(|parent| remap[parent]);
        actor
    });
    let prepared_local = prepared.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
    let prepared_states = actor_conformance::compose_overlay_states(&prepared, &prepared_local, [640.,480.], [0.;2]);
    let expected = actor_conformance::WholeSongComposer::new(&prepared, MEDIA_PROBES.movie_dimensions)
        .render_overlay(&prepared, &prepared_states, remap[1], [640.,480.], 0., 0.);
    assert_eq!(compare_render_frames_semantic(&expected, &after), Ok(()));

    let mut visual = SongLuaRuntimeVisuals {
        overlays, screen_overlay_index: None, overlay_eases: Vec::new(), overlay_ease_ranges: Vec::new(),
        foreground_beats: None,
        overlay_events: Vec::new(), background_visual_layers: Vec::new(), foreground_visual_layers: Vec::new(),
        player_actors: std::array::from_fn(|_| SongLuaCapturedActor::default()),
        player_events: Default::default(), player_judgment_events: Default::default(), player_combo_events: Default::default(),
        song_foreground: SongLuaCapturedActor::default(), song_foreground_events: Vec::new(),
        hidden_players: [false;MAX_PLAYERS], screen_layers: std::array::from_fn(|_| SongLuaCapturedActor::default()),
        screen_layer_events: Default::default(), note_hides: Default::default(), column_offsets: Default::default(),
        column_splines: Default::default(), screen_width: 640., screen_height: 480.,
    };
    scratch.refresh_live_wrappers(&visual);
    assert_eq!(scratch.song_lua_proxy_request_index.topology.aft_texture_handles[3], gameplay_handle);
    assert_eq!(scratch.song_lua_overlay_order.dynamic_composed_indices.as_ref(), &[0,6,5,1,2,3,4]);
    assert_eq!(scratch.song_lua_overlay_order.child_lists[1], [6,2], "wrapper keeps original sibling position");
    assert_eq!(scratch.song_lua_aft_capture_scratch.active_bank, 1);
    assert_eq!(scratch.song_lua_aft_capture_scratch.slots[3].as_ref().unwrap()[0].stats(), bank_stats);
    assert!(!retained.is_empty());
    assert!(Arc::ptr_eq(&scratch.song_lua_aft_capture_scratch.manual.frames, &history));
    assert_eq!(scratch.song_lua_aft_capture_scratch.manual.immediate_cursor, 1);
    assert_eq!(scratch.song_lua_aft_capture_scratch.manual.immediate_second, 0.25);

    // Removing an inner wrapper changes ancestry without growing the arrays.
    // The retained gameplay cache must recompute composition in this case too.
    let slots = visual.overlays.len();
    visual.overlays[1].parent_index = Some(6);
    visual.overlays[5].parent_index = None;
    visual.overlays[5].initial_state.visible = false;
    scratch.song_lua_overlay_state_scratch = composed;
    scratch.refresh_live_wrappers(&visual);
    assert_eq!(visual.overlays.len(), slots);
    assert_eq!(scratch.song_lua_overlay_order.child_lists[7], [1]);
    assert!(scratch.song_lua_overlay_order.child_lists[6].is_empty());
    assert!(scratch.song_lua_overlay_state_scratch.is_empty(), "stale composed poses are invalidated");
    assert_eq!(scratch.song_lua_proxy_request_index.topology.aft_texture_handles[3], gameplay_handle);
    assert_eq!(scratch.song_lua_aft_capture_scratch.slots[3].as_ref().unwrap()[0].stats(), bank_stats);
    assert!(Arc::ptr_eq(&scratch.song_lua_aft_capture_scratch.manual.frames, &history));
    assert_eq!(scratch.song_lua_aft_capture_scratch.manual.immediate_cursor, 1);
}

#[test]
fn song_lua_late_wrappers_refresh_same_count_parent_camera_changes() {
    let actor = |kind, parent_index, initial_state| SongLuaOverlayActor {
        kind, parent_index, initial_state, name: None, message_commands: Vec::new(),
    };
    let mut overlays = vec![
        actor(SongLuaOverlayKind::ActorFrame, None, SongLuaOverlayState {
            fov: Some(90.), ..Default::default()
        }),
        actor(SongLuaOverlayKind::ActorFrame, Some(0), SongLuaOverlayState::default()),
        actor(SongLuaOverlayKind::Quad, Some(1), SongLuaOverlayState {
            size: Some([16.;2]), rot_x_deg: 30., ..Default::default()
        }),
    ];
    let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
    overlays[2].parent_index = Some(3);
    overlays.push(actor(SongLuaOverlayKind::WrapperState, Some(1), SongLuaOverlayState {
        x: 10., ..Default::default()
    }));
    let local = overlays.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
    let states = actor_conformance::compose_overlay_states(&overlays, &local, [640.,480.], [0.;2]);
    let _ = composer.render_overlay(&overlays, &states, 2, [640.,480.], 0., 0.);
    let before = composer.model_matrices(&states, 2, [640.,480.]);
    // ActorFrame::DrawPrimitives owns camera scope. It can begin setting FOV
    // on a later frame without another actor or wrapper being allocated.
    overlays[1].initial_state.fov = Some(55.);
    let local = overlays.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
    let states = actor_conformance::compose_overlay_states(&overlays, &local, [640.,480.], [0.;2]);
    let after = composer.model_matrices(&states, 2, [640.,480.]);
    let expected = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions)
        .model_matrices(&states, 2, [640.,480.]);
    assert_ne!(before, after);
    assert_eq!(after, expected);
}

#[test]
fn song_lua_proxy_preserves_target_wrappers() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        640.0, 480.0,
    ));
    let actor = |kind, parent, state| SongLuaOverlayActor {
        kind,
        name: None,
        parent_index: parent,
        initial_state: state,
        message_commands: Vec::new(),
    };
    let overlays = vec![
        actor(
            SongLuaOverlayKind::WrapperState,
            None,
            SongLuaOverlayState {
                x: 66.0,
                y: 220.0,
                zoom: 0.5,
                ..Default::default()
            },
        ),
        actor(
            SongLuaOverlayKind::Quad,
            Some(0),
            SongLuaOverlayState {
                x: 8.0,
                y: 10.0,
                zoom: 2.0,
                visible: false,
                size: Some([64.0, 32.0]),
                ..Default::default()
            },
        ),
    ];
    let local = overlays.iter().map(|a| a.initial_state).collect::<Vec<_>>();
    let composed = song_lua_overlay_states_from_local(&overlays, &local, 640.0, 480.0);
    let order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let assets = AssetManager::new();
    let mut scratch = song_lua_projected_mesh_scratch_for(&overlays);
    let mut build = |target, local: &[SongLuaOverlayState]| {
        song_lua_build_local_proxy_actor(
            &overlays,
            &composed,
            local,
            &order,
            &topology,
            &assets,
            target,
            SongLuaOverlayState::default(),
            0,
            640.0,
            480.0,
            640.0,
            480.0,
            0.0,
            0.0,
            0.0,
            &mut scratch,
            None,
        )
    };
    let proxy = build(1, &local).expect("wrapped hidden target is unhidden for the proxy");
    let Actor::SharedFrame { children, .. } = proxy else {
        panic!("expected proxy frame")
    };
    let [Actor::Sprite { offset, scale, .. }] = children.as_ref() else {
        panic!("expected wrapped quad")
    };
    assert_eq!(*offset, [70.0, 225.0]);
    assert_eq!(*scale, [64.0, 32.0]);
    assert!(
        build(0, &local).is_none(),
        "a wrapper frame itself has no draw children"
    );
    let mut hidden = local;
    hidden[0].visible = false;
    assert!(
        build(1, &hidden).is_none(),
        "proxy unhides the owner but preserves wrapper visibility"
    );
}

#[test]
fn song_lua_dynamic_order_cache_tracks_draw_and_z_key_changes() {
    let mut overlays = (0..8)
        .map(|index| SongLuaOverlayActor {
            kind: SongLuaOverlayKind::Quad,
            name: None,
            parent_index: None,
            initial_state: SongLuaOverlayState {
                draw_order: index,
                ..SongLuaOverlayState::default()
            },
            message_commands: Vec::new(),
        })
        .collect::<Vec<_>>();
    let mut states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let mut cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    cache.dynamic_draw_order[0] = true;
    cache.static_root_order = None;
    let mut actual = Vec::new();

    for changed_index in [0usize, 5, 2, 7] {
        states[changed_index].draw_order = 20 - changed_index as i32;
        song_lua_overlay_order_into(&overlays, &states, &mut cache, None, &mut actual);
        let mut expected = (0..overlays.len()).collect::<Vec<_>>();
        expected.sort_by_key(|&index| (states[index].draw_order, index));
        assert_eq!(actual, expected);
    }

    overlays[0].initial_state.draw_by_z_position = true;
    states[0].draw_by_z_position = true;
    for overlay in overlays.iter_mut().skip(1) {
        overlay.parent_index = Some(0);
    }
    let mut cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    for (index, state) in states.iter_mut().enumerate().skip(1) {
        state.z = (index % 3) as f32;
    }
    song_lua_overlay_order_into(&overlays, &states, &mut cache, None, &mut actual);
    let mut expected_children = (1..overlays.len()).collect::<Vec<_>>();
    expected_children.sort_by(|&left, &right| {
        states[left]
            .z
            .total_cmp(&states[right].z)
            .then_with(|| left.cmp(&right))
    });
    let mut expected = vec![0];
    expected.extend(expected_children);
    assert_eq!(actual, expected);
}

#[test]
fn song_lua_static_order_flatten_matches_recursive_tree() {
    let overlays = (0..64)
        .map(|index| SongLuaOverlayActor {
            kind: SongLuaOverlayKind::ActorFrame,
            name: None,
            parent_index: (index > 0).then(|| (index - 1) / 4),
            initial_state: SongLuaOverlayState {
                draw_order: ((index * 37) % 17) as i32,
                ..SongLuaOverlayState::default()
            },
            message_commands: Vec::new(),
        })
        .collect::<Vec<_>>();
    let states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let mut cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut recursive = Vec::with_capacity(overlays.len());
    let mut flat = Vec::with_capacity(overlays.len());

    song_lua_push_order(&overlays, &states, &mut cache, None, &mut recursive);
    song_lua_overlay_order_into(&overlays, &states, &mut cache, None, &mut flat);

    assert!(cache.static_root_order.is_some());
    assert_eq!(flat, recursive);
}

#[test]
fn projected_overlay_bounded_scratch_stays_inline() {
    for (left, right) in [(0.0, 0.0), (0.25, 0.0), (0.25, 0.5), (1.0, 1.0)] {
        let slices = song_lua_projected_overlay_axis_slices(left, right);
        assert!(!slices.spilled(), "fade=({left}, {right})");
        assert!((2..=4).contains(&slices.len()));
        assert_eq!(slices.first(), Some(&0.0));
        assert_eq!(slices.last(), Some(&1.0));
    }
}

#[test]
fn song_meter_progress_uses_itg_first_second_anchor() {
    assert_eq!(song_meter_progress(-1.0, 2.0, 12.0), 0.0);
    assert_eq!(song_meter_progress(2.0, 2.0, 12.0), 0.0);
    assert!((song_meter_progress(7.0, 2.0, 12.0) - 0.5).abs() <= 1e-6);
    assert_eq!(song_meter_progress(12.0, 2.0, 12.0), 1.0);
}

fn transformed_player_fixture() -> SongLuaCaptureTransform {
    SongLuaCaptureTransform {
        z_shift: 900,
        tint: [0.8, 0.7, 0.6, 0.5],
        blend: Some(BlendMode::Add),
        playfield_center_x: 213.5,
        target_x: 237.5,
        target_y: 228.0,
        rotation_x: 4.0,
        rotation_z: 8.0,
        rotation_y: 13.0,
        skew_x: 0.1,
        skew_y: -0.05,
        zoom_x: 0.9,
        zoom_y: 1.1,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    }
}

#[test]
fn player_transform_cache_reuses_the_exact_resolved_plan() {
    let metrics = PlayerTransformMetrics {
        screen_width: 854.0,
        screen_height: 480.0,
        screen_center_y: 240.0,
    };
    let transform = transformed_player_fixture();
    let expected =
        player_actor_assembly_for_transform_with_metrics(false, true, transform, metrics);
    let mut cache = PlayerActorAssemblyCache::default();

    let first = cache.resolve_with_metrics(false, true, transform, metrics);
    let second = cache.resolve_with_metrics(false, true, transform, metrics);

    assert_eq!(first, expected);
    assert_eq!(second, expected);
    assert_eq!(cache.stats().rebuilds, 1);
    assert_eq!(cache.stats().hits, 1);
}

#[test]
fn player_transform_cache_rebuilds_for_every_plan_source() {
    let metrics = PlayerTransformMetrics {
        screen_width: 854.0,
        screen_height: 480.0,
        screen_center_y: 240.0,
    };
    let base = transformed_player_fixture();
    let changed_transforms = [
        SongLuaCaptureTransform {
            z_shift: 901,
            ..base
        },
        SongLuaCaptureTransform {
            tint: [0.9, 0.7, 0.6, 0.5],
            ..base
        },
        SongLuaCaptureTransform {
            blend: Some(BlendMode::Multiply),
            ..base
        },
        SongLuaCaptureTransform {
            playfield_center_x: 214.5,
            ..base
        },
        SongLuaCaptureTransform {
            target_x: 238.5,
            ..base
        },
        SongLuaCaptureTransform {
            target_y: 229.0,
            ..base
        },
        SongLuaCaptureTransform {
            rotation_x: 5.0,
            ..base
        },
        SongLuaCaptureTransform {
            rotation_z: 9.0,
            ..base
        },
        SongLuaCaptureTransform {
            rotation_y: 14.0,
            ..base
        },
        SongLuaCaptureTransform {
            skew_x: 0.2,
            ..base
        },
        SongLuaCaptureTransform {
            skew_y: -0.1,
            ..base
        },
        SongLuaCaptureTransform {
            zoom_x: 0.8,
            ..base
        },
        SongLuaCaptureTransform {
            zoom_y: 1.2,
            ..base
        },
        SongLuaCaptureTransform {
            zoom_z: 0.9,
            ..base
        },
        SongLuaCaptureTransform {
            target_z: 40.0,
            ..base
        },
        SongLuaCaptureTransform {
            wrappers: Matrix4::from_scale(Vector3::new(1.0, 1.0, 2.0)),
            ..base
        },
    ];

    for changed in changed_transforms {
        let mut cache = PlayerActorAssemblyCache::default();
        cache.resolve_with_metrics(false, true, base, metrics);
        let actual = cache.resolve_with_metrics(false, true, changed, metrics);
        let expected =
            player_actor_assembly_for_transform_with_metrics(false, true, changed, metrics);
        assert_eq!(actual, expected);
        assert_eq!(cache.stats().rebuilds, 2);
        assert_eq!(cache.stats().hits, 0);
    }

    for (requests_proxy, visible) in [(true, true), (false, false)] {
        let mut cache = PlayerActorAssemblyCache::default();
        cache.resolve_with_metrics(false, true, base, metrics);
        let actual = cache.resolve_with_metrics(requests_proxy, visible, base, metrics);
        let expected = player_actor_assembly_for_transform_with_metrics(
            requests_proxy,
            visible,
            base,
            metrics,
        );
        assert_eq!(actual, expected);
        assert_eq!(cache.stats().rebuilds, 1);
        assert_eq!(cache.stats().hits, 0);
    }

    for changed_metrics in [
        PlayerTransformMetrics {
            screen_width: 640.0,
            ..metrics
        },
        PlayerTransformMetrics {
            screen_height: 720.0,
            ..metrics
        },
        PlayerTransformMetrics {
            screen_center_y: 300.0,
            ..metrics
        },
    ] {
        let mut cache = PlayerActorAssemblyCache::default();
        cache.resolve_with_metrics(false, true, base, metrics);
        let actual = cache.resolve_with_metrics(false, true, base, changed_metrics);
        let expected =
            player_actor_assembly_for_transform_with_metrics(false, true, base, changed_metrics);
        assert_eq!(actual, expected);
        assert_eq!(cache.stats().rebuilds, 2);
    }
}

fn matrix_bits(matrix: Matrix4) -> [u32; 16] {
    matrix.to_cols_array().map(f32::to_bits)
}

#[test]
fn transformed_field_camera_cache_reuses_the_exact_product() {
    let field =
        Matrix4::from_rotation_x(0.17) * Matrix4::from_translation(Vector3::new(4.0, 8.0, 12.0));
    let suffix = Matrix4::from_rotation_z(0.11) * Matrix4::from_scale(Vector3::new(0.9, 1.1, 1.0));
    let root = Matrix4::from_translation(Vector3::new(2.0, 3.0, 4.0));
    let expected = field * suffix;
    let mut cache = PlayerFieldCameraCache::default();

    let first = cache.resolve(7, 13, Some(field), root, suffix);
    let second = cache.resolve(7, 13, Some(field), root, suffix);

    assert_eq!(matrix_bits(first), matrix_bits(expected));
    assert_eq!(matrix_bits(second), matrix_bits(expected));
    assert_eq!(cache.stats().rebuilds, 1);
    assert_eq!(cache.stats().hits, 1);
}

#[test]
fn transformed_field_camera_cache_follows_both_source_generations() {
    let field = Matrix4::from_rotation_x(0.17);
    let changed_field = Matrix4::from_rotation_x(0.23);
    let suffix = Matrix4::from_rotation_z(0.11);
    let changed_suffix = Matrix4::from_rotation_z(0.19);
    let root = Matrix4::from_translation(Vector3::new(2.0, 3.0, 4.0));
    let mut cache = PlayerFieldCameraCache::default();

    cache.resolve(7, 13, Some(field), root, suffix);
    let field_changed = cache.resolve(8, 13, Some(changed_field), root, suffix);
    let transform_changed = cache.resolve(8, 14, Some(changed_field), root, changed_suffix);
    let invalid_field = cache.resolve(9, 14, None, root, changed_suffix);

    assert_eq!(
        matrix_bits(field_changed),
        matrix_bits(changed_field * suffix)
    );
    assert_eq!(
        matrix_bits(transform_changed),
        matrix_bits(changed_field * changed_suffix)
    );
    assert_eq!(matrix_bits(invalid_field), matrix_bits(root));
    assert_eq!(cache.stats().rebuilds, 4);
    assert_eq!(cache.stats().hits, 0);
}

#[test]
fn player_rotation_precedes_note_field_wrapper_for_direct_and_captured_fields() {
    let mut camera_cache = NotefieldCameraCache::default();
    let base = camera_cache
        .resolve(
            screen_width(),
            screen_height(),
            screen_center_x(),
            screen_center_y(),
            0.0,
            0.0,
            false,
        )
        .unwrap();
    let rotation_x = -18.103_003_f32;
    let player_zoom_z = 2.344_708_7;
    let mini_zoom = 0.845_871;
    for rotation_y in [0.0, 37.0, -420.0] {
        for field_zoom_z in [0.0, 1.182_213_4, 4.0] {
            let child = Matrix4::from_scale(Vector3::new(1.0, 1.0, field_zoom_z));
            camera_cache.set_wrapper(child);
            let original = camera_cache
                .resolve(
                    screen_width(),
                    screen_height(),
                    screen_center_x(),
                    screen_center_y(),
                    0.0,
                    0.0,
                    false,
                )
                .unwrap();
            let transform = SongLuaCaptureTransform {
                z_shift: 0,
                tint: [1.0; 4],
                blend: None,
                playfield_center_x: screen_center_x(),
                target_x: screen_center_x(),
                target_y: screen_center_y(),
                rotation_x,
                rotation_y,
                rotation_z: 0.0,
                skew_x: 0.0,
                skew_y: 0.0,
                zoom_x: 1.0,
                zoom_y: 1.0,
                zoom_z: 1.0,
                target_z: 0.0,
                wrappers: Matrix4::from_scale(Vector3::new(1.0, 1.0, player_zoom_z)),
                field_camera_parts: camera_cache.camera_parts(),
            };
            // Actor::Draw enters Player's wrapper/pose before drawing NoteField,
            // whose wrapper encloses only the child (ITGmania Actor.cpp:430-463,
            // Player.cpp:1804-1807). Child zoomZ cannot scale Z created by Player X
            // rotation. This is visible during Dyscontrolled Galaxy's beat 43 reset.
            let expected = base
                * Matrix4::from_scale(Vector3::new(1.0, 1.0, player_zoom_z))
                * Matrix4::from_rotation_x(rotation_x.to_radians())
                * Matrix4::from_rotation_y(-rotation_y.to_radians())
                * child;
            let direct = song_lua_direct_field_camera(Some(original), transform).unwrap();
            let actors = vec![
                Actor::CameraPush {
                    view_proj: original,
                },
                test_source_actor(),
                Actor::CameraPop,
            ];
            let mut direct_actors = actors.clone();
            let mut assembly = player_actor_assembly_for_transform(false, true, transform);
            let split_camera = prepare_player_field_camera(
                &mut assembly,
                Some(original),
                transform.field_camera_parts,
                &mut direct_actors,
            );
            let PlayerActorAssembly::DirectTransform {
                root_camera,
                field_camera_suffix,
                ..
            } = assembly
            else {
                panic!("expected non-identity Player pose");
            };
            let mut combined_cache = PlayerFieldCameraCache::default();
            let flat = combined_cache.resolve(
                camera_cache.generation(),
                1,
                split_camera,
                root_camera,
                field_camera_suffix,
            );
            let Actor::CameraPush { view_proj } = direct_actors[0] else {
                panic!("expected retained field camera");
            };
            let actor = view_proj * field_camera_suffix;
            let mut captured_actors = actors;
            let mut scratch = SharedActorFrameScratch::with_capacity(8);
            let captured = capture_player_source(
                &mut captured_actors,
                &mut Vec::new(),
                0,
                transform,
                &mut scratch,
            )
            .unwrap();
            let Actor::CameraPush {
                view_proj: captured_camera,
            } = song_lua_captured_segment_actors(&captured[0])[0]
            else {
                panic!("expected captured field camera");
            };
            for camera in [direct, flat, actor, captured_camera] {
                assert!(camera.is_finite(), "child zoomZ {field_zoom_z}");
                for point in [
                    deadlib_math::Vec4::W,
                    deadlib_math::Vec4::new(32.0 * mini_zoom, 0.0, 0.0, 0.0),
                    deadlib_math::Vec4::new(0.0, -32.0 * mini_zoom, 0.0, 0.0),
                    deadlib_math::Vec4::new(0.0, 0.0, 32.0 * mini_zoom, 0.0),
                ] {
                    let error = (camera * point - expected * point).abs().max_element();
                    assert!(
                        error < 0.002,
                        "child zoomZ {field_zoom_z}, clip error {error}"
                    );
                }
                let y_basis = camera * deadlib_math::Vec4::new(0.0, -32.0 * mini_zoom, 0.0, 0.0);
                let expected_w = 32.0 * mini_zoom * player_zoom_z * rotation_x.to_radians().sin();
                assert!(
                    (y_basis.w - expected_w).abs() < 0.000_2,
                    "child zoomZ {field_zoom_z} must not scale rotation depth: {y_basis:?}"
                );
            }
        }
    }
}

#[test]
fn direct_player_segments_respect_fallback_boundaries() {
    let identity = SongLuaCaptureTransform {
        z_shift: 0,
        tint: [1.0; 4],
        blend: None,
        playfield_center_x: screen_center_x(),
        target_x: screen_center_x(),
        target_y: screen_center_y(),
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    assert_eq!(
        player_actor_assembly_for_transform(false, true, identity),
        PlayerActorAssembly::DirectZ { z_shift: 0 }
    );
    assert_eq!(
        player_actor_assembly_for_transform(
            false,
            true,
            SongLuaCaptureTransform {
                z_shift: 900,
                ..identity
            },
        ),
        PlayerActorAssembly::DirectZ { z_shift: 900 }
    );
    assert_eq!(
        player_actor_assembly_for_transform(
            false,
            true,
            SongLuaCaptureTransform {
                tint: [0.8, 0.7, 0.6, 0.5],
                ..identity
            },
        ),
        PlayerActorAssembly::DirectZ { z_shift: 0 }
    );
    assert_eq!(
        player_actor_assembly_for_transform(
            false,
            true,
            SongLuaCaptureTransform {
                blend: Some(BlendMode::Add),
                ..identity
            },
        ),
        PlayerActorAssembly::DirectZ { z_shift: 0 }
    );
    assert_eq!(
        player_actor_assembly_for_transform(true, true, identity),
        PlayerActorAssembly::Captured
    );
    assert_eq!(
        player_actor_assembly_for_transform(true, false, identity),
        PlayerActorAssembly::Hidden
    );
    assert_eq!(
        player_actor_assembly_for_transform(false, false, identity),
        PlayerActorAssembly::Hidden
    );
    assert!(matches!(
        player_actor_assembly_for_transform(
            false,
            true,
            SongLuaCaptureTransform {
                target_x: identity.target_x + 1.0,
                ..identity
            },
        ),
        PlayerActorAssembly::DirectTransform { .. }
    ));
    for transform in [
        SongLuaCaptureTransform {
            target_z: 40.0,
            ..identity
        },
        SongLuaCaptureTransform {
            wrappers: Matrix4::from_scale(Vector3::new(1.0, 1.0, 2.0)),
            ..identity
        },
    ] {
        assert!(!song_lua_player_transform_is_direct_identity(transform));
        assert!(matches!(
            player_actor_assembly_for_transform(false, true, transform),
            PlayerActorAssembly::DirectTransform { .. }
        ));
    }
    assert!(matches!(
        player_actor_assembly_for_transform(
            false,
            true,
            SongLuaCaptureTransform {
                rotation_y: 1.0,
                ..identity
            },
        ),
        PlayerActorAssembly::DirectTransform { .. }
    ));
}

#[test]
fn dynamic_player_transforms_have_zero_legacy_fallbacks() {
    let metrics = PlayerTransformMetrics {
        screen_width: 854.0,
        screen_height: 480.0,
        screen_center_y: 240.0,
    };
    let identity = SongLuaCaptureTransform {
        z_shift: 0,
        tint: [1.0; 4],
        blend: None,
        playfield_center_x: 213.5,
        target_x: 213.5,
        target_y: 240.0,
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    let transforms: [SongLuaCaptureTransform; 16] = std::array::from_fn(|source| {
        let mut transform = identity;
        match source {
            0 => transform.z_shift = 900,
            1 => transform.tint = [0.8, 0.7, 0.6, 0.5],
            2 => transform.blend = Some(BlendMode::Add),
            3 => transform.playfield_center_x += 24.0,
            4 => transform.target_x += 24.0,
            5 => transform.target_y -= 12.0,
            6 => transform.rotation_x = 4.0,
            7 => transform.rotation_z = 8.0,
            8 => transform.rotation_y = 13.0,
            9 => transform.skew_x = 0.1,
            10 => transform.skew_y = -0.05,
            11 => transform.zoom_x = 0.9,
            12 => transform.zoom_y = 1.1,
            13 => transform.zoom_z = 0.9,
            14 => transform.target_z = 40.0,
            15 => transform.wrappers = Matrix4::from_scale(Vector3::new(1.0, 1.0, 2.0)),
            _ => unreachable!("fixed transform source domain"),
        }
        transform
    });
    let assemblies = transforms.map(|transform| {
        player_actor_assembly_for_transform_with_metrics(false, true, transform, metrics)
    });

    assert_eq!(
        assemblies
            .iter()
            .filter(|assembly| matches!(assembly, PlayerActorAssembly::Captured))
            .count(),
        0,
    );
    assert!(assemblies.into_iter().all(|assembly| matches!(
        assembly,
        PlayerActorAssembly::DirectZ { .. }
            | PlayerActorAssembly::DirectTransform { .. }
    )));
    assert_eq!(
        player_actor_assembly_for_transform_with_metrics(true, true, identity, metrics),
        PlayerActorAssembly::Captured,
        "whole-player capture is selected only by an explicit proxy request",
    );
}

#[test]
fn forced_center_view_uses_layout_player_x() {
    let view = ViewOverride {
        force_center_1player: true,
        ..ViewOverride::default()
    };

    assert_eq!(song_lua_player_target_x(None, 320.0, 800.0, view), 800.0);
}

#[test]
fn forced_center_view_preserves_explicit_player_x() {
    let view = ViewOverride {
        force_center_1player: true,
        ..ViewOverride::default()
    };

    assert_eq!(
        song_lua_player_target_x(Some(640.0), 320.0, 800.0, view),
        640.0
    );
}

#[test]
fn default_view_uses_player_state_x() {
    assert_eq!(
        song_lua_player_target_x(None, 320.0, 800.0, ViewOverride::default()),
        320.0
    );
}

fn test_proxy_overlay(player_index: usize) -> SongLuaOverlayActor {
    SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Player { player_index },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    }
}

fn test_capture_overlay(name: &str) -> SongLuaOverlayActor {
    SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorFrameTexture {
            capture_name: name.to_string(),
            alpha_buffer: false,
            float_buffer: false,
            depth_buffer: false,
            capture_size: Some([854.0, 480.0]),
        },
        name: Some(format!("{name} actor")),
        parent_index: None,
        initial_state: SongLuaOverlayState {
            aft_created: true,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    }
}

fn test_alpha_capture_overlay(name: &str) -> SongLuaOverlayActor {
    let mut overlay = test_capture_overlay(name);
    overlay.kind = SongLuaOverlayKind::ActorFrameTexture {
        capture_name: name.to_string(),
        alpha_buffer: true,
        float_buffer: false,
        depth_buffer: false,
        capture_size: Some([854.0, 480.0]),
    };
    overlay.initial_state.size = Some([854.0, 480.0]);
    overlay
}

fn test_capture_proxy_child(
    parent_index: usize,
    target: SongLuaProxyTarget,
) -> SongLuaOverlayActor {
    SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy { target },
        name: None,
        parent_index: Some(parent_index),
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    }
}

fn test_aft_overlay(capture_name: &str, visible: bool) -> SongLuaOverlayActor {
    SongLuaOverlayActor {
        kind: SongLuaOverlayKind::AftSprite {
            capture_name: capture_name.to_string(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            visible,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    }
}

fn test_direct_aft_overlay(capture_name: &str) -> SongLuaOverlayActor {
    let mut overlay = test_aft_overlay(capture_name, true);
    overlay.initial_state.x = 0.5 * screen_width();
    overlay.initial_state.y = 0.5 * screen_height();
    overlay
}

fn test_rgb_aft_overlay(name: &str, capture_name: &str, diffuse: [f32; 4]) -> SongLuaOverlayActor {
    let mut overlay = test_aft_overlay(capture_name, true);
    overlay.name = Some(name.to_string());
    overlay.initial_state.x = screen_width() * 0.5;
    overlay.initial_state.y = screen_height() * 0.5;
    overlay.initial_state.diffuse = diffuse;
    overlay.initial_state.blend = SongLuaOverlayBlendMode::Add;
    overlay
}

fn test_covering_aft_overlays() -> Vec<SongLuaOverlayActor> {
    let mut sprite = test_aft_overlay("ScreenCapture", true);
    sprite.initial_state.x = 427.0;
    sprite.initial_state.y = 240.0;
    vec![
        test_capture_overlay("ScreenCapture"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Underlay { hidden: false }),
        test_capture_proxy_child(0, SongLuaProxyTarget::Overlay { hidden: false }),
        test_capture_proxy_child(0, SongLuaProxyTarget::Player { player_index: 0 }),
        sprite,
    ]
}

fn test_nested_alpha_covering_aft_overlays(scale: f32) -> Vec<SongLuaOverlayActor> {
    let mut black = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: Some(0),
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    black.initial_state.x = 427.0;
    black.initial_state.y = 240.0;
    black.initial_state.stretch_rect = Some([0.0, 0.0, 854.0, 480.0]);

    let mut inner = test_aft_overlay("ScreenTex", true);
    inner.parent_index = Some(5);
    inner.initial_state.x = 427.0;
    inner.initial_state.y = 240.0;
    inner.initial_state.zoom = 1.0 / scale;

    let mut outer = test_aft_overlay("ScreenPixel", true);
    outer.initial_state.x = 427.0;
    outer.initial_state.y = 240.0;
    outer.initial_state.zoom = scale;
    outer.initial_state.texture_filtering = false;

    vec![
        test_alpha_capture_overlay("ScreenTex"),
        black,
        test_capture_proxy_child(0, SongLuaProxyTarget::Underlay { hidden: false }),
        test_capture_proxy_child(0, SongLuaProxyTarget::Overlay { hidden: false }),
        test_capture_proxy_child(0, SongLuaProxyTarget::Player { player_index: 0 }),
        test_alpha_capture_overlay("ScreenPixel"),
        inner,
        outer,
    ]
}

#[test]
fn fullscreen_opaque_aft_marks_captured_screen_sources_occluded() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let overlays = test_covering_aft_overlays();
    let states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visits = SongLuaCaptureVisitScratch::with_capacity(overlays.len());

    let requests = song_lua_covering_capture_requests(
        &overlays,
        &states,
        &states,
        &index,
        854.0,
        480.0,
        &mut visits,
    );

    assert!(requests.underlay);
    assert!(requests.overlay);
    assert!(requests.players[0].player);
    assert!(!requests.players[1].player);
}

#[test]
fn nested_alpha_afts_propagate_their_opaque_screen_region() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    for scale in [2.0, 5.0, 10.0] {
        let overlays = test_nested_alpha_covering_aft_overlays(scale);
        let states = overlays
            .iter()
            .map(|overlay| overlay.initial_state)
            .collect::<Vec<_>>();
        let index = SongLuaProxyRequestIndex::new(&overlays);
        let mut visits = SongLuaCaptureVisitScratch::with_capacity(overlays.len());

        let requests = song_lua_covering_capture_requests(
            &overlays,
            &states,
            &states,
            &index,
            854.0,
            480.0,
            &mut visits,
        );

        assert!(requests.underlay, "scale {scale}");
        assert!(requests.overlay, "scale {scale}");
        assert!(requests.players[0].player, "scale {scale}");
    }
}

#[test]
fn multi_sprite_alpha_aft_keeps_original_screen_sources() {
    let mut overlays = test_nested_alpha_covering_aft_overlays(2.0);
    let mut second_slice = overlays[6].clone();
    second_slice.name = Some("SecondSlice".to_owned());
    overlays.push(second_slice);
    let states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visits = SongLuaCaptureVisitScratch::with_capacity(overlays.len());

    let requests = song_lua_covering_capture_requests(
        &overlays,
        &states,
        &states,
        &index,
        854.0,
        480.0,
        &mut visits,
    );

    assert!(!requests.underlay);
    assert!(!requests.overlay);
    assert!(!requests.players[0].player);
}

#[test]
fn alpha_aft_without_an_opaque_child_keeps_original_screen_sources() {
    let mut overlays = test_nested_alpha_covering_aft_overlays(10.0);
    overlays[1].initial_state.diffuse[3] = 0.5;
    let states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visits = SongLuaCaptureVisitScratch::with_capacity(overlays.len());

    let requests = song_lua_covering_capture_requests(
        &overlays,
        &states,
        &states,
        &index,
        854.0,
        480.0,
        &mut visits,
    );

    assert!(!requests.underlay);
    assert!(!requests.overlay);
    assert!(!requests.players[0].player);
}

#[test]
fn partial_translucent_and_alpha_afts_keep_original_screen_sources() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let mut overlays = test_covering_aft_overlays();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visits = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let requests_for = |overlays: &[SongLuaOverlayActor],
                        visits: &mut SongLuaCaptureVisitScratch| {
        let states = overlays
            .iter()
            .map(|overlay| overlay.initial_state)
            .collect::<Vec<_>>();
        song_lua_covering_capture_requests(overlays, &states, &states, &index, 854.0, 480.0, visits)
    };

    overlays[4].initial_state.zoom = 0.5;
    assert!(!requests_for(&overlays, &mut visits).underlay);
    overlays[4].initial_state.zoom = 1.0;
    overlays[4].initial_state.diffuse[3] = 0.5;
    assert!(!requests_for(&overlays, &mut visits).underlay);
    overlays[4].initial_state.diffuse[3] = 1.0;
    overlays[0].initial_state.visible = false;
    assert!(!requests_for(&overlays, &mut visits).underlay);
    overlays[0].initial_state.visible = true;
    overlays[4].initial_state.depth_test = true;
    assert!(!requests_for(&overlays, &mut visits).underlay);
    overlays[4].initial_state.depth_test = false;
    overlays[0].kind = SongLuaOverlayKind::ActorFrameTexture {
        capture_name: "ScreenCapture".to_string(),
        alpha_buffer: true,
        float_buffer: false,
        depth_buffer: false,
        capture_size: Some([854.0, 480.0]),
    };
    assert!(!requests_for(&overlays, &mut visits).underlay);
}

fn test_source_actor() -> Actor {
    Actor::Frame {
        align: [0.0, 0.0],
        offset: [0.0, 0.0],
        size: [SizeSpec::Fill, SizeSpec::Fill],
        children: Vec::new(),
        background: None,
        z: 0,
    }
}

fn test_order_overlay(
    kind: SongLuaOverlayKind,
    parent_index: Option<usize>,
    draw_order: i32,
) -> SongLuaOverlayActor {
    SongLuaOverlayActor {
        kind,
        name: None,
        parent_index,
        initial_state: SongLuaOverlayState {
            draw_order,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    }
}

fn test_skewed_overlay_point(
    center: [f32; 2],
    local: [f32; 2],
    skew_x: f32,
    skew_y: f32,
) -> [f32; 2] {
    let y = skew_y.mul_add(local[0], local[1]);
    let x = skew_x.mul_add(y, local[0]);
    [center[0] + x, center[1] + y]
}

fn test_transform_point(matrix: Matrix4, local: [f32; 2]) -> [f32; 2] {
    let point = matrix * Vector4::new(local[0], local[1], 0.0, 1.0);
    [point.x, point.y]
}

fn first_textured_mesh_transform(actors: &[Actor]) -> Matrix4 {
    actors
        .iter()
        .find_map(|actor| match actor {
            Actor::TexturedMesh {
                local_transform, ..
            } => Some(*local_transform),
            Actor::Frame { children, .. } => children.iter().find_map(|child| match child {
                Actor::TexturedMesh {
                    local_transform, ..
                } => Some(*local_transform),
                _ => None,
            }),
            _ => None,
        })
        .expect("expected textured mesh actor")
}

trait SongLuaActorListTestExt {
    fn expect_actor(self, message: &str) -> Actor;
    fn expect_actors(self, message: &str) -> SongLuaActorList;
}

impl SongLuaActorListTestExt for Option<SongLuaActorList> {
    fn expect_actor(self, message: &str) -> Actor {
        let mut actors = self.expect_actors(message);
        assert_eq!(
            actors.len(),
            1,
            "{message}: expected one actor, got {}",
            actors.len()
        );
        actors.remove(0)
    }

    fn expect_actors(self, message: &str) -> SongLuaActorList {
        self.unwrap_or_else(|| panic!("{message}"))
    }
}

#[test]
fn song_lua_note_field_proxy_source_preserves_camera_transform() {
    let segments = [Arc::<[Actor]>::from([
        Actor::CameraPush {
            view_proj: Matrix4::IDENTITY,
        },
        test_source_actor(),
        Actor::CameraPop,
    ])];
    let mut out = Vec::new();

    append_song_lua_player_transform(
        segments.iter().flat_map(|segment| segment.iter().cloned()),
        std::iter::empty(),
        3,
        0,
        true,
        &mut out,
        0,
        [1.0; 4],
        None,
        screen_center_x(),
        screen_center_x(),
        screen_center_y(),
        0.0,
        0.0,
        0.0,
        0.5,
        0.0,
        1.0,
        1.0,
        1.0,
        0.0,
        Matrix4::IDENTITY,
        None,
    );

    let Some(Actor::CameraPush { view_proj }) = out.first() else {
        panic!("expected transformed notefield camera");
    };
    let point = test_transform_point(*view_proj, [0.0, -20.0]);
    assert!((point[0] - 10.0).abs() <= 0.000_1);
    assert!((point[1] + 20.0).abs() <= 0.000_1);
}

#[test]
fn song_lua_proxy_active_players_requires_a_render_source() {
    let overlays = vec![test_proxy_overlay(0)];
    let overlay_states = vec![SongLuaOverlayState::default()];
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let empty_sources = [
        SongLuaPlayerProxySources::default(),
        SongLuaPlayerProxySources::default(),
    ];

    assert_eq!(
        song_lua_proxy_active_players_indexed(&overlays, &overlay_states, &empty_sources, &index,),
        [false, false]
    );

    let source = vec![Arc::<[Actor]>::from(vec![test_source_actor()])];
    let sources = [
        SongLuaPlayerProxySources {
            player: Some(SongLuaProxySource::new(source.as_slice())),
            ..SongLuaPlayerProxySources::default()
        },
        SongLuaPlayerProxySources::default(),
    ];
    assert_eq!(
        song_lua_proxy_active_players_indexed(&overlays, &overlay_states, &sources, &index),
        [true, false]
    );
}

#[test]
fn song_lua_proxy_requests_ignore_unreferenced_capture_children() {
    let overlays = vec![
        test_capture_overlay("cap"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Player { player_index: 0 }),
    ];
    let overlay_states = vec![SongLuaOverlayState::default(); overlays.len()];
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let requests =
        song_lua_proxy_requests_indexed(&overlays, &overlay_states, &index, &mut visit_scratch);

    assert!(!requests.players[0].player);
    assert!(!requests.players[0].note_field);
    assert!(!requests.players[0].judgment);
    assert!(!requests.players[0].combo);
    assert!(!requests.underlay);
    assert!(!requests.overlay);
}

#[test]
fn song_lua_proxy_requests_follow_visible_aft_capture_usage() {
    let overlays = vec![
        test_capture_overlay("cap"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Judgment { player_index: 0 }),
        test_direct_aft_overlay("cap"),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let requests =
        song_lua_proxy_requests_indexed(&overlays, &overlay_states, &index, &mut visit_scratch);

    assert!(!requests.players[0].player);
    assert!(!requests.players[0].note_field);
    assert!(requests.players[0].judgment);
    assert!(!requests.players[0].combo);
}

#[test]
fn song_lua_proxy_analysis_separates_root_and_captured_judgment() {
    let root = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Judgment { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let overlays = vec![
        root,
        test_capture_overlay("cap"),
        test_capture_proxy_child(1, SongLuaProxyTarget::Judgment { player_index: 0 }),
        test_direct_aft_overlay("cap"),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let analysis = song_lua_proxy_request_analysis_indexed(
        &overlays,
        &overlay_states,
        &index,
        &mut visit_scratch,
    );

    assert_eq!(analysis.root_judgments, [1, 0]);
    assert!(analysis.all.players[0].judgment);
    assert!(analysis.captured.players[0].judgment);
}

#[test]
fn song_lua_proxy_analysis_separates_root_and_captured_combo() {
    let root = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Combo { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let overlays = vec![
        root,
        test_capture_overlay("cap"),
        test_capture_proxy_child(1, SongLuaProxyTarget::Combo { player_index: 0 }),
        test_direct_aft_overlay("cap"),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let analysis = song_lua_proxy_request_analysis_indexed(
        &overlays,
        &overlay_states,
        &index,
        &mut visit_scratch,
    );

    assert_eq!(analysis.root_combos, [1, 0]);
    assert!(analysis.all.players[0].combo);
    assert!(analysis.captured.players[0].combo);
}

#[test]
fn song_lua_aft_collects_mixed_visual_capture_requests() {
    let overlays = vec![
        test_capture_overlay("cap"),
        test_capture_proxy_child(0, SongLuaProxyTarget::NoteField { player_index: 0 }),
        SongLuaOverlayActor {
            kind: SongLuaOverlayKind::Quad,
            name: None,
            parent_index: Some(0),
            initial_state: SongLuaOverlayState {
                size: Some([8.0, 8.0]),
                ..SongLuaOverlayState::default()
            },
            message_commands: Vec::new(),
        },
        test_aft_overlay("cap", true),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let analysis = song_lua_proxy_request_analysis_indexed(
        &overlays,
        &overlay_states,
        &index,
        &mut visit_scratch,
    );

    assert!(analysis.captured.players[0].note_field);
    assert_eq!(index.direct_proxy_capacity(&overlays), 0);
}

#[test]
fn song_lua_aft_collects_transformed_capture_requests() {
    let overlays = vec![
        test_capture_overlay("cap"),
        test_capture_proxy_child(0, SongLuaProxyTarget::NoteField { player_index: 0 }),
        test_aft_overlay("cap", true),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let analysis = song_lua_proxy_request_analysis_indexed(
        &overlays,
        &overlay_states,
        &index,
        &mut visit_scratch,
    );

    assert!(analysis.captured.players[0].note_field);
}

#[test]
fn song_lua_direct_proxy_capacity_counts_every_root_destination() {
    let root = |target| SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy { target },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let overlays = vec![
        root(SongLuaProxyTarget::Player { player_index: 0 }),
        root(SongLuaProxyTarget::Combo { player_index: 0 }),
        root(SongLuaProxyTarget::Combo { player_index: 0 }),
        root(SongLuaProxyTarget::Judgment { player_index: 0 }),
        test_capture_overlay("cap"),
        test_capture_proxy_child(4, SongLuaProxyTarget::NoteField { player_index: 0 }),
        test_aft_overlay("cap", true),
    ];
    let index = SongLuaProxyRequestIndex::new(&overlays);

    assert_eq!(index.direct_proxy_capacity(&overlays), 6);
}

#[test]
fn song_lua_proxy_analysis_separates_root_and_captured_player() {
    let root_player = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Player { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let overlays = vec![
        root_player,
        test_capture_overlay("cap"),
        test_capture_proxy_child(1, SongLuaProxyTarget::Player { player_index: 0 }),
        test_aft_overlay("cap", true),
    ];
    let states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visits = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let analysis = song_lua_proxy_request_analysis_indexed(&overlays, &states, &index, &mut visits);

    assert_eq!(analysis.root_players, [1, 0]);
    assert!(analysis.captured.players[0].player);
    assert_eq!(index.direct_proxy_capacity(&overlays), 3);
}

#[test]
fn song_lua_root_note_field_can_replace_player_from_direct_source() {
    let overlays = vec![SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::NoteField { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    }];
    let overlay_states = vec![SongLuaOverlayState::default()];
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let analysis = song_lua_proxy_request_analysis_indexed(
        &overlays,
        &overlay_states,
        &index,
        &mut visit_scratch,
    );
    assert_eq!(analysis.root_note_fields, [1, 0]);
    assert!(!analysis.captured.players[0].note_field);

    let sources = [
        SongLuaPlayerProxySources {
            direct_note_field: true,
            ..SongLuaPlayerProxySources::default()
        },
        SongLuaPlayerProxySources::default(),
    ];
    assert_eq!(
        song_lua_replacement_active_players_indexed(
            &overlays,
            &overlay_states,
            &sources,
            &index,
            &mut visit_scratch,
        ),
        [true, false]
    );
}

#[test]
fn song_lua_direct_proxies_record_exact_overlay_insertions() {
    let quad = || SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            size: Some([8.0, 8.0]),
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let judgment_proxy = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Judgment { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            x: 100.0,
            y: 80.0,
            diffuse: [0.5, 0.75, 1.0, 0.8],
            blend: SongLuaOverlayBlendMode::Add,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let field_proxy = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::NoteField { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            x: 64.0,
            y: 48.0,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let combo_proxy = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Combo { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            x: 320.0,
            y: 120.0,
            diffuse: [1.0, 0.5, 0.25, 0.75],
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let second_combo_proxy = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy {
            target: SongLuaProxyTarget::Combo { player_index: 0 },
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            x: 420.0,
            y: 180.0,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let overlays = vec![
        quad(),
        field_proxy,
        quad(),
        judgment_proxy,
        combo_proxy,
        quad(),
        second_combo_proxy,
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let proxy_sources = SongLuaScreenProxySources {
        direct_note_fields: [
            Some(SongLuaDirectProxySource {
                draws: SongLuaDirectDraws::Field,
                draw_start: 5,
                draw_end: 9,
                target: [160.0, 240.0],
                tint: [1.0; 4],
                camera: Some(Matrix4::IDENTITY),
                player_camera: None,
            }),
            None,
        ],
        direct_judgments: [
            Some(SongLuaDirectProxySource {
                draws: SongLuaDirectDraws::Judgment,
                draw_start: 2,
                draw_end: 4,
                target: [213.0, 240.0],
                tint: [1.0; 4],
                camera: None,
                player_camera: None,
            }),
            None,
        ],
        direct_combos: [
            Some(SongLuaDirectProxySource {
                draws: SongLuaDirectDraws::Combo,
                draw_start: 0,
                draw_end: 1,
                target: [213.0, 240.0],
                tint: [1.0; 4],
                camera: None,
                player_camera: None,
            }),
            None,
        ],
        ..SongLuaScreenProxySources::default()
    };
    let mut order_cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut topology_index = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut out = Vec::new();
    let mut direct = SongLuaDirectProxies::with_capacity(4);
    let mut order_scratch = Vec::new();
    let mut capture_states = Vec::new();
    let mut capture_order_scratch = Vec::new();
    let mut aft_capture_scratch = SongLuaAftCaptureScratch::new(&overlays, &topology_index);
    let mut projected_mesh_scratch = song_lua_projected_mesh_scratch_for(&overlays);

    let mut targets = Vec::new();
    push_song_lua_layer_actors(
        &mut out,
        &mut targets,
        &overlays,
        &mut order_cache,
        &mut topology_index,
        &overlay_states,
        &overlay_states,
        SongLuaOverlayState::default(),
        None,
        &mut Vec::new(),
        None,
        &proxy_sources,
        Some(&mut direct),
        None,
        &AssetManager::new(),
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
        &mut order_scratch,
        &mut capture_states,
        &mut capture_order_scratch,
        &mut aft_capture_scratch,
        &mut projected_mesh_scratch,
        SONG_LUA_FOREGROUND_DEPTH,
    );

    assert_eq!(out.len(), 3);
    assert_eq!(direct.len(), 4);
    let field = direct.entries[0];
    assert_eq!(field.actor_insert, 1);
    assert_eq!(field.player, 0);
    assert_eq!(field.draws, SongLuaDirectDraws::Field);
    assert_eq!((field.draw_start, field.draw_end), (5, 9));
    assert_eq!(field.offset, [-96.0, -192.0]);
    assert_eq!(field.camera, Some(Matrix4::IDENTITY));
    let judgment = direct.entries[1];
    assert_eq!(judgment.actor_insert, 2);
    assert_eq!(judgment.player, 0);
    assert_eq!(judgment.draws, SongLuaDirectDraws::Judgment);
    assert_eq!((judgment.draw_start, judgment.draw_end), (2, 4));
    assert_eq!(judgment.offset, [-113.0, -160.0]);
    assert_eq!(
        judgment.style,
        FlatProxyStyle::new([1.0; 4], [0.5, 0.75, 1.0, 0.8], None)
    );
    assert_eq!(judgment.blend, BlendMode::Add);
    let combo = direct.entries[2];
    assert_eq!(combo.actor_insert, 2);
    assert_eq!(combo.player, 0);
    assert_eq!(combo.draws, SongLuaDirectDraws::Combo);
    assert_eq!((combo.draw_start, combo.draw_end), (0, 1));
    assert_eq!(combo.offset, [107.0, -120.0]);
    assert_eq!(
        combo.style,
        FlatProxyStyle::new([1.0; 4], [1.0, 0.5, 0.25, 0.75], None)
    );
    let second_combo = direct.entries[3];
    assert_eq!(second_combo.actor_insert, 3);
    assert_eq!(second_combo.player, 0);
    assert_eq!(second_combo.draws, SongLuaDirectDraws::Combo);
    assert_eq!((second_combo.draw_start, second_combo.draw_end), (0, 1));
    assert_eq!(second_combo.offset, [207.0, -60.0]);
}

#[test]
fn song_lua_proxy_requests_hide_captured_screen_layers() {
    let overlays = vec![
        test_capture_overlay("screen"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Underlay { hidden: true }),
        test_capture_proxy_child(0, SongLuaProxyTarget::Overlay { hidden: true }),
        test_aft_overlay("screen", true),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let requests =
        song_lua_proxy_requests_indexed(&overlays, &overlay_states, &index, &mut visit_scratch);

    assert!(requests.underlay);
    assert!(requests.overlay);
    assert!(requests.hide_underlay);
    assert!(requests.hide_overlay);
}

#[test]
fn song_lua_proxy_requests_skip_hidden_aft_capture_usage() {
    let overlays = vec![
        test_capture_overlay("cap"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Combo { player_index: 0 }),
        test_aft_overlay("cap", false),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    let requests =
        song_lua_proxy_requests_indexed(&overlays, &overlay_states, &index, &mut visit_scratch);

    assert!(!requests.players[0].combo);
}

#[test]
fn song_lua_capture_marks_handle_nested_duplicates_and_cycles() {
    let mut nested = test_aft_overlay("capture-b", true);
    nested.parent_index = Some(0);
    let mut cycle = test_aft_overlay("capture-a", true);
    cycle.parent_index = Some(1);
    let overlays = vec![
        test_capture_overlay("capture-a"),
        test_capture_overlay("capture-b"),
        nested,
        test_capture_proxy_child(1, SongLuaProxyTarget::NoteField { player_index: 0 }),
        cycle,
        test_aft_overlay("capture-a", true),
        test_aft_overlay("capture-a", true),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());

    for _ in 0..2 {
        let requests =
            song_lua_proxy_requests_indexed(&overlays, &overlay_states, &index, &mut visit_scratch);
        assert!(requests.players[0].note_field);
    }

    let source = vec![Arc::<[Actor]>::from(vec![test_source_actor()])];
    let sources = [
        SongLuaPlayerProxySources {
            note_field: Some(SongLuaProxySource::new(source.as_slice())),
            ..SongLuaPlayerProxySources::default()
        },
        SongLuaPlayerProxySources::default(),
    ];
    assert_eq!(
        song_lua_replacement_active_players_indexed(
            &overlays,
            &overlay_states,
            &sources,
            &index,
            &mut visit_scratch,
        ),
        [true, false]
    );
}

#[test]
fn aft_proxy_requests_follow_creation_and_texture_binding() {
    let overlays = vec![
        test_capture_overlay("Capture"),
        test_capture_proxy_child(0, SongLuaProxyTarget::NoteField { player_index: 0 }),
        test_aft_overlay("Capture", true),
        test_aft_overlay("capture", true),
    ];
    let mut states: Vec<_> = overlays.iter().map(|actor| actor.initial_state).collect();
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());
    for (created, bound) in [(false, true), (true, true), (true, false)] {
        states[0].aft_created = created;
        states[2].sprite_texture = bound;
        let requests = song_lua_proxy_requests_indexed(&overlays, &states, &index, &mut scratch);
        assert_eq!(requests.players[0].note_field, created && bound);
    }
}

#[test]
fn song_lua_proxy_index_finds_nested_player_replacement() {
    let overlays = vec![
        test_capture_overlay("PlayerCapture"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Player { player_index: 0 }),
        test_aft_overlay("playercapture", true),
    ];
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let source = vec![Arc::<[Actor]>::from(vec![test_source_actor()])];
    let sources = [
        SongLuaPlayerProxySources {
            player: Some(SongLuaProxySource::new(source.as_slice())),
            ..SongLuaPlayerProxySources::default()
        },
        SongLuaPlayerProxySources::default(),
    ];
    let index = SongLuaProxyRequestIndex::new(&overlays);
    let mut visit_scratch = SongLuaCaptureVisitScratch::with_capacity(overlays.len());

    assert_eq!(
        song_lua_replacement_active_players_indexed(
            &overlays,
            &overlay_states,
            &sources,
            &index,
            &mut visit_scratch,
        ),
        [true, false]
    );
}

#[test]
fn aft_resets_static_and_dynamic_camera_scopes() {
    for dynamic in [false, true] {
        for inner_fov in [None, Some(25.0)] {
            let mut outer = test_order_overlay(SongLuaOverlayKind::ActorFrame, None, 0);
            outer.initial_state.fov = Some(50.0);
            let mut capture = test_capture_overlay("camera-target");
            capture.parent_index = Some(0);
            capture.initial_state.fov = Some(80.0);
            let mut inner = test_order_overlay(SongLuaOverlayKind::ActorFrame, Some(1), 0);
            inner.initial_state.fov = inner_fov;
            if dynamic {
                inner.message_commands = vec![test_message_command(SongLuaOverlayStateDelta {
                    fov: Some(25.0),
                    ..SongLuaOverlayStateDelta::default()
                })];
            }
            let overlays = vec![
                outer,
                capture,
                inner,
                test_order_overlay(SongLuaOverlayKind::Actor, Some(1), 0),
                test_order_overlay(SongLuaOverlayKind::Actor, Some(2), 0),
                test_order_overlay(SongLuaOverlayKind::Actor, Some(0), 0),
            ];
            let states = overlays
                .iter()
                .map(|overlay| overlay.initial_state)
                .collect::<Vec<_>>();
            let topology = SongLuaOverlayTopologyIndex::new(&overlays);
            assert_eq!(topology.dynamic_camera_scope, dynamic);
            for (index, fov) in [(3, None), (4, inner_fov), (5, Some(50.0))] {
                assert_eq!(
                    topology
                        .camera_state(&states, index)
                        .and_then(|state| state.fov),
                    fov
                );
                assert_eq!(
                    song_lua_overlay_camera_state(&overlays, &states, overlays[index].parent_index)
                        .and_then(|state| state.fov),
                    fov
                );
            }
            assert_eq!(song_lua_capture_root_state(states[1]).fov, None);
        }
    }
}

#[test]
fn song_lua_dynamic_camera_scope_tracks_nested_state() {
    let mut outer = test_order_overlay(SongLuaOverlayKind::ActorFrame, None, 0);
    outer.initial_state.fov = Some(50.0);
    let mut inner = test_order_overlay(SongLuaOverlayKind::ActorFrame, Some(0), 0);
    inner.message_commands = vec![test_message_command(SongLuaOverlayStateDelta {
        fov: Some(25.0),
        ..SongLuaOverlayStateDelta::default()
    })];
    let overlays = vec![
        outer,
        inner,
        test_order_overlay(SongLuaOverlayKind::Actor, Some(1), 0),
    ];
    let mut states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    assert!(topology.dynamic_camera_scope);
    assert_eq!(
        topology
            .camera_state(&states, 2)
            .and_then(|state| state.fov),
        Some(50.0),
    );

    states[1].fov = Some(25.0);
    assert_eq!(
        topology
            .camera_state(&states, 2)
            .and_then(|state| state.fov),
        Some(25.0),
    );
}

#[test]
fn song_lua_overlay_center_coords_stay_centered_under_actorframe() {
    let parent = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let child = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let composed = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        parent,
        child,
        854.0,
        480.0,
        [0.0; 2],
    );
    assert_eq!(composed.x, 427.0);
    assert_eq!(composed.y, 240.0);
}

#[test]
fn song_lua_overlay_root_actorframe_keeps_absolute_center_child() {
    let parent = SongLuaOverlayState::default();
    let child = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let composed = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        parent,
        child,
        854.0,
        480.0,
        [0.0; 2],
    );
    assert_eq!(composed.x, 427.0);
    assert_eq!(composed.y, 240.0);
}

#[test]
fn song_lua_overlay_local_offsets_still_compose_from_centered_actorframe() {
    let parent = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let child = SongLuaOverlayState {
        x: -180.0,
        y: 0.0,
        ..SongLuaOverlayState::default()
    };
    let composed = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        parent,
        child,
        854.0,
        480.0,
        [0.0; 2],
    );
    assert_eq!(composed.x, 247.0);
    assert_eq!(composed.y, 240.0);
}

#[test]
fn song_lua_overlay_composes_independent_parent_and_child_vibration() {
    let parent = SongLuaOverlayState {
        vibrate: true,
        effect_magnitude: [20.0, 12.0, 4.0],
        vibrate_input: Some([0.5, -0.25, 1.0]),
        zoom: 2.0,
        basezoom: 3.0,
        ..SongLuaOverlayState::default()
    };
    let child = SongLuaOverlayState {
        vibrate: true,
        effect_magnitude: [5.0, 6.0, 7.0],
        vibrate_input: Some([-1.0, 0.5, 0.25]),
        zoom: 0.5,
        ..SongLuaOverlayState::default()
    };
    let composed = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        parent,
        child,
        854.0,
        480.0,
        [0.0; 2],
    );
    // Parent jitter uses its own zoom, excluding base zoom. Child jitter uses
    // the child's zoom and is then transformed by the full parent scale.
    assert_eq!([composed.x, composed.y, composed.z], [5.0, 3.0, 13.25]);
    assert!(!composed.vibrate);
    assert!(composed.vibrate_input.is_none());
    let second = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        parent,
        SongLuaOverlayState {
            x: 10.0,
            ..Default::default()
        },
        854.0,
        480.0,
        [0.0; 2],
    );
    assert_eq!([second.x, second.y, second.z], [80.0, -6.0, 8.0]);
}

#[test]
fn song_lua_vibration_uses_destination_zoom_and_samples_only_once() {
    let local = SongLuaOverlayState {
        x: 100.0,
        y: 120.0,
        z: 2.0,
        zoom: 1.25,
        basezoom: 4.0,
        vibrate: true,
        effect_magnitude: [7.0, 11.0, 3.0],
        vibrate_input: Some([0.25, -0.5, 1.0]),
        vibrate_zoom: Some(2.0),
        ..Default::default()
    };
    let drawn = song_lua_pre_draw_state(local, [0.0; 2]);
    assert_eq!([drawn.x, drawn.y, drawn.z], [103.5, 109.0, 8.0]);
    let repeated = song_lua_pre_draw_state(drawn, [0.0; 2]);
    assert_eq!(
        [repeated.x, repeated.y, repeated.z],
        [drawn.x, drawn.y, drawn.z]
    );
    assert!(
        local.vibrate,
        "draw evaluation must not mutate the Lua pose"
    );
}

#[test]
fn song_lua_overlay_nested_center_survives_parent_zoom_and_rotation() {
    let outer = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let inner = SongLuaOverlayState {
        zoom: 1.5,
        rot_z_deg: 67.0,
        ..SongLuaOverlayState::default()
    };
    let inner = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        outer,
        inner,
        854.0,
        480.0,
        [0.0; 2],
    );
    let circle = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        inner,
        SongLuaOverlayState::default(),
        854.0,
        480.0,
        [0.0; 2],
    );

    assert!((circle.x - 427.0).abs() <= 0.000_1);
    assert!((circle.y - 240.0).abs() <= 0.000_1);
}

#[test]
fn song_lua_overlay_rotation_matches_rage_matrix_xyz() {
    let x_axis = song_lua_overlay_local_transform([0.0, 90.0, 0.0], 0.0, 0.0)
        * Vector4::new(1.0, 0.0, 0.0, 1.0);
    assert!(x_axis.x.abs() <= 0.000_1);
    assert!((x_axis.z - 1.0).abs() <= 0.000_1);

    let y_axis = song_lua_overlay_local_transform([90.0, 0.0, 0.0], 0.0, 0.0)
        * Vector4::new(0.0, 1.0, 0.0, 1.0);
    assert!(y_axis.y.abs() <= 0.000_1);
    assert!((y_axis.z + 1.0).abs() <= 0.000_1);

    let z_axis = song_lua_overlay_local_transform([0.0, 0.0, 90.0], 0.0, 0.0)
        * Vector4::new(1.0, 0.0, 0.0, 1.0);
    assert!(z_axis.x.abs() <= 0.000_1);
    assert!((z_axis.y - 1.0).abs() <= 0.000_1);

    let [rx, ry, rz] = [40.0_f32, 30.0, 17.0].map(f32::to_radians);
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let point = Vector4::new(123.0, -45.0, 19.0, 1.0);
    // This is RageMatrixRotationXYZ plus RageVec4TransformCoord, copied as
    // equations so a combined-axis order regression cannot pass unnoticed.
    let rage = Vector4::new(
        (cz * cy) * point.x + (-sz * cy) * point.y + (-sy) * point.z,
        (cz * sy * sx + sz * cx) * point.x
            + (-sz * sy * sx + cz * cx) * point.y
            + (cy * sx) * point.z,
        (cz * sy * cx - sz * sx) * point.x
            + (-sz * sy * cx - cz * sx) * point.y
            + (cy * cx) * point.z,
        1.0,
    );
    let actual = song_lua_overlay_local_transform([40.0, 30.0, 17.0], 0.0, 0.0) * point;
    assert!((actual - rage).abs().max_element() <= 0.000_1);
}

#[test]
fn song_lua_overlay_perspective_keeps_logical_center_fixed() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let camera = SongLuaOverlayState {
        fov: Some(120.0),
        ..SongLuaOverlayState::default()
    };
    let view_proj = song_lua_overlay_view_proj(camera, 854.0, 480.0)
        .expect("positive FOV should produce a projection");
    let projected = song_lua_project_overlay_point(view_proj, [427.0, 240.0, 0.0])
        .expect("logical center should be projectable");

    assert!((projected[0] - 0.5 * screen_width()).abs() <= 0.000_1);
    assert!((projected[1] - 0.5 * screen_height()).abs() <= 0.000_1);
}

#[test]
fn song_lua_zero_fov_resets_parent_camera() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    // RageDisplay::LoadMenuPerspective(0) loads identity view and native
    // orthographic projection with the -1000..1000 depth range.
    let camera = SongLuaOverlayState {
        fov: Some(0.0),
        vanishpoint: Some([17.0, 29.0]),
        ..SongLuaOverlayState::default()
    };
    let view_proj =
        song_lua_overlay_view_proj(camera, 854.0, 480.0).expect("explicit orthographic camera");
    assert_eq!(view_proj.0, Matrix4::IDENTITY);
    let clip = view_proj.1 * Vector4::new(320.0, 180.0, 125.0, 1.0);
    assert_eq!(clip.w, 1.0);
    assert!((clip.z + 0.125).abs() < 1e-7);
    let point =
        song_lua_project_overlay_point(view_proj, [320.0, 180.0, 125.0]).expect("ortho point");
    assert!((point[0] - 320.0).abs() < 0.0001);
    assert!((point[1] - 180.0).abs() < 0.0001);
    for fov in [-2.0, 0.01, f32::EPSILON / 2.0] {
        let actual = song_lua_overlay_view_proj(
            SongLuaOverlayState {
                fov: Some(fov),
                ..SongLuaOverlayState::default()
            },
            854.0,
            480.0,
        );
        let clamped = song_lua_overlay_view_proj(
            SongLuaOverlayState {
                fov: Some(0.1),
                ..SongLuaOverlayState::default()
            },
            854.0,
            480.0,
        );
        assert_eq!(actual, clamped);
    }
}

#[test]
fn song_lua_projection_preserves_vertices_behind_camera_for_gpu_clipping() {
    let camera = SongLuaOverlayState {
        fov: Some(120.0),
        ..SongLuaOverlayState::default()
    };
    let view_proj = song_lua_overlay_view_proj(camera, 854.0, 480.0)
        .expect("positive FOV should produce a projection");
    let model = Matrix4::from_translation(Vector3::new(427.0, 240.0, 0.0))
        * song_lua_overlay_local_transform([50.0, 20.0, 397.350_98], 0.0, 0.0);
    let local_transform = song_lua_projected_local_transform(view_proj, model, SongLuaOverlayState::default());
    let screen_projection = deadlib_math::Mat4::orthographic_rh_gl(
        0.0,
        screen_width(),
        screen_height(),
        0.0,
        -1.0,
        1.0,
    );
    let corners = [
        Vector4::new(-266.25, -266.25, 0.0, 1.0),
        Vector4::new(266.25, -266.25, 0.0, 1.0),
        Vector4::new(266.25, 266.25, 0.0, 1.0),
        Vector4::new(-266.25, 266.25, 0.0, 1.0),
    ];
    let mut crosses_camera = false;
    for corner in corners {
        let native_clip = view_proj.1 * (view_proj.0 * model) * corner;
        let rendered_clip = screen_projection * local_transform * corner;
        crosses_camera |= native_clip.w <= 0.0;
        assert!((native_clip - rendered_clip).abs().max_element() <= 0.000_2);
    }
    assert!(
        crosses_camera,
        "the Step Your Game Up circle regression must exercise GPU clipping"
    );
}

#[test]
fn song_lua_projection_matches_step_your_game_up_fixture() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let fixtures = workspace_root().join("tests/fixtures/full_song_lua");
    let references: serde_json::Value = serde_json::from_reader(
        std::fs::File::open(fixtures.join("references.json")).expect("reference index"),
    )
    .expect("parse reference index");
    let alias = "tests/fixtures/itgmania-song-lua/Step Your Game Up (Director's Cut)/stepyourgameup.ssc.semantic.json";
    let fixture_path = fixtures.join(references[alias].as_str().expect("projection trace alias"));
    let reader = zstd::stream::read::Decoder::new(
        std::fs::File::open(&fixture_path).expect("open compressed projection trace"),
    )
    .expect("decode projection trace");
    let fixture: serde_json::Value = serde_json::from_reader(reader)
        .unwrap_or_else(|error| panic!("invalid {}: {error}", fixture_path.display()));
    let track = fixture["projected_vertex_tracks"]
        .as_array()
        .and_then(|tracks| {
            tracks.iter().find(|track| {
                track["texture"]
                    .as_str()
                    .is_some_and(|texture| texture.ends_with("tpe3 circ 2.png"))
            })
        })
        .expect("fixture has no projected tpe3 circle");
    let sample = track["samples"]
        .as_array()
        .and_then(|samples| {
            samples.iter().find(|sample| {
                sample[0]
                    .as_f64()
                    .is_some_and(|beat| (beat - 200.0).abs() <= 0.05)
            })
        })
        .expect("fixture has no tpe3 circle sample near beat 200");
    let camera = sample[7].as_array().expect("fixture sample has no camera");
    let camera_state = SongLuaOverlayState {
        fov: Some(camera[0].as_f64().expect("camera FOV is not numeric") as f32),
        vanishpoint: Some([
            camera[1].as_f64().expect("camera X is not numeric") as f32,
            camera[2].as_f64().expect("camera Y is not numeric") as f32,
        ]),
        ..SongLuaOverlayState::default()
    };
    let view_proj = song_lua_overlay_view_proj(camera_state, 854.0, 480.0)
        .expect("fixture camera should be projectable");
    let world = sample[4]
        .as_array()
        .expect("fixture sample has no world vertices");
    let expected_clip = sample[5]
        .as_array()
        .expect("fixture sample has no clip vertices");
    let mut crosses_camera = false;
    for (world, expected) in world.iter().zip(expected_clip) {
        let world = world.as_array().expect("world vertex is not an array");
        let expected = expected.as_array().expect("clip vertex is not an array");
        let actual = view_proj.1
            * (view_proj.0
                * Vector4::new(
                    world[0].as_f64().expect("world X is not numeric") as f32,
                    world[1].as_f64().expect("world Y is not numeric") as f32,
                    world[2].as_f64().expect("world Z is not numeric") as f32,
                    1.0,
                ));
        let expected = Vector4::new(
            expected[0].as_f64().expect("clip X is not numeric") as f32,
            expected[1].as_f64().expect("clip Y is not numeric") as f32,
            expected[2].as_f64().expect("clip Z is not numeric") as f32,
            expected[3].as_f64().expect("clip W is not numeric") as f32,
        );
        crosses_camera |= actual.w <= 0.0;
        assert!((actual - expected).abs().max_element() <= 0.002);
    }
    assert!(
        crosses_camera,
        "fixture no longer exercises near-plane clipping"
    );
}

#[test]
fn active_exact_overlay_ease_overrides_sampled_update_value() {
    let from = deadsync_song_lua::gameplay::song_lua_runtime_overlay_state_delta(
        SongLuaOverlayStateDelta {
            x: Some(-235.0),
            ..SongLuaOverlayStateDelta::default()
        },
    );
    let to = deadsync_song_lua::gameplay::song_lua_runtime_overlay_state_delta(
        SongLuaOverlayStateDelta {
            x: Some(-260.0),
            ..SongLuaOverlayStateDelta::default()
        },
    );
    let eases = [
        deadsync_gameplay::build_song_lua_overlay_ease_window_runtime(
            0,
            1.0,
            3.0,
            3.0,
            None,
            from,
            to,
            Some("linear"),
            None,
            None,
        ),
    ];
    let ranges = [0..1];
    let mut start = SongLuaOverlayState {
        x: 1.0,
        ..SongLuaOverlayState::default()
    };
    reapply_active_song_lua_overlay_runtime_eases_for(1.0, 0, &eases, &ranges, &mut start);
    assert!((start.x + 235.0).abs() <= f32::EPSILON);

    let mut middle = SongLuaOverlayState {
        x: 1.0,
        ..SongLuaOverlayState::default()
    };
    reapply_active_song_lua_overlay_runtime_eases_for(2.0, 0, &eases, &ranges, &mut middle);
    assert!((middle.x + 247.5).abs() <= 0.000_1);
}

#[test]
fn song_lua_overlay_culls_fully_offscreen_sprite_frame() {
    let hidden = SongLuaOverlayState {
        x: 1_014.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let edge = SongLuaOverlayState {
        x: 850.0,
        y: 240.0,
        ..SongLuaOverlayState::default()
    };
    let visible_edge_sliver = SongLuaOverlayState {
        x: 978.8,
        y: 285.6,
        zoom: 0.94,
        ..SongLuaOverlayState::default()
    };
    assert!(song_lua_overlay_sprite_offscreen(
        hidden,
        [288.0, 352.0],
        854.0,
        480.0,
    ));
    assert!(!song_lua_overlay_sprite_offscreen(
        edge,
        [288.0, 352.0],
        854.0,
        480.0,
    ));
    assert!(!song_lua_overlay_sprite_offscreen(
        visible_edge_sliver,
        [288.0, 352.0],
        854.0,
        480.0,
    ));
}

#[test]
fn song_lua_overlay_nested_rotated_skew_keeps_affine_transform() {
    let outer = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        rot_z_deg: -90.0,
        ..SongLuaOverlayState::default()
    };
    let inner = SongLuaOverlayState {
        x: -100.0,
        y: 12.0,
        skew_x: 0.25,
        ..SongLuaOverlayState::default()
    };
    let sprite = SongLuaOverlayState {
        x: 20.0,
        y: 30.0,
        rot_z_deg: 90.0,
        ..SongLuaOverlayState::default()
    };
    let expected_inner_linear =
        song_lua_overlay_linear_2d(outer) * song_lua_overlay_linear_2d(inner);
    let expected_inner_pos = Vector2::new(outer.x, outer.y)
        + song_lua_overlay_linear_2d(outer) * Vector2::new(inner.x, inner.y);
    let expected_sprite_pos =
        expected_inner_pos + expected_inner_linear * Vector2::new(sprite.x, sprite.y);
    let expected_linear = expected_inner_linear * song_lua_overlay_linear_2d(sprite);

    let inner = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        outer,
        inner,
        854.0,
        480.0,
        [0.0; 2],
    );
    let sprite = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        inner,
        sprite,
        854.0,
        480.0,
        [0.0; 2],
    );

    for (actual, expected) in song_lua_overlay_linear_2d(sprite)
        .to_cols_array()
        .into_iter()
        .zip(expected_linear.to_cols_array())
    {
        assert!((actual - expected).abs() <= 0.000_1);
    }
    assert!((sprite.x - expected_sprite_pos.x).abs() <= 0.000_1);
    assert!((sprite.y - expected_sprite_pos.y).abs() <= 0.000_1);
}

#[test]
fn song_lua_overlay_texture_translate_stacks_from_parent() {
    let parent = SongLuaOverlayState {
        texcoord_offset: Some([0.25, 0.5]),
        ..SongLuaOverlayState::default()
    };
    let child = SongLuaOverlayState {
        texcoord_offset: Some([0.125, -0.25]),
        ..SongLuaOverlayState::default()
    };
    let composed = song_lua_overlay_compose_state(
        &SongLuaOverlayKind::ActorFrame,
        parent,
        child,
        854.0,
        480.0,
        [0.0; 2],
    );
    assert_eq!(composed.texcoord_offset, Some([0.375, 0.25]));
}

#[test]
fn song_lua_aft_capture_uses_local_proxy_origin() {
    let root = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorFrame,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState {
            x: 427.0,
            y: 240.0,
            ..SongLuaOverlayState::default()
        },
        message_commands: Vec::new(),
    };
    let mut capture = test_capture_overlay("cap");
    capture.parent_index = Some(0);
    let overlays = vec![
        root,
        capture,
        test_capture_proxy_child(1, SongLuaProxyTarget::Player { player_index: 0 }),
    ];
    let local_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let overlay_states = song_lua_overlay_states_from_local(&overlays, &local_states, 854.0, 480.0);
    assert_eq!(overlay_states[2].x, 427.0);
    assert_eq!(overlay_states[2].y, 240.0);

    let source = vec![Arc::<[Actor]>::from(vec![test_source_actor()])];
    let proxy_sources = SongLuaScreenProxySources {
        players: [
            SongLuaPlayerProxySources {
                player: Some(SongLuaProxySource::new(source.as_slice())),
                ..SongLuaPlayerProxySources::default()
            },
            SongLuaPlayerProxySources::default(),
        ],
        ..SongLuaScreenProxySources::default()
    };
    let mut order_cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    let topology_index = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut capture_states = Vec::new();
    let mut order_scratch = Vec::new();
    let mut projected_mesh_scratch = song_lua_projected_mesh_scratch_for(&overlays);
    let actors = song_lua_capture_children(
        &overlays,
        &overlay_states,
        &local_states,
        &mut order_cache,
        &topology_index,
        &AssetManager::new(),
        1,
        &proxy_sources,
        854.0,
        480.0,
        &mut capture_states,
        &mut order_scratch,
        &mut projected_mesh_scratch,
    );

    match actors.as_slice() {
        [Actor::SharedFrame { offset, tint, .. }] => {
            assert_eq!(*offset, [0.0, 0.0]);
            assert_eq!(*tint, [1.0; 4]);
        }
        other => panic!("expected one direct capture proxy, got {other:?}"),
    }
}

#[test]
fn song_lua_aft_capture_draws_hidden_local_actor_target() {
    let mut target = test_order_overlay(SongLuaOverlayKind::ActorFrame, None, 0);
    target.initial_state.visible = false;
    let mut marker = test_order_overlay(SongLuaOverlayKind::Quad, Some(0), 0);
    marker.initial_state.size = Some([64.0, 32.0]);
    marker.initial_state.diffuse = [0.8, 0.2, 0.1, 0.7];
    let overlays = vec![
        target,
        marker,
        test_capture_overlay("cap"),
        test_capture_proxy_child(2, SongLuaProxyTarget::Actor { overlay_index: 0 }),
    ];
    let local_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let overlay_states = song_lua_overlay_states_from_local(&overlays, &local_states, 640.0, 480.0);
    assert!(!overlay_states[0].visible);
    assert!(!overlay_states[1].visible);

    let mut order_cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    let topology_index = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut capture_states = Vec::new();
    let mut order_scratch = Vec::new();
    let mut projected_mesh_scratch = song_lua_projected_mesh_scratch_for(&overlays);
    let actors = song_lua_capture_children(
        &overlays,
        &overlay_states,
        &local_states,
        &mut order_cache,
        &topology_index,
        &AssetManager::new(),
        2,
        &SongLuaScreenProxySources::default(),
        640.0,
        480.0,
        &mut capture_states,
        &mut order_scratch,
        &mut projected_mesh_scratch,
    );

    let [Actor::SharedFrame { children, .. }] = actors.as_slice() else {
        panic!("expected one local actor proxy, got {actors:?}");
    };
    assert!(matches!(children.as_ref(), [Actor::Sprite { .. }]));
}

#[test]
fn song_lua_hidden_screen_capture_is_not_drawn_twice() {
    let mut hidden_dest = Some(SongLuaActorSegments::new());
    let mut hidden_actors = vec![test_source_actor()];
    song_lua_capture_new_actors(&mut hidden_dest, &mut hidden_actors, 0, None, false);
    assert!(hidden_actors.is_empty());
    assert_eq!(hidden_dest.as_ref().map_or(0, SmallVec::len), 1);

    let mut visible_dest = Some(SongLuaActorSegments::new());
    let mut visible_actors = vec![test_source_actor()];
    song_lua_capture_new_actors(&mut visible_dest, &mut visible_actors, 0, None, true);
    assert!(matches!(
        visible_actors.as_slice(),
        [Actor::SharedFrame { .. }]
    ));
    assert_eq!(visible_dest.as_ref().map_or(0, SmallVec::len), 1);
}

#[test]
fn song_lua_actor_proxy_keeps_overlay_z_layer() {
    let source = vec![Arc::<[Actor]>::from(vec![test_source_actor()])];
    let actor = song_lua_build_proxy_actor(
        SongLuaOverlayState::default(),
        1234,
        source.as_slice(),
        640.0,
        480.0,
    )
    .expect("actor proxy should render with a source");

    let Actor::SharedFrame { z, children, .. } = actor else {
        panic!("expected direct shared proxy actor");
    };
    assert_eq!(z, 1234);
    assert_eq!(children.len(), 1);
}

#[test]
fn song_lua_actor_proxy_zoom_fills_display_sized_aft() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let source = [Arc::<[Actor]>::from([test_source_actor()])];
    let display_width = 1600.0;
    let display_height = 900.0;
    let scale = display_width / 854.0;
    let state = SongLuaOverlayState {
        zoom: scale,
        ..SongLuaOverlayState::default()
    };

    let actor = song_lua_build_proxy_actor_in_space_with_scratch(
        state,
        1234,
        SongLuaProxySource::new(&source),
        854.0,
        480.0,
        display_width,
        display_height,
        None,
    )
    .expect("zoomed ActorProxy should render");
    let Actor::SharedTransform { transform, .. } = actor else {
        panic!("zoomed ActorProxy must preserve its transform");
    };

    let top_left = Vector3::new(-display_width * 0.5, display_height * 0.5, 0.0);
    let source_bottom_right = top_left + Vector3::new(854.0, -480.0, 0.0);
    let transformed_top_left = transform.transform_point3(top_left);
    let transformed_bottom_right = transform.transform_point3(source_bottom_right);
    assert!((transformed_top_left.x - top_left.x).abs() < 0.001);
    assert!((transformed_top_left.y - top_left.y).abs() < 0.001);
    assert!((transformed_bottom_right.x - display_width * 0.5).abs() < 0.001);
    assert!(
        (transformed_bottom_right.y - 480.0f32.mul_add(-scale, display_height * 0.5)).abs() < 0.001
    );
}

#[test]
fn song_lua_actor_proxy_keeps_source_z_inside_proxy_layer() {
    let source = vec![Arc::<[Actor]>::from(vec![Actor::Frame {
        align: [0.0, 0.0],
        offset: [0.0, 0.0],
        size: [SizeSpec::Fill, SizeSpec::Fill],
        children: vec![Actor::Frame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Vec::new(),
            background: None,
            z: 96,
        }],
        background: None,
        z: 83,
    }])];
    let actor = song_lua_build_proxy_actor(
        SongLuaOverlayState::default(),
        1234,
        source.as_slice(),
        640.0,
        480.0,
    )
    .expect("actor proxy should render with a source");

    let Actor::SharedFrame { z, children, .. } = actor else {
        panic!("expected direct shared proxy actor");
    };
    assert_eq!(z, 1234);
    let [Actor::Frame { z, children, .. }] = children.as_ref() else {
        panic!("expected local source frame");
    };
    assert_eq!(*z, 0);
    let [Actor::Frame { z, .. }] = children.as_slice() else {
        panic!("expected local source child frame");
    };
    assert_eq!(*z, 0);
}

#[test]
fn song_lua_actor_proxy_preserves_source_z_order_locally() {
    let mut low = test_source_actor();
    let mut high = test_source_actor();
    if let Actor::Frame { z, .. } = &mut low {
        *z = -20;
    }
    if let Actor::Frame { offset, z, .. } = &mut high {
        *offset = [99.0, 0.0];
        *z = 20;
    }
    let source = vec![Arc::<[Actor]>::from(vec![high, low])];
    let actor = song_lua_build_proxy_actor(
        SongLuaOverlayState::default(),
        1234,
        source.as_slice(),
        640.0,
        480.0,
    )
    .expect("actor proxy should render with a source");

    let Actor::SharedFrame { children, .. } = actor else {
        panic!("expected direct shared proxy actor");
    };
    let [
        Actor::Frame {
            offset: first_offset,
            ..
        },
        Actor::Frame {
            offset: second_offset,
            z,
            ..
        },
    ] = children.as_ref()
    else {
        panic!("expected sorted local source frames");
    };
    assert_eq!(*first_offset, [0.0, 0.0]);
    assert_eq!(*second_offset, [99.0, 0.0]);
    assert_eq!(*z, 0);
    assert_eq!(
        children
            .iter()
            .map(|actor| match actor {
                Actor::Frame { z, .. } => *z,
                other => panic!("expected source frame, got {other:?}"),
            })
            .collect::<Vec<_>>(),
        [0, 0]
    );
}

#[test]
fn song_lua_actor_proxy_flattens_retained_fragment_z() {
    let mut header = test_source_actor();
    let mut filter = test_source_actor();
    if let Actor::Frame { offset, z, .. } = &mut header {
        *offset = [83.0, 0.0];
        *z = 83;
    }
    if let Actor::Frame { offset, z, .. } = &mut filter {
        *offset = [-99.0, 0.0];
        *z = -99;
    }
    let retained = Actor::RetainedFrame {
        align: [0.0, 0.0],
        offset: [0.0, 0.0],
        size: [SizeSpec::Fill, SizeSpec::Fill],
        frame: Arc::new(RetainedActorFrame::new(vec![header, filter])),
        z: 0,
        tint: [1.0; 4],
        blend: None,
        visible: true,
    };
    let source = vec![Arc::<[Actor]>::from(vec![retained])];
    let actor = song_lua_build_proxy_actor(
        SongLuaOverlayState::default(),
        12,
        source.as_slice(),
        640.0,
        480.0,
    )
    .expect("retained source should render through a proxy");

    let Actor::SharedFrame { children, .. } = actor else {
        panic!("expected direct shared proxy actor");
    };
    let [
        Actor::Frame {
            offset: first_offset,
            z: first_z,
            ..
        },
        Actor::Frame {
            offset: second_offset,
            z: second_z,
            ..
        },
    ] = children.as_ref()
    else {
        panic!("expected flattened retained children, got {children:?}");
    };
    assert_eq!(*first_offset, [-99.0, 0.0]);
    assert_eq!(*second_offset, [83.0, 0.0]);
    assert_eq!([*first_z, *second_z], [0, 0]);
}

#[test]
fn song_lua_layer_tint_reaches_live_fragment_actors_like_plain_ones() {
    let sprite = |tint: [f32; 4], shadow: [f32; 4]| {
        deadlib_present::__act_from_builder!((
            xy(1.0, 2.0): zoomto(3.0, 4.0):
            diffuse(tint[0], tint[1], tint[2], tint[3]):
            shadowlengthx(2.0): shadowlengthy(2.0):
            shadowcolor(shadow[0], shadow[1], shadow[2], shadow[3])
        ) deadlib_assets::SpriteBuilder::solid())
    };
    let plain = || {
        vec![
            sprite([1.0, 0.5, 0.25, 0.5], [0.0, 0.0, 0.0, 0.5]),
            Actor::Camera {
                view_proj: Matrix4::IDENTITY,
                children: vec![sprite([0.5; 4], [1.0; 4]), sprite([1.0; 4], [0.0; 4])],
            },
            sprite([0.25; 4], [0.5; 4]),
        ]
    };
    let live = |children: Vec<Actor>| {
        let mut frame = RetainedActorFrame::live();
        RetainedActorFrame::refill(&mut frame, |kept| kept.extend(children));
        RetainedActorFrame::actor(&frame)
    };
    // A fragment inside the camera of another fragment, and one with nothing.
    let mut nested = plain();
    if let Actor::Camera { children, .. } = &mut nested[1] {
        let inner = std::mem::take(children);
        children.push(live(inner));
        children.push(live(Vec::new()));
    }

    let before = sprite([0.75; 4], [0.25; 4]);
    let mut expected = vec![before.clone()];
    expected.extend(plain());
    let mut actual = vec![live(vec![before.clone()]), live(nested)];
    song_lua_expand_live_frames(&mut actual, 0);
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));

    let style = |actors: &mut Vec<Actor>| {
        for actor in actors {
            song_lua_style_capture_actor_in_place(actor, [0.5, 1.0, 0.25, 0.5], None, 0);
        }
    };
    style(&mut actual);
    style(&mut expected);
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

#[test]
fn song_lua_live_fragment_expansion_keeps_static_fragments_and_earlier_actors() {
    let live = || {
        let mut frame = RetainedActorFrame::live();
        RetainedActorFrame::refill(&mut frame, |kept| kept.push(test_source_actor()));
        RetainedActorFrame::actor(&frame)
    };
    let fixed = Arc::new(RetainedActorFrame::new(vec![test_source_actor()]));
    let mut actors = vec![live(), RetainedActorFrame::actor(&fixed), live()];
    song_lua_expand_live_frames(&mut actors, 1);
    assert!(matches!(
        actors.as_slice(),
        [
            Actor::RetainedFrame { frame: earlier, .. },
            Actor::RetainedFrame { frame: fixed, .. },
            Actor::Frame { .. },
        ] if earlier.is_live() && !fixed.is_live()
    ));
}

#[test]
fn song_lua_actor_proxy_keeps_camera_scope_around_sorted_source() {
    let mut low = test_source_actor();
    let mut high = test_source_actor();
    if let Actor::Frame { z, .. } = &mut low {
        *z = -20;
    }
    if let Actor::Frame { offset, z, .. } = &mut high {
        *offset = [99.0, 0.0];
        *z = 20;
    }
    let source = vec![Arc::<[Actor]>::from(vec![
        Actor::CameraPush {
            view_proj: Matrix4::IDENTITY,
        },
        high,
        low,
        Actor::CameraPop,
    ])];
    let actor = song_lua_build_proxy_actor(
        SongLuaOverlayState::default(),
        1234,
        source.as_slice(),
        640.0,
        480.0,
    )
    .expect("actor proxy should render with a source");

    let Actor::SharedFrame { children, .. } = actor else {
        panic!("expected direct shared proxy actor");
    };
    let [
        Actor::CameraPush { .. },
        Actor::Frame {
            offset: first_offset,
            ..
        },
        Actor::Frame {
            offset: second_offset,
            z,
            ..
        },
        Actor::CameraPop,
    ] = children.as_ref()
    else {
        panic!("expected sorted actors inside original camera scope");
    };
    assert_eq!(*first_offset, [0.0, 0.0]);
    assert_eq!(*second_offset, [99.0, 0.0]);
    assert_eq!(*z, 0);
}

#[test]
fn song_lua_proxy_reserve_tracks_target_size_and_shape() {
    let proxy = |target| SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorProxy { target },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let small = vec![
        proxy(SongLuaProxyTarget::Combo { player_index: 0 }),
        proxy(SongLuaProxyTarget::Overlay { hidden: false }),
    ];
    let note_field = vec![
        proxy(SongLuaProxyTarget::Judgment { player_index: 0 }),
        proxy(SongLuaProxyTarget::NoteField { player_index: 0 }),
    ];
    let player = vec![
        proxy(SongLuaProxyTarget::NoteField { player_index: 0 }),
        proxy(SongLuaProxyTarget::Player { player_index: 0 }),
    ];

    assert_eq!(
        song_lua_proxy_pool_counts(&small, &SongLuaProxyRequestIndex::new(&small)),
        [1, 0, 0, 1]
    );
    assert_eq!(
        song_lua_proxy_pool_counts(&note_field, &SongLuaProxyRequestIndex::new(&note_field)),
        [1, 1, 0, 0]
    );
    assert_eq!(
        song_lua_proxy_pool_counts(&player, &SongLuaProxyRequestIndex::new(&player)),
        [0, 1, 1, 0]
    );

    let mut scratch = SongLuaProxyActorScratch::with_proxy_counts_and_banks(0, [1, 1, 1, 1], 1);
    scratch.begin_frame();
    assert_eq!(
        scratch.reserve_proxy_group(SONG_LUA_PLAYER_PROXY_CLASS),
        Some(SongLuaProxyGroup {
            frame_index: None,
            segment_start: 2,
        })
    );
    assert_eq!(
        scratch.reserve_proxy_group(SONG_LUA_SMALL_PROXY_CLASS),
        Some(SongLuaProxyGroup {
            frame_index: None,
            segment_start: 0,
        })
    );
    assert_eq!(
        scratch.reserve_proxy_group(SONG_LUA_NOTEFIELD_PROXY_CLASS),
        Some(SongLuaProxyGroup {
            frame_index: None,
            segment_start: 1,
        })
    );
    assert_eq!(
        scratch.reserve_proxy_group(SONG_LUA_MULTI_PROXY_CLASS),
        Some(SongLuaProxyGroup {
            frame_index: Some(0),
            segment_start: 3,
        })
    );
    let bank = &scratch.banks[0];
    let segments = &bank.proxy_segments;
    assert_eq!(segments.len(), 8);
    assert_eq!(bank.proxy_frames.len(), 1);
    assert_eq!(
        segments[0].stats().capacity,
        SONG_LUA_SCREEN_CAPTURE_CAPACITY
    );
    assert_eq!(
        segments[1].stats().capacity,
        NOTEFIELD_ACTOR_SCRATCH_CAPACITY
    );
    assert_eq!(segments[2].stats().capacity, PLAYER_ACTOR_SCRATCH_CAPACITY);
    assert!(
        segments[3..]
            .iter()
            .all(|segment| { segment.stats().capacity == SONG_LUA_SCREEN_CAPTURE_CAPACITY })
    );
}

#[test]
fn song_lua_proxy_prewarm_reuses_local_z_camera_storage() {
    let mut low = test_source_actor();
    let mut high = test_source_actor();
    if let Actor::Frame { z, .. } = &mut low {
        *z = -20;
    }
    if let Actor::Frame { offset, z, .. } = &mut high {
        *offset = [99.0, 0.0];
        *z = 20;
    }
    let source = [Arc::<[Actor]>::from(vec![
        Actor::CameraPush {
            view_proj: Matrix4::IDENTITY,
        },
        high,
        low,
        Actor::CameraPop,
    ])];
    let mut scratch = SongLuaProxyActorScratch::with_proxy_counts_and_banks(0, [1, 0, 0, 0], 1);

    for _ in 0..2 {
        scratch.begin_frame();
        let actor = song_lua_build_proxy_actor_with_scratch(
            SongLuaOverlayState::default(),
            1234,
            SongLuaProxySource::new(&source),
            640.0,
            480.0,
            Some(&mut scratch),
        )
        .expect("prewarmed proxy should render");
        let Actor::SharedFrame { z, children, .. } = actor else {
            panic!("expected prewarmed shared proxy frame");
        };
        assert_eq!(z, 1234);
        let [Actor::Frame { children, .. }] = children.as_ref() else {
            panic!("expected reusable normalized source backing");
        };
        let [
            Actor::CameraPush { .. },
            Actor::Frame {
                offset: first_offset,
                z: first_z,
                ..
            },
            Actor::Frame {
                offset: second_offset,
                z: second_z,
                ..
            },
            Actor::CameraPop,
        ] = children.as_slice()
        else {
            panic!("expected camera markers around the sorted local run");
        };
        assert_eq!(*first_offset, [0.0, 0.0]);
        assert_eq!(*second_offset, [99.0, 0.0]);
        assert_eq!([*first_z, *second_z], [0, 0]);
    }

    let bank = &scratch.banks[0];
    assert_eq!(bank.proxy_segments[0].stats().growths, 0);
    assert_eq!(bank.proxy_segments[0].stats().replacements, 0);
}

#[test]
fn song_lua_proxy_prewarm_reuses_segment_join_frame() {
    let source: [Arc<[Actor]>; 3] = std::array::from_fn(|_| Arc::from([Actor::CameraPop]));
    let mut scratch = SongLuaProxyActorScratch::with_proxy_counts_and_banks(0, [0, 0, 0, 1], 1);

    for _ in 0..2 {
        scratch.begin_frame();
        let actor = song_lua_build_proxy_frame_actor_with_scratch(
            SongLuaOverlayState::default(),
            1234,
            SongLuaProxySource::new(&source),
            640.0,
            480.0,
            Some(&mut scratch),
        )
        .expect("prewarmed segmented proxy should render");
        let Actor::SharedFrame { z, children, .. } = actor else {
            panic!("expected prewarmed outer proxy frame");
        };
        assert_eq!(z, 1234);
        assert_eq!(children.len(), source.len());
        assert!(
            children
                .iter()
                .all(|actor| matches!(actor, Actor::SharedFrame { .. }))
        );
    }

    assert_eq!(scratch.banks[0].proxy_frames[0]._replacements, 0);
}

#[test]
fn song_lua_capture_style_tints_sprite_glow() {
    let actor = Actor::Sprite {
        vertex_color_encoding: Default::default(),
        align: [0.5, 0.5],
        offset: [0.0, 0.0],
        world_z: 0.0,
        size: [SizeSpec::Px(16.0), SizeSpec::Px(16.0)],
        source: SpriteSource::Solid,
        tint: [0.8, 0.6, 0.4, 0.5],
        glow: [0.5, 0.25, 1.0, 0.4],
        z: 2,
        cell: None,
        grid: None,
        uv_rect: None,
        visible: true,
        flip_x: false,
        flip_y: false,
        cropleft: 0.0,
        cropright: 0.0,
        croptop: 0.0,
        cropbottom: 0.0,
        fadeleft: 0.0,
        faderight: 0.0,
        fadetop: 0.0,
        fadebottom: 0.0,
        blend: BlendMode::Alpha,
        mask_source: false,
        mask_dest: false,
        rot_x_deg: 0.0,
        rot_y_deg: 0.0,
        rot_z_deg: 0.0,
        skew: [0.0, 0.0],
        local_offset: [0.0, 0.0],
        local_offset_rot_sin_cos: [0.0, 1.0],
        texcoordvelocity: None,
        animate: false,
        state_delay: 0.0,
        scale: [1.0, 1.0],
        shadow_len: [0.0, 0.0],
        shadow_color: [0.2, 0.4, 0.6, 0.5],
        effect: deadlib_present::anim::EffectState::default(),
    };

    let styled =
        song_lua_style_capture_actor(actor, [0.5, 0.25, 0.1, 0.5], Some(BlendMode::Add), 7);

    let Actor::Sprite {
        tint,
        glow,
        shadow_color,
        blend,
        z,
        ..
    } = styled
    else {
        panic!("expected sprite actor");
    };
    assert_eq!(tint, [0.4, 0.15, 0.040_000_003, 0.25]);
    assert_eq!(glow, [0.25, 0.0625, 0.1, 0.2]);
    assert_eq!(shadow_color, [0.1, 0.1, 0.060_000_002, 0.25]);
    assert_eq!(blend, BlendMode::Add);
    assert_eq!(z, 9);
}

#[test]
fn song_lua_capture_style_preserves_shadow_and_styles_child() {
    let actor = Actor::Shadow {
        len: [2.0, -3.0],
        color: [0.8, 0.6, 0.4, 0.5],
        child: Box::new(Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
            tint: [0.8, 0.6, 0.4, 0.5],
            vertices: Arc::from([]),
            visible: true,
            blend: BlendMode::Alpha,
            z: 3,
        }),
    };

    let styled = song_lua_style_capture_actor(actor, [0.5, 0.25, 0.1, 0.5], None, 4);

    let Actor::Shadow { len, color, child } = styled else {
        panic!("expected shadow actor");
    };
    assert_eq!(len, [2.0, -3.0]);
    assert_eq!(color, [0.4, 0.15, 0.040_000_003, 0.25]);
    let Actor::Mesh { tint, z, .. } = child.as_ref() else {
        panic!("expected styled mesh child");
    };
    assert_eq!(*tint, [0.4, 0.15, 0.040_000_003, 0.25]);
    assert_eq!(*z, 7);
}

#[test]
fn song_lua_capture_style_shares_mesh_vertices_and_composes_tint() {
    let vertices = Arc::<[MeshVertex]>::from(vec![MeshVertex {
        pos: [0.0, 0.0],
        color: [0.8, 0.6, 0.4, 0.5],
    }]);
    let actor = Actor::Mesh {
        vertex_color_encoding: Default::default(),
        align: [0.0, 0.0],
        offset: [0.0, 0.0],
        size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
        tint: [0.8, 0.6, 0.4, 0.5],
        vertices: Arc::clone(&vertices),
        visible: true,
        blend: BlendMode::Alpha,
        z: 3,
    };

    let styled = song_lua_style_capture_actor(actor, [0.5, 0.25, 0.1, 0.5], None, 4);

    let Actor::Mesh {
        vertices: styled_vertices,
        tint,
        blend,
        z,
        ..
    } = styled
    else {
        panic!("expected mesh actor");
    };
    assert!(Arc::ptr_eq(&styled_vertices, &vertices));
    assert_eq!(styled_vertices[0].color, [0.8, 0.6, 0.4, 0.5]);
    assert_eq!(tint, [0.4, 0.15, 0.040_000_003, 0.25]);
    assert_eq!(blend, BlendMode::Alpha);
    assert_eq!(z, 7);
}

#[test]
fn song_lua_capture_style_tints_textured_mesh() {
    let actor = Actor::TexturedMesh {
        vertex_color_encoding: Default::default(),
        environment: None,
        align: [0.0, 0.0],
        offset: [0.0, 0.0],
        world_z: 0.0,
        size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
        local_transform: Matrix4::IDENTITY,
        texture: "mesh".into(),
        tint: [0.8, 0.6, 0.4, 0.5],
        glow: [0.5, 0.25, 1.0, 0.4],
        vertices: Arc::from(vec![TexturedMeshVertex::default(); 3]),
        geom_cache_key: INVALID_TMESH_CACHE_KEY,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        uv_tex_shift: [0.0, 0.0],
        depth_test: false,
        depth_write: false,
        depth_test_on_fail: false,
        clear_depth: false,
        clear_depth_after: false,
        cull_mode: deadlib_render_core::CullMode::None,
        visible: true,
        blend: BlendMode::Alpha,
        z: 3,
    };

    let styled = song_lua_style_capture_actor(actor, [0.5, 0.25, 0.1, 0.5], None, 4);

    let Actor::TexturedMesh {
        tint,
        glow,
        blend,
        z,
        ..
    } = styled
    else {
        panic!("expected textured mesh actor");
    };
    assert_eq!(tint, [0.4, 0.15, 0.040_000_003, 0.25]);
    assert_eq!(glow, [0.25, 0.0625, 0.1, 0.2]);
    assert_eq!(blend, BlendMode::Alpha);
    assert_eq!(z, 7);
}

#[test]
fn aft_capture_scratch_prewarms_both_frame_banks() {
    let overlays = vec![
        test_capture_overlay("CaptureAFT"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Player { player_index: 0 }),
        test_aft_overlay("CaptureAFT", true),
    ];
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let scratch = SongLuaAftCaptureScratch::new(&overlays, &topology);
    let banks = scratch.slots[0].as_ref().expect("AFT scratch banks");

    assert_eq!(song_lua_aft_capture_capacity(&overlays, &topology, 0), 5);
    assert!(banks.iter().all(|bank| bank.capacity() >= 5));
    assert!(banks.iter().all(|bank| bank.stats().growths == 0));
}

fn compile_display_size_fixture(display_size: (u32, u32)) -> CompiledSongLua {
    crate::tests::init_paths();
    let simfile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/song_lua/display-size.ssc");
    let song = deadsync_simfile::app_runtime::parse_song_for_test(&simfile, 0.0).unwrap();
    let chart = Arc::new(song.charts[0].clone());
    std::thread::spawn(move || {
        assert_eq!(current_window_px(), (0, 0));
        let prepared = prepare_fixture(
            &song,
            &[chart.clone(), chart],
            [&TimingData::default(); MAX_PLAYERS],
            &std::array::from_fn(|_| profile_data::Profile::default()),
            &[ScrollSpeedSetting::XMod(1.0); MAX_PLAYERS],
            1.0,
            GameplayViewport::design(),
            display_size,
            &GameplaySession::default(),
            &GameplayConfig::default(),
            BackendType::preferred_vulkan(),
        );
        prepared.primary.unwrap().compiled
    })
    .join()
    .unwrap()
}

#[test]
fn song_lua_preload_preserves_display_size_on_worker() {
    for display_size in [(640, 480), (1600, 900), (3840, 1080)] {
        let compiled = compile_display_size_fixture(display_size);
        assert_eq!(
            [compiled.screen_width, compiled.screen_height],
            [854.0, 480.0]
        );
        let captures: Vec<_> = compiled
            .overlays
            .iter()
            .filter(|actor| matches!(actor.kind, SongLuaOverlayKind::ActorFrameTexture { .. }))
            .collect();
        assert_eq!(captures.len(), 3);
        for capture in captures {
            assert_eq!(
                capture.initial_state.size,
                Some([display_size.0 as f32 + 0.75, display_size.1 as f32 + 0.75])
            );
        }
        let output = compiled
            .overlays
            .iter()
            .find(|actor| actor.name.as_deref() == Some("Output"))
            .unwrap();
        assert_eq!(output.initial_state.zoom_x, 854.0 / display_size.0 as f32);
        assert_eq!(output.initial_state.zoom_y, 480.0 / display_size.1 as f32);
    }
}

#[cfg(all(
    target_os = "windows",
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]
#[test]
#[ignore = "requires a Vulkan device and a window system"]
fn song_lua_preloaded_aft_chain_preserves_pixels() {
    let overlays = compile_display_size_fixture((1600, 900)).overlays;
    let metrics = deadlib_present::space::Metrics::centered(854.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    deadlib_present::space::set_current_window_px(1600, 900);
    let mut local: Vec<_> = overlays.iter().map(|a| a.initial_state).collect();
    let mut states = Vec::new();
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut captures = SongLuaAftCaptureScratch::new(&overlays, &topology);
    let mut projected = song_lua_projected_mesh_scratch_for(&overlays);
    let mut actors = Vec::new();
    let mut targets = Vec::new();
    let event_loop = deadlib_window::event_loop::EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap();
    #[allow(deprecated)]
    let window = Arc::new(
        event_loop
            .create_window(
                deadlib_window::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(deadlib_window::dpi::PhysicalSize::new(854, 480)),
            )
            .unwrap(),
    );
    let mut backend = deadlib_render::create_backend(
        BackendType::preferred_vulkan(),
        window,
        metrics.projection(),
        false,
        deadlib_render_core::PresentModePolicy::Immediate,
        false,
        true,
    )
    .unwrap();
    let mut textures = deadlib_render::TextureHandleMap::default();
    textures.insert(
        1,
        backend
            .create_texture(
                &deadlib_assets::white_texture_image().image,
                Default::default(),
            )
            .unwrap(),
    );
    for changed in [false, true] {
        if changed {
            for (index, overlay) in overlays.iter().enumerate() {
                if matches!(overlay.kind, SongLuaOverlayKind::ActorFrameTexture { .. }) {
                    // These requests occur after Create; only preserve remains live.
                    local[index].size = Some([32.0, 16.0]);
                    local[index].aft_preserve = true;
                }
            }
        }
        actors.clear();
        targets.clear();
        song_lua_overlay_states_from_local_all_into(
            &overlays,
            &local,
            854.0,
            480.0,
            &mut states,
            [0.0; 2],
        );
        push_song_lua_layer_actors(
            &mut actors,
            &mut targets,
            &overlays,
            &mut order,
            &topology,
            &local,
            &states,
            SongLuaOverlayState::default(),
            None,
            &mut Vec::new(),
            None,
            &SongLuaScreenProxySources::default(),
            None,
            None,
            &AssetManager::new(),
            854.0,
            480.0,
            0.0,
            0.0,
            0.0,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut captures,
            &mut projected,
            SONG_LUA_FOREGROUND_DEPTH,
        );
        let frame = deadlib_present::compose::build_passes(
            std::iter::once(ActorSegment::new(&actors)),
            &targets,
            [0.2, 0.2, 0.2, 1.0],
            &metrics,
            &deadlib_present::font::FontMap::default(),
            0.0,
            &mut deadlib_present::compose::TextLayoutCache::default(),
            &mut deadlib_present::compose::ComposeScratch::default(),
            &CaptureTextureContext,
            None,
        );
        assert_eq!(frame.render_targets.len(), 3);
        for target in &frame.render_targets {
            assert_eq!((target.width, target.height), (2048, 1024));
            assert_eq!(target.viewport, [1600, 900]);
            assert!(target.float_color);
            assert_eq!(target.preserve, changed);
            assert!(!target.ops.is_empty());
        }
        backend.request_screenshot();
        backend.draw(&frame, &textures, false).unwrap();
        let image = backend.capture_frame().unwrap();
        assert_eq!(image.get_pixel(200, 240).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(650, 240).0, [0, 255, 0, 255]);
    }
}

#[test]
fn song_lua_aft_allocation_controls_passes_and_live_preserve() {
    let mut capture = test_capture_overlay("Frozen");
    let SongLuaOverlayKind::ActorFrameTexture { capture_size, .. } = &mut capture.kind else {
        unreachable!()
    };
    *capture_size = Some([65.0, 33.0]);
    capture.initial_state.size = Some([17.0, 9.0]);
    let overlays = vec![capture, test_aft_overlay("Frozen", true)];
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut captures = SongLuaAftCaptureScratch::new(&overlays, &topology);
    let mut projected = song_lua_projected_mesh_scratch_for(&overlays);
    let mut states: Vec<_> = overlays.iter().map(|actor| actor.initial_state).collect();
    for (created, preserve) in [(false, false), (true, false), (true, true)] {
        states[0].aft_created = created;
        states[0].aft_preserve = preserve;
        let mut actors = Vec::new();
        let mut targets = Vec::new();
        push_song_lua_layer_actors(
            &mut actors,
            &mut targets,
            &overlays,
            &mut order,
            &topology,
            &states,
            &states,
            SongLuaOverlayState::default(),
            None,
            &mut Vec::new(),
            None,
            &SongLuaScreenProxySources::default(),
            None,
            None,
            &AssetManager::new(),
            854.0,
            480.0,
            0.0,
            0.0,
            0.0,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut captures,
            &mut projected,
            SONG_LUA_FOREGROUND_DEPTH,
        );
        assert_eq!(targets.len(), usize::from(created));
        if created {
            assert_eq!(targets[0].viewport, [65, 33]);
            assert_eq!(targets[0].size, [128, 64]);
            assert_eq!(targets[0].logical_size, [65.0, 33.0]);
            assert_eq!(targets[0].preserve, preserve);
            assert!(!actors.is_empty());
        } else {
            assert!(actors.is_empty());
        }
    }
}

#[test]
fn song_lua_aft_passes_keep_capture_dependencies_ordered() {
    let overlays = test_nested_alpha_covering_aft_overlays(2.0);
    let states: Vec<_> = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect();
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut captures = SongLuaAftCaptureScratch::new(&overlays, &topology);
    let mut projected = song_lua_projected_mesh_scratch_for(&overlays);
    let mut actors = Vec::new();
    let mut targets = Vec::with_capacity(2);
    push_song_lua_layer_actors(
        &mut actors,
        &mut targets,
        &overlays,
        &mut order,
        &topology,
        &states,
        &states,
        SongLuaOverlayState::default(),
        None,
        &mut Vec::new(),
        None,
        &SongLuaScreenProxySources::default(),
        None,
        None,
        &AssetManager::new(),
        854.0,
        480.0,
        0.0,
        0.0,
        0.0,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut captures,
        &mut projected,
        SONG_LUA_FOREGROUND_DEPTH,
    );
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].texture_handle, topology.aft_texture_handles[0]);
    assert_eq!(targets[1].texture_handle, topology.aft_texture_handles[5]);
    let frame = deadlib_present::compose::build_passes(
        std::iter::once(ActorSegment::new(&actors)),
        &targets,
        [0.0; 4],
        &deadlib_present::space::Metrics::centered(854.0, 480.0),
        &deadlib_present::font::FontMap::default(),
        0.0,
        &mut deadlib_present::compose::TextLayoutCache::default(),
        &mut deadlib_present::compose::ComposeScratch::default(),
        &deadlib_present::texture::NullTextureContext,
        None,
    );
    assert!(frame.render_targets[1].ops.iter().any(|op| matches!(op,
            deadlib_render_core::DrawOp::Sprite(run) if
                deadlib_render_core::render_target_base_handle(run.texture_handle) == targets[0].texture_handle)));
    assert!(frame.ops.iter().any(|op| matches!(op,
            deadlib_render_core::DrawOp::Sprite(run) if
                deadlib_render_core::render_target_base_handle(run.texture_handle) == targets[1].texture_handle)));
}

#[test]
fn song_lua_coincident_rgb_aft_renders_once_then_samples_three_times() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    deadlib_present::space::set_current_window_px(1600, 900);
    let mut overlays = vec![
        test_capture_overlay("CaptureAFT"),
        test_capture_proxy_child(0, SongLuaProxyTarget::Player { player_index: 0 }),
        test_rgb_aft_overlay("AFTSpriteR", "CaptureAFT", [1.0, 0.0, 0.0, 1.0]),
        test_rgb_aft_overlay("AFTSpriteG", "CaptureAFT", [0.0, 1.0, 0.0, 1.0]),
        test_rgb_aft_overlay("AFTSpriteB", "CaptureAFT", [0.0, 0.0, 1.0, 1.0]),
    ];
    overlays[4].initial_state.texture_filtering = false;
    let overlay_states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    let source = vec![Arc::<[Actor]>::from(vec![test_source_actor()])];
    let proxy_sources = SongLuaScreenProxySources {
        players: [
            SongLuaPlayerProxySources {
                player: Some(SongLuaProxySource::new(source.as_slice())),
                ..SongLuaPlayerProxySources::default()
            },
            SongLuaPlayerProxySources::default(),
        ],
        ..SongLuaScreenProxySources::default()
    };
    let mut order_cache = song_lua_overlay_order_cache_from(&overlays, &[]);
    let mut topology_index = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut out = Vec::new();
    let mut order_scratch = Vec::new();
    let mut capture_states = Vec::new();
    let mut capture_order_scratch = Vec::new();
    let mut aft_capture_scratch = SongLuaAftCaptureScratch::new(&overlays, &topology_index);
    let mut projected_mesh_scratch = song_lua_projected_mesh_scratch_for(&overlays);

    let mut targets = Vec::new();
    push_song_lua_layer_actors(
        &mut out,
        &mut targets,
        &overlays,
        &mut order_cache,
        &mut topology_index,
        &overlay_states,
        &overlay_states,
        SongLuaOverlayState::default(),
        None,
        &mut Vec::new(),
        None,
        &proxy_sources,
        None,
        None,
        &AssetManager::new(),
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
        &mut order_scratch,
        &mut capture_states,
        &mut capture_order_scratch,
        &mut aft_capture_scratch,
        &mut projected_mesh_scratch,
        SONG_LUA_FOREGROUND_DEPTH,
    );

    assert_eq!(out.len(), 3);
    assert_eq!(targets.len(), 1);
    let deadlib_present::actors::RenderTarget {
        texture_handle,
        size,
        viewport,
        logical_size,
        alpha,
        children,
        ..
    } = &targets[0];
    assert_eq!(*size, [1024, 512]);
    assert_eq!(*viewport, [854, 480]);
    assert_eq!(*logical_size, [854.0, 480.0]);
    assert!(!alpha);
    let [Actor::Frame { children, .. }] = children.as_ref() else {
        panic!("expected reusable capture frame");
    };
    let [
        Actor::CameraPush { .. },
        Actor::SharedFrame { blend, tint, .. },
        Actor::CameraPop,
    ] = children.as_slice()
    else {
        panic!("expected direct captured source frame");
    };
    assert_eq!(*blend, Some(BlendMode::Alpha));
    assert_eq!(*tint, [1.0; 4]);
    for (index, actor) in out.iter().enumerate() {
        let Actor::Sprite {
            source: SpriteSource::RenderTarget { handle, .. },
            ..
        } = actor
        else {
            panic!("expected an AFT texture consumer");
        };
        assert_eq!(
            *handle,
            render_target_sample_handle(*texture_handle, index == 2)
        );
    }
}

#[test]
fn song_lua_kenpo_capture_keeps_rotated_notes_and_rgb_split() {
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-actors/kenpo-capture.json"
    )))
    .expect("native capture fixture");
    let metrics = deadlib_present::space::Metrics::centered(854.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let mut overlays = vec![
        test_capture_overlay("CaptureAFT"),
        test_capture_proxy_child(0, SongLuaProxyTarget::NoteField { player_index: 0 }),
        test_capture_proxy_child(0, SongLuaProxyTarget::Judgment { player_index: 0 }),
        test_rgb_aft_overlay("R", "CaptureAFT", [1.0, 0.0, 0.0, 1.0]),
        test_rgb_aft_overlay("G", "CaptureAFT", [0.0, 1.0, 0.0, 1.0]),
        test_rgb_aft_overlay("B", "CaptureAFT", [0.0, 0.0, 1.0, 1.0]),
    ];
    overlays[1].initial_state = SongLuaOverlayState {
        x: 427.0,
        y: 240.0,
        rot_x_deg: 20.0,
        effect_mode: deadlib_present::anim::EffectMode::Wag,
        effect_magnitude: [0.0, 20.0, 0.0],
        effect_period: 1.0,
        ..Default::default()
    };
    overlays[2].initial_state.x = 427.0;
    overlays[2].initial_state.y = 240.0;
    for overlay in &mut overlays[3..] {
        overlay.initial_state.vibrate = true;
        overlay.initial_state.effect_magnitude = [10.0; 3];
    }
    let note = [Arc::<[Actor]>::from([test_capture_quad(
        [650.0, 115.0],
        [64.0; 2],
    )])];
    let judgment = [Arc::<[Actor]>::from([test_capture_quad(
        [427.0, 220.0],
        [120.0, 24.0],
    )])];
    let sources = SongLuaScreenProxySources {
        players: [
            SongLuaPlayerProxySources {
                note_field: Some(SongLuaProxySource::offset(&note, [-427.0, -240.0])),
                judgment: Some(SongLuaProxySource::offset(&judgment, [-427.0, -240.0])),
                ..Default::default()
            },
            SongLuaPlayerProxySources::default(),
        ],
        ..Default::default()
    };
    let states: Vec<_> = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect();
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let mut captures = SongLuaAftCaptureScratch::new(&overlays, &topology);
    let mut projected = song_lua_projected_mesh_scratch_for(&overlays);
    let assets = AssetManager::new();
    let mut text = TextLayoutCache::default();
    let mut compose = ComposeScratch::default();
    // Sample both directions of the final sway, its zero crossings, and
    // multiple RGB vibration frames. ±1 depth clipped this entire note.
    for (sample_index, time) in [0.0, 0.25, 0.5, 0.75, 1.0, 1.25].into_iter().enumerate() {
        let mut actors = Vec::new();
        let mut targets = Vec::new();
        push_song_lua_layer_actors(
            &mut actors,
            &mut targets,
            &overlays,
            &mut order,
            &topology,
            &states,
            &states,
            SongLuaOverlayState::default(),
            None,
            &mut Vec::new(),
            None,
            &sources,
            None,
            None,
            &assets,
            854.0,
            480.0,
            time,
            time,
            time,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut captures,
            &mut projected,
            SONG_LUA_FOREGROUND_DEPTH,
        );
        let frame = deadlib_present::compose::build_passes(
            std::iter::once(ActorSegment::new(&actors)),
            &targets,
            [0.0; 4],
            &metrics,
            &font::FontMap::default(),
            time,
            &mut text,
            &mut compose,
            &CaptureTextureContext,
            None,
        );
        assert_eq!(frame.render_targets.len(), 1);
        let target = &frame.render_targets[0];
        assert_eq!(
            target.sprite_instances.len(),
            2,
            "note and judgment are captured"
        );
        let mut corners = 0;
        for op in &target.ops {
            let deadlib_render_core::DrawOp::Sprite(run) = op else {
                continue;
            };
            let camera = target.cameras[run.camera as usize];
            for sprite in &target.sprite_instances[run.instance_start as usize..]
                [..run.instance_count as usize]
            {
                for [x, y] in [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
                    corners += 1;
                    let clip = camera
                        * Vector4::new(
                            sprite.center[0] + x * sprite.size[0],
                            sprite.center[1] + y * sprite.size[1],
                            sprite.center[2],
                            1.0,
                        );
                    assert!(
                        clip.z.abs() <= clip.w,
                        "capture clipped at {time}: {clip:?}"
                    );
                    assert!(clip.x.abs() < clip.w && clip.y.abs() < clip.w);
                    let name = if sprite.size[0] == 64.0 {
                        "note"
                    } else {
                        "judgment"
                    };
                    let native_actor = native["samples"][sample_index]["actors"]
                        .as_array()
                        .expect("native actors")
                        .iter()
                        .find(|actor| actor["name"] == name)
                        .expect("native note or judgment");
                    let vertices = native_actor["draws"][0]["vertices"]
                        .as_array()
                        .expect("native vertices");
                    assert!(
                        vertices.iter().any(|vertex| (0..4).all(|axis| {
                            (vertex["clip"][axis].as_f64().expect("clip coordinate") as f32
                                - clip[axis])
                                .abs()
                                < 0.000_002
                        })),
                        "{name} clip differs from native at {time}: {clip:?}"
                    );
                }
            }
        }
        assert_eq!(corners, 8, "both native capture sources must be drawn");
        assert_eq!(frame.sprite_instances.len(), 3);
        let rgb = &frame.sprite_instances;
        assert_ne!(rgb[0].center[..2], rgb[1].center[..2]);
        assert_ne!(rgb[1].center[..2], rgb[2].center[..2]);
        assert_ne!(rgb[0].center[..2], rgb[2].center[..2]);
        for (channel, sprite) in rgb.iter().enumerate() {
            assert_eq!(sprite.tint[channel], 1.0);
            assert!(
                sprite.center[2].abs() <= 0.01,
                "RGB sprite escaped the main depth range"
            );
        }
        if time == 0.25 {
            let effected = song_lua_proxy_effect(states[1], time, time, 1);
            assert!(
                (effected.rot_y_deg - 20.0).abs() < 0.0001,
                "proxy wag must execute"
            );
        }
    }
}

struct CaptureTextureContext;

fn test_capture_quad(position: [f32; 2], size: [f32; 2]) -> Actor {
    let mut actor = deadlib_present::dsl::SpriteBuilder::solid();
    actor.align(0.5, 0.5);
    actor.xy(position[0], position[1]);
    actor.size(size[0], size[1]);
    actor.build(0)
}

impl deadlib_present::texture::TextureContext for CaptureTextureContext {
    fn texture_registry_generation(&self) -> u64 {
        1
    }
    fn texture_dims(&self, _: &str) -> Option<deadlib_present::texture::TextureMeta> {
        Some(deadlib_present::texture::TextureMeta { w: 1, h: 1 })
    }
    fn sprite_sheet_dims(&self, _: &str) -> (u32, u32) {
        (1, 1)
    }
    fn texture_handle(&self, _: &str) -> u64 {
        1
    }
}

#[test]
fn song_lua_kenpo_nested_rotation_matches_native_motion() {
    assert_kenpo_motion(false);
}

#[test]
fn song_lua_field_wrappers_match_native_geometry() {
    assert_kenpo_motion(true);
}

fn assert_kenpo_motion(wrapped: bool) {
    let mut native: serde_json::Value = serde_json::from_str(if wrapped {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-actors/kenpo-notefield-wrapper-skew.json"))
    } else { include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-actors/kenpo-motion.json"
    )) })
    .expect("native nested rotation fixture");
    if wrapped { native = native["native"].take(); }
    let metrics = deadlib_present::space::Metrics::centered(854.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let notes =
        [Arc::<[Actor]>::from([-224.0, 32.0, 224.0].map(|x| {
            test_capture_quad([427.0 + x, 115.0], [64.0; 2])
        }))];
    let mut scratch = SharedActorFrameScratch::with_capacity(16);
    for sample in native["samples"].as_array().expect("native samples") {
        let seconds = sample["time"].as_f64().expect("sample time") as f32;
        let beat = sample["beat"].as_f64().expect("sample beat") as f32;
        // KENPO's wrapper X rotation alternates linearly every half beat;
        // the outer proxy wags around Y on the BGM beat clock at 77 BPM.
        let phase = beat.rem_euclid(1.0);
        let rotation_x = if phase < 0.5 {
            20.0 - 80.0 * phase
        } else {
            -60.0 + 80.0 * phase
        };
        let mut source = prepare_proxy_source(
            notes.clone(),
            ProxyCapturePart::Field,
            SongLuaCaptureTransform {
                z_shift: 0,
                tint: [1.0; 4],
                blend: None,
                playfield_center_x: 427.0,
                target_x: 427.0,
                target_y: 240.0,
                rotation_x: if wrapped { 0.0 } else { rotation_x },
                rotation_y: 0.0,
                rotation_z: 0.0,
                skew_x: 0.0,
                skew_y: 0.0,
                zoom_x: 1.0,
                zoom_y: 1.0,
                zoom_z: 1.0,
                target_z: 0.0,
                wrappers: Matrix4::IDENTITY,
                field_camera_parts: None,
            },
            &mut scratch,
        )
        .expect("captured field");
        if wrapped {
            let actor = crate::SongLuaCapturedActor {
                note_field_frames: vec![crate::SongLuaNoteFieldFrame {
                    second: seconds,
                    wrappers: Arc::from([
                        SongLuaOverlayState { x: 14.0, y: -7.0, rot_z_deg: 8.0, ..Default::default() },
                        SongLuaOverlayState { rot_x_deg: rotation_x, skew_x: 0.03,
                            skew_y: -0.025, ..Default::default() },
                    ]),
                }],
                ..Default::default()
            };
            let (matrix, visible) = song_lua_field_wrapper(&actor, [seconds, beat]);
            assert!(visible);
            let mut camera = NotefieldCameraCache::default();
            camera.set_wrapper(matrix);
            camera.resolve(854.0, 480.0, 427.0, 240.0, 0.0, 0.0, false);
            source.model = camera.wrapper_model();
            for actor in sample["actors"].as_array().expect("native actors") {
                if matches!(actor["name"].as_str(), Some("NoteField" | "field-proxy")) {
                    assert_eq!(actor["current"]["skew"], serde_json::json!([0.0, 0.0]),
                        "the child wrapper does not change its owner or parent");
                }
            }
        }
        let state = song_lua_proxy_effect(
            SongLuaOverlayState {
                x: 427.0,
                y: 240.0,
                zoom_z: 854.0 / 640.0,
                effect_mode: deadlib_present::anim::EffectMode::Wag,
                effect_clock: deadlib_present::anim::EffectClock::Beat,
                effect_magnitude: [0.0, 20.0, 0.0],
                effect_period: 1.0,
                ..Default::default()
            },
            seconds,
            beat,
            0,
        );
        let proxy =
            song_lua_build_proxy_actor_with_scratch(state, 0, source.view(), 854.0, 480.0, None)
                .expect("rotating proxy");
        let frame = deadlib_present::compose::build_screen_with_texture_context(
            &[
                Actor::CameraPush {
                    view_proj: deadlib_math::Mat4::orthographic_rh_gl(
                        -427.0, 427.0, -240.0, 240.0, -1000.0, 1000.0,
                    ),
                },
                proxy,
                Actor::CameraPop,
            ],
            [0.0; 4],
            &metrics,
            &font::FontMap::default(),
            seconds,
            &CaptureTextureContext,
        );
        let mut column = 0;
        for op in &frame.ops {
            let deadlib_render_core::DrawOp::Sprite(run) = op else {
                continue;
            };
            let camera = frame.cameras[run.camera as usize];
            for sprite in &frame.sprite_instances[run.instance_start as usize..]
                [..run.instance_count as usize]
            {
                let name = ["left", "middle", "right"][column];
                let actor = sample["actors"]
                    .as_array()
                    .expect("native actors")
                    .iter()
                    .find(|actor| actor["name"] == name)
                    .expect("native note");
                let vertices = actor["draws"][0]["vertices"]
                    .as_array()
                    .expect("native vertices");
                for [x, y] in [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
                    let clip = camera
                        * Vector4::new(
                            sprite.center[0] + x * sprite.size[0],
                            sprite.center[1] + y * sprite.size[1],
                            sprite.center[2],
                            1.0,
                        );
                    assert!(
                        vertices.iter().any(|v| (0..4).all(|axis| {
                            (v["clip"][axis].as_f64().expect("native clip") as f32 - clip[axis])
                                .abs()
                                < 0.000_02
                        })),
                        "{name} at beat {beat}: {clip:?}, native={vertices:?}"
                    );
                }
                column += 1;
            }
        }
        assert_eq!(column, 3, "all native columns must be drawn");
    }
}

#[test]
fn song_lua_proxy_scratch_rotates_while_prior_frame_is_retained() {
    let mut scratch = SongLuaProxyActorScratch::new(1);
    scratch.begin_frame();
    let first = scratch
        .next_screen()
        .expect("first frame has screen capture storage")
        .refill([0.0, 0.0], |actors| actors.push(Actor::CameraPop))
        .expect("first capture is populated");

    scratch.begin_frame();
    let second_slot = scratch
        .next_screen()
        .expect("second frame has screen capture storage");
    let second = second_slot
        .refill([0.0, 0.0], |actors| actors.push(Actor::CameraPop))
        .expect("second capture is populated");
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(second_slot.stats().replacements, 0);

    drop(first);
    drop(second);
    scratch.begin_frame();
    let first_bank_slot = scratch
        .next_screen()
        .expect("released first bank is reusable");
    assert!(
        first_bank_slot
            .refill([0.0, 0.0], |actors| actors.push(Actor::CameraPop))
            .is_some()
    );
    assert_eq!(first_bank_slot.stats().replacements, 0);
}

#[test]
fn song_lua_hud_proxy_flattens_identity_capture_without_retaining_it() {
    let mut capture_scratch = SharedActorFrameScratch::with_capacity(2);
    let capture = [capture_scratch
        .refill([0.0, 0.0], |actors| {
            actors.extend([Actor::CameraPop, Actor::CameraPop]);
        })
        .expect("HUD capture is populated")];
    let mut proxy_scratch = SharedActorFrameScratch::with_capacity(2);
    let transform = SongLuaCaptureTransform {
        z_shift: 0,
        tint: [1.0; 4],
        blend: None,
        playfield_center_x: screen_center_x(),
        target_x: screen_center_x(),
        target_y: screen_center_y(),
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };

    let proxy =
        song_lua_render_captured_source(None, Some(&capture), transform, &mut proxy_scratch)
            .expect("HUD proxy is populated");

    assert_eq!(Arc::strong_count(&capture[0]), 2);
    let [Actor::Frame { children, .. }] = proxy[0].as_ref() else {
        panic!("proxy scratch keeps one frame wrapper");
    };
    assert_eq!(children.len(), 2);
    assert!(
        children
            .iter()
            .all(|actor| matches!(actor, Actor::CameraPop))
    );
}

#[test]
fn identity_proxy_capture_reuses_source_with_origin_offset() {
    let metrics = deadlib_present::space::Metrics::centered(854.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let vertices: Arc<[MeshVertex]> = Arc::from([
        MeshVertex {
            pos: [0.0, 0.0],
            color: [1.0; 4],
        },
        MeshVertex {
            pos: [12.0, 0.0],
            color: [1.0; 4],
        },
        MeshVertex {
            pos: [0.0, 9.0],
            color: [1.0; 4],
        },
    ]);
    let mesh = |x: f32, z: i16| Actor::Mesh {
        vertex_color_encoding: Default::default(),
        align: [0.0, 0.0],
        offset: [x, 4.0],
        size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
        tint: [0.5, 0.25, 0.75, 0.8],
        vertices: Arc::clone(&vertices),
        visible: true,
        blend: BlendMode::Alpha,
        z,
    };
    let mut capture_scratch = SharedActorFrameScratch::with_capacity(5);
    let capture = [capture_scratch
        .refill([0.0, 0.0], |actors| {
            actors.extend([
                Actor::CameraPush {
                    view_proj: Matrix4::IDENTITY,
                },
                mesh(20.0, 3),
                mesh(10.0, 1),
                Actor::CameraPop,
                mesh(30.0, 2),
            ]);
        })
        .expect("notefield capture is populated")];
    let transform = SongLuaCaptureTransform {
        z_shift: 0,
        tint: [1.0; 4],
        blend: None,
        playfield_center_x: screen_center_x(),
        target_x: screen_center_x(),
        target_y: screen_center_y(),
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    let mut captured_scratch = SharedActorFrameScratch::with_capacity(5);
    let captured =
        song_lua_render_captured_source(Some(&capture), None, transform, &mut captured_scratch)
            .expect("captured proxy source is populated");
    let mut unused_direct_scratch = SharedActorFrameScratch::with_capacity(5);
    let direct = prepare_proxy_source(
        [Arc::clone(&capture[0])],
        ProxyCapturePart::Field,
        transform,
        &mut unused_direct_scratch,
    )
    .expect("direct proxy capture is populated");
    assert!(Arc::ptr_eq(&capture[0], &direct.segments[0]));
    assert_eq!(direct.offset, [-transform.target_x, -transform.target_y]);

    let proxy_state = SongLuaOverlayState {
        x: transform.target_x,
        y: transform.target_y,
        ..SongLuaOverlayState::default()
    };
    let mut captured_proxy_scratch = SongLuaProxyActorScratch::new(1);
    captured_proxy_scratch.begin_frame();
    let captured_actor = song_lua_build_proxy_actor_with_scratch(
        proxy_state,
        321,
        SongLuaProxySource::offset(&captured, [-transform.target_x, -transform.target_y]),
        screen_width(),
        screen_height(),
        Some(&mut captured_proxy_scratch),
    )
    .expect("captured proxy renders");
    let mut direct_proxy_scratch = SongLuaProxyActorScratch::new(1);
    direct_proxy_scratch.begin_frame();
    let direct_actor = song_lua_build_proxy_actor_with_scratch(
        proxy_state,
        321,
        direct.view(),
        screen_width(),
        screen_height(),
        Some(&mut direct_proxy_scratch),
    )
    .expect("direct proxy renders");

    let resources = ActorResourceArena::new(0);
    let fonts = font::FontMap::default();
    let compose = |actor| {
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
            &[ActorSegment::new(std::slice::from_ref(actor))],
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
            &mut text,
            &mut scratch,
            &NullTextureContext,
            &resources,
        )
    };
    let captured_frame = compose(&captured_actor);
    let direct_frame = compose(&direct_actor);
    assert_eq!(
        compare_render_frames_semantic(&captured_frame, &direct_frame),
        Ok(())
    );
}

#[test]
fn note_field_proxy_drops_player_camera_scope() {
    let camera = Matrix4::from_scale(Vector3::new(2.0, 3.0, 1.0));
    let capture = [Arc::<[Actor]>::from([
        Actor::CameraPush { view_proj: camera },
        test_source_actor(),
        Actor::CameraPop,
    ])];
    let transform = SongLuaCaptureTransform {
        z_shift: 0,
        tint: [1.0; 4],
        blend: None,
        playfield_center_x: screen_center_x(),
        target_x: screen_center_x(),
        target_y: screen_center_y(),
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    let mut scratch = SharedActorFrameScratch::with_capacity(3);

    let prepared = prepare_proxy_source(capture, ProxyCapturePart::Field, transform, &mut scratch)
        .expect("camera-wrapped NoteField capture should remain populated");
    let actors = song_lua_captured_segment_actors(&prepared.segments[0]);

    assert_eq!(actors.len(), 1);
    assert!(matches!(actors[0], Actor::Frame { .. }));
}

#[test]
fn direct_field_proxy_cancels_player_translation_and_layer_z() {
    let playfield_center_x = screen_center_x() - 100.0;
    let transform = SongLuaCaptureTransform {
        z_shift: SONG_LUA_PLAYER_LAYER_Z_BASE,
        tint: [0.7, 0.6, 0.9, 0.8],
        blend: Some(BlendMode::Multiply),
        playfield_center_x,
        target_x: screen_center_x() + 50.0,
        target_y: screen_center_y() - 20.0,
        rotation_x: 7.0,
        rotation_z: 11.0,
        rotation_y: 27.0,
        skew_x: 0.125,
        skew_y: -0.0625,
        zoom_x: 0.875,
        zoom_y: 1.125,
        zoom_z: 0.75,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    assert!(song_lua_player_transform_is_direct_proxy(transform));
    assert!(!song_lua_player_transform_is_direct_identity(transform));
    let draws = [FlatDraw::Sprite(deadlib_present::actors::FlatSprite {
        vertex_color_encoding: Default::default(),
        center: [playfield_center_x + 24.0, screen_center_y() - 40.0],
        world_z: 0.0,
        size: [32.0, 32.0],
        source: deadlib_present::actors::SpriteSource::Solid,
        tint: [0.8, 0.6, 0.4, 1.0],
        glow: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        flip_x: false,
        flip_y: false,
        fade: [0.0; 4],
        blend: BlendMode::Alpha,
        rot_x_deg: 0.0,
        rot_y_deg: 0.0,
        rot_z_deg: 0.0,
        z: 140,
    })];
    let camera = Matrix4::IDENTITY;
    let mut field_scratch = SharedActorFrameScratch::with_capacity(3);
    let source =
        prepare_field_proxy_source(&[], &draws, Some(camera), transform, &mut field_scratch)
            .expect("translated field proxy source should render");
    let proxy_state = SongLuaOverlayState {
        x: screen_center_x() + 120.0,
        y: screen_center_y() + 30.0,
        ..SongLuaOverlayState::default()
    };
    let mut proxy_scratch = SongLuaProxyActorScratch::new(1);
    proxy_scratch.begin_frame();
    let actor = song_lua_build_proxy_actor_with_scratch(
        proxy_state,
        321,
        source.view(),
        screen_width(),
        screen_height(),
        Some(&mut proxy_scratch),
    )
    .expect("translated field proxy should render");
    let metrics = deadlib_present::space::Metrics::centered(screen_width(), screen_height());
    let resources = ActorResourceArena::new(0);
    let fonts = font::FontMap::default();
    let compose = |segment: ActorSegment<'_>| {
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
            &[segment],
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
            &mut text,
            &mut scratch,
            &NullTextureContext,
            &resources,
        )
    };
    let actor_frame = compose(ActorSegment::new(std::slice::from_ref(&actor)));
    let direct_camera = song_lua_direct_field_camera(Some(camera), transform)
        .expect("translation should resolve a field camera");
    let direct_style = FlatProxyStyle::new(
        transform.tint,
        proxy_state.diffuse,
        None,
    );
    let direct_frame = compose(ActorSegment::flat_proxy_styled_with_cameras(
        &draws,
        [
            proxy_state.x - transform.target_x,
            proxy_state.y - transform.target_y,
        ],
        321,
        &direct_style,
        song_lua_overlay_blend(proxy_state.blend),
        None,
        Some(&direct_camera),
    ));
    assert_eq!(
        compare_render_frames_semantic(&actor_frame, &direct_frame),
        Ok(())
    );
}

#[test]
fn field_proxy_overflow_keeps_actor_and_direct_draw_inside_camera() {
    let camera = Matrix4::from_rotation_x(0.17);
    let mut text = TextBuilder::new();
    text.settext(TextContent::static_str("overflow"));
    text.z(81);
    let actors = [text.build(0)];
    let draws = [FlatDraw::Sprite(deadlib_present::actors::FlatSprite {
        vertex_color_encoding: Default::default(),
        center: [320.0, 240.0],
        world_z: 0.0,
        size: [32.0, 2.0],
        source: deadlib_present::actors::SpriteSource::Solid,
        tint: [1.0; 4],
        glow: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        flip_x: false,
        flip_y: false,
        fade: [0.0; 4],
        blend: BlendMode::Alpha,
        rot_x_deg: 0.0,
        rot_y_deg: 0.0,
        rot_z_deg: 0.0,
        z: 80,
    })];
    let transform = SongLuaCaptureTransform {
        z_shift: 0,
        tint: [1.0; 4],
        blend: None,
        playfield_center_x: screen_center_x(),
        target_x: screen_center_x(),
        target_y: screen_center_y(),
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    let mut scratch = SharedActorFrameScratch::with_capacity(4);
    let source = prepare_field_proxy_source(&actors, &draws, Some(camera), transform, &mut scratch)
        .expect("hybrid field proxy source should render");
    let children = song_lua_captured_segment_actors(&source.segments[0]);

    assert!(matches!(children[0], Actor::CameraPush { view_proj } if view_proj == camera));
    assert!(matches!(children[1], Actor::Text { z: 81, .. }));
    assert!(matches!(children[2], Actor::Sprite { z: 80, .. }));
    assert!(matches!(children[3], Actor::CameraPop));
}

#[test]
fn direct_hud_proxy_cancels_player_translation_and_layer_z() {
    let playfield_center_x = screen_center_x() - 100.0;
    let transform = SongLuaCaptureTransform {
        z_shift: SONG_LUA_PLAYER_LAYER_Z_BASE,
        tint: [0.7, 0.6, 0.9, 0.8],
        blend: Some(BlendMode::Add),
        playfield_center_x,
        target_x: screen_center_x() + 50.0,
        target_y: screen_center_y() - 20.0,
        rotation_x: 7.0,
        rotation_z: 11.0,
        rotation_y: 27.0,
        skew_x: 0.125,
        skew_y: -0.0625,
        zoom_x: 0.875,
        zoom_y: 1.125,
        zoom_z: 0.75,
        target_z: 0.0,
        wrappers: Matrix4::IDENTITY,
        field_camera_parts: None,
    };
    assert!(song_lua_player_transform_is_direct_hud_proxy(transform));
    assert!(!song_lua_player_transform_is_direct_identity(transform));
    let draws = [FlatDraw::Sprite(deadlib_present::actors::FlatSprite {
        vertex_color_encoding: Default::default(),
        center: [playfield_center_x + 24.0, screen_center_y() - 40.0],
        world_z: 0.0,
        size: [32.0, 32.0],
        source: deadlib_present::actors::SpriteSource::Solid,
        tint: [0.8, 0.6, 0.4, 1.0],
        glow: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        flip_x: false,
        flip_y: false,
        fade: [0.0; 4],
        blend: BlendMode::Alpha,
        rot_x_deg: 0.0,
        rot_y_deg: 0.0,
        rot_z_deg: 0.0,
        z: 90,
    })];
    let mut hud_scratch = SharedActorFrameScratch::with_capacity(1);
    let source = prepare_flat_proxy_source(&draws, transform, &mut hud_scratch)
        .expect("translated HUD proxy source should render");
    let proxy_state = SongLuaOverlayState {
        x: screen_center_x() + 120.0,
        y: screen_center_y() + 30.0,
        ..SongLuaOverlayState::default()
    };
    let mut proxy_scratch = SongLuaProxyActorScratch::new(1);
    proxy_scratch.begin_frame();
    let actor = song_lua_build_proxy_actor_with_scratch(
        proxy_state,
        321,
        source.view(),
        screen_width(),
        screen_height(),
        Some(&mut proxy_scratch),
    )
    .expect("translated HUD proxy should render");
    let metrics = deadlib_present::space::Metrics::centered(screen_width(), screen_height());
    let resources = ActorResourceArena::new(0);
    let fonts = font::FontMap::default();
    let compose = |segment: ActorSegment<'_>| {
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
            &[segment],
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
            &mut text,
            &mut scratch,
            &NullTextureContext,
            &resources,
        )
    };
    let actor_frame = compose(ActorSegment::new(std::slice::from_ref(&actor)));
    let direct_camera = song_lua_direct_field_camera(None, transform)
        .expect("translation should resolve a HUD camera");
    let direct_style = FlatProxyStyle::new(
        transform.tint,
        proxy_state.diffuse,
        None,
    );
    let direct_frame = compose(ActorSegment::flat_proxy_styled_with_cameras(
        &draws,
        [
            proxy_state.x - transform.target_x,
            proxy_state.y - transform.target_y,
        ],
        321,
        &direct_style,
        song_lua_overlay_blend(proxy_state.blend),
        None,
        Some(&direct_camera),
    ));
    assert_eq!(
        compare_render_frames_semantic(&actor_frame, &direct_frame),
        Ok(())
    );
}

#[test]
fn transformed_player_proxy_flattens_depth_before_perspective() {
    let metrics = deadlib_present::space::Metrics::centered(854.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let base = Matrix4::from_cols_array(&[
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.001, // perspective divide varies with source Z
        0.0, 0.0, 0.0, 1.0,
    ]);
    let suffix = Matrix4::from_translation(Vector3::new(12.0, -8.0, 0.0))
        * Matrix4::from_scale(Vector3::new(0.9, 1.1, 1.0));
    let proxy_state = SongLuaOverlayState {
        x: screen_center_x(),
        y: screen_center_y(),
        zoom_z: 0.0,
        ..SongLuaOverlayState::default()
    };
    let direct = song_lua_direct_proxy(
        proxy_state,
        321,
        SongLuaDirectProxySource {
            draws: SongLuaDirectDraws::Field,
            draw_start: 0,
            draw_end: 1,
            target: [0.0, 0.0],
            tint: [1.0; 4],
            camera: Some(base * suffix),
            player_camera: Some(SongLuaDirectPlayerCamera { base, suffix }),
        },
        0,
        0,
        screen_width(),
        screen_height(),
    )
    .expect("flattened Player proxy should render");
    let proxy_transform = song_lua_proxy_transform(
        proxy_state,
        [0.0, 0.0],
        screen_width(),
        screen_height(),
        screen_width(),
        screen_height(),
    );
    let camera = direct.camera.expect("Player proxy should resolve a camera");

    assert_eq!(direct.enclosing_camera, None);
    assert_eq!(camera, base * proxy_transform * suffix);
    let project = |z| {
        let clip = camera * Vector4::new(410.0, 180.0, z, 1.0);
        [clip.x / clip.w, clip.y / clip.w]
    };
    let near = project(-96.0);
    let far = project(96.0);
    assert!((near[0] - far[0]).abs() <= 1e-5);
    assert!((near[1] - far[1]).abs() <= 1e-5);
}

#[test]
fn song_lua_player_child_proxy_source_is_player_local() {
    let origin = [screen_center_x(), screen_center_y()];
    let mut actors = vec![test_source_actor()];
    let mut scratch = SharedActorFrameScratch::with_capacity(1);
    let source =
        song_lua_player_child_proxy_source(&mut actors, origin[0], origin[1], &mut scratch)
            .expect("child proxy source should render");
    let actor = song_lua_build_proxy_actor(
        SongLuaOverlayState {
            x: origin[0],
            y: origin[1],
            ..SongLuaOverlayState::default()
        },
        0,
        source.as_slice(),
        screen_width(),
        screen_height(),
    )
    .expect("actor proxy should render with a source");

    let Actor::SharedFrame {
        offset, children, ..
    } = actor
    else {
        panic!("expected direct shared proxy actor");
    };
    assert_eq!(offset, origin);
    let [Actor::Frame { offset, .. }] = children.as_ref() else {
        panic!("expected localized child source");
    };
    assert_eq!(*offset, [-origin[0], -origin[1]]);
}

#[test]
fn song_lua_quad_keeps_zoomed_size_in_scale() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            zoom: 0.5,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        321,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("quad overlay should render");

    match actor {
        Actor::Sprite {
            size,
            scale,
            z,
            visible,
            ..
        } => {
            let expected_scale = [
                100.0 * 0.5 * screen_width() / 640.0,
                50.0 * 0.5 * screen_height() / 480.0,
            ];
            assert_eq!(z, 321);
            assert!(visible);
            assert!((scale[0] - expected_scale[0]).abs() <= 0.000_1);
            assert!((scale[1] - expected_scale[1]).abs() <= 0.000_1);
            match size {
                [SizeSpec::Px(w), SizeSpec::Px(h)] => {
                    assert_eq!(w, 0.0);
                    assert_eq!(h, 0.0);
                }
                other => panic!("expected explicit quad size, got {other:?}"),
            }
        }
        other => panic!("expected sprite-backed quad, got {other:?}"),
    }
}

#[test]
fn song_lua_shared_vec_preserves_observers_and_reuses_unique_storage() {
    let mut shared = None;
    let mut replacements = 0;
    let first = update_song_lua_shared_vec(&mut shared, 8, &mut replacements, |out| {
        out.extend([1, 2, 3]);
    });
    assert_eq!(replacements, 0);
    let second = update_song_lua_shared_vec(&mut shared, 8, &mut replacements, |out| {
        out.push(4);
    });
    assert_eq!(first.as_slice(), &[1, 2, 3]);
    assert_eq!(second.as_slice(), &[4]);
    assert_eq!(replacements, 1);

    let weak = Arc::downgrade(&second);
    drop(second);
    let third = update_song_lua_shared_vec(&mut shared, 8, &mut replacements, |out| {
        out.extend([5, 6]);
    });
    assert!(weak.upgrade().is_none());
    assert_eq!(third.as_slice(), &[5, 6]);
    assert_eq!(replacements, 2);
    let pointer = third.as_ptr();
    let capacity = third.capacity();
    drop(third);

    let fourth = update_song_lua_shared_vec(&mut shared, 8, &mut replacements, |out| {
        out.push(7);
    });
    assert_eq!(fourth.as_slice(), &[7]);
    assert_eq!(fourth.as_ptr(), pointer);
    assert_eq!(fourth.capacity(), capacity);
    assert_eq!(replacements, 2);
}

#[test]
fn song_lua_actor_multi_vertex_builds_mesh_overlay() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorMultiVertex {
            vertices: Arc::from(vec![
                SongLuaOverlayMeshVertex {
                    z: 0.0,
                    pos: [0.0, 0.0],
                    color: [1.0, 0.0, 0.0, 1.0],
                    uv: [0.0, 0.0],
                },
                SongLuaOverlayMeshVertex {
                    z: 0.0,
                    pos: [10.0, 0.0],
                    color: [0.0, 1.0, 0.0, 1.0],
                    uv: [1.0, 0.0],
                },
                SongLuaOverlayMeshVertex {
                    z: 0.0,
                    pos: [0.0, 10.0],
                    color: [0.0, 0.0, 1.0, 1.0],
                    uv: [0.0, 1.0],
                },
            ]),
            texture_path: None,
            texture_key: None,
            capture_name: None,
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 40.0,
            y: 50.0,
            zoom_x: 2.0,
            diffuse: [0.5, 0.5, 0.5, 0.75],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        321,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("ActorMultiVertex overlay should render");

    let Actor::Mesh {
        offset,
        vertices,
        tint,
        vertex_color_encoding,
        z,
        blend,
        ..
    } = actor
    else {
        panic!("expected mesh-backed ActorMultiVertex overlay");
    };
    assert_eq!(offset, [40.0, 50.0]);
    assert_eq!(z, 321);
    assert_eq!(blend, BlendMode::Alpha);
    assert_eq!(vertices.len(), 3);
    assert_eq!(vertices[1].pos, [20.0, -0.0]);
    assert_eq!(vertices[2].pos, [0.0, -10.0]);
    assert_eq!(vertices[0].color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(tint, [0.5, 0.5, 0.5, 0.75]);
    assert_eq!(vertex_color_encoding, deadlib_present::actors::VertexColorEncoding::RageMultiVertex);

    let mut scratch = SongLuaProjectedMeshScratch::mesh(3);
    let build_reused = |scratch: &mut SongLuaProjectedMeshScratch| {
        build_song_lua_overlay_actor_with_scratch(
            &overlay,
            SongLuaOverlayState {
                x: 40.0,
                y: 50.0,
                zoom_x: 2.0,
                diffuse: [0.5, 0.5, 0.5, 0.75],
                ..SongLuaOverlayState::default()
            },
            None,
            &AssetManager::new(),
            321,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            0.0,
            None,
            Some(scratch),
        )
        .expect_actor("ActorMultiVertex overlay should reuse its mesh")
    };
    let Actor::ReusableMesh {
        vertices: reused_vertices,
        tint,
        ..
    } = build_reused(&mut scratch)
    else {
        panic!("expected reusable ActorMultiVertex mesh");
    };
    assert_eq!(vertices.len(), reused_vertices.len());
    for (expected, actual) in vertices.iter().zip(reused_vertices.iter()) {
        assert_eq!(expected.pos, actual.pos);
        assert_eq!(expected.color, actual.color);
    }
    assert_eq!(tint, [0.5, 0.5, 0.5, 0.75]);
    let buffer_ptr = Arc::as_ptr(&reused_vertices);
    drop(reused_vertices);
    let Actor::ReusableMesh {
        vertices: next_vertices,
        ..
    } = build_reused(&mut scratch)
    else {
        panic!("expected reusable ActorMultiVertex mesh");
    };
    assert_eq!(Arc::as_ptr(&next_vertices), buffer_ptr);
    assert_eq!(scratch.replacements, 0);
}

#[test]
fn song_lua_capture_mesh_keeps_handle_and_uvs() {
    use deadlib_present::actors::MeshTexture;
    use deadlib_render_core::{DrawOp, render_target_base_handle, render_target_uses_nearest};
    let overlays = vec![
        SongLuaOverlayActor {
            kind: SongLuaOverlayKind::ActorFrameTexture {
                capture_name: "Capture".to_owned(),
                alpha_buffer: true,
                float_buffer: false,
                depth_buffer: false,
                capture_size: Some([854.0, 480.0]),
            },
            name: Some("Capture".to_owned()),
            parent_index: None,
            initial_state: SongLuaOverlayState {
                aft_created: true,
                ..SongLuaOverlayState::default()
            },
            message_commands: Vec::new(),
        },
        SongLuaOverlayActor {
            kind: SongLuaOverlayKind::ActorMultiVertex {
                vertices: Arc::from(
                    [
                        ([0.0, 0.0], [0.0, 0.0]),
                        ([32.0, 0.0], [0.5, 0.0]),
                        ([0.0, 32.0], [0.0, 0.5]),
                    ]
                    .map(|(pos, uv)| SongLuaOverlayMeshVertex {
                        z: 0.0,
                        pos,
                        uv,
                        color: [1.0; 4],
                    }),
                ),
                texture_path: None,
                texture_key: None,
                capture_name: Some("Capture".to_owned()),
            },
            name: None,
            parent_index: None,
            initial_state: SongLuaOverlayState::default(),
            message_commands: Vec::new(),
        },
    ];
    let topology = SongLuaOverlayTopologyIndex::new(&overlays);
    let handle = topology.texture_handle(1).expect("capture binding");
    let mut scratch = song_lua_projected_mesh_scratch_for(&overlays);
    for nearest in [false, true] {
        let state = SongLuaOverlayState {
            texture_filtering: !nearest,
            ..Default::default()
        };
        let actors = build_song_lua_overlay_actor_with_scratch(
            &overlays[1],
            state,
            None,
            &AssetManager::new(),
            0,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            0.0,
            Some(handle),
            scratch.get_mut(1),
        )
        .expect("capture mesh must produce a textured draw");
        assert!(matches!(
            &actors[0],
            Actor::ReusableTexturedMesh {
                texture: MeshTexture::Handle(_),
                ..
            }
        ));
        let frame = deadlib_present::compose::build_screen_with_texture_context(
            &actors,
            [0.0; 4],
            &deadlib_present::space::Metrics::centered(screen_width(), screen_height()),
            &deadlib_present::font::FontMap::default(),
            0.0,
            &deadlib_present::texture::NullTextureContext,
        );
        let DrawOp::TexturedMesh(run) = &frame.ops[0] else {
            panic!("expected textured mesh")
        };
        assert_eq!(render_target_base_handle(run.texture_handle), handle);
        assert_eq!(render_target_uses_nearest(run.texture_handle), nearest);
        let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
        assert_eq!(vertices[1].uv, [0.5, 0.0]);
        assert_eq!(vertices[2].uv, [0.0, 0.5]);
    }
}

#[test]
fn song_lua_actor_multi_vertex_builds_textured_mesh_overlay() {
    let texture_key = "song-lua-amv-texture.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(texture_key.clone(), deadlib_image::RgbaImage::new(16, 16));
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::ActorMultiVertex {
            vertices: Arc::from(vec![
                SongLuaOverlayMeshVertex {
                    z: 0.0,
                    pos: [0.0, 0.0],
                    color: [1.0, 1.0, 1.0, 1.0],
                    uv: [0.0, 0.0],
                },
                SongLuaOverlayMeshVertex {
                    z: 0.0,
                    pos: [16.0, 0.0],
                    color: [0.0, 1.0, 0.0, 1.0],
                    uv: [1.0, 0.0],
                },
                SongLuaOverlayMeshVertex {
                    z: 0.0,
                    pos: [0.0, 16.0],
                    color: [0.0, 0.0, 1.0, 0.5],
                    uv: [0.0, 1.0],
                },
            ]),
            texture_path: Some(std::path::PathBuf::from(&texture_key)),
            texture_key: Some(Arc::from(texture_key.as_str())),
            capture_name: None,
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 12.0,
            y: 24.0,
            diffuse: [0.5, 0.25, 0.75, 0.5],
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        322,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("textured ActorMultiVertex overlay should render");

    let Actor::TexturedMesh {
        offset,
        local_transform,
        texture,
        tint,
        vertices,
        z,
        blend,
        ..
    } = actor
    else {
        panic!("expected textured mesh-backed ActorMultiVertex overlay");
    };
    // AMV now retains its homogeneous transform for GPU clipping. Translation
    // can live in that matrix instead of the actor's 2D offset.
    for (vertex, expected) in vertices.iter().zip([[12.0, 24.0], [28.0, 24.0], [12.0, 40.0]]) {
        let point = local_transform.transform_point3(Vector3::from_array(vertex.pos));
        for (actual, expected) in [point.x + offset[0], point.y + offset[1]].into_iter().zip(expected) {
            assert!((actual - expected).abs() < 0.0001, "native AMV position: {actual} != {expected}");
        }
    }
    assert!(
        matches!(texture, deadlib_present::actors::MeshTexture::Key(key) if key.as_ref() == texture_key.as_str())
    );
    assert_eq!(tint, [0.5, 0.25, 0.75, 0.5]);
    assert_eq!(z, 322);
    assert_eq!(blend, BlendMode::Alpha);
    assert_eq!(vertices.len(), 3);
    assert_eq!(vertices[1].uv, [1.0, 0.0]);
    assert_eq!(vertices[2].color, [0.0, 0.0, 1.0, 0.5]);

    let mut scratch = SongLuaProjectedMeshScratch::textured(3);
    let reused = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            x: 12.0,
            y: 24.0,
            diffuse: [0.5, 0.25, 0.75, 0.5],
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        322,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
        None,
        Some(&mut scratch),
    )
    .expect_actor("textured ActorMultiVertex overlay should reuse its mesh");
    let Actor::ReusableTexturedMesh {
        offset: reused_offset,
        tint: reused_tint,
        vertices: reused_vertices,
        ..
    } = reused
    else {
        panic!("expected reusable textured ActorMultiVertex mesh");
    };
    assert_eq!(reused_offset, offset);
    assert_eq!(reused_tint, tint);
    assert_eq!(reused_vertices.as_slice(), vertices.as_ref());
    drop(reused_vertices);

    let build_glow = |scratch: &mut SongLuaProjectedMeshScratch| {
        build_song_lua_overlay_actor_with_scratch(
            &overlay,
            SongLuaOverlayState {
                x: 12.0,
                y: 24.0,
                diffuse: [0.5, 0.25, 0.75, 0.5],
                glow: [0.2, 0.4, 0.8, 0.75],
                ..SongLuaOverlayState::default()
            },
            None,
            &asset_manager,
            322,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            0.0,
            None,
            Some(scratch),
        )
        .expect_actors("glowing ActorMultiVertex should reuse both meshes")
    };
    let glowing = build_glow(&mut scratch);
    let [
        Actor::ReusableTexturedMesh {
            vertices: base_vertices,
            ..
        },
        Actor::ReusableTexturedMesh {
            vertices: glow_vertices,
            blend: glow_blend,
            tint: glow_tint,
            glow: glow_color,
            ..
        },
    ] = glowing.as_slice()
    else {
        panic!("expected reusable base and glow meshes, got {glowing:?}");
    };
    assert_eq!(*glow_blend, BlendMode::Alpha);
    assert_eq!(*glow_tint, [1.0, 1.0, 1.0, 0.0]);
    assert_eq!(*glow_color, [0.2, 0.4, 0.8, 0.75]);
    assert_ne!(Arc::as_ptr(base_vertices), Arc::as_ptr(glow_vertices));
    for (source, glow_vertex) in vertices.iter().zip(glow_vertices.iter()) {
        assert_eq!(glow_vertex.pos, source.pos);
        assert_eq!(glow_vertex.uv, source.uv);
        assert_eq!(glow_vertex.color, [1.0; 4]);
    }
    let base_ptr = Arc::as_ptr(base_vertices);
    let glow_ptr = Arc::as_ptr(glow_vertices);
    drop(glowing);

    let next = build_glow(&mut scratch);
    let [
        Actor::ReusableTexturedMesh {
            vertices: next_base,
            ..
        },
        Actor::ReusableTexturedMesh {
            vertices: next_glow,
            ..
        },
    ] = next.as_slice()
    else {
        panic!("expected reusable base and glow meshes, got {next:?}");
    };
    assert_eq!(Arc::as_ptr(next_base), base_ptr);
    assert_eq!(Arc::as_ptr(next_glow), glow_ptr);
    assert_eq!(scratch.replacements, 0);
}

#[test]
#[cfg(feature = "test-support")]
fn native_unlit_model_colors_match_production() {
    crate::tests::init_paths();
    let directory = workspace_root().join("tests/fixtures/itgmania-song-lua-micro/model-material");
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-song-lua-micro/model-material/native.json"
    )))
    .expect("native material reference");
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&directory, "Model Material");
    context.screen_width = 854.0;
    context.music_length_seconds = 4.0;
    let compiled = compile_song_lua(&directory.join("default.lua"), &context)
        .expect("load real model materials through the production asset bridge");
    let local: Vec<_> = compiled
        .overlays
        .iter()
        .map(|actor| actor.initial_state)
        .collect();
    let states = actor_conformance::compose_overlay_states(
        &compiled.overlays,
        &local,
        [854.0, 480.0],
        [0.0; 2],
    );
    // Exercise both song Def.Model and the notefield model builder used by
    // NoteskinActor. Compare the final pass sequence, not separate lists of
    // diffuse and glow draws: native Model draws every diffuse mesh first.
    for noteskin in [false, true] {
        let mut overlays = compiled.overlays.clone();
        for actor in &mut overlays {
            let Some(expected) = actor
                .name
                .as_deref()
                .and_then(|name| native["actors"].get(name))
            else {
                continue;
            };
            let SongLuaOverlayKind::Model { layers } = &actor.kind else {
                panic!("expected compiled Model for {actor:?}");
            };
            assert_eq!(layers.len() * 2, expected.as_array().unwrap().len());
            if actor.name.as_deref() == Some("Triangle") {
                let material = layers[0]
                    .material
                    .expect("material preserved through asset compilation");
                assert_eq!(material.diffuse[3], 0.4);
                assert_eq!(material.transparency, 0.2);
                assert_eq!(material.shininess, 4.0);
                assert_eq!(material.specular, [0.3, 0.2, 0.1, 1.0]);
            }
            if noteskin {
                let path = match actor.name.as_deref().unwrap() {
                    "Triangle" => directory.join("triangle.txt"),
                    "Unassigned" => directory.join("unassigned.txt"),
                    _ => workspace_root()
                        .join("assets/noteskins/dance/cyber/_down tap note model.txt"),
                };
                actor.kind = SongLuaOverlayKind::NoteskinActor {
                    slots: deadsync_assets::noteskin::load_itg_model_slots(&path, &path, &path)
                        .expect("native control model slots")
                        .into(),
                    texture_samples: Arc::from([]),
                };
            }
        }
        let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
        let mut checked = 0;
        for (index, overlay) in overlays.iter().enumerate() {
            let Some(expected) = overlay
                .name
                .as_deref()
                .and_then(|name| native["actors"].get(name))
            else {
                continue;
            };
            let frame =
                composer.render_overlay(&overlays, &states, index, [854.0, 480.0], 0.0, 0.0);
            let mut pass_count = 0;
            for op in &frame.ops {
                let deadlib_render_core::DrawOp::TexturedMesh(run) = op else {
                    panic!("unexpected model draw operation");
                };
                let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                for instance in &frame.tmesh_instances[run.instance_start as usize
                    ..(run.instance_start + run.instance_count) as usize]
                {
                    let glow = usize::from(instance.texture_mask != 0.0);
                    let reference = expected
                        .as_array()
                        .unwrap()
                        .get(pass_count)
                        .expect("native draw for each production mesh pass");
                    assert_eq!(
                        reference["texture_mode"],
                        if glow == 1 { "glow" } else { "modulate" },
                        "{:?} noteskin={noteskin} pass={pass_count}: native mesh pass order",
                        overlay.name
                    );
                    pass_count += 1;
                    assert_eq!(
                        vertices.len(),
                        reference["vertex_count"].as_u64().unwrap() as usize
                    );
                    for vertex in vertices.iter() {
                        for axis in 0..4 {
                            let actual = vertex.color[axis] * instance.tint[axis];
                            let expected = reference["unlit_color"][axis].as_f64().unwrap() as f32;
                            assert!(
                                (actual - expected).abs() <= 0.000_001,
                                "{:?} noteskin={noteskin} glow={glow} axis={axis}: {actual} != {expected}",
                                overlay.name
                            );
                            checked += 1;
                        }
                    }
                }
            }
            assert_eq!(pass_count, expected.as_array().unwrap().len());
        }
        assert_eq!(checked, 4128);
    }
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_cameras_match_production() {
    check_native_model_draws(
        "model-camera",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-camera/native.json"
        )),
        8,
        24,
        false,
    );
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_signed_scales_match_production() {
    check_native_model_draws(
        "model-signed-scale",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-signed-scale/native.json"
        )),
        10,
        30,
        false,
    );
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_manual_cameras_match_production() {
    check_native_model_draws(
        "model-camera",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-camera/native.json"
        )),
        6,
        18,
        true,
    );
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_mesh_merge_matches_production() {
    check_native_model_draws(
        "model-merged-meshes",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-merged-meshes/native.json"
        )),
        4,
        18,
        false,
    );
}

#[cfg(feature = "test-support")]
fn check_native_model_draws(
    name: &str,
    native: &str,
    expected_passes: usize,
    expected_vertices: usize,
    manual: bool,
) {
    crate::tests::init_paths();
    let directory = workspace_root()
        .join("tests/fixtures/itgmania-song-lua-micro")
        .join(name);
    let native: serde_json::Value = serde_json::from_str(native).expect("captured native Models");
    let control: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.join("control.json")).expect("native Model control input"),
    )
    .expect("native Model control JSON");
    let pieces = [0, 1, 2].map(|index| {
        directory.join(
            control["root"]["children"][0]["model_paths"][index]
                .as_str()
                .expect("native Model piece path"),
        )
    });
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&directory, name);
    context.screen_width = 854.0;
    context.music_length_seconds = if manual { 0.1 } else { 0.0 };
    let compiled = compile_song_lua(
        &directory.join(if manual { "manual.lua" } else { "default.lua" }),
        &context,
    )
    .expect("compile native Model control");
    let local = compiled
        .overlays
        .iter()
        .map(|actor| actor.initial_state)
        .collect::<Vec<_>>();
    let states = actor_conformance::compose_overlay_states(
        &compiled.overlays,
        &local,
        [854.0, 480.0],
        [0.0; 2],
    );
    // Both paths consume the same native mesh and inherited ActorFrame camera.
    // Compare shader clip coordinates as well as divided screen coordinates:
    // a visually similar orthographic placement cannot satisfy perspective W.
    for noteskin in [false, true] {
        let mut overlays = compiled.overlays.clone();
        if noteskin {
            let slots =
                deadsync_assets::noteskin::load_itg_model_slots(&pieces[0], &pieces[1], &pieces[2])
                    .expect("native Model control noteskin slots");
            for actor in &mut overlays {
                if matches!(actor.kind, SongLuaOverlayKind::Model { .. }) {
                    actor.kind = SongLuaOverlayKind::NoteskinActor {
                        slots: slots.clone().into(),
                        texture_samples: Arc::from([]),
                    };
                }
            }
        }
        let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
        let mut checked = 0;
        let mut passes = 0;
        let frames = if manual {
            assert!(
                !compiled.draw_frames.is_empty(),
                "compiled manual Model draws"
            );
            composer.set_draw_frames(&overlays, &compiled.draw_frames);
            composer.render_manual_frame(&overlays, &states, [854.0, 480.0], 0.0, 0.0)
        } else {
            overlays
                .iter()
                .enumerate()
                .filter_map(|(index, actor)| {
                    native["actors"].get(actor.name.as_deref()?).map(|_| {
                        let frame = composer.render_overlay(
                            &overlays,
                            &states,
                            index,
                            [854.0, 480.0],
                            0.0,
                            0.0,
                        );
                        let matrices = composer.model_matrices(&states, index, [854.0, 480.0]);
                        (index, frame, matrices)
                    })
                })
                .collect()
        };
        for (index, frame, matrices) in frames {
            let actor = &overlays[index];
            let Some(expected) = actor
                .name
                .as_deref()
                .and_then(|name| native["actors"].get(name))
            else {
                continue;
            };
            assert!(
                states[index].depth_test,
                "native Model enables depth by default"
            );
            let mut pass = 0;
            for op in &frame.ops {
                let deadlib_render_core::DrawOp::TexturedMesh(run) = op else {
                    panic!("unexpected native Model operation");
                };
                let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                for instance in &frame.tmesh_instances[run.instance_start as usize..]
                    [..run.instance_count as usize]
                {
                    let draw = &expected[pass];
                    assert_eq!(draw["z_test"], 1);
                    assert_eq!(draw["z_write"], true);
                    assert!(run.depth_test, "{:?} pass {pass}: native depth", actor.name);
                    assert_eq!(
                        vertices.len(),
                        draw["vertices"].as_array().unwrap().len(),
                        "{:?} noteskin={noteskin} pass={pass}: native vertex count",
                        actor.name
                    );
                    let matrix = actor_conformance::matrix_rows(
                        frame.cameras[usize::from(run.camera)] * instance.transform(),
                    );
                    let world_matrix = actor_conformance::multiply_matrices(
                        matrices[0],
                        actor_conformance::matrix_rows(instance.transform()),
                    );
                    for (vertex, expected) in
                        vertices.iter().zip(draw["vertices"].as_array().unwrap())
                    {
                        let local = [vertex.pos[0], vertex.pos[1], vertex.pos[2], 1.0];
                        let world = actor_conformance::project_world(world_matrix, local);
                        let view = actor_conformance::project_world(matrices[1], world);
                        let clip = actor_conformance::project_world(matrix, local);
                        let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
                        let screen = [(ndc[0] + 1.0) * 427.0, (1.0 - ndc[1]) * 240.0, ndc[2]];
                        for (field, actual) in [
                            ("local", local.as_slice()),
                            ("world", world.as_slice()),
                            ("view", view.as_slice()),
                            ("clip", clip.as_slice()),
                            ("ndc", ndc.as_slice()),
                            ("screen", screen.as_slice()),
                        ] {
                            for (axis, &actual) in actual.iter().enumerate() {
                                let reference = expected[field][axis].as_f64().unwrap() as f32;
                                assert!(
                                    (actual - reference).abs() <= 0.002,
                                    "{:?} noteskin={noteskin} pass={pass} {field}[{axis}]: {actual} != {reference}",
                                    actor.name
                                );
                                checked += 1;
                            }
                        }
                    }
                    pass += 1;
                    passes += 1;
                }
            }
            assert_eq!(pass, expected.as_array().unwrap().len());
            // A Lua depth override must reach the noteskin path as well.
            if !manual {
                let mut disabled = states.clone();
                disabled[index].depth_test = false;
                let frame =
                    composer.render_overlay(&overlays, &disabled, index, [854.0, 480.0], 0.0, 0.0);
                assert!(frame.ops.iter().all(|op| matches!(op,
                    deadlib_render_core::DrawOp::TexturedMesh(run) if !run.depth_test)));
            }
        }
        assert_eq!(passes, expected_passes);
        assert_eq!(checked, expected_vertices * 22);
    }
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_texture_history_matches_production() {
    check_native_model_textures(
        "model-texture-history",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-texture-history/native.json")),
        true,
        40,
    );
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_texture_replay_matches_production() {
    check_native_model_textures(
        "model-texture-history",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-texture-history/native-frames.json")),
        false,
        604,
    );
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_texture_commands_match_production() {
    check_native_model_textures(
        "model-texture-order",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-song-lua-micro/model-texture-order/native.json")),
        false,
        844,
    );
}

#[cfg(feature = "test-support")]
fn native_model_sample_draws<'a>(sample: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    if let Some(actors) = sample["actors"].as_array() {
        actors.iter().find(|actor| actor["name"] == name).map(|actor| &actor["draws"])
    } else {
        sample["actors"].get(name)
    }
}

#[cfg(feature = "test-support")]
fn native_model_sample_second(sample: &serde_json::Value) -> f32 {
    sample.get("time").or_else(|| sample.get("second"))
        .and_then(serde_json::Value::as_f64).expect("native sample time") as f32
}

#[cfg(feature = "test-support")]
fn check_native_model_textures(name: &str, native: &str, explicit_updates: bool, expected_draws: usize) {
    fn model_paths<'a>(actor: &'a serde_json::Value, name: &str) -> Option<&'a [serde_json::Value]> {
        if actor["name"] == name && actor["kind"] == "model" {
            return actor["model_paths"].as_array().map(Vec::as_slice);
        }
        actor["children"].as_array()?.iter().find_map(|child| model_paths(child, name))
    }
    crate::tests::init_paths();
    let directory = workspace_root().join("tests/fixtures/itgmania-song-lua-micro").join(name);
    let native: serde_json::Value = serde_json::from_str(native).expect("captured native texture clocks");
    let control_path = directory.join("control.json");
    let control: Option<serde_json::Value> = control_path.is_file().then(||
        serde_json::from_slice(&std::fs::read(&control_path).expect("native actor request"))
            .expect("native actor request JSON"));
    let samples = native["samples"].as_array().expect("native update samples");
    let mut previous = 0.0_f32;
    let updates = samples.iter().map(|sample| {
        let second = native_model_sample_second(sample);
        let delta = second - previous;
        previous = second;
        (second, delta)
    }).collect::<Vec<_>>();
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&directory, "texture clocks");
    context.screen_width = 854.0;
    context.music_length_seconds = if explicit_updates { 0.0 } else { previous };
    let compiled = compile_song_lua(&directory.join("default.lua"), &context)
        .expect("compile native texture control");
    let runtime_updates = crate::gameplay::build_song_lua_overlay_update_tracks(
        &compiled, &TimingData::default(), 0.0,
    );
    for noteskin in [false, true] {
        let mut overlays = compiled.overlays.clone();
        let mut tracks = Vec::new();
        for actor in &mut overlays {
            let SongLuaOverlayKind::Model { layers } = &mut actor.kind else {
                tracks.push(Vec::new());
                continue;
            };
            let samples = layers.iter().map(|layer| if explicit_updates {
                deadsync_song_lua::replay_model_texture(layer, &updates)
            } else {
                let actor_name = actor.name.as_deref().expect("named native Model");
                let visible_updates = native["samples"].as_array().unwrap().iter()
                    .filter(|sample| !native_model_sample_draws(sample, actor_name)
                        .expect("named native Model sample").as_array().unwrap().is_empty()).count();
                assert!(layer.texture_samples.len() >= visible_updates,
                    "compiler must retain every visible update for {actor_name}");
                Arc::clone(&layer.texture_samples)
            }).collect::<Vec<_>>();
            assert!(samples.iter().all(|track| !track.is_empty()),
                "{:?}: missing native material metadata: {layers:?}", actor.name);
            if noteskin {
                let actor_name = actor.name.as_deref().expect("named native Model");
                let pieces = if let Some(paths) = control.as_ref()
                    .and_then(|control| model_paths(&control["root"], actor_name)) {
                    assert_eq!(paths.len(), 3, "native Model input pieces");
                    std::array::from_fn::<_, 3, _>(|index| directory.join(paths[index].as_str().unwrap()))
                } else {
                    let piece = directory.join(native["model_pieces"][actor_name].as_str()
                        .unwrap_or_else(|| match actor_name {
                            "Single" => "single.txt",
                            "Repeated" => "repeated.txt",
                            _ => panic!("missing native Model piece for {actor_name}"),
                        }));
                    [piece.clone(), piece.clone(), piece]
                };
                let slots = deadsync_assets::noteskin::load_itg_model_slots(&pieces[0], &pieces[1], &pieces[2])
                    .expect("native animated material slots");
                actor.kind = SongLuaOverlayKind::NoteskinActor {
                    slots: slots.into(), texture_samples: samples.clone().into(),
                };
            } else {
                for (layer, samples) in Arc::make_mut(layers).iter_mut().zip(&samples) {
                    layer.texture_samples = Arc::clone(samples);
                }
            }
            tracks.push(samples);
        }
        let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
        let mut update_cursors = vec![0; runtime_updates.len()];
        let mut message_caches = vec![SongLuaMessageStateCache::default(); overlays.len()];
        let mut checked = 0;
        let mut draws = 0;
        for (ordinal, sample) in samples.iter().enumerate() {
            let second = updates[ordinal].0;
            let local = overlays.iter().enumerate().map(|(index, overlay)| {
                let start = runtime_updates.partition_point(|track| track.overlay_index < index);
                let end = runtime_updates.partition_point(|track| track.overlay_index <= index);
                song_lua_overlay_render_state_from(
                    second, index, overlay, &[], &[], &[], &runtime_updates, start..end,
                    &mut update_cursors, &mut message_caches[index],
                )
            }).collect::<Vec<_>>();
            let states = actor_conformance::compose_overlay_states(
                &overlays, &local, [854.0, 480.0], [second, second],
            );
            for index in 0..overlays.len() {
                let Some(expected) = overlays[index].name.as_deref()
                    .and_then(|name| native_model_sample_draws(sample, name)) else { continue };
                // Material clocks keep running during a Model's own sleep.
                // Their retained history is checked on every native draw;
                // this control does not compare draw suppression itself.
                if expected.as_array().unwrap().is_empty() { continue; }
                if explicit_updates {
                    // A zero-delta Update can change native state. Render the
                    // known prefix so an equal-time future update stays future.
                    let prefix = tracks[index].iter().map(|track|
                        Arc::from(&track[..=ordinal])).collect::<Vec<_>>();
                    match &mut overlays[index].kind {
                        SongLuaOverlayKind::Model { layers } => {
                            for (layer, samples) in Arc::make_mut(layers).iter_mut().zip(prefix) {
                                layer.texture_samples = samples;
                            }
                        }
                        SongLuaOverlayKind::NoteskinActor { texture_samples, .. } =>
                            *texture_samples = prefix.into(),
                        _ => unreachable!("only Model controls have native draws"),
                    }
                }
                let frame = composer.render_overlay(&overlays, &states, index,
                    [854.0, 480.0], second, second);
                let mut pass = 0;
                for op in &frame.ops {
                    let deadlib_render_core::DrawOp::TexturedMesh(run) = op else {
                        panic!("unexpected Model texture operation");
                    };
                    let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                    for instance in &frame.tmesh_instances[run.instance_start as usize..]
                        [..run.instance_count as usize]
                    {
                        let reference = expected[pass]["vertices"].as_array().unwrap();
                        assert_eq!(vertices.len(), reference.len());
                        for (vertex, reference) in vertices.iter().zip(reference) {
                            let uv = deadlib_render_core::textured_mesh_uvs(*vertex, *instance)[0];
                            for axis in 0..2 {
                                let expected = reference["transformed_uv"][axis].as_f64().unwrap() as f32;
                                assert!((uv[axis] - expected).abs() <= 0.000_001,
                                    "{:?} noteskin={noteskin} update={ordinal} second={second} pass={pass} uv[{axis}]: {} != {expected}",
                                    overlays[index].name, uv[axis]);
                                checked += 1;
                            }
                        }
                        pass += 1;
                        draws += 1;
                    }
                }
                assert_eq!(pass, expected.as_array().unwrap().len(),
                    "{:?} noteskin={noteskin} update={ordinal} second={second}", overlays[index].name);
            }
        }
        assert_eq!(draws, expected_draws);
        assert_eq!(checked, expected_draws * 6);
    }
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_material_passes_match_production() {
    crate::tests::init_paths();
    let directory = PathBuf::from(deadsync_song_lua::file_path_string(
        &workspace_root().join("tests/fixtures/itgmania-song-lua-micro/model-texture-images")
            .canonicalize().unwrap()));
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-song-lua-micro/model-texture-images/native.json"
    )))
    .expect("independent native material image observations");
    let mut context =
        deadsync_song_lua::SongLuaCompileContext::new(&directory, "secondary materials");
    context.screen_width = 854.0;
    context.music_length_seconds = 1.0;
    let compiled = compile_song_lua(&directory.join("default.lua"), &context)
        .expect("compile paired native material control");
    let model_index = compiled
        .overlays
        .iter()
        .position(|actor| actor.name.as_deref() == Some("Animated"))
        .expect("named native Model");
    for noteskin in [false, true] {
        let mut overlays = compiled.overlays.clone();
        if noteskin {
            let SongLuaOverlayKind::Model { layers } = &overlays[model_index].kind else {
                panic!("compiled Model");
            };
            let tracks = layers
                .iter()
                .map(|layer| Arc::clone(&layer.texture_samples))
                .collect();
            let piece = directory.join("model.txt");
            overlays[model_index].kind = SongLuaOverlayKind::NoteskinActor {
                slots: deadsync_assets::noteskin::load_itg_model_slots(&piece, &piece, &piece)
                    .expect("native material slots"),
                texture_samples: tracks,
            };
        }
        let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
        let states = overlays
            .iter()
            .map(|actor| actor.initial_state)
            .collect::<Vec<_>>();
        let mut checked = 0;
        for (ordinal, sample) in native["samples"].as_array().unwrap().iter().enumerate() {
            let expected = native_model_sample_draws(sample, "Animated").unwrap().as_array().unwrap();
            let second = native_model_sample_second(sample);
            let frame = composer.render_overlay(
                &overlays,
                &states,
                model_index,
                [854.0, 480.0],
                second,
                second,
            );
            let actual = frame
                .ops
                .iter()
                .flat_map(|op| {
                    let deadlib_render_core::DrawOp::TexturedMesh(run) = op else {
                        panic!("production Model mesh");
                    };
                    frame.tmesh_instances[run.instance_start as usize..]
                        [..run.instance_count as usize]
                        .iter()
                        .map(move |instance| (run, instance))
                })
                .collect::<Vec<_>>();
            assert_eq!(
                actual.len(),
                expected.len(),
                "noteskin={noteskin} update={ordinal}: native material passes"
            );
            for (pass, ((run, instance), reference)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(
                    run.additive_texture, 0,
                    "separate material passes have one bound image"
                );
                assert_ne!(run.texture_handle, 0, "submit a bound material image");
                let deadlib_render_core::MeshSampler::Override { filter, wrap } = run
                    .sampler
                    .expect("production Model submits per-draw sampler state")
                else {
                    panic!("production Model overrides filtering and wrapping");
                };
                assert_eq!(
                    filter == deadlib_render_core::SamplerFilter::Linear,
                    reference["texture_filtering"].as_bool().unwrap(),
                    "noteskin={noteskin} update={ordinal} pass={pass} native filtering"
                );
                assert_eq!(
                    wrap == deadlib_render_core::SamplerWrap::Repeat,
                    reference["texture_wrapping"].as_bool().unwrap(),
                    "noteskin={noteskin} update={ordinal} pass={pass} native wrapping"
                );
                let blend = match run.blend {
                    BlendMode::Alpha => 0,
                    BlendMode::Add => 1,
                    _ => usize::MAX,
                };
                assert_eq!(blend, reference["blend_mode"].as_u64().unwrap() as usize);
                let mode = if instance.texture_mask > 0.5 {
                    "glow"
                } else {
                    "modulate"
                };
                assert_eq!(mode, reference["texture_mode"].as_str().unwrap());
                let image = Path::new(reference["texture"].as_str().unwrap())
                    .file_name()
                    .unwrap();
                let expected_key = deadsync_assets::textures::model_texture_key(
                    &deadsync_assets::textures::canonical_texture_key(
                        deadsync_song_lua::file_path_string(&directory.join(image))));
                assert_eq!(
                    composer.texture_key(run.texture_handle), expected_key,
                    "noteskin={noteskin} update={ordinal} pass={pass}: native image binding"
                );
                let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                assert_eq!(
                    vertices.len(),
                    reference["vertices"].as_array().unwrap().len()
                );
                for (vertex, native_vertex) in vertices
                    .iter()
                    .zip(reference["vertices"].as_array().unwrap())
                {
                    assert_eq!(
                        vertex.normal[3] as u8 & 4,
                        0,
                        "no combined secondary shader stage"
                    );
                    let uv = deadlib_render_core::textured_mesh_uvs(*vertex, **instance)[0];
                    for axis in 0..2 {
                        let native_uv =
                            native_vertex["transformed_uv"][axis].as_f64().unwrap() as f32;
                        let expected_uv = native_uv;
                        assert!(
                            (uv[axis] - expected_uv).abs() <= 0.000_001,
                            "noteskin={noteskin} update={ordinal} pass={pass} uv[{axis}]: {} != {expected_uv}",
                            uv[axis]
                        );
                        checked += 1;
                    }
                    for axis in 0..4 {
                        let material = &reference["material"];
                        let mut color = material["diffuse"][axis].as_f64().unwrap() as f32;
                        if axis != 3 {
                            color += material["emissive"][axis].as_f64().unwrap() as f32
                                + material["ambient"][axis].as_f64().unwrap() as f32;
                        }
                        let expected_color = color.clamp(0.0, 1.0)
                            * native_vertex["color"][axis].as_f64().unwrap() as f32
                            / 255.0;
                        let color = vertex.color[axis] * instance.tint[axis];
                        assert!(
                            (color - expected_color).abs() <= 0.000_001,
                            "noteskin={noteskin} update={ordinal} pass={pass} color[{axis}]: {color} != {expected_color}"
                        );
                    }
                }
            }
        }
        assert_eq!(checked, 1098);
    }
}

#[test]
#[cfg(feature = "test-support")]
fn native_model_material_mapping_matches_production() {
    crate::tests::init_paths();
    let directory = workspace_root().join("tests/fixtures/itgmania-song-lua-micro/model-material-mapping");
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-song-lua-micro/model-material-mapping/native.json")))
        .expect("independent native per-material sphere states");
    let context = deadsync_song_lua::SongLuaCompileContext::new(&directory, "material mapping");
    let compiled = compile_song_lua(&directory.join("default.lua"), &context)
        .expect("compile paired native sphere control");
    for noteskin in [false, true] {
        let mut overlays = compiled.overlays.clone();
        if noteskin {
            for actor in &mut overlays {
                let Some(piece) = actor.name.as_deref().and_then(|name| native["model_pieces"][name].as_str())
                    else { continue };
                let SongLuaOverlayKind::Model { layers } = &actor.kind else { panic!("compiled Model") };
                let texture_samples = layers.iter().map(|layer| Arc::clone(&layer.texture_samples)).collect();
                let piece = directory.join(piece);
                actor.kind = SongLuaOverlayKind::NoteskinActor {
                    slots: deadsync_assets::noteskin::load_itg_model_slots(&piece, &piece, &piece)
                        .expect("native sphere material slots"),
                    texture_samples,
                };
            }
        }
        let mut composer = actor_conformance::WholeSongComposer::new(&overlays, MEDIA_PROBES.movie_dimensions);
        let states = overlays.iter().map(|actor| actor.initial_state).collect::<Vec<_>>();
        let mut checked = 0;
        for (index, actor) in overlays.iter().enumerate() {
            let Some(expected) = actor.name.as_deref().and_then(|name| native["actors"][name].as_array())
                else { continue };
            let frame = composer.render_overlay(&overlays, &states, index, [854.0, 480.0], 0.0, 0.0);
            let actual = frame.ops.iter().flat_map(|op| {
                let deadlib_render_core::DrawOp::TexturedMesh(run) = op else { panic!("production Model mesh") };
                frame.tmesh_instances[run.instance_start as usize..][..run.instance_count as usize]
                    .iter().map(move |instance| (run, instance))
            }).collect::<Vec<_>>();
            assert_eq!(actual.len(), expected.len(), "noteskin={noteskin} actor={:?}", actor.name);
            for ((run, instance), reference) in actual.iter().zip(expected) {
                assert_eq!(run.additive_texture, 0);
                let geometry = &frame.tmesh_geometries[run.geometry as usize];
                for vertex in geometry.vertices.iter() {
                    let sphere = instance.texture_mask <= 0.5 && vertex.normal[3] as u8 & 1 != 0;
                    assert_eq!(sphere, reference["sphere_environment"].as_bool().unwrap(),
                        "noteskin={noteskin} actor={:?}: retain this pass's sphere geometry", actor.name);
                    assert_eq!(vertex.normal[3] as u8 & 4, 0);
                    checked += 1;
                }
            }
        }
        // The native command capture observes sphere state, before GPU texgen.
        // Sphere-generated UVs and framebuffer results still need a GPU oracle.
        assert_eq!(checked, 18);
    }
}

#[test]
fn song_lua_model_builds_textured_mesh_layers() {
    let texture_key = "song-lua-model-texture.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(texture_key.clone(), deadlib_image::RgbaImage::new(16, 16));
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Model {
            layers: Arc::from(vec![SongLuaOverlayModelLayer {
                material: None,
                texture_key: Arc::from(texture_key.as_str()),
                additive: None,
                vertices: Arc::from(vec![
                    TexturedMeshVertex {
                        normal: [0.0; 4],
                        pos: [0.0, 0.0, 0.0],
                        uv: [0.0, 0.0],
                        tex_matrix_scale: [1.0, 1.0],
                        color: [1.0, 1.0, 1.0, 1.0],
                    },
                    TexturedMeshVertex {
                        normal: [0.0; 4],
                        pos: [16.0, 0.0, 0.0],
                        uv: [1.0, 0.0],
                        tex_matrix_scale: [1.0, 1.0],
                        color: [1.0, 1.0, 1.0, 1.0],
                    },
                    TexturedMeshVertex {
                        normal: [0.0; 4],
                        pos: [0.0, 16.0, 0.0],
                        uv: [0.0, 1.0],
                        tex_matrix_scale: [1.0, 1.0],
                        color: [1.0, 1.0, 1.0, 1.0],
                    },
                ]),
                model_size: [16.0, 16.0],
                uv_scale: [1.0, 1.0],
                uv_offset: [0.125, 0.25],
                uv_tex_shift: [0.0, 0.0],
                uv_velocity: [0.0, -1.0],
                uv_cycle_seconds: Some(2.0),
                texture_frames: Arc::from([]),
                additive_frames: Arc::from([]),
                texture_samples: Arc::from([]),
                draw: SongLuaOverlayModelDraw {
                    pos: [2.0, 3.0, 4.0],
                    rot: [0.0, 0.0, 0.0],
                    zoom: [1.0, 1.0, 1.0],
                    tint: [1.0, 0.5, 0.25, 0.75],
                    vert_align: 0.5,
                    blend_add: false,
                    visible: true,
                },
            }]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 12.0,
            y: 24.0,
            texcoord_offset: Some([0.25, -0.125]),
            diffuse: [0.5, 0.25, 0.75, 0.5],
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        323,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        1.0,
    )
    .expect_actors("Model overlay should render");
    let actor = &model_meshes(&actor)[0];

    let Actor::TexturedMesh {
        offset,
        texture,
        tint,
        vertices,
        z,
        blend,
        uv_offset,
        uv_tex_shift,
        ..
    } = &actor
    else {
        panic!("expected textured mesh model layer");
    };
    assert_eq!(*offset, [12.0, 24.0]);
    assert!(
        matches!(texture, deadlib_present::actors::MeshTexture::Key(key) if key.as_ref() == texture_key.as_str())
    );
    assert_eq!(*tint, [0.5, 0.125, 0.1875, 0.375]);
    assert_eq!(*z, 323);
    assert_eq!(*blend, BlendMode::Alpha);
    assert_eq!(*uv_offset, [0.375, -0.375]);
    assert_eq!(*uv_tex_shift, [0.25, -0.625]);
    assert_eq!(vertices.len(), 3);

    let SongLuaOverlayKind::Model { layers } = &overlay.kind else {
        unreachable!("test overlay is a model");
    };
    let multi_layer = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Model {
            layers: Arc::from(vec![
                layers[0].clone(),
                layers[0].clone(),
                layers[0].clone(),
            ]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let multi_state = SongLuaOverlayState {
        x: 12.0,
        y: 24.0,
        glow: [0.25, 0.5, 0.75, 0.5],
        ..SongLuaOverlayState::default()
    };
    let expected = build_song_lua_overlay_actor(
        &multi_layer,
        multi_state,
        None,
        &asset_manager,
        323,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        1.0,
    )
    .expect_actors("multi-layer model should render");
    let mut direct = Vec::with_capacity(expected.len());
    assert_eq!(
        append_song_lua_multi_actor_overlay(
            &mut direct,
            &multi_layer,
            multi_state,
            None,
            &asset_manager,
            323,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            1.0,
            None,
        ),
        Some(true)
    );
    assert_eq!(model_meshes(&expected).len(), 6);
    assert_eq!(format!("{expected:?}"), format!("{direct:?}"));

    let mut scratches = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&multi_layer));
    let mut model_scratch = scratches.pop().expect("model scratch should be prewarmed");
    let prewarmed = model_scratch
        .model_passes
        .as_ref()
        .expect("model glow vertices should be compiled during entry")
        .iter().map(|passes| Arc::clone(&passes.as_ref().expect("Model geometry").glow))
        .collect::<Vec<_>>();
    assert_eq!(prewarmed.len(), 3);
    let mut warmed = Vec::with_capacity(expected.len());
    let mut append_warmed = |out: &mut Vec<Actor>| {
        out.clear();
        assert_eq!(
            append_song_lua_multi_actor_overlay(
                out,
                &multi_layer,
                multi_state,
                None,
                &asset_manager,
                323,
                screen_width(),
                screen_height(),
                0.0,
                0.0,
                1.0,
                Some(&mut model_scratch),
            ),
            Some(true)
        );
    };
    append_warmed(&mut warmed);
    let mut normalized = warmed.clone();
    for actor in &mut normalized {
        if let Actor::TexturedMesh { geom_cache_key, .. } = actor {
            *geom_cache_key = INVALID_TMESH_CACHE_KEY;
        }
    }
    assert_eq!(format!("{expected:?}"), format!("{normalized:?}"));
    let warmed_meshes = model_meshes(&warmed);
    for (layer_index, prewarmed_vertices) in prewarmed.iter().enumerate() {
        let Actor::TexturedMesh {
            geom_cache_key: base_key,
            ..
        } = &warmed_meshes[layer_index]
        else {
            panic!("expected prewarmed static model base mesh");
        };
        let Actor::TexturedMesh {
            vertices,
            geom_cache_key: glow_key,
            blend,
            ..
        } = &warmed_meshes[prewarmed.len() + layer_index]
        else {
            panic!("expected prewarmed static model glow mesh");
        };
        assert_ne!(*base_key, INVALID_TMESH_CACHE_KEY);
        assert_ne!(*glow_key, INVALID_TMESH_CACHE_KEY);
        assert_ne!(base_key, glow_key);
        assert_eq!(*blend, BlendMode::Alpha);
        assert!(Arc::ptr_eq(vertices, prewarmed_vertices));
    }
    append_warmed(&mut warmed);
    let warmed_meshes = model_meshes(&warmed);
    for (layer_index, prewarmed_vertices) in prewarmed.iter().enumerate() {
        let Actor::TexturedMesh { vertices, .. } = &warmed_meshes[prewarmed.len() + layer_index] else {
            panic!("expected prewarmed static model glow mesh");
        };
        assert!(Arc::ptr_eq(vertices, prewarmed_vertices));
    }
}

fn model_meshes(actors: &[Actor]) -> &[Actor] {
    assert!(matches!(actors.first(), Some(Actor::CameraPush { .. })));
    assert!(matches!(actors.last(), Some(Actor::CameraPop)));
    let meshes = &actors[1..actors.len()-1];
    assert!(meshes.iter().all(|actor| matches!(actor, Actor::TexturedMesh { .. })));
    meshes
}

#[test]
fn song_lua_multitap_model_preserves_vertical_squash_in_all_lanes() {
    crate::tests::init_paths();
    let path = workspace_root().join("assets/noteskins/dance/cyber/_down tap note model.txt");
    let slots = deadsync_assets::noteskin::load_itg_model_slots(&path, &path, &path)
        .expect("cyber tap model should load");
    let mut assets = AssetManager::new();
    for slot in slots.iter() {
        assets.queue_texture_upload(slot.texture_key().to_owned(), deadlib_image::RgbaImage::new(16, 16));
    }
    for rotation in [90.0_f32, 0.0, 180.0, 270.0] {
        for squash in [0.9, 1.0, 1.1] {
            let state = song_lua_overlay_compose_state(
                &SongLuaOverlayKind::ActorFrame,
                SongLuaOverlayState {
                    zoom_y: squash,
                    ..Default::default()
                },
                SongLuaOverlayState {
                    rot_x_deg: -3.8146973e-6,
                    rot_z_deg: rotation,
                    ..Default::default()
                },
                854.0,
                480.0,
                [0.0; 2],
            );
            let actors = song_lua_noteskin_actor(
                &slots,
                state,
                &assets,
                323,
                1.0,
                1.0,
                song_lua_overlay_axis_scale(state),
                [1.0; 3],
                [state.rot_x_deg, state.rot_y_deg, state.rot_z_deg],
                [0.0; 3],
                [1.0; 4],
                [0.0; 4],
                BlendMode::Alpha,
                0.0,
                0.0,
            )
            .expect("squashed multitap model should render");
            let actual = first_textured_mesh_transform(&actors);
            // Native ActorFrame scale * child base rotation * Model's Y flip.
            let expected = Matrix4::from_scale(Vector3::new(1.0, squash, 1.0))
                * Matrix4::from_rotation_z(rotation.to_radians())
                * Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0));
            for point in [
                Vector4::new(20.0, 0.0, 0.0, 1.0),
                Vector4::new(0.0, 20.0, 0.0, 1.0),
            ] {
                let actual = actual * point;
                let expected = expected * point;
                assert!(
                    (actual - expected).abs().max_element() < 0.0001,
                    "rotation={rotation}, squash={squash}: {actual:?} != {expected:?}"
                );
            }
        }
    }
}

#[test]
fn song_lua_noteskin_actor_rotation_matches_noteskin_base_rotation() {
    crate::tests::init_paths();
    let model_path =
        workspace_root().join("assets/noteskins/dance/ddr-note/_down tap note model.txt");
    let slots =
        deadsync_assets::noteskin::load_itg_model_slots(&model_path, &model_path, &model_path)
            .expect("ddr-note tap model should load");
    let mut rotated_slots = slots.iter().cloned().collect::<Vec<_>>();
    for slot in &mut rotated_slots {
        slot.set_rotation_deg(90);
    }
    let rotated_slots = Arc::<[SpriteSlot]>::from(rotated_slots.into_boxed_slice());
    let mut asset_manager = AssetManager::new();
    for slot in slots.iter().chain(rotated_slots.iter()) {
        asset_manager
            .queue_texture_upload(slot.texture_key().to_owned(), deadlib_image::RgbaImage::new(16, 16));
    }

    let actor_rotation = song_lua_noteskin_actor(
        &slots,
        SongLuaOverlayState {
            rot_z_deg: 90.0,
            ..SongLuaOverlayState::default()
        },
        &asset_manager,
        323,
        1.0,
        1.0,
        [1.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 90.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
        BlendMode::Alpha,
        0.0,
        0.0,
    )
    .expect("noteskin actor with song-lua rotation should render");
    let mut direct_rotation = Vec::with_capacity(actor_rotation.len());
    assert!(append_song_lua_noteskin_actors(
        &mut direct_rotation,
        &slots,
        &[],
        SongLuaOverlayState {
            rot_z_deg: 90.0,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        323,
        1.0,
        1.0,
        [1.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 90.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
        BlendMode::Alpha,
        0.0,
        0.0,
        None,
    ));
    assert_eq!(
        format!("{actor_rotation:?}"),
        format!("{direct_rotation:?}")
    );
    let base_rotation = song_lua_noteskin_actor(
        &rotated_slots,
        SongLuaOverlayState::default(),
        &asset_manager,
        323,
        1.0,
        1.0,
        [1.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
        BlendMode::Alpha,
        0.0,
        0.0,
    )
    .expect("noteskin actor with pre-rotated slots should render");
    let actor_matrix = first_textured_mesh_transform(&actor_rotation);
    let base_matrix = first_textured_mesh_transform(&base_rotation);
    let actor_cols = actor_matrix.to_cols_array();
    let base_cols = base_matrix.to_cols_array();

    assert!(
        actor_cols
            .iter()
            .zip(base_cols.iter())
            .all(|(left, right)| (left - right).abs() <= 0.000_1)
    );

    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::NoteskinActor {
            slots: Arc::clone(&slots),
            texture_samples: Arc::from([]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let state = SongLuaOverlayState {
        rot_z_deg: 90.0,
        glow: [0.25, 0.5, 0.75, 0.5],
        ..SongLuaOverlayState::default()
    };
    let expected = build_song_lua_overlay_actor(
        &overlay,
        state,
        None,
        &asset_manager,
        323,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        1.0,
    )
    .expect_actors("noteskin model should render");
    let mut scratches = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    let scratch = scratches
        .first_mut()
        .expect("noteskin model scratch should prewarm");
    let prewarmed_glow = scratch
        .model_passes
        .as_ref()
        .expect("noteskin glow geometry should prewarm")
        .iter().map(|passes| passes.as_ref().map(|passes| Arc::clone(&passes.glow)))
        .collect::<Vec<_>>();
    let mut warmed = Vec::with_capacity(expected.len());
    assert_eq!(
        append_song_lua_multi_actor_overlay(
            &mut warmed,
            &overlay,
            state,
            None,
            &asset_manager,
            323,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            1.0,
            Some(scratch),
        ),
        Some(true)
    );
    let mut normalized = warmed.clone();
    for actor in &mut normalized {
        if let Actor::TexturedMesh { geom_cache_key, .. } = actor {
            *geom_cache_key = INVALID_TMESH_CACHE_KEY;
        }
    }
    assert_eq!(format!("{expected:?}"), format!("{normalized:?}"));
    let (base_pass, glow_pass) = model_meshes(&warmed).split_at(slots.len());
    for (slot_index, (base, glow)) in base_pass.iter().zip(glow_pass).enumerate() {
        let Actor::TexturedMesh {
            geom_cache_key: base_key,
            ..
        } = base
        else {
            panic!("expected prewarmed noteskin base mesh");
        };
        let Actor::TexturedMesh {
            vertices,
            geom_cache_key: glow_key,
            blend,
            ..
        } = glow
        else {
            panic!("expected prewarmed noteskin glow mesh");
        };
        assert_ne!(*base_key, INVALID_TMESH_CACHE_KEY);
        assert_ne!(*glow_key, INVALID_TMESH_CACHE_KEY);
        assert_ne!(base_key, glow_key);
        assert_eq!(*blend, BlendMode::Alpha);
        let expected = prewarmed_glow[slot_index]
            .as_ref()
            .expect("rendered model slot should have prewarmed glow geometry");
        assert!(Arc::ptr_eq(vertices, expected));
    }
}

#[test]
fn song_lua_song_meter_display_builds_progress_quad() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::SongMeterDisplay {
            stream_width: 100.0,
            stream_state: SongLuaOverlayState {
                zoom_y: 18.0,
                diffuse: [1.0, 0.0, 0.0, 0.8],
                ..SongLuaOverlayState::default()
            },
            music_length_seconds: 100.0,
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 20.0,
            diffuse: [0.5, 1.0, 1.0, 1.0],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        323,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        25.0,
    )
    .expect_actor("SongMeterDisplay overlay should render");

    match actor {
        Actor::Sprite {
            offset,
            scale,
            tint,
            z,
            visible,
            ..
        } => {
            assert_eq!(offset, [270.0, 20.0]);
            assert_eq!(scale, [25.0, 18.0]);
            assert_eq!(tint, [0.5, 0.0, 0.0, 0.8]);
            assert_eq!(z, 323);
            assert!(visible);
        }
        other => panic!("expected sprite-backed SongMeterDisplay quad, got {other:?}"),
    }
}

#[test]
fn song_lua_graph_display_builds_line_quad() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::GraphDisplay {
            size: [120.0, 60.0],
            body_values: Arc::from([0.5, 0.5]),
            body_state: SongLuaOverlayState {
                visible: false,
                ..SongLuaOverlayState::default()
            },
            line_state: Box::new(SongLuaOverlayState {
                y: 1.0,
                diffuse: [0.8, 0.7, 0.6, 0.5],
                ..SongLuaOverlayState::default()
            }),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 100.0,
            valign: 0.0,
            diffuse: [0.5, 1.0, 1.0, 1.0],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        324,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("GraphDisplay overlay should render");

    match actor {
        Actor::Mesh {
            vertices,
            z,
            visible,
            ..
        } => {
            assert_eq!(z, 324);
            assert_eq!(vertices.len(), 6);
            assert_eq!(vertices[0].pos, [260.0, 131.5]);
            assert_eq!(vertices[1].pos, [260.0, 130.5]);
            assert_eq!(vertices[2].pos, [380.0, 130.5]);
            assert_eq!(vertices[0].color, [0.4, 0.7, 0.6, 0.5]);
            assert!(visible);
        }
        other => panic!("expected mesh-backed GraphDisplay line, got {other:?}"),
    }
}

#[test]
fn song_lua_graph_display_builds_body_and_line_quads() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::GraphDisplay {
            size: [120.0, 60.0],
            body_values: Arc::from([0.25, 0.75]),
            body_state: SongLuaOverlayState {
                diffuse: [0.2, 0.5, 1.0, 0.75],
                ..SongLuaOverlayState::default()
            },
            line_state: Box::new(SongLuaOverlayState {
                y: 1.0,
                diffuse: [0.8, 0.7, 0.6, 0.5],
                ..SongLuaOverlayState::default()
            }),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 100.0,
            valign: 0.0,
            diffuse: [0.5, 1.0, 1.0, 1.0],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        324,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("GraphDisplay overlay should render");

    let Actor::Frame { children, .. } = actor else {
        panic!("expected GraphDisplay body and line frame");
    };
    assert_eq!(children.len(), 2);
    match &children[0] {
        Actor::Mesh {
            vertices, visible, ..
        } => {
            assert_eq!(vertices.len(), 6);
            assert_eq!(vertices[0].pos, [260.0, 145.0]);
            assert_eq!(vertices[1].pos, [260.0, 160.0]);
            assert_eq!(vertices[2].pos, [380.0, 160.0]);
            assert_eq!(vertices[5].pos, [380.0, 115.0]);
            assert_eq!(vertices[0].color, [0.1, 0.5, 1.0, 0.75]);
            assert!(*visible);
        }
        other => panic!("expected mesh-backed GraphDisplay body, got {other:?}"),
    }
    match &children[1] {
        Actor::Mesh { vertices, .. } => {
            assert_eq!(vertices.len(), 6);
            assert_eq!(vertices[0].color, [0.4, 0.7, 0.6, 0.5]);
        }
        other => panic!("expected mesh-backed GraphDisplay line, got {other:?}"),
    }
}

#[test]
fn song_lua_graph_display_reuses_prewarmed_meshes_and_frame() {
    let values = Arc::from([0.25, 0.75]);
    let state = SongLuaOverlayState {
        x: 320.0,
        y: 100.0,
        valign: 0.0,
        diffuse: [0.5, 1.0, 1.0, 1.0],
        ..SongLuaOverlayState::default()
    };
    let body_state = SongLuaOverlayState {
        diffuse: [0.2, 0.5, 1.0, 0.75],
        ..SongLuaOverlayState::default()
    };
    let line_state = SongLuaOverlayState {
        y: 1.0,
        diffuse: [0.8, 0.7, 0.6, 0.5],
        ..SongLuaOverlayState::default()
    };
    let mut scratch = SongLuaProjectedMeshScratch::graph(6);
    let build = |scratch: &mut SongLuaProjectedMeshScratch| {
        song_lua_graph_display_actor(
            state,
            &values,
            body_state,
            line_state,
            [120.0, 60.0],
            1.0,
            1.0,
            324,
            Some(scratch),
        )
        .expect("GraphDisplay should render")
    };

    let actor = build(&mut scratch);
    let Actor::SharedFrame { children, .. } = &actor else {
        panic!("expected reused GraphDisplay shared frame, got {actor:?}");
    };
    let [
        Actor::Frame {
            children: graph_children,
            ..
        },
    ] = children.as_ref()
    else {
        panic!("expected GraphDisplay identity frame");
    };
    let [
        Actor::ReusableMesh {
            vertices: body_vertices,
            ..
        },
        Actor::ReusableMesh {
            vertices: line_vertices,
            ..
        },
    ] = graph_children.as_slice()
    else {
        panic!("expected reusable GraphDisplay body and line meshes");
    };
    assert_eq!(body_vertices[0].pos, [260.0, 145.0]);
    assert_eq!(body_vertices[5].pos, [380.0, 115.0]);
    assert_eq!(line_vertices[0].color, [0.4, 0.7, 0.6, 0.5]);
    let body_ptr = Arc::as_ptr(body_vertices);
    let line_ptr = Arc::as_ptr(line_vertices);
    drop(actor);

    let next = build(&mut scratch);
    let Actor::SharedFrame { children, .. } = &next else {
        panic!("expected reused GraphDisplay shared frame");
    };
    let [
        Actor::Frame {
            children: graph_children,
            ..
        },
    ] = children.as_ref()
    else {
        panic!("expected GraphDisplay identity frame");
    };
    let [
        Actor::ReusableMesh {
            vertices: next_body,
            ..
        },
        Actor::ReusableMesh {
            vertices: next_line,
            ..
        },
    ] = graph_children.as_slice()
    else {
        panic!("expected reusable GraphDisplay body and line meshes");
    };
    assert_eq!(Arc::as_ptr(next_body), body_ptr);
    assert_eq!(Arc::as_ptr(next_line), line_ptr);
    assert_eq!(scratch.replacements, 0);
    assert_eq!(
        scratch.graph_frame.as_ref().unwrap().stats().replacements,
        0
    );
    assert_eq!(scratch.graph_frame.as_ref().unwrap().stats().growths, 0);

    let changed_state = SongLuaOverlayState {
        x: state.x + 10.0,
        ..state
    };
    let changed = song_lua_graph_display_actor(
        changed_state,
        &values,
        body_state,
        line_state,
        [120.0, 60.0],
        1.0,
        1.0,
        324,
        Some(&mut scratch),
    )
    .expect("changed GraphDisplay should render");
    let Actor::SharedFrame { children, .. } = &changed else {
        panic!("expected changed GraphDisplay shared frame");
    };
    let [
        Actor::Frame {
            children: graph_children,
            ..
        },
    ] = children.as_ref()
    else {
        panic!("expected changed GraphDisplay identity frame");
    };
    let [
        Actor::ReusableMesh { vertices: body, .. },
        Actor::ReusableMesh { vertices: line, .. },
    ] = graph_children.as_slice()
    else {
        panic!("expected changed reusable GraphDisplay meshes");
    };
    assert_eq!(body[0].pos, [270.0, 145.0]);
    assert_ne!(Arc::as_ptr(body), body_ptr);
    assert_ne!(Arc::as_ptr(line), line_ptr);
    assert_eq!(scratch.replacements, 2);
}

#[test]
fn song_lua_quad_uses_textured_mesh_under_perspective_camera() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            rot_x_deg: 45.0,
            ..SongLuaOverlayState::default()
        },
        Some(SongLuaOverlayState {
            fov: Some(120.0),
            ..SongLuaOverlayState::default()
        }),
        &AssetManager::new(),
        654,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("perspective song lua quad should render");

    match actor {
        Actor::TexturedMesh {
            texture,
            vertices,
            z,
            ..
        } => {
            assert_eq!(z, 654);
            assert_eq!(vertices.len(), 6);
            let deadlib_present::actors::MeshTexture::Key(texture) = texture else {
                panic!("file-backed glow mesh")
            };
            assert!(Arc::ptr_eq(&texture, &white_texture_key()));
        }
        other => panic!("expected projected textured mesh, got {other:?}"),
    }
}

#[test]
fn song_lua_quad_applies_bounce_effect_offset_at_runtime() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            effect_mode: deadlib_present::anim::EffectMode::Bounce,
            effect_clock: deadlib_present::anim::EffectClock::Beat,
            effect_period: 2.0,
            effect_offset: 1.0,
            effect_magnitude: [10.0, 20.0, 5.0],
            z_bias: 2.5,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        777,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("effect quad should render");

    match actor {
        Actor::Sprite {
            offset,
            world_z,
            scale,
            z,
            ..
        } => {
            let x_scale = screen_width() / 640.0;
            let y_scale = screen_height() / 480.0;
            assert_eq!(z, 777);
            assert!((320.0_f32 + 10.0).mul_add(-x_scale, offset[0]).abs() <= 0.000_1);
            assert!((240.0_f32 + 20.0).mul_add(-y_scale, offset[1]).abs() <= 0.000_1);
            assert!((world_z - 7.5).abs() <= 0.000_1);
            assert!(scale[0] > 0.0);
            assert!(scale[1] > 0.0);
        }
        other => panic!("expected sprite-backed quad, got {other:?}"),
    }
}

#[test]
fn song_lua_effect_clock_advances_and_seeks_across_wraps() {
    use deadlib_present::anim::{EffectClock, EffectMode};
    use deadsync_song_lua::{
        SongLuaOverlayRuntimeUpdateSample as Sample, SongLuaOverlayRuntimeUpdateTrack as Track,
        SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Value,
    };
    let tracks = [Track {
        overlay_index: 0,
        target: Target::EffectTime,
        samples: vec![
            Sample {
                second: 1000.0,
                value: Value::Vec2([1000.0, 0.234375]),
            },
            Sample {
                second: 1000.03125,
                value: Value::Vec2([1000.03125, 0.015625]),
            },
        ],
    }];
    for effect_clock in [EffectClock::Time, EffectClock::Beat] {
        let mut cursors = [0];
        let mut state = SongLuaOverlayState {
            effect_mode: EffectMode::GlowShift,
            effect_clock,
            effect_period: 0.25,
            ..SongLuaOverlayState::default()
        };
        for (now, expected) in [
            (1000.0078125, 0.2421875),
            (1000.03125, 0.015625),
            (1000.0390625, 0.0234375),
            (1000.0078125, 0.2421875),
        ] {
            apply_song_lua_overlay_runtime_updates_for(
                now,
                &tracks,
                0..1,
                &mut cursors,
                &mut state,
            );
            let clock = match effect_clock {
                EffectClock::Time => [now, 7.0],
                EffectClock::Beat => [7.0, now],
            };
            let expected = match effect_clock {
                EffectClock::Time => [expected, 7.0],
                EffectClock::Beat => [7.0, expected],
            };
            assert_eq!(song_lua_effect_clock(state, clock), expected);
            let stopped = SongLuaOverlayState {
                effect_mode: EffectMode::None,
                ..state
            };
            assert_eq!(song_lua_effect_clock(stopped, clock), clock);
        }
    }
}

#[test]
fn song_lua_vibrate_applies_effect_magnitude_at_runtime() {
    let state = SongLuaOverlayState {
        effect_magnitude: [20.0, 10.0, 5.0],
        ..SongLuaOverlayState::default()
    };
    let mut tint = [1.0; 4];
    let mut glow = [0.0; 4];
    let mut still = [0.0; 3];
    let mut scale = [1.0; 3];
    let mut rotation = [0.0; 3];
    song_lua_apply_overlay_effect(
        state,
        0.5,
        0.0,
        0,
        &mut tint,
        &mut glow,
        &mut still,
        &mut scale,
        &mut rotation,
    );
    assert_eq!(still, [0.0; 3]);

    let state = SongLuaOverlayState {
        vibrate: true,
        ..state
    };
    let mut shaken = [0.0; 3];
    song_lua_apply_overlay_effect(
        state,
        0.5,
        0.0,
        0,
        &mut tint,
        &mut glow,
        &mut shaken,
        &mut scale,
        &mut rotation,
    );
    assert!(shaken.iter().any(|value| value.abs() > 0.001));
    assert!(shaken[0].abs() <= state.effect_magnitude[0]);
    assert!(shaken[1].abs() <= state.effect_magnitude[1]);
    assert!(shaken[2].abs() <= state.effect_magnitude[2]);

    let mut same_frame = [0.0; 3];
    song_lua_apply_overlay_effect(
        state,
        0.51,
        0.0,
        0,
        &mut tint,
        &mut glow,
        &mut same_frame,
        &mut scale,
        &mut rotation,
    );
    assert_eq!(same_frame, shaken);

    let mut next_frame = [0.0; 3];
    song_lua_apply_overlay_effect(
        state,
        0.52,
        0.0,
        0,
        &mut tint,
        &mut glow,
        &mut next_frame,
        &mut scale,
        &mut rotation,
    );
    assert_ne!(next_frame, shaken);
}

#[test]
fn song_lua_quad_applies_custom_effect_timing_at_runtime() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            effect_mode: deadlib_present::anim::EffectMode::Bob,
            effect_clock: deadlib_present::anim::EffectClock::Time,
            effect_period: 2.0,
            effect_timing: Some([0.0, 1.0, 0.0, 0.0, 1.0]),
            effect_magnitude: [10.0, 20.0, 5.0],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        778,
        640.0,
        480.0,
        0.5,
        0.0,
        0.0,
    )
    .expect_actor("custom-timed effect quad should render");

    match actor {
        Actor::Sprite {
            offset, world_z, z, ..
        } => {
            let x_scale = screen_width() / 640.0;
            let y_scale = screen_height() / 480.0;
            assert_eq!(z, 778);
            assert!(320.0f32.mul_add(-x_scale, offset[0]).abs() <= 0.000_1);
            assert!(240.0f32.mul_add(-y_scale, offset[1]).abs() <= 0.000_1);
            assert!(world_z.abs() <= 0.000_1);
        }
        other => panic!("expected sprite-backed quad, got {other:?}"),
    }
}

#[test]
fn song_lua_quad_applies_rainbow_tint_at_runtime() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            rainbow: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        779,
        640.0,
        480.0,
        0.5,
        0.0,
        0.5,
    )
    .expect_actor("rainbow quad should render");

    match actor {
        Actor::Sprite { tint, z, .. } => {
            assert_eq!(z, 779);
            for (actual, native) in tint.into_iter().zip([1.0, 0.25, 0.25, 1.0]) {
                assert!((actual - native).abs() < 0.000_001);
            }
        }
        other => panic!("expected rainbow sprite-backed quad, got {other:?}"),
    }
}

#[test]
fn song_lua_bitmaptext_applies_rainbow_scroll_at_runtime() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("ABC"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    let actor = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            rainbow_scroll: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        780,
        640.0,
        480.0,
        0.0,
        0.0,
        0.4,
        None,
        scratch.first_mut(),
    )
    .expect_actor("rainbow-scroll bitmap text should render");

    match actor {
        Actor::Text { attributes, z, .. } => {
            assert_eq!(z, 780);
            assert!(matches!(attributes, TextAttributes::Shared(_)));
            assert_eq!(attributes.len(), 3);
            assert_eq!(attributes[0].color, [0.4, 0.3, 0.5, 1.0]);
            assert_eq!(attributes[1].color, [0.2, 0.6, 1.0, 1.0]);
            assert_eq!(attributes[2].color, [0.2, 0.8, 0.8, 1.0]);
        }
        other => panic!("expected rainbow-scroll bitmap text actor, got {other:?}"),
    }
}

#[test]
fn song_lua_bitmaptext_rainbow_replaces_inherited_diffuse_but_preserves_stroke_opacity() {
    // ITGmania BitmapText::DrawPrimitives gates on diffuse alpha, draws the
    // stroke with that alpha, then assigns opaque palette RGBA to every glyph.
    let default_stroke = [0.6, 0.5, 0.4, 0.7];
    let mut assets = AssetManager::new();
    assets.register_font("rainbow_test", deadlib_present::font::Font {
        glyph_map: Default::default(),
        ascii_glyphs: Box::new(std::array::from_fn(|_| None)),
        default_glyph: None,
        line_spacing: 1,
        height: 1,
        fallback_font_name: None,
        cache_tag: 0,
        chain_key: 0,
        default_stroke_color: default_stroke,
        stroke_texture_map: Default::default(),
        texture_hints_map: Default::default(),
    });
    let mut overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "rainbow_test",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::from("111"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: Some([0.2, 0.3, 0.4, 0.8]),
            attributes: Arc::from([TextAttribute {
                start: 0,
                length: 3,
                color: [0.1, 0.2, 0.3, 0.4],
                vertex_colors: None,
                glow: None,
            }]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    for requested_stroke in [Some([0.2, 0.3, 0.4, 0.8]), None] {
        let SongLuaOverlayKind::BitmapText { stroke_color, .. } = &mut overlay.kind else {
            unreachable!();
        };
        *stroke_color = requested_stroke;
        for (alpha, effect_alpha) in [(1.0, 1.0), (0.5, 1.0), (0.0, 1.0), (1.0, 0.0)] {
            let mut state = song_lua_overlay_compose_state(
                &SongLuaOverlayKind::ActorFrame,
                SongLuaOverlayState {
                    diffuse: [0.5, 0.25, 0.75, 0.5],
                    ..Default::default()
                },
                SongLuaOverlayState {
                    rainbow_scroll: true,
                    mult_attrs_with_diffuse: true,
                    diffuse: [0.2255, 0.2255, 0.2255, alpha],
                    ..Default::default()
                },
                640.0,
                480.0,
                [0.0; 2],
            );
            assert!(state.rainbow_scroll, "parent composition retains the text flag");
            if effect_alpha == 0.0 {
                // Composition evaluates child effects. Attach this effect after
                // composition to exercise the builder's later zero-alpha gate.
                assert!(state.diffuse[3] > 0.0);
                state.effect_mode = deadlib_present::anim::EffectMode::DiffuseBlink;
                state.effect_period = 1.0;
                state.effect_color1 = [0.2255, 0.2255, 0.2255, 0.0];
                state.effect_color2 = state.effect_color1;
            }
            let actors = build_song_lua_overlay_actor_with_scratch(
                &overlay, state, None, &assets, 780, 640.0, 480.0,
                0.0, 0.0, 0.05, None, scratch.first_mut(),
            );
            if alpha == 0.0 {
                assert!(actors.is_none(), "zero diffuse alpha still suppresses the native diffuse pass");
                continue;
            }
            let Actor::Text { color, stroke_color, attributes, .. } =
                actors.expect_actor("nonzero source alpha reaches the text draw builder")
            else {
                panic!("expected bitmap text");
            };
            assert_eq!(attributes.len(), 3);
            for (attribute, mut expected) in attributes.iter().zip([
                [1.0, 0.0, 0.4, 1.0],
                [0.8, 0.2, 0.6, 1.0],
                [0.4, 0.3, 0.5, 1.0],
            ]) {
                expected[3] = effect_alpha;
                let rendered: [f32; 4] = std::array::from_fn(|i| attribute.color[i] * color[i]);
                assert_eq!(rendered, expected, "rainbow replaces RGBA while preserving the post-effect zero-alpha gate");
            }
            let mut expected_stroke = requested_stroke.unwrap_or(default_stroke);
            expected_stroke[3] *= state.diffuse[3] * effect_alpha;
            assert_eq!(stroke_color, Some(expected_stroke));
        }
    }
}

#[test]
fn song_lua_bitmaptext_rainbow_tracks_live_text_after_prewarming() {
    let mut overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::from("111111111"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    let palette = [
        [1.0, 0.0, 0.4, 1.0], [0.8, 0.2, 0.6, 1.0],
        [0.4, 0.3, 0.5, 1.0], [0.2, 0.6, 1.0, 1.0],
        [0.2, 0.8, 0.8, 1.0], [0.2, 0.8, 0.4, 1.0],
        [1.0, 0.8, 0.2, 1.0],
    ];
    for (phase, (published, uppercase, expected)) in [
        ("111111111", false, "111111111"),
        ("111111111111111111", false, "111111111111111111"),
        ("1", false, "1"),
        ("éé", false, "éé"),
        ("abcd", false, "abcd"), // Same byte length as éé, different glyph count.
        ("mélange", true, "MÉLANGE"),
        ("ab", true, "AB"),
    ].into_iter().enumerate() {
        let SongLuaOverlayKind::BitmapText { text, .. } = &mut overlay.kind else {
            unreachable!();
        };
        // Live content publication replaces this field without rebuilding the
        // song's warmed draw scratch or adding baked text_changes entries.
        *text = Arc::from(published);
        let Actor::Text { content, attributes, .. } = build_song_lua_overlay_actor_with_scratch(
            &overlay,
            SongLuaOverlayState { rainbow_scroll: true, uppercase, ..Default::default() },
            None, &AssetManager::new(), 780, 640.0, 480.0,
            0.0, 0.0,
            SongLuaDrawTime { animation_elapsed: 0.0, uptime_seconds: phase as f64 * 0.2 + 0.05 },
            None, scratch.first_mut(),
        ).expect_actor("live rainbow text should render") else {
            panic!("expected bitmap text");
        };
        assert_eq!(content.as_str(), expected);
        assert_eq!(attributes.len(), expected.chars().count(), "{published:?}");
        for (index, attribute) in attributes.iter().enumerate() {
            assert_eq!((attribute.start, attribute.length), (index, 1));
            assert_eq!(attribute.color, palette[(phase + index) % palette.len()],
                "live glyph {index} of {published:?} at palette phase {phase}");
        }
    }
}

#[test]
fn song_lua_countdown_renders_precompiled_text() {
    let mut overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::from(""),
            text_changes_in_seconds: false,
            text_changes: Arc::from([
                (104.0, Arc::from("3")),
                (112.0_f32.next_up(), Arc::from("2")),
            ]),
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    assert!(scratch[0].text_attribute_capacity >= 1);
    for in_seconds in [false, true] {
        let SongLuaOverlayKind::BitmapText {
            text_changes_in_seconds,
            ..
        } = &mut overlay.kind
        else {
            unreachable!()
        };
        *text_changes_in_seconds = in_seconds;
        for uppercase in [false, true] {
            for (beat, expected) in [(111.0, "3"), (112.0, "3"), (112.01, "2"), (111.0, "3")] {
                let actor = build_song_lua_overlay_actor_with_scratch(
                    &overlay,
                    SongLuaOverlayState {
                        uppercase,
                        ..Default::default()
                    },
                    None,
                    &AssetManager::new(),
                    780,
                    640.0,
                    480.0,
                    if in_seconds { beat } else { 0.0 },
                    if in_seconds { 104.0 } else { beat },
                    0.0,
                    None,
                    scratch.first_mut(),
                )
                .expect_actor("countdown should render");
                let Actor::Text { content, .. } = actor else {
                    panic!("countdown must be text");
                };
                assert_eq!(content.as_str(), expected);
            }
        }
    }
}

#[test]
fn long_song_lua_rainbow_text_uses_prewarmed_current_phase_buffer() {
    let text = "R".repeat(SONG_LUA_RAINBOW_TEXT_PREWARM_MAX_CHARS + 17);
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::from(text.as_str()),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    assert!(scratch[0].rainbow_text_attributes.is_none());
    assert!(scratch[0].text_attribute_capacity >= text.chars().count());

    let actor = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            rainbow_scroll: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        780,
        640.0,
        480.0,
        0.0,
        0.0,
        0.4,
        None,
        scratch.first_mut(),
    )
    .expect_actor("long rainbow-scroll bitmap text should render");

    let Actor::Text {
        attributes: TextAttributes::Reusable(attributes),
        ..
    } = actor
    else {
        panic!("expected text with reusable rainbow attributes");
    };
    assert_eq!(attributes.len(), text.chars().count());
    assert_eq!(attributes[0].color, [0.4, 0.3, 0.5, 1.0]);
    assert_eq!(attributes[1].color, [0.2, 0.6, 1.0, 1.0]);
    assert_eq!(scratch[0].replacements, 0);
}

#[test]
fn song_lua_bitmaptext_shares_compiled_attributes() {
    let compiled: Arc<[TextAttribute]> = Arc::from([TextAttribute {
        start: 1,
        length: 2,
        color: [0.2, 0.4, 0.6, 0.8],
        vertex_colors: None,
        glow: None,
    }]);
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("ATTR"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: Arc::clone(&compiled),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    let actor = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState::default(),
        None,
        &AssetManager::new(),
        781,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actor("compiled text attributes should render");

    let Actor::Text {
        attributes: TextAttributes::Shared(rendered),
        ..
    } = actor
    else {
        panic!("expected text with shared attributes");
    };
    assert!(Arc::ptr_eq(&compiled, &rendered));
}

#[test]
fn song_lua_bitmaptext_respects_text_glow_mode_at_runtime() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("GLOW"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: Some([0.0, 0.0, 0.0, 0.5]),
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    let actors = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            glow: [0.2, 0.3, 0.4, 0.5],
            text_glow_mode: SongLuaTextGlowMode::Stroke,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        781,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actors("text glow bitmap text should render");

    let first_ptr = match actors.as_slice() {
        [
            _,
            Actor::Text {
                color,
                stroke_color,
                attributes: TextAttributes::Reusable(attributes),
                blend,
                ..
            },
        ] => {
            assert_eq!(color, &[1.0, 1.0, 1.0, 1.0]);
            assert_eq!(stroke_color, &Some([0.2, 0.3, 0.4, 0.5]));
            assert_eq!(blend, &BlendMode::Add);
            assert_eq!(attributes.len(), 1);
            assert_eq!(attributes[0].color, [1.0, 1.0, 1.0, 0.0]);
            Arc::as_ptr(attributes)
        }
        other => panic!("expected text plus stroke-only glow actors, got {other:?}"),
    };
    drop(actors);

    let actors = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            glow: [0.2, 0.3, 0.4, 0.5],
            text_glow_mode: SongLuaTextGlowMode::Stroke,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        781,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actors("prewarmed text glow should render again");
    let [
        _,
        Actor::Text {
            attributes: TextAttributes::Reusable(attributes),
            ..
        },
    ] = actors.as_slice()
    else {
        panic!("expected reusable stroke-only glow attributes");
    };
    assert_eq!(Arc::as_ptr(attributes), first_ptr);
    assert_eq!(scratch[0].replacements, 0);
}

#[test]
fn song_lua_bitmaptext_attribute_glow_adds_runtime_glow_pass() {
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("GLOW"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: Arc::from([TextAttribute {
                start: 1,
                length: 2,
                color: [1.0, 1.0, 1.0, 1.0],
                vertex_colors: None,
                glow: Some([0.7, 0.3, 0.9, 0.5]),
            }]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&overlay));
    let actors = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        783,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actors("attribute glow bitmap text should render");

    let first_ptr = match actors.as_slice() {
        [
            _,
            Actor::Text {
                color,
                stroke_color,
                attributes: TextAttributes::Reusable(attributes),
                blend,
                ..
            },
        ] => {
            assert_eq!(color, &[1.0, 1.0, 1.0, 1.0]);
            assert_eq!(stroke_color, &None);
            assert_eq!(blend, &BlendMode::Add);
            assert_eq!(attributes.len(), 1);
            assert_eq!(attributes[0].start, 1);
            assert_eq!(attributes[0].length, 2);
            assert_eq!(attributes[0].color, [0.7, 0.3, 0.9, 0.5]);
            Arc::as_ptr(attributes)
        }
        other => panic!("expected text plus attribute glow actors, got {other:?}"),
    };
    drop(actors);

    let actors = build_song_lua_overlay_actor_with_scratch(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        783,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actors("prewarmed attribute glow should render again");
    let [
        _,
        Actor::Text {
            attributes: TextAttributes::Reusable(attributes),
            ..
        },
    ] = actors.as_slice()
    else {
        panic!("expected reusable attribute glow attributes");
    };
    assert_eq!(Arc::as_ptr(attributes), first_ptr);
    assert_eq!(scratch[0].replacements, 0);
}

#[test]
fn song_lua_ddr_explosions_honor_resolution_hints() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        640.0, 480.0,
    ));
    for skin in ["ddr-note", "ddr-vivid", "ddr-rainbow"] {
        for (file, expected) in [
            ("Down Tap Explosion Dim (doubleres).png", 64.0),
            ("Down Tap Explosion Bright.png", 96.0),
        ] {
            let path = workspace_root()
                .join("assets/noteskins/dance")
                .join(skin)
                .join(file);
            let key = path.to_string_lossy().into_owned();
            let mut assets = AssetManager::new();
            assets.queue_texture_upload(key.clone(), deadlib_image_io::open(&path).unwrap());
            let overlay = SongLuaOverlayActor {
                kind: test_sprite_kind(&key),
                name: None,
                parent_index: None,
                initial_state: SongLuaOverlayState::default(),
                message_commands: Vec::new(),
            };
            let mut scratch = SongLuaProjectedMeshScratch::textured(PROJECTED_MESH_VERTEX_CAPACITY);
            // Cover both the immediate and retained bindings, and the skin's zoom tween.
            for retained in [false, true, true] {
                for zoom in [1.0, 1.1] {
                    let actor = build_song_lua_overlay_actor_with_scratch(
                        &overlay,
                        SongLuaOverlayState {
                            x: 320.0,
                            y: 240.0,
                            zoom,
                            ..Default::default()
                        },
                        None,
                        &assets,
                        1,
                        screen_width(),
                        screen_height(),
                        0.0,
                        0.0,
                        0.0,
                        None,
                        retained.then_some(&mut scratch),
                    )
                    .expect_actor("DDR explosion");
                    let Actor::Sprite {
                        size: [SizeSpec::Px(w), SizeSpec::Px(h)],
                        ..
                    } = actor
                    else {
                        panic!("expected explosion sprite");
                    };
                    assert!((w - expected * zoom).abs() < 0.001, "{skin}/{file}: {w}");
                    assert!((h - expected * zoom).abs() < 0.001, "{skin}/{file}: {h}");
                }
            }
        }
    }
}

#[test]
fn song_lua_sprite_binding_tracks_availability_key_changes_and_reload() {
    let mut textures = deadlib_assets::TextureStore::<()>::new();
    let key: Arc<str> = Arc::from("lua-binding 4x2.png");
    let other: Arc<str> = Arc::from("lua-binding-other 2x1.png");
    let mut scratch = SongLuaProjectedMeshScratch::default();
    let state = SongLuaOverlayState {
        sprite_state_index: Some(5),
        ..Default::default()
    };
    assert!(scratch.bind_sprite(&key, &textures).is_none());
    let original = textures.reserve_texture_handle(key.to_string());
    let unmeasured = scratch.bind_sprite(&key, &textures).unwrap();
    assert_eq!(song_lua_overlay_sprite_size(state, unmeasured), None);
    assert_eq!(
        song_lua_overlay_sprite_size(
            SongLuaOverlayState {
                size: Some([7.0, 9.0]),
                ..state
            },
            unmeasured,
        ),
        Some([7.0, 9.0])
    );
    textures.queue_texture_upload(key.to_string(), deadlib_image::RgbaImage::new(40, 20));
    let bound = scratch.bind_sprite(&key, &textures).unwrap();
    assert_eq!(bound.handle, original);
    assert_eq!(
        song_lua_overlay_sprite_size(state, bound),
        Some([10.0, 10.0])
    );
    assert_eq!(
        song_lua_overlay_uv_rect(state, Some(bound.sheet), &[], 0.0),
        Some([0.25, 0.5, 0.5, 1.0])
    );
    textures.queue_texture_upload(key.to_string(), deadlib_image::RgbaImage::new(80, 40));
    let resized = scratch.bind_sprite(&key, &textures).unwrap();
    assert_eq!(resized.handle, original);
    assert_eq!(
        song_lua_overlay_sprite_size(state, resized),
        Some([20.0, 20.0])
    );
    textures.insert_texture(other.to_string(), (), 60, 10);
    let other_bound = scratch.bind_sprite(&other, &textures).unwrap();
    assert_eq!(other_bound.sheet, (2, 1));
    assert_ne!(other_bound.handle, original);
    assert_eq!(
        scratch.bind_sprite(&key, &textures).unwrap().handle,
        original
    );
    textures.take_textures();
    assert!(scratch.bind_sprite(&key, &textures).is_none());
    textures.insert_texture(key.to_string(), (), 120, 60);
    let reloaded = scratch.bind_sprite(&key, &textures).unwrap();
    assert_ne!(reloaded.handle, original);
    assert_eq!(
        song_lua_overlay_sprite_size(state, reloaded),
        Some([30.0, 30.0])
    );
}

#[test]
fn song_lua_bound_sprite_draw_refreshes_identity_size_and_uv() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let key = "lua-bound-draw 4x2.png";
    let mut assets = AssetManager::new();
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = SongLuaProjectedMeshScratch::textured(PROJECTED_MESH_VERTEX_CAPACITY);
    let mut draw = |assets: &dyn AssetView| {
        build_song_lua_overlay_actor_with_scratch(
            &overlay,
            SongLuaOverlayState {
                x: 320.0,
                y: 240.0,
                sprite_state_index: Some(5),
                ..Default::default()
            },
            None,
            assets,
            1,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            0.0,
            None,
            Some(&mut scratch),
        )
    };
    assert!(draw(&assets).is_none());
    for width in [40, 80] {
        assets.queue_texture_upload(key.into(), deadlib_image::RgbaImage::new(width, 20));
        for _ in 0..3 {
            // Other tests can invalidate the shared metadata registry during draw.
            let generation_before = assets.texture_context().revision();
            let actor = draw(&assets).expect_actor("prepared sprite must render");
            let generation_after = assets.texture_context().revision();
            match actor {
                Actor::Sprite {
                    source:
                        SpriteSource::TextureHandle {
                            handle, generation, ..
                        },
                    size,
                    uv_rect,
                    ..
                } => {
                    assert_eq!(handle, assets.texture_context().texture_handle(key));
                    assert!(
                        (generation_before..=generation_after).contains(&generation),
                        "sprite generation {generation} is outside draw revisions {generation_before}..={generation_after}",
                    );
                    assert!(
                        matches!(size, [SizeSpec::Px(w), SizeSpec::Px(h)] if w == width as f32 / 4.0 && h == 10.0)
                    );
                    assert_eq!(uv_rect, Some([0.25, 0.5, 0.5, 1.0]));
                }
                actor => panic!("expected bound sprite, got {actor:?}"),
            }
        }
    }
    assets.remove_texture(key);
    assert!(draw(&assets).is_none());
}

#[test]
fn song_lua_sprite_setstate_uses_sheet_cell_size_at_runtime() {
    let key = "song-lua-test 4x3.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            sprite_state_index: Some(5),
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        778,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("setstate sprite should render");

    match actor {
        Actor::Sprite {
            size, uv_rect, z, ..
        } => {
            let expected_w = 10.0 * screen_width() / 640.0;
            let expected_h = 10.0 * screen_height() / 480.0;
            assert_eq!(z, 778);
            assert_eq!(uv_rect, Some([0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0]));
            match size {
                [SizeSpec::Px(w), SizeSpec::Px(h)] => {
                    assert!((w - expected_w).abs() <= 0.000_1);
                    assert!((h - expected_h).abs() <= 0.000_1);
                }
                other => panic!("expected explicit sprite size, got {other:?}"),
            }
        }
        other => panic!("expected sprite overlay, got {other:?}"),
    }
}

#[test]
fn song_lua_sprite_setstate_restarts_custom_animation() {
    let key = "song-lua-animation-reset 4x1.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 10));
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Sprite {
            texture_path: key.clone().into(),
            texture_key: Arc::from(key.as_str()),
            states: Arc::from([
                deadsync_song_lua::SongLuaSpriteState {
                    frame: 0,
                    delay: 0.07,
                },
                deadsync_song_lua::SongLuaSpriteState {
                    frame: 1,
                    delay: 0.07,
                },
                deadsync_song_lua::SongLuaSpriteState {
                    frame: 2,
                    delay: 0.07,
                },
                deadsync_song_lua::SongLuaSpriteState {
                    frame: 3,
                    delay: 9_999.0,
                },
            ]),
            textures: Arc::from([]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            sprite_animate: true,
            sprite_loop: false,
            sprite_state_index: Some(0),
            sprite_animation_epoch: Some(10.0),
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        778,
        640.0,
        480.0,
        10.08,
        0.0,
        42.0,
    )
    .expect_actor("reset animated sprite should render");

    let Actor::Sprite { uv_rect, .. } = actor else {
        panic!("expected sprite overlay");
    };
    assert_eq!(uv_rect, Some([0.25, 0.0, 0.5, 1.0]));
}

#[test]
fn song_lua_update_setstate_records_animation_epoch() {
    let tracks = [deadsync_song_lua::SongLuaOverlayRuntimeUpdateTrack {
        overlay_index: 0,
        target: deadsync_song_lua::SongLuaOverlayUpdateTarget::SpriteStateIndex,
        samples: vec![
            deadsync_song_lua::SongLuaOverlayRuntimeUpdateSample {
                second: 1.0,
                value: deadsync_song_lua::SongLuaOverlayUpdateValue::U32(0),
            },
            deadsync_song_lua::SongLuaOverlayRuntimeUpdateSample {
                second: 2.0,
                value: deadsync_song_lua::SongLuaOverlayUpdateValue::U32(2),
            },
        ],
    }];
    let mut cursors = [0];
    let mut state = SongLuaOverlayState::default();
    apply_song_lua_overlay_runtime_updates_for(1.1, &tracks, 0..1, &mut cursors, &mut state);
    assert_eq!(state.sprite_state_index, Some(0));
    assert_eq!(state.sprite_animation_epoch, Some(1.0));

    apply_song_lua_overlay_runtime_updates_for(2.0, &tracks, 0..1, &mut cursors, &mut state);
    assert_eq!(state.sprite_state_index, Some(2));
    assert_eq!(state.sprite_animation_epoch, Some(2.0));
}

#[test]
fn spooky_door_vertices_match_native_tween() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let native: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("itgmania-actors/spooky-doors.json")).unwrap(),
    )
    .unwrap();
    let mut context = deadsync_assets::song_lua::SongLuaCompileContext::new(
        &root.join("song_lua"),
        "Spooky doors",
    );
    context.screen_width = 854.0;
    context.music_length_seconds = 1.0;
    let compiled = deadsync_assets::song_lua::compile_song_lua(
        &root.join("song_lua/spooky-door.lua"),
        &context,
    )
    .unwrap();
    let mut assets = AssetManager::new();
    // Quad starts with unit geometry. A unit texture preserves that geometry
    // when inspecting the sprite draw path; the actor already carries the
    // native fullscreen zoom and must not be scaled by a full-screen bitmap.
    assets.queue_texture_upload("spooky-door.png".into(), deadlib_image::RgbaImage::new(1, 1));
    let mut corners = 0;
    for mut door in compiled
        .overlays
        .into_iter()
        .filter(|o| o.name.as_deref().is_some_and(|n| n.starts_with("door")))
    {
        door.kind = test_sprite_kind("spooky-door.png");
        let command = door
            .message_commands
            .iter()
            .find(|c| c.message == "SlideDoor")
            .unwrap();
        for sample in native["samples"].as_array().unwrap() {
            let elapsed = sample["time"].as_f64().unwrap() as f32;
            let state = deadsync_song_lua::overlay_state_after_blocks(
                door.initial_state,
                &command.blocks,
                elapsed,
            );
            let actor = build_song_lua_overlay_actor(
                &door, state, None, &assets, 0, 854.0, 480.0, elapsed, 0.0, elapsed,
            )
            .expect_actor("door sprite");
            let Actor::Sprite {
                offset,
                size,
                align,
                cropleft,
                cropright,
                croptop,
                cropbottom,
                ..
            } = actor
            else {
                panic!("door sprite");
            };
            let [SizeSpec::Px(width), SizeSpec::Px(height)] = size else {
                panic!("door size");
            };
            let left = (offset[0] + width * (cropleft - align[0])) * 854.0 / screen_width();
            let right = (offset[0] + width * (1.0 - cropright - align[0])) * 854.0 / screen_width();
            let top = (offset[1] + height * (croptop - align[1])) * 480.0 / screen_height();
            let bottom = (offset[1] + height * (1.0 - cropbottom - align[1])) * 480.0 / screen_height();
            let oracle = sample["actors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["name"].as_str() == door.name.as_deref())
                .unwrap();
            assert_eq!(align, [oracle["alignment"][0].as_f64().unwrap() as f32,
                oracle["alignment"][1].as_f64().unwrap() as f32]);
            for (point, vertex) in [[left, top], [left, bottom], [right, bottom], [right, top]]
                .iter()
                .zip(oracle["draws"][0]["vertices"].as_array().unwrap())
            {
                for axis in 0..2 {
                    assert!(
                        (point[axis] - vertex["screen"][axis].as_f64().unwrap() as f32).abs()
                            < 0.001,
                        "{} at {elapsed}: {point:?}, native={vertex}",
                        door.name.as_deref().unwrap()
                    );
                }
                corners += 1;
            }
        }
    }
    assert_eq!(corners, 264);
}

#[test]
fn song_lua_target_sheet_uses_filename_grid_for_physical_size() {
    let key = r"C:\songs\Botanic Panic\lua\ayaze\target 4x2.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(256, 128));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            zoom: 0.75,
            zoom_x: 0.75,
            zoom_y: 0.75,
            zoom_z: 0.75,
            basezoom_x: -1.0,
            sprite_animate: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        778,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("target sheet sprite should render");

    let Actor::Sprite { size, uv_rect, .. } = actor else {
        panic!("expected target sprite overlay");
    };
    let [SizeSpec::Px(width), SizeSpec::Px(height)] = size else {
        panic!("expected explicit target sprite size");
    };
    assert!((width - 48.0 * screen_width() / 640.0).abs() <= 0.000_1);
    assert!((height - 48.0 * screen_height() / 480.0).abs() <= 0.000_1);
    assert_eq!(uv_rect, Some([0.0, 0.0, 0.25, 0.5]));
}

#[test]
fn queued_sprite_load_changes_rendered_binding() {
    crate::tests::init_paths();
    let song_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/song-lua");
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Sprite Load Cycle");
    context.music_length_seconds = 1.0;
    context.song_timing_bpms = vec![(0.0, 60.0)];
    let compiled = compile_song_lua(&song_dir.join("sprite-load-cycle.lua"), &context)
        .expect("local sprite load fixture compiles");
    let index = compiled
        .overlays
        .iter()
        .position(|actor| actor.name.as_deref() == Some("Face"))
        .expect("face actor");
    let face = &compiled.overlays[index];
    let mut assets = AssetManager::new();
    for file in ["Normal 2x6.png", "Fake 2x6.png"] {
        let path = song_dir.join(file);
        assets.queue_texture_upload(
            path.to_string_lossy().into_owned(),
            deadlib_image_io::open(&path).expect("local sheet"),
        );
    }
    // Includes a backward seek: resource selection must depend on song time,
    // without retaining the last rendered binding.
    for (second, file, frame) in [
        (0.0, "Normal 2x6.png", 5),
        (0.3, "Fake 2x6.png", 1),
        (0.7, "Normal 2x6.png", 2),
        (0.3, "Fake 2x6.png", 1),
    ] {
        let mut state = face.initial_state;
        for track in &compiled.overlay_updates {
            if track.overlay_index == index
                && let Some(sample) = track
                    .samples
                    .iter()
                    .rev()
                    .find(|sample| sample.time <= second)
            {
                apply_overlay_update(&mut state, track.target, &sample.value);
            }
        }
        let actor = build_song_lua_overlay_actor(
            face, state, None, &assets, 0, 640.0, 480.0, second, second, 0.0,
        )
        .expect_actor("face renders");
        let Actor::Sprite {
            source, uv_rect, ..
        } = actor
        else {
            panic!("face sprite");
        };
        assert_eq!(
            source.texture_key(),
            Some(song_dir.join(file).to_string_lossy().as_ref())
        );
        let col = (frame % 2) as f32 / 2.0;
        let row = (frame / 2) as f32 / 6.0;
        assert_eq!(
            uv_rect,
            Some([col, row, col + 0.5, row + 1.0 / 6.0]),
            "{file} at {second}s, state {state:?}"
        );
    }
}

#[test]
fn song_lua_zero_zoom_sheet_does_not_fall_back_to_native_size() {
    let key = r"C:\songs\Botanic Panic\lua\ayaze\target 4x2.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(256, 128));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };

    assert!(
        build_song_lua_overlay_actor(
            &overlay,
            SongLuaOverlayState {
                x: 320.0,
                y: 240.0,
                zoom: 0.0,
                zoom_x: 0.0,
                zoom_y: 0.0,
                zoom_z: 0.0,
                basezoom_x: -1.0,
                sprite_animate: true,
                ..SongLuaOverlayState::default()
            },
            None,
            &asset_manager,
            778,
            640.0,
            480.0,
            0.0,
            0.0,
            0.0,
        )
        .is_none()
    );
}

#[test]
fn screen_camera_projects_extensionless_sprite_at_runtime() {
    crate::tests::init_paths();
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let song_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/song-lua");
    let mut context =
        deadsync_song_lua::SongLuaCompileContext::new(&song_dir, "Screen Camera Change");
    context.screen_width = 854.0;
    context.music_length_seconds = 4.0;
    context.song_timing_bpms = vec![(0.0, 60.0)];
    let compiled = compile_song_lua(&song_dir.join("screen-camera-change.lua"), &context)
        .expect("local screen camera fixture compiles");
    let screen = compiled.screen_overlay_index.expect("captured top screen");
    let face = compiled
        .overlays
        .iter()
        .find(|actor| actor.name.as_deref() == Some("Extensionless"))
        .expect("extensionless sprite");
    let SongLuaOverlayKind::Sprite { texture_key, .. } = &face.kind else {
        panic!("sprite")
    };
    let mut assets = AssetManager::new();
    assets.queue_texture_upload(
        texture_key.to_string(),
        deadlib_image_io::open(&song_dir.join("Normal 2x6.png")).expect("local sheet"),
    );
    let topology = SongLuaOverlayTopologyIndex::new(&compiled.overlays);
    let mut order = song_lua_overlay_order_cache_from(&compiled.overlays, &[]);
    let mut captures = SongLuaAftCaptureScratch::new(&compiled.overlays, &topology);
    let mut projected = song_lua_projected_mesh_scratch_for(&compiled.overlays);
    for second in [0.5, 2.1333334, 0.5] {
        let mut states = compiled
            .overlays
            .iter()
            .map(|actor| {
                let mut state = actor.initial_state;
                if let Some(command) = actor
                    .message_commands
                    .iter()
                    .find(|command| command.message == "__songlua_actor_startup")
                {
                    state = song_lua_overlay_apply_blocks(state, &command.blocks, second);
                }
                state
            })
            .collect::<Vec<_>>();
        for track in &compiled.overlay_updates {
            if let Some(sample) = track
                .samples
                .iter()
                .rev()
                .find(|sample| sample.time <= second)
            {
                apply_overlay_update(
                    &mut states[track.overlay_index],
                    track.target,
                    &sample.value,
                );
            }
        }
        let mut actors = Vec::new();
        let mut targets = Vec::new();
        push_song_lua_layer_actors(
            &mut actors,
            &mut targets,
            &compiled.overlays,
            &mut order,
            &topology,
            &states,
            &states,
            SongLuaOverlayState::default(),
            Some(states[screen]),
            &mut Vec::new(),
            None,
            &SongLuaScreenProxySources::default(),
            None,
            None,
            &assets,
            854.0,
            480.0,
            second,
            second,
            second,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut captures,
            &mut projected,
            SONG_LUA_FOREGROUND_DEPTH,
        );
        assert!(targets.is_empty());
        if second < 1.0 {
            assert!(actors.is_empty());
            continue;
        }
        let mut meshes = actors.iter().filter_map(|actor| match actor {
            Actor::TexturedMesh {
                local_transform,
                vertices,
                ..
            } => Some((*local_transform, vertices.as_ref())),
            Actor::ReusableTexturedMesh {
                local_transform,
                vertices,
                ..
            } => Some((*local_transform, vertices.as_slice())),
            _ => None,
        });
        let (local_transform, vertices) = meshes
            .next()
            .expect("screen camera must reach actual projected sprite rendering");
        assert!(
            meshes.next().is_none(),
            "only the visible sprite emits geometry"
        );
        assert_eq!(vertices.len(), 6);
        let projection =
            deadlib_math::Mat4::orthographic_rh_gl(0.0, 854.0, 480.0, 0.0, -1.0, 1.0);
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for vertex in vertices.iter() {
            let clip = projection
                * local_transform
                * Vector4::new(vertex.pos[0], vertex.pos[1], vertex.pos[2], 1.0);
            let point = [
                (clip.x / clip.w + 1.0) * 427.0,
                (1.0 - clip.y / clip.w) * 240.0,
            ];
            for axis in 0..2 {
                bounds[axis] = bounds[axis].min(point[axis]);
                bounds[axis + 2] = bounds[axis + 2].max(point[axis]);
            }
        }
        // Independently captured native screen-camera-change Sprite bounds.
        for (actual, expected) in bounds
            .into_iter()
            .zip([347.71957, 187.14638, 506.28043, 292.85364])
        {
            assert!((actual - expected).abs() <= 0.001, "{actual} vs {expected}");
        }
    }
}

#[test]
fn song_lua_paused_sheet_keeps_first_frame_uv_at_runtime() {
    let key = "song-lua-paused 4x3.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            sprite_animate: false,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        778,
        640.0,
        480.0,
        0.0,
        0.0,
        2.0,
    )
    .expect_actor("paused sheet sprite should render");

    let Actor::Sprite { uv_rect, .. } = actor else {
        panic!("expected paused sprite overlay");
    };
    assert_eq!(uv_rect, Some([0.0, 0.0, 0.25, 1.0 / 3.0]));
}

#[test]
fn song_lua_custom_sprite_state_maps_to_declared_frame_at_runtime() {
    let key = "song-lua-custom-state 4x3.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Sprite {
            texture_path: key.clone().into(),
            texture_key: Arc::from(key.as_str()),
            states: Arc::from([
                deadsync_song_lua::SongLuaSpriteState {
                    frame: 2,
                    delay: 999.0,
                },
                deadsync_song_lua::SongLuaSpriteState {
                    frame: 5,
                    delay: 0.1,
                },
            ]),
            textures: Arc::from([]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            sprite_animate: false,
            sprite_state_index: Some(1),
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        778,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("custom-state sprite should render");

    let Actor::Sprite { uv_rect, .. } = actor else {
        panic!("expected custom-state sprite overlay");
    };
    assert_eq!(uv_rect, Some([0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0]));
}

#[test]
fn song_lua_sprite_animation_advances_sheet_frames_at_runtime() {
    let key = "song-lua-animate 4x3.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            sprite_state_index: Some(1),
            sprite_animate: true,
            sprite_loop: true,
            sprite_playback_rate: 1.0,
            sprite_state_delay: 0.5,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        779,
        640.0,
        480.0,
        0.0,
        0.0,
        1.1,
    )
    .expect_actor("animated sprite should render");

    match actor {
        Actor::Sprite { uv_rect, z, .. } => {
            assert_eq!(z, 779);
            assert_eq!(uv_rect, Some([0.75, 0.0, 1.0, 1.0 / 3.0]));
        }
        other => panic!("expected animated sprite overlay, got {other:?}"),
    }
}

#[test]
fn song_lua_sprite_animation_applies_rate_and_loop_controls_at_runtime() {
    let key = "song-lua-animate-rate 4x3.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            sprite_state_index: Some(1),
            sprite_animate: true,
            sprite_loop: false,
            sprite_playback_rate: 2.0,
            sprite_state_delay: 0.5,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        780,
        640.0,
        480.0,
        0.0,
        0.0,
        10.0,
    )
    .expect_actor("rate-controlled sprite should render");

    match actor {
        Actor::Sprite { uv_rect, z, .. } => {
            assert_eq!(z, 780);
            assert_eq!(uv_rect, Some([0.75, 2.0 / 3.0, 1.0, 1.0]));
        }
        other => panic!("expected animated sprite overlay, got {other:?}"),
    }
}

#[test]
fn song_lua_sprite_custom_uvs_preserve_native_endpoint_order() {
    let key = "song-lua-signed-uv.png";
    let mut assets = AssetManager::new();
    assets.queue_texture_upload(key.to_owned(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    // Native Sprite::TexCoordArrayFromRect retains left/right and top/bottom
    // order. DrawTexture crops by interpolating those endpoints, without
    // sorting them or expanding a constant coordinate into a nonzero span.
    // Corners below are TL, TR, BR, BL in our submitted triangle order.
    let cases = [
        (
            "reversed U",
            [0.25, 0.125, -1.75, 1.125],
            [0.0; 4],
            [[0.25, 0.125], [-1.75, 0.125], [-1.75, 1.125], [0.25, 1.125]],
        ),
        (
            "reversed V",
            [0.25, 0.125, 2.25, -0.875],
            [0.0; 4],
            [[0.25, 0.125], [2.25, 0.125], [2.25, -0.875], [0.25, -0.875]],
        ),
        (
            "both reversed",
            [0.25, 0.125, -1.75, -0.875],
            [0.0; 4],
            [[0.25, 0.125], [-1.75, 0.125], [-1.75, -0.875], [0.25, -0.875]],
        ),
        (
            "both reversed and cropped",
            [0.25, 0.125, -1.75, -0.875],
            [0.125, 0.25, 0.25, 0.125],
            [[0.0, -0.125], [-1.25, -0.125], [-1.25, -0.75], [0.0, -0.75]],
        ),
        (
            "constant U",
            [0.25, 0.125, 0.25, 1.125],
            [0.0; 4],
            [[0.25, 0.125], [0.25, 0.125], [0.25, 1.125], [0.25, 1.125]],
        ),
        (
            "constant V",
            [0.25, 0.125, 2.25, 0.125],
            [0.0; 4],
            [[0.25, 0.125], [2.25, 0.125], [2.25, 0.125], [0.25, 0.125]],
        ),
    ];
    for camera in [
        None,
        Some(SongLuaOverlayState {
            fov: Some(45.0),
            vanishpoint: Some([320.0, 240.0]),
            ..Default::default()
        }),
    ] {
        for cached in [false, true] {
            let mut scratch = SongLuaProjectedMeshScratch::default();
            for (label, rect, [left, right, top, bottom], corners) in cases {
                let actors = build_song_lua_overlay_actor_with_scratch(
                    &overlay,
                    SongLuaOverlayState {
                        x: 320.0,
                        y: 240.0,
                        custom_texture_rect: Some(rect),
                        // Native SetCustomTextureRect enables wrapping.
                        texture_wrapping: true,
                        cropleft: left,
                        cropright: right,
                        croptop: top,
                        cropbottom: bottom,
                        ..Default::default()
                    },
                    camera,
                    &assets,
                    0,
                    640.0,
                    480.0,
                    0.0,
                    0.0,
                    0.0,
                    None,
                    cached.then_some(&mut scratch),
                )
                .expect("custom UV sprite should render");
                let frame = deadlib_present::compose::build_screen_with_texture_context(
                    &actors,
                    [0.0; 4],
                    &metrics,
                    &font::FontMap::default(),
                    0.0,
                    assets.texture_context(),
                );
                assert_eq!(frame.ops.len(), 1, "{label}, camera={camera:?}, cached={cached}");
                let deadlib_render_core::DrawOp::TexturedMesh(run) = &frame.ops[0] else {
                    panic!("custom UV sprite must use the native mesh path");
                };
                let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                assert_eq!(
                    vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>(),
                    [corners[0], corners[1], corners[2], corners[0], corners[2], corners[3]],
                    "{label}, camera={camera:?}, cached={cached}",
                );
            }
        }
    }
}

#[test]
fn song_lua_sprite_applies_texture_translate_to_uv_rect() {
    let key = "song-lua-translate.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            texture_wrapping: true,
            texcoord_offset: Some([0.25, -0.5]),
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        781,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("translated sprite should render");

    match actor {
        Actor::Sprite { uv_rect, z, .. } => {
            assert_eq!(z, 781);
            assert_eq!(uv_rect, Some([0.25, -0.5, 1.25, 0.5]));
        }
        Actor::TexturedMesh { vertices, environment, z, .. } => {
            use deadlib_render_core::{MeshSampler, SamplerFilter, SamplerWrap};
            assert_eq!(z, 781);
            // Explicit wrapping uses the mesh path. Preserve the same translated
            // rectangle at all six submitted triangle vertices.
            assert_eq!(
                vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>(),
                [[0.25, -0.5], [1.25, -0.5], [1.25, 0.5],
                 [0.25, -0.5], [1.25, 0.5], [0.25, 0.5]],
            );
            assert_eq!(
                environment.and_then(|value| value.sampler),
                Some(MeshSampler::Override { filter: SamplerFilter::Linear, wrap: SamplerWrap::Repeat }),
            );
        }
        other => panic!("expected translated sprite overlay, got {other:?}"),
    }
}

#[test]
fn song_lua_sprite_renders_vertex_diffuse_as_mesh() {
    let key = "song-lua-vertex-diffuse.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            vertex_colors: Some([
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
            ]),
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        782,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("vertex-diffuse sprite should render");

    match actor {
        Actor::TexturedMesh { vertices, z, .. } => {
            assert_eq!(z, 782);
            assert_eq!(vertices.len(), 6);
            assert_eq!(vertices[0].color, [1.0, 0.0, 0.0, 1.0]);
            assert_eq!(vertices[1].color, [0.0, 1.0, 0.0, 1.0]);
            assert_eq!(vertices[2].color, [0.0, 0.0, 1.0, 1.0]);
            assert_eq!(vertices[5].color, [1.0, 1.0, 0.0, 1.0]);
        }
        other => panic!("expected textured mesh-backed vertex diffuse, got {other:?}"),
    }
}

#[test]
fn song_lua_sprite_applies_fade_edges_at_runtime() {
    let key = "song-lua-fade-edges.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            fadeleft: 0.1,
            faderight: 0.2,
            fadetop: 0.3,
            fadebottom: 0.4,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        782,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("faded sprite should render");

    match actor {
        Actor::TexturedMesh {
            vertices,
            vertex_color_encoding,
            z,
            ..
        } => {
            assert_eq!(z, 782);
            assert_eq!(
                vertex_color_encoding,
                deadlib_present::actors::VertexColorEncoding::RageVColor
            );
            assert_eq!(vertices.len(), 30, "center and four edge quads");
            assert_eq!(vertices.iter().filter(|v| v.color[3] == 0.0).count(), 12);
            assert_eq!(vertices.iter().filter(|v| v.color[3] == 1.0).count(), 18);
        }
        other => panic!("expected faded sprite overlay, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_preserves_ancestor_scale_before_child_rotation() {
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    let mut assets = AssetManager::new();
    assets.queue_texture_upload("ancestor-scale.png".into(), deadlib_image::RgbaImage::new(40, 30));
    assets.queue_texture_upload(white_texture_key().to_string(), deadlib_image::RgbaImage::new(1, 1));
    for kind in [test_sprite_kind("ancestor-scale.png"), SongLuaOverlayKind::Quad] {
        for ancestor_x in [3.0, -3.0] {
            let overlays: Vec<SongLuaOverlayActor> = vec![
                SongLuaOverlayActor {
                    kind: SongLuaOverlayKind::ActorFrame,
                    name: None,
                    parent_index: None,
                    initial_state: SongLuaOverlayState {
                        x: 320.0, y: 240.0, zoom_x: ancestor_x, zoom_y: 0.2,
                        ..Default::default()
                    },
                    message_commands: Vec::new(),
                },
                SongLuaOverlayActor {
                    kind: SongLuaOverlayKind::ActorFrame,
                    name: None,
                    parent_index: Some(0),
                    initial_state: SongLuaOverlayState { rot_z_deg: 30.0, ..Default::default() },
                    message_commands: Vec::new(),
                },
                SongLuaOverlayActor {
                    kind: kind.clone(),
                    name: None,
                    parent_index: Some(1),
                    initial_state: SongLuaOverlayState {
                        size: Some([40.0, 30.0]), zoom_x: 1.25, zoom_y: 0.75,
                        ..Default::default()
                    },
                    message_commands: Vec::new(),
                },
            ];
            let local: Vec<_> = overlays.iter().map(|actor| actor.initial_state).collect();
            let states = actor_conformance::compose_overlay_states(&overlays, &local, [640.0, 480.0], [0.0; 2]);
            // Construct the native Actor::BeginDraw matrix independently of the
            // flattened state: ancestor T*S, child R, then the leaf's local S.
            let native = deadlib_math::Mat4::orthographic_rh_gl(0.0, 640.0, 480.0, 0.0, -1000.0, 1000.0)
                * Matrix4::from_translation(Vector3::new(320.0, 240.0, 0.0))
                * Matrix4::from_scale(Vector3::new(ancestor_x, 0.2, 1.0))
                * Matrix4::from_rotation_z(30.0_f32.to_radians())
                * Matrix4::from_scale(Vector3::new(1.25, 0.75, 1.0));
            for cached in [false, true] {
                let mut scratch = SongLuaProjectedMeshScratch::default();
                let actors = build_song_lua_overlay_actor_with_scratch(
                    &overlays[2], states[2], None, &assets, 0, 640.0, 480.0,
                    0.0, 0.0, 0.0, None, cached.then_some(&mut scratch),
                ).expect("scaled, rotated leaf should render");
                let frame = deadlib_present::compose::build_screen_with_texture_context(
                    &actors, [0.0; 4], &metrics, &font::FontMap::default(), 0.0,
                    assets.texture_context(),
                );
                assert_eq!(frame.ops.len(), 1);
                let deadlib_render_core::DrawOp::TexturedMesh(run) = frame.ops[0] else {
                    panic!("noncommuting ancestor scale requires native matrix geometry");
                };
                assert_eq!(run.instance_count, 1);
                let instance = &frame.tmesh_instances[run.instance_start as usize];
                let transform = frame.cameras[usize::from(run.camera)] * instance.transform();
                let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                assert_eq!(vertices.len(), 6);
                for vertex in vertices.iter() {
                    let actual = transform * Vector4::new(vertex.pos[0], vertex.pos[1], vertex.pos[2], 1.0);
                    let expected = native * Vector4::new((vertex.uv[0] - 0.5) * 40.0, (vertex.uv[1] - 0.5) * 30.0, 0.0, 1.0);
                    for (actual, expected) in actual.to_array().into_iter().zip(expected.to_array()) {
                        assert!((actual - expected).abs() < 0.00001,
                            "kind={kind:?}, ancestor_x={ancestor_x}, cached={cached}: {actual} != {expected}");
                    }
                    assert_eq!(vertex.color, [1.0; 4]);
                    assert_eq!(instance.tint, [1.0; 4]);
                }
            }
        }
    }
}

#[test]
fn song_lua_overlay_ancestor_scale_keeps_commuting_and_masked_sprites_generic() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(640.0, 480.0));
    let mut assets = AssetManager::new();
    assets.queue_texture_upload("ancestor-scale.png".into(), deadlib_image::RgbaImage::new(40, 30));
    for kind in [test_sprite_kind("ancestor-scale.png"), SongLuaOverlayKind::Quad] {
        let overlay = SongLuaOverlayActor {
            kind, name: None, parent_index: None,
            initial_state: Default::default(), message_commands: Vec::new(),
        };
        for (ancestor_y, rotation, mask_source, mask_dest) in [
            (0.2, 0.0, false, false),
            (0.2, 180.0, false, false),
            (0.2, 360.0, false, false),
            (3.0, 30.0, false, false),
            (0.2, 30.0, true, false),
            (0.2, 30.0, false, true),
        ] {
            let state = SongLuaOverlayState {
                x: 320.0, y: 240.0, size: Some([40.0, 30.0]),
                zoom_x: 3.0, zoom_y: ancestor_y, rot_z_deg: rotation,
                scale_factors: Some([[3.0, ancestor_y, 1.0], [1.0; 3]]),
                mask_source, mask_dest, ..Default::default()
            };
            let actor = build_song_lua_overlay_actor(
                &overlay, state, None, &assets, 0, 640.0, 480.0, 0.0, 0.0, 0.0,
            ).expect_actor("generic leaf should render");
            let Actor::Sprite { mask_source: actual_source, mask_dest: actual_dest, .. } = actor else {
                panic!("commuting transforms and generic masks must keep the sprite path");
            };
            assert_eq!((actual_source, actual_dest), (mask_source, mask_dest));
        }
    }
}

#[test]
fn song_lua_overlay_applies_skew_at_runtime() {
    let key = "song-lua-skew.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(key.clone(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(&key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            skew_x: 0.5,
            skew_y: 0.25,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        783,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("skewed sprite should render");

    match actor {
        Actor::TexturedMesh { vertices, z, .. } => {
            assert_eq!(z, 783);
            assert_eq!(vertices.len(), 6);
            let x_scale = screen_width() / 640.0;
            let y_scale = screen_height() / 480.0;
            let center = [320.0 * x_scale, 240.0 * y_scale];
            let half = [20.0 * x_scale, 15.0 * y_scale];
            let top_left = test_skewed_overlay_point(center, [-half[0], -half[1]], 0.5, 0.25);
            let bottom_right = test_skewed_overlay_point(center, [half[0], half[1]], 0.5, 0.25);
            assert!((vertices[0].pos[0] - top_left[0]).abs() <= 0.001);
            assert!((vertices[0].pos[1] - top_left[1]).abs() <= 0.001);
            assert!((vertices[2].pos[0] - bottom_right[0]).abs() <= 0.001);
            assert!((vertices[2].pos[1] - bottom_right[1]).abs() <= 0.001);
        }
        other => panic!("expected skewed textured mesh overlay, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_applies_mask_flags_at_runtime() {
    let quad = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let quad_actor = build_song_lua_overlay_actor(
        &quad,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            mask_source: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        783,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("masked quad should render");

    match quad_actor {
        Actor::Sprite {
            mask_source,
            mask_dest,
            z,
            ..
        } => {
            assert_eq!(z, 783);
            assert!(mask_source);
            assert!(!mask_dest);
        }
        other => panic!("expected masked quad sprite, got {other:?}"),
    }

    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("MASK"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            mask_dest: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        784,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("masked text should render");

    match text_actor {
        Actor::Text { mask_dest, z, .. } => {
            assert_eq!(z, 784);
            assert!(mask_dest);
        }
        other => panic!("expected masked text actor, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_applies_alignment_at_runtime() {
    let quad = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let quad_actor = build_song_lua_overlay_actor(
        &quad,
        SongLuaOverlayState {
            x: 100.0,
            y: 200.0,
            size: Some([80.0, 40.0]),
            halign: 0.0,
            valign: 1.0,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        785,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("aligned quad should render");

    match quad_actor {
        Actor::Sprite { align, z, .. } => {
            assert_eq!(z, 785);
            assert_eq!(align, [0.0, 1.0]);
        }
        other => panic!("expected aligned quad sprite, got {other:?}"),
    }

    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("ALIGN"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            halign: 1.0,
            valign: 0.0,
            text_align: TextAlign::Right,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        786,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("aligned text should render");

    match text_actor {
        Actor::Text {
            align,
            align_text,
            z,
            ..
        } => {
            assert_eq!(z, 786);
            assert_eq!(align, [1.0, 0.0]);
            assert_eq!(align_text, TextAlign::Right);
        }
        other => panic!("expected aligned text actor, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_applies_runtime_actor_shadow() {
    let quad = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let quad_actor = build_song_lua_overlay_actor(
        &quad,
        SongLuaOverlayState {
            x: 100.0,
            y: 200.0,
            size: Some([80.0, 40.0]),
            shadow_len: [3.0, -4.0],
            shadow_color: [0.1, 0.2, 0.3, 0.4],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        787,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("shadowed quad should render");

    match quad_actor {
        Actor::Sprite {
            z,
            shadow_len,
            shadow_color,
            ..
        } => {
            assert_eq!(z, 787);
            assert_eq!(shadow_len, [3.0, -4.0]);
            assert_eq!(shadow_color, [0.1, 0.2, 0.3, 0.4]);
        }
        other => panic!("expected shadowed quad sprite, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_applies_extra_blend_modes_at_runtime() {
    let sprite_key = "song-lua-multiply.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(sprite_key.clone(), deadlib_image::RgbaImage::new(40, 30));

    let sprite = SongLuaOverlayActor {
        kind: test_sprite_kind(&sprite_key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let sprite_actor = build_song_lua_overlay_actor(
        &sprite,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            blend: SongLuaOverlayBlendMode::Multiply,
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        788,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("multiply sprite should render");

    match sprite_actor {
        Actor::Sprite { blend, z, .. } => {
            assert_eq!(z, 788);
            assert_eq!(blend, BlendMode::Multiply);
        }
        other => panic!("expected multiply sprite actor, got {other:?}"),
    }

    let quad = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let quad_actor = build_song_lua_overlay_actor(
        &quad,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            blend: SongLuaOverlayBlendMode::Subtract,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        789,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("subtract quad should render");

    match quad_actor {
        Actor::Sprite { blend, z, .. } => {
            assert_eq!(z, 789);
            assert_eq!(blend, BlendMode::Subtract);
        }
        other => panic!("expected subtract quad actor, got {other:?}"),
    }
}

#[test]
fn lua_flat_sprites_and_quads_preserve_independent_depth_flags() {
    use deadlib_render_core::DrawOp;
    crate::tests::init_paths();
    let directory = tempfile::tempdir().unwrap();
    let image = deadlib_image::RgbaImage::from_pixel(40, 30, deadlib_image::Rgba([255; 4]));
    deadlib_image_io::save_png(&directory.path().join("depth.png"), &image).unwrap();
    // Native Actor::ztest and ::zwrite are independent. Both are renderer state,
    // including at Z=0, with no perspective camera or generic MaskSource/Dest.
    let cases = [
        ("default", "", false, false, false, SongLuaOverlayBlendMode::Alpha),
        ("test", "self:ztest(true)", true, false, false, SongLuaOverlayBlendMode::Alpha),
        ("write", "self:zwrite(true)", false, true, false, SongLuaOverlayBlendMode::Alpha),
        ("both", "self:zbuffer(true)", true, true, false, SongLuaOverlayBlendMode::Alpha),
        ("disable_test", "self:zbuffer(true):ztest(false)", false, true, false, SongLuaOverlayBlendMode::Alpha),
        ("disable_write", "self:zbuffer(true):zwrite(false)", true, false, false, SongLuaOverlayBlendMode::Alpha),
        ("disable_both", "self:zbuffer(true):ztest(false):zwrite(false)", false, false, false, SongLuaOverlayBlendMode::Alpha),
        ("on_fail", "self:ztestmode('ZTestMode_WriteOnFail')", true, false, true, SongLuaOverlayBlendMode::Alpha),
        ("mask_write", "self:blend('BlendMode_NoEffect'):zwrite(true)", false, true, false, SongLuaOverlayBlendMode::NoEffect),
    ];
    let mut source = String::from("return Def.ActorFrame {\n");
    for kind in ["Sprite", "Quad"] {
        for (label, command, ..) in cases {
            let texture = if kind == "Sprite" { "Texture='depth.png'," } else { "" };
            source.push_str(&format!(
                "Def.{kind} {{ Name='{kind}_{label}', {texture} InitCommand=function(self) self:xy(320,240):zoomto(40,30); {command} end }},\n"
            ));
        }
    }
    source.push_str("}\n");
    let entry = directory.path().join("default.lua");
    std::fs::write(&entry, source).unwrap();
    let mut context = deadsync_song_lua::SongLuaCompileContext::new(directory.path(), "Flat depth");
    context.music_length_seconds = 0.1;
    context.song_timing_bpms = vec![(0.0, 120.0)];
    let compiled = compile_song_lua(&entry, &context).expect("real Lua depth commands compile");
    let mut assets = AssetManager::new();
    assets.queue_texture_upload(
        white_texture_key().to_string(),
        deadlib_image::RgbaImage::from_pixel(1, 1, deadlib_image::Rgba([255; 4])),
    );
    for overlay in &compiled.overlays {
        if let SongLuaOverlayKind::Sprite { texture_key, .. } = &overlay.kind {
            assets.queue_texture_upload(texture_key.to_string(), image.clone());
        }
    }
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    deadlib_present::space::set_current_metrics(metrics);
    for kind in ["Sprite", "Quad"] {
        for (label, _, test, write, on_fail, blend) in cases {
            let name = format!("{kind}_{label}");
            let overlay = compiled.overlays.iter()
                .find(|actor| actor.name.as_deref() == Some(name.as_str()))
                .expect("authored depth actor");
            let state = overlay.initial_state;
            assert_eq!((state.depth_test, state.depth_write, state.depth_test_on_fail),
                (test, write, on_fail), "Lua flags: {name}");
            assert_eq!(state.z, 0.0, "{name}");
            assert!(!state.mask_source && !state.mask_dest, "{name}");
            for cached in [false, true] {
                let mut scratch = SongLuaProjectedMeshScratch::default();
                let actors = build_song_lua_overlay_actor_with_scratch(
                    overlay, state, None, &assets, 0, 640.0, 480.0,
                    0.0, 0.0, 0.0, None, cached.then_some(&mut scratch),
                ).expect("flat depth actor renders");
                let frame = deadlib_present::compose::build_screen_with_texture_context(
                    &actors, [0.0; 4], &metrics, &font::FontMap::default(), 0.0,
                    assets.texture_context(),
                );
                assert_eq!(frame.ops.len(), 1, "{name}, cached={cached}");
                match &frame.ops[0] {
                    DrawOp::TexturedMesh(run) => {
                        assert!(test || write, "ordinary flat drawing stays depth-disabled: {name}");
                        assert_eq!((run.depth_test, run.depth_write, run.depth_test_on_fail),
                            (test, write, on_fail), "composed flags: {name}, cached={cached}");
                        assert_eq!(run.blend, song_lua_overlay_blend(blend), "{name}");
                        assert_eq!(run.instance_count, 1, "{name}");
                        let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                        assert_eq!(vertices.len(), 6, "{name}");
                        assert!(vertices.iter().all(|v| v.pos.iter().all(|p| p.is_finite())), "{name}");
                    }
                    DrawOp::Sprite(run) => {
                        assert!(!test && !write, "flat path lost depth state: {name}, cached={cached}");
                        assert_eq!(run.blend, song_lua_overlay_blend(blend), "{name}");
                        assert_eq!(run.instance_count, 1, "{name}");
                        let instance = &frame.sprite_instances[run.instance_start as usize];
                        assert_eq!(instance.size, [40.0, 30.0], "{name}");
                    }
                    other => panic!("unexpected flat draw for {name}: {other:?}"),
                }
            }
        }
    }
}

#[test]
fn song_lua_sprite_retains_tiny_diffuse_before_color_quantization() {
    use deadlib_render_core::DrawOp;
    let key = "song-lua-tiny-alpha.png";
    let mut assets = AssetManager::new();
    assets.queue_texture_upload(key.to_owned(), deadlib_image::RgbaImage::new(40, 30));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    let tiny = f32::EPSILON * 0.5;
    let glow_threshold = 0.0001_f32;
    let visible_glow = f32::from_bits(glow_threshold.to_bits() + 1);
    // Native Sprite::DrawTexture accepts any positive diffuse corner, then
    // converts its color to a byte. Glow independently requires alpha > 0.0001.
    // All positive alphas below quantize to zero.
    let cases: [(&str, f32, Option<[f32; 4]>, f32, &[f32]); 11] = [
        ("tiny diffuse", tiny, None, 0.0, &[0.0]),
        ("epsilon diffuse", f32::EPSILON, None, 0.0, &[0.0]),
        ("zero diffuse", 0.0, None, 0.0, &[]),
        ("tiny glow", 0.0, None, tiny, &[]),
        ("glow threshold", 0.0, None, glow_threshold, &[]),
        ("glow above threshold", 0.0, None, visible_glow, &[1.0]),
        ("diffuse and glow", tiny, None, visible_glow, &[0.0, 1.0]),
        ("top left corner", tiny, Some([1.0, 0.0, 0.0, 0.0]), 0.0, &[0.0]),
        ("top right corner", tiny, Some([0.0, 1.0, 0.0, 0.0]), 0.0, &[0.0]),
        ("bottom left corner", tiny, Some([0.0, 0.0, 1.0, 0.0]), 0.0, &[0.0]),
        ("bottom right corner", tiny, Some([0.0, 0.0, 0.0, 1.0]), 0.0, &[0.0]),
    ];
    for camera in [
        None,
        Some(SongLuaOverlayState {
            fov: Some(45.0),
            vanishpoint: Some([320.0, 240.0]),
            ..Default::default()
        }),
    ] {
        for cached in [false, true] {
            let mut scratch = SongLuaProjectedMeshScratch::default();
            for (label, alpha, corner_alphas, glow_alpha, expected_masks) in cases {
                let actors = build_song_lua_overlay_actor_with_scratch(
                    &overlay,
                    SongLuaOverlayState {
                        x: 320.0,
                        y: 240.0,
                        diffuse: [1.0, 1.0, 1.0, alpha],
                        vertex_colors: corner_alphas.map(|alphas| {
                            alphas.map(|alpha| [1.0, 1.0, 1.0, alpha])
                        }),
                        glow: [1.0, 1.0, 1.0, glow_alpha],
                        ..Default::default()
                    },
                    camera,
                    &assets,
                    0,
                    640.0,
                    480.0,
                    0.0,
                    0.0,
                    0.0,
                    None,
                    cached.then_some(&mut scratch),
                )
                .unwrap_or_default();
                let frame = deadlib_present::compose::build_screen_with_texture_context(
                    &actors,
                    [0.0; 4],
                    &metrics,
                    &font::FontMap::default(),
                    0.0,
                    assets.texture_context(),
                );
                let masks = frame.sprite_instances.iter().map(|instance| instance.texture_mask)
                    .chain(frame.tmesh_instances.iter().map(|instance| instance.texture_mask))
                    .collect::<Vec<_>>();
                assert_eq!(masks, expected_masks, "{label}, camera={camera:?}, cached={cached}");
                assert_eq!(frame.ops.is_empty(), expected_masks.is_empty(), "{label}");
                for op in &frame.ops {
                    match op {
                        DrawOp::Sprite(run) => {
                            for instance in &frame.sprite_instances[run.instance_start as usize
                                ..(run.instance_start + run.instance_count) as usize]
                            {
                                assert!(instance.size.iter().all(|size| *size > 0.0), "{label}");
                                assert_eq!(instance.tint[3], 0.0, "{label}");
                            }
                        }
                        DrawOp::TexturedMesh(run) => {
                            let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                            assert_eq!(vertices.len(), 6, "{label}");
                            for instance in &frame.tmesh_instances[run.instance_start as usize
                                ..(run.instance_start + run.instance_count) as usize]
                            {
                                assert!(vertices.iter().all(|vertex| {
                                    vertex.color[3] * instance.tint[3] == 0.0
                                }), "{label}");
                            }
                        }
                        other => panic!("unexpected Sprite draw: {other:?}"),
                    }
                }
            }
        }
    }
}

#[test]
fn song_lua_sprite_glow_draws_once_with_native_blend_and_sampler() {
    use deadlib_render_core::{
        DrawOp, SamplerDesc, SamplerFilter, SamplerWrap, texture_sampler_desc,
    };
    let key = "song-lua-cyber-glow.png";
    let mut assets = AssetManager::new();
    assets.queue_texture_upload(key.to_owned(), deadlib_image::RgbaImage::new(64, 64));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
    for camera in [
        None,
        Some(SongLuaOverlayState {
            fov: Some(45.0),
            vanishpoint: Some([320.0, 240.0]),
            ..Default::default()
        }),
    ] {
        for cached in [false, true] {
            for (blend, texture_filtering, texture_wrapping) in [
                (SongLuaOverlayBlendMode::Alpha, true, false),
                (SongLuaOverlayBlendMode::Add, true, false),
                (SongLuaOverlayBlendMode::Alpha, false, false),
                (SongLuaOverlayBlendMode::Add, false, false),
                (SongLuaOverlayBlendMode::Alpha, true, true),
                (SongLuaOverlayBlendMode::Add, true, true),
                (SongLuaOverlayBlendMode::Alpha, false, true),
                (SongLuaOverlayBlendMode::Add, false, true),
            ] {
                let mut scratch = SongLuaProjectedMeshScratch::default();
                let actors = build_song_lua_overlay_actor_with_scratch(
                    &overlay,
                    SongLuaOverlayState {
                        x: 320.0,
                        y: 240.0,
                        diffuse: [1.0, 1.0, 1.0, 0.8],
                        glow: [1.0, 1.0, 1.0, 0.4],
                        blend,
                        texture_filtering,
                        texture_wrapping,
                        ..Default::default()
                    },
                    camera,
                    &assets,
                    0,
                    640.0,
                    480.0,
                    0.0,
                    0.0,
                    0.0,
                    None,
                    cached.then_some(&mut scratch),
                )
                .expect("visible glowing Sprite");
                let frame = deadlib_present::compose::build_screen_with_texture_context(
                    &actors,
                    [0.0; 4],
                    &metrics,
                    &font::FontMap::default(),
                    0.0,
                    assets.texture_context(),
                );
                assert_eq!(
                    frame.sprite_instances.len() + frame.tmesh_instances.len(),
                    2,
                    "Sprite::DrawTexture emits one diffuse and one glow: camera={camera:?}, cached={cached}"
                );
                for op in &frame.ops {
                    let (actual, handle, repeat, sampler) = match op {
                        DrawOp::Sprite(run) => (run.blend, run.texture_handle, false, None),
                        DrawOp::TexturedMesh(run) => {
                            (run.blend, run.texture_handle, true, run.sampler)
                        }
                        other => panic!("unexpected Sprite draw: {other:?}"),
                    };
                    assert_eq!(actual, song_lua_overlay_blend(blend));
                    // Native Sprite::DrawTexture sets these states once, before
                    // both diffuse and glow. Check the renderer's effective
                    // sampler: an omitted mesh override falls back to repeat.
                    assert_eq!(
                        texture_sampler_desc(SamplerDesc::default(), handle, repeat, sampler),
                        SamplerDesc {
                            filter: if texture_filtering {
                                SamplerFilter::Linear
                            } else {
                                SamplerFilter::Nearest
                            },
                            wrap: if texture_wrapping {
                                SamplerWrap::Repeat
                            } else {
                                SamplerWrap::Clamp
                            },
                            mipmaps: false,
                        },
                        "Sprite diffuse/glow sampler: camera={camera:?}, cached={cached}, filtering={texture_filtering}, wrapping={texture_wrapping}, op={op:?}"
                    );
                }
                let masks = frame
                    .sprite_instances
                    .iter()
                    .map(|i| i.texture_mask)
                    .chain(frame.tmesh_instances.iter().map(|i| i.texture_mask))
                    .collect::<Vec<_>>();
                assert_eq!(masks, [0.0, 1.0]);
            }
        }
    }
}

#[test]
fn song_lua_overlay_wraps_runtime_actors_with_glow() {
    let sprite_key = "song-lua-glow.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(sprite_key.clone(), deadlib_image::RgbaImage::new(32, 24));

    let sprite = SongLuaOverlayActor {
        kind: test_sprite_kind(&sprite_key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let sprite_actors = build_song_lua_overlay_actor(
        &sprite,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            glow: [0.1, 0.2, 0.3, 0.4],
            ..SongLuaOverlayState::default()
        },
        None,
        &asset_manager,
        790,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actors("glowing sprite should render");

    match sprite_actors.as_slice() {
        [
            Actor::Sprite {
                tint,
                glow,
                blend,
                z,
                ..
            },
        ] => {
            assert_eq!(blend, &BlendMode::Alpha);
            assert_eq!(z, &790);
            assert_eq!(tint, &[1.0; 4]);
            assert_eq!(glow, &[0.1, 0.2, 0.3, 0.4]);
        }
        other => panic!("expected one sprite with its native glow pass, got {other:?}"),
    }

    let quad = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::Quad,
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let quad_actors = build_song_lua_overlay_actor(
        &quad,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([100.0, 50.0]),
            diffuse: [1.0, 1.0, 1.0, 0.0],
            effect_mode: deadlib_present::anim::EffectMode::GlowShift,
            effect_color1: [0.3, 0.4, 0.5, 0.6],
            effect_color2: [0.1, 0.2, 0.3, 0.1],
            effect_period: 1.0,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        791,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    );
    assert!(
        quad_actors.is_none(),
        "transparent glowshift must not emit a glow pass"
    );
}

#[test]
fn projected_sprite_keeps_native_zoom_and_uvs() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/itgmania-song-lua-micro/perspective-float-native.json"
    )))
    .expect("native perspective fixture");
    let mirrored = native["samples"][0]["actors"]
        .as_array()
        .expect("native actors")
        .iter()
        .find(|actor| actor["name"] == "Mirrored")
        .expect("native mirrored sprite");
    let key = "native-mirrored.png";
    let mut assets = AssetManager::new();
    assets.queue_texture_upload(key.to_owned(), deadlib_image::RgbaImage::new(64, 32));
    let overlay = SongLuaOverlayActor {
        kind: test_sprite_kind(key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let state = SongLuaOverlayState {
        x: 320.0,
        y: 150.0,
        z: 40.0,
        zoom_x: -0.8,
        zoom_y: 1.2,
        rot_x_deg: 15.0,
        rot_y_deg: 20.0,
        rot_z_deg: 30.0,
        halign: 0.25,
        valign: 0.75,
        ..SongLuaOverlayState::default()
    };
    let actor = build_song_lua_overlay_actor(
        &overlay,
        state,
        Some(SongLuaOverlayState {
            fov: Some(120.0),
            vanishpoint: Some([427.0, 240.0]),
            ..SongLuaOverlayState::default()
        }),
        &assets,
        0,
        854.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("mirrored sprite renders");
    let Actor::TexturedMesh {
        local_transform,
        vertices,
        ..
    } = actor
    else {
        panic!("expected projected textured mesh");
    };
    assert_eq!(vertices.len(), 6);
    let projection =
        deadlib_math::Mat4::orthographic_rh_gl(0.0, 854.0, 480.0, 0.0, -1.0, 1.0);
    for (vertex, corner) in vertices.iter().zip([0, 3, 2, 0, 2, 1]) {
        let expected = &mirrored["draws"][0]["vertices"][corner];
        for axis in 0..2 {
            assert_eq!(
                vertex.uv[axis],
                expected["uv"][axis].as_f64().expect("native UV") as f32
            );
        }
        let clip = projection
            * local_transform
            * Vector4::new(vertex.pos[0], vertex.pos[1], vertex.pos[2], 1.0);
        for axis in 0..4 {
            let expected = expected["clip"][axis]
                .as_f64()
                .expect("native clip coordinate") as f32;
            assert!(
                (clip[axis] - expected).abs() <= 0.002,
                "axis {axis}: {} vs {expected}",
                clip[axis]
            );
        }
    }
}

#[test]
fn song_lua_projected_overlay_applies_fade_edges_at_runtime() {
    let sprite_key = "song-lua-projected-fade.png".to_string();
    let mut asset_manager = AssetManager::new();
    asset_manager.queue_texture_upload(sprite_key.clone(), deadlib_image::RgbaImage::new(64, 32));

    let sprite = SongLuaOverlayActor {
        kind: test_sprite_kind(&sprite_key),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let state = SongLuaOverlayState {
        x: 320.0,
        y: 240.0,
        diffuse: [0.8, 0.7, 0.6, 0.5],
        fadeleft: 0.25,
        faderight: 0.25,
        ..SongLuaOverlayState::default()
    };
    let camera = Some(SongLuaOverlayState {
        fov: Some(45.0),
        ..SongLuaOverlayState::default()
    });
    let actor = build_song_lua_overlay_actor(
        &sprite,
        state,
        camera,
        &asset_manager,
        792,
        640.0,
        480.0,
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("projected fading sprite should render");

    let expected_vertices = match actor {
        Actor::TexturedMesh {
            tint, vertices, z, ..
        } => {
            assert_eq!(z, 792);
            assert_eq!(tint, [0.8, 0.7, 0.6, 0.5]);
            assert_eq!(vertices.len(), 18);
            // Native Sprite::DrawPrimitives emits the inside before its left
            // and right fades, even though their cells are adjacent in X.
            for (quad, [left, right]) in vertices.chunks_exact(6)
                .zip([[0.25, 0.75], [0.0, 0.25], [0.75, 1.0]])
            {
                assert_eq!(quad[0].uv, [left, 0.0]);
                assert_eq!(quad[1].uv, [right, 0.0]);
                assert_eq!(quad[2].uv, [right, 1.0]);
            }
            assert!(vertices.iter().all(|vertex| {
                (vertex.color[0] - 1.0).abs() <= 0.000_1
                    && (vertex.color[1] - 1.0).abs() <= 0.000_1
                    && (vertex.color[2] - 1.0).abs() <= 0.000_1
            }));
            assert!(vertices.iter().any(|vertex| vertex.color[3] <= 0.000_1));
            assert!(
                vertices
                    .iter()
                    .any(|vertex| (vertex.color[3] - 1.0).abs() <= 0.000_1)
            );
            vertices
        }
        other => panic!("expected projected textured mesh, got {other:?}"),
    };

    let mut scratch = SongLuaProjectedMeshScratch::textured(PROJECTED_MESH_VERTEX_CAPACITY);
    let build_reused = |scratch: &mut SongLuaProjectedMeshScratch| {
        build_song_lua_overlay_actor_with_scratch(
            &sprite,
            state,
            camera,
            &asset_manager,
            792,
            640.0,
            480.0,
            0.0,
            0.0,
            0.0,
            None,
            Some(scratch),
        )
        .expect_actor("projected fading sprite should reuse its mesh")
    };
    let Actor::ReusableTexturedMesh {
        vertices: reused_vertices,
        ..
    } = build_reused(&mut scratch)
    else {
        panic!("expected reusable projected textured mesh");
    };
    assert_eq!(expected_vertices.as_ref(), reused_vertices.as_slice());
    let buffer_ptr = Arc::as_ptr(&reused_vertices);
    drop(reused_vertices);
    let Actor::ReusableTexturedMesh {
        vertices: next_vertices,
        ..
    } = build_reused(&mut scratch)
    else {
        panic!("expected reusable projected textured mesh");
    };
    assert_eq!(Arc::as_ptr(&next_vertices), buffer_ptr);
    assert_eq!(scratch.replacements, 0);

    let Actor::TexturedMesh { vertices, .. } = build_song_lua_overlay_actor(
        &sprite,
        SongLuaOverlayState { fadetop: 0.25, fadebottom: 0.25, ..state },
        camera, &asset_manager, 792, 640.0, 480.0, 0.0, 0.0, 0.0,
    ).expect_actor("sprite with four faded edges should render") else {
        panic!("expected projected textured mesh");
    };
    assert_eq!(vertices.len(), 30, "native omits the four corner cells");
    for (quad, [left, top, right, bottom]) in vertices.chunks_exact(6).zip([
        [0.25, 0.25, 0.75, 0.75], // inside
        [0.0, 0.25, 0.25, 0.75], // left
        [0.75, 0.25, 1.0, 0.75], // right
        [0.25, 0.0, 0.75, 0.25], // top
        [0.25, 0.75, 0.75, 1.0], // bottom
    ]) {
        assert_eq!(quad[0].uv, [left, top]);
        assert_eq!(quad[1].uv, [right, top]);
        assert_eq!(quad[2].uv, [right, bottom]);
    }
}

#[test]
fn song_lua_overlay_applies_bitmaptext_layout_at_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("WRAP"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            wrap_width_pixels: Some(64),
            max_width: Some(80.0),
            max_height: Some(40.0),
            max_w_pre_zoom: true,
            max_h_pre_zoom: false,
            text_jitter: true,
            text_distortion: 0.5,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        787,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("bitmap text layout should render");

    match text_actor {
        Actor::Text {
            wrap_width_pixels,
            max_width,
            max_height,
            max_w_pre_zoom,
            max_h_pre_zoom,
            jitter,
            distortion,
            z,
            ..
        } => {
            assert_eq!(z, 787);
            assert_eq!(wrap_width_pixels, Some(64));
            assert_eq!(max_width, Some(80.0));
            assert_eq!(max_height, Some(40.0));
            assert!(max_w_pre_zoom);
            assert!(!max_h_pre_zoom);
            assert!(jitter);
            assert_eq!(distortion, 0.5);
        }
        other => panic!("expected bitmap text actor with layout settings, got {other:?}"),
    }
}

#[test]
fn song_lua_bitmaptext_max_dimension_use_zoom_reaches_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("USEZOOM"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            max_width: Some(80.0),
            max_height: Some(40.0),
            max_w_pre_zoom: true,
            max_h_pre_zoom: true,
            max_dimension_uses_zoom: true,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        0,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("bitmap text max dimension zoom should render");

    match text_actor {
        Actor::Text {
            max_w_pre_zoom,
            max_h_pre_zoom,
            ..
        } => {
            assert!(!max_w_pre_zoom);
            assert!(!max_h_pre_zoom);
        }
        other => panic!("expected bitmap text actor with max-dimension zoom, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_applies_bitmaptext_attributes_at_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("ATTR"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: Arc::from([TextAttribute {
                start: 1,
                length: 2,
                color: [0.2, 0.4, 0.6, 0.8],
                vertex_colors: None,
                glow: None,
            }]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        791,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("bitmap text with attributes should render");

    match text_actor {
        Actor::Text { attributes, z, .. } => {
            assert_eq!(z, 791);
            assert_eq!(attributes.len(), 1);
            assert_eq!(attributes[0].start, 1);
            assert_eq!(attributes[0].length, 2);
            assert_eq!(attributes[0].color, [0.2, 0.4, 0.6, 0.8]);
        }
        other => panic!("expected bitmap text actor with attributes, got {other:?}"),
    }
}

#[test]
fn song_lua_bitmaptext_attributes_can_ignore_actor_diffuse_at_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("ATTR"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: Arc::from([TextAttribute {
                start: 1,
                length: 2,
                color: [0.2, 0.4, 0.6, 0.8],
                vertex_colors: None,
                glow: None,
            }]),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&text));
    let text_actor = build_song_lua_overlay_actor_with_scratch(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            diffuse: [0.5, 0.6, 0.7, 0.9],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        792,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actor("bitmap text with non-multiplied attributes should render");

    let first_ptr = match text_actor {
        Actor::Text {
            color,
            attributes: TextAttributes::Reusable(attributes),
            z,
            ..
        } => {
            assert_eq!(z, 792);
            assert_eq!(color, [1.0, 1.0, 1.0, 1.0]);
            assert_eq!(attributes.len(), 2);
            assert_eq!(attributes[0].start, 0);
            assert_eq!(attributes[0].length, 4);
            assert_eq!(attributes[0].color, [0.5, 0.6, 0.7, 0.9]);
            assert_eq!(attributes[1].start, 1);
            assert_eq!(attributes[1].length, 2);
            assert_eq!(attributes[1].color, [0.2, 0.4, 0.6, 0.8]);
            Arc::as_ptr(&attributes)
        }
        other => {
            panic!("expected bitmap text actor with non-multiplied attributes, got {other:?}")
        }
    };

    let text_actor = build_song_lua_overlay_actor_with_scratch(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            diffuse: [0.5, 0.6, 0.7, 0.9],
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        792,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
        None,
        scratch.first_mut(),
    )
    .expect_actor("prewarmed diffuse attributes should render again");
    let Actor::Text {
        attributes: TextAttributes::Reusable(attributes),
        ..
    } = text_actor
    else {
        panic!("expected reusable diffuse attributes");
    };
    assert_eq!(Arc::as_ptr(&attributes), first_ptr);
    assert_eq!(scratch[0].replacements, 0);
}

#[test]
fn song_lua_overlay_applies_bitmaptext_uppercase_and_vertspacing_at_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("Mixed Straße"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let mut scratch = song_lua_projected_mesh_scratch_for(std::slice::from_ref(&text))
        .pop()
        .expect("bitmap text should have overlay scratch");
    let cached = Arc::clone(
        scratch
            .uppercase_text
            .as_ref()
            .expect("uppercase text should be prewarmed"),
    );
    let build = |scratch: &mut SongLuaProjectedMeshScratch| {
        build_song_lua_overlay_actor_with_scratch(
            &text,
            SongLuaOverlayState {
                x: 320.0,
                y: 240.0,
                uppercase: true,
                vert_spacing: Some(18),
                ..SongLuaOverlayState::default()
            },
            None,
            &AssetManager::new(),
            788,
            screen_width(),
            screen_height(),
            0.0,
            0.0,
            0.0,
            None,
            Some(scratch),
        )
        .expect_actor("bitmap text uppercase and vertspacing should render")
    };
    let text_actor = build(&mut scratch);

    match text_actor {
        Actor::Text {
            content,
            line_spacing,
            z,
            ..
        } => {
            assert_eq!(z, 788);
            assert_eq!(content.as_str(), "MIXED STRASSE");
            let TextContent::Shared(shared) = content else {
                panic!("prewarmed uppercase text should stay shared");
            };
            assert!(Arc::ptr_eq(&shared, &cached));
            assert_eq!(line_spacing, Some(18));
        }
        other => {
            panic!("expected bitmap text actor with uppercase and vertspacing, got {other:?}")
        }
    }
    let Actor::Text { content, .. } = build(&mut scratch) else {
        panic!("second uppercase frame should remain text");
    };
    let TextContent::Shared(shared) = content else {
        panic!("second uppercase frame should stay shared");
    };
    assert!(Arc::ptr_eq(&shared, &cached));
}

#[test]
fn song_lua_overlay_applies_bitmaptext_skew_at_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("SKEW"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            skew_x: 0.15,
            skew_y: -0.35,
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        789,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("bitmap text skew should render");

    match text_actor {
        Actor::Text {
            local_transform, z, ..
        } => {
            let actual = local_transform.to_cols_array();
            let expected =
                song_lua_overlay_local_transform([0.0, 0.0, 0.0], 0.15, -0.35).to_cols_array();
            assert_eq!(z, 789);
            assert!(
                actual
                    .iter()
                    .zip(expected.iter())
                    .all(|(a, b)| (a - b).abs() <= 0.000_1)
            );
        }
        other => panic!("expected skewed bitmap text actor, got {other:?}"),
    }
}

#[test]
fn song_lua_overlay_applies_bitmaptext_fit_size_at_runtime() {
    let text = SongLuaOverlayActor {
        kind: SongLuaOverlayKind::BitmapText {
            font_name: "miso",
            font_path: std::path::PathBuf::from("Fonts/Common Normal.ini"),
            text: Arc::<str>::from("FIT"),
            text_changes: Arc::from([]),
            text_changes_in_seconds: false,
            stroke_color: None,
            attributes: empty_text_attributes(),
        },
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let text_actor = build_song_lua_overlay_actor(
        &text,
        SongLuaOverlayState {
            x: 320.0,
            y: 240.0,
            size: Some([120.0, 30.0]),
            ..SongLuaOverlayState::default()
        },
        None,
        &AssetManager::new(),
        790,
        screen_width(),
        screen_height(),
        0.0,
        0.0,
        0.0,
    )
    .expect_actor("bitmap text fit size should render");

    match text_actor {
        Actor::Text {
            fit_width,
            fit_height,
            z,
            ..
        } => {
            assert_eq!(z, 790);
            assert_eq!(fit_width, Some(120.0));
            assert_eq!(fit_height, Some(30.0));
        }
        other => panic!("expected bitmap text actor with fit size, got {other:?}"),
    }
}

#[test]
fn song_lua_foreground_owner_index_matches_visibility_and_activity() {
    let path = std::path::PathBuf::from("badapple.avi");
    let layer = |start_second: f32, overlay: SongLuaOverlayActor| {
        deadsync_gameplay::SongLuaVisualLayerRuntime {
            start_second,
            foreground_beats: None,
            screen_width: 640.0,
            screen_height: 480.0,
            overlays: vec![overlay],
            overlay_eases: Vec::new(),
            overlay_ease_ranges: vec![0..0],
            overlay_events: vec![Vec::new()],
            song_foreground: SongLuaCapturedActor::default(),
            song_foreground_events: Vec::new(),
        }
    };
    let overlay = || SongLuaOverlayActor {
        kind: test_sprite_path_kind(path.clone()),
        name: None,
        parent_index: None,
        initial_state: SongLuaOverlayState::default(),
        message_commands: Vec::new(),
    };
    let visuals = SongLuaRuntimeVisuals {
        screen_overlay_index: None,
        overlays: Vec::new(),
        foreground_beats: None,
        overlay_eases: Vec::new(),
        overlay_ease_ranges: Vec::new(),
        overlay_events: Vec::new(),
        background_visual_layers: vec![layer(5.0, overlay())],
        foreground_visual_layers: vec![layer(10.0, overlay())],
        player_actors: std::array::from_fn(|_| SongLuaCapturedActor::default()),
        player_events: std::array::from_fn(|_| Vec::new()),
        player_judgment_events: std::array::from_fn(|_| Vec::new()),
        player_combo_events: std::array::from_fn(|_| Vec::new()),
        song_foreground: SongLuaCapturedActor::default(),
        song_foreground_events: Vec::new(),
        hidden_players: [false; MAX_PLAYERS],
        screen_layers: std::array::from_fn(|_| SongLuaCapturedActor::default()),
        screen_layer_events: std::array::from_fn(|_| Vec::new()),
        note_hides: std::array::from_fn(|_| deadsync_gameplay::SongLuaNoteHideWindows::default()),
        column_offsets: std::array::from_fn(|_| Vec::new()),
        column_splines: std::array::from_fn(|_| Vec::new()),
        screen_width: 640.0,
        screen_height: 480.0,
    };
    let mut index = SongLuaForegroundOwnerIndex::new(&visuals);
    index.select(Some(path.as_path()));
    let root_states = Vec::new();
    let mut background_states = vec![vec![SongLuaOverlayState::default()]];
    let mut foreground_states = vec![vec![SongLuaOverlayState {
        visible: false,
        ..SongLuaOverlayState::default()
    }]];

    assert!(!index.owns(
        4.99,
        true,
        &[],
        &visuals,
        &root_states,
        &background_states,
        &foreground_states,
    ));
    assert!(index.owns(
        5.0,
        true,
        &[],
        &visuals,
        &root_states,
        &background_states,
        &foreground_states,
    ));
    background_states[0][0].visible = false;
    assert!(!index.owns(
        9.99,
        true,
        &[],
        &visuals,
        &root_states,
        &background_states,
        &foreground_states,
    ));
    foreground_states[0][0].visible = true;
    assert!(index.owns(
        10.0,
        true,
        &[0],
        &visuals,
        &root_states,
        &background_states,
        &foreground_states,
    ));
    assert!(!index.owns(
        10.01,
        false,
        &[],
        &visuals,
        &root_states,
        &background_states,
        &foreground_states,
    ));

    index.select(Some(Path::new("not-owned.avi")));
    assert!(!index.owns(
        10.0,
        true,
        &[0],
        &visuals,
        &root_states,
        &background_states,
        &foreground_states,
    ));
}

#[test]
fn song_lua_overlay_order_sorts_siblings_by_draworder() {
    let overlays = vec![
        test_order_overlay(SongLuaOverlayKind::ActorFrame, None, 20),
        test_order_overlay(SongLuaOverlayKind::Quad, Some(0), 10),
        test_order_overlay(SongLuaOverlayKind::Quad, Some(0), -5),
        test_order_overlay(SongLuaOverlayKind::Quad, None, -10),
    ];
    let states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();

    assert_eq!(
        song_lua_overlay_order(&overlays, &states, None),
        [3, 0, 2, 1]
    );
}

#[test]
fn song_lua_overlay_order_sorts_children_by_z_when_enabled() {
    let overlays = vec![
        SongLuaOverlayActor {
            kind: SongLuaOverlayKind::ActorFrame,
            name: None,
            parent_index: None,
            initial_state: SongLuaOverlayState {
                draw_by_z_position: true,
                ..SongLuaOverlayState::default()
            },
            message_commands: Vec::new(),
        },
        test_order_overlay(SongLuaOverlayKind::Quad, Some(0), 100),
        test_order_overlay(SongLuaOverlayKind::Quad, Some(0), -100),
        test_order_overlay(SongLuaOverlayKind::Quad, Some(0), 0),
    ];
    let mut states = overlays
        .iter()
        .map(|overlay| overlay.initial_state)
        .collect::<Vec<_>>();
    states[1].z = -20.0;
    states[2].z = 5.0;
    states[3].z = 0.0;

    assert_eq!(
        song_lua_overlay_order(&overlays, &states, None),
        [0, 1, 3, 2]
    );
}

#[test]
fn song_lua_layer_parent_depth_preserves_geometry_and_authored_order() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        640.0, 480.0,
    ));
    for depth in [SONG_LUA_BACKGROUND_DEPTH, SONG_LUA_FOREGROUND_DEPTH] {
        for parent_z in [-256.0, 167.5] {
            for draw_by_z_position in [false, true] {
                let mut overlays = vec![
                    test_order_overlay(SongLuaOverlayKind::ActorFrame, None, 0),
                    test_order_overlay(SongLuaOverlayKind::Quad, Some(0), 100),
                    test_order_overlay(SongLuaOverlayKind::Quad, Some(0), -100),
                ];
                overlays[0].initial_state.draw_by_z_position = draw_by_z_position;
                for (index, local_z) in [(1, -20.0), (2, 5.0)] {
                    let state = &mut overlays[index].initial_state;
                    state.x = 100.0 * index as f32;
                    state.y = 120.0;
                    state.z = local_z;
                    state.size = Some([16.0, 16.0]);
                }
                let states: Vec<_> = overlays.iter().map(|actor| actor.initial_state).collect();
                let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
                let topology = SongLuaOverlayTopologyIndex::new(&overlays);
                let mut captures = SongLuaAftCaptureScratch::new(&overlays, &topology);
                let mut projected = song_lua_projected_mesh_scratch_for(&overlays);
                let mut actors = Vec::new();
                let mut targets = Vec::new();
                let mut traversal = Vec::new();
                push_song_lua_layer_actors(
                    &mut actors,
                    &mut targets,
                    &overlays,
                    &mut order,
                    &topology,
                    &states,
                    &states,
                    SongLuaOverlayState { z: parent_z, ..SongLuaOverlayState::default() },
                    None,
                    &mut Vec::new(),
                    None,
                    &SongLuaScreenProxySources::default(),
                    None,
                    None,
                    &AssetManager::new(),
                    640.0,
                    480.0,
                    0.0,
                    0.0,
                    0.0,
                    &mut traversal,
                    &mut Vec::new(),
                    &mut Vec::new(),
                    &mut captures,
                    &mut projected,
                    depth,
                );
                let children = if draw_by_z_position { [1, 2] } else { [2, 1] };
                assert_eq!(traversal, [0, children[0], children[1]]);
                assert!(targets.is_empty());
                assert_eq!(actors.len(), 2);
                for (draw_index, (actor, child)) in actors.iter().zip(children).enumerate() {
                    let (z, local_transform) = match actor {
                        Actor::TexturedMesh { z, local_transform, .. }
                        | Actor::ReusableTexturedMesh { z, local_transform, .. } => (*z, *local_transform),
                        _ => panic!("a quad with physical Z must retain projected geometry"),
                    };
                    assert_eq!(z, depth.draw_z(draw_index + 1),
                        "parent Z {parent_z} must not move a {:?} screen layer", depth);
                    // Native's default orthographic camera spans +/-1000. The
                    // mesh keeps physical Z in that projection, independently
                    // of its integer draw layer and the chosen sibling order.
                    let origin = local_transform * Vector4::new(0.0, 0.0, 0.0, 1.0);
                    assert!((origin.x - states[child].x).abs() < 0.001);
                    assert!((origin.y - states[child].y).abs() < 0.001);
                    assert!((origin.z * 1000.0 - (parent_z + states[child].z)).abs() < 0.001,
                        "parent Z {parent_z}, child Z {}: projected origin {origin:?}", states[child].z);
                }
            }
        }
    }
}

#[test]
fn song_lua_layers_keep_background_player_foreground_order() {
    let highest_background = SONG_LUA_BACKGROUND_DEPTH.draw_z(usize::MAX);
    let player_layer = song_lua_player_layer_z(true);
    let highest_notefield_layer = song_lua_add_z(player_layer, 200);
    let foreground_layer = song_lua_add_z(SONG_LUA_OVERLAY_LAYER_Z_BASE, 0);

    assert_eq!(song_lua_player_layer_z(false), 0);
    assert!(
        highest_background < player_layer,
        "background Lua must stay below the isolated player/notefield subtree"
    );
    assert!(
        highest_notefield_layer <= foreground_layer,
        "foreground Lua should draw over the isolated player/notefield subtree"
    );
    // flip69 has more than 100 foreground actors, and its final arrow used
    // to cross the transition's z=1200 solely because of its draw index.
    for draw_index in [0, 100, 357, usize::MAX] {
        assert!(
            SONG_LUA_FOREGROUND_DEPTH.draw_z(draw_index) <= LUA_FOREGROUND_Z_MAX
        );
    }
}

#[test]
fn song_lua_overlay_delta_applies_depth_filtering_and_draw_by_z() {
    let mut state = SongLuaOverlayState::default();
    apply_overlay_delta(
        &mut state,
        &SongLuaOverlayStateDelta {
            depth_test: Some(true),
            draw_by_z_position: Some(true),
            texture_filtering: Some(false),
            ..SongLuaOverlayStateDelta::default()
        },
    );

    assert!(state.depth_test);
    assert!(state.draw_by_z_position);
    assert!(!state.texture_filtering);
}

#[test]
fn gameplay_presentation_scratch_presizes_only_active_players() {
    let actors = player_scratch::<Actor>(1, 384);
    let draws = player_scratch::<FlatDraw>(1, NOTEFIELD_ACTOR_SCRATCH_CAPACITY);

    assert!(actors.iter().all(Vec::is_empty));
    assert!(actors[0].capacity() >= 384);
    assert_eq!(actors[1].capacity(), 0);
    assert!(draws.iter().all(Vec::is_empty));
    assert!(draws[0].capacity() >= NOTEFIELD_ACTOR_SCRATCH_CAPACITY);
    assert_eq!(draws[1].capacity(), 0);
}

#[test]
fn compositor_runs_without_a_theme_and_preserves_lua_across_hud_styles() {
    crate::tests::init_paths();
    let simfile = workspace_root().join("tests/fixtures/song_lua/display-size.ssc");
    let song = Arc::new(deadsync_simfile::app_runtime::parse_song_for_test(&simfile, 0.0).unwrap());
    let chart = Arc::new(song.charts[0].clone());
    let charts = [chart.clone(), chart];
    let gameplay_chart = Arc::new(
        crate::tests::load_gameplay_charts(&song, &[0], 0.0)
            .unwrap()
            .remove(0),
    );
    let gameplay_charts = [gameplay_chart.clone(), gameplay_chart];
    let profiles = std::array::from_fn(|_| profile_data::Profile::default());
    let scroll = [ScrollSpeedSetting::XMod(1.0); MAX_PLAYERS];
    let viewport = GameplayViewport::design();
    let session = GameplaySession::default();
    let config = GameplayConfig {
        global_offset_seconds: 0.0,
        ..Default::default()
    };
    let prepared = prepare_fixture(
        &song,
        &charts,
        std::array::from_fn(|p| &gameplay_charts[p].timing),
        &profiles,
        &scroll,
        1.0,
        viewport,
        (854, 480),
        &session,
        &config,
        BackendType::preferred_vulkan(),
    );
    assert!(
        prepared.primary.is_some(),
        "the fixture must exercise real Lua compilation"
    );
    let sounds = song_lua_sound_paths(&prepared);
    let mut state: GameplayCoreState = deadsync_gameplay::init_gameplay_runtime(
        song,
        charts,
        gameplay_charts,
        viewport,
        session,
        config,
        deadsync_chart::SyncPref::Default,
        Default::default(),
        Default::default(),
        prepared,
        |_, _, _, _, _| Vec::new(),
        5,
        1.0,
        scroll,
        profiles.map(deadsync_profile_gameplay::GameplayProfile::from),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        [deadsync_gameplay::CourseLifeConfig::Bar; MAX_PLAYERS],
        false,
        [0; MAX_PLAYERS],
    );
    let visuals = &mut state.mods.song_lua_visuals;
    // Keep the fixture's AFTs active across the forward and backward seeks.
    visuals.foreground_beats = Some(0.0..=4.0);
    visuals.note_hides[0] = deadsync_gameplay::SongLuaNoteHideWindows::new(vec![
        deadsync_gameplay::SongLuaNoteHideWindowRuntime {
            column: 0,
            start_beat: 0.0,
            end_beat: 4.0,
        },
    ]);
    visuals.column_offsets[0] = vec![deadsync_gameplay::SongLuaColumnOffsetWindowRuntime {
        column: 0,
        target: deadsync_gameplay::SongLuaColumnTransformTarget::OffsetY,
        start_second: 0.0,
        end_second: 1.0,
        sustain_end_second: 2.0,
        from_y: 0.0,
        to_y: 12.0,
        easing: deadsync_gameplay::SongLuaEase::Linear,
        opt1: None,
        opt2: None,
    }];
    visuals.column_splines[0] = vec![deadsync_gameplay::SongLuaColumnSplineTrack {
        player: 0,
        column: 0,
        time_offset: 0.0,
        frames: Arc::from([]),
    }];
    visuals.player_actors[0].judgment.textures = [-1.0, 1.0]
        .map(|second| crate::SongLuaJudgmentTexture {
            second,
            path: PathBuf::from("fixture-judgment.png"),
            key: Arc::from(if second < 0.0 { "early" } else { "late" }),
            frame_size: [64.0, 16.0],
            frame_cols: 1,
            frame_rows: 6,
        })
        .into();
    state.attacks_mut().mask_windows[0] = deadsync_gameplay::build_attack_mask_windows(&[
        deadsync_gameplay::ChartAttackWindow {
            start_second: 0.0,
            len_seconds: 10.0,
            mods: "100% drunk".into(),
        },
    ]);
    let mut media = SongMedia::new(&state, sounds);
    let assets = AssetManager::new();
    let mut scratches = [FrameScratch::new(&state), FrameScratch::new(&state)];
    let options = FrameOptions {
        play_style: deadsync_gameplay::GameplayInputPlayStyle::Single,
        player_side: deadsync_gameplay::GameplayInputPlayerSide::P1,
        hide_song_bg: [false; MAX_PLAYERS],
        notefield: ViewOverride::default(),
        hide_gameplay_hud: false,
        keep_notefield_hud: false,
        apply_attacks: true,
        show_song_visuals: true,
        uptime_seconds: 0.0,
    };
    // Include a backward seek to exercise the reusable runtime state caches.
    for now in [0.0, 0.5, 1.0, 0.25] {
        state.boundary.total_elapsed_in_screen = 10.0 + now;
        state.set_current_music_time_ns(deadsync_core::song_time::song_time_ns_from_seconds(now));
        media.refresh_foreground(&state);
        let mut field_requests = [Vec::new(), Vec::new()];
        for (style, scratch) in scratches.iter_mut().enumerate() {
            let mut actors = Vec::new();
            let mut hud_count = 0;
            let segments = compose_frame(
                &mut actors,
                &state,
                &media,
                scratch,
                &assets,
                options,
                |layer, actors, _| {
                    if matches!(layer, ScreenLayer::Hud) {
                        let mut actor = test_source_actor();
                        if let Actor::Frame { background, .. } = &mut actor {
                            *background =
                                Some(deadlib_present::actors::Background::Color(if style == 0 {
                                    [1.0, 0.0, 0.0, 1.0]
                                } else {
                                    [0.0, 1.0, 0.0, 1.0]
                                }));
                        }
                        actors.push(actor);
                        hud_count += 1;
                    }
                },
                |request, _, _, _, _, _| {
                    assert_eq!(
                        request.judgment_texture.unwrap().key.as_ref(),
                        if now < 1.0 { "early" } else { "late" },
                    );
                    field_requests[style].push((
                        request.player,
                        request.judgment_visible,
                        request.combo_visible,
                    ));
                    deadsync_notefield::BuiltNotefield {
                        layout_center_x: 200.0,
                        field_camera: None,
                        field_camera_generation: 0,
                        field_actors: None,
                        field_draw_range: None,
                        judgment_actors: None,
                        judgment_draw_range: None,
                        combo_actors: None,
                        combo_draw_range: None,
                        hud_parts: Default::default(),
                    }
                },
            );
            assert_eq!(hud_count, 1, "each caller supplies its own HUD");
            assert!(segments.segments(scratch, &actors).count() > 0);
            assert_eq!(
                scratch.render_targets().len(),
                3,
                "all authored AFT passes survive at {now}s (beat {})",
                state.current_beat(),
            );
        }
        assert_eq!(field_requests[0], field_requests[1]);
        assert!(!field_requests[0].is_empty());
        assert_eq!(
            scratches[0].song_lua_overlay_state_scratch,
            scratches[1].song_lua_overlay_state_scratch
        );
        let target_sizes = |scratch: &FrameScratch| {
            scratch
                .render_targets()
                .iter()
                .map(|target| (target.size, target.logical_size, target.children.len()))
                .collect::<Vec<_>>()
        };
        assert_eq!(target_sizes(&scratches[0]), target_sizes(&scratches[1]));
    }

    use deadsync_assets::gameplay_noteskin::GameplayNoteskinAssets;
    use deadsync_assets::gameplay_stage::{ActiveGameplayStage, PreparedGameplayStage};
    use deadsync_gameplay::practice::editor::{PracticeEditorCommand, PracticePlayRange};
    use deadsync_gameplay::practice::{PracticeSession, PracticeViewRequest};
    use deadsync_notefield::{
        CapturedActorScratch, MeasureLineMode, NotefieldComposeRequest, NotefieldHudComposeResult,
        NotefieldSettings, PreparedNotefield,
    };
    use deadsync_song_lua::gameplay_presentation::{
        FieldHudBuffers, FieldPresentation, FramePresentationContext, GameplayFrameBuffers,
        GameplayFramePresenter, GameplayFrameView, SongFrameContent, compose_stage_frame,
    };
    use deadsync_song_lua::gameplay_session::StageNoteskins;
    use deadsync_song_lua::playback as shared;

    struct FixturePresenter<'a> {
        noteskins: &'a GameplayNoteskinAssets,
        expect_song_content: bool,
        capture_storage: &'a std::cell::Cell<Option<*const CapturedActorScratch>>,
    }

    impl GameplayFramePresenter for FixturePresenter<'_> {
        type Profile = deadsync_profile_gameplay::GameplayProfile;
        type Slot = SpriteSlot;
        type View = GameplayFrameView;
        type Policy = [f32; 4];
        type Scratch = usize;

        fn draw_layers<'a>(
            &'a self,
            hud_count: &'a mut usize,
            context: FramePresentationContext<'a, Self::View, Self::Policy>,
        ) -> impl FnMut(shared::ScreenLayer, &mut Vec<Actor>, shared::FieldLayout) + 'a {
            move |layer, actors, _| match layer {
                shared::ScreenLayer::Hud => *hud_count += 1,
                shared::ScreenLayer::System => {
                    let mut actor = test_source_actor();
                    if let Actor::Frame { background, .. } = &mut actor {
                        *background =
                            Some(deadlib_present::actors::Background::Color(context.policy));
                    }
                    actors.push(actor);
                }
                _ => {}
            }
        }

        fn field_presentation(
            &self,
            _: FramePresentationContext<'_, Self::View, Self::Policy>,
            _player: usize,
        ) -> FieldPresentation<'_> {
            FieldPresentation::default()
        }

        fn draw_field_hud(
            &self,
            _: FramePresentationContext<'_, Self::View, Self::Policy>,
            gameplay: &GameplayCoreState,
            frame: &shared::FieldFrame<'_>,
            request: &NotefieldComposeRequest<'_, Self::Slot>,
            prepared: &PreparedNotefield<'_, Self::Slot>,
            buffers: FieldHudBuffers<'_>,
        ) -> NotefieldHudComposeResult {
            let capture_storage = std::ptr::from_ref(&*buffers.capture);
            if let Some(previous) = self.capture_storage.replace(Some(capture_storage)) {
                assert_eq!(capture_storage, previous);
            }
            assert!(prepared.notes.is_some(), "the game prepared the actual noteskin");
            assert!(std::ptr::eq(request.chart.notes, gameplay.notes()));
            assert_eq!(frame.music_time_s, gameplay.current_music_time_seconds());
            assert_eq!(request.geometry.player_idx, frame.player);
            assert_eq!(
                request.settings,
                NotefieldSettings {
                    mine_size_scale: 2.0,
                    measure_line_mode: MeasureLineMode::Eighth,
                    measure_cues: true,
                    column_cues: true,
                    crossover_cues: true,
                    crossover_countdown: true,
                    column_flash: true,
                    notefield_offset: [50.0, -50.0],
                    fallback_mini_percent: 20.0,
                    hide_targets: false,
                    hold_explosion_enabled: false,
                    hide_tap_explosion_noteskin: false,
                },
            );
            let player = frame.player;
            let base = self.noteskins.noteskin[player].as_deref().unwrap();
            let receptor = self.noteskins.receptor_noteskin[player].as_deref().unwrap();
            assert!(std::ptr::eq(request.noteskin.base.unwrap(), base));
            assert!(std::ptr::eq(request.noteskin.mine.unwrap(), base));
            assert!(std::ptr::eq(request.noteskin.receptor.unwrap(), receptor));
            assert!(std::ptr::eq(request.noteskin.tap_explosion.unwrap(), base));
            let visuals = gameplay.song_lua_visuals();
            if self.expect_song_content {
                assert_eq!(request.visual.visual.drunk, 1.0);
                assert!(std::ptr::eq(
                    request.song_lua.note_hides.unwrap(),
                    &visuals.note_hides[player],
                ));
                assert!(std::ptr::eq(
                    request.song_lua.column_offsets,
                    visuals.column_offsets[player].as_slice(),
                ));
                assert!(std::ptr::eq(
                    request.song_lua.column_splines,
                    visuals.column_splines[player].as_slice(),
                ));
                assert_eq!(frame.judgment_texture.unwrap().key.as_ref(), "early");
            } else {
                assert_eq!(request.visual.visual.drunk, 0.0);
                assert!(request.song_lua.note_hides.is_none());
                assert!(request.song_lua.column_offsets.is_empty());
                assert!(request.song_lua.column_splines.is_empty());
                assert!(frame.judgment_texture.is_none());
            }
            NotefieldHudComposeResult::default()
        }
    }

    let style = deadsync_noteskin::Style {
        num_cols: state.cols_per_player(),
        num_players: state.num_players(),
    };
    let load_skin = |name| Arc::new(deadsync_assets::noteskin::load_itg_skin(&style, name).unwrap());
    let noteskin_assets = GameplayNoteskinAssets {
        noteskin: [Some(load_skin("cel")), None],
        receptor_noteskin: [Some(load_skin("metal")), None],
        ..Default::default()
    };
    state.update_profile(0, |profile| {
        profile.mine_size_percent = 250;
        profile.measure_lines = profile_data::MeasureLines::Eighth;
        profile.measure_cues = true;
        profile.column_cues = true;
        profile.crossover_cues = true;
        profile.column_countdown = true;
        profile.column_flash_on_miss = true;
        profile.note_field_offset_x = 99;
        profile.note_field_offset_y = -99;
        profile.mini_percent = 20;
        profile.hide_targets = false;
        profile
            .tap_explosion_active_mask
            .remove(profile_data::TapExplosionMask::HOLDING);
    });
    let mut prepared = PreparedGameplayStage::from_gameplay(state, noteskin_assets);
    prepared.song_lua_sound_paths = media.sound_paths;
    let (mut stage, _) = prepared.into_parts();
    let arena = stage.actor_resources();
    arena.lock_growth();
    let warmed = arena.stats();
    assert!(warmed.textures > 0, "stage prewarmed its own noteskin textures");
    for skin in stage.noteskin_assets.components_for_player(0).into_iter().flatten() {
        skin.for_each_slot(|slot| {
            let _ = slot.actor_texture_source(arena, &deadlib_assets::METADATA_TEXTURE_CONTEXT);
        });
    }
    assert_eq!(arena.stats(), warmed);
    let noteskins = stage.noteskin_assets.clone();
    let capture_storage = std::cell::Cell::new(None);
    let presenter = |expect_song_content| FixturePresenter {
        noteskins: &noteskins,
        expect_song_content,
        capture_storage: &capture_storage,
    };
    stage.gameplay.update_profile(0, |profile| {
        profile.hide_targets = true;
        profile.measure_lines = profile_data::MeasureLines::Off;
        profile.tap_explosion_noteskin = Some(profile_data::NoteSkin::none_choice());
    });
    let hide_tap_explosion = stage.profiles()[0].tap_explosion_noteskin_hidden();
    assert!(
        stage.noteskin_assets.selected_components_for_player(0, hide_tap_explosion)[3]
            .is_none()
    );
    let song_time = stage.current_music_time_ns();
    let mut hud_counts = [0; 2];
    let mut song = stage.song_scratch.take().expect("stage frame scratch");
    let song_frame = std::ptr::from_ref(song.as_ref());
    deadsync_gameplay::refresh_active_attack_masks(&mut stage.gameplay, 1.0);
    for (hud_count, color) in hud_counts
        .iter_mut()
        .zip([[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]])
    {
        let mut actors = Vec::new();
        stage.actor_resources().begin_hit_stats(true);
        let segments = compose_stage_frame(
            &mut actors,
            &stage,
            &presenter(true),
            GameplayFrameBuffers {
                song: &mut song,
                presentation: hud_count,
            },
            FramePresentationContext {
                assets: &assets,
                view: GameplayFrameView::default(),
                uptime_seconds: 0.0,
                policy: color,
            },
            SongFrameContent::PLAYBACK,
        );
        assert!(segments.segments(&song, &actors).count() > 0);
        assert!(
            stage.actor_resources().stats().texture_hits > 0,
            "the game draws the field with the stage's prewarmed textures with an empty HUD",
        );
        assert_eq!(song.render_targets().len(), 3);
        assert!(actors.iter().any(|actor| {
            matches!(
                actor,
                Actor::Frame {
                    background: Some(deadlib_present::actors::Background::Color(tint)),
                    ..
                } if *tint == color
            )
        }));
        assert_eq!(std::ptr::from_ref(song.as_ref()), song_frame);
        assert_eq!(stage.current_music_time_ns(), song_time);
    }
    assert_eq!(hud_counts, [1, 1]);

    let mut practice = PracticeSession::new(&mut stage.gameplay, Default::default());
    let mut practice_hud_count = 0;
    let mut assert_practice_frame =
        |stage: &mut ActiveGameplayStage, practice: &PracticeSession, playing| {
            stage.gameplay.set_current_music_time_ns(song_time);
            deadsync_gameplay::refresh_active_attack_masks(&mut stage.gameplay, 1.0);
            let mut actors = Vec::new();
            compose_stage_frame(
                &mut actors,
                stage,
                &presenter(playing),
                GameplayFrameBuffers {
                    song: &mut song,
                    presentation: &mut practice_hud_count,
                },
                FramePresentationContext {
                    assets: &assets,
                    view: GameplayFrameView::default(),
                    uptime_seconds: 0.0,
                    policy: [1.0; 4],
                },
                SongFrameContent::for_practice(practice),
            );
            assert_eq!(
                song.render_targets().len(),
                if playing { 3 } else { 0 },
            );
            assert_eq!(std::ptr::from_ref(song.as_ref()), song_frame);
        };
    let snap = |_: &std::path::Path, seconds| seconds;
    assert_practice_frame(&mut stage, &practice, false);
    assert_eq!(
        practice.execute(
            &mut stage.gameplay,
            PracticeEditorCommand::Play(PracticePlayRange::WholeSong),
            snap,
            |_, _| {},
        ),
        PracticeViewRequest::PlaybackStarted
    );
    assert_practice_frame(&mut stage, &practice, true);

    let now = std::time::Instant::now();
    let back = deadsync_input::InputEvent::new(
        deadsync_input::VirtualAction::p1_back,
        0,
        true,
        deadsync_core::input::InputSource::Keyboard,
        now,
        0,
        now,
        now,
    );
    assert_eq!(
        practice.handle_input(&mut stage.gameplay, &back, snap, |_, _| {}),
        PracticeViewRequest::PlaybackStopped
    );
    assert_practice_frame(&mut stage, &practice, false);
    stage.song_scratch = Some(song);
}

fn prepare_fixture(
    song: &SongData,
    charts: &[Arc<ChartData>; MAX_PLAYERS],
    timing: [&TimingData; MAX_PLAYERS],
    player_profiles: &[profile_data::Profile; MAX_PLAYERS],
    scroll_speed: &[ScrollSpeedSetting; MAX_PLAYERS],
    music_rate: f32,
    viewport: GameplayViewport,
    display_size: (u32, u32),
    session: &GameplaySession,
    config: &GameplayConfig,
    video_renderer: BackendType,
) -> super::PreparedGameplaySongLua<SpriteSlot> {
    let mut context = deadsync_assets::song_lua::song_lua_play_context(
        song,
        charts,
        timing,
        player_profiles,
        scroll_speed,
        music_rate,
        viewport,
        display_size,
        16.0 / 9.0,
        0.0,
        session,
        config,
        &video_renderer.to_string(),
    );
    context.media_probes.sound_length_seconds = Some(|path| {
        deadlib_audio_decode::file_length_seconds(path, Default::default())
    });
    super::prepare_song_lua(
        song,
        &context,
        compile_song_lua,
        deadsync_assets::song_lua::compile_song_lua_layers,
    )
}

#[test]
fn parent_pulse_advances_without_local_writes() {
    let parent = SongLuaOverlayState {
        x: 100.0,
        zoom: 2.0,
        effect_mode: deadlib_present::anim::EffectMode::Pulse,
        effect_clock: deadlib_present::anim::EffectClock::Beat,
        effect_period: 2.0,
        effect_magnitude: [0.5, 1.0, 10.0],
        ..Default::default()
    };
    let child = SongLuaOverlayState {
        x: 20.0,
        z: 10.0,
        zoom: 0.8,
        ..Default::default()
    };
    let overlays: Vec<SongLuaOverlayActor> = vec![
        SongLuaOverlayActor {
            kind: SongLuaOverlayKind::ActorFrame,
            name: None,
            parent_index: None,
            initial_state: parent,
            message_commands: vec![],
        },
        SongLuaOverlayActor {
            kind: SongLuaOverlayKind::Quad,
            name: None,
            parent_index: Some(0),
            initial_state: child,
            message_commands: vec![],
        },
    ];
    let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
    assert!(order.dynamic_local_indices.is_empty());
    assert_eq!(order.effect_composed_indices.as_ref(), &[0, 1]);
    let (mut local, mut composed) = song_lua_overlay_initial_state_sets(&overlays, 854.0, 480.0);
    let mut messages = vec![];
    let capacity = (local.capacity(), composed.capacity());
    for (seconds, beat, x, z) in [
        (10.0, 0.0, 120.0, 10.0),
        (10.0, 1.0, 140.0, 20.0),
        (10.0, 2.0, 120.0, 10.0),
        (3.0, 1.0, 140.0, 20.0),
    ] {
        song_lua_overlay_state_sets_active_into(
            seconds,
            &overlays,
            &[],
            &[],
            &[],
            854.0,
            480.0,
            &mut order,
            &mut messages,
            &mut local,
            &mut composed,
            [seconds, beat],
        );
        assert_eq!(local, vec![parent, child]);
        assert_eq!(composed[0], parent);
        assert_eq!([composed[1].x, composed[1].z], [x, z]);
        assert_eq!((local.capacity(), composed.capacity()), capacity);
    }
}

#[test]
fn parent_motion_advances_without_local_writes() {
    use deadlib_present::anim::{EffectClock, EffectMode};
    // Known quarter-cycle poses exercise clock-only recomposition and seeks.
    for (mode, rotation, magnitude, poses) in [
        (
            EffectMode::Bob,
            90.0,
            [10.0, 0.0, 0.0],
            [[110.0, 98.0], [100.0, 90.0], [90.0, 82.0], [100.0, 90.0]],
        ),
        (
            EffectMode::Bounce,
            90.0,
            [10.0, 0.0, 0.0],
            [
                [107.07107, 98.0],
                [110.0, 90.0],
                [107.07107, 82.0],
                [100.0, 90.0],
            ],
        ),
        (
            EffectMode::Wag,
            0.0,
            [0.0, 0.0, 90.0],
            [[100.0, 98.0], [140.0, 50.0], [100.0, 18.0], [140.0, 50.0]],
        ),
    ] {
        let parent = SongLuaOverlayState {
            x: 100.0,
            y: 50.0,
            zoom: 2.0,
            rot_z_deg: rotation,
            effect_mode: mode,
            effect_clock: EffectClock::Time,
            effect_period: 2.0,
            effect_magnitude: magnitude,
            ..Default::default()
        };
        let child = SongLuaOverlayState {
            x: 20.0,
            effect_mode: EffectMode::Bob,
            effect_clock: EffectClock::Time,
            effect_period: 2.0,
            effect_magnitude: [4.0, 0.0, 0.0],
            ..Default::default()
        };
        let static_state = SongLuaOverlayState {
            x: 400.0,
            ..Default::default()
        };
        let overlays: Vec<SongLuaOverlayActor> = [parent, child, static_state]
            .into_iter()
            .enumerate()
            .map(|(index, initial_state)| SongLuaOverlayActor {
                kind: if index == 0 {
                    SongLuaOverlayKind::ActorFrame
                } else {
                    SongLuaOverlayKind::Quad
                },
                name: None,
                parent_index: (index == 1).then_some(0),
                initial_state,
                message_commands: vec![],
            })
            .collect();
        let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
        assert!(order.dynamic_local_indices.is_empty());
        assert_eq!(order.effect_composed_indices.as_ref(), &[0, 1]);
        let (mut local, mut composed) =
            song_lua_overlay_initial_state_sets(&overlays, 854.0, 480.0);
        let mut messages = vec![];
        let capacity = (local.capacity(), composed.capacity());
        for (seconds, expected) in [0.5, 1.0, 1.5, 2.0, 0.5]
            .into_iter()
            .zip(poses.into_iter().chain([poses[0]]))
        {
            song_lua_overlay_state_sets_active_into(
                seconds,
                &overlays,
                &[],
                &[],
                &[],
                854.0,
                480.0,
                &mut order,
                &mut messages,
                &mut local,
                &mut composed,
                [seconds, 123.0],
            );
            assert_eq!(local, [parent, child, static_state]);
            for (actual, expected) in [composed[1].x, composed[1].y].into_iter().zip(expected) {
                assert!(
                    (actual - expected).abs() < 0.0001,
                    "{mode:?} at {seconds}: {actual} != {expected}"
                );
            }
            assert_eq!(composed[0].effect_mode, EffectMode::None);
            assert_eq!(composed[1].effect_mode, EffectMode::None);
            assert_eq!(composed[2], static_state);
            assert_eq!((local.capacity(), composed.capacity()), capacity);
        }
    }
}

#[test]
fn parent_color_advances_without_local_writes() {
    use deadlib_present::anim::{EffectClock, EffectMode};
    for mode in [
        EffectMode::None,
        EffectMode::DiffuseBlink,
        EffectMode::DiffuseShift,
        EffectMode::DiffuseRamp,
        EffectMode::GlowBlink,
        EffectMode::GlowShift,
        EffectMode::GlowRamp,
    ] {
        let parent = SongLuaOverlayState {
            diffuse: [0.2, 0.4, 0.6, 0.8],
            glow: [0.3, 0.1, 0.2, 0.25],
            effect_mode: mode,
            rainbow: mode == EffectMode::None,
            effect_clock: EffectClock::Beat,
            effect_period: 2.0,
            effect_color1: [0.9, 0.2, 0.6, 0.35],
            effect_color2: [0.1, 0.8, 0.3, 0.9],
            ..Default::default()
        };
        let child = SongLuaOverlayState {
            diffuse: [0.8, 0.5, 0.3, 0.75],
            glow: [0.2, 0.1, 0.5, 0.3],
            ..Default::default()
        };
        let overlays: Vec<SongLuaOverlayActor> = [parent, child, SongLuaOverlayState::default()]
            .into_iter()
            .enumerate()
            .map(|(index, initial_state)| SongLuaOverlayActor {
                kind: if index == 0 {
                    SongLuaOverlayKind::ActorFrame
                } else {
                    SongLuaOverlayKind::Quad
                },
                name: None,
                parent_index: (index == 1).then_some(0),
                initial_state,
                message_commands: vec![],
            })
            .collect();
        let mut order = song_lua_overlay_order_cache_from(&overlays, &[]);
        assert!(order.dynamic_local_indices.is_empty());
        assert_eq!(order.effect_composed_indices.as_ref(), &[0, 1]);
        let (mut local, mut composed) =
            song_lua_overlay_initial_state_sets(&overlays, 854.0, 480.0);
        let initial = composed[1];
        let capacity = (local.capacity(), composed.capacity());
        let mut messages = vec![];
        for beat in [0.75, 1.25, 1.75, 2.0, 0.75] {
            song_lua_overlay_state_sets_active_into(
                10.0,
                &overlays,
                &[],
                &[],
                &[],
                854.0,
                480.0,
                &mut order,
                &mut messages,
                &mut local,
                &mut composed,
                [10.0, beat],
            );
            let mut expected = Vec::new();
            song_lua_overlay_states_from_local_all_into(
                &overlays,
                &local,
                854.0,
                480.0,
                &mut expected,
                [10.0, beat],
            );
            assert_eq!(composed, expected, "{mode:?} at beat {beat}");
            if beat == 1.25 {
                assert_ne!(composed[1], initial, "{mode:?}");
            }
            assert_eq!(local[0], parent);
            assert_eq!(local[1], child);
            assert_eq!(composed[2], SongLuaOverlayState::default());
            assert_eq!((local.capacity(), composed.capacity()), capacity);
        }
    }
}

#[test]
fn song_lua_live_aft_bindings_refresh_same_count_root_background_and_foreground() {
    let actor = |kind, parent_index| SongLuaOverlayActor {
        kind, parent_index, initial_state: SongLuaOverlayState::default(),
        name: None, message_commands: Vec::new(),
    };
    let overlays = vec![
        actor(SongLuaOverlayKind::ActorFrameTexture { capture_name: "a".into(), capture_size: None,
            alpha_buffer: true, depth_buffer: false, float_buffer: false }, None),
        actor(SongLuaOverlayKind::ActorFrameTexture { capture_name: "b".into(), capture_size: Some([64.;2]),
            alpha_buffer: true, depth_buffer: false, float_buffer: false }, None),
        actor(SongLuaOverlayKind::ActorMultiVertex { vertices: Arc::from([]), texture_path: None,
            texture_key: None, capture_name: None }, None),
    ];
    let make_layer = || deadsync_gameplay::SongLuaVisualLayerRuntime {
        start_second: 0., screen_width: 640., screen_height: 480., overlays: overlays.clone(),
        foreground_beats: None,
        overlay_eases: Vec::new(), overlay_ease_ranges: Vec::new(), overlay_events: Vec::new(),
        song_foreground: SongLuaCapturedActor::default(), song_foreground_events: Vec::new(),
    };
    let mut visual = SongLuaRuntimeVisuals {
        overlays: overlays.clone(), screen_overlay_index: None, overlay_eases: Vec::new(),
        foreground_beats: None,
        overlay_ease_ranges: Vec::new(), overlay_events: Vec::new(),
        background_visual_layers: vec![make_layer()], foreground_visual_layers: vec![make_layer()],
        player_actors: std::array::from_fn(|_| SongLuaCapturedActor::default()),
        player_events: Default::default(), player_judgment_events: Default::default(), player_combo_events: Default::default(),
        song_foreground: SongLuaCapturedActor::default(), song_foreground_events: Vec::new(),
        hidden_players: [false;MAX_PLAYERS], screen_layers: std::array::from_fn(|_| SongLuaCapturedActor::default()),
        screen_layer_events: Default::default(), note_hides: Default::default(), column_offsets: Default::default(),
        column_splines: Default::default(), screen_width: 640., screen_height: 480.,
    };
    let mut scratch = FrameScratch {
        dynamic_scene: true,
        song_lua_overlay_order: song_lua_overlay_order_cache_from(&overlays, &[]),
        song_lua_proxy_request_index: SongLuaProxyRequestIndex::new(&overlays),
        song_lua_background_visual_layer_orders: vec![song_lua_overlay_order_cache_from(&overlays, &[])],
        song_lua_background_overlay_topology_indices: vec![SongLuaOverlayTopologyIndex::new(&overlays)],
        song_lua_foreground_visual_layer_orders: vec![song_lua_overlay_order_cache_from(&overlays, &[])],
        song_lua_foreground_proxy_request_indices: vec![SongLuaProxyRequestIndex::new(&overlays)],
        song_lua_aft_capture_scratch: SongLuaAftCaptureScratch::new(&overlays, &SongLuaOverlayTopologyIndex::new(&overlays)),
        ..Default::default()
    };
    let handles = [scratch.song_lua_proxy_request_index.topology.aft_texture_handles.clone(),
        scratch.song_lua_background_overlay_topology_indices[0].aft_texture_handles.clone(),
        scratch.song_lua_foreground_proxy_request_indices[0].topology.aft_texture_handles.clone()];
    let history: Arc<[SongLuaDrawFrame]> = Arc::from([SongLuaDrawFrame {
        second: 0., immediate: true, owners: vec![2], owner_ends: vec![0], ops: Default::default(),
    }]);
    scratch.song_lua_aft_capture_scratch.manual = SongLuaManualScratch::with_frames(&overlays, history.clone());
    scratch.song_lua_aft_capture_scratch.manual.immediate_cursor = 1;
    scratch.song_lua_aft_capture_scratch.active_bank = 1;
    let bank = &mut scratch.song_lua_aft_capture_scratch.slots[0].as_mut().unwrap()[0];
    let retained = bank.refill([0.;2], |actors| actors.push(Actor::Frame {
        align: [0.;2], offset: [0.;2], size: [SizeSpec::Px(8.);2],
        children: Vec::new(), background: None, z: 0,
    })).unwrap();
    let bank_stats = bank.stats();
    for (allocated, sample, target) in [(false, Some("a"), None), (true, Some("a"), Some(0)),
        (true, Some("b"), Some(1)), (true, None, None)] {
        for layer in [&mut visual.overlays, &mut visual.background_visual_layers[0].overlays,
            &mut visual.foreground_visual_layers[0].overlays] {
            let SongLuaOverlayKind::ActorFrameTexture { capture_size, .. } = &mut layer[0].kind else { unreachable!() };
            *capture_size = allocated.then_some([32.;2]);
            let SongLuaOverlayKind::ActorMultiVertex { capture_name, .. } = &mut layer[2].kind else { unreachable!() };
            *capture_name = sample.map(str::to_owned);
        }
        scratch.refresh_live_wrappers(&visual);
        for (topology, expected_handles) in [(&scratch.song_lua_proxy_request_index.topology, &handles[0]),
            (&scratch.song_lua_background_overlay_topology_indices[0], &handles[1]),
            (&scratch.song_lua_foreground_proxy_request_indices[0].topology, &handles[2])] {
            assert_eq!(topology.aft_sprite_targets[2].get(), target);
            assert_eq!(topology.texture_handle(2), target.map(|i| expected_handles[i]));
            assert_eq!(&topology.aft_texture_handles, expected_handles);
            assert_eq!(topology.aft_sprite_indices.as_ref(), if sample.is_some() { &[2][..] } else { &[][..] });
        }
        let topology = &mut scratch.song_lua_proxy_request_index.topology;
        let pointers = (topology.aft_sprite_targets.as_ptr(), topology.aft_sprite_indices.as_ptr(),
            topology.aft_texture_dependencies.as_ptr());
        assert!(!topology.refresh_texture_bindings(&visual.overlays), "unchanged dependencies retain the target map");
        assert_eq!(pointers, (topology.aft_sprite_targets.as_ptr(), topology.aft_sprite_indices.as_ptr(),
            topology.aft_texture_dependencies.as_ptr()));
        assert_eq!(scratch.song_lua_aft_capture_scratch.active_bank, 1);
        assert_eq!(scratch.song_lua_aft_capture_scratch.slots[0].as_ref().unwrap()[0].stats(), bank_stats);
        assert!(Arc::ptr_eq(&scratch.song_lua_aft_capture_scratch.manual.frames, &history));
        assert_eq!(scratch.song_lua_aft_capture_scratch.manual.immediate_cursor, 1);
        assert_eq!(visual.overlays.len(), overlays.len());
    }
    drop(retained);
}
