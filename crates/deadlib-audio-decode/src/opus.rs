mod ogg;

use deadlib_audio_decode_opus::{Error as OpusError, OpusDecoder, packet as opus_packet};
use ogg::{Packet, PacketReader, SeekStart};
use std::fs::File;
use std::path::Path;

const OPUS_HEAD_MAGIC: &[u8; 8] = b"OpusHead";
const OPUS_TAGS_MAGIC: &[u8; 8] = b"OpusTags";
// Opus decode/sample time is always expressed on a 48 kHz timeline.
const OPUS_DECODE_RATE_HZ: u32 = 48_000;
const OPUS_MAX_PACKET_FRAMES: usize = 5760;
// RFC 7845 section 4.6 recommends at least 80 ms for decoder convergence.
// This does not guarantee PCM identical to uninterrupted decoding. Starting at
// an earlier Ogg page can require more work than the nominal preroll duration.
const OPUS_SEEK_PREROLL_FRAMES: u64 = (OPUS_DECODE_RATE_HZ as u64 * 80) / 1000;
const OPUS_LINEAR_SEEK_FRAMES: u64 = OPUS_MAX_PACKET_FRAMES as u64;

pub(crate) struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

pub struct Reader {
    reader: PacketReader,
    decoder: Box<OpusDecoder>,
    stream_serial: u32,
    channels: usize,
    pre_skip_frames: usize,
    encoded_packet: Vec<u8>,
    seek_packets: std::vec::IntoIter<Packet>,
    pending: Option<Vec<i16>>,
    skip_frames: usize,
    cursor_frames: u64,
    decoded_frames: u64,
    granule_origin: u64,
    ended: bool,
}

#[derive(Clone, Copy)]
struct Header {
    stream_serial: u32,
    channels: usize,
    pre_skip_frames: usize,
    gain_q8_db: i32,
}

#[inline(always)]
pub(crate) fn path_is_opus(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("opus"))
}

pub(crate) fn open_file(path: &Path) -> Result<OpenFile, Box<dyn std::error::Error + Send + Sync>> {
    let file = File::open(path)?;
    open_file_from(path, file)
}

pub(crate) fn open_file_from(
    path: &Path,
    file: File,
) -> Result<OpenFile, Box<dyn std::error::Error + Send + Sync>> {
    let mut packet_reader = PacketReader::new(file);
    let header = read_headers(&mut packet_reader)?;
    let decoder = Box::new(build_decoder(header)?);
    let no_audio = || {
        format!(
            "Opus '{}' contained no decodable audio frames",
            path.display()
        )
    };
    let first_encoded = packet_reader.read_packet()?.ok_or_else(no_audio)?;
    let granule_origin = packet_reader
        .initial_granule_origin(&first_encoded, ogg::packet_duration(&first_encoded.data));
    let mut reader = Reader {
        reader: packet_reader,
        decoder,
        stream_serial: header.stream_serial,
        channels: header.channels,
        pre_skip_frames: header.pre_skip_frames,
        encoded_packet: Vec::new(),
        seek_packets: Vec::new().into_iter(),
        pending: None,
        skip_frames: header.pre_skip_frames,
        cursor_frames: 0,
        decoded_frames: granule_origin,
        granule_origin,
        ended: false,
    };
    let mut first_packet = Vec::new();
    let decoded = reader.decode_packet_into(&first_encoded, &mut first_packet);
    reader.encoded_packet = first_encoded.data;
    if !decoded? && !reader.decode_next_packet_into(&mut first_packet)? {
        return Err(no_audio().into());
    }
    reader.pending = Some(first_packet);
    Ok(OpenFile {
        reader,
        channels: header.channels,
        sample_rate_hz: OPUS_DECODE_RATE_HZ,
        frames_total_hint: None,
    })
}

pub(crate) fn file_length_seconds(path: &Path) -> Result<f32, String> {
    let file = File::open(path).map_err(|e| format!("Cannot open Opus file: {e}"))?;
    file_length_seconds_from(file)
}

pub(crate) fn file_length_seconds_from(file: File) -> Result<f32, String> {
    read_duration(&mut PacketReader::new(file))
}

pub(crate) fn probe_file_length_seconds(file: File) -> Result<f32, File> {
    let mut reader = PacketReader::new(file);
    read_duration(&mut reader).map_err(|_| reader.into_file())
}

