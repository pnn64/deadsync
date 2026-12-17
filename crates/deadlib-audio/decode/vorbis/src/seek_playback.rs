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
    let mut at = stream.timing_header(base.header).granule_position;
    let mut next_sequence = base.header.sequence.wrapping_add(1);
    let mut reanchoring = false;
    let mut clean_preroll = false;
    let mut clean_span = 0_u64;
    let mut clean_starts = Vec::new();
    for _ in 0..16 {
        let Some(located) = pages.next_page()? else {
            return Ok(None);
        };
        let page = located.page;
        let header = stream.timing_header(page.header());
        if header.serial != stream.info.id.serial || header.is_bos() {
            return Ok(None);
        }
        if header.sequence != next_sequence {
            forward_gap(header.serial, next_sequence, header.sequence)?;
            capture.reset();
            reanchoring = true;
            clean_preroll = false;
            clean_span = 0;
            clean_starts.clear();
        }
        next_sequence = header.sequence.wrapping_add(1);
        let mut found = None;
        let mut last_span = 0;
        let mut bad = false;
        let mut failure = None;
        capture.push_page(page, located.offset, |packet| {
            if failure.is_some() {
                return;
            }
            let Some(size) = block_size(packet.data) else {
                return;
            };
            last_span = ((previous + size) / 4) as u64;
            if reanchoring {
                if clean_preroll {
                    // Completed unknown-granule pages are not enabled for
                    // previews. The next known anchor therefore bounds this
                    // exceptional scratch to one page of completed packets.
                    if clean_starts.len() == 255 {
                        failure = Some(Error::LimitExceeded("preview recovery packets"));
                        return;
                    }
                    if let Err(error) = crate::reserve(&mut clean_starts, 1) {
                        failure = Some(error);
                        return;
                    }
                    clean_starts.push(clean_span);
                    if let Some(next) = clean_span.checked_add(last_span) {
                        clean_span = next;
                    } else {
                        bad = true;
                    }
                } else {
                    // The first complete surviving packet supplies overlap;
                    // its own predecessor is unavailable after this hole.
                    clean_preroll = true;
                }
            } else if at >= gp && found.is_none() {
                found = Some(at);
            }
            if let Some(next) = at.checked_add(last_span) {
                at = next;
            } else {
                bad = true;
            }
            previous = size;
        })?;
        if let Some(error) = failure {
            return Err(error);
        }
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
            if reanchoring {
                // EOS can trim its last overlap. With no intervening known
                // page, it cannot locate the surviving packets before it.
                return Ok(Some(None));
            }
            return Ok(Some(
                found
                    .filter(|&start| start < header.granule_position)
                    .map(|start| to_seconds(start - stream.end.emitted_start_granule)),
            ));
        }
        if page.completed_packets() != 0 && header.granule_position != UNKNOWN_GRANULE_POSITION {
            if reanchoring && header.granule_position >= at {
                if clean_preroll {
                    // Resolve the source clock before choosing a boundary.
                    // Shifting a provisional choice could skip an earlier
                    // surviving boundary that also meets the requested cut.
                    let start = header
                        .granule_position
                        .checked_sub(clean_span)
                        .ok_or(Error::Invalid("preview recovery overlap span"))?;
                    found = clean_starts
                        .iter()
                        .map(|&offset| start + offset)
                        .find(|&start| start >= gp);
                    clean_starts.clear();
                    reanchoring = false;
                }
                at = header.granule_position;
            } else if header.granule_position != at {
                return Ok(None);
            }
        }
        if let Some(start) = found {
            if start >= stream.end.end_granule {
                return Ok(None);
            }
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
    verified_end: Option<container::GranuleLocation>,
    recovery_header_end: Option<u64>,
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
                    verified_end: None,
                    recovery_header_end: None,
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
    let mut final_page = None;
    for (offset, capture) in tail.windows(4).enumerate() {
        if capture != b"OggS" {
            continue;
        }
        let Ok((page, size)) = Page::parse(&tail[offset..]) else {
            continue;
        };
        if offset + size != tail.len() {
            continue;
        }
        // Packet bodies may contain independently CRC-valid pages. Count every
        // terminal candidate before filtering its codec or flags, so a foreign
        // outer page cannot hide a matching nested EOS at the same physical end.
        if final_page.is_some() {
            return Ok(None);
        }
        final_page = Some((offset, page));
    }
    let Some((offset, page)) = final_page else {
        return Ok(None);
    };
    let header = page.header();
    if header.flags & !container::CONTINUED != container::EOS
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
        return Ok(None);
    }
    let end_granule = granule(header.granule_position)?;
    let mut stream = builder.streams.pop().unwrap();
    // A patched endpoint needs the packet spans from the full index.
    if end_granule < origin.max(0) as u64
        || options.matches_patched_eos(end_granule, stream.info.identification.sample_rate)
    {
        return Ok(None);
    }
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
        verified_end: None,
        recovery_header_end: None,
        physical_len: length,
        modes: builder
            .active
            .pop()
            .map_or_else(Vec::new, |stream| stream.modes),
    }))
}

