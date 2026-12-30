use super::*;

/// The grid's packs: the most played, per arrowcloud's ranking.
///
/// The catalogue can say what is new. It has no play data at all, so it cannot
/// say what is worth playing -- which is why the strip is sourced from
/// somewhere else entirely and joined back by name. When that service is
/// unreachable the strip falls back to the newest packs with artwork, because
/// a strip of something beats a hole in the screen.
pub(super) fn rebuild_featured(state: &mut State) {
    let catalog = Arc::clone(&state.snapshot.catalog);
    let details = Arc::clone(&state.details);
    let popular = Arc::clone(&state.popular);
    state.popular_banner.clear();

    let art_key = (popular.revision, state.snapshot.revision);
    if state.popular_art_built != art_key {
        state.popular_art_built = art_key;
        state.popular_art.clear();
        for entry in popular.packs.iter() {
            let Some(url) = entry.banner_url.as_ref() else {
                continue;
            };
            if let Some(index) = state
                .index
                .by_loose_name
                .get(&normalize_name(entry.name.as_str()))
                .copied()
            {
                state
                    .popular_art
                    .entry(catalog[index].id)
                    .or_insert_with(|| url.clone());
            }
        }
    }

    let mut featured: Vec<usize> = Vec::with_capacity(FEATURED_MAX);
    let mut seen: Vec<usize> = Vec::with_capacity(FEATURED_MAX);
    for entry in popular.packs.iter() {
        if featured.len() >= FEATURED_MAX {
            break;
        }
        // The ranking is its own catalogue; a pack it knows that the site does
        // not is not downloadable and so is not offered.
        let Some(index) = state
            .index
            .by_loose_name
            .get(&normalize_name(entry.name.as_str()))
            .copied()
        else {
            continue;
        };
        if seen.contains(&index) {
            continue;
        }
        let pack_id = catalog[index].id;
        let art = entry.banner_url.clone().or_else(|| {
            details
                .by_id
                .get(&pack_id)
                .and_then(|known| known.banner_url.clone())
        });
        // A card is artwork with a name under it. Without any, it is a plate.
        let Some(art) = art else {
            continue;
        };
        if entry.banner_url.is_some() {
            state.popular_banner.insert(pack_id, art);
        }
        seen.push(index);
        featured.push(index);
    }

    // Nothing from the ranking yet, or it could not be reached: the newest
    // packs that have artwork, which is at least an honest answer.
    if featured.is_empty() {
        featured = details
            .newest_first
            .iter()
            .filter(|id| {
                details
                    .by_id
                    .get(id)
                    .is_some_and(|entry| entry.banner_url.is_some())
            })
            .filter_map(|id| state.index.by_id.get(id).copied())
            .take(FEATURED_MAX)
            .collect();
    }

    state.featured = featured;
    state.featured_index = state
        .featured_index
        .min(state.featured.len().saturating_sub(1));
    state.featured_window = state.featured_index - state.featured_index % FEATURED_VISIBLE;
}

/// What the featured strip is currently able to say it is showing.
///
/// The heading is not decoration: a strip labelled POPULAR PACKS that is
/// really the newest ones is a lie the reader has no way to catch.
pub(in crate::screens::content_browser) fn featured_heading(state: &State) -> &'static str {
    if state.popular.phase == PopularPhase::Ready && !state.popular.packs.is_empty() {
        "POPULAR PACKS"
    } else {
        "JUST ADDED"
    }
}

