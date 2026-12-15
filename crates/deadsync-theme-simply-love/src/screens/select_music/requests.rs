//! Requestline in Select Music: the page's queue as a wheel view, and the
//! Requestline... menu that reaches it.
//!
//! The queue is shown through the playlist sort under a reserved id, built in
//! memory from the shell's view. Nothing is written to the profile's
//! playlists, and it is not listed under Playlists...

use super::{
    MusicWheelEntry, State, WheelSortMode, apply_wheel_sort, build_playlist_song_lookup,
    focus_song_from_search, focus_wheel_index, select_music_menu, set_steps_index_for_side,
};
use crate::screens::components::select_music::request_chip::RequestChip;
use crate::screens::components::shared::requestline_style;
use crate::views::SelectMusicRequestlineView;
use deadlib_present::actors::TextContent;
use deadsync_chart::SongData;
use deadsync_online::requestline::{QueueEntry, Status};
use std::sync::Arc;

/// The playlist id the Requests view is applied under. Never a file name.
pub(super) const REQUESTS_PLAYLIST_ID: &str = "requestline:queue";

#[derive(Default)]
pub(super) struct Requests {
    view: Option<SelectMusicRequestlineView>,
    /// Queue positions the local library can play, in queue order. The
    /// Requests view lists their songs in the same order under its header.
    playable: Vec<(usize, Arc<SongData>)>,
    /// The Requests view: one header and the playable songs. Empty when none.
    pub(super) entries: Arc<[MusicWheelEntry]>,
    /// After a cancel, the id of the request to land on once the server's new
    /// queue arrives.
    focus_after_change: Option<String>,
    /// When new requests last came in (`session_elapsed`), for the footer
    /// chip's attention morph.
    new_at: Option<f32>,
}

pub(super) fn apply_view(state: &mut State, view: SelectMusicRequestlineView) {
    if view.new_requests {
        state.requests.new_at = Some(state.session_elapsed);
    }
    let queue_changed = state
        .requests
        .view
        .as_ref()
        .is_none_or(|old| queue_generation(old) != queue_generation(&view));
    // The request the wheel is on stays selected while it is still queued.
    let on = highlighted(state).map(|(index, _)| queue(state)[index].id.clone());
    state.requests.view = Some(view);
    if !queue_changed {
        return;
    }
    let focus = state.requests.focus_after_change.take().or(on);
    if !rebuild(state) || !showing(state) {
        return;
    }
    if state.requests.entries.is_empty() {
        back_to_library(state);
        return;
    }
    apply_wheel_sort(state, WheelSortMode::Playlist);
    let at = focus.and_then(|id| {
        let queue = queue(state);
        state
            .requests
            .playable
            .iter()
            .position(|(index, _)| queue[*index].id == id)
    });
    if let Some(at) = at {
        focus_playable(state, at);
    }
}

/// Moves Requestline's view to a rebuilt screen, resolved against the new
/// screen's catalog.
pub(super) fn carry_over(old: &mut State, new: &mut State) {
    let old = std::mem::take(&mut old.requests);
    new.requests.view = old.view;
    new.requests.new_at = old.new_at;
    rebuild(new);
}

fn queue_generation(view: &SelectMusicRequestlineView) -> Option<u64> {
    view.queue.as_ref().map(|queue| queue.generation)
}

/// Nothing left to play: back to the wheel's usual sort, on the last song
/// played.
fn back_to_library(state: &mut State) {
    state.active_playlist_id = None;
    let sort = WheelSortMode::from(state.policy.interaction.initial_sort);
    apply_wheel_sort(state, sort);
    if let Some(song) = last_played_song(state) {
        focus_song_from_search(state, &song);
    }
}

/// The last played song as Select Music was given it on entry.
fn last_played_song(state: &State) -> Option<Arc<SongData>> {
    let path = state.last_played.song_music_path.as_deref()?;
    state.group_entries.iter().find_map(|entry| match entry {
        MusicWheelEntry::Song(song)
            if song
                .music_path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy() == path) =>
        {
            Some(Arc::clone(song))
        }
        _ => None,
    })
}