// Headers remain strict. After setup, CRC failures and forward page losses use
// the same overlap and source-clock recovery as linear playback. Other complete
// page/codec errors and non-EOF IO failures remain errors.
pub(super) fn probe_recovered<R: Read + Seek>(
    reader: &mut R,
    mut options: SeekOptions,
    retain_setup: bool,
) -> Result<BoundaryProbe, Error> {
    if options.seek_behavior != SeekBehavior::Retained
        || options.eos_behavior != EosBehavior::Vorbis
        || options.trim_to_final_granule
    {
        return Err(Error::Invalid("unsupported recovered Vorbis timing policy"));
    }
    options.packet_preroll = false;
    // Never infer patched endpoints across a transport gap.
    options.clamp_eos_seconds = None;
    reader.rewind().map_err(container::Error::from)?;
    let mut builder = IndexBuilder::new(options, retain_setup);
    let mut demux = Some(container::Demuxer::with_validation(
        options.container_limits,
        options.validation(),
    ));
    let mut capture: Option<PacketCapture> = None;
    let mut terminal: Option<(container::GranuleLocation, bool)> = None;
    let mut prefix_end_page = None;
    let mut header_end = None;
    let mut truncated = false;
    let mut count = 0;
    let mut next_packet = 0_u64;
    let mut clock_origin = 0_i128;
    let mut last_span = 0_u64;
    let mut reanchoring = false;
    let mut inferred_nil_eos = false;
    let mut final_granule = None;
    {
        let mut pages = PageReader::new(&mut *reader);
        loop {
            match pages.next_page() {
                Ok(Some(_)) => (),
                Ok(None) => break,
                Err(container::Error::Checksum { .. })
                    if header_end.is_some()
                        && terminal.is_some_and(|(last, _)| !last.header.is_eos()) =>
                {
                    if resync_crc(&mut pages, None)? {
                        continue;
                    }
                    break;
                }
                Err(container::Error::Truncated)
                    if terminal.is_some_and(|(last, _)| !last.header.is_eos()) =>
                {
                    truncated = true;
                    break;
                }
                Err(error) => return Err(error.into()),
            }
            let located = pages.current_page().unwrap();
            let page = located.page;
            let header = page.header();
            if terminal.is_some_and(|(last, _)| {
                last.header.is_eos() || last.header.serial != header.serial || header.is_bos()
            }) {
                return Err(Error::Invalid(
                    "recovery requires one Vorbis logical stream",
                ));
            }
            if let Some((previous, _)) = terminal
                && header.sequence != previous.header.sequence.wrapping_add(1)
            {
                let expected = previous.header.sequence.wrapping_add(1);
                if header_end.is_none() || header.is_bos() {
                    return Err(container::Error::Sequence {
                        serial: header.serial,
                        expected,
                        actual: header.sequence,
                    }
                    .into());
                }
                forward_gap(header.serial, expected, header.sequence)?;
                if capture.is_none() {
                    clock_origin = builder.active[0].timing.origin.unwrap_or(0);
                    demux = None;
                    capture = Some(PacketCapture::with_validation(
                        header.serial,
                        options.container_limits,
                        options.validation(),
                    ));
                } else {
                    capture.as_mut().unwrap().reset();
                }
                reanchoring = true;
            }
            if count == options.max_index_pages {
                return Err(Error::LimitExceeded("index pages"));
            }
            count += 1;
            let mut parsed = Ok(());
            if let Some(capture) = &mut capture {
                capture.push_page(page, located.offset, |packet| {
                    if parsed.is_err() {
                        return;
                    }
                    let number = next_packet;
                    parsed = (|| {
                        let before = builder.active[0].timing.raw_end;
                        builder.recovered_packet(
                            page,
                            container::Packet {
                                data: packet.data,
                                info: container::PacketInfo {
                                    serial: packet.info.serial,
                                    chain: 0,
                                    number,
                                    first_in_stream: false,
                                    last_in_stream: packet.info.last_in_stream,
                                    granule_position: packet
                                        .info
                                        .granule_position
                                        .filter(|&value| value != UNKNOWN_GRANULE_POSITION),
                                    start_page_offset: packet.info.start_page_offset,
                                    end_page_offset: packet.info.end_page_offset,
                                },
                            },
                        )?;
                        let state = &builder.active[0];
                        if state.last_audio == Some(number) {
                            last_span = state.timing.raw_end - before;
                        }
                        next_packet = next_packet
                            .checked_add(1)
                            .ok_or(Error::LimitExceeded("packet count"))?;
                        Ok(())
                    })();
                })?;
            } else {
                demux
                    .as_mut()
                    .unwrap()
                    .push_page(page, located.offset, |packet| {
                        if parsed.is_ok() {
                            parsed = (|| {
                                next_packet = packet
                                    .info
                                    .number
                                    .checked_add(1)
                                    .ok_or(Error::LimitExceeded("packet count"))?;
                                builder.packet(page, packet)
                            })();
                        }
                    })?;
            }
            parsed?;
            inferred_nil_eos = header.is_eos()
                && header.granule_position == UNKNOWN_GRANULE_POSITION
                && page.completed_packets() == 0
                && options.allow_missing_completed_granules;
            if capture.is_some() {
                let expected = clock_origin + builder.active[0].timing.raw_end as i128;
                if header.is_eos() {
                    let got = if header.granule_position == UNKNOWN_GRANULE_POSITION {
                        expected
                    } else {
                        granule(header.granule_position)? as i128
                    };
                    if (got > expected && !reanchoring)
                        || got < expected - last_span as i128
                        || (page.completed_packets() == 0 && got < expected)
                    {
                        return Err(Error::Invalid("recovered Vorbis end granule"));
                    }
                    final_granule =
                        Some(u64::try_from(got).map_err(|_| {
                            Error::Invalid("recovered Vorbis endpoint out of range")
                        })?);
                    capture.as_mut().unwrap().finish()?;
                } else if page.completed_packets() != 0
                    && header.granule_position != UNKNOWN_GRANULE_POSITION
                {
                    let got =
                        granule(builder.streams[0].timing_header(header).granule_position)? as i128;
                    if reanchoring && got >= expected {
                        clock_origin += got - expected;
                        reanchoring = false;
                    } else if got != expected {
                        return Err(Error::Invalid("recovered Vorbis page granule"));
                    }
                }
            } else if !inferred_nil_eos {
                builder.page(page, located.offset)?;
            }
            if builder.streams.len() != 1 {
                return Err(Error::Invalid(
                    "recovery requires one Vorbis logical stream",
                ));
            }
            let location = container::GranuleLocation {
                header,
                offset: located.offset,
                length: page.bytes().len() as u32,
            };
            if builder
                .active
                .first()
                .is_some_and(|active| active.setup_page == Some(located.offset))
            {
                header_end = Some(located.offset + u64::from(location.length));
            }
            if prefix_end_page.is_none()
                && header.granule_position != UNKNOWN_GRANULE_POSITION
                && builder
                    .active
                    .first()
                    .is_some_and(|active| active.timing.origin.is_some())
            {
                prefix_end_page = Some(location);
            }
            terminal = Some((location, page.lacing().last() == Some(&255)));
        }
    }
    let (terminal, continuing) = terminal.ok_or(Error::Container(container::Error::Truncated))?;
    let end_offset = terminal
        .offset
        .checked_add(u64::from(terminal.length))
        .ok_or(Error::LimitExceeded("recovered file length"))?;
    if truncated {
        check_truncated_tail(
            reader,
            end_offset,
            terminal.header,
            continuing,
            header_end.is_some(),
        )?;
    }
    if terminal.header.is_eos() && capture.is_none() && !inferred_nil_eos {
        demux.as_mut().unwrap().finish()?;
    } else {
        let [active] = builder.active.as_slice() else {
            return Err(Error::Container(container::Error::Truncated));
        };
        if active.setup_page.is_none() {
            return Err(Error::Container(container::Error::Truncated));
        }
        if active.timing.frames == 0 {
            return Err(Error::Invalid("no complete Vorbis overlap frames"));
        }
        let stream = &mut builder.streams[active.stream];
        stream.origin = active.timing.origin.unwrap_or(0);
        let origin = if capture.is_some() {
            clock_origin
        } else {
            stream.origin
        };
        // Without a known EOS declaration, retain only complete overlap with
        // the most recently restored source clock. Never infer lost duration.
        let end = match final_granule {
            Some(end) => end,
            None => u64::try_from(origin + active.timing.raw_end as i128)
                .map_err(|_| Error::Invalid("recovered Vorbis endpoint out of range"))?,
        };
        if capture.is_none() {
            let mut endpoint = terminal.header;
            endpoint.granule_position = end;
            stream.end = active.timing.end(stream.info.id, endpoint)?;
        } else {
            let start = stream.origin.max(0) as u64;
            let frames = end
                .checked_sub(start)
                .ok_or(Error::Invalid("recovered Vorbis sample count"))?;
            stream.end = StreamEnd {
                stream: stream.info.id,
                frames,
                emitted_frames: frames,
                emitted_start_granule: start,
                start_granule: start,
                end_granule: end,
            };
        }
    }
    let stream = builder.streams.pop().unwrap();
    if stream.end.emitted_frames == 0 {
        return Err(Error::Invalid("no complete Vorbis overlap frames"));
    }
    Ok(BoundaryProbe {
        stream,
        setup: builder.first_setup,
        prefix_end_page,
        verified_end: Some(terminal),
        recovery_header_end: header_end,
        physical_len: end_offset,
        modes: Vec::new(),
    })
}

