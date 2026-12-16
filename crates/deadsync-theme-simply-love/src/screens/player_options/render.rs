use deadlib_assets::AssetView;
use super::*;
use crate::fonts::machine_font_key;
use crate::screens::components::shared::noteskin_draw;
use deadlib_present::actors::TextContent;
use deadsync_theme::FontRole;
use deadsync_theme::player_options::{PlayerOptionsInline, PlayerOptionsPage, PlayerOptionsRow};

pub(super) fn top_bar_actor(
    state: &State,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) -> Actor {
    let i18n_revision = crate::i18n::revision();
    let screen_size_bits = [screen_width().to_bits(), screen_height().to_bits()];
    {
        let cache = state.top_bar_cache.borrow();
        if let Some(cached) = cache.as_ref()
            && cached.i18n_revision == i18n_revision
            && cached.visual_policy == visual_policy
            && cached.screen_size_bits == screen_size_bits
        {
            return cached.actor.clone();
        }
    }
    let title = tr("ScreenTitles", "SelectModifiers");
    let actor = screen_bar::build(ScreenBarParams {
        visual_policy,
        title: &title,
        title_placement: ScreenBarTitlePlacement::Left,
        position: ScreenBarPosition::Top,
        transparent: false,
        fg_color: [1.0; 4],
        left_text: None,
        center_text: None,
        right_text: None,
        left_avatar: None,
        right_avatar: None,
    });
    *state.top_bar_cache.borrow_mut() = Some(PlayerOptionsTopBarCache {
        i18n_revision,
        visual_policy,
        screen_size_bits,
        actor: actor.clone(),
    });
    actor
}

pub(super) fn compile_row_titles(row_map: &RowMap, i18n_revision: u64) -> PlayerOptionsRowTitles {
    PlayerOptionsRowTitles {
        i18n_revision,
        titles: row_map
            .display_order()
            .iter()
            .map(|&id| row_title_content(row_map.row(id).name.get()))
            .collect(),
    }
}

pub(super) fn row_title_content(text: Arc<str>) -> TextContent {
    TextContent::inline_str(&text).unwrap_or(TextContent::Shared(text))
}

pub(super) fn prepare_row_titles(state: &mut State) {
    let pane_idx = state.current_pane.index();
    let i18n_revision = crate::i18n::revision();
    if state.row_titles[pane_idx].i18n_revision == i18n_revision {
        return;
    }
    state.row_titles[pane_idx] = compile_row_titles(&state.panes[pane_idx].row_map, i18n_revision);
}

pub(super) fn prepare_speed_values(state: &mut State, asset_manager: &dyn AssetView) {
    let mut dirty = std::mem::take(&mut state.speed_value_dirty);
    while dirty != 0 {
        let player_idx = dirty.trailing_zeros() as usize;
        dirty &= dirty - 1;
        let speed_mod = &state.speed_mod[player_idx];
        let text = speed_value_content(speed_mod);
        let (value_draw_width, value_draw_height) =
            measure_option_text(asset_manager, text.as_str(), INLINE_CHOICE_VALUE_ZOOM);
        state.speed_values[player_idx] = Some(SpeedValuePresentation {
            text,
            value_draw_width,
            value_draw_height,
        });
    }
}

pub(super) fn speed_value_content(speed_mod: &SpeedMod) -> TextContent {
    let inline = match speed_mod.mod_type {
        SpeedModType::X => TextContent::inline_format(format_args!("{:.2}x", speed_mod.value)),
        SpeedModType::C => TextContent::inline_format(format_args!("C{}", speed_mod.value as i32)),
        SpeedModType::M => TextContent::inline_format(format_args!("M{}", speed_mod.value as i32)),
    };
    inline.unwrap_or_else(|| TextContent::Shared(Arc::from(speed_mod.display())))
}

pub(super) fn mark_speed_value_dirty(state: &mut State, player_idx: usize) {
    let bit = 1 << player_idx.min(PLAYER_SLOTS - 1);
    state.speed_value_dirty |= bit;
    state.speed_header_dirty |= bit;
}

pub(super) const fn speed_value(state: &State, player_idx: usize) -> &SpeedValuePresentation {
    state.speed_values[player_idx]
        .as_ref()
        .expect("Player Options speed presentation must be prepared")
}

pub(super) fn prepare_speed_headers(state: &mut State, asset_manager: &dyn AssetView) {
    let mut dirty = std::mem::take(&mut state.speed_header_dirty);
    while dirty != 0 {
        let player_idx = dirty.trailing_zeros() as usize;
        dirty &= dirty - 1;
        let speed_mod = &state.speed_mod[player_idx];
        let chart = resolve_p1_chart(&state.song, &state.chart_steps_index, state.play_style);
        let main_bpm = speed_helper_bpm(&state.song, chart, speed_mod, state.music_rate);
        let scaled_bpm = scaled_speed_helper_bpm(
            &state.song,
            chart,
            speed_mod,
            state.music_rate,
            &state.player_options[player_idx],
        );
        let prefix = speed_mod.mod_type.prefix();
        let main = speed_header_content(prefix, main_bpm);
        let scaled = (scaled_bpm != main_bpm).then(|| speed_header_content(prefix, scaled_bpm));
        let main_draw_width =
            measure_header_text_width(asset_manager, main.as_str(), state.policy.machine_font);
        state.speed_headers[player_idx] = Some(SpeedHeaderPresentation {
            main,
            scaled,
            main_draw_width,
        });
    }
}

pub(super) fn speed_header_content(prefix: &'static str, bpm: Option<[i32; 2]>) -> TextContent {
    let Some([lo, hi]) = bpm else {
        return TextContent::Static(prefix);
    };
    if lo == hi {
        TextContent::inline_format(format_args!("{prefix}{lo}"))
            .unwrap_or_else(|| TextContent::Shared(Arc::from(format!("{prefix}{lo}"))))
    } else {
        TextContent::inline_format(format_args!("{prefix}{lo}-{hi}"))
            .unwrap_or_else(|| TextContent::Shared(Arc::from(format!("{prefix}{lo}-{hi}"))))
    }
}

pub(super) fn mark_speed_header_dirty(state: &mut State, player_idx: usize) {
    state.speed_header_dirty |= 1 << player_idx.min(PLAYER_SLOTS - 1);
}

pub(super) const fn mark_music_rate_dirty(state: &mut State) {
    state.speed_header_dirty = ALL_PLAYER_BITS;
    state.music_rate_text_dirty = true;
}

pub(super) const fn speed_header(state: &State, player_idx: usize) -> &SpeedHeaderPresentation {
    state.speed_headers[player_idx]
        .as_ref()
        .expect("Player Options speed header must be prepared")
}

pub(super) fn prepare_music_rate_text(state: &mut State) {
    if !std::mem::take(&mut state.music_rate_text_dirty) {
        return;
    }
    let display = music_rate_display_name(state);
    let mut lines = display.split('\n');
    let first_line = lines.next().unwrap_or_default();
    let second_line = lines.next();
    let third_line = lines.next();
    let (first, second) = if let (Some(second), None) = (second_line, third_line) {
        (
            music_rate_line_content(first_line),
            Some(music_rate_line_content(second)),
        )
    } else {
        (music_rate_line_content(&display), None)
    };
    state.music_rate_text = Some(MusicRatePresentation { first, second });
}

pub(super) fn music_rate_line_content(text: &str) -> TextContent {
    TextContent::inline_str(text).unwrap_or_else(|| TextContent::Shared(Arc::from(text)))
}

pub(super) const fn music_rate_text(state: &State) -> &MusicRatePresentation {
    state
        .music_rate_text
        .as_ref()
        .expect("Player Options Music Rate title must be prepared")
}

