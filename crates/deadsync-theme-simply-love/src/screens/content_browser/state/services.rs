use super::*;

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
pub(super) const DEFAULT_PACK_SYNC_CONFIDENCE: u8 = 80;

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
pub(in crate::screens::content_browser) fn downloads_active(state: &State) -> bool {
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
pub(in crate::screens::content_browser) fn beginner_building(state: &State) -> bool {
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
pub(in crate::screens::content_browser) fn year_indexing(state: &State) -> bool {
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
pub(in crate::screens::content_browser) fn search_running(state: &State) -> bool {
    !state.query.is_empty()
        && state.search.query == state.query
        && state.search.phase == SearchPhase::Loading
}

/// Whether more matched than the search will show.
pub(in crate::screens::content_browser) fn search_capped(state: &State) -> bool {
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

