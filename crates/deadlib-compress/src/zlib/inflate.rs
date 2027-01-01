use super::{
    Bits, DIST_BASE, DIST_EXTRA, FIXED, FIXED_PRIMARY, Huffman, LENGTH_BASE, LENGTH_EXTRA,
    inflate_sized_fast,
};
use crate::{Error, checksum::Adler32};

const WINDOW_SIZE: usize = 32 * 1024;

pub(super) struct WideTables {
    valid: bool,
    literals: [[u32; 512]; 8],
    distances: [u32; 512],
}

/// Contiguous filtered output for the collecting PNG reader. The storage
/// holds either a sliding history window or the image's own byte buffer.
#[doc(hidden)]
pub struct InflateWindow {
    bytes: Vec<u8>,
    pos: usize,
    tables: Vec<WideTables>,
    try_spans: bool,
}

impl InflateWindow {
    #[doc(hidden)]
    pub fn new(inflater: &mut Inflater, row_bytes: usize) -> Result<Self, Error> {
        let len = inflater
            .limit
            .min(WINDOW_SIZE.saturating_add(row_bytes.max(16 * 1024)));
        let mut bytes = core::mem::take(&mut inflater.history);
        let pos = inflater.total_out.min(bytes.len());
        if pos == bytes.len() {
            bytes.rotate_left(inflater.history_pos);
        }
        if len > bytes.len() {
            bytes
                .try_reserve_exact(len - bytes.len())
                .map_err(|_| Error::Allocation)?;
        }
        bytes.resize(len, 0);
        inflater.history_pos = pos;
        Ok(Self {
            bytes,
            pos,
            tables: Vec::new(),
            try_spans: false,
        })
    }

    #[doc(hidden)]
    pub fn from_image(inflater: &mut Inflater, samples: &mut Vec<u8>) -> Option<Self> {
        debug_assert_eq!(inflater.total_out, 0);
        debug_assert!(samples.is_empty());
        if samples.capacity() < inflater.limit {
            return None;
        }
        inflater.history = Vec::new();
        inflater.history_pos = 0;
        Some(Self {
            bytes: core::mem::take(samples),
            pos: 0,
            tables: Vec::new(),
            try_spans: true,
        })
    }

    /// Initialize only the portion of the reserved image that inflate can
    /// reach next. A short or invalid stream should not touch the full image.
    #[doc(hidden)]
    #[inline]
    pub fn grow_image(&mut self, inflater: &Inflater, stride: usize) {
        let limit = inflater.limit;
        let room = stride.max(16 * 1024);
        let end = self.pos.saturating_add(room).min(limit);
        if self.bytes.len() < end {
            let size = self.bytes.len().saturating_mul(2).max(end).min(limit);
            self.bytes.resize(size, 0);
        }
    }

    #[doc(hidden)]
    #[inline]
    pub fn filter_at(&self, position: usize) -> u8 {
        self.bytes[position]
    }

    #[doc(hidden)]
    pub fn into_image(self) -> Vec<u8> {
        self.bytes
    }

    #[inline(never)]
    #[doc(hidden)]
    pub fn process(
        &mut self,
        inflater: &mut Inflater,
        input: &[u8],
        row: &mut [u8],
    ) -> Result<InflateProgress, Error> {
        let (start, progress) = self.process_span(inflater, input, row.len())?;
        row[..progress.written].copy_from_slice(&self.bytes[start..self.pos]);
        Ok(progress)
    }

    #[doc(hidden)]
    #[inline]
    pub fn process_span(
        &mut self,
        inflater: &mut Inflater,
        input: &[u8],
        len: usize,
    ) -> Result<(usize, InflateProgress), Error> {
        if len > self.bytes.len() - self.pos {
            if let Some(error) = &inflater.failure {
                return Err(error.clone());
            }
            // The filtered bytes are still available here. Checksum a full
            // window span before moving history back to the start.
            inflater
                .checksum
                .update(&self.bytes[inflater.history_pos..self.pos]);
            let slide = self.pos - WINDOW_SIZE;
            self.bytes.copy_within(slide..self.pos, 0);
            self.pos = WINDOW_SIZE;
            inflater.history_pos = self.pos;
        }
        let start = self.pos;
        let progress = inflater.process_output::<true, false>(
            input,
            &mut self.bytes[..start + len],
            start,
            &mut self.tables,
        )?;
        self.pos += progress.written;
        Ok((start, progress))
    }

    /// Inflate a span of rows into the existing history buffer. An invalid
    /// token or filter is retried a row at a time to preserve error order.
    #[doc(hidden)]
    #[inline]
    pub fn process_rows(
        &mut self,
        inflater: &mut Inflater,
        input: &[u8],
        stride: usize,
    ) -> Result<Option<(usize, &[u8])>, Error> {
        debug_assert!(stride >= 512);
        let start = self.pos;
        let old_total = inflater.total_out;
        // Leave the last row and the zlib trailer to the ordinary pipeline.
        let available = (self.bytes.len() - start).min(
            inflater
                .limit
                .saturating_sub(old_total)
                .saturating_sub(stride),
        );
        if !self.try_spans || available / 2 < stride || inflater.failure.is_some() {
            return Ok(None);
        }
        let output = &mut self.bytes[..start + available];
        let mut written = start;
        match inflater.state {
            State::Codes => {}
            State::Literal(value) => {
                output[written] = value;
                inflater.total_out += 1;
                written += 1;
            }
            State::Copy { distance, left } => {
                inflater.copy_output::<true>(output, distance, written, left);
                written += left;
            }
            _ => return Ok(None),
        }
        let mut bits = Bits::new(input);
        bits.word = inflater.word;
        bits.count = inflater.bit_count;
        let result = inflater.wide_codes(&mut bits, output, &mut written, &mut self.tables);
        let filtered = &self.bytes[start..written];
        let valid_filters = filtered.chunks(stride).all(|row| row[0] <= 4);
        if let Ok(ended) = result
            && !filtered.is_empty()
            && valid_filters
            && let Some(total_in) = inflater.total_in.checked_add(bits.pos)
        {
            inflater.word = bits.word;
            inflater.bit_count = bits.count;
            inflater.total_in = total_in;
            inflater.state = State::Codes;
            if ended {
                inflater.end_block::<false>();
            }
            self.pos = written;
            return Ok(Some((bits.pos, filtered)));
        }
        inflater.total_out = old_total;
        if result.is_err() || !valid_filters {
            // Replay a corrupt span once. Repeated speculation across the
            // same rows would revisit more input each time a row completes.
            self.try_spans = false;
        }
        if matches!(result, Err(Error::Allocation)) {
            return Err(Error::Allocation);
        }
        Ok(None)
    }