fn read_duration(reader: &mut PacketReader) -> Result<f32, String> {
    let header = read_headers(reader)?;
    let first = reader
        .read_packet_duration()
        .map_err(|e| format!("Opus packet read failed: {e}"))?
        .ok_or_else(|| "Opus contained no audio packets".to_string())?;
    let origin = reader.initial_granule_origin(&first, first.data);
    let mut last_granule = first.granule;
    let mut ended = first.last_in_stream;
    while !ended {
        let Some(packet) = reader
            .read_packet_info()
            .map_err(|e| format!("Opus packet read failed: {e}"))?
        else {
            break;
        };
        if packet.serial != header.stream_serial {
            break;
        }
        last_granule = packet.granule;
        ended = packet.last_in_stream;
    }
    let total_frames = last_granule
        .saturating_sub(origin)
        .saturating_sub(header.pre_skip_frames as u64);
    Ok((total_frames as f64 / f64::from(OPUS_DECODE_RATE_HZ)) as f32)
}

impl Reader {
    pub(crate) fn read_dec_packet_into(
        &mut self,
        out: &mut Vec<i16>,
    ) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(mut packet) = self.pending.take() {
            self.cursor_frames = self
                .cursor_frames
                .saturating_add((packet.len() / self.channels) as u64);
            std::mem::swap(out, &mut packet);
            return Ok(true);
        }
        if !self.decode_next_packet_into(out)? {
            return Ok(false);
        }
        self.cursor_frames = self
            .cursor_frames
            .saturating_add((out.len() / self.channels) as u64);
        Ok(true)
    }

    pub(crate) fn seek_frame(
        &mut self,
        target_frame: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if target_frame == self.cursor_frames {
            return Ok(());
        }
        if target_frame > self.cursor_frames {
            let forward = target_frame - self.cursor_frames;
            if forward <= OPUS_LINEAR_SEEK_FRAMES
                || self
                    .buffered_forward_frames()
                    .is_some_and(|frames| forward <= frames)
            {
                return self.seek_frame_linear(target_frame);
            }
        }
        let seek_frame = target_frame.saturating_sub(OPUS_SEEK_PREROLL_FRAMES);
        // A clipped preroll needs the complete beginning history, including
        // pre-skip spread across several pages. Granule zero forces Beginning.
        let seek_granule = if seek_frame == 0 {
            0
        } else {
            seek_frame
                .saturating_add(self.pre_skip_frames as u64)
                .saturating_add(self.granule_origin)
        };
        let start = self.reader.seek_granule(self.stream_serial, seek_granule)?;
        self.decoder.reset_state().map_err(opus_error)?;
        self.pending = None;
        self.seek_packets = Vec::new().into_iter();
        self.skip_frames = 0;
        self.ended = false;

        match start {
            SeekStart::Beginning => {
                let header = read_headers(&mut self.reader)?;
                if header.stream_serial != self.stream_serial {
                    return Err("Opus seek switched logical streams".into());
                }
                self.decoded_frames = self.granule_origin;
                self.cursor_frames = 0;
                self.skip_frames = self.pre_skip_frames;
            }
            SeekStart::Page => {
                let Some((packets, first_packet_granule)) = self.collect_seek_page()? else {
                    self.ended = true;
                    return Ok(());
                };
                self.decoded_frames = first_packet_granule;
                let first_frame = first_packet_granule.saturating_sub(self.granule_origin);
                self.skip_frames =
                    (self.pre_skip_frames as u64).saturating_sub(first_frame) as usize;
                self.cursor_frames = first_frame.saturating_sub(self.pre_skip_frames as u64);
                // Keep packets after the requested one for subsequent reads.
                // Collecting a page establishes its clock, not its consumption.
                self.seek_packets = packets.into_iter();
            }
        }
        self.seek_frame_linear(target_frame)
    }

    /// Preserve live decoder history when the target needs only already
    /// buffered audio. Count complete packet durations rather than trusting a
    /// page granule, and exclude EOS packets whose duration may be trimmed.
    fn buffered_forward_frames(&self) -> Option<u64> {
        let pending_frames = self
            .pending
            .as_ref()
            .map_or(0, |pcm| (pcm.len() / self.channels) as u64);
        let queued_frames =
            self.seek_packets
                .as_slice()
                .iter()
                .try_fold(0_u64, |frames, packet| {
                    if packet.serial != self.stream_serial || packet.page_is_eos {
                        return None;
                    }
                    frames.checked_add(ogg::packet_duration(&packet.data)?)
                })?;
        let encoded_frames =
            queued_frames.checked_add(self.reader.buffered_page_frames(self.stream_serial)?)?;
        // Pending PCM has already had pre-skip removed; only encoded packets
        // still need it. A rewind to zero can leave the entire pre-skip pending.
        pending_frames.checked_add(encoded_frames.saturating_sub(self.skip_frames as u64))
    }

    #[inline(always)]
    pub(crate) const fn current_frame(&self) -> u64 {
        self.cursor_frames
    }

    fn decode_next_packet_into(
        &mut self,
        out: &mut Vec<i16>,
    ) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        if self.ended {
            out.clear();
            return Ok(false);
        }
        loop {
            let packet = if let Some(packet) = self.seek_packets.next() {
                packet
            } else {
                let Some(packet) = self
                    .reader
                    .read_packet_reusing(std::mem::take(&mut self.encoded_packet))?
                else {
                    self.ended = true;
                    out.clear();
                    return Ok(false);
                };
                packet
            };
            let decoded = self.decode_packet_into(&packet, out);
            self.encoded_packet = packet.data;
            if decoded? {
                return Ok(true);
            }
            if self.ended {
                out.clear();
                return Ok(false);
            }
        }
    }

    fn seek_frame_linear(
        &mut self,
        target_frame: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if target_frame <= self.cursor_frames {
            return Ok(());
        }
        let mut decoded = self.pending.take().unwrap_or_default();
        while self.cursor_frames < target_frame {
            if decoded.is_empty() && !self.decode_next_packet_into(&mut decoded)? {
                return Ok(());
            }
            if self.finish_seek_packet(&mut decoded, target_frame) {
                return Ok(());
            }
            decoded.clear();
        }
        Ok(())
    }

    fn finish_seek_packet(&mut self, packet: &mut Vec<i16>, target_frame: u64) -> bool {
        let packet_frames = packet.len() / self.channels;
        let remaining = target_frame.saturating_sub(self.cursor_frames);
        if remaining >= packet_frames as u64 {
            self.cursor_frames = self.cursor_frames.saturating_add(packet_frames as u64);
            return false;
        }
        let drop_samples = remaining as usize * self.channels;
        crate::resample::drop_front_samples(packet, drop_samples);
        self.pending = Some(std::mem::take(packet));
        self.cursor_frames = target_frame;
        true
    }

    fn collect_seek_page(
        &mut self,
    ) -> Result<Option<(Vec<Packet>, u64)>, Box<dyn std::error::Error + Send + Sync>> {
        let mut packets = Vec::with_capacity(4);
        let mut total_frames = 0u64;
        loop {
            let Some(packet) = self.reader.read_packet()? else {
                return Ok(None);
            };
            if packet.serial != self.stream_serial {
                return Err("chained Ogg Opus streams are unsupported".into());
            }
            if packet.data.is_empty() {
                if packet.last_in_stream {
                    self.ended = true;
                    return Ok(None);
                }
                continue;
            }
            total_frames = total_frames.saturating_add(
                opus_packet::samples(&packet.data, OPUS_DECODE_RATE_HZ as i32)
                    .map_err(opus_error)? as u64,
            );
            let last_in_page = packet.last_in_page;
            let page_granule = packet.granule;
            packets.push(packet);
            if last_in_page {
                return Ok(Some((packets, page_granule.saturating_sub(total_frames))));
            }
        }
    }

    fn decode_packet_into(
        &mut self,
        packet: &Packet,
        out: &mut Vec<i16>,
    ) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        if packet.serial != self.stream_serial {
            return Err("chained Ogg Opus streams are unsupported".into());
        }
        if packet.data.is_empty() {
            if packet.last_in_stream {
                self.ended = true;
            }
            out.clear();
            return Ok(false);
        }
        let wanted_frames =
            opus_packet::samples(&packet.data, OPUS_DECODE_RATE_HZ as i32).map_err(opus_error)?;
        let needed_samples = wanted_frames.saturating_mul(self.channels);
        resize_output(out, needed_samples);
        let decoded_before = self.decoded_frames;
        let decoded_frames = self
            .decoder
            .decode_s16(&packet.data, wanted_frames, out)
            .map_err(opus_error)?;
        self.decoded_frames = self.decoded_frames.saturating_add(decoded_frames as u64);
        let mut valid_frames = decoded_frames;
        if packet.page_is_eos {
            // The final granule can discard more than the last packet. Apply
            // it to all packets on that page, while still consuming the page.
            let allowed_frames = packet.granule.saturating_sub(decoded_before);
            valid_frames = (valid_frames as u64).min(allowed_frames) as usize;
        }
        if packet.last_in_stream {
            self.ended = true;
        }
        if valid_frames == 0 {
            out.clear();
            return Ok(false);
        }
        let skip = self.skip_frames.min(valid_frames);
        self.skip_frames -= skip;
        if skip == valid_frames {
            out.clear();
            return Ok(false);
        }
        let start = skip * self.channels;
        let end = valid_frames * self.channels;
        out.truncate(end);
        crate::resample::drop_front_samples(out, start);
        Ok(true)
    }
}

