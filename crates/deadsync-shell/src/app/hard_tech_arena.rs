//! Per-profile event lifetime. Each request owns a one-shot channel, so
//! replacing a profile or an attempt also discards its outstanding replies.
use super::{ActiveGameplayStage, App, CurrentScreen, GameplayState, select_music};
use deadlib_os::calendar::CivilDateTime;
use deadlib_present::actors::Actor;
use deadsync_input::VirtualAction;
use deadsync_online::arrowcloud::{self, hard_tech_arena as api};
use deadsync_profile::{
    self as profile, PlayerSide, TimingWindowsOption, TurnOption, player_side_for_index,
    player_side_index,
};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_score::{
    ArrowCloudSubmitUiStatus,
    hard_tech_arena::{self as event, PACK, Play, State},
};
use deadsync_theme::views::HardTechArenaView;
use std::io::Write;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

type Pending<T> = Option<Receiver<Result<T, String>>>;

fn request<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Pending<T> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("hard-tech-arena".into())
        .spawn(move || {
            let _ = tx.send(work());
        });
    Some(rx)
}

fn poll<T>(pending: &mut Pending<T>) -> Option<Result<T, String>> {
    let result = match pending.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("ArrowCloud event request interrupted".into()),
    };
    *pending = None;
    Some(result)
}

struct Attempt {
    hash: String,
    title: String,
    started: Instant,
    local: CivilDateTime,
    authorization: Pending<()>,
    result: Option<Result<Play, &'static str>>,
}

#[derive(Default)]
struct Player {
    id: Option<String>,
    key: String,
    joined: bool,
    cmod: bool,
    state: State,
    error: Option<String>,
    loading: Pending<State>,
    attempt: Option<Attempt>,
    warning: Option<(Instant, String)>,
    play: Option<Play>,
    submitted: bool,
    page: Option<usize>,
    opened: Option<Instant>,
}

fn invalid_mods(
    valid: bool,
    windows: TimingWindowsOption,
    turn: TurnOption,
) -> Option<&'static str> {
    if !valid {
        return Some("GrooveStats checks failed.\nSee the QR code page for more info.");
    }
    let disabled = windows.disabled_windows();
    if disabled[3] || disabled[4] {
        return Some("Decents and Way Offs need to be on.");
    }
    if matches!(
        turn,
        TurnOption::Left
            | TurnOption::Right
            | TurnOption::Shuffle
            | TurnOption::Blender
            | TurnOption::Random
    ) {
        return Some("Left/Right/Shuffle is not allowed.");
    }
    None
}

impl Player {
    fn load(&mut self) {
        if self.id.is_none() {
            self.error = Some("Choose a non-guest profile to participate".into());
        } else if self.key.trim().is_empty() {
            self.error = Some("Link your profile to ArrowCloud to participate".into());
        } else {
            let key = self.key.clone();
            self.loading = request(move || api::state(&key));
            if self.error.is_some() {
                self.error = Some("Loading from ArrowCloud".into());
            }
        }
    }

    fn sync_profile(&mut self, side: PlayerSide, joined: bool, entering: bool) {
        if !joined {
            *self = Self::default();
            return;
        }
        let id = profile::runtime_active_local_profile_id_for_side(side);
        let profile = profile::runtime_profile_for_side(side);
        let changed = !self.joined || self.id != id || self.key != profile.arrowcloud_api_key;
        if changed {
            *self = Self {
                joined: true,
                id,
                key: profile.arrowcloud_api_key,
                error: Some("Loading from ArrowCloud".into()),
                ..Self::default()
            };
        }
        self.cmod = matches!(profile.scroll_speed, ScrollSpeedSetting::CMod(_));
        if entering || changed {
            self.warning = None;
            self.attempt = None;
            self.play = None;
            self.load();
        }
    }

    fn warn(&mut self, message: String) {
        self.warning = Some((Instant::now(), message));
    }

    fn log(&self, message: String) {
        let Some(id) = &self.id else { return };
        let date = &self.state.start_date;
        if date.is_empty() {
            return;
        }
        let id = id.clone();
        let date = date.clone();
        let time = CivilDateTime::local_now();
        let _ = std::thread::Builder::new()
            .name("arena-log".into())
            .spawn(move || {
                let dir = profile::app_runtime::local_profile_dir(&id).join(PACK);
                let write = || -> std::io::Result<()> {
                    std::fs::create_dir_all(&dir)?;
                    let mut file = std::fs::OpenOptions::new()
                        .append(true)
                        .create(true)
                        .open(dir.join(format!("log-{date}.txt")))?;
                    writeln!(
                        file,
                        "{:02}:{:02}:{:02}: {message}",
                        time.hour(),
                        time.minute(),
                        time.second()
                    )
                };
                if let Err(e) = write() {
                    deadlib_log::warn!("Hard Tech Arena log: {e}");
                }
            });
    }

