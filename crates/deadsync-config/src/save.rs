use crate::app_config::Config;
use crate::audio::{
    AudioDeviceOptions, AudioOptions, push_audio_device_option_lines,
    push_audio_music_option_lines, push_audio_playback_prefix_lines, push_audio_tail_option_lines,
    push_audio_write_current_screen_option_lines,
};
use crate::cache::push_never_cache_list_option_line;
use crate::coin::push_coin_option_lines;
use crate::folders::{AdditionalSongFolder, push_additional_song_folder_option_lines};
use crate::machine::push_default_noteskin_option_line;
use crate::null_or_die::{NullOrDieOptions, push_null_or_die_option_lines};
use crate::options::{
    DisplayOptions, RuntimeIoOptions, RuntimeOptions, SelectMusicOptions, SelectMusicSaveOptions,
    StatsOverlayOptions, SystemInputHardwareOptions, SystemOptions,
    push_display_frame_timing_option_lines, push_display_fullscreen_option_lines,
    push_display_monitor_option_lines, push_display_size_option_lines,
    push_display_video_tail_option_lines, push_gameplay_bg_color_option_line,
    push_runtime_audio_backend_option_lines, push_runtime_cache_option_lines,
    push_runtime_fastload_option_lines, push_runtime_input_debounce_option_lines,
    push_runtime_lights_driver_option_lines, push_runtime_lights_option_lines,
    push_runtime_lights_port_option_lines, push_runtime_menu_option_lines,
    push_runtime_navigation_option_lines, push_runtime_song_deletion_option_line,
    push_runtime_worker_theme_option_lines, push_select_music_option_lines,
    push_stats_overlay_option_lines, push_system_banner_cache_option_lines,
    push_system_cdtitle_center_option_lines, push_system_course_option_lines,
    push_system_diagnostics_option_lines, push_system_download_option_lines,
    push_system_gameplay_option_lines, push_system_input_hardware_option_lines,
    push_system_mine_hit_sound_option_lines, push_system_online_option_lines,
    push_system_translation_option_lines,
};
use crate::pad_order::push_pad_order_option_lines;
use crate::runtime_state::{RuntimeStateIdTokens, push_runtime_state_id_option_lines};
use crate::theme::{
    MachineFlowOptions, ThemePresentationOptions, ThemeShortcutTokens, push_theme_option_lines,
};
use crate::writer::push_section;
use deadsync_input::{Keymap, keycode_to_token};
use std::fmt::Display;

pub struct SavedOptionSection<'a, P> {
    pub audio: AudioOptions,
    pub audio_device: AudioDeviceOptions<'a>,
    pub additional_song_folders: &'a [AdditionalSongFolder],
    pub never_cache_list: &'a [String],
    pub system: SystemOptions,
    pub input_hardware: SystemInputHardwareOptions<'a>,
    pub display: DisplayOptions<'a>,
    pub runtime_io: RuntimeIoOptions<'a>,
    pub runtime: RuntimeOptions,
    pub stats_overlay: StatsOverlayOptions<'a>,
    pub select_music: SelectMusicSaveOptions,
    pub null_or_die: NullOrDieOptions,
    pub gameplay_bg_color: &'a str,
    pub default_noteskin: &'a str,
    pub runtime_state_ids: RuntimeStateIdTokens<'a>,
    pub pad_order_lines: P,
}

pub struct DefaultOptionSection<'a, P> {
    pub audio: AudioOptions,
    pub audio_device: AudioDeviceOptions<'a>,
    pub additional_song_folders: &'a [AdditionalSongFolder],
    pub never_cache_list: &'a [String],
    pub system: SystemOptions,
    pub input_hardware: SystemInputHardwareOptions<'a>,
    pub display: DisplayOptions<'a>,
    pub runtime_io: RuntimeIoOptions<'a>,
    pub runtime: RuntimeOptions,
    pub stats_overlay: StatsOverlayOptions<'a>,
    pub select_music: SelectMusicSaveOptions,
    pub gameplay_bg_color: &'a str,
    pub default_noteskin: &'a str,
    pub runtime_state_ids: RuntimeStateIdTokens<'a>,
    pub pad_order_lines: P,
}

pub struct ThemeSection<'a> {
    pub presentation: ThemePresentationOptions,
    pub machine: MachineFlowOptions,
    pub shortcuts: ThemeShortcutTokens<'a>,
    pub null_or_die: Option<NullOrDieOptions>,
}

pub struct SavedConfigFile<'a, P, K> {
    pub options: SavedOptionSection<'a, P>,
    pub keymap: K,
    pub theme: ThemeSection<'a>,
}

pub struct DefaultConfigFile<'a, P, K> {
    pub options: DefaultOptionSection<'a, P>,
    pub keymap: K,
    pub theme: ThemeSection<'a>,
}

