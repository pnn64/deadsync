#[cfg(test)]
mod gameplay_stats_text_plan_tests {
    use super::super::*;

    #[test]
    fn prewarmed_text_preserves_labels_and_description_cycle() {
        let plan = GameplayStatsTextPlan::from_parts_with_derived(
            "Artist",
            [("Description", "Credit"), ("Same", "Same")],
            true,
            [peak_nps_text(14.25), peak_nps_text(18.5)],
            [blue_window_label(12), blue_window_label(10)],
            [12.0, 10.0],
        );

        assert_eq!(
            plan.step_info(2).as_ref(),
            tr("Gameplay", "SongInfoCourse").as_ref()
        );
        assert_eq!(
            plan.holds_mines_rolls(1).as_ref(),
            tr("Gameplay", "MinesLabel").as_ref()
        );
        assert_eq!(plan.judgment(0).as_ref(), JUDGMENT_LABELS[0].get().as_ref());
        assert_eq!(
            plan.time_total.as_ref(),
            tr("Gameplay", "TimeCourse").as_ref()
        );
        assert_eq!(plan.song_artist.as_ref(), "Artist");
        let shown = |player, elapsed| {
            let index = plan.description_index(player, elapsed);
            plan.description(player, index)
        };
        assert_eq!(shown(0, 0.0).as_ref(), "Description");
        assert_eq!(shown(0, 1.99).as_ref(), "Description");
        assert_eq!(shown(0, 2.0).as_ref(), "Credit");
        assert_eq!(shown(0, 4.0).as_ref(), "Description");
        assert_eq!(shown(0, -1.0).as_ref(), "Description");
        assert_eq!(shown(1, 2.0).as_ref(), "Same");
        assert_eq!(plan.step_info(usize::MAX).as_ref(), "");
        assert_eq!(plan.peak_nps(0).as_ref(), peak_nps_text(14.25).as_ref());
        assert_eq!(plan.blue_window(0).as_ref(), blue_window_label(12).as_ref());
        assert_eq!(plan.blue_window_ms(0), 12.0);
        let mut plan = plan;
        plan.sync_music_rate([10.0, 20.0], 1.5);
        assert_eq!(plan.peak_nps(0).as_ref(), peak_nps_text(15.0).as_ref());
        assert_eq!(plan.peak_nps(1).as_ref(), peak_nps_text(30.0).as_ref());
    }
}

#[cfg(test)]
mod density_life_clip_tests {
    use super::super::{
        DENSITY_LIFE_COMPACT_THRESHOLD, clip_density_life_points_impl, density_life_edge_feather,
    };
    use deadlib_present::line::{LinePointChange, ScrollingLineMesh, update_line_mesh_reusable};
    use std::sync::Arc;

    fn visible_points(points: &[[f32; 2]], offset: f32) -> &[[f32; 2]] {
        let start = points.partition_point(|point| point[0] < offset);
        &points[start..]
    }

    #[test]
    fn batched_compaction_preserves_the_interpolated_visible_history() {
        const VISIBLE_POINTS: usize = 961;
        let initial = (0..VISIBLE_POINTS)
            .map(|index| [index as f32, (index % 7) as f32])
            .collect::<Vec<_>>();
        let mut incremental = initial.clone();
        let mut batched = initial;
        batched.reserve_exact(DENSITY_LIFE_COMPACT_THRESHOLD);
        let capacity = batched.capacity();
        let mut incremental_moves = 0usize;
        let mut batched_moves = 0usize;

        for step in 1..=DENSITY_LIFE_COMPACT_THRESHOLD * 3 {
            let x = (VISIBLE_POINTS + step - 1) as f32;
            let point = [x, (step % 11) as f32];
            incremental.push(point);
            batched.push(point);
            let offset = step as f32 + 0.25;

            incremental_moves += clip_density_life_points_impl(&mut incremental, offset, 1);
            batched_moves +=
                clip_density_life_points_impl(&mut batched, offset, DENSITY_LIFE_COMPACT_THRESHOLD);

            assert_eq!(
                visible_points(&batched, offset),
                visible_points(&incremental, offset)
            );
            assert!(batched.len() < incremental.len() + DENSITY_LIFE_COMPACT_THRESHOLD);
            assert_eq!(batched.capacity(), capacity);
        }

        assert!(batched_moves * 20 < incremental_moves);
    }

