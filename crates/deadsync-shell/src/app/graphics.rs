use super::App;
use crate::graphics::{
    GraphicsChangeContext, GraphicsDisplaySync, GraphicsRuntimeSettings,
    GraphicsRuntimeUpdate as RuntimeUpdate, GraphicsWindowPlan, RendererStartupSettings,
    RendererSwitchRequest, apply_display_aspect_ratio, apply_graphics_runtime_settings,
    apply_recreate_display_change, apply_renderer_switch_restore_display,
    apply_runtime_display_mode, apply_runtime_resolution, available_monitor_specs,
    begin_renderer_switch, graphics_change_context, graphics_change_plan, graphics_runtime_updates,
    recreate_display_sync, refresh_present_config, renderer_startup_config,
    renderer_switch_begin_plan, renderer_switch_failure_plan, renderer_switch_plan,
    renderer_switch_success_plan, restore_display_sync, runtime_display_mode_sync,
    start_renderer_runtime, startup_display_sync, sync_renderer_window_size,
};
use crate::{ActiveTheme, Command};
use deadlib_log::{debug, error, info};
use deadlib_platform::display::FullscreenType;
use deadlib_render_core::{BackendType, PresentModePolicy};
use deadlib_window::{dpi::PhysicalSize, event_loop::ActiveEventLoop};
use deadsync_config as config;
use deadsync_config::app_config::DisplayMode;
use deadsync_theme::select_music::DensityGraphSlot;
use deadsync_theme::views::{GraphicsMonitorView, GraphicsOptionsView, GraphicsVideoModeView};
use deadsync_theme::{
    DisplayModeChoice, FullscreenChoice, GraphicsRequest, PresentPolicyChoice, RendererChoice,
    ThemeResources,
};
use deadsync_theme_simply_love::screens::{options, select_music};
use std::error::Error;
use std::time::Instant;

fn renderer_switch_resource_reset_commands() -> Vec<Command> {
    vec![
        Command::SetBanner(None),
        Command::SetCdTitle(None),
        Command::SetDensityGraph {
            slot: DensityGraphSlot::SelectMusicP1,
            chart_opt: None,
        },
        Command::SetDensityGraph {
            slot: DensityGraphSlot::SelectMusicP2,
            chart_opt: None,
        },
        Command::SetDynamicBackground(None),
    ]
}

#[inline(always)]
const fn runtime_backend_type(choice: RendererChoice) -> BackendType {
    match choice {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        RendererChoice::Vulkan => BackendType::Vulkan,
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        RendererChoice::VulkanPreview => BackendType::VulkanPreview,
        #[cfg(target_os = "macos")]
        RendererChoice::Metal => BackendType::Metal,
        #[cfg(target_os = "macos")]
        RendererChoice::MetalPreview => BackendType::MetalPreview,

        RendererChoice::OpenGl => BackendType::OpenGL,
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        RendererChoice::OpenGlPreview => BackendType::OpenGLPreview,
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        RendererChoice::DirectXPreview => BackendType::DirectXPreview,

        RendererChoice::Software => BackendType::Software,
    }
}

#[inline(always)]
const fn runtime_display_mode(choice: DisplayModeChoice) -> DisplayMode {
    match choice {
        DisplayModeChoice::Windowed => DisplayMode::Windowed,
        DisplayModeChoice::Fullscreen(FullscreenChoice::Exclusive) => {
            DisplayMode::Fullscreen(FullscreenType::Exclusive)
        }
        DisplayModeChoice::Fullscreen(FullscreenChoice::Borderless) => {
            DisplayMode::Fullscreen(FullscreenType::Borderless)
        }
    }
}

#[inline(always)]
const fn runtime_present_mode_policy(choice: PresentPolicyChoice) -> PresentModePolicy {
    match choice {
        PresentPolicyChoice::Mailbox => PresentModePolicy::Mailbox,
        PresentPolicyChoice::Immediate => PresentModePolicy::Immediate,
    }
}