pub fn push_actors_with_layout(
    actors: &mut Vec<Actor>,
    state: &State,
    draw: impl FnOnce(&mut Vec<Actor>, PlayerOptionsPage<'_, TextContent, Actor>),
) {
    let pane = state.pane();
    let active = state.active;
    let alpha = state.pane_transition.alpha();
    let labels = &state.row_titles[state.current_pane.index()].titles;
    let (first_y, row_step) = row_layout_params();
    let row = |index| {
        let row = pane.row_map.get_at(index)?;
        let (y, alpha) = row_display_position(state, index, first_y, row_step, alpha);
        let exit = row.id == RowId::Exit;
        if alpha <= 0.001 {
            return None;
        }
        let next_row = std::array::from_fn(|player| {
            active[player] && arcade_row_focuses_next_row(state, player, index)
        });
        let inline = row_shows_all_choices_inline(row.id).then(|| PlayerOptionsInline {
            choices: &row.choices,
            focused: std::array::from_fn(|player| {
                if active[player] && pane.selected_row[player] == index && !next_row[player] {
                    focused_inline_choice_index(state, player, index)
                } else {
                    None
                }
            }),
            selected: row.selected_choice_index,
            enabled: std::array::from_fn(|player| multi_select_mask(state, row, player)),
        });
        let (label, detail) = if row.id == RowId::MusicRate {
            let rate = music_rate_text(state);
            (&rate.first, rate.second.as_ref())
        } else {
            (&labels[index], None)
        };
        Some(PlayerOptionsRow {
            label,
            detail,
            slot: (y - first_y) / row_step,
            slots: row_layout_slots(row.id),
            alpha,
            exit,
            values: std::array::from_fn(|player| {
                (active[player] && inline.is_none()).then(|| option_value(state, row, player).0)
            }),
            next_row,
            inline,
            has_preview: option_preview(row.id).is_some(),
        })
    };
    let help = |player: usize, line| {
        pane.row_map
            .get_at(pane.selected_row[player])?
            .help
            .get(line)
            .map(|line: &HelpLine| &line.text)
    };
    let draw_preview = |actors: &mut Vec<Actor>, index, preview_x, y| {
        let row = pane
            .row_map
            .get_at(index)
            .expect("visible Player Options row");
        let Some(draw) = option_preview(row.id) else {
            return;
        };
        let (_, a) = row_display_position(state, index, first_y, row_step, alpha);
        let preview = PreviewCtx {
            state,
            row,
            preview_x,
            current_row_y: y,
            a,
        };
        draw(actors, &preview, if active[P1] { P1 } else { P2 });
    };
    draw(
        actors,
        PlayerOptionsPage {
            title: match state.current_pane {
                OptionsPane::Main => "PLAYER OPTIONS",
                OptionsPane::Display => "DISPLAY OPTIONS",
                OptionsPane::Advanced => "ADVANCED OPTIONS",
                OptionsPane::Uncommon => "UNCOMMON OPTIONS",
            },
            active,
            selected_rows: pane.selected_row,
            scroll_position: pane.scroll_position,
            row_count: pane.row_map.len(),
            visible_slots: usize::from(state.viewport.slots),
            alpha,
            row: &row,
            help: &help,
            draw_preview: &draw_preview,
        },
    );
    push_search_hint(actors, state);
    search::push_overlay(actors, state);
}

fn row_display_position(
    state: &State,
    index: usize,
    first_y: f32,
    row_step: f32,
    pane_alpha: f32,
) -> (f32, f32) {
    let (y, alpha) = state.pane().row_tweens.get(index).map_or_else(
        || ((index as f32).mul_add(row_step, first_y), 1.0),
        |tw| (tw.y(), tw.a()),
    );
    (y, (alpha * pane_alpha).clamp(0.0, 1.0))
}

// The keyboard-only setting search puts its own instructions in the overlay.
fn push_search_hint(actors: &mut Vec<Actor>, state: &State) {
    if state.policy.keyboard_features && !state.search.is_open() {
        let search_hint = tr("PlayerOptions", "SettingSearchHint");
        actors.push(act!(text:
            font("miso"): settext(search_hint):
            align(1.0, 0.5): xy(screen_width() - 10.0, 16.0):
            zoom(0.72): z(130):
            diffuse(1.0, 1.0, 1.0, 1.0): horizalign(right)
        ));
    }
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(64);
    let active = state.active;
    let show_p2 = active[P1] && active[P2];
    let pane_alpha = state.pane_transition.alpha();
    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );
    actors.push(top_bar_actor(state, visual_policy));

    push_search_hint(actors, state);

    // zmod ScreenPlayerOptions overlay/default.lua speed helper parity.
    let speed_mod_y = 48.0;
    let speed_mod_zoom = 0.5_f32;
    let speed_mod_scaled_y = 52.0_f32;
    let speed_mod_scaled_zoom = 0.3_f32;
    let speed_mod_x_p1 = player_option_column_x(P1);
    let speed_mod_x_p2 = player_option_column_x(P2);
    let speed_mod_x = speed_mod_x_p1;
    // All previews (judgment, hold, noteskin, combo) share this center line.
    // Tweak these to dial in parity with Simply Love.
    const PREVIEW_CENTER_OFFSET_NORMAL: f32 = 80.75; // 4:3
    const PREVIEW_CENTER_OFFSET_WIDE: f32 = 98.75; // 16:9
    let preview_center_x =
        speed_mod_x_p1 + widescale(PREVIEW_CENTER_OFFSET_NORMAL, PREVIEW_CENTER_OFFSET_WIDE);

    let speed_x_for = |player_idx: usize| {
        if player_idx == P2 {
            speed_mod_x_p2
        } else {
            speed_mod_x_p1
        }
    };
    let preview_dx = preview_center_x - speed_mod_x_p1;
    let preview_x_for = |player_idx: usize| speed_x_for(player_idx) + preview_dx;

    if state.current_pane == OptionsPane::Main {
        for player_idx in active_player_indices(active) {
            let speed_color = color::simply_love_rgba(player_color_index(state, player_idx));
            let speed_text = speed_header(state, player_idx);
            // zmod uses GetWidth() from the main helper actor (unzoomed width), then +w*0.4.
            let main_draw_w = speed_text.main_draw_width;
            let speed_x = speed_x_for(player_idx);

            actors.push(
                act!(text: font(machine_font_key(state.policy.machine_font, FontRole::Header)): settext(speed_text.main.clone()):
                    align(0.5, 0.5): xy(speed_x, speed_mod_y): zoom(speed_mod_zoom):
                    diffuse(speed_color[0], speed_color[1], speed_color[2], pane_alpha):
                    z(Z_SPEED_MOD_TEXT)
                ),
            );

            if let Some(scaled_text) = speed_text.scaled.as_ref() {
                let scaled_x = main_draw_w.mul_add(0.4, speed_x);
                actors.push(act!(text: font(machine_font_key(state.policy.machine_font, FontRole::Header)): settext(scaled_text.clone()):
                    align(0.5, 0.5): xy(scaled_x, speed_mod_scaled_y): zoom(speed_mod_scaled_zoom):
                    diffuse(speed_color[0], speed_color[1], speed_color[2], 0.8 * pane_alpha):
                    z(Z_SPEED_MOD_TEXT)
                ));
            }
        }
    }
    /* ---------- SHARED GEOMETRY (rows aligned to help box) ---------- */
    // Help Text Box (from underlay.lua) — define this first so rows can match its width/left.
    let help_box_h = 40.0;
    let help_box_w = row_frame_width();
    let help_box_x = row_frame_left();
    let help_box_bottom_y = screen_height() - 36.0;
    let total_rows = state.pane().row_map.len();
    let row_titles = state.row_titles[state.current_pane.index()].titles.as_ref();
    debug_assert_eq!(row_titles.len(), total_rows);
    let (fallback_y0, fallback_row_step) = row_layout_params();
    let row_alpha_cutoff: f32 = 0.001;
    // Make row frame LEFT and WIDTH exactly match the help box.
    let row_left = help_box_x;
    let row_width = help_box_w;
    //let row_center_x = row_left + (row_width * 0.5);
    let title_zoom = 0.88;
    // Title text x: slightly less padding so text sits further left.
    let title_left_pad = widescale(7.0, 13.0);
    let title_x = row_left + title_left_pad;
    // Keep header labels bounded to the title column so they never overlap option values.
    let title_max_w = (TITLE_BG_WIDTH - title_left_pad - 5.0).max(0.0);

    let fc = FrameCtx {
        state,
        asset_manager,
        active,
        show_p2,
        option_column_x: [speed_mod_x_p1, speed_mod_x_p2],
        row_left,
        row_width,
        preview_x: [preview_x_for(P1), preview_x_for(P2)],
    };

    for item_idx in 0..total_rows {
        let (current_row_y, row_alpha) =
            row_display_position(state, item_idx, fallback_y0, fallback_row_step, pane_alpha);
        if row_alpha <= row_alpha_cutoff {
            continue;
        }
        let a = row_alpha;

        let is_active = (active[P1] && item_idx == state.pane().selected_row[P1])
            || (active[P2] && item_idx == state.pane().selected_row[P2]);
        let row = state
            .pane()
            .row_map
            .row(state.pane().row_map.id_at(item_idx));
        let frame_h = ROW_HEIGHT + (row_layout_slots(row.id) - 1) as f32 * fallback_row_step;
        let active_bg = deadlib_present::color::rgba_hex("#333333");
        let inactive_bg_base = deadlib_present::color::rgba_hex("#071016");
        let bg_color = if is_active {
            active_bg
        } else {
            [
                inactive_bg_base[0],
                inactive_bg_base[1],
                inactive_bg_base[2],
                0.8,
            ]
        };
        // Row background — matches help box width & left
        actors.push(act!(quad:
            align(0.0, 0.5): xy(row_left, current_row_y):
            zoomto(row_width, frame_h):
            diffuse(bg_color[0], bg_color[1], bg_color[2], bg_color[3] * a):
            z(Z_ROW_BACKGROUND)
        ));
        if row.id != RowId::Exit {
            actors.push(act!(quad:
                align(0.0, 0.5): xy(row_left, current_row_y):
                zoomto(TITLE_BG_WIDTH, frame_h):
                diffuse(0.0, 0.0, 0.0, 0.25 * a):
                z(Z_ROW_FOREGROUND)
            ));
        }
        if row.id != RowId::Exit {
            // Left column (row titles)
            let mut title_color = if is_active {
                let mut c = color::simply_love_rgba(state.active_color_index);
                c[3] = 1.0;
                c
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            title_color[3] *= a;
            // Handle multi-line row titles (e.g., "Music Rate\nbpm: 120")
            if row.id == RowId::MusicRate {
                let display = music_rate_text(state);
                if let Some(second) = display.second.as_ref() {
                    actors.push(act!(text: font("miso"): settext(display.first.clone()):
                        align(0.0, 0.5): xy(title_x, current_row_y - 7.0): zoom(title_zoom):
                        diffuse(title_color[0], title_color[1], title_color[2], title_color[3]):
                        horizalign(left): maxwidth(title_max_w):
                        z(Z_ROW_FOREGROUND)
                    ));
                    actors.push(act!(text: font("miso"): settext(second.clone()):
                        align(0.0, 0.5): xy(title_x, current_row_y + 7.0): zoom(title_zoom):
                        diffuse(title_color[0], title_color[1], title_color[2], title_color[3]):
                        horizalign(left): maxwidth(title_max_w):
                        z(Z_ROW_FOREGROUND)
                    ));
                } else {
                    actors.push(act!(text: font("miso"): settext(display.first.clone()):
                        align(0.0, 0.5): xy(title_x, current_row_y): zoom(title_zoom):
                        diffuse(title_color[0], title_color[1], title_color[2], title_color[3]):
                        horizalign(left): maxwidth(title_max_w):
                        z(Z_ROW_FOREGROUND)
                    ));
                }
            } else {
                actors.push(
                    act!(text: font("miso"): settext(row_titles[item_idx].clone()):
                        align(0.0, 0.5): xy(title_x, current_row_y): zoom(title_zoom):
                        diffuse(title_color[0], title_color[1], title_color[2], title_color[3]):
                        horizalign(left): maxwidth(title_max_w):
                        z(Z_ROW_FOREGROUND)
                    ),
                );
            }
        }
        // Inactive option text color should be #808080 (alpha 1.0)
        let mut sl_gray = deadlib_present::color::rgba_hex("#808080");
        sl_gray[3] *= a;
        // Some rows should display all choices inline
        let show_all_choices_inline = row_shows_all_choices_inline(row.id);
        let show_arcade_next_row = arcade_next_row_visible(state, item_idx);
        // Choice area: For single-choice rows (ShowOneInRow), use ItemsLongRowP1X positioning
        // For multi-choice rows (ShowAllInRow), use ItemsStartX positioning
        // ItemsLongRowP1X = WideScale(_screen.cx-100, _screen.cx-130) from Simply Love metrics
        // ItemsStartX = WideScale(146, 160) from Simply Love metrics
        let choice_inner_left = if show_all_choices_inline {
            inline_choice_left_x_for_row(state, item_idx)
        } else {
            screen_center_x() + widescale(-100.0, -130.0) // ItemsLongRowP1X for single-choice rows
        };
        if row.id == RowId::Exit {
            // Special case for the last "Exit" row
            let choice_text = &row.choices[row.selected_choice_index[P1]];
            let choice_color = if is_active {
                [1.0, 1.0, 1.0, a]
            } else {
                sl_gray
            };
            // Align Exit horizontally with other single-value options. In versus
            // it remains a shared row, so the stacked cursors stay together.
            let choice_center_x = if active[P2] && !active[P1] {
                speed_mod_x_p2
            } else {
                speed_mod_x
            };
            actors.push(act!(text: font("miso"): settext(choice_text.clone()):
                align(0.5, 0.5): xy(choice_center_x, current_row_y): zoom(INLINE_CHOICE_VALUE_ZOOM):
                diffuse(choice_color[0], choice_color[1], choice_color[2], choice_color[3]):
                z(Z_ROW_FOREGROUND)
            ));
            // Draw the selection cursor for the centered "Exit" text when active
            if is_active {
                draw_cursor_ring(actors, state, active, item_idx, a);
            }
        } else if show_all_choices_inline {
            let rc = RowCtx {
                fc: &fc,
                row,
                item_idx,
                current_row_y,
                a,
                is_active,
                sl_gray,
            };
            draw_inline_choices(actors, &rc, show_arcade_next_row, choice_inner_left);
        } else {
            let rc = RowCtx {
                fc: &fc,
                row,
                item_idx,
                current_row_y,
                a,
                is_active,
                sl_gray,
            };
            draw_single_value_with_preview(actors, &rc);
        }
    }
    // ------------------- Description content (selected) -------------------
    actors.push(act!(quad:
        align(0.0, 1.0): xy(help_box_x, help_box_bottom_y):
        zoomto(help_box_w, help_box_h):
        diffuse(0.0, 0.0, 0.0, 0.8 * pane_alpha)
    ));
    const REVEAL_DURATION: f32 = 0.5;
    let split_help = active[P1] && active[P2];
    for player_idx in active_player_indices(active) {
        let row_idx =
            state.pane().selected_row[player_idx].min(state.pane().row_map.len().saturating_sub(1));
        let Some(row) = state
            .pane()
            .row_map
            .display_order()
            .get(row_idx)
            .and_then(|&id| state.pane().row_map.get(id))
        else {
            continue;
        };
        let help_text_color = color::simply_love_rgba(player_color_index(state, player_idx));
        let wrap_width = if split_help || player_idx == P2 {
            (help_box_w * 0.5) - 30.0
        } else {
            help_box_w - 30.0
        };
        let help_x = if split_help {
            (player_idx as f32).mul_add(help_box_w * 0.5, help_box_x + 12.0)
        } else if player_idx == P2 {
            help_box_x + help_box_w * 0.5 + 12.0
        } else {
            help_box_x + 12.0
        };

        let num_help_lines = row.help.len().max(1);
        let time_per_line = REVEAL_DURATION / num_help_lines as f32;

        if row.help.len() > 1 {
            let line_spacing = 12.0;
            let total_height = (row.help.len() as f32 - 1.0) * line_spacing;
            let start_y = help_box_bottom_y - (help_box_h * 0.5) - (total_height * 0.5);

            for (i, help_line) in row.help.iter().enumerate() {
                let start_time = i as f32 * time_per_line;
                let end_time = start_time + time_per_line;
                let anim_time = state.help_anim_time[player_idx];
                let visible_chars = if anim_time < start_time {
                    0
                } else if anim_time >= end_time {
                    help_line.char_count
                } else {
                    let line_fraction = (anim_time - start_time) / time_per_line;
                    ((help_line.char_count as f32 * line_fraction).round() as usize)
                        .min(help_line.char_count)
                };
                let visible_text =
                    revealed_text(&help_line.text, visible_chars, help_line.char_count);

                let line_y = (i as f32).mul_add(line_spacing, start_y);
                actors.push(act!(text:
                    font("miso"): settext(visible_text):
                    align(0.0, 0.5):
                    xy(help_x, line_y):
                    zoom(0.825):
                    diffuse(help_text_color[0], help_text_color[1], help_text_color[2], pane_alpha):
                    maxwidth(wrap_width): horizalign(left):
                    z(Z_ROW_FOREGROUND)
                ));
            }
        } else {
            let visible_text = row.help.first().map_or_else(TextContent::default, |line| {
                let fraction = (state.help_anim_time[player_idx] / REVEAL_DURATION).clamp(0.0, 1.0);
                let visible_chars =
                    ((line.char_count as f32 * fraction).round() as usize).min(line.char_count);
                revealed_text(&line.text, visible_chars, line.char_count)
            });

            actors.push(act!(text:
                font("miso"): settext(visible_text):
                align(0.0, 0.5):
                xy(help_x, help_box_bottom_y - (help_box_h * 0.5)):
                zoom(0.825):
                diffuse(help_text_color[0], help_text_color[1], help_text_color[2], pane_alpha):
                maxwidth(wrap_width): horizalign(left):
                z(Z_ROW_FOREGROUND)
            ));
        }
    }

    // BIOS-style setting search overlay draws above everything else.
    search::push_overlay(actors, state);
}

pub(super) fn revealed_text(
    text: &Arc<str>,
    visible_chars: usize,
    char_count: usize,
) -> TextContent {
    if visible_chars >= char_count {
        TextContent::Shared(text.clone())
    } else {
        let end = text
            .char_indices()
            .nth(visible_chars)
            .map_or(text.len(), |(index, _)| index);
        TextContent::Owned(text[..end].to_owned())
    }
}

pub fn get_actors(state: &State, asset_manager: &dyn AssetView) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(64);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

/// Frame-level context: things constant across all rows in a single
/// `get_actors` invocation. Held by reference inside `RowCtx`.
pub(super) struct FrameCtx<'a> {
    pub state: &'a State,
    pub asset_manager: &'a dyn AssetView,
    pub active: [bool; PLAYER_SLOTS],
    pub show_p2: bool,
    pub option_column_x: [f32; PLAYER_SLOTS],
    pub row_left: f32,
    pub row_width: f32,
    pub preview_x: [f32; PLAYER_SLOTS],
}

