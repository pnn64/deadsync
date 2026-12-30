use super::*;

#[inline(always)]
pub(super) fn cached_score_exists(score: score_data::CachedScore) -> bool {
    score.grade != score_data::Grade::Failed || score.score_percent > 0.0
}

pub(super) fn history_score(
    history: &SelectMusicHistorySideView,
    chart_hash: &str,
) -> Option<score_data::CachedScore> {
    history
        .cached_scores
        .binary_search_by(|(hash, _)| hash.as_str().cmp(chart_hash))
        .ok()
        .map(|index| history.cached_scores[index].1)
}

pub(super) fn song_has_cached_score(
    song: &SongData,
    history: &SelectMusicHistoryView,
    session: SelectMusicSessionView,
) -> bool {
    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        if !session.side_joined(side) {
            continue;
        }
        let side_history = &history.sides[profile_data::player_side_index(side)];
        for chart in &song.charts {
            if history_score(side_history, &chart.short_hash).is_some_and(cached_score_exists) {
                return true;
            }
        }
    }
    false
}

pub(super) fn joined_local_profile_ids(
    session: SelectMusicSessionView,
    profiles: &SelectMusicProfileView,
) -> Vec<String> {
    let mut profile_ids = Vec::with_capacity(2);
    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        if !session.side_joined(side) {
            continue;
        }
        let Some(profile_id) = profiles.local_profile_id(side) else {
            continue;
        };
        if !profile_ids.iter().any(|id| id == profile_id) {
            profile_ids.push(profile_id.to_owned());
        }
    }
    profile_ids
}

pub(super) fn sync_new_pack_names(
    profile_ids: &[String],
    scanned_pack_names: Vec<String>,
    scored_pack_names: &FxHashSet<String>,
    mode: NewPackMode,
    profiles: &SelectMusicProfileView,
    known_packs: &mut profile_data::KnownPackSnapshot,
) -> (FxHashSet<String>, Vec<crate::SimplyLoveProfileRequest>) {
    match mode {
        NewPackMode::Disabled => {
            for (idx, profile_id) in profiles.local_profile_ids.iter().enumerate() {
                if profile_id.as_ref().is_some_and(|id| {
                    profile_ids
                        .iter()
                        .any(|profile_id| profile_id == id.as_ref())
                }) {
                    known_packs.names[idx].extend(scanned_pack_names.iter().cloned());
                }
            }
            let requests = (!profile_ids.is_empty() && !scanned_pack_names.is_empty())
                .then(|| crate::SimplyLoveProfileRequest::MarkPacksKnown {
                    profile_ids: profile_ids.to_vec(),
                    pack_names: scanned_pack_names,
                })
                .into_iter()
                .collect();
            (FxHashSet::default(), requests)
        }
        NewPackMode::OpenPack => {
            let mut unknown = FxHashSet::default();
            let mut requests = Vec::new();
            for profile_id in profile_ids {
                let Some(side_idx) = profiles
                    .local_profile_ids
                    .iter()
                    .position(|id| id.as_deref() == Some(profile_id.as_str()))
                else {
                    continue;
                };
                if known_packs.names[side_idx].is_empty() && !scanned_pack_names.is_empty() {
                    for (idx, id) in profiles.local_profile_ids.iter().enumerate() {
                        if id.as_deref() == Some(profile_id) {
                            known_packs.names[idx].extend(scanned_pack_names.iter().cloned());
                        }
                    }
                    requests.push(crate::SimplyLoveProfileRequest::MarkPacksKnown {
                        profile_ids: vec![profile_id.clone()],
                        pack_names: scanned_pack_names.clone(),
                    });
                } else {
                    unknown.extend(
                        scanned_pack_names
                            .iter()
                            .filter(|name| !known_packs.names[side_idx].contains(name.as_str()))
                            .cloned(),
                    );
                }
            }
            (unknown, requests)
        }
        NewPackMode::HasScore => (
            scanned_pack_names
                .into_iter()
                .filter(|name| !scored_pack_names.contains(name.as_str()))
                .collect(),
            Vec::new(),
        ),
    }
}

pub(super) fn maybe_clear_selected_pack_on_score(state: &mut State, mode: NewPackMode) {
    if mode != NewPackMode::HasScore
        || !matches!(
            state.sort_mode,
            WheelSortMode::Series | WheelSortMode::Group
        )
        || state.new_pack_names.is_empty()
    {
        return;
    }
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let song = song.clone();
    if !song_has_cached_score(&song, &state.history, state.session) {
        return;
    }
    let Some(pack_name) = group_name_for_song(&state.entries, &song) else {
        return;
    };
    state.new_pack_names.remove(pack_name.as_ref());
}

