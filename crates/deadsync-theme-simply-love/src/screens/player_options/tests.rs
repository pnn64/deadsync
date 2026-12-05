use super::*;

#[cfg(test)]
pub(super) mod tests {
    use super::super::input::what_comes_next_pane;
    use super::super::panes;
    use super::{
        BitMapping, BitmaskBinding, BitmaskInit, BitmaskWriteback, ChoiceBinding, CursorInit,
        CycleInit, ErrorBarMask, FaPlusMask, GameplayExtrasMask, GameplayExtrasMoreMask,
        HUD_OFFSET_MAX, HUD_OFFSET_MIN, HUD_OFFSET_ZERO_INDEX, HideMask, NAV_INITIAL_HOLD_DELAY,
        NavDirection, NumericBinding, NumericInit, OptionsPane, P1, P2, PlayerOptionMasks, Row,
        RowBehavior, RowId, RowMap, ScrollMask, SpeedMod, SpeedModType, append_pending_effects,
        compute_row_window, count_visible_row_slots, effective_scroll_speed_with_alt,
        handle_arcade_start_event, handle_nav_event, handle_start_event, hud_offset_choices,
        init_cycle_row_from_binding, init_numeric_row_from_binding, is_row_visible,
        judgment_tilt_options_visible, multi_select_mask, on_start_press, player_option_column_x,
        queue_audio, queue_sfx, repeat_held_arcade_start, row_f_pos_for_index,
        sync_profile_scroll_speed, sync_speed_mod_type_row, update,
    };
    use crate::SimplyLoveEffect as ThemeEffect;
    use crate::i18n::{LookupKey, lookup_key};
    use crate::screens::Screen;
    use deadlib_assets::AssetManager;
    use deadlib_present::actors::TextContent;
    use deadlib_present::font::{Font, Glyph, GlyphMap};
    use deadsync_chart::{ChartData, SongData};
    use deadsync_profile::PlayerOptionsData;
    use deadsync_profile::{
        BackgroundFilter, ComboFont, NoCmodAlternative, Perspective, PlayStyle, PlayerSide,
        ScrollOption, StepStatisticsMask,
    };
    use deadsync_rules::scroll::ScrollSpeedSetting;
    use deadsync_theme::AudioRequest;
    use deadsync_theme::views::NoteskinCatalogView;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    fn ensure_i18n() {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            crate::tests::init_paths();
            crate::i18n::init_for_tests();
        });
    }

    fn test_noteskin_catalog() -> NoteskinCatalogView {
        NoteskinCatalogView {
            names: vec![deadsync_profile::NoteSkin::DEFAULT_NAME.to_owned()],
        }
    }

    fn test_init_view() -> crate::views::PlayerOptionsInitView {
        test_init_view_for(PlayStyle::Single, PlayerSide::P1, [true, false])
    }

    fn test_init_view_for(
        play_style: PlayStyle,
        player_side: PlayerSide,
        joined: [bool; 2],
    ) -> crate::views::PlayerOptionsInitView {
        crate::views::PlayerOptionsInitView {
            play_style,
            player_side,
            joined,
            music_rate: 1.0,
            policy: crate::views::PlayerOptionsPolicyView {
                golf_enabled: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn session_active_players(state: &super::State) -> [bool; 2] {
        state.active
    }

    #[test]
    fn stage_options_from_profiles_match_the_unedited_screen() {
        use crate::views::PlayerOptionsPlayerView;
        use deadsync_profile::{NoteSkin, Profile};
        use deadsync_profile_gameplay::stage_options::StageOptions;

        ensure_i18n();
        let profiles = [
            Profile {
                noteskin: NoteSkin::new("workshop?arrows=1&mine_size=80"),
                judgment_palette_id: Some("palette-p1".to_owned()),
                scroll_speed: ScrollSpeedSetting::CMod(630.0),
                no_cmod_alternative: NoCmodAlternative::MMod,
                ..Profile::default()
            },
            Profile {
                heart_rate_device_id: Some("monitor-p2".to_owned()),
                scroll_speed: ScrollSpeedSetting::XMod(2.375),
                mini_percent: 20,
                ..Profile::default()
            },
        ];
        let steps = [2, 3];
        let rate = 1.25;
        let mut view = test_init_view_for(PlayStyle::Versus, PlayerSide::P2, [true, true]);
        view.music_rate = rate;
        view.players = profiles.each_ref().map(|profile| PlayerOptionsPlayerView {
            options: profile.current_player_options(),
            judgment_palette_id: profile.judgment_palette_id.clone(),
            heart_rate_device_id: profile.heart_rate_device_id.clone(),
            max_heart_rate: profile.max_heart_rate,
        });
        let screen = super::init(
            test_song(),
            steps,
            steps,
            0,
            Screen::SelectMusic,
            None,
            test_noteskin_catalog(),
            deadsync_theme::views::SmxGifCatalogView::default(),
            super::HeartRateDevicesView::default(),
            view,
        );

        assert_eq!(
            StageOptions::from_profiles(PlayStyle::Versus, steps, rate, &profiles),
            super::stage_options(&screen)
        );
    }

    #[test]
    fn stepchart_edits_keep_versus_music_and_both_cursors_in_sync() {
        use super::super::{
            NavWrap, apply_choice_delta, focused_inline_choice_index, sync_inline_intent_from_row,
        };

        ensure_i18n();
        let mut song = test_song();
        let charts = &mut Arc::make_mut(&mut song).charts;
        charts[0].music_path = Some(PathBuf::from("main.ogg"));
        charts.push(ChartData {
            radar_numerators: [0.0; 5],
            difficulty: "Challenge".into(),
            ..charts[0].clone()
        });
        charts.push(ChartData {
            radar_numerators: [0.0; 5],
            difficulty: "Edit".into(),
            music_path: Some(PathBuf::from("edit.ogg")),
            ..charts[0].clone()
        });
        let mut state = super::init(
            song,
            [3, 3],
            [3, 3],
            0,
            Screen::SelectMusic,
            None,
            test_noteskin_catalog(),
            deadsync_theme::views::SmxGifCatalogView::default(),
            super::HeartRateDevicesView::default(),
            test_init_view_for(PlayStyle::Versus, PlayerSide::P1, [true, true]),
        );
        let mut asset_manager = AssetManager::<()>::new();
        register_test_fonts(&mut asset_manager);
        super::super::prepare_presentation(&mut state, &asset_manager);
        let row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Stepchart)
            .unwrap();
        state.pane_mut().selected_row = [row; 2];
        sync_inline_intent_from_row(&mut state, P1, row);
        sync_inline_intent_from_row(&mut state, P2, row);

        apply_choice_delta(&mut state, P1, 1, NavWrap::Clamp);
        assert_eq!(state.chart_steps_index, [4, 3]);
        assert_eq!(state.chart_difficulty_index, [4, 3]);

        apply_choice_delta(&mut state, P2, 2, NavWrap::Clamp);
        assert_eq!(state.chart_steps_index, [5, 5]);
        assert_eq!(state.chart_difficulty_index, [4, 3]);
        assert_eq!(focused_inline_choice_index(&state, P1, row), Some(2));
        assert_eq!(focused_inline_choice_index(&state, P2, row), Some(2));
        assert!(state.music_rate_text_dirty);

        apply_choice_delta(&mut state, P1, -1, NavWrap::Clamp);
        assert_eq!(state.chart_steps_index, [4, 4]);
        assert_eq!(state.chart_difficulty_index, [4, 4]);
        assert_eq!(focused_inline_choice_index(&state, P2, row), Some(1));
    }

    fn music_rate_lines(state: &super::State) -> (String, Option<String>) {
        let presentation = super::super::music_rate_text(state);
        (
            presentation.first.as_str().to_owned(),
            presentation
                .second
                .as_ref()
                .map(|line| line.as_str().to_owned()),
        )
    }

    fn row_visibility(
        row_map: &RowMap,
        active: [bool; 2],
        masks: [PlayerOptionMasks; 2],
        allow_per_player_global_offsets: bool,
    ) -> super::super::RowVisibility {
        let mut policy = crate::views::PlayerOptionsPolicyView::default();
        policy.allow_per_player_global_offsets = allow_per_player_global_offsets;
        policy.golf_enabled = true;
        super::super::row_visibility(row_map, active, masks, policy)
    }

    #[test]
    fn preview_demand_tracks_drawn_parts_and_reuses_shared_names() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let mut requests = Vec::new();
        super::super::noteskins::request_preview(&state, "cel", 0);
        super::super::noteskins::request_preview(&state, "cel", 1);
        super::super::noteskins::request_preview(&state, "metal", 8);
        super::super::take_noteskin_preview_requests(&mut state, &mut requests);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].parts, 3);
        let name = requests[0].name.clone();
        super::super::noteskins::request_preview(&state, "cel", 10);
        super::super::take_noteskin_preview_requests(&mut state, &mut requests);
        assert_eq!(requests.len(), 1, "offscreen names leave the demand set");
        assert_eq!(requests[0].parts, 1 << 10);
        assert!(Arc::ptr_eq(&name, &requests[0].name));
        super::super::take_noteskin_preview_requests(&mut state, &mut requests);
        assert!(requests.is_empty());
    }

    #[test]
    fn focused_preview_precedes_visible_and_nearby_choices() {
        use super::super::{
            NoteskinPreviewPriority as Priority, noteskins, take_noteskin_preview_requests,
        };
        ensure_i18n();
        let (mut state, _) = setup_state();
        noteskins::request_preview_priority(&state, "neighbor", 0, Priority::Nearby);
        noteskins::request_preview(&state, "visible", 0);
        noteskins::request_preview(&state, "selected", 0);
        noteskins::request_preview_priority(&state, "selected", 0, Priority::Focused);
        let mut requests = Vec::new();
        take_noteskin_preview_requests(&mut state, &mut requests);
        assert_eq!(
            requests
                .iter()
                .map(|request| request.name.as_ref())
                .collect::<Vec<_>>(),
            ["selected", "visible", "neighbor"]
        );
        noteskins::request_preview(&state, "selected", 0);
        noteskins::request_preview_priority(&state, "neighbor", 0, Priority::Focused);
        take_noteskin_preview_requests(&mut state, &mut requests);
        assert_eq!(
            requests[0].name.as_ref(),
            "neighbor",
            "navigation changes priority without retaining stale focus"
        );
        assert_eq!(requests[1].priority, Priority::Visible);
    }

    #[test]
    fn player_options_entry_does_not_build_catalog_runtimes() {
        ensure_i18n();
        let (state, _) = setup_state();
        assert!(
            state.noteskin.cache.is_empty(),
            "runtime loads belong to the visible-preview worker"
        );
    }

    #[test]
    fn newly_visible_component_waits_for_its_own_native_textures() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let skin = deadsync_assets::noteskin::load_itg_skin_cached(
            &deadsync_noteskin::Style {
                num_cols: 4,
                num_players: 1,
            },
            "default",
        )
        .unwrap();
        super::super::set_noteskin_preview(&mut state, "default", 1, Some(skin.clone()));
        assert!(super::super::noteskins::ready_preview(&state, "default", 0).is_some());
        assert!(super::super::noteskins::ready_preview(&state, "default", 10).is_none());
        let expanded = Arc::new((*skin).clone());
        super::super::set_noteskin_preview(
            &mut state,
            "default",
            (1 << 10) | 1,
            Some(expanded.clone()),
        );
        assert!(Arc::ptr_eq(&state.noteskin.cache["default"], &expanded));
        assert!(super::super::noteskins::ready_preview(&state, "default", 10).is_some());
    }

    fn test_row(
        id: RowId,
        name: LookupKey,
        choices: &[&str],
        selected_choice_index: [usize; 2],
    ) -> Row {
        Row {
            id,
            behavior: super::RowBehavior::Exit,
            name,
            choices: boxed_texts(choices),
            selected_choice_index,
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        }
    }

    fn boxed_texts(values: &[&str]) -> Box<[TextContent]> {
        values
            .iter()
            .map(|value| {
                TextContent::inline_str(value)
                    .unwrap_or_else(|| TextContent::Shared(Arc::from(*value)))
            })
            .collect()
    }

    fn test_bitmask_row(
        id: RowId,
        name: LookupKey,
        choices: &[&str],
        binding: BitmaskBinding,
    ) -> Row {
        Row {
            id,
            behavior: RowBehavior::Bitmask(binding),
            name,
            choices: boxed_texts(choices),
            selected_choice_index: [0, 0],
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        }
    }

    fn test_row_map(rows: Vec<Row>) -> RowMap {
        let mut map = RowMap::new();
        for row in rows {
            map.display_order.push(row.id);
            map.insert(row);
        }
        map
    }

    fn test_song() -> Arc<SongData> {
        Arc::new(SongData {
            simfile_path: PathBuf::from("tests/player-options/test.ssc"),
            title: "Test Song".to_string(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: "Test Artist".to_string(),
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
            charts: vec![test_chart()],
        })
    }

    fn test_chart() -> ChartData {
        ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: "Hard".to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 9,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: "player-options-test".to_string(),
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
            has_note_data: false,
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

    fn register_test_fonts(asset_manager: &mut AssetManager) {
        for name in ["miso", "wendy", "wendy small", "game chars"] {
            asset_manager.register_font(name, test_font());
        }
    }

    fn test_font() -> Font {
        let texture_key = Arc::<str>::from("test/font.png");
        let glyph = Glyph {
            texture_key,
            stroke_texture_key: None,
            tex_rect: [0.0, 0.0, 8.0, 16.0],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            size: [8.0, 16.0],
            offset: [0.0, 0.0],
            advance: 8.0,
            advance_i32: 8,
        };
        let mut glyph_map = GlyphMap::default();
        for ch in 32u8..=126 {
            glyph_map.insert(char::from(ch), glyph.clone());
        }
        let mut ascii_glyphs = Box::new(std::array::from_fn(|_| None));
        for ch in 32u8..=126 {
            ascii_glyphs[ch as usize] = Some(glyph.clone());
        }
        Font {
            glyph_map,
            ascii_glyphs,
            default_glyph: Some(glyph),
            line_spacing: 20,
            height: 16,
            fallback_font_name: None,
            cache_tag: 0,
            chain_key: 0,
            default_stroke_color: [0.0, 0.0, 0.0, 1.0],
            stroke_texture_map: HashMap::new(),
            texture_hints_map: HashMap::new(),
        }
    }

    fn hidden_child_f_pos(row_map: &RowMap) -> (f32, bool) {
        let active = [true, false];
        let masks = [PlayerOptionMasks::default(), PlayerOptionMasks::default()];
        let visibility = row_visibility(row_map, active, masks, false);
        assert!(is_row_visible(row_map, 0, visibility));
        assert!(!is_row_visible(row_map, 1, visibility));

        let visible_rows = count_visible_row_slots(row_map, visibility);
        let window = compute_row_window(
            visible_rows,
            [0, 0],
            active,
            usize::from(super::DEFAULT_VIEWPORT.slots),
        );
        let mut visible_idx = 0;
        let (parent_f_pos, parent_hidden) =
            row_f_pos_for_index(row_map, 0, visibility, &mut visible_idx, window, 0.0, 0.0);
        assert!(!parent_hidden);
        let (child_f_pos, child_hidden) =
            row_f_pos_for_index(row_map, 1, visibility, &mut visible_idx, window, 0.0, 0.0);
        assert!(
            (child_f_pos - parent_f_pos).abs() < 0.001,
            "hidden child should collapse into its parent row"
        );
        (child_f_pos, child_hidden)
    }

    /// Stub writeback for synthetic test bindings whose tests only exercise
    /// the init contract (`apply_profile_defaults`). The toggle path is
    /// never invoked, so `project` semantics are irrelevant; the
    /// mapping still needs to cover the test rows so `FirstActiveBit` cursor
    /// init can resolve active choices.
    const TEST_WRITEBACK: BitmaskWriteback = BitmaskWriteback {
        project: |_, _, _| {},
        bit_mapping: BitMapping::Sequential { width: 32 },
        sync_visibility: false,
    };

    #[test]
    fn sync_profile_scroll_speed_matches_speed_mod() {
        let mut profile = PlayerOptionsData::default();

        sync_profile_scroll_speed(
            &mut profile,
            &SpeedMod {
                mod_type: SpeedModType::X,
                value: 1.5,
            },
        );
        assert_eq!(profile.scroll_speed, ScrollSpeedSetting::XMod(1.5));

        sync_profile_scroll_speed(
            &mut profile,
            &SpeedMod {
                mod_type: SpeedModType::M,
                value: 750.0,
            },
        );
        assert_eq!(profile.scroll_speed, ScrollSpeedSetting::MMod(750.0));

        sync_profile_scroll_speed(
            &mut profile,
            &SpeedMod {
                mod_type: SpeedModType::C,
                value: 600.0,
            },
        );
        assert_eq!(profile.scroll_speed, ScrollSpeedSetting::CMod(600.0));
    }

    #[test]
    fn no_cmod_alternative_substitutes_only_cmod_on_no_cmod_charts() {
        let cmod = SpeedMod {
            mod_type: SpeedModType::C,
            value: 600.0,
        };
        // reference_bpm 150, rate 1.0 → C600 is visually X4.0 / M600.
        let (reference_bpm, rate) = (150.0, 1.0);

        // No substitution when the chart is not tagged no-cmod.
        assert_eq!(
            effective_scroll_speed_with_alt(
                &cmod,
                NoCmodAlternative::XMod,
                false,
                reference_bpm,
                rate
            ),
            ScrollSpeedSetting::CMod(600.0)
        );
        // No substitution when the alternative is None.
        assert_eq!(
            effective_scroll_speed_with_alt(
                &cmod,
                NoCmodAlternative::None,
                true,
                reference_bpm,
                rate
            ),
            ScrollSpeedSetting::CMod(600.0)
        );
        // No-cmod chart + CMod + XMod alternative → equivalent XMod.
        assert_eq!(
            effective_scroll_speed_with_alt(
                &cmod,
                NoCmodAlternative::XMod,
                true,
                reference_bpm,
                rate
            ),
            ScrollSpeedSetting::XMod(4.0)
        );
        // No-cmod chart + CMod + MMod alternative → equivalent MMod.
        assert_eq!(
            effective_scroll_speed_with_alt(
                &cmod,
                NoCmodAlternative::MMod,
                true,
                reference_bpm,
                rate
            ),
            ScrollSpeedSetting::MMod(600.0)
        );
        // A player already off CMod is never altered, even on a no-cmod chart.
        let xmod = SpeedMod {
            mod_type: SpeedModType::X,
            value: 2.0,
        };
        assert_eq!(
            effective_scroll_speed_with_alt(
                &xmod,
                NoCmodAlternative::MMod,
                true,
                reference_bpm,
                rate
            ),
            ScrollSpeedSetting::XMod(2.0)
        );
        let mmod = SpeedMod {
            mod_type: SpeedModType::M,
            value: 600.0,
        };
        assert_eq!(
            effective_scroll_speed_with_alt(
                &mmod,
                NoCmodAlternative::XMod,
                true,
                reference_bpm,
                rate
            ),
            ScrollSpeedSetting::MMod(600.0)
        );
    }

    #[test]
    fn sync_speed_mod_type_row_uses_each_player_speed_mod() {
        let mut row_map = test_row_map(vec![test_row(
            RowId::TypeOfSpeedMod,
            lookup_key("PlayerOptions", "TypeOfSpeedMod"),
            &["x-mod", "c-mod", "m-mod"],
            [2, 2],
        )]);
        let speed_mod = [
            SpeedMod {
                mod_type: SpeedModType::M,
                value: 250.0,
            },
            SpeedMod {
                mod_type: SpeedModType::X,
                value: 2.0,
            },
        ];

        sync_speed_mod_type_row(&mut row_map, &speed_mod);

        assert_eq!(
            row_map
                .get(RowId::TypeOfSpeedMod)
                .unwrap()
                .selected_choice_index,
            [2, 0],
        );
    }

    #[test]
    fn hidden_dropdown_children_anchor_to_parent_row() {
        ensure_i18n();
        for (parent, child, choices, off_idx) in [
            (
                RowId::JudgmentFont,
                RowId::JudgmentOffsetX,
                &["Wendy", "None"][..],
                1,
            ),
            (
                RowId::ComboFont,
                RowId::ComboOffsetX,
                &["Wendy", "None"][..],
                1,
            ),
            (
                RowId::RescoreEarlyHits,
                RowId::EarlyDecentWayOffOptions,
                &["No", "Yes"][..],
                0,
            ),
            (
                RowId::CustomBlueFantasticWindow,
                RowId::CustomBlueFantasticWindowMs,
                &["No", "Yes"][..],
                0,
            ),
            (
                RowId::DataVisualizations,
                RowId::DensityGraphBackground,
                &["Density Graph", "Song Banner", "Judgment Counter"][..],
                0,
            ),
        ] {
            let row_map = test_row_map(vec![
                test_row(
                    parent,
                    lookup_key("PlayerOptions", "JudgmentFont"),
                    choices,
                    [off_idx; 2],
                ),
                test_row(
                    child,
                    lookup_key("PlayerOptions", "JudgmentOffsetX"),
                    &["0"],
                    [0; 2],
                ),
            ]);
            let (_, child_hidden) = hidden_child_f_pos(&row_map);
            assert!(child_hidden, "{child:?} should hide at its parent row");
        }
    }

    #[test]
    fn error_bar_offsets_hide_with_empty_error_bar_mask() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::ErrorBar,
                lookup_key("PlayerOptions", "ErrorBar"),
                &["Colorful"],
                [0, 0],
            ),
            test_row(
                RowId::ErrorBarOffsetX,
                lookup_key("PlayerOptions", "ErrorBarOffsetX"),
                &["0"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
            ],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::COLORFUL,
                    ..Default::default()
                },
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    #[test]
    fn average_error_bar_children_show_only_for_average_error_bar() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::ErrorBar,
                lookup_key("PlayerOptions", "ErrorBar"),
                &["Colorful", "Average"],
                [0, 0],
            ),
            test_row(
                RowId::ShortAverageErrorBar,
                lookup_key("PlayerOptions", "ShortAverageErrorBar"),
                &["Off", "On"],
                [0, 0],
            ),
            test_row(
                RowId::CenterTick,
                lookup_key("PlayerOptions", "CenterTick"),
                &["Off", "On"],
                [0, 0],
            ),
            test_row(
                RowId::AverageErrorBarIntensity,
                lookup_key("PlayerOptions", "AverageErrorBarIntensity"),
                &["1.00x", "1.25x"],
                [0, 0],
            ),
            test_row(
                RowId::AverageErrorBarInterval,
                lookup_key("PlayerOptions", "AverageErrorBarInterval"),
                &["100ms", "200ms"],
                [0, 0],
            ),
            test_row(
                RowId::LongErrorBar,
                lookup_key("PlayerOptions", "LongErrorBar"),
                &["Off", "On"],
                [1, 1],
            ),
            test_row(
                RowId::LongErrorBarIntensity,
                lookup_key("PlayerOptions", "LongErrorBarIntensity"),
                &["1.00x", "1.25x"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    error_bar: ErrorBarMask::COLORFUL,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));
        assert!(!is_row_visible(&row_map, 2, visibility));
        assert!(!is_row_visible(&row_map, 3, visibility));
        assert!(!is_row_visible(&row_map, 4, visibility));
        assert!(!is_row_visible(&row_map, 5, visibility));
        assert!(!is_row_visible(&row_map, 6, visibility));

        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    error_bar: ErrorBarMask::AVERAGE,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
        assert!(is_row_visible(&row_map, 2, visibility));
        assert!(is_row_visible(&row_map, 3, visibility));
        assert!(is_row_visible(&row_map, 4, visibility));
        assert!(is_row_visible(&row_map, 5, visibility));
        assert!(is_row_visible(&row_map, 6, visibility));
    }

    #[test]
    fn text_error_bar_children_show_only_for_relevant_text_mode() {
        ensure_i18n();
        let window_row_map = test_row_map(vec![
            test_row(
                RowId::ErrorBar,
                lookup_key("PlayerOptions", "ErrorBar"),
                &["Colorful", "Text"],
                [0, 0],
            ),
            test_row(
                RowId::TextErrorBarMode,
                lookup_key("PlayerOptions", "TextErrorBarMode"),
                &["Window", "Scalable"],
                [0, 0],
            ),
            test_row(
                RowId::TextErrorBarThreshold,
                lookup_key("PlayerOptions", "TextErrorBarThreshold"),
                &["10ms", "11ms"],
                [0, 0],
            ),
            test_row(
                RowId::TextErrorBarPosition,
                lookup_key("PlayerOptions", "TextErrorBarPosition"),
                &["Split", "Centered"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &window_row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    error_bar: ErrorBarMask::COLORFUL,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(!is_row_visible(&window_row_map, 3, visibility));
        assert!(!is_row_visible(&window_row_map, 1, visibility));
        assert!(!is_row_visible(&window_row_map, 2, visibility));

        let visibility = row_visibility(
            &window_row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    error_bar: ErrorBarMask::TEXT,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(is_row_visible(&window_row_map, 3, visibility));
        assert!(is_row_visible(&window_row_map, 1, visibility));
        assert!(!is_row_visible(&window_row_map, 2, visibility));

        let scalable_row_map = test_row_map(vec![
            test_row(
                RowId::ErrorBar,
                lookup_key("PlayerOptions", "ErrorBar"),
                &["Colorful", "Text"],
                [0, 0],
            ),
            test_row(
                RowId::TextErrorBarMode,
                lookup_key("PlayerOptions", "TextErrorBarMode"),
                &["Window", "Scalable"],
                [1, 0],
            ),
            test_row(
                RowId::TextErrorBarThreshold,
                lookup_key("PlayerOptions", "TextErrorBarThreshold"),
                &["10ms", "11ms"],
                [0, 0],
            ),
            test_row(
                RowId::TextErrorBarPosition,
                lookup_key("PlayerOptions", "TextErrorBarPosition"),
                &["Split", "Centered"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &scalable_row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    error_bar: ErrorBarMask::TEXT,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(is_row_visible(&scalable_row_map, 3, visibility));
        assert!(is_row_visible(&scalable_row_map, 1, visibility));
        assert!(is_row_visible(&scalable_row_map, 2, visibility));
    }

    #[test]
    fn text_error_bar_position_restores_and_persists_each_players_choice() {
        ensure_i18n();
        let view = test_init_view_for(PlayStyle::Versus, PlayerSide::P1, [true, true]);
        let (mut state, _) = setup_state_with(view);
        state.player_options[P1].error_bar_active_mask = ErrorBarMask::TEXT;
        state.player_options[P2].error_bar_active_mask = ErrorBarMask::TEXT;
        state.player_options[P1].text_error_bar_centered = true;
        super::super::apply_pane(&mut state, OptionsPane::Advanced);

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::TextErrorBarPosition)
            .expect("Text Position row present");
        assert_eq!(
            state
                .pane()
                .row_map
                .get(RowId::TextErrorBarPosition)
                .unwrap()
                .selected_choice_index,
            [1, 0]
        );

        for (player, side, delta, centered) in [
            (P1, PlayerSide::P1, -1, false),
            (P2, PlayerSide::P2, 1, true),
        ] {
            state.pane_mut().selected_row[player] = row_index;
            state.pending_effects.clear();
            super::change_choice_for_player(&mut state, player, delta, super::NavWrap::Wrap);
            assert_eq!(
                state.player_options[player].text_error_bar_centered,
                centered
            );
            assert!(state.pending_effects.iter().any(|effect| matches!(
                effect,
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                    crate::SimplyLoveProfileRequest::UpdatePlayerOptions {
                        side: effect_side,
                        options,
                        ..
                    }
                )) if *effect_side == side && options.text_error_bar_centered == centered
            )));
        }
        assert!(!state.player_options[P1].text_error_bar_centered);
        assert!(state.player_options[P2].text_error_bar_centered);
    }

    #[test]
    fn live_timing_stats_options_hide_until_parent_toggle_active() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::GameplayExtras,
                lookup_key("PlayerOptions", "GameplayExtras"),
                &["LiveTiming"],
                [0, 0],
            ),
            test_row(
                RowId::LiveTimingStats,
                lookup_key("PlayerOptions", "LiveTimingStats"),
                &["Mean", "MeanAbs", "Max"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    gameplay_extras: GameplayExtrasMask::LIVE_TIMING_STATS,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    #[test]
    fn column_flash_judgments_hide_until_parent_toggle_active() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::GameplayExtras,
                lookup_key("PlayerOptions", "GameplayExtras"),
                &["ColumnFlashes"],
                [0, 0],
            ),
            test_row(
                RowId::ColumnFlashJudgments,
                lookup_key("PlayerOptions", "ColumnFlashJudgments"),
                &[
                    "Blue Fantastic",
                    "White Fantastic",
                    "Excellent",
                    "Great",
                    "Decent",
                    "Way Off",
                    "Miss",
                ],
                [0, 0],
            ),
            test_row(
                RowId::ColumnFlashBrightness,
                lookup_key("PlayerOptions", "ColumnFlashBrightness"),
                &["Normal", "Dimmed"],
                [0, 0],
            ),
            test_row(
                RowId::ColumnFlashSize,
                lookup_key("PlayerOptions", "ColumnFlashSize"),
                &["Default", "Compact"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));
        assert!(!is_row_visible(&row_map, 2, visibility));
        assert!(!is_row_visible(&row_map, 3, visibility));

        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    gameplay_extras: GameplayExtrasMask::FLASH_COLUMN_FOR_MISS,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
        assert!(is_row_visible(&row_map, 2, visibility));
        assert!(is_row_visible(&row_map, 3, visibility));
    }

    #[test]
    fn judgment_offsets_hide_when_judgment_font_is_none() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::JudgmentFont,
                lookup_key("PlayerOptions", "JudgmentFont"),
                &["Love", "None"],
                [1, 0],
            ),
            test_row(
                RowId::JudgmentOffsetX,
                lookup_key("PlayerOptions", "JudgmentOffsetX"),
                &["0"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
            ],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        let row_map = test_row_map(vec![
            test_row(
                RowId::JudgmentFont,
                lookup_key("PlayerOptions", "JudgmentFont"),
                &["Love", "None"],
                [0, 0],
            ),
            test_row(
                RowId::JudgmentOffsetX,
                lookup_key("PlayerOptions", "JudgmentOffsetX"),
                &["0"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    #[test]
    fn combo_offsets_hide_when_all_active_players_use_none_font() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::ComboFont,
                lookup_key("PlayerOptions", "ComboFont"),
                &["Wendy", "None"],
                [1, 1],
            ),
            test_row(
                RowId::ComboOffsetX,
                lookup_key("PlayerOptions", "ComboOffsetX"),
                &["0"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, true],
            [
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
            ],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        let row_map = test_row_map(vec![
            test_row(
                RowId::ComboFont,
                lookup_key("PlayerOptions", "ComboFont"),
                &["Wendy", "None"],
                [1, 0],
            ),
            test_row(
                RowId::ComboOffsetX,
                lookup_key("PlayerOptions", "ComboOffsetX"),
                &["0"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, true],
            [
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
                PlayerOptionMasks {
                    hide: HideMask::empty(),
                    error_bar: ErrorBarMask::empty(),
                    ..Default::default()
                },
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    fn target_score_visible_for(row_map: &RowMap) -> bool {
        let visibility = row_visibility(
            row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        is_row_visible(row_map, 1, visibility)
    }

    fn row_id_visible_for(row_map: &RowMap, id: RowId) -> bool {
        let visibility = row_visibility(
            row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        let idx = row_map
            .display_order()
            .iter()
            .position(|&row_id| row_id == id)
            .unwrap_or_else(|| panic!("Row {id:?} missing from test row map"));
        is_row_visible(row_map, idx, visibility)
    }

    #[test]
    fn target_score_hides_until_score_dependent_option_is_active() {
        ensure_i18n();
        let mut row_map = test_row_map(vec![
            test_row(
                RowId::DataVisualizations,
                lookup_key("PlayerOptions", "StepStatistics"),
                &["Density Graph", "Song Banner", "Judgment Counter"],
                [0, 0],
            ),
            test_row(
                RowId::TargetScore,
                lookup_key("PlayerOptions", "TargetScore"),
                &["S"],
                [0, 0],
            ),
            test_row(
                RowId::ActionOnMissedTarget,
                lookup_key("PlayerOptions", "TargetScoreMissPolicy"),
                &["Nothing", "Fail", "Restart"],
                [0, 0],
            ),
            test_row(
                RowId::MiniIndicator,
                lookup_key("PlayerOptions", "MiniIndicator"),
                &[
                    "None",
                    "Subtractive",
                    "Predictive",
                    "Pace",
                    "Rival",
                    "Pacemaker",
                    "StreamProg",
                ],
                [0, 0],
            ),
        ]);

        assert!(!target_score_visible_for(&row_map));

        row_map
            .get_mut(RowId::ActionOnMissedTarget)
            .unwrap()
            .selected_choice_index[P1] = 1;
        assert!(target_score_visible_for(&row_map));

        row_map
            .get_mut(RowId::ActionOnMissedTarget)
            .unwrap()
            .selected_choice_index[P1] = 0;
        row_map
            .get_mut(RowId::MiniIndicator)
            .unwrap()
            .selected_choice_index[P1] = 5;
        assert!(target_score_visible_for(&row_map));
    }

    #[test]
    fn mini_indicator_style_rows_follow_indicator_mode() {
        ensure_i18n();
        let mut row_map = test_row_map(vec![
            test_row(
                RowId::MiniIndicator,
                lookup_key("PlayerOptions", "MiniIndicator"),
                &[
                    "None",
                    "Subtractive",
                    "Predictive",
                    "Pace",
                    "Rival",
                    "Pacemaker",
                    "StreamProg",
                ],
                [0, 0],
            ),
            test_row(
                RowId::IndicatorScoreType,
                lookup_key("PlayerOptions", "IndicatorScoreType"),
                &["ITG", "EX", "H.EX"],
                [0, 0],
            ),
            test_row(
                RowId::MiniIndicatorSubtractiveDisplay,
                lookup_key("PlayerOptions", "MiniIndicatorSubtractiveDisplay"),
                &["Percent", "Points"],
                [0, 0],
            ),
            test_row(
                RowId::MiniIndicatorSize,
                lookup_key("PlayerOptions", "MiniIndicatorSize"),
                &["Default", "Large"],
                [0, 0],
            ),
            test_row(
                RowId::MiniIndicatorColor,
                lookup_key("PlayerOptions", "MiniIndicatorColor"),
                &["Default", "Detailed", "Combo"],
                [0, 0],
            ),
            test_row(
                RowId::MiniIndicatorPosition,
                lookup_key("PlayerOptions", "MiniIndicatorPosition"),
                &["Default", "Under Up Arrow"],
                [0, 0],
            ),
        ]);

        assert!(!row_id_visible_for(&row_map, RowId::IndicatorScoreType));
        assert!(!row_id_visible_for(
            &row_map,
            RowId::MiniIndicatorSubtractiveDisplay
        ));
        assert!(!row_id_visible_for(&row_map, RowId::MiniIndicatorSize));
        assert!(!row_id_visible_for(&row_map, RowId::MiniIndicatorColor));
        assert!(!row_id_visible_for(&row_map, RowId::MiniIndicatorPosition));

        row_map
            .get_mut(RowId::MiniIndicator)
            .unwrap()
            .selected_choice_index[P1] = 1;
        assert!(row_id_visible_for(&row_map, RowId::IndicatorScoreType));
        assert!(row_id_visible_for(
            &row_map,
            RowId::MiniIndicatorSubtractiveDisplay
        ));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorSize));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorColor));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorPosition));

        row_map
            .get_mut(RowId::MiniIndicator)
            .unwrap()
            .selected_choice_index[P1] = 4;
        assert!(row_id_visible_for(&row_map, RowId::IndicatorScoreType));
        assert!(!row_id_visible_for(
            &row_map,
            RowId::MiniIndicatorSubtractiveDisplay
        ));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorSize));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorColor));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorPosition));

        row_map
            .get_mut(RowId::MiniIndicator)
            .unwrap()
            .selected_choice_index[P1] = 6;
        assert!(!row_id_visible_for(&row_map, RowId::IndicatorScoreType));
        assert!(!row_id_visible_for(
            &row_map,
            RowId::MiniIndicatorSubtractiveDisplay
        ));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorSize));
        assert!(!row_id_visible_for(&row_map, RowId::MiniIndicatorColor));
        assert!(row_id_visible_for(&row_map, RowId::MiniIndicatorPosition));
    }

    #[test]
    fn early_dw_options_hide_until_rescore_early_hits_is_active() {
        ensure_i18n();
        let mut row_map = test_row_map(vec![
            test_row(
                RowId::RescoreEarlyHits,
                lookup_key("PlayerOptions", "RescoreEarlyHits"),
                &["No", "Yes"],
                [0, 0],
            ),
            test_row(
                RowId::EarlyDecentWayOffOptions,
                lookup_key("PlayerOptions", "EarlyDecentWayOffOptions"),
                &["Hide Judgments", "Hide Flash"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        row_map
            .get_mut(RowId::RescoreEarlyHits)
            .unwrap()
            .selected_choice_index[P1] = 1;
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    #[test]
    fn tap_explosion_options_hide_when_skin_is_none() {
        ensure_i18n();
        let mut row_map = test_row_map(vec![
            test_row(
                RowId::TapExplosionSkin,
                lookup_key("PlayerOptions", "TapExplosionSkin"),
                &["Same as NoteSkin", "None", "default"],
                [1, 1],
            ),
            test_row(
                RowId::TapExplosionOptions,
                lookup_key("PlayerOptions", "TapExplosionOptions"),
                &[
                    "Fantastics",
                    "Excellents",
                    "Greats",
                    "Decents",
                    "Way Offs",
                    "Misses",
                    "Held",
                    "Holding",
                ],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        row_map
            .get_mut(RowId::TapExplosionSkin)
            .unwrap()
            .selected_choice_index[P1] = 0;
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    #[test]
    fn fa_plus_window_options_hide_until_window_is_active() {
        ensure_i18n();
        let row_map = test_row_map(vec![
            test_row(
                RowId::FAPlusOptions,
                lookup_key("PlayerOptions", "FAPlusOptions"),
                &["Window", "EX", "HardEX", "Pane"],
                [0, 0],
            ),
            test_row(
                RowId::FAPlusWindowOptions,
                lookup_key("PlayerOptions", "FAPlusWindowOptions"),
                &["Blue10", "Split"],
                [0, 0],
            ),
        ]);
        let visibility = row_visibility(
            &row_map,
            [true, false],
            [PlayerOptionMasks::default(), PlayerOptionMasks::default()],
            false,
        );
        assert!(!is_row_visible(&row_map, 1, visibility));

        let visibility = row_visibility(
            &row_map,
            [true, false],
            [
                PlayerOptionMasks {
                    fa_plus: FaPlusMask::WINDOW,
                    ..Default::default()
                },
                PlayerOptionMasks::default(),
            ],
            false,
        );
        assert!(is_row_visible(&row_map, 1, visibility));
    }

    #[test]
    fn init_active_masks_accumulate_across_panes() {
        // Regression: apply_profile_defaults gates 8 of its 17 returned masks
        // (Scroll, Insert, Remove, Holds, Accel, Effect, Appearance, EarlyDw)
        // on the corresponding row being present in the passed row_map. Those
        // rows live on the Advanced/Uncommon panes, so init() must call the
        // function on all three pane row_maps and OR the resulting masks.
        // Otherwise persisted profile state for those rows is silently lost
        // the moment the user toggles any choice on those rows.
        ensure_i18n();
        let mut profile = PlayerOptionsData::default();
        profile.scroll_option = ScrollOption::Reverse.union(ScrollOption::Cross);

        let mut main_rows = test_row_map(vec![test_row(
            RowId::Exit,
            lookup_key("PlayerOptions", "Exit"),
            &["Exit"],
            [0, 0],
        )]);
        let scroll_binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| {
                    use deadsync_profile::ScrollOption;
                    let mut bits = ScrollMask::empty();
                    if p.scroll_option.contains(ScrollOption::Reverse) {
                        bits.insert(ScrollMask::from_bits_retain(1 << 0));
                    }
                    if p.scroll_option.contains(ScrollOption::Split) {
                        bits.insert(ScrollMask::from_bits_retain(1 << 1));
                    }
                    if p.scroll_option.contains(ScrollOption::Alternate) {
                        bits.insert(ScrollMask::from_bits_retain(1 << 2));
                    }
                    if p.scroll_option.contains(ScrollOption::Cross) {
                        bits.insert(ScrollMask::from_bits_retain(1 << 3));
                    }
                    if p.scroll_option.contains(ScrollOption::Centered) {
                        bits.insert(ScrollMask::from_bits_retain(1 << 4));
                    }
                    u32::from(bits.bits())
                },
                get_active: |m| u32::from(m.scroll.bits()),
                set_active: |m, b| {
                    m.scroll = ScrollMask::from_bits_retain(b as u8);
                },
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: TEST_WRITEBACK,
        };
        let mut advanced_rows = test_row_map(vec![test_bitmask_row(
            RowId::Scroll,
            lookup_key("PlayerOptions", "Scroll"),
            &["Reverse", "Split", "Alternate", "Cross", "Centered"],
            scroll_binding,
        )]);
        let mut uncommon_rows = test_row_map(vec![test_row(
            RowId::Exit,
            lookup_key("PlayerOptions", "Exit"),
            &["Exit"],
            [0, 0],
        )]);

        let mut main = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut main_rows, &profile, P1, &mut main);
        // Main alone: Scroll row absent, mask comes back empty (the bug source).
        assert_eq!(main.scroll, ScrollMask::empty());

        // Accumulated across all three panes (the fix): Reverse + Cross preserved.
        let mut combined = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut main_rows, &profile, P1, &mut combined);
        panes::apply_profile_defaults(&mut advanced_rows, &profile, P1, &mut combined);
        panes::apply_profile_defaults(&mut uncommon_rows, &profile, P1, &mut combined);
        assert!(
            combined.scroll.contains(ScrollMask::REVERSE),
            "Reverse bit preserved after in-place accumulation"
        );
        assert!(
            combined.scroll.contains(ScrollMask::CROSS),
            "Cross bit preserved after in-place accumulation"
        );
    }

    /// Regression guard: bitmask rows initialise their cursor to the
    /// position of the first active bit. If a future refactor moves mask
    /// init out of `apply_profile_defaults` (e.g. into a
    /// `BitmaskBinding`-driven table), this behaviour must be preserved.
    #[test]
    fn init_bitmask_row_cursor_starts_at_first_active_bit() {
        ensure_i18n();
        let mut profile = PlayerOptionsData::default();
        // Only the second Hide bit (BACKGROUND, 1 << 1) — cursor must land on
        // choice index 1, not 0.
        profile.hide_targets = false;
        profile.hide_song_bg = true;

        let hide_binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| {
                    let mut bits = HideMask::empty();
                    if p.hide_targets {
                        bits.insert(HideMask::TARGETS);
                    }
                    if p.hide_song_bg {
                        bits.insert(HideMask::BACKGROUND);
                    }
                    if p.hide_combo {
                        bits.insert(HideMask::COMBO);
                    }
                    if p.hide_lifebar {
                        bits.insert(HideMask::LIFE);
                    }
                    if p.hide_score {
                        bits.insert(HideMask::SCORE);
                    }
                    if p.hide_danger {
                        bits.insert(HideMask::DANGER);
                    }
                    if p.hide_combo_explosions {
                        bits.insert(HideMask::COMBO_EXPLOSIONS);
                    }
                    u32::from(bits.bits())
                },
                get_active: |m| u32::from(m.hide.bits()),
                set_active: |m, b| {
                    m.hide = HideMask::from_bits_retain(b as u8);
                },
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: TEST_WRITEBACK,
        };
        let mut hide_rows = test_row_map(vec![test_bitmask_row(
            RowId::Hide,
            lookup_key("PlayerOptions", "Hide"),
            &[
                "Targets", "BG", "Combo", "Life", "Score", "Danger", "ComboExp",
            ],
            hide_binding,
        )]);

        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut hide_rows, &profile, P1, &mut masks);

        assert_eq!(
            masks.hide,
            HideMask::BACKGROUND,
            "only BACKGROUND bit should be active",
        );
        let row = hide_rows.get(RowId::Hide).expect("Hide row present");
        assert_eq!(
            row.selected_choice_index[P1], 1,
            "cursor must start at the first active bit (BACKGROUND = index 1)",
        );
    }

    /// Regression guard: `FAPlusOptions` is the lone bitmask row whose
    /// cursor always starts at 0, regardless of which bits are active. Any
    /// data-driven mask-init scheme must preserve this Fixed(0) policy.
    #[test]
    fn init_fa_plus_options_cursor_always_zero() {
        ensure_i18n();
        let mut profile = PlayerOptionsData::default();
        // Activate only the second FA+ bit (EX_SCORE = 1 << 1). Under the
        // generic FirstActiveBit policy the cursor would land on 1; FAPlus
        // pins it to 0.
        profile.show_fa_plus_window = false;
        profile.show_ex_score = true;

        let fa_plus_binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| {
                    let mut bits = FaPlusMask::empty();
                    if p.show_fa_plus_window {
                        bits.insert(FaPlusMask::WINDOW);
                    }
                    if p.show_ex_score {
                        bits.insert(FaPlusMask::EX_SCORE);
                    }
                    if p.show_hard_ex_score {
                        bits.insert(FaPlusMask::HARD_EX_SCORE);
                    }
                    if p.show_fa_plus_pane {
                        bits.insert(FaPlusMask::PANE);
                    }
                    if p.fa_plus_10ms_blue_window {
                        bits.insert(FaPlusMask::BLUE_WINDOW_10MS);
                    }
                    if p.split_15_10ms {
                        bits.insert(FaPlusMask::SPLIT_15_10MS);
                    }
                    u32::from(bits.bits())
                },
                get_active: |m| u32::from(m.fa_plus.bits()),
                set_active: |m, b| {
                    m.fa_plus = FaPlusMask::from_bits_retain(b as u8);
                },
                cursor: CursorInit::Fixed(0),
            },
            writeback: TEST_WRITEBACK,
        };
        let mut fa_plus_rows = test_row_map(vec![test_bitmask_row(
            RowId::FAPlusOptions,
            lookup_key("PlayerOptions", "FAPlusOptions"),
            &["Window", "EX", "HardEX", "Pane"],
            fa_plus_binding,
        )]);

        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut fa_plus_rows, &profile, P1, &mut masks);

        assert_eq!(
            masks.fa_plus,
            FaPlusMask::EX_SCORE,
            "only EX_SCORE bit should be active",
        );
        let row = fa_plus_rows
            .get(RowId::FAPlusOptions)
            .expect("FAPlusOptions row present");
        assert_eq!(
            row.selected_choice_index[P1], 0,
            "FAPlusOptions cursor must be pinned to 0 even when a non-first bit is active",
        );
    }

    /// Regression guard: `GameplayExtrasMore` is a derived mask with no
    /// constructed Row. Its bits are populated as a side effect of the
    /// `GameplayExtras` profile processing (`column_cues` contributes to
    /// BOTH masks). A row-driven mask registry must explicitly handle this
    /// derivation.
    #[test]
    fn init_gameplay_extras_more_derived_from_sibling_profile_fields() {
        ensure_i18n();
        let mut profile = PlayerOptionsData::default();
        profile.column_cues = true;
        profile.live_timing_stats = true;
        profile.display_scorebox = true;

        // No GameplayExtrasMore row exists (orphan; see the
        // `every_row_id_is_constructed_by_some_pane` test) — we still expect
        // the derived mask bits to be populated.
        let gameplay_extras_binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| {
                    let mut bits = GameplayExtrasMask::empty();
                    if p.column_flash_on_miss {
                        bits.insert(GameplayExtrasMask::FLASH_COLUMN_FOR_MISS);
                    }
                    if p.nps_graph_at_top {
                        bits.insert(GameplayExtrasMask::DENSITY_GRAPH_AT_TOP);
                    }
                    if p.column_cues {
                        bits.insert(GameplayExtrasMask::COLUMN_CUES);
                    }
                    if p.live_timing_stats {
                        bits.insert(GameplayExtrasMask::LIVE_TIMING_STATS);
                    }
                    if p.display_scorebox {
                        bits.insert(GameplayExtrasMask::DISPLAY_SCOREBOX);
                    }
                    u32::from(bits.bits())
                },
                get_active: |m| u32::from(m.gameplay_extras.bits()),
                set_active: |m, b| {
                    m.gameplay_extras = GameplayExtrasMask::from_bits_retain(b as u16);
                },
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: TEST_WRITEBACK,
        };
        let mut rows = test_row_map(vec![test_bitmask_row(
            RowId::GameplayExtras,
            lookup_key("PlayerOptions", "GameplayExtras"),
            &[
                "FlashMiss",
                "DensityTop",
                "ColumnCues",
                "LiveTiming",
                "DisplayScorebox",
            ],
            gameplay_extras_binding,
        )]);

        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut rows, &profile, P1, &mut masks);

        assert!(
            masks
                .gameplay_extras
                .contains(GameplayExtrasMask::COLUMN_CUES),
            "GameplayExtras COLUMN_CUES bit set from profile",
        );
        assert!(
            masks
                .gameplay_extras
                .contains(GameplayExtrasMask::LIVE_TIMING_STATS),
            "GameplayExtras LIVE_TIMING_STATS bit set from profile",
        );
        assert!(
            masks
                .gameplay_extras
                .contains(GameplayExtrasMask::DISPLAY_SCOREBOX),
            "GameplayExtras DISPLAY_SCOREBOX bit set from profile",
        );
        assert!(
            masks
                .gameplay_extras_more
                .contains(GameplayExtrasMoreMask::COLUMN_CUES),
            "derived GameplayExtrasMore COLUMN_CUES bit set from sibling profile field",
        );
        assert!(
            masks
                .gameplay_extras_more
                .contains(GameplayExtrasMoreMask::DISPLAY_SCOREBOX),
            "derived GameplayExtrasMore DISPLAY_SCOREBOX bit set from sibling profile field",
        );
    }

    #[test]
    fn hud_offset_choices_cover_full_range() {
        let choices = hud_offset_choices();
        assert_eq!(choices.first().map(String::as_str), Some("-250"));
        assert_eq!(
            choices.get(HUD_OFFSET_ZERO_INDEX).map(String::as_str),
            Some("0")
        );
        assert_eq!(choices.last().map(String::as_str), Some("250"));
        assert_eq!(choices.len() as i32, HUD_OFFSET_MAX - HUD_OFFSET_MIN + 1);
    }

    #[test]
    fn held_arcade_start_keeps_advancing_rows() {
        ensure_i18n();
        let song = test_song();

        let mut asset_manager = AssetManager::<()>::new();
        register_test_fonts(&mut asset_manager);

        let mut state = super::init(
            song,
            [0; 2],
            [0; 2],
            1,
            Screen::SelectMusic,
            None,
            test_noteskin_catalog(),
            deadsync_theme::views::SmxGifCatalogView::default(),
            super::HeartRateDevicesView::default(),
            test_init_view(),
        );
        super::super::prepare_presentation(&mut state, &asset_manager);
        let active = session_active_players(&state);
        let first_row = state.pane().selected_row[P1];
        assert!(handle_arcade_start_event(&mut state, &asset_manager, active, P1).is_none());
        let second_row = state.pane().selected_row[P1];
        assert!(second_row > first_row);

        on_start_press(&mut state, P1);
        assert!(
            repeat_held_arcade_start(
                &mut state,
                &asset_manager,
                active,
                P1,
                (NAV_INITIAL_HOLD_DELAY + Duration::from_millis(1)).as_secs_f32(),
            )
            .is_none()
        );
        assert!(state.pane().selected_row[P1] > second_row);
    }

    #[test]
    fn held_arcade_start_stops_at_exit_row() {
        ensure_i18n();
        let song = test_song();

        let mut asset_manager = AssetManager::<()>::new();
        register_test_fonts(&mut asset_manager);

        let mut state = super::init(
            song,
            [0; 2],
            [0; 2],
            1,
            Screen::SelectMusic,
            None,
            test_noteskin_catalog(),
            deadsync_theme::views::SmxGifCatalogView::default(),
            super::HeartRateDevicesView::default(),
            test_init_view(),
        );
        let active = session_active_players(&state);
        let last_row = state.pane().row_map.len().saturating_sub(1);
        state.pane_mut().selected_row[P1] = last_row;
        state.pane_mut().prev_selected_row[P1] = last_row;

        on_start_press(&mut state, P1);
        assert!(
            repeat_held_arcade_start(
                &mut state,
                &asset_manager,
                active,
                P1,
                (NAV_INITIAL_HOLD_DELAY + Duration::from_millis(1)).as_secs_f32(),
            )
            .is_none()
        );
        assert_eq!(state.pane().selected_row[P1], last_row);
    }

    fn setup_state() -> (super::State, AssetManager) {
        setup_state_with(test_init_view())
    }

    #[test]
    fn tournament_mode_hides_step_stats_and_limits_fa_plus_choices() {
        ensure_i18n();
        let mut view = test_init_view();
        view.policy.tournament_mode = true;
        let (mut state, _) = setup_state_with(view);
        super::super::apply_pane(&mut state, OptionsPane::Advanced);

        let pane = state.pane();
        let stats_row_idx = pane
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::DataVisualizations)
            .expect("Step Statistics row present in the advanced row map");
        let visibility = super::super::row_visibility(
            &pane.row_map,
            state.active,
            state.option_masks,
            state.policy,
        );
        assert!(!is_row_visible(&pane.row_map, stats_row_idx, visibility));

        let fa_plus = pane
            .row_map
            .get(RowId::FAPlusOptions)
            .expect("FA+ Options row present");
        assert_eq!(fa_plus.choices.len(), 1);
        assert_eq!(
            fa_plus.choices[0].as_ref(),
            crate::i18n::tr("PlayerOptions", "FAPlusOptionsDisplayFAPlusWindow").as_ref()
        );
    }

    fn setup_state_with(
        init_view: crate::views::PlayerOptionsInitView,
    ) -> (super::State, AssetManager) {
        let song = test_song();
        let mut asset_manager = AssetManager::<()>::new();
        register_test_fonts(&mut asset_manager);
        let state = super::init(
            song,
            [0; 2],
            [0; 2],
            1,
            Screen::SelectMusic,
            None,
            test_noteskin_catalog(),
            deadsync_theme::views::SmxGifCatalogView::default(),
            super::HeartRateDevicesView::default(),
            init_view,
        );
        (state, asset_manager)
    }

    fn setup_versus_state() -> (super::State, AssetManager) {
        let song = test_song();
        let mut asset_manager = AssetManager::<()>::new();
        register_test_fonts(&mut asset_manager);
        let state = super::init(
            song,
            [0; 2],
            [0; 2],
            1,
            Screen::SelectMusic,
            None,
            test_noteskin_catalog(),
            deadsync_theme::views::SmxGifCatalogView::default(),
            super::HeartRateDevicesView::default(),
            test_init_view_for(PlayStyle::Versus, PlayerSide::P1, [true, true]),
        );
        (state, asset_manager)
    }

    #[test]
    fn workshop_choices_restore_and_persist_independently_across_panes() {
        use super::super::{choice, pack_options, search};
        use deadsync_noteskin::pack::{Choice, InstalledPack, Manifest, Skin};
        use deadsync_profile::NoteSkin;
        ensure_i18n();
        let (mut state, asset_manager) = setup_versus_state();
        let packs = [InstalledPack {
            root: PathBuf::from("sample-pack"),
            fingerprint: "fixture".into(),
            manifest: Manifest {
                schema: 1,
                id: "sample".into(),
                version: "1".into(),
                source: "fixture".into(),
                skins: ["sample-cel", "sample-metal"]
                    .into_iter()
                    .map(|id| Skin {
                        id: id.into(),
                        base: id.into(),
                        preview: format!("{id}.png"),
                        options: ["arrows", "mines", "receptors", "tap_explosions"]
                            .into_iter()
                            .flat_map(|slot| {
                                ["base", "blue", "red"].into_iter().enumerate().map(
                                    move |(index, id)| Choice {
                                        slot: slot.into(),
                                        id: id.into(),
                                        label: id.into(),
                                        cell: index as u16,
                                        files: Vec::new(),
                                        metrics: Vec::new(),
                                    },
                                )
                            })
                            .collect(),
                    })
                    .collect(),
            },
        }];
        state.pack_menu = pack_options::PackMenu::new(&packs);
        for pane in &mut state.panes {
            if let Some(row) = pane.row_map.get_mut(RowId::NoteSkin) {
                row.replace_choices(["default", "cel", "sample-cel", "sample-metal"]);
            }
        }
        state.pack_menu.add_rows(
            &mut state.panes[OptionsPane::Display.index()].row_map,
            &state.player_options,
        );
        state.row_titles = std::array::from_fn(|index| {
            super::super::compile_row_titles(&state.panes[index].row_map, crate::i18n::revision())
        });
        state.player_options[P1].noteskin = NoteSkin::new("sample-cel?arrows=blue");
        state.player_options[P2].noteskin = NoteSkin::new("sample-metal?arrows=red");
        for player in [P1, P2] {
            deadsync_profile::migrate_noteskin_parts(&mut state.player_options[player]);
            pack_options::sync_player(&mut state, player);
        }
        assert!(
            state.panes[OptionsPane::Main.index()]
                .row_map
                .get(RowId::SkinArrows)
                .is_none()
        );
        choice::apply_pane(&mut state, OptionsPane::Display);
        for id in [
            RowId::MineSkin,
            RowId::ReceptorSkin,
            RowId::TapExplosionSkin,
        ] {
            assert_eq!(
                state
                    .pane()
                    .row_map
                    .display_order()
                    .iter()
                    .filter(|&&row| row == id)
                    .count(),
                1
            );
        }
        let p2 = state.player_options[P2].clone();
        super::super::prepare_presentation(&mut state, &asset_manager);
        let row = RowId::SkinArrows;
        state.pane_mut().selected_row[P1] = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == row)
            .unwrap();
        search::open_component(&mut state, P1, row);
        search::add_text(&mut state, "sample metal red");
        let search::SettingSearchState::Open(open) = &state.search else {
            panic!("component picker is open")
        };
        assert_eq!(open.matches[0].label.as_ref(), "sample metal / red");
        let mut cold = Vec::new();
        assert!(!super::super::render::draw_live_preview(
            &mut cold,
            &state,
            "sample-metal?arrows=red",
            0,
            [100.0; 2],
            18.0,
            1.0,
            102
        ));
        assert!(
            cold.is_empty(),
            "a cold preview must not show an untransformed atlas arrow"
        );
        super::get_actors(&state, &asset_manager);
        let mut requests = Vec::new();
        super::super::take_noteskin_preview_requests(&mut state, &mut requests);
        assert_eq!(requests[0].name.as_ref(), "sample-metal?arrows=red");
        assert_eq!(
            requests[0].priority,
            super::super::NoteskinPreviewPriority::Focused
        );
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Enter)),
            None,
            false,
        );
        assert!(!state.search.is_open());
        assert_eq!(
            state.player_options[P1]
                .arrow_noteskin
                .as_ref()
                .unwrap()
                .as_str(),
            "sample-metal?arrows=red"
        );
        assert_eq!(state.player_options[P1].noteskin.as_str(), "sample-cel");
        assert_eq!(state.player_options[P2], p2);
        super::get_actors(&state, &asset_manager);
        super::super::take_noteskin_preview_requests(&mut state, &mut requests);
        assert_eq!(requests[0].name.as_ref(), "sample-metal?arrows=red");
        assert!(
            requests
                .iter()
                .any(|request| request.priority == super::super::NoteskinPreviewPriority::Nearby),
            "cycling warms adjacent native choices"
        );

        // Changing the main skin leaves explicit component choices fixed.
        choice::apply_pane(&mut state, OptionsPane::Main);
        let row = RowId::NoteSkin;
        state.pane_mut().selected_row[P1] = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == row)
            .unwrap();
        choice::dispatch_behavior_delta(&mut state, P1, -1, super::super::NavWrap::Wrap);
        assert_eq!(state.player_options[P1].noteskin.as_str(), "cel");
        assert_eq!(
            state.player_options[P1]
                .arrow_noteskin
                .as_ref()
                .unwrap()
                .as_str(),
            "sample-metal?arrows=red"
        );
        choice::apply_pane(&mut state, OptionsPane::Display);
        let row = RowId::MineSkin;
        state.pane_mut().selected_row[P1] = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == row)
            .unwrap();
        search::open_component(&mut state, P1, row);
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::ArrowRight)),
            None,
            false,
        );
        let search::SettingSearchState::Open(open) = &state.search else {
            panic!("picker is open")
        };
        assert_eq!(
            open.selected_index, 8,
            "Right browses beyond the first page"
        );
        search::close(&mut state);
        let old = state.player_options[P1].clone();
        search::open_component(&mut state, P1, row);
        search::add_text(&mut state, "sample cel blue");
        search::close(&mut state);
        assert_eq!(
            state.player_options[P1], old,
            "cancel does not apply a highlighted choice"
        );
    }

    fn model_preview_skin() -> deadsync_assets::noteskin::Noteskin {
        use deadsync_assets::noteskin::{
            ModelMesh, ModelVertex, Noteskin, SpriteSource, test_model_slot,
        };
        // A triangle shared by materials with different texture dimensions.
        // Every layer must occupy the same screen coordinates after fitting.
        let model = Arc::new(ModelMesh {
            material: None,
            vertices: Arc::from(
                [[-32.0, -24.0, 0.0], [32.0, -24.0, 0.0], [0.0, 24.0, 0.0]].map(|pos| {
                    ModelVertex {
                        normal: [0.0; 3],
                        pos,
                        uv: [0.0; 2],
                        tex_matrix_scale: [1.0; 2],
                    }
                }),
            ),
            bounds: [-32.0, -24.0, 0.0, 32.0, 24.0, 0.0],
        });
        let layers: Arc<[_]> = [[32, 32], [64, 64], [512, 512], [64, 128]]
            .map(|source_size| {
                let mut slot = test_model_slot();
                slot.source_size = source_size;
                slot.def.size = source_size;
                slot.model = Some(Arc::clone(&model));
                slot
            })
            .into();
        let mine_layers: Arc<[_]> = (0..5)
            .map(|index| {
                let mut slot = test_model_slot();
                slot.model = Some(Arc::clone(&model));
                slot.model_draw.tint[3] = (index + 1) as f32 / 5.0;
                let SpriteSource::Atlas { texture_key, .. } =
                    Arc::get_mut(&mut slot.source).unwrap()
                else {
                    panic!("synthetic atlas")
                };
                *texture_key = Arc::from(format!("mine-{index}"));
                slot
            })
            .collect();
        Noteskin {
            notes: vec![layers[0].clone()],
            note_layers: vec![Arc::clone(&layers)],
            lift_note_layers: vec![Arc::from(&layers[..3])],
            receptor_off: Vec::new(),
            receptor_glow: Vec::new(),
            receptor_idle_glow_layers: Vec::new(),
            receptor_overlays: Vec::new(),
            receptor_off_reverse: Vec::new(),
            receptor_glow_reverse: Vec::new(),
            receptor_idle_glow_reverse: Vec::new(),
            receptor_step_behaviors: Vec::new(),
            mines: vec![Some(mine_layers[0].clone())],
            mine_fill_slots: Vec::new(),
            mine_layers: vec![Arc::clone(&mine_layers)],
            column_xs: vec![0],
            tap_explosions: Default::default(),
            tap_explosions_by_col: Vec::new(),
            mine_hit_explosion: None,
            receptor_glow_behavior: Default::default(),
            receptor_idle_glow: deadsync_noteskin::ReceptorIdleGlow::None,
            receptor_pulse: Default::default(),
            hold_let_go_gray_percent: 0.25,
            hold_columns: Vec::new(),
            roll_columns: Vec::new(),
            hold: Default::default(),
            roll: Default::default(),
            custom_parts: Default::default(),
            note_display_metrics: Default::default(),
        }
    }

    #[test]
    fn receptor_previews_face_their_columns() {
        use deadlib_present::actors::Actor;
        use deadsync_noteskin::runtime::ReceptorOverlay;
        ensure_i18n();
        let (mut state, _) = setup_state();
        for (rotation, expected) in [
            (90, [-1.0, 0.0]),
            (0, [0.0, -1.0]),
            (180, [0.0, 1.0]),
            (-90, [1.0, 0.0]),
        ] {
            let mut skin = model_preview_skin();
            let mut slot = skin.mine_layers[0][0].clone();
            slot.model = None;
            slot.set_rotation_deg(rotation);
            slot.model_draw.tint = [1.0; 4];
            skin.receptor_off = vec![slot.clone()];
            skin.receptor_idle_glow_layers = vec![Some(slot.clone())];
            skin.receptor_idle_glow = deadsync_noteskin::ReceptorIdleGlow::ActorEffect;
            skin.receptor_overlays = vec![Arc::from([ReceptorOverlay {
                before_target: false,
                slot,
                reverse: Default::default(),
            }])];
            state
                .noteskin
                .cache
                .insert("direction-fixture".into(), Arc::new(skin));
            let mut actors = Vec::new();
            assert!(super::super::render::draw_live_preview(
                &mut actors,
                &state,
                "direction-fixture",
                1,
                [100.0; 2],
                32.0,
                1.0,
                102
            ));
            assert_eq!(actors.len(), 3, "target, idle, and overlay");
            for actor in actors {
                let Actor::Sprite { rot_z_deg, .. } = actor else {
                    panic!("receptor sprite");
                };
                let tip = deadlib_math::Mat2::from_angle(rot_z_deg.to_radians()) * deadlib_math::Vec2::NEG_Y;
                assert!((tip - deadlib_math::Vec2::from(expected)).length() < 1e-6);
            }
        }
    }

    fn mine_depth_skin() -> deadsync_assets::noteskin::Noteskin {
        use deadsync_assets::noteskin::{ModelMesh, ModelVertex};
        let mut skin = model_preview_skin();
        // Pixel-space geometry: a raised black prong, submitted before its body.
        // Unit-depth quads miss the default menu camera's clipping regression.
        let layers = [
            ([-5.0, 12.0, 5.0, 30.0], 7.0),
            ([-24.0, -24.0, 24.0, 24.0], 3.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, ([left, bottom, right, top], depth))| {
            let mut slot = skin.mine_layers[0][index].clone();
            slot.model_draw.tint = if index == 0 {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0, 1.0]
            };
            slot.model = Some(Arc::new(ModelMesh {
                material: None,
                vertices: [
                    [left, bottom],
                    [right, bottom],
                    [right, top],
                    [left, bottom],
                    [right, top],
                    [left, top],
                ]
                .map(|[x, y]| ModelVertex {
                    normal: [0.0, 0.0, 1.0],
                    pos: [x, y, depth],
                    uv: [0.5; 2],
                    tex_matrix_scale: [1.0; 2],
                })
                .into(),
                bounds: [-32.0, -32.0, -8.0, 32.0, 32.0, 8.0],
            }));
            slot
        })
        .collect::<Vec<_>>();
        skin.mine_layers = vec![layers.into()];
        skin
    }

    #[test]
    fn mine_preview_depth_fits_camera() {
        use deadlib_present::{actors::Actor, space::Metrics};
        ensure_i18n();
        let (mut state, _) = setup_state();
        state
            .noteskin
            .cache
            .insert("depth-fixture".into(), Arc::new(mine_depth_skin()));
        let projection = Metrics::centered(200.0, 200.0).projection();
        for size in [18.0, 32.0, 64.0, 128.0] {
            for angle in [0.0, 30.0, 90.0, 270.0] {
                let skin = Arc::make_mut(state.noteskin.cache.get_mut("depth-fixture").unwrap());
                for slot in Arc::make_mut(&mut skin.mine_layers[0]) {
                    slot.model_draw.rot[2] = angle;
                }
                let mut actors = Vec::new();
                assert!(super::super::render::draw_live_preview(
                    &mut actors,
                    &state,
                    "depth-fixture",
                    8,
                    [100.0; 2],
                    size,
                    1.0,
                    102,
                ));
                assert_preview_bounds(&actors, "depth-fixture", size);
                let mut depths = Vec::new();
                for actor in &actors {
                    let Actor::TexturedMesh {
                        vertices,
                        local_transform,
                        ..
                    } = actor
                    else {
                        panic!("mine mesh");
                    };
                    for vertex in vertices.iter() {
                        let p = projection
                            * *local_transform
                            * deadlib_math::Vec3::from(vertex.pos).extend(1.0);
                        assert!(
                            p.z.abs() <= p.w,
                            "size={size}, angle={angle}: clipped depth {p:?}"
                        );
                    }
                    depths.push(
                        (projection * *local_transform)
                            .project_point3(deadlib_math::Vec3::from(vertices[0].pos))
                            .z,
                    );
                }
                assert!(
                    depths[0] < depths[1],
                    "the prong must stay closer than the body"
                );
            }
        }
    }

    #[cfg(all(
        target_os = "windows",
        not(target_pointer_width = "32"),
        not(target_vendor = "win7")
    ))]
    #[test]
    #[ignore = "requires graphics devices and a window system"]
    fn mine_preview_depth_pixels() {
        use deadlib_present::{
            actors::Actor,
            compose, font,
            space::Metrics,
            texture::{TextureContext, TextureMeta},
        };
        use deadlib_render::{BackendType, PresentModePolicy, SamplerDesc, TextureHandleMap};
        use winit::platform::windows::EventLoopBuilderExtWindows;
        struct WhiteTexture;
        impl TextureContext for WhiteTexture {
            fn texture_registry_generation(&self) -> u64 {
                1
            }
            fn texture_dims(&self, _: &str) -> Option<TextureMeta> {
                Some(TextureMeta { w: 64, h: 64 })
            }
            fn sprite_sheet_dims(&self, _: &str) -> (u32, u32) {
                (1, 1)
            }
            fn texture_handle(&self, _: &str) -> u64 {
                1
            }
        }
        ensure_i18n();
        let (mut state, _) = setup_state();
        state
            .noteskin
            .cache
            .insert("depth-fixture".into(), Arc::new(mine_depth_skin()));
        let event_loop = winit::event_loop::EventLoop::builder()
            .with_any_thread(true)
            .build()
            .unwrap();
        let metrics = Metrics::centered(200.0, 200.0);
        for kind in [
            BackendType::VulkanWgpu,
            BackendType::OpenGL,
            BackendType::Vulkan,
        ] {
            #[expect(deprecated, reason = "hidden GPU fixture needs no event dispatch")]
            let window = Arc::new(
                event_loop
                    .create_window(
                        winit::window::Window::default_attributes()
                            .with_visible(false)
                            .with_inner_size(winit::dpi::PhysicalSize::new(400, 400)),
                    )
                    .unwrap(),
            );
            let mut backend = deadlib_render::create_backend(
                kind,
                window,
                metrics.projection(),
                false,
                PresentModePolicy::Immediate,
                false,
                true,
            )
            .unwrap();
            let mut textures = TextureHandleMap::default();
            textures.insert(
                1,
                backend
                    .create_texture(
                        &deadlib_image::RgbaImage::from_pixel(1, 1, deadlib_image::Rgba([255; 4])),
                        SamplerDesc::default(),
                    )
                    .unwrap(),
            );
            for size in [18.0, 32.0, 64.0, 128.0] {
                for angle in [0.0, 30.0, 90.0, 270.0] {
                    let skin =
                        Arc::make_mut(state.noteskin.cache.get_mut("depth-fixture").unwrap());
                    for slot in Arc::make_mut(&mut skin.mine_layers[0]) {
                        slot.model_draw.rot[2] = angle;
                    }
                    let mut actors = Vec::new();
                    assert!(super::super::render::draw_live_preview(
                        &mut actors,
                        &state,
                        "depth-fixture",
                        8,
                        [100.0; 2],
                        size,
                        1.0,
                        102
                    ));
                    let frame = compose::build_screen_with_texture_context(
                        &actors,
                        [0.3, 0.3, 0.3, 1.0],
                        &metrics,
                        &font::FontMap::default(),
                        0.0,
                        &WhiteTexture,
                    );
                    backend.request_screenshot();
                    backend.draw(&frame, &textures, false).unwrap();
                    let image = backend.capture_frame().unwrap();
                    for (index, point, expected) in [
                        (0, [0.0, 20.0, 7.0], [0, 0, 0]),
                        (0, [0.0, 28.0, 7.0], [0, 0, 0]),
                        (1, [0.0, 0.0, 3.0], [255, 0, 0]),
                    ] {
                        let Actor::TexturedMesh {
                            offset,
                            local_transform,
                            ..
                        } = &actors[index]
                        else {
                            panic!("mine mesh");
                        };
                        let pos = local_transform.project_point3(deadlib_math::Vec3::from(point));
                        let x = ((pos.x + offset[0]) * image.width() as f32 / 200.0) as u32;
                        let y = ((pos.y + offset[1]) * image.height() as f32 / 200.0) as u32;
                        assert_eq!(
                            image.get_pixel(x, y).0[..3],
                            expected,
                            "{kind}: size={size}, angle={angle}, sample={point:?}"
                        );
                    }
                }
            }
            drop(textures);
            backend.cleanup();
        }
    }

    #[test]
    fn model_previews_preserve_layers_and_quants() {
        use super::super::render;
        use deadlib_present::actors::Actor;
        use deadlib_render_core::BlendMode;
        use deadsync_assets::noteskin::{SpriteSource, test_model_slot};
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let skin = model_preview_skin();
        let layers = Arc::clone(&skin.note_layers[0]);
        let mine_layers = Arc::clone(&skin.mine_layers[0]);
        let textures = super::super::noteskins::preview_textures(&skin, 8);
        assert_eq!(textures.len(), 5);
        for (index, (key, model)) in textures.iter().enumerate() {
            assert_eq!(key.as_ref(), format!("mine-{index}"));
            assert!(*model);
        }
        state
            .noteskin
            .cache
            .insert("model-fixture".into(), Arc::new(skin));
        for (part, layer_count) in [(0, 4), (10, 3), (8, 5)] {
            for size in [18.0, 32.0] {
                let mut actors = Vec::new();
                render::draw_live_preview(
                    &mut actors,
                    &state,
                    "model-fixture",
                    part,
                    [100.0; 2],
                    size,
                    1.0,
                    102,
                );
                assert_eq!(actors.len(), layer_count);
                for (index, actor) in actors.iter().enumerate() {
                    let Actor::TexturedMesh {
                        local_transform,
                        vertices,
                        offset,
                        tint,
                        ..
                    } = actor
                    else {
                        panic!("preview must preserve its model layers")
                    };
                    if part == 8 {
                        assert_eq!(tint[3], (index + 1) as f32 / 5.0);
                    }
                    assert_eq!(vertices.len(), 3);
                    for vertex in vertices.iter() {
                        let point = local_transform.transform_point3(deadlib_math::Vec3::from(vertex.pos));
                        let expected = [
                            100.0 + vertex.pos[0] * size / 64.0,
                            100.0 - vertex.pos[1] * size / 64.0,
                        ];
                        assert!(
                            (point.x + offset[0] - expected[0]).abs() < 1e-5,
                            "part {part}: x"
                        );
                        assert!(
                            (point.y + offset[1] - expected[1]).abs() < 1e-5,
                            "part {part}: y"
                        );
                    }
                }
                assert_preview_bounds(&actors, "model-fixture", size);
            }
        }
        for angle in [30.0, 75.0, 150.0, 270.0] {
            let skin = Arc::make_mut(state.noteskin.cache.get_mut("model-fixture").unwrap());
            for slot in Arc::make_mut(&mut skin.mine_layers[0]) {
                slot.model_draw.rot[2] = angle;
            }
            for size in [18.0, 32.0] {
                let mut actors = Vec::new();
                assert!(render::draw_live_preview(
                    &mut actors,
                    &state,
                    "model-fixture",
                    8,
                    [100.0; 2],
                    size,
                    1.0,
                    102,
                ));
                assert_eq!(actors.len(), 5);
                for (index, actor) in actors.iter().enumerate() {
                    let Actor::TexturedMesh {
                        offset,
                        local_transform,
                        depth_test,
                        clear_depth,
                        clear_depth_after,
                        ..
                    } = actor
                    else {
                        panic!("mine model layer");
                    };
                    assert_eq!(*offset, [100.0; 2], "mine pivot at {angle} degrees");
                    assert!(*depth_test);
                    assert_eq!(*clear_depth, index == 0);
                    assert_eq!(*clear_depth_after, index + 1 == actors.len());
                    assert_eq!(
                        local_transform.project_point3(deadlib_math::Vec3::ZERO),
                        deadlib_math::Vec3::ZERO
                    );
                }
                assert_preview_bounds(&actors, "rotating-mine", size);
            }
        }
        let skin = Arc::make_mut(state.noteskin.cache.get_mut("model-fixture").unwrap());
        let mut receptors = mine_layers.to_vec();
        for slot in &mut receptors {
            slot.model = None;
            slot.def.rotation_deg = 90;
        }
        receptors[3].model_draw.blend_add = true;
        receptors[4].model_draw.visible = false;
        skin.receptor_off = vec![receptors[0].clone()];
        skin.receptor_idle_glow_layers = vec![Some(receptors[1].clone())];
        skin.receptor_glow = vec![Some(receptors[2].clone())];
        skin.receptor_idle_glow = deadsync_noteskin::ReceptorIdleGlow::ActorEffect;
        skin.receptor_overlays = vec![
            receptors[3..]
                .iter()
                .map(|slot| deadsync_noteskin::runtime::ReceptorOverlay {
                    before_target: false,
                    slot: slot.clone(),
                    reverse: Default::default(),
                })
                .collect(),
        ];
        assert_eq!(super::super::noteskins::preview_textures(skin, 1).len(), 5);
        let mut actors = Vec::new();
        render::draw_live_preview(
            &mut actors,
            &state,
            "model-fixture",
            1,
            [100.0; 2],
            32.0,
            0.5,
            102,
        );
        assert_eq!(actors.len(), 3, "base, idle flash, and visible overlay");
        for (actor, index) in actors.iter().zip([0, 1, 3]) {
            let Actor::Sprite {
                source,
                tint,
                blend,
                rot_z_deg,
                ..
            } = actor
            else {
                panic!("receptor sprite");
            };
            assert!(
                matches!(source, deadlib_present::actors::SpriteSource::Texture(key)
                if key.as_ref() == format!("mine-{index}"))
            );
            assert_eq!(tint[3], (index + 1) as f32 / 10.0);
            assert_eq!(*rot_z_deg, -90.0);
            assert_eq!(
                *blend,
                if index == 3 {
                    BlendMode::Add
                } else {
                    BlendMode::Alpha
                }
            );
        }
        state.player_options[P1].noteskin = deadsync_profile::NoteSkin::new("model-fixture");
        super::super::apply_pane(&mut state, OptionsPane::Display);
        super::super::prepare_presentation(&mut state, &asset_manager);
        for cols in [4, 8, 5, 10] {
            let skin = Arc::make_mut(state.noteskin.cache.get_mut("model-fixture").unwrap());
            skin.column_xs = vec![0; cols];
            skin.note_layers = (0..cols * deadsync_noteskin::NUM_QUANTIZATIONS)
                .map(|index| {
                    let col = index / deadsync_noteskin::NUM_QUANTIZATIONS;
                    let quant = index % deadsync_noteskin::NUM_QUANTIZATIONS;
                    let mut slots = layers.to_vec();
                    for (layer, slot) in slots.iter_mut().enumerate() {
                        slot.model_draw.tint[0] = quant as f32 / 8.0;
                        slot.source = test_model_slot().source;
                        let SpriteSource::Atlas { texture_key, .. } =
                            Arc::get_mut(&mut slot.source).unwrap()
                        else {
                            panic!("synthetic atlas")
                        };
                        *texture_key = Arc::from(format!("col{col}-quant{quant}-layer{layer}"));
                    }
                    Arc::from(slots)
                })
                .collect();
            let samples: &[(usize, usize)] = if matches!(cols, 5 | 10) {
                &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]
            } else {
                &[(0, 0), (1, 1), (2, 3), (3, 2)]
            };
            let requested = super::super::noteskin_preview_textures(skin, 1);
            let expected: Vec<_> = samples
                .iter()
                .flat_map(|(col, quant)| {
                    (0..4).map(move |layer| format!("col{col}-quant{quant}-layer{layer}"))
                })
                .collect();
            assert_eq!(requested.len(), expected.len());
            for key in &expected {
                assert!(
                    requested
                        .iter()
                        .any(|(actual, model)| actual.as_ref() == key && *model),
                    "missing preview texture {key} for {cols} columns"
                );
            }
            let actors = super::get_actors(&state, &asset_manager);
            let drawn: Vec<_> = actors
                .iter()
                .filter_map(|actor| {
                    if let Actor::TexturedMesh { texture, tint, .. } = actor {
                        Some((texture.texture_key().expect("asset mesh"), tint[0]))
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(
                drawn.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                drawn.iter().map(|(_, tint)| *tint).collect::<Vec<_>>(),
                samples
                    .iter()
                    .flat_map(|(_, quant)| [*quant as f32 / 8.0; 4])
                    .collect::<Vec<_>>()
            );
        }

        // Separate animated model images contain their own note-color strips.
        // Packing them into a 3x2 atlas must not change which color is sampled.
        let mut slot = layers[0].clone();
        slot.def.size = [256, 64];
        let texel_scale = [1.0 / 768.0, 1.0 / 128.0];
        slot.source = Arc::new(SpriteSource::Animated {
            texture_key: Arc::from("synthetic-model-frames"),
            tex_dims: (768, 128),
            texel_scale,
            frame_size: [256, 64],
            grid: (3, 2),
            frame_count: 6,
            frame_indices: None,
            rate: deadsync_noteskin::AnimationRate::FramesPerSecond(6.0),
            frame_durations: None,
            frame_timing: None,
            uv_cache: deadsync_noteskin::SpriteAnimatedUvCache::new(
                texel_scale,
                &slot.def,
                [256, 64],
                [3, 2],
                6,
                false,
            ),
            cached_handle: std::sync::atomic::AtomicU64::new(
                deadlib_render_core::INVALID_TEXTURE_HANDLE,
            ),
            cached_generation: std::sync::atomic::AtomicU64::new(u64::MAX),
            cached_actor_texture: std::sync::atomic::AtomicU64::new(0),
        });
        let skin = Arc::make_mut(state.noteskin.cache.get_mut("model-fixture").unwrap());
        skin.column_xs = vec![0; 4];
        skin.note_layers = vec![Arc::from([slot]); 4 * deadsync_noteskin::NUM_QUANTIZATIONS];
        let part = deadsync_noteskin::NoteAnimPart::Tap;
        let mut translate = skin.note_display_metrics.part_texture_translate(part);
        translate.note_color_spacing = [0.12, 0.0];
        skin.note_display_metrics.set_part_texture_translate(part, translate);
        for frame in 0..6 {
            state.preview_time = (frame as f32 + 0.25) / 6.0;
            let actors = super::get_actors(&state, &asset_manager);
            let meshes: Vec<_> = actors
                .iter()
                .filter_map(|actor| {
                    if let Actor::TexturedMesh {
                        texture,
                        uv_scale,
                        uv_offset,
                        ..
                    } = actor
                        && texture.texture_key().expect("asset mesh") == "synthetic-model-frames"
                    {
                        Some((uv_scale, uv_offset))
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(meshes.len(), 4);
            for ((scale, offset), quant) in meshes.into_iter().zip([0.0, 1.0, 3.0, 2.0]) {
                let expected = [
                    (frame % 3) as f32 / 3.0 + quant * 0.04,
                    (frame / 3) as f32 / 2.0,
                ];
                for axis in 0..2 {
                    assert!((scale[axis] - [1.0 / 3.0, 0.5][axis]).abs() < 1e-6);
                    assert!(
                        (offset[axis] - expected[axis]).abs() < 1e-6,
                        "frame {frame}, quant {quant}, axis {axis}"
                    );
                }
            }
        }
    }

    #[test]
    fn arrow_lift_previews_render_selected_layers() {
        use super::super::{NoteAnimPart, pack_options, render};
        use deadlib_present::actors::Actor;
        use deadsync_profile::NoteSkin;
        ensure_i18n();
        let (mut state, _) = setup_versus_state();
        for name in ["cel", "cyber", "metal", "default", "lambda"] {
            let skin = deadsync_assets::noteskin::load_itg_skin_cached(
                &deadsync_noteskin::Style {
                    num_cols: 4,
                    num_players: 1,
                },
                name,
            )
            .unwrap();
            state.noteskin.cache.insert(name.into(), Arc::clone(&skin));
            state.player_options[P1].noteskin = NoteSkin::new(name);
            state.player_options[P2].arrow_noteskin = Some(NoteSkin::new(name));
            state.player_options[P2].lift_noteskin = Some(NoteSkin::new(name));
            let rows = &mut state.panes[OptionsPane::Display.index()].row_map;
            rows.get_mut(RowId::NoteSkin)
                .unwrap()
                .replace_choices([name]);
            state.pack_menu.add_rows(rows, &state.player_options);
            for player in [P1, P2] {
                pack_options::sync_player(&mut state, player);
            }
            for (row, part, layers) in [
                (RowId::SkinArrows, NoteAnimPart::Tap, &skin.note_layers[0]),
                (
                    RowId::SkinLifts,
                    NoteAnimPart::Lift,
                    &skin.lift_note_layers[0],
                ),
            ] {
                // Inherited P1 and explicit P2 choices use the same component.
                for player in [P1, P2] {
                    let selected = state.pack_menu.preview(player, row).unwrap();
                    assert_eq!(selected.name.as_ref(), name);
                    assert_eq!(
                        selected.part,
                        if part == NoteAnimPart::Lift { 10 } else { 0 }
                    );
                }
                let mut first_frame = None;
                let mut animated = false;
                for time in [0.0, 0.17, 0.43, 0.79] {
                    state.preview_time = time;
                    state.preview_beat = time * 2.0;
                    for (choice, size) in [(0, 18.0), (1, 32.0)] {
                        let thumb = state
                            .pack_menu
                            .choice_thumb(&state, P1, row, choice)
                            .unwrap();
                        let mut actors = Vec::new();
                        render::draw_thumb(&mut actors, &state, &thumb, [100.0; 2], size, 1.0, 102);
                        assert_eq!(
                            actors.len(),
                            layers.len(),
                            "{name}: {part:?} keeps every layer"
                        );
                        assert!(!actors.is_empty());
                        for (actor, slot) in actors.iter().zip(layers.iter()) {
                            match actor {
                                Actor::TexturedMesh {
                                    texture, vertices, ..
                                } => {
                                    assert!(slot.model.is_some(), "{name}: {part:?}");
                                    assert!(!vertices.is_empty());
                                    assert_eq!(
                                        texture.texture_key().expect("asset mesh"),
                                        slot.texture_key()
                                    );
                                }
                                Actor::Sprite {
                                    source, rot_z_deg, ..
                                } => {
                                    assert!(
                                        slot.model.is_none(),
                                        "{name}: {part:?} must keep its mesh"
                                    );
                                    assert_eq!(source.texture_key(), Some(slot.texture_key()));
                                    let draw =
                                        slot.model_draw_at(state.preview_time, state.preview_beat);
                                    assert_eq!(
                                        *rot_z_deg,
                                        draw.rot[2] - slot.def.rotation_deg as f32,
                                        "{name}: preview preserves native column rotation"
                                    );
                                }
                                _ => panic!("unexpected note preview actor"),
                            }
                        }
                        assert_preview_bounds(&actors, name, size);
                        if choice == 0 {
                            let frame = format!("{actors:?}");
                            if let Some(first) = &first_frame {
                                animated |= first != &frame;
                            } else {
                                first_frame = Some(frame);
                            }
                        }
                    }
                }
                if name == "cyber" {
                    assert!(animated, "cyber {part:?} must advance its animation");
                }
            }
        }
    }

    fn check_mine_preview(state: &mut super::State, name: &str) {
        let mut first_frame = None;
        let mut animated = false;
        for time in [0.0, 0.17, 0.43, 0.79] {
            state.preview_time = time;
            state.preview_beat = time * 2.0;
            let mut actors = Vec::new();
            super::super::render::draw_live_preview(
                &mut actors,
                state,
                name,
                8,
                [100.0, 100.0],
                18.0,
                1.0,
                102,
            );
            assert!(!actors.is_empty(), "{name} has a live preview");
            let frame = format!("{actors:?}");
            if let Some(first) = &first_frame {
                animated |= first != &frame;
            } else {
                first_frame = Some(frame);
            }
            assert_preview_bounds(&actors, name, 18.0);
        }
        assert!(animated, "{name} must advance its animation");
    }

    fn assert_preview_bounds(actors: &[deadlib_present::actors::Actor], name: &str, size: f32) {
        use deadlib_present::actors::{Actor, SizeSpec};
        let inside = |x: f32, y: f32| {
            assert!(
                (100.0 - size * 0.5 - 0.01..=100.0 + size * 0.5 + 0.01).contains(&x),
                "{name}: x={x}"
            );
            assert!(
                (100.0 - size * 0.5 - 0.01..=100.0 + size * 0.5 + 0.01).contains(&y),
                "{name}: y={y}"
            );
        };
        for actor in actors {
            match actor {
                Actor::TexturedMesh {
                    offset,
                    local_transform,
                    vertices,
                    ..
                } => {
                    for v in vertices.iter() {
                        let p = local_transform.project_point3(deadlib_math::Vec3::from(v.pos));
                        inside(p.x + offset[0], p.y + offset[1]);
                    }
                }
                Actor::Sprite {
                    offset,
                    size: [SizeSpec::Px(w), SizeSpec::Px(h)],
                    scale,
                    rot_z_deg,
                    ..
                } => {
                    let rotation = deadlib_math::Mat2::from_angle(rot_z_deg.to_radians());
                    for x in [-0.5, 0.5] {
                        for y in [-0.5, 0.5] {
                            let p = rotation * deadlib_math::Vec2::new(x * w * scale[0], y * h * scale[1]);
                            inside(p.x + offset[0], p.y + offset[1]);
                        }
                    }
                }
                _ => panic!("unexpected preview actor"),
            }
        }
    }

    #[test]
    fn mine_previews_animate_inside_picker_bounds() {
        ensure_i18n();
        let (mut state, _) = setup_versus_state();
        for name in ["cel", "metal", "ddr-rainbow"] {
            let skin = deadsync_assets::noteskin::load_itg_skin_cached(
                &deadsync_noteskin::Style {
                    num_cols: 4,
                    num_players: 1,
                },
                name,
            )
            .unwrap();
            state.noteskin.cache.insert(name.into(), skin);
            check_mine_preview(&mut state, name);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[allow(deprecated)] // One hidden window exercises transition texture uploads.
    fn workshop_components_animate_in_rows_and_picker() {
        use super::super::{pack_options, render};
        use deadlib_present::actors::Actor;
        use deadsync_profile::NoteSkin;
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let event_loop = winit::event_loop::EventLoop::builder()
            .with_any_thread(true)
            .build()
            .unwrap();
        let window = event_loop
            .create_window(
                winit::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(winit::dpi::PhysicalSize::new(64, 64)),
            )
            .unwrap();
        let mut backend = deadlib_render::create_backend(
            deadlib_render_core::BackendType::Software,
            Arc::new(window),
            deadlib_render_core::ProjectionMatrix::IDENTITY,
            false,
            deadlib_render_core::PresentModePolicy::Immediate,
            false,
            false,
        )
        .unwrap();
        let mut assets = AssetManager::new();
        ensure_i18n();
        let (mut state, _) = setup_versus_state();
        let parts = [
            (0, RowId::SkinArrows),
            (1, RowId::ReceptorSkin),
            (2, RowId::SkinHoldActive),
            (3, RowId::SkinHoldInactive),
            (4, RowId::SkinRollActive),
            (5, RowId::SkinRollInactive),
            (6, RowId::TapExplosionSkin),
            (7, RowId::SkinHoldExplosions),
            (8, RowId::MineSkin),
            (10, RowId::SkinLifts),
        ];
        for family in ["cel-workshop", "metal-workshop"] {
            assert!(deadsync_assets::noteskin::is_pack_skin(family));
            state.pack_menu =
                pack_options::PackMenu::new(&deadsync_assets::noteskin::pack_catalog());
            state.player_options[P1].noteskin = NoteSkin::new(family);
            let rows = &mut state.panes[OptionsPane::Display.index()].row_map;
            rows.get_mut(RowId::NoteSkin)
                .unwrap()
                .replace_choices([family]);
            state.pack_menu.add_rows(rows, &state.player_options);
            pack_options::sync_player(&mut state, P1);
            state.active = [true, false];
            state.current_pane = OptionsPane::Display;
            let mut names: Vec<_> = parts
                .iter()
                .map(|&(part, _)| (family.to_string(), part))
                .collect();
            names.extend([
                (format!("{family}?arrows=rgb"), 0),
                (format!("{family}?arrows=bright-td-vibrant"), 0),
                (format!("{family}?hold_active=rgb"), 2),
                (format!("{family}?hold_inactive=rgb"), 3),
                (format!("{family}?roll_active=rgb"), 4),
                (format!("{family}?roll_inactive=rgb"), 5),
                (format!("{family}?hold_explosions=glow-default"), 7),
                (format!("{family}?lifts=spectrum"), 10),
            ]);
            if family == "metal-workshop" {
                names.push((format!("{family}?mines=d-a-n-k"), 8));
            }
            // Exercise native animation on a small page, as the live service does.
            // Do not eagerly retain the entire Workshop in this regression test.
            state.noteskin.cache.clear();
            for (name, part) in &names {
                // Keep the baseline out of the weak gameplay cache: the preview
                // must exercise selective loading, not reuse this full runtime.
                let skin = Arc::new(
                    deadsync_assets::noteskin::load_itg_skin(
                        &deadsync_noteskin::Style {
                            num_cols: 4,
                            num_players: 1,
                        },
                        name,
                    )
                    .unwrap(),
                );
                let textures = super::super::noteskin_preview_textures(&skin, 1 << part);
                deadsync_assets::textures::preload_texture_keys(
                    &mut assets,
                    &mut backend,
                    textures,
                )
                .unwrap();
                state.noteskin.cache.insert(name.clone(), skin);
            }
            let wanted: Vec<_> = names
                .iter()
                .map(|(name, part)| (name.as_str(), *part))
                .collect();
            for &(name, part) in &wanted {
                use deadsync_noteskin::runtime::{SkinPart, SkinParts};
                let skin = state.noteskin.cache[name].clone();
                let native_part = match part {
                    0 => SkinPart::Arrows,
                    1 => SkinPart::Receptors,
                    2 => SkinPart::HoldActive,
                    3 => SkinPart::HoldInactive,
                    4 => SkinPart::RollActive,
                    5 => SkinPart::RollInactive,
                    6 => SkinPart::TapExplosions,
                    7 => SkinPart::HoldExplosions,
                    8 => SkinPart::Mines,
                    10 => SkinPart::Lifts,
                    _ => unreachable!(),
                };
                let partial = deadsync_assets::noteskin::load_itg_preview(
                    &deadsync_noteskin::Style {
                        num_cols: 4,
                        num_players: 1,
                    },
                    name,
                    SkinParts::default().with(native_part),
                )
                .unwrap();
                assert!(partial.mine_hit_explosion.is_none());
                let preview_textures = super::super::noteskins::preview_textures(&skin, part);
                let mut large_sheet_checked = false;
                for (key, _) in &preview_textures {
                    let handle = assets.texture_context().texture_handle(key);
                    let Some(deadlib_render::Texture::Software(texture)) =
                        assets.textures().get(&handle)
                    else {
                        panic!("{name}: native texture must be uploaded");
                    };
                    let source = if let Some(generated) = deadlib_assets::generated_texture(key) {
                        (*generated.image).clone()
                    } else {
                        let job = deadsync_assets::textures::texture_decode_job(key, false);
                        deadlib_assets::decode_texture_image(
                            &job.path,
                            &job.hints,
                        )
                        .unwrap_or_else(|error| panic!("{name}: native source {key}: {error}"))
                    };
                    assert_eq!(
                        texture.image, source,
                        "{name}: preview must retain every gameplay-prepared pixel"
                    );
                    if name.contains("bright-td-vibrant") && key.contains("Tap Note parts") {
                        assert!(
                            texture.image.width() > 256 && texture.image.height() > 256,
                            "regression: shrinking a sheet destroys frame resolution"
                        );
                        large_sheet_checked = true;
                    }
                }
                if name.contains("bright-td-vibrant") {
                    assert!(large_sheet_checked, "large generated arrow page must be exercised");
                }
                let mut first_frame = None;
                let mut animated = false;
                for time in [0.0, 0.17, 0.43, 0.79, 1.23] {
                    state.preview_time = time;
                    state.preview_beat = time * 2.0;
                    for size in [18.0, 32.0] {
                        let mut actors = Vec::new();
                        assert!(render::draw_live_preview(
                            &mut actors,
                            &state,
                            name,
                            part,
                            [100.0; 2],
                            size,
                            1.0,
                            102
                        ));
                        assert!(!actors.is_empty(), "{name} part {part}");
                        state.noteskin.cache.insert(name.into(), partial.clone());
                        let mut selected = Vec::new();
                        assert!(render::draw_live_preview(
                            &mut selected,
                            &state,
                            name,
                            part,
                            [100.0; 2],
                            size,
                            1.0,
                            102
                        ));
                        assert_eq!(
                            format!("{selected:?}"),
                            format!("{actors:?}"),
                            "{name} part {part} at {time}s: selective and full native loaders must render identically"
                        );
                        state.noteskin.cache.insert(name.into(), skin.clone());
                        assert_preview_bounds(&actors, name, size);
                        for actor in &actors {
                            let key = match actor {
                                Actor::Sprite { source, .. } => source.texture_key().unwrap(),
                                Actor::TexturedMesh { texture, .. } => {
                                    texture.texture_key().expect("asset mesh")
                                }
                                _ => panic!("unexpected preview actor"),
                            };
                            assert!(
                                preview_textures
                                    .iter()
                                    .any(|(source, _)| source.as_ref() == key),
                                "{name}: preview must use the ordinary source texture: {key}"
                            );
                        }
                        if size == 18.0 {
                            let frame = format!("{actors:?}");
                            if let Some(first) = &first_frame {
                                animated |= first != &frame;
                            } else {
                                first_frame = Some(frame);
                            }
                        }
                        if name == family && part != 8 {
                            let row = parts.iter().find(|&&(slot, _)| slot == part).unwrap().1;
                            let thumb = if size == 18.0 {
                                state.pack_menu.choice_thumb(&state, P1, row, 0).unwrap()
                            } else {
                                state.pack_menu.preview(P1, row).unwrap().clone()
                            };
                            let mut thumbnail = Vec::new();
                            render::draw_thumb(
                                &mut thumbnail,
                                &state,
                                &thumb,
                                [100.0; 2],
                                size,
                                1.0,
                                102,
                            );
                            assert_eq!(
                                format!("{thumbnail:?}"),
                                format!("{actors:?}"),
                                "{family}: row/picker must use the live component"
                            );
                        }
                    }
                }
                if matches!(part, 0 | 1 | 6 | 7 | 8 | 10) {
                    assert!(animated, "{name} part {part} must advance its animation");
                }
            }
        }
    }

    #[test]
    fn judgment_animation_display_row_persists_each_player_independently() {
        use deadsync_profile::JudgmentAnimation;
        ensure_i18n();
        let mut view = test_init_view_for(PlayStyle::Versus, PlayerSide::P1, [true, true]);
        view.players[P1].options.judgment_animation = JudgmentAnimation::Default;
        view.players[P2].options.judgment_animation = JudgmentAnimation::Itg;
        let (mut state, _) = setup_state_with(view);
        super::super::apply_pane(&mut state, OptionsPane::Display);
        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::JudgmentAnimation)
            .unwrap();
        let row = state.pane().row_map.get(RowId::JudgmentAnimation).unwrap();
        assert_eq!(row.selected_choice_index, [0, 2]);
        assert_eq!(
            row.choices
                .iter()
                .map(|choice| choice.as_ref())
                .collect::<Vec<_>>(),
            ["Default", "Still", "ITG"]
        );
        state.pane_mut().selected_row[P2] = row_index;
        super::change_choice_for_player(&mut state, P2, -1, super::NavWrap::Wrap);
        assert_eq!(
            state.player_options[P1].judgment_animation,
            JudgmentAnimation::Default
        );
        assert_eq!(
            state.player_options[P2].judgment_animation,
            JudgmentAnimation::Still
        );
        assert!(state.pending_effects.iter().any(|effect| matches!(effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::UpdatePlayerOptions {
                    side: PlayerSide::P2, options, ..
                }
            )) if options.judgment_animation == JudgmentAnimation::Still
        )));
    }

    #[test]
    fn judgment_colors_row_selects_a_profile_palette_and_persists_its_id() {
        ensure_i18n();
        let mut view = test_init_view();
        view.judgment_palettes
            .push(crate::views::JudgmentPaletteChoiceView {
                id: "warm-colors".to_owned(),
                name: "Warm Colors".to_owned(),
                palette: crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE,
            });
        let (mut state, _) = setup_state_with(view);
        assert!(
            state.pane().row_map.get(RowId::JudgmentColors).is_none(),
            "Judgment Colors should not be present on the Main pane"
        );

        super::super::apply_pane(&mut state, OptionsPane::Display);
        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::JudgmentColors)
            .expect("Judgment Colors row present");
        state.pane_mut().selected_row[P1] = row_index;

        super::change_choice_for_player(&mut state, P1, 2, super::NavWrap::Wrap);

        assert_eq!(
            state.judgment_palette_ids[P1].as_deref(),
            Some("warm-colors")
        );
        assert!(state.pending_effects.iter().any(|effect| matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::UpdatePlayerOptions {
                    side: PlayerSide::P1,
                    judgment_palette_id: Some(id),
                    ..
                }
            )) if id == "warm-colors"
        )));

        let display_row = state
            .pane()
            .row_map
            .get(RowId::JudgmentColors)
            .expect("Judgment Colors row present on Display pane");
        assert_eq!(display_row.choices.len(), 3);
        assert_eq!(display_row.choices[2].as_ref(), "Warm Colors");
        assert_eq!(display_row.selected_choice_index[P1], 2);
    }

    #[test]
    fn prepared_choice_layout_drives_inline_cursor_geometry() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let row_idx = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Perspective)
            .expect("Perspective row present");
        state.pane_mut().selected_row[P1] = row_idx;
        let last_choice = state
            .pane()
            .row_map
            .get(RowId::Perspective)
            .expect("Perspective row present")
            .choices
            .len()
            .saturating_sub(1);
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::Perspective)
            .expect("Perspective row present")
            .selected_choice_index[P1] = last_choice;

        super::super::prepare_presentation(&mut state, &asset_manager);
        let row = state.pane().row_map.get(RowId::Perspective).unwrap();
        let left_x = super::super::inline_choice_left_x_for_row(&state, row_idx);
        let expected_x =
            row.choice_widths[last_choice].mul_add(0.5, left_x + row.choice_offsets[last_choice]);
        let cursor =
            super::super::cursor_dest_for_player(&state, &asset_manager, P1).expect("cursor");

        assert!((cursor.0 - expected_x).abs() < 0.001);
        assert!(cursor.2 > row.choice_widths[last_choice]);
        assert!(cursor.3 > row.choice_height);
    }

    #[test]
    fn gameplay_extras_wrap_and_keep_every_toggle_reachable() {
        use super::super::*;
        use deadlib_present::space;
        ensure_i18n();
        for (width, pixels) in [
            (480.0, (640, 640)),
            (600.0, (1280, 1024)),
            (640.0, (640, 480)),
            (640.0, (800, 600)),
            (768.0, (1280, 800)),
            (854.0, (1280, 720)),
            (854.0, (1920, 1080)),
        ] {
            space::set_current_metrics(space::Metrics::centered(width, 480.0));
            space::set_current_window_px(pixels.0, pixels.1);
            for arcade in [false, true] {
                for active in [[true, false], [false, true], [true, true]] {
                    let mut view = test_init_view_for(
                        if active == [true, true] {
                            PlayStyle::Versus
                        } else {
                            PlayStyle::Single
                        },
                        if active == [false, true] {
                            PlayerSide::P2
                        } else {
                            PlayerSide::P1
                        },
                        active,
                    );
                    view.policy.arcade_navigation = arcade;
                    view.policy.scorebox_available = true;
                    let (mut state, mut assets) = setup_state_with(view);
                    let font_path =
                        deadsync_assets::resolve_asset_path("assets/fonts/miso/_miso light.ini");
                    let asset_root = font_path
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .to_path_buf();
                    let font = deadlib_assets::parse_font_with_asset_context(&font_path, &[asset_root])
                        .unwrap()
                        .font;
                    assets.register_font("miso", font);
                    apply_pane(&mut state, OptionsPane::Advanced);
                    prepare_presentation(&mut state, &assets);
                    let row_idx = state
                        .pane()
                        .row_map
                        .display_order()
                        .iter()
                        .position(|&id| id == RowId::GameplayExtras)
                        .unwrap();
                    let row = state.pane().row_map.get_at(row_idx).unwrap();
                    assert_eq!(row.choices.len(), 8);
                    let split = inline_choice_line_break(row);
                    assert!(split > 0 && split < row.choices.len());
                    let left = inline_choice_left_x_for_row(&state, row_idx);
                    let right = (widescale(13.0, 30.666) + widescale(614.0, 792.0)).min(width - 13.0);
                    let scale = inline_choice_scale(row);
                    for i in 0..row.choices.len() {
                        let [x, y] = inline_choice_position(row, i);
                        assert!(
                            left + x + row.choice_widths[i] * scale + INLINE_SPACING <= right + 0.001,
                            "choice {} must fit at {width}: x={x}",
                            row.choices[i].as_str()
                        );
                        assert_eq!(y.is_sign_positive(), i >= split);
                    }
                    state.pane_mut().selected_row = [row_idx; 2];
                    for mask in &mut state.option_masks {
                        mask.gameplay_extras = GameplayExtrasMask::empty();
                    }
                    for player in active_player_indices(active) {
                        state.pane_mut().arcade_row_focus[player] = false;
                        state
                            .pane_mut()
                            .row_map
                            .get_mut(RowId::GameplayExtras)
                            .unwrap()
                            .selected_choice_index[player] = 0;
                        sync_inline_intent_from_row(&mut state, player, row_idx);
                        for i in 0..8 {
                            assert_eq!(
                                focused_inline_choice_index(&state, player, row_idx),
                                Some(i)
                            );
                            let cursor = cursor_dest_for_player(&state, &assets, player).unwrap();
                            let row = state.pane().row_map.get_at(row_idx).unwrap();
                            let [x, y] = inline_choice_position(row, i);
                            assert!(
                                (cursor.0 - (left + x + row.choice_widths[i] * scale * 0.5)).abs()
                                    < 0.001
                            );
                            assert!(
                                (cursor.1 - (state.pane().row_tweens[row_idx].to_y + y)).abs() < 0.001
                            );
                            commit_inline_focus_selection(&mut state, player, row_idx);
                            assert!(super::super::choice::toggle_bitmask_row_generic(
                                &mut state,
                                player,
                                RowId::GameplayExtras
                            ));
                            assert!(
                                multi_select_mask(
                                    &state,
                                    state.pane().row_map.get_at(row_idx).unwrap(),
                                    player
                                )
                                .unwrap()
                                    & (1 << i)
                                    != 0
                            );
                            if i < 7 {
                                assert!(move_inline_focus(&mut state, player, 1, NavWrap::Clamp));
                            }
                        }
                        assert!(state.player_options[player].show_golf_score);
                    }
                    let row = state.pane().row_map.get_at(row_idx).unwrap();
                    let mut underlines = Vec::new();
                    draw_multi_select_underlines(
                        &mut underlines,
                        &state,
                        row,
                        active,
                        left,
                        &row.choice_offsets,
                        &row.choice_widths,
                        [f32::NEG_INFINITY, f32::INFINITY],
                        200.0,
                        row.choice_height,
                        1.0,
                    );
                    assert_eq!(
                        underlines.len(),
                        8 * active.into_iter().filter(|v| *v).count()
                    );
                }
            }
        }
    }

    #[test]
    fn gameplay_extras_double_height_fits_scrolling_for_both_players() {
        use super::super::*;
        use deadlib_present::space;
        ensure_i18n();
        space::set_current_metrics(space::Metrics::centered(854.0, 480.0));
        let (mut state, assets) = setup_versus_state();
        apply_pane(&mut state, OptionsPane::Advanced);
        prepare_presentation(&mut state, &assets);
        let rows = &state.pane().row_map;
        let extras = rows
            .display_order()
            .iter()
            .position(|&id| id == RowId::GameplayExtras)
            .unwrap();
        let visibility =
            super::super::row_visibility(rows, state.active, state.option_masks, state.policy);
        let (_, step) = row_layout_params();
        let alternate = deadsync_theme::player_options::PlayerOptionsViewport {
            slots: 8,
            separate_exit: true,
            row_tween_seconds: 0.15,
        };
        for (viewport, p1, p2) in [state.viewport, alternate]
            .into_iter()
            .flat_map(|viewport| {
                (0..rows.len())
                    .flat_map(move |p1| (0..rows.len()).map(move |p2| (viewport, p1, p2)))
            })
        {
            if !is_row_visible(rows, p1, visibility) || !is_row_visible(rows, p2, visibility) {
                continue;
            }
            let tweens = init_row_tweens(
                rows,
                [p1, p2],
                state.active,
                state.option_masks,
                state.policy,
                viewport,
            );
            for player_row in [p1, p2] {
                assert_eq!(
                    tweens[player_row].to_a, 1.0,
                    "selected row must be fully visible: {p1}, {p2}"
                );
            }
            let mut bottom = 0.0_f32;
            for (i, tween) in tweens.iter().enumerate().filter(|(_, t)| t.to_a > 0.0) {
                let height = ROW_HEIGHT + (row_layout_slots(rows.id_at(i)) - 1) as f32 * step;
                assert!(
                    tween.to_y - height * 0.5 >= bottom - 0.01,
                    "rows overlap at {p1}, {p2}: {i}"
                );
                bottom = tween.to_y + height * 0.5;
                assert!(bottom < 404.0, "row must remain above help box");
            }
            if p1 == extras || p2 == extras {
                assert_eq!(tweens[extras].to_a, 1.0);
            }
        }
    }

    #[test]
    fn separate_exit_and_scroll_positions_follow_the_selectable_order() {
        use super::super::*;
        use deadsync_theme::player_options::PlayerOptionsViewport;

        let (mut state, assets) = setup_versus_state();
        apply_pane(&mut state, OptionsPane::Advanced);
        set_viewport(
            &mut state,
            PlayerOptionsViewport {
                slots: 8,
                separate_exit: true,
                row_tween_seconds: 0.15,
            },
        );
        let exit = state.pane().row_map.len() - 1;
        assert_eq!(state.pane().row_map.id_at(exit), RowId::Exit);
        assert_eq!(state.pane().row_tweens[exit].to_a, 0.0);

        state.pane_mut().selected_row[P2] = exit;
        update(&mut state, 0.15, &assets, &mut Vec::new());
        assert_eq!(state.pane().scroll_position, [0.0, 1.0]);
        assert_eq!(state.pane().row_tweens[exit].a(), 1.0);
        let (first_y, pitch) = row_layout_params();
        assert_eq!(
            state.pane().row_tweens[exit].y(),
            pitch.mul_add(8.0, first_y)
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "renders review images in a hidden GPU window"]
    #[allow(deprecated)]
    fn golf_layout_preview_across_resolutions() {
        use super::super::*;
        use crate::screens::components::gameplay::{
            golf,
            score_counter::{ScoreCounterParams, push_score_counter},
        };
        use deadlib_present::{actors::TextAlign, compose::build_screen_with_texture_context, space};
        use deadlib_render_core::{BackendType, PresentModePolicy};
        use deadsync_config::theme::MachineFont;
        use winit::platform::windows::EventLoopBuilderExtWindows;
        ensure_i18n();
        let metrics = space::Metrics::centered(854.0, 480.0);
        space::set_current_metrics(metrics);
        space::set_current_window_px(1920, 1080);
        let event_loop = winit::event_loop::EventLoop::builder()
            .with_any_thread(true)
            .build()
            .unwrap();
        let window = event_loop
            .create_window(
                winit::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(winit::dpi::PhysicalSize::new(1920, 1080)),
            )
            .unwrap();
        let mut backend = deadlib_render::create_backend(
            BackendType::VulkanWgpu,
            Arc::new(window),
            metrics.projection(),
            false,
            PresentModePolicy::Immediate,
            false,
            true,
        )
        .unwrap();
        let mut assets = AssetManager::new();
        deadsync_assets::load_initial_assets(
            &mut assets,
            &mut backend,
            deadsync_theme::ThemeAssetManifest {
                fonts: &crate::resources::FONT_ASSETS,
                textures: std::iter::empty(),
                embedded_pngs: &[],
                texture_needs_repeat_sampler: crate::resources::texture_needs_repeat_sampler,
            },
        )
        .unwrap();
        let output = std::env::var_os("DEADSYNC_GOLF_CAPTURE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("deadsync-golf-preview"));
        std::fs::create_dir_all(&output).unwrap();
        let mut capture = |name: &str,
                           actors: &[deadlib_present::actors::Actor],
                           metrics: &space::Metrics,
                           width: u32,
                           height: u32| {
            backend.resize(width, height);
            backend.set_default_projection(metrics.projection());
            let frame = build_screen_with_texture_context(
                actors,
                [0.0, 0.0, 0.0, 1.0],
                metrics,
                assets.fonts(),
                0.0,
                assets.texture_context(),
            );
            backend.request_screenshot();
            backend.draw(&frame, assets.textures(), false).unwrap();
            let image = backend.capture_frame().unwrap();
            deadlib_image_io::save_png(&output.join(name), &image).unwrap();
        };
        let mut view = test_init_view_for(PlayStyle::Versus, PlayerSide::P1, [true, true]);
        view.policy.scorebox_available = true;
        let (mut state, _) = setup_state_with(view);
        apply_pane(&mut state, OptionsPane::Advanced);
        prepare_presentation(&mut state, &assets);
        let extras = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::GameplayExtras)
            .unwrap();
        state.pane_mut().selected_row = [extras; 2];
        state.option_masks[P1].gameplay_extras =
            GameplayExtrasMask::COLUMN_CUES | GameplayExtrasMask::GOLF_SCORE;
        state.option_masks[P2].gameplay_extras =
            GameplayExtrasMask::LIVE_TIMING_STATS | GameplayExtrasMask::GOLF_SCORE;
        for (logical_width, width, height) in [
            (854.0, 1920, 1080),
            (640.0, 640, 480),
            (600.0, 1280, 1024),
            (480.0, 640, 640),
        ] {
            let menu_metrics = space::Metrics::centered(logical_width, 480.0);
            space::set_current_metrics(menu_metrics);
            space::set_current_window_px(width, height);
            state.pane_mut().row_tweens = init_row_tweens(
                &state.pane().row_map,
                [extras; 2],
                state.active,
                state.option_masks,
                state.policy,
                state.viewport,
            );
            for (player, choice) in [(P1, 2), (P2, 7)] {
                state
                    .pane_mut()
                    .row_map
                    .get_mut(RowId::GameplayExtras)
                    .unwrap()
                    .selected_choice_index[player] = choice;
                state.pane_mut().inline_choice_x[player] = f32::NAN;
                let (x, y, w, h) = cursor_dest_for_player(&state, &assets, player).unwrap();
                state.pane_mut().cursor_from[player] = CursorRect { x, y, w, h };
                state.pane_mut().cursor_to[player] = CursorRect { x, y, w, h };
                state.pane_mut().cursor_t[player] = 1.0;
                state.pane_mut().cursor_initialized[player] = true;
            }
            capture(
                &format!("gameplay-extras-{width}x{height}.png"),
                &get_actors(&state, &assets),
                &menu_metrics,
                width,
                height,
            );
        }
        space::set_current_metrics(metrics);
        space::set_current_window_px(1920, 1080);
        let mut actors = Vec::new();
        for (side, badge_x, score_x, strokes) in [
            (PlayerSide::P1, 84.5, 228.4, 6),
            (PlayerSide::P2, 769.5, 737.5, 0),
        ] {
            golf::push_par_badge(&mut actors, MachineFont::Wendy, Some(3.0), [badge_x, 56.0]);
            push_score_counter(
                &mut actors,
                assets.fonts(),
                ScoreCounterParams {
                    value: 0.35,
                    font: "wendy_monospace_numbers",
                    position: [score_x, 56.0],
                    align: [1.0, 1.0],
                    text_align: TextAlign::Right,
                    zoom: 0.5,
                    color: golf::COLOR,
                    z: 90,
                },
            );
            golf::push_feedback(&mut actors, strokes, 0.0, side, [score_x, 56.0], 0.5);
        }
        capture("golf-hud-1080p.png", &actors, &metrics, 1920, 1080);
        println!("Golf previews: {}", output.display());
    }

    #[test]
    fn settled_choice_text_uses_actor_ready_payloads() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        super::super::prepare_presentation(&mut state, &asset_manager);
        let actors = super::get_actors(&state, &asset_manager);
        let row = state
            .pane()
            .row_map
            .get(RowId::Perspective)
            .expect("Perspective row present");

        for choice in &row.choices {
            assert!(matches!(choice, TextContent::Inline(_)));
            assert!(actors.iter().any(|actor| {
                matches!(
                    actor,
                    deadlib_present::actors::Actor::Text {
                        content: deadlib_present::actors::TextContent::Inline(rendered),
                        ..
                    } if rendered.as_str() == choice.as_str()
                )
            }));
        }
    }

    #[test]
    fn choice_text_keeps_oversized_shared_fallback() {
        let choices = super::super::actor_texts(vec![
            "Off".to_owned(),
            "localized option label beyond inline capacity".to_owned(),
        ]);

        assert!(matches!(choices[0], TextContent::Inline(_)));
        assert_eq!(choices[0].as_str(), "Off");
        assert!(matches!(choices[1], TextContent::Shared(_)));
        assert_eq!(
            choices[1].as_str(),
            "localized option label beyond inline capacity"
        );
    }

    #[test]
    fn render_text_caches_and_speed_presentation_refresh() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let machine_font = state.policy.machine_font;
        super::super::prepare_presentation(&mut state, &asset_manager);

        let first_header = super::super::speed_header(&state, P1);
        let first_main = first_header.main.clone();
        let first_main_width = first_header.main_draw_width;
        assert_eq!(
            first_main_width,
            super::super::measure_header_text_width(
                &asset_manager,
                first_main.as_str(),
                machine_font,
            )
        );
        assert!(matches!(first_main, TextContent::Inline(_)));
        let first_value = super::super::speed_value(&state, P1);
        let first_value_text = first_value.text.clone();
        let first_value_width = first_value.value_draw_width;
        let first_value_height = first_value.value_draw_height;
        let measured_value = super::super::measure_option_text(
            &asset_manager,
            first_value_text.as_str(),
            super::super::INLINE_CHOICE_VALUE_ZOOM,
        );
        assert!(matches!(first_value_text, TextContent::Inline(_)));
        assert_eq!(first_value_width, measured_value.0);
        assert_eq!(first_value_height, measured_value.1);
        let second_header = super::super::speed_header(&state, P1);
        assert_eq!(first_main.as_str(), second_header.main.as_str());
        assert_eq!(first_main_width, second_header.main_draw_width);
        let second_value = super::super::speed_value(&state, P1);
        assert_eq!(first_value_text.as_str(), second_value.text.as_str());
        assert_eq!(first_value_width, second_value.value_draw_width);
        assert_eq!(first_value_height, second_value.value_draw_height);

        state.speed_mod[P1].value += 50.0;
        super::super::mark_speed_value_dirty(&mut state, P1);
        assert_eq!(
            first_main.as_str(),
            super::super::speed_header(&state, P1).main.as_str()
        );
        assert_eq!(
            first_value_text.as_str(),
            super::super::speed_value(&state, P1).text.as_str()
        );
        super::super::prepare_presentation(&mut state, &asset_manager);
        let changed_header = super::super::speed_header(&state, P1);
        assert_ne!(first_main.as_str(), changed_header.main.as_str());
        let changed_main = changed_header.main.clone();
        let changed_value = super::super::speed_value(&state, P1);
        assert_ne!(first_value_text.as_str(), changed_value.text.as_str());

        let first_rate = music_rate_lines(&state);

        state.music_rate = 1.5;
        super::super::mark_music_rate_dirty(&mut state);
        assert_ne!(state.speed_header_dirty, 0);
        assert_eq!(music_rate_lines(&state), first_rate);
        assert_eq!(
            changed_main.as_str(),
            super::super::speed_header(&state, P1).main.as_str()
        );
        super::super::prepare_presentation(&mut state, &asset_manager);
        assert_ne!(music_rate_lines(&state), first_rate);
        assert_eq!(state.speed_header_dirty, 0);
        assert_eq!(
            changed_main.as_str(),
            super::super::speed_header(&state, P1).main.as_str()
        );
    }

    #[test]
    fn music_rate_line_keeps_oversized_shared_fallback() {
        let short = super::super::music_rate_line_content("bpm: 120");
        assert!(matches!(short, TextContent::Inline(_)));
        assert_eq!(short.as_str(), "bpm: 120");

        let oversized = super::super::music_rate_line_content(
            "localized music rate line beyond inline capacity",
        );
        assert!(matches!(oversized, TextContent::Shared(_)));
        assert_eq!(
            oversized.as_str(),
            "localized music rate line beyond inline capacity"
        );
    }

    #[test]
    fn speed_text_uses_inline_with_oversized_fallback() {
        let value = super::super::speed_value_content(&SpeedMod {
            mod_type: SpeedModType::C,
            value: 650.0,
        });
        assert!(matches!(value, TextContent::Inline(_)));
        assert_eq!(value.as_str(), "C650");

        let header = super::super::speed_header_content("X", Some([120, 240]));
        assert!(matches!(header, TextContent::Inline(_)));
        assert_eq!(header.as_str(), "X120-240");

        let oversized = super::super::speed_header_content("C", Some([i32::MIN, i32::MAX]));
        assert!(matches!(oversized, TextContent::Shared(_)));
        assert_eq!(oversized.as_str(), "C-2147483648-2147483647");
    }

    #[test]
    fn speed_header_dirty_follows_mini_and_perspective() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        super::super::prepare_presentation(&mut state, &asset_manager);
        let mut previous = super::super::speed_header(&state, P1)
            .scaled
            .as_ref()
            .map(|text| text.as_str().to_owned());

        for id in [RowId::Mini, RowId::Perspective] {
            let row_idx = state
                .pane()
                .row_map
                .display_order()
                .iter()
                .position(|&row_id| row_id == id)
                .expect("header-affecting row present");
            state.pane_mut().selected_row[P1] = row_idx;
            super::super::dispatch_behavior_delta(&mut state, P1, 1, super::NavWrap::Wrap);

            assert_ne!(state.speed_header_dirty & (1 << P1), 0);
            assert_eq!(
                previous.as_deref(),
                super::super::speed_header(&state, P1)
                    .scaled
                    .as_ref()
                    .map(TextContent::as_str)
            );
            super::super::prepare_presentation(&mut state, &asset_manager);
            let current = super::super::speed_header(&state, P1)
                .scaled
                .as_ref()
                .map(|text| text.as_str().to_owned());
            assert_ne!(previous, current);
            previous = current;
        }
    }

    fn arcade_select_event(player: usize, pressed: bool) -> deadsync_input::InputEvent {
        let now = std::time::Instant::now();
        deadsync_input::InputEvent::new(
            if player == P1 {
                deadsync_input::VirtualAction::p1_select
            } else {
                deadsync_input::VirtualAction::p2_select
            },
            0,
            pressed,
            deadsync_core::input::InputSource::Keyboard,
            now,
            0,
            now,
            now,
        )
    }

    #[test]
    fn held_arcade_select_repeats_previous_row() {
        ensure_i18n();
        for player in [P1, P2] {
            let (mut state, asset_manager) = setup_versus_state();
            state.policy.arcade_navigation = true;
            super::super::prepare_presentation(&mut state, &asset_manager);
            let start_row = 3;
            assert!(state.pane().row_map.len() > start_row);
            state.pane_mut().selected_row = [start_row; 2];
            state.pane_mut().prev_selected_row = [start_row; 2];
            let mut effects = Vec::new();

            // Select steps up immediately, then waits for the hold delay.
            super::super::input::handle_input(
                &mut state,
                &asset_manager,
                &arcade_select_event(player, true),
                &mut effects,
            );
            let after_press = state.pane().selected_row[player];
            assert_eq!(after_press, start_row - 1);
            update(&mut state, 0.1, &asset_manager, &mut effects);
            assert_eq!(state.pane().selected_row[player], after_press);
            update(
                &mut state,
                NAV_INITIAL_HOLD_DELAY.as_secs_f32() - 0.1 + 0.001,
                &asset_manager,
                &mut effects,
            );
            let after_repeat = state.pane().selected_row[player];
            assert_eq!(after_repeat, after_press - 1);

            // Release stops it, and neither press nor repeat moves the other player.
            super::super::input::handle_input(
                &mut state,
                &asset_manager,
                &arcade_select_event(player, false),
                &mut effects,
            );
            update(&mut state, 1.0, &asset_manager, &mut effects);
            assert_eq!(state.pane().selected_row[player], after_repeat);
            assert_eq!(state.pane().selected_row[1 - player], start_row);
        }
    }

    #[test]
    fn held_arcade_select_clamps_at_top_but_a_fresh_press_wraps() {
        ensure_i18n();
        // ITGmania ScreenOptions::MenuSelect -> MenuUpDown(-1):
        // MoveRowRelative allows wrapping only on a first press, never a repeat.
        for player in [P1, P2] {
            let (mut state, asset_manager) = setup_versus_state();
            state.policy.arcade_navigation = true;
            super::super::prepare_presentation(&mut state, &asset_manager);
            state.pane_mut().selected_row[player] = 1;
            state.pane_mut().prev_selected_row[player] = 1;
            let mut effects = Vec::new();
            super::super::input::handle_input(
                &mut state,
                &asset_manager,
                &arcade_select_event(player, true),
                &mut effects,
            );
            assert_eq!(state.pane().selected_row[player], 0);
            for _ in 0..3 {
                update(&mut state, 0.5, &asset_manager, &mut effects);
                assert_eq!(state.pane().selected_row[player], 0);
            }
            super::super::input::handle_input(
                &mut state,
                &asset_manager,
                &arcade_select_event(player, false),
                &mut effects,
            );
            super::super::input::handle_input(
                &mut state,
                &asset_manager,
                &arcade_select_event(player, true),
                &mut effects,
            );
            assert_eq!(
                state.pane().selected_row[player],
                state.pane().row_map.len() - 1
            );
        }
    }

    #[test]
    fn opposing_arcade_start_and_select_holds_pause_until_one_is_released() {
        ensure_i18n();
        // ITGmania's MenuUpDown suppresses repeat while the opposite control
        // is held. Stagger the presses so the repeat timers cannot cancel out.
        for player in [P1, P2] {
            for start_first in [false, true] {
                let event = |start: bool, pressed: bool| {
                    let mut ev = arcade_select_event(player, pressed);
                    if start {
                        ev.action = if player == P1 {
                            deadsync_input::VirtualAction::p1_start
                        } else {
                            deadsync_input::VirtualAction::p2_start
                        };
                    }
                    ev
                };
                let (mut state, asset_manager) = setup_versus_state();
                state.policy.arcade_navigation = true;
                super::super::prepare_presentation(&mut state, &asset_manager);
                state.pane_mut().selected_row[player] = 3;
                state.pane_mut().prev_selected_row[player] = 3;
                state.pane_mut().arcade_row_focus[player] = true;
                let mut effects = Vec::new();
                super::super::input::handle_input(
                    &mut state,
                    &asset_manager,
                    &event(start_first, true),
                    &mut effects,
                );
                update(&mut state, 0.1, &asset_manager, &mut effects);
                state.pane_mut().arcade_row_focus[player] = true;
                super::super::input::handle_input(
                    &mut state,
                    &asset_manager,
                    &event(!start_first, true),
                    &mut effects,
                );
                let selected = state.pane().selected_row[player];
                update(&mut state, 0.201, &asset_manager, &mut effects);
                assert_eq!(state.pane().selected_row[player], selected);
                update(&mut state, 0.2, &asset_manager, &mut effects);
                assert_eq!(state.pane().selected_row[player], selected);
                super::super::input::handle_input(
                    &mut state,
                    &asset_manager,
                    &event(!start_first, false),
                    &mut effects,
                );
                update(&mut state, 0.1, &asset_manager, &mut effects);
                if start_first {
                    assert!(state.pane().selected_row[player] > selected);
                } else {
                    assert!(state.pane().selected_row[player] < selected);
                }
            }
        }
    }

    #[test]
    fn arcade_next_row_geometry_prepares_once() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        state.policy.arcade_navigation = true;
        state.current_pane = OptionsPane::Display;
        let row_idx = (0..state.pane().row_map.len())
            .find(|&row_idx| super::super::row_allows_arcade_next_row(&state, row_idx))
            .expect("Arcade next-row label has an eligible row");
        assert_eq!(state.arcade_next_row_size.get(), None);

        super::super::prepare_presentation(&mut state, &asset_manager);
        let prepared = state
            .arcade_next_row_size
            .get()
            .expect("choice preparation compiled Arcade label geometry");
        let measured = super::super::measure_option_text(
            &asset_manager,
            super::super::ARCADE_NEXT_ROW_TEXT,
            super::super::INLINE_CHOICE_VALUE_ZOOM,
        );
        assert_eq!(prepared, [measured.0, measured.1]);

        let first = super::super::arcade_next_row_layout(&state, row_idx, &asset_manager);
        let second = super::super::arcade_next_row_layout(&state, row_idx, &asset_manager);
        assert_eq!(first, second);
        assert_eq!([first.1, first.2], prepared);
    }

    #[test]
    fn choice_layout_readiness_tracks_panes_and_choice_replacement() {
        ensure_i18n();
        let mut init_view = test_init_view();
        init_view.policy.heart_rate_monitors = true;
        let (mut state, asset_manager) = setup_state_with(init_view);
        assert!(state.panes.iter().all(|pane| !pane.choice_layout_ready));

        super::super::prepare_presentation(&mut state, &asset_manager);
        assert!(state.pane().choice_layout_ready);
        super::super::prepare_presentation(&mut state, &asset_manager);
        assert!(state.pane().choice_layout_ready);

        let devices = super::HeartRateDevicesView {
            supported: true,
            scanning: false,
            devices: vec![super::HeartRateDeviceView {
                id: "new-device".to_owned(),
                label: "New HRM".to_owned(),
            }],
            error: None,
            readings: [super::HeartRateReadingView::default(); 2],
        };
        super::set_heart_rate_devices(&mut state, &devices);
        assert!(!state.pane().choice_layout_ready);
        super::super::prepare_presentation(&mut state, &asset_manager);
        assert!(state.pane().choice_layout_ready);
        let row = state
            .pane()
            .row_map
            .get(RowId::HeartRateMonitor)
            .expect("Heart Rate Monitor row present");
        assert_eq!(row.choice_widths.len(), row.choices.len());

        state.current_pane = OptionsPane::Display;
        assert!(!state.pane().choice_layout_ready);
        super::super::prepare_presentation(&mut state, &asset_manager);
        assert!(state.pane().choice_layout_ready);
    }

    #[test]
    fn choice_layout_prepares_every_inline_row_for_rendering() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();

        for pane in [
            OptionsPane::Main,
            OptionsPane::Display,
            OptionsPane::Advanced,
            OptionsPane::Uncommon,
        ] {
            state.current_pane = pane;
            super::super::prepare_presentation(&mut state, &asset_manager);
            assert!(state.pane().choice_layout_ready);

            for row_idx in 0..state.pane().row_map.len() {
                let row = state.pane().row_map.get_at(row_idx).expect("row exists");
                if !super::super::row_shows_all_choices_inline(row.id) {
                    continue;
                }
                assert_eq!(row.choice_widths.len(), row.choices.len());
                assert_eq!(row.choice_offsets.len(), row.choices.len());
                assert!(row.choice_height > 0.0);
            }
        }
    }

    #[test]
    fn row_titles_refresh_at_preparation_boundary() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();

        super::super::prepare_presentation(&mut state, &asset_manager);
        let main_titles = state.row_titles[state.current_pane.index()].titles.as_ref();
        let main_ptr = main_titles.as_ptr() as usize;
        let expected = state
            .pane()
            .row_map
            .get_at(0)
            .expect("main row exists")
            .name
            .get();
        assert_eq!(main_titles[0].as_str(), expected.as_ref());

        super::super::prepare_presentation(&mut state, &asset_manager);
        let stable_titles = state.row_titles[state.current_pane.index()].titles.as_ref();
        assert_eq!(stable_titles.as_ptr() as usize, main_ptr);
        assert_eq!(stable_titles[0].as_str(), expected.as_ref());

        state.current_pane = OptionsPane::Display;
        super::super::prepare_presentation(&mut state, &asset_manager);
        let display_ptr = state.row_titles[state.current_pane.index()].titles.as_ptr() as usize;
        assert_ne!(display_ptr, main_ptr);

        state.current_pane = OptionsPane::Main;
        assert_eq!(
            state.row_titles[state.current_pane.index()].titles.as_ptr() as usize,
            main_ptr
        );

        let pane_idx = OptionsPane::Main.index();
        let revision = crate::i18n::revision();
        let sentinel = Arc::<str>::from("stale row title");
        state.row_titles[pane_idx] = super::super::PlayerOptionsRowTitles {
            i18n_revision: revision.wrapping_sub(1),
            titles: vec![TextContent::Shared(Arc::clone(&sentinel))].into_boxed_slice(),
        };
        assert!(matches!(
            &state.row_titles[state.current_pane.index()].titles[0],
            TextContent::Shared(text) if Arc::ptr_eq(text, &sentinel)
        ));

        super::super::prepare_presentation(&mut state, &asset_manager);
        let refreshed = state.row_titles[state.current_pane.index()].titles.as_ref();
        assert_eq!(refreshed[0].as_str(), expected.as_ref());
        assert!(!matches!(
            &refreshed[0],
            TextContent::Shared(text) if Arc::ptr_eq(text, &sentinel)
        ));
        assert_eq!(state.row_titles[pane_idx].i18n_revision, revision);
    }

    #[test]
    fn row_title_text_keeps_oversized_shared_fallback() {
        let short = super::super::row_title_content(Arc::from("Speed Mod"));
        assert!(matches!(short, TextContent::Inline(_)));
        assert_eq!(short.as_str(), "Speed Mod");

        let source = Arc::<str>::from("localized row title beyond inline capacity");
        let oversized = super::super::row_title_content(Arc::clone(&source));
        assert!(matches!(
            &oversized,
            TextContent::Shared(text) if Arc::ptr_eq(text, &source)
        ));
        assert_eq!(oversized.as_str(), source.as_ref());
    }

    #[test]
    fn help_lines_retain_unicode_counts_for_reveal() {
        let lines =
            super::super::help_lines([Arc::<str>::from("Aé🙂"), Arc::<str>::from("second line")]);
        assert_eq!([lines[0].char_count, lines[1].char_count], [3, 11]);

        let partial = super::super::revealed_text(&lines[0].text, 2, lines[0].char_count);
        assert!(matches!(
            partial,
            deadlib_present::actors::TextContent::Owned(text) if text == "Aé"
        ));

        let full =
            super::super::revealed_text(&lines[0].text, lines[0].char_count, lines[0].char_count);
        assert!(matches!(
            full,
            deadlib_present::actors::TextContent::Shared(text)
                if Arc::ptr_eq(&text, &lines[0].text)
        ));
    }

    #[test]
    fn preview_texture_selection_borrows_catalog_key() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let choices = [deadlib_assets::TextureChoice::new(
            "test/judgment.png".to_owned(),
            "Test Judgment".to_owned(),
        )];
        let row = state
            .pane_mut()
            .row_map
            .get_mut(RowId::JudgmentFont)
            .expect("Judgment Font row present");
        row.selected_choice_index[P1] = 0;

        let selected = super::super::select_preview_texture(row, P1, &choices)
            .expect("selected judgment texture");

        assert!(Arc::ptr_eq(selected, &choices[0].key));
    }

    #[test]
    fn player_options_top_bar_reuses_shared_children() {
        ensure_i18n();
        let (state, _) = setup_state();
        let first = super::super::top_bar_actor(
            &state,
            crate::views::SimplyLoveVisualPolicyView::default(),
        );
        let second = super::super::top_bar_actor(
            &state,
            crate::views::SimplyLoveVisualPolicyView::default(),
        );
        let (
            deadlib_present::actors::Actor::SharedFrame {
                children: first_children,
                ..
            },
            deadlib_present::actors::Actor::SharedFrame {
                children: second_children,
                ..
            },
        ) = (first, second)
        else {
            panic!("cached Player Options bars should use shared frames");
        };

        assert!(Arc::ptr_eq(&first_children, &second_children));
    }

    #[test]
    fn dirty_row_layout_retargets_once_without_changing_destinations() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let mut effects = Vec::new();
        update(&mut state, 0.0, &asset_manager, &mut effects);
        effects.clear();
        let next_row =
            (state.pane().selected_row[P1] + 12).min(state.pane().row_map.len().saturating_sub(1));
        state.pane_mut().selected_row[P1] = next_row;

        update(&mut state, 0.0, &asset_manager, &mut effects);
        effects.clear();
        let expected = super::super::init_row_tweens(
            &state.pane().row_map,
            state.pane().selected_row,
            state.active,
            state.option_masks,
            state.policy,
            state.viewport,
        );
        for (actual, expected) in state.pane().row_tweens.iter().zip(expected) {
            assert!((actual.to_y - expected.to_y).abs() < 0.001);
            assert_eq!(actual.to_a, expected.to_a);
        }

        let key = state.pane().layout_key;
        let destinations = state
            .pane()
            .row_tweens
            .iter()
            .map(|tween| (tween.to_y, tween.to_a))
            .collect::<Vec<_>>();
        update(&mut state, 1.0 / 120.0, &asset_manager, &mut effects);
        assert_eq!(state.pane().layout_key, key);
        assert_eq!(
            state
                .pane()
                .row_tweens
                .iter()
                .map(|tween| (tween.to_y, tween.to_a))
                .collect::<Vec<_>>(),
            destinations
        );
    }

    #[test]
    fn heart_rate_choices_keep_saved_devices_that_are_not_broadcasting() {
        ensure_i18n();
        let selected_ids = [Some("saved-id".to_owned()), None];
        let devices = super::HeartRateDevicesView {
            supported: true,
            scanning: true,
            devices: vec![super::HeartRateDeviceView {
                id: "nearby-id".to_owned(),
                label: "Nearby HRM".to_owned(),
            }],
            error: None,
            readings: [super::HeartRateReadingView::default(); 2],
        };

        let (choices, ids) = super::heart_rate_choices(&devices, &selected_ids);

        assert_eq!(
            ids,
            vec![
                None,
                Some("nearby-id".to_owned()),
                Some("saved-id".to_owned())
            ]
        );
        assert_eq!(choices[1], "Nearby HRM");
        assert_eq!(choices[2], "Saved HRM");
        assert!(choices.iter().all(|choice| !choice.contains("saved-id")));
    }

    #[test]
    fn max_heart_rate_row_tracks_monitor_visibility_and_persists_edits() {
        ensure_i18n();
        let mut init_view = test_init_view();
        init_view.policy.heart_rate_monitors = true;
        init_view.players[P1].heart_rate_device_id = Some("saved-id".to_owned());
        init_view.players[P1].max_heart_rate = 205;
        let (mut state, _) = setup_state_with(init_view);

        let max_row_idx = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::MaxHeartRate)
            .expect("Max Heart Rate row present");
        let visibility = row_visibility(
            &state.pane().row_map,
            state.active,
            state.option_masks,
            false,
        );
        assert!(is_row_visible(
            &state.pane().row_map,
            max_row_idx,
            visibility
        ));
        let max_heart_rate_row = state
            .pane()
            .row_map
            .get(RowId::MaxHeartRate)
            .expect("Max Heart Rate row present");
        assert_eq!(
            max_heart_rate_row.selected_choice_index[P1],
            usize::from(205 - deadsync_profile::MAX_HEART_RATE_MIN)
        );
        assert!(
            max_heart_rate_row
                .choices
                .iter()
                .all(|choice| matches!(choice, TextContent::InlineU16(_)))
        );

        state.pane_mut().selected_row[P1] = max_row_idx;
        super::super::dispatch_behavior_delta(&mut state, P1, 1, super::NavWrap::Clamp);
        assert_eq!(state.max_heart_rate[P1], 206);
        assert!(matches!(
            &state.pending_effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::UpdatePlayerOptions {
                    side: PlayerSide::P1,
                    max_heart_rate: 206,
                    ..
                }
            ))
        ));

        let monitor_row_idx = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::HeartRateMonitor)
            .expect("Heart Rate Monitor row present");
        state.pane_mut().selected_row[P1] = monitor_row_idx;
        super::super::dispatch_behavior_delta(&mut state, P1, -1, super::NavWrap::Clamp);
        assert_eq!(state.heart_rate_device_ids[P1], None);
        let visibility = row_visibility(
            &state.pane().row_map,
            state.active,
            state.option_masks,
            false,
        );
        assert!(!is_row_visible(
            &state.pane().row_map,
            max_row_idx,
            visibility
        ));
    }

    fn assert_sfx(effect: &ThemeEffect, expected_path: &str) {
        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if *path == expected_path
        ));
    }

    fn assert_profile_update_then_sfx(
        effects: &[ThemeEffect],
        side: PlayerSide,
        options_data: &PlayerOptionsData,
        selected_hrm: &Option<String>,
        max_heart_rate: u16,
    ) {
        assert_eq!(effects.len(), 2);
        let ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::UpdatePlayerOptions {
                side: request_side,
                options,
                heart_rate_device_id,
                max_heart_rate: requested_max_heart_rate,
                ..
            },
        )) = &effects[0]
        else {
            panic!("changed player options should be persisted before feedback");
        };
        assert_eq!(*request_side, side);
        assert_eq!(options.as_ref(), options_data);
        assert_eq!(heart_rate_device_id, selected_hrm);
        assert_eq!(*requested_max_heart_rate, max_heart_rate);
        assert_sfx(&effects[1], "assets/sounds/change_value.ogg");
    }

    #[test]
    fn queued_audio_requests_precede_navigation() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        queue_audio(&mut state, AudioRequest::SetMusicRate(1.25));
        queue_sfx(&mut state, "assets/sounds/change_value.ogg");
        queue_sfx(&mut state, "assets/sounds/start.ogg");

        let pending_capacity = state.pending_effects.capacity();
        let mut effects = Vec::with_capacity(4);
        append_pending_effects(
            &mut state,
            ThemeEffect::Navigate(Screen::Gameplay),
            &mut effects,
        );
        assert_eq!(effects.len(), 4);
        assert!(matches!(
            effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::SetMusicRate(rate)
            )) if rate == 1.25
        ));
        assert_sfx(&effects[1], "assets/sounds/change_value.ogg");
        assert_sfx(&effects[2], "assets/sounds/start.ogg");
        assert!(matches!(
            effects[3],
            ThemeEffect::Navigate(Screen::Gameplay)
        ));
        assert!(state.pending_effects.is_empty());
        assert_eq!(state.pending_effects.capacity(), pending_capacity);
    }

    #[test]
    fn music_rate_request_precedes_change_sfx() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let rate_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::MusicRate)
            .expect("Music Rate should be in Main pane");
        state.pane_mut().selected_row[P1] = rate_row;
        state.pane_mut().prev_selected_row[P1] = rate_row;
        let before = state.music_rate;
        let active = session_active_players(&state);
        super::super::prepare_presentation(&mut state, &asset_manager);
        assert!(state.pane().choice_layout_ready);

        handle_nav_event(
            &mut state,
            &asset_manager,
            active,
            P1,
            NavDirection::Right,
            true,
        );
        assert!(!state.pane().choice_layout_ready);
        let mut effects = Vec::with_capacity(4);
        update(&mut state, 0.0, &asset_manager, &mut effects);
        assert!(state.pane().choice_layout_ready);
        assert_eq!(effects.len(), 3);
        assert!(matches!(
            effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::SetMusicRate(rate)
            )) if rate == state.music_rate && rate > before
        ));
        assert!(matches!(
            effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::SetMusicRate(rate)
            )) if rate == state.music_rate && rate > before
        ));
        assert_sfx(&effects[2], "assets/sounds/change_value.ogg");
    }

    #[test]
    fn held_music_rate_repeat_reprepares_choice_layout() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let rate_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::MusicRate)
            .expect("Music Rate should be in Main pane");
        state.pane_mut().selected_row[P1] = rate_row;
        state.pane_mut().prev_selected_row[P1] = rate_row;
        let active = session_active_players(&state);
        super::super::prepare_presentation(&mut state, &asset_manager);
        let before_title = music_rate_lines(&state);

        handle_nav_event(
            &mut state,
            &asset_manager,
            active,
            P1,
            NavDirection::Right,
            true,
        );
        let after_press = state.music_rate;
        assert!(state.music_rate_text_dirty);
        assert_eq!(music_rate_lines(&state), before_title);
        let mut effects = Vec::with_capacity(8);
        update(
            &mut state,
            (NAV_INITIAL_HOLD_DELAY + Duration::from_millis(1)).as_secs_f32(),
            &asset_manager,
            &mut effects,
        );

        assert!(state.music_rate > after_press);
        assert!(state.pane().choice_layout_ready);
        assert!(!state.music_rate_text_dirty);
        assert_ne!(music_rate_lines(&state), before_title);
    }

    #[test]
    fn held_speed_mod_repeat_uses_update_dt() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        let active = session_active_players(&state);
        let speed_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::SpeedMod)
            .expect("Speed Mod should be in Main pane");
        state.pane_mut().selected_row[P1] = speed_row;
        state.pane_mut().prev_selected_row[P1] = speed_row;

        let before = state.speed_mod[P1].value;
        handle_nav_event(
            &mut state,
            &asset_manager,
            active,
            P1,
            NavDirection::Right,
            true,
        );
        let after_press = state.speed_mod[P1].value;
        assert!(after_press > before);

        let mut effects = Vec::with_capacity(4);
        update(&mut state, 0.0, &asset_manager, &mut effects);
        assert_profile_update_then_sfx(
            &effects,
            PlayerSide::P1,
            &state.player_options[P1],
            &state.heart_rate_device_ids[P1],
            state.max_heart_rate[P1],
        );
        assert_eq!(state.speed_mod[P1].value, after_press);
        let after_press_text = super::super::speed_value(&state, P1).text.clone();
        let after_press_header = super::super::speed_header(&state, P1).main.clone();
        assert_eq!(after_press_text.as_str(), state.speed_mod[P1].display());

        effects.clear();
        update(
            &mut state,
            (NAV_INITIAL_HOLD_DELAY + Duration::from_millis(1)).as_secs_f32(),
            &asset_manager,
            &mut effects,
        );
        assert_profile_update_then_sfx(
            &effects,
            PlayerSide::P1,
            &state.player_options[P1],
            &state.heart_rate_device_ids[P1],
            state.max_heart_rate[P1],
        );
        assert!(state.speed_mod[P1].value > after_press);
        let after_repeat_text = &super::super::speed_value(&state, P1).text;
        assert_ne!(after_press_text.as_str(), after_repeat_text.as_str());
        assert_eq!(after_repeat_text.as_str(), state.speed_mod[P1].display());
        assert_ne!(
            after_press_header.as_str(),
            super::super::speed_header(&state, P1).main.as_str()
        );
    }

    #[test]
    fn p2_speed_row_uses_p2_option_column() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_versus_state();
        state.speed_mod[P1] = SpeedMod {
            mod_type: SpeedModType::M,
            value: 690.0,
        };
        state.speed_mod[P2] = SpeedMod {
            mod_type: SpeedModType::M,
            value: 250.0,
        };
        super::super::prepare_presentation(&mut state, &asset_manager);

        let speed_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::SpeedMod)
            .expect("Speed Mod should be in Main pane");
        state.pane_mut().selected_row[P2] = speed_row;
        let row_y = state.pane().row_tweens[speed_row].y();
        let expected_x = player_option_column_x(P2);

        let (cursor_x, _, _, _) =
            super::cursor_dest_for_player(&state, &asset_manager, P2).unwrap();
        assert!(
            (cursor_x - expected_x).abs() < 0.01,
            "P2 cursor should use the P2 option column"
        );

        let actors = super::get_actors(&state, &asset_manager);
        let p2_text_x = actors.iter().find_map(|actor| match actor {
            deadlib_present::actors::Actor::Text {
                offset, content, z, ..
            } if *z == super::Z_ROW_FOREGROUND
                && content.as_str() == "M250"
                && (offset[1] - row_y).abs() < 0.01 =>
            {
                Some(offset[0])
            }
            _ => None,
        });
        let p2_text_x = p2_text_x.expect("P2 Speed Mod row text should render");
        assert!(
            (p2_text_x - expected_x).abs() < 0.01,
            "P2 Speed Mod row text should use the P2 option column"
        );
    }

    #[test]
    fn player_options_keeps_header_without_footer() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        super::super::prepare_presentation(&mut state, &asset_manager);
        let actors = super::get_actors(&state, &asset_manager);

        let is_screen_bar = |actor: &deadlib_present::actors::Actor, bottom: bool| {
            let (align, offset, size, z) = match actor {
                deadlib_present::actors::Actor::Frame {
                    align,
                    offset,
                    size,
                    z,
                    ..
                }
                | deadlib_present::actors::Actor::SharedFrame {
                    align,
                    offset,
                    size,
                    z,
                    ..
                } => (align, offset, size, z),
                _ => return false,
            };
            let deadlib_present::actors::SizeSpec::Px(h) = size[1] else {
                return false;
            };
            let y_matches = if bottom {
                (align[1] - 1.0).abs() < 0.001
                    && (offset[1] - deadlib_present::space::screen_height()).abs() < 0.001
            } else {
                align[1].abs() < 0.001 && offset[1].abs() < 0.001
            };
            *z == 120 && (h - 32.0).abs() < 0.001 && y_matches
        };

        assert!(
            actors.iter().any(|actor| is_screen_bar(actor, false)),
            "ScreenPlayerOptions should keep the header"
        );
        assert!(
            !actors.iter().any(|actor| is_screen_bar(actor, true)),
            "ScreenPlayerOptions metrics hide the footer"
        );
    }

    #[test]
    fn versus_shared_cursor_rings_stack_by_player() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_versus_state();

        let exit_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Exit)
            .expect("Exit should be in Main pane");
        state.pane_mut().selected_row = [exit_row, exit_row];

        let rect = super::CursorRect::new(100.0, 50.0, 40.0, 20.0);
        let pane = state.pane_mut();
        pane.cursor_initialized = [true, true];
        pane.cursor_from = [rect, rect];
        pane.cursor_to = [rect, rect];
        pane.cursor_t = [1.0, 1.0];

        let mut actors = Vec::new();
        super::draw_cursor_ring(&mut actors, &state, [true, true], exit_row, 1.0);
        assert_eq!(actors.len(), 8, "two 4-sided cursor rings should draw");

        let sprite_y = |idx: usize| match &actors[idx] {
            deadlib_present::actors::Actor::Sprite { offset, .. } => offset[1],
            _ => panic!("cursor ring actor should be a quad sprite"),
        };
        let p1_top_y = sprite_y(0);
        let p2_top_y = sprite_y(4);
        assert!(
            p1_top_y < p2_top_y,
            "Arrow Cloud metrics place P1 one pixel above P2"
        );
        assert!(
            (p2_top_y - p1_top_y - 2.0).abs() < 0.001,
            "P1/P2 cursor centers should differ by two pixels"
        );
    }

    #[test]
    fn dispatch_with_zero_delta_commits_choice() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::BackgroundFilter)
            .expect("BackgroundFilter should be in Main pane");

        // Pre-set to Off (index 0) so we can detect a write
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::BackgroundFilter)
            .unwrap()
            .selected_choice_index[P1] = 0;
        state.player_options[P1].background_filter = BackgroundFilter::from_percent(95);
        state.pane_mut().selected_row[P1] = row_index;

        // delta=0 should still apply the current choice
        super::change_choice_for_player(&mut state, P1, 0, super::NavWrap::Wrap);

        assert_eq!(
            state.player_options[P1].background_filter,
            BackgroundFilter::OFF,
            "delta=0 must apply the current selected index to the profile"
        );
    }

    #[test]
    fn dedicated_menu_right_edits_value_in_arcade_player_options() {
        // ITG ScreenOptions uses ArcadeOptionsNavigation, not
        // ThreeKeyNavigation, to select the Player Options navigation mode.
        // NAV_THREE_KEY keeps Left/Right on the current row and uses Start to
        // move between rows.
        ensure_i18n();
        use deadsync_core::input::InputSource;
        use deadsync_input::{InputEvent, VirtualAction};
        use std::time::Instant;

        let press = |action| {
            let now = Instant::now();
            InputEvent::new(action, 0, true, InputSource::Keyboard, now, 0, now, now)
        };

        let (mut state, asset_manager) = setup_state();
        state.policy.arcade_navigation = true;
        let speed_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::SpeedMod)
            .expect("Speed Mod should be in Main pane");
        state.pane_mut().selected_row[P1] = speed_row;
        state.pane_mut().prev_selected_row[P1] = speed_row;

        let before_val = state.speed_mod[P1].value;
        let mut effects = Vec::new();
        super::super::input::handle_input(
            &mut state,
            &asset_manager,
            &press(VirtualAction::p1_menu_right),
            &mut effects,
        );

        assert_eq!(
            state.pane().selected_row[P1],
            speed_row,
            "MenuRight must not move the row cursor in NAV_THREE_KEY"
        );
        assert!(
            state.speed_mod[P1].value > before_val,
            "MenuRight must change the selected row's value (was {before_val}, now {})",
            state.speed_mod[P1].value
        );
    }

    #[test]
    fn dispatch_what_comes_next_cycles_and_mirrors() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        super::super::prepare_presentation(&mut state, &asset_manager);

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::WhatComesNext)
            .expect("WhatComesNext should be in Main pane");

        state.pane_mut().selected_row[P1] = row_index;
        let initial = state
            .pane()
            .row_map
            .get(RowId::WhatComesNext)
            .unwrap()
            .selected_choice_index[P1];

        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);

        let row = state.pane().row_map.get(RowId::WhatComesNext).unwrap();
        let n = row.choices.len();
        let expected = (initial + 1) % n;
        assert_eq!(
            row.selected_choice_index[0], expected,
            "P1 slot should advance"
        );
        assert_eq!(
            row.selected_choice_index[1], expected,
            "P2 slot should mirror"
        );
    }

    #[test]
    fn dispatch_bitmask_via_toggle() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        // Inline Scroll binding (toggle-capable) for this dispatch test.
        // Mirrors the shape of the production SCROLL binding without
        // taking a dependency on the panes module's private constants.
        let scroll_binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |_| 0,
                get_active: |m| u32::from(m.scroll.bits()),
                set_active: |m, b| {
                    m.scroll = ScrollMask::from_bits_retain(b as u8);
                },
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, _, _| {},
                bit_mapping: BitMapping::Sequential { width: 5 },
                sync_visibility: false,
            },
        };
        let scroll_row = Row {
            id: RowId::Scroll,
            behavior: super::RowBehavior::Bitmask(scroll_binding),
            name: lookup_key("PlayerOptions", "Scroll"),
            choices: boxed_texts(&["Reverse", "Split", "Alternate", "Cross", "Centered"]),
            selected_choice_index: [0, 0],
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        };
        state.pane_mut().row_map.display_order.push(RowId::Scroll);
        state.pane_mut().row_map.insert(scroll_row);
        let row_index = state.pane().row_map.display_order().len() - 1;
        state.pane_mut().selected_row[P1] = row_index;
        state.option_masks[P1].scroll = ScrollMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_ne!(
            state.option_masks[P1].scroll,
            ScrollMask::empty(),
            "Scroll bitmask should have been toggled"
        );
    }

    #[test]
    fn dispatch_judgment_tilt_marks_visibility_change() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();

        // Insert JudgmentTilt and JudgmentTiltIntensity into the row_map.
        let tilt_binding = super::ChoiceBinding::<bool> {
            apply: |p, v| {
                p.judgment_tilt = v;
                super::Outcome::persisted_with_visibility()
            },
            init: None,
        };
        let tilt_row = Row {
            id: RowId::JudgmentTilt,
            behavior: super::RowBehavior::Cycle(super::CycleBinding::Bool(tilt_binding)),
            name: lookup_key("PlayerOptions", "JudgmentTilt"),
            choices: boxed_texts(&["No", "Yes"]),
            selected_choice_index: [0, 0],
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        };
        let tilt_intensity_row = test_row(
            RowId::JudgmentTiltIntensity,
            lookup_key("PlayerOptions", "JudgmentTiltIntensity"),
            &["1.0", "2.0"],
            [0, 0],
        );
        state
            .pane_mut()
            .row_map
            .display_order
            .push(RowId::JudgmentTilt);
        state.pane_mut().row_map.insert(tilt_row);
        state
            .pane_mut()
            .row_map
            .display_order
            .push(RowId::JudgmentTiltIntensity);
        state.pane_mut().row_map.insert(tilt_intensity_row);
        super::super::prepare_presentation(&mut state, &asset_manager);

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::JudgmentTilt)
            .unwrap();
        state.pane_mut().selected_row[P1] = row_index;

        let active = session_active_players(&state);
        // Initially JudgmentTilt=0 (off) so JudgmentTiltIntensity should be hidden.
        assert!(
            !judgment_tilt_options_visible(&state.pane().row_map, active),
            "JudgmentTiltIntensity should start hidden"
        );

        // Advance to index 1 (enabled) — apply returns persisted_with_visibility → syncs
        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);

        assert!(
            judgment_tilt_options_visible(&state.pane().row_map, active),
            "JudgmentTiltIntensity should be visible after enabling JudgmentTilt"
        );
    }

    #[test]
    fn dispatch_cycle_index_advances_per_player_only() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::BackgroundFilter)
            .expect("BackgroundFilter should be in Main pane");

        // Pin both slots at index 0 so a P1 advance is unambiguously detectable.
        let row = state
            .pane_mut()
            .row_map
            .get_mut(RowId::BackgroundFilter)
            .unwrap();
        row.selected_choice_index = [0, 0];
        let n = row.choices.len();
        assert!(n >= 2, "BackgroundFilter should have at least 2 choices");
        state.pane_mut().selected_row[P1] = row_index;

        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);

        let row = state.pane().row_map.get(RowId::BackgroundFilter).unwrap();
        assert_eq!(row.selected_choice_index[0], 1, "P1 should have advanced");
        assert_eq!(
            row.selected_choice_index[1], 0,
            "non-mirrored Numeric must not touch P2's slot"
        );
    }

    #[test]
    fn dispatch_wraps_at_choice_bounds() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::BackgroundFilter)
            .expect("BackgroundFilter should be in Main pane");
        state.pane_mut().selected_row[P1] = row_index;

        let n = state
            .pane()
            .row_map
            .get(RowId::BackgroundFilter)
            .unwrap()
            .choices
            .len();
        assert!(n >= 2, "wrap test needs at least 2 choices");

        // Forward wrap: last → 0
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::BackgroundFilter)
            .unwrap()
            .selected_choice_index[P1] = n - 1;
        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);
        assert_eq!(
            state
                .pane()
                .row_map
                .get(RowId::BackgroundFilter)
                .unwrap()
                .selected_choice_index[P1],
            0,
            "delta=+1 at last index should wrap to 0"
        );

        // Backward wrap: 0 → last
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::BackgroundFilter)
            .unwrap()
            .selected_choice_index[P1] = 0;
        super::change_choice_for_player(&mut state, P1, -1, super::NavWrap::Wrap);
        assert_eq!(
            state
                .pane()
                .row_map
                .get(RowId::BackgroundFilter)
                .unwrap()
                .selected_choice_index[P1],
            n - 1,
            "delta=-1 at index 0 should wrap to last"
        );
    }

    #[test]
    fn dispatch_on_exit_action_is_no_op_for_delta() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Exit)
            .expect("Exit should be in Main pane");
        state.pane_mut().selected_row[P1] = row_index;

        let before = state
            .pane()
            .row_map
            .get(RowId::Exit)
            .unwrap()
            .selected_choice_index;

        // RowBehavior::Exit returns Outcome::NONE so the dispatcher must not panic,
        // mutate the row, or play SFX (which would panic — audio uninit in tests).
        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);
        super::change_choice_for_player(&mut state, P1, -3, super::NavWrap::Wrap);

        let after = state
            .pane()
            .row_map
            .get(RowId::Exit)
            .unwrap()
            .selected_choice_index;
        assert_eq!(
            before, after,
            "RowBehavior::Exit must not advance its own choice index"
        );
    }

    #[test]
    fn versus_exit_requires_both_players_on_exit_row() {
        ensure_i18n();
        let (mut state, _) = setup_versus_state();

        let exit_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Exit)
            .expect("Exit should be in Main pane");
        assert!(exit_row > 0, "Exit should follow WhatComesNext");
        let other_row = exit_row - 1;
        state.pane_mut().selected_row[P1] = exit_row;
        state.pane_mut().selected_row[P2] = other_row;

        let active = session_active_players(&state);
        assert_eq!(
            active,
            [true, true],
            "versus setup should activate both players"
        );

        let action = handle_start_event(&mut state, active, P1);
        assert!(
            matches!(action, None),
            "ITG parity: pressing Exit in versus is a no-op until both players are on the last row"
        );
        assert_eq!(state.pane().selected_row[P1], exit_row);
        assert_eq!(state.pane().selected_row[P2], other_row);
    }

    #[test]
    fn versus_exit_navigates_once_both_players_are_on_exit_row() {
        ensure_i18n();
        let (mut state, _) = setup_versus_state();

        let exit_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Exit)
            .expect("Exit should be in Main pane");
        state.pane_mut().selected_row = [exit_row, exit_row];

        let active = session_active_players(&state);
        let action = handle_start_event(&mut state, active, P2);
        assert!(
            matches!(action, Some(ThemeEffect::Navigate(Screen::Gameplay))),
            "once both players are on Exit, either player should be able to leave the screen"
        );
    }

    #[test]
    fn practice_exit_starts_practice_from_player_options() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        state.return_screen = Screen::Practice;

        let exit_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Exit)
            .expect("Exit should be in Main pane");
        state.pane_mut().selected_row[P1] = exit_row;

        let active = [true, false];
        let action = handle_start_event(&mut state, active, P1);
        assert!(
            matches!(action, Some(ThemeEffect::Navigate(Screen::Practice))),
            "practice-launched player options should start Practice, not Gameplay"
        );
    }

    #[test]
    fn practice_choose_different_returns_to_select_music() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        state.return_screen = Screen::Practice;

        let exit_row = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::Exit)
            .expect("Exit should be in Main pane");
        state.pane_mut().selected_row[P1] = exit_row;
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::WhatComesNext)
            .unwrap()
            .selected_choice_index[P1] = 1;

        let active = [true, false];
        let action = handle_start_event(&mut state, active, P1);
        assert!(
            matches!(action, Some(ThemeEffect::Navigate(Screen::SelectMusic))),
            "choose different song from practice options should return to the wheel"
        );
    }

    #[test]
    fn what_comes_next_indices_route_without_localized_text() {
        for (current, choice, target) in [
            (OptionsPane::Main, 2, OptionsPane::Display),
            (OptionsPane::Main, 3, OptionsPane::Advanced),
            (OptionsPane::Main, 4, OptionsPane::Uncommon),
            (OptionsPane::Display, 2, OptionsPane::Main),
            (OptionsPane::Display, 3, OptionsPane::Advanced),
            (OptionsPane::Display, 4, OptionsPane::Uncommon),
            (OptionsPane::Advanced, 2, OptionsPane::Main),
            (OptionsPane::Advanced, 3, OptionsPane::Display),
            (OptionsPane::Advanced, 4, OptionsPane::Uncommon),
            (OptionsPane::Uncommon, 2, OptionsPane::Main),
            (OptionsPane::Uncommon, 3, OptionsPane::Display),
            (OptionsPane::Uncommon, 4, OptionsPane::Advanced),
        ] {
            assert_eq!(what_comes_next_pane(current, choice), Some(target));
        }
        assert_eq!(what_comes_next_pane(OptionsPane::Main, 0), None);
        assert_eq!(what_comes_next_pane(OptionsPane::Main, 1), None);
        assert_eq!(what_comes_next_pane(OptionsPane::Main, 5), None);
    }

    #[test]
    fn dispatch_on_bitmask_via_delta_is_no_op() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        // Insert a Bitmask row (Scroll lives in the Advanced pane, so attach it
        // to the Main row_map directly for this isolated test).
        let scroll_binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |_| 0,
                get_active: |m| u32::from(m.scroll.bits()),
                set_active: |m, b| {
                    m.scroll = ScrollMask::from_bits_retain(b as u8);
                },
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, _, _| {},
                bit_mapping: BitMapping::Sequential { width: 5 },
                sync_visibility: false,
            },
        };
        let scroll_row = Row {
            id: RowId::Scroll,
            behavior: super::RowBehavior::Bitmask(scroll_binding),
            name: lookup_key("PlayerOptions", "Scroll"),
            choices: boxed_texts(&["Reverse", "Split", "Alternate", "Cross", "Centered"]),
            selected_choice_index: [2, 0],
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        };
        state.pane_mut().row_map.display_order.push(RowId::Scroll);
        state.pane_mut().row_map.insert(scroll_row);
        let row_index = state.pane().row_map.display_order().len() - 1;
        state.pane_mut().selected_row[P1] = row_index;
        state.option_masks[P1].scroll = ScrollMask::empty();
        state.option_masks[P2].scroll = ScrollMask::empty();

        // L/R on a bitmask row returns Outcome::NONE — mask must not change,
        // and no SFX should be played (audio uninit in tests would panic).
        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);
        super::change_choice_for_player(&mut state, P1, -1, super::NavWrap::Wrap);

        assert_eq!(
            [state.option_masks[P1].scroll, state.option_masks[P2].scroll],
            [ScrollMask::empty(), ScrollMask::empty()],
            "delta on Bitmask row must not toggle the mask"
        );
        // selected_choice_index is also untouched (cycle_choice_index never runs)
        assert_eq!(
            state
                .pane()
                .row_map
                .get(RowId::Scroll)
                .unwrap()
                .selected_choice_index,
            [2, 0],
            "Bitmask delta must not advance the row's selected_choice_index either"
        );
    }

    fn build_all_pane_row_maps(state: &super::State) -> Vec<(super::OptionsPane, RowMap)> {
        let noteskin_names = test_noteskin_catalog().names;
        let heart_rate_choices = vec!["Off".to_owned()];
        [
            super::OptionsPane::Main,
            super::OptionsPane::Display,
            super::OptionsPane::Advanced,
            super::OptionsPane::Uncommon,
        ]
        .iter()
        .map(|&pane| {
            let map = super::build_rows(
                &state.song,
                &state.speed_mod[P1],
                state.chart_steps_index,
                [0; 2],
                state.music_rate,
                pane,
                &noteskin_names,
                &[],
                &[],
                &heart_rate_choices,
                Screen::SelectMusic,
                state.fixed_stepchart.as_ref(),
                state.play_style,
                state.persisted_player_idx,
                state.policy.scorebox_available,
                true,
            );
            (pane, map)
        })
        .collect()
    }

    fn advanced_step_statistics_choices(
        state: &super::State,
        return_screen: Screen,
    ) -> Vec<String> {
        let noteskin_names = test_noteskin_catalog().names;
        let row_map = super::build_rows(
            &state.song,
            &state.speed_mod[P1],
            state.chart_steps_index,
            [0; 2],
            state.music_rate,
            super::OptionsPane::Advanced,
            &noteskin_names,
            &[],
            &[],
            &[],
            return_screen,
            state.fixed_stepchart.as_ref(),
            state.play_style,
            state.persisted_player_idx,
            state.policy.scorebox_available,
            true,
        );
        row_map
            .get(RowId::DataVisualizations)
            .expect("Step Statistics row present")
            .choices
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn course_options_label_pack_info_as_course_banner() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();

        let normal = advanced_step_statistics_choices(&state, Screen::SelectMusic);
        let course = advanced_step_statistics_choices(&state, Screen::SelectCourse);

        assert_eq!(
            normal[4],
            crate::i18n::tr("PlayerOptions", "StepStatisticsPackInfo").as_ref()
        );
        assert_eq!(
            course[4],
            crate::i18n::tr("PlayerOptions", "StepStatisticsCourseBanner").as_ref()
        );
    }

    #[test]
    fn results_extras_include_post_fail_scatter_dimming() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();
        let rows = build_all_pane_row_maps(&state);
        let advanced = rows
            .iter()
            .find_map(|(pane, rows)| (*pane == OptionsPane::Advanced).then_some(rows))
            .expect("Advanced pane present");
        let choices = &advanced
            .get(RowId::ResultsExtras)
            .expect("Results Extras row present")
            .choices;

        assert_eq!(choices.len(), 4);
        assert_eq!(choices[3].as_ref(), crate::i18n::tr("PlayerOptions", "ResultsExtrasGolf").as_ref());
        assert_eq!(
            choices[2].as_ref(),
            crate::i18n::tr("PlayerOptions", "ResultsExtrasDimPostFailScatter").as_ref()
        );
    }

    #[test]
    fn display_pane_owns_display_rows_and_main_keeps_shared_rows() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();
        let maps = build_all_pane_row_maps(&state);
        let row_map_for = |pane| {
            maps.iter()
                .find(|(p, _)| *p == pane)
                .map(|(_, map)| map)
                .unwrap()
        };
        let main = row_map_for(super::OptionsPane::Main);
        let display = row_map_for(super::OptionsPane::Display);
        let advanced = row_map_for(super::OptionsPane::Advanced);

        for id in [
            RowId::Mini,
            RowId::Perspective,
            RowId::NoteSkin,
            RowId::JudgmentFont,
            RowId::ComboFont,
            RowId::HoldJudgment,
            RowId::HeldGraphic,
            RowId::BackgroundFilter,
        ] {
            assert!(main.get(id).is_some(), "{id:?} should remain in Main");
            assert!(display.get(id).is_some(), "{id:?} should be in Display");
        }

        for id in [
            RowId::Spacing,
            RowId::MineSkin,
            RowId::ReceptorSkin,
            RowId::TapExplosionSkin,
            RowId::TapExplosionOptions,
            RowId::JudgmentColors,
            RowId::JudgmentAnimation,
            RowId::JudgmentOffsetX,
            RowId::JudgmentOffsetY,
            RowId::ComboOffsetX,
            RowId::ComboOffsetY,
            RowId::NoteFieldOffsetX,
            RowId::NoteFieldOffsetY,
        ] {
            assert!(main.get(id).is_none(), "{id:?} should move out of Main");
            assert!(display.get(id).is_some(), "{id:?} should be in Display");
        }

        for id in [
            RowId::CenterTick,
            RowId::AverageErrorBarIntensity,
            RowId::AverageErrorBarInterval,
        ] {
            assert!(main.get(id).is_none(), "{id:?} should stay out of Main");
            assert!(advanced.get(id).is_some(), "{id:?} should be in Advanced");
        }
    }

    #[test]
    fn main_what_comes_next_lists_display_before_advanced() {
        ensure_i18n();
        let choices = panes::what_comes_next_choices(super::OptionsPane::Main, Screen::SelectMusic);
        assert_eq!(
            choices,
            vec![
                crate::i18n::tr("PlayerOptions", "WhatComesNextGameplay").to_string(),
                crate::i18n::tr("PlayerOptions", "ChooseDifferentSong").to_string(),
                crate::i18n::tr("PlayerOptions", "WhatComesNextDisplayModifiers").to_string(),
                crate::i18n::tr("PlayerOptions", "WhatComesNextAdvancedModifiers").to_string(),
                crate::i18n::tr("PlayerOptions", "WhatComesNextUncommonModifiers").to_string(),
            ],
        );
    }

    #[test]
    fn pane_switch_refreshes_shared_row_defaults() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        state.player_options[P1].mini_percent = 37;
        state.panes[super::OptionsPane::Display.index()]
            .row_map
            .get_mut(RowId::Mini)
            .unwrap()
            .selected_choice_index[P1] = 0;

        super::apply_pane(&mut state, super::OptionsPane::Display);

        assert_choice_at_cursor(&state.pane().row_map, RowId::Mini, "37%");
    }

    #[test]
    fn pane_switch_resets_what_comes_next_to_gameplay() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        let gameplay = crate::i18n::tr("PlayerOptions", "WhatComesNextGameplay");

        for pane in [
            super::OptionsPane::Display,
            super::OptionsPane::Advanced,
            super::OptionsPane::Uncommon,
        ] {
            let row = state.panes[pane.index()]
                .row_map
                .get_mut(RowId::WhatComesNext)
                .unwrap();
            row.selected_choice_index = [2, 2];

            super::apply_pane(&mut state, pane);

            let row = state.pane().row_map.get(RowId::WhatComesNext).unwrap();
            for player_idx in [P1, P2] {
                assert_eq!(row.selected_choice_index[player_idx], 0);
                assert_eq!(
                    row.choices[row.selected_choice_index[player_idx]].as_ref(),
                    gameplay.as_ref()
                );
            }
        }
    }

    #[test]
    fn every_built_row_has_consistent_choices_and_index() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();

        for (pane, row_map) in build_all_pane_row_maps(&state) {
            for &id in row_map.display_order() {
                let row = row_map.get(id).unwrap_or_else(|| {
                    panic!("display_order references {id:?} in {pane:?} but no row stored")
                });
                assert!(
                    !row.choices.is_empty(),
                    "{pane:?}/{id:?}: row has no choices",
                );
                for (slot, &idx) in row.selected_choice_index.iter().enumerate() {
                    assert!(
                        idx < row.choices.len(),
                        "{pane:?}/{id:?}: selected_choice_index[{slot}]={idx} out of bounds (len={})",
                        row.choices.len(),
                    );
                }
            }
        }
    }

    #[test]
    fn every_rowid_is_built_in_some_pane() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();

        let mut built = [false; RowId::COUNT];
        for (_pane, row_map) in build_all_pane_row_maps(&state) {
            for &id in row_map.display_order() {
                built[id as usize] = true;
            }
        }

        // RowId is #[repr(usize)] with sequential discriminants 0..COUNT, so
        // we can enumerate every variant by transmute. Sound because every
        // value in 0..COUNT corresponds to a defined RowId variant.
        for i in 0..RowId::COUNT {
            let id: RowId = unsafe { std::mem::transmute::<usize, RowId>(i) };
            // Known orphan: defined and referenced by visibility/init code, but
            // no pane builder constructs it. Skipped here so this test can act
            // as a regression guard for *new* orphans without flagging the
            // pre-existing one. Remove this skip when GameplayExtrasMore is
            // either built or deleted.
            // Pack rows are constructed from installed manifests, outside pane builders.
            if id == RowId::GameplayExtrasMore
                || super::super::pack_options::slot_for_row(id).is_some()
            {
                continue;
            }
            assert!(
                built[i],
                "{id:?} is defined as a RowId but no pane builder constructs a Row for it",
            );
        }
    }

    #[test]
    fn dispatch_mirror_flag_off_keeps_per_player_index() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        // BackgroundFilter is a Numeric row with mirror_across_players: false.
        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::BackgroundFilter)
            .expect("BackgroundFilter should be in Main pane");
        state.pane_mut().selected_row[P1] = row_index;

        let row = state.pane().row_map.get(RowId::BackgroundFilter).unwrap();
        assert!(
            !row.mirror_across_players,
            "BackgroundFilter should default to per-player choice"
        );
        let p2_before = row.selected_choice_index[1];

        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);

        let row = state.pane().row_map.get(RowId::BackgroundFilter).unwrap();
        assert_eq!(
            row.selected_choice_index[1], p2_before,
            "P2 slot must not move when mirror_across_players is false"
        );
    }

    #[test]
    fn dispatch_mirror_skipped_when_apply_returns_none() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        // Insert a fixture Custom row whose apply always returns Outcome::NONE,
        // even though mirror_across_players is true. The dispatcher must NOT
        // overwrite P2 in that case.
        let custom = super::CustomBinding {
            apply: |_state, _player_idx, _id, _delta, _wrap| super::Outcome::NONE,
        };
        let mirror_row = Row {
            id: RowId::Hide,
            behavior: super::RowBehavior::Custom(custom),
            name: lookup_key("PlayerOptions", "Hide"),
            choices: boxed_texts(&["A", "B", "C"]),
            selected_choice_index: [0, 0],
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: true,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        };
        state.pane_mut().row_map.display_order.push(RowId::Hide);
        state.pane_mut().row_map.insert(mirror_row);
        let row_index = state.pane().row_map.display_order().len() - 1;
        state.pane_mut().selected_row[P1] = row_index;

        // Pre-set P2 to a distinct value to detect any incorrect overwrite.
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::Hide)
            .unwrap()
            .selected_choice_index[1] = 2;

        super::change_choice_for_player(&mut state, P1, 1, super::NavWrap::Wrap);

        let row = state.pane().row_map.get(RowId::Hide).unwrap();
        assert_eq!(
            row.selected_choice_index[1], 2,
            "P2 must keep its prior value when the Custom apply returns Outcome::NONE"
        );
    }

    #[test]
    fn inline_nav_what_comes_next_syncs_both_players_on_focus_commit() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();

        let row_index = state
            .pane()
            .row_map
            .display_order()
            .iter()
            .position(|&id| id == RowId::WhatComesNext)
            .expect("WhatComesNext should be in Main pane");
        state.pane_mut().selected_row[P1] = row_index;

        let n = state
            .pane()
            .row_map
            .get(RowId::WhatComesNext)
            .unwrap()
            .choices
            .len();
        assert!(
            n >= 2,
            "WhatComesNext needs at least 2 choices for this test"
        );

        // Reset both slots to a known starting choice and target a different one.
        state
            .pane_mut()
            .row_map
            .get_mut(RowId::WhatComesNext)
            .unwrap()
            .selected_choice_index = [0, 0];
        super::super::prepare_presentation(&mut state, &asset_manager);
        let row = state.pane().row_map.get(RowId::WhatComesNext).unwrap();
        let left_x = super::inline_nav::inline_choice_left_x_for_row(&state, row_index);
        let target = 1usize;
        let [target_x, _] = super::inline_nav::inline_choice_geometry(row, left_x, target)
            .expect("prepared inline choice center");
        state.pane_mut().inline_choice_x[P1] = target_x;

        let changed = super::inline_nav::commit_inline_focus_selection(&mut state, P1, row_index);
        assert!(changed, "commit should report a change");

        let row = state.pane().row_map.get(RowId::WhatComesNext).unwrap();
        assert_eq!(
            row.selected_choice_index,
            [target, target],
            "WhatComesNext (mirror_across_players=true) must sync both player slots on inline focus commit"
        );
    }

    #[test]
    fn inline_focus_moves_to_prepared_choice_center() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        state.current_pane = OptionsPane::Display;
        super::super::prepare_presentation(&mut state, &asset_manager);
        let row_idx = (0..state.pane().row_map.len())
            .find(|&row_idx| {
                state.pane().row_map.get_at(row_idx).is_some_and(|row| {
                    super::row_supports_inline_nav(row) && row.choices.len() >= 2
                })
            })
            .expect("Display pane has a multi-choice inline row");
        state.pane_mut().selected_row[P1] = row_idx;
        state.pane_mut().arcade_row_focus[P1] = false;
        super::inline_nav::sync_inline_intent_from_row(&mut state, P1, row_idx);
        let row = state.pane().row_map.get_at(row_idx).unwrap();
        let current = row.selected_choice_index[P1].min(row.choices.len() - 1);
        let (delta, target_idx) = if current + 1 < row.choices.len() {
            (1, current + 1)
        } else {
            (-1, current - 1)
        };
        let [target_x, _] = super::inline_nav::inline_choice_geometry(
            row,
            super::inline_nav::inline_choice_left_x_for_row(&state, row_idx),
            target_idx,
        )
        .expect("target center");

        assert!(super::inline_nav::move_inline_focus(
            &mut state,
            P1,
            delta,
            super::NavWrap::Clamp,
        ));
        assert_eq!(state.pane().inline_choice_x[P1], target_x);
    }

    #[test]
    fn scroll_to_reveal_moves_minimally_and_clamps() {
        use super::inline_nav::scroll_to_reveal;
        // Already visible: unchanged.
        assert_eq!(scroll_to_reveal(0.0, [20.0, 60.0], 100.0, 10.0, 500.0), 0.0);
        // Past the right edge: scroll just enough to keep the margin.
        assert_eq!(
            scroll_to_reveal(0.0, [150.0, 190.0], 100.0, 10.0, 500.0),
            100.0
        );
        // Past the left edge after scrolling right.
        assert_eq!(
            scroll_to_reveal(100.0, [40.0, 80.0], 100.0, 10.0, 500.0),
            30.0
        );
        // Clamped at both ends.
        assert_eq!(scroll_to_reveal(50.0, [0.0, 20.0], 100.0, 10.0, 500.0), 0.0);
        assert_eq!(
            scroll_to_reveal(0.0, [580.0, 600.0], 100.0, 10.0, 500.0),
            500.0
        );
    }

    #[test]
    fn wide_inline_row_scrolls_focused_choice_into_view() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        super::super::prepare_presentation(&mut state, &asset_manager);
        let row_idx = (0..state.pane().row_map.len())
            .find(|&row_idx| {
                state.pane().row_map.get_at(row_idx).is_some_and(|row| {
                    super::row_supports_inline_nav(row) && row.choices.len() >= 3
                })
            })
            .expect("Main pane has an inline row with three or more choices");
        // Stretch every choice so the row is far wider than its frame.
        let row_id = state.pane().row_map.id_at(row_idx);
        {
            let row = state.pane_mut().row_map.get_mut(row_id).unwrap();
            let n = row.choices.len();
            row.choice_widths = vec![400.0; n].into_boxed_slice();
            row.choice_offsets = (0..n)
                .map(|i| i as f32 * (400.0 + super::INLINE_CHOICE_SPACING))
                .collect();
            row.selected_choice_index[P1] = n - 1;
        }
        state.pane_mut().selected_row[P1] = row_idx;
        state.pane_mut().arcade_row_focus[P1] = false;
        super::inline_nav::sync_inline_intent_from_row(&mut state, P1, row_idx);
        let active = state.active;
        super::inline_nav::retarget_inline_scroll(&mut state, active, true);

        let row = state.pane().row_map.get_at(row_idx).unwrap();
        let last_choice = row.choices.len() - 1;
        let max_scroll = super::inline_nav::inline_row_max_scroll(&state, row_idx, row);
        assert!(max_scroll > 0.0);
        assert_eq!(
            super::inline_nav::inline_row_scroll(&state, row_idx),
            max_scroll
        );
        let cursor =
            super::super::cursor_dest_for_player(&state, &asset_manager, P1).expect("cursor");
        let view_left = super::inline_nav::inline_choice_left_x_for_row(&state, row_idx);
        let view_right = super::inline_nav::inline_choice_view_right();
        assert!(cursor.0 > view_left && cursor.0 < view_right);
        let row_y = state.pane().row_tweens[row_idx].y();
        let hints = |state: &super::State| -> Vec<(String, f32)> {
            super::get_actors(state, &asset_manager)
                .iter()
                .filter_map(|actor| match actor {
                    deadlib_present::actors::Actor::Text {
                        offset, content, z, ..
                    } if *z == super::Z_ROW_FOREGROUND
                        && matches!(content.as_str(), "<" | ">")
                        && (offset[1] - row_y).abs() < 0.01 =>
                    {
                        Some((content.as_str().to_owned(), offset[0]))
                    }
                    _ => None,
                })
                .collect()
        };
        // Scrolled to the end: only the left edge hides choices.
        assert_eq!(hints(&state), vec![("<".to_owned(), view_left)]);

        // A middle choice leaves choices hidden on both sides, and the
        // focused choice stays clear of both hints.
        {
            assert!(last_choice >= 2, "the row needs a middle choice");
            assert!(super::inline_nav::move_inline_focus(
                &mut state,
                P1,
                -1,
                super::NavWrap::Clamp,
            ));
            super::inline_nav::retarget_inline_scroll(&mut state, active, true);
            let row = state.pane().row_map.get_at(row_idx).unwrap();
            let scroll = super::inline_nav::inline_row_scroll(&state, row_idx);
            let left = view_left + row.choice_offsets[last_choice - 1] - scroll;
            let right = left + row.choice_widths[last_choice - 1];
            let slot = super::inline_nav::SCROLL_HINT_SLOT;
            assert!(left >= view_left + slot && right <= view_right - slot);
            assert_eq!(
                hints(&state),
                vec![("<".to_owned(), view_left), (">".to_owned(), view_right)]
            );
        }

        // Moving back to the first choice scrolls home again.
        let focus = super::inline_nav::focused_inline_choice_index(&state, P1, row_idx).unwrap();
        assert!(super::inline_nav::move_inline_focus(
            &mut state,
            P1,
            -(focus as isize),
            super::NavWrap::Clamp,
        ));
        super::inline_nav::retarget_inline_scroll(&mut state, active, true);
        assert_eq!(super::inline_nav::inline_row_scroll(&state, row_idx), 0.0);
        assert_eq!(hints(&state), vec![(">".to_owned(), view_right)]);
    }

    #[test]
    fn hidden_edges_follow_the_scroll() {
        use super::inline_nav::inline_row_hidden_edges;
        assert_eq!(inline_row_hidden_edges(0.0, 0.0), [false, false]);
        assert_eq!(inline_row_hidden_edges(0.0, 100.0), [false, true]);
        assert_eq!(inline_row_hidden_edges(40.0, 100.0), [true, true]);
        assert_eq!(inline_row_hidden_edges(100.0, 100.0), [true, false]);
    }

    fn cycle_test_row(choices: &[&str], initial: [usize; 2]) -> Row {
        Row {
            id: RowId::Perspective,
            behavior: RowBehavior::Exit,
            name: lookup_key("PlayerOptions", "Perspective"),
            choices: boxed_texts(choices),
            selected_choice_index: initial,
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        }
    }

    fn numeric_test_row(choices: &[&str], initial: [usize; 2]) -> Row {
        Row {
            id: RowId::Spacing,
            behavior: RowBehavior::Exit,
            name: lookup_key("PlayerOptions", "Spacing"),
            choices: boxed_texts(choices),
            selected_choice_index: initial,
            help: Box::new([]),
            choice_difficulty_indices: None,
            mirror_across_players: false,
            choice_widths: Box::new([]),
            choice_offsets: Box::new([]),
            choice_height: 0.0,
        }
    }

    #[test]
    fn init_cycle_row_from_binding_uses_init_function() {
        let binding: ChoiceBinding<usize> = ChoiceBinding::<usize> {
            apply: |_, _| super::Outcome::NONE,
            init: Some(CycleInit {
                from_profile: |_| 2,
            }),
        };
        let mut row = cycle_test_row(&["A", "B", "C", "D"], [0, 0]);
        let applied =
            init_cycle_row_from_binding(&mut row, &binding, &PlayerOptionsData::default(), P1);
        assert!(applied, "binding has init; helper must apply it");
        assert_eq!(row.selected_choice_index[P1], 2);
        assert_eq!(row.selected_choice_index[P2], 0, "P2 untouched");
    }

    #[test]
    fn init_cycle_row_from_binding_clamps_to_choices_length() {
        let binding: ChoiceBinding<usize> = ChoiceBinding::<usize> {
            apply: |_, _| super::Outcome::NONE,
            init: Some(CycleInit {
                from_profile: |_| 99,
            }),
        };
        let mut row = cycle_test_row(&["A", "B", "C"], [0, 0]);
        init_cycle_row_from_binding(&mut row, &binding, &PlayerOptionsData::default(), P1);
        assert_eq!(
            row.selected_choice_index[P1], 2,
            "out-of-range init must clamp to choices.len()-1"
        );
    }

    #[test]
    fn init_cycle_row_from_binding_returns_false_without_init() {
        let binding: ChoiceBinding<usize> = ChoiceBinding::<usize> {
            apply: |_, _| super::Outcome::NONE,
            init: None,
        };
        let mut row = cycle_test_row(&["A", "B", "C"], [1, 1]);
        let applied =
            init_cycle_row_from_binding(&mut row, &binding, &PlayerOptionsData::default(), P1);
        assert!(!applied, "no init contract => helper reports no-op");
        assert_eq!(
            row.selected_choice_index,
            [1, 1],
            "selection must be untouched when no init is wired"
        );
    }

    #[test]
    fn init_numeric_row_from_binding_finds_matching_choice() {
        let binding = NumericBinding {
            parse: super::parse_i32_percent,
            apply: |_, _| super::Outcome::NONE,
            init: Some(NumericInit {
                from_profile: |_| 50,
                format: |v| format!("{v}%"),
            }),
        };
        let mut row = numeric_test_row(&["0%", "25%", "50%", "75%", "100%"], [0, 0]);
        let applied =
            init_numeric_row_from_binding(&mut row, &binding, &PlayerOptionsData::default(), P2);
        assert!(applied);
        assert_eq!(row.selected_choice_index[P2], 2);
        assert_eq!(row.selected_choice_index[P1], 0, "P1 untouched");
    }

    #[test]
    fn init_numeric_row_from_binding_preserves_selection_on_no_match() {
        let binding = NumericBinding {
            parse: super::parse_i32_percent,
            apply: |_, _| super::Outcome::NONE,
            init: Some(NumericInit {
                from_profile: |_| 33,
                format: |v| format!("{v}%"),
            }),
        };
        let mut row = numeric_test_row(&["0%", "50%", "100%"], [1, 1]);
        let applied =
            init_numeric_row_from_binding(&mut row, &binding, &PlayerOptionsData::default(), P1);
        assert!(
            applied,
            "binding has init; helper applied it (even if no-op)"
        );
        assert_eq!(
            row.selected_choice_index,
            [1, 1],
            "no matching choice => selection preserved"
        );
    }

    #[test]
    fn init_numeric_row_from_binding_returns_false_without_init() {
        let binding = NumericBinding {
            parse: super::parse_i32_percent,
            apply: |_, _| super::Outcome::NONE,
            init: None,
        };
        let mut row = numeric_test_row(&["0%", "50%", "100%"], [1, 1]);
        let applied =
            init_numeric_row_from_binding(&mut row, &binding, &PlayerOptionsData::default(), P1);
        assert!(!applied);
        assert_eq!(row.selected_choice_index, [1, 1]);
    }

    /// End-to-end check that the cycle/numeric init dispatchers in
    /// `apply_profile_defaults` produce the same `selected_choice_index`
    /// values that the legacy hand-written if-let blocks did, for every
    /// Main pane row migrated to the binding-driven contract.
    ///
    /// Sets a non-default value on each migrated profile field so a stale
    /// `[0, 0]` result would fail the assertion.
    #[test]
    fn apply_profile_defaults_initializes_main_pane_rows_via_contracts() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();

        // Mutate every profile field whose Main pane row was migrated to the
        // CycleInit / NumericInit contract.
        let p = &mut state.player_options[P1];
        p.perspective = Perspective::Distant;
        p.combo_font = ComboFont::Unprofessional;
        p.background_filter = BackgroundFilter::from_i32(42);
        p.visual_delay_ms = 35;
        p.global_offset_shift_ms = -45;

        let profile = state.player_options[P1].clone();
        let noteskin_names = test_noteskin_catalog().names;
        let mut main_row_map = super::build_rows(
            &state.song,
            &state.speed_mod[P1],
            state.chart_steps_index,
            [0; 2],
            state.music_rate,
            super::OptionsPane::Main,
            &noteskin_names,
            &[],
            &[],
            &[],
            Screen::SelectMusic,
            state.fixed_stepchart.as_ref(),
            state.play_style,
            state.persisted_player_idx,
            state.policy.scorebox_available,
            true,
        );
        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut main_row_map, &profile, P1, &mut masks);

        // Cycle rows: assert the selected variant matches the profile value.
        assert_variant_at_cursor(
            &main_row_map,
            RowId::Perspective,
            &super::PERSPECTIVE_VARIANTS,
            profile.perspective,
        );
        assert_variant_at_cursor(
            &main_row_map,
            RowId::ComboFont,
            &super::COMBO_FONT_VARIANTS,
            profile.combo_font,
        );

        // Numeric rows: assert the choice string at the cursor matches the
        // formatted profile value (the same lookup the dispatcher does).
        assert_choice_at_cursor(&main_row_map, RowId::BackgroundFilter, "42%");
        assert_choice_at_cursor(&main_row_map, RowId::VisualDelay, "35ms");
        assert_choice_at_cursor(&main_row_map, RowId::GlobalOffsetShift, "-45ms");
    }

    #[test]
    fn apply_profile_defaults_initializes_display_pane_rows_via_contracts() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();

        let p = &mut state.player_options[P1];
        p.perspective = Perspective::Distant;
        p.combo_font = ComboFont::Unprofessional;
        p.background_filter = BackgroundFilter::from_i32(42);
        p.spacing_percent = 95;
        p.judgment_offset_x = -25;
        p.judgment_offset_y = 30;
        p.combo_offset_x = 12;
        p.combo_offset_y = -8;
        p.note_field_offset_x = 17;
        p.note_field_offset_y = -22;

        let profile = state.player_options[P1].clone();
        let noteskin_names = test_noteskin_catalog().names;
        let mut row_map = super::build_rows(
            &state.song,
            &state.speed_mod[P1],
            state.chart_steps_index,
            [0; 2],
            state.music_rate,
            super::OptionsPane::Display,
            &noteskin_names,
            &[],
            &[],
            &[],
            Screen::SelectMusic,
            state.fixed_stepchart.as_ref(),
            state.play_style,
            state.persisted_player_idx,
            state.policy.scorebox_available,
            true,
        );
        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut row_map, &profile, P1, &mut masks);

        assert_variant_at_cursor(
            &row_map,
            RowId::Perspective,
            &super::PERSPECTIVE_VARIANTS,
            profile.perspective,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::ComboFont,
            &super::COMBO_FONT_VARIANTS,
            profile.combo_font,
        );

        assert_choice_at_cursor(&row_map, RowId::BackgroundFilter, "42%");
        assert_choice_at_cursor(&row_map, RowId::Spacing, "95%");
        assert_choice_at_cursor(&row_map, RowId::JudgmentOffsetX, "-25");
        assert_choice_at_cursor(&row_map, RowId::JudgmentOffsetY, "30");
        assert_choice_at_cursor(&row_map, RowId::ComboOffsetX, "12");
        assert_choice_at_cursor(&row_map, RowId::ComboOffsetY, "-8");
        assert_choice_at_cursor(&row_map, RowId::NoteFieldOffsetX, "17");
        assert_choice_at_cursor(&row_map, RowId::NoteFieldOffsetY, "-22");
    }

    /// Numeric values outside the row's choice range (clamped by the binding's
    /// `from_profile` closure) must still land on a valid in-range choice,
    /// matching the legacy behaviour. Picks the largest representable value
    /// for each row's clamp range; the cursor must end up on the choice that
    /// formats to the clamped value.
    #[test]
    fn apply_profile_defaults_clamps_numeric_values_to_range() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();

        let p = &mut state.player_options[P1];
        p.judgment_offset_x = 10_000; // clamps to HUD_OFFSET_MAX
        p.note_field_offset_x = -10; // clamps to 0 (range 0..50)
        p.visual_delay_ms = -10_000; // clamps to -100
        p.spacing_percent = 100_000; // clamps to SPACING_PERCENT_MAX

        let profile = state.player_options[P1].clone();
        let noteskin_names = test_noteskin_catalog().names;
        let mut main_row_map = super::build_rows(
            &state.song,
            &state.speed_mod[P1],
            state.chart_steps_index,
            [0; 2],
            state.music_rate,
            super::OptionsPane::Main,
            &noteskin_names,
            &[],
            &[],
            &[],
            Screen::SelectMusic,
            state.fixed_stepchart.as_ref(),
            state.play_style,
            state.persisted_player_idx,
            state.policy.scorebox_available,
            true,
        );
        let mut display_row_map = super::build_rows(
            &state.song,
            &state.speed_mod[P1],
            state.chart_steps_index,
            [0; 2],
            state.music_rate,
            super::OptionsPane::Display,
            &noteskin_names,
            &[],
            &[],
            &[],
            Screen::SelectMusic,
            state.fixed_stepchart.as_ref(),
            state.play_style,
            state.persisted_player_idx,
            state.policy.scorebox_available,
            true,
        );
        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut main_row_map, &profile, P1, &mut masks);
        panes::apply_profile_defaults(&mut display_row_map, &profile, P1, &mut masks);

        assert_choice_at_cursor(
            &display_row_map,
            RowId::JudgmentOffsetX,
            &HUD_OFFSET_MAX.to_string(),
        );
        assert_choice_at_cursor(&display_row_map, RowId::NoteFieldOffsetX, "0");
        assert_choice_at_cursor(&main_row_map, RowId::VisualDelay, "-100ms");
        assert_choice_at_cursor(
            &display_row_map,
            RowId::Spacing,
            &format!("{}%", super::SPACING_PERCENT_MAX),
        );
    }

    #[test]
    fn golf_master_switch_hides_player_choices_without_clearing_preferences() {
        ensure_i18n();
        let (state, _) = setup_state();
        for enabled in [false, true] {
            for scorebox in [false, true] {
                let mut rows = panes::build_rows(
                    &state.song,
                    &state.speed_mod[P1],
                    state.chart_steps_index,
                    [0; 2],
                    state.music_rate,
                    OptionsPane::Advanced,
                    &[],
                    &[],
                    &[],
                    &[],
                    Screen::SelectMusic,
                    state.fixed_stepchart.as_ref(),
                    state.play_style,
                    state.persisted_player_idx,
                    scorebox,
                    enabled,
                );
                let mut preferences = PlayerOptionsData {
                    show_golf_score: true,
                    show_golf_results: true,
                    ..Default::default()
                };
                let mut masks = [PlayerOptionMasks::default(); 2];
                panes::apply_profile_defaults(&mut rows, &preferences, P1, &mut masks[P1]);
                let visibility = super::super::row_visibility(
                    &rows,
                    [true, false],
                    masks,
                    crate::views::PlayerOptionsPolicyView {
                        golf_enabled: enabled,
                        ..Default::default()
                    },
                );
                assert_eq!(visibility.show_golf_options, enabled);
                assert_eq!(
                    rows.get(RowId::GameplayExtras).unwrap().choices.len(),
                    6 + usize::from(scorebox) + usize::from(enabled)
                );
                assert_eq!(
                    rows.get(RowId::ResultsExtras).unwrap().choices.len(),
                    3 + usize::from(enabled)
                );
                for id in [RowId::GameplayExtras, RowId::ResultsExtras] {
                    let RowBehavior::Bitmask(BitmaskBinding::Generic { init, writeback }) =
                        rows.get(id).unwrap().behavior
                    else {
                        panic!("extras must use a bitmask");
                    };
                    let bits = (init.get_active)(&masks[P1]) ^ 1;
                    (writeback.project)(&mut masks[P1], &mut preferences, bits);
                }
                assert!(preferences.show_golf_score && preferences.show_golf_results);
            }
        }
    }

    #[test]
    fn golf_extras_default_on_and_keep_independent_player_choices() {
        ensure_i18n();
        let (state, _assets) = setup_state();
        for scorebox_available in [false, true] {
            let mut rows = panes::build_rows(
                &state.song, &state.speed_mod[P1], state.chart_steps_index,
                [0; 2], state.music_rate, OptionsPane::Advanced, &[], &[], &[], &[],
                Screen::SelectMusic, state.fixed_stepchart.as_ref(), state.play_style,
                state.persisted_player_idx, scorebox_available,
                true,
            );
            let defaults = PlayerOptionsData {
                show_golf_score: false,
                show_golf_results: false,
                ..PlayerOptionsData::default()
            };
            let mut masks = [PlayerOptionMasks::default(); 2];
            panes::apply_profile_defaults(&mut rows, &defaults, P1, &mut masks[P1]);
            panes::apply_profile_defaults(&mut rows, &defaults, P2, &mut masks[P2]);
            let visibility = row_visibility(&rows, [true, true], masks, false);
            assert!(!visibility.show_golf_options);
            assert!(!masks[P1].gameplay_extras.contains(GameplayExtrasMask::GOLF_SCORE));
            let p2 = PlayerOptionsData { show_golf_score: true, golf_all_charts: true, golf_stroke_feedback: true, show_golf_results: true, ..defaults };
            panes::apply_profile_defaults(&mut rows, &p2, P2, &mut masks[P2]);
            let visibility = row_visibility(&rows, [true, true], masks, false);
            assert!(visibility.show_golf_options);
            assert!(!masks[P1].gameplay_extras.contains(GameplayExtrasMask::GOLF_SCORE));
            assert!(masks[P2].gameplay_extras.contains(GameplayExtrasMask::GOLF_SCORE));
            let extras = rows.get(RowId::GameplayExtras).unwrap();
            let golf_index = extras.choices.iter().position(|choice| choice.as_str() == "Golf Score").unwrap();
            let RowBehavior::Bitmask(BitmaskBinding::Generic { writeback, .. }) = &extras.behavior else { panic!("extras must be a bitmask") };
            assert_eq!(writeback.bit_mapping.bit_for_choice(golf_index), Some(u32::from(GameplayExtrasMask::GOLF_SCORE.bits())));
            assert_eq!(rows.get(RowId::GolfDisplay).unwrap().selected_choice_index, [0, 1]);
            assert_eq!(rows.get(RowId::GolfStrokeFeedback).unwrap().selected_choice_index, [0, 1]);
        }
    }

    #[test]
    fn apply_profile_defaults_initializes_advanced_pane_rows_via_contracts() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();

        let p = &mut state.player_options[P1];
        p.turn_option = super::TURN_OPTION_VARIANTS[1];
        p.lifemeter_type = super::LIFE_METER_TYPE_VARIANTS[1];
        p.step_statistics = StepStatisticsMask::SONG_BANNER | StepStatisticsMask::STEP_COUNTS;
        p.score_position = super::SCORE_POSITION_VARIANTS[1];
        p.score_display_mode = super::SCORE_DISPLAY_MODE_VARIANTS[1];
        p.display_scorebox = true;
        p.target_score = deadsync_profile::TargetScoreSetting::GhostData;
        p.mini_indicator_score_type = super::MINI_INDICATOR_SCORE_TYPE_VARIANTS[1];
        p.mini_indicator_subtractive_display =
            super::MINI_INDICATOR_SUBTRACTIVE_DISPLAY_VARIANTS[1];
        p.mini_indicator_size = super::MINI_INDICATOR_SIZE_VARIANTS[1];
        p.mini_indicator_color = super::MINI_INDICATOR_COLOR_VARIANTS[1];
        p.mini_indicator_position = super::MINI_INDICATOR_POSITION_VARIANTS[1];
        p.combo_colors = super::COMBO_COLORS_VARIANTS[1];
        p.combo_mode = super::COMBO_MODE_VARIANTS[1];
        p.error_bar_trim = super::ERROR_BAR_TRIM_VARIANTS[1];
        p.measure_counter = super::MEASURE_COUNTER_VARIANTS[1];
        p.measure_lines = super::MEASURE_LINES_VARIANTS[1];
        p.timing_windows = super::TIMING_WINDOWS_VARIANTS[1];
        p.transparent_density_graph_bg = true;
        p.carry_combo_between_songs = true;
        p.judgment_tilt = true;
        p.judgment_back = true;
        p.error_ms_display = true;
        p.rescore_early_hits = true;
        p.custom_fantastic_window = true;
        p.error_bar_offset_x = -25;
        p.error_bar_offset_y = 30;
        p.text_error_bar_scalable = true;
        p.text_error_bar_centered = true;
        p.text_error_bar_threshold_ms = 17;
        p.center_tick = true;
        p.short_average_error_bar_enabled = false;
        p.average_error_bar_intensity = 1.5;
        p.average_error_bar_interval_ms = 700;

        let profile = state.player_options[P1].clone();
        let noteskin_names = test_noteskin_catalog().names;
        let mut row_map = super::build_rows(
            &state.song,
            &state.speed_mod[P1],
            state.chart_steps_index,
            [0; 2],
            state.music_rate,
            super::OptionsPane::Advanced,
            &noteskin_names,
            &[],
            &[],
            &[],
            Screen::SelectMusic,
            state.fixed_stepchart.as_ref(),
            state.play_style,
            state.persisted_player_idx,
            state.policy.scorebox_available,
            true,
        );
        let mut masks = PlayerOptionMasks::default();
        panes::apply_profile_defaults(&mut row_map, &profile, P1, &mut masks);

        assert_variant_at_cursor(
            &row_map,
            RowId::Turn,
            &super::TURN_OPTION_VARIANTS,
            profile.turn_option,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::LifeMeterType,
            &super::LIFE_METER_TYPE_VARIANTS,
            profile.lifemeter_type,
        );
        assert_eq!(masks.step_statistics, profile.step_statistics);
        assert_eq!(
            row_map
                .get(RowId::DataVisualizations)
                .expect("Step Statistics row present")
                .selected_choice_index[P1],
            1,
            "Step Statistics cursor should land on the first active bit",
        );
        assert!(
            masks
                .gameplay_extras
                .contains(GameplayExtrasMask::DISPLAY_SCOREBOX),
            "Gameplay Extras Display Scorebox bit set from profile",
        );
        assert!(
            masks
                .gameplay_extras_more
                .contains(GameplayExtrasMoreMask::DISPLAY_SCOREBOX),
            "derived GameplayExtrasMore Display Scorebox bit set from sibling profile field",
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::ScorePosition,
            &super::SCORE_POSITION_VARIANTS,
            profile.score_position,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::ScoreDisplay,
            &super::SCORE_DISPLAY_MODE_VARIANTS,
            profile.score_display_mode,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::TargetScore,
            &super::TARGET_SCORE_VARIANTS,
            profile.target_score,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::IndicatorScoreType,
            &super::MINI_INDICATOR_SCORE_TYPE_VARIANTS,
            profile.mini_indicator_score_type,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::MiniIndicatorSubtractiveDisplay,
            &super::MINI_INDICATOR_SUBTRACTIVE_DISPLAY_VARIANTS,
            profile.mini_indicator_subtractive_display,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::MiniIndicatorSize,
            &super::MINI_INDICATOR_SIZE_VARIANTS,
            profile.mini_indicator_size,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::MiniIndicatorColor,
            &super::MINI_INDICATOR_COLOR_VARIANTS,
            profile.mini_indicator_color,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::MiniIndicatorPosition,
            &super::MINI_INDICATOR_POSITION_VARIANTS,
            profile.mini_indicator_position,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::ComboColors,
            &super::COMBO_COLORS_VARIANTS,
            profile.combo_colors,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::ComboColorMode,
            &super::COMBO_MODE_VARIANTS,
            profile.combo_mode,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::ErrorBarTrim,
            &super::ERROR_BAR_TRIM_VARIANTS,
            profile.error_bar_trim,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::MeasureCounter,
            &super::MEASURE_COUNTER_VARIANTS,
            profile.measure_counter,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::MeasureLines,
            &super::MEASURE_LINES_VARIANTS,
            profile.measure_lines,
        );
        assert_variant_at_cursor(
            &row_map,
            RowId::TimingWindows,
            &super::TIMING_WINDOWS_VARIANTS,
            profile.timing_windows,
        );

        for id in [
            RowId::DensityGraphBackground,
            RowId::CarryCombo,
            RowId::JudgmentTilt,
            RowId::JudgmentBehindArrows,
            RowId::OffsetIndicator,
            RowId::TextErrorBarMode,
            RowId::TextErrorBarPosition,
            RowId::CenterTick,
            RowId::RescoreEarlyHits,
            RowId::CustomBlueFantasticWindow,
        ] {
            let row = row_map
                .get(id)
                .unwrap_or_else(|| panic!("Row {id:?} missing"));
            assert_eq!(
                row.selected_choice_index[P1], 1,
                "bool row {id:?} should be at index 1 (true)"
            );
        }

        assert_choice_at_cursor(&row_map, RowId::ErrorBarOffsetX, "-25");
        assert_choice_at_cursor(&row_map, RowId::ErrorBarOffsetY, "30");
        assert_choice_at_cursor(&row_map, RowId::TextErrorBarMode, "Scalable");
        assert_choice_at_cursor(&row_map, RowId::TextErrorBarPosition, "Centered");
        assert_choice_at_cursor(&row_map, RowId::TextErrorBarThreshold, "17ms");
        assert_choice_at_cursor(&row_map, RowId::CenterTick, "On");
        assert_choice_at_cursor(&row_map, RowId::ShortAverageErrorBar, "Off");
        assert_choice_at_cursor(&row_map, RowId::AverageErrorBarIntensity, "1.50x");
        assert_choice_at_cursor(&row_map, RowId::AverageErrorBarInterval, "700ms");
    }

    fn assert_choice_at_cursor(row_map: &RowMap, id: RowId, expected: &str) {
        let row = row_map
            .get(id)
            .unwrap_or_else(|| panic!("Row {id:?} missing from Main pane row map"));
        let idx = row.selected_choice_index[P1];
        let actual = row.choices.get(idx).map(AsRef::as_ref).unwrap_or("<oob>");
        assert_eq!(
            actual, expected,
            "Row {id:?}: cursor at {idx} points to {actual:?}, expected {expected:?}"
        );
    }

    fn assert_variant_at_cursor<T: Copy + PartialEq + std::fmt::Debug>(
        row_map: &RowMap,
        id: RowId,
        variants: &[T],
        expected: T,
    ) {
        let row = row_map
            .get(id)
            .unwrap_or_else(|| panic!("Row {id:?} missing from Main pane row map"));
        let idx = row.selected_choice_index[P1];
        let actual = variants
            .get(idx)
            .copied()
            .unwrap_or_else(|| panic!("Row {id:?}: cursor {idx} out of variant range"));
        assert_eq!(
            actual, expected,
            "Row {id:?}: variant at cursor {idx} = {actual:?}, expected {expected:?}"
        );
    }

    use deadsync_profile::{
        AccelEffectsMask, AppearanceEffectsMask, HoldsMask, InsertMask, RemoveMask,
        VisualEffectsMask,
    };

    fn install_bitmask_row(
        state: &mut super::State,
        id: RowId,
        binding: BitmaskBinding,
        choices: &[&str],
        choice_index: usize,
    ) -> usize {
        let row = test_bitmask_row(id, lookup_key("PlayerOptions", "Insert"), choices, binding);
        state.pane_mut().row_map.display_order.push(id);
        state.pane_mut().row_map.insert(row);
        let row_index = state.pane().row_map.display_order().len() - 1;
        state
            .pane_mut()
            .row_map
            .get_mut(id)
            .unwrap()
            .selected_choice_index = [choice_index, choice_index];
        state.pane_mut().selected_row[P1] = row_index;
        row_index
    }

    #[test]
    fn generic_toggle_insert_row_sets_bit_and_profile() {
        ensure_i18n();
        let (mut state, _) = setup_state();

        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.insert_active_mask.bits()),
                get_active: |m| u32::from(m.insert.bits()),
                set_active: |m, b| m.insert = InsertMask::from_bits_retain(b as u8),
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.insert_active_mask = InsertMask::from_bits_truncate(b as u8);
                },
                bit_mapping: BitMapping::Sequential { width: 7 },
                sync_visibility: false,
            },
        };
        install_bitmask_row(
            &mut state,
            RowId::Insert,
            binding,
            &["W", "B", "Q", "M", "S", "E", "T"],
            2,
        );
        state.option_masks[P1].insert = InsertMask::empty();
        state.player_options[P1].insert_active_mask = InsertMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(
            state.option_masks[P1].insert.bits(),
            1u8 << 2,
            "Insert bit at choice index 2 should be set"
        );
        assert_eq!(
            state.player_options[P1].insert_active_mask.bits(),
            1u8 << 2,
            "Insert profile should mirror the mask"
        );

        // Toggle again to clear.
        handle_start_event(&mut state, active, P1);
        assert_eq!(state.option_masks[P1].insert, InsertMask::empty());
        assert_eq!(
            state.player_options[P1].insert_active_mask,
            InsertMask::empty()
        );
    }

    #[test]
    fn generic_toggle_insert_row_ignores_out_of_width_choice() {
        // Insert clamps to choice_index < 7. A row with 7 choices and a
        // selected index of 7 (impossible in practice; defensive) must
        // produce no toggle.
        ensure_i18n();
        let (mut state, _) = setup_state();

        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.insert_active_mask.bits()),
                get_active: |m| u32::from(m.insert.bits()),
                set_active: |m, b| m.insert = InsertMask::from_bits_retain(b as u8),
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.insert_active_mask = InsertMask::from_bits_truncate(b as u8);
                },
                bit_mapping: BitMapping::Sequential { width: 7 },
                sync_visibility: false,
            },
        };
        // 8 choices, cursor at index 7 — out of width.
        install_bitmask_row(
            &mut state,
            RowId::Insert,
            binding,
            &["a", "b", "c", "d", "e", "f", "g", "h"],
            7,
        );
        state.option_masks[P1].insert = InsertMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(
            state.option_masks[P1].insert,
            InsertMask::empty(),
            "out-of-width choice index must not toggle a bit"
        );
    }

    #[test]
    fn generic_toggle_remove_row_sets_bit_and_profile() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.remove_active_mask.bits()),
                get_active: |m| u32::from(m.remove.bits()),
                set_active: |m, b| m.remove = RemoveMask::from_bits_retain(b as u8),
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.remove_active_mask = RemoveMask::from_bits_truncate(b as u8);
                },
                bit_mapping: BitMapping::Sequential { width: 8 },
                sync_visibility: false,
            },
        };
        install_bitmask_row(
            &mut state,
            RowId::Remove,
            binding,
            &["L", "M", "H", "J", "Hands", "Q", "Lifts", "Fakes"],
            5,
        );
        state.option_masks[P1].remove = RemoveMask::empty();
        state.player_options[P1].remove_active_mask = RemoveMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(state.option_masks[P1].remove.bits(), 1u8 << 5);
        assert_eq!(state.player_options[P1].remove_active_mask.bits(), 1u8 << 5);
    }

    #[test]
    fn generic_toggle_holds_row_sets_bit_and_profile() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.holds_active_mask.bits()),
                get_active: |m| u32::from(m.holds.bits()),
                set_active: |m, b| m.holds = HoldsMask::from_bits_retain(b as u8),
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.holds_active_mask = HoldsMask::from_bits_truncate(b as u8);
                },
                bit_mapping: BitMapping::Sequential { width: 5 },
                sync_visibility: false,
            },
        };
        // Holds in production has 5 choices; bit_mapping is Sequential { width: 5 }.
        install_bitmask_row(
            &mut state,
            RowId::Holds,
            binding,
            &["Planted", "Floored", "Twister", "NoRolls", "ToRolls"],
            3,
        );
        state.option_masks[P1].holds = HoldsMask::empty();
        state.player_options[P1].holds_active_mask = HoldsMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(state.option_masks[P1].holds.bits(), 1u8 << 3);
        assert_eq!(state.player_options[P1].holds_active_mask.bits(), 1u8 << 3);
    }

    #[test]
    fn generic_toggle_accel_row_sets_bit_and_profile() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.accel_effects_active_mask.bits()),
                get_active: |m| u32::from(m.accel_effects.bits()),
                set_active: |m, b| m.accel_effects = AccelEffectsMask::from_bits_retain(b as u8),
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.accel_effects_active_mask = AccelEffectsMask::from_bits_truncate(b as u8);
                },
                bit_mapping: BitMapping::Sequential { width: 5 },
                sync_visibility: false,
            },
        };
        install_bitmask_row(
            &mut state,
            RowId::Accel,
            binding,
            &["Boost", "Brake", "Wave", "Expand", "Boomerang"],
            1,
        );
        state.option_masks[P1].accel_effects = AccelEffectsMask::empty();
        state.player_options[P1].accel_effects_active_mask = AccelEffectsMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(state.option_masks[P1].accel_effects.bits(), 1u8 << 1);
        assert_eq!(
            state.player_options[P1].accel_effects_active_mask.bits(),
            1u8 << 1
        );
    }

    #[test]
    fn generic_toggle_visual_effects_row_sets_bit_and_profile() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.visual_effects_active_mask.bits()),
                get_active: |m| u32::from(m.visual_effects.bits()),
                set_active: |m, b| m.visual_effects = VisualEffectsMask::from_bits_retain(b as u16),
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.visual_effects_active_mask = VisualEffectsMask::from_bits_truncate(b as u16);
                },
                bit_mapping: BitMapping::Sequential { width: 10 },
                sync_visibility: false,
            },
        };
        install_bitmask_row(
            &mut state,
            RowId::Effect,
            binding,
            &[
                "Drunk",
                "Dizzy",
                "Confusion",
                "Big",
                "Flip",
                "Invert",
                "Tornado",
                "Tipsy",
                "Bumpy",
                "Beat",
            ],
            9,
        );
        state.option_masks[P1].visual_effects = VisualEffectsMask::empty();
        state.player_options[P1].visual_effects_active_mask = VisualEffectsMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(state.option_masks[P1].visual_effects.bits(), 1u16 << 9);
        assert_eq!(
            state.player_options[P1].visual_effects_active_mask.bits(),
            1u16 << 9
        );
    }

    #[test]
    fn uncommon_pane_offers_sudden_and_dynamic_sudden() {
        ensure_i18n();
        let (state, _) = setup_state();
        let row = state.panes[OptionsPane::Uncommon.index()]
            .row_map
            .row(RowId::Appearance);

        assert_eq!(row.choices[1].as_ref(), "Sudden");
        assert_eq!(row.choices[2].as_ref(), "Dynamic Sudden");
    }

    #[test]
    fn bit_mapping_projects_active_bits_into_choice_order() {
        assert_eq!(
            BitMapping::Sequential { width: 10 }.active_choice_bits(0b10_1010_0101, 10),
            0b10_1010_0101
        );
        assert_eq!(
            BitMapping::Sequential { width: 10 }.active_choice_bits(0b10_1010_0101, 4),
            0b0101
        );
        assert_eq!(
            BitMapping::SequentialOffset {
                offset: 4,
                width: 5,
            }
            .active_choice_bits(0b1_0101 << 4, 5),
            0b1_0101
        );
        assert_eq!(
            BitMapping::Explicit(&[1 << 0, 1 << 5, 1 << 2])
                .active_choice_bits((1 << 5) | (1 << 2), 3),
            0b110
        );
    }

    #[test]
    fn active_choice_iteration_is_sparse_and_ordered() {
        let mut mask = (1 << 1) | (1 << 5) | (1 << 12);
        let mut choices = Vec::new();
        while let Some(choice) = super::super::take_active_choice(&mut mask) {
            choices.push(choice);
        }

        assert_eq!(choices, [1, 5, 12]);
        assert_eq!(mask, 0);
        assert_eq!(super::super::take_active_choice(&mut mask), None);
    }

    #[test]
    fn uncommon_appearance_underlines_follow_choice_order() {
        let (mut state, _) = setup_state();

        state.option_masks[P1].appearance_effects = AppearanceEffectsMask::DYNAMIC_SUDDEN;
        assert_eq!(
            multi_select_mask(
                &state,
                state.panes[OptionsPane::Uncommon.index()]
                    .row_map
                    .row(RowId::Appearance),
                P1,
            ),
            Some(1 << 2)
        );

        state.option_masks[P1].appearance_effects = AppearanceEffectsMask::RANDOM_VANISH;
        assert_eq!(
            multi_select_mask(
                &state,
                state.panes[OptionsPane::Uncommon.index()]
                    .row_map
                    .row(RowId::Appearance),
                P1,
            ),
            Some(1 << 5)
        );
    }

    #[test]
    fn generic_toggle_appearance_row_sets_bit_and_profile() {
        ensure_i18n();
        let (mut state, _) = setup_state();
        let binding = BitmaskBinding::Generic {
            init: BitmaskInit {
                from_profile: |p| u32::from(p.appearance_effects_active_mask.bits()),
                get_active: |m| u32::from(m.appearance_effects.bits()),
                set_active: |m, b| {
                    m.appearance_effects = AppearanceEffectsMask::from_bits_retain(b as u8);
                },
                cursor: CursorInit::FirstActiveBit,
            },
            writeback: BitmaskWriteback {
                project: |_, p, b| {
                    p.appearance_effects_active_mask =
                        AppearanceEffectsMask::from_bits_truncate(b as u8);
                },
                bit_mapping: BitMapping::Explicit(&[
                    1 << 0,
                    1 << 1,
                    1 << 5,
                    1 << 2,
                    1 << 3,
                    1 << 4,
                ]),
                sync_visibility: false,
            },
        };
        install_bitmask_row(
            &mut state,
            RowId::Appearance,
            binding,
            &[
                "Hidden",
                "Sudden",
                "Dynamic Sudden",
                "Stealth",
                "Blink",
                "RVanish",
            ],
            2,
        );
        state.option_masks[P1].appearance_effects = AppearanceEffectsMask::empty();
        state.player_options[P1].appearance_effects_active_mask = AppearanceEffectsMask::empty();

        let active = session_active_players(&state);
        handle_start_event(&mut state, active, P1);

        assert_eq!(state.option_masks[P1].appearance_effects.bits(), 1u8 << 5);
        assert_eq!(
            state.player_options[P1]
                .appearance_effects_active_mask
                .bits(),
            1u8 << 5
        );
    }

    fn raw_key(
        code: deadlib_platform::input::KeyCode,
    ) -> deadlib_platform::input::RawKeyboardEvent {
        deadlib_platform::input::RawKeyboardEvent {
            code,
            pressed: true,
            repeat: false,
            timestamp: std::time::Instant::now(),
            host_nanos: 0,
        }
    }

    /// Drive the search's raw-key entry point; returns whether it consumed the key.
    fn search_key(
        state: &mut super::State,
        key: Option<&deadlib_platform::input::RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
    ) -> bool {
        let mut effects = Vec::new();
        super::handle_raw_key_event(state, key, text, ctrl_held, &mut effects)
    }

    #[test]
    fn search_index_excludes_exit_and_is_visible_only() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();
        let matches = super::search::rebuild_matches(&state, "");
        assert!(
            matches.iter().all(|m| m.row_id != RowId::Exit),
            "Exit must never appear in search results"
        );
        assert!(
            matches.iter().any(|m| m.row_id == RowId::SpeedMod),
            "a common visible row should be indexed"
        );
        // No duplicate row ids across panes (e.g. WhatComesNext dedupes).
        let mut ids: Vec<RowId> = matches.iter().map(|m| m.row_id).collect();
        let before = ids.len();
        ids.sort_by_key(|id| id.index());
        ids.dedup();
        assert_eq!(
            before,
            ids.len(),
            "search index must not contain duplicates"
        );
    }

    #[test]
    fn lazy_search_rows_follow_component_scrolling_filtering_and_reopening() {
        fn check_rows(state: &super::State) {
            let super::search::SettingSearchState::Open(open) = &state.search else {
                panic!("search should be open");
            };
            let expected: Vec<_> = super::search::visible_range(open)
                .map(|index| {
                    let label = &open.matches[index].label;
                    if index == open.selected_index {
                        format!("\u{25b8} {label}")
                    } else {
                        format!("  {label}")
                    }
                })
                .collect();
            for _ in 0..2 {
                let mut actors = Vec::new();
                super::search::push_overlay(&mut actors, state);
                let actual: Vec<_> = actors
                    .iter()
                    .filter_map(|actor| match actor {
                        deadlib_present::actors::Actor::Text { content, .. }
                            if content.as_str().starts_with("  Choice ")
                                || content.as_str().starts_with("\u{25b8} Choice ") =>
                        {
                            Some(content.as_str().to_owned())
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(actual, expected);
            }
        }

        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        let row = state.pane_mut().row_map.get_mut(RowId::NoteSkin).unwrap();
        row.choices = (0..32)
            .map(|index| TextContent::from(format!("Choice {index:02} \u{65e5}")))
            .collect();
        row.selected_choice_index[0] = 31;
        for _ in 0..2 {
            super::search::open_component(&mut state, 0, RowId::NoteSkin);
            check_rows(&state);
            for delta in [1, 1, 9, -1, -20] {
                super::search::move_selection(&mut state, delta);
                check_rows(&state);
            }
            super::search::add_text(&mut state, "choice 1");
            check_rows(&state);
            super::search::backspace(&mut state);
            check_rows(&state);
            super::search::close(&mut state);
        }
    }

    #[test]
    fn focused_match_exposes_help_text() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();
        let matches = super::search::rebuild_matches(&state, "music");
        let m = matches
            .iter()
            .find(|m| m.row_id == RowId::MusicRate)
            .expect("Music Rate should match 'music'");
        let help = super::search::help_text(&state, m).expect("Music Rate has help text");
        assert!(!help.is_empty());
        assert!(!help.contains("\\n"), "help must be a single joined line");
    }

    #[test]
    fn multiline_templated_labels_are_cleaned_to_first_line() {
        ensure_i18n();
        let (state, _asset_manager) = setup_state();
        let matches = super::search::rebuild_matches(&state, "");
        let music_rate = matches
            .iter()
            .find(|m| m.row_id == RowId::MusicRate)
            .expect("Music Rate row should be indexed");
        // i18n name is "Music Rate\nbpm: {bpm}"; only the first line should show.
        assert_eq!(music_rate.label.as_ref(), "Music Rate");
        assert!(!music_rate.label.contains('{'));
    }

    /// Open the setting search the way the shell does: Ctrl+F.
    fn open_search(state: &mut super::State) -> bool {
        search_key(
            state,
            Some(&raw_key(deadlib_platform::input::KeyCode::KeyF)),
            None,
            true,
        )
    }

    #[test]
    fn ctrl_f_opens_and_escape_closes_search() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        assert!(!state.search.is_open());

        let effect = open_search(&mut state);
        assert!(effect, "key should be consumed");
        assert!(state.search.is_open());

        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Escape)),
            None,
            false,
        );
        assert!(!state.search.is_open());
    }

    #[test]
    fn plain_f_without_ctrl_does_not_open_search() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        let effect = search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::KeyF)),
            None,
            false,
        );
        assert!(!effect, "key should not be consumed");
        assert!(!state.search.is_open(), "bare F must not open the search");
    }

    #[test]
    fn ctrl_f_does_not_open_search_without_keyboard_features() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        state.policy.keyboard_features = false;

        let effect = open_search(&mut state);
        assert!(!effect, "key should not be consumed");
        assert!(
            !state.search.is_open(),
            "search must not open on cabinets without keyboard features"
        );
    }

    #[test]
    fn ctrl_modified_text_is_not_added_to_query() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        open_search(&mut state);
        // Ctrl-modified text (e.g. a redelivered Ctrl+F) must not be typed.
        search_key(&mut state, None, Some("f"), true);
        if let super::search::SettingSearchState::Open(open) = &state.search {
            assert_eq!(open.query, "");
        } else {
            panic!("search should be open");
        }
    }

    #[test]
    fn opening_search_clears_held_input_state() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        super::super::prepare_presentation(&mut state, &asset_manager);
        // Simulate a direction held on the pad when the overlay opens.
        let active = state.active;
        handle_nav_event(
            &mut state,
            &asset_manager,
            active,
            P1,
            NavDirection::Down,
            true,
        );
        assert!(state.nav_input[P1].held_direction.is_some());

        open_search(&mut state);
        assert!(
            state.nav_input[P1].held_direction.is_none(),
            "opening the search must clear held nav state; the modal swallows \
             the release so it would otherwise stay held forever"
        );

        // Closing clears it too, so nothing leaks back into the screen.
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Escape)),
            None,
            false,
        );
        assert!(state.nav_input[P1].held_direction.is_none());
    }

    #[test]
    fn held_direction_does_not_scroll_while_search_is_open() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        open_search(&mut state);
        // Force a stale hold as if it survived from before the overlay opened.
        state.nav_input[P1].held_direction = Some(NavDirection::Down);
        state.nav_input[P1].next_repeat_at = std::time::Duration::ZERO;
        let before = state.pane().selected_row[P1];

        for _ in 0..10 {
            update(&mut state, 0.5, &asset_manager, &mut Vec::new());
        }

        assert_eq!(
            state.pane().selected_row[P1],
            before,
            "cursor must not scroll behind the modal while search is open"
        );
    }

    #[test]
    fn jump_survives_an_in_flight_pane_transition() {
        ensure_i18n();
        let (mut state, asset_manager) = setup_state();
        assert_eq!(state.current_pane, OptionsPane::Main);

        // Start a pane fade, then search and jump while it is still running.
        super::switch_to_pane(&mut state, OptionsPane::Uncommon);
        assert!(state.pane_transition.is_active());

        open_search(&mut state);
        search_key(&mut state, None, Some("turn"), false);
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Enter)),
            None,
            false,
        );

        // Let the (now cancelled) transition have a chance to complete.
        for _ in 0..5 {
            update(&mut state, 0.1, &asset_manager, &mut Vec::new());
        }

        assert_eq!(
            state.current_pane,
            OptionsPane::Advanced,
            "a completing pane fade must not override the search jump"
        );
        let landed = state.pane().row_map.id_at(state.pane().selected_row[P1]);
        assert_eq!(landed, RowId::Turn, "cursor must stay on the jumped-to row");
    }

    #[test]
    fn enter_jumps_to_matched_setting_across_panes() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        assert_eq!(state.current_pane, OptionsPane::Main);

        open_search(&mut state);
        // "Turn" lives on the Advanced pane.
        search_key(&mut state, None, Some("turn"), false);
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Enter)),
            None,
            false,
        );

        assert!(!state.search.is_open());
        assert_eq!(state.current_pane, OptionsPane::Advanced);
        let landed = state.pane().row_map.id_at(state.pane().selected_row[P1]);
        assert_eq!(landed, RowId::Turn);
    }

    #[test]
    fn backspace_never_closes_search() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        open_search(&mut state);
        search_key(&mut state, None, Some("ab"), false);
        // Delete both chars, then press Backspace again on the empty query.
        for _ in 0..3 {
            search_key(
                &mut state,
                Some(&raw_key(deadlib_platform::input::KeyCode::Backspace)),
                None,
                false,
            );
        }
        assert!(
            state.search.is_open(),
            "backspace must never close the search overlay"
        );
        if let super::search::SettingSearchState::Open(open) = &state.search {
            assert_eq!(open.query, "");
        }
        // Escape is the only way out.
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Escape)),
            None,
            false,
        );
        assert!(!state.search.is_open());
    }

    #[test]
    fn tab_is_a_noop_when_no_ghost_completion_is_offered() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        open_search(&mut state);
        // Alias-only match: no ghost is drawn, so Tab must not rewrite the query.
        search_key(&mut state, None, Some("arrows"), false);
        if let super::search::SettingSearchState::Open(open) = &state.search {
            assert!(
                super::search::completion(open).is_none(),
                "alias match should offer no completion"
            );
        }
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Tab)),
            None,
            false,
        );
        if let super::search::SettingSearchState::Open(open) = &state.search {
            assert_eq!(
                open.query, "arrows",
                "Tab must not complete to a label that was never shown as a ghost"
            );
        } else {
            panic!("search should still be open");
        }
    }

    #[test]
    fn tab_accepts_ghost_completion() {
        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        open_search(&mut state);
        search_key(&mut state, None, Some("spe"), false);
        search_key(
            &mut state,
            Some(&raw_key(deadlib_platform::input::KeyCode::Tab)),
            None,
            false,
        );
        if let super::search::SettingSearchState::Open(open) = &state.search {
            assert!(open.query.to_ascii_lowercase().starts_with("spe"));
            assert!(
                open.query.len() > 3,
                "ghost completion should extend the query"
            );
        } else {
            panic!("search should still be open after Tab");
        }
    }

    #[test]
    fn retained_search_text_tracks_typing_backspace_focus_and_reopening() {
        fn check_focused_text(state: &super::State) {
            let super::search::SettingSearchState::Open(open) = &state.search else {
                panic!("search should be open");
            };
            let expected = super::search::focused_match(open).and_then(|m| {
                if open.query.is_empty() {
                    return None;
                }
                let consumed = crate::screens::components::shared::fuzzy::folded_prefix_len(
                    &open.query,
                    &m.label,
                )?;
                (m.label.chars().count() > consumed).then(|| {
                    (
                        m.label.to_string(),
                        m.label.chars().take(consumed).collect::<String>(),
                    )
                })
            });
            for _ in 0..2 {
                let actual = super::search::completion(open);
                assert_eq!(
                    actual
                        .as_ref()
                        .map(|(full, prefix)| (full.as_ref(), prefix.as_ref())),
                    expected
                        .as_ref()
                        .map(|(full, prefix)| (full.as_str(), prefix.as_str())),
                    "query {:?}, focus {}",
                    open.query,
                    open.selected_index
                );
            }
            if let Some(m) = super::search::focused_match(open) {
                let row = state.panes[m.pane.index()].row_map.row(m.row_id);
                let joined = row
                    .help
                    .iter()
                    .map(|line| line.text.trim())
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let expected = (!joined.is_empty()).then_some(joined.as_str());
                for _ in 0..2 {
                    assert_eq!(super::search::help_text(state, m).as_deref(), expected);
                }
            }
        }

        ensure_i18n();
        let (mut state, _asset_manager) = setup_state();
        for _ in 0..2 {
            open_search(&mut state);
            check_focused_text(&state);
            for text in ["s", "pe", "e", "d"] {
                super::search::add_text(&mut state, text);
                check_focused_text(&state);
                for _ in 0..10 {
                    super::search::move_selection(&mut state, 1);
                    check_focused_text(&state);
                }
                super::search::move_selection(&mut state, -1);
                check_focused_text(&state);
            }
            super::search::accept_ghost(&mut state);
            check_focused_text(&state);
            while let super::search::SettingSearchState::Open(open) = &state.search {
                if open.query.is_empty() {
                    break;
                }
                super::search::backspace(&mut state);
                check_focused_text(&state);
            }
            super::search::add_text(&mut state, "arrows");
            check_focused_text(&state);
            super::search::add_text(&mut state, "zzzzzzzz");
            check_focused_text(&state);
            super::search::close(&mut state);
        }
    }

}
