use super::*;
use crate::screens::content_browser::state;
use deadsync_online::pack_page::{PackPage, PagePhase, PageSnapshot, SongRow};
use deadsync_online::stepmaniaonline::{CatalogPhase, PackInfo, Snapshot};
use preview::SongRequest;

/// A pack's page open on its song list.
fn detail_page(titles: &[&str]) -> State {
    let mut state = state::init();
    state.snapshot = std::sync::Arc::new(Snapshot {
        phase: CatalogPhase::Ready,
        catalog: std::sync::Arc::from(vec![PackInfo::new(
            7,
            "Some Pack".to_owned(),
            titles.len() as u32,
            1,
            None,
            None,
            None,
            None,
        )]),
        revision: 1,
        message: None,
        installs: Vec::new(),
    });
    state.results = vec![0];
    state.zone = Zone::Detail;
    state.page = std::sync::Arc::new(PageSnapshot {
        phase: PagePhase::Ready,
        pack_id: 7,
        page: Some(std::sync::Arc::new(PackPage {
            songs: titles
                .iter()
                .map(|title| SongRow {
                    title: (*title).to_owned(),
                    artist: format!("{title} Artist"),
                    ..SongRow::default()
                })
                .collect(),
            ..PackPage::default()
        })),
        message: None,
        revision: 1,
    });
    state
}

/// SELECT previews the song under the cursor; SELECT again stops it.
#[test]
fn select_previews_a_song_and_stops_it() {
    let mut state = detail_page(&["Song A", "Song B"]);
    state.song_pick = 1;
    assert_eq!(press(&mut state, SELECT), Outcome::Opened);
    assert_eq!(
        state.pending_songs,
        vec![SongRequest::Preview {
            pack_id: 7,
            title: "Song B".to_owned(),
            // a title the page lists once goes without its artist
            artist: String::new(),
        }]
    );
    assert!(preview::busy(&state));

    assert_eq!(press(&mut state, SELECT), Outcome::Closed);
    assert_eq!(state.pending_songs.last(), Some(&SongRequest::StopPreview));
    assert!(!preview::busy(&state), "fading out");

    // BACK stops a preview and leaves the page with it.
    let mut leaving = detail_page(&["Song A"]);
    assert_eq!(press(&mut leaving, SELECT), Outcome::Opened);
    assert_eq!(press(&mut leaving, BACK), Outcome::Closed);
    assert_eq!(leaving.zone, Zone::List);
    assert!(!preview::busy(&leaving));
}

/// START asks what to do with the song: preview it, get just it, or get
/// the whole pack.
#[test]
fn start_on_a_song_asks_listen_or_download() {
    let mut state = detail_page(&["Song A"]);
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert!(state.song_menu.is_some());
    assert_eq!(
        press(&mut state, DOWN),
        Outcome::Invalid,
        "no charts known yet"
    );

    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(press(&mut state, START), Outcome::Confirm, "get this song");
    assert!(state.song_menu.is_none());
    assert_eq!(
        state.pending_songs,
        vec![SongRequest::GetSong {
            pack_id: 7,
            title: "Song A".to_owned(),
            artist: String::new(),
            // the site says nothing about this pack's sync, so ITG
            itg_sync: true,
        }]
    );

    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert_eq!(press(&mut state, LEFT), Outcome::Moved, "wraps to the pack");
    assert_eq!(press(&mut state, START), Outcome::Download(7));

    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert!(state.song_menu.is_none());
    assert_eq!(state.zone, Zone::Detail, "the menu closes, the page stays");

    // A pack already in the library is not downloaded again from the
    // menu, any more than from its button.
    state.installed = vec![state::InstalledPack {
        name: "Some Pack".to_owned(),
        lower: "some pack".to_owned(),
        songs: 1,
        sync: SyncPref::Default,
        banner: None,
    }];
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert_eq!(press(&mut state, LEFT), Outcome::Moved);
    assert_eq!(press(&mut state, START), Outcome::Invalid);
}

/// A title the page lists twice is asked for with its artist, so the
/// pack's simfiles can tell the two apart.
#[test]
fn a_repeated_title_is_asked_for_with_its_artist() {
    let mut state = detail_page(&["Intro", "Intro", "Outro"]);
    let mut songs = state.page.page.as_ref().expect("page").songs.clone();
    songs[1].artist = "Someone Else".to_owned();
    state.page = std::sync::Arc::new(PageSnapshot {
        phase: PagePhase::Ready,
        pack_id: 7,
        page: Some(std::sync::Arc::new(PackPage {
            songs,
            ..PackPage::default()
        })),
        message: None,
        revision: 2,
    });
    state.song_pick = 1;
    assert_eq!(press(&mut state, SELECT), Outcome::Opened);
    assert_eq!(
        state.pending_songs,
        vec![SongRequest::Preview {
            pack_id: 7,
            title: "Intro".to_owned(),
            artist: "Someone Else".to_owned(),
        }]
    );
}

/// UP off the first song is the pack's download button, as the original's
/// is: START there downloads the pack, DOWN comes back to the songs, and
/// the song-list keys do nothing while it has the cursor.
#[test]
fn up_from_the_first_song_reaches_the_download_button() {
    let mut state = detail_page(&["Song A", "Song B"]);
    state.song_pick = 1;
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert!(!state.detail_on_button, "a song above first");
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert!(state.detail_on_button);
    assert_eq!(press(&mut state, UP), Outcome::Invalid, "nothing above it");
    assert_eq!(press(&mut state, LEFT), Outcome::Invalid);
    assert_eq!(press(&mut state, SELECT), Outcome::Invalid);
    assert!(state.pending_songs.is_empty(), "no preview from the button");
    assert_eq!(press(&mut state, START), Outcome::Download(7));
    assert!(state.song_menu.is_none(), "the button does one thing");

    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert!(!state.detail_on_button);
    assert_eq!(state.song_pick, 0, "back on the first song");
    assert_eq!(press(&mut state, START), Outcome::Opened, "the song menu");

    // A pack already here is not downloaded again from it.
    let mut installed = detail_page(&["Song A"]);
    installed.installed = vec![state::InstalledPack {
        name: "Some Pack".to_owned(),
        lower: "some pack".to_owned(),
        songs: 1,
        sync: deadsync_chart::song::SyncPref::Default,
        banner: None,
    }];
    assert_eq!(press(&mut installed, UP), Outcome::Moved);
    assert_eq!(press(&mut installed, START), Outcome::Invalid);

    // Leaving the page puts the cursor back on the songs for the next one.
    assert_eq!(press(&mut installed, BACK), Outcome::Closed);
    assert!(!installed.detail_on_button);
}

/// What the last preview came to goes with the page, as the original's
/// Snd.Stop(true) takes its message -- not on to the next pack opened.
#[test]
fn back_takes_the_last_previews_message_with_it() {
    let mut state = detail_page(&["Song A"]);
    state.preview_message = Some("no sample for this song".to_owned());
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(state.preview_message, None);
}

/// While the sample is still on its way the window shows no chart yet,
/// so UP/DOWN move the song highlight, as the original's do.
#[test]
fn up_and_down_move_the_songs_while_a_sample_loads() {
    let mut state = detail_page(&["Song A", "Song B"]);
    assert_eq!(press(&mut state, SELECT), Outcome::Opened);
    state.pending_songs.clear();
    state.song_preview = std::sync::Arc::new(deadsync_online::smo_songs::PreviewSnapshot {
        phase: deadsync_online::smo_songs::PreviewPhase::Loading,
        pack_id: 7,
        title: "Song A".to_owned(),
        charts: std::sync::Arc::from(vec![
            deadsync_online::smo_songs::PreviewChart {
                doubles: false,
                difficulty: "Easy".to_owned(),
                meter: 3,
                lanes: 4,
                notes: std::sync::Arc::from(Vec::new()),
                holds: std::sync::Arc::from(Vec::new()),
            },
            deadsync_online::smo_songs::PreviewChart {
                doubles: false,
                difficulty: "Hard".to_owned(),
                meter: 9,
                lanes: 4,
                notes: std::sync::Arc::from(Vec::new()),
                holds: std::sync::Arc::from(Vec::new()),
            },
        ]),
        ..Default::default()
    });
    preview::sync(&mut state);
    assert!(preview::busy(&state));
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(state.song_pick, 1, "the highlight moved");
    assert_eq!(
        state.preview.as_ref().map(|p| p.title.as_str()),
        Some("Song A"),
        "and the sample is still the one asked for"
    );
}

/// A song already asked for this session is refused before the request
/// goes out, with the invalid sound and the reason in the header; a
/// request that goes out is watched whichever row the cursor moves to.
#[test]
fn a_song_already_on_its_way_is_refused_as_the_original_refuses_it() {
    use deadsync_online::smo_songs::{SongInstall, SongInstallPhase, SongInstallsSnapshot};
    let mut state = detail_page(&["Song A", "Song B"]);
    state.song_installs = std::sync::Arc::new(SongInstallsSnapshot {
        installs: std::sync::Arc::from(vec![SongInstall {
            pack_id: 7,
            title: "Song A".to_owned(),
            artist: String::new(),
            group: deadsync_online::smo_songs::SINGLES_GROUP.to_owned(),
            phase: SongInstallPhase::Downloading,
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
        }]),
        revision: 1,
    });
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(press(&mut state, START), Outcome::Invalid);
    assert!(state.pending_songs.is_empty(), "nothing went out");
    assert_eq!(
        state.preview_message.as_deref(),
        Some("that song is already on its way")
    );
    assert_eq!(state.watched_song, None);

    state.song_pick = 1;
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(press(&mut state, START), Outcome::Confirm);
    assert_eq!(
        state.watched_song,
        Some((7, "Song B".to_owned(), String::new()))
    );
    assert_eq!(state.preview_message, None);
}