#[inline(always)]
const fn theme_renderer_choice(backend: BackendType) -> RendererChoice {
    match backend {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::Vulkan => RendererChoice::Vulkan,
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::VulkanPreview => RendererChoice::VulkanPreview,
        #[cfg(target_os = "macos")]
        BackendType::Metal => RendererChoice::Metal,
        #[cfg(target_os = "macos")]
        BackendType::MetalPreview => RendererChoice::MetalPreview,

        BackendType::OpenGL => RendererChoice::OpenGl,
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::OpenGLPreview => RendererChoice::OpenGlPreview,
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::DirectXPreview => RendererChoice::DirectXPreview,

        BackendType::Software => RendererChoice::Software,
    }
}

#[inline(always)]
const fn theme_fullscreen_choice(fullscreen: FullscreenType) -> FullscreenChoice {
    match fullscreen {
        FullscreenType::Exclusive => FullscreenChoice::Exclusive,
        FullscreenType::Borderless => FullscreenChoice::Borderless,
    }
}

#[inline(always)]
const fn theme_display_mode(mode: DisplayMode) -> DisplayModeChoice {
    match mode {
        DisplayMode::Windowed => DisplayModeChoice::Windowed,
        DisplayMode::Fullscreen(fullscreen) => {
            DisplayModeChoice::Fullscreen(theme_fullscreen_choice(fullscreen))
        }
    }
}

#[inline(always)]
const fn theme_present_policy(policy: PresentModePolicy) -> PresentPolicyChoice {
    match policy {
        PresentModePolicy::Mailbox => PresentPolicyChoice::Mailbox,
        PresentModePolicy::Immediate => PresentPolicyChoice::Immediate,
    }
}

// Menu policy: Auto plus 1..=available CPUs, with the established 2..=32 limits.
fn build_software_thread_choices() -> Vec<u8> {
    let max_threads = std::thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(8)
        .clamp(2, 32);
    (0..=max_threads as u8).collect()
}

pub(super) fn options_graphics_view() -> GraphicsOptionsView {
    let cfg = config::runtime::get();
    GraphicsOptionsView {
        renderer: theme_renderer_choice(cfg.video_renderer),
        display_mode: theme_display_mode(cfg.display_mode()),
        fullscreen: theme_fullscreen_choice(cfg.fullscreen_type),
        monitor: cfg.display_monitor,
        width: cfg.display_width,
        height: cfg.display_height,
        refresh_rate_millihertz: cfg.refresh_rate_millihertz,
        aspect_ratio: cfg.display_aspect_ratio,
        max_fps: cfg.max_fps,
        vsync: cfg.vsync,
        present_policy: theme_present_policy(cfg.present_mode_policy),
        high_dpi: cfg.high_dpi,
        software_thread_choices: build_software_thread_choices(),
        software_threads: cfg.software_renderer_threads,
    }
}

fn theme_monitor_views(event_loop: &ActiveEventLoop) -> Vec<GraphicsMonitorView> {
    available_monitor_specs(event_loop)
        .into_iter()
        .map(|monitor| GraphicsMonitorView {
            name: monitor.name,
            modes: monitor
                .modes
                .into_iter()
                .map(|mode| GraphicsVideoModeView {
                    width: mode.width,
                    height: mode.height,
                    refresh_rate_millihertz: mode.refresh_rate_millihertz,
                })
                .collect(),
        })
        .collect()
}

