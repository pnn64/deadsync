//! Compare the optional shell performance-case wire contract with the old Serde types.
#![cfg(feature = "native")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-shell/src/app/live_case/wire.rs"]
mod artifact;
#[path = "../../../crates/deadsync-shell/src/frame_pacing_trace/wire.rs"]
mod frame_pacing_trace;
#[path = "../../../crates/deadsync-shell/src/live_case/wire.rs"]
mod live_case;
mod native {
    pub(crate) use super::{artifact::*, frame_pacing_trace::*, live_case::*};
}
mod old {
    use serde::{Deserialize, Serialize};
    use std::path::PathBuf;

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub(crate) struct ExpectedRuntime {
        pub(crate) renderer: String,
        pub(crate) vsync: bool,
        pub(crate) max_fps: u16,
        pub(crate) present_mode: String,
        pub(crate) display_mode: String,
        pub(crate) display_monitor: usize,
        pub(crate) display_name: String,
        pub(crate) display_width: u32,
        pub(crate) display_height: u32,
        pub(crate) display_refresh_millihertz: u32,
        pub(crate) audio_device_index: Option<u16>,
        pub(crate) audio_output_mode: String,
        pub(crate) audio_sample_rate_hz: Option<u32>,
        pub(crate) audio_backend: String,
        pub(crate) audio_fallback_from_native: bool,
    }

    #[derive(Clone, Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(crate) struct Manifest {
        pub(crate) schema: u32,
        pub(crate) name: String,
        pub(crate) data_dir: PathBuf,
        pub(crate) artifact_dir: PathBuf,
        pub(crate) config_sha256: String,
        pub(crate) simfile: PathBuf,
        pub(crate) simfile_sha256: String,
        pub(crate) music_sha256: String,
        pub(crate) play_style: String,
        pub(crate) player_side: String,
        pub(crate) joined: [bool; 2],
        pub(crate) chart_difficulties: [String; 2],
        pub(crate) chart_hashes: [String; 2],
        pub(crate) music_rate: f32,
        pub(crate) autoplay: bool,
        pub(crate) warmup_frames: u32,
        pub(crate) measured_frames: u32,
        pub(crate) expected_runtime: ExpectedRuntime,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
    pub(crate) struct PhaseTail {
        #[serde(rename = "p50_us")]
        pub(crate) p50: u32,
        #[serde(rename = "p95_us")]
        pub(crate) p95: u32,
        #[serde(rename = "p99_us")]
        pub(crate) p99: u32,
        #[serde(rename = "worst_us")]
        pub(crate) worst: u32,
    }

    #[derive(Debug, Serialize)]
    pub(crate) struct NamedPhaseTail {
        pub(crate) phase: &'static str,
        #[serde(flatten)]
        pub(crate) tail: PhaseTail,
    }

    #[derive(Debug, Serialize)]
    pub(crate) struct StorageSlotReport {
        pub(crate) name: String,
        pub(crate) high_capacity: u32,
        pub(crate) growth_events: u32,
    }