pub fn build_saved_config_file<P, V, K>(
    file: SavedConfigFile<'_, P, K>,
    push_keymap: impl FnOnce(&mut String, K),
) -> String
where
    P: IntoIterator<Item = (&'static str, V)>,
    V: Display,
{
    let mut content = String::with_capacity(4096);
    push_saved_option_section(&mut content, file.options);
    push_keymap(&mut content, file.keymap);
    push_theme_section(&mut content, file.theme);
    content
}

pub fn build_default_config_file<P, V, K>(
    file: DefaultConfigFile<'_, P, K>,
    push_keymap: impl FnOnce(&mut String, K),
) -> String
where
    P: IntoIterator<Item = (&'static str, V)>,
    V: Display,
{
    let mut content = String::with_capacity(4096);
    push_default_option_section(&mut content, file.options);
    push_keymap(&mut content, file.keymap);
    push_theme_section(&mut content, file.theme);
    content
}

pub fn push_saved_option_section<P, V>(content: &mut String, options: SavedOptionSection<'_, P>)
where
    P: IntoIterator<Item = (&'static str, V)>,
    V: Display,
{
    push_section(content, "[Options]");
    push_coin_option_lines(content, options.system.coin);
    push_audio_device_option_lines(content, options.audio_device);
    push_additional_song_folder_option_lines(content, options.additional_song_folders);
    push_system_download_option_lines(content, options.system);
    push_system_gameplay_option_lines(content, options.system);
    push_gameplay_bg_color_option_line(content, options.gameplay_bg_color);
    push_system_banner_cache_option_lines(content, options.system);
    push_runtime_cache_option_lines(content, options.runtime);
    push_runtime_song_deletion_option_line(content, options.runtime);
    push_never_cache_list_option_line(content, options.never_cache_list);
    push_system_cdtitle_center_option_lines(content, options.system);
    push_system_course_option_lines(content, options.system);
    push_null_or_die_option_lines(content, options.null_or_die);
    push_default_noteskin_option_line(content, options.default_noteskin);
    push_display_size_option_lines(content, options.display);
    push_system_online_option_lines(content, options.system);
    push_runtime_fastload_option_lines(content, options.runtime);
    push_display_fullscreen_option_lines(content, options.display);
    push_system_input_hardware_option_lines(content, options.input_hardware);
    push_runtime_state_id_option_lines(content, options.runtime_state_ids);
    push_pad_order_option_lines(content, options.pad_order_lines);
    push_system_diagnostics_option_lines(content, options.system);
    push_runtime_audio_backend_option_lines(content, options.runtime_io);
    push_display_frame_timing_option_lines(content, options.display);
    push_audio_playback_prefix_lines(content, options.audio);
    push_system_mine_hit_sound_option_lines(content, options.system);
    push_audio_music_option_lines(content, options.audio);
    push_select_music_option_lines(content, options.select_music);
    push_stats_overlay_option_lines(content, options.stats_overlay);
    push_runtime_input_debounce_option_lines(content, options.runtime_io);
    push_runtime_navigation_option_lines(content, options.runtime);
    push_runtime_lights_driver_option_lines(content, options.runtime_io);
    push_runtime_lights_option_lines(content, options.runtime);
    push_runtime_lights_port_option_lines(content, options.runtime_io);
    push_runtime_menu_option_lines(content, options.runtime);
    push_display_monitor_option_lines(content, options.display);
    push_runtime_worker_theme_option_lines(content, options.runtime);
    push_audio_tail_option_lines(content, options.audio);
    push_system_translation_option_lines(content, options.system);
    push_display_video_tail_option_lines(content, options.display);
    push_audio_write_current_screen_option_lines(content, options.audio);
    content.push('\n');
}

pub fn push_default_option_section<P, V>(content: &mut String, options: DefaultOptionSection<'_, P>)
where
    P: IntoIterator<Item = (&'static str, V)>,
    V: Display,
{
    push_section(content, "[Options]");
    push_coin_option_lines(content, options.system.coin);
    push_audio_device_option_lines(content, options.audio_device);
    push_additional_song_folder_option_lines(content, options.additional_song_folders);
    push_system_download_option_lines(content, options.system);
    push_system_gameplay_option_lines(content, options.system);
    push_gameplay_bg_color_option_line(content, options.gameplay_bg_color);
    push_system_banner_cache_option_lines(content, options.system);
    push_runtime_cache_option_lines(content, options.runtime);
    push_runtime_song_deletion_option_line(content, options.runtime);
    push_never_cache_list_option_line(content, options.never_cache_list);
    push_system_cdtitle_center_option_lines(content, options.system);
    push_system_course_option_lines(content, options.system);
    push_default_noteskin_option_line(content, options.default_noteskin);
    push_display_size_option_lines(content, options.display);
    push_display_monitor_option_lines(content, options.display);
    push_system_online_option_lines(content, options.system);
    push_runtime_fastload_option_lines(content, options.runtime);
    push_display_fullscreen_option_lines(content, options.display);
    push_system_input_hardware_option_lines(content, options.input_hardware);
    push_runtime_state_id_option_lines(content, options.runtime_state_ids);
    push_pad_order_option_lines(content, options.pad_order_lines);
    push_system_diagnostics_option_lines(content, options.system);
    push_runtime_audio_backend_option_lines(content, options.runtime_io);
    push_display_frame_timing_option_lines(content, options.display);
    push_audio_playback_prefix_lines(content, options.audio);
    push_system_mine_hit_sound_option_lines(content, options.system);
    push_audio_music_option_lines(content, options.audio);
    push_select_music_option_lines(content, options.select_music);
    push_stats_overlay_option_lines(content, options.stats_overlay);
    push_runtime_input_debounce_option_lines(content, options.runtime_io);
    push_runtime_navigation_option_lines(content, options.runtime);
    push_runtime_lights_driver_option_lines(content, options.runtime_io);
    push_runtime_lights_option_lines(content, options.runtime);
    push_runtime_lights_port_option_lines(content, options.runtime_io);
    push_runtime_menu_option_lines(content, options.runtime);
    push_runtime_worker_theme_option_lines(content, options.runtime);
    push_audio_tail_option_lines(content, options.audio);
    push_system_translation_option_lines(content, options.system);
    push_display_video_tail_option_lines(content, options.display);
    push_audio_write_current_screen_option_lines(content, options.audio);
    content.push('\n');
}

pub fn push_theme_section(content: &mut String, section: ThemeSection<'_>) {
    push_section(content, "[Theme]");
    push_theme_option_lines(
        content,
        section.presentation,
        section.machine,
        section.shortcuts,
    );
    if let Some(null_or_die) = section.null_or_die {
        push_null_or_die_option_lines(content, null_or_die);
    }
    content.push('\n');
}

pub fn build_saved_app_config_file(
    cfg: &Config,
    keymap: &Keymap,
    machine_default_noteskin: &str,
    additional_song_folders: &[AdditionalSongFolder],
    never_cache_list: &[String],
    smx_p1_serial: &str,
    smx_p2_serial: &str,
    default_profile_p1: &str,
    default_profile_p2: &str,
) -> String {
    let gameplay_bg_color = cfg.gameplay_bg_color.to_hex();
    let video_renderer = cfg.video_renderer.to_string();
    let practice = keycode_to_token(cfg.music_select_shortcut_practice);
    let song_search = keycode_to_token(cfg.music_select_shortcut_song_search);
    let load_songs = keycode_to_token(cfg.music_select_shortcut_load_songs);
    let test_input = keycode_to_token(cfg.music_select_shortcut_test_input);

    let mut content = build_saved_config_file(
        SavedConfigFile {
            options: SavedOptionSection {
                audio: audio_options(cfg),
                audio_device: audio_device_options(cfg, cfg.audio_output_mode.as_str()),
                additional_song_folders,
                never_cache_list,
                system: system_options(cfg),
                input_hardware: system_input_hardware_options(cfg, true),
                display: display_options(
                    cfg,
                    cfg.present_mode_policy.as_str(),
                    video_renderer.as_str(),
                ),
                runtime_io: runtime_io_options(
                    cfg,
                    cfg.linux_audio_backend.as_str(),
                    cfg.lights_driver.as_str(),
                    cfg.lights_gameplay_pad_lights.as_str(),
                    cfg.lights_com_port.as_str(),
                ),
                runtime: runtime_options(cfg),
                stats_overlay: stats_overlay_options(
                    cfg,
                    Some(cfg.frame_stats_overlay_anchor),
                    Some(cfg.frame_stats_overlay_style),
                ),
                select_music: select_music_save_options(cfg),
                null_or_die: null_or_die_options(cfg),
                gameplay_bg_color: gameplay_bg_color.as_str(),
                default_noteskin: machine_default_noteskin,
                runtime_state_ids: runtime_state_ids(
                    smx_p1_serial,
                    smx_p2_serial,
                    default_profile_p1,
                    default_profile_p2,
                ),
                pad_order_lines: crate::pad_order::pad_order_ini_lines(),
            },
            keymap,
            theme: ThemeSection {
                presentation: theme_presentation_options(cfg),
                machine: machine_flow_options(cfg),
                shortcuts: theme_shortcut_tokens(
                    practice.as_str(),
                    song_search.as_str(),
                    load_songs.as_str(),
                    test_input.as_str(),
                ),
                null_or_die: None,
            },
        },
        deadsync_input::write_keymap_ini_section,
    );
    crate::streaming::push_options(&mut content, cfg.twitch);
    content
}

#[must_use]
pub fn build_default_app_config_file() -> String {
    let default = Config::default();
    let gameplay_bg_color = default.gameplay_bg_color.to_hex();
    let video_renderer = default.video_renderer.to_string();
    let practice = keycode_to_token(default.music_select_shortcut_practice);
    let song_search = keycode_to_token(default.music_select_shortcut_song_search);
    let load_songs = keycode_to_token(default.music_select_shortcut_load_songs);
    let test_input = keycode_to_token(default.music_select_shortcut_test_input);

    let mut content = build_default_config_file(
        DefaultConfigFile {
            options: DefaultOptionSection {
                audio: audio_options(&default),
                audio_device: audio_device_options(&default, "Auto"),
                additional_song_folders: &[],
                never_cache_list: &[],
                system: system_options(&default),
                input_hardware: system_input_hardware_options(&default, false),
                display: display_options(
                    &default,
                    default.present_mode_policy.as_str(),
                    video_renderer.as_str(),
                ),
                runtime_io: runtime_io_options(
                    &default,
                    default.linux_audio_backend.as_str(),
                    default.lights_driver.as_str(),
                    default.lights_gameplay_pad_lights.as_str(),
                    default.lights_com_port.as_str(),
                ),
                runtime: runtime_options(&default),
                stats_overlay: stats_overlay_options(&default, None, None),
                select_music: select_music_save_options(&default),
                gameplay_bg_color: gameplay_bg_color.as_str(),
                default_noteskin: crate::machine::DEFAULT_MACHINE_NOTESKIN,
                runtime_state_ids: runtime_state_ids("", "", "", ""),
                pad_order_lines: crate::pad_order::DEFAULT_PAD_ORDER_INI_LINES,
            },
            keymap: (),
            theme: ThemeSection {
                presentation: theme_presentation_options(&default),
                machine: machine_flow_options(&default),
                shortcuts: theme_shortcut_tokens(
                    practice.as_str(),
                    song_search.as_str(),
                    load_songs.as_str(),
                    test_input.as_str(),
                ),
                null_or_die: Some(null_or_die_options(&default)),
            },
        },
        |content, ()| deadsync_input::write_default_keymap_ini_section(content),
    );
    crate::streaming::push_options(&mut content, default.twitch);
    content
}

const fn runtime_state_ids<'a>(
    smx_p1_serial: &'a str,
    smx_p2_serial: &'a str,
    default_profile_p1: &'a str,
    default_profile_p2: &'a str,
) -> RuntimeStateIdTokens<'a> {
    RuntimeStateIdTokens {
        smx_p1_serial,
        smx_p2_serial,
        default_profile_p1,
        default_profile_p2,
    }
}

const fn audio_options(cfg: &Config) -> AudioOptions {
    AudioOptions {
        visual_delay_seconds: cfg.visual_delay_seconds,
        note_scroll_clock: cfg.note_scroll_clock,
        master_volume: cfg.master_volume,
        menu_music: cfg.menu_music,
        custom_sounds_enabled: cfg.custom_sounds_enabled,
        music_volume: cfg.music_volume,
        music_wheel_switch_speed: cfg.music_wheel_switch_speed,
        sfx_volume: cfg.sfx_volume,
        assist_tick_volume: cfg.assist_tick_volume,
        output_device_index: cfg.audio_output_device_index,
        sample_rate_hz: cfg.audio_sample_rate_hz,
        rate_mod_preserves_pitch: cfg.rate_mod_preserves_pitch,
        enable_replaygain: cfg.enable_replaygain,
        write_current_screen: cfg.write_current_screen,
        tab_acceleration: cfg.tab_acceleration,
    }
}

const fn audio_device_options<'a>(cfg: &Config, output_mode: &'a str) -> AudioDeviceOptions<'a> {
    AudioDeviceOptions {
        output_device_index: cfg.audio_output_device_index,
        output_mode,
        sample_rate_hz: cfg.audio_sample_rate_hz,
    }
}

const fn display_options<'a>(
    cfg: &Config,
    present_mode_policy: &'a str,
    video_renderer: &'a str,
) -> DisplayOptions<'a> {
    DisplayOptions {
        width: cfg.display_width,
        height: cfg.display_height,
        refresh_rate_millihertz: cfg.refresh_rate_millihertz,
        aspect_ratio: cfg.display_aspect_ratio,
        monitor: cfg.display_monitor,
        fullscreen_type: cfg.fullscreen_type.as_str(),
        max_fps: cfg.max_fps,
        present_mode_policy,
        video_renderer,
        vsync: cfg.vsync,
        windowed: cfg.windowed,
    }
}

