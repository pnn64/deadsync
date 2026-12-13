use super::{
    BackendHost, GpSystemEvent, PadBackend, PadOrderBackend, emit_dir_edges, uuid_from_bytes,
};
use deadlib_platform::input::{PadCode, PadEvent, PadId};
use std::collections::{HashMap, hash_map::Entry};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[path = "wgi/native/mod.rs"]
mod native;
use native::{RawGameController, WgiGamepad};

// Windows.Gaming.Input.GamepadButtons is a 32-bit mask. Preserve the WGI
// values independently of our own stable PadCode assignments.
mod button {
    pub const MENU: u32 = 1;
    pub const VIEW: u32 = 2;
    pub const A: u32 = 4;
    pub const B: u32 = 8;
    pub const X: u32 = 16;
    pub const Y: u32 = 32;
    pub const DPAD_UP: u32 = 64;
    pub const DPAD_DOWN: u32 = 128;
    pub const DPAD_LEFT: u32 = 256;
    pub const DPAD_RIGHT: u32 = 512;
    pub const LEFT_SHOULDER: u32 = 1024;
    pub const RIGHT_SHOULDER: u32 = 2048;
    pub const LEFT_THUMBSTICK: u32 = 4096;
    pub const RIGHT_THUMBSTICK: u32 = 8192;
}

// NOTE: WGI (Windows.Gaming.Input) does not provide per-input events; it only exposes
// added/removed events and a read-based state snapshot API. This backend therefore polls
// GetCurrentReading() and emits only diffs/edges.

// Standard mapped Gamepad button codes (small + stable; not tied to HID usages).
const CODE_BTN_A: u32 = 0x0001;
const CODE_BTN_B: u32 = 0x0002;
const CODE_BTN_X: u32 = 0x0003;
const CODE_BTN_Y: u32 = 0x0004;
const CODE_BTN_LB: u32 = 0x0005;
const CODE_BTN_RB: u32 = 0x0006;
const CODE_BTN_VIEW: u32 = 0x0007;
const CODE_BTN_MENU: u32 = 0x0008;
const CODE_BTN_LS: u32 = 0x0009;
const CODE_BTN_RS: u32 = 0x000A;
const CODE_BTN_LT2: u32 = 0x000B;
const CODE_BTN_RT2: u32 = 0x000C;

// Standard mapped Gamepad axis codes.
const CODE_AXIS_LT: u32 = 0x0100;
const CODE_AXIS_RT: u32 = 0x0101;
const CODE_AXIS_LX: u32 = 0x0102;
const CODE_AXIS_LY: u32 = 0x0103;
const CODE_AXIS_RX: u32 = 0x0104;
const CODE_AXIS_RY: u32 = 0x0105;

// Analog-to-digital thresholds (WGI values are normalized; we scale to i16).
const STICK_DIGITAL_THRESH: i16 = 16_000;
const TRIGGER_DIGITAL_THRESH: i16 = 16_000;

// RawGameController indices (fallback for non-Gamepad devices).
const RAW_BTN_BASE: u32 = 0x1000;
const RAW_AXIS_BASE: u32 = 0x2000;
const WGI_TIMESTAMP_FUTURE_TOLERANCE_NS: u64 = 500_000;
const WGI_TIMESTAMP_STALE_TOLERANCE_NS: u64 = 250_000_000;
const WGI_TIMESTAMP_KIND_SWITCH_TOLERANCE_NS: u64 = 250_000;
// A stalled poll can make another unit fit one new reading better. Require
// consecutive evidence before changing the unit and discarding calibration.
const WGI_TIMESTAMP_KIND_SWITCH_READINGS: u8 = 3;
// Sustained lateness can indicate that the reading clock has stepped or drifted.
// Relearn after several fresh readings, rather than following one stalled poll.
const WGI_OFFSET_RELEARN_MARGIN_NS: i64 = 4_000_000;
const WGI_OFFSET_RELEARN_READINGS: u8 = 8;

const BTN_MAP: [(u32, u32); 10] = [
    (button::MENU, CODE_BTN_MENU),
    (button::VIEW, CODE_BTN_VIEW),
    (button::LEFT_THUMBSTICK, CODE_BTN_LS),
    (button::RIGHT_THUMBSTICK, CODE_BTN_RS),
    (button::LEFT_SHOULDER, CODE_BTN_LB),
    (button::RIGHT_SHOULDER, CODE_BTN_RB),
    (button::A, CODE_BTN_A),
    (button::B, CODE_BTN_B),
    (button::X, CODE_BTN_X),
    (button::Y, CODE_BTN_Y),
];

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum ReadingClockKind {
    #[default]
    Unknown,
    QpcTicks,
    HundredNs,
    Microseconds,
    Nanoseconds,
}

impl ReadingClockKind {
    #[inline(always)]
    fn to_nanos(self, raw: u64, host: BackendHost) -> Option<u64> {
        match self {
            Self::Unknown => None,
            Self::QpcTicks => host.qpc_ticks_to_nanos(raw),
            Self::HundredNs => raw.checked_mul(100),
            Self::Microseconds => raw.checked_mul(1000),
            Self::Nanoseconds => Some(raw),
        }
    }
}

const READING_CLOCK_KINDS: [ReadingClockKind; 4] = [
    ReadingClockKind::QpcTicks,
    ReadingClockKind::HundredNs,
    ReadingClockKind::Microseconds,
    ReadingClockKind::Nanoseconds,
];

#[derive(Clone, Copy, Default)]
struct ReadingClock {
    kind: ReadingClockKind,
    /// Another unit that fit the latest new readings better, and how many.
    challenger: ReadingClockKind,
    challenger_readings: u8,
    /// Host time minus reading time, using the least delayed sample observed.
    /// Zero is a valid offset, distinct from an uncalibrated clock.
    offset_ns: Option<i64>,
    /// Consecutive new readings beyond the relearn margin, and their minimum.
    late_readings: u8,
    late_offset_ns: i64,
    last_raw: u64,
    last_poll_host_nanos: u64,
}

#[inline(always)]
fn offset_between(host_ns: u64, reading_ns: u64) -> Option<i64> {
    (i128::from(host_ns) - i128::from(reading_ns))
        .try_into()
        .ok()
}

#[inline(always)]
const fn apply_offset(reading_ns: u64, offset_ns: i64) -> u64 {
    if offset_ns >= 0 {
        reading_ns.saturating_add(offset_ns as u64)
    } else {
        reading_ns.saturating_sub(offset_ns.unsigned_abs())
    }
}

impl ReadingClock {
    #[inline(always)]
    const fn seed(&mut self, raw: u64, poll_host_nanos: u64) {
        if raw == 0 || poll_host_nanos == 0 {
            return;
        }
        self.last_raw = raw;
        self.last_poll_host_nanos = poll_host_nanos;
    }

