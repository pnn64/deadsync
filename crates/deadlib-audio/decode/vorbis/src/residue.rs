use crate::{
    Error, Residue, Residue2Layout, ResidueBehavior, bitpack::BitReader, codebook::Codebook,
    reserve,
};

#[cfg(test)]
#[path = "residue_reference.rs"]
mod reference_tests;

// Classbook symbols fit in 24 bits and residues have at most 64 classes.
// Rounding the reciprocal up adds less than 1/256 to the quotient, which
// cannot reach the next integer (at least 1/64 away).
const CLASS_RECIPROCALS: [u64; 65] = {
    let mut reciprocals = [0; 65];
    let mut classes = 1;
    while classes < reciprocals.len() {
        reciprocals[classes] = (1u64 << 32).div_ceil(classes as u64);
        classes += 1;
    }
    reciprocals
};

/// Most partitions that `decode_flat` handles with its stack scratch. This
/// covers stereo blocks of 4096 samples with the usual 16-sample partitions.
const FLAT_PARTITIONS: usize = 256;

pub(crate) struct Output<'a> {
    pub behavior: ResidueBehavior,
    pub layout: Residue2Layout,
    pub spectrum: &'a mut [f32],
    pub stride: usize,
    pub bins: usize,
    pub bundle: &'a [usize],
    pub nonzero: &'a [bool],
    pub classes: &'a mut [u8],
}

/// Most classwords and partitions per word in the table of a `Plan`.
const MAX_WORDS: usize = 1024;
const MAX_WORD_PARTITIONS: usize = 8;

/// What a residue configuration needs for every packet, prepared once.
pub(crate) struct Plan {
    /// libvorbis runs only through the highest active cascade bit. In
    /// particular an all-zero cascade consumes no phrasebook words, which
    /// matters when a later submap reads from this same packet bit reader.
    stages: usize,
    /// The partitions of every valid classword: the class of each, and the
    /// passes for which it has a book, one bit per pass. Empty when the table
    /// would be too long.
    words: Vec<[u8; 2]>,
}

impl Plan {
    pub(crate) fn new(config: &Residue, books: &[Codebook]) -> Result<Self, Error> {
        let stages = config
            .books
            .iter()
            .filter_map(|books| books.iter().rposition(Option::is_some))
            .max()
            .map_or(0, |last| last + 1);
        let mut words = Vec::new();
        let classes = config.books.len();
        let classbook = &books[config.classbook as usize];
        let dimensions = classbook.dimensions();
        let count = classes.saturating_pow(dimensions as u32);
        if (1..=MAX_WORD_PARTITIONS).contains(&dimensions) && count <= MAX_WORDS {
            let mut class_passes = [0u8; 64];
            for (passes, stages) in class_passes.iter_mut().zip(&config.books) {
                for (pass, book) in stages.iter().enumerate() {
                    // Decoding with an empty book is a no-op, so leave it out.
                    let used = book.is_some_and(|book| !books[book as usize].is_empty());
                    *passes |= u8::from(used) << pass;
                }
            }
            let mut word = [[0, class_passes[0]]; MAX_WORD_PARTITIONS];
            let word = &mut word[..dimensions];
            reserve(&mut words, count * dimensions)?;
            for _ in 0..count {
                words.extend_from_slice(word);
                // Count up. The first partition has the most significant digit.
                for digit in word.iter_mut().rev() {
                    let next = usize::from(digit[0]) + 1;
                    let class = if next < classes { next } else { 0 };
                    *digit = [class as u8, class_passes[class]];
                    if class != 0 {
                        break;
                    }
                }
            }
        }
        Ok(Self { stages, words })
    }

    /// Make every block take the generic path.
    #[cfg(test)]
    pub(crate) fn forget_words(&mut self) {
        self.words = Vec::new();
    }

    /// EndOfPacket leaves completed residue work intact. Type zero commits only
    /// complete partitions, matching libvorbis's decodevs_add behavior. The packet
    /// decoder treats truncation as nominal and proceeds to coupling/floor synthesis.
    pub(crate) fn decode(
        &self,
        config: &Residue,
        books: &[Codebook],
        bits: &mut BitReader<'_>,
        output: &mut Output<'_>,
    ) -> Result<(), Error> {
        decode_layout::<false>(self, config, books, bits, output)
    }

