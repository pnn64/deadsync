use super::{OutputFormat, collect_same_format_sfx, resample_sfx};
use std::sync::Arc;

type DecodeError = Box<dyn std::error::Error + Send + Sync>;

fn collect_packets(
    capacity: usize,
    packets: &[Vec<i16>],
    fail_at: Option<usize>,
) -> (Result<Arc<[i16]>, DecodeError>, usize) {
    let mut reads = 0;
    let result = collect_same_format_sfx(capacity, |out| {
        let index = reads;
        reads += 1;
        if fail_at == Some(index) {
            return Err(format!("decode failure at packet {index}").into());
        }
        let Some(packet) = packets.get(index) else {
            return Ok(false);
        };
        out.clear();
        out.extend_from_slice(packet);
        Ok(true)
    });
    (result, reads)
}

#[test]
fn exact_and_inaccurate_hints_preserve_all_packet_samples() {
    let input: Vec<i16> = (0..10_031_usize)
        .map(|index| index.wrapping_mul(25_173).wrapping_add(17) as i16)
        .collect();
    for packet_size in [1, 31, 512, 4096, 20_000] {
        let packets: Vec<Vec<i16>> = input.chunks(packet_size).map(<[i16]>::to_vec).collect();
        for capacity in [
            0,
            1,
            31,
            4096,
            input.len() - 1,
            input.len(),
            input.len() + 1,
            20_000,
        ] {
            let (actual, reads) = collect_packets(capacity, &packets, None);
            assert_eq!(
                &*actual.unwrap(),
                input,
                "packet size {packet_size}, capacity {capacity}"
            );
            assert_eq!(reads, packets.len() + 1);
        }
    }
}

#[test]
fn empty_packets_and_partial_frames_remain_lossless() {
    let packets = vec![
        Vec::new(),
        vec![i16::MIN, -1, 0],
        Vec::new(),
        vec![1, i16::MAX],
        Vec::new(),
    ];
    for capacity in [0, 1, 3, 5, 6, 20] {
        let (actual, reads) = collect_packets(capacity, &packets, None);
        assert_eq!(&*actual.unwrap(), [i16::MIN, -1, 0, 1, i16::MAX]);
        assert_eq!(reads, 6);
    }
}

#[test]
fn empty_input_never_exposes_uninitialized_samples() {
    for packets in [Vec::new(), vec![Vec::new(), Vec::new()]] {
        for capacity in [0, 1, 4096] {
            let (actual, reads) = collect_packets(capacity, &packets, None);
            assert!(actual.unwrap().is_empty());
            assert_eq!(reads, packets.len() + 1);
        }
    }
}

#[test]
fn reaching_the_hint_still_reads_later_packets_and_errors() {
    let packets = vec![vec![1, 2, 3, 4], Vec::new(), vec![5, 6]];
    let (actual, reads) = collect_packets(4, &packets, None);
    assert_eq!(&*actual.unwrap(), [1, 2, 3, 4, 5, 6]);
    assert_eq!(reads, 4);
    for fail_at in 0..=packets.len() {
        for capacity in [0, 1, 4, 6, 64] {
            let (actual, reads) = collect_packets(capacity, &packets, Some(fail_at));
            assert_eq!(
                actual.unwrap_err().to_string(),
                format!("decode failure at packet {fail_at}")
            );
            assert_eq!(reads, fail_at + 1);
        }
    }
}

#[test]
fn overflow_fallback_keeps_the_whole_triggering_packet_once() {
    let packets = vec![vec![1, 2], vec![3; 8193], vec![4, 5, 6]];
    let expected: Vec<i16> = packets.iter().flatten().copied().collect();
    for capacity in [1, 2, 3, 8192, expected.len()] {
        let (actual, reads) = collect_packets(capacity, &packets, None);
        assert_eq!(&*actual.unwrap(), expected);
        assert_eq!(reads, 4);
    }
}

#[test]
fn resampling_has_identical_output_for_decoder_packets_and_bulk_chunks() {
    let input: Vec<i16> = (0..19_998_usize)
        .map(|index| index.wrapping_mul(25_173).wrapping_add(17) as i16)
        .collect();
    let channels = 2;
    for (in_hz, out_hz) in [(44_100, 48_000), (48_000, 44_100)] {
        let output = OutputFormat {
            channels: 2,
            sample_rate_hz: out_hz,
        };
        let resample = |packet_frames| {
            let mut chunks = input.chunks(packet_frames * channels);
            resample_sfx(
                channels,
                in_hz,
                Some((input.len() / channels) as u64),
                output,
                |packet| {
                    let Some(chunk) = chunks.next() else {
                        return Ok(false);
                    };
                    packet.clear();
                    packet.extend_from_slice(chunk);
                    Ok(true)
                },
            )
            .unwrap()
        };
        assert_eq!(resample(4096), resample(576));
        assert_eq!(resample(4096), resample(1024));
    }
}
