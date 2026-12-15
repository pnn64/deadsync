use super::*;
use deadlib_present::actors::Background;
use deadlib_present::space::{Metrics, with_current_metrics};

#[test]
fn direct_captured_and_proxy_players_apply_skew_before_y_rotation() {
    with_current_metrics(Metrics::centered(800.0, 480.0), || {
        let player = SongLuaCaptureTransform {
            z_shift: 0,
            tint: [1.0; 4],
            blend: None,
            playfield_center_x: 300.0,
            target_x: 400.0,
            target_y: 200.0,
            target_z: 7.0,
            rotation_x: 0.0,
            rotation_y: 90.0,
            rotation_z: 0.0,
            skew_x: -0.5,
            skew_y: 0.25,
            zoom_x: 2.0,
            zoom_y: 0.5,
            zoom_z: 1.5,
            wrappers: Matrix4::IDENTITY,
            field_camera_parts: None,
        };
        let PlayerActorAssembly::DirectTransform {
            field_camera_suffix,
            ..
        } = player_actor_assembly_for_transform(false, true, player)
        else {
            panic!("a rotated player needs a direct transform");
        };
        let direct = song_lua_direct_field_camera(Some(Matrix4::IDENTITY), player).unwrap();

        let mut field = vec![
            Actor::CameraPush {
                view_proj: Matrix4::IDENTITY,
            },
            Actor::Frame {
                align: [0.0; 2],
                offset: [300.0, 240.0],
                size: [SizeSpec::Px(8.0); 2],
                children: Vec::new(),
                background: Some(Background::Color([1.0; 4])),
                z: 0,
            },
            Actor::CameraPop,
        ];
        let [source] = capture_player_source(
            &mut field,
            &mut Vec::new(),
            0,
            player,
            &mut SharedActorFrameScratch::with_capacity(3),
        )
        .unwrap();
        let [
            Actor::CameraPush { view_proj },
            Actor::Frame { .. },
            Actor::CameraPop,
        ] = song_lua_captured_segment_actors(&source)
        else {
            panic!("expected a balanced field camera in the player capture");
        };

        let overlay = SongLuaOverlayState {
            x: player.target_x,
            y: player.target_y,
            z: player.target_z,
            rot_y_deg: player.rotation_y,
            skew_x: player.skew_x,
            skew_y: player.skew_y,
            zoom_x: player.zoom_x,
            zoom_y: player.zoom_y,
            zoom_z: player.zoom_z,
            ..Default::default()
        };
        let proxy = song_lua_proxy_transform(overlay, [-300.0, -240.0], 800.0, 480.0, 800.0, 480.0);

        // The pivot moves from screen (300, 240) to (400, 200) at depth 7.
        // In Y-up world space the offset (4, 8, 2) scales to (8, 4, 3),
        // skews to (9, 2, 3), then turns a quarter circle to (-3, 2, 9).
        for (path, matrix) in [
            ("assembly", field_camera_suffix),
            ("direct", direct),
            ("capture", *view_proj),
            ("proxy", proxy),
        ] {
            for (point, expected) in [
                ([-100.0, 0.0, 0.0], [0.0, 40.0, 7.0]),
                ([-96.0, 8.0, 2.0], [-3.0, 42.0, 16.0]),
                ([-100.0, 8.0, 0.0], [0.0, 44.0, 9.0]),
            ] {
                let actual = matrix * Vector4::new(point[0], point[1], point[2], 1.0);
                let expected = Vector4::new(expected[0], expected[1], expected[2], 1.0);
                assert!(
                    (actual - expected).abs().max_element() < 0.0001,
                    "{path} at {point:?}: {actual:?} != {expected:?}"
                );
            }
        }
    });
}
