use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use unicode_normalization::{
    IsNormalized, UNICODE_VERSION,
    char::{
        canonical_combining_class, compose, decompose_canonical, decompose_compatible,
        is_combining_mark,
    },
    is_nfkc_quick,
};

const LIMIT: usize = 0x110000;
const MARK: u16 = 1 << 8;
const NEEDS_NFKC: u16 = 1 << 9;
const COMPOSE_SECOND: u16 = 1 << 10;

fn hangul(c: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&c)
}

// Deduplicate identical 256-scalar pages. Page zero always contains zeros.
fn pages<T: Ord + Copy + Default>(values: &[T]) -> (Vec<u8>, Vec<T>) {
    let zero = vec![T::default(); 256];
    let mut ids = BTreeMap::new();
    ids.insert(zero.clone(), 0u8);
    let mut map = Vec::new();
    let mut data = zero;
    for page in values.chunks_exact(256) {
        let id = if let Some(&id) = ids.get(page) {
            id
        } else {
            let id = u8::try_from(ids.len()).unwrap();
            ids.insert(page.to_vec(), id);
            data.extend_from_slice(page);
            id
        };
        map.push(id);
    }
    (map, data)
}

fn numbers<T: std::fmt::LowerHex>(
    out: &mut String,
    name: &str,
    ty: &str,
    values: &[T],
    width: usize,
    per_line: usize,
) {
    writeln!(
        out,
        "#[rustfmt::skip]\npub(super) static {name}: [{ty}; {}] = [",
        values.len()
    )
    .unwrap();
    for group in values.chunks(per_line) {
        out.push_str("    ");
        for value in group {
            write!(out, "0x{value:0width$x}, ").unwrap();
        }
        out.pop();
        out.push('\n');
    }
    out.push_str("];\n\n");
}
fn chars(out: &mut String, name: &str, values: &[char]) {
    writeln!(
        out,
        "#[rustfmt::skip]\npub(super) static {name}: [char; {}] = [",
        values.len()
    )
    .unwrap();
    for group in values.chunks(8) {
        out.push_str("    ");
        for c in group {
            write!(out, "'\\u{{{:x}}}', ", *c as u32).unwrap();
        }
        out.pop();
        out.push('\n');
    }
    out.push_str("];\n\n");
}

fn main() {
    assert_eq!(UNICODE_VERSION, (18, 0, 0));
    let mut property = vec![0u16; LIMIT];
    let mut bases = vec![0u8; LIMIT];
    let mut decomposition = vec![0u32; LIMIT];
    let mut pool = Vec::<char>::new();
    let mut sequences = BTreeMap::<Vec<char>, u16>::new();
    let mut candidates = BTreeSet::<char>::new();
    let mut canonical = Vec::new();
    let mut compat = Vec::new();

    for scalar in 0..LIMIT {
        let Some(c) = char::from_u32(scalar as u32) else {
            continue;
        };
        property[scalar] = u16::from(canonical_combining_class(c))
            | if is_combining_mark(c) { MARK } else { 0 }
            | if is_nfkc_quick(std::iter::once(c)) != IsNormalized::Yes {
                NEEDS_NFKC
            } else {
                0
            };
        canonical.clear();
        decompose_canonical(c, |ch| canonical.push(ch));
        if !c.is_ascii() && canonical[0].is_ascii() {
            assert_ne!(canonical[0], '\0');
            bases[scalar] = canonical[0] as u8;
        }
        if hangul(c) {
            continue;
        }
        // Every non-algorithmic composition pair's two components are
        // either canonically decomposable scalars or leaves of a full
        // canonical decomposition. Enumerate both sets, then ask the
        // reference compose API for every candidate pair.
        if canonical.as_slice() != [c] {
            candidates.insert(c);
            candidates.extend(canonical.iter().copied());
        }
        compat.clear();
        decompose_compatible(c, |ch| compat.push(ch));
        if compat.as_slice() != [c] {
            let start = if let Some(&offset) = sequences.get(&compat) {
                offset
            } else {
                let offset = u16::try_from(pool.len()).unwrap();
                pool.extend_from_slice(&compat);
                sequences.insert(compat.clone(), offset);
                offset
            };
            decomposition[scalar] = (compat.len() as u32) << 16 | u32::from(start);
        }
    }
    let candidates: Vec<_> = candidates.into_iter().collect();
    let mut composition = vec![0u32; LIMIT];
    let mut seconds = Vec::<char>::new();
    let mut results = Vec::<char>::new();
    for &first in &candidates {
        let start = seconds.len();
        for &second in &candidates {
            if let Some(result) = compose(first, second)
                && !hangul(result)
            {
                seconds.push(second);
                results.push(result);
                property[second as usize] |= COMPOSE_SECOND;
            }
        }
        let count = seconds.len() - start;
        if count != 0 {
            assert!(start <= u16::MAX as usize && count <= u16::MAX as usize);
            composition[first as usize] = (count as u32) << 16 | start as u32;
        }
    }
    assert_eq!(seconds.len(), 961, "Unicode 18 composition pair count");
    // Algorithmic Hangul second components do not need table entries.
    for c in (0x1161..=0x1175).chain(0x11a8..=0x11c2) {
        property[c] |= COMPOSE_SECOND;
    }
    bases.truncate(bases.iter().rposition(|&x| x != 0).unwrap() + 1);
    let (prop_index, prop_data) = pages(&property);
    let (decomp_index, decomp_data) = pages(&decomposition);
    let (compose_index, compose_data) = pages(&composition);
    let mut out = String::from(
        "// Generated by tools/unicode-tablegen; do not edit.\n// Unicode 18.0.0, unicode-normalization 0.1.26 reference data.\n// See LICENSE-unicode-MIT, LICENSE-UNICODE and COPYRIGHT-unicode.\n\n",
    );
    numbers(&mut out, "ASCII_BASES", "u8", &bases, 2, 24);
    numbers(&mut out, "PROPERTY_INDEX", "u8", &prop_index, 2, 24);
    numbers(&mut out, "PROPERTY_DATA", "u16", &prop_data, 3, 16);
    numbers(&mut out, "DECOMP_INDEX", "u8", &decomp_index, 2, 24);
    numbers(&mut out, "DECOMP_DATA", "u32", &decomp_data, 5, 12);
    chars(&mut out, "DECOMP_CHARS", &pool);
    numbers(&mut out, "COMPOSE_INDEX", "u8", &compose_index, 2, 24);
    numbers(&mut out, "COMPOSE_DATA", "u32", &compose_data, 5, 12);
    chars(&mut out, "COMPOSE_SECONDS", &seconds);
    chars(&mut out, "COMPOSE_RESULTS", &results);
    let path = std::env::args_os().nth(1).expect("output tables.rs path");
    out.truncate(out.trim_end().len());
    out.push('\n');
    std::fs::write(path, out).unwrap();
    eprintln!(
        "base {} bytes, property {} pages, decomposition {} pages, pool {}, composition {} pages, {} pairs, {} candidates",
        bases.len(),
        prop_data.len() / 256,
        decomp_data.len() / 256,
        pool.len(),
        compose_data.len() / 256,
        seconds.len(),
        candidates.len()
    );
}
