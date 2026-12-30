//! What the browser knows, and how the shell keeps it current.
//!
//! Nothing here owns catalog data. Four services publish immutable snapshots on
//! their own threads and the shell hands us the latest of each every frame:
//!
//! * `stepmaniaonline` -- the CSV catalog: id, name, song count, size, sync,
//!   pack type, substyle. Complete, and with no dates or artwork in it.
//! * `smo_details` -- the rendered table: banner, date added, chart types.
//!   Additive; a pack missing from it still lists and still downloads.
//! * `itgdb` -- the curated dedicated-doubles category, which is the left half
//!   of the doubles view.
//! * `pack_page` -- one pack's song list, read only while its detail page is
//!   open.
//!
//! The visible list is re-derived only when one of those revisions moves, not
//! every frame.

use crate::color;
use deadsync_assets::progress::ContentReloadEvent;
use deadsync_chart::song::SyncPref;
use deadsync_notefield::ModelMeshCache;
use deadsync_online::beginner::{BeginnerPhase, BeginnerSnapshot};
use deadsync_online::itgdb::{ItgdbSnapshot, normalize_name};
use deadsync_online::pack_page::PageSnapshot;
use deadsync_online::popular_packs::{PopularPhase, PopularSnapshot};
use deadsync_online::rip_packs::{AuthorsSnapshot, RipSnapshot};
use deadsync_online::smo_describe::{DescribeSnapshot, View, ViewPhase};
use deadsync_online::smo_details::{DetailsPhase, DetailsSnapshot, PackDetails};
use deadsync_online::smo_search::{SearchPhase, SearchSnapshot};
use deadsync_online::smo_songs::{PreviewSnapshot, SongInstallsSnapshot};
use deadsync_online::stepmaniaonline::{InstallPhase, PackInfo, Snapshot, search_catalog};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::layout as lo;
use crate::screens::components::shared::visual_style_bg;

/// The featured grid: two rows of six on screen, two pages of them held.
pub(super) const FEATURED_COLUMNS: usize = lo::FEAT_COLS;
pub(super) const FEATURED_VISIBLE: usize = lo::FEAT_COLS * lo::FEAT_ROWS;
pub(super) const FEATURED_MAX: usize = FEATURED_VISIBLE * 2;

/// Held-direction repeat, matching the Options overlay exactly -- a player who
/// learns one list should not find the other feels different.
pub(super) const NAV_INITIAL_HOLD_DELAY: Duration =
    crate::screens::input::OVERLAY_NAV_INITIAL_HOLD_DELAY;
pub(super) const NAV_REPEAT_INTERVAL: Duration = crate::screens::input::OVERLAY_NAV_REPEAT_INTERVAL;

/// How long the cursor has to rest on a pack before its page is read.
///
/// The pane wants the pack page -- the chart count, the difficulty span, the
/// authors, the histogram -- but asking for it the instant the cursor lands
/// would read a page for every row somebody scrolls past. Waiting a beat means
/// only packs a reader actually stopped on are fetched.
pub(super) const SELECTION_DWELL: f32 = 0.4;

/// How still the query has to be before the network passes run.
///
/// Long enough that typing a word is one search rather than eight, short
/// enough that it feels like it answered while you were still looking at it.
pub(super) const SEARCH_DEBOUNCE: f32 = 0.35;

/// The original's `MaxInputLength`.
pub(super) const QUERY_MAX_CHARS: usize = 64;

/// Where the reader's attention is.
///
/// The browser is one screen with several depths rather than several screens,
/// so backing out of a pack does not lose the list, and backing out of a list
/// does not lose the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zone {
    Tabs,
    /// The banner grid above the list.
    Featured,
    /// The year strip, which only the Years tab has.
    Years,
    /// Choosing which of the two doubles columns to read.
    DoublesPick,
    /// Inside one of them.
    DoublesRows,
    List,
    /// The library grid, which is two columns rather than a list.
    Installed,
    Detail,
    /// The Rip Packs options and the stage beside them. The picker and the
    /// text prompt open over it rather than being zones of their own, as the
    /// original's do: they are questions about a row, not places to go.
    Rip,
}

/// One pack already in the library.
pub use deadsync_theme::service_screens::BrowserInstalledPack as InstalledPack;

/// What is known about how a pack was synced, and what can be done about it.
///
/// Worth stating plainly because the obvious reading of the catalogue is
/// wrong: **stepmaniaonline.net never says a pack is ITG-synced.** Its sync
/// column only ever holds `null`, `0`, `n/a`, `mixed` or `other` -- so the
/// site can tell you a pack is null-synced, and otherwise tells you nothing.
/// A pack an old ITG-era author synced the ITG way sits in `n/a` alongside
/// thousands of modern ones.
///
/// That still leaves one thing worth acting on, and it is the useful half:
/// a pack the site *does* call null needs an explicit `SyncOffset=NULL` the
/// moment the machine default is set to ITG, or the engine will delay it by
/// nine milliseconds it does not want.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SmoSync {
    /// The site says this pack is null-synced. The only positive answer it
    /// ever gives.
    Null,
    /// The site says the pack is internally inconsistent, so no one pack-wide
    /// value is right for it.
    Mixed,
    /// The site does not know. Most of the catalogue, and where every genuinely
    /// old pack lives.
    Unknown,
}

impl SmoSync {
    /// Read the catalogue's sync column.
    ///
    /// This column has its own vocabulary and must not go through the generic
    /// "is this field empty" filter the other columns use. There, the literal
    /// string `null` means the field was not set. **Here it means the pack is
    /// null-synced**, which is the site's only positive answer -- so treating
    /// it as absent reported 1,248 packs as having no sync listed when the
    /// site had said exactly what their sync was.
    pub(super) fn read(value: Option<&str>) -> Self {
        match value
            .map(str::trim)
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "null" | "0" => Self::Null,
            "mixed" | "other" => Self::Mixed,
            _ => Self::Unknown,
        }
    }

    /// A phrase for a facts table, where the space is one line.
    pub(super) const fn short(self) -> &'static str {
        match self {
            Self::Null => "NULL (0 ms), per SMO",
            Self::Mixed => "mixed, per SMO",
            Self::Unknown => "not listed by SMO",
        }
    }
}

/// What the catalogue says about a pack's sync, if it says anything.
pub(super) fn smo_sync_of(pack: &PackInfo) -> SmoSync {
    SmoSync::read(pack.sync.as_deref())
}

/// What the catalogue says about a library pack's sync, if it knows it at all.
pub(super) fn installed_smo_sync(state: &State, entry: &InstalledPack) -> SmoSync {
    installed_catalog_entry(state, entry).map_or(SmoSync::Unknown, smo_sync_of)
}

/// Which value the sync dialog should open on.
///
/// The pack's own declaration first -- it is a decision somebody already made.
/// Otherwise the catalogue's, when it has one. Otherwise NULL, which is what
/// everything modern is and what the engine assumes anyway.
pub(super) fn suggested_sync(state: &State, entry: &InstalledPack) -> SyncPref {
    match entry.sync {
        SyncPref::Null | SyncPref::Itg => entry.sync,
        SyncPref::Default => match installed_smo_sync(state, entry) {
            SmoSync::Null => SyncPref::Null,
            SmoSync::Mixed | SmoSync::Unknown => SyncPref::Null,
        },
    }
}

/// The views, in the order the ITGmania browser presents them.
///
/// Every one of these is answerable from data stepmaniaonline.net publishes.
/// One of that browser's tabs is not, and is deliberately absent rather than
/// shipped empty -- see the note in `docs/content-browser-parity.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    /// Free text over the whole catalogue. First, as in the original.
    Search,
    /// Packs with dance charts -- what a dance pad plays. The landing tab,
    /// because this browser is for dance packs.
    Pad,
    Keyboard,
    /// Packs a beginner can work through, decided by reading each candidate's
    /// charts. The one view the catalogue cannot answer on its own.
    Beginner,
    AllAround,
    Stamina,
    /// Packs built for doubles, then packs that merely carry a doubles chart.
    Doubles,
    /// Grouped by the year they were added to the site.
    Years,
    /// Booster packs: fifteen songs from fifteen packs, ripped at random
    /// within a few limits. Not a list at all -- see `rip`.
    Rip,
    Installed,
}

