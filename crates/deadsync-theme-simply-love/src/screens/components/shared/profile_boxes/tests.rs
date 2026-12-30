use super::*;
use crate::views::ProfilePickerEntryView;

fn picker_fixture() -> ProfilePickerView {
    ProfilePickerView {
        game: GameFlag::Dance,
        guest: ProfilePickerEntryView {
            id: String::new(),
            display_name: String::new(),
            speed_mod: "M325".to_owned(),
            avatar_key: None,
            total_songs_played: 0,
            scroll_option: profile_data::ScrollOption::Reverse,
            mini_indicator: profile_data::MiniIndicator::None,
            noteskin: profile_data::NoteSkin::new("metal"),
            judgment: profile_data::JudgmentGraphic::new("Love"),
        },
        profiles: vec![ProfilePickerEntryView {
            id: "alice".to_owned(),
            display_name: "Alice".to_owned(),
            speed_mod: "C650".to_owned(),
            avatar_key: Some("alice.png".to_owned()),
            total_songs_played: 12,
            scroll_option: profile_data::ScrollOption::Reverse,
            mini_indicator: profile_data::MiniIndicator::Pacemaker,
            noteskin: profile_data::NoteSkin::new("cel"),
            judgment: profile_data::JudgmentGraphic::new("Love"),
        }],
        default_profiles: [
            profile_data::ActiveProfile::Local {
                id: "alice".to_owned(),
            },
            profile_data::ActiveProfile::Guest,
        ],
        three_key_navigation: true,
    }
}

#[test]
fn picker_uses_shell_prepared_choices_and_default_selection() {
    let state = init(picker_fixture());

    assert_eq!(state.choices.len(), 2);
    assert_eq!(state.p1_selected_index, 1);
    assert_eq!(state.p2_selected_index, 0);
    assert!(state.three_key_navigation);
    assert!(state.choices[0].recent_mods.contains("M325"));
    assert_eq!(state.choices[0].noteskin.as_str(), "metal");
    assert_eq!(state.choices[1].display_name.as_ref(), "Alice");
    assert_eq!(state.choices[1].avatar_key.as_deref(), Some("alice.png"));
    assert!(state.choices[1].recent_mods.contains("C650"));
    assert!(state.choices[1].recent_mods.contains("cel"));
}

#[test]
fn profile_frame_keeps_selected_avatar_and_prepared_text() {
    let state = init(picker_fixture());
    let actors = get_box_actors_with_z(
        &state,
        &AssetManager::<()>::new(),
        1.0,
        0,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    let selected = &state.choices[1];
    let mut texts = actors.iter().filter_map(|actor| match actor {
        Actor::Text { content, .. } => Some(content.as_str()),
        _ => None,
    });
    assert!(
        texts
            .clone()
            .any(|text| text == selected.display_name.as_ref())
    );
    assert!(
        texts
            .clone()
            .any(|text| text == selected.total_songs.as_ref())
    );
    assert!(texts.any(|text| text == selected.recent_mods.as_ref()));
    assert!(actors.iter().any(|actor| matches!(
        actor,
        Actor::Sprite { source, .. }
            if source.texture_key() == selected.avatar_key.as_deref()
    )));
}

#[test]
fn pump_picker_uses_pump_noteskin_preview_style() {
    let mut view = ProfilePickerView::default();
    view.game = GameFlag::Pump;

    let state = init(view);

    assert!(state.noteskin_cache.style.is_pump());
    assert_eq!(preview_col(state.noteskin_cache.style), 3);
    assert_eq!(
        deadsync_noteskin::itg::button_for_col(
            state.noteskin_cache.style.num_cols,
            preview_col(state.noteskin_cache.style),
        ),
        "UpRight"
    );
}
