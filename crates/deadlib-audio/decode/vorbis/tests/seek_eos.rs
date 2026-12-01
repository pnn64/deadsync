mod support;
use codec::*;
use deadlib_audio_decode_ogg as ogg;
use deadlib_audio_decode_vorbis as codec;
#[path = "support/eos_vectors.rs"]
#[allow(dead_code)]
mod vectors;
use std::io::Cursor;

struct Bank {
    headers: Vec<Vec<u8>>,
    small: Vec<u8>,
    large: Vec<u8>,
    window_bit: usize,
    sizes: [usize; 2],
}

impl Bank {
    fn new() -> Self {
        let packets = vectors::packets(vectors::FILES[0]);
        let identification = Identification::parse(&packets[0]).unwrap();
        let setup = Setup::parse(&packets[2], &identification, &Limits::default()).unwrap();
        let sizes = setup.block_sizes();
        let packet = |size| {
            packets[3..]
                .iter()
                .filter(|packet| {
                    setup
                        .read_audio_header(&mut bitpack::BitReader::new(packet))
                        .unwrap()
                        .block_size
                        == size
                })
                .max_by_key(|packet| packet.len())
                .unwrap()
                .clone()
        };
        let small = packet(sizes[0]);
        let large = packet(sizes[1]);
        let window_bit = 1 + bitpack::ilog(setup.modes().len() as u32 - 1) as usize;
        Self {
            headers: packets[..3].to_vec(),
            small,
            large,
            window_bit,
            sizes,
        }
    }

    fn long(&self, previous: bool, next: bool) -> Vec<u8> {
        let mut packet = self.large.clone();
        for (bit, value) in [(self.window_bit, previous), (self.window_bit + 1, next)] {
            let mask = 1_u8 << (bit % 8);
            packet[bit / 8] = (packet[bit / 8] & !mask) | if value { mask } else { 0 };
        }
        packet
    }

    fn longs(&self, count: usize) -> Vec<Vec<u8>> {
        vec![self.long(true, true); count]
    }

    fn decoder(&self) -> PacketDecoder {
        let identification = Identification::parse(&self.headers[0]).unwrap();
        PacketDecoder::new(
            Setup::parse(&self.headers[2], &identification, &Limits::default()).unwrap(),
        )
        .unwrap()
    }
}

#[derive(Clone, Copy)]
enum End {
    Audio(u64),
    Nil,
    Empty,
    NonAudio,
}

struct Fixture {
    bytes: Vec<u8>,
    first_audio: usize,
    page_ends: Vec<u64>,
    end: u64,
}

fn pages(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut reader = ogg::PageReader::new(bytes);
    let mut result = Vec::new();
    while let Some(page) = reader.next_page().unwrap() {
        result.push(page.page.bytes().to_vec());
    }
    result
}

fn append(lacing: &mut Vec<u8>, body: &mut Vec<u8>, packet: &[u8]) {
    lacing.extend(std::iter::repeat_n(255, packet.len() / 255));
    lacing.push((packet.len() % 255) as u8);
    body.extend_from_slice(packet);
}