/// The tab strip. Fixed rather than derived: these are the questions the
/// browser answers, and a tab vanishing because the catalog shifted would be
/// worse than one that is occasionally thin.
/// The strip, in the original's own order.
pub(super) const TABS: [Tab; 10] = [
    Tab::Search,
    Tab::Pad,
    Tab::Keyboard,
    Tab::Beginner,
    Tab::AllAround,
    Tab::Stamina,
    Tab::Doubles,
    Tab::Years,
    Tab::Rip,
    Tab::Installed,
];

impl Tab {
    /// Whether this tab's list is the site's newest-first page, or a slice of
    /// the catalogue the CSV can answer on its own.
    ///
    /// The distinction is what keeps this screen quick. PAD and YEARS are the
    /// whole catalogue in date order, so they read the page the site hands
    /// over and stop there. KEYBOARD, STAMINA and ALL AROUND are small
    /// closed sets the CSV already knows in full -- about 199, 454 and 752
    /// packs -- built once per catalogue, so paging them would only hide rows
    /// the browser already has.
    const fn is_paged(self) -> bool {
        matches!(self, Self::Pad | Self::Years)
    }

    /// The tab strip's icon, from the original's own `ContentBrowserIcons`.
    ///
    /// The artwork is 96px square and drawn at twelve, which is why the
    /// strip's labels start where they do rather than at the pill's edge.
    pub(super) const fn icon(self) -> &'static str {
        match self {
            Self::Search => "content_browser/search.png",
            Self::Pad => "content_browser/pad.png",
            Self::Keyboard => "content_browser/keyboard.png",
            Self::Beginner => "content_browser/beginner.png",
            Self::Doubles => "content_browser/doubles.png",
            Self::Stamina => "content_browser/stamina.png",
            Self::AllAround => "content_browser/tech.png",
            Self::Years => "content_browser/year.png",
            Self::Rip => "content_browser/rip.png",
            Self::Installed => "content_browser/installed.png",
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Search => "SEARCH",
            Self::Pad => "PAD",
            Self::Keyboard => "KEYBOARD",
            Self::Beginner => "BEGINNER",
            Self::Doubles => "DOUBLES",
            Self::Stamina => "STAMINA",
            Self::AllAround => "ALL AROUND",
            Self::Years => "YEARS",
            Self::Rip => "RIP PACKS",
            Self::Installed => "INSTALLED",
        }
    }

    /// The substyle set the describe service fetches whole for this tab.
    ///
    /// These tabs leave out packs with no banner, so they have to know about
    /// every pack in the set before they can be drawn -- not just the ones
    /// on screen, which is all a per-row lookup would cover.
    pub(super) const fn describe_view(self) -> Option<View> {
        match self {
            Self::Stamina => Some(View::Stamina),
            Self::AllAround => Some(View::AllAround),
            _ => None,
        }
    }

    /// The CSV `Substyle` values this tab selects on.
    ///
    /// ALL AROUND is the original's "tech" bucket: the site's `technical` and
    /// `all around` together. `all around` alone is fifty-odd packs, most of
    /// them a decade old, which is not what the tab is for.
    const fn substyles(self) -> &'static [&'static str] {
        match self {
            Self::Stamina => &["stamina"],
            Self::AllAround => &["technical", "all around"],
            _ => &[],
        }
    }

    /// What an empty list means here, which is never the same thing twice.
    pub(super) const fn empty_message(self) -> &'static str {
        match self {
            Self::Installed => "nothing from this catalogue is in your library yet",
            Self::Search => "nothing matches that search",
            Self::Years => "no packs were added in that year",
            Self::Doubles => "no doubles packs found",
            Self::Beginner => "no beginner-friendly packs found",
            _ => "no packs in this view",
        }
    }
}

/// The question asked on the way out when this session installed packs: the
/// original's reload dialog.
///
/// New packs are not in the song wheel until the library is rescanned, and a
/// reader who downloads a pack and goes straight to play it finds it missing.
/// Asking on the way out, rather than rescanning behind every install, keeps
/// a rescan from racing the next download's unzip -- and says plainly what is
/// about to happen.
#[derive(Clone, Debug, Default)]
pub(super) struct ReloadPrompt {
    /// 0 is "Reload songs", 1 is "Not yet".
    pub(super) choice: usize,
    /// The rescan has been asked for; until it lands the keys answer nothing.
    pub(super) reloading: bool,
    /// The shell has taken the folders and started the rescan, so the next
    /// finish it reports is this one's and not some earlier job's.
    pub(super) started: bool,
    /// What the rescan last said it was on: songs done, songs in all, pack.
    pub(super) progress: Option<(usize, usize, String)>,
}

