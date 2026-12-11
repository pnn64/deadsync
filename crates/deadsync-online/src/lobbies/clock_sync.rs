//! Server clock estimate and synced stage start. All times are microseconds;
//! local times are in the `deadlib_os::host_time` domain.

use super::LobbySyncStart;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

const CONNECT_BURST: u32 = 10;
const REFRESH_BURST: u32 = 3;
const PROBE_SPACING_US: i64 = 20_000;
const BURST_INTERVAL_US: i64 = 10_000_000;
const PROBE_TIMEOUT_US: i64 = 3_000_000;
const UNSUPPORTED_AFTER_PROBES: u32 = 3;
const SAMPLE_WINDOW_US: i64 = 60_000_000;
const MIN_GOOD_SAMPLES: usize = 5;
const MAX_START_AGE_US: i64 = 10_000_000;
/// Bounds how long a bad server value can hold the music back.
const MAX_START_AHEAD_US: i64 = 60_000_000;

static ESTIMATE: Mutex<Option<ClockEstimate>> = Mutex::new(None);
static GAMEPLAY_WAITING: AtomicBool = AtomicBool::new(false);
static LAST_USED_START: Mutex<Option<LobbySyncStart>> = Mutex::new(None);

#[must_use]
pub fn host_time_us() -> i64 {
    (deadlib_os::host_time::now_nanos() / 1000) as i64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockEstimate {
    /// Server time minus local time.
    pub offset_us: i64,
    pub rtt_us: i64,
    pub samples: usize,
}

pub fn clock_estimate() -> Option<ClockEstimate> {
    *ESTIMATE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn publish_clock_estimate(estimate: Option<ClockEstimate>) {
    *ESTIMATE.lock().unwrap_or_else(PoisonError::into_inner) = estimate;
}

/// Makes the socket worker poll quickly so the start message is not delayed.
pub fn set_gameplay_waiting(waiting: bool) {
    GAMEPLAY_WAITING.store(waiting, Ordering::Relaxed);
}

pub(super) fn gameplay_waiting() -> bool {
    GAMEPLAY_WAITING.load(Ordering::Relaxed)
}

/// Clears the fast-poll flag when a socket worker ends, however it ends.
pub(super) struct WaitingReset;

impl Drop for WaitingReset {
    fn drop(&mut self) {
        set_gameplay_waiting(false);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockSyncReply {
    pub seq: u32,
    pub t0: i64,
    pub t1: i64,
    pub t2: i64,
}

/// NTP-style estimate. It assumes the network delay is the same in both
/// directions: a one-way delay of D shifts the offset by D / 2.
#[derive(Debug, Default)]
pub(super) struct ClockEstimator {
    /// `(received_at, offset, rtt)`
    samples: VecDeque<(i64, i64, i64)>,
}

impl ClockEstimator {
    pub(super) fn add(&mut self, reply: &ClockSyncReply, t3: i64) {
        let offset = ((reply.t1 - reply.t0) + (reply.t2 - t3)) / 2;
        let rtt = ((t3 - reply.t0) - (reply.t2 - reply.t1)).max(0);
        self.samples.push_back((t3, offset, rtt));
        while self
            .samples
            .front()
            .is_some_and(|sample| t3 - sample.0 > SAMPLE_WINDOW_US)
        {
            self.samples.pop_front();
        }
    }

    pub(super) fn estimate(&self) -> Option<ClockEstimate> {
        let min_rtt = self.samples.iter().map(|sample| sample.2).min()?;
        let max_rtt = min_rtt + min_rtt / 2 + 1000;
        let mut offsets: Vec<i64> = self
            .samples
            .iter()
            .filter(|sample| sample.2 <= max_rtt)
            .map(|sample| sample.1)
            .collect();
        if offsets.len() < MIN_GOOD_SAMPLES {
            return None;
        }
        offsets.sort_unstable();
        let mid = offsets.len() / 2;
        let offset_us = if offsets.len().is_multiple_of(2) {
            (offsets[mid - 1] + offsets[mid]) / 2
        } else {
            offsets[mid]
        };
        Some(ClockEstimate {
            offset_us,
            rtt_us: min_rtt,
            samples: offsets.len(),
        })
    }
}

/// Decides when to probe the server clock on one connection.
#[derive(Debug)]
pub(super) struct ClockProber {
    estimator: ClockEstimator,
    seq: u32,
    /// Send time of the unanswered probe.
    outstanding: Option<i64>,
    burst_left: u32,
    next_at: i64,
    unanswered: u32,
    replied: bool,
    unsupported: bool,
}

impl ClockProber {
    pub(super) fn new(now: i64) -> Self {
        Self {
            estimator: ClockEstimator::default(),
            seq: 0,
            outstanding: None,
            burst_left: CONNECT_BURST,
            next_at: now,
            unanswered: 0,
            replied: false,
            unsupported: false,
        }
    }

    pub(super) const fn awaiting_reply(&self) -> bool {
        self.outstanding.is_some()
    }

    pub(super) fn estimate(&self) -> Option<ClockEstimate> {
        self.estimator.estimate()
    }

    /// The text of the next probe, if one is due.
    pub(super) fn poll(&mut self, now: i64) -> Option<String> {
        if let Some(sent_at) = self.outstanding {
            if now - sent_at < PROBE_TIMEOUT_US {
                return None;
            }
            self.outstanding = None;
            self.unanswered += 1;
            self.unsupported = !self.replied && self.unanswered >= UNSUPPORTED_AFTER_PROBES;
            self.finish_probe(now);
        }
        if self.unsupported || now < self.next_at {
            return None;
        }
        if self.burst_left == 0 {
            self.burst_left = REFRESH_BURST;
        }
        self.seq = self.seq.wrapping_add(1);
        self.outstanding = Some(now);
        let estimate = self.estimate();
        Some(super::outbound_wire::clock_sync_text(
            self.seq,
            now,
            estimate.is_some(),
            estimate.map_or(0, |estimate| estimate.rtt_us),
        ))
    }

    /// Returns true when this reply completes a burst.
    pub(super) fn on_reply(&mut self, reply: &ClockSyncReply, t3: i64) -> bool {
        if self.outstanding.is_none() || reply.seq != self.seq {
            return false;
        }
        self.outstanding = None;
        self.replied = true;
        self.estimator.add(reply, t3);
        self.finish_probe(t3);
        self.burst_left == 0
    }

    fn finish_probe(&mut self, now: i64) {
        self.burst_left = self.burst_left.saturating_sub(1);
        self.next_at = now
            + if self.burst_left > 0 {
                PROBE_SPACING_US
            } else {
                BURST_INTERVAL_US
            };
    }
}

/// A stage start scheduled against the server clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncedStart {
    pub id: u64,
    pub song_zero_server_us: i64,
    /// Local time at which the music stream, including its lead-in, starts.
    pub target_local_us: i64,
    pub global_offset_us: i64,
    pub preroll_us: i64,
    pub clock_offset_us: i64,
}

impl SyncedStart {
    /// The server time at which song position 0 is heard, given the local
    /// device time at which it is played. Comparable between machines.
    #[must_use]
    pub const fn heard_server_us(&self, device_zero_local_us: i64, clock_offset_us: i64) -> i64 {
        device_zero_local_us + clock_offset_us - self.global_offset_us
    }
}

#[must_use]
pub fn plan_synced_start(
    start: LobbySyncStart,
    estimate: ClockEstimate,
    now_us: i64,
    global_offset_seconds: f32,
    preroll_us: i64,
) -> Option<SyncedStart> {
    let song_zero_local = start.song_zero_at_us.saturating_sub(estimate.offset_us);
    let ahead_us = song_zero_local.saturating_sub(now_us);
    if !(-MAX_START_AGE_US..=MAX_START_AHEAD_US).contains(&ahead_us) {
        return None;
    }
    let global_offset_us = (f64::from(global_offset_seconds) * 1e6).round() as i64;
    Some(SyncedStart {
        id: start.id,
        song_zero_server_us: start.song_zero_at_us,
        target_local_us: song_zero_local + global_offset_us - preroll_us,
        global_offset_us,
        preroll_us,
        clock_offset_us: estimate.offset_us,
    })
}

/// Plans a start from `start` unless it was already used by an earlier stage.
pub fn take_synced_start(
    start: LobbySyncStart,
    global_offset_seconds: f32,
    preroll_us: i64,
) -> Option<SyncedStart> {
    let mut last = LAST_USED_START
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if *last == Some(start) {
        return None;
    }
    let plan = plan_synced_start(
        start,
        clock_estimate()?,
        host_time_us(),
        global_offset_seconds,
        preroll_us,
    )?;
    *last = Some(start);
    Some(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reply from a server 1000s ahead, with the given one-way delays.
    fn reply(seq: u32, t0: i64, up: i64, down: i64) -> (ClockSyncReply, i64) {
        let t1 = t0 + up + 1_000_000_000;
        let reply = ClockSyncReply {
            seq,
            t0,
            t1,
            t2: t1 + 10,
        };
        (reply, t0 + up + 10 + down)
    }

    #[test]
    fn waiting_reset_clears_the_fast_poll_flag() {
        set_gameplay_waiting(true);
        drop(WaitingReset);
        assert!(!gameplay_waiting());
    }

    #[test]
    fn estimate_needs_good_samples_and_ignores_slow_ones() {
        let mut estimator = ClockEstimator::default();
        for i in 0..4 {
            let (r, t3) = reply(i, i64::from(i) * 20_000, 500, 500);
            estimator.add(&r, t3);
        }
        let (r, t3) = reply(4, 100_000, 40_000, 500);
        estimator.add(&r, t3);
        assert_eq!(estimator.estimate(), None);
        let (r, t3) = reply(5, 200_000, 600, 600);
        estimator.add(&r, t3);
        let estimate = estimator.estimate().unwrap();
        assert_eq!(estimate.offset_us, 1_000_000_000);
        assert_eq!(estimate.rtt_us, 1000);
        assert_eq!(estimate.samples, 5);
    }

    #[test]
    fn prober_runs_a_burst_then_waits() {
        let mut prober = ClockProber::new(0);
        let mut now = 0;
        for i in 1..=CONNECT_BURST {
            assert!(prober.poll(now).is_some());
            let (r, t3) = reply(i, now, 500, 500);
            assert_eq!(prober.on_reply(&r, t3), i == CONNECT_BURST);
            now = t3 + PROBE_SPACING_US;
        }
        assert!(prober.poll(now).is_none());
        assert!(prober.poll(now + BURST_INTERVAL_US).is_some());
    }

    #[test]
    fn prober_gives_up_on_a_silent_server() {
        let mut prober = ClockProber::new(0);
        let sent = (0..100)
            .filter(|i| prober.poll(i * PROBE_TIMEOUT_US).is_some())
            .count();
        assert_eq!(sent, UNSUPPORTED_AFTER_PROBES as usize);
    }

    #[test]
    fn planned_start_applies_offsets_and_rejects_stale_or_distant() {
        let start = LobbySyncStart {
            id: 3,
            song_zero_at_us: 1_010_000_000,
        };
        let estimate = ClockEstimate {
            offset_us: 1_000_000_000,
            rtt_us: 1000,
            samples: 10,
        };
        let plan = plan_synced_start(start, estimate, 5_000_000, -0.02, 4_000_000).unwrap();
        assert_eq!(plan.target_local_us, 10_000_000 - 20_000 - 4_000_000);
        assert_eq!(
            plan.heard_server_us(plan.target_local_us + plan.preroll_us, estimate.offset_us),
            start.song_zero_at_us
        );
        assert_eq!(plan_synced_start(start, estimate, 20_000_001, 0.0, 0), None);
        let distant = LobbySyncStart {
            song_zero_at_us: start.song_zero_at_us + 60_000_000,
            ..start
        };
        assert_eq!(
            plan_synced_start(distant, estimate, 5_000_000, 0.0, 0),
            None
        );
    }
}
