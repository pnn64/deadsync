//! Bounded raw DEFLATE streams (RFC 1951), for callers such as ZIP that own
//! their own framing and checksums. Retain input/output buffers across entries.
use crate::{
    Error,
    zlib::{RawInflater, StreamStatus},
};
use std::io::{self, Read};

const WINDOW: usize = 32 * 1024;
const CHUNK: usize = 64 * 1024;

/// Reusable decoder storage. No allocation is made until a stream is read.
#[derive(Default)]
pub struct Scratch {
    raw: Option<RawInflater>,
    input: Vec<u8>,
    output: Vec<u8>,
}
impl Scratch {
    pub fn reader<R: Read>(&mut self, source: R) -> Reader<'_, R> {
        Reader {
            source,
            scratch: self,
            input_pos: 0,
            input_len: 0,
            output_pos: 0,
            eof: false,
            started: false,
            done: false,
        }
    }
}

/// Decode one raw stream from a bounded input reader. The caller checks the
/// enclosing format's checksum and size; this reader stops at the final block.
pub struct Reader<'a, R> {
    source: R,
    scratch: &'a mut Scratch,
    input_pos: usize,
    input_len: usize,
    output_pos: usize,
    eof: bool,
    started: bool,
    done: bool,
}

fn incomplete() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "incomplete deflate stream")
}
fn error(e: Error) -> io::Error {
    match e {
        Error::Truncated => incomplete(),
        Error::Allocation => io::ErrorKind::OutOfMemory.into(),
        _ => io::Error::new(io::ErrorKind::InvalidInput, "corrupt deflate stream"),
    }
}
impl<R: Read> Reader<'_, R> {
    fn refill(&mut self) -> io::Result<()> {
        let remaining = self.input_len - self.input_pos;
        if remaining != 0 && self.input_pos != 0 {
            self.scratch
                .input
                .copy_within(self.input_pos..self.input_len, 0);
        }
        self.input_pos = 0;
        self.input_len = remaining;
        if remaining == self.scratch.input.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "deflate decoder made no input progress",
            ));
        }
        loop {
            match self.source.read(&mut self.scratch.input[remaining..]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
                Ok(n) => {
                    self.input_len += n;
                    self.eof = n == 0;
                    return Ok(());
                }
            }
        }
    }
}
impl<R: Read> Read for Reader<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.done || out.is_empty() {
            return Ok(0);
        }
        if !self.started {
            self.scratch.input.resize(CHUNK, 0);
            self.scratch.output.resize(WINDOW + CHUNK, 0);
            if let Some(raw) = &mut self.scratch.raw {
                raw.reset();
            } else {
                self.scratch.raw = Some(RawInflater::new());
            }
            self.started = true;
        }
        let len = out.len().min(CHUNK);
        if len > self.scratch.output.len() - self.output_pos {
            self.scratch
                .output
                .copy_within(self.output_pos - WINDOW..self.output_pos, 0);
            self.output_pos = WINDOW;
        }
        let start = self.output_pos;
        if self.input_pos == self.input_len && !self.eof {
            self.refill()?;
        }
        loop {
            let progress = self
                .scratch
                .raw
                .as_mut()
                .unwrap()
                .process(
                    &self.scratch.input[self.input_pos..self.input_len],
                    &mut self.scratch.output[..start + len],
                    start,
                )
                .map_err(error)?;
            self.input_pos += progress.consumed;
            self.output_pos += progress.written;
            self.done = progress.status == StreamStatus::Done;
            if progress.written != 0 {
                out[..progress.written]
                    .copy_from_slice(&self.scratch.output[start..self.output_pos]);
                return Ok(progress.written);
            }
            match progress.status {
                StreamStatus::Done => return Ok(0),
                StreamStatus::NeedInput if self.eof => return Err(incomplete()),
                StreamStatus::NeedInput => self.refill()?,
                StreamStatus::NeedOutput => unreachable!("nonempty output room"),
            }
        }
    }

    fn read_to_end(&mut self, buf: &mut Vec<u8>) -> io::Result<usize> {
        if self.done {
            return Ok(0);
        }
        if self.started {
            // Prior `read()` calls hold history in `self.scratch.output`; drain via `read()`.
            let base = buf.len();
            let mut chunk = [0u8; 8192];
            loop {
                let n = self.read(&mut chunk)?;
                if n == 0 {
                    return Ok(buf.len() - base);
                }
                buf.extend_from_slice(&chunk[..n]);
            }
        }
        self.scratch.input.resize(CHUNK, 0);
        if let Some(raw) = &mut self.scratch.raw {
            raw.reset();
        } else {
            self.scratch.raw = Some(RawInflater::new());
        }
        self.started = true;

        let base_len = buf.len();
        let mut written = 0usize;
        if self.input_pos == self.input_len && !self.eof {
            self.refill()?;
        }
        loop {
            if base_len + written == buf.len() {
                let spare = buf.capacity() - buf.len();
                let add = if spare != 0 {
                    spare.min(CHUNK)
                } else {
                    let grow = written.max(8192);
                    buf.try_reserve(grow)
                        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
                    (buf.capacity() - buf.len()).min(CHUNK)
                };
                buf.resize(base_len + written + add, 0);
            }
            let res = self
                .scratch
                .raw
                .as_mut()
                .unwrap()
                .process(
                    &self.scratch.input[self.input_pos..self.input_len],
                    &mut buf[base_len..],
                    written,
                )
                .map_err(error);
            let progress = match res {
                Ok(p) => p,
                Err(e) => {
                    buf.truncate(base_len + written);
                    return Err(e);
                }
            };
            self.input_pos += progress.consumed;
            written += progress.written;
            match progress.status {
                StreamStatus::Done => {
                    self.done = true;
                    buf.truncate(base_len + written);
                    return Ok(written);
                }
                StreamStatus::NeedOutput => {}
                StreamStatus::NeedInput if self.eof => {
                    buf.truncate(base_len + written);
                    return Err(incomplete());
                }
                StreamStatus::NeedInput => {
                    if let Err(e) = self.refill() {
                        buf.truncate(base_len + written);
                        return Err(e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod raw_unit_tests {
    use super::*;
    use crate::zlib::{self, Compression};

    #[test]
    fn read_to_end_matches_chunked_read_with_prefix_and_partial_resume() {
        let payload = b"raw deflate direct read_to_end test payload 0123456789\n".repeat(2048);
        let z = zlib::compress(&payload, Compression::Fast).unwrap();
        let raw_deflate = &z[2..z.len() - 4];

        let mut scratch = Scratch::default();
        // Direct read_to_end into pre-populated buffer
        let mut out = b"PREFIX:".to_vec();
        let n = scratch.reader(raw_deflate).read_to_end(&mut out).unwrap();
        assert_eq!(n, payload.len());
        assert_eq!(&out[..7], b"PREFIX:");
        assert_eq!(&out[7..], payload.as_slice());

        // Partial read() followed by read_to_end()
        let mut r = scratch.reader(raw_deflate);
        let mut head = [0u8; 37];
        let mut got = Vec::new();
        let k = r.read(&mut head).unwrap();
        got.extend_from_slice(&head[..k]);
        let rest = r.read_to_end(&mut got).unwrap();
        assert_eq!(k + rest, payload.len());
        assert_eq!(got, payload);
        assert_eq!(r.read_to_end(&mut got).unwrap(), 0);

        // Truncated stream preserves valid prefix and returns UnexpectedEof
        let mut partial = Vec::new();
        let err = scratch
            .reader(&raw_deflate[..raw_deflate.len() / 2])
            .read_to_end(&mut partial)
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(partial.as_slice(), &payload[..partial.len()]);
    }
}

#[cfg(feature = "reference-tests")]
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn raw_decode_matches_reference_across_fragments_and_scratch_reuse() {
        let mut state = 0x9812_576au32;
        let noise: Vec<_> = (0..140_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let repeated = b"native raw deflate with history across chunks".repeat(5000);
        let mut scratch = Scratch::default();
        for data in [&noise[..], &repeated, &noise[..33_000], &[]] {
            for level in [0, 1, 6, 9] {
                let mut writer =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
                writer.write_all(data).unwrap();
                let encoded = writer.finish().unwrap();
                struct Fragmented<'a> {
                    data: &'a [u8],
                    chunk: usize,
                }
                impl Read for Fragmented<'_> {
                    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                        let n = self.chunk.min(buf.len());
                        self.data.read(&mut buf[..n])
                    }
                }
                for (input, output) in [(1, 17), (17, 1), (1023, 65536), (65536, 8192)] {
                    let mut reader = scratch.reader(Fragmented {
                        data: &encoded,
                        chunk: input,
                    });
                    let mut result = Vec::new();
                    let mut buffer = vec![0; output];
                    loop {
                        let n = reader.read(&mut buffer).unwrap();
                        if n == 0 {
                            break;
                        }
                        result.extend_from_slice(&buffer[..n]);
                    }
                    assert_eq!(
                        result, data,
                        "input={input}, output={output}, level={level}"
                    );
                }
            }
        }
    }
}