/// Per-row context: a frame ref plus everything tied to a specific row.
pub(super) struct RowCtx<'a> {
    pub fc: &'a FrameCtx<'a>,
    pub row: &'a Row,
    pub item_idx: usize,
    pub current_row_y: f32,
    pub a: f32,
    pub is_active: bool,
    pub sl_gray: [f32; 4],
}

/// Render z-order layers for the `player_options` screen. Higher values
/// draw on top of lower ones.
pub(super) const Z_ROW_BACKGROUND: i16 = 100;
/// Row text, underlines, cursor borders, choice values, help text.
pub(super) const Z_ROW_FOREGROUND: i16 = 101;
/// Previews drawn over a row (judgment / hold-judgment / noteskin sprites,
/// combo and font samples).
pub(super) const Z_ROW_PREVIEW: i16 = 102;
/// Receptor noteskin preview (drawn above the row preview layer).
pub(super) const Z_RECEPTOR_PREVIEW: i16 = 106;
/// Tap-explosion noteskin preview, the topmost preview layer.
/// Speed-mod overlay text, drawn on top of all preview layers.
pub(super) const Z_SPEED_MOD_TEXT: i16 = 121;

/// Visual zoom for choice values rendered inline next to the row title.
pub(super) const INLINE_CHOICE_VALUE_ZOOM: f32 = 0.835;
/// Horizontal pixel gap between consecutive inline choice values.
pub(super) const INLINE_CHOICE_SPACING: f32 = 15.75;

