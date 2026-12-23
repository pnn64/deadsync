//! Lookups through prepared steps against the direct event walk they replace.

use super::*;

/// The same map with every query on the direct walk.
fn direct(timing: &TimingData) -> TimingData {
    let mut direct = TimingData {
        tables: timing.tables.without_steps(),
        facts: TableFacts {
            resumable: false,
            ..timing.facts
        },
        ..timing.clone()
    };
    direct.speed_runtime = Arc::default();
    direct.apply_offsets();
    direct
}

fn info_bits(info: BeatInfo) -> (u32, u32, bool, bool) {
    (
        info.beat.to_bits(),
        info.bpm.to_bits(),
        info.is_in_freeze,
        info.is_in_delay,
    )
}

fn assert_same_lookups(timing: &TimingData, name: &str) {
    let walk = direct(timing);
    assert!(walk.tables.steps().is_empty());

    let mut events = vec![0.0, 1.0];
    events.extend(timing.tables.bpms().iter().map(|point| point.beat));
    for table in [
        timing.tables.stops(),
        timing.tables.delays(),
        timing.tables.warps(),
    ] {
        for segment in table {
            events.extend([segment.beat, segment.beat + segment.length]);
        }
    }
    let mut beats = vec![-1.0e9, -8.0, 1.0e5, 1.0e9];
    for beat in events {
        let row = 1.0 / ROWS_PER_BEAT as f32;
        beats.extend([-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0].map(|rows| beat + rows * row));
    }
    beats.sort_by(f32::total_cmp);

    let mut time_cursor = BeatTimeCache::new(timing);
    let mut walk_time_cursor = BeatTimeCache::new(&walk);
    let mut times = vec![i64::MIN, i64::MAX];
    for &beat in &beats {
        let time = walk.get_time_for_beat_ns(beat);
        assert_eq!(
            timing.get_time_for_beat_ns(beat),
            time,
            "{name}, beat {beat}"
        );
        assert_eq!(
            timing.get_time_for_beat_ns_cached(beat, &mut time_cursor),
            walk.get_time_for_beat_ns_cached(beat, &mut walk_time_cursor),
            "{name}, cached beat {beat}"
        );
        assert_eq!(
            timing.get_time_for_beat_exact(beat).to_bits(),
            walk.get_time_for_beat_exact(beat).to_bits(),
            "{name}, exact beat {beat}"
        );
        times.extend([-1, 0, 1, 40_000_000].map(|ns| time.saturating_add(ns)));
    }
    assert!(
        timing
            .get_times_for_beats_exact(beats.iter().copied())
            .map(f32::to_bits)
            .eq(walk
                .get_times_for_beats_exact(beats.iter().copied())
                .map(f32::to_bits)),
        "{name}, batch"
    );

    times.sort_unstable();
    let mut info_cursor = BeatInfoCache::new(timing);
    let mut walk_info_cursor = BeatInfoCache::new(&walk);
    let mut song_cursor = SongPositionCache::new(timing);
    let mut walk_song_cursor = SongPositionCache::new(&walk);
    // The second pass starts with a rewind and visits every other time.
    let passes = times.iter().chain(times.iter().step_by(2));
    for &time in passes {
        let seconds = timing_ns_to_seconds(time);
        assert_eq!(
            info_bits(timing.get_beat_info_from_time_ns(time)),
            info_bits(walk.get_beat_info_from_time_ns(time)),
            "{name}, time {time}"
        );
        assert_eq!(
            info_bits(timing.get_beat_info_from_time_ns_cached(time, &mut info_cursor)),
            info_bits(walk.get_beat_info_from_time_ns_cached(time, &mut walk_info_cursor)),
            "{name}, cached time {time}"
        );
        assert_eq!(
            info_bits(timing.get_song_position(seconds)),
            info_bits(walk.get_song_position(seconds)),
            "{name}, song time {seconds}"
        );
        assert_eq!(
            info_bits(timing.get_song_position_cached(seconds, &mut song_cursor)),
            info_bits(walk.get_song_position_cached(seconds, &mut walk_song_cursor)),
            "{name}, cached song time {seconds}"
        );
        let span = |timing: &TimingData, cursor| {
            timing
                .native_song_position_span(seconds, cursor)
                .map(|span| {
                    [
                        span.from_seconds,
                        span.end_elapsed,
                        span.offset,
                        span.start_time,
                        span.start_beat,
                        span.bps,
                    ]
                    .map(f32::to_bits)
                })
        };
        assert_eq!(
            span(timing, &song_cursor),
            span(&walk, &walk_song_cursor),
            "{name}, span at {seconds}"
        );
    }

    assert_eq!(timing.speed_runtime.len(), walk.speed_runtime.len());
    for (a, b) in timing.speed_runtime.iter().zip(walk.speed_runtime.iter()) {
        assert_eq!(
            (a.start_time_ns, a.end_time_ns, a.row),
            (b.start_time_ns, b.end_time_ns, b.row),
            "{name}, speeds"
        );
        assert_eq!(
            [a.start_time, a.end_time, a.prev_ratio].map(f32::to_bits),
            [b.start_time, b.end_time, b.prev_ratio].map(f32::to_bits),
            "{name}, speeds"
        );
    }
}

