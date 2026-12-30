use super::*;

impl App {
    pub(super) fn sync_options_song_packs(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::Options {
            return;
        }
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        if generation == self.options_song_pack_generation {
            return;
        }
        self.state
            .screens
            .options_state
            .sync_song_packs(options_song_pack_view());
        self.options_song_pack_generation = generation;
    }

    pub(super) fn sync_content_reload_events(&mut self) {
        let screen = self.state.screens.current_screen;
        if !matches!(
            screen,
            CurrentScreen::Init
                | CurrentScreen::Options
                | CurrentScreen::SelectMusic
                | CurrentScreen::ContentBrowser
        ) {
            return;
        }
        let events = self.content_reload.poll();
        if events.is_empty() {
            return;
        }
        match screen {
            CurrentScreen::Init => {
                self.state.screens.startup_load.apply(events);
            }
            CurrentScreen::Options => {
                self.state.screens.options_state.sync_reload_events(events);
            }
            CurrentScreen::SelectMusic => {
                self.state
                    .screens
                    .select_music_state
                    .sync_reload_events(events);
            }
            // The browser's "Reload songs": once its rescan lands, the song
            // wheel is told and the reader goes out, as the original does.
            CurrentScreen::ContentBrowser => {
                if self
                    .state
                    .screens
                    .content_browser_state
                    .sync_reload_events(events)
                {
                    self.state
                        .screens
                        .select_music_state
                        .refresh_from_song_packs(
                            deadsync_simfile::runtime_cache::get_song_cache().clone(),
                        );
                    self.theme_effect_scratch
                        .push(ThemeEffect::NavigateNoFade(CurrentScreen::Menu));
                }
            }
            _ => unreachable!("content reload events are only polled for reload-capable screens"),
        }
    }

    /// Turn fetched banner bytes into textures, and retire the ones the
    /// cache has let go.
    ///
    /// Decoding happens here rather than on the fetch thread because `image`
    /// belongs to the crates that own a GPU; the network crate deals in bytes.
    /// A banner is around 800x250, so a decode is well under a millisecond and
    /// two per frame is the ceiling the upload pump can absorb anyway
    /// (LIVE_TEXTURE_UPLOAD_MAX_OPS / _MAX_BYTES).
    pub(super) fn poll_pack_banners(&mut self) {
        /// Source bytes decoded on the main thread in one frame.
        ///
        /// Budgeted by size rather than by count. A count budget looks fair
        /// and is not: the catalogue serves banners close to a megabyte of
        /// PNG, so "two per frame" can mean two megabytes of decode plus the
        /// RGBA expansion of it, which is tens of milliseconds. Changing tabs
        /// asks for twenty new banners at once and six workers return them
        /// together, so that lands as a stall right after the keypress.
        const DECODE_BYTES_PER_FRAME: usize = 512 * 1024;
        /// However big the next one is, one always gets through -- a banner
        /// larger than the whole budget must not stall forever.
        const MIN_DECODES_PER_FRAME: usize = 1;

        let mut spent = 0usize;
        let mut decoded = 0usize;
        // Asked for one at a time so the budget is not spent on images that
        // are then held over to the next frame anyway.
        while decoded < MIN_DECODES_PER_FRAME || spent < DECODE_BYTES_PER_FRAME {
            let Some(fetched) = deadsync_online::banners::take_ready(1).pop() else {
                break;
            };
            spent += fetched.bytes.len();
            decoded += 1;
            match deadlib_image_io::load(&fetched.bytes) {
                Ok(image) => {
                    let key = pack_banner_texture_key(fetched.pack_id);
                    // queue_texture_upload registers the dimensions
                    // synchronously, so the theme can lay this out on the very
                    // frame it is queued -- one or more frames before the GPU
                    // texture exists. A sprite whose texture is not there yet
                    // is skipped at draw rather than failing.
                    self.asset_manager
                        .queue_texture_upload(key, image);
                }
                Err(error) => {
                    // Not an image, or a format the decoder does not have.
                    // Remember it so the row stops asking.
                    // Bytes that are not a picture will not become one, so
                    // this answer is settled and must not be retried.
                    deadlib_log::debug!(
                        "Banner for pack {} did not decode: {error}",
                        fetched.pack_id
                    );
                    deadsync_online::banners::mark_failed(fetched.pack_id, true);
                }
            }
        }

        // Eviction has to happen where the Backend is, and the key space is
        // ours alone -- pack ids, disjoint from every path-derived key -- so
        // releasing directly is safe without consulting the media owners.
        let overflow = deadsync_online::banners::overflow();
        if overflow.is_empty() {
            return;
        }
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        for pack_id in overflow {
            let key = pack_banner_texture_key(pack_id);
            if let Some((_handle, texture)) = self.asset_manager.remove_texture(key.as_str()) {
                backend.retire_texture(texture);
            }
        }
    }

