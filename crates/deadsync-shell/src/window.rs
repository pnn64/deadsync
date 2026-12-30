//! Initial application-window construction and platform icon policy.

use std::sync::Arc;

use deadlib_window::display::{self, FullscreenType};
use deadlib_render::{render_size_for_window, request_window_size, with_requested_window_size};
use deadlib_render_core::BackendType;
use deadsync_config::app_config::DisplayMode;
use deadlib_window::dpi::{PhysicalPosition, PhysicalSize};
use deadlib_window::event_loop::ActiveEventLoop;
use deadlib_window::window::{Icon, Window};

const WINDOW_ICON_PATHS: [&str; 2] = [
    "assets/graphics/icon/icon-256.png",
    "assets/graphics/icon/icon.png",
];

#[derive(Clone, Copy)]
pub struct AppWindowConfig {
    pub backend_type: BackendType,
    pub high_dpi: bool,
    pub width: u32,
    pub height: u32,
    pub refresh_rate_millihertz: u32,
    pub monitor: usize,
    pub display_mode: DisplayMode,
    pub fallback_fullscreen_type: FullscreenType,
    pub hide_cursor: bool,
    pub pending_position: Option<PhysicalPosition<i32>>,
}

pub struct AppWindowSetup {
    pub window: Arc<Window>,
    pub monitor_count: usize,
    pub monitor: usize,
    pub fullscreen_type: FullscreenType,
}

#[derive(Clone, Copy)]
pub struct DisplayModeChange {
    pub backend_type: BackendType,
    pub high_dpi: bool,
    pub width: u32,
    pub height: u32,
    pub refresh_rate_millihertz: u32,
    pub monitor: usize,
    pub monitor_override: Option<usize>,
    pub previous_mode: DisplayMode,
    pub mode: DisplayMode,
    pub fallback_fullscreen_type: FullscreenType,
    pub pending_position: Option<PhysicalPosition<i32>>,
}

pub struct DisplayModeResult {
    pub width: u32,
    pub height: u32,
    pub monitor: usize,
    pub monitor_count: usize,
    pub pending_position: Option<PhysicalPosition<i32>>,
    pub fullscreen_type: FullscreenType,
    pub immediate_size: Option<PhysicalSize<u32>>,
}

#[derive(Clone, Copy)]
pub struct ResolutionChange {
    pub backend_type: BackendType,
    pub high_dpi: bool,
    pub width: u32,
    pub height: u32,
    pub refresh_rate_millihertz: u32,
    pub monitor: usize,
    pub display_mode: DisplayMode,
}

pub struct ResolutionResult {
    pub monitor: usize,
    pub immediate_size: Option<PhysicalSize<u32>>,
}

pub fn create_app_window(
    event_loop: &ActiveEventLoop,
    config: AppWindowConfig,
    fullscreen_state: &mut display::FullscreenState,
) -> Result<AppWindowSetup, Box<dyn std::error::Error>> {
    let mut attributes = Window::default_attributes()
        .with_title("DeadSync")
        .with_resizable(true)
        .with_transparent(false)
        // Keep the window hidden until startup assets are ready so the first
        // visible frame starts Init animations at t=0.
        .with_visible(false);
    set_macos_app_icon();
    if let Some(icon) = load_window_icon() {
        attributes = attributes.with_window_icon(Some(icon));
    }
    #[cfg(target_os = "macos")]
    if config.backend_type == BackendType::OpenGL {
        attributes = attributes.with_disallow_hidpi(!config.high_dpi);
    }

    let (monitor_handle, monitor_count, monitor) =
        display::resolve_monitor(event_loop, config.monitor);
    let fullscreen_type =
        effective_fullscreen_type(config.display_mode, config.fallback_fullscreen_type);
    attributes = with_requested_window_size(
        attributes,
        config.backend_type,
        config.high_dpi,
        config.width,
        config.height,
    );

    if matches!(config.display_mode, DisplayMode::Windowed) {
        if let Some(position) = config.pending_position.or_else(|| {
            display::default_window_position(config.width, config.height, monitor_handle.clone())
        }) {
            attributes = attributes.with_position(position);
        }
    }
    #[cfg(not(target_os = "windows"))]
    if let DisplayMode::Fullscreen(fullscreen_type) = config.display_mode {
        attributes = attributes.with_fullscreen(fullscreen_state.mode(
            fullscreen_type,
            config.width,
            config.height,
            config.refresh_rate_millihertz,
            monitor_handle.clone(),
            event_loop,
        )?);
    }
    // Windows needs our window to exist before changing the display mode.
    let window = Arc::new(event_loop.create_window(attributes)?);
    #[cfg(target_os = "windows")]
    if let DisplayMode::Fullscreen(fullscreen_type) = config.display_mode {
        let fullscreen = fullscreen_state.mode(
            fullscreen_type,
            config.width,
            config.height,
            config.refresh_rate_millihertz,
            monitor_handle,
            event_loop,
        )?;
        window.set_fullscreen(fullscreen);
    } else {
        fullscreen_state.restore()?;
        // The initial position selects the monitor and its DPI. Once the
        // hidden HWND exists, account for the actual window frame.
        if config.pending_position.is_none() {
            display::center_window(&window, config.width, config.height, monitor_handle);
        }
    }
    // Re-assert the opaque hint so compositors do not apply alpha-based blending.
    window.set_transparent(false);
    window.set_cursor_visible(!config.hide_cursor);
    Ok(AppWindowSetup {
        window,
        monitor_count,
        monitor,
        fullscreen_type,
    })
}