/// Zoom factor for judgment / hold-judgment / noteskin texture previews.
pub(super) const JUDGMENT_PREVIEW_ZOOM: f32 = 0.225;
/// Zoom factor for combo-font number previews.
pub(super) const COMBO_PREVIEW_ZOOM: f32 = 0.45;

/// Pixel size of one logical noteskin arrow used to compute preview scale.
pub(super) const NOTESKIN_PREVIEW_ARROW_PIXEL_SIZE: f32 = 64.0;
/// Scale applied to noteskin preview sprites relative to their natural size.
pub(super) const NOTESKIN_PREVIEW_SCALE: f32 = 0.4;

/// Underline thickness for multi-select row indicators (16:9 / 16:10 widescale).
pub(super) fn underline_thickness() -> f32 {
    widescale(2.0, 2.5).round().max(1.0)
}

/// Vertical pixel offset between a row's text baseline and its underline.
pub(super) fn underline_offset() -> f32 {
    widescale(3.0, 4.0)
}

/// Border width for the cursor / selection ring drawn around a row's
/// active choice.
pub(super) fn selection_border_width() -> f32 {
    widescale(2.0, 2.5)
}

/// Simply Love / Arrow Cloud offset stacked P1/P2 cursors by one pixel.
#[inline(always)]
pub(super) const fn cursor_stack_y(active: [bool; PLAYER_SLOTS], player_idx: usize) -> f32 {
    if !active[P1] || !active[P2] {
        return 0.0;
    }
    if player_idx == P2 { 1.0 } else { -1.0 }
}

/// Resolve the texture key for a player's currently-selected choice
/// from a fixed list of texture choices, returning `None` for "None".
pub(super) fn select_preview_texture<'a>(
    row: &Row,
    player_idx: usize,
    choices: &'a [deadlib_assets::TextureChoice],
) -> Option<&'a Arc<str>> {
    choices
        .get(row.selected_choice_index[player_idx])
        .and_then(|choice| {
            if choice.key.eq_ignore_ascii_case("None") {
                None
            } else {
                deadsync_assets::textures::resolve_texture_choice_entry(
                    Some(choice.key.as_ref()),
                    choices,
                )
                .map(|choice| &choice.key)
            }
        })
}

/// Project a bitmask row's stored bits into choice-index bits for underlining.
/// Returns `None` when the row does not use bitmask behavior.
pub(super) fn multi_select_mask(state: &State, row: &Row, player_idx: usize) -> Option<u16> {
    let RowBehavior::Bitmask(BitmaskBinding::Generic { init, writeback }) = row.behavior else {
        return None;
    };
    let active_bits = (init.get_active)(&state.option_masks[player_idx]);
    Some(
        writeback
            .bit_mapping
            .active_choice_bits(active_bits, row.choices.len()),
    )
}

/// Remove and return the lowest active choice index from a bounded UI mask.
#[inline(always)]
pub(super) const fn take_active_choice(mask: &mut u16) -> Option<usize> {
    if *mask == 0 {
        return None;
    }
    let choice_idx = mask.trailing_zeros() as usize;
    *mask &= *mask - 1;
    Some(choice_idx)
}

/// Draw multi-select underlines for one row: one underline beneath each
/// choice whose corresponding bit is set in the per-player active mask.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_multi_select_underlines(
    actors: &mut Vec<Actor>,
    state: &State,
    row: &Row,
    active: [bool; PLAYER_SLOTS],
    choice_left_x: f32,
    x_offsets: &[f32],
    widths: &[f32],
    clip_x: [f32; 2],
    current_row_y: f32,
    text_h: f32,
    a: f32,
) {
    let line_thickness = underline_thickness();
    let offset = underline_offset();
    let scale = inline_choice_scale(row);
    let underline_base_y = (text_h * scale).mul_add(0.5, current_row_y) + offset;
    let underline_y = |player_idx: usize| {
        if active[P1] && active[P2] {
            (player_idx as f32).mul_add(line_thickness + 1.0, underline_base_y)
        } else {
            underline_base_y
        }
    };
    for player_idx in active_player_indices(active) {
        let Some(mut mask) = multi_select_mask(state, row, player_idx) else {
            continue;
        };
        let underline_y = underline_y(player_idx);
        let mut line_color = color::decorative_rgba(player_color_index(state, player_idx));
        line_color[3] *= a;
        while let Some(idx) = take_active_choice(&mut mask) {
            if x_offsets.get(idx).is_some() {
                let [offset_x, offset_y] = inline_choice_position(row, idx);
                let underline_y = underline_y + offset_y;
                let draw_w = widths.get(idx).copied().unwrap_or(40.0) * scale;
                let Some([sel_x, underline_w]) =
                    clip_span(choice_left_x + offset_x, draw_w.ceil(), clip_x)
                else {
                    continue;
                };
                actors.push(act!(quad:
                    align(0.0, 0.5):
                    xy(sel_x, underline_y):
                    zoomto(underline_w, line_thickness):
                    diffuse(line_color[0], line_color[1], line_color[2], line_color[3]):
                    z(Z_ROW_FOREGROUND)
                ));
            }
        }
    }
}

/// Draw a single-select underline for one row: one underline under each
/// active player's chosen value.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_single_select_underline(
    actors: &mut Vec<Actor>,
    state: &State,
    row: &Row,
    active: [bool; PLAYER_SLOTS],
    choice_left_x: f32,
    x_offsets: &[f32],
    widths: &[f32],
    clip_x: [f32; 2],
    current_row_y: f32,
    text_h: f32,
    a: f32,
) {
    let line_thickness = underline_thickness();
    let offset = underline_offset();
    let underline_base_y = text_h.mul_add(0.5, current_row_y) + offset;
    let underline_y = |player_idx: usize| {
        if active[P1] && active[P2] {
            (player_idx as f32).mul_add(line_thickness + 1.0, underline_base_y)
        } else {
            underline_base_y
        }
    };
    for player_idx in active_player_indices(active) {
        let idx = row.selected_choice_index[player_idx].min(widths.len().saturating_sub(1));
        if let Some(sel_x) = x_offsets.get(idx).map(|offset| choice_left_x + offset) {
            let draw_w = widths.get(idx).copied().unwrap_or(40.0);
            let Some([sel_x, underline_w]) = clip_span(sel_x, draw_w.ceil(), clip_x) else {
                continue;
            };
            let underline_y = underline_y(player_idx);
            let mut line_color = color::decorative_rgba(player_color_index(state, player_idx));
            line_color[3] *= a;
            actors.push(act!(quad:
                align(0.0, 0.5):
                xy(sel_x, underline_y):
                zoomto(underline_w, line_thickness):
                diffuse(line_color[0], line_color[1], line_color[2], line_color[3]):
                z(Z_ROW_FOREGROUND)
            ));
        }
    }
}

/// Color palette index for a player's underline / cursor.
pub(super) const fn player_color_index(state: &State, player_idx: usize) -> i32 {
    if player_idx == P2 {
        state.active_color_index - 2
    } else {
        state.active_color_index
    }
}

