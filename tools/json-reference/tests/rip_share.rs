//! Byte-for-byte compatibility of the actual Rip Packs report and answer codec.
#![cfg(feature = "native")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-online/src/rip_packs/share/wire.rs"]
mod native;
mod rip_packs {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Era {
        Modern,
        Mid,
        Vintage,
    }
    impl Era {
        pub const ALL: [Self; 3] = [Self::Modern, Self::Mid, Self::Vintage];
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct RipOptions {
        pub eras: Vec<Era>,
        pub authors: Vec<String>,
        pub avoid: Vec<String>,
        pub lo: u32,
        pub hi: u32,
        pub full: bool,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum DeclaredSync {
        Itg,
        Null,
    }
    impl DeclaredSync {
        pub const fn label(self) -> &'static str {
            match self {
                Self::Itg => "ITG",
                Self::Null => "NULL",
            }
        }
    }
    #[derive(Debug)]
    pub struct CardBpm {
        pub tempo: u32,
    }
    #[derive(Debug)]
    pub struct RipSong {
        pub key: String,
        pub pack_id: u64,
        pub song_id: u64,
        pub folder: String,
        pub credit: String,
        pub meter: u32,
        pub year: Option<u16>,
        pub bpm: CardBpm,
        pub bytes: u64,
    }
    pub mod dates {
        pub fn today() -> u32 {
            20261206
        }
    }
}
mod old {
    use crate::rip_packs::{DeclaredSync, Era, RipOptions, RipSong};
    use serde::{Deserialize, Serialize};
    /// What the site takes, as the protocol bounds it.
    const MAX_BODY_BYTES: usize = 64 * 1024;
    const MAX_SONGS: usize = 30;
    const MAX_NAMES: usize = 20;
    /// A name's length as the site counts it: UTF-16 units.
    const MAX_NAME_UNITS: usize = 64;
    const MAX_THROWN: usize = 60;
    const MAX_SIMS: usize = 8;
    const MAX_METER: u32 = 30;
    /// A tempo as the site takes it: as high as a card's can be.
    const MAX_TEMPO: u32 = 100_000;
    const MAX_SONG_BYTES: u64 = (1 << 31) - 1;
    /// A credit's length as the site counts it: code points.
    const MAX_CREDIT_CHARS: usize = 255;
    /// A folder's or a simfile's name, counted the same way.
    const MAX_FILE_CHARS: usize = 255;
    /// The earliest year the site takes: DDR's own, which dates the oldest packs.
    /// The latest is next year, UTC, as dates are believed up to tomorrow.
    const FIRST_YEAR: u16 = 1998;
    /// A rip's id: 16 lowercase hex digits.
    const ID_LEN: usize = 16;

    // ------------------------------------------------------------------ report

    /// What a rip asked for, held from the rip until its search answers.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Asked {
        /// As the search ran with them: the meter range in order and in bounds.
        pub options: RipOptions,
        /// The keys of the cards a re-rip threw back; empty for a first rip.
        pub thrown: Vec<String>,
    }

