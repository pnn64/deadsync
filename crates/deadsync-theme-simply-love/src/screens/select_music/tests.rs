use super::{ChartData, STANDARD_DIFFICULTY_NAMES};

use crate::views::SelectMusicProfileExt;

#[test]
fn fallback_banner_key_preserves_color_cycle() {
    assert_eq!(super::resolve_wheel_banner(None, false, 0).as_ref(), "banner1.png");
    assert_eq!(super::resolve_wheel_banner(None, true, -1).as_ref(), "banner1.png");
    assert_eq!(super::resolve_wheel_banner(None, false, -1).as_ref(), "banner12.png");
}

#[test]
fn density_graph_wrapper_handles_missing_and_populated_charts() {
    assert!(super::build_density_graph_mesh(None, false).is_none());
    let source = super::DensityGraphSource {
        max_nps: 8.0,
        measure_nps_vec: vec![2.0, 8.0, 4.0],
        measure_seconds_vec: vec![0.0, 1.0, 2.0],
        first_second: 0.0,
        last_second: 2.0,
    };

    assert!(super::build_density_graph_mesh(Some(source), true).is_some());
}

use super::{
    PREVIEW_DELAY_SECONDS, SyncGraphCols, WheelSortMode, append_pending_runtime,
    banner_texture_key, build_displayed_entries,
    build_playlist_entries_from_text, build_playlist_song_lookup, build_sync_heat_image,
    current_preview_path, delayed_selection_updates_blocked, dispatch_menu_action,
    first_song_entry_index, handle_downloads_overlay_raw_key,
    handle_profile_switch_overlay_input, init_placeholder, keymap_has_player_input,
    maybe_prewarm_replaygain_for_pack, maybe_refresh_select_music_leaderboard,
    prepend_pending_effect, profile_boxes, reset_preview_after_gameplay,
    select_music_lobby_lock_text, solo_runtime_side,
    steps_index_for_side, sync_beat_axis_rows, sync_beat_marker_rows, sync_beat_row_y,
    sync_bias_axis_pos, sync_graph_cols, sync_low_confidence_warning,
    sync_overlay_graph_size,
};

#[test]
fn replay_selection_emits_the_selected_recording_with_its_start_cue() {
    use super::{AudioRequest, ThemeEffect, score_data, select_music_menu};
    use crate::SimplyLoveRuntimeRequest;
    use deadsync_core::input::InputSource;
    use deadsync_input::{InputEvent, VirtualAction};
    use std::time::Instant;

    let mut state = select_lr_state(
        deadsync_profile::PlayStyle::Single,
        deadsync_profile::PlayerSide::P1,
    );
    let replay = vec![score_data::ReplayEdge {
        event_music_time_ns: 15,
        lane_index: 0,
        pressed: true,
        source: InputSource::Keyboard,
    }];
    let edge_storage = replay.as_ptr();
    super::sync_machine_replays(
        &mut state,
        vec![score_data::MachineReplayEntry {
            rank: 1,
            name: "AAA".into(),
            score: 9876.0,
            date: String::new(),
            is_fail: false,
            replay_beat0_time_ns: 10,
            replay,
        }],
    );
    select_music_menu::update_replay_overlay(
        &mut state.replay_overlay,
        select_music_menu::REPLAY_INPUT_LOCK_SECONDS,
    );
    let now = Instant::now();
    let event = InputEvent::new(
        VirtualAction::p1_start,
        0,
        true,
        InputSource::Keyboard,
        now,
        0,
        now,
        now,
    );
    let effect = super::handle_replay_overlay_input(&mut state, &event);
    let mut effects = Vec::new();
    append_pending_runtime(&mut state, effect, &mut effects);
    let [
        ..,
        ThemeEffect::Runtime(SimplyLoveRuntimeRequest::Audio(AudioRequest::PlaySfx(
            "assets/sounds/start.ogg",
        ))),
        ThemeEffect::Runtime(SimplyLoveRuntimeRequest::StartReplay(request)),
    ] = effects.as_slice() else {
        panic!("expected a start cue followed by the replay request");
    };
    assert!(matches!(
        state.replay_overlay,
        select_music_menu::ReplayOverlayState::Hidden
    ));
    assert_eq!(request.replay.as_ptr(), edge_storage);
    assert_eq!(request.replay_beat0_time_ns, 10);
}

#[test]
fn music_wheel_caps_held_fast_scroll_sounds_but_not_individual_taps() {
    let mut elapsed = super::MUSIC_WHEEL_SOUND_INTERVAL;
    // A fast hold can advance the wheel every frame, but its sound is
    // timer-driven at 15 Hz and remains audible without an item change.
    let mut clicks = 0;
    for _ in 0..120 {
        clicks += usize::from(super::wheel_change_sound_due(
            &mut elapsed,
            true,
            30,
            1.0 / 120.0,
        ));
    }
    assert_eq!(clicks, 15);
    assert!(!super::wheel_change_sound_due(&mut elapsed, true, 30, 0.0));

    // Per-item and discrete sounds are generated at the selection event.
    assert!(!super::wheel_change_sound_due(&mut elapsed, true, 10, 0.05));
    assert!(!super::wheel_change_sound_due(&mut elapsed, false, 30, 0.01));
}

#[test]
fn wheel_taps_play_per_event_and_hold_release_spindown_is_silent() {
    let mut state = select_lr_state(
        profile_data::PlayStyle::Single,
        profile_data::PlayerSide::P1,
    );
    state.pending_audio.clear();
    super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Immediate);
    super::music_wheel_change(&mut state, -1, super::WheelChangeSound::Immediate);
    assert_eq!(state.selected_index, 1);
    assert_eq!(state.pending_audio.len(), 2, "both taps must click before update");
    assert!(state.wheel_change_sound_handled);

    // A one-entry wheel still registers a directional click.
    state.pending_audio.clear();
    state.entries.truncate(1);
    state.selected_index = 0;
    state.prev_selected_index = 0;
    super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Immediate);
    assert_eq!(state.pending_audio.len(), 1);

    // Low-speed held scrolling clicks on each item; fast scrolling leaves
    // them to the independent 15 Hz sound timer.
    state.pending_audio.clear();
    state.policy.interaction.wheel_switch_speed = 10;
    super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Automatic);
    assert_eq!(state.pending_audio.len(), 1);
    state.pending_audio.clear();
    state.policy.interaction.wheel_switch_speed = 30;
    super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Automatic);
    assert!(state.pending_audio.is_empty());
    super::music_wheel_change(&mut state, -1, super::WheelChangeSound::Silent);
    assert!(state.pending_audio.is_empty(), "spin-down must not click");
}
use crate::screens::components::select_music::music_wheel;
use crate::views::ProfilePickerView;
use crate::{SimplyLoveEffect as ThemeEffect, SimplyLoveInputResult as ThemeInputResult};
use deadlib_platform::input::{KeyCode, PadDir, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_chart::{SongData, SongPack, SyncPref};
use deadsync_config::null_or_die::GraphOrigin;
use deadsync_config::theme::{
    SelectMusicSeriesSource, SelectMusicSort, SelectMusicWheelStyle, SyncGraphMode,
};
use deadsync_core::input::InputSource;
use deadsync_input::{InputBinding, InputEvent, Keymap, VirtualAction};
use deadsync_online::lobbies as lobby_data;
use deadsync_profile as profile_data;
use null_or_die::GraphOrientation;
use deadlib_hash::FxHashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn raw_key(code: KeyCode, pressed: bool, repeat: bool) -> RawKeyboardEvent {
    RawKeyboardEvent {
        code,
        pressed,
        repeat,
        timestamp: Instant::now(),
        host_nanos: 0,
    }
}

fn collected_effect(mut effects: Vec<ThemeEffect>) -> ThemeEffect {
    match effects.len() {
        0 => ThemeEffect::None,
        1 => effects.pop().expect("one collected effect"),
        _ => ThemeEffect::Batch(effects),
    }
}

fn append_pending(state: &mut super::State, effect: ThemeEffect) -> ThemeEffect {
    let mut effects = Vec::new();
    super::append_pending_runtime(state, effect, &mut effects);
    collected_effect(effects)
}

fn handle_confirm(state: &mut super::State) -> ThemeEffect {
    let mut effects = Vec::new();
    super::handle_confirm(state, &mut effects);
    collected_effect(effects)
}

fn handle_pad_dir(
    state: &mut super::State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
) -> ThemeEffect {
    let mut effects = Vec::new();
    super::handle_pad_dir(state, side, dir, pressed, timestamp, &mut effects);
    collected_effect(effects)
}

fn handle_input(state: &mut super::State, ev: &InputEvent, fine: bool) -> ThemeEffect {
    let mut effects = Vec::new();
    super::handle_input(state, ev, fine, &mut effects);
    collected_effect(effects)
}

fn update(
    state: &mut super::State,
    dt: f32,
    smx: &deadsync_theme::views::SmxAssignmentView,
) -> ThemeEffect {
    let mut effects = Vec::new();
    super::update(state, dt, smx, &mut effects);
    collected_effect(effects)
}

fn open_late_join_profile_overlay(
    state: &mut super::State,
    side: profile_data::PlayerSide,
) -> ThemeEffect {
    let mut effects = Vec::new();
    super::open_late_join_profile_overlay(state, side, &mut effects);
    collected_effect(effects)
}

fn handle_player_options_mute_hotkey(
    state: &mut super::State,
    key: &RawKeyboardEvent,
) -> ThemeInputResult {
    let mut effects = Vec::new();
    let consumed = super::handle_player_options_mute_hotkey(state, key, &mut effects);
    ThemeInputResult {
        consumed,
        effect: collected_effect(effects),
    }
}

fn handle_raw_key_event(
    state: &mut super::State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
) -> ThemeInputResult {
    let mut effects = Vec::new();
    let consumed = super::handle_raw_key_event(state, key, text, &mut effects);
    ThemeInputResult {
        consumed,
        effect: collected_effect(effects),
    }
}

fn handle_raw_key_event_with_modifiers(
    state: &mut super::State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
) -> ThemeInputResult {
    let mut effects = Vec::new();
    let consumed = super::handle_raw_key_event_with_modifiers(
        state,
        key,
        text,
        ctrl_held,
        shift_held,
        alt_held,
        logo_held,
        &mut effects,
    );
    ThemeInputResult {
        consumed,
        effect: collected_effect(effects),
    }
}

#[test]
fn elapsed_sync_retains_timer_text_until_the_visible_second_changes() {
    let mut state = init_placeholder();
    super::sync_elapsed(&mut state, 125.1, 3_600.0);
    let session_text = state.session_timer.text().to_owned();

    assert_eq!(super::elapsed_times(&state), (125.1, 3_600.0));
    assert_eq!(session_text, "02:05");
    assert_eq!(state.gameplay_timer.text(), "1:00:00");

    super::sync_elapsed(&mut state, 125.9, 3_600.9);
    assert_eq!(state.session_timer.text(), session_text);

    super::sync_elapsed(&mut state, 126.0, 3_601.0);
    assert_eq!(state.session_timer.text(), "02:06");
    assert_ne!(state.session_timer.text(), session_text);
}

/// A loaded GrooveStats board, so the scorebox draws the GrooveStats logo
/// the placement tests locate it by. A loading pane belongs to no service
/// and draws no logo.
fn ready_gs_leaderboards() -> deadsync_score::CachedPlayerLeaderboardData {
    deadsync_score::CachedPlayerLeaderboardData {
        loading: false,
        error: None,
        data: Some(Arc::new(deadsync_score::PlayerLeaderboardData {
            panes: vec![deadsync_score::LeaderboardPane {
                name: "GrooveStats".to_string(),
                entries: vec![deadsync_score::LeaderboardEntry {
                    rank: 1,
                    name: "PerfectTaste".to_string(),
                    machine_tag: None,
                    score: 9999.0,
                    date: String::new(),
                    is_rival: false,
                    is_self: false,
                    is_fail: false,
                }],
                is_ex: false,
                disabled: false,
                personalized: true,
                arrowcloud_kind: None,
            }],
            srpg_self_score: None,
            itl_self_score: None,
            itl_self_rank: None,
        })),
    }
}

fn texture_offset(actor: &Actor, key: &str) -> Option<[f32; 2]> {
    match actor {
        Actor::Sprite { source, offset, .. } if source.texture_key() == Some(key) => {
            Some(*offset)
        }
        Actor::Frame { children, .. } => {
            children.iter().find_map(|actor| texture_offset(actor, key))
        }
        _ => None,
    }
}

fn actor_has_text(actor: &Actor, expected: &str) -> bool {
    match actor {
        Actor::Text { content, .. } => content.as_str() == expected,
        Actor::Frame { children, .. } => {
            children.iter().any(|actor| actor_has_text(actor, expected))
        }
        _ => false,
    }
}

#[test]
fn scorebox_presentation_hides_records_until_chart_snapshot_matches() {
    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::Single;
    state.session.player_side = profile_data::PlayerSide::P1;
    state.session.joined = [true, false];
    state.selected_steps_index = 0;

    let song = super::test_folder_stats_song(0);
    state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", false);
    let current_hash =
        super::immediate_selected_charts(&state, profile_data::PlayStyle::Single)[0]
            .expect("test song should have a selected chart")
            .short_hash
            .clone();
    let scorebox = |chart_hash: String| deadsync_theme::views::ScoreboxSideView {
        joined: true,
        chart_hash: Some(chart_hash),
        machine_itg: Some(deadsync_theme::views::ScoreboxMachineView {
            name: "LEAK".to_string(),
            score_10000: 9999.0,
            failed: false,
        }),
        local_itg: Some(deadsync_theme::views::ScoreboxLocalView {
            score_10000: 9876.0,
            failed: false,
        }),
        ..Default::default()
    };

    super::sync_runtime_view(
        &mut state,
        crate::views::SelectMusicRuntimeView {
            scoreboxes: Some([
                scorebox("previous-chart".to_string()),
                deadsync_theme::views::ScoreboxSideView::default(),
            ]),
            ..Default::default()
        },
    );
    let stale_actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
    assert!(
        !stale_actors
            .iter()
            .any(|actor| actor_has_text(actor, "LEAK"))
    );
    assert!(
        !stale_actors
            .iter()
            .any(|actor| actor_has_text(actor, "99.99%"))
    );
    let stale = super::select_music_view(&state, 1, None).players[0];
    assert!(stale.chart.is_some());
    assert!(stale.local_records.machine.is_none());
    assert!(stale.local_records.personal.is_none());

    super::sync_runtime_view(
        &mut state,
        crate::views::SelectMusicRuntimeView {
            scoreboxes: Some([
                scorebox(current_hash.clone()),
                deadsync_theme::views::ScoreboxSideView::default(),
            ]),
            ..Default::default()
        },
    );
    let matched_actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
    assert!(
        matched_actors
            .iter()
            .any(|actor| actor_has_text(actor, "LEAK"))
    );
    assert!(
        matched_actors
            .iter()
            .any(|actor| actor_has_text(actor, "99.99%"))
    );

    state.session.player_side = profile_data::PlayerSide::P2;
    state.session.joined = [false, true];
    super::sync_runtime_view(
        &mut state,
        crate::views::SelectMusicRuntimeView {
            scoreboxes: Some([scorebox(current_hash.clone()), scorebox(current_hash)]),
            ..Default::default()
        },
    );
    let [p1, p2] = super::select_music_view(&state, 1, None).players;
    assert!(p1.chart.is_none());
    assert!(p1.local_records.machine.is_none());
    assert_eq!(p2.local_records.machine.unwrap().name, "LEAK");
    assert_eq!(p2.local_records.personal.unwrap().percent(), 98.76);
}

fn versus_scorebox_state(
    incumbent: profile_data::PlayerSide,
    gs_sides: [bool; 2],
) -> super::State {
    let song = super::test_folder_stats_song(0);
    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::Versus;
    state.session.player_side = incumbent;
    state.session.joined = [true, true];
    state.session.guest = gs_sides.map(|active| !active);
    state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
    state.policy.presentation.show_scorebox = true;
    state.policy.presentation.scorebox_cycle_enabled = true;
    state.policy.presentation.scorebox_in_step_pane = false;
    state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", true);

    for side_idx in 0..2 {
        if !gs_sides[side_idx] {
            continue;
        }
        let chart_hash =
            super::immediate_selected_charts(&state, profile_data::PlayStyle::Versus)[side_idx]
                .expect("versus test song should have a chart for each side")
                .short_hash
                .clone();
        state.scoreboxes[side_idx] = deadsync_theme::views::ScoreboxSideView {
            joined: true,
            chart_hash: Some(chart_hash),
            online_active: true,
            leaderboards: Some(ready_gs_leaderboards()),
            ..Default::default()
        };
    }
    state
}

#[test]
fn chart_info_formats_rate_scaled_peak_nps_and_matrix_rating() {
    let profile = [deadsync_chart::MatrixRatingInput {
        effective_bpm: 180.0,
        measures: 32,
    }];
    let rate = 1.25f32;
    let matrix_rating = deadsync_simfile::matrix::matrix_rating_at_rate(10.0, &profile, rate);
    let text = super::cached_chart_info_text(
        true,
        false,
        true,
        11,
        10.0 * f64::from(rate),
        matrix_rating,
    );

    assert_eq!(
        text.as_ref(),
        format!("PNPS: 12.5 | MR: {matrix_rating:.2}")
    );
}

#[test]
fn matrix_rating_cache_reuses_chart_and_rate_result() {
    let mut song = (*super::test_folder_stats_song(0)).clone();
    song.charts[0].matrix_rating = 10.0;
    song.charts[0].matrix_profile = Box::new([
        deadsync_chart::MatrixRatingInput {
            effective_bpm: 180.0,
            measures: 32,
        },
        deadsync_chart::MatrixRatingInput {
            effective_bpm: 300.0,
            measures: 12,
        },
    ]);
    let displayed = super::DisplayedChart {
        song: Arc::new(song),
        chart_ix: 0,
    };
    let chart = &displayed.song.charts[0];
    let mut cache = super::MatrixRatingCache::default();

    let first = cache.resolve(&displayed, chart, 1.25);
    assert_eq!(cache.next, 1);
    assert_eq!(cache.resolve(&displayed, chart, 1.25), first);
    assert_eq!(cache.next, 1, "cache hit should not replace an entry");
    assert_eq!(
        first,
        deadsync_simfile::matrix::matrix_rating_at_rate(
            chart.matrix_rating,
            &chart.matrix_profile,
            1.25,
        )
    );
    assert_ne!(cache.resolve(&displayed, chart, 1.5), first);
    assert_eq!(cache.next, 0);
}

fn song_search_query(state: &super::State) -> Option<&str> {
    match &state.song_search {
        super::select_music_menu::SongSearchState::Open(open) => Some(open.query.as_str()),
        _ => None,
    }
}

fn song_search_scope(
    state: &super::State,
) -> Option<super::select_music_menu::SongSearchScope> {
    match &state.song_search {
        super::select_music_menu::SongSearchState::Open(open) => Some(open.scope),
        _ => None,
    }
}

#[test]
fn enabled_srpg_shop_is_available_without_srpg10_visuals() {
    let mut state = init_placeholder();
    state.policy.interaction.show_srpg_shop = true;
    state.policy.interaction.srpg10_visuals = false;

    let menu = super::build_select_music_menu(&state);

    assert!(
        menu.advanced
            .iter()
            .any(|item| item.action == super::select_music_menu::Action::SrpgShop)
    );
}

#[test]
fn hard_tech_arena_menu_is_opt_in() {
    use super::select_music_menu::Action;
    let mut state = init_placeholder();
    let has_item = |state: &super::State| {
        super::build_select_music_menu(state).standalone.iter()
            .any(|item| matches!(item.action, Action::HardTechArena))
    };
    assert!(!has_item(&state));
    state.hard_tech_arena_enabled = true;
    assert!(has_item(&state));
    let _ = super::dispatch_menu_action(&mut state, Action::HardTechArena, profile_data::PlayerSide::P2);
    assert!(state.hard_tech_arena_requested);
    assert!(state.select_music_menu.is_hidden());
}

#[test]
fn two_joined_players_change_style_like_simply_love_sort_menu() {
    use super::select_music_menu::Action;
    let styles = |play_style| {
        let mut state = init_placeholder();
        state.session.play_style = play_style;
        state.session.joined = [true, true];
        super::build_select_music_menu(&state)
            .styles
            .unwrap_or_default()
            .into_iter()
            .map(|item| (item.action, item.bottom_label.to_string()))
            .collect::<Vec<_>>()
    };
    for (versus, couple, routine) in [
        (
            profile_data::PlayStyle::Versus,
            profile_data::PlayStyle::Couple,
            profile_data::PlayStyle::Routine,
        ),
        (
            profile_data::PlayStyle::PumpVersus,
            profile_data::PlayStyle::PumpCouple,
            profile_data::PlayStyle::PumpRoutine,
        ),
    ] {
        let couples = (Action::SwitchToRoutine, "Couples".to_string());
        let half_couple = (Action::SwitchToCouple, "Half Couple".to_string());
        let to_versus = (Action::SwitchToVersus, "Versus".to_string());
        assert_eq!(styles(versus), [couples.clone(), half_couple.clone()]);
        assert_eq!(styles(couple), [to_versus.clone(), couples]);
        assert_eq!(styles(routine), [to_versus, half_couple]);
    }
}

#[test]
fn disabled_srpg_shop_stays_hidden_with_srpg10_visuals() {
    let mut state = init_placeholder();
    state.policy.interaction.show_srpg_shop = false;
    state.policy.interaction.srpg10_visuals = true;

    let menu = super::build_select_music_menu(&state);

    assert!(
        menu.advanced
            .iter()
            .all(|item| item.action != super::select_music_menu::Action::SrpgShop)
    );
}

#[test]
fn select_music_intro_stops_after_tweens_finish() {
    deadlib_present::runtime::clear_all();
    let mut actors = Vec::new();

    super::push_sl_select_music_bg_flash(&mut actors, 0.0);
    super::push_sl_select_music_wheel_cascade_mask(&mut actors, 0.0);
    assert_eq!(actors.len(), 27);

    actors.clear();
    super::push_sl_select_music_bg_flash(&mut actors, super::SL_WHEEL_CASCADE_TOTAL_SECONDS);
    super::push_sl_select_music_wheel_cascade_mask(
        &mut actors,
        super::SL_WHEEL_CASCADE_TOTAL_SECONDS,
    );
    assert_eq!(actors.len(), 27);

    actors.clear();
    super::push_sl_select_music_bg_flash(
        &mut actors,
        super::SL_WHEEL_CASCADE_TOTAL_SECONDS + 0.001,
    );
    super::push_sl_select_music_wheel_cascade_mask(
        &mut actors,
        super::SL_WHEEL_CASCADE_TOTAL_SECONDS + 0.001,
    );
    assert_eq!(actors.len(), 1);

    actors.clear();
    super::push_sl_select_music_bg_flash(&mut actors, super::SL_BG_FLASH_TOTAL_SECONDS);
    super::push_sl_select_music_wheel_cascade_mask(
        &mut actors,
        super::SL_BG_FLASH_TOTAL_SECONDS,
    );
    assert_eq!(actors.len(), 1);

    actors.clear();
    super::push_sl_select_music_bg_flash(&mut actors, super::SL_BG_FLASH_TOTAL_SECONDS + 0.001);
    super::push_sl_select_music_wheel_cascade_mask(
        &mut actors,
        super::SL_BG_FLASH_TOTAL_SECONDS + 0.001,
    );
    assert!(actors.is_empty());
    deadlib_present::runtime::clear_all();
}

#[test]
fn banner_texture_key_preserves_dynamic_and_fallback_selection() {
    let mut state = init_placeholder();
    state.current_banner_key = Arc::<str>::from("dynamic/banner-key");
    state.policy.media.show_banners = true;

    let dynamic = banner_texture_key(&state);
    assert_eq!(dynamic.as_ref(), "dynamic/banner-key");
    assert!(Arc::ptr_eq(&dynamic, &state.current_banner_key));

    state.policy.media.show_banners = false;
    state.active_color_index = -1;
    let fallback_a = banner_texture_key(&state);
    let fallback_b = banner_texture_key(&state);
    assert_eq!(fallback_a.as_ref(), "banner12.png");
    assert!(Arc::ptr_eq(&fallback_a, &fallback_b));
}

#[test]
fn shared_select_music_view_keeps_the_focused_song_and_stage_prompt() {
    use super::MusicWheelEntry;

    let mut state = init_placeholder();
    let selected = test_song("First chart");
    state.entries = vec![
        MusicWheelEntry::PackHeader {
            name: Arc::from("Pack"),
            original_index: 0,
            banner_path: None,
            song_count: 2,
            pack_key: Some(Arc::from("Pack")),
            parent_series: None,
        },
        MusicWheelEntry::Song(Arc::clone(&selected)),
        MusicWheelEntry::Song(test_song("Second chart")),
    ];
    state.selected_index = 1;
    state.selected_steps_index = 3;
    state.session.joined = [false, true];
    state.expanded_pack_name = Some(Arc::from("Pack"));
    state.current_banner_key = Arc::from("selected/banner");
    state.policy.media.show_banners = true;
    state.policy.presentation.show_stage_display = true;
    super::sync_song_launch_prompt(&mut state, super::SongLaunchPrompt::OfferOptions);

    let view = super::select_music_view(&state, 4, Some(&state.current_banner_key));
    let center = super::SELECT_MUSIC_WHEEL_ROWS / 2;
    assert_eq!(view.rows[0].unwrap().title, "Second chart");
    assert_eq!(view.rows[1].unwrap().title, "Pack");
    assert!(view.rows[center - 1].unwrap().expanded);
    assert_eq!(view.rows[center].unwrap().title, "First chart");
    assert_eq!(view.rows[center + 1].unwrap().title, "Second chart");
    assert_eq!(view.song.unwrap().title, selected.title);
    assert_eq!(view.stage_number, Some(4));
    assert_eq!(view.prompt, super::SelectMusicPrompt::OfferOptions);
    assert!(view.players[1].joined);
    assert_eq!(view.players[1].step_index, 3);
    assert!(Arc::ptr_eq(view.banner_texture.unwrap(), &state.current_banner_key));

    state.test_input_overlay_visible = true;
    let unrelated: Arc<str> = Arc::from("other/banner");
    let view = super::select_music_view(&state, 4, Some(&unrelated));
    assert_eq!(view.prompt, super::SelectMusicPrompt::Hidden);
    assert!(view.banner_texture.is_none());
}

#[test]
fn info_box_cache_preserves_children_and_refreshes_changed_content() {
    let mut cache = super::InfoBoxActorCache::default();
    let labels = super::SelectMusicLabels::load();
    let first = cache.resolve(
        320.0,
        &labels,
        Arc::from("Artist A"),
        Arc::from("120"),
        Arc::from("2:00"),
    );
    let expected = super::build_info_box_children(
        cache
            .key
            .as_ref()
            .expect("cache should retain its input key"),
        320.0,
    );
    assert_eq!(format!("{expected:?}"), format!("{:?}", first.as_ref()));

    let repeated = cache.resolve(
        320.0,
        &labels,
        Arc::from("Artist A"),
        Arc::from("120"),
        Arc::from("2:00"),
    );
    assert!(Arc::ptr_eq(&first, &repeated));

    let changed = cache.resolve(
        320.0,
        &labels,
        Arc::from("Artist B"),
        Arc::from("120"),
        Arc::from("2:00"),
    );
    assert!(!Arc::ptr_eq(&first, &changed));
}

#[test]
fn info_text_front_cache_preserves_hits_changes_and_normalization() {
    let first = super::format_chart_length(197);
    let repeated = super::format_chart_length(197);
    assert!(Arc::ptr_eq(&first, &repeated));
    assert_eq!(first, super::format_chart_length_hashed(197));

    let changed = super::format_chart_length(198);
    assert_ne!(first, changed);
    assert_eq!(changed, super::format_chart_length_hashed(198));
    assert_eq!(
        super::format_bpm_with_rate(Some((128.0, 184.0)), f32::NAN),
        super::format_bpm_with_rate_hashed(128.0, 184.0, 1.0),
    );
    assert_eq!(
        super::format_padded_time(-10.0),
        super::format_padded_time_hashed(0),
    );
}

#[test]
fn flattened_breakdown_children_preserve_parent_offset_and_z() {
    let mut actors = Vec::new();
    super::push_flat_breakdown_child(
        &mut actors,
        crate::act!(quad: align(0.0, 0.0): xy(4.0, 6.0): setsize(8.0, 10.0): z(2)),
        100.0,
        200.0,
        51,
    );
    let deadlib_present::actors::Actor::Sprite { offset, z, .. } = &actors[0] else {
        panic!("flattened quad should remain a sprite actor");
    };
    assert_eq!(*offset, [104.0, 206.0]);
    assert_eq!(*z, 53);
}

#[test]
fn downloads_overlay_f5_queues_failed_retry() {
    let mut state = init_placeholder();
    state.downloads_overlay = super::select_music_menu::show_downloads_overlay();
    state.downloads.push(crate::views::SelectMusicDownloadView {
        name: "Timed Out Unlock".to_string(),
        current_bytes: 512,
        total_bytes: 1_024,
        complete: true,
        error_message: Some("timed out".to_string()),
    });

    let consumed =
        handle_downloads_overlay_raw_key(&mut state, Some(&raw_key(KeyCode::F5, true, false)));
    assert!(consumed);
    assert!(matches!(
        state.pending_online.as_slice(),
        [crate::SimplyLoveOnlineRequest::RetryUnlockDownloads]
    ));

    state.pending_online.clear();
    let consumed =
        handle_downloads_overlay_raw_key(&mut state, Some(&raw_key(KeyCode::F5, true, true)));
    assert!(consumed);
    assert!(state.pending_online.is_empty());
}

#[test]
fn solo_runtime_side_tracks_double_p2_runtime_side() {
    assert_eq!(
        solo_runtime_side(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P1
        ),
        profile_data::PlayerSide::P1
    );
    assert_eq!(
        solo_runtime_side(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P2
        ),
        profile_data::PlayerSide::P2
    );
    assert_eq!(
        solo_runtime_side(
            profile_data::PlayStyle::Double,
            profile_data::PlayerSide::P1
        ),
        profile_data::PlayerSide::P1
    );
    assert_eq!(
        solo_runtime_side(
            profile_data::PlayStyle::Double,
            profile_data::PlayerSide::P2
        ),
        profile_data::PlayerSide::P2
    );
}

#[test]
fn pattern_info_select_code_matches_itgmania_timing() {
    let start = Instant::now();
    let mut state = super::PatternInfoState::default();

    assert!(!super::register_pattern_info_select(
        &mut state,
        profile_data::PlayerSide::P1,
        start,
    ));
    assert!(!super::register_pattern_info_select(
        &mut state,
        profile_data::PlayerSide::P1,
        start + Duration::from_millis(601),
    ));
    assert!(!state.visible[0]);

    // The 0.6s boundary is inclusive, and the newest press remains in the
    // queue so each subsequent quick press matches the preceding one.
    assert!(super::register_pattern_info_select(
        &mut state,
        profile_data::PlayerSide::P1,
        start + Duration::from_millis(1201),
    ));
    assert!(state.visible[0]);
    assert!(super::register_pattern_info_select(
        &mut state,
        profile_data::PlayerSide::P1,
        start + Duration::from_millis(1801),
    ));
    assert!(!state.visible[0]);
    assert!(!state.visible[1]);
}

#[test]
fn pattern_info_select_code_is_per_player() {
    let start = Instant::now();
    let mut state = super::PatternInfoState::default();

    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        assert!(!super::register_pattern_info_select(
            &mut state, side, start,
        ));
    }
    assert!(super::register_pattern_info_select(
        &mut state,
        profile_data::PlayerSide::P2,
        start + Duration::from_millis(300),
    ));

    assert_eq!(state.visible, [false, true]);
}

