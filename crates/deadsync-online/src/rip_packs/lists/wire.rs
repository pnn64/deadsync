use crate::rip_packs::dates::{YEAR_DAYS, day_number};
use deadlib_serialize::{
    json::{self, Decode, DecodeResult, Encode, Reader, Writer},
    json_decode_struct, json_field,
};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// `pack-dates.json`, as a rip reads it: each pack's upload and release
/// (`YYYYMMDD`, or for a release known only to the year `YYYY`; 0 for none),
/// and SMO's bulk days -- upload days on which at least two of the packs taken
/// in were ones itgdb dates, and half or more of those were over a year old by
/// then (relay `lib/packdates.ts` `weekly()`).
#[derive(Debug, Default)]
pub(crate) struct PackDates {
    pub packs: HashMap<u64, (u32, u32)>,
    pub bulk: HashSet<u32>,
}

/// `chart-firsts.json`: the packs each song-by-a-charter is in, keyed as
/// relay `chartKey` folds them (see `dates::chart_key`).
#[derive(Debug, Default)]
pub(crate) struct ChartFirsts {
    pub charts: HashMap<String, Vec<u64>>,
}

impl ChartFirsts {
    /// The packs this key is in; empty when it is in one or none.
    pub(crate) fn packs(&self, key: &str) -> &[u64] {
        self.charts.get(key).map_or(&[], Vec::as_slice)
    }
}

/// The sidecar beside each copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Meta {
    /// The validators the site sent with the copy, sent back to ask whether
    /// it changed.
    pub(crate) etag: Option<String>,
    pub(crate) last_modified: Option<String>,
    /// When the site last gave or confirmed the copy, Unix seconds.
    pub(crate) fetched_at: u64,
}

impl Meta {
    /// A stamp from the future means the clock moved back, and is not
    /// trusted.
    pub(crate) fn is_fresh(&self, now: u64, max_age: Duration) -> bool {
        self.fetched_at <= now && now - self.fetched_at < max_age.as_secs()
    }
}

json_decode_struct!(impl<'de> Meta, "Meta", {
    etag: default => "etag",
    last_modified: default => "last_modified",
    fetched_at: default => "fetched_at",
});

impl Encode for Meta {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            if let Some(etag) = &self.etag {
                object.field_name(json_field!("etag"), etag);
            }
            if let Some(modified) = &self.last_modified {
                object.field_name(json_field!("last_modified"), modified);
            }
            object.field_name(json_field!("fetched_at"), &self.fetched_at);
        });
    }
}

struct Ignored;
impl<'de> Decode<'de> for Ignored {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        reader.skip()?;
        Ok(Self)
    }
}

pub(crate) fn validate_ignored(bytes: &[u8]) -> Result<(), String> {
    json::decode_slice::<Ignored>(bytes)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

struct PackDatesFile {
    packs: Vec<PackRow>,
}

json_decode_struct!(impl<'de> PackDatesFile, "PackDatesFile", {
    packs: required => "packs",
});

/// `[id, uploaded, released]`; later fields are ignored.
struct PackRow(u64, u32, u32);

impl<'de> Decode<'de> for PackRow {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        const EXPECTED: &str = "[pack id, uploaded, released]";
        reader.sequence(EXPECTED, |row| {
            let id = row
                .next_element_with(|reader| reader.read_u64())?
                .ok_or_else(|| row.invalid_length(0, EXPECTED))?;
            let uploaded = row
                .next_element_with(|reader| reader.read_u32())?
                .ok_or_else(|| row.invalid_length(1, EXPECTED))?;
            let released = row
                .next_element_with(|reader| reader.read_u32())?
                .ok_or_else(|| row.invalid_length(2, EXPECTED))?;
            while let Some(()) = row.next_element_with(|reader| reader.skip())? {}
            Ok(Self(id, uploaded, released))
        })
    }
}

// Real catalogue dates cluster in a narrow Gregorian range. A month-start
// lookup avoids repeating civil-date divisions for every row, including
// the year-only releases. Invalid/outlying inputs retain the exact original
// Date.UTC-compatible arithmetic (and valid month/day overflow is preserved).
const FIRST_YEAR: u32 = 1900;
const YEAR_COUNT: usize = 201;
const MONTH_STARTS: [[i32; 12]; YEAR_COUNT] = {
    let mut starts = [[0; 12]; YEAR_COUNT];
    let mut day = -25_567; // 1900-01-01, days relative to 1970-01-01.
    let mut i = 0;
    while i < YEAR_COUNT {
        let year = FIRST_YEAR + i as u32;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let lengths = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        let mut month = 0;
        while month < 12 {
            starts[i][month] = day;
            day += lengths[month];
            month += 1;
        }
        i += 1;
    }
    starts
};

