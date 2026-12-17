mod downloads;
mod leaderboard;
mod menu;
mod replay;
mod song_search;
mod srpg_shop;

pub use downloads::{
    DownloadsInputOutcome, DownloadsOverlayState, DownloadsOverlayStateData,
    handle_downloads_input, hide_downloads_overlay, push_downloads_overlay, show_downloads_overlay,
    update_downloads_overlay,
};
pub use leaderboard::{
    LeaderboardInputOutcome, LeaderboardOverlayState, LeaderboardOverlayStateData,
    LeaderboardSideState, handle_leaderboard_input, hide_leaderboard_overlay,
    leaderboard_runtime_request, push_leaderboard_overlay, show_leaderboard_overlay,
    sync_leaderboard_overlay, update_leaderboard_overlay,
};
pub use menu::{
    CategoryItemLists as MenuLists, Entry, FOCUS_TWEEN_SECONDS, InputOutcome, RenderParams,
    VisibleState as MenuState, handle_input, move_selection, open, push_overlay,
};
pub use replay::{
    REPLAY_FOCUS_TWEEN_SECONDS, REPLAY_INPUT_LOCK_SECONDS, REPLAY_MAX_ENTRIES, ReplayInputOutcome,
    ReplayOverlayState, ReplayOverlayStateData, ReplayStartPayload, begin_replay_overlay,
    handle_replay_input, push_replay_overlay, update_replay_overlay,
};
pub use song_search::{
    SONG_SEARCH_MAX_LEN, SONG_SEARCH_MAX_RESULTS, SongSearchCompletion, SongSearchIndex,
    SongSearchMatch, SongSearchOpen, SongSearchScope, SongSearchState, begin_song_search,
    build_pack_matches, build_song_matches, build_song_search_index, clean_search_title,
    push_song_search_overlay, song_search_add_text, song_search_backspace, song_search_completion,
    song_search_delete_word, song_search_focused_match, song_search_move,
    song_search_query_completed_with, song_search_shown, update_song_search,
};
pub use srpg_shop::{
    SrpgShopDownload, SrpgShopInputOutcome, SrpgShopOverlayState, SrpgShopOverlayStateData,
    handle_srpg_shop_input, hide_srpg_shop_overlay, move_srpg_shop_selection,
    page_srpg_shop_selection, push_srpg_shop_overlay, show_srpg_shop_overlay,
    update_srpg_shop_overlay,
};

use deadlib_present::actors::Actor;
use deadlib_present::actors::TextContent;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    BackToMain,
    SortBySeries,
    SortByGroup,
    SortByTitle,
    SortByArtist,
    SortByBpm,
    SortByLength,
    SortByMeter,
    SortByPopularity,
    SortByRecent,
    SortByGenre,
    SortByTopGrades,
    SortByPopularityP1,
    SortByPopularityP2,
    SortByRecentP1,
    SortByRecentP2,
    SortByTopGradesP1,
    SortByTopGradesP2,
    SortByPlaylist(String),
    /// Requestline: show the requests on the wheel, on the next playable one.
    PlayNextRequest,
    /// Requestline: open or close requests on the page.
    ToggleRequests,
    /// Requestline: take the request the wheel is on off the queue.
    CancelRequest,
    /// Requestline is not connected; the item only explains why.
    RequestlineStatus,
    /// Apply a pad-config preset/profile to a physical pad (quick recall).
    /// `preset` distinguishes a built-in preset name from a saved config name.
    ApplyPadProfile {
        p2: bool,
        preset: bool,
        name: String,
        /// Whether this preset/config is the one currently applied to the pad
        /// (drives the green "active" tint in the menu).
        active: bool,
    },
    ToggleFavorite,
    SortByFavorites,
    SwitchToSingle,
    SwitchToDouble,
    SwitchToVersus,
    SwitchToRoutine,
    SwitchToCouple,
    HardTechArena,
    TestInput,
    ConfigurePads,
    SongSearch,
    SwitchProfile,
    ReloadSongsCourses,
    ShowLobbies,
    ViewDownloads,
    SrpgShop,
    NullOrDiePack,
    SyncSong,
    SyncPack,
    PlayReplay,
    PracticeMode,
    ShowLeaderboard,
    ShowSetSummary,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub top_label: TextContent,
    pub bottom_label: TextContent,
    pub action: Action,
}