/// Enter on a search result is START, so it opens the pack; before the
/// reader is on the results it puts them there.
#[test]
fn enter_opens_a_search_result_rather_than_being_swallowed() {
    let mut state = browsing(3);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    state.query = "rosewood".to_owned();
    state.zone = Zone::Tabs;
    assert!(key(&mut state, KeyCode::Enter));
    assert_eq!(state.zone, Zone::List, "on the results");

    state.cursor = 2;
    assert!(!key(&mut state, KeyCode::Enter), "left for START");
    assert_eq!(state.cursor, 2, "and not thrown back to the top");

    // Enter bound to START, as it is out of the box, is START: down into
    // the results the same way, and open from them.
    let mut keyboard = Keyboard::new(&[(START, KeyCode::Enter)]);
    state.zone = Zone::Tabs;
    assert!(!keyboard.down(&mut state, KeyCode::Enter));
    assert_eq!(state.zone, Zone::List, "START went down into them");
}

/// A pack opened from a search is read, not typed into: Escape and
/// Backspace leave the query alone, so BACK returns to the same results.
#[test]
fn a_pack_opened_from_search_keeps_the_search() {
    let mut state = browsing(3);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    state.query = "rosewood".to_owned();
    state.zone = Zone::Detail;
    for code in [KeyCode::Escape, KeyCode::Backspace, KeyCode::PageDown] {
        assert!(
            !key(&mut state, code),
            "{code:?} is the page's, not the search box's"
        );
    }
    assert_eq!(state.query, "rosewood");
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(state.zone, Zone::List);
    assert_eq!(state.query, "rosewood", "back on the same search");
    assert_eq!(state.results.len(), 3);
}

/// Leaving after installs asks whether to reload songs; "Not yet" and
/// BACK leave without, "Reload songs" hands the folders over and waits.
#[test]
fn leaving_after_installs_asks_to_reload_songs() {
    let mut state = state::init();
    state.zone = Zone::Tabs;
    assert_eq!(press(&mut state, BACK), Outcome::Leave, "nothing installed");

    state.installed_dirs = vec![std::path::PathBuf::from("songs/New Pack")];
    assert_eq!(press(&mut state, BACK), Outcome::Closed, "asked first");
    assert!(state.reload_prompt.is_some());
    assert_eq!(
        press(&mut state, LEFT),
        Outcome::Invalid,
        "already on reload"
    );
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(press(&mut state, START), Outcome::Leave, "not yet");
    assert!(state.reload_prompt.is_none());
    assert_eq!(state.installed_dirs.len(), 1, "still owed for next time");

    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(press(&mut state, START), Outcome::Confirm, "reload songs");
    assert_eq!(state.pending_reload_dirs.len(), 1);
    assert_eq!(press(&mut state, BACK), Outcome::None, "waits for it");
    assert!(state.reload_prompt.is_some());
}

/// RIGHT on the last page asks for more and remembers it asked to turn
/// the page; any other press is the reader moving on.
#[test]
fn right_past_the_last_page_waits_to_turn_it() {
    let mut state = browsing(7);
    state.zone = Zone::List;
    state.can_load_more = true;
    assert_eq!(press(&mut state, RIGHT), Outcome::LoadMore);
    let turn = state.pending_turn.expect("a turn is waiting");
    assert_eq!(turn.page, 1);
    assert_eq!(state.cursor, 0, "not until the page exists");

    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert!(state.pending_turn.is_none(), "cancelled by moving");
}

fn browsing(results: usize) -> State {
    let mut base = state::init();
    base.results = (0..results).collect();
    base
}

const LEFT: VirtualAction = VirtualAction::p1_menu_left;
const RIGHT: VirtualAction = VirtualAction::p1_menu_right;
const UP: VirtualAction = VirtualAction::p1_menu_up;
const DOWN: VirtualAction = VirtualAction::p1_menu_down;
const BACK: VirtualAction = VirtualAction::p1_back;
const START: VirtualAction = VirtualAction::p1_start;
const SELECT: VirtualAction = VirtualAction::p1_select;

fn key_event(code: KeyCode) -> RawKeyboardEvent {
    RawKeyboardEvent {
        code,
        pressed: true,
        repeat: false,
        timestamp: std::time::Instant::now(),
        host_nanos: 0,
    }
}

/// LEFT and RIGHT page the list. They do not change tab and they do not
/// wrap: this is the single navigation rule the browser is most often
/// gotten wrong, because every other list in the theme moves by one.
#[test]
fn left_and_right_page_the_list_without_wrapping() {
    let mut state = browsing(20);
    state.zone = Zone::List;
    let tab_before = state.tab_index;

    assert_eq!(
        press(&mut state, LEFT),
        Outcome::Invalid,
        "already page one"
    );
    assert_eq!(state.cursor, 0);

    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(state.cursor, 7, "the top of page two");
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(state.cursor, 14);
    assert_eq!(press(&mut state, RIGHT), Outcome::Invalid, "last page");
    assert_eq!(press(&mut state, LEFT), Outcome::Moved);
    assert_eq!(state.cursor, 7);

    assert_eq!(state.tab_index, tab_before, "paging never changes the tab");
}

/// Down off the last pack of a list with more to find asks for the next
/// helping and stays put, rather than wrapping to row one -- and while a
/// helping is being gathered it does nothing at all.
#[test]
fn down_from_the_end_of_a_list_with_more_asks_for_it() {
    let mut state = browsing(7);
    state.zone = Zone::List;
    state.can_load_more = true;
    state.cursor = 6;

    assert_eq!(press(&mut state, DOWN), Outcome::LoadMore);
    assert_eq!(state.cursor, 6, "the cursor stays on the last pack");
    assert!(state.nav_hold.is_none(), "a held Down does not repeat it");
    assert_eq!(
        move_cursor(&mut state, 1),
        Outcome::None,
        "a repeat never wraps past it either"
    );

    // RIGHT on the last page is the same request, as the original's is.
    state.cursor = 2;
    assert_eq!(press(&mut state, RIGHT), Outcome::LoadMore);

    // While the details service is already fetching, neither does anything.
    state.details = std::sync::Arc::new(deadsync_online::smo_details::DetailsSnapshot {
        phase: deadsync_online::smo_details::DetailsPhase::Loading,
        ..deadsync_online::smo_details::DetailsSnapshot::default()
    });
    state.cursor = 6;
    assert_eq!(press(&mut state, DOWN), Outcome::None);
    assert_eq!(press(&mut state, RIGHT), Outcome::None);

    // An empty list that can find more is asked the same way: a helping
    // that turned up nothing is not the end of the list.
    let mut empty = browsing(0);
    empty.zone = Zone::List;
    empty.can_load_more = true;
    assert_eq!(press(&mut empty, DOWN), Outcome::LoadMore);
    assert_eq!(press(&mut empty, RIGHT), Outcome::LoadMore);
    assert_eq!(press(&mut empty, LEFT), Outcome::Invalid);

    // With nothing more to find, Down still wraps and Right is the end.
    let mut done = browsing(7);
    done.zone = Zone::List;
    done.cursor = 6;
    assert_eq!(press(&mut done, DOWN), Outcome::Moved);
    assert_eq!(done.cursor, 0);
    assert_eq!(press(&mut done, RIGHT), Outcome::Invalid);
}

/// Up off the top of the list reaches the strip above it, and BACK climbs
/// the same rung rather than leaving the browser.
#[test]
fn back_climbs_one_rung_at_a_time() {
    let mut state = browsing(20);
    state.zone = Zone::List;
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(state.zone, Zone::Tabs);
    assert_eq!(press(&mut state, BACK), Outcome::Leave, "and only then out");
}

#[test]
fn up_from_the_top_row_reaches_the_tabs() {
    let mut state = browsing(20);
    state.zone = Zone::List;
    state.cursor = 3;
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.cursor, 2, "still in the list");
    state.cursor = 0;
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.zone, Zone::Tabs);
}

/// The year strip picks on the move, does not wrap, and its ends report
/// themselves rather than silently doing nothing.
#[test]
fn the_year_strip_moves_without_wrapping() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Years).unwrap();
    state.zone = Zone::Years;

    assert_eq!(press(&mut state, LEFT), Outcome::Invalid, "at the newest");
    assert_eq!(state.year_slot, 0);
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(state.year_slot, 1);

    state.year_slot = lo::year_slots() - 1;
    assert_eq!(press(&mut state, RIGHT), Outcome::Invalid, "OLDER is last");

    // and the strip is a rung between the tabs and the rows
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.zone, Zone::Tabs);
    state.zone = Zone::Years;
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(state.zone, Zone::List);
    // back out of the rows lands on the strip, not on the tabs
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(state.zone, Zone::Years);
}

