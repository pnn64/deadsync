//! GrooveStats and BoogieStats score-submit request schemas and body writer.
use super::GROOVESTATS_SUBMIT_MAX_ENTRIES;
use deadlib_serialize::{
    json::{self, Encode, ObjectWriter, Writer},
    json_field,
};
use std::collections::BTreeMap;

const GROOVESTATS_PLAYER_OPTIONS_CAPACITY: usize = 512;

#[derive(Debug, Clone, Default)]
pub struct GrooveStatsJudgmentCounts {
    pub fantastic_plus: u32,
    pub fantastic: u32,
    pub excellent: u32,
    pub great: u32,
    pub decent: Option<u32>,
    pub way_off: Option<u32>,
    pub miss: u32,
    pub total_steps: u32,
    pub holds_held: u32,
    pub total_holds: u32,
    pub mines_hit: u32,
    pub total_mines: u32,
    pub rolls_held: u32,
    pub total_rolls: u32,
}

#[derive(Debug, Clone, Default)]
pub struct GrooveStatsRescoreCounts {
    pub fantastic_plus: u32,
    pub fantastic: u32,
    pub excellent: u32,
    pub great: u32,
    pub decent: u32,
    pub way_off: u32,
}

#[derive(Debug, Clone)]
pub struct GrooveStatsSubmitPlayerPayload {
    pub rate: u32,
    pub score: u32,
    pub judgment_counts: GrooveStatsJudgmentCounts,
    pub rescore_counts: GrooveStatsRescoreCounts,
    pub used_cmod: bool,
    pub comment: String,
    pub player_options: String,
}

#[derive(Debug, Clone)]
pub struct GrooveStatsSubmitRequestParts {
    pub headers: Vec<(String, String)>,
    pub query: Vec<(String, String)>,
    /// Encoded JSON, ready to transmit without building an intermediate value tree.
    pub body: Vec<u8>,
}

pub(super) struct GrooveStatsPlayerOptions {
    pub(super) speed_mod_type: u8,
    pub(super) speed_mod: f64,
    pub(super) background_filter: u8,
    pub(super) hide_targets: bool,
    pub(super) hide_song_bg: bool,
    pub(super) hide_combo: bool,
    pub(super) hide_lifebar: bool,
    pub(super) hide_score: bool,
    pub(super) hide_danger: bool,
    pub(super) hide_combo_explosions: bool,
    pub(super) column_flash_on_miss: bool,
    pub(super) subtractive_scoring: bool,
    pub(super) mini: i32,
    pub(super) visual_delay: i32,
    pub(super) cover: bool,
    pub(super) no_mines: bool,
    pub(super) reverse: bool,
    pub(super) show_fa_plus_window: bool,
    pub(super) show_ex_score: bool,
    pub(super) show_fa_plus_pane: bool,
}

impl Encode for GrooveStatsJudgmentCounts {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("fantasticPlus"), &self.fantastic_plus);
            object.field_name(json_field!("fantastic"), &self.fantastic);
            object.field_name(json_field!("excellent"), &self.excellent);
            object.field_name(json_field!("great"), &self.great);
            if let Some(value) = self.decent {
                object.field_name(json_field!("decent"), &value);
            }
            if let Some(value) = self.way_off {
                object.field_name(json_field!("wayOff"), &value);
            }
            object.field_name(json_field!("miss"), &self.miss);
            object.field_name(json_field!("totalSteps"), &self.total_steps);
            object.field_name(json_field!("holdsHeld"), &self.holds_held);
            object.field_name(json_field!("totalHolds"), &self.total_holds);
            object.field_name(json_field!("minesHit"), &self.mines_hit);
            object.field_name(json_field!("totalMines"), &self.total_mines);
            object.field_name(json_field!("rollsHeld"), &self.rolls_held);
            object.field_name(json_field!("totalRolls"), &self.total_rolls);
        });
    }
}

