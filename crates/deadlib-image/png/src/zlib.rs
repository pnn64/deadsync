//! Zlib entry points retained for PNG callers.
use crate::Error;
use deadlib_compress::zlib as native;

pub use native::{Compression, DeflateProgress, InflateProgress, StreamStatus};

/// Decode exactly one zlib stream, rejecting trailing data.
pub fn decompress(input: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    Ok(native::decompress(input, limit)?)
}

/// Decode the first zlib stream and return its input length.
pub fn decompress_prefix(input: &[u8], limit: usize) -> Result<(Vec<u8>, usize), Error> {
    Ok(native::decompress_prefix(input, limit)?)
}

/// Encode a complete zlib stream.
pub fn compress(input: &[u8], mode: Compression) -> Result<Vec<u8>, Error> {
    Ok(native::compress(input, mode)?)
}

/// Bounded streaming zlib decoder.
pub struct Inflater(native::Inflater);

impl Inflater {
    pub fn new(output_limit: usize) -> Result<Self, Error> {
        Ok(Self(native::Inflater::new(output_limit)?))
    }

    pub fn total_in(&self) -> usize {
        self.0.total_in()
    }

    pub fn total_out(&self) -> usize {
        self.0.total_out()
    }

    pub fn working_memory_bytes(&self) -> usize {
        self.0.working_memory_bytes()
    }

    pub fn is_done(&self) -> bool {
        self.0.is_done()
    }

    pub fn finish(&self) -> Result<(), Error> {
        Ok(self.0.finish()?)
    }

    pub fn process(&mut self, input: &[u8], output: &mut [u8]) -> Result<InflateProgress, Error> {
        Ok(self.0.process(input, output)?)
    }
}

/// Bounded streaming zlib encoder.
///
/// Mark the end of the stream with `finish=true`, then resubmit any unconsumed
/// input with `finish=true` until the status is `Done`.
pub struct Deflater(native::Deflater);

impl Deflater {
    pub fn new(mode: Compression) -> Result<Self, Error> {
        Ok(Self(native::Deflater::new(mode)?))
    }

    pub fn total_in(&self) -> usize {
        self.0.total_in()
    }

    pub fn total_out(&self) -> usize {
        self.0.total_out()
    }

    pub fn working_memory_bytes(&self) -> usize {
        self.0.working_memory_bytes()
    }

    pub fn is_done(&self) -> bool {
        self.0.is_done()
    }

    pub fn process(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        finish: bool,
    ) -> Result<DeflateProgress, Error> {
        Ok(self.0.process(input, output, finish)?)
    }
}