/// Split the doubles candidates into the two columns the view shows.
///
/// A pack built for doubles and a pack with four doubles charts buried in it
/// are two different things to go looking for, so each gets a column rather
/// than one list with a seam in it the reader has to find.
///
/// Both are main lists, so both hold only packs with a banner. The candidates
/// were described by the doubles pass and are decided at once; the curated
/// packs mostly were not, so each joins its column once a lookup confirms it
/// has art.
///
/// Joined from the two short lists -- itgdb's few dozen names, the doubles
/// pass's couple of hundred ids -- rather than by walking the catalogue and
/// normalising all nine and a half thousand names on every rebuild.
pub(super) fn rebuild_doubles(state: &mut State) {
    let catalog = Arc::clone(&state.snapshot.catalog);
    let details = Arc::clone(&state.details);
    let itgdb = Arc::clone(&state.itgdb);

    let mut left: Vec<usize> = Vec::with_capacity(itgdb.dedicated.len());
    let mut curated: HashSet<usize> = HashSet::with_capacity(itgdb.dedicated.len());
    let mut waiting = false;
    for name in itgdb.dedicated.iter() {
        let Some(index) = state.index.by_loose_name.get(name).copied() else {
            continue;
        };
        if !curated.insert(index) {
            continue;
        }
        let pack_id = catalog[index].id;
        if has_banner(state, pack_id) {
            left.push(index);
        } else if state.describe.pending.contains(&pack_id) {
            waiting = true;
        }
    }
    let mut right: Vec<usize> = details
        .doubles
        .iter()
        .filter_map(|id| state.index.by_id.get(id).copied())
        .filter(|index| !curated.contains(index) && has_banner(state, catalog[*index].id))
        .collect();

    // Newest pack first, as every other list here.
    for column in [&mut left, &mut right] {
        column.sort_unstable_by(|a, b| catalog[*b].id.cmp(&catalog[*a].id));
    }
    state.doubles_left = left;
    state.doubles_right = right;
    state.doubles_left_waiting = waiting;
    clamp_doubles(state);
}

/// The curated doubles packs nothing has described yet, so the shell can look
/// them all up while the tab is open. A few dozen at most.
pub(super) fn doubles_unknown(state: &State) -> impl Iterator<Item = &PackInfo> {
    let catalog = &state.snapshot.catalog;
    state
        .itgdb
        .dedicated
        .iter()
        .filter_map(|name| state.index.by_loose_name.get(name).copied())
        .filter_map(|index| catalog.get(index))
        .filter(|pack| !banner_known(state, pack.id))
}

pub(in crate::screens::content_browser) fn clamp_doubles(state: &mut State) {
    let column = state.doubles_column.min(1);
    state.doubles_column = column;
    let len = doubles_column(state, column).len();
    let window = &mut state.doubles_window[column];
    *window = (*window).min(len.saturating_sub(1));
    let visible = lo::DBL_ROWS.min(len.saturating_sub(*window));
    state.doubles_row = state.doubles_row.min(visible.saturating_sub(1));
}

