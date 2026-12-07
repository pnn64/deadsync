//! Unicode operations used by search and chart-key normalization.
//! Data is pinned to Unicode 18.0.0, matching the former reference crate.
//! Tables are regenerated offline by tools/unicode-tablegen.
use alloc::{borrow::Cow, string::String, vec::Vec};

mod tables;
use tables::*;

pub const UNICODE_VERSION: (u8, u8, u8) = (18, 0, 0);
const MARK: u16 = 1 << 8;
const NEEDS_NFKC: u16 = 1 << 9;
const COMPOSE_SECOND: u16 = 1 << 10;

#[inline]
fn property(c: char) -> u16 {
    let c = c as usize;
    PROPERTY_DATA[usize::from(PROPERTY_INDEX[c >> 8]) * 256 + (c & 255)]
}

/// The first scalar of the full canonical decomposition if it is ASCII;
/// otherwise return the original scalar. This is not transliteration and
/// never treats compatibility decompositions as accent folds.
#[inline]
pub fn canonical_ascii_base(c: char) -> char {
    match ASCII_BASES.get(c as usize).copied() {
        Some(base) if base != 0 => char::from(base),
        _ => c,
    }
}

/// Unicode General_Category=Mark, not merely the set of nonzero CCC values.
#[inline]
pub fn is_combining_mark(c: char) -> bool {
    property(c) & MARK != 0
}

/// Canonical combining class of a Unicode scalar.
#[inline]
pub fn canonical_combining_class(c: char) -> u8 {
    property(c) as u8
}

#[inline]
fn decomp(c: char) -> Option<&'static [char]> {
    let c = c as usize;
    let entry = DECOMP_DATA[usize::from(DECOMP_INDEX[c >> 8]) * 256 + (c & 255)];
    if entry == 0 {
        return None;
    }
    let start = (entry & 0xffff) as usize;
    let len = (entry >> 16) as usize;
    Some(&DECOMP_CHARS[start..start + len])
}

const S_BASE: u32 = 0xac00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11a7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

#[inline]
fn hangul_index(c: char) -> Option<u32> {
    let index = (c as u32).wrapping_sub(S_BASE);
    (index < S_COUNT).then_some(index)
}

#[inline]
fn compose(a: char, b: char) -> Option<char> {
    let a_value = a as u32;
    let b_value = b as u32;
    let l = a_value.wrapping_sub(L_BASE);
    let v = b_value.wrapping_sub(V_BASE);
    if l < L_COUNT && v < V_COUNT {
        return char::from_u32(S_BASE + (l * V_COUNT + v) * T_COUNT);
    }
    let s = a_value.wrapping_sub(S_BASE);
    let t = b_value.wrapping_sub(T_BASE);
    if s < S_COUNT && s % T_COUNT == 0 && (1..T_COUNT).contains(&t) {
        return char::from_u32(a_value + t);
    }
    let a = a as usize;
    let entry = COMPOSE_DATA[usize::from(COMPOSE_INDEX[a >> 8]) * 256 + (a & 255)];
    if entry == 0 {
        return None;
    }
    let start = (entry & 0xffff) as usize;
    let count = (entry >> 16) as usize;
    let offset = COMPOSE_SECONDS[start..start + count]
        .binary_search(&b)
        .ok()?;
    Some(COMPOSE_RESULTS[start + offset])
}

// A quick-check Yes string can be borrowed without decomposing or allocating.
// Maybe (even if already normalized) must still use the full composition path.
fn already_nfkc(text: &str) -> bool {
    let mut last = 0u8;
    for c in text.chars() {
        let p = property(c);
        let cc = p as u8;
        if p & NEEDS_NFKC != 0 || (cc != 0 && cc < last) {
            return false;
        }
        last = cc;
    }
    true
}

/// Unicode Normalization Form KC, including all canonical ordering,
/// composition blocking, and algorithmic Hangul rules. The common ASCII
/// and quick-check Yes inputs are returned borrowed. Nontrivial inputs
/// use only a result string and inline combining-run storage, spilling
/// to a reusable vector when a combining run exceeds the inline capacity.
#[must_use]
pub fn nfkc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || already_nfkc(text) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(normalize(text))
}

