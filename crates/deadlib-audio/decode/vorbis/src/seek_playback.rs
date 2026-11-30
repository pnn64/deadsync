//! Bounded opening, packet-aligned previews and linear packet playback.
use super::{
    EosBehavior, Error, IndexBuilder, OggEvent, PacketDecoder, SeekBehavior, SeekOptions,
    SeekStream, Setup, StreamEnd, emit_retained_block, granule, packet_decoder,
};
use core::ops::ControlFlow;
use deadlib_audio_decode_ogg::{
    self as container, PacketCapture, Page, PageReader, SyncMode, UNKNOWN_GRANULE_POSITION,
};
use std::io::{Read, Seek, SeekFrom};

pub(super) fn probe_preview_start<R: Read + Seek>(
    reader: &mut R,
    start_sec: f64,
    mut options: SeekOptions,
) -> Result<Option<Option<f64>>, Error> {
    options.packet_preroll = true;
    let Some(probe) = probe_boundaries(reader, options, false, true)? else {
        return Ok(None);
    };
    let stream = &probe.stream;
    let rate = f64::from(stream.info.identification.sample_rate);
    let priming = stream.priming_frames();
    let target = ((start_sec * rate).ceil() as u64).saturating_sub(priming);
    if priming == 0 {
        return Ok(None);
    }
    if target >= stream.end.emitted_frames {
        return Ok(Some(None));
    }
    let to_seconds = |frame: u64| (frame + priming) as f64 / rate;
    let Some(first) = probe.prefix_end_page else {
        return Ok(Some(
            stream.packet_start_at_or_after(target)?.map(to_seconds),
        ));
    };
    let gp = stream
        .end
        .emitted_start_granule
        .checked_add(target)
        .ok_or(Error::LimitExceeded("preview granule"))?;
    if gp < first.header.granule_position {
        return Ok(stream
            .packet_start_at_or_after(target)?
            .map(|frame| Some(to_seconds(frame))));
    }
    let Some(base) = container::find_granule(
        reader,
        first.offset..probe.physical_len,
        stream.info.id.serial,
        gp,
    )?
    else {
        return Ok(None);
    };
    let mut pages = PageReader::with_mode(reader, SyncMode::Recover);
    pages.seek(base.offset)?;
    let mut capture = PacketCapture::with_validation(
        stream.info.id.serial,
        options.container_limits,
        options.validation(),
    );
    let block_sizes = stream.info.identification.block_sizes;
    let block_size = |data: &[u8]| {
        crate::decoder::declared_mode(&probe.modes, data)
            .filter(|&(long, width)| !long || width < 6 || data.len() >= 2)
            .map(|(long, _)| block_sizes[long as usize])
    };
    let Some(page) = pages.next_page()? else {
        return Ok(None);
    };
    let mut previous = None;
    capture.push_page(page.page, page.offset, |packet| {
        if let Some(size) = block_size(packet.data) {
            previous = Some(size);
        }
    })?;
    let Some(mut previous) = previous else {
        return Ok(None);
    };
    let mut at = base.header.granule_position;
    let mut next_sequence = base.header.sequence.wrapping_add(1);
    let mut reanchoring = false;
    for _ in 0..16 {
        let Some(located) = pages.next_page()? else {
            return Ok(None);
        };
        let page = located.page;
        let header = page.header();
        if header.serial != stream.info.id.serial || header.is_bos() {
            return Ok(None);
        }
        if header.sequence != next_sequence {
            capture.reset();
            reanchoring = true;
        }
        next_sequence = header.sequence.wrapping_add(1);
        let mut found = None;
        let mut last_span = 0;
        let mut bad = false;
        capture.push_page(page, located.offset, |packet| {
            let Some(size) = block_size(packet.data) else {
                return;
            };
            if at >= gp && found.is_none() {
                found = Some(at);
            }
            last_span = ((previous + size) / 4) as u64;
            if let Some(next) = at.checked_add(last_span) {
                at = next;
            } else {
                bad = true;
            }
            previous = size;
        })?;
        if bad {
            return Ok(None);
        }
        if header.is_eos() {
            if header.granule_position != stream.end.end_granule
                || (!reanchoring && header.granule_position > at)
                || header.granule_position < at.saturating_sub(last_span)
            {
                return Ok(None);
            }
            return Ok(Some(
                found
                    .filter(|&start| start < header.granule_position)
                    .map(|start| to_seconds(start - stream.end.emitted_start_granule)),
            ));
        }
        if page.completed_packets() != 0 && header.granule_position != UNKNOWN_GRANULE_POSITION {
            if reanchoring && header.granule_position >= at {
                at = header.granule_position;
                reanchoring = false;
            } else if header.granule_position != at {
                return Ok(None);
            }
        }
        if let Some(start) = found {
            return Ok(Some(Some(to_seconds(
                start - stream.end.emitted_start_granule,
            ))));
        }
    }
    Ok(None)
}