#[must_use]
pub fn is_difficulty_playable(
    song: &Arc<SongData>,
    chart_type: &str,
    difficulty_index: usize,
) -> bool {
    song.has_standard_difficulty(chart_type, difficulty_index)
}

pub(super) fn ensure_chart_cache_for_song(
    state: &mut State,
    song: &Arc<SongData>,
    chart_type: &'static str,
    is_versus: bool,
) {
    if is_versus {
        let (steps, preferred) = synchronize_song_charts(
            song,
            gameplay_play_style_from_profile(state.session.play_style),
            Some([state.cached_steps_index_p1, state.cached_steps_index_p2]),
            [state.selected_steps_index, state.p2_selected_steps_index],
            [state.preferred_difficulty_index, state.p2_preferred_difficulty_index],
        );
        [state.selected_steps_index, state.p2_selected_steps_index] = steps;
        [state.preferred_difficulty_index, state.p2_preferred_difficulty_index] = preferred;
    }

    let song_changed = state
        .cached_song
        .as_ref()
        .is_none_or(|s| !Arc::ptr_eq(s, song));
    let type_changed = state.cached_chart_type != chart_type;
    let p1_changed = state.cached_steps_index_p1 != state.selected_steps_index;
    let p2_changed = state.cached_steps_index_p2 != state.p2_selected_steps_index;

    if song_changed || type_changed {
        state.cached_standard_chart_ixs = song.standard_chart_indices(chart_type);
        state.cached_edits = None;
    }
    if song_changed {
        state.cached_bpm_timeline = BpmTimeline::new(&song.normalized_bpms);
    }

    let rebuild_edits = state
        .cached_edits
        .as_ref()
        .is_none_or(|c| !Arc::ptr_eq(&c.song, song) || c.chart_type != chart_type);
    if rebuild_edits {
        state.cached_edits = Some(EditSortCache {
            song: song.clone(),
            chart_type,
            indices: song.edit_chart_indices_sorted(chart_type),
        });
    }

    let edits: &[usize] = state
        .cached_edits
        .as_ref()
        .map_or(&[], |c| c.indices.as_slice());

    if song_changed || type_changed || p1_changed {
        state.cached_chart_ix_p1 = chart_ix_for_steps_index(
            &state.cached_standard_chart_ixs,
            state.selected_steps_index,
            edits,
        );
    }
    if !is_versus {
        state.cached_chart_ix_p2 = None;
    } else if song_changed || type_changed || p2_changed || state.cached_chart_ix_p2.is_none() {
        // Recover from stale/missing P2 cache without requiring wheel movement.
        state.cached_chart_ix_p2 = chart_ix_for_steps_index(
            &state.cached_standard_chart_ixs,
            state.p2_selected_steps_index,
            edits,
        );
    }

    state.cached_song = Some(song.clone());
    state.cached_chart_type = chart_type;
    state.cached_steps_index_p1 = state.selected_steps_index;
    state.cached_steps_index_p2 = state.p2_selected_steps_index;
}

#[inline(always)]
pub(super) fn displayed_chart_matches(
    displayed: Option<&DisplayedChart>,
    song: &Arc<SongData>,
    desired_ix: Option<usize>,
) -> bool {
    match (displayed, desired_ix) {
        (Some(d), Some(ix)) => Arc::ptr_eq(&d.song, song) && d.chart_ix == ix,
        (None, None) => true,
        _ => false,
    }
}

pub(super) fn apply_initial_steps_for_song(
    state: &mut State,
    song: &SongData,
    target_chart_type: &str,
    chart_hash: Option<&str>,
) -> bool {
    if let Some(hash) = chart_hash
        && let Some(idx) = song.steps_index_for_chart_hash(target_chart_type, hash)
    {
        state.selected_steps_index = idx;
        if idx < STANDARD_DIFFICULTY_COUNT {
            state.preferred_difficulty_index = idx;
        }
        state.p2_selected_steps_index = state.selected_steps_index;
        state.p2_preferred_difficulty_index = state.preferred_difficulty_index;
        return true;
    }

    if let Some(idx) = song.best_steps_index(target_chart_type, state.preferred_difficulty_index) {
        state.selected_steps_index = idx;
    }
    if let Some(idx) = song.best_steps_index(target_chart_type, state.p2_preferred_difficulty_index)
    {
        state.p2_selected_steps_index = idx;
    } else {
        state.p2_selected_steps_index = state.selected_steps_index;
    }
    false
}

