//! Single-member gzip encoding and decoding.
use crate::{
    Error,
    checksum::{Crc32, crc32},
    reserve,
    zlib::{self, Compression, RawInflater, StreamStatus},
};
use std::io::{self, Read};

mod stream;
pub use stream::StreamReader;

/// Member header without a name, comment, timestamp or operating system.
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];

/// Encode one gzip member with the same deflate blocks as `zlib::compress`.
pub fn compress(input: &[u8], mode: Compression) -> Result<Vec<u8>, Error> {
    let mut bytes = zlib::compress(input, mode)?;
    // Keep the deflate stream between zlib's 2-byte header and Adler-32 trailer.
    bytes.truncate(bytes.len() - 4);
    reserve(&mut bytes, HEADER.len() + 6)?;
    bytes.splice(..2, HEADER);
    bytes.extend_from_slice(&crc32(input).to_le_bytes());
    // ISIZE is the input length modulo 2^32.
    bytes.extend_from_slice(&(input.len() as u32).to_le_bytes());
    Ok(bytes)
}

/// Decode the first gzip member, verifying its header, CRC and output size.
/// Return the output and the number of input bytes consumed.
pub fn decompress_prefix(input: &[u8], limit: usize) -> Result<(Vec<u8>, usize), Error> {
    let payload = header_len(input)?;
    let compressed = &input[payload..];
    let sized = compressed.last_chunk::<4>().map_or(0, |bytes| {
        let len = u32::from_le_bytes(*bytes) as usize;
        if len <= limit && len <= input.len().saturating_mul(128) && len <= 512 << 20 {
            len
        } else {
            0
        }
    });
    let (output, used) = zlib::decompress_raw_prefix(compressed, limit, sized)?;
    let footer = compressed[used..]
        .first_chunk::<8>()
        .ok_or(Error::Truncated)?;
    let (expected_crc, expected_len) = footer.split_at(4);
    if crc32(&output) != u32::from_le_bytes(expected_crc.try_into().unwrap())
        || output.len() as u32 != u32::from_le_bytes(expected_len.try_into().unwrap())
    {
        return Err(Error::Checksum);
    }
    Ok((output, payload + used + 8))
}

fn header_len(input: &[u8]) -> Result<usize, Error> {
    let header = input.first_chunk::<10>().ok_or(Error::Truncated)?;
    let flags = header[3];
    if header[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
        return Err(Error::Invalid("gzip header"));
    }
    let mut rest = &input[10..];
    if flags & 4 != 0 {
        let (len, extra) = rest.split_first_chunk::<2>().ok_or(Error::Truncated)?;
        rest = extra
            .get(usize::from(u16::from_le_bytes(*len))..)
            .ok_or(Error::Truncated)?;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            let Some(end) = rest.iter().take(65536).position(|&byte| byte == 0) else {
                return Err(if rest.len() >= 65536 {
                    Error::Invalid("gzip header field too long")
                } else {
                    Error::Truncated
                });
            };
            rest = &rest[end + 1..];
        }
    }
    if flags & 2 != 0 {
        let (crc, remainder) = rest.split_first_chunk::<2>().ok_or(Error::Truncated)?;
        if crc32(&input[..input.len() - rest.len()]) as u16 != u16::from_le_bytes(*crc) {
            return Err(Error::Checksum);
        }
        rest = remainder;
    }
    Ok(input.len() - rest.len())
}

fn header_error(error: Error) -> io::Error {
    match error {
        Error::Truncated => io::ErrorKind::UnexpectedEof.into(),
        Error::Checksum => checksum_error(),
        Error::Invalid("gzip header field too long") => {
            io::Error::new(io::ErrorKind::InvalidInput, "gzip header field too long")
        }
        _ => io::Error::new(io::ErrorKind::InvalidInput, "invalid gzip header"),
    }
}

fn checksum_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "corrupt gzip stream does not have a matching checksum",
    )
}

fn incomplete_deflate() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "incomplete deflate stream")
}