/// Small deterministic generator, so a failure names a map that can be rebuilt.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % limit
    }

    /// Mostly on 192nds, sometimes between rows, within a range that makes
    /// events share rows.
    fn beat(&mut self) -> f32 {
        let row = self.below(20 * ROWS_PER_BEAT as u64 / 4) as f32 * 4.0;
        let nudge = [0.0, 0.0, 0.0, 0.25, 0.5, -0.4][self.below(6) as usize];
        ((row + nudge) / ROWS_PER_BEAT as f32).max(0.0)
    }

    fn segments(&mut self) -> TimingSegments {
        let mut bpms = vec![(0.0, 60.0 + self.below(400) as f32 / 3.0)];
        bpms.extend(
            (0..self.below(6)).map(|_| (self.beat(), 20.0 + self.below(3000) as f32 / 7.0)),
        );
        TimingSegments {
            bpms,
            stops: (0..self.below(5))
                .map(|_| StopSegment {
                    beat: self.beat(),
                    duration: self.below(900) as f32 / 700.0,
                })
                .collect(),
            delays: (0..self.below(4))
                .map(|_| DelaySegment {
                    beat: self.beat(),
                    duration: self.below(900) as f32 / 900.0,
                })
                .collect(),
            warps: (0..self.below(4))
                .map(|_| WarpSegment {
                    beat: self.beat(),
                    length: self.below(12) as f32 / 4.0,
                })
                .collect(),
            speeds: (0..self.below(4))
                .map(|index| SpeedSegment {
                    beat: self.beat(),
                    ratio: 0.5 + index as f32,
                    delay: self.below(5) as f32 / 2.0,
                    unit: [SpeedUnit::Beats, SpeedUnit::Seconds][self.below(2) as usize],
                })
                .collect(),
            ..TimingSegments::default()
        }
    }
}

#[test]
fn steps_match_the_direct_walk() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut stepped, mut resumable) = (0, 0);
    for map in 0..80 {
        let segments = random.segments();
        let mut timing = TimingData::from_segments(-0.123, 0.009, &segments, &[]);
        stepped += usize::from(!timing.tables.steps().is_empty());
        resumable += usize::from(timing.facts.resumable);
        assert_same_lookups(&timing, &format!("map {map} {segments:?}"));
        timing.set_global_offset_seconds_with_rate(-0.031, 1.25);
        timing.shift_song_offset_seconds(0.017);
        timing.shift_group_offset_seconds(-0.009);
        assert_same_lookups(&timing, &format!("shifted map {map} {segments:?}"));
    }
    // Both the resumed cursors and the ones that walk directly are covered.
    assert!(stepped > 20 && resumable > 10 && stepped > resumable + 4);
}

