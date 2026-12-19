//! Requestline: song requests through ArrowCloud. Machine-wide, off by default.
use crate::ini::SimpleIni;
use crate::options::load_bool_option;
use crate::writer::{push_bool, push_line, push_section};
use deadsync_core::preference_key::NormalizedAsciiKey;
use std::str::FromStr;

/// Which player's ArrowCloud profile Requestline uses on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestlineSide {
    #[default]
    P1,
    P2,
}

impl RequestlineSide {
    pub const ALL: [Self; 2] = [Self::P1, Self::P2];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P1 => "P1",
            Self::P2 => "P2",
        }
    }
}

impl FromStr for RequestlineSide {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some(key) = NormalizedAsciiKey::parse(s) else {
            return Err(());
        };
        match key.as_str() {
            "p1" | "1" => Ok(Self::P1),
            "p2" | "2" => Ok(Self::P2),
            _ => Err(()),
        }
    }
}

/// The sound a new request makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestlineSound {
    #[default]
    Off,
    Coin,
    Chime,
    DingDong,
    Pop,
    Selector,
}

impl RequestlineSound {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Coin,
        Self::Chime,
        Self::DingDong,
        Self::Pop,
        Self::Selector,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Coin => "Coin",
            Self::Chime => "Chime",
            Self::DingDong => "DingDong",
            Self::Pop => "Pop",
            Self::Selector => "Selector",
        }
    }
}

impl FromStr for RequestlineSound {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some(key) = NormalizedAsciiKey::parse(s) else {
            return Err(());
        };
        match key.as_str() {
            "off" => Ok(Self::Off),
            "coin" => Ok(Self::Coin),
            "chime" => Ok(Self::Chime),
            "dingdong" => Ok(Self::DingDong),
            "pop" => Ok(Self::Pop),
            "selector" => Ok(Self::Selector),
            _ => Err(()),
        }
    }
}

/// When a request arrives mid-song: hold its alert until the song ends, or
/// give it at once. The sound and the popup each have their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestlineTiming {
    #[default]
    Hold,
    Now,
}

impl RequestlineTiming {
    pub const ALL: [Self; 2] = [Self::Hold, Self::Now];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "Hold",
            Self::Now => "Now",
        }
    }
}

impl FromStr for RequestlineTiming {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some(key) = NormalizedAsciiKey::parse(s) else {
            return Err(());
        };
        match key.as_str() {
            "hold" => Ok(Self::Hold),
            "now" => Ok(Self::Now),
            _ => Err(()),
        }
    }
}

/// The icon on a new request's popup. Off shows no popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestlineVisual {
    #[default]
    Off,
    Notes,
    Ticket,
    Disc,
    Bell,
    Radio,
}

impl RequestlineVisual {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Notes,
        Self::Ticket,
        Self::Disc,
        Self::Bell,
        Self::Radio,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Notes => "Notes",
            Self::Ticket => "Ticket",
            Self::Disc => "Disc",
            Self::Bell => "Bell",
            Self::Radio => "Radio",
        }
    }
}

impl FromStr for RequestlineVisual {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some(key) = NormalizedAsciiKey::parse(s) else {
            return Err(());
        };
        match key.as_str() {
            "off" => Ok(Self::Off),
            "notes" => Ok(Self::Notes),
            "ticket" => Ok(Self::Ticket),
            "disc" => Ok(Self::Disc),
            "bell" => Ok(Self::Bell),
            "radio" => Ok(Self::Radio),
            _ => Err(()),
        }
    }
}

/// Where the popup sits. Auto follows the joined players: bottom right with
/// only Player 1, bottom left with only Player 2, and bottom center between
/// two players.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestlineToastCorner {
    #[default]
    Auto,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl RequestlineToastCorner {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::TopLeft => "TopLeft",
            Self::TopRight => "TopRight",
            Self::BottomLeft => "BottomLeft",
            Self::BottomRight => "BottomRight",
        }
    }
}

