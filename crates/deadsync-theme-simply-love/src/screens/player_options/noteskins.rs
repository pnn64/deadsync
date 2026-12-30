use super::*;
use deadsync_profile as profile_data;

#[cfg(test)]
pub(super) fn preview_textures(skin: &Noteskin, part: usize) -> Vec<(Arc<str>, bool)> {
    deadsync_assets::noteskin_preview::preview_part_textures(skin, part)
}

pub(super) fn build_noteskin_override_choices(noteskin_names: &[String]) -> Vec<String> {
    let mut choices = Vec::with_capacity(noteskin_names.len() + 1);
    choices.push(tr("PlayerOptions", "MatchNoteSkinLabel").to_string());
    if noteskin_names.is_empty() {
        choices.push(profile_data::NoteSkin::DEFAULT_NAME.to_string());
    } else {
        choices.extend(noteskin_names.iter().cloned());
    }
    choices
}

pub(super) fn build_tap_explosion_noteskin_choices(noteskin_names: &[String]) -> Vec<String> {
    let mut choices = Vec::with_capacity(noteskin_names.len() + 2);
    choices.push(tr("PlayerOptions", "MatchNoteSkinLabel").to_string());
    choices.push(tr("PlayerOptions", "NoTapExplosionLabel").to_string());
    if noteskin_names.is_empty() {
        choices.push(profile_data::NoteSkin::DEFAULT_NAME.to_string());
    } else {
        choices.extend(noteskin_names.iter().cloned());
    }
    choices
}

pub(super) fn ready_preview<'a>(
    state: &'a State,
    name: &str,
    part: usize,
) -> Option<&'a Arc<Noteskin>> {
    if state
        .noteskin
        .ready_parts
        .get(name)
        .is_some_and(|parts| parts & (1 << part) == 0)
    {
        return None;
    }
    state.noteskin.cache.get(name)
}

pub(super) fn request_preview(state: &State, name: &str, part: usize) {
    request_preview_priority(state, name, part, NoteskinPreviewPriority::Visible);
}

pub(super) fn request_preview_priority(
    state: &State,
    name: &str,
    part: usize,
    priority: NoteskinPreviewPriority,
) {
    let mut requests = state.noteskin.requests.borrow_mut();
    if let Some(request) = requests
        .iter_mut()
        .find(|request| request.name.as_ref() == name)
    {
        request.parts |= 1 << part;
        request.priority = request.priority.min(priority);
    } else {
        requests.push(NoteskinPreviewRequest {
            name: Arc::from(name),
            parts: 1 << part,
            priority,
        });
    }
}
