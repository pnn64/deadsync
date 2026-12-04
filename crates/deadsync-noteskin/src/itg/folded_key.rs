use std::borrow::Borrow;
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};

/// A borrowed view of the fields of an ASCII case-insensitive key. The field
/// count is fixed for each map, and their boundaries are part of the hash.
pub(super) trait KeyParts<const N: usize> {
    fn strings(&self) -> [&str; N];
}

impl<const N: usize> Hash for dyn KeyParts<N> + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for value in self.strings() {
            state.write_usize(value.len());
            for block in value.as_bytes().chunks(64) {
                let mut folded = [0; 64];
                let dest = &mut folded[..block.len()];
                dest.copy_from_slice(block);
                dest.make_ascii_lowercase();
                state.write(dest);
            }
        }
    }
}

impl<const N: usize> PartialEq for dyn KeyParts<N> + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.strings()
            .into_iter()
            .zip(other.strings())
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
    }
}

impl<const N: usize> Eq for dyn KeyParts<N> + '_ {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FoldedKey<const N: usize> {
    text: Box<str>,
    lengths: [usize; N],
}

impl<const N: usize> FoldedKey<N> {
    pub(super) fn new(parts: [&str; N]) -> Self {
        let lengths = parts.map(str::len);
        let mut text = String::with_capacity(lengths.iter().sum());
        for part in parts {
            text.push_str(part);
        }
        text.make_ascii_lowercase();
        Self {
            text: text.into_boxed_str(),
            lengths,
        }
    }

    pub(super) fn matches(&self, parts: &[&str; N]) -> bool {
        parts.map(str::len) == self.lengths
            && self
                .strings()
                .iter()
                .zip(parts)
                .all(|(stored, query)| stored.eq_ignore_ascii_case(query))
    }

    pub(super) fn compare(&self, parts: &[&str; N]) -> Ordering {
        self.lengths.cmp(&parts.map(str::len)).then_with(|| {
            self.strings()
                .into_iter()
                .zip(parts)
                .map(|(stored, query)| {
                    stored
                        .bytes()
                        .cmp(query.bytes().map(|byte| byte.to_ascii_lowercase()))
                })
                .find(|ordering| ordering.is_ne())
                .unwrap_or(Ordering::Equal)
        })
    }
}

impl<const N: usize> KeyParts<N> for FoldedKey<N> {
    fn strings(&self) -> [&str; N] {
        let mut offset = 0;
        self.lengths.map(|len| {
            let start = offset;
            offset += len;
            &self.text[start..offset]
        })
    }
}

impl<const N: usize> KeyParts<N> for [&str; N] {
    fn strings(&self) -> [&str; N] {
        *self
    }
}

impl<'a, const N: usize> Borrow<dyn KeyParts<N> + 'a> for FoldedKey<N> {
    fn borrow(&self) -> &(dyn KeyParts<N> + 'a) {
        self
    }
}

impl<const N: usize> Hash for FoldedKey<N> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self as &dyn KeyParts<N>).hash(state);
    }
}
