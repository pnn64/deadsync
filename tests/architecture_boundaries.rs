use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

// Git may check sources out with CRLF. Architecture contracts describe Rust
// ownership and calls, independently of the checkout's newline convention.
fn read_source(path: impl AsRef<Path>) -> std::io::Result<String> {
    // The isolated suite uses generated manifests. Check the real workspace
    // when evaluating dependency boundaries in either suite.
    let path = path.as_ref();
    let original = option_env!("DEADSYNC_REFERENCE_SOURCE").and_then(|root| {
        let relative = path.strip_prefix(env!("CARGO_MANIFEST_DIR")).ok()?;
        matches!(path.file_name()?.to_str()?, "Cargo.toml" | "Cargo.lock")
            .then(|| Path::new(root).join(relative))
    });
    fs::read_to_string(original.as_deref().unwrap_or(path))
        .map(|source| source.replace("\r\n", "\n"))
}

fn reference_dependencies(package: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/reference-tests/dependencies.toml");
    let source = read_source(path).unwrap();
    source
        .split_once(&format!("[{package}]\n"))
        .unwrap()
        .1
        .split("\n[")
        .next()
        .unwrap()
        .to_owned()
}

#[test]
fn main_workspace_resolves_no_registry_packages() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for line in lock.lines().filter(|line| line.starts_with("source = ")) {
        assert!(
            line.starts_with("source = \"git+https://github.com/pnn64/rssp?")
                || line.starts_with("source = \"git+https://github.com/pnn64/null-or-die?"),
            "unexpected external dependency in main workspace: {line}"
        );
    }
    let references = read_source(root.join("tools/reference-tests/Cargo.lock")).unwrap();
    assert!(references.contains("source = \"registry+"));
}

fn contains_rust(source: &str, expected: &str) -> bool {
    let compact = |text: &str| text.chars().filter(|ch| !ch.is_whitespace()).collect::<String>();
    compact(source).contains(&compact(expected))
}

#[test]
fn renderer_and_shell_cues_use_theme_resources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src");
    let graphics = production_source(&shell.join("graphics.rs"));
    let prewarm = production_source(&shell.join("gameplay_prewarm.rs"));
    assert!(!graphics.contains("deadsync_theme_simply_love"));
    assert!(!prewarm.contains("deadsync_theme"));
    assert!(graphics.contains("deadsync_assets::load_initial_assets(assets, &mut backend, manifest)"));
    assert!(prewarm.contains("textures::ensure_native_texture_for_key("));

    let graphics_app = production_source(&shell.join("app/graphics.rs"));
    let app = read_source(shell.join("app/mod.rs")).expect("application source should be readable");
    let app = app.split("\n#[cfg(test)]\nmod tests {").next().unwrap();
    let screenshot = production_source(&shell.join("app/screenshot.rs"));
    assert!(graphics_app.contains("ActiveTheme::asset_manifest()"));
    let registry = production_source(&root.join("src/theme_registry.rs"));
    assert!(graphics_app.contains("manifest.embedded_pngs = supplemental.embedded_pngs"));
    assert!(graphics_app.contains("supplemental.fonts"));
    assert!(registry.contains("let manifest = T::asset_manifest()"));
    assert!(registry.contains("sounds: T::SOUNDS"));
    assert!(contains_rust(app, "UiSfx::prepare(&mut audio, ActiveTheme::SOUNDS, theme_resources.sounds)"));
    assert!(app.contains("AudioRequest::PlayUiCue(UiCue::Confirm)"));
    assert!(screenshot.contains("UiCue::Screenshot"));
    for cue_file in [app, &screenshot] {
        assert!(!cue_file.contains("assets/sounds/"));
    }
}

#[test]
fn engine_initialization_receives_host_identity_and_log_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let vulkan = read_source(root.join("crates/deadlib-render-backend-vulkan/src/paced/context.rs"))
        .expect("Vulkan backend source");
    let render = production_source(&root.join("crates/deadlib-render/src/lib.rs"));
    let shell = production_source(&root.join("crates/deadsync-shell/src/graphics.rs"));
    assert!(vulkan.contains(".application_name(names.application_name)"));
    assert!(vulkan.contains(".engine_name(names.engine_name)"));
    assert!(render.contains("options.vulkan_instance_names"));
    assert!(shell.contains("create_backend_with_options("));
    assert!(shell.contains("application_name: c\"DeadSync\""));
    assert!(shell.contains("engine_name: c\"DeadSync Engine\""));
    assert!(!vulkan.contains("c\"DeadSync"));

    for path in [
        "crates/deadlib-render/src/metal.rs",
        "crates/deadlib-render-backend-metal/src/lib.rs",
    ] {
        let source = read_source(root.join(path)).expect("graphics backend source");
        assert!(!source.contains("set_label(\"DeadSync"));
        assert!(!source.contains("label: Some(\"deadsync"));
    }

    let logger = production_source(&root.join("crates/deadlib-platform/src/logging.rs"));
    let executable = production_source(&root.join("src/main.rs"));
    assert!(logger.contains("LOG_FILE_PATH.get_or_init(|| log_file_path)"));
    assert!(logger.contains("rotate_log_files(path, MAX_LOG_FILES)"));
    assert!(!logger.contains("\"deadsync.log\""));
    assert!(contains_rust(
        &executable,
        "logging::init(config::runtime_load::bootstrap_log_to_file(), dirs.log_path(),",
    ));
    assert!(contains_rust(
        &executable,
        "deadlib_audio_decode::init_probe_log_scope(|path, probe| { logging::with_file_context(path, probe); })",
    ));
}

#[test]
fn confirmed_song_and_course_launches_share_game_policy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let game = production_source(&root.join("crates/deadsync-gameplay/src/stage_launch.rs"));
    for contract in [
        "pub struct StageLaunch<T>",
        "pub enum StageLaunchRequest<T>",
        "pub enum StageLaunchPrompt",
        "pub fn advance(",
        "pub fn take_ready(",
    ] {
        assert!(game.contains(contract), "missing game launch contract {contract}");
    }
    assert!(!game.contains("deadsync_theme"));
    for (screen, prompt, request) in [
        ("select_music", "SongLaunchPrompt", "SongLaunchRequest"),
        ("select_course", "StageLaunchPrompt", "StageLaunchRequest"),
    ] {
        let theme = production_source(
            &root.join(format!("crates/deadsync-theme-simply-love/src/screens/{screen}.rs")),
        );
        assert!(theme.contains(&format!("launch_prompt: {prompt}")));
        assert!(theme.contains(&format!("{request}::Confirm(")));
        assert!(theme.contains(&format!("{request}::PlayerOptions")));
        for policy in [
            "OPTIONS_WINDOW_SECONDS",
            "SHOW_OPTIONS_MESSAGE_SECONDS",
            "OPTIONS_ENTRY_SECONDS",
            "ENTERING_OPTIONS_TOTAL_SECONDS",
            "gameplay_preload_due",
            "NavigateNoFade(Screen::Gameplay)",
            "NavigateNoFade(Screen::PlayerOptions)",
        ] {
            assert!(!theme.contains(policy), "{screen} owns launch policy {policy}");
        }
    }
    let shell = production_source(&root.join("crates/deadsync-shell/src/app/stage_start.rs"));
    assert!(shell.contains("stage_launch.advance(delta_time)"));
    assert!(shell.contains("Some(CurrentScreen::Gameplay)"));
    assert!(shell.contains("Some(CurrentScreen::PlayerOptions)"));
}

#[test]
fn course_startup_and_renewal_use_game_contracts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let plans = production_source(&root.join("crates/deadsync-chart/src/course.rs"));
    for contract in ["pub struct CourseSessionPlan", "pub struct CourseCyclePlan"] {
        assert!(plans.contains(contract), "missing game contract {contract}");
    }
    for presentation in [
        "CoursePresentationView",
        "SelectedCourseView",
        "pub name:",
        "pub banner_path:",
        "song_stub",
        "course_stepchart_label",
    ] {
        assert!(
            !plans.contains(presentation),
            "game course plans must not carry theme presentation: {presentation}"
        );
    }

    let views = production_source(&root.join("crates/deadsync-theme/src/views.rs"));
    for compatibility in [
        "pub struct CoursePresentationView",
        "pub struct SelectedCourseView",
        "pub fn into_parts(self) -> (CourseSessionPlan, CoursePresentationView)",
        "pub fn from_parts(plan: CourseSessionPlan, presentation: CoursePresentationView)",
    ] {
        assert!(
            contains_rust(&views, compatibility),
            "course presentation must preserve the consuming adapter: {compatibility}"
        );
    }
    let course = production_source(&root.join("crates/deadsync-shell/src/course.rs"));
    for contract in [
        "start: PreparedCourseStart",
        "pub song: Arc<SongData>",
        "pub run: CourseRun",
        "pub endless_source: Option<Arc<EndlessCourseSource>>",
        "CourseRun::prepare(start.plan, chart_type, load)",
        "course.run.append_endless_cycle(source.next_cycle(),",
        "course_summary_stage(&course.run, &course.stage_summaries, &course.song)",
    ] {
        assert!(
            contains_rust(&course, contract),
            "shell course composition is missing {contract}"
        );
    }
    for forbidden in [
        "SelectedCoursePlan",
        "SelectedCourseView",
        "CoursePresentationView",
        "fn course_stage_runtime_from_plan(",
        "fn add_course_stage_totals_with_loader(",
        "fn course_summary_totals(",
    ] {
        assert!(
            !course.contains(forbidden),
            "shell course composition contains game policy or a combined view: {forbidden}"
        );
    }

    // App declares external test modules near its imports; its inline test
    // block, rather than those declarations, ends the production source.
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("application source should be readable");
    let app = app.split("\n#[cfg(test)]\nmod tests {").next().unwrap();
    assert!(app.contains("Some(StageSelection::Course(selection)) => selection.start()"));
    assert!(app.contains("select_course::selected_course_choice(selection)"));
    assert!(app.contains("select_course::course_catalog(selection).start(choice)"));
    assert!(app.contains(".map(|course| Arc::clone(&course.song))"));
    assert!(!app.contains("select_course::selected_course_start_with_cycles("));
    assert!(!app.contains("select_course::selected_course_plan("));
    let navigation = production_source(&root.join("crates/deadsync-shell/src/app/screen_nav.rs"));
    for delegation in [
        "super::renew_endless_cycle(",
        "Some(StageSelection::Course(selection)) => selection.can_start()",
        "select_course::has_selected_course(",
    ] {
        assert!(navigation.contains(delegation), "missing {delegation}");
    }
    assert!(!navigation.contains("select_course::selected_course_plan("));
    assert!(!navigation.contains("select_course::reroll_selected_endless_plan("));
    assert!(!navigation.contains("select_course::reroll_selected_endless_cycle("));
    assert!(!navigation.contains("select_course::selected_course_cycle("));

    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    );
    for (start, end) in [
        ("pub fn selected_course_cycle(", "pub fn selected_course_plan("),
        (
            "pub fn reroll_selected_endless_cycle(",
            "pub fn reroll_selected_endless_plan(",
        ),
    ] {
        let cycle = theme
            .split_once(start)
            .and_then(|(_, rest)| rest.split_once(end))
            .map(|(body, _)| body)
            .expect("direct cycle helpers and legacy adapters must remain available");
        for display_work in ["make_course_song(", "course_start(", "CoursePresentationView"] {
            assert!(
                !cycle.contains(display_work),
                "cycle preparation still constructs unused presentation: {display_work}"
            );
        }
    }
}

#[test]
fn course_selection_preparation_stays_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = production_source(&root.join("crates/deadsync-simfile/src/course_selection.rs"));
    for contract in [
        "pub struct CoursePreparation",
        "pub struct PreparedCourseRating",
        "pub struct PreparedCourseCatalog",
        "pub struct PreparedCourseStart",
        "pub struct CourseChoice<'a>",
        "pub fn course_song_stub(",
        "pub struct CourseResolver",
        "pub struct EndlessCourseSource",
        "pub fn prepare_rating(",
        "pub fn reroll_endless(",
        "pub fn next_cycle(&self) -> CourseCyclePlan",
        "pub fn course_score_hash(",
        "pub fn fresh_course_seed(",
    ] {
        assert!(
            owner.contains(contract),
            "game course preparation is missing {contract}"
        );
    }
    let stages = production_source(&root.join("crates/deadsync-chart/src/course.rs"));
    assert!(stages.contains("pub struct CourseStagePlan"));
    let views = production_source(&root.join("crates/deadsync-theme/src/views.rs"));
    assert!(contains_rust(
        &views,
        "pub use deadsync_chart::course::CourseStagePlan as CourseStageView;",
    ));
    let concrete_views =
        production_source(&root.join("crates/deadsync-theme-simply-love/src/views.rs"));
    assert!(contains_rust(
        &concrete_views,
        "pub type CourseStagePlan = CourseStageView;",
    ));
    let runtime = production_source(&root.join("crates/deadsync-gameplay/src/course_run.rs"));
    assert!(contains_rust(
        &runtime,
        "use deadsync_chart::course::{CourseCyclePlan, CourseSessionPlan, CourseStagePlan};",
    ));

    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    );
    for delegation in [
        "PreparedCourseCatalog::new(",
        "catalog.courses()",
        "rating.charts()",
        "state.catalog.can_start(choice)",
        "state.catalog.reroll_cycle(",
        "pub use deadsync_simfile::course_selection::course_score_hash;",
    ] {
        assert!(
            contains_rust(&theme, delegation),
            "Select Course must read prepared game data through {delegation}"
        );
    }
    for game_resolution in [
        "CourseResolver::new(",
        "CoursePreparation::new(&course)",
        "preparation.difficulties()",
        "resolver.prepare_rating(",
        "preparation.default_rating_index(&ratings)",
        "EndlessCourseSource::for_selection(",
    ] {
        assert!(contains_rust(&owner, game_resolution));
        assert!(!contains_rust(&theme, game_resolution));
    }
    for implementation in [
        "fn build_song_lookup(",
        "fn build_song_play_counts(",
        "fn build_song_grade_counts(",
        "fn course_score_hash(",
        "fn fresh_course_seed(",
        "resolve_course_stage(",
        "course_difficulty_from_meters(",
        "course_meter(",
        "add_chart_totals(",
        "push_song_bpm_range(",
    ] {
        assert!(
            !theme.contains(implementation),
            "Select Course still owns game preparation through {implementation}"
        );
    }
    for theme_crate in ["deadsync-theme", "deadsync-theme-simply-love"] {
        for file in production_rust_files(&root.join("crates").join(theme_crate).join("src")) {
            let source = production_source(&file);
            for definition in [
                "struct CourseStagePlan",
                "struct CourseStageView",
                "struct CourseSessionPlan",
                "struct CourseCyclePlan",
                "struct CourseResolver",
                "struct EndlessCourseSource",
                "struct CoursePreparation",
                "struct PreparedCourseRating",
                "struct PreparedCourseCatalog",
                "struct PreparedCourseStart",
            ] {
                assert!(
                    !source.contains(definition),
                    "{} owns canonical course preparation: {definition}",
                    rel_path(&root, &file),
                );
            }
        }
    }
}

#[test]
fn gameplay_noteskin_preparation_stays_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = production_source(
        &root.join("crates/deadsync-assets/src/gameplay_noteskin.rs"),
    );
    for contract in [
        "pub struct GameplayNoteskinAssets",
        "pub fn gameplay_noteskin_assets(",
        "pub fn gameplay_data(",
        "assets.selected_components_for_player(player, profile.tap_explosion_noteskin_hidden())",
    ] {
        assert!(
            contains_rust(&owner, contract),
            "game noteskin owner is missing {contract}"
        );
    }

    let theme_path = root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs");
    let theme = production_source(&theme_path);
    assert!(contains_rust(
        &theme,
        "pub use deadsync_assets::gameplay_noteskin::{GameplayNoteskinAssets, gameplay_noteskin_assets};",
    ));
    for file in production_rust_files(&root.join("crates/deadsync-theme-simply-love/src")) {
        let source = production_source(&file);
        for implementation in [
            "struct GameplayNoteskinAssets",
            "impl GameplayNoteskinAssets",
            "fn gameplay_noteskin_assets(",
            "fn noteskin_effects_from_assets(",
            "fn gameplay_receptor_glow_behavior(",
            "fn gameplay_receptor_step_behavior(",
            "tap_explosion_noteskin_visible",
        ] {
            assert!(
                !source.contains(implementation),
                "{} owns canonical noteskin preparation: {implementation}",
                rel_path(&root, &file),
            );
        }
    }
    assert!(!theme.contains("pub noteskin_assets: GameplayNoteskinAssets"));
    let compositor =
        production_source(&root.join("crates/deadsync-song-lua/src/gameplay_presentation.rs"));
    assert!(contains_rust(
        &compositor,
        "noteskin: stage.notefield_noteskins(player)",
    ));
    assert!(contains_rust(&owner, "slot.actor_texture_source(arena, textures)"));
    assert!(!theme.contains("stage.notefield_noteskins("));
}

#[test]
fn gameplay_stage_bootstrap_is_game_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let stage = production_source(&root.join("crates/deadsync-assets/src/gameplay_stage.rs"));
    for startup in [
        "gameplay_noteskin_assets(",
        "noteskin_assets.gameplay_data(",
        "startup.min_seconds_to_music",
        "gameplay_pack_data(&song, None, None)",
        "init_gameplay_runtime(",
        "self.gameplay.replace_song_background_changes(changes)",
        "gameplay_crossover_annotations_for_player,",
        "SongLuaGameplaySession::for_gameplay(&mut gameplay)",
        "GameplayStage::with_song_playback_and_noteskins(",
        "self.song_lua_sound_paths, self.noteskin_assets, notefield_settings,",
        "self.gameplay.profiles().each_ref().map(notefield_settings)",
        "session.attach(gameplay, scene, warm_dynamic_scene)",
    ] {
        assert!(contains_rust(&stage, startup), "missing game startup {startup}");
    }
    for presentation in ["deadsync_theme", "GameplayInitView", "CourseDisplayInfo"] {
        assert!(!stage.contains(presentation), "game startup depends on {presentation}");
    }
    let theme =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"))
            .expect("theme gameplay source");
    for implementation in [
        "init_gameplay_runtime(",
        "fn gameplay_crossover_annotations_for_player(",
        "SongLuaGameplaySession::for_gameplay(",
        "song_lua_data.take_live_scene(",
        "SongMedia::new(",
        "FrameScratch::new(gameplay)",
        "pub song_media:",
        "pub song_scratch:",
    ] {
        assert!(!theme.contains(implementation), "theme owns {implementation}");
    }
    assert!(theme.contains("pub fn present_stage("));
    assert!(theme.contains("pub fn init(") && theme.contains("prepare_gameplay_stage("));

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell gameplay entry source");
    assert!(!app.contains("gameplay::init("));
    let chart_policy = production_source(&root.join("crates/deadsync-gameplay/src/stage_charts.rs"));
    let chart_adapter =
        production_source(&root.join("crates/deadsync-profile-gameplay/src/stage_charts.rs"));
    let song_selection = production_source(&root.join("crates/deadsync-gameplay/src/song_launch.rs"));
    let select_music = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    );
    let chart_options = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/player_options/panes/main.rs"),
    );
    let stage_start = production_source(&root.join("crates/deadsync-shell/src/app/stage_start.rs"));
    let shell_entry = production_source(&root.join("crates/deadsync-shell/src/gameplay_entry.rs"));
    assert!(chart_policy.contains("pub fn gameplay_chart_entry_plan("));
    assert!(chart_policy.contains("pub fn lua_reload_chart_indices("));
    let lua_adapter = production_source(&root.join("crates/deadsync-assets/src/song_lua.rs"));
    assert!(lua_adapter.contains("pub fn apply_song_lua_reload<S>("));
    assert!(lua_adapter.contains("apply_stage_chart_reload("));
    assert!(chart_adapter.contains("pub fn apply_stage_chart_reload("));
    assert!(!chart_adapter.contains("PreparedGameplaySongLua"));
    assert!(!chart_adapter.contains("deadsync_config::runtime"));
    assert!(contains_rust(&chart_adapter, "let loaded = load_charts(song, &indices)?;"));
    assert!(contains_rust(
        &chart_adapter,
        "lua_reload_chart_indices(song, reload.steps, selected_session.play_style)?"
    ));
    assert!(contains_rust(
        &app,
        "use deadsync_assets::song_lua::apply_song_lua_reload;"
    ));
    assert!(app.contains("stage_launch.preload_selection()"));
    assert!(app.contains(".take_ready_song_selection(StageLaunchTarget::Gameplay)"));
    assert!(app.contains(".take_ready_song_selection(StageLaunchTarget::PlayerOptions)"));
    assert!(app.contains("stage_start_for_song_selection(selection)"));
    assert!(song_selection.contains("pub fn synchronize_song_charts("));
    assert!(song_selection.contains("pub fn resolved_chart_slots("));
    assert!(song_selection.contains("pub fn resolve_song_chart_slots("));
    assert!(chart_options.contains("= change_song_chart("));
    assert!(!chart_options.contains("state.chart_steps_index[player_idx] ="));
    assert!(stage_start.contains("= resolve_song_chart_slots("));
    assert!(select_music.contains("= synchronize_song_charts("));
    assert!(select_music.contains("= select_music_join_charts("));
    assert!(chart_adapter.contains("pub fn select_music_join_charts("));
    assert!(!select_music.contains("fn sync_versus_music_selection("));
    assert!(contains_rust(
        &app,
        "let (steps, preferred) = selection.resolved_chart_slots(gameplay_play_style_from_profile(play_style));",
    ));
    assert!(contains_rust(
        &app,
        "let (chart_steps_index, preferred_difficulty_index) = selection.resolved_chart_slots(",
    ));
    assert!(stage_start.contains("selection.resolved_chart_slots("));
    assert!(!shell_entry.contains("fn resolve_chart("));
    assert!(!shell_entry.contains("fn apply_song_lua_reload"));
    let entry = |from: &str, to: &str| {
        app.split_once(from)
            .and_then(|(_, rest)| rest.split_once(to))
            .map(|(entry, _)| entry)
            .expect("gameplay or practice screen entry")
    };
    let gameplay = "if target == CurrentScreen::Gameplay {";
    let gameplay_entry = entry(gameplay, "if target == CurrentScreen::Evaluation {");
    for entry in [
        entry("if target == CurrentScreen::Practice {", gameplay),
        gameplay_entry,
    ] {
        let chart_plan = entry
            .find("gameplay_chart_entry_plan(")
            .expect("resolve stage charts");
        let reload = entry
            .find("apply_song_lua_reload(")
            .expect("select Lua charts");
        let prepare = entry.find("prepare_gameplay_stage(GameplayStageInput {")
            .expect("prepare game");
        assert!(contains_rust(
            &entry[reload..prepare],
            "song_loading::load_gameplay_charts(song, indices,",
        ));
        let backgrounds = entry.find("prepared.resolve_song_backgrounds(")
            .expect("resolve the final stage's backgrounds");
        let present = entry.find("crate::gameplay_runtime::present_stage(")
            .expect("present game");
        assert!(chart_plan < reload && reload < prepare && prepare < backgrounds && backgrounds < present);
    }
    let present = gameplay_entry.find("crate::gameplay_runtime::present_stage(").unwrap();
    let restore = gameplay_entry.find("state.song_lua.restore_held_inputs(held_inputs)")
        .expect("restore held inputs");
    assert!(present < restore);
    let adapter = production_source(&root.join("crates/deadsync-shell/src/gameplay_runtime.rs"));
    let host = production_source(&root.join("crates/deadsync-assets/src/gameplay_stage.rs"));
    let split = host
        .find("let (stage, assets) = self.into_parts()")
        .expect("separate stage from prepared assets");
    let present = host
        .find("let presentation = present(&stage, assets)")
        .expect("present stage");
    let lobby = adapter
        .find("let lobby_session = GameplayLobbySession::new(")
        .expect("initialize the lobby in the shell");
    let host_call = adapter.find("prepared.into_host(").expect("use shared host constructor");
    let attach = host
        .find("attach_prepared_song_lua(gameplay,")
        .expect("attach callbacks");
    assert!(lobby < host_call && split < present && present < attach);
    assert!(contains_rust(&host, "host.stage.song_lua_attachment_parts()"));
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"),
    );
    assert!(contains_rust(&host, "pub struct GameplayHost<L, P>"));
    assert!(contains_rust(&host, "pub stage: ActiveGameplayStage"));
    assert!(contains_rust(&host, "pub lobby_session: L"));
    assert!(contains_rust(&host, "pub score_refresh: GameplayScoreRefresh"));
    assert!(contains_rust(&host, "pub presentation: P"));
    assert!(contains_rust(&app, "type GameplayState = GameplayHost<"));
    assert!(app.contains("(presentation.prepare)(&mut prepared)"));
    assert!(app.contains("(presentation.build)(stage, assets, &view, &init_config, Some(presentation_init), scores)"));
    assert!(!app.contains("SimplyLoveTheme::build_gameplay_presentation"));
    let registry = production_source(&root.join("src/theme_registry.rs"));
    assert!(registry.contains("MountedGameplay::new(SimplyLoveTheme::mount_gameplay"));
    for theme in ["OpenItgTheme", "StepManiaTheme"] {
        assert!(contains_rust(
            &registry,
            &format!("MountedGameplay::standard({theme}::mount_gameplay("),
        ));
    }
    assert!(registry.contains("gameplay: OPENITG_GAMEPLAY"));
    let mount = production_source(&root.join("crates/deadsync-shell/src/mounted_theme.rs"));
    assert!(!mount.contains("deadsync_theme_simply_love"));
    assert!(contains_rust(&mount, "pub fn gameplay_lobby_code(lobby: &GameplayLobbySession)"));
    assert!(contains_rust(&mount, "pub fn standard_gameplay_settings(config: &Config)"));
    for (name, file) in [
        ("deadsync-theme-openitg", "gameplay_screen.rs"),
        ("deadsync-theme-stepmania-395", "gameplay.rs"),
    ] {
        let theme = root.join("crates").join(name);
        let manifest = read_source(theme.join("Cargo.toml")).expect("theme manifest");
        let presenter = production_source(&theme.join("src").join(file));
        assert!(!manifest.contains("deadsync-online"));
        assert!(!manifest.split("[dev-dependencies]").next().unwrap().contains("deadsync-config"));
        assert!(contains_rust(&presenter, "lobby_code: fn(&L) -> Option<&str>"));
        assert!(presenter.contains("settings: StandardGameplaySettings"));
    }
    assert!(!app.contains("gameplay_stats::refresh_density_graph_meshes("));
    assert!(!app.contains("notefield::prewarm_frame_text_scratch("));
    assert!(app.contains(".presentation.prewarm_text("));
    assert!(app.contains(".presentation.refresh_frame("));
    for concrete in [
        "deadsync_theme_simply_love", "SimplyLove", "crate::ActiveTheme", "crate::ThemeScreen",
        "GameplayStageView",
    ] {
        assert!(!adapter.contains(concrete), "the gameplay runtime still depends on {concrete}");
    }
    assert!(contains_rust(&adapter, "startup.score_refresh, course_title,"));
    assert!(contains_rust(
        gameplay_entry,
        "let course = self.state.session.course_run.as_ref().map(|course| Arc::clone(&course.song))",
    ));
    assert!(contains_rust(
        gameplay_entry,
        "let course_title = course.as_ref().map(|course| course.title.as_str())",
    ));
    assert!(contains_rust(
        gameplay_entry,
        "crate::gameplay_runtime::present_stage(prepared, scene, course_title, gameplay_startup,",
    ));
    for label in ["STAGE {number}", "RESTART {count}", "PRACTICE MODE"] {
        assert!(theme.contains(label), "the selected theme formats {label}");
        assert!(!app.contains(label));
    }
    assert!(!contains_rust(&theme, "pub struct State"));
    assert!(contains_rust(&theme, "struct GameplayEffects<'a>(&'a mut State)"));
}

#[test]
fn chart_lua_playback_has_no_theme_dependency() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let profiles = read_source(root.join("crates/deadsync-profile-gameplay/Cargo.toml"))
        .expect("profile gameplay manifest");
    assert!(!profiles.contains("deadsync-song-lua"));
    let context = production_source(&root.join("crates/deadsync-assets/src/song_lua/context.rs"));
    assert!(context.contains("pub fn song_lua_compile_context("));
    assert!(!context.contains("deadsync_simfile::"));
    let assets = read_source(root.join("crates/deadsync-assets/Cargo.toml"))
        .expect("game asset manifest");
    let normal_assets = assets.split("[dev-dependencies]").next().unwrap();
    assert!(!normal_assets.contains("deadsync-simfile"));
    let entry = production_source(&root.join("crates/deadsync-shell/src/gameplay_entry/song_lua.rs"));
    for loader in [
        "pub fn prepare_song_lua(",
        "deadsync_simfile::app_runtime::load_song_lua_chart_data(",
    ] {
        assert!(entry.contains(loader), "the shell should contain {loader}");
    }
    assert!(!entry.contains("load_native_step_metadata("));
    let manifest = read_source(root.join("crates/deadsync-song-lua/Cargo.toml"))
        .expect("shared playback manifest");
    let manifest = manifest.split("[dev-dependencies]").next().unwrap();
    for forbidden in ["deadsync-theme", "deadsync-shell"] {
        assert!(
            !manifest.contains(forbidden),
            "playback depends on {forbidden}"
        );
    }
    let theme =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"))
            .expect("theme gameplay source");
    for implementation in [
        "fn prepare_song_lua(",
        "fn compile_primary_song_lua(",
        "fn build_song_lua_runtime_windows",
        "fn song_lua_overlay_compose_state(",
        "fn song_lua_overlay_runtime_updates_at(",
        "fn song_lua_proxy_actor(",
        "song_lua_compile_context(",
        "impl deadsync_gameplay::SongLuaRuntimeBuilder",
    ] {
        assert!(
            !theme.contains(implementation),
            "theme owns {implementation}"
        );
    }
    assert!(!theme.contains("deadsync_song_lua::playback::compose_frame("));
    assert!(!theme.contains("prepare_song_lua("));
    assert!(!theme.contains("video_renderer"));
    let shell =
        read_source(root.join("crates/deadsync-shell/src/gameplay_runtime.rs")).unwrap();
    let presentation = production_source(
        &root.join("crates/deadsync-song-lua/src/gameplay_presentation.rs"),
    );
    let practice = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/practice.rs"),
    );
    assert!(theme.contains("impl GameplayFramePresenter for GameplayPresenter<'_>"));
    let theme_storage = theme.split_once("pub struct GameplayPresentation {").unwrap()
        .1.split_once("\n}").unwrap().0;
    assert!(!theme_storage.contains("ActiveGameplayStage"));
    assert!(!theme_storage.contains("GameplayLobbySession"));
    assert!(!theme_storage.contains("pack_group"));
    assert!(contains_rust(&shell, "state.compose_gameplay_frame(actors, FramePresentationContext"));
    assert!(contains_rust(&shell, "SongFrameContent::PLAYBACK"));
    assert!(contains_rust(&shell, "state.gameplay.compose_gameplay_frame(actors, FramePresentationContext"));
    assert!(contains_rust(&shell, "SongFrameContent::for_practice(&state.session)"));
    assert!(contains_rust(&shell, ".append_practice_overlay(actors, &state.gameplay, &state.session)"));
    assert!(!shell.contains("gameplay::frame_layers(") && !shell.contains("gameplay::draw_field("));
    for former_override in ["apply_attacks:", "show_song_visuals:"] {
        assert!(!contains_rust(&theme, former_override));
        assert!(!contains_rust(&practice, former_override));
    }
    assert!(contains_rust(&theme, "frame: &deadsync_song_lua::playback::FieldFrame<'_>"));
    assert!(!contains_rust(&theme, "request.show_song_visuals"));
    assert!(!contains_rust(&theme, "request.apply_attacks"));
    for handoff in [
        "pub trait GameplayFramePresenter",
        "stage: &GameplayStage<GameplayCoreState<P::Profile, P::Slot>, N>",
        "presenter: &P",
        "buffers: GameplayFrameBuffers<'_, P::Scratch>",
        "stage.gameplay.setup.session",
        ".map(GameplayProfileData::hide_song_background)",
        "presenter.draw_layers(",
        "presenter.field_presentation(",
        "presenter.draw_field_hud(",
        "if practice.is_playing()",
        "Self::PRACTICE_EDITOR",
    ] {
        assert!(contains_rust(&presentation, handoff), "missing presenter handoff {handoff}");
    }
    for former_owner in ["presenter.stage(", "frame_storage(", "stage.song_scratch"] {
        assert!(!presentation.contains(former_owner));
    }
    assert!(contains_rust(&theme, "compose_stage_frame(actors, stage, &GameplayPresenter {"));
    let host = production_source(&root.join("crates/deadsync-assets/src/gameplay_stage.rs"));
    assert!(host.contains("None => Arc::clone(&assets.pack_group)"));
    assert!(contains_rust(&host, "pub trait GameplayStagePresenter<L>"));
    assert!(contains_rust(&host, "pub trait PracticeStagePresenter<L, P: GameplayStagePresenter<L>>"));
    assert!(contains_rust(&host, "self.stage.with_frame_scratch(|stage, song| { self.presentation.compose_stage_frame("));
    assert!(contains_rust(&host, "self.presentation.append_song_lua_exit(actors, exit.fade_progress())"));
    let frame_adapter = shell.split_once("pub(crate) fn push_actors<").unwrap().1;
    let frame_adapter = frame_adapter.split("#[cfg(test)]").next().unwrap();
    assert!(!frame_adapter.contains("deadsync_theme_simply_love"));
    assert!(!frame_adapter.contains("gameplay::push_song_lua_out"));
    let controller =
        production_source(&root.join("crates/deadsync-song-lua/src/gameplay_session.rs"));
    assert!(contains_rust(&controller, "let result = compose(self, &mut scratch); self.song_scratch = Some(scratch);"));
    assert!(!theme.contains("replace_song_background_changes("));
    assert!(!presentation.contains("deadsync_theme"));
    for forbidden in [
        "deadsync-assets",
        "deadsync-profile",
        "deadsync-profile-gameplay",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "Lua playback depends on {forbidden}"
        );
    }
    assert!(
        !root.join("crates/deadsync-song-playback").exists(),
        "playback must use existing crate owners"
    );
    let simulation = read_source(root.join("crates/deadsync-gameplay/Cargo.toml"))
        .expect("simulation manifest");
    for presentation in ["deadsync-song-lua", "deadlib-present", "deadsync-theme"] {
        assert!(
            !simulation.contains(presentation),
            "simulation depends on {presentation}"
        );
    }
}

#[test]
fn normal_gameplay_lifecycle_and_callbacks_stay_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let controller = production_source(
        &root.join("crates/deadsync-song-lua/src/gameplay_session.rs"),
    );
    let inputs = production_source(&root.join("crates/deadsync-input/src/callback_input.rs"));
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"),
    );
    let shell = production_source(&root.join("crates/deadsync-shell/src/gameplay_runtime.rs"));

    for contract in [
        "pub struct SongLuaGameplaySession",
        "pub struct GameplayStage<G, N = ()>",
        "pub noteskin_assets: N",
        "pub song_media: SongMedia",
        "pub song_scratch: Option<Box<FrameScratch>>",
        "notefield_scratch: Option<[RefCell<NotefieldFieldScratch>; MAX_PLAYERS]>",
        "actor_resources: ActorResourceArena",
        "FrameScratch::new(&gameplay)",
        "SongMedia::new(&gameplay, sound_paths)",
        "scratch.enable_dynamic_scene()",
        "pub trait SongLuaGameplayHost",
        "pub fn for_gameplay<",
        "pub fn update<",
        "pub fn handle_input<",
        "CallbackInputState",
        "append_repeats(",
        "reset_alias_history(",
    ] {
        assert!(
            contains_rust(&controller, contract),
            "game-owned song Lua controller is missing {contract}"
        );
    }
    for contract in ["pub struct CallbackInputState", "pub struct HeldCallbackInputs"] {
        assert!(
            contains_rust(&inputs, contract),
            "game input must own callback input state through {contract}"
        );
    }
    assert!(contains_rust(&inputs, "pub fn song_lua_device_names("));
    assert!(contains_rust(&controller, "song_lua_device_names(physical)"));
    let manifest = read_source(root.join("crates/deadsync-song-lua/Cargo.toml"))
        .expect("Song Lua manifest");
    assert!(!manifest.contains("deadlib-platform"));
    for forbidden in [
        "struct SongLuaOut {",
        "struct SongLuaHeldInputs(",
        "fn end_song_lua(",
        "fn advance_song_lua(",
        "fn draw_song_lua(",
        "fn dispatch_song_lua_input(",
        "fn dispatch_song_lua_callback(",
        "fn song_lua_device_names(",
        "fn screen_change(",
        "song_lua_output:",
        "song_lua_out:",
        "song_lua_ended:",
        "song_lua_pending_inputs:",
        "song_lua_last_input:",
        "song_lua_held_inputs:",
        "song_lua_draw_reload_pending:",
        "update_core(",
        "update_core_with_pre_player(",
        "handle_core_input(",
        "resolve_frame_action(",
        "finalize_completed_stage(",
        "finalize_completed_mines(",
        "mark_autoplay_stage_failures(",
        "set_music_end_fade_timing(",
        "initialize_gameplay_clock(",
        "prepare_gameplay_player_options(",
        "install_note_field_tap_callback(",
        "install_tap_row_judgment_callback(",
        "install_step_callback(",
        "install_hold_judgment_callback(",
        "install_avoided_mine_judgment_callback(",
        "install_life_changed_callback(",
        "apply_pending_player_writes(",
        "apply_output_player_writes(",
        "finish_gameplay_audio(",
        "finish_gameplay_failures(",
        "finish_gameplay_clock(",
        "finish_gameplay_if_ready(",
        "refresh_gameplay_statistics(",
        "outro_off_dispatched(",
        "failed_outro(",
        "next_screen_name(",
    ] {
        assert!(
            !contains_rust(&theme, forbidden),
            "normal gameplay theme still owns lifecycle/callback behavior: {forbidden}"
        );
    }
    for delegation in [
        "pub type State = GameplayHost<",
        "impl SongLuaGameplayHost for GameplayEffects<'_>",
        "gameplay_session::update(",
        "gameplay_session::handle_input(",
    ] {
        assert!(
            contains_rust(&theme, delegation),
            "normal gameplay theme must delegate to the game controller through {delegation}"
        );
    }
    for handoff in [
        "let stage = &mut state.stage",
        "let presentation = &mut state.presentation",
        "presentation.update_gameplay_visuals(game, delta)",
        "stage.update(",
        "crate::navigation::song_lua_presentation_screen,",
        "stage.handle_input(ev, physical)",
        "stage.take_output()",
        ".for_each_scheduled_song_sound(previous_song_lua_time,",
    ] {
        assert!(
            contains_rust(&shell, handoff),
            "shell normal gameplay must use the canonical game handoff {handoff}"
        );
    }
    for former_owner in [
        "gameplay::update(",
        "gameplay::update_with_input(",
        "gameplay::handle_input_with_device(",
        "gameplay_session::update_with_effects(",
        "gameplay_session::handle_input_action(",
        "ActiveTheme::resolve_song_lua_screen",
    ] {
        assert!(
            !contains_rust(&shell, former_owner),
            "shell must not route gameplay frame orchestration through {former_owner}"
        );
    }
}

#[test]
fn practice_playback_lifecycle_stays_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let controller = production_source(&root.join("crates/deadsync-gameplay/src/practice.rs"));
    let session = production_source(&root.join("crates/deadsync-gameplay/src/practice/session.rs"));
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/practice.rs"),
    );

    for contract in [
        "pub struct PracticeHost<G, P>",
        "pub session: PracticeSession",
        "pub struct PracticePlayback",
        "pub enum PracticePlaybackUpdate",
        "pub enum PracticePlaybackInput",
        "pub type MusicStartSnap",
        "pub fn on_enter<",
        "pub fn start<",
        "pub fn stop<",
        "pub fn update<",
        "pub fn handle_input<",
    ] {
        assert!(
            contains_rust(&controller, contract),
            "game-owned practice playback is missing {contract}"
        );
    }
    for presentation in [
        "deadsync_theme",
        "deadsync_shell",
        "ThemeEffect",
        "PracticeRuntimeView",
    ] {
        assert!(
            !controller.contains(presentation) && !session.contains(presentation),
            "practice playback depends on presentation through {presentation}"
        );
    }
    for former_policy in [
        "enum Mode {",
        "const LEAD_IN_SECONDS:",
        "const LOOP_AFTER_SECONDS:",
        "update_core(",
        "handle_core_input(",
        "disable_score_for_practice(",
        "start_practice_music_at(",
        "reset_practice_playback(",
        "GameplayAudioCommand::StopMusic",
        "state.playback",
        "seek_practice_display(",
        "DISPLAY_SCROLL_TIME_CONSTANT",
        "PracticeEditorRequest::StartPlayback",
        "PracticeEditorRequest::StopPlayback",
    ] {
        assert!(
            !contains_rust(&theme, former_policy),
            "practice theme still owns playback policy: {former_policy}"
        );
    }
    for delegation in [
        "playback: PracticePlayback",
        "PracticePlayback::new(",
        "self.playback.on_enter(",
        "self.playback.start(",
        "self.playback.stop(",
        "self.playback.update(",
        ".handle_input(game, event, || self.editor.clear_navigation_holds())",
        "self.playback.restore_editing(",
        "self.update_display_scroll(game, delta_time)",
        "game.seek_practice_display(music_time)",
    ] {
        assert!(
            contains_rust(&session, delegation),
            "the game session must own practice playback through {delegation}"
        );
    }
    assert!(contains_rust(&theme, "pub type State = PracticeHost<"));
    assert!(contains_rust(&theme, "session.update("));
    assert!(contains_rust(&theme, "session.handle_input("));
    assert!(
        !contains_rust(&controller, "pub range:"),
        "themes must not replace the canonical practice loop range"
    );
}

#[test]
fn practice_editor_decisions_stay_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let editor = production_source(&root.join("crates/deadsync-gameplay/src/practice/editor.rs"));
    let session = production_source(&root.join("crates/deadsync-gameplay/src/practice/session.rs"));
    let input = production_source(&root.join("crates/deadsync-input/src/practice.rs"));
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/practice.rs"),
    );
    for contract in [
        "pub struct PracticeEditor",
        "pub struct PracticeEditorConfig",
        "pub struct PracticeEditorSnapshot",
        "pub enum PracticeEditorCommand",
        "pub enum PracticeEditorRequest",
        "pub enum PracticeEditorFeedback",
        "pub fn handle_raw_key<",
        "pub fn update_navigation_holds<",
        "pub fn update_music_rate_hold<",
        "pub fn playback_range<",
    ] {
        assert!(
            contains_rust(&editor, contract),
            "the game-owned practice editor is missing {contract}"
        );
    }
    for presentation in [
        "deadsync_theme",
        "deadsync_shell",
        "ThemeEffect",
        "PracticeRuntimeView",
        "assets/sounds/",
        "lookup_key(",
    ] {
        assert!(
            !editor.contains(presentation),
            "practice editor decisions depend on presentation through {presentation}"
        );
    }
    assert!(
        editor.contains("deadsync_input::practice")
            && contains_rust(&editor, "event: &PracticeKeyEvent"),
        "the deterministic editor must receive typed practice input"
    );
    for physical_input in ["deadlib_platform", "RawKeyboardEvent", "KeyCode"] {
        assert!(
            !editor.contains(physical_input),
            "physical keyboard translation must stay in the input owner: {physical_input}"
        );
    }
    assert!(
        input.contains("pub enum PracticeKey")
            && input.contains("pub struct PracticeKeyEvent")
            && contains_rust(&input, "fn from_raw(event: &RawKeyboardEvent)")
            && theme.contains("deadsync_input::practice::PracticeKeyEvent")
            && contains_rust(&theme, "PracticeKeyEvent::from_raw(raw_key)")
            && !theme.contains("KeyCode::"),
        "practice presentation must use the canonical physical-input translation"
    );
    assert!(
        contains_rust(&editor, "impl FnMut(&Game<")
            && !contains_rust(&editor, "FnMut(&mut Game<")
            && !contains_rust(&editor, "Vec<PracticeEditorFeedback>"),
        "editor feedback must expose immutable game facts without allocating an event queue"
    );
    let state = theme
        .split_once("pub struct PracticePresentation {")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(body, _)| body)
        .expect("practice presentation state should be present");
    assert!(contains_rust(&session, "editor: PracticeEditor"));
    assert!(contains_rust(&session, "menu: Option<PracticeMenu>"));
    assert!(contains_rust(&session, "self.menu.is_some()"));
    assert!(contains_rust(&session, "self.activate_menu_item(game, snap_music_start, feedback)"));
    assert!(contains_rust(&session, "PracticeMainMenuItem::PlaySelection"));
    assert!(contains_rust(&theme, "state.session.menu()"));
    for former_state in [
        "runtime: PracticeRuntimeView",
        "session: PracticeSession",
        "menu:",
        "cursor_beat:",
        "display_beat:",
        "selection_anchor:",
        "selection_end:",
        "snap_index:",
        "shift_anchor:",
        "shift_held:",
        "ctrl_held:",
        "tab_held:",
        "cursor_hold:",
        "page_hold:",
        "music_rate_hold_",
    ] {
        assert!(
            !contains_rust(state, former_state),
            "the theme still stores canonical editor policy in {former_state}"
        );
    }
    for former_policy in [
        "const EDIT_CURSOR_REPEAT_DELAY_SECONDS:",
        "const MUSIC_RATE_HOTKEY_STEP:",
        "fn update_cursor_hold(",
        "fn update_page_hold(",
        "fn update_music_rate_hold(",
        "fn quantized_music_rate(",
        "fn quantize_beat(",
        "fn clamp_selection(",
        "fn gameplay_hotkey_input(",
        "GameplayAudioCommand::SetMusicRate",
        ".update_navigation_holds(",
        ".update_music_rate_hold(",
        "PracticeEditorCommand::Play(",
        "fn activate_menu_item(",
        "fn step_menu(",
    ] {
        assert!(
            !contains_rust(&theme, former_policy),
            "the practice theme still implements game-owned editor policy: {former_policy}"
        );
    }
    for delegation in [
        "PracticeEditorConfig",
        "PracticeMainMenuItem::ALL",
        "session.handle_raw_key(",
    ] {
        assert!(
            contains_rust(&theme, delegation),
            "practice presentation must use the game-owned editor through {delegation}"
        );
    }
    assert!(contains_rust(&session, ".update_navigation_holds("));
    assert!(contains_rust(&session, ".update_music_rate_hold("));
}

#[test]
fn gameplay_lobby_start_readiness_and_input_routing_stay_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let controller = production_source(&root.join("crates/deadsync-online/src/gameplay_lobby.rs"));
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"),
    );
    let views = production_source(&root.join("crates/deadsync-theme-simply-love/src/views.rs"));
    let shell = production_source(&root.join("crates/deadsync-shell/src/gameplay_runtime.rs"));
    let lobby_views = production_source(&root.join("crates/deadsync-shell/src/app/lobby_views.rs"));

    for contract in [
        "pub struct LobbyRuntimeView",
        "pub struct GameplayLobbySession",
        "pub enum GameplayLobbyAction",
        "pub enum GameplayLobbyInput",
        "pub trait GameplayLobbyHost",
        "pub fn on_enter<",
        "pub fn prepare_update<",
        "pub fn prepare_update_with_actions<",
        "pub fn prepare_update_at<",
        "pub fn handle_input<",
        "pub fn route_input(",
        "pub fn sync_runtime_view<",
    ] {
        assert!(
            contains_rust(&controller, contract),
            "game-owned lobby coordination is missing {contract}"
        );
    }
    for mutable_policy in [
        "pub music_started:",
        "pub ready:",
        "pub disconnect_holds:",
        "pub joined_sides:",
        "pub hud_chords:",
    ] {
        assert!(
            !contains_rust(&controller, mutable_policy),
            "lobby session must keep its policy state private: {mutable_policy}"
        );
    }
    for former_policy in [
        "lobby_music_started:",
        "lobby_ready_p1:",
        "lobby_ready_p2:",
        "lobby_disconnect_hold_p1:",
        "lobby_disconnect_hold_p2:",
        "fn append_lobby_machine_state(",
        "fn gameplay_lobby_player_stats(",
        "apply_local_lobby_disconnect(",
        "state.start_stage_music(",
        "fn handle_lobby_hud_input(",
        "MenuLrChord",
    ] {
        assert!(
            !contains_rust(&theme, former_policy),
            "gameplay theme still owns lobby behavior: {former_policy}"
        );
    }
    for delegation in [
        "GameplayHost<GameplayLobbySession, GameplayPresentation>",
        "impl GameplayLobbyHost for GameplayEffects<'_>",
        "state.lobby_session.route_input_with_sides(",
        "state.lobby().waiting(",
    ] {
        assert!(
            contains_rust(&theme, delegation),
            "gameplay theme must delegate lobby behavior through {delegation}"
        );
    }
    for entry in [
        "lobby.on_enter(&mut stage.gameplay)",
        "lobby.prepare_update(&mut stage.gameplay,",
        "match lobby.route_input(ev)",
        "GameplayLobbyInput::PassThrough => stage.handle_input(ev, physical)",
        "state.presentation.toggle_lobby_hud()",
    ] {
        assert!(
            contains_rust(&shell, entry),
            "shell must invoke canonical lobby coordination through {entry}"
        );
    }
    assert!(
        lobby_views.contains("deadsync_online::gameplay_lobby::LobbyRuntimeView"),
        "shell must prepare the game-owned lobby snapshot contract"
    );
    assert!(
        !contains_rust(&views, "pub struct SimplyLoveLobbyRuntimeView"),
        "the compatibility theme view must alias the game-owned lobby contract"
    );
    assert!(
        contains_rust(&views, "LobbyRuntimeView as SimplyLoveLobbyRuntimeView")
            || contains_rust(
                &views,
                "pub type SimplyLoveLobbyRuntimeView = deadsync_online::gameplay_lobby::LobbyRuntimeView"
            ),
        "the existing theme lobby view name must remain compatible"
    );
}

#[test]
fn evaluation_and_selection_lobby_decisions_stay_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let controller = production_source(&root.join("crates/deadsync-online/src/lobby_wait.rs"));
    let theme = root.join("crates/deadsync-theme-simply-love/src/screens");
    // Evaluation has test modules between its production items.
    let evaluation = read_source(theme.join("evaluation.rs"))
        .expect("Evaluation source should be readable");
    let selection = production_source(&theme.join("select_music.rs"));

    for contract in [
        "pub struct LocalLobbyPlayers",
        "pub enum LobbyWaitReason",
        "pub struct EvaluationLobbySession",
        "pub struct SelectMusicLobbySession",
        "pub struct EvaluationPlayerStatsFacts",
        "pub enum EvaluationLobbyAction",
        "pub struct SelectMusicLobbyUpdate",
        "pub fn wait_reason(",
        "pub fn handle_input(",
        "pub fn update_at(",
        "pub fn sync_runtime_view(",
    ] {
        assert!(
            contains_rust(&controller, contract),
            "game-owned lobby waiting is missing {contract}"
        );
    }
    for presentation_or_runtime in [
        "deadsync_theme",
        "deadsync_shell",
        "SimplyLove",
        "ThemeEffect",
        "i18n::",
        "lobbies::runtime_",
    ] {
        assert!(
            !controller.contains(presentation_or_runtime),
            "lobby waiting must emit game decisions without presentation or I/O: {presentation_or_runtime}"
        );
    }
    assert!(
        contains_rust(&controller, "disconnect_holds: [Option<Instant>; 2]")
            && !contains_rust(&controller, "pub disconnect_holds:")
            && !contains_rust(&controller, "pub state:")
            && !controller.contains("fn runtime_view_mut"),
        "lobby sessions must retain their own private snapshot and hold state"
    );
    assert!(
        contains_rust(&controller, "emit: impl FnMut(EvaluationLobbyAction)")
            && !contains_rust(&controller, "Vec<EvaluationLobbyAction>"),
        "Evaluation must publish decisions immediately in callback order"
    );

    for (name, source, session) in [
        ("Evaluation", evaluation.as_str(), "EvaluationLobbySession"),
        ("SelectMusic", selection.as_str(), "SelectMusicLobbySession"),
    ] {
        assert!(
            contains_rust(source, &format!("lobby_session: {session}"))
                && source.contains("LocalLobbyPlayers")
                && source.contains("LobbyWaitReason")
                && contains_rust(source, "state.lobby_session.handle_input(")
                && contains_rust(source, "state.lobby_session.update(")
                && contains_rust(source, "state.lobby_session.sync_runtime_view(lobby)"),
            "{name} must delegate waiting, input, update and snapshot refresh to its game owner"
        );
        for former_policy in [
            "lobby_view: SimplyLoveLobbyRuntimeView",
            "lobby_disconnect_hold_p1:",
            "lobby_disconnect_hold_p2:",
            "fn local_lobby_player_count(",
            "fn local_lobby_side_is_active(",
            "fn set_lobby_disconnect_hold(",
            "fn clear_lobby_disconnect_holds(",
            "fn lobby_disconnect_hold_elapsed(",
            "fn evaluation_lobby_lock_text(",
            "fn select_music_lobby_lock_text_for(",
            "fn evaluation_lobby_player_stats(",
            "apply_local_lobby_disconnect(",
        ] {
            assert!(
                !contains_rust(source, former_policy),
                "{name} still owns lobby waiting policy through {former_policy}"
            );
        }
    }
    for text_gate in [
        "select_music_lobby_lock_text(state).is_some()",
        "select_music_lobby_lock_text(state).is_none()",
        "evaluation_lobby_status_label(state).is_some()",
        "evaluation_lobby_status_label(state).is_none()",
    ] {
        assert!(
            !contains_rust(&selection, text_gate) && !contains_rust(&evaluation, text_gate),
            "localized lobby status must not decide input or update policy: {text_gate}"
        );
    }

    // The game decides whether a hold disconnects. SelectMusic still clears its
    // presentation navigation state before that clock sample and queues the
    // request before showing the notice; it must not eagerly clear the snapshot.
    let update = selection
        .split_once("fn update_impl(")
        .and_then(|(_, rest)| rest.split_once("if state.reload_ui.is_some()"))
        .map(|(body, _)| body)
        .expect("SelectMusic's lobby update adapter should be present");
    let tick = update.find("state.lobby_session.update(local_players)")
        .expect("SelectMusic must advance the game-owned disconnect clock");
    for cleanup in [
        "clear_menu_chord(state)",
        "clear_p1_ud_chord(state)",
        "clear_p2_ud_chord(state)",
        "clear_overlay_nav_hold(state)",
        "clear_nav_hold(state)",
        "state.last_steps_nav_dir_p1 = None",
        "state.last_steps_nav_time_p1 = None",
        "state.last_steps_nav_dir_p2 = None",
        "state.last_steps_nav_time_p2 = None",
    ] {
        assert!(
            update.find(cleanup).is_some_and(|position| position < tick),
            "SelectMusic must clear {cleanup} before updating the disconnect hold"
        );
    }
    let request = update.find("SimplyLoveLobbyRequest::Disconnect")
        .expect("SelectMusic must queue the requested disconnect");
    let notice = update.find("set_lobby_notice(state,")
        .expect("SelectMusic must display its queued-disconnect notice");
    assert!(tick < request && request < notice);
}

#[test]
fn select_music_remote_selection_policy_stays_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let controller =
        production_source(&root.join("crates/deadsync-online/src/lobby_selection.rs"));
    let session = production_source(&root.join("crates/deadsync-online/src/lobby_wait.rs"));
    let theme = root.join("crates/deadsync-theme-simply-love/src/screens");
    let selection = production_source(&theme.join("select_music.rs"));
    let playlists = production_source(&theme.join("select_music/playlists.rs"));

    for contract in [
        "pub(crate) struct LobbySelectionSyncState",
        "pub struct LocalSongSelection",
        "pub struct RemoteChartSelection",
        "pub struct RemoteSongOptions",
        "pub struct SelectMusicPresence",
        "pub struct LobbySelectionSyncStep<",
        "pub enum RemoteSelectionOutcome",
        "pub fn local_song_info(",
        "pub fn resolve_remote_song<",
        "pub fn remote_song_options(",
        "pub fn confirmed_song_to_publish(",
    ] {
        assert!(
            contains_rust(&controller, contract),
            "game-owned lobby selection is missing {contract}"
        );
    }
    for dependency in [
        "deadsync_theme",
        "deadsync_shell",
        "SimplyLove",
        "ThemeEffect",
        "i18n::",
        "lobbies::runtime_",
    ] {
        assert!(
            !controller.contains(dependency),
            "lobby selection policy must remain independent of presentation and I/O: {dependency}"
        );
    }
    for exposed_cache in [
        "pub struct LobbySongKey",
        "pub struct FailedLobbySong",
        "pub room:",
        "pub applied:",
        "pub failed:",
    ] {
        assert!(
            !contains_rust(&controller, exposed_cache),
            "lobby selection must retain private cache state: {exposed_cache}"
        );
    }
    assert!(
        contains_rust(&session, "selection: LobbySelectionSyncState")
            && !contains_rust(&session, "pub selection:")
            && contains_rust(&session, "pub fn prepare_selection_sync<")
            && contains_rust(&session, "pub fn record_selection_attempt(")
            && contains_rust(&controller, "pub remote_to_apply: Option<&")
            && contains_rust(&controller, "build_local: impl FnOnce() -> Option<LobbySongInfo>"),
        "the existing lobby session must own selection history and expose borrowed, lazy decisions"
    );

    for former_policy in [
        "struct LobbySongKey",
        "struct FailedLobbySong",
        "lobby_last_joined_code:",
        "lobby_last_applied_remote_song:",
        "lobby_last_failed_remote_song:",
        "fn lobby_song_paths_match(",
        "fn lobby_song_path_parts(",
        "fn lobby_song_matches_remote_selection(",
        "fn lobby_song_metadata_matches_remote_selection(",
    ] {
        assert!(
            !contains_rust(&selection, former_policy),
            "SelectMusic still owns remote-selection policy through {former_policy}"
        );
    }
    for delegation in [
        "lobby_selection::chart_label(",
        "lobby_selection::local_song_info(",
        "lobby_selection::resolve_remote_song(",
        "lobby_selection::remote_song_options(",
        "lobby_selection::confirmed_song_to_publish(",
        ".prepare_selection_sync(",
        ".record_selection_attempt(",
        "options.should_clear_preview(",
    ] {
        assert!(
            contains_rust(&selection, delegation),
            "SelectMusic must use the game-owned selection decision through {delegation}"
        );
    }
    assert!(
        contains_rust(&playlists, "deadsync_online::lobby_selection::song_path(song)"),
        "the presentation's compatibility path helper must delegate to the game owner"
    );

    let application = selection
        .split_once("fn apply_remote_lobby_song_selection(")
        .and_then(|(_, rest)| rest.split_once("fn publish_lobby_confirmed_song_selection("))
        .map(|(body, _)| body)
        .expect("SelectMusic's remote-selection adapter should be present");
    for policy in [
        "steps_index_for_chart_hash(",
        "best_steps_index(",
        ".clamp(0.5, 3.0)",
    ] {
        assert!(
            !contains_rust(application, policy),
            "the remote-selection adapter still decides chart/rate policy through {policy}"
        );
    }
    let previous_rate = application
        .find("let old_rate = state.session.music_rate")
        .expect("the adapter must preserve the rate before focusing the song");
    let focus = application
        .find("focus_song_from_search(")
        .expect("the adapter must focus the resolved song");
    let options = application
        .find("lobby_selection::remote_song_options(")
        .expect("the adapter must request options from the game owner");
    assert!(
        previous_rate < focus && focus < options,
        "remote options must use live selection facts after focus and the preceding music rate"
    );

    let synchronization = selection
        .split_once("fn sync_lobby_select_music_with(")
        .and_then(|(_, rest)| rest.split_once("fn select_music_lobby_lock_text("))
        .map(|(body, _)| body)
        .expect("SelectMusic's synchronization adapter should be present");
    let prepare = synchronization
        .find(".prepare_selection_sync(")
        .expect("the game owner must prepare synchronization");
    let presence = synchronization
        .find("SimplyLoveLobbyRequest::UpdateMachineState")
        .expect("the adapter must queue the returned presence");
    let apply = synchronization
        .find("apply_remote_lobby_song_selection(")
        .expect("the adapter must apply requested remote selection");
    let record = synchronization
        .find(".record_selection_attempt(")
        .expect("the adapter must report the completed resolution");
    assert!(
        prepare < presence && presence < apply && apply < record,
        "presence publication must precede remote application and its recorded result"
    );
}

#[test]
fn asset_catalog_policy_stays_above_the_engine() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for entry in fs::read_dir(root.join("crates/deadlib-assets/src")).expect("engine asset sources")
    {
        let path = entry.expect("asset source").path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let source = read_source(&path).expect("read engine asset source");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("production source");
        for policy in [
            "deadsync_",
            "judgements",
            "hold_judgements",
            "held_miss",
            "step_stats_gifs",
            "noteskins/",
            "love_first",
        ] {
            assert!(
                !production.contains(policy),
                "{} owns game asset policy: {policy}",
                path.display()
            );
        }
    }
    let engine =
        read_source(root.join("crates/deadlib-assets/Cargo.toml")).expect("engine manifest");
    assert!(engine.contains("deadlib-render ="));
    assert!(!engine.contains("deadsync-"));
    let game =
        read_source(root.join("crates/deadsync-assets/src/lib.rs")).expect("game assets");
    assert!(!game.contains("pub use manager::AssetManager"));
    assert!(!root.join("crates/deadsync-assets/src/manager.rs").exists());
    assert!(
        !root
            .join("crates/deadlib-assets/src/asset_store.rs")
            .exists()
    );
}

const GAME_UPWARD_DEP_BASELINE: &[(&str, &str, usize)] = &[];

const LOGICAL_INPUT_SYMBOLS: &[&str] = &[
    "ALL_VIRTUAL_ACTIONS",
    "GamepadCodeBinding",
    "InputEdge",
    "InputEvent",
    "InputSource",
    "Lane",
    "PadCode",
    "PadDir",
    "PadEvent",
    "PadId",
    "VirtualAction",
    "action_from_ini_key_lower",
    "action_to_ini_key",
    "clamp_input_debounce_seconds",
    "emit_normalized_actions",
    "gamepad_code_binding_to_token",
    "lane_from_action",
    "lane_from_column",
    "pad_dir_from_action",
    "parse_gamepad_code_binding",
    "parse_pad_dir",
];

const LOGICAL_INPUT_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const NATIVE_INPUT_LAUNCH_SYMBOLS: &[&str] = &[
    "run_pad_backend",
    "run_linux_backend",
    "run_linux_pad_backend",
    "run_freebsd_backend",
    "run_macos_backend",
    "run_windows_backend",
    "set_raw_keyboard_window_focused",
    "set_raw_keyboard_capture_enabled",
    "unix_raw_keyboard_backend_active",
];

const NATIVE_INPUT_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const INPUT_FSR_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const ENGINE_VIDEO_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/assets",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const ENGINE_GFX_RENDER_SYMBOLS: &[&str] = &[
    "BackendType",
    "BlendMode",
    "ClockDomainTrace",
    "DrawStats",
    "FastU64Map",
    "INVALID_TEXTURE_HANDLE",
    "INVALID_TMESH_CACHE_KEY",
    "MeshVertex",
    "ObjectType",
    "PresentModePolicy",
    "PresentModeTrace",
    "PresentStats",
    "RenderList",
    "RenderObject",
    "SamplerDesc",
    "SamplerFilter",
    "SamplerWrap",
    "SpriteInstanceRaw",
    "TMeshCacheKey",
    "TextureHandle",
    "TextureHandleMap",
    "TexturedMeshInstanceRaw",
    "TexturedMeshVertex",
    "TexturedMeshVertices",
    "draw_prep",
];

const ENGINE_GFX_RENDER_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/assets",
    "src/config",
    "src/engine/present",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const RENDER_BACKEND_IMPORT_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/assets",
    "src/config",
    "src/engine/present",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
    "crates/deadlib-present/src",
];

const RENDER_BACKEND_IMPORTS: &[&str] = &[
    "deadlib_render_backend_gl",
    "deadlib_render_backend_directx",
    "deadlib_render_backend_metal",
    "deadlib_render_backend_software",
    "deadlib_render_backend_vulkan",
];

const LIGHTS_IMPORT_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const SMX_IMPORT_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/engine",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const ENGINE_PRESENT_EXTRACTED_FILES: &[&str] = &[
    "src/engine/present/mod.rs",
    "src/engine/present/actors.rs",
    "src/engine/present/anim.rs",
    "src/engine/present/cache.rs",
    "src/engine/present/color.rs",
    "src/engine/present/compose.rs",
    "src/engine/present/density.rs",
    "src/engine/present/dsl.rs",
    "src/engine/present/font.rs",
    "src/engine/present/runtime.rs",
    "src/engine/present/texture.rs",
    "src/engine/space.rs",
];

const PRESENT_SPACE_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const VERSION_IMPORT_SCAN_DIRS: &[&str] =
    &["src", "crates", "tests", "tests/compose", "tests/draw"];

const UPDATER_CORE_FILES: &[&str] = &[
    "action.rs",
    "apply_journal.rs",
    "apply_unix.rs",
    "apply_windows.rs",
    "cli.rs",
    "download.rs",
    "state.rs",
];

const UPDATER_CORE_TOKENS: &[&str] = &[
    "action",
    "cli",
    "download",
    "state",
    "apply_journal",
    "apply_unix",
    "apply_windows",
    "ReleaseAsset",
    "ReleaseInfo",
    "UpdateState",
    "FetchOutcome",
    "UpdaterError",
    "ActionPhase",
    "ActionErrorKind",
    "apply_supported_for_host",
    "check_agent",
    "classify_check_result",
    "classify_error",
    "current",
    "dismiss",
    "download_agent",
    "downloads_dir",
    "fetch_latest_release",
    "request_apply",
    "request_cancel",
    "request_check_now",
    "request_download",
];

const ENGINE_PLATFORM_FACADE_MODULES: &[&str] = &[
    "display",
    "host_time",
    "idle_inhibit",
    "logging",
    "open_path",
    "windows_rt",
];

const CONFIG_PLATFORM_FACADE_MODULES: &[&str] = &["dirs"];

const AUDIO_CORE_FORBIDDEN_TOKENS: &[&str] = &[
    "crate::engine",
    "crate::assets",
    "crate::config",
    "crate::game",
    "crate::screens",
    "deadlib_platform",
    "deadlib_audio_decode",
    "std::fs",
    "std::path",
    "std::sync::mpsc",
    "Mutex",
    "log::",
];

const AUDIO_DECODE_FORBIDDEN_TOKENS: &[&str] = &[
    "crate::engine",
    "crate::assets",
    "crate::config",
    "crate::game",
    "crate::screens",
    "deadlib_platform",
    "deadlib_present",
    "deadlib_render",
    "std::sync::mpsc",
    "log::",
];

const AUDIO_ANALYSIS_FORBIDDEN_TOKENS: &[&str] = &[
    "crate::engine",
    "crate::assets",
    "crate::config",
    "crate::game",
    "crate::screens",
    "deadlib_platform",
    "deadlib_present",
    "deadlib_render",
    "bincode",
    "ReplayGainCacheFile",
    "std::sync::mpsc",
    "Mutex",
    "log::",
];

const AUDIO_STREAM_FORBIDDEN_TOKENS: &[&str] = &[
    "crate::engine",
    "crate::assets",
    "crate::config",
    "crate::game",
    "crate::screens",
    "deadlib_present",
    "deadlib_render",
];

const ENGINE_PLATFORM_SCAN_DIRS: &[&str] = &[
    "src/engine",
    "crates/deadsync-shell/src/app",
    "src/assets",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAME_RULE_FACADE_MODULES: &[&str] = &["judgment", "note", "scroll", "timing"];

const GAME_RULE_FACADE_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAME_PROFILE_RULE_SYMBOLS: &[&str] = &["ScrollSpeedSetting"];

const GAME_PROFILE_DATA_SYMBOLS: &[&str] = &[
    "AccelEffectsMask",
    "ActiveProfile",
    "AppearanceEffectsMask",
    "AttackMode",
    "AVERAGE_ERROR_BAR_INTENSITY_DEFAULT",
    "AVERAGE_ERROR_BAR_INTENSITY_MAX",
    "AVERAGE_ERROR_BAR_INTENSITY_MIN",
    "AVERAGE_ERROR_BAR_INTENSITY_STEP",
    "AVERAGE_ERROR_BAR_INTERVAL_MS_DEFAULT",
    "AVERAGE_ERROR_BAR_INTERVAL_MS_MAX",
    "AVERAGE_ERROR_BAR_INTERVAL_MS_MIN",
    "AVERAGE_ERROR_BAR_INTERVAL_MS_STEP",
    "BackgroundFilter",
    "ComboColors",
    "ComboFont",
    "ComboMode",
    "CUSTOM_FANTASTIC_WINDOW_DEFAULT_MS",
    "CUSTOM_FANTASTIC_WINDOW_MAX_MS",
    "CUSTOM_FANTASTIC_WINDOW_MIN_MS",
    "DataVisualizations",
    "ErrorBarMask",
    "ErrorBarStyle",
    "ErrorBarTrim",
    "GameplayHudPlayerSnapshot",
    "GameplayHudSnapshot",
    "HeldMissGraphic",
    "HideLightType",
    "HoldJudgmentGraphic",
    "HoldsMask",
    "InsertMask",
    "JudgmentGraphic",
    "LastPlayed",
    "LastPlayedCourse",
    "LifeMeterType",
    "LocalProfileSummary",
    "LiveTimingStatsMask",
    "LONG_ERROR_BAR_BUFFER_CAP_DEFAULT",
    "LONG_ERROR_BAR_BUFFER_CAP_MAX",
    "LONG_ERROR_BAR_BUFFER_CAP_MIN",
    "LONG_ERROR_BAR_INTENSITY_DEFAULT",
    "LONG_ERROR_BAR_INTENSITY_MAX",
    "LONG_ERROR_BAR_INTENSITY_MIN",
    "LONG_ERROR_BAR_INTENSITY_STEP",
    "LONG_ERROR_BAR_MIN_SAMPLES_DEFAULT",
    "LONG_ERROR_BAR_MIN_SAMPLES_MAX",
    "LONG_ERROR_BAR_MIN_SAMPLES_MIN",
    "LONG_ERROR_BAR_THRESHOLD_MS_DEFAULT",
    "LONG_ERROR_BAR_THRESHOLD_MS_MAX",
    "LONG_ERROR_BAR_THRESHOLD_MS_MIN",
    "MeasureCounter",
    "MeasureLines",
    "MiniIndicator",
    "MiniIndicatorColor",
    "MiniIndicatorScoreType",
    "MiniIndicatorSize",
    "NoteSkin",
    "NOTE_FIELD_OFFSET_X_MAX",
    "NOTE_FIELD_OFFSET_X_MIN",
    "NOTE_FIELD_OFFSET_Y_MAX",
    "NOTE_FIELD_OFFSET_Y_MIN",
    "DEFAULT_BIRTH_YEAR",
    "DEFAULT_WEIGHT_POUNDS",
    "HUD_OFFSET_MAX",
    "HUD_OFFSET_MIN",
    "MINI_PERCENT_MAX",
    "MINI_PERCENT_MIN",
    "PLAYER_SLOTS",
    "PLAYER_INITIALS_MAX_LEN",
    "Perspective",
    "PlayMode",
    "PlayStyle",
    "Profile",
    "ProfileStats",
    "ProfileStatsDecodeError",
    "PlayerOptionsData",
    "PlayerSide",
    "RemoveMask",
    "ScatterplotMaxWindow",
    "ScrollOption",
    "SESSION_JOINED_MASK_P1",
    "SESSION_JOINED_MASK_P2",
    "TAP_EXPLOSION_MASK_VERSION",
    "SPACING_PERCENT_MAX",
    "SPACING_PERCENT_MIN",
    "TapExplosionMask",
    "TargetScoreSetting",
    "TILT_MAX_THRESHOLD_DEFAULT_MS",
    "TILT_MIN_THRESHOLD_DEFAULT_MS",
    "TILT_THRESHOLD_MAX_MS",
    "TILT_THRESHOLD_MIN_MS",
    "TimingTickMode",
    "TimingWindowsOption",
    "TurnOption",
    "VISUAL_DELAY_MS_MAX",
    "VISUAL_DELAY_MS_MIN",
    "VisualEffectsMask",
    "active_profile_is_guest",
    "active_profile_local_id",
    "age_years_for_birth_year",
    "append_last_played_course_section",
    "append_last_played_section",
    "clamp_average_error_bar_intensity",
    "clamp_average_error_bar_interval_ms",
    "clamp_custom_fantastic_window_ms",
    "clamp_long_error_bar_buffer_cap",
    "clamp_long_error_bar_intensity",
    "clamp_long_error_bar_min_samples",
    "clamp_long_error_bar_threshold_ms",
    "clamp_tilt_threshold_ms",
    "clamp_weight_pounds",
    "cmp_profile_ids_case_insensitive",
    "decode_profile_stats",
    "encode_profile_stats",
    "error_bar_mask_from_style",
    "error_bar_style_from_mask",
    "error_bar_text_from_mask",
    "initials_from_name",
    "is_local_profile_id",
    "joined_player_mask",
    "normalize_tap_explosion_mask",
    "parse_groovestats_is_pad_player",
    "parse_last_played_value",
    "parse_profile_bool",
    "player_options_section",
    "player_side_index",
    "player_side_is_joined",
    "player_side_joined_mask",
    "resolve_noteskin_choice",
    "resolve_tap_explosion_skin",
    "resolved_weight_pounds",
    "rewrite_profile_display_name_content",
    "sanitize_player_initials",
    "tap_explosion_mask_enabled",
    "tap_explosion_mask_for_window",
    "tap_explosion_skin_hidden",
];

const GAME_CHART_FACADE_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAME_PARSING_NOTES_FACADE_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAME_SONG_DATA_SYMBOLS: &[&str] = &[
    "SongBackgroundChange",
    "SongBackgroundChangeTarget",
    "SongBackgroundLuaChange",
    "SongData",
    "SongForegroundChange",
    "SongForegroundLuaChange",
    "SongPack",
    "SyncPref",
];

const GAME_SONG_DATA_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAME_SCORE_DATA_SYMBOLS: &[&str] = &[
    "ArrowCloudLeaderboard",
    "ArrowCloudPaneKind",
    "ArrowCloudScore",
    "ArrowCloudScores",
    "ArrowCloudServerGrade",
    "ArrowCloudSubmitUiStatus",
    "ArrowCloudUserContext",
    "CachedPlayerLeaderboardData",
    "CachedItlScore",
    "CachedScore",
    "Grade",
    "GameplayScoreboxProfileSnapshot",
    "GrooveStatsEvalState",
    "GrooveStatsSubmitRecordBanner",
    "GrooveStatsSubmitUiStatus",
    "GROOVESTATS_REASON_COUNT",
    "GS_INVALID_HOLDS_MASK",
    "GS_INVALID_INSERT_MASK",
    "GS_INVALID_REMOVE_MASK",
    "GsCommentCounts",
    "GsExEvidence",
    "GsLampChartStats",
    "GsScoreEntry",
    "ItlEvalState",
    "ItlEventProgress",
    "ItlOverlayPage",
    "LOCAL_SCORE_VERSION",
    "LOCAL_SCORE_INDEX_VERSION",
    "LeaderboardEntry",
    "LeaderboardPane",
    "LocalReplayEdge",
    "LocalScalarScore",
    "LocalScoreBestScalar",
    "LocalScoreEntry",
    "LocalScoreHeader",
    "LocalScoreIndex",
    "MachineLeaderboardPlay",
    "MachineReplayEntry",
    "MachineReplayPlay",
    "PlayerLeaderboardCacheKey",
    "PlayerLeaderboardData",
    "RejectReason",
    "ReplayEdge",
    "ScoreBulkImportSummary",
    "ScoreImportEndpoint",
    "ScoreImportProgress",
    "SUBMIT_RETRY_MAX_ATTEMPTS",
    "arrowcloud_entry_flags",
    "arrowcloud_hard_ex_leaderboard_pane",
    "arrowcloud_leaderboard_entry",
    "arrowcloud_leaderboard_pane",
    "arrowcloud_pane_kind_from_type",
    "arrowcloud_score_from_retrieve_fields",
    "arrowcloud_score_from_submit_percent",
    "arrowcloud_target_user_ids",
    "arrowcloud_user_id",
    "cached_failed_gs_score",
    "cached_gs_score_from_chart_stats",
    "cached_gs_score_from_lamp",
    "cached_missing_gs_score",
    "cached_score",
    "cached_score_10000",
    "cached_score_from_gs_entry",
    "cached_score_from_local_header",
    "compute_local_lamp",
    "decode_gs_score_entry",
    "decode_local_score_entry",
    "decode_local_score_header",
    "decode_local_score_index",
    "duration_to_ceil_secs",
    "encode_gs_score_entry",
    "encode_local_score_entry",
    "encode_local_score_index",
    "failed_score_override",
    "fix_gs_cached_score",
    "fix_local_ex_grade",
    "gameplay_run_failed",
    "gameplay_run_passed",
    "grade_from_code",
    "grade_to_code",
    "groovestats_reason_lines",
    "groovestats_submit_record_banner",
    "gs_score_entry_from_cached",
    "gs_ex_scoreboard_is_quint",
    "gs_lamp_index_from_chart_stats",
    "gs_lamp_judge_count",
    "is_better_itg",
    "is_better_scalar_score",
    "leaderboard_nonzero_rank",
    "leaderboard_pane",
    "leaderboard_rank_for_score",
    "leaderboard_score_10000",
    "leaderboard_username_matches",
    "lua_chart_submit_allowed",
    "lua_submit_allowed",
    "machine_leaderboard_entries",
    "machine_replay_entries",
    "merge_arrowcloud_score_slot",
    "parse_score_file_name",
    "parse_gs_comment_counts",
    "parse_gs_comment_ex_percent",
    "player_leaderboard_cache_key",
    "promote_quint_grade",
    "replaces_stale_quint",
    "same_score_10000",
    "score_file_shard",
    "score_import_entry_matches_profile",
    "score_to_grade",
    "scorebox_snapshot",
    "set_arrowcloud_score_for_leaderboard",
    "submit_retry_delay_secs",
    "update_local_score_index",
];

const GAME_SCORE_DATA_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAMEPLAY_LIMIT_SYMBOLS: &[&str] = &["MAX_COLS", "MAX_PLAYERS"];

const GAMEPLAY_LIMIT_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const CORE_NOTE_SYMBOLS: &[&str] = &["NoteType"];

const CORE_NOTE_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-chart",
    "crates/deadsync-simfile",
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const ARROWCLOUD_PROTOCOL_SYMBOLS: &[&str] = &[
    "ARROWCLOUD_BULK_MAX_HASHES",
    "ConnectionError",
    "ConnectionProbeError",
    "ConnectionStatus",
    "DeviceLoginPollReq",
    "DeviceLoginPollResp",
    "DeviceLoginEvent",
    "DeviceLoginStartReq",
    "DeviceLoginStartResp",
    "DeviceLoginStatus",
    "ArrowCloudJudgmentCounts",
    "ArrowCloudLeaderboardEntry",
    "ArrowCloudLeaderboardPane",
    "ArrowCloudLeaderboardsApiResponse",
    "ArrowCloudLifePoint",
    "ArrowCloudModifiers",
    "ArrowCloudNpsInfo",
    "ArrowCloudNpsPoint",
    "ArrowCloudPayload",
    "ArrowCloudRadar",
    "ArrowCloudRetrieveScoreEntry",
    "ArrowCloudRetrieveScoresRequest",
    "ArrowCloudRetrieveScoresResponse",
    "ArrowCloudSpeed",
    "ArrowCloudSubmitRequestError",
    "ArrowCloudSubmitRequestSuccess",
    "ArrowCloudTimingDatum",
    "ArrowCloudTimingOffset",
    "ArrowCloudUserApiResponse",
    "ArrowCloudUserApiUser",
    "api_base_url",
    "check_connection",
    "classify_connection_error",
    "connection_error_from_network_error",
    "device_login_poll",
    "device_login_start",
    "fetch_leaderboards",
    "fetch_player_leaderboards",
    "fetch_user",
    "leaderboards_url",
    "legacy_leaderboards_url",
    "player_leaderboards_url",
    "probe_connection",
    "retrieve_scores_url",
    "retrieve_scores",
    "run_device_login_session",
    "submit_score_request",
    "submit_url",
    "user_url",
];

const ARROWCLOUD_PROTOCOL_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GROOVESTATS_PROTOCOL_SYMBOLS: &[&str] = &[
    "ConnectionError",
    "ConnectionProbeError",
    "ConnectionStatus",
    "GROOVESTATS_CHART_HASH_VERSION",
    "GROOVESTATS_COMMENT_PREFIX",
    "GROOVESTATS_SUBMIT_MAX_ENTRIES",
    "GrooveStatsJudgmentCounts",
    "GrooveStatsRescoreCounts",
    "GrooveStatsSubmitApiAchievement",
    "GrooveStatsSubmitApiAchievementReward",
    "GrooveStatsSubmitApiEvent",
    "GrooveStatsSubmitApiPlayer",
    "GrooveStatsSubmitApiProgress",
    "GrooveStatsSubmitApiQuest",
    "GrooveStatsSubmitApiQuestReward",
    "GrooveStatsSubmitApiResponse",
    "GrooveStatsSubmitApiStatImprovement",
    "GrooveStatsSubmitRequestError",
    "GrooveStatsSubmitRequestSuccess",
    "GrooveStatsQrLoginEvent",
    "GrooveStatsQrLoginWsEffect",
    "GrooveStatsSubmitPlayerPayload",
    "GROOVESTATS_QR_LOGIN_WS_READ_TIMEOUT_MS",
    "LeaderboardApiEntry",
    "LeaderboardApiPlayer",
    "LeaderboardEventData",
    "LeaderboardsApiResponse",
    "NewSessionResponse",
    "NewSessionServices",
    "Service",
    "Services",
    "api_base_url",
    "boogiestats_api_base_url",
    "compact_f32_text",
    "classify_qr_login_ws_message",
    "check_connection",
    "connection_error_from_network_error",
    "connection_status_from_new_session",
    "generate_qr_login_uuid",
    "manual_qr_url",
    "new_session_url",
    "fetch_player_leaderboards",
    "player_leaderboards_url",
    "probe_connection",
    "primary_api_base_url",
    "qr_base_url",
    "qr_login_url",
    "qr_login_uuid_message",
    "qr_login_ws_url",
    "run_qr_login_session",
    "score_submit_url",
    "service_name",
    "services_from_new_session",
    "submit_score_request",
];

const GROOVESTATS_PROTOCOL_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const LOBBY_DATA_SYMBOLS: &[&str] = &[
    "ConnectionState",
    "EVENT_CLIENT_DISCONNECTED",
    "EVENT_CREATE_LOBBY",
    "EVENT_JOIN_LOBBY",
    "EVENT_LEAVE_LOBBY",
    "EVENT_LOBBY_LEFT",
    "EVENT_LOBBY_SEARCHED",
    "EVENT_LOBBY_STATE",
    "EVENT_RESPONSE_STATUS",
    "EVENT_SEARCH_LOBBY",
    "EVENT_SELECT_SONG",
    "EVENT_UPDATE_MACHINE",
    "InboundEnvelope",
    "JoinedLobby",
    "LobbyInboundEffect",
    "LobbyInboundParseError",
    "LobbyJudgments",
    "LobbyLeftData",
    "LobbyMachinePlayer",
    "LobbyMachineState",
    "LobbyPlayer",
    "LobbySocket",
    "LobbySocketError",
    "LobbySearchedData",
    "LobbySongInfo",
    "LobbyStateData",
    "LobbyStatePlayerData",
    "LOBBY_PASSWORD_MAX_LEN",
    "LOBBY_SERVICE_URL",
    "MachinePlayerStats",
    "OutboundEnvelope",
    "PublicLobby",
    "PublicLobbyData",
    "ResponseStatus",
    "ResponseStatusData",
    "Snapshot",
    "close_lobby_socket",
    "connect_lobby_socket",
    "create_lobby_text",
    "flush_lobby_socket",
    "is_transient_lobby_socket_error",
    "joined_lobby_from_state",
    "join_lobby_text",
    "leave_lobby_text",
    "lobby_left_clears_joined",
    "lobby_machine_player",
    "lobby_machine_state_value",
    "lobby_profile_name",
    "normalize_lobby_password",
    "outbound_event_text",
    "parse_inbound_text",
    "public_lobbies_from_search",
    "read_lobby_text",
    "response_status_clears_joined",
    "response_status_from_data",
    "search_lobby_text",
    "select_song_text",
    "send_lobby_ping",
    "send_lobby_text",
    "update_machine_text",
];

const LOBBY_DATA_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const DOWNLOAD_PROTOCOL_SYMBOLS: &[&str] = &[
    "DownloadSnapshot",
    "DownloadZipError",
    "UnlockCache",
    "UnlockCacheFile",
    "cache_has_destination",
    "download_zip_to_path",
    "itl_unlock_pack_ini_content",
    "mime_token",
    "sanitize_pack_name",
];

const DOWNLOAD_PROTOCOL_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const NET_TRANSPORT_ERROR_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const NET_RESPONSE_BODY_SCAN_DIRS: &[&str] = &[
    "crates/deadsync-online",
    "crates/deadsync-shell/src/app",
    "src/config",
    "src/game",
    "crates/deadsync-theme-simply-love/src/screens",
    "tests",
];

const GAME_TRANSPORT_CRATES: &[&str] = &["deadlib_net", "deadlib_websocket", "tungstenite", "ureq::"];

const NOTESKIN_CRATE_FORBIDDEN_TOKENS: &[&str] = &[
    "deadlib_platform",
    "deadlib_present",
    "deadlib_render",
    "crate::assets",
    "crate::config",
    "crate::game",
    "crate::screens",
    "TextureKeyHandle",
    "INVALID_TEXTURE_HANDLE",
];

const NOTEFIELD_CRATE_FORBIDDEN_TOKENS: &[&str] = &[
    "deadsync-assets",
    "deadsync_assets",
    "deadsync_assets::noteskin",
    "deadsync::game::parsing::noteskin",
    "deadsync-theme",
    "deadsync_theme",
    "deadsync-shell",
    "deadsync_shell",
    "deadsync-config",
    "deadsync_config",
    "deadsync-profile",
    "deadsync_profile",
    "deadsync-online",
    "deadsync_online",
    "deadsync-simfile",
    "deadsync_simfile",
    "deadlib-renderer",
    "deadlib_renderer",
    "deadlib-render-backend-",
    "deadlib_render_backend_",
    "deadlib-video",
    "deadlib_video",
    "deadsync-input-fsr",
    "deadsync_input_fsr",
    "deadlib-input-native",
    "deadlib_input_native",
    "deadsync-input =",
    "deadsync_input::",
    "deadsync-audio",
    "deadsync_audio",
    "deadsync-audio-stream",
    "deadsync_audio_stream",
    "deadlib-platform",
    "deadlib_platform",
    "deadsync-smx",
    "deadsync_smx",
    "deadsync-lights",
    "deadsync_lights",
    "deadsync-updater",
    "deadsync_updater",
    "rfd",
    "winit",
    "std::fs",
    "std::net",
    "std::process",
    "Instant::now",
];

const CONTRACT_CRATE_FORBIDDEN_TOKENS: &[&str] = &[
    "deadsync-assets",
    "deadsync_assets",
    "deadsync-audio",
    "deadsync_audio",
    "deadsync-config",
    "deadsync_config",
    "deadsync-gameplay",
    "deadsync_gameplay",
    "deadsync-notefield",
    "deadsync_notefield",
    "deadsync-online",
    "deadsync_online",
    "deadsync-profile",
    "deadsync_profile",
    "deadsync-simfile",
    "deadsync_simfile",
    "deadsync-theme-simply-love",
    "deadsync_theme_simply_love",
    "deadsync-theme-",
    "deadsync_theme_",
    "deadsync-shell",
    "deadsync_shell",
    "deadlib-renderer",
    "deadlib_renderer",
    "deadlib-render-backend-",
    "deadlib_render_backend_",
    "deadlib-video",
    "deadlib_video",
    "deadlib-input-native",
    "deadlib_input_native",
    "deadsync-audio-stream",
    "deadsync_audio_stream",
    "deadlib-platform",
    "deadlib_platform",
    "deadsync-smx",
    "deadsync_smx",
    "deadsync-lights",
    "deadsync_lights",
    "deadsync-updater",
    "deadsync_updater",
    "rfd",
    "winit",
    "std::fs",
    "std::net",
    "std::process",
];

const THEME_SOURCE_DIRS: &[&str] = &[
    "crates/deadsync-theme/src",
    "crates/deadsync-theme-simply-love/src",
];

#[test]
fn theme_sources_do_not_import_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    let mut failures = Vec::new();

    for dir in THEME_SOURCE_DIRS {
        files.extend(rust_files(&root.join(dir)));
    }
    for crate_name in ["deadsync-theme", "deadsync-theme-simply-love"] {
        files.push(root.join("crates").join(crate_name).join("Cargo.toml"));
    }

    for file in files {
        let text = read_source(&file).expect("theme crate file should be readable");
        for token in ["deadsync-shell", "deadsync_shell"] {
            if text.contains(token) {
                failures.push(format!("{}: {token}", rel_path(&root, &file)));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "theme sources must consume lower-layer contracts, not deadsync-shell:\n{}",
        failures.join("\n")
    );
}

#[test]
fn game_upward_dependencies_do_not_grow() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let game_dir = root.join("src/game");
    let baseline = baseline_map();
    let mut failures = Vec::new();

    for file in rust_files(&game_dir) {
        let text = read_source(&file).expect("source file should be readable");
        let rel = rel_path(&root, &file);

        for target in ["assets", "config", "engine", "screens", "app"] {
            let count = count_game_upward_refs(&text, target);
            let allowed = baseline
                .get(&(rel.clone(), target.to_owned()))
                .copied()
                .unwrap_or(0);

            if count > allowed {
                failures.push(format!(
                    "{rel} references crate::{target} {count} times, baseline is {allowed}"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "game layer gained upward dependencies:\n{}",
        failures.join("\n")
    );
}

#[test]
fn game_layer_does_not_import_transport_crates() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let game_dir = root.join("src/game");
    let mut failures = Vec::new();

    for file in rust_files(&game_dir) {
        let text = read_source(&file).expect("source file should be readable");
        let rel = rel_path(&root, &file);
        for token in GAME_TRANSPORT_CRATES {
            let count = text.match_indices(token).count();
            if count != 0 {
                failures.push(format!(
                    "{rel} references transport crate token {token} {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "game layer should depend on deadsync-online DTO/client APIs, not raw transport crates:\n{}",
        failures.join("\n")
    );
}

#[test]
fn noteskin_crate_stays_renderer_and_app_independent() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = rust_files(&root.join("crates/deadsync-noteskin/src"));
    files.push(root.join("crates/deadsync-noteskin/Cargo.toml"));
    let mut failures = Vec::new();

    for file in files {
        let text = read_source(&file).expect("noteskin crate file should be readable");
        let rel = rel_path(&root, &file);
        for token in NOTESKIN_CRATE_FORBIDDEN_TOKENS {
            let count = text.match_indices(token).count();
            if count != 0 {
                failures.push(format!(
                    "{rel} references forbidden token {token} {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "deadsync-noteskin must stay renderer/app independent:\n{}",
        failures.join("\n")
    );
}

#[test]
fn notefield_crate_stays_independent_of_themes_and_runtime() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crate_dir = root.join("crates/deadsync-notefield");
    let mut files = rust_files(&crate_dir.join("src"));
    files.push(crate_dir.join("Cargo.toml"));
    let mut failures = Vec::new();

    for file in files {
        let text = read_source(&file).expect("notefield crate file should be readable");
        let rel = rel_path(&root, &file);
        for token in NOTEFIELD_CRATE_FORBIDDEN_TOKENS {
            let count = text.match_indices(token).count();
            if count != 0 {
                failures.push(format!(
                    "{rel} references forbidden token {token} {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "deadsync-notefield must consume engine and game-owned data only:\n{}",
        failures.join("\n")
    );
}

#[test]
fn generic_theme_contract_stays_runtime_independent() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crate_dir = root.join("crates/deadsync-theme");
    let mut files = rust_files(&crate_dir.join("src"));
    files.push(crate_dir.join("Cargo.toml"));
    let mut failures = Vec::new();

    for file in files {
        let text = read_source(&file).expect("contract crate file should be readable");
        let rel = rel_path(&root, &file);
        let owns_app_requests = matches!(rel.as_str(),
            "crates/deadsync-theme/src/app_requests.rs" | "crates/deadsync-theme/Cargo.toml");
        for token in CONTRACT_CRATE_FORBIDDEN_TOKENS {
            if owns_app_requests && matches!(*token,
                "deadsync-config" | "deadsync_config" | "deadsync-gameplay" | "deadsync_gameplay"
                | "deadsync-online" | "deadsync_online" | "deadsync-profile" | "deadsync_profile"
                | "deadsync-simfile" | "deadsync_simfile"
                | "deadlib-platform" | "deadlib_platform")
            {
                // The request protocol names the owning crates' data types.
                continue;
            }
            let count = text.match_indices(token).count();
            if count != 0 {
                failures.push(format!(
                    "{rel} references runtime or concrete-theme token {token} {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "the generic theme contract must not depend on concrete themes or runtime backends:\n{}",
        failures.join("\n")
    );
}

#[test]
fn generic_runtime_requests_stay_backend_neutral() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract = read_source(root.join("crates/deadsync-theme/src/runtime.rs"))
        .expect("generic runtime-request contract should be readable");
    let concrete =
        read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
            .expect("shared runtime requests should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");
    let audio = read_source(root.join("crates/deadsync-shell/src/app/audio_requests.rs"))
        .expect("shell audio executor should be readable");

    for definition in [
        "pub enum AudioRequest",
        "pub enum AudioVolumeTarget",
        "SetVolume {",
        "PrewarmReplayGain(Vec<PathBuf>)",
        "pub enum PlatformRequest",
        "pub enum RevealPathKind",
        "pub struct GraphicsRequest",
        "pub enum RendererChoice",
        "pub enum DisplayModeChoice",
        "pub enum FullscreenChoice",
        "pub enum PresentPolicyChoice",
    ] {
        assert!(
            contract.contains(definition),
            "generic runtime-request contract is missing {definition}"
        );
    }
    for runtime_type in [
        "deadlib_render",
        "deadsync_config",
        "deadsync_audio_stream",
        "deadlib_platform",
        "BackendType",
        "PresentModePolicy",
        "app_config::DisplayMode",
    ] {
        assert!(
            !contract.contains(runtime_type),
            "generic runtime-request contract exposes runtime type {runtime_type}"
        );
    }
    for wrapper in [
        "Audio(AudioRequest)",
        "Media(MediaRequest)",
        "Content(ContentRequest)",
        "Profile(ProfileRequest)",
        "Online(OnlineRequest)",
        "Graphics(GraphicsRequest)",
        "Platform(PlatformRequest)",
        "Sync(SyncRequest)",
        "Config(ConfigRequest)",
        "Hardware(HardwareRequest)",
        "Debug(DebugRequest)",
        "Updater(UpdaterRequest)",
    ] {
        assert!(
            concrete.contains(wrapper),
            "shared runtime request is missing generic wrapper {wrapper}"
        );
    }
    for concrete_type in [
        "BackendType",
        "PresentModePolicy",
        "app_config::DisplayMode",
    ] {
        assert!(
            !concrete.contains(concrete_type),
            "shared runtime request still exposes concrete graphics type {concrete_type}"
        );
    }
    for category in [
        "Audio", "Media", "Content", "Profile", "Online", "Graphics", "Platform", "Sync", "Config",
        "Hardware", "Debug", "Updater",
    ] {
        assert!(
            shell.contains(&format!("RuntimeRequest::{category}(")),
            "shell runtime executor is missing the {category} request category"
        );
    }
    assert!(
        shell.contains("RuntimeRequest::Audio(request)")
            && shell.contains("audio_requests::execute(&mut self.audio, &self.ui_sfx, request)")
            && audio.contains("AudioRequest::PlaySfx(path)")
            && audio.contains("sounds.play(audio, path)")
            && audio.contains("AudioRequest::PlayScreenSfxPath(path)")
            && audio.contains("AudioRequest::PrewarmReplayGain(paths)")
            && audio.contains("deadsync_audio_replaygain::prewarm_paths(")
            && shell.contains("RuntimeRequest::Graphics(request)")
            && shell.contains("self.handle_graphics_change(request, event_loop)")
            && shell.contains("RuntimeRequest::Platform(request)")
            && shell.contains("execute_platform_request(&self.dirs, request)")
            && shell.contains("RuntimeRequest::Updater(request)")
            && shell.contains("updater::execute(request, &self.dirs)"),
        "shell must execute generic and grouped runtime requests"
    );
}

#[test]
fn replaygain_prewarm_execution_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let select_music = read_source(theme.join("src/screens/select_music.rs"))
        .expect("SelectMusic source should be readable");
    let theme_manifest =
        read_source(theme.join("Cargo.toml")).expect("theme manifest should be readable");
    let shell_manifest = read_source(root.join("crates/deadsync-shell/Cargo.toml"))
        .expect("shell manifest should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/audio_requests.rs"))
        .expect("shell audio executor should be readable");

    assert!(
        !select_music.contains("deadsync_audio_replaygain"),
        "SelectMusic must emit a neutral prewarm request instead of executing ReplayGain"
    );
    assert!(
        !theme_manifest.contains("deadsync-audio-replaygain ="),
        "the concrete theme must not depend on the ReplayGain runtime service"
    );
    assert!(
        shell_manifest.contains("deadsync-audio-replaygain =")
            && shell.contains("AudioRequest::PrewarmReplayGain(paths)")
            && shell.contains("deadsync_audio_replaygain::Priority::Background"),
        "shell must own background ReplayGain prewarm execution"
    );
}

#[test]
fn select_music_sync_analysis_execution_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let theme_manifest = read_source(theme.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    // Graph orientation was already part of configuration; analysis remains shell-owned.
    for file in production_rust_files(&theme.join("src")) {
        let source = production_source(&file)
            .replace("deadsync_config::null_or_die::", "")
            .replace("config::null_or_die::", "")
            .replace("null_or_die::GraphOrientation", "")
            .replace("use null_or_die::*;", "");
        assert!(
            !source.contains("null_or_die::"),
            "{} imports analysis machinery",
            file.display()
        );
    }
    let theme_sync = theme.join("src/screens/components/select_music/sync_analysis.rs");
    let pack_sync = read_source(theme.join("src/screens/pack_sync.rs"))
        .expect("Pack Sync UI should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("shared runtime requests should be readable");
    let shell_manifest = read_source(root.join("crates/deadsync-shell/Cargo.toml"))
        .expect("shell manifest should be readable");
    let shell_sync = read_source(root.join("crates/deadsync-shell/src/sync_analysis.rs"))
        .expect("shell sync-analysis service should be readable");

    assert!(
        !theme_manifest.contains("deadlib-audio-decode"),
        "Simply Love must not depend on audio decode; sync analysis is shell-owned"
    );
    assert!(
        !effects.contains("null_or_die::")
            && !effects.contains("BiasStreamEvent")
            && !effects.contains("BiasEstimateWithPlot"),
        "sync events must expose plain request data"
    );
    for dto in [
        "pub enum SyncStreamEvent",
        "pub struct SyncSongResult",
        "pub struct SyncPlotView",
    ] {
        assert!(
            effects.contains(dto),
            "Simply Love sync boundary is missing neutral DTO {dto}"
        );
    }
    assert!(
        !theme_sync.exists(),
        "the retired theme-side sync-analysis executor must be deleted"
    );
    assert!(
        !pack_sync.contains("std::thread::spawn")
            && !pack_sync.contains("deadlib_audio_decode")
            && !pack_sync.contains("analyze_song_chart_stream"),
        "Pack Sync must retain UI state without owning analysis workers or decoding"
    );
    assert!(
        effects.contains("StartAnalysis") && effects.contains("CancelAnalysis"),
        "Simply Love must express sync-analysis start and cancel as runtime intent"
    );
    assert!(
        shell_manifest.contains("deadlib-audio-decode")
            && shell_manifest.contains("null-or-die")
            && shell_sync.contains("use deadlib_audio_decode as decode")
            && shell_sync.contains("use null_or_die::")
            && shell_sync.contains("fn sync_stream_event")
            && shell_sync.contains("fn sync_song_result")
            && shell_sync.contains("fn analyze_song_chart_stream")
            && shell_sync.contains("std::thread::spawn")
            && shell_sync.contains("pub(crate) struct Service"),
        "shell must own sync-analysis decoding, execution, workers, and polling"
    );
}

#[test]
fn pack_sync_runtime_state_is_explicit_and_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let overlay = read_source(theme.join("src/screens/pack_sync.rs"))
        .expect("Pack Sync overlay should be readable");
    let options = read_source(theme.join("src/screens/options/pack_sync.rs"))
        .expect("Options Pack Sync source should be readable");
    let select_music = read_source(theme.join("src/screens/select_music/pack_sync.rs"))
        .expect("Select Music Pack Sync source should be readable");
    let views = read_source(theme.join("src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let shell_select_music =
        read_source(root.join("crates/deadsync-shell/src/select_music.rs"))
            .expect("shell Select Music adapter should be readable");

    for direct_access in [
        "config::runtime::get(",
        "deadsync_profile::compat",
        "profile::get(",
        "profile::get_session_play_style",
    ] {
        assert!(
            !overlay.contains(direct_access) && !options.contains(direct_access),
            "Pack Sync still reads runtime state through {direct_access}"
        );
    }
    assert!(
        overlay.contains("confidence_percent: u8")
            && overlay.contains("navigation: NavigationPolicy")
            && overlay.contains("three_key_menu_action_enabled")
            && options.contains("state.pack_sync.target_chart_type.as_str()")
            && options.contains("confidence_percent(state)")
            && options.contains("navigation_policy(state)")
            && select_music.contains("state.sync_confidence_percent")
            && select_music.contains("state.policy.three_key_navigation"),
        "Pack Sync must consume explicit confidence, navigation, and chart policy"
    );
    assert!(
        views.contains("pub struct OptionsPackSyncView")
            && views.contains("pub target_chart_type: String")
            && shell.contains("fn options_pack_sync_view() -> OptionsPackSyncView")
            && shell.contains("profile::get_session_play_style()")
            && shell_select_music.contains("three_key_navigation: config.three_key_navigation"),
        "shell must prepare Pack Sync profile and Select Music navigation state"
    );
}

#[test]
fn overscan_runtime_and_persistence_are_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/overscan_adjustment.rs"),
    )
    .expect("Overscan Adjustment source should be readable");
    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell_nav = read_source(root.join("crates/deadsync-shell/src/app/screen_nav.rs"))
        .expect("shell navigation should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");

    for direct_access in [
        "crate::config",
        "config::runtime::get(",
        "config::runtime_update::update_overscan",
    ] {
        assert!(
            !screen.contains(direct_access),
            "Overscan Adjustment still owns runtime config access through {direct_access}"
        );
    }
    assert!(
        views.contains("pub struct OverscanAdjustmentView")
            && screen.contains("view: OverscanAdjustmentView")
            && effects.contains("Overscan {")
            && screen.contains("SimplyLoveConfigRequest::Overscan"),
        "Overscan Adjustment must consume a prepared view and emit a typed commit"
    );
    assert!(
        shell_nav.contains("fn overscan_view() -> OverscanAdjustmentView")
            && shell_nav.contains("config.center_image_translate_x")
            && shell_nav.contains("config.center_image_add_height")
            && shell.contains("ConfigRequest::Overscan {")
            && contains_rust(
                &shell,
                "config::runtime_update::update_overscan(translate_x, translate_y, add_width, add_height,);
                 space::set_overscan(translate_x, translate_y, add_width, add_height);",
            ),
        "shell must prepare, persist, and apply confirmed overscan adjustments"
    );
}

#[test]
fn pad_config_fsr_policy_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/pad_config.rs"),
    )
    .expect("Pad Config source should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/smx_runtime.rs"))
        .expect("shell SMX runtime should be readable");

    for direct_access in [
        "config::runtime::get()",
        "config::runtime::get()",
        ".use_fsrs",
    ] {
        assert!(
            !screen.contains(direct_access),
            "Pad Config still reads FSR policy through {direct_access}"
        );
    }
    assert!(
        screen.contains("fsr_enabled: bool")
            && screen.contains("pub const fn set_fsr_enabled")
            && screen.matches("if !state.fsr_enabled").count() == 2,
        "Pad Config input and presentation must share prepared FSR policy"
    );
    assert!(
        shell.matches("pad_config::set_fsr_enabled").count() == 2
            && shell.contains("policy.use_fsrs")
            && shell.contains("select_music_state.pad_config_overlay"),
        "shell must refresh FSR policy for the full screen and Select Music overlay"
    );
}

#[test]
fn manage_local_profiles_import_execution_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let theme_manifest = read_source(theme.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    let screen = read_source(theme.join("src/screens/manage_local_profiles.rs"))
        .expect("Manage Local Profiles should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("shared requests should be readable");
    let profile_picker =
        production_source(&root.join("crates/deadsync-theme/src/profile_picker.rs"));
    let shell_manifest = read_source(root.join("crates/deadsync-shell/Cargo.toml"))
        .expect("shell manifest should be readable");
    let shell_service =
        read_source(root.join("crates/deadsync-shell/src/profile_import.rs"))
            .expect("shell profile-import service should be readable");
    let shell_profiles =
        read_source(root.join("crates/deadsync-shell/src/local_profiles.rs"))
            .expect("shell local-profile adapter should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");

    assert!(
        !theme_manifest.contains("deadsync-import =") && !screen.contains("deadsync_import"),
        "Simply Love must consume neutral import DTOs instead of deadsync-import types"
    );
    for runtime in [
        "detect_itg_local_profiles",
        "detect_itg_profiles_from_game_dir",
        "import_itg_profile_dir",
        "std::thread::spawn",
        "std::fs::canonicalize",
        "rfd::FileDialog",
        "folder_dialog::pick_folder",
        "profile::scan_local_profiles",
        "profile::create_local_profile",
        "profile::rename_local_profile",
        "profile::set_default_profile_for_side",
        "profile::delete_local_profile",
        "profile::default_local_profile_id_for_side",
    ] {
        assert!(
            !screen.contains(runtime),
            "Manage Local Profiles still executes shell runtime token {runtime}"
        );
    }
    for contract in [
        "pub struct ManageLocalProfilesView",
        "pub struct LocalProfileView",
    ] {
        assert!(profile_picker.contains(contract), "local-profile view is missing {contract}");
    }
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    for contract in [
        "CreateLocalProfile",
        "RenameLocalProfile",
        "SetDefaultLocalProfile",
        "DeleteLocalProfile",
        "DiscoverItgProfiles",
        "BrowseItgProfiles",
        "StartItgProfileImport",
        "CancelItgProfileImport",
    ] {
        assert!(
            profile_requests.contains(contract),
            "profile request boundary is missing {contract}"
        );
    }
    for contract in [
        "pub enum LocalProfileEvent",
        "pub struct ItgProfileCandidate",
        "pub struct ItgImportSummary",
        "pub enum ProfileImportEvent",
    ] {
        assert!(
            effects.contains(contract),
            "Simply Love profile-import boundary is missing {contract}"
        );
    }
    assert!(
        shell_manifest.contains("deadsync-import =")
            && shell_service.contains("pub(crate) struct Service")
            && shell_service.contains("detect_itg_local_profiles")
            && shell_service.contains("detect_itg_profiles_from_game_dir")
            && shell_service.contains("import_itg_profile_dir")
            && shell_service.contains("deadlib_platform::folder_dialog::pick_folder")
            && shell_app.contains("self.profile_import.poll()")
            && shell_app.contains("manage_local_profiles::apply_import_events")
            && shell_profiles.contains("pub fn view() -> ManageLocalProfilesView")
            && shell_profiles.contains("profile::scan_local_profiles()")
            && shell_profiles.contains("pub fn create(")
            && shell_profiles.contains("pub fn rename(")
            && shell_profiles.contains("pub fn set_default(")
            && shell_profiles.contains("pub fn delete("),
        "shell must own local-profile discovery, mutations, import workers, native browsing, and event polling"
    );
}

#[test]
fn shared_profile_picker_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love/src");
    let picker = read_source(theme.join("screens/components/shared/profile_boxes.rs"))
        .expect("profile picker should be readable");
    let catalog = read_source(root.join("crates/deadsync-profile/src/picker.rs"))
        .expect("game profile catalog should be readable");
    let views =
        read_source(theme.join("views.rs")).expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/local_profiles.rs"))
        .expect("shell local-profile adapter should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let select_music = read_source(theme.join("screens/select_music.rs"))
        .expect("Select Music should be readable");
    let shell_input = production_source(&root.join("crates/deadsync-shell/src/app/input_routing.rs"));

    for runtime in [
        "deadsync_profile::compat",
        "deadsync_online::score_compat",
        "profile::scan_local_profiles",
        "profile::local_profile_dir_for_id",
        "profile::get_session_play_style",
        "profile::get_default_profile_for_side",
        "profile::get_active_profile_for_side",
        "config::runtime::get()",
        "SimpleIni",
    ] {
        assert!(
            !picker.contains(runtime),
            "shared profile picker still executes runtime token {runtime}"
        );
    }
    assert!(
        catalog.contains("pub struct ProfilePickerView")
            && catalog.contains("pub struct ProfilePickerEntryView")
            && views.contains("pub profile_picker: ProfilePickerView")
            && shell.contains("use deadsync_profile::picker::")
            && shell.contains("pub fn picker_view() -> ProfilePickerView")
            && shell.contains("profile::scan_local_profiles()")
            && shell.contains("total_songs_played_for_profile")
            && shell.contains("deadlib_platform::ini::borrowed_ini_sections")
            && select_music.contains("profile_picker: state.profile_picker.clone()")
            && shell_app.contains("select_music::sync_profile_picker("),
        "shell must prepare and Select Music must retain the shared profile-picker catalog"
    );
    assert!(shell_app.contains("<ActiveTheme as ThemeProfilePicker>::ProfilePickerState"));
    assert!(shell_app.contains("ActiveTheme::init_profile_picker("));
    assert!(shell_app.contains("ActiveTheme::push_profile_picker_actors("));
    assert!(shell_app.contains("ActiveTheme::with_profile_picker_view("));
    assert!(picker.contains("state.seats.start(side, choices)"));
    assert!(picker.contains("state.seats.back(side)"));
    assert!(shell_input.contains("ActiveTheme::handle_profile_picker_input("));
    assert!(!shell_app.contains("select_profile::"));
    assert!(!shell_input.contains("select_profile::"));
}

#[test]
fn practice_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love/src");
    let practice =
        read_source(theme.join("screens/practice.rs")).expect("Practice should be readable");
    let views =
        read_source(theme.join("views.rs")).expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/gameplay_runtime.rs"))
        .expect("shell gameplay runtime should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let loading = read_source(root.join("crates/deadsync-shell/src/app/lua_loading.rs"))
        .expect("shell Lua loading completion should be readable");
    let editor = production_source(&root.join("crates/deadsync-gameplay/src/practice/editor.rs"));
    let session = production_source(&root.join("crates/deadsync-gameplay/src/practice/session.rs"));
    let stage_host = production_source(&root.join("crates/deadsync-assets/src/gameplay_stage.rs"));

    for runtime in [
        "deadsync_profile::compat",
        "profile::gameplay_hud_snapshot",
        "profile::set_session_music_rate",
        "config::runtime::get()",
    ] {
        assert!(
            !practice.contains(runtime),
            "Practice still executes runtime token {runtime}"
        );
    }
    assert!(
        views.contains("pub struct PracticeRuntimeView")
            && practice.contains("hud: profile_data::GameplayHudSnapshot")
            && practice.contains("pub type State = PracticeHost<")
            && practice.contains("SimplyLoveProfileRequest::SetMusicRate")
            && editor.contains("GameplayAudioCommand::SetMusicRate")
            && editor.contains("PracticeEditorFeedback::PersistMusicRate")
            && session.contains("PracticeEditorFeedback::PersistMusicRate(rate) => rates.push(rate)")
            && shell.contains("pub(crate) fn practice_init(")
            && shell.contains("editor: PracticeEditorConfig")
            && !shell.contains("PracticeRuntimeView")
            && shell.contains("hud: hud.clone()")
            && shell_app.contains("init: practice_init")
            && contains_rust(&loading, "crate::gameplay_runtime::prepare_practice(gs, finish.init, practice::PracticePresentation::new_mounted,")
            && stage_host.contains("let mut session = PracticeSession::new(")
            && stage_host.contains("session.snap_display_to_cursor(")
            && shell.contains("gameplay.into_practice(init.editor,")
            && shell.contains("present(stage, presentation, init.hud)"),
        "shell must prepare Practice policy/HUD state and execute game-decided rate persistence"
    );
    for handoff in [
        "state.session.on_enter(&mut state.gameplay.stage.gameplay)",
        "state.session.update(",
        "state.session.handle_input(",
        "state.session.handle_raw_key(",
        "state.session.restore(&state.gameplay.stage.gameplay, snapshot.editor)",
        "view: state.presentation.edit_snapshot()",
        "state.presentation.restore_edit_snapshot(snapshot.view)",
        "state.presentation.apply_view_request(request)",
        "PracticeViewRequest::Navigate(PracticeDestination::PlayerOptions)",
        "ThemeEffect::Navigate(Screen::PlayerOptions)",
        "ThemeEffect::Navigate(Screen::SelectMusic)",
        "let rates = state.session.drain_music_rates();",
        "profile::set_session_music_rate(rate)",
        "state.presentation.append_effects(effects)",
        "effects.extend(navigation)",
    ] {
        assert!(contains_rust(&shell, handoff), "missing Practice handoff {handoff}");
    }
    for compatibility in [
        "practice::on_enter(",
        "practice::advance(",
        "practice::process_input(",
        "practice::process_key(",
        "practice::with_session(",
        "state.menu_open()",
    ] {
        assert!(!shell.contains(compatibility));
    }
    let live = shell
        .split_once("pub(crate) fn update_practice")
        .and_then(|(_, rest)| rest.split_once("pub(crate) fn push_actors"))
        .expect("shell must keep a live Practice adapter")
        .0;
    assert!(contains_rust(live, "Q: PracticeLivePresentation<P>"));
    for concrete in ["state: &mut PracticeState", "practice::", "SimplyLove", "ActiveTheme"] {
        assert!(!live.contains(concrete), "live Practice still requires {concrete}");
    }
    assert!(stage_host.contains("pub trait PracticeLivePresentation<P>"));
    assert!(!shell.contains("ProfileRequest::SetMusicRate"));
}

#[test]
fn shared_session_components_use_prepared_screen_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screens = root.join("crates/deadsync-theme-simply-love/src/screens");
    let mode_pads = read_source(screens.join("components/shared/mode_pads.rs"))
        .expect("mode pads should be readable");
    let lobby_hud = read_source(screens.join("components/shared/lobby_hud.rs"))
        .expect("lobby HUD should be readable");
    let gameplay_stats = read_source(screens.join("components/gameplay/gameplay_stats.rs"))
        .expect("gameplay stats should be readable");

    for (name, source) in [
        ("mode pads", mode_pads.as_str()),
        ("lobby HUD", lobby_hud.as_str()),
        ("gameplay stats", gameplay_stats.as_str()),
    ] {
        assert!(
            !source.contains("deadsync_profile::compat")
                && !source.contains("profile::get_session"),
            "{name} still reads the profile-session runtime"
        );
    }
    assert!(
        mode_pads.contains("pub fn build(play_style: PlayStyle, joined: [bool; 2])")
            && lobby_hud.contains("pub joined_sides: [bool; 2]")
            && lobby_hud.contains("pub player_side: PlayerSide")
            && gameplay_stats.contains("gameplay_screen::runtime_profile_side(state, 0)"),
        "shared components must consume explicit prepared session values"
    );
}

#[test]
fn options_score_import_execution_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let score_import = read_source(theme.join("src/screens/options/score_import.rs"))
        .expect("Simply Love score-import UI should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("shared requests should be readable");
    let shell_service = read_source(root.join("crates/deadsync-shell/src/score_import.rs"))
        .expect("shell score-import service should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");

    for runtime in [
        "import_scores_for_profile",
        "ScoreImportProgress",
        "ScoreBulkImportSummary",
        "std::thread::spawn",
        "std::sync::mpsc",
        "AtomicBool",
    ] {
        assert!(
            !score_import.contains(runtime),
            "Simply Love score-import UI still owns runtime token {runtime}"
        );
    }
    for contract in [
        "pub struct ScoreImportProfile",
        "pub struct ScoreImportRequest",
        "pub struct ScoreImportProgress",
        "pub struct ScoreImportSummary",
        "pub enum ScoreImportEvent",
        "StartScoreImport",
        "CancelScoreImport",
    ] {
        assert!(
            effects.contains(contract),
            "Simply Love score-import boundary is missing {contract}"
        );
    }
    assert!(
        score_import.contains("apply_score_import_event")
            && score_import.contains("StartScoreImport")
            && shell_service.contains("pub(crate) struct Service")
            && shell_service.contains("scores::import_scores_for_profile")
            && shell_service.contains("std::thread::spawn")
            && shell_service.contains("mpsc::sync_channel")
            && shell_service.contains("AtomicBool")
            && shell_app.contains("self.score_import.poll()")
            && shell_app.contains("options::apply_score_import_events")
            && shell_app.contains("OnlineRequest::StartScoreImport")
            && shell_app.contains("OnlineRequest::CancelScoreImport"),
        "shell must own score-import execution, cancellation, conversion, and event polling"
    );
}

#[test]
fn options_song_pack_catalog_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut source = String::new();
    for file in rust_files(&options) {
        source.push_str(&read_source(file).expect("Options source should be readable"));
    }
    assert!(
        !source.contains("runtime_cache::get_song_cache") && !source.contains("get_song_cache()"),
        "Simply Love Options must consume the shell-prepared song-pack catalog"
    );
    assert!(
        source.contains("song_packs: Vec<OptionsSongPackView>")
            && source.contains("for pack in &state.song_packs"),
        "Options must retain the prepared catalog for score-import and Pack Sync UI"
    );

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(
        views.contains("pub struct OptionsSongPackView")
            && shell.contains("fn options_song_pack_view() -> Vec<OptionsSongPackView>")
            && shell.contains("deadsync_simfile::runtime_cache::get_song_cache()")
            && shell.contains("fn sync_options_song_packs(&mut self)")
            && shell.contains("deadsync_simfile::runtime_cache::song_cache_generation()")
            && source.contains("pub fn sync_song_packs"),
        "shell must prepare Options song-pack data from the runtime cache"
    );
}

#[test]
fn options_runtime_state_and_persistence_are_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut source = String::new();
    for file in rust_files(&options) {
        source.push_str(&read_source(file).expect("Options source should be readable"));
    }
    for forbidden in [
        "config::runtime::get(",
        "config::update_",
        "profile::scan_local_profiles",
        "profile::local_profile_dir_for_id",
        "profile::machine_default_noteskin",
        "profile::update_machine_default_noteskin",
        "SimpleIni",
    ] {
        assert!(
            !source.contains(forbidden),
            "Simply Love Options still owns runtime access {forbidden}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let runtime = read_source(root.join("crates/deadsync-shell/src/options_runtime.rs"))
        .expect("shell Options runtime adapter should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    let profile_executor = read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
        .expect("shell profile executor should be readable");
    assert!(
        views.contains("pub struct OptionsInitView")
            && source.contains("pub fn init(view: OptionsInitView)")
            && shell.contains("fn options_init_view(")
            && shell.contains("config: config::runtime::get()")
            && runtime.contains("profile::scan_local_profiles()")
            && runtime.contains("groovestats.ini")
            && runtime.contains("arrowcloud.ini")
            && effects.contains("pub enum OptionsConfigRequest")
            && effects.contains("Options(OptionsConfigRequest)")
            && profile_requests.contains("SetMachineDefaultScrollSpeed")
            && profile_requests.contains("SetMachineDefaultScroll")
            && profile_requests.contains("SetMachineDefaultBackgroundFilter")
            && profile_requests.contains("SetMachineDefaultNoteskin")
            && shell.contains("config_requests::execute_options(request, &mut self.input)")
            && profile_executor.contains("profile::update_machine_default_scroll_speed(")
            && profile_executor.contains("profile::update_machine_default_scroll(")
            && profile_executor.contains("profile::update_machine_default_background_filter(")
            && profile_executor.contains("profile::update_machine_default_noteskin(")
            && profile_executor.contains("config::runtime_update::update_machine_default_noteskin(")
            && profile_executor.contains("&machine_player_options_fallback()")
            && executor.contains("pub(super) fn execute_options")
            && executor.contains("profile::update_machine_default_light_brightness(")
            && executor.contains("config::runtime_update::update_smx_default_light_brightness(")
            && executor
                .contains("config::runtime_update::update_only_dedicated_menu_buttons(enabled)"),
        "shell must prepare Options runtime state and execute its typed persistence requests"
    );
}

#[test]
fn simply_love_options_graphics_uses_theme_graphics_contract() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut source = String::new();
    for file in rust_files(&options) {
        source.push_str(&read_source(file).expect("Options source should be readable"));
    }
    for forbidden in [
        "BackendType",
        "PresentModePolicy",
        "deadlib_platform::display",
        "deadlib_render::software_thread_choice_index",
        "deadlib_render::software_thread_from_choice",
        "config::runtime_update::update_software_renderer_threads",
    ] {
        assert!(
            !source.contains(forbidden),
            "Simply Love Options still exposes runtime graphics type {forbidden}"
        );
    }
    for contract in [
        "GraphicsOptionsView",
        "RendererChoice",
        "DisplayModeChoice",
        "PresentPolicyChoice",
        "GraphicsRequest",
    ] {
        assert!(
            source.contains(contract),
            "Simply Love Options is missing semantic graphics contract {contract}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    let runtime = read_source(root.join("crates/deadsync-theme/src/runtime.rs"))
        .expect("generic theme runtime contracts should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/graphics.rs"))
        .expect("shell graphics adapter should be readable");
    assert!(
        views.contains("pub struct GraphicsOptionsView")
            && views.contains("pub struct GraphicsMonitorView")
            && views.contains("pub software_threads: u8")
            && runtime.contains("pub fn thread_choice_index")
            && runtime.contains("pub fn thread_count_from_choice")
            && runtime.contains("pub software_threads: Option<u8>")
            && shell.contains("fn runtime_backend_type")
            && shell.contains("fn runtime_present_mode_policy")
            && shell.contains("fn theme_renderer_choice")
            && shell.contains("fn theme_present_policy")
            && shell.contains("pub(super) fn options_graphics_view()")
            && shell.contains(
                "config::runtime_update::update_software_renderer_threads(software_threads)"
            ),
        "shell must map semantic graphics choices to and from runtime types"
    );
}

#[test]
fn simply_love_options_audio_settings_use_theme_requests() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut source = String::new();
    for file in rust_files(&options) {
        source.push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::runtime_update::update_master_volume",
        "config::runtime_update::update_music_volume",
        "config::runtime_update::update_sfx_volume",
        "config::runtime_update::update_assist_tick_volume",
        "config::runtime_update::update_audio_output_device",
        "config::runtime_update::update_audio_output_mode",
        "config::runtime_update::update_linux_audio_backend",
        "config::runtime_update::update_audio_sample_rate",
        "config::runtime_update::update_mine_hit_sound",
        "config::runtime_update::update_global_offset",
        "config::runtime_update::update_rate_mod_preserves_pitch",
        "config::runtime_update::update_enable_replaygain",
    ] {
        assert!(
            !source.contains(direct_update),
            "Simply Love Options still persists audio volume through {direct_update}"
        );
    }
    for runtime_type in [
        "deadlib_audio_core::AudioOutputMode",
        "deadlib_audio::LinuxAudioBackend",
    ] {
        assert!(
            !source.contains(runtime_type),
            "Simply Love Options still maps runtime audio type {runtime_type}"
        );
    }
    for contract in [
        "AudioOptionsView",
        "AudioOutputModeChoice",
        "AudioVolumeTarget",
        "AudioRequest::SetVolume",
        "AudioRequest::SetOutputDevice",
        "AudioRequest::SetOutputMode",
        "AudioRequest::SetOutputBackend",
        "AudioRequest::SetSampleRate",
        "AudioRequest::SetMineHitSound",
        "AudioRequest::SetGlobalOffsetMillis",
        "AudioRequest::SetPreservePitch",
        "AudioRequest::SetReplayGain",
        "queue_volume_change",
    ] {
        assert!(
            source.contains(contract),
            "Simply Love Options is missing neutral audio contract {contract}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    for field in [
        "pub master_volume: u8",
        "pub music_volume: u8",
        "pub sfx_volume: u8",
        "pub assist_tick_volume: u8",
        "pub output_device: Option<u16>",
        "pub output_mode: crate::AudioOutputModeChoice",
        "pub selected_backend_name: String",
        "pub sample_rate_hz: Option<u32>",
        "pub preserve_pitch: bool",
        "pub replay_gain: bool",
    ] {
        assert!(views.contains(field), "audio view is missing {field}");
    }
    let shell = read_source(root.join("crates/deadsync-shell/src/app/audio_requests.rs"))
        .expect("shell audio executor should be readable");
    for executor in [
        "AudioVolumeTarget::Master => config::runtime_update::update_master_volume(percent)",
        "AudioVolumeTarget::Music => config::runtime_update::update_music_volume(percent)",
        "AudioVolumeTarget::Sfx => config::runtime_update::update_sfx_volume(percent)",
        "AudioVolumeTarget::AssistTick => config::runtime_update::update_assist_tick_volume(percent)",
        "AudioRequest::SetOutputDevice(device) => config::runtime_update::update_audio_output_device(device)",
        "AudioRequest::SetOutputMode(mode) => config::runtime_update::update_audio_output_mode(output_mode(mode))",
        "AudioRequest::SetSampleRate(rate) => config::runtime_update::update_audio_sample_rate(rate)",
        "AudioRequest::SetMineHitSound(enabled) => config::runtime_update::update_mine_hit_sound(enabled)",
        "config::runtime_update::update_global_offset(milliseconds as f32 / 1000.0)",
        "config::runtime_update::update_rate_mod_preserves_pitch(enabled)",
        "config::runtime_update::update_enable_replaygain(enabled)",
        "deadsync_audio_stream::set_audio_mix_levels(levels)",
        "audio.set_preserve_pitch_enabled(enabled)",
        "audio.set_replaygain_enabled(enabled)",
    ] {
        assert!(
            shell
                .split_whitespace()
                .collect::<String>()
                .replace("=>{", "=>")
                .contains(&executor.split_whitespace().collect::<String>()),
            "shell is missing {executor}"
        );
    }
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(
        shell.contains(
            "pub(super) fn options_view(audio: &deadsync_audio_stream::AudioControl) -> AudioOptionsView",
        ) && app.contains("audio_requests::options_view(&self.audio)")
            && !app.contains("fn audio_options_view()"),
        "shell audio view preparation should remain in the audio request module"
    );
}

#[test]
fn simply_love_select_music_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::update_show_select_music",
        "config::update_select_music",
        "config::runtime_update::update_translated_titles",
        "config::runtime_update::update_music_wheel_switch_speed",
        "config::update_sort_music_wheel_by_series",
        "config::runtime_update::update_allow_switch_profile_in_menu",
        "config::update_show_music_wheel",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists Select Music policy through {direct_update}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum SelectMusicConfigRequest")
            && effects.contains("SelectMusic(SelectMusicConfigRequest)")
            && options_source.contains("SimplyLoveSelectMusicConfigRequest::ShowBanners")
            && options_source.contains("SimplyLoveSelectMusicConfigRequest::ChartInfoMask")
            && shell.contains("config_requests::execute_select_music(request)")
            && executor.contains("pub(super) fn execute_select_music")
            && executor
                .contains("config::runtime_update::update_show_select_music_banners(enabled)")
            && executor.contains("config::runtime_update::update_select_music_chart_info_peak_nps"),
        "Select Music option values must cross a typed request and be persisted by shell"
    );
}

#[test]
fn simply_love_machine_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::runtime_update::update_machine_show_select_profile",
        "config::runtime_update::update_machine_show_select_color",
        "config::runtime_update::update_machine_show_select_style",
        "config::runtime_update::update_machine_preferred_style",
        "config::runtime_update::update_machine_show_select_play_mode",
        "config::runtime_update::update_machine_preferred_play_mode",
        "config::runtime_update::update_machine_font",
        "config::runtime_update::update_machine_bar_color",
        "config::runtime_update::update_machine_evaluation_style",
        "config::runtime_update::update_machine_show_eval_summary",
        "config::runtime_update::update_machine_nice_sound",
        "config::runtime_update::update_machine_show_name_entry",
        "config::runtime_update::update_machine_show_gameover",
        "config::runtime_update::update_menu_music",
        "config::runtime_update::update_visual_style",
        "config::runtime_update::update_srpg_variant",
        "config::runtime_update::update_machine_enable_replays",
        "config::runtime_update::update_machine_allow_per_player_global_offsets",
        "config::runtime_update::update_machine_pack_ini_offsets",
        "config::runtime_update::update_machine_default_sync_offset",
        "config::runtime_update::update_keyboard_features",
        "config::runtime_update::update_show_video_backgrounds",
        "config::runtime_update::update_random_background_mode",
        "config::runtime_update::update_show_version_overlay",
        "config::runtime_update::update_version_overlay_side",
        "config::runtime_update::update_write_current_screen",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists Machine policy through {direct_update}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum MachineConfigRequest")
            && effects.contains("Machine(MachineConfigRequest)")
            && options_source.contains("SimplyLoveMachineConfigRequest::ShowSelectProfile")
            && options_source.contains("SimplyLoveConfigRequest::PersistColor")
            && shell.contains("config_requests::execute_machine(request)")
            && executor.contains("pub(super) fn execute_machine")
            && executor
                .contains("config::runtime_update::update_machine_show_select_profile(enabled)")
            && executor.contains("config::runtime_update::update_write_current_screen(enabled)"),
        "Machine option values must cross typed requests and be persisted by shell"
    );
}

#[test]
fn simply_love_advanced_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::runtime_update::update_default_fail_type",
        "config::runtime_update::update_banner_cache",
        "config::runtime_update::update_cdtitle_cache",
        "config::runtime_update::update_song_parsing_threads",
        "config::runtime_update::update_cache_songs",
        "config::runtime_update::update_fastload",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists Advanced policy through {direct_update}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum AdvancedConfigRequest")
            && effects.contains("Advanced(AdvancedConfigRequest)")
            && options_source.contains("SimplyLoveAdvancedConfigRequest::DefaultFailType")
            && options_source.contains("SimplyLoveAdvancedConfigRequest::SongParsingThreads")
            && shell.contains("config_requests::execute_advanced(request)")
            && executor.contains("pub(super) fn execute_advanced")
            && executor.contains("config::runtime_update::update_default_fail_type(fail_type)")
            && executor.contains("config::runtime_update::update_song_parsing_threads(threads)"),
        "Advanced option values must cross typed requests and be persisted by shell"
    );
}

#[test]
fn simply_love_course_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::runtime_update::update_show_random_courses",
        "config::runtime_update::update_show_most_played_courses",
        "config::runtime_update::update_show_course_individual_scores",
        "config::runtime_update::update_autosubmit_course_scores_individually",
        "config::runtime_update::update_autosubmit_course_post_fail_passes",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists Course policy through {direct_update}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum CourseConfigRequest")
            && effects.contains("Course(CourseConfigRequest)")
            && options_source.contains("SimplyLoveCourseConfigRequest::ShowRandom")
            && options_source.contains("SimplyLoveCourseConfigRequest::AutosubmitIndividual")
            && options_source.contains("SimplyLoveCourseConfigRequest::AutosubmitPostFailPasses")
            && shell.contains("config_requests::execute_course(request)")
            && executor.contains("pub(super) fn execute_course")
            && executor.contains("config::runtime_update::update_show_random_courses(enabled)")
            && executor.contains(
                "config::runtime_update::update_autosubmit_course_scores_individually(enabled)"
            )
            && executor.contains(
                "config::runtime_update::update_autosubmit_course_post_fail_passes(enabled)"
            ),
        "Course option values must cross typed requests and be persisted by shell"
    );
}

#[test]
fn simply_love_gameplay_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    let input = read_source(options.join("input.rs"))
        .expect("Options input source should be readable");
    for direct_update in [
        "config::runtime_update::update_bg_brightness",
        "config::runtime_update::update_center_1player_notefield",
        "config::runtime_update::update_zmod_rating_box_text",
        "config::runtime_update::update_show_bpm_decimal",
        "config::runtime_update::update_gameplay_bpm_position",
        "config::runtime_update::update_delayed_back",
        "config::runtime_update::update_auto_screenshot_eval",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists Gameplay policy through {direct_update}"
        );
    }
    assert!(
        !input.contains("config::theme::GameplayBpmPosition"),
        "Simply Love Options input should emit neutral BPM placement instead of config types"
    );

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum GameplayConfigRequest")
            && effects.contains("Gameplay(GameplayConfigRequest)")
            && options_source.contains("SimplyLoveGameplayConfigRequest::BpmNearField")
            && options_source.contains("SimplyLoveGameplayConfigRequest::AutoScreenshotMask")
            && shell.contains("config_requests::execute_gameplay(request)")
            && executor.contains("pub(super) fn execute_gameplay")
            && executor.contains("config::theme::GameplayBpmPosition::NearField")
            && executor.contains("config::runtime_update::update_auto_screenshot_eval(mask)"),
        "Gameplay option values must cross typed requests and be persisted by shell"
    );
}

#[test]
fn simply_love_lights_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::runtime_update::update_lights_driver",
        "config::runtime_update::update_lights_gameplay_pad_lights",
        "config::runtime_update::update_lights_simplify_bass",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists light policy directly through {direct_update}"
        );
    }
    for concrete_mapping in [
        "lights_driver_from_choice",
        "lights_gameplay_pad_from_choice",
    ] {
        assert!(
            !options_source.contains(concrete_mapping),
            "Simply Love Options still performs light config mapping through {concrete_mapping}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum LightsConfigRequest")
            && effects.contains("Lights(LightsConfigRequest)")
            && effects.contains("pub enum LightsDriver")
            && effects.contains("pub enum GameplayPadLights")
            && options_source.contains("SimplyLoveLightsConfigRequest::Driver")
            && options_source.contains("SimplyLoveLightsConfigRequest::GameplayPadLights")
            && shell.contains("config_requests::execute_lights(request)")
            && executor.contains("pub(super) fn execute_lights")
            && executor.contains("use deadsync_core::lights;")
            && executor.contains("lights::DriverKind::MinimaidHid")
            && executor.contains("lights::GameplayPadLightMode::Chart")
            && executor.contains("config::runtime_update::update_lights_simplify_bass(enabled)"),
        "light option values must cross neutral requests and be mapped by shell"
    );
}

#[test]
fn simply_love_null_or_die_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    assert!(
        !options_source.contains("config::update_null_or_die"),
        "Simply Love Options still persists Null-or-Die policy directly"
    );
    for concrete_mapping in [
        "null_or_die_kernel_target_from_choice",
        "null_or_die_kernel_type_from_choice",
        "sync_graph_mode_from_choice",
        "f64_from_tenths",
    ] {
        assert!(
            !options_source.contains(concrete_mapping),
            "Simply Love Options still performs Null-or-Die mapping through {concrete_mapping}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum NullOrDieConfigRequest")
            && effects.contains("pub enum GraphOrigin")
            && effects.contains("NullOrDie(NullOrDieConfigRequest)")
            && options_source.contains("SimplyLoveNullOrDieConfigRequest::FingerprintTenths")
            && options_source.contains("SimplyLoveNullOrDieConfigRequest::GraphOrigin")
            && options_source.contains("SimplyLoveNullOrDieConfigRequest::KernelTarget")
            && shell.contains("config_requests::execute_null_or_die(request)")
            && executor.contains("pub(super) fn execute_null_or_die")
            && executor.contains("config::theme::SyncGraphMode::PostKernelFingerprint")
            && executor.contains("GraphOrigin::Bottom")
            && executor.contains("KernelTarget::Accumulator")
            && executor.contains("f64::from(tenths) / 10.0"),
        "Null-or-Die option values must cross neutral requests and be mapped by shell"
    );
}

#[test]
fn simply_love_online_options_persist_through_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for file in rust_files(&options) {
        options_source
            .push_str(&read_source(file).expect("Options source should be readable"));
    }
    for direct_update in [
        "config::runtime_update::update_enable_groovestats",
        "config::runtime_update::update_show_srpg_shop",
        "config::runtime_update::update_srpg_shop_folder",
        "config::runtime_update::update_enable_boogiestats",
        "config::runtime_update::update_auto_populate_gs_scores",
        "config::runtime_update::update_auto_download_unlocks",
        "config::runtime_update::update_separate_unlocks_by_player",
        "config::runtime_update::update_groovestats_qr_login_when",
        "config::runtime_update::update_enable_arrowcloud",
        "config::runtime_update::update_submit_arrowcloud_fails",
        "config::runtime_update::update_arrowcloud_qr_login_when",
        "config::runtime_update::update_share_rips",
    ] {
        assert!(
            !options_source.contains(direct_update),
            "Simply Love Options still persists online policy directly through {direct_update}"
        );
    }
    for concrete_mapping in [
        "srpg_shop_folder_from_choice",
        "groovestats_qr_login_when_from_choice",
        "arrowcloud_qr_login_when_from_choice",
    ] {
        assert!(
            !options_source.contains(concrete_mapping),
            "Simply Love Options still performs online config mapping through {concrete_mapping}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let executor =
        read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
            .expect("shell config executor should be readable");
    assert!(
        effects.contains("pub enum OnlineConfigRequest")
            && effects.contains("Online(OnlineConfigRequest)")
            && effects.contains("pub enum QrLoginPolicy")
            && effects.contains("pub enum SrpgShopFolder")
            && options_source.contains("SimplyLoveOnlineConfigRequest::EnableGrooveStats")
            && options_source.contains("queue_online_reinitialize(state)")
            && shell.contains("config_requests::execute_online(request)")
            && executor.contains("pub(super) fn execute_online")
            && executor.contains("config::theme::SrpgShopFolder::Faction")
            && executor.contains("config::theme::GrooveStatsQrLoginWhen::Sometimes")
            && executor.contains("config::theme::ArrowCloudQrLoginWhen::Sometimes")
            && executor.contains("config::runtime_update::update_enable_groovestats(enabled)")
            && executor.contains("config::runtime_update::update_enable_arrowcloud(enabled)"),
        "online option values must cross neutral requests and be mapped by shell"
    );
}

#[test]
fn share_rips_reaches_rip_packs_whenever_the_machine_config_changes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let hand_over = "deadsync_online::rip_packs::runtime_set_sharing(config.share_rips);";
    // The frame loop's config snapshot, from the check to its adoption: the
    // one place every screen's config change passes through.
    let snapshot = shell
        .find("config::runtime::snapshot_if_changed(self.frame_config_generation)")
        .expect("the frame loop should take changed config snapshots");
    let adopted = snapshot
        + shell[snapshot..]
            .find("self.frame_config_generation = generation;")
            .expect("the frame loop should adopt the snapshot's generation");
    assert!(
        shell[snapshot..adopted].contains(hand_over),
        "the Share Rips option must reach Rip Packs with every config change, on any screen"
    );
    // And once at startup, before the first snapshot changes anything: in
    // the constructor that takes the starting config.
    let new = shell
        .find(" config_generation: u64,")
        .expect("the app should be built from a config generation");
    let built = new
        + shell[new..]
            .find("frame_config: config,")
            .expect("the app should start from that config");
    assert!(
        shell[new..built].contains(hand_over),
        "the Share Rips option must reach Rip Packs at startup"
    );
    assert_eq!(
        shell.matches("runtime_set_sharing(").count(),
        2,
        "Share Rips is handed over at startup and on config changes only"
    );
}

#[test]
fn noteskin_discovery_is_shell_prepared_for_themes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love/src");
    let generic_views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    let concrete_views =
        read_source(theme.join("views.rs")).expect("Simply Love views should be readable");
    let shell_manifest = read_source(root.join("crates/deadsync-shell/Cargo.toml"))
        .expect("shell manifest should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let options = read_source(theme.join("screens/options/state.rs"))
        .expect("Simply Love options state should be readable");
    let player_options = read_source(theme.join("screens/player_options/mod.rs"))
        .expect("Simply Love player options should be readable");

    let mut failures = Vec::new();
    for file in rust_files(&theme) {
        let source = read_source(&file).expect("theme source should be readable");
        for token in ["noteskin_roots()", "itg::discover_skins"] {
            if source.contains(token) {
                failures.push(format!(
                    "{} performs shell-owned noteskin discovery via {token}",
                    rel_path(&root, &file)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "concrete themes must consume prepared noteskin names:\n{}",
        failures.join("\n")
    );
    assert!(
        generic_views.contains("pub struct NoteskinCatalogView")
            && generic_views.contains("pub names: Vec<String>"),
        "the generic theme contract must expose a renderer-neutral noteskin catalog"
    );
    assert!(
        shell_manifest.contains("deadsync-noteskin =")
            && shell.contains("fn noteskin_catalog_view(dirs: &AppDirs) -> NoteskinCatalogView")
            && shell.contains("deadsync_noteskin::itg::discover_skins"),
        "shell must discover installed noteskins and prepare the theme view"
    );
    assert!(
        concrete_views.contains("pub noteskins: deadsync_theme::views::NoteskinCatalogView")
            && options.contains("noteskins: noteskin_catalog")
            && player_options.contains("noteskin_catalog: NoteskinCatalogView"),
        "Simply Love options screens must receive the prepared noteskin catalog"
    );
}

#[test]
fn player_options_runtime_reads_are_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let player_options = root.join("crates/deadsync-theme-simply-love/src/screens/player_options");
    let mut failures = Vec::new();
    for file in rust_files(&player_options) {
        if file.file_name().and_then(|name| name.to_str()) == Some("tests.rs") {
            continue;
        }
        let source = read_source(&file).expect("Player Options source should be readable");
        for runtime_access in [
            "config::runtime::get()",
            "deadsync_profile::compat",
            "gp::",
            "profile::update_",
            "persist_for_side",
            "set_session_music_rate",
            "deadsync_online::score_compat::is_gs_get_scores_service_allowed",
        ] {
            if source.contains(runtime_access) {
                failures.push(format!(
                    "{} still accesses runtime state through {runtime_access}",
                    rel_path(&root, &file)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "Player Options must consume its prepared context:\n{}",
        failures.join("\n")
    );

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let stage_options =
        production_source(&root.join("crates/deadsync-profile-gameplay/src/stage_options.rs"));
    for contract in [
        "pub struct PlayerOptionsPolicyView",
        "pub struct PlayerOptionsPlayerView",
        "pub struct PlayerOptionsView",
        "pub options: PlayerOptionsData",
        "pub heart_rate_device_id: Option<String>",
        "pub players: [PlayerOptionsPlayerView; MAX_PLAYERS]",
        "pub scorebox_available: bool",
    ] {
        assert!(
            stage_options.contains(contract),
            "missing Player Options contract {contract}"
        );
    }
    assert!(views.contains("impl Default for PlayerOptionsInitView"));
    assert!(views.contains("impl From<PlayerOptionsInitView> for "));

    let adapter = read_source(root.join("crates/deadsync-shell/src/player_options.rs"))
        .expect("shell Player Options adapter should be readable");
    for runtime_owner in [
        "pub(crate) fn init_view() -> PlayerOptionsView",
        "profile::get_session_snapshot()",
        "profile::get_for_side",
        "profile.current_player_options()",
        "is_gs_get_scores_service_allowed()",
    ] {
        assert!(
            adapter.contains(runtime_owner),
            "shell Player Options adapter is missing {runtime_owner}"
        );
    }
    assert!(!adapter.contains("deadsync_theme_simply_love"));

    let screen = read_source(player_options.join("mod.rs"))
        .expect("Player Options screen should be readable");
    let state = read_source(player_options.join("state.rs"))
        .expect("Player Options state should be readable");
    let theme_profile = production_source(&player_options.join("profile.rs"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let preload = shell
        .split_once("fn preload_gameplay(")
        .and_then(|(_, body)| body.split_once("fn defer_gameplay_entry("))
        .map(|(body, _)| body)
        .expect("shell gameplay preload should be readable");
    let stage_start = production_source(&root.join("crates/deadsync-shell/src/app/stage_start.rs"));
    let live_case = production_source(&root.join("crates/deadsync-shell/src/app/live_case.rs"));
    let input = production_source(&root.join("crates/deadsync-shell/src/app/input_routing.rs"));
    let previews = production_source(&root.join("crates/deadsync-shell/src/app/option_previews.rs"));
    let heart_rate = production_source(&root.join("crates/deadsync-shell/src/heart_rate.rs"));
    let profile_update = read_source(root.join("crates/deadsync-profile/src/update.rs"))
        .expect("profile update API should be readable");
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    let profile_executor = read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
        .expect("shell profile executor should be readable");
    assert!(
        screen.contains("init_view: PlayerOptionsInitView")
            && state.contains("policy: PlayerOptionsPolicyView")
            && state.contains("play_style: deadsync_profile::PlayStyle")
            && state
                .contains("player_options: [deadsync_profile::PlayerOptionsData; PLAYER_SLOTS]")
            && state.contains("heart_rate_device_ids: [Option<String>; PLAYER_SLOTS]")
            && !state.contains("deadsync_profile::Profile")
            && shell.contains("crate::player_options::init_view()")
            && shell.contains("deadsync_profile_gameplay::stage_options::gameplay_profiles(")
            && preload.contains("StageOptions::from_profiles(")
            && !preload.contains("player_options::init")
            && !preload.contains("noteskin_catalog_view(")
            && !preload.contains("smx_gif_catalog_view(")
            && !preload.contains("heart_rate::devices_view(")
            && shell.matches("self.take_stage_start()").count() == 2
            && shell.matches("self.recover_player_options(start, options_screen)").count() == 2
            && contains_rust(&stage_start, "state.stage()")
            && contains_rust(&stage_start, "StageOptions::from_profiles(")
            && !shell.contains("player_options::init_for_gameplay")
            && !live_case.contains("player_options::init_for_gameplay")
            && !shell.contains("player_options::apply_no_cmod_alternative(")
            && contains_rust(&stage_options, "stage.resolve_scroll(")
            && !adapter.contains("fn apply_tournament_policy")
            && !adapter.contains("fn apply_golf_policy")
            && !adapter.contains("screen::State")
            && !adapter.contains("apply_routine_master_options")
            && contains_rust(&stage_options, "pub struct StageOptions")
            && contains_rust(&stage_options, "pub fn resolve_stage_scroll(")
            && contains_rust(&stage_options, "if play_style.is_routine()")
            && contains_rust(&theme_profile, "stage_options::apply_no_cmod_alternative(")
            && screen.contains("UpdatePlayerOptions")
            && profile_requests.contains("UpdatePlayerOptions {")
            && profile_executor.contains("profile::update_player_options_for_side")
            && profile_update.contains("pub fn update_player_options_for_side")
    );
    let mount = production_source(&root.join("crates/deadsync-shell/src/mounted_player_options.rs"));
    let factory = production_source(&root.join("src/theme_registry.rs"));
    assert!(shell.contains("PlayerOptionsState::new("));
    assert!(shell.contains("pos.push_actors("));
    assert!(shell.contains("state.update(delta_time, asset_manager, effects)"));
    assert!(shell.contains("po_state.handle_raw_key("));
    assert!(input.contains("state.handle_input("));
    for hook in ["init_player_options", "handle_player_options_input", "player_options_stage"] {
        assert!(mount.contains(&format!("ActiveTheme::{hook}(")));
        assert!(!mount.contains(&format!("OpenItgTheme::{hook}(")));
    }
    assert!(mount.contains("ActiveTheme::push_player_options_actors("));
    assert!(mount.contains("ActiveTheme::with_player_options_page("));
    assert!(mount.contains("layout.push_page("));
    assert!(mount.contains("layout.entry_transition("));
    assert!(mount.contains("layout.exit_transition("));
    assert!(factory.contains("OpenItgPlayerOptions::default()"));
    assert!(!mount.contains("OpenItg"));
    assert!(!mount.contains("ThemeFlag"));
    assert!(previews.contains("state.take_noteskin_requests("));
    assert!(heart_rate.contains("state.sync_heart_rate("));
    for source in [&shell, &previews, &heart_rate] {
        assert!(!source.contains(".editor_mut()"));
    }
    assert!(!shell.contains("screens::player_options::"));
    assert!(!input.contains("screens::player_options::"));
    assert!(!previews.contains("screens::player_options::"));
    assert!(stage_start.contains("scroll_speeds: Some(scroll_speeds)"));
}

#[test]
fn shell_judgment_palettes_use_the_installed_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src");
    for path in ["app/mod.rs", "player_options.rs", "post_song.rs"] {
        let source = read_source(shell.join(path)).expect("shell palette consumer source");
        assert!(
            contains_rust(&source, "runtime_catalog(ActiveTheme::JUDGMENT_PRESET"),
            "{path} must use the selected theme's judgment palette"
        );
        assert!(!source.contains("color::JUDGMENT_PRESET"), "{path}");
    }
    let app = read_source(shell.join("app/mod.rs")).unwrap();
    assert!(contains_rust(
        &app,
        "update_runtime_catalog(ActiveTheme::JUDGMENT_PRESET",
    ));
}

#[test]
fn recorded_replay_playback_is_prepared_by_the_game() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let replay =
        production_source(&root.join("crates/deadsync-profile-gameplay/src/stage_replay.rs"));
    let wheel = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    );
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let stage = production_source(&root.join("crates/deadsync-shell/src/app/stage_start.rs"));
    let recorded = production_source(&root.join("crates/deadsync-score/src/leaderboard.rs"));
    let theme = root.join("crates/deadsync-theme");
    let manifest = read_source(theme.join("Cargo.toml")).expect("shared theme manifest");
    let requests = production_source(&theme.join("src/app_requests.rs"));
    assert!(!manifest.contains("deadsync-profile-gameplay"));
    assert!(contains_rust(&recorded, "pub struct StageReplayRequest"));
    assert!(contains_rust(&requests, "StartReplay(deadsync_score::StageReplayRequest)"));
    assert!(contains_rust(&replay, "pub fn prepare_stage_replay("));
    assert!(contains_rust(&wheel, "SimplyLoveRuntimeRequest::StartReplay(payload)"));
    assert!(!wheel.contains("pending_replay"));
    assert!(contains_rust(&app, "self.queue_replay_stage(replay)"));
    assert!(contains_rust(&app, "prepare_stage_replay(replay)"));
    assert!(!app.contains("take_pending_replay"));
    assert!(contains_rust(&stage, "start.replay = Some(replay)"));
}

#[test]
fn simply_love_smx_assignment_uses_shell_prepared_hardware_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme_screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/smx_assign.rs"),
    )
    .expect("Simply Love SMX assignment screen should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let generic_views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    let shell_smx = read_source(root.join("crates/deadsync-shell/src/smx_config.rs"))
        .expect("shell SMX service should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");
    let shell_navigation =
        read_source(root.join("crates/deadsync-shell/src/app/screen_nav.rs"))
            .expect("shell navigation should be readable");
    let shell_smx_runtime =
        read_source(root.join("crates/deadsync-shell/src/app/smx_runtime.rs"))
            .expect("shell SMX runtime should be readable");

    for forbidden in [
        "deadsync_smx",
        "smx::manager",
        "smx::get_info",
        "smx::set_player_lights",
        "smx::reenable_auto_lights",
        "update_smx_pad_assignment",
        "PENDING_RETURN",
        "set_pending_return",
    ] {
        assert!(
            !theme_screen.contains(forbidden),
            "SMX assignment theme screen still executes hardware token {forbidden}"
        );
    }
    assert!(
        generic_views.contains("pub struct SmxAssignmentPadView")
            && generic_views.contains("pub struct SmxAssignmentView"),
        "generic theme views must expose prepared SMX assignment state"
    );
    for request in [
        "AssignSmxPads",
        "SetSmxPlayerLights",
        "ReenableSmxAutoLights",
    ] {
        assert!(
            effects.contains(request),
            "Simply Love hardware requests are missing {request}"
        );
        assert!(
            shell_app.contains(&format!("HardwareRequest::{request}")),
            "shell runtime executor is missing {request}"
        );
    }
    assert!(
        shell_smx.contains("pub fn smx_assignment_view() -> SmxAssignmentView")
            && shell_smx.contains("deadsync_smx::manager()")
            && shell_smx.contains("deadsync_smx::get_info(slot)"),
        "shell must prepare the SMX assignment hardware snapshot"
    );
    let shell_app_compact = shell_app.split_whitespace().collect::<String>();
    let shell_navigation_compact = shell_navigation.split_whitespace().collect::<String>();
    assert!(
        theme_screen.contains(
            "pub fn on_enter(state: &mut State, view: &SmxAssignmentView, return_screen: Screen)",
        ) && shell_app_compact.contains("&crate::smx_config::smx_assignment_view(),prev,")
            && !shell_navigation_compact.contains("smx_assign::on_enter"),
        "shell must pass the initiating screen directly into SMX assignment state"
    );
    assert!(
        !shell_smx_runtime.contains("set_pending_return"),
        "shell SMX auto-prompt still mutates hidden theme navigation state"
    );
}

#[test]
fn simply_love_options_smx_assignment_uses_prepared_hardware_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options_source = String::new();
    for path in [
        "input.rs",
        "mod.rs",
        "state.rs",
        "update.rs",
        "visibility.rs",
        "submenus/input_dev.rs",
    ] {
        options_source
            .push_str(&read_source(options.join(path)).unwrap_or_else(|_| {
                panic!("Simply Love Options source {path} should be readable")
            }));
    }
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");

    for forbidden in [
        "deadsync_smx::get_info",
        "deadsync_smx::connected_serials",
        "deadsync_smx::conflict_warning_active",
        "update_smx_pad_assignment",
        "swap_smx_pad_assignment",
    ] {
        assert!(
            !options_source.contains(forbidden),
            "Simply Love Options still executes SMX assignment token {forbidden}"
        );
    }
    assert!(
        options_source.contains("smx_assignment: SmxAssignmentView")
            && options_source.contains("smx_assignment: &SmxAssignmentView"),
        "Simply Love Options must store and refresh shell-prepared SMX assignment state"
    );
    for request in ["AssignSmxPads", "SwapSmxPads"] {
        assert!(
            effects.contains(request) && options_source.contains(request),
            "Simply Love Options is missing hardware request {request}"
        );
        assert!(
            shell_app.contains(&format!("HardwareRequest::{request}")),
            "shell runtime executor is missing Options hardware request {request}"
        );
    }
}

#[test]
fn select_music_smx_pad_profile_hardware_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let select_music = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Simply Love Select Music source should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let generic_views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    let shell_smx = read_source(root.join("crates/deadsync-shell/src/smx_config.rs"))
        .expect("shell SMX service should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");

    assert!(
        !select_music.contains("deadsync_smx"),
        "Simply Love Select Music must not read, capture, or write SMX hardware directly"
    );
    assert!(
        generic_views.contains("pub backend_id: String")
            && generic_views.contains("pub pad_type: Option<String>"),
        "the prepared SMX pad view must include backend-neutral profile identity"
    );
    assert!(
        select_music.contains("smx_pads: [SmxAssignmentPadView; 2]")
            && select_music.contains("smx_pad_profile_events: Vec<SmxPadProfileEvent>"),
        "Select Music must consume prepared pad identity and shell result events"
    );
    for request in [
        "ApplySmxPadPreset",
        "ApplySmxPadConfig",
        "CaptureSmxPadConfig",
    ] {
        assert!(
            effects.contains(request) && select_music.contains(request),
            "Simply Love is missing SMX pad-profile request {request}"
        );
        assert!(
            shell_app.contains(&format!("HardwareRequest::{request}")),
            "shell runtime executor is missing SMX pad-profile request {request}"
        );
    }
    for owner in [
        "pub fn apply_smx_pad_preset",
        "pub fn apply_smx_saved_pad_config",
        "pub fn capture_smx_pad_config",
    ] {
        assert!(
            shell_smx.contains(owner),
            "shell SMX service is missing pad-profile owner {owner}"
        );
    }
}

#[test]
fn smx_sdk_stays_out_of_settings_and_presentation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in [
        "deadsync-input",
        "deadsync-config",
        "deadsync-profile",
        "deadsync-theme",
        "deadsync-theme-simply-love",
    ] {
        let crate_dir = root.join("crates").join(name);
        let manifest = read_source(crate_dir.join("Cargo.toml")).expect("crate manifest");
        assert!(
            !manifest.contains("deadsync-smx") && !manifest.contains("rustmaniax-sdk"),
            "{name} depends on the StepManiaX runtime"
        );
        for file in production_rust_files(&crate_dir.join("src")) {
            let source = production_source(&file);
            assert!(
                !source.contains("deadsync_smx") && !source.contains("rustmaniax_sdk"),
                "{} imports the StepManiaX runtime",
                file.display()
            );
        }
    }
}

#[test]
fn shell_supplies_smx_catalog_and_input_labels() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let generic_views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    let input_contract = read_source(root.join("crates/deadsync-input/src/lib.rs"))
        .expect("input contract should be readable");
    let input_backend = read_source(root.join("crates/deadsync-shell/src/input_backend.rs"))
        .expect("shell input backend should be readable");
    let shell_smx = read_source(root.join("crates/deadsync-shell/src/smx_config.rs"))
        .expect("shell SMX service should be readable");

    assert!(
        generic_views.contains("pub struct SmxGifCatalogView")
            && generic_views.contains("pub background_packs: Vec<String>")
            && generic_views.contains("pub judgment_packs: Vec<String>"),
        "generic theme views must expose the shell-prepared SMX GIF catalog"
    );
    assert!(
        shell_smx.contains("pub fn smx_gif_catalog_view() -> SmxGifCatalogView")
            && shell_smx.contains("deadsync_smx::gifs::discover_packs"),
        "shell must discover SMX GIF packs"
    );
    assert!(
        input_contract.contains("pub fn raw_button_label")
            && contains_rust(
                &input_backend,
                "deadsync_input::set_button_labeler(|id, code| {
                    deadsync_reflex::trigger_label(id, code)
                        .or_else(|| deadsync_smx::trigger_label(id, code))
                })",
            ),
        "shell must register SMX labels behind the backend-neutral input contract"
    );
}

#[test]
fn smx_hardware_side_effects_are_shell_owned_not_config_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let config_update =
        read_source(root.join("crates/deadsync-config/src/runtime_update.rs"))
            .expect("config runtime updates should be readable");
    let shell_smx = read_source(root.join("crates/deadsync-shell/src/smx_config.rs"))
        .expect("shell SMX service should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");

    for forbidden in [
        "deadsync_smx::set_platform_lights_grb",
        "deadsync_smx::set_platform_lights_solid",
        "deadsync_smx::platform_light_colors_from_srgb",
        "deadsync_smx::set_player_assignment",
        "deadsync_smx::connected_serials",
        "deadsync_smx::get_info",
    ] {
        assert!(
            !config_update.contains(forbidden),
            "config runtime update still executes SMX hardware token {forbidden}"
        );
        assert!(
            shell_smx.contains(forbidden),
            "shell SMX service is missing hardware token {forbidden}"
        );
    }
    for request in ["SetSmxUnderglowTheme", "SetSmxUnderglowGrb"] {
        assert!(
            effects.contains(request),
            "Simply Love hardware requests are missing {request}"
        );
        assert!(
            shell_app.contains(&format!("HardwareRequest::{request}")),
            "shell runtime executor is missing {request}"
        );
    }
    for owner in [
        "pub fn apply_smx_underglow",
        "pub fn set_smx_assignment",
        "pub fn swap_smx_assignment",
    ] {
        assert!(
            shell_smx.contains(owner),
            "shell SMX service is missing runtime owner {owner}"
        );
    }
}

#[test]
fn concrete_theme_does_not_execute_updater_or_native_dialog_services() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let manifest = read_source(theme.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    for dependency in ["deadsync-updater", "deadlib-video", "rfd =", "semver ="] {
        assert!(
            !manifest.contains(dependency),
            "Simply Love still owns runtime dependency {dependency}"
        );
    }

    let mut failures = Vec::new();
    for file in production_rust_files(&theme.join("src/screens")) {
        let source = production_source(&file);
        for token in [
            "deadsync_updater",
            "deadlib_video",
            "rfd::FileDialog",
            "folder_dialog::pick_folder",
            "open_path::reveal",
            "std::fs::create_dir_all",
        ] {
            if source.contains(token) {
                failures.push(format!(
                    "{} executes runtime token {token}",
                    rel_path(&root, &file)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "Simply Love screens must emit shell requests instead of executing services:\n{}",
        failures.join("\n")
    );

    let shell_manifest = read_source(root.join("crates/deadsync-shell/Cargo.toml"))
        .expect("shell manifest should be readable");
    for dependency in ["deadsync-updater", "deadlib-video", "deadlib-platform ="] {
        assert!(
            shell_manifest.contains(dependency),
            "shell is missing runtime dependency {dependency}"
        );
    }
    assert!(!shell_manifest.contains("rfd ="));
}

#[test]
fn simply_love_audio_flow_slices_use_ordered_theme_effects() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let screens = theme.join("src/screens");
    for path in [
        "arrowcloud_login.rs",
        "components/shared/profile_boxes.rs",
        "evaluation.rs",
        "groovestats_login.rs",
        "initials.rs",
        "manage_local_profiles.rs",
        "menu.rs",
        "pack_sync.rs",
        "select_color.rs",
    ] {
        let source =
            read_source(screens.join(path)).expect("theme screen should be readable");
        assert!(
            !source.contains("deadsync_audio_stream"),
            "{path} still executes audio directly"
        );
        assert!(
            source.contains("crate::effects::sfx")
                || source.contains("ThemeEffect::UiCue(")
                || source.contains("append_dismiss_effects")
                || source.contains("AudioRequest::PlayScreenSfxPath"),
            "{path} must emit a typed audio effect"
        );
    }

    let manifest = read_source(theme.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    assert!(
        !manifest.contains("deadsync-audio-stream"),
        "Simply Love must not depend on the audio execution runtime"
    );
    assert!(
        !manifest.contains("deadsync-audio ="),
        "Simply Love must consume shell-prepared audio views, not audio runtime types"
    );
    let mut direct_audio = Vec::new();
    for file in production_rust_files(&theme.join("src")) {
        let source = production_source(&file);
        for token in [
            "deadsync_audio",
            "deadsync_audio_stream",
            "audio::play_sfx(",
            "audio::play_music(",
            "audio::stop_music(",
            "audio::set_music_rate(",
        ] {
            if source.contains(token) {
                direct_audio.push(format!("{}: {token}", rel_path(&root, &file)));
            }
        }
    }
    assert!(
        direct_audio.is_empty(),
        "Simply Love must emit audio requests instead of executing playback:\n{}",
        direct_audio.join("\n")
    );

    let generic_audio = read_source(root.join("crates/deadsync-theme/src/runtime.rs"))
        .expect("generic theme audio requests should be readable");
    for contract in [
        "pub struct AudioCut",
        "pub enum AudioVolumeTarget",
        "PlaySfx(&'static str)",
        "PlayMusic {",
        "StopMusic",
        "SetMusicRate(f32)",
        "SetVolume {",
        "PrewarmReplayGain(Vec<PathBuf>)",
    ] {
        assert!(
            generic_audio.contains(contract),
            "generic theme audio contract is missing {contract}"
        );
    }
    let generic_views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    for view in [
        "pub struct AudioPlaybackView",
        "pub struct AudioOutputDeviceView",
        "pub struct AudioOptionsView",
        "pub struct AudioTimingView",
    ] {
        assert!(
            generic_views.contains(view),
            "generic theme view contract is missing {view}"
        );
    }

    let select_music = read_source(screens.join("select_music.rs"))
        .expect("SelectMusic should be readable");
    assert!(select_music.contains("pending_audio: Vec<AudioRequest>"));
    assert!(select_music.contains("AudioRequest::PlayMusic"));
    assert!(select_music.contains("AudioRequest::StopMusic"));
    assert!(select_music.contains("AudioPlaybackView"));
    let options = read_source(screens.join("options/state.rs"))
        .expect("Options state should be readable");
    assert!(options.contains("audio_options: AudioOptionsView"));
    let practice =
        read_source(screens.join("practice.rs")).expect("Practice should be readable");
    let practice_editor =
        production_source(&root.join("crates/deadsync-gameplay/src/practice/editor.rs"));
    assert!(
        practice_editor.contains("GameplayAudioCommand::SetMusicRate")
            && !practice.contains("GameplayAudioCommand::SetMusicRate"),
        "practice rate audio commands must originate in the game-owned editor"
    );

    let gameplay_runtime =
        read_source(root.join("crates/deadsync-shell/src/gameplay_runtime.rs"))
            .expect("shell gameplay runtime bridge should be readable");
    for execution in [
        "music_clock.snapshot()",
        "GameplayAudioCommand::PlayMusic",
        "GameplayAudioCommand::SetMusicRate(rate)",
        "deadlib_audio::stream::snap_music_start_sec",
    ] {
        assert!(
            gameplay_runtime.contains(execution),
            "shell gameplay runtime is missing {execution}"
        );
    }

    let select_color = read_source(screens.join("select_color.rs"))
        .expect("SelectColor should be readable");
    assert!(!select_color.contains("config::runtime_update::update_theme_color"));
    assert!(select_color.contains("SimplyLoveConfigRequest::PersistColor"));

    let profile_boxes = read_source(screens.join("components/shared/profile_boxes.rs"))
        .expect("profile boxes should be readable");
    assert!(contains_rust(
        &profile_boxes,
        "let [p1_joined, p2_joined] = state.seats.states().map(PickerSeat::joined);",
    ));
    assert!(contains_rust(&profile_boxes, "p1_joined, p2_joined, fast_switch: state.fast_switch"));
    assert!(profile_boxes.contains("fast_switch: state.fast_switch"));
    assert!(!profile_boxes.contains("fast_profile_switch_from_select_music"));
    for direct_session_write in [
        "set_session_player_side",
        "set_session_joined",
        "set_session_play_style",
    ] {
        assert!(
            !profile_boxes.contains(direct_session_write),
            "profile boxes still execute session mutation {direct_session_write}"
        );
    }

    let generic = read_source(root.join("crates/deadsync-theme/src/effect.rs"))
        .expect("generic theme effects should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let shell_audio =
        read_source(root.join("crates/deadsync-shell/src/app/audio_requests.rs"))
            .expect("shell audio executor should be readable");
    assert!(generic.contains("Batch(Vec<Self>)"));
    assert!(shell_app.contains("ThemeEffect::Batch(effects)"));
    assert!(shell_app.contains("self.handle_single_action(effect, event_loop)?"));
    for execution in [
        "AudioRequest::PlaySfx(path)",
        "AudioRequest::PlayMusic {",
        "AudioRequest::StopMusic",
        "AudioRequest::SetMusicRate(rate)",
        "AudioRequest::SetVolume { target, percent }",
        "AudioRequest::PrewarmReplayGain(paths)",
    ] {
        assert!(
            shell_audio.contains(execution),
            "shell audio executor is missing {execution}"
        );
    }
    assert!(!shell_app.contains("take_fast_profile_switch_from_select_music"));

    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    let profile_executor = read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
        .expect("shell profile executor should be readable");
    let theme_effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("shared requests should be readable");
    assert!(theme_effects.contains("pub use deadsync_profile::requests::ProfileRequest;"));
    assert!(!theme_effects.contains("pub enum ProfileRequest"));
    assert!(shell_app.contains("self.handle_profile_request(request)"));
    assert!(profile_executor.contains("request: ProfileRequest"));
    assert!(contains_rust(
        &profile_executor,
        "select_profiles(p1, p2, p1_joined, p2_joined, configured_default_profiles(), config::runtime_update::update_default_profiles,)",
    ));
    assert!(!profile_executor.contains("profile_selection_session_plan("));
    assert!(profile_requests.contains("profile_selection_session_plan(previous_session.play_style"));
    assert!(profile_requests.contains("runtime_set_session_player_side(session.active_side)"));
    assert!(profile_requests.contains("runtime_set_session_joined(session.p1_joined, session.p2_joined)"));
    assert!(profile_requests.contains("runtime_set_session_play_style(session.play_style)"));
    assert!(profile_requests.contains("fast_switch: bool"));

    assert!(
        select_music
            .matches("set_fast_switch(&mut overlay, true)")
            .count()
            >= 2
    );
    assert!(!select_music.contains("set_fast_profile_switch_from_select_music"));

    let profile = read_source(root.join("crates/deadsync-profile/src/lib.rs"))
        .expect("profile crate should be readable");
    assert!(!profile.contains("fast_profile_switch_from_select_music"));
}

#[test]
fn music_clock_reader_uses_pre_v0_5_654_global_runtime() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let music_map = read_source(root.join("crates/deadsync-audio-stream/src/music_map.rs"))
        .expect("music clock reader should be readable");
    assert!(music_map.contains("pub struct MusicClock"));
    assert!(music_map.contains("static MUSIC_MAP_RUNTIME"));
    assert!(music_map.contains("Mutex<MusicMapRuntime>"));
    assert!(music_map.contains("played: Option<PlayedMapReader>"));
    assert!(music_map.contains("pub(crate) fn clear_music_pos_map"));
    assert!(music_map.contains("and_then(PlayedMapReader::pop)"));

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(app.contains("music_clock: deadsync_audio_stream::MusicClock"));

    let runtime = read_source(root.join("crates/deadsync-audio-stream/src/runtime.rs"))
        .expect("audio runtime should be readable");
    assert!(runtime.contains("clear_music_pos_map"));
    assert!(!runtime.contains("get_music_stream_clock_snapshot"));
}

#[test]
fn audio_control_and_hot_sfx_are_application_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let runtime = read_source(root.join("crates/deadsync-audio-stream/src/runtime.rs"))
        .expect("audio runtime should be readable");
    assert!(runtime.contains("pub struct AudioControl"));
    assert!(runtime.contains("engine: Option<AudioEngine>"));
    assert!(!runtime.contains("static ENGINE"));
    assert!(!runtime.contains("OnceLock<AudioEngine>"));

    let cache = read_source(root.join("crates/deadsync-audio-stream/src/sfx_cache.rs"))
        .expect("SFX cache should be readable");
    assert!(cache.contains("pub struct SfxId"));
    assert!(cache.contains("sender: SfxSender"));
    assert!(cache.contains("pub fn play(&mut self, sound: &SfxId"));
    assert!(!cache.contains("Mutex<"));

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(app.contains("audio: deadsync_audio_stream::AudioControl"));
    assert!(app.contains("gameplay_sfx: GameplaySfx"));

    let prewarm = read_source(root.join("crates/deadsync-shell/src/gameplay_prewarm.rs"))
        .expect("gameplay prewarm should be readable");
    assert!(prewarm.contains("pub struct GameplaySfx"));
    assert!(prewarm.contains("audio.prepare_sfx"));

    let assets = read_source(root.join("crates/deadsync-assets/src/audio_folder.rs"))
        .expect("audio folder resolver should be readable");
    assert!(!assets.contains("deadsync_audio_stream"));
    assert!(!assets.contains("play_random_screen_sfx"));
}

#[test]
fn gameplay_crossover_parity_stays_behind_simfile() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let manifest = read_source(theme.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    let gameplay = read_source(theme.join("src/screens/gameplay.rs"))
        .expect("Simply Love gameplay should be readable");
    let adapter = read_source(root.join("crates/deadsync-profile-gameplay/src/lib.rs"))
        .expect("gameplay startup adapter should be readable");
    let timing = read_source(root.join("crates/deadsync-simfile/src/timing.rs"))
        .expect("simfile timing adapter should be readable");

    assert!(!manifest.contains("\nrssp ="));
    assert!(!gameplay.contains("rssp::"));
    assert!(!gameplay.contains("crossover_annotations::<"));
    assert!(!adapter.contains("rssp::"));
    assert!(adapter.contains("deadsync_simfile::timing::crossover_annotations::<4>"));
    assert!(adapter.contains("deadsync_simfile::timing::crossover_annotations::<8>"));
    assert!(timing.contains("pub fn crossover_annotations<const LANES: usize>"));
    assert!(timing.contains("rssp::step_parity::annotate_timing_rows"));
    assert!(!timing.contains("pub fn rssp_timing_segments_from_deadsync"));
}

#[test]
fn concrete_theme_uses_the_input_key_contract_instead_of_winit() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let manifest =
        read_source(theme.join("Cargo.toml")).expect("theme manifest should be readable");
    let dependencies = manifest
        .split_once("[dev-dependencies]")
        .map_or(manifest.as_str(), |(dependencies, _)| dependencies);
    assert!(
        !dependencies.contains("winit ="),
        "Simply Love should consume physical keyboard codes through deadlib-platform::input"
    );
    assert!(
        !manifest.contains("deadlib-input-native"),
        "Simply Love must remain independent of native input drivers"
    );

    let mut failures = Vec::new();
    for file in production_rust_files(&theme.join("src")) {
        let source = production_source(&file);
        for token in ["winit::", "deadlib_input_native"] {
            if source.contains(token) {
                failures.push(format!("{}: {token}", rel_path(&root, &file)));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "Simply Love still imports native input runtime types:\n{}",
        failures.join("\n")
    );

    let input = read_source(root.join("crates/deadlib-platform/src/input.rs"))
        .expect("physical input contract should be readable");
    assert!(
        (input.contains("pub use") && input.contains("KeyCode"))
            || input.contains("pub enum KeyCode")
            || input.contains("pub struct KeyCode")
            || input.contains("pub type KeyCode"),
        "deadlib-platform::input must expose the physical keyboard-code contract"
    );
    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("theme views should be readable");
    assert!(views.contains("pub enum GamepadSystemView"));
    let shell = read_source(root.join("crates/deadsync-shell/src/input.rs"))
        .expect("shell input owner should be readable");
    assert!(shell.contains("pub fn gamepad_system_view"));
}

#[test]
fn x11_idle_inhibition_uses_system_bindings() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let platform = root.join("crates/deadlib-platform");
    let manifest = read_source(platform.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!manifest.lines().any(|line| {
        line.split_once('=').is_some_and(|(key, _)| key.trim() == "xcb")
    }));
    assert!(!lock.lines().any(|line| line == "name = \"xcb\""));
}

#[test]
fn window_backend_uses_native_desktop_apis() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crates = root.join("crates");
    let backend = crates.join("deadlib-window/src/backend");
    let selection = read_source(backend.join("mod.rs")).unwrap();
    assert!(selection.contains("mod win32;") && selection.contains("mod desktop;"));
    for file in ["x11.c", "wayland.c", "appkit.m"] {
        assert!(backend.join("desktop").join(file).is_file());
    }
    let manifest = read_source(crates.join("deadlib-window/Cargo.toml")).unwrap();
    for package in [
        "xcb",
        "smithay-client-toolkit",
        "objc2",
        "objc2-app-kit",
        "raw-window-handle",
    ] {
        assert!(!manifest.lines().any(|line| {
            line.split_once('=').is_some_and(|(name, _)| name.trim() == package)
        }), "window system bindings must be direct: {package}");
    }
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.lines().any(|line| line == "name = \"winit\""));
    assert!(!lock.lines().any(|line| line == "name = \"raw-window-handle\""));
    for name in lock.lines().filter_map(|line| line.strip_prefix("name = \"")) {
        let name = name.trim_end_matches('"');
        assert!(
            !matches!(name, "dispatch2" | "block2" | "objc2") && !name.starts_with("objc2-"),
            "use direct macOS system bindings instead of {name}"
        );
    }
    let mut failures = Vec::new();
    for entry in fs::read_dir(&crates).unwrap() {
        let path = entry.unwrap().path();
        let manifest = path.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        if read_source(&manifest).unwrap().lines().any(|line| {
            line.split_once('=').is_some_and(|(name, _)| name.trim() == "winit")
        }) {
            failures.push(rel_path(&root, &manifest));
        }
        for directory in ["src", "tests", "examples"] {
            for file in rust_files(&path.join(directory)) {
                if read_source(&file).unwrap().contains("winit::") {
                    failures.push(rel_path(&root, &file));
                }
            }
        }
    }
    assert!(failures.is_empty(), "winit dependency: {failures:?}");
}

#[test]
fn native_xml_readers_are_owned_by_dependency_free_deadlib_serialize() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crates = root.join("crates");
    let codec = crates.join("deadlib-serialize");
    let manifest = read_source(codec.join("Cargo.toml")).unwrap();
    assert!(!manifest.contains("dependencies]"));
    assert!(codec.join("src/xml.rs").is_file());
    assert!(!crates.join("deadsync-import/src/xml.rs").exists());
    let import = read_source(crates.join("deadsync-import/src/lib.rs")).unwrap();
    assert!(import.contains("pub use deadlib_serialize::xml;"));
    let song = crates.join("deadsync-song-lua");
    let manifest = read_source(song.join("Cargo.toml")).unwrap();
    let source = read_source(song.join("src/legacy_xml.rs")).unwrap();
    assert!(!manifest.contains("quick-xml"));
    assert!(!source.contains("quick_xml::"));
    assert!(source.contains("use deadlib_serialize::xml::"));
}

#[test]
fn json_codec_and_reference_tests_have_separate_dependency_graphs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let codec = root.join("crates/deadlib-serialize");
    let manifest = read_source(codec.join("Cargo.toml")).unwrap();
    assert!(!manifest.contains("dependencies]"));
    assert!(codec.join("src/json/mod.rs").is_file());
    let lua = read_source(root.join("crates/deadsync-song-lua/src/managers/compat/json.rs")).unwrap();
    assert!(!lua.contains("serde_json::"));
    assert!(lua.contains("deadlib_serialize::json"));
    let reference = root.join("tools/json-reference");
    assert!(reference.join("tests/parity.rs").is_file());
    assert!(reference.join("tests/typed.rs").is_file());
    assert!(reference.join("tests/device_schemas.rs").is_file());
    let manifest = read_source(reference.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("[workspace]"));
    assert!(manifest.contains("serde_json ="));
    let workspace = read_source(root.join("Cargo.toml")).unwrap();
    let excluded = workspace.lines().find(|line| line.starts_with("exclude = ")).unwrap();
    assert!(excluded.contains("\"tools/vulkan-shaders\""));
    assert!(excluded.contains("\"tools/json-reference\""));
}

#[test]
fn lobby_inbound_uses_native_ordered_value_decoding() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let online = root.join("crates/deadsync-online");
    let manifest = read_source(online.join("Cargo.toml")).unwrap();
    assert!(!manifest.lines().any(|line| line.split_once('=')
        .is_some_and(|(key, _)| key.trim() == "serde")));
    let wire = read_source(online.join("src/lobbies/inbound_wire.rs")).unwrap();
    assert!(wire.contains("json::decode_str(text)"));
    assert!(wire.contains("OrderedValue"));
    assert!(wire.contains("T::decode_value(data)"));
    assert!(!wire.contains("serde::") && !wire.contains("serde_json::"));
    assert!(root.join("tools/json-reference/tests/lobby_inbound.rs").is_file());
}

#[test]
fn lobby_ordered_hooks_have_no_production_serde_json_dependency() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let online = root.join("crates/deadsync-online");
    let manifest = read_source(online.join("Cargo.toml")).unwrap();
    let normal = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!normal.lines().any(|line| line.split_once('=').is_some_and(
        |(key, _)| matches!(key.trim(), "serde" | "serde_json")
    )));
    let parent = read_source(online.join("src/lobbies.rs")).unwrap();
    let production = parent.split("#[cfg(test)]\nmod tests").next().unwrap();
    assert!(production.contains("OrderedValue<'static>"));
    assert!(!production.contains("serde_json"));
    let wire = read_source(online.join("src/lobbies/outbound_wire.rs")).unwrap();
    assert!(wire.contains("impl LobbyMachineWire for OrderedValue"));
    assert!(!wire.contains("serde_json"));
}

#[test]
fn lua_live_broadcast_capture_uses_native_ordered_json() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lua = root.join("crates/deadsync-song-lua/src");
    let capture = read_source(lua.join("actors/live_sources.rs")).unwrap();
    let encoder = read_source(lua.join("actors/live_sources/json.rs")).unwrap();
    let live = read_source(lua.join("live.rs")).unwrap();
    assert!(capture.contains("json::encode"));
    assert!(encoder.contains("deadlib_serialize::json::OrderedValue"));
    assert!(!capture.contains("serde_json") && !encoder.contains("serde_json"));
    assert!(live.contains("OrderedValue<'static>"));
    assert!(root.join("tools/json-reference/tests/lua_broadcast.rs").is_file());
}

#[test]
fn lua_live_trace_uses_native_events_and_test_only_serde() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lua = root.join("crates/deadsync-song-lua");
    let trace = read_source(lua.join("src/actors/live_trace.rs")).unwrap();
    let encoder = read_source(lua.join("src/actors/live_trace/json.rs")).unwrap();
    let sink = read_source(lua.join("src/trace_capture.rs")).unwrap();
    assert!(trace.contains("json::method") && trace.contains("json::merge"));
    assert!(encoder.contains("deadlib_serialize::json") && sink.contains("OrderedValue"));
    for source in [&trace, &encoder, &sink] {
        assert!(!source.contains("serde_json"));
    }
    let manifest = read_source(lua.join("Cargo.toml")).unwrap();
    let normal = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!normal.contains("serde_json"));
    assert!(root.join("tools/json-reference/tests/lua_trace.rs").is_file());
}

#[test]
fn lua_feature_enabled_state_observations_are_native() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lua = root.join("crates/deadsync-song-lua");
    let manifest = read_source(lua.join("Cargo.toml")).unwrap();
    let normal = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!normal.contains("serde_json"));
    let observations = read_source(lua.join("src/observations.rs")).unwrap();
    let state_call = observations.split("fn state_call(").nth(1).unwrap();
    assert!(state_call.find("if !self.enabled()").unwrap() < state_call.find("args.into_values()").unwrap());
    let record = read_source(lua.join("src/observations/state_call.rs")).unwrap();
    assert!(record.contains("OrderedValue") && record.contains("SmallVec"));
    assert!(!record.contains("serde_json") && !observations.contains("serde_json"));
    let support = read_source(lua.join("src/test_support.rs")).unwrap();
    assert!(!support.contains("serde_json"));
    assert!(root.join("tests/support/native_json_reference.rs").is_file());
    assert!(root.join("tools/json-reference/tests/lua_observation.rs").is_file());
}

#[test]
fn simfile_cache_has_no_legacy_serde_dependency() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let simfile = root.join("crates/deadsync-simfile");
    let manifest = read_source(simfile.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("deadlib-bincode"));
    assert!(!manifest.lines().any(|line| line.split_once('=').is_some_and(
        |(key, _)| matches!(key.trim(), "serde" | "serde_json")
    )));
    for path in ["src/cache.rs", "src/song.rs"] {
        let source = read_source(simfile.join(path)).unwrap();
        assert!(!source.contains("serde::") && !source.contains("serde_json::"), "{path}");
        assert!(!source.contains("Serialize, Deserialize"), "{path}");
    }
    let cache = read_source(simfile.join("src/cache.rs")).unwrap();
    assert!(cache.contains("bincode::decode_from_slice::<CachedSong, _>"));
    assert!(cache.contains("bincode::decode_from_slice::<CachedChartPayload, _>"));
}

#[test]
fn first_party_runtime_manifests_have_no_serde_or_platform_binding_crates() {
    fn check_manifest(path: &Path) {
        let manifest = read_source(path).unwrap();
        let mut runtime = false;
        for line in manifest.lines().map(str::trim) {
            if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                runtime = matches!(section, "dependencies" | "build-dependencies")
                    || (section.starts_with("target.")
                        && (section.ends_with(".dependencies")
                            || section.ends_with(".build-dependencies")));
            } else if runtime && let Some((key, value)) = line.split_once('=') {
                let key = key.trim();
                let forbidden = [
                    "serde", "serde_json", "serde_core", "serde_derive",
                    "windows", "windows-sys", "windows-link", "libc",
                ];
                assert!(
                    !forbidden.contains(&key)
                        && !forbidden.iter().any(|name| value.contains(&format!("package = \"{name}\""))),
                    "{} has a forbidden runtime dependency: {line}",
                    path.display(),
                );
            }
        }
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    check_manifest(&root.join("Cargo.toml"));
    let mut directories = vec![root.join("crates")];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            if entry.file_type().unwrap().is_dir() && name != "target" && name != ".git" {
                directories.push(entry.path());
            } else if name == "Cargo.toml" {
                check_manifest(&entry.path());
            }
        }
    }
    let source = read_source(root.join("crates/deadlib-render-core/src/lib.rs")).unwrap();
    assert!(!source.contains("serde::") && !source.contains("#[serde("));
}

#[test]
fn chart_movie_seed_uses_native_crc32() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let chart = root.join("crates/deadsync-chart");
    let manifest = read_source(chart.join("Cargo.toml")).unwrap();
    assert!(!manifest.contains("crc32fast"));
    assert!(manifest.contains("deadlib-compress"));
    let source = read_source(chart.join("src/background.rs")).unwrap();
    assert!(source.contains("use deadlib_compress::checksum::crc32;"));
    let checksum = read_source(root.join("crates/deadlib-compress/Cargo.toml")).unwrap();
    let runtime = checksum.split("[dev-dependencies]").next().unwrap();
    assert!(!runtime.contains("[dependencies]"));
}

#[test]
fn profile_and_player_option_masks_use_native_bit_masks() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (owner, source) in [
        ("deadsync-profile", "src/lib.rs"),
        ("deadsync-theme-simply-love", "src/screens/player_options/state.rs"),
    ] {
        let crate_dir = root.join("crates").join(owner);
        let manifest = read_source(crate_dir.join("Cargo.toml")).unwrap();
        assert!(!manifest.contains("bitflags"));
        assert!(manifest.contains("deadlib-collection"));
        let source = read_source(crate_dir.join(source)).unwrap();
        assert!(!source.contains("use bitflags::") && !source.contains("bitflags!"));
        assert!(source.contains("bit_mask!"));
    }
    let collection = read_source(root.join("crates/deadlib-collection/Cargo.toml")).unwrap();
    assert!(!collection.split("[dev-dependencies]").next().unwrap().contains("[dependencies]"));
}

#[test]
fn build_asset_copy_has_no_external_dependency() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = read_source(root.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let build = read_source(root.join("build.rs")).unwrap();
    assert!(!manifest.contains("fs_extra"));
    assert!(!lock.contains("name = \"fs_extra\""));
    assert!(!build.contains("fs_extra"));
    assert!(build.contains("asset_copy::copy_assets"));
    assert!(root.join("build_support/copy_assets.rs").is_file());
}

#[test]
fn first_party_hash_tables_use_native_fx() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut manifests = vec![root.join("Cargo.toml")];
    for entry in std::fs::read_dir(root.join("crates")).unwrap() {
        let path = entry.unwrap().path().join("Cargo.toml");
        if path.is_file() {
            manifests.push(path);
        }
    }
    for path in manifests {
        let manifest = read_source(&path).unwrap();
        assert!(!manifest.contains("rustc-hash"), "{}", path.display());
    }
    let manifest = read_source(root.join("crates/deadlib-hash/Cargo.toml")).unwrap();
    assert!(!manifest.contains("dependencies]"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for package in lock.split("[[package]]") {
        if package.contains("name = \"deadlib-") || package.contains("name = \"deadsync") {
            assert!(!package.contains("\"rustc-hash"), "{package}");
        }
    }
}

#[test]
fn gzip_runtime_uses_native_compression() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (owner, source) in [
        ("deadsync-import", "src/itg.rs"),
        ("deadsync-updater", "src/apply_unix.rs"),
    ] {
        let dir = root.join("crates").join(owner);
        let manifest = read_source(dir.join("Cargo.toml")).unwrap();
        let runtime = manifest.split("[dev-dependencies]").next().unwrap();
        assert!(!runtime.lines().any(|line| line.trim_start().starts_with("flate2 =")));
        assert!(runtime.contains("deadlib-compress"));
        let source = read_source(dir.join(source)).unwrap();
        let runtime = source.split("mod tests {").next().unwrap();
        assert!(!runtime.contains("flate2::"));
    }
    let manifest = read_source(root.join("crates/deadlib-compress/Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!runtime.contains("[dependencies]"));
    assert!(!runtime.contains("[build-dependencies]"));
}

#[test]
fn tar_runtime_uses_native_archive_reader() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = read_source(root.join("crates/deadsync-updater/Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!runtime.lines().any(|line| line.trim_start().starts_with("tar =")));
    assert!(runtime.contains("deadlib-archive"));
    let source = read_source(root.join("crates/deadsync-updater/src/apply_unix.rs")).unwrap();
    assert!(source.contains("deadlib_archive::tar::Reader"));
    assert!(!source.contains("use tar::Archive;"));
    let archive = read_source(root.join("crates/deadlib-archive/Cargo.toml")).unwrap();
    assert!(archive.contains("zip = [\"dep:deadlib-compress\"]"));
    assert!(archive.contains("deadlib-compress = { path = \"../deadlib-compress\", optional = true }"));
    assert_eq!(archive.matches("dependencies]").count(), 1);
    let dependencies = archive.split_once("[dependencies]").unwrap().1
        .split_once("[lints.clippy]").unwrap().0;
    assert_eq!(dependencies.lines().filter(|line| !line.trim().is_empty()).count(), 1);
}

#[test]
fn zip_runtime_uses_native_archive_reader() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for owner in ["deadsync-updater", "deadsync-online", "deadsync-shell"] {
        let manifest = read_source(root.join("crates").join(owner).join("Cargo.toml")).unwrap();
        let runtime = manifest.split("[dev-dependencies]").next().unwrap();
        assert!(runtime.contains("deadlib-archive = { path = \"../deadlib-archive\", features = [\"zip\"] }"));
        assert!(!runtime.lines().any(|line| line.trim_start().starts_with("zip =")));
    }
}

#[test]
fn qr_runtime_uses_dependency_free_native_image_encoder() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-theme-simply-love");
    let manifest = read_source(owner.join("Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!runtime.lines().any(|line| line.trim_start().starts_with("qrcodegen =")));
    let source = production_source(&owner.join("src/screens/components/shared/qr_code.rs"));
    assert!(source.contains("deadlib_image::qr::"));
    assert!(!source.contains("qrcodegen::"));
    let image = read_source(root.join("crates/deadlib-image/Cargo.toml")).unwrap();
    let dependencies = image.split_once("[dependencies]").unwrap().1;
    assert!(dependencies.trim().is_empty());
}

#[test]
fn logging_runtime_uses_dependency_free_native_backend() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let platform = root.join("crates/deadlib-platform");
    let manifest = read_source(platform.join("Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(runtime.contains("deadlib-log = { path = \"../deadlib-log\" }"));
    assert!(!runtime.lines().any(|line| line.trim_start().starts_with("env_logger =")));
    let source = production_source(&platform.join("src/logging.rs"));
    assert!(source.contains("deadlib_log::"));
    assert!(!source.contains("env_logger::"));
    let filter = production_source(&platform.join("src/logging/filter.rs"));
    assert!(filter.contains("Directive::new(\"ureq_proto::util\", LevelFilter::Off)"));
    let native = read_source(root.join("crates/deadlib-log/Cargo.toml")).unwrap();
    assert!(!native.contains("dependencies]"));
}

#[test]
fn migrated_device_configs_use_native_serialization() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (name, config) in [
        ("deadsync-reflex", "src/config.rs"),
        ("deadsync-input-fsr", "src/teejusb/config.rs"),
    ] {
        let owner = root.join("crates").join(name);
        let manifest = read_source(owner.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("deadlib-serialize"));
        assert!(!manifest.lines().any(|line| line.split_once('=').is_some_and(
            |(key, _)| matches!(key.trim(), "serde" | "serde_json")
        )));
        let source = read_source(owner.join(config)).unwrap();
        assert!(source.contains("json::decode_slice"));
        assert!(source.contains("json::to_vec_pretty"));
        for file in rust_files(&owner.join("src")) {
            let source = read_source(file).unwrap();
            assert!(!source.contains("serde::") && !source.contains("serde_json::"));
        }
    }
}

#[test]
fn ffprobe_metadata_uses_native_borrowed_serialization() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadlib-video");
    let manifest = read_source(owner.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("deadlib-serialize"));
    assert!(!manifest.lines().any(|line| line.split_once('=').is_some_and(
        |(key, _)| matches!(key.trim(), "serde" | "serde_json")
    )));
    let schema = read_source(owner.join("src/probe_json.rs")).unwrap();
    assert!(schema.contains("Option<&'a str>"));
    assert!(schema.contains("json_decode_struct!"));
    let source = read_source(owner.join("src/lib.rs")).unwrap();
    assert!(source.contains("json::decode_slice"));
    assert!(!source.contains("serde_json::"));
    assert!(root.join("tools/json-reference/tests/probe.rs").is_file());
}

#[test]
fn updater_uses_native_release_cache_and_journal_serialization() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-updater");
    let manifest = read_source(owner.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("deadlib-serialize"));
    assert!(!manifest.lines().any(|line| line.split_once('=').is_some_and(
        |(key, _)| matches!(key.trim(), "serde" | "serde_json")
    )));
    assert!(manifest.contains("deadlib-net = { path = "));
    for file in rust_files(&owner.join("src")) {
        let source = read_source(file).unwrap();
        assert!(!source.contains("serde::") && !source.contains("serde_json::"));
    }
    assert!(read_source(owner.join("src/wire.rs")).unwrap().contains("json::try_to_vec_pretty"));
    assert!(root.join("tools/json-reference/tests/release_cache_journal.rs").is_file());
}

#[test]
fn noteskin_runtime_uses_native_json_and_reference_only_dev_dependencies() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-noteskin");
    let manifest = read_source(owner.join("Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    let dev = reference_dependencies(owner.file_name().unwrap().to_str().unwrap());
    assert!(runtime.contains("deadlib-serialize"));
    assert!(!runtime.contains("serde =") && !runtime.contains("serde_json"));
    assert!(dev.contains("serde_json ="));
    assert!(read_source(owner.join("src/pack/wire.rs")).unwrap()
        .contains("json_decode_struct!(deny_unknown"));
    assert!(read_source(owner.join("src/pack.rs")).unwrap().contains("json::decode_slice"));
    assert!(read_source(owner.join("src/runtime.rs")).unwrap().contains("json::decode_str"));
    assert!(!read_source(owner.join("src/actor.rs")).unwrap().contains("serde::"));
    assert!(root.join("tools/json-reference/tests/noteskin_pack.rs").is_file());
}

#[test]
fn local_score_persistence_uses_native_serialization() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-score");
    let manifest = read_source(owner.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("deadlib-serialize"));
    assert!(!manifest.contains("serde"));
    for file in rust_files(&owner.join("src")) {
        let source = read_source(file).unwrap();
        assert!(!source.contains("serde::") && !source.contains("serde_json::"));
    }
    assert!(read_source(owner.join("src/itl/wire.rs")).unwrap().contains("with decode_itl_ex"));
    assert!(read_source(owner.join("src/ghost.rs")).unwrap().contains("json::decode_slice"));
    assert!(root.join("tools/json-reference/tests/score_persistence.rs").is_file());
}

#[test]
fn shell_local_persistence_uses_native_serialization() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-shell");
    assert!(read_source(owner.join("Cargo.toml")).unwrap().contains("deadlib-serialize"));
    for file in [
        "src/coin.rs",
        "src/coin/bookkeeping.rs",
        "src/sync_analysis_cache.rs",
        "src/sync_analysis_cache/wire.rs",
    ] {
        let source = read_source(owner.join(file)).unwrap();
        assert!(!source.contains("serde::") && !source.contains("serde_json::"));
    }
    let cache = read_source(owner.join("src/sync_analysis_cache.rs")).unwrap();
    assert!(cache.contains("json::decode_slice") && cache.contains("payload.append_json"));
    assert!(root.join("tools/json-reference/tests/shell_persistence.rs").is_file());
}

#[test]
fn shell_has_no_runtime_serde_dependency() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-shell");
    let manifest = read_source(owner.join("Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    let dev = reference_dependencies(owner.file_name().unwrap().to_str().unwrap());
    assert!(runtime.contains("deadlib-serialize"));
    assert!(!runtime.contains("serde =") && !runtime.contains("serde_json"));
    assert!(dev.contains("serde =") && dev.contains("serde_json"));
    for file in [
        "src/live_case.rs",
        "src/live_case/wire.rs",
        "src/app/live_case.rs",
        "src/app/live_case/wire.rs",
        "src/frame_pacing_trace.rs",
        "src/frame_pacing_trace/wire.rs",
    ] {
        let source = read_source(owner.join(file)).unwrap();
        let runtime = source.split("#[cfg(test)]").next().unwrap();
        assert!(!runtime.contains("serde::") && !runtime.contains("serde_json::"));
    }
    assert!(read_source(owner.join("src/live_case.rs")).unwrap().contains("json::decode_slice"));
    assert!(read_source(owner.join("src/app/live_case.rs")).unwrap().contains("json::to_vec_pretty"));
    assert!(root.join("tools/json-reference/tests/perf_case.rs").is_file());
}

#[test]
fn pack_browser_responses_use_native_json() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-online");
    assert!(read_source(owner.join("Cargo.toml")).unwrap().contains("deadlib-serialize"));
    for module in ["popular_packs", "smo_search", "smo_details"] {
        for file in [format!("src/{module}.rs"), format!("src/{module}/wire.rs")] {
            let source = read_source(owner.join(file)).unwrap();
            assert!(!source.contains("serde::") && !source.contains("serde_json::"));
        }
    }
    assert!(read_source(owner.join("src/smo_details/wire.rs")).unwrap().contains("project_string"));
    assert!(root.join("tools/json-reference/tests/pack_browser.rs").is_file());
}

#[test]
fn rip_chart_and_author_readers_use_native_json() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-online/src/rip_packs");
    for module in ["pages", "authors"] {
        for file in [format!("{module}.rs"), format!("{module}/wire.rs")] {
            let source = read_source(owner.join(file)).unwrap();
            assert!(!source.contains("serde::") && !source.contains("serde_json::"));
        }
    }
    let chart = read_source(owner.join("pages/wire.rs")).unwrap();
    assert!(chart.contains("decode_str::<Combined>") && chart.contains("parse_independent"));
    assert!(root.join("tools/json-reference/tests/rip_chart_authors.rs").is_file());
}

#[test]
fn rip_list_and_cache_readers_use_native_json() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let owner = root.join("crates/deadsync-online/src/rip_packs");
    for file in ["lists.rs", "lists/wire.rs"] {
        let source = read_source(owner.join(file)).unwrap();
        assert!(!source.contains("serde::") && !source.contains("serde_json::"));
    }
    let wire = read_source(owner.join("lists/wire.rs")).unwrap();
    assert!(wire.contains("read_u32") && wire.contains("read_u64"));
    assert!(root.join("tools/json-reference/tests/rip_lists.rs").is_file());
}

#[test]
fn internal_inline_collections_are_owned_by_deadlib_collection() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crates = root.join("crates");
    let owner = crates.join("deadlib-collection");
    let mut failures = Vec::new();
    for entry in fs::read_dir(&crates).unwrap() {
        let path = entry.unwrap().path();
        let manifest = path.join("Cargo.toml");
        if path == owner || !manifest.is_file() {
            continue;
        }
        if read_source(&manifest).unwrap().lines().any(|line| {
            line.split_once('=').is_some_and(|(name, _)| matches!(name.trim(), "smallvec" | "arrayvec"))
        }) {
            failures.push(rel_path(&root, &manifest));
        }
        for directory in ["src", "tests", "examples"] {
            for file in rust_files(&path.join(directory)) {
                let source = read_source(&file).unwrap();
                if source.contains("smallvec::") || source.contains("arrayvec::") {
                    failures.push(rel_path(&root, &file));
                }
            }
        }
    }
    assert!(failures.is_empty(), "internal inline collections bypass deadlib-collection: {failures:?}");
}

#[test]
fn software_presentation_is_owned_by_the_native_backend() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let backend = root.join("crates/deadlib-render-backend-software");
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let renderer = read_source(backend.join("src/lib.rs")).unwrap();
    for dependency in [
        "softbuffer",
        "as-raw-xcb-connection",
        "memmap2",
        "rustix",
        "tiny-xlib",
        "wayland-client",
        "wayland-backend",
        "wayland-sys",
        "x11rb",
    ] {
        assert!(!manifest.contains(&format!("{dependency} =")), "{dependency}");
    }
    assert!(!lock.contains("name = \"softbuffer\""));
    assert!(!renderer.contains("softbuffer::"));
    assert!(renderer.contains("surface: surface::Surface"));
    for platform in ["win32.rs", "macos.rs", "unix/x11.rs", "unix/wayland.rs"] {
        assert!(backend.join("src/surface").join(platform).is_file());
    }
}

#[test]
fn profiles_and_palettes_use_dependency_free_native_uuids() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let package = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-uuid\""))
        .expect("native UUID package");
    assert!(!package.contains("dependencies ="));
    for owner in ["deadsync-profile", "deadsync-config"] {
        let manifest = read_source(root.join(format!("crates/{owner}/Cargo.toml"))).unwrap();
        assert!(manifest.contains("deadlib-uuid"));
        assert!(!manifest.lines().any(|line| line.starts_with("uuid =")));
    }
}

#[test]
fn thread_randomness_is_owned_by_dependency_free_deadlib_random() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.lines().any(|line| line == "name = \"rand\""));
    let package = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-random\""))
        .expect("native random package");
    assert!(!package.contains("dependencies ="));
    for owner in [
        "deadsync-online",
        "deadsync-updater",
        "deadsync-shell",
        "deadsync-theme-simply-love",
    ] {
        let manifest = read_source(root.join(format!("crates/{owner}/Cargo.toml"))).unwrap();
        assert!(manifest.contains("deadlib-random"));
    }
}

#[test]
fn sha256_is_owned_by_dependency_free_deadlib_hash() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("name = \"sha2\""));
    for owner in ["deadsync-updater", "deadsync-shell"] {
        let manifest = read_source(root.join("crates").join(owner).join("Cargo.toml")).unwrap();
        assert!(!manifest.lines().any(|line| line.trim_start().starts_with("sha2 =")));
        assert!(manifest.contains("deadlib-hash ="));
    }
    let hash = read_source(root.join("crates/deadlib-hash/Cargo.toml")).unwrap();
    assert!(!hash.contains("dependencies]"));
    let source = read_source(root.join("crates/deadsync-updater/src/download.rs")).unwrap();
    assert!(source.contains("deadlib_hash::sha256(bytes)"));
    assert!(!source.contains("sha2::"));
}

#[test]
fn paced_vulkan_owns_its_vulkan_resources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let backend = root.join("crates/deadlib-render-backend-vulkan");
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    assert!(!manifest.lines().any(|line| line.trim_start().starts_with("wgpu =")));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("name = \"ash\""));
    let package = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-render-backend-vulkan\""))
        .expect("game Vulkan package");
    let dependencies = package.split_once("dependencies = [").unwrap().1;
    for dependency in dependencies.split(']').next().unwrap().lines().map(str::trim) {
        assert!(
            dependency.is_empty() || dependency.starts_with("\"deadlib-"),
            "external Vulkan dependency {dependency}"
        );
    }
    let dispatch = read_source(backend.join("src/api.rs")).unwrap();
    assert!(dispatch.contains("VulkanLoader::open()"));
    assert!(dispatch.contains("DeviceFns::load("));
    let owner = read_source(backend.join("src/lib.rs")).unwrap();
    assert!(owner.contains("mod paced;"));
    assert!(owner.contains("pub use paced::{State, Texture, TextureLookup};"));
    for file in [
        "context.rs", "swapchain.rs", "queue.rs", "clear.rs",
        "resources.rs", "textures.rs", "pipelines.rs", "scene.rs",
        "offscreen.rs", "retire.rs", "assets.rs", "backend.rs", "completion.rs",
        "memory.rs", "descriptors.rs", "adapter.rs",
    ] {
        let source = read_source(backend.join("src/paced").join(file)).unwrap();
        assert!(!source.contains("wgpu::"), "{file} borrows the reference driver");
        assert!(!source.contains("as_hal"), "{file} borrows wgpu's native handles");
    }
    let context = read_source(backend.join("src/paced/context.rs")).unwrap();
    let adapter = read_source(backend.join("src/paced/adapter.rs")).unwrap();
    let swapchain = read_source(backend.join("src/paced/swapchain.rs")).unwrap();
    assert!(context.contains("create_instance(") && context.contains("create_device("));
    assert!(context.contains("adapter::select(") && adapter.contains("get_physical_device_features2(") && adapter.contains("surface_contract(") && adapter.contains("require_formats("));
    assert!(swapchain.contains("native_min_image_count("));
    assert!(swapchain.contains("acquire_next_image(") && swapchain.contains("queue_present("));
    let pipelines = read_source(backend.join("src/paced/pipelines.rs")).unwrap();
    let scene = read_source(backend.join("src/paced/scene.rs")).unwrap();
    assert!(pipelines.contains("include_bytes!") && pipelines.contains("create_graphics_pipeline("));
    assert!(scene.contains("resolve_textured_meshes(") && scene.contains("cmd_draw_indexed("));
    let offscreen = read_source(backend.join("src/paced/offscreen.rs")).unwrap();
    let textures = read_source(backend.join("src/paced/textures.rs")).unwrap();
    assert!(scene.contains("resolve_render_target_textured_mesh_geometries("));
    assert!(offscreen.contains("self.retired.push(last,") && offscreen.contains("self.retired.collect(completed)"));
    assert!(textures.contains("record_updates(") && textures.contains("cmd_copy_buffer_to_image("));
    let assets = read_source(backend.join("src/paced/assets.rs")).unwrap();
    assert!(assets.contains("finish_pending(") && assets.contains("self.pending_retired.push("));
    let facade = read_source(root.join("crates/deadlib-render/src/lib.rs")).unwrap();
    assert!(facade.contains("all(not(target_pointer_width = \"32\"), not(target_vendor = \"win7\"))"));
    assert!(facade.contains("vulkan::State::new_with_instance_names("));
    assert!(!facade.contains("wgpu_core"));
    let completion = read_source(backend.join("src/paced/completion.rs")).unwrap();
    assert!(completion.contains("#[cfg(not(target_os = \"windows\"))]") && completion.contains("const fn current_host_nanos() -> u64") && completion.contains("ClockDomainTrace::Unknown"));
    assert!(adapter.contains("reference_exposes_nvidia(") && adapter.contains("optimus_blocks_presentation("));
    let memory = read_source(backend.join("src/paced/memory.rs")).unwrap();
    let descriptors = read_source(backend.join("src/paced/descriptors.rs")).unwrap();
    assert!(memory.contains("FreeRanges") && memory.contains("MemoryDedicatedAllocateInfo"));
    assert!(descriptors.contains("FREE_DESCRIPTOR_SET") && descriptors.contains("reset_descriptor_pool("));
    assert!(!manifest.lines().any(|line| line.trim_start().starts_with("naga =")));
}

#[test]
fn bincode_wire_schemas_are_dependency_free_and_nonprocedural() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let codec = root.join("crates/deadlib-bincode");
    let manifest = read_source(codec.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!manifest.contains("dependencies]"));
    assert!(!codec.join("build.rs").exists());
    assert!(!codec.join("derive").exists());
    assert!(!lock.contains("name = \"deadlib-bincode-derive\""));
    assert!(!read_source(codec.join("src/lib.rs"))
        .unwrap()
        .contains("bincode_derive::"));
    let wire = read_source(codec.join("src/wire.rs")).unwrap();
    for define in [
        "macro_rules! wire_struct",
        "macro_rules! wire_enum",
        "macro_rules! wire_unit_enum",
    ] {
        assert!(wire.contains(define), "{define}");
    }
    assert!(!wire.contains("proc_macro"));
}

#[test]
fn opengl_scene_uses_native_contexts_on_all_desktops() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for package in [
        "glutin",
        "glutin_egl_sys",
        "glutin_glx_sys",
        "glutin_wgl_sys",
        "gl_generator",
        "khronos_api",
        "glow",
        "metal",
    ] {
        assert!(
            !lock.contains(&format!("name = \"{package}\"")),
            "{package}"
        );
    }
    let adapter = read_source(root.join("crates/deadlib-render/src/opengl.rs")).unwrap();
    assert!(adapter.contains("SceneRenderer::new_win32"));
    assert!(adapter.contains("SceneRenderer::new_current"));
    for (file, native_call) in [
        (
            "deadlib-render-backend-gl/src/wgl.rs",
            "wglCreateContext",
        ),
        ("deadlib-render/src/opengl/egl.rs", "eglCreateContext"),
        ("deadlib-render/src/opengl/cgl.rs", "deadlib_cgl_create"),
        ("deadlib-render/src/opengl/cgl.m", "NSOpenGLContext"),
    ] {
        let source = read_source(root.join("crates").join(file)).unwrap();
        assert!(source.contains(native_call), "{file}");
        assert!(!source.contains("glutin::"), "{file}");
    }
}

#[test]
fn renderer_workspace_has_no_wgpu_or_runtime_shader_compiler() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(!root.join("crates/deadlib-render-backend-wgpu").exists());
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for prefix in ["wgpu", "naga", "gpu-allocator", "pollster"] {
        assert!(!lock.contains(&format!("name = \"{prefix}\"")));
        assert!(!lock.contains(&format!("name = \"{prefix}-")));
    }
    let facade = read_source(root.join("crates/deadlib-render/src/lib.rs")).unwrap();
    assert!(facade.contains("vulkan::State::new_with_instance_names("));
    assert!(!facade.contains("VulkanPaced"));
    assert!(!facade.contains("DEADSYNC_NATIVE_VULKAN_PREVIEW"));
    let app = read_source(root.join("Cargo.toml")).unwrap();
    assert!(!app.contains("deadlib-render-backend-wgpu"));
    for name in ["deadlib-render", "deadsync-shell", "deadsync-theme", "deadsync-theme-simply-love"] {
        let manifest = read_source(root.join("crates").join(name).join("Cargo.toml")).unwrap();
        assert!(!manifest.contains("wgpu-backends"));
        assert!(!manifest.contains("native-wgpu-vulkan-preview"));
    }
}

#[test]
fn render_backend_names_are_canonical() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let mut backends: Vec<_> = lock
        .lines()
        .filter_map(|line| line.strip_prefix("name = \"deadlib-render-backend-"))
        .filter_map(|name| name.strip_suffix('"'))
        .collect();
    backends.sort_unstable();
    assert_eq!(backends, ["directx", "gl", "metal", "software", "vulkan"]);
}

#[test]
fn vulkan_has_one_choice_with_capability_based_presentation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let backend = root.join("crates/deadlib-render-backend-vulkan");
    let owner = read_source(backend.join("src/lib.rs")).unwrap();
    let facade = read_source(root.join("crates/deadlib-render/src/lib.rs")).unwrap();
    let core = read_source(root.join("crates/deadlib-render-core/src/lib.rs")).unwrap();
    let theme = read_source(root.join("crates/deadsync-theme/src/runtime.rs")).unwrap();
    assert!(owner.contains("pub use paced::{State, Texture, TextureLookup};"));
    assert!(!owner.contains("pub mod paced;"));
    assert!(!owner.contains("pub struct State"));
    assert!(!backend.join("src/shaders").exists());
    assert!(!backend.join("src/staging_tests.rs").exists());
    assert!(!backend.join("build.rs").exists());
    assert!(!facade.contains("VulkanPaced"));
    assert!(!core.contains("VulkanPaced"));
    assert!(!theme.contains("VulkanPaced"));
    assert_eq!(facade.matches("BackendType::Vulkan =>").count(), 1);
    for source in [&facade, &core, &theme] {
        for removed in [
            "VulkanPreview",
            "MetalPreview",
            "OpenGLPreview",
            "OpenGlPreview",
        ] {
            assert!(!source.contains(removed), "{removed}");
        }
    }
    let context = read_source(backend.join("src/paced/context.rs")).unwrap();
    assert!(context.contains("interop::SURFACE_CAPABILITIES_EXTENSION"));
    assert!(context.contains("ModernPresentation::probe("));
    assert!(!context.contains("preview_requested"));
    assert!(facade.contains("options.vulkan_instance_names"));
}

#[test]
fn vulkan_wsi_is_dependency_free_and_explicitly_bridged() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let backend = root.join("crates/deadlib-render-backend-vulkan/wsi");
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    assert!(backend.join("src/interop.rs").is_file());
    assert!(!backend.join("build.rs").exists());
    let mut dependencies = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            dependencies = line.contains("dependencies");
        } else if dependencies && !line.is_empty() && !line.starts_with('#') {
            panic!("Vulkan WSI has a Cargo dependency: {line}");
        }
    }
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let package = lock
        .split("[[package]]")
        .find(|section| section.contains("name = \"deadlib-vulkan-wsi\""))
        .expect("workspace lock entry");
    assert!(!package.contains("dependencies ="));
    for owner in ["crates/deadlib-render", ""] {
        let production = read_source(root.join(owner).join("Cargo.toml")).unwrap();
        assert!(
            !production
                .lines()
                .any(|line| line.trim_start().starts_with("deadlib-vulkan-wsi ="))
        );
    }
    let bridge = read_source(root.join("crates/deadlib-render-backend-vulkan/Cargo.toml")).unwrap();
    assert!(bridge.contains("deadlib-vulkan-wsi = { path = \"wsi\" }"));
}

#[test]
fn opengl_backend_is_dependency_free_and_explicitly_bridged() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let name = "deadlib-render-backend-gl";
    let backend = root.join("crates").join(name);
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    assert!(backend.join("src/renderer.rs").is_file());
    assert!(!backend.join("build.rs").exists());
    let mut dependencies = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            dependencies = line.contains("dependencies");
        } else if dependencies && !line.is_empty() && !line.starts_with('#') {
            panic!("OpenGL backend has a Cargo dependency: {line}");
        }
    }
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let package = lock
        .split("[[package]]")
        .find(|section| section.contains(&format!("name = \"{name}\"")))
        .expect("workspace lock entry");
    assert!(!package.contains("dependencies ="));
    let app = read_source(root.join("Cargo.toml")).unwrap();
    assert!(
        !app.lines()
            .any(|line| line.trim_start().starts_with(&format!("{name} =")))
    );
    let bridge = read_source(root.join("crates/deadlib-render/Cargo.toml")).unwrap();
    assert!(bridge.contains(
        "deadlib-render-backend-gl = { path = \"../deadlib-render-backend-gl\" }"
    ));
    let facade = read_source(root.join("crates/deadlib-render/src/lib.rs")).unwrap();
    assert_eq!(facade.matches("BackendType::OpenGL =>").count(), 1);
    assert!(facade.contains("mod opengl;"));
}

#[test]
fn directx_backend_is_dependency_free_and_explicitly_bridged() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let name = "deadlib-render-backend-directx";
    let backend = root.join("crates").join(name);
    for file in [
        "src/abi.rs",
        "src/renderer.rs",
        "shaders/sprite.hlsl",
        "src/scene.rs",
        "src/scene_d3d.rs",
        "src/scene_d3d/record.rs",
        "src/scene_d3d/resources.rs",
        "shaders/scene.hlsl",
        "shaders/vs_sprite.dxbc",
        "shaders/vs_sprite_strip.dxbc",
        "shaders/ps_sprite.dxbc",
        "shaders/ps_yuv.dxbc",
        "shaders/vs_mesh.dxbc",
        "shaders/ps_mesh.dxbc",
        "shaders/vs_model.dxbc",
        "shaders/ps_model.dxbc",
        "shaders/vs_indexed.dxbc",
        "shaders/vs_strip.dxbc",
        "shaders/ps_main.dxbc",
    ] {
        assert!(backend.join(file).is_file(), "missing {file}");
    }
    assert!(!backend.join("build.rs").exists());
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    let mut dependencies = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            dependencies = line.contains("dependencies");
        } else if dependencies && !line.is_empty() && !line.starts_with('#') {
            panic!("DirectX backend has a Cargo dependency: {line}");
        }
    }
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let package = lock
        .split("[[package]]")
        .find(|section| section.contains(&format!("name = \"{name}\"")))
        .expect("workspace lock entry");
    assert!(!package.contains("dependencies ="));
    for owner in [
        "",
        "crates/deadlib-render-backend-vulkan",
        "crates/deadlib-render-backend-gl",
        "crates/deadlib-render-backend-metal",
        "crates/deadlib-render-backend-vulkan/wsi",
        "crates/deadlib-render-backend-software",
    ] {
        let manifest = read_source(root.join(owner).join("Cargo.toml")).unwrap();
        assert!(
            !manifest
                .lines()
                .any(|line| line.trim_start().starts_with(&format!("{name} =")))
        );
    }
    let abi = read_source(backend.join("src/abi.rs")).unwrap();
    assert!(
        !abi.contains("D3DCompile"),
        "shader compilation must remain offline"
    );
    let facade = read_source(root.join("crates/deadlib-render/src/lib.rs")).unwrap();
    assert_eq!(facade.matches("BackendType::DirectX =>").count(), 1);
    assert!(facade.contains(
        "#[cfg(all(target_os = \"windows\", not(target_vendor = \"win7\")))]\nmod directx;"
    ));
    let manifest = read_source(root.join("crates/deadlib-render/Cargo.toml")).unwrap();
    assert!(manifest.contains("deadlib-render-backend-directx = { path = \"../deadlib-render-backend-directx\" }"));
    let windows = manifest.split("[target.'cfg(all(target_os = \"windows\", not(target_vendor = \"win7\")))'.dependencies]").nth(1).unwrap().split('[').next().unwrap();
    assert!(windows.contains("deadlib-render-backend-directx"));
    assert!(root.join("crates/deadlib-render/src/directx.rs").is_file());
}

#[test]
fn metal_backend_is_dependency_free_and_explicitly_bridged() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let name = "deadlib-render-backend-metal";
    let backend = root.join("crates").join(name);
    assert!(backend.join("src/renderer.rs").is_file());
    assert!(backend.join("shaders/sprite.metal").is_file());
    assert!(backend.join("shaders/scene.metal").is_file());
    assert!(backend.join("src/scene_metal.rs").is_file());
    assert!(backend.join("src/presentation.rs").is_file());
    assert!(backend.join("src/presentation_metal.rs").is_file());
    assert!(!backend.join("build.rs").exists());
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    let mut dependencies = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            dependencies = line.contains("dependencies");
        } else if dependencies && !line.is_empty() && !line.starts_with('#') {
            panic!("Metal backend has a Cargo dependency: {line}");
        }
    }
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let package = lock
        .split("[[package]]")
        .find(|section| section.contains(&format!("name = \"{name}\"")))
        .expect("workspace lock entry");
    assert!(!package.contains("dependencies ="));
    let app = read_source(root.join("Cargo.toml")).unwrap();
    assert!(
        !app.lines()
            .any(|line| line.trim_start().starts_with(&format!("{name} =")))
    );
    let bridge = read_source(root.join("crates/deadlib-render/Cargo.toml")).unwrap();
    assert!(bridge.contains("deadlib-render-backend-metal = { path = \"../deadlib-render-backend-metal\" }"));
    let facade = read_source(root.join("crates/deadlib-render/src/lib.rs")).unwrap();
    assert_eq!(facade.matches("BackendType::Metal =>").count(), 1);
    assert!(facade.contains("#[cfg(target_os = \"macos\")]\nmod metal;"));
}

#[test]
fn software_raster_workers_are_native_and_rayon_free() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let backend = root.join("crates/deadlib-render-backend-software");
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let renderer = read_source(backend.join("src/lib.rs")).unwrap();
    assert!(!manifest.lines().any(|line| line.trim_start().starts_with("rayon =")));
    assert!(!lock.contains("name = \"rayon\""));
    assert!(!lock.contains("name = \"rayon-core\""));
    assert!(!renderer.contains("rayon::"));
    assert!(renderer.contains("worker_pool.run("));
    assert!(backend.join("src/worker_pool.rs").is_file());
}

#[test]
fn vulkan_window_surfaces_are_owned_by_the_native_backend() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let backend = root.join("crates/deadlib-render-backend-vulkan");
    let manifest = read_source(backend.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let renderer = read_source(backend.join("src/paced/context.rs")).unwrap();
    assert!(!manifest.contains("ash-window ="));
    assert!(!lock.contains("name = \"ash-window\""));
    assert!(!renderer.contains("ash_window::"));
    assert!(renderer.contains("native_surface::InstanceExtensions::new"));
    assert!(renderer.contains("native_surface::create_surface"));
}

#[test]
fn native_directories_are_owned_by_dependency_free_deadlib_os() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let os = root.join("crates/deadlib-os");
    let manifest = read_source(os.join("Cargo.toml")).unwrap();
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let platform = read_source(root.join("crates/deadlib-platform/src/dirs.rs")).unwrap();
    assert!(!lock.contains("name = \"directories\""));
    assert!(!lock.contains("name = \"dirs-sys\""));
    assert!(!manifest.contains(".dependencies]"));
    let deps = manifest.split_once("[dependencies]").unwrap().1.split('[').next().unwrap();
    assert!(deps.trim().is_empty());
    assert!(platform.contains("pub use deadlib_os::dirs"));
    assert!(os.join("src/dirs.rs").is_file());
}

#[test]
fn lighting_consumes_prepared_inputs_without_gameplay_or_chart_catalog_dependencies() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (name, forbidden_crate, forbidden_import) in [
        ("deadsync-lights", "deadsync-gameplay", "deadsync_gameplay"),
        ("deadsync-lights", "deadsync-input", "deadsync_input"),
        ("deadsync-lights", "deadsync-chart", "deadsync_chart"),
        ("deadsync-lights", "deadsync-rules", "deadsync_rules"),
        ("deadsync-smx", "deadsync-gameplay", "deadsync_gameplay"),
        ("deadsync-smx", "deadsync-score", "deadsync_score"),
    ] {
        let crate_dir = root.join("crates").join(name);
        let manifest = read_source(crate_dir.join("Cargo.toml")).expect("lighting manifest");
        assert!(!manifest.contains(forbidden_crate), "{name} depends on {forbidden_crate}");
        for file in production_rust_files(&crate_dir.join("src")) {
            assert!(
                !production_source(&file).contains(forbidden_import),
                "{} imports {forbidden_crate}",
                file.display(),
            );
        }
    }
}

#[test]
fn cabinet_light_preferences_do_not_depend_on_the_lighting_runtime() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in ["deadsync-core", "deadsync-config", "deadsync-profile"] {
        let crate_dir = root.join("crates").join(name);
        let manifest = read_source(crate_dir.join("Cargo.toml")).expect("crate manifest");
        assert!(
            !manifest.contains("deadsync-lights"),
            "{name} depends on lighting drivers"
        );
        for file in production_rust_files(&crate_dir.join("src")) {
            assert!(
                !production_source(&file).contains("deadsync_lights"),
                "{} imports the lighting runtime",
                file.display()
            );
        }
    }
}

#[test]
fn simply_love_test_lights_uses_shell_prepared_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    let manifest = read_source(theme.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    assert!(!manifest.contains("deadsync-lights"));

    let mut failures = Vec::new();
    for file in rust_files(&theme.join("src")) {
        let source = read_source(&file).expect("theme source should be readable");
        if source.contains("deadsync_lights") {
            failures.push(rel_path(&root, &file));
        }
    }
    assert!(
        failures.is_empty(),
        "Simply Love still imports the lights runtime:\n{}",
        failures.join("\n")
    );

    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("theme views should be readable");
    assert!(views.contains("pub struct LightsTestView"));
    let shell = read_source(root.join("crates/deadsync-shell/src/lighting.rs"))
        .expect("shell lighting owner should be readable");
    assert!(shell.contains("pub fn lights_test_view"));
    let smx_slots = shell
        .split_once("fn smx_slot_for_gameplay")
        .and_then(|(_, rest)| rest.split_once("#[cfg(test)]"))
        .map(|(body, _)| body)
        .expect("SMX gameplay slot mapping should be present");
    assert!(smx_slots.contains("play_style: PlayStyle"));
    assert!(smx_slots.contains("player_side: PlayerSide"));
    assert!(
        !smx_slots.contains("profile::"),
        "SMX gameplay slot mapping should use its explicit session inputs"
    );

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app owner should be readable");
    let sync_lights = app
        .split_once("fn sync_lights")
        .and_then(|(_, rest)| rest.split_once("fn deactivate_lighting"))
        .map(|(body, _)| body)
        .expect("shell lighting frame sync should be present");
    assert_eq!(
        sync_lights
            .matches("profile::get_session_snapshot()")
            .count(),
        1,
        "shell lighting should share one session snapshot per frame"
    );
    for repeated_session_read in [
        "profile::get_session_joined_mask()",
        "profile::get_session_play_style()",
        "profile::get_session_player_side()",
    ] {
        assert!(
            !sync_lights.contains(repeated_session_read),
            "shell lighting still locks session through {repeated_session_read}"
        );
    }
    let screen = read_source(theme.join("src/screens/test_lights.rs"))
        .expect("test-lights screen should be readable");
    assert!(screen.contains("lights: LightsTestView"));
}

#[test]
fn select_music_unlock_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    assert!(!screen.contains("deadsync_online::runtime::unlock_downloads_available"));
    assert!(!screen.contains("deadsync_online::runtime::take_ready_song_reload_request"));
    assert!(screen.contains("pub fn sync_runtime_view"));
    assert!(screen.contains("state.unlock_downloads_available"));
    assert!(screen.contains("if let Some(downloads) = view.downloads"));
    assert!(screen.contains("state.downloads = downloads"));

    let downloads = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/select_music/select_music_menu/downloads.rs",
    ))
    .expect("Select Music downloads source should be readable");
    for runtime_read in [
        "deadsync_online::runtime",
        "unlock_download_snapshots",
        "unlock_download_completion_counts",
    ] {
        assert!(
            !downloads.contains(runtime_read),
            "downloads presentation still reads runtime data through {runtime_read}"
        );
    }
    assert!(downloads.contains("snapshots: &[SelectMusicDownloadView]"));

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    assert!(
        views.contains("pub struct SelectMusicRuntimeView")
            && views.contains("pub struct SelectMusicDownloadView")
            && views.contains("pub downloads: Option<Vec<SelectMusicDownloadView>>")
    );
    let shell =
        read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music runtime view preparation should be readable");
    assert!(shell.contains("fn sync_select_music_runtime_view"));
    assert!(shell.contains("deadsync_online::runtime::unlock_downloads_available("));
    assert!(shell.contains("deadsync_online::runtime::unlock_download_snapshots_if_changed("));
    assert!(shell.contains("deadsync_online::runtime::take_ready_song_reload_request_if_changed("));
}

#[test]
fn select_music_arrow_offset_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell =
        read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music view preparation should be readable");

    assert!(!screen.contains("config::runtime::get().global_offset_seconds"));
    assert!(screen.contains("state.arrow_bounce_offset"));
    assert!(views.contains("pub arrow_bounce_offset: f32"));
    assert!(shell.contains("-10.0 * config.global_offset_seconds"));
    assert!(shell.contains("arrow_bounce_offset,"));
}

#[test]
fn select_music_session_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    let pack_sync = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music/pack_sync.rs"),
    )
    .expect("Select Music pack-sync source should be readable");
    for direct_access in [
        "profile::get_session_play_style",
        "profile::get_session_player_side",
        "profile::get_session_music_rate",
        "profile::is_session_side_joined",
        "profile::is_session_side_guest",
        "deadsync_profile::compat::get_session_play_style",
        "deadsync_profile::compat::get_session_player_side",
        "deadsync_profile::compat::get_session_music_rate",
        "profile::set_session_play_style",
        "profile::set_session_player_side",
        "profile::set_session_joined",
        "profile::set_session_music_rate",
        "profile::get()",
        "profile::get_for_side",
        "deadsync_profile::compat::get_for_side",
        "profile::active_local_profile_id_for_side",
        "profile::active_local_profile_id_for_pad",
        "profile::is_favorite",
        "profile::is_pack_favorite",
        "profile::toggle_favorite",
        "profile::toggle_pack_favorite",
        "profile::mark_packs_known",
        "profile::mark_pack_known",
        "profile::sync_known_packs",
        "profile::load_pad_configs",
        "profile::rename_pad_config",
        "profile::set_default_pad_config",
        "profile::delete_pad_config",
    ] {
        assert!(
            !screen.contains(direct_access) && !pack_sync.contains(direct_access),
            "Select Music still accesses session runtime through {direct_access}"
        );
    }
    for prepared_use in [
        "session: SelectMusicSessionView",
        "profiles: SelectMusicProfileView",
        "last_played: SelectMusicLastPlayedView",
        "if let Some(session) = view.session",
        "state.session = session",
        "if let Some(profiles) = view.profiles",
        "state.profiles = profiles",
        "state.favorites = favorites",
        "state.pad_profiles = pad_profiles",
        "init_view.session.play_style",
        "state.session.play_style",
        "state.session.player_side",
        "state.session.music_rate",
        "state.session.side_joined",
        "state.session.side_guest",
        "queue_profile(state, crate::SimplyLoveProfileRequest::SetMusicRate(rate))",
        "crate::SimplyLoveProfileRequest::SetSession",
    ] {
        assert!(
            screen.contains(prepared_use),
            "Select Music is missing prepared session use {prepared_use}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub struct SelectMusicSessionView",
        "pub struct SelectMusicProfileView",
        "pub struct SelectMusicLastPlayedView",
        "pub struct SelectMusicPadProfileView",
        "pub play_style: deadsync_profile::PlayStyle",
        "pub player_side: deadsync_profile::PlayerSide",
        "pub joined: [bool; 2]",
        "pub guest: [bool; 2]",
        "pub music_rate: f32",
        "pub session: SelectMusicSessionView",
        "pub profiles: SelectMusicProfileView",
        "pub last_played: SelectMusicLastPlayedView",
        "pub favorites: deadsync_profile::FavoriteSnapshot",
        "pub known_packs: deadsync_profile::KnownPackSnapshot",
        "pub pad_profiles: Option<[Vec<SelectMusicPadProfileView>; 2]>",
    ] {
        assert!(
            views.contains(contract),
            "missing session contract {contract}"
        );
    }

    let init_shell = read_source(root.join("crates/deadsync-shell/src/select_music.rs"))
        .expect("shell Select Music init preparation should be readable");
    for prepared_read in [
        "pub(crate) fn session_view() -> SelectMusicSessionView",
        "pub(crate) fn profile_view() -> SelectMusicProfileView",
        "profile::get_session_snapshot()",
        "profile::is_session_side_guest",
        "last_played: last_played_view(session)",
        "favorites: deadsync_profile::runtime_favorite_snapshot()",
        "known_packs: deadsync_profile::runtime_known_pack_snapshot()",
        "session,",
    ] {
        assert!(
            init_shell.contains(prepared_read),
            "shell Select Music init lacks session preparation {prepared_read}"
        );
    }
    let runtime_shell =
        read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music runtime preparation should be readable");
    assert!(runtime_shell.contains("let session_view = SelectMusicSessionView"));
    assert!(runtime_shell.contains("let profiles = profile_views_dirty.then("));
    assert!(runtime_shell.contains(".then(deadsync_profile::runtime_favorite_snapshot)"));
    assert!(runtime_shell.contains("fn select_music_pad_profiles("));
    assert!(runtime_shell.contains("deadsync_profile::compat::load_pad_configs()"));
    assert!(runtime_shell.contains(".profiles_stale("));

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    for request in [
        "SetSession {",
        "SetMusicRate(f32)",
        "ToggleFavorite {",
        "TogglePackFavorite {",
        "MarkPacksKnown {",
    ] {
        assert!(
            profile_requests.contains(request),
            "missing session request {request}"
        );
    }
    for request in [
        "RenameSmxPadConfig {",
        "SetSmxPadConfigDefault {",
        "DeleteSmxPadConfig {",
    ] {
        assert!(
            effects.contains(request),
            "missing session request {request}"
        );
    }
    let mut executor = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");
    executor.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
            .expect("shell profile executor should be readable"),
    );
    for execution in [
        "ProfileRequest::SetSession",
        "profile::set_session_player_side(player_side)",
        "profile::set_session_joined(joined[0], joined[1])",
        "profile::set_session_play_style(play_style)",
        "ProfileRequest::SetMusicRate(rate)",
        "profile::set_session_music_rate(rate)",
        "ProfileRequest::ToggleFavorite",
        "profile::toggle_favorite(side, &chart_hash)",
        "ProfileRequest::TogglePackFavorite",
        "profile::toggle_pack_favorite(side, &pack_name)",
        "ProfileRequest::MarkPacksKnown",
        "profile::mark_packs_known(",
        "HardwareRequest::RenameSmxPadConfig",
        "profile::rename_pad_config(&old_name, &new_name)",
        "HardwareRequest::SetSmxPadConfigDefault",
        "profile::set_default_pad_config(&serial, &name)",
        "HardwareRequest::DeleteSmxPadConfig",
        "profile::delete_pad_config(&name)",
    ] {
        assert!(
            executor.contains(execution),
            "shell lacks session request execution {execution}"
        );
    }
}

#[test]
fn select_music_feature_policy_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/select_music.rs"))
        .expect("shell Select Music policy preparation should be readable");
    let runtime_shell =
        read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music runtime view preparation should be readable");

    for direct_read in [
        "config::runtime::get().only_dedicated_menu_buttons",
        "config::runtime::get().use_fsrs",
        "config::runtime::get().machine_enable_replays",
        "config::runtime::get().allow_switch_profile_in_menu",
        "config::runtime::get().keyboard_features",
        "cfg.show_select_music_banners",
        "cfg.show_select_music_cdtitles",
        "cfg.show_select_music_folder_stats",
        "cfg.show_select_music_previews",
        "cfg.select_music_preview_loop",
        "cfg.select_music_preview_starts_immediately",
        "cfg.show_select_music_preview_marker",
        "cfg.enable_replaygain",
        "cfg.select_music_song_select_bg_mode",
        "cfg.show_music_wheel_grades",
        "cfg.show_music_wheel_lamps",
        "cfg.select_music_itl_rank_mode",
        "cfg.select_music_wheel_score_mode",
        "cfg.select_music_wheel_score_type",
        "cfg.select_music_wheel_show_fails",
        "cfg.select_music_wheel_itl_points",
        "config::runtime::get().music_wheel_switch_speed",
        "config::runtime::get().select_music_wheel_style",
        "config::runtime::get().show_srpg_shop",
        "config::runtime::get().select_music_new_pack_mode",
        "cfg.select_music_default_sort",
        "cfg.select_music_last_sort",
        "cfg.select_music_new_pack_mode",
        "cfg.music_select_shortcut_practice",
        "cfg.music_select_shortcut_song_search",
        "cfg.music_select_shortcut_load_songs",
        "cfg.music_select_shortcut_test_input",
    ] {
        assert!(!screen.contains(direct_read));
    }
    assert!(
        !screen.contains("config::runtime::get()"),
        "Select Music should consume shell-prepared policy instead of global config"
    );
    assert!(!screen.contains("current_machine_font_key"));
    for component in [
        "components/select_music/music_wheel.rs",
        "components/select_music/select_pane.rs",
        "components/select_music/screen_bars.rs",
        "components/select_music/lobby_overlay.rs",
        "components/select_music/select_music_menu/downloads.rs",
        "components/select_music/select_music_menu/leaderboard.rs",
        "components/select_music/select_music_menu/menu.rs",
        "components/select_music/select_music_menu/replay.rs",
        "components/select_music/select_music_menu/song_search.rs",
        "components/select_music/select_music_menu/srpg_shop.rs",
    ] {
        let source = read_source(
            root.join("crates/deadsync-theme-simply-love/src/screens")
                .join(component),
        )
        .expect("Select Music component should be readable");
        assert!(
            !source.contains("current_machine_font_key"),
            "{component} still resolves fonts through mutable config"
        );
    }
    assert!(
        views.contains("pub struct SelectMusicPolicyView")
            && views.contains("pub struct SelectMusicMediaPolicyView")
            && views.contains("pub struct SelectMusicWheelPolicyView")
            && views.contains("pub struct SelectMusicInteractionPolicyView")
            && views.contains("pub struct SelectMusicPresentationPolicyView")
            && views.contains("pub policy: SelectMusicPolicyView")
    );
    for field in [
        "pub machine_font: deadsync_config::theme::MachineFont",
        "pub dedicated_menu_only: bool",
        "pub fsr_profiles: bool",
        "pub replays: bool",
        "pub profile_switch: bool",
        "pub keyboard_features: bool",
        "pub show_banners: bool",
        "pub show_cdtitles: bool",
        "pub show_folder_stats: bool",
        "pub show_previews: bool",
        "pub preview_loop: bool",
        "pub preview_starts_immediately: bool",
        "pub show_preview_marker: bool",
        "pub replay_gain: bool",
        "pub song_select_bg_mode:",
        "pub show_grades: bool",
        "pub show_lamps: bool",
        "pub itl_rank_mode:",
        "pub score_mode:",
        "pub score_type:",
        "pub show_failed_scores:",
        "pub show_itl_points:",
        "pub wheel_switch_speed: u8",
        "pub wheel_style:",
        "pub initial_sort:",
        "pub remember_last_sort: bool",
        "pub new_pack_mode:",
        "pub show_srpg_shop: bool",
        "pub practice_shortcut:",
        "pub song_search_shortcut:",
        "pub reload_shortcut:",
        "pub test_input_shortcut:",
        "pub show_scorebox: bool",
        "pub scorebox_cycle_enabled: bool",
        "pub scorebox_in_step_pane: bool",
        "pub show_stage_display: bool",
        "pub show_gameplay_timer: bool",
        "pub step_artist_box_mode:",
        "pub breakdown_style:",
        "pub pattern_info_mode:",
        "pub chart_info_peak_nps: bool",
        "pub chart_info_effective_bpm: bool",
        "pub chart_info_matrix_rating: bool",
        "pub show_breakdown: bool",
        "pub pack_ini_offsets: bool",
        "pub default_sync_offset:",
    ] {
        assert!(views.contains(field));
    }
    for field in [
        "config.machine_font",
        "config.only_dedicated_menu_buttons",
        "config.use_fsrs",
        "config.machine_enable_replays",
        "config.allow_switch_profile_in_menu",
        "config.keyboard_features",
        "config.show_select_music_banners",
        "config.show_select_music_cdtitles",
        "config.show_select_music_folder_stats",
        "config.show_select_music_previews",
        "config.select_music_preview_loop",
        "config.select_music_preview_starts_immediately",
        "config.show_select_music_preview_marker",
        "config.enable_replaygain",
        "config.select_music_song_select_bg_mode",
        "config.show_music_wheel_grades",
        "config.show_music_wheel_lamps",
        "config.select_music_itl_rank_mode",
        "config.select_music_wheel_score_mode",
        "config.select_music_wheel_score_type",
        "config.select_music_wheel_show_fails",
        "config.select_music_wheel_itl_points",
        "config.music_wheel_switch_speed",
        "config.select_music_wheel_style",
        "config.select_music_default_sort",
        "config.select_music_last_sort",
        "config.select_music_new_pack_mode",
        "config.show_srpg_shop",
        "config.music_select_shortcut_practice",
        "config.music_select_shortcut_song_search",
        "config.music_select_shortcut_load_songs",
        "config.music_select_shortcut_test_input",
        "config.show_select_music_scorebox",
        "scorebox_pane_filter(config)",
        "config.select_music_scorebox_placement",
        "config.show_select_music_stage_display",
        "config.show_select_music_gameplay_timer",
        "select_music_step_artist_box_mode",
        "config.select_music_breakdown_style",
        "config.select_music_pattern_info_mode",
        "config.select_music_chart_info_peak_nps",
        "config.select_music_chart_info_effective_bpm",
        "config.select_music_chart_info_matrix_rating",
        "config.show_select_music_breakdown",
        "config.machine_pack_ini_offsets",
        "config.machine_default_sync_offset",
    ] {
        assert!(shell.contains(field));
    }
    assert!(
        runtime_shell.contains("crate::select_music::policy_view(config)")
            && screen.contains("state.policy.machine_font")
            && screen.contains("machine_font_key(state.policy.machine_font")
            && screen.contains("state.policy.media.show_previews")
            && screen.contains("state.policy.media.song_select_bg_mode")
            && screen.contains("state.policy.wheel.show_grades")
            && screen.contains("state.policy.wheel.show_itl_points")
            && screen.contains("state.policy.interaction.wheel_switch_speed")
            && screen.contains("state.policy.interaction.wheel_style")
            && screen.contains("state.policy.interaction.new_pack_mode")
            && screen.contains("state.policy.interaction.song_search_shortcut")
            && screen.contains("state.policy.presentation")
            && screen.contains("presentation.show_scorebox")
            && screen.contains("presentation.step_artist_box_mode")
            && screen.contains("presentation.default_sync_offset")
    );
}

#[test]
fn select_music_leaderboard_refresh_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shared_views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("shared theme views should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");

    assert!(!screen.contains("scores::is_gs_active_for_side"));
    assert!(!screen.contains("scores::refresh_player_leaderboards_for_side"));
    assert!(screen.contains("state.scoreboxes"));
    assert!(screen.contains("SimplyLoveOnlineRequest::RefreshPlayerLeaderboard"));
    assert!(
        shared_views.contains("pub struct ScoreboxSideView")
            && shared_views.contains("pub online_active: bool")
            && views.contains("pub scoreboxes: Option<[ScoreboxSideView; 2]>")
    );
    assert!(effects.contains("RefreshPlayerLeaderboard {"));
    assert!(shell.contains("profile_data::runtime_music_profile_snapshot"));
    assert!(shell.contains("OnlineRequest::RefreshPlayerLeaderboard"));
    assert!(shell.contains("scores::refresh_player_leaderboards_for_side"));
}

#[test]
fn simply_love_scorebox_uses_shell_prepared_runtime_data() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let scorebox = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/components/shared/gs_scorebox.rs"),
    )
    .expect("Simply Love scorebox source should be readable");
    for runtime_access in [
        "config::runtime::get()",
        "deadsync_online::score_compat",
        "scores::",
        "profile::get_for_side",
        "get_or_fetch_player_leaderboards_for_side",
        "get_cached_local_score_for_side",
        "get_cached_local_ex_score_for_side",
        "get_cached_local_hard_ex_score_for_side",
        "get_cached_itl_score_for_side",
        "get_machine_record_local",
    ] {
        assert!(
            !scorebox.contains(runtime_access),
            "scorebox presentation still accesses runtime data through {runtime_access}"
        );
    }
    assert!(scorebox.contains("runtime: &ScoreboxSideView"));
    assert!(scorebox.contains("runtime.leaderboards.as_ref()"));
    assert!(scorebox.contains("runtime.pane_filter"));

    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("shared theme views should be readable");
    for contract in [
        "pub struct ScoreboxLocalView",
        "pub struct ScoreboxMachineView",
        "pub struct ScoreboxSideView",
        "pub pane_filter: deadsync_score::SelectMusicScoreboxFilter",
    ] {
        assert!(views.contains(contract));
    }
    let runtime_views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love runtime views should be readable");
    assert!(runtime_views.contains("pub struct SelectMusicScoreboxRequest"));
    let selection = read_source(root.join("crates/deadsync-theme/src/select_music.rs"))
        .expect("shared Select Music view should be readable");
    assert!(selection.contains("pub local_records: ScoreboxLocalRecords<'a>"));
    assert!(scorebox.contains("runtime.local_records(chart_hash)"));

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music view preparation should be readable"),
    );
    assert!(shell.contains("fn scorebox_side_view"));
    for runtime_owner in [
        "scores::get_cached_local_score_for_profile",
        "scores::get_cached_local_ex_score_for_profile",
        "scores::get_cached_local_hard_ex_score_for_profile",
        "scores::get_cached_itl_score_for_profile",
        "scores::get_machine_record_local",
        "scores::get_or_fetch_player_leaderboards_for_profile",
    ] {
        assert!(shell.contains(runtime_owner));
    }
    let scorebox_runtime = shell
        .split_once("fn scorebox_side_view")
        .and_then(|(_, rest)| rest.split_once("fn prepare_music_wheel_runtime"))
        .map(|(body, _)| body)
        .expect("shell scorebox runtime function should be present");
    for redundant_read in [
        "get_cached_local_score_for_side",
        "get_cached_local_ex_score_for_side",
        "get_cached_local_hard_ex_score_for_side",
        "get_cached_itl_score_for_side",
    ] {
        assert!(
            !scorebox_runtime.contains(redundant_read),
            "scorebox runtime still reacquires profile identity through {redundant_read}"
        );
    }
}

#[test]
fn select_music_leaderboard_overlay_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let overlay = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/select_music/select_music_menu/leaderboard.rs",
    ))
    .expect("Select Music leaderboard overlay should be readable");
    for runtime_access in [
        "deadsync_online::score_compat",
        "deadsync_profile::compat",
        "scores::",
        "profile::get_for_side",
        "profile::is_session_side_joined",
        "get_machine_leaderboard_local_with_names",
        "get_or_fetch_player_leaderboards_for_side",
    ] {
        assert!(
            !overlay.contains(runtime_access),
            "leaderboard overlay still accesses runtime data through {runtime_access}"
        );
    }
    assert!(overlay.contains("leaderboard_runtime_request"));
    assert!(overlay.contains("sync_leaderboard_overlay"));
    assert!(overlay.contains("SelectMusicLeaderboardView"));

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub struct SelectMusicLeaderboardRequest",
        "pub struct SelectMusicLeaderboardSideView",
        "pub struct SelectMusicLeaderboardView",
        "pub leaderboard: Option<SelectMusicLeaderboardView>",
    ] {
        assert!(views.contains(contract));
    }

    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    assert!(screen.contains("pub fn leaderboard_runtime_request"));
    assert!(screen.contains("sync_leaderboard_overlay"));

    let shell =
        read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music view preparation should be readable");
    assert!(shell.contains("select_music::leaderboard_runtime_request"));
    assert!(shell.contains("SelectMusicLeaderboardSideView"));
    assert!(shell.contains("scores::get_machine_leaderboard_local_with_names"));
    assert!(shell.contains("scores::get_or_fetch_player_leaderboards_for_profile"));

    let select_music_runtime = shell.as_str();
    for redundant_read in [
        "profile::get_for_side",
        "profile::is_session_side_joined",
        "scores::is_gs_active_for_side",
        "scores::get_or_fetch_player_leaderboards_for_side",
    ] {
        assert!(
            !select_music_runtime.contains(redundant_read),
            "Select Music profile preparation still performs redundant read {redundant_read}"
        );
    }
    assert!(
        read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
            .expect("shell app should be readable")
            .contains("profile_data::runtime_music_profile_snapshot")
            && select_music_runtime
                .contains("scores::get_or_fetch_player_leaderboards_for_profile"),
        "Select Music must reuse one compact profile snapshot for scorebox and leaderboard work"
    );
}

#[test]
fn select_music_replay_cache_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let replay = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/select_music/select_music_menu/replay.rs",
    ))
    .expect("Select Music replay overlay should be readable");
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");

    for runtime_access in [
        "deadsync_online::score_compat",
        "scores::",
        "get_machine_replays_local",
    ] {
        assert!(
            !replay.contains(runtime_access),
            "replay overlay still reads score runtime through {runtime_access}"
        );
    }
    assert!(replay.contains("entries: Vec<score_data::MachineReplayEntry>"));
    assert!(screen.contains("SimplyLoveOnlineRequest::LoadMachineReplays"));
    assert!(screen.contains("pub fn sync_machine_replays("));
    assert!(effects.contains("LoadMachineReplays {"));
    assert!(shell.contains("scores::get_machine_replays_local(&chart_hash, max_entries)"));
    assert!(shell.contains("select_music::sync_machine_replays("));
    for path in rust_files(&root.join("crates/deadsync-theme-simply-love/src")) {
        let source = read_source(&path).expect("Simply Love source should be readable");
        let score_alias = source.match_indices("scores::").any(|(index, _)| {
            source[..index]
                .chars()
                .next_back()
                .is_none_or(|ch| ch != '_' && !ch.is_alphanumeric())
        });
        assert!(
            !source.contains("deadsync_online::score_compat") && !score_alias,
            "{} still reads score runtime",
            path.display()
        );
    }
}

#[test]
fn music_wheel_runtime_data_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let wheel = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/select_music/music_wheel.rs",
    ))
    .expect("music wheel source should be readable");
    for runtime_work in [
        "deadsync_online::score_compat",
        "deadsync_profile::compat",
        "config::runtime::get",
        "profile::",
        "scores::",
        "scores::ensure_score_caches_loaded",
        "scores::ensure_itl_wheel_caches_loaded",
        "scores::get_or_fetch_itl_self_score_for_side",
        "scores::get_or_fetch_itl_tournament_rank_for_side",
        ".get_or_fetch_srpg_self_score",
    ] {
        assert!(
            !wheel.contains(runtime_work),
            "music wheel composition still executes runtime work through {runtime_work}"
        );
    }
    assert!(wheel.contains("pub(crate) fn runtime_slot_requests"));
    assert!(wheel.contains("p.runtime.slots[i_slot]"));
    assert!(wheel.contains("runtime_for_side(side).score"));

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub const MUSIC_WHEEL_SLOT_COUNT: usize = 19",
        "pub enum MusicWheelSlotRuntimeRequest",
        "pub struct MusicWheelRuntimeRequest",
        "pub struct MusicWheelSideRuntimeView",
        "pub struct MusicWheelSlotRuntimeView",
        "pub struct MusicWheelRuntimeView",
        "pub translated_titles: bool",
        "pub song_bg_dimmed: bool",
        "pub section_bg_dimmed: bool",
        "pub slots: [MusicWheelSlotRuntimeView; MUSIC_WHEEL_SLOT_COUNT]",
        "pub music_wheel: Option<MusicWheelRuntimeView>",
    ] {
        assert!(
            views.contains(contract),
            "missing wheel contract {contract}"
        );
    }

    let select_music = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    let select_course = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    )
    .expect("Select Course source should be readable");
    assert!(select_music.contains("pub fn music_wheel_runtime_request"));
    assert!(select_course.contains("pub fn music_wheel_runtime_request"));
    assert!(select_course.contains("pub fn sync_runtime_view"));

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music view preparation should be readable"),
    );
    for shell_owner in [
        "fn prepare_music_wheel_runtime",
        "fn sync_select_course_runtime_view",
        "scores::ensure_score_caches_loaded",
        "scores::ensure_itl_wheel_caches_loaded",
        "scores::cached_best_itg_scores",
        "deadsync_score::runtime_cached_wheel_scores",
        "deadsync_score::cached_itl_chart_score(id, chart_hash)",
        "context.cached_self_ex_score(chart_hash)",
        "scores::itl_song_folders_unlocked_with_profiles",
        "profile_data::runtime_favorite_membership",
        "scores::ItlWheelSideContext::for_profile",
        "context.get_or_fetch_self_ex_score",
        "context.get_or_fetch_tournament_rank",
        "scores::get_cached_itl_tournament_overall_ranks_for_profile",
        ".get_or_fetch_srpg_self_score",
        "select_music::music_wheel_runtime_request",
        "select_course::music_wheel_runtime_request",
        "let bar_color = config.machine_bar_color.resolve(config.visual_style.presentation_style(config.srpg_variant))",
        "translated_titles: config.translated_titles",
        "song_bg_dimmed: config.visual_style.is_srpg()",
        "section_bg_dimmed: display.section_bg_dimmed",
    ] {
        assert!(
            contains_rust(&shell, shell_owner),
            "shell must own music-wheel operation {shell_owner}"
        );
    }
    let wheel_runtime = shell
        .split_once("fn prepare_music_wheel_runtime")
        .and_then(|(_, rest)| rest.split_once("fn prepare_select_course_score"))
        .map(|(body, _)| body)
        .expect("shell music-wheel runtime function should be present");
    for repeated_profile_read in [
        "profile::is_favorite",
        "profile::is_pack_favorite",
        "profile::get_session_play_style",
        "profile::is_session_side_joined",
        "profile::active_local_profile_id_for_side",
        "ItlWheelSideContext::for_side",
        "get_or_fetch_itl_self_score_for_side",
        "get_or_fetch_itl_tournament_rank_for_side",
    ] {
        assert!(
            !wheel_runtime.contains(repeated_profile_read),
            "music-wheel runtime still performs repeated profile reads through {repeated_profile_read}"
        );
    }
}

#[test]
fn selection_screen_chrome_and_search_use_prepared_player_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let component_root =
        root.join("crates/deadsync-theme-simply-love/src/screens/components/select_music");
    let screen_bars = read_source(component_root.join("screen_bars.rs"))
        .expect("selection screen bars should be readable");
    let song_search = read_source(component_root.join("select_music_menu/song_search.rs"))
        .expect("song search should be readable");
    for (name, source) in [("screen bars", &screen_bars), ("song search", &song_search)] {
        for runtime_access in [
            "deadsync_profile::compat",
            "profile::get_",
            "config::runtime::get",
        ] {
            assert!(
                !source.contains(runtime_access),
                "{name} still reads runtime state through {runtime_access}"
            );
        }
    }
    for prepared_field in [
        "pub struct Player<'a>",
        "pub joined: bool",
        "pub guest: bool",
        "pub display_name: &'a str",
        "pub avatar_texture_key: Option<&'a str>",
    ] {
        assert!(screen_bars.contains(prepared_field));
    }
    assert!(song_search.contains("pub chart_type: &'static str"));
    // Ranking takes the prepared chart type as an input, not from runtime state.
    let ranking = production_source(&root.join("crates/deadsync-simfile/src/song_search_index.rs"));
    assert!(ranking.contains("chart_type: &str"));

    let select_music = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    for prepared_use in [
        "state.session.play_style.chart_type()",
        "joined: state.session.joined[idx]",
        "guest: state.session.guest[idx]",
        "display_name: &state.profiles.display_names[idx]",
        "state.profiles.avatar_texture_keys[idx].as_deref()",
    ] {
        assert!(
            select_music.contains(prepared_use),
            "Select Music is missing prepared component input {prepared_use}"
        );
    }

    let select_course = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    )
    .expect("Select Course source should be readable");
    for prepared_use in [
        "players: [SelectFlowPlayerView; 2]",
        "if let Some(players) = view.players",
        "state.players = players",
        "joined: state.players[idx].joined",
        "state.players[idx].avatar_texture_key.as_deref()",
    ] {
        assert!(
            select_course.contains(prepared_use),
            "Select Course is missing prepared screen-bar input {prepared_use}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    assert!(views.contains("pub avatar_texture_keys: [Option<Arc<str>>; 2]"));
    assert!(views.contains("pub players: Option<[SelectFlowPlayerView; 2]>"));

    let select_music_shell =
        read_source(root.join("crates/deadsync-shell/src/select_music.rs"))
            .expect("shell Select Music adapter should be readable");
    let select_flow_shell =
        read_source(root.join("crates/deadsync-shell/src/select_flow.rs"))
            .expect("shell select-flow adapter should be readable");
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(select_music_shell.contains("avatar_texture_keys: std::array::from_fn"));
    assert!(select_flow_shell.contains("pub(crate) fn players_view()"));
    assert!(app.contains("Self::select_course_players(profile_snapshot)"));
}

#[test]
fn select_course_score_pane_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    )
    .expect("Select Course source should be readable");
    let (_, composition) = screen
        .split_once("pub fn push_actors")
        .expect("Select Course should keep an actor-composition entry point");
    for runtime_access in [
        "scores::get_cached_local_score_for_side",
        "scores::get_machine_record_local",
        "score_data::Grade",
        "profile::get_for_side",
    ] {
        assert!(
            !composition.contains(runtime_access),
            "Select Course composition still reads score/profile runtime through {runtime_access}"
        );
    }
    assert!(!screen.contains("scores::played_chart_counts_for_machine"));
    assert!(screen.contains("pub fn score_runtime_request"));
    assert!(screen.contains("state.score_view"));

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub struct SelectCourseScoreRequest",
        "pub struct SelectCourseScoreView",
        "pub struct SelectCourseRuntimeView",
        "pub score: Option<SelectCourseScoreView>",
    ] {
        assert!(
            views.contains(contract),
            "missing course score contract {contract}"
        );
    }

    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    for runtime_owner in [
        "fn prepare_select_course_score",
        "select_course::score_runtime_request",
        "let profile_view = &profile_snapshot.scorebox",
        "scores::get_cached_local_score_for_profile",
        "scores::get_machine_record_local",
        "SelectCourseRuntimeView {",
    ] {
        assert!(
            shell.contains(runtime_owner),
            "shell must own Select Course score operation {runtime_owner}"
        );
    }
    let course_score_runtime = shell
        .split_once("fn prepare_select_course_score")
        .and_then(|(_, rest)| rest.split_once("fn sync_select_course_runtime_view"))
        .map(|(body, _)| body)
        .expect("shell Select Course score runtime function should be present");
    for repeated_profile_read in [
        "profile::get_session_play_style",
        "profile::get_session_player_side",
        "profile::get_for_side",
        "get_cached_local_score_for_side",
    ] {
        assert!(
            !course_score_runtime.contains(repeated_profile_read),
            "Select Course score preparation still repeats profile state through {repeated_profile_read}"
        );
    }
}

#[test]
fn select_course_runtime_and_caches_are_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    )
    .expect("Select Course source should be readable");
    for runtime_access in [
        "config::runtime::get()",
        "profile::",
        "get_song_cache",
        "get_course_cache",
        "dedicated_three_key_nav_enabled",
        "current_machine_font_key",
    ] {
        assert!(
            !screen.contains(runtime_access),
            "Select Course still reaches shell-owned runtime state through {runtime_access}"
        );
    }
    for prepared_use in [
        "context: SelectCourseContextView",
        "init_view.song_packs",
        "init_view.courses",
        "pub fn sync_context",
        "state.context = context",
        "state.context.policy.dedicated_three_key_nav",
        "visual_policy.machine_font",
        "machine_font_key(visual_policy.machine_font",
    ] {
        assert!(
            screen.contains(prepared_use),
            "Select Course is missing prepared state use {prepared_use}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub struct SelectCoursePolicyView",
        "pub struct SelectCourseContextView",
        "pub struct SelectCoursePresentationInitView",
        "pub song_packs: Vec<deadsync_chart::SongPack>",
        "pub courses: Vec<deadsync_simfile::runtime_cache::CourseData>",
        "pub last_course_path: Option<PathBuf>",
    ] {
        assert!(
            views.contains(contract),
            "missing course contract {contract}"
        );
    }

    let service = read_source(root.join("crates/deadsync-shell/src/profile_load.rs"))
        .expect("shell Profile Load service should be readable");
    for shell_owner in [
        "fn select_course_context_view(",
        "get_song_cache().clone()",
        "get_course_cache().clone()",
        ".last_played_course(context.play_style)",
        "scores::played_chart_counts_for_machine()",
        "PreparedCourseCatalog::new(",
        "select_course::init_prepared(",
    ] {
        assert!(
            service.contains(shell_owner),
            "shell must own Select Course operation {shell_owner}"
        );
    }
}

#[test]
fn profile_load_preparation_worker_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let profile_load = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/profile_load.rs"),
    )
    .expect("Simply Love Profile Load source should be readable");
    for runtime_work in [
        "std::thread::spawn",
        "mpsc::",
        "score_compat",
        "select_music::init",
        "select_course::init",
        "SelectMusicInitView",
    ] {
        assert!(
            !profile_load.contains(runtime_work),
            "Profile Load screen still executes runtime work through {runtime_work}"
        );
    }
    assert!(profile_load.contains("pub const fn sync_ready"));
    assert!(profile_load.contains("state.next_screen = Some(next)"));
    assert!(profile_load.contains("state.next_screen.map(ThemeEffect::Navigate)"));
    assert!(!profile_load.contains("PlayMode"));

    let select_course = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    )
    .expect("Select Course source should be readable");
    assert!(!select_course.contains("deadsync_online::score_compat"));
    assert!(!select_course.contains("scores::played_chart_counts_for_machine"));
    assert!(select_course.contains("pub fn init(init_view: SelectCourseInitView)"));
    assert!(select_course.contains("init_view.played_chart_counts"));

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    assert!(views.contains("pub struct SelectCourseInitView"));
    assert!(views.contains("pub played_chart_counts: Vec<(String, u32)>"));

    let service = read_source(root.join("crates/deadsync-shell/src/profile_load.rs"))
        .expect("shell Profile Load service should be readable");
    for runtime_owner in [
        "std::thread::spawn",
        "mpsc::sync_channel(1)",
        "scores::prewarm_select_music_score_caches",
        "scores::played_chart_counts_for_machine",
        "select_music::init(init)",
        "PreparedState::Course(Box::new(prepare_course_screen()))",
    ] {
        assert!(
            service.contains(runtime_owner),
            "shell must own Profile Load operation {runtime_owner}"
        );
    }

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    for integration in [
        "profile_load: crate::profile_load::Service",
        "fn poll_profile_load",
        "crate::select_music::init_view(&self.dirs)",
        "self.profile_load.start(play_mode, select_music)",
        "self.profile_load.poll()",
        "let target = match prepared",
        "profile_load::sync_ready(&mut self.state.screens.profile_load_state, target)",
        "selection.push_profile_load(",
        "selection.push_course(",
    ] {
        assert!(
            app.contains(integration),
            "shell must integrate Profile Load through {integration}"
        );
    }
}

#[test]
fn options_online_reinitialization_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/options/input.rs"),
    )
    .expect("Simply Love Options input should be readable");
    assert!(!input.contains("deadsync_online::runtime::init"));
    assert_eq!(input.matches("queue_online_reinitialize(state)").count(), 2);
    assert!(input.contains("SubRowId::EnableGrooveStats | SubRowId::EnableBoogieStats"));
    assert!(input.contains("row.id == SubRowId::EnableArrowCloud"));

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    assert!(effects.contains("pub enum OnlineRequest"));
    assert!(effects.contains("Reinitialize,"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(shell.contains("OnlineRequest::Reinitialize"));
    assert!(shell.contains("deadsync_online::runtime::init()"));
}

#[test]
fn options_folder_paths_are_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let folders = read_source(theme.join("submenus/folders.rs"))
        .expect("Options folders source should be readable");
    let state =
        read_source(theme.join("state.rs")).expect("Options state should be readable");
    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("generic theme views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let reload = read_source(theme.join("reload.rs"))
        .expect("Options reload source should be readable");

    for direct_read in ["deadlib_platform::dirs", "app_dirs()", "std::env::var_os"] {
        assert!(!folders.contains(direct_read));
    }
    assert!(folders.contains("HelpEntry::AppPath(AppPathKind::Data)"));
    assert!(folders.contains("folder_reveal_request("));
    assert!(state.contains("pub(super) app_paths: AppPathsView"));
    assert!(!reload.contains("deadlib_platform::dirs"));
    assert!(reload.contains("state.app_paths.songs.path.clone()"));
    assert!(reload.contains("state.app_paths.courses.path.clone()"));
    assert!(views.contains("pub struct AppPathView"));
    assert!(views.contains("pub struct AppPathsView"));
    assert!(shell.contains("fn app_paths_view(dirs: &AppDirs) -> AppPathsView"));
    assert!(shell.contains("dirs: AppDirs,"));
    assert!(shell.contains("deadlib_platform::dirs::path_shorthand(&path)"));
}

#[test]
fn select_music_uses_shell_prepared_paths_and_playlists() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let select_music = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    for forbidden in [
        "deadlib_platform::dirs",
        "std::fs",
        "fs::read_dir",
        "fs::read_to_string",
        "deadsync_simfile::app_runtime",
        "runtime_cache::get_song_cache",
        "std::thread::spawn",
        "mpsc::",
        "config::runtime::get().null_or_die_confidence_percent",
        "config::runtime::get().null_or_die_sync_graph",
    ] {
        assert!(
            !select_music.contains(forbidden),
            "Select Music still performs shell-owned filesystem work via {forbidden}"
        );
    }
    assert!(
        select_music.contains("pub fn init(init_view: SelectMusicInitView)")
            && select_music.contains("init_view.songs_root")
            && select_music.contains("init_view.song_scan_roots")
            && select_music.contains("init_view.song_packs")
            && select_music.contains("init_view.courses_root")
            && select_music.contains("init_view.playlists"),
        "Select Music must initialize from a shell-prepared path and playlist view"
    );

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/select_music.rs"))
        .expect("shell Select Music adapter should be readable");
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let runtime =
        read_source(root.join("crates/deadsync-shell/src/app/select_music_views.rs"))
            .expect("shell Select Music view preparation should be readable");
    assert!(
        views.contains("pub struct SelectMusicInitView")
            && views.contains("pub struct SelectMusicPlaylistView")
            && views.contains("pub song_scan_roots: Vec<PathBuf>")
            && views.contains("pub song_packs: Vec<deadsync_chart::SongPack>")
            && views.contains("pub sync_graph_mode:")
            && views.contains("pub sync_confidence_percent: u8")
            && shell.contains("dirs: &deadsync_config::dirs::AppDirs")
            && shell.contains("std::fs::read_dir")
            && shell.contains("std::fs::read_to_string")
            && shell.contains("pub(crate) fn init_view(dirs: &deadsync_config::dirs::AppDirs) -> SelectMusicInitView")
            && runtime.contains("config.null_or_die_sync_graph")
            && runtime.contains("config.null_or_die_confidence_percent")
            && app.contains("crate::select_music::prepared_init_view(&self.dirs)")
            && app.contains("select_music::init(init_view)"),
        "shell must resolve Select Music paths and load playlist files"
    );
}

#[test]
fn simfile_takes_load_settings_and_duration_probing_from_its_callers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let simfile = root.join("crates/deadsync-simfile");
    let manifest = read_source(simfile.join("Cargo.toml")).expect("simfile manifest");
    assert!(!manifest.contains("deadsync-config"));
    assert!(!manifest.contains("deadlib-audio-decode"));
    for file in production_rust_files(&simfile.join("src")) {
        let source = production_source(&file);
        for dependency in ["deadsync_config", "deadlib_audio_decode"] {
            assert!(
                !source.contains(dependency),
                "{} uses {dependency}",
                file.display(),
            );
        }
    }
}

#[test]
fn content_reload_execution_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    for runtime_work in [
        "deadsync_simfile::app_runtime",
        "runtime_cache::get_song_cache",
        "std::thread::spawn",
        "mpsc::",
        "scan_and_load_songs_with_progress_counts",
        "reload_song_dirs_with_progress_counts",
        "reload_song_in_cache",
    ] {
        assert!(
            !theme.contains(runtime_work),
            "Select Music still executes content reload work through {runtime_work}"
        );
    }
    for prepared_boundary in [
        "SimplyLoveContentRequest::ReloadLibrary",
        "SimplyLoveContentRequest::ReloadSongDirs",
        "SimplyLoveContentRequest::ReloadSong",
        "pub fn sync_reload_events",
        "ContentReloadEvent::Finished { song_packs }",
        "pub fn refresh_from_song_packs",
    ] {
        assert!(
            theme.contains(prepared_boundary),
            "Select Music is missing content boundary {prepared_boundary}"
        );
    }
    assert!(
        contains_rust(&theme, "song_packs: Vec<SongPack>")
            && contains_rust(&theme, "lobby_selection::resolve_remote_song(")
            && contains_rust(&theme, "&state.song_packs,"),
        "Select Music must retain the prepared catalog and borrow it for game-owned lookup"
    );

    let init =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/init.rs"))
            .expect("Init source should be readable");
    for runtime_work in [
        "deadsync_simfile::app_runtime",
        "runtime_cache::get_song_cache",
        "runtime_cache::get_course_cache",
        "std::thread::spawn",
        "mpsc::",
        "prewarm_artwork_cache_with_progress",
        "compile_all_itg_caches_with_progress",
        "ContentReloadEvent",
        "InitializeLibrary",
        "request_replaygain_skip",
    ] {
        assert!(
            !init.contains(runtime_work),
            "Init still executes startup loading through {runtime_work}"
        );
    }
    for prepared_boundary in [
        "impl StartupPresentation<Actor, LibraryLoadView, Config>",
        "progress: Option<&LibraryLoadView>",
        "loading.can_skip_replaygain",
    ] {
        assert!(
            init.contains(prepared_boundary),
            "Init is missing content boundary {prepared_boundary}"
        );
    }

    let options_dir = root.join("crates/deadsync-theme-simply-love/src/screens/options");
    let mut options = String::new();
    for file in rust_files(&options_dir) {
        options.push_str(&read_source(file).expect("Options source should be readable"));
    }
    for runtime_work in [
        "deadsync_simfile::app_runtime",
        "std::thread::spawn",
        "std::sync::mpsc",
        "scan_and_load_songs_with_progress_counts",
        "scan_and_load_courses_with_progress_counts",
        "reload_song_dirs_with_progress_counts",
    ] {
        assert!(
            !options.contains(runtime_work),
            "Options still executes content reload work through {runtime_work}"
        );
    }
    for prepared_boundary in [
        "SimplyLoveContentRequest::ReloadLibrary",
        "SimplyLoveContentRequest::ReloadSongDirs",
        "pub fn sync_reload_events",
        "ContentReloadEvent::Finished { .. }",
    ] {
        assert!(
            options.contains(prepared_boundary),
            "Options is missing content boundary {prepared_boundary}"
        );
    }

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    assert!(effects.contains("pub enum ContentRequest"));
    assert!(effects.contains("Content(ContentRequest)"));
    assert!(!effects.contains("InitializeLibrary"));

    let progress = read_source(root.join("crates/deadsync-assets/src/progress.rs"))
        .expect("game content progress contract should be readable");
    for definition in [
        "pub enum ContentReloadPhase",
        "pub enum ContentReloadEvent",
        "pub enum ApplyReplayGainEvent",
        "pub struct LibraryLoadView",
        "pub struct LibraryLoadProgress",
        "Artwork {",
        "Noteskins {",
        "Finished {",
        "song_packs: Vec<deadsync_chart::SongPack>",
    ] {
        assert!(
            progress.contains(definition),
            "missing game progress contract {definition}"
        );
    }

    let service = read_source(root.join("crates/deadsync-shell/src/content_reload.rs"))
        .expect("shell content reload service should be readable");
    let replaygain = read_source(root.join("crates/deadsync-shell/src/apply_replaygain.rs"))
        .expect("shell library ReplayGain service should be readable");
    assert!(
        service.contains("use deadsync_assets::progress::{ContentReloadEvent, ContentReloadPhase};")
            && replaygain.contains("use deadsync_assets::progress::ApplyReplayGainEvent;")
            && !service.contains("deadsync_theme")
            && !replaygain.contains("deadsync_theme"),
        "library progress workers must publish game-owned reports"
    );
    for shell_owner in [
        "std::thread::spawn",
        "service.start_initialization",
        "LibraryLoadProgress::new",
        "scan_and_load_songs_with_progress_counts",
        "scan_and_load_courses_with_progress_counts",
        "reload_song_dirs_with_progress_counts",
        "reload_song_in_cache",
        "runtime_cache::get_song_cache().clone()",
        "prewarm_artwork_cache_with_progress",
        "compile_all_itg_caches_with_progress",
    ] {
        assert!(
            service.contains(shell_owner),
            "shell content reload service is missing {shell_owner}"
        );
    }

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    for integration in [
        "content_reload: crate::content_reload::Service",
        "RuntimeRequest::Content(request)",
        "self.content_reload.start_library",
        "startup_load.start_if_pending",
        "self.audio.is_available()",
        "self.content_reload.start_song_dirs",
        "crate::content_reload::reload_song",
        "fn sync_content_reload_events",
        "startup_load.apply(events)",
        "startup_load.complete_if_finished()",
        "startup_screen.push_loading",
        "options::sync_reload_events",
        "select_music::sync_reload_events",
        "self.content_reload.poll()",
    ] {
        assert!(
            app.contains(integration),
            "shell app is missing {integration}"
        );
    }
}

#[test]
fn select_music_history_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    )
    .expect("Select Music source should be readable");
    for runtime_read in [
        "scores::played_chart_counts_for_machine()",
        "scores::recent_played_chart_hashes_for_machine()",
        "scores::played_chart_counts_for_profile(",
        "scores::recent_played_chart_hashes_for_profile(",
        "scores::get_cached_score_for_side(",
    ] {
        assert!(
            !screen.contains(runtime_read),
            "Select Music still prepares play history through {runtime_read}"
        );
    }
    assert!(screen.contains("history: SelectMusicHistoryView"));
    assert!(screen.contains(
        "build_popularity_grouped_entries(&ranking, &mut ranking_workspace, &init_view.history)"
    ));
    assert!(screen.contains(
        "build_recent_grouped_entries(&ranking, &mut ranking_workspace, &init_view.history)"
    ));

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub struct SelectMusicHistorySideView",
        "pub struct SelectMusicHistoryView",
        "pub machine_played_chart_counts: Vec<(String, u32)>",
        "pub machine_recent_chart_hashes: Vec<String>",
        "pub cached_scores: Vec<(String, deadsync_score::CachedScore)>",
        "pub history: SelectMusicHistoryView",
    ] {
        assert!(
            views.contains(contract),
            "missing history contract {contract}"
        );
    }

    let shell = read_source(root.join("crates/deadsync-shell/src/select_music.rs"))
        .expect("shell Select Music adapter should be readable");
    for runtime_owner in [
        "pub(crate) fn history_view() -> SelectMusicHistoryView",
        "scores::played_chart_history_for_machine()",
        "scores::played_chart_history_for_profile(profile_id)",
        "score_caches.merged_profile_scores(profile_id)",
        "pub(crate) fn prepare_init_view",
    ] {
        assert!(
            shell.contains(runtime_owner),
            "shell is missing {runtime_owner}"
        );
    }

    let score = read_source(root.join("crates/deadsync-score/src/lib.rs"))
        .expect("score runtime should be readable");
    assert!(score.contains("pub fn merged_profile_scores"));
}

#[test]
fn select_music_lobby_runtime_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love/src");
    let select_music = production_source(&theme.join("screens/select_music.rs"));
    let overlay =
        production_source(&theme.join("screens/components/select_music/lobby_overlay.rs"));
    for runtime_call in [
        "runtime_snapshot",
        "runtime_reconnect_status_text",
        "runtime_search_lobbies",
        "runtime_create_lobby",
        "runtime_join_lobby",
        "runtime_leave_lobby",
        "runtime_select_song",
        "runtime_update_machine_state",
        "runtime_poll_reconnect",
        "runtime_disconnect",
    ] {
        assert!(
            !select_music.contains(runtime_call) && !overlay.contains(runtime_call),
            "Select Music still executes lobby runtime call {runtime_call}"
        );
    }
    assert!(
        select_music.contains("lobby_session: SelectMusicLobbySession")
            && select_music.contains("SimplyLoveOnlineRequest::Lobby")
            && overlay.contains("snapshot: &lobby_data::Snapshot")
    );

    let views =
        read_source(theme.join("views.rs")).expect("Simply Love views should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let lobby_view = production_source(&root.join("crates/deadsync-online/src/gameplay_lobby.rs"));
    assert!(
        views.contains("LobbyRuntimeView as SimplyLoveLobbyRuntimeView")
            && lobby_view.contains("pub struct LobbyRuntimeView")
            && contains_rust(&lobby_view, "pub snapshot: Arc<lobbies::Snapshot>")
            && effects.contains("pub enum LobbyRequest")
    );

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/lobby_views.rs"))
            .expect("shell lobby view owner should be readable"),
    );
    for shell_owner in [
        "deadsync_online::lobbies::runtime_refresh_view_state_default",
        "OnlineRequest::Lobby(request)",
        "runtime_search_lobbies_default()",
        "runtime_create_lobby_with_password_default",
        "runtime_join_lobby_with_password_default",
        "runtime_leave_lobby_default()",
        "runtime_select_song_default(song)",
        "runtime_update_machine_state_default",
        "runtime_disconnect()",
    ] {
        assert!(
            contains_rust(&shell, shell_owner),
            "shell must own Select Music lobby operation {shell_owner}"
        );
    }

    let online = read_source(root.join("crates/deadsync-online/src/lobbies.rs"))
        .expect("online lobby runtime should be readable");
    assert!(
        online.contains("pub fn runtime_refresh_view_state_default() -> RuntimeViewRefresh")
            && !online.contains("pub fn runtime_snapshot()")
            && !online.contains("pub fn runtime_reconnect_status_text()"),
        "lobby view preparation must clone the runtime snapshot only once"
    );
    let machine_state = online
        .split_once("pub fn runtime_local_lobby_machine_state_value")
        .and_then(|(_, rest)| rest.split_once("pub struct LobbyPlayer"))
        .map(|(body, _)| body)
        .expect("runtime local lobby machine-state function should be present");
    assert!(machine_state.contains("deadsync_profile::runtime_session_players_view()"));
    for repeated_profile_read in [
        "runtime_profile_for_side",
        "runtime_session_side_joined",
        "runtime_session_player_side",
    ] {
        assert!(
            !machine_state.contains(repeated_profile_read),
            "lobby machine-state preparation still repeats profile state through {repeated_profile_read}"
        );
    }
}

#[test]
fn gameplay_and_evaluation_lobby_runtime_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love/src");
    let gameplay = read_source(theme.join("screens/gameplay.rs"))
        .expect("Simply Love Gameplay source should be readable");
    let evaluation = read_source(theme.join("screens/evaluation.rs"))
        .expect("Simply Love Evaluation source should be readable");
    for runtime_call in [
        "runtime_snapshot",
        "runtime_reconnect_status_text",
        "runtime_can_update_machine_state",
        "runtime_update_machine_state",
        "runtime_poll_reconnect",
        "runtime_disconnect",
    ] {
        assert!(
            !gameplay.contains(runtime_call) && !evaluation.contains(runtime_call),
            "Gameplay or Evaluation still executes lobby runtime call {runtime_call}"
        );
    }
    assert!(
        gameplay.contains("runtime_view: GameplayRuntimeView")
            && gameplay.contains("GameplayHost<GameplayLobbySession, GameplayPresentation>")
            && gameplay.contains("pub fn sync_runtime_view")
            && gameplay.contains("SimplyLoveLobbyRequest::UpdateMachineStats")
    );
    assert!(
        evaluation.contains("lobby_session: EvaluationLobbySession")
            && evaluation.contains("pub fn sync_runtime_view")
            && evaluation.contains("EvaluationRuntimeView")
            && evaluation.contains("SimplyLoveLobbyRequest::UpdateMachineStats")
    );

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/evaluation_views.rs"))
            .expect("shell Evaluation view owner should be readable"),
    );
    for shell_owner in [
        "fn sync_active_online_runtime_view",
        "state.lobby_session.sync_runtime_view(lobby)",
        "ActiveTheme::sync_evaluation_runtime",
        "LobbyRequest::UpdateMachineStats",
        "runtime_update_machine_state_sides_with_stats_default",
    ] {
        assert!(
            contains_rust(&shell, shell_owner),
            "shell must own Gameplay/Evaluation lobby operation {shell_owner}"
        );
    }
}

#[test]
fn gameplay_config_and_profile_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let gameplay =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"))
            .expect("Simply Love Gameplay source should be readable");
    let gameplay_stats = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/gameplay_stats.rs",
    ))
    .expect("Simply Love Gameplay statistics should be readable");
    let practice =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/practice.rs"))
            .expect("Simply Love Practice source should be readable");
    for runtime_read in [
        "config::runtime::get()",
        "deadsync_online::score_compat",
        "scores::",
        "use deadsync_profile::compat as profile;",
        "profile::gameplay_hud_snapshot()",
        "profile::get_session_snapshot()",
        "profile::is_session_side_joined",
        "deadsync_simfile::app_runtime",
    ] {
        assert!(
            !gameplay.contains(runtime_read),
            "Gameplay still reads config/profile runtime through {runtime_read}"
        );
    }
    for source in [&gameplay, &gameplay_stats, &practice] {
        assert!(
            !source.contains("current_machine_font_key"),
            "Gameplay family still resolves fonts through the config-global helper"
        );
    }
    for source in [&gameplay, &practice] {
        assert!(
            !source.contains("cfg: &config::app_config::Config"),
            "Gameplay family still accepts the complete config during composition"
        );
    }
    for contract in [
        "runtime_view: GameplayRuntimeView",
        "init_view: GameplayInitView",
        "runtime_view.policy.translated_titles",
        "scores.scorebox_visible",
        "scores.scorebox_snapshots",
        "self.presentation.itl_cmod_warning[player]",
        "pub fn sync_scoreboxes",
        "self.presentation.runtime_view.policy.center_single_notefield",
        "state.presentation.runtime_view.policy.scorebox_pane_filter",
        "self.runtime_view.policy.machine_font",
        "policy.background_brightness",
        "policy.background_color",
        "policy.smx_input",
        "policy.zmod_rating_box_text",
        "policy.show_bpm_decimal",
        "policy.bpm_position",
        "machine_font_key(state.presentation().machine_font(),",
    ] {
        assert!(
            gameplay.contains(contract),
            "Gameplay is missing prepared context use {contract}"
        );
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for contract in [
        "pub struct GameplayPolicyView",
        "pub struct GameplayRuntimeView",
        "pub struct GameplayInitView",
        "GameplayScoreSnapshots as GameplayScoreInitView",
        "pub hud: deadsync_profile::GameplayHudSnapshot",
        "pub machine_font: deadsync_config::theme::MachineFont",
        "pub background_brightness: f32",
        "pub background_color: deadlib_present::color::Color",
        "pub smx_input: bool",
        "pub zmod_rating_box_text: bool",
        "pub show_bpm_decimal: bool",
        "pub bpm_position: deadsync_config::theme::GameplayBpmPosition",
    ] {
        assert!(
            views.contains(contract),
            "missing Gameplay contract {contract}"
        );
    }

    let adapter = read_source(root.join("crates/deadsync-shell/src/gameplay_runtime.rs"))
        .expect("shell Gameplay adapter should be readable");
    for runtime_owner in [
        "pub(crate) fn prepare_startup(",
        "pub mini_indicator: GameplayMiniIndicatorData",
        "pub lobby_session: GameplayLobbySession",
        "pub score_refresh: GameplayScoreRefresh",
        "scores::get_cached_local_score_for_side",
        "scores::get_cached_local_ex_score_for_side",
        "scores::get_cached_local_hard_ex_score_for_side",
        "scores::get_or_fetch_player_leaderboards_for_profile",
        "deadsync_profile_gameplay::should_warn_itl_cmod_from_app_runtime",
        "state.score_refresh.has_pending()",
        "state.score_refresh.poll(&mut state.stage.gameplay,",
        "state.presentation.sync_leaderboards(updates)",
    ] {
        assert!(
            adapter.contains(runtime_owner),
            "shell Gameplay adapter is missing {runtime_owner}"
        );
    }

    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let presentation_init = shell
        .split_once("fn gameplay_presentation_init(")
        .and_then(|(_, rest)| rest.split_once("fn gameplay_offset_snapshot("))
        .expect("shell should assemble the active theme's presentation inputs")
        .0;
    for input in [
        "profile::gameplay_hud_snapshot()",
        "judgment_palettes,",
    ] {
        assert!(presentation_init.contains(input), "Gameplay presentation is missing {input}");
    }
    for preference in [
        "machine_font: config.machine_font",
        "background_brightness: config.bg_brightness",
        "background_color: config.gameplay_bg_color",
        "smx_input: config.smx_input",
        "zmod_rating_box_text: config.zmod_rating_box_text",
        "show_bpm_decimal: config.show_bpm_decimal",
        "bpm_position: config.gameplay_bpm_position",
    ] {
        assert!(views.contains(preference), "Simply Love should project {preference}");
    }
    assert!(
        shell.contains("crate::gameplay_runtime::prepare_startup(")
            && shell.contains("state.lobby_session.sync_runtime_view(lobby)")
    );
    assert!(shell.contains("mini_indicator: std::mem::take(&mut gameplay_startup.mini_indicator)"));
    let stage_scores = production_source(
        &root.join("crates/deadsync-profile-gameplay/src/stage_scores.rs"),
    );
    assert!(stage_scores.contains("pub const fn scorebox_pane_filter("));
    let mounted = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/gameplay/mounted.rs"),
    );
    assert!(mounted.contains("GameplayPolicyView::from_config(config, scorebox_pane_filter(config))"));
    let assets = read_source(root.join("crates/deadsync-assets/Cargo.toml"))
        .expect("game assets manifest");
    assert!(!assets.contains("deadsync-score"));
    assert!(stage_scores.contains("pub struct GameplayScoreSnapshots"));
    assert!(stage_scores.contains("pub scorebox_visible: [bool; MAX_PLAYERS]"));
    let startup = adapter.split_once("pub(crate) struct GameplayStartup").unwrap().1;
    let startup = startup.split_once("pub(crate) fn present_stage").unwrap().0;
    assert!(startup.contains("pub scores: GameplayScoreSnapshots"));
    assert!(!startup.contains("GameplayInitView"));
    assert!(contains_rust(&stage_scores, "gameplay.set_mini_indicator_rival_score_percent(player, score)"));
    assert!(!stage_scores.contains("deadsync_theme"));
    for game_update in [
        "set_mini_indicator_rival_score_percent",
        "scorebox_refresh_pending",
        "GameplayScoreboxProfileSnapshot",
    ] {
        assert!(!gameplay.contains(game_update) && !views.contains(game_update));
    }
}

#[test]
fn authored_song_backgrounds_use_the_game_timeline() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let timeline = read_source(root.join("crates/deadsync-gameplay/src/song_backgrounds.rs"))
        .expect("game background timeline");
    let stage = production_source(&root.join("crates/deadsync-assets/src/gameplay_stage.rs"));
    let init = production_source(&root.join("crates/deadsync-gameplay/src/runtime_init.rs"));
    let charts = production_source(&root.join("crates/deadsync-profile-gameplay/src/stage_charts.rs"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell background sync");
    let theme = read_source(root.join("crates/deadsync-assets/src/gameplay_presentation/background.rs"))
        .expect("theme background presentation");

    assert!(contains_rust(&init, "SongBackgroundTimeline::new("));
    assert!(contains_rust(&init, "gameplay_charts[0] = gameplay_charts[1].clone()"));
    assert!(contains_rust(&stage, "stage_background_changes(self.gameplay.song(), &self.gameplay.gameplay_charts()[0],"));
    assert!(contains_rust(&charts, "deadsync_simfile::app_runtime::gameplay_background_changes("));
    assert!(timeline.contains("pub fn advance_to_beat(") && timeline.contains("pub fn active_layer2_flash("));
    assert!(contains_rust(&shell, "gs.stage.gameplay.advance_song_background()"));
    assert!(contains_rust(&shell, "backgrounds.video_start_second("));
    assert!(contains_rust(&theme, ".active_layer2_flash(state.current_music_time_display())"));
    assert!(!shell.contains("next_background_change_ix") && !theme.contains("next_song_layer2_event_ix"));
}

#[test]
fn gameplay_frame_hot_path_uses_song_lifetime_caches() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let online_sync = shell
        .split_once("fn sync_active_online_runtime_view")
        .and_then(|(_, rest)| rest.split_once("fn scorebox_side_view"))
        .map(|(body, _)| body)
        .expect("active online runtime sync should be present");
    for accidental_full_runtime_read in ["config::runtime::get()", "gameplay_runtime::runtime_view"]
    {
        assert!(
            !online_sync.contains(accidental_full_runtime_read),
            "Gameplay online sync still rebuilds full runtime state through {accidental_full_runtime_read}"
        );
    }
    assert!(
        online_sync.contains(".is_some_and(|state| state.lobby_session.uses_live_runtime())")
            && online_sync.contains("state.lobby_session.sync_runtime_view(lobby)"),
        "offline Gameplay must skip lobby runtime work and live lobbies must update only lobby state"
    );

    let background_sync = shell
        .split_once("fn sync_gameplay_background")
        .and_then(|(_, rest)| rest.split_once("fn sync_theme_background_video"))
        .map(|(body, _)| body)
        .expect("Gameplay background sync should be present");
    for removed_frame_allocation in [
        "current_background_path.clone()",
        "gameplay_overlay_video_paths",
    ] {
        assert!(
            !background_sync.contains(removed_frame_allocation),
            "Gameplay background sync still performs {removed_frame_allocation} every frame"
        );
    }
    assert!(
        background_sync.contains("gs.stage.refresh_song_foreground()")
            && background_sync.contains("gs.stage.song_media.video_paths()"),
        "Gameplay foreground/video state must be advanced from song-lifetime caches"
    );

    let gameplay = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("Shared song playback source should be readable");
    assert!(
        gameplay.contains("next_song_lua_sound_event_ix")
            && gameplay.contains("next_foreground_change_ix")
            && gameplay.contains("song_lua_background_layer_state_scratch")
            && gameplay.contains("song_lua_foreground_layer_state_scratch"),
        "Gameplay must retain cursors and reusable per-layer Song-Lua state"
    );

    let online = read_source(root.join("crates/deadsync-online/src/lobbies.rs"))
        .expect("online lobby runtime should be readable");
    assert!(
        online.contains("RUNTIME_MACHINE_STATE_CACHE")
            && online.contains("deadsync_profile::runtime_with_session_players"),
        "live lobby updates must deduplicate raw state before cloning profile names or building JSON"
    );
}

#[test]
fn gameplay_itl_warning_is_song_lifetime_and_catalog_independent() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let runtime = read_source(root.join("crates/deadsync-shell/src/gameplay_runtime.rs"))
        .expect("shell Gameplay adapter should be readable");
    let live_score_poll = runtime
        .split_once("fn sync_if_dirty")
        .and_then(|(_, rest)| rest.split_once("fn mini_indicator_personal_best"))
        .map(|(body, _)| body)
        .expect("live Gameplay score polling should be present");
    assert!(
        !live_score_poll.contains("should_warn_itl_cmod_from_app_runtime")
            && !live_score_poll.contains("itl_cmod_warning"),
        "live score polling must leave the retained ITL warning alone"
    );

    let initial_score_sync = runtime
        .split_once("pub(crate) fn sync_initial_scores")
        .and_then(|(_, rest)| rest.split_once("pub(crate) struct PracticeInit"))
        .map(|(body, _)| body)
        .expect("initial Gameplay score sync should be present");
    assert!(
        initial_score_sync.contains("deadsync_profile_gameplay::should_warn_itl_cmod_from_app_runtime")
            && initial_score_sync.contains("state.presentation.sync_itl_cmod_warning(warnings)"),
        "Gameplay entry must still prepare the ITL warning"
    );

    let profile_gameplay =
        read_source(root.join("crates/deadsync-profile-gameplay/src/lib.rs"))
            .expect("profile Gameplay adapter should be readable");
    let warning_adapter = profile_gameplay
        .split_once("pub fn should_warn_itl_cmod_from_app_runtime")
        .and_then(|(_, rest)| rest.split_once("pub fn itl_save_player_from_runtime"))
        .map(|(body, _)| body)
        .expect("ITL warning app-runtime adapter should be present");
    assert!(
        warning_adapter.contains("deadsync_simfile::event_intro::song_pack_group(song)")
            && !warning_adapter.contains("runtime_cache::song_pack_group_for_song"),
        "ITL warning preparation must derive the current pack without scanning the song catalog"
    );

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let loading = read_source(root.join("crates/deadsync-shell/src/app/lua_loading.rs"))
        .expect("shell Lua loading completion should be readable");
    for (entry, source) in [("Gameplay", app), ("Practice", loading)] {
        assert_eq!(
            source.matches("crate::gameplay_runtime::sync_initial_scores(&mut gs)").count(),
            1,
            "{entry} entry must initialize song-lifetime score state once"
        );
    }
}

#[test]
fn evaluation_score_service_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let evaluation = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/evaluation.rs"),
    )
    .expect("Simply Love Evaluation source should be readable");
    for runtime_read in [
        "deadsync_online::runtime",
        "online::is_boogiestats_active",
        "online::active_groovestats_service",
    ] {
        assert!(
            !evaluation.contains(runtime_read),
            "Evaluation still reads the active score service through {runtime_read}"
        );
    }
    assert!(
        evaluation.contains("groovestats_service: SimplyLoveGrooveStatsService")
            && evaluation.contains("view.groovestats_service")
    );

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    assert!(
        views.contains("pub struct EvaluationRuntimeView")
            && views.contains("pub enum SimplyLoveGrooveStatsService")
    );

    let shell = read_source(root.join("crates/deadsync-shell/src/app/evaluation_views.rs"))
        .expect("shell Evaluation view owner should be readable");
    assert!(
        shell.contains("groovestats_service: if config.enable_groovestats")
            && shell.contains("pub(super) fn sync_evaluation_runtime_view(")
    );
}

#[test]
fn evaluation_submission_runtime_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let online = read_source(root.join("crates/deadsync-online/Cargo.toml"))
        .expect("online manifest");
    assert!(!online.split("[dev-dependencies]").next().unwrap().contains("deadsync-profile-gameplay"));
    let arrowcloud = production_source(&root.join("crates/deadsync-online/src/arrowcloud.rs"));
    assert!(arrowcloud.contains("publish_result_dialog_request(&job, success.result_dialog_urls)"));
    assert!(!arrowcloud.contains("show_arrowcloud_result_dialogs"));
    assert!(!arrowcloud.contains("spawn_result_dialog_download"));
    let evaluation = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/evaluation.rs"),
    )
    .expect("Simply Love Evaluation source should be readable");
    for runtime_call in [
        "deadsync_profile_gameplay::save_local_scores_from_app_runtime",
        "deadsync_profile_gameplay::save_itl_data_from_app_runtime",
        "scores::submit_groovestats_payloads_from_gameplay",
        "scores::submit_arrowcloud_payloads_from_gameplay",
        "scores::tick_groovestats_auto_retries",
        "scores::tick_arrowcloud_auto_retries",
        "scores::retry_groovestats_submit",
        "scores::retry_arrowcloud_submit",
        "scores::get_groovestats_submit_ui_status_for_side",
        "scores::get_arrowcloud_submit_ui_status_for_side",
        "scores::get_groovestats_submit_event_progress_for_side",
        "scores::get_groovestats_submit_record_banner_for_side",
        "scores::groovestats_next_retry_remaining_secs",
        "scores::arrowcloud_next_retry_remaining_secs",
    ] {
        assert!(
            !evaluation.contains(runtime_call),
            "Evaluation still executes score-submission runtime call {runtime_call}"
        );
    }
    assert!(
        evaluation.contains("submission_retry_available")
            && evaluation.contains("if let Some(submissions) = view.submissions")
            && evaluation.contains("state.submissions = submissions")
    );

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    assert!(
        views.contains("pub struct EvaluationSubmissionView")
            && views.contains("pub submissions: Option<[EvaluationSubmissionView; 2]>")
    );

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let result_dialog_worker =
        production_source(&root.join("crates/deadsync-shell/src/app/arrowcloud_result_dialog.rs"));
    assert!(result_dialog_worker.contains("request.download_images()"));
    assert!(shell.contains("take_result_dialog_requests()"));
    assert!(contains_rust(&shell, "if is_current(request.side, &request.chart_hash, request.token) {"));
    assert!(contains_rust(&shell, "if is_current(ready.side, &ready.chart_hash, ready.token) {"));
    let evaluation_views = production_source(
        &root.join("crates/deadsync-shell/src/app/evaluation_views.rs"),
    );
    assert!(contains_rust(&evaluation_views, "chart_queries(self.state.screens.evaluation_stage.as_ref())"));
    assert!(!evaluation_views.contains(".score_info"));
    let retry = shell.split_once("fn retry_evaluation_submissions(").unwrap().1;
    let retry = retry.split_once("fn sync_active_online_runtime_view(").unwrap().0;
    assert!(contains_rust(retry, "chart_queries(self.state.screens.evaluation_stage.as_ref())"));
    assert!(!retry.contains(".score_info"));
    assert!(!shell.contains("screens::evaluation::submission_retry_available("));
    shell.push_str(&evaluation_views);
    for shell_owner in [
        "fn submission_views",
        "fn execute_evaluation_score_runtime",
        "fn retry_evaluation_submissions",
        "deadsync_profile_gameplay::save_local_scores_from_app_runtime",
        "deadsync_profile_gameplay::save_itl_data_from_app_runtime",
        "deadsync_profile_gameplay::itl_current_score_hundredths_from_runtime(gameplay, player)",
        "scores::submit_groovestats_payloads_from_gameplay",
        "scores::tick_evaluation_auto_retries",
        "scores::retry_groovestats_submit",
    ] {
        assert!(
            contains_rust(&shell, shell_owner),
            "shell must own Evaluation submission operation {shell_owner}"
        );
    }
}

#[test]
fn evaluation_leaderboards_are_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let evaluation = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/evaluation.rs"),
    )
    .expect("Simply Love Evaluation source should be readable");
    for runtime_access in [
        "deadsync_online::score_compat",
        "scores::get_or_fetch_player_leaderboards_for_side",
        "scores::get_machine_leaderboard_local",
        "scores::get_personal_leaderboard_local_for_side",
        "scores::groovestats_eval_state_from_gameplay",
        "deadsync_profile_gameplay::itl_eval_state_from_app_runtime",
    ] {
        assert!(
            !evaluation.contains(runtime_access),
            "Evaluation still accesses leaderboard runtime/cache through {runtime_access}"
        );
    }
    assert!(
        evaluation.contains("pub const fn leaderboard_requests")
            && evaluation.contains("if let Some(scoreboxes) = view.scoreboxes")
            && evaluation.contains("&scoreboxes[player_idx]")
    );

    let views = read_source(root.join("crates/deadsync-theme/src/views.rs"))
        .expect("Shared theme views should be readable");
    assert!(
        views.contains("pub struct EvaluationStageView<N, S>")
            && views.contains("pub score_info: EvaluationScores<N, S>")
    );
    let runtime_views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    assert!(
        runtime_views.contains("pub scoreboxes: Option<[ScoreboxSideView; 2]>")
    );

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/evaluation_views.rs"))
            .expect("shell Evaluation view owner should be readable"),
    );
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/session_results.rs"))
            .expect("shell result view adapter should be readable"),
    );
    for shell_owner in [
        "fn evaluation_entry",
        "scores::get_machine_leaderboard_local",
        "scores::get_personal_leaderboard_local_for_side",
        "scores::groovestats_eval_state_from_gameplay",
        "deadsync_profile_gameplay::itl_eval_state_from_app_runtime",
        "scores::get_or_fetch_player_leaderboards_for_profile",
        "profile_data::runtime_music_profile_snapshot",
        "ActiveTheme::evaluation_leaderboard_requests",
    ] {
        assert!(
            contains_rust(&shell, shell_owner),
            "shell must own Evaluation leaderboard operation {shell_owner}"
        );
    }
}

#[test]
fn evaluation_config_and_profile_runtime_is_shell_prepared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let evaluation = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/evaluation.rs"),
    )
    .expect("Simply Love Evaluation source should be readable");
    for runtime_access in ["config::runtime::get()", "profile::"] {
        assert!(
            !evaluation.contains(runtime_access),
            "Evaluation still reaches into shell-owned runtime state through {runtime_access}"
        );
    }
    for component in [
        "components/evaluation/event_progress.rs",
        "components/evaluation/pane_percentage.rs",
        "components/evaluation/pane_qr.rs",
        "components/evaluation/pane_stats.rs",
        "components/evaluation/pane_timing.rs",
        "components/evaluation/pane_timing_arrows.rs",
        "components/evaluation/utils.rs",
    ] {
        let source = read_source(
            root.join("crates/deadsync-theme-simply-love/src/screens")
                .join(component),
        )
        .expect("Evaluation component should be readable");
        assert!(
            !source.contains("config::runtime::get()"),
            "{component} still reads Evaluation policy from config"
        );
        assert!(
            !source.contains("current_machine_font_key"),
            "{component} still resolves fonts through mutable config"
        );
    }
    assert!(!evaluation.contains("current_machine_font_key"));
    assert!(
        evaluation.contains("context: EvaluationContextView")
            && evaluation.contains("if let Some(context) = view.context")
            && evaluation.contains("state.context = context")
            && evaluation.contains("if let Some(favorites) = view.favorites")
            && evaluation.contains("state.favorites = favorites")
            && evaluation.contains("SimplyLoveProfileRequest::ToggleEvaluationFavorite { side }")
            && evaluation.contains("policy.machine_font")
            && evaluation.contains("machine_font_key(policy.machine_font")
    );

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    for prepared_view in [
        "pub struct EvaluationPolicyView",
        "pub struct EvaluationPlayerView",
        "pub struct EvaluationContextView",
        "pub favorites: Option<[bool; 2]>",
        "pub transparent_panels: bool",
        "pub machine_font: deadsync_config::theme::MachineFont",
    ] {
        assert!(
            views.contains(prepared_view),
            "Evaluation prepared view is missing {prepared_view}"
        );
    }

    let mut shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/evaluation_views.rs"))
            .expect("shell Evaluation view owner should be readable"),
    );
    shell.push_str(
        &read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
            .expect("shell profile executor should be readable"),
    );
    for shell_owner in [
        "fn evaluation_context_view(",
        "crate::session_results::evaluation_view(",
        "profile_data::runtime_evaluation_favorite_membership",
        "ProfileRequest::ToggleEvaluationFavorite { side }",
        "profile::toggle_favorite(side, chart_hash)",
    ] {
        assert!(
            contains_rust(&shell, shell_owner),
            "shell must own Evaluation runtime operation {shell_owner}"
        );
    }
}

#[test]
fn qr_login_workers_and_persistence_are_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let qr = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/options/qr_login.rs"),
    )
    .expect("QR login source should be readable");
    for runtime_detail in [
        "deadsync_online",
        "std::thread::spawn",
        "std::sync::mpsc",
        "AtomicBool",
        "profile::set_",
        "profile::get_",
        "api_key",
    ] {
        assert!(
            !qr.contains(runtime_detail),
            "Simply Love QR presentation still owns runtime detail {runtime_detail}"
        );
    }
    assert!(
        qr.contains("create_login_ui(request: &crate::SimplyLoveQrLoginRequest)")
            && qr.contains("pub(crate) fn apply_events")
            && qr.contains("SimplyLoveQrLoginEvent::Started")
            && qr.contains("SimplyLoveQrLoginEvent::Succeeded")
            && qr.contains("SimplyLoveQrLoginEvent::Failed")
    );

    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    assert!(
        effects.contains("pub struct QrLoginRequest")
            && effects.contains("pub enum QrLoginEvent")
            && effects.contains("StartQrLogin(QrLoginRequest)")
            && effects.contains("CancelQrLogin(QrLoginService)")
            && !effects.contains("RefreshArrowCloudStatus")
    );

    for login in ["arrowcloud_login.rs", "groovestats_login.rs"] {
        let source = read_source(
            root.join("crates/deadsync-theme-simply-love/src/screens")
                .join(login),
        )
        .expect("QR-login screen should be readable");
        assert!(!source.contains("config::runtime::get()"));
        assert!(source.contains("dedicated_three_key_nav"));
    }

    let shell_service = read_source(root.join("crates/deadsync-shell/src/qr_login.rs"))
        .expect("shell QR-login service should be readable");
    for shell_owner in [
        "arrowcloud::run_device_login_session",
        "groovestats::run_qr_login_session",
        "std::thread::spawn",
        "persist_credentials",
        "profile::set_arrowcloud_api_key",
        "profile::set_groovestats_credentials",
        "deadsync_online::runtime::refresh_arrowcloud_status()",
    ] {
        assert!(
            shell_service.contains(shell_owner),
            "shell QR-login service must own {shell_owner}"
        );
    }

    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(
        shell_app.contains("self.qr_login.poll()")
            && shell_app.contains("OnlineRequest::StartQrLogin")
            && shell_app.contains("OnlineRequest::CancelQrLogin")
            && shell_app.contains("screens::arrowcloud_login::apply_events")
            && shell_app.contains("screens::groovestats_login::apply_events")
    );
}

#[test]
fn simply_love_main_menu_uses_prepared_runtime_view() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let views = read_source(root.join("crates/deadsync-theme/src/main_menu.rs"))
        .expect("shared main-menu contract should be readable");
    for field in [
        "pub struct MainMenuRuntimeView",
        "pub allow_shutdown_host: bool",
        "pub dedicated_three_key_nav: bool",
        "pub song_count: usize",
        "pub pack_count: usize",
        "pub course_count: usize",
        "pub credit_remainder: u8",
        "pub coins_per_credit: u8",
        "pub groovestats: MainMenuGrooveStatus",
        "pub arrowcloud: MainMenuArrowCloudStatus",
        "pub smx_conflict: Option<MainMenuSmxConflictView>",
    ] {
        assert!(views.contains(field), "main-menu view is missing {field}");
    }

    let menu =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/menu.rs"))
            .expect("Simply Love menu should be readable");
    assert!(menu.contains("runtime_view: MainMenuRuntimeView"));
    assert!(menu.contains("pub fn sync_runtime_view"));
    assert!(menu.contains("impl ThemeMainMenu for crate::SimplyLoveTheme"));
    assert!(menu.contains("menu_splash::build("));
    for runtime_read in [
        "deadsync_config::runtime::get",
        "deadsync_simfile::runtime_cache",
        "deadsync_online::runtime",
        "deadsync_smx::manager",
        "get_song_cache(",
        "get_course_cache(",
        "runtime_get_status(",
    ] {
        assert!(
            !menu.contains(runtime_read),
            "Simply Love menu still reads runtime service {runtime_read}"
        );
    }

    let shell = read_source(root.join("crates/deadsync-shell/src/main_menu.rs"))
        .expect("shell main-menu bridge should be readable");
    assert!(!shell.contains("deadsync_theme_simply_love"));
    for runtime_read in [
        "runtime_view(coin_balance: u32) -> MainMenuRuntimeView",
        "deadsync_config::runtime::get()",
        "deadsync_simfile::runtime_cache::get_song_cache()",
        "deadsync_simfile::runtime_cache::get_course_cache()",
        "deadsync_online::groovestats::runtime_get_status()",
        "deadsync_online::arrowcloud::runtime_get_status()",
        "deadsync_smx::conflict_warning_active()",
    ] {
        assert!(
            shell.contains(runtime_read),
            "shell main-menu bridge is missing {runtime_read}"
        );
    }

    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(app.contains("crate::main_menu::runtime_view(self.state.coin.coin_balance())"));
    for hook in [
        "menu_state: crate::title_menu::InstalledMenu",
        "(mount.title)(color_index)",
        "menu_state.sync_runtime(",
        "menu_state.update(",
        "MainMenuPhase::Entering",
        "menu_state.handle_raw_key(",
        "menu_state.push_actors(",
        "menu_state.push_exit_overlay(",
    ] {
        assert!(app.contains(hook), "shell main menu is missing {hook}");
    }
    for concrete in ["screens::menu::", "menu_state.active_color_index", "menu_splash::build(", "fade.menu_exit_elapsed"] {
        assert!(!app.contains(concrete), "shell still applies menu presentation through {concrete}");
    }
    let factory = production_source(&root.join("crates/deadsync-shell/src/title_menu.rs"));
    for hook in [
        "T::handle_menu_input(&mut self.state, input)",
        "T::push_menu_actors(",
    ] {
        assert!(contains_rust(&factory, hook), "installed title menu is missing {hook}");
    }
}

#[test]
fn simply_love_three_key_navigation_uses_prepared_policy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screens = root.join("crates/deadsync-theme-simply-love/src/screens");
    let input = read_source(screens.join("input.rs"))
        .expect("shared Simply Love input should be readable");
    assert!(!input.contains("config::runtime::get()"));
    assert!(
        input.contains("pub fn three_key_menu_action(")
            && input.contains("enabled: bool")
            && input.contains("three_key_menu_action_enabled(chord, ev, enabled)")
    );

    for screen in [
        "arrowcloud_login.rs",
        "groovestats_login.rs",
        "manage_local_profiles.rs",
        "menu.rs",
    ] {
        let source = read_source(screens.join(screen))
            .expect("three-key navigation consumer should be readable");
        assert!(
            source.contains("dedicated_three_key_nav"),
            "{screen} must consume prepared three-key navigation policy"
        );
    }
}

#[test]
fn simply_love_shared_visuals_use_theme_resolved_policy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shared = root.join("crates/deadsync-theme-simply-love/src/screens/components/shared");
    let screen_bar =
        read_source(shared.join("screen_bar.rs")).expect("screen bar should be readable");
    let background = read_source(shared.join("visual_style_bg.rs"))
        .expect("visual style background should be readable");
    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let visual_styles =
        read_source(root.join("crates/deadsync-theme-simply-love/src/visual_styles.rs"))
            .expect("Simply Love visual-style facade should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");

    for (name, source) in [("screen bar", &screen_bar), ("background", &background)] {
        for runtime_read in [
            "config::runtime::get()",
            "crate::config",
            "visual_styles::shared_background_texture_key()",
        ] {
            assert!(
                !source.contains(runtime_read),
                "Simply Love {name} still owns runtime visual access {runtime_read}"
            );
        }
        assert!(source.contains("SimplyLoveVisualPolicyView"));
    }

    assert!(
        views.contains("pub struct SimplyLoveVisualPolicyView")
            && views.contains("pub enum VisualBackgroundView")
            && views.contains("pub enum ScreenBarBackgroundView")
            && views.contains("pub assets: &'static crate::visual_styles::Assets")
    );
    for removed_adapter in [
        "pub fn current_style(",
        "pub fn current_srpg_variant(",
        "pub fn current_assets(",
        "pub fn title_logo_texture_key(",
        "pub fn select_color_texture_key(",
        "pub fn gameplayin_splode_texture_key(",
        "pub fn combo_100milestone_splode_texture_key(",
    ] {
        assert!(
            !visual_styles.contains(removed_adapter),
            "global visual adapter returned through {removed_adapter}"
        );
    }
    for path in rust_files(&root.join("crates/deadsync-theme-simply-love/src/screens")) {
        let source = read_source(&path).expect("Simply Love screen should be readable");
        for global_selector in [
            "visual_styles::current_style()",
            "visual_styles::current_srpg_variant()",
            "visual_styles::srpg10_active()",
            "visual_styles::select_color_texture_key()",
            "visual_styles::title_logo_texture_key()",
            "visual_styles::gameplayin_splode_texture_key()",
        ] {
            assert!(
                !source.contains(global_selector),
                "{} still resolves visual policy through {global_selector}",
                path.display()
            );
        }
    }
    assert!(
        shell.contains("let visual = SimplyLoveVisualPolicyView::from_config(config)")
            && shell.contains("visual.background_video(config.show_video_backgrounds)")
            && !shell.contains("visual_styles::for_style_and_variant(")
            && contains_rust(&views, "machine_bar_color.resolve(config.visual_style.presentation_style(config.srpg_variant))")
            && views.contains("visual_styles::for_style_and_variant(")
    );
}

#[test]
fn simply_love_mappings_uses_shell_prepared_config_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let screen =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/mappings.rs"))
            .expect("Simply Love mappings screen should be readable");
    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let effects = read_source(root.join("crates/deadsync-theme/src/app_requests.rs"))
        .expect("Simply Love effects should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/mappings.rs"))
        .expect("shell mappings adapter should be readable");
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");

    for runtime_read in [
        "crate::config",
        "deadsync_config::runtime::get",
        "with_keymap",
        "get_keymap",
        "update_keymap_binding_unique_keyboard_saved",
        "update_keymap_binding_unique_gamepad_saved",
        "current_machine_font_key",
    ] {
        assert!(
            !screen.contains(runtime_read),
            "Simply Love mappings still reads runtime service {runtime_read}"
        );
    }
    assert!(
        views.contains("pub struct MappingsRuntimeView")
            && views.contains("pub keymap: Keymap")
            && views.contains("pub machine_font: deadsync_config::theme::MachineFont")
            && views.contains("pub input_debounce_seconds: f32")
            && views.contains("pub dedicated_three_key_nav: bool")
    );
    assert!(
        effects.contains("pub enum MappingsConfigRequest")
            && effects.contains("Mappings(MappingsConfigRequest)")
            && screen.contains("updated_keymap_unique_keyboard")
            && screen.contains("updated_keymap_unique_gamepad")
            && screen.contains("cleared_keymap")
    );
    assert!(
        shell.contains("pub(crate) fn runtime_view() -> MappingsRuntimeView")
            && shell.contains("keymap: get_keymap()")
            && shell.contains("machine_font: cfg.machine_font")
            && screen.contains("machine_font_key(state.runtime.machine_font")
            && shell.contains("pub(crate) fn execute(request: MappingsConfigRequest)")
            && shell.contains("config::keybinds::update_keymap_binding_unique_keyboard_saved")
            && shell.contains("config::keybinds::update_keymap_binding_unique_gamepad_saved")
            && shell.contains("config::keybinds::clear_keymap_binding_saved")
            && shell.contains("config::runtime_update::update_only_dedicated_menu_buttons(false)")
            && shell_app.contains("ConfigRequest::Mappings(request)")
    );
}

#[test]
fn simply_love_select_flow_uses_shell_prepared_session_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for screen in ["select_color.rs", "select_style.rs", "select_mode.rs"] {
        let source = read_source(
            root.join("crates/deadsync-theme-simply-love/src/screens")
                .join(screen),
        )
        .expect("Simply Love select-flow screen should be readable");
        for runtime_access in [
            "deadsync_profile::compat",
            "config::runtime::get",
            "current_machine_font_key",
        ] {
            assert!(
                !source.contains(runtime_access),
                "{screen} still accesses {runtime_access} directly"
            );
        }
        assert!(source.contains("SelectFlowRuntimeView"));
        assert!(source.contains("select_flow_footer::push"));
        if screen != "select_color.rs" {
            assert!(source.contains("machine_font_key(visual_policy.machine_font"));
        }
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/select_flow.rs"))
        .expect("shell select-flow adapter should be readable");
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    let profile_executor = read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
        .expect("shell profile executor should be readable");

    assert!(views.contains("pub struct SelectFlowPlayerView"));
    assert!(views.contains("pub struct SelectFlowRuntimeView"));
    assert!(profile_requests.contains("SetPlayStyle(PlayStyle)"));
    assert!(profile_requests.contains("SetPlayMode(PlayMode)"));
    for shell_access in [
        "profile::get_for_side(side)",
        "profile::get_session_play_style()",
        "profile::get_session_play_mode()",
        "let cfg = config::runtime::get()",
        "color_index: cfg.theme_color",
    ] {
        assert!(
            shell.contains(shell_access),
            "shell adapter lacks {shell_access}"
        );
    }
    assert!(profile_executor.contains("ProfileRequest::SetPlayStyle"));
    assert!(profile_executor.contains("ProfileRequest::SetPlayMode"));
}

#[test]
fn music_wheels_use_the_game_catalog_and_keep_auxiliary_screens() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let game = production_source(&root.join("crates/deadsync-gameplay/src/music_wheel.rs"));
    let theme = root.join("crates/deadsync-theme-simply-love/src/screens");
    let selection = read_source(theme.join("select_music.rs")).expect("Select Music source");
    let wheel = production_source(&theme.join("components/select_music/music_wheel.rs"));
    let openitg = production_source(&root.join("crates/deadsync-theme-openitg/src/select_music.rs"));
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs")).expect("application source");
    assert!(game.contains("pub use deadsync_chart::music_wheel::{MusicWheelEntry, WheelRandomAction}"));
    assert!(selection.contains("pub use deadsync_gameplay::music_wheel::MusicWheelEntry"));
    assert!(selection.contains("wheel_entry_index(state.selected_index, direction,"));
    assert!(wheel.contains("wheel_entry_index(p.selected_index,"));
    assert!(openitg.contains("SelectMusicView<'_>"));
    assert!(app.contains("self.state.screens.wheel(CurrentScreen::SelectMusic)"));
    assert!(app.contains("select_music::select_music_view("));
    assert!(app.contains("selection.push_music("));
    assert!(app.contains("select_music::push_select_music_overlays("));
    assert!(selection.contains("push_select_music_overlays(actors, state, asset_manager, visual_policy, true, None)"));
    assert!(contains_rust(
        &app,
        "self.state.screens.selection_presentation.as_deref().map(|selection| selection.profile_picker())"
    ));
}

#[test]
fn application_dispatches_mounted_presentations_through_shared_contracts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src");
    let main = production_source(&root.join("src/main.rs"));
    let mounting = production_source(&shell.join("mounted_theme.rs"));
    let registry = production_source(&root.join("src/theme_registry.rs"));
    let app = read_source(shell.join("app/mod.rs")).expect("application source");
    let app = app.split("\n#[cfg(test)]\nmod tests {").next().unwrap();

    assert!(main.contains("theme_registry::mount(config.theme_flag)"));
    assert!(!main.contains("\"--theme-"));
    assert!(registry.contains("ThemeFlag::StepMania395 => ThemeMount"));
    assert!(registry.contains("InstalledMenu::mount::<StepManiaTheme>"));
    assert!(registry.contains("session_end: Some(Box::new(StepManiaSessionEnd))"));
    let native_mount = registry.split("ThemeFlag::StepMania395 => ThemeMount").nth(1).unwrap()
        .split("ThemeFlag::SimplyLove => ThemeMount").next().unwrap();
    assert!(!native_mount.contains("FALLBACK_TRANSITIONS"));
    assert!(contains_rust(native_mount, "gameplay: STEPMANIA_GAMEPLAY"));
    for hook in [
        "kind: StepManiaTheme::transition_kind",
        "exit: StepManiaTheme::out_transition",
        "screen_alpha: StepManiaTheme::screen_alpha",
        "entry_sound: StepManiaTheme::entry_sound",
        "exit_sound: StepManiaTheme::exit_sound",
    ] {
        assert!(contains_rust(native_mount, hook), "unmounted native transition: {hook}");
    }
    let native = root.join("crates/deadsync-theme-stepmania-395/src");
    let native_manifest = read_source(native.parent().unwrap().join("Cargo.toml")).unwrap();
    assert!(!native_manifest.contains("deadsync-theme-simply-love"));
    for path in production_rust_files(&native) {
        let source = production_source(&path);
        for reader in ["std::fs", "ThemePackage", "roxmltree", "metrics.ini", "BGAnimation.ini"] {
            assert!(!source.contains(reader), "native theme reads {reader} in {}", path.display());
        }
    }

    for (interface, implementation) in [
        ("StagePresentation", "OpenItgStagePresentation"),
        ("StagePresentation", "StepManiaStagePresentation"),
        ("SelectionPresentation", "OpenItgSelectionPresentation"),
        ("SelectionPresentation", "StepManiaMusicWheel"),
        ("SystemOptionsPresentation", "OpenItgSystemOptions"),
        ("AttractPresentation", "OpenItgIntro"),
        ("StartupPresentation", "StepManiaStartup"),
        ("MusicWheelPresentation", "StepManiaMusicWheel"),
        ("PlayerOptionsLayout", "StepManiaPlayerOptions"),
        ("SystemOptionsPresentation", "StepManiaSystemOptions"),
    ] {
        assert!(mounting.contains(interface));
        assert!(registry.contains(implementation));
        assert!(!app.contains(implementation));
    }

    for path in production_rust_files(&shell) {
        let source = production_source(&path);
        for concrete in [
            "deadsync_theme_openitg",
            "ThemeFlag::OpenItg",
            "deadsync_theme_stepmania_395",
            "ThemeFlag::StepMania395",
        ] {
            assert!(
                !source.contains(concrete),
                "{} uses {concrete} outside theme composition",
                path.display()
            );
        }
    }
}

#[test]
fn selection_theme_owns_density_mesh_and_fallback_artwork() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src");
    for path in ["command.rs", "app/commands.rs"] {
        let source = production_source(&shell.join(path));
        for concrete in ["276.0", "286.0", "build_density_histogram_mesh(", "\"banner1.png\""] {
            assert!(!source.contains(concrete), "{path} chooses {concrete}");
        }
    }
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/select_music.rs"),
    );
    assert!(theme.contains("fn resolve_wheel_banner("));
    assert!(theme.contains("fn set_density_graph("));
    assert!(theme.contains("build_density_histogram_mesh("));
}

#[test]
fn gameplay_graph_geometry_is_supplied_by_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates");
    let game = root.join("deadsync-gameplay/src");
    let init = production_source(&game.join("runtime_init.rs"));
    let graph = production_source(&game.join("density_graph.rs"));
    assert!(!init.contains("step_stats_density_graph_width"));
    assert!(!init.contains("nps_graph_at_top"));
    assert!(!graph.contains("StepStatsPlayStyle"));
    assert!(graph.contains("pub struct DensityGraphLayout"));

    let theme = root.join("deadsync-theme-simply-love/src");
    let layout = production_source(&theme.join("step_stats.rs"));
    let gameplay = production_source(&theme.join("screens/gameplay.rs"));
    assert!(layout.contains("fn density_graph_layout("));
    assert!(layout.contains("fn step_stats_density_graph_width("));
    assert!(gameplay.contains("prepared.configure_density_graph(crate::step_stats::density_graph_layout)"));
}

#[test]
fn twitch_service_does_not_own_overlay_presentation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates");
    let shell = root.join("deadsync-shell/src");
    let twitch = production_source(&shell.join("twitch.rs"));
    let mounting = production_source(&shell.join("mounted_theme.rs"));
    assert!(!twitch.contains("deadsync_theme_simply_love"));
    assert!(!twitch.contains("placement("));
    assert!(!twitch.contains("Set Twitch Channel"));
    assert!(twitch.contains("fn snapshot("));
    assert!(mounting.contains("TwitchChatPresentation"));
}

#[test]
fn simply_love_navigation_flow_uses_narrow_shell_prepared_inputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let flow =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/flow.rs"))
            .expect("Simply Love flow should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/screen_flow.rs"))
        .expect("shell flow adapter should be readable");
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    let profile_executor = read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
        .expect("shell profile executor should be readable");
    let game_flow = production_source(&root.join("crates/deadsync-core/src/session_flow.rs"));

    for oversized_input in [
        "deadsync_config::app_config::Config",
        "profiles: &[Profile",
        "preferred_difficulty_indices(profiles",
        "profile_combo_carry(profiles",
    ] {
        assert!(
            !flow.contains(oversized_input),
            "Simply Love flow still consumes oversized input {oversized_input}"
        );
    }
    for contract in [
        "pub struct SessionNavigationPolicy",
        "pub show_select_profile: bool",
        "pub show_select_play_mode: bool",
        "pub show_eval_summary: bool",
        "pub show_name_entry: bool",
        "pub show_gameover: bool",
    ] {
        assert!(game_flow.contains(contract), "game session flow lacks {contract}");
    }
    assert!(flow.contains("pub preferred_difficulties: [usize; PLAYER_SLOTS]"));
    assert!(flow.contains("deadsync_core::session_flow::resolve_navigation("));
    for concrete in ["SimplyLove", "deadsync_theme"] {
        assert!(!game_flow.contains(concrete));
    }
    let shell_flow = shell.split_once("const fn navigation_policy").unwrap().1;
    let shell_flow = shell_flow.split_once("#[cfg(test)]").unwrap().0;
    assert!(!shell_flow.contains("SimplyLove"));
    assert!(
        shell.contains("const fn navigation_policy(config: &Config)")
            && shell.contains("show_select_profile: config.machine_show_select_profile")
            && shell.contains("show_eval_summary: config.machine_show_eval_summary")
            && shell.contains("session_flow::resolve_navigation(")
            && shell.contains("Screen::SESSION_SCREENS")
            && profile_requests.contains("profile_combo_carry(&profiles)")
            && profile_requests.contains("preferred_difficulty_indices(&profiles, session.play_style)")
            && shell.contains("session_flow::profile_selection_target(")
            && profile_executor.contains("profile_selection_target("),
        "theme navigation must receive prepared inputs from the game and shell"
    );
    let input = production_source(&root.join("crates/deadsync-shell/src/app/input_routing.rs"));
    let navigation = production_source(&root.join("crates/deadsync-shell/src/app/screen_nav.rs"));
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs")).unwrap();
    assert!(contains_rust(&input, "self.state.session.remember_menu_start(&ev); self.state.screens.menu_state.handle_input(&ev)"));
    for entry in [&app, &navigation] {
        assert!(entry.contains("self.state.session.menu_start_side"));
        assert!(!entry.contains("menu_state.started_by_p2"));
    }
}

#[test]
fn simply_love_post_song_flow_uses_shell_prepared_runtime_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for screen in ["gameover.rs", "evaluation_summary.rs", "initials.rs"] {
        let source = read_source(
            root.join("crates/deadsync-theme-simply-love/src/screens")
                .join(screen),
        )
        .expect("Simply Love post-song screen should be readable");
        for runtime_access in [
            "deadsync_profile::compat",
            "deadsync_online::score_compat",
            "config::runtime::get",
            "current_machine_font_key",
        ] {
            assert!(
                !source.contains(runtime_access),
                "{screen} still accesses {runtime_access} directly"
            );
        }
        assert!(source.contains("PostSongRuntimeView"));
        assert!(source.contains("runtime.machine_font"));
    }

    let views = read_source(root.join("crates/deadsync-theme-simply-love/src/views.rs"))
        .expect("Simply Love views should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/post_song.rs"))
        .expect("shell post-song adapter should be readable");
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell runtime executor should be readable");
    let profile_requests = read_source(root.join("crates/deadsync-profile/src/requests.rs"))
        .expect("game profile requests should be readable");
    let profile_executor = read_source(root.join("crates/deadsync-shell/src/app/profile_requests.rs"))
        .expect("shell profile executor should be readable");

    assert!(views.contains("pub struct PostSongPlayerView"));
    assert!(views.contains("pub struct PostSongRuntimeView"));
    assert!(profile_requests.contains("UpdateInitials([Option<String>; PLAYER_SLOTS])"));
    for shell_access in [
        "profile::get_for_side(side)",
        "scores::total_songs_played_for_side",
        "scores::get_machine_leaderboard_local",
        "config::runtime::get()",
    ] {
        assert!(
            shell.contains(shell_access),
            "shell adapter lacks {shell_access}"
        );
    }
    assert!(profile_executor.contains("ProfileRequest::UpdateInitials"));
    assert!(app.contains("post_song::initials_runtime_view"));
    assert!(app.contains("post_song::gameover_runtime_view"));
    assert!(shell.contains("machine_font: cfg.machine_font"));
}

#[test]
fn simply_love_gameplay_smx_execution_is_shell_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"))
            .expect("Simply Love gameplay should be readable");
    let views = production_source(&root.join("crates/deadsync-theme/src/views.rs"));
    for contract in ["pub struct SmxSensorPanelView", "pub struct SmxSensorPadView", "pub trait GameplayLivePresentation<G>"] {
        assert!(
            views.contains(contract),
            "the shared theme contract is missing {contract}"
        );
    }
    assert!(theme.contains("fn sync_smx_sensors("));
    for runtime_type in [
        "deadsync_smx",
        "SensorTestData",
        "SmxConfig",
        "SensorTestMode",
        "get_test_data(",
        "get_config(",
        "set_test_mode(",
        "smx_sensor_pad_plan(",
        "smx_sensor_refresh_accum",
        "std::env::var",
    ] {
        assert!(
            !theme.contains(runtime_type),
            "Simply Love gameplay still executes SMX runtime operation {runtime_type}"
        );
    }

    let shell = read_source(root.join("crates/deadsync-shell/src/gameplay_runtime.rs"))
        .expect("shell gameplay runtime bridge should be readable");
    for execution in [
        "fn enter_smx_sensors",
        "fn refresh_smx_sensors",
        "fn stage_smx_sensor_pad_plan",
        "let session = &stage.gameplay.setup.session",
        "pub(crate) struct GameplayTelemetryCursor",
        "cursor.smx_refresh_due(delta_time)",
        "deadsync_smx::set_test_mode",
        "SensorTestMode::CalibratedValues",
        "SensorTestMode::Off",
        "deadsync_smx::get_config",
        "deadsync_smx::get_test_data",
        "state.presentation.sync_smx_sensors(cursor.smx_views)",
    ] {
        assert!(
            shell.contains(execution),
            "shell gameplay runtime is missing SMX execution {execution}"
        );
    }


    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let navigation = read_source(root.join("crates/deadsync-shell/src/app/screen_nav.rs"))
        .expect("shell navigation should be readable");
    assert!(app.contains("crate::gameplay_runtime::exit(gs, &mut self.state.screens.gameplay_telemetry)"));
    assert!(navigation.contains("crate::gameplay_runtime::exit(gs, &mut self.state.screens.gameplay_telemetry)"));
}

#[test]
fn presentation_crates_do_not_import_runtime_renderers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for crate_name in [
        "deadsync-notefield",
        "deadsync-theme",
        "deadsync-theme-simply-love",
    ] {
        let crate_dir = root.join("crates").join(crate_name);
        let mut files = rust_files(&crate_dir.join("src"));
        files.push(crate_dir.join("Cargo.toml"));
        for file in files {
            let text = read_source(&file).expect("presentation file should be readable");
            for token in [
                "deadlib-renderer",
                "deadlib_renderer",
                "deadlib-render-backend-",
                "deadlib_render_backend_",
            ] {
                if text.contains(token) {
                    failures.push(format!("{}: {token}", rel_path(&root, &file)));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "presentation crates must consume render contracts, not runtime renderers:\n{}",
        failures.join("\n")
    );
}

#[test]
fn game_presentation_contracts_are_owned_below_themes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = |name: &str| {
        read_source(root.join("crates").join(name).join("Cargo.toml"))
            .expect("manifest should be readable")
    };
    let theme = manifest("deadsync-theme");
    let notefield = manifest("deadsync-notefield");
    let simply_love = manifest("deadsync-theme-simply-love");

    for game in [
        &notefield,
        &manifest("deadsync-config"),
        &manifest("deadsync-assets"),
    ] {
        assert!(!game.contains("deadsync-theme"));
    }
    assert!(notefield.contains("deadsync-core ="));
    assert!(theme.contains("deadsync-core ="));
    assert!(!theme.contains("deadsync-notefield ="));
    assert!(!theme.contains("deadsync-theme-simply-love"));
    assert!(simply_love.contains("deadsync-theme ="));
    assert!(simply_love.contains("deadsync-notefield ="));
}

#[test]
fn simply_love_platform_access_is_limited_to_physical_input() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crate_dir = root.join("crates/deadsync-theme-simply-love");
    let manifest = read_source(crate_dir.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    assert!(manifest.contains("deadlib-platform"));

    for file in rust_files(&crate_dir.join("src")) {
        let source = read_source(&file).expect("Simply Love source should be readable");
        assert!(
            !source
                .replace("deadlib_platform::input::", "")
                .contains("deadlib_platform"),
            "{} imports platform services beyond physical input types",
            rel_path(&root, &file)
        );
        if source.contains("deadsync_assets::resolve_asset_path") {
            // Fixture setup may resolve bundled inputs in a test-only module.
            let owner = file.parent().expect("source directory").join("mod.rs");
            assert!(
                file.file_name().is_some_and(|name| name == "tests.rs")
                    && read_source(owner).is_ok_and(|owner| {
                        contains_rust(&owner, "#[cfg(test)] mod tests;")
                    }),
                "{} still resolves concrete asset paths directly",
                rel_path(&root, &file)
            );
        }
    }

    let assets = read_source(root.join("crates/deadsync-assets/src/lib.rs"))
        .expect("asset bridge should be readable");
    assert!(
        assets.contains("pub fn resolve_asset_path(path: &str)")
            && assets.contains("pub fn open_bundled_image(path: &str)")
    );
    let content_reload =
        read_source(root.join("crates/deadsync-shell/src/content_reload.rs"))
            .expect("shell content reload service should be readable");
    assert!(
        content_reload.contains("scan_and_load_songs_with_progress_counts")
            && content_reload.contains("scan_and_load_courses_with_progress_counts")
            && content_reload.contains("service.start_initialization(dirs.songs_dir(), dirs.courses_dir(), audio_available)")
    );
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(shell.contains("startup_screen: (mount.startup)(color_index)"));
    assert!(!shell.contains("init::State"));
    let composition = read_source(root.join("src/theme_registry.rs"))
        .expect("executable theme registry should be readable");
    assert!(composition.contains("startup: startup_screen"));
}

#[test]
fn deterministic_gameplay_crate_stays_runtime_independent() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crate_dir = root.join("crates/deadsync-gameplay");
    let mut failures = Vec::new();

    if !crate_dir.exists() {
        failures.push("crates/deadsync-gameplay is missing".to_string());
    }

    if let Ok(manifest) = read_source(crate_dir.join("Cargo.toml")) {
        for token in [
            "deadsync-audio",
            "deadsync-audio-backend-",
            "deadsync-audio-stream",
            "deadlib-platform",
            "deadsync-config",
            "deadsync-input-fsr",
            "deadlib-input-native",
            "deadsync-lights",
            "deadsync-notefield",
            "deadsync-noteskin",
            "deadsync-online",
            "deadlib-present",
            "deadsync-profile",
            "deadsync-simfile",
            "deadsync-shell",
            "deadsync-smx",
            "deadsync-song-lua",
            "deadsync-theme",
            "deadsync-updater",
            "deadlib-render",
            "deadlib-render-backend-",
            "deadlib-renderer",
            "deadsync-score",
            "deadlib-video",
            "rssp",
            "rfd",
            "winit",
        ] {
            let count = manifest.match_indices(token).count();
            if count != 0 {
                failures.push(format!(
                    "crates/deadsync-gameplay/Cargo.toml references runtime dependency {token} {count} times"
                ));
            }
        }
    }

    let src_dir = crate_dir.join("src");
    if src_dir.exists() {
        for file in rust_files(&src_dir) {
            let rel = rel_path(&root, &file);
            let text = read_source(&file).expect("source file should be readable");
            for token in [
                "crate::app",
                "crate::assets",
                "crate::config",
                "crate::game",
                "crate::screens",
                "deadsync_audio",
                "deadsync_audio_backend_",
                "deadsync_audio_stream",
                "deadlib_platform",
                "deadsync_config",
                "deadsync_input_fsr",
                "deadlib_input_native",
                "deadsync_lights",
                "deadsync_notefield",
                "deadsync_noteskin",
                "deadsync_online",
                "deadlib_present",
                "deadsync_profile",
                "deadsync_simfile",
                "deadsync_shell",
                "deadsync_smx",
                "deadsync_song_lua",
                "deadsync_theme",
                "deadsync_updater",
                "deadlib_render",
                "deadlib_render_backend_",
                "deadlib_renderer",
                "deadsync_score",
                "deadlib_video",
                "rssp::",
                "rfd",
                "std::fs",
                "std::io",
                "std::net",
                "std::process",
                "winit",
            ] {
                let count = text.match_indices(token).count();
                if count != 0 {
                    failures.push(format!(
                        "{rel} references runtime dependency token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "deterministic gameplay crate should stay free of runtime dependencies:\n{}",
        failures.join("\n")
    );
}

#[test]
fn audio_core_lives_in_audio_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in [
        root.join("crates/deadlib-audio-core/src/lib.rs"),
        root.join("crates/deadlib-audio-core/src/mixer.rs"),
        root.join("crates/deadlib-audio-core/src/output.rs"),
        root.join("crates/deadlib-audio-core/src/position.rs"),
        root.join("crates/deadlib-audio-core/src/render.rs"),
        root.join("crates/deadlib-audio-core/src/ring.rs"),
        root.join("crates/deadlib-audio-core/src/telemetry.rs"),
    ] {
        if !file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &file)));
        }
    }

    for file in [
        root.join("crates/deadlib-audio/src/lib.rs"),
        root.join("crates/deadlib-audio/src/launch.rs"),
        root.join("crates/deadlib-audio-backend-alsa/src/lib.rs"),
        root.join("crates/deadlib-audio-backend-coreaudio/src/lib.rs"),
        root.join("crates/deadlib-audio-backend-freebsd-pcm/src/lib.rs"),
        root.join("crates/deadlib-audio-backend-jack/src/lib.rs"),
        root.join("crates/deadlib-audio-backend-pipewire/src/lib.rs"),
        root.join("crates/deadlib-audio-backend-pulse/src/lib.rs"),
        root.join("crates/deadlib-audio-backend-wasapi/src/lib.rs"),
    ] {
        if !file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &file)));
        }
    }

    if root.join("src/engine/audio/backends/telemetry.rs").exists() {
        failures.push(
            "src/engine/audio/backends/telemetry.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/freebsd_pcm.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/freebsd_pcm.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/macos_coreaudio.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/macos_coreaudio.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/linux_pulse.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/linux_pulse.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/linux_jack.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/linux_jack.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/linux_pipewire.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/linux_pipewire.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/linux_alsa.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/linux_alsa.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }
    if root
        .join("src/engine/audio/backends/windows_wasapi.rs")
        .exists()
    {
        failures.push(
            "src/engine/audio/backends/windows_wasapi.rs should live in deadsync-audio-backend-native"
                .to_string(),
        );
    }

    let engine_audio = root.join("src/engine/audio/mod.rs");
    if let Ok(text) = read_source(&engine_audio) {
        for token in [
            "struct SpscRingI16",
            "struct SpscRingMusicSeg",
            "pub enum OutputTelemetryBackend",
            "pub enum OutputTelemetryClock",
            "pub enum OutputTimingQuality",
            "pub enum StutterDiagAudioEventKind",
            "pub struct StutterDiagAudioEvent",
            "struct AudioDiagEventSlot",
            "struct AudioTelemetryState",
            "AUDIO_STUTTER_DIAG_EVENT_COUNT",
            "static AUDIO_STUTTER_DIAG_",
            "static OUTPUT_TIMING_",
            "fn record_stutter_diag_event",
            "fn stutter_diag_callback_gap_threshold_ns",
            "pub struct Cut",
            "pub struct MusicStreamClockSnapshot",
            "enum CallbackClockSource",
            "struct CallbackClockWindow",
            "static MUSIC_TOTAL_FRAMES",
            "static MUSIC_TRACK_START_FRAME",
            "static MUSIC_TRACK_HAS_STARTED",
            "static MUSIC_TRACK_ACTIVE",
            "static MUSIC_CLOCK_",
            "static MUSIC_TRACK_ID",
            "static MUSIC_TARGET_GAIN_BITS",
            "static MUSIC_GAIN_SNAP_GEN",
            "static MUSIC_MAP_GEN",
            "static CALLBACK_CLOCK_",
            "static LAST_CALLBACK_",
            "static PREV_CALLBACK_",
            "static AUDIO_TIMING_DIAG_LAST_",
            "fn seed_music_stream_clock",
            "fn clear_music_stream_clock_seed",
            "fn seeded_music_position",
            "fn reset_music_stream_clock_state",
            "fn bump_music_map_generation",
            "fn music_map_generation",
            "fn stream_position_frames_from_callback",
            "fn stream_position_frames_from_anchor_pair",
            "fn begin_callback_clock_write",
            "fn end_callback_clock_write",
            "enum SfxLane",
            "struct QueuedSfx",
            "struct ActiveSfx",
            "type ActiveSfx",
            "static SCREEN_SFX_STOP_GEN",
            "static ASSIST_SFX_GEN",
            "fn sfx_stop_generation",
            "fn sfx_is_stale",
            "fn bump_screen_sfx_generation",
            "fn bump_assist_sfx_generation",
            "fn push_queued_sfx",
            "fn mix_active_sfx",
            "pub struct InitConfig",
            "pub struct AudioMixLevels",
            "static AUDIO_MIX_LEVELS_PACKED",
            "fn set_audio_mix_levels",
            "fn audio_mix_levels",
            "fn audio_mix_level_gains",
            "fn mix_level_gains",
            "const fn pack_audio_mix_levels",
            "const fn unpack_audio_mix_levels",
            "pub enum AudioOutputMode",
            "pub enum LinuxAudioBackend",
            "pub struct OutputDeviceInfo",
            "struct OutputBackendReady",
            "pub struct OutputTimingSnapshot",
            "const fn output_mode_bits",
            "const fn output_mode_from_bits",
            "enum ScheduledOnset",
            "fn scheduled_onset_decision",
            "MAX_SCHEDULE_AHEAD_FRAMES",
            "fn f32_to_i16",
            "fn i16_to_f32",
            "struct PlaybackPosMap",
            "impl PlaybackPosMap",
            "MUSIC_POS_MAP_BACKLOG_FRAMES",
            "static QUEUED_MUSIC_MAP_SEGS",
            "static PLAYED_MUSIC_MAP_SEGS",
            "static PLAYBACK_POS_MAP",
            "VecDeque<MusicMapSeg>",
            "fn audio_render_maps",
            "fn clear_music_pos_map",
            "fn lookup_music_position",
            "fn music_nanos_from_seconds",
            "fn normalized_music_rate",
            "fn fallback_music_position",
            "fn music_clock_seed_enabled",
            "NANOS_PER_SECOND",
            "std::cell::UnsafeCell",
            "struct RenderState",
            "impl RenderState",
            "pub struct AudioRenderMaps",
            "pub struct AudioRenderCallbackResult",
            "const MUSIC_GAIN_RAMP_FRAMES",
            "fn commit_played_music_map",
            "fn render_i16_host_nanos",
            "fn render_f32_host_nanos",
            "fn render_i16_qpc",
            "fn render_f32_qpc",
            "fn report_audio_render_callback",
            "fn publish_output_timing(",
            "fn publish_output_timing_quality",
            "fn note_output_underrun",
            "fn note_output_clock_fallback",
            "fn note_output_timing_sanity_failure",
            "struct WasapiBackendHint",
            "struct AlsaBackendHint",
            "struct JackBackendHint",
            "struct PipeWireBackendHint",
            "struct PulseBackendHint",
            "struct CoreAudioBackendHint",
            "struct FreeBsdPcmBackendHint",
            "enum OutputBackend",
            "struct AudioThreadLaunch",
            "struct NativeBackendLaunch",
            "struct OutputDeviceProbe",
            "fn build_audio_launch",
            "fn linux_default_output_device",
            "fn start_linux_alsa_backend",
            "fn start_linux_jack_backend",
            "fn start_linux_pipewire_backend",
            "fn start_linux_pulse_backend",
            "fn start_freebsd_pcm_backend",
            "fn start_macos_coreaudio_backend",
            "fn start_output_backend",
            "WasapiAccessMode",
            "static ASSIST_TICK_SFX",
            "const ASSIST_TICK_SFX_PATH",
            "HashMap<String, Arc<[i16]>>",
            "fn play_cached_sfx_on_lane",
            "fn cache_assist_tick",
            "load_and_resample_sfx",
            "enum AudioCommand",
            "MusicDecodeContext",
            "Option<MusicStream",
            "spawn_music_decoder_thread",
            "ring_new",
            "ring_clear",
            "activate_music_track",
            "stop_music_track",
            "AtomicU32",
            "Ordering",
            "pub(crate) use deadsync_audio::ring",
            "fn callback_nanos_at",
            "fn current_callback_clock_nanos",
            "fn load_callback_clock_snapshot_now",
            "fn stream_position_frames_from_window",
            "fn music_stream_clock_snapshot_at_nanos",
            "deadlib_platform::host_time::instant_nanos",
            "current_qpc_nanos",
            "fallback_stream_position_frames",
            "stream_position_frames_from_window as audio_stream_position_frames_from_window",
            "backends::windows_wasapi",
            "backends::freebsd_pcm",
            "backends::macos_coreaudio",
            "backends::linux_pulse",
            "backends::linux_jack",
            "backends::linux_pipewire",
            "backends::linux_alsa",
            "mod backends;",
            "windows_wasapi::prepare",
            "windows_wasapi::start",
            "fn start_wasapi_backend",
        ] {
            let count = count_token_refs(&text, token);
            if count != 0 {
                failures.push(format!(
                    "{} still defines realtime ring token {token} {count} times",
                    rel_path(&root, &engine_audio)
                ));
            }
        }
    }

    let backend_dir = root.join("src/engine/audio/backends");
    if backend_dir.join("mod.rs").exists() {
        failures.push(
            "src/engine/audio/backends/mod.rs should be deleted after native backend extraction"
                .to_string(),
        );
    }
    if backend_dir.exists() {
        for file in rust_files(&backend_dir) {
            let rel = rel_path(&root, &file);
            if rel.ends_with("telemetry.rs") {
                continue;
            }
            let text = read_source(&file).expect("backend source file should be readable");
            for token in [
                "super::super",
                "crate::engine::audio::internal",
                "super::telemetry",
            ] {
                if text.contains(token) {
                    failures.push(format!(
                        "{rel} should import backend contracts directly instead of {token}"
                    ));
                }
            }
        }
    }

    let config_audio = root.join("src/config/audio.rs");
    if let Ok(text) = read_source(&config_audio) {
        if !text.contains(
            "pub use deadsync_audio::{AudioMixLevels, AudioOutputMode, LinuxAudioBackend};",
        ) {
            failures.push(format!(
                "{} should re-export audio mix/config contracts from deadsync-audio",
                rel_path(&root, &config_audio)
            ));
        }
        for token in [
            "pub enum AudioOutputMode",
            "pub enum LinuxAudioBackend",
            "pub struct AudioMixLevels",
            "fn pack_audio_mix_levels",
            "fn unpack_audio_mix_levels",
            "pub(crate) use deadsync_audio::{pack_audio_mix_levels, unpack_audio_mix_levels};",
        ] {
            if text.contains(token) {
                failures.push(format!(
                    "{} still defines audio contract token {token}",
                    rel_path(&root, &config_audio)
                ));
            }
        }
    }

    let config_runtime = root.join("src/config/runtime.rs");
    if let Ok(text) = read_source(&config_runtime) {
        for required in [
            "deadsync_audio::set_audio_mix_levels",
            "deadsync_audio::audio_mix_levels",
        ] {
            if !text.contains(required) {
                failures.push(format!(
                    "{} should delegate live audio mix-level state through {required}",
                    rel_path(&root, &config_runtime)
                ));
            }
        }
        for token in [
            "AUDIO_MIX_LEVELS_PACKED",
            "pack_audio_mix_levels",
            "unpack_audio_mix_levels",
        ] {
            if text.contains(token) {
                failures.push(format!(
                    "{} still owns audio mix-level state token {token}",
                    rel_path(&root, &config_runtime)
                ));
            }
        }
    }

    let audio_src = root.join("crates/deadlib-audio-core/src");
    if audio_src.exists() {
        for file in rust_files(&audio_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in AUDIO_CORE_FORBIDDEN_TOKENS {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden audio-core token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "audio core primitives and native backends should live in dedicated deadlib crates:\n{}",
        failures.join("\n")
    );
}

#[test]
fn config_shares_sync_preferences_without_chart_loading() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let config = root.join("crates/deadsync-config");
    let manifest = read_source(config.join("Cargo.toml")).expect("config manifest");
    assert!(!manifest.contains("deadsync-chart"));
    for file in production_rust_files(&config.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_chart"),
            "{} depends on chart data",
            file.display(),
        );
    }
}

#[test]
fn config_can_read_audio_preferences_without_output_backends() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let config = root.join("crates/deadsync-config");
    let manifest = read_source(config.join("Cargo.toml")).expect("config manifest");
    assert!(
        !manifest.contains("\"../deadlib-audio\"") && !manifest.contains("deadlib-audio-backend-"),
        "config depends on the native audio runtime"
    );
    for file in production_rust_files(&config.join("src")) {
        assert_eq!(
            count_token_refs(&production_source(&file), "deadlib_audio"),
            0,
            "{} imports the native audio runtime",
            file.display()
        );
    }
}

#[test]
fn config_keeps_audio_stream_side_effects_in_the_host() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let config = root.join("crates/deadsync-config");
    let manifest = read_source(config.join("Cargo.toml")).expect("config manifest should be readable");
    assert!(!manifest.contains("deadsync-audio-stream"));
    for file in production_rust_files(&config.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_audio_stream"),
            "{} references the audio stream runtime",
            file.display()
        );
    }

    let startup = read_source(root.join("src/main.rs")).expect("startup source should be readable");
    let (before_audio, _) = startup
        .split_once("deadsync_audio_stream::init(")
        .expect("audio startup should live in the executable");
    for preference in [
        "set_audio_mix_levels(config_effects.audio_mix_levels)",
        "set_replaygain_enabled(config_effects.replaygain_enabled)",
        "set_preserve_pitch_enabled(config_effects.preserve_pitch_enabled)",
    ] {
        assert!(
            before_audio.contains(preference),
            "startup is missing {preference}"
        );
    }
}

#[test]
fn playback_supplies_track_identity_to_the_hosts_gain_lookup() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let stream = root.join("crates/deadsync-audio-stream");
    let manifest = read_source(stream.join("Cargo.toml")).expect("audio stream manifest");
    assert!(!manifest.contains("deadsync-audio-replaygain"));
    for file in production_rust_files(&stream.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_audio_replaygain"),
            "{} imports the ReplayGain analyzer",
            file.display(),
        );
    }
}

#[test]
fn audio_resampler_has_no_production_dependencies() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates");
    let native =
        read_source(root.join("deadlib-audio-resample/Cargo.toml")).expect("resampler manifest");
    for header in native
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('['))
    {
        assert!(
            !header.contains("dependencies") || header.contains("dev-dependencies"),
            "resampler has a production dependency section: {header}"
        );
    }
    for name in ["deadlib-audio", "deadlib-audio-decode"] {
        let package = root.join(name);
        let manifest = read_source(package.join("Cargo.toml")).expect("audio manifest");
        assert!(!manifest.contains("rubato"), "{name} still depends on Rubato");
        for file in production_rust_files(&package.join("src")) {
            assert!(
                !production_source(&file).contains("rubato::"),
                "{} uses Rubato",
                file.display()
            );
        }
    }
}

#[test]
fn audio_machinery_is_engine_owned_and_playback_policy_is_game_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for relative in [
        "crates/deadlib-audio-decode/src/lib.rs",
        "crates/deadlib-audio-decode/src/resample.rs",
        "crates/deadlib-audio-resample/src/lib.rs",
        "crates/deadlib-audio/src/stream.rs",
        "crates/deadlib-audio/src/stream/runtime.rs",
        "crates/deadlib-audio/src/stream/processing.rs",
        "crates/deadlib-audio/src/stream/stretch.rs",
    ] {
        assert!(root.join(relative).is_file(), "missing {relative}");
    }
    for relative in [
        "crates/deadsync-audio-decode",
        "crates/deadlib-audio-decode/src/folder.rs",
        "crates/deadsync-audio-stream/src/stream_runtime.rs",
        "crates/deadsync-audio-stream/src/processing.rs",
        "crates/deadsync-audio-stream/src/stretch.rs",
    ] {
        assert!(
            !root.join(relative).exists(),
            "retired audio machinery: {relative}"
        );
    }

    for name in [
        "deadlib-audio",
        "deadlib-audio-decode",
        "deadlib-audio-resample",
    ] {
        let manifest = read_source(root.join("crates").join(name).join("Cargo.toml"))
            .expect("engine audio manifest should be readable");
        assert!(
            !manifest.contains("deadsync-"),
            "{name} depends on game code"
        );
        for file in production_rust_files(&root.join("crates").join(name).join("src")) {
            let source = production_source(&file);
            for token in [
                "deadsync_",
                "replaygain::",
                "REPLAYGAIN_ENABLED",
                "EFFECT_BUS",
                "SCREEN_BUS",
                "ASSIST_TICK_BUS",
                "custom_sounds_enabled",
                "OGG_LISTINGS",
            ] {
                assert!(
                    !source.contains(token),
                    "{} owns policy {token}",
                    file.display()
                );
            }
        }
    }
    let decode = root.join("crates/deadlib-audio-decode");
    let manifest = read_source(decode.join("Cargo.toml")).expect("codec manifest");
    assert!(!manifest.contains("deadlib-platform") && !manifest.contains("winit"));
    for file in rust_files(&decode.join("src")) {
        let source = read_source(&file).expect("codec source should be readable");
        for token in AUDIO_DECODE_FORBIDDEN_TOKENS {
            assert!(
                !source.contains(token),
                "{} references {token}",
                file.display()
            );
        }
    }

    let manager = read_source(root.join("crates/deadlib-audio/src/stream/runtime.rs"))
        .expect("stream manager should be readable");
    assert!(manager.contains("let (command_sender, command_receiver) = channel()"));
    assert!(manager.contains("while let Ok(command) = command_receiver.recv()"));
    assert!(manager.contains("old.thread.join()"));
    let shutdown = manager
        .rsplit_once("// Stop and join the render callback")
        .unwrap()
        .1;
    assert!(
        shutdown.find("drop(_session)").expect("output must stop")
            < shutdown
                .find("drop(music_runtime)")
                .expect("decoder must stop")
    );

    let stream = root.join("crates/deadsync-audio-stream");
    let manifest = read_source(stream.join("Cargo.toml")).expect("audio stream manifest");
    assert!(!manifest.contains("deadlib-platform"));
    let game = stream.join("src");
    let clock = production_source(&game.join("clock.rs"));
    assert!(clock.contains("use deadlib_audio::callback_clock_snapshot_now;"));
    assert!(!clock.contains("deadlib_platform::"));
    for file in production_rust_files(&game) {
        let source = production_source(&file);
        for token in AUDIO_STREAM_FORBIDDEN_TOKENS.iter().copied().chain([
            "rubato::",
            "deadlib_audio_resample::",
            "SolaStretcher",
            "thread::spawn",
            "command_receiver.recv()",
            "fn music_decoder_thread_loop",
            "fn push_music_block",
        ]) {
            assert!(
                !source.contains(token),
                "{} owns machinery {token}",
                file.display()
            );
        }
    }
    let runtime =
        read_source(game.join("runtime.rs")).expect("game audio should be readable");
    assert!(runtime.contains("stream::start(output_plan)?"));
    assert!(runtime.contains("lookup(&path, track_id)"));
    assert!(runtime.contains("set_music_replaygain_if_matches"));
    assert!(runtime.contains("stop_assist_tick_bus()"));
    let mix = read_source(game.join("mix.rs")).expect("bus policy should be readable");
    for bus in ["EFFECT_BUS", "SCREEN_BUS", "ASSIST_TICK_BUS"] {
        assert!(mix.contains(bus), "missing game bus {bus}");
    }
    let folder = read_source(root.join("crates/deadsync-assets/src/audio_folder.rs"))
        .expect("game audio folder selection should be readable");
    for policy in [
        "fn is_ogg",
        "fn is_skipped_stem",
        "fn pick_indexed_in",
        "fn pick_random_in",
    ] {
        assert!(
            folder.contains(policy),
            "missing sound-folder policy {policy}"
        );
    }
    assert!(!folder.contains("audio_decode"));
    assert!(!folder.contains("MusicPathResult"));
}

#[test]
fn audio_analysis_and_replaygain_persistence_have_separate_owners() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let analysis = root.join("crates/deadlib-audio-analysis");
    let replaygain = root.join("crates/deadsync-audio-replaygain");
    let mut failures = Vec::new();

    for file in [
        analysis.join("src/lib.rs"),
        replaygain.join("Cargo.toml"),
        replaygain.join("src/lib.rs"),
        replaygain.join("src/cache.rs"),
    ] {
        if !file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &file)));
        }
    }

    let manifest = read_source(analysis.join("Cargo.toml")).expect("audio analysis manifest");
    assert!(!manifest.contains("deadsync-"));
    assert!(!manifest.contains("deadlib-bincode"));
    assert!(!analysis.join("src/cache.rs").exists());
    let cache = production_source(&replaygain.join("src/cache.rs"));
    assert!(cache.contains("const CACHE_MAGIC"));
    assert!(cache.contains("fn decode_replaygain_cache"));

    let engine_replaygain = root.join("src/engine/audio/replaygain.rs");
    if engine_replaygain.exists() {
        failures.push(format!(
            "{} still exists; ReplayGain worker runtime should live in deadsync-audio-replaygain",
            rel_path(&root, &engine_replaygain)
        ));
    }

    let replaygain_runtime = replaygain.join("src/lib.rs");
    if let Ok(text) = read_source(&replaygain_runtime) {
        assert!(text.contains("mod cache;"));
        for token in [
            "struct PersistedEntry",
            "struct PersistedCacheV1",
            "fn encode_cache_file",
            "fn decode_cache_file",
            "fn path_hash",
            "CACHE_MAGIC",
            "CACHE_VERSION",
            "use bincode",
            "XxHash64",
            "fn source_mtime_unix_nanos",
            "ReplayGainCacheEntry::new",
            "create_dir_all",
            "write_all",
            "with_extension(\"bin.tmp\")",
        ] {
            let count = count_token_refs(&text, token);
            if count != 0 {
                failures.push(format!(
                    "{} still defines ReplayGain cache token {token} {count} times",
                    rel_path(&root, &replaygain_runtime)
                ));
            }
        }
    }

    let analysis_src = analysis.join("src");
    if analysis_src.exists() {
        for file in rust_files(&analysis_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in AUDIO_ANALYSIS_FORBIDDEN_TOKENS {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden audio-analysis token {token} {count} times"
                    ));
                }
            }
        }
    }

    let replaygain_src = replaygain.join("src");
    if replaygain_src.exists() {
        for file in rust_files(&replaygain_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::assets",
                "crate::config",
                "crate::game",
                "crate::screens",
                "deadlib_platform",
                "deadlib_present",
                "deadlib_render",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden audio-replaygain token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "audio analysis and ReplayGain persistence should use their own crates:\n{}",
        failures.join("\n")
    );
}

#[test]
fn hid_clients_share_the_dependency_free_native_transport() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("name = \"hidapi\""));
    assert!(!lock.contains("name = \"hidparser\""));
    let hid = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-hid\""))
        .expect("deadlib-hid package");
    assert!(!hid.contains("dependencies ="));
    for client in [
        "deadsync-input-fsr",
        "deadsync-lights",
        "deadsync-reflex",
        "deadsync-smx",
    ] {
        let manifest = read_source(root.join("crates").join(client).join("Cargo.toml")).unwrap();
        assert!(manifest.contains("deadlib-hid"), "{client}");
    }
}

#[test]
fn websocket_codec_has_no_dependencies() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("name = \"tungstenite\""));
    let ws = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-websocket\""))
        .expect("native WebSocket package");
    assert!(!ws.contains("dependencies ="));
    let net = read_source(root.join("crates/deadlib-net/Cargo.toml")).unwrap();
    assert!(net.contains("deadlib-websocket"));
}

#[test]
fn smx_controller_uses_only_workspace_dependencies() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("name = \"rustmaniax-sdk\""));
    assert!(!root.join("crates/deadsync-smx/sdk/Cargo.toml").exists());
    let smx = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadsync-smx\""))
        .expect("deadsync-smx package");
    for line in smx.lines().filter_map(|line| line.trim().strip_prefix('"')) {
        assert!(
            line.starts_with("deadlib-") || line.starts_with("deadsync-"),
            "unexpected SMX dependency {line}"
        );
    }
}

#[test]
fn teejusb_uses_dependency_free_native_serial_transport() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let serial = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-serial\""))
        .expect("deadlib-serial package");
    assert!(!serial.contains("dependencies ="));
    let fsr = read_source(root.join("crates/deadsync-input-fsr/Cargo.toml")).unwrap();
    assert!(fsr.contains("deadlib-serial"));
    assert!(!fsr.contains("serialport"));
}

#[test]
fn desktop_bus_clients_use_the_system_library_directly() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for package in ["dbus", "libdbus-sys"] {
        let name = format!("name = \"{package}\"");
        assert!(!lock.lines().any(|line| line == name));
    }
}

#[test]
fn ble_transport_stays_separate_from_heart_rate_policy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ble = root.join("crates/deadlib-ble");
    let heart_rate = root.join("crates/deadsync-heart-rate");
    let manifest = read_source(ble.join("Cargo.toml")).expect("BLE manifest");
    assert!(!manifest.contains("dependencies]"));
    assert!(!manifest.contains("deadsync-"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let package = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"deadlib-ble\""))
        .expect("BLE package");
    assert!(!package.contains("dependencies ="));
    let facade = production_source(&ble.join("src/lib.rs"));
    assert!(facade.contains("not(target_vendor = \"win7\")"));
    assert!(facade.contains("unsupported.rs"));

    let backend = production_source(&ble.join("src/platform.rs"));
    for native in ["windows", "linux", "macos"] {
        assert!(backend.contains(&format!("platform/{native}.rs")));
        assert!(ble.join(format!("src/platform/{native}.rs")).is_file());
    }
    assert!(backend.contains("Event::Notification"));
    for token in ["PlayerReading", "parse_heart_rate_measurement", "HEART_RATE_SERVICE"] {
        assert!(!backend.contains(token), "BLE backend owns heart-rate policy {token}");
    }

    let manifest = read_source(heart_rate.join("Cargo.toml")).expect("heart-rate manifest");
    assert!(manifest.contains("deadlib-ble"));
    for token in ["btleplug", "tokio", "futures-util"] {
        assert!(!manifest.contains(token), "heart-rate crate depends on BLE backend {token}");
    }
    let runtime = production_source(&heart_rate.join("src/runtime.rs"));
    assert!(runtime.contains("Monitor::start(SUBSCRIPTION"));
    assert!(runtime.contains("parse_heart_rate_measurement(value)"));
    assert!(runtime.contains("static PLAYER_READINGS: [AtomicU32; 2]"));
}

#[test]
fn physical_input_types_and_native_backends_stay_below_game_interpretation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let raw = read_source(root.join("crates/deadlib-platform/src/input.rs"))
        .expect("physical input contract should be readable");
    let game = read_source(root.join("crates/deadsync-input/src/lib.rs"))
        .expect("game input should be readable");
    for definition in [
        "struct RawKeyboardEvent",
        "enum PadEvent",
        "struct PadId",
        "struct PadCode",
        "enum PadDir",
    ] {
        assert!(raw.contains(definition), "platform must own {definition}");
        assert!(
            !game.contains(definition),
            "game still defines {definition}"
        );
    }
    for token in [
        "deadsync_",
        "VirtualAction",
        "SongTimeNs",
        "GamepadCodeBinding",
        "parse_pad_dir",
    ] {
        assert!(
            !raw.contains(token),
            "physical input knows game interpretation: {token}"
        );
    }
    assert!(game.contains("pub enum VirtualAction"));
    assert!(game.contains("event_music_time_ns: SongTimeNs"));
    assert!(game.contains("pub fn parse_pad_dir"));
    let native = root.join("crates/deadlib-input-native");
    assert!(!root.join("crates/deadsync-input-native").exists());
    for file in production_rust_files(&native.join("src")) {
        let source = production_source(&file);
        for token in [
            "deadsync_input",
            "deadsync_config",
            "PadOrderRawInput",
            "PadOrderWGI",
            "serialize_uuid_list",
            "uuid_from_hex",
            "from_ini",
            "ini_lines",
            "StepManiaX",
            "native_smx",
            "Reflex",
        ] {
            assert!(
                !source.contains(token),
                "{} contains game input policy {token}",
                file.display()
            );
        }
    }
    let manifest = read_source(native.join("Cargo.toml")).expect("native manifest");
    assert!(!manifest.contains("deadsync-"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("name = \"windows\""));
    assert!(manifest.contains("deadlib-platform"));
    let config = read_source(root.join("crates/deadsync-config/src/pad_order.rs"))
        .expect("pad-order persistence should be readable");
    for policy in [
        "PadOrderRawInput",
        "PadOrderWGI",
        "serialize_uuid_list",
        "uuid_from_hex",
        "set_pad_order",
    ] {
        assert!(
            config.contains(policy),
            "config must own pad-order policy {policy}"
        );
    }
    assert!(!config.contains("struct PadIndexUpdate"));
    assert!(!config.contains("load_pad_order_entries"));
    assert!(!config.contains("struct PadOrderAssignment"));
    let mapping = read_source(root.join("crates/deadsync-input/src/keymap.rs"))
        .expect("game mapping should be readable");
    assert!(mapping.contains("deadlib_platform::input::"));
    let backend = read_source(native.join("src/launch.rs")).expect("native launch");
    assert!(backend.contains("deadlib_platform::input::{PadEvent, RawKeyboardEvent}"));
}

#[test]
fn application_config_is_independent_of_presentation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let config = root.join("crates/deadsync-config");
    let manifest = read_source(config.join("Cargo.toml")).expect("config manifest");
    assert!(
        !manifest.contains("deadlib-present"),
        "application config must use shared render types without the presentation crate"
    );
    for file in production_rust_files(&config.join("src")) {
        assert!(
            !production_source(&file).contains("deadlib_present"),
            "{} imports presentation code",
            file.display(),
        );
    }
}

#[test]
fn profiles_do_not_depend_on_application_config_or_input() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let profile = root.join("crates/deadsync-profile");
    let manifest = read_source(profile.join("Cargo.toml")).expect("profile manifest");
    assert!(
        !manifest.contains("deadsync-config"),
        "the profile crate must receive machine settings from its caller"
    );
    assert!(!manifest.contains("deadsync-input"));
    for file in production_rust_files(&profile.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_config"),
            "{} imports application config",
            file.display(),
        );
        assert!(
            !production_source(&file).contains("deadsync_input"),
            "{} imports the input runtime",
            file.display(),
        );
    }
}

#[test]
fn controller_preferences_do_not_depend_on_native_drivers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in ["deadlib-platform", "deadsync-config", "deadsync-profile"] {
        let crate_dir = root.join("crates").join(name);
        let manifest = read_source(crate_dir.join("Cargo.toml")).expect("crate manifest");
        assert!(
            !manifest.contains("deadlib-input-native"),
            "{name} depends on native input drivers"
        );
        for file in production_rust_files(&crate_dir.join("src")) {
            assert!(
                !production_source(&file).contains("deadlib_input_native"),
                "{} imports native input drivers",
                file.display()
            );
        }
    }
}

#[test]
fn dedicated_controller_providers_stay_in_the_game() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let platform = read_source(root.join("crates/deadlib-platform/src/input.rs"))
        .expect("physical input types");
    for token in ["StepManiaX", "Smx", "Reflex"] {
        assert!(!platform.contains(token), "engine controller identity: {token}");
    }
    let providers = read_source(root.join("crates/deadsync-input/src/devices.rs"))
        .expect("game controller providers");
    assert!(providers.contains("GpSystemEvent<GamepadBackend>"));
    let reflex = root.join("crates/deadsync-reflex/src");
    let reflex_lib = production_source(&reflex.join("lib.rs"));
    assert!(reflex_lib.contains("Fn(GpSystemEvent<()>)"));
    for file in production_rust_files(&reflex) {
        let source = production_source(&file);
        assert!(!source.contains("GamepadBackend"));
        assert!(!source.contains("GamepadSystemEvent"));
        assert!(!source.contains("install_default_bindings"));
    }
    let defaults = production_source(&root.join("crates/deadsync-input/src/bindings/reflex.rs"));
    assert!(defaults.contains("pub fn install_reflex_default_bindings("));
    let reflex_runtime = production_source(&root.join("crates/deadsync-shell/src/app/reflex_runtime.rs"));
    assert!(reflex_runtime.contains("install_reflex_default_bindings(player, &mut keymap)"));
    let smx = read_source(root.join("crates/deadsync-smx/src/lib.rs")).expect("StepManiaX driver");
    assert!(smx.contains("GpSystemEvent<()>"));
    let launch = read_source(root.join("crates/deadsync-shell/src/input_backend.rs"))
        .expect("shell input composition");
    assert!(launch.contains("deadsync_smx::native_smx_owns_device("));
    assert!(launch.contains("map_backend(GamepadBackend::Native)"));
    assert!(launch.contains("map_backend(|()| GamepadBackend::Smx)"));
    assert!(launch.contains("map_backend(|()| GamepadBackend::Reflex)"));
}

#[test]
fn dedicated_controller_providers_are_independent_of_os_input_drivers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in ["deadsync-smx", "deadsync-reflex", "deadsync-input-fsr"] {
        let crate_dir = root.join("crates").join(name);
        let manifest = read_source(crate_dir.join("Cargo.toml")).expect("crate manifest");
        assert!(
            !manifest.contains("deadlib-input-native"),
            "{name} depends on the OS input backend crate"
        );
        for file in production_rust_files(&crate_dir.join("src")) {
            assert!(
                !production_source(&file).contains("deadlib_input_native"),
                "{} imports the OS input backend crate",
                file.display()
            );
        }
    }
}

#[test]
fn logical_input_imports_do_not_use_engine_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in LOGICAL_INPUT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for symbol in LOGICAL_INPUT_SYMBOLS {
                let count = count_engine_input_symbol_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} imports {symbol} from engine::input {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "logical input should be imported from deadsync_input:\n{}",
        failures.join("\n")
    );
}

#[test]
fn native_input_launch_imports_do_not_use_engine_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    let input_dir = root.join("src/engine/input");
    if input_dir.exists() {
        failures.push("src/engine/input still exists; import input crates directly".to_string());
    }

    let backend_dir = root.join("src/engine/input/backends");
    if backend_dir.exists() {
        failures.push(
            "src/engine/input/backends still exists; import deadlib_input_native directly"
                .to_string(),
        );
    }

    let engine_mod_path = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod_path) {
        let count = count_token_refs(&text, "pub mod input");
        if count != 0 {
            failures.push(format!(
                "{} declares engine::input {count} times; import input crates directly",
                rel_path(&root, &engine_mod_path)
            ));
        }
    }

    let input_mod_path = root.join("src/engine/input/mod.rs");
    if let Ok(text) = read_source(&input_mod_path) {
        for token in ["mod backends;", "BackendHost", "InputThreadPolicy"] {
            let count = count_token_refs(&text, token);
            if count != 0 {
                failures.push(format!(
                    "{} still references native input backend token {token} {count} times",
                    rel_path(&root, &input_mod_path)
                ));
            }
        }
        for symbol in NATIVE_INPUT_LAUNCH_SYMBOLS {
            let count = count_token_refs(&text, symbol);
            if count != 0 {
                failures.push(format!(
                    "{} still defines native input launch symbol {symbol} {count} times",
                    rel_path(&root, &input_mod_path)
                ));
            }
        }
    }

    for dir in NATIVE_INPUT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in ["use crate::engine::input;", "use deadsync::engine::input;"] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} imports native input facade token {token} {count} times"
                    ));
                }
            }
            for symbol in NATIVE_INPUT_LAUNCH_SYMBOLS {
                let count = count_engine_input_symbol_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} imports native input launch symbol {symbol} from engine::input {count} times"
                    ));
                }
            }
        }
    }

    for dir in INPUT_FSR_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in ["crate::engine::input", "deadsync::engine::input"] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references engine::input facade token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "native input launch should be imported from deadlib_input_native:\n{}",
        failures.join("\n")
    );
}

#[test]
fn fsr_monitor_lives_in_input_fsr_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in [
        root.join("crates/deadsync-input-fsr/Cargo.toml"),
        root.join("crates/deadsync-input-fsr/src/lib.rs"),
        root.join("crates/deadsync-input-fsr/src/fsrio.rs"),
        root.join("crates/deadsync-input-fsr/src/smx.rs"),
        root.join("crates/deadsync-input-fsr/src/snek.rs"),
    ] {
        if !file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &file)));
        }
    }

    let src = root.join("crates/deadsync-input-fsr/src");
    if src.exists() {
        for file in rust_files(&src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::app",
                "crate::assets",
                "crate::config",
                "crate::game",
                "crate::screens",
                "deadsync::engine",
                "deadsync::app",
                "deadsync::assets",
                "deadsync::config",
                "deadsync::game",
                "deadsync::screens",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden root token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "FSR hardware monitor should live in deadsync-input-fsr:\n{}",
        failures.join("\n")
    );
}

#[test]
fn lights_imports_do_not_use_engine_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in [
        root.join("crates/deadsync-lights/Cargo.toml"),
        root.join("crates/deadsync-lights/src/lib.rs"),
        root.join("crates/deadsync-lights/src/fusion.rs"),
        root.join("crates/deadsync-lights/src/gpb.rs"),
        root.join("crates/deadsync-lights/src/hid_blue_dot.rs"),
        root.join("crates/deadsync-lights/src/linux_leds.rs"),
        root.join("crates/deadsync-lights/src/litboard.rs"),
        root.join("crates/deadsync-lights/src/minimaid_hid.rs"),
        root.join("crates/deadsync-lights/src/pac_drive.rs"),
        root.join("crates/deadsync-lights/src/snek.rs"),
        root.join("crates/deadsync-lights/src/stac2.rs"),
    ] {
        if !file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &file)));
        }
    }

    if root.join("src/engine/lights").exists() {
        failures
            .push("src/engine/lights still exists; import deadsync_lights directly".to_string());
    }
    let engine_mod_path = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod_path) {
        let count = count_token_refs(&text, "pub mod lights");
        if count != 0 {
            failures.push(format!(
                "{} declares engine::lights {count} times; import deadsync_lights directly",
                rel_path(&root, &engine_mod_path)
            ));
        }
    }

    let lights_src = root.join("crates/deadsync-lights/src");
    if lights_src.exists() {
        for file in rust_files(&lights_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::app",
                "crate::assets",
                "crate::config",
                "crate::game",
                "crate::screens",
                "deadsync::engine",
                "deadsync::app",
                "deadsync::assets",
                "deadsync::config",
                "deadsync::game",
                "deadsync::screens",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden root token {token} {count} times"
                    ));
                }
            }
        }
    }

    for dir in LIGHTS_IMPORT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let count = count_engine_lights_facade_refs(&text);
            if count != 0 {
                failures.push(format!(
                    "{rel} references engine::lights facade {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "lights should be imported from deadsync_lights:\n{}",
        failures.join("\n")
    );
}

#[test]
fn smx_imports_do_not_use_engine_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in [
        root.join("crates/deadsync-smx/Cargo.toml"),
        root.join("crates/deadsync-smx/src/lib.rs"),
        root.join("crates/deadsync-smx/src/panels.rs"),
    ] {
        if !file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &file)));
        }
    }

    if root.join("src/engine/smx.rs").exists() {
        failures.push("src/engine/smx.rs still exists; import deadsync_smx directly".to_string());
    }
    if root.join("src/engine/smx_panels.rs").exists() {
        failures.push(
            "src/engine/smx_panels.rs still exists; import deadsync_smx::panels directly"
                .to_string(),
        );
    }

    let engine_mod_path = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod_path) {
        let count = count_token_refs(&text, "pub mod smx");
        if count != 0 {
            failures.push(format!(
                "{} declares engine::smx {count} times; import deadsync_smx directly",
                rel_path(&root, &engine_mod_path)
            ));
        }
        let panel_count = count_token_refs(&text, "pub mod smx_panels");
        if panel_count != 0 {
            failures.push(format!(
                "{} declares engine::smx_panels {panel_count} times; import deadsync_smx::panels directly",
                rel_path(&root, &engine_mod_path)
            ));
        }
    }

    let smx_src = root.join("crates/deadsync-smx/src");
    if smx_src.exists() {
        for file in rust_files(&smx_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::app",
                "crate::assets",
                "crate::config",
                "crate::game",
                "crate::screens",
                "deadsync::engine",
                "deadsync::app",
                "deadsync::assets",
                "deadsync::config",
                "deadsync::game",
                "deadsync::screens",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden root token {token} {count} times"
                    ));
                }
            }
        }
    }

    for dir in SMX_IMPORT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let count = count_engine_smx_facade_refs(&text);
            if count != 0 {
                failures.push(format!("{rel} references engine::smx facade {count} times"));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "StepManiaX manager should be imported from deadsync_smx:\n{}",
        failures.join("\n")
    );
}

#[test]
fn smx_driver_uses_platform_events_and_prepared_light_effects() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates/deadsync-smx");
    let manifest = read_source(root.join("Cargo.toml")).expect("SMX manifest");
    assert!(!manifest.contains("deadsync-rules"));
    assert!(!manifest.contains("deadsync-input"));
    for file in production_rust_files(&root.join("src")) {
        let source = production_source(&file);
        assert!(
            !source.contains("deadsync_rules::"),
            "{} imports gameplay judgments",
            file.display(),
        );
        assert!(
            !source.contains("deadsync_input::"),
            "{} imports logical input",
            file.display(),
        );
    }
}

#[test]
fn gameplay_presenters_receive_resolved_song_event_names() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let stepmania = root.join("crates/deadsync-theme-stepmania-395");
    let manifest = read_source(stepmania.join("Cargo.toml")).expect("StepMania 3.95 manifest");
    assert!(!manifest.split("[dev-dependencies]").next().unwrap().contains("deadsync-simfile"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell gameplay entry source");
    assert!(contains_rust(
        &shell,
        "event_name: deadsync_simfile::event_intro::song_event_name(",
    ));
    for file in [
        stepmania.join("src/gameplay.rs"),
        root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"),
    ] {
        assert!(
            !production_source(&file).contains("deadsync_simfile::event_intro"),
            "{} resolves the song event name",
            file.display(),
        );
    }
}

#[test]
fn song_lua_takes_media_probes_from_its_host() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let song_lua = root.join("crates/deadsync-song-lua");
    let manifest = read_source(song_lua.join("Cargo.toml")).expect("Song Lua manifest");
    let mut production = true;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            production = !line.contains("dev-dependencies");
        }
        if production
            && let Some((name, _)) = line.split_once('=')
        {
            assert!(!matches!(name.trim(), "deadlib-audio-decode" | "deadlib-video"));
        }
    }
    for file in production_rust_files(&song_lua.join("src")) {
        let source = production_source(&file);
        assert!(
            !source.contains("deadlib_audio_decode::") && !source.contains("deadlib_video::"),
            "{} probes media directly",
            file.display(),
        );
    }
    let assets = read_source(root.join("crates/deadsync-assets/Cargo.toml"))
        .expect("game asset manifest");
    assert!(!assets.contains("deadlib-audio-decode"));
    let host = production_source(&root.join("crates/deadsync-shell/src/gameplay_entry/song_lua.rs"));
    assert!(host.contains("sound_length_seconds: Some(song_lua_sound_length_seconds)"));
    assert!(host.contains("..media_probes"));
}

#[test]
fn asset_loading_takes_texture_operations_from_the_renderer() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in ["deadlib-assets", "deadsync-assets"] {
        let assets = root.join("crates").join(name);
        let manifest = read_source(assets.join("Cargo.toml")).expect("asset manifest");
        let mut production = true;
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                production = !line.contains("dev-dependencies");
            }
            if production
                && let Some((dependency, _)) = line.split_once('=')
            {
                let dependency = dependency.trim();
                assert!(
                    dependency != "deadlib-render" && !dependency.starts_with("deadlib-render-backend-"),
                    "{name} depends on a concrete renderer: {dependency}",
                );
            }
        }
        for file in production_rust_files(&assets.join("src")) {
            let source = production_source(&file);
            assert!(
                !source.contains("deadlib_render::") && !source.contains("deadlib_render_backend_"),
                "{} imports the concrete renderer",
                file.display(),
            );
        }
    }
}

#[test]
fn artwork_loaders_take_cache_options_from_the_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for file in ["media_cache.rs", "dynamic_media.rs"] {
        let assets = production_source(&root.join("crates/deadsync-assets/src").join(file));
        assert!(!assets.contains("deadsync_config::runtime"));
    }
    let shell = production_source(&root.join("crates/deadsync-shell/src/dynamic_media.rs"));
    assert!(contains_rust(&shell, "prepare_banner_video(job.key, job.path, job.looped, banner_cache_options())"));
    let reload = production_source(&root.join("crates/deadsync-shell/src/content_reload.rs"));
    assert!(reload.contains("enabled: config.banner_cache"));
    assert!(reload.contains("enabled: config.cdtitle_cache"));
}

#[test]
fn asset_loading_is_independent_of_video_playback() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let assets = root.join("crates/deadlib-assets");
    let manifest = read_source(assets.join("Cargo.toml")).expect("asset manifest");
    assert!(
        !manifest.contains("deadlib-video"),
        "the asset crate must receive decoded images from its caller"
    );
    for file in production_rust_files(&assets.join("src")) {
        assert!(
            !production_source(&file).contains("deadlib_video"),
            "{} imports the video runtime",
            file.display(),
        );
    }
}

#[test]
fn video_imports_do_not_use_engine_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let facade_path = root.join("src/engine/video");
    let mut failures = Vec::new();

    if facade_path.exists() {
        failures.push(format!(
            "{} still exists; import deadlib_video directly",
            rel_path(&root, &facade_path)
        ));
    }

    for dir in ENGINE_VIDEO_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let count = count_engine_video_facade_refs(&text);
            if count != 0 {
                failures.push(format!(
                    "{rel} references engine::video facade {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "video should be imported from deadlib_video:\n{}",
        failures.join("\n")
    );
}

#[test]
fn render_contract_imports_do_not_use_engine_gfx_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let draw_prep_path = root.join("src/engine/gfx/draw_prep.rs");
    let opengl_backend_path = root.join("src/engine/gfx/backends/opengl.rs");
    let software_backend_path = root.join("src/engine/gfx/backends/software.rs");
    let vulkan_backend_path = root.join("src/engine/gfx/backends/vulkan.rs");
    let wgpu_backend_path = root.join("src/engine/gfx/backends/wgpu_core.rs");
    let gfx_facade_path = root.join("src/engine/gfx/mod.rs");
    let mut failures = Vec::new();

    if draw_prep_path.exists() {
        failures.push(format!(
            "{} still exists; import deadlib_render::draw_prep directly",
            rel_path(&root, &draw_prep_path)
        ));
    }
    if opengl_backend_path.exists() {
        failures.push(format!(
            "{} still exists; use deadlib-render-backend-gl",
            rel_path(&root, &opengl_backend_path)
        ));
    }
    if software_backend_path.exists() {
        failures.push(format!(
            "{} still exists; use deadlib-render-backend-software",
            rel_path(&root, &software_backend_path)
        ));
    }
    if vulkan_backend_path.exists() {
        failures.push(format!(
            "{} still exists; use deadlib-render-backend-vulkan",
            rel_path(&root, &vulkan_backend_path)
        ));
    }
    if wgpu_backend_path.exists() {
        failures.push(format!(
            "{} still exists; the WGPU renderer was removed",
            rel_path(&root, &wgpu_backend_path)
        ));
    }
    if gfx_facade_path.exists() {
        failures.push(format!(
            "{} still exists; import deadlib_renderer directly",
            rel_path(&root, &gfx_facade_path)
        ));
    }

    let engine_mod_path = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod_path) {
        let count = count_token_refs(&text, "pub mod gfx");
        if count != 0 {
            failures.push(format!(
                "{} declares engine::gfx {count} times; import deadlib_renderer directly",
                rel_path(&root, &engine_mod_path)
            ));
        }
    }

    let renderer_src = root.join("crates/deadlib-renderer/src");
    if renderer_src.exists() {
        for file in rust_files(&renderer_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::assets",
                "crate::game",
                "crate::screens",
                "deadsync::engine",
                "deadsync::assets",
                "deadsync::game",
                "deadsync::screens",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden root token {token} {count} times"
                    ));
                }
            }
        }
    }

    for dir in RENDER_BACKEND_IMPORT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in RENDER_BACKEND_IMPORTS {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} imports concrete render backend {token} {count} times"
                    ));
                }
            }
        }
    }

    for dir in ENGINE_GFX_RENDER_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for symbol in ENGINE_GFX_RENDER_SYMBOLS {
                let count = count_engine_gfx_render_symbol_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references engine::gfx::{symbol} facade {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "render contract should be imported from deadlib_render:\n{}",
        failures.join("\n")
    );
}

#[test]
fn presentation_color_and_mesh_are_theme_neutral() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (dir, forbidden) in [
        (
            "crates/deadlib-present",
            &[
                "JudgmentColorRole",
                "JudgmentPalette",
                "DifficultyColorScheme",
                "SIMPLY_LOVE_RGBA",
                "JUDGMENT_RGBA",
                "ITG_DIFFICULTY_RGBA",
                "DDR_DIFFICULTY_RGBA",
                "menu_selected_rgba",
                "difficulty_display_name",
                "measure_nps",
                "DensityHistCache",
                "deadsync_theme",
                "deadsync-theme",
            ][..],
        ),
        (
            "crates/deadsync-config",
            &[
                "deadsync_theme_simply_love",
                "deadsync-theme-simply-love",
                "SIMPLY_LOVE_JUDGMENT_PALETTE",
            ][..],
        ),
    ] {
        let crate_dir = root.join(dir);
        let mut files = rust_files(&crate_dir.join("src"));
        files.push(crate_dir.join("Cargo.toml"));
        for file in files {
            let text = read_source(&file).expect("crate source should be readable");
            for token in forbidden {
                assert!(
                    !text.contains(token),
                    "{} contains theme policy {token}",
                    rel_path(&root, &file)
                );
            }
        }
    }
}

#[test]
fn present_model_lives_in_present_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in ENGINE_PRESENT_EXTRACTED_FILES {
        let path = root.join(file);
        if path.exists() {
            failures.push(format!(
                "{} still exists; use deadlib-present",
                rel_path(&root, &path)
            ));
        }
    }

    let engine_mod = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod) {
        let count = count_token_refs(&text, "pub mod space");
        if count != 0 {
            failures.push(format!(
                "{} declares engine::space {count} times; import deadlib_present::space directly",
                rel_path(&root, &engine_mod)
            ));
        }
        let present_count = count_token_refs(&text, "pub mod present");
        if present_count != 0 {
            failures.push(format!(
                "{} declares engine::present {present_count} times; import deadlib_present directly",
                rel_path(&root, &engine_mod)
            ));
        }
    }

    for dir in PRESENT_SPACE_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in ["crate::engine::space", "deadsync::engine::space"] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references engine::space facade token {token} {count} times"
                    ));
                }
            }
        }
    }

    let src_assets = root.join("src/assets");
    if src_assets.exists() {
        failures.push(format!(
            "{} still exists; root assets should be re-exported from deadsync-assets",
            rel_path(&root, &src_assets)
        ));
    }

    let assets_lib = root.join("crates/deadsync-assets/src/lib.rs");
    if let Ok(text) = read_source(&assets_lib) {
        for token in [
            "pub mod present_dsl",
            "pub fn load_initial_assets",
            "pub mod textures;",
        ] {
            if !text.contains(token) {
                failures.push(format!(
                    "{} should expose app asset facade token {token}",
                    rel_path(&root, &assets_lib)
                ));
            }
        }
    } else {
        failures.push(format!("{} is missing", rel_path(&root, &assets_lib)));
    }

    let deadlib_assets_lib = root.join("crates/deadlib-assets/src/lib.rs");
    if let Ok(text) = read_source(&deadlib_assets_lib)
        && (!text.contains("METADATA_TEXTURE_CONTEXT")
            || !text.contains("MetadataTextureContext")
            || !text.contains("pub use manager::AssetManager")
            || !text.contains("pub use present_dsl::SpriteBuilder"))
    {
        failures.push(format!(
            "{} should own reusable asset-backed presentation texture context exports",
            rel_path(&root, &deadlib_assets_lib)
        ));
    }

    let asset_dsl = root.join("crates/deadsync-assets/src/present_dsl.rs");
    if let Ok(text) = read_source(&asset_dsl) {
        for token in ["SpriteBuilder", "TextBuilder", "TextureKeyHandle"] {
            if !text.contains(token) {
                failures.push(format!(
                    "{} should re-export asset-backed act! DSL token {token}",
                    rel_path(&root, &asset_dsl)
                ));
            }
        }
    } else {
        failures.push(format!("{} is missing", rel_path(&root, &asset_dsl)));
    }

    let asset_textures = root.join("crates/deadsync-assets/src/textures.rs");
    if let Ok(text) = read_source(&asset_textures)
        && (!text.contains("GraphicTextureChoiceCache")
            || !text.contains("initial_texture_jobs")
            || !text.contains("load_texture_key"))
    {
        failures.push(format!(
            "{} should own app texture loading and choice discovery",
            rel_path(&root, &asset_textures)
        ));
    }

    for dir in [
        "crates/deadsync-shell/src/app",
        "src/config",
        "src/game",
        "crates/deadsync-theme-simply-love/src/screens",
        "tests",
    ] {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in [
                "crate::engine::present",
                "deadsync::engine::present",
                "crate::engine::present::compose",
                "deadsync::engine::present::compose",
                "crate::engine::present::dsl",
                "deadsync::engine::present::dsl",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references engine::present facade token {token} {count} times"
                    ));
                }
            }
        }
    }

    let present_crate = root.join("crates/deadlib-present/src/lib.rs");
    if !present_crate.exists() {
        failures.push(format!("{} is missing", rel_path(&root, &present_crate)));
    }

    let present_dsl = root.join("crates/deadlib-present/src/dsl.rs");
    if let Ok(text) = read_source(&present_dsl) {
        for macro_name in [
            "macro_rules! __ui_textalign_from_ident",
            "macro_rules! __ui_halign_from_ident",
            "macro_rules! __ui_valign_from_ident",
            "macro_rules! __dsl_apply",
            "macro_rules! __dsl_apply_one",
            "macro_rules! __act_from_builder",
        ] {
            if !text.contains(macro_name) {
                failures.push(format!(
                    "{} should own DSL alignment helper {macro_name}",
                    rel_path(&root, &present_dsl)
                ));
            }
        }
    }

    let present_src = root.join("crates/deadlib-present/src");
    if present_src.exists() {
        for file in rust_files(&present_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::assets",
                "crate::game",
                "crate::screens",
                "winit::",
                "wgpu::",
                "glow::",
                "use ash::",
                "ash::vk",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "presentation model should live in deadlib-present:\n{}",
        failures.join("\n")
    );
}

#[test]
fn version_utils_live_in_version_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    let version_crate = root.join("crates/deadsync-version/src/lib.rs");
    if !version_crate.exists() {
        failures.push(format!("{} is missing", rel_path(&root, &version_crate)));
    }

    let old_version = root.join("src/engine/version.rs");
    if old_version.exists() {
        failures.push(format!(
            "{} still exists; import deadsync_version directly",
            rel_path(&root, &old_version)
        ));
    }

    let engine_mod = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod)
        && count_token_refs(&text, "pub mod version") != 0
    {
        failures.push(format!(
            "{} declares engine::version; import deadsync_version directly",
            rel_path(&root, &engine_mod)
        ));
    }

    for dir in VERSION_IMPORT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in ["crate::engine::version", "deadsync::engine::version"] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references engine::version facade token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "version utilities should be imported from deadsync_version:\n{}",
        failures.join("\n")
    );
}

#[test]
fn application_updater_is_independent_of_noteskins() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let updater = root.join("crates/deadsync-updater");
    let manifest = read_source(updater.join("Cargo.toml")).expect("updater manifest");
    assert!(
        !manifest.contains("deadsync-noteskin"),
        "the application updater must remain independent of noteskin compilation"
    );
    for file in production_rust_files(&updater.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_noteskin"),
            "{} imports the noteskin runtime",
            file.display()
        );
    }
}

#[test]
fn updater_core_lives_in_updater_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    let updater_crate = root.join("crates/deadsync-updater/src/lib.rs");
    if !updater_crate.exists() {
        failures.push(format!("{} is missing", rel_path(&root, &updater_crate)));
    }

    for file_name in UPDATER_CORE_FILES {
        let crate_file = root.join("crates/deadsync-updater/src").join(file_name);
        if !crate_file.exists() {
            failures.push(format!("{} is missing", rel_path(&root, &crate_file)));
        }
        let root_file = root.join("src/engine/updater").join(file_name);
        if root_file.exists() {
            failures.push(format!(
                "{} still exists; import deadsync_updater directly",
                rel_path(&root, &root_file)
            ));
        }
    }

    let engine_updater = root.join("src/engine/updater/mod.rs");
    if let Ok(text) = read_source(&engine_updater) {
        for module in [
            "action",
            "state",
            "cli",
            "download",
            "apply_journal",
            "apply_unix",
            "apply_windows",
        ] {
            if text.contains(&format!("pub mod {module}")) {
                failures.push(format!(
                    "{} declares engine::updater::{module}; import deadsync_updater::{module} directly",
                    rel_path(&root, &engine_updater)
                ));
            }
        }
    }

    let engine_mod = root.join("src/engine/mod.rs");
    if let Ok(text) = read_source(&engine_mod)
        && count_token_refs(&text, "pub mod updater") != 0
    {
        failures.push(format!(
            "{} declares engine::updater; import deadsync_updater directly",
            rel_path(&root, &engine_mod)
        ));
    }

    for dir in ["src", "tests"] {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for token in UPDATER_CORE_TOKENS {
                for prefix in ["crate::engine::updater", "deadsync::engine::updater"] {
                    let full = format!("{prefix}::{token}");
                    let count = count_token_refs(&text, &full);
                    if count != 0 {
                        failures.push(format!(
                            "{rel} references engine updater core token {full} {count} times"
                        ));
                    }
                }
            }
        }
    }

    let updater_src = root.join("crates/deadsync-updater/src");
    if updater_src.exists() {
        for file in rust_files(&updater_src) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            for token in [
                "crate::engine",
                "crate::app",
                "crate::assets",
                "crate::config",
                "crate::game",
                "crate::screens",
                "deadsync::engine",
                "deadsync::app",
                "deadsync::assets",
                "deadsync::config",
                "deadsync::game",
                "deadsync::screens",
            ] {
                let count = count_token_refs(&text, token);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references forbidden root token {token} {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "updater core should live in deadsync-updater:\n{}",
        failures.join("\n")
    );
}

#[test]
fn platform_imports_do_not_use_engine_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for module in ENGINE_PLATFORM_FACADE_MODULES {
        let file_path = root.join("src").join("engine").join(format!("{module}.rs"));
        let dir_path = root.join("src").join("engine").join(module);
        if file_path.exists() {
            failures.push(format!(
                "{} still exists; import deadlib_platform::{module} directly",
                rel_path(&root, &file_path)
            ));
        }
        if dir_path.exists() {
            failures.push(format!(
                "{} still exists; import deadlib_platform::{module} directly",
                rel_path(&root, &dir_path)
            ));
        }
    }
    for module in CONFIG_PLATFORM_FACADE_MODULES {
        let file_path = root.join("src").join("config").join(format!("{module}.rs"));
        let dir_path = root.join("src").join("config").join(module);
        if file_path.exists() {
            failures.push(format!(
                "{} still exists; import deadlib_platform::{module} directly",
                rel_path(&root, &file_path)
            ));
        }
        if dir_path.exists() {
            failures.push(format!(
                "{} still exists; import deadlib_platform::{module} directly",
                rel_path(&root, &dir_path)
            ));
        }
    }

    for dir in ENGINE_PLATFORM_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let text = read_source(&file).expect("source file should be readable");
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            for module in ENGINE_PLATFORM_FACADE_MODULES {
                let count = count_engine_platform_facade_refs(&text, module);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references engine::{module} facade {count} times"
                    ));
                }
            }
            for module in CONFIG_PLATFORM_FACADE_MODULES {
                let count = count_config_platform_facade_refs(&text, module);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references config::{module} facade {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "platform helpers should be imported from deadlib_platform:\n{}",
        failures.join("\n")
    );
}

#[test]
fn rule_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for module in GAME_RULE_FACADE_MODULES {
        let path = root.join("src").join("game").join(format!("{module}.rs"));
        if path.exists() {
            failures.push(format!(
                "{} still exists; import deadsync_rules::{module} directly",
                rel_path(&root, &path)
            ));
        }
    }

    for dir in GAME_RULE_FACADE_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for module in GAME_RULE_FACADE_MODULES {
                let count = count_game_rule_facade_refs(&text, module);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references game::{module} facade {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "rules should be imported from deadsync_rules:\n{}",
        failures.join("\n")
    );
}

#[test]
fn profile_rule_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in GAME_RULE_FACADE_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in GAME_PROFILE_RULE_SYMBOLS {
                let count = count_game_profile_rule_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references {symbol} through game::profile {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "profile rule types should be imported from deadsync_rules:\n{}",
        failures.join("\n")
    );
}

#[test]
fn game_profile_data_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in rust_files(&root.join("src/game")) {
        scan_game_profile_data_file(&root, &file, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "game layer profile data should be imported from deadsync_profile:\n{}",
        failures.join("\n")
    );
}

#[test]
fn app_helper_profile_data_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in rust_files(&root.join("crates/deadsync-shell/src/app")) {
        scan_game_profile_data_file(&root, &file, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "app helper profile data should be imported from deadsync_profile:\n{}",
        failures.join("\n")
    );
}

#[test]
fn screen_profile_data_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for file in rust_files(&root.join("crates/deadsync-theme-simply-love/src/screens")) {
        scan_game_profile_data_file(&root, &file, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "screen profile data should be imported from deadsync_profile:\n{}",
        failures.join("\n")
    );
}

#[test]
fn chart_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    let facade_path = root.join("src/game/chart.rs");

    if facade_path.exists() {
        failures.push(format!(
            "{} still exists; import deadsync_chart directly",
            rel_path(&root, &facade_path)
        ));
    }

    for dir in GAME_CHART_FACADE_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            let count = count_game_chart_facade_refs(&text);
            if count != 0 {
                failures.push(format!("{rel} references game::chart facade {count} times"));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "chart data should be imported from deadsync_chart:\n{}",
        failures.join("\n")
    );
}

#[test]
fn parsing_notes_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    let facade_path = root.join("src/game/parsing/notes.rs");

    if facade_path.exists() {
        failures.push(format!(
            "{} still exists; import deadsync_chart::notes directly",
            rel_path(&root, &facade_path)
        ));
    }

    for dir in GAME_PARSING_NOTES_FACADE_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            let count = count_game_parsing_notes_facade_refs(&text);
            if count != 0 {
                failures.push(format!(
                    "{rel} references game::parsing::notes facade {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "parsed notes should come from deadsync_chart and parsing from deadsync_simfile:\n{}",
        failures.join("\n")
    );
}

#[test]
fn song_data_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in GAME_SONG_DATA_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in GAME_SONG_DATA_SYMBOLS {
                let count = count_game_song_data_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references {symbol} through game::song {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "song data should be imported from deadsync_chart while game::song owns only cache/sync helpers:\n{}",
        failures.join("\n")
    );
}

#[test]
fn score_data_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in GAME_SCORE_DATA_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in GAME_SCORE_DATA_SYMBOLS {
                let count = count_game_score_data_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references {symbol} through game::scores {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "score data should be imported from deadsync_score while game::scores owns cache and online services:\n{}",
        failures.join("\n")
    );
}

#[test]
fn gameplay_limits_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in GAMEPLAY_LIMIT_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in GAMEPLAY_LIMIT_SYMBOLS {
                let count = count_gameplay_limit_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references {symbol} through game::gameplay {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "gameplay player/column limits should be imported from deadsync_core::input:\n{}",
        failures.join("\n")
    );
}

#[test]
fn core_note_imports_do_not_use_rules_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    let rules_note_path = root.join("crates/deadsync-rules/src/note.rs");

    if rules_note_path.exists() {
        let text = read_source(&rules_note_path).expect("source file should be readable");
        if text.contains("pub use deadsync_core::note::NoteType") {
            failures.push(format!(
                "{} re-exports NoteType; import deadsync_core::note::NoteType directly",
                rel_path(&root, &rules_note_path)
            ));
        }
    }

    for dir in CORE_NOTE_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in CORE_NOTE_SYMBOLS {
                let count = count_core_note_rules_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references {symbol} through deadsync_rules::note {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "core note primitives should be imported from deadsync_core::note:\n{}",
        failures.join("\n")
    );
}

#[test]
fn arrowcloud_protocol_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in ARROWCLOUD_PROTOCOL_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in ARROWCLOUD_PROTOCOL_SYMBOLS {
                let count = count_arrowcloud_protocol_game_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references ArrowCloud protocol {symbol} through game::online {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "ArrowCloud protocol DTOs, clients, and URL helpers should be imported from deadsync_online::arrowcloud:\n{}",
        failures.join("\n")
    );
}

#[test]
fn groovestats_protocol_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in GROOVESTATS_PROTOCOL_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in GROOVESTATS_PROTOCOL_SYMBOLS {
                let count = count_groovestats_protocol_game_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references GrooveStats protocol {symbol} through game::online {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "GrooveStats protocol DTOs and URL helpers should be imported from deadsync_online::groovestats:\n{}",
        failures.join("\n")
    );
}

#[test]
fn lobby_data_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in LOBBY_DATA_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in LOBBY_DATA_SYMBOLS {
                let count = count_lobby_data_game_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references lobby protocol {symbol} through game::online {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "lobby protocol data and helpers should be imported from deadsync_online::lobbies:\n{}",
        failures.join("\n")
    );
}

#[test]
fn download_protocol_imports_do_not_use_game_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in DOWNLOAD_PROTOCOL_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            for symbol in DOWNLOAD_PROTOCOL_SYMBOLS {
                let count = count_download_protocol_game_facade_refs(&text, symbol);
                if count != 0 {
                    failures.push(format!(
                        "{rel} references download protocol {symbol} through game::online {count} times"
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "download protocol data and helpers should be imported from deadsync_online::downloads:\n{}",
        failures.join("\n")
    );
}

#[test]
fn simply_love_receives_version_strings_from_the_shell() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates/deadsync-theme-simply-love");
    let manifest = read_source(root.join("Cargo.toml")).expect("Simply Love manifest");
    assert!(!manifest.contains("deadsync-version"));
    for file in production_rust_files(&root.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_version::"),
            "{} reads the application version directly",
            file.display(),
        );
    }
}

#[test]
fn net_takes_application_identity_from_its_callers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let net = root.join("crates/deadlib-net");
    let manifest = read_source(net.join("Cargo.toml")).expect("net manifest");
    assert!(!manifest.contains("deadsync-"));
    for file in production_rust_files(&net.join("src")) {
        assert!(
            !production_source(&file).contains("deadsync_"),
            "{} references DeadSync code",
            file.display(),
        );
    }
}

#[test]
fn http_and_tls_use_only_workspace_code() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for package in [
        "ureq",
        "ureq-proto",
        "webpki-roots",
        "rustls",
        "rustls-webpki",
        "rustls-pki-types",
        "aws-lc-rs",
        "aws-lc-sys",
    ] {
        assert!(!lock.contains(&format!("name = \"{package}\"")), "{package}");
    }
    let net = read_source(root.join("crates/deadlib-net/Cargo.toml")).unwrap();
    let dependencies = net
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    for line in dependencies.lines() {
        if let Some((_, spec)) = line.split_once('=') {
            assert!(spec.contains("path = "), "{line}");
        }
    }
}

#[test]
fn transport_error_mapping_stays_in_net_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in NET_TRANSPORT_ERROR_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            let count = text.match_indices("HttpError::StatusCode").count();
            if count != 0 {
                failures.push(format!(
                    "{rel} maps HTTP status errors directly {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "transport error classification should use deadlib_net helpers:\n{}",
        failures.join("\n")
    );
}

#[test]
fn response_body_decoding_stays_in_net_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();

    for dir in NET_RESPONSE_BODY_SCAN_DIRS {
        let path = root.join(dir);
        if !path.exists() {
            continue;
        }
        for file in rust_files(&path) {
            let rel = rel_path(&root, &file);
            if rel == "tests/architecture_boundaries.rs" {
                continue;
            }
            let text = read_source(&file).expect("source file should be readable");
            let count = text.match_indices("into_body().read_json()").count()
                + text.match_indices("into_body().read_to_string()").count();
            if count != 0 {
                failures.push(format!(
                    "{rel} decodes HTTP response bodies directly {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "HTTP response body decoding should use deadlib_net helpers:\n{}",
        failures.join("\n")
    );
}

fn baseline_map() -> HashMap<(String, String), usize> {
    GAME_UPWARD_DEP_BASELINE
        .iter()
        .map(|(path, target, count)| (((*path).to_owned(), (*target).to_owned()), *count))
        .collect()
}

fn rust_files(dir: &Path) -> Vec<PathBuf> {
    if !dir.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    collect_rust_files(dir, &mut out);
    out.sort();
    out
}

fn production_rust_files(dir: &Path) -> Vec<PathBuf> {
    rust_files(dir)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name != "tests.rs" && !name.ends_with("_tests.rs"))
        })
        .collect()
}

fn production_source(path: &Path) -> String {
    let source = read_source(path).expect("production source should be readable");
    let test_module = source.match_indices("#[cfg(test)]").find_map(|(index, _)| {
        source[index + "#[cfg(test)]".len()..]
            .trim_start()
            .starts_with("mod ")
            .then_some(index)
    });
    test_module.map_or(source.clone(), |index| source[..index].to_owned())
}

fn files_named(dir: &Path, name: &str) -> Vec<PathBuf> {
    if !dir.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    collect_files_named(dir, name, &mut out);
    out.sort();
    out
}

fn collect_files_named(dir: &Path, name: &str, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("source directory should be readable") {
        let path = entry.expect("source entry should be readable").path();
        if path.is_dir() {
            collect_files_named(&path, name, out);
        } else if path.file_name().is_some_and(|file_name| file_name == name) {
            out.push(path);
        }
    }
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("source directory should be readable") {
        let path = entry.expect("source entry should be readable").path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .expect("source file should be under manifest dir")
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn count_game_upward_refs(text: &str, target: &str) -> usize {
    if target == "config" {
        return count_token_refs(text, "crate::config");
    }
    text.match_indices(&format!("crate::{target}::")).count()
}

fn count_token_refs(text: &str, token: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(token) {
        let after = &rest[index + token.len()..];
        if after
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_')
        {
            count += 1;
        }
        rest = after;
    }

    count
}

fn count_engine_input_symbol_refs(text: &str, symbol: &str) -> usize {
    let direct = [
        format!("crate::engine::input::{symbol}"),
        format!("deadsync::engine::input::{symbol}"),
    ]
    .iter()
    .map(|token| count_token_refs(text, token))
    .sum::<usize>();

    direct
        + count_grouped_engine_input_uses(text, "use crate::engine::input::{", symbol)
        + count_grouped_engine_input_uses(text, "use deadsync::engine::input::{", symbol)
}

fn count_engine_video_facade_refs(text: &str) -> usize {
    count_token_refs(text, "crate::engine::video")
        + count_token_refs(text, "deadsync::engine::video")
        + count_grouped_game_rule_uses(text, "use crate::engine::{", "video")
        + count_grouped_game_rule_uses(text, "use deadsync::engine::{", "video")
}

fn count_engine_lights_facade_refs(text: &str) -> usize {
    count_token_refs(text, "crate::engine::lights")
        + count_token_refs(text, "deadsync::engine::lights")
        + count_grouped_game_rule_uses(text, "use crate::engine::{", "lights")
        + count_grouped_game_rule_uses(text, "use deadsync::engine::{", "lights")
}

fn count_engine_smx_facade_refs(text: &str) -> usize {
    count_token_refs(text, "crate::engine::smx")
        + count_token_refs(text, "deadsync::engine::smx")
        + count_token_refs(text, "crate::engine::smx_panels")
        + count_token_refs(text, "deadsync::engine::smx_panels")
        + count_grouped_game_rule_uses(text, "use crate::engine::{", "smx")
        + count_grouped_game_rule_uses(text, "use crate::engine::{", "smx_panels")
        + count_grouped_game_rule_uses(text, "use deadsync::engine::{", "smx")
        + count_grouped_game_rule_uses(text, "use deadsync::engine::{", "smx_panels")
}

fn count_engine_gfx_render_symbol_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::engine::gfx::{symbol}"))
        + count_token_refs(text, &format!("deadsync::engine::gfx::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::engine::gfx::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::engine::gfx::{", symbol)
}

fn count_engine_platform_facade_refs(text: &str, module: &str) -> usize {
    count_token_refs(text, &format!("crate::engine::{module}"))
        + count_token_refs(text, &format!("deadsync::engine::{module}"))
        + count_grouped_game_rule_uses(text, "use crate::engine::{", module)
        + count_grouped_game_rule_uses(text, "use deadsync::engine::{", module)
}

fn count_config_platform_facade_refs(text: &str, module: &str) -> usize {
    count_token_refs(text, &format!("crate::config::{module}"))
        + count_token_refs(text, &format!("deadsync::config::{module}"))
        + count_grouped_game_rule_uses(text, "use crate::config::{", module)
        + count_grouped_game_rule_uses(text, "use deadsync::config::{", module)
}

fn count_grouped_engine_input_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        if statement
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
            .any(|token| token == symbol)
        {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_game_rule_facade_refs(text: &str, module: &str) -> usize {
    count_token_refs(text, &format!("crate::game::{module}"))
        + count_token_refs(text, &format!("deadsync::game::{module}"))
        + count_grouped_game_rule_uses(text, "use crate::game::{", module)
        + count_grouped_game_rule_uses(text, "use deadsync::game::{", module)
}

fn count_game_profile_rule_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::profile::{symbol}"))
        + count_token_refs(text, &format!("deadsync::game::profile::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::game::profile::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::profile::{", symbol)
        + count_grouped_profile_rule_uses(text, "use crate::game::{", symbol)
        + count_grouped_profile_rule_uses(text, "use deadsync::game::{", symbol)
}

fn scan_game_profile_data_file(root: &Path, file: &Path, failures: &mut Vec<String>) {
    let rel = rel_path(root, file);
    if rel == "tests/architecture_boundaries.rs" {
        return;
    }
    let text = read_source(file).expect("source file should be readable");
    for symbol in GAME_PROFILE_DATA_SYMBOLS {
        let count = count_game_profile_data_facade_refs(&text, symbol);
        if count != 0 {
            failures.push(format!(
                "{rel} references profile data {symbol} through game::profile {count} times"
            ));
        }
    }
}

fn count_game_profile_data_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::profile::{symbol}"))
        + count_token_refs(text, &format!("deadsync::game::profile::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::game::profile::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::profile::{", symbol)
        + count_grouped_profile_rule_uses(text, "use crate::game::{", symbol)
        + count_grouped_profile_rule_uses(text, "use deadsync::game::{", symbol)
        + count_game_profile_alias_symbol_refs(text, symbol)
}

fn count_game_profile_alias_symbol_refs(text: &str, symbol: &str) -> usize {
    let mut count = 0;
    if imports_game_profile_alias(text) {
        count += count_ident_prefixed_refs(text, &format!("profile::{symbol}"));
    }
    for alias in game_profile_aliases(text) {
        count += count_ident_prefixed_refs(text, &format!("{alias}::{symbol}"));
    }
    count
}

fn imports_game_profile_alias(text: &str) -> bool {
    count_token_refs(text, "use crate::game::profile;") > 0
        || count_token_refs(text, "use deadsync::game::profile;") > 0
        || grouped_use_contains_token(text, "use crate::game::{", "profile")
        || grouped_use_contains_token(text, "use deadsync::game::{", "profile")
}

fn game_profile_aliases(text: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    for marker in [
        "use crate::game::profile as ",
        "use deadsync::game::profile as ",
        "use crate::game::profile::{self as ",
        "use deadsync::game::profile::{self as ",
    ] {
        collect_aliases_after(text, marker, &mut aliases);
    }
    aliases
}

fn collect_aliases_after(text: &str, marker: &str, aliases: &mut Vec<String>) {
    let mut offset = 0;
    while let Some(index) = text[offset..].find(marker) {
        let start = offset + index + marker.len();
        let alias: String = text[start..]
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        let len = alias.len();
        if !alias.is_empty() && !aliases.contains(&alias) {
            aliases.push(alias);
        }
        offset = start + len;
    }
}

fn count_ident_prefixed_refs(text: &str, token: &str) -> usize {
    let mut count = 0;
    let mut offset = 0;

    while let Some(index) = text[offset..].find(token) {
        let start = offset + index;
        let end = start + token.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        let before_ok = before.is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
        let after_ok = after.is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
        if before_ok && after_ok {
            count += 1;
        }
        offset = end;
    }

    count
}

fn count_grouped_profile_rule_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        let mut saw_profile = false;
        let mut saw_symbol = false;
        for token in statement.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
            saw_profile |= token == "profile";
            saw_symbol |= token == symbol;
        }
        if saw_profile && saw_symbol {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_grouped_game_rule_uses(text: &str, marker: &str, module: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        if statement
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
            .any(|token| token == module)
        {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_game_chart_facade_refs(text: &str) -> usize {
    count_token_refs(text, "crate::game::chart")
        + count_token_refs(text, "deadsync::game::chart")
        + count_grouped_game_rule_uses(text, "use crate::game::{", "chart")
        + count_grouped_game_rule_uses(text, "use deadsync::game::{", "chart")
}

fn count_game_parsing_notes_facade_refs(text: &str) -> usize {
    count_token_refs(text, "crate::game::parsing::notes")
        + count_token_refs(text, "deadsync::game::parsing::notes")
}

fn count_game_song_data_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::song::{symbol}"))
        + count_token_refs(text, &format!("deadsync::game::song::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::game::song::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::song::{", symbol)
        + count_grouped_game_song_data_uses(text, "use crate::game::{", symbol)
        + count_grouped_game_song_data_uses(text, "use deadsync::game::{", symbol)
}

fn count_grouped_game_song_data_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        let mut saw_song = false;
        let mut saw_symbol = false;
        for token in statement.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
            saw_song |= token == "song";
            saw_symbol |= token == symbol;
        }
        if saw_song && saw_symbol {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_game_score_data_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::scores::{symbol}"))
        + count_token_refs(text, &format!("deadsync::game::scores::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::game::scores::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::scores::{", symbol)
        + count_grouped_game_score_data_uses(text, "use crate::game::{", symbol)
        + count_grouped_game_score_data_uses(text, "use deadsync::game::{", symbol)
        + count_game_scores_alias_symbol_refs(text, symbol)
}

fn count_grouped_game_score_data_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        let mut saw_scores = false;
        let mut saw_symbol = false;
        for token in statement.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
            saw_scores |= token == "scores";
            saw_symbol |= token == symbol;
        }
        if saw_scores && saw_symbol {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_game_scores_alias_symbol_refs(text: &str, symbol: &str) -> usize {
    if !imports_game_scores_alias(text) {
        return 0;
    }
    count_token_refs(text, &format!("scores::{symbol}"))
}

fn imports_game_scores_alias(text: &str) -> bool {
    count_token_refs(text, "use crate::game::scores;") > 0
        || count_token_refs(text, "use deadsync::game::scores;") > 0
        || grouped_use_contains_token(text, "use crate::game::{", "scores")
        || grouped_use_contains_token(text, "use deadsync::game::{", "scores")
}

fn grouped_use_contains_token(text: &str, marker: &str, target: &str) -> bool {
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        if statement
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
            .any(|token| token == target)
        {
            return true;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    false
}

fn count_gameplay_limit_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::gameplay::{symbol}"))
        + count_token_refs(text, &format!("deadsync::game::gameplay::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::game::gameplay::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::gameplay::{", symbol)
        + count_grouped_gameplay_limit_uses(text, "use crate::game::{", symbol)
        + count_grouped_gameplay_limit_uses(text, "use deadsync::game::{", symbol)
}

fn count_grouped_gameplay_limit_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        let mut saw_gameplay = false;
        let mut saw_symbol = false;
        for token in statement.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
            saw_gameplay |= token == "gameplay";
            saw_symbol |= token == symbol;
        }
        if saw_gameplay && saw_symbol {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_core_note_rules_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("deadsync_rules::note::{symbol}"))
        + count_grouped_game_rule_uses(text, "use deadsync_rules::note::{", symbol)
}

fn count_arrowcloud_protocol_game_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::online::arrowcloud::{symbol}"))
        + count_token_refs(
            text,
            &format!("deadsync::game::online::arrowcloud::{symbol}"),
        )
        + count_token_refs(text, &format!("crate::game::online::arrowcloud_{symbol}"))
        + count_token_refs(
            text,
            &format!("deadsync::game::online::arrowcloud_{symbol}"),
        )
        + count_grouped_game_rule_uses(text, "use crate::game::online::arrowcloud::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::online::arrowcloud::{", symbol)
        + count_grouped_arrowcloud_protocol_online_uses(text, "use crate::game::online::{", symbol)
        + count_grouped_arrowcloud_protocol_online_uses(
            text,
            "use deadsync::game::online::{",
            symbol,
        )
}

fn count_grouped_arrowcloud_protocol_online_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;
    let prefixed_symbol = format!("arrowcloud_{symbol}");

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        let mut saw_arrowcloud = false;
        let mut saw_symbol = false;
        for token in statement.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
            saw_arrowcloud |= token == "arrowcloud";
            saw_symbol |= token == symbol || token == prefixed_symbol.as_str();
        }
        if saw_arrowcloud && saw_symbol {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_groovestats_protocol_game_facade_refs(text: &str, symbol: &str) -> usize {
    count_token_refs(text, &format!("crate::game::online::groovestats::{symbol}"))
        + count_token_refs(
            text,
            &format!("deadsync::game::online::groovestats::{symbol}"),
        )
        + count_token_refs(text, &format!("crate::game::online::groovestats_{symbol}"))
        + count_token_refs(
            text,
            &format!("deadsync::game::online::groovestats_{symbol}"),
        )
        + count_grouped_game_rule_uses(text, "use crate::game::online::groovestats::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::online::groovestats::{", symbol)
        + count_grouped_groovestats_protocol_online_uses(text, "use crate::game::online::{", symbol)
        + count_grouped_groovestats_protocol_online_uses(
            text,
            "use deadsync::game::online::{",
            symbol,
        )
}

fn count_grouped_groovestats_protocol_online_uses(text: &str, marker: &str, symbol: &str) -> usize {
    let mut count = 0;
    let mut rest = text;
    let prefixed_symbol = format!("groovestats_{symbol}");

    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        let mut saw_groovestats = false;
        let mut saw_symbol = false;
        for token in statement.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
            saw_groovestats |= token == "groovestats";
            saw_symbol |= token == symbol || token == prefixed_symbol.as_str();
        }
        if saw_groovestats && saw_symbol {
            count += 1;
        }
        rest = &after[end..];
        if end == after.len() {
            break;
        }
    }

    count
}

fn count_lobby_data_game_facade_refs(text: &str, symbol: &str) -> usize {
    let module_alias = text.contains("use crate::game::online::lobbies;")
        || text.contains("use deadsync::game::online::lobbies;")
        || text.contains("use crate::game::online::lobbies as lobbies;")
        || text.contains("use deadsync::game::online::lobbies as lobbies;");

    count_token_refs(text, &format!("crate::game::online::lobbies::{symbol}"))
        + count_token_refs(text, &format!("deadsync::game::online::lobbies::{symbol}"))
        + count_grouped_game_rule_uses(text, "use crate::game::online::lobbies::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::online::lobbies::{", symbol)
        + if module_alias {
            count_token_refs(text, &format!("lobbies::{symbol}"))
        } else {
            0
        }
}

#[test]
fn concrete_theme_resources_live_in_simply_love() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let generic_theme = root.join("crates/deadsync-theme");
    let generic_files = rust_files(&generic_theme.join("src"));
    assert!(
        !generic_files.is_empty(),
        "generic theme must expose contract source files"
    );
    for file in generic_files {
        let app_requests = file.ends_with("app_requests.rs");
        let generic_source =
            read_source(&file).expect("generic theme source should be readable");
        for token in [
            "MachineFont",
            "VisualStyle",
            "SrpgVariant",
            "FONT_ASSETS",
            "SRPG10_",
            "pub mod i18n",
            "pub mod scorebox",
            "crate::scorebox::",
            "\"scorebox\"",
            "step_stats",
        ] {
            assert!(
                !generic_source.contains(token)
                    || (app_requests && matches!(token, "MachineFont" | "VisualStyle" | "SrpgVariant")),
                "{} still owns concrete resource token {token}",
                rel_path(&root, &file)
            );
        }
    }

    let generic_manifest = read_source(generic_theme.join("Cargo.toml"))
        .expect("generic theme manifest should be readable");
    for dependency in ["deadsync-theme-", "log =", "rand ="] {
        assert!(
            !generic_manifest.contains(dependency),
            "generic theme still depends on concrete resource dependency {dependency}"
        );
    }

    let assets = root.join("crates/deadsync-assets");
    for removed in ["src/i18n.rs", "src/visual_styles.rs"] {
        assert!(
            !assets.join(removed).exists(),
            "deadsync-assets still owns concrete theme module {removed}"
        );
    }
    let assets_source =
        read_source(assets.join("src/lib.rs")).expect("asset facade should be readable");
    for token in [
        "pub mod i18n",
        "pub mod visual_styles",
        "FontRole",
        "current_machine_font_key",
    ] {
        assert!(
            !assets_source.contains(token),
            "deadsync-assets still exports concrete theme token {token}"
        );
    }
    let assets_manifest =
        read_source(assets.join("Cargo.toml")).expect("asset manifest should be readable");
    assert!(
        !assets_manifest.contains("deadsync-theme-simply-love"),
        "deadsync-assets must not depend on the concrete theme"
    );

    let simply_love = root.join("crates/deadsync-theme-simply-love");
    for owned in [
        "src/fonts.rs",
        "src/i18n.rs",
        "src/i18n_runtime.rs",
        "src/notefield_style.rs",
        "src/resources.rs",
        "src/scorebox.rs",
        "src/step_stats.rs",
        "src/step_stats_gifs.rs",
        "src/visual_styles.rs",
    ] {
        assert!(
            simply_love.join(owned).is_file(),
            "Simply Love resource module is missing: {owned}"
        );
    }
    let simply_love_manifest = read_source(simply_love.join("Cargo.toml"))
        .expect("Simply Love manifest should be readable");
    for dependency in ["deadsync-assets", "deadsync-notefield", "deadsync-theme"] {
        assert!(
            simply_love_manifest.contains(dependency),
            "Simply Love must consume {dependency}"
        );
    }
}

#[test]
fn simply_love_font_roles_use_prepared_policy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = root.join("crates/deadsync-theme-simply-love");
    for file in rust_files(&theme.join("src")) {
        let source = read_source(&file).expect("Simply Love source should be readable");
        assert!(
            !source.contains("current_machine_font_key"),
            "{} still resolves fonts through mutable config",
            rel_path(&root, &file)
        );
    }

    let fonts = read_source(theme.join("src/fonts.rs"))
        .expect("Simply Love font facade should be readable");
    assert!(fonts.contains("machine_font_key"));
    assert!(fonts.contains("machine_font_key_for_text"));
    assert!(!fonts.contains("deadsync_config"));
}

#[test]
fn simply_love_language_io_is_asset_owned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let runtime =
        read_source(root.join("crates/deadsync-theme-simply-love/src/i18n_runtime.rs"))
            .expect("Simply Love language runtime should be readable");
    let facade = read_source(root.join("crates/deadsync-theme-simply-love/src/i18n.rs"))
        .expect("Simply Love language facade should be readable");
    let assets = read_source(root.join("crates/deadsync-assets/src/language.rs"))
        .expect("asset language loader should be readable");
    let asset_facade = read_source(root.join("crates/deadsync-assets/src/lib.rs"))
        .expect("asset facade should be readable");
    let startup = read_source(root.join("src/main.rs"))
        .expect("startup entry point should be readable");
    let shell = read_source(root.join("crates/deadsync-shell/src/app/config_requests.rs"))
        .expect("shell config executor should be readable");

    for forbidden in [
        "SimpleIni",
        "std::env",
        "std::fs",
        "resolve_asset_path",
        "languages_dir_path",
        "LanguageFlag",
    ] {
        assert!(
            !runtime.contains(forbidden) && !facade.contains(forbidden),
            "Simply Love language state still performs asset/runtime work via {forbidden}"
        );
    }
    for owner in [
        "pub struct LanguageBundle",
        "SimpleIni",
        "std::env::var",
        "std::fs::read_dir",
        "pub fn load(locale: &str)",
        "pub fn resolve_locale(flag: LanguageFlag)",
    ] {
        assert!(
            assets.contains(owner),
            "asset language loader is missing {owner}"
        );
    }
    assert!(asset_facade.contains("pub mod language;"));
    for caller in [&startup, &shell] {
        assert!(
            caller.contains("deadsync_assets::language::resolve_locale")
                && caller.contains("deadsync_assets::language::load"),
            "startup and shell must prepare language bundles before theme handoff"
        );
    }
    assert!(
        runtime.contains("OnceLock<RwLock<Arc<LanguageBundle>>>")
            && runtime.contains("pub fn tr(")
            && runtime.contains("LANG_REVISION"),
        "Simply Love must retain render-time translation state and lookup behavior"
    );
}

#[test]
fn concrete_theme_facade_does_not_reexport_runtime_crates() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lib = read_source(root.join("crates/deadsync-theme-simply-love/src/lib.rs"))
        .expect("Simply Love facade should be readable");

    for public_facade in [
        "pub use deadsync_profile_gameplay",
        "pub type GameplayCoreState",
        "pub mod config",
        "pub use deadlib_render as render",
    ] {
        assert!(
            !lib.contains(public_facade),
            "Simply Love must not expose runtime compatibility facade {public_facade}"
        );
    }
}

#[test]
fn simply_love_notefield_uses_canonical_composition_boundaries() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let compositor =
        production_source(&root.join("crates/deadsync-song-lua/src/gameplay_presentation.rs"));
    let display_mods =
        read_source(root.join(
            "crates/deadsync-assets/src/gameplay_presentation/display_mods.rs",
        ))
        .expect("Simply Love DisplayMods component should be readable");
    let field_frame = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");
    let hud_frame = read_source(root.join("crates/deadsync-notefield/src/frame_hud.rs"))
        .expect("canonical HUD-frame composer should be readable");
    let gameplay_rows = read_source(root.join("crates/deadsync-gameplay/src/rows.rs"))
        .expect("gameplay row views should be readable");
    let gameplay_runtime =
        read_source(root.join("crates/deadsync-gameplay/src/runtime_update.rs"))
            .expect("gameplay runtime accessors should be readable");

    for token in [
        "fn scroll_travel",
        "fn field_layout",
        "fn compose_measure_lines",
        "while iters < 2000",
        "while iterations < 2000",
        "Walk backward from current beat",
        "CUE_SCROLL",
        "fn append_group_lines",
        "fn append_group_cues",
        "fn measure_groups",
        "fn candidate_for_unit",
        "active_column_cue",
        "column_flash_duration",
        "COLUMN_CUE_BASE_ALPHA",
        "Z_COLUMN_CUE",
        "Z_COLUMN_FLASH",
        "column_cue_reverse_top_y",
        "column_flash_reverse_top_y",
        "stream_segment_index_exclusive_end",
        "zmod_measure_counter_text(",
        "zmod_broken_run_counter_text",
        "zmod_broken_run_segment",
        "zmod_run_timer_index",
        "fn visual_effect_params",
        "fn compose_column_feedback",
        "fn compose_receptor_draws",
        "fn compose_counter_hud",
        "fn compose_mini_indicator",
        "fn compose_judgment_feedback",
        "fn compose_combo_feedback",
        "fn compose_note",
        "fn compose_hold",
        "fn visible_note_window",
        "fn hold_mesh",
        "fn measure_line_step",
        "deadlib_platform",
        "host_time",
        "std::time::Instant",
        "Instant::now",
        "fn arrow_effect_game_time_seconds",
        "let player_idx = if state.num_players() == 1",
        "let measure_line_extra",
        "let actor_cap",
        "let hud_cap",
        "let indicator_beat_push",
        "HOLD_JUDGMENT_INITIAL_ZOOM",
        "SPLIT_15_10MS_OVERLAY_ALPHA",
        "HELD_MISS_Y_OFFSET_FROM_CENTER",
        "let linear_index",
        "ComboMilestoneKind::Hundred",
        "COMBO_HUNDRED_MILESTONE_DURATION",
        "COMBO_THOUSAND_MILESTONE_DURATION",
        "SHOW_COMBO_AT",
        "let combo_zoom_mod",
        "let mut styles = [profile_data::ErrorBarStyle",
        "ErrorBarStyle::Monochrome =>",
        "let line_alpha",
        "OFFSET_INDICATOR_DUR_S",
        "ERROR_BAR_LONG_AVG_TICK_RGBA",
        "ERROR_BAR_TEXT_EARLY_RGBA",
        "let mut offset_y = screen_center_y()",
        "if show_error_bar_text && let Some(text)",
    ] {
        assert!(
            !source.contains(token),
            "Simply Love reintroduced canonical notefield algorithm token {token}"
        );
    }
    assert!(
        compositor.contains("arrow_effect_time_s: context.uptime_seconds"),
        "gameplay compositor must supply arrow-effect time"
    );
    assert!(source.contains("pub(crate) fn compose_hud("));
    assert!(
        !source.contains("act!("),
        "Simply Love's notefield adapter must assemble canonical DTOs, not actors"
    );
    assert!(display_mods.contains("pub fn compose("));
    assert!(display_mods.contains("actors.push(act!("));

    let shared = production_source(&root.join("crates/deadsync-assets/src/gameplay_presentation/field.rs"));
    assert!(shared.contains("NotefieldHudFrameView {"));
    assert_eq!(compositor.match_indices("scratch.compose(").count(), 1);
    assert_eq!(shared.match_indices("compose_notefield_hud(").count(), 1);
    assert_eq!(source.match_indices("field::compose_hud(").count(), 1);
    for field_owner in ["NotefieldComposeRequest {", "prepare_notefield(", "notefield_scratch"] {
        assert!(!source.contains(field_owner), "Simply Love HUD owns {field_owner}");
    }
    for low_level in [
        "MeasureComposeRequest",
        "compose_measure_lines(",
        "HoldEntryPlanRequest",
        "hold_entry_plan(",
        "HoldBodyCapRequest",
        "compose_hold_body_caps(",
        "NoteLayerRequest",
        "compose_flat_note_layer(",
        "MineLayerRequest",
        "compose_flat_mine_layers(",
        "compose_notefield_feedback(",
        "compose_notefield_field(",
        "NotefieldFieldFrameView {",
        "ComboFeedbackRequest",
        "compose_combo_feedback(",
        "ErrorBarComposeRequest",
        "compose_error_bar(",
        "CounterHudRequest",
        "compose_counter_hud(",
        "MiniIndicatorRequest",
        "compose_mini_indicator(",
        "JudgmentFeedbackRequest",
        "compose_judgment_feedback(",
    ] {
        assert!(
            !source.contains(low_level),
            "Simply Love must not bypass a canonical frame composer through {low_level}"
        );
    }

    for definition in [
        "pub struct NotefieldFieldFrameView",
        "pub struct NotefieldFieldResult",
        "pub struct NotefieldFieldScratch",
        "pub fn compose_notefield_field",
    ] {
        assert!(
            field_frame.contains(definition),
            "canonical field-frame owner is missing {definition}"
        );
    }
    for definition in [
        "pub struct NotefieldHudFrameView",
        "pub struct NotefieldHudComposeResult",
        "pub fn compose_notefield_hud",
    ] {
        assert!(
            hud_frame.contains(definition),
            "canonical HUD-frame owner is missing {definition}"
        );
    }

    for (path, low_level) in [
        (
            "crates/deadsync-notefield/src/measure_lines.rs",
            "pub struct MeasureComposeRequest",
        ),
        (
            "crates/deadsync-notefield/src/measure_lines.rs",
            "pub fn compose_measure_lines",
        ),
        (
            "crates/deadsync-notefield/src/holds.rs",
            "pub struct HoldBodyCapRequest",
        ),
        (
            "crates/deadsync-notefield/src/holds.rs",
            "pub fn compose_hold_body_caps",
        ),
        (
            "crates/deadsync-notefield/src/notes.rs",
            "pub struct NoteLayerRequest",
        ),
        (
            "crates/deadsync-notefield/src/notes.rs",
            "pub struct MineLayerRequest",
        ),
        (
            "crates/deadsync-notefield/src/notes.rs",
            "pub fn compose_flat_note_layer",
        ),
        (
            "crates/deadsync-notefield/src/notes.rs",
            "pub fn compose_flat_mine_layers",
        ),
        (
            "crates/deadsync-notefield/src/frame_feedback.rs",
            "pub fn compose_notefield_feedback",
        ),
        (
            "crates/deadsync-notefield/src/combo_feedback.rs",
            "pub struct ComboFeedbackRequest",
        ),
        (
            "crates/deadsync-notefield/src/combo_feedback.rs",
            "pub fn compose_combo_feedback",
        ),
        (
            "crates/deadsync-notefield/src/error_bar.rs",
            "pub struct ErrorBarComposeRequest",
        ),
        (
            "crates/deadsync-notefield/src/error_bar.rs",
            "pub fn compose_error_bar",
        ),
        (
            "crates/deadsync-notefield/src/hud.rs",
            "pub struct CounterHudRequest",
        ),
        (
            "crates/deadsync-notefield/src/hud.rs",
            "pub fn compose_counter_hud",
        ),
        (
            "crates/deadsync-notefield/src/hud.rs",
            "pub struct MiniIndicatorRequest",
        ),
        (
            "crates/deadsync-notefield/src/hud.rs",
            "pub fn compose_mini_indicator",
        ),
        (
            "crates/deadsync-notefield/src/judgment_feedback.rs",
            "pub struct JudgmentFeedbackRequest",
        ),
        (
            "crates/deadsync-notefield/src/judgment_feedback.rs",
            "pub fn compose_judgment_feedback",
        ),
    ] {
        let owner = read_source(root.join(path))
            .unwrap_or_else(|_| panic!("canonical notefield source should be readable: {path}"));
        assert!(
            !owner.contains(low_level),
            "canonical low-level API must stay internal: {low_level} in {path}"
        );
    }

    let field_contents_start = field_frame
        .find("fn compose_field_contents")
        .expect("canonical field frame should define its content pass");
    let field_contents_end = field_frame[field_contents_start..]
        .find("fn compose_visible_notes")
        .map(|offset| field_contents_start + offset)
        .expect("canonical field frame should define its visible-note pass");
    let field_contents = &field_frame[field_contents_start..field_contents_end];
    let mut previous = 0;
    for marker in [
        "compose_measure_lines(",
        "compose_notefield_feedback(",
        "compose_hold_body_caps(",
        "compose_visible_notes(",
    ] {
        let position = field_contents[previous..]
            .find(marker)
            .map(|offset| previous + offset)
            .unwrap_or_else(|| panic!("canonical field sequence is missing {marker}"));
        previous = position + marker.len();
    }

    let field_entry_start = field_frame
        .find("pub fn compose_notefield_field")
        .expect("canonical field frame should expose its entry point");
    let field_entry_end = field_frame[field_entry_start..]
        .find("fn compose_field_contents")
        .map(|offset| field_entry_start + offset)
        .expect("canonical field entry point should precede its content helper");
    let field_entry = &field_frame[field_entry_start..field_entry_end];
    let mut previous = 0;
    for marker in [
        "compose_field_contents(",
        "finish_field_camera(",
        "share_actor_range(",
    ] {
        let position = field_entry[previous..]
            .find(marker)
            .map(|offset| previous + offset)
            .unwrap_or_else(|| panic!("canonical field finalization is missing {marker}"));
        previous = position + marker.len();
    }

    let hud_entry_start = hud_frame
        .find("pub fn compose_notefield_hud")
        .expect("canonical HUD frame should expose its entry point");
    let hud_entry_end = hud_frame[hud_entry_start..]
        .find("fn compose_combo")
        .map(|offset| hud_entry_start + offset)
        .expect("canonical HUD entry point should precede its helpers");
    let hud_entry = &hud_frame[hud_entry_start..hud_entry_end];
    let mut previous = 0;
    for marker in [
        "compose_error(",
        "compose_counter_hud(",
        "compose_mini_indicator(",
        "compose_combo(",
        "share_actor_range(actors, combo_capture_start,",
        "compose_judgment(",
        "judgment_capture_start",
        "&mut capture_scratch.judgment",
    ] {
        let position = hud_entry[previous..]
            .find(marker)
            .map(|offset| previous + offset)
            .unwrap_or_else(|| panic!("canonical HUD sequence is missing {marker}"));
        previous = position + marker.len();
    }

    assert!(gameplay_rows.contains("pub struct CompletedRowVisibility"));
    assert!(gameplay_rows.contains("pub const fn new("));
    assert!(gameplay_rows.contains("pub fn hides_note("));
    assert!(gameplay_runtime.contains("pub fn completed_row_visibility("));
    assert!(field_frame.contains("pub completed_rows: CompletedRowVisibility"));
    assert!(field_frame.contains("completed_rows.hides_note(note_index)"));
    assert!(field_frame.contains("game.completed_row_visibility(request.geometry.player_idx)"));
    assert!(
        !source.contains("row_hides_completed_note("),
        "Simply Love must consume the borrowed completed-row view instead of querying runtime rows"
    );

    let field_call = compositor
        .find("let field_result = scratch.compose(")
        .expect("gameplay compositor must draw the canonical field pass");
    // The field pass requires PreparedNotefield, whose private fields keep
    // construction inside deadsync-notefield for both fresh and cached layouts.
    assert!(
        contains_rust(&compositor[..field_call], "NotefieldComposeRequest {"),
        "gameplay must build the canonical notefield request before composing the field"
    );
    let hud_hook = compositor
        .find("let hud_result = presenter.draw_field_hud(")
        .expect("gameplay compositor must invoke the HUD after the field");
    assert!(field_call < hud_hook);
    let display_mods_call = source
        .find("display_mods::compose(")
        .expect("Simply Love must retain its concrete DisplayMods insertion point");
    let hud_call = source
        .find("field::compose_hud(")
        .expect("Simply Love must compose the canonical post-chrome HUD pass");
    assert!(display_mods_call < hud_call);

    for (path, definition) in [
        (
            "crates/deadsync-notefield/src/compose.rs",
            "pub struct NotefieldComposeRequest",
        ),
        (
            "crates/deadsync-notefield/src/compose.rs",
            "pub fn prepare_notefield",
        ),
    ] {
        let owner =
            read_source(root.join(path)).expect("canonical owner should be readable");
        assert!(
            owner.contains(definition),
            "canonical notefield owner {path} is missing {definition}"
        );
    }

    let compose = read_source(root.join("crates/deadsync-notefield/src/compose.rs"))
        .expect("canonical notefield request should be readable");
    for field in [
        "pub placement: FieldPlacement",
        "pub view: ViewOverride",
        "pub geometry: NotefieldGeometry",
        "pub visual: NotefieldVisualState",
        "pub chart: NotefieldChartView",
        "pub notes: &'a [Note]",
        "pub noteskin: NotefieldNoteskinView",
        "pub song_lua: NotefieldSongLuaView",
        "pub settings: NotefieldSettings",
        "pub options: NotefieldOptions",
        "pub arrow_effect_time_s: f64",
        "pub hold_explosion_enabled: bool",
        "pub error_bar_modes: ErrorBarModes",
        "pub measure_counter: Option<MeasureCounterOptions>",
    ] {
        assert!(
            compose.contains(field),
            "canonical notefield request is missing {field}"
        );
    }

    let delegation = source
        .find("pub(crate) fn compose_hud(")
        .expect("Simply Love should cross the canonical composition boundary once");
    let actor_emission = &source[delegation..];
    for profile_field in [
        "profile.hide_targets",
        "profile.measure_lines",
        "profile.measure_cues",
        "profile.column_cues",
        "profile.crossover_cues",
        "profile.column_flash_on_miss",
        "profile.column_countdown",
        "profile.mine_size_percent",
        "profile.note_field_offset_x",
        "profile.note_field_offset_y",
        "profile.tap_explosion_active_mask",
    ] {
        assert!(
            !source.contains(profile_field),
            "Simply Love bypasses stage notefield settings via {profile_field}"
        );
    }
    assert!(contains_rust(
        &compositor,
        "settings: stage.notefield_settings(player)",
    ));
    let presenter =
        production_source(&root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"));
    assert!(contains_rust(&presenter, "fn field_presentation("));
    assert!(contains_rust(&presenter, "notefield::compose_hud("));
    for profile_field in [
        "profile.hide_combo",
        "profile.hide_combo_explosions",
        "profile.judgment_back",
        "profile.error_bar_trim",
        "profile.error_bar_multi_tick",
        "profile.short_average_error_bar_enabled",
        "profile.center_tick",
        "profile.error_ms_display",
        "profile.long_error_bar_enabled",
        "profile.long_error_bar_intensity",
        "profile.measure_counter_lookahead",
        "profile.measure_counter_vert",
        "profile.measure_counter_left",
        "profile.broken_run",
        "profile.run_timer",
        "profile.mini_indicator_position",
        "profile.mini_indicator_size",
    ] {
        assert!(
            !actor_emission.contains(profile_field),
            "Simply Love actor emission bypasses NotefieldOptions via {profile_field}"
        );
    }
    assert!(!source.contains("TARGET_ARROW_PIXEL_SIZE"));
    assert!(!compose.contains("pub target_arrow_pixel_size:"));
    assert!(compose.contains("target_arrow_px: ScrollSpeedSetting::ARROW_SPACING * field_zoom"));
    for concrete in [
        "deadsync_profile",
        "deadsync_assets",
        "deadlib_platform",
        "Instant::now",
        "winit",
    ] {
        assert!(
            !compose.contains(concrete),
            "canonical notefield request imports concrete/runtime token {concrete}"
        );
    }

    let game_contract = read_source(root.join("crates/deadsync-core/src/hud_style.rs"))
        .expect("game-owned HUD contract should be readable");
    assert!(game_contract.contains("pub struct ComboFeedbackStyle"));
    let shared_style = production_source(&root.join("crates/deadsync-assets/src/gameplay_presentation/field_style.rs"));
    assert!(shared_style.contains("combo_feedback: ComboFeedbackStyle"));

    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(shell.contains("fn arrow_effect_time_seconds(at: Instant) -> f64"));
    assert!(shell.contains("uptime::since_start(at)"));
}

#[test]
fn measure_quads_stay_on_the_direct_field_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let actors = read_source(root.join("crates/deadsync-notefield/src/measure_actors.rs"))
        .expect("canonical measure actor helpers should be readable");
    let lines = read_source(root.join("crates/deadsync-notefield/src/measure_lines.rs"))
        .expect("canonical measure-line composer should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");

    assert!(actors.contains("draws.push(FlatDraw::Sprite(FlatSprite {"));
    assert!(actors.contains("let mut text = TextBuilder::new();"));
    for removed in ["SpriteBuilder", "Actor::Sprite"] {
        assert!(
            !actors.contains(removed),
            "measure quads must not return to the wide actor path through {removed}"
        );
    }
    assert!(lines.contains("draws: &mut Vec<FlatDraw>"));
    assert!(lines.contains("append_beat_bar(\n        draws,"));
    assert!(lines.contains("append_cue_bar(\n                draws,"));
    assert!(field.contains("compose_measure_lines(\n        actors,\n        flat_draws,"));

    let measure = field
        .rfind("compose_measure_lines(")
        .expect("field must compose measure presentation");
    let feedback = field
        .rfind("compose_notefield_feedback(")
        .expect("field must compose receptor-row feedback");
    assert!(
        measure < feedback,
        "measure draws must remain before feedback"
    );
}

#[test]
fn error_bar_presentation_stays_on_the_direct_hud_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("shared frame storage and compositor");
    let error_bar = read_source(root.join("crates/deadsync-notefield/src/error_bar.rs"))
        .expect("canonical error-bar composer should be readable");
    let hud = read_source(root.join("crates/deadsync-notefield/src/frame_hud.rs"))
        .expect("canonical HUD-frame composer should be readable");

    let prewarm = read_source(root.join(
        "crates/deadsync-assets/src/gameplay_presentation/field_prewarm.rs",
    ))
    .expect("Simply Love notefield prewarm policy should be readable");
    let plan = read_source(root.join("crates/deadsync-notefield/src/actor_builder.rs"))
        .expect("canonical notefield frame plan should be readable");

    assert!(error_bar.contains("draws.push(FlatDraw::Sprite(FlatSprite {"));
    assert!(error_bar.contains("draws.push(FlatDraw::PreparedInline(FlatPreparedInline {"));
    assert!(error_bar.contains("pub const ERROR_BAR_TEXT_SLOTS_PER_PLAYER: u8 = 4;"));
    for removed in [
        "TextBuilder",
        "Actor::Text",
        "SpriteBuilder",
        "Actor::Sprite",
    ] {
        assert!(
            !error_bar.contains(removed),
            "error-bar presentation must not return to the wide actor path through {removed}"
        );
    }
    assert!(hud.contains("draws: &mut Vec<FlatDraw>"));
    assert!(hud.contains("compose_error(draws, request, prepared, error_bar);"));
    assert!(hud.contains("actors.extend(draws.drain(..).map(actor_from_flat_draw));"));
    let shared = production_source(&root.join("crates/deadsync-assets/src/gameplay_presentation/field.rs"));
    assert!(shared.contains("frame_text_slot: FRAME_TEXT_ERROR_BASE"));
    assert!(prewarm.contains("let error_slot = FRAME_TEXT_ERROR_BASE"));
    assert!(prewarm.contains("error_slot + 3"));
    for removed in [
        "cache.prewarm_text(fonts, \"game\", \"Early\", None)",
        "cache.prewarm_text(fonts, \"wendy\", \"EARLY\", None)",
    ] {
        assert!(!prewarm.contains(removed));
    }
    assert!(!plan.contains("usize::from(features.error_bar_text)"));
    assert!(playback.contains("notefield_hud_flat_draw_scratch"));
    assert!(playback.contains("82 + deadsync_notefield::ERROR_BAR_TEXT_SLOTS_PER_PLAYER as usize"));
    assert!(playback.contains("hud.with_flat_draws("));
}

#[test]
fn column_countdowns_stay_on_the_prepared_hud_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("shared frame storage and compositor");
    let feedback = read_source(root.join("crates/deadsync-notefield/src/feedback.rs"))
        .expect("canonical feedback composer should be readable");
    let frame = read_source(root.join("crates/deadsync-notefield/src/frame_feedback.rs"))
        .expect("canonical feedback frame should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field frame should be readable");
    let hud = read_source(root.join("crates/deadsync-notefield/src/frame_hud.rs"))
        .expect("canonical HUD frame should be readable");

    let presenter =
        production_source(&root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"));
    let compositor =
        production_source(&root.join("crates/deadsync-song-lua/src/gameplay_presentation.rs"));
    let prewarm = read_source(root.join(
        "crates/deadsync-assets/src/gameplay_presentation/field_prewarm.rs",
    ))
    .expect("Simply Love notefield prewarm policy should be readable");

    assert!(feedback.contains("draws.push(FlatDraw::PreparedU32(FlatPreparedU32 {"));
    assert!(feedback.contains("pub const COLUMN_COUNTDOWN_SLOTS_PER_PLAYER: u8 = 3;"));
    assert!(!feedback.contains("TextBuilder"));
    assert!(!feedback.contains("countdown_text: fn"));
    assert!(frame.contains("compose_column_feedback(\n        hud_draws,"));
    assert!(
        field.contains("compose_notefield_feedback(\n        flat_draws,\n        cue_hud_draws,")
    );
    assert!(hud.contains("if request.capture_requests.player {"));
    assert!(hud.contains("actors.extend(draws.drain(..).map(actor_from_flat_draw));"));
    assert!(contains_rust(&presenter, "countdown_text_slot: FRAME_TEXT_COUNTDOWN_BASE + player as u8"));
    assert!(contains_rust(&compositor, "scratch.compose(&stage.gameplay, field, field_flat, hud_flat,"));
    assert!(contains_rust(&field, "compose_notefield_field(actors, flat_draws, cue_hud_draws,"));
    assert!(prewarm.contains("let countdown_slot = FRAME_TEXT_COUNTDOWN_BASE"));
    assert!(prewarm.contains("prewarm_u32_text_slot("));
    assert!(!prewarm.contains("COLUMN_COUNTDOWN_PREWARM_CAP"));
    assert!(playback.contains("const CUE_COUNTDOWN_FLAT_DRAW_CAPACITY: usize"));
    assert!(playback.contains("+ CUE_COUNTDOWN_FLAT_DRAW_CAPACITY;"));
}

#[test]
fn judgment_sprites_stay_on_the_direct_hud_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("shared frame storage and compositor");
    let judgment =
        read_source(root.join("crates/deadsync-notefield/src/judgment_feedback.rs"))
            .expect("canonical judgment-feedback composer should be readable");
    let hud = read_source(root.join("crates/deadsync-notefield/src/frame_hud.rs"))
        .expect("canonical HUD-frame composer should be readable");

    assert!(judgment.contains("draws.push(FlatDraw::Sprite(FlatSprite {"));
    for removed in ["SpriteBuilder", "Actor::Sprite"] {
        assert!(
            !judgment.contains(removed),
            "judgment sprites must not return to the wide actor path through {removed}"
        );
    }
    assert!(hud.contains("let judgment_draw_start = draws.len();"));
    assert!(hud.contains("compose_judgment(draws,"));
    assert!(hud.contains("draws.drain(judgment_draw_start..).map(actor_from_flat_draw)"));
    assert!(playback.contains("JUDGMENT_HUD_FLAT_DRAW_CAPACITY: usize = 2 + MAX_COLS * 2"));
}

#[test]
fn combo_presentation_stays_on_the_direct_hud_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("shared frame storage and compositor");
    let combo = read_source(root.join("crates/deadsync-notefield/src/combo_feedback.rs"))
        .expect("canonical combo-feedback composer should be readable");
    let hud = read_source(root.join("crates/deadsync-notefield/src/frame_hud.rs"))
        .expect("canonical HUD-frame composer should be readable");
    let gameplay =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"))
            .expect("Simply Love gameplay composer should be readable");
    let adapter = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");

    assert!(combo.contains("draws.push(FlatDraw::Sprite(FlatSprite {"));
    assert!(combo.contains("draws.push(FlatDraw::PreparedU32(FlatPreparedU32 {"));
    for removed in [
        "SpriteBuilder",
        "TextBuilder",
        "Actor::Sprite",
        "Actor::Text",
    ] {
        assert!(
            !combo.contains(removed),
            "combo presentation must not return through {removed}"
        );
    }
    assert!(hud.contains("let combo_draw_start = draws.len();"));
    assert!(hud.contains("compose_combo_milestones(draws, &feedback);"));
    assert!(hud.contains("compose_combo_number(draws, &feedback);"));
    assert!(hud.contains("draws.drain(draw_start..).map(actor_from_flat_draw)"));
    assert!(combo.contains("draws.push(FlatDraw::PreparedInline(FlatPreparedInline {"));
    assert!(playback.contains("COMBO_HUD_FLAT_DRAW_CAPACITY: usize = 8"));
    assert!(adapter.contains("ResolvedComboMilestoneAssets"));
    assert!(!adapter.contains("fn combo_number_text"));
    assert!(gameplay.contains("notefield_combo_assets"));
}

#[test]
fn zmod_numeric_hud_stays_on_the_prepared_direct_path() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("shared frame storage and compositor");
    let zmod = read_source(root.join("crates/deadsync-notefield/src/hud.rs"))
        .expect("canonical ZMod HUD composer should be readable");
    let hud = read_source(root.join("crates/deadsync-notefield/src/frame_hud.rs"))
        .expect("canonical HUD-frame composer should be readable");

    let theme_zmod = read_source(root.join(
        "crates/deadsync-assets/src/gameplay_presentation/field_zmod.rs",
    ))
    .expect("Simply Love ZMod adapter should be readable");
    let prewarm = read_source(root.join(
        "crates/deadsync-assets/src/gameplay_presentation/field_prewarm.rs",
    ))
    .expect("Simply Love notefield prewarm policy should be readable");

    assert!(zmod.contains("draws.push(FlatDraw::PreparedInline(FlatPreparedInline {"));
    assert!(zmod.contains("fn emit_counter_hud("));
    assert!(zmod.contains("Some(TextContent::FrameInline { .. })"));
    assert!(zmod.contains("actors.push(hud_text_actor(style, font, entry));"));
    assert!(hud.contains("compose_counter_hud("));
    assert!(hud.contains("compose_mini_indicator("));
    assert!(playback.contains("const ZMOD_HUD_FLAT_DRAW_CAPACITY: usize"));
    assert!(playback.contains("+ ZMOD_HUD_FLAT_DRAW_CAPACITY"));
    assert!(theme_zmod.contains(".with_frame_inline_slot(FRAME_TEXT_MINI_BASE"));
    assert!(prewarm.contains("prewarm_prepared_inline_text_slot("));
    assert!(prewarm.contains("FRAME_TEXT_MINI_BASE + player as u8"));
    assert!(prewarm.contains("TextAlign::Left"));
    assert!(!prewarm.contains("prewarm_frame_inline_text_slot("));
}

#[test]
fn simply_love_note_layers_use_canonical_notefield_owner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let canonical = read_source(root.join("crates/deadsync-notefield/src/notes.rs"))
        .expect("canonical note composer should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");

    for definition in ["struct NoteLayerRequest", "fn compose_flat_note_layer"] {
        assert!(
            canonical.contains(definition),
            "canonical note-layer owner is missing {definition}"
        );
    }
    for delegation in ["NoteLayerRequest {", "compose_flat_note_layer("] {
        assert!(
            field.contains(delegation),
            "canonical field frame must delegate note-layer composition through {delegation}"
        );
        assert!(
            !theme.contains(delegation),
            "Simply Love must not import low-level note-layer API {delegation}"
        );
    }
    for retired_public_seam in [
        "struct NoteGlowRequest",
        "fn compose_note_glow",
        "fn compose_note_layer",
    ] {
        assert!(
            !canonical.contains(retired_public_seam),
            "canonical notefield still exports transitional seam {retired_public_seam}"
        );
    }
    for old_definition in [
        "struct NoteGlowDraw",
        "fn push_note_glow_actor",
        "compose_note_glow(",
        "noteskin_model_actor_from_draw_cached",
    ] {
        assert!(
            !theme.contains(old_definition),
            "Simply Love reintroduced canonical note-layer emission {old_definition}"
        );
    }
    for concrete in ["deadsync_assets", "TextureKeyHandle", "texture_key_handle"] {
        assert!(
            !canonical.contains(concrete),
            "canonical note-layer composition imports concrete asset token {concrete}"
        );
    }
}

#[test]
fn simply_love_mine_layers_use_canonical_notefield_owner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let canonical = read_source(root.join("crates/deadsync-notefield/src/notes.rs"))
        .expect("canonical note composer should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");
    let contract = read_source(root.join("crates/deadsync-noteskin/src/sprite.rs"))
        .expect("noteskin slot contract should be readable");
    let assets = read_source(root.join("crates/deadsync-assets/src/noteskin/texture.rs"))
        .expect("asset-backed noteskin slot should be readable");

    for definition in ["struct MineLayerRequest", "fn compose_flat_mine_layers"] {
        assert!(
            canonical.contains(definition),
            "canonical mine-layer owner is missing {definition}"
        );
    }
    for delegation in ["MineLayerRequest {", "compose_flat_mine_layers("] {
        assert!(
            field.contains(delegation),
            "canonical field frame must delegate mine-layer composition through {delegation}"
        );
        assert!(
            !theme.contains(delegation),
            "Simply Love must not import low-level mine-layer API {delegation}"
        );
    }
    assert!(
        !theme.contains(".source.frame_count()"),
        "Simply Love must not inspect concrete mine sprite sources"
    );
    assert!(contract.contains("fn frame_count(&self) -> usize"));
    assert!(assets.contains("self.source.frame_count()"));
    for concrete in ["deadsync_assets", "TextureKeyHandle", "texture_key_handle"] {
        assert!(
            !canonical.contains(concrete),
            "canonical mine-layer composition imports concrete asset token {concrete}"
        );
    }
}

#[test]
fn simply_love_explosion_layers_use_canonical_notefield_owner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let canonical = read_source(root.join("crates/deadsync-notefield/src/explosions.rs"))
        .expect("canonical explosion composer should be readable");
    let frame = read_source(root.join("crates/deadsync-notefield/src/frame_feedback.rs"))
        .expect("canonical feedback-frame composer should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");
    let contract = read_source(root.join("crates/deadsync-noteskin/src/sprite.rs"))
        .expect("noteskin slot contract should be readable");
    let assets = read_source(root.join("crates/deadsync-assets/src/noteskin/texture.rs"))
        .expect("asset-backed noteskin slot should be readable");

    for definition in [
        "pub(crate) enum ExplosionRotation",
        "pub(crate) struct ExplosionComposeRequest",
        "pub(crate) fn compose_explosion_layers",
    ] {
        assert!(
            canonical.contains(definition),
            "canonical explosion owner is missing {definition}"
        );
    }
    for delegation in [
        "ExplosionComposeRequest {",
        "ExplosionRotation::Tap",
        "ExplosionRotation::Mine",
        "compose_explosion_layers(",
    ] {
        assert!(
            frame.contains(delegation),
            "canonical feedback frame must delegate explosion composition through {delegation}"
        );
    }
    assert!(!theme.contains("notefield_scratch.compose("));
    assert!(field.contains("NotefieldFieldFrameView {"));
    assert!(field.contains("NotefieldFeedbackFrameView::from_gameplay("));
    assert!(!theme.contains("compose_notefield_field("));
    assert!(field.contains("compose_notefield_feedback("));
    assert!(!theme.contains("compose_notefield_feedback("));
    for low_level in [
        "ExplosionComposeRequest",
        "ExplosionRotation",
        "compose_explosion_layers(",
    ] {
        assert!(
            !theme.contains(low_level),
            "Simply Love still imports low-level explosion API {low_level}"
        );
    }
    for old_emission in [
        "layer.animation.state_at",
        "glow_strength",
        ".source.is_beat_based()",
    ] {
        assert!(
            !theme.contains(old_emission),
            "Simply Love reintroduced explosion actor logic {old_emission}"
        );
    }
    assert!(contract.contains("fn animation_is_beat_based(&self) -> bool"));
    assert!(assets.contains("self.source.is_beat_based()"));
    for concrete in ["deadsync_assets", "TextureKeyHandle", "texture_key_handle"] {
        assert!(
            !canonical.contains(concrete) && !frame.contains(concrete),
            "canonical explosion composition imports concrete asset token {concrete}"
        );
    }
}

#[test]
fn simply_love_hold_body_caps_use_canonical_notefield_owner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let canonical = read_source(root.join("crates/deadsync-notefield/src/holds.rs"))
        .expect("canonical hold composer should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");

    for definition in [
        "struct HoldPathSample",
        "struct HoldBodyCapRequest",
        "fn compose_hold_body_caps",
    ] {
        assert!(
            canonical.contains(definition),
            "canonical hold body/cap owner is missing {definition}"
        );
    }
    for delegation in [
        "HoldPathSample {",
        "HoldBodyCapRequest {",
        "compose_hold_body_caps(",
    ] {
        assert!(
            field.contains(delegation),
            "canonical field frame must delegate hold body/cap composition through {delegation}"
        );
        assert!(
            !theme.contains(delegation),
            "Simply Love must not import low-level hold body/cap API {delegation}"
        );
    }
    for old_emission in [
        "actors.push(act!(sprite(",
        "actors.push(hold_strip_actor(",
        "actors.push(hold_strip_glow_actor(",
        "clipped_hold_body_bounds(",
        "hold_strip_row_3d(",
        "hold_tail_cap_bounds(",
        "bottom_cap_uv_window(",
    ] {
        assert!(
            !theme.contains(old_emission),
            "Simply Love reintroduced hold actor logic {old_emission}"
        );
    }
    for concrete in ["deadsync_assets", "TextureKeyHandle", "texture_key_handle"] {
        assert!(
            !canonical.contains(concrete),
            "canonical hold composition imports concrete asset token {concrete}"
        );
    }
}

#[test]
fn canonical_notefield_crate_root_facade_is_explicit() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = read_source(root.join("crates/deadsync-notefield/src/lib.rs"))
        .expect("canonical notefield crate root should be readable");
    let glob_exports = source
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            (line.starts_with("pub use ") || line.starts_with("pub(crate) use "))
                && line.contains("::*")
        })
        .collect::<Vec<_>>();

    assert!(
        glob_exports.is_empty(),
        "canonical notefield crate root must list its facade explicitly: {glob_exports:?}"
    );
    for facade in [
        "pub use actor_builder::{",
        "pub use compose::{",
        "pub use field_frame::{",
        "pub use frame_hud::{",
        "pub use measure_lines::MeasureLineMode;",
        "pub use noteskin_model::{",
        "pub use placement::{",
    ] {
        assert!(
            source.contains(facade),
            "canonical notefield crate root is missing explicit facade group {facade}"
        );
    }
    assert!(
        !source.contains("pub mod "),
        "canonical notefield implementation modules must stay private"
    );
}

#[test]
fn canonical_notefield_public_symbols_match_allowlist() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = read_source(root.join("crates/deadsync-notefield/src/lib.rs"))
        .expect("canonical notefield crate root should be readable");
    let mut statements = Vec::new();
    let mut statement = String::new();

    for line in source.lines().map(str::trim) {
        if statement.is_empty() {
            if !line.starts_with("pub use ") {
                continue;
            }
        } else {
            statement.push(' ');
        }
        statement.push_str(line);
        if line.ends_with(';') {
            statements.push(std::mem::take(&mut statement));
        }
    }
    assert!(statement.is_empty(), "unterminated public use statement");

    let mut actual = Vec::new();
    for statement in statements {
        let body = statement
            .strip_prefix("pub use ")
            .and_then(|body| body.strip_suffix(';'))
            .expect("collected statement should be a public use");
        if let Some(open) = body.find("::{") {
            let items = body[open + 3..]
                .strip_suffix('}')
                .expect("grouped public use should close its item list");
            actual.extend(
                items
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned),
            );
        } else {
            actual.push(
                body.rsplit("::")
                    .next()
                    .expect("public use should contain a symbol")
                    .trim()
                    .to_owned(),
            );
        }
    }

    let mut expected = [
        "BrokenRunLookup",
        "BuiltNotefield",
        "CapturedActorScratch",
        "CapturedActorSource",
        "clamp_rounded_i16",
        "ComboHudFrame",
        "ComboMilestoneAssets",
        "ComboMilestoneSprite",
        "COLUMN_COUNTDOWN_SLOTS_PER_PLAYER",
        "COUNTER_TEXT_SLOTS_PER_PLAYER",
        "compose_notefield_field",
        "compose_notefield_hud",
        "CounterHudFrame",
        "DISPLAY_TURN_BLENDER",
        "DISPLAY_TURN_LEFT",
        "DISPLAY_TURN_LR_MIRROR",
        "DISPLAY_TURN_MIRROR",
        "DISPLAY_TURN_RANDOM",
        "DISPLAY_TURN_RIGHT",
        "DISPLAY_TURN_SHUFFLE",
        "DISPLAY_TURN_UD_MIRROR",
        "EDIT_MEASURE_TEXT_SLOTS_PER_PLAYER",
        "error_bar_boundaries_s",
        "ERROR_BAR_TEXT_SLOTS_PER_PLAYER",
        "ErrorBarHudFrame",
        "ErrorBarModes",
        "FieldLayout",
        "FieldPlacement",
        "gameplay_mods_text",
        "ghost_mini_indicator_output",
        "GameplayModsAttackMode",
        "GameplayModsTextParams",
        "HoldEmitterState",
        "HoldMeshScratch",
        "HoldMeshScratchStats",
        "HudActorTransform",
        "HudLayoutYs",
        "IndicatorSprite",
        "JudgmentHudFrame",
        "LayoutMiniIndicatorPosition",
        "MEASURE_COUNTER_LOOKAHEAD_MAX",
        "MeasureCounterOptions",
        "MeasureLineMode",
        "MiniHudFrame",
        "MiniIndicatorColorStyle",
        "MiniIndicatorMode",
        "MiniIndicatorProgress",
        "MiniIndicatorScoreType",
        "MiniIndicatorSize",
        "MiniIndicatorSubtractiveDisplay",
        "mod_percent_key",
        "ModelMeshCache",
        "ModelMeshCacheStats",
        "NotefieldCameraCache",
        "NotefieldCameraCacheStats",
        "NotefieldChartView",
        "NotefieldComposeRequest",
        "NotefieldFeedbackFrameView",
        "NotefieldFieldFrameView",
        "NotefieldFieldResult",
        "NotefieldFieldScratch",
        "NotefieldFramePlan",
        "NotefieldGeometry",
        "NotefieldHudComposeResult",
        "NotefieldHudFrameView",
        "NotefieldHudParts",
        "NotefieldLaneFeedback",
        "NotefieldNoteskinView",
        "NotefieldOptions",
        "NotefieldSettings",
        "NotefieldSongLuaView",
        "NotefieldVisualState",
        "NoteskinFrameCacheStats",
        "noteskin_model_depth",
        "noteskin_model_actor",
        "noteskin_model_actor_from_draw",
        "noteskin_model_actor_from_draw_cached",
        "noteskin_model_actor_from_draw_depth_sorted_affine_cached_geometry",
        "offset_center",
        "prepare_notefield",
        "PreparedNotefield",
        "PreparedNotefieldNotes",
        "ProxyCaptureRequests",
        "quantize_centi_i32",
        "quantize_centi_u32",
        "resolve_notefield_motion",
        "ScrollTravel",
        "song_lua_note_model_draw",
        "song_lua_player_skew_x_matrix",
        "song_lua_player_skew_y_matrix",
        "song_lua_player_transform_matrix",
        "song_lua_screen_matrix_to_world",
        "SongLuaPlayerPosition",
        "SongLuaPlayerTransformRequest",
        "StreamProgressLookup",
        "TapJudgmentAnimation",
        "TapJudgmentHudFrame",
        "TapJudgmentSprite",
        "TimingLabelStyle",
        "TimingSegmentLabel",
        "TornadoBounds",
        "ViewOverride",
        "actor_from_flat_draw",
        "zmod_broken_run_end",
        "zmod_combo_quint_active",
        "zmod_mini_indicator_output",
        "zmod_mini_indicator_zoom",
        "zmod_percent_from_points",
        "zmod_resolved_combo_color",
        "zmod_resolved_mini_indicator_mode",
        "zmod_static_combo_color",
        "zmod_target_score_missed",
        "ZmodComboColorParams",
        "ZmodComboColorStyle",
        "ZmodLayoutParams",
        "ZmodLayoutYs",
        "ZmodMeasureCounterText",
        "ZmodMiniIndicatorOutput",
        "ZmodMiniIndicatorParams",
        "ZmodMiniIndicatorText",
    ]
    .map(str::to_owned)
    .to_vec();

    let actual_len = actual.len();
    actual.sort_unstable();
    actual.dedup();
    assert_eq!(
        actual.len(),
        actual_len,
        "canonical notefield public facade contains duplicate symbols"
    );
    expected.sort_unstable();
    assert_eq!(
        actual, expected,
        "canonical notefield public facade changed"
    );
}

#[test]
fn canonical_notefield_keeps_internal_composition_helpers_crate_private() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (file, internal) in [
        ("actor_builder.rs", "struct NotefieldFramePlanRequest"),
        ("actor_builder.rs", "fn notefield_frame_plan"),
        ("noteskin_model.rs", "fn noteskin_model_flat_draw_cached"),
        ("placement.rs", "struct FieldLayoutRequest"),
        ("placement.rs", "fn field_layout"),
        ("placement.rs", "fn player_metric_y"),
        ("placement.rs", "fn notefield_camera"),
        ("placement.rs", "fn combo_actor_zoom"),
        ("placement.rs", "fn effective_mini_value"),
        ("placement.rs", "fn average_error_bar_mini_scale"),
        ("placement.rs", "fn hud_y"),
        ("placement.rs", "fn zmod_layout_ys"),
        ("placement.rs", "fn default_column_x"),
        ("placement.rs", "trait LaneColumnX"),
        ("placement.rs", "fn fill_lane_col_offsets"),
        ("transforms.rs", "struct NoteAlphaParams"),
        ("transforms.rs", "struct AccelYParams"),
        ("transforms.rs", "struct NoteXParams"),
        ("transforms.rs", "struct VisualEffectParams"),
        ("transforms.rs", "fn sm_scale"),
        ("transforms.rs", "fn quantize_step"),
        ("transforms.rs", "fn beat_factor"),
        ("transforms.rs", "fn mod_divisor"),
        ("transforms.rs", "fn apply_accel_y_with_peak"),
        ("transforms.rs", "fn apply_accel_y"),
        ("transforms.rs", "fn itg_actor_rotation_z"),
        ("transforms.rs", "fn visual_hold_body_needs_z_buffer"),
        ("transforms.rs", "fn visual_use_legacy_hold_sprites"),
        ("transforms.rs", "fn visual_tiny_zoom"),
        ("transforms.rs", "fn visual_pulse_active"),
        ("transforms.rs", "fn visual_pulse_inner_zoom"),
        ("transforms.rs", "fn visual_pulse_zoom_for_y"),
        ("transforms.rs", "fn visual_arrow_effect_zoom"),
        ("transforms.rs", "fn visual_dizzy_rotation_deg"),
        ("transforms.rs", "fn visual_note_rotation_z"),
        ("transforms.rs", "fn visual_effect_params_for_col"),
        ("transforms.rs", "fn smoothstep01"),
        ("transforms.rs", "fn compute_invert_distances"),
        ("transforms.rs", "fn compute_tornado_bounds"),
        ("transforms.rs", "fn tipsy_y_extra"),
        ("transforms.rs", "fn beat_wave_offset"),
        ("transforms.rs", "fn drunk_x_extra"),
        ("transforms.rs", "fn tornado_x_extra"),
        ("transforms.rs", "fn note_x_extra"),
        ("transforms.rs", "fn note_x_offset"),
        ("transforms.rs", "fn appearance_note_alpha"),
        ("transforms.rs", "fn appearance_note_glow"),
        ("transforms.rs", "fn appearance_note_actor_alpha"),
        ("transforms.rs", "fn appearance_needs_rows"),
        ("transforms.rs", "fn tiny_spacing_scale"),
        ("transforms.rs", "fn note_world_z_cached"),
        ("transforms.rs", "fn visual_confusion_rotation_deg"),
        ("transforms.rs", "fn gameplay_visual_effect_params"),
        ("transforms.rs", "fn move_col_extra"),
        ("notes.rs", "struct ScrollTravelRequest"),
        ("notes.rs", "fn scroll_travel"),
        ("notes.rs", "const fn mine_hides_after_resolution"),
        ("receptors.rs", "fn hold_indicator_column_x"),
        ("receptors.rs", "struct ReceptorDrawRequest"),
        ("receptors.rs", "struct ReceptorPress"),
        ("receptors.rs", "fn compose_receptor_draws"),
        ("receptors.rs", "fn receptor_row_center"),
        ("feedback.rs", "struct ColumnFeedbackRequest"),
        ("feedback.rs", "struct JudgmentTiltParams"),
        ("feedback.rs", "struct TapJudgmentRowsParams"),
        ("feedback.rs", "fn compose_column_feedback"),
        ("feedback.rs", "fn judgment_tilt_rotation_deg"),
        ("feedback.rs", "fn judgment_actor_zoom"),
        ("feedback.rs", "fn tap_judgment_rows"),
        ("feedback.rs", "const fn hold_glow_color"),
        ("explosions.rs", "enum ExplosionRotation"),
        ("explosions.rs", "struct ExplosionComposeRequest"),
        ("explosions.rs", "fn compose_explosion_layers"),
        ("measure_actors.rs", "fn append_edit_measure_number"),
        ("measure_actors.rs", "fn append_beat_bar"),
        ("measure_actors.rs", "fn append_cue_bar"),
        ("measure_lines.rs", "fn edit_bar_candidate_step_rows"),
        ("measure_lines.rs", "fn edit_bar_scroll_speed"),
        ("measure_lines.rs", "fn beat_scroll_travel"),
        ("measure_lines.rs", "fn edit_beat_scroll_travel"),
        ("measure_lines.rs", "fn scaled_edit_bar_alpha"),
        ("mini_indicator.rs", "fn zmod_measure_counter_text"),
        ("mini_indicator.rs", "fn zmod_broken_run_counter_text"),
        ("mini_indicator.rs", "fn zmod_subtractive_points"),
        ("mini_indicator.rs", "fn zmod_rival_color"),
        ("mini_indicator.rs", "fn zmod_pacemaker_color"),
        ("mini_indicator.rs", "fn zmod_stream_prog_color"),
        ("mini_indicator.rs", "fn zmod_combo_glow_color"),
        ("mini_indicator.rs", "fn zmod_combo_glow_pair"),
        ("mini_indicator.rs", "fn zmod_combo_solid_color"),
        ("mini_indicator.rs", "fn zmod_indicator_default_color"),
        ("mini_indicator.rs", "fn zmod_indicator_detailed_color"),
        ("mini_indicator.rs", "fn zmod_combo_rainbow_color"),
        ("holds.rs", "fn scale_effect_size"),
        ("holds.rs", "fn hold_strip_row_3d"),
        ("holds.rs", "fn scale_sprite_to_arrow"),
        ("holds.rs", "fn song_time_ns_to_seconds"),
        ("holds.rs", "fn bottom_cap_uv_window"),
        ("holds.rs", "fn song_time_ns_delta_seconds"),
        ("error_bar.rs", "fn error_bar_text_scalable_zoom"),
    ] {
        let source = read_source(root.join("crates/deadsync-notefield/src").join(file))
            .unwrap_or_else(|_| panic!("canonical notefield source {file} should be readable"));
        assert!(
            source.contains(&format!("pub(crate) {internal}")),
            "canonical helper {internal} in {file} should stay crate-private"
        );
        assert!(
            !source.contains(&format!("pub {internal}")),
            "canonical helper {internal} in {file} leaked into the theme API"
        );
    }
}

#[test]
fn song_playback_transforms_use_canonical_notefield_owner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"))
            .expect("Simply Love gameplay bridge should be readable");
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("shared playback should be readable");
    let canonical = read_source(root.join("crates/deadsync-notefield/src/song_lua.rs"))
        .expect("canonical Song Lua notefield transforms should be readable");

    for definition in [
        "pub const fn song_lua_player_skew_x_matrix",
        "pub const fn song_lua_player_skew_y_matrix",
        "pub rotation_y_deg: f32",
        "pub fn song_lua_player_transform_matrix",
    ] {
        assert!(
            canonical.contains(definition),
            "canonical Song Lua notefield owner is missing {definition}"
        );
    }

    for forbidden_definition in [
        "fn song_lua_player_skew_x_matrix",
        "fn song_lua_player_skew_y_matrix",
        "fn song_lua_fold_x_around_pivot",
        "fn song_lua_player_y_fold_actor",
        "fn song_lua_player_transform_matrix",
    ] {
        assert!(
            !theme.contains(forbidden_definition),
            "Simply Love reintroduced canonical Song Lua transform {forbidden_definition}"
        );
    }

    for delegation in [
        "song_lua_player_skew_x_matrix(skew_x)",
        "song_lua_player_skew_y_matrix(skew_y)",
        "rotation_y_deg: transform.rotation_y",
        "song_lua_player_transform_matrix(SongLuaPlayerTransformRequest",
    ] {
        assert!(
            playback.contains(delegation),
            "Shared playback must delegate Song Lua notefield transforms through {delegation}"
        );
    }

    for hidden_global in ["screen_width()", "screen_height()", "screen_center_y()"] {
        assert!(
            !canonical.contains(hidden_global),
            "canonical Song Lua transforms must receive metrics instead of reading {hidden_global}"
        );
    }
    for forbidden_asset_type in ["SpriteSlot", "ModelMeshCache"] {
        assert!(
            !canonical.contains(forbidden_asset_type),
            "canonical Song Lua transforms must stay independent of {forbidden_asset_type}"
        );
    }
}

#[test]
fn canonical_notefield_owns_hold_entry_planning() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let theme = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let canonical = read_source(root.join("crates/deadsync-notefield/src/holds.rs"))
        .expect("canonical hold planner should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composer should be readable");

    for definition in [
        "struct HoldEntryPlanRequest",
        "struct HoldEntryPlan",
        "fn hold_entry_head_beat",
        "fn hold_entry_plan",
        "fn preferred_hold_visual",
    ] {
        assert!(
            canonical.contains(definition),
            "canonical hold owner is missing {definition}"
        );
    }
    for delegation in [
        "HoldEntryPlanRequest {",
        "hold_entry_head_beat(",
        "hold_entry_plan(",
    ] {
        assert!(
            field.contains(delegation),
            "canonical field frame must delegate hold planning through {delegation}"
        );
        assert!(
            !theme.contains(delegation),
            "Simply Love must not import low-level hold-planning API {delegation}"
        );
    }
    for forbidden in [
        "deadsync_assets",
        "SpriteSlot",
        "ModelMeshCache",
        "noteskin_model_actor_from_draw",
    ] {
        assert!(
            !canonical.contains(forbidden),
            "canonical hold planner must not own asset/model adapter token {forbidden}"
        );
    }

    for old_algorithm in [
        "let mut hold_start_y = if lane_reverse",
        "let mut hold_end_y = if lane_reverse",
        "let hold_color_scale = let_go_gray",
        "std::mem::swap(&mut top_cap_slot",
        "let head_layers = if use_active",
        "let head_slot = if head_layers.is_none()",
        "let Some(body_slot) = if use_active",
    ] {
        assert!(
            !theme.contains(old_algorithm),
            "Simply Love reintroduced canonical hold planning token {old_algorithm}"
        );
    }
}

#[test]
fn noteskin_model_cache_and_actors_use_canonical_notefield_owner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonical_path = root.join("crates/deadsync-notefield/src/noteskin_model.rs");
    let canonical = read_source(&canonical_path)
        .expect("canonical noteskin model owner should be readable");
    let notefield_lib = read_source(root.join("crates/deadsync-notefield/src/lib.rs"))
        .expect("notefield exports should be readable");
    let notefield_manifest = read_source(root.join("crates/deadsync-notefield/Cargo.toml"))
        .expect("notefield manifest should be readable");
    let old_theme_path = root
        .join("crates/deadsync-theme-simply-love/src/screens/components/shared/noteskin_model.rs");
    let shared_mod = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/components/shared/mod.rs"),
    )
    .expect("Simply Love shared module should be readable");

    assert!(canonical_path.is_file());
    assert!(!old_theme_path.exists());
    assert!(!shared_mod.contains("noteskin_model"));
    assert!(notefield_lib.contains("mod noteskin_model;"));
    assert!(notefield_lib.contains("pub use noteskin_model::{"));
    assert!(!notefield_manifest.contains("twox-hash"));
    assert!(canonical.contains("fn hashed_model_cache_key(stable_id: u64) -> TMeshCacheKey"));
    assert!(canonical.contains("let geom_cache_key = hashed_model_cache_key(stable_id)"));
    assert!(!notefield_manifest.contains("deadsync-assets"));

    for definition in [
        "pub struct ModelMeshCacheStats",
        "pub struct ModelMeshCache",
        "pub fn noteskin_model_actor_from_draw",
        "pub fn noteskin_model_actor_from_draw_depth_sorted_affine_cached_geometry",
        "pub fn noteskin_model_actor",
    ] {
        assert!(
            canonical.contains(definition),
            "canonical noteskin model owner is missing {definition}"
        );
    }
    assert!(canonical.contains("pub fn noteskin_model_actor_from_draw_cached"));
    assert!(canonical.contains("pub(crate) fn noteskin_model_flat_draw_cached"));
    assert!(!canonical.contains("pub fn noteskin_model_flat_draw_cached"));
    let note_composer = read_source(root.join("crates/deadsync-notefield/src/notes.rs"))
        .expect("canonical note composer should be readable");
    assert!(note_composer.contains("noteskin_model_flat_draw_cached"));
    for forbidden in ["deadsync_assets", "SpriteSlot", "texture_key_handle()"] {
        assert!(
            !canonical.contains(forbidden),
            "canonical noteskin model owner imports concrete asset token {forbidden}"
        );
    }

    let call_sites = [
        (
            "crates/deadsync-theme-simply-love/src/screens/components/evaluation/pane_column.rs",
            "noteskin_model_actor",
        ),
        (
            "crates/deadsync-theme-simply-love/src/screens/components/shared/profile_boxes.rs",
            "noteskin_model_actor",
        ),
        (
            "crates/deadsync-theme-simply-love/src/screens/components/shared/technique_bg.rs",
            "noteskin_model_actor_from_draw_depth_sorted_affine_cached_geometry",
        ),
        (
            "crates/deadsync-song-lua/src/playback.rs",
            "noteskin_model_actor_from_draw",
        ),
        (
            "crates/deadsync-theme-simply-love/src/screens/components/shared/noteskin_draw.rs",
            "noteskin_model_actor_from_draw",
        ),
    ];
    for (path, symbol) in call_sites {
        let source = read_source(root.join(path)).expect("call site should be readable");
        assert!(source.contains("deadsync_notefield"));
        assert!(
            source.contains(symbol),
            "{path} must import canonical model API {symbol}"
        );
    }

    let forbidden_definitions = [
        "struct ModelMeshCacheKey",
        "fn model_draw_transform",
        "fn model_affine_transform",
        "fn sm_rotation_xyz",
        "fn actor_from_vertices",
        "fn noteskin_model_actor",
    ];
    let theme_src = root.join("crates/deadsync-theme-simply-love/src");
    for file in rust_files(&theme_src) {
        let source = read_source(&file).expect("theme source should be readable");
        for definition in forbidden_definitions {
            assert!(
                !source.contains(definition),
                "{} redefines canonical noteskin model token {definition}",
                rel_path(&root, &file)
            );
        }
    }
}

#[test]
fn noteskin_slot_contract_stays_renderer_neutral_and_asset_backed() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract = read_source(root.join("crates/deadsync-noteskin/src/sprite.rs"))
        .expect("noteskin slot contract should be readable");
    let assets = read_source(root.join("crates/deadsync-assets/src/noteskin/texture.rs"))
        .expect("asset-backed noteskin slots should be readable");
    let canonical =
        read_source(root.join("crates/deadsync-notefield/src/noteskin_model.rs"))
            .expect("canonical noteskin model owner should be readable");

    for definition in [
        "pub trait NoteskinSlot: Sized",
        "fn sprite_def(&self)",
        "fn source_size(&self)",
        "fn size(&self)",
        "fn logical_size(&self)",
        "fn texture_key_shared(&self)",
        "fn model(&self)",
        "fn frame_index(&self",
        "fn frame_index_from_phase(&self",
        "fn uv_for_frame_at(&self",
        "fn model_draw_at(&self",
        "fn model_glow_with_draw(",
        "fn model_uv_params(&self",
        "pub fn model_vertex_for_sprite",
    ] {
        assert!(
            contract.contains(definition),
            "renderer-neutral noteskin contract is missing {definition}"
        );
    }

    for implementation in [
        "impl NoteskinSlot for SpriteSlot",
        "SpriteSlot::texture_key_shared(self)",
        "SpriteSlot::model_draw_at(self, time, beat)",
        "pub fn texture_key_shared(&self)",
        "model_vertex_for_sprite(&slot.def, vertex)",
    ] {
        assert!(
            assets.contains(implementation),
            "asset-backed noteskin slot lost {implementation}"
        );
    }
    assert!(canonical.contains("S: NoteskinSlot"));
    assert!(canonical.contains("let def = slot.sprite_def();")
        && canonical.contains("model_vertex_for_sprite(def, vertex)"));
}

#[test]
fn field_metrics_are_shared() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonical = read_source(root.join("crates/deadsync-notefield/src/receptors.rs"))
        .expect("canonical receptor composition should be readable");
    let frame = read_source(root.join("crates/deadsync-notefield/src/frame_feedback.rs"))
        .expect("canonical feedback-frame composition should be readable");
    let field = read_source(root.join("crates/deadsync-notefield/src/field_frame.rs"))
        .expect("canonical field-frame composition should be readable");
    let song_lua = read_source(root.join("crates/deadsync-notefield/src/song_lua.rs"))
        .expect("canonical song Lua presentation should be readable");
    let contract = read_source(root.join("crates/deadsync-core/src/hud_style.rs"))
        .expect("game-owned HUD contract should be readable");
    let theme_style =
        read_source(root.join("crates/deadsync-assets/src/gameplay_presentation/field_style.rs"))
            .expect("Simply Love notefield style should be readable");
    let theme = read_source(root.join(
        "crates/deadsync-theme-simply-love/src/screens/components/gameplay/notefield/mod.rs",
    ))
    .expect("Simply Love notefield adapter should be readable");
    let manifest = read_source(root.join("crates/deadsync-notefield/Cargo.toml"))
        .expect("canonical notefield manifest should be readable");
    let metrics = read_source(root.join("crates/deadsync-notefield/src/style.rs"))
        .expect("canonical field metrics should be readable");
    let placement = read_source(root.join("crates/deadsync-notefield/src/placement.rs"))
        .expect("canonical field placement should be readable");
    let gameplay_metrics = read_source(root.join("crates/deadsync-gameplay/src/song_lua_windows.rs"))
        .expect("shared gameplay field placement should be readable");
    let lua_context = read_source(root.join("crates/deadsync-assets/src/song_lua/context.rs"))
        .expect("song Lua context should be readable");
    let compose = read_source(root.join("crates/deadsync-notefield/src/compose.rs"))
        .expect("canonical composition contract should be readable");
    let playback = read_source(root.join("crates/deadsync-song-lua/src/playback.rs"))
        .expect("game field composition should be readable");
    let native = read_source(root.join("crates/deadsync-song-lua/src/playback/native.rs"))
        .expect("native field composition should be readable");

    for token in [
        "pub(crate) struct ReceptorDrawRequest",
        "pub(crate) struct ReceptorPress",
        "pub(crate) fn compose_receptor_draws",
        "S: NoteskinSlot",
        "F: Fn(&S) -> SpriteSource",
        "P: FnOnce() -> Option<ReceptorPress",
        "crate::style::RECEPTOR_Z",
        "crate::style::RECEPTOR_GLOW_Z",
        "crate::style::HOLD_EXPLOSION_Z",
    ] {
        assert!(
            canonical.contains(token),
            "canonical receptor owner is missing {token}"
        );
    }
    for forbidden in [
        "deadsync_assets",
        "SpriteSlot",
        "texture_key_handle",
        "deadsync_theme_simply_love",
        "deadsync_shell",
    ] {
        assert!(
            !canonical.contains(forbidden) && !frame.contains(forbidden),
            "canonical receptor owner imports concrete/runtime token {forbidden}"
        );
    }
    assert!(!manifest.contains("deadsync-theme-simply-love"));
    assert!(song_lua.contains("pub fn song_lua_note_model_draw"));
    assert!(!theme.contains("fn song_lua_note_model_draw"));

    assert!(contract.contains("pub struct NotefieldHudStyle"));
    assert!(compose.contains("pub hud_style: NotefieldHudStyle"));
    let compositor =
        production_source(&root.join("crates/deadsync-song-lua/src/gameplay_presentation.rs"));
    for handoff in [
        "let mut geometry = frame.geometry",
        "chart: frame.chart",
        "visual: frame.visual",
        "song_lua: frame.song_lua",
    ] {
        assert!(contains_rust(&compositor, handoff), "missing notefield handoff {handoff}");
    }
    let shared_hud = production_source(&root.join("crates/deadsync-assets/src/gameplay_presentation/field.rs"));
    assert!(contains_rust(&shared_hud, "frame.judgment_texture"));
    for resolved in [
        "resolve_notefield_motion(",
        "NotefieldChartView::from_gameplay(state, player)",
        "crate::judgment_texture_at(",
        "FieldFrame::new(state, player_idx, placement, view)",
    ] {
        assert!(contains_rust(&playback, resolved), "missing game input {resolved}");
    }
    assert!(contains_rust(&native, "FieldFrame::new(state, player, placement, view)"));
    for former_input_owner in [
        "NotefieldVisualState {",
        "NotefieldGeometry {",
        ".effective_scroll_speed_for_player(",
        ".notefield_column_scroll_dir(",
        ".gameplay_chart(player_idx)",
        "note_row_entry_indices",
        "resolve_notefield_motion(",
        "NotefieldChartView::from_gameplay(",
        ".song_lua_visuals(",
        "judgment_texture_at(",
    ] {
        assert!(
            !contains_rust(&theme, former_input_owner),
            "theme still reconstructs notefield input through {former_input_owner}"
        );
    }
    assert!(contains_rust(&compose, "let play_style = game.setup.session.play_style"));
    for removed in [
        "NotefieldStyle",
        "ReceptorStyle",
        "NotefieldActorStyle",
        "layout_width_min",
        "layout_width_max",
        "side_center_x_ratio",
        "receptor_normal_y",
        "receptor_reverse_y",
        "target_z",
        "press_glow_z",
        "hold_explosion_z",
        "hold_body_z",
        "hold_cap_z",
        "hold_glow_z",
        "tap_explosion_z",
        "mine_explosion_z",
        "note_z",
        "mine_core_size_ratio",
        "measure_line_overscan_y",
        "measure_line_z",
    ] {
        assert!(
            !contract.contains(removed) && !theme_style.contains(removed),
            "theme contract still controls canonical field metric {removed}"
        );
    }
    assert!(!canonical.contains("deadsync_theme"));
    assert!(!canonical.contains("pub style:"));
    for metric in ["RECEPTOR_NORMAL_Y", "RECEPTOR_REVERSE_Y"] {
        assert!(metrics.contains(&format!("pub(crate) const {metric}:")));
        assert!(placement.contains(&format!("crate::style::{metric}")));
    }
    assert!(gameplay_metrics.contains("pub fn gameplay_side_field_center_x("));
    for (owner, source) in [("notefield", &placement), ("Lua context", &lua_context)] {
        assert!(
            source.contains("deadsync_gameplay::gameplay_side_field_center_x("),
            "{owner} placement must use the shared native margin calculation"
        );
    }
    for obsolete in ["LAYOUT_WIDTH_MIN", "LAYOUT_WIDTH_MAX", "SIDE_CENTER_X_RATIO"] {
        assert!(
            !metrics.contains(obsolete) && !placement.contains(obsolete),
            "{obsolete} duplicates shared gameplay field placement"
        );
    }
    for metric in [
        "HOLD_BODY_Z",
        "HOLD_CAP_Z",
        "HOLD_GLOW_Z",
        "NOTE_Z",
        "MINE_CORE_SIZE_RATIO",
    ] {
        assert!(metrics.contains(&format!("pub(crate) const {metric}:")));
        assert!(field.contains(&format!("crate::style::{metric}")));
    }

    for token in [
        "pub struct NotefieldFeedbackFrameView",
        "pub struct NotefieldLaneFeedback",
        "fn compose_notefield_feedback",
        "compose_receptor_draws(",
        "ReceptorDrawRequest {",
        "ReceptorPress {",
        "crate::style::TAP_EXPLOSION_Z",
        "crate::style::MINE_EXPLOSION_Z",
    ] {
        assert!(
            frame.contains(token),
            "canonical feedback-frame owner is missing {token}"
        );
    }
    assert!(!theme.contains("notefield_scratch.compose("));
    assert!(contains_rust(&frame, "hold_emitter.update("));
    assert!(contains_rust(&frame, "game.receptor_glow_visual_for_col(col)"));
    for former_owner in [
        "NotefieldLaneFeedback {",
        "NotefieldFeedbackFrameView {",
        "NotefieldFieldFrameView {",
        "HoldEmitterState::",
        "active_hold_for_render(",
        "compose_notefield_field(",
    ] {
        assert!(!theme.contains(former_owner), "theme owns field feedback {former_owner}");
    }
    assert!(field.contains("compose_notefield_feedback("));
    assert!(!theme.contains("compose_notefield_feedback("));
    assert!(contains_rust(
        &compositor,
        "stage.noteskin_assets.actor_texture_source(slot, actor_resources, textures)",
    ));
    assert!(!theme.contains("slot.actor_texture_source("));
    assert!(frame.contains("visual.tiny"));
    let ordered_markers = [
        "compose_column_feedback(",
        "compose_receptor_draws(",
        "// Tap explosions are independent",
        "if let (Some(explosion), Some(mine_explosions))",
    ];
    let mut previous = 0;
    for marker in ordered_markers {
        let position = frame[previous..]
            .find(marker)
            .map(|offset| previous + offset)
            .unwrap_or_else(|| panic!("canonical feedback frame is missing {marker}"));
        previous = position + marker.len();
    }
    for low_level in [
        "compose_receptor_draws(",
        "ReceptorDrawRequest {",
        "ReceptorPress {",
        "compose_column_feedback(",
        "ColumnFeedbackRequest {",
    ] {
        assert!(
            !theme.contains(low_level),
            "Simply Love still imports low-level feedback API {low_level}"
        );
    }
}

fn count_download_protocol_game_facade_refs(text: &str, symbol: &str) -> usize {
    let module_alias = text.contains("use crate::game::online::downloads;")
        || text.contains("use deadsync::game::online::downloads;")
        || text.contains("use crate::game::online::downloads as downloads;")
        || text.contains("use deadsync::game::online::downloads as downloads;");

    count_token_refs(text, &format!("crate::game::online::downloads::{symbol}"))
        + count_token_refs(
            text,
            &format!("deadsync::game::online::downloads::{symbol}"),
        )
        + count_grouped_game_rule_uses(text, "use crate::game::online::downloads::{", symbol)
        + count_grouped_game_rule_uses(text, "use deadsync::game::online::downloads::{", symbol)
        + if module_alias {
            count_token_refs(text, &format!("downloads::{symbol}"))
        } else {
            0
        }
}

#[test]
fn shell_app_has_no_move_compatibility_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src");
    let lib = read_source(shell.join("lib.rs")).expect("shell facade should be readable");
    for token in [
        "extern crate self as deadsync_shell",
        "pub use deadlib_render as render",
        "pub(crate) use deadsync_profile_gameplay",
        "pub(crate) use deadsync_theme_simply_love",
        "pub(crate) mod config",
        "mod act_macro",
        "use act_macro::act",
    ] {
        assert!(
            !lib.contains(token),
            "deadsync-shell still carries app-move compatibility token {token}"
        );
    }

    let forbidden_app_tokens = [
        "use deadsync_shell::",
        "crate::assets::",
        "crate::config::",
        "crate::screens::",
        "use crate::act;",
        "act!",
    ];
    let mut failures = Vec::new();
    for file in rust_files(&shell.join("app")) {
        let text = read_source(&file).expect("shell app source should be readable");
        for token in forbidden_app_tokens {
            if text.contains(token) {
                failures.push(format!("{}: {token}", rel_path(&root, &file)));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "shell app must import owning crates and modules directly:\n{}",
        failures.join("\n")
    );
}

#[test]
fn shell_public_facade_does_not_grow_accidentally() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lib = read_source(root.join("crates/deadsync-shell/src/lib.rs"))
        .expect("shell facade should be readable");
    let public_lines: Vec<_> = lib
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("pub "))
        .collect();
    assert_eq!(
        public_lines,
        ["pub mod app;", "pub mod gameplay_entry;", "pub mod live_case;", "pub mod mounted_theme;"],
        "only startup, game preparation, theme mounts and the live-case CLI belong on the shell facade"
    );
}

#[test]
fn root_screen_tree_is_removed() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(
        !root.join("src/screens").exists(),
        "Simply Love screens must remain owned by deadsync-theme-simply-love"
    );
}

#[test]
fn course_type_is_owned_by_game_rules() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let rules = production_source(&root.join("crates/deadsync-rules/src/course.rs"));
    let rules_root = production_source(&root.join("crates/deadsync-rules/src/lib.rs"));
    let parser = production_source(&root.join("crates/deadsync-simfile/src/course.rs"));
    let theme = production_source(&root.join("crates/deadsync-theme/src/views.rs"));
    let selection = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/select_course.rs"),
    );
    let runtime = production_source(&root.join("crates/deadsync-gameplay/src/course_run.rs"));

    assert!(
        contains_rust(&rules_root, "pub mod course;")
            && contains_rust(
                &rules,
                "pub enum CourseType { #[default] Nonstop, Oni, Endless, Survival, }",
            ),
        "game rules must own the canonical course modes and Nonstop default"
    );
    assert!(
        contains_rust(&parser, "pub use deadsync_rules::course::CourseType;")
            && contains_rust(
                &theme,
                "pub use deadsync_rules::course::CourseType as CourseTypeView;",
            ),
        "parser and theme compatibility paths must reexport the same game-owned type"
    );
    assert!(
        contains_rust(&runtime, "use deadsync_rules::course::CourseType;")
            && contains_rust(&runtime, "pub course_type: CourseType,"),
        "the course runtime must refer directly to the canonical game rule"
    );
    for (name, source) in [
        ("parser", &parser),
        ("theme", &theme),
        ("selection", &selection),
        ("runtime", &runtime),
    ] {
        for duplicate in ["enum CourseType {", "enum CourseTypeView {"] {
            assert!(
                !contains_rust(source, duplicate),
                "{name} must not duplicate the game-owned course type with {duplicate}"
            );
        }
    }
    for variant in ["Nonstop", "Oni", "Endless", "Survival"] {
        let conversion = format!("course::CourseType::{variant} => CourseTypeView::{variant}");
        assert!(
            !contains_rust(&selection, &conversion),
            "course selection must not convert the canonical {variant} mode into a theme enum"
        );
    }
}

#[test]
fn course_life_selection_stays_in_gameplay() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let life = production_source(&root.join("crates/deadsync-gameplay/src/life.rs"));
    let course = production_source(&root.join("crates/deadsync-gameplay/src/course_run.rs"));
    for contract in [
        "pub struct CourseLifeStage<'a>",
        "pub song: &'a SongData",
        "pub steps_index: [usize; MAX_PLAYERS]",
        "pub gain_lives: i32",
        "pub gain_seconds: f32",
    ] {
        assert!(
            contains_rust(&life, contract),
            "gameplay course life selection must accept borrowed stage facts through {contract}"
        );
    }
    let selection = life
        .split_once("pub fn course_life_config(")
        .and_then(|(_, rest)| rest.split_once("pub enum CourseLifeState"))
        .map(|(body, _)| body)
        .expect("course life selection must live alongside gameplay's life state");
    assert!(
        contains_rust(selection, "mode: deadsync_rules::course::CourseType")
            && contains_rust(selection, "stage: Option<CourseLifeStage<'_>>")
            && contains_rust(selection, "-> [CourseLifeConfig; MAX_PLAYERS]"),
        "gameplay must select per-player life from the canonical mode and optional live stage"
    );
    let compact_selection: String = selection.chars().filter(|ch| !ch.is_whitespace()).collect();
    let reward_fallback = compact_selection
        .split_once("u32::try_from(stage.gain_lives).unwrap_or_else(")
        .and_then(|(_, rest)| rest.split_once("});"))
        .map(|(body, _)| body)
        .expect("negative gain_lives must retain a lazy chart-based reward fallback");
    assert!(
        contains_rust(
            reward_fallback,
            ".chart_for_steps_index(chart_type, stage.steps_index[player])",
        ) && compact_selection.matches("chart_for_steps_index(").count() == 1,
        "chart lookup must remain inside the negative reward fallback for each player's live index"
    );
    let initialization = life
        .split_once("pub fn init_course_life(")
        .and_then(|(_, rest)| rest.split_once("pub fn course_life_carry("))
        .map(|(body, _)| body)
        .expect("course life initialization boundary");
    assert!(
        contains_rust(selection, "gain_seconds: stage.gain_seconds")
            && !selection.contains("SURVIVAL_MIN_GAIN_SECONDS")
            && !contains_rust(selection, "gain_seconds.is_finite()")
            && contains_rust(initialization, "gain_seconds.is_finite()")
            && contains_rust(initialization, "gain_seconds.max(SURVIVAL_MIN_GAIN_SECONDS)"),
        "Survival gain must reach existing life initialization before normalization"
    );

    let adapter = course
        .split_once("pub fn life_config(")
        .and_then(|(_, rest)| rest.split_once("pub fn lead_in_timing("))
        .map(|(body, _)| body)
        .expect("course entry must expose life configuration");
    for fact in [
        "self.next_stage().map(|stage| CourseLifeStage {",
        "song: stage.song.as_ref()",
        "steps_index: stage.steps_index",
        "gain_lives: stage.gain_lives",
        "gain_seconds: stage.gain_seconds",
        "course_life_config(self.run.course_type, self.run.lives, stage, chart_type)",
    ] {
        assert!(
            contains_rust(adapter, fact),
            "course entry must delegate life selection using live stage facts through {fact}"
        );
    }
    for policy in [
        "CourseLifeConfig::",
        "CourseType::",
        "CourseTypeView::",
        "chart_for_steps_index",
        "u32::try_from",
        "Arc::",
        ".clone(",
    ] {
        assert!(
            !contains_rust(adapter, policy),
            "the borrowed course entry must not own life policy or cloning through {policy}"
        );
    }

    // App declares out-of-line test modules before its production methods.
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell application source should be readable");
    let screen_entry = app
        .split_once("fn handle_screen_entry_on_fade(")
        .and_then(|(_, rest)| rest.split_once("impl ApplicationHandler<UserEvent> for App {"))
        .map(|(body, _)| body)
        .expect("screen entry must prepare course life from its reload-adjusted entry view");
    let entry: String = screen_entry.chars().filter(|ch| !ch.is_whitespace()).collect();
    let borrowed = entry
        .find("letentry_course=course_run.map(|run|run.entry(lua_reload))")
        .expect("course life must consume the prepared entry view");
    let selected = entry
        .find("letcourse_life_config=entry_course.map_or(")
        .expect("course life must be selected from entry_course");
    let life_entry = entry[selected..]
        .split_once(");")
        .map(|(body, _)| body)
        .expect("course life selection call must complete in the entry scope");
    assert!(
        borrowed < selected && contains_rust(life_entry, "|entry| entry.life_config("),
        "life selection must use the entry course after applying Lua reload progress"
    );
}

#[test]
fn course_progress_policy_stays_in_gameplay() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let progress = production_source(&root.join("crates/deadsync-gameplay/src/course_progress.rs"));
    let course = production_source(&root.join("crates/deadsync-gameplay/src/course_run.rs"));
    let navigation = production_source(&root.join("crates/deadsync-shell/src/app/screen_nav.rs"));
    // App declares out-of-line test modules before its production methods.
    // Read the complete file and inspect the specific lifecycle scopes below.
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell application source should be readable");

    assert!(
        contains_rust(
            &progress,
            "pub struct CourseProgress { next_stage_index: usize, interrupted: bool, }",
        ),
        "the game must privately own the course cursor and interruption state"
    );
    for contract in [
        "pub enum CourseRenewal",
        "pub const fn has_next_stage(",
        "pub const fn stage_index(",
        "pub const fn is_finished(",
        "pub const fn for_entry(",
        "pub const fn finish_entry(",
        "pub const fn interrupt_loading(",
        "pub const fn can_append_endless_cycle(",
        "pub const fn renewal(",
        "pub const fn uses_next_stage_lead_in(",
    ] {
        assert!(
            contains_rust(&progress, contract),
            "course progress policy must remain game-owned through {contract}"
        );
    }
    for presentation in [
        "deadsync_theme",
        "deadsync_shell",
        "SimplyLove",
        "ThemeEffect",
        "CurrentScreen",
        "CourseTypeView",
    ] {
        assert!(
            !progress.contains(presentation),
            "course progress must consume scalar game facts, not {presentation}"
        );
    }
    assert!(
        course.contains("crate::course_progress::")
            && contains_rust(&course, "pub progress: CourseProgress")
            && !contains_rust(&course, "pub next_stage_index:")
            && !contains_rust(&course, "pub interrupted:"),
        "CourseRun must retain game metadata while delegating progress to its controller"
    );
    let wrappers = course
        .split_once("pub fn has_next_stage(")
        .and_then(|(_, rest)| rest.split_once("pub fn entry("))
        .map(|(body, _)| body)
        .expect("the game must expose course progress queries");
    for delegation in [
        "self.progress.has_next_stage(",
        "self.entry(false).next_stage()",
        "self.progress.is_finished(",
        "self.progress.renewal(",
    ] {
        assert!(
            contains_rust(wrappers, delegation),
            "the course runtime must use game-owned progress through {delegation}"
        );
    }
    let wrapper_facts: String = wrappers.chars().filter(|ch| !ch.is_whitespace()).collect();
    assert!(
        wrapper_facts.matches("self.stages.len()").count() == 3
            && wrapper_facts.matches("self.course_type==CourseType::Endless").count() == 3
            && !wrappers.contains("next_stage_index")
            && !wrappers.contains("interrupted"),
        "course availability, selection, completion and renewal must use live catalog facts"
    );
    let append = course
        .split_once("pub fn append_endless_cycle(")
        .and_then(|(_, rest)| rest.split_once("fn append_stages("))
        .map(|(body, _)| body)
        .expect("the game must own cycle authorization");
    assert!(
        contains_rust(append, ".can_append_endless_cycle(")
            && contains_rust(append, "selection.path != self.path")
            && !append.contains("course.interrupted"),
        "cycle loading must retain path validation and use game-owned append authorization"
    );

    let transition = navigation
        .split_once("fn resolve_course_stage_transition(")
        .and_then(|(_, rest)| rest.split_once("fn reject_missing_course_plan("))
        .map(|(body, _)| body)
        .expect("course renewal must remain before screen commitment");
    for decision in [
        "course.run.renewal()",
        "CourseRenewal::NotRequired",
        "CourseRenewal::AppendCycle",
        "CourseRenewal::InvalidCursor",
        "course.run.progress.interrupt()",
        "self.pending_song_lua_reload.is_some()",
    ] {
        assert!(
            contains_rust(transition, decision),
            "course entry must apply the game-owned renewal decision through {decision}"
        );
    }
    assert!(
        !transition.contains("next_stage_index")
            && !transition.contains("Ordering::")
            && !transition.contains("CourseTypeView::Endless")
            && !transition.contains("select_course_state"),
        "renewal must use the active run and its game-owned cursor"
    );
    let global_entry = navigation
        .split_once("pub(super) fn prepare_global_fade_entry(")
        .and_then(|(_, rest)| rest.split_once("pub(super) fn get_out_transition_for_route("))
        .map(|(body, _)| body)
        .expect("global screen entry boundary");
    let renewed = global_entry
        .find("self.resolve_course_stage_transition(prev, requested)")
        .expect("course renewal must run before screen entry");
    let committed = global_entry
        .find("self.commit_screen_change(target)")
        .expect("the resolved destination must be committed");
    assert!(
        renewed < committed,
        "renewal must resolve before the application commits its destination screen"
    );
    let finish = app
        .split_once("fn finish_gameplay_init(")
        .and_then(|(_, rest)| rest.split_once("fn poll_pending_gameplay_init("))
        .map(|(body, _)| body)
        .expect("successful gameplay initialization boundary");
    let entered = finish
        .find("crate::gameplay_runtime::enter(")
        .expect("gameplay must enter before advancing course progress");
    let advanced = finish
        .find(".finish_entry(")
        .expect("successful entry must delegate course advancement");
    assert!(
        entered < advanced && contains_rust(finish, ".finish_entry(finish.lua_reload)"),
        "course progress must advance only after successful entry, preserving reload semantics"
    );
    let failed_load = app
        .split_once("fn interrupt_course_loading(")
        .and_then(|(_, rest)| rest.split_once("pub(super) fn apply_window_focus_change("))
        .map(|(body, _)| body)
        .expect("course load-failure boundary");
    assert!(
        contains_rust(failed_load, ".run.progress.interrupt_loading(course.stage_summaries.len())")
            && !failed_load.contains("course.stage_summaries.is_empty()")
            && !failed_load.contains("course.interrupted"),
        "the game must decide whether recorded history permits course-loading interruption"
    );
    let screen_entry = app
        .split_once("fn handle_screen_entry_on_fade(")
        .and_then(|(_, rest)| rest.split_once("impl ApplicationHandler<UserEvent> for App {"))
        .map(|(body, _)| body)
        .expect("screen entry must prepare gameplay from a course entry view");
    assert!(
        contains_rust(&course, "progress: self.progress.for_entry(lua_reload)")
            && contains_rust(&course, "self.progress.stage_index(self.run.stages.len(),")
            && contains_rust(&course, "self.run.stages.get(index)")
            && contains_rust(&course, "self.progress.uses_next_stage_lead_in()")
            && contains_rust(screen_entry, "course_run.map(|run| run.entry(lua_reload))")
            && contains_rust(screen_entry, "entry_course.and_then(CourseEntry::lead_in_timing)")
            && !contains_rust(screen_entry, "course_run.clone()")
            && !contains_rust(&app, "course.run.progress ="),
        "entry must borrow the stages and use game-owned reload and lead-in policy"
    );
}

#[test]
fn evaluation_leaves_using_game_session_origin() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let game = production_source(&root.join("crates/deadsync-core/src/session_flow.rs"));
    let shell = root.join("crates/deadsync-shell/src");
    let app = read_source(shell.join("app/mod.rs")).expect("Evaluation entry source");
    let input = production_source(&shell.join("app/input_routing.rs"));
    let nav = production_source(&shell.join("app/screen_nav.rs"));
    let theme = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/evaluation.rs"),
    )
    .expect("Evaluation presentation source");
    assert!(game.contains("pub enum EvaluationOrigin"));
    assert!(game.contains("EvaluationOrigin::Course => screens.select_course"));
    assert!(app.contains("self.state.screens.evaluation_origin = if in_course_run"));
    assert!(app.contains("ThemeEffect::LeaveEvaluation =>"));
    assert!(input.contains("ActiveTheme::handle_evaluation_input("));
    assert!(contains_rust(
        &nav,
        "self.handle_navigation_action(evaluation_return_to(origin))",
    ));
    assert!(contains_rust(&theme, "if game_session { ThemeEffect::LeaveEvaluation }"));
    assert!(nav.contains("screens.stage_presentation.evaluation_departure()"));
    assert!(nav.contains("view.elapsed < exit.input_ready_seconds"));
    assert!(app.contains("(exit.push_overlay)(&mut actors, *elapsed)"));
    assert!(!app.contains(".return_to_course"));
    assert!(!app.contains(".auto_advance_seconds"));
}

#[test]
fn evaluation_lifecycle_uses_the_installed_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src/app");
    let app = read_source(shell.join("mod.rs")).expect("Evaluation entry source");
    let input = production_source(&shell.join("input_routing.rs"));
    let runtime = production_source(&shell.join("evaluation_views.rs"));
    let heart_rate = production_source(&shell.join("../heart_rate.rs"));
    assert!(app.contains("type EvaluationState = <ActiveTheme as ThemeEvaluation>::EvaluationState"));
    assert!(app.contains("evaluation_state: EvaluationState"));
    let draw = app.split_once("let departure_elapsed = match").unwrap().1
        .split_once("CurrentScreen::EvaluationSummary =>").unwrap().0;
    assert!(draw.contains("presentation.push_overview("));
    assert!(draw.contains("page.view("));
    assert!(draw.contains("ActiveTheme::push_evaluation_overlays("));
    let legacy = production_source(&root.join(
        "crates/deadsync-theme-simply-love/src/screens/evaluation/mount.rs",
    ));
    assert!(!legacy.contains("EvaluationOverviewPresentation"));
    let shared = production_source(&root.join("crates/deadsync-theme/src/evaluation.rs"));
    assert!(shared.contains("scores: Arc::clone(scores)"));
    let sounds = production_source(&root.join("crates/deadsync-assets/src/audio_folder.rs"));
    assert!(!sounds.contains("deadsync_config::runtime"));
    assert!(legacy.contains("SfxPaths::choose(custom_sounds_enabled)"));
    assert!(contains_rust(
        &app,
        "ActiveTheme::prepare_evaluation_audio(&mut self.state.screens.evaluation_state, failed, SimplyLoveVisualPolicyView::from_config(config), config.custom_sounds_enabled,"
    ));
    assert!(runtime.contains("view: EvaluationState"));
    for call in [
        "init_evaluation",
        "init_course_evaluation",
        "prepare_course_evaluation",
        "prepare_evaluation_audio",
        "resume_evaluation_page",
        "sync_evaluation_elapsed",
        "update_evaluation",
        "handle_evaluation_raw_key",
        "handle_evaluation_raw_pad",
        "push_evaluation_actors",
        "sync_evaluation_result_dialog",
    ] {
        assert!(app.contains(&format!("ActiveTheme::{call}(")), "missing {call}");
    }
    assert!(input.contains("ActiveTheme::evaluation_test_input_pane_active("));
    assert!(runtime.contains("chart_queries(self.state.screens.evaluation_stage.as_ref())"));
    assert!(heart_rate.contains("ActiveTheme::sync_evaluation_heart_rate("));
    for member in [".sfx_paths", ".screen_elapsed", ".score_info"] {
        assert!(!app.contains(&format!("evaluation_state{member}")));
    }
}

#[test]
fn evaluation_media_uses_host_results_and_theme_capture_readiness() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shell = root.join("crates/deadsync-shell/src");
    let app = read_source(shell.join("app/mod.rs")).expect("Evaluation entry source");
    let screenshot = production_source(&shell.join("app/screenshot.rs"));
    let lighting = production_source(&shell.join("lighting.rs"));

    assert!(contains_rust(
        &app,
        "screens.evaluation_stage.as_ref().and_then(|stage| stage.song.banner_path.as_deref())",
    ));
    assert!(contains_rust(
        &app,
        "options::is_smx_config_view(&self.state.screens.options_state), self.state.screens.evaluation_stage.as_ref()",
    ));
    assert!(screenshot.contains("ActiveTheme::evaluation_capture_ready("));
    assert!(screenshot.contains("ActiveTheme::evaluation_capture_view("));
    assert!(screenshot.contains(".evaluation_stage"));
    assert!(!screenshot.contains("deadsync_theme_simply_love"));
    assert!(!screenshot.contains(".score_info"));
    assert!(lighting.contains("EvaluationStage::players"));
    assert!(!lighting.contains("ScoreInfo"));
    assert!(!lighting.contains("deadsync_theme_simply_love::color"));
}

#[test]
fn gameplay_exit_routing_stays_below_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let policy = production_source(&root.join("crates/deadsync-gameplay/src/exit_route.rs"));
    let theme = production_source(&root.join("crates/deadsync-theme/src/app_requests.rs"));
    let gameplay = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/gameplay.rs"),
    );
    // Out-of-line test modules precede the app's production imports and methods.
    let shell = read_source(&root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app source should be readable");
    let shell_actions = production_source(
        &root.join("crates/deadsync-shell/src/app/gameplay_actions.rs"),
    );
    let shell_input = production_source(
        &root.join("crates/deadsync-shell/src/app/input_routing.rs"),
    );
    let shell_runtime = production_source(&root.join("crates/deadsync-shell/src/gameplay_runtime.rs"));
    let shell_flow = production_source(&root.join("crates/deadsync-shell/src/screen_flow.rs"));
    let navigation = production_source(&root.join("crates/deadsync-shell/src/app/screen_nav.rs"));

    for contract in [
        "pub struct GameplayExitRouteContext",
        "pub enum GameplayExitDestination",
        "pub struct GameplayExitRoute",
        "pub const fn resolve_gameplay_exit_route(",
        "pub consume_restart_pending: bool",
    ] {
        assert!(
            contains_rust(&policy, contract),
            "the game must own semantic exit routing through {contract}"
        );
    }
    for presentation in [
        "deadsync_theme",
        "deadsync_shell",
        "SimplyLove",
        "ThemeEffect",
        "CurrentScreen",
        "Screen::",
    ] {
        assert!(
            !policy.contains(presentation),
            "game exit policy must not depend on presentation through {presentation}"
        );
    }
    for adapter in [
        "GameplayAction(deadsync_gameplay::GameplayAction)",
        "pub fn gameplay_action_for_effect(",
        "pub const fn effect_for_gameplay_exit(",
        "pub fn resolve_effect_route(",
    ] {
        assert!(
            contains_rust(&theme, adapter),
            "the theme must preserve its semantic and compatibility adapters: {adapter}"
        );
    }
    let compatibility = theme
        .split_once("pub fn resolve_effect_route(")
        .map(|(_, body)| body)
        .expect("the public compatibility adapter must remain available");
    assert!(
        contains_rust(compatibility, "resolve_gameplay_exit_route(")
            && contains_rust(compatibility, "effect_for_gameplay_exit(route)")
            && contains_rust(compatibility, "route.consume_restart_pending"),
        "the compatibility adapter must use the game's destination and restart decision"
    );
    for (fact, projection) in [
        ("restart_pending", "restart_pending: context.restart_pending"),
        ("course_active", "course_active: context.course_active"),
        (
            "course_has_next_stage",
            "course_has_next_stage: context.course_has_next_stage",
        ),
        (
            "gameplay_failed",
            "all_joined_players_failed: context.gameplay_failed",
        ),
    ] {
        assert!(
            contains_rust(compatibility, projection)
                && compatibility.matches(format!("context.{fact}").as_str()).count() == 1,
            "the theme may only forward {fact}; it must not decide course/restart policy"
        );
    }
    assert!(
        contains_rust(
            &gameplay,
            "ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::GameplayAction(action))",
        ) && !gameplay.contains("fn map_gameplay_action(")
            && !gameplay.contains("fn screen_for_exit("),
        "normal gameplay must emit semantic actions without choosing concrete exit screens"
    );
    assert!(
        contains_rust(
            &gameplay,
            "let destination = song_lua_transition_screen(name)?; Ok(ThemeEffect::NavigateNoFade(destination))",
        ),
        "explicit song Lua destinations must remain validated immediate navigation"
    );

    assert!(
        shell_actions.contains("deadsync_gameplay::exit_route::"),
        "the shell must import the game-owned route policy directly"
    );
    assert!(contains_rust(&shell_input, "self.handle_gameplay_action(action, event_loop)"));
    assert!(contains_rust(&shell_actions, "GameplayFrameEffect::Session(SongLuaGameplayEffect::Action(action)) => { self.handle_gameplay_action(action, event_loop); }"));
    assert!(contains_rust(
        &shell_actions,
        "GameplayFrameEffect::Session(SongLuaGameplayEffect::Navigate(screen)) => { self.handle_immediate_navigation(screen, event_loop); }"
    ));
    assert!(!shell_actions.contains("gameplay_action_for_navigation"));
    assert!(contains_rust(
        &shell_runtime,
        "lobby.prepare_update(&mut stage.gameplay,"
    ));
    assert!(!shell.contains("effect_for_gameplay_exit("));
    assert!(!shell_actions.contains("RuntimeRequest"));
    assert!(!shell_actions.contains("ThemeEffect"));
    for old_router in ["theme_effect_route_plan", "resolve_effect_route"] {
        assert!(
            !shell.contains(old_router) && !shell_flow.contains(old_router),
            "the shell must not route gameplay through the theme compatibility API {old_router}"
        );
    }
    let batch = shell
        .split_once("fn handle_action(")
        .and_then(|(_, rest)| rest.split_once("fn handle_single_action("))
        .map(|(body, _)| body)
        .expect("the shell's per-effect execution boundary must remain present");
    assert!(
        contains_rust(
            batch,
            "for effect in effects { self.handle_single_action(effect, event_loop)?; }",
        ) && !batch.contains("resolve_gameplay_exit_route(")
            && !batch.contains("GameplayExitRouteContext"),
        "each batch item must be routed after the preceding item executes"
    );
    assert!(contains_rust(
        &shell,
        "if let Some(gameplay_action) = gameplay_action_for_effect(&action) { self.handle_gameplay_action(gameplay_action, event_loop); return Ok(()); }",
    ));
    let routing = shell_actions
        .split_once("fn handle_gameplay_action(")
        .and_then(|(_, rest)| rest.split_once("fn handle_song_lua_reload("))
        .map(|(body, _)| body)
        .expect("gameplay must have a direct shell handoff");
    for live_fact in [
        "action: GameplayAction",
        "GameplayAction::None => return",
        "GameplayAction::Restart => { self.try_gameplay_restart(event_loop,",
        "self.state.screens.current_screen == Screen::Gameplay",
        "self.state.session.course_run.as_ref()",
        "restart_pending: self.state.session.restart_pending",
        "course_active: course.is_some()",
        "course_has_next_stage: course.is_some_and(|course| course.run.has_next_stage())",
        "resolve_gameplay_exit_route(",
        "gameplay_exit_screen(route.destination)",
        "route.consume_restart_pending",
    ] {
        assert!(
            contains_rust(routing, live_fact),
            "each individual effect must use current game facts through {live_fact}"
        );
    }
    for destination in [
        "GameplayExitDestination::Results => Screen::Evaluation",
        "GameplayExitDestination::SongSelection => Screen::SelectMusic",
        "GameplayExitDestination::CourseSelection => Screen::SelectCourse",
        "GameplayExitDestination::NextCourseStage | GameplayExitDestination::RestartStage => { Screen::Gameplay }",
    ] {
        assert!(contains_rust(&theme, destination), "missing game route {destination}");
    }
    assert!(
        contains_rust(
            routing,
            "matches!(action, GameplayAction::Navigate(GameplayExit::Complete)) && from_gameplay && self.current_gameplay_stage_failed()",
        ),
        "failure lookup must remain lazy and limited to normal gameplay completion"
    );
    let decision = routing
        .find("resolve_gameplay_exit_route(")
        .expect("game-owned routing decision");
    let consume = routing
        .find("self.state.session.restart_pending = false;")
        .expect("the shell must consume the resolved pending restart before execution");
    assert!(
        decision < consume
            && contains_rust(
                routing,
                "if route.consume_restart_pending { self.state.session.restart_pending = false; }",
            ),
        "only the resolved route may consume pending restart, before its effect executes"
    );
    for misplaced_policy in [
        "resolve_gameplay_exit_route(",
        "GameplayExitRouteContext",
        "gameplay_action_for_effect(",
        "restart_pending",
    ] {
        assert!(
            !navigation.contains(misplaced_policy),
            "course/restart routing must precede navigation and fade execution: {misplaced_policy}"
        );
    }
}

#[test]
fn transition_presentation_and_playback_timing_have_separate_owners() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract = production_source(&root.join("crates/deadsync-theme/src/transition.rs"));
    assert!(contract.contains("pub trait ThemeTransitions: Theme"));
    assert!(contract.contains("pub enum TransitionState<S>"));
    for game in ["SimplyLove", "Screen::", "tick_gameplay", "GAMEPLAY_"] {
        assert!(!contract.contains(game), "transition clock interprets {game}");
    }

    let owner = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/transitions.rs"),
    );
    for presentation in [
        "impl ThemeTransitions for SimplyLoveTheme",
        "Screen::Menu if target == Screen::Init => menu::cancel_transition()",
        "pub fn screen_fade_view(",
        "pub fn gameplay_smx_overlay_alpha(",
    ] {
        assert!(owner.contains(presentation), "missing theme transition {presentation}");
    }
    let navigation = production_source(&root.join("crates/deadsync-shell/src/navigation.rs"));
    assert!(!navigation.contains("ActiveTheme"));
    for policy in [
        "if from.is_play() || target.is_play()",
        "presentation_kind(from, target)",
        "target.is_play()",
        "then_some(deadsync_song_lua::gameplay_session::GAMEPLAY_EXIT_TRANSITION_SECONDS)",
        "Some(deadsync_gameplay::GAMEPLAY_RESTART_TRANSITION_SECONDS)",
        "then_some(deadsync_gameplay::GAMEPLAY_ENTRY_TRANSITION_SECONDS)",
    ] {
        assert!(contains_rust(&navigation, policy), "missing shared stage policy {policy}");
    }
    assert!(
        contains_rust(&navigation, "_ => screen.current_screen_file_name()"),
        "current_screen.txt must fall back to the stable screen names"
    );
    let adapter = production_source(&root.join("crates/deadsync-shell/src/app/screen_nav.rs"));
    for handoff in [
        "current_screen_file_name(target, profile::get_session_play_style().player_count())",
        "(self.state.screens.transitions.exit)(screen, target)",
        "(self.state.screens.transitions.entry)(screen)",
        "state.presentation.entry(",
        "self.state.screens.transitions.kind",
        "options.entry_transition()",
        "options.exit_transition(target)",
        "stage_exit_duration(screen).unwrap_or(duration)",
        "let duration = stage_entry_duration(screen, restarting)",
        "duration.unwrap_or(visual_duration)",
    ] {
        assert!(contains_rust(&adapter, handoff), "missing shell transition handoff {handoff}");
    }
    for inline_presentation in [
        "screens::transitions::",
        "ActiveTheme::in_transition",
        "ActiveTheme::out_transition",
    ] {
        assert!(!adapter.contains(inline_presentation));
    }
    let player_options = production_source(&root.join("crates/deadsync-shell/src/mounted_player_options.rs"));
    assert!(!player_options.contains("ActiveTheme::in_transition"));
    assert!(!player_options.contains("ActiveTheme::out_transition"));
    let registry = production_source(&root.join("src/theme_registry.rs"));
    assert!(registry.contains("transitions: FALLBACK_TRANSITIONS"));
    assert!(registry.contains("entry: |screen| SimplyLoveTheme::in_transition(screen, None)"));

    // The endpoint still receives the final tick on the completion frame.
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell frame loop");
    let tick_policy = app.find("let tick_gameplay = tick_gameplay_during_transition(")
        .expect("shell gameplay tick policy");
    let advance = app.find(".advance_frame(transition_dt)")
        .expect("advance transition clock");
    assert!(tick_policy < advance);
    assert!(app.contains("(self.state.screens.transitions.screen_alpha)("));
    assert!(app.contains("(self.gameplay_presentation.smx_overlay_alpha)("));
}

#[test]
fn transition_audio_presentation_is_owned_by_the_theme() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract = production_source(&root.join("crates/deadsync-theme/src/transition.rs"));
    let theme = production_source(
        &root.join("crates/deadsync-theme-simply-love/src/screens/transition_audio.rs"),
    );
    let shell = production_source(&root.join("crates/deadsync-shell/src/transition_effects.rs"));
    let navigation = production_source(&root.join("crates/deadsync-shell/src/navigation.rs"));
    let screen_nav = production_source(&root.join("crates/deadsync-shell/src/app/screen_nav.rs"));
    let app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    let fade = app
        .split_once("fn handle_audio_and_profile_on_fade(")
        .and_then(|(_, tail)| tail.split_once("fn begin_play_session("))
        .expect("global fade handoff should be present")
        .0;

    assert!(contract.contains("pub trait ThemeTransitionAudio: Theme"));
    assert!(contract.contains("pub enum TransitionMusic"));
    assert!(theme.contains("impl ThemeTransitionAudio for SimplyLoveTheme"));
    for cue in [
        "resolve_menu_music_path(",
        "gameover_music_asset_path(",
        "assets/music/select_course (loop).ogg",
        "assets/music/credits.ogg",
    ] {
        assert!(theme.contains(cue), "theme should select audio cue {cue}");
        for adapter in [shell.as_str(), navigation.as_str(), screen_nav.as_str(), fade] {
            assert!(!adapter.contains(cue), "shell still selects audio cue {cue}");
        }
    }
    for handoff in [
        "transition_music(context.previous, context.target)",
        "let entering_gameplay = context.target == Screen::Gameplay",
        "if context.target == Screen::Practice { TransitionMusic::Stop }",
        "commands.push(Command::UpdateSessionMusicRate(options.music_rate))",
        "entry_music.unwrap_or(music)",
        "if !entering_gameplay && !replaces_preview && matches!(context.previous, Screen::SelectMusic | Screen::PlayerOptions)",
    ] {
        assert!(contains_rust(&shell, handoff), "missing fade audio handoff {handoff}");
    }
    assert!(contains_rust(fade, "transition_effect_plan("));
    assert!(contains_rust(fade, "(transitions.music)(from, to, deadsync_theme::TransitionKind::Global, &config)"));
    assert!(contains_rust(fade, ".evaluation_audio().music_loop"));
    assert!(app.contains("EvaluationFallbackSounds::None"));
    let openitg_stage = production_source(&root.join("crates/deadsync-theme-openitg/src/stage_mount.rs"));
    let loop_path = "assets/media/openitg/evaluation.ogg";
    assert!(openitg_stage.contains(loop_path));
    assert!(!app.contains(loop_path));
    assert!(contains_rust(&screen_nav, "(self.state.screens.transitions.music)("));
    assert!(contains_rust(&screen_nav, "!current.is_play() && (self.state.screens.transitions.stop_screen_sfx_on_exit)(current, target)"));
    assert!(!screen_nav.contains("TransitionAudioContext"));
    assert!(!theme.contains("stop_preview_on_exit"));
}

#[test]
fn theme_screen_contract_has_explicit_owners() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let generic_screen = read_source(root.join("crates/deadsync-theme/src/screen.rs"))
        .expect("generic screen contract should be readable");
    let generic_effect = read_source(root.join("crates/deadsync-theme/src/effect.rs"))
        .expect("generic effect contract should be readable");
    let simply_love_flow =
        read_source(root.join("crates/deadsync-theme-simply-love/src/screens/flow.rs"))
            .expect("Simply Love flow should be readable");
    for token in [
        "pub enum Screen",
        "pub struct ThemeScreenId",
        "pub trait Theme",
        "pub const SESSION_SCREENS:",
        "pub fn from_song_lua_name(",
    ] {
        assert!(
            generic_screen.contains(token),
            "deadsync-theme is missing generic screen contract token {token}"
        );
    }
    for token in [
        "pub enum ThemeEffect",
        "Batch(Vec<Self>)",
        "pub enum ThemeFlowEvent",
    ] {
        assert!(
            generic_effect.contains(token),
            "deadsync-theme is missing generic effect contract token {token}"
        );
    }
    for token in ["fn screen_id(screen: Screen)", "pub fn resolve_navigation"] {
        assert!(
            simply_love_flow.contains(token),
            "Simply Love is missing concrete flow token {token}"
        );
    }
    let simply_love = read_source(root.join("crates/deadsync-theme-simply-love/src/lib.rs"))
        .expect("Simply Love theme should be readable");
    assert!(simply_love.contains("impl deadsync_theme::Theme for SimplyLoveTheme"));
    let openitg = production_source(&root.join("crates/deadsync-theme-openitg/src/lib.rs"));
    let shell = production_source(&root.join("crates/deadsync-shell/src/lib.rs"));
    let title = production_source(&root.join("crates/deadsync-shell/src/title_menu.rs"));
    assert!(shell.contains("pub(crate) use deadsync_theme::Screen as ThemeScreen;"));
    assert!(simply_love.contains("type Screen = screens::Screen;"));
    assert!(openitg.contains("type Screen = Screen;"));
    for path in production_rust_files(&root.join("crates/deadsync-shell/src")) {
        let body = production_source(&path);
        for obsolete in ["ThemeScreenFlow", "ThemeSessionFlow", "ActiveTheme::SCREENS"] {
            assert!(!body.contains(obsolete), "{} still uses {obsolete}", path.display());
        }
    }
    assert!(!title.contains("SessionState"));

    for adapter in ["host_screen(", "openitg_transition(", "host_effect("] {
        assert!(!title.contains(adapter));
    }
    let shell_app = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell app should be readable");
    assert!(
        shell_app.contains("self.handle_gameplay_action(gameplay_action, event_loop)")
            && shell_app.contains("ThemeEffect::Batch(effects)")
            && shell_app.contains("self.handle_single_action(effect, event_loop)?"),
        "the shell must execute effects in order using game-owned exit routing"
    );
}

#[test]
fn theme_owned_screen_architecture_has_no_contract_crate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let removed_crate_name = ["deadsync", "screens"].join("-");
    assert!(
        !root.join("crates").join(&removed_crate_name).exists(),
        "the retired screen contract crate must stay absent; concrete presentation screens are theme-owned"
    );

    let mut files = rust_files(&root.join("crates"));
    files.extend(files_named(&root.join("crates"), "Cargo.toml"));
    files.extend(rust_files(&root.join("src")));
    files.extend(rust_files(&root.join("tests")));
    files.push(root.join("Cargo.toml"));
    files.push(root.join("Cargo.lock"));
    files.push(root.join("build.rs"));
    files.sort();
    files.dedup();

    let removed_tokens = [
        ["deadsync", "screens"].join("-"),
        ["deadsync", "screens"].join("_"),
    ];
    let mut failures = Vec::new();
    for file in files {
        let text = read_source(&file).expect("workspace source should be readable");
        let rel = rel_path(&root, &file);
        for token in &removed_tokens {
            let count = text.match_indices(token).count();
            if count != 0 {
                failures.push(format!(
                    "{rel} references removed crate token {token} {count} times"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "workspace source still references the removed screen contract crate:\n{}",
        failures.join("\n")
    );
}

#[test]
fn root_app_tree_is_removed() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(
        !root.join("src/app").exists(),
        "process runtime must remain owned by deadsync-shell"
    );
}

#[test]
fn root_source_is_binary_only() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src = root.join("src");
    let files: Vec<_> = rust_files(&src)
        .into_iter()
        .map(|path| rel_path(&root, &path))
        .collect();
    assert_eq!(
        files,
        ["src/main.rs", "src/theme_registry.rs"],
        "the root package should remain a binary-only entry point"
    );
}

#[test]
fn player_leaderboard_runtime_callbacks_stay_allocation_free() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = read_source(root.join("crates/deadsync-online/src/player_leaderboards.rs"))
        .expect("player leaderboard runtime source should be readable");

    assert!(
        !source.contains("Arc<dyn Fn"),
        "player leaderboard runtime callbacks must remain concrete function pointers"
    );
    assert!(
        source.contains("cache_itl_self: fn(")
            && source.contains("cache_imported_score: fn(")
            && source.contains(
                "profile_snapshot_for_side: fn(PlayerSide) -> GameplayScoreboxProfileSnapshot",
            ),
        "player leaderboard runtime must keep its non-capturing callbacks allocation-free"
    );
}

#[test]
fn application_layout_is_resolved_above_platform_and_audio() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for file in [
        "crates/deadlib-platform/src/dirs.rs",
        "crates/deadsync-audio-stream/src/runtime.rs",
    ] {
        let source =
            read_source(root.join(file)).expect("boundary source should be readable");
        for forbidden in [
            "app_dirs",
            "deadsync_config",
            "deadsync.ini",
            "portable.txt",
            "portable.ini",
            "resolve_asset_path",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} retains application layout through {forbidden}"
            );
        }
    }
    let config =
        read_source(root.join("crates/deadsync-config/src/dirs.rs")).expect("layout source");
    assert!(
        !config.contains("OnceLock"),
        "the full layout must not become another global accessor"
    );
    for file in [
        "crates/deadsync-assets/src/lib.rs",
        "crates/deadsync-profile/src/app_runtime.rs",
        "crates/deadsync-simfile/src/app_runtime.rs",
        "crates/deadsync-online/src/runtime.rs",
        "crates/deadsync-updater/src/lib.rs",
    ] {
        let source = read_source(root.join(file)).expect("service source");
        for forbidden in ["AppDirs", "app_dirs()", "native_dirs("] {
            assert!(
                !source.contains(forbidden),
                "{file} must consume supplied subsystem paths"
            );
        }
    }
}

#[test]
fn public_api_paths_expose_owners_without_legacy_catalogs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let core = read_source(root.join("crates/deadlib-render-core/src/lib.rs"))
        .expect("render core");
    for removed in [
        "BACKEND_TYPE_CHOICES",
        "backend_type_choice_index",
        "backend_type_from_choice",
        "build_software_thread_choices",
        "present_mode_policy_choice_index",
        "present_mode_policy_from_choice",
    ] {
        assert!(
            !core.contains(removed),
            "renderer still owns obsolete menu API {removed}"
        );
    }
    let graphics = read_source(root.join("crates/deadsync-shell/src/app/graphics.rs"))
        .expect("shell graphics");
    assert!(graphics.contains("fn build_software_thread_choices()"));
    let theme_runtime = read_source(root.join("crates/deadsync-theme/src/runtime.rs"))
        .expect("theme renderer choices");
    assert!(theme_runtime.contains("impl RendererChoice"));
    assert!(theme_runtime.contains("pub const ALL:"));

    let config =
        read_source(root.join("crates/deadsync-config/src/lib.rs")).expect("config API");
    assert!(!root.join("crates/deadsync-config/src/prelude.rs").exists());
    for implementation in [
        "app_update",
        "backfill",
        "bools",
        "cache",
        "load",
        "numbers",
        "save",
        "update",
        "writer",
    ] {
        assert!(config.contains(&format!("mod {implementation};")));
        assert!(!config.contains(&format!("pub mod {implementation};")));
    }
    for name in [
        "deadsync-config",
        "deadsync-assets",
        "deadsync-theme",
        "deadsync-theme-simply-love",
        "deadlib-render-core",
        "deadlib-render",
    ] {
        for file in rust_files(&root.join("crates").join(name).join("src")) {
            let source = read_source(&file).expect("public API source");
            assert!(
                !source.contains("deadsync_config::prelude"),
                "{} uses removed config prelude",
                file.display()
            );
            for export in source.split("pub use ").skip(1) {
                let declaration = export.split(';').next().expect("export declaration");
                assert!(
                    !declaration.contains("::*"),
                    "{} has a glob reexport",
                    file.display()
                );
            }
        }
    }
    let theme = read_source(root.join("crates/deadsync-theme-simply-love/src/lib.rs"))
        .expect("concrete theme API");
    assert!(!theme.contains("mod config {"));
    assert!(!theme.contains("mod assets {"));
    assert!(theme.contains("mod effects;"));
    assert!(!theme.contains("pub mod effects;"));
    let renderer = read_source(root.join("crates/deadlib-render/src/lib.rs"))
        .expect("renderer umbrella");
    assert!(
        renderer.contains("pub use deadlib_render_core::{"),
        "retain the technical renderer/core umbrella"
    );
}

#[test]
fn stage_results_are_independent_of_evaluation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let evaluation = read_source(
        root.join("crates/deadsync-theme-simply-love/src/screens/evaluation.rs"),
    )
    .expect("evaluation source");
    for forbidden in [
        "gameplay::State",
        "calculate_itg_score_percent_from_counts",
        "compute_column_judgments",
        "stage_scored_ex_score_data",
        "compute_note_timing_stats",
    ] {
        assert!(
            !evaluation.contains(forbidden),
            "theme still assembles results: {forbidden}"
        );
    }
    assert!(contains_rust(
        &evaluation,
        "pub fn init(stage: EvaluationStageView<Arc<Noteskin>, profile_data::PlayerSide>,",
    ));
    let results = read_source(root.join("crates/deadsync-profile-gameplay/src/results.rs"))
        .expect("gameplay result owner");
    assert!(results.contains("pub fn stage_result"));
    assert!(results.contains("GameplayRuntimeState"));
    for course_contract in [
        "fn course_summary_totals(",
        "pub fn course_summary_stage(",
        "pub fn routine_shared_course_result(",
        "pub fn course_summary_records",
    ] {
        assert!(results.contains(course_contract), "missing game result adapter {course_contract}");
    }
    for forbidden in [
        "deadsync_theme",
        "deadlib_present",
        "evaluation::",
        "profile::",
    ] {
        assert!(
            !results.contains(forbidden),
            "results depend on presentation/runtime: {forbidden}"
        );
    }
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs"))
        .expect("shell source");
    for source in ["session_results.rs", "course.rs"] {
        let adapter = production_source(&root.join("crates/deadsync-shell/src").join(source));
        assert!(!adapter.contains("deadsync_theme_simply_love"));
    }
    assert!(!shell.contains("append_stage_results_from_eval"));
    assert!(contains_rust(&shell, "fn gameplay_stage_result(gameplay: &ActiveGameplayStage)"));
    assert!(contains_rust(
        &shell,
        "fn execute_evaluation_score_runtime(gameplay: &ActiveGameplayStage, pack_group: &str)",
    ));
    let session = read_source(root.join("crates/deadsync-shell/src/session.rs"))
        .expect("session source");
    assert!(
        session.contains("pub fn record_stage_result(&mut self, stage: stage_stats::StageSummary)")
    );
    assert!(session.contains("pub struct SessionState {"));
    for presentation in ["EvaluationPage", "course_eval_page", "course_stage_eval_page", "deadsync_theme"] {
        assert!(!session.contains(presentation), "session storage depends on {presentation}");
    }
    assert!(shell.contains("course_evaluation: evaluation_views::CourseEvaluationPages"));
    let restart = production_source(&root.join("crates/deadsync-shell/src/restart.rs"));
    for presentation in ["deadsync_theme_simply_love", "ScoreInfo", "SimplyLoveScreen"] {
        assert!(!restart.contains(presentation), "restart policy depends on {presentation}");
    }
    assert!(contains_rust(&results, "pub struct EvaluationStage {"));
    assert!(contains_rust(&results, "Self::from_stage_result(result, players)"));
    let actions = shell
        .split_once("fn prepare_gameplay_restart(")
        .and_then(|(_, rest)| rest.split_once("fn try_practice_reload("))
        .expect("restart, reload and Practice entry should be available")
        .0;
    assert!(actions.contains("evaluation_stage"));
    assert!(!actions.contains("score_info"));
    assert!(contains_rust(&shell, "EvaluationStage::from_gameplay_result(&gameplay.stage.gameplay, &stage)"));
    assert!(contains_rust(&shell, "self.state.screens.evaluation_stage = evaluation_stage"));
    let adapter = read_source(root.join("crates/deadsync-shell/src/session_results.rs"))
        .expect("result view adapter");
    assert!(!adapter.contains("stage_summary_from_score_info"));
    assert!(contains_rust(&adapter, "pub(crate) fn evaluation_view(gs: &ActiveGameplayStage,"));
}

#[test]
fn mp3_timeline_policy_is_selected_by_the_game() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let codec = production_source(&root.join("crates/deadlib-audio-decode/src/mp3.rs"));
    for forbidden in ["ITG", "StepMania", "DWI", "BASS", "itg_", ".gapless(false)"] {
        assert!(
            !codec.contains(forbidden),
            "engine MP3 still selects game policy: {forbidden}"
        );
    }
    assert!(codec.contains("if options.mp3_gapless"));
    assert!(codec.contains("tag.cbr_info && options.mp3_info_silence"));
    assert!(codec.contains("use deadlib_audio_decode_mp3"));
    assert!(!codec.contains("symphonia"));
    let decode = production_source(&root.join("crates/deadlib-audio-decode/src/lib.rs"));
    assert!(decode.contains("mp3::open_file(path, options)"));
    assert!(decode.contains("mp3::file_length_seconds(path, options)"));
    let stream = production_source(&root.join("crates/deadlib-audio/src/stream.rs"));
    assert_eq!(
        stream
            .matches("decode::open_file(&path, context.decode_options)")
            .count(),
        3,
        "initial open, seek fallback and looping must retain the chosen timeline"
    );
    assert!(stream.contains("decode::open_file(path, options)"));
    for relative in [
        "crates/deadsync-audio-stream/src/lib.rs",
        "crates/deadsync-shell/src/sync_analysis.rs",
    ] {
        // sync_analysis keeps production functions after its test module.
        let source = read_source(root.join(relative)).expect("game audio caller");
        assert!(
            source.contains("mp3_gapless: false") && source.contains("mp3_info_silence: true"),
            "{relative} must explicitly preserve DeadSync's MP3 timeline"
        );
    }
    for relative in [
        "crates/deadsync-audio-stream/src/runtime.rs",
        "crates/deadsync-audio-stream/src/sfx_cache.rs",
    ] {
        assert!(production_source(&root.join(relative)).contains("crate::DECODE_OPTIONS"));
    }
    let playback = production_source(&root.join("crates/deadsync-audio-stream/src/lib.rs"));
    assert!(playback.contains("file_length_seconds(path, DECODE_OPTIONS)"));
    let analysis = production_source(&root.join("crates/deadlib-audio-analysis/src/lib.rs"));
    assert!(analysis.contains("decode::open_file(path, options)"));
    for forbidden in ["ITG", "mp3_gapless", "mp3_info_silence"] {
        assert!(!analysis.contains(forbidden), "engine analysis selects game policy: {forbidden}");
    }
    let replaygain = production_source(&root.join("crates/deadsync-audio-replaygain/src/lib.rs"));
    assert!(replaygain.contains("compute_loudness(canonical, init_config().decode_options)"));
    let executable = production_source(&root.join("src/main.rs"));
    assert!(executable.contains("decode_options: deadsync_audio_stream::DECODE_OPTIONS"));
    let shell = read_source(root.join("crates/deadsync-shell/src/app/mod.rs")).expect("shell startup");
    assert!(shell.contains("deadsync_audio_stream::music_length_seconds"));
}

#[test]
fn unicode_normalization_is_owned_by_dependency_free_text() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let text = read_source(root.join("crates/deadlib-text/Cargo.toml")).expect("text manifest");
    assert!(!text.contains("dependencies]"));
    let workspace = read_source(root.join("Cargo.toml")).expect("workspace manifest");
    let excluded = workspace
        .lines()
        .find(|line| line.starts_with("exclude = "))
        .unwrap();
    assert!(excluded.contains("\"tools/unicode-tablegen\""));
    let generator = read_source(root.join("tools/unicode-tablegen/Cargo.toml"))
        .expect("generator manifest");
    assert!(generator.contains("[workspace]"));
    for (owner, caller) in [
        ("deadsync-simfile", "src/fuzzy.rs"),
        ("deadsync-online", "src/rip_packs/dates.rs"),
    ] {
        let dir = root.join("crates").join(owner);
        let manifest = read_source(dir.join("Cargo.toml")).expect("consumer manifest");
        for (i, line) in manifest.lines().enumerate() {
            if line.trim_start().starts_with("unicode-normalization") {
                let section = manifest
                    .lines()
                    .take(i)
                    .filter(|l| l.starts_with('['))
                    .last();
                assert_eq!(
                    section,
                    Some("[dev-dependencies]"),
                    "{owner}: reference only"
                );
            }
        }
        assert!(manifest.contains("deadlib-text"));
        let source = production_source(&dir.join(caller));
        assert!(source.contains("deadlib_text::unicode"));
        assert!(!source.contains("unicode_normalization"));
    }
}

#[test]
fn first_party_hashbrown_consumers_use_native_collections() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (owner, sources) in [
        ("deadsync-import", &["src/resolver.rs"][..]),
        (
            "deadsync-score",
            &["src/lib.rs", "src/itl.rs", "src/itl/wire.rs", "src/leaderboard.rs"][..],
        ),
        ("deadsync-smx", &["src/gifs.rs"][..]),
        ("deadsync-shell", &["src/gameplay_prewarm.rs"][..]),
    ] {
        let dir = root.join("crates").join(owner);
        let manifest = read_source(dir.join("Cargo.toml")).expect("consumer manifest");
        assert!(!manifest.contains("hashbrown"), "{owner}");
        assert!(manifest.contains("deadlib-collection"), "{owner}");
        for relative in sources {
            let source = production_source(&dir.join(relative));
            assert!(!source.contains("hashbrown::"), "{owner}/{relative}");
            assert!(source.contains("deadlib_collection::"), "{owner}/{relative}");
        }
    }
    let manifest = read_source(root.join("crates/deadlib-collection/Cargo.toml")).unwrap();
    let runtime = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(!runtime.contains("dependencies]"));
    assert!(reference_dependencies("deadlib-collection").contains("hashbrown = \"=0.17.2\""));
    let hash = read_source(root.join("crates/deadlib-hash/Cargo.toml")).unwrap();
    assert!(!hash.contains("dependencies]"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    for package in lock.split("[[package]]") {
        if package.contains("name = \"deadsync") {
            assert!(!package.contains("\"hashbrown"), "{package}");
        }
    }
}

#[test]
fn byte_search_is_owned_by_dependency_free_text() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let text = read_source(root.join("crates/deadlib-text/Cargo.toml")).unwrap();
    assert!(!text.contains("dependencies]"));
    for (owner, sources) in [
        ("deadlib-assets", &["src/lib.rs", "src/dynamic.rs"][..]),
        ("deadlib-net", &["src/lib.rs"][..]),
        ("deadlib-present", &["src/font.rs"][..]),
        ("deadsync-chart", &["src/notes.rs"][..]),
        ("deadsync-gameplay", &["src/attacks.rs"][..]),
        ("deadsync-rules", &["src/stream.rs"][..]),
        (
            "deadsync-simfile",
            &[
                "src/tags.rs",
                "src/changes.rs",
                "src/bgchanges.rs",
                "src/fuzzy.rs",
                "src/song_search.rs",
                "src/sync_offset.rs",
            ][..],
        ),
        (
            "deadsync-song-lua",
            &["src/cmd.rs", "src/rage_file.rs", "src/managers/files/rage.rs"][..],
        ),
        ("deadsync-theme-simply-love", &[][..]),
    ] {
        let dir = root.join("crates").join(owner);
        let manifest = read_source(dir.join("Cargo.toml")).unwrap();
        let mut section = "";
        for line in manifest.lines() {
            if line.starts_with('[') {
                section = line;
            }
            if line.trim_start().starts_with("memchr =") {
                assert_eq!(owner, "deadsync-simfile");
                assert_eq!(section, "[dev-dependencies]");
            }
        }
        if !sources.is_empty() {
            assert!(manifest.contains("deadlib-text"), "{owner}");
        }
        for relative in sources {
            // These modules may declare test modules before their production code.
            // The independent memchr oracle is a separate integration test.
            let source = read_source(dir.join(relative)).unwrap();
            assert!(!source.contains("memchr::"), "{owner}/{relative}");
            assert!(source.contains("deadlib_text::"), "{owner}/{relative}");
        }
    }
}

#[test]
fn render_uploads_are_native_and_bytemuck_is_test_only() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for owner in [
        "deadlib-render-core",
        "deadlib-render-backend-gl",
        "deadlib-render-backend-metal",
        "deadlib-render-backend-vulkan",
    ] {
        let dir = root.join("crates").join(owner);
        let manifest = read_source(dir.join("Cargo.toml")).unwrap();
        let mut section = "";
        for line in manifest.lines() {
            if line.starts_with('[') {
                section = line;
            }
            if line.trim_start().starts_with("bytemuck =") {
                assert_eq!(owner, "deadlib-render-core");
                assert_eq!(section, "[dev-dependencies]");
            }
        }
        let source = read_source(dir.join("src/lib.rs")).unwrap();
        assert!(!source.contains("bytemuck::"), "{owner}");
        if owner == "deadlib-render-backend-vulkan" {
            let textures = read_source(dir.join("src/paced/textures.rs")).unwrap();
            assert!(textures.contains("upload::as_bytes"), "{owner}");
        }
    }
    let source = read_source(root.join("crates/deadlib-render-core/src/upload.rs")).unwrap();
    assert!(source.contains("pub unsafe trait UploadBytes"));
    assert!(source.contains("offset_of!"));
    assert!(!source.contains("bytemuck"));
}

#[test]
fn first_party_and_transitive_logging_share_the_native_facade() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let native = read_source(root.join("crates/deadlib-log/Cargo.toml")).unwrap();
    assert!(!native.contains("dependencies]"));
    let root_manifest = read_source(root.join("Cargo.toml")).unwrap();
    assert!(!root_manifest.lines().any(|line| line.trim_start().starts_with("log =")));
    assert!(root_manifest.contains(r#"deadlib-log = { path = "crates/deadlib-log" }"#));
    assert!(!root_manifest.contains("[patch.crates-io.log]"));
    let reference = read_source(root.join("tools/reference-tests/workspace.toml")).unwrap();
    assert!(reference.contains("[patch.crates-io.log]"));
    let lock = read_source(root.join("Cargo.lock")).unwrap();
    let mut packages = lock
        .split("[[package]]")
        .filter(|p| p.trim_start().starts_with("name = \"log\""));
    let adapter = packages.next().expect("native logging adapter");
    assert!(!adapter.contains("source ="));
    assert!(adapter.contains("\"deadlib-log\""));
    assert!(packages.next().is_none(), "unexpected second logging facade");
    for dir in fs::read_dir(root.join("crates")).unwrap() {
        let dir = dir.unwrap().path();
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let owner = dir.file_name().unwrap().to_string_lossy();
        let manifest = read_source(manifest).unwrap();
        let external = manifest.lines().any(|line| line.trim_start().starts_with("log ="));
        assert!(!external, "{owner}");
        for file in production_rust_files(&dir.join("src")) {
            let source = read_source(&file).unwrap();
            // Recognize the old standalone facade, not the native path
            // deadlib_log:: or unrelated identifiers ending in "log".
            for (offset, _) in source.match_indices("log::") {
                let previous = source[..offset].chars().next_back();
                assert!(
                    previous.is_some_and(|ch| ch.is_alphanumeric() || ch == '_'),
                    "external log facade in {}", file.display(),
                );
            }
        }
    }
}