const fn runtime_io_options<'a>(
    cfg: &'a Config,
    linux_audio_backend: &'a str,
    lights_driver: &'a str,
    gameplay_pad_lights: &'a str,
    lights_com_port: &'a str,
) -> RuntimeIoOptions<'a> {
    RuntimeIoOptions {
        linux_audio_backend,
        input_debounce_seconds: cfg.input_debounce_seconds,
        lights_driver,
        gameplay_pad_lights,
        lights_com_port,
    }
}

const fn system_options(cfg: &Config) -> SystemOptions {
    SystemOptions {
        coin: cfg.coin,
        game_flag: cfg.game_flag,
        auto_download_unlocks: cfg.auto_download_unlocks,
        auto_populate_gs_scores: cfg.auto_populate_gs_scores,
        updater_install_enabled: cfg.updater_install_enabled,
        enable_groovestats: cfg.enable_groovestats,
        show_srpg_shop: cfg.show_srpg_shop,
        srpg_shop_folder: cfg.srpg_shop_folder,
        enable_arrowcloud: cfg.enable_arrowcloud,
        enable_golf: cfg.enable_golf,
        enable_boogiestats: cfg.enable_boogiestats,
        groovestats_scorebox_itg: cfg.groovestats_scorebox_itg,
        groovestats_scorebox_ex: cfg.groovestats_scorebox_ex,
        groovestats_scorebox_events: cfg.groovestats_scorebox_events,
        arrowcloud_regular_boards: cfg.arrowcloud_regular_boards,
        arrowcloud_event_boards: cfg.arrowcloud_event_boards,
        submit_arrowcloud_fails: cfg.submit_arrowcloud_fails,
        show_arrowcloud_result_dialogs: cfg.show_arrowcloud_result_dialogs,
        arrowcloud_qr_login_when: cfg.arrowcloud_qr_login_when,
        groovestats_qr_login_when: cfg.groovestats_qr_login_when,
        separate_unlocks_by_player: cfg.separate_unlocks_by_player,
        share_rips: cfg.share_rips,
        mine_hit_sound: cfg.mine_hit_sound,
        show_stats_mode: cfg.show_stats_mode,
        frame_stats_overlay_anchor: cfg.frame_stats_overlay_anchor,
        frame_stats_overlay_style: cfg.frame_stats_overlay_style,
        translated_titles: cfg.translated_titles,
        bg_brightness: cfg.bg_brightness,
        song_lua_mode: cfg.song_lua_mode,
        fast_note_rendering: cfg.fast_note_rendering,
        center_1player_notefield: cfg.center_1player_notefield,
        center_image_translate_x: cfg.center_image_translate_x,
        center_image_translate_y: cfg.center_image_translate_y,
        center_image_add_width: cfg.center_image_add_width,
        center_image_add_height: cfg.center_image_add_height,
        autosubmit_course_scores_individually: cfg.autosubmit_course_scores_individually,
        autosubmit_course_post_fail_passes: cfg.autosubmit_course_post_fail_passes,
        show_course_individual_scores: cfg.show_course_individual_scores,
        show_most_played_courses: cfg.show_most_played_courses,
        show_random_courses: cfg.show_random_courses,
        default_fail_type: cfg.default_fail_type,
        banner_cache: cfg.banner_cache,
        cdtitle_cache: cfg.cdtitle_cache,
        high_dpi: cfg.high_dpi,
        hide_mouse_cursor: cfg.hide_mouse_cursor,
        allow_shutdown_host: cfg.allow_shutdown_host,
        show_local_ip: cfg.show_local_ip,
        smx_input: cfg.smx_input,
        smx_manages_pad_config: cfg.smx_manages_pad_config,
        smx_panel_lights: cfg.smx_panel_lights,
        smx_idle_lights_black: cfg.smx_idle_lights_black,
        smx_underglow_theme: cfg.smx_underglow_theme,
        smx_underglow_grb: cfg.smx_underglow_grb,
        smx_pad_gifs_pack: cfg.smx_pad_gifs_pack,
        smx_judge_gifs_pack: cfg.smx_judge_gifs_pack,
        gfx_debug: cfg.gfx_debug,
        global_offset_seconds: cfg.global_offset_seconds,
        pad_stick_seconds: cfg.pad_stick_seconds,
        language_flag: cfg.language_flag,
        log_level: cfg.log_level,
        log_to_file: cfg.log_to_file,
        show_console: cfg.show_console,
    }
}

