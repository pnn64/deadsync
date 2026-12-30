use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::space::{screen_height, screen_width};
use deadsync_assets::progress::{ContentReloadPhase, LibraryLoadView};
use deadsync_theme::Screen;
use deadsync_theme::app_requests::AppEffect;
use deadsync_theme::attract::AttractPresentation;
use deadsync_theme::startup::StartupPresentation;

use crate::OpenItgIntro;
use crate::presentation::{Layout, italic, push_red_backdrop, push_red_streaks};
use crate::resources::{MENU_HEADING_FONT, MENU_NORMAL_FONT};

const BAR_WIDTH: f32 = 400.0;
const BAR_HEIGHT: f32 = 18.0;
const GOLD: [f32; 4] = [0.984, 0.745, 0.012, 1.0];
const WHITE: [f32; 4] = [1.0; 4];
const MUTED: [f32; 4] = [0.76, 0.81, 0.87, 1.0];

fn phase_label(phase: ContentReloadPhase) -> &'static str {
    match phase {
        ContentReloadPhase::Songs => "Loading songs",
        ContentReloadPhase::Courses => "Loading courses",
        ContentReloadPhase::Artwork => "Caching artwork",
        ContentReloadPhase::Noteskins => "Compiling noteskins",
        ContentReloadPhase::ReplayGain => "Analyzing loudness",
    }
}

fn loading_progress(loading: &LibraryLoadView) -> f32 {
    if loading.total == 0 {
        return 0.0;
    }
    let progress = loading.done as f32 / loading.total as f32;
    progress.min(if loading.finished { 1.0 } else { 0.999 })
}

#[derive(Default)]
pub struct OpenItgStartup {
    intro: OpenItgIntro,
}

impl<Policy> StartupPresentation<Actor, LibraryLoadView, Policy> for OpenItgStartup {
    fn reset_intro(&mut self, _color_index: i32) {
        self.intro.reset();
    }

    fn advance_intro(&mut self, delta_time: f32) -> AppEffect {
        if self.intro.advance(delta_time) {
            AppEffect::NavigateNoFade(Screen::Menu)
        } else {
            AppEffect::None
        }
    }

    fn push_loading(
        &self,
        actors: &mut Vec<Actor>,
        progress: Option<&LibraryLoadView>,
        _policy: &Policy,
    ) {
        let (width, height) = (screen_width(), screen_height());
        let layout = Layout::centered(width, height);
        push_red_backdrop(actors, [width, height], 0.0, -24);
        push_red_streaks(actors, [width, height], 0.5, -22);

        actors.push(layout.panel(320.0, 240.0, [486.0, 182.0], [1.0, 1.0, 1.0, 0.28], 0));
        actors.push(layout.panel(320.0, 240.0, [480.0, 176.0], [0.05, 0.06, 0.09, 0.88], 1));

        let mut heading = layout.text([320.0, 178.0], 0.5, "LOADING".into(), 0.72, WHITE);
        heading.font(MENU_HEADING_FONT);
        heading.z(2);
        actors.push(italic(heading.build(0), -0.14));

        let phase = progress.map_or("Initializing...", |view| phase_label(view.phase));
        let mut phase_text = layout.text([320.0, 212.0], 0.5, phase.into(), 0.55, WHITE);
        phase_text.font(MENU_NORMAL_FONT);
        phase_text.maxwidth(layout.size([440.0, 0.0])[0]);
        phase_text.z(2);
        actors.push(phase_text.build(0));

        let ratio = progress.map_or(0.0, loading_progress);
        actors.push(layout.panel(320.0, 242.0, [BAR_WIDTH + 4.0, BAR_HEIGHT + 4.0], WHITE, 2));
        actors.push(layout.panel(320.0, 242.0, [BAR_WIDTH, BAR_HEIGHT], [0.08, 0.09, 0.12, 1.0], 3));
        if ratio > 0.0 {
            let fill_w = (BAR_WIDTH * ratio).clamp(0.0, BAR_WIDTH);
            let fill_cx = 320.0 - BAR_WIDTH * 0.5 + fill_w * 0.5;
            actors.push(layout.panel(fill_cx, 242.0, [fill_w, BAR_HEIGHT], GOLD, 4));
        }

        let count_text: TextContent = match progress {
            Some(view) if view.finished || (view.total > 0 && view.done >= view.total) => {
                "Done".into()
            }
            Some(view) if view.total > 0 => {
                TextContent::inline_format(format_args!("{} / {}", view.done, view.total))
                    .unwrap_or_else(|| format!("{} / {}", view.done, view.total).into())
            }
            _ => "".into(),
        };
        if !count_text.as_str().is_empty() {
            let mut count = layout.text([320.0, 242.0], 0.5, count_text, 0.45, WHITE);
            count.font(MENU_NORMAL_FONT);
            count.z(5);
            actors.push(count.build(0));
        }

        if let Some(view) = progress
            && !view.line2.is_empty()
        {
            let mut line2 = layout.text([320.0, 272.0], 0.5, view.line2.clone().into(), 0.45, MUTED);
            line2.font(MENU_NORMAL_FONT);
            line2.maxwidth(layout.size([440.0, 0.0])[0]);
            line2.z(2);
            actors.push(line2.build(0));
        }

        let footer: Option<TextContent> = match progress {
            Some(view) if view.can_skip_replaygain => Some("Press Start or Back to skip".into()),
            Some(view) if !view.line3.is_empty() => Some(view.line3.clone().into()),
            _ => None,
        };
        if let Some(text) = footer {
            let mut line3 = layout.text([320.0, 296.0], 0.5, text, 0.42, MUTED);
            line3.font(MENU_NORMAL_FONT);
            line3.maxwidth(layout.size([440.0, 0.0])[0]);
            line3.z(2);
            actors.push(line3.build(0));
        }
    }

    fn push_intro(&self, actors: &mut Vec<Actor>, _policy: &Policy) {
        self.intro.push_actors(actors, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    #[test]
    fn loading_screen_renders_openitg_fonts_and_progress() {
        let startup = OpenItgStartup::default();
        let now = Instant::now();
        let view = LibraryLoadView {
            phase: ContentReloadPhase::Songs,
            done: 5,
            total: 10,
            finished: false,
            line2: Arc::from("Pack A"),
            line3: Arc::from("Song 5"),
            started_at: now,
            phase_started_at: now,
            can_skip_replaygain: false,
        };
        let mut actors = Vec::new();
        startup.push_loading(&mut actors, Some(&view), &());
        assert!(actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { font, content, .. } if *font == MENU_HEADING_FONT && content.as_str() == "LOADING"
        )));
        assert!(actors.iter().any(|actor| matches!(
            actor,
            Actor::Text { font, content, .. } if *font == MENU_NORMAL_FONT && content.as_str() == "5 / 10"
        )));
    }
}