/// Deleting is the one act here that cannot be undone, so it is asked
/// about twice -- and while the question is up, nothing else moves.
#[test]
fn deleting_a_pack_is_asked_about_before_it_happens() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Installed).unwrap();
    state.installed = vec![
        state::InstalledPack {
            name: "Keepers".to_owned(),
            lower: "keepers".to_owned(),
            songs: 12,
            sync: SyncPref::Default,
            banner: None,
        },
        state::InstalledPack {
            name: "Goners".to_owned(),
            lower: "goners".to_owned(),
            songs: 3,
            sync: SyncPref::Default,
            banner: None,
        },
    ];
    state.zone = Zone::Installed;
    state.installed_cursor = 1;

    // SELECT asks; it does not delete
    assert_eq!(press(&mut state, SELECT), Outcome::Confirm);
    assert_eq!(state.removing.as_deref(), Some("Goners"));

    // and while it is asking, the cursor cannot wander onto another pack
    assert_eq!(press(&mut state, UP), Outcome::None);
    assert_eq!(press(&mut state, LEFT), Outcome::None);
    assert_eq!(state.installed_cursor, 1);

    // BACK answers no
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert!(state.removing.is_none());
    assert_eq!(state.zone, Zone::Installed, "and stays in the grid");

    // START answers yes, and names the pack the cursor was actually on
    assert_eq!(press(&mut state, SELECT), Outcome::Confirm);
    assert_eq!(
        press(&mut state, START),
        Outcome::Delete("Goners".to_owned())
    );
    assert!(state.removing.is_none(), "the question is answered once");
}

/// The Installed tab on a library of two packs, the cursor on the second.
fn library(sync: SyncPref) -> State {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Installed).unwrap();
    state.installed = vec![
        state::InstalledPack {
            name: "Other".to_owned(),
            lower: "other".to_owned(),
            songs: 4,
            sync: SyncPref::Default,
            banner: None,
        },
        state::InstalledPack {
            name: "Old Pack".to_owned(),
            lower: "old pack".to_owned(),
            songs: 20,
            sync,
            banner: None,
        },
    ];
    state.zone = Zone::Installed;
    state.installed_cursor = 1;
    state
}

/// START on the cursor's pack, with the shell's check of its folder
/// answered -- usable, or not.
fn open_sync(state: &mut State, usable: bool) -> Outcome {
    let outcome = press(state, START);
    assert_eq!(
        super::super::wanted_pack_check(state),
        Some("Old Pack".to_owned())
    );
    assert_eq!(super::super::wanted_pack_check(state), None, "asked once");
    // until it answers, nothing can be started
    assert_eq!(press(state, START), Outcome::Invalid);
    super::super::set_pack_check(
        state,
        "Old Pack",
        if usable {
            Ok(())
        } else {
            Err("'Old Pack' is in a read-only song folder".to_owned())
        },
    );
    outcome
}

/// START on a pack opens its sync: on the shift for a pack that says it
/// is ITG, on measuring otherwise. Pack.ini is a choice only while the
/// engine reads it.
#[test]
fn a_packs_sync_opens_on_what_it_needs() {
    let mut state = library(SyncPref::Itg);
    assert_eq!(open_sync(&mut state, true), Outcome::Confirm);
    let dialog = state.sync_dialog.clone().expect("open");
    assert_eq!(dialog.group, "Old Pack");
    assert_eq!(dialog.action, SyncAction::Shift);
    assert!(dialog.shift_to_null());
    assert_eq!(state.installed_cursor, 1, "the grid stays put");

    // two choices while Pack.ini Offsets is off
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(
        state.sync_dialog.as_ref().map(|d| d.action),
        Some(SyncAction::Measure)
    );
    assert_eq!(press(&mut state, UP), Outcome::Invalid);
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(press(&mut state, DOWN), Outcome::Invalid, "no Pack.ini row");
    assert_eq!(
        press(&mut state, LEFT),
        Outcome::Invalid,
        "nothing to toggle"
    );
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert!(state.sync_dialog.is_none());

    // a pack that declares nothing opens on measuring
    let mut state = library(SyncPref::Default);
    open_sync(&mut state, true);
    assert_eq!(
        state.sync_dialog.as_ref().map(|d| d.action),
        Some(SyncAction::Measure)
    );
    // and measuring is handed to the shell by name
    assert_eq!(
        press(&mut state, START),
        Outcome::Measure("Old Pack".to_owned())
    );
    assert!(state.sync_dialog.is_none());
}

/// The Pack.ini row records ITG or NULL, chosen with LEFT/RIGHT, and is
/// only there while the engine would act on it.
#[test]
fn pack_ini_is_offered_only_while_the_engine_reads_it() {
    let mut state = library(SyncPref::Default);
    state.pack_ini_offsets_on = true;
    open_sync(&mut state, true);
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    let record = state.sync_dialog.as_ref().map(|d| d.record);
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_ne!(state.sync_dialog.as_ref().map(|d| d.record), record);
    let itg = state.sync_dialog.as_ref().map(|d| d.record) == Some(SyncPref::Itg);
    assert_eq!(
        press(&mut state, START),
        Outcome::SetSync {
            group_name: "Old Pack".to_owned(),
            itg,
        }
    );
}

/// A shift asks once more, then waits for its panel to be drawn before it
/// is handed over -- once -- and stays up until the shell answers.
#[test]
fn a_shift_is_confirmed_shown_then_handed_over_once() {
    let mut state = library(SyncPref::Itg);
    open_sync(&mut state, true);
    assert_eq!(press(&mut state, START), Outcome::Confirm);
    assert_eq!(
        state.sync_dialog.as_ref().map(|d| d.step),
        Some(SyncStep::ConfirmShift)
    );
    // BACK steps back out of the confirm, not out of the dialog
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(
        state.sync_dialog.as_ref().map(|d| d.step),
        Some(SyncStep::Choose)
    );
    press(&mut state, START);
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert!(
        super::super::take_pack_shift(&mut state).is_none(),
        "not drawn yet"
    );
    assert_eq!(
        press(&mut state, BACK),
        Outcome::None,
        "nothing answers now"
    );

    state::update(&mut state, 0.016);
    state::update(&mut state, 0.016);
    assert_eq!(
        super::super::take_pack_shift(&mut state),
        Some(super::super::PackShift {
            group_name: "Old Pack".to_owned(),
            to_null: true,
        })
    );
    assert!(super::super::take_pack_shift(&mut state).is_none(), "once");

    super::super::finish_pack_sync(
        &mut state,
        "Old Pack",
        Some(SyncPref::Null),
        Ok("Old Pack: 20 songs moved from ITG to NULL".to_owned()),
    );
    assert!(state.sync_dialog.is_none());
    assert_eq!(
        state.installed[1].sync,
        SyncPref::Null,
        "the chip says so at once"
    );
    assert_eq!(state.installed[0].sync, SyncPref::Default);
    assert_eq!(
        state.remove_result.as_deref(),
        Some("Old Pack: 20 songs moved from ITG to NULL")
    );

    // recorded NULL now, so the same shift is never offered again: it is
    // the way back
    open_sync(&mut state, true);
    let dialog = state.sync_dialog.clone().expect("open");
    assert!(!dialog.shift_to_null());
}

/// A pack in a read-only or built-in folder can be looked at, not changed.
#[test]
fn a_read_only_pack_cannot_be_changed() {
    let mut state = library(SyncPref::Itg);
    open_sync(&mut state, false);
    assert_eq!(press(&mut state, START), Outcome::Invalid);
    assert_eq!(press(&mut state, UP), Outcome::Moved, "still browsable");
    assert_eq!(press(&mut state, START), Outcome::Invalid);
    assert!(state.sync_dialog.is_some());
}

/// Measuring a pack with no chart data says so instead
/// of opening an empty review.
#[test]
fn measuring_nothing_says_so() {
    let mut state = library(SyncPref::Default);
    let request =
        super::super::begin_pack_measure(&mut state, "Old Pack", &[], "dance-single", 2);
    assert!(request.is_none());
    assert!(!sync_dialog::overlay_visible(&state));
    assert_eq!(
        state.remove_result.as_deref(),
        Some("nothing in Old Pack to measure: no charts with note data")
    );
}

/// The grid says what happened, including when it only partly happened --
/// a song whose audio is still open does not go, and quietly showing one
/// fewer row would be a lie.
#[test]
fn a_delete_reports_what_it_actually_did() {
    let mut state = browsing(0);
    state.removing = Some("Goners".to_owned());

    state::finish_pack_deletion(&mut state, Ok(3));
    assert_eq!(
        state.remove_result.as_deref(),
        Some("deleted 3 song folders")
    );
    assert!(state.removing.is_none());

    state::finish_pack_deletion(&mut state, Ok(0));
    assert_eq!(state.remove_result.as_deref(), Some("nothing was deleted"));

    state::finish_pack_deletion(&mut state, Err("in use".to_owned()));
    assert_eq!(
        state.remove_result.as_deref(),
        Some("could not delete: in use")
    );
}

/// The library grid moves by absolute cells and carries between pages at
/// the ends of a column, rather than clamping.
#[test]
fn the_library_grid_carries_between_columns_and_pages() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Installed).unwrap();
    state.installed = (0..lo::INST_ROWS + 3)
        .map(|n| state::InstalledPack {
            name: format!("Pack {n}"),
            lower: format!("pack {n}"),
            songs: n,
            sync: SyncPref::Default,
            banner: None,
        })
        .collect();
    state.zone = Zone::Installed;

    // down the left column to its foot, then on to the next page
    state.installed_cursor = lo::INST_PER_COL - 1;
    assert_eq!(installed_cell(&state), (0, lo::INST_PER_COL - 1));
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(installed_page(&state), 1, "carried to page two");
    assert_eq!(installed_cell(&state), (0, 0));

    // and back up again
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(installed_page(&state), 0);
    assert_eq!(installed_cell(&state), (0, lo::INST_PER_COL - 1));

    // across to the right column, and off its edge is nothing
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(installed_cell(&state), (1, lo::INST_PER_COL - 1));
    assert_eq!(press(&mut state, RIGHT), Outcome::Invalid);

    // the top of a column climbs to the tabs
    state.installed_cursor = 0;
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.zone, Zone::Tabs);
}

