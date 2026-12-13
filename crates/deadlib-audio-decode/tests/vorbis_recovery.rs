use deadlib_audio_decode::{
    DecodeOptions, Reader, file_length_seconds, open_file, snap_start_forward_to_packet,
};
use deadlib_audio_decode_ogg::{EOS, MAX_PAGE_SIZE, Page, PageHeader, encode_page};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const CREDITS: &str = "music/credits.ogg";
const SRPG10: &str = "music/SRPG10-GameOver.ogg";
const BOOM: &str = "sounds/boom.ogg";
// The pinned libvorbis oracle reports an initial 256-sample synthesis block
// with no returned PCM for each of the four seek fixtures below.
const PREVIEW_PRIMING_FRAMES: u64 = 128;
const SEEK_FIXTURES: [(&str, usize, usize); 4] = [
    (CREDITS, 512 * 1024, 64),
    (SRPG10, 1024 * 1024, 17),
    ("media/openitg/ranking.ogg", 256 * 1024, 47),
    ("media/stepmania-395/training.ogg", 128 * 1024, 8),
];

struct TempOgg(PathBuf);

impl TempOgg {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture = Self(std::env::temp_dir().join(format!(
            "deadsync-vorbis-recovery-{}-{stamp}-{}.ogg",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&fixture.0)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        fixture
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempOgg {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn asset_pages(asset: &str) -> Vec<Vec<u8>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .join(asset);
    let bytes = fs::read(path).unwrap();
    let mut remaining = bytes.as_slice();
    let mut pages = Vec::new();
    while !remaining.is_empty() {
        let (page, length) = Page::parse(remaining).unwrap();
        pages.push(page.bytes().to_vec());
        remaining = &remaining[length..];
    }
    assert!(
        Page::parse(pages.last().unwrap())
            .unwrap()
            .0
            .header()
            .is_eos()
    );
    pages
}

fn edit_header(bytes: &mut Vec<u8>, edit: impl FnOnce(&mut PageHeader)) {
    let (page, length) = Page::parse(bytes).unwrap();
    assert_eq!(length, bytes.len());
    let mut header = page.header();
    edit(&mut header);
    *bytes = encode_page(header, page.lacing(), page.body()).unwrap();
}

fn granule(bytes: &[u8]) -> u64 {
    Page::parse(bytes).unwrap().0.header().granule_position
}

fn offset(pages: &[Vec<u8>], index: usize) -> usize {
    pages[..index].iter().map(Vec::len).sum()
}

// End at a complete packet on an ordinary known-granule page. The unchanged
// granule describes all its overlap PCM, so this adds no artificial end trim.
fn closed_prefix(asset: &str, minimum_bytes: usize) -> Vec<Vec<u8>> {
    let mut pages = asset_pages(asset);
    let last = (4..pages.len() - 1)
        .find(|&index| {
            let page = Page::parse(&pages[index]).unwrap().0;
            offset(&pages, index + 1) >= minimum_bytes
                && page.completed_packets() != 0
                && page.lacing().last() != Some(&255)
                && page.header().granule_position != u64::MAX
        })
        .expect("bundled asset has a usable page boundary");
    pages.truncate(last + 1);
    edit_header(pages.last_mut().unwrap(), |header| header.flags |= EOS);
    pages
}

fn unknown_granule(pages: &mut [Vec<u8>], index: usize) {
    let page = Page::parse(&pages[index]).unwrap().0;
    assert!(page.completed_packets() != 0);
    assert!(!page.header().is_eos());
    edit_header(&mut pages[index], |header| {
        header.granule_position = u64::MAX
    });
}

#[derive(Clone, Copy, Debug)]
enum Damage {
    Checksum,
    Missing,
}

fn damage(mut pages: Vec<Vec<u8>>, index: usize, kind: Damage) -> Vec<u8> {
    assert!(index > 2 && index + 1 < pages.len());
    match kind {
        Damage::Checksum => pages[index][22] ^= 1,
        Damage::Missing => {
            pages.remove(index);
        }
    }
    pages.concat()
}

fn collect(reader: &mut Reader, channels: usize, packet_ends: &mut Vec<u64>) -> Vec<i16> {
    let mut packet = vec![12_345, -12_345];
    let mut output = Vec::new();
    let start = reader.current_frame();
    while reader.read_dec_packet_into(&mut packet).unwrap() {
        assert!(!packet.is_empty(), "successful reads must make progress");
        assert_eq!(packet.len() % channels, 0);
        output.extend_from_slice(&packet);
        assert_eq!(
            reader.current_frame(),
            start + (output.len() / channels) as u64,
            "application cursor counts emitted frames, including after a hole"
        );
        packet_ends.push(reader.current_frame());
    }
    assert!(packet.is_empty(), "EOF clears the caller's packet");
    assert!(!reader.read_dec_packet_into(&mut packet).unwrap());
    output
}

struct Decoded {
    reader: Reader,
    channels: usize,
    rate: u32,
    hint: u64,
    seconds: f32,
    pcm: Vec<i16>,
    packet_ends: Vec<u64>,
}

fn decode(path: &Path) -> Decoded {
    let mut opened = open_file(path, DecodeOptions::default()).unwrap();
    assert!(matches!(&opened.reader, Reader::Ogg(_)));
    assert_eq!(opened.reader.current_frame(), 0);
    let mut packet_ends = Vec::new();
    let pcm = collect(&mut opened.reader, opened.channels, &mut packet_ends);
    Decoded {
        reader: opened.reader,
        channels: opened.channels,
        rate: opened.sample_rate_hz,
        hint: opened.frames_total_hint.unwrap(),
        seconds: file_length_seconds(path, DecodeOptions::default()).unwrap(),
        pcm,
        packet_ends,
    }
}

fn assert_pcm(actual: &[i16], expected: &[i16], context: &str) {
    assert_eq!(actual.len(), expected.len(), "PCM length: {context}");
    if let Some(index) = actual.iter().zip(expected).position(|(a, b)| a != b) {
        panic!(
            "PCM mismatch for {context} at sample {index}: {} != {}",
            actual[index], expected[index]
        );
    }
}

fn read_window(reader: &mut Reader, channels: usize, frames: usize) -> Vec<i16> {
    let start = reader.current_frame();
    let mut output = Vec::new();
    let mut packet = Vec::new();
    let wanted = frames * channels;
    while output.len() < wanted && reader.read_dec_packet_into(&mut packet).unwrap() {
        assert!(!packet.is_empty());
        assert_eq!(packet.len() % channels, 0);
        output.extend_from_slice(&packet);
        assert_eq!(
            reader.current_frame(),
            start + (output.len() / channels) as u64
        );
    }
    output.truncate(wanted);
    output
}

fn seek_window(decoded: &mut Decoded, target: u64) -> Vec<i16> {
    decoded.reader.seek_frame(target).unwrap();
    assert_eq!(decoded.reader.current_frame(), target);
    read_window(&mut decoded.reader, decoded.channels, 512)
}

fn first_decodable_frame(pages: &[Vec<u8>], lost: usize, clean: &Decoded) -> u64 {
    let lost_end = granule(&pages[lost]);
    let continued = Page::parse(&pages[lost + 1])
        .unwrap()
        .0
        .header()
        .is_continued();
    // The first complete surviving packet supplies overlap pre-roll. Its clean
    // end is the next packet's first independently decodable frame. A leading
    // continued packet is unavailable because its beginning was on the lost page.
    clean
        .packet_ends
        .iter()
        .copied()
        .filter(|&end| end > lost_end)
        .nth(usize::from(continued))
        .expect("clean fixture includes surviving complete packets")
}

fn assert_duration(decoded: &Decoded, frames: u64) {
    assert_eq!(decoded.hint, frames);
    assert_eq!(
        decoded.seconds.to_bits(),
        ((frames as f64 / f64::from(decoded.rate)) as f32).to_bits()
    );
}

#[test]
fn nested_eos_in_ignored_chain_keeps_original_duration_and_pcm() {
    use deadlib_audio_decode_ogg::{BOS, PacketWriter};

    let pages = asset_pages(CREDITS);
    let original_bytes = pages.concat();
    // Exercise the adapter's bounded linear opening preference, as well as
    // its bounded duration probe. The physical container is fully valid.
    assert!(original_bytes.len() >= 1024 * 1024);
    let original = TempOgg::new(&original_bytes);
    let expected = decode(original.path());
    assert_duration(&expected, granule(pages.last().unwrap()));

    let mut nested_header = Page::parse(pages.last().unwrap()).unwrap().0.header();
    nested_header.flags = EOS;
    nested_header.sequence = nested_header.sequence.checked_add(1).unwrap();
    nested_header.granule_position = nested_header.granule_position.checked_add(1024).unwrap();
    let nested = encode_page(nested_header, &[1], &[0]).unwrap();
    let foreign_serial = nested_header.serial ^ 0xa5a5_a5a5;

    for separate_eos in [false, true] {
        let mut writer = PacketWriter::new(Vec::new(), foreign_serial);
        if separate_eos {
            writer.write_packet(b"future codec", 0, false).unwrap();
            writer.flush_page().unwrap();
            writer.write_packet(&nested, 0, true).unwrap();
        } else {
            let mut payload = b"future codec".to_vec();
            payload.extend_from_slice(&nested);
            writer.write_packet(&payload, 0, true).unwrap();
        }
        let ignored_chain = writer.into_inner();
        let (first, first_length) = Page::parse(&ignored_chain).unwrap();
        assert!(first.header().is_bos());
        let final_offset = if separate_eos { first_length } else { 0 };
        let (outer, final_length) = Page::parse(&ignored_chain[final_offset..]).unwrap();
        assert_eq!(final_offset + final_length, ignored_chain.len());
        assert_eq!(outer.header().serial, foreign_serial);
        assert_eq!(
            outer.header().flags,
            if separate_eos { EOS } else { BOS | EOS }
        );
        assert!(outer.body().ends_with(&nested));

        // A BOS|EOS outer page competes on shape; a separate foreign EOS page
        // competes on serial. Neither may be hidden by filtering to the nested
        // matching-serial capture, whose checksum and EOF alignment also pass.
        let mut bytes = original_bytes.clone();
        bytes.extend_from_slice(&ignored_chain);
        assert!(bytes.ends_with(&nested));
        let fixture = TempOgg::new(&bytes);
        let context = format!("nested EOS, separate outer EOS={separate_eos}");
        assert_eq!(
            file_length_seconds(fixture.path(), DecodeOptions::default())
                .unwrap()
                .to_bits(),
            expected.seconds.to_bits(),
            "duration used a nested packet body: {context}"
        );
        let actual = decode(fixture.path());
        assert_eq!(actual.channels, expected.channels);
        assert_eq!(actual.rate, expected.rate);
        assert_duration(&actual, expected.hint);
        assert_pcm(&actual.pcm, &expected.pcm, &context);
        assert_eq!(actual.reader.current_frame(), expected.hint);
        // decode/collect also require normal EOF, an emptied caller buffer,
        // and a second successful EOF read after all original PCM is emitted.
    }
}

#[test]
fn missing_or_partial_final_page_retains_verified_pcm_and_exact_seeks() {
    for (asset, pages) in [
        (BOOM, asset_pages(BOOM)),
        (CREDITS, closed_prefix(CREDITS, 256 * 1024)),
    ] {
        let original = TempOgg::new(&pages.concat());
        let expected = decode(original.path());
        let last = pages.len() - 1;
        assert_duration(&expected, granule(&pages[last]));
        assert_eq!(
            (expected.pcm.len() / expected.channels) as u64,
            expected.hint
        );
        let retained_frames = granule(&pages[last - 1]);
        assert!(retained_frames > 0 && retained_frames < expected.hint);
        let prefix = &expected.pcm[..retained_frames as usize * expected.channels];
        let final_start = offset(&pages, last);
        let bytes = pages.concat();
        // A missing page, partial fixed header, partial body and missing last
        // byte must all discard that unverified final page in its entirety.
        for tail_bytes in [0, 13, pages[last].len() / 2, pages[last].len() - 1] {
            let fixture = TempOgg::new(&bytes[..final_start + tail_bytes]);
            let mut actual = decode(fixture.path());
            assert_eq!(actual.channels, expected.channels);
            assert_eq!(actual.rate, expected.rate);
            assert_duration(&actual, retained_frames);
            assert_pcm(&actual.pcm, prefix, asset);
            for target in [
                0,
                1,
                retained_frames / 2,
                retained_frames - 1,
                retained_frames,
            ] {
                let begin = target as usize * actual.channels;
                let end = (begin + 512 * actual.channels).min(prefix.len());
                assert_pcm(
                    &seek_window(&mut actual, target),
                    &prefix[begin..end],
                    asset,
                );
            }
        }
    }
}

#[test]
fn clean_legacy_granules_preserve_pcm_duration_and_unsnapped_preview() {
    let mut pages = asset_pages(BOOM);
    let original = TempOgg::new(&pages.concat());
    let expected = decode(original.path());
    assert_eq!(expected.hint, 17_152);
    assert!(
        snap_start_forward_to_packet(original.path(), 0.1)
            .unwrap()
            .is_some()
    );
    unknown_granule(&mut pages, 2);
    let fixture = TempOgg::new(&pages.concat());
    let mut actual = decode(fixture.path());
    assert_duration(&actual, expected.hint);
    assert_pcm(&actual.pcm, &expected.pcm, "clean legacy");
    assert_eq!(
        snap_start_forward_to_packet(fixture.path(), 0.1).unwrap(),
        None
    );
    for target in [0, 1, 8_000, expected.hint - 1, expected.hint] {
        let begin = target as usize * actual.channels;
        let end = (begin + 512 * actual.channels).min(expected.pcm.len());
        assert_pcm(
            &seek_window(&mut actual, target),
            &expected.pcm[begin..end],
            "legacy seek",
        );
    }
}

#[test]
fn unknown_granules_after_opening_probe_preserve_verified_audio() {
    let mut pages = closed_prefix(CREDITS, 1024 * 1024 + MAX_PAGE_SIZE);
    assert!(offset(&pages, pages.len()) > 1024 * 1024);
    let late = (2..pages.len() - 1)
        .find(|&index| offset(&pages, index) > 64 * 1024)
        .unwrap();
    let before = granule(&pages[late - 1]);
    let after = granule(&pages[late]);
    let original = TempOgg::new(&pages.concat());
    let expected = decode(original.path());
    unknown_granule(&mut pages, late);
    let fixture = TempOgg::new(&pages.concat());
    let mut actual = decode(fixture.path());
    assert_duration(&actual, expected.hint);
    // Unknown timing is not evidence that CRC-verified audio should be dropped.
    assert_pcm(&actual.pcm, &expected.pcm, "late unknown granule");
    assert!(expected.hint >= 2 * u64::from(expected.rate));
    assert!(expected.pcm.len() <= 32 * 1024 * 1024);
    assert!(offset(&pages, pages.len()) <= 16 * 1024 * 1024);
    let cursor = actual.reader.current_frame();
    let parallel = actual.reader.try_load_parallel(DecodeOptions::default());
    if std::thread::available_parallelism().is_ok_and(|count| count.get() > 1) {
        // This is the only parallel-load attempt in this integration test
        // binary, so no other test can hold the loader's shared slot.
        assert!(
            parallel.is_some(),
            "eligible late-granule load uses both halves"
        );
    }
    if let Some(pcm) = parallel {
        assert_pcm(&pcm, &expected.pcm, "late-granule parallel load");
    }
    assert_eq!(actual.reader.current_frame(), cursor);
    for target in [
        before - 1,
        before,
        (before + after) / 2,
        after + 1,
        expected.hint - 1,
    ] {
        let begin = target as usize * actual.channels;
        let end = (begin + 512 * actual.channels).min(expected.pcm.len());
        assert_pcm(
            &seek_window(&mut actual, target),
            &expected.pcm[begin..end],
            "late seek",
        );
    }
}

fn combined_recovery(asset: &str, minimum_bytes: usize, lost: usize, deferred_anchor: bool) {
    let pages = closed_prefix(asset, minimum_bytes);
    if deferred_anchor {
        assert!(offset(&pages, 3) < MAX_PAGE_SIZE);
        assert!(offset(&pages, 4) > MAX_PAGE_SIZE);
    }
    assert!(lost + 4 < pages.len());
    let end = granule(pages.last().unwrap());
    let later = granule(&pages[lost + 3]) + 17;
    assert!(later + 512 < end);
    for kind in [Damage::Checksum, Damage::Missing] {
        let control = TempOgg::new(&damage(pages.clone(), lost, kind));
        let mut expected = decode(control.path());
        assert_duration(&expected, end);
        assert!(((expected.pcm.len() / expected.channels) as u64) < end);
        let mut legacy = pages.clone();
        unknown_granule(&mut legacy, 2);
        // The first surviving page supplies no new landmark either: recovery
        // must remain pending until a subsequent known granule can reanchor it.
        unknown_granule(&mut legacy, lost + 1);
        let fixture = TempOgg::new(&damage(legacy, lost, kind));
        let mut actual = decode(fixture.path());
        assert_eq!(actual.channels, expected.channels);
        assert_eq!(actual.rate, expected.rate);
        assert_duration(&actual, end);
        assert_pcm(&actual.pcm, &expected.pcm, &format!("{asset}/{kind:?}"));
        assert_eq!(
            snap_start_forward_to_packet(fixture.path(), 0.1).unwrap(),
            None
        );
        // Missing audio has no unique sequential slice at a source-clock seek.
        // Compare healthy intervals before and after the hole with the exact
        // same transport damage, then seek backwards after reaching EOF.
        for target in [0, 1, later, end - 1, end, 1] {
            let reference = seek_window(&mut expected, target);
            assert_pcm(
                &seek_window(&mut actual, target),
                &reference,
                "combined seek",
            );
        }
    }
}

#[test]
fn legacy_granules_and_page_damage_preserve_surviving_pcm() {
    combined_recovery(CREDITS, 256 * 1024, 20, false);
}

#[test]
fn legacy_and_damage_recover_when_first_known_anchor_exceeds_probe() {
    combined_recovery(SRPG10, 512 * 1024, 5, true);
}

#[test]
fn missing_eos_after_a_hole_and_unknown_granule_keeps_verified_endpoint() {
    let mut pages = closed_prefix(CREDITS, 256 * 1024);
    let last = pages.len() - 1;
    let end = granule(&pages[last]);
    let later = granule(&pages[23]) + 17;
    let following = asset_pages(CREDITS)[last + 1].clone();
    unknown_granule(&mut pages, 21);
    let control = TempOgg::new(&damage(pages.clone(), 20, Damage::Missing));
    let mut expected = decode(control.path());
    assert_duration(&expected, end);
    assert!(((expected.pcm.len() / expected.channels) as u64) < end);

    // The control's final known granule is an ordinary untrimmed endpoint.
    // Remove only EOS, then optionally append the next page's partial header.
    // The earlier hole and unknown surviving page are identical in both files.
    edit_header(&mut pages[last], |header| header.flags &= !EOS);
    let verified = damage(pages, 20, Damage::Missing);
    for tail_bytes in [0, 13] {
        let mut bytes = verified.clone();
        bytes.extend_from_slice(&following[..tail_bytes]);
        let fixture = TempOgg::new(&bytes);
        let mut actual = decode(fixture.path());
        assert_eq!(actual.channels, expected.channels);
        assert_eq!(actual.rate, expected.rate);
        // Source-clock duration still includes the hole; emitted PCM does not.
        assert_duration(&actual, end);
        assert_pcm(&actual.pcm, &expected.pcm, "missing EOS after a hole");
        for target in [0, 1, later, end - 1, end, 1] {
            let reference = seek_window(&mut expected, target);
            assert_pcm(
                &seek_window(&mut actual, target),
                &reference,
                "missing-EOS recovery seek",
            );
        }
    }
}

#[test]
fn page_damage_keeps_exact_pcm_windows_in_the_first_surviving_page() {
    for (asset, minimum_bytes, lost) in SEEK_FIXTURES {
        let pages = closed_prefix(asset, minimum_bytes);
        assert!(lost + 3 < pages.len());
        let lost_end = granule(&pages[lost]);
        let upper = granule(&pages[lost + 1]);
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        let earliest = first_decodable_frame(&pages, lost, &clean);
        let middle = lost_end + (upper - lost_end) / 2;
        assert!(middle >= earliest && upper - 512 >= earliest);
        assert!(upper + 1025 < clean.hint);

        for kind in [Damage::Checksum, Damage::Missing] {
            for unknown_survivor in [false, true] {
                let mut changed = pages.clone();
                if unknown_survivor {
                    unknown_granule(&mut changed, lost + 1);
                }
                let fixture = TempOgg::new(&damage(changed, lost, kind));
                let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
                assert_eq!(opened.channels, clean.channels);
                // Include one frame before the page boundary and then reverse
                // direction, so a retained decoder packet cannot mask bad seeks.
                for target in [
                    middle,
                    upper - 512,
                    upper - 1,
                    upper,
                    upper + 1,
                    upper - 1,
                    middle,
                ] {
                    let context =
                        format!("{asset}/{kind:?}/unknown={unknown_survivor}/target={target}");
                    opened.reader.seek_frame(target).unwrap();
                    assert_eq!(opened.reader.current_frame(), target, "{context}");
                    let actual = read_window(&mut opened.reader, opened.channels, 1024);
                    let begin = target as usize * clean.channels;
                    let end = begin + 1024 * clean.channels;
                    assert_pcm(&actual, &clean.pcm[begin..end], &context);
                }
            }
        }
    }
}

#[test]
fn seeks_into_page_loss_publish_the_first_decodable_clock_before_reading() {
    for (asset, minimum_bytes, lost) in SEEK_FIXTURES {
        let pages = closed_prefix(asset, minimum_bytes);
        assert!(lost + 3 < pages.len());
        let lower = granule(&pages[lost - 1]);
        let lost_end = granule(&pages[lost]);
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        let earliest = first_decodable_frame(&pages, lost, &clean);
        let unavailable = lower + (lost_end - lower) / 2;
        assert!(unavailable < lost_end && lost_end < earliest);
        assert!(earliest + 1024 < granule(&pages[lost + 1]));
        let begin = earliest as usize * clean.channels;
        let end = begin + 1024 * clean.channels;

        for kind in [Damage::Checksum, Damage::Missing] {
            for unknown_survivor in [false, true] {
                let mut changed = pages.clone();
                if unknown_survivor {
                    unknown_granule(&mut changed, lost + 1);
                }
                let fixture = TempOgg::new(&damage(changed, lost, kind));
                let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
                assert_eq!(opened.channels, clean.channels);
                for target in [unavailable, earliest - 1, unavailable] {
                    let context = format!(
                        "{asset}/{kind:?}/unknown={unknown_survivor}/clamp={target}->{earliest}"
                    );
                    opened.reader.seek_frame(target).unwrap();
                    // The audio worker samples this clock before asking for
                    // PCM, so recovery must publish the clamp during seek.
                    assert_eq!(opened.reader.current_frame(), earliest, "{context}");
                    let actual = read_window(&mut opened.reader, opened.channels, 1024);
                    assert_pcm(&actual, &clean.pcm[begin..end], &context);
                }
            }
        }
    }
}

#[test]
fn damaged_preview_boundaries_use_the_surviving_source_clock() {
    // Independent intact libvorbis packet endpoints, before the preview clock's
    // priming offset. Training skips a leading incomplete continued packet.
    for ((asset, minimum_bytes, lost), first_clean) in SEEK_FIXTURES
        .into_iter()
        .zip([304_832, 772_672, 218_432, 93_824])
    {
        let pages = closed_prefix(asset, minimum_bytes);
        let lower = granule(&pages[lost - 1]);
        let lost_end = granule(&pages[lost]);
        let upper = granule(&pages[lost + 1]);
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        assert_eq!(first_decodable_frame(&pages, lost, &clean), first_clean);
        let rate = f64::from(clean.rate);
        let first_boundary = first_clean + PREVIEW_PRIMING_FRAMES;
        assert_eq!(
            snap_start_forward_to_packet(original.path(), (first_boundary as f64 - 0.75) / rate)
                .unwrap(),
            Some(first_boundary as f64 / rate),
            "intact priming-clock convention: {asset}"
        );

        for kind in [Damage::Checksum, Damage::Missing] {
            let fixture = TempOgg::new(&damage(pages.clone(), lost, kind));
            let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
            for requested in [
                (lower + (lost_end - lower) / 2) as f64 + 0.25,
                first_boundary as f64 - 0.75,
                first_boundary as f64 + 0.25,
                (first_clean + (upper - first_clean) / 2 + PREVIEW_PRIMING_FRAMES) as f64 + 0.25,
            ] {
                // Every intact packet end before EOF is the next packet's
                // retained start. Only overlaps after surviving pre-roll qualify.
                let expected = clean
                    .packet_ends
                    .iter()
                    .copied()
                    .filter(|&frame| frame >= first_clean && frame < clean.hint)
                    .map(|frame| frame + PREVIEW_PRIMING_FRAMES)
                    .find(|&frame| frame >= requested.ceil() as u64)
                    .unwrap();
                let context = format!("{asset}/{kind:?}/preview={requested}");
                let snapped = snap_start_forward_to_packet(fixture.path(), requested / rate)
                    .unwrap()
                    .expect("known surviving granule supplies a preview boundary");
                assert_eq!(snapped, expected as f64 / rate, "{context}");
                assert!(snapped >= requested / rate, "{context}");

                // The public adapter accepts retained-frame seeks. The returned
                // preview time includes the preserved priming offset; playback
                // therefore addresses this shifted frame, not the unshifted one.
                opened.reader.seek_frame(expected).unwrap();
                assert_eq!(opened.reader.current_frame(), expected, "{context}");
                let actual = read_window(&mut opened.reader, opened.channels, 1024);
                let begin = expected as usize * clean.channels;
                assert_pcm(
                    &actual,
                    &clean.pcm[begin..begin + 1024 * clean.channels],
                    &context,
                );
            }
        }
    }
}

#[test]
fn unknown_granules_and_eos_only_recovery_leave_previews_unsnapped() {
    let pages = closed_prefix(CREDITS, 512 * 1024);
    let lost = 64;
    assert!(offset(&pages, 2) < 64 * 1024);
    assert!(offset(&pages, lost + 1) > 64 * 1024);
    let original = TempOgg::new(&pages.concat());
    let rate = f64::from(
        open_file(original.path(), DecodeOptions::default())
            .unwrap()
            .sample_rate_hz,
    );
    let lost_end = granule(&pages[lost]);
    // The late-unknown case queries that page itself. An earlier known interval
    // can still provide a valid bounded snap without visiting the unknown page.
    let requested = (lost_end + (granule(&pages[lost + 1]) - lost_end) / 2) as f64 / rate;
    let assert_unsnapped = |bytes: Vec<u8>, seconds: f64, context: &str| {
        let fixture = TempOgg::new(&bytes);
        assert!(
            open_file(fixture.path(), DecodeOptions::default()).is_ok(),
            "unsnapped recovery remains playable: {context}"
        );
        assert_eq!(
            snap_start_forward_to_packet(fixture.path(), seconds).unwrap(),
            None,
            "{context}"
        );
    };

    for unknown in [2, lost + 1] {
        let mut legacy = pages.clone();
        unknown_granule(&mut legacy, unknown);
        assert_unsnapped(legacy.concat(), requested, "intact missing-granule policy");
        for kind in [Damage::Checksum, Damage::Missing] {
            assert_unsnapped(
                damage(legacy.clone(), lost, kind),
                requested,
                &format!("unknown page {unknown}/{kind:?}"),
            );
        }
    }

    let eos_lost = pages.len() - 2;
    let lower = granule(&pages[eos_lost - 1]);
    let requested = (lower + (granule(&pages[eos_lost]) - lower) / 2) as f64 / rate;
    for kind in [Damage::Checksum, Damage::Missing] {
        assert_unsnapped(
            damage(pages.clone(), eos_lost, kind),
            requested,
            &format!("only EOS remains after loss/{kind:?}"),
        );
    }
}

#[test]
fn eos_only_seeks_decline_unanchored_tail_and_recover_earlier_positions() {
    for (asset, _, _) in SEEK_FIXTURES {
        let pages = asset_pages(asset);
        let lost = pages.len() - 2;
        let lower = granule(&pages[lost - 1]);
        let end = granule(pages.last().unwrap());
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        let first_clean = first_decodable_frame(&pages, lost, &clean);
        assert!(
            first_clean + 1 < end,
            "intact tail contains surviving audio: {asset}"
        );
        for kind in [Damage::Checksum, Damage::Missing] {
            let fixture = TempOgg::new(&damage(pages.clone(), lost, kind));
            let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
            assert_eq!(opened.frames_total_hint, Some(end));
            for target in [
                lower,
                lower + 1,
                lower + 7,
                lower + 8,
                lower + 9,
                first_clean + 1,
                end - 1,
                lower + 1,
            ] {
                for preroll in [0, 8] {
                    let context = format!("{asset}/{kind:?}/target={target}/preroll={preroll}");
                    opened
                        .reader
                        .seek_frame_with_preroll(target, preroll)
                        .unwrap();
                    // This is a conservative positioning policy: the intact
                    // file has tail PCM, but the damaged input cannot locate it.
                    assert_eq!(opened.reader.current_frame(), end, "{context}");
                    for _ in 0..2 {
                        let mut stale = vec![12_345, -12_345];
                        assert!(
                            !opened.reader.read_dec_packet_into(&mut stale).unwrap(),
                            "{context}"
                        );
                        assert!(stale.is_empty(), "EOF clears old packet data: {context}");
                        assert_eq!(opened.reader.current_frame(), end, "{context}");
                    }
                    opened.reader.seek_frame(0).unwrap();
                    assert_eq!(opened.reader.current_frame(), 0);
                    let actual = read_window(&mut opened.reader, opened.channels, 256);
                    assert_pcm(&actual, &clean.pcm[..256 * clean.channels], &context);
                }
            }
            for target in [end, end + 1] {
                opened.reader.seek_frame(target).unwrap();
                assert_eq!(opened.reader.current_frame(), target);
                assert!(read_window(&mut opened.reader, opened.channels, 1).is_empty());
            }
        }
    }
}

#[test]
fn known_nil_eos_anchors_missing_granule_tail_after_page_loss() {
    for ((asset, _, lost), first_clean) in SEEK_FIXTURES
        .into_iter()
        .zip([304_832, 772_672, 218_432, 93_824])
    {
        let mut pages = asset_pages(asset);
        let last = (lost + 2..pages.len() - 1)
            .find(|&index| {
                let page = Page::parse(&pages[index]).unwrap().0;
                page.completed_packets() > 0
                    && page.lacing().last() != Some(&255)
                    && page.header().granule_position != u64::MAX
            })
            .unwrap();
        pages.truncate(last + 1);
        let mut terminal = Page::parse(pages.last().unwrap()).unwrap().0.header();
        let end = terminal.granule_position;
        terminal.flags = EOS;
        terminal.sequence = terminal.sequence.wrapping_add(1);
        pages.push(encode_page(terminal, &[], &[]).unwrap());
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        assert_eq!(clean.hint, end);
        assert_eq!(first_decodable_frame(&pages, lost, &clean), first_clean);
        let lower = granule(&pages[lost - 1]);
        let pristine = pages.clone();
        for index in lost + 1..=last {
            unknown_granule(&mut pages, index);
        }
        for kind in [Damage::Checksum, Damage::Missing] {
            let fixture = TempOgg::new(&damage(pages.clone(), lost, kind));
            let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
            assert_eq!(opened.frames_total_hint, Some(end));
            for target in [
                lower,
                lower + 1,
                lower + 7,
                lower + 8,
                lower + 9,
                first_clean - 1,
                first_clean,
                first_clean + 1,
                end - 1,
                first_clean,
                0,
            ] {
                for preroll in [0, 8] {
                    let context =
                        format!("{asset}/{kind:?}/nil-EOS target={target}/preroll={preroll}");
                    let requested = target.saturating_sub(preroll);
                    let expected = if target < lower {
                        requested
                    } else {
                        requested.max(first_clean)
                    };
                    opened
                        .reader
                        .seek_frame_with_preroll(target, preroll)
                        .unwrap();
                    assert_eq!(opened.reader.current_frame(), expected, "{context}");
                    let frames = 1024.min((end - expected) as usize);
                    let actual = read_window(&mut opened.reader, opened.channels, frames);
                    let start = expected as usize * clean.channels;
                    assert_pcm(
                        &actual,
                        &clean.pcm[start..start + frames * clean.channels],
                        &context,
                    );
                }
            }
            opened.reader.seek_frame(end).unwrap();
            assert_eq!(opened.reader.current_frame(), end);
            assert!(read_window(&mut opened.reader, opened.channels, 1).is_empty());

            // A nil EOS after losing the final audio page has an exact endpoint
            // but no surviving overlap to play. Earlier healthy seeks still work.
            let empty = TempOgg::new(&damage(pristine.clone(), last, kind));
            let mut empty_reader = open_file(empty.path(), DecodeOptions::default()).unwrap();
            let missing_start = granule(&pristine[last - 1]);
            empty_reader
                .reader
                .seek_frame_with_preroll(missing_start + 1, 8)
                .unwrap();
            assert_eq!(empty_reader.reader.current_frame(), end);
            assert!(read_window(&mut empty_reader.reader, empty_reader.channels, 1).is_empty());
            empty_reader.reader.seek_frame(0).unwrap();
            let actual = read_window(&mut empty_reader.reader, empty_reader.channels, 256);
            assert_pcm(&actual, &clean.pcm[..256 * clean.channels], asset);
        }
    }
}

fn playback_window(
    reader: &mut Reader,
    channels: usize,
    wanted: usize,
) -> (Vec<i16>, Vec<(u64, usize)>) {
    let mut pcm = Vec::new();
    let mut spans = Vec::new();
    let mut packet = vec![12_345, -12_345];
    while pcm.len() / channels < wanted {
        let Some(start) = reader.read_playback_packet_into(&mut packet).unwrap() else {
            assert!(packet.is_empty(), "playback EOF clears the packet");
            break;
        };
        let frames = packet.len() / channels;
        assert!(frames > 0);
        assert_eq!(reader.current_frame(), start + frames as u64);
        let keep = frames.min(wanted - pcm.len() / channels);
        spans.push((start, keep));
        pcm.extend_from_slice(&packet[..keep * channels]);
    }
    (pcm, spans)
}

#[test]
fn r21_endpoint_only_trims_the_final_overlap() {
    use deadlib_audio_decode_vorbis::{SeekOptions, VorbisIndex};
    use std::io::Cursor;

    // Keep the same packets, changing the sample rate to put 1:45 before,
    // inside or after the last overlap. Exercise the large-file probe too.
    let mut pages = closed_prefix(CREDITS, 1024 * 1024);
    let original = TempOgg::new(&pages.concat());
    let clean = decode(original.path());
    let end = clean.hint;
    let last_start = clean.packet_ends[clean.packet_ends.len() - 2];
    let valid_rate = (end / 105) as u32;
    for (rate, expected) in [
        (8_000, last_start),
        (valid_rate, u64::from(valid_rate) * 105),
        (44_100, end),
    ] {
        let marker = u64::from(rate) * 105;
        let first = Page::parse(&pages[0]).unwrap().0;
        let mut identification = first.body().to_vec();
        identification[12..16].copy_from_slice(&rate.to_le_bytes());
        pages[0] = encode_page(first.header(), first.lacing(), &identification).unwrap();
        edit_header(pages.last_mut().unwrap(), |h| h.granule_position = marker);
        let bytes = pages.concat();
        let strict = VorbisIndex::read(&mut Cursor::new(&bytes), SeekOptions::default());
        assert_eq!(strict.is_ok(), rate == valid_rate);
        let fixture = TempOgg::new(&bytes);
        let mut actual = decode(fixture.path());
        assert_duration(&actual, expected);
        let channels = clean.channels;
        let pcm = &clean.pcm[..expected as usize * channels];
        assert_pcm(&actual.pcm, pcm, "R21 sequential decode");
        if marker < last_start {
            assert!(
                snap_start_forward_to_packet(fixture.path(), 106.0)
                    .unwrap()
                    .is_some()
            );
            for start in [marker - 512, marker + 512, expected - 512] {
                actual.reader.seek_frame(start).unwrap();
                let (window, spans) = playback_window(&mut actual.reader, channels, 1024);
                assert_eq!(spans[0].0, start);
                let from = start as usize * channels;
                let to = (from + 1024 * channels).min(pcm.len());
                assert_pcm(&window, &pcm[from..to], "R21 playback");
            }

            // A different backwards granule is still an error.
            edit_header(pages.last_mut().unwrap(), |h| h.granule_position -= 1);
            let options = SeekOptions {
                clamp_eos_seconds: Some(105),
                ..SeekOptions::default()
            };
            assert!(VorbisIndex::read(&mut Cursor::new(pages.concat()), options).is_err());
        }
    }
}

#[test]
fn playback_packets_recover_source_time_after_a_healthy_prefix() {
    for (asset, _, lost) in SEEK_FIXTURES {
        let pages = asset_pages(asset);
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        let lower = granule(&pages[lost - 1]);
        let first = first_decodable_frame(&pages, lost, &clean);
        for unknown in [false, true] {
            let mut changed = pages.clone();
            if unknown {
                unknown_granule(&mut changed, lost + 1);
            }
            for kind in [Damage::Checksum, Damage::Missing] {
                let fixture = TempOgg::new(&damage(changed.clone(), lost, kind));
                let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
                // Fresh playback proves the mode is selected without a seek.
                // Repeated/earlier seeks exercise reset after timed reading.
                for start in [0, lower - 257, lower - 1, lower - 257] {
                    if start != 0 {
                        opened.reader.seek_frame(start).unwrap();
                    }
                    let prefix = (lower - start) as usize;
                    let wanted = prefix + 1024;
                    let (actual, spans) =
                        playback_window(&mut opened.reader, clean.channels, wanted);
                    let mut expected = clean.pcm
                        [start as usize * clean.channels..lower as usize * clean.channels]
                        .to_vec();
                    expected.extend_from_slice(
                        &clean.pcm[first as usize * clean.channels
                            ..(first as usize + 1024) * clean.channels],
                    );
                    let context = format!("{asset}/{kind:?}/unknown={unknown}/start={start}");
                    assert_pcm(&actual, &expected, &context);
                    let mut written = 0;
                    let mut jumped = false;
                    for (at, frames) in spans {
                        let source = if written < prefix {
                            assert!(written + frames <= prefix, "packet crosses loss: {context}");
                            start + written as u64
                        } else {
                            jumped |= written == prefix;
                            first + (written - prefix) as u64
                        };
                        assert_eq!(at, source, "packet timestamp: {context}");
                        written += frames;
                    }
                    assert!(jumped, "no recovered packet: {context}");
                    assert_eq!(written, wanted);
                }
            }
        }
    }
}

#[test]
fn playback_eof_reports_a_declined_tail_without_returning_its_pcm() {
    for (asset, _, _) in SEEK_FIXTURES {
        let pages = asset_pages(asset);
        let lost = pages.len() - 2;
        let lower = granule(&pages[lost - 1]);
        let end = granule(pages.last().unwrap());
        let original = TempOgg::new(&pages.concat());
        let clean = decode(original.path());
        for kind in [Damage::Checksum, Damage::Missing] {
            let fixture = TempOgg::new(&damage(pages.clone(), lost, kind));
            let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
            opened.reader.seek_frame(lower - 257).unwrap();
            let (pcm, spans) = playback_window(&mut opened.reader, clean.channels, 2048);
            assert_pcm(
                &pcm,
                &clean.pcm
                    [(lower as usize - 257) * clean.channels..lower as usize * clean.channels],
                asset,
            );
            assert_eq!(spans.iter().map(|(_, frames)| *frames).sum::<usize>(), 257);
            assert_eq!(opened.reader.current_frame(), end, "declined tail endpoint");
            let mut stale = vec![123; 32];
            assert_eq!(
                opened.reader.read_playback_packet_into(&mut stale).unwrap(),
                None
            );
            assert!(stale.is_empty());
            // A successful seek resets the read policy and terminal state.
            opened.reader.seek_frame(0).unwrap();
            assert_eq!(
                read_window(&mut opened.reader, clean.channels, 256),
                clean.pcm[..256 * clean.channels]
            );
        }
    }
}

#[test]
#[ignore = "requires the rebuilt pinned DEADLIB_LIBVORBIS_ORACLE with oggpcm16recover"]
fn recovery_pcm16_matches_pinned_libvorbis() {
    let oracle = std::env::var_os("DEADLIB_LIBVORBIS_ORACLE").expect("set oracle path");
    let boom = asset_pages(BOOM);
    let mut legacy = boom.clone();
    unknown_granule(&mut legacy, 2);
    let mut cases = vec![
        ("clean legacy", legacy.concat(), false),
        ("missing EOS", boom[..boom.len() - 1].concat(), false),
    ];
    let mut late = closed_prefix(CREDITS, 1024 * 1024 + MAX_PAGE_SIZE);
    let page = (2..late.len() - 1)
        .find(|&index| offset(&late, index) > 64 * 1024)
        .unwrap();
    unknown_granule(&mut late, page);
    cases.push(("late granule", late.concat(), false));
    for (asset, minimum_bytes, lost) in [(CREDITS, 256 * 1024, 20), (SRPG10, 512 * 1024, 5)] {
        let mut pages = closed_prefix(asset, minimum_bytes);
        unknown_granule(&mut pages, 2);
        unknown_granule(&mut pages, lost + 1);
        for kind in [Damage::Checksum, Damage::Missing] {
            cases.push((asset, damage(pages.clone(), lost, kind), true));
        }
    }
    for (name, bytes, has_hole) in cases {
        let fixture = TempOgg::new(&bytes);
        let reference = std::process::Command::new(&oracle)
            .arg("oggpcm16recover")
            .arg(fixture.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&reference.stderr);
        assert!(reference.status.success(), "{name}: {stderr}");
        let holes = stderr
            .lines()
            .find_map(|line| line.strip_prefix("holes\t"))
            .expect("oracle reports its recovery events")
            .parse::<u64>()
            .unwrap();
        assert_eq!(holes != 0, has_hole, "{name}: {stderr}");
        assert_eq!(reference.stdout.len() % 2, 0);
        let expected: Vec<_> = reference
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&sample| i16::from_le_bytes(sample))
            .collect();
        let actual = decode(fixture.path());
        assert_pcm(&actual.pcm, &expected, name);
    }
}
