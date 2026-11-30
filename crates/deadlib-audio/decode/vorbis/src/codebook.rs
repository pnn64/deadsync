//! Vorbis section 3: entry-order Huffman assignment and lookup types 0/1/2.
use crate::{
    Budget, CodebookBehavior, Error, Limits, ParseOptions,
    bitpack::{BitReader, ilog},
    reserve,
};

const LEAF: u32 = 1 << 31;
const MISSING: u32 = u32::MAX;

/// Flat decode tree with an optional bounded prefix table in the same buffer.
/// Single-entry books consume one bit (both values accepted), as required by
/// the 2015 specification erratum.
pub struct Huffman {
    nodes: Vec<[u32; 2]>,
    singleton: u32,
    prefix_start: u32,
    prefix_mask: u16,
    prefix_bits: u8,
}
impl Huffman {
    /// Zero lengths indicate unused entries. All other lengths are 1..=32.
    pub fn from_lengths(lengths: &[u8], max_nodes: usize) -> Result<Self, Error> {
        let mut budget = Budget {
            remaining: usize::MAX,
        };
        let mut tree = Self::build(lengths, max_nodes, &mut budget, false)?;
        tree.accelerate(lengths, &mut budget)?;
        Ok(tree)
    }
    fn build(
        lengths: &[u8],
        max_nodes: usize,
        budget: &mut Budget,
        allow_empty: bool,
    ) -> Result<Self, Error> {
        if lengths.len() >= LEAF as usize {
            return Err(Error::LimitExceeded("Huffman entries"));
        }
        let used = lengths.iter().filter(|&&n| n != 0).count();
        if used == 0 {
            if allow_empty {
                return Ok(Self {
                    nodes: Vec::new(),
                    singleton: MISSING,
                    prefix_start: 0,
                    prefix_mask: 0,
                    prefix_bits: 0,
                });
            }
            return Err(Error::Invalid("empty Huffman tree"));
        }
        if used == 1 {
            let entry = lengths.iter().position(|&n| n != 0).unwrap();
            if lengths[entry] != 1 {
                return Err(Error::Invalid("single-entry codeword length must be one"));
            }
            return Ok(Self {
                nodes: Vec::new(),
                singleton: entry as u32,
                prefix_start: 0,
                prefix_mask: 0,
                prefix_bits: 0,
            });
        }
        let mut nodes = Vec::new();
        add_node(&mut nodes, max_nodes, budget)?;
        // Free prefixes are MSB-aligned. Splitting the lowest eligible
        // prefix leaves its leftmost code assigned and its right siblings
        // free. This keeps free prefixes ordered from lowest at the
        // deepest level to highest at the shallowest level.
        let mut free = [0u32; 33];
        let mut available = 1u64;
        for (entry, &length) in lengths.iter().enumerate() {
            if length == 0 {
                continue;
            }
            if length > 32 {
                return Err(Error::Invalid("Huffman codeword length"));
            }
            let length = length as usize;
            let through_length = (1u64 << (length + 1)) - 1;
            let eligible = available & through_length;
            if eligible == 0 {
                return Err(Error::Invalid("overspecified Huffman tree"));
            }
            let depth = eligible.ilog2() as usize;
            let code = free[depth];
            available ^= 1u64 << depth;
            available |= through_length & (u64::MAX << (depth + 1));
            for (d, slot) in free.iter_mut().enumerate().take(length + 1).skip(depth + 1) {
                *slot = code | (1u32 << (32 - d));
            }
            let mut node = 0usize;
            for d in 0..length {
                let branch = ((code >> (31 - d)) & 1) as usize;
                if d + 1 == length {
                    if nodes[node][branch] != MISSING {
                        return Err(Error::Invalid("Huffman leaf collision"));
                    }
                    nodes[node][branch] = LEAF | entry as u32;
                } else {
                    if nodes[node][branch] == MISSING {
                        let next = add_node(&mut nodes, max_nodes, budget)?;
                        nodes[node][branch] = next;
                    }
                    if nodes[node][branch] & LEAF != 0 {
                        return Err(Error::Invalid("Huffman prefix collision"));
                    }
                    node = nodes[node][branch] as usize;
                }
            }
        }
        if available != 0 {
            return Err(Error::Invalid("underspecified Huffman tree"));
        }
        Ok(Self {
            nodes,
            singleton: MISSING,
            prefix_start: 0,
            prefix_mask: 0,
            prefix_bits: 0,
        })
    }

