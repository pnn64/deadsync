use super::super::*;

pub(in crate::screens::select_music) fn difficulty_rows<'a>(
    state: &'a State,
    song: Option<&'a Arc<SongData>>,
) -> ([SelectMusicDifficultyRow<'a>; SELECT_MUSIC_DIFFICULTY_ROWS], [usize; MAX_PLAYERS]) {
    let chart_type = state.session.play_style.chart_type();
    let cached_song = song.filter(|song| {
        state
            .cached_song
            .as_ref()
            .is_some_and(|cached| Arc::ptr_eq(cached, song))
            && state.cached_chart_type == chart_type
    });
    let edits = cached_song
        .and_then(|song| {
            state.cached_edits.as_ref().filter(|cache| {
                Arc::ptr_eq(&cache.song, song) && cache.chart_type == chart_type
            })
        })
        .map_or(&[][..], |cache| cache.indices.as_slice());
    let count = NUM_STANDARD_DIFFICULTIES + edits.len();
    let selections = if song.is_some() {
        [state.selected_steps_index, state.p2_selected_steps_index]
    } else {
        [state.preferred_difficulty_index, state.p2_preferred_difficulty_index]
    }
    .map(|index| index.min(count - 1));
    let focus = if state.session.play_style.is_versus() {
        selections[0].max(selections[1])
    } else {
        selections[0]
    };
    let first = focus.saturating_sub(SELECT_MUSIC_DIFFICULTY_ROWS - 1);

    let rows = std::array::from_fn(|slot| {
        let step_index = first + slot;
        let chart = cached_song.and_then(|song| {
            chart_ix_for_steps_index(&state.cached_standard_chart_ixs, step_index, edits)
                .and_then(|chart_ix| song.charts.get(chart_ix))
        });
        SelectMusicDifficultyRow { step_index, chart }
    });
    (rows, selections)
}

pub(in crate::screens) fn select_wheel_rows<'a>(
    entries: &'a [MusicWheelEntry],
    center: usize,
    translated: bool,
    is_expanded: impl Fn(&MusicWheelEntry) -> bool,
) -> [Option<SelectMusicWheelRow<'a>>; SELECT_MUSIC_WHEEL_ROWS] {
    if entries.is_empty() {
        return [None; SELECT_MUSIC_WHEEL_ROWS];
    }
    std::array::from_fn(|slot| {
        let offset = slot as isize - (SELECT_MUSIC_WHEEL_ROWS / 2) as isize;
        let entry = &entries[wheel_entry_index(center, offset, entries.len())];
        Some(match entry {
            MusicWheelEntry::Song(song) => SelectMusicWheelRow {
                title: song.display_title(translated),
                subtitle: song.display_subtitle(translated),
                artist: if translated && !song.translit_artist.trim().is_empty() {
                    &song.translit_artist
                } else {
                    &song.artist
                },
                song_count: None,
                expanded: false,
                action: None,
            },
            MusicWheelEntry::PackHeader { name, song_count, .. } => SelectMusicWheelRow {
                title: name,
                subtitle: "",
                artist: "",
                song_count: Some(*song_count),
                expanded: is_expanded(entry),
                action: None,
            },
            MusicWheelEntry::Random(action) => SelectMusicWheelRow {
                title: "",
                subtitle: "",
                artist: "",
                song_count: None,
                expanded: false,
                action: Some(match action {
                    WheelRandomAction::Reveal => SelectMusicWheelAction::RevealSong,
                    WheelRandomAction::Portal => SelectMusicWheelAction::PreviewedSong,
                }),
            },
        })
    })
}