/// The doubles view is a column picker with two lists under it, and the
/// rungs run the same way in both directions.
#[test]
fn the_doubles_columns_are_picked_before_they_are_entered() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Doubles).unwrap();
    state.doubles_left = vec![0, 1, 2];
    state.doubles_right = vec![3, 4];
    state.zone = Zone::DoublesPick;

    assert_eq!(
        press(&mut state, LEFT),
        Outcome::Invalid,
        "already leftmost"
    );
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(state.doubles_column, 1);
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(state.zone, Zone::DoublesRows);
    assert_eq!(doubles_cursor(&state), 0);

    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(doubles_cursor(&state), 1);
    assert_eq!(press(&mut state, DOWN), Outcome::Invalid, "end of column");

    // the top of a column climbs back to the picker, not to the tabs
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.zone, Zone::DoublesPick);
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.zone, Zone::Tabs);
}

/// An empty column can be looked at, not entered.
#[test]
fn an_empty_doubles_column_refuses_the_dive() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Doubles).unwrap();
    state.doubles_right = vec![1, 2];
    state.zone = Zone::DoublesPick;
    assert_eq!(press(&mut state, START), Outcome::Invalid);
    assert_eq!(state.zone, Zone::DoublesPick);
}

/// The columns are sticky: LEFT and RIGHT page the column you are in, and
/// only at its very end do they hand over to the other one -- so a press
/// meant for paging cannot throw the cursor across the screen.
#[test]
fn a_column_pages_before_it_hands_over() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Doubles).unwrap();
    state.doubles_left = vec![0, 1];
    state.doubles_right = vec![2, 3];
    state.doubles_column = 1;
    state.doubles_row = 1;
    state.zone = Zone::DoublesRows;

    // the last row of the right column: nothing further right
    assert_eq!(press(&mut state, RIGHT), Outcome::Invalid, "nothing right");
    // and not at its start, so LEFT pages within it rather than crossing
    assert_eq!(press(&mut state, LEFT), Outcome::Moved);
    assert_eq!(state.doubles_column, 1, "still in the right column");
    assert_eq!(doubles_cursor(&state), 0, "paged to its top");

    // now at its start, LEFT hands over to the left column's last row
    assert_eq!(press(&mut state, LEFT), Outcome::Moved);
    assert_eq!(state.doubles_column, 0, "handed to the left column");
    assert_eq!(doubles_cursor(&state), 1, "landing on its last row");
}

/// The box is the tab. There is no prompt to open and nothing to press
/// first: a reader who arrives on SEARCH and types is already searching,
/// with the cursor down in the results.
#[test]
fn the_search_box_is_live_the_moment_the_tab_is_open() {
    let mut state = browsing(20);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    state.zone = Zone::Tabs;
    assert!(search_field_showing(&state));

    assert!(typed(&mut state, "ky"));
    assert_eq!(state.query, "ky", "straight into the box");
    assert_eq!(state.zone, Zone::List, "with the cursor in its results");

    // backspace edits it
    assert!(key(&mut state, KeyCode::Backspace));
    assert_eq!(state.query, "k");
}

/// A key that types is the search box's while the box is live. With a
/// pad mapped to W/A/S/D, "rosewood" walked the cursor up onto the tabs on
/// its W, and its D then left SEARCH and threw the word away -- the box
/// ended up holding "d". Off the box the same keys are the pad's, and the
/// arrows always are.
#[test]
fn the_keys_that_type_are_the_search_boxs_alone() {
    let mut keyboard = Keyboard::new(&[
        (VirtualAction::p1_up, KeyCode::KeyW),
        (VirtualAction::p1_left, KeyCode::KeyA),
        (VirtualAction::p1_down, KeyCode::KeyS),
        (VirtualAction::p1_right, KeyCode::KeyD),
        (VirtualAction::p1_up, KeyCode::ArrowUp),
        (VirtualAction::p1_select, KeyCode::Slash),
        (VirtualAction::p1_center, KeyCode::Space),
    ]);
    let mut state = browsing(3);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    state.zone = Zone::List;
    for ch in "rosewood".chars() {
        let code = match ch {
            'w' => KeyCode::KeyW,
            'a' => KeyCode::KeyA,
            's' => KeyCode::KeyS,
            'd' => KeyCode::KeyD,
            _ => KeyCode::KeyR,
        };
        keyboard.stroke(&mut state, code, &ch.to_string());
    }
    assert_eq!(state.query, "rosewood", "every letter kept");
    assert!(typing_search(&state), "still in the box");

    for (code, text) in [
        (KeyCode::Space, " "),
        (KeyCode::Slash, "/"),
        (KeyCode::Digit7, "7"),
    ] {
        assert!(keyboard.down(&mut state, code), "{code:?} types");
        keyboard.text(&mut state, code, text);
        keyboard.up(&mut state, code);
    }
    assert_eq!(state.query, "rosewood /7");
    for code in [KeyCode::ArrowUp, KeyCode::ArrowRight, KeyCode::Numpad8] {
        assert!(!keyboard.down(&mut state, code), "{code:?} is the pad's");
        keyboard.up(&mut state, code);
    }
    state.tab_index = TABS.iter().position(|t| *t == Tab::Pad).unwrap();
    assert!(
        !keyboard.down(&mut state, KeyCode::KeyD),
        "off SEARCH a letter is the pad's too"
    );
}

/// Escape leaves the search box the way BACK does: off the results up to
/// the tabs with the search kept, then out of the browser. The box never
/// keeps it, so a reader whose way out is Escape is never stuck there.
#[test]
fn escape_leaves_the_search_box_for_the_tabs() {
    let mut state = browsing(3);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    state.query = "rosewood".to_owned();
    state.zone = Zone::List;
    assert!(key(&mut state, KeyCode::Escape));
    assert_eq!(state.zone, Zone::Tabs, "up to the tabs");
    assert_eq!(state.query, "rosewood", "with the search kept");
    assert_eq!(state.results.len(), 3);

    assert!(!key(&mut state, KeyCode::Escape), "left for BACK");
    assert_eq!(press(&mut state, BACK), Outcome::Leave, "which leaves");

    // Escape bound to BACK, as it is out of the box, is BACK: the same
    // rung up, by the keymap.
    let mut keyboard = Keyboard::new(&[(BACK, KeyCode::Escape)]);
    state.zone = Zone::List;
    assert!(!keyboard.down(&mut state, KeyCode::Escape));
    assert_eq!(state.zone, Zone::Tabs, "BACK climbed to the tabs");
    assert_eq!(state.query, "rosewood");
}

/// The two network passes wait for the typing to stop. Every keystroke is
/// a different query, and running them per key would be eight searches for
/// an eight-letter charter's name -- while the catalogue's own names are
/// matched locally in the meantime, so the list still answers at once.
#[test]
fn the_network_passes_wait_for_the_typing_to_stop() {
    let mut state = browsing(20);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    typed(&mut state, "r");
    assert!(
        crate::screens::content_browser::state::wanted_search(&state).is_none(),
        "still typing"
    );

    typed(&mut state, "o");
    crate::screens::content_browser::state::update(&mut state, 0.1);
    assert!(
        crate::screens::content_browser::state::wanted_search(&state).is_none(),
        "not still enough"
    );

    crate::screens::content_browser::state::update(
        &mut state,
        crate::screens::content_browser::state::SEARCH_DEBOUNCE,
    );
    assert_eq!(
        crate::screens::content_browser::state::wanted_search(&state),
        Some("ro")
    );
}

/// Typing anywhere carries the reader to the search tab with that
/// character already in the box, so a keystroke is never swallowed.
#[test]
fn typing_anywhere_carries_to_the_search_tab() {
    let mut state = browsing(20);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Pad).unwrap();
    state.zone = Zone::List;

    assert!(typed(&mut state, "k"));
    assert!(search_field_showing(&state), "carried to SEARCH");
    assert_eq!(state.query, "k", "and kept the character");

    assert!(typed(&mut state, "y"));
    assert_eq!(state.query, "ky");
}

/// The rip tab is not a search: typing on it goes nowhere, and its keys
/// are left to the pad -- until its prompt is open, when the keys that
/// type are the prompt's.
#[test]
fn typing_on_the_rip_tab_goes_to_its_prompt_or_nowhere() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Rip).unwrap();
    state.zone = Zone::Rip;
    assert!(!typed(&mut state, "zaia"));
    assert!(rip_showing(&state), "not carried to SEARCH");
    assert!(state.query.is_empty());
    assert!(!key(&mut state, KeyCode::Escape));

    // START on OR TYPE AUTHORS opens the prompt
    state.rip.row = 2;
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert!(typed(&mut state, "Zaia"));
    assert!(
        key(&mut state, KeyCode::KeyA),
        "a letter is the prompt's, not a pad button's"
    );
    assert!(key(&mut state, KeyCode::Backspace));
    // the Enter that opened it, still held, does not close it
    let mut held = key_event(KeyCode::Enter);
    held.repeat = true;
    assert!(super::raw_key(
        &mut state,
        &held,
        Binding::default(),
        &mut Vec::new()
    ));
    assert!(state.rip.prompt.is_some());
    assert!(key(&mut state, KeyCode::Enter));
    assert!(state.rip.prompt.is_none());
    assert_eq!(state.rip.typed, "Zai");

    // Escape leaves without applying, and so does the pad's BACK
    assert_eq!(press(&mut state, START), Outcome::Opened);
    typed(&mut state, "x");
    assert!(key(&mut state, KeyCode::Escape));
    assert_eq!(state.rip.typed, "Zai");
    assert_eq!(press(&mut state, START), Outcome::Opened);
    assert_eq!(press(&mut state, BACK), Outcome::Moved);
    assert!(state.rip.prompt.is_none());
    assert_eq!(
        state.zone,
        Zone::Rip,
        "BACK closed the prompt, not the options"
    );
}