fn fixture(
    bank: &Bank,
    mut groups: Vec<Vec<Vec<u8>>>,
    ending: End,
    continued: Option<usize>,
) -> Fixture {
    if let Some(group) = continued {
        let packet = &mut groups[group][0];
        packet.resize(packet.len().max(300), 0);
    }
    let mut decoder = bank.decoder();
    let mut page_ends = Vec::new();
    for group in &groups {
        for packet in group {
            decoder.decode(packet).unwrap().unwrap();
        }
        page_ends.push(decoder.position());
    }
    let end = decoder.position()
        - match ending {
            End::Audio(trim) => trim,
            _ => 0,
        };
    let mut writer = ogg::PacketWriter::new(Vec::new(), 955);
    for header in &bank.headers {
        writer.write_packet(header, 0, false).unwrap();
    }
    writer.flush_page().unwrap();
    let mut bytes = writer.into_inner();
    let headers = pages(&bytes);
    let first_audio = headers.len();
    let mut header = ogg::Page::parse(headers.last().unwrap())
        .unwrap()
        .0
        .header();
    header.sequence = header.sequence.wrapping_add(1);
    for (number, group) in groups.iter().enumerate() {
        let mut lacing = Vec::new();
        let mut body = Vec::new();
        if continued == Some(number) {
            append(&mut lacing, &mut body, &group[0][255..]);
        }
        for (index, packet) in group.iter().enumerate() {
            if continued != Some(number) || index != 0 {
                append(&mut lacing, &mut body, packet);
            }
        }
        if continued == Some(number + 1) {
            lacing.push(255);
            body.extend_from_slice(&groups[number + 1][0][..255]);
        }
        let eos = number + 1 == groups.len() && matches!(ending, End::Audio(_));
        header.flags = if continued == Some(number) {
            ogg::CONTINUED
        } else {
            0
        } | if eos { ogg::EOS } else { 0 };
        header.granule_position = if eos { end } else { page_ends[number] };
        bytes.extend(ogg::encode_page(header, &lacing, &body).unwrap());
        header.sequence = header.sequence.wrapping_add(1);
    }
    if !matches!(ending, End::Audio(_)) {
        header.flags = ogg::EOS;
        header.granule_position = end;
        let (lacing, body): (&[u8], &[u8]) = match ending {
            End::Nil => (&[], &[]),
            End::Empty => (&[0], &[]),
            End::NonAudio => (&[1], &[1]),
            End::Audio(_) => unreachable!(),
        };
        bytes.extend(ogg::encode_page(header, lacing, body).unwrap());
    }
    Fixture {
        bytes,
        first_audio,
        page_ends,
        end,
    }
}