    fn begin(&mut self, title: &str, hash: &str) {
        if let Some(error) = self.error.clone() {
            self.warn(format!("Cannot participate\n{error}"));
            return;
        }
        // A pre-song snapshot must never overwrite a newly authorized set.
        self.loading = None;
        let key = self.key.clone();
        let chart = hash.to_owned();
        self.attempt = Some(Attempt {
            title: title.to_owned(),
            hash: hash.to_owned(),
            started: Instant::now(),
            local: CivilDateTime::local_now(),
            authorization: request(move || api::start(&key, &chart)),
            result: None,
        });
    }

    fn tick(&mut self, side: PlayerSide, screen: CurrentScreen) {
        if let Some(reply) = poll(&mut self.loading) {
            match reply {
                Ok(state) => {
                    self.state = state;
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(error);
                }
            }
        }
        // An accepted attempt needs no further work during gameplay.
        if self
            .attempt
            .as_ref()
            .is_some_and(|a| a.authorization.is_none() && a.result.is_none())
        {
            return;
        }
        if let Some(mut attempt) = self.attempt.take() {
            if let Some(authorization) = poll(&mut attempt.authorization) {
                if let Err(error) = authorization {
                    self.warn(error);
                    self.load();
                    return;
                }
                self.state.accepted(attempt.started, attempt.local);
                self.log(format!(
                    "Started song {} (hash {})",
                    attempt.title, attempt.hash
                ));
            }
            if attempt.authorization.is_some() || attempt.result.is_none() {
                self.attempt = Some(attempt);
                return;
            }
            let log_prefix = format!("Finished song {} (hash {})", attempt.title, attempt.hash);
            match attempt.result.take().unwrap() {
                Ok(mut play) => {
                    let penalty = play.penalty.map_or_else(String::new, |p| {
                        format!(" (CMOD PENALTY {:.2})", f64::from(p) / 100.)
                    });
                    self.log(format!(
                        "{log_prefix} with difficulty {:.1}{penalty} (EX Score: {:.2}, Score Bonus: {:.2})",
                        f64::from(play.difficulty) / 100., play.ex, f64::from(play.bonus) / 100.
                    ));
                    self.state.record(&mut play);
                    self.play = Some(play);
                }
                Err(reason) => {
                    self.log(format!("{log_prefix} not counted. Reason: {reason}"));
                    if reason != "Failed" {
                        self.warn(format!("Pass not counted\n{reason}"));
                    }
                }
            }
        }
        if screen == CurrentScreen::Evaluation
            && !self.submitted
            && let Some(play) = &self.play
            && arrowcloud::submit_ui_status_for_side(&play.pass.hash, side)
                == Some(ArrowCloudSubmitUiStatus::Submitted)
        {
            self.submitted = true;
            self.page = Some(2);
            self.opened = Some(Instant::now());
            self.load();
        }
    }
}

#[derive(Default)]
pub(super) struct Runtime {
    players: [Player; 2],
    screen: Option<CurrentScreen>,
    generation: u64,
    joined: [bool; 2],
    event_song: bool,
}

fn index(stage: &ActiveGameplayStage, player: usize) -> usize {
    player_side_index(deadsync_profile_gameplay::profile_side_from_gameplay(
        stage.setup.session.runtime_player_side(player),
    ))
}

impl Runtime {
    pub(super) fn start(&mut self, gs: &GameplayState) {
        self.event_song = deadsync_simfile::event_intro::song_pack_group(gs.song()) == Some(PACK);
        for player in &mut self.players {
            player.attempt = None;
            player.play = None;
            player.page = None;
            player.submitted = false;
            player.warning = None;
        }
        if !self.event_song || gs.autoplay_blocks_scoring() || gs.autoplay_used() {
            return;
        }
        for i in 0..gs.num_players() {
            let idx = index(&gs.stage, i);
            let player = &mut self.players[idx];
            if !player.joined
                || player.id != gs.setup.session.active_profile_ids[idx]
                || player.key != gs.profiles()[i].arrowcloud_api_key
            {
                player.warn("Reload your ArrowCloud profile to participate".into());
                continue;
            }
            player.begin(&gs.song().title, &gs.charts()[i].short_hash);
        }
    }

