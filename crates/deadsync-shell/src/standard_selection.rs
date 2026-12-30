//! Host-owned pre-song selection flow and profile picker controllers.
//!
//! Themes that render through `SelectionPresentation` can mount these
//! controllers directly without borrowing any concrete theme's screen state.

use crate::ThemeScreen as Screen;
use crate::mounted_selection_flow::SelectFlowHostRuntime;
use deadlib_collection::SmallVec;
use deadsync_assets::language::LanguageBundle;
use deadsync_config::theme::GameFlag;
use deadsync_input::{InputEvent, MenuLrChord, VirtualAction};
use deadsync_profile::picker::{
    PickerBack, PickerSeat, PickerSeats, PickerStart, ProfilePickerView,
};
use deadsync_profile::{ActiveProfile, PlayMode, PlayStyle, PlayerSide, player_side_index};
use deadsync_theme::app_requests::{AppEffect, ProfileRequest, RuntimeRequest};
use deadsync_theme::profile_picker::{
    PROFILE_PICKER_VISIBLE_ROWS, ProfilePickerContext, ProfilePickerPanel,
    ProfilePickerScreenView,
};
use deadsync_theme::select_music::SessionStyleView;
use deadsync_theme::selection::{PlayModeMenu, PlaySelectionMode};
use deadsync_theme::views::{PlaySelectionChoice, PlaySelectionKind, PlaySelectionView};
use deadsync_theme::{ThemeEffect, UiCue};
use std::sync::Arc;

const STYLE_CHOICE_COUNT: usize = 3;
const STYLE_CONFIRM_EXIT_SECONDS: f32 = 0.415;

const MODE_MAX_CHOICES: usize = 16;
const MODE_EXIT_TOTAL_SECONDS: f32 = 0.9;

const PROFILE_LOAD_MIN_SHOW_SECONDS: f32 = 0.325 * 3.0 + 0.1;

const PICKER_EXIT_ANIM_SECONDS: f32 = 0.5;
const PICKER_INVALID_FLASH_SECONDS: f32 = 0.3;

const fn style_for_choice(index: usize, game: GameFlag) -> PlayStyle {
    match (game, index) {
        (GameFlag::Dance, 0) => PlayStyle::Single,
        (GameFlag::Dance, 1) => PlayStyle::Versus,
        (GameFlag::Dance, _) => PlayStyle::Double,
        (GameFlag::Pump, 0) => PlayStyle::PumpSingle,
        (GameFlag::Pump, 1) => PlayStyle::PumpVersus,
        (GameFlag::Pump, _) => PlayStyle::PumpDouble,
    }
}

const fn choice_index_for_style(style: PlayStyle) -> usize {
    match style {
        PlayStyle::Single | PlayStyle::PumpSingle => 0,
        PlayStyle::Versus
        | PlayStyle::PumpVersus
        | PlayStyle::Couple
        | PlayStyle::Routine
        | PlayStyle::PumpCouple
        | PlayStyle::PumpRoutine => 1,
        PlayStyle::Double | PlayStyle::PumpDouble => 2,
    }
}

const fn selection_mode_from_play_mode(mode: PlayMode) -> PlaySelectionMode {
    match mode {
        PlayMode::Regular => PlaySelectionMode::Regular,
        PlayMode::Marathon => PlaySelectionMode::Course,
        PlayMode::PremiumFree => PlaySelectionMode::Free,
    }
}

const fn play_mode_from_selection_mode(mode: PlaySelectionMode) -> PlayMode {
    match mode {
        PlaySelectionMode::Regular => PlayMode::Regular,
        PlaySelectionMode::Course => PlayMode::Marathon,
        PlaySelectionMode::Free => PlayMode::PremiumFree,
    }
}

const fn default_play_mode_for_index(index: usize) -> PlayMode {
    match index {
        0 => PlayMode::Regular,
        1 => PlayMode::Marathon,
        _ => PlayMode::PremiumFree,
    }
}

