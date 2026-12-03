use super::technique_bg;
use crate::act;
use crate::color;
use crate::views::{SimplyLoveVisualPolicyView, VisualBackgroundView};
use deadlib_present::actors::Actor;
use deadlib_present::space::{screen_center_x, screen_center_y, screen_height, screen_width};
use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock};

// Shared UI elapsed clock advanced by `app` using post-Tab-acceleration dt so
// menu backgrounds stay phase-locked across screens while still honoring
// fast/slow/paused menu animation controls.
//
// Owner/thread model: the app/game thread is the sole producer and consumer.
// Lifetime/capacity: one clock and one optional key for the app thread's life.
// Warmup: the first app tick and SRPG media sync. Stable frames use `Cell` /
// `RefCell` access only; there are no locks, atomics, allocations, scans, or
// eviction. A key replacement allocates one `Arc<str>` on a menu transition;
// the previous key is destroyed there, never on a live-song frame. Existing
// update and actor-build timing account for the bounded access cost.
thread_local! {
    static GLOBAL_ELAPSED: Cell<f64> = const { Cell::new(0.0) };
    static SRPG_BACKGROUND_KEY: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
    static HOLIDAY_START: Cell<Option<f64>> = const { Cell::new(None) };
}
static SRPG9_FALLBACK_KEY: OnceLock<Arc<str>> = OnceLock::new();
static SRPG10_FALLBACK_KEY: OnceLock<Arc<str>> = OnceLock::new();

const COLOR_ADD: [i32; 10] = [-1, 0, 0, -1, -1, -1, 0, 0, 0, 0];
const DIFFUSE_ALPHA: [f32; 10] = [0.05, 0.2, 0.1, 0.1, 0.1, 0.1, 0.1, 0.05, 0.1, 0.1];
const XY: [f32; 10] = [
    0.0, 40.0, 80.0, 120.0, 200.0, 280.0, 360.0, 400.0, 480.0, 560.0,
];
const UV_VEL: [[f32; 2]; 10] = [
    [0.03, 0.01],
    [0.03, 0.02],
    [0.03, 0.01],
    [0.02, 0.02],
    [0.03, 0.03],
    [0.02, 0.02],
    [0.03, 0.01],
    [-0.03, 0.01],
    [0.05, 0.03],
    [0.03, 0.04],
];
const SHARED_BG_ZOOM: f32 = 1.3;
const SHARED_BG_UV_SPAN: f32 = 1.0;
const SNOWFLAKE_COUNT: usize = 200;

#[derive(Clone, Copy)]
struct Snowflake {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    size: f32,
}

// Match the reference's independently randomized particle sizes and speeds.
// Seed the field once at compile time so rendering never allocates a particle
// buffer or advances a random generator on the game thread.
const fn snowflakes() -> [Snowflake; SNOWFLAKE_COUNT] {
    const fn next(seed: &mut u32) -> u32 {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *seed >> 8
    }
    let mut flakes = [Snowflake {
        x: 0.0,
        y: 0.0,
        vx: 0.0,
        vy: 0.0,
        size: 0.0,
    }; SNOWFLAKE_COUNT];
    let mut seed = 0x534e4f57;
    let mut i = 0;
    while i < flakes.len() {
        flakes[i] = Snowflake {
            x: next(&mut seed) as f32 / 16777216.0,
            y: next(&mut seed) as f32 / 16777216.0,
            vx: (next(&mut seed) % 15) as f32 - 7.0,
            vy: (next(&mut seed) % 31) as f32 + 55.0,
            size: (next(&mut seed) % 24) as f32 + 12.0,
        };
        i += 1;
    }
    flakes
}

const SNOWFLAKES: [Snowflake; SNOWFLAKE_COUNT] = snowflakes();

fn holiday_elapsed(elapsed_s: f64) -> f64 {
    HOLIDAY_START.with(|start| {
        let initial = match start.get() {
            Some(initial) if initial <= elapsed_s => initial,
            _ => {
                start.set(Some(elapsed_s));
                elapsed_s
            }
        };
        elapsed_s - initial
    })
}

