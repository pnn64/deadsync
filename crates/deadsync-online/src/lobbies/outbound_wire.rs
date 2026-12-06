//! Native lobby message writers. The temporary ordered-Value adapter keeps
//! legacy/custom state hooks intact; local state is encoded directly.
use super::{LobbyMachineWire, LobbySongInfo};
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
    let Some(fields) = machine.as_object() else {
        return 128;
    };
    let mut values = fields.values();
    let first = values.next().is_some_and(Value::is_object);
    let second = values.next().is_some_and(Value::is_object);
    128 + (usize::from(first) + usize::from(second)) * 384
}

// The legacy machine hook only needs compact JSON. Keep it on a direct
// recursive append path without the general pretty-capable visitor state.
fn append_compact_machine_value(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(value) => {
            if let Some(value) = value.as_u64() {
                json::append(out, &value);
            } else if let Some(value) = value.as_i64() {
                json::append(out, &value);
            } else {
                json::append(out, &value.as_f64().expect("finite JSON number"));
            }
        }
        Value::String(value) => json::append_string(out, value),
        Value::Array(values) => {
            out.push('[');
            if let Some((first, rest)) = values.split_first() {
                append_compact_machine_value(out, first);
                for value in rest {
                    out.push(',');
                    append_compact_machine_value(out, value);
                }
            }
            out.push(']');
        }
        Value::Object(values) => {
            out.push('{');
            let mut entries = values.iter();
            if let Some((key, value)) = entries.next() {
                json::append_string(out, key);
                out.push(':');
                append_compact_machine_value(out, value);
                for (key, value) in entries {
                    out.push(',');
                    json::append_string(out, key);
                    out.push(':');
                    append_compact_machine_value(out, value);
                }
            }
            out.push('}');
        }
    }
}

impl LobbyMachineWire for Value {
    #[inline(always)]
    fn append_machine_json(&self, out: &mut String) {
        append_compact_machine_value(out, self);
    }
    #[inline(always)]
    fn machine_json_capacity(&self) -> usize {
        machine_capacity(self)
    }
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
pub fn create_lobby_text(machine: &(impl LobbyMachineWire + ?Sized), password: &str) -> String {
    let mut out = String::with_capacity(machine.machine_json_capacity() + password.len());
    out.push_str(r#"{"event":"createLobby","data":{"machine":"#);
    machine.append_machine_json(&mut out);
    out.push_str(r#","password":"#);
    json::append_string(&mut out, password);
    out.push_str("}}");
    out
}

#[must_use]
pub fn join_lobby_text(
    machine: &(impl LobbyMachineWire + ?Sized),
    code: &str,
    password: &str,
) -> String {
    let mut out =
        String::with_capacity(machine.machine_json_capacity() + code.len() + password.len());
    out.push_str(r#"{"event":"joinLobby","data":{"machine":"#);
    machine.append_machine_json(&mut out);
    out.push_str(r#","code":"#);
    json::append_string(&mut out, code);
    out.push_str(r#","password":"#);
    json::append_string(&mut out, password);
    out.push_str("}}");
    out
}

#[must_use]
pub fn update_machine_text(machine: &(impl LobbyMachineWire + ?Sized)) -> String {
    let mut out = String::with_capacity(machine.machine_json_capacity());
    out.push_str(r#"{"event":"updateMachine","data":{"machine":"#);
    machine.append_machine_json(&mut out);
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
pub fn machine_state_signature(
    joined_code: &str,
    machine_state: &(impl LobbyMachineWire + ?Sized),
) -> String {
    let mut out =
        String::with_capacity(joined_code.len() + 1 + machine_state.machine_json_capacity());
    append_signature(&mut out, joined_code, machine_state);
    out
}

#[inline]
fn append_signature(
    out: &mut String,
    joined_code: &str,
    machine_state: &(impl LobbyMachineWire + ?Sized),
) {
    out.push_str(joined_code);
    out.push('|');
    machine_state.append_machine_json(out);
}

#[derive(Debug, Default)]
pub(super) struct MachineStateSignatureCache {
    last: String,
    scratch: String,
    pub(super) has_last: bool,
}

impl MachineStateSignatureCache {
    pub(super) fn prepare(
        &mut self,
        joined_code: &str,
        machine_state: &(impl LobbyMachineWire + ?Sized),
    ) -> bool {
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