    #[test]
    fn batched_compaction_clears_a_fully_expired_history() {
        let mut points = vec![[1.0, 0.25], [2.0, 0.75]];

        clip_density_life_points_impl(&mut points, 3.0, DENSITY_LIFE_COMPACT_THRESHOLD);

        assert!(points.is_empty());
    }

    #[test]
    fn edge_feather_tracks_half_a_physical_pixel() {
        let feather = density_life_edge_feather(1600, 900, 854.0, 480.0);

        assert!((feather - 0.266_75).abs() < 0.001);
        assert_eq!(density_life_edge_feather(854, 480, 854.0, 480.0), 0.5);
    }

    #[test]
    fn scrolling_life_mesh_matches_rebuilds_across_samples_compaction_and_rewinds() {
        let mut points: Vec<_> = (0..12)
            .map(|i| [i as f32 * 5.125, (i % 7) as f32])
            .collect();
        let mut line = ScrollingLineMesh::default();
        let mut reference = None;
        let mut previous_offset = 0.0;
        let mut previous_vertices = None;
        for frame in 0..48 {
            let offset = if frame == 47 {
                15.25
            } else {
                frame as f32 * 1.3
            };
            let mut change = LinePointChange::Unchanged;
            if frame % 5 == 0 {
                let [x, _] = *points.last().unwrap();
                points.push([x + 2.125, (frame % 11) as f32]);
                change = LinePointChange::Tail;
            } else if frame % 7 == 0 {
                points.last_mut().unwrap()[1] += 0.75;
                change = LinePointChange::Tail;
            }
            if (offset > previous_offset
                && clip_density_life_points_impl(&mut points, offset, 3) > 0)
                || offset < previous_offset
            {
                change = LinePointChange::Reset;
            }
            previous_offset = offset;

            line.update(&points, offset, 40.0, 2.0, 0.4, [1.0; 4], change);
            update_line_mesh_reusable(&mut reference, &points, offset, 40.0, 2.0, 0.4, [1.0; 4]);
            let mut actual = Vec::new();
            let mut interior = None;
            for section in line.mesh.sections() {
                let vertices = if let Some(range) = section.range {
                    interior = Some(Arc::clone(section.vertices));
                    &section.vertices[range]
                } else {
                    section.vertices.as_slice()
                };
                actual.extend(vertices.iter().copied().map(|mut vertex| {
                    vertex.pos[0] -= section.offset;
                    vertex
                }));
            }
            if change == LinePointChange::Unchanged
                && let (Some(prev), Some(next)) = (&previous_vertices, &interior)
            {
                assert!(Arc::ptr_eq(prev, next));
            }
            previous_vertices = interior;

            let expected = reference
                .as_ref()
                .map_or(&[][..], |vertices| vertices.as_slice());
            assert_eq!(actual.len(), expected.len(), "frame {frame}");
            for (actual, expected) in actual.iter().zip(expected) {
                assert!(
                    (actual.pos[0] - expected.pos[0]).abs() < 0.000_02,
                    "frame {frame}"
                );
                assert_eq!(actual.pos[1], expected.pos[1], "frame {frame}");
                assert_eq!(actual.color, expected.color, "frame {frame}");
            }
        }
    }
}

#[cfg(test)]
mod dynamic_hud_text_tests {
    use super::super::{
        count_text_slot, game_time_text, live_timing_pair_text_in_slot, padded_num_text,
        padded_runs_for_window,
    };
    use deadlib_present::actors::{InlineText, TextContent};

    #[test]
    fn padded_counts_preserve_zero_padding_and_disabled_window_behavior() {
        for (count, digits, expected) in [
            (0, 4, "0000"),
            (7, 4, "0007"),
            (42, 4, "0042"),
            (12_345, 4, "12345"),
            (u32::MAX, 10, "4294967295"),
        ] {
            let text = padded_num_text(count, digits);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(text, TextContent::Inline(_)));
        }

        let slot = count_text_slot(1, 3, false);
        let (dim, bright) = padded_runs_for_window(42, 4, false, slot);
        assert_eq!((dim.as_str(), bright.as_str()), ("00", "42"));
        assert!(matches!(bright, TextContent::FrameInline { slot: found, .. } if found == slot));
        let (disabled, empty) = padded_runs_for_window(42, 4, true, slot);
        assert_eq!((disabled.as_str(), empty.as_str()), ("0042", ""));
        assert!(matches!(disabled, TextContent::FrameInline { slot: found, .. } if found == slot));
        assert!(matches!(empty, TextContent::Static("")));

