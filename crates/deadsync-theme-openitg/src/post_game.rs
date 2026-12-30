use std::sync::{Arc, LazyLock};

use deadlib_assets::AssetView;
use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::dsl::TextBuilder;
use deadlib_present::space::{screen_height, screen_width};
use deadsync_theme::post_game::{
    NameEntryPage, SessionEndPolicy, SessionEndPresentation, SessionSummaryPage, TimedEntryPolicy,
};

use crate::evaluation::{push_arcade_backdrop, push_grade};
use crate::presentation::{Layout, italic, push_red_backdrop, push_red_streaks, sprite};
use crate::resources::{
    EVALUATION_NUMBER_FONT, GAMEPLAY_SCORE_FONT, MENU_HEADING_FONT, MENU_NORMAL_FONT, TITLE_FONT,
};

const WHITE: [f32; 4] = [1.0; 4];
const MUTED: [f32; 4] = [0.78, 0.84, 0.90, 1.0];
const P1: [f32; 4] = [251.0 / 255.0, 190.0 / 255.0, 3.0 / 255.0, 1.0];
const P2: [f32; 4] = [86.0 / 255.0, 1.0, 72.0 / 255.0, 1.0];
const JUDGMENTS: [&str; 6] = [
    "Fantastic",
    "Excellent",
    "Great",
    "Decent",
    "Way Off",
    "Miss",
];

static FALLBACK_BANNER: LazyLock<Arc<str>> =
    LazyLock::new(|| "openitg/wheel-fallback-banner.png".into());
static HELP_TEXT: LazyLock<Arc<str>> = LazyLock::new(|| {
    deadlib_present::font::replace_markers("Press &START; to continue")
        .as_ref()
        .into()
});

#[derive(Default)]
pub struct OpenItgSessionEnd;

impl SessionEndPresentation<Actor> for OpenItgSessionEnd {
    fn policy(&self) -> SessionEndPolicy {
        SessionEndPolicy {
            summary_history: 4,
            summary_seconds: 30.0,
            summary_input_seconds: 1.3,
            game_over_seconds: 5.0,
            name_entry: TimedEntryPolicy {
                alphabet: b"    ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                characters: 4,
                characters_per_second: 2.5,
                timeout_seconds: 24.0,
            },
        }
    }

    fn push_summary(
        &self,
        actors: &mut Vec<Actor>,
        _assets: &dyn AssetView,
        page: SessionSummaryPage<'_>,
    ) {
        let viewport = [screen_width(), screen_height()];
        let layout = Layout::centered(viewport[0], viewport[1]);
        let departure = page.departure_elapsed.unwrap_or_default();
        let elapsed = page.elapsed.max(0.0) + departure;
        let fade = (1.0 - departure / 0.3).clamp(0.0, 1.0);

        push_arcade_backdrop(actors, viewport, elapsed * 0.5);
        push_heading(actors, layout, "SESSION SUMMARY", fade);
        push_summary_banners(actors, layout, page.banners, fade);

        let solo_double = page.session_style.double
            && page.results.players.iter().flatten().count() == 1;
        for (side, player) in page.results.players.iter().enumerate() {
            let Some(player) = player else {
                continue;
            };
            let p2 = side == 1;
            let tint = if p2 { P2 } else { P1 };
            let panel_x = if solo_double {
                184.0
            } else if p2 {
                329.0
            } else {
                39.0
            };
            let grade_x = panel_x + 48.0;
            let percent_x = panel_x + 178.0;

            actors.push(
                sprite(
                    "openitg/evaluation-grade-frame.png",
                    layout.position(panel_x + 136.0, 294.0),
                    layout.size([286.0, 260.0]),
                    [1.0, 1.0, 1.0, fade],
                    1,
                )
                .build(0),
            );
            push_grade(actors, layout, [grade_x, 202.0], 1.0, player.grade, elapsed);

            let mut percent = normal_text(
                layout,
                [percent_x, 212.0],
                0.5,
                format_text(format_args!("{:5.2}%", player.percent * 100.0)),
                1.0,
                with_alpha(tint, fade),
            );
            percent.font(GAMEPLAY_SCORE_FONT);
            percent.maxwidth(layout.size([156.0, 0.0])[0]);
            actors.push(percent.build(0));

            for (index, (label, count)) in
                JUDGMENTS.into_iter().zip(player.judgments).enumerate()
            {
                let y = (index as f32).mul_add(16.0, 325.0);
                actors.push(
                    normal_text(
                        layout,
                        [panel_x + 8.0, y],
                        0.0,
                        label.into(),
                        0.5,
                        with_alpha(WHITE, fade),
                    )
                    .build(0),
                );
                actors.push(number_text(
                    layout,
                    [panel_x + 98.0, y],
                    0.5,
                    format_text(format_args!("{count:4}")),
                    with_alpha(tint, fade),
                ));
            }

            let extras = [
                ("Stages", page.results.stage_indices.len() as u32),
                ("Holds", player.holds),
                ("Rolls", player.rolls),
                ("Combo", player.combo_total),
                ("Score", player.numeric_score),
            ];
            for (index, (label, count)) in extras.into_iter().enumerate() {
                let y = (index as f32).mul_add(18.0, 325.0);
                actors.push(
                    normal_text(
                        layout,
                        [panel_x + 140.0, y],
                        0.0,
                        label.into(),
                        0.5,
                        with_alpha(WHITE, fade),
                    )
                    .build(0),
                );
                actors.push(number_text(
                    layout,
                    [panel_x + 263.0, y],
                    1.0,
                    format_text(format_args!("{count}")),
                    with_alpha(tint, fade),
                ));
            }
        }

        let pulse = 0.7 + 0.3 * (elapsed * std::f32::consts::TAU).cos();
        let mut help = normal_text(
            layout,
            [320.0, 445.0],
            0.5,
            (&*HELP_TEXT).into(),
            0.7,
            [1.0, 1.0, 1.0, fade * pulse],
        );
        help.font(TITLE_FONT);
        actors.push(help.build(0));
    }