impl Encode for GrooveStatsRescoreCounts {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("fantasticPlus"), &self.fantastic_plus);
            object.field_name(json_field!("fantastic"), &self.fantastic);
            object.field_name(json_field!("excellent"), &self.excellent);
            object.field_name(json_field!("great"), &self.great);
            object.field_name(json_field!("decent"), &self.decent);
            object.field_name(json_field!("wayOff"), &self.way_off);
        });
    }
}

impl Encode for GrooveStatsSubmitPlayerPayload {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("rate"), &self.rate);
            object.field_name(json_field!("score"), &self.score);
            object.field_name(json_field!("judgmentCounts"), &self.judgment_counts);
            object.field_name(json_field!("rescoreCounts"), &self.rescore_counts);
            object.field_name(json_field!("usedCmod"), &self.used_cmod);
            object.field_name(json_field!("comment"), &self.comment);
            object.field_name(json_field!("playerOptions"), &self.player_options);
        });
    }
}

impl Encode for GrooveStatsPlayerOptions {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("SpeedModType"), &self.speed_mod_type);
            object.field_name(json_field!("SpeedMod"), &self.speed_mod);
            object.field_name(json_field!("BackgroundFilter"), &self.background_filter);
            object.field_name(json_field!("HideTargets"), &self.hide_targets);
            object.field_name(json_field!("HideSongBG"), &self.hide_song_bg);
            object.field_name(json_field!("HideCombo"), &self.hide_combo);
            object.field_name(json_field!("HideLifebar"), &self.hide_lifebar);
            object.field_name(json_field!("HideScore"), &self.hide_score);
            object.field_name(json_field!("HideDanger"), &self.hide_danger);
            object.field_name(
                json_field!("HideComboExplosions"),
                &self.hide_combo_explosions,
            );
            object.field_name(json_field!("ColumnFlashOnMiss"), &self.column_flash_on_miss);
            object.field_name(json_field!("SubtractiveScoring"), &self.subtractive_scoring);
            object.field_name(json_field!("Mini"), &self.mini);
            object.field_name(json_field!("VisualDelay"), &self.visual_delay);
            object.field_name(json_field!("Cover"), &self.cover);
            object.field_name(json_field!("NoMines"), &self.no_mines);
            object.field_name(json_field!("Reverse"), &self.reverse);
            object.field_name(json_field!("ShowFaPlusWindow"), &self.show_fa_plus_window);
            object.field_name(json_field!("ShowExScore"), &self.show_ex_score);
            object.field_name(json_field!("ShowFaPlusPane"), &self.show_fa_plus_pane);
        });
    }
}

pub(super) fn encode_player_options(options: &GrooveStatsPlayerOptions) -> String {
    let mut json = String::with_capacity(GROOVESTATS_PLAYER_OPTIONS_CAPACITY);
    json::append(&mut json, options);
    json
}

type PlayerSlot<'a> = (u8, &'a GrooveStatsSubmitPlayerPayload);

// Gameplay submits one or two players. Retain numeric ordering and last-slot
// wins without a tree allocation for those requests. The public helper still
// accepts arbitrary slot IDs and input lengths; larger requests use the tree.
enum SubmitBody<'a> {
    Inline([Option<PlayerSlot<'a>>; 2]),
    Many(BTreeMap<u8, &'a GrooveStatsSubmitPlayerPayload>),
}

impl<'a> SubmitBody<'a> {
    fn new(count: usize) -> Self {
        if count <= 2 {
            Self::Inline([None, None])
        } else {
            Self::Many(BTreeMap::new())
        }
    }

    fn insert(&mut self, slot: u8, payload: &'a GrooveStatsSubmitPlayerPayload) {
        match self {
            Self::Inline(entries) => match entries[0] {
                None => entries[0] = Some((slot, payload)),
                Some((first, _)) if slot == first => entries[0] = Some((slot, payload)),
                Some((first, _)) if slot < first => {
                    entries[1] = entries[0];
                    entries[0] = Some((slot, payload));
                }
                Some(_) => entries[1] = Some((slot, payload)),
            },
            Self::Many(entries) => {
                entries.insert(slot, payload);
            }
        }
    }

    fn capacity(&self) -> usize {
        // Same headroom for the fixed schema, plus both input strings.
        fn size(payload: &GrooveStatsSubmitPlayerPayload) -> usize {
            1024 + payload.comment.len() + payload.player_options.len()
        }
        2 + match self {
            Self::Inline(entries) => entries
                .iter()
                .flatten()
                .map(|(_, p)| size(p))
                .sum::<usize>(),
            Self::Many(entries) => entries.values().map(|p| size(p)).sum::<usize>(),
        }
    }
}

impl Encode for SubmitBody<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| match self {
            Self::Inline(entries) => {
                for &(slot, payload) in entries.iter().flatten() {
                    write_slot(object, slot, payload);
                }
            }
            Self::Many(entries) => {
                for (&slot, payload) in entries {
                    write_slot(object, slot, payload);
                }
            }
        });
    }
}