fn input_event(action: VirtualAction, source: InputSource, pressed: bool) -> InputEvent {
    input_event_at(action, source, 0, pressed, Instant::now())
}

fn input_event_at(
    action: VirtualAction,
    source: InputSource,
    input_slot: u32,
    pressed: bool,
    timestamp: Instant,
) -> InputEvent {
    InputEvent {
        action,
        input_slot,
        pressed,
        source,
        timestamp,
        timestamp_host_nanos: 0,
        stored_at: timestamp,
        emitted_at: timestamp,
    }
}

fn assert_stop_then_consume(result: ThemeInputResult) {
    assert!(result.consumed);
    assert!(matches!(
        result.effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::StopMusic
        ))
    ));
}

fn assert_ignored(result: ThemeInputResult) {
    assert!(!result.consumed);
    assert!(matches!(result.effect, ThemeEffect::None));
}

/// The key was swallowed without scheduling any work, which is how the open
/// song search overlay reports that it owns the keyboard.
fn assert_consumed_quiet(result: ThemeInputResult) {
    assert!(result.consumed);
    assert!(matches!(result.effect, ThemeEffect::None));
}

/// Opening the song-search overlay also queues an off-thread ranking request,
/// so the consumed result carries stop-music followed by the search request.
fn assert_stop_search_consume(result: ThemeInputResult) {
    assert!(result.consumed);
    let ThemeEffect::Batch(effects) = result.effect else {
        panic!("expected stop-music + search request on the consumed input");
    };
    assert!(
        matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::StopMusic
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(_)),
            ]
        ),
        "unexpected open-search effect batch: {effects:?}"
    );
}

/// A rebuild-triggering search edit (typing) queues an off-thread ranking
/// request, so the returned effect is either that request or `None` when the
/// edit changed nothing. Typed text is only reported as consumed when it
/// scheduled that request.
fn assert_search_request_or_none(result: ThemeInputResult) {
    match result.effect {
        ThemeEffect::None => assert!(
            !result.consumed,
            "typed text that changed nothing must not be consumed"
        ),
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(_)) => {
            assert!(result.consumed, "a queued search request counts as work");
        }
        other => panic!("expected a search request or none, got {other:?}"),
    }
}

/// A rebuild-triggering action that also consumes input (Tab complete,
/// Shift+Tab scope toggle, Backspace) consumes the key and carries the
/// search request, or no effect at all when nothing rebuilt.
fn assert_search_then_consume(result: ThemeInputResult) {
    assert!(result.consumed);
    assert!(
        matches!(
            result.effect,
            ThemeEffect::None
                | ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(_))
        ),
        "expected consume (with optional search), got {:?}",
        result.effect
    );
}

#[test]
fn embedded_profile_consumer_preserves_sound_before_selection() {
    crate::tests::init_paths();
    let mut state = init_placeholder();
    let mut overlay = profile_boxes::init(ProfilePickerView::default());
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::set_joined(&mut overlay, true, false);
    state.profile_switch_overlay = Some(overlay);
    let mut effects = Vec::with_capacity(2);

    let effect = handle_profile_switch_overlay_input(
        &mut state,
        &input_event(VirtualAction::p1_start, InputSource::Keyboard, true),
        &mut effects,
    );
    append_pending_runtime(&mut state, effect, &mut effects);

    assert!(state.profile_switch_overlay.is_none());
    assert_eq!(effects.len(), 2);
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        )) if *path == "assets/sounds/start.ogg"
    ));
    assert!(matches!(
        &effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::Select {
                fast_switch: true,
                ..
            }
        ))
    ));
}

#[test]
fn embedded_profile_consumer_forwards_sound_only_effects() {
    crate::tests::init_paths();
    let mut overlay = profile_boxes::init(ProfilePickerView::default());
    profile_boxes::set_joined(&mut overlay, false, false);
    let mut effects = Vec::with_capacity(1);
    let outcome = profile_boxes::handle_input(
        &mut overlay,
        &input_event(VirtualAction::p1_start, InputSource::Keyboard, true),
        &mut effects,
    );

    assert_eq!(outcome, profile_boxes::InputOutcome::Continue);
    assert!(matches!(
        effects.as_slice(),
        [ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        ))] if *path == "assets/sounds/start.ogg"
    ));
}

#[test]
fn embedded_profile_consumer_suppresses_cancel_navigation() {
    crate::tests::init_paths();
    let mut state = init_placeholder();
    let mut overlay = profile_boxes::init(ProfilePickerView::default());
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::set_joined(&mut overlay, false, false);
    state.profile_switch_overlay = Some(overlay);
    let mut effects = Vec::with_capacity(1);

    let effect = handle_profile_switch_overlay_input(
        &mut state,
        &input_event(VirtualAction::p1_back, InputSource::Keyboard, true),
        &mut effects,
    );
    append_pending_runtime(&mut state, effect, &mut effects);

    assert!(state.profile_switch_overlay.is_none());
    assert!(effects.is_empty());
}

fn late_join_chart_state(
    style: profile_data::PlayStyle,
    active_side: profile_data::PlayerSide,
    difficulties: &[&str],
    selected_steps: usize,
) -> super::State {
    let mut song = (*super::test_folder_stats_song(0)).clone();
    let template = song.charts[0].clone();
    song.charts = difficulties
        .iter()
        .enumerate()
        .map(|(index, difficulty)| {
            let mut chart = template.clone();
            chart.chart_type = style.chart_type().to_string();
            chart.difficulty = (*difficulty).to_string();
            chart.description = format!("Chart {index}");
            chart.short_hash = format!("join-{index}");
            chart.music_path = Some(PathBuf::from("Songs/Join/music.ogg"));
            chart.max_nps = 4.0 * (index + 1) as f64;
            chart.measure_nps_vec = vec![chart.max_nps];
            chart.measure_seconds_vec = vec![0.0];
            chart
        })
        .collect();
    let mut incompatible = template;
    incompatible.chart_type = "dance-double".to_string();
    song.charts.push(incompatible);

    let mut state = init_placeholder();
    state.session.play_style = style;
    state.session.player_side = active_side;
    state.session.joined = [
        active_side == profile_data::PlayerSide::P1,
        active_side == profile_data::PlayerSide::P2,
    ];
    state.entries = vec![super::MusicWheelEntry::Song(Arc::new(song))];
    state.selected_index = 0;
    state.selected_steps_index = selected_steps;
    state.preferred_difficulty_index = 4;
    state.p2_selected_steps_index = 2;
    state.p2_preferred_difficulty_index = 2;
    state.policy.media.show_previews = false;
    super::prime_displayed_chart_data(&mut state);
    state
}

fn assert_late_join_charts_and_density(state: &mut super::State, expected: [usize; 2]) {
    assert_eq!(
        [state.selected_steps_index, state.p2_selected_steps_index],
        expected
    );
    let super::MusicWheelEntry::Song(song) = &state.entries[state.selected_index] else {
        panic!("expected selected song");
    };
    let song = song.clone();
    let charts = expected.map(|index| {
        song.chart_for_steps_index(state.session.play_style.chart_type(), index)
            .expect("selection must resolve to a compatible chart")
    });
    for (displayed, chart) in [
        state.displayed_chart_p1.as_ref(),
        state.displayed_chart_p2.as_ref(),
    ]
    .into_iter()
    .zip(charts)
    {
        let displayed = displayed.expect("chart details must be available immediately");
        assert_eq!(
            displayed.song.charts[displayed.chart_ix].short_hash,
            chart.short_hash
        );
    }

    let mut graphs = [None, None];
    for _ in 0..12 {
        let mut effects = Vec::new();
        super::update(
            state,
            1.0 / 60.0,
            &super::SmxAssignmentView::default(),
            &mut effects,
        );
        for effect in effects {
            if let ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::DensityGraph { slot, chart_opt },
            )) = effect
            {
                let index = match slot {
                    super::DensityGraphSlot::SelectMusicP1 => 0,
                    super::DensityGraphSlot::SelectMusicP2 => 1,
                };
                graphs[index] = chart_opt;
            }
        }
        if graphs.iter().all(Option::is_some) {
            break;
        }
    }
    for (graph, chart) in graphs.into_iter().zip(charts) {
        let graph = graph.expect("density must refresh without moving the wheel");
        assert!(!graph.measure_nps_vec.is_empty());
        assert_eq!(graph.max_nps, chart.max_nps);
        assert_eq!(graph.measure_nps_vec, chart.measure_nps_vec);
        assert_eq!(graph.measure_seconds_vec, chart.measure_seconds_vec);
    }
    assert_eq!(
        [state.selected_steps_index, state.p2_selected_steps_index],
        expected
    );
}

#[test]
fn late_join_guest_uses_first_playable_chart_and_retains_expert() {
    use profile_data::{PlayStyle, PlayerSide};
    for (single, versus) in [
        (PlayStyle::Single, PlayStyle::Versus),
        (PlayStyle::PumpSingle, PlayStyle::PumpVersus),
    ] {
        for active_side in [PlayerSide::P1, PlayerSide::P2] {
            for (difficulties, first) in [
                (&["Challenge"][..], 4),
                (&["Hard", "Challenge"][..], 3),
                (&["Easy", "Challenge"][..], 1),
            ] {
                for preferred in [2, 4] {
                    let mut state = late_join_chart_state(single, active_side, difficulties, 4);
                    let join_side = if active_side == PlayerSide::P1 {
                        PlayerSide::P2
                    } else {
                        PlayerSide::P1
                    };
                    let joined = super::SelectMusicSessionView {
                        play_style: versus,
                        joined: [true, true],
                        ..state.session
                    };
                    super::apply_player_join(&mut state, joined, join_side, [preferred; 2]);
                    let expected = if active_side == PlayerSide::P1 {
                        [4, first]
                    } else {
                        [first, 4]
                    };
                    assert_late_join_charts_and_density(&mut state, expected);

                    // Confirming the already assigned Guest profile must not
                    // replace either current chart with its saved preference.
                    super::apply_profile_preferences(&mut state, [None, None]);
                    assert_late_join_charts_and_density(&mut state, expected);
                    let incumbent_preferred = if active_side == PlayerSide::P1 {
                        state.preferred_difficulty_index
                    } else {
                        state.p2_preferred_difficulty_index
                    };
                    assert_eq!(incumbent_preferred, 4);
                }
            }
        }
    }
}

#[test]
fn late_join_retains_selected_edit_and_supports_edit_only_song() {
    use profile_data::{PlayStyle, PlayerSide};
    for active_side in [PlayerSide::P1, PlayerSide::P2] {
        let mut state =
            late_join_chart_state(PlayStyle::Single, active_side, &["Edit", "Edit"], 6);
        let join_side = if active_side == PlayerSide::P1 {
            PlayerSide::P2
        } else {
            PlayerSide::P1
        };
        let joined = super::SelectMusicSessionView {
            play_style: PlayStyle::Versus,
            joined: [true, true],
            ..state.session
        };
        super::apply_player_join(&mut state, joined, join_side, [2; 2]);
        super::apply_profile_preferences(&mut state, [None, None]);
        let expected = if active_side == PlayerSide::P1 {
            [6, 5]
        } else {
            [5, 6]
        };
        assert_late_join_charts_and_density(&mut state, expected);
    }
}

#[test]
fn late_join_changed_profile_resolves_missing_preference_without_resetting_partner() {
    use profile_data::{PlayStyle, PlayerSide};
    for active_side in [PlayerSide::P1, PlayerSide::P2] {
        let mut state = late_join_chart_state(
            PlayStyle::Single,
            active_side,
            &["Easy", "Hard", "Challenge"],
            4,
        );
        let join_side = if active_side == PlayerSide::P1 {
            PlayerSide::P2
        } else {
            PlayerSide::P1
        };
        let joined = super::SelectMusicSessionView {
            play_style: PlayStyle::Versus,
            joined: [true, true],
            ..state.session
        };
        super::apply_player_join(&mut state, joined, join_side, [2; 2]);
        let preferences = if join_side == PlayerSide::P1 {
            [Some(2), None]
        } else {
            [None, Some(2)]
        };
        super::apply_profile_preferences(&mut state, preferences);
        // Missing Medium is equally far from Easy and Hard: the first wins.
        let expected = if active_side == PlayerSide::P1 {
            [4, 1]
        } else {
            [1, 4]
        };
        assert_late_join_charts_and_density(&mut state, expected);
    }
}

#[test]
fn late_join_profile_selection_emits_fast_request() {
    crate::tests::init_paths();
    let joining_side = profile_data::PlayerSide::P2;
    let mut overlay = profile_boxes::init_late_join(
        ProfilePickerView::default(),
        joining_side,
        std::array::from_fn(|_| profile_data::ActiveProfile::Guest),
    );
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::enter_late_join(&mut overlay, joining_side);

    let mut effects = Vec::with_capacity(2);
    let outcome = profile_boxes::handle_input(
        &mut overlay,
        &input_event(VirtualAction::p2_start, InputSource::Keyboard, true),
        &mut effects,
    );
    assert_eq!(outcome, profile_boxes::InputOutcome::Selected);
    assert!(matches!(
        &effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::Select {
                p1_joined: true,
                p2_joined: true,
                fast_switch: true,
                ..
            }
        ))
    ));
}

#[test]
fn opening_late_join_returns_its_preview_stop_request() {
    crate::tests::init_paths();
    let mut state = init_placeholder();

    let effect = open_late_join_profile_overlay(&mut state, profile_data::PlayerSide::P2);

    assert!(matches!(
        effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::StopMusic
        ))
    ));
    assert!(state.pending_audio.is_empty());
    assert!(state.profile_switch_overlay.is_some());
}

fn test_song(title: &str) -> Arc<SongData> {
    Arc::new(SongData {
        simfile_path: PathBuf::from(format!("{title}.ssc")),
        title: title.to_string(),
        subtitle: String::new(),
        translit_title: String::new(),
        translit_subtitle: String::new(),
        artist: String::new(),
        translit_artist: String::new(),
        genre: String::new(),
        banner_path: None,
        background_path: None,
        background_changes: Vec::new(),
        background_layer2_changes: Vec::new(),
        foreground_changes: Vec::new(),
        background_lua_changes: Vec::new(),
        foreground_lua_changes: Vec::new(),
        has_lua: false,
        cdtitle_path: None,
        music_path: None,
        display_bpm: String::new(),
        offset: 0.0,
        sample_start: None,
        sample_length: None,
        min_bpm: 0.0,
        max_bpm: 0.0,
        normalized_bpms: String::new(),
        song_timing: None,
        music_length_seconds: 0.0,
        first_second: 0.0,
        total_length_seconds: 0,
        precise_last_second_seconds: 0.0,
        precise_note_first_second_seconds: None,
        precise_note_last_second_seconds: None,
        last_second_hint: 0.0,
        charts: Vec::new(),
    })
}

fn test_song_with_music(title: &str, path: &str) -> Arc<SongData> {
    let mut song = (*test_song(title)).clone();
    song.music_path = Some(PathBuf::from(path));
    Arc::new(song)
}

fn folder_stats_state() -> super::State {
    let song = super::test_folder_stats_song(0);
    let entries = vec![
        super::MusicWheelEntry::PackHeader {
            name: Arc::from("Folder Stats Pack"),
            original_index: 0,
            banner_path: Some(Arc::from(PathBuf::from("folder-stats.png"))),
            song_count: 1,
            pack_key: Some(Arc::from("folder-stats-pack")),
            parent_series: None,
        },
        super::MusicWheelEntry::Song(song.clone()),
    ];
    let hard_hash = song.charts[3].short_hash.clone();
    let mut state = init_placeholder();
    state.all_entries = entries.clone().into();
    state.group_entries = entries.clone().into();
    state.folder_stats = super::FolderStatsCache::new(&entries);
    state.entries = entries;
    state.selected_index = 1;
    state.sort_mode = WheelSortMode::Group;
    state.history.sides[0].available = true;
    state.history.sides[0].cached_scores.push((
        hard_hash,
        deadsync_score::CachedScore {
            grade: deadsync_score::Grade::Tier02,
            score_percent: 0.95,
            lamp_index: None,
            lamp_judge_count: None,
        },
    ));
    state
}

#[test]
fn folder_stats_index_resolves_header_and_song_without_scanning() {
    let mut state = folder_stats_state();

    let (song_pack, song_name, song_banner) =
        super::selected_group_header_for_folder_stats(&state).expect("song pack");
    assert_eq!(song_pack, 0);
    assert_eq!(song_name, "Folder Stats Pack");
    assert_eq!(
        song_banner.map(Arc::as_ref),
        Some(Path::new("folder-stats.png"))
    );
    assert_eq!(
        state.folder_stats.packs[0].banner_texture_key.as_deref(),
        Some("folder-stats.png")
    );
    assert_eq!(state.folder_stats.packs[0].entry_range, 1..2);

    state.selected_index = 0;
    let (header_pack, header_name, _) =
        super::selected_group_header_for_folder_stats(&state).expect("header pack");
    assert_eq!(header_pack, song_pack);
    assert_eq!(header_name, "Folder Stats Pack");
}

#[test]
fn folder_stats_text_keeps_zmod_maxwidth_before_frame_scale() {
    let mut state = folder_stats_state();
    state.session.guest[0] = false;
    let mut actors = Vec::new();

    super::push_folder_stats_overlay(
        &mut actors,
        &state,
        &deadlib_assets::AssetManager::<()>::new(),
        profile_data::PlayerSide::P1,
        "Rairly",
        "dance-single",
        None,
        3,
        false,
    );

    let deadlib_present::actors::Actor::Frame { children, .. } = &actors[0] else {
        panic!("folder stats should be an actor frame");
    };
    for expected in ["Folder Stats Pack", "Rairly"] {
        let deadlib_present::actors::Actor::Text {
            max_width,
            max_w_pre_zoom,
            ..
        } = children
            .iter()
            .find(|actor| {
                matches!(
                    actor,
                    deadlib_present::actors::Actor::Text { content, .. }
                        if content.as_str() == expected
                )
            })
            .expect("folder and profile names should be rendered")
        else {
            unreachable!();
        };
        assert_eq!(*max_width, Some(200.0));
        assert!(*max_w_pre_zoom);
    }
}

#[cfg(feature = "reference-tests")]
#[test]
fn folder_stats_renders_imported_quints_after_history_refresh() {
    use deadsync_online::arrowcloud::scores_from_retrieve_entry_map;

    let mut state = folder_stats_state();
    state.session.guest[0] = false;
    let assets = deadlib_assets::AssetManager::<()>::new();
    // Arrow-Cloud/theme v20260901.2, PerPlayer/FolderStats.lua: show
    // columns from the best earned grade down to one star, including quints.
    for (ex_percent, star_counts, sprite_states) in [
        (99.99, [0, 1, 0, 0, 0], [1, 2, 3, 4].as_slice()),
        (100.0, [1, 0, 0, 0, 0], [0, 1, 2, 3, 4].as_slice()),
    ] {
        let wire = serde_json::json!({
            "3": {"score": "100.00", "grade": "Quad"},
            "2": {"score": ex_percent}
        }).to_string();
        let imported = deadlib_serialize::json::decode_str(&wire).unwrap();
        let score = scores_from_retrieve_entry_map(&imported)
            .to_cached_itg_score()
            .unwrap();
        let mut history = state.history.clone();
        history.sides[0].cached_scores[0].1 = score;
        reset_preview_after_gameplay(&mut state, history);

        let summary = super::build_folder_stats_summary(
            &state,
            0,
            profile_data::PlayerSide::P1,
            "dance-single",
            "Hard",
        );
        assert_eq!(summary.count_charts, 1);
        assert_eq!(summary.passes, 1);
        assert_eq!(summary.star_counts, star_counts);

        let mut actors = Vec::new();
        super::push_folder_stats_overlay(
            &mut actors,
            &state,
            &assets,
            profile_data::PlayerSide::P1,
            "Player",
            "dance-single",
            None,
            3,
            false,
        );
        let Actor::Frame { children, .. } = &actors[0] else {
            panic!("folder stats should be an actor frame");
        };
        let grade_cells: Vec<_> = children
            .iter()
            .filter_map(|actor| match actor {
                Actor::Sprite {
                    source,
                    cell: Some((cell, _)),
                    visible: true,
                    ..
                } if source.texture_key() == Some("grades/grades 1x19.png") => Some(*cell),
                _ => None,
            })
            .collect();
        assert_eq!(grade_cells, sprite_states);
        let grade_counts: Vec<u32> = children
            .iter()
            .filter_map(|actor| match actor {
                Actor::Text { content, .. } => content.as_str().parse().ok(),
                _ => None,
            })
            .collect();
        let expected_counts: Vec<_> = sprite_states
            .iter()
            .map(|&cell| star_counts[cell as usize])
            .collect();
        assert_eq!(grade_counts, expected_counts);
        assert!(children.iter().any(|actor| matches!(
            actor,
            Actor::Text { content, .. } if content.as_str() == "Total Hard: 1/1"
        )));
    }
}

#[test]
fn folder_stats_summary_memoizes_and_invalidates_with_history() {
    let mut state = folder_stats_state();

    let summary = super::build_folder_stats_summary(
        &state,
        0,
        profile_data::PlayerSide::P1,
        "dance-single",
        "Hard",
    );
    assert_eq!(summary.count_charts, 1);
    assert_eq!(summary.passes, 1);
    assert_eq!(
        state.folder_stats.summaries.borrow()[0].by_side_chart[0][0].len(),
        1
    );
    assert_eq!(
        super::build_folder_stats_summary(
            &state,
            0,
            profile_data::PlayerSide::P1,
            "dance-single",
            "Hard",
        ),
        summary
    );

    let mut history = crate::views::SelectMusicHistoryView::default();
    history.sides[0].available = true;
    reset_preview_after_gameplay(&mut state, history);
    assert!(state.folder_stats.summaries.borrow()[0].by_side_chart[0][0].is_empty());
    let refreshed = super::build_folder_stats_summary(
        &state,
        0,
        profile_data::PlayerSide::P1,
        "dance-single",
        "Hard",
    );
    assert_eq!(refreshed.count_charts, 1);
    assert_eq!(refreshed.passes, 0);

    // Pump styles reuse their summaries instead of rescanning every frame.
    for (index, chart_type) in [(2, "pump-single"), (3, "pump-double")] {
        let pump = super::build_folder_stats_summary(
            &state,
            0,
            profile_data::PlayerSide::P1,
            chart_type,
            "Hard",
        );
        assert_eq!(
            state.folder_stats.summaries.borrow()[0].by_side_chart[0][index].get("Hard"),
            Some(&pump)
        );
    }
}

fn test_running_sync_overlay() -> super::NullOrDieOverlayData {
    let cols = 2;
    let digest_rows = 2;
    super::NullOrDieOverlayData {
        simfile_path: PathBuf::from("song.ssc"),
        song_title: "Sync Test".to_string(),
        chart_label: "Hard".to_string(),
        kernel_target: crate::SimplyLoveSyncKernelTarget::Digest,
        kernel_type: crate::SimplyLoveSyncKernel::Rising,
        graph_mode: deadsync_config::theme::SyncGraphMode::PostKernelFingerprint,
        graph_orientation: null_or_die::GraphOrientation::Vertical,
        graph_origin: deadsync_config::null_or_die::GraphOrigin::Bottom,
        confidence_threshold: 0.8,
        cols,
        freq_rows: 0,
        total_beats: digest_rows,
        digest_rows,
        times_ms: Vec::new(),
        freq_domain: Vec::new(),
        beat_digest: vec![0.1, 0.2, 0.3, 0.4],
        digest_col_sums: Vec::new(),
        post_rows: 0,
        post_kernel: Vec::new(),
        convolution: Vec::new(),
        curve_mesh: None,
        edge_discard: 2,
        beats_processed: digest_rows,
        preview_bias_ms: Some(0.0),
        final_bias_ms: None,
        final_confidence: None,
        result_cached: false,
        phase: super::NullOrDieOverlayPhase::Running,
        phase_changed_at: Instant::now(),
        error_text: None,
        manual_delta_seconds: 0.0,
        nav_held_dir: None,
        nav_held_since: None,
        nav_last_tick_at: None,
        nav_last_sfx_at: None,
        confirm_selection: None,
        presentation_revision: 0,
        presentation: std::cell::RefCell::new(None),
    }
}

fn render_null_or_die_overlay(overlay: &super::NullOrDieOverlayData) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(36);
    super::push_null_or_die_overlay(
        &mut actors,
        overlay,
        0,
        deadsync_config::theme::MachineFont::Wendy,
    );
    actors
}

fn test_song_in_pack(pack: &str, song_dir: &str, title: &str) -> Arc<SongData> {
    Arc::new(SongData {
        simfile_path: PathBuf::from(format!("/songs/{pack}/{song_dir}/song.ssc")),
        title: title.to_string(),
        subtitle: String::new(),
        translit_title: String::new(),
        translit_subtitle: String::new(),
        artist: String::new(),
        translit_artist: String::new(),
        genre: String::new(),
        banner_path: None,
        background_path: None,
        background_changes: Vec::new(),
        background_layer2_changes: Vec::new(),
        foreground_changes: Vec::new(),
        background_lua_changes: Vec::new(),
        foreground_lua_changes: Vec::new(),
        has_lua: false,
        cdtitle_path: None,
        music_path: None,
        display_bpm: String::new(),
        offset: 0.0,
        sample_start: None,
        sample_length: None,
        min_bpm: 0.0,
        max_bpm: 0.0,
        normalized_bpms: String::new(),
        song_timing: None,
        music_length_seconds: 0.0,
        first_second: 0.0,
        total_length_seconds: 0,
        precise_last_second_seconds: 0.0,
        precise_note_first_second_seconds: None,
        precise_note_last_second_seconds: None,
        last_second_hint: 0.0,
        charts: Vec::new(),
    })
}

