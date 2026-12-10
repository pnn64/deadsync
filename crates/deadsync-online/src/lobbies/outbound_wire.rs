//! Native lobby message writers. Typed and arbitrary ordered payloads
//! share the same compact and pretty-capable codec.
use super::{LobbyMachineWire, LobbySongInfo};
use deadlib_serialize::{
    json::{self, Encode, OrderedValue, Writer},
    json_field,
};

#[derive(Debug)]
pub struct OutboundEnvelope<'a> {
    pub event: &'a str,
    pub data: &'a OrderedValue<'a>,
}

impl Encode for OutboundEnvelope<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("event"), self.event);
            object.field_name(json_field!("data"), self.data);
        });
    }
}

// Keep the original capacity for scalar/array payloads. For objects,
// account for the first two player fields, long strings in those slots,
// and a bounded estimate for additional fields.
#[inline]
fn machine_capacity(machine: &OrderedValue<'_>) -> usize {
    let OrderedValue::Object(fields) = machine else {
        return 128;
    };
    let Some((_, first)) = fields.first() else {
        return 128;
    };
    let first = field_capacity(first);
    let second = fields.get(1).map_or(0, |(_, value)| field_capacity(value));
    128 + first + second + fields.len().saturating_sub(2).min(2730) * 24
}

#[inline]
fn field_capacity(value: &OrderedValue<'_>) -> usize {
    match value {
        OrderedValue::Object(_) => 384,
        OrderedValue::String(text) if text.len() > 128 => text.len().min(32768) * 2,
        _ => 0,
    }
}

impl LobbyMachineWire for OrderedValue<'_> {
    #[inline(always)]
    fn append_machine_json(&self, out: &mut String) {
        json::append(out, self);
    }
    #[inline(always)]
    fn machine_json_capacity(&self) -> usize {
        machine_capacity(self)
    }
}

#[must_use]
pub fn outbound_event_text(event: &str, data: &OrderedValue<'_>) -> String {
    let mut out = String::with_capacity(machine_capacity(data) + event.len());
    json::append(&mut out, &OutboundEnvelope { event, data });
    out
}

#[must_use]
pub fn clock_sync_text(seq: u32, t0: i64, synced: bool, rtt_us: i64) -> String {
    format!(
        r#"{{"event":"clockSync","data":{{"seq":{seq},"t0":{t0},"synced":{synced},"rttUs":{rtt_us}}}}}"#
    )
}

#[must_use]
pub fn sync_ready_text(preroll_us: i64) -> String {
    format!(r#"{{"event":"syncReady","data":{{"prerollUs":{preroll_us}}}}}"#)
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