impl App {
    pub(super) fn handle_graphics_change(
        &mut self,
        request: GraphicsRequest,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        let GraphicsRequest {
            renderer,
            display_mode,
            resolution,
            refresh_rate_millihertz,
            aspect_ratio,
            monitor,
            vsync,
            present_mode_policy,
            max_fps,
            high_dpi,
            software_threads,
        } = request;
        if let Some(software_threads) = software_threads {
            config::runtime_update::update_software_renderer_threads(software_threads);
            self.software_renderer_threads = software_threads;
        }
        let renderer = renderer.map(runtime_backend_type);
        let display_mode = display_mode.map(runtime_display_mode);
        let present_mode_policy = present_mode_policy.map(runtime_present_mode_policy);

        // Ensure options menu reflects current hardware state before processing changes.
        self.update_options_monitor_specs(event_loop);

        let applied = apply_graphics_runtime_settings(
            &mut self.state.shell,
            GraphicsRuntimeSettings {
                renderer,
                display_mode,
                resolution,
                refresh_rate_millihertz,
                aspect_ratio,
                monitor_requested: monitor.is_some(),
                vsync,
                present_mode_policy,
                max_fps,
                high_dpi,
            },
        );
        self.apply_graphics_runtime_updates(graphics_runtime_updates(&applied));

        let plan = graphics_change_plan(
            applied.request,
            self.graphics_change_context(event_loop, monitor),
        );

        match plan.window {
            GraphicsWindowPlan::Recreate {
                renderer,
                resolution,
                force_recreate,
                display,
            } => {
                if let Some(display) = display {
                    // Avoid touching the old window: create the replacement directly in
                    // the requested display mode and on the chosen monitor.
                    let display = apply_recreate_display_change(&mut self.state.shell, display);
                    self.apply_graphics_display_sync(recreate_display_sync(display));
                }
                self.switch_renderer(renderer, resolution, event_loop, force_recreate)?;
            }
            GraphicsWindowPlan::Reconfigure {
                display,
                resolution,
            } => {
                if let Some(display) = display {
                    self.apply_display_mode(display.mode, Some(display.monitor), event_loop)?;
                }
                if let Some((width, height)) = resolution {
                    self.apply_resolution(width, height, event_loop)?;
                }
            }
        }

        self.sync_fullscreen_mode();
        refresh_present_config(
            &mut self.backend,
            &self.state.shell,
            plan.refresh_present_config,
        );
        Ok(())
    }

    pub(super) fn init_graphics(
        &mut self,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        // Collect monitors and update options immediately so the initial menu state is correct.
        self.update_options_monitor_specs(event_loop);

        let runtime_config = config::runtime::get();
        let startup_config = renderer_startup_config(
            &mut self.state.shell,
            RendererStartupSettings {
                backend_type: self.backend_type,
                high_dpi: runtime_config.high_dpi,
                fallback_fullscreen_type: runtime_config.fullscreen_type,
                hide_cursor: runtime_config.hide_mouse_cursor,
                gfx_debug_enabled: self.gfx_debug_enabled,
                software_renderer_threads: self.software_renderer_threads,
            },
        );
        let mut manifest = ActiveTheme::asset_manifest();
        let supplemental = &self.theme_resources;
        if !supplemental.embedded_pngs.is_empty() {
            manifest.embedded_pngs = supplemental.embedded_pngs;
        }
        let mut startup = start_renderer_runtime(
            &mut self.state.shell,
            event_loop,
            startup_config,
            &mut self.asset_manager,
            &mut self.dynamic_media,
            manifest,
            Instant::now(),
        )?;
        if !supplemental.fonts.is_empty() {
            deadsync_assets::fonts::load_initial_fonts(
                &mut self.asset_manager,
                &mut startup.backend,
                supplemental.fonts,
            )?;
        }
        self.apply_graphics_display_sync(startup_display_sync(
            &self.state.shell,
            startup.fullscreen_type,
            startup.monitor_count,
        ));
        self.sync_fullscreen_mode();
        let window = startup.window;
        let backend = startup.backend;
        // Renderer reinit reloads font geometry and replaces the texture registry,
        // so discard cached layouts and their generation-bound page handles.
        self.ui_text_layout_cache.clear();
        self.gameplay_text_layout_cache.clear();

        window.set_visible(true);
        // Seed focus from the OS after mapping. Bare X11 has no window manager
        // to assign focus, so use the platform fallback there; managed desktops
        // still decide whether a background launch should remain unfocused.
        let focused_now = window.has_focus()
            || deadlib_window::window_focus::focus_unmanaged_startup_window(&window);
        self.apply_window_focus_change(focused_now, Instant::now(), Some(&window));
        self.request_redraw(&window, "init_graphics");

        self.window = Some(window);
        self.backend = Some(backend);
        info!("Starting event loop...");
        Ok(())
    }

