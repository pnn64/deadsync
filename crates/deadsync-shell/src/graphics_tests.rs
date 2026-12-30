use super::*;
use deadsync_config::app_config::Config;

fn context() -> GraphicsChangeContext {
    GraphicsChangeContext {
        current_renderer: BackendType::Software,
        current_display_mode: DisplayMode::Windowed,
        current_resolution: (1280, 720),
        fallback_fullscreen_type: FullscreenType::Borderless,
        chosen_monitor: 1,
        monitor_count: 2,
    }
}

fn request() -> GraphicsChangeRequest {
    GraphicsChangeRequest {
        renderer: None,
        display_mode: None,
        resolution: None,
        monitor_requested: false,
        high_dpi_changed: false,
        present_config_changed: false,
    }
}

fn runtime_settings() -> GraphicsRuntimeSettings {
    GraphicsRuntimeSettings {
        refresh_rate_millihertz: None,
        renderer: None,
        display_mode: None,
        resolution: None,
        monitor_requested: false,
        vsync: None,
        present_mode_policy: None,
        max_fps: None,
        high_dpi: None,
        aspect_ratio: None,
    }
}

#[test]
fn refresh_only_change_reapplies_exclusive_mode() {
    let mut shell = ShellState::new(&Config::default(), 0);
    for mode in [
        DisplayMode::Windowed,
        DisplayMode::Fullscreen(FullscreenType::Borderless),
        DisplayMode::Fullscreen(FullscreenType::Exclusive),
    ] {
        shell.display_mode = mode;
        for rate in [30_000, 0] {
            let result = apply_graphics_runtime_settings(
                &mut shell,
                GraphicsRuntimeSettings {
                    refresh_rate_millihertz: Some(rate),
                    ..runtime_settings()
                },
            );
            assert_eq!(shell.refresh_rate_millihertz, rate);
            assert_eq!(
                result.request.resolution,
                (mode == DisplayMode::Fullscreen(FullscreenType::Exclusive))
                    .then_some((shell.display_width, shell.display_height))
            );
            assert_eq!(
                graphics_runtime_updates(&result),
                vec![GraphicsRuntimeUpdate::RefreshRate(rate)]
            );
            assert!(!result.request.present_config_changed);
        }
    }
}

#[test]
fn runtime_settings_update_shell_and_request_window_plan_inputs() {
    let mut shell = ShellState::new(&Config::default(), 0);
    let result = apply_graphics_runtime_settings(
        &mut shell,
        GraphicsRuntimeSettings {
            refresh_rate_millihertz: None,
            renderer: Some(BackendType::OpenGL),
            display_mode: Some(DisplayMode::Windowed),
            resolution: Some((1024, 768)),
            monitor_requested: true,
            vsync: Some(false),
            present_mode_policy: Some(PresentModePolicy::Immediate),
            max_fps: Some(144),
            high_dpi: Some(true),
            aspect_ratio: Some(4.0 / 3.0),
        },
    );

    assert_eq!(shell.display_width, 1024);
    assert_eq!(shell.display_height, 768);
    assert_eq!(shell.display_aspect_ratio, 4.0 / 3.0);
    assert!(!shell.vsync_enabled);
    assert_eq!(shell.present_mode_policy, PresentModePolicy::Immediate);
    assert_eq!(
        result.request,
        GraphicsChangeRequest {
            renderer: Some(BackendType::OpenGL),
            display_mode: Some(DisplayMode::Windowed),
            resolution: Some((1024, 768)),
            monitor_requested: true,
            high_dpi_changed: true,
            present_config_changed: true,
        }
    );
    assert_eq!(result.max_fps, Some(144));
}

#[test]
fn display_aspect_updates_logical_metrics_without_changing_resolution() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_width = 3840;
    shell.display_height = 780;
    let mut backend = None;

    apply_display_aspect_ratio(&mut shell, &mut backend, 4.0 / 3.0);

    assert_eq!(shell.display_width, 3840);
    assert_eq!(shell.display_height, 780);
    assert_eq!(shell.metrics.right - shell.metrics.left, 640.0);
    assert_eq!(shell.metrics.top - shell.metrics.bottom, 480.0);
}

