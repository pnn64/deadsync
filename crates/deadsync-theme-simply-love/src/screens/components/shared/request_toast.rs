//! Requestline's new-request popup: a small Simply Love panel in a corner.
//!
//! ```text
//! ┌──────────────────────────────┐
//! │ 🎵  Stay                      │
//! │     AutoPlayCPU  +2 more      │
//! └──────────────────────────────┘
//! ```
//!
//! Square-edged black panel, the emoji as its icon on the left beside both
//! lines, the title in white Miso and the requester under it in gray. Drawn
//! over every screen, gameplay included; it is in the stream capture on
//! purpose, so the requester sees their name.
//!
//! One popup at a time: a request while it shows updates it in place (the
//! newest title, "+N more") and restarts its hold. Auto keeps it off the
//! notefields; during a song it fades without sliding. Requests that come
//! in mid-song wait for the song to end when Popup During Songs is Hold
//! Until Song Ends, or when the fields leave no room; a popup already
//! showing then goes, and the held requests get a fresh one afterwards.

use crate::act;
use crate::screens::components::shared::{requestline_style, twitch_chat};
use deadlib_assets::AssetView;
use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::font;
use deadlib_present::space::{screen_height, screen_width};
use deadsync_config::requestline::{RequestlineOptions, RequestlineTiming, RequestlineToastCorner};
use deadsync_core::input::MAX_PLAYERS;
use deadsync_theme::Screen;
use deadsync_theme::views::{GameplayChatLayout, RequestToastPresentation, RequestToastView};
use std::sync::Arc;
use std::time::{Duration, Instant};

type View<'a> = RequestToastView<'a, RequestlineOptions>;

/// Over the screens and their transitions, under the screenshot flash
/// (32000) and the frame-stats and version overlays (32010+).
const TOAST_Z: i16 = 31900;
/// At most 240 wide in the 854x480 layout (about 28% of the width).
const WIDTH: f32 = 240.0;
/// Between two players' notefields on menus.
const CENTER_WIDTH: f32 = 160.0;
/// Narrower than this the lines have no room, so the popup waits instead.
const MIN_WIDTH: f32 = 120.0;
const HEIGHT: f32 = 38.0;
/// In from the side edge on menus.
const MARGIN_X: f32 = 16.0;
/// Clear of Simply Love's header and footer bars on menus.
const MARGIN_Y: f32 = 42.0;
/// From the notefields and the bottom edge during a song.
const FIELD_MARGIN: f32 = 10.0;
const PAD: f32 = 8.0;
/// About 21px tall: the 48px emoji bitmaps draw 1:1 at 1080p.
const ICON_SIZE: f32 = 21.0;
/// Miso's emoji fallback draws about 23px tall at zoom 1 in this layout
/// (measured from a 720p capture).
const ICON_ZOOM: f32 = ICON_SIZE / 23.0;
const TITLE_ZOOM: f32 = 0.8;
const NAME_ZOOM: f32 = 0.6;
/// How far the panel travels as it slides in from its edge.
const SLIDE: f32 = 24.0;
const ELLIPSIS: &str = "…";
const FADE_IN: Duration = Duration::from_millis(200);
/// How long the popup stays after the last request it shows arrived.
const HOLD: Duration = Duration::from_secs(4);
const FADE_OUT: Duration = Duration::from_millis(300);

/// The text as it fits in `max_width` logical pixels at `zoom`, cut with an
/// ellipsis when it doesn't.
fn fit(text: &str, max_width: f32, zoom: f32, measure: &impl Fn(&str) -> f32) -> String {
    let text = text.trim();
    let fits = |s: &str| measure(s) * zoom <= max_width;
    if fits(text) {
        return text.to_owned();
    }
    // Longest prefix that still fits with the ellipsis after it.
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    let (mut lo, mut hi) = (0usize, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate = format!("{}{ELLIPSIS}", text[..ends[mid - 1]].trim_end());
        if fits(&candidate) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        return ELLIPSIS.to_owned();
    }
    format!("{}{ELLIPSIS}", text[..ends[lo - 1]].trim_end())
}

