//! The actual Rip Packs chart and author readers compared with their preceding Serde definitions.
#![cfg(feature = "native")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-online/src/rip_packs/authors/wire.rs"]
mod authors;
#[path = "../../../crates/deadsync-online/src/rip_packs/pages/wire.rs"]
mod pages;
mod rip_packs {
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct RipAuthor {
        pub name: String,
        pub popular: u32,
    }
}

mod old_pages {
    /// What SMO says about one chart. The site's own parse of the simfile, so
    /// for a `.sm` the author is the chart's description field, as StepMania
    /// reads it.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub(crate) struct ChartFacts {
        /// May be empty: plenty of charts credit nobody.
        pub author: String,
        pub meter: u32,
        pub difficulty: String,
        pub charttype: String,
        /// The site's hash of the chart's notes, the same in every pack that
        /// carries it.
        pub chart_key: String,
        /// How long the song plays, as the site measured it.
        pub length_ms: Option<u32>,
        /// How many measures the chart's notes run to.
        pub measures: Option<u32>,
        /// Written for a keyboard: hands, or jumpstream at a keyboard's pace
        /// ([`Shape::keyboard`]). False when the notes cannot be read.
        pub keyboard: bool,
    }

    /// The fields a rip reads. The rest -- the notes above all, `chartdata` --
    /// is skipped over unread.
    #[derive(serde::Deserialize)]
    struct ChartBody {
        #[serde(default)]
        author: Option<String>,
        #[serde(default)]
        meter: Option<serde_json::Value>,
        #[serde(default)]
        difficulty: Option<String>,
        #[serde(default)]
        charttype: Option<String>,
        #[serde(default)]
        chart_key: Option<String>,
    }

    pub(crate) fn parse_chart(body: &str) -> Result<ChartFacts, String> {
        let chart: ChartBody =
            serde_json::from_str(body).map_err(|error| format!("chart response: {error}"))?;
        let meter = match chart.meter {
            Some(serde_json::Value::Number(number)) => number
                .as_u64()
                .and_then(|meter| u32::try_from(meter).ok())
                .unwrap_or(0),
            Some(serde_json::Value::String(text)) => text.trim().parse().unwrap_or(0),
            _ => 0,
        };
        let (length_ms, measures) = lengths(body);
        let keyboard = keyboard(body);
        Ok(ChartFacts {
            author: chart.author.unwrap_or_default().trim().to_owned(),
            meter,
            difficulty: chart.difficulty.unwrap_or_default(),
            charttype: chart.charttype.unwrap_or_default(),
            chart_key: chart.chart_key.unwrap_or_default(),
            length_ms,
            measures,
            keyboard,
        })
    }

    /// The song's length and the chart's, for the tempo a card colours its BPM
    /// by. Read apart from what the rip decides on: a reply that has these in
    /// some other shape loses only the colour's average, never the song.
    #[derive(serde::Deserialize)]
    struct Lengths {
        #[serde(default)]
        song: Option<SongLength>,
        /// The notes, one entry a measure, each read only to be counted.
        #[serde(default)]
        chartdata: Option<Vec<serde::de::IgnoredAny>>,
    }

    #[derive(serde::Deserialize)]
    struct SongLength {
        /// Seconds.
        #[serde(default)]
        length: Option<f64>,
    }

    fn lengths(body: &str) -> (Option<u32>, Option<u32>) {
        let Ok(lengths) = serde_json::from_str::<Lengths>(body) else {
            return (None, None);
        };
        let length_ms = lengths
            .song
            .and_then(|song| song.length)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0 && *seconds < 86_400.0)
            .map(|seconds| (seconds * 1000.0).round() as u32);
        let measures = lengths
            .chartdata
            .map(|measures| u32::try_from(measures.len()).unwrap_or(u32::MAX))
            .filter(|measures| *measures > 0);
        (length_ms, measures)
    }

    /// What a chart's rows hold: how many have a note in them, how many of those
    /// are jumps (two at once) and hands (three or more), and the notes in all.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Shape {
        rows: u32,
        jumps: u32,
        hands: u32,
        notes: u32,
    }

    /// Hands in one row in twenty or more: of 70 pad charts from stamina, tech
    /// and tournament packs none had more than 3%, where chordjack, Etterna and
    /// osu!mania charts run 7 to 75%. Or jumps in nearly half the rows at seven
    /// notes a second or more, a keyboard jumpstream, where pad charts had at
    /// most 26%. The relay judges a chart the same way.
    const HANDS_SHARE: f64 = 0.05;
    const JUMPS_SHARE: f64 = 0.45;
    const JUMPS_NPS: f64 = 7.0;

    impl Shape {
        /// A tap, a hold's head or a roll's head is a note.
        fn of(rows: &[Vec<String>]) -> Self {
            let mut shape = Self::default();
            for row in rows {
                let notes = row
                    .iter()
                    .filter(|cell| matches!(cell.as_str(), "1" | "2" | "4"))
                    .count();
                let notes = u32::try_from(notes).unwrap_or(u32::MAX);
                if notes == 0 {
                    continue;
                }
                shape.rows = shape.rows.saturating_add(1);
                shape.notes = shape.notes.saturating_add(notes);
                match notes {
                    2 => shape.jumps = shape.jumps.saturating_add(1),
                    3.. => shape.hands = shape.hands.saturating_add(1),
                    _ => {}
                }
            }
            shape
        }

        /// Whether the chart is written for a keyboard, at `nps` notes a second
        /// as the site averages them.
        fn keyboard(self, nps: Option<f64>) -> bool {
            if self.rows == 0 {
                return false;
            }
            let share = |n: u32| f64::from(n) / f64::from(self.rows);
            share(self.hands) >= HANDS_SHARE
                || (share(self.jumps) >= JUMPS_SHARE && nps.is_some_and(|nps| nps >= JUMPS_NPS))
        }
    }

    /// The notes, read apart from the rest as [`Lengths`] is: a reply that has
    /// them in some other shape costs only this check, never the song.
    #[derive(serde::Deserialize)]
    struct Notes {
        chartdata: Vec<Measure>,
        #[serde(default)]
        npsavg: Option<serde_json::Value>,
    }

    /// A measure as the site sends it: its index, then its rows, a cell a column.
    #[derive(serde::Deserialize)]
    struct Measure(serde::de::IgnoredAny, Vec<Vec<String>>);

    fn keyboard(body: &str) -> bool {
        let Ok(notes) = serde_json::from_str::<Notes>(body) else {
            return false;
        };
        let mut shape = Shape::default();
        for Measure(_, rows) in &notes.chartdata {
            let measure = Shape::of(rows);
            shape.rows = shape.rows.saturating_add(measure.rows);
            shape.jumps = shape.jumps.saturating_add(measure.jumps);
            shape.hands = shape.hands.saturating_add(measure.hands);
            shape.notes = shape.notes.saturating_add(measure.notes);
        }
        shape.keyboard(notes.npsavg.as_ref().and_then(serde_json::Value::as_f64))
    }
}

