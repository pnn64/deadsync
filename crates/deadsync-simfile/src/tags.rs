use rssp::parse::{decode_bytes, unescape_tag};
use std::borrow::Cow;

#[must_use]
pub fn latest_simfile_tag_value(simfile_data: &[u8], tag: &[u8]) -> String {
    latest_simfile_tag_values(simfile_data, [tag])
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// Extracts the latest value for each requested tag in one pass over a simfile.
#[must_use]
pub fn latest_simfile_tag_values<const N: usize>(
    simfile_data: &[u8],
    tags: [&[u8]; N],
) -> [String; N] {
    let mut latest = [None; N];
    let mut i = 0usize;
    while i < simfile_data.len() {
        let Some(pos) = find_byte(&simfile_data[i..], b'#') else {
            break;
        };
        i += pos;
        let slice = &simfile_data[i..];
        let Some((tag_index, tag)) = tags
            .iter()
            .copied()
            .enumerate()
            .find(|(_, tag)| starts_with_ci(slice, tag))
        else {
            i += 1;
            continue;
        };
        if let Some((value, adv)) = parse_tag_val(slice, tag.len(), true) {
            latest[tag_index] = Some(value);
            i += adv;
        } else {
            i += 1;
        }
    }

    std::array::from_fn(|index| {
        latest[index]
            .map(|raw| match decode_bytes(raw) {
                Cow::Borrowed(decoded) => unescape_tag(decoded).into_owned(),
                Cow::Owned(decoded) => match unescape_tag(&decoded) {
                    Cow::Borrowed(_) => decoded,
                    Cow::Owned(unescaped) => unescaped,
                },
            })
            .unwrap_or_default()
    })
}

#[must_use]
pub fn extract_named_tag_values<'a>(data: &'a [u8], tags: &[&[u8]]) -> Vec<&'a [u8]> {
    named_tag_values(data, tags).collect()
}

/// Lazily yields values for any of the requested tags without allocating a
/// temporary collection.
#[must_use]
pub const fn named_tag_values<'data, 'tags>(
    data: &'data [u8],
    tags: &'tags [&'tags [u8]],
) -> NamedTagValues<'data, 'tags> {
    NamedTagValues {
        remaining: data,
        tags,
    }
}

pub struct NamedTagValues<'data, 'tags> {
    remaining: &'data [u8],
    tags: &'tags [&'tags [u8]],
}

impl<'data> Iterator for NamedTagValues<'data, '_> {
    type Item = &'data [u8];

    fn next(&mut self) -> Option<Self::Item> {
        self.next_with_tag().map(|(_, value)| value)
    }
}

impl<'data> NamedTagValues<'data, '_> {
    pub(crate) fn next_with_tag(&mut self) -> Option<(usize, &'data [u8])> {
        while !self.remaining.is_empty() {
            let pos = find_byte(self.remaining, b'#')?;
            self.remaining = &self.remaining[pos..];
            let Some(index) = self
                .tags
                .iter()
                .position(|tag| starts_with_ci(self.remaining, tag))
            else {
                self.remaining = &self.remaining[1..];
                continue;
            };
            if let Some((value, advance)) =
                parse_tag_val(self.remaining, self.tags[index].len(), true)
            {
                self.remaining = &self.remaining[advance..];
                return Some((index, value));
            }
            self.remaining = &self.remaining[1..];
        }
        None
    }
}

#[inline(always)]
pub(crate) fn starts_with_ci(slice: &[u8], tag: &[u8]) -> bool {
    let Some(head) = slice.get(..tag.len()) else {
        return false;
    };
    if tag.len() < 4 {
        return head.eq_ignore_ascii_case(tag);
    }
    // Most candidate tags differ in the first word. Reject every unequal
    // byte except a possible ASCII case bit before examining the suffix.
    let diff = u32::from_le_bytes(head[..4].try_into().unwrap())
        ^ u32::from_le_bytes(tag[..4].try_into().unwrap());
    if diff & !0x2020_2020 != 0 || (diff != 0 && !head[..4].eq_ignore_ascii_case(&tag[..4])) {
        return false;
    }
    head[4..].eq_ignore_ascii_case(&tag[4..])
}

#[inline(always)]
fn find_byte(slice: &[u8], needle: u8) -> Option<usize> {
    deadlib_text::bytes::find(needle, slice)
}

#[inline(always)]
fn find_either_byte(slice: &[u8], a: u8, b: u8) -> Option<usize> {
    deadlib_text::bytes::find2(a, b, slice)
}

#[inline(always)]
fn find_unescaped_semi_no_hash(slice: &[u8]) -> Option<usize> {
    let mut off = 0usize;
    while off < slice.len() {
        let rel = find_either_byte(&slice[off..], b';', b'#')?;
        let idx = off + rel;
        if slice[idx] == b'#' {
            return None;
        }
        let mut bs = 0usize;
        let mut i = idx;
        while i > 0 && slice[i - 1] == b'\\' {
            bs += 1;
            i -= 1;
        }
        if bs & 1 == 0 {
            return Some(idx);
        }
        off = idx + 1;
    }
    None
}

