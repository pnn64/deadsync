use crate::act;
use crate::fonts::machine_font_key_for_text;
use crate::views::{ScreenBarBackgroundView, SimplyLoveVisualPolicyView};
use deadlib_present::actors::{self, Actor, Background, SizeSpec};
use deadlib_present::cache::{SharedStrCache, cached_shared_str, shared_str_cache_with_capacity};
use deadlib_present::space;
use deadlib_present::space::{screen_center_x, screen_height, screen_width};
use deadsync_theme::FontRole;
use std::cell::RefCell;
use std::sync::Arc;

// --- Constants ---
pub const BAR_H: f32 = 32.0;
const AVATAR_SIZE: f32 = 32.0;
const TEXT_CACHE_LIMIT: usize = 512;

// --- Positioning for the main title on the top bar when left-aligned ---
const TOP_TITLE_OFFSET_X: f32 = 10.0;
const TOP_TITLE_OFFSET_Y: f32 = 15.0;

thread_local! {
    static STR_REF_CACHE: RefCell<SharedStrCache> =
        RefCell::new(shared_str_cache_with_capacity(64));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScreenBarPosition {
    Top,
    Bottom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScreenBarTitlePlacement {
    Left,
    Center,
}

#[derive(Clone, Copy)]
enum ScreenBarContext {
    Normal,
    SelectMusic,
    NoBackground,
    TitleMenu,
}

#[derive(Clone, Copy)]
pub struct AvatarParams<'a> {
    pub texture_key: &'a str,
}

#[derive(Clone, Copy)]
pub struct ScreenBarParams<'a> {
    pub title: &'a str,
    pub title_placement: ScreenBarTitlePlacement,
    pub position: ScreenBarPosition,
    pub transparent: bool,

    // Optional extra texts:
    // • Top bar: these are rendered in Wendy at TOP_BAR_TITLE_PX.
    // • Bottom bar: these are rendered in Miso at SIDE_TEXT_PX with SIDE_TEXT_MARGIN.
    pub left_text: Option<&'a str>,
    pub center_text: Option<&'a str>,
    pub right_text: Option<&'a str>,

    pub left_avatar: Option<AvatarParams<'a>>,
    pub right_avatar: Option<AvatarParams<'a>>,

    pub fg_color: [f32; 4], // text color
    pub visual_policy: SimplyLoveVisualPolicyView,
}

struct CachedScreenBar {
    title: Arc<str>,
    title_placement: ScreenBarTitlePlacement,
    transparent: bool,
    left_text: Option<Arc<str>>,
    center_text: Option<Arc<str>>,
    right_text: Option<Arc<str>>,
    left_avatar: Option<Arc<str>>,
    right_avatar: Option<Arc<str>>,
    fg_color: [f32; 4],
    visual_policy: SimplyLoveVisualPolicyView,
    screen_size_bits: [u32; 2],
    actor: Actor,
}

impl CachedScreenBar {
    fn matches(&self, params: ScreenBarParams<'_>) -> bool {
        self.title.as_ref() == params.title
            && self.title_placement == params.title_placement
            && self.transparent == params.transparent
            && self.left_text.as_deref() == params.left_text
            && self.center_text.as_deref() == params.center_text
            && self.right_text.as_deref() == params.right_text
            && self.left_avatar.as_deref() == params.left_avatar.map(|avatar| avatar.texture_key)
            && self.right_avatar.as_deref() == params.right_avatar.map(|avatar| avatar.texture_key)
            && self.fg_color == params.fg_color
            && self.visual_policy == params.visual_policy
            && self.screen_size_bits == current_screen_size_bits()
    }

    fn new(params: ScreenBarParams<'_>, actor: Actor) -> Self {
        Self {
            title: cached_str_ref(params.title),
            title_placement: params.title_placement,
            transparent: params.transparent,
            left_text: params.left_text.map(cached_str_ref),
            center_text: params.center_text.map(cached_str_ref),
            right_text: params.right_text.map(cached_str_ref),
            left_avatar: params
                .left_avatar
                .map(|avatar| cached_str_ref(avatar.texture_key)),
            right_avatar: params
                .right_avatar
                .map(|avatar| cached_str_ref(avatar.texture_key)),
            fg_color: params.fg_color,
            visual_policy: params.visual_policy,
            screen_size_bits: current_screen_size_bits(),
            actor,
        }
    }
}

