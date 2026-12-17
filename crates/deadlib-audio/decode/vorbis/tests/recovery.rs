mod support;
use codec::*;
use deadlib_audio_decode_ogg as ogg;
use deadlib_audio_decode_vorbis as codec;
#[path = "support/eos_vectors.rs"]
#[allow(dead_code)]
mod vectors;
use std::io::{self, Cursor, Read, Seek, SeekFrom};

fn fixture(fixture: usize, tail: vectors::Tail) -> Vec<u8> {
    let (_, ends) = vectors::raw(vectors::FILES[fixture]);
    vectors::Config {
        fixture,
        group: 1,
        tail,
        count: usize::MAX,
        end: *ends.last().unwrap(),
    }
    .bytes()
}

fn pages(bytes: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut reader = ogg::PageReader::new(bytes);
    let mut result = Vec::new();
    while let Some(page) = reader.next_page().unwrap() {
        result.push((page.offset as usize, page.page.bytes().to_vec()));
    }
    result
}

fn decode(bytes: &[u8], options: OggOptions) -> (Vec<Vec<f32>>, StreamEnd) {
    let mut output = Vec::new();
    let mut end = None;
    decode_reader(bytes, options, |event| match event {
        OggEvent::StreamStart(info) => {
            output = vec![Vec::new(); info.identification.channels as usize];
        }
        OggEvent::Pcm(block) => {
            for (output, plane) in output.iter_mut().zip(block.pcm.planes()) {
                output.extend_from_slice(plane);
            }
        }
        OggEvent::StreamEnd(value) => end = Some(value),
        _ => {}
    })
    .unwrap();
    (output, end.unwrap())
}

fn suffix<R: Read + Seek>(reader: &mut OggLinearReader<R>, expected: &[Vec<f32>], target: u64) {
    assert!(reader.try_seek(target).unwrap());
    let mut position = target.min(expected[0].len() as u64) as usize;
    let end = reader.selected().end;
    let mut endings = 0;
    while reader
        .read_packet(|event| match event {
            OggEvent::Pcm(block) => {
                assert_eq!(block.start_frame as usize, position);
                assert_eq!(
                    block.start_granule,
                    end.emitted_start_granule + position as u64
                );
                for (expected, actual) in expected.iter().zip(block.pcm.planes()) {
                    assert_eq!(&expected[position..position + block.pcm.frames], actual);
                }
                position += block.pcm.frames;
            }
            OggEvent::StreamEnd(actual) => {
                assert_eq!(actual, end);
                endings += 1;
            }
            _ => {}
        })
        .unwrap()
    {}
    assert_eq!(position, expected[0].len());
    assert_eq!(endings, usize::from(target < end.emitted_frames));
    assert!(!reader.read_packet(|_| panic!("event after EOF")).unwrap());
}

#[test]
fn vlc_rounded_page_keeps_pcm_and_exact_seek_anchors() {
    // Mr. Electron rounds up, Din Don Dan rounds down. Both have an empty EOS.
    for (origin, rounded) in [(63, 64), (64, 63)] {
        check_vlc_rounded_page(origin, rounded);
    }
}

