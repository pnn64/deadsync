//! Requestline library format 1, as uploaded and hashed.
use deadlib_serialize::{
    json::{Encode, Writer},
    json_field,
};

pub(super) const FORMAT: u32 = 1;

#[derive(Debug, PartialEq)]
pub(super) struct Library {
    pub songs: Vec<LibrarySong>,
}

#[derive(Debug, PartialEq)]
pub(super) struct LibrarySong {
    pub id: String,
    pub pack: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub artist: Option<String>,
    pub title_translit: Option<String>,
    pub subtitle_translit: Option<String>,
    pub artist_translit: Option<String>,
    pub bpm: Option<[f64; 2]>,
    pub seconds: Option<f64>,
    pub charts: Vec<LibraryChart>,
}

#[derive(Debug, PartialEq)]
pub(super) struct LibraryChart {
    pub hash: String,
    pub steps_type: String,
    pub difficulty: String,
    pub meter: u32,
    pub credit: Option<String>,
}

impl Encode for Library {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("format"), &FORMAT);
            object.field_name(json_field!("songs"), &self.songs);
        });
    }
}

// Absent optional fields are left out rather than written as null.
impl Encode for LibrarySong {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("id"), &self.id);
            object.field_name(json_field!("pack"), &self.pack);
            object.field_name(json_field!("title"), &self.title);
            if let Some(subtitle) = &self.subtitle {
                object.field_name(json_field!("subtitle"), subtitle);
            }
            if let Some(artist) = &self.artist {
                object.field_name(json_field!("artist"), artist);
            }
            if let Some(title) = &self.title_translit {
                object.field_name(json_field!("titleTranslit"), title);
            }
            if let Some(subtitle) = &self.subtitle_translit {
                object.field_name(json_field!("subtitleTranslit"), subtitle);
            }
            if let Some(artist) = &self.artist_translit {
                object.field_name(json_field!("artistTranslit"), artist);
            }
            if let Some(bpm) = &self.bpm {
                object.field_name(json_field!("bpm"), bpm);
            }
            if let Some(seconds) = &self.seconds {
                object.field_name(json_field!("seconds"), seconds);
            }
            object.field_name(json_field!("charts"), &self.charts);
        });
    }
}

impl Encode for LibraryChart {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("hash"), &self.hash);
            object.field_name(json_field!("stepsType"), &self.steps_type);
            object.field_name(json_field!("difficulty"), &self.difficulty);
            object.field_name(json_field!("meter"), &self.meter);
            if let Some(credit) = &self.credit {
                object.field_name(json_field!("credit"), credit);
            }
        });
    }
}
