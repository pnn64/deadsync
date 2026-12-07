//! Independent oracle retained only in the consumer's test graph.
use deadlib_text::unicode::{
    UNICODE_VERSION, canonical_ascii_base, canonical_combining_class, is_combining_mark, nfkc,
};
use std::borrow::Cow;
use unicode_normalization::{UnicodeNormalization, char as reference};

fn scalars() -> impl Iterator<Item = char> {
    (0..=0x10ffff).filter_map(char::from_u32)
}

fn check(text: &str) {
    let normalized = nfkc(text);
    assert!(
        normalized.chars().eq(text.nfkc()),
        "NFKC mismatch for {text:?}: {normalized:?} vs {:?}",
        text.nfkc().collect::<String>()
    );
}

#[test]
fn every_unicode_scalar_matches_reference() {
    assert_eq!(UNICODE_VERSION, unicode_normalization::UNICODE_VERSION);
    let mut decomposed = String::new();
    for c in scalars() {
        let mut base = None;
        reference::decompose_canonical(c, |ch| {
            if base.is_none() {
                base = Some(ch);
            }
        });
        assert_eq!(
            canonical_ascii_base(c),
            base.filter(char::is_ascii).unwrap_or(c),
            "{c:?}"
        );
        assert_eq!(
            is_combining_mark(c),
            reference::is_combining_mark(c),
            "{c:?}"
        );
        assert_eq!(
            canonical_combining_class(c),
            reference::canonical_combining_class(c),
            "{c:?}"
        );
        check(c.encode_utf8(&mut [0; 4]));
        decomposed.clear();
        reference::decompose_canonical(c, |ch| decomposed.push(ch));
        if decomposed.chars().ne([c]) {
            check(&decomposed);
        }
        decomposed.clear();
        reference::decompose_compatible(c, |ch| decomposed.push(ch));
        if decomposed.chars().ne([c]) {
            check(&decomposed);
        }
    }
}

#[test]
fn composition_pairs_and_blocked_compositions_match_reference() {
    // All non-Hangul canonical components, including intermediate composites.
    // The scalar test covers algorithmic Hangul decomposition/recomposition.
    let mut candidates = std::collections::BTreeSet::new();
    let mut decomposition = Vec::new();
    for c in scalars().filter(|c| !('\u{ac00}'..='\u{d7a3}').contains(c)) {
        decomposition.clear();
        reference::decompose_canonical(c, |ch| decomposition.push(ch));
        if decomposition.as_slice() != [c] {
            candidates.insert(c);
            candidates.extend(decomposition.iter().copied());
        }
    }
    let mut pairs = 0;
    let mut text = String::new();
    for &a in &candidates {
        for &b in &candidates {
            if reference::compose(a, b).is_some() {
                pairs += 1;
                text.clear();
                text.extend([a, b]);
                check(&text);
                text.clear();
                text.extend([a, '\u{301}', b, '\u{327}']);
                check(&text);
            }
        }
    }
    assert_eq!(pairs, 961);
}

#[test]
fn mixed_sequences_and_long_mark_runs_match_reference() {
    let marks: Vec<_> = scalars()
        .filter(|&c| reference::canonical_combining_class(c) != 0)
        .collect();
    let mut rng = 0x842c_7f91u32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as usize
    };
    let starters = [
        'A',
        'a',
        '\u{e9}',
        '\u{212b}',
        '\u{fb03}',
        '\u{ff21}',
        '\u{3a3}',
        '\u{1f82}',
        '\u{915}',
        '\u{30ab}',
        '\u{ff76}',
        '\u{ff9e}',
        '\u{1100}',
        '\u{1161}',
        '\u{11a8}',
        '\u{ac00}',
        '\u{d7a3}',
        '\u{1f600}',
    ];
    let mut text = String::new();
    for i in 0..8192 {
        text.clear();
        for _ in 0..i % 97 {
            let n = next();
            let c = match n % 8 {
                0..=3 => marks[next() % marks.len()],
                4..=6 => starters[next() % starters.len()],
                _ => char::from_u32((next() % 0x110000) as u32).unwrap_or('\0'),
            };
            text.push(c);
        }
        check(&text);
    }
    for size in [15, 16, 17, 32, 256, 4096] {
        for prefix in ["", "A", "\u{1100}\u{1161}"] {
            text.clear();
            text.push_str(prefix);
            text.extend(marks.iter().rev().copied().cycle().take(size));
            text.push_str("A\u{301}\u{323}\u{315}");
            text.extend(marks.iter().copied().cycle().take(size));
            check(&text);
        }
    }
}

#[test]
fn normalized_common_inputs_are_borrowed() {
    for text in [
        "",
        "Some Song Title",
        "\u{e9}",
        "\u{30ac}\u{97f3}\u{697d}",
        "\u{d55c}\u{ad6d}\u{c5b4}",
    ] {
        assert!(matches!(nfkc(text), Cow::Borrowed(_)), "{text:?}");
        check(text);
    }
}