fn push_holiday(out: &mut Vec<Actor>, params: &Params, elapsed_s: f64) {
    let (w, h) = (screen_width(), screen_height());
    let t = holiday_elapsed(elapsed_s);
    out.reserve(2 + SNOWFLAKE_COUNT);
    // The original uses a black-to-#061f4f gradient. Fade a black quad over
    // the blue one to reproduce its vertical corner colors.
    out.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(6.0 / 255.0, 31.0 / 255.0, 79.0 / 255.0, 1.0): z(-100)
    ));
    out.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 1.0): fadebottom(1.0): z(-99)
    ));
    let alpha = (t.min(1.0) as f32) * params.alpha_mul;
    for flake in &SNOWFLAKES {
        // Wrap past the screen edges, including the reference's 50px buffer.
        // Compute from the shared clock, so particles never accumulate drift
        // when a frame is skipped or the animation crosses screen boundaries.
        let x = ((f64::from(flake.x * (w + 80.0)) + f64::from(flake.vx) * t)
            .rem_euclid(f64::from(w + 80.0))
            - 40.0) as f32;
        let y = ((f64::from(flake.y * (h + 80.0) + 60.0) + f64::from(flake.vy) * t)
            .rem_euclid(f64::from(h + 150.0))
            - 100.0) as f32;
        out.push(act!(sprite_static(crate::holiday::SNOWFLAKE_TEXTURE):
            align(0.5, 0.5): xy(x, y): setsize(flake.size, flake.size):
            diffuse(1.0, 1.0, 1.0, alpha): z(-98)
        ));
    }
}

#[derive(Clone, Copy)]
struct TiledStyleState;

#[derive(Clone)]
pub struct State {
    tiled: TiledStyleState,
    technique: technique_bg::State,
}

pub struct Params {
    pub active_color_index: i32,
    pub backdrop_rgba: [f32; 4],
    pub alpha_mul: f32,
    pub visual_policy: SimplyLoveVisualPolicyView,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for TiledStyleState {
    fn default() -> Self {
        Self::new()
    }
}

impl TiledStyleState {
    const fn new() -> Self {
        Self
    }

    fn push_at_elapsed(&self, out: &mut Vec<Actor>, params: &Params, elapsed_s: f64) {
        out.reserve(1 + XY.len());
        let w = screen_width();
        let h = screen_height();
        out.push(act!(quad:
            align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(w, h):
            diffuse(params.backdrop_rgba[0], params.backdrop_rgba[1], params.backdrop_rgba[2], params.backdrop_rgba[3]):
            z(-100)
        ));

        for i in 0..10 {
            let mut rgba = color::decorative_rgba(params.active_color_index + COLOR_ADD[i]);
            rgba[3] = DIFFUSE_ALPHA[i] * params.alpha_mul;
            let uv = scrolled_uv_rect(UV_VEL[i], elapsed_s);
            push_shared_bg(
                out,
                XY[i],
                XY[i],
                rgba,
                uv,
                params.visual_policy.assets.shared_background,
            );
        }
    }
}

impl State {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tiled: TiledStyleState::new(),
            technique: technique_bg::State::new(),
        }
    }

    pub fn build(&self, params: Params) -> Vec<Actor> {
        self.build_at_elapsed(params, global_elapsed_s())
    }

    pub fn push(&self, out: &mut Vec<Actor>, params: Params) {
        self.push_at_elapsed(out, params, global_elapsed_s());
    }

    pub fn push_at_elapsed(&self, out: &mut Vec<Actor>, params: Params, elapsed_s: f64) {
        if params.visual_policy.holiday_cheer {
            push_holiday(out, &params, elapsed_s);
            return;
        }
        HOLIDAY_START.with(|start| start.set(None));
        if matches!(params.visual_policy.background, VisualBackgroundView::Ecs15) {
            push_ecs15(out, &params);
            return;
        }
        if matches!(
            params.visual_policy.background,
            VisualBackgroundView::Technique
        ) && self.technique.push_at_elapsed(
            out,
            params.active_color_index,
            params.backdrop_rgba,
            params.alpha_mul,
            elapsed_s,
        ) {
            return;
        }
        if matches!(params.visual_policy.background, VisualBackgroundView::Srpg) {
            push_srpg(out, &params);
            return;
        }
        self.tiled.push_at_elapsed(out, &params, elapsed_s);
    }

    pub fn build_at_elapsed(&self, params: Params, elapsed_s: f64) -> Vec<Actor> {
        let mut actors = Vec::new();
        self.push_at_elapsed(&mut actors, params, elapsed_s);
        actors
    }
}

fn push_shared_bg(
    out: &mut Vec<Actor>,
    x: f32,
    y: f32,
    rgba: [f32; 4],
    uv: [f32; 4],
    texture_key: &'static str,
) {
    out.push(act!(sprite_static(texture_key):
        xy(x, y):
        zoom(SHARED_BG_ZOOM):
        customtexturerect(uv[0], uv[1], uv[2], uv[3]):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(-99)
    ));
}