#[test]
fn step_order_on_one_row_is_warp_end_bpm_delay_stop_warp() {
    let timing = TimingData::from_segments(
        0.0,
        0.0,
        &TimingSegments {
            bpms: vec![(0.0, 60.0), (4.0, 120.0)],
            stops: vec![StopSegment {
                beat: 4.0,
                duration: 0.5,
            }],
            delays: vec![DelaySegment {
                beat: 4.0,
                duration: 0.25,
            }],
            warps: vec![
                WarpSegment {
                    beat: 2.0,
                    length: 2.0,
                },
                WarpSegment {
                    beat: 4.0,
                    length: 1.0,
                },
            ],
            ..TimingSegments::default()
        },
        &[],
    );
    let steps = timing.tables.steps();
    let visited: Vec<_> = steps
        .iter()
        .map(|step| (step.key, step.bpm, step.pause, step.is_warping()))
        .collect();
    assert_eq!(
        visited,
        [
            (0, 60.0, 0.0, false),
            (0, 60.0, 0.0, false),
            (2 * 96 + 1, 60.0, 0.0, true),
            (2 * 192, 60.0, 0.0, false),
            (2 * 192, 120.0, 0.0, false),
            (2 * 192, 120.0, 0.25, false),
            (2 * 192 + 1, 120.0, 0.5, false),
            (2 * 192 + 1, 120.0, 0.0, true),
            (2 * 240, 120.0, 0.0, false),
            (i32::MAX, 120.0, 0.0, false),
        ]
    );
    assert_eq!(steps[6].leave_ns, 2_750_000_000);
    assert_eq!(steps[6].arrive_ns(), 2_250_000_000);
    assert!(steps[9].is_end() && !steps[8].is_end());
    assert_same_lookups(&timing, "one row");
}

#[test]
fn maps_that_steps_cannot_represent_keep_the_direct_walk() {
    let base = || TimingSegments {
        bpms: vec![(0.0, 120.0), (8.0, 180.0)],
        ..TimingSegments::default()
    };
    let bpm = |bpm: f32| TimingSegments {
        bpms: vec![(0.0, 120.0), (8.0, bpm)],
        ..TimingSegments::default()
    };
    let stop = |beat: f32, duration: f32| TimingSegments {
        stops: vec![StopSegment { beat, duration }],
        ..base()
    };
    let warp = |beat: f32, length: f32| TimingSegments {
        warps: vec![WarpSegment { beat, length }],
        ..base()
    };
    assert!(
        !TimingData::from_segments(0.0, 0.0, &base(), &[])
            .tables
            .steps()
            .is_empty()
    );
    for (name, segments) in [
        ("negative BPM", bpm(-120.0)),
        ("zero BPM", bpm(0.0)),
        ("tiny BPM", bpm(0.001)),
        ("infinite BPM", bpm(f32::INFINITY)),
        ("NaN BPM", bpm(f32::NAN)),
        ("negative stop", stop(4.0, -0.5)),
        ("endless stop", stop(4.0, f32::INFINITY)),
        ("NaN stop", stop(4.0, f32::NAN)),
        ("stop before the song", stop(-4.0, 0.5)),
        ("distant stop", stop(1.0e6, 0.5)),
        ("stop at NaN", stop(f32::NAN, 0.5)),
        (
            "stops past the end of the clock",
            TimingSegments {
                stops: (0..40)
                    .map(|beat| StopSegment {
                        beat: beat as f32,
                        duration: 3.0e8,
                    })
                    .collect(),
                ..base()
            },
        ),
        ("backward warp", warp(4.0, -2.0)),
        ("empty warp", warp(4.0, 0.0)),
        ("endless warp", warp(4.0, f32::INFINITY)),
    ] {
        let timing = TimingData::from_segments(0.0, 0.0, &segments, &[]);
        assert!(timing.tables.steps().is_empty(), "{name}");
        assert!(!timing.facts.resumable, "{name}");
        // The public queries still answer, on the original walk.
        let _ = timing.get_beat_info_from_time_ns(3_000_000_000);
        let _ = timing.get_time_for_beat_ns(6.0);
    }
}

#[test]
fn off_row_and_duplicate_bpm_changes_are_not_resumed() {
    for bpms in [
        // The change rounds to an earlier row than its beat.
        vec![(0.0, 120.0), (4.005, 180.0)],
        // Two changes on one row.
        vec![(0.0, 120.0), (4.0, 180.0), (4.0, 90.0)],
    ] {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: bpms.clone(),
                ..TimingSegments::default()
            },
            &[],
        );
        assert!(!timing.tables.steps().is_empty());
        assert!(!timing.facts.resumable, "{bpms:?}");
        assert_same_lookups(&timing, &format!("{bpms:?}"));
    }
}

