//! Rip report and answer JSON, independent of the request transport.

use crate::rip_packs::{DeclaredSync, Era, RipOptions, RipSong, dates};
use deadlib_serialize::{
    json::{self, DecodeResult, Encode, Reader, Writer},
    json_decode_struct, json_field,
};
use std::borrow::Cow;

/// What the site takes, as the protocol bounds it.
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_SONGS: usize = 30;
pub(super) const MAX_NAMES: usize = 20;
/// A name's length as the site counts it: UTF-16 units.
pub(super) const MAX_NAME_UNITS: usize = 64;
pub(super) const MAX_THROWN: usize = 60;
pub(super) const MAX_SIMS: usize = 8;
const MAX_METER: u32 = 30;
/// A tempo as the site takes it: as high as a card's can be.
pub(super) const MAX_TEMPO: u32 = 100_000;
const MAX_SONG_BYTES: u64 = (1 << 31) - 1;
/// A credit's length as the site counts it: code points.
pub(super) const MAX_CREDIT_CHARS: usize = 255;
/// A folder's or a simfile's name, counted the same way.
const MAX_FILE_CHARS: usize = 255;
/// The earliest year the site takes: DDR's own, which dates the oldest packs.
/// The latest is next year, UTC, as dates are believed up to tomorrow.
pub(super) const FIRST_YEAR: u16 = 1998;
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
    /// Its folder as the site's relay names it, else as
    /// the card has it.
    pub folder: &'a str,
    /// What the catalogue says its pack is synced to.
    pub sync: Option<DeclaredSync>,
    /// The simfiles directly in its folder.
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
        && (name.len() <= MAX_FILE_CHARS || name.chars().count() <= MAX_FILE_CHARS)
        && !name
            .bytes()
            .any(|b| is_control(b) || matches!(b, b'/' | b'\\'))
}

/// The control characters the site refuses in any name: U+0000-U+001F and
/// U+007F.
fn is_control(ch: u8) -> bool {
    ch <= 0x1f || ch == 0x7f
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
    if name.len() <= units {
        return name;
    }
    if name.is_ascii() {
        return &name[..units];
    }
    let mut used = 0;
    for (at, ch) in name.char_indices() {
        used += ch.len_utf16();
        if used > units {
            return &name[..at];
        }
    }
    name
}

/// A credit the site takes, or none: one too long would have it refuse the
/// whole report.
fn site_credit(credit: &str) -> &str {
    if credit.len() <= MAX_CREDIT_CHARS || credit.chars().count() <= MAX_CREDIT_CHARS {
        credit
    } else {
        ""
    }
}

/// A year the site takes, or 0 for none: [`FIRST_YEAR`] to next year, when
/// `this_year` is this year, UTC.
pub(super) fn site_year(year: Option<u16>, this_year: u16) -> u16 {
    year.filter(|year| (FIRST_YEAR..=this_year.saturating_add(1)).contains(year))
        .unwrap_or(0)
}

/// This year, UTC.
pub(super) fn this_year() -> u16 {
    u16::try_from(dates::today() / 10_000).unwrap_or(u16::MAX)
}

struct Eras<'a>(&'a [Era]);

impl Encode for Eras<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.array(|array| {
            for era in Era::ALL {
                if self.0.contains(&era) {
                    array.element(era_key(era));
                }
            }
        });
    }
}

struct Names<'a>(&'a [String]);

impl Encode for Names<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.array(|array| {
            for name in self
                .0
                .iter()
                .filter(|name| !name.bytes().any(is_control))
                .take(MAX_NAMES)
            {
                array.element(clip(name, MAX_NAME_UNITS));
            }
        });
    }
}

struct SongBody<'a, 'song> {
    shared: &'a SharedSong<'song>,
    this_year: u16,
}