#[test]
fn lobby_song_path_omits_filesystem_series() {
    let mut song = (*test_song_in_pack("Pack", "Song", "Nested Song")).clone();
    song.simfile_path = PathBuf::from("/songs/Series/Pack/Song/chart.sm");

    assert_eq!(
        super::lobby_song_path(&song, &[PathBuf::from("/songs")]).as_deref(),
        Some("Pack/Song")
    );
}

#[test]
fn replaygain_prewarm_emits_once_and_precedes_later_media() {
    let mut song_a = (*test_song("Song A1")).clone();
    song_a.music_path = Some(PathBuf::from("Pack A/Song A1/music.ogg"));
    let mut song_b = (*test_song("Song A2")).clone();
    song_b.music_path = Some(PathBuf::from("Pack A/Song A2/music.ogg"));

    let mut state = init_placeholder();
    state.expanded_pack_name = Some(Arc::from("Pack A"));
    state.group_entries = vec![
        header("Pack A", 0, 2, Some("Pack A")),
        super::MusicWheelEntry::Song(Arc::new(song_a)),
        super::MusicWheelEntry::Song(Arc::new(song_b)),
    ]
    .into();

    let prewarm = maybe_prewarm_replaygain_for_pack(&mut state, true)
        .expect("expanded pack should request ReplayGain prewarming");
    let later = ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
        crate::SimplyLoveMediaRequest::Banner(None),
    ));
    let ThemeEffect::Batch(effects) = prepend_pending_effect(Some(prewarm), later) else {
        panic!("prewarm and later media work should be batched");
    };
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PrewarmReplayGain(paths)
        )) if paths == &[
            PathBuf::from("Pack A/Song A1/music.ogg"),
            PathBuf::from("Pack A/Song A2/music.ogg"),
        ]
    ));
    assert!(matches!(
        effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(None)
        ))
    ));
    assert!(maybe_prewarm_replaygain_for_pack(&mut state, true).is_none());
}

#[test]
fn confirm_preview_uses_shell_prepared_media_policy() {
    let mut song = (*test_song("Preview Song")).clone();
    song.music_path = Some(PathBuf::from("Pack/Preview Song/music.ogg"));
    song.music_length_seconds = 30.0;
    song.total_length_seconds = 30;
    let song = Arc::new(song);

    let mut disabled = init_placeholder();
    disabled.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    let ThemeEffect::Batch(effects) = handle_confirm(&mut disabled) else {
        panic!("expected the start sound and a confirmed song");
    };
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(_)
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
                super::SongLaunchRequest::Confirm(choice)
            )),
        ] if Arc::ptr_eq(&choice.song, &song)
    ));
    assert!(disabled.currently_playing_preview_song.is_none());

    let mut enabled = init_placeholder();
    enabled.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    enabled.policy.media.show_previews = true;
    enabled.policy.media.preview_loop = true;
    enabled.policy.media.preview_starts_immediately = true;
    let ThemeEffect::Batch(effects) = handle_confirm(&mut enabled) else {
        panic!("start sound and prepared preview request should be batched");
    };
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(_)
        ))
    ));
    assert!(matches!(
        &effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlayMusic { looping: true, .. }
        ))
    ));
    assert_eq!(
        current_preview_path(&enabled),
        Some(Path::new("Pack/Preview Song/music.ogg"))
    );
    let Some(current_song) = enabled.currently_playing_preview_song.as_ref() else {
        panic!("preview should retain the selected wheel song");
    };
    assert!(Arc::ptr_eq(current_song, &song));
}

#[test]
fn scorebox_sync_tracks_the_fetch_phase_per_side() {
    fn side(
        hash: &str,
        leaderboards: deadsync_score::CachedPlayerLeaderboardData,
    ) -> deadsync_theme::views::ScoreboxSideView {
        deadsync_theme::views::ScoreboxSideView {
            joined: true,
            chart_hash: Some(hash.to_string()),
            online_active: true,
            leaderboards: Some(leaderboards),
            ..Default::default()
        }
    }
    fn sync(state: &mut super::State, p1: deadsync_theme::views::ScoreboxSideView) {
        super::sync_runtime_view(
            state,
            crate::views::SelectMusicRuntimeView {
                scoreboxes: Some([p1, deadsync_theme::views::ScoreboxSideView::default()]),
                ..Default::default()
            },
        );
    }
    let loading = deadsync_score::CachedPlayerLeaderboardData::loading;

    let mut state = init_placeholder();
    state.selection_animation_timer = 2.0;
    sync(&mut state, side("a", loading()));
    assert_eq!(state.scorebox_fetch_phase[0].loading_since, Some(2.0));
    assert!(state.scorebox_fetch_phase[0].within_loading_grace(2.1));
    assert_eq!(state.scorebox_fetch_phase[1], Default::default());

    state.selection_animation_timer = 2.2;
    sync(&mut state, side("a", ready_gs_leaderboards()));
    assert_eq!(state.scorebox_fetch_phase[0].ready_at, Some(2.2));
    assert_eq!(state.scorebox_fetch_phase[0].reveal_alpha(2.2), 0.0);
    assert_eq!(state.scorebox_fetch_phase[0].reveal_alpha(3.0), 1.0);

    state.selection_animation_timer = 9.0;
    sync(&mut state, side("b", loading()));
    assert_eq!(
        state.scorebox_fetch_phase[0],
        crate::scorebox::ScoreboxFetchPhase {
            loading_since: Some(9.0),
            ready_at: None,
        }
    );

    state.selection_animation_timer = 9.1;
    sync(&mut state, side("c", ready_gs_leaderboards()));
    assert_eq!(
        state.scorebox_fetch_phase[0],
        crate::scorebox::ScoreboxFetchPhase::default(),
        "a cached chart arrives ready and does not fade in"
    );
}

#[test]
fn leaderboard_refresh_emits_once_when_groovestats_is_active() {
    let mut last_hash = None;
    assert!(
        maybe_refresh_select_music_leaderboard(
            &mut last_hash,
            profile_data::PlayerSide::P1,
            Some("inactive"),
            false,
        )
        .is_none()
    );
    assert!(last_hash.is_none());

    let effect = maybe_refresh_select_music_leaderboard(
        &mut last_hash,
        profile_data::PlayerSide::P1,
        Some("chart"),
        true,
    )
    .expect("active GrooveStats should request a leaderboard refresh");
    assert!(matches!(
        effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
            crate::SimplyLoveOnlineRequest::RefreshPlayerLeaderboard {
                chart_hash,
                side: profile_data::PlayerSide::P1,
                max_entries: 13,
            }
        )) if chart_hash == "chart"
    ));
    assert_eq!(last_hash.as_deref(), Some("chart"));
    assert!(
        maybe_refresh_select_music_leaderboard(
            &mut last_hash,
            profile_data::PlayerSide::P1,
            Some("chart"),
            true,
        )
        .is_none()
    );
}

#[test]
fn gs_scorebox_remains_visible_at_cabinet_aspect_ratio() {
    use deadlib_present::space::{
        Metrics, screen_width, set_current_metrics, set_current_window_px,
    };

    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::Single;
    state.session.player_side = profile_data::PlayerSide::P1;
    state.session.joined = [true, false];
    state.selected_steps_index = 0;
    state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
    state.policy.presentation.show_scorebox = true;
    state.policy.presentation.scorebox_cycle_enabled = true;

    let song = super::test_folder_stats_song(0);
    state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", false);
    let chart_hash = super::immediate_selected_charts(&state, profile_data::PlayStyle::Single)
        [0]
    .expect("test song should have a selected chart")
    .short_hash
    .clone();
    state.scoreboxes[0] = deadsync_theme::views::ScoreboxSideView {
        joined: true,
        chart_hash: Some(chart_hash),
        online_active: true,
        leaderboards: Some(ready_gs_leaderboards()),
        ..Default::default()
    };

    set_current_window_px(3_686, 2_560);
    set_current_metrics(Metrics::centered(691.125, 480.0));
    let logical_width = screen_width();
    let actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
    let gs_logo = actors
        .iter()
        .find_map(|actor| texture_offset(actor, "GrooveStats.png"));
    set_current_window_px(854, 480);
    set_current_metrics(Metrics::centered(854.0, 480.0));

    let [x, _] = gs_logo.expect("narrow Select Music should still construct the GS box");
    assert!(
        (0.0..=logical_width).contains(&x),
        "GS box center {x} should fit within logical width {logical_width}"
    );
}

#[test]
fn sole_versus_gs_scorebox_stays_on_wheel_side() {
    use deadlib_present::space::{
        Metrics, screen_center_x, set_current_metrics, set_current_window_px,
    };

    set_current_window_px(854, 480);
    set_current_metrics(Metrics::centered(854.0, 480.0));
    let wheel_side_min_x = screen_center_x();

    for incumbent in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        for gs_side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            let side_idx = profile_data::player_side_index(gs_side);
            let state = versus_scorebox_state(incumbent, [side_idx == 0, side_idx == 1]);

            let actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
            let [x, _] = actors
                .iter()
                .find_map(|actor| texture_offset(actor, "GrooveStats.png"))
                .expect("the sole active GS side should construct a scorebox");
            assert!(
                x > wheel_side_min_x,
                "incumbent {incumbent:?}, GS side {gs_side:?} placed scorebox at {x}"
            );
        }
    }
}

#[test]
fn dual_versus_gs_scoreboxes_stay_in_player_panes() {
    use deadlib_present::space::{
        Metrics, screen_center_x, set_current_metrics, set_current_window_px,
    };

    set_current_window_px(854, 480);
    set_current_metrics(Metrics::centered(854.0, 480.0));
    let center_x = screen_center_x();
    let state = versus_scorebox_state(profile_data::PlayerSide::P1, [true, true]);
    let actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
    let mut logo_xs: Vec<_> = actors
        .iter()
        .filter_map(|actor| texture_offset(actor, "GrooveStats.png"))
        .map(|[x, _]| x)
        .collect();
    logo_xs.sort_by(f32::total_cmp);

    assert_eq!(logo_xs.len(), 2);
    assert!(logo_xs[0] < center_x);
    assert!(logo_xs[1] > center_x);
}

#[test]
fn queued_audio_preserves_sfx_play_stop_and_follow_up_order() {
    let mut state = init_placeholder();
    super::queue_sfx(&mut state, "assets/sounds/change.ogg");
    let mut song = (*test_song("Preview Song")).clone();
    song.music_path = Some(PathBuf::from("Pack/Preview Song/music.ogg"));
    song.sample_start = Some(3.0);
    song.sample_length = Some(12.0);
    song.music_length_seconds = 60.0;
    let song = Arc::new(song);
    super::sync_preview_song(&mut state, Some(&song), true, true);
    super::clear_preview(&mut state);
    let later = ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
        crate::SimplyLoveMediaRequest::Banner(None),
    ));

    let ThemeEffect::Batch(effects) = append_pending(&mut state, later) else {
        panic!("queued audio and later work should be batched");
    };
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        )) if *path == "assets/sounds/change.ogg"
    ));
    assert!(matches!(
        &effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlayMusic {
                path,
                cut,
                looping: true,
                rate,
            }
        )) if path == &PathBuf::from("Pack/Preview Song/music.ogg")
            && (cut.start_sec - 3.0).abs() <= f64::EPSILON
            && (cut.length_sec - 12.0).abs() <= f64::EPSILON
            && rate.is_finite()
            && *rate > 0.0
    ));
    assert!(matches!(
        effects[2],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::StopMusic
        ))
    ));
    assert!(matches!(
        effects[3],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(None)
        ))
    ));
    assert!(state.pending_audio.is_empty());
}

#[test]
fn pending_runtime_drains_flat_in_contract_order_and_retains_capacity() {
    let mut state = init_placeholder();
    state
        .pending_profile
        .push(crate::SimplyLoveProfileRequest::SetMusicRate(1.25));
    state
        .pending_hardware
        .push(crate::SimplyLoveHardwareRequest::ReenableSmxAutoLights);
    state
        .pending_audio
        .push(deadsync_theme::AudioRequest::StopMusic);
    state
        .pending_sync
        .push(crate::SimplyLoveSyncRequest::CancelAnalysis(
            crate::SimplyLoveSyncOwner::SelectMusicSong,
        ));
    state
        .pending_online
        .push(crate::SimplyLoveOnlineRequest::Reinitialize);
    let capacities = [
        state.pending_profile.capacity(),
        state.pending_hardware.capacity(),
        state.pending_audio.capacity(),
        state.pending_sync.capacity(),
        state.pending_online.capacity(),
    ];
    let mut effects = Vec::with_capacity(8);

    super::append_pending_runtime(
        &mut state,
        ThemeEffect::Navigate(super::Screen::Menu),
        &mut effects,
    );

    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::SetMusicRate(rate)
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Hardware(
                crate::SimplyLoveHardwareRequest::ReenableSmxAutoLights
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::StopMusic
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                crate::SimplyLoveSyncRequest::CancelAnalysis(
                    crate::SimplyLoveSyncOwner::SelectMusicSong
                )
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
                crate::SimplyLoveOnlineRequest::Reinitialize
            )),
            ThemeEffect::Navigate(super::Screen::Menu),
        ] if (*rate - 1.25).abs() <= f32::EPSILON
    ));
    assert_eq!(
        [
            state.pending_profile.capacity(),
            state.pending_hardware.capacity(),
            state.pending_audio.capacity(),
            state.pending_sync.capacity(),
            state.pending_online.capacity(),
        ],
        capacities
    );
    assert!(
        state.pending_profile.is_empty()
            && state.pending_hardware.is_empty()
            && state.pending_audio.is_empty()
            && state.pending_sync.is_empty()
            && state.pending_online.is_empty()
    );
}

#[test]
fn session_change_updates_local_view_before_shell_persistence() {
    let mut state = init_placeholder();
    super::set_session(
        &mut state,
        profile_data::PlayStyle::Double,
        profile_data::PlayerSide::P2,
        [false, true],
    );
    super::queue_sfx(&mut state, "assets/sounds/start.ogg");

    assert_eq!(state.session.play_style, profile_data::PlayStyle::Double);
    assert_eq!(state.session.player_side, profile_data::PlayerSide::P2);
    assert_eq!(state.session.joined, [false, true]);

    let ThemeEffect::Batch(effects) = append_pending(&mut state, ThemeEffect::None) else {
        panic!("profile persistence should precede the queued sound");
    };
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::SetSession {
                    play_style: profile_data::PlayStyle::Double,
                    player_side: profile_data::PlayerSide::P2,
                    joined: [false, true],
                }
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )),
        ] if *path == "assets/sounds/start.ogg"
    ));
    assert!(state.pending_profile.is_empty());
}

#[test]
fn music_rate_change_updates_local_view_and_queues_shell_persistence() {
    let mut state = init_placeholder();
    super::set_music_rate(&mut state, 1.25);

    assert_eq!(state.session.music_rate, 1.25);
    assert!(matches!(
        append_pending(&mut state, ThemeEffect::None),
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::SetMusicRate(rate)
        )) if (rate - 1.25).abs() <= f32::EPSILON
    ));
    assert!(state.pending_profile.is_empty());
}

#[test]
fn pack_favorite_updates_local_view_before_shell_persistence() {
    let mut state = init_placeholder();
    state.profiles.local_profile_ids[0] = Some("alice".into());
    state.entries = vec![super::MusicWheelEntry::PackHeader {
        name: Arc::from("Pack A"),
        original_index: 0,
        banner_path: None,
        song_count: 1,
        pack_key: Some(Arc::from("Pack A")),
        parent_series: None,
    }];

    super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P1);

    assert!(state.favorites.pack_names[0].contains("Pack A"));
    let ThemeEffect::Batch(effects) = append_pending(&mut state, ThemeEffect::None) else {
        panic!("favorite persistence should precede its sound");
    };
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::TogglePackFavorite { side, pack_name }
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )),
        ] if *side == profile_data::PlayerSide::P1
            && pack_name == "Pack A"
            && *path == "assets/sounds/start.ogg"
    ));
}

#[test]
fn series_favorite_updates_local_view_before_shell_persistence() {
    let mut state = init_placeholder();
    state.profiles.local_profile_ids[0] = Some("alice".into());
    state.entries = vec![super::MusicWheelEntry::PackHeader {
        name: Arc::from("ITG Series"),
        original_index: 0,
        banner_path: None,
        song_count: 3,
        pack_key: None,
        parent_series: Some(Arc::from("ITG Series")),
    }];

    let menu = super::build_select_music_menu(&state);
    assert!(
        menu.standalone
            .iter()
            .any(|item| { item.action == super::select_music_menu::Action::ToggleFavorite })
    );

    super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P1);

    assert!(state.favorites.series_names[0].contains("ITG Series"));
    assert!(state.favorites.pack_names[0].is_empty());
    let ThemeEffect::Batch(effects) = append_pending(&mut state, ThemeEffect::None) else {
        panic!("favorite persistence should precede its sound");
    };
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::ToggleSeriesFavorite { side, series_name }
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )),
        ] if *side == profile_data::PlayerSide::P1
            && series_name == "ITG Series"
            && *path == "assets/sounds/start.ogg"
    ));
}

#[test]
fn chart_favorite_uses_player_chart_and_toggles_off() {
    let song = super::test_folder_stats_song(0);
    let p1_hash = song.charts[1].short_hash.clone();
    let p2_hash = song.charts[3].short_hash.clone();
    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::Versus;
    state.profiles.local_profile_ids[1] = Some("bob".into());
    state.entries = vec![super::MusicWheelEntry::Song(song)];
    state.selected_steps_index = 1;
    state.p2_selected_steps_index = 3;

    super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P2);

    assert!(!state.favorites.chart_hashes[1].contains(&p1_hash));
    assert!(state.favorites.chart_hashes[1].contains(&p2_hash));

    super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P2);

    assert!(!state.favorites.chart_hashes[1].contains(&p2_hash));
    assert!(matches!(
        state.pending_audio.as_slice(),
        [
            deadsync_theme::AudioRequest::PlaySfx(added),
            deadsync_theme::AudioRequest::PlaySfx(removed),
        ] if *added == "assets/sounds/start.ogg"
            && *removed == "assets/sounds/common_invalid.ogg"
    ));
}

#[test]
fn open_pack_mode_seeds_empty_history_through_shell_request() {
    let profiles = crate::views::SelectMusicProfileView {
        local_profile_ids: [Some("alice".into()), None],
        ..Default::default()
    };
    let mut known = profile_data::KnownPackSnapshot::default();
    let (new_packs, requests) = super::sync_new_pack_names(
        &["alice".to_string()],
        vec!["Pack A".to_string(), "Pack B".to_string()],
        &FxHashSet::default(),
        deadsync_config::theme::NewPackMode::OpenPack,
        &profiles,
        &mut known,
    );

    assert!(new_packs.is_empty());
    assert_eq!(known.names[0].len(), 2);
    assert!(matches!(
        requests.as_slice(),
        [crate::SimplyLoveProfileRequest::MarkPacksKnown {
            profile_ids,
            pack_names,
        }] if profile_ids == &["alice"] && pack_names == &["Pack A", "Pack B"]
    ));
}

#[test]
fn lobby_action_emits_sound_before_shell_request() {
    let mut state = init_placeholder();
    let effect = super::apply_lobby_input_outcome(
        &mut state,
        super::lobby_overlay::InputOutcome::SearchRequested,
    );
    let ThemeEffect::Batch(effects) = append_pending(&mut state, effect) else {
        panic!("lobby sound and shell request should be batched");
    };
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        )) if *path == "assets/sounds/start.ogg"
    ));
    assert!(matches!(
        effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
            crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search)
        ))
    ));
}

#[test]
fn preview_time_uses_shell_music_position() {
    let mut state = init_placeholder();
    state.currently_playing_preview_start_sec = Some(10.0);
    state.currently_playing_preview_length_sec = Some(8.0);
    super::sync_runtime_view(
        &mut state,
        crate::views::SelectMusicRuntimeView {
            session: Some(crate::views::SelectMusicSessionView {
                play_style: profile_data::PlayStyle::Versus,
                player_side: profile_data::PlayerSide::P2,
                joined: [true, true],
                guest: [false, true],
                music_rate: 1.25,
            }),
            profiles: Some(crate::views::SelectMusicProfileView {
                display_names: ["Alice".into(), "Bob".into()],
                avatar_texture_keys: [Some("alice-avatar".into()), None],
                local_profile_ids: [Some("alice".into()), None],
            }),
            favorites: None,
            pad_profiles: Some([
                vec![crate::views::SelectMusicPadProfileView {
                    name: "Tournament".to_string(),
                    is_default: true,
                }],
                Vec::new(),
            ]),
            audio_playback: deadsync_theme::views::AudioPlaybackView {
                music_position_seconds: 12.5,
            },
            lobby: Some(crate::views::SimplyLoveLobbyRuntimeView {
                snapshot: Arc::new(deadsync_online::lobbies::Snapshot {
                    connection: deadsync_online::lobbies::ConnectionState::Connected,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            downloads: Some(vec![crate::views::SelectMusicDownloadView {
                name: "Unlock Pack".to_string(),
                current_bytes: 512,
                total_bytes: 1024,
                complete: false,
                error_message: None,
            }]),
            srpg_shop: Some(Arc::new(deadsync_online::srpg_shop::SrpgShopSnapshot {
                phase: deadsync_online::srpg_shop::SrpgShopPhase::Ready,
                ..Default::default()
            })),
            requestline: None,
            settings: Some(crate::views::SelectMusicSettingsView {
                arrow_bounce_offset: -0.25,
                policy: crate::views::SelectMusicPolicyView {
                    machine_font: deadsync_config::theme::MachineFont::Mega,
                    media: crate::views::SelectMusicMediaPolicyView {
                        show_previews: true,
                        replay_gain: true,
                        ..Default::default()
                    },
                    wheel: crate::views::SelectMusicWheelPolicyView {
                        show_grades: true,
                        itl_rank_mode: deadsync_config::theme::SelectMusicItlRankMode::Overall,
                        ..Default::default()
                    },
                    interaction: crate::views::SelectMusicInteractionPolicyView {
                        show_random_entries: false,
                        song_search_shortcut: KeyCode::KeyQ,
                        ..Default::default()
                    },
                    presentation: crate::views::SelectMusicPresentationPolicyView {
                        show_stage_display: false,
                        breakdown_style: deadsync_config::theme::BreakdownStyle::Sn,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                sync_graph_mode: deadsync_config::theme::SyncGraphMode::Frequency,
                sync_graph_orientation: null_or_die::GraphOrientation::Horizontal,
                sync_graph_origin: deadsync_config::null_or_die::GraphOrigin::Top,
                sync_confidence_percent: 75,
            }),
            music_wheel: Some(crate::views::MusicWheelRuntimeView {
                translated_titles: true,
                ..Default::default()
            }),
            scoreboxes: Some([
                deadsync_theme::views::ScoreboxSideView {
                    online_active: true,
                    ..Default::default()
                },
                deadsync_theme::views::ScoreboxSideView::default(),
            ]),
            leaderboard: Some(crate::views::SelectMusicLeaderboardView::default()),
            unlock_downloads_available: Some(true),
            ready_song_reload_dirs: Some(vec![std::path::PathBuf::from("Songs/Unlocks")]),
        },
    );
    assert!(state.scoreboxes[0].online_active);
    assert!(!state.scoreboxes[1].online_active);
    assert!(state.unlock_downloads_available);
    assert_eq!(state.downloads.len(), 1);
    assert_eq!(state.ready_song_reload_dirs.len(), 1);
    assert_eq!(
        state.sync_graph_mode,
        deadsync_config::theme::SyncGraphMode::Frequency
    );
    assert_eq!(
        state.sync_graph_orientation,
        null_or_die::GraphOrientation::Horizontal
    );
    assert_eq!(
        state.sync_graph_origin,
        deadsync_config::null_or_die::GraphOrigin::Top
    );
    assert_eq!(state.sync_confidence_percent, 75);
    assert_eq!(state.session.play_style, profile_data::PlayStyle::Versus);
    assert_eq!(state.session.player_side, profile_data::PlayerSide::P2);
    assert_eq!(state.session.joined, [true, true]);
    assert_eq!(state.session.guest, [false, true]);
    assert_eq!(state.session.music_rate, 1.25);
    assert_eq!(
        state
            .profiles
            .display_names
            .each_ref()
            .map(std::convert::AsRef::as_ref),
        ["Alice", "Bob"]
    );
    assert_eq!(
        state
            .profiles
            .local_profile_id(profile_data::PlayerSide::P1),
        Some("alice")
    );
    assert_eq!(super::pad_profile_rows(&state, 0)[0].name, "Tournament");
    assert!(super::pad_profile_rows(&state, 0)[0].is_default);
    assert!(state.policy.media.show_previews);
    assert!(state.policy.media.replay_gain);
    assert!(state.policy.wheel.show_grades);
    assert!(state.music_wheel.translated_titles);
    assert_eq!(
        state.policy.wheel.itl_rank_mode,
        deadsync_config::theme::SelectMusicItlRankMode::Overall
    );
    assert_eq!(state.policy.interaction.song_search_shortcut, KeyCode::KeyQ);
    assert!(!state.policy.presentation.show_stage_display);
    assert_eq!(
        state.policy.presentation.breakdown_style,
        deadsync_config::theme::BreakdownStyle::Sn
    );
    assert_eq!(super::preview_song_sec(&state), Some(12.5));

    super::sync_runtime_view(&mut state, crate::views::SelectMusicRuntimeView::default());
    assert!(
        state.music_wheel.translated_titles,
        "unchanged wheel snapshot stays retained"
    );
    assert!(
        state.scoreboxes[0].online_active,
        "unchanged scorebox snapshot stays retained"
    );
    assert_eq!(
        state.session.music_rate, 1.25,
        "unchanged session stays retained"
    );
    assert_eq!(
        state.profiles.display_name(profile_data::PlayerSide::P1),
        "Alice",
        "unchanged profile identity stays retained"
    );
    assert_eq!(
        state.lobby_session.runtime_view().snapshot.connection,
        deadsync_online::lobbies::ConnectionState::Connected,
        "unchanged lobby view stays retained"
    );
    assert_eq!(state.downloads.len(), 1, "unchanged rows stay retained");
    assert_eq!(
        state.srpg_shop_snapshot.phase,
        deadsync_online::srpg_shop::SrpgShopPhase::Ready,
        "unchanged shop snapshot stays retained"
    );
    assert!(
        state.policy.media.show_previews,
        "unchanged config settings stay retained"
    );
    assert!(
        state.unlock_downloads_available,
        "unchanged download availability stays retained"
    );
}

#[test]
fn selection_animation_reuses_cached_bpm_timeline() {
    let mut state = init_placeholder();
    let mut song = (*test_song("timing cache")).clone();
    song.normalized_bpms = "0=120,16=180,48=90,96=200".to_string();
    song.max_bpm = 200.0;
    let song = Arc::new(song);
    state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    state.selected_index = 0;
    state.currently_playing_preview_start_sec = Some(0.0);
    state.currently_playing_preview_length_sec = Some(30.0);
    state.audio_playback.music_position_seconds = 18.75;

    super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", false);

    let expected = deadsync_simfile::bpm::beat_at_sec_from_bpms(
        &song.normalized_bpms,
        state.audio_playback.music_position_seconds,
    ) as f32;
    assert_eq!(
        super::selection_anim_beat(&state),
        expected
    );
    assert!(
        state
            .cached_song
            .as_ref()
            .is_some_and(|cached| Arc::ptr_eq(cached, &song))
    );
}

#[test]
fn wheel_runtime_token_tracks_selection_and_content_sources() {
    let mut state = init_placeholder();
    let stable = super::music_wheel_runtime_token(&state);
    assert_eq!(stable, super::music_wheel_runtime_token(&state));

    state.policy.presentation.show_golf_pars = true;
    assert_ne!(stable, super::music_wheel_runtime_token(&state));
    state.policy.presentation.show_golf_pars = false;
    assert_eq!(stable, super::music_wheel_runtime_token(&state));

    state.selected_index = 1;
    assert_ne!(stable, super::music_wheel_runtime_token(&state));

    state.selected_index = 0;
    super::rebuild_displayed_entries(&mut state);
    assert_ne!(stable, super::music_wheel_runtime_token(&state));
}

#[test]
fn held_scroll_can_advance_selection_after_runtime_snapshot() {
    let mut state = init_placeholder();
    state.entries = test_entries();
    state.selected_index = 1;
    state.prev_selected_index = 1;
    state.nav_key_held_direction = Some(super::NavDirection::Right);
    state.nav_key_held_elapsed = super::NAV_INITIAL_HOLD_DELAY;
    let before_step = super::music_wheel_runtime_token(&state);

    let _ = super::update_impl(
        &mut state,
        0.1,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );

    assert_eq!(state.selected_index, 2);
    assert_ne!(before_step, super::music_wheel_runtime_token(&state));
}

#[test]
fn sibling_refresh_intent_targets_other_slot() {
    use super::{PadConfigIntent, sibling_refresh_intent};
    // Same profile + connected sibling: save/rename (reresolve=false) refreshes
    // the *other* slot's list; delete (reresolve=true) re-resolves it.
    assert!(matches!(
        sibling_refresh_intent(0, true, false),
        Some(PadConfigIntent::RefreshList { pad: 1 })
    ));
    assert!(matches!(
        sibling_refresh_intent(0, true, true),
        Some(PadConfigIntent::Invalidate { pad: 1 })
    ));
    // Symmetric: editing slot 1 targets slot 0.
    assert!(matches!(
        sibling_refresh_intent(1, true, false),
        Some(PadConfigIntent::RefreshList { pad: 0 })
    ));
}

#[test]
fn sibling_refresh_intent_skips_absent_sibling() {
    use super::sibling_refresh_intent;

    assert!(sibling_refresh_intent(0, false, false).is_none());

    assert!(sibling_refresh_intent(2, true, false).is_none());
}

#[test]
fn pad_profile_recall_emits_shell_hardware_request() {
    let mut state = init_placeholder();
    state.smx_pads[0] = deadsync_theme::views::SmxAssignmentPadView {
        connected: true,
        serial: "PAD1".to_owned(),
        backend_id: "smx".to_owned(),
        ..Default::default()
    };

    assert!(super::request_pad_profile_recall(
        &mut state, false, true, "Medium"
    ));
    assert!(matches!(
        state.pending_hardware.as_slice(),
        [crate::SimplyLoveHardwareRequest::ApplySmxPadPreset { pad: 0, name }]
            if name == "Medium"
    ));
}

#[test]
fn successful_pad_profile_events_update_ui_markers_and_feedback() {
    let mut state = init_placeholder();
    state
        .smx_pad_profile_events
        .push(super::SmxPadProfileEvent::Applied {
            pad: 1,
            preset: false,
            name: "Arcade".to_owned(),
        });

    super::process_smx_pad_profile_events(&mut state);

    assert!(matches!(
        state.pad_config_intents.as_slice(),
        [super::PadConfigIntent::Override { pad: 1, applied }]
            if !applied.preset && applied.name == "Arcade"
    ));
    assert!(matches!(
        state.pending_audio.as_slice(),
        [deadsync_theme::AudioRequest::PlaySfx(path)]
            if *path == "assets/sounds/start.ogg"
    ));
}

#[test]
fn preview_cut_keeps_tiny_sample_length_after_start_fallback() {
    let mut song = (*test_song("sync test")).clone();
    song.music_path = Some(PathBuf::from("sync test.ogg"));
    song.sample_start = Some(17.5);
    song.sample_length = Some(0.001);
    song.music_length_seconds = 17.500_023;
    song.total_length_seconds = 18;
    song.normalized_bpms = "0.000=128.000".to_string();

    let cut = super::compute_preview_cut(&song);

    assert!((cut.start_sec - 7.5).abs() <= 0.0001);
    assert!((cut.length_sec - 0.001).abs() <= 0.000_001);
}

#[test]
fn song_music_length_prefers_audio_and_falls_back() {
    let mut song = (*test_song("length test")).clone();
    song.music_length_seconds = 194.75;
    song.total_length_seconds = 190;

    assert_eq!(super::song_music_length(&song), 194.75);

    song.music_length_seconds = 0.0;
    assert_eq!(super::song_music_length(&song), 190.0);
}

#[test]
fn update_clears_stale_preview_before_asset_request() {
    let mut state = init_placeholder();
    state.policy.media.show_banners = true;
    let mut song = (*test_song("new song")).clone();
    song.music_path = Some(PathBuf::from("new.ogg"));
    song.banner_path = Some(PathBuf::from("new-banner.png"));
    state.entries = vec![super::MusicWheelEntry::Song(Arc::new(song))];
    state.selected_index = 0;
    state.prev_selected_index = 0;
    state.nav_key_held_direction = Some(super::NavDirection::Right);
    state.currently_playing_preview_song = Some(test_song_with_music("old", "old.ogg"));
    state.currently_playing_preview_start_sec = Some(1.0);
    state.currently_playing_preview_length_sec = Some(10.0);

    let action = update(
        &mut state,
        0.016,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );

    let ThemeEffect::Batch(effects) = action else {
        panic!("stale preview stop should precede the banner request");
    };
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::StopMusic
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::Banner(Some(_))
            )),
        ]
    ));
    assert!(state.currently_playing_preview_song.is_none());
    assert_eq!(state.currently_playing_preview_start_sec, None);
    assert_eq!(state.currently_playing_preview_length_sec, None);
}

#[test]
fn media_state_retains_selected_song_source() {
    let mut state = init_placeholder();
    state.policy.media.show_banners = true;
    state.policy.media.show_cdtitles = true;
    let mut song = (*test_song("media source")).clone();
    song.banner_path = Some(PathBuf::from("song-banner.png"));
    song.cdtitle_path = Some(PathBuf::from("song-cdtitle.png"));
    let song = Arc::new(song);
    state.entries = vec![super::MusicWheelEntry::Song(song.clone())];

    let banner = update(
        &mut state,
        0.016,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );
    assert!(matches!(
        banner,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(Some(path))
        )) if path == Path::new("song-banner.png")
    ));
    let Some(super::MediaPathSource::SongBanner(retained)) =
        state.last_requested_banner_source.as_ref()
    else {
        panic!("banner state should retain the selected song");
    };
    assert!(Arc::ptr_eq(retained, &song));

    state.banner_high_quality_requested = true;
    let cdtitle = update(
        &mut state,
        0.016,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );
    assert!(matches!(
        cdtitle,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::CdTitle(Some(path))
        )) if path == Path::new("song-cdtitle.png")
    ));
    let Some(super::MediaPathSource::SongCdTitle(retained)) =
        state.last_requested_cdtitle_source.as_ref()
    else {
        panic!("CDTitle state should retain the selected song");
    };
    assert!(Arc::ptr_eq(retained, &song));
}