pub(super) struct BoundaryProbe {
    stream: SeekStream,
    setup: Option<Setup>,
    prefix_end_page: Option<container::GranuleLocation>,
    physical_len: u64,
    modes: Vec<crate::Mode>,
}

impl BoundaryProbe {
    pub(super) fn frames(&self) -> u64 {
        self.stream.end.frames
    }

    pub(super) fn rate(&self) -> u32 {
        self.stream.info.identification.sample_rate
    }
}

pub(super) fn probe_boundaries<R: Read + Seek>(
    reader: &mut R,
    options: SeekOptions,
    retain_setup: bool,
    allow_missing_eos_prefix: bool,
) -> Result<Option<BoundaryProbe>, Error> {
    const BOUNDARY_BYTES: u64 = container::MAX_PAGE_SIZE as u64;
    let length = reader
        .seek(SeekFrom::End(0))
        .map_err(container::Error::from)?;
    reader
        .seek(SeekFrom::Start(0))
        .map_err(container::Error::from)?;
    let prefix_limit = if length <= 2 * BOUNDARY_BYTES {
        length
    } else {
        BOUNDARY_BYTES
    };
    let mut builder = IndexBuilder::new(options, retain_setup);
    let mut demux =
        container::Demuxer::with_validation(options.container_limits, options.validation());
    let (first_audio, prefix_end, origin) = {
        let mut pages = PageReader::new(&mut *reader);
        let mut serial = None;
        loop {
            let Some(located) = pages.next_page()? else {
                return Ok(None);
            };
            let page = located.page;
            let header = page.header();
            let page_end = located.offset + page.bytes().len() as u64;
            if page_end > prefix_limit
                || serial.is_some_and(|serial| serial != header.serial)
                || header.sequence as usize >= options.max_index_pages
            {
                return Ok(None);
            }
            serial = Some(header.serial);
            let mut parsed = Ok(());
            demux.push_page(page, located.offset, |packet| {
                if parsed.is_ok() {
                    parsed = builder.packet(page, packet);
                }
            })?;
            parsed?;
            builder.page(page, located.offset)?;
            let [stream] = builder.streams.as_slice() else {
                return Ok(None);
            };
            let _ = stream;
            if header.is_eos() {
                return Ok((page_end == length).then(|| BoundaryProbe {
                    stream: builder.streams.pop().unwrap(),
                    setup: builder.first_setup,
                    prefix_end_page: None,
                    physical_len: length,
                    modes: Vec::new(),
                }));
            }
            if length > prefix_limit
                && header.granule_position != UNKNOWN_GRANULE_POSITION
                && let [active] = builder.active.as_slice()
                && let Some(origin) = active.timing.origin
            {
                break (
                    container::GranuleLocation {
                        header,
                        offset: located.offset,
                        length: page.bytes().len() as u32,
                    },
                    page_end,
                    origin,
                );
            }
        }
    };

    let tail_start = length.saturating_sub(BOUNDARY_BYTES).max(prefix_end);
    reader
        .seek(SeekFrom::Start(tail_start))
        .map_err(container::Error::from)?;
    let mut tail = Vec::new();
    crate::reserve(&mut tail, (length - tail_start) as usize)?;
    reader
        .take(length - tail_start)
        .read_to_end(&mut tail)
        .map_err(container::Error::from)?;
    if tail.len() as u64 != length - tail_start {
        return Ok(None);
    }
    let mut final_gp = None;
    for (offset, capture) in tail.windows(4).enumerate() {
        if capture != b"OggS"
            || tail
                .get(offset + 5)
                .is_none_or(|&flags| flags & !container::CONTINUED != container::EOS)
        {
            continue;
        }
        let Ok((page, size)) = Page::parse(&tail[offset..]) else {
            continue;
        };
        let header = page.header();
        if offset + size != tail.len()
            || header.serial != first_audio.header.serial
            || header.sequence <= first_audio.header.sequence
            || header.sequence as usize >= options.max_index_pages
            || page.completed_packets() == 0
            || page.lacing().last() == Some(&255)
            || header.granule_position < first_audio.header.granule_position
            || (header.is_continued()
                && !allow_missing_eos_prefix
                && !has_packet_prefix(&tail[..offset], header))
        {
            continue;
        }
        if final_gp.is_some() {
            return Ok(None);
        }
        if granule(header.granule_position)? < origin.max(0) as u64 {
            return Ok(None);
        }
        final_gp = Some(header.granule_position);
    }
    let Some(end_granule) = final_gp else {
        return Ok(None);
    };
    let mut stream = builder.streams.pop().unwrap();
    let start_granule = origin.max(0) as u64;
    let frames = end_granule - start_granule;
    stream.origin = origin;
    stream.end = StreamEnd {
        stream: stream.info.id,
        frames,
        emitted_frames: frames,
        emitted_start_granule: start_granule,
        start_granule,
        end_granule,
    };
    Ok(Some(BoundaryProbe {
        stream,
        setup: builder.first_setup,
        prefix_end_page: Some(first_audio),
        physical_len: length,
        modes: builder
            .active
            .pop()
            .map_or_else(Vec::new, |stream| stream.modes),
    }))
}

