use deadlib_serialize::{
    json::{self, Decode, DecodeResult, Reader, Value},
    json_decode_struct,
};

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

// The first (required) view. Preserve its diagnostics independently from the
// optional length and keyboard views when the service sends an unusual shape.
struct ChartBody {
    author: Option<String>,
    meter: Option<Value>,
    difficulty: Option<String>,
    charttype: Option<String>,
    chart_key: Option<String>,
}

json_decode_struct!(impl<'de> ChartBody, "ChartBody", {
    author: default => "author",
    meter: default => "meter",
    difficulty: default => "difficulty",
    charttype: default => "charttype",
    chart_key: default => "chart_key",
});

struct SongLength {
    length: Option<f64>,
}

json_decode_struct!(impl<'de> SongLength, "SongLength", {
    length: default => "length",
});

/// Count measures without materializing the skipped values, accepting the
/// same arbitrary measure shapes as the old `Vec<IgnoredAny>`.
struct MeasureCount(u32);

impl<'de> Decode<'de> for MeasureCount {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        reader.sequence("a sequence", |array| {
            let mut count = 0u32;
            while let Some(()) = array.next_element_with(|reader| reader.skip())? {
                count = count.saturating_add(1);
            }
            Ok(Self(count))
        })
    }
}

struct Lengths {
    song: Option<SongLength>,
    chartdata: Option<MeasureCount>,
}

json_decode_struct!(impl<'de> Lengths, "Lengths", {
    song: default => "song",
    chartdata: default => "chartdata",
});

fn length_ms(song: Option<SongLength>) -> Option<u32> {
    song.and_then(|song| song.length)
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0 && *seconds < 86_400.0)
        .map(|seconds| (seconds * 1000.0).round() as u32)
}

fn lengths(body: &str) -> (Option<u32>, Option<u32>) {
    let Ok(lengths) = json::decode_str::<Lengths>(body) else {
        return (None, None);
    };
    (
        length_ms(lengths.song),
        lengths
            .chartdata
            .map(|count| count.0)
            .filter(|&count| count > 0),
    )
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

// These thresholds and rounding are the relay's existing keyboard rule.
const HANDS_SHARE: f64 = 0.05;
const JUMPS_SHARE: f64 = 0.45;
const JUMPS_NPS: f64 = 7.0;

impl Shape {
    #[inline]
    fn add_row(&mut self, notes: u32) {
        if notes == 0 {
            return;
        }
        self.rows = self.rows.saturating_add(1);
        self.notes = self.notes.saturating_add(notes);
        match notes {
            2 => self.jumps = self.jumps.saturating_add(1),
            3.. => self.hands = self.hands.saturating_add(1),
            _ => {}
        }
    }

    #[inline]
    fn include(&mut self, other: Self) {
        self.rows = self.rows.saturating_add(other.rows);
        self.notes = self.notes.saturating_add(other.notes);
        self.jumps = self.jumps.saturating_add(other.jumps);
        self.hands = self.hands.saturating_add(other.hands);
    }

    fn keyboard(self, nps: Option<f64>) -> bool {
        if self.rows == 0 {
            return false;
        }
        let share = |n: u32| f64::from(n) / f64::from(self.rows);
        share(self.hands) >= HANDS_SHARE
            || (share(self.jumps) >= JUMPS_SHARE && nps.is_some_and(|nps| nps >= JUMPS_NPS))
    }
}

// The original tuple schema was [IgnoredAny, Vec<Vec<String>>]. Consume and
// validate every row/cell and fold its counts in place; never allocate a note
// string or a temporary row/measure vector for ordinary one-character cells.
fn read_measure<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<Shape> {
    reader.sequence("tuple struct Measure", |measure| {
        if measure.next_element_with(|reader| reader.skip())?.is_none() {
            return Err(measure.invalid_length(0, "tuple struct Measure with 2 elements"));
        }
        measure
            .next_element_with(read_rows)?
            .ok_or_else(|| measure.invalid_length(1, "tuple struct Measure with 2 elements"))
    })
}

fn read_rows<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<Shape> {
    reader.sequence("a sequence", |rows| {
        let mut shape = Shape::default();
        while let Some(notes) = rows.next_element_with(read_row)? {
            shape.add_row(notes);
        }
        Ok(shape)
    })
}

fn read_row<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<u32> {
    reader.sequence("a sequence", |cells| {
        let mut count = 0u32;
        while let Some(note) = cells.next_element_with(|reader| {
            let cell = reader.string()?;
            Ok(matches!(cell.as_ref(), "1" | "2" | "4"))
        })? {
            count = count.saturating_add(u32::from(note));
        }
        Ok(count)
    })
}

#[derive(Default)]
struct ChartData {
    measures: u32,
    shape: Shape,
}

impl<'de> Decode<'de> for ChartData {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        reader.sequence("a sequence", |measures| {
            let mut result = Self::default();
            while let Some(measure) = measures.next_element_with(read_measure)? {
                result.measures = result.measures.saturating_add(1);
                result.shape.include(measure);
            }
            Ok(result)
        })
    }
}

struct Notes {
    chartdata: ChartData,
    npsavg: Option<Value>,
}

json_decode_struct!(impl<'de> Notes, "Notes", {
    chartdata: required => "chartdata",
    npsavg: default => "npsavg",
});

fn keyboard(body: &str) -> bool {
    let Ok(notes) = json::decode_str::<Notes>(body) else {
        return false;
    };
    notes
        .chartdata
        .shape
        .keyboard(notes.npsavg.as_ref().and_then(Value::as_f64))
}

