// Full gameplay composition checks for the installed native presentation.

const NATIVE_GAMEPLAY_SIMFILE: &str = "\
#TITLE:Native gameplay composition;\n#BPMS:0=120;\n\
#NOTEDATA:;\n#STEPSTYPE:dance-single;\n#DIFFICULTY:Hard;\n#METER:8;\n#NOTES:\n\
1000\n0100\n0010\n0001\n,\n\
2000\n0100\n0010\n0001\n,\n\
3000\n0100\n0010\n0001\n,\n\
1000\n0100\n0010\n0001\n;\n";

fn gameplay_identity_fixture(reverse: bool, scripted: bool) -> MountedStageFixture {
    let source = if scripted {
        format!("#FGCHANGES:0=default.lua=1=0=0=1;\n{NATIVE_GAMEPLAY_SIMFILE}")
    } else {
        NATIVE_GAMEPLAY_SIMFILE.to_owned()
    };
    let path = write_fixture("native-gameplay-composition", &source);
    if scripted {
        fs::write(path.parent().unwrap().join("default.lua"),
            "return Def.ActorFrame{OnCommand=function(self) self:sleep(30) end,Def.Quad{Name='ForegroundMarker',InitCommand=function(self) self:xy(320,240):zoomto(24,24):diffuse(1,1,1,0.5) end}}").unwrap();
    }
    let profiles = std::array::from_fn(|side| {
        let mut profile = profile_data::Profile {
            display_name: format!("NAMED PLAYER {}", side + 1),
            noteskin: profile_data::NoteSkin::new("default"),
            scroll_speed: ScrollSpeedSetting::XMod(2.0),
            ..Default::default()
        };
        if reverse {
            profile.set_scroll_option(profile_data::ScrollOption::Reverse);
        }
        profile
    });
    let session = profile::get_session_snapshot();
    let mut state = build_mounted_test_state(
        &path,
        GameplayViewport::new(640.0, 480.0),
        GameplaySession {
            player_side: if session.player_side == profile_data::PlayerSide::P2 {
                deadsync_gameplay::GameplayInputPlayerSide::P2
            } else {
                deadsync_gameplay::GameplayInputPlayerSide::P1
            },
            play_style: if session.play_style.is_versus() {
                deadsync_gameplay::GameplayInputPlayStyle::Versus
            } else {
                deadsync_gameplay::GameplayInputPlayStyle::Single
            },
            joined_sides: [
                session.side_joined(profile_data::PlayerSide::P1),
                session.side_joined(profile_data::PlayerSide::P2),
            ],
            ..Default::default()
        },
        profiles,
        crate::theme_registry::mount(deadsync_config::theme::ThemeFlag::StepMania395).gameplay,
    );
    assert_eq!(state.song_frame().uses_song_lua_compositor(), scripted);
    if scripted {
        assert!(state.mods.song_lua_compile_succeeded);
        let visuals = state.song_lua_visuals();
        assert!(
            visuals
                .overlays
                .iter()
                .chain(
                    visuals
                        .foreground_visual_layers
                        .iter()
                        .flat_map(|layer| &layer.overlays)
                )
                .any(|actor| actor.name.as_deref() == Some("ForegroundMarker")),
            "the fixture must contain its compiled song-foreground marker"
        );
    }
    set_mounted_fixture_time(&mut state.stage, 2.5);
    for player in 0..state.num_players() {
        add_sprite_core_feedback(&mut state, player, 0, 42);
    }
    state
}

fn compose_native_fixture_frame<T: TextureContext + ?Sized>(
    state: &mut MountedStageFixture,
    assets: &RenderAssets,
    metrics: &space::Metrics,
    actors: &mut Vec<Actor>,
    text: &mut compose::TextLayoutCache,
    scratch: &mut compose::ComposeScratch,
    hud_motion: deadsync_theme::views::GameplayHudMotion,
    textures: &T,
) -> deadlib_render_core::RenderFrame {
    actors.clear();
    let segments = crate::gameplay_runtime::push_actors(
        actors,
        state,
        assets,
        deadsync_assets::gameplay_presentation::GameplayRenderView {
            hud_motion,
            ..Default::default()
        },
        123.0,
        (),
    );
    compose::build_passes(
        segments.segments(state.song_frame(), actors),
        state.render_targets(),
        [0.0, 0.0, 0.0, 1.0],
        metrics,
        assets.fonts(),
        10.0,
        text,
        scratch,
        textures,
        Some(state.actor_resources()),
    )
}