#[inline]
fn catalogue_day(date: u32) -> i64 {
    if date < 10_000 {
        if let Some(months) = MONTH_STARTS.get(date.wrapping_sub(FIRST_YEAR) as usize) {
            return i64::from(months[0]);
        }
    } else {
        let year = date / 10_000;
        let month = date / 100 % 100;
        if let Some(months) = MONTH_STARTS.get(year.wrapping_sub(FIRST_YEAR) as usize)
            && let Some(start) = months.get(month.wrapping_sub(1) as usize)
        {
            return i64::from(*start) + i64::from(date % 100) - 1;
        }
    }
    day_number(date)
}

/// `pack-dates.json`: `{"packs": [[id, uploaded, released], ...]}`, and the
/// bulk days counted from it as relay `weekly()` counts them -- every row,
/// its dates as written.
pub(crate) fn parse_pack_dates(bytes: &[u8]) -> Result<PackDates, String> {
    let file: PackDatesFile = json::decode_slice(bytes).map_err(|error| error.to_string())?;
    if file.packs.is_empty() {
        return Err("it lists no packs".to_owned());
    }
    let mut packs = HashMap::with_capacity(file.packs.len());
    // Upload day -> (packs itgdb dates, of them over a year old by then).
    let mut tally: HashMap<u32, (u32, u32)> = HashMap::new();
    for PackRow(id, uploaded, released) in file.packs {
        packs.insert(id, (uploaded, released));
        if uploaded == 0 || released == 0 {
            continue;
        }
        let day = tally.entry(uploaded).or_default();
        day.0 += 1;
        if catalogue_day(uploaded) - catalogue_day(released) > YEAR_DAYS {
            day.1 += 1;
        }
    }
    let bulk = tally
        .into_iter()
        .filter(|&(_, (dated, old))| dated >= 2 && old * 2 >= dated)
        .map(|(day, _)| day)
        .collect();
    Ok(PackDates { packs, bulk })
}

struct ChartFirstsFile {
    charts: Vec<ChartRow>,
}

json_decode_struct!(impl<'de> ChartFirstsFile, "ChartFirstsFile", {
    charts: required => "charts",
});

/// `["key", pack id, pack id, ...]`.
struct ChartRow(String, Vec<u64>);

impl<'de> Decode<'de> for ChartRow {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        const EXPECTED: &str = "[key, pack id, ...]";
        reader.sequence(EXPECTED, |row| {
            let key = row
                .next_element()?
                .ok_or_else(|| row.invalid_length(0, EXPECTED))?;
            let mut packs = Vec::new();
            while let Some(id) = row.next_element_with(|reader| reader.read_u64())? {
                packs.push(id);
            }
            Ok(Self(key, packs))
        })
    }
}

/// `chart-firsts.json`: `{"charts": [["key", id, ...], ...]}`. A key listed
/// twice keeps its last row, as the relay's map does.
pub(crate) fn parse_chart_firsts(bytes: &[u8]) -> Result<ChartFirsts, String> {
    let file: ChartFirstsFile = json::decode_slice(bytes).map_err(|error| error.to_string())?;
    if file.charts.is_empty() {
        return Err("it lists no charts".to_owned());
    }
    let charts = file
        .charts
        .into_iter()
        .map(|ChartRow(key, packs)| (key, packs))
        .collect();
    Ok(ChartFirsts { charts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_table_matches_civil_arithmetic_including_overflow_days() {
        for year in FIRST_YEAR..FIRST_YEAR + YEAR_COUNT as u32 {
            for month in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 99] {
                for day in 0..=99 {
                    let date = year * 10_000 + month * 100 + day;
                    assert_eq!(catalogue_day(date), day_number(date), "{date}");
                }
            }
        }
        for year in 0..10_000 {
            assert_eq!(catalogue_day(year), day_number(year));
        }
        for date in [u32::MAX, 18991231, 21010101, 99999999, 10000, 19700101] {
            assert_eq!(catalogue_day(date), day_number(date));
        }
    }
}