    pub(super) fn switch_renderer(
        &mut self,
        target: BackendType,
        desired_size: Option<(u32, u32)>,
        event_loop: &ActiveEventLoop,
        force_recreate: bool,
    ) -> Result<(), Box<dyn Error>> {
        let Some(plan) = renderer_switch_plan(
            &self.state.shell,
            RendererSwitchRequest {
                current: self.backend_type,
                target,
                force_recreate,
            },
            config::runtime::get().high_dpi,
            desired_size,
        ) else {
            return Ok(());
        };

        let previous_backend = plan.previous;
        begin_renderer_switch(
            &mut self.state.shell,
            self.window.as_deref(),
            &mut self.backend,
            &mut self.asset_manager,
            &mut self.dynamic_media,
            plan.window_config,
            Instant::now(),
        );
        let begin = renderer_switch_begin_plan(&plan);
        if begin.clear_window {
            self.window = None;
        }
        if begin.clear_focus {
            // The window is gone; mark unfocused so the global raw-input backends
            // stop forwarding keystrokes during the tear-down/init gap. The new
            // window's focus will be seeded by `init_graphics` below.
            self.apply_window_focus_change(false, Instant::now(), None);
        }
        self.backend_type = begin.target;

        match self.init_graphics(event_loop) {
            Ok(()) => {
                let success = renderer_switch_success_plan(plan.target);
                if success.persist_renderer {
                    config::runtime_update::update_video_renderer(success.target);
                }
                if success.sync_options_renderer {
                    options::sync_video_renderer(
                        &mut self.state.screens.options_state,
                        theme_renderer_choice(success.target),
                    );
                }
                if success.clear_present_runtime {
                    deadlib_present::runtime::clear_all();
                }
                if success.reset_dynamic_assets {
                    self.run_commands(renderer_switch_resource_reset_commands(), event_loop);
                    select_music::trigger_immediate_refresh(
                        &mut self.state.screens.select_music_state,
                    );
                }
                if success.request_redraw
                    && let Some(window) = self.window.clone()
                {
                    self.request_redraw(&window, "switch_renderer");
                }
                info!("Switched renderer to {:?}", success.target);
                Ok(())
            }
            Err(error) => {
                error!("Failed to switch renderer to {:?}: {error}", plan.target);
                let failure = renderer_switch_failure_plan(previous_backend);
                self.backend_type = failure.previous;
                if let Err(restoration_err) = self.init_graphics(event_loop) {
                    error!(
                        "Failed to restore previous renderer {:?}: {restoration_err}",
                        failure.previous
                    );
                }
                if failure.sync_options_renderer {
                    options::sync_video_renderer(
                        &mut self.state.screens.options_state,
                        theme_renderer_choice(failure.previous),
                    );
                }
                if failure.restore_display {
                    let display = apply_renderer_switch_restore_display(
                        &mut self.state.shell,
                        event_loop,
                        config::runtime::get().fullscreen_type,
                    );
                    self.apply_graphics_display_sync(restore_display_sync(display));
                }
                if failure.persist_renderer {
                    config::runtime_update::update_video_renderer(failure.previous);
                }
                Err(error)
            }
        }
    }

    fn sync_fullscreen_mode(&mut self) {
        let Some(mode) = self.state.shell.fullscreen_state.current_mode() else {
            return;
        };
        if (mode.width, mode.height)
            != (
                self.state.shell.display_width,
                self.state.shell.display_height,
            )
        {
            self.state.shell.display_width = mode.width;
            self.state.shell.display_height = mode.height;
            config::runtime_update::update_display_resolution(mode.width, mode.height);
            options::sync_display_resolution(
                &mut self.state.screens.options_state,
                mode.width,
                mode.height,
            );
        }
        // Keep Default as a preference. An explicit request that fell back should
        // record the rate Windows actually accepted, as ITGmania does.
        if self.state.shell.refresh_rate_millihertz != 0
            && self.state.shell.refresh_rate_millihertz != mode.refresh_rate_millihertz
        {
            self.state.shell.refresh_rate_millihertz = mode.refresh_rate_millihertz;
            config::runtime_update::update_refresh_rate(mode.refresh_rate_millihertz);
            options::sync_refresh_rate(
                &mut self.state.screens.options_state,
                mode.refresh_rate_millihertz,
            );
        }
    }