    pub(super) fn sync_content_browser_stepmaniaonline(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::ContentBrowser {
            return;
        }
        // Ask for a catalog when there is not one yet. start_catalog_request
        // already ignores a call while Loading or Ready, but it does NOT ignore
        // one after an error -- so gating on Idle here is what stops a failed
        // fetch from being retried every single frame.
        let snapshot = deadsync_online::stepmaniaonline::runtime_snapshot();
        if snapshot.phase == deadsync_online::stepmaniaonline::CatalogPhase::Idle {
            deadsync_online::stepmaniaonline::runtime_ensure_catalog();
        }
        // Banners, dates and chart types come from a second endpoint, on its
        // own thread. Same Idle gate for the same reason: a failed fetch must
        // not be retried every frame. The browser lists fine without it.
        let details = deadsync_online::smo_details::runtime_snapshot();
        match details.phase {
            deadsync_online::smo_details::DetailsPhase::Idle => {
                deadsync_online::smo_details::runtime_ensure_details();
            }
            // Tried again after a pause rather than left dead until the
            // reader refreshes by hand; the service keeps the pause itself.
            deadsync_online::smo_details::DetailsPhase::Error => {
                deadsync_online::smo_details::runtime_recover();
            }
            _ => {}
        }

        // itgdb.net supplies the curated doubles category. Optional in the
        // same way: without it the doubles view falls back to SMO alone.
        let itgdb = deadsync_online::itgdb::runtime_snapshot();
        if itgdb.phase == deadsync_online::itgdb::ItgdbPhase::Idle {
            deadsync_online::itgdb::runtime_ensure_dedicated();
        }

        // One pack's song list, and only for the detail page that is open.
        // Asking for the selected row instead would read a pack page for every
        // row a player scrolls past.
        match self.state.screens.content_browser_state.wanted_pack_page() {
            Some(pack_id) => deadsync_online::pack_page::runtime_want(pack_id),
            None => deadsync_online::pack_page::runtime_clear(),
        }
        let page = deadsync_online::pack_page::runtime_snapshot();

        // Searching is three passes -- pack names, chart credits, song titles
        // -- and only the first can be answered from the catalogue we hold.
        if let Some(query) = self.state.screens.content_browser_state.wanted_search() {
            deadsync_online::smo_search::runtime_search(query);
        }
        let search = deadsync_online::smo_search::runtime_snapshot();

        // The year view fills itself in rather than asking the reader to.
        if self.state.screens.content_browser_state.wants_more_pages() {
            deadsync_online::smo_details::runtime_load_more();
        }

        // The beginner list is decided by reading pack pages, so it only runs
        // while its own tab is open.
        if self
            .state
            .screens
            .content_browser_state
            .wants_beginner_walk()
        {
            let candidates = self
                .state
                .screens
                .content_browser_state
                .beginner_candidates();
            deadsync_online::beginner::runtime_walk(
                &candidates,
                &self.dirs.beginner_verdict_cache_file(),
            );
        }
        let beginner = deadsync_online::beginner::runtime_snapshot();

        // Rows the details pages never described -- keyboard packs, search
        // hits, the curated doubles column -- are looked up one at a time, and
        // only while they are on screen. Stamina and all-around are fetched
        // whole, because those lists hold only packs with banners and have to
        // know about every one before they can be drawn.
        {
            let state = &self.state.screens.content_browser_state;
            let wanted = state.wanted_descriptions();
            deadsync_online::smo_describe::runtime_want(&wanted);
            if let Some(view) = state.wanted_view() {
                deadsync_online::smo_describe::runtime_want_view(view);
            }
        }
        let describe = deadsync_online::smo_describe::runtime_snapshot();

        // The featured strip is what people are playing, which only
        // arrowcloud knows -- the catalogue has no play data at all.
        let popular = deadsync_online::popular_packs::runtime_snapshot();
        if popular.phase == deadsync_online::popular_packs::PopularPhase::Idle {
            deadsync_online::popular_packs::runtime_ensure_popular();
        }

        let ready_dirs = deadsync_online::stepmaniaonline::runtime_take_ready_song_dirs();

        // Only the group names are wanted, and only when the library moved.
        // Rebuilding unconditionally cloned every pack's song vector once per
        // frame. A finished install forces a rebuild too, because
        // reload_song_in_cache_with does not bump the generation counter.
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        let installed = (generation != self.content_browser_song_generation
            || !ready_dirs.is_empty())
        .then(|| {
            self.content_browser_song_generation = generation;
            let mut packs = deadsync_simfile::runtime_cache::get_song_cache()
                .iter()
                .map(|pack| BrowserInstalledPack {
                    name: pack.group_name.clone(),
                    lower: pack.group_name.to_lowercase(),
                    songs: pack.songs.len(),
                    // What the pack's own Pack.ini declares, as the scan read
                    // it -- `Default` when it declares nothing.
                    sync: pack.sync_pref,
                    // The copy on this machine. A path is a texture key here,
                    // the same way every other screen draws pack artwork.
                    banner: pack
                        .banner_path
                        .as_ref()
                        .map(|path| path.to_string_lossy().into_owned()),
                })
                .collect::<Vec<_>>();
            // The library grid reads in name order, always -- it is a place to
            // find a pack you already have, so alphabetical is the only order
            // that helps.
            packs.sort_by(|a, b| a.lower.cmp(&b.lower));
            packs
        });

        // Artwork for what is on screen. The service ignores a pack it has
        // already fetched, queued or failed, so this is cheap to call every
        // frame and needs no bookkeeping here.
        for (pack_id, url) in self.state.screens.content_browser_state.wanted_banners() {
            deadsync_online::banners::request(pack_id, url.as_str());
        }

        // The rips, keeps and resets asked for since the last frame, handed
        // over before the snapshot is read so the stage shows them this
        // frame. A refusal comes back as the tab's toast.
        for request in self
            .state
            .screens
            .content_browser_state
            .take_rip_requests()
        {
            let result = match request {
                BrowserRipRequest::Rip { options, exclude } => {
                    deadsync_online::rip_packs::runtime_rip(options, &exclude, &self.dirs.cache_dir)
                }
                BrowserRipRequest::Keep => deadsync_online::rip_packs::runtime_keep(
                    &self.dirs.songs_dir(),
                    &self.dirs.cache_dir,
                    &self.dirs.rip_history_file(),
                ),
                BrowserRipRequest::Reset => deadsync_online::rip_packs::runtime_reset(),
                BrowserRipRequest::RetryAuthors => {
                    deadsync_online::rip_packs::runtime_retry_authors(&self.dirs.cache_dir);
                    Ok(())
                }
            };
            if let Err(reason) = result {
                self.state.screens.content_browser_state.rip_refused(reason);
            }
        }
        let rip = deadsync_online::rip_packs::runtime_snapshot();
        let rip_authors = deadsync_online::rip_packs::runtime_authors();
        // The author list and the count of kept boosters, only while the tab
        // is open. Same Idle gate as the catalogue's: the list starts once,
        // and one that failed waits to be asked again rather than being
        // retried every frame.
        if self.state.screens.content_browser_state.rip_showing() {
            if rip_authors.phase == deadsync_online::rip_packs::AuthorsPhase::Idle {
                deadsync_online::rip_packs::runtime_ensure_authors(&self.dirs.cache_dir);
            }
            if rip.kept_count.is_none() {
                deadsync_online::rip_packs::runtime_load_history(&self.dirs.rip_history_file());
            }
        }

        self.state.screens.content_browser_state.sync_services(
            BrowserServices {
                online: deadsync_online::ContentBrowserSnapshots {
                    catalog: snapshot,
                    details,
                    itgdb,
                    page,
                    search,
                    popular,
                    beginner,
                    describe,
                    song_preview: deadsync_online::smo_songs::runtime_preview_snapshot(),
                    song_installs: deadsync_online::smo_songs::runtime_song_installs(),
                    rip,
                    rip_authors,
                    banner_failed: deadsync_online::banners::failed_ids(),
                },
                pack_ini_offsets_on: self.frame_config.machine_pack_ini_offsets,
                pack_sync_confidence: self.frame_config.null_or_die_confidence_percent,
                only_dedicated_menu_buttons: self.frame_config.only_dedicated_menu_buttons,
                three_key_navigation: self.frame_config.three_key_navigation,
            },
            ready_dirs,
            installed,
        );

        self.check_pack_for_sync();
        // A shift the sync dialog has asked for, once its panel is on screen:
        // the rewrite holds this frame.
        if let Some(shift) = self.state.screens.content_browser_state.take_pack_shift() {
            self.run_pack_shift(shift);
        }

        // The chart preview: the previews and songs the page asked for, the
        // music they start and stop, the clock it is timed by, and the
        // reader's skin.
        let state = &mut self.state.screens.content_browser_state;
        for request in state.take_song_requests() {
            match request {
                BrowserSongRequest::Preview {
                    pack_id,
                    title,
                    artist,
                } => {
                    deadsync_online::smo_songs::runtime_preview_start(
                        pack_id,
                        &title,
                        &artist,
                        &self.dirs.cache_dir,
                    );
                }
                BrowserSongRequest::StopPreview => {
                    deadsync_online::smo_songs::runtime_preview_stop();
                }
                BrowserSongRequest::GetSong {
                    pack_id,
                    title,
                    artist,
                    itg_sync,
                } => {
                    if let Err(reason) = deadsync_online::smo_songs::runtime_queue_song(
                        pack_id,
                        &title,
                        &artist,
                        itg_sync,
                        &self.dirs.songs_dir(),
                        &self.dirs.cache_dir,
                    ) {
                        state.song_request_refused(reason);
                    }
                }
            }
        }
        for request in state.take_audio_requests() {
            self.theme_effect_scratch
                .push(ThemeEffect::Runtime(RuntimeRequest::Audio(
                    request,
                )));
        }
        // Seconds into the playing file, as Select Music reads it. Only while
        // a preview is up: nothing else on this screen is timed by music.
        let music_time = (state.preview_active() && self.audio.is_available())
            .then(|| (self.music_clock.snapshot().music_nanos as f64 * 1e-9) as f32);
        state.set_music_time(music_time);
        if let Some(backend) = self.backend.as_mut() {
            let skin = self.browser_skin.update(&mut self.asset_manager, backend);
            // The geometry goes over once, with the first frame the skin does.
            let models = skin.as_ref().and_then(|_| self.browser_skin.take_models());
            self.state
                .screens
                .content_browser_state
                .set_preview_skin(skin, models);
        }
        // The reader chose "Reload songs" on the way out. Handed over only
        // once the reload service is free: it refuses a second job, and a
        // refused job would leave the dialog waiting on a rescan never run.
        let dirs = if self.content_reload.is_busy() {
            Vec::new()
        } else {
            self.state
                .screens
                .content_browser_state
                .take_pending_reload_dirs()
        };
        if !dirs.is_empty() {
            self.theme_effect_scratch.push(ThemeEffect::Runtime(
                RuntimeRequest::Content(ContentRequest::ReloadSongDirs {
                    songs_root: self.dirs.songs_dir(),
                    pack_dirs: dirs,
                }),
            ));
        }
    }

