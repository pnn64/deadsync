use crate::screens::components::shared::requestline_style::{
    REQUESTLINE_CHIME_SFX, REQUESTLINE_COIN_SFX, REQUESTLINE_DINGDONG_SFX, REQUESTLINE_POP_SFX,
    REQUESTLINE_SELECTOR_SFX,
};
use deadlib_assets::{FontAssetSpec, TextureAssetSpec, texture_asset};
use deadsync_config::theme::{MachineFont, SrpgVariant, VisualStyle};
pub use deadsync_theme::FontRole;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub struct Assets {
    pub select_color: &'static str,
    pub shared_background: &'static str,
    pub effects: EffectAssets,
    pub shared_background_video: Option<&'static str>,
    pub menu_music: &'static str,
    pub select_color_size: [u32; 2],
    pub shared_background_size: [u32; 2],
}

#[derive(Debug, PartialEq, Eq)]
pub struct EffectAssets {
    pub titlemenu_flycenter: &'static str,
    pub titlemenu_flytop: &'static str,
    pub titlemenu_flybottom: &'static str,
    pub gameplayin_splode: &'static str,
    pub gameplayin_minisplode: &'static str,
    pub combo_100milestone_splode: &'static str,
    pub combo_100milestone_minisplode: &'static str,
    pub combo_1000milestone_swoosh: &'static str,
}

pub const FONT_ASSETS: [FontAssetSpec; 27] = [
    FontAssetSpec {
        name: "wendy",
        ini_path: "assets/fonts/wendy/_wendy small.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "miso",
        ini_path: "assets/fonts/miso/_miso light.ini",
        fallback_font_name: Some("game"),
    },
    FontAssetSpec {
        name: "cjk",
        ini_path: "assets/fonts/cjk/_jfonts 16px.ini",
        fallback_font_name: Some("emoji"),
    },
    FontAssetSpec {
        name: "emoji",
        ini_path: "assets/fonts/emoji/_emoji 16px.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "game",
        ini_path: "assets/fonts/game/_game chars 16px.ini",
        fallback_font_name: Some("cjk"),
    },
    FontAssetSpec {
        name: "wendy_monospace_numbers",
        ini_path: "assets/fonts/wendy/_wendy monospace numbers.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "wendy_screenevaluation",
        ini_path: "assets/fonts/wendy/_ScreenEvaluation numbers.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "wendy_combo",
        ini_path: "assets/fonts/_combo/wendy/Wendy.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_arial_rounded",
        ini_path: "assets/fonts/_combo/Arial Rounded/Arial Rounded.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_asap",
        ini_path: "assets/fonts/_combo/Asap/Asap.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_bebas_neue",
        ini_path: "assets/fonts/_combo/Bebas Neue/Bebas Neue.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_source_code",
        ini_path: "assets/fonts/_combo/Source Code/Source Code.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_work",
        ini_path: "assets/fonts/_combo/Work/Work.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_wendy_cursed",
        ini_path: "assets/fonts/_combo/Wendy (Cursed)/Wendy (Cursed).ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "combo_mega",
        ini_path: "assets/fonts/_combo/Mega/Mega.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "wendy_white",
        ini_path: "assets/fonts/wendy/_wendy white.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "mega_alpha",
        ini_path: "assets/fonts/Mega/_mega font.ini",
        fallback_font_name: Some("miso"),
    },
    FontAssetSpec {
        name: "mega_monospace_numbers",
        ini_path: "assets/fonts/Mega/_mega monospace numbers.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "mega_screenevaluation",
        ini_path: "assets/fonts/Mega/_ScreenEvaluation numbers.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "mega_game",
        ini_path: "assets/fonts/Mega/_game chars 36px 4x1.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "miso_unprofessional",
        ini_path: "assets/fonts/miso/_miso unprof.ini",
        fallback_font_name: Some("game"),
    },
    FontAssetSpec {
        name: "unprofessional_small",
        ini_path: "assets/fonts/Unprofessional/_unprofessional small.ini",
        fallback_font_name: Some("miso_unprofessional"),
    },
    FontAssetSpec {
        name: "unprofessional_monospace_numbers",
        ini_path: "assets/fonts/Unprofessional/_unprofessional monospace numbers.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "unprofessional_screenevaluation",
        ini_path: "assets/fonts/Unprofessional/_ScreenEvaluation numbers.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "unprofessional_game",
        ini_path: "assets/fonts/Unprofessional/_game chars 36px 4x1.ini",
        fallback_font_name: None,
    },
    FontAssetSpec {
        name: "unprofessional_white",
        ini_path: "assets/fonts/Unprofessional/_unprofessional white.ini",
        fallback_font_name: Some("miso_unprofessional"),
    },
    FontAssetSpec {
        name: "combo_unprofessional",
        ini_path: "assets/fonts/_combo/Unprofessional/Unprofessional.ini",
        fallback_font_name: None,
    },
];

/// In The Golf course pattern, tiled behind the golf leaderboard pane.
pub const GOLF_PANE_PATTERN_TEXTURE: &str = "golf/arrowpattern.png";
pub const GOLF_PANE_PATTERN_TEXTURE_SIZE: [u32; 2] = [1000, 800];

