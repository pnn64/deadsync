//! Requestline new-request alerts: a sound and a popup, both opt-in
//! (ArrowCloud Options > New Request Sound / New Request Popup).
//!
//! Update takes new requests, plays the mounted theme's sound, and keeps the
//! newest arrival for the theme's popup. Requests within `GROUP` of each
//! other make one sound. With "Hold Until Song Ends", a request during
//! gameplay or practice holds its sound until the song is over, so a chime
//! never costs anyone a run.

use super::{App, CurrentScreen};
use deadlib_present::actors::Actor;
use deadsync_chart::SongData;
use deadsync_config::requestline::{
    RequestlineOptions, RequestlineSound, RequestlineSoundTiming, RequestlineVisual,
};
use deadsync_online::requestline::QueueEntry;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Arrivals this close together make one sound.
const GROUP: Duration = Duration::from_secs(2);

/// The newest request, its song resolved against the library on arrival.
#[derive(Debug)]
struct Arrival {
    song: Option<Arc<SongData>>,
    /// The title the site sent, for songs the library doesn't have.
    title: String,
    requester: String,
}

impl Arrival {
    fn title(&self, translit: bool) -> &str {
        self.song
            .as_deref()
            .map_or(self.title.as_str(), |song| song.display_title(translit))
    }
}

/// Library songs by Requestline song id, rebuilt when the song cache changes.
#[derive(Debug, Default)]
struct LibrarySongs {
    generation: Option<u64>,
    by_id: HashMap<String, Arc<SongData>>,
}

impl LibrarySongs {
    fn find(&mut self, song_id: &str) -> Option<Arc<SongData>> {
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            self.by_id = deadsync_simfile::runtime_cache::get_song_cache()
                .iter()
                .flat_map(|pack| pack.songs.iter())
                .filter_map(|song| {
                    let id = deadsync_online::lobby_selection::song_path(song)?;
                    Some((id, Arc::clone(song)))
                })
                .collect();
        }
        self.by_id.get(song_id).cloned()
    }
}

#[derive(Debug, Default)]
pub(super) struct RequestAlerts {
    /// Taking requests: Requestline and ArrowCloud are both on.
    active: bool,
    newest: Option<Arrival>,
    /// Requests that have arrived; the popup counts on from it.
    arrivals: u64,
    last_arrival: Option<Instant>,
    /// A sound owed for requests that arrived mid-song.
    sound_held: bool,
    library: LibrarySongs,
}

impl RequestAlerts {
    /// New requests arrived. Returns whether to play the sound now.
    fn arrive(
        &mut self,
        mut fresh: Vec<QueueEntry>,
        options: &RequestlineOptions,
        in_song: bool,
        now: Instant,
    ) -> bool {
        let count = fresh.len() as u64;
        let Some(newest) = fresh.pop() else {
            return false;
        };
        let grouped = self
            .last_arrival
            .is_some_and(|at| now.saturating_duration_since(at) < GROUP);
        self.last_arrival = Some(now);
        self.arrivals += count;
        let song = if options.visual == RequestlineVisual::Off {
            None
        } else {
            self.library.find(&newest.song_id)
        };
        self.newest = Some(Arrival {
            song,
            title: newest.title,
            requester: newest.name,
        });

        if grouped || options.sound == RequestlineSound::Off {
            return false;
        }
        if in_song && options.sound_timing == RequestlineSoundTiming::Hold {
            self.sound_held = true;
            return false;
        }
        true
    }

    /// Once the song is over, the held sound is due (if a sound is still on).
    fn release(&mut self, options: &RequestlineOptions, in_song: bool) -> bool {
        if !self.sound_held || in_song {
            return false;
        }
        self.sound_held = false;
        options.sound != RequestlineSound::Off
    }

    fn deactivate(&mut self) {
        self.active = false;
        self.newest = None;
        self.last_arrival = None;
        self.sound_held = false;
    }
}