    pub(super) fn sync_options_requestline(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::Options {
            return;
        }
        self.state
            .screens
            .options_state
            .sync_requestline_status(self.requestline.status().clone());
    }

    pub(super) fn sync_options_stepmaniaonline(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::Options {
            return;
        }
        self.state.screens.options_state.sync_stepmaniaonline(
            deadsync_online::stepmaniaonline::runtime_snapshot(),
            deadsync_online::stepmaniaonline::runtime_take_ready_song_dirs(),
        );
    }

    pub(super) const fn mark_screen_entry_runtime_dirty(&mut self, target: CurrentScreen) {
        let views = screen_entry_runtime_views(target);
        if views & EVALUATION_RUNTIME_VIEWS != 0 {
            self.mark_evaluation_runtime_dirty();
        }
        if views & SELECT_MUSIC_RUNTIME_VIEWS != 0 {
            self.select_music_lobby.force_refresh();
            self.select_music_profile_rebuild = true;
            self.select_music_wheel_rebuild = true;
            self.select_music_score_views_rebuild = true;
            self.select_music_settings_rebuild = true;
            self.select_music_unlock_rebuild = true;
        }
        if views & SELECT_COURSE_RUNTIME_VIEWS != 0 {
            self.select_course_settings_rebuild = true;
            self.select_course_profile_rebuild = true;
            self.select_course_runtime_rebuild = true;
        }
    }