pub const BASE_TEXTURE_ASSETS: &[TextureAssetSpec] = &[
    texture_asset("logo.png"),
    texture_asset(crate::holiday::HAT_TEXTURE),
    texture_asset(crate::holiday::SNOWFLAKE_TEXTURE),
    texture_asset(GOLF_PANE_PATTERN_TEXTURE),
    texture_asset("init_arrow.png"),
    texture_asset("dance.png"),
    texture_asset("pump.png"),
    texture_asset("select_mode/arrow-body.png"),
    texture_asset("select_mode/arrow-border.png"),
    texture_asset("select_mode/arrow-stripes.png"),
    texture_asset("select_mode/center-body.png"),
    texture_asset("select_mode/center-border.png"),
    texture_asset("select_mode/center-feet.png"),
    texture_asset("test_input/dance.png"),
    texture_asset("test_input/pump.png"),
    texture_asset("test_input/buttons.png"),
    texture_asset("test_input/highlight.png"),
    texture_asset("test_input/highlightgreen.png"),
    texture_asset("test_input/highlightred.png"),
    texture_asset("test_input/highlightarrow.png"),
    texture_asset("test_lights/bass light (blue).png"),
    texture_asset("test_lights/blue.png"),
    texture_asset("test_lights/cabinet ITG2.png"),
    texture_asset("test_lights/dance.png"),
    texture_asset("test_lights/highlight.png"),
    texture_asset("test_lights/pink.png"),
    texture_asset("test_lights/red.png"),
    texture_asset("test_lights/white.png"),
    texture_asset("meter_arrow.png"),
    texture_asset("name_entry_cursor.png"),
    texture_asset("has_lua.png"),
    texture_asset("has_edit.png"),
    texture_asset("rounded-square.png"),
    texture_asset("circle.png"),
    texture_asset("swoosh.png"),
    texture_asset("heart.png"),
    TextureAssetSpec {
        key: "graphics/menu_bg_technique/arrow_tex.png#itg-model",
        path: "menu_bg_technique/arrow_tex.png",
    },
    TextureAssetSpec {
        key: "graphics/menu_bg_technique/square.png",
        path: "menu_bg_technique/square.png",
    },
    TextureAssetSpec {
        key: "graphics/menu_bg_technique/white_tex.png#itg-model",
        path: "menu_bg_technique/white_tex.png",
    },
    texture_asset("fave-icon.png"),
    texture_asset("lock.png"),
    texture_asset("folder-solid.png"),
    texture_asset("GrooveStats.png"),
    texture_asset("nice.png"),
    texture_asset("BoogieStatsEX.png"),
    texture_asset("arrowcloud.png"),
    texture_asset("ITL.png"),
    texture_asset("crown.png"),
    texture_asset("srpg9_logo_alt.png"),
    texture_asset("srpg10_logo_alt.png"),
    texture_asset(SRPG10_TITLE_LOGO),
    texture_asset("srpg10_shop/janus5kshopd.jpg"),
    texture_asset("srpg10_shop/levitasshopc.jpg"),
    texture_asset("srpg10_shop/remsshopc.jpg"),
    texture_asset("srpg10_shop/tevshopc.jpg"),
    texture_asset("combo_explosion.png"),
    TextureAssetSpec {
        key: "banner1.png",
        path: "_fallback/banner1.png",
    },
    TextureAssetSpec {
        key: "banner2.png",
        path: "_fallback/banner2.png",
    },
    TextureAssetSpec {
        key: "banner3.png",
        path: "_fallback/banner3.png",
    },
    TextureAssetSpec {
        key: "banner4.png",
        path: "_fallback/banner4.png",
    },
    TextureAssetSpec {
        key: "banner5.png",
        path: "_fallback/banner5.png",
    },
    TextureAssetSpec {
        key: "banner6.png",
        path: "_fallback/banner6.png",
    },
    TextureAssetSpec {
        key: "banner7.png",
        path: "_fallback/banner7.png",
    },
    TextureAssetSpec {
        key: "banner8.png",
        path: "_fallback/banner8.png",
    },
    TextureAssetSpec {
        key: "banner9.png",
        path: "_fallback/banner9.png",
    },
    TextureAssetSpec {
        key: "banner10.png",
        path: "_fallback/banner10.png",
    },
    TextureAssetSpec {
        key: "banner11.png",
        path: "_fallback/banner11.png",
    },
    TextureAssetSpec {
        key: "banner12.png",
        path: "_fallback/banner12.png",
    },
    texture_asset("grades/grades 1x19.png"),
    texture_asset("evaluation/failed.png"),
    texture_asset("evaluation/cleared.png"),
    texture_asset("feet-diagram.png"),
    texture_asset("practice/snap_display_icon_9x1 (doubleres).png"),
];

pub const GRADE_TEXTURE_ASSETS: &[TextureAssetSpec] = &[
    texture_asset("grades/star.png"),
    texture_asset("grades/s-plus.png"),
    texture_asset("grades/s.png"),
    texture_asset("grades/s-minus.png"),
    texture_asset("grades/a-plus.png"),
    texture_asset("grades/a.png"),
    texture_asset("grades/a-minus.png"),
    texture_asset("grades/b-plus.png"),
    texture_asset("grades/b.png"),
    texture_asset("grades/b-minus.png"),
    texture_asset("grades/c-plus.png"),
    texture_asset("grades/c.png"),
    texture_asset("grades/c-minus.png"),
    texture_asset("grades/d.png"),
    texture_asset("grades/f.png"),
    texture_asset("grades/q.png"),
    texture_asset("grades/affluent.png"),
    texture_asset("grades/goldstar (stretch).png"),
];

/// The Content Browser's tab icons and its placeholder graphics.
///
/// One per tab, in the tab strip's own order, plus the download arrow the
/// detail page's button carries, the site's stand-in for a song with no
/// jacket, and the page dot under the featured grid. All 96x96 and drawn far
/// smaller -- together they are under ten kilobytes.
///
/// Then what the Rip Packs stage is drawn with: a soft round glow for the
/// pack's halo, the tear's flash and the gold card's light; a disc for the
/// meter's badge; and DeadSync's own arrow where the original puts its
/// game's logo -- on the pack, the button and every card's back.
pub const CONTENT_BROWSER_TEXTURE_ASSETS: &[TextureAssetSpec] = &[
    texture_asset("content_browser/search.png"),
    texture_asset("content_browser/pad.png"),
    texture_asset("content_browser/keyboard.png"),
    texture_asset("content_browser/beginner.png"),
    texture_asset("content_browser/doubles.png"),
    texture_asset("content_browser/stamina.png"),
    texture_asset("content_browser/tech.png"),
    texture_asset("content_browser/year.png"),
    texture_asset("content_browser/rip.png"),
    texture_asset("content_browser/installed.png"),
    texture_asset("content_browser/download.png"),
    texture_asset("content_browser/nobanner.png"),
    texture_asset("content_browser/dot.png"),
    texture_asset("content_browser/glow.png"),
    texture_asset("content_browser/disc.png"),
    texture_asset("content_browser/deadsync_logo.png"),
];