/// Resolve only authored menu labels. User playlist and saved-profile names
/// remain shared/owned text and must never pass through the label lookup.
pub(super) fn localized_label(label: &TextContent) -> TextContent {
    let TextContent::Static(source) = label else { return label.clone(); };
    let key = match *source {
        "PRESS &SELECT; TO CANCEL" => "PRESSSELECTTOCANCEL",
        "Sorts..." => "CategorySorts",
        "Profile..." => "CategoryProfile",
        "Advanced..." => "CategoryAdvanced",
        "Advanced Options" => "AdvancedOptions",
        "Pad Profile..." => "CategoryPadProfile",
        "Styles..." => "CategoryStyles",
        "Playlists..." => "CategoryPlaylists",
        "Requestline..." => "CategoryRequestline",
        "Requestline" => "RequestlineStatus",
        "Requests Status: Open" => "RequestsStatusOpen",
        "Requests Status: Closed" => "RequestsStatusClosed",
        "Turn Requests Off" => "TurnRequestsOff",
        "Turn Requests On" => "TurnRequestsOn",
        "Queue is empty" => "QueueIsEmpty",
        "None of these are in your library" => "NoneInLibrary",
        "Cancel Request" => "CancelRequest",
        "Sort By" => "SortBy",
        "Series" => "Series",
        "Group" => "Group",
        "Title" => "Title",
        "Artist" => "Artist",
        "BPM" => "BPM",
        "Length" => "Length",
        "Level" => "Level",
        "Most Popular" => "MostPopular",
        "Recently Played" => "RecentlyPlayed",
        "Genre" => "Genre",
        "Machine Top Scores" => "MachineTopScores",
        "P1 Most Played" => "P1MostPlayed",
        "P2 Most Played" => "P2MostPlayed",
        "P1 Recent Songs" => "P1RecentSongs",
        "P2 Recent Songs" => "P2RecentSongs",
        "P1 Clear Rank" => "P1ClearRank",
        "P2 Clear Rank" => "P2ClearRank",
        "Change Style To" => "ChangeStyleTo",
        "Single" => "Single",
        "Double" => "Double",
        "Feeling salty?" => "FeelingSalty",
        "Test Input" => "TestInput",
        "Dial It In" => "DialItIn",
        "Configure Pads" => "ConfigurePads",
        "Wherefore Art Thou?" => "WhereforeArtThou",
        "Song Search" => "SongSearch",
        "Next Please" => "NextPlease",
        "Switch Profile" => "SwitchProfile",
        "Take a Breather~" => "TakeABreather",
        "Load New Songs" => "LoadNewSongs",
        "Friends Online?" => "FriendsOnline",
        "Online Lobbies" => "OnlineLobbies",
        "Need More RAM" => "NeedMoreRAM",
        "View Downloads" => "ViewDownloads",
        "Spend Your Spoils" => "SpendYourSpoils",
        "SRPG SHOP" => "SRPGSHOP",
        "Sync pack with" => "SyncPackWith",
        "NULL-OR-DIE" => "NULLORDIE",
        "Incorrect offset?" => "IncorrectOffset",
        "SYNC SONG" => "SYNCSONG",
        "SYNC PACK" => "SYNCPACK",
        "Machine Data" => "MachineData",
        "Play Replay" => "PlayReplay",
        "Having a hard time?" => "HavingAHardTime",
        "Practice Mode" => "PracticeMode",
        "GrooveStats" => "GrooveStats",
        "Leaderboard" => "Leaderboard",
        "I'm Lovin' It" => "IMLovinIt",
        "Add Favorite" => "AddFavorite",
        "Check Out My Mix Tape" => "CheckOutMyMixTape",
        "Favorites" => "Favorites",
        "Go Back" => "GoBack",
        "Relive Your Memories" => "ReliveYourMemories",
        "Set Summary" => "SetSummary",
        _ => return label.clone(),
    };
    TextContent::Shared(crate::i18n::tr("SelectMusicMenu", key))
}

