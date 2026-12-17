//! Simply Love's Hard Tech Arena timers, selection badges and modal pages.
use crate::act;
use deadlib_present::actors::Actor;
use deadlib_present::space::{screen_height, screen_width};
use deadsync_score::hard_tech_arena::{SET_SECONDS, Set, Timer};
use deadsync_theme::{Screen, views::HardTechArenaView};

type Color = [f32; 4];
const WHITE: Color = [1.; 4];
const GREEN: Color = [0., 1., 0., 1.];
const RED: Color = [1., 0.15, 0.15, 1.];
const BLACK: Color = [0., 0., 0., 0.75];
const BORDER: Color = [0.545, 0.871, 0.973, 1.];

fn rect(out: &mut Vec<Actor>, x: f32, y: f32, w: f32, h: f32, c: Color, z: i16) {
    out.push(act!(quad: align(0.5,0.5): xy(x,y): zoomto(w,h): diffuse(c[0],c[1],c[2],c[3]): z(z)));
}

fn text(
    out: &mut Vec<Actor>,
    pos: (f32, f32),
    width: f32,
    zoom: f32,
    color: Color,
    label: impl Into<String>,
) {
    let label: String = label.into();
    out.push(act!(text: font("miso"): align(0.5,0.5): xy(pos.0,pos.1): zoom(zoom):
        maxwidth(width/zoom): settext(label): diffuse(color[0],color[1],color[2],color[3]): z(29010)));
}

