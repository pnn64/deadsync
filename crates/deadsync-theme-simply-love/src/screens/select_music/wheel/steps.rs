use super::super::*;

#[inline(always)]
pub(in crate::screens::select_music) fn cached_score_exists(score: score_data::CachedScore) -> bool {
    score.grade != score_data::Grade::Failed || score.score_percent > 0.0
}

pub(in crate::screens::select_music) fn history_score(
    history: &SelectMusicHistorySideView,
    chart_hash: &str,
) -> Option<score_data::CachedScore> {
    history
        .cached_scores
        .binary_search_by(|(hash, _)| hash.as_str().cmp(chart_hash))
        .ok()
        .map(|index| history.cached_scores[index].1)
}

pub(in crate::screens::select_music) fn song_has_cached_score(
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

pub(in crate::screens::select_music) fn joined_local_profile_ids(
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

pub(in crate::screens::select_music) fn sync_new_pack_names(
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

pub(in crate::screens::select_music) fn maybe_clear_selected_pack_on_score(state: &mut State, mode: NewPackMode) {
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

pub(in crate::screens::select_music) fn ensure_chart_cache_for_song(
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
pub(in crate::screens::select_music) fn displayed_chart_matches(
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

pub(in crate::screens::select_music) fn apply_initial_steps_for_song(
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

pub(in crate::screens::select_music) fn meter_sort_section_meter(sort_mode: WheelSortMode, section: Option<&str>) -> Option<u32> {
    if sort_mode != WheelSortMode::Meter {
        return None;
    }
    section?.parse().ok()
}

pub(in crate::screens::select_music) fn select_wheel_steps(state: &mut State, song: &SongData) {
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

pub(in crate::screens::select_music) fn rebuild_displayed_entries(state: &mut State) {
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

pub(in crate::screens::select_music) fn clear_wheel_item_bg(state: &mut State) {
    state.last_requested_wheel_item_bg_paths.clear();
    state.wheel_item_bg_texture_keys.clear();
    state.wheel_item_bg_revision += 1;
    state.wheel_item_bg_layout = None;
}

/// Boundaries between contiguous song runs in the current immutable sort.
/// Reopening a section can skip hidden runs entirely. A replacement sort
/// rebuilds the boundaries and reuses their storage.
#[derive(Default)]
pub(in crate::screens::select_music) struct WheelSectionIndex {
    pub(in crate::screens::select_music) source: Arc<[MusicWheelEntry]>,
    pub(in crate::screens::select_music) boundaries: Vec<usize>,
    pub(in crate::screens::select_music) has_pack_headers: bool,
}

impl WheelSectionIndex {
    pub(in crate::screens::select_music) fn sync(&mut self, source: &Arc<[MusicWheelEntry]>) {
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
pub(in crate::screens::select_music) fn build_displayed_entries(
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

pub(in crate::screens::select_music) fn fill_displayed_entries(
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
pub(in crate::screens::select_music) fn selected_song_arc(state: &State) -> Option<Arc<SongData>> {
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

pub(in crate::screens::select_music) fn choose_random_song(state: &State, action: WheelRandomAction) -> Option<Arc<SongData>> {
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

pub(in crate::screens::select_music) fn prepare_portal_song(state: &mut State) {
    if state.portal_song.is_some() {
        return;
    }
    if let Some(song) = choose_random_song(state, WheelRandomAction::Portal) {
        select_wheel_steps(state, &song);
        state.portal_song = Some(song);
    }
}

pub(in crate::screens::select_music) fn song_choice(state: &State, song: Arc<SongData>) -> SongSelection {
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

pub(in crate::screens::select_music) fn reload_selected_song(state: &State) -> Option<ThemeEffect> {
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
pub(in crate::screens::select_music) fn song_delete_shortcut_allowed(state: &State) -> bool {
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

pub(in crate::screens::select_music) fn begin_song_delete_prompt(state: &mut State) -> bool {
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

pub(in crate::screens::select_music) fn close_song_delete_prompt(state: &mut State) {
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