    fn for_index(
        lengths: &[u8],
        max_nodes: usize,
        budget: &mut Budget,
        allow_empty: bool,
    ) -> Result<Self, Error> {
        // A complete prefix tree with N leaves has N - 1 interior nodes.
        // Sum the leaf spans without assigning or walking their codewords.
        let mut used = 0;
        let mut span = 0u64;
        for &length in lengths {
            if length != 0 {
                debug_assert!(length <= 32);
                used += 1;
                span += 1u64 << (32 - length);
            }
        }
        if used < 2 || span != 1u64 << 32 {
            // Keep the exact diagnostics for malformed and singleton books.
            return Self::build(lengths, max_nodes, budget, allow_empty);
        }
        let node_count: usize = used - 1;
        if node_count > max_nodes {
            return Err(Error::LimitExceeded("Huffman nodes"));
        }
        budget.charge(node_count * core::mem::size_of::<[u32; 2]>())?;
        // Preserve the storage estimate used by the stream decoder's limits.
        let mut nodes = Vec::new();
        reserve(&mut nodes, node_count.next_power_of_two().max(4))?;
        Ok(Self {
            nodes,
            singleton: MISSING,
            prefix_start: 0,
            prefix_mask: 0,
            prefix_bits: 0,
        })
    }
    fn accelerate(&mut self, lengths: &[u8], budget: &mut Budget) -> Result<(), Error> {
        // Four low tag bits hold a short leaf's consumed length; zero tags a
        // continuation node. Large public from_lengths inputs keep the tree
        // path rather than imposing an additional format/entry limit.
        if self.singleton != MISSING
            || self.prefix_bits != 0
            || lengths.len() > 1 << 28
            || self.nodes.len() > 1 << 28
        {
            return Ok(());
        }
        let maximum = lengths.iter().copied().max().unwrap_or(0);
        if maximum <= 2 {
            return Ok(());
        }
        let used = lengths.iter().filter(|&&length| length != 0).count();
        // The wider table costs at most 8 KiB per book. Keep the compact
        // table when setup and synthesis are sharing a tight memory limit.
        let (max_width, extra_bits) = if budget.remaining >= 64 << 20 {
            (11, 2)
        } else {
            (8, 0)
        };
        let mut width = maximum
            .min(max_width)
            .min(ilog(used as u32) as u8 + extra_bits);
        while width != 0 && (4usize << width) > budget.remaining {
            width -= 1;
        }
        if width < 2 {
            return Ok(());
        }
        let pairs = 1usize << (width - 1);
        let start = self.nodes.len();
        if self.nodes.try_reserve_exact(pairs).is_err() {
            return Ok(());
        }
        budget.charge(pairs * 8)?;
        self.nodes.resize(start + pairs, [MISSING; 2]);
        fill_prefix(&mut self.nodes, 0, 0, 0, width, start);
        self.prefix_start = (start * 2) as u32;
        self.prefix_mask = (1u16 << width) - 1;
        self.prefix_bits = width;
        Ok(())
    }
    #[inline(always)]
    pub fn decode(&self, bits: &mut BitReader<'_>) -> Result<u32, Error> {
        let width = self.prefix_bits as u32;
        if width != 0 {
            if let Some(word) = bits.peek_prefix(width, self.prefix_mask) {
                let entry = self.nodes.as_flattened()[self.prefix_start as usize + word as usize];
                if entry != MISSING {
                    let consumed = entry & 15;
                    if consumed != 0 {
                        bits.consume(consumed);
                        return Ok(entry >> 4);
                    }
                    bits.consume(width);
                    return self.decode_from(bits, (entry >> 4) as usize);
                }
            }
        } else {
            if self.singleton != MISSING {
                bits.read(1)?;
                return Ok(self.singleton);
            }
            if self.nodes.is_empty() {
                return Err(Error::EndOfPacket);
            }
        }
        self.decode_from(bits, 0)
    }
    #[inline(never)]
    fn decode_from(&self, bits: &mut BitReader<'_>, mut node: usize) -> Result<u32, Error> {
        loop {
            let next = self.nodes[node][bits.read(1)? as usize];
            if next == MISSING {
                return Err(Error::Invalid("unused Huffman prefix"));
            }
            if next & LEAF != 0 {
                return Ok(next & !LEAF);
            }
            node = next as usize;
        }
    }
    pub fn node_count(&self) -> usize {
        self.nodes.len()
            - if self.prefix_bits == 0 {
                0
            } else {
                1usize << (self.prefix_bits - 1)
            }
    }
    /// Empty books are available only through the explicit parsing policy.
    /// Their scalar reads fail without consuming or exhausting the bit reader.
    pub fn is_empty(&self) -> bool {
        // Index-only validation reserves the interior nodes without linking them.
        self.nodes.capacity() == 0 && self.singleton == MISSING
    }
    fn storage_bytes(&self) -> usize {
        self.nodes.capacity() * core::mem::size_of::<[u32; 2]>()
    }
}
// Traverse only the prefix levels. Short leaves fill all suffix aliases;
// each table slot is written once, without walking every prefix from the root.
fn fill_prefix(
    nodes: &mut [[u32; 2]],
    node: usize,
    depth: u8,
    prefix: usize,
    width: u8,
    start: usize,
) {
    for branch in 0..2 {
        let next = nodes[node][branch];
        if next == MISSING {
            continue;
        }
        let word = prefix | branch << depth;
        let bits = depth + 1;
        if next & LEAF != 0 {
            let entry = ((next & !LEAF) << 4) | bits as u32;
            for word in (word..1usize << width).step_by(1usize << bits) {
                nodes[start + word / 2][word & 1] = entry;
            }
        } else if bits == width {
            nodes[start + word / 2][word & 1] = next << 4;
        } else {
            fill_prefix(nodes, next as usize, bits, word, width, start);
        }
    }
}
fn add_node(nodes: &mut Vec<[u32; 2]>, limit: usize, budget: &mut Budget) -> Result<u32, Error> {
    if nodes.len() >= limit || nodes.len() >= LEAF as usize {
        return Err(Error::LimitExceeded("Huffman nodes"));
    }
    budget.charge(8)?;
    reserve(nodes, 1)?;
    let index = nodes.len() as u32;
    nodes.push([MISSING; 2]);
    Ok(index)
}