fn system_input_hardware_options(
    cfg: &Config,
    include_underglow_theme: bool,
) -> SystemInputHardwareOptions<'_> {
    SystemInputHardwareOptions {
        system: system_options(cfg),
        gamepad_backend: cfg.windows_gamepad_backend.as_str(),
        smx_default_pad_config: cfg.smx_default_pad_config.as_str(),
        smx_default_light_brightness: cfg.smx_default_light_brightness,
        smx_underglow_theme: include_underglow_theme.then_some(cfg.smx_underglow_theme),
        smx_underglow_grb: include_underglow_theme.then_some(cfg.smx_underglow_grb),
    }
}

const fn runtime_options(cfg: &Config) -> RuntimeOptions {
    RuntimeOptions {
        fastload: cfg.fastload,
        cachesongs: cfg.cachesongs,
        allow_song_deletion: cfg.allow_song_deletion,
        song_parsing_threads: cfg.song_parsing_threads,
        smooth_histogram: cfg.smooth_histogram,
        shade_scatterplot_judgments: cfg.shade_scatterplot_judgments,
        axis_fix: cfg.axis_fix,
        arcade_options_navigation: cfg.arcade_options_navigation,
        delayed_back: cfg.delayed_back,
        three_key_navigation: cfg.three_key_navigation,
        use_fsrs: cfg.use_fsrs,
        snek_sensor_debugging: cfg.snek_sensor_debugging,
        pac_drive_light_ordering: cfg.pac_drive_light_ordering,
        lights_simplify_bass: cfg.lights_simplify_bass,
        only_dedicated_menu_buttons: cfg.only_dedicated_menu_buttons,
        theme_flag: cfg.theme_flag,
        software_renderer_threads: cfg.software_renderer_threads,
    }
}

const fn stats_overlay_options<'a>(
    cfg: &Config,
    frame_stats_overlay_anchor: Option<&'a str>,
    frame_stats_overlay_style: Option<&'a str>,
) -> StatsOverlayOptions<'a> {
    StatsOverlayOptions {
        show_stats_mode: cfg.show_stats_mode,
        frame_stats_overlay_anchor,
        frame_stats_overlay_style,
        smooth_histogram: cfg.smooth_histogram,
        shade_scatterplot_judgments: cfg.shade_scatterplot_judgments,
    }
}