mod old_authors {
    use serde::Deserialize;
    use std::collections::HashSet;
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct RipAuthor {
        pub name: String,
        pub popular: u32,
    }
    /// `authors.json`. Only what the picker shows is read; the rest (`packs`,
    /// `score`, `last`, and the header's counts) is the site's working.
    #[derive(Deserialize)]
    struct AuthorsFile {
        authors: Vec<Entry>,
    }

    #[derive(Deserialize)]
    struct Entry {
        name: String,
        #[serde(default)]
        popular: u32,
    }

    /// The list as the file ranks it. Names are trimmed, and a blank one or one
    /// already listed (case aside, as a rip matches credits) is passed over. A
    /// file that names nobody is no list: lists turns it away rather than let
    /// it replace one that did.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Vec<RipAuthor>, String> {
        let file: AuthorsFile = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let mut seen = HashSet::with_capacity(file.authors.len());
        let authors: Vec<RipAuthor> = file
            .authors
            .into_iter()
            .filter_map(|entry| {
                let name = entry.name.trim();
                (!name.is_empty() && seen.insert(name.to_lowercase())).then(|| RipAuthor {
                    name: name.to_owned(),
                    popular: entry.popular,
                })
            })
            .collect();
        if authors.is_empty() {
            return Err("it names nobody".to_owned());
        }
        Ok(authors)
    }
}

