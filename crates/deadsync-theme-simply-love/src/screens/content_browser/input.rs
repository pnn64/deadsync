//! Every key the browser answers to.
//!
//! The shape is the ITGmania browser's, and it is worth stating because it is
//! not the obvious one:
//!
//! * UP and DOWN move within whatever you are in.
//! * LEFT and RIGHT **page** the list. They do not change tabs from inside a
//!   list, and they do not wrap -- paging off the end of nine thousand packs
//!   to land back at the top is never what anyone meant.
//! * BACK climbs one rung at a time -- rows to the strip above them, the strip
//!   to the tabs -- and only leaves from the tabs. Paging deep into a year and
//!   losing all of it to one press is a poor trade.
//! * START on a pack opens its detail page. Downloading only ever happens from
//!   there: selecting a pack in a list must never cost 400 MB.
//!
//! The buttons are the ones DeadSync is set up with. A keyboard key bound to
//! a button is that button here too, and only types inside a text box -- see
//! `handle_raw_key_event`. On a cabinet with only the three dedicated menu
//! buttons, LEFT and RIGHT step through whatever the cursor is in, START goes
//! in, and LEFT+RIGHT together is BACK -- see `press_three_key`.

use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
use deadsync_input::{InputEvent, Keymap, VirtualAction};
use deadsync_profile::PlayerSide;

use super::layout as lo;
use super::preview;
use super::rip;
use super::{chart_window, detail};
use crate::SimplyLoveEffect as ThemeEffect;
use crate::screens::Screen;
use crate::screens::content_browser::state::{
    FEATURED_COLUMNS, FEATURED_VISIBLE, NAV_INITIAL_HOLD_DELAY, NAV_REPEAT_INTERVAL, NavHold,
    PendingTurn, QUERY_MAX_CHARS, ReloadPrompt, State, TABS, Tab, Zone, at_list_end, clamp_cursor,
    clamp_doubles, doubles_column, doubles_cursor, doubles_showing, downloads_active,
    featured_goto, featured_page, featured_row_col, focused_pack, grid_landable, installed_at,
    installed_cell, installed_goto, installed_page, installed_showing, list_page, more_loading,
    rebuild_results, rip_showing, row_count, search_field_showing, three_key, total_pages,
    typing_search, visible_rows, years_showing,
};
use crate::screens::content_browser::sync_dialog::{self, SyncAction, SyncStep};
use crate::screens::input::{self as screen_input, ThreeKeyMenuAction};
use deadsync_chart::song::SyncPref;

/// What a keypress did, so the sound and the effect are chosen once rather
/// than at every call site.
// Not Copy: one variant carries the name of the pack to delete, and that name
// has to be the one the cursor was on when the question was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    None,
    /// Nothing there. The original plays its own sound for this rather than
    /// staying silent, so the edge of a list feels solid.
    Invalid,
    Moved,
    Opened,
    Closed,
    Download(u64),
    Refresh,
    /// Ask about deleting, which is not the same as deleting.
    Confirm,
    Delete(String),
    /// Ask the site for the next page of the list.
    LoadMore,
    SetSync {
        group_name: String,
        itg: bool,
    },
    /// Measure a library pack with Null-or-Die.
    Measure(String),
    Leave,
}

pub fn handle_input(state: &mut State, event: &InputEvent) -> ThemeEffect {
    // While the pack sync review is up it takes every event, releases too:
    // its three-key navigation reads chords out of them. The browser's own
    // chord only keeps count, so a button let go under the review is not
    // still held down once it closes.
    if sync_dialog::overlay_visible(state) {
        state.menu_lr_chord.track(event);
        let mut effects = Vec::new();
        let policy = sync_dialog::nav_policy(state);
        crate::screens::pack_sync::handle_input(
            &mut state.pack_sync_overlay,
            event,
            policy,
            &mut effects,
        );
        return ThemeEffect::batch(effects);
    }
    let three_key = three_key(state);
    if let Some((side, nav)) =
        screen_input::three_key_menu_action(&mut state.menu_lr_chord, event, three_key)
    {
        return effect_of(press_three_key(state, side, nav));
    }
    if !event.pressed {
        // LEFT and RIGHT are the three-key cabinet's UP and DOWN: letting one
        // go ends what it held, and the chance to undo it.
        if three_key && let Some(side) = screen_input::menu_lr_side(event.action) {
            state.three_key_undo[side_index(side)] = None;
            state.nav_hold = None;
            rip::let_go(state);
        }
        if let Some(delta) = nav_delta(event.action)
            && state.nav_hold.is_some_and(|hold| hold.delta == delta)
        {
            state.nav_hold = None;
        }
        if let Some(key) = rip_key(event.action) {
            rip::release(state, key);
        }
        return ThemeEffect::None;
    }
    // Any other button is the reader moving on from a LEFT or RIGHT.
    state.three_key_undo = [None; 2];
    effect_of(press(state, event.action))
}

