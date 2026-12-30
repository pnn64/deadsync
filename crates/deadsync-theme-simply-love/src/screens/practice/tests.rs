use super::{
    EditInfoSource, HELP_MENU_LABELS, PracticeMainMenuItem, PracticeMenuKind, PracticeMenuText, PracticeNumber,
    append_pending_effects, build_edit_info_text_into, compile_timing_labels,
    fmt_itg_float, fmt_music_rate, normalize_flash_text,
    practice_density_geom, practice_edit_beat_travel, practice_style_notefield_width,
    push_selection_info, rotate_practice_density_mesh, timing_speed_label,
};
use crate::SimplyLoveEffect as ThemeEffect;
use crate::SimplyLoveRuntimeRequest;
use crate::i18n;
use crate::screens::Screen;
use deadlib_render_core::MeshVertex;
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_rules::timing::{
    DelaySegment, FakeSegment, ScrollSegment, SpeedSegment, SpeedUnit, StopSegment,
    TimeSignatureSegment, TimingSegments, WarpSegment,
};
use deadsync_theme::AudioRequest;
use std::sync::Arc;

/// Every i18n key the practice screen looks up at runtime, outside of the
/// menu definitions (which already have their own coverage tests). Keep
/// this in sync with call sites — the test below proves each key resolves.
const PRACTICE_RUNTIME_KEYS: &[&str] = &[
    "TitlePracticeMode",
    "HelpSidebarNavigatingTitle",
    "HelpSidebarNavigatingBody",
    "HelpSidebarMenusTitle",
    "HelpSidebarMenusBody",
    "HelpSidebarMiscTitle",
    "HelpSidebarMiscBody",
    "FlashZoomChanged",
    "FlashMusicRate",
    "FlashMusicRateLimit",
    "FlashAreaMarkerStartSet",
    "FlashAreaMarkerEndSet",
    "FlashInvalidSelectionStart",
    "FlashSelectionStartSet",
    "FlashInvalidSelectionEnd",
    "FlashSelectionEndSet",
    "FlashSelectionCleared",
    "FlashAutoplayOn",
    "FlashAutoplayOff",
    "FlashTicksAssist",
    "FlashTicksHit",
    "FlashTicksOff",
    "FlashAutosyncOff",
    "FlashAutosyncSong",
    "FlashAutosyncMachine",
    "FlashGlobalOffset",
    "FlashSongOffset",
    "InfoCurrentBeat",
    "InfoCurrentSecond",
    "InfoSnapTo",
    "InfoDifficulty",
    "InfoSelectionBeatRange",
    "InfoSelectionBeatStart",
    "InfoSelectionBeatEnd",
    "InfoMainTitle",
    "InfoSubtitle",
    "InfoDescription",
    "InfoChartName",
    "InfoStepAuthor",
    "InfoChartStyle",
    "InfoNumSteps",
    "InfoNumJumps",
    "InfoNumHands",
    "InfoNumHolds",
    "InfoNumMines",
    "InfoNumRolls",
    "InfoNumLifts",
    "InfoNumFakes",
];

#[test]
fn edit_info_key_tracks_every_dynamic_text_source() {
    let source = EditInfoSource {
        cursor_beat: 12.0,
        current_second: 6.0,
        selection_anchor: Some(8.0),
        selection_end: Some(16.0),
        snap_index: 3,
    };
    let key = source.key();
    assert_eq!(key, source.key());
    for changed in [
        EditInfoSource {
            cursor_beat: 12.25,
            ..source
        },
        EditInfoSource {
            current_second: 6.125,
            ..source
        },
        EditInfoSource {
            selection_anchor: None,
            ..source
        },
        EditInfoSource {
            selection_end: None,
            ..source
        },
        EditInfoSource {
            snap_index: 4,
            ..source
        },
    ] {
        assert_ne!(key, changed.key());
    }
}

#[test]
fn edit_info_text_preserves_numeric_and_selection_formatting() {
    i18n::init_for_tests();
    let mut text = String::new();
    build_edit_info_text_into(
        &mut text,
        EditInfoSource {
            cursor_beat: 128.375,
            current_second: 63.125,
            selection_anchor: Some(96.0),
            selection_end: Some(144.5),
            snap_index: 3,
        },
        "suffix",
    );
    for expected in ["128.375", "63.125000", "96.000", "144.500", "16th"] {
        assert!(text.contains(expected), "missing {expected:?} in {text:?}");
    }
    assert!(text.ends_with("suffix"));
    assert!(!text.contains('{') && !text.contains('}'));

    let huge = f32::MAX;
    let expected = format!("{huge:.3}");
    let formatted = PracticeNumber::format(format_args!("{huge:.3}"));
    assert_eq!(formatted.as_str(), expected);

    let mut invalid = String::new();
    assert!(!push_selection_info(&mut invalid, Some(12.0), Some(8.0)));
    assert!(invalid.is_empty());
}

