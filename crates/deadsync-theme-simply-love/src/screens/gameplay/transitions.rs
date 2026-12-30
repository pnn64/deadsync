use super::*;

// --- TRANSITIONS ---
pub fn in_transition(
    state: Option<&State>,
    asset_manager: &dyn AssetView,
    is_restart: bool,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) -> (Vec<Actor>, f32) {
    in_transition_for(state, asset_manager, is_restart, visual_policy)
}

pub(super) fn in_transition_for(
    state: Option<&impl GameplayScreenView>,
    asset_manager: &dyn AssetView,
    is_restart: bool,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) -> (Vec<Actor>, f32) {
    let duration = if is_restart {
        TRANSITION_IN_RESTART_DURATION
    } else {
        TRANSITION_IN_DURATION
    };
    let Some(state) = state else {
        // Song initialization must finish before the entry animation begins.
        return (deadsync_assets::gameplay_presentation::loading_cover(), duration);
    };
    let presentation = state.presentation();
    if presentation.hide_song_intro {
        return (Vec::new(), duration);
    }
    if is_restart {
        let _ = intro_text_target_x(
            state,
            asset_manager,
            presentation.stage_intro_text.as_ref(),
            presentation.runtime_view.play_style,
            presentation.runtime_view.player_side,
            presentation.runtime_view.policy.center_single_notefield,
        );
        // SL/zmod parity: on a song restart, skip the splode + stage-text
        // splash and run only a brief fade-from-black so the first gameplay
        // frame doesn't pop in. The "RESTART N" label still appears in the
        // gameplay footer overlay.
        let actor = act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(1200):
            linear(TRANSITION_IN_RESTART_DURATION): alpha(0.0):
            linear(0.0): visible(false)
        );
        return (vec![actor], TRANSITION_IN_RESTART_DURATION);
    }
    let text = presentation.stage_intro_text.clone();
    let intro_color = color::decorative_rgba(state.player_color_index());
    let text_target_x = intro_text_target_x(
        state,
        asset_manager,
        text.as_ref(),
        presentation.runtime_view.play_style,
        presentation.runtime_view.player_side,
        presentation.runtime_view.policy.center_single_notefield,
    );
    let splode_tex = visual_policy.assets.effects.gameplayin_splode;
    let minisplode_tex = visual_policy.assets.effects.gameplayin_minisplode;
    let splode_zoom_scale = visual_styles::effect_zoom_scale(splode_tex);
    let minisplode_zoom_scale = visual_styles::effect_zoom_scale(minisplode_tex);
    let mut mirrored_splode = act!(sprite(splode_tex):
        align(0.5, 0.5): xy(screen_center_x(), screen_center_y()):
        diffuse(intro_color[0], intro_color[1], intro_color[2], 0.8):
        rotationz(-10.0): zoom(0.0):
        z(1201):
        sleep(0.4):
        decelerate(0.6): rotationz(0.0): zoom(1.3 * splode_zoom_scale): alpha(0.0)
    );
    if let Actor::Sprite { flip_x, .. } = &mut mirrored_splode {
        // Simply Love uses rotationy(180) here; in deadsync 2D parity this is horizontal mirroring.
        *flip_x = true;
    }

    let actors = vec![
        act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(1200):
            sleep(1.4):
            accelerate(0.6): alpha(0.0):
            linear(0.0): visible(false)
        ),
        act!(sprite(splode_tex):
            align(0.5, 0.5): xy(screen_center_x(), screen_center_y()):
            diffuse(intro_color[0], intro_color[1], intro_color[2], 0.9):
            rotationz(10.0): zoom(0.0):
            z(1201):
            sleep(0.4):
            linear(0.6): rotationz(0.0): zoom(1.1 * splode_zoom_scale): alpha(0.0)
        ),
        mirrored_splode,
        act!(sprite(minisplode_tex):
            align(0.5, 0.5): xy(screen_center_x(), screen_center_y()):
            diffuse(intro_color[0], intro_color[1], intro_color[2], 1.0):
            rotationz(10.0): zoom(0.0):
            z(1201):
            sleep(0.4):
            decelerate(0.8): rotationz(0.0): zoom(0.9 * minisplode_zoom_scale): alpha(0.0)
        ),
        act!(text:
            font(machine_font_key(visual_policy.machine_font, FontRole::Header)): settext(text):
            align(0.5, 0.5): xy(screen_center_x(), screen_center_y()):
            shadowlength(1.0):
            diffuse(1.0, 1.0, 1.0, 0.0):
            z(1202):
            accelerate(0.5): alpha(1.0):
            sleep(0.66):
            accelerate(0.33): zoom(0.4): xy(text_target_x, screen_height() - 30.0):
            sleep((TRANSITION_IN_DURATION - INTRO_TEXT_SETTLE_SECONDS).max(0.0))
        ),
    ];
    (actors, TRANSITION_IN_DURATION)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    let actor = act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.0):
        z(1200):
        sleep(TRANSITION_OUT_DELAY):
        linear(TRANSITION_OUT_FADE_DURATION): alpha(1.0)
    );
    (vec![actor], TRANSITION_OUT_DURATION)
}

pub fn push_song_lua_out(actors: &mut Vec<Actor>, stage: &ActiveGameplayStage) {
    if let Some(out) = stage.song_lua.out_transition() {
        push_song_lua_fade(actors, out.fade_progress());
    }
}

pub(super) fn push_song_lua_fade(actors: &mut Vec<Actor>, alpha: f32) {
    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, alpha): z(1200)
    ));
}

// --- DRAWING ---

pub fn begin_background_transition(
    state: &mut State,
    previous_texture_key: Arc<str>,
    transition_name: &str,
    start_time: f32,
) {
    state.presentation.background.begin_transition(previous_texture_key, transition_name, start_time);
}

pub(super) fn gameplay_header_rgba(color: deadlib_present::color::Color) -> [f32; 4] {
    if custom_gameplay_backdrop_enabled(color) {
        color.to_rgba()
    } else {
        [0.0, 0.0, 0.0, 0.85]
    }
}