    #[derive(Debug, Serialize)]
    pub(crate) struct GameplayPacingReport {
        pub(crate) frames: u32,
        pub(crate) chain_frames: u32,
        pub(crate) other_frames: u32,
        pub(crate) frame_avg_us: f64,
        pub(crate) frame_max_us: u32,
        pub(crate) redraw_late_avg_us: f64,
        pub(crate) redraw_late_max_us: u32,
        pub(crate) redraw_delivery_avg_us: f64,
        pub(crate) redraw_delivery_max_us: u32,
        pub(crate) redraw_delivery_over_1ms: u32,
        pub(crate) redraw_delivery_over_2ms: u32,
        pub(crate) draw_avg_us: f64,
        pub(crate) draw_max_us: u32,
        pub(crate) present_avg_us: f64,
        pub(crate) present_max_us: u32,
        pub(crate) present_over_1ms: u32,
        pub(crate) present_over_3ms: u32,
        pub(crate) sort_fallback_frames: u32,
        pub(crate) sprite_gather_frames: u32,
        pub(crate) sprites_gathered: u64,
        pub(crate) sprite_runs_before: u64,
        pub(crate) sprite_runs_after: u64,
        pub(crate) tail_capped_samples: u32,
        pub(crate) phase_tails: Vec<NamedPhaseTail>,
        pub(crate) total_growth_events: u32,
        pub(crate) storage: Vec<StorageSlotReport>,
        pub(crate) display_error_last_us: i32,
        pub(crate) display_error_abs_avg_us: f64,
        pub(crate) display_error_abs_max_us: u32,
        pub(crate) display_catching_up_frames: u32,
        pub(crate) present_mode: String,
        pub(crate) present_display_clock: String,
        pub(crate) present_host_clock: String,
        pub(crate) present_host_mapped_frames: u32,
        pub(crate) present_inflight_avg: f64,
        pub(crate) present_inflight_max: u8,
        pub(crate) present_image_wait_frames: u32,
        pub(crate) present_back_pressure_frames: u32,
        pub(crate) present_queue_idle_frames: u32,
        pub(crate) present_suboptimal_frames: u32,
        pub(crate) present_refresh_ns: u64,
        pub(crate) present_interval_avg_ns: f64,
        pub(crate) present_interval_max_ns: u64,
        pub(crate) present_margin_avg_ns: f64,
        pub(crate) present_margin_max_ns: u64,
        pub(crate) present_calibration_error_avg_ns: f64,
        pub(crate) present_calibration_error_max_ns: u64,
        pub(crate) audio_backend: String,
        pub(crate) audio_requested_output_mode: String,
        pub(crate) audio_fallback_from_native: bool,
        pub(crate) audio_clock: String,
        pub(crate) audio_timing_quality: String,
        pub(crate) audio_sample_rate_hz: u32,
        pub(crate) audio_device_period_ns: u64,
        pub(crate) audio_stream_latency_ns: u64,
        pub(crate) audio_buffer_frames: u32,
        pub(crate) audio_padding_frames: u32,
        pub(crate) audio_queued_frames: u32,
        pub(crate) audio_estimated_output_delay_ns: u64,
        pub(crate) audio_sanity_failures: u64,
        pub(crate) audio_clock_fallbacks: u64,
        pub(crate) audio_underruns: u64,
    }

    #[derive(Serialize)]
    pub(crate) struct ResolvedCase {
        pub(crate) simfile: String,
        pub(crate) simfile_sha256: String,
        pub(crate) music: String,
        pub(crate) music_sha256: String,
        pub(crate) chart_hashes: [String; 2],
        pub(crate) chart_difficulties: [String; 2],
    }

    #[derive(Serialize)]
    pub(crate) struct RuntimeDisplay {
        pub(crate) name: String,
        pub(crate) window_width: u32,
        pub(crate) window_height: u32,
        pub(crate) monitor_width: u32,
        pub(crate) monitor_height: u32,
        pub(crate) monitor_x: i32,
        pub(crate) monitor_y: i32,
        pub(crate) scale_factor: f64,
        pub(crate) refresh_millihertz: u32,
    }