fn flowing_description(bundle: &LanguageBundle, key: &str, default: &str) -> Arc<str> {
    let raw = bundle.tr_or("SelectMode", key, default);
    let expanded = if raw.contains("\\n") {
        raw.replace("\\n", " ")
    } else {
        raw.to_string()
    };
    Arc::from(expanded.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub(crate) struct StandardSelectStyle {
    color_index: i32,
    selected_index: usize,
    exit_requested: bool,
    exit_elapsed: f32,
    exit_target: Option<Screen>,
    runtime: SelectFlowHostRuntime,
    title: Arc<str>,
    labels: [Arc<str>; STYLE_CHOICE_COUNT],
    join_prompt: Arc<str>,
}

impl StandardSelectStyle {
    pub(crate) fn new(runtime: SelectFlowHostRuntime, language: &LanguageBundle) -> Self {
        let selected_index = choice_index_for_style(runtime.play_style);
        let color_index = runtime.color_index;
        Self {
            color_index,
            selected_index,
            exit_requested: false,
            exit_elapsed: 0.0,
            exit_target: None,
            runtime,
            title: language.tr_or("ScreenTitles", "SelectStyle", "Select Style"),
            labels: [
                language.tr_or("SelectStyle", "SinglePlayer", "1 Player"),
                language.tr_or("SelectStyle", "TwoPlayers", "2 Players"),
                language.tr_or("SelectStyle", "Double", "Double"),
            ],
            join_prompt: language.tr_or("Common", "PressStart", "Press START to Join"),
        }
    }

    pub(crate) const fn color_index(&self) -> i32 {
        self.color_index
    }

    pub(crate) const fn set_color_index(&mut self, color_index: i32) {
        self.color_index = color_index;
    }

    pub(crate) fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.runtime = runtime;
    }

    pub(crate) fn set_selected_index(&mut self, index: usize) {
        self.selected_index = if index < STYLE_CHOICE_COUNT {
            index
        } else {
            choice_index_for_style(self.runtime.play_style)
        };
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        if !self.exit_requested {
            return None;
        }
        self.exit_elapsed += delta_time.max(0.0);
        if let Some(target) = self.exit_target
            && self.exit_elapsed >= STYLE_CONFIRM_EXIT_SECONDS
        {
            self.exit_target = None;
            return Some(ThemeEffect::Navigate(target));
        }
        None
    }

    pub(crate) fn handle_input(&mut self, ev: &InputEvent) -> AppEffect {
        if !ev.pressed || self.exit_requested {
            return ThemeEffect::None;
        }
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p2_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_menu_left => {
                self.selected_index =
                    (self.selected_index + STYLE_CHOICE_COUNT - 1) % STYLE_CHOICE_COUNT;
                ThemeEffect::UiCue(UiCue::Change)
            }
            VirtualAction::p1_right
            | VirtualAction::p2_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_menu_right => {
                self.selected_index = (self.selected_index + 1) % STYLE_CHOICE_COUNT;
                ThemeEffect::UiCue(UiCue::Change)
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                let play_style = style_for_choice(self.selected_index, self.runtime.game);
                self.exit_requested = true;
                self.exit_elapsed = 0.0;
                self.exit_target = Some(Screen::SelectPlayMode);
                self.runtime.play_style = play_style;
                ThemeEffect::sequence(
                    ThemeEffect::UiCue(UiCue::Confirm),
                    ThemeEffect::Runtime(RuntimeRequest::Profile(ProfileRequest::SetPlayStyle(
                        play_style,
                    ))),
                )
            }
            VirtualAction::p1_back | VirtualAction::p2_back => {
                self.exit_requested = true;
                self.exit_target = None;
                ThemeEffect::Navigate(Screen::Menu)
            }
            _ => ThemeEffect::None,
        }
    }

    pub(crate) fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>)) {
        let choices = self.labels.each_ref().map(|label| PlaySelectionChoice {
            label,
            description: None,
            enabled: true,
        });
        let exit_progress = if self.exit_requested && self.exit_target.is_some() {
            (self.exit_elapsed / STYLE_CONFIRM_EXIT_SECONDS).clamp(0.0, 1.0)
        } else {
            0.0
        };
        draw(PlaySelectionView {
            session_style: SessionStyleView {
                double: self.runtime.play_style.is_double(),
                versus: self.runtime.play_style.is_versus(),
                primary_side: self.runtime.primary_side,
            },
            kind: PlaySelectionKind::Style {
                pump: self.runtime.game == GameFlag::Pump,
            },
            title: &self.title,
            choices: &choices,
            selected: self.selected_index,
            player_names: self
                .runtime
                .players
                .each_ref()
                .map(|player| player.joined.then_some(player.display_name.as_str())),
            join_prompt: &self.join_prompt,
            exit_progress,
        });
    }
}

pub(crate) struct StandardSelectPlayMode {
    color_index: i32,
    selected_index: usize,
    menu: Option<&'static PlayModeMenu>,
    menu_labels: Vec<Arc<str>>,
    choice_count: usize,
    exit_requested: bool,
    exit_elapsed: f32,
    exit_target: Option<Screen>,
    runtime: SelectFlowHostRuntime,
    title: Arc<str>,
    default_labels: [Arc<str>; 3],
    default_descriptions: [Arc<str>; 3],
    join_prompt: Arc<str>,
}

