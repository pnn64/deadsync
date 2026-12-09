use crate::act;
use crate::views::TimingHealth;
use deadlib_present::actors::Actor;
use deadlib_present::cache::{TextCache, cached_text, text_cache_with_capacity};
use deadlib_present::space::{screen_height, screen_width};
use deadlib_render_core::{BackendType, ClockDomainTrace, PresentModeTrace};
use deadsync_config::frame_pacing::VisibleStutterSample;
use std::cell::RefCell;
use std::fmt::{self, Write};
use std::sync::Arc;

const TEXT_CACHE_LIMIT: usize = 4096;
const DEBUG_OVERLAY_Z: i16 = 32020;

thread_local! {
    static STATS_TEXT_CACHE: RefCell<TextCache<(u32, u32, u8)>> = RefCell::new(text_cache_with_capacity(256));
    static TIMING_TEXT_CACHE: RefCell<TimingTextCache> = RefCell::new(TimingTextCache::new());
    static STUTTER_TIME_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(1024));
    static STUTTER_LINE_CACHE: RefCell<TextCache<(u32, u32, u32)>> = RefCell::new(text_cache_with_capacity(2048));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct AudioTimingTextKey {
    backend: &'static str,
    requested_output_mode: &'static str,
    fallback_from_native: bool,
    timing_clock: &'static str,
    timing_quality: &'static str,
    sample_rate_hz: u32,
    device_period_ns: u64,
    stream_latency_ns: u64,
    buffer_frames: u32,
    padding_frames: u32,
    queued_frames: u32,
    estimated_output_delay_ns: u64,
    clock_fallback_count: u64,
    timing_sanity_failure_count: u64,
    underrun_count: u64,
}

