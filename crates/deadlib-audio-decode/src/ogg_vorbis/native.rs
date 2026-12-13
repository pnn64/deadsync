use super::has_legacy_missing_granules;
use deadlib_audio_decode_vorbis::{
    Channel, CodebookBehavior, Floor0Behavior, Floor1Behavior, ImdctBehavior, OggEvent,
    OggLinearReader, OggOptions, OggReader, OggSeekReader, PcmBlock, Residue2Layout,
    ResidueBehavior, SeekOptions, SeekStream, StreamId, VorbisIndex, channel_order,
};
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Source = BufReader<File>;
const SPARSE_MIN_BYTES: u64 = 1024 * 1024;

pub(crate) struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

pub struct Reader {
    pub(super) path: PathBuf,
    pub(super) channels: usize,
    decoder: Decoder,
    order: Vec<usize>,
    cursor: u64,
}

enum Decoder {
    Indexed(OggSeekReader<Source>),
    Linear(OggLinearReader<Source>),
}

impl Decoder {
    fn selected(&self) -> &SeekStream {
        match self {
            Self::Indexed(reader) => reader.selected(),
            Self::Linear(reader) => reader.selected(),
        }
    }

    fn position(&self) -> u64 {
        match self {
            Self::Indexed(reader) => reader.position(),
            Self::Linear(reader) => reader.position(),
        }
    }

