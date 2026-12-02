//! Opens one explicitly requested native backend and renders silence.
//! JSONL reports transport and timestamp observations, not acoustic accuracy.

use deadlib_audio_core::{
    AudioStreamHandle, CallbackClockWindow, MixControls, OutputBackendReady, RenderState,
    SfxReceiver, SfxSender, get_output_timing_snapshot, load_callback_clock_snapshot_now,
    music_total_frames, music_transport, publish_output_backend_ready, sfx_transport,
    timing_diag_last_callback_gap_ns,
};
use deadlib_os::host_time::now_nanos;
use std::any::Any;
use std::fmt::{Display, Write as _};
use std::io::Write as _;
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const ANCHOR_DISTANCE_LIMIT_NS: i128 = 5_000_000_000;

struct Config {
    backend: String,
    device: Option<String>,
    duration: Duration,
    cycles: usize,
}

impl Config {
    fn parse() -> Result<Option<Self>, String> {
        let mut args = std::env::args().skip(1);
        let mut backend = None;
        let mut device = None;
        let mut seconds = 3.0_f64;
        let mut cycles = 2_usize;
        while let Some(flag) = args.next() {
            if matches!(flag.as_str(), "-h" | "--help") {
                println!(
                    "audio-backend-probe --backend NAME [--device ID] [--seconds 3] [--cycles 2]\n\
                     Backends: wasapi, alsa, pipewire, pulse, jack, coreaudio, freebsd.\n\
                     --cycles (alias --reopen) is the total number of open/play/close cycles.\n\
                     --device: WASAPI endpoint ID/name, ALSA PCM name, CoreAudio UID/name,\n\
                     or FreeBSD /dev/dsp path. PipeWire, Pulse and JACK use their default routing.\n\
                     Renders silence in shared mode. JSONL checks callback transport and native\n\
                     timestamp domains; it does not measure speaker latency or acoustic sync."
                );
                return Ok(None);
            }
            let value = args
                .next()
                .ok_or_else(|| format!("missing value after {flag}"))?;
            match flag.as_str() {
                "--backend" => backend = Some(value),
                "--device" => device = Some(value),
                "--seconds" => {
                    seconds = value.parse().map_err(|_| "invalid --seconds value")?;
                }
                "--cycles" | "--reopen" => {
                    cycles = value.parse().map_err(|_| "invalid cycle count")?;
                }
                _ => return Err(format!("unknown argument {flag}")),
            }
        }
        let backend = backend.ok_or("--backend is required")?;
        if !matches!(
            backend.as_str(),
            "wasapi" | "alsa" | "pipewire" | "pulse" | "jack" | "coreaudio" | "freebsd"
        ) {
            return Err(format!("unknown backend {backend}"));
        }
        if !seconds.is_finite() || !(0.1..=3600.0).contains(&seconds) {
            return Err("--seconds must be between 0.1 and 3600".into());
        }
        if !(1..=100).contains(&cycles) {
            return Err("--cycles must be between 1 and 100".into());
        }
        if device
            .as_ref()
            .is_some_and(|value| value.is_empty() || value.contains('\0'))
        {
            return Err("--device must be a nonempty ID without NUL characters".into());
        }
        Ok(Some(Self {
            backend,
            device,
            duration: Duration::from_secs_f64(seconds),
            cycles,
        }))
    }
}

struct JsonLine(String);

impl JsonLine {
    fn new(event: &str) -> Self {
        let mut line = Self("{".into());
        line.string("event", event);
        line
    }

    fn key(&mut self, key: &str) {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        quote_json(&mut self.0, key);
        self.0.push(':');
    }

    fn string(&mut self, key: &str, value: &str) {
        self.key(key);
        quote_json(&mut self.0, value);
    }

    fn number(&mut self, key: &str, value: impl Display) {
        self.key(key);
        write!(&mut self.0, "{value}").unwrap();
    }

    fn emit(mut self) {
        self.0.push('}');
        println!("{}", self.0);
        let _ = std::io::stdout().flush();
    }
}

fn quote_json(output: &mut String, text: &str) {
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if value < ' ' => write!(output, "\\u{:04x}", u32::from(value)).unwrap(),
            value => output.push(value),
        }
    }
    output.push('"');
}

