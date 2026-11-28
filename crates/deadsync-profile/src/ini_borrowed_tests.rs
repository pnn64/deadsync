use super::perf_tests::allocations;
use super::*;

const SECTION: &str = "Options";
type LookupTrace = Vec<(String, Option<String>)>;

fn populated_options() -> PlayerOptionsData {
    let part = Some(NoteSkin::new("custom-part?color=blue"));
    PlayerOptionsData {
        noteskin: NoteSkin::new("custom-primary-日本語"),
        mine_noteskin: part.clone(),
        receptor_noteskin: part.clone(),
        tap_explosion_noteskin: part.clone(),
        arrow_noteskin: part.clone(),
        hold_active_noteskin: part.clone(),
        hold_inactive_noteskin: part.clone(),
        roll_active_noteskin: part.clone(),
        roll_inactive_noteskin: part.clone(),
        hold_explosion_noteskin: part.clone(),
        lift_noteskin: part,
        smx_bg_pack: Some("背景 pack".into()),
        smx_judge_pack: Some("judgment é".into()),
        step_stats_extra: StepStatsExtra::gif("fixture-animation"),
        mine_size_percent: 155,
        mini_percent: 27,
        visual_delay_ms: -17,
        tilt_multiplier: -0.0,
        average_error_bar_intensity: 1.5,
        long_error_bar_intensity: 2.5,
        ..PlayerOptionsData::default()
    }
}

fn assert_same_options(left: &Option<PlayerOptionsData>, right: &Option<PlayerOptionsData>) {
    match (left, right) {
        (None, None) => {}
        (Some(left), Some(right)) => {
            assert_eq!(
                left.tilt_multiplier.to_bits(),
                right.tilt_multiplier.to_bits()
            );
            assert_eq!(
                left.average_error_bar_intensity.to_bits(),
                right.average_error_bar_intensity.to_bits()
            );
            assert_eq!(
                left.long_error_bar_intensity.to_bits(),
                right.long_error_bar_intensity.to_bits()
            );
            // Preserve NaN payload and signed-zero checks above while comparing every other field.
            let (mut left, mut right) = (left.clone(), right.clone());
            for options in [&mut left, &mut right] {
                options.tilt_multiplier = 0.0;
                options.average_error_bar_intensity = 0.0;
                options.long_error_bar_intensity = 0.0;
            }
            assert_eq!(left, right);
        }
        _ => panic!("section presence differs: {left:?} versus {right:?}"),
    }
}

fn compare_owned_and_borrowed(text: &str, defaults: &PlayerOptionsData) -> LookupTrace {
    let ini = ProfileIni::parse(text);
    let has_any = ini.section_has_any(SECTION);
    let mut owned_trace = Vec::new();
    let owned = load_player_options_section(
        has_any,
        |key| {
            let value = ini.get_borrowed(SECTION, key).map(str::to_owned);
            owned_trace.push((key.to_owned(), value.clone()));
            value
        },
        defaults,
    );
    let mut borrowed_trace = Vec::new();
    let borrowed = load_player_options_section_values(
        has_any,
        |key| {
            let value = ini.get_borrowed(SECTION, key);
            borrowed_trace.push((key.to_owned(), value.map(str::to_owned)));
            value
        },
        defaults,
    );
    assert_same_options(&owned, &borrowed);
    assert_eq!(
        owned_trace, borrowed_trace,
        "lookup order changed for {text:?}"
    );
    owned_trace
}

#[test]
fn borrowed_option_values_preserve_complete_state_bits_and_lookup_order() {
    let defaults = populated_options();
    let mut complete = String::new();
    append_player_options_section(&mut complete, SECTION, &defaults);
    compare_owned_and_borrowed(&complete, &defaults);
    let aliases = [
        (
            "HeldGraphic",
            "HeldMissGraphic",
            defaults.held_miss_graphic.to_string(),
        ),
        ("VisualDelayMs", "VisualDelay", "17ms".into()),
        ("TextErrorBarScalable", "TextErrorBar10ms", "true".into()),
        ("ShortAverageErrorBar", "LongAvgTickOnly", "false".into()),
        (
            "AverageErrorBarIntervalMs",
            "HighlightAverageMs",
            "600ms".into(),
        ),
        (
            "StepStatistics",
            "DataVisualizations",
            defaults.step_statistics.to_string(),
        ),
        (
            "Scroll",
            "ReverseScroll",
            defaults.scroll_option.to_string(),
        ),
    ];
    for (primary, legacy, valid) in aliases {
        for value in [None, Some(""), Some("!invalid!"), Some(valid.as_str())] {
            let mut text = format!("[{SECTION}]\n{legacy}={valid}\n");
            if let Some(value) = value {
                text.push_str(&format!("{primary}={value}\n"));
            }
            compare_owned_and_borrowed(&text, &defaults);
        }
    }
    for value in [
        "-0",
        "NaN",
        "inf",
        "-inf",
        "4294967296",
        " 12ms ",
        "12MS",
        "日本語",
    ] {
        compare_owned_and_borrowed(
            &format!(
                "[{SECTION}]\nTiltMultiplier={value}\nAverageErrorBarIntensity={value}\nLongErrorBarIntensity={value}\nVisualDelayMs={value}\n"
            ),
            &defaults,
        );
    }
    let mut nonfinite = defaults.clone();
    nonfinite.tilt_multiplier = f32::from_bits(0x7fc01234);
    nonfinite.average_error_bar_intensity = -0.0;
    nonfinite.long_error_bar_intensity = f32::INFINITY;
    compare_owned_and_borrowed("[Options]\nUnknown=present\n", &nonfinite);
    let trace = compare_owned_and_borrowed(
        "[Options]\nVisualDelayMs=bad\nVisualDelay=17ms\nTextErrorBarScalable=bad\nTextErrorBar10ms=true\nErrorBarMask=255\nColorful=0\nMonochrome=1\nText=0\nHighlight=1\nAverage=0\n",
        &defaults,
    );
    assert!(!trace.iter().any(|(key, _)| key == "VisualDelay"));
    assert!(trace.iter().any(|(key, _)| key == "TextErrorBar10ms"));
    let legacy_flags: Vec<_> = trace
        .iter()
        .filter_map(|(key, _)| {
            [
                "ErrorBarMask",
                "Colorful",
                "Monochrome",
                "Text",
                "Highlight",
                "Average",
            ]
            .contains(&key.as_str())
            .then_some(key.as_str())
        })
        .collect();
    assert_eq!(
        legacy_flags,
        [
            "ErrorBarMask",
            "Colorful",
            "Monochrome",
            "Text",
            "Highlight",
            "Average"
        ]
    );
}