pub const SUBMIT_TEXTURE_ASSETS: &[TextureAssetSpec] = &[
    texture_asset("submit/LoadingSpinner_10x3.png"),
    texture_asset("submit/Hourglass_10x3.png"),
    texture_asset("submit/Check_1x1.png"),
    texture_asset("submit/Refresh_1x1.png"),
    texture_asset("submit/Rejected_1x1.png"),
];

/// Resolve a logical [`FontRole`] under the given [`MachineFont`] to a
/// registered font key.
///
/// Mirrors the Simply Love `<ThemeFont> <Role>.redir` table:
///
/// | Role         | Wendy (default)            | Mega                     | Unprofessional                     |
/// | ------------ | -------------------------- | ------------------------ | ---------------------------------- |
/// | `Normal`     | `miso`                     | `miso`                   | `miso_unprofessional`              |
/// | `Bold`       | `wendy`                    | `mega_alpha`             | `unprofessional_small`             |
/// | `Header`     | `wendy`                    | `mega_alpha`             | `unprofessional_small`             |
/// | `Footer`     | `wendy`                    | `mega_alpha`             | `unprofessional_small`             |
/// | `Numbers`    | `wendy_monospace_numbers`  | `mega_monospace_numbers` | `unprofessional_monospace_numbers` |
/// | `ScreenEval` | `wendy_screenevaluation`   | `mega_screenevaluation`  | `unprofessional_screenevaluation`  |
/// | `Headline`   | `wendy_white`              | `mega_alpha`             | `unprofessional_white`             |
#[must_use]
pub const fn machine_font_key(machine_font: MachineFont, role: FontRole) -> &'static str {
    use MachineFont::{Mega, Unprofessional, Wendy};
    match (machine_font, role) {
        (Wendy | Mega, FontRole::Normal) => "miso",
        (Unprofessional, FontRole::Normal) => "miso_unprofessional",
        (Wendy, FontRole::Bold | FontRole::Header | FontRole::Footer) => "wendy",
        (Mega, FontRole::Bold | FontRole::Header | FontRole::Footer) => "mega_alpha",
        (Wendy, FontRole::Numbers) => "wendy_monospace_numbers",
        (Mega, FontRole::Numbers) => "mega_monospace_numbers",
        (Wendy, FontRole::ScreenEval) => "wendy_screenevaluation",
        (Mega, FontRole::ScreenEval) => "mega_screenevaluation",
        (Wendy, FontRole::Headline) => "wendy_white",
        (Mega, FontRole::Headline) => "mega_alpha",
        (Unprofessional, FontRole::Bold | FontRole::Header | FontRole::Footer) => {
            "unprofessional_small"
        }
        (Unprofessional, FontRole::Numbers) => "unprofessional_monospace_numbers",
        (Unprofessional, FontRole::ScreenEval) => "unprofessional_screenevaluation",
        (Unprofessional, FontRole::Headline) => "unprofessional_white",
    }
}

const fn mega_alpha_supports_char(c: char) -> bool {
    matches!(c,
        'A'..='Z' | 'a'..='z' | '0'..='9' |
        ' ' | '?' | '!' | '.' | ',' | ';' | ':' | '\'' | '"' |
        '+' | '=' | '-' | '_' | '<' | '>' | '[' | ']' |
        '@' | '#' | '$' | '%' | '^' | '&' | '(' | ')' | '{' | '}' |
        '/' | '\\'
    )
}

#[inline]
fn mega_alpha_supports(text: &str) -> bool {
    text.chars().all(mega_alpha_supports_char)
}

/// Resolve a font role with the Mega whole-string fallback policy.
///
/// For alphabetic roles under [`MachineFont::Mega`], text containing any glyph
/// Mega cannot render falls back to Wendy for the whole actor. This avoids
/// mixed Mega/Miso strings from per-glyph fallback.
#[must_use]
pub fn machine_font_key_for_text(
    machine_font: MachineFont,
    role: FontRole,
    text: &str,
) -> &'static str {
    match (machine_font, role) {
        (MachineFont::Mega, FontRole::Bold | FontRole::Header | FontRole::Footer)
            if !mega_alpha_supports(text) =>
        {
            "wendy"
        }
        _ => machine_font_key(machine_font, role),
    }
}

macro_rules! effect_assets {
    (
        $folder:literal,
        $title_suffix:literal,
        $gameplay_suffix:literal,
        $combo100_splode_suffix:literal,
        $combo100_minisplode_suffix:literal
    ) => {
        EffectAssets {
            titlemenu_flycenter: concat!(
                "visual_styles/",
                $folder,
                "/titlemenu_flycenter",
                $title_suffix,
                ".png"
            ),
            titlemenu_flytop: concat!(
                "visual_styles/",
                $folder,
                "/titlemenu_flytop",
                $title_suffix,
                ".png"
            ),
            titlemenu_flybottom: concat!(
                "visual_styles/",
                $folder,
                "/titlemenu_flybottom",
                $title_suffix,
                ".png"
            ),
            gameplayin_splode: concat!(
                "visual_styles/",
                $folder,
                "/gameplayin_splode",
                $gameplay_suffix,
                ".png"
            ),
            gameplayin_minisplode: concat!(
                "visual_styles/",
                $folder,
                "/gameplayin_minisplode",
                $gameplay_suffix,
                ".png"
            ),
            combo_100milestone_splode: concat!(
                "visual_styles/",
                $folder,
                "/combo_100milestone_splode",
                $combo100_splode_suffix,
                ".png"
            ),
            combo_100milestone_minisplode: concat!(
                "visual_styles/",
                $folder,
                "/combo_100milestone_minisplode",
                $combo100_minisplode_suffix,
                ".png"
            ),
            combo_1000milestone_swoosh: concat!(
                "visual_styles/",
                $folder,
                "/combo_1000milestone_swoosh.png"
            ),
        }
    };
}