enum WatchdogMessage {
    Arm(&'static str, Instant),
    Clear,
    Quit,
}

struct Watchdog {
    sender: mpsc::Sender<WatchdogMessage>,
    thread: Option<JoinHandle<()>>,
}

impl Watchdog {
    fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = thread::spawn(move || {
            let mut active: Option<(&'static str, Instant)> = None;
            loop {
                let message = if let Some((phase, deadline)) = active {
                    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    {
                        Ok(message) => message,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let mut line = JsonLine::new("timeout");
                            line.string("phase", phase);
                            line.string("error", "native operation exceeded its deadline");
                            line.emit();
                            // A hung native close cannot safely be cancelled from another thread.
                            // Only this standalone probe process is terminated.
                            std::process::exit(124);
                        }
                    }
                } else {
                    match receiver.recv() {
                        Ok(message) => message,
                        Err(_) => return,
                    }
                };
                match message {
                    WatchdogMessage::Arm(phase, deadline) => active = Some((phase, deadline)),
                    WatchdogMessage::Clear => active = None,
                    WatchdogMessage::Quit => return,
                }
            }
        });
        Self {
            sender,
            thread: Some(thread),
        }
    }

    fn arm(&self, phase: &'static str, timeout: Duration) {
        self.sender
            .send(WatchdogMessage::Arm(phase, Instant::now() + timeout))
            .expect("watchdog is running");
    }