/// What a keypress did, as the sound it makes and the effect it asks for.
fn effect_of(outcome: Outcome) -> ThemeEffect {
    match outcome {
        Outcome::None => ThemeEffect::None,
        Outcome::Invalid => crate::effects::sfx("assets/sounds/common_invalid.ogg"),
        Outcome::Moved | Outcome::Closed => crate::effects::sfx("assets/sounds/change.ogg"),
        Outcome::Opened => crate::effects::sfx("assets/sounds/start.ogg"),
        Outcome::Refresh => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            online(crate::SimplyLoveOnlineRequest::RefreshStepManiaOnlineCatalog),
        ),
        Outcome::Confirm => crate::effects::sfx("assets/sounds/start.ogg"),
        Outcome::LoadMore => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            online(crate::SimplyLoveOnlineRequest::LoadMoreStepManiaOnlinePacks),
        ),
        Outcome::SetSync { group_name, itg } => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::SetPackSync { group_name, itg },
            )),
        ),
        Outcome::Measure(group_name) => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::MeasurePackSync { group_name },
            )),
        ),
        Outcome::Delete(group_name) => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::DeletePack { group_name },
            )),
        ),
        Outcome::Download(pack_id) => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            online(crate::SimplyLoveOnlineRequest::DownloadStepManiaOnlinePack { pack_id }),
        ),
        Outcome::Leave => ThemeEffect::NavigateNoFade(Screen::Menu),
    }
}

fn online(request: crate::SimplyLoveOnlineRequest) -> ThemeEffect {
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(request))
}

fn press(state: &mut State, action: VirtualAction) -> Outcome {
    // Any other press is the reader going somewhere else; a page turn still
    // waiting on its fetch is theirs to cancel. A Right that asks again sets
    // it again below.
    state.pending_turn = None;
    // The reload question is the only thing on screen while it is up.
    if state.reload_prompt.is_some() {
        return press_reload(state, action);
    }
    // So is a rip's text prompt: START takes the answer, BACK leaves it.
    if state.rip.prompt.is_some() {
        return rip_key(action).map_or(Outcome::None, |key| {
            heard(rip::press_prompt(&mut state.rip, key))
        });
    }
    match state.zone {
        Zone::Detail => press_detail(state, action),
        Zone::Tabs => press_tabs(state, action),
        Zone::Featured => press_featured(state, action),
        Zone::Years => press_years(state, action),
        Zone::DoublesPick => press_doubles_pick(state, action),
        Zone::DoublesRows => press_doubles_rows(state, action),
        Zone::Installed => press_installed(state, action),
        Zone::List => press_list(state, action),
        Zone::Rip => press_rip(state, action),
    }
}

// --- three-key navigation -----------------------------------------------------

const fn side_index(side: PlayerSide) -> usize {
    match side {
        PlayerSide::P1 => 0,
        PlayerSide::P2 => 1,
    }
}

/// The three buttons, as the browser's own.
///
/// LEFT and RIGHT step through whatever the cursor is in -- the strip, a
/// list, a grid in reading order, a dialog's choices -- and at the end of a
/// strip carry on down into what is under it. START is START. LEFT+RIGHT is
/// BACK, a rung at a time as ever; the first of the two had already stepped
/// by the time the second made it a chord, so that step is put back first.
fn press_three_key(state: &mut State, side: PlayerSide, nav: ThreeKeyMenuAction) -> Outcome {
    let side_ix = side_index(side);
    let (start, back) = match side {
        PlayerSide::P1 => (VirtualAction::p1_start, VirtualAction::p1_back),
        PlayerSide::P2 => (VirtualAction::p2_start, VirtualAction::p2_back),
    };
    match nav {
        ThreeKeyMenuAction::Prev | ThreeKeyMenuAction::Next => {
            let before = NavMark::take(state);
            let outcome = three_key_step(state, nav == ThreeKeyMenuAction::Next);
            state.three_key_undo[side_ix] = (NavMark::take(state) != before).then_some(before);
            outcome
        }
        ThreeKeyMenuAction::Confirm => {
            state.three_key_undo = [None; 2];
            // A meter has thirty values and no keyboard to type one with, so
            // START on it takes LEFT and RIGHT over for the value instead.
            if state.zone == Zone::Rip
                && state.reload_prompt.is_none()
                && let Some(said) = rip::adjust(&mut state.rip)
            {
                return heard(said);
            }
            press(state, start)
        }
        ThreeKeyMenuAction::Cancel => {
            if let Some(mark) = state.three_key_undo[side_ix].take() {
                mark.restore(state);
            }
            state.nav_hold = None;
            rip::let_go(state);
            press(state, back)
        }
    }
}