#[test]
fn wheel_bg_layout_gates_stable_path_checks() {
    let mut state = init_placeholder();
    state.policy.media.show_banners = false;
    state.policy.media.show_cdtitles = false;
    state.policy.media.show_folder_stats = false;
    state.policy.media.show_previews = false;
    state.policy.media.song_select_bg_mode =
        deadsync_config::theme::SelectMusicSongSelectBgMode::Banner;
    let mut song = (*test_song("wheel background")).clone();
    song.banner_path = Some(PathBuf::from("song-banner.png"));
    state.entries = vec![super::MusicWheelEntry::Song(Arc::new(song))];
    state.selected_index = 0;
    state.prev_selected_index = 0;

    let first = update(
        &mut state,
        0.016,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );
    assert!(matches!(
        first,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::WheelItemBackgrounds(paths)
        )) if paths == [PathBuf::from("song-banner.png")]
    ));
    let settled_layout = state.wheel_item_bg_layout;

    state.wheel_offset_from_selection = 0.25;
    let stable = update(
        &mut state,
        0.0,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );
    assert!(matches!(stable, ThemeEffect::None));
    assert_eq!(state.wheel_item_bg_layout, settled_layout);

    state.wheel_offset_from_selection = 0.75;
    let boundary = update(
        &mut state,
        0.0,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );
    assert!(matches!(boundary, ThemeEffect::None));
    assert_ne!(state.wheel_item_bg_layout, settled_layout);
    assert_eq!(
        state.last_requested_wheel_item_bg_paths,
        [PathBuf::from("song-banner.png")]
    );
}

#[test]
fn folder_banner_state_retains_group_header_source() {
    let mut state = folder_stats_state();
    state.policy.media.show_banners = false;
    state.policy.media.show_cdtitles = false;
    state.policy.media.show_folder_stats = true;
    state.prev_selected_index = state.selected_index;
    let Some(super::MusicWheelEntry::PackHeader {
        banner_path: Some(banner),
        ..
    }) = state.group_entries.first()
    else {
        panic!("folder fixture should retain a header banner");
    };
    let banner = banner.clone();

    let effect = update(
        &mut state,
        0.016,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );
    assert!(matches!(
        effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::PackBanner(Some(path))
        )) if path == Path::new("folder-stats.png")
    ));
    let Some(super::MediaPathSource::Shared(retained)) =
        state.last_requested_folder_stats_banner_source.as_ref()
    else {
        panic!("folder banner state should retain the header source");
    };
    assert!(Arc::ptr_eq(retained, &banner));
}

fn test_entries() -> Vec<super::MusicWheelEntry> {
    vec![
        super::MusicWheelEntry::PackHeader {
            name: Arc::from("Pack A"),
            original_index: 0,
            banner_path: None,
            song_count: 2,
            pack_key: Some(Arc::from("Pack A")),
            parent_series: None,
        },
        super::MusicWheelEntry::Song(test_song("Song A1")),
        super::MusicWheelEntry::Song(test_song("Song A2")),
        super::MusicWheelEntry::PackHeader {
            name: Arc::from("Pack B"),
            original_index: 1,
            banner_path: None,
            song_count: 1,
            pack_key: Some(Arc::from("Pack B")),
            parent_series: None,
        },
        super::MusicWheelEntry::Song(test_song("Song B1")),
    ]
}

fn test_pack(name: &str, series: &str) -> SongPack {
    test_pack_with_group(name, name, series)
}

#[test]
fn runtime_profile_switch_rebuilds_catalog_for_new_chart_type() {
    for (single_style, double_style, versus_style) in [
        (
            profile_data::PlayStyle::Single,
            profile_data::PlayStyle::Double,
            profile_data::PlayStyle::Versus,
        ),
        (
            profile_data::PlayStyle::PumpSingle,
            profile_data::PlayStyle::PumpDouble,
            profile_data::PlayStyle::PumpVersus,
        ),
    ] {
        let make_song = |index, chart_types: &[&str]| {
            let mut song = (*super::test_folder_stats_song(index)).clone();
            let charts = std::mem::take(&mut song.charts);
            for chart_type in chart_types {
                song.charts.extend(charts.iter().cloned().map(|mut chart| {
                    chart.chart_type = (*chart_type).to_owned();
                    chart.short_hash = format!("{chart_type}-{}", chart.short_hash);
                    chart
                }));
            }
            Arc::new(song)
        };
        let single = make_song(0, &[single_style.chart_type()]);
        let double = make_song(1, &[double_style.chart_type()]);
        let mixed = make_song(2, &[single_style.chart_type(), double_style.chart_type()]);
        let mut pack = test_pack("Mixed pack", "");
        pack.songs = vec![single.clone(), double.clone(), mixed.clone()];
        let mut singles_pack = test_pack("Singles-only pack", "");
        singles_pack.songs = vec![single.clone()];
        let mut state = super::init(super::SelectMusicInitView {
            song_packs: vec![pack, singles_pack],
            session: crate::views::SelectMusicSessionView {
                play_style: double_style,
                joined: [true, false],
                ..Default::default()
            },
            ..Default::default()
        });
        super::apply_wheel_sort(&mut state, super::WheelSortMode::Title);
        super::focus_song_from_search(&mut state, &mixed);
        super::sync_elapsed(&mut state, 123.0, 45.0);
        state.selected_steps_index = 2;
        state.p2_selected_steps_index = 3;
        state.song_search_generation = 7;

        // Inline profile selection stays on Select Music and sends a new
        // session snapshot. Exercise both directions without screen entry.
        for (style, joined, expected_song, excluded_song, expected_packs) in [
            (versus_style, [true, true], &single, &double, 2),
            (double_style, [false, true], &double, &single, 1),
        ] {
            let old_entries = Arc::clone(&state.group_entries);
            let session = crate::views::SelectMusicSessionView {
                play_style: style,
                player_side: if joined[0] {
                    profile_data::PlayerSide::P1
                } else {
                    profile_data::PlayerSide::P2
                },
                joined,
                ..state.session
            };
            super::trigger_immediate_refresh(&mut state);
            super::sync_runtime_view(
                &mut state,
                crate::views::SelectMusicRuntimeView {
                    session: Some(session),
                    profiles: Some(crate::views::SelectMusicProfileView {
                        local_profile_ids: [Some("alice".into()), Some("bob".into())],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );

            assert!(!Arc::ptr_eq(&old_entries, &state.group_entries));
            assert!(state.group_entries.iter().any(|entry| matches!(entry,
                super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, expected_song))));
            assert!(!state.group_entries.iter().any(|entry| matches!(entry,
                super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, excluded_song))));
            assert_eq!(
                state
                    .group_entries
                    .iter()
                    .filter(|entry| matches!(entry, super::MusicWheelEntry::PackHeader { .. }))
                    .count(),
                expected_packs
            );
            assert!(Arc::ptr_eq(
                &super::selected_song_arc(&state).unwrap(),
                &mixed
            ));
            assert_eq!(state.sort_mode, super::WheelSortMode::Title);
            assert_eq!(state.session, session);
            assert_eq!(state.profiles.local_profile_ids[1].as_deref(), Some("bob"));
            assert_eq!(
                [state.selected_steps_index, state.p2_selected_steps_index],
                [2, 3]
            );
            assert_eq!(
                (state.session_elapsed, state.gameplay_elapsed),
                (123.0, 45.0)
            );
            assert_eq!(state.song_search_generation, 7);
        }
    }
}

#[test]
fn runtime_profile_switch_keeps_catalog_when_chart_type_is_unchanged() {
    let song = super::test_folder_stats_song(0);
    let mut pack = test_pack("Test", "");
    pack.songs = vec![song.clone()];
    let mut state = super::init(super::SelectMusicInitView {
        song_packs: vec![pack],
        ..Default::default()
    });
    super::focus_song_from_search(&mut state, &song);
    let entries = Arc::clone(&state.group_entries);
    let session = crate::views::SelectMusicSessionView {
        play_style: profile_data::PlayStyle::Versus,
        joined: [true, true],
        ..state.session
    };
    super::sync_runtime_view(
        &mut state,
        crate::views::SelectMusicRuntimeView {
            session: Some(session),
            ..Default::default()
        },
    );

    assert!(Arc::ptr_eq(&entries, &state.group_entries));
    assert!(Arc::ptr_eq(
        &super::selected_song_arc(&state).unwrap(),
        &song
    ));
    assert_eq!(state.session, session);
}

#[test]
fn pack_sync_styles_select_music_includes_songs_hidden_by_the_play_style_filter() {
    let single = super::test_folder_stats_song(0);
    let mut double = (*super::test_folder_stats_song(1)).clone();
    let mut pump = (*super::test_folder_stats_song(2)).clone();
    for chart in &mut double.charts {
        chart.chart_type = "dance-double".to_owned();
    }
    for chart in &mut pump.charts {
        chart.chart_type = "pump-double".to_owned();
    }
    let songs = vec![single, Arc::new(double), Arc::new(pump)];
    let mut pack = test_pack("Mixed pack", "");
    pack.songs = songs.clone();
    let mut other = test_pack("Other pack", "");
    other.songs = vec![super::test_folder_stats_song(3)];
    let mut state = super::init(super::SelectMusicInitView {
        song_packs: vec![pack, other],
        ..Default::default()
    });
    assert_eq!(state.session.play_style, profile_data::PlayStyle::Single);
    assert_eq!(
        state
            .group_entries
            .iter()
            .filter(|entry| matches!(entry, super::MusicWheelEntry::Song(_)))
            .count(),
        2
    );
    state.entries = state.group_entries.to_vec();
    state.selected_index = state
        .entries
        .iter()
        .position(|entry| {
            matches!(entry,
                super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Mixed pack"
            )
        })
        .unwrap();
    state.preferred_difficulty_index = 2;
    super::pack_sync::show_from_selected(&mut state);
    let Some(crate::SimplyLoveSyncRequest::StartAnalysis { owner, targets, .. }) =
        state.pending_sync.pop()
    else {
        panic!("Select Music must queue every song in the pack");
    };
    assert_eq!(owner, crate::SimplyLoveSyncOwner::SelectMusicPack);
    assert_eq!(targets.len(), songs.len());
    for (target, song) in targets.iter().zip(&songs) {
        assert!(Arc::ptr_eq(&target.song, song));
        assert_eq!(target.song.charts[target.chart_ix].difficulty, "Medium");
    }
}

fn test_pack_with_group(group_name: &str, name: &str, series: &str) -> SongPack {
    SongPack {
        group_name: group_name.to_string(),
        name: name.to_string(),
        sort_title: name.to_string(),
        translit_title: String::new(),
        series: series.to_string(),
        folder_series: String::new(),
        year: 0,
        sync_pref: SyncPref::Default,
        directory: PathBuf::from(name),
        banner_path: None,
        songs: Vec::new(),
    }
}

fn test_playlist_entries() -> Vec<super::MusicWheelEntry> {
    vec![
        super::MusicWheelEntry::PackHeader {
            name: Arc::from("Pack A"),
            original_index: 0,
            banner_path: None,
            song_count: 2,
            pack_key: Some(Arc::from("Pack A")),
            parent_series: None,
        },
        super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A1", "Alpha")),
        super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A2", "Beta")),
        super::MusicWheelEntry::PackHeader {
            name: Arc::from("Pack B"),
            original_index: 1,
            banner_path: None,
            song_count: 1,
            pack_key: Some(Arc::from("Pack B")),
            parent_series: None,
        },
        super::MusicWheelEntry::Song(test_song_in_pack("Pack B", "Song B1", "Gamma")),
    ]
}

fn header(
    name: &str,
    original_index: usize,
    song_count: usize,
    pack_key: Option<&str>,
) -> super::MusicWheelEntry {
    super::MusicWheelEntry::PackHeader {
        name: Arc::from(name),
        original_index,
        banner_path: None,
        song_count,
        pack_key: pack_key.map(Arc::from),
        parent_series: None,
    }
}

#[test]
fn meter_sort_preserves_full_levels_in_folder_names_and_selection() {
    let cases = [
        (8, "8"),
        (99, "99"),
        (100, "100"),
        (195, "195"),
        (1111, "1111"),
        (6339, "6339"),
    ];
    let songs: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(index, &(meter, _))| {
            let mut song = (*super::test_folder_stats_song(index)).clone();
            song.charts.truncate(2);
            // Edit-only songs still participate in level sort. A second
            // level ensures selection must use the opened folder's meter.
            for (chart, level) in song.charts.iter_mut().zip([1, meter]) {
                chart.difficulty = "Edit".to_string();
                chart.meter = level;
            }
            Arc::new(song)
        })
        .collect();
    let group_entries: Vec<_> = songs
        .iter()
        .rev()
        .cloned()
        .map(super::MusicWheelEntry::Song)
        .collect();
    let meter_entries = super::build_meter_grouped_entries(&group_entries, "dance-single");
    let headers: Vec<_> = meter_entries
        .iter()
        .filter_map(|entry| match entry {
            super::MusicWheelEntry::PackHeader {
                name, song_count, ..
            } => Some((name.as_ref(), *song_count)),
            super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
        })
        .collect();
    assert_eq!(
        headers,
        [
            ("1", 6),
            ("8", 1),
            ("99", 1),
            ("100", 1),
            ("195", 1),
            ("1111", 1),
            ("6339", 1)
        ]
    );

    for ((meter, label), expected_song) in cases.into_iter().zip(&songs) {
        for wheel_style in [SelectMusicWheelStyle::Itg, SelectMusicWheelStyle::Iidx] {
            let entries = super::build_displayed_entries(
                &meter_entries,
                None,
                Some(label),
                wheel_style,
                false,
            );
            let visible_songs: Vec<_> = entries
                .iter()
                .filter_map(|entry| match entry {
                    super::MusicWheelEntry::Song(song) => Some(song),
                    super::MusicWheelEntry::PackHeader { .. } | super::MusicWheelEntry::Random(_) => None,
                })
                .collect();
            assert_eq!(visible_songs.len(), 1, "level {label}");
            assert!(Arc::ptr_eq(visible_songs[0], expected_song));
            let steps_index = expected_song
                .steps_index_for_meter("dance-single", meter)
                .expect("folder should select a chart");
            assert_eq!(
                expected_song
                    .chart_for_steps_index("dance-single", steps_index)
                    .unwrap()
                    .meter,
                meter,
            );
        }
    }
}

#[test]
fn meter_sort_selects_open_section_chart_without_changing_preferences() {
    let song_with_meters = |index, meters| {
        let mut song = (*super::test_folder_stats_song(index)).clone();
        for (chart, meter) in song.charts.iter_mut().zip(meters) {
            chart.meter = meter;
        }
        Arc::new(song)
    };
    let song_a = song_with_meters(0, [2, 5, 8, 10, 12]);
    let song_b = song_with_meters(1, [3, 8, 9, 11, 13]);
    let group_entries = vec![
        header("Test Pack", 0, 2, Some("Test Pack")),
        super::MusicWheelEntry::Song(song_a.clone()),
        super::MusicWheelEntry::Song(song_b.clone()),
    ];
    let meter_entries = vec![
        header("8", 0, 2, None),
        super::MusicWheelEntry::Song(song_a),
        super::MusicWheelEntry::Song(song_b),
    ];
    let mut state = init_placeholder();
    state.group_entries = group_entries.clone().into();
    state.all_entries = group_entries.clone().into();
    state.entries = group_entries;
    state.meter_entries = meter_entries.into();
    state.selected_index = 1;
    state.prev_selected_index = 1;
    state.selected_steps_index = 4;
    state.preferred_difficulty_index = 4;
    state.p2_selected_steps_index = 3;
    state.p2_preferred_difficulty_index = 3;

    super::apply_wheel_sort(&mut state, WheelSortMode::Meter);

    assert_eq!(state.expanded_pack_name.as_deref(), Some("8"));
    assert_eq!(state.selected_steps_index, 2);
    assert_eq!(state.p2_selected_steps_index, 2);
    assert_eq!(state.preferred_difficulty_index, 4);
    assert_eq!(state.p2_preferred_difficulty_index, 3);

    state.selected_index = 2;
    let _ = super::update_impl(
        &mut state,
        0.0,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );

    assert_eq!(state.selected_steps_index, 1);
    assert_eq!(state.p2_selected_steps_index, 1);
    assert_eq!(state.preferred_difficulty_index, 4);
    assert_eq!(state.p2_preferred_difficulty_index, 3);

    super::apply_wheel_sort(&mut state, WheelSortMode::Group);

    assert_eq!(state.selected_steps_index, 4);
    assert_eq!(state.p2_selected_steps_index, 3);
}

fn song_titles(entries: &[super::MusicWheelEntry]) -> Vec<&str> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            super::MusicWheelEntry::Song(song) => Some(song.title.as_str()),
            super::MusicWheelEntry::PackHeader { .. } | super::MusicWheelEntry::Random(_) => None,
        })
        .collect()
}

fn select_favorites_menu_item(state: &mut super::State) {
    super::show_select_music_menu(state);
    let super::select_music_menu::State::Visible(menu) = &mut state.select_music_menu else {
        panic!("select music menu should be visible");
    };
    menu.selected_index = menu
        .cached_entries
        .iter()
        .position(|entry| {
            matches!(
                entry,
                super::select_music_menu::Entry::StandaloneItem(item)
                    | super::select_music_menu::Entry::CategoryItem(item)
                    if item.action == super::select_music_menu::Action::SortByFavorites
            )
        })
        .expect("Favorites should be available");
}

#[test]
fn favorites_sort_uses_the_side_that_pressed_start() {
    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::Versus;
    state.session.joined = [true, true];
    state.group_entries = test_entries().into();
    state.all_entries = Arc::clone(&state.group_entries);
    state.favorites.pack_names[0].insert("Pack A".to_string());
    state.favorites.pack_names[1].insert("Pack B".to_string());
    state.joined_favorites_entries = super::build_favorites_view_entries(
        &state.group_entries,
        &state.series_entries,
        state.session,
        &state.favorites,
    )
    .into();

    select_favorites_menu_item(&mut state);
    let _ = handle_input(
        &mut state,
        &input_event(VirtualAction::p1_start, InputSource::Gamepad, true),
        false,
    );
    assert_eq!(
        state.sort_mode,
        WheelSortMode::Favorites(profile_data::PlayerSide::P1)
    );
    assert_eq!(song_titles(&state.all_entries), ["Song A1", "Song A2"]);

    select_favorites_menu_item(&mut state);
    let _ = handle_input(
        &mut state,
        &input_event(VirtualAction::p2_start, InputSource::Gamepad, true),
        false,
    );
    assert_eq!(
        state.sort_mode,
        WheelSortMode::Favorites(profile_data::PlayerSide::P2)
    );
    assert_eq!(song_titles(&state.all_entries), ["Song B1"]);
}

#[test]
fn favorites_view_includes_favorited_pack_without_empty_bucket() {
    let entries = test_entries();

    let favorites =
        super::build_favorites_view_entries_with(&entries, |key| key == "Pack B", |_| false);

    assert_eq!(favorites.len(), 2);
    assert!(matches!(
        favorites[0],
        super::MusicWheelEntry::PackHeader {
            ref name,
            pack_key: Some(ref key),
            ..
        } if name.as_ref() == "Pack B" && key.as_ref() == "Pack B"
    ));
    assert_eq!(song_titles(&favorites), ["Song B1"]);
}

