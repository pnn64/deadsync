//! Requestline rows inside ArrowCloud Options: the on/off switch, which
//! player's ArrowCloud profile to use, a read-only status line, the
//! new-request sound and when it plays during songs, and the new-request
//! popup's icon, when it shows during songs, and its corner.
use super::*;
use crate::screens::components::shared::requestline_style;
use deadsync_config::requestline::{
    RequestlineSide, RequestlineSound, RequestlineTiming, RequestlineToastCorner, RequestlineVisual,
};
use deadsync_online::requestline::Status;

pub(super) const fn requestline_side_choice_index(side: RequestlineSide) -> usize {
    match side {
        RequestlineSide::P1 => 0,
        RequestlineSide::P2 => 1,
    }
}

pub(super) const fn requestline_side_from_index(index: usize) -> RequestlineSide {
    match index {
        1 => RequestlineSide::P2,
        _ => RequestlineSide::P1,
    }
}

pub(super) const fn requestline_sound_choice_index(sound: RequestlineSound) -> usize {
    match sound {
        RequestlineSound::Off => 0,
        RequestlineSound::Coin => 1,
        RequestlineSound::Chime => 2,
        RequestlineSound::DingDong => 3,
        RequestlineSound::Pop => 4,
        RequestlineSound::Selector => 5,
    }
}

pub(super) const fn requestline_sound_from_index(index: usize) -> RequestlineSound {
    match index {
        1 => RequestlineSound::Coin,
        2 => RequestlineSound::Chime,
        3 => RequestlineSound::DingDong,
        4 => RequestlineSound::Pop,
        5 => RequestlineSound::Selector,
        _ => RequestlineSound::Off,
    }
}

pub(super) const fn requestline_timing_choice_index(timing: RequestlineTiming) -> usize {
    match timing {
        RequestlineTiming::Hold => 0,
        RequestlineTiming::Now => 1,
    }
}

pub(super) const fn requestline_timing_from_index(index: usize) -> RequestlineTiming {
    match index {
        1 => RequestlineTiming::Now,
        _ => RequestlineTiming::Hold,
    }
}

pub(super) const fn requestline_popup_icon_choice_index(visual: RequestlineVisual) -> usize {
    match visual {
        RequestlineVisual::Off => 0,
        RequestlineVisual::Notes => 1,
        RequestlineVisual::Ticket => 2,
        RequestlineVisual::Disc => 3,
        RequestlineVisual::Bell => 4,
        RequestlineVisual::Radio => 5,
    }
}

pub(super) const fn requestline_popup_icon_from_index(index: usize) -> RequestlineVisual {
    match index {
        1 => RequestlineVisual::Notes,
        2 => RequestlineVisual::Ticket,
        3 => RequestlineVisual::Disc,
        4 => RequestlineVisual::Bell,
        5 => RequestlineVisual::Radio,
        _ => RequestlineVisual::Off,
    }
}

pub(super) const fn requestline_popup_corner_choice_index(corner: RequestlineToastCorner) -> usize {
    match corner {
        RequestlineToastCorner::Auto => 0,
        RequestlineToastCorner::TopLeft => 1,
        RequestlineToastCorner::TopRight => 2,
        RequestlineToastCorner::BottomLeft => 3,
        RequestlineToastCorner::BottomRight => 4,
    }
}

pub(super) const fn requestline_popup_corner_from_index(index: usize) -> RequestlineToastCorner {
    match index {
        1 => RequestlineToastCorner::TopLeft,
        2 => RequestlineToastCorner::TopRight,
        3 => RequestlineToastCorner::BottomLeft,
        4 => RequestlineToastCorner::BottomRight,
        _ => RequestlineToastCorner::Auto,
    }
}

/// The sound a fresh press on the New Request Sound row previews in place of
/// the usual change sound. Held repeats scroll quietly past the choices.
pub(super) fn requestline_sound_preview(
    state: &State,
    kind: SubmenuKind,
    row: SubRowId,
    index: usize,
) -> Option<&'static str> {
    if kind != SubmenuKind::ArrowCloud
        || row != SubRowId::RequestlineSound
        || state.nav_lr_held_direction.is_some()
    {
        return None;
    }
    requestline_style::sound_path(requestline_sound_from_index(index))
}

/// Shell hands Options the latest Requestline status each frame it is open.
pub fn sync_requestline_status(state: &mut State, status: Status) {
    if state.requestline_status != status {
        state.requestline_status = status;
        clear_render_cache(state);
    }
}