    #[derive(Serialize)]
    pub(crate) struct ArtifactBuild<'a> {
        pub(crate) version: &'a str,
        pub(crate) hash: &'a str,
        pub(crate) stamp: &'a str,
        pub(crate) executable: String,
        pub(crate) executable_sha256: String,
        pub(crate) os: &'a str,
        pub(crate) arch: &'a str,
    }

    #[derive(Serialize)]
    pub(crate) struct AudioDevice {
        pub(crate) index: usize,
        pub(crate) name: String,
        pub(crate) is_default: bool,
        pub(crate) sample_rates_hz: Vec<u32>,
    }

    #[derive(Serialize)]
    pub(crate) struct LiveCaseArtifact<'a> {
        pub(crate) schema: u32,
        pub(crate) case_name: &'a str,
        pub(crate) manifest: String,
        pub(crate) manifest_sha256: &'a str,
        pub(crate) data_dir: String,
        pub(crate) config: String,
        pub(crate) config_sha256: String,
        pub(crate) expected_runtime: &'a ExpectedRuntime,
        pub(crate) display: &'a RuntimeDisplay,
        pub(crate) audio_devices: Vec<AudioDevice>,
        pub(crate) build: ArtifactBuild<'a>,
        pub(crate) play_style: String,
        pub(crate) player_side: String,
        pub(crate) joined: [bool; 2],
        pub(crate) music_rate: f32,
        pub(crate) autoplay: bool,
        pub(crate) warmup_frames: u32,
        pub(crate) measured_frames: u32,
        pub(crate) resolved: &'a ResolvedCase,
        pub(crate) pacing: GameplayPacingReport,
    }
}