    #[inline(always)]
    fn delta_error(
        kind: ReadingClockKind,
        prev_raw: u64,
        raw: u64,
        host_delta: u64,
        host: BackendHost,
    ) -> Option<u64> {
        let prev_ns = kind.to_nanos(prev_raw, host)?;
        let raw_ns = kind.to_nanos(raw, host)?;
        if raw_ns <= prev_ns {
            return None;
        }
        Some((raw_ns - prev_ns).abs_diff(host_delta))
    }

    #[inline(always)]
    fn pick_kind(
        prev_raw: u64,
        raw: u64,
        host_delta: u64,
        host: BackendHost,
    ) -> Option<(ReadingClockKind, u64)> {
        let mut best = None;
        let mut best_error = u64::MAX;
        for kind in READING_CLOCK_KINDS {
            let Some(error_ns) = Self::delta_error(kind, prev_raw, raw, host_delta, host) else {
                continue;
            };
            if error_ns < best_error {
                best_error = error_ns;
                best = Some(kind);
            }
        }
        let threshold_ns = 5_000_000_u64.max(host_delta / 2);
        if best_error <= threshold_ns {
            best.map(|kind| (kind, best_error))
        } else {
            None
        }
    }

    #[inline(always)]
    fn update_kind(&mut self, raw: u64, poll_host_nanos: u64, host: BackendHost) {
        if self.last_raw == 0
            || raw <= self.last_raw
            || self.last_poll_host_nanos == 0
            || poll_host_nanos <= self.last_poll_host_nanos
        {
            self.challenger_readings = 0;
            return;
        }
        let host_delta = poll_host_nanos - self.last_poll_host_nanos;
        let Some((best_kind, best_error)) = Self::pick_kind(self.last_raw, raw, host_delta, host)
        else {
            self.challenger_readings = 0;
            return;
        };
        if self.kind == best_kind {
            self.challenger_readings = 0;
            return;
        }
        if self.kind == ReadingClockKind::Unknown {
            self.switch_kind(best_kind);
            return;
        }
        let beaten = Self::delta_error(self.kind, self.last_raw, raw, host_delta, host)
            .is_none_or(|current_error| {
                best_error.saturating_add(WGI_TIMESTAMP_KIND_SWITCH_TOLERANCE_NS) < current_error
            });
        if !beaten {
            self.challenger_readings = 0;
            return;
        }
        if self.challenger != best_kind {
            self.challenger = best_kind;
            self.challenger_readings = 0;
        }
        self.challenger_readings += 1;
        if self.challenger_readings == WGI_TIMESTAMP_KIND_SWITCH_READINGS {
            self.switch_kind(best_kind);
        }
    }

    #[inline(always)]
    const fn switch_kind(&mut self, kind: ReadingClockKind) {
        self.kind = kind;
        self.challenger_readings = 0;
        self.offset_ns = None;
        self.late_readings = 0;
    }

    /// Learn from the first poll of a new reading. Polling latency can only
    /// increase the observed difference, so retain its minimum until a sustained
    /// change requires calibration again.
    #[inline(always)]
    fn learn_offset(&mut self, sample_ns: i64) {
        let Some(offset_ns) = self.offset_ns else {
            self.offset_ns = Some(sample_ns);
            return;
        };
        if sample_ns <= offset_ns.saturating_add(WGI_OFFSET_RELEARN_MARGIN_NS) {
            self.offset_ns = Some(offset_ns.min(sample_ns));
            self.late_readings = 0;
            return;
        }
        self.late_offset_ns = if self.late_readings == 0 {
            sample_ns
        } else {
            self.late_offset_ns.min(sample_ns)
        };
        self.late_readings += 1;
        if self.late_readings == WGI_OFFSET_RELEARN_READINGS {
            self.offset_ns = Some(self.late_offset_ns);
            self.late_readings = 0;
        }
    }

    #[inline(always)]
    fn host_nanos(&mut self, raw: u64, poll_host_nanos: u64, host: BackendHost) -> Option<u64> {
        if raw == 0 || poll_host_nanos == 0 {
            self.challenger_readings = 0;
            self.late_readings = 0;
            return None;
        }
        if raw != self.last_raw && self.last_raw != 0 && self.last_poll_host_nanos != 0 {
            self.update_kind(raw, poll_host_nanos, host);
        }
        let reading_ns = self.kind.to_nanos(raw, host)?;
        let offset_sample = offset_between(poll_host_nanos, reading_ns)?;
        // Later polls of the same reading only add their own delay.
        if raw != self.last_raw || self.offset_ns.is_none() {
            self.learn_offset(offset_sample);
        }
        let mapped = apply_offset(reading_ns, self.offset_ns?);
        if mapped > poll_host_nanos.saturating_add(WGI_TIMESTAMP_FUTURE_TOLERANCE_NS) {
            return None;
        }
        if poll_host_nanos.saturating_sub(mapped) > WGI_TIMESTAMP_STALE_TOLERANCE_NS {
            return None;
        }
        Some(mapped.min(poll_host_nanos))
    }

    #[inline(always)]
    fn sample_time(
        &mut self,
        raw: u64,
        polled_at: Instant,
        poll_host_nanos: u64,
        host: BackendHost,
    ) -> (Instant, u64) {
        let host_nanos = self.sample_host_nanos(raw, poll_host_nanos, host);
        // Mapped timestamps are clamped to the poll sample, including fallback.
        let timestamp = polled_at
            .checked_sub(Duration::from_nanos(poll_host_nanos - host_nanos))
            .unwrap_or(polled_at);
        (timestamp, host_nanos)
    }

    #[inline(always)]
    fn sample_host_nanos(&mut self, raw: u64, poll_host_nanos: u64, host: BackendHost) -> u64 {
        let host_nanos = self
            .host_nanos(raw, poll_host_nanos, host)
            .unwrap_or(poll_host_nanos);
        if raw != self.last_raw {
            self.last_raw = raw;
            self.last_poll_host_nanos = poll_host_nanos;
        }
        host_nanos
    }

    #[inline(always)]
    fn observe_if_advanced(&mut self, raw: u64, host: BackendHost) {
        if raw == self.last_raw {
            return;
        }
        let poll_host_nanos = host.now_nanos();
        self.sample_host_nanos(raw, poll_host_nanos, host);
    }
}

#[inline(always)]
fn pressed(btns: u32, m: u32) -> bool {
    (btns & m) != 0
}