/// One step of LEFT or RIGHT on a three-key cabinet, in whatever has the
/// cursor. The same press as the pad's UP/DOWN or LEFT/RIGHT wherever one of
/// those already walks the thing in order.
fn three_key_step(state: &mut State, forward: bool) -> Outcome {
    let (vertical, horizontal) = if forward {
        (VirtualAction::p1_menu_down, VirtualAction::p1_menu_right)
    } else {
        (VirtualAction::p1_menu_up, VirtualAction::p1_menu_left)
    };
    if state.reload_prompt.is_some() {
        return press(state, horizontal);
    }
    if state.rip.prompt.is_some() {
        return Outcome::None;
    }
    match state.zone {
        Zone::Detail if state.song_menu.is_some() => press(state, horizontal),
        Zone::Detail | Zone::List => press(state, vertical),
        Zone::Tabs => press(state, horizontal),
        Zone::Featured => featured_step(state, forward),
        // A strip carries on down off its end, and up off its start, so the
        // rows under it are not out of reach.
        Zone::Years | Zone::DoublesPick => match press(state, horizontal) {
            Outcome::Invalid => press(state, vertical),
            outcome => outcome,
        },
        // The foot of the left column carries on into the right one.
        Zone::DoublesRows => match press(state, vertical) {
            Outcome::Invalid if forward => press(state, horizontal),
            outcome => outcome,
        },
        Zone::Installed if state.sync_dialog.is_some() => sync_dialog_step(state, forward),
        Zone::Installed if state.removing.is_some() => Outcome::None,
        Zone::Installed => installed_step(state, forward),
        Zone::Rip => heard(rip::three_key_step(state, forward)),
    }
}

/// The featured grid in reading order: along the top row, then the one under
/// it, then the next page. Before the first card is the strip; after the last
/// is the list, as UP and DOWN leave it.
fn featured_step(state: &mut State, forward: bool) -> Outcome {
    let here = state.featured_index;
    let next = if forward {
        here + 1
    } else if here == 0 {
        state.zone = Zone::Tabs;
        return Outcome::Moved;
    } else {
        here - 1
    };
    if next >= state.featured.len() {
        state.zone = Zone::List;
        return Outcome::Moved;
    }
    let page = next / FEATURED_VISIBLE;
    let slot = next % FEATURED_VISIBLE;
    if featured_goto(
        state,
        page as isize,
        (slot / FEATURED_COLUMNS) as isize,
        (slot % FEATURED_COLUMNS) as isize,
    ) {
        Outcome::Moved
    } else {
        Outcome::Invalid
    }
}

/// The library in reading order: down a column, then the next, then the next
/// page. Before the first pack is the strip.
fn installed_step(state: &mut State, forward: bool) -> Outcome {
    if forward {
        if state.installed_cursor + 1 >= state.installed.len() {
            return Outcome::Invalid;
        }
        state.installed_cursor += 1;
    } else if state.installed_cursor == 0 {
        state.zone = Zone::Tabs;
    } else {
        state.installed_cursor -= 1;
    }
    Outcome::Moved
}

/// The sync dialog's choices as one ring, with the Pack.ini row's two values
/// as a stop each: there is no LEFT/RIGHT left over to pick one with.
fn sync_dialog_step(state: &mut State, forward: bool) -> Outcome {
    let offered = sync_dialog::actions(state);
    let Some(dialog) = state.sync_dialog.as_mut() else {
        return Outcome::None;
    };
    if dialog.step != SyncStep::Choose {
        return Outcome::None;
    }
    let width = |action: SyncAction| if action == SyncAction::PackIni { 2 } else { 1 };
    let stops: usize = offered.iter().map(|action| width(*action)).sum();
    if stops == 0 {
        return Outcome::Invalid;
    }
    let mut here = 0;
    for &action in offered {
        if action == dialog.action {
            if action == SyncAction::PackIni && dialog.record == SyncPref::Null {
                here += 1;
            }
            break;
        }
        here += width(action);
    }
    let delta = if forward { 1 } else { -1 };
    let want = (here as isize + delta).rem_euclid(stops as isize) as usize;
    let mut first = 0;
    for &action in offered {
        if want < first + width(action) {
            dialog.action = action;
            if action == SyncAction::PackIni {
                dialog.record = if want == first {
                    SyncPref::Itg
                } else {
                    SyncPref::Null
                };
            }
            break;
        }
        first += width(action);
    }
    Outcome::Moved
}

/// Where the cursor is, everything about it a LEFT or RIGHT can change, so
/// the chord can put back the step its first button took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NavMark {
    tab_index: usize,
    year_slot: usize,
    zone: Zone,
    cursor: usize,
    featured_index: usize,
    featured_window: usize,
    doubles_column: usize,
    doubles_window: [usize; 2],
    doubles_row: usize,
    installed_cursor: usize,
    song_pick: usize,
    song_window: usize,
    detail_on_button: bool,
    song_menu_choice: Option<usize>,
    chart: Option<usize>,
    reload_choice: Option<usize>,
    sync_choice: Option<(SyncAction, SyncPref)>,
    rip: rip::RipMark,
}