pub const ASSETS: [Assets; VisualStyle::ALL.len()] = [
    Assets {
        select_color: "visual_styles/hearts/select_color.png",
        shared_background: "visual_styles/hearts/shared_background.png",
        effects: effect_assets!("hearts", "", "", "", ""),
        shared_background_video: None,
        menu_music: "assets/music/in_two (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/arrows/select_color.png",
        shared_background: "visual_styles/arrows/shared_background.png",
        effects: effect_assets!(
            "arrows",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)"
        ),
        shared_background_video: None,
        menu_music: "assets/music/halcyon farms (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/bears/select_color.png",
        shared_background: "visual_styles/bears/shared_background.png",
        effects: effect_assets!("bears", "", "", " (doubleres)", " (doubleres)"),
        shared_background_video: None,
        menu_music: "assets/music/vrtuous faults (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/ducks/select_color.png",
        shared_background: "visual_styles/ducks/shared_background.png",
        effects: effect_assets!("ducks", "", " (doubleres)", " (doubleres)", " (doubleres)"),
        shared_background_video: None,
        menu_music: "assets/music/Xuxa fami VRC6 (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/cats/select_color.png",
        shared_background: "visual_styles/cats/shared_background.png",
        effects: effect_assets!("cats", "", "", "", " (doubleres)"),
        shared_background_video: None,
        menu_music: "assets/music/Beanmania IIDX (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/spooky/select_color.png",
        shared_background: "visual_styles/spooky/shared_background.png",
        effects: effect_assets!(
            "spooky",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)"
        ),
        shared_background_video: None,
        menu_music: "assets/music/Spooky Scary Chiptunes (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/gay/select_color.png",
        shared_background: "visual_styles/gay/shared_background.png",
        effects: effect_assets!("gay", "", "", "", ""),
        shared_background_video: None,
        menu_music: "assets/music/Mystical Wheelbarrow Journey (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/stars/select_color.png",
        shared_background: "visual_styles/stars/shared_background.png",
        effects: effect_assets!(
            "stars",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)"
        ),
        shared_background_video: None,
        menu_music: "assets/music/Shooting Star - faux VRC6 remix (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/thonk/select_color.png",
        shared_background: "visual_styles/thonk/shared_background.png",
        effects: effect_assets!(
            "thonk",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)"
        ),
        shared_background_video: None,
        menu_music: "assets/music/Da Box of Kardboard Too (feat Naoki vs ZigZag) - TaroNuke Remix (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/technique/select_color.png",
        shared_background: "visual_styles/technique/shared_background.png",
        effects: effect_assets!(
            "technique",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)",
            " (doubleres)"
        ),
        shared_background_video: None,
        menu_music: "assets/music/Quaq (loop).ogg",
        select_color_size: [668, 566],
        shared_background_size: [2048, 2048],
    },
    Assets {
        select_color: "visual_styles/srpg9/select_color.png",
        shared_background: "visual_styles/srpg9/shared_background.png",
        effects: effect_assets!("srpg9", "", "", "", ""),
        shared_background_video: Some("assets/graphics/visual_styles/srpg9/background_video.mp4"),
        menu_music: "assets/music/SRPG9 (loop).ogg",
        select_color_size: [244, 244],
        shared_background_size: [1920, 1080],
    },
];

pub const SRPG10_ASSETS: Assets = Assets {
    select_color: "visual_styles/srpg10/select_color.png",
    shared_background: "visual_styles/srpg10/shared_background.png",
    effects: effect_assets!("srpg10", "", "", "", ""),
    shared_background_video: Some("assets/graphics/visual_styles/srpg10/background_video.mp4"),
    menu_music: "assets/music/SRPG10 (loop).ogg",
    select_color_size: [244, 219],
    shared_background_size: [2581, 1452],
};

pub const ECS15_ASSETS: Assets = Assets {
    select_color: "visual_styles/ecs15/select_color.png",
    shared_background: "visual_styles/ecs15/shared_background.png",
    effects: effect_assets!(
        "ecs15",
        " (doubleres)",
        " (doubleres)",
        " (doubleres)",
        " (doubleres)"
    ),
    shared_background_video: None,
    menu_music: "assets/music/ECS15 (loop).ogg",
    select_color_size: [668, 566],
    shared_background_size: [1920, 1080],
};

pub const ECS15_TITLE_LOGO: &str = "visual_styles/ecs15/title_logo.png";
pub const ECS15_EVAL_FAILED_SFX: &str = "assets/sounds/ecs15_eval_failed.ogg";
pub const ECS15_EVAL_PASSED_SFX: &str = "assets/sounds/ecs15_eval_passed.ogg";
pub const ECS15_GAMEOVER_MUSIC: &str = "assets/music/ECS15-GameOver.ogg";

/// Fixed UI cues prepared before the first screen accepts input.
pub const SFX_PATHS: &[&str] = &[
    "assets/sounds/boom.ogg",
    "assets/sounds/change.ogg",
    "assets/sounds/change_value.ogg",
    "assets/sounds/common_invalid.ogg",
    "assets/sounds/easier.ogg",
    "assets/sounds/expand.ogg",
    "assets/sounds/harder.ogg",
    "assets/sounds/next_row.ogg",
    "assets/sounds/prev_row.ogg",
    "assets/sounds/prompt.ogg",
    REQUESTLINE_CHIME_SFX,
    REQUESTLINE_COIN_SFX,
    REQUESTLINE_DINGDONG_SFX,
    REQUESTLINE_POP_SFX,
    REQUESTLINE_SELECTOR_SFX,
    "assets/sounds/screen_edit_marker.ogg",
    "assets/sounds/screen_edit_snap.ogg",
    "assets/sounds/screenshot.ogg",
    SRPG10_EVAL_FAILED_SFX,
    SRPG10_EVAL_PASSED_SFX,
    ECS15_EVAL_FAILED_SFX,
    ECS15_EVAL_PASSED_SFX,
    "assets/sounds/start.ogg",
    CONTENT_BROWSER_TEAR_SFX,
    "assets/sounds/unjoin.ogg",
];

/// The booster pack tearing open on the Rip Packs stage. The original's own
/// recording, kept as the WAV it ships as: the effect decoder reads WAV, and
/// it is under a second long.
pub const CONTENT_BROWSER_TEAR_SFX: &str = "assets/sounds/tear.wav";