#[test]
fn favorites_view_includes_every_pack_in_favorited_series() {
    let grouped_entries = test_entries();
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let series_entries = super::build_series_grouped_entries(&grouped_entries, &packs);
    let mut favorites = profile_data::FavoriteSnapshot::default();
    favorites.series_names[0].insert("ITG Series".to_string());
    let session = crate::views::SelectMusicSessionView {
        joined: [true, false],
        ..Default::default()
    };

    let entries = super::build_favorites_view_entries(
        &grouped_entries,
        &series_entries,
        session,
        &favorites,
    );

    let headers = entries
        .iter()
        .filter_map(|entry| match entry {
            super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
            super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(headers, ["Pack A", "Pack B"]);
    assert_eq!(song_titles(&entries), ["Song A1", "Song A2", "Song B1"]);
}

#[test]
fn favorites_view_dedupes_song_favorites_inside_favorited_pack() {
    let entries = test_entries();

    let favorites = super::build_favorites_view_entries_with(
        &entries,
        |key| key == "Pack A",
        |song| song.title == "Song A1",
    );

    assert_eq!(favorites.len(), 3);
    assert!(matches!(
        favorites[0],
        super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
    ));
    assert_eq!(song_titles(&favorites), ["Song A1", "Song A2"]);
}

#[test]
fn favorites_view_ignores_synthetic_headers_for_pack_favorites() {
    let entries = vec![
        header("Pack A", 0, 1, None),
        super::MusicWheelEntry::Song(test_song("Synthetic Song")),
    ];

    let favorites =
        super::build_favorites_view_entries_with(&entries, |key| key == "Pack A", |_| false);

    assert!(favorites.is_empty());
}

#[test]
fn favorites_view_keeps_loose_song_favorites_under_favorites_bucket() {
    let mut entries = test_entries();
    entries.swap(1, 2);

    let favorites = super::build_favorites_view_entries_with(
        &entries,
        |_| false,
        |song| song.title == "Song A1" || song.title == "Song A2",
    );

    assert_eq!(favorites.len(), 3);
    assert!(matches!(
        favorites[0],
        super::MusicWheelEntry::PackHeader {
            ref name,
            pack_key: None,
            ..
        } if name.as_ref() == "Favorites"
    ));
    assert_eq!(song_titles(&favorites), ["Song A1", "Song A2"]);
}

#[test]
fn favorites_view_sorts_pack_names_case_insensitively_with_stable_ties() {
    let entries = vec![
        header("beta", 0, 0, Some("beta")),
        header("Alpha", 1, 0, Some("Alpha")),
        header("alpha", 2, 0, Some("alpha")),
        header("Äther", 3, 0, Some("Äther")),
    ];

    let favorites = super::build_favorites_view_entries_with(&entries, |_| true, |_| false);
    let names = favorites
        .iter()
        .filter_map(|entry| match entry {
            super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
            super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(names, ["Alpha", "alpha", "beta", "Äther"]);
}

fn test_lobby_song_info(song_path: &str) -> lobby_data::LobbySongInfo {
    lobby_data::LobbySongInfo {
        song_path: song_path.to_string(),
        title: Some("Song".to_string()),
        artist: Some("Artist".to_string()),
        song_length_seconds: Some(120.0),
        chart_hash: Some("hash".to_string()),
        chart_type: Some("dance-single".to_string()),
        chart_label: Some("Hard".to_string()),
        rate: Some(1.0),
    }
}

fn test_lobby_player(screen_name: &str) -> lobby_data::LobbyPlayer {
    lobby_data::LobbyPlayer {
        label: "Remote".to_string(),
        ready: false,
        screen_name: screen_name.to_string(),
        judgments: None,
        score: None,
        ex_score: None,
    }
}

fn test_joined_lobby(
    players: Vec<lobby_data::LobbyPlayer>,
    song_info: Option<lobby_data::LobbySongInfo>,
) -> lobby_data::JoinedLobby {
    lobby_data::JoinedLobby {
        code: "ABCD".to_string(),
        players,
        song_info,
    }
}

#[test]
fn stable_lobby_hud_reuses_select_music_presentation() {
    let mut state = init_placeholder();
    let joined = test_joined_lobby(
        vec![test_lobby_player("ScreenSelectMusic")],
        Some(test_lobby_song_info("Pack/Song")),
    );
    state
        .lobby_session
        .sync_runtime_view(crate::views::SimplyLoveLobbyRuntimeView {
            snapshot: Arc::new(lobby_data::Snapshot {
                connection: lobby_data::ConnectionState::Connected,
                available_lobbies: Vec::new(),
                joined_lobby: Some(joined),
                last_status: None,
            }),
            ..Default::default()
        });
    let assets = deadlib_assets::AssetManager::<()>::new();

    let _ = super::get_actors(&state, &assets, 1);
    let _ = super::get_actors(&state, &assets, 1);

    assert_eq!(
        state.lobby_hud_cache.borrow().stats(),
        super::lobby_hud::LobbyHudCacheStats { hits: 1, misses: 1 }
    );
}

#[test]
fn reset_preview_after_gameplay_preserves_selection_and_rearms_refresh() {
    let mut state = init_placeholder();
    state.entries = test_entries();
    state.selected_index = 4;
    state.last_refreshed_leaderboard_hash = Some("abc123".to_string());
    state.last_refreshed_leaderboard_hash_p2 = Some("def456".to_string());

    reset_preview_after_gameplay(&mut state, crate::views::SelectMusicHistoryView::default());

    assert_eq!(state.selected_index, 4);
    assert_eq!(state.last_refreshed_leaderboard_hash, None);
    assert_eq!(state.last_refreshed_leaderboard_hash_p2, None);
    assert_eq!(state.time_since_selection_change, PREVIEW_DELAY_SECONDS);
}

#[test]
fn reset_preview_after_gameplay_preserves_non_group_sort_modes() {
    let mut state = init_placeholder();
    state.sort_mode = WheelSortMode::Title;

    reset_preview_after_gameplay(&mut state, crate::views::SelectMusicHistoryView::default());

    assert_eq!(state.sort_mode, WheelSortMode::Title);
}

#[test]
fn last_used_policy_persists_standard_menu_sorts() {
    let mut state = init_placeholder();
    state.policy.interaction.remember_last_sort = true;

    let effect = dispatch_menu_action(
        &mut state,
        super::select_music_menu::Action::SortByTitle,
        profile_data::PlayerSide::P1,
    );

    assert_eq!(state.sort_mode, WheelSortMode::Title);
    assert!(matches!(
        effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Config(
            crate::SimplyLoveConfigRequest::SelectMusic(
                crate::SimplyLoveSelectMusicConfigRequest::LastSort(SelectMusicSort::Title)
            )
        ))
    ));
}

#[test]
fn fixed_default_policy_keeps_menu_sorts_session_only() {
    let mut state = init_placeholder();

    let effect = dispatch_menu_action(
        &mut state,
        super::select_music_menu::Action::SortByRecent,
        profile_data::PlayerSide::P1,
    );

    assert_eq!(state.sort_mode, WheelSortMode::Recent);
    assert!(matches!(effect, ThemeEffect::None));
}

#[test]
fn delayed_selection_updates_are_unblocked_on_plain_wheel() {
    let state = init_placeholder();

    assert!(!delayed_selection_updates_blocked(&state));
}

#[test]
fn delayed_selection_updates_stay_blocked_for_lobby_overlay() {
    let mut state = init_placeholder();
    state.lobby_overlay = super::lobby_overlay::show_overlay();

    assert!(delayed_selection_updates_blocked(&state));
}

#[test]
fn delayed_selection_updates_stay_blocked_for_song_search_and_downloads() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    assert!(delayed_selection_updates_blocked(&state));

    state.song_search = super::select_music_menu::SongSearchState::Hidden;
    state.downloads_overlay = super::select_music_menu::show_downloads_overlay();
    assert!(delayed_selection_updates_blocked(&state));
}

#[test]
fn nav_hold_delay_advances_with_logic_dt() {
    let mut state = init_placeholder();
    super::start_nav_hold(&mut state, super::NavDirection::Right);

    assert!(!super::advance_nav_hold(&mut state, 0.249));
    assert!(super::advance_nav_hold(&mut state, 0.002));
}

#[test]
fn srpg_shop_hold_navigation_uses_up_and_down_only() {
    assert_eq!(
        super::overlay_ud_dir(VirtualAction::p1_up),
        Some(super::NavDirection::Left)
    );
    assert_eq!(
        super::overlay_ud_dir(VirtualAction::p2_menu_down),
        Some(super::NavDirection::Right)
    );
    assert_eq!(super::overlay_ud_dir(VirtualAction::p1_left), None);
    assert_eq!(super::overlay_ud_dir(VirtualAction::p2_menu_right), None);
}

#[test]
fn tab_acceleration_tracks_press_and_release_while_shop_is_open() {
    let mut state = init_placeholder();
    state.srpg_shop_overlay =
        super::select_music_menu::show_srpg_shop_overlay(profile_data::PlayerSide::P1);

    super::handle_srpg_shop_raw_key(&mut state, Some(&raw_key(KeyCode::Tab, true, false)));
    assert!(state.srpg_tab_held);

    super::handle_srpg_shop_raw_key(&mut state, Some(&raw_key(KeyCode::Tab, false, false)));
    assert!(!state.srpg_tab_held);
}

#[test]
fn shop_defers_song_reload_until_the_overlay_closes() {
    let mut state = init_placeholder();
    state.ready_song_reload_dirs = vec![PathBuf::from("Stamina RPG 10 - Shops")];
    state.srpg_shop_overlay =
        super::select_music_menu::show_srpg_shop_overlay(profile_data::PlayerSide::P1);

    assert!(super::take_ready_song_reload_dirs(&mut state).is_empty());
    assert_eq!(state.ready_song_reload_dirs.len(), 1);

    super::select_music_menu::hide_srpg_shop_overlay(&mut state.srpg_shop_overlay);
    assert_eq!(
        super::take_ready_song_reload_dirs(&mut state),
        vec![PathBuf::from("Stamina RPG 10 - Shops")]
    );
    assert!(state.ready_song_reload_dirs.is_empty());
}

#[test]
fn ready_song_dirs_cross_typed_shell_reload_request() {
    let mut state = init_placeholder();
    state.songs_root = PathBuf::from("Songs");
    let pack_dirs = vec![PathBuf::from("Songs/Unlocks")];

    let effect = super::start_reload_song_dirs(&mut state, pack_dirs.clone());

    assert!(state.reload_ui.is_some());
    assert!(matches!(
        effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
            crate::SimplyLoveContentRequest::ReloadSongDirs {
                songs_root,
                pack_dirs: requested_dirs,
            }
        )) if songs_root == std::path::Path::new("Songs") && requested_dirs == pack_dirs
    ));
}

#[test]
fn shell_reload_events_drive_progress_and_completed_rebuild() {
    let mut state = init_placeholder();
    assert!(super::begin_reload_ui(&mut state));
    super::sync_reload_events(
        &mut state,
        vec![
            crate::views::SimplyLoveContentReloadEvent::Song {
                done: 3,
                total: 8,
                pack: "Pack".to_owned(),
                song: "Song".to_owned(),
            },
            crate::views::SimplyLoveContentReloadEvent::Finished {
                song_packs: Vec::new(),
            },
        ],
    );
    let reload = state
        .reload_ui
        .as_ref()
        .expect("reload chrome should remain");
    assert_eq!((reload.songs_done, reload.songs_total), (3, 8));
    assert_eq!(
        (reload.line2.as_str(), reload.line3.as_str()),
        ("Pack", "Song")
    );

    let effect = super::update_impl(
        &mut state,
        0.0,
        &deadsync_theme::views::SmxAssignmentView::default(),
    );

    assert!(matches!(effect, ThemeEffect::None));
    assert!(state.reload_ui.is_none());
    assert!(state.song_packs.is_empty());
}

#[test]
fn replaygain_progress_replaces_completed_song_scan_progress() {
    let mut state = init_placeholder();
    assert!(super::begin_reload_ui(&mut state));

    super::sync_reload_events(
        &mut state,
        [
            crate::views::SimplyLoveContentReloadEvent::Song {
                done: 156,
                total: 156,
                pack: "Downloaded Pack".to_owned(),
                song: "Last Song".to_owned(),
            },
            crate::views::SimplyLoveContentReloadEvent::Phase(
                crate::views::SimplyLoveContentReloadPhase::ReplayGain,
            ),
        ],
    );

    let reload = state.reload_ui.as_ref().expect("reload chrome");
    assert_eq!(super::reload_progress(reload), (0, 0, 0.0));

    super::sync_reload_events(
        &mut state,
        [crate::views::SimplyLoveContentReloadEvent::ReplayGain {
            done: 2,
            total: 10,
            line2: "Downloaded Pack".to_owned(),
            line3: "Analyzed Song".to_owned(),
        }],
    );

    let reload = state.reload_ui.as_ref().expect("reload chrome");
    assert_eq!(super::reload_progress(reload), (2, 10, 0.2));
    assert_eq!(
        (reload.line2.as_str(), reload.line3.as_str()),
        ("Downloaded Pack", "Analyzed Song")
    );
}

#[test]
fn opposite_direction_press_steps_once_then_stops_hold() {
    let mut state = init_placeholder();
    state.entries = test_entries();
    state.selected_index = 2;
    state.prev_selected_index = 2;

    let now = Instant::now();
    handle_pad_dir(
        &mut state,
        profile_data::PlayerSide::P1,
        PadDir::Right,
        true,
        now,
    );
    assert_eq!(state.selected_index, 3);
    assert_eq!(
        state.nav_key_held_direction,
        Some(super::NavDirection::Right)
    );

    handle_pad_dir(
        &mut state,
        profile_data::PlayerSide::P1,
        PadDir::Left,
        true,
        now + Duration::from_millis(60),
    );
    assert_eq!(state.selected_index, 2);
    assert_eq!(state.nav_key_held_direction, None);

    handle_pad_dir(
        &mut state,
        profile_data::PlayerSide::P1,
        PadDir::Right,
        false,
        now + Duration::from_millis(70),
    );
    assert_eq!(
        state.nav_key_held_direction,
        Some(super::NavDirection::Left)
    );
}

fn charted_song_entries() -> Vec<super::MusicWheelEntry> {
    vec![
        super::MusicWheelEntry::PackHeader {
            name: Arc::from("Pack"),
            original_index: 0,
            banner_path: None,
            song_count: 1,
            pack_key: Some(Arc::from("Pack")),
            parent_series: None,
        },
        super::MusicWheelEntry::Song(super::test_folder_stats_song(0)),
    ]
}

fn assert_sfx(effects: &[ThemeEffect], expected: &str) {
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )) if *path == expected
        )),
        "expected {expected} sfx, got {effects:?}"
    );
}

fn select_lr_event(
    state: &mut super::State,
    action: VirtualAction,
    slot: u32,
    pressed: bool,
    timestamp: Instant,
    source: InputSource,
) -> Vec<ThemeEffect> {
    let mut effects = Vec::new();
    super::handle_input(
        state,
        &input_event_at(action, source, slot, pressed, timestamp),
        false,
        &mut effects,
    );
    effects
}

fn select_lr_state(
    style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
) -> super::State {
    let mut state = init_placeholder();
    state.session.play_style = style;
    state.session.player_side = side;
    state.session.joined = if style.is_versus() {
        [true, true]
    } else {
        [
            side == profile_data::PlayerSide::P1,
            side == profile_data::PlayerSide::P2,
        ]
    };
    state.entries = charted_song_entries();
    let mut song = (*super::test_folder_stats_song(0)).clone();
    for chart in &mut song.charts {
        chart.chart_type = style.chart_type().to_owned();
    }
    state.entries[1] = super::MusicWheelEntry::Song(Arc::new(song));
    state.selected_index = 1;
    state.prev_selected_index = 1;
    state.selected_steps_index = 2;
    state.preferred_difficulty_index = 2;
    state.p2_selected_steps_index = 2;
    state.p2_preferred_difficulty_index = 2;
    state
}

#[test]
fn select_left_right_matches_menu_mapping_for_each_style_and_side() {
    use profile_data::{PlayStyle, PlayerSide};
    for style in [
        PlayStyle::Single,
        PlayStyle::Double,
        PlayStyle::Versus,
        PlayStyle::PumpSingle,
        PlayStyle::PumpDouble,
        PlayStyle::PumpVersus,
    ] {
        for side in [PlayerSide::P1, PlayerSide::P2] {
            for dedicated in [false, true] {
                for source in [InputSource::Keyboard, InputSource::Gamepad] {
                    for menu in [false, true] {
                        let mut state = select_lr_state(style, side);
                        state.policy.dedicated_menu_only = dedicated;
                        let (select, left, right) = match (side, menu) {
                            (PlayerSide::P1, false) => (
                                VirtualAction::p1_select,
                                VirtualAction::p1_left,
                                VirtualAction::p1_right,
                            ),
                            (PlayerSide::P1, true) => (
                                VirtualAction::p1_select,
                                VirtualAction::p1_menu_left,
                                VirtualAction::p1_menu_right,
                            ),
                            (PlayerSide::P2, false) => (
                                VirtualAction::p2_select,
                                VirtualAction::p2_left,
                                VirtualAction::p2_right,
                            ),
                            (PlayerSide::P2, true) => (
                                VirtualAction::p2_select,
                                VirtualAction::p2_menu_left,
                                VirtualAction::p2_menu_right,
                            ),
                        };
                        let now = Instant::now();
                        select_lr_event(&mut state, select, 0, true, now, source);
                        let effects = select_lr_event(&mut state, left, 1, true, now, source);
                        let expected = if dedicated && !menu { 2 } else { 1 };
                        assert_eq!(
                            super::steps_index_for_side(
                                style,
                                side,
                                state.selected_steps_index,
                                state.p2_selected_steps_index
                            ),
                            expected
                        );
                        if expected == 1 {
                            assert_sfx(&effects, "assets/sounds/easier.ogg");
                        }
                        let p2_slot = style.is_versus() && side == PlayerSide::P2;
                        assert_eq!(
                            if p2_slot {
                                state.p2_preferred_difficulty_index
                            } else {
                                state.preferred_difficulty_index
                            },
                            expected
                        );
                        if style.is_versus() {
                            assert_eq!(
                                if p2_slot {
                                    state.selected_steps_index
                                } else {
                                    state.p2_selected_steps_index
                                },
                                2
                            );
                        }
                        select_lr_event(&mut state, left, 1, false, now, source);
                        let effects = select_lr_event(&mut state, right, 2, true, now, source);
                        if expected == 1 {
                            assert_sfx(&effects, "assets/sounds/harder.ogg");
                        }
                        select_lr_event(&mut state, right, 2, false, now, source);
                        select_lr_event(&mut state, select, 0, false, now, source);
                        assert_eq!(state.selected_steps_index, 2);
                        assert_eq!(state.p2_selected_steps_index, 2);
                        assert_eq!(state.selected_index, 1);
                        assert_eq!(state.nav_key_held_direction, None);
                        assert!(!state.select_music_menu.is_visible());
                        if menu || !dedicated {
                            select_lr_event(&mut state, left, 1, true, now, source);
                            assert_eq!(state.selected_index, 0);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn select_difficulty_counts_gameplay_and_menu_aliases_once() {
    let mut state = select_lr_state(
        profile_data::PlayStyle::Single,
        profile_data::PlayerSide::P1,
    );
    let now = Instant::now();
    let source = InputSource::Gamepad;
    select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
    for action in [VirtualAction::p1_left, VirtualAction::p1_menu_left] {
        select_lr_event(&mut state, action, 1, true, now, source);
    }
    assert_eq!(state.selected_steps_index, 1);
    for action in [VirtualAction::p1_left, VirtualAction::p1_menu_left] {
        select_lr_event(&mut state, action, 1, false, now, source);
    }
    select_lr_event(&mut state, VirtualAction::p1_left, 1, true, now, source);
    assert_eq!(state.selected_steps_index, 0);
    assert_eq!(state.selected_index, 1);
    assert_eq!(state.nav_key_held_direction, None);
}

#[test]
fn select_difficulty_stops_existing_scroll_without_release_drift() {
    for (left, right) in [
        (VirtualAction::p1_menu_left, VirtualAction::p1_menu_right),
        (VirtualAction::p1_left, VirtualAction::p1_right),
    ] {
        let mut state = select_lr_state(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P1,
        );
        state.selected_index = 0;
        let now = Instant::now();
        let source = InputSource::Gamepad;
        select_lr_event(&mut state, right, 2, true, now, source);
        assert_eq!(state.selected_index, 1);
        assert!(super::advance_nav_hold(&mut state, 1.0));
        select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
        assert_eq!(state.nav_key_held_direction, None);
        select_lr_event(
            &mut state,
            left,
            1,
            true,
            now + Duration::from_secs(1),
            source,
        );
        assert_eq!(state.selected_steps_index, 1);
        assert!(!super::advance_nav_hold(&mut state, 1.0));
        select_lr_event(&mut state, left, 1, false, now, source);
        select_lr_event(&mut state, right, 2, false, now, source);
        select_lr_event(&mut state, VirtualAction::p1_select, 0, false, now, source);
        assert_eq!(state.selected_index, 1);
        assert_eq!(state.nav_key_held_direction, None);
        assert!(!state.select_music_menu.is_visible());
    }
}

#[test]
fn releasing_select_resumes_direction_still_held() {
    let mut state = select_lr_state(
        profile_data::PlayStyle::Single,
        profile_data::PlayerSide::P2,
    );
    let now = Instant::now();
    let source = InputSource::Keyboard;
    select_lr_event(&mut state, VirtualAction::p2_select, 0, true, now, source);
    select_lr_event(&mut state, VirtualAction::p2_right, 2, true, now, source);
    assert_eq!(state.selected_steps_index, 3);
    assert_eq!(state.nav_key_held_direction, None);
    select_lr_event(&mut state, VirtualAction::p2_select, 0, false, now, source);
    assert_eq!(
        state.nav_key_held_direction,
        Some(super::NavDirection::Right)
    );
    assert!(super::advance_nav_hold(&mut state, 1.0));
    select_lr_event(&mut state, VirtualAction::p2_right, 2, false, now, source);
    assert_eq!(state.nav_key_held_direction, None);
}

#[test]
fn versus_select_masks_only_its_players_direction_holds() {
    let mut state = select_lr_state(
        profile_data::PlayStyle::Versus,
        profile_data::PlayerSide::P1,
    );
    let now = Instant::now();
    let source = InputSource::Gamepad;
    select_lr_event(&mut state, VirtualAction::p1_right, 1, true, now, source);
    select_lr_event(&mut state, VirtualAction::p2_right, 2, true, now, source);
    assert!(super::advance_nav_hold(&mut state, 1.0));
    select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
    assert_eq!(
        state.nav_key_held_direction,
        Some(super::NavDirection::Right)
    );
    assert_eq!(state.nav_key_held_elapsed, Duration::from_secs(1));
    select_lr_event(&mut state, VirtualAction::p2_select, 3, true, now, source);
    assert_eq!(state.nav_key_held_direction, None);
    select_lr_event(&mut state, VirtualAction::p1_right, 1, false, now, source);
    select_lr_event(&mut state, VirtualAction::p1_select, 0, false, now, source);
    assert_eq!(state.nav_key_held_direction, None);
    select_lr_event(&mut state, VirtualAction::p2_select, 3, false, now, source);
    assert_eq!(
        state.nav_key_held_direction,
        Some(super::NavDirection::Right)
    );
}

#[test]
fn select_difficulty_consumes_headers_and_difficulty_boundaries() {
    for (song_index, steps_index, action) in [
        (0, 2, VirtualAction::p1_menu_left),
        (0, 2, VirtualAction::p1_menu_right),
        (1, 0, VirtualAction::p1_left),
        (1, 4, VirtualAction::p1_right),
    ] {
        let mut state = select_lr_state(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P1,
        );
        state.selected_index = song_index;
        state.selected_steps_index = steps_index;
        let now = Instant::now();
        let source = InputSource::Gamepad;
        select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
        let effects = select_lr_event(&mut state, action, 1, true, now, source);
        select_lr_event(&mut state, action, 1, false, now, source);
        assert_eq!(state.selected_index, song_index);
        assert_eq!(state.selected_steps_index, steps_index);
        assert_eq!(state.nav_key_held_direction, None);
        assert!(effects.is_empty());
    }
}

#[test]
fn select_start_still_opens_sort_menu_for_either_player() {
    for (side, select, start) in [
        (
            profile_data::PlayerSide::P1,
            VirtualAction::p1_select,
            VirtualAction::p1_start,
        ),
        (
            profile_data::PlayerSide::P2,
            VirtualAction::p2_select,
            VirtualAction::p2_start,
        ),
    ] {
        let mut state = select_lr_state(profile_data::PlayStyle::Single, side);
        let now = Instant::now();
        select_lr_event(&mut state, select, 0, true, now, InputSource::Keyboard);
        select_lr_event(&mut state, start, 1, true, now, InputSource::Keyboard);
        assert!(state.select_music_menu.is_visible());
        assert_eq!(state.selected_index, 1);
        assert_eq!(state.nav_key_held_direction, None);
    }
}

#[test]
fn menu_lr_exit_code_opens_exit_prompt() {
    let mut state = init_placeholder();
    state.entries = test_entries();
    state.selected_index = 2;
    state.prev_selected_index = 2;

    let now = Instant::now();
    let sequence = [
        PadDir::Left,
        PadDir::Left,
        PadDir::Right,
        PadDir::Right,
        PadDir::Left,
        PadDir::Left,
        PadDir::Right,
        PadDir::Right,
    ];
    let sequence_len = sequence.len();
    for (idx, dir) in sequence.into_iter().enumerate() {
        let t = now + Duration::from_millis(idx as u64 * 100);
        handle_pad_dir(&mut state, profile_data::PlayerSide::P1, dir, true, t);
        if idx + 1 < sequence_len {
            assert_eq!(state.exit_prompt, super::ExitPromptState::None);
            handle_pad_dir(
                &mut state,
                profile_data::PlayerSide::P1,
                dir,
                false,
                t + Duration::from_millis(20),
            );
        }
    }

    assert!(matches!(
        state.exit_prompt,
        super::ExitPromptState::Active {
            active_choice: 0,
            ..
        }
    ));
    assert_eq!(state.nav_key_held_direction, None);
    assert_eq!(state.menu_chord_mask, 0);
}

#[test]
fn up_down_chord_closes_expanded_pack_from_header() {
    let mut state = init_placeholder();
    state.all_entries = test_entries().into();
    state.entries = build_displayed_entries(
        &state.all_entries,
        None,
        Some("Pack A"),
        SelectMusicWheelStyle::Itg,
        false,
    );
    state.expanded_pack_name = Some(Arc::from("Pack A"));
    state.selected_index = 0;
    state.prev_selected_index = 0;

    let now = Instant::now();
    handle_pad_dir(
        &mut state,
        profile_data::PlayerSide::P1,
        PadDir::Up,
        true,
        now,
    );
    handle_pad_dir(
        &mut state,
        profile_data::PlayerSide::P1,
        PadDir::Down,
        true,
        now + Duration::from_millis(10),
    );

    assert_eq!(state.expanded_pack_name, None);
    assert!(matches!(
        state.entries.get(state.selected_index),
        Some(super::MusicWheelEntry::PackHeader { name, .. }) if name.as_ref() == "Pack A"
    ));
    assert!(state.displayed_chart_p1.is_none());
    assert!(state.displayed_chart_p2.is_none());
}

#[test]
fn only_dedicated_blocks_direct_lr_but_not_menu_lr_or_ud_codes() {
    assert!(super::direct_lr_blocked_by_dedicated_menu(
        VirtualAction::p1_left,
        true
    ));
    assert!(super::direct_lr_blocked_by_dedicated_menu(
        VirtualAction::p2_right,
        true
    ));
    assert!(!super::direct_lr_blocked_by_dedicated_menu(
        VirtualAction::p1_menu_left,
        true
    ));
    assert!(!super::direct_lr_blocked_by_dedicated_menu(
        VirtualAction::p1_up,
        true
    ));
    assert!(!super::direct_lr_blocked_by_dedicated_menu(
        VirtualAction::p1_left,
        false
    ));
}

#[test]
fn dedicated_wheel_hold_ignores_gameplay_arrow_alias_releases() {
    let mut state = init_placeholder();
    state.entries = test_entries();
    state.selected_index = 2;
    state.prev_selected_index = 2;
    state.policy.dedicated_menu_only = true;

    let now = Instant::now();
    let menu_slot = 100;
    handle_input(
        &mut state,
        &input_event_at(
            VirtualAction::p1_menu_left,
            InputSource::Gamepad,
            menu_slot,
            true,
            now,
        ),
        false,
    );
    state.nav_key_held_elapsed = Duration::from_secs(1);

    for (idx, (gameplay, menu_alias)) in [
        (VirtualAction::p1_left, VirtualAction::p1_menu_left),
        (VirtualAction::p1_down, VirtualAction::p1_menu_down),
        (VirtualAction::p1_up, VirtualAction::p1_menu_up),
        (VirtualAction::p1_right, VirtualAction::p1_menu_right),
    ]
    .into_iter()
    .enumerate()
    {
        let slot = idx as u32 + 1;
        let timestamp = now + Duration::from_millis(idx as u64 + 1);
        for event in [
            input_event_at(gameplay, InputSource::Gamepad, slot, true, timestamp),
            input_event_at(gameplay, InputSource::Gamepad, slot, false, timestamp),
            input_event_at(menu_alias, InputSource::Gamepad, slot, false, timestamp),
        ] {
            handle_input(&mut state, &event, false);
        }
        assert_eq!(
            state.nav_key_held_direction,
            Some(super::NavDirection::Left)
        );
        assert_eq!(state.nav_key_held_elapsed, Duration::from_secs(1));
    }

    handle_input(
        &mut state,
        &input_event_at(
            VirtualAction::p1_menu_left,
            InputSource::Gamepad,
            menu_slot,
            false,
            now + Duration::from_millis(10),
        ),
        false,
    );
    assert_eq!(state.nav_key_held_direction, None);
}

#[test]
fn only_dedicated_blocks_gameplay_arrows_in_select_music_menu() {
    assert!(crate::screens::input::dedicated_blocks_arrow(
        VirtualAction::p1_left,
        true
    ));
    assert!(crate::screens::input::dedicated_blocks_arrow(
        VirtualAction::p2_down,
        true
    ));
    assert!(!crate::screens::input::dedicated_blocks_arrow(
        VirtualAction::p1_menu_left,
        true
    ));
    assert!(!crate::screens::input::dedicated_blocks_arrow(
        VirtualAction::p1_left,
        false
    ));
}

#[test]
fn preview_mute_hotkey_toggles_plain_wheel() {
    let mut state = init_placeholder();
    state.currently_playing_preview_song = Some(test_song_with_music("preview", "preview.ogg"));
    state.currently_playing_preview_start_sec = Some(1.0);
    state.currently_playing_preview_length_sec = Some(10.0);

    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);

    assert_stop_then_consume(action);
    assert!(state.preview_music_muted);
    assert!(state.currently_playing_preview_song.is_none());
    assert_eq!(state.currently_playing_preview_start_sec, None);
    assert_eq!(state.currently_playing_preview_length_sec, None);

    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);

    assert!(action.consumed);
    assert!(matches!(action.effect, ThemeEffect::None));
    assert!(!state.preview_music_muted);
    assert_eq!(state.time_since_selection_change, PREVIEW_DELAY_SECONDS);
}

#[test]
fn player_options_mute_hotkey_resumes_preview_immediately() {
    let mut state = init_placeholder();
    state.policy.media.show_previews = true;
    let mut song = (*test_song("preview")).clone();
    song.music_path = Some(PathBuf::from("preview.ogg"));
    song.sample_start = Some(1.0);
    song.sample_length = Some(10.0);
    let song = Arc::new(song);
    state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
    state.selected_index = 0;
    state.currently_playing_preview_song = Some(song);
    state.currently_playing_preview_start_sec = Some(1.0);
    state.currently_playing_preview_length_sec = Some(10.0);

    let action =
        handle_player_options_mute_hotkey(&mut state, &raw_key(KeyCode::KeyM, true, false));
    assert_stop_then_consume(action);

    let action =
        handle_player_options_mute_hotkey(&mut state, &raw_key(KeyCode::KeyM, true, false));
    assert!(action.consumed);
    assert!(matches!(
        action.effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlayMusic { path, .. }
        )) if path == Path::new("preview.ogg")
    ));
    assert!(!state.preview_music_muted);
    assert_eq!(current_preview_path(&state), Some(Path::new("preview.ogg")));
}

#[test]
fn preview_mute_hotkey_toggles_lobby_locked_wheel() {
    let mut state = init_placeholder();
    state.currently_playing_preview_song = Some(test_song_with_music("preview", "preview.ogg"));
    state.currently_playing_preview_start_sec = Some(1.0);
    state.currently_playing_preview_length_sec = Some(10.0);

    let joined = test_joined_lobby(
        vec![
            test_lobby_player("ScreenSelectMusic"),
            test_lobby_player("ScreenEvaluationStage"),
        ],
        Some(test_lobby_song_info("Songs/Pack/Song")),
    );
    let snapshot = lobby_data::Snapshot {
        connection: lobby_data::ConnectionState::Connected,
        available_lobbies: Vec::new(),
        joined_lobby: Some(joined),
        last_status: None,
    };

    state
        .lobby_session
        .sync_runtime_view(crate::views::SimplyLoveLobbyRuntimeView {
            snapshot: std::sync::Arc::new(snapshot),
            ..Default::default()
        });
    assert_eq!(
        select_music_lobby_lock_text(&state).as_deref(),
        Some("Waiting for players to finish evaluation...")
    );

    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);

    assert_stop_then_consume(action);
    assert!(state.preview_music_muted);
    assert!(state.currently_playing_preview_song.is_none());
    assert_eq!(state.currently_playing_preview_start_sec, None);
    assert_eq!(state.currently_playing_preview_length_sec, None);
}

#[test]
fn preview_mute_hotkey_ignores_repeats_and_overlays() {
    let mut state = init_placeholder();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, true)), None);
    assert_ignored(action);
    assert!(!state.preview_music_muted);

    state.song_search = super::select_music_menu::begin_song_search();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);
    assert_consumed_quiet(action);
    assert!(!state.preview_music_muted);

    let mut state = init_placeholder();
    state.lobby_overlay = super::lobby_overlay::show_overlay();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);
    assert_ignored(action);
    assert!(!state.preview_music_muted);

    let mut state = init_placeholder();
    state.select_music_menu =
        super::select_music_menu::State::Visible(super::select_music_menu::open());
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);
    assert_ignored(action);
    assert!(!state.preview_music_muted);
}