fn check_vlc_rounded_page(origin: u64, rounded: u64) {
    // Use the bundled stereo packets. Padding forces the sparse path.
    let (packets, ends) = vectors::raw(vectors::FILES[0]);
    let make = |encoder: &[u8], page_offset: u64| {
        let mut writer = ogg::PacketWriter::with_options(
            Vec::new(),
            947,
            ogg::WriteOptions {
                target_page_body: 60_000,
            },
        );
        let comment = Comments {
            vendor: b"test",
            comments: vec![encoder],
        }
        .encode(&Limits::default())
        .unwrap();
        for header in [&packets[0], &comment, &packets[2]] {
            writer.write_packet(header, 0, false).unwrap();
        }
        writer.flush_page().unwrap();
        let padding = vec![1; 32 * 1024];
        for (i, &end) in ends.iter().enumerate() {
            if i != 0 {
                writer.write_packet(&padding, 0, false).unwrap();
            }
            let gp = end + if i == 2 { page_offset } else { origin };
            writer.write_packet(&packets[3 + i], gp, false).unwrap();
            if i != 0 {
                writer.flush_page().unwrap();
            }
        }
        writer
            .write_packet(&[], ends.last().unwrap() + origin, true)
            .unwrap();
        writer.into_inner()
    };
    let options = SeekOptions {
        allow_initial_page_offset: true,
        ..SeekOptions::default()
    };
    let vlc = b"ENCODER=VLC media player";
    let bytes = make(vlc, rounded);
    for bad in [
        make(vlc, origin - 2),
        make(vlc, origin + 2),
        make(b"ENCODER=other", rounded),
    ] {
        assert!(VorbisIndex::read(&mut Cursor::new(bad), options).is_err());
    }
    let clean = fixture(0, vectors::Tail::Audio);
    let (expected, _) = decode(&clean, OggOptions::default());
    let mut indexed = OggSeekReader::with_options(Cursor::new(&bytes), options).unwrap();
    let mut linear = OggLinearReader::try_open(Cursor::new(&bytes), options)
        .ok()
        .unwrap();
    assert_eq!(indexed.selected().end, linear.selected().end);
    assert_eq!(linear.selected().end.emitted_start_granule, origin);
    while indexed.read_next(|_| {}).unwrap() {}
    while linear.read_packet_timed(|_| {}).unwrap() {}
    assert_eq!(linear.position(), expected[0].len() as u64);

    let priming = indexed.selected().priming_frames();
    let rate = f64::from(indexed.selected().info.identification.sample_rate);
    for target in [ends[2] - 1, ends[2], ends[2] + 1] {
        suffix(&mut linear, &expected, target);
        let seconds = (target as f64 + priming as f64 - 0.25) / rate;
        let boundary = if target > ends[2] { ends[3] } else { ends[2] };
        assert_eq!(
            VorbisIndex::probe_preview_start(&mut Cursor::new(&bytes), seconds, options).unwrap(),
            Some(Some((boundary + priming) as f64 / rate))
        );
    }
}

#[test]
fn missing_nil_eos_preserves_complete_pcm_duration_and_repeated_seeks() {
    for fixture_id in 0..vectors::FILES.len() {
        let complete = fixture(fixture_id, vectors::Tail::Nil);
        let expected = decode(&complete, OggOptions::default());
        let layout = pages(&complete);
        let prefix = &complete[..layout.last().unwrap().0];
        assert!(OggSeekReader::new(Cursor::new(prefix)).is_err());
        assert!(ogg::OggIndex::read(prefix, ogg::IndexOptions::default()).is_err());
        assert!(decode_reader(prefix, OggOptions::default(), |_| {}).is_err());
        let options = SeekOptions::default();
        let mut reader = OggLinearReader::try_open_recovering(Cursor::new(prefix), options)
            .map_err(|(_, error)| error)
            .unwrap();
        assert_eq!(
            VorbisIndex::probe_recovered_duration(&mut Cursor::new(prefix), options).unwrap(),
            (
                expected.1.frames,
                reader.selected().info.identification.sample_rate
            )
        );
        assert_eq!(reader.selected().end, expected.1);
        for target in [
            0,
            1,
            expected.1.frames / 2,
            expected.1.frames - 1,
            expected.1.frames,
            expected.1.frames + 100,
            0,
        ] {
            suffix(&mut reader, &expected.0, target);
        }
    }
}

#[test]
fn complete_streams_keep_normal_eos_trimming_and_seek_pcm() {
    for bytes in vectors::FILES {
        let expected = decode(bytes, OggOptions::default());
        let mut reader =
            OggLinearReader::try_open_recovering(Cursor::new(*bytes), SeekOptions::default())
                .map_err(|(_, error)| error)
                .unwrap();
        assert_eq!(reader.selected().end, expected.1);
        for target in [0, expected.1.frames / 2, expected.1.frames - 1, 0] {
            suffix(&mut reader, &expected.0, target);
        }
    }
}