    /// A card as the site hears of it.
    #[derive(Debug)]
    pub(crate) struct SharedSong<'a> {
        pub song: &'a RipSong,
        /// Its folder as the site's relay names it ([`site_folder`]), else as
        /// the card has it.
        pub folder: &'a str,
        /// What the catalogue says its pack is synced to.
        pub sync: Option<DeclaredSync>,
        /// The simfiles directly in its folder ([`sims_of`]).
        pub sims: Vec<String>,
    }

    /// Whether the site takes this as a song folder's or a simfile's name: one
    /// name, not a path -- no `/` or `\`, not `.` or `..` -- of at most
    /// [`MAX_FILE_CHARS`] characters and no control characters. It refuses the
    /// whole report over one that is not, so such a song or simfile is left out
    /// instead.
    pub(super) fn site_file_name(name: &str) -> bool {
        !name.is_empty()
            && name != "."
            && name != ".."
            && name.chars().count() <= MAX_FILE_CHARS
            && !name.contains(['/', '\\'])
            && !name.chars().any(is_control)
    }

    /// The control characters the site refuses in any name: U+0000-U+001F and
    /// U+007F.
    fn is_control(ch: char) -> bool {
        ch <= '\u{1f}' || ch == '\u{7f}'
    }

    #[derive(Serialize)]
    struct ReportBody<'a> {
        eras: Vec<&'static str>,
        lo: u32,
        hi: u32,
        full: bool,
        authors: Vec<&'a str>,
        avoid: Vec<&'a str>,
        #[serde(skip_serializing_if = "<[String]>::is_empty")]
        x: &'a [String],
        songs: Vec<SongBody<'a>>,
    }

    #[derive(Serialize)]
    struct SongBody<'a> {
        key: &'a str,
        pack: u64,
        song: u64,
        folder: &'a str,
        credit: &'a str,
        meter: u32,
        year: u16,
        /// The tempo the card is coloured by ([`super::CardBpm::tempo`]).
        bpm: u32,
        sync: &'static str,
        sims: &'a [String],
        bytes: u64,
    }

    pub(crate) const fn era_key(era: Era) -> &'static str {
        match era {
            Era::Modern => "modern",
            Era::Mid => "mid",
            Era::Vintage => "vintage",
        }
    }

    /// `name` cut to `units` UTF-16 units, at a character.
    fn clip(name: &str, units: usize) -> &str {
        let mut used = 0;
        for (at, ch) in name.char_indices() {
            used += ch.len_utf16();
            if used > units {
                return &name[..at];
            }
        }
        name
    }

    /// The names asked for, as the site takes them. One with a control character
    /// would have it refuse the whole report, so it is left out.
    fn names(names: &[String]) -> Vec<&str> {
        names
            .iter()
            .filter(|name| !name.chars().any(is_control))
            .take(MAX_NAMES)
            .map(|name| clip(name, MAX_NAME_UNITS))
            .collect()
    }

    /// A credit the site takes, or none: one too long would have it refuse the
    /// whole report.
    fn site_credit(credit: &str) -> &str {
        if credit.chars().count() <= MAX_CREDIT_CHARS {
            credit
        } else {
            ""
        }
    }

    /// A year the site takes, or 0 for none: [`FIRST_YEAR`] to next year, when
    /// `this_year` is this year, UTC.
    fn site_year(year: Option<u16>, this_year: u16) -> u16 {
        year.filter(|year| (FIRST_YEAR..=this_year.saturating_add(1)).contains(year))
            .unwrap_or(0)
    }

    /// This year, UTC.
    fn this_year() -> u16 {
        u16::try_from(crate::rip_packs::dates::today() / 10_000).unwrap_or(u16::MAX)
    }

    /// The report's JSON. The lists are cut to what the site takes, a value it
    /// would refuse -- a meter, year or credit out of its bounds -- is sent as
    /// none, and a song whose folder it would refuse is left out, so one song
    /// cannot cost the whole report. A report left with no song and nothing
    /// thrown back is not worth sending.
    pub(crate) fn report_body(asked: &Asked, songs: &[SharedSong<'_>]) -> Result<Vec<u8>, String> {
        let options = &asked.options;
        let this_year = this_year();
        let songs: Vec<&SharedSong<'_>> = songs
            .iter()
            .filter(|shared| site_file_name(shared.folder))
            .take(MAX_SONGS)
            .collect();
        if songs.is_empty() && asked.thrown.is_empty() {
            return Err("no song the site would take".to_owned());
        }
        let body = ReportBody {
            eras: Era::ALL
                .into_iter()
                .filter(|era| options.eras.contains(era))
                .map(era_key)
                .collect(),
            lo: options.lo,
            hi: options.hi,
            full: options.full,
            authors: names(&options.authors),
            avoid: names(&options.avoid),
            x: &asked.thrown[..asked.thrown.len().min(MAX_THROWN)],
            songs: songs
                .iter()
                .map(|shared| {
                    let song = shared.song;
                    SongBody {
                        key: &song.key,
                        pack: song.pack_id,
                        song: song.song_id,
                        folder: shared.folder,
                        credit: site_credit(&song.credit),
                        meter: if (1..=MAX_METER).contains(&song.meter) {
                            song.meter
                        } else {
                            0
                        },
                        year: site_year(song.year, this_year),
                        bpm: if song.bpm.tempo <= MAX_TEMPO {
                            song.bpm.tempo
                        } else {
                            0
                        },
                        sync: shared.sync.map_or("", DeclaredSync::label),
                        sims: &shared.sims[..shared.sims.len().min(MAX_SIMS)],
                        bytes: song.bytes.min(MAX_SONG_BYTES),
                    }
                })
                .collect(),
        };
        let json = serde_json::to_vec(&body).map_err(|error| error.to_string())?;
        if json.len() > MAX_BODY_BYTES {
            return Err(format!("the report is {} bytes", json.len()));
        }
        Ok(json)
    }

    #[derive(Deserialize)]
    struct RipAnswer {
        rip: String,
    }

    /// The id in the site's answer to a report, if it is one.
    pub(crate) fn rip_id(body: &[u8]) -> Option<String> {
        let answer: RipAnswer = serde_json::from_slice(body).ok()?;
        let id = answer.rip;
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        (id.len() == ID_LEN && id.bytes().all(hex)).then_some(id)
    }
}
use rip_packs::*;
fn compare(
    options: RipOptions,
    thrown: Vec<String>,
    cards: &[RipSong],
    sims: &[String],
) -> Result<Vec<u8>, String> {
    let old_asked = old::Asked {
        options: options.clone(),
        thrown: thrown.clone(),
    };
    let new_asked = native::Asked { options, thrown };
    let old_cards: Vec<_> = cards
        .iter()
        .enumerate()
        .map(|(i, song)| old::SharedSong {
            song,
            folder: &song.folder,
            sync: sync(i),
            sims: sims.to_vec(),
        })
        .collect();
    let new_cards: Vec<_> = cards
        .iter()
        .enumerate()
        .map(|(i, song)| native::SharedSong {
            song,
            folder: &song.folder,
            sync: sync(i),
            sims: sims.to_vec(),
        })
        .collect();
    let old = old::report_body(&old_asked, &old_cards);
    let new = native::report_body(&new_asked, &new_cards);
    assert_eq!(old, new);
    new
}