const fn theme_presentation_options(cfg: &Config) -> ThemePresentationOptions {
    ThemePresentationOptions {
        theme_color: cfg.theme_color,
        show_select_music_gameplay_timer: cfg.show_select_music_gameplay_timer,
        keyboard_features: cfg.keyboard_features,
        visual_style: cfg.visual_style,
        srpg_variant: cfg.srpg_variant,
        show_video_backgrounds: cfg.show_video_backgrounds,
        random_background_mode: cfg.random_background_mode,
        zmod_rating_box_text: cfg.zmod_rating_box_text,
        show_bpm_decimal: cfg.show_bpm_decimal,
        gameplay_bpm_position: cfg.gameplay_bpm_position,
        gameplay_banner_mode: cfg.gameplay_banner_mode,
        tournament: cfg.tournament,
    }
}

const fn machine_flow_options(cfg: &Config) -> MachineFlowOptions {
    MachineFlowOptions {
        machine_show_eval_summary: cfg.machine_show_eval_summary,
        machine_easter_eggs: cfg.machine_easter_eggs,
        christmas_mode: cfg.christmas_mode,
        machine_nice_sound: cfg.machine_nice_sound,
        machine_show_name_entry: cfg.machine_show_name_entry,
        machine_show_gameover: cfg.machine_show_gameover,
        machine_show_select_profile: cfg.machine_show_select_profile,
        allow_switch_profile_in_menu: cfg.allow_switch_profile_in_menu,
        machine_show_select_color: cfg.machine_show_select_color,
        machine_show_select_style: cfg.machine_show_select_style,
        machine_show_select_play_mode: cfg.machine_show_select_play_mode,
        machine_enable_replays: cfg.machine_enable_replays,
        machine_enable_heart_rate_monitors: cfg.machine_enable_heart_rate_monitors,
        machine_allow_per_player_global_offsets: cfg.machine_allow_per_player_global_offsets,
        machine_pack_ini_offsets: cfg.machine_pack_ini_offsets,
        machine_default_sync_offset: cfg.machine_default_sync_offset,
        machine_preferred_style: cfg.machine_preferred_style,
        machine_preferred_play_mode: cfg.machine_preferred_play_mode,
        machine_font: cfg.machine_font,
        machine_bar_color: cfg.machine_bar_color,
        machine_evaluation_style: cfg.machine_evaluation_style,
    }
}

const fn null_or_die_options(cfg: &Config) -> NullOrDieOptions {
    NullOrDieOptions {
        sync_graph: cfg.null_or_die_sync_graph,
        graph_orientation: cfg.null_or_die_graph_orientation,
        graph_origin: cfg.null_or_die_graph_origin,
        confidence_percent: cfg.null_or_die_confidence_percent,
        cache_results: cfg.null_or_die_cache_results,
        pack_sync_threads: cfg.null_or_die_pack_sync_threads,
        fingerprint_ms: cfg.null_or_die_fingerprint_ms,
        window_ms: cfg.null_or_die_window_ms,
        step_ms: cfg.null_or_die_step_ms,
        magic_offset_ms: cfg.null_or_die_magic_offset_ms,
        kernel_target: cfg.null_or_die_kernel_target,
        kernel_type: cfg.null_or_die_kernel_type,
        full_spectrogram: cfg.null_or_die_full_spectrogram,
    }
}

const fn select_music_options(cfg: &Config) -> SelectMusicOptions {
    SelectMusicOptions {
        breakdown_style: cfg.select_music_breakdown_style,
        show_banners: cfg.show_select_music_banners,
        show_version_overlay: cfg.show_version_overlay,
        version_overlay_side: cfg.version_overlay_side,
        show_video_banners: cfg.show_select_music_video_banners,
        show_breakdown: cfg.show_select_music_breakdown,
        show_stage_display: cfg.show_select_music_stage_display,
        show_cdtitles: cfg.show_select_music_cdtitles,
        show_wheel_grades: cfg.show_music_wheel_grades,
        show_wheel_lamps: cfg.show_music_wheel_lamps,
        default_sort: cfg.select_music_default_sort,
        last_sort: cfg.select_music_last_sort,
        series_source: cfg.select_music_series_source,
        hide_inactive_series: cfg.hide_inactive_series,
        itl_rank_mode: cfg.select_music_itl_rank_mode,
        wheel_score_mode: cfg.select_music_wheel_score_mode,
        wheel_score_type: cfg.select_music_wheel_score_type,
        wheel_show_fails: cfg.select_music_wheel_show_fails,
        wheel_itl_points: cfg.select_music_wheel_itl_points,
        wheel_style: cfg.select_music_wheel_style,
        difficulty_color_scheme: cfg.difficulty_color_scheme,
        song_select_bg_mode: cfg.select_music_song_select_bg_mode,
        new_pack_mode: cfg.select_music_new_pack_mode,
        show_folder_stats: cfg.show_select_music_folder_stats,
        show_previews: cfg.show_select_music_previews,
        show_preview_marker: cfg.show_select_music_preview_marker,
        preview_loop: cfg.select_music_preview_loop,
        preview_starts_immediately: cfg.select_music_preview_starts_immediately,
        pattern_info_mode: cfg.select_music_pattern_info_mode,
        step_artist_box_mode: cfg.select_music_step_artist_box_mode,
        show_scorebox: cfg.show_select_music_scorebox,
        scorebox_placement: cfg.select_music_scorebox_placement,
        scorebox_events_first: cfg.select_music_scorebox_events_first,
        show_golf_pars: cfg.select_music_show_golf_pars,
        chart_info_peak_nps: cfg.select_music_chart_info_peak_nps,
        chart_info_effective_bpm: cfg.select_music_chart_info_effective_bpm,
        chart_info_matrix_rating: cfg.select_music_chart_info_matrix_rating,
        auto_screenshot_eval: cfg.auto_screenshot_eval,
    }
}

const fn select_music_save_options(cfg: &Config) -> SelectMusicSaveOptions {
    SelectMusicSaveOptions {
        select_music: select_music_options(cfg),
        separate_unlocks_by_player: cfg.separate_unlocks_by_player,
    }
}

