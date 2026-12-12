use super::*;

/// Decode a single gzip member from a fragmented source with bounded memory.
/// Input positions in the inflater are relative to the start of DEFLATE.
pub struct StreamReader<R> {
    source: R,
    input: Vec<u8>,
    base: usize,
    decoder: Reader<'static>,
    started: bool,
}

impl<R: Read> StreamReader<R> {
    pub fn new(source: R) -> Self {
        let decoder = Reader::from_parts(&[], None);
        Self {
            source,
            input: Vec::new(),
            base: 0,
            decoder,
            started: false,
        }
    }

    /// Return the input after the caller has read the member through EOF.
    /// Additional bytes already prefetched by the decoder are discarded.
    pub fn into_inner(self) -> R {
        self.source
    }

    fn append(&mut self) -> io::Result<()> {
        let n = self.input.len();
        self.input.resize(n + 8192, 0);
        let count = self.source.read(&mut self.input[n..]);
        self.input
            .truncate(n + count.as_ref().copied().unwrap_or(0));
        if count? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    fn start(&mut self) -> io::Result<()> {
        loop {
            self.append()?;
            match header_len(&self.input) {
                Ok(n) => {
                    self.input.drain(..n);
                    self.started = true;
                    return Ok(());
                }
                Err(Error::Truncated) => continue,
                Err(e) => return Err(header_error(e)),
            }
        }
    }

    fn finish(&mut self) -> io::Result<usize> {
        let end = self.decoder.raw.consumed() - self.base;
        while self.input.len() < end + 8 {
            self.append()?;
        }
        let d = &mut self.decoder;
        d.finished = true;
        d.checksum.update(&d.buffer[d.checked..d.pos]);
        check_trailer(&self.input, end, d.checksum.finish(), d.raw.total_out())?;
        Ok(0)
    }
}

impl<R: Read> Read for StreamReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.decoder.finished {
            return Ok(0);
        }
        if !self.started {
            self.start()?;
        }
        loop {
            match self.decoder.status {
                StreamStatus::Done => return self.finish(),
                StreamStatus::NeedInput => {
                    // Preserve bytes prefetched into the bit reader. Some may
                    // belong to the trailer, even across a refill boundary.
                    let keep = self.decoder.raw.consumed();
                    self.input.drain(..keep - self.base);
                    self.base = keep;
                    self.append()?;
                }
                StreamStatus::NeedOutput => {}
            }
            let start = self.decoder.input_pos - self.base;
            let n = self.decoder.inflate::<8192>(&self.input[start..], out)?;
            if n != 0 {
                return Ok(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Split<'a>(&'a [u8], usize);
    impl Read for Split<'_> {
        fn read(&mut self, dest: &mut [u8]) -> io::Result<usize> {
            let n = dest.len().min(self.1);
            self.0.read(&mut dest[..n])
        }
    }
    #[test]
    fn fragmented_member_and_trailer() {
        let mut input = vec![31, 139, 8, 0, 0, 0, 0, 0, 0, 3];
        let data = [42; 50000];
        for i in 0..3 {
            input.push(u8::from(i == 2));
            input.extend_from_slice(&50000u16.to_le_bytes());
            input.extend_from_slice(&(!50000u16).to_le_bytes());
            input.extend_from_slice(&data);
        }
        let expected = data.repeat(3);
        input.extend_from_slice(&crc32(&expected).to_le_bytes());
        input.extend_from_slice(&(expected.len() as u32).to_le_bytes());
        for size in [1, 7, 8191] {
            let mut out = vec![];
            StreamReader::new(Split(&input, size))
                .read_to_end(&mut out)
                .unwrap();
            assert_eq!(out, expected);
        }
        input.pop();
        assert!(
            StreamReader::new(input.as_slice())
                .read_to_end(&mut vec![])
                .is_err()
        );
        input.push(1);
        assert!(
            StreamReader::new(input.as_slice())
                .read_to_end(&mut vec![])
                .is_err()
        );
    }
}