/// Current animated cursor rectangle for a player (center xy + size),
/// or `None` if the player is inactive or the cursor isn't initialised yet.
pub(super) fn cursor_for_player(state: &State, player_idx: usize) -> Option<(f32, f32, f32, f32)> {
    if player_idx >= PLAYER_SLOTS || !state.pane().cursor_initialized[player_idx] {
        return None;
    }
    let pane = state.pane();
    let t = pane.cursor_t[player_idx].clamp(0.0, 1.0);
    let r = CursorRect::lerp(pane.cursor_from[player_idx], pane.cursor_to[player_idx], t);
    Some((r.x, r.y, r.w, r.h))
}

/// Draw the 4-sided cursor ring around each active player's selected
/// option in row `item_idx`. No-ops for players whose cursor isn't on
/// this row or hasn't been initialised yet.
pub(super) fn draw_cursor_ring(
    actors: &mut Vec<Actor>,
    state: &State,
    active: [bool; PLAYER_SLOTS],
    item_idx: usize,
    a: f32,
) {
    draw_cursor_ring_clipped(actors, state, active, item_idx, a, None);
}

/// [`draw_cursor_ring`] limited to the horizontal span `clip_x`, for
/// scrolled inline rows whose cursors can sit past the row frame.
pub(super) fn draw_cursor_ring_clipped(
    actors: &mut Vec<Actor>,
    state: &State,
    active: [bool; PLAYER_SLOTS],
    item_idx: usize,
    a: f32,
    clip_x: Option<[f32; 2]>,
) {
    let border_w = selection_border_width();
    for player_idx in active_player_indices(active) {
        if state.pane().selected_row[player_idx] != item_idx {
            continue;
        }
        let Some((center_x, center_y, ring_w, ring_h)) = cursor_for_player(state, player_idx)
        else {
            continue;
        };
        let center_y = center_y + cursor_stack_y(active, player_idx);

        let left = ring_w.mul_add(-0.5, center_x);
        let right = ring_w.mul_add(0.5, center_x);
        let top = ring_h.mul_add(-0.5, center_y);
        let bottom = ring_h.mul_add(0.5, center_y);
        let [clip_left, clip_right] = clip_x.unwrap_or([f32::NEG_INFINITY, f32::INFINITY]);
        let Some([edge_x, edge_w]) = clip_span(left, ring_w, [clip_left, clip_right]) else {
            continue;
        };
        let mut ring_color = color::decorative_rgba(player_color_index(state, player_idx));
        ring_color[3] *= a;

        actors.push(act!(quad:
            align(0.0, 0.5): xy(edge_x, border_w.mul_add(0.5, top)):
            zoomto(edge_w, border_w):
            diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
            z(Z_ROW_FOREGROUND)
        ));
        actors.push(act!(quad:
            align(0.0, 0.5): xy(edge_x, border_w.mul_add(-0.5, bottom)):
            zoomto(edge_w, border_w):
            diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
            z(Z_ROW_FOREGROUND)
        ));
        if left >= clip_left {
            actors.push(act!(quad:
                align(0.5, 0.5): xy(border_w.mul_add(0.5, left), f32::midpoint(top, bottom)):
                zoomto(border_w, ring_h):
                diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                z(Z_ROW_FOREGROUND)
            ));
        }
        if right <= clip_right {
            actors.push(act!(quad:
                align(0.5, 0.5): xy(border_w.mul_add(-0.5, right), f32::midpoint(top, bottom)):
                zoomto(border_w, ring_h):
                diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                z(Z_ROW_FOREGROUND)
            ));
        }
    }
}

/// Intersect the span starting at `x` with width `w` against `[left, right]`,
/// returning the visible `[x, w]` or `None` when nothing remains.
#[inline(always)]
pub(super) fn clip_span(x: f32, w: f32, [left, right]: [f32; 2]) -> Option<[f32; 2]> {
    let start = x.max(left);
    let end = (x + w).min(right);
    (end > start).then_some([start, end - start])
}

/// Render the inline-choices block for one row: every choice laid out
/// horizontally, with multi-select or single-select underline, the
/// optional cursor ring, the optional Arcade `next row` label, and
/// the choice texts themselves.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_inline_choices(
    actors: &mut Vec<Actor>,
    rc: &RowCtx,
    show_arcade_next_row: bool,
    choice_inner_left: f32,
) {
    let value_zoom = INLINE_CHOICE_VALUE_ZOOM * inline_choice_scale(rc.row);
    let next_row_item = show_arcade_next_row
        .then(|| arcade_next_row_layout(rc.fc.state, rc.item_idx, rc.fc.asset_manager));
    debug_assert!(
        rc.fc.state.pane().choice_layout_ready
            && rc.row.choice_widths.len() == rc.row.choices.len()
            && rc.row.choice_offsets.len() == rc.row.choices.len()
            && rc.row.choice_height > 0.0,
        "inline choice geometry must be prepared before actor construction"
    );
    let widths = rc.row.choice_widths.as_ref();
    let x_offsets = rc.row.choice_offsets.as_ref();
    let text_h = rc.row.choice_height;
    // Rows wider than the frame scroll horizontally and clip at its edges.
    // A `<` / `>` hint marks each edge that hides choices, and text is
    // clipped short of it.
    let max_scroll = inline_row_max_scroll(rc.fc.state, rc.item_idx, rc.row);
    let overflows = max_scroll > 0.0;
    let scroll = inline_row_scroll(rc.fc.state, rc.item_idx);
    let [hidden_left, hidden_right] = inline_row_hidden_edges(scroll, max_scroll);
    let view_left = choice_inner_left;
    let view_right = inline_choice_view_right();
    let choice_inner_left = choice_inner_left - scroll;
    let text_clip_x = if overflows {
        [
            if hidden_left {
                view_left + SCROLL_HINT_SLOT
            } else {
                view_left - INLINE_SPACING * 0.5
            },
            if hidden_right {
                view_right - SCROLL_HINT_SLOT
            } else {
                view_right + INLINE_SPACING * 0.5
            },
        ]
    } else {
        [f32::NEG_INFINITY, f32::INFINITY]
    };
    let ring_clip_x = overflows.then(|| {
        let left = next_row_item.map_or(view_left, |(next_row_x, _, _)| next_row_x);
        [left - INLINE_SPACING, rc.fc.row_left + rc.fc.row_width]
    });
    // Draw underline under rc.fc.active options:
    // - For normal rows: underline the currently selected choice.
    // - For Scroll rc.row: underline each enabled scroll mode (multi-select).
    // - For FA+ Options rc.row: underline each enabled FA+ toggle (multi-select).
    if matches!(rc.row.behavior, RowBehavior::Bitmask(_)) {
        draw_multi_select_underlines(
            actors,
            rc.fc.state,
            rc.row,
            rc.fc.active,
            choice_inner_left,
            x_offsets,
            widths,
            text_clip_x,
            rc.current_row_y,
            text_h,
            rc.a,
        );
    } else {
        draw_single_select_underline(
            actors,
            rc.fc.state,
            rc.row,
            rc.fc.active,
            choice_inner_left,
            x_offsets,
            widths,
            text_clip_x,
            rc.current_row_y,
            text_h,
            rc.a,
        );
    }
    // Draw the 4-sided cursor ring around the selected option when this rc.row is rc.fc.active.
    if !widths.is_empty() {
        draw_cursor_ring_clipped(
            actors,
            rc.fc.state,
            rc.fc.active,
            rc.item_idx,
            rc.a,
            ring_clip_x,
        );
    }
    // Draw each option's text (rc.fc.active rc.row: all white; inactive: #808080)
    if let Some((next_row_x, _, _)) = next_row_item {
        let next_row_color = if rc.is_active {
            [1.0, 1.0, 1.0, rc.a]
        } else {
            rc.sl_gray
        };
        actors.push(act!(text: font("miso"): settext(ARCADE_NEXT_ROW_TEXT):
            align(0.0, 0.5): xy(next_row_x, rc.current_row_y): zoom(value_zoom):
            diffuse(
                next_row_color[0],
                next_row_color[1],
                next_row_color[2],
                next_row_color[3]
            ):
            z(Z_ROW_FOREGROUND)
        ));
    }
    let color_rgba = if rc.is_active {
        [1.0, 1.0, 1.0, rc.a]
    } else {
        rc.sl_gray
    };
    for (hidden, hint, align_x, x) in [
        (hidden_left, "<", 0.0, view_left),
        (hidden_right, ">", 1.0, view_right),
    ] {
        if hidden {
            actors.push(act!(text: font("miso"): settext(hint):
                align(align_x, 0.5): xy(x, rc.current_row_y): zoom(value_zoom):
                diffuse(color_rgba[0], color_rgba[1], color_rgba[2], color_rgba[3]):
                z(Z_ROW_FOREGROUND)
            ));
        }
    }
    for (idx, text) in rc.row.choices.iter().enumerate() {
        let [offset_x, offset_y] = inline_choice_position(rc.row, idx);
        let x = choice_inner_left + offset_x;
        let w = widths.get(idx).copied().unwrap_or(0.0);
        if clip_span(x, w, text_clip_x).is_none() {
            continue;
        }
        let mut actor = act!(text: font("miso"): settext(text.clone()):
            align(0.0, 0.5): xy(x, rc.current_row_y + offset_y): zoom(value_zoom):
            diffuse(color_rgba[0], color_rgba[1], color_rgba[2], color_rgba[3]):
            z(Z_ROW_FOREGROUND)
        );
        if overflows
            && (x < text_clip_x[0] || x + w > text_clip_x[1])
            && let Actor::Text { clip, .. } = &mut actor
        {
            let [clip_left, clip_right] = text_clip_x;
            *clip = Some([
                clip_left,
                rc.current_row_y - ROW_HEIGHT * 0.5,
                clip_right - clip_left,
                ROW_HEIGHT,
            ]);
        }
        actors.push(actor);
    }
}