    pub(super) fn finish(&mut self, gs: &ActiveGameplayStage) {
        for i in 0..gs.num_players() {
            let player = &mut self.players[index(gs, i)];
            let Some(attempt) = player.attempt.as_mut() else {
                continue;
            };
            if attempt.hash != gs.charts()[i].short_hash {
                continue;
            }
            let outcome = gs.individual_song_outcome(i);
            let profile = &gs.profiles()[i];
            let passed = deadsync_score::gameplay_run_passed(
                outcome.song_completed_naturally,
                outcome.is_failing,
                outcome.life,
                outcome.fail_time.is_some(),
            );
            attempt.result = Some(if !passed {
                Err("Failed")
            } else if let Some(reason) = invalid_mods(
                deadsync_profile_gameplay::groovestats_eval_state_from_app_runtime(gs, i).valid,
                profile.timing_windows,
                profile.turn_option,
            ) {
                Err(reason)
            } else {
                event::score(
                    &attempt.title,
                    &attempt.hash,
                    matches!(profile.scroll_speed, ScrollSpeedSetting::CMod(_)),
                    gs.stage_ex_score_percent(i),
                )
                .ok_or("Missing event difficulty in song title")
            });
        }
    }

    pub(super) fn overlay_visible(&self, screen: CurrentScreen) -> bool {
        self.screen == Some(screen) && self.players.iter().any(|p| p.page.is_some())
    }

    pub(super) fn input(&mut self, action: VirtualAction) -> Option<PlayerSide> {
        use VirtualAction::*;
        let i = match action {
            p1_left | p1_menu_left | p1_right | p1_menu_right | p1_start | p1_select => 0,
            p2_left | p2_menu_left | p2_right | p2_menu_right | p2_start | p2_select => 1,
            _ => return None,
        };
        let pages = if self.screen == Some(CurrentScreen::Evaluation) {
            3
        } else {
            2
        };
        let page = self.players[i].page?;
        self.players[i].page = match action {
            p1_left | p1_menu_left | p2_left | p2_menu_left => Some((page + pages - 1) % pages),
            p1_right | p1_menu_right | p2_right | p2_menu_right => Some((page + 1) % pages),
            p1_select | p2_select => return Some(player_side_for_index(i)),
            _ => None,
        };
        None
    }

    pub(super) fn draw(
        &self,
        actors: &mut Vec<Actor>,
        screen: CurrentScreen,
        music: &select_music::State,
    ) {
        let (pack, penalties) = match screen {
            CurrentScreen::SelectMusic => {
                let Some(selection) = select_music::hard_tech_arena_selection(
                    music,
                    self.players.each_ref().map(|p| p.cmod),
                ) else {
                    return;
                };
                selection
            }
            CurrentScreen::Gameplay | CurrentScreen::Evaluation => (self.event_song, [None; 2]),
            _ => return,
        };
        let now = Instant::now();
        let views = std::array::from_fn(|i| {
            let p = &self.players[i];
            p.joined.then(|| HardTechArenaView {
                timer: p.state.timer(now),
                state: &p.state,
                page: p.page,
                page_elapsed: p
                    .opened
                    .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32()),
                play: p.play.as_ref(),
                penalty: penalties[i],
                error: p.error.as_deref(),
                warning: p.warning.as_ref().and_then(|(start, text)| {
                    let left = 5.0 - now.saturating_duration_since(*start).as_secs_f32();
                    (left > 0.).then_some((text.as_str(), left.min(1.)))
                }),
            })
        });
        deadsync_theme_simply_love::screens::components::shared::hard_tech_arena::push(
            actors, screen, pack, views,
        );
    }
}

