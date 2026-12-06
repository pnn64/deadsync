//! ArrowCloud score submission wire format and successful result-image replies.

use super::{ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES, ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES};
use deadlib_serialize::{
    json::{self, DecodeResult, Encode, Reader, Writer},
    json_decode_struct, json_field,
};

#[derive(Debug, Clone)]
pub struct ArrowCloudSpeed {
    pub value: f64,
    pub speed_type: &'static str,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudModifiers {
    pub visual_delay: i32,
    pub acceleration: Vec<&'static str>,
    pub appearance: Vec<&'static str>,
    pub effect: Vec<&'static str>,
    pub mini: i32,
    pub turn: &'static str,
    pub disabled_windows: &'static str,
    pub speed: ArrowCloudSpeed,
    pub perspective: &'static str,
    pub noteskin: String,
    pub scroll: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudRadar {
    pub holds: [u32; 2],
    pub mines: [u32; 2],
    pub rolls: [u32; 2],
}

#[derive(Debug, Clone)]
pub struct ArrowCloudLifePoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudNpsPoint {
    pub x: f64,
    pub y: f64,
    pub measure: u32,
    pub nps: f64,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudNpsInfo {
    pub peak_nps: f64,
    pub points: Vec<ArrowCloudNpsPoint>,
}

#[derive(Debug, Clone)]
pub enum ArrowCloudTimingOffset {
    Seconds(f64),
    Miss(&'static str),
}

pub type ArrowCloudTimingDatum = (f64, ArrowCloudTimingOffset);

#[derive(Debug, Clone)]
pub struct ArrowCloudJudgmentCounts {
    pub fantastic_plus: u32,
    pub fantastic: u32,
    pub excellent: u32,
    pub great: u32,
    pub decent: u32,
    pub way_off: u32,
    pub miss: u32,
    pub total_steps: u32,
    pub holds_held: u32,
    pub total_holds: u32,
    pub mines_hit: u32,
    pub total_mines: u32,
    pub rolls_held: u32,
    pub total_rolls: u32,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudPayload {
    pub song_name: String,
    pub artist: String,
    pub pack: String,
    pub length: String,
    pub hash: String,
    pub timing_data: Vec<ArrowCloudTimingDatum>,
    pub difficulty: u32,
    pub stepartist: String,
    pub radar: ArrowCloudRadar,
    pub judgment_counts: ArrowCloudJudgmentCounts,
    pub nps_info: ArrowCloudNpsInfo,
    pub lifebar_info: Vec<ArrowCloudLifePoint>,
    pub modifiers: ArrowCloudModifiers,
    pub music_rate: f64,
    pub used_autoplay: bool,
    pub passed: bool,
    pub body_version: &'static str,
    pub arrow_cloud_body_version: &'static str,
    pub engine_name: &'static str,
    pub engine_version: &'static str,
}

impl Encode for ArrowCloudSpeed {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("value"), &self.value);
            object.field_name(json_field!("type"), self.speed_type);
        });
    }
}

impl Encode for ArrowCloudModifiers {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("visualDelay"), &self.visual_delay);
            object.field_name(json_field!("acceleration"), &self.acceleration);
            object.field_name(json_field!("appearance"), &self.appearance);
            object.field_name(json_field!("effect"), &self.effect);
            object.field_name(json_field!("mini"), &self.mini);
            object.field_name(json_field!("turn"), self.turn);
            object.field_name(json_field!("disabledWindows"), self.disabled_windows);
            object.field_name(json_field!("speed"), &self.speed);
            object.field_name(json_field!("perspective"), self.perspective);
            object.field_name(json_field!("noteskin"), &self.noteskin);
            if let Some(scroll) = self.scroll {
                object.field_name(json_field!("scroll"), scroll);
            }
        });
    }
}

impl Encode for ArrowCloudRadar {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("Holds"), &self.holds);
            object.field_name(json_field!("Mines"), &self.mines);
            object.field_name(json_field!("Rolls"), &self.rolls);
        });
    }
}

impl Encode for ArrowCloudLifePoint {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("x"), &self.x);
            object.field_name(json_field!("y"), &self.y);
        });
    }
}

impl Encode for ArrowCloudNpsPoint {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("x"), &self.x);
            object.field_name(json_field!("y"), &self.y);
            object.field_name(json_field!("measure"), &self.measure);
            object.field_name(json_field!("nps"), &self.nps);
        });
    }
}