/// The request the wheel is on, as (its place in the queue, its place among
/// the playable ones), when the Requests view is showing. Found by wheel
/// position, so two requests for one song stay apart.
fn highlighted(state: &State) -> Option<(usize, usize)> {
    if !showing(state) {
        return None;
    }
    let MusicWheelEntry::Song(song) = state.entries.get(state.selected_index)? else {
        return None;
    };
    let at = state.entries[..state.selected_index]
        .iter()
        .filter(|entry| matches!(entry, MusicWheelEntry::Song(_)))
        .count();
    let (index, playable) = state.requests.playable.get(at)?;
    Arc::ptr_eq(playable, song).then_some((*index, at))
}

/// Put the wheel on the playable request at `at`.
fn focus_playable(state: &mut State, at: usize) {
    let index = state
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches!(entry, MusicWheelEntry::Song(_)))
        .nth(at)
        .map(|(index, _)| index);
    if let Some(index) = index {
        focus_wheel_index(state, index);
    } else if let Some((_, song)) = state.requests.playable.get(at) {
        // The header is collapsed: open it on the song.
        let song = Arc::clone(song);
        focus_song_from_search(state, &song);
    }
}

/// Cancel the highlighted request: it leaves the queue unplayed.
pub(super) fn cancel_highlighted(state: &mut State) -> Option<String> {
    let (index, at) = highlighted(state)?;
    let queue = queue(state);
    let playable = &state.requests.playable;
    // Land on the playable request after it, else the one before.
    let neighbour = playable
        .get(at + 1)
        .or_else(|| at.checked_sub(1).and_then(|before| playable.get(before)))
        .map(|(next, _)| queue[*next].id.clone());
    let id = queue[index].id.clone();
    state.requests.focus_after_change = neighbour;
    Some(id)
}

/// The footer's pending-requests chip while the game is linked and requests
/// are open.
pub(super) fn chip(state: &State) -> Option<RequestChip> {
    let view = state.requests.view.as_ref().filter(|view| view.enabled)?;
    if linked(state) != Some(true) {
        return None;
    }
    Some(RequestChip {
        side: view.side,
        count: queue(state).len(),
        icon: requestline_style::chip_icon(view.visual),
        since_new: state.requests.new_at.map(|at| state.session_elapsed - at),
    })
}

fn queue(state: &State) -> &[QueueEntry] {
    state
        .requests
        .view
        .as_ref()
        .and_then(|view| view.queue.as_deref())
        .map_or(&[], |queue| queue.entries.as_slice())
}

fn linked(state: &State) -> Option<bool> {
    match state.requests.view.as_ref().map(|view| &view.status) {
        Some(Status::Linked { requests_open, .. }) => Some(*requests_open),
        _ => None,
    }
}

/// Resolve the queue against the library and rebuild the Requests view.
/// `false` when the playable songs are the ones already shown.
fn rebuild(state: &mut State) -> bool {
    let playable: Vec<(usize, Arc<SongData>)> = if queue(state).is_empty() {
        Vec::new()
    } else {
        if state.song_lookup.is_none() {
            // Playlists resolve against the grouped catalog; so do requests.
            state.song_lookup = Some(build_playlist_song_lookup(
                &state.group_entries,
                &state.song_scan_roots,
            ));
        }
        let Some(lookup) = state.song_lookup.as_ref() else {
            return false;
        };
        let mut normalized = String::new();
        queue(state)
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                deadsync_simfile::playlist::find_song(lookup, &entry.song_id, &mut normalized)
                    .map(|song| (index, song))
            })
            .collect()
    };
    let same_songs = playable.len() == state.requests.playable.len()
        && playable
            .iter()
            .zip(&state.requests.playable)
            .all(|((_, new), (_, old))| Arc::ptr_eq(new, old));
    state.requests.playable = playable;
    if same_songs {
        return false;
    }
    let playable = &state.requests.playable;
    state.requests.entries = if playable.is_empty() {
        Arc::from([])
    } else {
        let mut entries = Vec::with_capacity(playable.len() + 1);
        entries.push(MusicWheelEntry::PackHeader {
            name: crate::i18n::tr("SelectMusicMenu", "RequestsHeader"),
            original_index: 0,
            banner_path: None,
            song_count: playable.len(),
            pack_key: None,
            parent_series: None,
        });
        entries.extend(
            playable
                .iter()
                .map(|(_, song)| MusicWheelEntry::Song(Arc::clone(song))),
        );
        entries.into()
    };
    true
}

