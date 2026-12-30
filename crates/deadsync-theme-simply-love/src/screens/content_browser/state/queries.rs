use super::*;

pub(in crate::screens::content_browser) fn tab(state: &State) -> Tab {
    TABS[state.tab_index.min(TABS.len() - 1)]
}

/// Whether the featured grid is on screen.
///
/// The original's `GridShowing()`: not the keyboard tab, no search running,
/// and the plain list rather than one of the views that replaces it.
pub(in crate::screens::content_browser) fn grid_showing(state: &State) -> bool {
    tab(state) == Tab::Pad && state.query.is_empty() && !state.featured.is_empty()
}

/// Whether the grid can take the cursor. A grid mid-load with no drawn cards
/// deliberately is not landable.
pub(in crate::screens::content_browser) fn grid_landable(state: &State) -> bool {
    grid_showing(state)
}

/// Whether typing goes into a search box the reader can see.
///
/// True whenever the SEARCH tab is the one open. There is no prompt to open
/// and nothing to press first: the box is the tab, so a reader who arrives
/// there and types is already searching.
pub(in crate::screens::content_browser) fn search_field_showing(state: &State) -> bool {
    tab(state) == Tab::Search
}

/// Whether the keyboard is typing into the search box: the reader is in its
/// results. On the tab strip above them the keys are the pad's, so a key
/// bound to LEFT or RIGHT can leave the tab it arrived on.
pub(in crate::screens::content_browser) fn typing_search(state: &State) -> bool {
    search_field_showing(state) && state.zone == Zone::List
}

/// Whether the cabinet steers with only the three dedicated menu buttons:
/// MenuLeft, MenuRight and START, with LEFT+RIGHT together for BACK. DeadSync
/// asks for both settings before any menu works this way, as the pack sync
/// review does.
pub(in crate::screens::content_browser) const fn three_key(state: &State) -> bool {
    state.only_dedicated_menu_buttons && state.three_key_navigation
}

/// The heading band's title and blurb, verbatim from the original.
///
/// Every view that does not have the featured grid above it gets one -- the
/// band is that view's header, and without it a filtered list is just a list
/// of packs with nothing saying what filtered it.
///
/// The tabs missing from this table are the ones that head themselves: PAD has
/// the grid, YEARS has the year strip, INSTALLED has its own count line, and
/// RIP PACKS has its stage's heading.
pub(in crate::screens::content_browser) fn band(state: &State) -> Option<(&'static str, &'static str)> {
    if !state.query.is_empty() {
        return Some((
            "SEARCH RESULTS",
            "in pack names, chart authors and song titles.",
        ));
    }
    match tab(state) {
        Tab::Keyboard => Some((
            "KEYBOARD PACKS",
            "Packs stepmaniaonline.net lists as keyboard.",
        )),
        Tab::AllAround => Some((
            "ALL AROUND",
            "Packs stepmaniaonline.net lists as technical or all-around.",
        )),
        Tab::Stamina => Some((
            "HARD CONTENT / STAMINA",
            "Packs stepmaniaonline.net lists as stamina.",
        )),
        Tab::Doubles => Some((
            "DOUBLES",
            "Packs made for doubles, then packs with doubles charts in them.",
        )),
        Tab::Beginner => Some((
            "BEGINNER FRIENDLY",
            "Popular packs whose beginner charts are mostly 1s to 4s.",
        )),
        Tab::Search | Tab::Pad | Tab::Years | Tab::Rip | Tab::Installed => None,
    }
}

/// Whether the next helping of this list is being gathered right now.
///
/// Per view: the beginner list is the walk's, the pad list is the details
/// service's. Asking either service regardless of tab made one list claim to
/// be loading because of work the other had in flight.
pub(in crate::screens::content_browser) fn more_loading(state: &State) -> bool {
    if beginner_showing(state) {
        state.beginner.phase == BeginnerPhase::Loading
    } else {
        state.details.phase == DetailsPhase::Loading
    }
}

/// Whether the cursor is on the last pack of a list that has more to find.
///
/// Down from here asks for the next helping instead of wrapping to the top:
/// the same key cannot mean both "fetch more" and "throw me back to row one".
///
/// An empty list that can still find more counts: a helping that turned up
/// nothing -- every page it read failed, say -- must still be askable, or the
/// view is a dead end for the rest of the session.
pub(in crate::screens::content_browser) fn at_list_end(state: &State) -> bool {
    state.can_load_more && (state.results.is_empty() || state.cursor + 1 == state.results.len())
}

/// Carry out a waiting page turn once its page has a pack on it, or drop it
/// when the reader has gone elsewhere or the fetch finished without one.
pub(super) fn settle_pending_turn(state: &mut State) {
    let loading = more_loading(state);
    let Some(turn) = state.pending_turn.as_mut() else {
        return;
    };
    if turn.tab_index != state.tab_index || state.zone != Zone::List {
        state.pending_turn = None;
        return;
    }
    let first = turn.page * lo::ROWS;
    if state.results.len() > first {
        state.cursor = first;
        state.pending_turn = None;
        return;
    }
    if loading {
        turn.saw_loading = true;
    } else if turn.saw_loading {
        state.pending_turn = None;
    }
}