    /// Accumulate type-two residue for two channels into interleaved scratch.
    pub(crate) fn decode_stereo(
        &self,
        config: &Residue,
        books: &[Codebook],
        bits: &mut BitReader<'_>,
        output: &mut Output<'_>,
    ) -> Result<(), Error> {
        debug_assert_eq!(config.kind, 2);
        debug_assert_eq!(output.bundle, [0, 1]);
        debug_assert_eq!(output.spectrum.len(), output.bins * 2);
        decode_layout::<true>(self, config, books, bits, output)
    }
}

#[cfg(test)]
pub(crate) fn decode(
    config: &Residue,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut Output<'_>,
) -> Result<(), Error> {
    Plan::new(config, books)?.decode(config, books, bits, output)
}

#[cfg(test)]
fn decode_stereo(
    config: &Residue,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut Output<'_>,
) -> Result<(), Error> {
    Plan::new(config, books)?.decode_stereo(config, books, bits, output)
}

fn decode_layout<const STEREO: bool>(
    plan: &Plan,
    config: &Residue,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut Output<'_>,
) -> Result<(), Error> {
    let exhausted = bits.is_exhausted();
    let behavior = output.behavior;
    let result = decode_inner::<STEREO>(plan, config, books, bits, output);
    finish_reader(bits, behavior, exhausted, result)
}
fn finish_reader(
    bits: &mut BitReader<'_>,
    behavior: ResidueBehavior,
    exhausted: bool,
    result: Result<(), Error>,
) -> Result<(), Error> {
    if behavior == ResidueBehavior::Libvorbis
        && !exhausted
        && matches!(result, Err(Error::EndOfPacket))
    {
        bits.clear_exhausted();
    }
    result
}
fn decode_inner<const STEREO: bool>(
    plan: &Plan,
    config: &Residue,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut Output<'_>,
) -> Result<(), Error> {
    let channels = output.bundle.len();
    if channels == 0 || !output.bundle.iter().any(|&ch| output.nonzero[ch]) {
        return Ok(());
    }
    let interleaved = STEREO || config.kind == 2;
    let actual = output.bins * if interleaved { channels } else { 1 };
    let begin = (config.begin as usize).min(actual);
    let end = (config.end as usize).min(actual);
    let partition_size = config.partition_size as usize;
    let partitions = end.saturating_sub(begin) / partition_size;
    if partitions == 0 {
        return Ok(());
    }
    let classbook = &books[config.classbook as usize];
    // A zero-used-entry scalar book fails without reading bits. Stop this
    // residue only, so later submaps can still consume their own data.
    if classbook.is_empty() {
        return Ok(());
    }
    let dimensions = classbook.dimensions();
    if (STEREO || (channels == 1 && config.kind != 0))
        && partitions <= FLAT_PARTITIONS
        && !plan.words.is_empty()
    {
        let spectrum = if STEREO {
            &mut *output.spectrum
        } else {
            &mut output.spectrum[output.bundle[0] * output.stride..][..output.bins]
        };
        let pairs = STEREO && output.layout == Residue2Layout::Libvorbis;
        let range = begin..begin + partitions * partition_size;
        return decode_flat(plan, config, books, bits, spectrum, range, pairs);
    }
    let vectors = if interleaved { 1 } else { channels };
    let classifications = config.books.len() as u32;
    let reciprocal = CLASS_RECIPROCALS[classifications as usize];
    for pass in 0..plan.stages {
        let mut partition = 0;
        while partition < partitions {
            if pass == 0 {
                for ch in 0..vectors {
                    if !interleaved && !output.nonzero[output.bundle[ch]] {
                        continue;
                    }
                    let mut value = classbook.decode_scalar(bits)?;
                    debug_assert!(value < (1 << 24));
                    for i in (0..dimensions).rev() {
                        let quotient = ((u64::from(value) * reciprocal) >> 32) as u32;
                        if i < partitions - partition {
                            output.classes[ch * partitions + partition + i] =
                                (value - quotient * classifications) as u8;
                        }
                        value = quotient;
                    }
                    if value != 0 {
                        // Historical encoders can declare a phrasebook larger
                        // than the classification cardinality. Like libvorbis,
                        // stop this residue at a surplus word, keeping completed
                        // additions and leaving following submap bits available.
                        return Ok(());
                    }
                }
            }
            for _ in 0..dimensions {
                if partition == partitions {
                    break;
                }
                for ch in 0..vectors {
                    if !interleaved && !output.nonzero[output.bundle[ch]] {
                        continue;
                    }
                    let class = output.classes[ch * partitions + partition] as usize;
                    let Some(book) = config.books[class][pass] else {
                        continue;
                    };
                    let book = &books[book as usize];
                    // All three reference vector-add routines are no-ops for
                    // empty books, including zero-dimensional empty VQ books.
                    if book.is_empty() {
                        continue;
                    }
                    let start = begin + partition * partition_size;
                    if STEREO {
                        let end = start + partition_size;
                        let range = if output.layout == Residue2Layout::Libvorbis {
                            (start & !1)..(end & !1)
                        } else {
                            start..end
                        };
                        let dest = &mut output.spectrum[range];
                        add_partition(dest, book, bits)?;
                    } else {
                        decode_partition(
                            config.kind,
                            bits,
                            book,
                            output,
                            ch,
                            start,
                            partition_size,
                        )?;
                    }
                }
                partition += 1;
            }
        }
    }
    Ok(())
}