use serde_json::Value;
fn get<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap()
}
fn static_phase(phase: &str) -> &'static str {
    const NAMES: [&str; 12] = [
        "frame",
        "maintenance",
        "actor_build",
        "build_screen",
        "compose",
        "sort",
        "asset_upload",
        "draw",
        "backend_setup",
        "backend_prepare",
        "backend_upload",
        "backend_record",
    ];
    NAMES.into_iter().find(|&name| name == phase).unwrap()
}
macro_rules! artifact_from_capture {
    ($m:ident, $v:expr, $f:expr) => {{
        let v = $v;
        let expected_runtime = $m::ExpectedRuntime {
            renderer: get(&v["expected_runtime"]["renderer"]),
            vsync: get(&v["expected_runtime"]["vsync"]),
            max_fps: get(&v["expected_runtime"]["max_fps"]),
            present_mode: get(&v["expected_runtime"]["present_mode"]),
            display_mode: get(&v["expected_runtime"]["display_mode"]),
            display_monitor: get(&v["expected_runtime"]["display_monitor"]),
            display_name: get(&v["expected_runtime"]["display_name"]),
            display_width: get(&v["expected_runtime"]["display_width"]),
            display_height: get(&v["expected_runtime"]["display_height"]),
            display_refresh_millihertz: get(&v["expected_runtime"]["display_refresh_millihertz"]),
            audio_device_index: get(&v["expected_runtime"]["audio_device_index"]),
            audio_output_mode: get(&v["expected_runtime"]["audio_output_mode"]),
            audio_sample_rate_hz: get(&v["expected_runtime"]["audio_sample_rate_hz"]),
            audio_backend: get(&v["expected_runtime"]["audio_backend"]),
            audio_fallback_from_native: get(&v["expected_runtime"]["audio_fallback_from_native"]),
        };
        let display = $m::RuntimeDisplay {
            name: get(&v["display"]["name"]),
            window_width: get(&v["display"]["window_width"]),
            window_height: get(&v["display"]["window_height"]),
            monitor_width: get(&v["display"]["monitor_width"]),
            monitor_height: get(&v["display"]["monitor_height"]),
            monitor_x: get(&v["display"]["monitor_x"]),
            monitor_y: get(&v["display"]["monitor_y"]),
            scale_factor: get(&v["display"]["scale_factor"]),
            refresh_millihertz: get(&v["display"]["refresh_millihertz"]),
        };
        let resolved = $m::ResolvedCase {
            simfile: get(&v["resolved"]["simfile"]),
            simfile_sha256: get(&v["resolved"]["simfile_sha256"]),
            music: get(&v["resolved"]["music"]),
            music_sha256: get(&v["resolved"]["music_sha256"]),
            chart_hashes: get(&v["resolved"]["chart_hashes"]),
            chart_difficulties: get(&v["resolved"]["chart_difficulties"]),
        };
        let artifact = $m::LiveCaseArtifact {
            schema: get(&v["schema"]),
            case_name: v["case_name"].as_str().unwrap(),
            manifest: get(&v["manifest"]),
            manifest_sha256: v["manifest_sha256"].as_str().unwrap(),
            data_dir: get(&v["data_dir"]),
            config: get(&v["config"]),
            config_sha256: get(&v["config_sha256"]),
            expected_runtime: &expected_runtime,
            display: &display,
            audio_devices: v["audio_devices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| $m::AudioDevice {
                    index: get(&item["index"]),
                    name: get(&item["name"]),
                    is_default: get(&item["is_default"]),
                    sample_rates_hz: get(&item["sample_rates_hz"]),
                })
                .collect(),
            build: $m::ArtifactBuild {
                version: v["build"]["version"].as_str().unwrap(),
                hash: v["build"]["hash"].as_str().unwrap(),
                stamp: v["build"]["stamp"].as_str().unwrap(),
                executable: get(&v["build"]["executable"]),
                executable_sha256: get(&v["build"]["executable_sha256"]),
                os: v["build"]["os"].as_str().unwrap(),
                arch: v["build"]["arch"].as_str().unwrap(),
            },
            play_style: get(&v["play_style"]),
            player_side: get(&v["player_side"]),
            joined: get(&v["joined"]),
            music_rate: get(&v["music_rate"]),
            autoplay: get(&v["autoplay"]),
            warmup_frames: get(&v["warmup_frames"]),
            measured_frames: get(&v["measured_frames"]),
            resolved: &resolved,
            pacing: $m::GameplayPacingReport {
                frames: get(&v["pacing"]["frames"]),
                chain_frames: get(&v["pacing"]["chain_frames"]),
                other_frames: get(&v["pacing"]["other_frames"]),
                frame_avg_us: get(&v["pacing"]["frame_avg_us"]),
                frame_max_us: get(&v["pacing"]["frame_max_us"]),
                redraw_late_avg_us: get(&v["pacing"]["redraw_late_avg_us"]),
                redraw_late_max_us: get(&v["pacing"]["redraw_late_max_us"]),
                redraw_delivery_avg_us: get(&v["pacing"]["redraw_delivery_avg_us"]),
                redraw_delivery_max_us: get(&v["pacing"]["redraw_delivery_max_us"]),
                redraw_delivery_over_1ms: get(&v["pacing"]["redraw_delivery_over_1ms"]),
                redraw_delivery_over_2ms: get(&v["pacing"]["redraw_delivery_over_2ms"]),
                draw_avg_us: get(&v["pacing"]["draw_avg_us"]),
                draw_max_us: get(&v["pacing"]["draw_max_us"]),
                present_avg_us: get(&v["pacing"]["present_avg_us"]),
                present_max_us: get(&v["pacing"]["present_max_us"]),
                present_over_1ms: get(&v["pacing"]["present_over_1ms"]),
                present_over_3ms: get(&v["pacing"]["present_over_3ms"]),
                sort_fallback_frames: get(&v["pacing"]["sort_fallback_frames"]),
                sprite_gather_frames: get(&v["pacing"]["sprite_gather_frames"]),
                sprites_gathered: get(&v["pacing"]["sprites_gathered"]),
                sprite_runs_before: get(&v["pacing"]["sprite_runs_before"]),
                sprite_runs_after: get(&v["pacing"]["sprite_runs_after"]),
                tail_capped_samples: get(&v["pacing"]["tail_capped_samples"]),
                phase_tails: v["pacing"]["phase_tails"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| $m::NamedPhaseTail {
                        phase: static_phase(item["phase"].as_str().unwrap()),
                        tail: $m::PhaseTail {
                            p50: get(&item["p50_us"]),
                            p95: get(&item["p95_us"]),
                            p99: get(&item["p99_us"]),
                            worst: get(&item["worst_us"]),
                        },
                    })
                    .collect(),
                total_growth_events: get(&v["pacing"]["total_growth_events"]),
                storage: v["pacing"]["storage"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| $m::StorageSlotReport {
                        name: get(&item["name"]),
                        high_capacity: get(&item["high_capacity"]),
                        growth_events: get(&item["growth_events"]),
                    })
                    .collect(),
                display_error_last_us: get(&v["pacing"]["display_error_last_us"]),
                display_error_abs_avg_us: get(&v["pacing"]["display_error_abs_avg_us"]),
                display_error_abs_max_us: get(&v["pacing"]["display_error_abs_max_us"]),
                display_catching_up_frames: get(&v["pacing"]["display_catching_up_frames"]),
                present_mode: get(&v["pacing"]["present_mode"]),
                present_display_clock: get(&v["pacing"]["present_display_clock"]),
                present_host_clock: get(&v["pacing"]["present_host_clock"]),
                present_host_mapped_frames: get(&v["pacing"]["present_host_mapped_frames"]),
                present_inflight_avg: get(&v["pacing"]["present_inflight_avg"]),
                present_inflight_max: get(&v["pacing"]["present_inflight_max"]),
                present_image_wait_frames: get(&v["pacing"]["present_image_wait_frames"]),
                present_back_pressure_frames: get(&v["pacing"]["present_back_pressure_frames"]),
                present_queue_idle_frames: get(&v["pacing"]["present_queue_idle_frames"]),
                present_suboptimal_frames: get(&v["pacing"]["present_suboptimal_frames"]),
                present_refresh_ns: get(&v["pacing"]["present_refresh_ns"]),
                present_interval_avg_ns: get(&v["pacing"]["present_interval_avg_ns"]),
                present_interval_max_ns: get(&v["pacing"]["present_interval_max_ns"]),
                present_margin_avg_ns: get(&v["pacing"]["present_margin_avg_ns"]),
                present_margin_max_ns: get(&v["pacing"]["present_margin_max_ns"]),
                present_calibration_error_avg_ns: get(
                    &v["pacing"]["present_calibration_error_avg_ns"],
                ),
                present_calibration_error_max_ns: get(
                    &v["pacing"]["present_calibration_error_max_ns"],
                ),
                audio_backend: get(&v["pacing"]["audio_backend"]),
                audio_requested_output_mode: get(&v["pacing"]["audio_requested_output_mode"]),
                audio_fallback_from_native: get(&v["pacing"]["audio_fallback_from_native"]),
                audio_clock: get(&v["pacing"]["audio_clock"]),
                audio_timing_quality: get(&v["pacing"]["audio_timing_quality"]),
                audio_sample_rate_hz: get(&v["pacing"]["audio_sample_rate_hz"]),
                audio_device_period_ns: get(&v["pacing"]["audio_device_period_ns"]),
                audio_stream_latency_ns: get(&v["pacing"]["audio_stream_latency_ns"]),
                audio_buffer_frames: get(&v["pacing"]["audio_buffer_frames"]),
                audio_padding_frames: get(&v["pacing"]["audio_padding_frames"]),
                audio_queued_frames: get(&v["pacing"]["audio_queued_frames"]),
                audio_estimated_output_delay_ns: get(
                    &v["pacing"]["audio_estimated_output_delay_ns"],
                ),
                audio_sanity_failures: get(&v["pacing"]["audio_sanity_failures"]),
                audio_clock_fallbacks: get(&v["pacing"]["audio_clock_fallbacks"]),
                audio_underruns: get(&v["pacing"]["audio_underruns"]),
            },
        };
        ($f)(&artifact)
    }};
}

