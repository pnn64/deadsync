//! Reduced parser fixture with generated artwork and isolated installed assets.
#[path = "support/skin_fixture.rs"]
mod skin_fixture;
use deadsync_assets::gameplay_noteskin::gameplay_noteskin_assets;
use deadsync_assets::{init_paths, noteskin, song_lua};
use deadsync_config::dirs::AppDirs;
use deadsync_gameplay::{GameplayInputPlayStyle, GameplayInputPlayerSide, GameplaySession};
use deadsync_noteskin::NoteskinSlot;
use deadsync_profile::{NoteSkin, Profile, ScrollOption};
use deadsync_song_lua::SongLuaCompileContext;
use std::path::{Path, PathBuf};

fn copy_tree(source: &Path, target: &Path) {
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let destination = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &destination);
        } else {
            std::fs::copy(entry.path(), destination).unwrap();
        }
    }
}

fn assert_receptor_parity(skin: &noteskin::Noteskin) {
    for (col, slot) in skin.receptor_off.iter().enumerate() {
        assert_eq!(slot.beat_receptor_start, Some(-8.0));
        assert_eq!(slot.frame_index(0.0, -9.0), 2);
        for (beat, frame) in [(0.0, 0), (0.1, 1), (0.5, 1), (0.9, 0), (1.0, 0)] {
            assert_eq!(slot.frame_index(123.0, beat), frame);
        }
        // Native Press occurs independently of the empty W1..W5 commands.
        let press = skin.receptor_step_behavior_for_col(col, Some("Press"));
        assert!(press.interrupts);
        assert!((press.delay - 1.0 / 60.0).abs() < 1e-6);
        assert!((press.duration - 5.0 / 60.0).abs() < 1e-6);
        for (age, zoom) in [
            (0.0, 0.9),
            (1.0 / 60.0, 0.9),
            (3.0 / 60.0, 0.95),
            (5.0 / 60.0, 1.0),
        ] {
            assert!((press.sample_zoom(press.duration - age) - zoom).abs() < 1e-6);
        }
        assert_eq!(
            skin.receptor_step_behavior_for_col(col, Some("W1"))
                .duration,
            0.0
        );
    }
    for (is_roll, part) in [
        (false, noteskin::NoteAnimPart::HoldHead),
        (true, noteskin::NoteAnimPart::RollHead),
    ] {
        assert_eq!(skin.note_display_metrics.part_animation(part).length, 0.0);
        let color_beat = match skin
            .note_display_metrics
            .part_texture_translate(part)
            .note_color_type
        {
            noteskin::NoteColorType::Denominator => 0.5,
            noteskin::NoteColorType::Progress => 0.25,
            other => panic!("unexpected fixture color metric: {other:?}"),
        };
        let visuals = skin.hold_visuals_for_col(1, is_roll);
        for slot in [visuals.head_inactive.as_ref(), visuals.head_active.as_ref()] {
            let slot = slot.expect("separate hold/roll head");
            let first = skin.part_uv_translation(part, 0.0, false);
            let second = skin.part_uv_translation(part, color_beat, false);
            let first_uv = slot.uv_for_note_at(0, 0.0, first);
            let second_uv = slot.uv_for_note_at(0, 0.0, second);
            // A zero animation duration must not suppress the authored note
            // colors: the matrix translation still chooses the sheet cell.
            assert!((second_uv[0] - first_uv[0] - 0.0625).abs() < 1e-6);
            for (seconds, beat) in [(0.21, 0.25), (1.69, 2.765), (123.4, 345.5)] {
                let phase = skin.part_uv_phase(part, seconds, beat, color_beat);
                assert_eq!(phase, 0.0);
                let frame = slot.frame_index_from_phase(phase);
                assert_eq!(frame, 0);
                assert_eq!(slot.uv_for_note_at(frame, seconds, second), second_uv);
            }
        }
    }
}