    pub(super) fn sync_window_size(&mut self, size: PhysicalSize<u32>) {
        sync_renderer_window_size(
            &mut self.state.shell,
            self.window.as_deref(),
            &mut self.backend,
            self.backend_type,
            config::runtime::get().high_dpi,
            size,
        );
    }

    pub(super) fn apply_display_mode(
        &mut self,
        mode: DisplayMode,
        monitor_override: Option<usize>,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        let runtime_config = config::runtime::get();
        let result = apply_runtime_display_mode(
            &mut self.state.shell,
            self.window.as_deref(),
            &mut self.backend,
            event_loop,
            self.backend_type,
            runtime_config.high_dpi,
            mode,
            monitor_override,
            runtime_config.fullscreen_type,
        )?;
        self.apply_graphics_display_sync(runtime_display_mode_sync(
            mode,
            self.state.shell.display_monitor,
            &result,
        ));
        Ok(())
    }

    pub(super) fn apply_resolution(
        &mut self,
        width: u32,
        height: u32,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        apply_runtime_resolution(
            &mut self.state.shell,
            self.window.as_deref(),
            &mut self.backend,
            event_loop,
            self.backend_type,
            config::runtime::get().high_dpi,
            width,
            height,
        )?;
        Ok(())
    }

    pub(super) fn update_options_monitor_specs(&mut self, event_loop: &ActiveEventLoop) {
        options::update_monitor_specs(
            &mut self.state.screens.options_state,
            theme_monitor_views(event_loop),
        );
    }

    fn graphics_change_context(
        &self,
        event_loop: &ActiveEventLoop,
        monitor_override: Option<usize>,
    ) -> GraphicsChangeContext {
        graphics_change_context(
            &self.state.shell,
            self.backend_type,
            config::runtime::get().fullscreen_type,
            event_loop,
            monitor_override,
        )
    }

    fn apply_graphics_runtime_updates(&mut self, updates: Vec<RuntimeUpdate>) {
        for update in updates {
            match update {
                RuntimeUpdate::RefreshRate(rate) => {
                    config::runtime_update::update_refresh_rate(rate);
                    options::sync_refresh_rate(&mut self.state.screens.options_state, rate);
                }
                RuntimeUpdate::Vsync(vsync) => {
                    debug!("Graphics setting changed: vsync={vsync}");
                    config::runtime_update::update_vsync(vsync);
                    options::sync_vsync(&mut self.state.screens.options_state, vsync);
                }
                RuntimeUpdate::MaxFps(max_fps) => {
                    debug!("Graphics setting changed: max_fps={max_fps}");
                    config::runtime_update::update_max_fps(max_fps);
                    options::sync_max_fps(&mut self.state.screens.options_state, max_fps);
                }
                RuntimeUpdate::PresentModePolicy(policy) => {
                    debug!("Graphics setting changed: present_mode_policy={policy}");
                    config::runtime_update::update_present_mode_policy(policy);
                    options::sync_present_mode_policy(
                        &mut self.state.screens.options_state,
                        theme_present_policy(policy),
                    );
                }
                RuntimeUpdate::HighDpi(enabled) => {
                    debug!("Graphics setting changed: high_dpi={enabled}");
                    config::runtime_update::update_high_dpi(enabled);
                    options::sync_high_dpi(&mut self.state.screens.options_state, enabled);
                }
                RuntimeUpdate::AspectRatio(aspect_ratio) => {
                    debug!("Graphics setting changed: display_aspect_ratio={aspect_ratio}");
                    config::runtime_update::update_display_aspect_ratio(aspect_ratio);
                    apply_display_aspect_ratio(
                        &mut self.state.shell,
                        &mut self.backend,
                        aspect_ratio,
                    );
                    options::sync_display_aspect_ratio(
                        &mut self.state.screens.options_state,
                        aspect_ratio,
                    );
                }
                RuntimeUpdate::Resolution(w, h) => {
                    config::runtime_update::update_display_resolution(w, h);
                    options::sync_display_resolution(&mut self.state.screens.options_state, w, h);
                }
            }
        }
    }

