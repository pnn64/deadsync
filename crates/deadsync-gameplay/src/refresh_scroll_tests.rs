use super::*;

const START: u64 = 10_000_000_000;
const GAP: u64 = 2_500_000;

fn refresh(now: u64, period: u64) -> NoteScrollRefresh {
    NoteScrollRefresh {
        sampled_ns: now,
        period_ns: period,
        vblank_ns: now - now % period,
    }
}

fn warmed(rate: f32, gap: u64, period: u64) -> Clock {
    let mut clock = Clock::default();
    for frame in 0..=WINDOW as u64 {
        let host = START + frame * gap;
        let raw = (frame * gap) as f64 * f64::from(rate);
        clock.sample = Some(refresh(host, period));
        let visual = clock.advance(host, raw as i64, rate);
        if frame < WINDOW as u64 {
            assert_eq!(visual, raw as i64);
        }
    }
    clock
}

#[test]
fn refresh_scroll_scales_wall_time_once_and_uses_measured_period() {
    for rate in [0.5, 1.0, 1.5, 2.0] {
        assert_eq!(
            warmed(rate, GAP, 4_000_000).applied,
            (665_000.0 * rate) as i64
        );
        // Same lead and cadence, now at exactly twice the display rate.
        assert_eq!(warmed(rate, GAP, 5_000_000).applied, 0);
    }
    assert_eq!(warmed(1.0, 5_000_000, 8_000_000).applied, 902_500);
    assert_eq!(warmed(1.0, 4_500_000, 4_000_000).applied, 0);
}

#[test]
fn refresh_scroll_falls_back_on_stale_or_invalid_timing_and_rewarms() {
    let now = START + 33 * GAP;
    let valid = refresh(now, 4_000_000);
    for invalid in [
        None,
        Some(NoteScrollRefresh {
            sampled_ns: now + 1,
            ..valid
        }),
        Some(NoteScrollRefresh {
            sampled_ns: now - 100_000_001,
            ..valid
        }),
        Some(NoteScrollRefresh {
            vblank_ns: 0,
            ..valid
        }),
        Some(NoteScrollRefresh {
            period_ns: 0,
            ..valid
        }),
        Some(NoteScrollRefresh {
            period_ns: 8_000_000,
            ..valid
        }),
    ] {
        let mut clock = warmed(1.0, GAP, 4_000_000);
        clock.sample = invalid;
        let raw = (33 * GAP) as i64;
        assert_eq!(clock.advance(now, raw, 1.0), raw);
        clock.sample = Some(valid);
        let next = raw + GAP as i64;
        assert_eq!(clock.advance(now + GAP, next, 1.0), next);
    }
}

#[test]
fn refresh_scroll_handles_small_audio_reversals_rate_changes_and_interruptions() {
    let mut clock = warmed(1.0, GAP, 4_000_000);
    let now = START + 32 * GAP;
    let raw = (32 * GAP) as i64;
    let visible = raw + clock.applied;
    assert_eq!(clock.advance(now + GAP, raw - 50_000, 1.0), visible);
    assert_eq!(clock.advance(now + 2 * GAP, raw, 1.0), visible);
    assert!(clock.advance(now + 3 * GAP, raw + 500_000, 1.0) >= visible);
    assert_eq!(
        clock.advance(now + 4 * GAP, raw + 1_000_000, 1.5),
        raw + 1_000_000
    );
    let mut clock = warmed(1.0, GAP, 4_000_000);
    assert_eq!(
        clock.advance(now + 100_000_000, raw + 100_000_000, 1.0),
        raw + 100_000_000
    );
}

#[test]
fn refresh_scroll_tracks_sustained_load_without_unbounded_drift() {
    let mut clock = warmed(1.0, 1_000_000, 4_000_000);
    let mut host = START + 32_000_000;
    let mut last = 32_000_000;
    for gap in [3_000_000, 1_000_000] {
        for _ in 0..300 {
            host += gap;
            let raw = (host - START) as i64;
            clock.sample = Some(refresh(host, 4_000_000));
            let visible = clock.advance(host, raw, 1.0);
            assert!(visible > last);
            assert!((visible - raw).abs() <= MAX_OFFSET_NS as i64);
            last = visible;
        }
        if gap == 3_000_000 {
            assert!(clock.applied >= 1_900_000);
        } else {
            assert!(clock.applied.abs() < 10_000);
        }
    }
}