pub(crate) const UI_CUES: [(deadsync_theme::UiCue, deadsync_theme::UiSound); 12] = {
    use deadsync_theme::{UiCue, UiSound::File};
    [
        (UiCue::Change, File("assets/sounds/change.ogg")),
        (UiCue::Confirm, File("assets/sounds/start.ogg")),
        (UiCue::Screenshot, File("assets/sounds/screenshot.ogg")),
        (UiCue::Wheel, File("assets/sounds/change.ogg")),
        (UiCue::NextRow, File("assets/sounds/next_row.ogg")),
        (UiCue::PreviousRow, File("assets/sounds/prev_row.ogg")),
        (UiCue::Value, File("assets/sounds/change_value.ogg")),
        (UiCue::Easier, File("assets/sounds/easier.ogg")),
        (UiCue::Harder, File("assets/sounds/harder.ogg")),
        (UiCue::Expand, File("assets/sounds/expand.ogg")),
        (UiCue::Invalid, File("assets/sounds/boom.ogg")),
        (UiCue::Unjoin, File("assets/sounds/unjoin.ogg")),
    ]
};

pub const SRPG10_TITLE_LOGO: &str = "srpg10_logo_main.png";
pub const SRPG10_EVAL_FAILED_SFX: &str = "assets/sounds/srpg10_eval_failed.ogg";
pub const SRPG10_EVAL_PASSED_SFX: &str = "assets/sounds/srpg10_eval_passed.ogg";
pub const SRPG10_GAMEOVER_MUSIC: &str = "assets/music/SRPG10-GameOver.ogg";
pub const SRPG10_EVAL_PAINT: &str = "visual_styles/srpg10/eval/paint.png";
pub const SRPG10_EVAL_RED_LINES: &str = "visual_styles/srpg10/eval/red_lines.png";
pub const SRPG10_EVAL_EXPEDITION_FAILED: &str = "visual_styles/srpg10/eval/expedition_failed.png";
pub const SRPG10_EVAL_PASS_BG: &str = "visual_styles/srpg10/eval/pass_bg.png";
pub const SRPG10_EVAL_GOLD_LEAF_BG: &str = "visual_styles/srpg10/eval/gold_leaf_background.png";
pub const SRPG10_EVAL_VICTORY: &str = "visual_styles/srpg10/eval/victory.png";

pub const SRPG10_EVAL_TEXTURES: [&str; 6] = [
    SRPG10_EVAL_PAINT,
    SRPG10_EVAL_RED_LINES,
    SRPG10_EVAL_EXPEDITION_FAILED,
    SRPG10_EVAL_PASS_BG,
    SRPG10_EVAL_GOLD_LEAF_BG,
    SRPG10_EVAL_VICTORY,
];

#[inline(always)]
#[must_use]
pub const fn for_style(style: VisualStyle) -> &'static Assets {
    &ASSETS[style_index(style)]
}

#[inline(always)]
#[must_use]
pub fn for_style_and_variant(style: VisualStyle, variant: SrpgVariant) -> &'static Assets {
    if style.is_srpg() {
        match variant {
            SrpgVariant::Srpg10 => return &SRPG10_ASSETS,
            SrpgVariant::Ecs15 => return &ECS15_ASSETS,
            SrpgVariant::Srpg9 => {}
        }
    }
    for_style(style)
}

#[inline(always)]
#[must_use]
pub const fn srpg10_active(style: VisualStyle, variant: SrpgVariant) -> bool {
    style.is_srpg() && matches!(variant, SrpgVariant::Srpg10)
}

#[inline(always)]
#[must_use]
pub const fn ecs15_active(style: VisualStyle, variant: SrpgVariant) -> bool {
    style.is_srpg() && matches!(variant, SrpgVariant::Ecs15)
}

/// Only the themed variants with a dedicated Game Over track start music there.
#[must_use]
pub const fn gameover_music_asset_path(
    style: VisualStyle,
    variant: SrpgVariant,
) -> Option<&'static str> {
    if ecs15_active(style, variant) {
        Some(ECS15_GAMEOVER_MUSIC)
    } else if srpg10_active(style, variant) {
        Some(SRPG10_GAMEOVER_MUSIC)
    } else {
        None
    }
}

#[inline(always)]
pub fn menu_music_asset_path(style: VisualStyle, variant: SrpgVariant) -> &'static str {
    for_style_and_variant(style, variant).menu_music
}

#[inline(always)]
pub const fn menu_music_folder_name(style: VisualStyle, variant: SrpgVariant) -> &'static str {
    if style.is_srpg() {
        variant.as_str()
    } else {
        style.as_str()
    }
}

pub fn menu_music_override_dir(style: VisualStyle, variant: SrpgVariant) -> String {
    format!(
        "assets/music/menu/{}",
        menu_music_folder_name(style, variant).to_ascii_lowercase()
    )
}

pub(crate) const HOLIDAY_MENU_MUSIC: &str = "assets/music/HolidayCheer (loop).ogg";
pub(crate) const HOLIDAY_SUMMARY_MUSIC: &str = "assets/music/jinglebells.ogg";

pub fn resolve_menu_music_path(
    style: VisualStyle,
    variant: SrpgVariant,
    holiday_active: bool,
    random_music_path: impl FnOnce(&str) -> Option<PathBuf>,
    resolve_asset_path: impl FnOnce(&str) -> PathBuf,
) -> PathBuf {
    let override_dir = menu_music_override_dir(style, variant);
    random_music_path(&override_dir).unwrap_or_else(|| {
        let bundled_path = if holiday_active && style != VisualStyle::Thonk {
            HOLIDAY_MENU_MUSIC
        } else {
            menu_music_asset_path(style, variant)
        };
        resolve_asset_path(bundled_path)
    })
}

pub fn all_assets() -> impl Iterator<Item = &'static Assets> {
    ASSETS.iter().chain([&SRPG10_ASSETS, &ECS15_ASSETS])
}

pub fn initial_texture_assets() -> impl Iterator<Item = TextureAssetSpec> {
    BASE_TEXTURE_ASSETS
        .iter()
        .copied()
        .chain(all_assets().flat_map(|asset| {
            [
                texture_asset(asset.select_color),
                texture_asset(asset.shared_background),
                texture_asset(asset.effects.titlemenu_flycenter),
                texture_asset(asset.effects.titlemenu_flytop),
                texture_asset(asset.effects.titlemenu_flybottom),
                texture_asset(asset.effects.gameplayin_splode),
                texture_asset(asset.effects.gameplayin_minisplode),
                texture_asset(asset.effects.combo_100milestone_splode),
                texture_asset(asset.effects.combo_100milestone_minisplode),
                texture_asset(asset.effects.combo_1000milestone_swoosh),
            ]
            .into_iter()
        }))
        .chain(SRPG10_EVAL_TEXTURES.into_iter().map(texture_asset))
        .chain(std::iter::once(texture_asset(ECS15_TITLE_LOGO)))
        .chain(GRADE_TEXTURE_ASSETS.iter().copied())
        .chain(SUBMIT_TEXTURE_ASSETS.iter().copied())
        .chain(CONTENT_BROWSER_TEXTURE_ASSETS.iter().copied())
}