/// Apply loaded preferences to changed wheel slots, retaining unchanged charts.
/// The primary slot belongs to the active side in singles and P1 in versus.
pub fn apply_profile_preferences(state: &mut State, preferred_difficulties: [Option<usize>; 2]) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.clone()),
        _ => None,
    };
    let chart_type = state.session.play_style.chart_type();
    if let Some(preferred) = preferred_difficulties[0] {
        state.preferred_difficulty_index = preferred;
        state.selected_steps_index = song
            .as_ref()
            .and_then(|song| song.best_steps_index(chart_type, preferred))
            .unwrap_or(preferred);
    }
    if let Some(preferred) = preferred_difficulties[1] {
        state.p2_preferred_difficulty_index = preferred;
        state.p2_selected_steps_index = song
            .as_ref()
            .and_then(|song| song.best_steps_index(chart_type, preferred))
            .unwrap_or(preferred);
    }
    trigger_immediate_refresh(state);
    prime_displayed_chart_data(state);
}

/// ITGmania's PlayerJoined selects the first playable chart for the new player.
pub fn apply_player_join(
    state: &mut State,
    session: SelectMusicSessionView,
    join_side: profile_data::PlayerSide,
    preferred_difficulties: [usize; 2],
) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.as_ref()),
        _ => None,
    };
    let plan = select_music_join_charts(
        SelectMusicJoinContext {
            active_side: session.player_side,
            join_side,
            selected_steps: state.selected_steps_index,
            preferred_difficulty: state.preferred_difficulty_index,
            p1_profile_preferred: preferred_difficulties[0],
            p2_profile_preferred: preferred_difficulties[1],
        },
        song,
        session.play_style,
    );
    state.session = session;
    state.selected_steps_index = plan.selected_steps;
    state.preferred_difficulty_index = plan.preferred_difficulty;
    state.p2_selected_steps_index = plan.p2_selected_steps;
    state.p2_preferred_difficulty_index = plan.p2_preferred_difficulty;

    trigger_immediate_refresh(state);
    prime_displayed_chart_data(state);
}

pub(super) fn meter_sort_section_meter(sort_mode: WheelSortMode, section: Option<&str>) -> Option<u32> {
    if sort_mode != WheelSortMode::Meter {
        return None;
    }
    section?.parse().ok()
}

pub(super) fn select_wheel_steps(state: &mut State, song: &SongData) {
    let chart_type = state.session.play_style.chart_type();
    let section = state.expanded_pack_name.as_deref().filter(|_| {
        !matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Random(_))
        )
    });
    let meter_index = meter_sort_section_meter(state.sort_mode, section)
        .and_then(|meter| song.steps_index_for_meter(chart_type, meter));
    if let Some(index) = meter_index
        .or_else(|| song.best_steps_index(chart_type, state.preferred_difficulty_index))
    {
        state.selected_steps_index = index;
    }
    if let Some(index) = meter_index
        .or_else(|| song.best_steps_index(chart_type, state.p2_preferred_difficulty_index))
    {
        state.p2_selected_steps_index = index;
    }
}

#[cfg(feature = "reference-tests")]
pub fn select_preferred_steps(state: &mut State) {
    if let Some(song) = focused_song(state).cloned() {
        select_wheel_steps(state, &song);
    }
}

pub(super) fn rebuild_displayed_entries(state: &mut State) {
    state.wheel_sections.sync(&state.all_entries);
    fill_displayed_entries(
        &mut state.entries,
        &state.wheel_sections,
        state.expanded_series_name.as_deref(),
        state.expanded_pack_name.as_deref(),
        state.policy.interaction.wheel_style,
        state.policy.interaction.hide_inactive_series,
    );
    if state.policy.interaction.show_random_entries {
        let pool = state
            .random_song_pool
            .get_or_insert_with(RandomSongPool::default);
        pool.sync(&state.all_entries, state.session.play_style.chart_type());
        if !pool.is_empty() {
            state.entries.extend([
                MusicWheelEntry::Random(WheelRandomAction::Reveal),
                MusicWheelEntry::Random(WheelRandomAction::Portal),
            ]);
        }
    }
    state.chance_lock_velocity = None;
    state.portal_song = None;
    if state.entries.is_empty() {
        state.wheel_offset_from_selection = 0.0;
    }
    state.wheel_content_generation = next_wheel_content_generation();
}

pub(super) fn clear_wheel_item_bg(state: &mut State) {
    state.last_requested_wheel_item_bg_paths.clear();
    state.wheel_item_bg_texture_keys.clear();
    state.wheel_item_bg_revision += 1;
    state.wheel_item_bg_layout = None;
}

/// Boundaries between contiguous song runs in the current immutable sort.
/// Reopening a section can skip hidden runs entirely. A replacement sort
/// rebuilds the boundaries and reuses their storage.
#[derive(Default)]
pub(super) struct WheelSectionIndex {
    pub(super) source: Arc<[MusicWheelEntry]>,
    pub(super) boundaries: Vec<usize>,
    pub(super) has_pack_headers: bool,
}