#[test]
fn truncated_final_header_lacing_and_payload_keep_only_verified_pages() {
    let complete = fixture(0, vectors::Tail::Audio);
    let expected = decode(&complete, OggOptions::default());
    let layout = pages(&complete);
    let (offset, final_bytes) = layout.last().unwrap();
    let (previous, _) = ogg::Page::parse(&layout[layout.len() - 2].1).unwrap();
    let frames = previous.header().granule_position;
    let expected: Vec<_> = expected
        .0
        .into_iter()
        .map(|mut p| {
            p.truncate(frames as usize);
            p
        })
        .collect();
    let header = 27 + usize::from(final_bytes[26]);
    for kept in [
        0,
        1,
        4,
        5,
        6,
        18,
        22,
        26,
        header - 1,
        header,
        final_bytes.len() - 1,
    ] {
        let prefix = &complete[..offset + kept];
        let mut reader =
            OggLinearReader::try_open_recovering(Cursor::new(prefix), SeekOptions::default())
                .map_err(|(_, error)| error)
                .unwrap();
        assert_eq!(reader.selected().end.emitted_frames, frames);
        suffix(&mut reader, &expected, 0);
        suffix(&mut reader, &expected, frames - 1);
    }
}

#[test]
fn unfinished_packet_on_a_verified_final_page_is_not_emitted() {
    let complete = fixture(0, vectors::Tail::Nil);
    let expected = decode(&complete, OggOptions::default());
    let layout = pages(&complete);
    let prefix_end = layout.last().unwrap().0;
    let (previous, _) = ogg::Page::parse(&layout[layout.len() - 2].1).unwrap();
    let mut header = previous.header();
    header.sequence = header.sequence.wrapping_add(1);
    header.flags = 0;
    header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
    let fragment = ogg::encode_page(header, &[255], &[0xa5; 255]).unwrap();
    let mut bytes = complete[..prefix_end].to_vec();
    bytes.extend_from_slice(&fragment);
    for truncated_continuation in [false, true] {
        let mut bytes = bytes.clone();
        if truncated_continuation {
            header.sequence = header.sequence.wrapping_add(1);
            header.flags = ogg::CONTINUED | ogg::EOS;
            header.granule_position = expected.1.end_granule;
            let last = ogg::encode_page(header, &[1], &[0]).unwrap();
            bytes.extend_from_slice(&last[..last.len() - 1]);
        }
        let mut reader =
            OggLinearReader::try_open_recovering(Cursor::new(&bytes), SeekOptions::default())
                .map_err(|(_, error)| error)
                .unwrap();
        assert_eq!(reader.selected().end, expected.1);
        suffix(&mut reader, &expected.0, 0);
        suffix(&mut reader, &expected.0, expected.1.frames - 1);
    }
}