#[test]
fn flash_text_reuses_plain_translations_and_normalizes_escaped_lines() {
    let plain: Arc<str> = Arc::from("Music rate 1.25x");
    let normalized = normalize_flash_text(Arc::clone(&plain));
    assert!(Arc::ptr_eq(&plain, &normalized));

    let multiline = normalize_flash_text(Arc::from("Music rate 1.25x\\n180 BPM"));
    assert_eq!(multiline.as_ref(), "Music rate 1.25x\n180 BPM");
}

#[test]
fn pending_practice_sfx_keep_order_before_navigation() {
    let mut pending = vec!["assets/sounds/change.ogg", "assets/sounds/start.ogg"];
    let mut effects = Vec::new();
    append_pending_effects(
        std::iter::empty(),
        &mut pending,
        ThemeEffect::Navigate(Screen::PlayerOptions),
        &mut effects,
    );
    let [first, second, ThemeEffect::Navigate(Screen::PlayerOptions)] = effects.as_slice()
    else {
        panic!("Practice SFX should precede navigation");
    };
    for (effect, expected) in [
        (first, "assets/sounds/change.ogg"),
        (second, "assets/sounds/start.ogg"),
    ] {
        let ThemeEffect::Runtime(SimplyLoveRuntimeRequest::Audio(AudioRequest::PlaySfx(path))) =
            effect
        else {
            panic!("queued Practice sound should become an audio request");
        };
        assert_eq!(*path, expected);
    }
    assert!(pending.is_empty());
}

#[test]
fn practice_rate_persistence_precedes_sound_and_navigation() {
    let mut sounds = vec!["assets/sounds/change.ogg"];
    let mut effects = Vec::new();
    append_pending_effects(
        [1.25].into_iter(),
        &mut sounds,
        ThemeEffect::Navigate(Screen::PlayerOptions),
        &mut effects,
    );

    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::SetMusicRate(rate)
        )) if (*rate - 1.25).abs() < f32::EPSILON
    ));
    assert!(matches!(
        &effects[1],
        ThemeEffect::Runtime(SimplyLoveRuntimeRequest::Audio(AudioRequest::PlaySfx(path)))
            if *path == "assets/sounds/change.ogg"
    ));
    assert!(matches!(
        effects[2],
        ThemeEffect::Navigate(Screen::PlayerOptions)
    ));
    assert!(sounds.is_empty());
}

#[test]
fn fmt_music_rate_matches_player_options_format() {
    assert_eq!(fmt_music_rate(1.0), "1");
    assert_eq!(fmt_music_rate(1.5), "1.5");
    assert_eq!(fmt_music_rate(0.85), "0.85");
    assert_eq!(fmt_music_rate(2.05), "2.05");
    assert_eq!(fmt_music_rate(0.5), "0.5");
}

#[test]
fn timing_label_numbers_match_itg_to_string_shape() {
    assert_eq!(fmt_itg_float(120.0), "120.000000");
    assert_eq!(fmt_itg_float(0.5), "0.500000");
}

#[test]
fn timing_speed_label_matches_itg_multiline_value() {
    let beats = SpeedSegment {
        beat: 16.0,
        ratio: 2.0,
        delay: 0.5,
        unit: SpeedUnit::Beats,
    };
    let seconds = SpeedSegment {
        unit: SpeedUnit::Seconds,
        ..beats
    };
    assert_eq!(timing_speed_label(beats), "2.000000\nB\n0.500000");
    assert_eq!(timing_speed_label(seconds), "2.000000\nS\n0.500000");
}

#[test]
fn compiled_timing_labels_preserve_draw_order_and_text() {
    let timing = TimingSegments {
        scrolls: vec![ScrollSegment {
            beat: 1.0,
            ratio: 0.5,
        }],
        bpms: vec![(2.0, 120.0)],
        stops: vec![StopSegment {
            beat: 3.0,
            duration: 0.25,
        }],
        delays: vec![DelaySegment {
            beat: 4.0,
            duration: 0.125,
        }],
        warps: vec![WarpSegment {
            beat: 5.0,
            length: 8.0,
        }],
        time_signatures: vec![TimeSignatureSegment {
            beat: 6.0,
            numerator: 3,
            denominator: 4,
        }],
        speeds: vec![SpeedSegment {
            beat: 7.0,
            ratio: 2.0,
            delay: 0.5,
            unit: SpeedUnit::Beats,
        }],
        fakes: vec![FakeSegment {
            beat: 8.0,
            length: 4.0,
        }],
        ..TimingSegments::default()
    };

    let labels = compile_timing_labels(&timing);
    let actual: Vec<_> = labels
        .iter()
        .map(|label| (label.beat, label.text.as_ref()))
        .collect();
    assert_eq!(
        actual,
        [
            (1.0, "0.500000"),
            (2.0, "120.000000"),
            (3.0, "0.250000"),
            (4.0, "0.125000"),
            (5.0, "8.000000"),
            (6.0, "3\n--\n4"),
            (7.0, "2.000000\nB\n0.500000"),
            (8.0, "4.000000"),
        ]
    );
}