pub(super) fn showing(state: &State) -> bool {
    state.sort_mode == WheelSortMode::Playlist
        && state.active_playlist_id.as_deref() == Some(REQUESTS_PLAYLIST_ID)
}

/// The Requests view's entries for the playlist sort, or `None` when there is
/// nothing playable (the sort then falls back to Group).
pub(super) fn playlist_entries(state: &State) -> Option<Arc<[MusicWheelEntry]>> {
    (!state.requests.entries.is_empty()).then(|| Arc::clone(&state.requests.entries))
}

/// Show the Requests view on the first request this library can play, with
/// its chart selected when the viewer picked one.
pub(super) fn play_next(state: &mut State) -> bool {
    let Some((index, song)) = state.requests.playable.first() else {
        return false;
    };
    let Some(side) = state.requests.view.as_ref().map(|view| view.side) else {
        return false;
    };
    let play_style = state.session.play_style;
    let steps = queue(state)[*index]
        .chart
        .as_ref()
        .and_then(|chart| song.steps_index_for_chart_hash(play_style.chart_type(), &chart.hash));

    state.active_playlist_id = Some(REQUESTS_PLAYLIST_ID.to_owned());
    apply_wheel_sort(state, WheelSortMode::Playlist);
    if !showing(state) {
        return false;
    }
    focus_playable(state, 0);
    // As a difficulty change by the requests profile's player would.
    if let Some(steps) = steps {
        set_steps_index_for_side(state, play_style, side, steps);
        state.step_artist_cycle_base = state.session_elapsed;
    }
    true
}

/// The requests switch's new value: the opposite of what the page says now.
pub(super) fn toggled_open(state: &State) -> Option<bool> {
    linked(state).map(|open| !open)
}

/// Cancel for the request the wheel is on.
fn highlighted_item(state: &State) -> Option<select_music_menu::Item> {
    let (index, _) = highlighted(state)?;
    linked(state)?;
    let entry = &queue(state)[index];
    Some(select_music_menu::Item {
        top_label: TextContent::Static("Cancel Request"),
        bottom_label: TextContent::Shared(crate::i18n::tr_fmt(
            "SelectMusicMenu",
            "RequestTitleFor",
            &[
                ("title", entry.title.as_str()),
                ("name", entry.name.as_str()),
            ],
        )),
        action: select_music_menu::Action::CancelRequest,
    })
}

/// The Requestline... category's items, or `None` when Requestline is off.
pub(super) fn menu_items(state: &State) -> Option<Vec<select_music_menu::Item>> {
    use select_music_menu::{Action, ITEM_CLOSE_REQUESTS, ITEM_OPEN_REQUESTS, Item};
    let view = state.requests.view.as_ref().filter(|view| view.enabled)?;
    let Some(open) = linked(state) else {
        // Not connected: say why, and offer nothing to do.
        return Some(vec![Item {
            top_label: TextContent::Static("Requestline"),
            bottom_label: TextContent::Shared(
                crate::screens::components::shared::requestline_style::status_label(&view.status),
            ),
            action: Action::RequestlineStatus,
        }]);
    };

    let queue = queue(state);
    let count = queue.len().to_string();
    let next = state
        .requests
        .playable
        .first()
        .map(|(index, _)| &queue[*index]);
    let queue_item = Item {
        top_label: TextContent::Shared(crate::i18n::tr_fmt(
            "SelectMusicMenu",
            "RequestQueue",
            &[("count", &count)],
        )),
        bottom_label: match next {
            Some(entry) => TextContent::Shared(crate::i18n::tr_fmt(
                "SelectMusicMenu",
                "NextRequest",
                &[
                    ("title", entry.title.as_str()),
                    ("name", entry.name.as_str()),
                ],
            )),
            None if queue.is_empty() => TextContent::Static("Queue is empty"),
            None => TextContent::Static("None of these are in your library"),
        },
        action: Action::PlayNextRequest,
    };
    // How things stand, and under it what pressing it does.
    let switch_item = if open {
        ITEM_CLOSE_REQUESTS
    } else {
        ITEM_OPEN_REQUESTS
    };
    let mut items = Vec::with_capacity(3);
    items.push(queue_item);
    items.extend(highlighted_item(state));
    items.push(switch_item);
    Some(items)
}