/// Sequential playback from a bounded prefix/tail probe. Each audio page is
/// verified as it is read. A complete seek index is built only when requested.
pub struct OggLinearReader<R> {
    pages: PageReader<R>,
    stream: SeekStream,
    capture: PacketCapture,
    decoder: PacketDecoder,
    pending_page: bool,
    finished: bool,
    failed: bool,
    position: u64,
    last_span: u64,
    prefix_end_page: container::GranuleLocation,
    physical_len: u64,
    options: SeekOptions,
    from_start: bool,
    timeline_origin: i128,
    next_sequence: Option<u32>,
    reanchoring: bool,
}

impl<R: Read + Seek> OggLinearReader<R> {
    /// Opens a stream from bounded prefix and tail probes. Return the same
    /// source for full indexing if the layout or options need it.
    pub fn try_open(mut reader: R, mut options: SeekOptions) -> Result<Self, R> {
        if options.seek_behavior != SeekBehavior::Retained
            || options.allow_missing_completed_granules
            || options.eos_behavior != EosBehavior::Vorbis
            || options.trim_to_final_granule
        {
            return Err(reader);
        }
        options.packet_preroll = false;
        let Ok(Some(BoundaryProbe {
            stream,
            setup: Some(setup),
            prefix_end_page: Some(prefix_end_page),
            physical_len,
            ..
        })) = probe_boundaries(&mut reader, options, true, true)
        else {
            return Err(reader);
        };
        if stream.end.emitted_frames == 0 || reader.rewind().is_err() {
            return Err(reader);
        }
        let Ok(decoder) = packet_decoder(setup, options) else {
            return Err(reader);
        };
        let capture = PacketCapture::with_validation(
            stream.info.id.serial,
            options.container_limits,
            options.validation(),
        );
        let timeline_origin = stream.origin;
        Ok(Self {
            pages: PageReader::with_mode(reader, SyncMode::Recover),
            stream,
            capture,
            decoder,
            pending_page: false,
            finished: false,
            failed: false,
            position: 0,
            last_span: 0,
            prefix_end_page,
            physical_len,
            options,
            from_start: true,
            timeline_origin,
            next_sequence: None,
            reanchoring: false,
        })
    }