/// The reload question waits for a kept rip still coming in, as it does
/// for any other install: a rescan now would miss the songs not in yet.
#[test]
fn leaving_while_a_rip_fills_does_not_ask_to_reload() {
    use deadsync_online::rip_packs::{KeepPhase, KeepState, RipPhase, RipSnapshot, SongState};
    let mut state = state::init();
    state.zone = Zone::Tabs;
    state.installed_dirs = vec![std::path::PathBuf::from("songs/New Pack")];
    let filling = std::sync::Arc::new(RipSnapshot {
        phase: RipPhase::Ready,
        set: 1,
        keep: Some(std::sync::Arc::new(KeepState {
            set: 1,
            folder: String::new(),
            phase: KeepPhase::Filling,
            songs: std::sync::Arc::from(vec![SongState::Waiting]),
            done_bytes: 0,
            total_bytes: 1,
            got: 0,
            failed: 0,
            group_dir: None,
            message: None,
        })),
        revision: 1,
        ..RipSnapshot::default()
    });
    let authors = std::sync::Arc::clone(&state.rip.authors);
    rip::sync(&mut state.rip, filling, authors);
    assert_eq!(press(&mut state, BACK), Outcome::Leave);
    assert!(state.reload_prompt.is_none());

    let idle = std::sync::Arc::new(RipSnapshot {
        revision: 2,
        ..RipSnapshot::default()
    });
    let authors = std::sync::Arc::clone(&state.rip.authors);
    rip::sync(&mut state.rip, idle, authors);
    assert_eq!(press(&mut state, BACK), Outcome::Closed, "asked now");
    assert!(state.reload_prompt.is_some());
}

/// DOWN from the rip tab's strip goes into its options; BACK climbs out;
/// SELECT there reloads nothing.
#[test]
fn the_rip_tab_is_entered_and_left_like_the_others() {
    let mut state = browsing(0);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Rip).unwrap();
    state.zone = Zone::Tabs;
    assert_eq!(press(&mut state, SELECT), Outcome::None);
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(state.zone, Zone::Rip);
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(press(&mut state, BACK), Outcome::Moved);
    assert_eq!(state.zone, Zone::Tabs);
    assert_eq!(press(&mut state, START), Outcome::Moved);
    assert_eq!(state.rip.row, 1, "back on the row it left");
    // and the strip moves on with LEFT/RIGHT
    state.zone = Zone::Tabs;
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(state::tab(&state), Tab::Installed);
}

/// A query belongs to the tab it was typed on. Carrying it to every other
/// tab made them all show the same results, so the tabs looked broken.
#[test]
fn leaving_the_search_tab_clears_the_query() {
    let mut state = browsing(20);
    state.tab_index = TABS.iter().position(|t| *t == Tab::Search).unwrap();
    state.zone = Zone::Tabs;

    typed(&mut state, "rosewood");
    assert_eq!(state.query, "rosewood");

    // up out of the results, and along the strip
    assert_eq!(press(&mut state, BACK), Outcome::Closed);
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert!(!search_field_showing(&state), "a different tab");
    assert!(state.query.is_empty(), "and a different question");
}

/// The grid is a page, not a folded list. LEFT and RIGHT walk one row and
/// carry a whole page at its edge; they never drop into the row below.
#[test]
fn the_featured_grid_pages_along_a_row_rather_than_wrapping() {
    let mut state = browsing(0);
    state.featured = (0..FEATURED_VISIBLE * 2).collect();
    state.zone = Zone::Featured;

    // the last card of the TOP row carries to the top row of page two,
    // not to the first card of the row underneath it
    state.featured_index = FEATURED_COLUMNS - 1;
    assert_eq!(press(&mut state, RIGHT), Outcome::Moved);
    assert_eq!(featured_page(&state), 1);
    assert_eq!(featured_row_col(&state), (0, 0), "same row, next page");
    assert_eq!(state.featured_window, FEATURED_VISIBLE);

    // and back again
    assert_eq!(press(&mut state, LEFT), Outcome::Moved);
    assert_eq!(featured_page(&state), 0);
    assert_eq!(featured_row_col(&state), (0, FEATURED_COLUMNS - 1));

    // UP and DOWN are the only way between the two rows
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(featured_row_col(&state), (1, FEATURED_COLUMNS - 1));
    assert_eq!(state.zone, Zone::Featured);
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(featured_row_col(&state), (0, FEATURED_COLUMNS - 1));
}

/// The edges of the grid are solid: off the top is the tab strip, off the
/// bottom is the list, and off the last card is nothing at all.
#[test]
fn the_featured_grid_has_solid_edges() {
    let mut state = browsing(0);
    // one and a half rows, so the bottom row is short
    state.featured = (0..FEATURED_COLUMNS + 2).collect();
    state.zone = Zone::Featured;

    state.featured_index = 0;
    assert_eq!(press(&mut state, LEFT), Outcome::Invalid, "no page before");
    assert_eq!(press(&mut state, UP), Outcome::Moved);
    assert_eq!(state.zone, Zone::Tabs, "off the top is the strip");

    state.zone = Zone::Featured;
    // a column the short bottom row does not reach falls through to the list
    state.featured_index = FEATURED_COLUMNS - 1;
    assert_eq!(press(&mut state, DOWN), Outcome::Moved);
    assert_eq!(state.zone, Zone::List);
}

// --- the keyboard, as the shell hands it over ------------------------------

/// A key the keymap gives no button, going down.
fn key(state: &mut State, code: KeyCode) -> bool {
    super::raw_key(state, &key_event(code), Binding::default(), &mut Vec::new())
}

/// Characters from a platform that does not say which key typed them.
fn typed(state: &mut State, text: &str) -> bool {
    text_typed(state, text, None, false, &mut Vec::new())
}

fn event(action: VirtualAction, pressed: bool, at: std::time::Instant) -> InputEvent {
    InputEvent::new(
        action,
        0,
        pressed,
        deadsync_core::input::InputSource::Keyboard,
        at,
        0,
        at,
        at,
    )
}

/// The shell's keyboard in miniature: a key's raw edge, then -- if the
/// browser left it -- the buttons the keymap binds it to; and, on its
/// own, the character it typed.
struct Keyboard {
    keymap: Keymap,
    effects: Vec<ThemeEffect>,
}

impl Keyboard {
    fn new(binds: &[(VirtualAction, KeyCode)]) -> Self {
        let mut keymap = Keymap::default();
        for &(action, _) in binds {
            let keys: Vec<deadsync_input::InputBinding> = binds
                .iter()
                .filter(|(bound, _)| *bound == action)
                .map(|(_, code)| deadsync_input::InputBinding::Key(*code))
                .collect();
            keymap.bind(action, &keys);
        }
        Self {
            keymap,
            effects: Vec::new(),
        }
    }

    fn binding(&self, code: KeyCode) -> Binding {
        Binding::of(&self.keymap, code)
    }

    /// True when the browser took the key, as the shell is told.
    fn edge(&mut self, state: &mut State, code: KeyCode, pressed: bool, repeat: bool) -> bool {
        let mut raw = key_event(code);
        raw.pressed = pressed;
        raw.repeat = repeat;
        let binding = self.binding(code);
        let taken = super::raw_key(state, &raw, binding, &mut self.effects);
        // The keymap drops a key's repeats, and has nothing to release
        // for a press it never saw.
        if !taken && !repeat {
            let at = std::time::Instant::now();
            for action in deadsync_input::ALL_VIRTUAL_ACTIONS {
                if !action.is_system()
                    && self
                        .keymap
                        .keycode_has_action(code, |bound| bound == action)
                {
                    self.effects
                        .push(handle_input(state, &event(action, pressed, at)));
                }
            }
        }
        taken
    }

    fn down(&mut self, state: &mut State, code: KeyCode) -> bool {
        self.edge(state, code, true, false)
    }

    fn held(&mut self, state: &mut State, code: KeyCode) -> bool {
        self.edge(state, code, true, true)
    }

    fn up(&mut self, state: &mut State, code: KeyCode) {
        self.edge(state, code, false, false);
    }

    fn text(&mut self, state: &mut State, code: KeyCode, text: &str) -> bool {
        let binding = self.binding(code);
        text_typed(state, text, Some((code, binding)), false, &mut self.effects)
    }

    /// The character again, as the key repeats.
    fn text_repeat(&mut self, state: &mut State, code: KeyCode, text: &str) -> bool {
        let binding = self.binding(code);
        text_typed(state, text, Some((code, binding)), true, &mut self.effects)
    }

    /// A keystroke, its raw edge ahead of its character.
    fn stroke(&mut self, state: &mut State, code: KeyCode, text: &str) {
        self.down(state, code);
        self.text(state, code, text);
        self.up(state, code);
    }