#[inline]
fn write_slot<const PRETTY: bool>(
    object: &mut ObjectWriter<'_, '_, PRETTY>,
    slot: u8,
    payload: &GrooveStatsSubmitPlayerPayload,
) {
    match slot {
        1 => object.field_name(json_field!("player1"), payload),
        2 => object.field_name(json_field!("player2"), payload),
        _ => {
            // Every u8 slot fits in the 3-byte decimal suffix.
            let mut key = *b"player000";
            let mut rest = slot;
            let mut len = 6;
            if slot >= 100 {
                key[len] = b'0' + rest / 100;
                rest %= 100;
                len += 1;
            }
            if slot >= 10 {
                key[len] = b'0' + rest / 10;
                rest %= 10;
                len += 1;
            }
            key[len] = b'0' + rest;
            object.field(
                std::str::from_utf8(&key[..len + 1]).expect("ASCII slot key"),
                payload,
            );
        }
    }
}

#[inline]
fn submit_max_entries_text() -> String {
    // The common constant needs no integer formatting, while a future
    // configuration change still automatically uses its actual value.
    match GROOVESTATS_SUBMIT_MAX_ENTRIES {
        10 => "10".to_owned(),
        n => n.to_string(),
    }
}

pub(super) fn submit_request_parts_from_players<'a>(
    players: impl ExactSizeIterator<Item = (u8, &'a str, String, &'a GrooveStatsSubmitPlayerPayload)>,
) -> GrooveStatsSubmitRequestParts {
    let count = players.len();
    if count == 0 {
        return GrooveStatsSubmitRequestParts {
            headers: Vec::new(),
            query: vec![(
                "maxLeaderboardResults".to_owned(),
                submit_max_entries_text(),
            )],
            body: b"{}".to_vec(),
        };
    }
    let mut payloads = SubmitBody::new(count);
    let mut headers = Vec::with_capacity(count);
    let mut query = Vec::with_capacity(count + 1);
    query.push((
        "maxLeaderboardResults".to_string(),
        submit_max_entries_text(),
    ));
    for (slot, chart_hash, api_key, payload) in players {
        // Keep the original header/query order and duplicates, even when
        // a later payload replaces a previous entry for the same slot.
        let (header, parameter) = match slot {
            1 => ("x-api-key-player-1".to_owned(), "chartHashP1".to_owned()),
            2 => ("x-api-key-player-2".to_owned(), "chartHashP2".to_owned()),
            _ => (
                format!("x-api-key-player-{slot}"),
                format!("chartHashP{slot}"),
            ),
        };
        headers.push((header, api_key));
        query.push((parameter, chart_hash.to_string()));
        payloads.insert(slot, payload);
    }
    let mut body = String::with_capacity(payloads.capacity());
    json::append(&mut body, &payloads);
    GrooveStatsSubmitRequestParts {
        headers,
        query,
        body: body.into_bytes(),
    }
}