    pub(super) fn poll_profile_load(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::ProfileLoad {
            return;
        }
        let Some(prepared) = self.profile_load.poll() else {
            return;
        };
        let target = match prepared {
            crate::profile_load::PreparedState::Music(mut state) => {
                state.set_color_index(self.state.screens.profile_load_state.color_index());
                let preferred = self.state.session.preferred_difficulty_index;
                let p2_preferred = profile::preferred_difficulty_for_side(
                    profile_data::PlayerSide::P2,
                    profile::get_session_play_style(),
                );
                apply_music_preferences(&mut state, preferred, p2_preferred);
                state.adopt_song_search_generation(&self.state.screens.select_music_state);
                self.state.screens.select_music_state = *state;
                CurrentScreen::SelectMusic
            }
            crate::profile_load::PreparedState::Course(mut state) => {
                state.set_color_index(self.state.screens.profile_load_state.color_index());
                state.trigger_immediate_refresh();
                self.state.screens.select_course_state = *state;
                CurrentScreen::SelectCourse
            }
        };
        self.state.screens.profile_load_state.sync_ready(target);
    }

    pub(super) fn poll_profile_import(&mut self) {
        let Some(events) = self.profile_import.poll() else {
            return;
        };
        if events.is_empty() {
            return;
        }
        if events
            .iter()
            .any(|event| matches!(event, ProfileImportEvent::Finished(_)))
        {
            self.state
                .screens
                .manage_local_profiles_state
                .sync_runtime(crate::local_profiles::view());
        }
        self.state
            .screens
            .manage_local_profiles_state
            .apply_import_events(events);
    }