#[inline(always)]
fn gamepad_dirs(buttons: u32, axes: [i16; 6]) -> [bool; 4] {
    let dpad = [
        pressed(buttons, button::DPAD_UP),
        pressed(buttons, button::DPAD_DOWN),
        pressed(buttons, button::DPAD_LEFT),
        pressed(buttons, button::DPAD_RIGHT),
    ];
    let stick = [
        axes[3] >= STICK_DIGITAL_THRESH,
        axes[3] <= -STICK_DIGITAL_THRESH,
        axes[2] <= -STICK_DIGITAL_THRESH,
        axes[2] >= STICK_DIGITAL_THRESH,
    ];
    [
        dpad[0] || stick[0],
        dpad[1] || stick[1],
        dpad[2] || stick[2],
        dpad[3] || stick[3],
    ]
}

#[inline(always)]
fn gamepad_button_edges(previous: u32, current: u32, mut emit: impl FnMut(u32, bool)) {
    // Only menu/view, face, shoulder and thumbstick bits have raw button codes.
    // D-pad edges are emitted separately by emit_dir_edges.
    let changed = previous ^ current;
    if changed & 0x3c3f == 0 {
        return;
    }
    for (mask, code) in BTN_MAP {
        if changed & mask == 0 {
            continue;
        }
        emit(code, pressed(current, mask));
    }
}

#[inline(always)]
fn scale_axis(v: f64) -> i16 {
    let v = if v.is_finite() { v } else { 0.0 };
    // The i16 cast already saturates the upper bound at 32767.
    let v = v.max(-1.0);
    (v * 32767.0) as i16
}

#[cfg(any(test, not(target_feature = "sse2")))]
#[inline(always)]
fn scale_trigger(v: f64) -> i16 {
    let v = if v.is_finite() { v } else { 0.0 };
    let v = v.max(0.0);
    (v * 32767.0) as i16
}

#[inline(always)]
#[cfg(all(
    any(target_arch = "x86_64", target_arch = "x86"),
    target_feature = "sse2"
))]
fn scale_six<const TRIGGERS: bool>(values: [f64; 6]) -> [i16; 6] {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is a target feature. Three unaligned pairs span exactly
    // six doubles. Mask non-finite inputs before clamping, then truncate in
    // pairs. Clamping before multiplication gives the same saturated i16.
    unsafe {
        let scale = |offset, low| {
            let v = _mm_loadu_pd(values.as_ptr().add(offset));
            let abs = _mm_andnot_pd(_mm_set1_pd(-0.0), v);
            let finite = _mm_and_pd(v, _mm_cmple_pd(abs, _mm_set1_pd(f64::MAX)));
            let limited = _mm_min_pd(_mm_max_pd(finite, _mm_set1_pd(low)), _mm_set1_pd(1.0));
            _mm_cvttpd_epi32(_mm_mul_pd(limited, _mm_set1_pd(32767.0)))
        };
        let first = _mm_unpacklo_epi64(scale(0, if TRIGGERS { 0.0 } else { -1.0 }), scale(2, -1.0));
        let packed = _mm_packs_epi32(first, scale(4, -1.0));
        let lanes: [i16; 8] = std::mem::transmute(packed);
        [lanes[0], lanes[1], lanes[2], lanes[3], lanes[4], lanes[5]]
    }
}

#[inline(always)]
#[cfg(not(all(
    any(target_arch = "x86_64", target_arch = "x86"),
    target_feature = "sse2"
)))]
fn scale_six<const TRIGGERS: bool>([lt, rt, lx, ly, rx, ry]: [f64; 6]) -> [i16; 6] {
    [
        if TRIGGERS {
            scale_trigger(lt)
        } else {
            scale_axis(lt)
        },
        if TRIGGERS {
            scale_trigger(rt)
        } else {
            scale_axis(rt)
        },
        scale_axis(lx),
        scale_axis(ly),
        scale_axis(rx),
        scale_axis(ry),
    ]
}

#[inline(always)]
fn gamepad_reading_changed(
    buttons_prev: u32,
    buttons_now: u32,
    axes_prev: [i16; 6],
    axes_now: [i16; 6],
) -> bool {
    buttons_now != buttons_prev || axes_now != axes_prev
}

#[inline(always)]
fn raw_reading_changed(
    buttons_prev: &[bool],
    buttons_now: &[bool],
    axes_prev: &[i16],
    axes_now: &[f64],
    dir_prev: [bool; 4],
    dir_now: [bool; 4],
) -> bool {
    if buttons_now != buttons_prev || dir_now != dir_prev {
        return true;
    }
    // The device buffers have the same fixed length. Compare six axes at
    // once using exactly the gamepad conversion, with signed axes throughout.
    let (blocks, tail) = axes_now.as_chunks::<6>();
    let (prev_blocks, prev_tail) = axes_prev.as_chunks::<6>();
    blocks
        .iter()
        .zip(prev_blocks)
        .any(|(&now, &prev)| scale_six::<false>(now) != prev)
        || tail
            .iter()
            .zip(prev_tail)
            .any(|(&axis, &previous)| scale_axis(axis) != previous)
}

#[inline(always)]
fn switch_dirs(switches: &[i32]) -> [bool; 4] {
    // WGI positions run clockwise from up (1). Simultaneous switches
    // contribute independently, even when they point in opposite directions.
    const UP: u8 = 1;
    const DOWN: u8 = 2;
    const LEFT: u8 = 4;
    const RIGHT: u8 = 8;
    const POSITIONS: [u8; 9] = [
        0,
        UP,
        UP | RIGHT,
        RIGHT,
        DOWN | RIGHT,
        DOWN,
        DOWN | LEFT,
        LEFT,
        UP | LEFT,
    ];
    let mut mask = 0;
    for &pos in switches {
        mask |= POSITIONS.get(pos as usize).copied().unwrap_or(0);
    }
    [
        mask & UP != 0,
        mask & DOWN != 0,
        mask & LEFT != 0,
        mask & RIGHT != 0,
    ]
}

fn uuid_from_non_roamable_id(c: &RawGameController) -> Option<[u8; 16]> {
    c.identity(|wide| {
        // HID paths normally fit entirely in ASCII. Keep the original lossy
        // UTF-16 conversion for longer IDs, surrogate pairs and invalid units.
        if wide.len() <= 256 && wide.iter().all(|&x| x <= 127) {
            let mut bytes = [0u8; 256];
            for (dst, &unit) in bytes.iter_mut().zip(wide) {
                *dst = unit as u8;
            }
            uuid_from_bytes(&bytes[..wide.len()])
        } else {
            uuid_from_bytes(String::from_utf16_lossy(wide).as_bytes())
        }
    })
}

enum Msg {
    Added(RawGameController),
    Removed(RawGameController),
}