#[test]
fn explicit_missing_granules_work_without_any_sparse_audio_anchor() {
    let complete = fixture(0, vectors::Tail::Nil);
    let expected = decode(&complete, OggOptions::default());
    let layout = pages(&complete);
    let (_, ends) = vectors::raw(vectors::FILES[0]);
    let audio_start = layout.len() - ends.len() - 1;
    let mut unknown = Vec::new();
    for (index, (_, bytes)) in layout.iter().enumerate() {
        let (page, _) = ogg::Page::parse(bytes).unwrap();
        let mut header = page.header();
        if index >= audio_start {
            header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
        }
        unknown.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    let unknown_layout = pages(&unknown);
    for bytes in [&unknown[..], &unknown[..unknown_layout.last().unwrap().0]] {
        assert!(
            OggLinearReader::try_open_recovering(Cursor::new(bytes), SeekOptions::default(),)
                .is_err()
        );
        let options = SeekOptions {
            allow_missing_completed_granules: true,
            ..SeekOptions::default()
        };
        let mut reader = OggLinearReader::try_open_recovering(Cursor::new(bytes), options)
            .map_err(|(_, error)| error)
            .unwrap();
        assert_eq!(reader.selected().end, expected.1);
        assert_eq!(
            VorbisIndex::probe_recovered_duration(&mut Cursor::new(bytes), options)
                .unwrap()
                .0,
            expected.1.frames
        );
        for target in [expected.1.frames - 1, 1, expected.1.frames / 2, 0] {
            suffix(&mut reader, &expected.0, target);
        }
    }
}

#[test]
fn recovery_keeps_crc_structure_timing_limits_and_io_failures() {
    let complete = fixture(0, vectors::Tail::Nil);
    let layout = pages(&complete);
    let prefix_end = layout.last().unwrap().0;
    let mut bad_crc = complete[..prefix_end].to_vec();
    bad_crc[layout[1].0 + 22] ^= 1;
    let mut bad_sequence = Vec::new();
    for (index, (_, bytes)) in layout.iter().enumerate() {
        let (page, _) = ogg::Page::parse(bytes).unwrap();
        let mut header = page.header();
        if index == layout.len() - 2 {
            header.sequence = header.sequence.wrapping_sub(1);
        }
        bad_sequence.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    let mut junk = complete[..prefix_end].to_vec();
    junk.extend_from_slice(b"bad");
    for bytes in [&bad_crc, &bad_sequence, &junk] {
        assert!(
            OggLinearReader::try_open_recovering(Cursor::new(bytes), SeekOptions::default())
                .is_err()
        );
    }
    for end in [0, 1, 27, layout[1].0] {
        assert!(
            OggLinearReader::try_open_recovering(
                Cursor::new(&complete[..end]),
                SeekOptions::default()
            )
            .is_err()
        );
    }
    let (_, ends) = vectors::raw(vectors::FILES[0]);
    let trimmed = vectors::Config {
        fixture: 0,
        group: 1,
        tail: vectors::Tail::Audio,
        count: usize::MAX,
        end: ends.last().unwrap() - 1,
    }
    .bytes();
    let mut flag_cleared = Vec::new();
    for (_, bytes) in pages(&trimmed) {
        let (page, _) = ogg::Page::parse(&bytes).unwrap();
        let mut header = page.header();
        header.flags &= !ogg::EOS;
        flag_cleared.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    assert!(
        OggLinearReader::try_open_recovering(Cursor::new(&flag_cleared), SeekOptions::default())
            .is_err()
    );
    assert!(matches!(
        VorbisIndex::probe_recovered_duration(
            &mut Cursor::new(&complete),
            SeekOptions {
                max_index_pages: 0,
                ..SeekOptions::default()
            }
        ),
        Err(Error::LimitExceeded("index pages"))
    ));
    struct Fault(Cursor<Vec<u8>>);
    impl Read for Fault {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.0.position() == self.0.get_ref().len() as u64 {
                return Err(io::Error::other("injected transport failure"));
            }
            self.0.read(out)
        }
    }
    impl Seek for Fault {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            self.0.seek(from)
        }
    }
    let Err((_, error)) = OggLinearReader::try_open_recovering(
        Fault(Cursor::new(complete[..prefix_end].to_vec())),
        SeekOptions::default(),
    ) else {
        panic!("IO failure became EOF")
    };
    assert!(matches!(error, Error::Container(ogg::Error::Io(message))
        if message == "injected transport failure"));
}

#[test]
fn page_holes_preserve_overlap_and_unknown_tail_does_not_invent_lost_duration() {
    let complete = fixture(0, vectors::Tail::Nil);
    let original = decode(&complete, OggOptions::default());
    let layout = pages(&complete);
    let packets = vectors::packets(&complete);
    let audio_start = layout.len() - (packets.len() - 3) - 1;
    let lost_packet = 2;
    let lost_page = audio_start + lost_packet;
    assert!(layout.len() > lost_page + 3);
    let identification = Identification::parse(&packets[0]).unwrap();
    let setup = Setup::parse(&packets[2], &identification, &Limits::default()).unwrap();
    let mut decoder = PacketDecoder::new(setup).unwrap();
    let mut expected = vec![Vec::new(); identification.channels as usize];
    for (number, packet) in packets[3..].iter().enumerate() {
        if number == lost_packet {
            continue;
        }
        if let Some(block) = decoder.decode(packet).unwrap() {
            for (output, plane) in expected.iter_mut().zip(block.planes()) {
                output.extend_from_slice(plane);
            }
        }
    }
    assert!(expected[0].len() < original.1.frames as usize);
    for crc_loss in [false, true] {
        for later_anchor in [false, true] {
            for keep_eos in [false, true] {
                let mut bytes = Vec::new();
                for (index, (_, original_page)) in layout.iter().enumerate() {
                    if index == layout.len() - 1 && !keep_eos {
                        break;
                    }
                    if index == lost_page {
                        if crc_loss {
                            let mut corrupt = original_page.clone();
                            corrupt[22] ^= 1;
                            bytes.extend_from_slice(&corrupt);
                        }
                        continue;
                    }
                    let (page, _) = ogg::Page::parse(original_page).unwrap();
                    let mut header = page.header();
                    if index > lost_page && (!later_anchor || index == lost_page + 1) {
                        header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
                    }
                    bytes.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
                }
                let options = SeekOptions {
                    allow_missing_completed_granules: true,
                    ..SeekOptions::default()
                };
                let mut reader = OggLinearReader::try_open_recovering(Cursor::new(&bytes), options)
                    .map_err(|(_, error)| error)
                    .unwrap();
                let duration = if later_anchor {
                    original.1.frames
                } else {
                    expected[0].len() as u64
                };
                assert_eq!(reader.selected().end.frames, duration);
                assert_eq!(
                    VorbisIndex::probe_recovered_duration(&mut Cursor::new(&bytes), options)
                        .unwrap()
                        .0,
                    duration
                );
                for _ in 0..2 {
                    assert!(reader.try_seek(0).unwrap());
                    let mut actual = vec![Vec::new(); identification.channels as usize];
                    while reader
                        .read_packet(|event| {
                            if let OggEvent::Pcm(block) = event {
                                for (output, plane) in actual.iter_mut().zip(block.pcm.planes()) {
                                    output.extend_from_slice(plane);
                                }
                            }
                        })
                        .unwrap()
                    {}
                    assert_eq!(actual, expected);
                }
            }
        }
    }
}

#[test]
fn crc_recovery_scans_false_captures_before_later_verified_audio() {
    use std::{cell::Cell, rc::Rc};
    struct Fenced {
        source: Cursor<Vec<u8>>,
        fence: Rc<Cell<Option<u64>>>,
    }
    impl Read for Fenced {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self
                .fence
                .get()
                .is_some_and(|end| self.source.position() >= end)
            {
                return Err(io::Error::other("resync read beyond verified terminal"));
            }
            self.source.read(out)
        }
    }
    impl Seek for Fenced {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            self.source.seek(from)
        }
    }
    fn collect<R: Read + Seek>(mut reader: OggLinearReader<R>) -> (Vec<Vec<f32>>, StreamEnd) {
        let end = reader.selected().end;
        let mut output = vec![Vec::new(); reader.selected().info.identification.channels as usize];
        while reader
            .read_packet(|event| {
                if let OggEvent::Pcm(block) = event {
                    for (output, plane) in output.iter_mut().zip(block.pcm.planes()) {
                        output.extend_from_slice(plane);
                    }
                }
            })
            .unwrap()
        {}
        (output, end)
    }
    let complete = fixture(0, vectors::Tail::Nil);
    let layout = pages(&complete);
    let (_, ends) = vectors::raw(vectors::FILES[0]);
    let lost = layout.len() - ends.len() - 1 + 2;
    assert!(lost + 2 < layout.len());
    let dropped: Vec<_> = layout
        .iter()
        .enumerate()
        .filter(|&(index, _)| index != lost)
        .flat_map(|(_, (_, page))| page.iter().copied())
        .collect();
    let expected = collect(
        OggLinearReader::try_open_recovering(Cursor::new(&dropped), SeekOptions::default())
            .map_err(|(_, error)| error)
            .unwrap(),
    );
    for version in [0, 1] {
        let (page, _) = ogg::Page::parse(&layout[lost].1).unwrap();
        let mut payload = vec![0; 600];
        let fake = 32;
        payload[fake..fake + 4].copy_from_slice(b"OggS");
        payload[fake + 4] = version;
        payload[fake + 26] = 255;
        payload[fake + 27..fake + 27 + 255].fill(255);
        let mut corrupt = ogg::encode_page(page.header(), &[255, 255, 90], &payload).unwrap();
        corrupt[22] ^= 1;
        let mut bytes = Vec::new();
        for (index, (_, original)) in layout.iter().enumerate() {
            bytes.extend_from_slice(if index == lost { &corrupt } else { original });
        }
        assert!(bytes.len() < ogg::MAX_PAGE_SIZE);
        let fence = Rc::new(Cell::new(None));
        let reader = OggLinearReader::try_open_recovering(
            Fenced {
                source: Cursor::new(bytes.clone()),
                fence: fence.clone(),
            },
            SeekOptions::default(),
        )
        .map_err(|(_, error)| error)
        .unwrap();
        fence.set(Some(bytes.len() as u64));
        assert_eq!(collect(reader), expected);
    }
    // At an established boundary a bad version is a structural error, even
    // with a valid CRC. It does not activate the CRC-only resynchronizer.
    let mut invalid_page = layout[lost].1.clone();
    invalid_page[4] = 1;
    invalid_page[22..26].fill(0);
    let crc = ogg::crc32(&invalid_page);
    invalid_page[22..26].copy_from_slice(&crc.to_le_bytes());
    let mut invalid = Vec::new();
    for (index, (_, original)) in layout.iter().enumerate() {
        invalid.extend_from_slice(if index == lost {
            &invalid_page
        } else {
            original
        });
    }
    assert!(
        OggLinearReader::try_open_recovering(Cursor::new(&invalid), SeekOptions::default())
            .is_err()
    );
}

