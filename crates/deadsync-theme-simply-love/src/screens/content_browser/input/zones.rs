use super::*;

// --- the search box -----------------------------------------------------------

/// Put the reader on the search tab, with the box live.
pub(super) fn focus_search(state: &mut State) {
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
pub(super) fn edit_query(state: &mut State, edit: impl FnOnce(&mut String)) -> bool {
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

pub(super) fn press_tabs(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn enter_body(state: &mut State) -> Outcome {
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
pub(super) fn press_installed(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn press_sync_dialog(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn leave(state: &mut State) -> Outcome {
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
pub(super) fn press_reload(state: &mut State, action: VirtualAction) -> Outcome {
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

pub(super) fn move_tab(state: &mut State, delta: isize) -> Outcome {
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

pub(super) fn press_featured(state: &mut State, action: VirtualAction) -> Outcome {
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

pub(super) fn press_years(state: &mut State, action: VirtualAction) -> Outcome {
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

pub(super) fn press_doubles_pick(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn dive_into_column(state: &mut State) -> Outcome {
    if doubles_column(state, state.doubles_column).is_empty() {
        return Outcome::Invalid;
    }
    state.zone = Zone::DoublesRows;
    Outcome::Moved
}

pub(super) fn press_doubles_rows(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn go_to_doubles(state: &mut State, column: usize, index: isize) -> bool {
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

pub(super) fn press_list(state: &mut State, action: VirtualAction) -> Outcome {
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

pub(super) fn move_cursor(state: &mut State, delta: isize) -> Outcome {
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
pub(super) fn page(state: &mut State, direction: isize) -> Outcome {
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