    /// A keystroke whose character arrives first, as the two can.
    fn stroke_text_first(&mut self, state: &mut State, code: KeyCode, text: &str) {
        self.text(state, code, text);
        self.down(state, code);
        self.up(state, code);
    }
}

fn tab_at(tab: Tab) -> usize {
    TABS.iter().position(|t| *t == tab).unwrap()
}

/// A key bound to a button is that button: it moves the cursor and does
/// not also carry the reader off to SEARCH -- whichever half of the press
/// the platform delivers first. The default keymap's S, Space and Slash
/// are buttons too.
#[test]
fn a_key_bound_to_a_button_is_that_button_and_never_a_search() {
    let mut keyboard = Keyboard::new(&[
        (VirtualAction::p1_up, KeyCode::KeyW),
        (VirtualAction::p1_down, KeyCode::KeyS),
        (VirtualAction::p1_center, KeyCode::Space),
        (VirtualAction::p1_select, KeyCode::Slash),
    ]);
    let mut state = browsing(20);
    state.tab_index = tab_at(Tab::Pad);
    state.zone = Zone::List;
    state.cursor = 3;

    keyboard.stroke(&mut state, KeyCode::KeyS, "s");
    assert_eq!(state.cursor, 4, "DOWN");
    keyboard.stroke_text_first(&mut state, KeyCode::KeyW, "w");
    assert_eq!(state.cursor, 3, "UP, its character first");
    keyboard.stroke(&mut state, KeyCode::Space, " ");
    keyboard.stroke_text_first(&mut state, KeyCode::Slash, "/");
    assert_eq!(state::tab(&state), Tab::Pad, "never carried to SEARCH");
    assert!(state.query.is_empty());
    assert_eq!(state.zone, Zone::List);
    assert!(
        state.key_presses.is_empty(),
        "every press paired and let go"
    );
}

/// A key that is no button still starts a search from anywhere, once,
/// whichever half of the press comes first -- and in the box a letter
/// bound to a pad direction spells.
#[test]
fn a_key_that_is_no_button_still_starts_a_search() {
    let mut keyboard = Keyboard::new(&[(VirtualAction::p1_down, KeyCode::KeyS)]);
    for text_first in [false, true] {
        let mut state = browsing(20);
        state.tab_index = tab_at(Tab::Pad);
        state.zone = Zone::List;
        if text_first {
            keyboard.stroke_text_first(&mut state, KeyCode::KeyK, "k");
        } else {
            keyboard.stroke(&mut state, KeyCode::KeyK, "k");
        }
        assert!(typing_search(&state), "text_first={text_first}");
        assert_eq!(state.query, "k", "once, text_first={text_first}");
        keyboard.stroke(&mut state, KeyCode::KeyS, "s");
        assert_eq!(state.query, "ks", "text_first={text_first}");
    }
}

/// The press that carries the reader down into the box is not typed into
/// it, in either order, nor while it is held; the next press spells.
#[test]
fn the_press_that_steps_into_the_box_is_not_typed_into_it() {
    let mut keyboard = Keyboard::new(&[(VirtualAction::p1_down, KeyCode::KeyS)]);
    for text_first in [false, true] {
        let mut state = browsing(20);
        state.tab_index = tab_at(Tab::Search);
        state.zone = Zone::Tabs;
        if text_first {
            keyboard.text(&mut state, KeyCode::KeyS, "s");
            keyboard.down(&mut state, KeyCode::KeyS);
        } else {
            keyboard.down(&mut state, KeyCode::KeyS);
            keyboard.text(&mut state, KeyCode::KeyS, "s");
        }
        assert!(typing_search(&state), "DOWN into the box");
        assert!(
            !keyboard.held(&mut state, KeyCode::KeyS),
            "held, still DOWN's"
        );
        keyboard.text_repeat(&mut state, KeyCode::KeyS, "s");
        keyboard.text(&mut state, KeyCode::KeyS, "s");
        assert!(state.query.is_empty(), "text_first={text_first}");
        keyboard.up(&mut state, KeyCode::KeyS);
        keyboard.stroke(&mut state, KeyCode::KeyS, "s");
        assert_eq!(state.query, "s", "the next press spells");
    }
}

/// LEFT on a letter carries the reader onto SEARCH without typing the
/// letter, and RIGHT on one carries them off again: on the strip the keys
/// are the pad's, so nobody is stuck on the tab.
#[test]
fn a_bound_left_onto_search_types_nothing_and_right_leaves_again() {
    let mut keyboard = Keyboard::new(&[
        (VirtualAction::p1_left, KeyCode::KeyA),
        (VirtualAction::p1_right, KeyCode::KeyD),
    ]);
    let mut state = browsing(20);
    state.tab_index = tab_at(Tab::Pad);
    state.zone = Zone::Tabs;
    keyboard.stroke(&mut state, KeyCode::KeyA, "a");
    assert_eq!(state::tab(&state), Tab::Search);
    assert_eq!(state.zone, Zone::Tabs);
    assert!(
        state.query.is_empty(),
        "the letter that got there is not typed"
    );
    keyboard.stroke_text_first(&mut state, KeyCode::KeyD, "d");
    assert_eq!(state::tab(&state), Tab::Pad, "RIGHT leaves again");
    assert!(state.query.is_empty());
}

/// In the box the buttons a reader steers by stay theirs, so a cabinet
/// whose buttons are all keys can always get back out: START is START and
/// BACK is BACK, while a pad direction on a letter spells.
#[test]
fn in_the_box_start_and_back_still_steer() {
    let mut keyboard = Keyboard::new(&[
        (VirtualAction::p1_back, KeyCode::KeyB),
        (VirtualAction::p1_start, KeyCode::Digit1),
        (VirtualAction::p1_up, KeyCode::KeyW),
    ]);
    let mut state = browsing(3);
    state.tab_index = tab_at(Tab::Search);
    state.zone = Zone::List;
    keyboard.stroke(&mut state, KeyCode::KeyR, "r");
    keyboard.stroke(&mut state, KeyCode::KeyW, "w");
    assert_eq!(state.query, "rw", "a pad direction spells");
    keyboard.stroke(&mut state, KeyCode::Digit1, "1");
    assert_eq!(state.query, "rw", "START is not typed");
    keyboard.stroke_text_first(&mut state, KeyCode::KeyB, "b");
    assert_eq!(state.query, "rw", "nor BACK");
    assert_eq!(state.zone, Zone::Tabs, "BACK climbed out of the box");
}

/// Backspace as BACK edits the box while there is something to take out,
/// held too -- and only an empty box makes it BACK, on a fresh press.
#[test]
fn backspace_as_back_edits_the_box_until_it_is_empty() {
    let mut keyboard = Keyboard::new(&[(BACK, KeyCode::Backspace)]);
    let mut state = browsing(3);
    state.tab_index = tab_at(Tab::Search);
    state.zone = Zone::List;
    keyboard.stroke(&mut state, KeyCode::KeyK, "k");
    keyboard.stroke(&mut state, KeyCode::KeyY, "y");
    assert!(keyboard.down(&mut state, KeyCode::Backspace));
    assert!(
        keyboard.held(&mut state, KeyCode::Backspace),
        "and as it repeats"
    );
    assert!(state.query.is_empty());
    assert!(!keyboard.held(&mut state, KeyCode::Backspace));
    assert_eq!(
        state.zone,
        Zone::List,
        "a held Backspace does not turn into BACK"
    );
    keyboard.up(&mut state, KeyCode::Backspace);
    assert!(
        !keyboard.down(&mut state, KeyCode::Backspace),
        "an empty box"
    );
    assert_eq!(state.zone, Zone::Tabs, "BACK");
}

/// The second player's pad on the numpad never types -- not into the box,
/// and not as a search started from a list -- whatever Num Lock says. A
/// numpad nobody plays on types its digits.
#[test]
fn the_second_players_numpad_never_types() {
    let mut keyboard = Keyboard::new(&[
        (VirtualAction::p2_up, KeyCode::Numpad8),
        (VirtualAction::p2_down, KeyCode::Numpad2),
    ]);
    let mut state = browsing(20);
    state.tab_index = tab_at(Tab::Pad);
    state.zone = Zone::List;
    state.cursor = 5;
    keyboard.stroke(&mut state, KeyCode::Numpad2, "2");
    assert_eq!(state.cursor, 6, "P2's DOWN");
    assert_eq!(state::tab(&state), Tab::Pad, "and no search");

    state.tab_index = tab_at(Tab::Search);
    keyboard.stroke_text_first(&mut state, KeyCode::Numpad8, "8");
    assert_eq!(state.cursor, 5, "P2's UP");
    assert!(state.query.is_empty(), "not a digit");

    let mut bare = Keyboard::new(&[]);
    bare.stroke(&mut state, KeyCode::Numpad8, "8");
    assert_eq!(state.query, "8");
}

/// PageUp and PageDown page the list the cursor is in, and nothing else;
/// bound to a button, they are that button.
#[test]
fn page_keys_page_only_the_list_and_only_when_unbound() {
    let mut state = browsing(30);
    state.zone = Zone::List;
    let mut bare = Keyboard::new(&[]);
    assert!(bare.down(&mut state, KeyCode::PageDown));
    assert_eq!(state.cursor, visible_rows());
    state.zone = Zone::Tabs;
    assert!(
        !bare.down(&mut state, KeyCode::PageDown),
        "the cursor is not in the list"
    );
    assert_eq!(state.cursor, visible_rows());

    state.zone = Zone::List;
    let mut bound = Keyboard::new(&[(DOWN, KeyCode::PageDown)]);
    assert!(!bound.down(&mut state, KeyCode::PageDown), "its button");
    assert_eq!(state.cursor, visible_rows() + 1, "one row DOWN, not a page");
}

