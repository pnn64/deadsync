use super::*;

pub(super) const fn move_selected(state: &mut State, dir: NavDirection, wrap: NavWrap) {
    let total = state.rows.len();
    if total == 0 {
        state.selected = 0;
        return;
    }
    let last = total - 1;
    state.prev_selected = state.selected;
    state.selected = match dir {
        NavDirection::Up => {
            if state.selected == 0 {
                match wrap {
                    NavWrap::Wrap => last,
                    NavWrap::Clamp => 0,
                }
            } else {
                state.selected - 1
            }
        }
        NavDirection::Down => {
            if state.selected >= last {
                match wrap {
                    NavWrap::Wrap => 0,
                    NavWrap::Clamp => last,
                }
            } else {
                state.selected + 1
            }
        }
    };
}

pub(super) fn on_nav_press(state: &mut State, dir: NavDirection) {
    let now = Instant::now();
    state.nav_key_held_direction = Some(dir);
    state.nav_key_held_since = Some(now);
    state.nav_key_last_scrolled_at = Some(now);
}

pub(super) fn on_nav_release(state: &mut State, dir: NavDirection) {
    if state.nav_key_held_direction == Some(dir) {
        state.nav_key_held_direction = None;
        state.nav_key_held_since = None;
        state.nav_key_last_scrolled_at = None;
    }
}

pub(super) const fn reset_nav_hold(state: &mut State) {
    state.nav_key_held_direction = None;
    state.nav_key_held_since = None;
    state.nav_key_last_scrolled_at = None;
}

pub(super) fn scroll_offset(selected: usize, total_rows: usize) -> usize {
    let anchor_row: usize = 4;
    let max_offset = total_rows.saturating_sub(VISIBLE_ROWS);
    if total_rows <= VISIBLE_ROWS {
        0
    } else {
        selected.saturating_sub(anchor_row).min(max_offset)
    }
}

pub(super) fn update_hold_scroll(state: &mut State) {
    if state.name_entry.is_some() || state.profile_menu.is_some() || state.delete_confirm.is_some()
    {
        return;
    }
    let Some(dir) = state.nav_key_held_direction else {
        return;
    };
    let Some(held_since) = state.nav_key_held_since else {
        return;
    };
    let Some(last_at) = state.nav_key_last_scrolled_at else {
        return;
    };

    let now = Instant::now();
    if now.duration_since(held_since) < NAV_INITIAL_HOLD_DELAY {
        return;
    }
    if now.duration_since(last_at) < NAV_REPEAT_SCROLL_INTERVAL {
        return;
    }

    move_selected(state, dir, NavWrap::Clamp);
    state.nav_key_last_scrolled_at = Some(now);
}

pub(super) fn update_name_entry_blink(state: &mut State, dt: f32) {
    let Some(entry) = state.name_entry.as_mut() else {
        return;
    };
    entry.blink_t = (entry.blink_t + dt) % 1.0;
}

pub fn update(state: &mut State, dt: f32, effects: &mut Vec<ThemeEffect>) {
    update_hold_scroll(state);
    update_name_entry_blink(state, dt);
    if state.selected != state.prev_selected {
        state.prev_selected = state.selected;
        state
            .pending_effects
            .push(crate::effects::sfx("assets/sounds/change.ogg"));
    }
    effects.append(&mut state.pending_effects);
}

pub(super) fn name_conflicts(state: &State, name: &str, skip_profile_id: Option<&str>) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    for row in &state.rows {
        let RowKind::Profile { id, display_name } = &row.kind else {
            continue;
        };
        if skip_profile_id.is_some_and(|skip| skip == id) {
            continue;
        }
        if display_name.trim() == trimmed {
            return true;
        }
    }
    false
}

pub(super) fn default_new_profile_name(state: &State) -> String {
    for i in 1..1000 {
        let candidate = format!("New{i:04}");
        if !name_conflicts(state, &candidate, None) {
            return candidate;
        }
    }
    "New0001".to_string()
}

pub(super) fn validate_profile_name(state: &State, mode: &NameEntryMode, name: &str) -> Result<(), Arc<str>> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(tr("Profiles", "NameCannotBeBlank"));
    }

    let skip_id = match mode {
        NameEntryMode::Create => None,
        NameEntryMode::Rename { id } => Some(id.as_str()),
    };
    if name_conflicts(state, trimmed, skip_id) {
        return Err(tr("Profiles", "NameConflict"));
    }
    Ok(())
}