impl StandardSelectPlayMode {
    pub(crate) fn new(runtime: SelectFlowHostRuntime, language: &LanguageBundle) -> Self {
        let color_index = runtime.color_index;
        let mut state = Self {
            color_index,
            selected_index: 0,
            menu: None,
            menu_labels: Vec::new(),
            choice_count: 2,
            exit_requested: false,
            exit_elapsed: 0.0,
            exit_target: None,
            runtime,
            title: language.tr_or("ScreenTitles", "SelectMode", "Select Mode"),
            default_labels: [
                language.tr_or("SelectMode", "Regular", "Regular"),
                language.tr_or("SelectMode", "Marathon", "Marathon"),
                language.tr_or("SelectMode", "PremiumFree", "Premium Free"),
            ],
            default_descriptions: [
                flowing_description(
                    language,
                    "RegularDescription",
                    "Choose your songs with a short break between each.",
                ),
                flowing_description(
                    language,
                    "MarathonDescription",
                    "Play a predetermined course of songs without breaking.",
                ),
                flowing_description(
                    language,
                    "PremiumFreeDescription",
                    "Play as many songs as you like within the time limit.",
                ),
            ],
            join_prompt: language.tr_or("Common", "PressStart", "Press START to Join"),
        };
        state.on_enter();
        state
    }

    pub(crate) const fn color_index(&self) -> i32 {
        self.color_index
    }

    pub(crate) const fn set_color_index(&mut self, color_index: i32) {
        self.color_index = color_index;
    }

    pub(crate) fn on_enter(&mut self) {
        self.menu = None;
        self.menu_labels.clear();
        let premium_free = self.runtime.premium_free_available;
        self.choice_count = if premium_free { 3 } else { 2 };
        self.selected_index = match self.runtime.play_mode {
            PlayMode::Regular => 0,
            PlayMode::Marathon => 1,
            PlayMode::PremiumFree if premium_free => 2,
            PlayMode::PremiumFree => 0,
        };
        self.exit_requested = false;
        self.exit_elapsed = 0.0;
        self.exit_target = None;
    }

    pub(crate) fn set_menu(&mut self, menu: &'static PlayModeMenu, preferred_difficulty: usize) {
        assert!(!menu.choices.is_empty() && menu.choices.len() <= MODE_MAX_CHOICES);
        assert!(menu.choices.iter().any(|choice| choice.mode.is_some()));
        let active_mode = selection_mode_from_play_mode(self.runtime.play_mode);
        self.choice_count = menu.choices.len();
        self.selected_index = menu
            .choices
            .iter()
            .position(|choice| {
                choice.mode == Some(active_mode)
                    && choice
                        .difficulty_index
                        .is_none_or(|index| index == preferred_difficulty)
            })
            .or_else(|| menu.choices.iter().position(|choice| choice.mode.is_some()))
            .expect("mode menu contains an available choice");
        self.menu = Some(menu);
        self.menu_labels = menu
            .choices
            .iter()
            .map(|choice| Arc::from(choice.label))
            .collect();
    }