const ITEM_SORT_BY_GROUP: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Group"),
    action: Action::SortByGroup,
};
const ITEM_SORT_BY_SERIES: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Series"),
    action: Action::SortBySeries,
};
const ITEM_SORT_BY_TITLE: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Title"),
    action: Action::SortByTitle,
};
const ITEM_SORT_BY_ARTIST: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Artist"),
    action: Action::SortByArtist,
};
const ITEM_SORT_BY_BPM: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("BPM"),
    action: Action::SortByBpm,
};
const ITEM_SORT_BY_LENGTH: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Length"),
    action: Action::SortByLength,
};
const ITEM_SORT_BY_METER: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Level"),
    action: Action::SortByMeter,
};
const ITEM_SORT_BY_POPULARITY: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Most Popular"),
    action: Action::SortByPopularity,
};
const ITEM_SORT_BY_RECENT: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Recently Played"),
    action: Action::SortByRecent,
};
pub const ITEM_SORT_BY_GENRE: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Genre"),
    action: Action::SortByGenre,
};
pub const ITEM_SORT_BY_TOP_GRADES: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("Machine Top Scores"),
    action: Action::SortByTopGrades,
};
pub const ITEM_SORT_BY_POPULARITY_P1: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("P1 Most Played"),
    action: Action::SortByPopularityP1,
};
pub const ITEM_SORT_BY_POPULARITY_P2: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("P2 Most Played"),
    action: Action::SortByPopularityP2,
};
pub const ITEM_SORT_BY_RECENT_P1: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("P1 Recent Songs"),
    action: Action::SortByRecentP1,
};
pub const ITEM_SORT_BY_RECENT_P2: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("P2 Recent Songs"),
    action: Action::SortByRecentP2,
};
pub const ITEM_SORT_BY_TOP_GRADES_P1: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("P1 Clear Rank"),
    action: Action::SortByTopGradesP1,
};
pub const ITEM_SORT_BY_TOP_GRADES_P2: Item = Item {
    top_label: TextContent::Static("Sort By"),
    bottom_label: TextContent::Static("P2 Clear Rank"),
    action: Action::SortByTopGradesP2,
};
pub const ITEM_SWITCH_TO_SINGLE: Item = Item {
    top_label: TextContent::Static("Change Style To"),
    bottom_label: TextContent::Static("Single"),
    action: Action::SwitchToSingle,
};
pub const ITEM_SWITCH_TO_DOUBLE: Item = Item {
    top_label: TextContent::Static("Change Style To"),
    bottom_label: TextContent::Static("Double"),
    action: Action::SwitchToDouble,
};
// Simply Love's SortMenu "Change Style To" labels: Routine is "Couples" and
// Couple is "Half Couple".
pub const ITEM_SWITCH_TO_VERSUS: Item = Item {
    top_label: TextContent::Static("Change Style To"),
    bottom_label: TextContent::Static("Versus"),
    action: Action::SwitchToVersus,
};
pub const ITEM_SWITCH_TO_ROUTINE: Item = Item {
    top_label: TextContent::Static("Change Style To"),
    bottom_label: TextContent::Static("Couples"),
    action: Action::SwitchToRoutine,
};
pub const ITEM_SWITCH_TO_COUPLE: Item = Item {
    top_label: TextContent::Static("Change Style To"),
    bottom_label: TextContent::Static("Half Couple"),
    action: Action::SwitchToCouple,
};
pub const ITEM_HARD_TECH_ARENA: Item = Item {
    top_label: TextContent::Static("Want to see how the event's going?"),
    bottom_label: TextContent::Static("Hard Tech Arena Stats"),
    action: Action::HardTechArena,
};
pub const ITEM_TEST_INPUT: Item = Item {
    top_label: TextContent::Static("Feeling salty?"),
    bottom_label: TextContent::Static("Test Input"),
    action: Action::TestInput,
};
pub const ITEM_CONFIGURE_PADS: Item = Item {
    top_label: TextContent::Static("Dial It In"),
    bottom_label: TextContent::Static("Configure Pads"),
    action: Action::ConfigurePads,
};
pub const ITEM_SONG_SEARCH: Item = Item {
    top_label: TextContent::Static("Wherefore Art Thou?"),
    bottom_label: TextContent::Static("Song Search"),
    action: Action::SongSearch,
};
pub const ITEM_SWITCH_PROFILE: Item = Item {
    top_label: TextContent::Static("Next Please"),
    bottom_label: TextContent::Static("Switch Profile"),
    action: Action::SwitchProfile,
};
pub const ITEM_RELOAD_SONGS_COURSES: Item = Item {
    top_label: TextContent::Static("Take a Breather~"),
    bottom_label: TextContent::Static("Load New Songs"),
    action: Action::ReloadSongsCourses,
};
pub const ITEM_SHOW_LOBBIES: Item = Item {
    top_label: TextContent::Static("Friends Online?"),
    bottom_label: TextContent::Static("Online Lobbies"),
    action: Action::ShowLobbies,
};
pub const ITEM_VIEW_DOWNLOADS: Item = Item {
    top_label: TextContent::Static("Need More RAM"),
    bottom_label: TextContent::Static("View Downloads"),
    action: Action::ViewDownloads,
};
pub const ITEM_SRPG_SHOP: Item = Item {
    top_label: TextContent::Static("Spend Your Spoils"),
    bottom_label: TextContent::Static("SRPG SHOP"),
    action: Action::SrpgShop,
};
pub const ITEM_NULL_OR_DIE_PACK: Item = Item {
    top_label: TextContent::Static("Sync pack with"),
    bottom_label: TextContent::Static("NULL-OR-DIE"),
    action: Action::NullOrDiePack,
};
pub const ITEM_SYNC_SONG: Item = Item {
    top_label: TextContent::Static("Incorrect offset?"),
    bottom_label: TextContent::Static("SYNC SONG"),
    action: Action::SyncSong,
};
pub const ITEM_SYNC_PACK: Item = Item {
    top_label: TextContent::Static("Incorrect offset?"),
    bottom_label: TextContent::Static("SYNC PACK"),
    action: Action::SyncPack,
};
pub const ITEM_PLAY_REPLAY: Item = Item {
    top_label: TextContent::Static("Machine Data"),
    bottom_label: TextContent::Static("Play Replay"),
    action: Action::PlayReplay,
};
pub const ITEM_PRACTICE_MODE: Item = Item {
    top_label: TextContent::Static("Having a hard time?"),
    bottom_label: TextContent::Static("Practice Mode"),
    action: Action::PracticeMode,
};
pub const ITEM_SHOW_LEADERBOARD: Item = Item {
    top_label: TextContent::Static("GrooveStats"),
    bottom_label: TextContent::Static("Leaderboard"),
    action: Action::ShowLeaderboard,
};
pub const ITEM_TOGGLE_FAVORITE: Item = Item {
    top_label: TextContent::Static("I'm Lovin' It"),
    bottom_label: TextContent::Static("Add Favorite"),
    action: Action::ToggleFavorite,
};
pub const ITEM_SORT_BY_FAVORITES: Item = Item {
    top_label: TextContent::Static("Check Out My Mix Tape"),
    bottom_label: TextContent::Static("Favorites"),
    action: Action::SortByFavorites,
};
pub const ITEM_GO_BACK: Item = Item {
    top_label: TextContent::Static(""),
    bottom_label: TextContent::Static("Go Back"),
    action: Action::BackToMain,
};
pub const ITEM_SET_SUMMARY: Item = Item {
    top_label: TextContent::Static("Relive Your Memories"),
    bottom_label: TextContent::Static("Set Summary"),
    action: Action::ShowSetSummary,
};
pub const ITEM_CLOSE_REQUESTS: Item = Item {
    top_label: TextContent::Static("Requests Status: Open"),
    bottom_label: TextContent::Static("Turn Requests Off"),
    action: Action::ToggleRequests,
};
pub const ITEM_OPEN_REQUESTS: Item = Item {
    top_label: TextContent::Static("Requests Status: Closed"),
    bottom_label: TextContent::Static("Turn Requests On"),
    action: Action::ToggleRequests,
};