#[inline(always)]
#[must_use]
pub fn effect_zoom_scale(texture_key: &str) -> f32 {
    if texture_key.contains("doubleres") {
        0.5
    } else {
        1.0
    }
}

#[inline(always)]
#[must_use]
pub const fn srpg10_faction_name(color_index: i32) -> &'static str {
    match color_index.rem_euclid(12) {
        0..=2 => "Unaffiliated",
        3..=5 => "Democratic People's Republic of Timing",
        6..=8 => "Footspeed Empire",
        _ => "Stamina Nation",
    }
}

#[inline(always)]
#[must_use]
pub fn is_shared_background_texture(key: &str) -> bool {
    all_assets().any(|asset| asset.shared_background == key)
}

#[inline(always)]
pub fn texture_needs_repeat_sampler(key: &str) -> bool {
    matches!(
        key,
        "swoosh.png"
            | "graphics/menu_bg_technique/square.png"
            | "graphics/menu_bg_technique/arrow_tex.png#itg-model"
            | "graphics/menu_bg_technique/white_tex.png#itg-model"
            | "grades/goldstar (stretch).png"
    ) || key == GOLF_PANE_PATTERN_TEXTURE
        || is_shared_background_texture(key)
}

pub fn bundled_music_asset_paths() -> impl Iterator<Item = &'static str> {
    [
        "assets/music/select_course (loop).ogg",
        "assets/music/credits.ogg",
        SRPG10_GAMEOVER_MUSIC,
        ECS15_GAMEOVER_MUSIC,
        HOLIDAY_MENU_MUSIC,
        HOLIDAY_SUMMARY_MUSIC,
    ]
    .into_iter()
    .chain(all_assets().map(|assets| assets.menu_music))
}