#[inline(always)]
fn resize_output(out: &mut Vec<i16>, samples: usize) {
    if out.len() < samples {
        out.resize(samples, 0);
    } else {
        out.truncate(samples);
    }
}

fn read_headers(reader: &mut PacketReader) -> Result<Header, String> {
    let head = reader
        .read_packet()
        .map_err(|e| format!("Opus header read failed: {e}"))?
        .ok_or_else(|| "Opus file is missing the ID header".to_string())?;
    let header = parse_head_packet(&head)?;
    let tags = reader
        .read_packet()
        .map_err(|e| format!("Opus tags read failed: {e}"))?
        .ok_or_else(|| "Opus file is missing the comment header".to_string())?;
    validate_tags_packet(&tags, header.stream_serial)?;
    Ok(header)
}

fn parse_head_packet(packet: &Packet) -> Result<Header, String> {
    Ok(Header {
        stream_serial: packet.serial,
        ..parse_head_data(&packet.data)?
    })
}

fn validate_tags_packet(packet: &Packet, stream_serial: u32) -> Result<(), String> {
    if packet.serial != stream_serial {
        return Err("Opus tags packet switched logical streams".to_string());
    }
    validate_tags_data(&packet.data)
}

fn build_decoder(header: Header) -> Result<OpusDecoder, String> {
    let mut decoder =
        OpusDecoder::new(OPUS_DECODE_RATE_HZ as i32, header.channels).map_err(opus_error)?;
    decoder.gain_q8 = header.gain_q8_db;
    Ok(decoder)
}