    pub(crate) fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.runtime = runtime;
        if self.selected_index >= self.choice_count {
            self.on_enter();
        }
    }

    fn selected_difficulty(&self) -> Option<usize> {
        self.menu
            .and_then(|menu| menu.choices[self.selected_index].difficulty_index)
    }

    fn move_selection(&mut self, direction: isize) {
        for _ in 0..self.choice_count {
            self.selected_index = (self.selected_index as isize + direction)
                .rem_euclid(self.choice_count as isize) as usize;
            if self
                .menu
                .is_none_or(|menu| menu.choices[self.selected_index].mode.is_some())
            {
                break;
            }
        }
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        if !self.exit_requested {
            return None;
        }
        self.exit_elapsed += delta_time.max(0.0);
        if let Some(target) = self.exit_target
            && self.exit_elapsed >= MODE_EXIT_TOTAL_SECONDS
        {
            self.exit_target = None;
            return Some(ThemeEffect::Navigate(target));
        }
        None
    }

    pub(crate) fn handle_input(&mut self, ev: &InputEvent) -> AppEffect {
        if !ev.pressed || self.exit_requested {
            return ThemeEffect::None;
        }
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
            | VirtualAction::p2_up
            | VirtualAction::p2_menu_up => {
                self.move_selection(-1);
                ThemeEffect::UiCue(UiCue::Change)
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
            | VirtualAction::p2_down
            | VirtualAction::p2_menu_down => {
                self.move_selection(1);
                ThemeEffect::UiCue(UiCue::Change)
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                let play_mode = self.menu.map_or_else(
                    || default_play_mode_for_index(self.selected_index),
                    |menu| {
                        play_mode_from_selection_mode(
                            menu.choices[self.selected_index]
                                .mode
                                .expect("selection skips unavailable outcomes"),
                        )
                    },
                );
                self.exit_requested = true;
                self.exit_elapsed = 0.0;
                self.exit_target = Some(Screen::ProfileLoad);
                self.runtime.play_mode = play_mode;
                let mode = ThemeEffect::Runtime(RuntimeRequest::Profile(
                    ProfileRequest::SetPlayMode(play_mode),
                ));
                let selection = if let Some(index) = self.selected_difficulty() {
                    ThemeEffect::Batch(vec![
                        mode,
                        ThemeEffect::Runtime(RuntimeRequest::Profile(
                            ProfileRequest::SetPreferredDifficulty(index),
                        )),
                    ])
                } else {
                    mode
                };
                ThemeEffect::sequence(ThemeEffect::UiCue(UiCue::Confirm), selection)
            }
            VirtualAction::p1_back | VirtualAction::p2_back => {
                self.exit_requested = true;
                self.exit_elapsed = 0.0;
                self.exit_target = Some(Screen::Menu);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        }
    }

    pub(crate) fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>)) {
        let choices: SmallVec<[PlaySelectionChoice<'_>; 8]> = if let Some(menu) = self.menu {
            menu.choices
                .iter()
                .zip(&self.menu_labels)
                .map(|(choice, label)| PlaySelectionChoice {
                    label,
                    description: None,
                    enabled: choice.mode.is_some(),
                })
                .collect()
        } else {
            (0..self.choice_count)
                .map(|index| PlaySelectionChoice {
                    label: &self.default_labels[index],
                    description: Some(&self.default_descriptions[index]),
                    enabled: true,
                })
                .collect()
        };
        let exit_progress = if self.exit_requested {
            (self.exit_elapsed / MODE_EXIT_TOTAL_SECONDS).clamp(0.0, 1.0)
        } else {
            0.0
        };
        draw(PlaySelectionView {
            session_style: SessionStyleView {
                double: self.runtime.play_style.is_double(),
                versus: self.runtime.play_style.is_versus(),
                primary_side: self.runtime.primary_side,
            },
            kind: PlaySelectionKind::Mode,
            title: &self.title,
            choices: &choices,
            selected: self.selected_index,
            player_names: self
                .runtime
                .players
                .each_ref()
                .map(|player| player.joined.then_some(player.display_name.as_str())),
            join_prompt: &self.join_prompt,
            exit_progress,
        });
    }
}

pub(crate) struct StandardProfileLoad {
    color_index: i32,
    elapsed: f32,
    next_screen: Option<Screen>,
}

impl StandardProfileLoad {
    pub(crate) const fn new() -> Self {
        Self {
            color_index: 0,
            elapsed: 0.0,
            next_screen: None,
        }
    }

    pub(crate) const fn color_index(&self) -> i32 {
        self.color_index
    }

    pub(crate) const fn set_color_index(&mut self, color_index: i32) {
        self.color_index = color_index;
    }

    pub(crate) const fn elapsed_seconds(&self) -> f32 {
        self.elapsed
    }

    pub(crate) const fn sync_ready(&mut self, next: Screen) {
        self.next_screen = Some(next);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.elapsed += delta_time.max(0.0);
        if self.elapsed >= PROFILE_LOAD_MIN_SHOW_SECONDS {
            return self.next_screen.map(ThemeEffect::Navigate);
        }
        None
    }
}

struct StandardProfileChoice {
    kind: ActiveProfile,
    display_name: Arc<str>,
    avatar_key: Option<Arc<str>>,
    total_songs: Arc<str>,
}

const fn menu_lr_side(action: VirtualAction) -> Option<PlayerSide> {
    match action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right => Some(PlayerSide::P1),
        VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(PlayerSide::P2),
        _ => None,
    }
}

fn expand_markers(text: Arc<str>) -> Arc<str> {
    if !text.as_bytes().contains(&b'&') {
        return text;
    }
    deadlib_present::font::replace_markers(text.as_ref())
        .into_owned()
        .into()
}