pub(super) fn confirm_name_entry(state: &mut State) -> ThemeEffect {
    let Some(entry) = state.name_entry.as_ref() else {
        return ThemeEffect::None;
    };

    if let Err(error) = validate_profile_name(state, &entry.mode, &entry.value) {
        if let Some(entry) = state.name_entry.as_mut() {
            entry.error = Some(error);
        }
        return ThemeEffect::None;
    }

    let display_name = entry.value.trim().to_owned();
    let request = match &entry.mode {
        NameEntryMode::Create => {
            crate::SimplyLoveProfileRequest::CreateLocalProfile { display_name }
        }
        NameEntryMode::Rename { id } => crate::SimplyLoveProfileRequest::RenameLocalProfile {
            profile_id: id.clone(),
            display_name,
        },
    };
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(request))
}

pub(super) fn cancel_name_entry(state: &mut State) {
    state.name_entry = None;
    reset_nav_hold(state);
}

pub(super) fn begin_name_entry_create(state: &mut State) {
    reset_nav_hold(state);
    let value = default_new_profile_name(state);
    state.name_entry = Some(NameEntryState {
        mode: NameEntryMode::Create,
        presentation: NameEntryPresentation::new(&value),
        value,
        error: None,
        blink_t: 0.0,
    });
}

pub(super) fn begin_name_entry_rename(state: &mut State, id: &str, display_name: &str) {
    reset_nav_hold(state);
    let value = display_name.to_string();
    state.name_entry = Some(NameEntryState {
        mode: NameEntryMode::Rename { id: id.to_string() },
        presentation: NameEntryPresentation::new(&value),
        value,
        error: None,
        blink_t: 0.0,
    });
}

pub(super) fn begin_profile_menu(state: &mut State, id: &str, display_name: &str) {
    reset_nav_hold(state);
    state.profile_menu = Some(ProfileMenuState {
        id: id.to_string(),
        display_name: display_name.to_string(),
        selected_action: 0,
    });
}

pub(super) fn cancel_profile_menu(state: &mut State) {
    state.profile_menu = None;
    reset_nav_hold(state);
}

pub(super) const fn move_profile_menu_selected(state: &mut State, dir: NavDirection) {
    let Some(menu) = state.profile_menu.as_mut() else {
        return;
    };
    let len = PROFILE_MENU_ACTIONS.len();
    if len == 0 {
        menu.selected_action = 0;
        return;
    }
    menu.selected_action = match dir {
        NavDirection::Up => {
            if menu.selected_action == 0 {
                len - 1
            } else {
                menu.selected_action - 1
            }
        }
        NavDirection::Down => (menu.selected_action + 1) % len,
    };
}

pub(super) fn confirm_profile_menu(state: &mut State) -> ThemeEffect {
    let Some(menu) = state.profile_menu.clone() else {
        return ThemeEffect::None;
    };
    let Some(action) = PROFILE_MENU_ACTIONS.get(menu.selected_action).copied() else {
        return ThemeEffect::None;
    };

    match action {
        ProfileMenuAction::SetP1 => ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::SetDefaultLocalProfile {
                side: PlayerSide::P1,
                profile_id: menu.id,
            },
        )),
        ProfileMenuAction::SetP2 => ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::SetDefaultLocalProfile {
                side: PlayerSide::P2,
                profile_id: menu.id,
            },
        )),
        ProfileMenuAction::LinkArrowCloud => {
            cancel_profile_menu(state);
            crate::effects::sfx_then(
                "assets/sounds/start.ogg",
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
                    crate::SimplyLoveOnlineRequest::LinkArrowCloud {
                        profile_id: menu.id.clone(),
                        display_name: menu.display_name.clone(),
                    },
                )),
            )
        }
        ProfileMenuAction::LinkGrooveStats => {
            cancel_profile_menu(state);
            crate::effects::sfx_then(
                "assets/sounds/start.ogg",
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
                    crate::SimplyLoveOnlineRequest::LinkGrooveStats {
                        profile_id: menu.id.clone(),
                        display_name: menu.display_name.clone(),
                    },
                )),
            )
        }
        ProfileMenuAction::Rename => {
            state.profile_menu = None;
            begin_name_entry_rename(state, &menu.id, &menu.display_name);
            crate::effects::sfx("assets/sounds/start.ogg")
        }
        ProfileMenuAction::Delete => {
            state.profile_menu = None;
            begin_delete_confirm(state, &menu.id, &menu.display_name);
            crate::effects::sfx("assets/sounds/start.ogg")
        }
        ProfileMenuAction::GoBack => {
            cancel_profile_menu(state);
            crate::effects::sfx("assets/sounds/start.ogg")
        }
    }
}