/// Re-derive the visible list.
///
/// Search wins over the tab: somebody who typed a query is asking a narrower
/// question than the tab they happened to leave open.
pub(in crate::screens::content_browser) fn rebuild_results(state: &mut State, keep_id: Option<u64>) {
    // The CSV views are built once per catalogue, so a rebuild is a copy of
    // a few hundred indices -- ahead of everything below, which would
    // otherwise start by listing all nine and a half thousand packs.
    if state.query.is_empty()
        && let Some(view) = state.index.csv_view(tab(state))
    {
        // Stamina and all-around are main lists, which hold only packs with a
        // banner; their whole set is described before they are drawn. Should
        // that fail, the set is shown whole rather than not at all. Keyboard
        // keeps every pack: most keyboard packs have no banner at all.
        let bannered = tab(state)
            .describe_view()
            .is_some_and(|set| state.describe.view_phase(set) == ViewPhase::Ready);
        // A pack whose page is open stays until the reader backs out of it,
        // banner or not: the set landing must not swap the page -- and the
        // pack a START would download -- out from under them.
        let open = (state.zone == Zone::Detail && !state.featured_from)
            .then_some(keep_id)
            .flatten();
        let list: Vec<usize> = if bannered {
            let catalog = &state.snapshot.catalog;
            view.iter()
                .copied()
                .filter(|index| {
                    let id = catalog[*index].id;
                    has_banner(state, id) || open == Some(id)
                })
                .collect()
        } else {
            view.to_vec()
        };
        state.results = list;
        state.can_load_more = false;
        state.search_why.clear();
        let catalog = &state.snapshot.catalog;
        state.cursor = keep_id
            .and_then(|id| {
                state
                    .results
                    .iter()
                    .position(|index| catalog[*index].id == id)
            })
            .unwrap_or(0);
        clamp_cursor(state);
        return;
    }

    let catalog = Arc::clone(&state.snapshot.catalog);
    let details = Arc::clone(&state.details);
    let searching = !state.query.is_empty();

    let mut results = if searching {
        // The search service has already scored and ordered these across all
        // three of its passes, so the order here is its order -- not one this
        // screen invents on top of it.
        let search = Arc::clone(&state.search);
        state.search_why.clear();
        if search.query == state.query {
            let mut ordered = Vec::with_capacity(search.hits.len());
            for hit in search.hits.iter() {
                if let Some(index) = state.index.by_id.get(&hit.pack_id).copied() {
                    ordered.push(index);
                    state.search_why.insert(hit.pack_id, hit.why.clone());
                }
            }
            ordered
        } else {
            // The service has not caught up with what was typed. Answer from
            // the catalogue's own names meanwhile rather than blanking the
            // list under the reader.
            search_catalog(&catalog, state.query.as_str())
        }
    } else {
        state.search_why.clear();
        (0..catalog.len()).collect()
    };

    // A paged view reads the site's own newest-first ordering and stops at the
    // end of what has been fetched. It never touches the rest of the
    // catalogue, which is the difference between filtering a couple of hundred
    // packs and filtering nine and a half thousand of them on every republish.
    if !searching && tab(state).is_paged() {
        let order = Arc::clone(&state.details.newest_first);
        let active = tab(state);
        let year = year_at(state.year_slot);
        let floor = lo::YEAR_FLOOR;
        let mut paged = Vec::with_capacity(order.len());
        for id in order.iter() {
            let Some(index) = state.index.by_id.get(id).copied() else {
                continue;
            };
            let pack = &catalog[index];
            let pack_details = details.by_id.get(id);
            // A pack with no banner is not in these lists, as the original
            // has it: a row that is only a "no picture" plate is not something
            // to browse by.
            if pack_details.is_none_or(|details| details.banner_url.is_none()) {
                continue;
            }
            let keep = match active {
                Tab::Pad => {
                    pack_details.is_none_or(PackDetails::is_dance_only)
                        && !matches_type(pack, "keyboard")
                }
                Tab::Years => {
                    let Some(added) = pack_details.and_then(PackDetails::year) else {
                        continue;
                    };
                    let in_slice = match year {
                        Some(wanted) => added == wanted,
                        None => added < floor,
                    };
                    in_slice
                        && pack_details.is_none_or(PackDetails::is_dance_only)
                        && !matches_type(pack, "keyboard")
                }
                _ => true,
            };
            if keep {
                paged.push(index);
            }
        }
        state.results = paged;
        // The year view indexes itself in the background, so a mark asking
        // the reader for more would be asking for something already coming.
        state.can_load_more = state.details.has_more && active == Tab::Pad;
        state.search_why.clear();
        let restored = keep_id.and_then(|id| {
            state
                .results
                .iter()
                .position(|index| catalog[*index].id == id)
        });
        state.cursor = restored.unwrap_or(0);
        clamp_cursor(state);
        return;
    }

    // The beginner walk decides its own list, one candidate at a time, and
    // hands it over already ordered.
    if !searching && tab(state) == Tab::Beginner {
        state.results = state
            .beginner
            .packs
            .iter()
            .filter_map(|id| state.index.by_id.get(id).copied())
            .collect();
        // Only once a walk has run: before that there is nothing to ask for
        // more of, and a mark on an empty list would fetch the wrong thing.
        state.can_load_more = !state.beginner.exhausted
            && matches!(
                state.beginner.phase,
                BeginnerPhase::Ready | BeginnerPhase::Loading
            );
        state.search_why.clear();
        let restored = keep_id.and_then(|id| {
            state
                .results
                .iter()
                .position(|index| catalog[*index].id == id)
        });
        state.cursor = restored.unwrap_or(0);
        clamp_cursor(state);
        return;
    }

    state.can_load_more = false;
    if !searching {
        let active = tab(state);
        let year = year_at(state.year_slot);
        let floor = lo::YEAR_FLOOR;
        results.retain(|index| {
            let pack = &catalog[*index];
            let pack_details = details.by_id.get(&pack.id);
            match active {
                // With no query there is no answer, and the whole catalogue is
                // not one. This arm is only ever reached with an empty query,
                // because a search that has one does not filter by tab at all.
                Tab::Search => false,
                // The ITGmania browser's rule: every reported game type must
                // be dance, and the pack must not be a keyboard pack. Chart
                // types carry the first half because the CSV's PackType is
                // blank for three quarters of the catalog.
                Tab::Pad => {
                    pack_details.is_none_or(PackDetails::is_dance_only)
                        && !matches_type(pack, "keyboard")
                }
                // The doubles view builds its own two columns; the single
                // list is not what it shows.
                Tab::Doubles => false,
                // The beginner list is the walk's own answer, in its own
                // order, so it is not filtered out of the catalogue here.
                Tab::Beginner => false,
                // Built once per catalogue and answered above.
                Tab::Keyboard | Tab::Stamina | Tab::AllAround => false,
                // A year is a view rather than a filter tab, so it ignores
                // whichever of pad/keyboard was last selected -- but it keeps
                // the pad rule, because that is what the view is for.
                Tab::Years => {
                    let Some(added) = pack_details.and_then(PackDetails::year) else {
                        return false;
                    };
                    let in_slice = match year {
                        Some(wanted) => added == wanted,
                        None => added < floor,
                    };
                    in_slice
                        && pack_details.is_none_or(PackDetails::is_dance_only)
                        && !matches_type(pack, "keyboard")
                }
                // The library grid builds itself from the song cache rather
                // than from the catalogue, so the single list is not what
                // this tab shows. Nor is it the rip stage's.
                Tab::Installed | Tab::Rip => false,
            }
        });
    }

    // No sort here. A search is already in its own relevance order, and every
    // tab that reaches this point with rows in it has been answered in order
    // above.
    state.results = results;

    let restored = keep_id.and_then(|id| {
        state
            .results
            .iter()
            .position(|index| catalog[*index].id == id)
    });
    state.cursor = restored.unwrap_or(0);
    clamp_cursor(state);
}

