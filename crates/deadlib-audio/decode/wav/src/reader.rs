use crate::{
    ChunkInfo, Container, Error, Format, Limits, SampleFormat, Stream, reserve, timeline::Timeline,
};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

/// Container limits and explicit playback recovery policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderOptions {
    pub limits: Limits,
    /// Defer physical EOF inside a final flat data payload until audio is read.
    /// Headers and metadata must be complete, and the advertised data extent
    /// including padding must end at the declared form boundary. This does not
    /// permit truncated wavl indexing, metadata, or a missing padding byte alone.
    /// The advertised frame count is retained; missing audio returns Truncated.
    pub allow_truncated_final_data: bool,
}

#[derive(Clone, Copy)]
struct PcmGeometry {
    frames: u64,
    block_align: u16,
    sample: SampleFormat,
}

/// File-backed reader: scans headers once, skips audio with Seek, retains only
/// format bytes and metadata descriptors. No audio-size-dependent allocation.
pub struct Reader<R> {
    inner: R,
    base: u64,
    end: u64,
    container: Container,
    format: Vec<u8>,
    chunks: Vec<ChunkInfo>,
    data: ChunkInfo,
    fact: Option<u64>,
    ds64_sample_count: Option<u64>,
    pcm: Option<PcmGeometry>,
    pos: u64,
    failed: bool,
    timeline: Option<Timeline>,
    hold: Vec<u8>,
    hold_at: u64,
}
impl<R: Read + Seek> Reader<R> {
    pub fn new(inner: R) -> Result<Self, Error> {
        Self::with_limits(inner, Limits::default())
    }
    pub fn with_limits(inner: R, limits: Limits) -> Result<Self, Error> {
        Self::with_options(
            inner,
            ReaderOptions {
                limits,
                ..ReaderOptions::default()
            },
        )
    }
    pub fn with_options(mut inner: R, options: ReaderOptions) -> Result<Self, Error> {
        let limits = options.limits;
        let base = inner.stream_position()?;
        let physical_end = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(base))?;
        let mut s = Stream::with_limits(inner, limits)?;
        let end = base
            .checked_add(s.form_bytes())
            .ok_or(Error::Invalid("RIFF offset overflow"))?;
        let short_form = end > physical_end;
        if short_form && !options.allow_truncated_final_data {
            return Err(Error::Truncated);
        }
        let container = s.container();
        let ds64_sample_count = s.ds64().map(|d| d.sample_count);
        let endian = container.endian();
        let mut format = Vec::new();
        let mut chunks = Vec::new();
        let mut data = None;
        let mut fact = None;
        let mut timeline = None;
        let mut final_data_at_cursor = false;
        while let Some(c) = s.next_chunk_seek()? {
            reserve(&mut chunks, 1)?;
            chunks.push(c);
            match &c.id {
                b"fmt " => {
                    if !format.is_empty() {
                        return Err(Error::Invalid("duplicate format chunk"));
                    }
                    if c.size > limits.format_bytes as u64 {
                        return Err(Error::Limit("format size"));
                    }
                    reserve(&mut format, c.size as usize)?;
                    format.resize(c.size as usize, 0);
                    s.read_chunk(&mut format)?;
                    Format::parse(&format, endian)?;
                }
                b"data" => {
                    if data.replace(c).is_some() {
                        return Err(Error::Unsupported("multiple data chunks"));
                    }
                    let start = base
                        .checked_add(c.offset)
                        .ok_or(Error::Invalid("data offset overflow"))?;
                    let payload_end = start
                        .checked_add(c.size)
                        .ok_or(Error::Invalid("data size overflow"))?;
                    let padded_end = payload_end
                        .checked_add(c.size & 1)
                        .ok_or(Error::Invalid("data padding overflow"))?;
                    if short_form {
                        if format.is_empty()
                            || physical_end < start
                            || physical_end >= payload_end
                            || padded_end != end
                        {
                            return Err(Error::Truncated);
                        }
                    }
                    if padded_end == end {
                        // Its complete descriptor and the checked physical form
                        // extent settle the inventory. Keep any buffered audio
                        // instead of seeking over this final payload and back.
                        // Explicitly allowed missing bytes remain read errors.
                        final_data_at_cursor = true;
                        break;
                    }
                }
                b"LIST" if c.size >= 4 => {
                    let mut kind = [0; 4];
                    s.read_chunk(&mut kind)?;
                    if kind == *b"wavl" {
                        if data.is_some() {
                            return Err(Error::Invalid("multiple WAVE data sections"));
                        }
                        let mut index = Timeline::default();
                        s.enter_list_payload(c)?;
                        while let Some(child) = s.next_chunk_seek()? {
                            let silence = if child.id == *b"slnt" {
                                if child.size != 4 {
                                    return Err(Error::Invalid("slnt payload size"));
                                }
                                let mut b = [0; 4];
                                s.read_chunk(&mut b)?;
                                u64::from(endian.u32(&b))
                            } else {
                                0
                            };
                            index.push(child, silence)?;
                        }
                        s.leave_list_payload()?;
                        timeline = Some(index);
                        data = Some(c);
                    }
                }
                b"fact" => {
                    if fact.is_some() {
                        return Err(Error::Invalid("duplicate fact chunk"));
                    }
                    if c.size < 4 {
                        return Err(Error::Truncated);
                    }
                    let mut b = [0; 4];
                    s.read_chunk(&mut b)?;
                    let n = endian.u32(&b);
                    fact = Some(s.container().fact_frames(n, ds64_sample_count));
                }
                _ => {}
            }
        }
        if short_form && !final_data_at_cursor {
            return Err(Error::Truncated);
        }
        let f = Format::parse(&format, endian)?;
        let data = data.ok_or(Error::Invalid("missing data chunk"))?;
        let mut hold = Vec::new();
        if let Some(index) = &mut timeline {
            index.initialize(f, fact)?;
            if let Some(align) = index.align {
                reserve(&mut hold, usize::from(align))?;
                hold.resize(
                    usize::from(align),
                    if f.sample_format()? == SampleFormat::U8 {
                        128
                    } else {
                        0
                    },
                );
            }
        } else if matches!(f.encoding, crate::Encoding::Pcm | crate::Encoding::Float)
            && !data.size.is_multiple_of(u64::from(f.block_align))
        {
            return Err(Error::Invalid("partial PCM frame"));
        }
        // Cache only native geometry, after segmented counts have been checked.
        // Encoded wrappers initialize their own frame timeline and keep this absent.
        let pcm = if matches!(f.encoding, crate::Encoding::Pcm | crate::Encoding::Float) {
            Some(PcmGeometry {
                frames: timeline
                    .as_ref()
                    .map_or(data.size / u64::from(f.block_align), |index| index.frames),
                block_align: f.block_align,
                sample: f.sample_format()?,
            })
        } else {
            None
        };
        let mut inner = s.into_inner();
        if !final_data_at_cursor {
            inner.seek(SeekFrom::Start(base + data.offset))?;
        }
        Ok(Self {
            inner,
            base,
            end,
            container,
            format,
            chunks,
            data,
            fact,
            ds64_sample_count,
            pcm,
            pos: 0,
            failed: false,
            timeline,
            hold,
            hold_at: 0,
        })
    }
    pub fn container(&self) -> Container {
        self.container
    }
    pub(crate) fn format_bytes(&self) -> &[u8] {
        &self.format
    }
    pub fn format(&self) -> Format<'_> {
        Format::parse(&self.format, self.container.endian()).unwrap()
    }
    pub fn chunks(&self) -> &[ChunkInfo] {
        &self.chunks
    }
    pub fn fact(&self) -> Option<u64> {
        self.fact
    }
    pub fn ds64_sample_count(&self) -> Option<u64> {
        self.ds64_sample_count
    }
    /// A single data chunk. Segmented wavl audio returns None.
    pub fn data_chunk(&self) -> Option<ChunkInfo> {
        self.timeline.is_none().then_some(self.data)
    }
    pub fn audio_chunk(&self) -> ChunkInfo {
        self.data
    }
    pub fn wavl_chunks(&self) -> Option<impl Iterator<Item = ChunkInfo> + '_> {
        self.timeline
            .as_ref()
            .map(|t| t.entries.iter().map(|e| e.chunk))
    }
    pub(crate) fn timeline(&self) -> Option<&Timeline> {
        self.timeline.as_ref()
    }
    // Encoded codec wrappers may reuse the generic inventory's frame fields;
    // their native PCM geometry is absent. Format validation precedes mutation.
    // Split borrows keep format bytes independent of those mutable fields.
    pub(crate) fn format_and_timeline(&mut self) -> (Format<'_>, Option<&mut Timeline>) {
        (
            Format::parse(&self.format, self.container.endian()).unwrap(),
            self.timeline.as_mut(),
        )
    }
    pub fn into_inner(self) -> R {
        self.inner
    }
    pub fn position(&self) -> u64 {
        self.pos
    }
    fn pcm_geometry(&self) -> Result<PcmGeometry, Error> {
        self.pcm
            .ok_or(Error::Unsupported("encoded audio requires its own decoder"))
    }
    pub fn frames(&self) -> Result<u64, Error> {
        Ok(self.pcm_geometry()?.frames)
    }
    pub fn seek_frame(&mut self, frame: u64) -> Result<(), Error> {
        let pcm = self.pcm_geometry()?;
        if frame > pcm.frames {
            return Err(Error::Invalid("frame position"));
        }
        self.failed = true;
        if let Some(index) = &self.timeline {
            if let Some(entry) = index.at(frame) {
                if entry.chunk.id == *b"data" {
                    self.inner.seek(SeekFrom::Start(
                        self.base
                            + entry.chunk.offset
                            + (frame - entry.start) * u64::from(pcm.block_align),
                    ))?;
                } else {
                    self.load_hold(entry.hold)?;
                }
            } else {
                self.inner.seek(SeekFrom::Start(
                    self.base + self.data.offset + self.data.size,
                ))?;
            }
        } else {
            let offset = frame * u64::from(pcm.block_align);
            self.inner
                .seek(SeekFrom::Start(self.base + self.data.offset + offset))?;
        }
        self.pos = frame;
        self.failed = false;
        Ok(())
    }
    /// Raw container bytes in complete frames, returned as a frame count.
    pub fn read_frames(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        if self.failed {
            return Err(Error::Invalid(
                "reader requires a successful seek after I/O error",
            ));
        }
        let pcm = self.pcm_geometry()?;
        let align = usize::from(pcm.block_align);
        let frames = (pcm.frames - self.pos).min((out.len() / align) as u64) as usize;
        self.failed = true;
        if self.timeline.is_some() {
            let mut done = 0;
            while done < frames {
                let entry = self
                    .timeline
                    .as_ref()
                    .unwrap()
                    .at(self.pos)
                    .ok_or(Error::Invalid("wavl frame index"))?;
                let skip = self.pos - entry.start;
                let n = (entry.frames - skip).min((frames - done) as u64) as usize;
                let dst = &mut out[done * align..(done + n) * align];
                if entry.chunk.id == *b"data" {
                    let offset = entry.chunk.offset + skip * align as u64;
                    self.inner.seek(SeekFrom::Start(self.base + offset))?;
                    self.inner.read_exact(dst)?;
                    self.hold.copy_from_slice(&dst[dst.len() - align..]);
                    self.hold_at = offset + dst.len() as u64 - align as u64;
                } else {
                    self.load_hold(entry.hold)?;
                    crate::timeline::repeat(dst, &self.hold);
                }
                done += n;
                self.pos += n as u64;
            }
            self.failed = false;
            return Ok(frames);
        }
        self.inner.read_exact(&mut out[..frames * align])?;
        self.pos += frames as u64;
        self.failed = false;
        Ok(frames)
    }
    pub fn read_i16(&mut self, out: &mut [i16]) -> Result<usize, Error> {
        crate::native_io::NativeIo::new(self.format())?.read_i16(out, |b| self.read_frames(b))
    }
    pub fn read_i32(&mut self, out: &mut [i32]) -> Result<usize, Error> {
        crate::native_io::NativeIo::new(self.format())?.read_i32(out, |b| self.read_frames(b))
    }
    /// Explicit integer expansion in container scale, using caller storage.
    pub fn read_integers(&mut self, out: &mut [i32]) -> Result<usize, Error> {
        crate::native_io::NativeIo::new(self.format())?.read_integers(out, |b| self.read_frames(b))
    }
    pub fn read_f32(&mut self, out: &mut [f32]) -> Result<usize, Error> {
        crate::native_io::NativeIo::new(self.format())?.read_f32(out, |b| self.read_frames(b))
    }
    pub fn read_f64(&mut self, out: &mut [f64]) -> Result<usize, Error> {
        crate::native_io::NativeIo::new(self.format())?.read_f64(out, |b| self.read_frames(b))
    }
    /// Read a retained metadata payload into a caller buffer, preserving audio position.
    pub fn read_metadata(&mut self, c: ChunkInfo, out: &mut [u8]) -> Result<usize, Error> {
        if !self.chunks.contains(&c)
            && !self
                .timeline
                .as_ref()
                .is_some_and(|t| t.entries.iter().any(|e| e.chunk == c))
        {
            return Err(Error::Invalid("unknown chunk descriptor"));
        }
        let absolute = self.base + c.offset;
        if c.size > self.end - absolute {
            return Err(Error::Invalid("metadata boundary"));
        }
        let n = c.size.min(out.len() as u64) as usize;
        let was_failed = self.failed;
        self.failed = true;
        let restore = self.inner.stream_position()?;
        self.inner.seek(SeekFrom::Start(absolute))?;
        self.inner.read_exact(&mut out[..n])?;
        self.inner.seek(SeekFrom::Start(restore))?;
        self.failed = was_failed;
        Ok(n)
    }
    fn load_hold(&mut self, offset: u64) -> Result<(), Error> {
        if offset != self.hold_at {
            if offset == 0 {
                let byte = if self.pcm_geometry()?.sample == SampleFormat::U8 {
                    128
                } else {
                    0
                };
                self.hold.fill(byte);
            } else {
                self.inner.seek(SeekFrom::Start(self.base + offset))?;
                self.inner.read_exact(&mut self.hold)?;
            }
            self.hold_at = offset;
        }
        Ok(())
    }
    // The compressed wrapper addresses bytes independently of native PCM pos.
    // Keep native reads poisoned until a native seek, if this Reader is reused.
    pub(crate) fn seek_audio(&mut self, offset: u64) -> Result<(), Error> {
        if offset < self.data.offset || offset > self.data.offset + self.data.size {
            return Err(Error::Invalid("audio byte offset"));
        }
        self.failed = true;
        self.inner.seek(SeekFrom::Start(self.base + offset))?;
        Ok(())
    }
    // Private callers select a retained child and clamp the span to its payload.
    // positioned means the caller tracked successful reads/seeks and knows the
    // cursor already equals offset. Bounds remain checked on both paths.
    pub(crate) fn read_audio(
        &mut self,
        offset: u64,
        out: &mut [u8],
        positioned: bool,
    ) -> Result<(), Error> {
        if offset
            .checked_add(out.len() as u64)
            .is_none_or(|end| end > self.data.offset + self.data.size)
        {
            return Err(Error::Invalid("audio byte extent"));
        }
        if offset < self.data.offset {
            return Err(Error::Invalid("audio byte offset"));
        }
        self.failed = true;
        if !positioned {
            self.seek_audio(offset)?;
        }
        self.inner.read_exact(out)?;
        Ok(())
    }
}