    fn apply_graphics_display_sync(&mut self, sync: GraphicsDisplaySync) {
        if sync.persist_mode {
            config::runtime_update::update_display_mode(sync.mode);
        }
        if sync.persist_monitor {
            config::runtime_update::update_display_monitor(sync.monitor);
        }
        options::sync_display_mode(
            &mut self.state.screens.options_state,
            theme_display_mode(sync.mode),
            theme_fullscreen_choice(sync.fullscreen_type),
            sync.monitor,
            sync.monitor_count,
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_judgment_atlases_match_the_gameplay_frame_grids() {
        for flag in deadsync_config::theme::ThemeFlag::CHOICES {
            let mount = crate::theme_registry::mount(flag);
            let Some(hud) = mount.stage.gameplay_hud() else {
                continue;
            };
            let tap = hud.default_tap_atlas;
            let hold = hud.default_hold_atlas;
            for (key, [width, height], cols, rows) in [
                (
                    tap.key,
                    tap.frame_size,
                    tap.frame_cols as u32,
                    tap.frame_rows as u32,
                ),
                (hold.key, hold.frame_size, 1, 2),
            ] {
                let png = mount
                    .resources
                    .embedded_pngs
                    .iter()
                    .find(|png| png.key == key)
                    .unwrap();
                let atlas = image::load_from_memory_with_format(png.bytes, image::ImageFormat::Png)
                    .expect("embedded judgment atlas decodes")
                    .into_rgba8();
                let cell_width = (2.0 * width) as u32;
                let cell_height = (2.0 * height) as u32;
                assert_eq!(atlas.dimensions(), (cell_width * cols, cell_height * rows));
                for row in 0..rows {
                    for col in 0..cols {
                        let x = col * cell_width;
                        let y = row * cell_height;
                        assert!((y..y + cell_height).any(|y| {
                            (x..x + cell_width).any(|x| atlas.get_pixel(x, y)[3] != 0)
                        }));
                    }
                }
            }
        }
    }

    #[test]
    fn software_thread_choices_include_auto_and_available_range() {
        let choices = super::build_software_thread_choices();
        assert_eq!(choices.first().copied(), Some(0));
        assert!(choices.len() >= 3);
        assert!(choices.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(choices.len() <= 33);
    }

    use super::*;

    #[test]
    fn renderer_switch_resource_reset_commands_cover_dynamic_media() {
        assert!(matches!(
            renderer_switch_resource_reset_commands().as_slice(),
            [
                Command::SetBanner(None),
                Command::SetCdTitle(None),
                Command::SetDensityGraph {
                    slot: DensityGraphSlot::SelectMusicP1,
                    chart_opt: None,
                },
                Command::SetDensityGraph {
                    slot: DensityGraphSlot::SelectMusicP2,
                    chart_opt: None,
                },
                Command::SetDynamicBackground(None),
            ]
        ));
    }

    #[test]
    fn neutral_graphics_choices_map_to_runtime_types() {
        for &choice in RendererChoice::ALL {
            assert_eq!(theme_renderer_choice(runtime_backend_type(choice)), choice);
        }
        assert_eq!(
            runtime_backend_type(RendererChoice::OpenGl),
            BackendType::OpenGL
        );
        assert_eq!(
            runtime_display_mode(DisplayModeChoice::Windowed),
            DisplayMode::Windowed
        );
        assert_eq!(
            runtime_display_mode(DisplayModeChoice::Fullscreen(FullscreenChoice::Borderless)),
            DisplayMode::Fullscreen(FullscreenType::Borderless)
        );
        assert_eq!(
            runtime_present_mode_policy(PresentPolicyChoice::Immediate),
            PresentModePolicy::Immediate
        );
    }
}