/// A cabinet whose START is a key: it opens a meter's prompt without
/// typing into it, takes the answer, and BACK leaves one unchanged.
#[test]
fn a_prompt_opened_by_a_key_is_answered_by_the_same_key() {
    let mut keyboard = Keyboard::new(&[(START, KeyCode::Digit1), (BACK, KeyCode::Digit9)]);
    let mut state = browsing(0);
    state.tab_index = tab_at(Tab::Rip);
    state.zone = Zone::Rip;
    state.rip.row = rip::Row::ALL
        .iter()
        .position(|row| *row == rip::Row::Lo)
        .unwrap();
    keyboard.stroke(&mut state, KeyCode::Digit1, "1");
    let text = state.rip.prompt.as_ref().map(|prompt| prompt.text.clone());
    assert_eq!(text.as_deref(), Some("8"), "opened, with nothing typed");
    keyboard.stroke(&mut state, KeyCode::Backspace, "\u{8}");
    keyboard.stroke(&mut state, KeyCode::Digit2, "2");
    let text = state.rip.prompt.as_ref().map(|prompt| prompt.text.clone());
    assert_eq!(text.as_deref(), Some("2"));
    keyboard.stroke_text_first(&mut state, KeyCode::Digit1, "1");
    assert!(state.rip.prompt.is_none(), "START took the answer");
    assert_eq!(state.rip.lo, 2);

    keyboard.stroke(&mut state, KeyCode::Digit1, "1");
    keyboard.stroke(&mut state, KeyCode::Digit2, "2");
    keyboard.stroke(&mut state, KeyCode::Digit9, "9");
    assert!(state.rip.prompt.is_none(), "BACK left it");
    assert_eq!(state.rip.lo, 2, "unchanged");
}

// --- three-key cabinets ---------------------------------------------------

fn three_key_browsing(results: usize) -> State {
    let mut state = browsing(results);
    state.only_dedicated_menu_buttons = true;
    state.three_key_navigation = true;
    state
}

fn tap(state: &mut State, action: VirtualAction) -> ThemeEffect {
    let at = std::time::Instant::now();
    let effect = handle_input(state, &event(action, true, at));
    handle_input(state, &event(action, false, at));
    effect
}

fn next(state: &mut State) {
    tap(state, RIGHT);
}

fn prev(state: &mut State) {
    tap(state, LEFT);
}

fn confirm(state: &mut State) {
    tap(state, START);
}

/// MenuLeft then MenuRight, together: the cabinet's BACK.
fn chord(state: &mut State) -> ThemeEffect {
    let at = std::time::Instant::now();
    handle_input(state, &event(LEFT, true, at));
    let effect = handle_input(state, &event(RIGHT, true, at));
    handle_input(state, &event(LEFT, false, at));
    handle_input(state, &event(RIGHT, false, at));
    effect
}

/// LEFT and RIGHT walk the strip and then the rows, START goes in, and
/// the chord climbs back a rung with its first button's step put back --
/// and leaves from the strip.
#[test]
fn three_keys_walk_the_strip_and_the_list_and_the_chord_climbs_back() {
    let mut state = three_key_browsing(20);
    state.tab_index = tab_at(Tab::Pad);
    state.zone = Zone::Tabs;
    next(&mut state);
    assert_eq!(state::tab(&state), Tab::Keyboard);
    prev(&mut state);
    assert_eq!(state::tab(&state), Tab::Pad);
    state.results = (0..20).collect();
    confirm(&mut state);
    assert_eq!(state.zone, Zone::List);
    next(&mut state);
    next(&mut state);
    assert_eq!(state.cursor, 2, "RIGHT is down the list");
    assert!(state.nav_hold.is_none(), "let go, no longer held");
    prev(&mut state);
    assert_eq!(state.cursor, 1);

    chord(&mut state);
    assert_eq!(state.zone, Zone::Tabs, "BACK");
    assert_eq!(state.cursor, 1, "with the chord's first step put back");
    assert_eq!(state::tab(&state), Tab::Pad);

    assert!(matches!(
        chord(&mut state),
        ThemeEffect::NavigateNoFade(Screen::Menu)
    ));
    assert_eq!(
        state::tab(&state),
        Tab::Pad,
        "the strip's step put back too"
    );
}

/// The featured grid in reading order: along the top row and into the
/// row under it, on to the next page, then out to the list -- and before
/// the first card, the strip.
#[test]
fn three_keys_read_the_featured_grid_in_order() {
    let mut state = three_key_browsing(5);
    state.tab_index = tab_at(Tab::Pad);
    state.featured = (0..FEATURED_VISIBLE + 2).collect();
    state.zone = Zone::Featured;
    state.featured_index = FEATURED_COLUMNS - 1;
    next(&mut state);
    assert_eq!(featured_row_col(&state), (1, 0), "the row under it");
    assert_eq!(featured_page(&state), 0);

    state.featured_index = FEATURED_VISIBLE - 1;
    next(&mut state);
    assert_eq!(featured_page(&state), 1);
    assert_eq!(featured_row_col(&state), (0, 0));
    next(&mut state);
    next(&mut state);
    assert_eq!(state.zone, Zone::List, "after the last card");

    state.zone = Zone::Featured;
    assert!(featured_goto(&mut state, 0, 0, 0));
    prev(&mut state);
    assert_eq!(state.zone, Zone::Tabs, "before the first");
}

/// The year strip and the doubles picker carry on into what is under them
/// off their far end, and up to the strip off their near one; the foot of
/// the left column carries on into the right.
#[test]
fn three_keys_carry_off_the_ends_of_strips() {
    let mut state = three_key_browsing(5);
    state.tab_index = tab_at(Tab::Years);
    state.zone = Zone::Years;
    state.year_slot = 0;
    prev(&mut state);
    assert_eq!(state.zone, Zone::Tabs);
    state.zone = Zone::Years;
    state.year_slot = lo::year_slots() - 1;
    next(&mut state);
    assert_eq!(state.zone, Zone::List);

    let mut state = three_key_browsing(0);
    state.tab_index = tab_at(Tab::Doubles);
    state.doubles_left = vec![0, 1];
    state.doubles_right = vec![2, 3];
    state.zone = Zone::DoublesPick;
    prev(&mut state);
    assert_eq!(state.zone, Zone::Tabs, "off the near end");
    state.zone = Zone::DoublesPick;
    next(&mut state);
    assert_eq!(state.doubles_column, 1);
    next(&mut state);
    assert_eq!(
        state.zone,
        Zone::DoublesRows,
        "off the far end, into the column"
    );

    state.doubles_column = 0;
    state.doubles_window = [0, 0];
    state.doubles_row = 1;
    next(&mut state);
    assert_eq!(state.doubles_column, 1, "the left column's foot");
    assert_eq!(doubles_cursor(&state), 0);
}

/// The library in reading order, down a column and on; before its first
/// pack, the strip.
#[test]
fn three_keys_read_the_library_down_its_columns() {
    let mut state = three_key_browsing(0);
    state.tab_index = tab_at(Tab::Installed);
    state.installed = (0..30)
        .map(|n| state::InstalledPack {
            name: format!("Pack {n}"),
            lower: format!("pack {n}"),
            songs: 1,
            sync: SyncPref::Default,
            banner: None,
        })
        .collect();
    state.zone = Zone::Installed;
    state.installed_cursor = lo::INST_PER_COL - 1;
    next(&mut state);
    assert_eq!(installed_cell(&state), (1, 0), "the next column's top");
    state.installed_cursor = 29;
    next(&mut state);
    assert_eq!(state.installed_cursor, 29, "nothing after the last");
    state.installed_cursor = 0;
    prev(&mut state);
    assert_eq!(state.zone, Zone::Tabs);
}

/// The sync dialog's choices are one ring, the Pack.ini row a stop for
/// each value, and the chord closes it.
#[test]
fn three_keys_ring_through_the_sync_dialog() {
    let mut state = three_key_browsing(0);
    state.tab_index = tab_at(Tab::Installed);
    state.pack_ini_offsets_on = true;
    let entry = state::InstalledPack {
        name: "Pack".to_owned(),
        lower: "pack".to_owned(),
        songs: 1,
        sync: SyncPref::Default,
        banner: None,
    };
    state.installed = vec![entry.clone()];
    state.zone = Zone::Installed;
    sync_dialog::open(&mut state, &entry);
    let choice = |state: &State| {
        let dialog = state.sync_dialog.as_ref().unwrap();
        (dialog.action, dialog.record)
    };
    assert_eq!(choice(&state).0, SyncAction::Measure);
    next(&mut state);
    assert_eq!(choice(&state).0, SyncAction::Shift);
    next(&mut state);
    assert_eq!(choice(&state), (SyncAction::PackIni, SyncPref::Itg));
    next(&mut state);
    assert_eq!(choice(&state), (SyncAction::PackIni, SyncPref::Null));
    next(&mut state);
    assert_eq!(choice(&state).0, SyncAction::Measure, "round again");
    prev(&mut state);
    assert_eq!(choice(&state), (SyncAction::PackIni, SyncPref::Null));
    chord(&mut state);
    assert!(state.sync_dialog.is_none(), "BACK closed it");
}