/// Apply a runtime window-mode transition and return state for config/UI synchronization.
pub fn apply_window_display_mode(
    window: Option<&Window>,
    event_loop: &ActiveEventLoop,
    change: DisplayModeChange,
    fullscreen_state: &mut display::FullscreenState,
) -> Result<DisplayModeResult, display::DisplayError> {
    let (monitor_handle, monitor_count, monitor) = display::resolve_monitor(
        event_loop,
        change.monitor_override.unwrap_or(change.monitor),
    );
    let mut width = change.width;
    let mut height = change.height;
    let mut pending_position = change.pending_position;

    if let Some(window) = window
        && matches!(change.previous_mode, DisplayMode::Windowed)
    {
        let size = render_size_for_window(window, change.backend_type, change.high_dpi);
        width = size.width;
        height = size.height;
        if let Ok(position) = window.outer_position() {
            pending_position = Some(position);
        }
    }

    let immediate_size = if let Some(window) = window {
        match change.mode {
            DisplayMode::Windowed => {
                window.set_fullscreen(None);
                fullscreen_state.restore()?;
                let immediate_size = request_window_size(
                    window,
                    change.backend_type,
                    change.high_dpi,
                    width,
                    height,
                );
                if let Some(position) = pending_position.take() {
                    window.set_outer_position(position);
                } else {
                    display::center_window(window, width, height, monitor_handle);
                }
                immediate_size
            }
            DisplayMode::Fullscreen(_) => {
                apply_window_resolution(
                    Some(window),
                    event_loop,
                    ResolutionChange {
                        backend_type: change.backend_type,
                        high_dpi: change.high_dpi,
                        width,
                        height,
                        refresh_rate_millihertz: change.refresh_rate_millihertz,
                        monitor,
                        display_mode: change.mode,
                    },
                    fullscreen_state,
                )?
                .immediate_size
            }
        }
    } else {
        None
    };

    Ok(DisplayModeResult {
        width,
        height,
        monitor,
        monitor_count,
        pending_position,
        fullscreen_type: transition_fullscreen_type(
            change.mode,
            change.previous_mode,
            change.fallback_fullscreen_type,
        ),
        immediate_size,
    })
}

/// Apply a runtime resolution change to the current window and monitor.
pub fn apply_window_resolution(
    window: Option<&Window>,
    event_loop: &ActiveEventLoop,
    change: ResolutionChange,
    fullscreen_state: &mut display::FullscreenState,
) -> Result<ResolutionResult, display::DisplayError> {
    let (monitor_handle, _, monitor) = display::resolve_monitor(event_loop, change.monitor);
    let immediate_size = if let Some(window) = window {
        match change.display_mode {
            DisplayMode::Windowed => {
                #[cfg(windows)]
                let centered = display::window_is_centered(window, monitor_handle.clone());
                let size = request_window_size(
                    window,
                    change.backend_type,
                    change.high_dpi,
                    change.width,
                    change.height,
                );
                #[cfg(windows)]
                if centered {
                    display::center_window(window, change.width, change.height, monitor_handle);
                }
                size
            }
            DisplayMode::Fullscreen(fullscreen_type) => {
                #[cfg(target_os = "windows")]
                window.set_fullscreen(None);
                let fullscreen = fullscreen_state.mode(
                    fullscreen_type,
                    change.width,
                    change.height,
                    change.refresh_rate_millihertz,
                    monitor_handle,
                    event_loop,
                )?;
                let immediate_size = request_window_size(
                    window,
                    change.backend_type,
                    change.high_dpi,
                    change.width,
                    change.height,
                );
                window.set_fullscreen(fullscreen);
                fullscreen_state
                    .current_mode()
                    .map(|mode| PhysicalSize::new(mode.width, mode.height))
                    .or(immediate_size)
            }
        }
    } else {
        None
    };
    Ok(ResolutionResult {
        monitor,
        immediate_size,
    })
}