#[test]
fn table_views_keep_every_field_apart() {
    let segments = TimingSegments {
        bpms: vec![(0.0, 120.0), (3.0, 90.0), (5.0, 60.0)],
        stops: vec![StopSegment {
            beat: 1.0,
            duration: 0.5,
        }],
        fakes: vec![FakeSegment {
            beat: 6.0,
            length: 2.0,
        }],
        scrolls: vec![ScrollSegment {
            beat: 2.0,
            ratio: 0.5,
        }],
        time_signatures: vec![TimeSignatureSegment {
            beat: 0.0,
            numerator: 7,
            denominator: 8,
        }],
        ..TimingSegments::default()
    };
    // An odd number of words leaves half a slot unused at the end.
    for rows in [&[][..], &[0.0, 0.5][..], &[0.0, 0.5, 1.0][..]] {
        let timing = TimingData::from_segments(0.0, 0.0, &segments, rows);
        let tables = &timing.tables;
        assert!(timing.bpm_segments().eq(segments.bpms.iter().copied()));
        assert_eq!(
            (
                tables.stops()[0].beat,
                tables.stops()[0].length,
                tables.stops()[0].row
            ),
            (1.0, 0.5, 48)
        );
        assert_eq!(
            (
                tables.fakes()[0].beat,
                tables.fakes()[0].length,
                tables.fakes()[0].row
            ),
            (6.0, 2.0, 288)
        );
        assert_eq!(
            (
                tables.scroll_prefix()[0].cum_displayed,
                tables.scroll_prefix()[0].ratio
            ),
            (2.0, 0.5)
        );
        let signature = &timing.time_signature_segments()[0];
        assert_eq!(
            (signature.beat, signature.numerator, signature.denominator),
            (0.0, 7, 8)
        );
        assert_eq!(tables.row_to_beat(), rows);
        assert!(tables.delays().is_empty() && tables.warps().is_empty());
        assert!(tables.speeds().is_empty());
    }
}

/// Regression fixtures in other crates hold this text.
#[test]
fn debug_text_describes_the_authored_map() {
    let mut timing = TimingData::from_segments(
        0.25,
        -0.5,
        &TimingSegments {
            bpms: vec![(0.0, 120.0), (3.0, 90.0)],
            stops: vec![StopSegment {
                beat: 1.0,
                duration: 0.5,
            }],
            delays: vec![DelaySegment {
                beat: 2.0,
                duration: 0.25,
            }],
            warps: vec![WarpSegment {
                beat: 4.0,
                length: 1.0,
            }],
            speeds: vec![SpeedSegment {
                beat: 0.0,
                ratio: 2.0,
                delay: 1.0,
                unit: SpeedUnit::Beats,
            }],
            scrolls: vec![ScrollSegment {
                beat: 2.0,
                ratio: 0.5,
            }],
            fakes: vec![FakeSegment {
                beat: 6.0,
                length: 2.0,
            }],
            time_signatures: vec![TimeSignatureSegment {
                beat: 0.0,
                numerator: 7,
                denominator: 8,
            }],
            ..TimingSegments::default()
        },
        &[0.0, 0.5, 1.0],
    );
    timing.set_global_offset_seconds(0.125);
    assert_eq!(
        format!("{timing:?}"),
        "TimingData { row_to_beat: [0.0, 0.5, 1.0], \
         bpms: [BpmPoint { beat: 0.0, bpm: 120.0 }, BpmPoint { beat: 3.0, bpm: 90.0 }], \
         stops: [StopSegment { beat: 1.0, duration: 0.5 }], \
         delays: [DelaySegment { beat: 2.0, duration: 0.25 }], \
         warps: [WarpSegment { beat: 4.0, length: 1.0 }], \
         speeds: [SpeedSegment { beat: 0.0, ratio: 2.0, delay: 1.0, unit: Beats }], \
         scrolls: [ScrollSegment { beat: 2.0, ratio: 0.5 }], \
         fakes: [FakeSegment { beat: 6.0, length: 2.0 }], \
         time_signatures: [TimeSignatureSegment { beat: 0.0, numerator: 7, denominator: 8 }], \
         speed_runtime: [SpeedRuntime { start_time_ns: 125000000, end_time_ns: 625000000, \
         start_time: 0.125, end_time: 0.625, prev_ratio: 1.0 }], \
         scroll_prefix: [ScrollPrefix { beat: 2.0, cum_displayed: 2.0, ratio: 0.5 }], \
         pause_rows_sorted: [false, false], scroll_prefix_sorted: true, \
         bpms_strictly_sorted: true, monotonic_row_times: false, global_offset_sec: 0.125, \
         global_offset_rate: 1.0, global_offset_ns: 125000000, beat0_offset_ns: -375000000, \
         native_song_offset_sec: -0.25, native_group_offset_sec: 0.0, max_bpm: 120.0 }"
    );
}
