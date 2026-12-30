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

// --- the search box -----------------------------------------------------------

/// Put the reader on the search tab, with the box live.
fn focus_search(state: &mut State) {
    if let Some(index) = TABS.iter().position(|tab| *tab == Tab::Search) {
        state.tab_index = index;
    }
    state.zone = Zone::List;
    state.caret_elapsed = 0.0;
    state.nav_hold = None;
}

/// Change the query and re-derive the list.
///
/// The list answers from the catalogue's own names immediately; the two
/// network passes wait for the typing to stop -- see `SEARCH_DEBOUNCE`.
fn edit_query(state: &mut State, edit: impl FnOnce(&mut String)) -> bool {
    // All callers only append, pop, or clear; an edit changes the byte length.
    let before = state.query.len();
    edit(&mut state.query);
    if state.query.len() == before {
        return false;
    }
    state.query_idle = 0.0;
    state.caret_elapsed = 0.0;
    state.search_why.clear();
    rebuild_results(state, None);
    true
}

// --- the tab strip ------------------------------------------------------------

fn press_tabs(state: &mut State, action: VirtualAction) -> Outcome {
    if let Some(delta) = nav_delta(action) {
        if delta > 0 {
            return enter_body(state);
        }
        return Outcome::None;
    }
    if let Some(delta) = tab_delta(action) {
        return move_tab(state, delta);
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => enter_body(state),
        VirtualAction::p1_back | VirtualAction::p2_back => leave(state),
        // The rip tab is not the catalogue, so there is nothing to reload.
        VirtualAction::p1_select | VirtualAction::p2_select if rip_showing(state) => Outcome::None,
        VirtualAction::p1_select | VirtualAction::p2_select => Outcome::Refresh,
        _ => Outcome::None,
    }
}

/// Coming down off the tabs, into whichever thing this tab actually shows.
fn enter_body(state: &mut State) -> Outcome {
    // The rip options keep their cursor row, as the original's do.
    state.zone = if rip_showing(state) {
        Zone::Rip
    } else if years_showing(state) {
        Zone::Years
    } else if doubles_showing(state) {
        // The doubles tab opens on its column picker, on a column that has
        // something to look at.
        if state.doubles_left.is_empty() && !state.doubles_right.is_empty() {
            state.doubles_column = 1;
            clamp_doubles(state);
        }
        Zone::DoublesPick
    } else if installed_showing(state) {
        Zone::Installed
    } else if grid_landable(state) {
        Zone::Featured
    } else {
        Zone::List
    };
    Outcome::Moved
}

// --- the library grid ---------------------------------------------------------

/// Two columns of eleven, paged.
///
/// Every move is to an absolute (page, column, row), and a move that lands on
/// nothing is refused rather than clamped -- which is what makes the edges of
/// the grid feel solid instead of mushy.
fn press_installed(state: &mut State, action: VirtualAction) -> Outcome {
    // Same rule as the delete confirm: while a dialog is up it is the only
    // thing on screen, so it is the only thing the keys answer.
    if state.sync_dialog.is_some() {
        return press_sync_dialog(state, action);
    }

    // While a delete is being asked about, the grid answers that question and
    // nothing else -- a cursor that can still move is a cursor that can delete
    // a pack the reader was no longer looking at.
    if state.removing.is_some() {
        return match action {
            VirtualAction::p1_start | VirtualAction::p2_start => match state.removing.take() {
                Some(name) => Outcome::Delete(name),
                None => Outcome::None,
            },
            VirtualAction::p1_back | VirtualAction::p2_back => {
                state.removing = None;
                Outcome::Closed
            }
            _ => Outcome::None,
        };
    }

    let page = installed_page(state) as isize;
    let (column, row) = installed_cell(state);
    let (column, row) = (column as isize, row as isize);

    if let Some(delta) = nav_delta(action) {
        if delta < 0 {
            // up the column, carrying back a page at its top
            if installed_goto(state, page, column, row - 1)
                || installed_goto(state, page - 1, column, lo::INST_PER_COL as isize - 1)
            {
                return Outcome::Moved;
            }
            state.zone = Zone::Tabs;
            return Outcome::Moved;
        }
        // down the column, carrying to the next page at its bottom
        return if installed_goto(state, page, column, row + 1)
            || installed_goto(state, page + 1, column, 0)
        {
            Outcome::Moved
        } else {
            Outcome::Invalid
        };
    }

    if let Some(delta) = tab_delta(action) {
        let moved = if delta < 0 {
            installed_goto(state, page, column - 1, row)
                || installed_goto(state, page - 1, lo::INST_COLS as isize - 1, row)
        } else {
            installed_goto(state, page, column + 1, row) || installed_goto(state, page + 1, 0, row)
        };
        return if moved {
            Outcome::Moved
        } else {
            Outcome::Invalid
        };
    }

    match action {
        // START is the pack's sync -- the library is where you go to fix a
        // pack you already have. The pack's catalogue page is reachable from
        // any of the other tabs.
        VirtualAction::p1_start | VirtualAction::p2_start => match installed_at(state).cloned() {
            Some(entry) => {
                sync_dialog::open(state, &entry);
                Outcome::Confirm
            }
            None => Outcome::Invalid,
        },
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.zone = Zone::Tabs;
            Outcome::Closed
        }
        // SELECT removes, START opens. They are this way round because
        // removing is the rarer act and the one that cannot be undone, so it
        // is the one that stays off the button every other list uses to open
        // something with.
        VirtualAction::p1_select | VirtualAction::p2_select => {
            match installed_at(state).map(|entry| entry.name.clone()) {
                Some(name) => {
                    state.removing = Some(name);
                    state.remove_result = None;
                    Outcome::Confirm
                }
                None => Outcome::Invalid,
            }
        }
        _ => Outcome::None,
    }
}