impl Encode for SongBody<'_, '_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        let shared = self.shared;
        let song = shared.song;
        writer.object(|object| {
            object.field_name(json_field!("key"), &song.key);
            object.field_name(json_field!("pack"), &song.pack_id);
            object.field_name(json_field!("song"), &song.song_id);
            object.field_name(json_field!("folder"), shared.folder);
            object.field_name(json_field!("credit"), site_credit(&song.credit));
            let meter = if (1..=MAX_METER).contains(&song.meter) {
                song.meter
            } else {
                0
            };
            object.field_name(json_field!("meter"), &meter);
            object.field_name(json_field!("year"), &site_year(song.year, self.this_year));
            let bpm = if song.bpm.tempo <= MAX_TEMPO {
                song.bpm.tempo
            } else {
                0
            };
            object.field_name(json_field!("bpm"), &bpm);
            object.field_name(
                json_field!("sync"),
                shared.sync.map_or("", DeclaredSync::label),
            );
            object.field_name(
                json_field!("sims"),
                &shared.sims[..shared.sims.len().min(MAX_SIMS)],
            );
            object.field_name(json_field!("bytes"), &song.bytes.min(MAX_SONG_BYTES));
        });
    }
}

struct Songs<'a, 'song> {
    songs: &'a [SharedSong<'song>],
    this_year: u16,
}

impl Encode for Songs<'_, '_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.array(|array| {
            for shared in self
                .songs
                .iter()
                .filter(|shared| site_file_name(shared.folder))
                .take(MAX_SONGS)
            {
                array.element(&SongBody {
                    shared,
                    this_year: self.this_year,
                });
            }
        });
    }
}

struct ReportBody<'a, 'song> {
    asked: &'a Asked,
    songs: Songs<'a, 'song>,
}

impl Encode for ReportBody<'_, '_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        let options = &self.asked.options;
        writer.object(|object| {
            object.field_name(json_field!("eras"), &Eras(&options.eras));
            object.field_name(json_field!("lo"), &options.lo);
            object.field_name(json_field!("hi"), &options.hi);
            object.field_name(json_field!("full"), &options.full);
            object.field_name(json_field!("authors"), &Names(&options.authors));
            object.field_name(json_field!("avoid"), &Names(&options.avoid));
            if !self.asked.thrown.is_empty() {
                object.field_name(
                    json_field!("x"),
                    &self.asked.thrown[..self.asked.thrown.len().min(MAX_THROWN)],
                );
            }
            object.field_name(json_field!("songs"), &self.songs);
        });
    }
}

/// The report's JSON. Apply the site's limits while writing, without
/// materializing intermediate lists of names or songs. A report left with
/// no song and nothing thrown back is not worth sending.
pub(crate) fn report_body(asked: &Asked, songs: &[SharedSong<'_>]) -> Result<Vec<u8>, String> {
    if asked.thrown.is_empty() && !songs.iter().any(|shared| site_file_name(shared.folder)) {
        return Err("no song the site would take".to_owned());
    }
    let body = ReportBody {
        asked,
        songs: Songs {
            songs,
            this_year: this_year(),
        },
    };
    // The common report needs roughly 256 bytes per song and 16 per key.
    // This is only a capacity hint; exact output length is checked below.
    let capacity = 128 + 256 * songs.len().min(MAX_SONGS) + 16 * asked.thrown.len().min(MAX_THROWN);
    let mut out = String::with_capacity(capacity);
    json::append(&mut out, &body);
    let json = out.into_bytes();
    if json.len() > MAX_BODY_BYTES {
        return Err(format!("the report is {} bytes", json.len()));
    }
    Ok(json)
}

struct RipAnswer<'a> {
    rip: Cow<'a, str>,
}

fn borrow_id<'a, const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Cow<'a, str>> {
    reader.string()
}

json_decode_struct!(impl<'de> RipAnswer<'de>, "RipAnswer", {
    rip: required => "rip" with borrow_id,
});

/// The id in the site's answer to a report, if it is one.
pub(super) fn rip_id(body: &[u8]) -> Option<String> {
    let answer: RipAnswer<'_> = json::decode_slice(body).ok()?;
    let id = answer.rip;
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    (id.len() == ID_LEN && id.bytes().all(hex)).then(|| id.into_owned())
}