impl From<deadsync_theme::views::AudioTimingView> for AudioTimingTextKey {
    fn from(audio: deadsync_theme::views::AudioTimingView) -> Self {
        Self {
            backend: audio.backend,
            requested_output_mode: audio.requested_output_mode,
            fallback_from_native: audio.fallback_from_native,
            timing_clock: audio.timing_clock,
            timing_quality: audio.timing_quality,
            sample_rate_hz: audio.sample_rate_hz,
            device_period_ns: audio.device_period_ns,
            stream_latency_ns: audio.stream_latency_ns,
            buffer_frames: audio.buffer_frames,
            padding_frames: audio.padding_frames,
            queued_frames: audio.queued_frames,
            estimated_output_delay_ns: audio.estimated_output_delay_ns,
            clock_fallback_count: audio.clock_fallback_count,
            timing_sanity_failure_count: audio.timing_sanity_failure_count,
            underrun_count: audio.underrun_count,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TimingTextKey {
    interval_ns: u64,
    display_error_bits: u32,
    display_catching_up: bool,
    present_mode: u8,
    display_clock: u8,
    host_clock: u8,
    in_flight_images: u8,
    waited_for_image: bool,
    applied_back_pressure: bool,
    queue_idle_waited: bool,
    suboptimal: bool,
    submitted_present_id: u32,
    completed_present_id: u32,
    calibration_error_ns: u64,
    host_mapped: bool,
    audio: Option<AudioTimingTextKey>,
}

struct TimingTextCache {
    entries: TextCache<TimingTextKey>,
    scratch: String,
    last: Option<(TimingTextKey, Arc<str>)>,
}

impl TimingTextCache {
    fn new() -> Self {
        Self {
            entries: text_cache_with_capacity(256),
            scratch: String::with_capacity(384),
            last: None,
        }
    }

    #[inline(always)]
    fn get(&mut self, timing: TimingHealth) -> Arc<str> {
        let key = timing_text_key(timing);
        // IDs normally advance each frame; reject them before comparing the
        // larger audio key and its backend/clock strings.
        if let Some((last_key, text)) = &self.last
            && last_key.submitted_present_id == key.submitted_present_id
            && last_key.completed_present_id == key.completed_present_id
            && *last_key == key
        {
            return Arc::clone(text);
        }
        if let Some(text) = self.entries.get(&key) {
            return Arc::clone(text);
        }
        self.format(timing, key)
    }

    // Keep formatting and key/Arc replacement out of the small cache-hit path.
    #[inline(never)]
    fn format(&mut self, timing: TimingHealth, key: TimingTextKey) -> Arc<str> {
        self.scratch.clear();
        write_timing_text(&mut self.scratch, timing);
        if let Some((last_key, text)) = &mut self.last
            && text.as_ref() == self.scratch
        {
            *last_key = key;
            return Arc::clone(text);
        }
        let text = Arc::<str>::from(self.scratch.as_str());
        if self.entries.len() < TEXT_CACHE_LIMIT {
            self.entries.insert(key, Arc::clone(&text));
        }
        self.last = Some((key, Arc::clone(&text)));
        text
    }
}

#[inline(always)]
const fn present_mode_key(mode: PresentModeTrace) -> u8 {
    match mode {
        PresentModeTrace::Unknown => 0,
        PresentModeTrace::Fifo => 1,
        PresentModeTrace::FifoRelaxed => 2,
        PresentModeTrace::Mailbox => 3,
        PresentModeTrace::Immediate => 4,
    }
}

#[inline(always)]
const fn clock_domain_key(clock: ClockDomainTrace) -> u8 {
    match clock {
        ClockDomainTrace::Unknown => 0,
        ClockDomainTrace::Device => 1,
        ClockDomainTrace::Monotonic => 2,
        ClockDomainTrace::MonotonicRaw => 3,
        ClockDomainTrace::Qpc => 4,
    }
}

#[inline(always)]
fn timing_text_key(timing: TimingHealth) -> TimingTextKey {
    TimingTextKey {
        interval_ns: timing.interval_ns,
        display_error_bits: timing.display_error_ms.to_bits(),
        display_catching_up: timing.display_catching_up,
        present_mode: present_mode_key(timing.present_mode),
        display_clock: clock_domain_key(timing.display_clock),
        host_clock: clock_domain_key(timing.host_clock),
        in_flight_images: timing.in_flight_images,
        waited_for_image: timing.waited_for_image,
        applied_back_pressure: timing.applied_back_pressure,
        queue_idle_waited: timing.queue_idle_waited,
        suboptimal: timing.suboptimal,
        submitted_present_id: timing.submitted_present_id,
        completed_present_id: timing.completed_present_id,
        calibration_error_ns: timing.calibration_error_ns,
        host_mapped: timing.host_mapped,
        audio: timing.audio.map(Into::into),
    }
}

#[inline(always)]
const fn backend_key(backend: BackendType) -> u8 {
    match backend {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::Vulkan => 0,
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::VulkanPreview => 1,
        BackendType::OpenGL => 2,
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::OpenGLPreview => 3,
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::DirectXPreview => 7,

        #[cfg(target_os = "macos")]
        BackendType::Metal => 4,
        #[cfg(target_os = "macos")]
        BackendType::MetalPreview => 6,
        BackendType::Software => 5,
    }
}

#[inline(always)]
fn cached_stats_text(backend: BackendType, fps: f32, vpf: u32) -> Arc<str> {
    let key = (fps.max(0.0).to_bits(), vpf, backend_key(backend));
    cached_text(&STATS_TEXT_CACHE, key, TEXT_CACHE_LIMIT, || {
        format!("{:.0} FPS\n{} VPF\n{}", fps.max(0.0), vpf, backend)
    })
}

#[inline(always)]
const fn flag(value: bool) -> u8 {
    if value { 1 } else { 0 }
}

struct Milliseconds(u64);

impl fmt::Display for Milliseconds {
    #[inline]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0 {
            formatter.write_str("n/a")
        } else {
            write!(formatter, "{:.2}ms", self.0 as f64 / 1_000_000.0)
        }
    }
}

fn write_timing_text(text: &mut String, timing: TimingHealth) {
    let _ = write!(
        text,
        "Disp err {:+.2}ms catch:{}\nPresent int {}\nMode {} {}->{} map:{}\nQueue {} iw:{} bp:{} qi:{} sub:{}\nIDs {}/{} cal {}",
        timing.display_error_ms,
        flag(timing.display_catching_up),
        Milliseconds(timing.interval_ns),
        timing.present_mode,
        timing.display_clock,
        timing.host_clock,
        flag(timing.host_mapped),
        timing.in_flight_images,
        flag(timing.waited_for_image),
        flag(timing.applied_back_pressure),
        flag(timing.queue_idle_waited),
        flag(timing.suboptimal),
        timing.submitted_present_id,
        timing.completed_present_id,
        Milliseconds(timing.calibration_error_ns),
    );
    if let Some(audio) = timing.audio {
        let _ = write!(
            text,
            "\nAudio {} {}Hz req {} fb:{}\nClk {} {} sf:{} cf:{} out {} xr {}\nBuf {} pad {} q {} tick {} span {}",
            audio.backend,
            audio.sample_rate_hz,
            audio.requested_output_mode,
            flag(audio.fallback_from_native),
            audio.timing_clock,
            audio.timing_quality,
            audio.timing_sanity_failure_count,
            audio.clock_fallback_count,
            Milliseconds(audio.estimated_output_delay_ns),
            audio.underrun_count,
            audio.buffer_frames,
            audio.padding_frames,
            audio.queued_frames,
            Milliseconds(audio.device_period_ns),
            Milliseconds(audio.stream_latency_ns),
        );
    }
}

/// Thread-lifetime, bounded telemetry text interning. Exact source bits form
/// the key, so cache hits preserve formatting byte-for-byte. The cache never
/// evicts, stops admitting entries at `TEXT_CACHE_LIMIT`, and drops with the
/// presentation thread. Formatting reuses scratch storage, and the last result
/// stays reusable after saturation. Consecutive identical text shares its Arc.
#[inline(always)]
fn retained_timing_text(timing: TimingHealth) -> Arc<str> {
    TIMING_TEXT_CACHE.with(|cache| cache.borrow_mut().get(timing))
}

/// Stats overlay: base FPS block plus optional timing-health block, top-right, miso, white.
pub fn push(
    actors: &mut Vec<Actor>,
    backend: BackendType,
    fps: f32,
    vpf: u32,
    timing: Option<TimingHealth>,
) {
    const MARGIN_X: f32 = -16.0;
    const MARGIN_Y: f32 = 16.0;
    const TIMING_OFFSET_Y: f32 = 48.0;

    let w = screen_width();

    let stats_text = cached_stats_text(backend, fps, vpf);
    actors.reserve(1 + usize::from(timing.is_some()));
    actors.push(act!(text:
        align(1.0, 0.0): // Align the whole text block to its top-right corner
        xy(w + MARGIN_X, MARGIN_Y): // Position the block's top-right corner
        zoom(0.65):
        diffuse(1.0, 1.0, 1.0, 1.0):
        font("miso"):
        settext(stats_text): // Use the new multi-line string
        horizalign(right):   // Align each line of text to the right within the block
        z(DEBUG_OVERLAY_Z)
    ));
    if let Some(timing) = timing {
        let timing_text = retained_timing_text(timing);
        actors.push(act!(text:
            align(1.0, 0.0):
            xy(w + MARGIN_X, MARGIN_Y + TIMING_OFFSET_Y):
            zoom(0.5):
            diffuse(1.0, 1.0, 1.0, 1.0):
            font("miso"):
            settext(timing_text):
            horizalign(right):
            z(DEBUG_OVERLAY_Z)
        ));
    }
}

fn format_stutter_time(seconds: f32) -> Arc<str> {
    let centi_total = (seconds.max(0.0) * 100.0).round() as u64;
    let key = (centi_total.min(u64::from(u32::MAX))) as u32;
    cached_text(&STUTTER_TIME_CACHE, key, TEXT_CACHE_LIMIT, || {
        let minutes = centi_total / 6_000;
        let rem = centi_total % 6_000;
        let secs = rem / 100;
        let centis = rem % 100;
        format!("{minutes:02}:{secs:02}.{centis:02}")
    })
}

fn stutter_color(severity: u8, age_seconds: f32) -> [f32; 4] {
    const STUTTER_FADE_SECONDS: f32 = 3.4;
    let alpha = (1.0 - age_seconds / STUTTER_FADE_SECONDS).clamp(0.0, 1.0);
    let rgb = match severity {
        1 => [1.0, 1.0, 1.0],
        2 => [1.0, 1.0, 0.0],
        _ => [1.0, 0.4, 0.4],
    };
    [rgb[0], rgb[1], rgb[2], alpha]
}

pub fn push_stutter(actors: &mut Vec<Actor>, events: &[VisibleStutterSample]) {
    if events.is_empty() {
        return;
    }
    // Match ITG/Simply Love ScreenStatsOverlay skip box metrics:
    // SkipX=SCREEN_RIGHT-100, SkipY=SCREEN_BOTTOM-85, SkipWidth=190, SkipSpacingY=14.
    const SKIP_X_FROM_RIGHT: f32 = 100.0;
    const SKIP_Y_FROM_BOTTOM: f32 = 85.0;
    const SKIP_WIDTH: f32 = 190.0;
    const SKIP_SPACING_Y: f32 = 14.0;
    const SKIP_SLOTS: usize = 5;
    const EDGE_PAD_Y: f32 = 10.0;
    const TEXT_ZOOM: f32 = 1.0;
    let w = screen_width();
    let h = screen_height();
    let skip_x = w - SKIP_X_FROM_RIGHT;
    let skip_y = h - SKIP_Y_FROM_BOTTOM;
    let half_h = (SKIP_SPACING_Y * SKIP_SLOTS as f32).mul_add(0.5, EDGE_PAD_Y);
    let top = skip_y - half_h;
    let bottom = skip_y + half_h;
    actors.reserve(events.len().min(SKIP_SLOTS) + 1);
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(SKIP_WIDTH.mul_add(-0.5, skip_x), top):
        zoomto(SKIP_WIDTH, bottom - top):
        diffuse(0.0, 0.0, 0.0, 0.4):
        z(DEBUG_OVERLAY_Z)
    ));
    let visible = events.len().min(SKIP_SLOTS);
    let line_top = top + EDGE_PAD_Y;
    let line_bottom = bottom - EDGE_PAD_Y;
    for (i, event) in events.iter().take(visible).enumerate() {
        // Match ScreenStatsOverlay's fixed 5-row lane geometry.
        let y = if SKIP_SLOTS == 1 {
            line_top
        } else {
            (line_bottom - line_top).mul_add(i as f32 / (SKIP_SLOTS - 1) as f32, line_top)
        };
        let c = stutter_color(event.severity, event.age_seconds);
        let t = format_stutter_time(event.timestamp_seconds);
        let line = cached_text(
            &STUTTER_LINE_CACHE,
            (
                (event.timestamp_seconds.max(0.0) * 100.0).round() as u32,
                event.frame_ms.max(0.0).to_bits(),
                event.frame_multiple.max(0.0).to_bits(),
            ),
            TEXT_CACHE_LIMIT,
            || {
                format!(
                    "{t}: {:.0}ms ({:.0})",
                    event.frame_ms.max(0.0),
                    event.frame_multiple.max(0.0)
                )
            },
        );
        actors.push(act!(text:
            align(0.5, 0.0):
            xy(skip_x, y - 7.0):
            zoom(TEXT_ZOOM):
            shadowlength(0.0):
            diffuse(c[0], c[1], c[2], c[3]):
            font("miso"):
            settext(line):
            horizalign(center):
            z(DEBUG_OVERLAY_Z + 1)
        ));
    }
}