pub(super) fn begin_delete_confirm(state: &mut State, id: &str, display_name: &str) {
    reset_nav_hold(state);
    state.profile_menu = None;
    state.delete_confirm = Some(DeleteConfirmState {
        id: id.to_string(),
        display_name: display_name.to_string(),
        error: None,
    });
}

#[inline(always)]
pub(super) fn selected_after_delete(selected_before: usize, total_after: usize) -> usize {
    if total_after == 0 {
        return 0;
    }
    let mut selected = selected_before.min(total_after - 1);
    if selected + 1 == total_after && selected > 0 {
        selected -= 1;
    }
    selected
}

pub(super) fn confirm_delete(state: &State) -> ThemeEffect {
    let Some(confirm) = state.delete_confirm.as_ref() else {
        return ThemeEffect::None;
    };
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
        crate::SimplyLoveProfileRequest::DeleteLocalProfile {
            profile_id: confirm.id.clone(),
        },
    ))
}

pub fn apply_local_profile_event(state: &mut State, event: crate::SimplyLoveLocalProfileEvent) {
    match event {
        crate::SimplyLoveLocalProfileEvent::Created { result, view } => match result {
            Ok(profile_id) => {
                state.name_entry = None;
                sync_runtime_view(state, view);
                select_profile_row(state, &profile_id);
                finish_local_profile_change(state);
            }
            Err(()) => set_name_entry_error(state, "CreateFailed"),
        },
        crate::SimplyLoveLocalProfileEvent::Renamed {
            profile_id,
            result,
            view,
        } => match result {
            Ok(()) => {
                state.name_entry = None;
                sync_runtime_view(state, view);
                select_profile_row(state, &profile_id);
                finish_local_profile_change(state);
            }
            Err(()) => set_name_entry_error(state, "RenameFailed"),
        },
        crate::SimplyLoveLocalProfileEvent::DefaultSet { view } => {
            sync_runtime_view(state, view);
            cancel_profile_menu(state);
            finish_local_profile_change(state);
        }
        crate::SimplyLoveLocalProfileEvent::Deleted { result, view } => match result {
            Ok(()) => {
                let selected_before = state.selected;
                state.delete_confirm = None;
                sync_runtime_view(state, view);
                let selected = selected_after_delete(selected_before, state.rows.len());
                state.selected = selected;
                state.prev_selected = selected;
                finish_local_profile_change(state);
            }
            Err(()) => {
                if let Some(confirm) = state.delete_confirm.as_mut() {
                    confirm.error = Some(tr("Profiles", "DeleteFailed"));
                }
            }
        },
    }
}

pub(super) fn set_name_entry_error(state: &mut State, key: &str) {
    if let Some(entry) = state.name_entry.as_mut() {
        entry.error = Some(tr("Profiles", key));
    }
}

pub(super) fn finish_local_profile_change(state: &mut State) {
    reset_nav_hold(state);
    state
        .pending_effects
        .push(crate::effects::sfx("assets/sounds/start.ogg"));
}

pub(super) fn cancel_delete_confirm(state: &mut State) {
    state.delete_confirm = None;
    reset_nav_hold(state);
}

/* ----------------------------- ITGmania import ---------------------------- */

pub(super) fn begin_import_picker(state: &mut State) -> ThemeEffect {
    reset_nav_hold(state);
    // Always open the picker — even with nothing auto-detected — so the
    // "Browse for game directory…" row is available (no dead end).
    state.import_picker = Some(ImportPickerState::new(Vec::new()));
    crate::effects::sfx_then(
        "assets/sounds/start.ogg",
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::DiscoverItgProfiles,
        )),
    )
}