#[test]
fn runtime_settings_result_reports_ordered_root_updates() {
    let mut shell = ShellState::new(&Config::default(), 0);
    let result = apply_graphics_runtime_settings(
        &mut shell,
        GraphicsRuntimeSettings {
            resolution: Some((1024, 768)),
            vsync: Some(true),
            present_mode_policy: Some(PresentModePolicy::Immediate),
            max_fps: Some(144),
            high_dpi: Some(false),
            aspect_ratio: Some(4.0 / 3.0),
            ..runtime_settings()
        },
    );

    assert_eq!(
        graphics_runtime_updates(&result),
        vec![
            GraphicsRuntimeUpdate::Vsync(true),
            GraphicsRuntimeUpdate::MaxFps(144),
            GraphicsRuntimeUpdate::PresentModePolicy(PresentModePolicy::Immediate),
            GraphicsRuntimeUpdate::HighDpi(false),
            GraphicsRuntimeUpdate::AspectRatio(4.0 / 3.0),
            GraphicsRuntimeUpdate::Resolution(1024, 768),
        ],
    );
}

#[test]
fn runtime_settings_only_refresh_present_config_for_present_changes() {
    let mut shell = ShellState::new(&Config::default(), 0);

    let resolution = apply_graphics_runtime_settings(
        &mut shell,
        GraphicsRuntimeSettings {
            resolution: Some((1600, 900)),
            ..runtime_settings()
        },
    );
    assert!(!resolution.request.present_config_changed);

    let vsync = apply_graphics_runtime_settings(
        &mut shell,
        GraphicsRuntimeSettings {
            vsync: Some(true),
            ..runtime_settings()
        },
    );
    assert!(vsync.request.present_config_changed);
}

#[test]
fn renderer_started_resets_frame_clock_and_metrics() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.frame_count = 12;
    shell.current_frame_vpf = 4;
    let now = shell.start_time + std::time::Duration::from_secs(2);
    let metrics = space::Metrics::centered(640.0, 480.0);

    apply_renderer_started(&mut shell, metrics, now);

    assert_eq!(shell.metrics.left, metrics.left);
    assert_eq!(shell.start_time, now);
    assert_eq!(shell.last_title_update, now);
    assert_eq!(shell.last_frame_time, now);
    assert_eq!(shell.frame_count, 0);
    assert_eq!(shell.current_frame_vpf, 0);
}

#[test]
fn renderer_startup_config_snapshots_shell_and_consumes_pending_position() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_width = 1600;
    shell.display_height = 900;
    shell.display_monitor = 2;
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Exclusive);
    shell.pending_window_position = Some(PhysicalPosition::new(10, 20));
    shell.vsync_enabled = false;
    shell.present_mode_policy = PresentModePolicy::Immediate;

    let config = renderer_startup_config(
        &mut shell,
        RendererStartupSettings {
            backend_type: BackendType::OpenGL,
            high_dpi: true,
            fallback_fullscreen_type: FullscreenType::Borderless,
            hide_cursor: true,
            gfx_debug_enabled: true,
            software_renderer_threads: 4,
        },
    );

    assert_eq!(shell.pending_window_position, None);
    assert_eq!(config.window.backend_type, BackendType::OpenGL);
    assert!(config.window.high_dpi);
    assert_eq!(config.window.width, 1600);
    assert_eq!(config.window.height, 900);
    assert_eq!(config.window.monitor, 2);
    assert_eq!(
        config.window.display_mode,
        DisplayMode::Fullscreen(FullscreenType::Exclusive)
    );
    assert_eq!(
        config.window.fallback_fullscreen_type,
        FullscreenType::Borderless
    );
    assert!(config.window.hide_cursor);
    assert_eq!(
        config.window.pending_position,
        Some(PhysicalPosition::new(10, 20))
    );
    assert_eq!(config.renderer.backend_type, BackendType::OpenGL);
    assert!(config.renderer.high_dpi);
    assert!(!config.renderer.vsync_enabled);
    assert_eq!(
        config.renderer.present_mode_policy,
        PresentModePolicy::Immediate
    );
    assert!(config.renderer.gfx_debug_enabled);
    assert_eq!(config.renderer.software_renderer_threads, 4);
}

