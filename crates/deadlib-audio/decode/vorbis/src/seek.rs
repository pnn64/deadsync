//! Indexed, sample-accurate seeking with one-packet overlap pre-roll.
use crate::{
    CodebookBehavior, DecodeOptions, EosBehavior, Error, Floor0Behavior, Floor1Behavior,
    ImdctBehavior, Limits, Metadata, OggEvent, OggPcm, PacketDecoder, ParseOptions, PcmBlock,
    Residue2Layout, ResidueBehavior, Setup, StreamEnd, StreamId, StreamInfo,
    ogg::{Timing, granule, read_identification, read_metadata},
};
use core::ops::ControlFlow;
use deadlib_audio_decode_ogg::{
    self as container, IndexedPage, OggIndex, PacketCapture, Page, PageReader,
    UNKNOWN_GRANULE_POSITION,
};
use std::io::{Read, Seek, SeekFrom};

#[path = "seek_playback.rs"]
mod playback;
#[path = "seek_reference.rs"]
mod reference;
pub use playback::OggLinearReader;
use playback::probe_boundaries;

/// Indexed seek timeline and synthesis scheduling.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SeekBehavior {
    /// Address the retained PCM of a sequential decode exactly.
    #[default]
    Retained,
    /// Reproduce libvorbisfile's page selection, track-only preroll and clocks.
    /// On malformed endpoints or broadcast offsets its position and output can
    /// differ from a slice of sequential PCM. Codec policies remain separate.
    Libvorbis,
}

#[derive(Clone, Copy, Debug)]
pub struct SeekOptions {
    pub seek_behavior: SeekBehavior,
    pub limits: Limits,
    pub container_limits: container::Limits,
    pub allow_zero_span_granules: bool,
    /// Retain completed audio packets with an unknown page granule.
    pub allow_missing_completed_granules: bool,
    /// Accept a positive initial timestamp derived from the first marked
    /// audio overlap page, even if the second audio packet did not flush
    /// its page as required by Appendix A.2. Seekable readers can establish
    /// this origin before returning PCM. Later granules must still agree
    /// after accounting for VLC's one-frame rounding on interior pages.
    pub allow_initial_page_offset: bool,
    /// For streams with an endpoint patched to this many seconds, bound
    /// that exact timestamp to the final packet's overlap during indexing.
    /// Other timestamps keep normal Vorbis validation.
    pub clamp_eos_seconds: Option<u32>,
    pub eos_behavior: EosBehavior,
    pub residue2_layout: Residue2Layout,
    pub floor0_behavior: Floor0Behavior,
    pub floor1_behavior: Floor1Behavior,
    pub imdct_behavior: ImdctBehavior,
    /// Retain custom-float interpretation through setup parsing and resets.
    pub codebook_behavior: CodebookBehavior,
    pub residue_behavior: ResidueBehavior,
    /// Retained for index parsing and every selected setup reparse.
    pub allow_empty_codebooks: bool,
    /// Retained for every synthesized pre-roll and returned PCM block.
    pub allow_nonfinite: bool,
    /// Explicit legacy endpoint policy. The index knows the final granule in
    /// advance and can trim across earlier packets/pages, including a decreasing
    /// EOS granule. Streaming APIs deliberately do not offer this exception.
    pub trim_to_final_granule: bool,
    /// Retain two mode bits per packet to select the nearest overlap pre-roll
    /// packet without synthesizing the earlier packets in its page interval.
    /// Disabling this saves that index storage and uses page landmarks alone;
    /// both strategies return sample-accurate PCM. Enabled by default.
    pub packet_preroll: bool,
    pub max_index_pages: usize,
    /// Retained Vorbis metadata, setup packets and seek entries. The native
    /// container index has its own page-count bound, separately from this budget.
    pub max_index_memory: usize,
    /// Setup and synthesis elements of the single selected decoder, including
    /// the reference scheduler's retained time arena and packet scratch.
    pub max_stream_memory: usize,
}
impl Default for SeekOptions {
    fn default() -> Self {
        Self {
            seek_behavior: SeekBehavior::Retained,
            limits: Limits::default(),
            container_limits: container::Limits::default(),
            allow_zero_span_granules: false,
            allow_missing_completed_granules: false,
            allow_initial_page_offset: false,
            clamp_eos_seconds: None,
            eos_behavior: EosBehavior::Vorbis,
            residue2_layout: Residue2Layout::Interleaved,
            floor0_behavior: Floor0Behavior::Vorbis,
            floor1_behavior: Floor1Behavior::Vorbis,
            imdct_behavior: ImdctBehavior::Vorbis,
            codebook_behavior: CodebookBehavior::Vorbis,
            residue_behavior: ResidueBehavior::Vorbis,
            allow_empty_codebooks: false,
            allow_nonfinite: false,
            trim_to_final_granule: false,
            packet_preroll: true,
            max_index_pages: 1 << 20,
            max_index_memory: 128 << 20,
            max_stream_memory: 256 << 20,
        }
    }
}
impl SeekOptions {
    fn patched_eos_seconds(&self) -> Option<u32> {
        self.clamp_eos_seconds.filter(|_| {
            self.eos_behavior == EosBehavior::Vorbis
                && self.seek_behavior == SeekBehavior::Retained
                && !self.trim_to_final_granule
        })
    }

    fn matches_patched_eos(&self, granule: u64, rate: u32) -> bool {
        self.patched_eos_seconds()
            .is_some_and(|seconds| granule == u64::from(seconds) * u64::from(rate))
    }