pub fn playlist_item(
    top_label: impl Into<String>,
    bottom_label: impl Into<String>,
    id: impl Into<String>,
) -> Item {
    Item {
        top_label: TextContent::Shared(Arc::<str>::from(top_label.into())),
        bottom_label: TextContent::Shared(Arc::<str>::from(bottom_label.into())),
        action: Action::SortByPlaylist(id.into()),
    }
}

/// Build a "Pad Profile" recall item that applies a preset/saved config on select.
pub fn pad_profile_item(
    top_label: impl Into<String>,
    bottom_label: impl Into<String>,
    p2: bool,
    preset: bool,
    name: impl Into<String>,
    active: bool,
) -> Item {
    Item {
        top_label: TextContent::Shared(Arc::<str>::from(top_label.into())),
        bottom_label: TextContent::Shared(Arc::<str>::from(bottom_label.into())),
        action: Action::ApplyPadProfile {
            p2,
            preset,
            name: name.into(),
            active,
        },
    }
}

pub const SORT_ITEMS: [Item; 11] = [
    ITEM_SORT_BY_SERIES,
    ITEM_SORT_BY_GROUP,
    ITEM_SORT_BY_TITLE,
    ITEM_SORT_BY_ARTIST,
    ITEM_SORT_BY_GENRE,
    ITEM_SORT_BY_BPM,
    ITEM_SORT_BY_LENGTH,
    ITEM_SORT_BY_METER,
    ITEM_SORT_BY_POPULARITY,
    ITEM_SORT_BY_RECENT,
    ITEM_SORT_BY_TOP_GRADES,
];