#[test]
fn practice_edit_travel_uses_step_editor_beat_spacing() {
    let travel =
        practice_edit_beat_travel(44.0, 40.0, 0.5, ScrollSpeedSetting::XMod(1.5), 180.0, 1.0);

    assert!((4.0_f32 * 64.0 * 0.5).mul_add(-1.5, travel).abs() <= 0.001);
}

#[test]
fn practice_density_graph_matches_wide_single_layout() {
    let geom = practice_density_geom(854.0, 480.0, 256.0, false);

    assert!((geom.x - 573.923_1).abs() < 0.001);
    assert_eq!(geom.y, 80.0);
    assert_eq!(geom.length, 380.0);
    assert_eq!(geom.thickness, 50.0);
}

#[test]
fn practice_density_graph_matches_four_three_double_layout() {
    let geom = practice_density_geom(640.0, 480.0, 512.0, true);

    assert!((geom.x - 484.629_64).abs() < 0.001);
    assert_eq!(geom.y, 180.0);
    assert_eq!(geom.length, 280.0);
    assert_eq!(geom.thickness, 25.0);
}

#[test]
fn practice_density_graph_uses_game_specific_column_widths() {
    assert_eq!(practice_style_notefield_width("dance-single", 4), 256.0);
    assert_eq!(practice_style_notefield_width("pump-single", 5), 250.0);
    assert_eq!(practice_style_notefield_width("pump-double", 10), 500.0);
}

#[test]
fn practice_density_mesh_rotates_into_right_facing_strip() {
    let mut vertices = [
        MeshVertex {
            pos: [10.0, 50.0],
            color: [1.0; 4],
        },
        MeshVertex {
            pos: [10.0, 20.0],
            color: [1.0; 4],
        },
    ];

    rotate_practice_density_mesh(&mut vertices, 50.0);

    assert_eq!(vertices[0].pos, [0.0, 10.0]);
    assert_eq!(vertices[1].pos, [30.0, 10.0]);
}

#[test]
fn help_menu_item_keys_resolve_through_i18n() {
    i18n::init_for_tests();
    assert_menu_labels_localized(HELP_MENU_LABELS);
}

#[test]
fn main_menu_item_keys_resolve_through_i18n() {
    i18n::init_for_tests();
    assert_menu_labels_localized(PracticeMainMenuItem::ALL.map(super::main_menu_label));
}

#[test]
fn menu_text_reuses_stable_rows_and_rebuilds_on_source_change() {
    i18n::init_for_tests();
    let mut text = PracticeMenuText::new();

    text.sync(PracticeMenuKind::Main);
    let first_rows = text.labels.as_deref().expect("main labels compiled");
    let first_ptr = first_rows.as_ptr() as usize;
    assert_eq!(first_rows.len(), PracticeMenuKind::Main.row_count());

    text.sync(PracticeMenuKind::Main);
    assert_eq!(
        text.labels
            .as_deref()
            .expect("stable main labels retained")
            .as_ptr() as usize,
        first_ptr
    );

    text.i18n_revision = text.i18n_revision.wrapping_sub(1);
    text.sync(PracticeMenuKind::Main);
    assert_ne!(
        text.labels
            .as_deref()
            .expect("revision rebuilt main labels")
            .as_ptr() as usize,
        first_ptr
    );

    text.sync(PracticeMenuKind::Help);
    assert_eq!(
        text.labels.as_deref().expect("help labels compiled").len(),
        PracticeMenuKind::Help.row_count()
    );
    assert_eq!(text.kind, Some(PracticeMenuKind::Help));
}

#[test]
fn all_practice_runtime_keys_resolve_through_i18n() {
    i18n::init_for_tests();
    for key in PRACTICE_RUNTIME_KEYS {
        let resolved = i18n::tr("Practice", key);
        assert_ne!(
            resolved.as_ref(),
            format!("Practice.{key}").as_str(),
            "missing i18n entry for Practice.{key}"
        );
    }
}

#[test]
fn placeholder_keys_substitute_named_args() {
    i18n::init_for_tests();
    let rate = i18n::tr_fmt("Practice", "FlashMusicRate", &[("rate", "1.5")]);
    assert!(
        rate.contains("1.5") && !rate.contains("{rate}"),
        "FlashMusicRate did not substitute placeholder: {rate}"
    );
    let beat = i18n::tr_fmt("Practice", "InfoCurrentBeat", &[("beat", "3.000")]);
    assert!(
        beat.contains("3.000") && !beat.contains("{beat}"),
        "InfoCurrentBeat did not substitute placeholder: {beat}"
    );
}

fn assert_menu_labels_localized(labels: impl IntoIterator<Item = super::LookupKey>) {
    for label in labels {
        let resolved = label.get();
        let fallback = format!("{}.{}", label.section, label.key);
        assert_ne!(
            resolved.as_ref(),
            fallback.as_str(),
            "missing i18n entry for {fallback}"
        );
    }
}