    #[doc(hidden)]
    pub fn into_history(mut self, output_limit: usize) -> Vec<u8> {
        self.bytes.truncate(history_size(output_limit));
        self.bytes
    }

    #[doc(hidden)]
    pub fn memory_bytes(&self) -> usize {
        self.bytes.capacity() + self.tables.capacity() * core::mem::size_of::<WideTables>()
    }
}

fn history_size(output_limit: usize) -> usize {
    output_limit.clamp(1, WINDOW_SIZE).next_power_of_two()
}

fn remember_ring(
    history: &mut [u8],
    history_pos: &mut usize,
    total_out: &mut usize,
    bytes: &[u8],
) {
    *total_out += bytes.len();
    let size = history.len();
    let end = *history_pos + bytes.len();
    let next = end & (size - 1);
    if end <= size {
        history[*history_pos..end].copy_from_slice(bytes);
    } else {
        // A whole window can overwrite everything older in this copy.
        let bytes = &bytes[bytes.len().saturating_sub(size)..];
        let start = (next + size - bytes.len()) & (size - 1);
        let (tail, head) = bytes.split_at(size - start);
        history[start..].copy_from_slice(tail);
        history[..head.len()].copy_from_slice(head);
    }
    *history_pos = next;
}

#[inline]
fn copy_match_ring(
    history: &mut [u8],
    history_pos: &mut usize,
    total_out: &mut usize,
    distance: usize,
    output: &mut [u8],
) {
    let n = output.len();
    let size = history.len();
    if distance == 1 {
        let value = history[(*history_pos + size - 1) & (size - 1)];
        output.fill(value);
        let end = *history_pos + n;
        if end <= size {
            history[*history_pos..end].fill(value);
        } else {
            history[*history_pos..].fill(value);
            history[..end - size].fill(value);
        }
        *history_pos = end & (size - 1);
        *total_out += n;
        return;
    }
    let start = (*history_pos + size - distance) & (size - 1);
    if n >= 16 && matches!(distance, 2 | 4 | 8) {
        copy_short_period_ring(history, history_pos, total_out, distance, start, output);
        return;
    }
    let seed = distance.min(n);
    let end = start + seed;
    if end <= size {
        output[..seed].copy_from_slice(&history[start..end]);
    } else {
        let first = size - start;
        output[..first].copy_from_slice(&history[start..]);
        output[first..seed].copy_from_slice(&history[..end - size]);
    }
    let mut filled = seed;
    while filled < n {
        let count = filled.min(n - filled);
        output.copy_within(..count, filled);
        filled += count;
    }
    remember_ring(history, history_pos, total_out, output);
}

#[inline(never)]
fn copy_short_period_ring(
    history: &mut [u8],
    history_pos: &mut usize,
    total_out: &mut usize,
    distance: usize,
    start: usize,
    output: &mut [u8],
) {
    let mask = history.len() - 1;
    let pattern = if distance == 8
        && let Some(bytes) = history[start..].first_chunk::<8>()
    {
        *bytes
    } else {
        core::array::from_fn(|i| history[(start + (i & (distance - 1))) & mask])
    };
    let (words, tail) = output.as_chunks_mut::<8>();
    words.fill(pattern);
    tail.copy_from_slice(&pattern[..tail.len()]);
    remember_ring(history, history_pos, total_out, output);
}

/// Why a streaming codec stopped. Only `Done` proves checksum-verified completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamStatus {
    NeedInput,
    NeedOutput,
    Done,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InflateProgress {
    /// Bytes accepted from this call's input. Never includes bytes after zlib.
    pub consumed: usize,
    /// Bytes initialized in this call's output buffer.
    pub written: usize,
    pub status: StreamStatus,
}

#[derive(Clone, Copy)]
enum State {
    HeaderCmf,
    HeaderFlags(u8),
    BlockFinal,
    BlockType,
    StoredLength,
    StoredComplement(usize),
    Stored(usize),
    DynamicCounts,
    DynamicCodeLengths,
    DynamicLengths,
    DynamicRepeat { value: u8, base: usize, extra: u8 },
    Codes,
    Literal(u8),
    LengthExtra(usize),
    DistanceCode(usize),
    DistanceExtra { length: usize, symbol: usize },
    Copy { distance: usize, left: usize },
    Adler,
    Done,
}

/// Resumable RFC 1950/1951 decoder with at most 32 KiB of history allocation.
///
/// Retains partial fields, code-length repeats, Huffman symbols and matches;
/// never replays previously consumed input. Output is provisional until `Done`.
/// Pass only unconsumed input on the next call, with fresh output space. An
/// error is terminal and is returned again by subsequent calls.
#[derive(Clone)]
pub struct Inflater {
    state: State,
    word: u64,
    bit_count: u8,
    final_block: bool,
    window: usize,
    history: Vec<u8>,
    // Next ring write. When InflateWindow owns the history bytes, this is
    // the first filtered byte still pending an Adler update in that window.
    history_pos: usize,
    // None borrows fixed tables; Some owns a dynamic table.
    literals: Option<Huffman>,
    distances: Option<Huffman<32>>,
    code_lengths: [u8; 19],
    lengths: [u8; 318],
    nl: usize,
    nd: usize,
    nc: usize,
    index: usize,
    checksum: Adler32,
    total_in: usize,
    total_out: usize,
    limit: usize,
    failure: Option<Error>,
}