/// The sync dialog. UP/DOWN choose what to do, LEFT/RIGHT the value the
/// Pack.ini row records, START goes -- a shift asks once more first -- and
/// BACK closes it, or steps back out of the confirm. Nothing answers while a
/// shift is under way.
fn press_sync_dialog(state: &mut State, action: VirtualAction) -> Outcome {
    let offered = sync_dialog::actions(state);
    let Some(dialog) = state.sync_dialog.as_mut() else {
        return Outcome::None;
    };
    let start = matches!(action, VirtualAction::p1_start | VirtualAction::p2_start);
    let back = matches!(action, VirtualAction::p1_back | VirtualAction::p2_back);
    match dialog.step {
        SyncStep::Working { .. } => Outcome::None,
        SyncStep::ConfirmShift => {
            if start {
                dialog.step = SyncStep::Working {
                    frames: 0,
                    sent: false,
                };
                Outcome::Opened
            } else if back {
                dialog.step = SyncStep::Choose;
                Outcome::Closed
            } else {
                Outcome::None
            }
        }
        SyncStep::Choose => {
            if let Some(delta) = nav_delta(action) {
                let here = offered
                    .iter()
                    .position(|offer| *offer == dialog.action)
                    .unwrap_or_default() as isize;
                return match usize::try_from(here + delta)
                    .ok()
                    .and_then(|index| offered.get(index))
                {
                    Some(&offer) => {
                        dialog.action = offer;
                        Outcome::Moved
                    }
                    None => Outcome::Invalid,
                };
            }
            if tab_delta(action).is_some() {
                if dialog.action != SyncAction::PackIni {
                    return Outcome::Invalid;
                }
                dialog.record = if dialog.record == SyncPref::Itg {
                    SyncPref::Null
                } else {
                    SyncPref::Itg
                };
                return Outcome::Moved;
            }
            if back {
                state.sync_dialog = None;
                return Outcome::Closed;
            }
            if !start {
                return Outcome::None;
            }
            if !dialog.usable() {
                return Outcome::Invalid;
            }
            match dialog.action {
                SyncAction::Measure => {
                    let group_name = dialog.group.clone();
                    state.sync_dialog = None;
                    Outcome::Measure(group_name)
                }
                SyncAction::Shift => {
                    dialog.step = SyncStep::ConfirmShift;
                    Outcome::Confirm
                }
                SyncAction::PackIni => {
                    let group_name = dialog.group.clone();
                    let itg = dialog.record == SyncPref::Itg;
                    state.sync_dialog = None;
                    Outcome::SetSync { group_name, itg }
                }
            }
        }
    }
}

/// Out of the browser -- or first, when this session installed packs, the
/// question of whether to reload songs so they show up.
fn leave(state: &mut State) -> Outcome {
    // Not while a download is still landing: a reload now would race its
    // unzip and miss the pack. It carries on in the background, and the next
    // way out asks again.
    if !state.installed_dirs.is_empty()
        && !downloads_active(state)
        && !preview::song_installs_active(state)
        && !rip::keeping(&state.rip)
    {
        state.reload_prompt = Some(ReloadPrompt::default());
        return Outcome::Closed;
    }
    Outcome::Leave
}

/// The reload dialog: LEFT/RIGHT choose, START goes, BACK leaves without.
fn press_reload(state: &mut State, action: VirtualAction) -> Outcome {
    let Some(prompt) = state.reload_prompt.as_mut() else {
        return Outcome::None;
    };
    if prompt.reloading {
        return Outcome::None;
    }
    if let Some(delta) = tab_delta(action) {
        let want = usize::from(delta > 0);
        if want == prompt.choice {
            return Outcome::Invalid;
        }
        prompt.choice = want;
        return Outcome::Moved;
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            if prompt.choice == 0 {
                prompt.reloading = true;
                state.pending_reload_dirs = state.installed_dirs.clone();
                Outcome::Confirm
            } else {
                // "Not yet" is the same as backing out.
                state.reload_prompt = None;
                Outcome::Leave
            }
        }
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.reload_prompt = None;
            Outcome::Leave
        }
        _ => Outcome::None,
    }
}

fn move_tab(state: &mut State, delta: isize) -> Outcome {
    let len = TABS.len() as isize;
    let next = (state.tab_index as isize + delta).rem_euclid(len) as usize;
    if next == state.tab_index {
        return Outcome::None;
    }
    state.tab_index = next;
    // A query belongs to the tab it was typed on. Leaving SEARCH with one
    // still running made every other tab show the same results, so the tabs
    // looked like they had stopped working.
    if TABS[next] != Tab::Search && !state.query.is_empty() {
        state.query.clear();
        state.query_idle = f32::MAX;
        state.search_why.clear();
    }
    // Arriving on the rip tab closes its picker, as the original's Enter
    // does; the author list is asked for by the shell while the tab shows.
    if TABS[next] == Tab::Rip {
        state.rip.picking = None;
    }
    // A tab change is a different question, so it starts at the top rather
    // than trying to keep a selection that may not be in the answer.
    rebuild_results(state, None);
    Outcome::Moved
}

// --- the featured grid --------------------------------------------------------

fn press_featured(state: &mut State, action: VirtualAction) -> Outcome {
    let page = featured_page(state) as isize;
    let (row, column) = featured_row_col(state);
    let (row, column) = (row as isize, column as isize);

    // UP and DOWN are the only way between the grid's two rows, and running
    // off the top or the bottom of it leaves the grid entirely.
    if let Some(delta) = nav_delta(action) {
        if featured_goto(state, page, row + delta, column) {
            return Outcome::Moved;
        }
        state.zone = if delta < 0 { Zone::Tabs } else { Zone::List };
        return Outcome::Moved;
    }

    // LEFT and RIGHT walk the row and carry a whole page at its edge -- they
    // never wrap into the row below, which is the thing that made the grid
    // feel like a list folded in half.
    if let Some(delta) = tab_delta(action) {
        let moved = if delta < 0 {
            if column > 0 {
                featured_goto(state, page, row, column - 1)
            } else {
                featured_goto(state, page - 1, row, FEATURED_COLUMNS as isize - 1)
            }
        } else if column < FEATURED_COLUMNS as isize - 1 {
            featured_goto(state, page, row, column + 1)
        } else {
            featured_goto(state, page + 1, row, 0)
        };
        return if moved {
            Outcome::Moved
        } else {
            Outcome::Invalid
        };
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            if state.featured.get(state.featured_index).is_some() {
                state.featured_from = true;
                state.detail_on_button = false;
                state.zone = Zone::Detail;
                Outcome::Opened
            } else {
                Outcome::Invalid
            }
        }
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.zone = Zone::Tabs;
            Outcome::Closed
        }
        VirtualAction::p1_select | VirtualAction::p2_select => Outcome::Refresh,
        _ => Outcome::None,
    }
}