/// Where the panel sits when fully shown.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    /// Which way it slides in from: x -1 from the left edge, 1 from the
    /// right; y 1 from the bottom edge.
    from: (f32, f32),
}

/// A corner on menus, clear of the header and footer bars.
fn corner(right: bool, bottom: bool, w: f32, h: f32) -> Frame {
    Frame {
        x: if right {
            w - MARGIN_X - WIDTH
        } else {
            MARGIN_X
        },
        y: if bottom {
            h - MARGIN_Y - HEIGHT
        } else {
            MARGIN_Y
        },
        width: WIDTH,
        from: (if right { 1.0 } else { -1.0 }, 0.0),
    }
}

/// Auto during a song: beside a single player's notefield where Twitch chat
/// finds free space, or between two players' fields. `None` while the fields
/// leave no room.
fn beside_fields(
    game: GameplayChatLayout,
    sides: [bool; MAX_PLAYERS],
    tournament: bool,
    w: f32,
    h: f32,
) -> Option<Frame> {
    if game.two_players {
        // The second field mirrors the first about the center.
        let width = (w - 2.0 * (game.field_right + FIELD_MARGIN)).min(CENTER_WIDTH);
        return (width >= MIN_WIDTH).then_some(Frame {
            x: (w - width) * 0.5,
            y: h - FIELD_MARGIN - HEIGHT,
            width,
            from: (0.0, 1.0),
        });
    }
    let free = twitch_chat::placement(Screen::Gameplay, w, h, sides, Some(game), tournament)?;
    let width = free.w.min(WIDTH);
    if width < MIN_WIDTH {
        return None;
    }
    let right = free.x >= game.field_right;
    Some(Frame {
        x: if right {
            free.x + free.w - width
        } else {
            free.x
        },
        y: free.y + free.h - HEIGHT,
        width,
        from: (if right { 1.0 } else { -1.0 }, 0.0),
    })
}

fn placement(view: &View<'_>, w: f32, h: f32) -> Option<Frame> {
    let in_song = matches!(view.screen, Screen::Gameplay | Screen::Practice);
    Some(match view.options.corner {
        RequestlineToastCorner::TopLeft => corner(false, false, w, h),
        RequestlineToastCorner::TopRight => corner(true, false, w, h),
        RequestlineToastCorner::BottomLeft => corner(false, true, w, h),
        RequestlineToastCorner::BottomRight => corner(true, true, w, h),
        RequestlineToastCorner::Auto => match view.gameplay.filter(|_| in_song) {
            Some(game) => return beside_fields(game, view.sides, view.tournament, w, h),
            None => match view.sides {
                [true, true] => Frame {
                    x: (w - CENTER_WIDTH) * 0.5,
                    y: h - MARGIN_Y - HEIGHT,
                    width: CENTER_WIDTH,
                    from: (0.0, 1.0),
                },
                [false, true] => corner(false, true, w, h),
                _ => corner(true, true, w, h),
            },
        },
    })
}

#[derive(Debug)]
struct Toast {
    /// Arrivals before this popup's first request.
    first: u64,
    shown_at: Instant,
    last_arrival: Instant,
}

impl Toast {
    /// 0..1 how shown the popup is now; `None` once it is gone.
    fn visibility(&self, now: Instant) -> Option<f32> {
        let since_shown = now.saturating_duration_since(self.shown_at);
        let fade_in = (since_shown.as_secs_f32() / FADE_IN.as_secs_f32()).min(1.0);
        let gone_at = self.last_arrival + HOLD;
        let fade_out = if now <= gone_at {
            1.0
        } else {
            1.0 - now.saturating_duration_since(gone_at).as_secs_f32() / FADE_OUT.as_secs_f32()
        };
        (fade_out > 0.0).then_some(fade_in.min(fade_out))
    }
}