    pub(super) fn poll_score_import(&mut self) {
        let Some(events) = self.score_import.poll() else {
            return;
        };
        if !events.is_empty() {
            self.state
                .screens
                .options_state
                .apply_score_import_events(events);
        }
    }

    pub(super) fn poll_apply_replaygain(&mut self) {
        let events = self.apply_replaygain.poll();
        if events.is_empty() {
            return;
        }
        if self.state.screens.current_screen == CurrentScreen::Options {
            self.state
                .screens
                .options_state
                .apply_apply_replaygain_events(events);
        }
    }

    pub(super) fn poll_qr_login(&mut self) {
        let Some((service, events)) = self.qr_login.poll() else {
            return;
        };
        if events.is_empty() {
            return;
        }
        match service {
            QrLoginService::ArrowCloud => {
                self.state
                    .screens
                    .arrowcloud_login_state
                    .apply_events(events);
            }
            QrLoginService::GrooveStats => {
                self.state
                    .screens
                    .groovestats_login_state
                    .apply_events(events);
            }
        }
    }

    pub(super) fn poll_song_search(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::SelectMusic {
            return;
        }
        if let Some(result) = self.song_search.poll() {
            self.state
                .screens
                .select_music_state
                .apply_song_search_result(result);
        }
    }

    pub(super) fn poll_sync_analysis(&mut self) {
        let Some(events) = self.sync_analysis.poll() else {
            return;
        };
        let song_events = events.song;
        let select_pack_events = events.select_pack;
        let options_pack_events = events.options_pack;
        let browser_pack_events = events.browser_pack;
        if !song_events.is_empty() {
            self.state
                .screens
                .select_music_state
                .apply_sync_analysis_events(SyncOwner::SelectMusicSong, song_events);
        }
        if !select_pack_events.is_empty() {
            self.state
                .screens
                .select_music_state
                .apply_sync_analysis_events(SyncOwner::SelectMusicPack, select_pack_events);
        }
        if !options_pack_events.is_empty() {
            self.state
                .screens
                .options_state
                .apply_sync_analysis_events(options_pack_events);
        }
        if !browser_pack_events.is_empty() {
            self.state
                .screens
                .content_browser_state
                .apply_sync_analysis_events(browser_pack_events);
        }
    }