// --- the year strip -----------------------------------------------------------

fn press_years(state: &mut State, action: VirtualAction) -> Outcome {
    if let Some(delta) = nav_delta(action) {
        if delta > 0 {
            state.zone = Zone::List;
            return Outcome::Moved;
        }
        state.zone = Zone::Tabs;
        return Outcome::Moved;
    }
    if let Some(delta) = tab_delta(action) {
        // The year is picked immediately on the move -- there is no separate
        // confirm -- and the strip does not wrap.
        let next = state.year_slot as isize + delta;
        if next < 0 || next >= lo::year_slots() as isize {
            return Outcome::Invalid;
        }
        state.year_slot = next as usize;
        rebuild_results(state, None);
        return Outcome::Moved;
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            state.zone = Zone::List;
            Outcome::Moved
        }
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.zone = Zone::Tabs;
            Outcome::Closed
        }
        VirtualAction::p1_select | VirtualAction::p2_select => Outcome::Refresh,
        _ => Outcome::None,
    }
}

// --- the doubles view ---------------------------------------------------------

fn press_doubles_pick(state: &mut State, action: VirtualAction) -> Outcome {
    if let Some(delta) = nav_delta(action) {
        if delta > 0 {
            return dive_into_column(state);
        }
        state.zone = Zone::Tabs;
        return Outcome::Moved;
    }
    if let Some(delta) = tab_delta(action) {
        let want = if delta > 0 { 1 } else { 0 };
        if want == state.doubles_column {
            return Outcome::Invalid;
        }
        state.doubles_column = want;
        clamp_doubles(state);
        return Outcome::Moved;
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => dive_into_column(state),
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.zone = Zone::Tabs;
            Outcome::Closed
        }
        VirtualAction::p1_select | VirtualAction::p2_select => Outcome::Refresh,
        _ => Outcome::None,
    }
}

/// An empty column can be looked at, not entered.
fn dive_into_column(state: &mut State) -> Outcome {
    if doubles_column(state, state.doubles_column).is_empty() {
        return Outcome::Invalid;
    }
    state.zone = Zone::DoublesRows;
    Outcome::Moved
}

fn press_doubles_rows(state: &mut State, action: VirtualAction) -> Outcome {
    let here = doubles_cursor(state);
    if let Some(delta) = nav_delta(action) {
        if delta < 0 && here == 0 {
            // The top of a column climbs back to the column picker.
            state.zone = Zone::DoublesPick;
            return Outcome::Moved;
        }
        let next = here as isize + delta;
        return if go_to_doubles(state, state.doubles_column, next) {
            Outcome::Moved
        } else {
            Outcome::Invalid
        };
    }
    if let Some(delta) = tab_delta(action) {
        // Left and Right page the column you are in. Only at the end of one do
        // they hand over to the other, so the columns are sticky and a press
        // meant for paging cannot throw the cursor across the screen.
        let mine = doubles_column(state, state.doubles_column).len();
        let forwards = delta > 0;
        let at_end = if forwards {
            here + 1 >= mine
        } else {
            here == 0
        };
        if !at_end {
            let step = lo::DBL_ROWS as isize * delta;
            let want = (here as isize + step).clamp(0, mine as isize - 1);
            if go_to_doubles(state, state.doubles_column, want) {
                return Outcome::Moved;
            }
        }
        let other = usize::from(forwards);
        let other_len = doubles_column(state, other).len();
        if other != state.doubles_column && other_len > 0 {
            let landing = if forwards { 0 } else { other_len - 1 };
            if go_to_doubles(state, other, landing as isize) {
                return Outcome::Moved;
            }
        }
        return Outcome::Invalid;
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            if focused_pack(state).is_some() {
                state.featured_from = false;
                state.detail_on_button = false;
                state.zone = Zone::Detail;
                Outcome::Opened
            } else {
                Outcome::Invalid
            }
        }
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.zone = Zone::DoublesPick;
            Outcome::Closed
        }
        VirtualAction::p1_select | VirtualAction::p2_select => Outcome::Refresh,
        _ => Outcome::None,
    }
}

/// Put the cursor on an absolute row of a column, scrolling that column when
/// the row is off screen. False when there is no such row, which is what makes
/// the ends of a column feel solid.
fn go_to_doubles(state: &mut State, column: usize, index: isize) -> bool {
    let column = column.min(1);
    let len = doubles_column(state, column).len() as isize;
    if index < 0 || index >= len {
        return false;
    }
    let index = index as usize;
    let window = &mut state.doubles_window[column];
    if index < *window {
        *window = index;
    } else if index >= *window + lo::DBL_ROWS {
        *window = index + 1 - lo::DBL_ROWS;
    }
    state.doubles_row = index - *window;
    state.doubles_column = column;
    true
}

// --- the pack list ------------------------------------------------------------