#[inline(always)]
fn opus_error(err: OpusError) -> String {
    format!("Opus decode failed: {err}")
}

fn parse_head_data(data: &[u8]) -> Result<Header, String> {
    if data.len() < 19 || &data[..8] != OPUS_HEAD_MAGIC {
        return Err("missing OpusHead packet".to_string());
    }
    if data[8] == 0 || data[8] & 0xF0 != 0 {
        return Err(format!("unsupported Opus ID header version {}", data[8]));
    }
    let channels = match data[9] {
        1 => 1,
        2 => 2,
        n => return Err(format!("unsupported Opus channel count {n}")),
    };
    let mapping_family = data[18];
    if mapping_family != 0 {
        return Err(format!(
            "unsupported Opus channel mapping family {mapping_family}"
        ));
    }
    Ok(Header {
        stream_serial: 0,
        channels,
        pre_skip_frames: u16::from_le_bytes([data[10], data[11]]) as usize,
        gain_q8_db: i32::from(i16::from_le_bytes([data[16], data[17]])),
    })
}

fn validate_tags_data(data: &[u8]) -> Result<(), String> {
    if data.len() < 8 || &data[..8] != OPUS_TAGS_MAGIC {
        return Err("missing OpusTags packet".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn in_place_seek_tail_matches_allocated_tail() {
        let original = (0..257).map(|sample| sample as i16).collect::<Vec<_>>();
        for drop_samples in [0, 1, 128, 256, 257] {
            let expected = original[drop_samples..].to_vec();
            let mut actual = original.clone();

            crate::resample::drop_front_samples(&mut actual, drop_samples);

            assert_eq!(actual, expected);
        }
    }
}
