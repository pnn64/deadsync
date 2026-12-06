//! Native lobby message writers. The temporary ordered-Value adapter keeps
//! the existing machine-state hooks intact until their payloads migrate.
use super::LobbySongInfo;
use deadlib_serialize::{
    json::{self, Encode, Number, Writer},
    json_field,
};
use serde_json::Value;

/// The existing app's Serde Value objects use insertion order. Borrow the
/// tree and emit it directly in that order, without copying or sorting keys.
struct OrderedValue<'a>(&'a Value);

impl Encode for OrderedValue<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        match self.0 {
            Value::Null => writer.null(),
            Value::Bool(value) => writer.boolean(*value),
            Value::Number(value) => {
                if let Some(value) = value.as_u64() {
                    writer.number(Number::from(value));
                } else if let Some(value) = value.as_i64() {
                    writer.number(Number::from(value));
                } else {
                    // Without arbitrary_precision, every remaining Number
                    // is a finite f64. Preserve the full float spelling.
                    writer.float64(value.as_f64().expect("finite JSON number"));
                }
            }
            Value::String(value) => writer.string(value),
            Value::Array(values) => writer.array(|array| {
                for value in values {
                    array.element(&OrderedValue(value));
                }
            }),
            Value::Object(values) => writer.object(|object| {
                for (key, value) in values {
                    object.field(key, &OrderedValue(value));
                }
            }),
        }
    }
}

#[derive(Debug)]
pub struct OutboundEnvelope<'a> {
    pub event: &'a str,
    pub data: &'a Value,
}

impl Encode for OutboundEnvelope<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("event"), self.event);
            object.field_name(json_field!("data"), &OrderedValue(self.data));
        });
    }
}

// Two local players with score/judgment fields can exceed 700 bytes.
// Estimate a bounded capacity from the first two object fields; custom
// hooks with arbitrary shapes simply grow the output when needed.
#[inline]
fn machine_capacity(machine: &Value) -> usize {
    128 + machine.as_object().map_or(0, |fields| {
        fields.values().take(2).filter(|v| v.is_object()).count() * 384
    })
}

#[must_use]
pub fn outbound_event_text(event: &str, data: &Value) -> String {
    let mut out = String::with_capacity(machine_capacity(data) + event.len());
    json::append(&mut out, &OutboundEnvelope { event, data });
    out
}

#[inline]
#[must_use]
pub fn search_lobby_text() -> String {
    r#"{"event":"searchLobby","data":{}}"#.to_owned()
}

#[inline]
#[must_use]
pub fn leave_lobby_text() -> String {
    r#"{"event":"leaveLobby","data":{}}"#.to_owned()
}

#[must_use]
pub fn create_lobby_text(machine: &Value, password: &str) -> String {
    let mut out = String::with_capacity(machine_capacity(machine) + password.len());
    out.push_str(r#"{"event":"createLobby","data":{"machine":"#);
    json::append(&mut out, &OrderedValue(machine));
    out.push_str(r#","password":"#);
    json::append_string(&mut out, password);
    out.push_str("}}");
    out
}

#[must_use]
pub fn join_lobby_text(machine: &Value, code: &str, password: &str) -> String {
    let mut out = String::with_capacity(machine_capacity(machine) + code.len() + password.len());
    out.push_str(r#"{"event":"joinLobby","data":{"machine":"#);
    json::append(&mut out, &OrderedValue(machine));
    out.push_str(r#","code":"#);
    json::append_string(&mut out, code);
    out.push_str(r#","password":"#);
    json::append_string(&mut out, password);
    out.push_str("}}");
    out
}

#[must_use]
pub fn update_machine_text(machine: &Value) -> String {
    let mut out = String::with_capacity(machine_capacity(machine));
    out.push_str(r#"{"event":"updateMachine","data":{"machine":"#);
    json::append(&mut out, &OrderedValue(machine));
    out.push_str("}}");
    out
}

struct SongInfo<'a>(&'a LobbySongInfo);
impl Encode for SongInfo<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        let song = self.0;
        writer.object(|object| {
            object.field_name(json_field!("songPath"), &song.song_path);
            object.field_name(json_field!("title"), &song.title);
            object.field_name(json_field!("artist"), &song.artist);
            // The preceding Value/typed writer widens the original f32.
            object.field_name(
                json_field!("songLength"),
                &song.song_length_seconds.map(f64::from),
            );
            object.field_name(json_field!("chartHash"), &song.chart_hash);
            object.field_name(json_field!("chartType"), &song.chart_type);
            object.field_name(json_field!("chartLabel"), &song.chart_label);
            object.field_name(json_field!("rate"), &song.rate.map(f64::from));
        });
    }
}

#[must_use]
pub fn select_song_text(song_info: &LobbySongInfo) -> String {
    let capacity = 256
        + song_info.song_path.len()
        + [
            &song_info.title,
            &song_info.artist,
            &song_info.chart_hash,
            &song_info.chart_type,
            &song_info.chart_label,
        ]
        .into_iter()
        .flatten()
        .map(String::len)
        .sum::<usize>();
    let mut out = String::with_capacity(capacity);
    out.push_str(r#"{"event":"selectSong","data":{"songInfo":"#);
    json::append(&mut out, &SongInfo(song_info));
    out.push_str("}}");
    out
}

#[must_use]
pub fn machine_state_signature(joined_code: &str, machine_state: &Value) -> String {
    let mut out = String::with_capacity(joined_code.len() + 1 + machine_capacity(machine_state));
    append_signature(&mut out, joined_code, machine_state);
    out
}

#[inline]
fn append_signature(out: &mut String, joined_code: &str, machine_state: &Value) {
    out.push_str(joined_code);
    out.push('|');
    json::append(out, &OrderedValue(machine_state));
}

#[derive(Debug, Default)]
pub(super) struct MachineStateSignatureCache {
    last: String,
    scratch: String,
    pub(super) has_last: bool,
}

impl MachineStateSignatureCache {
    pub(super) fn prepare(&mut self, joined_code: &str, machine_state: &Value) -> bool {
        self.scratch.clear();
        append_signature(&mut self.scratch, joined_code, machine_state);
        self.has_last && self.last == self.scratch
    }

    pub(super) fn commit_prepared(&mut self) {
        std::mem::swap(&mut self.last, &mut self.scratch);
        self.scratch.clear();
        self.has_last = true;
    }

    pub(super) fn invalidate(&mut self) {
        self.has_last = false;
        self.last.clear();
        self.scratch.clear();
    }
}