    fn push_name_entry(&self, actors: &mut Vec<Actor>, page: NameEntryPage<'_>) {
        let editor = page.editor;
        if !editor.players.iter().any(|player| player.active) {
            return;
        }
        let viewport = [screen_width(), screen_height()];
        let layout = Layout::centered(viewport[0], viewport[1]);
        push_red_backdrop(actors, viewport, editor.elapsed * 0.5, -30);
        push_red_streaks(actors, viewport, 1.0, -20);
        push_heading(actors, layout, "ENTER YOUR NAME", 1.0);

        let remaining = (editor.policy.timeout_seconds - editor.elapsed)
            .max(0.0)
            .ceil() as u32;
        let mut timer = normal_text(
            layout,
            [592.0, 38.0],
            1.0,
            format_text(format_args!("{remaining:02}")),
            0.85,
            P1,
        );
        timer.font(GAMEPLAY_SCORE_FONT);
        timer.z(20);
        actors.push(timer.build(0));

        let beat = editor.elapsed * editor.policy.characters_per_second;
        let fraction = beat.fract();
        let offset = if fraction > 0.5 {
            1.0 - fraction
        } else {
            -fraction
        };
        let closest = editor.current_index();

        for (side, player) in editor
            .players
            .iter()
            .enumerate()
            .filter(|(_, player)| player.active)
        {
            let tint = if side == 1 { P2 } else { P1 };
            let center = if page.wide {
                320.0
            } else if side == 1 {
                474.0
            } else {
                166.0
            };
            let columns: &[f32] = if page.wide {
                &[-132.0, -44.0, 44.0, 132.0]
            } else {
                &[-96.0, -32.0, 32.0, 96.0]
            };
            let panel_width = if page.wide { 376.0 } else { 276.0 };
            actors.push(layout.panel(
                center - panel_width * 0.5,
                92.0,
                [panel_width, 294.0],
                [0.05, 0.06, 0.09, 0.82],
                0,
            ));
            actors.push(layout.panel(
                center - panel_width * 0.5 + 8.0,
                168.0,
                [panel_width - 16.0, 40.0],
                [tint[0], tint[1], tint[2], 0.22],
                1,
            ));

            let mut seat_label = normal_text(
                layout,
                [center, 112.0],
                0.5,
                if side == 1 { "PLAYER 2" } else { "PLAYER 1" }.into(),
                0.55,
                tint,
            );
            seat_label.font(TITLE_FONT);
            actors.push(seat_label.build(0));

            for (slot, &selected) in player.letters.iter().enumerate() {
                let x = center + columns[slot.min(columns.len() - 1)];
                let flash = player
                    .last_press
                    .get(slot)
                    .copied()
                    .flatten()
                    .map_or(0.0, |press| {
                        (1.0 - (editor.elapsed - press) / 0.25).clamp(0.0, 1.0)
                    });
                actors.push(layout.panel(
                    x - 22.0,
                    166.0,
                    [44.0, 44.0],
                    [
                        tint[0],
                        tint[1],
                        tint[2],
                        0.18 + 0.45 * flash,
                    ],
                    2,
                ));

                if !player.done {
                    for row in 0..7 {
                        let index = (closest + editor.policy.alphabet.len() + row - 2)
                            % editor.policy.alphabet.len();
                        let ch = editor.policy.alphabet[index];
                        if ch == b' ' {
                            continue;
                        }
                        let zoom = if index == closest {
                            0.95 - 0.2 * offset.abs()
                        } else {
                            0.62
                        };
                        let alpha = if row == 0 {
                            ((offset + 0.5) * 2.0).clamp(0.0, 1.0) * 0.75
                        } else if row == 6 {
                            (1.0 - offset * 2.0).clamp(0.0, 1.0) * 0.75
                        } else {
                            0.8
                        };
                        let mut letter = normal_text(
                            layout,
                            [x, 188.0 + (offset + row as f32 - 2.0) * 28.0],
                            0.5,
                            TextContent::Owned(char::from(ch).to_string()),
                            zoom,
                            [0.82, 0.90, 0.98, alpha],
                        );
                        letter.font(TITLE_FONT);
                        letter.z(4);
                        actors.push(letter.build(0));
                    }
                }
                if selected != b' ' {
                    let mut chosen = normal_text(
                        layout,
                        [x, 188.0],
                        0.5,
                        TextContent::Owned(char::from(selected).to_string()),
                        1.05,
                        tint,
                    );
                    chosen.font(MENU_HEADING_FONT);
                    chosen.z(5);
                    actors.push(chosen.build(0));
                }
            }

            if player.done {
                let mut done = normal_text(layout, [center, 354.0], 0.5, "DONE!".into(), 0.7, tint);
                done.font(MENU_HEADING_FONT);
                done.z(6);
                actors.push(italic(done.build(0), -0.14));
            }

            if !page.records[side].is_empty() {
                let records = page.records[side]
                    .iter()
                    .take(3)
                    .map(|record| {
                        format!(
                            "{} #{} {} {}",
                            if record.personal { "PR" } else { "MR" },
                            record.rank,
                            record.title,
                            record.difficulty
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut feats = normal_text(
                    layout,
                    [center, 418.0],
                    0.5,
                    TextContent::Owned(records),
                    0.44,
                    MUTED,
                );
                feats.maxwidth(layout.size([panel_width, 0.0])[0]);
                feats.z(6);
                actors.push(feats.build(0));
            }
        }
    }

    fn push_game_over(&self, actors: &mut Vec<Actor>, elapsed: f32) {
        let viewport = [screen_width(), screen_height()];
        let layout = Layout::centered(viewport[0], viewport[1]);
        let reveal = (elapsed / 0.35).clamp(0.0, 1.0);

        push_red_backdrop(actors, viewport, elapsed * 0.4, -30);
        push_red_streaks(actors, viewport, reveal, -20);

        actors.push(layout.panel(77.0, 162.0, [486.0, 156.0], [1.0, 1.0, 1.0, 0.25 * reveal], 0));
        actors.push(layout.panel(80.0, 165.0, [480.0, 150.0], [0.05, 0.06, 0.09, 0.86 * reveal], 1));

        let mut heading = normal_text(
            layout,
            [320.0, 224.0],
            0.5,
            "GAME OVER".into(),
            1.15 * (1.2 - 0.2 * reveal),
            [1.0, 1.0, 1.0, reveal],
        );
        heading.font(MENU_HEADING_FONT);
        heading.shadowlength(layout.size([4.0, 0.0])[0]);
        heading.z(4);
        actors.push(italic(heading.build(0), -0.16));

        let subtitle_alpha = ((elapsed - 0.25) / 0.35).clamp(0.0, 1.0);
        let mut subtitle = normal_text(
            layout,
            [320.0, 274.0],
            0.5,
            "THANKS FOR PLAYING".into(),
            0.62,
            with_alpha(P1, subtitle_alpha),
        );
        subtitle.font(TITLE_FONT);
        subtitle.z(4);
        actors.push(subtitle.build(0));
    }
}

fn push_heading(actors: &mut Vec<Actor>, layout: Layout, title: &'static str, alpha: f32) {
    let mut heading = normal_text(layout, [36.0, 38.0], 0.0, title.into(), 0.9, [1.0, 1.0, 1.0, alpha]);
    heading.font(MENU_HEADING_FONT);
    heading.shadowlength(layout.size([4.0, 0.0])[0]);
    heading.z(16);
    actors.push(italic(heading.build(0), -0.16));
}

fn push_summary_banners(
    actors: &mut Vec<Actor>,
    layout: Layout,
    banners: &[Arc<str>],
    alpha: f32,
) {
    if banners.is_empty() {
        return;
    }
    let count = banners.len().min(4);
    let pitch = 148.0;
    let start_x = 320.0 - (count as f32 - 1.0) * pitch * 0.5;
    for (index, key) in banners.iter().take(count).enumerate() {
        let x = start_x + index as f32 * pitch;
        let texture = if key.is_empty() {
            &FALLBACK_BANNER
        } else {
            key
        };
        actors.push(layout.image([x, 108.0], [134.0, 42.0], texture, 4));
        actors.push(
            sprite(
                "openitg/evaluation-banner-frame.png",
                layout.position(x, 109.0),
                layout.size([142.0, 52.0]),
                [1.0, 1.0, 1.0, alpha],
                5,
            )
            .build(0),
        );
    }
}

fn normal_text(
    layout: Layout,
    position: [f32; 2],
    alignment: f32,
    content: TextContent,
    zoom: f32,
    rgba: [f32; 4],
) -> TextBuilder {
    let mut label = layout.text(position, alignment, content, zoom, rgba);
    label.font(MENU_NORMAL_FONT);
    label
}

fn number_text(
    layout: Layout,
    position: [f32; 2],
    alignment: f32,
    content: TextContent,
    color: [f32; 4],
) -> Actor {
    let mut label = normal_text(layout, position, alignment, content, 0.5, color);
    label.font(EVALUATION_NUMBER_FONT);
    label.build(0)
}

fn format_text(args: std::fmt::Arguments<'_>) -> TextContent {
    TextContent::inline_format(args).unwrap_or_else(|| TextContent::Owned(args.to_string()))
}

const fn with_alpha(color: [f32; 4], alpha: f32) -> [f32; 4] {
    [color[0], color[1], color[2], color[3] * alpha]
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_assets::AssetManager;
    use deadsync_theme::post_game::{
        NameEntryRecord, SessionPlayerSummary, SessionSummary, TimedNameEntry,
    };
    use deadsync_theme::views::Grade;

    #[test]
    fn summary_renders_openitg_heading_percent_and_banners() {
        let presentation = OpenItgSessionEnd;
        let assets = AssetManager::<()>::new();
        let results = SessionSummary {
            stage_indices: vec![0, 1],
            players: [
                Some(SessionPlayerSummary {
                    judgments: [120, 15, 3, 1, 0, 2],
                    grade: Grade::Tier04,
                    percent: 0.9625,
                    numeric_score: 962_500,
                    combo_total: 240,
                    holds: 12,
                    rolls: 3,
                    radar_possible: [0.0; 5],
                    radar_achievement: None,
                }),
                None,
            ],
        };
        let banners = [Arc::from(""), Arc::from("banner/song-2")];
        let mut actors = Vec::new();
        presentation.push_summary(
            &mut actors,
            &assets,
            SessionSummaryPage {
                session_style: Default::default(),
                results: &results,
                banners: &banners,
                elapsed: 1.5,
                departure_elapsed: None,
            },
        );
        assert!(actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { font, content, .. }
                if *font == MENU_HEADING_FONT && content.as_str() == "SESSION SUMMARY"
        )));
        assert!(actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { font, content, .. }
                if *font == GAMEPLAY_SCORE_FONT && content.as_str().contains("96.25%")
        )));
    }

    #[test]
    fn name_entry_and_game_over_render_openitg_chrome() {
        let presentation = OpenItgSessionEnd;
        let editor = TimedNameEntry::new(
            presentation.policy().name_entry,
            [true, false],
            ["ABC", ""],
        );
        let p1_records = [NameEntryRecord {
            title: Arc::from("Vertex"),
            difficulty: Arc::from("Expert"),
            rank: 1,
            personal: false,
        }];
        let mut entry_actors = Vec::new();
        presentation.push_name_entry(
            &mut entry_actors,
            NameEntryPage {
                editor: &editor,
                diagonal: false,
                wide: false,
                records: [&p1_records, &[]],
            },
        );
        assert!(entry_actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { font, content, .. }
                if *font == MENU_HEADING_FONT && content.as_str() == "ENTER YOUR NAME"
        )));
        assert!(entry_actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { content, .. } if content.as_str().contains("MR #1 Vertex Expert")
        )));

        let mut over_actors = Vec::new();
        presentation.push_game_over(&mut over_actors, 1.0);
        assert!(over_actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { font, content, .. }
                if *font == MENU_HEADING_FONT && content.as_str() == "GAME OVER"
        )));
    }
}