/// Render the single-value text + optional per-row preview block:
/// the chosen value text, its underline and cursor ring, the optional
/// P2 mirror, plus per-RowId preview sprites/text (judgment, hold,
/// noteskin, mineskin, receptor, explosion, combo).
pub(super) fn draw_single_value_with_preview(actors: &mut Vec<Actor>, rc: &RowCtx) {
    let primary_player_idx = if rc.fc.active[P1] { P1 } else { P2 };
    draw_cached_value_text(actors, rc, primary_player_idx);
    if let Some(draw) = option_preview(rc.row.id) {
        let preview = PreviewCtx {
            state: rc.fc.state,
            row: rc.row,
            preview_x: rc.fc.preview_x,
            current_row_y: rc.current_row_y,
            a: rc.a,
        };
        draw(actors, &preview, primary_player_idx);
    }
}

struct PreviewCtx<'a> {
    state: &'a State,
    row: &'a Row,
    preview_x: [f32; PLAYER_SLOTS],
    current_row_y: f32,
    a: f32,
}

impl PreviewCtx<'_> {
    fn both_sides(&self) -> bool {
        self.state.active == [true, true]
    }
}

type DrawOptionPreview = fn(&mut Vec<Actor>, &PreviewCtx<'_>, usize);

fn option_preview(id: RowId) -> Option<DrawOptionPreview> {
    Some(match id {
        RowId::JudgmentFont => draw_judgment_preview,
        RowId::HoldJudgment => draw_hold_preview,
        RowId::HeldGraphic => draw_held_graphic_preview,
        RowId::NoteSkin
        | RowId::MineSkin
        | RowId::SkinMineSize
        | RowId::ReceptorSkin
        | RowId::TapExplosionSkin => draw_noteskin_family_preview,
        id if super::pack_options::slot_for_row(id).is_some() => draw_noteskin_family_preview,
        RowId::ComboFont => draw_combo_preview,
        RowId::HeartRateMonitor => draw_heart_rate_preview,
        _ => return None,
    })
}

fn draw_heart_rate_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, primary_player_idx: usize) {
    draw_player_heart_rate_preview(actors, rc, primary_player_idx);
    if rc.both_sides() && primary_player_idx != P2 {
        draw_player_heart_rate_preview(actors, rc, P2);
    }
}

fn draw_player_heart_rate_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, player_idx: usize) {
    if rc.state.heart_rate_device_ids[player_idx].is_none() {
        return;
    }
    let reading = rc.state.heart_rate_readings[player_idx];
    let mut rgba = color::decorative_rgba(player_color_index(rc.state, player_idx));
    rgba[3] = if reading.connected { rc.a } else { rc.a * 0.45 };
    let bpm = reading.bpm.unwrap_or(0);
    let pulse =
        crate::screens::components::shared::heart_rate::pulse_scale(rc.state.preview_time, bpm);
    let center_x = rc.preview_x[player_idx];
    let heart_width = 22.0 * pulse;
    let heart_height = 18.7 * pulse;
    actors.push(act!(sprite("heart.png"):
        align(0.5, 0.5): xy(center_x - 10.0, rc.current_row_y):
        zoomto(heart_width, heart_height):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(Z_ROW_FOREGROUND + 1)
    ));
    let text = crate::screens::components::shared::heart_rate::text(reading.bpm);
    actors.push(act!(text:
        font("miso"): settext(text): align(0.0, 0.5): horizalign(left):
        xy(center_x + 9.0, rc.current_row_y): zoom(1.0):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(Z_ROW_FOREGROUND + 1)
    ));
}

fn option_value<'a>(state: &'a State, row: &'a Row, player: usize) -> (&'a TextContent, f32) {
    if row.id == RowId::SpeedMod {
        let value = speed_value(state, player);
        return (&value.text, value.value_draw_width);
    }
    let index = if row.id == RowId::TypeOfSpeedMod {
        state.speed_mod[player].mod_type.choice_index()
    } else {
        row.selected_choice_index[player]
    }
    .min(row.choices.len().saturating_sub(1));
    (&row.choices[index], row.choice_widths[index])
}

fn draw_cached_value_text(actors: &mut Vec<Actor>, rc: &RowCtx, primary_player_idx: usize) {
    debug_assert!(rc.fc.state.pane().choice_layout_ready);
    debug_assert_eq!(rc.row.choice_widths.len(), rc.row.choices.len());
    debug_assert!(rc.row.choice_height > 0.0);
    let mut choice_center_x = rc.fc.option_column_x[primary_player_idx];
    if rc.row.id == RowId::MusicRate {
        let item_col_left = rc.fc.row_left + TITLE_BG_WIDTH;
        choice_center_x = (rc.fc.row_width - TITLE_BG_WIDTH).mul_add(0.5, item_col_left);
    }
    let choice_color = if rc.is_active {
        [1.0, 1.0, 1.0, rc.a]
    } else {
        rc.sl_gray
    };
    let value_zoom = INLINE_CHOICE_VALUE_ZOOM;
    let display = |player_idx: usize| {
        if arcade_row_focuses_next_row(rc.fc.state, player_idx, rc.item_idx) {
            let [width, _] = arcade_next_row_size(rc.fc.state, rc.fc.asset_manager);
            return (TextContent::Static(ARCADE_NEXT_ROW_TEXT), width);
        }
        let (text, width) = option_value(rc.fc.state, rc.row, player_idx);
        (text.clone(), width)
    };

    let (content, draw_w) = display(primary_player_idx);
    let draw_h = rc.row.choice_height;
    actors.push(act!(text: font("miso"): settext(content):
        align(0.5, 0.5): xy(choice_center_x, rc.current_row_y): zoom(value_zoom):
        diffuse(choice_color[0], choice_color[1], choice_color[2], choice_color[3]):
        z(Z_ROW_FOREGROUND)
    ));
    let line_thickness = underline_thickness();
    let underline_y = draw_h.mul_add(0.5, rc.current_row_y) + underline_offset();
    let mut line_color =
        color::decorative_rgba(player_color_index(rc.fc.state, primary_player_idx));
    line_color[3] *= rc.a;
    actors.push(act!(quad:
        align(0.0, 0.5):
        xy(draw_w.mul_add(-0.5, choice_center_x), underline_y):
        zoomto(draw_w.ceil(), line_thickness):
        diffuse(line_color[0], line_color[1], line_color[2], line_color[3]):
        z(Z_ROW_FOREGROUND)
    ));

    if rc.fc.show_p2 && rc.row.id != RowId::MusicRate {
        let (content, draw_w) = display(P2);
        let center_x = rc.fc.option_column_x[P2];
        actors.push(act!(text: font("miso"): settext(content):
            align(0.5, 0.5): xy(center_x, rc.current_row_y): zoom(value_zoom):
            diffuse(choice_color[0], choice_color[1], choice_color[2], choice_color[3]):
            z(Z_ROW_FOREGROUND)
        ));
        let mut line_color = color::decorative_rgba(player_color_index(rc.fc.state, P2));
        line_color[3] *= rc.a;
        actors.push(act!(quad:
            align(0.0, 0.5):
            xy(draw_w.mul_add(-0.5, center_x), underline_y):
            zoomto(draw_w.ceil(), line_thickness):
            diffuse(line_color[0], line_color[1], line_color[2], line_color[3]):
            z(Z_ROW_FOREGROUND)
        ));
    }
    draw_cursor_ring(actors, rc.fc.state, rc.fc.active, rc.item_idx, rc.a);
}

