use deadsync_core::note::NoteType;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedNote {
    /// Authored Routine participant (0 = P1, 1 = P2).
    pub player: u8,
    pub row_index: usize,
    pub column: usize,
    pub note_type: NoteType,
    pub tail_row_index: Option<usize>,
}

#[must_use]
pub fn step_type_lanes(step_type: &str) -> usize {
    let bytes = step_type.trim().as_bytes();
    if !(11..=13).contains(&bytes.len()) {
        return 4;
    }
    // Both prefixes contain only ASCII letters, so one word folds their case.
    let prefix = u32::from_le_bytes(bytes[..4].try_into().unwrap()) | 0x2020_2020;
    let (style, wide_lanes) =
        if prefix == u32::from_le_bytes(*b"pump") && matches!(bytes[4], b'-' | b'_') {
            (&bytes[5..], 10)
        } else if prefix == u32::from_le_bytes(*b"danc")
            && matches!(bytes[4], b'e' | b'E')
            && matches!(bytes[5], b'-' | b'_')
        {
            (&bytes[6..], 8)
        } else {
            return 4;
        };
    // Partner charts span both pads, like doubles.
    if style.eq_ignore_ascii_case(b"double")
        || style.eq_ignore_ascii_case(b"couple")
        || style.eq_ignore_ascii_case(b"routine")
    {
        wide_lanes
    } else if wide_lanes == 10 && style.eq_ignore_ascii_case(b"single") {
        5
    } else {
        4
    }
}

/// Parses minimized chart note data into note events, tracking hold/roll tails.
#[must_use]
pub fn parse_chart_notes(minimized_note_data: &[u8], lanes: usize) -> Vec<ParsedNote> {
    parse_chart_notes_as(
        minimized_note_data,
        lanes,
        |row_index, column, note_type| ParsedNote {
            player: 0,
            row_index,
            column,
            note_type,
            tail_row_index: None,
        },
        |note, tail_row_index| note.tail_row_index = Some(tail_row_index),
    )
}

pub(crate) fn parse_chart_notes_as<T>(
    minimized_note_data: &[u8],
    lanes: usize,
    new_note: impl FnMut(usize, usize, NoteType) -> T,
    set_tail: impl FnMut(&mut T, usize),
) -> Vec<T> {
    let is_head = |byte| {
        let folded = byte | 0x20;
        (byte == b'1')
            | (byte == b'2')
            | (byte == b'4')
            | (folded == b'f')
            | (folded == b'm')
            | (folded == b'l')
    };
    let (blocks, tail) = minimized_note_data.as_chunks::<64>();
    let mut note_capacity = 0;
    for block in blocks {
        // The byte sum fits in u8, so the compiler can count in SIMD byte lanes.
        note_capacity += usize::from(
            block
                .iter()
                .map(|&byte| u8::from(is_head(byte)))
                .sum::<u8>(),
        );
    }
    note_capacity += tail.iter().filter(|&&byte| is_head(byte)).count();
    parse_chart_notes_as_with_capacity(
        minimized_note_data,
        lanes,
        note_capacity,
        new_note,
        set_tail,
    )
}

pub(crate) fn parse_chart_notes_as_with_capacity<T>(
    minimized_note_data: &[u8],
    lanes: usize,
    note_capacity: usize,
    new_note: impl FnMut(usize, usize, NoteType) -> T,
    set_tail: impl FnMut(&mut T, usize),
) -> Vec<T> {
    let lanes = lanes.max(1);
    // No Vec element can have index usize::MAX; keep each head in one word.
    let mut stack_heads = [usize::MAX; 10];
    let mut heap_heads = Vec::new();
    let hold_heads = if lanes <= stack_heads.len() {
        &mut stack_heads[..lanes]
    } else {
        heap_heads.resize(lanes, usize::MAX);
        heap_heads.as_mut_slice()
    };
    parse_chart_notes_with_heads(
        minimized_note_data,
        hold_heads,
        note_capacity,
        new_note,
        set_tail,
    )
}