// Reuse real packet payloads in enough short pages to locate independent holes
// and surviving overlap without requiring external song fixtures.
fn seek_fixture() -> (Vec<u8>, Vec<u64>) {
    let packets = vectors::packets(vectors::FILES[0]);
    let identification = Identification::parse(&packets[0]).unwrap();
    let setup = Setup::parse(&packets[2], &identification, &Limits::default()).unwrap();
    let mut decoder = PacketDecoder::new(setup).unwrap();
    let mut writer = ogg::PacketWriter::new(Vec::new(), 947);
    for header in &packets[..3] {
        writer.write_packet(header, 0, false).unwrap();
    }
    writer.flush_page().unwrap();
    let mut ends = Vec::new();
    for (number, packet) in packets[3..].iter().cycle().take(24).enumerate() {
        let block = decoder.decode(packet).unwrap().unwrap();
        let end = block.start_frame + block.frames as u64;
        ends.push(end);
        writer.write_packet(packet, end, number == 23).unwrap();
        if (number + 1).is_multiple_of(4) {
            writer.flush_page().unwrap();
        }
    }
    (writer.into_inner(), ends)
}

fn recovered_seek_suffix(
    reader: &mut OggLinearReader<Cursor<&[u8]>>,
    expected: &[Vec<f32>],
    target: u64,
    effective: u64,
) {
    assert!(reader.try_seek(target).unwrap());
    assert_eq!(reader.position(), effective, "seek target {target}");
    let mut at = effective as usize;
    while reader
        .read_packet(|event| {
            if let OggEvent::Pcm(block) = event {
                assert_eq!(block.start_frame as usize, at);
                assert_eq!(block.start_granule as usize, at);
                for (expected, actual) in expected.iter().zip(block.pcm.planes()) {
                    assert_eq!(&expected[at..at + block.pcm.frames], actual);
                }
                at += block.pcm.frames;
            }
        })
        .unwrap()
    {}
    assert_eq!(at, expected[0].len());
    assert_eq!(reader.position() as usize, at);
}