    fn index_validation(self) -> container::ValidationOptions {
        let mut validation = self.validation();
        validation.allow_decreasing_eos_granule |= self.patched_eos_seconds().is_some();
        validation
    }

    fn decoder_limits(self) -> Limits {
        let mut limits = self.limits;
        limits.max_setup_memory = limits.max_setup_memory.min(self.max_stream_memory);
        limits
    }

    fn validation(self) -> container::ValidationOptions {
        container::ValidationOptions {
            allow_zero_span_granules: self.allow_zero_span_granules,
            allow_decreasing_eos_granule: self.trim_to_final_granule
                || self.eos_behavior == EosBehavior::Libvorbis,
            allow_missing_completed_granules: self.allow_missing_completed_granules,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SeekMark {
    granule: u64,
    packet: u64,
    raw_end: u64,
}

#[derive(Clone, Copy)]
enum VlcRounding {
    None,
    Up,
    Down,
}

pub struct SeekStream {
    pub info: StreamInfo,
    pub end: StreamEnd,
    pub comment_error: Option<Error>,
    pub end_padding_frames: u64,
    /// True when the declared endpoint needs the explicit cross-packet policy.
    pub extended_end_trim: bool,
    origin: i128,
    vlc_rounding: VlcRounding,
    setup_packet: Vec<u8>,
    marks: Vec<SeekMark>,
    packet_modes: Vec<u8>,
    first_audio: Option<u64>,
}
impl SeekStream {
    fn rounded_down(&self, gp: u64) -> bool {
        matches!(self.vlc_rounding, VlcRounding::Down)
            && gp != UNKNOWN_GRANULE_POSITION
            && (gp + 1).is_multiple_of((self.info.identification.block_sizes[0] / 4) as u64)
    }

    // Overlaps are sums of quarter blocks, so every untrimmed page ends
    // on the same grid relative to the origin. VLC can mark a page at
    // either the exact quarter-block boundary or one frame below it.
    // Normalize seek anchors as well as validation, never EOS padding or
    // the original headers used to verify the source.
    fn timing_header(&self, mut header: container::PageHeader) -> container::PageHeader {
        let gp = header.granule_position;
        if header.is_eos() || gp == 0 {
            return header;
        }
        let quarter = (self.info.identification.block_sizes[0] / 4) as u64;
        if matches!(self.vlc_rounding, VlcRounding::Up) && gp.is_multiple_of(quarter) {
            header.granule_position -= 1;
        } else if self.rounded_down(gp) {
            header.granule_position += 1;
        }
        header
    }

    /// Half the first audio packet's block size. It establishes overlap
    /// history and is discarded before PCM is returned.
    pub fn priming_frames(&self) -> u64 {
        self.first_audio
            .and_then(|packet| self.packet_block_size(packet))
            .map_or(0, |size| (size / 2) as u64)
    }

    /// First overlap packet start at or after the given retained frame.
    /// A cut inside a packet moves forward. The stream end is excluded.
    /// Requires an index with packet modes enabled.
    pub fn packet_start_at_or_after(&self, frame: u64) -> Result<Option<u64>, Error> {
        if frame >= self.end.emitted_frames {
            return Ok(None);
        }
        if self.packet_modes.is_empty() {
            return Err(Error::Invalid("packet starts require indexed packet modes"));
        }
        if frame == 0 {
            return Ok(Some(0));
        }
        let target = self
            .end
            .emitted_start_granule
            .checked_add(frame)
            .ok_or(Error::LimitExceeded("packet start granule"))?;
        let raw_target = target as i128 - self.origin;
        let (packet, base) = self.preroll_landmark(target);
        let (packet, base) = self.refine_preroll(packet, base, raw_target)?;
        if base as i128 == raw_target {
            return Ok(Some(frame));
        }
        let size = self
            .packet_block_size(packet)
            .ok_or(Error::Invalid("missing indexed pre-roll mode"))?;
        let packet_max = self.packet_modes.len() as u64 * 4;
        let Some(next_size) =
            (packet + 1..packet_max).find_map(|next| self.packet_block_size(next))
        else {
            return Ok(None);
        };
        let start = base as i128 + ((size + next_size) / 4) as i128 + self.origin
            - self.end.emitted_start_granule as i128;
        let start = u64::try_from(start).map_err(|_| Error::Invalid("indexed packet start"))?;
        Ok((start < self.end.emitted_frames).then_some(start))
    }

    fn preroll_landmark(&self, granule: u64) -> (u64, u64) {
        let before = self.marks.partition_point(|mark| mark.granule <= granule);
        before
            .checked_sub(1)
            .map(|n| self.marks[n])
            .map_or((self.first_audio.unwrap_or(3), 0), |mark| {
                (mark.packet, mark.raw_end)
            })
    }

    fn packet_block_size(&self, number: u64) -> Option<usize> {
        let byte = *self.packet_modes.get(usize::try_from(number / 4).ok()?)?;
        match (byte >> ((number & 3) * 2)) & 3 {
            1 => Some(self.info.identification.block_sizes[0]),
            2 => Some(self.info.identification.block_sizes[1]),
            _ => None,
        }
    }
    fn refine_preroll(
        &self,
        mut packet: u64,
        mut raw_end: u64,
        target: i128,
    ) -> Result<(u64, u64), Error> {
        let mut previous = self
            .packet_block_size(packet)
            .ok_or(Error::Invalid("missing indexed pre-roll mode"))?;
        let mut next = packet
            .checked_add(1)
            .ok_or(Error::LimitExceeded("packet count"))?;
        while usize::try_from(next / 4).is_ok_and(|byte| byte < self.packet_modes.len()) {
            if let Some(size) = self.packet_block_size(next) {
                let end = raw_end
                    .checked_add(((previous + size) / 4) as u64)
                    .ok_or(Error::LimitExceeded("raw frame count"))?;
                if end as i128 > target {
                    break;
                }
                packet = next;
                raw_end = end;
                previous = size;
            }
            next = next
                .checked_add(1)
                .ok_or(Error::LimitExceeded("packet count"))?;
        }
        Ok((packet, raw_end))
    }
}

/// Container-validated index with full Vorbis headers and mode/granule timing.
/// Construction scans packet prefixes, not floors, residues or PCM. Malformed
/// audio payloads can still fail when synthesized. Unknown codecs are omitted.
/// The source must remain byte-for-byte identical while this index is reused.
pub struct VorbisIndex {
    container: OggIndex,
    streams: Vec<SeekStream>,
    memory: usize,
    options: SeekOptions,
}
impl VorbisIndex {
    /// Probe the first logical stream's duration from verified boundary pages.
    /// An unusual layout returns `None` so the caller can build the full index.
    /// Playback and seeks still validate the complete stream.
    pub fn probe_duration<R: Read + Seek>(
        reader: &mut R,
        mut options: SeekOptions,
    ) -> Result<Option<(u64, u32)>, Error> {
        if options.trim_to_final_granule
            || options.allow_missing_completed_granules
            || options.eos_behavior != EosBehavior::Vorbis
        {
            return Ok(None);
        }
        options.packet_preroll = false;
        Ok(probe_boundaries(reader, options, false, false)?
            .map(|probe| (probe.frames(), probe.rate())))
    }

    /// Duration of a CRC-verified stream whose final continuation may have
    /// lost its starting page. Use after the strict duration probe defers.
    pub fn probe_recoverable_duration<R: Read + Seek>(
        reader: &mut R,
        mut options: SeekOptions,
    ) -> Result<Option<(u64, u32)>, Error> {
        if options.trim_to_final_granule || options.eos_behavior != EosBehavior::Vorbis {
            return Ok(None);
        }
        options.packet_preroll = false;
        Ok(probe_boundaries(reader, options, false, true)?
            .map(|probe| (probe.frames(), probe.rate())))
    }

    /// Scan a single stream's verified prefix for an application that accepts
    /// a missing or physically truncated final EOS page and CRC/forward page
    /// losses after validated headers. Surviving pages require valid framing,
    /// forward sequence and codec timing. Incomplete final packets are discarded;
    /// non-EOF IO errors remain errors. A complete EOS stream is accepted too.
    /// No partial container index is returned. Known granules restore the source
    /// clock, so lost pages shorten PCM without shortening their declared span.
    ///
    /// The duration uses the same source clock as
    /// `OggLinearReader::try_open_recovering`, including explicitly enabled
    /// missing-granule compatibility. This performs a forward scan, unlike
    /// the bounded duration probes. The source position afterwards is unspecified.
    pub fn probe_recovered_duration<R: Read + Seek>(
        reader: &mut R,
        options: SeekOptions,
    ) -> Result<(u64, u32), Error> {
        let probe = playback::probe_recovered(reader, options, false)?;
        Ok((probe.frames(), probe.rate()))
    }

    /// Probe a forward preview cut with the demuxer's priming-packet clock.
    /// Outer None means the file needs a complete index.
    pub fn probe_preview_start<R: Read + Seek>(
        reader: &mut R,
        start_sec: f64,
        options: SeekOptions,
    ) -> Result<Option<Option<f64>>, Error> {
        if options.allow_missing_completed_granules
            || options.trim_to_final_granule
            || options.eos_behavior != EosBehavior::Vorbis
        {
            return Ok(None);
        }
        playback::probe_preview_start(reader, start_sec, options)
    }

    pub fn read<R: Read + Seek>(reader: &mut R, options: SeekOptions) -> Result<Self, Error> {
        Self::read_inner(reader, options, false).map(|(index, _)| index)
    }

    fn read_inner<R: Read + Seek>(
        reader: &mut R,
        options: SeekOptions,
        retain_setup: bool,
    ) -> Result<(Self, Option<Setup>), Error> {
        if options.trim_to_final_granule && options.eos_behavior == EosBehavior::Libvorbis {
            return Err(Error::Invalid("conflicting Vorbis end-trim policies"));
        }
        reader
            .seek(SeekFrom::Start(0))
            .map_err(container::Error::from)?;
        let mut builder = IndexBuilder::new(options, retain_setup);
        let container = OggIndex::read_with_events(
            &mut *reader,
            container::IndexOptions {
                container_limits: options.container_limits,
                max_pages: options.max_index_pages,
                validation: options.index_validation(),
            },
            |event| match event {
                container::IndexEvent::Packet { page, packet } => builder.packet(page, packet),
                container::IndexEvent::Page { page, offset } => builder.page(page, offset),
            },
        )?;
        Ok((
            Self {
                container,
                streams: builder.streams,
                memory: builder.memory,
                options,
            },
            builder.first_setup,
        ))
    }
    pub fn streams(&self) -> &[SeekStream] {
        &self.streams
    }
    pub fn stream(&self, id: StreamId) -> Option<&SeekStream> {
        self.streams.iter().find(|s| s.info.id == id)
    }
    pub fn container(&self) -> &OggIndex {
        &self.container
    }
    /// Retained container and Vorbis index elements, excluding allocator overhead.
    pub fn storage_bytes(&self) -> usize {
        self.container.storage_bytes() + self.memory
    }
}

// Mode vectors survive setup parsing for each indexed stream. An opening
// reader can also reuse the parsed setup when the source has just one stream.
struct BuildingStream {
    stream: usize,
    modes: Vec<crate::Mode>,
    setup_page: Option<u64>,
    previous_size: usize,
    last_audio: Option<u64>,
    timing: Timing,
}
struct IndexBuilder {
    streams: Vec<SeekStream>,
    active: Vec<BuildingStream>,
    memory: usize,
    options: SeekOptions,
    retain_setup: bool,
    first_setup: Option<Setup>,
}
impl IndexBuilder {
    fn new(options: SeekOptions, retain_setup: bool) -> Self {
        Self {
            streams: Vec::new(),
            active: Vec::new(),
            memory: 0,
            options,
            retain_setup,
            first_setup: None,
        }
    }

    fn packet(&mut self, page: Page<'_>, packet: container::Packet<'_>) -> Result<(), Error> {
        self.packet_inner(page, packet, false)
    }

    // Transport recovery validates the next known granule after all surviving
    // packets on its page have contributed their overlap spans.
    fn recovered_packet(
        &mut self,
        page: Page<'_>,
        packet: container::Packet<'_>,
    ) -> Result<(), Error> {
        self.packet_inner(page, packet, true)
    }

    fn packet_inner(
        &mut self,
        page: Page<'_>,
        packet: container::Packet<'_>,
        defer_clock: bool,
    ) -> Result<(), Error> {
        let options = self.options;
        let mut header = page.header();
        if defer_clock {
            header.granule_position = UNKNOWN_GRANULE_POSITION;
        }
        let ends_packet = page.lacing().last().is_none_or(|&n| n < 255);
        if packet.info.first_in_stream {
            let Some(identification) =
                read_identification(packet.data, header, page.bytes().len())?
            else {
                return Ok(());
            };
            if !self.streams.is_empty() {
                // Never retain a full setup while parsing a second one.
                self.retain_setup = false;
                self.first_setup = None;
            }
            let id = StreamId {
                serial: packet.info.serial,
                chain: packet.info.chain,
            };
            reserve_index(
                &mut self.streams,
                1,
                &mut self.memory,
                options.max_index_memory,
            )?;
            crate::reserve(&mut self.active, 1)?;
            self.active.push(BuildingStream {
                stream: self.streams.len(),
                modes: Vec::new(),
                setup_page: None,
                previous_size: 0,
                last_audio: None,
                timing: Timing::with_options(options.trim_to_final_granule, options.eos_behavior),
            });
            self.streams.push(SeekStream {
                info: StreamInfo {
                    id,
                    identification,
                    metadata: Metadata::default(),
                },
                end: StreamEnd {
                    stream: id,
                    frames: 0,
                    emitted_frames: 0,
                    emitted_start_granule: 0,
                    start_granule: 0,
                    end_granule: 0,
                },
                comment_error: None,
                end_padding_frames: 0,
                extended_end_trim: false,
                origin: 0,
                vlc_rounding: VlcRounding::None,
                setup_packet: Vec::new(),
                marks: Vec::new(),
                packet_modes: Vec::new(),
                first_audio: None,
            });
            return Ok(());
        }
        let Some(state) = self
            .active
            .iter_mut()
            .find(|state| self.streams[state.stream].info.id.serial == packet.info.serial)
        else {
            return Ok(());
        };
        let stream = &mut self.streams[state.stream];
        match packet.info.number {
            1 => {
                let (metadata, error) = read_metadata(
                    packet.data,
                    options.limits,
                    options.max_index_memory - self.memory,
                )?;
                charge(
                    &mut self.memory,
                    metadata.storage_bytes(),
                    options.max_index_memory,
                )?;
                stream.info.metadata = metadata;
                stream.comment_error = error;
                if packet.info.granule_position.is_some_and(|gp| gp != 0) {
                    return Err(Error::Invalid("comment page granule"));
                }
            }
            2 => {
                if packet.info.granule_position != Some(0) || !ends_packet {
                    return Err(Error::Invalid(
                        "setup header must finish its page at granule zero",
                    ));
                }
                let setup = Setup::parse_with_playback_tables(
                    packet.data,
                    &stream.info.identification,
                    ParseOptions {
                        limits: options.decoder_limits(),
                        allow_empty_codebooks: options.allow_empty_codebooks,
                        codebook_behavior: options.codebook_behavior,
                        residue_behavior: options.residue_behavior,
                    },
                    self.retain_setup,
                )?;
                check_decoder_memory(&setup, options)?;
                reserve_index(
                    &mut stream.setup_packet,
                    packet.data.len(),
                    &mut self.memory,
                    options.max_index_memory,
                )?;
                stream.setup_packet.extend_from_slice(packet.data);
                if self.retain_setup {
                    crate::reserve(&mut state.modes, setup.modes().len())?;
                    state.modes.extend_from_slice(setup.modes());
                    self.first_setup = Some(setup);
                } else {
                    state.modes = setup.into_modes();
                }
                state.setup_page = Some(packet.info.end_page_offset);
            }
            _ => {
                if state.modes.is_empty() {
                    return Err(Error::Invalid("audio before Vorbis setup"));
                }
                if Some(packet.info.start_page_offset) == state.setup_page {
                    return Err(Error::Invalid("audio must begin on a fresh page"));
                }
                let block_sizes = stream.info.identification.block_sizes;
                let mode = crate::decoder::declared_mode(&state.modes, packet.data);
                state
                    .timing
                    .observe_packet(mode.map(|(long, _)| block_sizes[long as usize]))?;
                if packet.data.len() > options.limits.max_packet_bytes {
                    return Err(Error::LimitExceeded("audio packet bytes"));
                }
                let Some((long, _)) =
                    mode.filter(|&(long, width)| !long || width < 6 || packet.data.len() >= 2)
                else {
                    state.timing.discard_packet();
                    return Ok(());
                };
                let block_size = block_sizes[long as usize];
                let frames = if state.previous_size == 0 {
                    0
                } else {
                    (state.previous_size + block_size) / 4
                };
                // Some muxers (including FFmpeg's Ogg muxer) pack the second
                // audio packet together with more packets even when the
                // stream starts at a positive timestamp. The first marked
                // overlap page determines the origin by its full raw span.
                // No PCM has escaped the seekable header/mode scan, so the
                // preceding overlaps can safely be assigned this timestamp.
                // Do not reinterpret an EOS (which may contain padding), a
                // later mismatch, or the explicit libvorbis reference clock.
                if options.allow_initial_page_offset
                    && options.eos_behavior == EosBehavior::Vorbis
                    && !defer_clock
                    && !header.is_eos()
                    && packet.info.granule_position.is_some()
                    && stream.marks.last().is_none_or(|mark| mark.raw_end == 0)
                    && state.timing.origin.unwrap_or(0) == 0
                {
                    let raw_end = state
                        .timing
                        .raw_end
                        .checked_add(frames as u64)
                        .ok_or(Error::LimitExceeded("PCM frame position"))?;
                    let end = granule(header.granule_position)?;
                    if raw_end != 0 && end > raw_end {
                        let offset = end - raw_end;
                        state.timing.origin = Some(offset as i128);
                        let quarter = (block_sizes[0] / 4) as u64;
                        if (offset == quarter || offset + 1 == quarter)
                            && options.seek_behavior == SeekBehavior::Retained
                            && stream
                                .info
                                .metadata
                                .values(b"ENCODER")
                                .any(|value| value.eq_ignore_ascii_case(b"VLC media player"))
                        {
                            stream.vlc_rounding = if offset == quarter {
                                VlcRounding::Down
                            } else {
                                VlcRounding::Up
                            };
                        }
                    }
                }
                // A patched timestamp must not crop every packet on its
                // page. Accumulate all overlaps before applying padding.
                let defer_eos = header.is_eos()
                    && options.matches_patched_eos(
                        header.granule_position,
                        stream.info.identification.sample_rate,
                    );
                if defer_eos {
                    header.granule_position = UNKNOWN_GRANULE_POSITION;
                }
                state.timing.advance(
                    state.timing.raw_end,
                    frames,
                    packet.info.granule_position.is_some() && !defer_clock && !defer_eos,
                    stream.timing_header(header),
                    ends_packet,
                )?;
                state.previous_size = block_size;
                let number = packet.info.number;
                if options.packet_preroll {
                    let byte = usize::try_from(number / 4)
                        .ok()
                        .and_then(|n| n.checked_add(1))
                        .ok_or(Error::LimitExceeded("packet-mode index"))?;
                    if byte > stream.packet_modes.len() {
                        let extra = byte - stream.packet_modes.len();
                        reserve_index(
                            &mut stream.packet_modes,
                            extra,
                            &mut self.memory,
                            options.max_index_memory,
                        )?;
                        stream.packet_modes.resize(byte, 0);
                    }
                    let code = 1 + u8::from(block_size == block_sizes[1]);
                    stream.packet_modes[byte - 1] |= code << ((number & 3) * 2);
                }
                stream.first_audio.get_or_insert(number);
                state.last_audio = Some(number);
            }
        }
        Ok(())
    }
    fn page(&mut self, page: Page<'_>, offset: u64) -> Result<(), Error> {
        let mut header = page.header();
        let Some(active) = self
            .active
            .iter()
            .position(|state| self.streams[state.stream].info.id.serial == header.serial)
        else {
            return Ok(());
        };
        let state = &mut self.active[active];
        let stream = &mut self.streams[state.stream];
        let completed = page.completed_packets();
        if header.is_eos()
            && completed != 0
            && state.last_audio.is_some()
            && self.options.matches_patched_eos(
                header.granule_position,
                stream.info.identification.sample_rate,
            )
        {
            state.timing.clamp_eos(&mut header)?;
        }
        let header = state
            .timing
            .completed_page_header(stream.timing_header(header), completed)?;
        if state.modes.is_empty() {
            if header.granule_position != 0 && header.granule_position != UNKNOWN_GRANULE_POSITION {
                return Err(Error::Invalid("nonzero Vorbis header granule"));
            }
        } else if Some(offset) == state.setup_page {
            if header.granule_position != 0 {
                return Err(Error::Invalid("setup page granule"));
            }
        } else if (completed != 0 && header.granule_position != UNKNOWN_GRANULE_POSITION)
            || header.is_eos()
        {
            state.timing.check_page(header)?;
            let header = state.timing.resolve_eos_page(header);
            if let Some(packet) = state.last_audio
                && !(header.is_eos() && self.options.eos_behavior == EosBehavior::Libvorbis)
                && stream
                    .marks
                    .last()
                    .is_none_or(|mark| header.granule_position >= mark.granule)
            {
                reserve_index(
                    &mut stream.marks,
                    1,
                    &mut self.memory,
                    self.options.max_index_memory,
                )?;
                stream.marks.push(SeekMark {
                    granule: granule(header.granule_position)?,
                    packet,
                    raw_end: state.timing.raw_end,
                });
            }
        }
        if header.is_eos() {
            if state.modes.is_empty() {
                return Err(Error::Invalid("EOS before all Vorbis headers"));
            }
            stream.end = state.timing.end(stream.info.id, header)?;
            (stream.end_padding_frames, stream.extended_end_trim) =
                state.timing.end_padding(header)?;
            stream.origin = state.timing.origin.unwrap_or(0);
            self.active.swap_remove(active);
        }
        Ok(())
    }
}

#[inline]
fn emit_retained_block(
    stream: &SeekStream,
    origin: i128,
    position: &mut u64,
    block: PcmBlock<'_>,
    emit: &mut impl FnMut(OggEvent<'_>),
) -> Result<(), Error> {
    let start = origin + block.start_frame as i128;
    let emitted_start = stream.end.emitted_start_granule as i128;
    let target = emitted_start + *position as i128;
    let effective_end = emitted_start + stream.end.emitted_frames as i128;
    let skip = (target - start).clamp(0, block.frames as i128) as usize;
    let keep = (effective_end - start).clamp(0, block.frames as i128) as usize;
    if skip > keep {
        return Err(Error::Invalid("seek trim interval"));
    }
    if skip != keep {
        if start + skip as i128 != target {
            return Err(Error::Invalid("seek PCM discontinuity"));
        }
        let start_frame = *position;
        *position += (keep - skip) as u64;
        emit(OggEvent::Pcm(OggPcm {
            stream: stream.info.id,
            sample_rate: stream.info.identification.sample_rate,
            start_frame,
            start_granule: target as u64,
            pcm: block.crop(skip, keep),
        }));
    }
    Ok(())
}

fn packet_decoder(setup: Setup, options: SeekOptions) -> Result<PacketDecoder, Error> {
    PacketDecoder::with_options(
        setup,
        DecodeOptions {
            limits: options.decoder_limits(),
            residue2_layout: options.residue2_layout,
            floor0_behavior: options.floor0_behavior,
            floor1_behavior: options.floor1_behavior,
            imdct_behavior: options.imdct_behavior,
            allow_nonfinite: options.allow_nonfinite,
        },
    )
}

fn check_decoder_memory(setup: &Setup, options: SeekOptions) -> Result<(), Error> {
    let decode = if options.seek_behavior == SeekBehavior::Libvorbis {
        reference::required_storage(setup)
    } else {
        PacketDecoder::required_storage(setup)
    };
    if decode > options.limits.max_decode_memory {
        return Err(Error::LimitExceeded("decode memory"));
    }
    if setup
        .storage_bytes()
        .checked_add(decode)
        .is_none_or(|n| n > options.max_stream_memory)
    {
        return Err(Error::LimitExceeded("selected stream memory"));
    }
    Ok(())
}
fn charge(memory: &mut usize, amount: usize, limit: usize) -> Result<(), Error> {
    *memory = memory
        .checked_add(amount)
        .filter(|&n| n <= limit)
        .ok_or(Error::LimitExceeded("Vorbis seek index memory"))?;
    Ok(())
}
fn reserve_index<T>(
    values: &mut Vec<T>,
    count: usize,
    memory: &mut usize,
    limit: usize,
) -> Result<(), Error> {
    let required = values
        .len()
        .checked_add(count)
        .ok_or(Error::LimitExceeded("Vorbis seek index memory"))?;
    if required <= values.capacity() {
        return Ok(());
    }
    let old = values.capacity();
    let maximum = old + (limit - *memory) / core::mem::size_of::<T>();
    if required > maximum {
        return Err(Error::LimitExceeded("Vorbis seek index memory"));
    }
    let target = old.saturating_mul(2).max(4).max(required).min(maximum);
    values
        .try_reserve_exact(target - values.len())
        .map_err(|_| Error::Allocation)?;
    charge(
        memory,
        (values.capacity() - old) * core::mem::size_of::<T>(),
        limit,
    )
}
fn read_page<'a, R: Read + Seek>(
    reader: &'a mut PageReader<R>,
    entry: &IndexedPage,
) -> Result<Page<'a>, Error> {
    if reader.position() != entry.offset {
        reader.seek(entry.offset)?;
    }
    let page = reader
        .next_page()?
        .ok_or(Error::Container(container::Error::Truncated))?;
    if page.offset != entry.offset
        || page.page.header() != entry.header
        || page.page.bytes().len() != entry.length as usize
    {
        return Err(Error::Invalid("source changed after Ogg indexing"));
    }
    Ok(page.page)
}

/// Seekable native Vorbis decoder. Select each logical stream independently;
/// no implicit resampling or combined timestamp across incompatible chains.
/// Repeated seeks in the same stream retain setup, tables and synthesis scratch.
/// A seek selects one pre-roll packet; synthesis/discard happens in read_next.
pub struct OggSeekReader<R> {
    pages: PageReader<R>,
    index: VorbisIndex,
    selected: Option<usize>,
    decoder: Option<PacketDecoder>,
    reference: Option<reference::ReferenceSeek>,
    capture: PacketCapture,
    next_page: usize,
    page_pending: bool,
    prime_packet: u64,
    primed: bool,
    last_span: u64,
    position: u64,
    announce: bool,
    finished: bool,
    end_seek: bool,
    failed: bool,
}
impl<R: Read + Seek> OggSeekReader<R> {
    pub fn new(reader: R) -> Result<Self, Error> {
        Self::with_options(reader, SeekOptions::default())
    }
    pub fn with_options(reader: R, options: SeekOptions) -> Result<Self, Error> {
        Self::try_with_options(reader, options).map_err(|(_, error)| error)
    }
    /// Returns the original source when full indexing or setup fails. Its
    /// position is unspecified after an unsuccessful open.
    pub fn try_with_options(mut reader: R, options: SeekOptions) -> Result<Self, (R, Error)> {
        let (index, setup) = match VorbisIndex::read_inner(
            &mut reader,
            options,
            options.seek_behavior == SeekBehavior::Retained,
        ) {
            Ok(prepared) => prepared,
            Err(error) => return Err((reader, error)),
        };
        Self::try_with_index_and_setup(reader, index, setup)
    }
    /// The supplied source must be the immutable source used to build index.
    pub fn with_index(reader: R, index: VorbisIndex) -> Result<Self, Error> {
        Self::try_with_index_and_setup(reader, index, None).map_err(|(_, error)| error)
    }

    fn try_with_index_and_setup(
        reader: R,
        index: VorbisIndex,
        setup: Option<Setup>,
    ) -> Result<Self, (R, Error)> {
        let Some(stream) = index.streams.first() else {
            return Err((reader, Error::Invalid("no Vorbis streams")));
        };
        let id = stream.info.id;
        let limits = index.options.container_limits;
        let validation = index.options.index_validation();
        let decoder = match setup
            .map(|setup| packet_decoder(setup, index.options))
            .transpose()
        {
            Ok(decoder) => decoder,
            Err(error) => return Err((reader, error)),
        };
        let mut out = Self {
            pages: PageReader::new(reader),
            index,
            selected: decoder.as_ref().map(|_| 0),
            decoder,
            reference: None,
            capture: PacketCapture::with_validation(id.serial, limits, validation),
            next_page: 0,
            page_pending: false,
            prime_packet: 0,
            primed: false,
            last_span: 0,
            position: 0,
            announce: true,
            finished: false,
            end_seek: false,
            failed: false,
        };
        if let Err(error) = out.seek(id, 0) {
            return Err((out.into_inner(), error));
        }
        Ok(out)
    }
    pub fn index(&self) -> &VorbisIndex {
        &self.index
    }
    pub fn selected(&self) -> &SeekStream {
        &self.index.streams[self.selected.unwrap()]
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    pub fn decoder_storage_bytes(&self) -> usize {
        if let Some(reference) = &self.reference {
            return reference.storage_bytes();
        }
        self.decoder
            .as_ref()
            .map_or(0, |d| d.setup().storage_bytes() + d.storage_bytes())
    }
    /// Seek by retained frame within a logical stream, allowing its exact end.
    /// Invalid arguments leave the cursor usable. A successful seek also resets
    /// a terminal read error; IO/setup errors during seek remain terminal.
    pub fn seek(&mut self, id: StreamId, frame: u64) -> Result<(), Error> {
        let stream_id = self
            .index
            .streams
            .iter()
            .position(|s| s.info.id == id)
            .ok_or(Error::Invalid("unknown Vorbis seek stream"))?;
        let stream = &self.index.streams[stream_id];
        if frame > stream.end.frames {
            return Err(Error::Invalid("seek beyond Vorbis end"));
        }
        if self.index.options.seek_behavior == SeekBehavior::Libvorbis {
            let result = self.seek_reference(stream_id, frame);
            self.failed = result.is_err();
            return result;
        }
        let result = (|| {
            if self.selected != Some(stream_id) || self.decoder.is_none() {
                self.decoder = None;
                let setup = Setup::parse_with_options(
                    &stream.setup_packet,
                    &stream.info.identification,
                    ParseOptions {
                        limits: self.index.options.decoder_limits(),
                        allow_empty_codebooks: self.index.options.allow_empty_codebooks,
                        codebook_behavior: self.index.options.codebook_behavior,
                        residue_behavior: self.index.options.residue_behavior,
                    },
                )?;
                check_decoder_memory(&setup, self.index.options)?;
                self.decoder = Some(packet_decoder(setup, self.index.options)?);
            }
            self.selected = Some(stream_id);
            let target = stream
                .end
                .emitted_start_granule
                .checked_add(frame)
                .ok_or(Error::LimitExceeded("seek granule"))?;
            let (mut packet, mut base) = stream.preroll_landmark(target);
            if self.index.options.packet_preroll && frame < stream.end.emitted_frames {
                (packet, base) =
                    stream.refine_preroll(packet, base, target as i128 - stream.origin)?;
            }
            self.prime_packet = packet;
            self.primed = false;
            self.last_span = 0;
            self.position = if self.index.options.eos_behavior == EosBehavior::Libvorbis
                && frame > stream.end.emitted_frames
            {
                stream.end.frames
            } else {
                frame
            };
            self.announce = true;
            self.finished = false;
            self.end_seek = if self.index.options.eos_behavior == EosBehavior::Libvorbis {
                frame >= stream.end.emitted_frames
            } else {
                frame == stream.end.frames
            };
            self.page_pending = false;
            self.decoder.as_mut().unwrap().reset_at(base);
            if !self.end_seek {
                let start = self
                    .index
                    .container
                    .packet_start_page(id.serial, packet)
                    .ok_or(Error::Invalid("missing seek pre-roll packet"))?;
                let entries = self.index.container.pages(id.serial).unwrap();
                self.next_page = entries.partition_point(|page| page.offset < start.offset);
                self.capture.reset_at(start);
                self.pages.seek(start.offset)?;
            }
            Ok(())
        })();
        self.failed = result.is_err();
        result
    }
    /// Process at most one selected-stream page. All output begins at the exact
    /// requested retained frame. Start/end events are repeated after each seek;
    /// StreamEnd describes the whole logical stream, not only the sought suffix.
    /// With `SeekBehavior::Libvorbis`, process through the next nonempty
    /// synthesis queue (which may require multiple pages); positions follow
    /// reference clock updates rather than a retained sequential PCM slice.
    pub fn read_next(&mut self, emit: impl FnMut(OggEvent<'_>)) -> Result<bool, Error> {
        self.read_step(false, emit)
    }
    /// Process at most one selected-stream page and synthesize at most one
    /// packet at/after seek pre-roll. Returns true on progress, including a
    /// priming/discarded packet or a page fragment that emits no PCM; false only
    /// after StreamEnd. PCM is one complete overlap block, possibly trimmed at
    /// the requested start/end. Consume that block before the next call.
    ///
    /// The verified page stays buffered without copying, rereading or repeated
    /// CRC work. Calls may alternate with read_next, which drains the remaining
    /// page. Page granule and EOS validation occur when its final fragment is
    /// consumed; output remains provisional until those checks complete.
    /// Reference seek mode has the same behavior as its `read_next`: return
    /// the next queued PCM block, skipping discarded/priming packets and pages.
    pub fn read_packet(&mut self, emit: impl FnMut(OggEvent<'_>)) -> Result<bool, Error> {
        self.read_step(true, emit)
    }
    fn read_step(
        &mut self,
        one_packet: bool,
        mut emit: impl FnMut(OggEvent<'_>),
    ) -> Result<bool, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.finished {
            return Ok(false);
        }
        let result = self.read_inner(one_packet, &mut emit);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn read_inner(
        &mut self,
        one_packet: bool,
        emit: &mut impl FnMut(OggEvent<'_>),
    ) -> Result<bool, Error> {
        if self.index.options.seek_behavior == SeekBehavior::Libvorbis {
            return self.read_reference(emit);
        }
        let stream = &self.index.streams[self.selected.unwrap()];
        if self.announce {
            if let Some(error) = &stream.comment_error {
                emit(OggEvent::CommentError {
                    stream: stream.info.id,
                    error: error.clone(),
                });
            }
            emit(OggEvent::StreamStart(&stream.info));
            self.announce = false;
        }
        if self.end_seek {
            emit(OggEvent::StreamEnd(stream.end));
            self.finished = true;
            return Ok(true);
        }
        let entries = self.index.container.pages(stream.info.id.serial).unwrap();
        let entry = entries
            .get(self.next_page)
            .ok_or(Error::Container(container::Error::Truncated))?;
        let page = if self.page_pending {
            self.pages
                .current_page()
                .ok_or(Error::Invalid("missing paused seek page"))?
                .page
        } else {
            read_page(&mut self.pages, entry)?
        };
        let mut failure = None;
        let decoder = self.decoder.as_mut().unwrap();
        let complete = self.capture.push_page_until(page, entry.offset, |packet| {
            if failure.is_some() || packet.info.number.unwrap() < self.prime_packet {
                return ControlFlow::Continue(());
            }
            let result = (|| {
                let Some(block) = decoder.decode(packet.data)? else {
                    return Ok(());
                };
                if !self.primed {
                    if packet.info.number != Some(self.prime_packet) || block.frames != 0 {
                        return Err(Error::Invalid("seek pre-roll packet mismatch"));
                    }
                    self.primed = true;
                    return Ok(());
                }
                self.last_span = block.frames as u64;
                emit_retained_block(stream, stream.origin, &mut self.position, block, emit)
            })();
            if let Err(error) = result {
                failure = Some(error);
            }
            if one_packet {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        if let Some(error) = failure {
            return Err(error);
        }
        self.page_pending = !complete;
        if !complete {
            return Ok(true);
        }
        self.next_page += 1;
        if self.primed
            && ((page.completed_packets() != 0
                && page.header().granule_position != UNKNOWN_GRANULE_POSITION)
                || page.header().is_eos())
        {
            // The first packet establishes overlap without emitting samples.
            // Its zero granule precedes any offset inferred from later output.
            let expected = if decoder.position() == 0 {
                0
            } else {
                stream.origin + decoder.position() as i128
            };
            // read_page verified the original header against the index.
            // Validate synthesis against its resolved endpoint, including
            // inferred and clamped final granules.
            let actual = if page.header().is_eos() {
                stream.end.end_granule as i128
            } else {
                granule(stream.timing_header(page.header()).granule_position)? as i128
            };
            if page.header().is_eos() {
                if self.index.options.eos_behavior == EosBehavior::Vorbis
                    && (actual > expected
                        || (!stream.extended_end_trim
                            && actual < expected - self.last_span as i128))
                {
                    return Err(Error::Invalid("seek EOS granule"));
                }
            } else if actual != expected {
                return Err(Error::Invalid("seek page granule"));
            }
        }
        if page.header().is_eos() {
            self.capture.finish()?;
            if self.position != stream.end.emitted_frames {
                return Err(Error::Invalid("seek final sample count"));
            }
            emit(OggEvent::StreamEnd(stream.end));
            self.finished = true;
        }
        Ok(true)
    }
    pub fn into_inner(self) -> R {
        self.pages.into_inner()
    }
    /// Retain the validated index when moving the source to another reader.
    pub fn into_parts(self) -> (R, VorbisIndex) {
        (self.pages.into_inner(), self.index)
    }
}