thread_local! {
    // One bounded entry for each context/position pair. Only the active screen
    // normally touches a slot, so unchanged frames are an Arc clone and key
    // comparison. Screen/config transitions replace the relevant entry in
    // place; there is no growth, eviction work, or background destruction.
    static SCREEN_BAR_CACHE: RefCell<[Option<CachedScreenBar>; 8]> =
        const { RefCell::new([None, None, None, None, None, None, None, None]) };
}

#[inline(always)]
fn current_screen_size_bits() -> [u32; 2] {
    [screen_width().to_bits(), screen_height().to_bits()]
}

/// Where the footer's player names sit: their margin in from the screen
/// edge, and their zoom.
#[must_use]
pub fn footer_side_text_metrics() -> (f32, f32) {
    (wide_scale(38.0, 45.0), wide_scale(0.8, 0.9))
}

/// Helper to select a scale factor based on screen aspect ratio.
fn wide_scale(normal: f32, wide: f32) -> f32 {
    if space::is_wide() { wide } else { normal }
}

#[inline(always)]
fn cached_str_ref(text: &str) -> Arc<str> {
    cached_shared_str(&STR_REF_CACHE, text, TEXT_CACHE_LIMIT)
}

const fn bar_background(
    transparent: bool,
    context: ScreenBarContext,
    policy: SimplyLoveVisualPolicyView,
) -> Option<Background> {
    if matches!(
        context,
        ScreenBarContext::TitleMenu | ScreenBarContext::NoBackground
    ) {
        return None;
    }

    match policy.screen_bar {
        ScreenBarBackgroundView::Default if transparent => None,
        ScreenBarBackgroundView::Default if policy.holiday_cheer => {
            Some(Background::Color([0.0, 0.0, 0.0, 0.9]))
        }
        ScreenBarBackgroundView::Default => Some(Background::Color(
            deadlib_present::color::rgba_hex("#a6a6a6"),
        )),
        ScreenBarBackgroundView::Colored(rgba) => Some(Background::Color(rgba)),
        ScreenBarBackgroundView::Transparent
            if matches!(context, ScreenBarContext::SelectMusic) =>
        {
            Some(Background::Color([0.0, 0.0, 0.0, 0.5]))
        }
        ScreenBarBackgroundView::Transparent => None,
    }
}

#[must_use]
pub fn build_select_music(params: ScreenBarParams) -> Actor {
    build_cached_with_context(params, ScreenBarContext::SelectMusic)
}

/// Retains a normal screen bar across unchanged frames.
///
/// The cache is deliberately bounded to one entry per context/position pair.
/// A hit performs no allocation; a miss synchronously replaces the old actor
/// tree on the game thread.
#[must_use]
pub fn build(params: ScreenBarParams) -> Actor {
    build_cached_with_context(params, ScreenBarContext::Normal)
}

fn build_cached_with_context(params: ScreenBarParams, context: ScreenBarContext) -> Actor {
    let context_slot = match context {
        ScreenBarContext::Normal => 0,
        ScreenBarContext::SelectMusic => 1,
        ScreenBarContext::NoBackground => 2,
        ScreenBarContext::TitleMenu => 3,
    };
    let position_slot = match params.position {
        ScreenBarPosition::Top => 0,
        ScreenBarPosition::Bottom => 1,
    };
    let slot = context_slot * 2 + position_slot;
    SCREEN_BAR_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(cached) = cache[slot].as_ref()
            && cached.matches(params)
        {
            return cached.actor.clone();
        }

        let actor = shared_frame(build_with_context(params, context));
        cache[slot] = Some(CachedScreenBar::new(params, actor.clone()));
        actor
    })
}

fn shared_frame(actor: Actor) -> Actor {
    let Actor::Frame {
        align,
        offset,
        size,
        children,
        background,
        z,
    } = actor
    else {
        unreachable!("screen bar builders always return frames");
    };
    Actor::SharedFrame {
        align,
        offset,
        size,
        children: Arc::from(children),
        background,
        z,
        tint: [1.0; 4],
        blend: None,
    }
}

/// Retains a title-menu screen bar across unchanged frames.
#[must_use]
pub fn build_title_menu(params: ScreenBarParams) -> Actor {
    build_cached_with_context(params, ScreenBarContext::TitleMenu)
}