fn sync(i: usize) -> Option<DeclaredSync> {
    match i % 3 {
        0 => Some(DeclaredSync::Itg),
        1 => Some(DeclaredSync::Null),
        _ => None,
    }
}

fn options() -> RipOptions {
    RipOptions {
        eras: vec![Era::Vintage, Era::Modern, Era::Mid, Era::Modern],
        authors: vec!["Zaia".into(), "dimo".into()],
        avoid: vec!["someone".into()],
        lo: 8,
        hi: 14,
        full: true,
    }
}
fn card(folder: String, i: usize) -> RipSong {
    RipSong {
        key: format!("4110:{i}"),
        pack_id: if i % 2 == 0 { u64::MAX } else { 4110 },
        song_id: i as u64,
        folder,
        credit: "Charter \"A\" \u{1f600}".into(),
        meter: [0, 1, 30, 31][i % 4],
        year: [None, Some(1997), Some(1998), Some(2027), Some(2028)][i % 5],
        bpm: CardBpm {
            tempo: [0, 175, 100_000, 100_001][i % 4],
        },
        bytes: [0, 4096, 2_147_483_647, u64::MAX][i % 4],
    }
}

#[test]
fn report_bytes_and_limits() {
    let o = options();
    assert_eq!(
        compare(o.clone(), vec![], &[], &[]),
        Err("no song the site would take".to_owned())
    );
    let body = compare(o.clone(), vec!["4110:1".into()], &[], &[]).unwrap();
    assert_eq!(body, br#"{"eras":["modern","mid","vintage"],"lo":8,"hi":14,"full":true,"authors":["Zaia","dimo"],"avoid":["someone"],"x":["4110:1"],"songs":[]}"#);
    let folders = [
        "",
        ".",
        "..",
        "A/B",
        "C\\D",
        "control\u{1f}",
        "del\u{7f}",
        "Song Folder",
        "Other",
        "é",
        "\u{80}",
        "quote\"",
    ];
    let mut cards: Vec<_> = folders
        .into_iter()
        .enumerate()
        .map(|(i, n)| card(n.into(), i))
        .collect();
    cards.push(card("a".repeat(255), 30));
    cards.push(card("a".repeat(256), 31));
    cards.push(card("\u{1f600}".repeat(255), 32));
    cards.push(card("\u{1f600}".repeat(256), 33));
    cards[7].credit = "\u{1f600}".repeat(255);
    cards[8].credit = "\u{1f600}".repeat(256);
    let mut opts = o.clone();
    opts.authors = vec![
        "bad\nname".into(),
        "\u{1f600}".repeat(33),
        format!("{}\u{1f600}", "a".repeat(63)),
        "a".repeat(65),
        "\u{80}".into(),
    ];
    opts.authors.extend((0..30).map(|i| format!("Author {i}")));
    opts.avoid = vec!["bad\u{7f}".into(), "é\"".into()];
    let sims: Vec<_> = (0..12).map(|i| format!("Mine {i}.ssc")).collect();
    let thrown: Vec<_> = (0..65).map(|i| format!("12:{i}")).collect();
    let body = compare(opts.clone(), thrown.clone(), &cards, &sims).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["authors"].as_array().unwrap().len(), 20);
    assert_eq!(json["authors"][0], "\u{1f600}".repeat(32));
    assert_eq!(json["authors"][1], "a".repeat(63));
    assert_eq!(json["x"].as_array().unwrap().len(), 60);
    assert_eq!(json["songs"].as_array().unwrap().len(), 7);
    assert_eq!(json["songs"][0]["sims"].as_array().unwrap().len(), 8);

    let cards: Vec<_> = (0..70)
        .map(|i| {
            card(
                if i % 2 == 0 {
                    "bad/path".into()
                } else {
                    format!("Song {i}")
                },
                i,
            )
        })
        .collect();
    let body = compare(o.clone(), vec![], &cards, &sims).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["songs"].as_array().unwrap().len(), 30);
    assert!(json.get("x").is_none());
    // Exact boundary: the thrown key may contain arbitrary characters and is
    // intentionally not clipped by this client.
    let base = compare(o.clone(), vec![String::new()], &[], &[])
        .unwrap()
        .len();
    assert_eq!(
        compare(o.clone(), vec!["x".repeat(65536 - base)], &[], &[])
            .unwrap()
            .len(),
        65536
    );
    assert_eq!(
        compare(o, vec!["x".repeat(65537 - base)], &[], &[]),
        Err("the report is 65537 bytes".to_owned())
    );
}