fn deflate_error(error: Error) -> io::Error {
    match error {
        Error::Truncated => incomplete_deflate(),
        Error::Allocation => io::ErrorKind::OutOfMemory.into(),
        _ => io::Error::new(io::ErrorKind::InvalidInput, "corrupt deflate stream"),
    }
}

fn check_trailer(compressed: &[u8], used: usize, crc: u32, len: usize) -> io::Result<()> {
    let footer = compressed
        .get(used..)
        .and_then(|bytes| bytes.first_chunk::<8>())
        .ok_or(io::ErrorKind::UnexpectedEof)?;
    if crc != u32::from_le_bytes(footer[..4].try_into().unwrap())
        || len as u32 != u32::from_le_bytes(footer[4..].try_into().unwrap())
    {
        return Err(checksum_error());
    }
    Ok(())
}

/// Read at most `cap` output bytes of the first member. A prefix of exactly
/// `cap` bytes does not require a valid trailer or the rest of the stream,
/// just like a streaming reader with `Read::take`. If EOF is reached first,
/// verify the member's checksum and length. No speculative full decompression.
pub fn read_prefix(input: &[u8], cap: usize) -> io::Result<Vec<u8>> {
    if cap == 0 {
        return Ok(Vec::new());
    }
    let payload = header_len(input).map_err(header_error)?;
    let compressed = &input[payload..];
    let size_hint = input
        .last_chunk::<4>()
        .map_or(0, |bytes| u32::from_le_bytes(*bytes) as usize)
        .min(input.len().saturating_mul(128))
        .min(512 << 20);
    let initial = cap.min(size_hint.max(8192));
    let mut output = Vec::new();
    output
        .try_reserve_exact(initial)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    output.resize(initial, 0);
    let mut raw = RawInflater::new();
    let mut input_pos = 0;
    let mut written = 0;
    loop {
        let progress = raw
            .process(&compressed[input_pos..], &mut output, written)
            .map_err(deflate_error)?;
        input_pos += progress.consumed;
        written += progress.written;
        if written == cap {
            output.truncate(written);
            return Ok(output);
        }
        match progress.status {
            StreamStatus::Done => {
                output.truncate(written);
                check_trailer(compressed, raw.consumed(), crc32(&output), written)?;
                return Ok(output);
            }
            StreamStatus::NeedInput => return Err(incomplete_deflate()),
            StreamStatus::NeedOutput => {
                let next = output.len().saturating_mul(2).min(cap);
                output
                    .try_reserve(next - output.len())
                    .map_err(|_| io::ErrorKind::OutOfMemory)?;
                output.resize(next, 0);
            }
        }
    }
}

const HISTORY: usize = 32 * 1024;
const CHUNK: usize = 64 * 1024;

/// Single-member gzip reader over an existing compressed slice. Keeps at
/// most 32 KiB of history plus a bounded output chunk, even for large tarballs.
/// A completed member is validated on the first read past the body.
pub struct Reader<'a> {
    compressed: &'a [u8],
    header_error: Option<io::Error>,
    raw: RawInflater,
    input_pos: usize,
    buffer: Vec<u8>,
    pos: usize,
    checked: usize,
    checksum: Crc32,
    status: StreamStatus,
    finished: bool,
}