pub(super) fn matches_type(pack: &PackInfo, wanted: &str) -> bool {
    pack.pack_type
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(wanted))
}

pub(super) fn matches_substyle(pack: &PackInfo, wanted: &str) -> bool {
    pack.substyle
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(wanted))
}

pub(in crate::screens::content_browser) fn clamp_cursor(state: &mut State) {
    let last = state.results.len();
    if last == 0 {
        state.cursor = 0;
        return;
    }
    state.cursor = state.cursor.min(last - 1);
}

/// Rows the list has. The "more" mark is not one of them.
pub(in crate::screens::content_browser) fn row_count(state: &State) -> usize {
    state.results.len()
}

/// The banners this view wants right now.
///
/// Returned rather than requested from here because the theme has no network.
/// The service ignores anything already fetched, queued or failed, so this can
/// be called every frame and stay honest about what is visible.
pub fn wanted_banners(state: &State) -> Vec<(u64, String)> {
    /// Rows above and below the window to fetch ahead, so paging does not
    /// start from nothing.
    const LOOKAHEAD: usize = lo::ROWS;

    let mut out = Vec::new();
    let mut want = |state: &State, index: usize| {
        let Some(pack) = state.snapshot.catalog.get(index) else {
            return;
        };
        if let Some(url) = banner_url_for(state, pack.id) {
            out.push((pack.id, url.to_owned()));
        }
    };

    // The grid is the first thing anyone sees, so its artwork is asked for
    // whether or not the grid is currently showing.
    for &index in &state.featured {
        want(state, index);
    }

    let start = window_start(state).saturating_sub(LOOKAHEAD);
    let end = (window_start(state) + visible_rows() + LOOKAHEAD).min(state.results.len());
    for &index in state.results.get(start..end).unwrap_or_default() {
        want(state, index);
    }

    // Both doubles columns, since both are on screen at once.
    for column in 0..2 {
        let list = doubles_column(state, column);
        let first = state.doubles_window[column].saturating_sub(2);
        let last = (state.doubles_window[column] + lo::DBL_ROWS + 2).min(list.len());
        for &index in list.get(first..last).unwrap_or_default() {
            want(state, index);
        }
    }

    // The open detail page's song jackets, which are not pack banners at all
    // but go through the same fetcher.
    if state.zone == Zone::Detail
        && let Some(page) = state.page.page.as_ref()
    {
        let last = (state.song_window + lo::SONG_ROWS + 2).min(page.songs.len());
        for song in page.songs.get(state.song_window..last).unwrap_or_default() {
            if let Some(url) = song.image_url.as_deref() {
                out.push((song_art_key(url), url.to_owned()));
            }
        }
    }

    // The rip's cards, by the same song-art keys, while the stage is open.
    if rip_showing(state) {
        super::rip::wanted_art(&state.rip, &mut out);
    }
    out
}

