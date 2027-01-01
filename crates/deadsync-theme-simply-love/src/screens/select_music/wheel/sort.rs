use super::super::*;

pub(in crate::screens::select_music) const RANDOM_BPM_CYCLE_SPEED: f32 = 0.2;

pub(in crate::screens::select_music) fn random_bpm_cycle(elapsed: f32) -> u32 {
    (elapsed / RANDOM_BPM_CYCLE_SPEED) as u32
}

pub(in crate::screens::select_music) fn random_bpm_cycle_text(elapsed: f32) -> Arc<str> {
    let cycle = random_bpm_cycle(elapsed);
    // Deterministic per-cycle "random" via integer hash (Knuth multiplicative)
    let hash = cycle.wrapping_mul(2_654_435_761);
    if hash.is_multiple_of(10) {
        cached_str_ref("???")
    } else {
        cached_u32_text(hash % 1000)
    }
}

/// Formats a BPM range with music rate applied, matching Simply Love's
/// `StringifyDisplayBPMs` semantics: integers at 1.0x, one decimal otherwise.
pub(in crate::screens::select_music) fn format_bpm_with_rate(range: Option<(f64, f64)>, music_rate: f32) -> Arc<str> {
    let Some((lo, hi)) = range else {
        return cached_str_ref("");
    };
    let rate_f32 = if music_rate.is_finite() && music_rate > 0.0 {
        music_rate
    } else {
        1.0
    };
    let key = (lo.to_bits(), hi.to_bits(), rate_f32.to_bits());
    cached_last_text(&BPM_TEXT_LAST, key, || {
        format_bpm_with_rate_hashed(lo, hi, rate_f32)
    })
}

pub(in crate::screens::select_music) fn format_bpm_with_rate_hashed(lo: f64, hi: f64, rate: f32) -> Arc<str> {
    cached_text(
        &BPM_TEXT_CACHE,
        (lo.to_bits(), hi.to_bits(), rate.to_bits()),
        TEXT_CACHE_LIMIT,
        || format_display_bpm_range(Some((lo, hi)), rate),
    )
}