/// With no keyboard to type a meter in, START hands LEFT and RIGHT to its
/// value; the chord puts the last step back and is done with it.
#[test]
fn three_keys_change_a_meter_after_start() {
    let mut state = three_key_browsing(0);
    state.tab_index = tab_at(Tab::Rip);
    state.zone = Zone::Rip;
    state.rip.row = rip::Row::ALL
        .iter()
        .position(|row| *row == rip::Row::Lo)
        .unwrap();
    let lo = state.rip.lo;
    confirm(&mut state);
    assert!(state.rip.adjusting);
    assert!(state.rip.prompt.is_none(), "no prompt to type into");
    next(&mut state);
    next(&mut state);
    assert_eq!(state.rip.lo, lo + 2);
    chord(&mut state);
    assert_eq!(state.rip.lo, lo + 2, "the chord's first step put back");
    assert!(!state.rip.adjusting, "and done with the value");
    assert_eq!(state.zone, Zone::Rip, "still on the rows");

    confirm(&mut state);
    next(&mut state);
    confirm(&mut state);
    assert!(!state.rip.adjusting);
    assert_eq!(state.rip.lo, lo + 3);
    let row = state.rip.row;
    next(&mut state);
    assert_eq!(state.rip.row, row + 1, "RIGHT is down the rows again");
}

/// While a pack is on the table, KEEP and RE-RIP are a stop each on the
/// way down the rows and back up.
#[test]
fn three_keys_stop_at_keep_and_at_rerip() {
    let mut state = three_key_browsing(0);
    state.tab_index = tab_at(Tab::Rip);
    state.zone = Zone::Rip;
    state.rip.stage = rip::Stage::Choosing;
    let button = rip::Row::ALL
        .iter()
        .position(|row| *row == rip::Row::Button)
        .unwrap();
    state.rip.row = button - 1;
    next(&mut state);
    assert_eq!(
        (state.rip.row, state.rip.choice),
        (button, rip::Choice::Keep)
    );
    next(&mut state);
    assert_eq!(
        (state.rip.row, state.rip.choice),
        (button, rip::Choice::ReRip)
    );
    next(&mut state);
    assert_eq!(state.rip.row, button + 1);
    prev(&mut state);
    assert_eq!(
        (state.rip.row, state.rip.choice),
        (button, rip::Choice::ReRip)
    );
    prev(&mut state);
    assert_eq!(
        (state.rip.row, state.rip.choice),
        (button, rip::Choice::Keep)
    );
    prev(&mut state);
    assert_eq!(state.rip.row, button - 1);
}

/// A pack's page: LEFT and RIGHT walk the songs and the button above
/// them, START asks what to do with a song, and the menu's choices are
/// LEFT and RIGHT too -- until the chord closes it.
#[test]
fn three_keys_read_a_pack_page() {
    let mut state = detail_page(&["Song A", "Song B"]);
    state.only_dedicated_menu_buttons = true;
    state.three_key_navigation = true;
    next(&mut state);
    assert_eq!(state.song_pick, 1);
    prev(&mut state);
    prev(&mut state);
    assert!(state.detail_on_button, "above the first song");
    next(&mut state);
    assert!(!state.detail_on_button);
    confirm(&mut state);
    assert_eq!(state.song_menu.map(|menu| menu.choice), Some(0));
    next(&mut state);
    assert_eq!(state.song_menu.map(|menu| menu.choice), Some(1));
    chord(&mut state);
    assert!(state.song_menu.is_none(), "closed");
    assert_eq!(state.zone, Zone::Detail, "the page stays");
}

/// A stalled frame can hand over a quick tap's press and release before
/// its character. The character is still that press's: the DOWN that
/// stepped into the box does not type into it afterwards.
#[test]
fn a_character_after_its_key_came_up_is_still_its_press() {
    let mut keyboard = Keyboard::new(&[(VirtualAction::p1_down, KeyCode::KeyS)]);
    let mut state = browsing(20);
    state.tab_index = tab_at(Tab::Search);
    state.zone = Zone::Tabs;
    keyboard.down(&mut state, KeyCode::KeyS);
    keyboard.up(&mut state, KeyCode::KeyS);
    assert!(typing_search(&state), "DOWN into the box");
    assert!(!keyboard.text(&mut state, KeyCode::KeyS, "s"));
    assert!(state.query.is_empty(), "not typed into it");
    assert!(state.key_presses.is_empty(), "paired, and let go");

    // and the next press, in the box, spells -- its character first too
    keyboard.stroke_text_first(&mut state, KeyCode::KeyS, "s");
    assert_eq!(state.query, "s");
}

/// Half a press that never finds its other half is not waited for: a
/// character whose press went elsewhere is forgotten, and does not throw
/// the next press of that key out of step.
#[test]
fn a_half_press_that_never_pairs_is_forgotten() {
    let mut keyboard = Keyboard::new(&[(VirtualAction::p1_down, KeyCode::KeyS)]);
    let mut state = browsing(20);
    state.tab_index = tab_at(Tab::Search);
    state.zone = Zone::Tabs;
    keyboard.text(&mut state, KeyCode::KeyS, "s");
    assert_eq!(state.key_presses.len(), 1, "waiting for its press");
    crate::screens::content_browser::state::update(&mut state, 0.6);
    assert!(state.key_presses.is_empty(), "no longer");

    keyboard.stroke(&mut state, KeyCode::KeyS, "s");
    assert!(typing_search(&state), "DOWN into the box");
    assert!(state.query.is_empty(), "and its own character not typed");
}

/// A meter's prompt takes the numpad's digits whoever plays on them --
/// the second player's pad is the numpad out of the box, and its BACK
/// is the 0.
#[test]
fn a_meter_prompt_takes_the_numpads_digits() {
    let mut keyboard = Keyboard::new(&[
        (VirtualAction::p2_down, KeyCode::Numpad2),
        (VirtualAction::p2_back, KeyCode::Numpad0),
        (START, KeyCode::Enter),
    ]);
    let mut state = browsing(0);
    state.tab_index = tab_at(Tab::Rip);
    state.zone = Zone::Rip;
    state.rip.row = rip::Row::ALL
        .iter()
        .position(|row| *row == rip::Row::Hi)
        .unwrap();
    keyboard.stroke(&mut state, KeyCode::Enter, "\r");
    keyboard.stroke(&mut state, KeyCode::Backspace, "\u{8}");
    keyboard.stroke(&mut state, KeyCode::Backspace, "\u{8}");
    keyboard.stroke(&mut state, KeyCode::Numpad2, "2");
    keyboard.stroke_text_first(&mut state, KeyCode::Numpad0, "0");
    let text = state.rip.prompt.as_ref().map(|prompt| prompt.text.clone());
    assert_eq!(
        text.as_deref(),
        Some("20"),
        "neither P2's DOWN nor its BACK"
    );
    keyboard.stroke(&mut state, KeyCode::Enter, "\r");
    assert_eq!(state.rip.hi, 20);
}

/// A coin is never a character, even in the box: it reaches the keymap,
/// which credits it.
#[test]
fn a_coin_key_is_not_typed() {
    let mut keyboard = Keyboard::new(&[(VirtualAction::p1_coin, KeyCode::Digit5)]);
    let mut state = browsing(3);
    state.tab_index = tab_at(Tab::Search);
    state.zone = Zone::List;
    assert!(
        !keyboard.down(&mut state, KeyCode::Digit5),
        "left to the keymap"
    );
    keyboard.text(&mut state, KeyCode::Digit5, "5");
    keyboard.up(&mut state, KeyCode::Digit5);
    assert!(state.query.is_empty());
}

/// PageDown pages the search results while the box types.
#[test]
fn page_keys_page_the_search_results() {
    let mut state = browsing(30);
    state.tab_index = tab_at(Tab::Search);
    state.zone = Zone::List;
    assert!(typing_search(&state));
    assert!(key(&mut state, KeyCode::PageDown));
    assert_eq!(state.cursor, visible_rows());
}

/// Three-key navigation is both settings at once, as everywhere else in
/// DeadSync: with either alone, LEFT and RIGHT are LEFT and RIGHT, and
/// the chord is not BACK.
#[test]
fn three_keys_need_both_settings() {
    for (menu_only, three) in [(true, false), (false, true)] {
        let mut state = browsing(30);
        state.only_dedicated_menu_buttons = menu_only;
        state.three_key_navigation = three;
        state.zone = Zone::List;
        next(&mut state);
        assert_eq!(
            state.cursor,
            visible_rows(),
            "a page, menu_only={menu_only}"
        );

        state.tab_index = tab_at(Tab::Pad);
        state.zone = Zone::Tabs;
        assert!(
            !matches!(chord(&mut state), ThemeEffect::NavigateNoFade(_)),
            "the chord does not leave, menu_only={menu_only}"
        );
    }
}

/// The settings reach the screen through the shell's per-frame handoff.
#[test]
fn the_menu_button_settings_come_from_the_shell() {
    let mut state = browsing(0);
    assert!(!three_key(&state));
    state::sync_stepmaniaonline(
        &mut state,
        state::Services {
            only_dedicated_menu_buttons: true,
            three_key_navigation: true,
            ..state::Services::default()
        },
        Vec::new(),
        None,
    );
    assert!(three_key(&state));
    let policy = sync_dialog::nav_policy(&state);
    assert!(policy.only_dedicated_menu_buttons && policy.three_key_navigation);
}