impl WheelSectionIndex {
    pub(super) fn sync(&mut self, source: &Arc<[MusicWheelEntry]>) {
        if Arc::ptr_eq(&self.source, source) {
            return;
        }
        self.source = Arc::clone(source);
        self.boundaries.clear();
        self.has_pack_headers = false;
        for (index, entry) in source.iter().enumerate() {
            match entry {
                MusicWheelEntry::Song(_) => continue,
                MusicWheelEntry::PackHeader { .. } => self.has_pack_headers = true,
                MusicWheelEntry::Random(_) => {}
            }
            self.boundaries.push(index);
        }
    }
}

#[cfg(test)]
pub(super) fn build_displayed_entries(
    all_entries: &[MusicWheelEntry],
    expanded_series_name: Option<&str>,
    expanded_pack_name: Option<&str>,
    wheel_style: deadsync_config::theme::SelectMusicWheelStyle,
    hide_inactive_series: bool,
) -> Vec<MusicWheelEntry> {
    let mut entries = Vec::with_capacity(all_entries.len());
    let mut sections = WheelSectionIndex::default();
    sections.sync(&Arc::from(all_entries));
    fill_displayed_entries(
        &mut entries,
        &sections,
        expanded_series_name,
        expanded_pack_name,
        wheel_style,
        hide_inactive_series,
    );
    entries
}

pub(super) fn fill_displayed_entries(
    entries: &mut Vec<MusicWheelEntry>,
    sections: &WheelSectionIndex,
    expanded_series_name: Option<&str>,
    expanded_pack_name: Option<&str>,
    wheel_style: deadsync_config::theme::SelectMusicWheelStyle,
    hide_inactive_series: bool,
) {
    let all_entries = &sections.source;
    entries.clear();
    entries.reserve(all_entries.len());
    if !sections.has_pack_headers {
        entries.extend_from_slice(all_entries);
        return;
    }

    // Simply Love parity: IIDX pack focus hides every inactive pack and Series
    // header, while retaining the active pack's parent. `Hide Inactive Series`
    // only focuses a Series before drilling into one of its child packs.
    let show_only_active_pack = expanded_pack_name.is_some()
        && matches!(
            wheel_style,
            deadsync_config::theme::SelectMusicWheelStyle::Iidx
        );
    let focus_open_series =
        hide_inactive_series && expanded_series_name.is_some() && expanded_pack_name.is_none();
    let show_only_active_series_header = show_only_active_pack || focus_open_series;

    let mut show_songs = false;
    for (boundary, &index) in sections.boundaries.iter().enumerate() {
        let entry = &all_entries[index];
        match entry {
            MusicWheelEntry::PackHeader {
                name,
                pack_key,
                parent_series,
                ..
            } if pack_key.is_none() && parent_series.is_some() => {
                show_songs = false;
                if !show_only_active_series_header || expanded_series_name == Some(name.as_ref()) {
                    entries.push(entry.clone());
                }
            }
            MusicWheelEntry::PackHeader {
                name,
                pack_key,
                parent_series,
                ..
            } => {
                let section_key = pack_key.as_deref().unwrap_or_else(|| name.as_ref());
                let parent_is_open = parent_series
                    .as_deref()
                    .is_none_or(|parent| expanded_series_name == Some(parent));
                let pack_visible = parent_is_open
                    && (!focus_open_series || parent_series.as_deref() == expanded_series_name)
                    && (!show_only_active_pack || expanded_pack_name == Some(section_key));
                if pack_visible {
                    entries.push(entry.clone());
                }
                show_songs = pack_visible && expanded_pack_name == Some(section_key);
            }
            MusicWheelEntry::Song(_) => unreachable!("song entries are inside the indexed runs"),
            MusicWheelEntry::Random(_) => entries.push(entry.clone()),
        }
        if show_songs {
            let end = sections
                .boundaries
                .get(boundary + 1)
                .copied()
                .unwrap_or(all_entries.len());
            entries.extend_from_slice(&all_entries[index + 1..end]);
        }
    }
}

#[inline(always)]
pub(super) fn selected_song_arc(state: &State) -> Option<Arc<SongData>> {
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.clone()),
        _ => None,
    }
}

/// The currently playable song, including the stable preview of a Random row.
#[must_use]
pub fn focused_song(state: &State) -> Option<&Arc<SongData>> {
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song),
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal)) => state.portal_song.as_ref(),
        _ => None,
    }
}

pub(super) fn choose_random_song(state: &State, action: WheelRandomAction) -> Option<Arc<SongData>> {
    let session = state.session;
    let preferred = std::array::from_fn(|side| {
        session.joined[side].then_some(if side == 1 && session.play_style.is_versus() {
            state.p2_preferred_difficulty_index
        } else {
            state.preferred_difficulty_index
        })
    });
    let section = match action {
        WheelRandomAction::Portal => state.expanded_pack_name.as_deref(),
        WheelRandomAction::Reveal => None,
    };
    state
        .random_song_pool
        .as_ref()?
        .pick(preferred, section, deadlib_random::random_u64())
        .cloned()
}