// A partition-local view of an accelerated, complete Huffman table and its
// already materialized VQ vectors. Construction keeps singleton, empty and
// index-only books on the existing path.
pub(crate) struct PrefixVectorDecoder<'a, const DIM: usize> {
    huffman: &'a Huffman,
    prefix: &'a [u32],
    vectors: &'a [[f32; DIM]],
    width: u32,
    mask: u16,
}
impl<const DIM: usize> PrefixVectorDecoder<'_, DIM> {
    // Keep cache/available local across all root-leaf hits already buffered.
    // Each vector is committed immediately, and the reader is flushed before
    // a refill, continuation, exhausted-reader check or other fallible decode.
    pub(crate) fn add_vectors(
        &self,
        bits: &mut BitReader<'_>,
        mut dest: &mut [[f32; DIM]],
    ) -> Result<(), Error> {
        while !dest.is_empty() {
            let decoded = bits
                .with_cached_word(|mut cache, mut available| {
                    let mut decoded = 0;
                    for samples in dest.iter_mut() {
                        if available < self.width {
                            break;
                        }
                        // build() rejects incomplete playback trees; fill_prefix()
                        // writes every root slot as a leaf or continuation, never MISSING.
                        let entry = self.prefix[(cache as u16 & self.mask) as usize];
                        let consumed = entry & 15;
                        if consumed == 0 {
                            break;
                        }
                        let vector = &self.vectors[(entry >> 4) as usize];
                        cache >>= consumed;
                        available -= consumed;
                        for i in 0..DIM {
                            samples[i] += vector[i];
                        }
                        decoded += 1;
                    }
                    (cache, available, decoded)
                })
                .unwrap_or(0);
            dest = &mut dest[decoded..];
            let Some((samples, remaining)) = dest.split_first_mut() else {
                break;
            };
            // No bits of a continuation were consumed by the cached loop.
            // A short remaining cache may still contain a complete short code.
            let vector = &self.vectors[self.huffman.decode(bits)? as usize];
            for i in 0..DIM {
                samples[i] += vector[i];
            }
            dest = remaining;
        }
        Ok(())
    }
}