fn press_list(state: &mut State, action: VirtualAction) -> Outcome {
    if let Some(delta) = nav_delta(action) {
        // Up off the top row reaches whatever strip is above the list, rather
        // than wrapping to the bottom of nine thousand packs.
        if delta < 0 && state.cursor == 0 {
            state.zone = if years_showing(state) {
                Zone::Years
            } else if grid_landable(state) {
                Zone::Featured
            } else {
                Zone::Tabs
            };
            state.nav_hold = None;
            return Outcome::Moved;
        }
        // Down off the last pack of a list with more to find asks for the next
        // helping. The cursor stays on that pack, so it is still there when the
        // new rows land under it, and the next Down steps onto them.
        if delta > 0 && at_list_end(state) {
            state.nav_hold = None;
            return if more_loading(state) {
                Outcome::None
            } else {
                Outcome::LoadMore
            };
        }
        state.nav_hold = Some(NavHold {
            delta,
            held_for: std::time::Duration::ZERO,
            since_scroll: std::time::Duration::ZERO,
        });
        return move_cursor(state, delta);
    }
    if let Some(delta) = tab_delta(action) {
        return page(state, delta);
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            if focused_pack(state).is_some() {
                state.featured_from = false;
                state.detail_on_button = false;
                state.zone = Zone::Detail;
                Outcome::Opened
            } else {
                Outcome::Invalid
            }
        }
        // Back climbs a rung rather than leaving outright, so a reader paged
        // deep into a list does not lose it to one press.
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.zone = if years_showing(state) {
                Zone::Years
            } else {
                Zone::Tabs
            };
            Outcome::Closed
        }
        VirtualAction::p1_select | VirtualAction::p2_select => Outcome::Refresh,
        _ => Outcome::None,
    }
}

fn move_cursor(state: &mut State, delta: isize) -> Outcome {
    let len = row_count(state) as isize;
    if len == 0 {
        return Outcome::None;
    }
    // A held Down stops at the last pack of a list with more to find, rather
    // than wrapping past the point where more would be asked for.
    if delta > 0 && at_list_end(state) {
        return Outcome::None;
    }
    let next = (state.cursor as isize + delta).rem_euclid(len) as usize;
    if next == state.cursor {
        return Outcome::None;
    }
    state.cursor = next;
    clamp_cursor(state);
    Outcome::Moved
}

/// A page at a time, clamped rather than wrapping.
fn page(state: &mut State, direction: isize) -> Outcome {
    let here = list_page(state) as isize;
    let want = here + direction;
    // Past the last page of a list with more to find is the next helping, as
    // the original's page-right is -- even on a list that has found nothing
    // yet, which is exactly when the reader needs to be able to ask.
    if direction > 0 && want >= total_pages(state) as isize && state.can_load_more {
        // and turns to the new page once it has a pack on it
        state.pending_turn = Some(PendingTurn {
            tab_index: state.tab_index,
            page: want as usize,
            saw_loading: false,
        });
        return if more_loading(state) {
            Outcome::None
        } else {
            Outcome::LoadMore
        };
    }
    if row_count(state) == 0 {
        return Outcome::Invalid;
    }
    if want < 0 || want >= total_pages(state) as isize {
        return Outcome::Invalid;
    }
    // A page turn lands on the top of the new page, as the original does.
    state.cursor = (want as usize * visible_rows()).min(row_count(state) - 1);
    Outcome::Moved
}

// --- the detail page ----------------------------------------------------------

fn press_detail(state: &mut State, action: VirtualAction) -> Outcome {
    // "Listen or Download?" answers the keys while it is up.
    if state.song_menu.is_some() {
        return press_song_menu(state, action);
    }
    if let Some(delta) = nav_delta(action) {
        // While a chart is showing, UP/DOWN step its difficulty, as the
        // original's do -- not the song list under it, nor the button.
        if preview::chart_showing(state) {
            return if preview::step_chart(state, delta) {
                Outcome::Moved
            } else {
                Outcome::Invalid
            };
        }
        // The download button sits above the song list, so UP off the first
        // song reaches it and DOWN comes back: one press from the top of the
        // page for a reader who came to install the pack, as the original's.
        if state.detail_on_button {
            if delta < 0 {
                return Outcome::Invalid;
            }
            state.detail_on_button = false;
            return Outcome::Moved;
        }
        if delta < 0 && state.song_pick == 0 {
            state.detail_on_button = true;
            return Outcome::Moved;
        }
        return move_song(state, delta);
    }
    if let Some(delta) = tab_delta(action) {
        if state.detail_on_button {
            return Outcome::Invalid;
        }
        return move_song(state, delta * lo::SONG_ROWS as isize);
    }
    match action {
        VirtualAction::p1_back | VirtualAction::p2_back => {
            // A preview goes quietly with the page it was playing on, and so
            // does what the last one came to -- the original's Snd.Stop(true)
            // clears its message -- rather than turning up on the next pack.
            if preview::busy(state) {
                preview::stop(state);
            }
            state.preview_message = None;
            state.detail_on_button = false;
            // Back to wherever it was opened from.
            state.zone = if state.featured_from {
                Zone::Featured
            } else if doubles_showing(state) {
                Zone::DoublesRows
            } else if installed_showing(state) {
                Zone::Installed
            } else {
                Zone::List
            };
            state.featured_from = false;
            Outcome::Closed
        }
        // START on a song asks what to do with it, and on the button is the
        // pack's download; while a preview is busy it only stops it. With no
        // song list to point at, it is the pack's download, as it always was.
        VirtualAction::p1_start | VirtualAction::p2_start => {
            if preview::busy(state) {
                preview::stop(state);
                return Outcome::Closed;
            }
            if state.detail_on_button {
                // The button says one thing, so it does that one thing -- and
                // nothing while it says the pack is here or on its way.
                return match focused_pack(state) {
                    Some(pack) if super::detail::download_label(state, pack).1 => {
                        Outcome::Download(pack.id)
                    }
                    _ => Outcome::Invalid,
                };
            }
            if picked_song(state).is_some() {
                let chart = known_charts(state).and_then(|charts| preview::default_chart(&charts));
                state.song_menu = Some(preview::SongMenu { choice: 0, chart });
                return Outcome::Opened;
            }
            pack_download(state)
        }
        // SELECT previews the song under the cursor, or stops the one
        // playing. A page that never loaded is asked for again instead.
        VirtualAction::p1_select | VirtualAction::p2_select => {
            if preview::busy(state) {
                preview::stop(state);
                return Outcome::Closed;
            }
            if state.page.page.is_none() {
                return Outcome::Refresh;
            }
            if state.detail_on_button {
                return Outcome::Invalid;
            }
            if start_preview(state, None) {
                Outcome::Opened
            } else {
                Outcome::Invalid
            }
        }
        _ => Outcome::None,
    }
}