#[test]
fn playback_reuses_full_player_hud_buffers_and_renders_every_draw() {
    use deadsync_core::input::MAX_COLS;
    use deadsync_song_lua::playback::{FrameOptions, compose_frame};

    // Exercise the producer limits independently of playback's reservation.
    // The full error bar includes four labels. Counters share the underlay with
    // the mini indicator and the regular and overlapping crossover countdowns.
    const ERROR_BAR: usize = 86;
    const COUNTERS_AND_MINI: usize = deadsync_notefield::COUNTER_TEXT_SLOTS_PER_PLAYER as usize + 1;
    const COUNTDOWNS: usize = deadsync_notefield::COLUMN_COUNTDOWN_SLOTS_PER_PLAYER as usize;
    const UNDERLAY: usize = ERROR_BAR + COUNTERS_AND_MINI + COUNTDOWNS;
    const COMBO: usize = 6 + 2; // Both milestones, label and number.
    const JUDGMENT: usize = 2 + 2 * MAX_COLS; // Split tap, held misses and hold results.
    const TOTAL: usize = UNDERLAY + COMBO + JUDGMENT;
    const KEYS: [[&str; 3]; 2] = [
        ["p1-underlay", "p1-combo", "p1-judgment"],
        ["p2-underlay", "p2-combo", "p2-judgment"],
    ];

    fn fill_hud(player: usize, draws: &mut Vec<FlatDraw>) -> deadsync_notefield::BuiltNotefield {
        draws.clear();
        assert!(
            draws.capacity() >= TOTAL,
            "player {player} needs {TOTAL} HUD draws"
        );
        let center = [160.0 + 320.0 * player as f32, 240.0];
        for (key, count) in KEYS[player].into_iter().zip([UNDERLAY, COMBO, JUDGMENT]) {
            let marker = FlatDraw::Sprite(FlatSprite {
                source: SpriteSource::static_texture(key),
                center,
                size: [8.0; 2],
                tint: [1.0; 4],
                world_z: 0.0,
                vertex_color_encoding: Default::default(),
                glow: [0.0; 4],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                flip_x: false,
                flip_y: false,
                fade: [0.0; 4],
                blend: deadlib_render_core::BlendMode::Alpha,
                rot_x_deg: 0.0,
                rot_y_deg: 0.0,
                rot_z_deg: 0.0,
                z: 0,
            });
            draws.resize(draws.len() + count, marker);
        }
        let mut result = deadsync_notefield::BuiltNotefield::empty(center[0]);
        result.hud_parts.underlay_draws = UNDERLAY;
        result.hud_parts.combo_draws = COMBO;
        result
    }

    fn check_frame(frame: &deadlib_render_core::RenderFrame, song: &FrameScratch, scripted: bool) {
        for (player, keys) in KEYS.iter().enumerate() {
            assert_eq!(song.direct_player_underlay_draws(player).len(), UNDERLAY);
            assert_eq!(song.direct_player_hud(player).1.len(), COMBO + JUDGMENT);
            for (key, count) in keys.iter().zip([UNDERLAY, COMBO, JUDGMENT]) {
                let handle = FIXTURE_TEXTURES.texture_handle(key);
                let mut rendered = 0;
                for op in &frame.ops {
                    if let DrawOp::Sprite(run) = op
                        && run.texture_handle == handle
                    {
                        rendered += run.instance_count as usize;
                        if scripted && player == 0 && *key != keys[0] {
                            assert_eq!(
                                frame.sprite_instances[run.instance_start as usize].tint[0],
                                0.5
                            );
                        }
                    }
                }
                assert_eq!(rendered, count, "{key}, scripted={scripted}");
            }
        }
    }

    with_session(
        profile_data::PlayStyle::Versus,
        profile_data::PlayerSide::P1,
        true,
        true,
        || {
            let metrics = space::Metrics::centered(640.0, 480.0);
            space::set_current_metrics(metrics);
            space::set_current_window_px(640, 480);
            let assets = fixture_assets();
            let mut actors = Vec::new();
            let mut text = compose::TextLayoutCache::default();
            let mut scratch = compose::ComposeScratch::default();
            for scripted in [false, true] {
                let mut state = gameplay_identity_fixture(false, scripted);
                if scripted {
                    // Rotation selects the transformed path. Tint distinguishes its output.
                    let player = &mut state.mods.song_lua_visuals.player_actors[0].initial_state;
                    player.rot_z_deg = 5.0;
                    player.diffuse[0] = 0.5;
                }
                let view = FrameOptions {
                    uptime_seconds: 123.0,
                    play_style: state.setup.session.play_style,
                    player_side: state.setup.session.player_side,
                    notefield: Default::default(),
                    hide_song_bg: [true; MAX_PLAYERS],
                    hide_gameplay_hud: false,
                    keep_notefield_hud: false,
                    apply_attacks: true,
                    show_song_visuals: true,
                };
                let mut song = FrameScratch::new(&state.gameplay);
                let storage = |song: &FrameScratch| {
                    [0, 1].map(|player| {
                        (
                            song.direct_player_underlay_draws(player).as_ptr(),
                            song.direct_player_hud(player).1.as_ptr(),
                        )
                    })
                };
                let initial = storage(&song);
                for _ in 0..2 {
                    actors.clear();
                    let segments = compose_frame(
                        &mut actors,
                        &state.gameplay,
                        &state.song_media,
                        &mut song,
                        &assets,
                        view,
                        |_, _, _| {},
                        |field, _, _, _, _, draws| fill_hud(field.player, draws),
                    );
                    assert_eq!(storage(&song), initial, "scripted={scripted}");
                    let frame = compose::build_passes(
                        segments.segments(&song, &actors),
                        song.render_targets(),
                        [0.0; 4],
                        &metrics,
                        assets.fonts(),
                        10.0,
                        &mut text,
                        &mut scratch,
                        &FIXTURE_TEXTURES,
                        Some(state.actor_resources()),
                    );
                    check_frame(&frame, &song, scripted);
                }
            }
        },
    );
}