#[test]
fn renderer_switch_state_tracks_size_position_and_clock() {
    let mut shell = ShellState::new(&Config::default(), 0);
    let now = shell.start_time + std::time::Duration::from_secs(1);
    let position = PhysicalPosition::new(12, 34);

    apply_renderer_switch_window_state(
        &mut shell,
        RendererSwitchWindowResult {
            width: 1024,
            height: 768,
            pending_position: Some(position),
        },
    );
    reset_renderer_switch_clock(&mut shell, now);

    assert_eq!(shell.display_width, 1024);
    assert_eq!(shell.display_height, 768);
    assert_eq!(shell.pending_window_position, Some(position));
    assert_eq!(shell.last_title_update, now);
    assert_eq!(shell.last_frame_time, now);
    assert_eq!(shell.frame_count, 0);
}

#[test]
fn renderer_switch_window_config_snapshots_shell_display_state() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_width = 1600;
    shell.display_height = 900;
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Borderless);

    let config =
        renderer_switch_window_config(&shell, BackendType::OpenGL, true, Some((1280, 720)));

    assert_eq!(config.backend_type, BackendType::OpenGL);
    assert!(config.high_dpi);
    assert_eq!(
        config.display_mode,
        DisplayMode::Fullscreen(FullscreenType::Borderless)
    );
    assert_eq!(config.current_width, 1600);
    assert_eq!(config.current_height, 900);
    assert_eq!(config.desired_size, Some((1280, 720)));
}

#[test]
fn renderer_switch_begin_disposes_backend_and_updates_shell_state() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.frame_count = 7;
    let now = shell.start_time + std::time::Duration::from_secs(1);

    begin_renderer_switch(
        &mut shell,
        None,
        &mut None,
        &mut RenderAssets::new(),
        &mut DynamicMedia::new(),
        RendererSwitchWindowConfig {
            backend_type: BackendType::Software,
            high_dpi: false,
            display_mode: DisplayMode::Windowed,
            current_width: 1280,
            current_height: 720,
            desired_size: Some((1024, 768)),
        },
        now,
    );

    assert_eq!(shell.display_width, 1024);
    assert_eq!(shell.display_height, 768);
    assert_eq!(shell.pending_window_position, None);
    assert_eq!(shell.last_title_update, now);
    assert_eq!(shell.last_frame_time, now);
    assert_eq!(shell.frame_count, 0);
}

#[test]
fn recreate_display_change_updates_monitor_and_optionally_mode() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Exclusive);

    let monitor_only = apply_recreate_display_change(
        &mut shell,
        RecreateDisplayChange {
            mode: DisplayMode::Windowed,
            persist_mode: false,
            fullscreen_type: FullscreenType::Exclusive,
            monitor: 2,
            monitor_count: 4,
        },
    );

    assert_eq!(
        shell.display_mode,
        DisplayMode::Fullscreen(FullscreenType::Exclusive)
    );
    assert_eq!(shell.display_monitor, 2);
    assert_eq!(monitor_only.mode, DisplayMode::Windowed);
    assert!(!monitor_only.persist_mode);

    let persisted = apply_recreate_display_change(
        &mut shell,
        RecreateDisplayChange {
            mode: DisplayMode::Windowed,
            persist_mode: true,
            fullscreen_type: FullscreenType::Exclusive,
            monitor: 1,
            monitor_count: 4,
        },
    );

    assert_eq!(shell.display_mode, DisplayMode::Windowed);
    assert_eq!(shell.display_monitor, 1);
    assert!(persisted.persist_mode);
    assert_eq!(persisted.monitor_count, 4);
}