fn format_songs_played(language: &LanguageBundle, count: u32) -> Arc<str> {
    let count_str = count.to_string();
    if count == 1 {
        if language.lookup("SelectProfile", "SongPlayedSingular").is_some() {
            language.tr_fmt("SelectProfile", "SongPlayedSingular", &[("count", &count_str)])
        } else {
            Arc::from(format!("{count_str} Song Played"))
        }
    } else if language.lookup("SelectProfile", "SongPlayedPlural").is_some() {
        language.tr_fmt("SelectProfile", "SongPlayedPlural", &[("count", &count_str)])
    } else {
        Arc::from(format!("{count_str} Songs Played"))
    }
}

fn selected_profile_index(choices: &[StandardProfileChoice], active: &ActiveProfile) -> usize {
    match active {
        ActiveProfile::Guest => 0,
        ActiveProfile::Local { id } => choices
            .iter()
            .position(|choice| matches!(&choice.kind, ActiveProfile::Local { id: cid } if cid == id))
            .unwrap_or(0),
    }
}

pub(crate) struct StandardProfilePicker {
    color_index: i32,
    fast_switch: bool,
    seats: PickerSeats,
    selected_index: [usize; 2],
    exit_anim: bool,
    exit_elapsed: f32,
    invalid_flash_t: [f32; 2],
    choices: Vec<StandardProfileChoice>,
    three_key_navigation: bool,
    menu_lr_chords: [MenuLrChord; 2],
    menu_lr_undo: [i8; 2],
    title: Arc<str>,
    join_text: Arc<str>,
    waiting_text: Arc<str>,
}

impl StandardProfilePicker {
    pub(crate) fn new(
        view: ProfilePickerView,
        context: ProfilePickerContext,
        language: &LanguageBundle,
    ) -> Self {
        let mut choices = Vec::with_capacity(view.profiles.len() + 1);
        choices.push(StandardProfileChoice {
            kind: ActiveProfile::Guest,
            display_name: language.tr_or("SelectProfile", "GuestLabel", "[GUEST]"),
            avatar_key: None,
            total_songs: Arc::from(""),
        });
        for profile in view.profiles {
            choices.push(StandardProfileChoice {
                kind: ActiveProfile::Local { id: profile.id },
                display_name: Arc::from(profile.display_name),
                avatar_key: profile.avatar_key.map(Arc::from),
                total_songs: format_songs_played(language, profile.total_songs_played),
            });
        }
        let selected_index = [
            selected_profile_index(&choices, &view.default_profiles[0]),
            selected_profile_index(&choices, &view.default_profiles[1]),
        ];
        Self {
            color_index: context.color_index,
            fast_switch: context.fast_switch,
            seats: PickerSeats::new(context.joined.unwrap_or([true, false])),
            selected_index,
            exit_anim: false,
            exit_elapsed: 0.0,
            invalid_flash_t: [PICKER_INVALID_FLASH_SECONDS; 2],
            choices,
            three_key_navigation: view.three_key_navigation,
            menu_lr_chords: [MenuLrChord::default(); 2],
            menu_lr_undo: [0; 2],
            title: language.tr_or("ScreenTitles", "SelectProfile", "Select Profile"),
            join_text: expand_markers(language.tr_or(
                "SelectProfile",
                "JoinText",
                "Press START to join",
            )),
            waiting_text: expand_markers(language.tr_or(
                "SelectProfile",
                "WaitingText",
                "Waiting...",
            )),
        }
    }

    pub(crate) const fn color_index(&self) -> i32 {
        self.color_index
    }

    pub(crate) const fn set_color_index(&mut self, color_index: i32) {
        self.color_index = color_index;
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        let dt = delta_time.max(0.0);
        for flash in &mut self.invalid_flash_t {
            *flash = (*flash + dt).min(PICKER_INVALID_FLASH_SECONDS);
        }
        if self.exit_anim {
            self.exit_elapsed = (self.exit_elapsed + dt).min(PICKER_EXIT_ANIM_SECONDS);
        }
    }

    fn shift_choice(&mut self, side: PlayerSide, dir: i32) -> bool {
        let player = player_side_index(side);
        if self.seats.states()[player] != PickerSeat::Choosing {
            return false;
        }
        let old = self.selected_index[player];
        if dir < 0 {
            if self.selected_index[player] > 0 {
                self.selected_index[player] -= 1;
            }
        } else if self.selected_index[player] + 1 < self.choices.len() {
            self.selected_index[player] += 1;
        }
        self.selected_index[player] != old
    }