#[test]
fn owned_smx_option_values_keep_their_original_allocations() {
    let mut bg = String::with_capacity(128);
    bg.push_str("owned background 日本語");
    let mut judge = String::with_capacity(192);
    judge.push_str("owned judgment é");
    let pointers = [bg.as_ptr(), judge.as_ptr()];
    let capacities = [bg.capacity(), judge.capacity()];
    let (mut bg, mut judge) = (Some(bg), Some(judge));
    let options = load_player_options_section(
        true,
        |key| match key {
            "SmxBgPack" => bg.take(),
            "SmxJudgePack" => judge.take(),
            _ => None,
        },
        &populated_options(),
    )
    .unwrap();
    let kept = [
        options.smx_bg_pack.as_ref().unwrap(),
        options.smx_judge_pack.as_ref().unwrap(),
    ];
    for (index, value) in kept.into_iter().enumerate() {
        assert_eq!(value.as_ptr(), pointers[index]);
        assert_eq!(value.capacity(), capacities[index]);
    }
    assert_eq!(
        options.smx_bg_pack.as_deref(),
        Some("owned background 日本語")
    );
    assert_eq!(options.smx_judge_pack.as_deref(), Some("owned judgment é"));
}

#[test]
fn absent_sections_skip_lookups_but_unknown_and_empty_values_keep_existing_rules() {
    let defaults = populated_options();
    let absent = load_player_options_section_values(
        false,
        |_| -> Option<&str> { panic!("absent borrowed section queried a key") },
        &defaults,
    );
    assert!(absent.is_none());
    assert!(
        load_player_options_section(
            false,
            |_| -> Option<String> { panic!("absent owned section queried a key") },
            &defaults
        )
        .is_none()
    );
    for text in ["", "[Options]\n# comment\n"] {
        assert!(compare_owned_and_borrowed(text, &defaults).is_empty());
    }
    let ini = ProfileIni::parse("[Options]\nUnknown=present\nSmxBgPack=\nUnicode=日本語\n");
    assert_eq!(ini.get_borrowed(SECTION, "SmxBgPack"), Some(""));
    assert_eq!(ini.get_borrowed(SECTION, "not-present"), None);
    assert_eq!(ini.get_borrowed(SECTION, "Unicode"), Some("日本語"));
    let options = load_player_options_section_values(
        ini.section_has_any(SECTION),
        |key| ini.get_borrowed(SECTION, key),
        &defaults,
    )
    .unwrap();
    assert_eq!(options.mine_size_percent, 100);
    assert_eq!(options.mine_noteskin, None);
    assert_eq!(options.smx_bg_pack, None);
    assert_eq!(options.smx_judge_pack, defaults.smx_judge_pack);
    compare_owned_and_borrowed("[Options]\nUnknown=present\nSmxBgPack=\n", &defaults);
}

#[test]
fn populated_borrowed_section_removes_transient_value_allocations() {
    let defaults = populated_options();
    let mut text = String::new();
    append_player_options_section(&mut text, SECTION, &defaults);
    let ini = ProfileIni::parse(&text);
    let scalar_values = [
        "MineSizePercent",
        "MiniPercent",
        "Spacing",
        "NoteFieldOffsetX",
        "NoteFieldOffsetY",
        "JudgmentOffsetX",
        "JudgmentOffsetY",
        "ComboOffsetX",
        "ComboOffsetY",
        "ErrorBarOffsetX",
        "ErrorBarOffsetY",
        "VisualDelayMs",
        "GlobalOffsetShiftMs",
    ]
    .into_iter()
    .filter(|key| {
        ini.get_borrowed(SECTION, key)
            .is_some_and(|value| !value.is_empty())
    })
    .count();
    assert!(scalar_values > 0);
    // Parsing and fixture setup are outside these scopes; construction AND destruction are inside.
    let (_, owned) = allocations::measure(|| {
        drop(std::hint::black_box(load_player_options_section(
            true,
            |key| ini.get_borrowed(SECTION, key).map(str::to_owned),
            &defaults,
        )));
    });
    let (_, borrowed) = allocations::measure(|| {
        drop(std::hint::black_box(load_player_options_section_values(
            true,
            |key| ini.get_borrowed(SECTION, key),
            &defaults,
        )));
    });
    assert!(
        owned.allocs >= borrowed.allocs + scalar_values,
        "owned={owned:?}, borrowed={borrowed:?}"
    );
    assert!(
        owned.allocated_bytes > borrowed.allocated_bytes,
        "owned={owned:?}, borrowed={borrowed:?}"
    );
    assert!(
        owned.frees >= borrowed.frees + scalar_values,
        "owned={owned:?}, borrowed={borrowed:?}"
    );
}