/// Exact owned-string implementation used immediately before retained telemetry text.
#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_render_core::{ClockDomainTrace, PresentModeTrace};
    use deadsync_theme::views::AudioTimingView;

    fn timing(audio: bool) -> TimingHealth {
        TimingHealth {
            interval_ns: 16_666_667,
            display_error_ms: -0.42,
            display_catching_up: true,
            present_mode: PresentModeTrace::Fifo,
            display_clock: ClockDomainTrace::Device,
            host_clock: ClockDomainTrace::Monotonic,
            in_flight_images: 2,
            waited_for_image: true,
            applied_back_pressure: false,
            queue_idle_waited: false,
            suboptimal: false,
            submitted_present_id: 12_345,
            completed_present_id: 12_344,
            calibration_error_ns: 83_000,
            host_mapped: true,
            audio: audio.then_some(AudioTimingView {
                backend: "WASAPI",
                requested_output_mode: "exclusive",
                fallback_from_native: false,
                timing_clock: "device",
                timing_quality: "precise",
                sample_rate_hz: 48_000,
                device_period_ns: 2_666_667,
                stream_latency_ns: 5_333_334,
                buffer_frames: 256,
                padding_frames: 128,
                queued_frames: 384,
                estimated_output_delay_ns: 8_000_000,
                clock_fallback_count: 1,
                timing_sanity_failure_count: 2,
                underrun_count: 3,
            }),
        }
    }

    #[test]
    fn timing_text_reuses_exact_sources_and_refreshes_changed_values() {
        let source = timing(true);
        let first = retained_timing_text(source);
        let repeated = retained_timing_text(source);
        assert!(Arc::ptr_eq(&first, &repeated));

        let mut changed = source;
        changed.audio.as_mut().unwrap().underrun_count += 1;
        let refreshed = retained_timing_text(changed);
        assert!(!Arc::ptr_eq(&first, &refreshed));
        assert_ne!(first.as_ref(), refreshed.as_ref());
    }
}