#[test]
fn music_select_shortcut_song_search_opens_prompt() {
    let mut state = init_placeholder();
    state.policy.interaction.song_search_shortcut = KeyCode::KeyQ;
    let default_action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
    assert_ignored(default_action);

    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyQ, true, false)), None);
    assert_stop_search_consume(action);
    assert!(!matches!(
        state.song_search,
        super::select_music_menu::SongSearchState::Hidden
    ));
}

#[test]
fn ctrl_f_opens_song_search_and_bare_f_does_not() {
    // Bare F is an ordinary key; it must not open the overlay.
    let mut state = init_placeholder();
    state.policy.keyboard_features = true;
    let bare =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyF, true, false)), None);
    assert_ignored(bare);
    assert!(state.song_search.is_hidden());

    // Ctrl+F opens it, matching the Player Options setting search.
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::KeyF, true, false)),
        None,
        true,
        false,
        false,
        false,
    );
    assert_stop_search_consume(action);
    assert!(state.song_search.is_open());

    // Platforms deliver Ctrl+F as a plain "f" text event beside the keycode,
    // so text arriving while Ctrl is held must be rejected.
    for opener_text in ["f", "\u{6}"] {
        let typed = handle_raw_key_event_with_modifiers(
            &mut state,
            None,
            Some(opener_text),
            true,
            false,
            false,
            false,
        );
        assert_ignored(typed);
        assert_eq!(song_search_query(&state), Some(""));
    }

    // Released Ctrl types normally.
    let typed = handle_raw_key_event(&mut state, None, Some("f"));
    assert_search_request_or_none(typed);
    assert_eq!(song_search_query(&state), Some("f"));
}

#[test]
fn ctrl_f_is_ignored_without_keyboard_features() {
    let mut state = init_placeholder();
    state.policy.keyboard_features = false;
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::KeyF, true, false)),
        None,
        true,
        false,
        false,
        false,
    );
    assert_ignored(action);
    assert!(state.song_search.is_hidden());
}

#[test]
fn song_search_shortcut_ignores_opening_text_event() {
    let mut state = init_placeholder();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
    assert_stop_search_consume(action);

    let action = handle_raw_key_event(&mut state, None, Some("s"));
    assert_ignored(action);
    assert_eq!(song_search_query(&state), Some(""));

    let action = handle_raw_key_event(&mut state, None, Some("abc"));
    assert_search_request_or_none(action);
    assert_eq!(song_search_query(&state), Some("abc"));
}

#[test]
fn song_search_live_ignores_keyboard_start_action() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();

    let action = handle_raw_key_event(&mut state, None, Some("n"));
    assert_search_request_or_none(action);
    assert_eq!(song_search_query(&state), Some("n"));

    // Keyboard-sourced virtual actions are handled through the raw key path,
    // so a keyboard Start here is ignored and the overlay stays open.
    let action = handle_input(
        &mut state,
        &input_event(VirtualAction::p2_start, InputSource::Keyboard, true),
        false,
    );
    assert!(matches!(action, ThemeEffect::None));
    assert_eq!(song_search_query(&state), Some("n"));
}

#[test]
fn song_search_live_ignores_keyboard_back_select_actions() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();

    let action = handle_raw_key_event(&mut state, None, Some("abc"));
    assert_search_request_or_none(action);

    for action in [VirtualAction::p1_back, VirtualAction::p2_select] {
        let screen_action = handle_input(
            &mut state,
            &input_event(action, InputSource::Keyboard, true),
            false,
        );
        assert!(matches!(screen_action, ThemeEffect::None));
        assert_eq!(song_search_query(&state), Some("abc"));
    }
}

#[test]
fn song_search_gamepad_start_commits_and_back_cancels() {
    // With an empty catalog there is nothing to jump to, so Start simply
    // closes the overlay.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let action = handle_raw_key_event(&mut state, None, Some("song"));
    assert_search_request_or_none(action);
    let _ = handle_input(
        &mut state,
        &input_event(VirtualAction::p1_start, InputSource::Gamepad, true),
        false,
    );
    assert!(state.song_search.is_hidden());

    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let _ = handle_input(
        &mut state,
        &input_event(VirtualAction::p2_back, InputSource::Gamepad, true),
        false,
    );
    assert!(state.song_search.is_hidden());
}

#[test]
fn song_search_gamepad_horizontal_toggles_scope() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    assert_eq!(
        song_search_scope(&state),
        Some(super::select_music_menu::SongSearchScope::Song)
    );
    let _ = handle_input(
        &mut state,
        &input_event(VirtualAction::p1_menu_right, InputSource::Gamepad, true),
        false,
    );
    assert_eq!(
        song_search_scope(&state),
        Some(super::select_music_menu::SongSearchScope::Pack)
    );
}

#[test]
fn song_search_raw_keys_consume_keyboard_input() {
    // Enter commits (closes the overlay).
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let action = handle_raw_key_event(&mut state, None, Some("song"));
    assert_search_request_or_none(action);
    let action = handle_raw_key_event(
        &mut state,
        Some(&raw_key(KeyCode::Enter, true, false)),
        None,
    );
    assert_consumed_quiet(action);
    assert!(state.song_search.is_hidden());

    // Escape cancels.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let action = handle_raw_key_event(&mut state, None, Some("song"));
    assert_search_request_or_none(action);
    let action = handle_raw_key_event(
        &mut state,
        Some(&raw_key(KeyCode::Escape, true, false)),
        None,
    );
    assert_consumed_quiet(action);
    assert!(state.song_search.is_hidden());

    // Tab accepts the ghost completion; it does NOT change scope.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::Tab, true, false)), None);
    assert_search_then_consume(action);
    assert_eq!(
        song_search_scope(&state),
        Some(super::select_music_menu::SongSearchScope::Song)
    );

    // Shift+Tab switches the search scope.
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::Tab, true, false)),
        None,
        false,
        true,
        false,
        false,
    );
    assert_search_then_consume(action);
    assert_eq!(
        song_search_scope(&state),
        Some(super::select_music_menu::SongSearchScope::Pack)
    );

    // Alt+Tab passes through (not consumed) and leaves the overlay untouched
    // so the OS can switch windows.
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::Tab, true, false)),
        None,
        false,
        false,
        true,
        false,
    );
    assert_ignored(action);
    assert_eq!(
        song_search_scope(&state),
        Some(super::select_music_menu::SongSearchScope::Pack)
    );

    // Cmd/Super+Tab (macOS app switcher) also passes through untouched.
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::Tab, true, false)),
        None,
        false,
        false,
        false,
        true,
    );
    assert_ignored(action);
    assert_eq!(
        song_search_scope(&state),
        Some(super::select_music_menu::SongSearchScope::Pack)
    );

    // Backspace edits the query.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let action = handle_raw_key_event(&mut state, None, Some("ab"));
    assert_search_request_or_none(action);
    let action = handle_raw_key_event(
        &mut state,
        Some(&raw_key(KeyCode::Backspace, true, false)),
        None,
    );
    assert_search_then_consume(action);
    assert_eq!(song_search_query(&state), Some("a"));
}

#[test]
fn song_search_ctrl_backspace_deletes_word() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let action = handle_raw_key_event(&mut state, None, Some("hello world"));
    assert_search_request_or_none(action);

    // Ctrl+Backspace removes the last word (and its trailing space).
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::Backspace, true, false)),
        None,
        true,
        false,
        false,
        false,
    );
    assert_search_then_consume(action);
    assert_eq!(song_search_query(&state), Some("hello "));

    // Alt+Backspace (mac word-delete) removes the remaining word too.
    let action = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::Backspace, true, false)),
        None,
        false,
        false,
        true,
        false,
    );
    assert_search_then_consume(action);
    assert_eq!(song_search_query(&state), Some(""));
}

#[test]
fn song_search_named_key_text_does_not_reset_the_highlight() {
    // Named keys are delivered as text too (Enter is "\r"). Re-ranking on
    // those would snap the highlight back to the top match.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let _ = handle_raw_key_event(&mut state, None, Some("ab"));
    if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.selected_index = 2;
    }
    let before = state.song_search_generation;

    for named in ["\r", "\t", "\u{8}", "\u{1b}"] {
        let _ = handle_raw_key_event(&mut state, None, Some(named));
    }

    assert_eq!(song_search_query(&state), Some("ab"));
    assert_eq!(
        state.song_search_generation, before,
        "control-only text must not queue a re-rank"
    );
    assert!(matches!(
        &state.song_search,
        super::select_music_menu::SongSearchState::Open(open) if open.selected_index == 2
    ));
}

#[test]
fn song_search_keeps_the_difficulty_filter_when_completing() {
    // Tab replaces the free text only; dropping "[12]" would silently widen
    // the search to every difficulty.
    let completed =
        super::select_music_menu::song_search_query_completed_with("[12] butt", "Butterfly");
    assert_eq!(completed, "[12] Butterfly");

    // A BPM token is kept verbatim, since the parsed tier cannot rebuild it.
    let completed =
        super::select_music_menu::song_search_query_completed_with("[180] sun", "Sunlight");
    assert_eq!(completed, "[180] Sunlight");
}

#[test]
fn song_search_tab_is_a_noop_without_a_ghost() {
    // No matches means nothing was offered, so Tab must not rewrite the query.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let _ = handle_raw_key_event(&mut state, None, Some("abc"));
    let before = state.song_search_generation;

    super::accept_song_search_ghost(&mut state);

    assert_eq!(song_search_query(&state), Some("abc"));
    assert_eq!(state.song_search_generation, before);
}

#[test]
fn song_search_shortcut_latch_is_cleared_by_a_key_event() {
    // A shortcut key with no text representation would otherwise leave the
    // latch set and swallow the first character the user types.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    state.song_search_ignore_next_text = true;

    let _ = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&raw_key(KeyCode::F3, true, false)),
        None,
        false,
        false,
        false,
        false,
    );
    let _ = handle_raw_key_event(&mut state, None, Some("a"));

    assert_eq!(song_search_query(&state), Some("a"));
}

#[test]
fn sync_refresh_preserves_options_for_song_analysis_and_style_changes() {
    let mut pack = test_pack("Test", "");
    pack.songs.push(super::test_folder_stats_song(0));
    let mut state = super::init(super::SelectMusicInitView {
        song_packs: vec![pack],
        ..Default::default()
    });
    let policy = state.policy;
    super::sync_runtime_view(
        &mut state,
        crate::views::SelectMusicRuntimeView {
            settings: Some(crate::views::SelectMusicSettingsView {
                arrow_bounce_offset: 0.0,
                policy,
                sync_graph_mode: SyncGraphMode::BeatIndex,
                sync_graph_orientation: GraphOrientation::Horizontal,
                sync_graph_origin: GraphOrigin::Top,
                sync_confidence_percent: 70,
            }),
            ..Default::default()
        },
    );

    for style_change in [false, false, true] {
        if style_change {
            super::refresh_after_style_switch(&mut state);
        } else {
            let packs = state.song_packs.clone();
            super::refresh_from_song_packs(&mut state, packs);
        }
        super::show_sync_song_overlay(&mut state);
        let super::SyncOverlayState::NullOrDie(overlay) = &state.sync_overlay else {
            panic!("song analysis should open after the rebuild");
        };
        assert_eq!(overlay.confidence_threshold, 0.70);
        assert_eq!(overlay.graph_mode, SyncGraphMode::BeatIndex);
        assert_eq!(overlay.graph_orientation, GraphOrientation::Horizontal);
        assert_eq!(overlay.graph_origin, GraphOrigin::Top);
    }
}

#[test]
fn sync_refresh_keeps_custom_threshold_for_subsequent_pack_reviews() {
    let song = super::test_folder_stats_song(0);
    let mut pack = test_pack("Test", "");
    pack.songs.push(song.clone());
    let mut state = super::init(super::SelectMusicInitView {
        song_packs: vec![pack],
        ..Default::default()
    });
    state.sync_confidence_percent = 70;

    for _ in 0..3 {
        state.selected_index = state
            .entries
            .iter()
            .position(|entry| entry.pack_key() == Some("Test"))
            .unwrap();
        super::pack_sync::show_from_selected(&mut state);
        super::apply_sync_analysis_events(
            &mut state,
            crate::SimplyLoveSyncOwner::SelectMusicPack,
            &mut vec![
                crate::SimplyLoveSyncEvent::RowCached {
                    index: 0,
                    result: crate::SimplyLoveSyncResult {
                        bias_ms: -4.0,
                        confidence: 0.75,
                    },
                    applied: false,
                },
                crate::SimplyLoveSyncEvent::Finished,
            ],
        );
        let mut effects = Vec::new();
        super::pack_sync::handle_input(
            &mut state,
            &input_event(VirtualAction::p1_start, InputSource::Keyboard, true),
            &mut effects,
        );
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                    crate::SimplyLoveSyncRequest::ApplySongOffsetBatch { changes, .. }
                )) if changes.len() == 1 && changes[0].simfile_path == song.simfile_path
            )),
            "75% confidence must remain eligible at the saved 70% threshold"
        );

        // Saving offsets replaces song Arcs and rebuilds the wheel.
        let mut packs = state.song_packs.clone();
        let mut updated = (*packs[0].songs[0]).clone();
        updated.offset += 0.004;
        packs[0].songs[0] = Arc::new(updated);
        super::refresh_from_song_packs(&mut state, packs);
    }
}

#[test]
fn sync_refresh_keeps_collapsed_pack_selection_instead_of_last_played_song() {
    for (wheel_style, initial_sort) in [
        (SelectMusicWheelStyle::Itg, SelectMusicSort::Group),
        (SelectMusicWheelStyle::Iidx, SelectMusicSort::Group),
        (SelectMusicWheelStyle::Itg, SelectMusicSort::Series),
        (SelectMusicWheelStyle::Iidx, SelectMusicSort::Series),
    ] {
        let mut played = (*super::test_folder_stats_song(0)).clone();
        played.music_path = Some(PathBuf::from("Songs/Played/song.ogg"));
        let mut played_pack = test_pack("Played", "Series");
        played_pack.songs.push(Arc::new(played));
        let mut selected_pack = test_pack("Selected", "Series");
        selected_pack.songs.push(super::test_folder_stats_song(1));
        let mut init_view = super::SelectMusicInitView {
            song_packs: vec![played_pack, selected_pack],
            last_played: crate::views::SelectMusicLastPlayedView {
                song_music_path: Some("Songs/Played/song.ogg".to_owned()),
                ..Default::default()
            },
            ..Default::default()
        };
        init_view.policy.interaction.wheel_style = wheel_style;
        init_view.policy.interaction.initial_sort = initial_sort;
        let mut state = super::init(init_view);
        super::close_open_section_one_level(&mut state);
        let expanded_series = state.expanded_series_name.clone();
        state.selected_index = state
            .entries
            .iter()
            .position(|entry| entry.pack_key() == Some("Selected"))
            .unwrap();
        super::pack_sync::show_from_selected(&mut state);

        let packs = state.song_packs.clone();
        super::refresh_from_song_packs(&mut state, packs);

        assert_eq!(state.expanded_pack_name, None);
        assert_eq!(state.expanded_series_name, expanded_series);
        assert_eq!(
            state.entries[state.selected_index].pack_key(),
            Some("Selected")
        );
        assert!(
            state
                .entries
                .iter()
                .all(|entry| !matches!(entry, super::MusicWheelEntry::Song(_)))
        );
    }
}

#[test]
fn song_search_generation_survives_a_catalog_reload() {
    // The worker and its channels outlive the reload, so a restarted
    // counter would make in-flight results look current again.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let _ = handle_raw_key_event(&mut state, None, Some("abc"));
    let before = state.song_search_generation;
    assert!(before > 0);

    let song_packs = std::mem::take(&mut state.song_packs);
    super::refresh_after_reload(&mut state, song_packs);

    assert!(
        state.song_search_generation >= before,
        "generation must not restart at 0 across a reload"
    );
}

#[test]
fn song_search_generation_survives_screen_reentry() {
    // Leaving and re-entering Select Music builds a fresh State, but the
    // worker and its result queue are shell-owned and persist, so a result
    // queued on the previous visit could still be sitting in the channel.
    // The counter has to carry over or that stale result matches the new
    // screen's generation and gets applied as current.
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    let _ = handle_raw_key_event(&mut state, None, Some("abc"));
    let before = state.song_search_generation;
    assert!(before > 0);

    let mut reentered = init_placeholder();
    assert_eq!(
        reentered.song_search_generation, 0,
        "a fresh screen starts at 0"
    );
    super::adopt_song_search_generation(&mut reentered, &state);

    assert_eq!(
        reentered.song_search_generation, before,
        "generation must not restart at 0 across screen re-entry"
    );
}

#[test]
fn song_search_stale_matches_are_not_committed() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.matches = vec![super::select_music_menu::SongSearchMatch::Pack {
            name: "Pack".into(),
            song_count: 1,
            score: 0,
        }];
        open.matches_generation = 1;
        open.request_generation = 2;
    }

    super::commit_song_search(&mut state);
    assert!(
        state.song_search.is_open(),
        "a commit against an outdated list must wait for the new ranking"
    );

    if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.matches_generation = 2;
    }
    super::commit_song_search(&mut state);
    assert!(state.song_search.is_hidden());
}

#[test]
fn song_search_applies_only_matching_generation() {
    let mut state = init_placeholder();
    state.song_search = super::select_music_menu::begin_song_search();
    if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.request_generation = 7;
    }

    // A stale result (older generation) is discarded.
    super::apply_song_search_result(
        &mut state,
        crate::SimplyLoveSongSearchResult {
            generation: 6,
            matches: Vec::new(),
        },
    );
    assert!(matches!(
        &state.song_search,
        super::select_music_menu::SongSearchState::Open(open) if !open.has_result
    ));

    // The matching generation is applied and marks that a result arrived.
    super::apply_song_search_result(
        &mut state,
        crate::SimplyLoveSongSearchResult {
            generation: 7,
            matches: Vec::new(),
        },
    );
    assert!(matches!(
        &state.song_search,
        super::select_music_menu::SongSearchState::Open(open) if open.has_result
    ));
}

#[test]
fn music_select_shortcuts_defer_to_bound_player_keys() {
    let search_key = raw_key(KeyCode::KeyS, true, false);
    let mut keymap = Keymap::default();
    assert!(!keymap_has_player_input(&keymap, &search_key));

    keymap.bind(
        VirtualAction::system_fast_forward,
        &[InputBinding::Key(KeyCode::KeyS)],
    );
    assert!(!keymap_has_player_input(&keymap, &search_key));

    keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::KeyS)]);
    assert!(keymap_has_player_input(&keymap, &search_key));
}

#[test]
fn music_select_shortcut_test_input_shows_overlay() {
    let mut state = init_placeholder();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyT, true, false)), None);
    assert_stop_then_consume(action);
    assert!(state.test_input_overlay_visible);
}

#[test]
fn pump_center_confirms_select_music_prompts() {
    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::PumpSingle;
    state.song_launch_prompt = super::SongLaunchPrompt::OfferOptions;

    let effect = handle_input(
        &mut state,
        &input_event(VirtualAction::p1_center, InputSource::Gamepad, true),
        false,
    );

    assert!(matches!(
        effect,
        ThemeEffect::Batch(effects) if effects.iter().any(|effect| matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
                super::SongLaunchRequest::PlayerOptions
            ))
        ))
    ));
    assert_eq!(
        state.song_launch_prompt,
        super::SongLaunchPrompt::OfferOptions
    );
}

#[test]
fn pump_center_remains_center_in_test_input_overlay() {
    let mut state = init_placeholder();
    state.session.play_style = profile_data::PlayStyle::PumpSingle;
    state.test_input_overlay_visible = true;

    handle_input(
        &mut state,
        &input_event(VirtualAction::p1_center, InputSource::Gamepad, true),
        false,
    );

    assert!(state.test_input_overlay_visible);
}

#[test]
fn music_select_shortcut_practice_requires_selected_song() {
    // No song selected: the Practice shortcut does nothing.
    let mut state = init_placeholder();
    state.entries = Vec::new();
    state.selected_index = 0;
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyP, true, false)), None);
    assert!(!matches!(
        action.effect,
        ThemeEffect::Navigate(super::Screen::Practice)
    ));

    // With a song selected: the Practice shortcut navigates to Practice.
    let mut state = init_placeholder();
    state.entries = vec![super::MusicWheelEntry::Song(test_song("Shortcut Song"))];
    state.selected_index = 0;
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyP, true, false)), None);
    assert!(action.consumed);
    assert!(matches!(
        action.effect,
        ThemeEffect::Navigate(super::Screen::Practice)
    ));
}

#[test]
fn music_select_shortcut_ignored_with_menu_open_or_repeat() {
    // Key repeats are ignored.
    let mut state = init_placeholder();
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, true)), None);
    assert_ignored(action);
    assert!(matches!(
        state.song_search,
        super::select_music_menu::SongSearchState::Hidden
    ));

    // The shortcut is suppressed while the options menu is open.
    let mut state = init_placeholder();
    state.select_music_menu =
        super::select_music_menu::State::Visible(super::select_music_menu::open());
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
    assert!(matches!(
        state.song_search,
        super::select_music_menu::SongSearchState::Hidden
    ));
    assert_ignored(action);

    // The shortcut is suppressed while the exit prompt is showing.
    let mut state = init_placeholder();
    state.exit_prompt = super::ExitPromptState::Active {
        elapsed: 0.0,
        active_choice: 0,
        switch_from: None,
        switch_elapsed: 0.0,
    };
    let action =
        handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
    assert!(matches!(
        state.song_search,
        super::select_music_menu::SongSearchState::Hidden
    ));
    assert_ignored(action);
}

#[test]
fn song_delete_shortcut_requires_enabled_settled_song() {
    let key = raw_key(KeyCode::Backspace, true, false);
    let mut state = init_placeholder();
    state.entries = vec![super::MusicWheelEntry::Song(test_song("Delete Me"))];

    let disabled = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&key),
        None,
        true,
        false,
        false,
        false,
    );
    assert_ignored(disabled);
    assert!(state.song_delete_prompt.is_none());

    state.policy.allow_song_deletion = true;
    state.wheel_offset_from_selection = 0.25;
    let moving = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&key),
        None,
        true,
        false,
        false,
        false,
    );
    assert_ignored(moving);
    assert!(state.song_delete_prompt.is_none());

    state.wheel_offset_from_selection = 0.0;
    let opened = handle_raw_key_event_with_modifiers(
        &mut state,
        Some(&key),
        None,
        true,
        false,
        false,
        false,
    );
    assert_stop_then_consume(opened);
    assert!(
        state
            .song_delete_prompt
            .as_ref()
            .is_some_and(|prompt| !prompt.yes_selected)
    );
}

#[test]
fn song_delete_prompt_defaults_no_and_requests_selected_song() {
    let mut state = init_placeholder();
    let song = test_song("Delete Me");
    let simfile_path = song.simfile_path.clone();
    state.entries = vec![super::MusicWheelEntry::Song(song)];
    state.policy.allow_song_deletion = true;
    assert!(super::begin_song_delete_prompt(&mut state));

    let start = input_event(VirtualAction::p1_start, InputSource::Keyboard, true);
    assert!(matches!(
        super::handle_song_delete_prompt_input(&mut state, &start),
        ThemeEffect::None
    ));
    assert!(state.song_delete_prompt.is_none());

    assert!(super::begin_song_delete_prompt(&mut state));
    let right = input_event(VirtualAction::p1_right, InputSource::Keyboard, true);
    super::handle_song_delete_prompt_input(&mut state, &right);
    let effect = super::handle_song_delete_prompt_input(&mut state, &start);
    assert!(matches!(
        effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
            crate::SimplyLoveContentRequest::DeleteSong { simfile_path: requested }
        )) if requested == simfile_path
    ));
    assert!(
        state
            .song_delete_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.pending)
    );
}

#[test]
fn sync_low_confidence_warning_mentions_confidence_and_threshold() {
    let warning = sync_low_confidence_warning(Some(0.73), 0.80).unwrap();
    assert!(warning.contains("73%"));
    assert!(warning.contains("80%"));
}

#[test]
fn sync_overlay_shows_streamed_heat_while_running() {
    let overlay = test_running_sync_overlay();
    let actors = render_null_or_die_overlay(&overlay);
    let heat_alpha = actors.iter().find_map(|actor| match actor {
        deadlib_present::actors::Actor::Sprite { source, tint, .. }
            if source.texture_key() == Some(super::SYNC_HEAT_TEXTURE_KEY) =>
        {
            Some(tint[3])
        }
        _ => None,
    });

    assert_eq!(heat_alpha, Some(super::SYNC_HEAT_ALPHA));
}

#[test]
fn sync_overlay_accepts_cached_single_chart_result() {
    let mut overlay = test_running_sync_overlay();
    let mut events = vec![crate::SimplyLoveSyncEvent::SongFinished(Ok(
        crate::SimplyLoveSyncSongResult {
            estimate: crate::SimplyLoveSyncResult {
                bias_ms: -4.0,
                confidence: 0.93,
            },
            plot: crate::SimplyLoveSyncPlotView {
                freq_rows: 1,
                digest_rows: 1,
                cols: 3,
                post_rows: 1,
                freq_domain: vec![0.2, 0.4, 0.6],
                beat_digest: vec![0.3, 0.5, 0.7],
                post_kernel: vec![0.4, 0.6, 0.8],
                convolution: vec![0.1, 0.9, 0.2],
                times_ms: vec![-1.0, 0.0, 1.0],
                edge_discard: 0,
            },
            cached: true,
        },
    ))];
    super::apply_song_sync_events(&mut overlay, &mut events);

    assert_eq!(overlay.phase, super::NullOrDieOverlayPhase::Ready);
    assert!(events.is_empty());
    assert!(overlay.result_cached);
    assert_eq!(overlay.final_bias_ms, Some(-4.0));
    assert_eq!(overlay.freq_domain, [0.2, 0.4, 0.6]);
    assert_eq!(overlay.beat_digest, [0.3, 0.5, 0.7]);
    assert_eq!(overlay.post_kernel, [0.4, 0.6, 0.8]);
    assert!(overlay.curve_mesh.is_some());
}

#[test]
fn sync_beat_markers_follow_vertical_origin() {
    assert_eq!(sync_beat_marker_rows(10), [Some(0), Some(4), Some(9)]);

    let bottom_start = sync_beat_row_y(0, 10, 20.0, 100.0, GraphOrigin::Bottom);
    let bottom_middle = sync_beat_row_y(4, 10, 20.0, 100.0, GraphOrigin::Bottom);
    let bottom_end = sync_beat_row_y(9, 10, 20.0, 100.0, GraphOrigin::Bottom);
    assert!(bottom_start > bottom_middle);
    assert!(bottom_middle > bottom_end);

    let top_start = sync_beat_row_y(0, 10, 20.0, 100.0, GraphOrigin::Top);
    let top_middle = sync_beat_row_y(4, 10, 20.0, 100.0, GraphOrigin::Top);
    let top_end = sync_beat_row_y(9, 10, 20.0, 100.0, GraphOrigin::Top);
    assert!(top_start < top_middle);
    assert!(top_middle < top_end);
}