impl<'a> Reader<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        let (compressed, header_error) = match header_len(input) {
            Ok(payload) => (&input[payload..], None),
            Err(error) => (&[][..], Some(header_error(error))),
        };
        Self::from_parts(compressed, header_error)
    }

    fn from_parts(compressed: &'a [u8], header_error: Option<io::Error>) -> Self {
        Self {
            compressed,
            header_error,
            raw: RawInflater::new(),
            input_pos: 0,
            buffer: Vec::new(),
            pos: 0,
            checked: 0,
            checksum: Crc32::new(),
            status: StreamStatus::NeedOutput,
            finished: false,
        }
    }

    fn checkpoint(&self) -> Self {
        // Called only after a successful nonempty read. The header has
        // already been parsed; no deferred header error can remain.
        debug_assert!(self.header_error.is_none());
        Self {
            compressed: self.compressed,
            header_error: None,
            raw: self.raw.checkpoint(),
            input_pos: self.input_pos,
            buffer: self.buffer.clone(),
            pos: self.pos,
            checked: self.checked,
            checksum: self.checksum,
            status: self.status,
            finished: self.finished,
        }
    }

    fn inflate<const SIZE: usize>(&mut self, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
        let len = out.len().min(SIZE);
        if self.buffer.is_empty() {
            self.buffer
                .try_reserve_exact(HISTORY + SIZE)
                .map_err(|_| io::ErrorKind::OutOfMemory)?;
            self.buffer.resize(HISTORY + SIZE, 0);
        }
        if len > self.buffer.len() - self.pos {
            // Hash all produced bytes once, before the window is moved.
            self.checksum.update(&self.buffer[self.checked..self.pos]);
            self.buffer.copy_within(self.pos - HISTORY..self.pos, 0);
            self.pos = HISTORY;
            self.checked = HISTORY;
        }
        let start = self.pos;
        let progress = self
            .raw
            .process(input, &mut self.buffer[..start + len], start)
            .map_err(deflate_error)?;
        self.input_pos += progress.consumed;
        self.pos += progress.written;
        self.status = progress.status;
        if progress.written != 0 {
            out[..progress.written].copy_from_slice(&self.buffer[start..self.pos]);
            return Ok(progress.written);
        }
        Ok(0)
    }

    fn finish_member(&mut self) -> io::Result<usize> {
        self.finished = true;
        self.checksum.update(&self.buffer[self.checked..self.pos]);
        check_trailer(
            self.compressed,
            self.raw.consumed(),
            self.checksum.finish(),
            self.raw.total_out(),
        )?;
        Ok(0)
    }
}

impl Read for Reader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if let Some(error) = self.header_error.take() {
            self.finished = true;
            return Err(error);
        }
        if self.finished || out.is_empty() {
            return Ok(0);
        }
        match self.status {
            StreamStatus::Done => return self.finish_member(),
            StreamStatus::NeedInput => return Err(incomplete_deflate()),
            StreamStatus::NeedOutput => {}
        }
        let n = self.inflate::<CHUNK>(&self.compressed[self.input_pos..], out)?;
        if n != 0 {
            return Ok(n);
        }
        match self.status {
            StreamStatus::Done => self.finish_member(),
            StreamStatus::NeedInput => Err(incomplete_deflate()),
            StreamStatus::NeedOutput => unreachable!("nonempty output space"),
        }
    }
}

/// A first-pass reader for formats that require a second pass over the same
/// member (for example, tar entry-list discovery followed by extraction).
/// Cache only bytes actually read, up to a caller-supplied memory budget,
/// and save one decoder checkpoint at that boundary. The replay reader
/// resumes from the checkpoint rather than inflating the cached prefix again.
/// No speculative full-member decode or trailer check is added.
pub struct ReplayReader<'a> {
    input: &'a [u8],
    inner: Reader<'a>,
    cache: Vec<u8>,
    limit: usize,
    resume: Option<Reader<'a>>,
}

impl<'a> ReplayReader<'a> {
    pub fn new(input: &'a [u8], cache_limit: usize) -> Self {
        Self {
            input,
            inner: Reader::new(input),
            cache: Vec::new(),
            limit: cache_limit,
            resume: (cache_limit == 0).then(|| Reader::new(input)),
        }
    }

    pub fn into_replay(self) -> io::Chain<io::Cursor<Vec<u8>>, Reader<'a>> {
        io::Cursor::new(self.cache).chain(self.resume.unwrap_or(self.inner))
    }
}

