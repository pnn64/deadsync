use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use deadlib_assets::{AssetManifest, TextureAssetSpec};
use deadlib_window::display::{self, FullscreenType, MonitorSpec};
use deadlib_present::space::{self, Metrics};
use deadlib_render::{
    Backend, BackendOptions, VulkanInstanceNames, create_backend_with_options,
    render_size_for_physical, render_size_for_window,
};
use deadlib_render_core::{BackendType, PresentModePolicy};
use deadsync_config::app_config::DisplayMode;
use deadlib_window::dpi::{PhysicalPosition, PhysicalSize};
use deadlib_window::event_loop::ActiveEventLoop;
use deadlib_window::window::Window;

use crate::dynamic_media::DynamicMedia;
use crate::window::{AppWindowConfig, AppWindowSetup, DisplayModeChange, ResolutionChange};
use crate::ShellState;

pub(crate) type RenderAssets = deadlib_assets::AssetManager<deadlib_render::Texture>;

#[derive(Clone, Copy)]
pub struct RendererInitConfig {
    pub backend_type: BackendType,
    pub high_dpi: bool,
    pub vsync_enabled: bool,
    pub present_mode_policy: PresentModePolicy,
    pub gfx_debug_enabled: bool,
    pub software_renderer_threads: u8,
    pub display_aspect_ratio: f32,
}

pub struct RendererInitResult {
    pub window: Arc<Window>,
    pub backend: Backend,
    pub metrics: Metrics,
}

#[derive(Clone, Copy)]
pub struct RendererStartupSettings {
    pub backend_type: BackendType,
    pub high_dpi: bool,
    pub fallback_fullscreen_type: FullscreenType,
    pub hide_cursor: bool,
    pub gfx_debug_enabled: bool,
    pub software_renderer_threads: u8,
}

#[derive(Clone, Copy)]
pub struct RendererStartupConfig {
    pub window: AppWindowConfig,
    pub renderer: RendererInitConfig,
}

pub struct RendererStartupResult {
    pub window: Arc<Window>,
    pub backend: Backend,
    pub monitor_count: usize,
    pub fullscreen_type: FullscreenType,
}