    /// Whether the browser's sync dialog may change a pack: asked once as it
    /// opens, with the same check every change makes again before writing.
    pub(super) fn check_pack_for_sync(&mut self) {
        let state = &mut self.state.screens.content_browser_state;
        let Some(group_name) = state.wanted_pack_check() else {
            return;
        };
        let roots = song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
        let result = crate::content_reload::writable_pack(
            &group_name,
            &roots,
            &self.dirs.extra_song_roots(),
        )
        .map(|_| ());
        state.set_pack_check(&group_name, result);
    }

    /// The Content Browser's shift: every simfile of a library pack moved by
    /// the engine's ITG correction, through the same save every pack sync
    /// uses. The pack's new sync is recorded first, so a shift whose record
    /// cannot be written is never made, and the same shift is never offered
    /// twice; if no simfile could be changed after all, the record is put
    /// back.
    pub(super) fn run_pack_shift(&mut self, shift: BrowserPackShift) {
        let BrowserPackShift {
            group_name,
            to_null,
        } = shift;
        let fail = |app: &mut Self, error: String| {
            warn!("Could not shift the sync of '{group_name}': {error}");
            app.state
                .screens
                .content_browser_state
                .finish_pack_sync(&group_name, None, Err(error));
        };
        let roots = song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
        let pack = match crate::content_reload::writable_pack(
            &group_name,
            &roots,
            &self.dirs.extra_song_roots(),
        ) {
            Ok(pack) => pack,
            Err(error) => return fail(self, error),
        };
        let before = match crate::content_reload::write_pack_sync(&pack.dir, &group_name, !to_null)
        {
            Ok(before) => before,
            Err(error) => return fail(self, error),
        };

        let delta = if to_null {
            deadsync_chart::song::ITG_SYNC_OFFSET_SECONDS
        } else {
            -deadsync_chart::song::ITG_SYNC_OFFSET_SECONDS
        };
        let changes: Vec<sync_offset::SongOffsetSyncChange> = pack
            .simfiles
            .iter()
            .map(|simfile_path| sync_offset::SongOffsetSyncChange {
                simfile_path: simfile_path.clone(),
                delta_seconds: delta,
            })
            .collect();
        let summary = self.save_song_offset_changes(&changes);
        let written = written_song_offset_changes(&summary);
        if !written.is_empty() {
            self.sync_analysis.refresh_applied(&written);
        }
        if summary.saved_files == 0 {
            let mut error = format!(
                "no simfile could be changed ({})",
                save_summary_text(&summary)
            );
            if let Err(restore) = crate::content_reload::restore_pack_ini(before) {
                error.push_str("; ");
                error.push_str(&restore);
            }
            return fail(self, error);
        }

        let (from, to, recorded) = if to_null {
            ("ITG", "NULL", deadsync_chart::SyncPref::Null)
        } else {
            ("NULL", "ITG", deadsync_chart::SyncPref::Itg)
        };
        deadsync_simfile::runtime_cache::set_pack_sync_pref(&group_name, recorded);
        let mut note = format!(
            "{group_name}: {} moved from {from} to {to}",
            songs_counted(summary.saved_files)
        );
        if save_summary_needs_attention(&summary) {
            note.push_str(&format!(" ({})", save_summary_text(&summary)));
        }
        info!("Pack sync shift: {note}");
        self.state.screens.content_browser_state.finish_pack_sync(
            &group_name,
            Some(recorded),
            Ok(note),
        );
    }