/// The popup's lines, fitted once per content and width. Offsets are from
/// the panel's top-left corner; alpha is full.
struct Lines {
    icon: &'static str,
    title: Box<str>,
    requester: Box<str>,
    more: u64,
    width_bits: u32,
    actors: [Actor; 3],
}

impl Lines {
    fn matches(&self, icon: &'static str, view: &View<'_>, more: u64, w: f32) -> bool {
        self.icon == icon
            && self.more == more
            && self.width_bits == w.to_bits()
            && *self.title == *view.title
            && *self.requester == *view.requester
    }

    fn new(
        icon: &'static str,
        view: &View<'_>,
        more: u64,
        width: f32,
        assets: &dyn AssetView,
    ) -> Self {
        let text_x = PAD + ICON_SIZE + PAD;
        let text_w = width - PAD - text_x;
        let mut second = view.requester.trim().to_owned();
        if more > 0 {
            second.push_str("  ");
            second.push_str(&crate::i18n::tr_fmt(
                "RequestToast",
                "MoreRequests",
                &[("count", &more.to_string())],
            ));
        }
        let (title, second) = assets.with_fonts(|fonts| match fonts.get("miso") {
            Some(miso) => {
                let measure = |s: &str| font::measure_line_width_logical(miso, s, fonts) as f32;
                (
                    fit(view.title, text_w, TITLE_ZOOM, &measure),
                    fit(&second, text_w, NAME_ZOOM, &measure),
                )
            }
            None => (view.title.trim().to_owned(), second.clone()),
        });
        let actors = [
            act!(text:
                align(0.5, 0.5): xy(PAD + ICON_SIZE * 0.5, HEIGHT * 0.5): font("miso"):
                zoom(ICON_ZOOM): settext(icon): diffuse(1.0, 1.0, 1.0, 1.0): z(TOAST_Z + 1)
            ),
            literal(
                act!(text:
                    align(0.0, 0.0): xy(text_x, 4.0): font("miso"): zoom(TITLE_ZOOM):
                    maxwidth(text_w / TITLE_ZOOM): settext(""):
                    diffuse(1.0, 1.0, 1.0, 1.0): horizalign(left): z(TOAST_Z + 1)
                ),
                title,
            ),
            literal(
                act!(text:
                    align(0.0, 0.0): xy(text_x, 22.0): font("miso"): zoom(NAME_ZOOM):
                    maxwidth(text_w / NAME_ZOOM): settext(""):
                    diffuse(0.7, 0.7, 0.7, 1.0): horizalign(left): z(TOAST_Z + 1)
                ),
                second,
            ),
        ];
        Self {
            icon,
            title: view.title.into(),
            requester: view.requester.into(),
            more,
            width_bits: width.to_bits(),
            actors,
        }
    }
}

/// Requester names and titles are literal text, not theme markers.
fn literal(mut actor: Actor, text: String) -> Actor {
    if let Actor::Text { content, .. } = &mut actor {
        *content = TextContent::Shared(Arc::from(text));
    }
    actor
}

#[derive(Default)]
pub struct Popup {
    /// Arrivals already counted.
    seen: u64,
    toast: Option<Toast>,
    /// Arrivals before the first request held for the song to end, while
    /// any are held.
    held_first: Option<u64>,
    lines: Option<Lines>,
}