    fn read_packet(
        &mut self,
        timed: bool,
        emit: impl FnMut(OggEvent<'_>),
    ) -> std::result::Result<bool, deadlib_audio_decode_vorbis::Error> {
        match self {
            Self::Indexed(reader) => reader.read_packet(emit),
            Self::Linear(reader) if timed => reader.read_packet_timed(emit),
            Self::Linear(reader) => reader.read_packet(emit),
        }
    }
}

fn seek_options(allow_missing_completed_granules: bool) -> SeekOptions {
    SeekOptions {
        allow_missing_completed_granules,
        allow_initial_page_offset: true,
        // R21-patched ITG packs overwrite the final Ogg timestamp with 1:45.
        // Validate that timestamp against the actual final packet overlap.
        clamp_eos_seconds: Some(105),
        allow_zero_span_granules: true,
        allow_empty_codebooks: true,
        codebook_behavior: CodebookBehavior::Libvorbis,
        floor0_behavior: Floor0Behavior::Libvorbis,
        floor1_behavior: Floor1Behavior::Libvorbis,
        imdct_behavior: ImdctBehavior::Libvorbis,
        residue2_layout: Residue2Layout::Libvorbis,
        residue_behavior: ResidueBehavior::Libvorbis,
        ..SeekOptions::default()
    }
}

fn stream_options() -> OggOptions {
    let options = seek_options(true);
    OggOptions {
        allow_missing_completed_granules: options.allow_missing_completed_granules,
        allow_zero_span_granules: options.allow_zero_span_granules,
        allow_empty_codebooks: options.allow_empty_codebooks,
        codebook_behavior: options.codebook_behavior,
        floor0_behavior: options.floor0_behavior,
        floor1_behavior: options.floor1_behavior,
        imdct_behavior: options.imdct_behavior,
        residue2_layout: options.residue2_layout,
        residue_behavior: options.residue_behavior,
        ..OggOptions::default()
    }
}

pub(crate) fn open_file(path: &Path) -> Result<OpenFile> {
    open_file_from(path, File::open(path)?)
}

pub(crate) fn open_file_from(path: &Path, mut file: File) -> Result<OpenFile> {
    let legacy = has_legacy_missing_granules(&mut file)?;
    let input = BufReader::with_capacity(64 * 1024, file);
    let decoder = crate::probe_context::with_probe_log_scope(path, || {
        // Missing timestamps can occur beyond the legacy classification probe.
        // They do not invalidate CRC-verified packets. The first marked audio
        // page can also establish a positive clock origin; later known granules
        // still validate the accumulated timing.
        let options = seek_options(true);
        let prefer_linear = !legacy
            && input
                .get_ref()
                .metadata()
                .is_ok_and(|m| m.len() >= SPARSE_MIN_BYTES);
        let input = if prefer_linear {
            match OggLinearReader::try_open(input, options) {
                Ok(decoder) => return Ok(Decoder::Linear(decoder)),
                Err(input) => input,
            }
        } else {
            input
        };
        match OggSeekReader::try_with_options(input, options) {
            Ok(decoder) => Ok(Decoder::Indexed(decoder)),
            Err((input, _)) => {
                // Small valid streams are quicker to index. Keep the bounded
                // recovery path before scanning an incomplete stream in full.
                let input = if !prefer_linear {
                    match OggLinearReader::try_open(input, options) {
                        Ok(decoder) => return Ok(Decoder::Linear(decoder)),
                        Err(input) => input,
                    }
                } else {
                    input
                };
                OggLinearReader::try_open_recovering(input, options)
                    .map(Decoder::Linear)
                    .map_err(|(_, error)| error)
            }
        }
    })
    .map_err(|error| format!("Cannot open Vorbis '{}': {error}", path.display()))?;
    let stream = decoder.selected();
    let channels = usize::from(stream.info.identification.channels);
    let sample_rate_hz = stream.info.identification.sample_rate;
    let frames = stream.end.emitted_frames;
    if frames == 0 {
        return Err(format!(
            "OGG '{}' contained no decodable audio frames",
            path.display()
        )
        .into());
    }
    Ok(OpenFile {
        reader: Reader {
            path: path.to_owned(),
            channels,
            order: playback_channel_order(channels),
            decoder,
            cursor: 0,
        },
        channels,
        sample_rate_hz,
        frames_total_hint: Some(frames),
    })
}

pub(crate) fn file_length_seconds(path: &Path, file: File) -> std::result::Result<f32, String> {
    let mut source = BufReader::with_capacity(64 * 1024, file);
    let mut options = SeekOptions {
        packet_preroll: false,
        ..seek_options(false)
    };
    crate::probe_context::with_probe_log_scope(path, || {
        if let Ok(Some((frames, rate))) = VorbisIndex::probe_duration(&mut source, options) {
            return Ok((frames as f64 / f64::from(rate)) as f32);
        }
        options.allow_missing_completed_granules = true;
        if let Ok(Some((frames, rate))) =
            VorbisIndex::probe_recoverable_duration(&mut source, options)
        {
            return Ok((frames as f64 / f64::from(rate)) as f32);
        }
        if let Ok(index) = VorbisIndex::read(&mut source, options) {
            let stream = index
                .streams()
                .first()
                .ok_or("OGG file has no Vorbis track")?;
            return Ok(
                (stream.end.frames as f64 / f64::from(stream.info.identification.sample_rate))
                    as f32,
            );
        }
        let (frames, rate) = VorbisIndex::probe_recovered_duration(&mut source, options)
            .map_err(|error| error.to_string())?;
        Ok((frames as f64 / f64::from(rate)) as f32)
    })
}

pub(crate) fn snap_start_forward_to_packet(
    path: &Path,
    start_sec: f64,
) -> std::result::Result<Option<f64>, String> {
    if !start_sec.is_finite() || start_sec <= 0.0 {
        return Ok(None);
    }
    let file = File::open(path).map_err(|error| error.to_string())?;
    snap_start_forward_to_packet_from(path, start_sec, file)
}

pub(crate) fn snap_start_forward_to_packet_from(
    path: &Path,
    start_sec: f64,
    mut file: File,
) -> std::result::Result<Option<f64>, String> {
    if has_legacy_missing_granules(&mut file).map_err(|error| error.to_string())? {
        return Ok(None);
    }
    let prefer_sparse = file.metadata().is_ok_and(|m| m.len() >= SPARSE_MIN_BYTES);
    let mut source = BufReader::with_capacity(64 * 1024, file);
    let options = seek_options(false);
    crate::probe_context::with_probe_log_scope(path, || {
        if prefer_sparse
            && let Ok(Some(start)) =
                VorbisIndex::probe_preview_start(&mut source, start_sec, options)
        {
            return Ok(start);
        }
        let index = VorbisIndex::read(&mut source, options);
        if index.is_err()
            && !prefer_sparse
            && let Ok(Some(start)) =
                VorbisIndex::probe_preview_start(&mut source, start_sec, options)
        {
            return Ok(start);
        }
        let index = match index {
            Ok(index) => index,
            Err(_) => {
                // Recovery can establish a playable prefix without an exact
                // packet index. Leave its preview cut at the requested time.
                VorbisIndex::probe_recovered_duration(&mut source, seek_options(true))
                    .map_err(|error| error.to_string())?;
                return Ok(None);
            }
        };
        let stream = index
            .streams()
            .first()
            .ok_or("OGG file has no Vorbis track")?;
        let rate = f64::from(stream.info.identification.sample_rate);
        // The old preview clock started at the demuxed priming packet.
        // Playback addresses the retained origin after that first packet.
        let priming = stream.priming_frames();
        let target = ((start_sec * rate).ceil() as u64).saturating_sub(priming);
        stream
            .packet_start_at_or_after(target)
            .map(|boundary| boundary.map(|frame| (frame + priming) as f64 / rate))
            .map_err(|error| error.to_string())
    })
}

impl Reader {
    pub(crate) fn read_dec_packet_into(&mut self, output: &mut Vec<i16>) -> Result<bool> {
        Ok(self.read_packet_into(output, false)?.is_some())
    }