#[test]
fn display_sync_plans_capture_persistence_scope() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Borderless);
    shell.display_monitor = 2;

    assert_eq!(
        startup_display_sync(&shell, FullscreenType::Exclusive, 3),
        GraphicsDisplaySync {
            mode: DisplayMode::Fullscreen(FullscreenType::Borderless),
            fullscreen_type: FullscreenType::Exclusive,
            monitor: 2,
            monitor_count: 3,
            persist_mode: false,
            persist_monitor: false,
        }
    );

    assert_eq!(
        recreate_display_sync(RecreateDisplayState {
            mode: DisplayMode::Windowed,
            persist_mode: true,
            fullscreen_type: FullscreenType::Borderless,
            monitor: 1,
            monitor_count: 2,
        }),
        GraphicsDisplaySync {
            mode: DisplayMode::Windowed,
            fullscreen_type: FullscreenType::Borderless,
            monitor: 1,
            monitor_count: 2,
            persist_mode: true,
            persist_monitor: true,
        }
    );

    assert_eq!(
        restore_display_sync(RendererSwitchRestoreState {
            display_mode: DisplayMode::Windowed,
            fullscreen_type: FullscreenType::Exclusive,
            monitor: 0,
            monitor_count: 1,
        }),
        GraphicsDisplaySync {
            mode: DisplayMode::Windowed,
            fullscreen_type: FullscreenType::Exclusive,
            monitor: 0,
            monitor_count: 1,
            persist_mode: false,
            persist_monitor: false,
        }
    );

    let runtime = runtime_display_mode_sync(
        DisplayMode::Windowed,
        3,
        &crate::window::DisplayModeResult {
            width: 1280,
            height: 720,
            monitor: 3,
            monitor_count: 4,
            pending_position: None,
            fullscreen_type: FullscreenType::Borderless,
            immediate_size: None,
        },
    );
    assert_eq!(
        runtime,
        GraphicsDisplaySync {
            mode: DisplayMode::Windowed,
            fullscreen_type: FullscreenType::Borderless,
            monitor: 3,
            monitor_count: 4,
            persist_mode: true,
            persist_monitor: true,
        }
    );
}

#[test]
fn present_config_refresh_skips_when_no_backend_or_request() {
    let shell = ShellState::new(&Config::default(), 0);

    assert!(!refresh_present_config(&mut None, &shell, true));
    assert!(!refresh_present_config(&mut None, &shell, false));
}

#[test]
fn renderer_switch_restore_clears_pending_position_and_reports_display_state() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_monitor = 4;
    shell.pending_window_position = Some(PhysicalPosition::new(50, 60));

    let state =
        apply_renderer_switch_restore_state(&mut shell, 1, 3, FullscreenType::Exclusive);

    assert_eq!(shell.display_monitor, 1);
    assert_eq!(shell.pending_window_position, None);
    assert_eq!(
        state,
        RendererSwitchRestoreState {
            display_mode: DisplayMode::Windowed,
            fullscreen_type: FullscreenType::Exclusive,
            monitor: 1,
            monitor_count: 3,
        }
    );
}

#[test]
fn renderer_switch_needed_allows_forced_same_backend_recreation() {
    assert!(!renderer_switch_needed(RendererSwitchRequest {
        current: BackendType::Software,
        target: BackendType::Software,
        force_recreate: false,
    }));
    assert!(renderer_switch_needed(RendererSwitchRequest {
        current: BackendType::Software,
        target: BackendType::Software,
        force_recreate: true,
    }));
    assert!(renderer_switch_needed(RendererSwitchRequest {
        current: BackendType::Software,
        target: BackendType::OpenGL,
        force_recreate: false,
    }));
}

#[test]
fn renderer_switch_plan_snapshots_previous_target_and_window_config() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_width = 1600;
    shell.display_height = 900;
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Borderless);

    let plan = renderer_switch_plan(
        &shell,
        RendererSwitchRequest {
            current: BackendType::Software,
            target: BackendType::OpenGL,
            force_recreate: false,
        },
        true,
        Some((1280, 720)),
    )
    .expect("different backend should produce switch plan");

    assert_eq!(plan.previous, BackendType::Software);
    assert_eq!(plan.target, BackendType::OpenGL);
    assert_eq!(plan.window_config.backend_type, BackendType::Software);
    assert!(plan.window_config.high_dpi);
    assert_eq!(
        plan.window_config.display_mode,
        DisplayMode::Fullscreen(FullscreenType::Borderless)
    );
    assert_eq!(plan.window_config.current_width, 1600);
    assert_eq!(plan.window_config.current_height, 900);
    assert_eq!(plan.window_config.desired_size, Some((1280, 720)));

    assert!(
        renderer_switch_plan(
            &shell,
            RendererSwitchRequest {
                current: BackendType::Software,
                target: BackendType::Software,
                force_recreate: false,
            },
            false,
            None,
        )
        .is_none()
    );
}

