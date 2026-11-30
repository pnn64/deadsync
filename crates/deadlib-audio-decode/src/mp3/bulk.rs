use super::{
    IndexedDecoder, Reader, Recovery, Source, StreamDecoder, Timeline, probe_at, skip_id3v2,
    stream_options,
};
use crate::DecodeOptions;
use deadlib_audio_decode_mp3::{FileOptions, SampleMode};
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::mem::MaybeUninit;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

const MAX_COMPRESSED_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SAMPLES: u64 = 32 * 1024 * 1024;

static PARALLEL_LOAD: Mutex<()> = Mutex::new(());
static HAS_SPARE_CPU: OnceLock<bool> = OnceLock::new();

impl Reader {
    /// Attempts a whole-file load for the source rate and channel layout.
    /// Both parts decode the same captured input. The streaming reader remains
    /// available to the caller if the parallel load cannot represent the file.
    pub fn try_load_parallel(&self, options: DecodeOptions) -> Option<Arc<[i16]>> {
        let timeline = &self.timeline;
        let channels = timeline.header.channels() as u64;
        if timeline.frames_total < 2 * u64::from(timeline.header.sample_rate())
            || timeline.frames_total > MAX_SAMPLES / channels
            || !*HAS_SPARE_CPU
                .get_or_init(|| thread::available_parallelism().is_ok_and(|n| n.get() > 1))
        {
            return None;
        }
        let _permit = PARALLEL_LOAD.try_lock().ok()?;
        let file = File::open(&self.path).ok()?;
        let len = file.metadata().ok()?.len();
        if len > MAX_COMPRESSED_BYTES {
            return None;
        }
        let mut data = Vec::with_capacity(len as usize);
        file.take(MAX_COMPRESSED_BYTES + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() as u64 > MAX_COMPRESSED_BYTES {
            return None;
        }
        let mut input = Cursor::new(data.as_slice());
        let start = skip_id3v2(&mut input).ok()?;
        input.seek(SeekFrom::Start(start)).ok()?;
        let (input, verified) = probe_at(input, start, options).ok()?;
        if &verified != timeline {
            return None;
        }
        collect(input, timeline)
    }
}

fn collect(input: Cursor<&[u8]>, timeline: &Timeline) -> Option<Arc<[i16]>> {
    let channels = timeline.header.channels();
    let frames = timeline.frames_total as usize;
    let split = frames / 2;
    let silence = timeline.info_frames as usize;
    let raw_split = timeline.raw_start + split.checked_sub(silence)? as u64;
    let mut samples = Arc::<[i16]>::new_uninit_slice(frames * channels);
    let (head, tail) = Arc::get_mut(&mut samples)?.split_at_mut(split * channels);
    let (prefix, head) = head.split_at_mut(silence * channels);
    prefix.fill(MaybeUninit::new(0));

    let mut options = stream_options();
    options.recovery = Recovery::Strict;
    thread::scope(|scope| {
        let mut start = Source::Streaming(Box::new(StreamDecoder::with_options(
            input.clone(),
            options,
        )));
        let worker = thread::Builder::new()
            .spawn_scoped(scope, move || {
                let mut end = IndexedDecoder::with_options(
                    input,
                    FileOptions {
                        stream: options,
                        samples: SampleMode::Raw,
                    },
                )
                .ok()?;
                if end.index().frames().iter().any(|entry| {
                    let header = entry.header();
                    header.channels() != channels
                        || header.sample_rate() != timeline.header.sample_rate()
                }) {
                    return None;
                }
                end.seek_sample(raw_split).ok()?;
                let mut end = Source::Indexed(Box::new(end));
                fill(&mut end, timeline, tail, true)
            })
            .ok()?;
        let beginning = fill(&mut start, timeline, head, false);
        let ending = worker.join().ok()?;
        beginning?;
        ending
    })?;
    // SAFETY: the prefix was filled above and both scoped decoders initialized
    // their complete, disjoint output slices before the join succeeded.
    Some(unsafe { samples.assume_init() })
}

fn fill<R: Read + Seek>(
    source: &mut Source<R>,
    timeline: &Timeline,
    mut output: &mut [MaybeUninit<i16>],
    require_eof: bool,
) -> Option<()> {
    let mut packet = Vec::new();
    while !output.is_empty() {
        if !source.read_audio_packet(timeline, &mut packet).ok()?
            || (require_eof && packet.len() > output.len())
        {
            return None;
        }
        let count = packet.len().min(output.len());
        let (target, remaining) = output.split_at_mut(count);
        target.write_copy_of_slice(&packet[..count]);
        output = remaining;
    }
    if require_eof && source.read_audio_packet(timeline, &mut packet).ok()? {
        return None;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMELINE_MP3: &[u8] = include_bytes!("../../tests/fixtures/timeline.mp3");

    #[test]
    fn parallel_load_has_the_same_samples_across_the_split_for_each_timeline() {
        let mut xing = TIMELINE_MP3.to_vec();
        xing[36..40].copy_from_slice(b"Xing");
        for bytes in [TIMELINE_MP3, xing.as_slice()] {
            for mp3_gapless in [false, true] {
                for mp3_info_silence in [false, true] {
                    let (input, timeline) = probe_at(
                        Cursor::new(bytes),
                        0,
                        DecodeOptions {
                            mp3_gapless,
                            mp3_info_silence,
                        },
                    )
                    .unwrap();
                    let actual = collect(input.clone(), &timeline).unwrap();
                    let streaming = StreamDecoder::with_options(input, stream_options());
                    let mut source = Source::Streaming(Box::new(streaming));
                    let mut expected =
                        vec![0; timeline.info_frames as usize * timeline.header.channels()];
                    let mut packet = Vec::new();
                    while source.read_audio_packet(&timeline, &mut packet).unwrap() {
                        expected.extend_from_slice(&packet);
                    }
                    assert!(actual.as_ref() == expected);
                }
            }
        }
    }

    #[test]
    fn stale_untrimmed_counts_leave_the_fallback_in_charge_of_the_full_stream() {
        let options = DecodeOptions {
            mp3_gapless: false,
            mp3_info_silence: true,
        };
        let mut bytes = TIMELINE_MP3.to_vec();
        for count in [80u32, 110] {
            bytes[44..48].copy_from_slice(&count.to_be_bytes());
            let (input, timeline) = probe_at(Cursor::new(bytes.as_slice()), 0, options).unwrap();
            assert!(collect(input, &timeline).is_none());
        }
    }
}