#[inline(always)]
fn scan_tag_end(slice: &[u8], allow_nl: bool) -> Option<(usize, usize)> {
    if allow_nl && let Some(end) = find_unescaped_semi_no_hash(slice) {
        return Some((end, end + 1));
    }

    let mut i = 0usize;
    let mut bs_odd = false;
    while i < slice.len() {
        let b = slice[i];
        if b == b'\\' {
            bs_odd = !bs_odd;
            i += 1;
            continue;
        }
        let escaped = bs_odd;
        bs_odd = false;
        if b == b';' {
            if !escaped {
                return Some((i, i + 1));
            }
            i += 1;
            continue;
        }
        if b == b':' {
            if !allow_nl && !escaped {
                return Some((i, i + 1));
            }
            i += 1;
            continue;
        }
        if matches!(b, b'\n' | b'\r') {
            let mut j = i + 1;
            if b == b'\r' && slice.get(j) == Some(&b'\n') {
                j += 1;
            }
            while j < slice.len()
                && slice[j].is_ascii_whitespace()
                && !matches!(slice[j], b'\n' | b'\r')
            {
                j += 1;
            }
            if slice.get(j) == Some(&b'#') {
                return Some((i, j));
            }
            if !allow_nl && slice.get(j) != Some(&b';') {
                return None;
            }
        }
        i += 1;
    }
    None
}

#[inline(always)]
pub(crate) fn parse_tag_val(data: &[u8], tag_len: usize, allow_nl: bool) -> Option<(&[u8], usize)> {
    let slice = data.get(tag_len..)?;
    let (end, next) = scan_tag_end(slice, allow_nl)?;
    Some((&slice[..end], tag_len + next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_tag_prefix_keeps_exact_ascii_and_non_ascii_semantics() {
        let mut data = *b"#TiTlE:more data";
        let mut tag = *b"#TITLE:";
        for at in 0..4 {
            for byte in 0..=255u8 {
                data[at] = byte;
                for wanted in [byte, byte ^ 0x20, b'#', b'T', 0xff] {
                    tag[at] = wanted;
                    for len in 0..=tag.len() {
                        let want = data
                            .get(..len)
                            .is_some_and(|head| head.eq_ignore_ascii_case(&tag[..len]));
                        assert_eq!(starts_with_ci(&data, &tag[..len]), want);
                    }
                }
                data[at] = b"#TiT"[at];
                tag[at] = b"#TIT"[at];
            }
        }
    }

    #[test]
    fn hashes_preserve_escaped_values_and_implicit_tag_boundaries() {
        let data = b"#TITLE:One\\;#inside\r\n \t#ARTIST:DJ;#TITLE:Last#suffix;";
        let values = extract_named_tag_values(data, &[b"#TITLE:"]);
        assert_eq!(
            values,
            [b"One\\;#inside".as_slice(), b"Last#suffix".as_slice()]
        );
        let [title, artist] =
            latest_simfile_tag_values(data, [b"#TITLE:".as_slice(), b"#ARTIST:".as_slice()]);
        assert_eq!(title, "Last#suffix");
        assert_eq!(artist, "DJ");
        for (raw, expected) in [
            (
                b"hash\\#value\\;tail;".as_slice(),
                Some(b"hash\\#value\\;tail".as_slice()),
            ),
            (
                b"hash#value\\\\;later".as_slice(),
                Some(b"hash#value\\\\".as_slice()),
            ),
            (b"hash#unterminated".as_slice(), None),
            (b"early\n#NEXT:later;".as_slice(), Some(b"early".as_slice())),
        ] {
            assert_eq!(
                scan_tag_end(raw, true).map(|(end, _)| &raw[..end]),
                expected
            );
        }
    }

    #[test]
    fn extracts_case_insensitive_duplicate_tags() {
        let data = b"ignored#TITLE:One;#artist:DJ;#title:Two;";
        let values = extract_named_tag_values(data, &[b"#TITLE:"]);
        assert_eq!(values, vec![b"One".as_slice(), b"Two".as_slice()]);
    }

    #[test]
    fn extracts_escaped_semicolon_value() {
        let data = b"#TITLE:One\\;Two;#SUBTITLE:x;";
        let values = extract_named_tag_values(data, &[b"#TITLE:"]);
        assert_eq!(values, vec![b"One\\;Two".as_slice()]);
    }

    #[test]
    fn latest_tag_value_uses_last_decoded_value() {
        let data = b"#CDIMAGE:old.png;#cdimage:new\\;image.png;";
        assert_eq!(
            latest_simfile_tag_value(data, b"#CDIMAGE:"),
            "new;image.png"
        );
    }

    #[test]
    fn latest_tag_values_batch_independent_duplicate_tags() {
        let data = b"#CDIMAGE:old.png;#DISCIMAGE:disc.png;#cdimage:new\\;image.png;";
        let [cdimage, discimage] =
            latest_simfile_tag_values(data, [b"#CDIMAGE:".as_slice(), b"#DISCIMAGE:".as_slice()]);

        assert_eq!(cdimage, "new;image.png");
        assert_eq!(discimage, "disc.png");
    }

    #[test]
    fn lazy_named_values_can_stop_without_scanning_later_tags() {
        let data = b"#FGCHANGES:first;#FGCHANGES:second;#FGCHANGES:third;";
        let tags = [b"#FGCHANGES:".as_slice()];

        assert_eq!(
            named_tag_values(data, &tags).next(),
            Some(b"first".as_slice())
        );
    }
}