#[inline(always)]
pub(in crate::screens::select_music) fn stats_unknown_text(entry_opt: Option<&MusicWheelEntry>) -> Arc<str> {
    if matches!(entry_opt, Some(MusicWheelEntry::Song(_))) {
        cached_str_ref("?")
    } else {
        cached_str_ref("")
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn chart_panel_stats(
    chart: Option<&ChartData>,
    entry_opt: Option<&MusicWheelEntry>,
) -> (
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
) {
    if let Some(c) = chart {
        (
            cached_u32_text(c.stats.total_steps),
            cached_u32_text(c.stats.jumps),
            cached_u32_text(c.stats.holds),
            cached_u32_text(c.mines_nonfake),
            cached_u32_text(c.stats.hands),
            cached_u32_text(c.stats.rolls),
            cached_u32_text(c.meter),
        )
    } else {
        let unknown = cached_str_ref("?");
        (
            unknown.clone(),
            unknown.clone(),
            unknown.clone(),
            unknown.clone(),
            unknown.clone(),
            unknown,
            stats_unknown_text(entry_opt),
        )
    }
}

pub(in crate::screens::select_music) fn build_bpm_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(bpm_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(in crate::screens::select_music) fn build_length_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(length_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(in crate::screens::select_music) fn build_meter_grouped_entries(
    grouped_entries: &[MusicWheelEntry],
    chart_type: &str,
) -> Vec<MusicWheelEntry> {
    grouped_song_entries(meter_grouped_songs(
        songs_from_entries(grouped_entries),
        chart_type,
    ))
}

pub(in crate::screens::select_music) fn build_popularity_grouped_entries(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistoryView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_popular(
        history
            .machine_played_chart_counts
            .iter()
            .map(|(hash, count)| (hash.as_str(), *count)),
        POPULAR_SONGS_TO_SHOW,
        true,
        workspace,
        song_title_cmp,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        tr("SelectMusic", "MostPopular").to_string(),
        workspace
            .drain_popular()
            .map(|(song_ix, _)| Arc::clone(&songs[song_ix])),
    )
}

pub(in crate::screens::select_music) fn build_recent_grouped_entries(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistoryView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_recent(
        history
            .machine_recent_chart_hashes
            .iter()
            .map(String::as_str),
        RECENT_SONGS_TO_SHOW,
        workspace,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        tr("SelectMusic", "RecentlyPlayed").to_string(),
        workspace
            .drain_recent_song_indices()
            .map(|song_ix| Arc::clone(&songs[song_ix])),
    )
}

pub(in crate::screens::select_music) fn build_top_grades_grouped_entries(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    chart_type: &str,
    history: &SelectMusicHistoryView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_top_grades(
        chart_type,
        |chart_hash, out| {
            for side_history in &history.sides {
                if let Some(score) = history_score(side_history, chart_hash) {
                    out.push(score);
                }
            }
        },
        workspace,
        song_title_cmp,
    );

    let mut entries: Vec<MusicWheelEntry> =
        Vec::with_capacity(workspace.top_grades().len().saturating_add(20));
    let mut current_group: Option<Arc<str>> = None;
    let mut current_header_index: Option<usize> = None;
    let mut current_count = 0usize;
    let mut header_idx = 0usize;
    let songs = ranking.songs();

    for (song_ix, best) in workspace.drain_top_grades() {
        let unplayed;
        let group_name = match best {
            Some(g) => score_data::grade_group_name(g),
            None => {
                unplayed = tr("SelectMusic", "Unplayed");
                unplayed.as_ref()
            }
        };
        if current_group.as_deref() != Some(group_name) {
            write_header_song_count(&mut entries, current_header_index, current_count);
            let name = Arc::from(group_name);
            entries.push(MusicWheelEntry::PackHeader {
                name: Arc::clone(&name),
                original_index: header_idx,
                banner_path: None,
                song_count: 0,
                pack_key: None,
                parent_series: None,
            });
            current_header_index = Some(entries.len() - 1);
            current_group = Some(name);
            current_count = 0;
            header_idx += 1;
        }
        current_count += 1;
        entries.push(MusicWheelEntry::Song(Arc::clone(&songs[song_ix])));
    }

    write_header_song_count(&mut entries, current_header_index, current_count);
    entries
}

pub(in crate::screens::select_music) fn build_popularity_grouped_entries_for_profile(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistorySideView,
) -> Vec<MusicWheelEntry> {
    let header = format!("{} (Profile)", tr("SelectMusic", "MostPopular"));
    ranking.rank_popular(
        history
            .played_chart_counts
            .iter()
            .map(|(hash, count)| (hash.as_str(), *count)),
        POPULAR_SONGS_TO_SHOW,
        false,
        workspace,
        song_title_cmp,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        header,
        workspace
            .drain_popular()
            .map(|(song_ix, _)| Arc::clone(&songs[song_ix])),
    )
}

pub(in crate::screens::select_music) fn build_recent_grouped_entries_for_profile(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistorySideView,
) -> Vec<MusicWheelEntry> {
    let header = format!("{} (Profile)", tr("SelectMusic", "RecentlyPlayed"));
    ranking.rank_recent(
        history.recent_chart_hashes.iter().map(String::as_str),
        RECENT_SONGS_TO_SHOW,
        workspace,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        header,
        workspace
            .drain_recent_song_indices()
            .map(|song_ix| Arc::clone(&songs[song_ix])),
    )
}

pub(in crate::screens::select_music) fn build_top_grades_grouped_entries_for_side(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    chart_type: &str,
    history: &SelectMusicHistorySideView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_top_grades(
        chart_type,
        |chart_hash, out| {
            if let Some(score) = history_score(history, chart_hash) {
                out.push(score);
            }
        },
        workspace,
        song_title_cmp,
    );

    let mut entries: Vec<MusicWheelEntry> =
        Vec::with_capacity(workspace.top_grades().len().saturating_add(20));
    let mut current_group: Option<Arc<str>> = None;
    let mut current_header_index: Option<usize> = None;
    let mut current_count = 0usize;
    let mut header_idx = 0usize;
    let songs = ranking.songs();

    for (song_ix, best) in workspace.drain_top_grades() {
        let unplayed;
        let group_name = match best {
            Some(g) => score_data::grade_group_name(g),
            None => {
                unplayed = tr("SelectMusic", "Unplayed");
                unplayed.as_ref()
            }
        };
        if current_group.as_deref() != Some(group_name) {
            write_header_song_count(&mut entries, current_header_index, current_count);
            let name = Arc::from(group_name);
            entries.push(MusicWheelEntry::PackHeader {
                name: Arc::clone(&name),
                original_index: header_idx,
                banner_path: None,
                song_count: 0,
                pack_key: None,
                parent_series: None,
            });
            current_header_index = Some(entries.len() - 1);
            current_group = Some(name);
            current_count = 0;
            header_idx += 1;
        }
        current_count += 1;
        entries.push(MusicWheelEntry::Song(Arc::clone(&songs[song_ix])));
    }

    write_header_song_count(&mut entries, current_header_index, current_count);
    entries
}

fn favorited_series_pack_keys<'a>(
    series_entries: &'a [MusicWheelEntry],
    is_series_favorited: impl Fn(&str) -> bool,
) -> FxHashSet<&'a str> {
    let mut keys = FxHashSet::with_capacity_and_hasher(32, deadlib_hash::FxBuildHasher::default());
    for entry in series_entries {
        if let MusicWheelEntry::PackHeader {
            pack_key: Some(key),
            parent_series: Some(series),
            ..
        } = entry
            && is_series_favorited(series.as_ref())
        {
            keys.insert(key.as_ref());
        }
    }
    keys
}

pub(in crate::screens::select_music) fn build_favorites_view_entries(
    grouped_entries: &[MusicWheelEntry],
    series_entries: &[MusicWheelEntry],
    session: SelectMusicSessionView,
    favorites: &profile_data::FavoriteSnapshot,
) -> Vec<MusicWheelEntry> {
    let p1_joined = session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = session.side_joined(profile_data::PlayerSide::P2);
    let has_p1_packs = p1_joined && !favorites.pack_names[0].is_empty();
    let has_p2_packs = p2_joined && !favorites.pack_names[1].is_empty();
    let has_p1_series = p1_joined && !favorites.series_names[0].is_empty();
    let has_p2_series = p2_joined && !favorites.series_names[1].is_empty();
    let series_pack_keys = (has_p1_series || has_p2_series).then(|| {
        favorited_series_pack_keys(series_entries, |series| {
            (has_p1_series && favorites.series_names[0].contains(series))
                || (has_p2_series && favorites.series_names[1].contains(series))
        })
    });
    let has_p1_charts = p1_joined && !favorites.chart_hashes[0].is_empty();
    let has_p2_charts = p2_joined && !favorites.chart_hashes[1].is_empty();

    let pack_is_favorited = |pack_key: &str| -> bool {
        (has_p1_packs && favorites.pack_names[0].contains(pack_key))
            || (has_p2_packs && favorites.pack_names[1].contains(pack_key))
            || series_pack_keys
                .as_ref()
                .is_some_and(|keys| keys.contains(pack_key))
    };

    let song_is_favorited = |song: &SongData| -> bool {
        (has_p1_charts || has_p2_charts)
            && song.charts.iter().any(|chart| {
                (has_p1_charts && favorites.chart_hashes[0].contains(&chart.short_hash))
                    || (has_p2_charts && favorites.chart_hashes[1].contains(&chart.short_hash))
            })
    };

    let favorites_label = tr("SelectMusic", "Favorites");
    build_favorites_view_entries_with_label(
        grouped_entries,
        favorites_label.as_ref(),
        pack_is_favorited,
        song_is_favorited,
    )
}

pub(in crate::screens::select_music) fn build_favorites_view_entries_for_side(
    grouped_entries: &[MusicWheelEntry],
    series_entries: &[MusicWheelEntry],
    side: profile_data::PlayerSide,
    favorites: &profile_data::FavoriteSnapshot,
) -> Vec<MusicWheelEntry> {
    let side_index = profile_data::player_side_index(side);
    let fav_packs = &favorites.pack_names[side_index];
    let fav_series = &favorites.series_names[side_index];
    let fav_charts = &favorites.chart_hashes[side_index];
    let has_packs = !fav_packs.is_empty();
    let series_pack_keys = (!fav_series.is_empty())
        .then(|| favorited_series_pack_keys(series_entries, |series| fav_series.contains(series)));
    let has_charts = !fav_charts.is_empty();

    let pack_is_favorited = |pack_key: &str| {
        (has_packs && fav_packs.contains(pack_key))
            || series_pack_keys
                .as_ref()
                .is_some_and(|keys| keys.contains(pack_key))
    };
    let song_is_favorited = |song: &SongData| {
        has_charts
            && song
                .charts
                .iter()
                .any(|chart| fav_charts.contains(&chart.short_hash))
    };

    let favorites_label = tr("SelectMusic", "Favorites");
    build_favorites_view_entries_with_label(
        grouped_entries,
        favorites_label.as_ref(),
        pack_is_favorited,
        song_is_favorited,
    )
}

#[cfg(test)]
pub(in crate::screens::select_music) fn build_favorites_view_entries_with(
    grouped_entries: &[MusicWheelEntry],
    mut pack_is_favorited: impl FnMut(&str) -> bool,
    mut song_is_favorited: impl FnMut(&SongData) -> bool,
) -> Vec<MusicWheelEntry> {
    build_favorites_view_entries_with_label(
        grouped_entries,
        "Favorites",
        |pack_key| pack_is_favorited(pack_key),
        |song| song_is_favorited(song),
    )
}

pub(in crate::screens::select_music) fn build_favorites_view_entries_with_label(
    grouped_entries: &[MusicWheelEntry],
    favorites_label: &str,
    mut pack_is_favorited: impl FnMut(&str) -> bool,
    mut song_is_favorited: impl FnMut(&SongData) -> bool,
) -> Vec<MusicWheelEntry> {
    let mut current_header_index = None;
    let mut current_pack_is_favorited = false;
    let mut pack_ranges = deadlib_collection::SmallVec::<[Range<usize>; 32]>::new();
    let mut loose_songs = Vec::new();

    for (index, entry) in grouped_entries.iter().enumerate() {
        match entry {
            MusicWheelEntry::PackHeader { pack_key, .. } => {
                if current_pack_is_favorited && let Some(header_index) = current_header_index {
                    pack_ranges.push(header_index..index);
                }
                current_header_index = Some(index);
                current_pack_is_favorited = pack_key.as_deref().is_some_and(&mut pack_is_favorited);
            }
            MusicWheelEntry::Song(song) => {
                if !current_pack_is_favorited && song_is_favorited(song) {
                    loose_songs.push(song.clone());
                }
            }
            MusicWheelEntry::Random(_) => {}
        }
    }
    if current_pack_is_favorited && let Some(header_index) = current_header_index {
        pack_ranges.push(header_index..grouped_entries.len());
    }

    loose_songs.sort_by_cached_key(|song| song_title_sort_key(song));
    pack_ranges.sort_by(|left, right| {
        ascii_case_insensitive_cmp(
            favorite_header_name(grouped_entries, left.start),
            favorite_header_name(grouped_entries, right.start),
        )
    });

    let total_capacity = loose_songs
        .len()
        .saturating_add(usize::from(!loose_songs.is_empty()))
        + pack_ranges
            .iter()
            .map(|range| range.end.saturating_sub(range.start))
            .sum::<usize>();
    let mut entries: Vec<MusicWheelEntry> = Vec::with_capacity(total_capacity);

    if !loose_songs.is_empty() {
        entries.push(MusicWheelEntry::PackHeader {
            name: Arc::from(favorites_label),
            original_index: 0,
            banner_path: None,
            song_count: loose_songs.len(),
            pack_key: None,
            parent_series: None,
        });
        entries.extend(loose_songs.into_iter().map(MusicWheelEntry::Song));
    }

    for range in pack_ranges {
        entries.push(grouped_entries[range.start].clone());
        for entry in &grouped_entries[range.start + 1..range.end] {
            if matches!(entry, MusicWheelEntry::Song(_)) {
                entries.push(entry.clone());
            }
        }
    }

    entries
}

pub(in crate::screens::select_music) fn favorite_header_name(entries: &[MusicWheelEntry], index: usize) -> &str {
    match entries.get(index) {
        Some(MusicWheelEntry::PackHeader { name, .. }) => name,
        Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_)) | None => "",
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn playlist_cache_entry<'a>(state: &'a State, id: &str) -> Option<&'a PlaylistCacheEntry> {
    state
        .playlist_library
        .iter()
        .find(|playlist| playlist.menu_entry.id == id)
}