    /// After the Content Browser's Null-or-Die review saves, the pack is
    /// recorded as NULL: its measured offsets are null now, and a `Pack.ini`
    /// still saying ITG would move them 9 ms more whenever the engine reads
    /// it.
    ///
    /// Songs the review did not settle -- below the confidence it asks for,
    /// failed, or with no chart of the play style it measured -- keep the
    /// offsets they had. In a pack taken to be ITG those are ITG offsets, so
    /// they are moved to NULL the way a shift moves them, and the whole pack
    /// then really is what it is recorded as.
    pub(super) fn record_measured_pack(&mut self, saved: &sync_offset::SongOffsetSaveSummary) {
        let state = &self.state.screens.content_browser_state;
        let Some(group_name) = state.pack_sync_group().map(str::to_owned) else {
            return;
        };
        let mut settled: std::collections::HashSet<std::path::PathBuf> = state
            .measured_settled_simfiles()
            .into_iter()
            .collect();
        // Every simfile this save tried, written or not: one it could not write
        // still carries the review's fix, waiting on a retry, and moving it
        // now would have that retry apply its fix on top.
        settled.extend(
            saved
                .outcomes
                .iter()
                .map(|outcome| outcome.simfile_path.clone()),
        );
        let measured = format!(
            "{group_name}: {} synced by Null-or-Die",
            songs_counted(saved.saved_files)
        );
        let finish = |app: &mut Self, sync: Option<deadsync_chart::SyncPref>, note: String| {
            app.state
                .screens
                .content_browser_state
                .finish_pack_sync(&group_name, sync, Ok(note));
        };

        let roots = song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
        let recorded = crate::content_reload::writable_pack(
            &group_name,
            &roots,
            &self.dirs.extra_song_roots(),
        )
        .and_then(|pack| {
            crate::content_reload::write_pack_sync(&pack.dir, &group_name, false).map(|_| pack)
        });
        let pack = match recorded {
            Ok(pack) => pack,
            Err(error) => {
                warn!("Could not record '{group_name}' as NULL after its pack sync: {error}");
                return finish(
                    self,
                    None,
                    format!("{measured}, but the pack could not be recorded as NULL: {error}"),
                );
            }
        };
        deadsync_simfile::runtime_cache::set_pack_sync_pref(
            &group_name,
            deadsync_chart::SyncPref::Null,
        );

        // ITG by its own Pack.ini, or by the machine's default -- but the
        // default only while the engine applies it at all.
        let was_itg = pack.sync_pref == deadsync_chart::SyncPref::Itg
            || (self.frame_config.machine_pack_ini_offsets
                && deadsync_chart::song::resolve_sync_pref(
                    pack.sync_pref,
                    self.frame_config.machine_default_sync_offset.sync_pref(),
                ) == deadsync_chart::SyncPref::Itg);
        let leftovers: Vec<sync_offset::SongOffsetSyncChange> = if was_itg {
            pack.simfiles
                .iter()
                .filter(|simfile_path| !settled.contains(*simfile_path))
                .map(|simfile_path| sync_offset::SongOffsetSyncChange {
                    simfile_path: simfile_path.clone(),
                    delta_seconds: deadsync_chart::song::ITG_SYNC_OFFSET_SECONDS,
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut note = measured;
        if !leftovers.is_empty() {
            let shifted = self.save_song_offset_changes(&leftovers);
            let written = written_song_offset_changes(&shifted);
            if !written.is_empty() {
                self.sync_analysis.refresh_applied(&written);
            }
            if shifted.saved_files > 0 {
                note.push_str(&format!(
                    ", {} more moved from ITG to NULL",
                    songs_counted(shifted.saved_files)
                ));
            }
            let stuck = leftovers.len() - shifted.saved_files;
            if stuck > 0 {
                note.push_str(&format!(", {} could not be moved", songs_counted(stuck)));
            }
        }
        note.push_str(", recorded as NULL");
        info!("Pack sync measure: {note}");
        finish(self, Some(deadsync_chart::SyncPref::Null), note);
    }

}