#[inline(always)]
fn handle_msg(ctx: &mut Ctx, msg: Msg) {
    match msg {
        Msg::Added(c) => add_controller(ctx, c),
        Msg::Removed(c) => remove_controller(ctx, c),
    }
}

#[inline(always)]
fn drain_msgs(rx: &mpsc::Receiver<Msg>, ctx: &mut Ctx) {
    while let Ok(msg) = rx.try_recv() {
        handle_msg(ctx, msg);
    }
}

struct GamepadState {
    pad: WgiGamepad,
    buttons_prev: u32,
    axes_prev: [i16; 6],
    dir: [bool; 4],
    clock: ReadingClock,
}

struct RawState {
    // Current/previous buffers are sized together at creation and never resized.
    buttons_prev: Vec<bool>,
    buttons_now: Vec<bool>,
    switches: Vec<i32>,
    axes: Vec<f64>,
    axes_prev: Vec<i16>,
    dir: [bool; 4],
    clock: ReadingClock,
}

enum Kind {
    Gamepad(GamepadState),
    Raw(RawState),
}

struct Dev {
    id: PadId,
    name: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    uuid: [u8; 16],
    controller: RawGameController,
    kind: Kind,
}

struct Ctx {
    host: BackendHost,
    emit_pad: Box<dyn FnMut(PadEvent) + Send>,
    emit_sys: Box<dyn FnMut(GpSystemEvent) + Send>,
    devs: Vec<Dev>,
    idx_by_uuid: HashMap<[u8; 16], usize>,
    id_by_uuid: HashMap<[u8; 16], PadId>,
    startup_grace_until: Instant,
}

impl Ctx {
    #[inline(always)]
    fn emit_disconnected(&mut self, dev: &Dev) {
        let initial = Instant::now() < self.startup_grace_until;
        (self.emit_sys)(GpSystemEvent::Disconnected {
            name: dev.name.clone(),
            id: dev.id,
            backend: PadBackend::WindowsWgi,
            initial,
        });
    }
}

fn add_controller(ctx: &mut Ctx, controller: RawGameController) {
    let Some(uuid) = uuid_from_non_roamable_id(&controller) else {
        return;
    };
    if ctx.idx_by_uuid.contains_key(&uuid) {
        return;
    }

    let vendor_id = controller.vendor();
    let product_id = controller.product();
    if ctx.host.device_claimed(vendor_id, product_id) {
        deadlib_log::debug!(
            "WGI: ignoring pad (vid={vendor_id:04x?} pid={product_id:04x?}); claimed by another input provider"
        );
        return;
    }

    let id = match ctx.id_by_uuid.entry(uuid) {
        Entry::Occupied(entry) => *entry.get(),
        Entry::Vacant(entry) => {
            // Stable, persisted slot so this pad keeps the same PadId across launches.
            let id = ctx.host.pad_id_for_uuid(PadOrderBackend::Wgi, uuid);
            *entry.insert(id)
        }
    };

    let name = controller
        .display_name()
        .unwrap_or_else(|| "WGI".to_string());

    let kind = if let Some(pad) = controller.gamepad() {
        let (last_time, buttons_prev, axes_prev, want) = if let Some(reading) = pad.reading() {
            let buttons_prev = reading.buttons;
            let axes_prev = scale_six::<true>(reading.axes);
            let want = gamepad_dirs(buttons_prev, axes_prev);
            (reading.timestamp, buttons_prev, axes_prev, want)
        } else {
            (0, 0, [0i16; 6], [false; 4])
        };
        let mut clock = ReadingClock::default();
        clock.seed(last_time, ctx.host.now_nanos());
        Kind::Gamepad(GamepadState {
            pad,
            buttons_prev,
            axes_prev,
            dir: want,
            clock,
        })
    } else {
        let (axis_count, button_count, switch_count) = controller.counts();

        let mut buttons_prev = vec![false; button_count];
        let buttons_now = vec![false; button_count];
        let mut switches = vec![0; switch_count];
        let mut axes = vec![0.0; axis_count];
        let last_time = controller
            .reading(&mut buttons_prev, &mut switches, &mut axes)
            .unwrap_or(0);
        let mut axes_prev = vec![0i16; axis_count];
        for i in 0..axis_count {
            axes_prev[i] = scale_axis(axes[i]);
        }
        let want = switch_dirs(&switches);
        let mut clock = ReadingClock::default();
        clock.seed(last_time, ctx.host.now_nanos());
        Kind::Raw(RawState {
            buttons_prev,
            buttons_now,
            switches,
            axes,
            axes_prev,
            dir: want,
            clock,
        })
    };

    let dev = Dev {
        id,
        name,
        vendor_id,
        product_id,
        uuid,
        controller,
        kind,
    };

    ctx.idx_by_uuid.insert(uuid, ctx.devs.len());
    ctx.devs.push(dev);
    let dev = ctx.devs.last().unwrap();
    let name = dev.name.clone();
    let id = dev.id;
    let vendor_id = dev.vendor_id;
    let product_id = dev.product_id;
    let initial = Instant::now() < ctx.startup_grace_until;
    (ctx.emit_sys)(GpSystemEvent::Connected {
        name,
        id,
        vendor_id,
        product_id,
        backend: PadBackend::WindowsWgi,
        initial,
    });
}

fn remove_controller(ctx: &mut Ctx, controller: RawGameController) {
    let Some(uuid) = uuid_from_non_roamable_id(&controller) else {
        return;
    };
    let Some(idx) = ctx.idx_by_uuid.remove(&uuid) else {
        return;
    };
    let dev = ctx.devs.swap_remove(idx);
    ctx.emit_disconnected(&dev);
    if idx < ctx.devs.len() {
        let uuid2 = ctx.devs[idx].uuid;
        ctx.idx_by_uuid.insert(uuid2, idx);
    }
}