#[test]
fn recovered_seeks_anchor_before_trimming_first_surviving_page() {
    let (complete, ends) = seek_fixture();
    let expected = decode(&complete, OggOptions::default()).0;
    let layout = pages(&complete);
    let audio_start = layout.len() - 6;
    let lost = audio_start + 1;
    let earliest = ends[8];
    let upper = ends[11];
    for crc_loss in [false, true] {
        for unknown_prefix in [false, true] {
            for unknown_survivor in [false, true] {
                let mut bytes = Vec::new();
                for (index, (_, original)) in layout.iter().enumerate() {
                    if index == lost {
                        if crc_loss {
                            let mut corrupt = original.clone();
                            corrupt[22] ^= 1;
                            bytes.extend_from_slice(&corrupt);
                        }
                        continue;
                    }
                    let (page, _) = ogg::Page::parse(original).unwrap();
                    let mut header = page.header();
                    if (unknown_prefix && index >= audio_start && index < lost)
                        || (unknown_survivor && index == lost + 1)
                    {
                        header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
                    }
                    bytes.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
                }
                let mut reader = OggLinearReader::try_open_recovering(
                    Cursor::new(bytes.as_slice()),
                    SeekOptions {
                        allow_missing_completed_granules: true,
                        ..SeekOptions::default()
                    },
                )
                .map_err(|(_, error)| error)
                .unwrap();
                for target in [
                    (ends[3] + ends[7]) / 2,
                    earliest - 1,
                    (earliest + upper) / 2,
                    upper - 1,
                    upper,
                    upper + 1,
                    earliest - 1,
                ] {
                    recovered_seek_suffix(&mut reader, &expected, target, target.max(earliest));
                }
            }
        }
    }
}