#[test]
fn renderer_switch_outcome_plans_capture_root_side_effects() {
    let mut shell = ShellState::new(&Config::default(), 0);
    let switch = renderer_switch_plan(
        &shell,
        RendererSwitchRequest {
            current: BackendType::Software,
            target: BackendType::OpenGL,
            force_recreate: false,
        },
        false,
        None,
    )
    .expect("different backend should produce switch plan");

    assert_eq!(
        renderer_switch_begin_plan(&switch),
        RendererSwitchBeginPlan {
            target: BackendType::OpenGL,
            clear_window: true,
            clear_focus: true,
        }
    );
    assert_eq!(
        renderer_switch_success_plan(BackendType::OpenGL),
        RendererSwitchSuccessPlan {
            target: BackendType::OpenGL,
            persist_renderer: true,
            sync_options_renderer: true,
            clear_present_runtime: true,
            reset_dynamic_assets: true,
            request_redraw: true,
        }
    );
    assert_eq!(
        renderer_switch_failure_plan(BackendType::Software),
        RendererSwitchFailurePlan {
            previous: BackendType::Software,
            persist_renderer: true,
            sync_options_renderer: true,
            restore_display: true,
        }
    );

    shell.display_width = 1024;
    assert_eq!(switch.previous, BackendType::Software);
}

#[test]
fn display_and_resolution_results_update_shell_display_state() {
    let mut shell = ShellState::new(&Config::default(), 0);
    let position = PhysicalPosition::new(56, 78);
    apply_display_mode_result(
        &mut shell,
        DisplayMode::Windowed,
        &crate::window::DisplayModeResult {
            width: 1600,
            height: 900,
            monitor: 2,
            monitor_count: 3,
            pending_position: Some(position),
            fullscreen_type: FullscreenType::Borderless,
            immediate_size: None,
        },
    );

    assert_eq!(shell.display_width, 1600);
    assert_eq!(shell.display_height, 900);
    assert_eq!(shell.display_monitor, 2);
    assert_eq!(shell.pending_window_position, Some(position));
    assert_eq!(shell.display_mode, DisplayMode::Windowed);

    apply_resolution_result(
        &mut shell,
        1280,
        720,
        &crate::window::ResolutionResult {
            monitor: 1,
            immediate_size: None,
        },
    );

    assert_eq!(shell.display_width, 1280);
    assert_eq!(shell.display_height, 720);
    assert_eq!(shell.display_monitor, 1);
}

#[test]
fn runtime_display_mode_change_snapshots_shell_state() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_width = 1600;
    shell.display_height = 900;
    shell.display_monitor = 3;
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Borderless);
    shell.pending_window_position = Some(PhysicalPosition::new(12, 34));

    let change = runtime_display_mode_change(
        &shell,
        BackendType::OpenGL,
        true,
        DisplayMode::Windowed,
        Some(1),
        FullscreenType::Exclusive,
    );

    assert_eq!(change.backend_type, BackendType::OpenGL);
    assert!(change.high_dpi);
    assert_eq!(change.width, 1600);
    assert_eq!(change.height, 900);
    assert_eq!(change.monitor, 3);
    assert_eq!(change.monitor_override, Some(1));
    assert_eq!(
        change.previous_mode,
        DisplayMode::Fullscreen(FullscreenType::Borderless)
    );
    assert_eq!(change.mode, DisplayMode::Windowed);
    assert_eq!(change.fallback_fullscreen_type, FullscreenType::Exclusive);
    assert_eq!(change.pending_position, Some(PhysicalPosition::new(12, 34)));
}

#[test]
fn runtime_resolution_change_snapshots_shell_state() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_monitor = 2;
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Exclusive);

    let change = runtime_resolution_change(&shell, BackendType::Software, false, 1920, 1080);

    assert_eq!(change.backend_type, BackendType::Software);
    assert!(!change.high_dpi);
    assert_eq!(change.width, 1920);
    assert_eq!(change.height, 1080);
    assert_eq!(change.monitor, 2);
    assert_eq!(
        change.display_mode,
        DisplayMode::Fullscreen(FullscreenType::Exclusive)
    );
}