fn clock(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn pts(points: u32) -> String {
    format!("{}.{:02}", points / 100, points % 100)
}

fn pass_list(out: &mut Vec<Actor>, x: f32, y: f32, w: f32, name: &str, set: &Set) {
    text(
        out,
        (x, y),
        w,
        1.,
        WHITE,
        format!("{name} Data (Total: {})", pts(set.score)),
    );
    if set.passes.is_empty() {
        text(out, (x, y + 24.), w, 0.9, WHITE, "No Passes Yet!");
    }
    for (i, p) in set.passes.iter().take(5).enumerate() {
        let row = y + 24. + i as f32 * 21.;
        let left = x - w / 2. + 6.;
        text(out, (left + 21., row), 44., 0.92, GREEN, pts(p.points));
        let limit = if w > 300. { 38 } else { 31 };
        let title = if p.title.chars().count() > limit {
            format!("{}...", p.title.chars().take(limit - 3).collect::<String>())
        } else {
            p.title.clone()
        };
        out.push(act!(text: font("miso"): align(0.0,0.5): xy(left+46.,row):
            zoom(0.92): maxwidth((w-58.)/0.92): settext(format!("- {title}")): horizalign(left): z(29010)));
    }
}

fn total(v: &HardTechArenaView<'_>) -> String {
    pts(v.state.best.score.saturating_add(v.state.overall.score))
}

fn pane(out: &mut Vec<Actor>, x: f32, solo: bool, v: &HardTechArenaView<'_>, page: usize) {
    let w = if solo { 330. } else { 280. };
    let y = screen_height() / 2. - 15.;
    let top = y - 180.;
    rect(out, x, y, w + 2., 362., BORDER, 29002);
    rect(out, x, y, w, 360., [0.129, 0.204, 0.224, 1.], 29003);
    rect(out, x, top + 12., w, 27., BORDER, 29004);
    rect(out, x, top + 12., w, 24., [0.059, 0.098, 0.106, 1.], 29005);
    // Half a second of deceleration inward, then accelerate outward.
    let phase = v.page_elapsed.fract() * 2.0 - 1.0;
    let icon_x = 120.0 + 10.0 * phase * phase;
    text(out, (x, top - 18.), w - 60., 1.1, WHITE, "More Information");
    text(out, (x - icon_x, top - 18.), 22., 1., WHITE, "&MENULEFT;");
    text(out, (x + icon_x, top - 18.), 22., 1., WHITE, "&MENURIGHT;");
    let name = ["Set", "Event", "Song"][page];
    out.push(act!(text:
        font("wendy"):
        align(0.5, 0.5):
        xy(x, top + 12.):
        zoom(0.5):
        maxwidth((w - 8.) * 2.):
        settext(format!("Hard Tech Arena ({name})")):
        z(29010)
    ));
    let s = v.state;
    match page {
        0 => {
            let empty = Set::default();
            let current = if v.timer == Timer::Ready {
                &empty
            } else {
                &s.current
            };
            pass_list(out, x, top + 44., w, "Current Set", current);
            pass_list(out, x, top + 194., w, "Best Set", &s.best);
        }
        1 => {
            pass_list(out, x, top + 44., w, "Best Set", &s.best);
            pass_list(out, x, top + 194., w, "Best Overall", &s.overall);
            text(
                out,
                (x, top + 343.),
                w,
                1.,
                GREEN,
                format!("Best Overall Score: {}", total(v)),
            );
        }
        _ => {
            if let Some(play) = v.play {
                text(
                    out,
                    (x, top + 46.),
                    w - 10.,
                    1.,
                    WHITE,
                    format!("Passed {}!", play.pass.title),
                );
                let base = play.difficulty - play.penalty.unwrap_or(0);
                let mut row = |i: f32, label: &str, value: String, color: Color| {
                    text(
                        out,
                        (x - 36., top + 73. + i * 24.),
                        w - 83.,
                        0.92,
                        WHITE,
                        label,
                    );
                    text(
                        out,
                        (x + w / 2. - 39., top + 73. + i * 24.),
                        65.,
                        0.96,
                        color,
                        value,
                    );
                };
                row(0., "Difficulty", pts(play.difficulty), GREEN);
                if let Some(penalty) = play.penalty {
                    row(1., "CMod Penalty", format!("-{}", pts(penalty)), RED);
                }
                row(2., "Base Score", pts(base), GREEN);
                row(3., "EX", format!("{:.2}%", play.ex), GREEN);
                row(4., "Score Bonus (0.20 × EX × Base)", pts(play.bonus), GREEN);
                row(
                    5.,
                    "Total (Base + Score Bonus)",
                    pts(play.pass.points),
                    GREEN,
                );
                for (i, label) in ["Current Set Score", "Best Set Score", "Top Passes Score"]
                    .into_iter()
                    .enumerate()
                {
                    let diff = play.gains[i];
                    row(
                        8. + i as f32,
                        label,
                        format!("+{}", pts(diff)),
                        if diff > 0 { GREEN } else { WHITE },
                    );
                }
                text(out, (x, top + 238.), w, 1., BORDER, "Score Breakdowns");
            }
        }
    }
}

pub fn push(
    out: &mut Vec<Actor>,
    screen: Screen,
    pack: bool,
    players: [Option<HardTechArenaView<'_>>; 2],
) {
    let w = screen_width();
    let h = screen_height();
    let solo = players.iter().flatten().count() == 1;
    let modal = players.iter().flatten().any(|v| v.page.is_some());
    if modal {
        rect(out, w / 2., h / 2., w, h, [0., 0., 0., 0.8], 29001);
        for (i, view) in players.iter().enumerate() {
            if let Some(v) = view
                && let Some(page) = v.page
            {
                pane(
                    out,
                    if solo {
                        w / 2.
                    } else {
                        w * (0.25 + 0.5 * i as f32)
                    },
                    solo,
                    v,
                    page,
                );
            }
        }
        text(
            out,
            (w / 2., h - 32.),
            w,
            1.1,
            WHITE,
            "Press &START; to dismiss.",
        );
    }
    for (i, view) in players.into_iter().enumerate() {
        let Some(v) = view else { continue };
        let x = if i == 0 { 96. } else { w - 96. };
        if !modal && screen != Screen::Gameplay && (pack || matches!(v.timer, Timer::Playing(_))) {
            let (seconds, color) = match v.timer {
                Timer::Ready => (SET_SECONDS, WHITE),
                Timer::Playing(s) => (s, WHITE),
                Timer::Cooldown(s) => {
                    rect(out, x, 72., 128., 16., BLACK, 29001);
                    text(
                        out,
                        (x, 72.),
                        124.,
                        0.77,
                        RED,
                        format!("Cooldown: {}", clock(s)),
                    );
                    (0, RED)
                }
            };
            rect(out, x, 48., 128., 32., BLACK, 29001);
            out.push(act!(text:
                font("wendy"):
                align(0.5, 0.5):
                xy(x, 48.):
                zoom(0.6):
                maxwidth(203.):
                settext(clock(seconds)):
                diffuse(color[0], color[1], color[2], color[3]):
                z(29010)
            ));
        }
        if !modal && screen == Screen::SelectMusic && pack {
            let width = w / 2. - 112.;
            let center = width / 2. + 8. + i as f32 * (w / 2. + 10.);
            rect(out, center, h - 62., width, 60., BLACK, 29001);
            if let Some(error) = v.error {
                text(out, (center, h - 62.), width - 6., 0.95, WHITE, error);
            } else {
                let s = v.state;
                let current = if v.timer == Timer::Ready {
                    0
                } else {
                    s.current.score
                };
                for (j, line) in [
                    format!(
                        "Top 5 Passes (Set): {} (Best: {})",
                        pts(current),
                        pts(s.best.score)
                    ),
                    format!("Top 5 Passes (Event): {}", pts(s.overall.score)),
                    format!("Event Score: {}", total(&v)),
                ]
                .into_iter()
                .enumerate()
                {
                    text(
                        out,
                        (center, h - 80. + 18. * j as f32),
                        width - 6.,
                        0.86,
                        WHITE,
                        line,
                    );
                }
            }
            if let Some(penalty) = v.penalty {
                let cx = if solo { w / 2. - 168. } else { center };
                rect(out, cx, 96., width.min(310.), 30., BLACK, 29001);
                text(
                    out,
                    (cx, 96.),
                    width.min(300.),
                    1.24,
                    WHITE,
                    format!("CMOD PENALTY: -{}", pts(penalty)),
                );
            }
        }
        if let Some((warning, alpha)) = v.warning
            && v.page.is_none()
        {
            let center = w * (0.25 + i as f32 * 0.5);
            rect(
                out,
                center,
                h / 2. - 32.,
                256.,
                64.,
                [0., 0., 0., 0.75 * alpha],
                29001,
            );
            text(
                out,
                (center, h / 2. - 32.),
                248.,
                0.92,
                [1., 0.15, 0.15, alpha],
                format!("P{}  {warning}", i + 1),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_score::hard_tech_arena::{State, score};
    #[test]
    fn hard_tech_arena_panes_and_timer_visibility() {
        let mut state = State::default();
        let mut play = score("[17.5] Not Too Long", "b437e2b8272efecf", true, 95.).unwrap();
        state.record(&mut play);
        let view = |page, timer| HardTechArenaView {
            state: &state,
            play: Some(&play),
            timer,
            page,
            page_elapsed: 0.0,
            penalty: Some(30),
            warning: None,
            error: None,
        };
        assert_eq!(total(&view(None, Timer::Ready)), "40.94");
        assert_eq!(clock(7200), "02:00:00");
        let mut out = vec![];
        push(
            &mut out,
            Screen::SelectMusic,
            false,
            [None, Some(view(None, Timer::Ready))],
        );
        assert!(out.is_empty());
        push(
            &mut out,
            Screen::SelectMusic,
            false,
            [None, Some(view(None, Timer::Playing(60)))],
        );
        assert_eq!(out.len(), 2);
        for page in 0..3 {
            out.clear();
            push(
                &mut out,
                Screen::Evaluation,
                true,
                [
                    Some(view(Some(page), Timer::Cooldown(10))),
                    Some(view(Some(page), Timer::Playing(20))),
                ],
            );
            assert!(out.len() > 20);
        }
    }
}