#[test]
fn recovered_seek_restarts_preroll_after_another_unanchored_hole() {
    let (complete, ends) = seek_fixture();
    let expected = decode(&complete, OggOptions::default()).0;
    let layout = pages(&complete);
    let audio_start = layout.len() - 6;
    let mut bytes = Vec::new();
    for (index, (_, original)) in layout.iter().enumerate() {
        if [audio_start + 1, audio_start + 3].contains(&index) {
            continue;
        }
        let (page, _) = ogg::Page::parse(original).unwrap();
        let mut header = page.header();
        if index == audio_start + 2 {
            header.granule_position = ogg::UNKNOWN_GRANULE_POSITION;
        }
        bytes.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    let mut reader = OggLinearReader::try_open_recovering(
        Cursor::new(bytes.as_slice()),
        SeekOptions {
            allow_missing_completed_granules: true,
            ..SeekOptions::default()
        },
    )
    .map_err(|(_, error)| error)
    .unwrap();
    let earliest = ends[16];
    for target in [
        (ends[3] + ends[7]) / 2,
        ends[10],
        earliest - 1,
        ends[19] - 1,
    ] {
        recovered_seek_suffix(&mut reader, &expected, target, target.max(earliest));
    }
}

#[test]
fn recovered_playback_and_seeks_never_read_past_verified_terminal_page() {
    use std::{cell::Cell, rc::Rc};
    struct Fenced {
        source: Cursor<Vec<u8>>,
        fence: Rc<Cell<Option<u64>>>,
        interrupt: bool,
    }
    impl Read for Fenced {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self
                .fence
                .get()
                .is_some_and(|end| self.source.position() >= end)
            {
                return Err(io::Error::other("read beyond verified prefix"));
            }
            let limit = out.len().min(17);
            self.source.read(&mut out[..limit])
        }
    }
    impl Seek for Fenced {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            self.source.seek(from)
        }
    }
    let complete = fixture(0, vectors::Tail::Nil);
    let expected = decode(&complete, OggOptions::default());
    let prefix_end = pages(&complete).last().unwrap().0;
    let fence = Rc::new(Cell::new(None));
    let mut reader = OggLinearReader::try_open_recovering(
        Fenced {
            source: Cursor::new(complete[..prefix_end + 5].to_vec()),
            fence: fence.clone(),
            interrupt: false,
        },
        SeekOptions::default(),
    )
    .map_err(|(_, error)| error)
    .unwrap();
    fence.set(Some(prefix_end as u64));
    for target in [
        0,
        expected.1.frames / 2,
        expected.1.frames - 1,
        expected.1.frames,
        0,
    ] {
        suffix(&mut reader, &expected.0, target);
    }
}