fn push_srpg(out: &mut Vec<Actor>, params: &Params) {
    out.reserve(3);
    let w = screen_width();
    let h = screen_height();
    let background_key = srpg_background_key(params.visual_policy.assets.shared_background);
    out.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(w, h):
        diffuse(params.backdrop_rgba[0], params.backdrop_rgba[1], params.backdrop_rgba[2], params.backdrop_rgba[3]):
        z(-100)
    ));

    let mut tint =
        srpg_background_tint(params.active_color_index, params.visual_policy.srpg10_tint);
    tint[0] = (tint[0] * 3.0).min(1.0);
    tint[1] = (tint[1] * 3.0).min(1.0);
    tint[2] = (tint[2] * 3.0).min(1.0);
    tint[3] = params.alpha_mul;
    out.push(act!(sprite(background_key):
        align(0.5, 0.5):
        xy(screen_center_x(), screen_center_y()):
        setsize((h * 16.0 / 9.0).max(w), h):
        diffuse(tint[0], tint[1], tint[2], tint[3]):
        z(-99)
    ));
    out.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.5 * params.alpha_mul):
        z(-98)
    ));
}

fn push_ecs15(out: &mut Vec<Actor>, params: &Params) {
    let w = screen_width();
    let h = screen_height();
    out.reserve(3);
    out.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 1.0): z(-100)
    ));
    // Keep the curtain's authored colors and crop to fill every aspect ratio.
    out.push(
        act!(sprite_static(params.visual_policy.assets.shared_background):
            align(0.5, 0.5): xy(screen_center_x(), screen_center_y()):
            setsize((h * 16.0 / 9.0).max(w), (w * 9.0 / 16.0).max(h)):
            diffuse(1.0, 1.0, 1.0, params.alpha_mul): z(-99)
        ),
    );
    out.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.2 * params.alpha_mul): z(-98)
    ));
}

fn srpg_background_key(fallback_key: &'static str) -> Arc<str> {
    let fallback = || srpg_fallback_key(fallback_key);
    SRPG_BACKGROUND_KEY.with(|key| key.borrow().clone().unwrap_or_else(fallback))
}

fn srpg_fallback_key(fallback_key: &'static str) -> Arc<str> {
    let srpg10_key = crate::visual_styles::for_style_and_variant(
        deadsync_config::theme::VisualStyle::Srpg9,
        deadsync_config::theme::SrpgVariant::Srpg10,
    )
    .shared_background;
    let cache = if fallback_key == srpg10_key {
        &SRPG10_FALLBACK_KEY
    } else {
        &SRPG9_FALLBACK_KEY
    };
    Arc::clone(cache.get_or_init(|| Arc::<str>::from(fallback_key)))
}

pub fn set_srpg_background_key(key: Option<Arc<str>>) {
    SRPG_BACKGROUND_KEY.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_deref() == key.as_deref() {
            return;
        }
        *slot = key;
    });
}

const fn srpg_background_tint(active_color_index: i32, srpg10: bool) -> [f32; 4] {
    if srpg10 {
        color::srpg10_rgba(active_color_index)
    } else {
        color::decorative_rgba(active_color_index)
    }
}

#[inline(always)]
fn scrolled_uv_rect(velocity: [f32; 2], elapsed_s: f64) -> [f32; 4] {
    let u0 = (f64::from(velocity[0]) * elapsed_s).rem_euclid(1.0) as f32;
    let v0 = (f64::from(velocity[1]) * elapsed_s).rem_euclid(1.0) as f32;
    [u0, v0, u0 + SHARED_BG_UV_SPAN, v0 + SHARED_BG_UV_SPAN]
}

#[inline]
pub fn tick_global(dt: f32) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    GLOBAL_ELAPSED.with(|elapsed| {
        let next = elapsed.get() + f64::from(dt);
        if next.is_finite() {
            elapsed.set(next.max(0.0));
        }
    });
}

#[inline]
pub(crate) fn global_elapsed_s() -> f64 {
    GLOBAL_ELAPSED.with(Cell::get)
}