fn compare_manifest(raw: &[u8]) {
    let baseline = serde_json::from_slice::<old::Manifest>(raw);
    let native = deadlib_serialize::json::decode_slice::<native::Manifest>(raw);
    match (baseline, native) {
        (Ok(a), Ok(b)) => {
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
            assert_eq!(
                serde_json::to_vec(&a.expected_runtime).unwrap(),
                deadlib_serialize::json::to_vec(&b.expected_runtime)
            );
        }
        (Err(a), Err(b)) => assert_eq!(
            a.to_string(),
            b.to_string(),
            "{}",
            String::from_utf8_lossy(raw)
        ),
        (a, b) => panic!("acceptance mismatch: {a:?} {b:?}"),
    }
}

#[test]
fn strict_manifest_bytes_defaults_and_errors_match() {
    let raw = include_bytes!("fixtures/live-case/manifest.json");
    compare_manifest(raw);
    for i in 0..raw.len() {
        compare_manifest(&raw[..i]);
    }
    let mut sample: Value = serde_json::from_slice(raw).unwrap();
    let expected = sample["expected_runtime"].as_object_mut().unwrap();
    expected.remove("audio_device_index");
    expected.remove("audio_sample_rate_hz");
    compare_manifest(&serde_json::to_vec(&sample).unwrap());
    let mut unknown = sample.clone();
    unknown["unexpected"] = Value::Null;
    compare_manifest(&serde_json::to_vec(&unknown).unwrap());
    let mut unknown = sample.clone();
    unknown["expected_runtime"]["unexpected"] = Value::Null;
    compare_manifest(&serde_json::to_vec(&unknown).unwrap());
    let mut wrong = sample.clone();
    wrong["music_rate"] = Value::String("1.0".into());
    compare_manifest(&serde_json::to_vec(&wrong).unwrap());
    let mut wrong = sample.clone();
    wrong["joined"] = serde_json::json!([true]);
    compare_manifest(&serde_json::to_vec(&wrong).unwrap());
    let mut wrong = sample.clone();
    wrong["expected_runtime"]["max_fps"] = serde_json::json!(65536);
    compare_manifest(&serde_json::to_vec(&wrong).unwrap());
    let mut missing = sample.clone();
    missing.as_object_mut().unwrap().remove("music_rate");
    compare_manifest(&serde_json::to_vec(&missing).unwrap());
    let duplicate = format!(
        "{{\"schema\":1,{}",
        String::from_utf8_lossy(raw).trim_start_matches('{')
    );
    compare_manifest(duplicate.as_bytes());
    // Struct sequence shape is supported, but Option fields are required slots.
    let fields = [
        "schema",
        "name",
        "data_dir",
        "artifact_dir",
        "config_sha256",
        "simfile",
        "simfile_sha256",
        "music_sha256",
        "play_style",
        "player_side",
        "joined",
        "chart_difficulties",
        "chart_hashes",
        "music_rate",
        "autoplay",
        "warmup_frames",
        "measured_frames",
        "expected_runtime",
    ];
    let seq: Vec<_> = fields
        .into_iter()
        .map(|field| sample[field].clone())
        .collect();
    compare_manifest(&serde_json::to_vec(&seq).unwrap());
    for i in 0..seq.len() {
        compare_manifest(&serde_json::to_vec(&seq[..i]).unwrap());
    }
}

#[test]
fn captured_result_artifact_exact_compact_and_pretty() {
    let mut value: Value =
        serde_json::from_slice(include_bytes!("fixtures/live-case/artifact.json")).unwrap();
    let compare = |value: &Value| {
        artifact_from_capture!(old, value, |old: &old::LiveCaseArtifact<'_>| {
            artifact_from_capture!(native, value, |new: &native::LiveCaseArtifact<'_>| {
                assert_eq!(
                    serde_json::to_vec(old).unwrap(),
                    deadlib_serialize::json::to_vec(new)
                );
                assert_eq!(
                    serde_json::to_vec_pretty(old).unwrap(),
                    deadlib_serialize::json::to_vec_pretty(new)
                );
            });
        });
    };
    compare(&value);
    value["pacing"]["phase_tails"][0]["worst_us"] = serde_json::json!(u32::MAX);
    value["expected_runtime"]["audio_device_index"] = serde_json::json!(u16::MAX);
    value["expected_runtime"]["audio_sample_rate_hz"] = Value::Null;
    value["audio_devices"] = serde_json::json!([]);
    compare(&value);
}