/// The song the cursor is on, on the open pack's page.
fn picked_song(state: &State) -> Option<&deadsync_online::pack_page::SongRow> {
    state
        .page
        .page
        .as_ref()
        .and_then(|page| page.songs.get(state.song_pick))
}

/// The picked song's title, and the artist a request for it carries.
fn picked_names(state: &State) -> Option<(&str, &str)> {
    let page = state.page.page.as_ref()?;
    let song = page.songs.get(state.song_pick)?;
    Some((
        song.title.as_str(),
        preview::request_artist(&page.songs, song),
    ))
}

/// The charts an earlier preview of the picked song turned up.
fn known_charts(
    state: &State,
) -> Option<std::sync::Arc<[deadsync_online::smo_songs::PreviewChart]>> {
    let pack_id = focused_pack(state)?.id;
    let (title, artist) = picked_names(state)?;
    deadsync_online::smo_songs::runtime_known_charts(pack_id, title, artist)
}

/// The pack's download, as its button would start it -- and nothing while the
/// button says the pack is here or on its way.
fn pack_download(state: &State) -> Outcome {
    match focused_pack(state) {
        Some(pack) if super::detail::download_label(state, pack).1 => Outcome::Download(pack.id),
        _ => Outcome::Invalid,
    }
}

/// Preview the picked song, on a difficulty chosen ahead of time if any.
fn start_preview(state: &mut State, want: Option<preview::Want>) -> bool {
    let Some(pack_id) = focused_pack(state).map(|pack| pack.id) else {
        return false;
    };
    let Some((title, artist)) = picked_names(state)
        .filter(|(title, _)| !title.is_empty())
        .map(|(title, artist)| (title.to_owned(), artist.to_owned()))
    else {
        return false;
    };
    let row = state.song_pick;
    preview::start(state, pack_id, title, artist, row, want);
    true
}

/// "Listen or Download?": LEFT/RIGHT choose, UP/DOWN pick the preview's
/// difficulty once it is known, START goes, BACK closes.
fn press_song_menu(state: &mut State, action: VirtualAction) -> Outcome {
    let known = known_charts(state);
    let Some(menu) = state.song_menu.as_mut() else {
        return Outcome::None;
    };
    if let Some(delta) = tab_delta(action) {
        menu.choice = (menu.choice as isize + delta).rem_euclid(3) as usize;
        return Outcome::Moved;
    }
    if let Some(delta) = nav_delta(action) {
        // Wrapping, and only on the preview choice: the original's popup.
        let Some(charts) = known.filter(|charts| menu.choice == 0 && charts.len() > 1) else {
            return Outcome::Invalid;
        };
        let here = menu.chart.unwrap_or(0) as isize;
        menu.chart = Some((here + delta).rem_euclid(charts.len() as isize) as usize);
        return Outcome::Moved;
    }
    match action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            let menu = *menu;
            state.song_menu = None;
            match menu.choice {
                0 => {
                    let want = known.as_deref().and_then(|charts| {
                        menu.chart
                            .and_then(|index| preview::Want::at(charts, index))
                    });
                    if start_preview(state, want) {
                        Outcome::Opened
                    } else {
                        Outcome::Invalid
                    }
                }
                1 => {
                    let Some(pack) = focused_pack(state) else {
                        return Outcome::Invalid;
                    };
                    let pack_id = pack.id;
                    let itg_sync = super::chart_window::itg_sync(state, pack);
                    let Some((title, artist)) = picked_names(state)
                        .map(|(title, artist)| (title.to_owned(), artist.to_owned()))
                    else {
                        return Outcome::Invalid;
                    };
                    // Refused here as `smo_songs` would refuse it, so it
                    // sounds like the original's refusal rather than like a
                    // request that went out.
                    if let Some(reason) = preview::song_refusal(state, pack_id, &title, &artist) {
                        state.preview_message = Some(reason.to_owned());
                        return Outcome::Invalid;
                    }
                    state.preview_message = None;
                    state.watched_song = Some((pack_id, title.clone(), artist.clone()));
                    state.pending_songs.push(preview::SongRequest::GetSong {
                        pack_id,
                        title,
                        artist,
                        itg_sync,
                    });
                    Outcome::Confirm
                }
                // The menu says "already in your library" for a pack that is,
                // and then this does nothing, as the button does.
                _ => pack_download(state),
            }
        }
        VirtualAction::p1_back | VirtualAction::p2_back => {
            state.song_menu = None;
            Outcome::Closed
        }
        _ => Outcome::None,
    }
}

/// Move the song pick, dragging the window with it.
fn move_song(state: &mut State, delta: isize) -> Outcome {
    let Some(page) = state.page.page.as_ref() else {
        return Outcome::None;
    };
    let total = page.songs.len();
    if total == 0 {
        return Outcome::None;
    }
    let next = (state.song_pick as isize + delta).clamp(0, total as isize - 1) as usize;
    if next == state.song_pick {
        return Outcome::Invalid;
    }
    state.song_pick = next;
    if state.song_pick < state.song_window {
        state.song_window = state.song_pick;
    } else if state.song_pick >= state.song_window + lo::SONG_ROWS {
        state.song_window = state.song_pick + 1 - lo::SONG_ROWS;
    }
    Outcome::Moved
}

// --- shared -------------------------------------------------------------------