pub struct Codebook {
    dimensions: u16,
    lengths: Vec<u8>,
    huffman: Huffman,
    lookup_type: u8,
    bounded_vectors: bool,
    vectors: Vec<f32>,
}
impl Codebook {
    pub fn storage_bytes(&self) -> usize {
        self.lengths.capacity() + self.vectors.capacity() * 4 + self.huffman.storage_bytes()
    }
    pub fn dimensions(&self) -> usize {
        self.dimensions as usize
    }
    pub fn entries(&self) -> usize {
        self.lengths.len()
    }
    pub fn lengths(&self) -> &[u8] {
        &self.lengths
    }
    pub fn lookup_type(&self) -> u8 {
        self.lookup_type
    }
    pub(crate) fn has_bounded_vectors(&self) -> bool {
        self.bounded_vectors
    }
    pub fn huffman(&self) -> &Huffman {
        &self.huffman
    }
    pub fn is_empty(&self) -> bool {
        self.huffman.is_empty()
    }
    pub fn read(bits: &mut BitReader<'_>, limits: &Limits) -> Result<Self, Error> {
        Self::read_with_options(
            bits,
            ParseOptions {
                limits: *limits,
                ..ParseOptions::default()
            },
        )
    }
    pub fn read_with_options(
        bits: &mut BitReader<'_>,
        options: ParseOptions,
    ) -> Result<Self, Error> {
        let limits = &options.limits;
        let mut budget = Budget::new(limits);
        let mut book = Self::read_with_budget(
            bits,
            limits,
            &mut budget,
            options.allow_empty_codebooks,
            options.codebook_behavior,
            true,
        )?;
        book.accelerate(&mut budget)?;
        Ok(book)
    }
    pub(crate) fn accelerate(&mut self, budget: &mut Budget) -> Result<(), Error> {
        self.huffman.accelerate(&self.lengths, budget)
    }
    pub(crate) fn read_with_budget(
        bits: &mut BitReader<'_>,
        limits: &Limits,
        budget: &mut Budget,
        allow_empty: bool,
        behavior: CodebookBehavior,
        playback_tables: bool,
    ) -> Result<Self, Error> {
        if bits.read(24)? != 0x564342 {
            return Err(Error::Invalid("codebook sync"));
        }
        let dimensions = bits.read(16)? as u16;
        let entries = bits.read(24)? as usize;
        if ilog(dimensions as u32) + ilog(entries as u32) > limits.max_codebook_extent_bits as u32 {
            return Err(Error::LimitExceeded("codebook extent"));
        }
        if entries == 0 && !allow_empty {
            return Err(Error::Invalid("zero codebook entries"));
        }
        if entries > limits.max_codebook_entries {
            return Err(Error::LimitExceeded("codebook entries"));
        }
        if behavior == CodebookBehavior::Libvorbis {
            reference_length_guard(bits, entries)?;
        }
        budget.charge(entries)?;
        let mut lengths = Vec::new();
        reserve(&mut lengths, entries)?;
        lengths.resize(entries, 0);
        if bits.flag()? {
            let mut length = bits.read(5)? + 1;
            let mut position = 0;
            while position < entries {
                if length > 32 {
                    return Err(Error::Invalid("ordered codeword length exceeds 32"));
                }
                let count = bits.read(ilog((entries - position) as u32))? as usize;
                if count > entries - position {
                    return Err(Error::Invalid("ordered codeword run"));
                }
                lengths[position..position + count].fill(length as u8);
                position += count;
                length += 1;
            }
        } else {
            let sparse = bits.flag()?;
            for length in &mut lengths {
                if !sparse || bits.flag()? {
                    *length = (bits.read(5)? + 1) as u8;
                }
            }
        }
        let huffman = if playback_tables {
            Huffman::build(&lengths, limits.max_huffman_nodes, budget, allow_empty)?
        } else {
            Huffman::for_index(&lengths, limits.max_huffman_nodes, budget, allow_empty)?
        };
        let lookup_type = bits.read(4)? as u8;
        let mut bounded_vectors = true;
        let mut vectors = Vec::new();
        if lookup_type != 0 {
            if lookup_type > 2 {
                return Err(Error::Invalid("codebook lookup type"));
            }
            if dimensions == 0 && lookup_type == 1 && !huffman.is_empty() {
                return Err(Error::Invalid("zero-dimensional lookup-one codebook"));
            }
            let minimum = float32_unpack_with_behavior(bits.read(32)?, behavior);
            let delta = float32_unpack_with_behavior(bits.read(32)?, behavior);
            let value_bits = bits.read(4)? + 1;
            let sequence = bits.flag()?;
            // Bound each component by 2^40. For sequences, allow twice the
            // largest possible unrounded sum of at most u16::MAX steps.
            // Rounding a running f32 sum of that size adds less than one
            // extra step per addition. The unit margin also covers subnormals.
            let step = 1.0 + minimum.abs() + delta.abs() * f64::from((1u32 << value_bits) - 1);
            let growth = if sequence { 131_072.0 } else { 1.0 };
            bounded_vectors = step * growth <= (1u64 << 39) as f64;
            let value_count = entries
                .checked_mul(dimensions as usize)
                .ok_or(Error::LimitExceeded("codebook values"))?;
            if value_count > limits.max_codebook_values {
                return Err(Error::LimitExceeded("codebook values"));
            }
            let lookup_count = if lookup_type == 1 {
                lookup1_values(entries as u32, dimensions as u32) as usize
            } else {
                value_count
            };
            if behavior == CodebookBehavior::Libvorbis
                && (lookup_count as u64 * value_bits as u64).div_ceil(8)
                    > (bits.remaining() / 8) as u64
            {
                return Err(Error::EndOfPacket);
            }
            // Check packet availability before allocating large lookup tables.
            if lookup_count > bits.remaining() / value_bits as usize {
                return Err(Error::EndOfPacket);
            }
            if huffman.is_empty() {
                // Packed lookup values are still present, but no vector can
                // be returned. The reference skips decoded-vector creation.
                bits.skip(lookup_count * value_bits as usize)?;
            } else {
                budget.charge(
                    lookup_count
                        .checked_mul(2)
                        .ok_or(Error::LimitExceeded("setup memory"))?,
                )?;
                let mut multiplicands = Vec::new();
                if playback_tables {
                    reserve(&mut multiplicands, lookup_count)?;
                    for _ in 0..lookup_count {
                        multiplicands.push(bits.read(value_bits)? as u16);
                    }
                } else {
                    bits.skip(lookup_count * value_bits as usize)?;
                }
                budget.charge(
                    value_count
                        .checked_mul(4)
                        .ok_or(Error::LimitExceeded("setup memory"))?,
                )?;
                reserve(&mut vectors, value_count)?;
                // The index validates the same bound but only consumes the
                // packed values. Synthesis prepares the vectors when it opens.
                if playback_tables {
                    for entry in 0..entries {
                        let mut last = 0.0;
                        let mut quotient = entry;
                        for dimension in 0..dimensions as usize {
                            let offset = if lookup_type == 1 {
                                let offset = quotient % lookup_count;
                                quotient /= lookup_count;
                                offset
                            } else {
                                entry * dimensions as usize + dimension
                            };
                            let value = multiplicands[offset] as f64 * delta + minimum + last;
                            vectors.push(value as f32);
                            if sequence {
                                last = (value as f32) as f64;
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            dimensions,
            lengths,
            huffman,
            lookup_type,
            bounded_vectors,
            vectors,
        })
    }
    #[inline]
    pub fn decode_scalar(&self, bits: &mut BitReader<'_>) -> Result<u32, Error> {
        self.huffman.decode(bits)
    }
    pub fn vector(&self, entry: u32) -> Result<&[f32], Error> {
        if self.lookup_type == 0 {
            return Err(Error::Invalid("VQ decode requires a lookup"));
        }
        if entry as usize >= self.entries() || self.lengths[entry as usize] == 0 {
            return Err(Error::Invalid("unused codebook entry"));
        }
        let start = entry as usize * self.dimensions();
        Ok(&self.vectors[start..start + self.dimensions()])
    }
    pub(crate) fn vector_table<const DIM: usize>(&self) -> Result<&[[f32; DIM]], Error> {
        debug_assert_eq!(DIM, self.dimensions());
        if self.lookup_type == 0 {
            return Err(Error::Invalid("VQ decode requires a lookup"));
        }
        Ok(self.vectors.as_chunks::<DIM>().0)
    }
    // vectors must be this book's own initialized vector_table() result. That
    // validates lookup type before reading bits and excludes index-only books,
    // whose Huffman storage is reserved without linking a playback tree.
    pub(crate) fn prefix_vector_decoder<'a, const DIM: usize>(
        &'a self,
        vectors: &'a [[f32; DIM]],
    ) -> Option<PrefixVectorDecoder<'a, DIM>> {
        let width = u32::from(self.huffman.prefix_bits);
        if width == 0 || self.dimensions() != DIM || vectors.len() != self.entries() {
            return None;
        }
        debug_assert_eq!(vectors.as_ptr().cast::<f32>(), self.vectors.as_ptr());
        debug_assert_eq!(self.vectors.len(), self.entries() * DIM);
        let start = self.huffman.prefix_start as usize;
        let prefix = &self.huffman.nodes.as_flattened()[start..start + (1usize << width)];
        Some(PrefixVectorDecoder {
            huffman: &self.huffman,
            prefix,
            vectors,
            width,
            mask: self.huffman.prefix_mask,
        })
    }
    #[inline(always)]
    pub fn decode_vector(&self, bits: &mut BitReader<'_>) -> Result<&[f32], Error> {
        if self.lookup_type == 0 {
            return Err(Error::Invalid("VQ decode requires a lookup"));
        }
        // The Huffman decoder only returns entries that have a codeword.
        let entry = self.huffman.decode(bits)? as usize;
        let dimensions = self.dimensions();
        let start = entry * dimensions;
        Ok(&self.vectors[start..start + dimensions])
    }
}

// Match the reference's byte-rounded preallocation guard, retaining the
// consumed prefix on rejection. Successful probes leave the real reader at
// the original position so the common grammar remains shared by both policies.
fn reference_length_guard(bits: &mut BitReader<'_>, entries: usize) -> Result<(), Error> {
    let mut probe = bits.clone();
    let result = (|| {
        if !probe.flag()? {
            let sparse = probe.flag()?;
            let required = (entries * if sparse { 1 } else { 5 }).div_ceil(8);
            if required > probe.remaining() / 8 {
                return Err(Error::EndOfPacket);
            }
        }
        Ok(())
    })();
    if result.is_err() {
        *bits = probe;
    }
    result
}

/// Vorbis's custom float representation (not IEEE binary32).
pub fn float32_unpack(value: u32) -> f64 {
    float32_unpack_with_behavior(value, CodebookBehavior::Vorbis)
}
/// Unpack with the published range or explicit libvorbis exponent clamp.
pub fn float32_unpack_with_behavior(value: u32, behavior: CodebookBehavior) -> f64 {
    let mantissa = (value & 0x1fffff) as f64;
    let signed = if value & 0x80000000 != 0 {
        -mantissa
    } else {
        mantissa
    };
    let exponent = ((value >> 21) & 0x3ff) as i32 - 788;
    let exponent = if behavior == CodebookBehavior::Libvorbis {
        exponent.clamp(-63, 63)
    } else {
        exponent
    };
    signed * 2.0f64.powi(exponent)
}
/// Exact integer root, avoiding floating-point rounding around perfect powers.
pub fn lookup1_values(entries: u32, dimensions: u32) -> u32 {
    if entries == 0 || dimensions == 0 {
        return 0;
    }
    if dimensions == 1 {
        return entries;
    }
    // entries <= 2^24-1 in a packed book; this also handles all public u32 input.
    let mut low = 1;
    let mut high = entries;
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if power_at_most(mid, dimensions, entries) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}
pub(crate) fn power_at_most(base: u32, exponent: u32, limit: u32) -> bool {
    if exponent == 0 || base == 1 {
        return limit >= 1;
    }
    let mut product = 1u64;
    for _ in 0..exponent {
        product *= base as u64;
        if product > limit as u64 {
            return false;
        }
    }
    true
}

#[cfg(test)]
pub(crate) fn empty_test_book(dimensions: u16, lookup: u8) -> Codebook {
    use crate::bitpack::BitWriter;
    let mut bits = BitWriter::new();
    for (value, width) in [
        (0x564342, 24),
        (dimensions as u32, 16),
        (0, 24),
        (0, 1),
        (1, 1),
        (lookup as u32, 4),
    ] {
        bits.write(value, width).unwrap();
    }
    if lookup != 0 {
        for (value, width) in [(0, 32), (0, 32), (0, 4), (0, 1)] {
            bits.write(value, width).unwrap();
        }
    }
    Codebook::read_with_options(
        &mut BitReader::new(&bits.finish().unwrap()),
        ParseOptions {
            allow_empty_codebooks: true,
            ..ParseOptions::default()
        },
    )
    .unwrap()
}

#[cfg(test)]
mod prefix_tests {
    use super::*;

    #[test]
    fn lookup_bounds_account_for_sequence_growth_and_large_values() {
        use crate::bitpack::BitWriter;
        for (exponent, sequence, bounded) in [
            (38, false, true),
            (39, false, false),
            (21, true, true),
            (22, true, false),
            (200, false, false),
        ] {
            let delta = 0x8000_0000 | ((exponent + 788) as u32) << 21 | 1;
            let mut packet = BitWriter::new();
            for (value, width) in [
                (0x564342, 24),
                (4, 16), // dimensions
                (1, 24), // entries
                (0, 1),  // unordered
                (0, 1),  // dense
                (0, 5),  // one-bit singleton
                (2, 4),  // lookup type
                (0, 32), // minimum
                (delta, 32),
                (0, 4), // one bit per multiplicand
                (u32::from(sequence), 1),
                (0b1111, 4),
            ] {
                packet.write(value, width).unwrap();
            }
            let bytes = packet.finish().unwrap();
            let book = Codebook::read(&mut BitReader::new(&bytes), &Limits::default()).unwrap();
            assert_eq!(book.has_bounded_vectors(), bounded, "{exponent}/{sequence}");
            if bounded {
                for &value in book.vector(0).unwrap() {
                    assert!(value.abs() <= (1u64 << 40) as f32);
                }
            }
        }
    }

    #[test]
    fn cardinality_bound_matches_checked_integer_powers_including_zero_entries() {
        for base in [0u32, 1, 2, 3, 64, u32::MAX] {
            for exponent in [0, 1, 2, 3, 16, 65_535] {
                for limit in [0, 1, 2, 64, u32::MAX] {
                    assert_eq!(
                        power_at_most(base, exponent, limit),
                        base.checked_pow(exponent).is_some_and(|n| n <= limit),
                        "{base}^{exponent} <= {limit}"
                    );
                }
            }
        }
    }
    #[test]
    fn lookup_matches_tree_at_every_prefix_alignment_and_packet_tail() {
        let mut deep: Vec<_> = (1..=32).collect();
        deep.push(32);
        for lengths in [vec![2, 4, 4, 4, 4, 2, 3, 3], vec![8; 256], deep] {
            let fast = Huffman::from_lengths(&lengths, 4096).unwrap();
            let slow = Huffman::build(
                &lengths,
                4096,
                &mut Budget {
                    remaining: usize::MAX,
                },
                false,
            )
            .unwrap();
            assert!(fast.prefix_bits != 0);
            assert_eq!(fast.node_count(), slow.node_count());
            for first in 0..=255u8 {
                for tail in [&[][..], &[0][..], &[255][..], &[255, 255, 255][..]] {
                    let mut input = vec![first];
                    input.extend_from_slice(tail);
                    for offset in 0..8 {
                        let mut a = BitReader::new(&input);
                        let mut b = a.clone();
                        a.read(offset).unwrap();
                        b.read(offset).unwrap();
                        for _ in 0..16 {
                            let actual = fast.decode(&mut a);
                            let expected = slow.decode(&mut b);
                            assert_eq!(actual, expected);
                            assert_eq!(
                                (a.position(), a.remaining(), a.is_exhausted()),
                                (b.position(), b.remaining(), b.is_exhausted())
                            );
                            if actual.is_err() {
                                assert_eq!(a.read(0), b.read(0));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn prefix_memory_is_optional_and_logical_node_limits_are_unchanged() {
        let lengths = [3; 8];
        let mut budget = Budget { remaining: 7 * 8 };
        let mut tree = Huffman::build(&lengths, 7, &mut budget, false).unwrap();
        assert_eq!(budget.remaining, 0);
        tree.accelerate(&lengths, &mut budget).unwrap();
        assert_eq!(tree.prefix_bits, 0);
        assert_eq!(tree.node_count(), 7);
        let fast = Huffman::from_lengths(&lengths, 7).unwrap();
        assert_eq!(fast.node_count(), 7);
        assert!(fast.prefix_bits > 0);
        assert!(matches!(
            Huffman::from_lengths(&lengths, 6),
            Err(Error::LimitExceeded("Huffman nodes"))
        ));
        for (tree, input) in [(&tree, [0xff]), (&fast, [0xff])] {
            assert_eq!(tree.decode(&mut BitReader::new(&input)), Ok(7));
        }
    }
}

#[cfg(test)]
mod prefix_vector_tests {
    use super::*;
    use crate::bitpack::BitWriter;

    fn book(lengths: Vec<u8>) -> Codebook {
        let huffman = Huffman::from_lengths(&lengths, 4096).unwrap();
        let vectors = (0..lengths.len())
            .flat_map(|entry| [entry as f32 + 0.125, -(entry as f32) - 0.375])
            .collect();
        Codebook {
            dimensions: 2,
            lengths,
            huffman,
            lookup_type: 2,
            bounded_vectors: true,
            vectors,
        }
    }

    fn state(bits: &BitReader<'_>) -> (usize, usize, bool) {
        (bits.position(), bits.remaining(), bits.is_exhausted())
    }

    #[test]
    fn accelerated_vector_view_matches_generic_and_tree_through_tails() {
        let mut deep: Vec<u8> = (1..=32).collect();
        deep.push(32);
        let payloads = [
            [0; 8],
            [255; 8],
            [0xfe, 0xff, 0xff, 0xff, 0x55, 0x83, 0x91, 0x42],
        ];
        let mut saw_continuation = false;
        let mut saw_short_tail = false;
        let mut saw_success_then_eof = false;
        for lengths in [
            vec![2, 4, 4, 4, 4, 2, 3, 3],
            vec![0, 2, 4, 0, 4, 4, 4, 2, 3, 0, 3],
            deep,
        ] {
            let book = book(lengths);
            let view = book
                .prefix_vector_decoder(book.vector_table::<2>().unwrap())
                .expect("fixture must use the accelerated DIM2 view");
            let tree = Huffman::build(
                &book.lengths,
                4096,
                &mut Budget {
                    remaining: usize::MAX,
                },
                false,
            )
            .unwrap();
            for payload in payloads {
                for length in 0..=payload.len() {
                    for offset in 0..8 {
                        let mut actual = BitReader::new(&payload[..length]);
                        let mut generic = actual.clone();
                        let mut reference = actual.clone();
                        assert_eq!(actual.read(offset), generic.read(offset));
                        assert_eq!(state(&actual), state(&generic));
                        let _ = reference.read(offset);
                        let mut successes = 0;
                        for _ in 0..=64 {
                            if !actual.is_exhausted() {
                                saw_short_tail |= actual.remaining() < view.width as usize;
                                let mut probe = actual.clone();
                                if let Some(word) = probe.peek_prefix(view.width, view.mask) {
                                    saw_continuation |= view.prefix[word as usize] & 15 == 0;
                                }
                            }
                            let mut decoded = [[0.0; 2]; 1];
                            let got = view
                                .add_vectors(&mut actual, &mut decoded)
                                .map(|()| decoded[0].map(f32::to_bits));
                            let expected = book
                                .decode_vector(&mut generic)
                                .map(|v| [v[0].to_bits(), v[1].to_bits()]);
                            let tree_expected = tree.decode(&mut reference).map(|entry| {
                                let i = entry as usize * 2;
                                [book.vectors[i].to_bits(), book.vectors[i + 1].to_bits()]
                            });
                            assert_eq!(got, expected, "length={length}, offset={offset}");
                            assert_eq!(got, tree_expected);
                            assert_eq!(state(&actual), state(&generic));
                            assert_eq!(state(&actual), state(&reference));
                            if got.is_err() {
                                assert_eq!(decoded, [[0.0; 2]; 1]);
                                saw_success_then_eof |= successes != 0;
                                assert_eq!(actual.read(0), generic.read(0));
                                assert_eq!(actual.read(0), reference.read(0));
                                break;
                            }
                            successes += 1;
                        }
                    }
                }
            }
        }
        assert!(saw_continuation && saw_short_tail && saw_success_then_eof);
    }

    #[test]
    fn cached_vector_batches_preserve_late_long_code_truncation() {
        let mut lengths: Vec<u8> = (1..=32).collect();
        lengths.push(32);
        let book = book(lengths);
        let view = book
            .prefix_vector_decoder(book.vector_table::<2>().unwrap())
            .unwrap();
        let tree = Huffman::build(
            &book.lengths,
            4096,
            &mut Budget {
                remaining: usize::MAX,
            },
            false,
        )
        .unwrap();
        assert!(view.prefix.iter().any(|entry| entry & 15 == 0));
        for short_count in [65usize, 129] {
            for offset in 0..8 {
                let mut packed = BitWriter::new();
                packed.write(0, offset).unwrap();
                // This complete skewed tree assigns 0 to the first entry and
                // 32 one bits to the last. The short prefix spans reservoirs.
                for _ in 0..short_count {
                    packed.write(0, 1).unwrap();
                }
                packed.write(u32::MAX, 32).unwrap();
                packed.write(0b10101, 5).unwrap();
                let packet = packed.finish().unwrap();
                let truncated = (offset as usize + short_count + 31) / 8;
                for bytes in [&packet[..truncated], packet.as_slice()] {
                    let mut actual_bits = BitReader::new(bytes);
                    let mut generic_bits = actual_bits.clone();
                    let mut tree_bits = actual_bits.clone();
                    assert_eq!(actual_bits.read(offset), Ok(0));
                    assert_eq!(generic_bits.read(offset), Ok(0));
                    assert_eq!(tree_bits.read(offset), Ok(0));
                    let initial = [0.25, -0.5];
                    let mut actual = vec![initial; short_count + 1];
                    let mut generic = actual.clone();
                    let mut reference = actual.clone();
                    let result = view.add_vectors(&mut actual_bits, &mut actual);
                    let generic_result = (|| {
                        for samples in &mut generic {
                            let vector = book.decode_vector(&mut generic_bits)?;
                            for i in 0..2 {
                                samples[i] += vector[i];
                            }
                        }
                        Ok::<(), Error>(())
                    })();
                    let tree_result = (|| {
                        for samples in &mut reference {
                            let entry = tree.decode(&mut tree_bits)? as usize;
                            for i in 0..2 {
                                samples[i] += book.vectors[entry * 2 + i];
                            }
                        }
                        Ok::<(), Error>(())
                    })();
                    assert_eq!(result, generic_result);
                    assert_eq!(result, tree_result);
                    assert_eq!(state(&actual_bits), state(&generic_bits));
                    assert_eq!(state(&actual_bits), state(&tree_bits));
                    for ((a, b), c) in actual.iter().zip(&generic).zip(&reference) {
                        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
                        assert_eq!(a.map(f32::to_bits), c.map(f32::to_bits));
                    }
                    assert_ne!(actual[short_count - 1], initial);
                    if bytes.len() == truncated {
                        assert_eq!(result, Err(Error::EndOfPacket));
                        assert_eq!(actual[short_count], initial);
                        assert_eq!(actual_bits.position(), bytes.len() * 8);
                        assert!(actual_bits.is_exhausted());
                    } else {
                        assert_eq!(result, Ok(()));
                        assert_eq!(actual_bits.read(5), Ok(0b10101));
                        assert_eq!(generic_bits.read(5), Ok(0b10101));
                        assert_eq!(tree_bits.read(5), Ok(0b10101));
                        assert_eq!(state(&actual_bits), state(&generic_bits));
                        assert_eq!(state(&actual_bits), state(&tree_bits));
                    }
                }
            }
        }
    }

    #[test]
    fn vector_view_declines_singleton_empty_and_index_only_books() {
        let singleton = book(vec![1]);
        assert!(
            singleton
                .prefix_vector_decoder(singleton.vector_table::<2>().unwrap())
                .is_none()
        );
        let empty = empty_test_book(2, 2);
        assert!(
            empty
                .prefix_vector_decoder(empty.vector_table::<2>().unwrap())
                .is_none()
        );
        let mut index = book(vec![3; 8]);
        index.huffman = Huffman::for_index(
            &index.lengths,
            4096,
            &mut Budget {
                remaining: usize::MAX,
            },
            false,
        )
        .unwrap();
        index.vectors.clear();
        assert!(
            index
                .prefix_vector_decoder(index.vector_table::<2>().unwrap())
                .is_none()
        );
        let playback = book(vec![3; 8]);
        assert!(playback.prefix_vector_decoder::<2>(&[]).is_none());
    }
}
