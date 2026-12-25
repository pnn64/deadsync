//! Requestline's pending-requests chip, beside the requests profile's name in
//! Select Music's footer.
//!
//! At rest it shows the popup's icon and the count ("🎵 3"). When new requests
//! come in it morphs to "3 requests" and back, a few times, to catch the
//! streamer's eye, then settles on the icon.

use crate::act;
use crate::screens::components::shared::screen_bar;
use deadlib_assets::AssetView;
use deadlib_present::actors::Actor;
use deadlib_present::color::{lerp, lerp_color};
use deadlib_present::font;
use deadlib_present::space::{screen_height, screen_width};
use deadsync_profile::PlayerSide;
use std::cell::RefCell;
use std::sync::Arc;

/// Just over the footer bar (120) and its texts.
const CHIP_Z: i16 = 125;
const HEIGHT: f32 = 16.0;
/// Between the name and the chip.
const GAP_TO_NAME: f32 = 5.0;
const PAD: f32 = 5.0;
/// Between the count and its label or icon.
const INNER_GAP: f32 = 3.0;
const COUNT_ZOOM: f32 = 0.7;
const LABEL_ZOOM: f32 = 0.6;
/// The icon's drawn height; its zoom comes from the emoji glyph's height.
const ICON_SIZE: f32 = 11.0;

/// How the attention morph runs: this many times, one every `PERIOD` seconds,
/// each a `MORPH` to the words, a hold, and a `MORPH` back to the icon.
const CYCLES: f32 = 3.0;
const PERIOD: f32 = 5.0;
const MORPH: f32 = 0.35;
const HOLD: f32 = 1.6;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RequestChip {
    pub side: PlayerSide,
    pub count: usize,
    pub icon: &'static str,
    /// Seconds since new requests came in, while the morph may still run.
    pub since_new: Option<f32>,
}

impl RequestChip {
    /// Without the clock while the morph rests. The chip then looks the same on
    /// every frame, and compares equal.
    pub(crate) fn at_rest(mut self) -> Self {
        self.since_new = self.since_new.filter(|&since| words_amount(since) != 0.0);
        self
    }
}

/// How far the chip is toward the words at `since` seconds after new requests
/// came in: 0 reads "🎵 3", 1 reads "3 requests".
fn words_amount(since: f32) -> f32 {
    if !(0.0..CYCLES * PERIOD).contains(&since) {
        return 0.0;
    }
    let t = since % PERIOD;
    let linear = if t < MORPH {
        t / MORPH
    } else if t < MORPH + HOLD {
        1.0
    } else if t < MORPH + HOLD + MORPH {
        1.0 - (t - MORPH - HOLD) / MORPH
    } else {
        0.0
    };
    // Ease in and out.
    linear * linear * (3.0 - 2.0 * linear)
}

/// The chip's texts and measurements. Only the morph changes from frame to
/// frame; these are rebuilt when the count, name, icon, language or screen
/// size changes.
struct ChipLayout {
    count: usize,
    name: Arc<str>,
    icon: &'static str,
    i18n_revision: u64,
    screen_size_bits: [u32; 2],
    count_text: Arc<str>,
    label: Arc<str>,
    /// Where the name ends, measured in from its screen edge.
    name_end: f32,
    count_w: f32,
    label_w: f32,
    icon_zoom: f32,
}

impl ChipLayout {
    fn matches(&self, name: &str, chip: RequestChip, i18n_revision: u64) -> bool {
        self.count == chip.count
            && self.icon == chip.icon
            && self.i18n_revision == i18n_revision
            && self.screen_size_bits == screen_size_bits()
            && *self.name == *name
    }

    fn new(name: &str, chip: RequestChip, i18n_revision: u64, assets: &dyn AssetView) -> Self {
        let count_text: Arc<str> = Arc::from(chip.count.to_string());
        let label = crate::i18n::tr(
            "SelectMusic",
            if chip.count == 1 {
                "PendingRequestsSingular"
            } else {
                "PendingRequestsPlural"
            },
        );
        let measured = assets.with_fonts(|fonts| {
            let miso = fonts.get("miso")?;
            let measure = |s: &str| font::measure_line_width_logical(miso, s, fonts) as f32;
            let icon_h = chip
                .icon
                .chars()
                .next()
                .and_then(|c| font::find_glyph(miso, c, fonts))
                .map_or(0.0, |glyph| glyph.size[1]);
            Some((measure(name), measure(&count_text), measure(&label), icon_h))
        });
        let (name_w, count_w, label_w, icon_h) = measured.unwrap_or_default();
        let (margin_x, name_zoom) = screen_bar::footer_side_text_metrics();
        Self {
            count: chip.count,
            name: Arc::from(name),
            icon: chip.icon,
            i18n_revision,
            screen_size_bits: screen_size_bits(),
            count_text,
            label,
            name_end: name_w.mul_add(name_zoom, margin_x),
            count_w: count_w * COUNT_ZOOM,
            label_w: label_w * LABEL_ZOOM,
            icon_zoom: if icon_h > 0.0 {
                ICON_SIZE / icon_h
            } else {
                0.0
            },
        }
    }
}