/// Residue whose scalars are contiguous in stream order: one channel, or two
/// interleaved ones. `pairs` rounds partitions down to whole channel pairs.
fn decode_flat(
    plan: &Plan,
    config: &Residue,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    spectrum: &mut [f32],
    range: core::ops::Range<usize>,
    pairs: bool,
) -> Result<(), Error> {
    let size = config.partition_size as usize;
    let partitions = range.len() / size;
    let classbook = &books[config.classbook as usize];
    let dimensions = classbook.dimensions();
    if plan.stages == 0 {
        return Ok(());
    }
    let mut add = |bits: &mut BitReader<'_>, partition: usize, class: u8, pass: usize| {
        let Some(book) = config.books[class as usize][pass] else {
            return Ok(());
        };
        let start = range.start + partition * size;
        let end = start + size;
        let dest = if pairs {
            (start & !1)..(end & !1)
        } else {
            start..end
        };
        add_partition(&mut spectrum[dest], &books[book as usize], bits)
    };
    let mut classes = [0u8; FLAT_PARTITIONS];
    let mut passes = [0u8; FLAT_PARTITIONS];
    let mut first = 0;
    while first < partitions {
        let start = classbook.decode_scalar(bits)? as usize * dimensions;
        let Some(word) = plan.words.get(start..start + dimensions) else {
            // A surplus word; see `decode_inner`.
            return Ok(());
        };
        let end = (first + dimensions).min(partitions);
        for (partition, &[class, class_passes]) in (first..end).zip(word) {
            classes[partition] = class;
            passes[partition] = class_passes;
            if class_passes & 1 != 0 {
                add(bits, partition, class, 0)?;
            }
        }
        first = end;
    }
    // Later passes usually refine few partitions. Find them eight at a time.
    let groups = &passes.as_chunks::<8>().0[..partitions.div_ceil(8)];
    for pass in 1..plan.stages {
        for (group, passes) in groups.iter().enumerate() {
            let mut active = (u64::from_le_bytes(*passes) >> pass) & 0x0101_0101_0101_0101;
            while active != 0 {
                let partition = group * 8 + active.trailing_zeros() as usize / 8;
                active &= active - 1;
                add(bits, partition, classes[partition], pass)?;
            }
        }
    }
    Ok(())
}

#[inline(always)]
fn add_partition(dest: &mut [f32], book: &Codebook, bits: &mut BitReader<'_>) -> Result<(), Error> {
    // All three reference vector-add routines are no-ops for empty books,
    // including zero-dimensional empty VQ books.
    if book.is_empty() {
        return Ok(());
    }
    match book.dimensions() {
        1 => add_vectors::<1>(dest, book, bits),
        2 => add_vectors::<2>(dest, book, bits),
        4 => add_vectors::<4>(dest, book, bits),
        8 => add_vectors::<8>(dest, book, bits),
        _ => {
            for dest in dest.chunks_mut(book.dimensions()) {
                let vector = book.decode_vector(bits)?;
                for (sample, &value) in dest.iter_mut().zip(vector) {
                    *sample += value;
                }
            }
            Ok(())
        }
    }
}