#[test]
fn sync_beat_markers_only_appear_on_vertical_beat_axes() {
    let mut overlay = test_running_sync_overlay();
    assert_eq!(sync_beat_axis_rows(&overlay), Some(2));

    overlay.graph_orientation = GraphOrientation::Horizontal;
    assert_eq!(sync_beat_axis_rows(&overlay), None);

    overlay.graph_orientation = GraphOrientation::Vertical;
    overlay.graph_mode = deadsync_config::theme::SyncGraphMode::Frequency;
    assert_eq!(sync_beat_axis_rows(&overlay), None);

    overlay.graph_mode = deadsync_config::theme::SyncGraphMode::PostKernelFingerprint;
    overlay.kernel_target = crate::SimplyLoveSyncKernelTarget::Accumulator;
    assert_eq!(sync_beat_axis_rows(&overlay), None);
}

#[test]
fn sync_overlay_renders_beat_markers_in_origin_order() {
    let mut overlay = test_running_sync_overlay();
    overlay.total_beats = 10;
    let marker_ys = |overlay: &super::NullOrDieOverlayData| {
        render_null_or_die_overlay(overlay)
            .into_iter()
            .filter_map(|actor| match actor {
                deadlib_present::actors::Actor::Text { offset, z, .. }
                    if z == super::SYNC_OVERLAY_Z + 8 =>
                {
                    Some(offset[1])
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let bottom = marker_ys(&overlay);
    assert_eq!(bottom.len(), 3);
    assert!(bottom[0] > bottom[1] && bottom[1] > bottom[2]);

    overlay.graph_origin = GraphOrigin::Top;
    let top = marker_ys(&overlay);
    assert_eq!(top.len(), 3);
    assert!(top[0] < top[1] && top[1] < top[2]);
}

#[test]
fn horizontal_sync_heat_transposes_graph_axes() {
    let matrix = [0.0, 1.0, 2.0, 3.0];
    let vertical = build_sync_heat_image(
        &matrix,
        2,
        2,
        SyncGraphCols {
            total: 2,
            first: 0,
            end: 2,
        },
        [2.0, 2.0],
        GraphOrientation::Vertical,
        GraphOrigin::Top,
        None,
    )
    .unwrap();
    let horizontal = build_sync_heat_image(
        &matrix,
        2,
        2,
        SyncGraphCols {
            total: 2,
            first: 0,
            end: 2,
        },
        [2.0, 2.0],
        GraphOrientation::Horizontal,
        GraphOrigin::Bottom,
        None,
    )
    .unwrap();
    let horizontal_top = build_sync_heat_image(
        &matrix,
        2,
        2,
        SyncGraphCols {
            total: 2,
            first: 0,
            end: 2,
        },
        [2.0, 2.0],
        GraphOrientation::Horizontal,
        GraphOrigin::Top,
        None,
    )
    .unwrap();

    assert_eq!(horizontal.as_raw(), horizontal_top.as_raw());
    assert_eq!(horizontal.get_pixel(0, 0), vertical.get_pixel(1, 0));
    assert_eq!(horizontal.get_pixel(1, 0), vertical.get_pixel(1, 1));
    assert_eq!(horizontal.get_pixel(0, 1), vertical.get_pixel(0, 0));
    assert_eq!(horizontal.get_pixel(1, 1), vertical.get_pixel(0, 1));
}

#[test]
fn vertical_sync_heat_supports_bottom_and_top_origins() {
    let matrix = [0.0, 1.0];
    let cols = SyncGraphCols {
        total: 1,
        first: 0,
        end: 1,
    };
    let bottom = build_sync_heat_image(
        &matrix,
        2,
        2,
        cols,
        [1.0, 2.0],
        GraphOrientation::Vertical,
        GraphOrigin::Bottom,
        None,
    )
    .unwrap();
    let top = build_sync_heat_image(
        &matrix,
        2,
        2,
        cols,
        [1.0, 2.0],
        GraphOrientation::Vertical,
        GraphOrigin::Top,
        None,
    )
    .unwrap();

    assert_eq!(bottom.get_pixel(0, 1), top.get_pixel(0, 0));
    assert_eq!(bottom.get_pixel(0, 0), top.get_pixel(0, 1));
    assert_ne!(bottom.get_pixel(0, 0), bottom.get_pixel(0, 1));
}

#[test]
fn horizontal_sync_heat_uses_zoomed_columns() {
    let matrix = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
    let full = build_sync_heat_image(
        &matrix,
        1,
        1,
        SyncGraphCols {
            total: 10,
            first: 0,
            end: 10,
        },
        [10.0, 1.0],
        GraphOrientation::Vertical,
        GraphOrigin::Bottom,
        None,
    )
    .unwrap();
    let zoomed = build_sync_heat_image(
        &matrix,
        1,
        1,
        SyncGraphCols {
            total: 10,
            first: 4,
            end: 6,
        },
        [1.0, 2.0],
        GraphOrientation::Horizontal,
        GraphOrigin::Bottom,
        None,
    )
    .unwrap();

    assert_eq!(zoomed.get_pixel(0, 0), full.get_pixel(5, 0));
    assert_eq!(zoomed.get_pixel(0, 1), full.get_pixel(4, 0));
}

#[test]
fn horizontal_sync_bias_axis_runs_bottom_to_top() {
    let times = [-10.0, 10.0];
    assert_eq!(sync_bias_axis_pos(-10.0, &times, 101.0, true), 100.0);
    assert_eq!(sync_bias_axis_pos(0.0, &times, 101.0, true), 50.0);
    assert_eq!(sync_bias_axis_pos(10.0, &times, 101.0, true), 0.0);
}

#[test]
fn horizontal_sync_graph_keeps_wide_layout() {
    let (graph_w, graph_h) = sync_overlay_graph_size();
    assert_eq!(graph_h, 132.0);
    assert!(graph_w > graph_h * 3.0);
}

#[test]
fn horizontal_sync_graph_zooms_to_relevant_time() {
    let times = (-50..50).map(f64::from).collect::<Vec<_>>();
    let cols = sync_graph_cols(
        times.len(),
        &times,
        GraphOrientation::Horizontal,
        Some(-10.0),
    );

    assert_eq!(cols.end - cols.first, 20);
    assert!(cols.first <= 40 && cols.end > 40);
    assert_eq!(
        sync_graph_cols(times.len(), &times, GraphOrientation::Vertical, Some(-10.0),),
        SyncGraphCols {
            total: 100,
            first: 0,
            end: 100,
        }
    );
}

#[test]
fn itg_wheel_style_keeps_other_pack_headers_visible() {
    let entries = build_displayed_entries(
        &test_entries(),
        None,
        Some("Pack A"),
        SelectMusicWheelStyle::Itg,
        false,
    );

    assert_eq!(entries.len(), 4);
    assert!(matches!(
        entries[0],
        super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
    ));
    assert!(matches!(
        entries[3],
        super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack B"
    ));
}

#[test]
fn fast_internal_lookups_preserve_select_music_keys() {
    let entries = test_entries();
    let cache = super::FolderStatsCache::new(&entries);
    assert_eq!(cache.pack_by_key.get("Pack A"), Some(&0));
    assert_eq!(cache.pack_by_key.get("Pack B"), Some(&1));
    assert_eq!(cache.pack_by_key.get("Missing"), None);

    let mut state = init_placeholder();
    state.new_pack_names.insert("Pack B".to_string());
    let super::MusicWheelEntry::Song(song) = &entries[1] else {
        panic!("fixture should contain a song after its pack header");
    };
    let song_ptr = Arc::as_ptr(song) as usize;
    state.wheel_song_meta.insert(
        song_ptr,
        music_wheel::wheel_song_meta(song, "dance-single", true, false, SyncPref::Itg),
    );

    assert!(state.new_pack_names.contains("Pack B"));
    let meta = state.wheel_song_meta.get(&song_ptr).unwrap();
    assert!(meta.has_edit);
    assert_eq!(meta.sync_pref, SyncPref::Itg);
}

#[test]
fn sort_switch_shares_cached_entries_and_header_storage() {
    let mut state = init_placeholder();
    state.sort_mode = WheelSortMode::Title;
    state.group_entries = test_entries().into();

    super::apply_wheel_sort(&mut state, WheelSortMode::Group);

    assert!(Arc::ptr_eq(&state.all_entries, &state.group_entries));
    assert_eq!(state.expanded_pack_name.as_deref(), Some("Pack A"));
    assert_eq!(song_titles(&state.entries), ["Song A1", "Song A2"]);
    let super::MusicWheelEntry::PackHeader {
        name: cached_name,
        pack_key: Some(cached_key),
        ..
    } = &state.group_entries[0]
    else {
        panic!("group cache should begin with a keyed pack header");
    };
    let super::MusicWheelEntry::PackHeader {
        name: visible_name,
        pack_key: Some(visible_key),
        ..
    } = &state.entries[0]
    else {
        panic!("visible entries should preserve the pack header");
    };
    let expanded = state
        .expanded_pack_name
        .as_ref()
        .expect("sort should open its first pack");
    assert!(Arc::ptr_eq(cached_key, expanded));
    assert!(Arc::ptr_eq(cached_name, visible_name));
    assert!(Arc::ptr_eq(cached_key, visible_key));
}

#[test]
fn visible_wheel_refill_reuses_capacity() {
    let mut all_entries = test_entries();
    let shared_banner: Arc<Path> = Arc::from(PathBuf::from("Pack A/banner.png"));
    let super::MusicWheelEntry::PackHeader { banner_path, .. } = &mut all_entries[0] else {
        panic!("fixture should start with a pack header");
    };
    *banner_path = Some(Arc::clone(&shared_banner));
    let mut visible = Vec::with_capacity(all_entries.len());
    let mut sections = super::WheelSectionIndex::default();
    sections.sync(&all_entries.into());
    let storage = visible.as_ptr();
    let capacity = visible.capacity();
    super::fill_displayed_entries(
        &mut visible,
        &sections,
        None,
        Some("Pack A"),
        SelectMusicWheelStyle::Itg,
        false,
    );
    assert_eq!(visible.as_ptr(), storage);
    assert_eq!(visible.capacity(), capacity);

    super::fill_displayed_entries(
        &mut visible,
        &sections,
        None,
        Some("Pack B"),
        SelectMusicWheelStyle::Itg,
        false,
    );
    assert_eq!(visible.as_ptr(), storage);
    assert_eq!(visible.capacity(), capacity);
    let super::MusicWheelEntry::PackHeader {
        banner_path: Some(visible_banner),
        ..
    } = &visible[0]
    else {
        panic!("visible header should preserve its banner");
    };
    assert!(Arc::ptr_eq(&shared_banner, visible_banner));
}

#[test]
fn visible_wheel_index_preserves_random_rows_and_refreshes_for_replacement() {
    use super::{MusicWheelEntry, WheelRandomAction};

    let mut source = test_entries();
    source.insert(2, MusicWheelEntry::Random(WheelRandomAction::Portal));
    let source: Arc<[_]> = source.into();
    let mut sections = super::WheelSectionIndex::default();
    let mut visible = Vec::new();
    sections.sync(&source);
    super::fill_displayed_entries(
        &mut visible,
        &sections,
        None,
        Some("Pack A"),
        SelectMusicWheelStyle::Itg,
        false,
    );
    assert_eq!(song_titles(&visible), ["Song A1", "Song A2"]);
    assert!(matches!(
        visible[2],
        MusicWheelEntry::Random(WheelRandomAction::Portal)
    ));

    let replacement: Arc<[_]> = (0..source.len())
        .map(|_| MusicWheelEntry::Song(test_song("Ungrouped")))
        .collect();
    sections.sync(&replacement);
    super::fill_displayed_entries(
        &mut visible,
        &sections,
        None,
        None,
        SelectMusicWheelStyle::Itg,
        false,
    );
    assert_eq!(visible.len(), replacement.len());
    assert!(visible.iter().all(|entry| matches!(entry, MusicWheelEntry::Song(_))));
}

#[test]
fn series_sort_nests_packs_from_pack_metadata() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let entries = super::build_series_grouped_entries(&test_entries(), &packs);

    assert!(matches!(
        entries[0],
        super::MusicWheelEntry::PackHeader {
            ref name,
            song_count: 3,
            pack_key: None,
            parent_series: Some(ref parent),
            ..
        } if name.as_ref() == "ITG Series" && parent.as_ref() == "ITG Series"
    ));
    assert!(matches!(
        entries[1],
        super::MusicWheelEntry::PackHeader {
            ref name,
            pack_key: Some(_),
            parent_series: Some(ref parent),
            ..
        } if name.as_ref() == "Pack A" && parent.as_ref() == "ITG Series"
    ));
    assert!(matches!(
        entries[4],
        super::MusicWheelEntry::PackHeader {
            ref name,
            pack_key: Some(_),
            parent_series: Some(ref parent),
            ..
        } if name.as_ref() == "Pack B" && parent.as_ref() == "ITG Series"
    ));
}

#[test]
fn series_sort_can_use_filesystem_folder_source() {
    let mut packs = [test_pack("Pack A", "Metadata A"), test_pack("Pack B", "")];
    packs[0].folder_series = "Folder Series".to_string();
    packs[1].folder_series = "Folder Series".to_string();

    let entries = super::build_series_grouped_entries_from(
        &test_entries(),
        &packs,
        SelectMusicSeriesSource::Folder,
    );

    assert!(matches!(
        entries.first(),
        Some(super::MusicWheelEntry::PackHeader {
            name,
            song_count: 3,
            pack_key: None,
            ..
        }) if name.as_ref() == "Folder Series"
    ));
    assert!(!entries.iter().any(|entry| {
        matches!(
            entry,
            super::MusicWheelEntry::PackHeader { name, .. }
                if name.as_ref() == "Metadata A"
        )
    }));
}

#[test]
fn filesystem_series_source_does_not_fall_back_to_pack_ini() {
    let packs = [test_pack("Pack A", "Metadata Series")];

    let entries = super::build_series_grouped_entries_from(
        &test_entries(),
        &packs,
        SelectMusicSeriesSource::Folder,
    );

    assert!(matches!(
        entries.first(),
        Some(super::MusicWheelEntry::PackHeader {
            name,
            pack_key: Some(_),
            parent_series: None,
            ..
        }) if name.as_ref() == "Pack A"
    ));
    assert!(!entries.iter().any(|entry| {
        matches!(
            entry,
            super::MusicWheelEntry::PackHeader { name, .. }
                if name.as_ref() == "Metadata Series"
        )
    }));
}

#[test]
fn series_parent_preserves_child_pack_palette_indices() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let entries = super::build_series_grouped_entries(&test_entries(), &packs);
    assert!(matches!(
        entries.iter().find(|entry| entry.is_series_header()),
        Some(super::MusicWheelEntry::PackHeader { song_count: 3, .. })
    ));
    assert!(matches!(
        entries.iter().find(|entry| {
            matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack A")
        }),
        Some(super::MusicWheelEntry::PackHeader {
            original_index: 0,
            ..
        })
    ));
    assert!(matches!(
        entries.iter().find(|entry| {
            matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B")
        }),
        Some(super::MusicWheelEntry::PackHeader {
            original_index: 1,
            ..
        })
    ));
}

#[test]
fn song_group_colors_follow_itgmania_case_sensitive_group_map_order() {
    let packs = [
        test_pack_with_group(
            "East Coast Stamina 10.5 - Lower Raw Output",
            "A Raw Output",
            "East Coast Stamina",
        ),
        test_pack_with_group(
            "East Coast Stamina 10 - Lower",
            "B Lower",
            "East Coast Stamina",
        ),
        test_pack_with_group("East Coast Stamina 10 - Mid", "C Mid", "East Coast Stamina"),
        test_pack_with_group(
            "East Coast Stamina 6.5 - Upper",
            "D Upper",
            "East Coast Stamina",
        ),
        test_pack_with_group("East Coast Stamina 7", "E Seven", "East Coast Stamina"),
        test_pack_with_group("ECS13 - Lower Marathon", "F ECS13", "East Coast Stamina"),
    ];

    assert_eq!(super::song_group_color_indices(&packs), [3, 1, 2, 4, 5, 0]);
}

#[test]
fn series_sort_nests_single_entry_series() {
    let packs = [test_pack("Pack A", ""), test_pack("Pack B", "ITG Series")];
    let entries = super::build_series_grouped_entries(&test_entries(), &packs);

    assert_eq!(entries.len(), test_entries().len() + 1);
    assert!(matches!(
        entries.iter().find(|entry| entry.is_series_header()),
        Some(super::MusicWheelEntry::PackHeader {
            name,
            song_count: 1,
            pack_key: None,
            parent_series: Some(parent),
            ..
        }) if name.as_ref() == "ITG Series" && parent.as_ref() == "ITG Series"
    ));
    assert!(matches!(
        entries.iter().find(|entry| {
            matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B")
        }),
        Some(super::MusicWheelEntry::PackHeader {
            pack_key: Some(_),
            parent_series: Some(parent),
            ..
        }) if parent.as_ref() == "ITG Series"
    ));
}

#[test]
fn series_sort_keeps_untagged_pack_at_top_level() {
    let packs = [test_pack("Pack A", "ITG Series"), test_pack("Pack B", "")];
    let entries = super::build_series_grouped_entries(&test_entries(), &packs);
    let pack_b = entries.iter().find(|entry| {
        matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B")
    });

    assert!(matches!(
        pack_b,
        Some(super::MusicWheelEntry::PackHeader {
            pack_key: Some(_),
            parent_series: None,
            ..
        })
    ));
}

#[test]
fn series_display_opens_parent_then_pack() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let entries = super::build_series_grouped_entries(&test_entries(), &packs);

    let collapsed =
        build_displayed_entries(&entries, None, None, SelectMusicWheelStyle::Itg, false);
    assert_eq!(collapsed.len(), 1);
    assert!(collapsed[0].is_series_header());

    let series_open = build_displayed_entries(
        &entries,
        Some("ITG Series"),
        None,
        SelectMusicWheelStyle::Itg,
        false,
    );
    assert_eq!(series_open.len(), 3);

    let pack_open = build_displayed_entries(
        &entries,
        Some("ITG Series"),
        Some("Pack A"),
        SelectMusicWheelStyle::Iidx,
        false,
    );
    assert_eq!(pack_open.len(), 4);
    assert!(pack_open[0].is_series_header());
    assert!(matches!(
        pack_open[1],
        super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
    ));
    assert!(matches!(pack_open[2], super::MusicWheelEntry::Song(_)));
    assert!(matches!(pack_open[3], super::MusicWheelEntry::Song(_)));
}

#[test]
fn iidx_confirm_child_keeps_parent_series_above_open_pack() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let mut state = init_placeholder();
    state.policy.interaction.wheel_style = SelectMusicWheelStyle::Iidx;
    state.policy.interaction.hide_inactive_series = true;
    state.all_entries = super::build_series_grouped_entries(&test_entries(), &packs).into();
    super::rebuild_displayed_entries(&mut state);

    assert_eq!(state.entries.len(), 1);
    assert!(state.entries[0].is_series_header());
    handle_confirm(&mut state);

    state.selected_index = state
        .entries
        .iter()
        .position(|entry| entry.pack_key() == Some("Pack A"))
        .expect("open series should list its child pack");
    handle_confirm(&mut state);

    assert_eq!(state.expanded_series_name.as_deref(), Some("ITG Series"));
    assert_eq!(state.expanded_pack_name.as_deref(), Some("Pack A"));
    assert_eq!(state.entries.len(), 4);
    assert!(state.entries[0].is_series_header());
    assert_eq!(state.entries[1].pack_key(), Some("Pack A"));
    assert!(matches!(state.entries[2], super::MusicWheelEntry::Song(_)));
    assert!(matches!(state.entries[3], super::MusicWheelEntry::Song(_)));
}

#[test]
fn confirm_child_matching_series_name_keeps_child_selected() {
    let packs = [test_pack("Pack A", "Pack A"), test_pack("Pack B", "Pack A")];
    let mut state = init_placeholder();
    state.policy.interaction.wheel_style = SelectMusicWheelStyle::Iidx;
    state.policy.interaction.hide_inactive_series = true;
    state.all_entries = super::build_series_grouped_entries(&test_entries(), &packs).into();
    super::rebuild_displayed_entries(&mut state);

    handle_confirm(&mut state);
    state.selected_index = state
        .entries
        .iter()
        .position(|entry| entry.pack_key() == Some("Pack A"))
        .expect("open series should list its same-name child pack");
    handle_confirm(&mut state);

    assert_eq!(state.expanded_series_name.as_deref(), Some("Pack A"));
    assert_eq!(state.expanded_pack_name.as_deref(), Some("Pack A"));
    assert_eq!(
        state.entries[state.selected_index].pack_key(),
        Some("Pack A")
    );
}

#[test]
fn hide_inactive_series_focuses_open_series() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let mut entries = super::build_series_grouped_entries(&test_entries(), &packs);
    entries.push(header("Loose Pack", 2, 1, Some("Loose Pack")));
    entries.push(super::MusicWheelEntry::Song(test_song("Loose Song")));

    for wheel_style in [SelectMusicWheelStyle::Itg, SelectMusicWheelStyle::Iidx] {
        let shown =
            build_displayed_entries(&entries, Some("ITG Series"), None, wheel_style, true);

        assert_eq!(shown.len(), 3);
        assert!(shown[0].is_series_header());
        assert!(shown.iter().all(|entry| {
            !matches!(
                entry,
                super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Loose Pack"
            )
        }));
    }
}

#[test]
fn series_back_navigation_closes_one_level() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let mut state = init_placeholder();
    state.all_entries = super::build_series_grouped_entries(&test_entries(), &packs).into();
    state.expanded_series_name = Some(Arc::from("ITG Series"));
    state.expanded_pack_name = Some(Arc::from("Pack A"));
    super::rebuild_displayed_entries(&mut state);

    super::close_open_section_one_level(&mut state);
    assert_eq!(state.expanded_series_name.as_deref(), Some("ITG Series"));
    assert_eq!(state.expanded_pack_name, None);
    assert!(matches!(
        state.entries.get(state.selected_index),
        Some(super::MusicWheelEntry::PackHeader { name, .. }) if name.as_ref() == "Pack A"
    ));

    super::close_open_section_one_level(&mut state);
    assert_eq!(state.expanded_series_name, None);
    assert!(state.entries[state.selected_index].is_series_header());
}

#[test]
fn iidx_wheel_style_only_shows_active_pack_and_header() {
    let entries = build_displayed_entries(
        &test_entries(),
        None,
        Some("Pack A"),
        SelectMusicWheelStyle::Iidx,
        false,
    );

    assert_eq!(entries.len(), 3);
    assert!(matches!(
        entries[0],
        super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
    ));
    assert!(entries.iter().all(|entry| {
        !matches!(
            entry,
            super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B"
        )
    }));
}

#[test]
fn duplicate_pack_display_titles_open_by_group_key() {
    let upper_song = super::test_folder_stats_song(0);
    let lower_song = super::test_folder_stats_song(1);
    let mut upper =
        test_pack_with_group("Stamina RPG 9 - PerfectTaste", "Stamina RPG 9", "SRPG");
    upper.songs.push(upper_song.clone());
    let mut lower = test_pack_with_group("Stamina RPG 9 - Unlocks", "Stamina RPG 9", "SRPG");
    lower.songs.push(lower_song.clone());
    let mut init_view = super::SelectMusicInitView {
        song_packs: vec![upper, lower],
        ..Default::default()
    };
    init_view.policy.interaction.initial_sort = SelectMusicSort::Series;
    init_view.policy.interaction.wheel_style = SelectMusicWheelStyle::Iidx;
    init_view.policy.interaction.hide_inactive_series = true;
    let mut state = super::init(init_view);
    state.expanded_pack_name = None;
    super::rebuild_displayed_entries(&mut state);

    let lower_header = state
        .entries
        .iter()
        .position(|entry| entry.pack_key() == Some("Stamina RPG 9 - Unlocks"))
        .expect("lower duplicate-title pack should be visible");
    state.selected_index = lower_header;
    handle_confirm(&mut state);

    assert_eq!(
        state.expanded_pack_name.as_deref(),
        Some("Stamina RPG 9 - Unlocks")
    );
    assert_eq!(
        state.entries[state.selected_index].pack_key(),
        Some("Stamina RPG 9 - Unlocks")
    );
    assert!(state.entries.iter().any(
        |entry| matches!(entry, super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, &lower_song))
    ));
    assert!(!state.entries.iter().any(
        |entry| matches!(entry, super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, &upper_song))
    ));
}

#[test]
fn iidx_pack_focus_hides_series_above_loose_pack() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let mut entries = super::build_series_grouped_entries(&test_entries(), &packs);
    entries.push(header(
        "ITGAlex's Compilation",
        2,
        1,
        Some("ITGAlex's Compilation"),
    ));
    entries.push(super::MusicWheelEntry::Song(test_song("ITGAlex Song")));

    for hide_inactive_series in [false, true] {
        let iidx_shown = build_displayed_entries(
            &entries,
            None,
            Some("ITGAlex's Compilation"),
            SelectMusicWheelStyle::Iidx,
            hide_inactive_series,
        );
        assert_eq!(iidx_shown.len(), 2);
        assert!(
            !iidx_shown
                .iter()
                .any(super::MusicWheelEntry::is_series_header)
        );
        assert!(matches!(
            iidx_shown[0],
            super::MusicWheelEntry::PackHeader { ref name, .. }
                if name.as_ref() == "ITGAlex's Compilation"
        ));

        let itg_shown = build_displayed_entries(
            &entries,
            None,
            Some("ITGAlex's Compilation"),
            SelectMusicWheelStyle::Itg,
            hide_inactive_series,
        );
        assert_eq!(itg_shown.len(), 3);
        assert!(
            itg_shown
                .iter()
                .any(super::MusicWheelEntry::is_series_header)
        );
    }
}

#[test]
fn itg_series_open_keeps_loose_pack_when_option_off() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let mut entries = super::build_series_grouped_entries(&test_entries(), &packs);
    entries.push(header("Loose Pack", 2, 1, Some("Loose Pack")));
    entries.push(super::MusicWheelEntry::Song(test_song("Loose Song")));

    let shown = build_displayed_entries(
        &entries,
        Some("ITG Series"),
        None,
        SelectMusicWheelStyle::Itg,
        false,
    );

    assert_eq!(shown.len(), 4);
    assert!(shown.iter().any(|entry| {
        matches!(
            entry,
            super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Loose Pack"
        )
    }));
    assert!(song_titles(&shown).is_empty());
}

#[test]
fn itg_loose_pack_open_clears_parent_series() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let mut state = init_placeholder();
    state.policy.interaction.wheel_style = SelectMusicWheelStyle::Itg;
    state.policy.interaction.hide_inactive_series = false;
    let mut all_entries = super::build_series_grouped_entries(&test_entries(), &packs);
    all_entries.push(header("Loose Pack", 2, 1, Some("Loose Pack")));
    all_entries.push(super::MusicWheelEntry::Song(test_song("Loose Song")));
    state.all_entries = all_entries.into();
    state.expanded_series_name = Some(Arc::from("ITG Series"));
    super::rebuild_displayed_entries(&mut state);
    state.selected_index = state
        .entries
        .iter()
        .position(|entry| entry.section_key() == Some("Loose Pack"))
        .expect("loose pack should remain visible beside an open Series");

    handle_confirm(&mut state);

    assert_eq!(state.expanded_series_name, None);
    assert_eq!(state.expanded_pack_name.as_deref(), Some("Loose Pack"));
    assert!(
        state
            .entries
            .iter()
            .any(super::MusicWheelEntry::is_series_header)
    );
    assert!(state.entries.iter().all(|entry| {
        !matches!(
            entry,
            super::MusicWheelEntry::PackHeader {
                pack_key: Some(_),
                parent_series: Some(_),
                ..
            }
        )
    }));
    assert_eq!(song_titles(&state.entries), ["Loose Song"]);
}