#[test]
fn logical_bounds_follow_configured_aspect_across_pixel_resizes() {
    for (aspect, width) in [
        (1.0, 480.0),
        (4.0 / 3.0, 640.0),
        (16.0 / 10.0, 768.0),
        (16.0 / 9.0, 854.0),
        (21.0 / 9.0, 854.0),
        (32.0 / 9.0, 854.0),
    ] {
        let config = Config {
            display_aspect_ratio: aspect,
            ..Config::default()
        };
        let mut shell = ShellState::new(&config, 0);
        for (pw, ph) in [(640, 480), (1920, 1080), (3840, 780), (0, 0)] {
            sync_renderer_window_size(
                &mut shell,
                None,
                &mut None,
                BackendType::Software,
                false,
                PhysicalSize::new(pw, ph),
            );
            assert_eq!(shell.metrics.right - shell.metrics.left, width);
            assert_eq!(shell.metrics.top - shell.metrics.bottom, 480.0);
            assert_eq!(
                &shell.metrics.projection().to_cols_array()[12..15],
                &[0.0; 3]
            );
        }
    }
}

#[test]
fn invalid_aspect_uses_square_bounds_and_live_updates_are_ignored() {
    let mut shell = ShellState::new(&Config::default(), 0);
    apply_display_aspect_ratio(&mut shell, &mut None, 4.0 / 3.0);
    for aspect in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let metrics = metrics_for_aspect(aspect);
        assert_eq!(metrics.right - metrics.left, 480.0);
        apply_display_aspect_ratio(&mut shell, &mut None, aspect);
        assert_eq!(shell.display_aspect_ratio, 4.0 / 3.0);
        assert_eq!(shell.metrics.right - shell.metrics.left, 640.0);
    }
}

#[test]
fn renderer_window_size_updates_shell_metrics_without_backend() {
    let mut config = Config::default();
    config.display_aspect_ratio = 4.0 / 3.0;
    let mut shell = ShellState::new(&config, 0);
    let size = sync_renderer_window_size(
        &mut shell,
        None,
        &mut None,
        BackendType::Software,
        false,
        PhysicalSize::new(640, 480),
    );

    assert_eq!(size, PhysicalSize::new(640, 480));
    assert!((shell.metrics.left + 320.0).abs() < f32::EPSILON);
    assert!((shell.metrics.right - 320.0).abs() < f32::EPSILON);
    assert!((shell.metrics.top - 240.0).abs() < f32::EPSILON);
    assert!((shell.metrics.bottom + 240.0).abs() < f32::EPSILON);
}

#[test]
fn zero_renderer_window_size_keeps_previous_metrics() {
    let mut shell = ShellState::new(&Config::default(), 0);
    let before = shell.metrics;
    let size = sync_renderer_window_size(
        &mut shell,
        None,
        &mut None,
        BackendType::Software,
        false,
        PhysicalSize::new(0, 0),
    );

    assert_eq!(size, PhysicalSize::new(0, 0));
    assert_eq!(shell.metrics.left, before.left);
    assert_eq!(shell.metrics.right, before.right);
    assert_eq!(shell.metrics.top, before.top);
    assert_eq!(shell.metrics.bottom, before.bottom);
}

#[test]
fn renderer_and_mode_change_recreates_directly_in_target_mode() {
    let plan = graphics_change_plan(
        GraphicsChangeRequest {
            renderer: Some(BackendType::OpenGL),
            display_mode: Some(DisplayMode::Fullscreen(FullscreenType::Exclusive)),
            resolution: Some((1920, 1080)),
            ..request()
        },
        context(),
    );
    assert_eq!(
        plan.window,
        GraphicsWindowPlan::Recreate {
            renderer: BackendType::OpenGL,
            resolution: Some((1920, 1080)),
            force_recreate: false,
            display: Some(RecreateDisplayChange {
                mode: DisplayMode::Fullscreen(FullscreenType::Exclusive),
                persist_mode: true,
                fullscreen_type: FullscreenType::Exclusive,
                monitor: 1,
                monitor_count: 2,
            }),
        }
    );
}