        let oversized = padded_num_text(7, InlineText::CAPACITY + 1);
        assert_eq!(
            oversized.as_str(),
            format!("{:0width$}", 7, width = InlineText::CAPACITY + 1)
        );
        assert!(matches!(oversized, TextContent::Owned(_)));

        for count in 0..=4_096 {
            let expected = format!("{count:04}");
            let slot = count_text_slot(count as usize % 2, count as usize % 7, false);
            let (dim, bright) = padded_runs_for_window(count, 4, false, slot);
            assert_eq!(format!("{}{}", dim.as_str(), bright.as_str()), expected);
            let (disabled, empty) = padded_runs_for_window(count, 4, true, slot);
            assert_eq!(disabled.as_str(), expected);
            assert!(empty.is_empty());
        }

        for count in [0, 1, 9, 10, 99, 100, 9_999, 10_000, u32::MAX] {
            for digits in 1..=InlineText::CAPACITY {
                let slot = count_text_slot(count as usize % 2, digits % 7, false);
                let text = super::super::padded_num_text_in_slot(count, digits, slot);
                assert_eq!(text.as_str(), format!("{count:0digits$}"));
                assert!(matches!(
                    text,
                    TextContent::FrameInline { slot: found, .. } if found == slot
                ));
            }
        }

        let mut slots = [false; u8::MAX as usize + 1];
        for player in 0..2 {
            for row in 0..7 {
                let slot = count_text_slot(player, row, false) as usize;
                assert!(!slots[slot], "duplicate left count slot {slot}");
                slots[slot] = true;
            }
        }
        for row in 0..7 {
            let slot = count_text_slot(1, row, true) as usize;
            assert!(!slots[slot], "duplicate right count slot {slot}");
            slots[slot] = true;
        }
    }

    #[test]
    fn game_clock_preserves_every_display_mode_without_owned_text() {
        for (seconds, mode, expected) in [
            (0, 2, "0:00"),
            (59, 2, "0:59"),
            (600, 1, "10:00"),
            (3_599, 1, "59:59"),
            (3_600, 0, "1:00:00"),
            (u32::MAX, 0, "1193046:28:15"),
        ] {
            let text = game_time_text(seconds, mode, 0);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(
                text,
                TextContent::FrameInline {
                    slot: super::super::FRAME_TEXT_TIME_BASE,
                    ..
                }
            ));
        }

        for mode in 0..=2 {
            for seconds in 0..=7_200 {
                let minutes = seconds / 60;
                let secs = seconds % 60;
                let expected = match mode {
                    0 => format!("{}:{:02}:{secs:02}", seconds / 3600, (seconds % 3600) / 60),
                    1 => format!("{minutes:02}:{secs:02}"),
                    _ => format!("{minutes}:{secs:02}"),
                };
                assert_eq!(
                    game_time_text(seconds, mode, (seconds % 4) as usize).as_str(),
                    expected
                );
            }
        }
    }

    #[test]
    fn live_timing_preserves_tenth_rounding_and_nonfinite_fallback() {
        for (recent, all, expected) in [
            (0.0, 0.0, "0.0/0.0"),
            (12.34, -5.66, "12.3/-5.7"),
            (f32::NAN, f32::INFINITY, "0.0/0.0"),
        ] {
            let text = live_timing_pair_text_in_slot(recent, all, 0);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(
                text,
                TextContent::FrameInline {
                    slot: super::super::FRAME_TEXT_LIVE_TIMING_BASE,
                    ..
                }
            ));
        }

        let recent = f32::MAX;
        let all = f32::MIN;
        let recent_tenths = super::super::timing_tenths(recent);
        let all_tenths = super::super::timing_tenths(all);
        let expected = format!(
            "{:.1}/{:.1}",
            recent_tenths as f32 * 0.1,
            all_tenths as f32 * 0.1
        );
        let text = live_timing_pair_text_in_slot(recent, all, 0);
        assert_eq!(text.as_str(), expected);
        assert!(matches!(text, TextContent::Owned(_)));
    }
}

#[cfg(test)]
mod song_info_text_fit_tests {
    use super::super::truncate_text_to_width;

    #[test]
    fn truncates_to_available_width_without_scaling() {
        let measure = |text: &str| text.chars().count() as f32;

        assert_eq!(truncate_text_to_width("Song", 8.0, &measure), "Song");
        let truncated = truncate_text_to_width("Simply Love Preview", 7.0, &measure);
        assert_eq!(truncated, "Simp...");
        assert!(measure(&truncated) <= 7.0);
        assert_eq!(truncate_text_to_width("Song", 2.0, &measure), "");
    }
}