const fn theme_shortcut_tokens<'a>(
    practice: &'a str,
    song_search: &'a str,
    load_songs: &'a str,
    test_input: &'a str,
) -> ThemeShortcutTokens<'a> {
    ThemeShortcutTokens {
        practice,
        song_search,
        load_songs,
        test_input,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ini::SimpleIni;
    use deadlib_render_core::BackendType;

    #[test]
    fn snek_sensor_debugging_preference_defaults_on_and_round_trips() {
        let mut ini = SimpleIni::new();
        ini.load_str(&build_default_app_config_file());
        assert_eq!(ini.get("Options", "SnekSensorDebugging"), Some("1"));

        let mut ini = SimpleIni::new();
        ini.load_str("[Options]\nSnekSensorDebugging=0\n");
        let cfg = crate::load::load_app_config(&ini, Config::default());
        assert!(!cfg.snek_sensor_debugging);

        let saved = build_saved_app_config_file(
            &cfg,
            &Keymap::default(),
            "",
            &[],
            &[],
            "",
            "",
            "",
            "",
        );
        let mut reloaded = SimpleIni::new();
        reloaded.load_str(&saved);
        assert_eq!(reloaded.get("Options", "SnekSensorDebugging"), Some("0"));
        assert!(!crate::load::load_app_config(&reloaded, Config::default()).snek_sensor_debugging);
    }

    #[test]
    fn pad_stick_defaults_zero_and_preserves_float_seconds_on_round_trip() {
        assert_eq!(Config::default().pad_stick_seconds, 0.0);
        let mut ini = SimpleIni::new();
        ini.load_str(&build_default_app_config_file());
        assert_eq!(ini.get("Options", "PadStickSeconds"), Some("0"));

        for (value, expected) in [
            ("", 0.0_f32),
            ("PadStickSeconds=invalid", 0.0),
            ("PadStickSeconds=NaN", 0.0),
            ("PadStickSeconds=inf", 0.0),
            ("PadStickSeconds=0.05", 0.05),
            ("PadStickSeconds=0.050123457", 0.050123457),
            ("PadStickSeconds=-0.012345678", -0.012345678),
            ("PadStickSeconds=1.25", 1.25),
        ] {
            let mut ini = SimpleIni::new();
            ini.load_str(&format!("[Options]\n{value}\nInputDebounceTime=0.031\n"));
            let cfg = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(cfg.pad_stick_seconds.to_bits(), expected.to_bits(), "{value}");
            assert_eq!(cfg.input_debounce_seconds, 0.031);

            let content =
                build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
            ini.load_str(&content);
            let loaded = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(loaded.pad_stick_seconds.to_bits(), expected.to_bits(), "{value}");
            assert_eq!(loaded.input_debounce_seconds, 0.031);
        }
    }

    #[test]
    fn axis_fix_defaults_off_and_round_trips_through_app_config() {
        assert!(!Config::default().axis_fix);
        let mut ini = SimpleIni::new();
        ini.load_str(&build_default_app_config_file());
        assert_eq!(ini.get("Options", "AxisFix"), Some("0"));

        for (value, expected) in [
            ("", false),
            ("AxisFix=invalid", false),
            ("AxisFix=0", false),
            ("AxisFix=1", true),
            ("AxisFix=Off", false),
            ("AxisFix= on ", true),
        ] {
            let mut ini = SimpleIni::new();
            ini.load_str(&format!("[Options]\n{value}\n"));
            let cfg = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(cfg.axis_fix, expected, "{value}");

            let content =
                build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
            ini.load_str(&content);
            assert_eq!(
                ini.get("Options", "AxisFix"),
                Some(if expected { "1" } else { "0" }),
                "{value}",
            );
            assert_eq!(
                crate::load::load_app_config(&ini, Config::default()).axis_fix,
                expected,
                "{value}",
            );
        }
    }

    #[test]
    fn christmas_mode_defaults_on_and_round_trips_independently_of_easter_eggs() {
        assert!(Config::default().christmas_mode);
        let mut ini = SimpleIni::new();
        ini.load_str(&build_default_app_config_file());
        assert_eq!(ini.get("Theme", "ChristmasMode"), Some("1"));

        for easter_eggs in [false, true] {
            for (value, expected) in [
                ("", true),
                ("ChristmasMode=invalid", true),
                ("ChristmasMode=0", false),
                ("ChristmasMode=1", true),
                ("ChristmasMode=Off", false),
                ("ChristmasMode=on", true),
            ] {
                let mut ini = SimpleIni::new();
                ini.load_str(&format!(
                    "[Theme]\nMachineEasterEggs={}\n{value}\n",
                    u8::from(easter_eggs)
                ));
                let mut cfg = crate::load::load_app_config(&ini, Config::default());
                assert_eq!(cfg.christmas_mode, expected, "{value}");
                assert_eq!(cfg.machine_easter_eggs, easter_eggs);
                assert!(!crate::app_update::set_christmas_mode(&mut cfg, expected));
                assert!(crate::app_update::set_christmas_mode(&mut cfg, !expected));
                assert!(crate::app_update::set_christmas_mode(&mut cfg, expected));

                let content = build_saved_app_config_file(
                    &cfg,
                    &Keymap::default(),
                    "",
                    &[],
                    &[],
                    "",
                    "",
                    "",
                    "",
                );
                let mut saved = SimpleIni::new();
                saved.load_str(&content);
                assert_eq!(
                    saved.get("Theme", "ChristmasMode"),
                    Some(if expected { "1" } else { "0" }),
                    "{value}",
                );
                let loaded = crate::load::load_app_config(&saved, Config::default());
                assert_eq!(loaded.christmas_mode, expected, "{value}");
                assert_eq!(loaded.machine_easter_eggs, easter_eggs);
            }
        }
    }

    #[test]
    fn axis_fix_backfill_keeps_existing_input_options() {
        let cfg = Config {
            input_debounce_seconds: 0.015,
            three_key_navigation: true,
            use_fsrs: true,
            ..Config::default()
        };
        let content =
            build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
        let mut old_ini = SimpleIni::new();
        old_ini.load_str(&content.replace("AxisFix=0\n", ""));
        assert_eq!(old_ini.get("Options", "AxisFix"), None);
        assert!(crate::backfill::has_missing_fields(&old_ini, &content));

        let loaded = crate::load::load_app_config(&old_ini, Config::default());
        assert!(!loaded.axis_fix);
        assert_eq!(loaded.input_debounce_seconds, cfg.input_debounce_seconds);
        assert!(loaded.three_key_navigation);
        assert!(loaded.use_fsrs);

        let backfilled =
            build_saved_app_config_file(&loaded, &Keymap::default(), "", &[], &[], "", "", "", "");
        let mut ini = SimpleIni::new();
        ini.load_str(&backfilled);
        assert_eq!(ini.get("Options", "AxisFix"), Some("0"));
        assert!(!crate::backfill::has_missing_fields(&ini, &content));
    }

    #[test]
    fn fullscreen_refresh_round_trips() {
        for rate in [0, 30_000, 59_940, 60_000, 144_000] {
            let cfg = Config {
                refresh_rate_millihertz: rate,
                ..Config::default()
            };
            let content =
                build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
            let mut ini = SimpleIni::new();
            ini.load_str(&content);
            let loaded = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(loaded.refresh_rate_millihertz, rate);
        }
        for text in [
            "",
            "RefreshRate=-1",
            "RefreshRate=NaN",
            "RefreshRate=inf",
            "RefreshRate=1e30",
            "RefreshRate=invalid",
        ] {
            let mut ini = SimpleIni::new();
            ini.load_str(&format!("[Options]\n{text}\n"));
            let loaded = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(loaded.refresh_rate_millihertz, 0, "{text}");
        }
    }

    #[test]
    fn retired_renderer_settings_save_canonical_native_names() {
        for (old, expected) in [
            ("Vulkan", BackendType::preferred_vulkan()),
            ("Vulkan (paced)", BackendType::preferred_vulkan()),
            ("Vulkan (wgpu)", BackendType::preferred_vulkan()),
            ("Vulkan (Preview)", BackendType::preferred_vulkan_preview()),
            ("vulkan-preview", BackendType::preferred_vulkan_preview()),
            ("OpenGL (Preview)", BackendType::preferred_opengl_preview()),
            ("opengl-preview", BackendType::preferred_opengl_preview()),
            (
                "DirectX (Preview)",
                BackendType::preferred_directx_preview(),
            ),
            ("directx-preview", BackendType::preferred_directx_preview()),
            ("Metal (Preview)", BackendType::preferred_metal_preview()),
            ("metal-preview", BackendType::preferred_metal_preview()),
            ("OpenGL (wgpu)", BackendType::OpenGL),
            ("DirectX", BackendType::preferred_directx_preview()),
            #[cfg(target_os = "macos")]
            ("Metal (wgpu)", BackendType::Metal),
        ] {
            let mut ini = SimpleIni::new();
            ini.load_str(&format!("[Options]\nVideoRenderer={old}\n"));
            let cfg = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(cfg.video_renderer, expected, "{old}");
            let content = build_saved_app_config_file(
                &cfg, &Keymap::default(), "", &[], &[], "", "", "", "",
            );
            let mut saved = SimpleIni::new();
            saved.load_str(&content);
            assert_eq!(
                saved.get("Options", "VideoRenderer"),
                Some(expected.to_string().as_str()),
            );
        }
    }

    #[test]
    fn max_fps_off_round_trips() {
        for video_renderer in [
            BackendType::OpenGL,
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendType::OpenGLPreview,
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendType::DirectXPreview,
            BackendType::Software,
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendType::Vulkan,
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendType::VulkanPreview,
            #[cfg(target_os = "macos")]
            BackendType::Metal,
            #[cfg(target_os = "macos")]
            BackendType::MetalPreview,
        ] {
            for max_fps in [0, 5, 144] {
                let mut cfg = Config {
                    video_renderer,
                    vsync: false,
                    max_fps,
                    ..Config::default()
                };
                crate::app_update::set_max_fps(&mut cfg, 0);
                let content = build_saved_app_config_file(
                    &cfg,
                    &Keymap::default(),
                    "",
                    &[],
                    &[],
                    "",
                    "",
                    "",
                    "",
                );
                let mut conf = SimpleIni::new();
                conf.load_str(&content);
                assert_eq!(conf.get("Options", "MaxFps"), Some("0"));

                let loaded = crate::load::load_app_config(&conf, Config::default());
                assert_eq!(loaded.video_renderer, video_renderer);
                assert!(!loaded.vsync);
                assert_eq!(loaded.max_fps, 0);
                assert_eq!(
                    deadlib_platform::frame_pacing::frame_interval_for_max_fps(loaded.max_fps),
                    None
                );
            }
        }
    }

    #[test]
    fn gamepad_backend_alias_is_saved_under_its_canonical_name() {
        use deadlib_platform::input::WindowsPadBackend;

        let mut conf = SimpleIni::new();
        conf.load_str("[Options]\nGamepadBackend=WindowsGamingInput\n");
        let loaded = crate::load::load_app_config(&conf, Config::default());
        assert_eq!(loaded.windows_gamepad_backend, WindowsPadBackend::Wgi);

        let saved =
            build_saved_app_config_file(&loaded, &Keymap::default(), "", &[], &[], "", "", "", "");
        conf.load_str(&saved);
        assert_eq!(conf.get("Options", "GamepadBackend"), Some("WGI"));
        assert_eq!(
            crate::load::load_app_config(&conf, Config::default()).windows_gamepad_backend,
            WindowsPadBackend::Wgi
        );
    }

    #[test]
    fn linux_audio_backend_alias_is_saved_under_its_canonical_name() {
        use deadlib_audio_core::LinuxAudioBackend;

        let mut conf = SimpleIni::new();
        conf.load_str("[Options]\nLinuxAudioBackend=pw\n");
        let loaded = crate::load::load_app_config(&conf, Config::default());
        assert_eq!(loaded.linux_audio_backend, LinuxAudioBackend::PipeWire);

        let saved =
            build_saved_app_config_file(&loaded, &Keymap::default(), "", &[], &[], "", "", "", "");
        let mut saved_conf = SimpleIni::new();
        saved_conf.load_str(&saved);
        assert_eq!(
            saved_conf.get("Options", "LinuxAudioBackend"),
            Some("PipeWire")
        );
        assert_eq!(
            crate::load::load_app_config(&saved_conf, Config::default()).linux_audio_backend,
            LinuxAudioBackend::PipeWire
        );
    }

    #[test]
    fn cabinet_light_preferences_round_trip_legacy_names() {
        use deadsync_core::lights::{DriverKind, GameplayPadLightMode, PacDriveLightOrdering};

        let mut conf = SimpleIni::new();
        conf.load_str(concat!(
            "[Options]\n",
            "LightsDriver=LightsDriver_Win32Serial\n",
            "GameplayPadLights=NoteData\n",
            "PacDriveLightOrdering=lumenar\n",
            "LightsComPort= COM12 \n",
        ));
        let loaded = crate::load::load_app_config(&conf, Config::default());
        assert_eq!(loaded.lights_driver, DriverKind::Win32Serial);
        assert_eq!(
            loaded.lights_gameplay_pad_lights,
            GameplayPadLightMode::Chart
        );
        assert_eq!(
            loaded.pac_drive_light_ordering,
            PacDriveLightOrdering::OpenItg
        );
        assert_eq!(loaded.lights_com_port.as_str(), "COM12");

        let saved = build_saved_app_config_file(
            &loaded, &Keymap::default(), "", &[], &[], "", "", "", "",
        );
        for option in [
            "LightsDriver=Win32Serial\n",
            "GameplayPadLights=Chart\n",
            "PacDriveLightOrdering=openitg\n",
            "LightsComPort=COM12\n",
        ] {
            assert!(saved.contains(option), "missing {option:?}");
        }

        let mut invalid = SimpleIni::new();
        invalid.load_str("[Options]\nLightsDriver=unknown\nGameplayPadLights=unknown\n");
        let fallback = crate::load::load_app_config(&invalid, loaded);
        assert_eq!(fallback.lights_driver, DriverKind::Win32Serial);
        assert_eq!(
            fallback.lights_gameplay_pad_lights,
            GameplayPadLightMode::Chart
        );
    }

    #[test]
    fn saved_content_round_trips_smx_preset_and_lighting_options() {
        use deadsync_input::devices::SmxPadPreset;

        let mut cfg = Config::default();
        cfg.smx_default_pad_config = SmxPadPreset::Medium;
        cfg.smx_underglow_theme = true;
        cfg.smx_underglow_grb = true;
        cfg.smx_pad_gifs_pack = crate::options::SmxPackName::parse("senpi-basic");
        cfg.smx_judge_gifs_pack = crate::options::SmxPackName::parse("none");
        let content =
            build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
        assert!(content.contains("SmxDefaultPadConfig=Medium\n"));
        assert!(content.contains("SmxUnderglowTheme=1"));
        assert!(content.contains("SmxUnderglowGrb=1"));
        assert!(content.contains("SmxPadGifsPack=senpi-basic"));
        assert!(content.contains("SmxJudgeGifsPack=none"));

        let mut conf = SimpleIni::new();
        conf.load_str(&content);
        let defaults = system_options(&Config::default());
        assert!(!defaults.smx_underglow_theme && !defaults.smx_underglow_grb);
        let loaded = crate::load::load_app_config(&conf, Config::default());
        assert_eq!(loaded.smx_default_pad_config, SmxPadPreset::Medium);
        assert!(loaded.smx_underglow_theme);
        assert!(loaded.smx_underglow_grb);
        assert_eq!(loaded.smx_pad_gifs_pack.as_str(), "senpi-basic");
        assert_eq!(loaded.smx_judge_gifs_pack.as_str(), "none");
    }

    #[test]
    fn song_lua_mode_defaults_and_round_trips_through_app_config() {
        use crate::options::SongLuaMode;

        assert_eq!(Config::default().song_lua_mode, SongLuaMode::Baked);
        assert!(build_default_app_config_file().contains("SongLuaMode=Baked\n"));
        for (value, expected) in [
            ("", SongLuaMode::Baked),
            ("SongLuaMode=invalid", SongLuaMode::Baked),
            ("SongLuaMode=Baked", SongLuaMode::Baked),
            ("SongLuaMode=Runtime", SongLuaMode::Runtime),
            ("SongLuaMode= runtime ", SongLuaMode::Runtime),
        ] {
            let mut ini = SimpleIni::new();
            ini.load_str(&format!("[Options]\n{value}\n"));
            let mut cfg = crate::load::load_app_config(&ini, Config::default());
            assert_eq!(cfg.song_lua_mode, expected, "{value}");
            assert!(!crate::app_update::set_song_lua_mode(&mut cfg, expected));
            let other = match expected {
                SongLuaMode::Baked => SongLuaMode::Runtime,
                SongLuaMode::Runtime => SongLuaMode::Baked,
            };
            assert!(crate::app_update::set_song_lua_mode(&mut cfg, other));
            let content =
                build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
            assert!(content.contains(&format!("SongLuaMode={}\n", other.as_str())));
            ini.load_str(&content);
            assert_eq!(
                crate::load::load_app_config(&ini, Config::default()).song_lua_mode,
                other
            );
        }
    }

    #[test]
    fn fast_note_rendering_is_opt_in_and_round_trips() {
        assert!(!Config::default().fast_note_rendering);
        assert!(build_default_app_config_file().contains("FastNoteRendering=0\n"));
        for enabled in [false, true] {
            let mut cfg = Config::default();
            cfg.fast_note_rendering = enabled;
            let content =
                build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
            assert!(content.contains(&format!("FastNoteRendering={}\n", u8::from(enabled))));
            let mut ini = SimpleIni::new();
            ini.load_str(&content);
            assert_eq!(
                crate::load::load_app_config(&ini, Config::default()).fast_note_rendering,
                enabled
            );
        }
    }

    #[test]
    fn saved_content_round_trips_note_scroll_clock() {
        let mut cfg = Config::default();
        cfg.note_scroll_clock = crate::audio::NoteScrollClock::FrameStable;
        let content =
            build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
        assert!(content.contains("NoteScrollClock=FrameStable"));

        let mut conf = SimpleIni::new();
        conf.load_str(&content);
        let loaded = crate::audio::load_audio_options(&conf, crate::audio::AudioOptions::default());
        assert_eq!(
            loaded.note_scroll_clock,
            crate::audio::NoteScrollClock::FrameStable
        );
    }

    #[test]
    fn legacy_note_scroll_clock_value_migrates_to_frame_stable_on_save() {
        let mut legacy = SimpleIni::new();
        legacy.load_str("[Options]\nNoteScrollClock=ITGDeStepped\n");
        let loaded =
            crate::audio::load_audio_options(&legacy, crate::audio::AudioOptions::default());
        assert_eq!(
            loaded.note_scroll_clock,
            crate::audio::NoteScrollClock::FrameStable
        );

        let mut cfg = Config::default();
        cfg.note_scroll_clock = loaded.note_scroll_clock;
        let content =
            build_saved_app_config_file(&cfg, &Keymap::default(), "", &[], &[], "", "", "", "");
        assert!(content.contains("NoteScrollClock=FrameStable"));
        assert!(!content.contains("NoteScrollClock=ITGDeStepped"));
    }
}