    pub(crate) fn read_playback_packet_into(
        &mut self,
        output: &mut Vec<i16>,
    ) -> Result<Option<u64>> {
        self.read_packet_into(output, true)
    }

    fn read_packet_into(&mut self, output: &mut Vec<i16>, timed: bool) -> Result<Option<u64>> {
        let mut received_start = None;
        while self.decoder.read_packet(timed, |event| {
            if let OggEvent::Pcm(data) = event {
                output.resize(data.pcm.frames * self.channels, 0);
                received_start = (!output.is_empty()).then_some(data.start_frame);
                #[cfg(target_arch = "x86_64")]
                if self.channels == 2 {
                    crate::pcm::write_stereo_pcm16(
                        data.pcm.plane(0).unwrap(),
                        data.pcm.plane(1).unwrap(),
                        output,
                        crate::pcm::StereoRounding::Nearest,
                        pcm_to_i16,
                    );
                    return;
                }
                write_interleaved(&data.pcm, &self.order, output, std::convert::identity);
            }
        })? {
            if let Some(start) = received_start {
                self.cursor =
                    if timed { start } else { self.cursor } + (output.len() / self.channels) as u64;
                return Ok(Some(start));
            }
        }
        output.clear();
        if timed {
            // A declined tail can reach the known endpoint without returning
            // PCM. Preserve that forward clamp so playback can retire its
            // buffered healthy tail without assigning it time inside the hole.
            self.cursor = self.cursor.max(self.decoder.position());
        }
        Ok(None)
    }

    pub(crate) fn seek_frame(&mut self, target: u64) -> Result<()> {
        self.seek_frame_with_preroll(target, 0)
    }

    pub(crate) fn seek_frame_with_preroll(&mut self, target: u64, preroll: u64) -> Result<()> {
        let start = target.saturating_sub(preroll);
        if let Decoder::Linear(reader) = &mut self.decoder {
            if let Ok(true) = reader.try_seek_with_preroll(target, preroll) {
                // Publish a forward clamp before the engine computes preroll.
                self.cursor = start.max(reader.position());
                return Ok(());
            }
            // The clone shares the same file and OS cursor. Restore the
            // original cursor if building an index fails. On success the
            // indexed seek below establishes its own byte position.
            let options = seek_options(true);
            let indexed = reader.inspect_source(|source| {
                let file = source
                    .get_ref()
                    .try_clone()
                    .map_err(deadlib_audio_decode_ogg::Error::from)?;
                OggSeekReader::with_options(BufReader::with_capacity(64 * 1024, file), options)
            })??;
            self.decoder = Decoder::Indexed(indexed);
        }
        let Decoder::Indexed(decoder) = &mut self.decoder else {
            unreachable!();
        };
        let stream = decoder.selected();
        decoder.seek(stream.info.id, start.min(stream.end.emitted_frames))?;
        self.cursor = start;
        Ok(())
    }

    pub(crate) const fn current_frame(&self) -> u64 {
        self.cursor
    }