pub(super) fn cancel_import_picker(state: &mut State) {
    state.import_picker = None;
    reset_nav_hold(state);
}

pub(super) const fn move_import_picker_selected(state: &mut State, dir: NavDirection) {
    let Some(picker) = state.import_picker.as_mut() else {
        return;
    };
    // Selectable rows = candidates + the trailing "Browse…" row.
    let len = picker.candidates.len() + 1;
    picker.selected = match dir {
        NavDirection::Up => {
            if picker.selected == 0 {
                len - 1
            } else {
                picker.selected - 1
            }
        }
        NavDirection::Down => (picker.selected + 1) % len,
    };
}

pub(super) fn confirm_import_picker(state: &mut State) -> ThemeEffect {
    // The "Browse…" row opens a native folder picker; keep the picker open.
    if state
        .import_picker
        .as_ref()
        .is_some_and(ImportPickerState::browse_selected)
    {
        reset_nav_hold(state);
        state.import_browse_pending = true;
        return crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::BrowseItgProfiles {
                    title: tr("Profiles", "ImportBrowsePrompt").to_string(),
                },
            )),
        );
    }

    // Refuse already-imported profiles: keep the picker open and explain why.
    if let Some(picker) = state.import_picker.as_mut() {
        let sel = picker.selected;
        if let Some(name) = picker.imported_as_at(sel).map(str::to_owned) {
            picker.info = Some(tr_fmt("Profiles", "ImportAlreadyInfo", &[("name", &name)]));
            return crate::effects::sfx("assets/sounds/boom.ogg");
        }
    }

    let Some(picker) = state.import_picker.take() else {
        return ThemeEffect::None;
    };
    let Some(candidate) = picker.candidates.get(picker.selected) else {
        return ThemeEffect::None;
    };
    let dir = candidate.dir.clone();
    reset_nav_hold(state);

    state.import_job = Some(ImportJob {
        progress: None,
        save_anchor: None,
        cancel_requested: false,
    });
    crate::effects::sfx_then(
        "assets/sounds/start.ogg",
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::StartItgProfileImport { dir },
        )),
    )
}

/// Merges newly-found candidates into the picker, de-duplicating by canonical
/// path and re-sorting by display name. Returns how many *new* profiles were
/// added.
pub(super) fn merge_import_candidates(
    picker: &mut ImportPickerState,
    found: Vec<crate::SimplyLoveItgProfileCandidate>,
) -> usize {
    let mut seen: std::collections::HashSet<_> = picker
        .candidates
        .iter()
        .map(|candidate| candidate.dir.clone())
        .collect();
    let mut added = 0;
    for cand in found {
        if seen.insert(cand.dir.clone()) {
            picker.candidates.push(cand);
            added += 1;
        }
    }
    picker
        .candidates
        .sort_by(|a, b| unicode_case_insensitive_cmp(&a.display_name, &b.display_name));
    picker.sync_candidate_labels();
    added
}

pub fn apply_import_events(
    state: &mut State,
    events: impl IntoIterator<Item = crate::SimplyLoveProfileImportEvent>,
) {
    for event in events {
        match event {
            crate::SimplyLoveProfileImportEvent::Candidates {
                candidates,
                browsed_dir,
            } => apply_import_candidates(state, candidates, browsed_dir.as_deref()),
            crate::SimplyLoveProfileImportEvent::BrowseCanceled => {
                state.import_browse_pending = false;
            }
            crate::SimplyLoveProfileImportEvent::Progress { done, total, label } => {
                let Some(job) = state.import_job.as_mut() else {
                    continue;
                };
                if job.save_anchor.is_none() {
                    job.save_anchor = Some((Instant::now(), done.saturating_sub(1)));
                }
                job.progress = Some((done, total, Arc::from(label)));
            }
            crate::SimplyLoveProfileImportEvent::Finished(outcome) => {
                finish_import(state, outcome);
            }
        }
    }
}