const fn nav_delta(action: VirtualAction) -> Option<isize> {
    match action {
        VirtualAction::p1_up | VirtualAction::p1_menu_up => Some(-1),
        VirtualAction::p2_up | VirtualAction::p2_menu_up => Some(-1),
        VirtualAction::p1_down | VirtualAction::p1_menu_down => Some(1),
        VirtualAction::p2_down | VirtualAction::p2_menu_down => Some(1),
        _ => None,
    }
}

const fn tab_delta(action: VirtualAction) -> Option<isize> {
    match action {
        VirtualAction::p1_left | VirtualAction::p1_menu_left => Some(-1),
        VirtualAction::p2_left | VirtualAction::p2_menu_left => Some(-1),
        VirtualAction::p1_right | VirtualAction::p1_menu_right => Some(1),
        VirtualAction::p2_right | VirtualAction::p2_menu_right => Some(1),
        _ => None,
    }
}

/// Advance a held direction. Called from `update`, because a hold produces
/// movement while nothing is being pressed.
pub(super) fn repeat_nav_hold(state: &mut State, dt: f32) {
    if row_count(state) <= 1 || state.zone != Zone::List {
        state.nav_hold = None;
        return;
    }
    let Some(hold) = state.nav_hold.as_mut() else {
        return;
    };
    let elapsed = std::time::Duration::from_secs_f32(dt);
    hold.held_for = hold.held_for.saturating_add(elapsed);
    hold.since_scroll = hold.since_scroll.saturating_add(elapsed);
    if hold.held_for < NAV_INITIAL_HOLD_DELAY || hold.since_scroll < NAV_REPEAT_INTERVAL {
        return;
    }
    let delta = hold.delta;
    if move_cursor(state, delta) == Outcome::Moved
        && let Some(hold) = state.nav_hold.as_mut()
    {
        hold.since_scroll = std::time::Duration::ZERO;
    }
}

/// What the keymap has a keyboard key do, as far as the browser cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Binding {
    /// Bound to a player's button: anything but the two system holds, which
    /// work everywhere and stop nothing else.
    pad: bool,
    /// Bound to a button that stays a button even in a text box: START,
    /// BACK, a dedicated menu direction, or a coin or service button. Without
    /// the first of these a cabinet whose buttons are all keys could type its
    /// way into the box and not out of it; a coin is never a character.
    keeps: bool,
}

impl Binding {
    pub(super) fn of(keymap: &Keymap, code: KeyCode) -> Self {
        Self {
            pad: keymap.keycode_has_action(code, |action| !action.is_system()),
            keeps: keymap.keycode_has_action(code, button_in_a_box),
        }
    }
}

const fn button_in_a_box(action: VirtualAction) -> bool {
    matches!(
        action,
        VirtualAction::p1_start
            | VirtualAction::p2_start
            | VirtualAction::p1_back
            | VirtualAction::p2_back
            | VirtualAction::p1_menu_up
            | VirtualAction::p1_menu_down
            | VirtualAction::p1_menu_left
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_menu_up
            | VirtualAction::p2_menu_down
            | VirtualAction::p2_menu_left
            | VirtualAction::p2_menu_right
            | VirtualAction::p1_coin
            | VirtualAction::p2_coin
            | VirtualAction::p1_operator
            | VirtualAction::p2_operator
    )
}

/// A key's press, paired with the character it typed.
///
/// The two reach the browser separately and in either order: on Windows a
/// stalled frame hands over a quick tap's press and release before its
/// character. So each press is remembered until its character has been
/// judged by what the press did -- a press that went to the keymap was a
/// button, and its character is not also typing, wherever the cursor has got
/// to since.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct KeyPress {
    code: KeyCode,
    /// Down right now.
    held: bool,
    /// The press went to the keymap, as the button the key is bound to.
    acted: bool,
    /// 1 while the press's character is still to come, -1 when the character
    /// came ahead of its press, 0 once the two are paired.
    owed: i8,
    /// Seconds spent waiting for the other half, once the key is up. A key
    /// that types nothing -- an arrow, or a letter with Alt held -- never
    /// sends one, and what never comes is not waited for long.
    waited: f32,
}

/// How long a press waits for its character, or a character for its press,
/// once the key is up. The two are a few milliseconds apart even across a
/// stalled frame.
const KEY_PAIRING_WAIT: f32 = 0.5;

/// Forget the halves that have waited too long. Called from `update`.
pub(super) fn age_key_presses(state: &mut State, dt: f32) {
    state.key_presses.retain_mut(|press| {
        if press.held || press.owed == 0 {
            return press.held;
        }
        press.waited += dt;
        press.waited < KEY_PAIRING_WAIT
    });
}

fn key_press(state: &State, code: KeyCode) -> Option<usize> {
    state
        .key_presses
        .iter()
        .position(|press| press.code == code)
}

/// A keyboard key going down or coming up. True when the browser took it, so
/// the keymap does not also make it a button.
///
/// A key bound to a button is that button, as it is everywhere else in
/// DeadSync. Only a text box -- the search box, with the cursor in its
/// results, or the rip tab's prompt -- takes the keys that type, so W/A/S/D or
/// the default Q/E/Z/C spell rather than scroll mid-word. Even there START,
/// BACK and the dedicated menu buttons stay buttons, and the box keeps
/// Backspace while it has something to take out.
///
/// Enter, Escape, Backspace, PageUp and PageDown do their own thing only when
/// the keymap has not given them a button to be.
pub fn handle_raw_key_event(
    state: &mut State,
    key: &RawKeyboardEvent,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let binding = deadsync_input::with_keymap(|keymap| Binding::of(keymap, key.code));
    raw_key(state, key, binding, effects)
}