#[inline(never)]
fn add_vectors<const DIM: usize>(
    dest: &mut [f32],
    book: &Codebook,
    bits: &mut BitReader<'_>,
) -> Result<(), Error> {
    if dest.is_empty() {
        return Ok(());
    }
    let vectors = book.vector_table::<DIM>()?;
    let (full, tail) = dest.as_chunks_mut::<DIM>();
    if let Some(decoder) = book.prefix_vector_decoder(vectors) {
        decoder.add_vectors(bits, full)?;
    } else {
        for samples in full {
            let vector = &vectors[book.decode_scalar(bits)? as usize];
            for i in 0..DIM {
                samples[i] += vector[i];
            }
        }
    }
    if !tail.is_empty() {
        let vector = &vectors[book.decode_scalar(bits)? as usize];
        for (sample, &value) in tail.iter_mut().zip(vector) {
            *sample += value;
        }
    }
    Ok(())
}

fn decode_partition(
    kind: u8,
    bits: &mut BitReader<'_>,
    book: &Codebook,
    output: &mut Output<'_>,
    ch: usize,
    start: usize,
    size: usize,
) -> Result<(), Error> {
    let exhausted = bits.is_exhausted();
    let behavior = output.behavior;
    let result = decode_partition_inner(kind, bits, book, output, ch, start, size);
    finish_reader(bits, behavior, exhausted, result)
}
fn decode_partition_inner(
    kind: u8,
    bits: &mut BitReader<'_>,
    book: &Codebook,
    output: &mut Output<'_>,
    ch: usize,
    start: usize,
    size: usize,
) -> Result<(), Error> {
    if book.is_empty() {
        return Ok(());
    }
    let dimensions = book.dimensions();
    if kind == 0 {
        let step = size / dimensions;
        // The reference gathers all codewords before adding this partition.
        // Preflight a reader clone so an incomplete partition leaves earlier
        // passes/partitions intact without allocating packet scratch.
        let mut probe = bits.clone();
        for _ in 0..step {
            if let Err(error) = book.decode_vector(&mut probe) {
                *bits = probe;
                return Err(error);
            }
        }
        let plane = output.bundle[ch] * output.stride;
        for i in 0..step {
            let vector = book.decode_vector(bits)?;
            for (j, &value) in vector.iter().enumerate() {
                output.spectrum[plane + start + i + j * step] += value;
            }
        }
    } else if kind == 2 {
        // Traverse the flattened channel interleave in stream order. A vector
        // can begin/end between channels, so keep the cursor across vectors;
        // divide only once per partition rather than once per coefficient.
        let channels = output.bundle.len();
        let (start, size) = if output.layout == Residue2Layout::Libvorbis {
            let end = (start + size) / channels * channels;
            let start = start / channels * channels;
            (start, end - start)
        } else {
            (start, size)
        };
        let mut channel = start % channels;
        let mut bin = start / channels;
        for offset in (0..size).step_by(dimensions) {
            let vector = book.decode_vector(bits)?;
            // A rounded reference range may end inside the last VQ vector.
            // Its codeword is consumed, but components past the range are not.
            for &value in vector.iter().take(size - offset) {
                output.spectrum[output.bundle[channel] * output.stride + bin] += value;
                channel += 1;
                if channel == channels {
                    channel = 0;
                    bin += 1;
                }
            }
        }
    } else {
        let plane = output.bundle[ch] * output.stride;
        for i in (0..size).step_by(dimensions) {
            let vector = book.decode_vector(bits)?;
            for (j, &value) in vector.iter().take(size - i).enumerate() {
                output.spectrum[plane + start + i + j] += value;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, bitpack::BitWriter};
    #[test]
    fn empty_vector_stage_preserves_earlier_additions_later_stages_and_reader() {
        use crate::codebook::empty_test_book;
        for dimensions in [0, 1, 3, u16::MAX] {
            let books = [vector_book(), empty_test_book(dimensions, 2)];
            let mut packet = BitWriter::new();
            packet.write(0, 32).unwrap();
            packet.write(0, 9).unwrap();
            packet.write(21, 5).unwrap();
            let bytes = packet.finish().unwrap();
            for kind in 0..=2 {
                let config = Residue {
                    kind,
                    begin: 1,
                    end: 41,
                    partition_size: 20,
                    classbook: 0,
                    books: vec![[Some(0), Some(1), Some(0), None, None, None, None, None]],
                };
                let mut actual = [0.125; 3 * 68];
                let mut expected = actual;
                for i in 0..40 {
                    expected[2 * 68 + 1 + i] += 2.0
                        * if kind == 0 {
                            if i % 20 < 10 { 1.0 } else { 2.0 }
                        } else {
                            (i % 2 + 1) as f32
                        };
                }
                let mut bits = BitReader::new(&bytes);
                decode(
                    &config,
                    &books,
                    &mut bits,
                    &mut Output {
                        behavior: ResidueBehavior::Vorbis,
                        layout: Residue2Layout::Interleaved,
                        spectrum: &mut actual,
                        stride: 68,
                        bins: 64,
                        bundle: &[2],
                        nonzero: &[false, false, true],
                        classes: &mut [255; 2],
                    },
                )
                .unwrap();
                assert_eq!(actual, expected, "kind {kind}, dimensions {dimensions}");
                assert_eq!(bits.position(), 41);
                assert!(!bits.is_exhausted());
                assert_eq!(bits.read(5), Ok(21));
            }
        }
    }
    fn vector_book() -> Codebook {
        vector_book_dimensions(2)
    }

    #[test]
    fn stereo_scratch_matches_planar_residue_with_partial_vectors() {
        let books = [vector_book_dimensions(1), vector_book_dimensions(3)];
        let config = Residue {
            kind: 2,
            begin: 1,
            end: 26,
            partition_size: 5,
            classbook: 0,
            books: vec![[Some(1), Some(1), None, None, None, None, None, None]],
        };
        for layout in [Residue2Layout::Interleaved, Residue2Layout::Libvorbis] {
            for behavior in [ResidueBehavior::Vorbis, ResidueBehavior::Libvorbis] {
                for len in 0..=4 {
                    let packet = [0; 4];
                    let mut planar = [0.0; 32];
                    let mut stereo = [0.0; 32];
                    let mut bits = BitReader::new(&packet[..len]);
                    let mut reference_bits = bits.clone();
                    let mut output = Output {
                        behavior,
                        layout,
                        spectrum: &mut planar,
                        stride: 16,
                        bins: 16,
                        bundle: &[0, 1],
                        nonzero: &[true, true],
                        classes: &mut [0; 5],
                    };
                    let reference = decode(&config, &books, &mut reference_bits, &mut output);
                    output.spectrum = &mut stereo;
                    let actual = decode_stereo(&config, &books, &mut bits, &mut output);
                    assert_eq!(actual, reference);
                    assert_eq!(bits.position(), reference_bits.position());
                    assert_eq!(bits.is_exhausted(), reference_bits.is_exhausted());
                    for (i, &[left, right]) in stereo.as_chunks::<2>().0.iter().enumerate() {
                        assert_eq!([left, right], [planar[i], planar[16 + i]]);
                    }
                }
            }
        }
    }

    fn vector_book_dimensions(dimensions: usize) -> Codebook {
        let mut bits = BitWriter::new();
        for (value, width) in [
            (0x564342, 24),
            (dimensions as u32, 16),
            (1, 24),
            (0, 1),
            (0, 1),
            (0, 5),
            (2, 4),
            (0, 32),
            ((788 << 21) | 1, 32),
            (3, 4),
            (0, 1),
        ] {
            bits.write(value, width).unwrap();
        }
        for value in 1..=dimensions {
            bits.write(value as u32, 4).unwrap();
        }
        let bytes = bits.finish().unwrap();
        Codebook::read(&mut BitReader::new(&bytes), &Limits::default()).unwrap()
    }
    #[test]
    fn surplus_classwords_keep_completed_residue_and_following_bits() {
        let mut packed = BitWriter::new();
        for (value, width) in [(0x564342, 24), (1, 16), (8, 24), (0, 1), (0, 1)] {
            packed.write(value, width).unwrap();
        }
        for _ in 0..8 {
            packed.write(2, 5).unwrap();
        }
        packed.write(0, 4).unwrap();
        let packed = packed.finish().unwrap();
        let books = [
            Codebook::read(&mut BitReader::new(&packed), &Limits::default()).unwrap(),
            vector_book(),
        ];
        let mut packet = BitWriter::new();
        packet.write(0, 3).unwrap(); // Valid classword, then ten VQ entries.
        packet.write(0, 10).unwrap();
        packet.write(7, 3).unwrap(); // Surplus classword, not an EOF.
        packet.write(21, 5).unwrap();
        let packet = packet.finish().unwrap();
        for kind in 0..=2 {
            let config = Residue {
                kind,
                begin: 1,
                end: 41,
                partition_size: 20,
                classbook: 0,
                books: vec![[Some(1), None, None, None, None, None, None, None]],
            };
            let mut actual = [0.125; 3 * 68];
            let mut expected = actual;
            for i in 0..20 {
                expected[2 * 68 + 1 + i] += if kind == 0 {
                    if i < 10 { 1.0 } else { 2.0 }
                } else {
                    (i % 2 + 1) as f32
                };
            }
            let mut bits = BitReader::new(&packet);
            assert_eq!(
                decode(
                    &config,
                    &books,
                    &mut bits,
                    &mut Output {
                        behavior: ResidueBehavior::Vorbis,
                        layout: Residue2Layout::Interleaved,
                        spectrum: &mut actual,
                        stride: 68,
                        bins: 64,
                        bundle: &[2],
                        nonzero: &[false, false, true],
                        classes: &mut [255; 2],
                    }
                ),
                Ok(())
            );
            assert_eq!(actual, expected, "residue={kind}");
            assert_eq!(bits.position(), 16);
            assert!(!bits.is_exhausted());
            assert_eq!(bits.read(5), Ok(21));
        }
    }
    #[test]
    fn stageless_residue_leaves_packet_and_output_untouched() {
        let books = [vector_book()];
        for kind in 0..=2 {
            let config = Residue {
                kind,
                begin: 0,
                end: 32,
                partition_size: 8,
                classbook: 0,
                books: vec![[None; 8]],
            };
            for packet in [&[][..], &[0xff][..]] {
                let mut bits = BitReader::new(packet);
                let mut spectrum = [0.125; 64];
                let mut classes = [255; 8];
                assert_eq!(
                    decode(
                        &config,
                        &books,
                        &mut bits,
                        &mut Output {
                            behavior: ResidueBehavior::Vorbis,
                            layout: Residue2Layout::Interleaved,
                            spectrum: &mut spectrum,
                            stride: 32,
                            bins: 32,
                            bundle: &[0, 1],
                            nonzero: &[true, true],
                            classes: &mut classes,
                        }
                    ),
                    Ok(())
                );
                assert_eq!(bits.position(), 0);
                assert!(!bits.is_exhausted());
                assert_eq!(spectrum, [0.125; 64]);
                assert_eq!(classes, [255; 8]);
            }
        }
    }
    #[test]
    fn residue_zero_truncation_keeps_only_completed_partitions() {
        let books = [vector_book()];
        let config = Residue {
            kind: 0,
            begin: 1,
            end: 41,
            partition_size: 20,
            classbook: 0,
            books: vec![[Some(0), None, None, None, None, None, None, None]],
        };
        for bytes in [&[][..], &[0][..], &[0, 0][..], &[0, 0, 0][..]] {
            let mut actual = [0.125; 3 * 68];
            let mut expected = actual;
            // One classword bit precedes two ten-codeword partitions.
            let completed = (bytes.len() * 8).saturating_sub(1) / 10;
            for partition in 0..completed.min(2) {
                for i in 0..20 {
                    expected[2 * 68 + 1 + partition * 20 + i] += if i < 10 { 1.0 } else { 2.0 };
                }
            }
            let mut bits = BitReader::new(bytes);
            let result = decode(
                &config,
                &books,
                &mut bits,
                &mut Output {
                    behavior: ResidueBehavior::Vorbis,
                    layout: Residue2Layout::Interleaved,
                    spectrum: &mut actual,
                    stride: 68,
                    bins: 64,
                    bundle: &[2],
                    nonzero: &[false, false, true],
                    classes: &mut [0; 2],
                },
            );
            assert_eq!(
                result,
                if completed >= 2 {
                    Ok(())
                } else {
                    Err(Error::EndOfPacket)
                }
            );
            assert_eq!(bits.position(), (bytes.len() * 8).min(21));
            assert_eq!(actual, expected, "bytes={}", bytes.len());
        }
    }
    #[test]
    fn residue_two_scatter_covers_pairs_generic_interleaves_and_truncation() {
        for layout in [Residue2Layout::Interleaved, Residue2Layout::Libvorbis] {
            for dimensions in [1, 2, 3, 4, 8] {
                let book = vector_book_dimensions(dimensions);
                for channels in [1usize, 2, 3, 4, 5, 7, 8, 17, 255] {
                    let bundle: Vec<_> = (1..=channels).rev().collect();
                    for start in [0, 1, channels - 1] {
                        for size in [1usize, 7, 20, 23] {
                            let (first, count) = if layout == Residue2Layout::Libvorbis {
                                let first = start / channels * channels;
                                (first, (start + size) / channels * channels - first)
                            } else {
                                (start, size)
                            };
                            let vectors = count.div_ceil(dimensions);
                            let bins = (start + vectors * dimensions).div_ceil(channels) + 1;
                            let stride = bins + 3;
                            for bytes in [&[][..], &[0][..], &[0, 0][..]] {
                                let mut actual = vec![0.125; (channels + 2) * stride];
                                let mut expected = actual.clone();
                                let decoded_vectors = vectors.min(bytes.len() * 8);
                                let decoded = (decoded_vectors * dimensions).min(count);
                                for i in 0..decoded {
                                    let flat = first + i;
                                    expected[bundle[flat % channels] * stride + flat / channels] +=
                                        (i % dimensions + 1) as f32;
                                }
                                let mut bits = BitReader::new(bytes);
                                let result = decode_partition(
                                    2,
                                    &mut bits,
                                    &book,
                                    &mut Output {
                                        behavior: ResidueBehavior::Vorbis,
                                        layout,
                                        spectrum: &mut actual,
                                        stride,
                                        bins,
                                        bundle: &bundle,
                                        nonzero: &[],
                                        classes: &mut [],
                                    },
                                    0,
                                    start,
                                    size,
                                );
                                assert_eq!(
                                    result,
                                    if decoded_vectors == vectors {
                                        Ok(())
                                    } else {
                                        Err(Error::EndOfPacket)
                                    }
                                );
                                assert_eq!(bits.position(), decoded_vectors);
                                assert_eq!(
                                    actual,
                                    expected,
                                    "channels={channels}, start={start}, bytes={}",
                                    bytes.len()
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn residue_interleaves_clips_and_propagates_truncation() {
        let books = [vector_book()];
        let bundle = [2, 0];
        let nonzero = [false, false, true];
        for kind in 0..=2 {
            let config = Residue {
                kind,
                begin: 0,
                end: 8,
                partition_size: 4,
                classbook: 0,
                books: vec![[Some(0), None, None, None, None, None, None, None]],
            };
            let mut spectrum = [0.0; 12];
            let mut classes = [0; 12];
            decode(
                &config,
                &books,
                &mut BitReader::new(&[0]),
                &mut Output {
                    behavior: ResidueBehavior::Vorbis,
                    layout: Residue2Layout::Interleaved,
                    spectrum: &mut spectrum,
                    stride: 4,
                    bins: 4,
                    bundle: &bundle,
                    nonzero: &nonzero,
                    classes: &mut classes,
                },
            )
            .unwrap();
            if kind == 0 {
                assert_eq!(&spectrum[8..], [1.0, 1.0, 2.0, 2.0]);
                assert_eq!(&spectrum[..4], [0.0; 4]);
            } else if kind == 1 {
                assert_eq!(&spectrum[8..], [1.0, 2.0, 1.0, 2.0]);
                assert_eq!(&spectrum[..4], [0.0; 4]);
            } else {
                assert_eq!(&spectrum[8..], [1.0; 4]);
                assert_eq!(&spectrum[..4], [2.0; 4]);
            }
            spectrum.fill(0.0);
            assert_eq!(
                decode(
                    &config,
                    &books,
                    &mut BitReader::new(&[]),
                    &mut Output {
                        behavior: ResidueBehavior::Vorbis,
                        layout: Residue2Layout::Interleaved,
                        spectrum: &mut spectrum,
                        stride: 4,
                        bins: 4,
                        bundle: &bundle,
                        nonzero: &nonzero,
                        classes: &mut classes
                    }
                ),
                Err(Error::EndOfPacket)
            );
            let mut bits = BitReader::new(&[]);
            decode(
                &config,
                &books,
                &mut bits,
                &mut Output {
                    behavior: ResidueBehavior::Vorbis,
                    layout: Residue2Layout::Interleaved,
                    spectrum: &mut spectrum,
                    stride: 4,
                    bins: 4,
                    bundle: &bundle,
                    nonzero: &[false; 3],
                    classes: &mut classes,
                },
            )
            .unwrap();
            assert!(!bits.is_exhausted());
            let empty = Residue {
                begin: 1000,
                end: 2000,
                ..config
            };
            decode(
                &empty,
                &books,
                &mut bits,
                &mut Output {
                    behavior: ResidueBehavior::Vorbis,
                    layout: Residue2Layout::Interleaved,
                    spectrum: &mut spectrum,
                    stride: 4,
                    bins: 4,
                    bundle: &bundle,
                    nonzero: &nonzero,
                    classes: &mut classes,
                },
            )
            .unwrap();
        }
    }
}

#[cfg(test)]
mod prefix_partition_tests {
    use super::*;
    use crate::{Limits, bitpack::BitWriter};

    fn vector_book(lengths: &[u8]) -> Codebook {
        let mut packed = BitWriter::new();
        for (value, width) in [
            (0x564342, 24),
            (2, 16),
            (lengths.len() as u32, 24),
            (0, 1),
            (1, 1),
        ] {
            packed.write(value, width).unwrap();
        }
        for &length in lengths {
            packed.write(u32::from(length != 0), 1).unwrap();
            if length != 0 {
                packed.write(u32::from(length - 1), 5).unwrap();
            }
        }
        for (value, width) in [(2, 4), (0, 32), ((788 << 21) | 1, 32), (3, 4), (0, 1)] {
            packed.write(value, width).unwrap();
        }
        for entry in 0..lengths.len() {
            packed.write((entry * 3 % 16) as u32, 4).unwrap();
            packed.write((entry * 7 % 16) as u32, 4).unwrap();
        }
        Codebook::read(
            &mut BitReader::new(&packed.finish().unwrap()),
            &Limits::default(),
        )
        .unwrap()
    }

    fn state(bits: &BitReader<'_>) -> (usize, usize, bool) {
        (bits.position(), bits.remaining(), bits.is_exhausted())
    }

    #[test]
    fn accelerated_stereo_matches_planar_on_partial_vectors_and_truncation() {
        let mut deep: Vec<u8> = (1..=32).collect();
        deep.push(32);
        for lengths in [vec![2, 4, 4, 4, 4, 2, 3, 3], deep] {
            let books = [vector_book(&[1]), vector_book(&lengths)];
            assert!(
                books[1]
                    .prefix_vector_decoder(books[1].vector_table::<2>().unwrap())
                    .is_some()
            );
            let config = Residue {
                kind: 2,
                begin: 1,
                end: 36,
                partition_size: 5,
                classbook: 0,
                books: vec![[Some(1), Some(1), None, None, None, None, None, None]],
            };
            for layout in [Residue2Layout::Interleaved, Residue2Layout::Libvorbis] {
                for behavior in [ResidueBehavior::Vorbis, ResidueBehavior::Libvorbis] {
                    for payload in [
                        [0; 12],
                        [255; 12],
                        [
                            0xfe, 0xff, 0xff, 0xff, 0x51, 0x83, 0x19, 0x42, 0x53, 0xaa, 0x55, 0xff,
                        ],
                    ] {
                        for length in 0..=payload.len() {
                            for offset in 0..8 {
                                let mut bits = BitReader::new(&payload[..length]);
                                let mut reference_bits = bits.clone();
                                assert_eq!(bits.read(offset), reference_bits.read(offset));
                                let mut planar = [0.125; 64];
                                let mut stereo = [0.125; 64];
                                let mut out = Output {
                                    behavior,
                                    layout,
                                    spectrum: &mut planar,
                                    stride: 32,
                                    bins: 32,
                                    bundle: &[0, 1],
                                    nonzero: &[true, true],
                                    classes: &mut [0; 7],
                                };
                                let reference =
                                    decode(&config, &books, &mut reference_bits, &mut out);
                                out.spectrum = &mut stereo;
                                out.classes.fill(0);
                                let actual = decode_stereo(&config, &books, &mut bits, &mut out);
                                assert_eq!(actual, reference, "length={length}, offset={offset}");
                                assert_eq!(state(&bits), state(&reference_bits));
                                for (bin, samples) in stereo.as_chunks::<2>().0.iter().enumerate() {
                                    assert_eq!(
                                        [samples[0].to_bits(), samples[1].to_bits()],
                                        [planar[bin].to_bits(), planar[32 + bin].to_bits()],
                                        "bin={bin}, length={length}, offset={offset}",
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