#[test]
fn rosewood_loads_skin_and_compiles_chart() {
    let temporary = tempfile::tempdir().unwrap();
    let song = temporary.path().join("song");
    skin_fixture::install("rosewood", &song);
    // Copied development assets may include the author's original skin name.
    // Give this song-local fixture its own identity so it cannot resolve there.
    let local_skin = format!("deadsync-rosewood-fixture-{}", std::process::id());
    std::fs::rename(song.join("SCH-CLASSIC-RAINBOW"), song.join(&local_skin)).unwrap();
    let entry = song.join("lua/default.lua");
    let source = std::fs::read_to_string(&entry).unwrap();
    std::fs::write(&entry, source.replace("SCH-CLASSIC-RAINBOW", &local_skin)).unwrap();
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dirs = AppDirs {
        data_dir: temporary.path().join("data"),
        exe_dir: workspace.clone(),
        cache_dir: temporary.path().join("cache"),
        portable: false,
    };
    let installed_root = dirs.data_dir.join("assets/noteskins");
    let installed_skin = format!("{local_skin}-installed");
    copy_tree(
        &song.join(&local_skin),
        &installed_root.join("dance").join(&installed_skin),
    );
    let solo_part = installed_root.join("dance/solo-part");
    std::fs::create_dir_all(&solo_part).unwrap();
    std::fs::write(
        solo_part.join("metrics.ini"),
        format!("[Global]\nFallbackNoteSkin={installed_skin}\n"),
    )
    .unwrap();
    std::fs::write(
        solo_part.join("NoteSkin.lua"),
        r#"
        local skin = ...
        local load = skin.Load
        skin.Load = function()
            assert(Var "Player" == "PlayerNumber_P2")
            return load()
        end
        return skin
        "#,
    )
    .unwrap();
    // SCH-CLASSIC-NOTE (issue #895) uses denominator colors, while this
    // related SCH-CLASSIC-RAINBOW fixture uses four progressive colors.
    let installed_metrics = installed_root
        .join("dance")
        .join(&installed_skin)
        .join("metrics.ini");
    let metrics = std::fs::read_to_string(&installed_metrics).unwrap();
    std::fs::write(
        &installed_metrics,
        metrics
            .replace("HoldHeadNoteColorCount=4", "HoldHeadNoteColorCount=8")
            .replace(
                "HoldHeadNoteColorType=Progress",
                "HoldHeadNoteColorType=Denominator",
            ),
    )
    .unwrap();
    for fallback in ["common/common", "dance/default"] {
        copy_tree(
            &workspace.join("assets/noteskins").join(fallback),
            &installed_root.join(fallback),
        );
    }
    init_paths(dirs.asset_paths(Some(&workspace))).unwrap();
    let style = noteskin::Style {
        num_cols: 4,
        num_players: 1,
    };
    let installed =
        noteskin::load_itg_skin_cached(&style, &installed_skin).expect("installed noteskin loads");
    assert!(
        installed.receptor_off[0]
            .texture_key()
            .starts_with("noteskins/dance/")
    );
    assert_receptor_parity(&installed);
    // Keep the neutral preview alive while two players share its source.
    // Repeat with the sides swapped to catch stale per-player selections.
    let session = GameplaySession {
        play_style: GameplayInputPlayStyle::Versus,
        joined_sides: [true, true],
        ..Default::default()
    };
    for reversed in [1, 0] {
        let mut profiles = [Profile::default(), Profile::default()];
        for profile in &mut profiles {
            profile.noteskin = NoteSkin::new(&installed_skin);
        }
        profiles[reversed].set_scroll_option(ScrollOption::Reverse.union(ScrollOption::Split));
        let assets = gameplay_noteskin_assets(
            &session,
            &profiles.each_ref().map(|profile| profile.scroll_speed),
            &profiles,
            &song,
            &[None, None],
            0.0,
        );
        for (player, skin) in assets.noteskin.iter().enumerate() {
            let body = skin.as_ref().unwrap().hold_columns[1]
                .body_active
                .as_ref()
                .unwrap();
            let direction = if player == reversed { "Up" } else { "Down" };
            assert!(
                body.texture_key()
                    .contains(&format!("{direction} Hold Body Active")),
                "P{} expected {direction}, got {}",
                player + 1,
                body.texture_key()
            );
        }
    }
    // Solo P2 uses runtime slot zero. Its independently selected hold part
    // inherits the loader from the installed skin.
    let session = GameplaySession {
        player_side: GameplayInputPlayerSide::P2,
        joined_sides: [false, true],
        ..Default::default()
    };
    let mut profiles = [Profile::default(), Profile::default()];
    profiles[0].noteskin = NoteSkin::new("default");
    profiles[0].hold_active_noteskin = Some(NoteSkin::new("solo-part"));
    profiles[0].set_scroll_option(ScrollOption::Reverse);
    let solo = gameplay_noteskin_assets(
        &session,
        &profiles.each_ref().map(|profile| profile.scroll_speed),
        &profiles,
        &song,
        &[None, None],
        0.0,
    );
    let body = solo.noteskin[0].as_ref().unwrap().hold_columns[1]
        .body_active
        .as_ref()
        .unwrap();
    assert!(
        body.texture_key().contains("Up Hold Body Active"),
        "{}",
        body.texture_key()
    );
    let skin = noteskin::load_song_skin(
        &noteskin::Style {
            num_cols: 4,
            num_players: 1,
        },
        &song,
        &local_skin,
        "",
    )
    .expect("chart-local noteskin loads");
    assert_eq!(skin.notes.len(), 4 * noteskin::NUM_QUANTIZATIONS);
    assert!(skin.notes.iter().all(|slot| slot.model.is_some()));
    assert!(skin.notes.iter().any(|slot| slot.uv_velocity[1] == -1.0));
    assert!(skin.mine_fill_slots.iter().all(Option::is_none));
    for col in 0..4 {
        for is_roll in [false, true] {
            let emitter = skin
                .hold_visuals_for_col(col, is_roll)
                .emitter
                .as_ref()
                .expect("holding/roll command compiles its named-child emitter");
            assert_eq!(emitter.count, 3);
            assert!((emitter.interval_s - 4.0 / 60.0).abs() < 1e-6);
            assert!(emitter.flash.slot.texture_key().contains("Flash Dim"));
            assert_eq!(emitter.flash.slot.def.rotation_deg, [90, 0, 180, -90][col]);
            let flash = &emitter.flash.animation;
            assert!(flash.blend_add);
            assert!((flash.duration() - 9.0 / 60.0).abs() < 1e-6);
            let start = flash.state_at(0.0);
            assert_eq!(start.zoom, 1.0);
            for (actual, expected) in
                start
                    .diffuse
                    .into_iter()
                    .zip([1.0, 240.0 / 255.0, 100.0 / 255.0, 0.9])
            {
                assert!((actual - expected).abs() < 1e-5, "{start:?}");
            }
            let halfway = flash.state_at(0.075);
            assert!((halfway.zoom - 1.125).abs() < 1e-6);
            assert!((halfway.diffuse[0] - 0.5).abs() < 1e-6);
            assert_eq!(flash.state_at(0.151).diffuse, [0.0, 0.0, 0.0, 1.0]);
        }
    }
    assert_receptor_parity(&skin);
    for (column, (frame, rotation)) in [(0, 90.0), (5, 0.0), (8, 180.0), (13, 90.0)]
        .into_iter()
        .enumerate()
    {
        let spark = skin.mine_layers[column]
            .get(1)
            .expect("animated mine spark");
        let arrow = skin.mines[column].as_ref().expect("mine arrow");
        assert!(arrow.texture_key().contains("_down tap mine"));
        assert!(arrow.actor_frame_child);
        assert!(spark.actor_frame_child);
        assert_eq!(arrow.logical_size(), [64.0, 64.0]);
        assert_eq!(spark.logical_size(), [80.0, 64.0]);
        assert_eq!(spark.frame_index(0.0, 0.0), frame);
        for step in 0..32 {
            let time = step as f32 * 0.05 + 0.001;
            let actual = spark.frame_index(time, 200.0);
            assert_eq!(actual, (frame + step) % 16);
            let uv = spark.uv_for_frame_at(actual, time);
            assert!(uv.iter().all(|value| (0.0..=1.0).contains(value)), "{uv:?}");
        }
        assert_eq!(spark.model_draw.rot[2], rotation);
        assert_eq!(spark.model_draw.zoom[..2], [1.2, 1.2]);
    }
    let reverse = noteskin::load_song_skin(
        &noteskin::Style {
            num_cols: 4,
            num_players: 1,
        },
        &song,
        &local_skin,
        "Reverse",
    )
    .unwrap();
    for (column, direction) in [(1, "Up"), (2, "Down")] {
        let body = reverse.hold_columns[column].body_active.as_ref().unwrap();
        assert!(
            body.texture_key()
                .contains(&format!("{direction} Hold Body Active"))
        );
    }
    assert!(skin.mines.iter().all(Option::is_some));
    let mut context = SongLuaCompileContext::new(&song, "VANITY ANGEL");
    context.song_music_rate = 1.0;
    context.song_timing_bpms = vec![(0.0, 140.0)];
    context.music_length_seconds = 2.0;
    let compiled = song_lua::compile_song_lua(&song.join("lua/default.lua"), &context)
        .expect("reduced intro fixture compiles");
    assert_eq!(
        compiled.startup.noteskins,
        [Some(local_skin.clone()), Some(local_skin.clone())]
    );
    assert_eq!(compiled.startup.min_seconds_to_music, Some(6.01));
    assert!(compiled.startup.hide_in);
    assert_eq!(compiled.info.unsupported_perframes, 0);
    assert_eq!(compiled.info.unsupported_function_actions, 0);
    assert!(compiled.info.skipped_message_command_captures.is_empty());
    for (message, seconds) in [
        ("SchIntroLine", -5.76),
        ("SchIntroCard", -5.58),
        ("SchIntroReady", -1.50),
        ("SchIntroGo", 0.0),
    ] {
        let event = compiled
            .messages
            .iter()
            .find(|event| event.message == message)
            .unwrap();
        assert!((event.beat - (seconds + 0.001) * 140.0 / 60.0).abs() < 0.0001);
    }
    assert!(!compiled.overlays.is_empty());
    assert_eq!(compiled.sound_paths.len(), 6);
    assert!(compiled.sound_paths.iter().all(|path| path.is_file()));
    assert!(!noteskin::song_lua_noteskin_exists(&local_skin));
}