pub(super) fn apply_import_candidates(
    state: &mut State,
    candidates: Vec<crate::SimplyLoveItgProfileCandidate>,
    browsed_dir: Option<&std::path::Path>,
) {
    if browsed_dir.is_some() {
        state.import_browse_pending = false;
    }
    let Some(picker) = state.import_picker.as_mut() else {
        return;
    };
    if candidates.is_empty() {
        picker.info = Some(match browsed_dir {
            Some(dir) => tr_fmt(
                "Profiles",
                "ImportBrowseNoneFoundBody",
                &[("dir", &dir.display().to_string())],
            ),
            None => tr("Profiles", "ImportNoneFoundBody"),
        });
        return;
    }
    let added = merge_import_candidates(picker, candidates);
    if browsed_dir.is_some() {
        picker.info = Some(tr_fmt(
            "Profiles",
            "ImportBrowseFoundBody",
            &[("count", &added.to_string())],
        ));
        picker.selected = 0;
        state
            .pending_effects
            .push(crate::effects::sfx("assets/sounds/change.ogg"));
    }
}

pub(super) fn finish_import(state: &mut State, outcome: Result<crate::SimplyLoveItgImportSummary, String>) {
    state.import_job = None;
    match outcome {
        Ok(summary) => {
            if let Some(existing) = &summary.already_imported_as {
                state.import_message = Some(import_already_message(existing));
                state
                    .pending_effects
                    .push(crate::effects::sfx("assets/sounds/boom.ogg"));
            } else if summary.canceled {
                state.import_message = Some(import_canceled_message());
                state
                    .pending_effects
                    .push(crate::effects::sfx("assets/sounds/change.ogg"));
            } else {
                select_profile_row(state, &summary.profile_id);
                state.import_message = Some(import_summary_message(&summary));
                state
                    .pending_effects
                    .push(crate::effects::sfx("assets/sounds/start.ogg"));
            }
        }
        Err(error) => {
            state.import_message = Some(ImportMessageState::new(
                tr("Profiles", "ImportFailedTitle"),
                vec![MessageLine::plain(error)],
            ));
        }
    }
}

pub(super) fn select_profile_row(state: &mut State, profile_id: &str) {
    if let Some(pos) = state
        .rows
        .iter()
        .position(|r| matches!(&r.kind, RowKind::Profile { id, .. } if id == profile_id))
    {
        state.selected = pos;
        state.prev_selected = pos;
    }
}

pub(super) fn import_summary_message(summary: &crate::SimplyLoveItgImportSummary) -> ImportMessageState {
    let mut lines = Vec::new();
    lines.push(MessageLine::plain(tr_fmt(
        "Profiles",
        "ImportSummaryName",
        &[("name", &summary.display_name)],
    )));

    // Scores: imported/total, amber when some were skipped.
    let scores_skipped =
        summary.charts_song_not_found + summary.charts_chart_not_found + summary.scores_unmapped;
    lines.push(if summary.scores_total == 0 {
        section_row(
            "ImportRowScores",
            tr("Profiles", "ImportStatNoneFound"),
            SectionStatus::Skipped,
        )
    } else {
        let status = ratio_status(&[
            ("done", &fmt_count(summary.scores_imported)),
            ("total", &fmt_count(summary.scores_total)),
        ]);
        let kind = if scores_skipped > 0 {
            SectionStatus::Partial
        } else {
            SectionStatus::Imported
        };
        section_row("ImportRowScores", status, kind)
    });

    // Favorites: matched/total, amber when some songs weren't found.
    lines.push(if summary.favorites_total == 0 {
        section_row(
            "ImportRowFavorites",
            tr("Profiles", "ImportStatNoneFound"),
            SectionStatus::Skipped,
        )
    } else {
        let status = ratio_status(&[
            ("done", &fmt_count(summary.favorites_imported)),
            ("total", &fmt_count(summary.favorites_total)),
        ]);
        let kind = if summary.favorites_imported < summary.favorites_total {
            SectionStatus::Partial
        } else {
            SectionStatus::Imported
        };
        section_row("ImportRowFavorites", status, kind)
    });

    // Player options (from Simply Love).
    lines.push(bool_row(
        "ImportRowPlayerOptions",
        summary.simply_love_options_imported,
        "ImportStatFromSimplyLove",
        "ImportStatDefaults",
    ));

    // GrooveStats / ArrowCloud credentials.
    lines.push(bool_row(
        "ImportRowGrooveStats",
        summary.groovestats_imported,
        "ImportStatLinked",
        "ImportStatNotSetUp",
    ));
    lines.push(bool_row(
        "ImportRowArrowCloud",
        summary.arrowcloud_imported,
        "ImportStatLinked",
        "ImportStatNotSetUp",
    ));

    // ITL event data.
    lines.push(if summary.itl_entries_imported > 0 {
        let status = tr_fmt(
            "Profiles",
            "ImportStatItlScores",
            &[("count", &fmt_count(summary.itl_entries_imported))],
        );
        section_row("ImportRowItl", status, SectionStatus::Imported)
    } else {
        section_row(
            "ImportRowItl",
            tr("Profiles", "ImportStatNoneFound"),
            SectionStatus::Skipped,
        )
    });

    // Avatar.
    lines.push(bool_row(
        "ImportRowAvatar",
        summary.avatar_imported,
        "ImportStatImported",
        "ImportStatNoneFound",
    ));

    if summary.online_keys_imported() {
        lines.push(MessageLine::note(tr(
            "Profiles",
            "ImportSummaryOnlineNudge",
        )));
    }
    lines.push(MessageLine::note(tr("Profiles", "ImportSummaryExNote")));
    ImportMessageState::new(tr("Profiles", "ImportSummaryTitle"), lines)
}