#[test]
fn native_gameplay_hud_controls_footer_and_layering() {
    std::thread::Builder::new()
        .name("native-gameplay-footer".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            with_session(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P1,
                true,
                false,
                || {
                    let metrics = space::Metrics::centered(640.0, 480.0);
                    space::set_current_metrics(metrics);
                    space::set_current_window_px(640, 480);
                    for scripted in [false, true] {
                        let mut state = gameplay_identity_fixture(false, scripted);
                        let assets = fixture_assets();
                        let mut actors = Vec::new();
                        let mut text = compose::TextLayoutCache::default();
                        let mut scratch = compose::ComposeScratch::default();
                        let mut native_frame = compose_native_fixture_frame(
                            &mut state,
                            &assets,
                            &metrics,
                            &mut actors,
                            &mut text,
                            &mut scratch,
                            Default::default(),
                            &FIXTURE_TEXTURES,
                        );
                        assert!(
                            has_native_profile_label(&actors, "NAMED PLAYER 1", 0),
                            "the mounted gameplay must use its native system-credit profile label"
                        );
                        let score_texture = FIXTURE_TEXTURES.texture_handle("stepmania-395/gameplay-score-frame");
                        let score_draw = native_frame.ops.iter().position(|op| matches!(op,
                            DrawOp::Sprite(run) if run.texture_handle == score_texture
                        )).expect("the mounted score frame draws");
                        let mut note_textures = std::collections::HashSet::new();
                        for skin in state.noteskin_assets.noteskin.iter().flatten() {
                            skin.for_each_slot(|slot| {
                                note_textures.insert(FIXTURE_TEXTURES.texture_handle(slot.texture_key()));
                            });
                        }
                        let last_note_draw = native_frame.ops.iter().rposition(|op|
                            matches!(op, DrawOp::Sprite(run) if note_textures.contains(&run.texture_handle))
                        ).expect("the prepared noteskin draws");
                        assert!(score_draw > last_note_draw, "HUD must follow player fields, scripted={scripted}");
                        if scripted {
                            let marker_draw = foreground_marker_draw(&native_frame);
                            assert!(marker_draw > score_draw, "song foreground must follow the HUD");
                            scratch.recycle_frame(&mut native_frame);
                            let entry_frame = compose_native_fixture_frame(
                                &mut state, &assets, &metrics, &mut actors, &mut text, &mut scratch,
                                deadsync_theme::views::GameplayHudMotion::Entering {
                                    elapsed_seconds: 0.1,
                                },
                                &FIXTURE_TEXTURES,
                            );
                            let marker_draw = foreground_marker_draw(&entry_frame);
                            let wipe_texture = FIXTURE_TEXTURES.texture_handle("stepmania-395/gameplay-in-right");
                            let wipe_draw = entry_frame.ops.iter().position(|op| matches!(op,
                                DrawOp::Sprite(run) if run.texture_handle == wipe_texture
                            )).expect("the gameplay entry wipe draws");
                            assert!(wipe_draw > marker_draw, "entry transition must cover song foreground");
                        }
                    }
                },
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

fn has_native_profile_label(actors: &[Actor], expected: &str, side: usize) -> bool {
    actors.iter().any(|actor| match actor {
        Actor::Text { content, font: "stepmania-395/credits", offset, .. } => {
            content.as_str() == expected
                && *offset == [if side == 0 { 120.0 } else { 520.0 }, 474.0]
        }
        Actor::RetainedFrame { frame, .. } => has_native_profile_label(frame.children(), expected, side),
        _ => false,
    })
}

fn foreground_marker_draw(frame: &deadlib_render_core::RenderFrame) -> usize {
    // Song artwork follows the original renderer's 8-bit vertex-color encoding.
    let marker_color =
        |rgba: [f32; 4]| rgba[..3] == [1.0; 3] && (rgba[3] - 0.5).abs() <= 1.0 / 255.0;
    frame
        .ops
        .iter()
        .position(|op| match op {
            DrawOp::Sprite(run) => frame.sprite_instances
                [run.instance_start as usize..(run.instance_start + run.instance_count) as usize]
                .iter()
                .any(|instance| marker_color(instance.tint)),
            DrawOp::Mesh(run) => frame.mesh_vertices
                [run.vertex_start as usize..(run.vertex_start + run.vertex_count) as usize]
                .iter()
                .any(|vertex| marker_color(vertex.color)),
            DrawOp::TexturedMesh(run) => {
                let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
                frame.tmesh_instances[run.instance_start as usize
                    ..(run.instance_start + run.instance_count) as usize]
                    .iter()
                    .any(|instance| {
                        vertices.iter().any(|vertex| {
                            marker_color(std::array::from_fn::<_, 4, _>(|channel| {
                                vertex.color[channel] * instance.tint[channel]
                            }))
                        })
                    })
            }
        })
        .expect("the song foreground marker must actually render")
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "requires a graphics device; captures the complete native gameplay composition"]
fn native_gameplay_composition_captures() {
    std::thread::Builder::new()
        .name("native-gameplay-capture".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            use deadsync_theme::ThemeResources;
            let pacing_count = std::env::var("DEADSYNC_NATIVE_GAMEPLAY_PACING_FRAMES")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let raw_output =
                std::env::var_os("DEADSYNC_NATIVE_GAMEPLAY_CAPTURE_DIR").map(PathBuf::from);
            crate::tests::init_paths();
            let events = deadlib_window::event_loop::EventLoop::builder()
                .with_any_thread(true)
                .build()
                .unwrap();
            let window = Arc::new(
                events
                    .create_window(
                        deadlib_window::window::Window::default_attributes()
                            .with_visible(pacing_count != 0)
                            .with_inner_size(deadlib_window::dpi::PhysicalSize::new(640, 480)),
                    )
                    .unwrap(),
            );
            let metrics = space::Metrics::centered(640.0, 480.0);
            let mut backend = deadlib_render::create_backend(
                deadlib_render_core::BackendType::preferred_vulkan(),
                window,
                metrics.projection(),
                false,
                deadlib_render_core::PresentModePolicy::Immediate,
                false,
                true,
            )
            .unwrap();
            let mut assets = RenderAssets::new();
            load_gpu_capture_assets(&mut assets, &mut backend).unwrap();
            deadsync_assets::load_initial_assets(
                &mut assets,
                &mut backend,
                deadsync_theme_stepmania_395::StepManiaTheme::asset_manifest(),
            )
            .unwrap();
            let output = raw_output.clone().unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/native-395-gameplay-captures")
            });
            fs::create_dir_all(&output).unwrap();
            let mut playback_frames = Vec::new();
            for (name, style, side, joined, reverse, scripted) in [
                (
                    "single-p1",
                    profile_data::PlayStyle::Single,
                    profile_data::PlayerSide::P1,
                    [true, false],
                    false,
                    false,
                ),
                (
                    "single-p2",
                    profile_data::PlayStyle::Single,
                    profile_data::PlayerSide::P2,
                    [false, true],
                    false,
                    false,
                ),
                (
                    "reverse-p1",
                    profile_data::PlayStyle::Single,
                    profile_data::PlayerSide::P1,
                    [true, false],
                    true,
                    false,
                ),
                (
                    "versus",
                    profile_data::PlayStyle::Versus,
                    profile_data::PlayerSide::P1,
                    [true, true],
                    false,
                    false,
                ),
                (
                    "scripted-versus",
                    profile_data::PlayStyle::Versus,
                    profile_data::PlayerSide::P1,
                    [true, true],
                    false,
                    true,
                ),
            ] {
                with_session(style, side, joined[0], joined[1], || {
                    space::set_current_metrics(metrics);
                    space::set_current_window_px(640, 480);
                    space::set_overscan(0, 0, 0, 0);
                    let mut state = gameplay_identity_fixture(reverse, scripted);
                    prewarm_gpu_noteskins(&state, &mut assets, &mut backend).unwrap();
                    let mut actors = Vec::new();
                    let mut text = compose::TextLayoutCache::default();
                    let mut scratch = compose::ComposeScratch::default();
                    let mut frame = compose_native_fixture_frame(
                        &mut state,
                        &assets,
                        &metrics,
                        &mut actors,
                        &mut text,
                        &mut scratch,
                        Default::default(),
                        assets.texture_context(),
                    );
                    for (side, joined) in joined.into_iter().enumerate() {
                        if joined {
                            assert!(
                                has_native_profile_label(
                                    &actors,
                                    &format!("NAMED PLAYER {}", side + 1),
                                    side
                                ),
                                "{name} must use its physical player's native credit label"
                            );
                        }
                    }
                    backend.request_screenshot();
                    backend.draw(&frame, assets.textures(), false).unwrap();
                    let mut image = backend.capture_frame().unwrap();
                    deadsync_assets::screenshot::set_opaque_alpha(&mut image);
                    deadlib_image_io::save_png(&output.join(format!("{name}.png")), &image)
                        .unwrap();
                    if raw_output.is_some() {
                        fs::write(output.join(format!("{name}.rgba")), image.as_raw()).unwrap();
                    }
                    assert!(!frame.ops.is_empty());
                    let mut note_textures = std::collections::HashSet::new();
                    for skin in state.noteskin_assets.noteskin.iter().flatten() {
                        skin.for_each_slot(|slot| {
                            note_textures.insert(
                                assets.texture_context().texture_handle(slot.texture_key()),
                            );
                        });
                    }
                    let note_sprites: usize = frame
                        .ops
                        .iter()
                        .filter_map(|op| match op {
                            DrawOp::Sprite(run) if note_textures.contains(&run.texture_handle) => {
                                Some(run.instance_count as usize)
                            }
                            _ => None,
                        })
                        .sum();
                    assert!(
                        note_sprites >= 8 * state.num_players(),
                        "{name} must contain resident note/receptor sprites, found {note_sprites}"
                    );
                    scratch.recycle_frame(&mut frame);
                    if pacing_count != 0 && scripted {
                        // Precompose a changing sequence from the actual
                        // gameplay stage (including rendered Lua and noteskin
                        // assets), then isolate GPU submission/presentation
                        // from simulated song-clock updates during timing.
                        for i in 0..64 {
                            set_mounted_fixture_time(
                                &mut state.stage,
                                2.5 + i as f32 * (4.5 / 64.0),
                            );
                            playback_frames.push(compose_native_fixture_frame(
                                &mut state,
                                &assets,
                                &metrics,
                                &mut actors,
                                &mut text,
                                &mut scratch,
                                Default::default(),
                                assets.texture_context(),
                            ));
                        }
                    }
                });
            }
            if pacing_count != 0 {
                native_gameplay_trace_pacing(
                    events,
                    backend,
                    assets,
                    playback_frames,
                    pacing_count,
                    &output,
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[cfg(target_os = "windows")]
fn native_gameplay_trace_pacing(
    events: deadlib_window::event_loop::EventLoop,
    mut backend: deadlib_render::Backend,
    assets: RenderAssets,
    frames: Vec<deadlib_render_core::RenderFrame>,
    count: usize,
    output: &std::path::Path,
) {
    use deadlib_window::{
        application::ApplicationHandler,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, ControlFlow},
        window::WindowId,
    };
    use std::time::Instant;
    const WARMUP: usize = 128;
    assert_eq!(frames.len(), 64);
    let vsync = std::env::var_os("DEADSYNC_NATIVE_GAMEPLAY_VSYNC").is_some();
    backend.set_present_config(vsync, deadlib_render_core::PresentModePolicy::Mailbox);
    struct Playback {
        backend: deadlib_render::Backend,
        assets: RenderAssets,
        frames: Vec<deadlib_render_core::RenderFrame>,
        count: usize,
        frame: usize,
        previous: Option<Instant>,
        intervals: Vec<u64>,
        draws: Vec<u64>,
        vertices: u64,
        output: PathBuf,
        ran: bool,
    }
    fn report(label: &str, values: &mut [u64]) {
        values.sort_unstable();
        let percentile = |n: usize| values[(values.len() * n).div_ceil(1000) - 1];
        println!(
            "gameplay-pacing {label} p50={} p95={} p99={} p999={} max={} over_4ms={} over_8ms={}",
            percentile(500),
            percentile(950),
            percentile(990),
            percentile(999),
            values[values.len() - 1],
            values.iter().filter(|&&v| v > 4_167_000).count(),
            values.iter().filter(|&&v| v > 8_334_000).count()
        );
    }
    impl ApplicationHandler for Playback {
        fn resumed(&mut self, events: &ActiveEventLoop) {
            events.set_control_flow(ControlFlow::Poll);
        }
        fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
            if matches!(event, WindowEvent::CloseRequested) {
                events.exit();
            }
        }
        fn about_to_wait(&mut self, events: &ActiveEventLoop) {
            let start = Instant::now();
            let interval = self
                .previous
                .replace(start)
                .map_or(0, |last| start.duration_since(last).as_nanos() as u64);
            let index = self.frame % self.frames.len();
            let stats = self
                .backend
                .draw(&self.frames[index], self.assets.textures(), false)
                .unwrap();
            let draw = start.elapsed().as_nanos() as u64;
            assert_ne!(
                stats.present_stats.submitted_present_id, 0,
                "attempted gameplay frame did not submit"
            );
            self.frame += 1;
            if self.frame <= WARMUP {
                return;
            }
            self.intervals.push(interval);
            self.draws.push(draw);
            self.vertices += u64::from(stats.vertices);
            if self.intervals.len() < self.count {
                return;
            }
            self.backend.request_screenshot();
            self.backend
                .draw(&self.frames[index], self.assets.textures(), false)
                .unwrap();
            let image = self.backend.capture_frame().unwrap();
            fs::write(self.output.join("gameplay-pacing.rgba"), image.as_raw()).unwrap();
            let hash = image.as_raw().iter().fold(0xcbf29ce484222325u64, |h, &b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
            println!(
                "gameplay-pacing samples={} vertices={} pixels={hash:016x}",
                self.count, self.vertices
            );
            report("interval_ns", &mut self.intervals);
            report("draw_ns", &mut self.draws);
            self.backend.wait_for_idle();
            self.ran = true;
            events.exit();
        }
    }
    let mut app = Playback {
        backend,
        assets,
        frames,
        count,
        frame: 0,
        previous: None,
        intervals: Vec::with_capacity(count),
        draws: Vec::with_capacity(count),
        vertices: 0,
        output: output.to_path_buf(),
        ran: false,
    };
    events.run_app(&mut app).unwrap();
    assert!(app.ran);
    assert_eq!(app.frame, WARMUP + count);
}