const CHART: &str = r#"{"chart_id": 485676, "author": "Mad Matt", "npsgraph": "[0.0, 2.0, 7.5]", "npsavg": 10.4374978125, "npspeak": 19.000126, "meter": 21, "charttype": "dance-single", "difficulty": "Challenge", "taps": {"total": 1524, "taps": 1524, "jumps": 0, "holds": 9, "mines": 0, "hands": 0, "rolls": 0, "lifts": 0, "fakes": 0}, "chart_key": "X31013383114125e64aa270738ed05377c1dadd94", "song": {"id": 172169, "name": "Almighty Power of the Cosmos", "artist": "X Kirby", "bpm": "185", "length": 156.733994}, "chartdata": [[0, [["0", "0", "0", "0"], ["0", "0", "0", "0"], ["0", "0", "0", "0"], ["0", "0", "0", "0"]]]], "chartwidth": 128, "common_packs": [{"id": 328, "name": "Bearpocalypse 4 - Tiers", "size": 111076322}, {"id": 3799, "name": "Tachyon Epsilon", "size": 98598990}]}"#;

const AUTHORS: &str = r#"{
 "built": "2026-10-17",
 "since": "2024-10-17",
 "packs": 2545,
 "unread": 0,
 "authors": [
  {
   "name": "Zaia",
   "packs": 30,
   "popular": 14,
   "score": 500.33,
   "last": "2026-10-03"
  },
  {
   "name": "Exschwasion",
   "packs": 8,
   "popular": 8,
   "score": 378.25,
   "last": "2026-09-20"
  },
  {
   "name": "G. Rosewood",
   "packs": 8,
   "popular": 8,
   "score": 359.42,
   "last": "2026-10-02"
  },
  {
   "name": "aperson",
   "packs": 1,
   "popular": 0,
   "score": 1,
   "last": "2026-05-28"
  },
  {
   "name": "April YXL",
   "packs": 1,
   "popular": 0,
   "score": 1,
   "last": "2026-01-17"
  }
 ]
}
"#;

fn chart(body: &str) {
    assert_eq!(
        format!("{:?}", old_pages::parse_chart(body)),
        format!("{:?}", pages::parse_chart(body)),
        "{body:?}"
    );
}
fn author(body: &[u8]) {
    assert_eq!(
        format!("{:?}", old_authors::parse(body)),
        format!("{:?}", authors::parse(body)),
        "{:?}",
        String::from_utf8_lossy(body)
    );
}