#[test]
fn windowed_recreation_preserves_previous_fullscreen_type() {
    let plan = graphics_change_plan(
        GraphicsChangeRequest {
            renderer: Some(BackendType::Software),
            display_mode: Some(DisplayMode::Windowed),
            ..request()
        },
        GraphicsChangeContext {
            current_display_mode: DisplayMode::Fullscreen(FullscreenType::Exclusive),
            ..context()
        },
    );
    let GraphicsWindowPlan::Recreate {
        display: Some(display),
        ..
    } = plan.window
    else {
        panic!("expected renderer recreation with display sync");
    };
    assert_eq!(display.fullscreen_type, FullscreenType::Exclusive);
}

#[test]
fn opengl_high_dpi_change_forces_same_renderer_recreation() {
    let plan = graphics_change_plan(
        GraphicsChangeRequest {
            high_dpi_changed: true,
            ..request()
        },
        GraphicsChangeContext {
            current_renderer: BackendType::OpenGL,
            ..context()
        },
    );
    assert!(matches!(
        plan.window,
        GraphicsWindowPlan::Recreate {
            renderer: BackendType::OpenGL,
            resolution: Some((1280, 720)),
            force_recreate: true,
            display: None,
        }
    ));
}

#[test]
fn non_opengl_high_dpi_change_leaves_window_in_place() {
    let plan = graphics_change_plan(
        GraphicsChangeRequest {
            high_dpi_changed: true,
            ..request()
        },
        context(),
    );
    assert_eq!(
        plan.window,
        GraphicsWindowPlan::Reconfigure {
            display: None,
            resolution: None,
        }
    );
}

#[test]
fn monitor_only_change_reconfigures_existing_display() {
    let plan = graphics_change_plan(
        GraphicsChangeRequest {
            resolution: Some((1024, 768)),
            monitor_requested: true,
            ..request()
        },
        context(),
    );
    assert_eq!(
        plan.window,
        GraphicsWindowPlan::Reconfigure {
            display: Some(ExistingDisplayChange {
                mode: DisplayMode::Windowed,
                monitor: 1,
            }),
            resolution: Some((1024, 768)),
        }
    );
}

#[test]
fn monitor_change_is_synced_before_renderer_recreation() {
    let plan = graphics_change_plan(
        GraphicsChangeRequest {
            renderer: Some(BackendType::OpenGL),
            monitor_requested: true,
            ..request()
        },
        context(),
    );
    let GraphicsWindowPlan::Recreate {
        display: Some(display),
        ..
    } = plan.window
    else {
        panic!("expected monitor sync before recreation");
    };
    assert_eq!(display.mode, DisplayMode::Windowed);
    assert!(!display.persist_mode);
    assert_eq!(display.fullscreen_type, FullscreenType::Borderless);
}

#[test]
fn graphics_change_context_snapshots_shell_and_monitor_choice() {
    let mut shell = ShellState::new(&Config::default(), 0);
    shell.display_width = 1920;
    shell.display_height = 1080;
    shell.display_mode = DisplayMode::Fullscreen(FullscreenType::Exclusive);

    let context = graphics_change_context_from_monitor(
        &shell,
        BackendType::OpenGL,
        FullscreenType::Borderless,
        2,
        4,
    );

    assert_eq!(context.current_renderer, BackendType::OpenGL);
    assert_eq!(
        context.current_display_mode,
        DisplayMode::Fullscreen(FullscreenType::Exclusive)
    );
    assert_eq!(context.current_resolution, (1920, 1080));
    assert_eq!(context.fallback_fullscreen_type, FullscreenType::Borderless);
    assert_eq!(context.chosen_monitor, 2);
    assert_eq!(context.monitor_count, 4);
}

#[test]
fn present_config_refresh_only_targets_existing_renderer() {
    let existing = graphics_change_plan(
        GraphicsChangeRequest {
            present_config_changed: true,
            ..request()
        },
        context(),
    );
    assert!(existing.refresh_present_config);

    let recreated = graphics_change_plan(
        GraphicsChangeRequest {
            renderer: Some(BackendType::OpenGL),
            present_config_changed: true,
            ..request()
        },
        context(),
    );
    assert!(!recreated.refresh_present_config);
}

#[test]
fn zero_software_threads_uses_renderer_default() {
    assert_eq!(software_thread_count(0), None);
    assert_eq!(software_thread_count(1), Some(1));
    assert_eq!(software_thread_count(8), Some(8));
}