impl<R: Read + Seek> Reader<BufReader<R>> {
    /// Replace the input buffer at its current logical byte position without
    /// reparsing the container. Even an equal capacity discards read-ahead only
    /// after seeking back over it, so subsequent fills start at this position.
    /// The frame cursor, metadata inventory and failed-reader state are retained.
    pub fn with_buffer_capacity(mut self, capacity: usize) -> Result<Self, Error> {
        // BufReader::seek accounts for unread bytes and invalidates its buffer.
        // into_inner alone would otherwise lose those bytes from the next read.
        self.inner.seek(SeekFrom::Current(0))?;
        self.inner = BufReader::with_capacity(capacity, self.inner.into_inner());
        Ok(self)
    }
}

impl<R: BufRead + Seek> Reader<R> {
    /// Consume up to frame_limit complete native PCM/float frames synchronously.
    /// Flat audio borrows an already available input buffer without copying.
    /// Short buffers and segmented audio use the caller's reusable scratch.
    /// The callback is not called after an I/O failure; zero frames calls it
    /// with an empty slice. Its return value, including any consumer error,
    /// does not change successful input consumption or reader error state.
    pub fn read_frames_with<T>(
        &mut self,
        frame_limit: usize,
        scratch: &mut Vec<u8>,
        consume: impl FnOnce(&[u8]) -> T,
    ) -> Result<T, Error> {
        if self.failed {
            return Err(Error::Invalid(
                "reader requires a successful seek after I/O error",
            ));
        }
        let pcm = self.pcm_geometry()?;
        let align = usize::from(pcm.block_align);
        let frames = (pcm.frames - self.pos).min(frame_limit as u64) as usize;
        let bytes = frames
            .checked_mul(align)
            .ok_or(Error::Limit("frame buffer size"))?;
        if bytes == 0 {
            return Ok(consume(&[]));
        }
        if self.timeline.is_none() {
            self.failed = true;
            loop {
                match self.inner.fill_buf() {
                    Ok(buffered) => {
                        if buffered.len() >= bytes {
                            let result = consume(&buffered[..bytes]);
                            self.inner.consume(bytes);
                            self.pos += frames as u64;
                            self.failed = false;
                            return Ok(result);
                        }
                        break;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error.into()),
                }
            }
            self.failed = false;
        }
        if bytes > scratch.len() {
            let additional = bytes - scratch.len();
            reserve(scratch, additional)?;
        }
        scratch.resize(bytes, 0);
        let read = self.read_frames(scratch)?;
        Ok(consume(&scratch[..read * align]))
    }
}