impl NavMark {
    fn take(state: &State) -> Self {
        Self {
            tab_index: state.tab_index,
            year_slot: state.year_slot,
            zone: state.zone,
            cursor: state.cursor,
            featured_index: state.featured_index,
            featured_window: state.featured_window,
            doubles_column: state.doubles_column,
            doubles_window: state.doubles_window,
            doubles_row: state.doubles_row,
            installed_cursor: state.installed_cursor,
            song_pick: state.song_pick,
            song_window: state.song_window,
            detail_on_button: state.detail_on_button,
            song_menu_choice: state.song_menu.map(|menu| menu.choice),
            chart: state.preview.as_ref().and_then(|preview| preview.chart),
            reload_choice: state.reload_prompt.as_ref().map(|prompt| prompt.choice),
            sync_choice: state
                .sync_dialog
                .as_ref()
                .map(|dialog| (dialog.action, dialog.record)),
            rip: rip::RipMark::take(&state.rip),
        }
    }

    /// Back to where the mark was taken. A tab or a year is a different list,
    /// so changing back rebuilds it before the cursor goes back onto it.
    fn restore(self, state: &mut State) {
        if state.tab_index != self.tab_index || state.year_slot != self.year_slot {
            state.tab_index = self.tab_index;
            state.year_slot = self.year_slot;
            rebuild_results(state, None);
        }
        state.zone = self.zone;
        state.cursor = self.cursor;
        clamp_cursor(state);
        if self.featured_index < state.featured.len() {
            state.featured_index = self.featured_index;
            state.featured_window = self.featured_window;
        }
        state.doubles_column = self.doubles_column;
        state.doubles_window = self.doubles_window;
        state.doubles_row = self.doubles_row;
        clamp_doubles(state);
        state.installed_cursor = self
            .installed_cursor
            .min(state.installed.len().saturating_sub(1));
        state.song_pick = self.song_pick;
        state.song_window = self.song_window;
        state.detail_on_button = self.detail_on_button;
        if let (Some(menu), Some(choice)) = (state.song_menu.as_mut(), self.song_menu_choice) {
            menu.choice = choice;
        }
        if let (Some(now), Some(then)) = (
            state.preview.as_ref().and_then(|preview| preview.chart),
            self.chart,
        ) && now != then
        {
            preview::step_chart(state, then as isize - now as isize);
        }
        if let (Some(prompt), Some(choice)) = (state.reload_prompt.as_mut(), self.reload_choice) {
            prompt.choice = choice;
        }
        if let (Some(dialog), Some((action, record))) =
            (state.sync_dialog.as_mut(), self.sync_choice)
        {
            dialog.action = action;
            dialog.record = record;
        }
        self.rip.restore(&mut state.rip);
    }
}

// --- rip packs ----------------------------------------------------------------

/// The Rip Packs options, the picker over them, and the button. A direction
/// held down repeats from `update`, as the pack list's does.
fn press_rip(state: &mut State, action: VirtualAction) -> Outcome {
    let Some(key) = rip_key(action) else {
        return Outcome::None;
    };
    rip::hold(state, key);
    heard(rip::press(state, key, true))
}

/// A pad or keyboard action as one of the keys the rip tab answers to.
const fn rip_key(action: VirtualAction) -> Option<rip::Key> {
    if let Some(delta) = nav_delta(action) {
        return Some(if delta < 0 {
            rip::Key::Up
        } else {
            rip::Key::Down
        });
    }
    if let Some(delta) = tab_delta(action) {
        return Some(if delta < 0 {
            rip::Key::Left
        } else {
            rip::Key::Right
        });
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => Some(rip::Key::Start),
        VirtualAction::p1_select | VirtualAction::p2_select => Some(rip::Key::Select),
        VirtualAction::p1_back | VirtualAction::p2_back => Some(rip::Key::Back),
        _ => None,
    }
}

/// What the rip heard, as the browser's sounds: going back is the change,
/// since DeadSync has no cancel of its own.
const fn heard(heard: rip::Heard) -> Outcome {
    match heard {
        rip::Heard::Nothing => Outcome::None,
        rip::Heard::Change => Outcome::Moved,
        rip::Heard::Start => Outcome::Opened,
        rip::Heard::Invalid => Outcome::Invalid,
    }
}


mod detail_input;
mod keyboard;
mod zones;

pub(super) use self::detail_input::*;
pub(super) use self::keyboard::*;
use self::zones::*;
pub use self::keyboard::{handle_raw_key_event, handle_text};

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "input/menu_buffers_perf.rs"]
mod menu_buffers_perf;
