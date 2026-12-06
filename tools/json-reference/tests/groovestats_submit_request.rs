//! GrooveStats submit requests and nested player-option strings versus Serde.
#![cfg(feature = "native")]
const GROOVESTATS_SUBMIT_MAX_ENTRIES: usize = 10;
#[path = "../../../crates/deadsync-online/src/groovestats/submit_request.rs"]
mod native;
mod old {
    use serde::Serialize;
    use serde::ser::SerializeMap as _;
    use std::collections::BTreeMap;
    const GROOVESTATS_SUBMIT_MAX_ENTRIES: usize = 10;
    const GROOVESTATS_PLAYER_OPTIONS_CAPACITY: usize = 512;

    #[derive(Debug, Clone, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsJudgmentCounts {
        pub fantastic_plus: u32,
        pub fantastic: u32,
        pub excellent: u32,
        pub great: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub decent: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub way_off: Option<u32>,
        pub miss: u32,
        pub total_steps: u32,
        pub holds_held: u32,
        pub total_holds: u32,
        pub mines_hit: u32,
        pub total_mines: u32,
        pub rolls_held: u32,
        pub total_rolls: u32,
    }

    #[derive(Debug, Clone, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsRescoreCounts {
        pub fantastic_plus: u32,
        pub fantastic: u32,
        pub excellent: u32,
        pub great: u32,
        pub decent: u32,
        pub way_off: u32,
    }

    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitPlayerPayload {
        pub rate: u32,
        pub score: u32,
        pub judgment_counts: GrooveStatsJudgmentCounts,
        pub rescore_counts: GrooveStatsRescoreCounts,
        pub used_cmod: bool,
        pub comment: String,
        pub player_options: String,
    }

    #[derive(Debug, Clone)]
    pub struct GrooveStatsSubmitRequestParts {
        pub headers: Vec<(String, String)>,
        pub query: Vec<(String, String)>,
        /// Encoded JSON, ready to transmit without building an intermediate value tree.
        pub body: Vec<u8>,
    }

    #[derive(Serialize)]
    pub struct GrooveStatsPlayerOptions {
        #[serde(rename = "SpeedModType")]
        pub speed_mod_type: u8,
        #[serde(rename = "SpeedMod")]
        pub speed_mod: f64,
        #[serde(rename = "BackgroundFilter")]
        pub background_filter: u8,
        #[serde(rename = "HideTargets")]
        pub hide_targets: bool,
        #[serde(rename = "HideSongBG")]
        pub hide_song_bg: bool,
        #[serde(rename = "HideCombo")]
        pub hide_combo: bool,
        #[serde(rename = "HideLifebar")]
        pub hide_lifebar: bool,
        #[serde(rename = "HideScore")]
        pub hide_score: bool,
        #[serde(rename = "HideDanger")]
        pub hide_danger: bool,
        #[serde(rename = "HideComboExplosions")]
        pub hide_combo_explosions: bool,
        #[serde(rename = "ColumnFlashOnMiss")]
        pub column_flash_on_miss: bool,
        #[serde(rename = "SubtractiveScoring")]
        pub subtractive_scoring: bool,
        #[serde(rename = "Mini")]
        pub mini: i32,
        #[serde(rename = "VisualDelay")]
        pub visual_delay: i32,
        #[serde(rename = "Cover")]
        pub cover: bool,
        #[serde(rename = "NoMines")]
        pub no_mines: bool,
        #[serde(rename = "Reverse")]
        pub reverse: bool,
        #[serde(rename = "ShowFaPlusWindow")]
        pub show_fa_plus_window: bool,
        #[serde(rename = "ShowExScore")]
        pub show_ex_score: bool,
        #[serde(rename = "ShowFaPlusPane")]
        pub show_fa_plus_pane: bool,
    }

    struct SubmitBody<'a>(BTreeMap<u8, &'a GrooveStatsSubmitPlayerPayload>);

    impl Serialize for SubmitBody<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            struct PlayerKey(u8);
            impl Serialize for PlayerKey {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    serializer.collect_str(&format_args!("player{}", self.0))
                }
            }
            let mut map = serializer.serialize_map(Some(self.0.len()))?;
            for (&slot, payload) in &self.0 {
                map.serialize_entry(&PlayerKey(slot), payload)?;
            }
            map.end()
        }
    }

    pub fn submit_request_parts_from_players<'a>(
        players: impl ExactSizeIterator<
            Item = (u8, &'a str, String, &'a GrooveStatsSubmitPlayerPayload),
        >,
    ) -> GrooveStatsSubmitRequestParts {
        let mut payloads = BTreeMap::new();
        let mut headers = Vec::with_capacity(players.len());
        let mut query = Vec::with_capacity(players.len() + 1);
        query.push((
            "maxLeaderboardResults".to_string(),
            GROOVESTATS_SUBMIT_MAX_ENTRIES.to_string(),
        ));
        for (slot, chart_hash, api_key, payload) in players {
            headers.push((format!("x-api-key-player-{slot}"), api_key));
            query.push((format!("chartHashP{slot}"), chart_hash.to_string()));
            // Match JSON object insertion: the last payload for a slot wins, while
            // headers and query parameters keep their original order and duplicates.
            payloads.insert(slot, payload);
        }
        // The fixed schema fits within 1 KiB/player, leaving space for ordinary
        // escaping. Very large escaped strings can grow the output normally.
        let capacity = payloads.values().fold(2usize, |size, payload| {
            size + 1024 + payload.comment.len() + payload.player_options.len()
        });
        let mut body = Vec::with_capacity(capacity);
        serde_json::to_writer(&mut body, &SubmitBody(payloads))
            .expect("serialize GrooveStats submit body");
        GrooveStatsSubmitRequestParts {
            headers,
            query,
            body,
        }
    }

    pub fn encode_player_options(options: &GrooveStatsPlayerOptions) -> String {
        let mut json = Vec::with_capacity(GROOVESTATS_PLAYER_OPTIONS_CAPACITY);
        serde_json::to_writer(&mut json, &options)
            .expect("serialize GrooveStats playerOptions JSON");
        String::from_utf8(json).expect("GrooveStats playerOptions JSON is UTF-8")
    }
}