// A short physical tail is only a truncated page when every available header
// field is consistent with the next page. In particular, random trailing bytes
// shorter than a page header must not become an EOF compatibility exception.
fn check_truncated_tail<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    previous: container::PageHeader,
    continuing: bool,
    allow_holes: bool,
) -> Result<(), Error> {
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(container::Error::from)?;
    let mut header = [0; 27];
    let mut length = 0;
    while length < header.len() {
        match reader.read(&mut header[length..]) {
            Ok(0) => break,
            Ok(count) => length += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => (),
            Err(error) => return Err(container::Error::from(error).into()),
        }
    }
    let capture = length.min(4);
    let adjacent = !allow_holes
        || (length >= 22
            && u32::from_le_bytes(header[18..22].try_into().unwrap())
                == previous.sequence.wrapping_add(1));
    if header[..capture] != b"OggS"[..capture]
        || (length > 4 && header[4] != 0)
        || (length > 5
            && (header[5] & !(container::CONTINUED | container::EOS) != 0
                || (adjacent && (header[5] & container::CONTINUED != 0) != continuing)))
    {
        return Err(Error::Invalid("invalid truncated Ogg page header"));
    }
    if length >= 18 && u32::from_le_bytes(header[14..18].try_into().unwrap()) != previous.serial {
        return Err(Error::Invalid("truncated Ogg page changes logical stream"));
    }
    if length >= 22 {
        let sequence = u32::from_le_bytes(header[18..22].try_into().unwrap());
        if sequence != previous.sequence.wrapping_add(1) && !allow_holes {
            return Err(container::Error::Sequence {
                serial: previous.serial,
                expected: previous.sequence.wrapping_add(1),
                actual: sequence,
            }
            .into());
        }
        if sequence != previous.sequence.wrapping_add(1) {
            forward_gap(previous.serial, previous.sequence.wrapping_add(1), sequence)?;
        }
    }
    Ok(())
}