/// Characters typed on the keyboard, the key that typed them where the
/// platform says, and whether they are the key repeating.
///
/// Typing searches, from anywhere but a pack's page and the dialogs: off the
/// SEARCH tab the first character carries the reader to it and lands in the
/// box. A key bound to a button never starts that -- it was that button --
/// and the press that carried the reader into a box is not also typed into it.
/// The rip tab is the exception: nothing there is a search, so typing goes
/// only into its prompt.
pub fn handle_text(
    state: &mut State,
    text: &str,
    typed_by: Option<KeyCode>,
    repeat: bool,
    effects: &mut Vec<ThemeEffect>,
) {
    let typed_by = typed_by.map(|code| {
        (
            code,
            deadsync_input::with_keymap(|keymap| Binding::of(keymap, code)),
        )
    });
    text_typed(state, text, typed_by, repeat, effects);
}

/// `handle_raw_key_event`, with the key's binding already looked up.
pub(super) fn raw_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let at = key_press(state, key.code);
    if !key.pressed {
        if let Some(at) = at {
            let press = &mut state.key_presses[at];
            press.held = false;
            // A character still to come is this press's, and is judged by it.
            if press.owed <= 0 {
                state.key_presses.swap_remove(at);
            }
        }
        return false;
    }
    // A key held down is what its first press made it: a button stays the
    // keymap's, even once the box it moved the cursor into would type it.
    // Some platforms report a held key again as a fresh press; that is the
    // key repeating too.
    let held = at
        .map(|at| state.key_presses[at])
        .filter(|press| press.held);
    if key.repeat || held.is_some() {
        if held.is_some_and(|press| press.acted) {
            return false;
        }
        let taken = take_key(state, key, binding, effects);
        if !taken
            && binding.pad
            && let Some(at) = key_press(state, key.code)
        {
            state.key_presses[at].acted = true;
        }
        return taken;
    }
    let text_came_first = at.is_some_and(|at| state.key_presses[at].owed < 0);
    let taken = take_key(state, key, binding, effects);
    let press = KeyPress {
        code: key.code,
        held: true,
        acted: !taken && binding.pad,
        owed: if text_came_first { 0 } else { 1 },
        waited: 0.0,
    };
    match key_press(state, key.code) {
        Some(at) => state.key_presses[at] = press,
        None => state.key_presses.push(press),
    }
    taken
}

/// What the key does here, if anything of its own.
fn take_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    if rip_showing(state) && state.reload_prompt.is_none() {
        return state.rip.prompt.is_some() && prompt_key(state, key, binding, effects);
    }
    // A pack's page is read with the pad's buttons, not typed into, and so
    // are the dialogs.
    if state.zone == Zone::Detail
        || state.reload_prompt.is_some()
        || state.sync_dialog.is_some()
        || sync_dialog::overlay_visible(state)
    {
        return false;
    }
    if typing_search(state) {
        if search_box_key(state, key, binding, effects) {
            return true;
        }
    } else if search_field_showing(state) && !binding.pad {
        match key.code {
            // On the strip over the box there is nothing to confirm: Enter
            // just puts the reader on the answer, from its top.
            KeyCode::Enter | KeyCode::NumpadEnter if !key.repeat => {
                state.zone = Zone::List;
                state.cursor = 0;
                state.caret_elapsed = 0.0;
                return true;
            }
            KeyCode::Backspace => {
                if edit_query(state, |query| {
                    query.pop();
                }) {
                    effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
                }
                return true;
            }
            _ => {}
        }
    }
    // The list's own page keys, where the list is the thing the cursor is in.
    if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
        && !binding.pad
        && state.zone == Zone::List
    {
        state.nav_hold = None;
        let direction = if key.code == KeyCode::PageUp { -1 } else { 1 };
        if page(state, direction) == Outcome::Moved {
            effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
        }
        return true;
    }
    false
}

/// A key while the search box is typing.
fn search_box_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    match key.code {
        // An empty box has nothing to take out, so the key is its button
        // again -- BACK, for someone who put BACK on it.
        KeyCode::Backspace => {
            if state.query.is_empty() {
                return false;
            }
            if edit_query(state, |query| {
                query.pop();
            }) {
                effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
            }
            true
        }
        // Escape leaves the box as BACK does, up to the strip with the
        // search kept -- and is BACK, where the keymap says so.
        KeyCode::Escape if !binding.pad => {
            state.zone = Zone::Tabs;
            state.nav_hold = None;
            effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
            true
        }
        // The character comes on its own, as text; the key is not also a
        // pad button. Bound to one -- W/A/S/D, or the default Q/E/Z/C -- it
        // walked the cursor off the results while a word was typed.
        code => box_takes(code, binding, false),
    }
}

/// A key while the rip tab's prompt is open: typed characters go in,
/// Backspace takes one out, and Enter and Escape take the answer or leave it
/// unless they are buttons of their own -- START and BACK, by default, which
/// do the same.
fn prompt_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let numeric = rip::prompt_numeric(&state.rip);
    let heard = match key.code {
        // Not on a repeat: the Enter that opened the prompt, still held, must
        // not close it again.
        KeyCode::Enter | KeyCode::NumpadEnter if !binding.pad => {
            if key.repeat {
                rip::Heard::Nothing
            } else {
                rip::accept_prompt(&mut state.rip);
                rip::Heard::Start
            }
        }
        KeyCode::Escape if !binding.pad => {
            if key.repeat {
                rip::Heard::Nothing
            } else {
                rip::cancel_prompt(&mut state.rip);
                rip::Heard::Change
            }
        }
        KeyCode::Backspace => {
            if state
                .rip
                .prompt
                .as_ref()
                .is_none_or(|prompt| prompt.text.is_empty())
            {
                return false;
            }
            rip::prompt_backspace(&mut state.rip);
            rip::Heard::Change
        }
        code if box_takes(code, binding, numeric) => rip::Heard::Nothing,
        _ => return false,
    };
    if let Some(path) = heard.sfx() {
        effects.push(crate::effects::sfx(path));
    }
    true
}