#[test]
fn answer_parity() {
    let compare = |body: &[u8]| {
        assert_eq!(
            old::rip_id(body),
            native::rip_id(body),
            "{:?}",
            String::from_utf8_lossy(body)
        )
    };
    for text in [
        r#"{"rip":"0123456789abcdef"}"#,
        r#"["0123456789abcdef"]"#,
        r#"{"rip":"0123456789abcde\u0066"}"#,
        r#"{"\u0072ip":"0123456789abcdef","unknown":{"x":[1,true,null]}}"#,
        r#"{"rip":"0123456789abcdef","ignore":"\ud800"}"#,
        r#"{"rip":"0123456789abcdef","ignore":1e9999}"#,
        r#"{"rip":"0123456789abcdef","rip":"0123456789abcdef"}"#,
        r#"{"rip":"0123456789abcdeF"}"#,
        r#"{"rip":"0123456789abcde"}"#,
        r#"{"rip":"0123456789abcdef0"}"#,
        r#"{"rip":"0123456789abcdeg"}"#,
        r#"{"rip":null}"#,
        r#"{"rip":123}"#,
        r#"{"rip":[]}"#,
        r#"{"other":"0123456789abcdef"}"#,
        r#"["0123456789abcdef",null]"#,
        r#"{}"#,
        r#"[]"#,
        "null",
        "false",
        "",
    ] {
        let bytes = text.as_bytes();
        for end in 0..=bytes.len() {
            compare(&bytes[..end]);
        }
        for i in 0..bytes.len() {
            for b in [0, b' ', b'"', b'\\', b'_', 0xff] {
                let mut changed = bytes.to_vec();
                changed[i] = b;
                compare(&changed);
            }
        }
    }
    for depth in [126, 127, 128, 129, 200] {
        compare(
            format!(
                r#"{{"rip":"0123456789abcdef","ignore":{}0{}}}"#,
                "[".repeat(depth),
                "]".repeat(depth)
            )
            .as_bytes(),
        );
    }
}

#[test]
fn sharing_runtime_has_no_serde_wire_calls() {
    let transport = include_str!("../../../crates/deadsync-online/src/rip_packs/share.rs");
    for line in transport
        .lines()
        .take_while(|line| *line != "pub(super) mod fake {")
    {
        assert!(!line.contains("serde_json::"));
        assert!(!line.contains("serde::"));
    }
    let wire = include_str!("../../../crates/deadsync-online/src/rip_packs/share/wire.rs");
    assert!(!wire.contains("serde_json::"));
    assert!(!wire.contains("serde::"));
}

#[test]
fn folder_and_simfile_validation_matches() {
    for c in (0..=0x10ffff).filter_map(char::from_u32).step_by(17) {
        let name = format!("a{c}b.ssc");
        assert_eq!(old::site_file_name(&name), native::site_file_name(&name));
    }
    for c in (0..=127).filter_map(char::from_u32) {
        let name = format!("a{c}b.ssc");
        assert_eq!(old::site_file_name(&name), native::site_file_name(&name));
    }
    for c in ['a', 'é', '\u{1f600}', '\u{7f}', '/', '\\'] {
        for len in [0, 1, 63, 64, 254, 255, 256, 257] {
            let name = c.to_string().repeat(len);
            assert_eq!(old::site_file_name(&name), native::site_file_name(&name));
        }
    }
}