#[test]
fn chart_schema_and_independent_fallbacks_match() {
    for end in 0..=CHART.len() {
        if CHART.is_char_boundary(end) {
            chart(&CHART[..end]);
        }
    }
    let mut bytes = CHART.as_bytes().to_vec();
    for i in 0..bytes.len() {
        let original = bytes[i];
        for byte in [b'"', b'\\', b',', b']', b'{', b'0', b'x', 0x01] {
            bytes[i] = byte;
            if let Ok(body) = std::str::from_utf8(&bytes) {
                chart(body);
            }
        }
        bytes[i] = original;
    }
    for body in [
        "{}",
        "[]",
        r#"[null,null,null,null,null]"#,
        r#"["X",12,"Hard","dance-single","X"]"#,
        r#"{"author":"a","author":"b"}"#,
        r#"{"song":{"length":84.5},"song":{"length":11},"chartdata":[[0,[["1","2","4"]]]]}"#,
        r#"{"song":{"length":84.5},"chartdata":[[0,[["1","2","4"]]]],"npsavg":8,"npsavg":9}"#,
        r#"{"chartdata":[[0,[]]],"chartdata":[[0,[["1","2","4"]]]],"song":{"length":2}}"#,
        r#"{"song":{"length":"bad"},"chartdata":[[0,[["1","2","4"]]]]}"#,
        r#"{"song":{"length":2},"chartdata":[[0,"1111"],[1,[]]]}"#,
        r#"{"song":{"length":1.5},"chartdata":[[0,[["1","2","4"]],null]]}"#,
        r#"{"chartdata":[[null,[["\u0031","2","4","0"]]]],"song":[23.456789]}"#,
        r#"{"chartdata":[[{},[["1","2","4"]]]],"npsavg":1e9999,"song":{"length":12}}"#,
        r#"{"chartdata":[[{},[["1","2","4"]]]],"npsavg":"\ud800","song":{"length":12}}"#,
        r#"{"chartdata":[[{},[["\ud800","1","2","4"]]]],"song":{"length":12}}"#,
        r#"{"song":{"length":1,"length":2},"chartdata":[[0,[["1","2","4"]]]]}"#,
        r#"{"chartdata":[[0,[["1",2,"4"]]]],"song":{"length":12}}"#,
        r#"{"chartdata":null,"song":{"length":12}}"#,
        r#"{"chartdata":{},"song":{"length":12}}"#,
        r#"{"chartdata":[[0,[["1","2","4"]]]],"meter":4294967296}"#,
        r#"{"meter":" 21 ","author":"  \u00e9  ","song":{"length":86400}}"#,
        r#"{"meter":1.0,"chartdata":[[0,[["1","2","4"]]]]}"#,
        r#"{"meter":1e1000}"#,
        r#"{"chartdata":[[0,[]]],"unknown":1e1000}"#,
    ] {
        chart(body);
    }
    for depth in [126, 127, 128, 256] {
        let ignored = format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
        chart(&format!(
            r#"{{"chartdata":[[{ignored},[["1","2","4"]]]],"song":{{"length":12}}}}"#
        ));
    }
}

#[test]
fn streamed_note_counts_match_generated_shapes() {
    // Exercise empty/multiple measures, all row densities, wrong-shaped cells,
    // and the exact hands/jumpstream/nps thresholds.
    let values = ["0", "1", "2", "3", "4", "M", "F", "", "11", "\u{e9}"];
    let mut seed = 0x3912_ab22_8991_abddu64;
    for sample in 0..400 {
        let mut measures = Vec::new();
        for m in 0..(sample % 7) {
            let mut rows = Vec::new();
            for _ in 0..(sample % 31) {
                let mut row = Vec::new();
                for _ in 0..(sample % 8) {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    row.push(values[(seed % values.len() as u64) as usize]);
                }
                rows.push(row);
            }
            measures.push(serde_json::json!([m, rows]));
        }
        let body = serde_json::json!({"chartdata":measures,"npsavg":([0.0,6.99,7.0,7.01,12.0][sample%5]),"author":" X ","song":{"length":sample as f64/10.0}});
        chart(&serde_json::to_string(&body).unwrap());
    }
}

#[test]
fn author_catalogue_matches_reference() {
    for end in 0..=AUTHORS.len() {
        author(&AUTHORS.as_bytes()[..end]);
    }
    let mut bytes = AUTHORS.as_bytes().to_vec();
    for i in 0..bytes.len() {
        let original = bytes[i];
        for byte in [b'"', b'\\', b',', b'0', b'{', 0xff] {
            bytes[i] = byte;
            author(&bytes);
        }
        bytes[i] = original;
    }
    for body in [
        "{}",
        r#"{"authors":[]}"#,
        r#"{"authors":[{"name":"  \u00c9 "},{"name":"\u00e9","popular":9},{"name":"\u0130"},{"name":"i\u0307"},{"name":"  "},{"name":"a","popular":0}]}"#,
        r#"{"authors":[{"name":"a","name":"b"}]}"#,
        r#"{"authors":[{"name":"a","popular":null}]}"#,
        r#"{"authors":[{"name":"a","extra":1e9999}]}"#,
        r#"[[["a",3],["b"]]]"#,
    ] {
        author(body.as_bytes());
    }
}