pub const fn effective_fullscreen_type(
    display_mode: DisplayMode,
    fallback: FullscreenType,
) -> FullscreenType {
    match display_mode {
        DisplayMode::Fullscreen(fullscreen_type) => fullscreen_type,
        DisplayMode::Windowed => fallback,
    }
}

pub const fn transition_fullscreen_type(
    mode: DisplayMode,
    previous_mode: DisplayMode,
    fallback: FullscreenType,
) -> FullscreenType {
    match mode {
        DisplayMode::Fullscreen(fullscreen_type) => fullscreen_type,
        DisplayMode::Windowed => match previous_mode {
            DisplayMode::Fullscreen(fullscreen_type) => fullscreen_type,
            DisplayMode::Windowed => fallback,
        },
    }
}

fn load_window_icon() -> Option<Icon> {
    for path in WINDOW_ICON_PATHS {
        let resolved = deadsync_assets::resolve_asset_path(path);
        let Ok(rgba) = deadlib_image_io::open(&resolved) else {
            continue;
        };
        let (width, height) = rgba.dimensions();
        if let Ok(icon) = Icon::from_rgba(rgba.into_raw(), width, height) {
            return Some(icon);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn set_macos_app_icon() {
    const MACOS_APP_ICON_PATHS: [&str; 2] = [
        "assets/graphics/icon/icon.icns",
        "assets/graphics/icon/icon-512.png",
    ];

    deadlib_platform::app_icon::set_from_files(
        MACOS_APP_ICON_PATHS
            .into_iter()
            .map(deadsync_assets::resolve_asset_path),
    );
}

#[cfg(not(target_os = "macos"))]
const fn set_macos_app_icon() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windowed_resolution_changes_keep_centered_and_manual_positions_distinct() {
        use deadlib_window::{
            application::ApplicationHandler, event::WindowEvent, event_loop::EventLoop,
            window::WindowId,
        };

        struct App;
        impl ApplicationHandler for App {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                let (monitor, _, _) = display::resolve_monitor(event_loop, 0);
                let screen = monitor.as_ref().unwrap().size();
                let window = event_loop
                    .create_window(Window::default_attributes().with_visible(false))
                    .unwrap();
                let mut fullscreen = display::FullscreenState::default();
                let mut resize = |width, height| {
                    apply_window_resolution(
                        Some(&window),
                        event_loop,
                        ResolutionChange {
                            backend_type: BackendType::OpenGL,
                            high_dpi: true,
                            width,
                            height,
                            refresh_rate_millihertz: 0,
                            monitor: 0,
                            display_mode: DisplayMode::Windowed,
                        },
                        &mut fullscreen,
                    )
                    .unwrap();
                };
                let size = window.inner_size();
                display::center_window(&window, size.width, size.height, monitor.clone());
                resize(screen.width, screen.height);
                assert!(display::window_is_centered(&window, monitor.clone()));
                resize(screen.width / 2, screen.height / 2);
                assert!(display::window_is_centered(&window, monitor));
                let mut manual = window.outer_position().unwrap();
                manual.x += 20;
                window.set_outer_position(manual);
                resize(screen.width / 3, screen.height / 3);
                assert_eq!(window.outer_position().unwrap(), manual);
                event_loop.exit();
            }

            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}
        }
        EventLoop::builder()
            .with_any_thread(true)
            .build()
            .unwrap()
            .run_app(&mut App)
            .unwrap();
    }

    #[test]
    fn fullscreen_mode_uses_explicit_or_fallback_type() {
        let fallback = FullscreenType::Borderless;
        assert_eq!(
            effective_fullscreen_type(DisplayMode::Windowed, fallback),
            fallback
        );
        assert_eq!(
            effective_fullscreen_type(DisplayMode::Fullscreen(FullscreenType::Exclusive), fallback,),
            FullscreenType::Exclusive
        );
        assert_eq!(
            transition_fullscreen_type(
                DisplayMode::Windowed,
                DisplayMode::Fullscreen(FullscreenType::Exclusive),
                fallback,
            ),
            FullscreenType::Exclusive
        );
    }
}