fn parse_chart_notes_with_heads<T>(
    minimized_note_data: &[u8],
    hold_heads: &mut [usize],
    note_capacity: usize,
    mut new_note: impl FnMut(usize, usize, NoteType) -> T,
    mut set_tail: impl FnMut(&mut T, usize),
) -> Vec<T> {
    match hold_heads.len() {
        4 => {
            return parse_fixed_lane_notes::<T, 4>(
                minimized_note_data,
                hold_heads.try_into().unwrap(),
                note_capacity,
                new_note,
                set_tail,
            );
        }
        5 => {
            return parse_fixed_lane_notes::<T, 5>(
                minimized_note_data,
                hold_heads.try_into().unwrap(),
                note_capacity,
                new_note,
                set_tail,
            );
        }
        8 => {
            return parse_fixed_lane_notes::<T, 8>(
                minimized_note_data,
                hold_heads.try_into().unwrap(),
                note_capacity,
                new_note,
                set_tail,
            );
        }
        10 => {
            return parse_fixed_lane_notes::<T, 10>(
                minimized_note_data,
                hold_heads.try_into().unwrap(),
                note_capacity,
                new_note,
                set_tail,
            );
        }
        _ => {}
    }
    let mut notes = Vec::with_capacity(note_capacity);
    let mut row_index = 0usize;
    let lanes = hold_heads.len();
    let mut invalid_heads = Vec::new();

    let mut line_start = 0;
    for line_end in deadlib_text::bytes::matches(b'\n', minimized_note_data)
        .chain(std::iter::once(minimized_note_data.len()))
    {
        let line = &minimized_note_data[line_start..line_end];
        line_start = line_end + 1;
        let trimmed_line = line.strip_suffix(b"\r").unwrap_or(line);
        if trimmed_line.is_empty() || trimmed_line == b"," {
            continue;
        }

        if trimmed_line.len() >= lanes {
            for (col_index, (&ch, head)) in trimmed_line[..lanes]
                .iter()
                .zip(hold_heads.iter_mut())
                .enumerate()
            {
                let note_type = match ch {
                    b'1' => NoteType::Tap,
                    b'F' | b'f' => NoteType::Fake,
                    b'2' => NoteType::Hold,
                    b'4' => NoteType::Roll,
                    b'M' | b'm' => NoteType::Mine,
                    b'L' | b'l' => NoteType::Lift,
                    b'3' => {
                        let head_idx = std::mem::replace(head, usize::MAX);
                        if head_idx != usize::MAX
                            && let Some(note) = notes.get_mut(head_idx)
                        {
                            set_tail(note, row_index);
                        }
                        continue;
                    }
                    _ => continue,
                };
                let note_index = std::mem::replace(head, usize::MAX);
                if note_index != usize::MAX {
                    invalid_heads.push(note_index);
                }
                let note_index = notes.len();
                notes.push(new_note(row_index, col_index, note_type));
                if matches!(note_type, NoteType::Hold | NoteType::Roll) {
                    *head = note_index;
                }
            }
        }
        row_index += 1;
    }

    invalid_heads.extend(
        hold_heads
            .iter()
            .copied()
            .filter(|&index| index != usize::MAX),
    );
    if invalid_heads.is_empty() {
        return notes;
    }

    invalid_heads.sort_unstable();
    let mut invalid_iter = invalid_heads.into_iter().peekable();
    let mut note_index = 0usize;
    notes.retain(|_| {
        let keep = invalid_iter.peek().copied() != Some(note_index);
        if !keep {
            invalid_iter.next();
        }
        note_index += 1;
        keep
    });
    notes
}