/// Retains a background-free screen bar across unchanged frames.
#[must_use]
pub fn build_no_background(params: ScreenBarParams) -> Actor {
    build_cached_with_context(params, ScreenBarContext::NoBackground)
}

fn build_with_context(params: ScreenBarParams, context: ScreenBarContext) -> Actor {
    // Base placement per bar (height & anchor)
    let (align, offset) = match params.position {
        ScreenBarPosition::Top => ([0.0, 0.0], [0.0, 0.0]),
        ScreenBarPosition::Bottom => ([0.0, 1.0], [0.0, screen_height()]),
    };

    let background = bar_background(params.transparent, context, params.visual_policy);

    let mut children = Vec::with_capacity(4);
    let title = cached_str_ref(params.title);
    let left_text = params.left_text.map(cached_str_ref);
    let center_text = params.center_text.map(cached_str_ref);
    let right_text = params.right_text.map(cached_str_ref);

    // All titles (Wendy font) use the same aspect-ratio-dependent scaling.
    let title_scale = wide_scale(0.5, 0.6);

    match params.position {
        /* ============================== TOP BAR ============================== */
        ScreenBarPosition::Top => {
            // The main title (Wendy font) is the only text on the top bar.
            let (title_align, title_xy, title_horiz_align) = match params.title_placement {
                ScreenBarTitlePlacement::Left => {
                    // Positioned relative to the bar's top-left corner.
                    // The pivot is at the text's vertical center (0.5), matching SM behavior.
                    (
                        [0.0, 0.5],
                        [TOP_TITLE_OFFSET_X, TOP_TITLE_OFFSET_Y],
                        actors::TextAlign::Left,
                    )
                }
                ScreenBarTitlePlacement::Center => {
                    // Centered perfectly within the bar.
                    (
                        [0.5, 0.5],
                        [screen_center_x(), 0.5 * BAR_H],
                        actors::TextAlign::Center,
                    )
                }
            };

            // Create the actor first without the horizalign, then modify it.
            let title_font = machine_font_key_for_text(
                params.visual_policy.machine_font,
                FontRole::Header,
                &title,
            );
            let mut title_actor = act!(text:
                align(title_align[0], title_align[1]):
                xy(title_xy[0], title_xy[1]):
                zoom(title_scale):
                z(2):
                diffuse(params.fg_color[0], params.fg_color[1], params.fg_color[2], params.fg_color[3]):
                font(title_font): settext(title.clone())
            );

            // Now, apply the alignment from the variable.
            if let Actor::Text { align_text, .. } = &mut title_actor {
                *align_text = title_horiz_align;
            }

            children.push(title_actor);
        }

        /* ============================ BOTTOM BAR ============================ */
        ScreenBarPosition::Bottom => {
            // Center title (Wendy by default; Mega when MachineFont = Mega).
            let bottom_title_font = machine_font_key_for_text(
                params.visual_policy.machine_font,
                FontRole::Header,
                &title,
            );
            children.push(act!(text:
                align(0.5, 0.5):
                xy(screen_center_x(), 16.0):
                zoom(0.5):
                z(2):
                diffuse(params.fg_color[0], params.fg_color[1], params.fg_color[2], params.fg_color[3]):
                font(bottom_title_font): settext(title): horizalign(center)
            ));

            // Small side texts (Miso), positioned like Simply Love credits
            let (margin_x, text_zoom) = footer_side_text_metrics();

            if let Some(avatar) = params.left_avatar {
                children.push(act!(sprite(avatar.texture_key):
                    align(0.0, 1.0):
                    xy(0.0, BAR_H):
                    setsize(AVATAR_SIZE, AVATAR_SIZE):
                    z(2)
                ));
            }
            if let Some(avatar) = params.right_avatar {
                children.push(act!(sprite(avatar.texture_key):
                    align(1.0, 1.0):
                    xy(screen_width(), BAR_H):
                    setsize(AVATAR_SIZE, AVATAR_SIZE):
                    z(2)
                ));
            }

            if let Some(text) = left_text {
                children.push(act!(text:
                    align(0.0, 1.0): // horizalign,left; vertalign,bottom
                    xy(margin_x, BAR_H - 9.0):
                    zoom(text_zoom):
                    z(2):
                    diffuse(params.fg_color[0], params.fg_color[1], params.fg_color[2], params.fg_color[3]):
                    font("miso"): settext(text): horizalign(left)
                ));
            }
            if let Some(text) = center_text {
                children.push(act!(text:
                    align(0.5, 1.0): // horizalign,center; vertalign,bottom
                    xy(screen_center_x(), BAR_H - 9.0):
                    zoom(text_zoom):
                    z(2):
                    diffuse(params.fg_color[0], params.fg_color[1], params.fg_color[2], params.fg_color[3]):
                    font("miso"): settext(text): horizalign(center)
                ));
            }
            if let Some(text) = right_text {
                children.push(act!(text:
                    align(1.0, 1.0): // horizalign,right; vertalign,bottom
                    xy(screen_width() - margin_x, BAR_H - 9.0):
                    zoom(text_zoom):
                    z(2):
                    diffuse(params.fg_color[0], params.fg_color[1], params.fg_color[2], params.fg_color[3]):
                    font("miso"): settext(text): horizalign(right)
                ));
            }
        }
    }

    Actor::Frame {
        align,
        offset,
        size: [SizeSpec::Fill, SizeSpec::Px(BAR_H)],
        children,
        background,
        z: 120i16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_bar_params() -> ScreenBarParams<'static> {
        ScreenBarParams {
            title: "",
            title_placement: ScreenBarTitlePlacement::Center,
            position: ScreenBarPosition::Bottom,
            transparent: false,
            left_text: None,
            center_text: None,
            right_text: None,
            left_avatar: None,
            right_avatar: None,
            fg_color: [1.0; 4],
            visual_policy: crate::views::SimplyLoveVisualPolicyView::default(),
        }
    }

    #[test]
    fn no_background_bar_has_no_frame_background() {
        let actor = build_no_background(empty_bar_params());
        let Actor::SharedFrame { background, .. } = actor else {
            panic!("screen bar should build a shared frame");
        };
        assert!(background.is_none());
    }

    #[test]
    fn colored_bar_uses_prepared_rgba() {
        let mut params = empty_bar_params();
        params.visual_policy.screen_bar = ScreenBarBackgroundView::Colored([0.1, 0.2, 0.3, 1.0]);
        let Actor::SharedFrame { background, .. } = build(params) else {
            panic!("screen bar should build a shared frame");
        };
        assert!(matches!(
            background,
            Some(Background::Color([0.1, 0.2, 0.3, 1.0]))
        ));
    }

    #[test]
    fn holiday_darkens_default_bars_but_respects_custom_colors() {
        let mut params = empty_bar_params();
        params.visual_policy.holiday_cheer = true;
        assert!(matches!(
            bar_background(false, ScreenBarContext::Normal, params.visual_policy),
            Some(Background::Color([0.0, 0.0, 0.0, 0.9]))
        ));
        params.visual_policy.screen_bar = ScreenBarBackgroundView::Colored([0.1, 0.2, 0.3, 1.0]);
        assert!(matches!(
            bar_background(false, ScreenBarContext::Normal, params.visual_policy),
            Some(Background::Color([0.1, 0.2, 0.3, 1.0]))
        ));
    }

    #[test]
    fn shared_bar_preserves_frame_content() {
        let params = empty_bar_params();
        let Actor::Frame {
            children: frame_children,
            background: frame_background,
            ..
        } = build_with_context(params, ScreenBarContext::Normal)
        else {
            panic!("screen bar should build a frame");
        };
        let Actor::SharedFrame {
            children,
            background,
            tint,
            blend,
            ..
        } = build(params)
        else {
            panic!("shared screen bar should build a shared frame");
        };

        assert_eq!(
            format!("{frame_children:?}"),
            format!("{:?}", children.as_ref())
        );
        assert_eq!(format!("{frame_background:?}"), format!("{background:?}"));
        assert_eq!(tint, [1.0; 4]);
        assert_eq!(blend, None);
    }

    #[test]
    fn transparent_select_music_bar_keeps_reference_scrim() {
        let mut params = empty_bar_params();
        params.visual_policy.screen_bar = ScreenBarBackgroundView::Transparent;
        let Actor::SharedFrame { background, .. } = build_select_music(params) else {
            panic!("screen bar should build a frame");
        };
        assert!(matches!(
            background,
            Some(Background::Color([0.0, 0.0, 0.0, 0.5]))
        ));
    }
}