fn forward_gap(serial: u32, expected: u32, actual: u32) -> Result<(), container::Error> {
    if actual.wrapping_sub(expected) < (1 << 31) {
        Ok(())
    } else {
        Err(container::Error::Sequence {
            serial,
            expected,
            actual,
        })
    }
}

// Search only after an established CRC failure. A false capture inside those
// unavailable bytes may contain a later valid page, even when its claimed body
// is truncated. Recover searches through those unverified candidates; the outer
// reader resumes strict validation at the next verified page. IO errors remain
// errors in both paths.
fn resync_crc<R: Read + Seek>(
    pages: &mut PageReader<R>,
    end: Option<u64>,
) -> Result<bool, container::Error> {
    let start = pages
        .position()
        .checked_add(1)
        .ok_or(container::Error::LimitExceeded("recovery offset"))?;
    if end.is_some_and(|end| start >= end) {
        return Ok(false);
    }
    let next = pages.inspect_source(|source| -> Result<_, container::Error> {
        source.seek(SeekFrom::Start(start))?;
        let length = end.map_or(u64::MAX, |end| end - start);
        let mut search = PageReader::with_mode(source.take(length), SyncMode::Recover);
        search
            .next_page()?
            .map(|page| {
                start
                    .checked_add(page.offset)
                    .ok_or(container::Error::LimitExceeded("recovery offset"))
            })
            .transpose()
    })??;
    if let Some(next) = next {
        pages.seek(next)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn next_playback_page<R: Read + Seek>(
    pages: &mut PageReader<R>,
    recovery_header_end: Option<u64>,
    physical_len: u64,
) -> Result<bool, Error> {
    loop {
        if pages.position() >= physical_len {
            return Ok(false);
        }
        match pages.next_page().map(|page| page.is_some()) {
            Ok(found) => return Ok(found),
            Err(container::Error::Checksum { .. })
                if recovery_header_end.is_some_and(|end| pages.position() >= end) =>
            {
                if !resync_crc(pages, Some(physical_len))? {
                    return Ok(false);
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
}

struct SeekRecovery {
    // Replay from the same capture reset: an initial continuation is unavailable
    // and must be skipped identically during the probe and the actual seek.
    start: u64,
    packet: u64,
    end_page: u64,
    clock: i128,
}

#[derive(Clone, Copy)]
enum RecoveryStart {
    Seek(Option<container::GranuleLocation>),
    Playback { offset: u64 },
}

enum SeekResolution {
    Counted,
    Recovered(SeekRecovery),
    // Final trim can leave the surviving tail's start uncertain. A physical
    // tail without any later landmark is also uncertain
    // in timed playback. Decline it rather than publish a provisional clock.
    UnanchoredTail,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ReadPolicy {
    Sequential,
    Timed,
}

/// Sequential playback with verified boundaries. Ordinary opening uses bounded
/// prefix/tail probes; explicit recovery scans surviving pages before playback.
/// Every returned audio page is verified again as it is read.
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
    prefix_end_page: Option<container::GranuleLocation>,
    verified_end: Option<container::GranuleLocation>,
    recovery_header_end: Option<u64>,
    physical_len: u64,
    options: SeekOptions,
    from_start: bool,
    timeline_origin: i128,
    next_sequence: Option<u32>,
    reanchoring: bool,
    read_policy: Option<ReadPolicy>,
}

impl<R: Read + Seek> OggLinearReader<R> {
    /// Opens a stream from bounded prefix and tail probes. Return the same
    /// source for full indexing if the layout or options need it.
    pub fn try_open(mut reader: R, mut options: SeekOptions) -> Result<Self, R> {
        if options.seek_behavior != SeekBehavior::Retained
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
            prefix_end_page: Some(prefix_end_page),
            verified_end: None,
            recovery_header_end: None,
            physical_len,
            options,
            from_start: true,
            timeline_origin,
            next_sequence: None,
            reanchoring: false,
            read_policy: None,
        })
    }

    /// Open a single verified stream even when its final EOS page is missing
    /// or physically truncated. This explicitly performs a full forward page
    /// scan. Headers remain strict; CRC failures and forward missing audio
    /// pages can be recovered after setup. Complete surviving pages and codec
    /// timing still validate. Unknown granules retain audio only when explicitly
    /// enabled. Incomplete final fragments are dropped. Known granules restore
    /// the source clock without inserting PCM for lost pages, so the declared
    /// duration can exceed the number of frames actually emitted after damage.
    ///
    /// Strict container/index APIs are unaffected. The source must remain
    /// unchanged; playback and seeks stop at the recorded verified prefix.
    /// Failure returns the original source and cause with its position unspecified.
    pub fn try_open_recovering(
        mut reader: R,
        mut options: SeekOptions,
    ) -> Result<Self, (R, Error)> {
        options.packet_preroll = false;
        let probe = match probe_recovered(&mut reader, options, true) {
            Ok(probe) => probe,
            Err(error) => return Err((reader, error)),
        };
        let decoder = match probe.setup.map(|setup| packet_decoder(setup, options)) {
            Some(Ok(decoder)) => decoder,
            Some(Err(error)) => return Err((reader, error)),
            None => return Err((reader, Error::Invalid("missing recovered Vorbis setup"))),
        };
        if let Err(error) = reader.rewind() {
            return Err((reader, container::Error::from(error).into()));
        }
        let capture = PacketCapture::with_validation(
            probe.stream.info.id.serial,
            options.container_limits,
            options.validation(),
        );
        let timeline_origin = probe.stream.origin;
        Ok(Self {
            pages: PageReader::new(reader),
            stream: probe.stream,
            capture,
            decoder,
            pending_page: false,
            finished: false,
            failed: false,
            position: 0,
            last_span: 0,
            prefix_end_page: probe.prefix_end_page,
            verified_end: probe.verified_end,
            recovery_header_end: probe.recovery_header_end,
            physical_len: probe.physical_len,
            options,
            from_start: true,
            timeline_origin,
            next_sequence: None,
            reanchoring: false,
            read_policy: None,
        })
    }

    pub fn selected(&self) -> &SeekStream {
        &self.stream
    }

    /// Retained source-clock position. Seeking into unavailable audio can move
    /// forward to the first overlap that has both surviving packets. This is
    /// resolved before a successful seek returns, without inserting silence.
    /// An EOS-only unresolved tail is deliberately declined by moving to the
    /// known end; this does not establish that the tail contained no audio.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Run a probe on the open byte source with the playback cursor restored
    /// afterwards. The caller must use the same source for a full-index fallback.
    pub fn inspect_source<T>(&mut self, inspect: impl FnOnce(&mut R) -> T) -> Result<T, Error> {
        Ok(self.pages.inspect_source(inspect)?)
    }

    /// Seek by retained frames using a verified page and one overlap packet.
    /// `false` leaves the cursor unchanged and requests a complete index.
    /// Recovered streams restart from zero when sparse pre-roll is unavailable.
    /// Missing audio can move the requested position forward; call `position`
    /// after success to obtain the effective start before reading PCM.
    /// If only a trimmed EOS can anchor the requested interval after loss,
    /// move to the declared end and return no ambiguously timed tail audio.
    /// A seek error is terminal until a successful seek.
    pub fn try_seek(&mut self, target: u64) -> Result<bool, Error> {
        self.try_seek_with_preroll(target, 0)
    }

    /// Seek from `target.saturating_sub(preroll)`, resolving transport loss
    /// through the audible `target` before returning. A recovered start can
    /// provide fewer pre-roll frames; `position` reports the actual start.
    /// Return and error semantics match `try_seek`.
    ///
    /// Loss encountered later follows the selected read policy: `read_packet`
    /// retains sequential overlap, while `read_packet_timed` resolves future
    /// gaps before emitting PCM. This seek inspects only through the cut.
    pub fn try_seek_with_preroll(&mut self, target: u64, preroll: u64) -> Result<bool, Error> {
        let result = self.seek_inner(target.saturating_sub(preroll), target);
        match &result {
            Ok(true) => self.read_policy = None,
            Err(_) => self.failed = true,
            Ok(false) => {}
        }
        result
    }

    fn seek_inner(&mut self, target: u64, audible: u64) -> Result<bool, Error> {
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
        let audible_gp = stream
            .end
            .emitted_start_granule
            .checked_add(audible.min(stream.end.emitted_frames))
            .ok_or(Error::LimitExceeded("audible seek granule"))?;
        let serial = stream.info.id.serial;
        let mut capture = PacketCapture::with_validation(
            serial,
            self.options.container_limits,
            self.options.validation(),
        );
        let mut from_start = self
            .prefix_end_page
            .is_none_or(|first| gp < first.header.granule_position);
        let mut seek_base = None;
        let sequence = if from_start {
            self.pages.seek(0)?;
            self.decoder.reset_at(0);
            None
        } else {
            let search = self.prefix_end_page.unwrap().offset..self.physical_len;
            let decoder = &mut self.decoder;
            // Bisection compares stored granules. A rounded-down page at gp
            // actually ends one frame past the target, so seek from its predecessor.
            let limit = gp - u64::from(stream.rounded_down(gp));
            let anchor = self.pages.inspect_source(|source| -> Result<_, Error> {
                let Some(base) = container::find_granule(source, search, serial, limit)? else {
                    return Ok(None);
                };
                if base.header.is_eos() {
                    return Ok(None);
                }
                let anchor = stream.timing_header(base.header).granule_position;
                let raw = u64::try_from(anchor as i128 - stream.origin)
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
            if let Some(base) = anchor {
                self.pages.seek(base.offset + u64::from(base.length))?;
                seek_base = Some(base);
                Some(base.header.sequence.wrapping_add(1))
            } else if self.verified_end.is_some() || self.options.allow_missing_completed_granules {
                // A missing granule or an unavailable sparse pre-roll packet
                // cannot require a strict full index for a recovered stream.
                self.pages.seek(0)?;
                self.decoder.reset_at(0);
                capture.reset();
                from_start = true;
                None
            } else {
                return Ok(false);
            }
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
        self.resolve_seek_start(seek_base, target, audible_gp)?;
        Ok(true)
    }

    fn resolve_seek_start(
        &mut self,
        base: Option<container::GranuleLocation>,
        target: u64,
        gp: u64,
    ) -> Result<(), Error> {
        if base.is_none()
            && self.verified_end.is_none()
            && self
                .prefix_end_page
                .is_some_and(|first| gp < first.header.granule_position)
        {
            // The bounded opening probe verified this entire initial interval.
            return Ok(());
        }
        if base.is_some()
            && next_playback_page(&mut self.pages, self.recovery_header_end, self.physical_len)?
        {
            let header = self
                .stream
                .timing_header(self.pages.current_page().unwrap().page.header());
            if self.next_sequence == Some(header.sequence)
                && header.serial == self.stream.info.id.serial
                && !header.is_bos()
                && (header.is_eos()
                    || (header.granule_position != UNKNOWN_GRANULE_POSITION
                        && header.granule_position > gp))
            {
                // The usual valid seek reads this same page next. Keep it in
                // the existing buffer rather than probing or decoding it twice.
                self.pending_page = true;
                self.next_sequence = Some(header.sequence.wrapping_add(1));
                return Ok(());
            }
        }
        match self.probe_recovery(RecoveryStart::Seek(base), gp)? {
            SeekResolution::Recovered(recovery) => self.prime_seek_recovery(recovery, target)?,
            SeekResolution::Counted => {
                self.pages
                    .seek(base.map_or(0, |base| base.offset + u64::from(base.length)))?;
            }
            SeekResolution::UnanchoredTail => {
                self.position = self.stream.end.emitted_frames;
                self.finished = true;
                self.pending_page = false;
                self.capture.reset();
            }
        }
        Ok(())
    }

    fn probe_recovery(
        &mut self,
        start: RecoveryStart,
        target: u64,
    ) -> Result<SeekResolution, Error> {
        let (base, offset, playback) = match start {
            RecoveryStart::Seek(base) => (base, base.map_or(0, |base| base.offset), false),
            RecoveryStart::Playback { offset } => (None, offset, true),
        };
        self.pages.seek(offset)?;
        let stream = &self.stream;
        let setup = self.decoder.setup();
        let mut capture = PacketCapture::with_validation(
            stream.info.id.serial,
            self.options.container_limits,
            self.options.validation(),
        );
        let mut next_sequence = if playback { self.next_sequence } else { None };
        let mut from_start = !playback && base.is_none();
        let mut previous = if playback {
            self.decoder.previous_block_size()
        } else {
            None
        };
        // Keep the accepted overlap only as a lower bound during the probe.
        // Replaying the first survivor later resets synthesis at its safe clock.
        let mut clock = if playback {
            self.timeline_origin + self.decoder.position() as i128
        } else {
            base.map_or(stream.origin, |base| {
                stream.timing_header(base.header).granule_position as i128
            })
        };
        let mut has_overlap = if playback {
            previous.is_some()
        } else {
            base.is_some()
        };
        let mut recovering = false;
        let mut recovery = None;
        let mut resolved = None;
        let mut reset_start = 0;
        let mut packet_number = 0_u64;
        let mut span = 0_u64;
        let mut last_span = if playback { self.last_span } else { 0 };
        for _ in 0..self.options.max_index_pages {
            if !next_playback_page(&mut self.pages, self.recovery_header_end, self.physical_len)? {
                if playback && recovering {
                    return Ok(SeekResolution::UnanchoredTail);
                }
                // A recovered prefix without EOS keeps its established counted
                // seek policy. Timed playback requires an actual later anchor.
                return Ok(resolved.map_or(SeekResolution::Counted, SeekResolution::Recovered));
            }
            let located = self.pages.current_page().unwrap();
            let page = located.page;
            let header = page.header();
            if header.serial != stream.info.id.serial
                || (header.is_bos() && located.offset != 0)
                || self.verified_end.is_some_and(|end| {
                    located.offset > end.offset
                        || (located.offset == end.offset
                            && (header != end.header || page.bytes().len() != end.length as usize))
                })
            {
                return Err(Error::Invalid("source changed during Vorbis seek probe"));
            }
            if let Some(expected) = next_sequence
                && header.sequence != expected
            {
                if self
                    .recovery_header_end
                    .is_some_and(|end| located.offset < end)
                    || (self.verified_end.is_none()
                        && self
                            .prefix_end_page
                            .is_some_and(|first| located.offset <= first.offset))
                {
                    return Err(Error::Invalid("Vorbis headers changed during seek probe"));
                }
                forward_gap(header.serial, expected, header.sequence)?;
                capture.reset();
                from_start = false;
                recovering = true;
                recovery = None;
                resolved = None;
                reset_start = located.offset;
                packet_number = 0;
                span = 0;
            }
            next_sequence = Some(header.sequence.wrapping_add(1));
            let is_base = base.is_some_and(|base| located.offset == base.offset);
            let mut failure = None;
            capture.push_page_until(page, located.offset, |packet| {
                let result = (|| {
                    let number = packet_number;
                    packet_number = packet_number
                        .checked_add(1)
                        .ok_or(Error::LimitExceeded("seek packet count"))?;
                    if from_start
                        && packet.info.number.unwrap_or(0) < stream.first_audio.unwrap_or(3)
                    {
                        return Ok(());
                    }
                    let Some((header, _)) =
                        crate::decoder::packet_header(setup, &self.options.limits, packet.data)?
                    else {
                        return Ok(());
                    };
                    let size = header.block_size;
                    let frames = previous.map_or(0, |previous| (previous + size) / 4) as u64;
                    if !is_base {
                        clock += frames as i128;
                        has_overlap |= frames != 0;
                        last_span = frames;
                    }
                    if recovering {
                        if recovery.is_some() {
                            span = span
                                .checked_add(frames)
                                .ok_or(Error::LimitExceeded("seek overlap span"))?;
                        } else {
                            recovery = Some(SeekRecovery {
                                start: reset_start,
                                packet: number,
                                end_page: located.offset,
                                clock: 0,
                            });
                        }
                    }
                    previous = Some(size);
                    Ok(())
                })();
                match result {
                    Ok(()) => ControlFlow::Continue(()),
                    Err(error) => {
                        failure = Some(error);
                        ControlFlow::Break(())
                    }
                }
            })?;
            if let Some(error) = failure {
                return Err(error);
            }
            if header.is_eos() {
                capture.finish()?;
                let expected = if has_overlap { clock } else { 0 };
                let known = header.granule_position != UNKNOWN_GRANULE_POSITION;
                let got = if !known && self.verified_end.is_some() {
                    stream.end.end_granule as i128
                } else {
                    granule(header.granule_position)? as i128
                };
                if got != stream.end.end_granule as i128
                    || (got > expected && !recovering)
                    || got < expected - last_span as i128
                    || (page.completed_packets() == 0 && got < expected)
                {
                    return Err(Error::Invalid("linear seek probe end granule"));
                }
                if recovering {
                    // A known nil EOS adds no packet or final trim, so it can
                    // locate surviving overlap just like a non-EOS landmark.
                    // Completed empty/non-audio packets are not nil EOS.
                    if known
                        && page.completed_packets() == 0
                        && let Some(mut found) = recovery
                    {
                        found.clock = got - span as i128;
                        return Ok(SeekResolution::Recovered(found));
                    }
                    return Ok(SeekResolution::UnanchoredTail);
                }
                return Ok(resolved.map_or(SeekResolution::Counted, SeekResolution::Recovered));
            }
            if page.completed_packets() != 0 && header.granule_position != UNKNOWN_GRANULE_POSITION
            {
                let got = granule(stream.timing_header(header).granule_position)? as i128;
                if recovering {
                    // Retained sequential overlap supplies a lower bound even
                    // though its first post-hole block is not safe seek pre-roll.
                    if got < if has_overlap { clock } else { 0 } {
                        return Err(Error::Invalid("linear seek probe page granule"));
                    }
                    if let Some(mut found) = recovery.take() {
                        found.clock = got - span as i128;
                        // The anchor can lie between requested pre-roll and
                        // the audible cut. Keep it until the cut is resolved;
                        // replaying the old base would restore the stale clock.
                        resolved = Some(found);
                        recovering = false;
                        clock = got;
                        has_overlap = true;
                    } else {
                        clock = got;
                    }
                } else if !is_base && got != if has_overlap { clock } else { 0 } {
                    return Err(Error::Invalid("linear seek probe page granule"));
                }
            }
            // Completing the last allowed page at the verified physical end
            // does not require one more iteration just to observe EOF.
            if self.pages.position() >= self.physical_len
                || (!recovering && has_overlap && clock > target as i128)
            {
                if playback && recovering {
                    return Ok(SeekResolution::UnanchoredTail);
                }
                return Ok(resolved.map_or(SeekResolution::Counted, SeekResolution::Recovered));
            }
        }
        Err(Error::LimitExceeded("seek recovery pages"))
    }

    fn prime_seek_recovery(&mut self, recovery: SeekRecovery, target: u64) -> Result<(), Error> {
        let raw = u64::try_from(recovery.clock - self.stream.origin)
            .map_err(|_| Error::Invalid("recovered seek raw frame"))?;
        let position =
            u64::try_from((recovery.clock - self.stream.end.emitted_start_granule as i128).max(0))
                .map_err(|_| Error::LimitExceeded("recovered seek position"))?;
        if position > self.stream.end.emitted_frames {
            return Err(Error::Invalid("recovered seek beyond stream end"));
        }
        self.pages.seek(recovery.start)?;
        self.capture.reset();
        self.decoder.reset_at(raw);
        self.timeline_origin = self.stream.origin;
        self.reanchoring = false;
        self.last_span = 0;
        self.pending_page = false;
        let mut number = 0_u64;
        for _ in 0..self.options.max_index_pages {
            if !next_playback_page(&mut self.pages, self.recovery_header_end, self.physical_len)? {
                return Err(Error::Container(container::Error::Truncated));
            }
            let located = self.pages.current_page().unwrap();
            let header = located.page.header();
            if header.serial != self.stream.info.id.serial || located.offset > recovery.end_page {
                return Err(Error::Invalid("source changed during recovered seek"));
            }
            let mut primed = None;
            let complete =
                self.capture
                    .push_page_until(located.page, located.offset, |packet| {
                        if number == recovery.packet {
                            primed = Some(self.decoder.decode(packet.data).and_then(|block| {
                                if located.offset == recovery.end_page
                                    && block.is_some_and(|block| block.frames == 0)
                                {
                                    Ok(())
                                } else {
                                    Err(Error::Invalid("recovered seek pre-roll changed"))
                                }
                            }));
                            ControlFlow::Break(())
                        } else if let Some(next) = number.checked_add(1) {
                            number = next;
                            ControlFlow::Continue(())
                        } else {
                            primed = Some(Err(Error::LimitExceeded("seek packet count")));
                            ControlFlow::Break(())
                        }
                    })?;
            if let Some(primed) = primed {
                primed?;
                self.pending_page = !complete;
                self.next_sequence = Some(header.sequence.wrapping_add(1));
                self.from_start = false;
                self.position = target.max(position);
                self.finished = self.position == self.stream.end.emitted_frames;
                return Ok(());
            }
        }
        Err(Error::LimitExceeded("seek recovery pages"))
    }

    /// Retain sequential overlap across transport loss. Source clocks on the
    /// first surviving pages remain provisional until a later landmark.
    /// Use one read policy between successful seeks; switching to or from
    /// `read_packet_timed` without seeking is an error.
    pub fn read_packet(&mut self, emit: impl FnMut(OggEvent<'_>)) -> Result<bool, Error> {
        self.read_with_policy(ReadPolicy::Sequential, emit)
    }

    /// Emit PCM with an established source clock, skipping unavailable overlap.
    /// A transport gap triggers bounded header-only lookahead to a known
    /// non-EOS granule or a known nil EOS. The first complete surviving packet
    /// primes overlap; subsequent PCM reports its actual source position.
    /// Without an unambiguous anchor, stop at the recorded end instead of
    /// emitting a provisionally timed tail. Healthy sequential PCM is unchanged.
    /// Use this policy consistently from opening or a successful seek; mixing
    /// it with `read_packet` before another successful seek is an error.
    pub fn read_packet_timed(&mut self, emit: impl FnMut(OggEvent<'_>)) -> Result<bool, Error> {
        self.read_with_policy(ReadPolicy::Timed, emit)
    }

    fn read_with_policy(
        &mut self,
        policy: ReadPolicy,
        mut emit: impl FnMut(OggEvent<'_>),
    ) -> Result<bool, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.read_policy.is_some_and(|previous| previous != policy) {
            self.failed = true;
            return Err(Error::Invalid(
                "linear playback read policy changed without seeking",
            ));
        }
        self.read_policy = Some(policy);
        if self.finished {
            return Ok(false);
        }
        let result = self.read_inner(policy, &mut emit);
        self.failed = result.is_err();
        result
    }

    fn read_inner(
        &mut self,
        policy: ReadPolicy,
        emit: &mut impl FnMut(OggEvent<'_>),
    ) -> Result<bool, Error> {
        if !self.pending_page
            && !next_playback_page(&mut self.pages, self.recovery_header_end, self.physical_len)?
        {
            return Err(Error::Container(container::Error::Truncated));
        }
        let located = self
            .pages
            .current_page()
            .ok_or(Error::Container(container::Error::Truncated))?;
        let page = located.page;
        let header = page.header();
        let stream = &self.stream;
        if let Some(end) = self.verified_end
            && (located.offset > end.offset
                || (located.offset == end.offset
                    && (header != end.header || page.bytes().len() != end.length as usize)))
        {
            return Err(Error::Invalid("source changed after Vorbis recovery scan"));
        }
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
                if self
                    .recovery_header_end
                    .is_some_and(|end| located.offset < end)
                    || (self.verified_end.is_none()
                        && self
                            .prefix_end_page
                            .is_some_and(|first| located.offset <= first.offset))
                    || header.is_bos()
                {
                    return Err(Error::Invalid(
                        "Vorbis headers changed after the boundary probe",
                    ));
                }
                forward_gap(header.serial, self.next_sequence.unwrap(), header.sequence)?;
                if policy == ReadPolicy::Timed {
                    let offset = located.offset;
                    let target = stream
                        .end
                        .emitted_start_granule
                        .checked_add(self.position)
                        .ok_or(Error::LimitExceeded("playback recovery granule"))?;
                    match self.probe_recovery(RecoveryStart::Playback { offset }, target)? {
                        SeekResolution::Recovered(recovery) => {
                            self.prime_seek_recovery(recovery, self.position)?;
                        }
                        SeekResolution::UnanchoredTail => {
                            self.position = self.stream.end.emitted_frames;
                            self.finished = true;
                            self.pending_page = false;
                            self.capture.reset();
                        }
                        SeekResolution::Counted => {
                            return Err(Error::Invalid("playback recovery lost its sequence gap"));
                        }
                    }
                    // The next call resumes the replayed page after its clean
                    // pre-roll packet. No borrowed provisional PCM escaped.
                    return Ok(!self.finished);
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
        let header = stream.timing_header(header);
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
            let got = if header.is_eos()
                && header.granule_position == UNKNOWN_GRANULE_POSITION
                && self.verified_end.is_some()
            {
                stream.end.end_granule as i128
            } else {
                granule(header.granule_position)? as i128
            };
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
        if complete
            && !header.is_eos()
            && self
                .verified_end
                .is_some_and(|end| located.offset == end.offset)
        {
            if self.position != stream.end.emitted_frames
                || self.timeline_origin + self.decoder.position() as i128
                    != stream.end.end_granule as i128
            {
                return Err(Error::Invalid("recovered Vorbis endpoint changed"));
            }
            self.capture.reset();
            self.finished = true;
            emit(OggEvent::StreamEnd(stream.end));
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