impl Popup {
    /// Count new arrivals and settle this frame's popup state. Returns where
    /// and how shown to draw it, or `None` when nothing shows.
    fn advance(&mut self, view: &View<'_>, w: f32, h: f32) -> Option<(Frame, f32)> {
        let fresh = view.arrivals.saturating_sub(self.seen);
        self.seen = view.arrivals;
        if requestline_style::popup_icon(view.options.visual).is_none() {
            self.toast = None;
            self.held_first = None;
            return None;
        }
        let in_song = matches!(view.screen, Screen::Gameplay | Screen::Practice);
        let held = in_song && view.options.popup_timing == RequestlineTiming::Hold;
        let Some(frame) = placement(view, w, h).filter(|_| !held) else {
            // Held for the song, or no room beside the notefields: new
            // requests wait, and a popup from before the song goes.
            self.toast = None;
            if fresh > 0 {
                self.held_first.get_or_insert(view.arrivals - fresh);
            }
            return None;
        };
        if let Some(first) = self.held_first.take() {
            // The song is over: the held requests show, timed from now.
            self.toast = Some(Toast {
                first,
                shown_at: view.now,
                last_arrival: view.now,
            });
        }
        if fresh > 0 {
            match self.toast.as_mut() {
                Some(toast) => toast.last_arrival = view.now,
                None => {
                    self.toast = Some(Toast {
                        first: view.arrivals - fresh,
                        shown_at: view.now,
                        last_arrival: view.now,
                    });
                }
            }
        }
        let toast = self.toast.as_ref()?;
        match toast.visibility(view.now) {
            Some(shown) => Some((frame, shown)),
            None => {
                self.toast = None;
                None
            }
        }
    }
}