impl Inflater {
    pub fn new(output_limit: usize) -> Result<Self, Error> {
        Self::with_history(output_limit, Vec::new())
    }
    #[doc(hidden)]
    pub fn with_history(output_limit: usize, mut history: Vec<u8>) -> Result<Self, Error> {
        // A distance cannot exceed produced bytes or the output limit. Round
        // the bounded history to a power of two to retain masked ring indices.
        let size = history_size(output_limit);
        if history.len() != size {
            history = super::zeroed(size.max(8))?;
            history.truncate(size);
        }
        // Every match is bounded by this stream's produced bytes, so reused
        // history entries cannot be read before they are overwritten.
        Ok(Self::from_history(output_limit, history, State::HeaderCmf))
    }

    fn from_history(output_limit: usize, history: Vec<u8>, state: State) -> Self {
        Self {
            state,
            word: 0,
            bit_count: 0,
            final_block: false,
            window: 32768,
            history,
            history_pos: 0,
            literals: None,
            distances: None,
            code_lengths: [0; 19],
            lengths: [0; 318],
            nl: 0,
            nd: 0,
            nc: 0,
            index: 0,
            checksum: Adler32::new(),
            total_in: 0,
            total_out: 0,
            limit: output_limit,
            failure: None,
        }
    }
    #[doc(hidden)]
    pub fn into_history(self) -> Vec<u8> {
        self.history
    }
    #[inline]
    pub fn total_in(&self) -> usize {
        self.total_in
    }
    #[inline]
    pub fn total_out(&self) -> usize {
        self.total_out
    }
    /// Decoder-owned memory, excluding the caller's input and output buffers.
    #[inline]
    pub fn working_memory_bytes(&self) -> usize {
        core::mem::size_of::<Self>() + self.history.capacity()
    }
    #[inline]
    pub fn is_done(&self) -> bool {
        matches!(self.state, State::Done) && self.failure.is_none()
    }
    #[doc(hidden)]
    #[inline]
    pub fn prefer_contiguous_output(&self) -> bool {
        // The direct row path already handles stored bytes and long repeated
        // matches efficiently. Use wider tables once enough coded input has
        // gone through this stream to amortize the setup and staging copy.
        self.total_in >= 256
            && self.total_in >= self.total_out.div_ceil(64)
            && matches!(
                self.state,
                State::Codes | State::Literal(_) | State::Copy { .. }
            )
    }
    #[doc(hidden)]
    #[inline]
    pub fn stored_remaining(&self) -> usize {
        match self.state {
            State::Stored(left) => left,
            _ => 0,
        }
    }
    /// Confirm end-of-input after all pending output has been drained.
    pub fn finish(&self) -> Result<(), Error> {
        if let Some(error) = &self.failure {
            Err(error.clone())
        } else if self.is_done() {
            Ok(())
        } else {
            Err(Error::Truncated)
        }
    }
    #[inline]
    pub fn process(&mut self, input: &[u8], output: &mut [u8]) -> Result<InflateProgress, Error> {
        self.process_output::<false, false>(input, output, 0, &mut Vec::new())
    }
    fn process_output<const CONTIGUOUS: bool, const RAW: bool>(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        start: usize,
        tables: &mut Vec<WideTables>,
    ) -> Result<InflateProgress, Error> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let mut bits = Bits {
            input,
            pos: 0,
            word: self.word,
            count: self.bit_count,
            chunks: &[],
            prior: 0,
            strict_distances: false,
        };
        // Bound output once so each literal needs only a slot check.
        let available = (output.len() - start).min(self.limit - self.total_out);
        let result =
            self.run::<CONTIGUOUS, RAW>(&mut bits, &mut output[..start + available], start, tables);
        self.word = bits.word;
        self.bit_count = bits.count;
        self.total_in = match self.total_in.checked_add(bits.pos) {
            Some(n) => n,
            None => {
                self.failure = Some(Error::LimitExceeded);
                return Err(Error::LimitExceeded);
            }
        };
        match result {
            Ok((written, status)) => Ok(InflateProgress {
                consumed: bits.pos,
                written: written - start,
                status,
            }),
            Err(error) => {
                self.failure = Some(error.clone());
                Err(error)
            }
        }
    }
    fn remember(&mut self, bytes: &[u8]) {
        remember_ring(
            &mut self.history,
            &mut self.history_pos,
            &mut self.total_out,
            bytes,
        );
    }
    #[inline]
    fn begin_copy(&mut self, length: usize, distance: usize) -> Result<(), Error> {
        if distance > self.total_out || distance > self.window {
            return Err(Error::Invalid("distance outside history window"));
        }
        if length > self.limit - self.total_out {
            return Err(Error::LimitExceeded);
        }
        self.state = State::Copy {
            distance,
            left: length,
        };
        Ok(())
    }
    #[inline]
    fn copy_match(&mut self, distance: usize, output: &mut [u8]) {
        copy_match_ring(
            &mut self.history,
            &mut self.history_pos,
            &mut self.total_out,
            distance,
            output,
        );
    }

    #[inline]
    fn copy_output<const CONTIGUOUS: bool>(
        &mut self,
        output: &mut [u8],
        distance: usize,
        mut pos: usize,
        length: usize,
    ) {
        if CONTIGUOUS {
            let source = pos - distance;
            let end = pos + length;
            if distance == 1 {
                let value = output[source];
                output[pos..end].fill(value);
            } else {
                while pos < end {
                    let n = (pos - source).min(end - pos);
                    output.copy_within(source..source + n, pos);
                    pos += n;
                }
            }
            self.total_out += length;
        } else {
            self.copy_match(distance, &mut output[pos..pos + length]);
        }
    }

    /// Fast register-resident loop for non-contiguous streaming `Inflater::process`.
    /// Decodes directly into `output[written..]` using the 9-bit primary Huffman
    /// tables, copying in-buffer matches without touching the ring buffer and
    /// flushing `self.remember` in bulk.
    fn decode_stream_fast(
        &mut self,
        bits: &mut Bits<'_>,
        output: &mut [u8],
        written: &mut usize,
    ) -> Result<bool, Error> {
        let out_len = output.len();
        if bits.input.len().saturating_sub(bits.pos) < 8 || out_len.saturating_sub(*written) < 16 {
            return Ok(false);
        }
        let lit_fast = &self.literals.as_ref().unwrap_or(&FIXED.0).fast;
        let dist_fast = &self.distances.as_ref().unwrap_or(&FIXED.1).fast;
        let history = &mut self.history;
        let history_pos = &mut self.history_pos;
        let total_out = &mut self.total_out;

        let input = bits.input;
        let input_end = input.len() - 8;
        let output_end = out_len - 16;
        let start_cursor = bits.pos;
        let mut cursor = start_cursor;
        let mut word = bits.word;
        let mut count = bits.count;
        let mut pos = *written;
        let mut synced = pos;
        let mut ended = false;
        let window = self.window;
        let base_total_out = *total_out;
        let limit = self.limit;

        // Initial 64-bit refill (leaving `count` in 56..=63).
        let bytes = u64::from_le_bytes(input[cursor..cursor + 8].try_into().unwrap());
        word |= bytes << count;
        cursor += usize::from((63 - count) / 8);
        count |= 56;

        'decode: loop {
            let entry = lit_fast[(word & 511) as usize];
            let n = (entry & 15) as u8;
            if n == 0 {
                break 'decode;
            }
            if entry < 4096 {
                // Decode up to 3 literals per refill directly into `output`.
                output[pos] = (entry >> 4) as u8;
                pos += 1;
                word >>= n;
                count -= n;

                let e2 = lit_fast[(word & 511) as usize];
                if (1..4096).contains(&e2) {
                    let n2 = (e2 & 15) as u8;
                    output[pos] = (e2 >> 4) as u8;
                    pos += 1;
                    word >>= n2;
                    count -= n2;

                    let e3 = lit_fast[(word & 511) as usize];
                    if (1..4096).contains(&e3) {
                        let n3 = (e3 & 15) as u8;
                        output[pos] = (e3 >> 4) as u8;
                        pos += 1;
                        word >>= n3;
                        count -= n3;
                    }
                }
            } else {
                let token_word = word;
                let token_count = count;
                word >>= n;
                count -= n;
                let symbol = usize::from(entry >> 4);
                if symbol == 256 {
                    ended = true;
                    break 'decode;
                }
                let index = symbol.wrapping_sub(257);
                if index > 28 {
                    if pos > synced {
                        remember_ring(history, history_pos, total_out, &output[synced..pos]);
                    }
                    bits.pos = cursor;
                    bits.word = word;
                    bits.count = count;
                    *written = pos;
                    return Err(Error::Invalid("reserved literal symbol"));
                }
                let len = match index {
                    0..=7 => index + 3,
                    28 => 258,
                    _ => {
                        let extra_n = LENGTH_EXTRA[index];
                        let extra = (word & ((1u64 << extra_n) - 1)) as usize;
                        word >>= extra_n;
                        count -= extra_n;
                        LENGTH_BASE[index] + extra
                    }
                };
                if len > out_len - pos {
                    word = token_word;
                    count = token_count;
                    break 'decode;
                }
                let dist_entry = dist_fast[(word & 511) as usize];
                let dist_n = (dist_entry & 15) as u8;
                if dist_n == 0 {
                    word = token_word;
                    count = token_count;
                    break 'decode;
                }
                let dist_sym = usize::from(dist_entry >> 4);
                if dist_sym >= 30 {
                    if pos > synced {
                        remember_ring(history, history_pos, total_out, &output[synced..pos]);
                    }
                    bits.pos = cursor;
                    bits.word = word;
                    bits.count = count;
                    *written = pos;
                    return Err(Error::Invalid("reserved distance symbol"));
                }
                word >>= dist_n;
                count -= dist_n;
                let extra_n = DIST_EXTRA[dist_sym];
                let distance = DIST_BASE[dist_sym] + (word & ((1u64 << extra_n) - 1)) as usize;
                word >>= extra_n;
                count -= extra_n;

                let produced_total = base_total_out + (pos - *written);
                if distance > produced_total || distance > window {
                    if pos > synced {
                        remember_ring(history, history_pos, total_out, &output[synced..pos]);
                    }
                    bits.pos = cursor;
                    bits.word = word;
                    bits.count = count;
                    *written = pos;
                    return Err(Error::Invalid("distance outside history window"));
                }
                if len > limit - produced_total {
                    if pos > synced {
                        remember_ring(history, history_pos, total_out, &output[synced..pos]);
                    }
                    bits.pos = cursor;
                    bits.word = word;
                    bits.count = count;
                    *written = pos;
                    return Err(Error::LimitExceeded);
                }

                if distance <= pos {
                    // Match source lies completely within the current output slice.
                    let start = pos - distance;
                    if len <= 8 && distance >= 8 && out_len - pos >= 8 {
                        output.copy_within(start..start + 8, pos);
                    } else if len <= 16 && distance >= 8 && out_len - pos >= 16 {
                        output.copy_within(start..start + 8, pos);
                        let next = pos + 8 - distance;
                        output.copy_within(next..next + 8, pos + 8);
                    } else if distance == 1 {
                        let b = output[start];
                        output[pos..pos + len].fill(b);
                    } else {
                        let mut left = len;
                        let mut dst = pos;
                        while left != 0 {
                            let chunk = (dst - start).min(left);
                            output.copy_within(start..start + chunk, dst);
                            dst += chunk;
                            left -= chunk;
                        }
                    }
                    pos += len;
                } else {
                    // Match reaches into the prior ring history; sync buffered bytes once.
                    if pos > synced {
                        remember_ring(history, history_pos, total_out, &output[synced..pos]);
                    }
                    copy_match_ring(
                        history,
                        history_pos,
                        total_out,
                        distance,
                        &mut output[pos..pos + len],
                    );
                    pos += len;
                    synced = pos;
                }
            }

            if cursor > input_end || pos > output_end {
                break 'decode;
            }
            let bytes = u64::from_le_bytes(input[cursor..cursor + 8].try_into().unwrap());
            word |= bytes << count;
            cursor += usize::from((63 - count) / 8);
            count |= 56;
        }

        if pos > synced {
            remember_ring(history, history_pos, total_out, &output[synced..pos]);
        }
        // Roll back whole prefetched bytes so the trailer or next chunk stays exact.
        let unused = usize::from(count / 8).min(cursor - start_cursor);
        cursor -= unused;
        count -= 8 * unused as u8;
        word &= (1u64 << count) - 1;
        bits.pos = cursor;
        bits.word = word;
        bits.count = count;
        *written = pos;
        Ok(ended)
    }

    #[inline(never)]
    fn wide_codes(
        &mut self,
        bits: &mut Bits<'_>,
        output: &mut [u8],
        written: &mut usize,
        tables: &mut Vec<WideTables>,
    ) -> Result<bool, Error> {
        #[cfg(all(target_arch = "x86_64", not(target_feature = "bmi2")))]
        let ended = super::x86::wide_codes(self, bits, output, written, tables);
        #[cfg(any(not(target_arch = "x86_64"), target_feature = "bmi2"))]
        let ended = self.decode_wide_codes::<false>(bits, output, written, tables);
        ended
    }

    #[inline(never)]
    fn ensure_wide_tables<'a>(
        literals: &Huffman,
        distances: &Huffman<32>,
        tables: &'a mut Vec<WideTables>,
    ) -> Result<&'a WideTables, Error> {
        if tables.is_empty() {
            tables.try_reserve_exact(1).map_err(|_| Error::Allocation)?;
            tables.push(WideTables {
                valid: false,
                literals: [[0; 512]; 8],
                distances: [0; 512],
            });
        }
        let table = &mut tables[0];
        if !table.valid {
            let pairing = literals.pairing();
            table.literals[0] = literals.pair_prefix(&pairing);
            let flat = table.literals.as_flattened_mut();
            flat.copy_within(0..512, 512);
            flat.copy_within(0..1024, 1024);
            flat.copy_within(0..2048, 2048);
            literals.pair_primary(&pairing, &mut table.literals);
            literals.combine_short_matches(distances, &mut table.literals);
            table.distances = distances.distance_primary();
            table.valid = true;
        }
        Ok(&tables[0])
    }

    #[inline(always)]
    pub(super) fn decode_wide_codes<const AVX2: bool>(
        &mut self,
        bits: &mut Bits<'_>,
        output: &mut [u8],
        written: &mut usize,
        tables: &mut Vec<WideTables>,
    ) -> Result<bool, Error> {
        let distances = self.distances.as_ref().unwrap_or(&FIXED.1);
        let start = *written;
        let ended = if let Some(literals) = &self.literals {
            let table = if tables.first().is_some_and(|t| t.valid) {
                &tables[0]
            } else {
                Self::ensure_wide_tables(literals, distances, tables)?
            };
            inflate_sized_fast::<_, true, AVX2>(
                bits,
                output,
                written,
                distances,
                table.literals.as_flattened().try_into().unwrap(),
                &table.distances,
                self.window,
            )?
        } else {
            let (literals, distance_fast) = &*FIXED_PRIMARY;
            inflate_sized_fast::<_, true, AVX2>(
                bits,
                output,
                written,
                distances,
                literals,
                distance_fast,
                self.window,
            )?
        };
        self.total_out += *written - start;
        // Keep at most four whole bytes beyond the current bit position.
        // Even if this was the last symbol, the aligned 32-bit Adler trailer
        // consumes those bytes without advancing into any trailing data.
        let unused = usize::from(bits.count.saturating_sub(32) / 8).min(bits.pos);
        bits.pos -= unused;
        bits.count -= 8 * unused as u8;
        bits.word &= (1u64 << bits.count) - 1;
        Ok(ended)
    }
    fn end_block<const RAW: bool>(&mut self) {
        self.state = if self.final_block {
            if RAW { State::Done } else { State::Adler }
        } else {
            State::BlockFinal
        };
    }
    fn run<const CONTIGUOUS: bool, const RAW: bool>(
        &mut self,
        bits: &mut Bits<'_>,
        output: &mut [u8],
        mut written: usize,
        tables: &mut Vec<WideTables>,
    ) -> Result<(usize, StreamStatus), Error> {
        let mut checksummed = if CONTIGUOUS {
            self.history_pos
        } else {
            written
        };
        macro_rules! stop {
            ($status:expr) => {{
                if !RAW && !CONTIGUOUS {
                    self.checksum.update(&output[checksummed..written]);
                }
                return Ok((written, $status));
            }};
        }
        macro_rules! read {
            ($n:expr) => {
                match bits.read($n) {
                    Ok(value) => value,
                    Err(Error::Truncated) => stop!(StreamStatus::NeedInput),
                    Err(error) => return Err(error),
                }
            };
        }
        macro_rules! symbol {
            ($tree:expr) => {
                match $tree.decode(bits) {
                    Ok(value) => value,
                    Err(Error::Truncated) => stop!(StreamStatus::NeedInput),
                    Err(error) => return Err(error),
                }
            };
        }
        'states: loop {
            match self.state {
                State::HeaderCmf => self.state = State::HeaderFlags(read!(8) as u8),
                State::HeaderFlags(cmf) => {
                    let flags = read!(8) as u8;
                    if cmf & 15 != 8
                        || cmf >> 4 > 7
                        || (u16::from(cmf) * 256 + u16::from(flags)) % 31 != 0
                    {
                        return Err(Error::Invalid("zlib header"));
                    }
                    if flags & 32 != 0 {
                        return Err(Error::Invalid("zlib dictionary not permitted"));
                    }
                    self.window = 1usize << ((cmf >> 4) + 8);
                    self.state = State::BlockFinal;
                }
                State::BlockFinal => {
                    self.final_block = read!(1) != 0;
                    self.state = State::BlockType;
                }
                State::BlockType => match read!(2) {
                    0 => {
                        bits.align();
                        self.state = State::StoredLength;
                    }
                    1 => {
                        self.literals = None;
                        self.distances = None;
                        self.state = State::Codes;
                    }
                    2 => self.state = State::DynamicCounts,
                    _ => return Err(Error::Invalid("reserved block type")),
                },
                State::StoredLength => self.state = State::StoredComplement(read!(16) as usize),
                State::StoredComplement(length) => {
                    if length ^ read!(16) as usize != 65535 {
                        return Err(Error::Invalid("stored block length"));
                    }
                    if length > self.limit - self.total_out {
                        return Err(Error::LimitExceeded);
                    }
                    if length == 0 {
                        self.end_block::<RAW>();
                    } else {
                        self.state = State::Stored(length);
                    }
                }
                State::Stored(left) => {
                    // A Huffman end code leaves at most 39 bits. The next
                    // block tag and byte alignment leave at most 32, which
                    // are consumed by the stored length and its complement.
                    debug_assert_eq!(bits.count, 0);
                    debug_assert!(left != 0);
                    let available = output.len() - written;
                    let n = left.min(available).min(bits.input.len() - bits.pos);
                    if n != 0 {
                        let bytes = &mut output[written..written + n];
                        bytes.copy_from_slice(&bits.input[bits.pos..bits.pos + n]);
                        bits.pos += n;
                        if CONTIGUOUS || self.final_block {
                            self.total_out += n;
                        } else {
                            self.remember(bytes);
                        }
                        written += n;
                    }
                    if n == left {
                        self.end_block::<RAW>();
                    } else {
                        self.state = State::Stored(left - n);
                        stop!(if n == available {
                            StreamStatus::NeedOutput
                        } else {
                            StreamStatus::NeedInput
                        });
                    }
                }
                State::DynamicCounts => {
                    let fields = read!(14);
                    self.nl = (fields & 31) as usize + 257;
                    self.nd = ((fields >> 5) & 31) as usize + 1;
                    self.nc = (fields >> 10) as usize + 4;
                    if self.nl > 286 {
                        return Err(Error::Invalid("too many literal codes"));
                    }
                    if RAW && self.nd > 30 {
                        return Err(Error::Invalid("too many distance codes"));
                    }
                    self.code_lengths.fill(0);
                    // DynamicLengths overwrites the prefix before either tree reads it.
                    self.index = 0;
                    self.state = State::DynamicCodeLengths;
                }
                State::DynamicCodeLengths => {
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    while self.index < self.nc {
                        self.code_lengths[ORDER[self.index]] = read!(3) as u8;
                        self.index += 1;
                    }
                    self.literals = Some(Huffman::new(&self.code_lengths, true, false)?);
                    self.index = 0;
                    self.state = State::DynamicLengths;
                }
                State::DynamicLengths => {
                    let end = self.nl + self.nd;
                    while self.index < end {
                        let (value, base, extra) = match symbol!(self.literals.as_ref().unwrap()) {
                            value @ 0..=15 => {
                                self.lengths[self.index] = value as u8;
                                self.index += 1;
                                continue;
                            }
                            16 if self.index != 0 => (self.lengths[self.index - 1], 3, 2),
                            17 => (0, 3, 3),
                            18 => (0, 11, 7),
                            _ => return Err(Error::Invalid("invalid code length repeat")),
                        };
                        self.state = State::DynamicRepeat { value, base, extra };
                        continue 'states;
                    }
                    if self.lengths[256] == 0 {
                        return Err(Error::Invalid("missing end of block code"));
                    }
                    self.literals = Some(Huffman::new(&self.lengths[..self.nl], false, false)?);
                    self.distances = Some(Huffman::new(&self.lengths[self.nl..end], false, true)?);
                    if CONTIGUOUS && let Some(tables) = tables.first_mut() {
                        tables.valid = false;
                    }
                    self.state = State::Codes;
                }
                State::DynamicRepeat { value, base, extra } => {
                    let n = base + read!(extra) as usize;
                    if n > self.nl + self.nd - self.index {
                        return Err(Error::Invalid("code length repeat overflow"));
                    }
                    self.lengths[self.index..self.index + n].fill(value);
                    self.index += n;
                    self.state = State::DynamicLengths;
                }
                State::Codes => loop {
                    if RAW && written == output.len() {
                        stop!(StreamStatus::NeedOutput);
                    }
                    if CONTIGUOUS
                        && output.len() - written >= if RAW { 256 } else { 16 }
                        && bits.input.len() - bits.pos >= 8
                        && self.wide_codes(bits, output, &mut written, tables)?
                    {
                        self.end_block::<RAW>();
                        break;
                    }
                    if !CONTIGUOUS
                        && output.len() - written >= 16
                        && bits.input.len() - bits.pos >= 8
                        && self.decode_stream_fast(bits, output, &mut written)?
                    {
                        self.end_block::<RAW>();
                        break;
                    }
                    match symbol!(self.literals.as_ref().unwrap_or(&FIXED.0)) {
                        value @ 0..=255 => {
                            let Some(slot) = output.get_mut(written) else {
                                if self.total_out == self.limit {
                                    return Err(Error::LimitExceeded);
                                }
                                self.state = State::Literal(value as u8);
                                stop!(StreamStatus::NeedOutput);
                            };
                            // Keep literal runs in this state, without another
                            // dispatch or a one-byte ring-copy operation.
                            *slot = value as u8;
                            if !CONTIGUOUS {
                                self.history[self.history_pos] = value as u8;
                                self.history_pos =
                                    (self.history_pos + 1) & (self.history.len() - 1);
                            }
                            self.total_out += 1;
                            written += 1;
                        }
                        256 => {
                            self.end_block::<RAW>();
                            break;
                        }
                        value @ 257..=285 => {
                            let index = value - 257;
                            // Save each suspension point before reading its
                            // field. Complete tokens avoid the outer dispatch;
                            // fragmented tokens resume in the existing states.
                            self.state = State::LengthExtra(index);
                            let length = LENGTH_BASE[index] + read!(LENGTH_EXTRA[index]) as usize;
                            self.state = State::DistanceCode(length);
                            let symbol = symbol!(self.distances.as_ref().unwrap_or(&FIXED.1));
                            if symbol >= 30 {
                                return Err(Error::Invalid("reserved distance symbol"));
                            }
                            self.state = State::DistanceExtra { length, symbol };
                            let distance = DIST_BASE[symbol] + read!(DIST_EXTRA[symbol]) as usize;
                            self.begin_copy(length, distance)?;
                            if length > output.len() - written {
                                break;
                            }
                            self.copy_output::<CONTIGUOUS>(output, distance, written, length);
                            written += length;
                            self.state = State::Codes;
                        }
                        _ => return Err(Error::Invalid("reserved literal symbol")),
                    }
                },
                State::Literal(value) => {
                    let Some(slot) = output.get_mut(written) else {
                        if self.total_out == self.limit {
                            return Err(Error::LimitExceeded);
                        }
                        stop!(StreamStatus::NeedOutput);
                    };
                    *slot = value;
                    if !CONTIGUOUS {
                        self.history[self.history_pos] = value;
                        self.history_pos = (self.history_pos + 1) & (self.history.len() - 1);
                    }
                    self.total_out += 1;
                    written += 1;
                    self.state = State::Codes;
                }
                State::LengthExtra(index) => {
                    self.state = State::DistanceCode(
                        LENGTH_BASE[index] + read!(LENGTH_EXTRA[index]) as usize,
                    )
                }
                State::DistanceCode(length) => {
                    let symbol = symbol!(self.distances.as_ref().unwrap_or(&FIXED.1));
                    if symbol >= 30 {
                        return Err(Error::Invalid("reserved distance symbol"));
                    }
                    self.state = State::DistanceExtra { length, symbol };
                }
                State::DistanceExtra { length, symbol } => {
                    let distance = DIST_BASE[symbol] + read!(DIST_EXTRA[symbol]) as usize;
                    self.begin_copy(length, distance)?;
                }
                State::Copy { distance, left } => {
                    if written == output.len() {
                        stop!(StreamStatus::NeedOutput);
                    }
                    let n = left.min(output.len() - written);
                    self.copy_output::<CONTIGUOUS>(output, distance, written, n);
                    written += n;
                    self.state = if n == left {
                        State::Codes
                    } else {
                        State::Copy {
                            distance,
                            left: left - n,
                        }
                    };
                }
                State::Adler => {
                    self.checksum.update(&output[checksummed..written]);
                    checksummed = written;
                    if CONTIGUOUS {
                        self.history_pos = written;
                    }
                    bits.align();
                    let expected = read!(32).swap_bytes();
                    if expected != self.checksum.finish() {
                        return Err(Error::Checksum);
                    }
                    self.state = State::Done;
                }
                State::Done => {
                    if RAW {
                        bits.align();
                    }
                    stop!(StreamStatus::Done);
                }
            }
        }
    }
}