    pub fn selected(&self) -> &SeekStream {
        &self.stream
    }

    /// Run a probe on the open byte source with the playback cursor restored
    /// afterwards. The caller must use the same source for a full-index fallback.
    pub fn inspect_source<T>(&mut self, inspect: impl FnOnce(&mut R) -> T) -> Result<T, Error> {
        Ok(self.pages.inspect_source(inspect)?)
    }

    /// Seek by retained frames using a verified page and one overlap packet.
    /// `false` leaves the cursor unchanged and requests a complete index.
    /// A seek error is terminal until a successful seek.
    pub fn try_seek(&mut self, target: u64) -> Result<bool, Error> {
        let result = self.seek_inner(target);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn seek_inner(&mut self, target: u64) -> Result<bool, Error> {
        let stream = &self.stream;
        if target >= stream.end.emitted_frames {
            self.position = stream.end.emitted_frames;
            self.finished = true;
            self.failed = false;
            return Ok(true);
        }
        let gp = stream
            .end
            .emitted_start_granule
            .checked_add(target)
            .ok_or(Error::LimitExceeded("seek granule"))?;
        let serial = stream.info.id.serial;
        let mut capture = PacketCapture::with_validation(
            serial,
            self.options.container_limits,
            self.options.validation(),
        );
        let from_start = gp < self.prefix_end_page.header.granule_position;
        let sequence = if from_start {
            self.pages.seek(0)?;
            self.decoder.reset_at(0);
            None
        } else {
            let search = self.prefix_end_page.offset..self.physical_len;
            let decoder = &mut self.decoder;
            let anchor = self.pages.inspect_source(|source| -> Result<_, Error> {
                let Some(base) = container::find_granule(source, search, serial, gp)? else {
                    return Ok(None);
                };
                if base.header.is_eos() {
                    return Ok(None);
                }
                let raw = u64::try_from(base.header.granule_position as i128 - stream.origin)
                    .map_err(|_| Error::Invalid("seek raw frame"))?;
                let mut pages = PageReader::new(source);
                pages.seek(base.offset)?;
                let Some(located) = pages.next_page()? else {
                    return Ok(None);
                };
                if located.page.header() != base.header
                    || located.page.bytes().len() != base.length as usize
                {
                    return Ok(None);
                }
                let mut primed = None;
                capture.push_page(located.page, located.offset, |packet| {
                    if packet.info.granule_position.is_some()
                        && crate::decoder::declared_mode(decoder.setup().modes(), packet.data)
                            .is_some_and(|(long, width)| {
                                !long || width < 6 || packet.data.len() >= 2
                            })
                    {
                        decoder.reset_at(raw);
                        primed = Some(decoder.decode(packet.data).and_then(|block| {
                            if block.is_some_and(|block| block.frames == 0) {
                                Ok(base)
                            } else {
                                Err(Error::Invalid(
                                    "Vorbis seek pre-roll did not establish overlap",
                                ))
                            }
                        }));
                    }
                })?;
                primed.transpose()
            })??;
            let Some(base) = anchor else {
                return Ok(false);
            };
            self.pages.seek(base.offset + u64::from(base.length))?;
            Some(base.header.sequence.wrapping_add(1))
        };
        self.capture = capture;
        self.pending_page = false;
        self.finished = false;
        self.failed = false;
        self.position = target;
        self.last_span = 0;
        self.from_start = from_start;
        self.timeline_origin = stream.origin;
        self.next_sequence = sequence;
        self.reanchoring = false;
        Ok(true)
    }

    pub fn read_packet(&mut self, mut emit: impl FnMut(OggEvent<'_>)) -> Result<bool, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.finished {
            return Ok(false);
        }
        let result = self.read_inner(&mut emit);
        self.failed = result.is_err();
        result
    }

    fn read_inner(&mut self, emit: &mut impl FnMut(OggEvent<'_>)) -> Result<bool, Error> {
        let located = if self.pending_page {
            self.pages.current_page()
        } else {
            self.pages.next_page()?
        };
        let located = located.ok_or(Error::Container(container::Error::Truncated))?;
        let page = located.page;
        let header = page.header();
        let stream = &self.stream;
        if header.serial != stream.info.id.serial {
            return Err(Error::Invalid(
                "Vorbis logical stream changed after the boundary probe",
            ));
        }
        if !self.pending_page {
            if self
                .next_sequence
                .is_some_and(|sequence| header.sequence != sequence)
            {
                if located.offset <= self.prefix_end_page.offset || header.is_bos() {
                    return Err(Error::Invalid(
                        "Vorbis headers changed after the boundary probe",
                    ));
                }
                // An unavailable page can leave part of a packet on either side
                // of the hole. Start packet assembly at the new page, retaining
                // the last decoded Vorbis block for overlap with the next packet.
                self.capture.reset();
                self.from_start = false;
                self.reanchoring = true;
            }
            self.next_sequence = Some(header.sequence.wrapping_add(1));
        }
        let mut failure = None;
        let complete = self
            .capture
            .push_page_until(page, located.offset, |packet| {
                if self.from_start
                    && packet.info.number.unwrap_or(0) < stream.first_audio.unwrap_or(3)
                {
                    return ControlFlow::Continue(());
                }
                let result = (|| {
                    let Some(block) = self.decoder.decode(packet.data)? else {
                        return Ok(());
                    };
                    self.last_span = block.frames as u64;
                    emit_retained_block(
                        stream,
                        self.timeline_origin,
                        &mut self.position,
                        block,
                        emit,
                    )
                })();
                failure = result.err();
                ControlFlow::Break(())
            })?;
        if let Some(error) = failure {
            return Err(error);
        }
        self.pending_page = !complete;
        if complete
            && ((page.completed_packets() != 0
                && header.granule_position != UNKNOWN_GRANULE_POSITION)
                || header.is_eos())
        {
            let expected = if self.decoder.position() == 0 {
                0
            } else {
                self.timeline_origin + self.decoder.position() as i128
            };
            let got = granule(header.granule_position)? as i128;
            if header.is_eos() {
                self.capture.finish()?;
                if got != stream.end.end_granule as i128
                    || (got > expected && !self.reanchoring)
                    || got < expected - self.last_span as i128
                    || (!self.reanchoring && self.position != stream.end.emitted_frames)
                {
                    return Err(Error::Invalid("linear playback end granule"));
                }
                self.finished = true;
                emit(OggEvent::StreamEnd(stream.end));
            } else if self.reanchoring && got >= expected {
                // The previous valid page supplies the first surviving page's
                // start clock. Its end granule then restores the source clock
                // for following pages. The application cursor still counts
                // emitted PCM and does not insert silence for the missing page.
                self.timeline_origin += got - expected;
                let clock = header
                    .granule_position
                    .saturating_sub(stream.end.emitted_start_granule);
                self.position = self.position.max(clock);
                self.reanchoring = false;
            } else if expected != got {
                return Err(Error::Invalid("linear playback page granule"));
            }
        }
        Ok(true)
    }
}

fn has_packet_prefix(tail: &[u8], end: container::PageHeader) -> bool {
    tail.windows(4).enumerate().rev().any(|(offset, capture)| {
        if capture != b"OggS" {
            return false;
        }
        let Ok((page, size)) = Page::parse(&tail[offset..]) else {
            return false;
        };
        let previous = page.header();
        offset + size == tail.len()
            && previous.serial == end.serial
            && previous.sequence.checked_add(1) == Some(end.sequence)
            && !previous.is_eos()
            && page.lacing().last() == Some(&255)
            && (previous.granule_position <= end.granule_position
                || (previous.granule_position == UNKNOWN_GRANULE_POSITION
                    && page.completed_packets() == 0))
    })
}