/// The mark under the last row saying there is more, as the original draws
/// it: `Some(false)` for "more", `Some(true)` for "finding more", `None` when
/// there is no mark to draw.
///
/// A mark rather than a row. A row takes a slot, so a helping that exactly
/// fills a page pushed it onto a page of its own, where nobody reading the
/// first screen would find it. The mark hangs under the last row instead, so
/// it never makes a page.
pub(in crate::screens::content_browser) fn more_mark(state: &State) -> Option<bool> {
    let at_end = state.can_load_more && list_page(state) + 1 >= total_pages(state);
    at_end.then(|| more_loading(state))
}

/// Whether the list cannot yet be put in the right order.
///
/// Every view but Installed is ordered newest-first, and that order comes from
/// the details service rather than from the catalogue -- the CSV has no dates
/// in it at all. Drawing the catalogue before the order is known shows it in
/// the CSV's own order, which is alphabetical, and then reshuffles it under
/// the reader a second later. Skeleton rows say "coming" instead.
pub(in crate::screens::content_browser) fn awaiting_order(state: &State) -> bool {
    // Stamina and all-around wait for their whole set to be described:
    // without it they cannot tell which packs have banners.
    if state.query.is_empty()
        && let Some(view) = tab(state).describe_view()
    {
        return matches!(
            state.describe.view_phase(view),
            ViewPhase::Idle | ViewPhase::Loading
        );
    }
    // The other CSV views are ordered by pack id, which the catalogue has from
    // the start, so they wait for nothing. Nor do the library and the rip
    // stage, which are not lists of the catalogue at all.
    if !state.query.is_empty()
        || matches!(tab(state), Tab::Installed | Tab::Rip)
        || state.index.csv_view(tab(state)).is_some()
    {
        return false;
    }
    state.details.newest_first.is_empty()
        && matches!(
            state.details.phase,
            DetailsPhase::Idle | DetailsPhase::Loading
        )
}

/// Whether the heading band is up, which is what pushes the list down to its
/// tight top.
pub(in crate::screens::content_browser) fn band_showing(state: &State) -> bool {
    band(state).is_some()
}

/// How many packs the band should say it found.
pub(in crate::screens::content_browser) fn band_count(state: &State) -> usize {
    if doubles_showing(state) {
        state.doubles_left.len() + state.doubles_right.len()
    } else {
        state.results.len()
    }
}

/// The doubles view replaces the single list entirely.
pub(in crate::screens::content_browser) fn doubles_showing(state: &State) -> bool {
    tab(state) == Tab::Doubles && state.query.is_empty()
}

pub(in crate::screens::content_browser) fn years_showing(state: &State) -> bool {
    tab(state) == Tab::Years && state.query.is_empty()
}

/// The library grid replaces the single list entirely, the way doubles does.
pub(in crate::screens::content_browser) fn installed_showing(state: &State) -> bool {
    tab(state) == Tab::Installed && state.query.is_empty()
}

/// Whether the Rip Packs tab is the one open. It never has a query: typing
/// on it does not carry the reader to SEARCH.
pub fn rip_showing(state: &State) -> bool {
    tab(state) == Tab::Rip
}

pub(in crate::screens::content_browser) const fn installed_page(state: &State) -> usize {
    state.installed_cursor / lo::INST_ROWS
}

pub(in crate::screens::content_browser) fn installed_pages(state: &State) -> usize {
    state.installed.len().div_ceil(lo::INST_ROWS).max(1)
}

/// The cell the library cursor is on, as the (page, column, row) it really is.
pub(in crate::screens::content_browser) const fn installed_cell(state: &State) -> (usize, usize) {
    let slot = state.installed_cursor % lo::INST_ROWS;
    (slot / lo::INST_PER_COL, slot % lo::INST_PER_COL)
}

/// Move to an absolute (page, column, row). False when nothing is there,
/// which is what makes the edges of the grid feel solid.
pub(in crate::screens::content_browser) fn installed_goto(state: &mut State, page: isize, column: isize, row: isize) -> bool {
    if page < 0 || column < 0 || column >= lo::INST_COLS as isize {
        return false;
    }
    if row < 0 || row >= lo::INST_PER_COL as isize {
        return false;
    }
    let index = page * lo::INST_ROWS as isize + column * lo::INST_PER_COL as isize + row;
    if index < 0 || index >= state.installed.len() as isize {
        return false;
    }
    state.installed_cursor = index as usize;
    true
}

/// The library pack the cursor is on.
pub(in crate::screens::content_browser) fn installed_at(state: &State) -> Option<&InstalledPack> {
    state.installed.get(state.installed_cursor)
}

/// The catalogue's record for a library pack, when it has one -- which is
/// where the artwork, the size and the date come from.
pub(in crate::screens::content_browser) fn installed_catalog_entry<'a>(
    state: &'a State,
    entry: &InstalledPack,
) -> Option<&'a PackInfo> {
    let index = *state.index.by_lower_name.get(entry.lower.as_str())?;
    state.snapshot.catalog.get(index)
}