    fn clear(&self) {
        let _ = self.sender.send(WatchdogMessage::Clear);
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        let _ = self.sender.send(WatchdogMessage::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct OpenOutput {
    // Drop the native output before its senders. Thread-affine outputs stay here.
    _stream: Box<dyn Any>,
    _music: AudioStreamHandle,
    _sfx: SfxSender,
    ready: OutputBackendReady,
}

fn start_prepared<P, S: 'static>(
    prep: P,
    ready: OutputBackendReady,
    start: fn(P, RenderState, SfxReceiver) -> Result<S, String>,
) -> Result<OpenOutput, String> {
    if ready.device_sample_rate == 0 || ready.device_channels == 0 {
        return Err("backend prepared an invalid sample rate or channel count".into());
    }
    let (music, render_handle) = music_transport(ready.device_sample_rate, ready.device_channels);
    let (sfx, receiver) = sfx_transport(64);
    let render = RenderState::new(
        render_handle,
        Arc::new(MixControls::new()),
        ready.device_channels,
    );
    publish_output_backend_ready(ready.clone());
    let stream = start(prep, render, receiver)?;
    Ok(OpenOutput {
        _stream: Box::new(stream),
        _music: music,
        _sfx: sfx,
        ready,
    })
}

#[cfg(target_os = "linux")]
fn require_default_routing(config: &Config) -> Result<(), String> {
    if config.device.is_some() {
        Err(format!(
            "{} does not support explicit device selection; refusing to ignore --device",
            config.backend
        ))
    } else {
        Ok(())
    }
}

fn open_output(config: &Config) -> Result<OpenOutput, String> {
    match config.backend.as_str() {
        #[cfg(windows)]
        "wasapi" => {
            use deadlib_audio_backend_wasapi as backend;
            let devices = backend::enumerate_output_devices()?;
            let selected = match &config.device {
                Some(requested) => {
                    let mut matches = devices
                        .iter()
                        .filter(|device| device.id == *requested || device.name == *requested);
                    let device = matches
                        .next()
                        .ok_or("requested WASAPI endpoint not found")?;
                    if matches.next().is_some() {
                        return Err("ambiguous WASAPI device name; use its endpoint ID".into());
                    }
                    Some(device)
                }
                None => devices.iter().find(|device| device.is_default),
            };
            let id = config
                .device
                .as_ref()
                .and(selected.map(|device| device.id.clone()));
            let name = selected.map_or_else(|| "default WASAPI output".into(), |d| d.name.clone());
            let prep = backend::prepare(id, name, None, backend::WasapiAccessMode::Shared)?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        #[cfg(target_os = "linux")]
        "alsa" => {
            use deadlib_audio_backend_alsa as backend;
            let name = config
                .device
                .clone()
                .unwrap_or_else(|| "default ALSA output".into());
            let prep = backend::prepare(
                config.device.clone(),
                name,
                48_000,
                2,
                backend::AlsaAccessMode::Shared,
            )?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        #[cfg(target_os = "linux")]
        "pipewire" => {
            use deadlib_audio_backend_pipewire as backend;
            require_default_routing(config)?;
            let prep = backend::prepare(None, 48_000, 2)?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        #[cfg(target_os = "linux")]
        "pulse" => {
            use deadlib_audio_backend_pulse as backend;
            require_default_routing(config)?;
            let prep = backend::prepare(None, 48_000, 2)?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        #[cfg(target_os = "linux")]
        "jack" => {
            use deadlib_audio_backend_jack as backend;
            require_default_routing(config)?;
            let prep = backend::prepare(None, None)?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        #[cfg(target_os = "macos")]
        "coreaudio" => {
            use deadlib_audio_backend_coreaudio as backend;
            let devices = backend::enumerate_output_devices();
            let selected = match &config.device {
                Some(requested) => {
                    let mut matches = devices
                        .iter()
                        .filter(|device| device.uid == *requested || device.name == *requested);
                    let device = matches
                        .next()
                        .ok_or("requested CoreAudio device not found")?;
                    if matches.next().is_some() {
                        return Err("ambiguous CoreAudio device name; use its UID".into());
                    }
                    Some(device)
                }
                None => devices.iter().find(|device| device.is_default),
            };
            let uid = config
                .device
                .as_ref()
                .and(selected.map(|device| device.uid.clone()));
            let name =
                selected.map_or_else(|| "default CoreAudio output".into(), |d| d.name.clone());
            let channels = selected.map_or(2, |device| device.channels);
            let prep = backend::prepare(uid, name, None, channels)?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        #[cfg(target_os = "freebsd")]
        "freebsd" => {
            use deadlib_audio_backend_freebsd_pcm as backend;
            let name = config.device.clone().unwrap_or_else(|| "/dev/dsp".into());
            let prep = backend::prepare(config.device.clone(), name, 48_000, 2)?;
            let ready = prep.ready();
            start_prepared(prep, ready, backend::start)
        }
        _ => Err(format!(
            "backend {} is not available on {}",
            config.backend,
            std::env::consts::OS
        )),
    }
}

#[derive(Default)]
struct Observations {
    samples: u64,
    observed_callback_updates: u64,
    observed_anchor_updates: u64,
    missing_anchor_samples: u64,
    host_regressions: u64,
    frame_regressions: u64,
    invalid_windows: u64,
    distant_anchors: u64,
    device_correlated_samples: u64,
    first_host_ns: u64,
    last_host_ns: u64,
    first_frames: u64,
    last_frames: u64,
    first_anchor_ns: Option<u64>,
    last_anchor_ns: Option<u64>,
    min_anchor_delta_ns: Option<i128>,
    max_anchor_delta_ns: Option<i128>,
    max_observed_callback_gap_ns: u64,
    max_observed_delay_ns: u64,
    quality_samples: [u64; 4],
}

fn callback_key(window: CallbackClockWindow) -> (u64, u64, u64) {
    (
        window.last_nanos,
        window.last_base_frames,
        window.last_callback_frames,
    )
}

fn observe(duration: Duration) -> Observations {
    let (host, initial) = load_callback_clock_snapshot_now(now_nanos);
    let mut observations = Observations {
        first_host_ns: host,
        last_host_ns: host,
        first_frames: initial.total_frames,
        last_frames: initial.total_frames,
        ..Observations::default()
    };
    let mut previous_key = callback_key(initial);
    let until = Instant::now() + duration;
    while Instant::now() < until {
        let (host, window) = load_callback_clock_snapshot_now(now_nanos);
        observations.samples += 1;
        observations.host_regressions += u64::from(host == 0 || host < observations.last_host_ns);
        observations.frame_regressions += u64::from(window.total_frames < observations.last_frames);
        observations.last_host_ns = host;
        observations.last_frames = window.total_frames;
        observations.invalid_windows += u64::from(
            window.last_base_frames > window.total_frames
                || window.last_callback_frames > window.total_frames
                || window.prev_base_frames > window.total_frames,
        );
        if window.last_nanos == 0 {
            observations.missing_anchor_samples += 1;
        } else {
            // Callback timestamps use zero for unavailable and encode valid values plus one.
            let anchor = window.last_nanos - 1;
            observations.first_anchor_ns.get_or_insert(anchor);
            observations.observed_anchor_updates += u64::from(
                observations
                    .last_anchor_ns
                    .is_some_and(|previous| previous != anchor),
            );
            observations.last_anchor_ns = Some(anchor);
            let delta = i128::from(anchor) - i128::from(host);
            observations.distant_anchors += u64::from(delta.abs() > ANCHOR_DISTANCE_LIMIT_NS);
            observations.min_anchor_delta_ns = Some(
                observations
                    .min_anchor_delta_ns
                    .map_or(delta, |minimum| minimum.min(delta)),
            );
            observations.max_anchor_delta_ns = Some(
                observations
                    .max_anchor_delta_ns
                    .map_or(delta, |maximum| maximum.max(delta)),
            );
        }
        observations.device_correlated_samples += u64::from(window.device_correlated);
        let key = callback_key(window);
        if key != previous_key {
            observations.observed_callback_updates += 1;
            observations.max_observed_callback_gap_ns = observations
                .max_observed_callback_gap_ns
                .max(timing_diag_last_callback_gap_ns());
            previous_key = key;
        }
        let timing = get_output_timing_snapshot();
        observations.max_observed_delay_ns = observations
            .max_observed_delay_ns
            .max(timing.estimated_output_delay_ns);
        observations.quality_samples[timing.timing_quality as usize] += 1;
        thread::sleep(Duration::from_millis(1));
    }
    observations
}

fn run(config: Config) -> Result<(), String> {
    let watchdog = Watchdog::new();
    let mut intro = JsonLine::new("probe");
    intro.string("backend", &config.backend);
    intro.string("platform", std::env::consts::OS);
    intro.string("architecture", std::env::consts::ARCH);
    intro.number("cycles", config.cycles);
    intro.number("requested_duration_ns", config.duration.as_nanos());
    intro.string(
        "measurement",
        "native transport and host timestamp domain; no acoustic accuracy claim",
    );
    intro.emit();

    for cycle in 1..=config.cycles {
        watchdog.arm("open", OPEN_TIMEOUT);
        let opening = Instant::now();
        let output = open_output(&config)?;
        let open_ns = opening.elapsed().as_nanos();
        watchdog.arm("observe", config.duration + Duration::from_secs(5));
        let observed = observe(config.duration);
        let timing = get_output_timing_snapshot();
        let ready = output.ready.clone();
        watchdog.arm("close", CLOSE_TIMEOUT);
        let closing = Instant::now();
        drop(output);
        let close_ns = closing.elapsed().as_nanos();
        watchdog.clear();
        let stopped_frames = music_total_frames();
        thread::sleep(Duration::from_millis(20));
        let stopped = music_total_frames() == stopped_frames;

        let passed = observed.last_host_ns > observed.first_host_ns
            && observed.last_frames > observed.first_frames
            && observed.observed_callback_updates >= 2
            && observed
                .last_anchor_ns
                .zip(observed.first_anchor_ns)
                .is_some_and(|(last, first)| last > first)
            && observed.samples > observed.missing_anchor_samples
            && observed.host_regressions == 0
            && observed.frame_regressions == 0
            && observed.invalid_windows == 0
            && observed.distant_anchors == 0
            && stopped;
        let mut line = JsonLine::new("cycle");
        line.number("cycle", cycle);
        line.string("status", if passed { "passed" } else { "failed" });
        line.string("backend", ready.backend_name);
        line.string("device", &ready.device_name);
        line.number("sample_rate_hz", ready.device_sample_rate);
        line.number("channels", ready.device_channels);
        line.number("open_ns", open_ns);
        line.number("close_ns", close_ns);
        line.number("samples", observed.samples);
        line.number(
            "observed_callback_updates",
            observed.observed_callback_updates,
        );
        line.number("observed_anchor_updates", observed.observed_anchor_updates);
        line.string(
            "callback_count_scope",
            "observed updates; polling may miss callbacks",
        );
        line.number("first_host_ns", observed.first_host_ns);
        line.number("last_host_ns", observed.last_host_ns);
        line.number("first_frames", observed.first_frames);
        line.number("last_frames", observed.last_frames);
        line.number(
            "frames_advanced",
            observed.last_frames.saturating_sub(observed.first_frames),
        );
        line.number("missing_anchor_samples", observed.missing_anchor_samples);
        line.number("host_regressions", observed.host_regressions);
        line.number("frame_regressions", observed.frame_regressions);
        line.number("invalid_windows", observed.invalid_windows);
        line.number("distant_anchors", observed.distant_anchors);
        line.number(
            "device_correlated_samples",
            observed.device_correlated_samples,
        );
        if let Some(value) = observed.min_anchor_delta_ns {
            line.number("min_anchor_minus_host_ns", value);
        }
        if let Some(value) = observed.max_anchor_delta_ns {
            line.number("max_anchor_minus_host_ns", value);
        }
        line.number(
            "max_observed_callback_gap_ns",
            observed.max_observed_callback_gap_ns,
        );
        line.number(
            "max_observed_output_delay_ns",
            observed.max_observed_delay_ns,
        );
        line.number("final_output_delay_ns", timing.estimated_output_delay_ns);
        line.string("final_clock", timing.timing_clock.as_str());
        line.string("final_quality", timing.timing_quality.as_str());
        for (index, key) in [
            "quality_unknown",
            "quality_trusted",
            "quality_degraded",
            "quality_fallback",
        ]
        .into_iter()
        .enumerate()
        {
            line.number(key, observed.quality_samples[index]);
        }
        line.number("clock_fallback_count", timing.clock_fallback_count);
        line.number(
            "timing_sanity_failure_count",
            timing.timing_sanity_failure_count,
        );
        line.number("underrun_count", timing.underrun_count);
        line.number("callbacks_stopped_after_close", stopped);
        line.emit();
        if !passed {
            return Err(format!(
                "cycle {cycle} failed native clock/transport checks; see its counters"
            ));
        }
    }
    let mut complete = JsonLine::new("complete");
    complete.string("status", "passed");
    complete.number("cycles", config.cycles);
    complete.emit();
    Ok(())
}

fn main() {
    let result = Config::parse().and_then(|config| config.map_or(Ok(()), run));
    if let Err(error) = result {
        let mut line = JsonLine::new("error");
        line.string("error", &error);
        line.emit();
        std::process::exit(1);
    }
}