// Complete fixed-width 0/1 rows can bypass delimiter and note-type
// scanning. Each packed lane's low bit is exactly the tap indicator.
#[inline]
fn fixed_lane_taps<const LANES: usize>(data: &[u8]) -> Option<u16> {
    let row = data.get(..LANES + 1)?;
    if row[LANES] != b'\n' {
        return None;
    }
    if LANES >= 8 {
        let word = u64::from_le_bytes(row[..8].try_into().unwrap());
        if word & 0xfefe_fefe_fefe_fefe != 0x3030_3030_3030_3030 {
            return None;
        }
        let mut taps =
            (((word & 0x0101_0101_0101_0101).wrapping_mul(0x0102_0408_1020_4080)) >> 56) as u16;
        if LANES == 10 {
            let tail = u16::from_le_bytes(row[8..10].try_into().unwrap());
            if tail & 0xfefe != 0x3030 {
                return None;
            }
            taps |= ((tail & 1) << 8) | (((tail >> 8) & 1) << 9);
        }
        Some(taps)
    } else {
        let word = u32::from_le_bytes(row[..4].try_into().unwrap());
        if word & 0xfefe_fefe != 0x3030_3030 {
            return None;
        }
        let mut taps = (((word & 0x0101_0101).wrapping_mul(0x0102_0408)) >> 24) as u16;
        if LANES == 5 {
            let tail = row[4];
            if tail & 0xfe != b'0' {
                return None;
            }
            taps |= u16::from(tail & 1) << 4;
        }
        Some(taps)
    }
}

fn parse_fixed_lane_notes<T, const LANES: usize>(
    data: &[u8],
    hold_heads: &mut [usize; LANES],
    note_capacity: usize,
    mut new_note: impl FnMut(usize, usize, NoteType) -> T,
    mut set_tail: impl FnMut(&mut T, usize),
) -> Vec<T> {
    let mut notes = Vec::with_capacity(note_capacity);
    let mut invalid_heads = Vec::new();
    let mut row_index = 0;
    let mut line_start = 0;

    'remaining: loop {
        while let Some(mut taps) = fixed_lane_taps::<LANES>(&data[line_start..]) {
            while taps != 0 {
                let column = taps.trailing_zeros() as usize;
                taps &= taps - 1;
                let previous = std::mem::replace(&mut hold_heads[column], usize::MAX);
                if previous != usize::MAX {
                    invalid_heads.push(previous);
                }
                notes.push(new_note(row_index, column, NoteType::Tap));
            }
            row_index += 1;
            line_start += LANES + 1;
        }
        if line_start == data.len() {
            break;
        }

        // Keep the iterator across complex rows; restart only after a tap run.
        let scan_start = line_start;
        let remaining = &data[scan_start..];
        for relative_end in
            deadlib_text::bytes::matches(b'\n', remaining).chain(std::iter::once(remaining.len()))
        {
            let line_end = scan_start + relative_end;
            let line = &data[line_start..line_end];
            let at_end = line_end == data.len();
            line_start = if at_end { line_end } else { line_end + 1 };
            let trimmed = line.strip_suffix(b"\r").unwrap_or(line);
            if !trimmed.is_empty() && trimmed != b"," {
                if trimmed.len() >= LANES {
                    for (column, (&ch, head)) in trimmed[..LANES]
                        .iter()
                        .zip(hold_heads.iter_mut())
                        .enumerate()
                    {
                        let note_type = match ch {
                            b'1' => NoteType::Tap,
                            b'F' | b'f' => NoteType::Fake,
                            b'2' => NoteType::Hold,
                            b'4' => NoteType::Roll,
                            b'M' | b'm' => NoteType::Mine,
                            b'L' | b'l' => NoteType::Lift,
                            b'3' => {
                                let head_idx = std::mem::replace(head, usize::MAX);
                                if head_idx != usize::MAX
                                    && let Some(note) = notes.get_mut(head_idx)
                                {
                                    set_tail(note, row_index);
                                }
                                continue;
                            }
                            _ => continue,
                        };
                        let previous = std::mem::replace(head, usize::MAX);
                        if previous != usize::MAX {
                            invalid_heads.push(previous);
                        }
                        let note_index = notes.len();
                        notes.push(new_note(row_index, column, note_type));
                        if matches!(note_type, NoteType::Hold | NoteType::Roll) {
                            *head = note_index;
                        }
                    }
                }
                row_index += 1;
            }
            if at_end {
                break 'remaining;
            }
            if fixed_lane_taps::<LANES>(&data[line_start..]).is_some() {
                continue 'remaining;
            }
        }
        break;
    }

    invalid_heads.extend(
        hold_heads
            .iter()
            .copied()
            .filter(|&index| index != usize::MAX),
    );
    if invalid_heads.is_empty() {
        return notes;
    }
    invalid_heads.sort_unstable();
    let mut invalid_iter = invalid_heads.into_iter().peekable();
    let mut note_index = 0;
    notes.retain(|_| {
        let keep = invalid_iter.peek().copied() != Some(note_index);
        if !keep {
            invalid_iter.next();
        }
        note_index += 1;
        keep
    });
    notes
}