/// Rows the list has room for. Fixed at seven, as the original: `ROW_H = 35`
/// exists precisely so that seven of them clear `CONTENT_BOT` in both the
/// tall and the tight layout.
pub(in crate::screens::content_browser) const fn visible_rows() -> usize {
    lo::ROWS
}

/// Which page of the list the cursor is on.
pub(in crate::screens::content_browser) const fn list_page(state: &State) -> usize {
    state.cursor / lo::ROWS
}

pub(in crate::screens::content_browser) fn total_pages(state: &State) -> usize {
    row_count(state).div_ceil(lo::ROWS).max(1)
}

/// The first result on the current page.
pub(in crate::screens::content_browser) const fn window_start(state: &State) -> usize {
    list_page(state) * lo::ROWS
}

/// The grid cursor as the (page, row, column) it really is.
///
/// The original's comment is the whole design: "A page is the whole grid, so
/// Left/Right walk a row and carry to the next page rather than wrapping into
/// the row below; Up/Down are the only way between the two rows."
pub(in crate::screens::content_browser) const fn featured_row_col(state: &State) -> (usize, usize) {
    let slot = state.featured_index.saturating_sub(state.featured_window);
    (slot / FEATURED_COLUMNS, slot % FEATURED_COLUMNS)
}

pub(in crate::screens::content_browser) const fn featured_page(state: &State) -> usize {
    state.featured_window / FEATURED_VISIBLE
}

/// Move to an absolute (page, row, column). False when nothing is there,
/// which is what makes the edges of the grid feel solid.
pub(in crate::screens::content_browser) fn featured_goto(state: &mut State, page: isize, row: isize, column: isize) -> bool {
    if page < 0 || row < 0 || row >= lo::FEAT_ROWS as isize {
        return false;
    }
    if column < 0 || column >= FEATURED_COLUMNS as isize {
        return false;
    }
    let index = page * FEATURED_VISIBLE as isize + row * FEATURED_COLUMNS as isize + column;
    if index < 0 || index >= state.featured.len() as isize {
        return false;
    }
    state.featured_window = page as usize * FEATURED_VISIBLE;
    state.featured_index = index as usize;
    true
}

/// The pack the grid cursor is on.
pub(in crate::screens::content_browser) fn featured_pack(state: &State) -> Option<&PackInfo> {
    let index = *state.featured.get(state.featured_index)?;
    state.snapshot.catalog.get(index)
}

/// The pack the reader is acting on, whichever zone they are in.
pub(in crate::screens::content_browser) fn focused_pack(state: &State) -> Option<&PackInfo> {
    match state.zone {
        Zone::Featured => featured_pack(state),
        Zone::DoublesPick | Zone::DoublesRows => doubles_pack(state),
        Zone::Detail if state.featured_from => featured_pack(state),
        _ if doubles_showing(state) => doubles_pack(state),
        _ if installed_showing(state) => {
            installed_at(state).and_then(|entry| installed_catalog_entry(state, entry))
        }
        _ => selected_pack(state),
    }
}

pub(in crate::screens::content_browser) fn selected_pack(state: &State) -> Option<&PackInfo> {
    let index = *state.results.get(state.cursor)?;
    state.snapshot.catalog.get(index)
}

/// One doubles column's list.
pub(in crate::screens::content_browser) fn doubles_column(state: &State, column: usize) -> &[usize] {
    if column == 1 {
        state.doubles_right.as_slice()
    } else {
        state.doubles_left.as_slice()
    }
}

/// The absolute index the doubles cursor sits at within its column.
pub(in crate::screens::content_browser) const fn doubles_cursor(state: &State) -> usize {
    state.doubles_window[if state.doubles_column == 1 { 1 } else { 0 }] + state.doubles_row
}

pub(in crate::screens::content_browser) fn doubles_pack(state: &State) -> Option<&PackInfo> {
    let column = doubles_column(state, state.doubles_column);
    let index = *column.get(doubles_cursor(state))?;
    state.snapshot.catalog.get(index)
}

pub(in crate::screens::content_browser) fn details_for<'a>(state: &'a State, pack: &PackInfo) -> Option<&'a PackDetails> {
    state
        .details
        .by_id
        .get(&pack.id)
        .or_else(|| state.describe.get(pack.id))
}

/// The year a strip slot stands for. `None` is the OLDER bucket, which is the
/// last slot and holds everything before the floor.
pub(in crate::screens::content_browser) fn year_at(slot: usize) -> Option<u16> {
    let slots = lo::year_slots();
    if slot + 1 >= slots {
        return None;
    }
    Some(lo::current_year() - slot as u16)
}

pub(in crate::screens::content_browser) fn year_label(slot: usize) -> String {
    match year_at(slot) {
        Some(year) => year.to_string(),
        None => crate::i18n::tr("ContentBrowser", "MessageOLDER").to_string(),
    }
}