impl FromStr for RequestlineToastCorner {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some(key) = NormalizedAsciiKey::parse(s) else {
            return Err(());
        };
        match key.as_str() {
            "auto" => Ok(Self::Auto),
            "topleft" => Ok(Self::TopLeft),
            "topright" => Ok(Self::TopRight),
            "bottomleft" => Ok(Self::BottomLeft),
            "bottomright" => Ok(Self::BottomRight),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RequestlineOptions {
    pub enabled: bool,
    pub side: RequestlineSide,
    pub sound: RequestlineSound,
    pub sound_timing: RequestlineTiming,
    pub visual: RequestlineVisual,
    pub popup_timing: RequestlineTiming,
    pub corner: RequestlineToastCorner,
}

const SECTION: &str = "Requestline";

fn load_choice<T: FromStr>(conf: &SimpleIni, key: &str, default: T) -> T {
    conf.get(SECTION, key)
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(default)
}

pub fn load(conf: &SimpleIni, default: RequestlineOptions) -> RequestlineOptions {
    RequestlineOptions {
        enabled: load_bool_option(conf, SECTION, "Enabled", default.enabled),
        side: load_choice(conf, "Side", default.side),
        sound: load_choice(conf, "NotifySound", default.sound),
        sound_timing: load_choice(conf, "SoundTiming", default.sound_timing),
        visual: load_choice(conf, "NotifyVisual", default.visual),
        popup_timing: load_choice(conf, "PopupTiming", default.popup_timing),
        corner: load_choice(conf, "ToastCorner", default.corner),
    }
}

pub fn push_options(content: &mut String, options: RequestlineOptions) {
    push_section(content, "[Requestline]");
    push_bool(content, "Enabled", options.enabled);
    push_line(content, "Side", options.side.as_str());
    push_line(content, "NotifySound", options.sound.as_str());
    push_line(content, "SoundTiming", options.sound_timing.as_str());
    push_line(content, "NotifyVisual", options.visual.as_str());
    push_line(content, "PopupTiming", options.popup_timing.as_str());
    push_line(content, "ToastCorner", options.corner.as_str());
    content.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requestline_preferences_round_trip_and_default_off() {
        let mut ini = SimpleIni::new();
        assert_eq!(
            load(&ini, RequestlineOptions::default()),
            RequestlineOptions::default()
        );
        let defaults = RequestlineOptions::default();
        assert!(!defaults.enabled);
        assert_eq!(defaults.sound, RequestlineSound::Off, "alerts are opt-in");
        assert_eq!(defaults.visual, RequestlineVisual::Off);
        assert_eq!(defaults.sound_timing, RequestlineTiming::Hold);
        assert_eq!(
            defaults.popup_timing,
            RequestlineTiming::Hold,
            "no popup mid-song unless asked for"
        );
        assert_eq!(defaults.corner, RequestlineToastCorner::Auto);
        let options = RequestlineOptions {
            enabled: true,
            side: RequestlineSide::P2,
            sound: RequestlineSound::Pop,
            sound_timing: RequestlineTiming::Now,
            visual: RequestlineVisual::Bell,
            popup_timing: RequestlineTiming::Now,
            corner: RequestlineToastCorner::TopLeft,
        };
        let cfg = crate::app_config::Config {
            requestline: options,
            ..Default::default()
        };
        let saved = crate::save::build_saved_app_config_file(
            &cfg,
            &deadsync_input::Keymap::default(),
            "default",
            &[],
            &[],
            "",
            "",
            "",
            "",
        );
        assert!(saved.contains("Side=P2\n") && saved.contains("SoundTiming=Now\n"));
        assert!(saved.contains("PopupTiming=Now\n"));
        ini.load_str(&saved);
        assert_eq!(
            crate::load::load_app_config(&ini, Default::default()).requestline,
            options
        );
    }

    #[test]
    fn requestline_choices_parse_their_saved_names() {
        for side in RequestlineSide::ALL {
            assert_eq!(side.as_str().parse(), Ok(side));
        }
        for sound in RequestlineSound::ALL {
            assert_eq!(sound.as_str().parse(), Ok(sound));
        }
        for timing in RequestlineTiming::ALL {
            assert_eq!(timing.as_str().parse(), Ok(timing));
        }
        for visual in RequestlineVisual::ALL {
            assert_eq!(visual.as_str().parse(), Ok(visual));
        }
        for corner in RequestlineToastCorner::ALL {
            assert_eq!(corner.as_str().parse(), Ok(corner));
        }
        assert_eq!(" p1 ".parse(), Ok(RequestlineSide::P1));
        assert_eq!("Ding-Dong".parse(), Ok(RequestlineSound::DingDong));
        assert_eq!("P3".parse::<RequestlineSide>(), Err(()));
        assert_eq!("Loud".parse::<RequestlineSound>(), Err(()));
    }
}