#[cfg(test)]
mod tests {
    use super::{
        ParsedNote, parse_chart_notes, parse_chart_notes_as_with_capacity, step_type_lanes,
    };
    use deadsync_core::note::NoteType;

    // Independent scalar oracle: original line boundaries and per-lane
    // hold state, with explicit validity rather than packed row detection.
    fn scalar_notes(data: &[u8], lanes: usize) -> Vec<ParsedNote> {
        let lanes = lanes.max(1);
        let mut notes: Vec<(ParsedNote, bool)> = Vec::new();
        let mut heads = vec![None::<usize>; lanes];
        let mut row_index = 0;
        for line in data.split(|&b| b == b'\n') {
            let row = line.strip_suffix(b"\r").unwrap_or(line);
            if row.is_empty() || row == b"," {
                continue;
            }
            if row.len() >= lanes {
                for (column, &ch) in row[..lanes].iter().enumerate() {
                    let ty = match ch {
                        b'1' => NoteType::Tap,
                        b'2' => NoteType::Hold,
                        b'4' => NoteType::Roll,
                        b'F' | b'f' => NoteType::Fake,
                        b'M' | b'm' => NoteType::Mine,
                        b'L' | b'l' => NoteType::Lift,
                        b'3' => {
                            if let Some(head) = heads[column].take() {
                                notes[head].0.tail_row_index = Some(row_index);
                            }
                            continue;
                        }
                        _ => continue,
                    };
                    if let Some(previous) = heads[column].take() {
                        notes[previous].1 = false;
                    }
                    if matches!(ty, NoteType::Hold | NoteType::Roll) {
                        heads[column] = Some(notes.len());
                    }
                    notes.push((
                        ParsedNote {
                            player: 0,
                            row_index,
                            column,
                            note_type: ty,
                            tail_row_index: None,
                        },
                        true,
                    ));
                }
            }
            row_index += 1;
        }
        for head in heads.into_iter().flatten() {
            notes[head].1 = false;
        }
        notes
            .into_iter()
            .filter_map(|(note, valid)| valid.then_some(note))
            .collect()
    }

    #[test]
    fn packed_fixed_lane_taps_cover_every_mask_and_reject_invalid_cells() {
        fn check<const LANES: usize>() {
            let mut row = vec![b'0'; LANES + 1];
            row[LANES] = b'\n';
            for mask in 0..1u16 << LANES {
                for (i, cell) in row[..LANES].iter_mut().enumerate() {
                    *cell = b'0' + ((mask >> i) & 1) as u8;
                }
                assert_eq!(super::fixed_lane_taps::<LANES>(&row), Some(mask));
            }
            row[..LANES].fill(b'0');
            for lane in 0..LANES {
                for byte in 0..=255u8 {
                    row[lane] = byte;
                    let want = match byte {
                        b'0' => Some(0),
                        b'1' => Some(1 << lane),
                        _ => None,
                    };
                    assert_eq!(super::fixed_lane_taps::<LANES>(&row), want);
                    row[lane] = b'0';
                }
            }
            assert_eq!(super::fixed_lane_taps::<LANES>(&row[..LANES]), None);
        }
        check::<4>();
        check::<5>();
        check::<8>();
        check::<10>();
    }