impl RequestToastPresentation<Actor, RequestlineOptions> for Popup {
    fn request_sound(&self, options: &RequestlineOptions) -> Option<&'static str> {
        requestline_style::sound_path(options.sound)
    }

    fn push_request_toast(
        &mut self,
        actors: &mut Vec<Actor>,
        assets: &dyn AssetView,
        view: View<'_>,
    ) {
        let Some((frame, shown)) = self
            .advance(&view, screen_width(), screen_height())
            .filter(|(_, shown)| *shown > 0.0)
        else {
            return;
        };
        let (Some(toast), Some(icon)) = (
            self.toast.as_ref(),
            requestline_style::popup_icon(view.options.visual),
        ) else {
            return;
        };
        let more = view.arrivals - toast.first - 1;
        if !self
            .lines
            .as_ref()
            .is_some_and(|lines| lines.matches(icon, &view, more, frame.width))
        {
            self.lines = Some(Lines::new(icon, &view, more, frame.width, assets));
        }
        let Some(lines) = self.lines.as_ref() else {
            return;
        };

        let eased = 1.0 - (1.0 - shown) * (1.0 - shown);
        let slides = !matches!(view.screen, Screen::Gameplay | Screen::Practice);
        let slide = if slides { SLIDE * (1.0 - eased) } else { 0.0 };
        let x = frame.from.0.mul_add(slide, frame.x);
        let y = frame.from.1.mul_add(slide, frame.y);

        actors.reserve(1 + lines.actors.len());
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, y): zoomto(frame.width, HEIGHT):
            diffuse(0.0, 0.0, 0.0, 0.85 * eased): z(TOAST_Z)
        ));
        for line in &lines.actors {
            let mut actor = line.clone();
            if let Actor::Text { offset, color, .. } = &mut actor {
                offset[0] += x;
                offset[1] += y;
                color[3] *= eased;
            }
            actors.push(actor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_assets::AssetManager;
    use deadsync_config::requestline::RequestlineVisual;

    /// Every character 10 wide, for predictable fitting.
    fn measure(s: &str) -> f32 {
        s.chars().count() as f32 * 10.0
    }

    fn field(w: f32, two_players: bool, p2: bool, centered: bool) -> GameplayChatLayout {
        let center = if centered {
            w * 0.5
        } else if p2 {
            w * 0.75
        } else {
            w * 0.25
        };
        GameplayChatLayout {
            two_players,
            p2,
            centered,
            field_left: center - 128.0,
            field_right: center + 128.0,
            statistics: false,
        }
    }

    fn view(
        screen: Screen,
        sides: [bool; MAX_PLAYERS],
        gameplay: Option<GameplayChatLayout>,
        arrivals: u64,
        now: Instant,
    ) -> View<'static> {
        RequestToastView {
            screen,
            gameplay,
            tournament: false,
            sides,
            title: "Stay",
            requester: "viewer",
            arrivals,
            now,
            options: RequestlineOptions {
                enabled: true,
                visual: RequestlineVisual::Notes,
                popup_timing: RequestlineTiming::Now,
                ..Default::default()
            },
        }
    }

    #[test]
    fn titles_are_cut_at_the_width_with_an_ellipsis() {
        assert_eq!(fit("Stay", 100.0, 1.0, &measure), "Stay");
        // 10 characters fit; with the ellipsis, 9 of the title.
        assert_eq!(fit("A Long Song Title", 100.0, 1.0, &measure), "A Long So…");
        // Zoom scales the measured width.
        assert_eq!(
            fit("A Long Song Title", 100.0, 0.5, &measure),
            "A Long Song Title"
        );
        // Trailing spaces before the cut are dropped.
        assert_eq!(fit("Abcdefgh Ijk", 100.0, 1.0, &measure), "Abcdefgh…");
        assert_eq!(
            fit("トキメキの音符になって", 50.0, 1.0, &measure),
            "トキメキ…"
        );
        assert_eq!(fit("Anything", 5.0, 1.0, &measure), "…");
    }

    #[test]
    fn each_corner_sits_inside_the_screen() {
        let (w, h) = (854.0, 480.0);
        for corner in RequestlineToastCorner::ALL {
            let mut view = view(Screen::SelectMusic, [true, false], None, 1, Instant::now());
            view.options.corner = corner;
            let f = placement(&view, w, h).unwrap();
            assert!(
                f.x >= MARGIN_X - 0.01 && f.x + f.width <= w - MARGIN_X + 0.01,
                "{corner:?}"
            );
            assert!(
                f.y >= MARGIN_Y && f.y + HEIGHT <= h - MARGIN_Y,
                "{corner:?}"
            );
            assert!(
                (f.x + f.width * 0.5 > w * 0.5) == (f.from.0 > 0.0) || f.from.0 == 0.0,
                "{corner:?} slides in from the nearer edge"
            );
        }
    }

    #[test]
    fn auto_follows_the_joined_players_on_menus() {
        let (w, h) = (640.0, 480.0);
        let at = |sides| {
            placement(
                &view(Screen::Evaluation, sides, None, 1, Instant::now()),
                w,
                h,
            )
        };
        assert_eq!(
            at([true, false]),
            Some(corner(true, true, w, h)),
            "P1 alone"
        );
        assert_eq!(
            at([false, true]),
            Some(corner(false, true, w, h)),
            "P2 alone"
        );
        let center = at([true, true]).unwrap();
        assert!((center.x + center.width * 0.5 - w * 0.5).abs() < 0.01);
        assert_eq!(center.from, (0.0, 1.0), "rises from the bottom");
    }

    #[test]
    fn auto_stays_off_the_notefields_during_a_song() {
        let now = Instant::now();
        for w in [640.0, 854.0] {
            for screen in [Screen::Gameplay, Screen::Practice] {
                for (p2, centered) in [(false, false), (true, false), (false, true), (true, true)] {
                    let game = field(w, false, p2, centered);
                    let view = view(screen, [!p2, p2], Some(game), 1, now);
                    let f = placement(&view, w, 480.0).unwrap();
                    assert!(
                        f.x >= game.field_right || f.x + f.width <= game.field_left,
                        "{w} p2={p2} centered={centered}: {f:?}"
                    );
                    assert!(f.x >= 0.0 && f.x + f.width <= w && f.width >= MIN_WIDTH);
                }
            }
        }
        // Two players at 16:9 leave a gap between the fields; at 4:3 they
        // don't, so the popup waits for the song to end.
        let game = field(854.0, true, false, false);
        let f = placement(
            &view(Screen::Gameplay, [true, true], Some(game), 1, now),
            854.0,
            480.0,
        )
        .unwrap();
        assert!(f.x >= game.field_right && f.x + f.width <= 854.0 - game.field_right);
        let game = field(640.0, true, false, false);
        let view = view(Screen::Gameplay, [true, true], Some(game), 1, now);
        assert_eq!(placement(&view, 640.0, 480.0), None);
    }

    #[test]
    fn a_burst_is_one_popup_that_counts_on() {
        let mut popup = Popup::default();
        let (w, h) = (854.0, 480.0);
        let t0 = Instant::now();
        let at = |arrivals, secs| {
            view(
                Screen::SelectMusic,
                [true, false],
                None,
                arrivals,
                t0 + Duration::from_secs(secs),
            )
        };
        assert!(popup.advance(&at(0, 0), w, h).is_none(), "nothing yet");
        assert_eq!(
            popup.advance(&at(1, 0), w, h).map(|(_, shown)| shown),
            Some(0.0)
        );
        assert_eq!(
            popup.advance(&at(3, 1), w, h).map(|(_, shown)| shown),
            Some(1.0)
        );
        assert_eq!(popup.toast.as_ref().unwrap().first, 0, "+2 more");
        // Each arrival restarts the hold.
        assert!(popup.advance(&at(3, 4), w, h).is_some());
        assert!(popup.advance(&at(3, 6), w, h).is_none(), "gone");
        assert!(popup.toast.is_none());
        popup.advance(&at(4, 7), w, h);
        assert_eq!(popup.toast.as_ref().unwrap().first, 3, "a fresh popup");
    }

    #[test]
    fn with_no_room_the_popup_waits_for_the_song_to_end() {
        let mut popup = Popup::default();
        let t0 = Instant::now();
        let game = field(640.0, true, false, false);
        let mut song = view(Screen::Gameplay, [true, true], Some(game), 1, t0);
        assert!(popup.advance(&song, 640.0, 480.0).is_none());
        song.now = t0 + Duration::from_secs(60);
        assert!(popup.advance(&song, 640.0, 480.0).is_none());
        let after = view(Screen::Evaluation, [true, true], None, 1, song.now);
        assert!(
            popup.advance(&after, 640.0, 480.0).is_some(),
            "shown once there is room"
        );
    }

    #[test]
    fn hold_until_song_ends_shows_the_popup_after_the_song() {
        let mut popup = Popup::default();
        let (w, h) = (854.0, 480.0);
        let t0 = Instant::now();
        let game = field(w, false, false, false);
        for screen in [Screen::Gameplay, Screen::Practice] {
            let mut song = view(screen, [true, false], Some(game), 1, t0);
            song.options.popup_timing = RequestlineTiming::Hold;
            assert!(popup.advance(&song, w, h).is_none(), "{screen:?}: held");
            song.now = t0 + Duration::from_secs(60);
            assert!(
                popup.advance(&song, w, h).is_none(),
                "{screen:?}: still held"
            );
            let mut after = view(Screen::Evaluation, [true, false], None, 1, song.now);
            after.options.popup_timing = RequestlineTiming::Hold;
            assert_eq!(
                popup.advance(&after, w, h).map(|(_, shown)| shown),
                Some(0.0),
                "{screen:?}: fades in from the start once the song is over"
            );
            assert_eq!(popup.toast.as_ref().unwrap().first, 0, "{screen:?}");
            popup = Popup::default();
        }
        // Play Right Away shows it mid-song where there is room.
        let song = view(Screen::Gameplay, [true, false], Some(game), 1, t0);
        assert!(popup.advance(&song, w, h).is_some());
    }

    #[test]
    fn a_popup_shown_before_the_song_does_not_come_back_after_it() {
        let (w, h) = (854.0, 480.0);
        let t0 = Instant::now();
        let game = field(w, false, false, false);
        let held = |screen, arrivals, secs| {
            let mut view = view(
                screen,
                [true, false],
                (screen == Screen::Gameplay).then_some(game),
                arrivals,
                t0 + Duration::from_secs(secs),
            );
            view.options.popup_timing = RequestlineTiming::Hold;
            view
        };
        let mut popup = Popup::default();
        assert!(popup.advance(&held(Screen::SelectMusic, 1, 0), w, h).is_some());
        assert!(popup.advance(&held(Screen::Gameplay, 1, 1), w, h).is_none());
        assert!(
            popup.advance(&held(Screen::Evaluation, 1, 60), w, h).is_none(),
            "nothing new came in during the song"
        );

        let mut popup = Popup::default();
        popup.advance(&held(Screen::SelectMusic, 1, 0), w, h);
        popup.advance(&held(Screen::Gameplay, 1, 1), w, h);
        popup.advance(&held(Screen::Gameplay, 2, 30), w, h);
        assert!(popup.advance(&held(Screen::Evaluation, 2, 60), w, h).is_some());
        assert_eq!(
            popup.toast.as_ref().unwrap().first,
            1,
            "no +1 more for the request shown before the song"
        );
    }

    #[test]
    fn a_held_popup_survives_a_slow_trip_to_evaluation() {
        let (w, h) = (854.0, 480.0);
        let t0 = Instant::now();
        let game = field(w, false, false, false);
        let mut song = view(Screen::Gameplay, [true, false], Some(game), 1, t0);
        song.options.popup_timing = RequestlineTiming::Hold;
        let mut popup = Popup::default();
        assert!(popup.advance(&song, w, h).is_none());
        // No frames drawn for ten seconds, then Evaluation.
        let mut after = view(
            Screen::Evaluation,
            [true, false],
            None,
            1,
            t0 + Duration::from_secs(10),
        );
        after.options.popup_timing = RequestlineTiming::Hold;
        assert_eq!(
            popup.advance(&after, w, h).map(|(_, shown)| shown),
            Some(0.0)
        );

        // The same when the fields leave no room.
        let game = field(640.0, true, false, false);
        let mut popup = Popup::default();
        let song = view(Screen::Gameplay, [true, true], Some(game), 1, t0);
        assert!(popup.advance(&song, 640.0, 480.0).is_none());
        let after = view(
            Screen::Evaluation,
            [true, true],
            None,
            1,
            t0 + Duration::from_secs(10),
        );
        assert!(popup.advance(&after, 640.0, 480.0).is_some());
    }

    #[test]
    fn turning_the_popup_off_drops_it_and_its_count() {
        let mut popup = Popup::default();
        let t0 = Instant::now();
        let mut off = view(Screen::SelectMusic, [true, false], None, 2, t0);
        off.options.visual = RequestlineVisual::Off;
        assert!(popup.advance(&off, 854.0, 480.0).is_none());
        let on = view(Screen::SelectMusic, [true, false], None, 2, t0);
        assert!(
            popup.advance(&on, 854.0, 480.0).is_none(),
            "old requests stay quiet"
        );
    }

    #[test]
    fn lines_are_fitted_once_per_content() {
        let mut popup = Popup::default();
        let assets = AssetManager::<()>::new();
        let t0 = Instant::now();
        let mut actors = Vec::new();
        let shown = view(Screen::SelectMusic, [true, false], None, 1, t0 + FADE_IN);
        popup.push_request_toast(
            &mut actors,
            &assets,
            view(Screen::SelectMusic, [true, false], None, 1, t0),
        );
        actors.clear();
        popup.push_request_toast(&mut actors, &assets, shown);
        assert_eq!(actors.len(), 4);
        let Actor::Text {
            content: TextContent::Shared(first),
            ..
        } = &actors[2]
        else {
            panic!("title line");
        };
        assert_eq!(first.as_ref(), "Stay");
        let first = Arc::clone(first);
        actors.clear();
        popup.push_request_toast(
            &mut actors,
            &assets,
            view(Screen::SelectMusic, [true, false], None, 1, t0 + HOLD),
        );
        let Actor::Text {
            content: TextContent::Shared(again),
            ..
        } = &actors[2]
        else {
            panic!("title line");
        };
        assert!(Arc::ptr_eq(&first, again), "reused, not refitted");
    }
}