impl Read for ReplayReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.resume.is_some() {
            return self.inner.read(out);
        }
        let requested = out.len().min(self.limit - self.cache.len());
        let n = self.inner.read(&mut out[..requested])?;
        if n == 0 {
            return Ok(0);
        }
        let needed = self.cache.len() + n;
        if needed > self.cache.capacity() {
            let hint = if self.cache.is_empty() {
                self.input
                    .last_chunk::<4>()
                    .map_or(0, |b| u32::from_le_bytes(*b) as usize)
                    .min(self.input.len().saturating_mul(128))
            } else {
                0
            };
            let capacity = self
                .cache
                .capacity()
                .saturating_mul(2)
                .max(needed)
                .max(hint)
                .min(self.limit);
            if self
                .cache
                .try_reserve_exact(capacity - self.cache.len())
                .is_err()
            {
                // Caching is optional: allocation pressure must not prevent
                // an update that the ordinary streaming decoder can read.
                self.cache = Vec::new();
                self.resume = Some(Reader::new(self.input));
                return Ok(n);
            }
        }
        self.cache.extend_from_slice(&out[..n]);
        if self.cache.len() == self.limit {
            self.resume = Some(self.inner.checkpoint());
        }
        Ok(n)
    }
}

#[cfg(test)]
mod compress_tests {
    use super::*;

    #[test]
    fn compressed_members_round_trip_natively() {
        let text = br#"{"id":"Pack/Song","charts":[{"hash":"0123abcd"}]},"#.repeat(4096);
        for payload in [&b""[..], b"a", &text] {
            for mode in [Compression::Stored, Compression::Fast, Compression::Rle] {
                let member = compress(payload, mode).unwrap();
                assert_eq!(member[..10], HEADER);
                assert_eq!(
                    decompress_prefix(&member, payload.len()),
                    Ok((payload.to_vec(), member.len()))
                );
                let mut read = Vec::new();
                Reader::new(&member).read_to_end(&mut read).unwrap();
                assert_eq!(read, payload, "{mode:?}");
            }
        }
        assert!(compress(&text, Compression::Fast).unwrap().len() < text.len() / 10);
    }
}