    fn handle_cancel(&mut self, side: PlayerSide, effects: &mut Vec<AppEffect>) {
        match self.seats.back(side) {
            PickerBack::SeatChanged => effects.push(ThemeEffect::UiCue(UiCue::Unjoin)),
            PickerBack::OtherJoined => {}
            PickerBack::Cancelled => {
                self.exit_anim = true;
                self.exit_elapsed = 0.0;
                effects.push(ThemeEffect::Navigate(if self.fast_switch {
                    Screen::SelectMusic
                } else {
                    Screen::Menu
                }));
            }
        }
    }

    fn handle_start(&mut self, side: PlayerSide, effects: &mut Vec<AppEffect>) {
        let choices = self
            .selected_index
            .map(|index| self.choices.get(index).map(|choice| &choice.kind));
        match self.seats.start(side, choices) {
            PickerStart::Waiting => {}
            PickerStart::Joined => effects.push(ThemeEffect::UiCue(UiCue::Confirm)),
            PickerStart::DuplicateProfile => {
                self.invalid_flash_t[player_side_index(side)] = 0.0;
                effects.push(ThemeEffect::UiCue(UiCue::Invalid));
            }
            PickerStart::Confirmed => {
                self.exit_anim = true;
                self.exit_elapsed = 0.0;
                let [p1_joined, p2_joined] = self.seats.states().map(PickerSeat::joined);
                let selected_profile = |choice: Option<&ActiveProfile>, joined: bool| {
                    choice
                        .filter(|_| joined)
                        .cloned()
                        .unwrap_or(ActiveProfile::Guest)
                };
                let [p1, p2] = choices;
                let p1 = selected_profile(p1, p1_joined);
                let p2 = selected_profile(p2, p2_joined);
                effects.extend([
                    ThemeEffect::UiCue(UiCue::Confirm),
                    ThemeEffect::Runtime(RuntimeRequest::Profile(ProfileRequest::Select {
                        p1,
                        p2,
                        p1_joined,
                        p2_joined,
                        fast_switch: self.fast_switch,
                    })),
                ]);
            }
        }
    }