/// Read the wheel and prepared chart and media data without cloning songs or rebuilding caches.
pub fn select_music_view<'a>(
    state: &'a State,
    stage_number: usize,
    loaded_banner: Option<&'a Arc<str>>,
) -> SelectMusicView<'a> {
    let translated = state.music_wheel.translated_titles;
    let rows = select_wheel_rows(&state.entries, state.selected_index, translated, |entry| {
        if entry.is_series_header() {
            matches!(entry, MusicWheelEntry::PackHeader { name, .. }
                if state.expanded_series_name.as_deref() == Some(name.as_ref()))
        } else {
            entry.section_key().is_some_and(|key| {
                state.expanded_pack_name.as_deref() == Some(key)
            })
        }
    });
    let song = focused_song(state);
    let play_style = state.session.play_style;
    let charts = immediate_selected_charts(state, play_style);
    let (difficulty_rows, step_indexes) = difficulty_rows(state, song);
    let prompt = if state.reload_ui.is_some() || delayed_selection_updates_blocked(state) {
        SelectMusicPrompt::Hidden
    } else {
        match state.song_launch_prompt {
            SongLaunchPrompt::Hidden => SelectMusicPrompt::Hidden,
            SongLaunchPrompt::OfferOptions => SelectMusicPrompt::OfferOptions,
            SongLaunchPrompt::EnteringOptions => SelectMusicPrompt::EnteringOptions,
        }
    };
    SelectMusicView {
        session_style: deadsync_theme::select_music::SessionStyleView {
            double: play_style.is_double(),
            versus: play_style.is_versus(),
            primary_side: profile_data::player_side_index(state.session.player_side),
        },
        rows,
        wheel_offset: state.wheel_offset_from_selection,
        wheel_locked: state.chance_lock_velocity.is_some(),
        sort: {
            use deadsync_theme::select_music::SelectMusicSortView as Sort;
            match state.sort_mode {
                WheelSortMode::Series => Sort::Series,
                WheelSortMode::Group => Sort::Group,
                WheelSortMode::Title => Sort::Title,
                WheelSortMode::Artist => Sort::Artist,
                WheelSortMode::Genre => Sort::Genre,
                WheelSortMode::Bpm => Sort::Bpm,
                WheelSortMode::Length => Sort::Length,
                WheelSortMode::Meter => Sort::Meter,
                WheelSortMode::Popularity => Sort::Popularity { side: None },
                WheelSortMode::Recent => Sort::Recent { side: None },
                WheelSortMode::TopGrades => Sort::TopGrades { side: None },
                WheelSortMode::PopularityP1 | WheelSortMode::PopularityP2 => Sort::Popularity {
                    side: Some(usize::from(state.sort_mode == WheelSortMode::PopularityP2)),
                },
                WheelSortMode::RecentP1 | WheelSortMode::RecentP2 => Sort::Recent {
                    side: Some(usize::from(state.sort_mode == WheelSortMode::RecentP2)),
                },
                WheelSortMode::TopGradesP1 | WheelSortMode::TopGradesP2 => Sort::TopGrades {
                    side: Some(usize::from(state.sort_mode == WheelSortMode::TopGradesP2)),
                },
                WheelSortMode::Favorites(side) => Sort::Favorites {
                    side: usize::from(side == profile_data::PlayerSide::P2),
                },
                WheelSortMode::Playlist => Sort::Playlist,
            }
        },
        selection_beat: selection_anim_beat(state),
        song: song.map(|song| SelectMusicSongView {
            music_length_seconds: song.music_length_seconds,
            title: song.display_title(translated),
            subtitle: song.display_subtitle(translated),
            artist: if translated && !song.translit_artist.is_empty() {
                &song.translit_artist
            } else {
                &song.artist
            },
            display_bpm: &song.display_bpm,
            display_bpm_range: song.chart_display_bpm_range(charts[if play_style.is_versus() {
                profile_data::player_side_index(state.session.player_side)
            } else { 0 }]),
        }),
        banner_texture: loaded_banner.filter(|key| {
            state.policy.media.show_banners && key.as_ref() == state.current_banner_key.as_ref()
        }),
        players: std::array::from_fn(|side| {
            let slot = if play_style.is_versus() { side } else { 0 };
            let joined = state.session.joined[side];
            let chart = charts[slot].filter(|_| joined);
            SelectMusicPlayerView {
                joined,
                name: state.profiles.display_names[side].as_ref(),
                chart,
                step_index: step_indexes[slot],
                local_records: state.scoreboxes[side]
                    .local_records(chart.map(|chart| chart.short_hash.as_str())),
            }
        }),
        difficulty_rows,
        stage_number: state.policy.presentation.show_stage_display.then_some(stage_number),
        music_rate: state.session.music_rate,
        prompt,
    }
}

pub(in crate::screens::select_music) fn song_entry_index(entries: &[MusicWheelEntry], target_song: &Arc<SongData>) -> Option<usize> {
    entries
        .iter()
        .position(|e| matches!(e, MusicWheelEntry::Song(song) if Arc::ptr_eq(song, target_song)))
}

pub(in crate::screens::select_music) fn first_song_entry_index(entries: &[MusicWheelEntry]) -> Option<usize> {
    entries
        .iter()
        .position(|entry| matches!(entry, MusicWheelEntry::Song(_)))
}