    /// Collect the original-rate PCM with one helper when both halves can
    /// read from the same bounded snapshot. The ordinary reader stays ready
    /// if the attempt fails.
    pub fn try_load_parallel(&self) -> Option<Arc<[i16]>> {
        const MAX_BYTES: u64 = 16 * 1024 * 1024;
        const MAX_SAMPLES: u64 = 32 * 1024 * 1024;
        static SLOT: Mutex<()> = Mutex::new(());
        static HAS_SPARE_CPU: OnceLock<bool> = OnceLock::new();

        let stream = self.decoder.selected();
        let frames = stream.end.emitted_frames;
        let rate = stream.info.identification.sample_rate;
        if frames < 2 * u64::from(rate)
            || frames > MAX_SAMPLES / self.channels as u64
            || !*HAS_SPARE_CPU
                .get_or_init(|| thread::available_parallelism().is_ok_and(|n| n.get() > 1))
        {
            return None;
        }
        let _slot = SLOT.try_lock().ok()?;
        let file = File::open(&self.path).ok()?;
        let len = file.metadata().ok()?.len();
        if len > MAX_BYTES {
            return None;
        }
        let mut captured = Vec::with_capacity(len as usize);
        file.take(MAX_BYTES + 1).read_to_end(&mut captured).ok()?;
        if captured.len() as u64 > MAX_BYTES {
            return None;
        }
        let bytes = captured.as_slice();
        let id = stream.info.id;
        let split = frames / 2;
        let mut output = Arc::<[i16]>::new_uninit_slice(frames as usize * self.channels);
        let (head, tail) = Arc::get_mut(&mut output)?.split_at_mut(split as usize * self.channels);
        thread::scope(|scope| {
            let worker = thread::Builder::new()
                .spawn_scoped(scope, || {
                    let mut decoder =
                        OggSeekReader::with_options(Cursor::new(bytes), seek_options(true)).ok()?;
                    let selected = decoder.selected();
                    if selected.info.id != id
                        || selected.info.identification != stream.info.identification
                        || selected.end != stream.end
                    {
                        return None;
                    }
                    decoder.seek(id, split).ok()?;
                    let mut out = BlockOutput::new(id, &self.order, tail, split);
                    while decoder.read_next(|event| out.write(event)).ok()? {}
                    out.complete()
                })
                .ok()?;
            let mut out = BlockOutput::new(id, &self.order, head, 0);
            let leading = (|| {
                if stream.end.emitted_start_granule != 0 {
                    // The streaming reader cannot retroactively timestamp
                    // overlaps on a multi-packet positive-offset first page.
                    // Use the same seekable timing policy for both halves.
                    let mut decoder =
                        OggSeekReader::with_options(Cursor::new(bytes), seek_options(true)).ok()?;
                    let selected = decoder.selected();
                    if selected.info.id != id
                        || selected.info.identification != stream.info.identification
                        || selected.end != stream.end
                    {
                        return None;
                    }
                    while !out.done() && decoder.read_next(|event| out.write(event)).ok()? {}
                } else {
                    let mut decoder = OggReader::with_options(bytes, stream_options());
                    while !out.done() && decoder.read_next(|event| out.write(event)).ok()? {}
                }
                out.complete()
            })();
            let trailing = worker.join().ok()?;
            leading?;
            trailing
        })?;
        // SAFETY: complete() verifies that both scoped decoders filled their
        // complete, disjoint slices before publishing the samples.
        Some(unsafe { output.assume_init() })
    }
}

struct BlockOutput<'a> {
    id: StreamId,
    order: &'a [usize],
    output: &'a mut [MaybeUninit<i16>],
    first: u64,
    written: usize,
    aligned: bool,
}

impl<'a> BlockOutput<'a> {
    fn new(
        id: StreamId,
        order: &'a [usize],
        output: &'a mut [MaybeUninit<i16>],
        first: u64,
    ) -> Self {
        Self {
            id,
            order,
            output,
            first,
            written: 0,
            aligned: true,
        }
    }

    fn write(&mut self, event: OggEvent<'_>) {
        if let OggEvent::Pcm(block) = event
            && block.stream == self.id
            && !self.done()
        {
            let channels = self.order.len();
            if block.start_frame != self.first + (self.written / channels) as u64
                || block.pcm.channels != channels
            {
                self.aligned = false;
                return;
            }
            let count = (block.pcm.frames * channels).min(self.output.len() - self.written);
            let end = self.written + count;
            write_interleaved(
                &block.pcm,
                self.order,
                &mut self.output[self.written..end],
                MaybeUninit::new,
            );
            self.written = end;
        }
    }