fn damage(fixture: &Fixture, lost: &[usize], unknown: &[usize], crc: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (number, bytes) in pages(&fixture.bytes).iter().enumerate() {
        let group = number.checked_sub(fixture.first_audio);
        if group.is_some_and(|group| lost.contains(&group)) {
            if crc {
                let mut corrupt = bytes.clone();
                corrupt[22] ^= 1;
                out.extend(corrupt);
            }
            continue;
        }
        let (page, _) = ogg::Page::parse(bytes).unwrap();
        let mut header = page.header();
        if group.is_some_and(|group| unknown.contains(&group)) {
            header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
        }
        out.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    out
}

fn open(bytes: &[u8]) -> OggLinearReader<Cursor<&[u8]>> {
    OggLinearReader::try_open_recovering(
        Cursor::new(bytes),
        SeekOptions {
            allow_missing_completed_granules: true,
            ..SeekOptions::default()
        },
    )
    .map_err(|(_, error)| error)
    .unwrap()
}

fn full(fixture: &Fixture) -> Vec<Vec<f32>> {
    let mut pcm = Vec::new();
    let mut end = None;
    decode_reader(
        fixture.bytes.as_slice(),
        OggOptions::default(),
        |event| match event {
            OggEvent::StreamStart(info) => {
                pcm = vec![Vec::new(); info.identification.channels as usize]
            }
            OggEvent::Pcm(block) => {
                for (out, plane) in pcm.iter_mut().zip(block.pcm.planes()) {
                    out.extend_from_slice(plane);
                }
            }
            OggEvent::StreamEnd(value) => end = Some(value.emitted_frames),
            _ => {}
        },
    )
    .unwrap();
    assert_eq!(end, Some(fixture.end));
    pcm
}

fn window(reader: &mut OggLinearReader<Cursor<&[u8]>>, count: usize) -> Vec<Vec<f32>> {
    let start = reader.position();
    let mut pcm = vec![Vec::new(); reader.selected().info.identification.channels as usize];
    while pcm[0].len() < count
        && reader
            .read_packet(|event| {
                if let OggEvent::Pcm(block) = event {
                    assert_eq!(block.start_frame, start + pcm[0].len() as u64);
                    let keep = block.pcm.frames.min(count - pcm[0].len());
                    for (out, plane) in pcm.iter_mut().zip(block.pcm.planes()) {
                        out.extend_from_slice(&plane[..keep]);
                    }
                }
            })
            .unwrap()
    {}
    pcm
}

fn assert_eof(reader: &mut OggLinearReader<Cursor<&[u8]>>, target: u64, preroll: u64) {
    assert!(reader.try_seek_with_preroll(target, preroll).unwrap());
    assert_eq!(reader.position(), reader.selected().end.emitted_frames);
    for _ in 0..2 {
        assert!(
            !reader
                .read_packet(|_| panic!("uncertain tail was emitted"))
                .unwrap()
        );
    }
}

#[test]
fn identical_damaged_bytes_cannot_identify_two_different_valid_tail_clocks() {
    let bank = Bank::new();
    let small_half = (bank.sizes[0] / 2) as u64;
    let long_half = (bank.sizes[1] / 2) as u64;
    assert!(2 * small_half <= long_half);
    let a = fixture(
        &bank,
        vec![bank.longs(2), bank.longs(2), bank.longs(3)],
        End::Audio(small_half),
        None,
    );
    let b = fixture(
        &bank,
        vec![
            bank.longs(2),
            vec![
                bank.long(true, false),
                bank.small.clone(),
                bank.long(false, true),
            ],
            bank.longs(3),
        ],
        End::Audio(2 * small_half),
        None,
    );
    let a_pcm = full(&a);
    let b_pcm = full(&b);
    assert_eq!(a.end, b.end);
    assert_eq!(b.page_ends[1] - a.page_ends[1], small_half);
    let a_start = a.page_ends[1] + long_half;
    let b_start = b.page_ends[1] + long_half;
    assert_ne!(a_start, b_start);
    assert!(
        a_pcm
            .iter()
            .any(|plane| plane[a_start as usize..].iter().any(|&v| v != 0.0))
    );
    for (a_plane, b_plane) in a_pcm.iter().zip(&b_pcm) {
        assert_eq!(
            &a_plane[a_start as usize..(a.end - small_half) as usize],
            &b_plane[b_start as usize..]
        );
    }
    let damaged = damage(&a, &[1], &[], false);
    assert_eq!(damaged, damage(&b, &[1], &[], false));
    for crc in [false, true] {
        let bytes = damage(&a, &[1], &[], crc);
        let mut reader = open(&bytes);
        let lower = a.page_ends[0];
        for target in [
            lower,
            lower + 1,
            lower + 7,
            lower + 8,
            lower + 9,
            (lower + a.end) / 2,
            a.end - 1,
            a.end,
        ] {
            for preroll in [0, 8] {
                assert_eof(&mut reader, target, preroll);
                assert!(reader.try_seek(1).unwrap());
                assert_eq!(reader.position(), 1);
                let got = window(&mut reader, 32);
                for (got, expected) in got.iter().zip(&a_pcm) {
                    assert_eq!(got, &expected[1..33]);
                }
            }
        }
        // Fresh sequential playback still retains the previous block across
        // transport loss; terminal seek policy does not alter this PCM path.
        let mut expected = vec![Vec::new(); a_pcm.len()];
        let mut decoder = bank.decoder();
        for packet in bank.longs(5) {
            let block = decoder.decode(&packet).unwrap().unwrap();
            for (out, plane) in expected.iter_mut().zip(block.planes()) {
                out.extend_from_slice(plane);
            }
        }
        assert_eq!(window(&mut open(&bytes), usize::MAX), expected);
    }
}

#[test]
fn known_nil_eos_locates_unknown_survivors_and_empty_tails() {
    let bank = Bank::new();
    let span = (bank.sizes[1] / 2) as u64;
    for count in [0, 1, 3] {
        let mut groups = vec![bank.longs(2), bank.longs(2)];
        if count != 0 {
            groups.push(bank.longs(count));
        }
        let fixture = fixture(&bank, groups, End::Nil, None);
        let expected = full(&fixture);
        let earliest = if count == 0 {
            fixture.end
        } else {
            fixture.page_ends[1] + span
        };
        for crc in [false, true] {
            let bytes = damage(&fixture, &[1], if count == 0 { &[] } else { &[2] }, crc);
            let mut reader = open(&bytes);
            for target in [
                fixture.page_ends[0] + 1,
                earliest.saturating_sub(1),
                earliest,
                fixture.end - 1,
            ] {
                for preroll in [0, 8] {
                    assert!(reader.try_seek_with_preroll(target, preroll).unwrap());
                    let start = target.saturating_sub(preroll).max(earliest);
                    assert_eq!(reader.position(), start);
                    let got = window(&mut reader, 64);
                    for (got, expected) in got.iter().zip(&expected) {
                        assert_eq!(
                            got,
                            &expected[start as usize..(start as usize + 64).min(expected.len())]
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn completed_empty_or_non_audio_eos_is_not_an_untrimmed_nil_anchor() {
    let bank = Bank::new();
    for ending in [End::Empty, End::NonAudio] {
        let fixture = fixture(
            &bank,
            vec![bank.longs(2), bank.longs(2), bank.longs(3)],
            ending,
            None,
        );
        full(&fixture);
        let bytes = damage(&fixture, &[1], &[2], false);
        assert_eof(&mut open(&bytes), fixture.page_ends[0] + 1, 8);
    }
}

#[test]
fn preroll_keeps_an_anchor_before_the_audible_cut_and_rechecks_later_holes() {
    let bank = Bank::new();
    let fixture = fixture(
        &bank,
        vec![
            bank.longs(2),
            bank.longs(2),
            bank.longs(2),
            bank.longs(2),
            bank.longs(2),
        ],
        End::Audio(1),
        None,
    );
    let expected = full(&fixture);
    let anchor = fixture.page_ends[2];
    let earliest = fixture.page_ends[1] + (bank.sizes[1] / 2) as u64;
    let bytes = damage(&fixture, &[1], &[], false);
    let mut reader = open(&bytes);
    for preroll in [8, anchor + 1 - (fixture.page_ends[0] - 7)] {
        assert!(reader.try_seek_with_preroll(anchor + 1, preroll).unwrap());
        let start = (anchor + 1).saturating_sub(preroll).max(earliest);
        assert_eq!(reader.position(), start);
        for (got, expected) in window(&mut reader, 64).iter().zip(&expected) {
            assert_eq!(got, &expected[start as usize..start as usize + 64]);
        }
    }
    for unknown in [&[][..], &[2][..]] {
        let bytes = damage(&fixture, &[1, 3], unknown, false);
        assert_eof(&mut open(&bytes), anchor + 1, 8);
    }
}

#[test]
fn continued_completion_without_a_clean_pair_can_end_without_pcm() {
    let bank = Bank::new();
    for ending in [End::Audio(0), End::Nil] {
        let fixture = fixture(
            &bank,
            vec![bank.longs(2), bank.longs(2), bank.longs(2)],
            ending,
            Some(2),
        );
        full(&fixture);
        for crc in [false, true] {
            let unknown = if matches!(ending, End::Nil) {
                &[2][..]
            } else {
                &[][..]
            };
            let bytes = damage(&fixture, &[1], unknown, crc);
            assert_eof(&mut open(&bytes), fixture.page_ends[0] + 1, 8);
        }
    }
}

#[test]
fn preroll_at_recovered_end_uses_the_last_allowed_page() {
    let bank = Bank::new();
    let fixture = fixture(
        &bank,
        vec![bank.longs(2), bank.longs(2), bank.longs(2)],
        End::Nil,
        None,
    );
    let expected = full(&fixture);
    let mut layout = pages(&fixture.bytes);
    layout.pop(); // Missing nil EOS, with no transport hole in the surviving prefix.
    let mut bytes = Vec::new();
    for (number, original) in layout.iter().enumerate() {
        let (page, _) = ogg::Page::parse(original).unwrap();
        let mut header = page.header();
        if number >= fixture.first_audio {
            header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
        }
        bytes.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    let options = SeekOptions {
        allow_missing_completed_granules: true,
        max_index_pages: layout.len(),
        ..SeekOptions::default()
    };
    let mut reader = OggLinearReader::try_open_recovering(Cursor::new(bytes.as_slice()), options)
        .map_err(|(_, error)| error)
        .unwrap();
    for _ in 0..2 {
        assert!(reader.try_seek_with_preroll(fixture.end, 8).unwrap());
        assert_eq!(reader.position(), fixture.end - 8);
        for (got, expected) in window(&mut reader, 64).iter().zip(&expected) {
            assert_eq!(got, &expected[fixture.end as usize - 8..]);
        }
    }
    assert!(
        OggLinearReader::try_open_recovering(
            Cursor::new(bytes.as_slice()),
            SeekOptions {
                max_index_pages: layout.len() - 1,
                ..options
            },
        )
        .is_err()
    );
}

fn assert_timed_ranges(
    reader: &mut OggLinearReader<Cursor<&[u8]>>,
    intact: &[Vec<f32>],
    ranges: &[(u64, u64)],
) {
    let mut range = 0;
    let mut next = ranges.first().map_or(0, |&(start, _)| start);
    for _ in 0..128 {
        let more = reader
            .read_packet_timed(|event| {
                if let OggEvent::Pcm(block) = event {
                    while range < ranges.len() && next == ranges[range].1 {
                        range += 1;
                        if let Some(&(start, _)) = ranges.get(range) {
                            next = start;
                        }
                    }
                    assert!(range < ranges.len(), "unexpected timed tail PCM");
                    assert_eq!(block.start_frame, next, "wrong source clock after loss");
                    assert!(block.pcm.frames != 0);
                    let end = next + block.pcm.frames as u64;
                    assert!(
                        end <= ranges[range].1,
                        "packet crossed an unavailable interval"
                    );
                    for (plane, expected) in block.pcm.planes().zip(intact) {
                        assert_eq!(plane, &expected[next as usize..end as usize]);
                    }
                    next = end;
                }
            })
            .unwrap();
        if !more {
            while range < ranges.len() && next == ranges[range].1 {
                range += 1;
                if let Some(&(start, _)) = ranges.get(range) {
                    next = start;
                }
            }
            assert_eq!(
                range,
                ranges.len(),
                "timed playback lost a verified interval"
            );
            assert_eq!(reader.position(), reader.selected().end.emitted_frames);
            return;
        }
    }
    panic!("timed playback failed to make progress through the bounded fixture");
}

#[test]
fn timed_playback_reanchors_known_and_delayed_survivors() {
    let bank = Bank::new();
    let span = (bank.sizes[1] / 2) as u64;
    for continued in [false, true] {
        let fixture = fixture(
            &bank,
            vec![
                bank.longs(3),
                bank.longs(2),
                bank.longs(3),
                bank.longs(2),
                bank.longs(2),
            ],
            End::Audio(1),
            continued.then_some(2),
        );
        let intact = full(&fixture);
        let prefix_end = fixture.page_ends[0];
        // A continued leading packet cannot be assembled. The next complete
        // packet supplies pre-roll, so that variant skips two packet endpoints.
        let first_clean = fixture.page_ends[1] + span * if continued { 2 } else { 1 };
        for crc in [false, true] {
            for unknown in [&[][..], &[2][..]] {
                let bytes = damage(&fixture, &[1], unknown, crc);
                for start in [0, prefix_end - 257] {
                    let mut reader = open(&bytes);
                    if start != 0 {
                        assert!(reader.try_seek(start).unwrap());
                    }
                    assert_timed_ranges(
                        &mut reader,
                        &intact,
                        &[(start, prefix_end), (first_clean, fixture.end)],
                    );
                }
            }
        }
    }
}

#[test]
fn timed_playback_uses_known_nil_eos_for_unknown_survivors() {
    let bank = Bank::new();
    let span = (bank.sizes[1] / 2) as u64;
    for surviving in [0, 1, 3] {
        let mut groups = vec![bank.longs(3), bank.longs(2)];
        if surviving != 0 {
            groups.push(bank.longs(surviving));
        }
        let fixture = fixture(&bank, groups, End::Nil, None);
        let intact = full(&fixture);
        let mut ranges = vec![(0, fixture.page_ends[0])];
        if surviving > 1 {
            ranges.push((fixture.page_ends[1] + span, fixture.end));
        }
        for crc in [false, true] {
            let bytes = damage(&fixture, &[1], if surviving == 0 { &[] } else { &[2] }, crc);
            assert_timed_ranges(&mut open(&bytes), &intact, &ranges);
        }
    }
}

#[test]
fn timed_playback_declines_unanchored_eos_and_physical_tails() {
    let bank = Bank::new();
    for ending in [End::Audio(0), End::Audio(1), End::Empty, End::NonAudio] {
        let fixture = fixture(
            &bank,
            vec![bank.longs(3), bank.longs(2), bank.longs(3)],
            ending,
            None,
        );
        let intact = full(&fixture);
        for crc in [false, true] {
            for unknown in [&[][..], &[2][..]] {
                if unknown.is_empty() && !matches!(ending, End::Audio(_)) {
                    continue;
                }
                let bytes = damage(&fixture, &[1], unknown, crc);
                let mut reader = open(&bytes);
                assert_timed_ranges(&mut reader, &intact, &[(0, fixture.page_ends[0])]);
                assert!(reader.try_seek(1).unwrap());
                for (got, expected) in window(&mut reader, 32).iter().zip(&intact) {
                    assert_eq!(got, &expected[1..33]);
                }
            }
        }
    }

    let fixture = fixture(
        &bank,
        vec![bank.longs(3), bank.longs(2), bank.longs(3)],
        End::Nil,
        None,
    );
    let intact = full(&fixture);
    for unknown in [&[][..], &[2][..]] {
        let mut layout = pages(&damage(&fixture, &[1], unknown, false));
        layout.pop(); // The verified non-EOS prefix is now the physical end.
        let bytes = layout.concat();
        let mut ranges = vec![(0, fixture.page_ends[0])];
        if unknown.is_empty() {
            ranges.push((
                fixture.page_ends[1] + (bank.sizes[1] / 2) as u64,
                fixture.end,
            ));
        }
        let mut reader = open(&bytes);
        assert_timed_ranges(&mut reader, &intact, &ranges);
    }
}

#[test]
fn timed_playback_restarts_recovery_after_a_second_gap() {
    let bank = Bank::new();
    let span = (bank.sizes[1] / 2) as u64;
    let fixture = fixture(
        &bank,
        vec![
            bank.longs(3),
            bank.longs(2),
            bank.longs(2),
            bank.longs(2),
            bank.longs(3),
            bank.longs(2),
        ],
        End::Audio(1),
        None,
    );
    let intact = full(&fixture);
    for crc in [false, true] {
        for unknown in [&[][..], &[2][..]] {
            let bytes = damage(&fixture, &[1, 3], unknown, crc);
            let mut ranges = vec![(0, fixture.page_ends[0])];
            if unknown.is_empty() {
                ranges.push((fixture.page_ends[1] + span, fixture.page_ends[2]));
            }
            ranges.push((fixture.page_ends[3] + span, fixture.end));
            assert_timed_ranges(&mut open(&bytes), &intact, &ranges);
        }
    }
}

#[test]
fn timed_and_sequential_policies_require_a_seek_between_them() {
    let bank = Bank::new();
    let fixture = fixture(
        &bank,
        vec![bank.longs(3), bank.longs(3)],
        End::Audio(1),
        None,
    );
    let intact = full(&fixture);
    let mut reader = open(&fixture.bytes);
    assert!(reader.read_packet(|_| {}).unwrap());
    assert!(matches!(
        reader.read_packet_timed(|_| {}),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(reader.read_packet(|_| {}), Err(Error::Failed)));
    assert!(reader.try_seek(0).unwrap());
    assert_timed_ranges(&mut reader, &intact, &[(0, fixture.end)]);
    assert!(matches!(reader.read_packet(|_| {}), Err(Error::Invalid(_))));
    assert!(reader.try_seek(1).unwrap());
    for (got, expected) in window(&mut reader, 32).iter().zip(&intact) {
        assert_eq!(got, &expected[1..33]);
    }
}