// The object form can read all three views in one traversal. Only a failed
// optional value is retried as a more permissive shape; the main chart is
// never rejected by the optional views. The positional form still needs
// three independent schemas because their field orders differ.
struct Combined(ChartFacts);

#[inline]
fn read_optional_view<'de, T: Decode<'de>, const UTF8: bool>(
    reader: &mut Reader<'de, UTF8>,
) -> DecodeResult<Option<T>> {
    let parsed = reader.attempt(T::decode::<UTF8>);
    if parsed.is_none() {
        reader.skip()?;
    }
    Ok(parsed)
}

#[derive(Default)]
struct DataViews {
    measures: Option<u32>,
    shape: Option<Shape>,
    length_valid: bool,
}

fn read_data_views<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<DataViews> {
    // Ordinary note arrays are visited exactly once. The old length view
    // counts even arbitrary measures, so retry a failed notes view as a
    // count-only array. A null value belongs only to the length view.
    if let Some(data) = reader.attempt(|reader| reader.read::<Option<ChartData>>()) {
        return Ok(DataViews {
            measures: data.as_ref().map(|data| data.measures).filter(|&n| n > 0),
            shape: data.map(|data| data.shape),
            length_valid: true,
        });
    }
    if let Some(count) = reader.attempt(|reader| reader.read::<Option<MeasureCount>>()) {
        return Ok(DataViews {
            measures: count.map(|count| count.0).filter(|&n| n > 0),
            shape: None,
            length_valid: true,
        });
    }
    reader.skip()?;
    Ok(DataViews::default())
}

impl<'de> Decode<'de> for Combined {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        reader.object("struct ChartBody", |object| {
            let (mut author, mut meter, mut difficulty, mut charttype, mut chart_key) =
                (None, None, None, None, None);
            let mut song = None;
            let mut data = None;
            let mut npsavg = None;
            let (mut song_seen, mut nps_seen) = (false, false);
            let (mut lengths_valid, mut notes_valid) = (true, true);
            while let Some(key) = object.next_key()? {
                macro_rules! field {
                    ($slot:ident, $wire:literal) => {{
                        if $slot.is_some() {
                            return Err(object.duplicate_field($wire));
                        }
                        $slot = Some(object.value()?);
                    }};
                }
                match key.as_ref() {
                    "author" => field!(author, "author"),
                    "meter" => field!(meter, "meter"),
                    "difficulty" => field!(difficulty, "difficulty"),
                    "charttype" => field!(charttype, "charttype"),
                    "chart_key" => field!(chart_key, "chart_key"),
                    "song" => {
                        if song_seen {
                            lengths_valid = false;
                            object.skip_value()?;
                        } else {
                            song_seen = true;
                            match object
                                .value_with(read_optional_view::<Option<SongLength>, UTF8>)?
                            {
                                Some(value) => song = value,
                                None => lengths_valid = false,
                            }
                        }
                    }
                    "chartdata" => {
                        if data.is_some() {
                            lengths_valid = false;
                            notes_valid = false;
                            object.skip_value()?;
                        } else {
                            data = Some(object.value_with(read_data_views)?);
                        }
                    }
                    "npsavg" => {
                        if nps_seen {
                            notes_valid = false;
                            object.skip_value()?;
                        } else {
                            nps_seen = true;
                            match object.value_with(read_optional_view::<Option<Value>, UTF8>)? {
                                Some(value) => npsavg = value,
                                None => notes_valid = false,
                            }
                        }
                    }
                    _ => object.skip_value()?,
                }
            }
            let data = data.unwrap_or(DataViews {
                length_valid: true,
                ..DataViews::default()
            });
            lengths_valid &= data.length_valid;
            let keyboard = notes_valid
                && data
                    .shape
                    .is_some_and(|shape| shape.keyboard(npsavg.as_ref().and_then(Value::as_f64)));
            Ok(Self(finish(
                ChartBody {
                    author: author.unwrap_or_default(),
                    meter: meter.unwrap_or_default(),
                    difficulty: difficulty.unwrap_or_default(),
                    charttype: charttype.unwrap_or_default(),
                    chart_key: chart_key.unwrap_or_default(),
                },
                if lengths_valid { length_ms(song) } else { None },
                if lengths_valid { data.measures } else { None },
                keyboard,
            )))
        })
    }
}

fn finish(
    chart: ChartBody,
    length_ms: Option<u32>,
    measures: Option<u32>,
    keyboard: bool,
) -> ChartFacts {
    let meter = match chart.meter {
        Some(Value::Number(number)) => number
            .as_u64()
            .and_then(|meter| u32::try_from(meter).ok())
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse().unwrap_or(0),
        _ => 0,
    };
    let author = chart.author.unwrap_or_default();
    let trimmed = author.trim();
    let author = if trimmed.len() == author.len() {
        author
    } else {
        trimmed.to_owned()
    };
    ChartFacts {
        author,
        meter,
        difficulty: chart.difficulty.unwrap_or_default(),
        charttype: chart.charttype.unwrap_or_default(),
        chart_key: chart.chart_key.unwrap_or_default(),
        length_ms,
        measures,
        keyboard,
    }
}

pub(crate) fn parse_chart(body: &str) -> Result<ChartFacts, String> {
    if body
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .starts_with('{')
    {
        json::decode_str::<Combined>(body)
            .map(|combined| combined.0)
            .map_err(|error| format!("chart response: {error}"))
    } else {
        parse_independent(body)
    }
}

#[cold]
fn parse_independent(body: &str) -> Result<ChartFacts, String> {
    let chart: ChartBody =
        json::decode_str(body).map_err(|error| format!("chart response: {error}"))?;
    let (length_ms, measures) = lengths(body);
    Ok(finish(chart, length_ms, measures, keyboard(body)))
}