/// The read-only text on the Requestline Status row.
pub(super) fn requestline_status_text(state: &State) -> Arc<str> {
    if !arrowcloud_enabled(state) {
        return tr("OptionsRequestline", "StatusArrowCloudOff");
    }
    if !state.requestline.enabled {
        return tr("Common", "Off");
    }
    requestline_style::status_label(&state.requestline_status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_index(id: SubRowId) -> usize {
        ARROWCLOUD_OPTIONS_ROWS
            .iter()
            .position(|row| row.id == id)
            .unwrap()
    }

    fn set_arrowcloud_choice(state: &mut State, row: SubRowId, index: usize) {
        set_choice_by_id(
            &mut state.sub[SubmenuKind::ArrowCloud].choice_indices,
            ARROWCLOUD_OPTIONS_ROWS,
            row,
            index,
        );
    }

    fn set_arrowcloud(state: &mut State, enabled: bool) {
        set_arrowcloud_choice(
            state,
            SubRowId::EnableArrowCloud,
            yes_no_choice_index(enabled),
        );
    }

    fn set_requestline(state: &mut State, enabled: bool) {
        set_arrowcloud_choice(
            state,
            SubRowId::RequestlineEnabled,
            yes_no_choice_index(enabled),
        );
    }

    fn visible(state: &State) -> Vec<SubRowId> {
        submenu_visible_row_indices(state, SubmenuKind::ArrowCloud, ARROWCLOUD_OPTIONS_ROWS)
            .into_iter()
            .map(|i| ARROWCLOUD_OPTIONS_ROWS[i].id)
            .collect()
    }

    fn select(state: &mut State, row: SubRowId) {
        clear_submenu_visible_rows_cache(state);
        state.sub_selected = visible(state).iter().position(|id| *id == row).unwrap();
    }

    #[test]
    fn requestline_choice_indices_match_the_rows() {
        let choices = |id| ARROWCLOUD_OPTIONS_ROWS[row_index(id)].choices.len();
        assert_eq!(
            choices(SubRowId::RequestlineSide),
            RequestlineSide::ALL.len()
        );
        assert_eq!(
            choices(SubRowId::RequestlineSound),
            RequestlineSound::ALL.len()
        );
        assert_eq!(
            choices(SubRowId::RequestlineSoundTiming),
            RequestlineTiming::ALL.len()
        );
        assert_eq!(
            choices(SubRowId::RequestlinePopupIcon),
            RequestlineVisual::ALL.len()
        );
        assert_eq!(
            choices(SubRowId::RequestlinePopupTiming),
            RequestlineTiming::ALL.len()
        );
        assert_eq!(
            choices(SubRowId::RequestlinePopupCorner),
            RequestlineToastCorner::ALL.len()
        );
        for side in RequestlineSide::ALL {
            assert_eq!(
                requestline_side_from_index(requestline_side_choice_index(side)),
                side
            );
        }
        for sound in RequestlineSound::ALL {
            assert_eq!(
                requestline_sound_from_index(requestline_sound_choice_index(sound)),
                sound
            );
        }
        for timing in RequestlineTiming::ALL {
            let index = requestline_timing_choice_index(timing);
            assert_eq!(requestline_timing_from_index(index), timing);
        }
        for visual in RequestlineVisual::ALL {
            let index = requestline_popup_icon_choice_index(visual);
            assert_eq!(requestline_popup_icon_from_index(index), visual);
        }
        for corner in RequestlineToastCorner::ALL {
            let index = requestline_popup_corner_choice_index(corner);
            assert_eq!(requestline_popup_corner_from_index(index), corner);
        }
    }

    #[test]
    fn requestline_rows_emit_persistable_settings() {
        let mut state = super::super::tests::init();
        set_arrowcloud(&mut state, true);
        state.view = OptionsView::Submenu(SubmenuKind::ArrowCloud);
        select(&mut state, SubRowId::RequestlineEnabled);
        let effect =
            apply_submenu_choice_delta(&mut state, &AssetManager::<()>::new(), 1, NavWrap::Wrap);
        assert!(effect.is_some());
        assert!(state.requestline.enabled);
        select(&mut state, SubRowId::RequestlineSide);
        apply_submenu_choice_delta(&mut state, &AssetManager::<()>::new(), 1, NavWrap::Wrap);
        assert_eq!(state.requestline.side, RequestlineSide::P2);
    }

    #[test]
    fn requestline_off_hides_everything_but_its_switch() {
        let mut state = super::super::tests::init();
        set_arrowcloud(&mut state, true);
        // Every refinement on, so only the switch decides.
        set_arrowcloud_choice(
            &mut state,
            SubRowId::RequestlineSound,
            requestline_sound_choice_index(RequestlineSound::Coin),
        );
        set_arrowcloud_choice(
            &mut state,
            SubRowId::RequestlinePopupIcon,
            requestline_popup_icon_choice_index(RequestlineVisual::Notes),
        );
        let requestline_rows = [
            SubRowId::RequestlineSide,
            SubRowId::RequestlineStatus,
            SubRowId::RequestlineSound,
            SubRowId::RequestlineSoundTiming,
            SubRowId::RequestlinePopupIcon,
            SubRowId::RequestlinePopupTiming,
            SubRowId::RequestlinePopupCorner,
        ];
        set_requestline(&mut state, false);
        let shown = visible(&state);
        assert!(shown.contains(&SubRowId::RequestlineEnabled));
        assert!(shown.contains(&SubRowId::EnableArrowCloud));
        for row in requestline_rows {
            assert!(
                !shown.contains(&row),
                "{row:?} shown while Requestline is off"
            );
        }
        set_requestline(&mut state, true);
        let shown = visible(&state);
        for row in requestline_rows {
            assert!(
                shown.contains(&row),
                "{row:?} hidden while Requestline is on"
            );
        }
    }

    #[test]
    fn the_sound_row_previews_on_a_press_but_not_on_a_held_repeat() {
        let mut state = super::super::tests::init();
        set_arrowcloud(&mut state, true);
        set_requestline(&mut state, true);
        state.view = OptionsView::Submenu(SubmenuKind::ArrowCloud);
        // Off by default, so the rows that refine them stay out of the way.
        assert!(!visible(&state).contains(&SubRowId::RequestlineSoundTiming));
        assert!(!visible(&state).contains(&SubRowId::RequestlinePopupTiming));
        assert!(!visible(&state).contains(&SubRowId::RequestlinePopupCorner));

        select(&mut state, SubRowId::RequestlineSound);
        state.pending_sfx.clear();
        let effect =
            apply_submenu_choice_delta(&mut state, &AssetManager::<()>::new(), 1, NavWrap::Wrap);
        assert!(
            effect.is_some(),
            "persisted like the other Requestline rows"
        );
        assert_eq!(state.requestline.sound, RequestlineSound::Coin);
        assert_eq!(state.pending_sfx, ["assets/sounds/requestline/coin.ogg"]);
        assert!(visible(&state).contains(&SubRowId::RequestlineSoundTiming));

        select(&mut state, SubRowId::RequestlineSound);
        state.pending_sfx.clear();
        state.nav_lr_held_direction = Some(1);
        apply_submenu_choice_delta(&mut state, &AssetManager::<()>::new(), 1, NavWrap::Clamp);
        assert_eq!(state.requestline.sound, RequestlineSound::Chime);
        assert_eq!(state.pending_sfx, ["assets/sounds/change_value.ogg"]);
        state.nav_lr_held_direction = None;

        select(&mut state, SubRowId::RequestlinePopupIcon);
        apply_submenu_choice_delta(&mut state, &AssetManager::<()>::new(), 1, NavWrap::Wrap);
        assert_eq!(state.requestline.visual, RequestlineVisual::Notes);
        assert!(visible(&state).contains(&SubRowId::RequestlinePopupTiming));
        assert!(visible(&state).contains(&SubRowId::RequestlinePopupCorner));

        select(&mut state, SubRowId::RequestlinePopupTiming);
        let effect =
            apply_submenu_choice_delta(&mut state, &AssetManager::<()>::new(), 1, NavWrap::Wrap);
        assert!(effect.is_some(), "persisted");
        assert_eq!(state.requestline.popup_timing, RequestlineTiming::Now);
    }

    #[test]
    fn requestline_rows_are_disabled_while_arrowcloud_is_off() {
        let mut state = super::super::tests::init();
        set_arrowcloud(&mut state, false);
        assert!(is_submenu_row_disabled(
            &state,
            SubmenuKind::ArrowCloud,
            SubRowId::RequestlineEnabled
        ));
        assert_eq!(
            requestline_status_text(&state),
            tr("OptionsRequestline", "StatusArrowCloudOff")
        );
        set_arrowcloud(&mut state, true);
        assert!(!is_submenu_row_disabled(
            &state,
            SubmenuKind::ArrowCloud,
            SubRowId::RequestlineEnabled
        ));
    }

    #[test]
    fn requestline_status_row_follows_settings_and_server() {
        let mut state = super::super::tests::init();
        set_arrowcloud(&mut state, true);
        state.requestline.enabled = false;
        sync_requestline_status(&mut state, Status::NotSetUp);
        assert_eq!(requestline_status_text(&state), tr("Common", "Off"));
        state.requestline.enabled = true;
        assert_eq!(
            requestline_status_text(&state),
            tr("OptionsRequestline", "StatusNotSetUp")
        );
        sync_requestline_status(
            &mut state,
            Status::Linked {
                page: "bromid".into(),
                requests_open: true,
            },
        );
        assert_eq!(
            requestline_status_text(&state),
            tr_fmt(
                "OptionsRequestline",
                "StatusLinkedOpen",
                &[("page", "bromid")]
            )
        );
    }
}