use deadlib_serialize::json;

macro_rules! options {
    ($module:ident, $speed:expr, $kind:expr, $filter:expr, $mini:expr, $delay:expr, $flags:expr) => {{
        let flags: u32 = $flags;
        $module::GrooveStatsPlayerOptions {
            speed_mod_type: $kind,
            speed_mod: $speed,
            background_filter: $filter,
            hide_targets: flags & 1 != 0,
            hide_song_bg: flags & 2 != 0,
            hide_combo: flags & 4 != 0,
            hide_lifebar: flags & 8 != 0,
            hide_score: flags & 16 != 0,
            hide_danger: flags & 32 != 0,
            hide_combo_explosions: flags & 64 != 0,
            column_flash_on_miss: flags & 128 != 0,
            subtractive_scoring: flags & 256 != 0,
            mini: $mini,
            visual_delay: $delay,
            cover: flags & 512 != 0,
            no_mines: flags & 1024 != 0,
            reverse: flags & 2048 != 0,
            show_fa_plus_window: flags & 4096 != 0,
            show_ex_score: flags & 8192 != 0,
            show_fa_plus_pane: flags & 16384 != 0,
        }
    }};
}
macro_rules! payload {
    ($module:ident, $seed:expr, $decent:expr, $way_off:expr, $comment:expr, $options:expr) => {{
        let n: u32 = $seed;
        $module::GrooveStatsSubmitPlayerPayload {
            rate: n.wrapping_add(50),
            score: n.wrapping_mul(99),
            judgment_counts: $module::GrooveStatsJudgmentCounts {
                fantastic_plus: n,
                fantastic: n.wrapping_add(2),
                excellent: n.rotate_left(7),
                great: n % 1000,
                decent: $decent,
                way_off: $way_off,
                miss: n % 3,
                total_steps: n.wrapping_add(999),
                holds_held: n % 200,
                total_holds: n.rotate_right(11),
                mines_hit: n % 7,
                total_mines: n % 41,
                rolls_held: n % 12,
                total_rolls: n.wrapping_mul(13),
            },
            rescore_counts: $module::GrooveStatsRescoreCounts {
                fantastic_plus: n % 19,
                fantastic: n % 93,
                excellent: n % 7,
                great: n.rotate_left(16),
                decent: n.rotate_right(16),
                way_off: n.wrapping_mul(11),
            },
            used_cmod: n % 2 != 0,
            comment: $comment.to_owned(),
            player_options: $options.to_owned(),
        }
    }};
}
fn compare_options(speed: f64, kind: u8, filter: u8, mini: i32, delay: i32, flags: u32) {
    let expected = options!(old, speed, kind, filter, mini, delay, flags);
    let actual = options!(native, speed, kind, filter, mini, delay, flags);
    assert_eq!(
        old::encode_player_options(&expected),
        native::encode_player_options(&actual),
        "speed bits {:x}",
        speed.to_bits()
    );
    assert_eq!(
        serde_json::to_string(&expected).unwrap(),
        json::to_string(&actual)
    );
    assert_eq!(
        serde_json::to_string_pretty(&expected).unwrap(),
        json::to_string_pretty(&actual)
    );
}
#[test]
fn player_options_native_matches_exact_serde_strings_and_floats() {
    for kind in [0, 1, 2, 3, 255] {
        for speed in [
            0.0,
            -0.0,
            1.0,
            650.0,
            1.35_f32 as f64,
            f64::MIN,
            f64::MAX,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ] {
            for flags in [0, 0x7fff, 0x5555, 0x2aaa] {
                compare_options(speed, kind, 255, i32::MIN, i32::MAX, flags);
            }
        }
    }
    for bit in 0..15 {
        compare_options(2.35_f32 as f64, 1, 40, 15, -14, 1 << bit);
    }
    let mut state = 0x735fb7a812345678u64;
    for _ in 0..20000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        compare_options(
            f64::from_bits(state),
            state as u8,
            (state >> 8) as u8,
            state as i32,
            (state >> 32) as i32,
            state as u32 & 0x7fff,
        );
        compare_options(
            f32::from_bits(state as u32) as f64,
            1,
            0,
            0,
            0,
            state as u32 & 0x7fff,
        );
    }
}