    #[test]
    fn packed_and_generic_note_parsing_match_scalar_on_mixed_rows() {
        let mut seed = 0x5197_cc44_8de3_716bu64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        let cells = b"000000001111234FfmMlLx?\0\r";
        for lanes in [1, 4, 5, 7, 8, 10, 12, 17] {
            for _ in 0..96 {
                let mut data = Vec::new();
                for _ in 0..260 {
                    match next() % 12 {
                        0 => data.extend_from_slice(b","),
                        1 => {}
                        2..=4 => {
                            let len = next() % (lanes + 4);
                            data.extend((0..len).map(|_| cells[next() % cells.len()]));
                        }
                        5..=7 => data.extend((0..lanes).map(|_| cells[next() % cells.len()])),
                        _ => data.extend((0..lanes).map(|_| b'0' + (next() % 2) as u8)),
                    }
                    if next() % 9 == 0 {
                        data.push(b'\r');
                    }
                    data.push(b'\n');
                }
                if next() % 2 == 0 {
                    data.pop();
                }
                assert_eq!(
                    parse_chart_notes(&data, lanes),
                    scalar_notes(&data, lanes),
                    "lanes={lanes}"
                );
            }
        }
    }

    #[test]
    fn step_type_lanes_supports_dance_and_pump() {
        assert_eq!(step_type_lanes("dance-double"), 8);
        assert_eq!(step_type_lanes("dance_double"), 8);
        assert_eq!(step_type_lanes(" DANCE_DOUBLE "), 8);
        assert_eq!(step_type_lanes("dance__double"), 4);
        assert_eq!(step_type_lanes(" dance-single "), 4);
        assert_eq!(step_type_lanes("pump-single"), 5);
        assert_eq!(step_type_lanes("PUMP_SINGLE"), 5);
        assert_eq!(step_type_lanes("dance-couple"), 8);
        assert_eq!(step_type_lanes("DANCE_ROUTINE"), 8);
        assert_eq!(step_type_lanes("pump-couple"), 10);
        assert_eq!(step_type_lanes(" pump_routine "), 10);
        assert_eq!(step_type_lanes("pump-routinex"), 4);
        assert_eq!(step_type_lanes("pump-double"), 10);
        assert_eq!(step_type_lanes("PUMP_DOUBLE"), 10);
        assert_eq!(step_type_lanes("pump-halfdouble"), 4);
    }