fn pump_gamepad<F>(
    emit_pad: &mut F,
    id: PadId,
    uuid: [u8; 16],
    st: &mut GamepadState,
    host: BackendHost,
) where
    F: FnMut(PadEvent),
{
    let Some(reading) = st.pad.reading() else {
        return;
    };

    let old_lt = st.axes_prev[0];
    let old_rt = st.axes_prev[1];

    let axis_values = scale_six::<true>(reading.axes);
    let [lt, rt, ..] = axis_values;
    if !gamepad_reading_changed(st.buttons_prev, reading.buttons, st.axes_prev, axis_values) {
        // Frozen WGI readings cannot improve clock calibration. If only the
        // hardware timestamp advanced, retain that sample without constructing
        // the `Instant` needed solely by emitted events.
        st.clock.observe_if_advanced(reading.timestamp, host);
        return;
    }

    // Directions are derived entirely from the buttons and scaled axes above.
    let want = gamepad_dirs(reading.buttons, axis_values);
    let (polled_at, poll_host_nanos) = host.sample_time();
    let (timestamp, host_nanos) =
        st.clock
            .sample_time(reading.timestamp, polled_at, poll_host_nanos, host);

    emit_dir_edges(emit_pad, id, &mut st.dir, timestamp, host_nanos, want);

    gamepad_button_edges(st.buttons_prev, reading.buttons, |code_u32, new_pressed| {
        (emit_pad)(PadEvent::RawButton {
            id,
            timestamp,
            host_nanos,
            code: PadCode(code_u32),
            uuid,
            value: if new_pressed { 1.0 } else { 0.0 },
            pressed: new_pressed,
        });
    });
    st.buttons_prev = reading.buttons;

    let axis_codes = [
        CODE_AXIS_LT,
        CODE_AXIS_RT,
        CODE_AXIS_LX,
        CODE_AXIS_LY,
        CODE_AXIS_RX,
        CODE_AXIS_RY,
    ];
    for (i, (&code_u32, &v)) in axis_codes.iter().zip(&axis_values).enumerate() {
        if st.axes_prev[i] == v {
            continue;
        }
        st.axes_prev[i] = v;
        (emit_pad)(PadEvent::RawAxis {
            id,
            timestamp,
            host_nanos,
            code: PadCode(code_u32),
            uuid,
            value: f32::from(v),
        });
    }

    // Treat triggers as digital buttons (lets the mappings UI capture them).
    let old_lt_pressed = old_lt >= TRIGGER_DIGITAL_THRESH;
    let old_rt_pressed = old_rt >= TRIGGER_DIGITAL_THRESH;
    let lt_pressed = lt >= TRIGGER_DIGITAL_THRESH;
    let rt_pressed = rt >= TRIGGER_DIGITAL_THRESH;

    if lt_pressed != old_lt_pressed {
        (emit_pad)(PadEvent::RawButton {
            id,
            timestamp,
            host_nanos,
            code: PadCode(CODE_BTN_LT2),
            uuid,
            value: if lt_pressed { 1.0 } else { 0.0 },
            pressed: lt_pressed,
        });
    }
    if rt_pressed != old_rt_pressed {
        (emit_pad)(PadEvent::RawButton {
            id,
            timestamp,
            host_nanos,
            code: PadCode(CODE_BTN_RT2),
            uuid,
            value: if rt_pressed { 1.0 } else { 0.0 },
            pressed: rt_pressed,
        });
    }
}

fn pump_raw<F>(
    emit_pad: &mut F,
    id: PadId,
    uuid: [u8; 16],
    controller: &RawGameController,
    st: &mut RawState,
    host: BackendHost,
) where
    F: FnMut(PadEvent),
{
    let Some(time) = controller.reading(&mut st.buttons_now, &mut st.switches, &mut st.axes) else {
        return;
    };

    let want = switch_dirs(&st.switches);
    if !raw_reading_changed(
        &st.buttons_prev,
        &st.buttons_now,
        &st.axes_prev,
        &st.axes,
        st.dir,
        want,
    ) {
        st.clock.observe_if_advanced(time, host);
        return;
    }

    let (polled_at, poll_host_nanos) = host.sample_time();
    let (timestamp, host_nanos) = st.clock.sample_time(time, polled_at, poll_host_nanos, host);

    for (i, (&pressed, &previous)) in st.buttons_now.iter().zip(&st.buttons_prev).enumerate() {
        if pressed == previous {
            continue;
        }
        let Some(code_u32) = RAW_BTN_BASE.checked_add(i as u32) else {
            continue;
        };
        (emit_pad)(PadEvent::RawButton {
            id,
            timestamp,
            host_nanos,
            code: PadCode(code_u32),
            uuid,
            value: if pressed { 1.0 } else { 0.0 },
            pressed,
        });
    }
    std::mem::swap(&mut st.buttons_prev, &mut st.buttons_now);

    emit_dir_edges(emit_pad, id, &mut st.dir, timestamp, host_nanos, want);

    for (i, (&axis, previous)) in st.axes.iter().zip(&mut st.axes_prev).enumerate() {
        let v = scale_axis(axis);
        if *previous == v {
            continue;
        }
        *previous = v;
        let Some(code_u32) = RAW_AXIS_BASE.checked_add(i as u32) else {
            continue;
        };
        (emit_pad)(PadEvent::RawAxis {
            id,
            timestamp,
            host_nanos,
            code: PadCode(code_u32),
            uuid,
            value: f32::from(v),
        });
    }
}

fn enumerate_existing(ctx: &mut Ctx) {
    let Some(list) = native::controllers() else {
        return;
    };
    let Some(count) = list.size() else {
        return;
    };
    // Avoid RawGameControllers.into_iter(); it has a history of crashing under Steam.
    for i in 0..count {
        if let Some(c) = list.get(i) {
            add_controller(ctx, c);
        }
    }
}

fn register_hotplug_handler(handler: &native::Handler, added: bool) {
    if let Err(err) = native::subscribe(added, handler) {
        let label = if added { "add" } else { "remove" };
        deadlib_log::warn!(
            "WGI {label} handler registration failed ({err}); controller hotplug events disabled"
        );
    }
}

