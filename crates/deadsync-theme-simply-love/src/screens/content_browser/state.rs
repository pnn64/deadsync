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
use super::{chart_window, preview, rip};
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


mod queries;
mod rebuild;
mod services;

pub(super) use self::queries::*;
pub(super) use self::rebuild::*;
pub(super) use self::services::*;
pub use self::queries::rip_showing;
pub use self::rebuild::{wanted_banners, wanted_descriptions, wanted_view};
pub use self::services::{
    Services, beginner_candidates, beginner_showing, finish_pack_deletion, preview_active,
    set_music_time, set_preview_skin, song_request_refused, sync_reload_events,
    sync_stepmaniaonline, take_audio_requests, take_pending_reload_dirs, take_song_requests,
    wanted_pack_page, wanted_search, wants_beginner_walk, wants_more_pages,
};

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "banner_requests_perf.rs"]
mod banner_requests_perf_tests;