/// Builds a ledger row from a label key and an already-resolved status string.
pub(super) fn section_row(label_key: &str, status: impl Into<Arc<str>>, kind: SectionStatus) -> MessageLine {
    MessageLine::row(tr("Profiles", label_key), status, kind)
}

/// Builds a boolean ledger row: imported (green, `done_key` status) when `on`,
/// otherwise skipped (gray, `none_key` status).
pub(super) fn bool_row(label_key: &str, on: bool, done_key: &str, none_key: &str) -> MessageLine {
    if on {
        section_row(label_key, tr("Profiles", done_key), SectionStatus::Imported)
    } else {
        section_row(label_key, tr("Profiles", none_key), SectionStatus::Skipped)
    }
}

/// Formats the shared `{done} / {total}` status string.
pub(super) fn ratio_status(args: &[(&str, &str)]) -> Arc<str> {
    tr_fmt("Profiles", "ImportStatRatio", args)
}

/// Formats a count with thousands separators (e.g. `1,234`) for readability in
/// the summary, since imported histories can be large.
pub(super) fn fmt_count(n: usize) -> String {
    let digits = n.to_string();
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = bytes.len();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*b as char);
    }
    out
}

/// The modal shown after a canceled import (the partial profile was deleted).
pub(super) fn import_canceled_message() -> ImportMessageState {
    ImportMessageState::new(
        tr("Profiles", "ImportCanceledTitle"),
        vec![MessageLine::plain(tr("Profiles", "ImportCanceledBody"))],
    )
}

/// The modal shown when an import was refused because the `ITGmania` profile was
/// already imported (matched by derived GUID); `existing` is its `DeadSync` name.
pub(super) fn import_already_message(existing: &str) -> ImportMessageState {
    ImportMessageState::new(
        tr("Profiles", "ImportAlreadyTitle"),
        vec![MessageLine::plain(tr_fmt(
            "Profiles",
            "ImportAlreadyBody",
            &[("name", existing)],
        ))],
    )
}

pub(super) fn dismiss_import_message(state: &mut State) -> ThemeEffect {
    state.import_message = None;
    reset_nav_hold(state);
    crate::effects::sfx("assets/sounds/start.ogg")
}

/// Requests a clean cancel of the running import. The worker polls this flag,
/// stops writing scores, deletes the partially-created profile, and reports a
/// canceled summary. Idempotent — repeated presses are harmless.
pub(super) fn request_import_cancel(state: &mut State) -> ThemeEffect {
    let Some(job) = state.import_job.as_mut() else {
        return ThemeEffect::None;
    };
    if !job.cancel_requested {
        job.cancel_requested = true;
        deadlib_log::warn!("ITGmania import cancel requested by user.");
        return crate::effects::sfx_then(
            "assets/sounds/change.ogg",
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::CancelItgProfileImport,
            )),
        );
    }
    ThemeEffect::None
}