/// A page turn waiting on the helping it asked for.
///
/// Right on the last page of a list with more to find fetches the next
/// helping. The reader asked to turn the page, not just to fetch, so the turn
/// happens as soon as the new page has a pack on it -- rather than leaving
/// them on the old page wondering whether anything happened.
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingTurn {
    /// The tab it was asked on. A turn for another view is no turn at all.
    pub(super) tab_index: usize,
    /// The page to land on.
    pub(super) page: usize,
    /// Whether the fetch has been seen running, so a fetch that has not
    /// started yet is not mistaken for one that finished short.
    pub(super) saw_loading: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct NavHold {
    pub(super) delta: isize,
    pub(super) held_for: Duration,
    pub(super) since_scroll: Duration,
}

/// Ways of finding a pack in the catalogue, built once per catalogue rather
/// than per lookup.
///
/// The catalogue is nine and a half thousand packs. Every one of these lookups
/// was a linear scan with a `to_lowercase()` allocation per entry, and the
/// library grid did twenty-two of them per frame -- a couple of hundred
/// thousand allocations a frame, which is what a stall is made of.
#[derive(Default)]
pub(super) struct CatalogIndex {
    /// The revision this was built from, so it is rebuilt when the catalogue
    /// changes and not when one of the five other services moves.
    revision: u64,
    by_id: HashMap<u64, usize>,
    /// Exact name, lowercased -- how a library folder is matched to a pack.
    by_lower_name: HashMap<String, usize>,
    /// Alphanumerics only -- how a name from another service is matched, where
    /// punctuation and spacing cannot be relied on to agree.
    by_loose_name: HashMap<String, usize>,
    /// The three views the CSV answers on its own, newest pack first.
    ///
    /// Pack ids are handed out as packs are added, so a higher id is a newer
    /// pack -- the original's own ordering for these tabs, and one that is
    /// known for every pack the moment the catalogue lands. The details
    /// service only ever knows the newest couple of hundred, so ordering by
    /// its dates sorted everything else here by name.
    keyboard: Vec<usize>,
    stamina: Vec<usize>,
    all_around: Vec<usize>,
}

impl CatalogIndex {
    fn rebuild(&mut self, catalog: &[PackInfo], revision: u64) {
        self.revision = revision;
        self.by_id.clear();
        self.by_lower_name.clear();
        self.by_loose_name.clear();
        self.keyboard.clear();
        self.stamina.clear();
        self.all_around.clear();
        self.by_id.reserve(catalog.len());
        self.by_lower_name.reserve(catalog.len());
        self.by_loose_name.reserve(catalog.len());
        for (index, pack) in catalog.iter().enumerate() {
            // First wins: the catalogue has a handful of duplicate names, and
            // the earlier id is the one every other lookup here agrees on.
            self.by_id.entry(pack.id).or_insert(index);
            self.by_lower_name
                .entry(pack.name.to_lowercase())
                .or_insert(index);
            self.by_loose_name
                .entry(normalize_name(pack.name.as_str()))
                .or_insert(index);

            // Stamina and all-around describe pad difficulty, so a keyboard
            // pack has no business in either, whatever its substyle says.
            if matches_type(pack, "keyboard") {
                self.keyboard.push(index);
            } else if Tab::Stamina
                .substyles()
                .iter()
                .any(|wanted| matches_substyle(pack, wanted))
            {
                self.stamina.push(index);
            } else if Tab::AllAround
                .substyles()
                .iter()
                .any(|wanted| matches_substyle(pack, wanted))
            {
                self.all_around.push(index);
            }
        }
        for view in [&mut self.keyboard, &mut self.stamina, &mut self.all_around] {
            view.sort_unstable_by(|a, b| catalog[*b].id.cmp(&catalog[*a].id));
        }
    }

    /// The CSV view for this tab, when it is one.
    fn csv_view(&self, tab: Tab) -> Option<&[usize]> {
        match tab {
            Tab::Keyboard => Some(&self.keyboard),
            Tab::Stamina => Some(&self.stamina),
            Tab::AllAround => Some(&self.all_around),
            _ => None,
        }
    }
}

pub struct State {
    pub active_color_index: i32,
    pub(super) bg: visual_style_bg::State,

    pub(super) snapshot: Arc<Snapshot>,
    pub(super) details: Arc<DetailsSnapshot>,
    pub(super) itgdb: Arc<ItgdbSnapshot>,
    pub(super) page: Arc<PageSnapshot>,
    pub(super) search: Arc<SearchSnapshot>,
    pub(super) beginner: Arc<BeginnerSnapshot>,
    pub(super) built_beginner_revision: u64,
    /// Banners, dates and types for packs no list page described.
    pub(super) describe: Arc<DescribeSnapshot>,
    pub(super) built_describe_revision: u64,
    pub(super) built_describe_views_revision: u64,
    pub(super) popular: Arc<PopularSnapshot>,
    /// Packs whose artwork is not coming. Without this a row cannot tell
    /// "still arriving" from "never arriving", and spins on both.
    pub(super) banner_failed: Arc<HashSet<u64>>,
    /// Artwork the ranking serves in a small size, by pack id. Preferred over
    /// the catalogue's own: a 256px JPEG against most of a megabyte of PNG,
    /// for a card 96px wide.
    pub(super) popular_banner: HashMap<u64, String>,
    /// The ranking's artwork for every pack it ranks, not just the featured
    /// ones. The last resort for a row: the catalogue's own art is preferred
    /// wherever it is known, as the original's rows use it, but most of the
    /// packs the beginner walk turns up are nowhere in the details pages.
    pub(super) popular_art: HashMap<u64, String>,
    /// The (ranking, catalogue) revisions `popular_art` was joined from. The
    /// join normalises two hundred and fifty names, so it is redone when
    /// either side moves -- not on every beginner verdict.
    popular_art_built: (u64, u64),
    pub(super) index: CatalogIndex,
    /// Why each hit matched, for the row that shows it. A result whose reason
    /// is invisible reads as a wrong answer.
    pub(super) search_why: HashMap<u64, String>,
    /// Revisions the visible list was built from, so it is rebuilt when a
    /// service moves and not otherwise.
    pub(super) built_catalog_revision: u64,
    pub(super) built_details_revision: u64,
    pub(super) built_itgdb_revision: u64,
    pub(super) built_search_revision: u64,
    pub(super) built_popular_revision: u64,

    pub(super) tab_index: usize,
    pub(super) zone: Zone,

    /// The featured grid's packs: catalog indices, newest first, limited to
    /// packs that actually have artwork -- a grid of blank cards is worse than
    /// a shorter grid.
    pub(super) featured: Vec<usize>,
    pub(super) featured_index: usize,
    /// The page the grid is showing, as a card offset. Only ever a multiple of
    /// `FEATURED_VISIBLE`: the grid pages, it does not scroll.
    pub(super) featured_window: usize,
    /// Whether the detail page was opened from the grid, so BACK returns there
    /// rather than dumping the reader into the list.
    pub(super) featured_from: bool,

    /// Which chip of the year strip is picked. Slot 0 is the current year and
    /// the last slot is OLDER, exactly as the original's `YearList()`.
    pub(super) year_slot: usize,

    /// Indices into `snapshot.catalog`, in display order.
    pub(super) results: Vec<usize>,
    /// Whether the site has rows past the ones on screen, and this view is one
    /// that reads them in date order.
    pub(super) can_load_more: bool,
    /// Absolute index into `results`. The page is `cursor / ROWS`, so paging
    /// and stepping are the same number and cannot disagree.
    pub(super) cursor: usize,

    /// The doubles view's two columns: itgdb's curated list, then the packs
    /// the site says merely carry a doubles chart.
    pub(super) doubles_left: Vec<usize>,
    pub(super) doubles_right: Vec<usize>,
    /// Whether packs for the curated column are still being looked up. Its
    /// packs join it as their banners are confirmed, so until then it is a
    /// column that is filling in, not one that is short.
    pub(super) doubles_left_waiting: bool,
    pub(super) doubles_column: usize,
    pub(super) doubles_window: [usize; 2],
    pub(super) doubles_row: usize,

    /// The committed query, which is what the list is built from.
    pub(super) query: String,
    /// How long the query has been unchanged, which is what debounces the two
    /// network passes.
    pub(super) query_idle: f32,
    pub(super) caret_elapsed: f32,

    /// The pack the cursor is resting on, and for how long -- see
    /// `SELECTION_DWELL`.
    pub(super) dwell_pack: Option<u64>,
    pub(super) dwell: f32,

    /// The detail page's song list: the window offset and the picked row.
    pub(super) song_window: usize,
    pub(super) song_pick: usize,

    /// What is already in the library. Rebuilt by the shell only when the song
    /// cache changes.
    pub(super) installed: Vec<InstalledPack>,
    /// Absolute index into `installed`. The page is `cursor / INST_ROWS`.
    pub(super) installed_cursor: usize,
    /// The pack a delete has been asked about but not yet confirmed.
    ///
    /// Deleting is the one thing here that cannot be undone, so it is the one
    /// thing that is asked about twice.
    pub(super) removing: Option<String>,
    /// What the last delete did, shown until the reader moves on.
    pub(super) remove_result: Option<String>,
    /// The dialog for changing a library pack's sync, while it is up.
    pub(super) sync_dialog: Option<super::sync_dialog::SyncDialog>,
    /// DeadSync's pack sync review, when the dialog has started a measure.
    pub(super) pack_sync_overlay: crate::screens::pack_sync::OverlayState,
    /// The pack that review is about.
    pub(super) pack_sync_group: Option<String>,
    /// The review's confidence, written by the shell: what a measured offset
    /// needs to be offered.
    pub(super) pack_sync_confidence: u8,
    /// The machine's menu buttons, written by the shell: whether only the
    /// dedicated menu buttons steer menus, and whether only three of them --
    /// see [`three_key`]. The review reads them too.
    pub(super) only_dedicated_menu_buttons: bool,
    pub(super) three_key_navigation: bool,
    /// Whether the engine will actually act on a `Pack.ini` right now. Written
    /// by the shell, because it is a machine setting rather than a fact about
    /// any pack -- and a dialog that does not say this is a dialog that looks
    /// like it did nothing.
    pub(super) pack_ini_offsets_on: bool,

    pub(super) nav_hold: Option<NavHold>,
    /// LEFT+RIGHT held together, as BACK on a three-key cabinet.
    pub(super) menu_lr_chord: crate::screens::input::MenuLrChordTracker,
    /// Per side, where the cursor was before that side's last three-key LEFT
    /// or RIGHT, for the chord to put it back.
    pub(super) three_key_undo: [Option<super::input::NavMark>; 2],
    /// Keyboard presses not yet paired with the character they typed -- see
    /// `input::KeyPress`.
    pub(super) key_presses: Vec<super::input::KeyPress>,
    pub(super) pending_turn: Option<PendingTurn>,
    pub(super) reload_prompt: Option<ReloadPrompt>,
    /// Pack folders installed since the library was last rescanned. Kept
    /// across visits: "Not yet" leaves them for the next way out.
    pub(super) installed_dirs: Vec<PathBuf>,
    /// The chart preview up, or fading out.
    pub(super) preview: Option<super::preview::Preview>,
    /// "Listen or Download?", while it is asked.
    pub(super) song_menu: Option<super::preview::SongMenu>,
    /// The chart preview's and the single songs' latest answers.
    pub(super) song_preview: Arc<PreviewSnapshot>,
    pub(super) song_installs: Arc<SongInstallsSnapshot>,
    /// Seconds into the playing audio file, from the music clock. Only fed
    /// while a preview is playing.
    pub(super) music_time: Option<f32>,
    /// The reader's own noteskin, once it is loaded and its textures are up.
    pub(super) preview_skin: Option<Arc<deadsync_assets::noteskin::Noteskin>>,
    /// That skin's model geometry, built once on the loader's thread and
    /// shared by every note the window draws. Borrowed mutably while drawing,
    /// which only has the state to read.
    pub(super) preview_model_cache: RefCell<ModelMeshCache>,
    /// Why the last preview or song request did not happen, for the song
    /// list's header, as the original shows it.
    pub(super) preview_message: Option<String>,
    /// The single song last asked for, by pack and title: its progress and
    /// how it ended stay in its pack's header whatever row the cursor is on,
    /// where the original holds a window up for it. Replaced by the next
    /// request, and dropped by the next preview.
    pub(super) watched_song: Option<(u64, String, String)>,
    /// Single songs a finished rescan has loaded, by pack and title, so the
    /// reload question counts only the ones still owed. Their install records
    /// outlive the rescan; at most `smo_songs`'s 64 of them.
    pub(super) reloaded_songs: Vec<(u64, String, String)>,
    /// The detail page's cursor is on the pack's download button rather than
    /// on the song list: the original's `detailZone == "download"`, reached by
    /// UP from the first song.
    pub(super) detail_on_button: bool,
    /// Work for the shell: song requests and the music they start and stop.
    pub(super) pending_songs: Vec<super::preview::SongRequest>,
    pub(super) pending_audio: Vec<deadsync_theme::AudioRequest>,
    pub(super) pending_reload_dirs: Vec<PathBuf>,
    /// The Rip Packs tab: its options, which live for the session as the
    /// original's do, and the stage's timeline.
    pub(super) rip: super::rip::Rip,
}

pub fn init() -> State {
    State {
        active_color_index: color::DEFAULT_COLOR_INDEX,
        bg: visual_style_bg::State::new(),
        snapshot: Arc::new(Snapshot::default()),
        details: Arc::new(DetailsSnapshot::default()),
        itgdb: Arc::new(ItgdbSnapshot::default()),
        page: Arc::new(PageSnapshot::default()),
        search: Arc::new(SearchSnapshot::default()),
        beginner: Arc::new(BeginnerSnapshot::default()),
        built_beginner_revision: u64::MAX,
        describe: Arc::new(DescribeSnapshot::default()),
        built_describe_revision: u64::MAX,
        built_describe_views_revision: u64::MAX,
        search_why: HashMap::new(),
        popular: Arc::new(PopularSnapshot::default()),
        banner_failed: Arc::new(HashSet::new()),
        popular_banner: HashMap::new(),
        popular_art: HashMap::new(),
        popular_art_built: (u64::MAX, u64::MAX),
        index: CatalogIndex::default(),
        built_catalog_revision: u64::MAX,
        built_details_revision: u64::MAX,
        built_itgdb_revision: u64::MAX,
        built_search_revision: u64::MAX,
        built_popular_revision: u64::MAX,
        // PAD, not SEARCH: opening the browser should show packs rather than
        // a tab whose whole content is a prompt.
        tab_index: 1,
        zone: Zone::List,
        featured: Vec::new(),
        featured_index: 0,
        featured_window: 0,
        featured_from: false,
        year_slot: 0,
        results: Vec::new(),
        can_load_more: false,
        cursor: 0,
        doubles_left: Vec::new(),
        doubles_right: Vec::new(),
        doubles_left_waiting: false,
        doubles_column: 0,
        doubles_window: [0, 0],
        doubles_row: 0,
        query: String::new(),
        query_idle: f32::MAX,
        caret_elapsed: 0.0,
        dwell_pack: None,
        dwell: 0.0,
        song_window: 0,
        song_pick: 0,
        installed: Vec::new(),
        installed_cursor: 0,
        removing: None,
        remove_result: None,
        sync_dialog: None,
        pack_sync_overlay: crate::screens::pack_sync::OverlayState::Hidden,
        pack_sync_group: None,
        pack_sync_confidence: DEFAULT_PACK_SYNC_CONFIDENCE,
        only_dedicated_menu_buttons: false,
        three_key_navigation: false,
        pack_ini_offsets_on: false,
        nav_hold: None,
        menu_lr_chord: crate::screens::input::MenuLrChordTracker::default(),
        three_key_undo: [None; 2],
        key_presses: Vec::new(),
        pending_turn: None,
        reload_prompt: None,
        installed_dirs: Vec::new(),
        preview: None,
        song_menu: None,
        song_preview: Arc::new(PreviewSnapshot::default()),
        song_installs: Arc::new(SongInstallsSnapshot::default()),
        music_time: None,
        preview_skin: None,
        preview_model_cache: RefCell::new(ModelMeshCache::default()),
        preview_message: None,
        watched_song: None,
        reloaded_songs: Vec::new(),
        detail_on_button: false,
        pending_songs: Vec::new(),
        pending_audio: Vec::new(),
        pending_reload_dirs: Vec::new(),
        rip: super::rip::Rip::default(),
    }
}

/// Entering fresh: keep the catalog, put the reader back at the top of the
/// list rather than inside whichever pack they were last reading.
pub fn on_enter(state: &mut State) {
    // Always the landing tab, and always the top of it.
    //
    // The tab used to survive leaving, which meant coming back from a session
    // that ended on INSTALLED or a half-typed search put the reader somewhere
    // they had not asked to be. Opening the browser is a fresh question.
    state.tab_index = TABS
        .iter()
        .position(|tab| *tab == Tab::Pad)
        .unwrap_or_default();
    state.query.clear();
    state.query_idle = f32::MAX;
    state.search_why.clear();
    state.year_slot = 0;
    state.cursor = 0;
    state.nav_hold = None;
    state.menu_lr_chord = crate::screens::input::MenuLrChordTracker::default();
    state.three_key_undo = [None; 2];
    state.key_presses.clear();
    state.caret_elapsed = 0.0;
    state.reload_prompt = None;
    state.pending_turn = None;
    state.preview = None;
    state.song_menu = None;
    state.preview_message = None;
    state.watched_song = None;
    state.music_time = None;
    state.song_window = 0;
    state.song_pick = 0;
    state.detail_on_button = false;
    // A confirm that was left open is not still being asked.
    state.removing = None;
    state.remove_result = None;
    state.sync_dialog = None;
    // A review left running was cancelled by the shell on the way out.
    state.pack_sync_overlay = crate::screens::pack_sync::OverlayState::Hidden;
    state.pack_sync_group = None;
    // The rip's options and the pack on its table stay, as the original's
    // do; a picker or a prompt left open is not still being asked.
    super::rip::on_enter(&mut state.rip);
    // The tab survives leaving and coming back, so the landing zone has to
    // follow it: two of the tabs do not have a single list to land in, and
    // dropping the cursor into one that is not drawn strands it.
    // The cursor starts on the tab strip, not in the list.
    //
    // The first question this screen asks is which of eight views you want,
    // and the strip is where that is answered. Landing in the list instead
    // put the cursor on a pack before the reader had said they wanted packs,
    // and made the tabs something you had to climb back up to find.
    state.zone = Zone::Tabs;
    rebuild_results(state, None);
}

pub fn update(state: &mut State, delta_time: f32) {
    if delta_time <= 0.0 || !delta_time.is_finite() {
        return;
    }
    super::input::age_key_presses(state, delta_time);
    super::rip::update(state, delta_time);
    super::sync_dialog::tick(state);
    // While the pack sync review is up it is the screen: nothing behind it
    // moves.
    if super::sync_dialog::overlay_visible(state) {
        if crate::screens::pack_sync::update(&mut state.pack_sync_overlay, delta_time) {
            state
                .pending_audio
                .push(deadsync_theme::AudioRequest::PlaySfx(
                    "assets/sounds/change.ogg",
                ));
        }
        return;
    }
    state.caret_elapsed += delta_time;
    state.query_idle += delta_time;
    super::input::repeat_nav_hold(state, delta_time);
    super::preview::update(state, delta_time);

    // Reset the dwell whenever the cursor lands on a different pack, so the
    // timer measures rest rather than elapsed time on the screen.
    let here = focused_pack(state).map(|pack| pack.id);
    if here == state.dwell_pack {
        state.dwell += delta_time;
    } else {
        state.dwell_pack = here;
        state.dwell = 0.0;
    }
}

/// Everything the browser reads, handed over together.
///
/// Six independent services publish on their own threads and the browser is a
/// pure reader of all of them. Passing them as one value rather than as six
/// arguments keeps the handoff honest: they are one frame's worth of the
/// world, and taking them apart at the call site is how they drift.
pub struct Services {
    pub catalog: Arc<Snapshot>,
    pub details: Arc<DetailsSnapshot>,
    pub itgdb: Arc<ItgdbSnapshot>,
    pub page: Arc<PageSnapshot>,
    pub search: Arc<SearchSnapshot>,
    pub popular: Arc<PopularSnapshot>,
    pub beginner: Arc<BeginnerSnapshot>,
    pub describe: Arc<DescribeSnapshot>,
    /// The chart preview's answer and the single songs on their way in.
    pub song_preview: Arc<PreviewSnapshot>,
    pub song_installs: Arc<SongInstallsSnapshot>,
    /// The rip on the table and its keep, and the charters the author
    /// picker offers.
    pub rip: Arc<RipSnapshot>,
    pub rip_authors: Arc<AuthorsSnapshot>,
    /// Artwork that is not coming, so a row can stop waiting for it.
    pub banner_failed: Arc<HashSet<u64>>,
    /// Whether `MachinePackIniOffsets` is on. Off by default, and while it is
    /// off a pack's `Pack.ini` sync value changes nothing at all.
    pub pack_ini_offsets_on: bool,
    /// The pack sync review's confidence: what a measured offset needs.
    pub pack_sync_confidence: u8,
    /// The machine's menu buttons: whether only the dedicated menu buttons
    /// steer menus, and whether only three of them. The browser and its pack
    /// sync review both answer to them.
    pub only_dedicated_menu_buttons: bool,
    pub three_key_navigation: bool,
}

impl Services {
    #[must_use]
    pub fn from_host(
        host: deadsync_theme::service_screens::BrowserServicesView<
            deadsync_online::ContentBrowserSnapshots,
        >,
    ) -> Self {
        let online = host.online;
        Self {
            catalog: online.catalog,
            details: online.details,
            itgdb: online.itgdb,
            page: online.page,
            search: online.search,
            popular: online.popular,
            beginner: online.beginner,
            describe: online.describe,
            song_preview: online.song_preview,
            song_installs: online.song_installs,
            rip: online.rip,
            rip_authors: online.rip_authors,
            banner_failed: online.banner_failed,
            pack_ini_offsets_on: host.pack_ini_offsets_on,
            pack_sync_confidence: host.pack_sync_confidence,
            only_dedicated_menu_buttons: host.only_dedicated_menu_buttons,
            three_key_navigation: host.three_key_navigation,
        }
    }
}

impl Default for Services {
    fn default() -> Self {
        Self {
            catalog: Arc::new(Snapshot::default()),
            details: Arc::new(DetailsSnapshot::default()),
            itgdb: Arc::new(ItgdbSnapshot::default()),
            page: Arc::new(PageSnapshot::default()),
            search: Arc::new(SearchSnapshot::default()),
            popular: Arc::new(PopularSnapshot::default()),
            beginner: Arc::new(BeginnerSnapshot::default()),
            describe: Arc::new(DescribeSnapshot::default()),
            song_preview: Arc::new(PreviewSnapshot::default()),
            song_installs: Arc::new(SongInstallsSnapshot::default()),
            rip: Arc::new(RipSnapshot::default()),
            rip_authors: Arc::new(AuthorsSnapshot::default()),
            banner_failed: Arc::new(HashSet::new()),
            pack_ini_offsets_on: false,
            pack_sync_confidence: DEFAULT_PACK_SYNC_CONFIDENCE,
            only_dedicated_menu_buttons: false,
            three_key_navigation: false,
        }
    }
}

/// The review's confidence until the shell says otherwise: the machine
/// default for Null-or-Die.
const DEFAULT_PACK_SYNC_CONFIDENCE: u8 = 80;

/// The shell's per-frame handoff.
pub fn sync_stepmaniaonline(
    state: &mut State,
    services: Services,
    ready_song_dirs: Vec<PathBuf>,
    installed_groups: Option<Vec<InstalledPack>>,
) {
    let Services {
        catalog,
        details,
        itgdb,
        page,
        search,
        popular,
        beginner,
        describe,
        song_preview,
        song_installs,
        rip,
        rip_authors,
        banner_failed,
        pack_ini_offsets_on,
        pack_sync_confidence,
        only_dedicated_menu_buttons,
        three_key_navigation,
    } = services;
    state.pack_sync_confidence = pack_sync_confidence;
    state.only_dedicated_menu_buttons = only_dedicated_menu_buttons;
    state.three_key_navigation = three_key_navigation;
    state.song_preview = song_preview;
    state.song_installs = song_installs;
    super::preview::sync(state);
    super::rip::sync(&mut state.rip, rip, rip_authors);
    state.banner_failed = banner_failed;
    state.pack_ini_offsets_on = pack_ini_offsets_on;
    // A view landing changes which packs a list holds. A lookup landing only
    // changes how a row is drawn -- except in the curated doubles column,
    // whose packs join it as their banners are confirmed.
    let views_moved = describe.views_revision != state.built_describe_views_revision;
    let described_moved = describe.revision != state.built_describe_revision;
    state.describe = describe;

    let selected_id = selected_pack(state).map(|pack| pack.id);
    let moved = catalog.revision != state.built_catalog_revision
        || details.revision != state.built_details_revision
        || itgdb.revision != state.built_itgdb_revision
        || search.revision != state.built_search_revision
        || views_moved
        || popular.revision != state.built_popular_revision
        || beginner.revision != state.built_beginner_revision;
    state.snapshot = catalog;
    state.details = details;
    state.itgdb = itgdb;
    state.search = search;
    state.popular = popular;
    state.beginner = beginner;

    // A new pack page means a new song list, so the reader starts at its top
    // rather than at a row number left over from the pack before.
    if page.pack_id != state.page.pack_id {
        state.song_window = 0;
        state.song_pick = 0;
        state.detail_on_button = false;
    }
    state.page = page;

    // The lookups everything else here is built on. Rebuilt only when the
    // catalogue itself moves -- not when one of the other five services does,
    // and never per row.
    if state.index.revision != state.snapshot.revision || state.index.by_id.is_empty() {
        let catalog = Arc::clone(&state.snapshot.catalog);
        state
            .index
            .rebuild(catalog.as_ref(), state.snapshot.revision);
    }

    // None means the library has not changed, so the names we have still hold.
    let installed_changed = installed_groups.is_some();
    if let Some(groups) = installed_groups {
        state.installed = groups;
    }

    if moved || installed_changed {
        rebuild_featured(state);
        rebuild_results(state, selected_id);
        rebuild_doubles(state);
        state.built_catalog_revision = state.snapshot.revision;
        state.built_details_revision = state.details.revision;
        state.built_itgdb_revision = state.itgdb.revision;
        state.built_search_revision = state.search.revision;
        state.built_popular_revision = state.popular.revision;
        state.built_beginner_revision = state.beginner.revision;
        state.built_describe_revision = state.describe.revision;
    } else if described_moved && doubles_showing(state) {
        rebuild_doubles(state);
        state.built_describe_revision = state.describe.revision;
    }
    // Only consumed where the doubles columns were rebuilt from it, so
    // lookups that land while another tab is open are still news when the
    // doubles tab shows again.
    state.built_describe_views_revision = state.describe.views_revision;

    settle_pending_turn(state);

    for dir in ready_song_dirs {
        if !state.installed_dirs.contains(&dir) {
            state.installed_dirs.push(dir);
        }
    }
}

/// Whether a chart preview is up. The shell feeds the music clock and loads
/// the reader's noteskin only while it is.
pub fn preview_active(state: &State) -> bool {
    state.preview.is_some()
}

/// Seconds into the playing audio file, from the music clock.
pub fn set_music_time(state: &mut State, seconds: Option<f32>) {
    state.music_time = seconds;
}

/// The reader's noteskin, once loaded with its textures resident, and the
/// model geometry built for it off the game thread -- handed over once, with
/// the first frame the skin is. A skin that arrives without one gets an empty
/// cache, which builds each model the first time it is drawn and keeps it.
pub fn set_preview_skin(
    state: &mut State,
    skin: Option<Arc<deadsync_assets::noteskin::Noteskin>>,
    models: Option<super::chart_window::PreviewSkinModels>,
) {
    let changed = match (&state.preview_skin, &skin) {
        (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
        (None, None) => false,
        _ => true,
    };
    if let Some(models) = models {
        *state.preview_model_cache.get_mut() = models.into_cache();
    } else if changed {
        *state.preview_model_cache.get_mut() = ModelMeshCache::default();
    }
    state.preview_skin = skin;
}

/// Previews and single songs the page asked for since the last frame.
pub fn take_song_requests(state: &mut State) -> Vec<super::preview::SongRequest> {
    std::mem::take(&mut state.pending_songs)
}

/// Music the preview started or stopped since the last frame.
pub fn take_audio_requests(state: &mut State) -> Vec<deadsync_theme::AudioRequest> {
    std::mem::take(&mut state.pending_audio)
}

/// A song request `smo_songs` refused, in its own words.
pub fn song_request_refused(state: &mut State, reason: String) {
    state.preview_message = Some(reason);
}

/// Song directories the shell should rescan, taken rather than borrowed so the
/// caller cannot process the same install twice. Only ever filled when the
/// reader says "Reload songs" on the way out.
pub fn take_pending_reload_dirs(state: &mut State) -> Vec<PathBuf> {
    let dirs = std::mem::take(&mut state.pending_reload_dirs);
    if !dirs.is_empty()
        && let Some(prompt) = state.reload_prompt.as_mut()
    {
        prompt.started = true;
    }
    dirs
}

/// The rescan's progress, for the dialog that asked for it.
///
/// Returns whether the rescan this screen started has finished -- the shell
/// then refreshes the song wheel and takes the reader out, as the original
/// does. A finish from some earlier job, before this one was handed over, is
/// not this one's.
pub fn sync_reload_events(
    state: &mut State,
    events: impl IntoIterator<Item = ContentReloadEvent>,
) -> bool {
    let mut finished = false;
    for event in events {
        let Some(prompt) = state.reload_prompt.as_mut().filter(|prompt| prompt.started) else {
            continue;
        };
        match event {
            ContentReloadEvent::Song {
                done, total, pack, ..
            } => prompt.progress = Some((done, total, pack)),
            ContentReloadEvent::Finished { .. } => finished = true,
            _ => {}
        }
    }
    if finished {
        state.reload_prompt = None;
        state.installed_dirs.clear();
        // Every single song in so far is loaded now. Remembered by name, not
        // counted: `smo_songs` drops old records past 64, and a count
        // would then hide a song that is new. Rebuilt rather than added to,
        // so a song whose record has gone is forgotten here too.
        let installs = Arc::clone(&state.song_installs.installs);
        state.reloaded_songs.clear();
        state.reloaded_songs.extend(
            installs
                .iter()
                .filter(|install| {
                    install.phase == deadsync_online::smo_songs::SongInstallPhase::Installed
                })
                .map(|install| {
                    (
                        install.pack_id,
                        install.title.clone(),
                        install.artist.clone(),
                    )
                }),
        );
    }
    finished
}

/// Whether a pack is still on its way in. The reload is not offered then: it
/// would race the unzip and miss the pack.
pub(super) fn downloads_active(state: &State) -> bool {
    state.snapshot.installs.iter().any(|install| {
        matches!(
            install.phase,
            InstallPhase::Queued | InstallPhase::Downloading | InstallPhase::Extracting
        )
    })
}

/// The shell's answer to a delete request.
///
/// Reported rather than assumed: a pack can be partly deleted -- a song whose
/// audio is still open will not go -- and the grid must say so instead of
/// quietly showing one fewer row.
pub fn finish_pack_deletion(state: &mut State, result: Result<usize, String>) {
    state.removing = None;
    state.remove_result = Some(match result {
        Ok(0) => crate::i18n::tr("ContentBrowser", "MessageNothingWasDeleted").to_string(),
        Ok(1) => crate::i18n::tr("ContentBrowser", "MessageDeleted1SongFolder").to_string(),
        Ok(count) => crate::i18n::tr_fmt("ContentBrowser", "MessageDeletedCountSongFolders", &[("count", &(count).to_string())]).to_string(),
        Err(error) => crate::i18n::tr_fmt("ContentBrowser", "MessageCouldNotDeleteError", &[("error", &(error).to_string())]).to_string(),
    });
    state.installed_cursor = state
        .installed_cursor
        .min(state.installed.len().saturating_sub(1));
}

/// The query the shell should be running.
///
/// `None` while the reader is still typing. Every keystroke is a different
/// query, and running the two network passes on each of them would be eight
/// searches for an eight-letter charter's name. The catalogue's own names are
/// matched locally in the meantime, so the list still answers instantly.
pub fn wanted_search(state: &State) -> Option<&str> {
    (state.query_idle >= SEARCH_DEBOUNCE).then_some(state.query.as_str())
}

/// The packs the beginner walk should consider, in the order it should
/// consider them.
///
/// Popularity order, because a beginner is better served by a pack people
/// actually play. Two kinds are dropped before a request is spent on them:
/// one the site calls stamina cannot be mostly easy charts, and one it calls
/// mods is not a difficulty at all.
pub fn beginner_candidates(state: &State) -> Vec<u64> {
    let mut out = Vec::new();
    for entry in state.popular.packs.iter() {
        let Some(index) = state
            .index
            .by_loose_name
            .get(&normalize_name(entry.name.as_str()))
            .copied()
        else {
            continue;
        };
        let pack = &state.snapshot.catalog[index];
        let substyle = pack
            .substyle
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_lowercase();
        if substyle == "stamina" || substyle == "mods" {
            continue;
        }
        let details = state.details.by_id.get(&pack.id);
        if !details.is_none_or(PackDetails::is_dance_only) || matches_type(pack, "keyboard") {
            continue;
        }
        // A beginner list is a main list, and those only hold packs with a
        // banner -- so no page read is spent deciding one that could not be
        // shown anyway.
        if !has_banner(state, pack.id) {
            continue;
        }
        out.push(pack.id);
    }
    out
}

/// Whether the beginner view is the one showing.
pub fn beginner_showing(state: &State) -> bool {
    tab(state) == Tab::Beginner && state.query.is_empty()
}

/// Whether the first beginner walk should be started.
///
/// Only while its own tab is open. Reading a pack page per candidate is the
/// most expensive thing this screen does, and doing it for a view nobody is
/// looking at would spend thirty requests on nothing.
///
/// Only the first walk starts here; every later helping is asked for. So this
/// goes false the moment the walk leaves Idle, which also keeps the shell from
/// rebuilding the candidate list on every frame the tab is open. And it waits
/// for the catalogue: a walk over no candidates would finish at once as
/// "exhausted" and never be tried again.
pub fn wants_beginner_walk(state: &State) -> bool {
    beginner_showing(state)
        && state.beginner.phase == BeginnerPhase::Idle
        && !state.popular.packs.is_empty()
        && !state.index.by_id.is_empty()
}

/// Whether the beginner list is still being assembled, with nothing to say
/// about it yet other than that it is coming.
///
/// Idle counts only while the popularity list it walks is still on its way.
/// If that failed, nothing is coming, and the view has to say so rather than
/// spin until the screen closes.
pub(super) fn beginner_building(state: &State) -> bool {
    beginner_showing(state)
        && match state.beginner.phase {
            BeginnerPhase::Loading => true,
            BeginnerPhase::Idle => matches!(
                state.popular.phase,
                PopularPhase::Idle | PopularPhase::Loading
            ),
            BeginnerPhase::Ready | BeginnerPhase::Error => false,
        }
}

/// Whether the year view is still filling itself in.
///
/// Keyed on there being more to fetch, not on a request being in flight. The
/// view pulls one page per round trip, so a "loading" indicator that follows
/// the request blinks on and off several times a second -- with the header
/// text swapping under it each time. This stays lit for the whole walk and
/// goes out once, at the end.
pub(super) fn year_indexing(state: &State) -> bool {
    years_showing(state) && (state.details.has_more || state.details.phase == DetailsPhase::Loading)
}

/// Whether this view wants the next page fetched without being asked.
///
/// The year strip is the case: its buckets are spread across the whole
/// catalogue, so a single page answers only the newest weeks. It fills itself
/// in the background -- one page at a time, with the progress bar beside the
/// heading saying so -- rather than making the reader press for more.
pub fn wants_more_pages(state: &State) -> bool {
    years_showing(state) && state.details.has_more
}

/// Whether the search is still bringing passes in. The name pass answers
/// immediately; the two that need the network land after it.
pub(super) fn search_running(state: &State) -> bool {
    !state.query.is_empty()
        && state.search.query == state.query
        && state.search.phase == SearchPhase::Loading
}

/// Whether more matched than the search will show.
pub(super) fn search_capped(state: &State) -> bool {
    state.search.query == state.query && state.search.capped
}

/// The pack whose page the shell should be reading, if any.
///
/// The detail page always wants one. A list only wants one once the cursor has
/// come to rest, which is what keeps scrolling free.
pub fn wanted_pack_page(state: &State) -> Option<u64> {
    if state.zone != Zone::Detail && state.dwell < SELECTION_DWELL {
        return None;
    }
    focused_pack(state).map(|pack| pack.id)
}

pub(super) fn tab(state: &State) -> Tab {
    TABS[state.tab_index.min(TABS.len() - 1)]
}

/// Whether the featured grid is on screen.
///
/// The original's `GridShowing()`: not the keyboard tab, no search running,
/// and the plain list rather than one of the views that replaces it.
pub(super) fn grid_showing(state: &State) -> bool {
    tab(state) == Tab::Pad && state.query.is_empty() && !state.featured.is_empty()
}

/// Whether the grid can take the cursor. A grid mid-load with no drawn cards
/// deliberately is not landable.
pub(super) fn grid_landable(state: &State) -> bool {
    grid_showing(state)
}

/// Whether typing goes into a search box the reader can see.
///
/// True whenever the SEARCH tab is the one open. There is no prompt to open
/// and nothing to press first: the box is the tab, so a reader who arrives
/// there and types is already searching.
pub(super) fn search_field_showing(state: &State) -> bool {
    tab(state) == Tab::Search
}

/// Whether the keyboard is typing into the search box: the reader is in its
/// results. On the tab strip above them the keys are the pad's, so a key
/// bound to LEFT or RIGHT can leave the tab it arrived on.
pub(super) fn typing_search(state: &State) -> bool {
    search_field_showing(state) && state.zone == Zone::List
}

/// Whether the cabinet steers with only the three dedicated menu buttons:
/// MenuLeft, MenuRight and START, with LEFT+RIGHT together for BACK. DeadSync
/// asks for both settings before any menu works this way, as the pack sync
/// review does.
pub(super) const fn three_key(state: &State) -> bool {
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
pub(super) fn band(state: &State) -> Option<(&'static str, &'static str)> {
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
pub(super) fn more_loading(state: &State) -> bool {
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
pub(super) fn at_list_end(state: &State) -> bool {
    state.can_load_more && (state.results.is_empty() || state.cursor + 1 == state.results.len())
}

/// Carry out a waiting page turn once its page has a pack on it, or drop it
/// when the reader has gone elsewhere or the fetch finished without one.
fn settle_pending_turn(state: &mut State) {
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
pub(super) fn more_mark(state: &State) -> Option<bool> {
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
pub(super) fn awaiting_order(state: &State) -> bool {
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
pub(super) fn band_showing(state: &State) -> bool {
    band(state).is_some()
}

/// How many packs the band should say it found.
pub(super) fn band_count(state: &State) -> usize {
    if doubles_showing(state) {
        state.doubles_left.len() + state.doubles_right.len()
    } else {
        state.results.len()
    }
}

/// The doubles view replaces the single list entirely.
pub(super) fn doubles_showing(state: &State) -> bool {
    tab(state) == Tab::Doubles && state.query.is_empty()
}

pub(super) fn years_showing(state: &State) -> bool {
    tab(state) == Tab::Years && state.query.is_empty()
}

/// The library grid replaces the single list entirely, the way doubles does.
pub(super) fn installed_showing(state: &State) -> bool {
    tab(state) == Tab::Installed && state.query.is_empty()
}

/// Whether the Rip Packs tab is the one open. It never has a query: typing
/// on it does not carry the reader to SEARCH.
pub fn rip_showing(state: &State) -> bool {
    tab(state) == Tab::Rip
}

pub(super) const fn installed_page(state: &State) -> usize {
    state.installed_cursor / lo::INST_ROWS
}

pub(super) fn installed_pages(state: &State) -> usize {
    state.installed.len().div_ceil(lo::INST_ROWS).max(1)
}

/// The cell the library cursor is on, as the (page, column, row) it really is.
pub(super) const fn installed_cell(state: &State) -> (usize, usize) {
    let slot = state.installed_cursor % lo::INST_ROWS;
    (slot / lo::INST_PER_COL, slot % lo::INST_PER_COL)
}

/// Move to an absolute (page, column, row). False when nothing is there,
/// which is what makes the edges of the grid feel solid.
pub(super) fn installed_goto(state: &mut State, page: isize, column: isize, row: isize) -> bool {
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
pub(super) fn installed_at(state: &State) -> Option<&InstalledPack> {
    state.installed.get(state.installed_cursor)
}

/// The catalogue's record for a library pack, when it has one -- which is
/// where the artwork, the size and the date come from.
pub(super) fn installed_catalog_entry<'a>(
    state: &'a State,
    entry: &InstalledPack,
) -> Option<&'a PackInfo> {
    let index = *state.index.by_lower_name.get(entry.lower.as_str())?;
    state.snapshot.catalog.get(index)
}

/// Rows the list has room for. Fixed at seven, as the original: `ROW_H = 35`
/// exists precisely so that seven of them clear `CONTENT_BOT` in both the
/// tall and the tight layout.
pub(super) const fn visible_rows() -> usize {
    lo::ROWS
}

/// Which page of the list the cursor is on.
pub(super) const fn list_page(state: &State) -> usize {
    state.cursor / lo::ROWS
}

pub(super) fn total_pages(state: &State) -> usize {
    row_count(state).div_ceil(lo::ROWS).max(1)
}

/// The first result on the current page.
pub(super) const fn window_start(state: &State) -> usize {
    list_page(state) * lo::ROWS
}

/// The grid cursor as the (page, row, column) it really is.
///
/// The original's comment is the whole design: "A page is the whole grid, so
/// Left/Right walk a row and carry to the next page rather than wrapping into
/// the row below; Up/Down are the only way between the two rows."
pub(super) const fn featured_row_col(state: &State) -> (usize, usize) {
    let slot = state.featured_index.saturating_sub(state.featured_window);
    (slot / FEATURED_COLUMNS, slot % FEATURED_COLUMNS)
}

pub(super) const fn featured_page(state: &State) -> usize {
    state.featured_window / FEATURED_VISIBLE
}

/// Move to an absolute (page, row, column). False when nothing is there,
/// which is what makes the edges of the grid feel solid.
pub(super) fn featured_goto(state: &mut State, page: isize, row: isize, column: isize) -> bool {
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
pub(super) fn featured_pack(state: &State) -> Option<&PackInfo> {
    let index = *state.featured.get(state.featured_index)?;
    state.snapshot.catalog.get(index)
}

/// The pack the reader is acting on, whichever zone they are in.
pub(super) fn focused_pack(state: &State) -> Option<&PackInfo> {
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

pub(super) fn selected_pack(state: &State) -> Option<&PackInfo> {
    let index = *state.results.get(state.cursor)?;
    state.snapshot.catalog.get(index)
}

/// One doubles column's list.
pub(super) fn doubles_column(state: &State, column: usize) -> &[usize] {
    if column == 1 {
        state.doubles_right.as_slice()
    } else {
        state.doubles_left.as_slice()
    }
}

/// The absolute index the doubles cursor sits at within its column.
pub(super) const fn doubles_cursor(state: &State) -> usize {
    state.doubles_window[if state.doubles_column == 1 { 1 } else { 0 }] + state.doubles_row
}

pub(super) fn doubles_pack(state: &State) -> Option<&PackInfo> {
    let column = doubles_column(state, state.doubles_column);
    let index = *column.get(doubles_cursor(state))?;
    state.snapshot.catalog.get(index)
}

pub(super) fn details_for<'a>(state: &'a State, pack: &PackInfo) -> Option<&'a PackDetails> {
    state
        .details
        .by_id
        .get(&pack.id)
        .or_else(|| state.describe.get(pack.id))
}

/// The year a strip slot stands for. `None` is the OLDER bucket, which is the
/// last slot and holds everything before the floor.
pub(super) fn year_at(slot: usize) -> Option<u16> {
    let slots = lo::year_slots();
    if slot + 1 >= slots {
        return None;
    }
    Some(lo::current_year() - slot as u16)
}

pub(super) fn year_label(slot: usize) -> String {
    match year_at(slot) {
        Some(year) => year.to_string(),
        None => crate::i18n::tr("ContentBrowser", "MessageOLDER").to_string(),
    }
}

/// The grid's packs: the most played, per arrowcloud's ranking.
///
/// The catalogue can say what is new. It has no play data at all, so it cannot
/// say what is worth playing -- which is why the strip is sourced from
/// somewhere else entirely and joined back by name. When that service is
/// unreachable the strip falls back to the newest packs with artwork, because
/// a strip of something beats a hole in the screen.
fn rebuild_featured(state: &mut State) {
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
pub(super) fn featured_heading(state: &State) -> &'static str {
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
fn rebuild_doubles(state: &mut State) {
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
fn doubles_unknown(state: &State) -> impl Iterator<Item = &PackInfo> {
    let catalog = &state.snapshot.catalog;
    state
        .itgdb
        .dedicated
        .iter()
        .filter_map(|name| state.index.by_loose_name.get(name).copied())
        .filter_map(|index| catalog.get(index))
        .filter(|pack| !banner_known(state, pack.id))
}

pub(super) fn clamp_doubles(state: &mut State) {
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
pub(super) fn rebuild_results(state: &mut State, keep_id: Option<u64>) {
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

fn matches_type(pack: &PackInfo, wanted: &str) -> bool {
    pack.pack_type
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(wanted))
}

fn matches_substyle(pack: &PackInfo, wanted: &str) -> bool {
    pack.substyle
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(wanted))
}

pub(super) fn clamp_cursor(state: &mut State) {
    let last = state.results.len();
    if last == 0 {
        state.cursor = 0;
        return;
    }
    state.cursor = state.cursor.min(last - 1);
}

/// Rows the list has. The "more" mark is not one of them.
pub(super) fn row_count(state: &State) -> usize {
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
pub(super) fn banner_key(pack_id: u64) -> String {
    format!("smo-banner/{pack_id}")
}

/// Whether this artwork is never arriving, as opposed to not having arrived.
///
/// The two look identical to a row, and drawing the same wheel for both means
/// a pack whose banner 404s spins for as long as the screen is open.
pub(super) fn banner_is_lost(state: &State, key: u64) -> bool {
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
pub(super) fn banner_expected(state: &State, pack_id: u64) -> bool {
    banner_url_for(state, pack_id).is_some()
        || state.describe.pending.contains(&pack_id)
        || (query_unsettled(state) && !banner_known(state, pack_id))
}

/// Whether the reader is still typing. The list is then the catalogue's own
/// name matches for a query about to change -- not rows worth asking the site
/// about, one lookup per keystroke.
fn query_unsettled(state: &State) -> bool {
    !state.query.is_empty() && state.query_idle < SEARCH_DEBOUNCE
}

/// Whether this pack has a banner to show.
pub(super) fn has_banner(state: &State, pack_id: u64) -> bool {
    banner_url_for(state, pack_id).is_some()
}

/// Whether anything has said whether this pack has a banner, either way.
fn banner_known(state: &State, pack_id: u64) -> bool {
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
fn want<'a>(state: &State, out: &mut Vec<(u64, &'a str)>, pack: &'a PackInfo) {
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
pub(super) fn banner_url_for(state: &State, pack_id: u64) -> Option<&str> {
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
pub(super) fn song_art_key(url: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    hasher.finish() | (1 << 63)
}

/// Whether itgdb files this pack under its doubles category, as opposed to it
/// merely containing a doubles chart.
pub(super) fn is_dedicated_doubles(state: &State, pack: &PackInfo) -> bool {
    state.itgdb.is_dedicated(pack.name.as_str())
}

pub(super) fn is_installed(state: &State, pack: &PackInfo) -> bool {
    // The library is tens of packs where the catalogue is thousands, so this
    // is the cheap direction to scan -- but the name is lowercased once per
    // call rather than once per library entry.
    let lower = pack.name.to_lowercase();
    state.installed.iter().any(|entry| entry.lower == lower)
}

/// The install queue's view of one pack, if it is in it.
pub(super) fn install_for<'a>(
    state: &'a State,
    pack: &PackInfo,
) -> Option<&'a deadsync_online::stepmaniaonline::InstallSnapshot> {
    state
        .snapshot
        .installs
        .iter()
        .find(|install| install.pack_id == pack.id)
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;


#[cfg(test)]
#[path = "banner_requests_perf.rs"]
mod banner_requests_perf_tests;