#[derive(Clone, Debug)]
pub enum State {
    Hidden,
    Visible(MenuState),
}

impl State {
    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        matches!(self, Self::Hidden)
    }

    #[must_use]
    pub const fn is_visible(&self) -> bool {
        !self.is_hidden()
    }
}

#[inline(always)]
#[must_use]
pub const fn scroll_dir(len: usize, prev: usize, selected: usize) -> isize {
    if len <= 1 {
        return 0;
    }
    let prev = prev % len;
    let selected = selected % len;
    if selected == (prev + 1) % len {
        1
    } else if prev == (selected + 1) % len {
        -1
    } else {
        0
    }
}

#[inline(always)]
#[must_use]
pub fn scroll_anim_dir(len: usize, prev: usize, selected: usize, input_dir: isize) -> isize {
    let dir = scroll_dir(len, prev, selected);
    if len == 2 && dir != 0 {
        match input_dir.cmp(&0) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Equal => dir,
        }
    } else {
        dir
    }
}

#[inline(always)]
pub(crate) const fn set_text_clip_rect(actor: &mut Actor, rect: [f32; 4]) {
    if let Actor::Text { clip, .. } = actor {
        *clip = Some(rect);
    }
}

#[cfg(test)]
mod tests {
    use super::{scroll_anim_dir, scroll_dir};

    #[test]
    fn scroll_anim_dir_uses_input_direction_for_two_item_wheels() {
        assert_eq!(scroll_anim_dir(2, 0, 1, -1), -1);
        assert_eq!(scroll_anim_dir(2, 0, 1, 1), 1);
        assert_eq!(scroll_anim_dir(2, 1, 0, -1), -1);
        assert_eq!(scroll_anim_dir(2, 1, 0, 1), 1);
    }

    #[test]
    fn scroll_anim_dir_matches_index_direction_for_longer_wheels() {
        assert_eq!(scroll_anim_dir(4, 0, 1, -1), scroll_dir(4, 0, 1));
        assert_eq!(scroll_anim_dir(4, 1, 0, 1), scroll_dir(4, 1, 0));
    }
}