impl App {
    /// Take new requests and play the sound they owe. `options` is `None`
    /// while Requestline or ArrowCloud is off.
    pub(super) fn update_requestline_alerts(
        &mut self,
        options: Option<RequestlineOptions>,
        now: Instant,
    ) {
        let alerts = &mut self.requestline_alerts;
        let Some(options) = options else {
            if alerts.active {
                alerts.deactivate();
            }
            return;
        };
        if !alerts.active {
            alerts.active = true;
            // Requests queued while alerts were off stay quiet.
            drop(self.requestline.take_new_requests());
            return;
        }
        let in_song = matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        );
        let fresh = self.requestline.take_new_requests();
        let now_due = alerts.arrive(fresh, &options, in_song, now);
        let held_due = alerts.release(&options, in_song);
        if (now_due || held_due)
            && let Some(path) = self.request_toast.request_sound(&options)
        {
            deadlib_log::info!(
                "requestline: new-request sound {}{}",
                options.sound.as_str(),
                if held_due {
                    " (held until the song ended)"
                } else {
                    ""
                }
            );
            self.ui_sfx.play(&mut self.audio, path);
        }
    }

    /// Hand the mounted theme the newest request for its popup.
    pub(super) fn push_request_toast_actors(&mut self, actors: &mut Vec<Actor>, now: Instant) {
        let Some(options) = self.frame_policy.requestline else {
            return;
        };
        if self.requestline_alerts.newest.is_none() {
            return;
        }
        let screen = self.state.screens.current_screen;
        let sides = self.overlay_sides(screen);
        let gameplay = match screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            _ => None,
        }
        .and_then(|state| {
            state
                .presentation
                .chat_layout(&state.stage, &state.lobby_session)
        });
        let alerts = &self.requestline_alerts;
        let Some(newest) = alerts.newest.as_ref() else {
            return;
        };
        self.request_toast.push_request_toast(
            actors,
            &self.asset_manager,
            deadsync_theme::views::RequestToastView {
                screen,
                gameplay,
                tournament: self.frame_config.tournament.enabled,
                sides,
                title: newest.title(self.frame_config.translated_titles),
                requester: &newest.requester,
                arrivals: alerts.arrivals,
                now,
                options,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> QueueEntry {
        QueueEntry {
            id: id.to_owned(),
            song_id: format!("p/{id}"),
            title: format!("Song {id}"),
            name: format!("viewer {id}"),
            chart: None,
        }
    }

    fn on() -> RequestlineOptions {
        RequestlineOptions {
            enabled: true,
            sound: RequestlineSound::Chime,
            visual: RequestlineVisual::Notes,
            ..Default::default()
        }
    }

    #[test]
    fn a_burst_counts_every_request_and_makes_one_sound() {
        let mut alerts = RequestAlerts::default();
        let t0 = Instant::now();
        assert!(alerts.arrive(vec![entry("a")], &on(), false, t0));
        let t1 = t0 + Duration::from_secs(1);
        assert!(!alerts.arrive(vec![entry("b"), entry("c")], &on(), false, t1));
        assert_eq!(alerts.arrivals, 3);
        let newest = alerts.newest.as_ref().unwrap();
        assert_eq!(
            (newest.title(false), newest.requester.as_str()),
            ("Song c", "viewer c")
        );
        // Past the grouping: a new sound.
        assert!(alerts.arrive(vec![entry("d")], &on(), false, t0 + Duration::from_secs(3)));
        assert!(!alerts.arrive(Vec::new(), &on(), false, t0 + Duration::from_secs(9)));
        assert_eq!(alerts.arrivals, 4);
    }

    #[test]
    fn mid_song_the_sound_waits_for_the_song_to_end() {
        let mut alerts = RequestAlerts::default();
        let t0 = Instant::now();
        assert!(!alerts.arrive(vec![entry("a")], &on(), true, t0), "held");
        assert!(alerts.newest.is_some(), "the popup still has it at once");
        let t30 = t0 + Duration::from_secs(30);
        assert!(!alerts.arrive(vec![entry("b")], &on(), true, t30));
        assert!(!alerts.release(&on(), true), "still in the song");
        assert!(alerts.release(&on(), false), "once, after the song");
        assert!(!alerts.release(&on(), false));

        let now = RequestlineOptions {
            sound_timing: RequestlineSoundTiming::Now,
            ..on()
        };
        assert!(alerts.arrive(vec![entry("c")], &now, true, t0 + Duration::from_secs(60)));
    }

    #[test]
    fn turning_the_sound_off_mid_song_drops_the_held_one() {
        let mut alerts = RequestAlerts::default();
        alerts.arrive(vec![entry("a")], &on(), true, Instant::now());
        let quiet = RequestlineOptions {
            sound: RequestlineSound::Off,
            ..on()
        };
        assert!(!alerts.release(&quiet, false));
    }

    #[test]
    fn turning_alerts_off_forgets_the_newest_and_the_held_sound() {
        let mut alerts = RequestAlerts {
            active: true,
            ..Default::default()
        };
        alerts.arrive(vec![entry("a")], &on(), true, Instant::now());
        alerts.deactivate();
        assert!(alerts.newest.is_none());
        assert!(!alerts.release(&on(), false));
        assert_eq!(alerts.arrivals, 1, "the popup's count only moves on");
    }
}