    #[test]
    fn parse_chart_notes_reads_all_ten_pump_columns() {
        let notes = parse_chart_notes(b"1000100001\n", 10);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0].column, 0);
        assert_eq!(notes[1].column, 4);
        assert_eq!(notes[2].column, 9);
    }

    #[test]
    fn parse_chart_notes_recognizes_lifts() {
        let notes = parse_chart_notes(b"0000\nL000\n0000\n0000\n", 4);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].row_index, 1);
        assert_eq!(notes[0].column, 0);
        assert_eq!(notes[0].note_type, NoteType::Lift);
        assert_eq!(notes[0].tail_row_index, None);
    }

    #[test]
    fn parse_chart_notes_keeps_closed_holds() {
        let notes = parse_chart_notes(b"2000\n3000\n", 4);
        assert_eq!(
            notes,
            vec![ParsedNote {
                player: 0,
                row_index: 0,
                column: 0,
                note_type: NoteType::Hold,
                tail_row_index: Some(1),
            }]
        );
    }

    #[test]
    fn parse_chart_notes_tap_runs_preserve_hold_state_and_row_order() {
        let notes = parse_chart_notes(b"2400\n0000\n0010\n0100\n0000\n3000\n0001", 4);
        assert_eq!(
            notes,
            vec![
                ParsedNote {
                    player: 0,
                    row_index: 0,
                    column: 0,
                    note_type: NoteType::Hold,
                    tail_row_index: Some(5),
                },
                ParsedNote {
                    player: 0,
                    row_index: 2,
                    column: 2,
                    note_type: NoteType::Tap,
                    tail_row_index: None,
                },
                ParsedNote {
                    player: 0,
                    row_index: 3,
                    column: 1,
                    note_type: NoteType::Tap,
                    tail_row_index: None,
                },
                ParsedNote {
                    player: 0,
                    row_index: 6,
                    column: 3,
                    note_type: NoteType::Tap,
                    tail_row_index: None,
                },
            ]
        );
    }

    #[test]
    fn parse_chart_notes_malformed_and_crlf_rows_keep_original_boundaries() {
        let notes = parse_chart_notes(b"1\n01\n10001\n,\r\n1010\r\n0101\n0000\n1000", 4);
        let expected = [(2, 0), (3, 0), (3, 2), (4, 1), (4, 3), (6, 0)]
            .into_iter()
            .map(|(row_index, column)| ParsedNote {
                player: 0,
                row_index,
                column,
                note_type: NoteType::Tap,
                tail_row_index: None,
            })
            .collect::<Vec<_>>();
        assert_eq!(notes, expected);
        // Reservation still counts recognized bytes in short rows and beyond
        // the four parsed columns of a long row.
        assert_eq!(notes.capacity(), 9);
    }

    #[test]
    fn parse_chart_notes_drops_unmatched_hold_and_roll_heads() {
        let notes = parse_chart_notes(b"2400\n0000\n", 4);
        assert!(notes.is_empty());
    }

    #[test]
    fn parse_chart_notes_drops_holds_blocked_before_tail() {
        let notes = parse_chart_notes(b"2000\n1000\n3000\n", 4);
        assert_eq!(
            notes,
            vec![ParsedNote {
                player: 0,
                row_index: 1,
                column: 0,
                note_type: NoteType::Tap,
                tail_row_index: None,
            }]
        );
    }

    #[test]
    fn parse_chart_notes_restarts_holds_after_new_head() {
        let notes = parse_chart_notes(b"2000\n2000\n3000\n", 4);
        assert_eq!(
            notes,
            vec![ParsedNote {
                player: 0,
                row_index: 1,
                column: 0,
                note_type: NoteType::Hold,
                tail_row_index: Some(2),
            }]
        );
    }

    #[test]
    fn supplied_capacity_does_not_change_note_output() {
        let fixtures: &[(&[u8], usize)] = &[
            (b"2000\n0100\n3000\nM00L\nF000\n", 4),
            (b"2000\n1000\n3000\n", 4),
            (b"2400000000\n0030000000\n0000300000\n1000000001\n", 10),
            (b"200000000000\n300000000000\n000000000001\n", 12),
        ];
        for &(note_data, lanes) in fixtures {
            let expected = parse_chart_notes(note_data, lanes);
            let actual = parse_chart_notes_as_with_capacity(
                note_data,
                lanes,
                0,
                |row_index, column, note_type| ParsedNote {
                    player: 0,
                    row_index,
                    column,
                    note_type,
                    tail_row_index: None,
                },
                |note, tail_row_index| note.tail_row_index = Some(tail_row_index),
            );
            assert_eq!(actual, expected, "note parsing diverged for {lanes} lanes");
        }
    }

    #[test]
    fn note_reservation_matches_original_for_every_byte_and_lane_count() {
        for lanes in [0, 1, 4, 5, 8, 10, 12] {
            for (byte, length) in (0..=255)
                .flat_map(|byte| (0..=17).chain([127, 128]).map(move |length| (byte, length)))
            {
                let mut data = vec![byte; length];
                data.extend_from_slice(b"\r\n,\n200000000000\n100000000000\n300000000000\n");
                let capacity = data
                    .iter()
                    .filter(|&&ch| {
                        matches!(
                            ch,
                            b'1' | b'F' | b'f' | b'2' | b'4' | b'M' | b'm' | b'L' | b'l'
                        )
                    })
                    .count();
                let expected = parse_chart_notes_as_with_capacity(
                    &data,
                    lanes,
                    capacity,
                    |row_index, column, note_type| ParsedNote {
                        player: 0,
                        row_index,
                        column,
                        note_type,
                        tail_row_index: None,
                    },
                    |note, tail_row_index| note.tail_row_index = Some(tail_row_index),
                );
                let actual = parse_chart_notes(&data, lanes);
                assert_eq!(actual, expected, "byte={byte}, lanes={lanes}");
                assert_eq!(
                    actual.capacity(),
                    expected.capacity(),
                    "byte={byte}, lanes={lanes}"
                );
            }
        }
    }
}
