//! Native JSON representation of Simply Love and legacy ITL profile files.
use deadlib_serialize::{
    json::{Decode, DecodeResult, Encode, Reader, Writer},
    json_decode_struct, json_field,
};
type FastHashMap<K, V> = deadlib_collection::HashMap<K, V, deadlib_hash::RandomFxBuildHasher>;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ItlFileData {
    pub path_map: FastHashMap<String, String>,
    pub hash_map: FastHashMap<String, ItlHashEntry>,
    pub points: Vec<u32>,
    pub points_single: Vec<u32>,
    pub points_double: Vec<u32>,
    pub unlock_folders: FastHashMap<String, bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItlHashEntry {
    pub judgments: ItlJudgments,
    pub ex: u32,
    pub clear_type: u8,
    pub points: u32,
    pub used_cmod: bool,
    pub date: String,
    pub no_cmod: bool,
    pub passing_points: u32,
    pub max_scoring_points: u32,
    pub max_points: u32,
    pub rank: Option<u32>,
    pub steps_type: String,
    pub passes: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItlJudgments {
    pub w0: u32,
    pub w1: u32,
    pub w2: u32,
    pub w3: u32,
    pub w4: u32,
    pub w5: u32,
    pub miss: u32,
    pub total_steps: u32,
    pub holds: u32,
    pub total_holds: u32,
    pub mines: u32,
    pub total_mines: u32,
    pub rolls: u32,
    pub total_rolls: u32,
}

// The native codec is dependency-free. Keep the application's chosen
// native tables at the schema boundary instead of converting through
// an intermediate standard map.
fn decode_map<'a, V: Decode<'a>, const UTF8: bool>(
    reader: &mut Reader<'a, UTF8>,
) -> DecodeResult<FastHashMap<String, V>> {
    reader.object("a map", |object| {
        let mut map = FastHashMap::new();
        while let Some(key) = object.next_owned_key()? {
            map.insert(key, object.value()?);
        }
        Ok(map)
    })
}

struct MapRef<'a, V>(&'a FastHashMap<String, V>);
impl<V: Encode> Encode for MapRef<'_, V> {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            for (key, value) in self.0 {
                object.field(key, value);
            }
        });
    }
}

fn decode_itl_ex<'a, const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<u32> {
    let raw = reader.read::<Option<f64>>()?.unwrap_or(0.0);
    if !raw.is_finite() || raw <= 0.0 {
        return Ok(0);
    }
    let scaled = if raw <= 100.0001 { raw * 100.0 } else { raw };
    Ok(scaled.round().clamp(0.0, 10_000.0) as u32)
}

json_decode_struct!(impl<'a> ItlFileData, "ItlFileData", {
    path_map: default => "pathMap" with decode_map,
    hash_map: default => "hashMap" with decode_map,
    points: default => "points",
    points_single: default => "pointsSingle",
    points_double: default => "pointsDouble",
    unlock_folders: default => "unlockFolders" with decode_map,
});

impl Encode for ItlFileData {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("pathMap"), &MapRef(&self.path_map));
            object.field_name(json_field!("hashMap"), &MapRef(&self.hash_map));
            object.field_name(json_field!("points"), &self.points);
            object.field_name(json_field!("pointsSingle"), &self.points_single);
            object.field_name(json_field!("pointsDouble"), &self.points_double);
            object.field_name(json_field!("unlockFolders"), &MapRef(&self.unlock_folders));
        });
    }
}

json_decode_struct!(impl<'a> ItlHashEntry, "ItlHashEntry", {
    judgments: default => "judgments",
    ex: default => "ex" with decode_itl_ex,
    clear_type: default => "clearType",
    points: default => "points",
    used_cmod: default => "usedCmod",
    date: default => "date",
    no_cmod: default => "noCmod",
    passing_points: default => "passingPoints",
    max_scoring_points: default => "maxScoringPoints",
    max_points: default => "maxPoints",
    rank: default => "rank",
    steps_type: default => "stepsType",
    passes: default => "passes",
});

impl Encode for ItlHashEntry {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("judgments"), &self.judgments);
            object.field_name(json_field!("ex"), &self.ex);
            object.field_name(json_field!("clearType"), &self.clear_type);
            object.field_name(json_field!("points"), &self.points);
            object.field_name(json_field!("usedCmod"), &self.used_cmod);
            object.field_name(json_field!("date"), &self.date);
            object.field_name(json_field!("noCmod"), &self.no_cmod);
            object.field_name(json_field!("passingPoints"), &self.passing_points);
            object.field_name(json_field!("maxScoringPoints"), &self.max_scoring_points);
            object.field_name(json_field!("maxPoints"), &self.max_points);
            object.field_name(json_field!("rank"), &self.rank);
            object.field_name(json_field!("stepsType"), &self.steps_type);
            object.field_name(json_field!("passes"), &self.passes);
        });
    }
}

json_decode_struct!(impl<'a> ItlJudgments, "ItlJudgments", {
    w0: default => "W0",
    w1: default => "W1",
    w2: default => "W2",
    w3: default => "W3",
    w4: default => "W4",
    w5: default => "W5",
    miss: default => "Miss",
    total_steps: default => "totalSteps",
    holds: default => "Holds",
    total_holds: default => "totalHolds",
    mines: default => "Mines",
    total_mines: default => "totalMines",
    rolls: default => "Rolls",
    total_rolls: default => "totalRolls",
});

impl Encode for ItlJudgments {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("W0"), &self.w0);
            object.field_name(json_field!("W1"), &self.w1);
            object.field_name(json_field!("W2"), &self.w2);
            object.field_name(json_field!("W3"), &self.w3);
            object.field_name(json_field!("W4"), &self.w4);
            object.field_name(json_field!("W5"), &self.w5);
            object.field_name(json_field!("Miss"), &self.miss);
            object.field_name(json_field!("totalSteps"), &self.total_steps);
            object.field_name(json_field!("Holds"), &self.holds);
            object.field_name(json_field!("totalHolds"), &self.total_holds);
            object.field_name(json_field!("Mines"), &self.mines);
            object.field_name(json_field!("totalMines"), &self.total_mines);
            object.field_name(json_field!("Rolls"), &self.rolls);
            object.field_name(json_field!("totalRolls"), &self.total_rolls);
        });
    }
}