#[test]
fn itg_pack_focus_stops_hiding_inactive_top_level_entries() {
    let grouped_entries = vec![
        header("Pack A", 0, 1, Some("Pack A")),
        super::MusicWheelEntry::Song(test_song("Song A")),
        header("Pack B", 1, 1, Some("Pack B")),
        super::MusicWheelEntry::Song(test_song("Song B")),
        header("Pack C", 2, 1, Some("Pack C")),
        super::MusicWheelEntry::Song(test_song("Song C")),
        header("Pack D", 3, 1, Some("Pack D")),
        super::MusicWheelEntry::Song(test_song("Song D")),
        header("Loose Pack", 4, 1, Some("Loose Pack")),
        super::MusicWheelEntry::Song(test_song("Loose Song")),
    ];
    let packs = [
        test_pack("Pack A", "Series A"),
        test_pack("Pack B", "Series A"),
        test_pack("Pack C", "Series B"),
        test_pack("Pack D", "Series B"),
        test_pack("Loose Pack", ""),
    ];
    let entries = super::build_series_grouped_entries(&grouped_entries, &packs);

    let shown = build_displayed_entries(
        &entries,
        Some("Series A"),
        Some("Pack A"),
        SelectMusicWheelStyle::Itg,
        true,
    );
    let headers: Vec<_> = shown
        .iter()
        .filter_map(|entry| match entry {
            super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
            super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
        })
        .collect();

    assert!(headers.contains(&"Series A"));
    assert!(headers.contains(&"Series B"));
    assert!(headers.contains(&"Loose Pack"));
    assert!(headers.contains(&"Pack A"));
    assert!(headers.contains(&"Pack B"));
    assert!(!headers.contains(&"Pack C"));
    assert!(!headers.contains(&"Pack D"));
    assert_eq!(song_titles(&shown), ["Song A"]);
}

#[test]
fn iidx_pack_focus_keeps_only_active_parent_when_option_off() {
    let grouped_entries = vec![
        header("Pack A", 0, 1, Some("Pack A")),
        super::MusicWheelEntry::Song(test_song("Song A")),
        header("Pack B", 1, 1, Some("Pack B")),
        super::MusicWheelEntry::Song(test_song("Song B")),
        header("Pack C", 2, 1, Some("Pack C")),
        super::MusicWheelEntry::Song(test_song("Song C")),
        header("Pack D", 3, 1, Some("Pack D")),
        super::MusicWheelEntry::Song(test_song("Song D")),
    ];
    let packs = [
        test_pack("Pack A", "Series A"),
        test_pack("Pack B", "Series A"),
        test_pack("Pack C", "Series B"),
        test_pack("Pack D", "Series B"),
    ];
    let entries = super::build_series_grouped_entries(&grouped_entries, &packs);

    let shown = build_displayed_entries(
        &entries,
        Some("Series A"),
        Some("Pack A"),
        SelectMusicWheelStyle::Iidx,
        false,
    );
    let headers: Vec<_> = shown
        .iter()
        .filter_map(|entry| match entry {
            super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
            super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
        })
        .collect();

    assert_eq!(headers, ["Series A", "Pack A"]);
    assert_eq!(song_titles(&shown), ["Song A"]);
}

#[test]
fn hide_inactive_series_keeps_active_parent_series() {
    let packs = [
        test_pack("Pack A", "ITG Series"),
        test_pack("Pack B", "ITG Series"),
    ];
    let entries = super::build_series_grouped_entries(&test_entries(), &packs);

    let shown = build_displayed_entries(
        &entries,
        Some("ITG Series"),
        Some("Pack A"),
        SelectMusicWheelStyle::Iidx,
        true,
    );

    assert_eq!(shown.len(), 4);
    assert!(shown[0].is_series_header());
    assert!(matches!(
        shown[1],
        super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
    ));
    assert!(matches!(shown[2], super::MusicWheelEntry::Song(_)));
    assert!(matches!(shown[3], super::MusicWheelEntry::Song(_)));
}

#[test]
fn fallback_selection_uses_first_song_not_pack_header() {
    let entries = build_displayed_entries(
        &test_entries(),
        None,
        Some("Pack A"),
        SelectMusicWheelStyle::Iidx,
        false,
    );

    assert_eq!(first_song_entry_index(&entries), Some(1));
    assert!(matches!(entries[1], super::MusicWheelEntry::Song(_)));
}

#[test]
fn steps_index_for_side_uses_primary_slot_for_single_p2() {
    assert_eq!(
        steps_index_for_side(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P2,
            3,
            5
        ),
        3
    );
}

#[test]
fn steps_index_for_side_uses_p2_slot_for_versus_p2() {
    assert_eq!(
        steps_index_for_side(
            profile_data::PlayStyle::Versus,
            profile_data::PlayerSide::P2,
            3,
            5
        ),
        5
    );
}

#[test]
fn set_steps_index_for_side_updates_primary_slot_for_single_p2() {
    let mut state = init_placeholder();
    state.selected_steps_index = 1;
    state.preferred_difficulty_index = 1;
    state.p2_selected_steps_index = 3;
    state.p2_preferred_difficulty_index = 3;

    super::set_steps_index_for_side(
        &mut state,
        profile_data::PlayStyle::Single,
        profile_data::PlayerSide::P2,
        4,
    );

    assert_eq!(state.selected_steps_index, 4);
    assert_eq!(state.preferred_difficulty_index, 4);
    assert_eq!(state.p2_selected_steps_index, 3);
    assert_eq!(state.p2_preferred_difficulty_index, 3);
}

#[test]
fn set_steps_index_for_side_updates_p2_slot_for_versus_p2() {
    let mut state = init_placeholder();
    state.selected_steps_index = 1;
    state.preferred_difficulty_index = 1;
    state.p2_selected_steps_index = 3;
    state.p2_preferred_difficulty_index = 3;

    super::set_steps_index_for_side(
        &mut state,
        profile_data::PlayStyle::Versus,
        profile_data::PlayerSide::P2,
        4,
    );

    assert_eq!(state.selected_steps_index, 1);
    assert_eq!(state.preferred_difficulty_index, 1);
    assert_eq!(state.p2_selected_steps_index, 4);
    assert_eq!(state.p2_preferred_difficulty_index, 4);
}

fn requests_view(
    status: deadsync_online::requestline::Status,
    ids: &[(&str, &str, &str)],
    generation: u64,
) -> crate::views::SelectMusicRequestlineView {
    let entries = ids
        .iter()
        .map(|(id, song_id, title)| deadsync_online::requestline::QueueEntry {
            id: (*id).to_owned(),
            song_id: (*song_id).to_owned(),
            title: (*title).to_owned(),
            name: "Viewer".to_owned(),
            chart: None,
        })
        .collect();
    crate::views::SelectMusicRequestlineView {
        enabled: true,
        side: profile_data::PlayerSide::P1,
        visual: deadsync_config::requestline::RequestlineVisual::Notes,
        status,
        queue: Some(Arc::new(deadsync_online::requestline::QueueSnapshot {
            generation,
            entries,
        })),
        new_requests: false,
    }
}

fn linked(open: bool) -> deadsync_online::requestline::Status {
    deadsync_online::requestline::Status::Linked {
        page: "Page".to_owned(),
        requests_open: open,
    }
}

fn requests_state() -> super::State {
    let mut state = init_placeholder();
    state.group_entries = vec![
        header("Pack A", 0, 2, Some("Pack A")),
        super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A1", "Alpha")),
        super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A2", "Beta")),
        header("Pack B", 1, 1, Some("Pack B")),
        super::MusicWheelEntry::Song(test_song_in_pack("Pack B", "Song B1", "Gamma")),
    ]
    .into();
    state.all_entries = Arc::clone(&state.group_entries);
    state.sort_mode = WheelSortMode::Group;
    state
}

fn wheel_titles(entries: &[super::MusicWheelEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match entry {
            super::MusicWheelEntry::Song(song) => song.title.clone(),
            super::MusicWheelEntry::PackHeader { name, song_count, .. } => {
                format!("[{name} {song_count}]")
            }
            super::MusicWheelEntry::Random(_) => "[random]".to_owned(),
        })
        .collect()
}

fn requestline_labels(state: &super::State) -> Vec<(String, String)> {
    super::requests::menu_items(state)
        .unwrap_or_default()
        .into_iter()
        .map(|item| (item.top_label.as_str().to_owned(), item.bottom_label.as_str().to_owned()))
        .collect()
}

#[test]
fn requests_view_keeps_queue_order_and_skips_songs_not_in_the_library() {
    let mut state = requests_state();
    super::requests::apply_view(
        &mut state,
        requests_view(
            linked(true),
            &[
                ("r1", "Pack B/Song B1", "Gamma"),
                ("r2", "Pack C/Gone", "Gone"),
                ("r3", "pack a/song a2", "Beta"),
            ],
            1,
        ),
    );
    assert_eq!(
        wheel_titles(&state.requests.entries),
        ["[Requests 2]", "Gamma", "Beta"]
    );
    let labels = requestline_labels(&state);
    assert_eq!(labels.len(), 2);
    assert!(labels[0].0.contains('3'), "the whole queue counts: {labels:?}");
    assert!(labels[0].1.contains("Gamma") && labels[0].1.contains("Viewer"), "{labels:?}");
}

#[test]
fn play_next_shows_the_requests_on_the_first_playable_one() {
    let mut state = requests_state();
    super::requests::apply_view(
        &mut state,
        requests_view(
            linked(true),
            &[("r1", "Pack Z/Missing", "Missing"), ("r2", "Pack A/Song A2", "Beta")],
            1,
        ),
    );
    assert!(super::requests::play_next(&mut state));
    assert!(super::requests::showing(&state));
    assert_eq!(
        super::selected_song_arc(&state).map(|song| song.title.clone()).as_deref(),
        Some("Beta")
    );
}

#[test]
fn play_next_selects_the_requested_chart() {
    let mut state = requests_state();
    let mut song = (*super::test_folder_stats_song(7)).clone();
    song.simfile_path = PathBuf::from("/songs/Pack C/Charted/song.ssc");
    let song = Arc::new(song);
    let mut group = state.group_entries.to_vec();
    group.push(header("Pack C", 2, 1, Some("Pack C")));
    group.push(super::MusicWheelEntry::Song(Arc::clone(&song)));
    state.group_entries = group.into();
    state.all_entries = Arc::clone(&state.group_entries);
    state.preferred_difficulty_index = 4;
    state.selected_steps_index = 4;

    let mut view = requests_view(linked(true), &[("r1", "Pack C/Charted", "Charted")], 1);
    let queue = view.queue.as_mut().map(Arc::make_mut).unwrap();
    queue.entries[0].chart = Some(deadsync_online::requestline::RequestedChart {
        hash: "test-0007-3".to_owned(),
    });
    super::requests::apply_view(&mut state, view);
    assert!(super::requests::play_next(&mut state));
    assert_eq!(state.selected_steps_index, 3, "the requested hard chart");
}

#[test]
fn requests_view_follows_the_queue_and_falls_back_when_it_empties() {
    let mut state = requests_state();
    let two = [("r1", "Pack A/Song A1", "Alpha"), ("r2", "Pack B/Song B1", "Gamma")];
    super::requests::apply_view(&mut state, requests_view(linked(true), &two, 1));
    assert!(super::requests::play_next(&mut state));
    assert_eq!(wheel_titles(&state.all_entries), ["[Requests 2]", "Alpha", "Gamma"]);

    // r1 was played: the wheel drops it in place.
    super::requests::apply_view(&mut state, requests_view(linked(true), &two[1..], 2));
    assert!(super::requests::showing(&state));
    assert_eq!(wheel_titles(&state.all_entries), ["[Requests 1]", "Gamma"]);

    // Nothing left: back to the library on the wheel's usual sort,
    // rather than an empty wheel.
    state.policy.interaction.initial_sort = deadsync_config::theme::SelectMusicSort::Title;
    super::requests::apply_view(&mut state, requests_view(linked(true), &[], 3));
    assert!(!super::requests::showing(&state));
    assert_eq!(state.sort_mode, WheelSortMode::Title);
    assert!(!super::requests::play_next(&mut state), "nothing to play");
}

fn selected_title(state: &super::State) -> Option<String> {
    super::selected_song_arc(state).map(|song| song.title.clone())
}

fn select_title(state: &mut super::State, title: &str) {
    let song = state
        .entries
        .iter()
        .find_map(|entry| match entry {
            super::MusicWheelEntry::Song(song) if song.title == title => Some(Arc::clone(song)),
            _ => None,
        })
        .unwrap();
    super::focus_song_from_search(state, &song);
}

fn menu_actions(state: &super::State) -> Vec<super::select_music_menu::Action> {
    super::requests::menu_items(state)
        .unwrap_or_default()
        .into_iter()
        .map(|item| item.action)
        .filter(|action| *action == super::select_music_menu::Action::CancelRequest)
        .collect()
}

#[test]
fn the_highlighted_request_can_be_cancelled() {
    use super::select_music_menu::Action;
    let mut state = requests_state();
    let (r1, r2, r3) = (
        ("r1", "Pack A/Song A1", "Alpha"),
        ("r2", "Pack B/Song B1", "Gamma"),
        ("r3", "Pack A/Song A2", "Beta"),
    );
    assert!(menu_actions(&state).is_empty(), "nothing highlighted");
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2, r3], 1));
    assert!(menu_actions(&state).is_empty(), "not on the Requests view");
    assert!(super::requests::play_next(&mut state));
    assert_eq!(
        super::requests::menu_items(&state)
            .unwrap()
            .into_iter()
            .map(|item| item.action)
            .collect::<Vec<_>>(),
        [Action::PlayNextRequest, Action::CancelRequest, Action::ToggleRequests],
        "Cancel sits in the Requestline... category"
    );

    // Cancel takes it off; the wheel lands on the one after it.
    assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r1"));
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r2, r3], 2));
    assert_eq!(wheel_titles(&state.all_entries), ["[Requests 2]", "Gamma", "Beta"]);
    assert_eq!(selected_title(&state).as_deref(), Some("Gamma"));

    // Cancelling the last in line lands on the one before it.
    select_title(&mut state, "Beta");
    assert_eq!(menu_actions(&state), [Action::CancelRequest]);
    assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r3"));
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r2], 3));
    assert_eq!(selected_title(&state).as_deref(), Some("Gamma"));

    // Cancelling the last one leaves the Requests view.
    assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r2"));
    super::requests::apply_view(&mut state, requests_view(linked(true), &[], 4));
    assert!(!super::requests::showing(&state));

    // Not connected: nothing to offer.
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1], 6));
    assert!(super::requests::play_next(&mut state));
    super::requests::apply_view(
        &mut state,
        requests_view(deadsync_online::requestline::Status::Unreachable, &[r1], 6),
    );
    assert!(menu_actions(&state).is_empty());
}

#[test]
fn requestline_menu_follows_the_connection() {
    let mut state = requests_state();
    assert!(super::requests::menu_items(&state).is_none(), "no view yet");

    let mut off = requests_view(linked(true), &[], 1);
    off.enabled = false;
    super::requests::apply_view(&mut state, off);
    assert!(super::requests::menu_items(&state).is_none(), "turned off");

    super::requests::apply_view(
        &mut state,
        requests_view(deadsync_online::requestline::Status::Unreachable, &[], 2),
    );
    let items = super::requests::menu_items(&state).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].action, super::select_music_menu::Action::RequestlineStatus);
    assert_eq!(super::requests::toggled_open(&state), None);

    super::requests::apply_view(&mut state, requests_view(linked(false), &[], 3));
    assert_eq!(super::requests::toggled_open(&state), Some(true));
    let items = super::requests::menu_items(&state).unwrap();
    assert_eq!(
        items.iter().map(|item| item.action.clone()).collect::<Vec<_>>(),
        [
            super::select_music_menu::Action::PlayNextRequest,
            super::select_music_menu::Action::ToggleRequests,
        ]
    );
}

#[test]
fn the_request_chip_shows_while_requests_are_open_and_marks_new_requests() {
    let mut state = requests_state();
    let (r1, r2) = (("r1", "Pack A/Song A1", "Alpha"), ("r2", "Pack B/Song B1", "Gamma"));
    state.session_elapsed = 10.0;

    let unreachable = deadsync_online::requestline::Status::Unreachable;
    super::requests::apply_view(&mut state, requests_view(unreachable, &[r1], 1));
    assert!(super::requests::chip(&state).is_none(), "not linked");

    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1], 1));
    let chip = super::requests::chip(&state).unwrap();
    assert_eq!(chip.count, 1);
    assert_eq!(chip.since_new, None, "a queue already waiting is not new");

    // A request played or cancelled: no morph.
    super::requests::apply_view(&mut state, requests_view(linked(true), &[], 2));
    let chip = super::requests::chip(&state).unwrap();
    assert_eq!(chip.count, 0);
    assert_eq!(chip.since_new, None);

    // Requests closed: no chip at all.
    super::requests::apply_view(&mut state, requests_view(linked(false), &[], 2));
    assert!(super::requests::chip(&state).is_none());

    // A new one: the morph starts.
    let mut fresh = requests_view(linked(true), &[r2], 3);
    fresh.new_requests = true;
    super::requests::apply_view(&mut state, fresh);
    assert_eq!(super::requests::chip(&state).unwrap().since_new, Some(0.0));
    state.session_elapsed = 12.0;

    // The same view again, as on a config change, keeps the morph's clock.
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r2], 3));
    assert_eq!(super::requests::chip(&state).unwrap().since_new, Some(2.0));

    let mut on_p2 = requests_view(linked(true), &[r2], 3);
    on_p2.side = profile_data::PlayerSide::P2;
    super::requests::apply_view(&mut state, on_p2);
    assert_eq!(super::requests::chip(&state).unwrap().side, profile_data::PlayerSide::P2);
}

#[test]
fn a_rebuilt_screen_keeps_the_requests_without_replaying_the_morph() {
    let mut state = requests_state();
    let r1 = ("r1", "Pack A/Song A1", "Alpha");
    state.session_elapsed = 30.0;
    let mut fresh = requests_view(linked(true), &[r1], 1);
    fresh.new_requests = true;
    super::requests::apply_view(&mut state, fresh);
    assert!(super::requests::play_next(&mut state));

    // A library reload builds a new screen from the old one.
    let mut rebuilt = requests_state();
    rebuilt.session_elapsed = 40.0;
    super::requests::carry_over(&mut state, &mut rebuilt);
    assert_eq!(wheel_titles(&rebuilt.requests.entries), ["[Requests 1]", "Alpha"]);
    assert_eq!(super::requests::chip(&rebuilt).unwrap().since_new, Some(10.0));

    // Entering Select Music again: the shell sends the queue it already
    // sent, with nothing new in it.
    let mut entered = requests_state();
    entered.session_elapsed = 50.0;
    super::requests::apply_view(&mut entered, requests_view(linked(true), &[r1], 1));
    assert_eq!(super::requests::chip(&entered).unwrap().since_new, None);
}

#[test]
fn two_requests_for_one_song_stay_apart() {
    use super::select_music_menu::Action;
    let mut state = requests_state();
    let (r1, r2, r3) = (
        ("r1", "Pack A/Song A1", "Alpha"),
        ("r2", "Pack B/Song B1", "Gamma"),
        ("r3", "Pack A/Song A1", "Alpha"),
    );
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2, r3], 1));
    assert!(super::requests::play_next(&mut state));
    assert_eq!(
        wheel_titles(&state.entries),
        ["[Requests 3]", "Alpha", "Gamma", "Alpha"]
    );

    // The second copy, not the first.
    state.selected_index = 3;
    assert_eq!(menu_actions(&state), [Action::CancelRequest]);
    assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r3"));
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2], 2));
    assert_eq!(selected_title(&state).as_deref(), Some("Gamma"));

    // A request ahead of a copy is played: the wheel stays on that copy.
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2, r3], 3));
    state.selected_index = 3;
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r2, r3], 4));
    assert_eq!(wheel_titles(&state.entries), ["[Requests 2]", "Gamma", "Alpha"]);
    assert_eq!(state.selected_index, 2);
    assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r3"));
}

#[test]
fn requests_view_keeps_the_wheel_when_the_playable_songs_are_unchanged() {
    let mut state = requests_state();
    let (r1, r2) = (("r1", "Pack Z/Missing", "Missing"), ("r2", "Pack A/Song A2", "Beta"));
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2], 1));
    assert!(super::requests::play_next(&mut state));
    let entries = Arc::clone(&state.all_entries);

    // Only a request this library can't play left.
    super::requests::apply_view(&mut state, requests_view(linked(true), &[r2], 2));
    assert!(Arc::ptr_eq(&entries, &state.all_entries), "the wheel was not rebuilt");
    assert_eq!(
        super::requests::cancel_highlighted(&mut state).as_deref(),
        Some("r2"),
        "the queue position followed"
    );
}

#[test]
fn play_next_picks_the_chart_for_the_requests_profile_side() {
    let mut state = requests_state();
    let mut song = (*super::test_folder_stats_song(7)).clone();
    song.simfile_path = PathBuf::from("/songs/Pack C/Charted/song.ssc");
    let song = Arc::new(song);
    let mut group = state.group_entries.to_vec();
    group.push(header("Pack C", 2, 1, Some("Pack C")));
    group.push(super::MusicWheelEntry::Song(Arc::clone(&song)));
    state.group_entries = group.into();
    state.all_entries = Arc::clone(&state.group_entries);
    state.session.play_style = profile_data::PlayStyle::Versus;
    state.session.player_side = profile_data::PlayerSide::P1;
    state.selected_steps_index = 1;
    state.p2_selected_steps_index = 1;

    let mut view = requests_view(linked(true), &[("r1", "Pack C/Charted", "Charted")], 1);
    view.side = profile_data::PlayerSide::P2;
    let queue = view.queue.as_mut().map(Arc::make_mut).unwrap();
    queue.entries[0].chart = Some(deadsync_online::requestline::RequestedChart {
        hash: "test-0007-3".to_owned(),
    });
    super::requests::apply_view(&mut state, view);
    assert!(super::requests::play_next(&mut state));
    assert_eq!(state.p2_selected_steps_index, 3, "the requests profile's side");
    assert_eq!(state.p2_preferred_difficulty_index, 3);
    assert_eq!(state.selected_steps_index, 1, "the other player keeps theirs");
}

#[test]
fn playlist_parser_supports_sections_and_pack_wildcards() {
    let entries = test_playlist_entries();
    let lookup = build_playlist_song_lookup(&entries, &[PathBuf::from("Songs")]);
    let playlist_entries = build_playlist_entries_from_text(
        "---Warmup\nPack A/*\n---Finale\nPack B/Song B1\n",
        "Night Shift",
        &lookup,
    );

    assert!(matches!(
        playlist_entries[0],
        super::MusicWheelEntry::PackHeader { ref name, song_count: 2, .. } if name.as_ref() == "Warmup"
    ));
    assert!(matches!(
        playlist_entries[1],
        super::MusicWheelEntry::Song(ref song) if song.title == "Alpha"
    ));
    assert!(matches!(
        playlist_entries[2],
        super::MusicWheelEntry::Song(ref song) if song.title == "Beta"
    ));
    assert!(matches!(
        playlist_entries[3],
        super::MusicWheelEntry::PackHeader { ref name, song_count: 1, .. } if name.as_ref() == "Finale"
    ));
    assert!(matches!(
        playlist_entries[4],
        super::MusicWheelEntry::Song(ref song) if song.title == "Gamma"
    ));
}

#[test]
fn playlist_parser_uses_playlist_name_when_no_header_exists() {
    let entries = test_playlist_entries();
    let lookup = build_playlist_song_lookup(&entries, &[PathBuf::from("Songs")]);
    let playlist_entries = build_playlist_entries_from_text(
        "Pack A/Song A2\nPack B/Song B1\n",
        "Night Shift",
        &lookup,
    );

    assert!(matches!(
        playlist_entries[0],
        super::MusicWheelEntry::PackHeader { ref name, song_count: 2, .. } if name.as_ref() == "Night Shift"
    ));
    assert!(matches!(
        playlist_entries[1],
        super::MusicWheelEntry::Song(ref song) if song.title == "Beta"
    ));
    assert!(matches!(
        playlist_entries[2],
        super::MusicWheelEntry::Song(ref song) if song.title == "Gamma"
    ));
}


mod select_heart_rate_tests {
    use super::super::push_heart_rates;
    use crate::screens::components::shared::heart_rate::{HeartRatePlayerView, HeartRateView};
    use deadlib_present::actors::Actor;
    use deadlib_present::space::{
        Metrics, screen_center_x, set_current_metrics, set_current_window_px,
    };
    use deadsync_profile::PlayerSide;

    const CONNECTED: HeartRatePlayerView = HeartRatePlayerView {
        configured: true,
        connected: true,
        bpm: Some(108),
        max_heart_rate: 190,
    };

    #[test]
    fn connected_monitor_renders_left_of_wide_pattern_panel() {
        set_current_metrics(Metrics::centered(768.0, 480.0));
        set_current_window_px(768, 480);
        let mut actors = Vec::new();
        let chart_info_cx = screen_center_x() - 187.0;
        push_heart_rates(
            &mut actors,
            HeartRateView {
                players: [CONNECTED, HeartRatePlayerView::default()],
            },
            1.0,
            PlayerSide::P1,
            false,
            chart_info_cx,
            286.0,
            351.0,
        );

        assert_eq!(actors.len(), 2);
        let Actor::Sprite { offset, .. } = &actors[0] else {
            panic!("heart-rate readout should start with its heart sprite");
        };
        assert!((offset[0] - 16.0).abs() < 0.001);
        assert!(offset[0] < 286.0f32.mul_add(-0.5, chart_info_cx));
    }

    #[test]
    fn monitor_stays_hidden_on_four_three_and_when_disconnected() {
        let mut actors = Vec::new();
        let view = HeartRateView {
            players: [CONNECTED, HeartRatePlayerView::default()],
        };
        set_current_metrics(Metrics::centered(640.0, 480.0));
        set_current_window_px(640, 480);
        push_heart_rates(
            &mut actors,
            view,
            1.0,
            PlayerSide::P1,
            false,
            138.0,
            276.0,
            351.0,
        );
        assert!(actors.is_empty());

        set_current_metrics(Metrics::centered(854.0, 480.0));
        set_current_window_px(854, 480);
        let disconnected = HeartRateView {
            players: [
                HeartRatePlayerView {
                    connected: false,
                    ..CONNECTED
                },
                HeartRatePlayerView::default(),
            ],
        };
        push_heart_rates(
            &mut actors,
            disconnected,
            1.0,
            PlayerSide::P1,
            false,
            240.0,
            286.0,
            351.0,
        );
        assert!(actors.is_empty());
    }
}

pub(super) fn test_folder_stats_song(index: usize) -> Arc<SongData> {
    let mut song = (*test_media_song(index)).clone();
    song.banner_path = None;
    song.background_path = None;
    song.cdtitle_path = None;
    song.charts = STANDARD_DIFFICULTY_NAMES
        .iter()
        .enumerate()
        .map(|(difficulty_index, difficulty)| ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: (*difficulty).to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 9,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: format!("test-{index:04}-{difficulty_index}"),
            stats: deadsync_chart::ArrowStats::default(),
            tech_counts: deadsync_chart::TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: deadsync_chart::StaminaCounts::default(),
            total_streams: 0,
            matrix_rating: 0.0,
            matrix_profile: Box::default(),
            max_nps: 0.0,
            sn_detailed_breakdown: String::new(),
            sn_partial_breakdown: String::new(),
            sn_simple_breakdown: String::new(),
            detailed_breakdown: String::new(),
            partial_breakdown: String::new(),
            simple_breakdown: String::new(),
            total_measures: 0,
            measure_nps_vec: Vec::new(),
            measure_seconds_vec: Vec::new(),
            first_second: 0.0,
            has_note_data: true,
            has_chart_attacks: false,
            possible_grade_points: 0,
            holds_total: 0,
            rolls_total: 0,
            mines_total: 0,
            display_bpm: None,
            min_bpm: 120.0,
            max_bpm: 120.0,
        })
        .collect();
    Arc::new(song)
}

pub(super) fn test_media_song(index: usize) -> Arc<SongData> {
    Arc::new(SongData {
        simfile_path: PathBuf::from(format!("Songs/Test/Song{index}/song.ssc")),
        title: format!("Media test song {index}"),
        subtitle: String::new(),
        translit_title: String::new(),
        translit_subtitle: String::new(),
        artist: "Test".to_string(),
        translit_artist: String::new(),
        genre: String::new(),
        banner_path: Some(PathBuf::from(format!("Songs/Bench/Song{index}/banner.png"))),
        background_path: Some(PathBuf::from(format!(
            "Songs/Bench/Song{index}/background.png"
        ))),
        background_changes: Vec::new(),
        background_layer2_changes: Vec::new(),
        foreground_changes: Vec::new(),
        background_lua_changes: Vec::new(),
        foreground_lua_changes: Vec::new(),
        has_lua: false,
        cdtitle_path: Some(PathBuf::from(format!(
            "Songs/Bench/Song{index}/cdtitle.png"
        ))),
        music_path: None,
        display_bpm: "120".to_string(),
        offset: 0.0,
        sample_start: None,
        sample_length: None,
        min_bpm: 120.0,
        max_bpm: 120.0,
        normalized_bpms: "120".to_string(),
        song_timing: None,
        music_length_seconds: 120.0,
        first_second: 0.0,
        total_length_seconds: 120,
        precise_last_second_seconds: 120.0,
        precise_note_first_second_seconds: None,
        precise_note_last_second_seconds: Some(120.0),
        last_second_hint: 0.0,
        charts: Vec::new(),
    })
}