    fn done(&self) -> bool {
        self.written == self.output.len()
    }

    fn complete(&self) -> Option<()> {
        (self.done() && self.aligned).then_some(())
    }
}

fn playback_channel_order(channels: usize) -> Vec<usize> {
    let mut order: Vec<_> = (0..channels).collect();
    if let Some(layout) = channel_order(channels as u8) {
        order.sort_by_key(|&index| match layout[index] {
            Channel::Mono | Channel::FrontLeft => 0,
            Channel::FrontRight => 1,
            Channel::FrontCenter => 2,
            Channel::Lfe => 3,
            Channel::RearLeft => 4,
            Channel::RearRight => 5,
            Channel::RearCenter => 6,
            Channel::SideLeft => 7,
            Channel::SideRight => 8,
        });
    }
    order
}

#[inline]
fn write_interleaved<T>(
    block: &PcmBlock<'_>,
    order: &[usize],
    output: &mut [T],
    convert: impl Fn(i16) -> T,
) {
    if order.len() == 2 {
        let left = block.plane(0).unwrap();
        let right = block.plane(1).unwrap();
        for (pair, (&l, &r)) in output
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(left.iter().zip(right))
        {
            *pair = [convert(pcm_to_i16(l)), convert(pcm_to_i16(r))];
        }
    } else {
        for (channel, &source) in order.iter().enumerate() {
            if output.len() <= channel {
                break;
            }
            let samples = block.plane(source).unwrap();
            for (sample, &value) in output[channel..]
                .iter_mut()
                .step_by(order.len())
                .zip(samples)
            {
                *sample = convert(pcm_to_i16(value));
            }
        }
    }
}

#[inline]
fn pcm_to_i16(sample: f32) -> i16 {
    // The mantissa at this exponent has one integer per step. Adding and
    // subtracting the offset rounds to nearest-even like x64 libvorbisfile.
    let scaled = (sample * 32_768.0).clamp(-32_768.0, 32_767.0);
    let offset = 8_388_608.0f32.copysign(scaled);
    (scaled + offset - offset) as i16
}

#[cfg(test)]
mod tests {
    use super::{VorbisIndex, pcm_to_i16, seek_options};

    #[test]
    fn duration_probe_handles_a_continued_final_page() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/media/openitg/company.ogg");
        let mut source = std::io::BufReader::new(std::fs::File::open(path).unwrap());
        let options = seek_options(false);
        let index = VorbisIndex::read(&mut source, options).unwrap();
        let stream = &index.streams()[0];
        assert_eq!(
            VorbisIndex::probe_duration(&mut source, options).unwrap(),
            Some((stream.end.frames, stream.info.identification.sample_rate))
        );
    }

    #[test]
    fn vorbis_pcm16_rounds_clamps_and_matches_every_half_step() {
        for unit in i16::MIN as i32 - 1..=i16::MAX as i32 + 1 {
            for fraction in [0.25, 0.5, 0.75] {
                let scaled = unit as f32 + fraction;
                assert_eq!(
                    pcm_to_i16(scaled / 32_768.0),
                    scaled.round_ties_even() as i16
                );
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn stereo_pcm16_conversion_matches_scalar_at_limits_and_tail() {
        let left = [
            f32::NEG_INFINITY,
            -1.25,
            -1.5 / 32768.0,
            2.5 / 32768.0,
            0.75,
        ];
        let right = [
            f32::INFINITY,
            f32::NAN,
            -2.5 / 32768.0,
            1.5 / 32768.0,
            -0.75,
        ];
        let mut output = [0; 10];
        crate::pcm::write_stereo_pcm16(
            &left,
            &right,
            &mut output,
            crate::pcm::StereoRounding::Nearest,
            pcm_to_i16,
        );
        for (frame, (&left, &right)) in left.iter().zip(&right).enumerate() {
            assert_eq!(output[frame * 2], pcm_to_i16(left));
            assert_eq!(output[frame * 2 + 1], pcm_to_i16(right));
        }
    }
}