pub(in crate::screens::select_music) fn group_name_for_song(
    grouped_entries: &[MusicWheelEntry],
    target_song: &Arc<SongData>,
) -> Option<Arc<str>> {
    let mut current_pack_key: Option<&Arc<str>> = None;
    for entry in grouped_entries {
        match entry {
            MusicWheelEntry::PackHeader {
                pack_key: None,
                parent_series: Some(_),
                ..
            } => {}
            MusicWheelEntry::PackHeader { name, pack_key, .. } => {
                current_pack_key = Some(pack_key.as_ref().unwrap_or(name));
            }
            MusicWheelEntry::Song(song) => {
                if Arc::ptr_eq(song, target_song) {
                    return current_pack_key.map(Arc::clone);
                }
            }
            MusicWheelEntry::Random(_) => {}
        }
    }
    None
}

pub(in crate::screens::select_music) fn series_name_for_song(
    series_entries: &[MusicWheelEntry],
    target_song: &Arc<SongData>,
) -> Option<Arc<str>> {
    let mut current_series: Option<&Arc<str>> = None;
    for entry in series_entries {
        match entry {
            MusicWheelEntry::PackHeader {
                pack_key: Some(_),
                parent_series,
                ..
            } => current_series = parent_series.as_ref(),
            MusicWheelEntry::PackHeader {
                parent_series: None,
                ..
            } => current_series = None,
            MusicWheelEntry::PackHeader { .. } => {}
            MusicWheelEntry::Song(song) if Arc::ptr_eq(song, target_song) => {
                return current_series.map(Arc::clone);
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    None
}

pub(in crate::screens::select_music) fn series_name_for_pack<'a>(
    series_entries: &'a [MusicWheelEntry],
    pack_key: &str,
) -> Option<&'a Arc<str>> {
    series_entries.iter().find_map(|entry| match entry {
        MusicWheelEntry::PackHeader {
            pack_key: Some(key),
            parent_series,
            ..
        } if key.as_ref() == pack_key => parent_series.as_ref(),
        _ => None,
    })
}

pub(in crate::screens::select_music) fn selected_group_header_for_folder_stats(
    state: &State,
) -> Option<(usize, &str, Option<&Arc<Path>>)> {
    if !matches!(
        state.sort_mode,
        WheelSortMode::Series | WheelSortMode::Group
    ) {
        return None;
    }
    let pack_index = match state.entries.get(state.selected_index)? {
        MusicWheelEntry::PackHeader {
            pack_key: Some(pack_key),
            ..
        } => state
            .folder_stats
            .pack_by_key
            .get(pack_key.as_ref())
            .copied(),
        MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        MusicWheelEntry::Song(song) => state
            .folder_stats
            .pack_by_song
            .get(&(Arc::as_ptr(song) as usize))
            .copied(),
    }?;
    let header_index = state.folder_stats.packs.get(pack_index)?.header_index;
    match state.group_entries.get(header_index)? {
        MusicWheelEntry::PackHeader {
            name, banner_path, ..
        } => Some((pack_index, name.as_ref(), banner_path.as_ref())),
        MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => None,
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn folder_stats_preferred_difficulty(preferred_idx: usize) -> &'static str {
    STANDARD_DIFFICULTY_NAMES[preferred_idx.min(NUM_STANDARD_DIFFICULTIES.saturating_sub(1))]
}

pub(in crate::screens::select_music) fn build_folder_stats_summary(
    state: &State,
    pack_index: usize,
    side: profile_data::PlayerSide,
    target_chart_type: &str,
    difficulty: &str,
) -> score_data::FolderStatsSummary {
    let chart_type_index = ["dance-single", "dance-double", "pump-single", "pump-double"]
        .iter()
        .position(|chart_type| target_chart_type.eq_ignore_ascii_case(chart_type));
    let side_index = profile_data::player_side_index(side);
    if let Some(chart_type_index) = chart_type_index {
        let cached = {
            let summaries = state.folder_stats.summaries.borrow();
            summaries
                .get(pack_index)
                .and_then(|pack| pack.by_side_chart[side_index][chart_type_index].get(difficulty))
                .copied()
        };
        if let Some(summary) = cached {
            return summary;
        }
    }

    let Some(pack) = state.folder_stats.packs.get(pack_index) else {
        return score_data::FolderStatsSummary::default();
    };
    let history = &state.history.sides[side_index];
    let songs = state.group_entries[pack.entry_range.clone()]
        .iter()
        .filter_map(|entry| match entry {
            MusicWheelEntry::Song(song) => Some(song.as_ref()),
            MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        });
    let summary = score_data::folder_stats_summary(songs, target_chart_type, difficulty, |hash| {
        history_score(history, hash)
    });
    if let Some(chart_type_index) = chart_type_index
        && let Some(pack) = state
            .folder_stats
            .summaries
            .borrow_mut()
            .get_mut(pack_index)
    {
        pack.by_side_chart[side_index][chart_type_index].insert(difficulty.to_owned(), summary);
    }
    summary
}

#[inline(always)]
pub(in crate::screens::select_music) fn alpha_group_label(bucket: u8) -> String {
    match bucket {
        0 => tr("SelectMusic", "AlphaGroupOther").to_string(),
        1 => tr("SelectMusic", "AlphaGroupDigits").to_string(),
        b => alpha_group_char(b).unwrap_or('?').to_string(),
    }
}

pub(in crate::screens::select_music) fn song_sort_group_label(group: &SongSortGroup) -> String {
    match group {
        SongSortGroup::Title(bucket) | SongSortGroup::Artist(bucket) => alpha_group_label(*bucket),
        SongSortGroup::Genre(Some(genre)) => genre.clone(),
        SongSortGroup::Genre(None) => tr("SelectMusic", "UnknownGenre").to_string(),
        SongSortGroup::Bpm { lo, hi } => format!("{lo:03}-{hi:03}"),
        SongSortGroup::Length { lo, hi } => {
            format!("{}-{}", format_chart_length(*lo), format_chart_length(*hi))
        }
        // ITGmania's SORT_METER uses %d. These names also identify the
        // opened section and its selected chart, so preserve the full meter.
        SongSortGroup::Meter(Some(meter)) => meter.to_string(),
        SongSortGroup::Meter(None) => tr("SelectMusic", "NotAvailable").to_string(),
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn first_header_name(entries: &[MusicWheelEntry]) -> Option<Arc<str>> {
    entries.iter().find_map(|e| match e {
        MusicWheelEntry::PackHeader {
            pack_key: None,
            parent_series: Some(_),
            ..
        } => None,
        MusicWheelEntry::PackHeader { name, pack_key, .. } => {
            Some(Arc::clone(pack_key.as_ref().unwrap_or(name)))
        }
        MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => None,
    })
}

pub(in crate::screens::select_music) const fn write_header_song_count(
    entries: &mut [MusicWheelEntry],
    header_index: Option<usize>,
    count: usize,
) {
    let Some(header_index) = header_index else {
        return;
    };
    if let MusicWheelEntry::PackHeader { song_count, .. } = &mut entries[header_index] {
        *song_count = count;
    }
}

pub(in crate::screens::select_music) fn songs_from_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<Arc<SongData>> {
    grouped_entries
        .iter()
        .filter_map(|e| match e {
            MusicWheelEntry::Song(song) => Some(song.clone()),
            MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        })
        .collect()
}

pub(in crate::screens::select_music) struct SeriesPackEntries {
    pub(in crate::screens::select_music) sort_key: String,
    pub(in crate::screens::select_music) series: Option<String>,
    pub(in crate::screens::select_music) entries: Vec<MusicWheelEntry>,
}

pub(in crate::screens::select_music) enum SeriesTopLevel {
    Pack(SeriesPackEntries),
    Series {
        name: String,
        packs: Vec<SeriesPackEntries>,
    },
}

pub(in crate::screens::select_music) fn series_pack_entries(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
    source: SelectMusicSeriesSource,
) -> Vec<SeriesPackEntries> {
    let starts: Vec<usize> = group_entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            matches!(entry, MusicWheelEntry::PackHeader { .. }).then_some(index)
        })
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(index, start)| {
            let end = starts
                .get(index + 1)
                .copied()
                .unwrap_or(group_entries.len());
            let MusicWheelEntry::PackHeader {
                original_index,
                name,
                ..
            } = &group_entries[*start]
            else {
                return None;
            };
            let pack = packs.get(*original_index)?;
            let sort_title = pack.sort_title.trim();
            let sort_key = if sort_title.is_empty() {
                name
            } else {
                sort_title
            };
            let series = match source {
                SelectMusicSeriesSource::PackIni => pack.series.trim(),
                SelectMusicSeriesSource::Folder => pack.folder_series.trim(),
            };
            let series = (!series.is_empty()).then(|| series.to_string());
            Some(SeriesPackEntries {
                sort_key: sort_key.to_ascii_lowercase(),
                series,
                entries: group_entries[*start..end].to_vec(),
            })
        })
        .collect()
}

pub(in crate::screens::select_music) fn push_series_pack(
    entries: &mut Vec<MusicWheelEntry>,
    mut pack: SeriesPackEntries,
    parent_series: Option<&str>,
) {
    if let Some(MusicWheelEntry::PackHeader {
        parent_series: parent,
        ..
    }) = pack.entries.first_mut()
    {
        *parent = parent_series.map(Arc::from);
    }
    entries.extend(pack.entries);
}

pub(in crate::screens::select_music) fn build_series_grouped_entries_from(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
    source: SelectMusicSeriesSource,
) -> Vec<MusicWheelEntry> {
    let mut series = FxHashMap::<String, Vec<SeriesPackEntries>>::default();
    let mut top_level = Vec::new();
    for pack in series_pack_entries(group_entries, packs, source) {
        if let Some(name) = pack.series.clone() {
            series.entry(name).or_default().push(pack);
        } else {
            top_level.push(SeriesTopLevel::Pack(pack));
        }
    }
    for (name, mut packs) in series {
        packs.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
        top_level.push(SeriesTopLevel::Series { name, packs });
    }
    top_level.sort_by_cached_key(|entry| match entry {
        SeriesTopLevel::Pack(pack) => pack.sort_key.clone(),
        SeriesTopLevel::Series { name, .. } => name.to_ascii_lowercase(),
    });

    let mut entries = Vec::with_capacity(group_entries.len().saturating_add(top_level.len()));
    for entry in top_level {
        match entry {
            SeriesTopLevel::Pack(pack) => push_series_pack(&mut entries, pack, None),
            SeriesTopLevel::Series { name, packs } => {
                let banner_path = packs.first().and_then(|pack| match pack.entries.first() {
                    Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.clone(),
                    _ => None,
                });
                let song_count = packs
                    .iter()
                    .flat_map(|pack| pack.entries.iter())
                    .filter(|entry| matches!(entry, MusicWheelEntry::Song(_)))
                    .count();
                let name: Arc<str> = Arc::from(name.as_str());
                entries.push(MusicWheelEntry::PackHeader {
                    name: Arc::clone(&name),
                    // Simply Love inherits one white parent-section color;
                    // child packs keep their original song-group indices.
                    original_index: 0,
                    banner_path,
                    song_count,
                    pack_key: None,
                    parent_series: Some(Arc::clone(&name)),
                });
                for pack in packs {
                    push_series_pack(&mut entries, pack, Some(&name));
                }
            }
        }
    }
    entries
}

#[cfg(test)]
pub(in crate::screens::select_music) fn build_series_grouped_entries(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
) -> Vec<MusicWheelEntry> {
    build_series_grouped_entries_from(group_entries, packs, SelectMusicSeriesSource::PackIni)
}

pub(in crate::screens::select_music) fn song_group_color_indices(packs: &[SongPack]) -> Vec<usize> {
    // ITGmania assigns SongGroupColor from the case-sensitive std::map that
    // holds physical group folders, before applying pack.ini SortTitle.
    let mut group_order = (0..packs.len()).collect::<Vec<_>>();
    group_order.sort_by(|&left, &right| packs[left].group_name.cmp(&packs[right].group_name));
    let mut color_indices = vec![0; packs.len()];
    for (color_index, pack_index) in group_order.into_iter().enumerate() {
        color_indices[pack_index] = color_index;
    }
    color_indices
}

pub(in crate::screens::select_music) fn single_header_song_entries(
    header: String,
    songs: impl IntoIterator<Item = Arc<SongData>>,
) -> Vec<MusicWheelEntry> {
    let songs: Vec<Arc<SongData>> = songs.into_iter().collect();
    let count = songs.len();
    let mut entries = Vec::with_capacity(count.saturating_add(1));
    entries.push(MusicWheelEntry::PackHeader {
        name: Arc::from(header),
        original_index: 0,
        banner_path: None,
        song_count: count,
        pack_key: None,
        parent_series: None,
    });
    entries.extend(songs.into_iter().map(MusicWheelEntry::Song));
    entries
}

pub(in crate::screens::select_music) fn grouped_song_entries(groups: Vec<GroupedSongs>) -> Vec<MusicWheelEntry> {
    let mut entries = Vec::with_capacity(
        groups
            .iter()
            .map(|group| group.songs.len().saturating_add(1))
            .sum(),
    );
    for (header_idx, group) in groups.into_iter().enumerate() {
        entries.push(MusicWheelEntry::PackHeader {
            name: Arc::from(song_sort_group_label(&group.group)),
            original_index: header_idx,
            banner_path: None,
            song_count: group.songs.len(),
            pack_key: None,
            parent_series: None,
        });
        entries.extend(group.songs.into_iter().map(MusicWheelEntry::Song));
    }
    entries
}

pub(in crate::screens::select_music) fn build_title_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(title_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(in crate::screens::select_music) fn build_artist_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(artist_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(in crate::screens::select_music) fn build_genre_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(genre_grouped_songs(
        songs_from_entries(grouped_entries),
        tr("SelectMusic", "UnknownGenre").as_ref(),
    ))
}

