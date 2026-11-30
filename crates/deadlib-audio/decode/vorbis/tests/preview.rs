mod support;
use codec::*;
use deadlib_audio_decode_ogg as ogg;
use deadlib_audio_decode_vorbis as codec;
#[path = "support/eos_vectors.rs"]
#[allow(dead_code)]
mod vectors;
use std::io::Cursor;

struct Fixture {
    bytes: Vec<u8>,
    ends: Vec<u64>,
    priming: u64,
    rate: f64,
    first_audio_page: usize,
}

fn append_packet(lacing: &mut Vec<u8>, body: &mut Vec<u8>, packet: &[u8]) {
    lacing.extend(std::iter::repeat_n(255, packet.len() / 255));
    lacing.push((packet.len() % 255) as u8);
    body.extend_from_slice(packet);
}

fn fixture(continued: bool, single_survivor: bool) -> Fixture {
    let packets = vectors::packets(vectors::FILES[0]);
    let identification = Identification::parse(&packets[0]).unwrap();
    let setup = Setup::parse(&packets[2], &identification, &Limits::default()).unwrap();
    let mut decoder = PacketDecoder::new(setup).unwrap();
    let mut ends = Vec::new();
    let mut priming = 0;
    let mut audio: Vec<_> = packets[3..].iter().cycle().take(24).cloned().collect();
    for (number, packet) in audio.iter().enumerate() {
        let block = decoder.decode(packet).unwrap().unwrap();
        if number == 0 {
            priming = (block.block_size / 2) as u64;
        }
        ends.push(block.start_frame + block.frames as u64);
    }
    if continued {
        // Move this packet's first full lacing segment onto the preceding
        // page. Losing that page makes its completion unavailable to capture.
        let length = audio[8].len().max(300);
        audio[8].resize(length, 0);
    }
    let mut writer = ogg::PacketWriter::new(Vec::new(), 947);
    for header in &packets[..3] {
        writer.write_packet(header, 0, false).unwrap();
    }
    writer.flush_page().unwrap();
    let mut bytes = writer.into_inner();
    let initial_pages = pages(&bytes);
    let (page, _) = ogg::Page::parse(&initial_pages.last().unwrap().1).unwrap();
    let mut header = page.header();
    header.sequence = header.sequence.wrapping_add(1);
    let groups = if single_survivor {
        [0..4, 4..8, 8..9, 9..16, 16..20, 20..24]
    } else {
        [0..4, 4..8, 8..12, 12..16, 16..20, 20..24]
    };
    // Discarded non-audio packets make the file large enough to exercise the
    // bounded prefix/tail probe without synthesizing thousands of audio blocks.
    let padding = vec![1; 32 * 1024];
    for (number, group) in groups.into_iter().enumerate() {
        let mut lacing = Vec::new();
        let mut body = Vec::new();
        if continued && number == 2 {
            append_packet(&mut lacing, &mut body, &audio[8][255..]);
        }
        for packet in group.clone() {
            if !(continued && packet == 8) {
                append_packet(&mut lacing, &mut body, &audio[packet]);
            }
        }
        append_packet(&mut lacing, &mut body, &padding);
        if continued && number == 1 {
            lacing.push(255);
            body.extend_from_slice(&audio[8][..255]);
        }
        header.flags = if continued && number == 2 {
            ogg::CONTINUED
        } else {
            0
        } | if number == 5 { ogg::EOS } else { 0 };
        header.granule_position = ends[group.end - 1];
        bytes.extend(ogg::encode_page(header, &lacing, &body).unwrap());
        header.sequence = header.sequence.wrapping_add(1);
    }
    assert!(bytes.len() > 2 * ogg::MAX_PAGE_SIZE);
    Fixture {
        bytes,
        ends,
        priming,
        rate: f64::from(identification.sample_rate),
        first_audio_page: initial_pages.len(),
    }
}

fn pages(bytes: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut reader = ogg::PageReader::new(bytes);
    let mut result = Vec::new();
    while let Some(page) = reader.next_page().unwrap() {
        result.push((page.offset as usize, page.page.bytes().to_vec()));
    }
    result
}