pub(super) fn prepare_portal_song(state: &mut State) {
    if state.portal_song.is_some() {
        return;
    }
    if let Some(song) = choose_random_song(state, WheelRandomAction::Portal) {
        select_wheel_steps(state, &song);
        state.portal_song = Some(song);
    }
}

pub(super) fn song_choice(state: &State, song: Arc<SongData>) -> SongSelection {
    SongSelection {
        song,
        steps: [state.selected_steps_index, state.p2_selected_steps_index],
        preferred: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
    }
}

pub fn selected_song_choice(state: &State) -> Option<SongSelection> {
    focused_song(state).map(|song| song_choice(state, Arc::clone(song)))
}

pub(super) fn reload_selected_song(state: &State) -> Option<ThemeEffect> {
    let Some(song) = selected_song_arc(state) else {
        return None;
    };
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Content(crate::SimplyLoveContentRequest::ReloadSong {
            simfile_path: song.simfile_path.clone(),
        }),
    ))
}

#[inline(always)]
pub(super) fn song_delete_shortcut_allowed(state: &State) -> bool {
    state.policy.allow_song_deletion
        && state.nav_key_held_direction.is_none()
        && state.wheel_offset_from_selection.abs() < 0.0001
        && state.song_launch_prompt == SongLaunchPrompt::Hidden
        && state.exit_prompt == ExitPromptState::None
        && state.song_delete_prompt.is_none()
        && !delayed_selection_updates_blocked(state)
        && matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Song(_))
        )
}

pub(super) fn begin_song_delete_prompt(state: &mut State) -> bool {
    if !song_delete_shortcut_allowed(state) {
        return false;
    }
    let Some(song) = selected_song_arc(state) else {
        return false;
    };
    let directory = song
        .simfile_path
        .parent()
        .unwrap_or(song.simfile_path.as_path())
        .display()
        .to_string();
    state.song_delete_prompt = Some(SongDeletePromptState {
        simfile_path: song.simfile_path.clone(),
        title: song.display_full_title(false),
        directory,
        yes_selected: false,
        pending: false,
        error: None,
    });
    clear_preview(state);
    clear_nav_hold(state);
    true
}

pub(super) fn close_song_delete_prompt(state: &mut State) {
    state.song_delete_prompt = None;
    state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
    if state.policy.media.show_previews && !state.preview_music_muted {
        let song = selected_song_arc(state);
        sync_preview_song(state, song.as_ref(), state.policy.media.preview_loop, true);
    }
}

/// The song currently highlighted on the music wheel, if the cursor is on a
/// song (not a pack header). Used to resolve its per-song SMX pad background.
pub fn highlighted_song(state: &State) -> Option<Arc<SongData>> {
    focused_song(state).cloned()
}

pub(super) fn difficulty_rows<'a>(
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

pub(super) fn song_entry_index(entries: &[MusicWheelEntry], target_song: &Arc<SongData>) -> Option<usize> {
    entries
        .iter()
        .position(|e| matches!(e, MusicWheelEntry::Song(song) if Arc::ptr_eq(song, target_song)))
}

pub(super) fn first_song_entry_index(entries: &[MusicWheelEntry]) -> Option<usize> {
    entries
        .iter()
        .position(|entry| matches!(entry, MusicWheelEntry::Song(_)))
}

