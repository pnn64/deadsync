use super::*;

const START: u64 = 10_000_000_000;
const GAP: u64 = 2_500_000;

fn refresh(now: u64, period: u64) -> NoteScrollRefresh {
    NoteScrollRefresh {
        sampled_ns: now,
        period_ns: period,
        vblank_ns: now - now % period,
        measured_latency_ns: None,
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

#[test]
fn measured_latency_requires_distinct_presentations_before_applying_phase() {
    let period = 4_167_292u64;
    let gap = 2_857_000u64;
    let mut clock = Clock::default();
    // Same vblank_ns repeated across 40 frames yields only 1 distinct latency sample.
    let static_vblank = START - 2_000_000;
    for frame in 0..40u64 {
        let host = START + frame * gap;
        clock.sample = Some(NoteScrollRefresh {
            sampled_ns: host,
            vblank_ns: static_vblank,
            period_ns: period,
            measured_latency_ns: Some(9_500_000),
        });
        assert_eq!(clock.advance(host, (frame * gap) as i64, 1.0), (frame * gap) as i64);
    }
    assert_eq!(clock.applied, 0);
}

#[test]
fn measured_latency_smooths_deep_compositor_pipeline_at_350_fps() {
    // Model a 240 Hz KWin-like pipeline with deadline 8.2 ms before scanout
    // and 350 FPS draws (dt = 2.86 ms). Shown images have true age in [8.2, 11.06] ms.
    let period = 4_167_000u64;
    let gap = 2_860_000u64;
    let deadline = 8_200_000u64;
    let mut clock = Clock::default();
    let mut shown_raw = Vec::new();
    let mut shown_visual = Vec::new();
    let mut last_presented: Option<(u64, u64)> = None;
    let mut pending_presented: Vec<(u64, u64)> = Vec::new();

    for frame in 0..240u64 {
        let host = START + frame * gap;
        let raw = (frame * gap) as i64;
        // Deliver causal feedback for any frame whose scanout completed <= host.
        while let Some(&(vblank, lat)) = pending_presented.first() {
            if vblank + 400_000 <= host {
                last_presented = Some((vblank, lat));
                pending_presented.remove(0);
            } else {
                break;
            }
        }
        clock.sample = last_presented.map(|(vblank, lat)| NoteScrollRefresh {
            sampled_ns: host,
            vblank_ns: vblank,
            period_ns: period,
            measured_latency_ns: Some(lat),
        });
        let visual = clock.advance(host, raw, 1.0);

        // Determine the earliest vblank >= host + deadline that this frame hits.
        let earliest = host + deadline;
        let k = earliest.div_ceil(period);
        let target_vblank = k * period;
        // Next frame replaces this one if it also makes the same vblank (Mailbox).
        let next_makes_same = (host + gap) + deadline <= target_vblank;
        if !next_makes_same {
            let lat = target_vblank - host;
            pending_presented.push((target_vblank, lat));
            if frame >= 60 {
                shown_raw.push((target_vblank, raw));
                shown_visual.push((target_vblank, visual));
            }
        }
    }

    let mean_err = |seq: &[(u64, i64)]| -> f64 {
        let sum: f64 = seq
            .windows(2)
            .map(|w| {
                let dv = (w[1].0 - w[0].0) as i64;
                let ds = w[1].1 - w[0].1;
                (ds - dv).unsigned_abs() as f64
            })
            .sum();
        sum / (seq.len() - 1) as f64
    };
    let raw_err = mean_err(&shown_raw);
    let vis_err = mean_err(&shown_visual);
    assert!(raw_err > 1_200_000.0, "expected strong beat error in raw stream: {raw_err}");
    assert!(
        vis_err < raw_err * 0.4,
        "measured RefreshAware should cut beat error sharply: raw={raw_err} vis={vis_err}"
    );
    // Visual stream must never step backward.
    for w in shown_visual.windows(2) {
        assert!(w[1].1 >= w[0].1, "backward visual step: {} -> {}", w[0].1, w[1].1);
    }
}

#[test]
fn measured_latency_span_gate_fades_out_during_compositor_latency_jump() {
    let period = 4_000_000u64;
    let gap = 2_800_000u64;
    let mut clock = Clock::default();
    let mut vblank = START;
    for frame in 0..50u64 {
        let host = START + frame * gap;
        if host >= vblank {
            vblank += period;
        }
        // Inject wild multi-refresh latency swings so lat_span >> mean + period.
        let latency = if frame % 2 == 0 { 6_000_000 } else { 14_000_000 };
        clock.sample = Some(NoteScrollRefresh {
            sampled_ns: host,
            vblank_ns: vblank - period,
            period_ns: period,
            measured_latency_ns: Some(latency),
        });
        let _ = clock.advance(host, (frame * gap) as i64, 1.0);
    }
    // Phase weight is gated to zero while measured latency spans multiple refreshes
    // or when the newest presentation sits near the +/-0.5*period branch cut.
    let phase = clock
        .history
        .phase(period as f64, 1_500_000.0, gap as f64, 10_000_000.0, Some(8_000_000.0));
    assert_eq!(phase, 0.0);
    let near_cut = clock
        .history
        .phase(period as f64, 1_500_000.0, gap as f64, 10_000_000.0, Some(2_000_000.0));
    assert_eq!(near_cut, 0.0);
}

#[test]
fn measured_latency_ignores_isolated_acquire_blips_and_recovers_fast_from_stalls() {
    let period = 4_167_000u64;
    let gap = 2_860_000u64;
    let mut clock = Clock::default();
    let mut host = START;
    let mut vblank = START;
    let mut push = |clock: &mut Clock, step: u64| {
        host += step;
        while vblank + period <= host {
            vblank += period;
        }
        clock.sample = Some(NoteScrollRefresh {
            sampled_ns: host,
            vblank_ns: vblank,
            period_ns: period,
            measured_latency_ns: Some(9_500_000),
        });
        clock.advance(host, (host - START) as i64, 1.0)
    };
    // Warm up with steady 350 FPS frames and distinct presentation samples.
    for _ in 0..40 {
        push(&mut clock, gap);
    }
    let steady = clock
        .history
        .phase(period as f64, 1_800_000.0, gap as f64, 9_500_000.0, Some(2_500_000.0));
    assert!(steady.abs() > 400_000.0, "expected active steady phase: {steady}");

    // An isolated 0.6 ms acquire blip (~0.144 * period) must NOT disable phase.
    push(&mut clock, gap + 600_000);
    let after_blip = clock
        .history
        .phase(period as f64, 1_800_000.0, gap as f64, 9_500_000.0, Some(2_500_000.0));
    assert!(
        (after_blip - steady).abs() < 1.0,
        "isolated 0.6 ms blip should not attenuate phase: steady={steady} after={after_blip}"
    );

    // A real 1.6 ms stall (~0.38 * period) fades phase out immediately, then
    // recovers once 4 steady frames pass (instead of a 32-frame hangover).
    push(&mut clock, gap + 1_600_000);
    let during_stall = clock
        .history
        .phase(period as f64, 1_800_000.0, gap as f64, 9_500_000.0, Some(2_500_000.0));
    assert_eq!(during_stall, 0.0);
    for _ in 0..MEASURED_STALL_WINDOW {
        push(&mut clock, gap);
    }
    let recovered = clock
        .history
        .phase(period as f64, 1_800_000.0, gap as f64, 9_500_000.0, Some(2_500_000.0));
    assert!(
        recovered.abs() > 400_000.0,
        "phase should recover after {MEASURED_STALL_WINDOW} steady frames: {recovered}"
    );

    // Sustained irregularity (6 large outliers inside 32 frames) still gates to 0.
    for _ in 0..6 {
        push(&mut clock, gap + 1_200_000);
        push(&mut clock, gap - 600_000);
    }
    for _ in 0..MEASURED_STALL_WINDOW {
        push(&mut clock, gap);
    }
    let sustained_irregular = clock
        .history
        .phase(period as f64, 1_800_000.0, gap as f64, 9_500_000.0, Some(2_500_000.0));
    assert_eq!(sustained_irregular, 0.0);
}