thread_local! {
    // One entry: only Select Music draws the chip, for one requests profile.
    // A hit allocates nothing; a miss replaces the entry in place.
    static CHIP_LAYOUT: RefCell<Option<ChipLayout>> = const { RefCell::new(None) };
}

fn screen_size_bits() -> [u32; 2] {
    [screen_width().to_bits(), screen_height().to_bits()]
}

/// Draw the chip by `name`, the requests profile's name as the footer shows it.
pub fn push(
    actors: &mut Vec<Actor>,
    name: &str,
    chip: RequestChip,
    accent: [f32; 4],
    assets: &dyn AssetView,
) {
    let i18n_revision = crate::i18n::revision();
    CHIP_LAYOUT.with(|cache| {
        let mut cache = cache.borrow_mut();
        let layout = match cache.take() {
            Some(layout) if layout.matches(name, chip, i18n_revision) => layout,
            _ => ChipLayout::new(name, chip, i18n_revision, assets),
        };
        push_layout(actors, cache.insert(layout), chip, accent);
    });
}

fn push_layout(actors: &mut Vec<Actor>, layout: &ChipLayout, chip: RequestChip, accent: [f32; 4]) {
    // 1 is the icon form, 0 the words.
    let t = 1.0 - chip.since_new.map_or(0.0, words_amount);
    let words_w = PAD + layout.count_w + INNER_GAP + layout.label_w + PAD;
    let icon_w = PAD + ICON_SIZE + INNER_GAP + layout.count_w + PAD;
    let width = lerp(words_w, icon_w, t);
    let left = match chip.side {
        PlayerSide::P1 => layout.name_end + GAP_TO_NAME,
        PlayerSide::P2 => screen_width() - layout.name_end - GAP_TO_NAME - width,
    };
    let center_y = 0.5f32.mul_add(-screen_bar::BAR_H, screen_height());

    let accent = [accent[0], accent[1], accent[2], 1.0];
    // Dark with a light count at rest; the accent itself with a white count
    // in the icon form, where the dark emoji needs a light ground.
    let fill = lerp_color(t, lerp_color(0.3, BLACK, accent), accent);
    let count_rgba = lerp_color(t, lerp_color(0.35, accent, WHITE), WHITE);
    let count_x = (ICON_SIZE + INNER_GAP).mul_add(t, left + PAD);
    let label_x = left + PAD + layout.count_w + INNER_GAP;
    // The label goes before the pill has shrunk past it.
    let label_a = 2.0f32.mul_add(-t, 1.0).max(0.0);
    let icon_a = 2.0f32.mul_add(t, -1.0).max(0.0);

    actors.reserve(4);
    actors.push(act!(quad:
        align(0.0, 0.5): xy(left, center_y): zoomto(width, HEIGHT):
        diffuse(fill[0], fill[1], fill[2], 1.0): z(CHIP_Z)
    ));
    actors.push(act!(text:
        align(0.0, 0.5): xy(count_x, center_y): font("miso"): zoom(COUNT_ZOOM):
        settext(Arc::clone(&layout.count_text)):
        diffuse(count_rgba[0], count_rgba[1], count_rgba[2], 1.0):
        horizalign(left): z(CHIP_Z + 1)
    ));
    if label_a > 0.0 {
        actors.push(act!(text:
            align(0.0, 0.5): xy(label_x, center_y): font("miso"): zoom(LABEL_ZOOM):
            settext(Arc::clone(&layout.label)): diffuse(1.0, 1.0, 1.0, label_a):
            horizalign(left): z(CHIP_Z + 1)
        ));
    }
    if icon_a > 0.0 {
        actors.push(act!(text:
            align(0.5, 0.5): xy(0.5f32.mul_add(ICON_SIZE, left + PAD), center_y):
            font("miso"): zoom(layout.icon_zoom): settext(layout.icon):
            diffuse(1.0, 1.0, 1.0, icon_a): z(CHIP_Z + 1)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_morph_runs_three_times_then_rests_on_the_icon() {
        assert_eq!(words_amount(-1.0), 0.0);
        assert_eq!(words_amount(0.0), 0.0);
        assert_eq!(words_amount(1.0), 1.0, "holding the words");
        assert_eq!(words_amount(3.0), 0.0, "back to the icon");
        let peaks = (0..200)
            .map(|i| i as f32 * 0.1)
            .filter(|&t| words_amount(t) == 1.0 && words_amount(t - 0.1) < 1.0)
            .count();
        assert_eq!(peaks, 3);
        assert_eq!(words_amount(15.0), 0.0);
        assert_eq!(words_amount(60.0), 0.0);
    }

    #[test]
    fn the_morph_is_smooth() {
        let mut last = words_amount(0.0);
        for i in 1..1500 {
            let now = words_amount(i as f32 * 0.01);
            assert!((now - last).abs() < 0.1, "jump at {}s", i as f32 * 0.01);
            last = now;
        }
    }
}