/// Internal raw DEFLATE decoder for contiguous gzip input. The caller owns
/// the output and at least the preceding 32 KiB of history when resuming.
pub(crate) struct RawInflater {
    inflater: Inflater,
    tables: Vec<WideTables>,
}

impl RawInflater {
    pub(crate) fn new() -> Self {
        Self {
            inflater: Inflater::from_history(usize::MAX, Vec::new(), State::BlockFinal),
            tables: Vec::new(),
        }
    }

    #[inline]
    pub(crate) fn process(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        start: usize,
    ) -> Result<InflateProgress, Error> {
        self.inflater
            .process_output::<true, true>(input, output, start, &mut self.tables)
    }

    pub(crate) fn reset(&mut self) {
        self.inflater = Inflater::from_history(usize::MAX, Vec::new(), State::BlockFinal);
        if let Some(tables) = self.tables.first_mut() {
            tables.valid = false;
        }
    }

    // The wide lookup tables are derived from the current Huffman trees;
    // rebuild them lazily rather than copying the 18 KiB table allocation.
    pub(crate) fn checkpoint(&self) -> Self {
        Self {
            inflater: self.inflater.clone(),
            tables: Vec::new(),
        }
    }

    /// The exact end of the DEFLATE payload, excluding speculative trailer bytes.
    pub(crate) fn consumed(&self) -> usize {
        self.inflater.total_in - usize::from(self.inflater.bit_count / 8)
    }