#[derive(Clone, Copy)]
struct Mark {
    c: char,
    cc: u8,
    can_compose: bool,
}
const EMPTY: Mark = Mark {
    c: '\0',
    cc: 0,
    can_compose: false,
};
const INLINE: usize = 16;
enum Marks {
    Inline { data: [Mark; INLINE], len: usize },
    Spill(Vec<Mark>),
}
impl Marks {
    fn new() -> Self {
        Self::Inline {
            data: [EMPTY; INLINE],
            len: 0,
        }
    }
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Inline { len, .. } => *len,
            Self::Spill(v) => v.len(),
        }
    }
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline]
    fn push(&mut self, mark: Mark) {
        match self {
            Self::Inline { data, len } if *len < INLINE => {
                data[*len] = mark;
                *len += 1;
            }
            Self::Inline { data, .. } => {
                let mut spill = Vec::with_capacity(INLINE * 2);
                spill.extend_from_slice(data);
                spill.push(mark);
                *self = Self::Spill(spill);
            }
            Self::Spill(v) => v.push(mark),
        }
    }
    #[inline]
    fn as_mut_slice(&mut self) -> &mut [Mark] {
        match self {
            Self::Inline { data, len } => &mut data[..*len],
            Self::Spill(v) => v.as_mut_slice(),
        }
    }
    fn as_slice(&self) -> &[Mark] {
        match self {
            Self::Inline { data, len } => &data[..*len],
            Self::Spill(v) => v.as_slice(),
        }
    }
    #[inline]
    fn truncate(&mut self, length: usize) {
        match self {
            Self::Inline { len, .. } => *len = length,
            Self::Spill(v) => v.truncate(length),
        }
    }
    #[inline]
    fn clear(&mut self) {
        self.truncate(0);
    }
}

struct Normalizer {
    output: String,
    starter: Option<char>,
    marks: Marks,
    ordered: bool,
    last_cc: u8,
}
impl Normalizer {
    fn new(capacity: usize) -> Self {
        Self {
            output: String::with_capacity(capacity),
            starter: None,
            marks: Marks::new(),
            ordered: true,
            last_cc: 0,
        }
    }

    // Sort only when the run actually requires canonical reordering.
    // Sort is stable (equal classes retain their input order); long runs
    // use the allocator-backed stable sort rather than quadratic insertion.
    fn settle(&mut self) {
        if self.marks.is_empty() {
            return;
        }
        let marks = self.marks.as_mut_slice();
        if !self.ordered {
            marks.sort_by_key(|m| m.cc);
        }
        if let Some(mut starter) = self.starter {
            let mut kept = 0;
            let mut blocking = 0;
            for i in 0..marks.len() {
                let m = marks[i];
                if blocking < m.cc && m.can_compose {
                    if let Some(composed) = compose(starter, m.c) {
                        starter = composed;
                        continue;
                    }
                }
                marks[kept] = m;
                kept += 1;
                blocking = m.cc;
            }
            self.starter = Some(starter);
            self.marks.truncate(kept);
        }
    }

    fn emit(&mut self) {
        if let Some(c) = self.starter.take() {
            self.output.push(c);
        }
        for mark in self.marks.as_slice() {
            self.output.push(mark.c);
        }
        self.marks.clear();
        self.ordered = true;
        self.last_cc = 0;
    }

    #[inline]
    fn push(&mut self, c: char) {
        let p = property(c);
        let cc = p as u8;
        let can_compose = p & COMPOSE_SECOND != 0;
        if cc != 0 {
            self.ordered &= self.last_cc <= cc;
            self.last_cc = cc;
            self.marks.push(Mark { c, cc, can_compose });
            return;
        }
        // A new starter can compose with the previous one (e.g. Hangul,
        // and class-zero Indic pairs), but not across a retained mark.
        self.settle();
        if can_compose
            && self.marks.is_empty()
            && let Some(a) = self.starter
            && let Some(composed) = compose(a, c)
        {
            self.starter = Some(composed);
            self.ordered = true;
            self.last_cc = 0;
            return;
        }
        self.emit();
        self.starter = Some(c);
    }

    #[inline]
    fn decompose(&mut self, c: char) {
        if let Some(index) = hangul_index(c) {
            self.push(char::from_u32(L_BASE + index / N_COUNT).unwrap());
            self.push(char::from_u32(V_BASE + (index % N_COUNT) / T_COUNT).unwrap());
            let t = index % T_COUNT;
            if t != 0 {
                self.push(char::from_u32(T_BASE + t).unwrap());
            }
        } else if let Some(chars) = decomp(c) {
            for &ch in chars {
                self.push(ch);
            }
        } else {
            self.push(c);
        }
    }
}
fn normalize(text: &str) -> String {
    let mut normalizer = Normalizer::new(text.len());
    for c in text.chars() {
        normalizer.decompose(c);
    }
    normalizer.settle();
    normalizer.emit();
    normalizer.output
}