impl App {
    pub(super) fn sync_hard_tech_arena(&mut self) {
        let screen = self.state.screens.current_screen;
        let music = &mut self.state.screens.select_music_state;
        if !self.frame_config.enable_hard_tech_arena
            || !self.frame_config.enable_arrowcloud
            || matches!(screen, CurrentScreen::Menu | CurrentScreen::SelectProfile)
            || (screen == CurrentScreen::SelectMusic && !event::active(CivilDateTime::local_now()))
        {
            self.arena = None;
            music.hard_tech_arena_enabled = false;
            music.hard_tech_arena_requested = false;
            return;
        }
        if self.arena.is_none() && screen != CurrentScreen::SelectMusic {
            return;
        }
        let runtime = self.arena.get_or_insert_with(Default::default);
        let entering = runtime.screen != Some(screen);
        if entering {
            runtime.screen = Some(screen);
            for player in &mut runtime.players {
                player.page = None;
            }
        }
        if screen == CurrentScreen::SelectMusic {
            music.hard_tech_arena_enabled = true;
            let generation = profile::runtime_profile_generation();
            let joined = select_music::arena_joined_sides(music);
            if entering || generation != runtime.generation || joined != runtime.joined {
                runtime.joined = joined;
                runtime.generation = generation;
                for (i, p) in runtime.players.iter_mut().enumerate() {
                    let side = player_side_for_index(i);
                    p.sync_profile(side, joined[i], entering);
                }
            }
            if std::mem::take(&mut music.hard_tech_arena_requested) {
                for p in &mut runtime.players {
                    p.page = p.joined.then_some(0);
                    p.opened = p.joined.then(Instant::now);
                }
            }
        }
        for (i, p) in runtime.players.iter_mut().enumerate() {
            p.tick(player_side_for_index(i), screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_input::VirtualAction::*;

    #[test]
    fn hard_tech_arena_modifier_rules() {
        let all = TimingWindowsOption::None;
        assert!(invalid_mods(true, all, TurnOption::Mirror).is_none());
        assert!(invalid_mods(false, all, TurnOption::None).is_some());
        for turn in [
            TurnOption::Left,
            TurnOption::Right,
            TurnOption::Shuffle,
            TurnOption::Blender,
            TurnOption::Random,
        ] {
            assert!(invalid_mods(true, all, turn).is_some());
        }
        for windows in [
            TimingWindowsOption::DecentsAndWayOffs,
            TimingWindowsOption::WayOffs,
        ] {
            assert!(invalid_mods(true, windows, TurnOption::None).is_some());
        }
    }

    #[test]
    fn hard_tech_arena_inputs_are_per_side() {
        let mut runtime = Runtime {
            screen: Some(CurrentScreen::Evaluation),
            ..Runtime::default()
        };
        for p in &mut runtime.players {
            p.page = Some(2);
        }
        runtime.input(p2_menu_right);
        assert_eq!(runtime.players[1].page, Some(0));
        assert_eq!(runtime.players[0].page, Some(2));
        runtime.input(p1_start);
        assert!(runtime.overlay_visible(CurrentScreen::Evaluation));
        assert_eq!(runtime.input(p2_select), Some(PlayerSide::P2));
        runtime.input(p2_start);
        assert!(!runtime.overlay_visible(CurrentScreen::Evaluation));
        runtime.screen = Some(CurrentScreen::SelectMusic);
        runtime.players[0].page = Some(0);
        runtime.input(p1_menu_left);
        assert_eq!(runtime.players[0].page, Some(1));
    }

    #[test]
    fn hard_tech_arena_late_authorization_cannot_cross_attempts() {
        let mut player = Player::default();
        let attempt = |rx| Attempt {
            hash: "b437e2b8272efecf".into(),
            title: "[17.5] Not Too Long".into(),
            started: Instant::now(),
            local: CivilDateTime::local_now(),
            authorization: Some(rx),
            result: Some(Ok(event::score(
                "[17.5] Not Too Long",
                "b437e2b8272efecf",
                true,
                95.,
            )
            .unwrap())),
        };
        let (old_tx, old_rx) = mpsc::channel();
        player.attempt = Some(attempt(old_rx));
        player.tick(PlayerSide::P1, CurrentScreen::Gameplay);
        assert_eq!(player.state.current.score, 0);
        let (tx, rx) = mpsc::channel();
        player.attempt = Some(attempt(rx));
        assert!(old_tx.send(Ok(())).is_err());
        tx.send(Err("cooldown".into())).unwrap();
        player.tick(PlayerSide::P1, CurrentScreen::Gameplay);
        assert_eq!(player.state.current.score, 0);
        assert!(player.play.is_none());
        assert!(player.attempt.is_none());
        let (tx, rx) = mpsc::channel();
        player.attempt = Some(attempt(rx));
        tx.send(Ok(())).unwrap();
        player.tick(PlayerSide::P1, CurrentScreen::Gameplay);
        assert_eq!(player.state.current.score, 2047);
        assert_eq!(player.play.as_ref().unwrap().gains, [2047; 3]);
        assert!(player.page.is_none());
        assert!(player.attempt.is_none());
    }
}