impl Encode for ArrowCloudNpsInfo {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("peakNPS"), &self.peak_nps);
            object.field_name(json_field!("points"), &self.points);
        });
    }
}

impl Encode for ArrowCloudTimingOffset {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        match self {
            Self::Seconds(seconds) => writer.float64(*seconds),
            Self::Miss(text) => writer.string(text),
        }
    }
}

impl Encode for ArrowCloudJudgmentCounts {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("fantasticPlus"), &self.fantastic_plus);
            object.field_name(json_field!("fantastic"), &self.fantastic);
            object.field_name(json_field!("excellent"), &self.excellent);
            object.field_name(json_field!("great"), &self.great);
            object.field_name(json_field!("decent"), &self.decent);
            object.field_name(json_field!("wayOff"), &self.way_off);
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

impl Encode for ArrowCloudPayload {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("songName"), &self.song_name);
            object.field_name(json_field!("artist"), &self.artist);
            object.field_name(json_field!("pack"), &self.pack);
            object.field_name(json_field!("length"), &self.length);
            object.field_name(json_field!("hash"), &self.hash);
            object.field_name(json_field!("timingData"), &self.timing_data);
            object.field_name(json_field!("difficulty"), &self.difficulty);
            object.field_name(json_field!("stepartist"), &self.stepartist);
            object.field_name(json_field!("radar"), &self.radar);
            object.field_name(json_field!("judgmentCounts"), &self.judgment_counts);
            object.field_name(json_field!("npsInfo"), &self.nps_info);
            object.field_name(json_field!("lifebarInfo"), &self.lifebar_info);
            object.field_name(json_field!("modifiers"), &self.modifiers);
            object.field_name(json_field!("musicRate"), &self.music_rate);
            object.field_name(json_field!("usedAutoplay"), &self.used_autoplay);
            object.field_name(json_field!("passed"), &self.passed);
            object.field_name(json_field!("bodyVersion"), self.body_version);
            object.field_name(
                json_field!("_arrowCloudBodyVersion"),
                self.arrow_cloud_body_version,
            );
            object.field_name(json_field!("_engineName"), self.engine_name);
            object.field_name(json_field!("_engineVersion"), self.engine_version);
        });
    }
}

/// Keep the bytes emitted by ureq's preceding pretty-JSON send_json.
pub(super) fn encode_submit_payload(payload: &ArrowCloudPayload) -> Vec<u8> {
    // Most of the payload is pretty-printed timing tuples and sampled
    // graphs. Estimate their byte lengths once to avoid heap growth and
    // copies on large charts; the writer still grows for unusual values.
    let capacity = 2048usize
        .saturating_add(payload.timing_data.len().saturating_mul(80))
        .saturating_add(payload.nps_info.points.len().saturating_mul(160))
        .saturating_add(payload.lifebar_info.len().saturating_mul(88));
    let mut text = String::with_capacity(capacity);
    json::append_pretty(&mut text, payload);
    text.into_bytes()
}

struct ArrowCloudSubmitResponse {
    result_images: Box<[Box<str>]>,
}

json_decode_struct!(impl<'de> ArrowCloudSubmitResponse, "ArrowCloudSubmitResponse", {
    result_images: default => "resultImages" with read_result_images,
});

fn read_result_images<const UTF8: bool>(
    reader: &mut Reader<'_, UTF8>,
) -> DecodeResult<Box<[Box<str>]>> {
    reader.sequence("a sequence", |array| {
        let mut urls = Vec::new();
        // Even after reaching the display limit, the old typed response
        // validates every string. Never accept a malformed suffix.
        while let Some(url) = array.next_element_with(|reader| reader.string())? {
            if urls.len() < ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES {
                let url = url.trim();
                if url.starts_with("https://")
                    && url.len() <= ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES
                {
                    urls.push(Box::<str>::from(url));
                }
            }
        }
        Ok(urls.into_boxed_slice())
    })
}

pub(super) fn result_dialog_urls_from_body(body: &str) -> Box<[Box<str>]> {
    if body.is_empty() || body.trim().is_empty() {
        return Box::default();
    }
    json::decode_str::<ArrowCloudSubmitResponse>(body)
        .map(|response| response.result_images)
        .unwrap_or_default()
}
