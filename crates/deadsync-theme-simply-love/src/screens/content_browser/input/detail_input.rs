use super::*;

// --- the detail page ----------------------------------------------------------

pub(super) fn press_detail(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn picked_song(state: &State) -> Option<&deadsync_online::pack_page::SongRow> {
    state
        .page
        .page
        .as_ref()
        .and_then(|page| page.songs.get(state.song_pick))
}

/// The picked song's title, and the artist a request for it carries.
pub(super) fn picked_names(state: &State) -> Option<(&str, &str)> {
    let page = state.page.page.as_ref()?;
    let song = page.songs.get(state.song_pick)?;
    Some((
        song.title.as_str(),
        preview::request_artist(&page.songs, song),
    ))
}

/// The charts an earlier preview of the picked song turned up.
pub(super) fn known_charts(
    state: &State,
) -> Option<std::sync::Arc<[deadsync_online::smo_songs::PreviewChart]>> {
    let pack_id = focused_pack(state)?.id;
    let (title, artist) = picked_names(state)?;
    deadsync_online::smo_songs::runtime_known_charts(pack_id, title, artist)
}

/// The pack's download, as its button would start it -- and nothing while the
/// button says the pack is here or on its way.
pub(super) fn pack_download(state: &State) -> Outcome {
    match focused_pack(state) {
        Some(pack) if super::detail::download_label(state, pack).1 => Outcome::Download(pack.id),
        _ => Outcome::Invalid,
    }
}

/// Preview the picked song, on a difficulty chosen ahead of time if any.
pub(super) fn start_preview(state: &mut State, want: Option<preview::Want>) -> bool {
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
pub(super) fn press_song_menu(state: &mut State, action: VirtualAction) -> Outcome {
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
pub(super) fn move_song(state: &mut State, delta: isize) -> Outcome {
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

pub(super) const fn nav_delta(action: VirtualAction) -> Option<isize> {
    match action {
        VirtualAction::p1_up | VirtualAction::p1_menu_up => Some(-1),
        VirtualAction::p2_up | VirtualAction::p2_menu_up => Some(-1),
        VirtualAction::p1_down | VirtualAction::p1_menu_down => Some(1),
        VirtualAction::p2_down | VirtualAction::p2_menu_down => Some(1),
        _ => None,
    }
}

pub(super) const fn tab_delta(action: VirtualAction) -> Option<isize> {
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
pub(in crate::screens::content_browser) fn repeat_nav_hold(state: &mut State, dt: f32) {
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