pub(super) fn group_name_for_song(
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

pub(super) fn series_name_for_song(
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

pub(super) fn series_name_for_pack<'a>(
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

pub(super) fn selected_group_header_for_folder_stats(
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
pub(super) fn folder_stats_preferred_difficulty(preferred_idx: usize) -> &'static str {
    STANDARD_DIFFICULTY_NAMES[preferred_idx.min(NUM_STANDARD_DIFFICULTIES.saturating_sub(1))]
}

pub(super) fn build_folder_stats_summary(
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
pub(super) fn alpha_group_label(bucket: u8) -> String {
    match bucket {
        0 => tr("SelectMusic", "AlphaGroupOther").to_string(),
        1 => tr("SelectMusic", "AlphaGroupDigits").to_string(),
        b => alpha_group_char(b).unwrap_or('?').to_string(),
    }
}

pub(super) fn song_sort_group_label(group: &SongSortGroup) -> String {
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
pub(super) fn first_header_name(entries: &[MusicWheelEntry]) -> Option<Arc<str>> {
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

pub(super) const fn write_header_song_count(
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

pub(super) fn songs_from_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<Arc<SongData>> {
    grouped_entries
        .iter()
        .filter_map(|e| match e {
            MusicWheelEntry::Song(song) => Some(song.clone()),
            MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        })
        .collect()
}

pub(super) struct SeriesPackEntries {
    pub(super) sort_key: String,
    pub(super) series: Option<String>,
    pub(super) entries: Vec<MusicWheelEntry>,
}

pub(super) enum SeriesTopLevel {
    Pack(SeriesPackEntries),
    Series {
        name: String,
        packs: Vec<SeriesPackEntries>,
    },
}

pub(super) fn series_pack_entries(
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

pub(super) fn push_series_pack(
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

pub(super) fn build_series_grouped_entries_from(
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
pub(super) fn build_series_grouped_entries(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
) -> Vec<MusicWheelEntry> {
    build_series_grouped_entries_from(group_entries, packs, SelectMusicSeriesSource::PackIni)
}

pub(super) fn song_group_color_indices(packs: &[SongPack]) -> Vec<usize> {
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

pub(super) fn single_header_song_entries(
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

pub(super) fn grouped_song_entries(groups: Vec<GroupedSongs>) -> Vec<MusicWheelEntry> {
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

pub(super) fn build_title_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(title_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(super) fn build_artist_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(artist_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(super) fn build_genre_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(genre_grouped_songs(
        songs_from_entries(grouped_entries),
        tr("SelectMusic", "UnknownGenre").as_ref(),
    ))
}

pub(super) const RANDOM_BPM_CYCLE_SPEED: f32 = 0.2;

pub(super) fn random_bpm_cycle(elapsed: f32) -> u32 {
    (elapsed / RANDOM_BPM_CYCLE_SPEED) as u32
}

pub(super) fn random_bpm_cycle_text(elapsed: f32) -> Arc<str> {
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
pub(super) fn format_bpm_with_rate(range: Option<(f64, f64)>, music_rate: f32) -> Arc<str> {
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

pub(super) fn format_bpm_with_rate_hashed(lo: f64, hi: f64, rate: f32) -> Arc<str> {
    cached_text(
        &BPM_TEXT_CACHE,
        (lo.to_bits(), hi.to_bits(), rate.to_bits()),
        TEXT_CACHE_LIMIT,
        || format_display_bpm_range(Some((lo, hi)), rate),
    )
}

#[inline(always)]
pub(super) fn stats_unknown_text(entry_opt: Option<&MusicWheelEntry>) -> Arc<str> {
    if matches!(entry_opt, Some(MusicWheelEntry::Song(_))) {
        cached_str_ref("?")
    } else {
        cached_str_ref("")
    }
}

#[inline(always)]
pub(super) fn chart_panel_stats(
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

pub(super) fn build_bpm_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(bpm_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(super) fn build_length_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(length_grouped_songs(songs_from_entries(grouped_entries)))
}

pub(super) fn build_meter_grouped_entries(
    grouped_entries: &[MusicWheelEntry],
    chart_type: &str,
) -> Vec<MusicWheelEntry> {
    grouped_song_entries(meter_grouped_songs(
        songs_from_entries(grouped_entries),
        chart_type,
    ))
}

pub(super) fn build_popularity_grouped_entries(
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

pub(super) fn build_recent_grouped_entries(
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

pub(super) fn build_top_grades_grouped_entries(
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

pub(super) fn build_popularity_grouped_entries_for_profile(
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

pub(super) fn build_recent_grouped_entries_for_profile(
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

pub(super) fn build_top_grades_grouped_entries_for_side(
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

pub(super) fn build_favorites_view_entries(
    grouped_entries: &[MusicWheelEntry],
    series_entries: &[MusicWheelEntry],
    session: SelectMusicSessionView,
    favorites: &profile_data::FavoriteSnapshot,
) -> Vec<MusicWheelEntry> {
    let p1_joined = session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = session.side_joined(profile_data::PlayerSide::P2);

    let pack_is_favorited = |pack_key: &str| -> bool {
        (p1_joined && favorites.pack_names[0].contains(pack_key))
            || (p2_joined && favorites.pack_names[1].contains(pack_key))
            || series_name_for_pack(series_entries, pack_key).is_some_and(|series| {
                (p1_joined && favorites.series_names[0].contains(series.as_ref()))
                    || (p2_joined && favorites.series_names[1].contains(series.as_ref()))
            })
    };

    let song_is_favorited = |song: &SongData| -> bool {
        song.charts.iter().any(|chart| {
            (p1_joined && favorites.chart_hashes[0].contains(&chart.short_hash))
                || (p2_joined && favorites.chart_hashes[1].contains(&chart.short_hash))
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

pub(super) fn build_favorites_view_entries_for_side(
    grouped_entries: &[MusicWheelEntry],
    series_entries: &[MusicWheelEntry],
    side: profile_data::PlayerSide,
    favorites: &profile_data::FavoriteSnapshot,
) -> Vec<MusicWheelEntry> {
    let side_index = profile_data::player_side_index(side);
    let pack_is_favorited = |pack_key: &str| {
        favorites.pack_names[side_index].contains(pack_key)
            || series_name_for_pack(series_entries, pack_key)
                .is_some_and(|series| favorites.series_names[side_index].contains(series.as_ref()))
    };
    let song_is_favorited = |song: &SongData| {
        song.charts
            .iter()
            .any(|chart| favorites.chart_hashes[side_index].contains(&chart.short_hash))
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
pub(super) fn build_favorites_view_entries_with(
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

pub(super) fn build_favorites_view_entries_with_label(
    grouped_entries: &[MusicWheelEntry],
    favorites_label: &str,
    mut pack_is_favorited: impl FnMut(&str) -> bool,
    mut song_is_favorited: impl FnMut(&SongData) -> bool,
) -> Vec<MusicWheelEntry> {
    let mut current_header_index = None;
    let mut current_pack_is_favorited = false;
    let mut pack_ranges = Vec::<Range<usize>>::new();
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

pub(super) fn favorite_header_name(entries: &[MusicWheelEntry], index: usize) -> &str {
    match entries.get(index) {
        Some(MusicWheelEntry::PackHeader { name, .. }) => name,
        Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_)) | None => "",
    }
}

#[inline(always)]
pub(super) fn playlist_cache_entry<'a>(state: &'a State, id: &str) -> Option<&'a PlaylistCacheEntry> {
    state
        .playlist_library
        .iter()
        .find(|playlist| playlist.menu_entry.id == id)
}

pub(super) fn refresh_recent_cache(state: &mut State) {
    let songs = songs_from_entries(&state.group_entries);
    let ranking = score_data::SongRankingIndex::new(&songs);
    let mut workspace = score_data::SongRankingWorkspace::default();
    state.recent_entries =
        build_recent_grouped_entries(&ranking, &mut workspace, &state.history).into();
}

pub(super) fn refresh_popularity_cache(state: &mut State) {
    let songs = songs_from_entries(&state.group_entries);
    let ranking = score_data::SongRankingIndex::new(&songs);
    let mut workspace = score_data::SongRankingWorkspace::default();
    state.popularity_entries =
        build_popularity_grouped_entries(&ranking, &mut workspace, &state.history).into();
}

pub(super) fn apply_wheel_sort(state: &mut State, sort_mode: WheelSortMode) {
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


#[inline(always)]
pub(super) fn allow_gs_fetch_for_selection(state: &State) -> bool {
    (state.chance_lock_velocity.is_some()
        || (state.nav_key_held_direction.is_none()
            && state.wheel_offset_from_selection.abs() < 0.0001))
        && state.time_since_selection_change >= PREVIEW_DELAY_SECONDS
}

#[inline(always)]
pub(super) const fn delayed_selection_updates_blocked(state: &State) -> bool {
    state.song_delete_prompt.is_some()
        || state.select_music_menu.is_visible()
        || !matches!(
            state.song_search,
            select_music_menu::SongSearchState::Hidden
        )
        || !matches!(
            state.leaderboard,
            select_music_menu::LeaderboardOverlayState::Hidden
        )
        || !matches!(
            state.downloads_overlay,
            select_music_menu::DownloadsOverlayState::Hidden
        )
        || !matches!(
            state.srpg_shop_overlay,
            select_music_menu::SrpgShopOverlayState::Hidden
        )
        || !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden)
        || !matches!(
            state.pack_sync_overlay,
            crate::screens::pack_sync::OverlayState::Hidden
        )
        || !matches!(state.sync_overlay, SyncOverlayState::Hidden)
        || !matches!(
            state.replay_overlay,
            select_music_menu::ReplayOverlayState::Hidden
        )
        || state.profile_switch_overlay.is_some()
        || state.test_input_overlay_visible
        || state.pad_config_overlay_visible
}

#[inline(always)]
pub(super) fn maybe_refresh_select_music_leaderboard(
    last_refreshed_hash: &mut Option<String>,
    side: profile_data::PlayerSide,
    chart_hash: Option<&str>,
    online_active: bool,
) -> Option<ThemeEffect> {
    let Some(chart_hash) = chart_hash else {
        return None;
    };
    if last_refreshed_hash.as_deref() == Some(chart_hash) || !online_active {
        return None;
    }
    *last_refreshed_hash = Some(chart_hash.to_string());
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Online(
            crate::SimplyLoveOnlineRequest::RefreshPlayerLeaderboard {
                chart_hash: chart_hash.to_string(),
                side,
                max_entries: SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES,
            },
        ),
    ))
}


#[inline(always)]
pub(super) fn selected_chart_cache_matches(state: &State, play_style: profile_data::PlayStyle) -> bool {
    let Some(song) = focused_song(state) else {
        return false;
    };
    state
        .cached_song
        .as_ref()
        .is_some_and(|cached_song| Arc::ptr_eq(cached_song, song))
        && state.cached_chart_type == play_style.chart_type()
}

pub(super) fn immediate_selected_charts(
    state: &State,
    play_style: profile_data::PlayStyle,
) -> [Option<&ChartData>; 2] {
    let Some(song) = focused_song(state) else {
        return [None, None];
    };
    if !selected_chart_cache_matches(state, play_style) {
        return [None, None];
    }
    let p1 = state
        .cached_chart_ix_p1
        .and_then(|chart_ix| song.charts.get(chart_ix));
    let p2 = play_style
        .is_versus()
        .then(|| {
            state
                .cached_chart_ix_p2
                .and_then(|chart_ix| song.charts.get(chart_ix))
        })
        .flatten();
    [p1, p2]
}

/// Compact exact identity for the inputs used to build the fixed wheel
/// request. Score/profile generations remain shell-owned and are checked
/// alongside this token.
pub type MusicWheelRuntimeToken =
    deadsync_theme::select_music::MusicWheelRuntimeToken<profile_data::PlayStyle>;

pub fn music_wheel_runtime_token(state: &State) -> MusicWheelRuntimeToken {
    let play_style = state.session.play_style;
    MusicWheelRuntimeToken {
        content_generation: state.wheel_content_generation,
        selected_index: state.selected_index,
        preferred_difficulty: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
        cached_chart_ix: [state.cached_chart_ix_p1, state.cached_chart_ix_p2],
        chart_cache_matches: selected_chart_cache_matches(state, play_style),
        play_style,
        fetch_allowed: allow_gs_fetch_for_selection(state),
        wheel_policy_bits: state.policy.wheel.token_bits(),
        show_golf_pars: state.policy.presentation.show_golf_pars,
    }
}

pub fn scorebox_runtime_request(state: &State) -> SelectMusicScoreboxRequest<'_> {
    let charts = immediate_selected_charts(state, state.session.play_style);
    SelectMusicScoreboxRequest {
        chart_hashes: charts.map(|chart| chart.map(|chart| chart.short_hash.as_str())),
        leaderboards_allowed: allow_gs_fetch_for_selection(state),
        max_entries: SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES,
    }
}

pub fn leaderboard_runtime_request(state: &State) -> Option<SelectMusicLeaderboardRequest<'_>> {
    select_music_menu::leaderboard_runtime_request(&state.leaderboard)
}

pub fn music_wheel_runtime_request(state: &State) -> MusicWheelRuntimeRequest<'_> {
    let policy = state.policy.wheel;
    let play_style = state.session.play_style;
    let charts = immediate_selected_charts(state, play_style);
    let slots = music_wheel::runtime_slot_requests(
        &state.entries,
        state.selected_index,
        charts,
        [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
        play_style,
        Some(&state.wheel_song_meta),
        music_wheel::WheelSlotOptions {
            sort_meter: meter_sort_section_meter(
                state.sort_mode,
                state.expanded_pack_name.as_deref(),
            ),
            show_golf_pars: state.policy.presentation.show_golf_pars,
        },
    );
    let (selected_chart_hashes, selected_is_srpg, selected_is_itl) =
        match slots[MUSIC_WHEEL_SLOT_COUNT / 2] {
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes,
                is_srpg_event,
                is_itl_event,
                ..
            } => (chart_hashes, is_srpg_event, is_itl_event),
            _ => ([None, None], false, false),
        };
    let (fetch_itl_rank, fetch_itl_score, fetch_srpg_score) = music_wheel::itl_fetch_flags(
        allow_gs_fetch_for_selection(state),
        policy.itl_rank_mode,
        policy.score_mode,
        selected_is_srpg,
        selected_is_itl,
    );
    let sides = std::array::from_fn(|side_idx| MusicWheelSideRuntimeRequest {
        chart_hash: selected_chart_hashes[side_idx],
        fetch_itl_rank,
        fetch_itl_score,
        fetch_srpg_score,
    });
    let rank_source = match policy.itl_rank_mode {
        deadsync_config::theme::SelectMusicItlRankMode::None => MusicWheelRankSource::None,
        deadsync_config::theme::SelectMusicItlRankMode::Chart => MusicWheelRankSource::Chart,
        deadsync_config::theme::SelectMusicItlRankMode::Overall => MusicWheelRankSource::Overall,
    };
    MusicWheelRuntimeRequest {
        read_scores: policy.show_grades || policy.show_lamps,
        rank_source,
        score_mode: policy.score_mode,
        score_type: policy.score_type,
        show_failed_scores: policy.show_failed_scores,
        sides,
        slots,
    }
}

