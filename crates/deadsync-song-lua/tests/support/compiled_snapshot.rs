//! Fields shared by the compiler, observation and diagnostic captures.
#[path = "draw_snapshot.rs"]
mod draw_snapshot;

use deadsync_song_lua::CompiledSongLua;
use std::fmt::Debug;

pub fn compare(
    output: &CompiledSongLua<impl Debug>,
    mut check: impl FnMut(&'static str, &dyn Debug),
) {
    assert!(output.live_scene.is_none());
    macro_rules! fields {
        ($($field:ident),+ $(,)?) => {
            $(check(stringify!($field), &output.$field);)+
        };
    }
    fields!(
        live_indices,
        loaded_steps,
        loaded_style,
        startup_reloads,
        startup,
        entry_path,
        screen_width,
        screen_height,
        beat_mods,
        time_mods,
        eases,
    );

    // These captures predate the screen's Ready event. Static layers can skip
    // replay. When present it must fire once on the second 60 Hz update, and
    // the authored messages must still match in their original order.
    let (ready, authored): (Vec<_>, Vec<_>) = output
        .messages
        .iter()
        .partition(|event| event.message == "GameplayLeadInChanged");
    if let Some(first) = ready.first() {
        assert_eq!(ready.len(), 1, "{ready:?}");
        assert_eq!(first.beat, 2.0 / 60.0);
        assert!(!first.persists);
    }
    check("messages", &authored);

    fields!(sound_paths, overlays);
    check(
        "draw_frames",
        &output
            .draw_frames
            .iter()
            .map(draw_snapshot::frame)
            .collect::<Vec<_>>(),
    );
    fields!(
        screen_overlay_index,
        overlay_eases,
        overlay_update_unit,
        overlay_updates,
        stateful_message_captures,
        player_actors,
        song_foreground,
        screen_layers,
        hidden_players,
        note_hides,
        column_offsets,
        column_splines,
        column_spline_origin,
        info,
    );
}