pub(in crate::screens::select_music) fn refresh_recent_cache(state: &mut State) {
    let songs = songs_from_entries(&state.group_entries);
    let ranking = score_data::SongRankingIndex::new(&songs);
    let mut workspace = score_data::SongRankingWorkspace::default();
    state.recent_entries =
        build_recent_grouped_entries(&ranking, &mut workspace, &state.history).into();
}

pub(in crate::screens::select_music) fn refresh_popularity_cache(state: &mut State) {
    let songs = songs_from_entries(&state.group_entries);
    let ranking = score_data::SongRankingIndex::new(&songs);
    let mut workspace = score_data::SongRankingWorkspace::default();
    state.popularity_entries =
        build_popularity_grouped_entries(&ranking, &mut workspace, &state.history).into();
}

pub(in crate::screens::select_music) fn apply_wheel_sort(state: &mut State, sort_mode: WheelSortMode) {
    // Favorites are mutable while this sort is active, and the playlist sort
    // shows whichever playlist is active, so applying either again must still
    // rebuild the wheel.
    if state.sort_mode == sort_mode
        && !matches!(sort_mode, WheelSortMode::Favorites(_) | WheelSortMode::Playlist)
    {
        return;
    }

    let selected_song = selected_song_arc(state);
    let mut effective_sort_mode = sort_mode;
    if sort_mode != WheelSortMode::Series {
        state.expanded_series_name = None;
    }

    match sort_mode {
        WheelSortMode::Series => {
            state.all_entries = Arc::clone(&state.series_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.series_entries, song))
                .or_else(|| first_header_name(&state.series_entries));
            state.expanded_series_name = selected_song
                .as_ref()
                .and_then(|song| series_name_for_song(&state.series_entries, song))
                .or_else(|| {
                    state
                        .expanded_pack_name
                        .as_deref()
                        .and_then(|pack| series_name_for_pack(&state.series_entries, pack))
                        .map(Arc::clone)
                });
        }
        WheelSortMode::Group => {
            state.all_entries = Arc::clone(&state.group_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.group_entries, song))
                .or_else(|| first_header_name(&state.group_entries));
        }
        WheelSortMode::Title => {
            state.all_entries = Arc::clone(&state.title_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.title_entries, song))
                .or_else(|| first_header_name(&state.title_entries));
        }
        WheelSortMode::Artist => {
            state.all_entries = Arc::clone(&state.artist_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.artist_entries, song))
                .or_else(|| first_header_name(&state.artist_entries));
        }
        WheelSortMode::Genre => {
            state.all_entries = Arc::clone(&state.genre_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.genre_entries, song))
                .or_else(|| first_header_name(&state.genre_entries));
        }
        WheelSortMode::Bpm => {
            state.all_entries = Arc::clone(&state.bpm_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.bpm_entries, song))
                .or_else(|| first_header_name(&state.bpm_entries));
        }
        WheelSortMode::Length => {
            state.all_entries = Arc::clone(&state.length_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.length_entries, song))
                .or_else(|| first_header_name(&state.length_entries));
        }
        WheelSortMode::Meter => {
            state.all_entries = Arc::clone(&state.meter_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.meter_entries, song))
                .or_else(|| first_header_name(&state.meter_entries));
        }
        WheelSortMode::Popularity => {
            state.all_entries = Arc::clone(&state.popularity_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.popularity_entries, song))
                .or_else(|| first_header_name(&state.popularity_entries));
        }
        WheelSortMode::Recent => {
            state.all_entries = Arc::clone(&state.recent_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.recent_entries, song))
                .or_else(|| first_header_name(&state.recent_entries));
        }
        WheelSortMode::TopGrades => {
            state.all_entries = Arc::clone(&state.top_grades_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.top_grades_entries, song))
                .or_else(|| first_header_name(&state.top_grades_entries));
        }
        WheelSortMode::PopularityP1 => {
            state.all_entries = Arc::clone(&state.popularity_p1_entries);
            state.expanded_pack_name = first_header_name(&state.popularity_p1_entries);
        }
        WheelSortMode::PopularityP2 => {
            state.all_entries = Arc::clone(&state.popularity_p2_entries);
            state.expanded_pack_name = first_header_name(&state.popularity_p2_entries);
        }
        WheelSortMode::RecentP1 => {
            state.all_entries = Arc::clone(&state.recent_p1_entries);
            state.expanded_pack_name = first_header_name(&state.recent_p1_entries);
        }
        WheelSortMode::RecentP2 => {
            state.all_entries = Arc::clone(&state.recent_p2_entries);
            state.expanded_pack_name = first_header_name(&state.recent_p2_entries);
        }
        WheelSortMode::TopGradesP1 => {
            state.all_entries = Arc::clone(&state.top_grades_p1_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.top_grades_p1_entries, song))
                .or_else(|| first_header_name(&state.top_grades_p1_entries));
        }
        WheelSortMode::TopGradesP2 => {
            state.all_entries = Arc::clone(&state.top_grades_p2_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.top_grades_p2_entries, song))
                .or_else(|| first_header_name(&state.top_grades_p2_entries));
        }
        WheelSortMode::Favorites(side) => {
            // Simply Love's Preferred sort is per-player: the side whose Start
            // activated Favorites determines which profile's list is shown.
            state.all_entries = build_favorites_view_entries_for_side(
                &state.group_entries,
                &state.series_entries,
                side,
                &state.favorites,
            )
            .into();
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.all_entries, song))
                .or_else(|| first_header_name(&state.all_entries));
        }
        WheelSortMode::Playlist => {
            let active = state.active_playlist_id.as_deref();
            let playlist_entries = if active == Some(requests::REQUESTS_PLAYLIST_ID) {
                requests::playlist_entries(state)
            } else {
                active
                    .and_then(|active_id| playlist_cache_entry(state, active_id))
                    .map(|playlist| Arc::clone(&playlist.entries))
            };
            if let Some(playlist_entries) = playlist_entries {
                state.playlist_entries = playlist_entries;
                state.all_entries = Arc::clone(&state.playlist_entries);
                state.expanded_pack_name = selected_song
                    .as_ref()
                    .and_then(|song| group_name_for_song(&state.playlist_entries, song))
                    .or_else(|| first_header_name(&state.playlist_entries));
            } else {
                effective_sort_mode = WheelSortMode::Group;
                state.active_playlist_id = None;
                state.all_entries = Arc::clone(&state.group_entries);
                state.expanded_pack_name = selected_song
                    .as_ref()
                    .and_then(|song| group_name_for_song(&state.group_entries, song))
                    .or_else(|| first_header_name(&state.group_entries));
            }
        }
    }

    state.sort_mode = effective_sort_mode;
    rebuild_displayed_entries(state);

    state.selected_index = if let Some(song) = selected_song.as_ref() {
        song_entry_index(&state.entries, song).unwrap_or_else(|| {
            state
                .selected_index
                .min(state.entries.len().saturating_sub(1))
        })
    } else {
        state
            .selected_index
            .min(state.entries.len().saturating_sub(1))
    };

    if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index).cloned() {
        select_wheel_steps(state, song.as_ref());
    }

    state.prev_selected_index = state.selected_index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
    state.cached_song = None;
    state.cached_chart_ix_p1 = None;
    state.cached_chart_ix_p2 = None;
    state.cached_edits = None;
    state.cached_standard_chart_ixs = [None; NUM_STANDARD_DIFFICULTIES];
}