/// Whether a text box takes a key as it goes down, leaving its character to
/// type: the keys that type, unless they are a button that stays one. A
/// box that wants a number takes the numpad's digits too, whoever plays on
/// them -- the second player's BACK is a 0 there.
fn box_takes(code: KeyCode, binding: Binding, numeric: bool) -> bool {
    (numeric && numpad_digit(code)) || (types_text(code) && !binding.keeps)
}

const fn numpad_digit(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::Numpad0
            | KeyCode::Numpad1
            | KeyCode::Numpad2
            | KeyCode::Numpad3
            | KeyCode::Numpad4
            | KeyCode::Numpad5
            | KeyCode::Numpad6
            | KeyCode::Numpad7
            | KeyCode::Numpad8
            | KeyCode::Numpad9
    )
}

/// `handle_text`, with the typing key's binding already looked up. Whether
/// the text went anywhere.
pub(super) fn text_typed(
    state: &mut State,
    text: &str,
    typed_by: Option<(KeyCode, Binding)>,
    repeat: bool,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    // Pair the character with its press first, whatever it is: Enter's "\r"
    // is still Enter's.
    if let Some((code, _)) = typed_by
        && pressed_as_a_button(state, code, repeat)
    {
        return false;
    }
    let mut printable = text.chars().filter(|ch| !ch.is_control()).peekable();
    if printable.peek().is_none() {
        return false;
    }
    if rip_showing(state) && state.reload_prompt.is_none() {
        let numeric = rip::prompt_numeric(&state.rip);
        if state.rip.prompt.is_none() || !types_into_box(typed_by, numeric) {
            return false;
        }
        if rip::prompt_type(&mut state.rip, text) {
            effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
        }
        return true;
    }
    // Reading a pack is not searching for one.
    if state.zone == Zone::Detail
        || state.removing.is_some()
        || state.sync_dialog.is_some()
        || sync_dialog::overlay_visible(state)
        || state.reload_prompt.is_some()
    {
        return false;
    }
    if typing_search(state) {
        if !types_into_box(typed_by, false) {
            return false;
        }
    } else {
        // A button never starts a search; a key that is nothing else does.
        if typed_by.is_some_and(|(_, binding)| binding.pad) {
            return false;
        }
        focus_search(state);
    }
    if edit_query(state, |query| {
        let remaining = QUERY_MAX_CHARS.saturating_sub(query.chars().count());
        query.extend(printable.take(remaining));
    }) {
        effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
    }
    true
}

/// Pair a character with the press of the key that typed it. True when that
/// press went to the keymap, so the character was a button's and is not
/// typing. A character ahead of its press is judged where the cursor is, and
/// the press, when it comes, knows its character has been.
fn pressed_as_a_button(state: &mut State, code: KeyCode, repeat: bool) -> bool {
    let at = key_press(state, code);
    if repeat {
        return at.is_some_and(|at| {
            let press = state.key_presses[at];
            press.held && press.acted
        });
    }
    match at {
        Some(at) if state.key_presses[at].owed > 0 => {
            let press = &mut state.key_presses[at];
            press.owed = 0;
            let acted = press.acted;
            if !press.held {
                state.key_presses.swap_remove(at);
            }
            acted
        }
        // Its own character already in while it is still down: this is the
        // key repeating, whatever the platform says.
        Some(at) if state.key_presses[at].held && state.key_presses[at].owed == 0 => {
            state.key_presses[at].acted
        }
        Some(at) => {
            let press = &mut state.key_presses[at];
            press.owed = -1;
            press.waited = 0.0;
            false
        }
        None => {
            state.key_presses.push(KeyPress {
                code,
                held: false,
                acted: false,
                owed: -1,
                waited: 0.0,
            });
            false
        }
    }
}

/// Whether a text box takes what this key typed: what it took as the key
/// went down -- see `box_takes` -- and what an unbound key outside the main
/// block types, the numpad when nobody plays on it. Where the platform does
/// not say which key it was, the text is taken, as it always was.
fn types_into_box(typed_by: Option<(KeyCode, Binding)>, numeric: bool) -> bool {
    typed_by.is_none_or(|(code, binding)| box_takes(code, binding, numeric) || !binding.pad)
}

/// Whether a key types a character: the letters, digits, space and
/// punctuation of the main block. The numpad is left out, because it is the
/// second player's pad, and with Num Lock off it types nothing at all.
const fn types_text(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::KeyA
            | KeyCode::KeyB
            | KeyCode::KeyC
            | KeyCode::KeyD
            | KeyCode::KeyE
            | KeyCode::KeyF
            | KeyCode::KeyG
            | KeyCode::KeyH
            | KeyCode::KeyI
            | KeyCode::KeyJ
            | KeyCode::KeyK
            | KeyCode::KeyL
            | KeyCode::KeyM
            | KeyCode::KeyN
            | KeyCode::KeyO
            | KeyCode::KeyP
            | KeyCode::KeyQ
            | KeyCode::KeyR
            | KeyCode::KeyS
            | KeyCode::KeyT
            | KeyCode::KeyU
            | KeyCode::KeyV
            | KeyCode::KeyW
            | KeyCode::KeyX
            | KeyCode::KeyY
            | KeyCode::KeyZ
            | KeyCode::Digit0
            | KeyCode::Digit1
            | KeyCode::Digit2
            | KeyCode::Digit3
            | KeyCode::Digit4
            | KeyCode::Digit5
            | KeyCode::Digit6
            | KeyCode::Digit7
            | KeyCode::Digit8
            | KeyCode::Digit9
            | KeyCode::Space
            | KeyCode::Minus
            | KeyCode::Equal
            | KeyCode::BracketLeft
            | KeyCode::BracketRight
            | KeyCode::Backslash
            | KeyCode::Semicolon
            | KeyCode::Quote
            | KeyCode::Backquote
            | KeyCode::Comma
            | KeyCode::Period
            | KeyCode::Slash
            | KeyCode::IntlBackslash
            | KeyCode::IntlRo
            | KeyCode::IntlYen
    )
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "input/menu_buffers_perf.rs"]
mod menu_buffers_perf;