#[derive(Clone, Copy)]
pub struct RendererSwitchWindowConfig {
    pub backend_type: BackendType,
    pub high_dpi: bool,
    pub display_mode: DisplayMode,
    pub current_width: u32,
    pub current_height: u32,
    pub desired_size: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSwitchWindowResult {
    pub width: u32,
    pub height: u32,
    pub pending_position: Option<PhysicalPosition<i32>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSwitchRequest {
    pub current: BackendType,
    pub target: BackendType,
    pub force_recreate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSwitchRestoreState {
    pub display_mode: DisplayMode,
    pub fullscreen_type: FullscreenType,
    pub monitor: usize,
    pub monitor_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsDisplaySync {
    pub mode: DisplayMode,
    pub fullscreen_type: FullscreenType,
    pub monitor: usize,
    pub monitor_count: usize,
    pub persist_mode: bool,
    pub persist_monitor: bool,
}

#[derive(Clone, Copy)]
pub struct RendererSwitchPlan {
    pub previous: BackendType,
    pub target: BackendType,
    pub window_config: RendererSwitchWindowConfig,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSwitchBeginPlan {
    pub target: BackendType,
    pub clear_window: bool,
    pub clear_focus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSwitchSuccessPlan {
    pub target: BackendType,
    pub persist_renderer: bool,
    pub sync_options_renderer: bool,
    pub clear_present_runtime: bool,
    pub reset_dynamic_assets: bool,
    pub request_redraw: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSwitchFailurePlan {
    pub previous: BackendType,
    pub persist_renderer: bool,
    pub sync_options_renderer: bool,
    pub restore_display: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecreateDisplayState {
    pub mode: DisplayMode,
    pub persist_mode: bool,
    pub fullscreen_type: FullscreenType,
    pub monitor: usize,
    pub monitor_count: usize,
}

// DeadSync follows SM/Simply Love's 480-unit canvas and exact 854-unit
// widescreen width. These dimensions determine the theme's actor layout.
pub(crate) fn metrics_for_aspect(aspect: f32) -> Metrics {
    const HEIGHT: f32 = 480.0;
    const WIDE_WIDTH: f32 = 854.0;
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    let width = if aspect >= 16.0 / 9.0 {
        WIDE_WIDTH
    } else {
        HEIGHT * aspect
    };
    Metrics::centered(width, HEIGHT)
}

pub fn initialize_renderer(
    setup: AppWindowSetup,
    config: RendererInitConfig,
    assets: &mut RenderAssets,
    dynamic_media: &mut DynamicMedia,
    manifest: AssetManifest<impl IntoIterator<Item = TextureAssetSpec>>,
) -> Result<RendererInitResult, Box<dyn Error>> {
    let window = setup.window;
    let size = render_size_for_window(&window, config.backend_type, config.high_dpi);
    let metrics = metrics_for_aspect(config.display_aspect_ratio);
    space::set_current_window_px(size.width, size.height);
    space::set_current_metrics(metrics);

    let mut backend = create_backend_with_options(
        config.backend_type,
        window.clone(),
        metrics.projection(),
        BackendOptions {
            vsync_enabled: config.vsync_enabled,
            present_mode_policy: config.present_mode_policy,
            gfx_debug_enabled: config.gfx_debug_enabled,
            high_dpi_enabled: config.high_dpi,
            vulkan_instance_names: VulkanInstanceNames {
                application_name: c"DeadSync",
                engine_name: c"DeadSync Engine",
            },
        },
    )?;
    if config.backend_type == BackendType::Software {
        backend.configure_software_threads(software_thread_count(config.software_renderer_threads));
    }
    deadsync_assets::load_initial_assets(assets, &mut backend, manifest)?;
    dynamic_media.preload_profile_avatars(assets, &mut backend);

    Ok(RendererInitResult {
        window,
        backend,
        metrics,
    })
}

pub const fn renderer_startup_config(
    shell: &mut ShellState,
    settings: RendererStartupSettings,
) -> RendererStartupConfig {
    RendererStartupConfig {
        window: AppWindowConfig {
            backend_type: settings.backend_type,
            high_dpi: settings.high_dpi,
            width: shell.display_width,
            height: shell.display_height,
            refresh_rate_millihertz: shell.refresh_rate_millihertz,
            monitor: shell.display_monitor,
            display_mode: shell.display_mode,
            fallback_fullscreen_type: settings.fallback_fullscreen_type,
            hide_cursor: settings.hide_cursor,
            pending_position: shell.pending_window_position.take(),
        },
        renderer: RendererInitConfig {
            backend_type: settings.backend_type,
            high_dpi: settings.high_dpi,
            vsync_enabled: shell.vsync_enabled,
            present_mode_policy: shell.present_mode_policy,
            gfx_debug_enabled: settings.gfx_debug_enabled,
            software_renderer_threads: settings.software_renderer_threads,
            display_aspect_ratio: shell.display_aspect_ratio,
        },
    }
}

pub fn start_renderer_runtime(
    shell: &mut ShellState,
    event_loop: &ActiveEventLoop,
    config: RendererStartupConfig,
    assets: &mut RenderAssets,
    dynamic_media: &mut DynamicMedia,
    manifest: AssetManifest<impl IntoIterator<Item = TextureAssetSpec>>,
    now: Instant,
) -> Result<RendererStartupResult, Box<dyn Error>> {
    let setup =
        crate::window::create_app_window(event_loop, config.window, &mut shell.fullscreen_state)?;
    apply_app_window_setup_state(shell, &setup);
    let monitor_count = setup.monitor_count;
    let fullscreen_type = setup.fullscreen_type;
    let renderer = initialize_renderer(setup, config.renderer, assets, dynamic_media, manifest)?;
    apply_renderer_started(shell, renderer.metrics, now);
    Ok(RendererStartupResult {
        window: renderer.window,
        backend: renderer.backend,
        monitor_count,
        fullscreen_type,
    })
}

pub const fn apply_app_window_setup_state(shell: &mut ShellState, setup: &AppWindowSetup) {
    shell.display_monitor = setup.monitor;
}

pub fn apply_renderer_started(shell: &mut ShellState, metrics: Metrics, now: Instant) {
    shell.metrics = metrics;
    shell.start_time = now;
    shell.last_title_update = now;
    shell.reset_frame_clock(now);
    shell.frame_count = 0;
    shell.current_frame_vpf = 0;
}

pub fn prepare_renderer_switch_window(
    window: Option<&Window>,
    config: RendererSwitchWindowConfig,
) -> RendererSwitchWindowResult {
    let (mut width, mut height) = config
        .desired_size
        .unwrap_or((config.current_width, config.current_height));
    let mut pending_position = None;
    if let Some(window) = window {
        if config.desired_size.is_none() {
            let size = render_size_for_window(window, config.backend_type, config.high_dpi);
            width = size.width;
            height = size.height;
        }
        if matches!(config.display_mode, DisplayMode::Fullscreen(_)) {
            window.set_fullscreen(None);
        }
        if matches!(config.display_mode, DisplayMode::Windowed)
            && let Ok(position) = window.outer_position()
        {
            pending_position = Some(position);
        }
        window.set_visible(false);
    }
    RendererSwitchWindowResult {
        width,
        height,
        pending_position,
    }
}

pub const fn apply_renderer_switch_window_state(
    shell: &mut ShellState,
    result: RendererSwitchWindowResult,
) {
    shell.display_width = result.width;
    shell.display_height = result.height;
    shell.pending_window_position = result.pending_position;
}

pub const fn renderer_switch_window_config(
    shell: &ShellState,
    backend_type: BackendType,
    high_dpi: bool,
    desired_size: Option<(u32, u32)>,
) -> RendererSwitchWindowConfig {
    RendererSwitchWindowConfig {
        backend_type,
        high_dpi,
        display_mode: shell.display_mode,
        current_width: shell.display_width,
        current_height: shell.display_height,
        desired_size,
    }
}

pub fn begin_renderer_switch(
    shell: &mut ShellState,
    window: Option<&Window>,
    backend: &mut Option<Backend>,
    assets: &mut RenderAssets,
    dynamic_media: &mut DynamicMedia,
    config: RendererSwitchWindowConfig,
    now: Instant,
) {
    let window_state = prepare_renderer_switch_window(window, config);
    if let Err(error) = shell.fullscreen_state.restore() {
        deadlib_log::warn!("Failed to restore desktop before renderer switch: {error}");
    }
    dispose_renderer(backend, assets, dynamic_media);
    apply_renderer_switch_window_state(shell, window_state);
    reset_renderer_switch_clock(shell, now);
}

pub fn reset_renderer_switch_clock(shell: &mut ShellState, now: Instant) {
    shell.frame_count = 0;
    shell.last_title_update = now;
    shell.reset_frame_clock(now);
}

pub fn dispose_renderer(
    backend: &mut Option<Backend>,
    assets: &mut RenderAssets,
    dynamic_media: &mut DynamicMedia,
) {
    let Some(mut backend) = backend.take() else {
        return;
    };
    dynamic_media.destroy_assets(assets, &mut backend);
    let mut textures = assets.take_textures();
    backend.dispose_textures(&mut textures);
    backend.cleanup();
}

pub fn renderer_switch_needed(request: RendererSwitchRequest) -> bool {
    request.current != request.target || request.force_recreate
}

pub fn renderer_switch_plan(
    shell: &ShellState,
    request: RendererSwitchRequest,
    high_dpi: bool,
    desired_size: Option<(u32, u32)>,
) -> Option<RendererSwitchPlan> {
    renderer_switch_needed(request).then(|| RendererSwitchPlan {
        previous: request.current,
        target: request.target,
        window_config: renderer_switch_window_config(
            shell,
            request.current,
            high_dpi,
            desired_size,
        ),
    })
}

pub const fn renderer_switch_begin_plan(plan: &RendererSwitchPlan) -> RendererSwitchBeginPlan {
    RendererSwitchBeginPlan {
        target: plan.target,
        clear_window: true,
        clear_focus: true,
    }
}

pub const fn renderer_switch_success_plan(target: BackendType) -> RendererSwitchSuccessPlan {
    RendererSwitchSuccessPlan {
        target,
        persist_renderer: true,
        sync_options_renderer: true,
        clear_present_runtime: true,
        reset_dynamic_assets: true,
        request_redraw: true,
    }
}

pub const fn renderer_switch_failure_plan(previous: BackendType) -> RendererSwitchFailurePlan {
    RendererSwitchFailurePlan {
        previous,
        persist_renderer: true,
        sync_options_renderer: true,
        restore_display: true,
    }
}

pub fn available_monitor_specs(event_loop: &ActiveEventLoop) -> Vec<MonitorSpec> {
    let monitors: Vec<_> = event_loop.available_monitors().collect();
    display::monitor_specs(&monitors)
}

pub const fn graphics_change_context_from_monitor(
    shell: &ShellState,
    current_renderer: BackendType,
    fallback_fullscreen_type: FullscreenType,
    chosen_monitor: usize,
    monitor_count: usize,
) -> GraphicsChangeContext {
    GraphicsChangeContext {
        current_renderer,
        current_display_mode: shell.display_mode,
        current_resolution: (shell.display_width, shell.display_height),
        fallback_fullscreen_type,
        chosen_monitor,
        monitor_count,
    }
}

pub fn graphics_change_context(
    shell: &ShellState,
    current_renderer: BackendType,
    fallback_fullscreen_type: FullscreenType,
    event_loop: &ActiveEventLoop,
    monitor_override: Option<usize>,
) -> GraphicsChangeContext {
    let (_, monitor_count, chosen_monitor) = display::resolve_monitor(
        event_loop,
        monitor_override.unwrap_or(shell.display_monitor),
    );
    graphics_change_context_from_monitor(
        shell,
        current_renderer,
        fallback_fullscreen_type,
        chosen_monitor,
        monitor_count,
    )
}

pub fn apply_renderer_switch_restore_display(
    shell: &mut ShellState,
    event_loop: &ActiveEventLoop,
    fallback_fullscreen_type: FullscreenType,
) -> RendererSwitchRestoreState {
    let (_, monitor_count, monitor) = display::resolve_monitor(event_loop, shell.display_monitor);
    apply_renderer_switch_restore_state(shell, monitor, monitor_count, fallback_fullscreen_type)
}

pub const fn apply_renderer_switch_restore_state(
    shell: &mut ShellState,
    monitor: usize,
    monitor_count: usize,
    fallback_fullscreen_type: FullscreenType,
) -> RendererSwitchRestoreState {
    shell.display_monitor = monitor;
    shell.pending_window_position = None;
    let fullscreen_type = match shell.display_mode {
        DisplayMode::Fullscreen(fullscreen_type) => fullscreen_type,
        DisplayMode::Windowed => fallback_fullscreen_type,
    };
    RendererSwitchRestoreState {
        display_mode: shell.display_mode,
        fullscreen_type,
        monitor,
        monitor_count,
    }
}

pub const fn startup_display_sync(
    shell: &ShellState,
    fullscreen_type: FullscreenType,
    monitor_count: usize,
) -> GraphicsDisplaySync {
    GraphicsDisplaySync {
        mode: shell.display_mode,
        fullscreen_type,
        monitor: shell.display_monitor,
        monitor_count,
        persist_mode: false,
        persist_monitor: false,
    }
}

pub const fn recreate_display_sync(display: RecreateDisplayState) -> GraphicsDisplaySync {
    GraphicsDisplaySync {
        mode: display.mode,
        fullscreen_type: display.fullscreen_type,
        monitor: display.monitor,
        monitor_count: display.monitor_count,
        persist_mode: display.persist_mode,
        persist_monitor: true,
    }
}

pub const fn restore_display_sync(display: RendererSwitchRestoreState) -> GraphicsDisplaySync {
    GraphicsDisplaySync {
        mode: display.display_mode,
        fullscreen_type: display.fullscreen_type,
        monitor: display.monitor,
        monitor_count: display.monitor_count,
        persist_mode: false,
        persist_monitor: false,
    }
}

pub const fn runtime_display_mode_sync(
    mode: DisplayMode,
    monitor: usize,
    result: &crate::window::DisplayModeResult,
) -> GraphicsDisplaySync {
    GraphicsDisplaySync {
        mode,
        fullscreen_type: result.fullscreen_type,
        monitor,
        monitor_count: result.monitor_count,
        persist_mode: true,
        persist_monitor: true,
    }
}

pub const fn apply_recreate_display_change(
    shell: &mut ShellState,
    display: RecreateDisplayChange,
) -> RecreateDisplayState {
    if display.persist_mode {
        shell.display_mode = display.mode;
    }
    shell.display_monitor = display.monitor;
    RecreateDisplayState {
        mode: display.mode,
        persist_mode: display.persist_mode,
        fullscreen_type: display.fullscreen_type,
        monitor: display.monitor,
        monitor_count: display.monitor_count,
    }
}

pub fn refresh_present_config(
    backend: &mut Option<Backend>,
    shell: &ShellState,
    refresh: bool,
) -> bool {
    let Some(backend) = backend else {
        return false;
    };
    if !refresh {
        return false;
    }
    backend.set_present_config(shell.vsync_enabled, shell.present_mode_policy);
    true
}

pub fn sync_renderer_window_size(
    shell: &mut ShellState,
    window: Option<&Window>,
    backend: &mut Option<Backend>,
    backend_type: BackendType,
    high_dpi: bool,
    physical_size: PhysicalSize<u32>,
) -> PhysicalSize<u32> {
    let render_size = window.map_or(physical_size, |window| {
        render_size_for_physical(window, backend_type, high_dpi, physical_size)
    });
    if render_size.width > 0 && render_size.height > 0 {
        shell.metrics = metrics_for_aspect(shell.display_aspect_ratio);
        space::set_current_window_px(render_size.width, render_size.height);
        space::set_current_metrics(shell.metrics);
    }
    if let Some(backend) = backend {
        backend.resize(render_size.width, render_size.height);
    }
    render_size
}

pub fn apply_display_aspect_ratio(
    shell: &mut ShellState,
    backend: &mut Option<Backend>,
    aspect_ratio: f32,
) {
    if !aspect_ratio.is_finite() || aspect_ratio <= 0.0 {
        return;
    }
    let aspect_changed = shell.display_aspect_ratio != aspect_ratio;
    shell.display_aspect_ratio = aspect_ratio;
    shell.metrics = metrics_for_aspect(aspect_ratio);
    space::set_current_metrics(shell.metrics);
    if aspect_changed {
        deadsync_assets::noteskin::clear_itg_runtime_caches();
    }
    if let Some(backend) = backend {
        backend.set_default_projection(shell.metrics.projection());
    }
}

pub const fn apply_display_mode_result(
    shell: &mut ShellState,
    mode: DisplayMode,
    result: &crate::window::DisplayModeResult,
) {
    shell.display_width = result.width;
    shell.display_height = result.height;
    shell.display_monitor = result.monitor;
    shell.pending_window_position = result.pending_position;
    shell.display_mode = mode;
}

pub const fn apply_resolution_result(
    shell: &mut ShellState,
    width: u32,
    height: u32,
    result: &crate::window::ResolutionResult,
) {
    shell.display_width = width;
    shell.display_height = height;
    shell.display_monitor = result.monitor;
}

#[allow(clippy::too_many_arguments)]
pub const fn runtime_display_mode_change(
    shell: &ShellState,
    backend_type: BackendType,
    high_dpi: bool,
    mode: DisplayMode,
    monitor_override: Option<usize>,
    fallback_fullscreen_type: FullscreenType,
) -> DisplayModeChange {
    DisplayModeChange {
        backend_type,
        high_dpi,
        width: shell.display_width,
        height: shell.display_height,
        refresh_rate_millihertz: shell.refresh_rate_millihertz,
        monitor: shell.display_monitor,
        monitor_override,
        previous_mode: shell.display_mode,
        mode,
        fallback_fullscreen_type,
        pending_position: shell.pending_window_position,
    }
}

pub const fn runtime_resolution_change(
    shell: &ShellState,
    backend_type: BackendType,
    high_dpi: bool,
    width: u32,
    height: u32,
) -> ResolutionChange {
    ResolutionChange {
        backend_type,
        high_dpi,
        width,
        height,
        refresh_rate_millihertz: shell.refresh_rate_millihertz,
        monitor: shell.display_monitor,
        display_mode: shell.display_mode,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn apply_runtime_display_mode(
    shell: &mut ShellState,
    window: Option<&Window>,
    backend: &mut Option<Backend>,
    event_loop: &ActiveEventLoop,
    backend_type: BackendType,
    high_dpi: bool,
    mode: DisplayMode,
    monitor_override: Option<usize>,
    fallback_fullscreen_type: FullscreenType,
) -> Result<crate::window::DisplayModeResult, display::DisplayError> {
    let result = crate::window::apply_window_display_mode(
        window,
        event_loop,
        runtime_display_mode_change(
            shell,
            backend_type,
            high_dpi,
            mode,
            monitor_override,
            fallback_fullscreen_type,
        ),
        &mut shell.fullscreen_state,
    )?;
    if let Some(size) = result.immediate_size {
        sync_renderer_window_size(shell, window, backend, backend_type, high_dpi, size);
    }
    apply_display_mode_result(shell, mode, &result);
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub fn apply_runtime_resolution(
    shell: &mut ShellState,
    window: Option<&Window>,
    backend: &mut Option<Backend>,
    event_loop: &ActiveEventLoop,
    backend_type: BackendType,
    high_dpi: bool,
    width: u32,
    height: u32,
) -> Result<crate::window::ResolutionResult, display::DisplayError> {
    let result = crate::window::apply_window_resolution(
        window,
        event_loop,
        runtime_resolution_change(shell, backend_type, high_dpi, width, height),
        &mut shell.fullscreen_state,
    )?;
    if let Some(size) = result.immediate_size {
        sync_renderer_window_size(shell, window, backend, backend_type, high_dpi, size);
    }
    apply_resolution_result(shell, width, height, &result);
    Ok(result)
}

const fn software_thread_count(configured: u8) -> Option<usize> {
    match configured {
        0 => None,
        count => Some(count as usize),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsChangeRequest {
    pub renderer: Option<BackendType>,
    pub display_mode: Option<DisplayMode>,
    pub resolution: Option<(u32, u32)>,
    pub monitor_requested: bool,
    pub high_dpi_changed: bool,
    pub present_config_changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphicsRuntimeSettings {
    pub renderer: Option<BackendType>,
    pub display_mode: Option<DisplayMode>,
    pub resolution: Option<(u32, u32)>,
    pub refresh_rate_millihertz: Option<u32>,
    pub monitor_requested: bool,
    pub vsync: Option<bool>,
    pub present_mode_policy: Option<PresentModePolicy>,
    pub max_fps: Option<u16>,
    pub high_dpi: Option<bool>,
    pub aspect_ratio: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphicsRuntimeSettingsResult {
    pub request: GraphicsChangeRequest,
    pub vsync: Option<bool>,
    pub present_mode_policy: Option<PresentModePolicy>,
    pub max_fps: Option<u16>,
    pub high_dpi: Option<bool>,
    pub resolution: Option<(u32, u32)>,
    pub refresh_rate_millihertz: Option<u32>,
    pub aspect_ratio: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GraphicsRuntimeUpdate {
    RefreshRate(u32),
    Vsync(bool),
    MaxFps(u16),
    PresentModePolicy(PresentModePolicy),
    HighDpi(bool),
    AspectRatio(f32),
    Resolution(u32, u32),
}

pub fn graphics_runtime_updates(
    result: &GraphicsRuntimeSettingsResult,
) -> Vec<GraphicsRuntimeUpdate> {
    let mut updates = Vec::with_capacity(7);
    if let Some(rate) = result.refresh_rate_millihertz {
        updates.push(GraphicsRuntimeUpdate::RefreshRate(rate));
    }
    if let Some(vsync) = result.vsync {
        updates.push(GraphicsRuntimeUpdate::Vsync(vsync));
    }
    if let Some(max_fps) = result.max_fps {
        updates.push(GraphicsRuntimeUpdate::MaxFps(max_fps));
    }
    if let Some(policy) = result.present_mode_policy {
        updates.push(GraphicsRuntimeUpdate::PresentModePolicy(policy));
    }
    if let Some(enabled) = result.high_dpi {
        updates.push(GraphicsRuntimeUpdate::HighDpi(enabled));
    }
    if let Some(aspect_ratio) = result.aspect_ratio {
        updates.push(GraphicsRuntimeUpdate::AspectRatio(aspect_ratio));
    }
    if let Some((width, height)) = result.resolution {
        updates.push(GraphicsRuntimeUpdate::Resolution(width, height));
    }
    updates
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsChangeContext {
    pub current_renderer: BackendType,
    pub current_display_mode: DisplayMode,
    pub current_resolution: (u32, u32),
    pub fallback_fullscreen_type: FullscreenType,
    pub chosen_monitor: usize,
    pub monitor_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExistingDisplayChange {
    pub mode: DisplayMode,
    pub monitor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecreateDisplayChange {
    pub mode: DisplayMode,
    pub persist_mode: bool,
    pub fullscreen_type: FullscreenType,
    pub monitor: usize,
    pub monitor_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsWindowPlan {
    Recreate {
        renderer: BackendType,
        resolution: Option<(u32, u32)>,
        force_recreate: bool,
        display: Option<RecreateDisplayChange>,
    },
    Reconfigure {
        display: Option<ExistingDisplayChange>,
        resolution: Option<(u32, u32)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsChangePlan {
    pub window: GraphicsWindowPlan,
    pub refresh_present_config: bool,
}

#[inline(always)]
const fn effective_fullscreen_type(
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

pub fn apply_graphics_runtime_settings(
    shell: &mut ShellState,
    settings: GraphicsRuntimeSettings,
) -> GraphicsRuntimeSettingsResult {
    let mut resolution = settings.resolution;
    if let Some(rate) = settings.refresh_rate_millihertz {
        shell.refresh_rate_millihertz = rate;
        if matches!(
            settings.display_mode.unwrap_or(shell.display_mode),
            DisplayMode::Fullscreen(FullscreenType::Exclusive)
        ) {
            resolution.get_or_insert((shell.display_width, shell.display_height));
        }
    }
    let mut present_config_changed = false;
    if let Some(vsync) = settings.vsync {
        shell.vsync_enabled = vsync;
        present_config_changed = true;
    }
    if let Some(max_fps) = settings.max_fps {
        shell.set_max_fps(max_fps);
    }
    if let Some(policy) = settings.present_mode_policy {
        shell.set_present_mode_policy(policy);
        present_config_changed = true;
    }
    if let Some((width, height)) = settings.resolution {
        shell.display_width = width;
        shell.display_height = height;
    }
    if let Some(aspect_ratio) = settings.aspect_ratio
        && aspect_ratio.is_finite()
        && aspect_ratio > 0.0
    {
        shell.display_aspect_ratio = aspect_ratio;
    }

    GraphicsRuntimeSettingsResult {
        request: GraphicsChangeRequest {
            renderer: settings.renderer,
            display_mode: settings.display_mode,
            resolution,
            monitor_requested: settings.monitor_requested,
            high_dpi_changed: settings.high_dpi.is_some(),
            present_config_changed,
        },
        vsync: settings.vsync,
        present_mode_policy: settings.present_mode_policy,
        max_fps: settings.max_fps,
        high_dpi: settings.high_dpi,
        resolution: settings.resolution,
        refresh_rate_millihertz: settings.refresh_rate_millihertz,
        aspect_ratio: settings.aspect_ratio,
    }
}

pub fn graphics_change_plan(
    request: GraphicsChangeRequest,
    context: GraphicsChangeContext,
) -> GraphicsChangePlan {
    let renderer = request.renderer.unwrap_or(context.current_renderer);
    let high_dpi_affects_renderer = request.high_dpi_changed && renderer == BackendType::OpenGL;
    let resolution = request
        .resolution
        .or_else(|| high_dpi_affects_renderer.then_some(context.current_resolution));
    let recreate_renderer = request.renderer.is_some() || high_dpi_affects_renderer;

    let window = if recreate_renderer {
        let display = request
            .display_mode
            .map(|mode| RecreateDisplayChange {
                mode,
                persist_mode: true,
                fullscreen_type: effective_fullscreen_type(
                    mode,
                    context.current_display_mode,
                    context.fallback_fullscreen_type,
                ),
                monitor: context.chosen_monitor,
                monitor_count: context.monitor_count,
            })
            .or_else(|| {
                request.monitor_requested.then_some(RecreateDisplayChange {
                    mode: context.current_display_mode,
                    persist_mode: false,
                    fullscreen_type: effective_fullscreen_type(
                        context.current_display_mode,
                        context.current_display_mode,
                        context.fallback_fullscreen_type,
                    ),
                    monitor: context.chosen_monitor,
                    monitor_count: context.monitor_count,
                })
            });
        GraphicsWindowPlan::Recreate {
            renderer,
            resolution,
            force_recreate: high_dpi_affects_renderer,
            display,
        }
    } else {
        let display = request
            .display_mode
            .or_else(|| {
                request
                    .monitor_requested
                    .then_some(context.current_display_mode)
            })
            .map(|mode| ExistingDisplayChange {
                mode,
                monitor: context.chosen_monitor,
            });
        GraphicsWindowPlan::Reconfigure {
            display,
            resolution,
        }
    };

    GraphicsChangePlan {
        window,
        refresh_present_config: request.present_config_changed && !recreate_renderer,
    }
}

#[cfg(test)]
#[path = "graphics_tests.rs"]
mod tests;