#[cfg(feature = "reference-tests")]
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn encode(input: &[u8], level: flate2::Compression) -> Vec<u8> {
        let mut writer = flate2::GzBuilder::new()
            .filename("Stats.xml")
            .comment("test member")
            .write(Vec::new(), level);
        writer.write_all(input).unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn bounded_reads_match_streaming_reference_at_body_and_trailer_boundaries() {
        let payload = b"profile text and invalid UTF-8 \xff\n".repeat(256);
        for level in [
            flate2::Compression::none(),
            flate2::Compression::fast(),
            flate2::Compression::best(),
        ] {
            let valid = encode(&payload, level);
            let mut bad_crc = valid.clone();
            let footer = bad_crc.len() - 8;
            bad_crc[footer] ^= 1;
            let mut concatenated = valid.clone();
            concatenated.extend_from_slice(&valid);
            concatenated.extend_from_slice(b"suffix");
            for input in [
                &valid[..],
                &bad_crc,
                &valid[..valid.len() - 1],
                &concatenated,
            ] {
                for cap in [
                    0,
                    1,
                    17,
                    payload.len() - 1,
                    payload.len(),
                    payload.len() + 1,
                ] {
                    let mut expected = Vec::new();
                    let result = flate2::read::GzDecoder::new(input)
                        .take(cap as u64)
                        .read_to_end(&mut expected)
                        .map(|_| expected)
                        .map_err(|e| (e.kind(), e.to_string()));
                    assert_eq!(
                        read_prefix(input, cap).map_err(|e| (e.kind(), e.to_string())),
                        result
                    );
                }
            }
        }
    }

    #[test]
    fn replay_resumes_at_arbitrary_cached_prefix_and_history_boundaries() {
        let mut state = 0xb751_3f21_u32;
        let block: Vec<u8> = (0..48_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let mut payload = block.clone();
        payload.extend_from_slice(&block[16_000..]);
        payload.extend_from_slice(&b"repeated XML fields\n".repeat(8192));
        for level in [
            flate2::Compression::none(),
            flate2::Compression::fast(),
            flate2::Compression::best(),
        ] {
            let mut member = encode(&payload, level);
            member.extend_from_slice(&encode(b"second member", level));
            for limit in [0, 1, 511, 32_767, 32_768, 65_539, payload.len() + 10] {
                for first_len in [17, 32_767, 80_001, payload.len()] {
                    let mut first = ReplayReader::new(&member, limit);
                    let mut got = Vec::new();
                    first
                        .by_ref()
                        .take(first_len as u64)
                        .read_to_end(&mut got)
                        .unwrap();
                    assert_eq!(got, payload[..first_len]);
                    let mut replayed = Vec::new();
                    first.into_replay().read_to_end(&mut replayed).unwrap();
                    assert_eq!(
                        replayed, payload,
                        "level={:?} limit={limit} first_len={first_len}",
                        level
                    );
                }
            }
        }
    }

    #[test]
    fn replay_defers_trailer_validation_past_capped_reads() {
        let payload = b"cached prefix".repeat(1000);
        let mut member = encode(&payload, flate2::Compression::default());
        let footer = member.len() - 8;
        member[footer] ^= 1;
        for limit in [0, 1, 1024, payload.len() + 1] {
            let mut first = ReplayReader::new(&member, limit);
            let mut got = Vec::new();
            first
                .by_ref()
                .take(payload.len() as u64)
                .read_to_end(&mut got)
                .unwrap();
            assert_eq!(got, payload);
            let mut replay = first.into_replay();
            let mut got = Vec::new();
            let err = replay.read_to_end(&mut got).unwrap_err();
            assert_eq!(got, payload);
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(err.to_string(), checksum_error().to_string());
        }
    }

    #[test]
    fn compressed_members_round_trip_through_both_readers() {
        let mut state = 0x9e37_79b9_u32;
        let noise: Vec<u8> = (0..40_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let text = br#"{"id":"Pack/Song","charts":[{"hash":"0123abcd"}]},"#.repeat(4096);
        for payload in [&b""[..], b"a", &noise, &text] {
            for mode in [Compression::Stored, Compression::Fast, Compression::Rle] {
                let member = compress(payload, mode).unwrap();
                assert_eq!(member[..10], HEADER);
                assert_eq!(
                    decompress_prefix(&member, payload.len()),
                    Ok((payload.to_vec(), member.len()))
                );
                let mut native = Vec::new();
                Reader::new(&member).read_to_end(&mut native).unwrap();
                assert_eq!(native, payload);
                let mut reference = Vec::new();
                flate2::read::GzDecoder::new(member.as_slice())
                    .read_to_end(&mut reference)
                    .unwrap();
                assert_eq!(reference, payload, "{mode:?}");
            }
        }
        assert!(compress(&text, Compression::Fast).unwrap().len() < text.len() / 10);
    }

    #[test]
    fn optional_header_fields_and_member_boundaries() {
        let payload = b"no dictionary or second gzip member\n";
        let mut deflater =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        deflater.write_all(payload).unwrap();
        let encoded = deflater.finish().unwrap();

        let mut gzip = vec![0x1f, 0x8b, 8, 0x1e, 0, 0, 0, 0, 0, 255];
        gzip.extend_from_slice(b"\x03\x00abcdata.bin\x00comment\x00");
        let header_end = gzip.len();
        gzip.extend_from_slice(&(crc32(&gzip) as u16).to_le_bytes());
        gzip.extend_from_slice(&encoded);
        gzip.extend_from_slice(&crc32(payload).to_le_bytes());
        gzip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        let member_end = gzip.len();
        gzip.extend_from_slice(b"unused suffix");

        let mut reference = Vec::new();
        flate2::read::GzDecoder::new(gzip.as_slice())
            .read_to_end(&mut reference)
            .unwrap();
        assert_eq!(decompress_prefix(&gzip, 512), Ok((reference, member_end)));
        assert_eq!(
            decompress_prefix(&gzip, payload.len() - 1),
            Err(Error::LimitExceeded)
        );
        gzip[header_end] ^= 1;
        assert_eq!(decompress_prefix(&gzip, 512), Err(Error::Checksum));
    }
}