    pub(crate) fn handle_input(&mut self, ev: &InputEvent, effects: &mut Vec<AppEffect>) {
        let chord_side = if self.three_key_navigation {
            menu_lr_side(ev.action).and_then(|side| {
                self.menu_lr_chords[player_side_index(side)]
                    .update(ev)
                    .then_some(side)
            })
        } else {
            None
        };
        if !ev.pressed {
            if let Some(side) = menu_lr_side(ev.action) {
                self.menu_lr_undo[player_side_index(side)] = 0;
            }
            return;
        }
        if self.exit_anim {
            return;
        }
        if let Some(side) = chord_side {
            let undo = self.menu_lr_undo[player_side_index(side)];
            self.menu_lr_undo[player_side_index(side)] = 0;
            if undo != 0 {
                let _ = self.shift_choice(side, i32::from(undo));
            }
            self.handle_cancel(side, effects);
            return;
        }
        match ev.action {
            VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p1_left
            | VirtualAction::p1_menu_left => {
                let shifted = self.shift_choice(PlayerSide::P1, -1);
                self.menu_lr_undo[0] = i8::from(shifted);
                if shifted {
                    effects.push(ThemeEffect::UiCue(UiCue::Expand));
                }
            }
            VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p1_right
            | VirtualAction::p1_menu_right => {
                let shifted = self.shift_choice(PlayerSide::P1, 1);
                self.menu_lr_undo[0] = if shifted { -1 } else { 0 };
                if shifted {
                    effects.push(ThemeEffect::UiCue(UiCue::Expand));
                }
            }
            VirtualAction::p1_start => self.handle_start(PlayerSide::P1, effects),
            VirtualAction::p1_back | VirtualAction::p1_select => {
                self.handle_cancel(PlayerSide::P1, effects);
            }
            VirtualAction::p2_up
            | VirtualAction::p2_menu_up
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                let shifted = self.shift_choice(PlayerSide::P2, -1);
                self.menu_lr_undo[1] = i8::from(shifted);
                if shifted {
                    effects.push(ThemeEffect::UiCue(UiCue::Expand));
                }
            }
            VirtualAction::p2_down
            | VirtualAction::p2_menu_down
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                let shifted = self.shift_choice(PlayerSide::P2, 1);
                self.menu_lr_undo[1] = if shifted { -1 } else { 0 };
                if shifted {
                    effects.push(ThemeEffect::UiCue(UiCue::Expand));
                }
            }
            VirtualAction::p2_start => self.handle_start(PlayerSide::P2, effects),
            VirtualAction::p2_back | VirtualAction::p2_select => {
                self.handle_cancel(PlayerSide::P2, effects);
            }
            _ => {}
        }
    }

    pub(crate) fn with_view(
        &self,
        alpha: f32,
        draw: &mut dyn FnMut(ProfilePickerScreenView<'_>),
    ) {
        let seats = self.seats.states();
        let panels = std::array::from_fn(|player| {
            let index = self.selected_index[player];
            let choice = self.choices.get(index);
            let names = std::array::from_fn(|row| {
                let offset = row as isize - (PROFILE_PICKER_VISIBLE_ROWS / 2) as isize;
                let neighbor = index.checked_add_signed(offset)?;
                self.choices.get(neighbor).map(|entry| &entry.display_name)
            });
            ProfilePickerPanel {
                joined: seats[player].joined(),
                ready: seats[player] == PickerSeat::Ready,
                names,
                avatar: choice.and_then(|entry| entry.avatar_key.as_ref()),
                songs_played: choice.map(|entry| &entry.total_songs),
                invalid_choice: self.invalid_flash_t[player] < PICKER_INVALID_FLASH_SECONDS,
            }
        });
        let exit_alpha = if self.exit_anim {
            (1.0 - self.exit_elapsed / PICKER_EXIT_ANIM_SECONDS).clamp(0.0, 1.0)
        } else {
            1.0
        };
        draw(ProfilePickerScreenView {
            title: &self.title,
            join_text: &self.join_text,
            waiting_text: &self.waiting_text,
            panels,
            alpha: alpha * exit_alpha,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_core::input::InputSource;
    use deadsync_profile::picker::ProfilePickerEntryView;
    use deadsync_profile::{JudgmentGraphic, MiniIndicator, NoteSkin, ScrollOption};
    use deadsync_theme::selection::PlayModeMenuChoice;
    use std::time::Instant;

    fn press(action: VirtualAction) -> InputEvent {
        let now = Instant::now();
        InputEvent::new(action, 0, true, InputSource::Keyboard, now, 0, now, now)
    }

    fn host_runtime(game: GameFlag) -> SelectFlowHostRuntime {
        SelectFlowHostRuntime {
            primary_side: 0,
            players: Default::default(),
            game,
            play_style: match game {
                GameFlag::Dance => PlayStyle::Single,
                GameFlag::Pump => PlayStyle::PumpSingle,
            },
            play_mode: PlayMode::Regular,
            premium_free_available: false,
            color_index: 3,
        }
    }

    #[test]
    fn standard_select_style_handles_dance_pump_and_confirm_timing() {
        let language = deadsync_assets::language::load_for_tests("en");
        let mut style = StandardSelectStyle::new(host_runtime(GameFlag::Pump), &language);
        assert!(matches!(
            style.handle_input(&press(VirtualAction::p1_right)),
            ThemeEffect::UiCue(UiCue::Change)
        ));
        let effect = style.handle_input(&press(VirtualAction::p1_start));
        let mut effects = Vec::new();
        effect.append_to(&mut effects);
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::UiCue(UiCue::Confirm),
                ThemeEffect::Runtime(RuntimeRequest::Profile(ProfileRequest::SetPlayStyle(
                    PlayStyle::PumpVersus
                )))
            ]
        ));
        assert!(style.update(0.2).is_none());
        assert!(matches!(
            style.update(0.25),
            Some(ThemeEffect::Navigate(Screen::SelectPlayMode))
        ));
    }

    #[test]
    fn standard_select_mode_skips_unavailable_authored_choices_and_sets_difficulty() {
        static MENU: PlayModeMenu = PlayModeMenu {
            choices: &[
                PlayModeMenuChoice {
                    label: "First",
                    mode: Some(PlaySelectionMode::Regular),
                    difficulty_index: Some(0),
                },
                PlayModeMenuChoice {
                    label: "Locked",
                    mode: None,
                    difficulty_index: None,
                },
                PlayModeMenuChoice {
                    label: "Heavy",
                    mode: Some(PlaySelectionMode::Regular),
                    difficulty_index: Some(3),
                },
                PlayModeMenuChoice {
                    label: "Nonstop",
                    mode: Some(PlaySelectionMode::Course),
                    difficulty_index: None,
                },
            ],
        };
        let language = deadsync_assets::language::load_for_tests("en");
        let mut mode = StandardSelectPlayMode::new(host_runtime(GameFlag::Dance), &language);
        mode.set_menu(&MENU, 3);
        let mut selected = usize::MAX;
        mode.with_view(&mut |view| {
            selected = view.selected;
            assert_eq!(view.choices.len(), 4);
            assert!(!view.choices[1].enabled);
        });
        assert_eq!(selected, 2);

        assert!(matches!(
            mode.handle_input(&press(VirtualAction::p2_left)),
            ThemeEffect::UiCue(UiCue::Change)
        ));
        mode.with_view(&mut |view| selected = view.selected);
        assert_eq!(selected, 0);

        assert!(matches!(
            mode.handle_input(&press(VirtualAction::p2_right)),
            ThemeEffect::UiCue(UiCue::Change)
        ));
        let mut effects = Vec::new();
        mode.handle_input(&press(VirtualAction::p2_start))
            .append_to(&mut effects);
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::UiCue(UiCue::Confirm),
                ThemeEffect::Runtime(RuntimeRequest::Profile(ProfileRequest::SetPlayMode(
                    PlayMode::Regular
                ))),
                ThemeEffect::Runtime(RuntimeRequest::Profile(
                    ProfileRequest::SetPreferredDifficulty(3)
                )),
            ]
        ));
        assert!(mode.update(0.5).is_none());
        assert!(matches!(
            mode.update(0.5),
            Some(ThemeEffect::Navigate(Screen::ProfileLoad))
        ));
    }

    #[test]
    fn standard_profile_load_waits_for_both_minimum_duration_and_readiness() {
        let mut load = StandardProfileLoad::new();
        assert!(load.update(PROFILE_LOAD_MIN_SHOW_SECONDS).is_none());
        load.sync_ready(Screen::SelectMusic);
        assert!(matches!(
            load.update(0.0),
            Some(ThemeEffect::Navigate(Screen::SelectMusic))
        ));

        let mut course = StandardProfileLoad::new();
        course.sync_ready(Screen::SelectCourse);
        assert!(course.update(0.5).is_none());
        assert!(matches!(
            course.update(PROFILE_LOAD_MIN_SHOW_SECONDS),
            Some(ThemeEffect::Navigate(Screen::SelectCourse))
        ));
    }

    #[test]
    fn standard_profile_picker_rejects_duplicate_local_and_confirms_with_cues() {
        let language = deadsync_assets::language::load_for_tests("en");
        let view = ProfilePickerView {
            profiles: vec![ProfilePickerEntryView {
                id: "p-alice".to_string(),
                display_name: "Alice".to_string(),
                speed_mod: "M500".to_string(),
                avatar_key: None,
                total_songs_played: 1,
                scroll_option: ScrollOption::Normal,
                mini_indicator: MiniIndicator::None,
                noteskin: NoteSkin::default(),
                judgment: JudgmentGraphic::default(),
            }],
            default_profiles: [
                ActiveProfile::Local {
                    id: "p-alice".to_string(),
                },
                ActiveProfile::Local {
                    id: "p-alice".to_string(),
                },
            ],
            ..ProfilePickerView::default()
        };
        let mut picker = StandardProfilePicker::new(
            view,
            ProfilePickerContext {
                color_index: 5,
                joined: Some([true, true]),
                fast_switch: false,
            },
            &language,
        );
        let mut effects = Vec::new();
        picker.handle_input(&press(VirtualAction::p1_start), &mut effects);
        assert!(effects.is_empty());

        picker.handle_input(&press(VirtualAction::p2_start), &mut effects);
        assert!(matches!(effects.as_slice(), [ThemeEffect::UiCue(UiCue::Invalid)]));
        let mut invalid = false;
        picker.with_view(1.0, &mut |screen| {
            invalid = screen.panels[1].invalid_choice;
            assert_eq!(
                screen.panels[0].songs_played.map(Arc::as_ref),
                Some("1 Song Played")
            );
        });
        assert!(invalid);

        effects.clear();
        picker.handle_input(&press(VirtualAction::p2_up), &mut effects);
        assert!(matches!(effects.as_slice(), [ThemeEffect::UiCue(UiCue::Expand)]));

        effects.clear();
        picker.handle_input(&press(VirtualAction::p2_start), &mut effects);
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::UiCue(UiCue::Confirm),
                ThemeEffect::Runtime(RuntimeRequest::Profile(ProfileRequest::Select {
                    p1: ActiveProfile::Local { .. },
                    p2: ActiveProfile::Guest,
                    p1_joined: true,
                    p2_joined: true,
                    fast_switch: false,
                }))
            ]
        ));
    }
}