fn draw_judgment_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, primary_player_idx: usize) {
    if rc.row.id == RowId::JudgmentFont {
        let texture_for = |player_idx: usize| -> Option<&Arc<str>> {
            select_preview_texture(
                rc.row,
                player_idx,
                deadsync_assets::textures::judgment_texture_choices(),
            )
        };
        if let Some(texture) = texture_for(primary_player_idx) {
            actors.push(act!(sprite(texture):
                align(0.5, 0.5):
                xy(rc.preview_x[primary_player_idx], rc.current_row_y):
                setstate(0):
                zoom(JUDGMENT_PREVIEW_ZOOM):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
        }
        if rc.both_sides()
            && primary_player_idx != P2
            && let Some(texture) = texture_for(P2)
        {
            actors.push(act!(sprite(texture):
                align(0.5, 0.5):
                xy(rc.preview_x[P2], rc.current_row_y):
                setstate(0):
                zoom(JUDGMENT_PREVIEW_ZOOM):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
        }
    }
}

fn draw_hold_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, primary_player_idx: usize) {
    if rc.row.id == RowId::HoldJudgment {
        let texture_for = |player_idx: usize| -> Option<&Arc<str>> {
            select_preview_texture(
                rc.row,
                player_idx,
                deadsync_assets::textures::hold_judgment_texture_choices(),
            )
        };
        let draw_hold_preview = |texture: &Arc<str>, center_x: f32, actors: &mut Vec<Actor>| {
            let zoom = JUDGMENT_PREVIEW_ZOOM;
            let tex_w = deadlib_assets::texture_dims(texture.as_ref())
                .map_or(128.0, |meta| meta.w.max(1) as f32);
            let center_offset = tex_w * zoom * 0.4;

            actors.push(act!(sprite(texture):
                align(0.5, 0.5):
                xy(center_x - center_offset, rc.current_row_y):
                setstate(0):
                zoom(zoom):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
            actors.push(act!(sprite(texture):
                align(0.5, 0.5):
                xy(center_x + center_offset, rc.current_row_y):
                setstate(1):
                zoom(zoom):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
        };
        if let Some(texture) = texture_for(primary_player_idx) {
            draw_hold_preview(texture, rc.preview_x[primary_player_idx], &mut *actors);
        }
        if rc.both_sides()
            && primary_player_idx != P2
            && let Some(texture) = texture_for(P2)
        {
            draw_hold_preview(texture, rc.preview_x[P2], &mut *actors);
        }
    }
}

fn draw_held_graphic_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, primary_player_idx: usize) {
    if rc.row.id == RowId::HeldGraphic {
        let texture_for = |player_idx: usize| -> Option<&Arc<str>> {
            select_preview_texture(
                rc.row,
                player_idx,
                deadsync_assets::textures::held_miss_texture_choices(),
            )
        };
        if let Some(texture) = texture_for(primary_player_idx) {
            actors.push(act!(sprite(texture):
                align(0.5, 0.5):
                xy(rc.preview_x[primary_player_idx], rc.current_row_y):
                setstate(0):
                zoom(JUDGMENT_PREVIEW_ZOOM):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
        }
        if rc.both_sides()
            && primary_player_idx != P2
            && let Some(texture) = texture_for(P2)
        {
            actors.push(act!(sprite(texture):
                align(0.5, 0.5):
                xy(rc.preview_x[P2], rc.current_row_y):
                setstate(0):
                zoom(JUDGMENT_PREVIEW_ZOOM):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
        }
    }
}

pub(super) fn draw_thumb(
    actors: &mut Vec<Actor>,
    state: &State,
    thumb: &super::pack_options::Thumb,
    center: [f32; 2],
    size: f32,
    alpha: f32,
    z: i16,
) {
    draw_live_preview(
        actors,
        state,
        &thumb.name,
        thumb.part,
        center,
        size,
        alpha,
        z,
    );
}

fn draw_noteskin_family_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, _: usize) {
    for player in active_player_indices(rc.state.active) {
        let first = actors.len();
        let state = rc.state;
        let options = &state.player_options[player];
        let center = rc.preview_x[player];
        match rc.row.id {
            RowId::NoteSkin => {
                request_preview(state, options.noteskin.as_str(), 0);
                if let Some(skin) = ready_preview(state, options.noteskin.as_str(), 0) {
                    draw_noteskin_preview(actors, rc, skin, center);
                }
            }
            RowId::ReceptorSkin => {
                let name = options
                    .receptor_noteskin
                    .as_ref()
                    .unwrap_or(&options.noteskin);
                request_preview(state, name.as_str(), 1);
                if let Some(skin) = ready_preview(state, name.as_str(), 1) {
                    draw_receptor_preview(actors, rc, skin, center);
                }
            }
            RowId::MineSkin | RowId::SkinMineSize => {
                let name = options.mine_noteskin.as_ref().unwrap_or(&options.noteskin);
                let size = NOTESKIN_PREVIEW_ARROW_PIXEL_SIZE * NOTESKIN_PREVIEW_SCALE;
                let size = if rc.row.id == RowId::SkinMineSize {
                    size * options.mine_size_percent.clamp(10, 200) as f32 / 200.0
                } else {
                    size
                };
                draw_live_preview(
                    actors,
                    state,
                    name.as_str(),
                    8,
                    [center, rc.current_row_y],
                    size,
                    rc.a,
                    Z_ROW_PREVIEW,
                );
            }
            _ => {
                if let Some(thumb) = state.pack_menu.preview(player, rc.row.id) {
                    draw_thumb(
                        actors,
                        state,
                        thumb,
                        [center, rc.current_row_y],
                        32.0,
                        rc.a,
                        Z_ROW_PREVIEW,
                    );
                }
            }
        }
        if !state.search.is_open()
            && state
                .pane()
                .row_map
                .display_order()
                .get(state.pane().selected_row[player])
                == Some(&rc.row.id)
        {
            let focused = if rc.row.id == RowId::NoteSkin {
                Some((options.noteskin.as_str(), 0))
            } else {
                state
                    .pack_menu
                    .preview(player, rc.row.id)
                    .map(|thumb| (thumb.name.as_ref(), thumb.part))
            };
            if let Some((name, part)) = focused {
                request_preview_priority(state, name, part, NoteskinPreviewPriority::Focused);
                state.pack_menu.request_neighbors(state, player, rc.row);
            }
        }
        let width = if matches!(rc.row.id, RowId::NoteSkin | RowId::ReceptorSkin) {
            96.0
        } else {
            40.0
        };
        fit_preview(
            &mut actors[first..],
            [center, rc.current_row_y],
            [width, 32.0],
            !matches!(rc.row.id, RowId::MineSkin | RowId::SkinMineSize),
        );
    }
}

fn draw_combo_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, primary_player_idx: usize) {
    if rc.row.id == RowId::ComboFont {
        let combo_text = TextContent::inline_u32(rc.state.combo_preview_count);
        let combo_zoom = COMBO_PREVIEW_ZOOM;
        // Choice indices are fixed by construction order:
        // 0=Wendy, 1=ArialRounded, 2=Asap, 3=BebasNeue, 4=SourceCode,
        // 5=Work, 6=WendyCursed, 7=Mega, 8=Unprofessional, 9=None
        let combo_font_for = |idx: usize| -> Option<&'static str> {
            match idx {
                0 => Some("wendy_combo"),
                1 => Some("combo_arial_rounded"),
                2 => Some("combo_asap"),
                3 => Some("combo_bebas_neue"),
                4 => Some("combo_source_code"),
                5 => Some("combo_work"),
                6 => Some("combo_wendy_cursed"),
                7 => Some("combo_mega"),
                8 => Some("combo_unprofessional"),
                _ => None,
            }
        };
        let p1_choice_idx = rc.row.selected_choice_index[primary_player_idx]
            .min(rc.row.choices.len().saturating_sub(1));
        if let Some(font_name) = combo_font_for(p1_choice_idx) {
            actors.push(act!(text:
                font(font_name): settext(combo_text.clone()):
                align(0.5, 0.5):
                xy(rc.preview_x[primary_player_idx], rc.current_row_y):
                zoom(combo_zoom): horizalign(center):
                diffuse(1.0, 1.0, 1.0, rc.a):
                z(Z_ROW_PREVIEW)
            ));
        }
        if rc.both_sides() && primary_player_idx != P2 {
            let p2_choice_idx =
                rc.row.selected_choice_index[P2].min(rc.row.choices.len().saturating_sub(1));
            if let Some(font_name) = combo_font_for(p2_choice_idx) {
                actors.push(act!(text:
                    font(font_name): settext(combo_text):
                    align(0.5, 0.5):
                    xy(rc.preview_x[P2], rc.current_row_y):
                    zoom(combo_zoom): horizalign(center):
                    diffuse(1.0, 1.0, 1.0, rc.a):
                    z(Z_ROW_PREVIEW)
                ));
            }
        }
    }
}

const DANCE_PREVIEW_ARROWS: [(usize, f32, f32); 4] =
    [(0, 0.0, -1.5), (1, 1.0, -0.5), (2, 3.0, 0.5), (3, 2.0, 1.5)];
const PUMP_PREVIEW_ARROWS: [(usize, f32, f32); 5] = [
    (0, 0.0, -2.0),
    (1, 1.0, -1.0),
    (2, 2.0, 0.0),
    (3, 3.0, 1.0),
    (4, 4.0, 2.0),
];

pub(super) const fn preview_arrows(num_cols: usize) -> &'static [(usize, f32, f32)] {
    if matches!(num_cols, 5 | 10) {
        &PUMP_PREVIEW_ARROWS
    } else {
        &DANCE_PREVIEW_ARROWS
    }
}

fn draw_noteskin_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, ns: &Noteskin, center_x: f32) {
    let target_height = NOTESKIN_PREVIEW_ARROW_PIXEL_SIZE * NOTESKIN_PREVIEW_SCALE;
    let state = rc.state;
    for &(col, quant_idx, x_mult) in preview_arrows(ns.column_xs.len()) {
        let x = x_mult.mul_add(target_height, center_x);
        let note_idx = col * NUM_QUANTIZATIONS + quant_idx as usize;
        noteskin_draw::draw_noteskin_note(
            actors,
            ns,
            NoteAnimPart::Tap,
            note_idx,
            quant_idx,
            [x, rc.current_row_y],
            target_height,
            rc.a,
            Z_ROW_PREVIEW,
            state.preview_time,
            state.preview_beat,
        );
    }
}

pub(super) fn draw_live_preview(
    actors: &mut Vec<Actor>,
    state: &State,
    name: &str,
    part: usize,
    center: [f32; 2],
    size: f32,
    alpha: f32,
    z: i16,
) -> bool {
    request_preview(state, name, part);
    let Some(skin) = ready_preview(state, name, part) else {
        return false;
    };
    let first = actors.len();
    // Leave room for tap-explosion zoom commands inside the fixed icon bounds.
    let target = if part == 6 { size * 0.9 } else { size };
    noteskin_draw::draw_skin_part(
        actors,
        skin,
        part,
        center,
        target,
        alpha,
        z,
        state.preview_time,
        state.preview_beat,
    );
    fit_preview(&mut actors[first..], center, [size, size], part != 8);
    true
}

/// Fit the complete animated geometry, including rotated sprites and model transforms.
/// Mines retain their authored pivot; recentering asymmetric rotating geometry
/// on its bounding box makes the stationary center drift around that pivot.
fn fit_preview(actors: &mut [Actor], center: [f32; 2], limit: [f32; 2], recenter: bool) {
    use deadlib_present::actors::SizeSpec;
    let mut min = deadlib_math::Vec2::splat(f32::INFINITY);
    let mut max = deadlib_math::Vec2::splat(f32::NEG_INFINITY);
    for actor in actors.iter() {
        match actor {
            Actor::Sprite {
                offset,
                size: [SizeSpec::Px(w), SizeSpec::Px(h)],
                scale,
                rot_z_deg,
                ..
            } => {
                let (sin, cos) = rot_z_deg.to_radians().sin_cos();
                let w = (w * scale[0]).abs();
                let h = (h * scale[1]).abs();
                let half =
                    deadlib_math::Vec2::new(cos.abs() * w + sin.abs() * h, sin.abs() * w + cos.abs() * h)
                        * 0.5;
                min = min.min(deadlib_math::Vec2::from(*offset) - half);
                max = max.max(deadlib_math::Vec2::from(*offset) + half);
            }
            Actor::TexturedMesh {
                offset,
                vertices,
                local_transform,
                ..
            } => {
                for vertex in vertices.iter() {
                    let p = local_transform
                        .project_point3(deadlib_math::Vec3::from(vertex.pos))
                        .truncate()
                        + deadlib_math::Vec2::from(*offset);
                    min = min.min(p);
                    max = max.max(p);
                }
            }
            _ => {}
        }
    }
    if !min.is_finite() || !max.is_finite() {
        return;
    }
    let origin = if recenter {
        (min + max) * 0.5
    } else {
        deadlib_math::Vec2::from(center)
    };
    let extent = ((max - origin).max(origin - min) * 2.0).max(deadlib_math::Vec2::splat(1.0));
    let scale = (limit[0] / extent.x).min(limit[1] / extent.y).min(1.0);
    for actor in actors {
        match actor {
            Actor::Sprite {
                offset,
                scale: zoom,
                ..
            } => {
                *offset = (deadlib_math::Vec2::from(center) + (deadlib_math::Vec2::from(*offset) - origin) * scale)
                    .to_array();
                zoom[0] *= scale;
                zoom[1] *= scale;
            }
            Actor::TexturedMesh {
                offset,
                local_transform,
                environment,
                ..
            } => {
                *offset = (deadlib_math::Vec2::from(center) + (deadlib_math::Vec2::from(*offset) - origin) * scale)
                    .to_array();
                let transform = deadlib_math::Mat4::from_scale(deadlib_math::Vec3::new(scale, scale, 1.0));
                *local_transform = transform * *local_transform;
                if let Some(environment) = environment {
                    environment.transform = transform * environment.transform;
                }
            }
            _ => {}
        }
    }
}

fn draw_receptor_preview(actors: &mut Vec<Actor>, rc: &PreviewCtx, skin: &Noteskin, center_x: f32) {
    let size = NOTESKIN_PREVIEW_ARROW_PIXEL_SIZE * NOTESKIN_PREVIEW_SCALE;
    let state = rc.state;
    for &(col, _, x_mult) in preview_arrows(skin.column_xs.len()) {
        noteskin_draw::draw_receptor_note(
            actors,
            skin,
            col,
            [x_mult.mul_add(size, center_x), rc.current_row_y],
            size,
            rc.a,
            Z_RECEPTOR_PREVIEW,
            state.preview_time,
            state.preview_beat,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_preview, preview_arrows};
    use crate::act;
    use deadlib_present::actors::{Actor, SizeSpec};

    #[test]
    fn wide_rotated_previews_fit_without_changing_aspect_ratio() {
        let mut actors = [act!(sprite("test/large"):
            align(0.5, 0.5): xy(180.0, 220.0):
            setsize(1000.0, 50.0): zoom(4.0): rotationz(90.0)
        )];
        fit_preview(&mut actors, [100.0, 100.0], [32.0, 32.0], true);
        let Actor::Sprite {
            offset,
            size: [SizeSpec::Px(width), SizeSpec::Px(_)],
            scale,
            ..
        } = &actors[0]
        else {
            panic!("sprite")
        };
        assert_eq!(*offset, [100.0, 100.0]);
        assert!((width * scale[0] - 32.0).abs() < 0.001);
        assert_eq!(scale[0], scale[1], "fit keeps the original aspect ratio");
    }

    #[test]
    fn mine_preview_keeps_pivot() {
        use deadsync_assets::noteskin::{ModelMesh, ModelVertex, test_model_slot};
        use std::sync::Arc;

        let mut slot = test_model_slot();
        slot.model = Some(Arc::new(ModelMesh {
            material: None,
            vertices: Arc::from(
                [[-24.0, -12.0, 0.0], [24.0, -12.0, 0.0], [0.0, 30.0, 90.0]].map(|pos| {
                    ModelVertex {
                        normal: [0.0; 3],
                        pos,
                        uv: [0.0; 2],
                        tex_matrix_scale: [1.0; 2],
                    }
                }),
            ),
            bounds: [-24.0, -12.0, 0.0, 24.0, 30.0, 90.0],
        }));
        let center = [100.0, 120.0];
        for rotation in [0.0, 30.0, 75.0, 150.0, 270.0] {
            let mut draw = slot.model_draw;
            draw.rot[2] = rotation;
            let mut actors = Vec::new();
            super::noteskin_draw::draw_preview_slot(
                &mut actors,
                &slot,
                draw,
                center,
                [48.0, 42.0],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                [1.0; 4],
                deadlib_render_core::BlendMode::Alpha,
                0,
            );
            actors.push(act!(sprite("test/core"):
                align(0.5, 0.5): xy(center[0], center[1]): setsize(8.0, 8.0)
            ));
            // A picker fit followed by the options row's second fit must keep
            // the pivot fixed even though the rotating bounds are asymmetric.
            fit_preview(&mut actors, center, [18.0; 2], false);
            fit_preview(&mut actors, center, [40.0, 32.0], false);
            let Actor::TexturedMesh {
                offset,
                vertices,
                local_transform,
                ..
            } = &actors[0]
            else {
                panic!("model preview");
            };
            assert_eq!(*offset, center);
            assert_eq!(
                local_transform.project_point3(deadlib_math::Vec3::ZERO),
                deadlib_math::Vec3::ZERO
            );
            for vertex in vertices.iter() {
                // Measure the projected geometry, including perspective W.
                let p = *local_transform * deadlib_math::Vec3::from(vertex.pos).extend(1.0);
                assert!((p.x / p.w).abs() <= 9.001, "rotation {rotation}");
                assert!((p.y / p.w).abs() <= 9.001, "rotation {rotation}");
            }
            let Actor::Sprite { offset, .. } = &actors[1] else {
                panic!("stationary core")
            };
            assert_eq!(*offset, center);
        }
    }

    #[test]
    fn preview_arrows_match_active_game_columns() {
        assert_eq!(
            preview_arrows(4)
                .iter()
                .map(|(col, _, _)| *col)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(
            preview_arrows(5)
                .iter()
                .map(|(col, _, _)| *col)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4]
        );
        assert_eq!(preview_arrows(10), preview_arrows(5));
    }
}