#[test]
fn payload_and_counts_preserve_all_optional_combinations_and_escaping() {
    let all_controls: String = (0..32).map(|b| char::from(b as u8)).collect();
    let long = format!(
        "{}\u{e9}\u{1f3b5} \u{65e5}\u{672c}\u{8a9e} \\\"\n",
        all_controls
    )
    .repeat(300);
    for text in [
        "",
        "[DS], FA+, 99.50EX, 2w, 1m, C650",
        "\u{e9} \u{1f3b5} \\ \"",
        &all_controls,
        &long,
    ] {
        for seed in [0, 1, 9, 10, 99, 100, 999, 1000, 9999, 10000, u32::MAX] {
            for decent in [None, Some(0), Some(u32::MAX)] {
                for way_off in [None, Some(0), Some(u32::MAX)] {
                    let old = payload!(old, seed, decent, way_off, text, text);
                    let new = payload!(native, seed, decent, way_off, text, text);
                    assert_eq!(serde_json::to_string(&old).unwrap(), json::to_string(&new));
                    assert_eq!(
                        serde_json::to_string_pretty(&old).unwrap(),
                        json::to_string_pretty(&new)
                    );
                    assert_eq!(
                        serde_json::to_string(&old.judgment_counts).unwrap(),
                        json::to_string(&new.judgment_counts)
                    );
                    assert_eq!(
                        serde_json::to_string(&old.rescore_counts).unwrap(),
                        json::to_string(&new.rescore_counts)
                    );
                }
            }
        }
    }
}

#[test]
fn full_request_parts_preserve_numeric_slot_order_and_last_payload_wins() {
    let old_options = old::encode_player_options(&options!(old, 650.0, 2, 40, 15, -14, 0x5555));
    let new_options =
        native::encode_player_options(&options!(native, 650.0, 2, 40, 15, -14, 0x5555));
    assert_eq!(old_options, new_options);
    let a = [
        payload!(old, 123, Some(0), None, "[DS], first", &old_options),
        payload!(old, 456, None, Some(3), "[DS], second", &old_options),
        payload!(
            old,
            u32::MAX,
            Some(u32::MAX),
            Some(0),
            "\u{7b2c}\u{4e09} \"\\\u{0000}\u{1f3b5}",
            &old_options
        ),
    ];
    let b = [
        payload!(native, 123, Some(0), None, "[DS], first", &new_options),
        payload!(native, 456, None, Some(3), "[DS], second", &new_options),
        payload!(
            native,
            u32::MAX,
            Some(u32::MAX),
            Some(0),
            "\u{7b2c}\u{4e09} \"\\\u{0000}\u{1f3b5}",
            &new_options
        ),
    ];
    let compare = |slots: &[u8]| {
        let old =
            old::submit_request_parts_from_players(slots.iter().enumerate().map(|(i, &slot)| {
                (
                    slot,
                    "fixture-\"hash",
                    format!("synthetic-key-{i}"),
                    &a[i % 3],
                )
            }));
        let new = native::submit_request_parts_from_players(slots.iter().enumerate().map(
            |(i, &slot)| {
                (
                    slot,
                    "fixture-\"hash",
                    format!("synthetic-key-{i}"),
                    &b[i % 3],
                )
            },
        ));
        assert_eq!(old.headers, new.headers, "{slots:?}");
        assert_eq!(old.query, new.query, "{slots:?}");
        assert_eq!(old.body, new.body, "{slots:?}");
    };
    for slots in [
        &[][..],
        &[1],
        &[2],
        &[1, 2],
        &[2, 1],
        &[1, 1],
        &[2, 2],
        &[0, 255],
        &[255, 0],
        &[100, 10, 1, 0, 2, 100, 255],
        &[1, 1, 1, 1],
    ] {
        compare(slots);
    }
    for i in 0..=u8::MAX {
        compare(&[i]);
        compare(&[i, 255 - i]);
        compare(&[i, i]);
    }
    let all: Vec<u8> = (0..=u8::MAX).rev().collect();
    compare(&all);
    let mut state = 0x4e79215811345678u64;
    for n in 0..1000 {
        let slots: Vec<u8> = (0..(n % 21))
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                (state >> 32) as u8
            })
            .collect();
        compare(&slots);
    }
}

#[test]
fn request_builder_and_options_use_only_native_serialization() {
    let src = include_str!("../../../crates/deadsync-online/src/groovestats.rs");
    let options = src
        .split("pub fn player_options_json(")
        .nth(1)
        .unwrap()
        .split("#[cfg(test)]")
        .next()
        .unwrap();
    assert!(options.contains("encode_player_options(&options)"));
    assert!(!options.contains("serde_json::"));
    assert!(src.contains("submit_request_parts_from_players(players.iter()"));
    let native = include_str!("../../../crates/deadsync-online/src/groovestats/submit_request.rs");
    assert!(!native.contains("serde::"));
    assert!(!native.contains("serde_json::"));
    assert!(!native.contains("Serialize"));
}
