//! ArrowCloud submission bytes and result-image reply parity against Serde.
#![cfg(feature = "native")]
#![allow(dead_code)]
const ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES: usize = 4;
const ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES: usize = 2 * 1024;
#[path = "../../../crates/deadsync-online/src/arrowcloud/submit_wire.rs"]
mod native;
mod old {
    use super::{ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES, ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudSpeed {
        pub value: f64,
        #[serde(rename = "type")]
        pub speed_type: &'static str,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudModifiers {
        #[serde(rename = "visualDelay")]
        pub visual_delay: i32,
        pub acceleration: Vec<&'static str>,
        pub appearance: Vec<&'static str>,
        pub effect: Vec<&'static str>,
        pub mini: i32,
        pub turn: &'static str,
        #[serde(rename = "disabledWindows")]
        pub disabled_windows: &'static str,
        pub speed: ArrowCloudSpeed,
        pub perspective: &'static str,
        pub noteskin: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub scroll: Option<&'static str>,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudRadar {
        #[serde(rename = "Holds")]
        pub holds: [u32; 2],
        #[serde(rename = "Mines")]
        pub mines: [u32; 2],
        #[serde(rename = "Rolls")]
        pub rolls: [u32; 2],
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudLifePoint {
        pub x: f64,
        pub y: f64,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudNpsPoint {
        pub x: f64,
        pub y: f64,
        pub measure: u32,
        pub nps: f64,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudNpsInfo {
        #[serde(rename = "peakNPS")]
        pub peak_nps: f64,
        pub points: Vec<ArrowCloudNpsPoint>,
    }

    #[derive(Debug, Clone, Serialize)]
    #[serde(untagged)]
    pub enum ArrowCloudTimingOffset {
        Seconds(f64),
        Miss(&'static str),
    }

    pub type ArrowCloudTimingDatum = (f64, ArrowCloudTimingOffset);

    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudJudgmentCounts {
        pub fantastic_plus: u32,
        pub fantastic: u32,
        pub excellent: u32,
        pub great: u32,
        pub decent: u32,
        pub way_off: u32,
        pub miss: u32,
        pub total_steps: u32,
        pub holds_held: u32,
        pub total_holds: u32,
        pub mines_hit: u32,
        pub total_mines: u32,
        pub rolls_held: u32,
        pub total_rolls: u32,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ArrowCloudPayload {
        #[serde(rename = "songName")]
        pub song_name: String,
        pub artist: String,
        pub pack: String,
        pub length: String,
        pub hash: String,
        #[serde(rename = "timingData")]
        pub timing_data: Vec<ArrowCloudTimingDatum>,
        pub difficulty: u32,
        pub stepartist: String,
        pub radar: ArrowCloudRadar,
        #[serde(rename = "judgmentCounts")]
        pub judgment_counts: ArrowCloudJudgmentCounts,
        #[serde(rename = "npsInfo")]
        pub nps_info: ArrowCloudNpsInfo,
        #[serde(rename = "lifebarInfo")]
        pub lifebar_info: Vec<ArrowCloudLifePoint>,
        pub modifiers: ArrowCloudModifiers,
        #[serde(rename = "musicRate")]
        pub music_rate: f64,
        #[serde(rename = "usedAutoplay")]
        pub used_autoplay: bool,
        pub passed: bool,
        #[serde(rename = "bodyVersion")]
        pub body_version: &'static str,
        #[serde(rename = "_arrowCloudBodyVersion")]
        pub arrow_cloud_body_version: &'static str,
        #[serde(rename = "_engineName")]
        pub engine_name: &'static str,
        #[serde(rename = "_engineVersion")]
        pub engine_version: &'static str,
    }

    #[derive(Debug, Default, Deserialize)]
    struct ArrowCloudSubmitResponse {
        #[serde(default, rename = "resultImages")]
        result_images: Vec<String>,
    }

    pub(super) fn result_dialog_urls_from_body(body: &str) -> Box<[Box<str>]> {
        if body.trim().is_empty() {
            return Box::default();
        }
        let Ok(response) = serde_json::from_str::<ArrowCloudSubmitResponse>(body) else {
            return Box::default();
        };
        response
            .result_images
            .into_iter()
            .filter_map(|url| {
                let url = url.trim();
                (url.starts_with("https://") && url.len() <= ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES)
                    .then(|| Box::<str>::from(url))
            })
            .take(ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES)
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }
}
macro_rules! payload {
    ($m:ident,$count:expr,$measure_count:expr,$life:expr,$dense:expr) => {{
        let count: usize = $count;
        let measure_count: usize = $measure_count;
        let life: usize = $life;
        let timing_data = (0..count)
            .map(|i| {
                let time = f64::from((i as f32 * 0.137_931_03).mul_add(1.0, 0.152_343_75));
                let offset = if i % 31 == 0 {
                    $m::ArrowCloudTimingOffset::Miss("Miss")
                } else {
                    $m::ArrowCloudTimingOffset::Seconds(f64::from(
                        ((i as i32 % 101) - 50) as f32 * 0.713_083 / 1000.0,
                    ))
                };
                (time, offset)
            })
            .collect();
        let points = (0..measure_count)
            .map(|i| $m::ArrowCloudNpsPoint {
                x: f64::from(i as f32 / measure_count as f32),
                y: (i % 71) as f64 / 72.0,
                measure: i as u32,
                nps: (i % 71) as f64 * 0.381_071_174_451,
            })
            .collect();
        let lifebar_info = (0..life)
            .map(|i| $m::ArrowCloudLifePoint {
                x: f64::from(i as f32 * 1.231_23),
                y: f64::from(1.0 - (i % 53) as f32 / 1000.0),
            })
            .collect();
        $m::ArrowCloudPayload {
            song_name: "Dyscontrolled Galaxy \u{1f98a} \"test\"".to_owned(),
            artist: "Test Artist".to_owned(),
            pack: "Test Pack".to_owned(),
            length: "1:23".to_owned(),
            hash: "deadbeefcafebabe".to_owned(),
            timing_data,
            difficulty: if $dense { 24 } else { 12 },
            stepartist: "Tester".to_owned(),
            radar: $m::ArrowCloudRadar {
                holds: [1, 2],
                mines: [3, 4],
                rolls: [5, 6],
            },
            judgment_counts: $m::ArrowCloudJudgmentCounts {
                fantastic_plus: 10,
                fantastic: 20,
                excellent: 30,
                great: 40,
                decent: 50,
                way_off: 60,
                miss: 3,
                total_steps: count as u32,
                holds_held: 1,
                total_holds: 2,
                mines_hit: 3,
                total_mines: 4,
                rolls_held: 5,
                total_rolls: 6,
            },
            nps_info: $m::ArrowCloudNpsInfo {
                peak_nps: 27.381_071_174_451,
                points,
            },
            lifebar_info,
            modifiers: $m::ArrowCloudModifiers {
                visual_delay: -3,
                acceleration: vec!["Boost", "Brake"],
                appearance: vec!["Sudden"],
                effect: vec!["Tornado"],
                mini: 0,
                turn: "None",
                disabled_windows: "None",
                speed: $m::ArrowCloudSpeed {
                    value: 600.0,
                    speed_type: "C",
                },
                perspective: "Overhead",
                noteskin: "cel".to_owned(),
                scroll: if $dense { Some("Reverse") } else { None },
            },
            music_rate: 1.0,
            used_autoplay: false,
            passed: true,
            body_version: "1.4",
            arrow_cloud_body_version: "1.4",
            engine_name: "DeadSync",
            engine_version: "0.6.177",
        }
    }};
}

fn compare_payload(old: &old::ArrowCloudPayload, new: &native::ArrowCloudPayload) {
    let expected = serde_json::to_vec_pretty(old).unwrap();
    assert_eq!(native::encode_submit_payload(new), expected);
    assert_eq!(deadlib_serialize::json::to_vec_pretty(new), expected);
    assert_eq!(
        deadlib_serialize::json::to_vec(new),
        serde_json::to_vec(old).unwrap()
    );
}

#[test]
fn complete_payload_shapes_and_pretty_wire_bytes_match() {
    for (count, measures, life, dense) in [
        (0, 0, 0, false),
        (1, 0, 0, false),
        (100, 32, 100, false),
        (1000, 130, 100, true),
        (5000, 300, 100, true),
    ] {
        let old = payload!(old, count, measures, life, dense);
        let new = payload!(native, count, measures, life, dense);
        compare_payload(&old, &new);
    }
}

#[test]
fn exact_float_bits_string_escaping_and_integer_boundaries() {
    let mut a = payload!(old, 0, 0, 0, false);
    let mut b = payload!(native, 0, 0, 0, false);
    a.song_name = "song \"quote\" \\ \n\u{0}\u{1f98a}\u{2028}".to_owned();
    b.song_name = a.song_name.clone();
    a.artist = "\u{00e9}\u{96ea}\u{7f}".to_owned();
    b.artist = a.artist.clone();
    a.modifiers.visual_delay = i32::MIN;
    b.modifiers.visual_delay = i32::MIN;
    a.modifiers.mini = i32::MAX;
    b.modifiers.mini = i32::MAX;
    a.modifiers.scroll = Some("");
    b.modifiers.scroll = Some("");
    a.modifiers.noteskin = "x\t\r\n\u{1f98a}".to_owned();
    b.modifiers.noteskin = a.modifiers.noteskin.clone();
    a.radar.holds = [0, u32::MAX];
    b.radar.holds = a.radar.holds;
    a.judgment_counts.total_steps = u32::MAX;
    b.judgment_counts.total_steps = u32::MAX;
    a.difficulty = u32::MAX;
    b.difficulty = u32::MAX;
    let values = [
        0.0,
        -0.0,
        f64::MIN_POSITIVE,
        f64::from_bits(1),
        -f64::from_bits(1),
        f64::MAX,
        f64::MIN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        1.0,
        -1.0,
        1e-7,
        1e-6,
        1e20,
        1e21,
        0.1,
        f64::from(0.137_931_03_f32),
        24.488_208_770_752,
    ];
    for &value in &values {
        a.music_rate = value;
        b.music_rate = value;
        a.modifiers.speed.value = value;
        b.modifiers.speed.value = value;
        a.nps_info.peak_nps = value;
        b.nps_info.peak_nps = value;
        a.timing_data
            .push((value, old::ArrowCloudTimingOffset::Seconds(-value)));
        b.timing_data
            .push((value, native::ArrowCloudTimingOffset::Seconds(-value)));
        compare_payload(&a, &b);
    }
    a.timing_data
        .push((0.0, old::ArrowCloudTimingOffset::Miss("Miss\"\n")));
    b.timing_data
        .push((0.0, native::ArrowCloudTimingOffset::Miss("Miss\"\n")));
    let mut state = 0x1234_5678_9abc_def0_u64;
    for i in 0..10000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let x = f64::from_bits(state);
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let y = f64::from_bits(state);
        a.timing_data
            .push((x, old::ArrowCloudTimingOffset::Seconds(y)));
        b.timing_data
            .push((x, native::ArrowCloudTimingOffset::Seconds(y)));
        if i < 1000 {
            a.nps_info.points.push(old::ArrowCloudNpsPoint {
                x,
                y,
                measure: i,
                nps: -y,
            });
            b.nps_info.points.push(native::ArrowCloudNpsPoint {
                x,
                y,
                measure: i,
                nps: -y,
            });
            a.lifebar_info.push(old::ArrowCloudLifePoint { x, y });
            b.lifebar_info.push(native::ArrowCloudLifePoint { x, y });
        }
    }
    compare_payload(&a, &b);
}

fn compare_body(body: &str) {
    assert_eq!(
        old::result_dialog_urls_from_body(body),
        native::result_dialog_urls_from_body(body),
        "{body:?}"
    );
}

#[test]
fn result_image_filters_validate_entire_response() {
    let fixture = r#"{"resultImages":["  https://cdn.example/one.png  ","http://cdn.example/bad.png","https:\/\/cdn.example\/two.png","https://cdn.example/three.png","https://cdn.example/four.png","https://cdn.example/five.png"],"other":42}"#;
    for body in [
        "",
        " \r\n\t",
        "\u{2003}",
        "not json",
        "null",
        "[]",
        "{}",
        "false",
        r#"{"resultImages":[]}"#,
        fixture,
        r#"{"resultImages":["HTTPS://cdn.example/one.png","https://"]}"#,
        r#"{"resultImages":["https://a","https://b","https://c","https://d",false]}"#,
        r#"{"resultImages":["https://a","https://b","https://c","https://d","\ud800"]}"#,
        r#"{"resultImages":["https://a"],"resultImages":["https://b"]}"#,
        r#"{"resultImages":["https://a"],"resultImages" }"#,
        r#"{"resultImages":null}"#,
        r#"{"resultImages":[null]}"#,
        r#"{"resultImages":["https://a"],"future":1e9999,"ignored":"\ud800"}"#,
        r#"[["https://a"]]"#,
        r#"[["https://a"],0]"#,
        r#"{"resultimages":["https://a"]}"#,
        r#"{"\u0072esultImages":["https://a"]}"#,
        r#"{"resultImages":["https://a"]} trailing"#,
    ] {
        compare_body(body);
        for end in 0..=body.len() {
            if body.is_char_boundary(end) {
                compare_body(&body[..end]);
            }
        }
        for (index, ch) in body.char_indices() {
            for replacement in ['\n', ' ', '\\', '"', ']', '}', ':', '0'] {
                let mut changed = body.to_owned();
                changed.replace_range(index..index + ch.len_utf8(), &replacement.to_string());
                compare_body(&changed);
            }
        }
    }
    for len in [2047, 2048, 2049] {
        let url = format!("https://{}", "a".repeat(len - 8));
        let body = serde_json::json!({"resultImages":[format!("  {url}  ")]}).to_string();
        compare_body(&body);
        let urls = native::result_dialog_urls_from_body(&body);
        assert_eq!(urls.len(), usize::from(len <= 2048));
    }
    for count in [1019, 1020, 1021] {
        let url = format!("https://{}", "\u{00e9}".repeat(count));
        compare_body(&serde_json::json!({"resultImages":[url]}).to_string());
    }
    let urls: Vec<_> = (0..1000)
        .map(|i| {
            if i % 7 == 0 {
                format!("https://cdn.example/{i}.png")
            } else {
                format!("http://cdn.example/{i}.png")
            }
        })
        .collect();
    compare_body(&serde_json::json!({"resultImages":urls,"extra":{"a":true}}).to_string());
    for depth in [125, 126, 127, 128, 200] {
        compare_body(&format!(
            r#"{{"resultImages":["https://a"],"extra":{}0{}}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        ));
    }
}

#[test]
fn runtime_submit_uses_native_pretty_payload_and_result_decoder() {
    let wire = include_str!("../../../crates/deadsync-online/src/arrowcloud/submit_wire.rs");
    assert!(!wire.contains("serde_json::"));
    assert!(!wire.contains("serde::"));
    let runtime = include_str!("../../../crates/deadsync-online/src/arrowcloud.rs");
    let request = runtime
        .split("pub fn submit_score_request(")
        .nth(1)
        .unwrap()
        .split("pub fn legacy_leaderboards_url(")
        .next()
        .unwrap();
    assert!(request.contains("encode_submit_payload"));
    assert!(request.contains("result_dialog_urls_from_body"));
    assert!(!request.contains(".send_json("));
}