#[cfg(test)]
fn set_global_elapsed_for_test(elapsed_s: f64) {
    GLOBAL_ELAPSED.with(|elapsed| elapsed.set(elapsed_s.max(0.0)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_config::theme::{SrpgVariant, VisualStyle};

    const EPS: f64 = 1e-3;

    fn params() -> Params {
        Params {
            active_color_index: 3,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy: crate::views::SimplyLoveVisualPolicyView::default(),
        }
    }

    fn first_bg_sprite(actors: &[Actor]) -> ([f32; 2], [f32; 4]) {
        let Some(Actor::Sprite {
            offset,
            source,
            uv_rect,
            ..
        }) = actors.get(1)
        else {
            panic!("missing first background sprite");
        };
        assert_eq!(
            source.texture_key(),
            Some(
                crate::views::SimplyLoveVisualPolicyView::default()
                    .assets
                    .shared_background
            )
        );
        (
            *offset,
            uv_rect.expect("shared background should scroll UVs"),
        )
    }

    fn params_for(
        background: VisualBackgroundView,
        style: VisualStyle,
        variant: SrpgVariant,
    ) -> Params {
        Params {
            active_color_index: 3,
            backdrop_rgba: [0.05, 0.1, 0.15, 1.0],
            alpha_mul: 0.65,
            visual_policy: SimplyLoveVisualPolicyView {
                background,
                assets: crate::visual_styles::for_style_and_variant(style, variant),
                srpg10_tint: style.is_srpg() && variant == SrpgVariant::Srpg10,
                ..crate::views::SimplyLoveVisualPolicyView::default()
            },
        }
    }

    #[test]
    fn holiday_snow_replaces_each_style_moves_and_restores_normal_background() {
        let state = State::new();
        HOLIDAY_START.with(|start| start.set(None));
        for background in [
            VisualBackgroundView::Tiled,
            VisualBackgroundView::Technique,
            VisualBackgroundView::Srpg,
            VisualBackgroundView::Ecs15,
        ] {
            let holiday_params = || {
                let mut params = params_for(background, VisualStyle::Hearts, SrpgVariant::Srpg9);
                params.visual_policy.holiday_cheer = true;
                params
            };
            let initial = state.build_at_elapsed(holiday_params(), 100.0);
            assert_eq!(initial.len(), SNOWFLAKE_COUNT + 2);
            let moved = state.build_at_elapsed(holiday_params(), 101.0);
            for (index, (a, b)) in initial[2..].iter().zip(&moved[2..]).enumerate() {
                let Actor::Sprite {
                    source,
                    offset,
                    tint,
                    ..
                } = a
                else {
                    panic!("expected snowflake")
                };
                let Actor::Sprite {
                    source: moved_source,
                    offset: moved_offset,
                    tint: moved_tint,
                    ..
                } = b
                else {
                    panic!("expected moving snowflake")
                };
                assert_eq!(
                    source.texture_key(),
                    Some(crate::holiday::SNOWFLAKE_TEXTURE)
                );
                assert_eq!(moved_source.texture_key(), source.texture_key());
                assert_eq!(tint[3], 0.0);
                assert_eq!(moved_tint[3], 0.65);
                let span = screen_height() + 150.0;
                let expected_y =
                    (offset[1] + 100.0 + SNOWFLAKES[index].vy).rem_euclid(span) - 100.0;
                assert!((moved_offset[1] - expected_y).abs() < 0.001);
            }
            let normal = state.build_at_elapsed(params(), 102.0);
            assert_eq!(normal.len(), 11);
            assert!(!normal.iter().any(|actor| matches!(actor, Actor::Sprite { source, .. } if source.texture_key() == Some(crate::holiday::SNOWFLAKE_TEXTURE))));
        }
    }

    #[test]
    fn ecs15_curtain_keeps_authored_colors_and_ignores_stale_srpg_video() {
        set_srpg_background_key(Some(Arc::from("previous_srpg_video_frame")));
        let state = State::new();
        for color_index in 0..12 {
            let mut params = params_for(
                VisualBackgroundView::Ecs15,
                VisualStyle::Srpg9,
                SrpgVariant::Ecs15,
            );
            params.active_color_index = color_index;
            let actors = state.build_at_elapsed(params, 42.0);
            assert_eq!(actors.len(), 3);
            let Actor::Sprite { source, tint, .. } = &actors[1] else {
                panic!("expected ECS15 curtain sprite");
            };
            assert_eq!(
                source.texture_key(),
                Some(crate::visual_styles::ECS15_ASSETS.shared_background)
            );
            assert_eq!(*tint, [1.0, 1.0, 1.0, 0.65]);
        }
        set_srpg_background_key(None);
    }

    #[test]
    fn ecs15_uses_technique_only_for_music_selection() {
        let params = params_for(
            VisualBackgroundView::Ecs15,
            VisualStyle::Srpg9,
            SrpgVariant::Ecs15,
        );
        let menu = params.visual_policy;
        let selection = menu.music_selection_background();
        assert_eq!(selection.background, VisualBackgroundView::Technique);
        assert_eq!(
            selection.assets,
            crate::visual_styles::for_style(VisualStyle::Technique)
        );
        assert_eq!(menu.background, VisualBackgroundView::Ecs15);
        assert_eq!(menu.assets, &crate::visual_styles::ECS15_ASSETS);
        let srpg = params_for(
            VisualBackgroundView::Srpg,
            VisualStyle::Srpg9,
            SrpgVariant::Srpg10,
        )
        .visual_policy;
        assert_eq!(srpg.music_selection_background(), srpg);
    }

    #[test]
    fn build_reads_shared_elapsed_clock() {
        set_global_elapsed_for_test(2.5);
        let state = TiledStyleState::new();
        let mut shared_actors = Vec::new();
        state.push_at_elapsed(&mut shared_actors, &params(), global_elapsed_s());
        let mut explicit_actors = Vec::new();
        state.push_at_elapsed(&mut explicit_actors, &params(), 2.5);
        let shared = first_bg_sprite(&shared_actors);
        let explicit = first_bg_sprite(&explicit_actors);
        assert!(
            f64::from((shared.0[0] - explicit.0[0]).abs()) < EPS
                && f64::from((shared.0[1] - explicit.0[1]).abs()) < EPS
                && shared
                    .1
                    .iter()
                    .zip(explicit.1)
                    .all(|(a, b)| f64::from((*a - b).abs()) < EPS),
            "shared={shared:?} explicit={explicit:?}"
        );
    }

    #[test]
    fn every_tiled_variant_builds_expected_layers_and_asset() {
        let styles = [
            VisualStyle::Hearts,
            VisualStyle::Arrows,
            VisualStyle::Bears,
            VisualStyle::Ducks,
            VisualStyle::Cats,
            VisualStyle::Spooky,
            VisualStyle::Gay,
            VisualStyle::Stars,
            VisualStyle::Thonk,
        ];
        let state = TiledStyleState::new();
        for style in styles {
            for elapsed_s in [0.0, 12.375, 1_000_000.0] {
                let params = params_for(VisualBackgroundView::Tiled, style, SrpgVariant::Srpg9);
                let expected_texture = params.visual_policy.assets.shared_background;
                let mut actors = Vec::new();
                state.push_at_elapsed(&mut actors, &params, elapsed_s);
                assert_eq!(actors.len(), 11, "style={style:?} elapsed={elapsed_s}");
                for (index, actor) in actors.iter().enumerate().skip(1) {
                    let Actor::Sprite {
                        source,
                        offset,
                        tint,
                        uv_rect: Some(uv),
                        ..
                    } = actor
                    else {
                        panic!("style={style:?} elapsed={elapsed_s} layer={index}");
                    };
                    assert_eq!(source.texture_key(), Some(expected_texture));
                    assert_eq!(*offset, [XY[index - 1], XY[index - 1]]);
                    assert_eq!(tint[3], DIFFUSE_ALPHA[index - 1] * params.alpha_mul);
                    assert!(uv.iter().all(|value| value.is_finite()));
                }
            }
        }
    }

    #[test]
    fn publishing_the_same_srpg_key_preserves_its_allocation() {
        set_srpg_background_key(Some(Arc::from("dynamic/same-video")));
        let first = SRPG_BACKGROUND_KEY
            .with(|key| key.borrow().clone())
            .expect("published key");
        set_srpg_background_key(Some(Arc::from("dynamic/same-video")));
        let second = SRPG_BACKGROUND_KEY
            .with(|key| key.borrow().clone())
            .expect("published key");
        assert!(Arc::ptr_eq(&first, &second));
        set_srpg_background_key(None);
    }

    #[test]
    fn tick_global_accumulates_positive_dt() {
        set_global_elapsed_for_test(1.0);
        tick_global(0.5);
        assert!(
            (global_elapsed_s() - 1.5).abs() < EPS,
            "got {}",
            global_elapsed_s()
        );
        tick_global(0.0);
        assert!(
            (global_elapsed_s() - 1.5).abs() < EPS,
            "got {}",
            global_elapsed_s()
        );
        tick_global(-0.25);
        assert!(
            (global_elapsed_s() - 1.5).abs() < EPS,
            "got {}",
            global_elapsed_s()
        );
    }

    #[test]
    fn tick_global_keeps_subframe_precision_after_long_uptime() {
        set_global_elapsed_for_test(1_000_000.0);
        tick_global(1.0 / 240.0);
        assert!(
            global_elapsed_s() > 1_000_000.0,
            "got {}",
            global_elapsed_s()
        );
    }
}