    pub(crate) fn total_out(&self) -> usize {
        self.inflater.total_out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "reference-tests")]
    #[test]
    fn contiguous_output_keeps_history_and_exact_zlib_end() {
        use std::io::Write;

        const ROW: usize = 1153;
        let mut random = 0x452f_75a3u32;
        let prefix: Vec<_> = (0..24 * 1024)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                random as u8
            })
            .collect();
        let filtered: Vec<_> = (0..ROW * 121)
            .map(|i| {
                if i / prefix.len() == 2 {
                    ((i / 3) & 63) as u8
                } else {
                    prefix[i % prefix.len()]
                }
            })
            .collect();
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        encoder.write_all(&filtered).unwrap();
        let mut wire = encoder.finish().unwrap();
        let zlib_bytes = wire.len();
        wire.extend([0x97; 64]);

        for fragment in [1, 17, 1024, 8192, wire.len()] {
            for switch_at in [0, ROW * 41] {
                let mut inflater = Inflater::new(filtered.len()).unwrap();
                let mut window = None;
                let mut result = Vec::with_capacity(filtered.len());
                let mut row = [0; ROW];
                let mut read = 0;
                while !inflater.is_done() {
                    let end = wire.len().min(read + fragment);
                    let wanted = (ROW - result.len() % ROW).min(filtered.len() - result.len());
                    if result.len() == switch_at && window.is_none() {
                        window = Some(InflateWindow::new(&mut inflater, ROW).unwrap());
                    }
                    let input = &wire[read..end];
                    let output = &mut row[..wanted];
                    let progress = match window.as_mut() {
                        Some(window) => window.process(&mut inflater, input, output),
                        None => inflater.process(input, output),
                    }
                    .unwrap();
                    assert!(progress.consumed != 0 || progress.written != 0 || inflater.is_done());
                    read += progress.consumed;
                    result.extend_from_slice(&row[..progress.written]);
                }
                assert_eq!(read, zlib_bytes, "fragment={fragment} switch={switch_at}");
                assert_eq!(result, filtered, "fragment={fragment} switch={switch_at}");
                assert!(
                    window.unwrap().pos < result.len(),
                    "the window must have moved"
                );
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn contiguous_output_checks_the_trailer_and_keeps_a_terminal_error() {
        use std::io::Write;

        let raw: Vec<_> = (0..100_003usize)
            .map(|i| (i * 31 + i / 269) as u8)
            .collect();
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::none());
        encoder.write_all(&raw).unwrap();
        let mut input = encoder.finish().unwrap();
        *input.last_mut().unwrap() ^= 1;
        let trailer = input.len() - 4;
        for split in [true, false] {
            let mut inflater = Inflater::new(raw.len()).unwrap();
            let mut row = [0; 131];
            let mut window = InflateWindow::new(&mut inflater, row.len()).unwrap();
            let mut read = 0;
            let mut written = 0;
            loop {
                let end = if !split {
                    input.len()
                } else if read < trailer {
                    trailer
                } else {
                    read + 1
                };
                match window.process(&mut inflater, &input[read..end], &mut row) {
                    Ok(progress) => {
                        assert!(progress.consumed != 0 || progress.written != 0);
                        assert_ne!(progress.status, StreamStatus::Done);
                        read += progress.consumed;
                        let end = written + progress.written;
                        assert_eq!(row[..progress.written], raw[written..end]);
                        written = end;
                    }
                    Err(error) => {
                        assert_eq!(error, Error::Checksum);
                        if split {
                            assert_eq!(read, input.len() - 1);
                            assert_eq!(written, raw.len());
                        } else {
                            assert!(written < raw.len());
                        }
                        assert_eq!(inflater.total_out(), raw.len());
                        assert!(window.pos < written, "the window must have moved");
                        break;
                    }
                }
            }
            // Ask for enough output to enter the slide branch. It must
            // return the sticky checksum failure before moving the window.
            let mut larger_row = vec![0; window.bytes.len() - window.pos + 1];
            assert_eq!(
                window.process(&mut inflater, &[], &mut larger_row),
                Err(Error::Checksum),
            );
            assert_eq!(inflater.finish(), Err(Error::Checksum));
        }
    }

    #[test]
    fn reused_history_cannot_supply_a_match_before_the_new_stream_prefix() {
        use super::super::{FIXED_CODES, huffman_fixtures::Wire};
        let mut first = Inflater::new(3).unwrap();
        first.remember(b"old");
        let mut next = Inflater::with_history(3, first.into_history()).unwrap();
        let mut wire = Wire::default();
        wire.put(3, 3);
        let (word, bits) = FIXED_CODES[257];
        wire.put(u32::from(word), bits); // Length three.
        wire.put(0, 5); // Distance one.
        let encoded = wire.finish(b"ddd", false);
        let mut output = [0; 3];
        assert_eq!(
            next.process(&encoded, &mut output),
            Err(Error::Invalid("distance outside history window"))
        );
        assert_eq!(output, [0; 3]);
    }

    #[test]
    fn history_writes_preserve_the_ring_after_oversized_copies() {
        let mut inflater = Inflater::new(1 << 18).unwrap();
        let mut history = vec![0; inflater.history.len()];
        let mut position = 0;
        let mut total = 0;
        for (step, length) in [0, 17, 32749, 31, 32768, 65535, 32770, 5]
            .into_iter()
            .enumerate()
        {
            let bytes: Vec<u8> = (0..length)
                .map(|n| (n * 37 + (n >> 8) + step * 93) as u8)
                .collect();
            inflater.remember(&bytes);
            for byte in bytes {
                history[position] = byte;
                position = (position + 1) % history.len();
            }
            total += length;
            assert_eq!(inflater.history, history);
            assert_eq!(inflater.history_pos, position);
            assert_eq!(inflater.total_out(), total);
        }
    }
}