/// Texture key for a pack's banner. Must match the shell's own derivation --
/// they are the two halves of one name.
pub(in crate::screens::content_browser) fn banner_key(pack_id: u64) -> String {
    format!("smo-banner/{pack_id}")
}

/// Whether this artwork is never arriving, as opposed to not having arrived.
///
/// The two look identical to a row, and drawing the same wheel for both means
/// a pack whose banner 404s spins for as long as the screen is open.
pub(in crate::screens::content_browser) fn banner_is_lost(state: &State, key: u64) -> bool {
    state.banner_failed.contains(&key)
}

/// Whether anything has told us where this pack's banner is.
///
/// A spinner is a promise that something is coming. Nothing is coming for a
/// pack no service has given a URL for, so the row must say "no picture"
/// rather than turn a wheel until the screen closes.
///
/// A lookup in flight is something coming too, so its row spins rather than
/// flashing "no picture" for the second the answer takes.
pub(in crate::screens::content_browser) fn banner_expected(state: &State, pack_id: u64) -> bool {
    banner_url_for(state, pack_id).is_some()
        || state.describe.pending.contains(&pack_id)
        || (query_unsettled(state) && !banner_known(state, pack_id))
}

/// Whether the reader is still typing. The list is then the catalogue's own
/// name matches for a query about to change -- not rows worth asking the site
/// about, one lookup per keystroke.
pub(super) fn query_unsettled(state: &State) -> bool {
    !state.query.is_empty() && state.query_idle < SEARCH_DEBOUNCE
}

/// Whether this pack has a banner to show.
pub(in crate::screens::content_browser) fn has_banner(state: &State, pack_id: u64) -> bool {
    banner_url_for(state, pack_id).is_some()
}

/// Whether anything has said whether this pack has a banner, either way.
pub(super) fn banner_known(state: &State, pack_id: u64) -> bool {
    has_banner(state, pack_id)
        || state.details.by_id.contains_key(&pack_id)
        || state.describe.answered(pack_id)
}