const fn style_index(style: VisualStyle) -> usize {
    match style {
        VisualStyle::Hearts => 0,
        VisualStyle::Arrows => 1,
        VisualStyle::Bears => 2,
        VisualStyle::Ducks => 3,
        VisualStyle::Cats => 4,
        VisualStyle::Spooky => 5,
        VisualStyle::Gay => 6,
        VisualStyle::Stars => 7,
        VisualStyle::Thonk => 8,
        VisualStyle::Technique => 9,
        VisualStyle::Srpg9 => 10,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_font_key_normal_matches_the_selected_family() {
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::Normal),
            "miso"
        );
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::Normal),
            "miso"
        );
        assert_eq!(
            machine_font_key(MachineFont::Unprofessional, FontRole::Normal),
            "miso_unprofessional"
        );
    }

    #[test]
    fn unprofessional_roles_load_the_original_font_pages() {
        let project_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let asset_roots = [project_root.join("assets")];
        let specs = FONT_ASSETS
            .iter()
            .copied()
            .filter(|spec| spec.name.contains("unprofessional"));
        let parsed = deadlib_assets::parse_font_asset_specs(specs, &asset_roots, |path| {
            project_root.join(path)
        })
        .expect("parse original Unprofessional font assets and imports");
        assert_eq!(parsed.len(), 7);
        for role in [
            FontRole::Normal,
            FontRole::Bold,
            FontRole::Header,
            FontRole::Footer,
            FontRole::Numbers,
            FontRole::ScreenEval,
            FontRole::Headline,
        ] {
            let key = machine_font_key(MachineFont::Unprofessional, role);
            let font = parsed
                .iter()
                .find(|font| font.name == key)
                .expect("registered role");
            let glyph = font.font.glyph_map.get(&'1').expect("authored digit");
            assert!(
                glyph.texture_key.contains("Unprofessional/")
                    || glyph.texture_key.contains("miso/_miso unprof"),
                "{role:?} must use the original Unprofessional sheet"
            );
            assert!(font.required_textures.iter().all(|path| path.is_file()));
        }
    }

    #[test]
    fn machine_font_key_wendy_routes_to_wendy_family() {
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::Bold),
            "wendy"
        );
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::Header),
            "wendy"
        );
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::Footer),
            "wendy"
        );
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::Numbers),
            "wendy_monospace_numbers"
        );
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::ScreenEval),
            "wendy_screenevaluation"
        );
        assert_eq!(
            machine_font_key(MachineFont::Wendy, FontRole::Headline),
            "wendy_white"
        );
    }

    #[test]
    fn machine_font_key_mega_routes_to_mega_family() {
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::Bold),
            "mega_alpha"
        );
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::Header),
            "mega_alpha"
        );
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::Footer),
            "mega_alpha"
        );
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::Numbers),
            "mega_monospace_numbers"
        );
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::ScreenEval),
            "mega_screenevaluation"
        );
        assert_eq!(
            machine_font_key(MachineFont::Mega, FontRole::Headline),
            "mega_alpha"
        );
    }

    #[test]
    fn machine_font_key_for_text_passes_through_when_wendy() {
        for role in [
            FontRole::Normal,
            FontRole::Bold,
            FontRole::Header,
            FontRole::Footer,
            FontRole::Numbers,
            FontRole::ScreenEval,
        ] {
            assert_eq!(
                machine_font_key_for_text(MachineFont::Wendy, role, "anything"),
                machine_font_key(MachineFont::Wendy, role),
                "role={role:?}"
            );
        }
    }

    #[test]
    fn machine_font_key_for_text_uses_mega_alpha_for_ascii() {
        assert_eq!(
            machine_font_key_for_text(MachineFont::Mega, FontRole::Header, "Select Music"),
            "mega_alpha"
        );
        assert_eq!(
            machine_font_key_for_text(MachineFont::Mega, FontRole::Footer, "Press Start"),
            "mega_alpha"
        );
    }

    #[test]
    fn machine_font_key_for_text_falls_back_wholesale_for_unsupported_chars() {
        assert_eq!(
            machine_font_key_for_text(
                MachineFont::Mega,
                FontRole::Header,
                "\u{30ea}\u{30ba}\u{30e0}"
            ),
            "wendy"
        );
        assert_eq!(
            machine_font_key_for_text(
                MachineFont::Mega,
                FontRole::Footer,
                "\u{25d0} \u{2714} \u{2298}"
            ),
            "wendy"
        );
        assert_eq!(
            machine_font_key_for_text(MachineFont::Mega, FontRole::Bold, "Hello\u{2014}World"),
            "wendy"
        );
    }

    #[test]
    fn machine_font_key_for_text_keeps_numeric_roles_on_mega_unconditionally() {
        assert_eq!(
            machine_font_key_for_text(
                MachineFont::Mega,
                FontRole::Numbers,
                "\u{30ea}\u{30ba}\u{30e0}"
            ),
            "mega_monospace_numbers"
        );
        assert_eq!(
            machine_font_key_for_text(
                MachineFont::Mega,
                FontRole::ScreenEval,
                "\u{30ea}\u{30ba}\u{30e0}"
            ),
            "mega_screenevaluation"
        );
    }

    #[test]
    fn visual_styles_have_matching_asset_rows() {
        for style in VisualStyle::ALL {
            let assets = for_style(style);
            assert!(!assets.select_color.is_empty());
            assert!(!assets.shared_background.is_empty());
            assert!(!assets.menu_music.is_empty());
        }
    }

    #[test]
    fn srpg10_variant_uses_srpg10_assets() {
        assert_eq!(
            for_style_and_variant(VisualStyle::Srpg9, SrpgVariant::Srpg10).menu_music,
            "assets/music/SRPG10 (loop).ogg"
        );
        assert_eq!(
            for_style_and_variant(VisualStyle::Hearts, SrpgVariant::Srpg10).menu_music,
            for_style(VisualStyle::Hearts).menu_music
        );
    }

    #[test]
    fn ecs15_variant_selects_only_its_theme_and_bundled_media() {
        assert_eq!(
            for_style_and_variant(VisualStyle::Srpg9, SrpgVariant::Ecs15),
            &ECS15_ASSETS
        );
        for style in VisualStyle::ALL {
            assert_eq!(ecs15_active(style, SrpgVariant::Ecs15), style.is_srpg());
            if !style.is_srpg() {
                assert_eq!(
                    for_style_and_variant(style, SrpgVariant::Ecs15),
                    for_style(style)
                );
                assert_eq!(gameover_music_asset_path(style, SrpgVariant::Ecs15), None);
            }
        }
        assert!(!srpg10_active(VisualStyle::Srpg9, SrpgVariant::Ecs15));
        assert_eq!(
            gameover_music_asset_path(VisualStyle::Srpg9, SrpgVariant::Ecs15),
            Some(ECS15_GAMEOVER_MUSIC)
        );
        assert_eq!(
            menu_music_override_dir(VisualStyle::Srpg9, SrpgVariant::Ecs15),
            "assets/music/menu/ecs15"
        );
        assert!(ECS15_ASSETS.shared_background_video.is_none());

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        for asset in
            initial_texture_assets().filter(|asset| asset.key.starts_with("visual_styles/ecs15/"))
        {
            assert!(
                root.join("assets/graphics").join(asset.key).is_file(),
                "{}",
                asset.key
            );
        }
        assert!(initial_texture_assets().any(|asset| asset.key == ECS15_TITLE_LOGO));
        for path in [
            ECS15_ASSETS.menu_music,
            ECS15_GAMEOVER_MUSIC,
            ECS15_EVAL_PASSED_SFX,
            ECS15_EVAL_FAILED_SFX,
        ] {
            assert!(root.join(path).is_file(), "{path}");
        }
        assert!(bundled_music_asset_paths().any(|path| path == ECS15_GAMEOVER_MUSIC));
        assert!(SFX_PATHS.contains(&ECS15_EVAL_PASSED_SFX));
        for sound in deadsync_config::requestline::RequestlineSound::ALL {
            if let Some(path) =
                crate::screens::components::shared::requestline_style::sound_path(sound)
            {
                assert!(SFX_PATHS.contains(&path), "{path} is not prepared");
            }
        }
        assert!(SFX_PATHS.contains(&ECS15_EVAL_FAILED_SFX));
    }

    #[test]
    fn srpg10_selectors_only_enable_for_srpg_style_and_variant() {
        assert!(srpg10_active(VisualStyle::Srpg9, SrpgVariant::Srpg10));
        assert!(!srpg10_active(VisualStyle::Srpg9, SrpgVariant::Srpg9));
        assert!(!srpg10_active(VisualStyle::Hearts, SrpgVariant::Srpg10));
    }

    #[test]
    fn menu_music_selector_ignores_variant_for_non_srpg_styles() {
        assert_eq!(
            menu_music_asset_path(VisualStyle::Hearts, SrpgVariant::Srpg10),
            for_style(VisualStyle::Hearts).menu_music
        );
    }

    #[test]
    fn menu_music_folder_name_uses_srpg_variant_folder() {
        assert_eq!(
            menu_music_folder_name(VisualStyle::Srpg9, SrpgVariant::Srpg10),
            "SRPG10"
        );
        assert_eq!(
            menu_music_folder_name(VisualStyle::Srpg9, SrpgVariant::Srpg9),
            "SRPG9"
        );
        assert_eq!(
            menu_music_folder_name(VisualStyle::Hearts, SrpgVariant::Srpg10),
            "Hearts"
        );
    }

    #[test]
    fn menu_music_override_dir_uses_lowercase_folder_name() {
        assert_eq!(
            menu_music_override_dir(VisualStyle::Srpg9, SrpgVariant::Srpg10),
            "assets/music/menu/srpg10"
        );
        assert_eq!(
            menu_music_override_dir(VisualStyle::Hearts, SrpgVariant::Srpg9),
            "assets/music/menu/hearts"
        );
    }

    #[test]
    fn resolve_menu_music_path_prefers_override_folder_pick() {
        for holiday_active in [false, true] {
            let resolved = resolve_menu_music_path(
                VisualStyle::Hearts,
                SrpgVariant::Srpg9,
                holiday_active,
                |folder| Some(PathBuf::from(format!("{folder}/custom.ogg"))),
                |path| PathBuf::from(path),
            );

            assert_eq!(
                resolved,
                PathBuf::from("assets/music/menu/hearts/custom.ogg")
            );
        }
    }

    #[test]
    fn resolve_menu_music_path_falls_back_to_style_asset() {
        let resolved = resolve_menu_music_path(
            VisualStyle::Hearts,
            SrpgVariant::Srpg9,
            false,
            |_| None,
            |path| PathBuf::from(path),
        );

        assert_eq!(resolved, PathBuf::from("assets/music/in_two (loop).ogg"));
    }

    #[test]
    fn holiday_menu_music_replaces_bundled_styles_except_thonk() {
        for style in VisualStyle::ALL {
            let resolved = resolve_menu_music_path(
                style,
                SrpgVariant::Srpg10,
                true,
                |_| None,
                |path| PathBuf::from(path),
            );
            let expected = if style == VisualStyle::Thonk {
                menu_music_asset_path(style, SrpgVariant::Srpg10)
            } else {
                HOLIDAY_MENU_MUSIC
            };
            assert_eq!(resolved, PathBuf::from(expected));
        }
    }

    #[test]
    fn bundled_music_assets_are_deduped_by_callers_not_table() {
        let paths: Vec<_> = bundled_music_asset_paths().collect();
        assert!(paths.contains(&SRPG10_GAMEOVER_MUSIC));
        assert!(paths.contains(&"assets/music/in_two (loop).ogg"));
        assert!(paths.contains(&HOLIDAY_MENU_MUSIC));
        assert!(paths.contains(&HOLIDAY_SUMMARY_MUSIC));
    }

    #[test]
    fn initial_font_assets_include_runtime_fallback_chain() {
        let fallback = |name: &str| {
            FONT_ASSETS
                .iter()
                .find(|spec| spec.name == name)
                .and_then(|spec| spec.fallback_font_name)
        };
        assert_eq!(fallback("miso"), Some("game"));
        assert_eq!(fallback("game"), Some("cjk"));
        assert_eq!(fallback("cjk"), Some("emoji"));
        assert_eq!(fallback("mega_alpha"), Some("miso"));
        assert_eq!(fallback("miso_unprofessional"), Some("game"));
        assert_eq!(
            fallback("unprofessional_small"),
            Some("miso_unprofessional")
        );
    }

    #[test]
    fn mega_initials_use_nameentry_glyphs() {
        let project_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let asset_roots = [project_root.join("assets")];
        let spec = *FONT_ASSETS
            .iter()
            .find(|spec| spec.name == "mega_alpha")
            .expect("Mega font spec");
        let mut parsed = deadlib_assets::parse_font_asset_specs([spec], &asset_roots, |path| {
            project_root.join(path)
        })
        .expect("parse bundled Mega font");
        let parsed = parsed.pop().expect("parsed Mega font");
        let page = "fonts/Mega/_mega font [nameentry] 2x1 (res 80x80).png";

        // Both actions must override the imported button/default glyphs. The
        // authored page has accept on the left and delete on the right.
        for (marker, frame) in [("&OK;", 0), ("&BACK;", 1)] {
            let text = deadlib_present::font::replace_markers(marker);
            let ch = text.chars().next().expect("action marker glyph");
            let glyph = parsed.font.glyph_map.get(&ch).expect("local action glyph");
            assert_eq!(glyph.texture_key.as_ref(), page);
            assert_eq!((glyph.uv_offset[0] * 2.0).round() as u32, frame);
        }
        assert!(
            parsed
                .required_textures
                .iter()
                .any(|path| path.ends_with(page))
        );
    }

    #[test]
    fn nested_combo_fonts_inherit_common_default_glyph() {
        let project_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let asset_roots = [project_root.join("assets")];
        let spec = *FONT_ASSETS
            .iter()
            .find(|spec| spec.name == "combo_arial_rounded")
            .expect("Arial Rounded font spec");
        let mut parsed = deadlib_assets::parse_font_asset_specs([spec], &asset_roots, |path| {
            project_root.join(path)
        })
        .expect("parse Arial Rounded with Common default");
        let font = parsed.pop().expect("parsed Arial Rounded font").font;
        let mut fonts = deadlib_present::font::FontMap::default();
        fonts.insert(spec.name, font);
        deadlib_present::font::refresh_chain_keys(&mut fonts);
        let font = fonts.get(spec.name).expect("registered Arial Rounded font");
        let default = font.default_glyph.as_ref().expect("default glyph");
        let plus = deadlib_present::font::find_glyph(font, '+', &fonts)
            .expect("resolved missing plus glyph");

        assert_eq!(default.texture_key.as_ref(), "fonts/Common default 2x1.png");
        assert_eq!(plus.texture_key, default.texture_key);
        assert_ne!(
            default.texture_key,
            font.glyph_map
                .get(&'1')
                .expect("Arial Rounded digit 1")
                .texture_key
        );
        assert!(!font.glyph_map.contains_key(&'+'));
    }

    #[test]
    fn initial_texture_assets_include_base_and_theme_catalogs() {
        let assets: Vec<_> = initial_texture_assets().collect();
        assert!(assets.iter().any(|asset| asset.key == "logo.png"));
        assert!(assets.iter().any(|asset| asset.key == "heart.png"));
        assert!(assets.iter().any(|asset| asset.key == SRPG10_TITLE_LOGO));
        assert!(
            assets
                .iter()
                .any(|asset| asset.key == SRPG10_ASSETS.shared_background)
        );
    }

    #[test]
    fn repeat_sampler_policy_includes_stretched_and_shared_textures() {
        assert!(texture_needs_repeat_sampler(
            "grades/goldstar (stretch).png"
        ));
        assert!(texture_needs_repeat_sampler(ASSETS[0].shared_background));
        assert!(texture_needs_repeat_sampler(GOLF_PANE_PATTERN_TEXTURE));
        assert!(!texture_needs_repeat_sampler("logo.png"));
    }

    #[test]
    fn golf_pane_pattern_is_preloaded() {
        assert!(initial_texture_assets().any(|asset| asset.key == GOLF_PANE_PATTERN_TEXTURE));
    }
}
