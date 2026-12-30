use super::{
    WheelSlotOptions, chart_for_difficulty, itl_fetch_flags, itl_rank_color, pack_header_color,
    pack_header_text_x,
    runtime_slot_requests, song_select_bg_path, srpg_rate_color, visible_song_select_bg_paths,
    visible_song_select_bg_paths_match, wheel_bg_layout, wheel_score_color, wheel_song_meta,
};
use crate::color;
use crate::screens::select_music::MusicWheelEntry;
use crate::views::{MUSIC_WHEEL_SLOT_COUNT, MusicWheelSlotRuntimeRequest};
use deadlib_present::space::{Metrics, set_current_metrics};
use deadsync_chart::{ChartData, STANDARD_DIFFICULTY_NAMES, SongData, SyncPref};
use deadsync_config::theme::{
    SelectMusicItlRankMode, SelectMusicSongSelectBgMode, SelectMusicWheelScoreMode,
    SelectMusicWheelScoreType,
};
use deadsync_profile as profile_data;
use deadsync_simfile::event_intro::is_srpg_event_song;
use std::path::PathBuf;
use std::sync::Arc;

fn song_with_art(banner_path: Option<&str>, background_path: Option<&str>) -> Arc<SongData> {
    Arc::new(SongData {
        simfile_path: PathBuf::from("songs/Test/song.ssc"),
        title: "Song".to_string(),
        subtitle: String::new(),
        translit_title: String::new(),
        translit_subtitle: String::new(),
        artist: String::new(),
        translit_artist: String::new(),
        genre: String::new(),
        banner_path: banner_path.map(PathBuf::from),
        background_path: background_path.map(PathBuf::from),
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

fn chart_with_difficulty(
    chart_type: &str,
    difficulty: &str,
    short_hash: &str,
    has_note_data: bool,
) -> ChartData {
    ChartData {
        radar_numerators: [0.0; 5],
        chart_type: chart_type.to_string(),
        difficulty: difficulty.to_string(),
        description: String::new(),
        chart_name: String::new(),
        meter: 9,
        step_artist: String::new(),
        music_file: String::new(),
        music_path: None,
        short_hash: short_hash.to_string(),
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
        has_note_data,
        has_chart_attacks: false,
        possible_grade_points: 0,
        holds_total: 0,
        rolls_total: 0,
        mines_total: 0,
        display_bpm: None,
        min_bpm: 120.0,
        max_bpm: 120.0,
    }
}

#[test]
fn pack_header_text_clears_series_icons_in_4_3() {
    set_current_metrics(Metrics::centered(640.0, 480.0));
    assert_eq!(pack_header_text_x(false, false), 65.0);
    assert_eq!(pack_header_text_x(true, false), 70.0);
    assert_eq!(pack_header_text_x(false, true), 75.0);

    set_current_metrics(Metrics::centered(854.0, 480.0));
    assert_eq!(pack_header_text_x(false, false), 74.0);
    assert_eq!(pack_header_text_x(true, false), 74.0);
    assert_eq!(pack_header_text_x(false, true), 84.0);
}

#[test]
fn series_header_text_stays_white_without_shifting_pack_colors() {
    let color_indices = [8, 1, 6, 3, 10, 5, 2, 11, 0, 7, 4, 9];
    for index in 0..12 {
        assert_eq!(
            pack_header_color(index, true, true, Some(&color_indices)),
            [1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(
            pack_header_color(index, false, true, Some(&color_indices)),
            color::simply_love_rgba(color_indices[index] as i32)
        );
    }
    assert_eq!(
        pack_header_color(3, false, false, Some(&color_indices)),
        [1.0, 1.0, 1.0, 1.0]
    );
}

#[test]
fn golf_wheel_badges_are_optional_and_reserve_title_and_score_space() {
    use super::{MusicWheelParams, push};
    use crate::views::{MusicWheelRuntimeView, MusicWheelScoreView};
    use deadlib_present::actors::Actor;
    crate::i18n::init_for_tests();
    let mut song = song_with_art(None, None);
    Arc::make_mut(&mut song).has_lua = true;
    let entries = [MusicWheelEntry::Song(song)];
    for width in [640.0, 854.0] {
        set_current_metrics(Metrics::centered(width, 480.0));
        let mut runtime = MusicWheelRuntimeView { joined: [true, true], ..Default::default() };
        let center = &mut runtime.slots[MUSIC_WHEEL_SLOT_COUNT / 2];
        center.has_edit = true;
        center.golf_pars = [Some(2.1), Some(3.0)];
        center.sides[0].percentage = Some(MusicWheelScoreView { hundredths: 9200, score_type: SelectMusicWheelScoreType::Itg, failed: false, itl_points: None });
        for enabled in [false, true] {
            let mut actors = Vec::new();
            push(&mut actors, MusicWheelParams {
                machine_font: Default::default(), entries: &entries, selected_index: 0,
                position_offset_from_selection: 0.0, selection_animation_timer: 0.0, selection_animation_beat: 0.0,
                color_pack_headers: false, pack_color_indices: None, song_box_color: None, song_text_color: None,
                song_text_color_overrides: None, show_pack_sync: false, show_golf_pars: enabled,
                show_music_wheel_grades: false, show_music_wheel_lamps: false, itl_rank_mode: SelectMusicItlRankMode::None,
                show_itl_points: false, song_select_bg_mode: SelectMusicSongSelectBgMode::Off,
                song_select_bg_paths: &[], song_select_bg_texture_keys: &[], expanded_series_name: None,
                expanded_pack_name: None, new_pack_names: None, default_sync_offset: Default::default(), runtime: &runtime,
            });
            let prefix = format!("P1 {}", crate::i18n::tr("Golf", "Par").to_uppercase());
            let badge = actors.iter().find_map(|actor| match actor {
                Actor::Text { content, offset, max_width, .. } if content.as_str().starts_with(&prefix) => Some((offset[0], max_width.unwrap())),
                _ => None,
            });
            assert_eq!(badge.is_some(), enabled);
            if let Some((right, badge_width)) = badge {
                let title_right = actors.iter().find_map(|actor| match actor {
                    Actor::Text { content, offset, max_width: Some(max_width), .. } if content.as_str() == "Song" && offset[1] == 240.0 => Some(offset[0] + max_width),
                    _ => None,
                }).unwrap();
                assert!(title_right <= right - badge_width - 7.9, "golf badges must not overlap titles");
                let score_right = actors.iter().find_map(|actor| match actor {
                    Actor::Text { content, offset, .. } if content.as_str() == "92.00" => Some(offset[0]),
                    _ => None,
                }).unwrap();
                assert!(right <= score_right - super::WHEEL_SCORE_MAX_WIDTH - super::WHEEL_SCORE_TITLE_GAP + 0.01);
            }
        }
    }
}

#[test]
fn wheel_renders_only_joined_players_percentages_and_pass_points() {
    use super::{MusicWheelParams, push};
    use crate::views::{MusicWheelRuntimeView, MusicWheelScoreView};
    use deadlib_present::actors::Actor;
    let entries = [MusicWheelEntry::Song(song_with_art(None, None))];
    for width in [640.0, 854.0] {
        set_current_metrics(Metrics::centered(width, 480.0));
        for joined in [[true, false], [false, true], [true, true]] {
            let mut runtime = MusicWheelRuntimeView {
                joined,
                ..Default::default()
            };
            let center = &mut runtime.slots[MUSIC_WHEEL_SLOT_COUNT / 2];
            center.sides[0].percentage = Some(MusicWheelScoreView {
                hundredths: 9200,
                score_type: SelectMusicWheelScoreType::Itg,
                failed: true,
                itl_points: None,
            });
            center.sides[1].percentage = Some(MusicWheelScoreView {
                hundredths: 8800,
                score_type: SelectMusicWheelScoreType::Ex,
                failed: false,
                itl_points: Some(12345),
            });
            let mut actors = Vec::new();
            push(
                &mut actors,
                MusicWheelParams {
                    machine_font: Default::default(),
                    entries: &entries,
                    selected_index: 0,
                    position_offset_from_selection: 0.0,
                    selection_animation_timer: 0.0,
                    selection_animation_beat: 0.0,
                    color_pack_headers: false,
                    pack_color_indices: None,
                    song_box_color: None,
                    song_text_color: None,
                    song_text_color_overrides: None,
                    show_pack_sync: false,
                    show_golf_pars: false,
                    show_music_wheel_grades: false,
                    show_music_wheel_lamps: false,
                    itl_rank_mode: SelectMusicItlRankMode::None,
                    show_itl_points: true,
                    song_select_bg_mode: SelectMusicSongSelectBgMode::Off,
                    song_select_bg_paths: &[],
                    song_select_bg_texture_keys: &[],
                    expanded_series_name: None,
                    expanded_pack_name: None,
                    new_pack_names: None,
                    default_sync_offset: Default::default(),
                    runtime: &runtime,
                },
            );
            let text = |expected: &str| {
                actors
                    .iter()
                    .filter_map(|actor| match actor {
                        Actor::Text {
                            content,
                            color,
                            offset,
                            scale,
                            max_width,
                            max_w_pre_zoom,
                            ..
                        } if content.as_str() == expected => {
                            let zoom = if joined == [false, true] {
                                super::ITL_POINTS_SCORE_ZOOM
                            } else {
                                super::WHEEL_SCORE_ZOOM
                            };
                            assert_eq!(*scale, [zoom, zoom]);
                            assert_eq!(*max_width, Some(super::WHEEL_SCORE_MAX_WIDTH));
                            assert!(
                                !max_w_pre_zoom,
                                "wheel values must limit width after zoom to avoid squeezing digits"
                            );
                            Some((*color, *offset))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            let title_right = actors
                .iter()
                .find_map(|actor| match actor {
                    Actor::Text {
                        content,
                        offset,
                        max_width: Some(max_width),
                        max_w_pre_zoom,
                        ..
                    } if content.as_str() == "Song" && offset[1] == 240.0 => {
                        assert!(
                            !max_w_pre_zoom,
                            "titles must use the available width after zoom"
                        );
                        Some(offset[0] + max_width)
                    }
                    _ => None,
                })
                .expect("center row title");
            let fails = text("92.00");
            let passes = text("88.00");
            assert_eq!(fails.len(), usize::from(joined[0]));
            assert_eq!(passes.len(), usize::from(joined[1]));
            assert_eq!(text("12345").len(), usize::from(joined == [false, true]));
            if let Some((color, offset)) = fails.first() {
                assert_eq!(*color, deadlib_present::color::rgba_hex("#FF3030"));
                assert!(offset[0] > width / 2.0 && offset[0] < width);
            }
            if let Some((color, _)) = passes.first() {
                assert_eq!(*color, color::JUDGMENT_RGBA[0]);
            }
            let score_right = fails.first().or_else(|| passes.first()).unwrap().1[0];
            let available_title_right =
                score_right - super::WHEEL_SCORE_MAX_WIDTH - super::WHEEL_SCORE_TITLE_GAP;
            assert!((title_right - available_title_right).abs() < 0.001);
            if joined == [true, true] {
                assert!(fails[0].1[1] < passes[0].1[1]);
            }
        }
    }
}

#[test]
fn failed_wheel_percentages_use_standard_red_for_every_metric() {
    for metric in [
        SelectMusicWheelScoreType::Itg,
        SelectMusicWheelScoreType::Ex,
        SelectMusicWheelScoreType::HardEx,
    ] {
        assert_eq!(
            wheel_score_color(metric, true),
            deadlib_present::color::rgba_hex("#FF3030")
        );
        assert_ne!(
            wheel_score_color(metric, false),
            wheel_score_color(metric, true)
        );
    }
}

#[test]
fn single_p2_uses_primary_steps_slot() {
    assert_eq!(
        profile_data::runtime_player_index(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P2
        ),
        0
    );
    assert_eq!(
        profile_data::runtime_player_index(
            profile_data::PlayStyle::Double,
            profile_data::PlayerSide::P2
        ),
        0
    );
    assert_eq!(
        profile_data::runtime_player_index(
            profile_data::PlayStyle::Versus,
            profile_data::PlayerSide::P2
        ),
        1
    );
}

#[test]
fn prepared_song_metadata_matches_independent_scans() {
    let mut song = (*song_with_art(None, None)).clone();
    song.simfile_path = PathBuf::from("Songs/Stamina RPG 10/Test/song.ssc");
    song.charts = vec![
        chart_with_difficulty("dance-single", "Hard", "hard", true),
        chart_with_difficulty("dance-single", "Edit", "edit", true),
    ];

    let meta = wheel_song_meta(&song, "dance-single", true, true, SyncPref::Itg);

    assert_eq!(
        meta.has_edit,
        song.charts.iter().any(|chart| {
            chart.chart_type.eq_ignore_ascii_case("dance-single")
                && chart.difficulty.eq_ignore_ascii_case("edit")
        })
    );
    assert_eq!(meta.is_srpg_event, is_srpg_event_song(&song));
    assert!(meta.is_itl_unlock_pack);
    assert_eq!(meta.sync_pref, SyncPref::Itg);
    for difficulty in STANDARD_DIFFICULTY_NAMES.into_iter().chain(["Edit"]) {
        let scanned = song
            .charts
            .iter()
            .find(|chart| {
                chart.chart_type.eq_ignore_ascii_case("dance-single")
                    && chart.difficulty.eq_ignore_ascii_case(difficulty)
            })
            .map(|chart| chart.short_hash.as_str());
        let prepared =
            chart_for_difficulty(&song, "dance-single", difficulty, Some(&meta.chart_indices))
                .map(|chart| chart.short_hash.as_str());
        assert_eq!(prepared, scanned, "difficulty={difficulty}");
    }
}

#[test]
fn wheel_scores_match_itg() {
    let mut selected = (*song_with_art(None, None)).clone();
    let mut selected_easy =
        chart_with_difficulty("dance-single", "Easy", "selected-easy-12", true);
    selected_easy.meter = 12;
    selected.charts = vec![selected_easy];
    let selected = Arc::new(selected);

    let mut neighbor = (*song_with_art(None, None)).clone();
    let mut neighbor_easy =
        chart_with_difficulty("dance-single", "Easy", "neighbor-easy-8", true);
    neighbor_easy.meter = 8;
    let mut neighbor_hard =
        chart_with_difficulty("dance-single", "Hard", "neighbor-hard-12", true);
    neighbor_hard.meter = 12;
    neighbor.charts = vec![neighbor_easy, neighbor_hard];
    let neighbor = Arc::new(neighbor);

    let mut no_easy = (*song_with_art(None, None)).clone();
    let mut no_easy_hard =
        chart_with_difficulty("dance-single", "Hard", "no-easy-hard-12", true);
    no_easy_hard.meter = 12;
    no_easy.charts = vec![no_easy_hard];
    let no_easy = Arc::new(no_easy);

    let entries = vec![
        MusicWheelEntry::Song(Arc::clone(&selected)),
        MusicWheelEntry::Song(Arc::clone(&neighbor)),
        MusicWheelEntry::Song(Arc::clone(&no_easy)),
    ];
    let mut cached = deadlib_hash::FxHashMap::default();
    for song in [&selected, &neighbor, &no_easy] {
        cached.insert(
            Arc::as_ptr(song) as usize,
            wheel_song_meta(song, "dance-single", false, false, SyncPref::Itg),
        );
    }
    let slots = runtime_slot_requests(
        &entries,
        0,
        [Some(&selected.charts[0]), Some(&selected.charts[0])],
        [4, 4],
        profile_data::PlayStyle::Single,
        Some(&cached),
        WheelSlotOptions::default(),
    );
    let center = MUSIC_WHEEL_SLOT_COUNT / 2;

    assert!(matches!(
        slots[center + 1],
        MusicWheelSlotRuntimeRequest::Song {
            chart_hashes: [Some("neighbor-easy-8"), Some("neighbor-easy-8")],
            ..
        }
    ));
    assert!(matches!(
        slots[center + 2],
        MusicWheelSlotRuntimeRequest::Song {
            chart_hashes: [None, None],
            ..
        }
    ));
}

#[test]
fn golf_pars_fall_back_to_a_songs_only_chart_like_the_theme() {
    fn slot_golf_pars(slots: &[MusicWheelSlotRuntimeRequest<'_>], slot: usize) -> [Option<f64>; 2] {
        match slots[slot] {
            MusicWheelSlotRuntimeRequest::Song { golf_pars, .. } => golf_pars,
            _ => panic!("expected a song slot"),
        }
    }

    let pack = std::path::Path::new("songs/Golf Fallback Pack");
    deadsync_chart::golf::replace_pack(
        pack,
        deadsync_chart::golf::GolfPars::parse(
            "[Hole 1]\nPar=7\n[Hole 2]\nPar=3\n[Hole 2:Challenge]\nPar=5\n",
        ),
    );

    let mut selected = (*song_with_art(None, None)).clone();
    selected.simfile_path = pack.join("Selected/selected.ssc");
    selected.charts =
        vec![chart_with_difficulty("dance-single", "Hard", "selected-hard", true)];
    let selected = Arc::new(selected);

    // A hole with a single Challenge chart, like every song in the beta golf packs.
    let mut hole_1 = (*song_with_art(None, None)).clone();
    hole_1.simfile_path = pack.join("Hole 1/hole.ssc");
    hole_1.charts =
        vec![chart_with_difficulty("dance-single", "Challenge", "hole-1-x", true)];
    let hole_1 = Arc::new(hole_1);

    // Two charts: Hard carries the song-wide par, Challenge its own override.
    let mut hole_2 = (*song_with_art(None, None)).clone();
    hole_2.simfile_path = pack.join("Hole 2/hole.ssc");
    hole_2.charts = vec![
        chart_with_difficulty("dance-single", "Hard", "hole-2-h", true),
        chart_with_difficulty("dance-single", "Challenge", "hole-2-x", true),
    ];
    let hole_2 = Arc::new(hole_2);

    let entries = vec![
        MusicWheelEntry::Song(Arc::clone(&selected)),
        MusicWheelEntry::Song(Arc::clone(&hole_1)),
        MusicWheelEntry::Song(Arc::clone(&hole_2)),
    ];
    let center = MUSIC_WHEEL_SLOT_COUNT / 2;

    // Browsing at Hard.
    let hard_slots = |show_golf_pars| {
        runtime_slot_requests(
            &entries,
            0,
            [Some(&selected.charts[0]), Some(&selected.charts[0])],
            [3, 3],
            profile_data::PlayStyle::Single,
            None,
            WheelSlotOptions {
                show_golf_pars,
                ..Default::default()
            },
        )
    };
    let hidden = hard_slots(false);
    assert_eq!(slot_golf_pars(&hidden, center + 1), [None; 2]);
    assert_eq!(slot_golf_pars(&hidden, center + 2), [None; 2]);
    let slots = hard_slots(true);
    assert_eq!(
        slot_golf_pars(&slots, center + 1),
        [Some(7.0), Some(7.0)],
        "a single-chart hole shows its par at any difficulty"
    );
    assert_eq!(
        slot_golf_pars(&slots, center + 2),
        [Some(3.0), Some(3.0)],
        "the chart at the current difficulty wins when it exists"
    );

    // Browsing at Beginner, which neither hole has: fall back to the last chart.
    let slots = runtime_slot_requests(
        &entries,
        0,
        [None, None],
        [0, 0],
        profile_data::PlayStyle::Single,
        None,
        WheelSlotOptions {
            show_golf_pars: true,
            ..Default::default()
        },
    );
    assert_eq!(slot_golf_pars(&slots, center + 1), [Some(7.0), Some(7.0)]);
    assert_eq!(
        slot_golf_pars(&slots, center + 2),
        [Some(5.0), Some(5.0)],
        "the last chart's own override applies"
    );
}

#[test]
fn wheel_scores_follow_meter_sort_level() {
    let mut selected = (*song_with_art(None, None)).clone();
    let mut selected_easy =
        chart_with_difficulty("dance-single", "Easy", "selected-easy-12", true);
    selected_easy.meter = 12;
    selected.charts = vec![selected_easy];
    let selected = Arc::new(selected);

    let mut neighbor = (*song_with_art(None, None)).clone();
    let mut neighbor_easy =
        chart_with_difficulty("dance-single", "Easy", "neighbor-easy-8", true);
    neighbor_easy.meter = 8;
    let mut neighbor_hard =
        chart_with_difficulty("dance-single", "Hard", "neighbor-hard-12", true);
    neighbor_hard.meter = 12;
    neighbor.charts = vec![neighbor_easy, neighbor_hard];
    let neighbor = Arc::new(neighbor);

    let entries = vec![
        MusicWheelEntry::Song(Arc::clone(&selected)),
        MusicWheelEntry::Song(Arc::clone(&neighbor)),
    ];
    let mut cached = deadlib_hash::FxHashMap::default();
    for song in [&selected, &neighbor] {
        cached.insert(
            Arc::as_ptr(song) as usize,
            wheel_song_meta(song, "dance-single", false, false, SyncPref::Itg),
        );
    }
    let slots = runtime_slot_requests(
        &entries,
        0,
        [Some(&selected.charts[0]), Some(&selected.charts[0])],
        [0, 0],
        profile_data::PlayStyle::Single,
        Some(&cached),
        WheelSlotOptions {
            sort_meter: Some(12),
            ..Default::default()
        },
    );

    assert!(matches!(
        slots[MUSIC_WHEEL_SLOT_COUNT / 2 + 1],
        MusicWheelSlotRuntimeRequest::Song {
            chart_hashes: [Some("neighbor-hard-12"), Some("neighbor-hard-12")],
            ..
        }
    ));
}

#[test]
fn wheel_scores_track_sides() {
    let mut selected = (*song_with_art(None, None)).clone();
    let mut selected_easy =
        chart_with_difficulty("dance-single", "Easy", "selected-easy", true);
    selected_easy.meter = 12;
    let mut selected_hard =
        chart_with_difficulty("dance-single", "Hard", "selected-hard", true);
    selected_hard.meter = 12;
    selected.charts = vec![selected_easy, selected_hard];
    let selected = Arc::new(selected);

    let mut neighbor = (*song_with_art(None, None)).clone();
    let mut neighbor_easy =
        chart_with_difficulty("dance-single", "Easy", "neighbor-easy-8", true);
    neighbor_easy.meter = 8;
    let mut neighbor_hard =
        chart_with_difficulty("dance-single", "Hard", "neighbor-hard-10", true);
    neighbor_hard.meter = 10;
    let mut neighbor_challenge =
        chart_with_difficulty("dance-single", "Challenge", "neighbor-challenge-12", true);
    neighbor_challenge.meter = 12;
    neighbor.charts = vec![neighbor_easy, neighbor_hard, neighbor_challenge];
    let neighbor = Arc::new(neighbor);

    let entries = vec![
        MusicWheelEntry::Song(Arc::clone(&selected)),
        MusicWheelEntry::Song(Arc::clone(&neighbor)),
    ];
    let mut cached = deadlib_hash::FxHashMap::default();
    cached.insert(
        Arc::as_ptr(&neighbor) as usize,
        wheel_song_meta(&neighbor, "dance-single", false, false, SyncPref::Itg),
    );
    let slots = runtime_slot_requests(
        &entries,
        0,
        [Some(&selected.charts[0]), Some(&selected.charts[1])],
        [2, 2],
        profile_data::PlayStyle::Versus,
        Some(&cached),
        WheelSlotOptions::default(),
    );

    assert!(matches!(
        slots[MUSIC_WHEEL_SLOT_COUNT / 2 + 1],
        MusicWheelSlotRuntimeRequest::Song {
            chart_hashes: [Some("neighbor-easy-8"), Some("neighbor-hard-10")],
            ..
        }
    ));
}

#[test]
fn runtime_slot_requests_keep_fixed_wheel_alignment() {
    let song = song_with_art(None, None);
    let entries = vec![
        MusicWheelEntry::PackHeader {
            name: Arc::from("Before"),
            original_index: 0,
            banner_path: None,
            song_count: 1,
            pack_key: Some(Arc::from("Before")),
            parent_series: None,
        },
        MusicWheelEntry::Song(song.clone()),
        MusicWheelEntry::PackHeader {
            name: Arc::from("After"),
            original_index: 1,
            banner_path: None,
            song_count: 1,
            pack_key: Some(Arc::from("After")),
            parent_series: None,
        },
    ];
    let slots = runtime_slot_requests(
        &entries,
        1,
        [None, None],
        [0, 0],
        profile_data::PlayStyle::Single,
        None,
        WheelSlotOptions::default(),
    );

    assert_eq!(slots.len(), MUSIC_WHEEL_SLOT_COUNT);
    let center = MUSIC_WHEEL_SLOT_COUNT / 2;
    assert!(matches!(
        slots[center],
        MusicWheelSlotRuntimeRequest::Song {
            song: prepared,
            chart_hashes: [None, None],
            ..
        } if Arc::ptr_eq(prepared, &song)
    ));
    assert!(matches!(
        slots[center - 1],
        MusicWheelSlotRuntimeRequest::Pack {
            key: Some("Before")
        }
    ));
    assert!(matches!(
        slots[center + 1],
        MusicWheelSlotRuntimeRequest::Pack { key: Some("After") }
    ));
}

#[test]
fn runtime_slot_requests_identify_series_headers() {
    let entries = [MusicWheelEntry::PackHeader {
        name: Arc::from("ITG Series"),
        original_index: 0,
        banner_path: None,
        song_count: 3,
        pack_key: None,
        parent_series: Some(Arc::from("ITG Series")),
    }];

    let slots = runtime_slot_requests(
        &entries,
        0,
        [None, None],
        [0, 0],
        profile_data::PlayStyle::Single,
        None,
        WheelSlotOptions::default(),
    );

    assert!(matches!(
        slots[MUSIC_WHEEL_SLOT_COUNT / 2],
        MusicWheelSlotRuntimeRequest::Series { key: "ITG Series" }
    ));
}

#[test]
fn wheel_fetches_only_requested_event_data() {
    use SelectMusicItlRankMode as Rank;
    use SelectMusicWheelScoreMode as Mode;
    assert_eq!(
        itl_fetch_flags(true, Rank::None, Mode::Events, false, true),
        (false, true, false)
    );
    assert_eq!(
        itl_fetch_flags(true, Rank::None, Mode::Events, true, false),
        (false, false, true)
    );
    assert_eq!(
        itl_fetch_flags(true, Rank::None, Mode::None, true, false),
        (false, false, false)
    );
    assert_eq!(
        itl_fetch_flags(true, Rank::Overall, Mode::None, false, true),
        (false, true, false)
    );
    assert_eq!(
        itl_fetch_flags(true, Rank::Chart, Mode::None, false, true),
        (true, false, false)
    );
    assert_eq!(
        itl_fetch_flags(true, Rank::None, Mode::All, false, false),
        (false, false, false)
    );
    assert_eq!(
        itl_fetch_flags(false, Rank::Chart, Mode::All, false, true),
        (false, false, false)
    );
}

#[test]
fn srpg_rate_color_matches_zmod_ramp() {
    assert_eq!(
        srpg_rate_color(100, profile_data::PlayerSide::P1),
        [1.0, 1.0, 1.0, 1.0]
    );
    assert_eq!(
        srpg_rate_color(150, profile_data::PlayerSide::P1),
        [1.0, 0.0, 0.0, 1.0]
    );
    assert_eq!(
        srpg_rate_color(150, profile_data::PlayerSide::P2),
        [0.0, 0.0, 1.0, 1.0]
    );
}

#[test]
fn itl_rank_color_matches_arrow_cloud_single_thresholds() {
    assert_eq!(itl_rank_color(10, false), color::JUDGMENT_RGBA[0]);
    assert_eq!(itl_rank_color(11, false), color::JUDGMENT_RGBA[1]);
    assert_eq!(itl_rank_color(25, false), color::JUDGMENT_RGBA[1]);
    assert_eq!(itl_rank_color(26, false), color::JUDGMENT_RGBA[2]);
    assert_eq!(itl_rank_color(50, false), color::JUDGMENT_RGBA[2]);
    assert_eq!(itl_rank_color(51, false), color::JUDGMENT_RGBA[3]);
    assert_eq!(itl_rank_color(75, false), color::JUDGMENT_RGBA[3]);
    assert_eq!(itl_rank_color(76, false), color::JUDGMENT_RGBA[4]);
    assert_eq!(itl_rank_color(85, false), color::JUDGMENT_RGBA[4]);
    assert_eq!(itl_rank_color(86, false), color::JUDGMENT_RGBA[5]);
}

#[test]
fn itl_rank_color_matches_arrow_cloud_double_thresholds() {
    assert_eq!(itl_rank_color(5, true), color::JUDGMENT_RGBA[0]);
    assert_eq!(itl_rank_color(6, true), color::JUDGMENT_RGBA[1]);
    assert_eq!(itl_rank_color(20, true), color::JUDGMENT_RGBA[1]);
    assert_eq!(itl_rank_color(21, true), color::JUDGMENT_RGBA[2]);
    assert_eq!(itl_rank_color(40, true), color::JUDGMENT_RGBA[2]);
    assert_eq!(itl_rank_color(41, true), color::JUDGMENT_RGBA[3]);
    assert_eq!(itl_rank_color(50, true), color::JUDGMENT_RGBA[3]);
    assert_eq!(itl_rank_color(51, true), color::JUDGMENT_RGBA[4]);
    assert_eq!(itl_rank_color(55, true), color::JUDGMENT_RGBA[4]);
    assert_eq!(itl_rank_color(56, true), color::JUDGMENT_RGBA[5]);
}

#[test]
fn song_select_bg_banner_mode_prefers_banner() {
    let song = song_with_art(Some("banner.png"), Some("background.png"));
    let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Banner).unwrap();
    assert_eq!(path.as_path(), PathBuf::from("banner.png").as_path());
}

#[test]
fn song_select_bg_bg_mode_prefers_background() {
    let song = song_with_art(Some("banner.png"), Some("background.png"));
    let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Bg).unwrap();
    assert_eq!(path.as_path(), PathBuf::from("background.png").as_path());
}

#[test]
fn song_select_bg_modes_fall_back_to_available_art() {
    let song = song_with_art(Some("banner.png"), None);
    let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Bg).unwrap();
    assert_eq!(path.as_path(), PathBuf::from("banner.png").as_path());

    let song = song_with_art(None, Some("background.png"));
    let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Banner).unwrap();
    assert_eq!(path.as_path(), PathBuf::from("background.png").as_path());
}

#[test]
fn wheel_bg_layout_changes_only_at_visible_sources() {
    let base = wheel_bg_layout(7, 20, 3, 0.0, SelectMusicSongSelectBgMode::Banner);
    assert_eq!(
        base,
        wheel_bg_layout(7, 20, 3, 0.25, SelectMusicSongSelectBgMode::Banner)
    );
    assert_ne!(
        base,
        wheel_bg_layout(7, 20, 3, 0.5, SelectMusicSongSelectBgMode::Banner)
    );
    assert_ne!(
        base,
        wheel_bg_layout(7, 20, 4, 0.0, SelectMusicSongSelectBgMode::Banner)
    );
    assert_ne!(
        base,
        wheel_bg_layout(8, 20, 3, 0.0, SelectMusicSongSelectBgMode::Banner)
    );
    assert_ne!(
        base,
        wheel_bg_layout(7, 20, 3, 0.0, SelectMusicSongSelectBgMode::Bg)
    );
}

#[test]
fn visible_song_select_bg_paths_includes_pack_and_song_art_once() {
    let entries = vec![
        MusicWheelEntry::PackHeader {
            name: Arc::from("Pack"),
            original_index: 0,
            banner_path: Some(Arc::from(PathBuf::from("pack.png"))),
            song_count: 1,
            pack_key: Some(Arc::from("Pack")),
            parent_series: None,
        },
        MusicWheelEntry::Song(song_with_art(Some("song.png"), Some("background.png"))),
    ];

    let paths =
        visible_song_select_bg_paths(&entries, 1, 0.0, SelectMusicSongSelectBgMode::Banner);

    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&PathBuf::from("pack.png")));
    assert!(paths.contains(&PathBuf::from("song.png")));
    assert!(visible_song_select_bg_paths_match(
        &entries,
        1,
        0.0,
        SelectMusicSongSelectBgMode::Banner,
        &paths,
    ));

    let mut changed = paths;
    changed[0] = PathBuf::from("different.png");
    assert!(!visible_song_select_bg_paths_match(
        &entries,
        1,
        0.0,
        SelectMusicSongSelectBgMode::Banner,
        &changed,
    ));
    assert!(visible_song_select_bg_paths_match(
        &entries,
        1,
        0.0,
        SelectMusicSongSelectBgMode::Off,
        &[],
    ));
}