/// The packs on screen that nothing has described, for the describe service
/// to look up: the list window, the curated doubles column whole, and the
/// focused pack. Bounded by what is visible, never by the catalogue, and
/// empty -- no allocation at all -- once everything showing is known.
pub fn wanted_descriptions(state: &State) -> Vec<(u64, &str)> {
    let mut out: Vec<(u64, &str)> = Vec::new();
    if state.snapshot.catalog.is_empty() || installed_showing(state) || query_unsettled(state) {
        return out;
    }
    if doubles_showing(state) {
        for pack in doubles_unknown(state) {
            want(state, &mut out, pack);
        }
        let list = doubles_column(state, 1);
        let first = state.doubles_window[1];
        let last = (first + lo::DBL_ROWS).min(list.len());
        for index in list.get(first..last).unwrap_or_default() {
            if let Some(pack) = state.snapshot.catalog.get(*index) {
                want(state, &mut out, pack);
            }
        }
    } else {
        let start = window_start(state);
        let end = (start + visible_rows()).min(state.results.len());
        for index in state.results.get(start..end).unwrap_or_default() {
            if let Some(pack) = state.snapshot.catalog.get(*index) {
                want(state, &mut out, pack);
            }
        }
    }
    if let Some(pack) = focused_pack(state) {
        want(state, &mut out, pack);
    }
    out
}

/// Add a pack to the lookups, once, if nothing has described it.
pub(super) fn want<'a>(state: &State, out: &mut Vec<(u64, &'a str)>, pack: &'a PackInfo) {
    if !banner_known(state, pack.id) && !out.iter().any(|(id, _)| *id == pack.id) {
        out.push((pack.id, pack.name.as_str()));
    }
}

/// The substyle set the open tab needs described whole, if any.
pub fn wanted_view(state: &State) -> Option<View> {
    if !state.query.is_empty() {
        return None;
    }
    tab(state).describe_view()
}

/// Where this pack's banner is, from whichever service knows.
///
/// One place, so the row that draws it and the list that asks for it can
/// never disagree about whether a picture is coming. In order: the featured
/// card's small ranking art, the catalogue's own, then the ranking's art for
/// any pack it ranks.
pub(in crate::screens::content_browser) fn banner_url_for(state: &State, pack_id: u64) -> Option<&str> {
    state
        .popular_banner
        .get(&pack_id)
        .map(String::as_str)
        .or_else(|| {
            state
                .details
                .by_id
                .get(&pack_id)
                .and_then(|details| details.banner_url.as_deref())
        })
        .or_else(|| {
            state
                .describe
                .get(pack_id)
                .and_then(|details| details.banner_url.as_deref())
        })
        .or_else(|| {
            // The open pack's own page names its banner too.
            (state.page.pack_id == pack_id)
                .then(|| state.page.page.as_deref())
                .flatten()
                .and_then(|page| page.banner_url.as_deref())
        })
        .or_else(|| state.popular_art.get(&pack_id).map(String::as_str))
}

/// A cache key for one song's jacket.
///
/// Song art has no id of its own, only a URL, so the URL is hashed. The top
/// bit is set to keep the result out of the pack-id key space: pack ids are
/// small integers, so nothing there can collide with a key from this half.
pub(in crate::screens::content_browser) fn song_art_key(url: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    hasher.finish() | (1 << 63)
}

/// Whether itgdb files this pack under its doubles category, as opposed to it
/// merely containing a doubles chart.
pub(in crate::screens::content_browser) fn is_dedicated_doubles(state: &State, pack: &PackInfo) -> bool {
    state.itgdb.is_dedicated(pack.name.as_str())
}

pub(in crate::screens::content_browser) fn is_installed(state: &State, pack: &PackInfo) -> bool {
    // The library is tens of packs where the catalogue is thousands, so this
    // is the cheap direction to scan -- but the name is lowercased once per
    // call rather than once per library entry.
    let lower = pack.name.to_lowercase();
    state.installed.iter().any(|entry| entry.lower == lower)
}

/// The install queue's view of one pack, if it is in it.
pub(in crate::screens::content_browser) fn install_for<'a>(
    state: &'a State,
    pack: &PackInfo,
) -> Option<&'a deadsync_online::stepmaniaonline::InstallSnapshot> {
    state
        .snapshot
        .installs
        .iter()
        .find(|install| install.pack_id == pack.id)
}