pub fn run(
    emit_pad: impl FnMut(PadEvent) + Send + 'static,
    emit_sys: impl FnMut(GpSystemEvent) + Send + 'static,
    host: BackendHost,
) {
    let _thread_policy = host.boost_input_thread();
    native::initialize();
    let (tx, rx) = mpsc::channel::<Msg>();
    // Keep the delegates alive even if either subscription fails.
    let [added, removed] = native::Handler::pair(tx);
    register_hotplug_handler(&added, true);
    register_hotplug_handler(&removed, false);

    // WGI can surface already-connected controllers slightly after startup due to WinRT's
    // async device discovery. Treat very-early adds/removes as "initial" to avoid hotplug
    // overlays for devices that were plugged in before launch.
    const STARTUP_GRACE: Duration = Duration::from_millis(3000);
    const POLL_INTERVAL: Duration = Duration::from_millis(1);
    let mut ctx = Ctx {
        host,
        emit_pad: Box::new(emit_pad),
        emit_sys: Box::new(emit_sys),
        devs: Vec::new(),
        idx_by_uuid: HashMap::new(),
        id_by_uuid: HashMap::new(),
        startup_grace_until: Instant::now() + STARTUP_GRACE,
    };

    enumerate_existing(&mut ctx);
    (ctx.emit_sys)(GpSystemEvent::StartupComplete);
    let mut next_poll = Instant::now();

    loop {
        if ctx.devs.is_empty() {
            let Ok(msg) = rx.recv() else {
                continue;
            };
            handle_msg(&mut ctx, msg);
            drain_msgs(&rx, &mut ctx);
            next_poll = Instant::now();
            continue;
        }

        let now = Instant::now();
        if now < next_poll {
            match rx.recv_timeout(next_poll.saturating_duration_since(now)) {
                Ok(msg) => {
                    handle_msg(&mut ctx, msg);
                    drain_msgs(&rx, &mut ctx);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => continue,
            }
        }

        drain_msgs(&rx, &mut ctx);
        if ctx.devs.is_empty() {
            next_poll = Instant::now();
            continue;
        }

        let host = ctx.host;
        let emit_pad = &mut ctx.emit_pad;
        for dev in &mut ctx.devs {
            let id = dev.id;
            let uuid = dev.uuid;
            match &mut dev.kind {
                Kind::Gamepad(st) => {
                    pump_gamepad(emit_pad, id, uuid, st, host);
                }
                Kind::Raw(st) => {
                    pump_raw(emit_pad, id, uuid, &dev.controller, st, host);
                }
            }
        }
        // Reset the cadence from "now" instead of trying to catch up with a burst
        // of immediate polls after a slow iteration or hotplug burst.
        let now = Instant::now();
        next_poll = now.checked_add(POLL_INTERVAL).unwrap_or(now);
    }
}

#[cfg(test)]
mod reading_clock_tests {
    use super::*;

    fn test_host() -> BackendHost {
        fn pad_idx(_: PadOrderBackend, _: [u8; 16]) -> u32 {
            0
        }
        fn smx_owns(_: Option<u16>, _: Option<u16>) -> bool {
            false
        }
        fn now() -> u64 {
            0
        }
        fn qpc(t: u64) -> Option<u64> {
            Some(t.saturating_mul(100))
        } // 10 MHz QPC
        fn boost() -> super::super::InputThreadPolicy {
            super::super::InputThreadPolicy::none()
        }
        BackendHost::new(pad_idx, smx_owns, now, qpc, boost)
    }

    /// Verifies that `ReadingClock` correctly identifies a device whose hardware
    /// timestamps are reported in microseconds, even when the backend polls far
    /// faster than the device emits new reports.
    ///
    /// The device only advances its timestamp when it produces a new report, but
    /// the backend polls every 1 ms and re-reads the same (frozen) timestamp in
    /// between. This test feeds a microsecond-timestamp stream with those repeated
    /// stale polls interleaved and asserts that the clock locks onto Microseconds
    /// and maps every press to within a sub-millisecond window of poll time, with
    /// no early or late tail.
    #[test]
    fn locks_microseconds_through_stale_polls() {
        let host = test_host();
        let mut clock = ReadingClock::default();

        const OFFSET_NS: u64 = 1_200_000; // device epoch ~1.2 ms behind host QPC
        const POLL_NS: u64 = 1_000_000; // 1 ms poll loop
        let host_ns = |d_us: u64| d_us * 1000 + OFFSET_NS;

        // 40 taps (press + release 25 ms later) spaced 125 ms apart -> ~100 ms
        // idle gaps between reports.
        let mut edges: Vec<(u64, bool)> = Vec::new();
        let base_us = 50_000_000u64;
        for k in 0..40u64 {
            let press_us = base_us + k * 125_000;
            edges.push((press_us, true));
            edges.push((press_us + 25_000, false));
        }

        let mut last_raw_us = 0u64;
        let mut prev_host = 0u64;
        let mut press_off_ms: Vec<f64> = Vec::new();
        let mut kinds_after_warmup: Vec<ReadingClockKind> = Vec::new();

        for (idx, (d_us, pressed)) in edges.iter().copied().enumerate() {
            let edge_host = host_ns(d_us);
            // Stale no-edge polls at 1 ms cadence carrying the frozen reading.
            if last_raw_us != 0 {
                let mut p = prev_host + POLL_NS;
                while p < edge_host {
                    let _ = clock.sample_time(last_raw_us, Instant::now(), p, host);
                    p += POLL_NS;
                }
            }
            // The genuine new report.
            let (_inst, mapped) = clock.sample_time(d_us, Instant::now(), edge_host, host);
            if idx >= 4 {
                kinds_after_warmup.push(clock.kind);
                if pressed {
                    press_off_ms.push((edge_host as i64 - mapped as i64) as f64 / 1_000_000.0);
                }
            }
            last_raw_us = d_us;
            prev_host = edge_host;
        }

        // The unit must converge to (and stay) Microseconds.
        assert!(
            kinds_after_warmup
                .iter()
                .all(|k| *k == ReadingClockKind::Microseconds),
            "clock did not lock Microseconds: {kinds_after_warmup:?}"
        );

        // Every press must map within a sub-millisecond window of poll time:
        // no early tail (the bug produced tens of ms early) and no late tail.
        let max_early = press_off_ms.iter().copied().fold(f64::MIN, f64::max);
        let max_late = press_off_ms
            .iter()
            .copied()
            .fold(f64::MIN, |a, b| a.max(-b));
        assert!(
            max_early < 3.0 && max_late < 3.0,
            "press offset out of band: max_early={max_early:.3}ms max_late={max_late:.3}ms all={press_off_ms:?}"
        );
    }

    #[test]
    fn invalid_clock_pairs_preserve_calibration() {
        let host = test_host();
        for (last_raw, raw, last_poll_host_nanos, poll_host_nanos) in [
            (0, 1, 1, 2),
            (1, 1, 1, 2),
            (2, 1, 1, 2),
            (1, 2, 0, 1),
            (1, 2, 1, 1),
            (1, 2, 2, 1),
        ] {
            let mut clock = ReadingClock {
                kind: ReadingClockKind::Microseconds,
                challenger: ReadingClockKind::QpcTicks,
                challenger_readings: 2,
                offset_ns: Some(123),
                last_raw,
                last_poll_host_nanos,
                ..ReadingClock::default()
            };
            clock.update_kind(raw, poll_host_nanos, host);
            assert_eq!(clock.kind, ReadingClockKind::Microseconds);
            assert_eq!(clock.offset_ns, Some(123));
            assert_eq!(clock.challenger_readings, 0);
        }
    }

    #[test]
    fn readings_map_with_the_smallest_poll_delay() {
        const POLL_NS: u64 = 1_000_000;
        let host = test_host();
        let host_ns = |reading_us: u64| reading_us * 1000 + 1_200_000;
        let base_us = 50_000_000_u64;
        let mut clock = ReadingClock::default();
        clock.seed(base_us, host_ns(base_us));
        let start = Instant::now();
        let mut smallest_delay = u64::MAX;
        let mut previous_mapped = host_ns(base_us);
        for k in 1..=60_u64 {
            // Readings 7.37 ms apart cover every phase of a 1 ms poll. Occasional
            // stalls must not shift the calibrated event times toward poll time.
            let reading_us = base_us + k * 7_370;
            let event_ns = host_ns(reading_us);
            let mut poll_ns = event_ns.next_multiple_of(POLL_NS);
            if k % 9 == 0 {
                poll_ns += 5 * POLL_NS;
            }
            smallest_delay = smallest_delay.min(poll_ns - event_ns);
            let polled_at = start + Duration::from_nanos(poll_ns - host_ns(base_us));
            let (timestamp, mapped) = clock.sample_time(reading_us, polled_at, poll_ns, host);
            assert_eq!(clock.kind, ReadingClockKind::Microseconds, "reading {k}");
            assert_eq!(mapped, event_ns + smallest_delay, "reading {k}");
            assert_eq!(timestamp, start + Duration::from_nanos(mapped - host_ns(base_us)));
            assert!(mapped > previous_mapped && mapped <= poll_ns);
            previous_mapped = mapped;
        }
        assert_eq!(smallest_delay, 0);
    }

    #[test]
    fn unit_changes_only_when_three_new_readings_agree() {
        use ReadingClockKind::{Microseconds, QpcTicks};
        let host = test_host();
        let host_ns = |reading_us: u64| reading_us * 1000 + 1_200_000;
        let base_us = 50_000_000_u64;
        let mut clock = ReadingClock::default();
        // A late first poll makes the first interval fit 100 ns units best.
        clock.seed(base_us, host_ns(base_us) + 5_000_000);
        let mut kinds = Vec::new();
        for k in 1..=5_u64 {
            let reading_us = base_us + k * 7_370;
            let _ = clock.sample_host_nanos(reading_us, host_ns(reading_us), host);
            kinds.push(clock.kind);
        }
        assert_eq!(kinds, [QpcTicks, QpcTicks, QpcTicks, Microseconds, Microseconds]);
    }

    #[test]
    fn offset_relearns_when_readings_keep_arriving_late() {
        const POLL_DELAY_NS: u64 = 300_000;
        const STEP_NS: u64 = 30_000_000;
        let host = test_host();
        let base_us = 50_000_000_u64;
        let base_host_ns = base_us * 1000 + 1_200_000;
        let mut clock = ReadingClock::default();
        clock.seed(base_us, base_host_ns);
        for k in 1..=40_u64 {
            // From the 20th reading on, the reading clock is 30 ms behind.
            let step_ns = if k >= 20 { STEP_NS } else { 0 };
            let event_ns = base_host_ns + k * 10_000_000 + step_ns;
            let mapped =
                clock.sample_host_nanos(base_us + k * 10_000, event_ns + POLL_DELAY_NS, host);
            // Seven late readings retain the old mapping; the eighth relearns.
            let early_ns = if (20..27).contains(&k) { STEP_NS } else { 0 };
            assert_eq!(mapped, event_ns + POLL_DELAY_NS - early_ns, "reading {k}");
        }
    }

    #[test]
    fn zero_offset_survives_frozen_readings_and_stale_fallback() {
        let host = test_host();
        let base_us = 50_000_000_u64;
        let mut clock = ReadingClock::default();
        clock.seed(base_us, base_us * 1000);
        let raw = base_us + 10_000;
        let event_ns = raw * 1000;
        assert_eq!(clock.sample_host_nanos(raw, event_ns, host), event_ns);
        assert_eq!(clock.kind, ReadingClockKind::Microseconds);
        assert_eq!(clock.offset_ns, Some(0));

        for delay_ns in [1_000_000, 30_000_000, WGI_TIMESTAMP_STALE_TOLERANCE_NS] {
            assert_eq!(clock.sample_host_nanos(raw, event_ns + delay_ns, host), event_ns);
            assert_eq!(clock.offset_ns, Some(0));
            assert_eq!(clock.late_readings, 0);
        }
        let stale_poll = event_ns + WGI_TIMESTAMP_STALE_TOLERANCE_NS + 1;
        assert_eq!(clock.sample_host_nanos(raw, stale_poll, host), stale_poll);
        assert_eq!(clock.offset_ns, Some(0));
        let next_raw = raw + 300_000;
        assert_eq!(clock.sample_host_nanos(next_raw, next_raw * 1000 + 500_000, host), next_raw * 1000);
        assert_eq!(clock.offset_ns, Some(0));
    }

    #[test]
    fn unit_switch_evidence_ignores_repeats_and_restarts_after_a_normal_interval() {
        use ReadingClockKind::{Microseconds, QpcTicks};
        let host = test_host();
        let mut raw = 50_000_000_u64;
        let mut poll_ns = raw * 100 + 1_200_000;
        let mut clock = ReadingClock {
            kind: QpcTicks,
            offset_ns: Some(1_200_000),
            last_raw: raw,
            last_poll_host_nanos: poll_ns,
            ..ReadingClock::default()
        };
        // Two intervals favor microseconds, then one fits the selected QPC unit.
        // Only three new agreeing intervals after that interruption can switch.
        for (delta_ns, expected_kind, expected_count) in [
            (10_000_000, QpcTicks, 1),
            (10_000_000, QpcTicks, 2),
            (1_000_000, QpcTicks, 0),
            (10_000_000, QpcTicks, 1),
            (10_000_000, QpcTicks, 2),
            (10_000_000, Microseconds, 0),
        ] {
            raw += 10_000;
            poll_ns += delta_ns;
            clock.sample_host_nanos(raw, poll_ns, host);
            assert_eq!(clock.kind, expected_kind);
            assert_eq!(clock.challenger_readings, expected_count);
            let offset = clock.offset_ns;
            let late_readings = clock.late_readings;
            for delay in [100_000, 500_000] {
                clock.sample_host_nanos(raw, poll_ns + delay, host);
                assert_eq!(clock.kind, expected_kind);
                assert_eq!(clock.challenger_readings, expected_count);
                assert_eq!(clock.offset_ns, offset);
                assert_eq!(clock.late_readings, late_readings);
            }
        }
    }

    #[test]
    fn offset_relearning_requires_consecutive_fresh_readings() {
        const OFFSET_NS: u64 = 1_200_000;
        const LATE_NS: u64 = 6_000_000;
        let host = test_host();
        for missing_reading in [false, true] {
            let mut raw = 50_000_000_u64;
            let mut clock = ReadingClock {
                kind: ReadingClockKind::Microseconds,
                offset_ns: Some(OFFSET_NS as i64),
                last_raw: raw,
                last_poll_host_nanos: raw * 1000 + OFFSET_NS,
                ..ReadingClock::default()
            };
            for _ in 0..7 {
                raw += 20_000;
                let event_ns = raw * 1000 + OFFSET_NS;
                assert_eq!(clock.sample_host_nanos(raw, event_ns + LATE_NS, host), event_ns);
                let late_readings = clock.late_readings;
                for delay in [1_000_000, 2_000_000] {
                    clock.sample_host_nanos(raw, event_ns + LATE_NS + delay, host);
                    assert_eq!(clock.late_readings, late_readings);
                }
            }
            raw += 20_000;
            let poll_ns = raw * 1000 + OFFSET_NS;
            clock.sample_host_nanos(if missing_reading { 0 } else { raw }, poll_ns, host);
            assert_eq!(clock.offset_ns, Some(OFFSET_NS as i64));
            assert_eq!(clock.late_readings, 0);
            for count in 1..=8 {
                raw += 20_000;
                let event_ns = raw * 1000 + OFFSET_NS;
                let mapped = clock.sample_host_nanos(raw, event_ns + LATE_NS, host);
                let relearned = if count == 8 { LATE_NS } else { 0 };
                assert_eq!(mapped, event_ns + relearned);
                assert_eq!(clock.offset_ns, Some((OFFSET_NS + relearned) as i64));
            }
        }
    }

    #[test]
    fn missing_samples_clear_evidence_and_preserve_calibration() {
        let host = test_host();
        for (raw, poll_ns) in [(0, 50_000_000_000), (50_000_000, 0)] {
            let mut clock = ReadingClock {
                kind: ReadingClockKind::Microseconds,
                offset_ns: Some(1_200_000),
                challenger: ReadingClockKind::QpcTicks,
                challenger_readings: 2,
                late_readings: 7,
                late_offset_ns: 31_200_000,
                ..ReadingClock::default()
            };
            let polled_at = Instant::now();
            assert_eq!(clock.sample_time(raw, polled_at, poll_ns, host), (polled_at, poll_ns));
            assert_eq!(clock.kind, ReadingClockKind::Microseconds);
            assert_eq!(clock.offset_ns, Some(1_200_000));
            assert_eq!(clock.challenger_readings, 0);
            assert_eq!(clock.late_readings, 0);
        }
    }

    #[test]
    fn idle_clock_gating_preserves_next_edge_mapping() {
        let host = test_host();
        let base_raw_us = 50_000_000_u64;
        let base_host_ns = base_raw_us * 1000 + 1_200_000;
        let mut eager = ReadingClock::default();
        let mut gated = ReadingClock::default();
        eager.seed(base_raw_us, base_host_ns);
        gated.seed(base_raw_us, base_host_ns);

        for poll in 1..=250_u64 {
            let raw_us = base_raw_us + (poll / 8) * 8_000;
            let poll_host_ns = base_host_ns + poll * 1_000_000;
            let _ = eager.sample_time(raw_us, Instant::now(), poll_host_ns, host);
            if raw_us != gated.last_raw {
                gated.sample_host_nanos(raw_us, poll_host_ns, host);
            }
        }

        let edge_raw_us = base_raw_us + 251_000;
        let edge_host_ns = base_host_ns + 251_000_000;
        let sample = Instant::now();
        let eager_edge = eager.sample_time(edge_raw_us, sample, edge_host_ns, host);
        let gated_edge = gated.sample_time(edge_raw_us, sample, edge_host_ns, host);

        assert_eq!(gated.kind, eager.kind);
        assert_eq!(gated.offset_ns, eager.offset_ns);
        assert_eq!(gated.last_raw, eager.last_raw);
        assert_eq!(gated.last_poll_host_nanos, eager.last_poll_host_nanos);
        assert_eq!(gated_edge, eager_edge);
    }

    #[test]
    fn controller_scaling_preserves_bounds_and_truncation() {
        for (input, axis, trigger) in [
            (f64::NAN, 0, 0),
            (f64::NEG_INFINITY, 0, 0),
            (f64::INFINITY, 0, 0),
            (-f64::MAX, -32767, 0),
            (-1.1, -32767, 0),
            (-1.0, -32767, 0),
            ((-1.0_f64).next_up(), -32766, 0),
            (-0.5, -16383, 0),
            (-0.00004, -1, 0),
            (-0.00002, 0, 0),
            (-f64::MIN_POSITIVE, 0, 0),
            (-0.0, 0, 0),
            (0.0, 0, 0),
            (f64::MIN_POSITIVE, 0, 0),
            (0.00002, 0, 0),
            (0.00004, 1, 1),
            (0.5, 16383, 16383),
            (1.0_f64.next_down(), 32766, 32766),
            (1.0, 32767, 32767),
            (1.1, 32767, 32767),
            (f64::MAX, 32767, 32767),
        ] {
            assert_eq!(scale_axis(input), axis, "axis input {input}");
            assert_eq!(scale_trigger(input), trigger, "trigger input {input}");
        }
    }

    #[test]
    fn reading_change_gate_covers_every_emitted_state_class() {
        let axes = [0; 6];
        let dirs = [false; 4];
        assert!(!gamepad_reading_changed(0, 0, axes, axes));
        assert!(gamepad_reading_changed(0, button::A, axes, axes));
        assert!(gamepad_reading_changed(0, 0, axes, [0, 0, 1, 0, 0, 0]));
        assert!(gamepad_reading_changed(0, button::DPAD_UP, axes, axes));

        assert!(!raw_reading_changed(
            &[false, true],
            &[false, true],
            &[0, 0],
            &[0.0, 0.0],
            dirs,
            dirs,
        ));
        assert!(raw_reading_changed(
            &[false, true],
            &[true, true],
            &[0, 0],
            &[0.0, 0.0],
            dirs,
            dirs,
        ));
        assert!(raw_reading_changed(
            &[false, true],
            &[false, true],
            &[0, 0],
            &[0.5, 0.0],
            dirs,
            dirs,
        ));
        assert!(raw_reading_changed(
            &[false, true],
            &[false, true],
            &[0, 0],
            &[0.0, 0.0],
            dirs,
            [false, true, false, false],
        ));
    }

    #[test]
    fn changed_button_gate_preserves_order_and_edges() {
        let cases = [
            (0, 0),
            (0, button::A),
            (button::A, 0),
            (button::A | button::MENU, button::B | button::VIEW),
            (0, button::DPAD_UP),
        ];

        for (previous, current) in cases {
            let mut old = Vec::new();
            for (mask, code) in BTN_MAP {
                let now_pressed = pressed(current, mask);
                if now_pressed != pressed(previous, mask) {
                    old.push((code, now_pressed));
                }
            }
            let mut new = Vec::new();
            gamepad_button_edges(previous, current, |code, pressed| {
                new.push((code, pressed));
            });
            assert_eq!(new, old);
        }
    }
}