fn damage(bytes: &[u8], lost: usize, crc: bool) -> Vec<u8> {
    let layout = pages(bytes);
    let mut result = Vec::new();
    for (number, (_, page)) in layout.into_iter().enumerate() {
        if number == lost {
            if crc {
                let mut page = page;
                page[22] ^= 1;
                result.extend(page);
            }
        } else {
            result.extend(page);
        }
    }
    result
}

fn preview(bytes: &[u8], fixture: &Fixture, target: u64) -> Result<Option<Option<f64>>, Error> {
    // The public preview clock includes the demuxer's initial priming packet.
    let seconds = (target as f64 + fixture.priming as f64 - 0.25) / fixture.rate;
    VorbisIndex::probe_preview_start(&mut Cursor::new(bytes), seconds, SeekOptions::default())
}

#[test]
fn damaged_preview_selects_after_resolving_surviving_packet_clocks() {
    for (continued, single_survivor) in [(false, false), (true, false), (false, true)] {
        let fixture = fixture(continued, single_survivor);
        let first = 8 + usize::from(continued);
        let earliest = fixture.ends[first];
        for crc in [false, true] {
            let damaged = damage(&fixture.bytes, fixture.first_audio_page + 1, crc);
            for target in [
                fixture.ends[3],
                (fixture.ends[3] + fixture.ends[7]) / 2,
                earliest - 1,
                earliest,
                earliest + 1,
                fixture.ends[10] - 1,
                fixture.ends[11] - 1,
                fixture.ends[11],
            ] {
                let boundary = fixture.ends[first..]
                    .iter()
                    .copied()
                    .find(|&start| start >= target)
                    .unwrap();
                assert_eq!(
                    preview(&damaged, &fixture, target).unwrap(),
                    Some(Some((boundary + fixture.priming) as f64 / fixture.rate)),
                    "continued={continued} single={single_survivor} crc={crc} target={target}"
                );
                let clean = fixture
                    .ends
                    .iter()
                    .copied()
                    .find(|&start| start >= target)
                    .unwrap();
                assert_eq!(
                    preview(&fixture.bytes, &fixture, target).unwrap(),
                    Some(Some((clean + fixture.priming) as f64 / fixture.rate)),
                    "clean target={target}"
                );
            }
        }
    }
}

#[test]
fn preview_does_not_infer_packet_starts_from_eos_after_a_hole() {
    let fixture = fixture(false, false);
    for crc in [false, true] {
        let damaged = damage(&fixture.bytes, fixture.first_audio_page + 4, crc);
        for target in [fixture.ends[15], fixture.ends[19], fixture.ends[22] - 1] {
            assert_eq!(preview(&damaged, &fixture, target).unwrap(), Some(None));
        }
    }
}

#[test]
fn preview_gap_requires_forward_page_sequence() {
    let fixture = fixture(false, false);
    let lost = fixture.first_audio_page + 1;
    let mut damaged = Vec::new();
    for (number, (_, bytes)) in pages(&fixture.bytes).into_iter().enumerate() {
        if number == lost {
            continue;
        }
        let (page, _) = ogg::Page::parse(&bytes).unwrap();
        let mut header = page.header();
        if number == lost + 1 {
            header.sequence = header.sequence.wrapping_sub(2);
        }
        damaged.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    assert!(matches!(
        preview(&damaged, &fixture, fixture.ends[3]),
        Err(Error::Container(ogg::Error::Sequence { .. }))
    ));
}

#[test]
fn recovered_preview_boundary_cannot_exceed_verified_end() {
    let fixture = fixture(false, false);
    let lost = fixture.first_audio_page + 1;
    let mut damaged = Vec::new();
    for (number, (_, bytes)) in pages(&fixture.bytes).into_iter().enumerate() {
        if number == lost {
            continue;
        }
        let (page, _) = ogg::Page::parse(&bytes).unwrap();
        let mut header = page.header();
        if number == lost + 1 {
            header.granule_position = u64::MAX - 1;
        }
        damaged.extend(ogg::encode_page(header, page.lacing(), page.body()).unwrap());
    }
    assert_eq!(preview(&damaged, &fixture, fixture.ends[3]).unwrap(), None);
}
