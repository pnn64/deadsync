use crate::TweenType;
use crate::script::{
    ScriptActorMod, ScriptCommand, ScriptControl, ScriptEffectMod, normalized_script_command,
    parse_script_actor_mod, parse_script_bool, parse_script_control, parse_script_effect_mod,
    parse_script_number, parse_script_sleep, parse_script_tween, split_script_token,
    tween_type_from_script_tween,
};
use deadlib_log::warn;
use std::collections::HashMap;

pub const ITG_TAP_EXPLOSION_WINDOWS: [&str; 7] = ["W1", "W2", "W3", "W4", "W5", "Miss", "Held"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExplosionAngle {
    Fixed(f32),
    Random { scale: f32, sample: u32 },
}

impl ExplosionAngle {
    fn value_at(self, seed: u64) -> f32 {
        match self {
            Self::Fixed(value) => value,
            Self::Random { scale, sample } => {
                // SplitMix64: each command gets an independent sample, stable
                // for the hit's lifetime without mutable RNG state or allocation.
                crate::script::script_random(seed, sample) * scale
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ExplosionState {
    pub zoom: f32,
    pub color: [f32; 4],
    pub rotation_z: ExplosionAngle,
    pub visible: bool,
}

impl Default for ExplosionState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            color: [1.0, 1.0, 1.0, 1.0],
            rotation_z: ExplosionAngle::Fixed(0.0),
            visible: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ExplosionSegment {
    pub duration: f32,
    pub tween: TweenType,
    pub start: ExplosionState,
    pub end_zoom: Option<f32>,
    pub end_color: Option<[f32; 4]>,
    pub end_rotation_z: Option<ExplosionAngle>,
    pub end_visible: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
pub struct GlowEffect {
    pub period: f32,
    pub color1: [f32; 4],
    pub color2: [f32; 4],
}

impl GlowEffect {
    fn color_at(&self, time: f32, base_alpha: f32) -> [f32; 4] {
        self.color_at_impl(time, base_alpha, true)
    }

    #[inline(always)]
    fn color_at_impl(&self, time: f32, base_alpha: f32, optimized: bool) -> [f32; 4] {
        if self.period <= f32::EPSILON || base_alpha <= f32::EPSILON {
            return [0.0, 0.0, 0.0, 0.0];
        }

        let phase = time / self.period;
        if !phase.is_finite() {
            return [0.0, 0.0, 0.0, 0.0];
        }

        const OPAQUE_WHITE: [f32; 4] = [1.0; 4];
        if optimized
            && base_alpha.is_finite()
            && self.color1 == OPAQUE_WHITE
            && self.color2 == OPAQUE_WHITE
        {
            return [1.0, 1.0, 1.0, base_alpha];
        }

        if optimized
            && self.color1 == self.color2
            && self
                .color1
                .iter()
                .all(|channel| *channel == 0.0 || *channel == 1.0)
        {
            let mut color = self.color1;
            color[3] *= base_alpha;
            return color;
        }

        let phase = phase.rem_euclid(1.0);
        let percent_between = ((phase + 0.25) * std::f32::consts::TAU)
            .sin()
            .mul_add(0.5, 0.5);

        let mut color = [0.0; 4];
        for (i, channel) in color.iter_mut().enumerate() {
            *channel =
                self.color1[i].mul_add(percent_between, self.color2[i] * (1.0 - percent_between));
        }
        color[3] *= base_alpha;
        color
    }
}

#[inline(always)]
const fn clamp_rgba_unit(color: [f32; 4]) -> [f32; 4] {
    [
        color[0].clamp(0.0, 1.0),
        color[1].clamp(0.0, 1.0),
        color[2].clamp(0.0, 1.0),
        color[3].clamp(0.0, 1.0),
    ]
}

#[derive(Debug, Clone, Copy)]
pub struct ExplosionVisualState {
    pub zoom: f32,
    pub diffuse: [f32; 4],
    pub glow: [f32; 4],
    pub rotation_z: f32,
    pub visible: bool,
}

#[derive(Debug, Clone)]
pub struct ExplosionAnimation {
    pub initial: ExplosionState,
    pub segments: Vec<ExplosionSegment>,
    pub glow: Option<GlowEffect>,
    pub blend_add: bool,
    pub animation_seconds: Option<f32>,
    /// Sprite states advance with the screen unless a hit explicitly seeks them.
    pub animation_uses_screen_clock: bool,
    /// Immediate Actor metadata, independent of tweens and render depth.
    /// ITGmania only reorders siblings when their ActorFrame explicitly sorts.
    pub draw_order: i32,
    pub parents: Vec<ExplosionAnimation>,
}

impl Default for ExplosionAnimation {
    fn default() -> Self {
        Self {
            initial: ExplosionState {
                zoom: 1.0,
                color: [1.0, 1.0, 1.0, 1.0],
                rotation_z: ExplosionAngle::Fixed(0.0),
                visible: true,
            },
            segments: vec![ExplosionSegment {
                duration: 0.3,
                tween: TweenType::Linear,
                start: ExplosionState {
                    zoom: 1.0,
                    color: [1.0, 1.0, 1.0, 1.0],
                    rotation_z: ExplosionAngle::Fixed(0.0),
                    visible: true,
                },
                end_zoom: Some(1.0),
                end_color: Some([1.0, 1.0, 1.0, 0.0]),
                end_rotation_z: None,
                end_visible: None,
            }],
            glow: None,
            blend_add: false,
            animation_seconds: None,
            animation_uses_screen_clock: false,
            draw_order: 0,
            parents: Vec::new(),
        }
    }
}

impl ExplosionAnimation {
    #[must_use]
    pub fn duration(&self) -> f32 {
        self.segments
            .iter()
            .map(|segment| segment.duration.max(0.0))
            .sum::<f32>()
            .max(0.0)
            .max(self.parents.iter().map(Self::duration).fold(0.0, f32::max))
    }

    #[must_use]
    pub fn state_at(&self, time: f32) -> ExplosionVisualState {
        self.state_at_clocks(time, time)
    }

    /// Tween age restarts on a hit; Actor::ResetEffectTimeIfDifferent preserves
    /// the glow clock when the same effect is commanded again.
    #[must_use]
    pub fn state_at_clocks(&self, time: f32, effect_time: f32) -> ExplosionVisualState {
        self.state_at_seeded(time, effect_time, 0)
    }

    /// The caller supplies a stable hit/layer seed; random rotation commands
    /// are sampled per hit, never per frame or at noteskin load.
    #[must_use]
    pub fn state_at_seeded(&self, time: f32, effect_time: f32, seed: u64) -> ExplosionVisualState {
        let mut state = self.local_state_at_seeded(time, effect_time, seed);
        for parent in &self.parents {
            let parent = parent.state_at_seeded(time, effect_time, seed);
            state.zoom *= parent.zoom;
            state.rotation_z += parent.rotation_z;
            state.visible &= parent.visible;
            for channel in 0..4 {
                state.diffuse[channel] *= parent.diffuse[channel];
            }
            state.glow[3] *= parent.diffuse[3];
        }
        state
    }

    fn local_state_at_seeded(
        &self,
        time: f32,
        effect_time: f32,
        seed: u64,
    ) -> ExplosionVisualState {
        if time.is_finite()
            && let Some(state) = self.canonical_fade_state_at(time)
        {
            return state;
        }

        let mut elapsed = time;
        let mut current = self.initial;

        for segment in &self.segments {
            let duration = segment.duration.max(0.0);
            if duration <= 0.0 {
                if let Some(zoom) = segment.end_zoom {
                    current.zoom = zoom;
                }
                if let Some(color) = segment.end_color {
                    current.color = color;
                }
                if let Some(rotation_z) = segment.end_rotation_z {
                    current.rotation_z = rotation_z;
                }
                if let Some(visible) = segment.end_visible {
                    current.visible = visible;
                }
                continue;
            }

            if elapsed >= duration {
                if let Some(zoom) = segment.end_zoom {
                    current.zoom = zoom;
                }
                if let Some(color) = segment.end_color {
                    current.color = color;
                }
                if let Some(rotation_z) = segment.end_rotation_z {
                    current.rotation_z = rotation_z;
                }
                if let Some(visible) = segment.end_visible {
                    current.visible = visible;
                }
                elapsed -= duration;
                continue;
            }

            let progress = (elapsed / duration).clamp(0.0, 1.0);
            let eased = segment.tween.ease(progress);

            let mut zoom = current.zoom;
            if let Some(target_zoom) = segment.end_zoom {
                zoom = (target_zoom - segment.start.zoom).mul_add(eased, segment.start.zoom);
            }

            let mut color = current.color;
            if let Some(target_color) = segment.end_color {
                let mut interpolated = current.color;
                for i in 0..4 {
                    interpolated[i] = (target_color[i] - segment.start.color[i])
                        .mul_add(eased, segment.start.color[i]);
                }
                color = interpolated;
            }
            let mut rotation_z = current.rotation_z.value_at(seed);
            if let Some(target_rotation_z) = segment.end_rotation_z {
                let start = segment.start.rotation_z.value_at(seed);
                rotation_z = (target_rotation_z.value_at(seed) - start).mul_add(eased, start);
            }

            let diffuse = color;
            let glow = self.glow.map_or([0.0, 0.0, 0.0, 0.0], |g| {
                g.color_at(effect_time, diffuse[3])
            });
            let visible = if progress >= 1.0 {
                segment.end_visible.unwrap_or(current.visible)
            } else {
                current.visible
            };

            return ExplosionVisualState {
                zoom,
                diffuse: clamp_rgba_unit(diffuse),
                glow: clamp_rgba_unit(glow),
                rotation_z,
                visible,
            };
        }

        let diffuse = current.color;
        let glow = self.glow.map_or([0.0, 0.0, 0.0, 0.0], |g| {
            g.color_at(effect_time, diffuse[3])
        });

        ExplosionVisualState {
            zoom: current.zoom,
            diffuse: clamp_rgba_unit(diffuse),
            glow: clamp_rgba_unit(glow),
            rotation_z: current.rotation_z.value_at(seed),
            visible: current.visible,
        }
    }

    fn canonical_fade_state_at(&self, time: f32) -> Option<ExplosionVisualState> {
        let [segment] = self.segments.as_slice() else {
            return None;
        };
        let target_color = segment.end_color?;
        if self.glow.is_some()
            || !matches!(segment.tween, TweenType::Linear)
            || self.initial.zoom != 1.0
            || self.initial.color != [1.0; 4]
            || !matches!(self.initial.rotation_z, ExplosionAngle::Fixed(v) if v.to_bits() == 0)
            || !self.initial.visible
            || segment.start.zoom != 1.0
            || segment.start.color != [1.0; 4]
            || !matches!(segment.start.rotation_z, ExplosionAngle::Fixed(v) if v.to_bits() == 0)
            || !segment.start.visible
            || segment.end_zoom != Some(1.0)
            || target_color[0] != 1.0
            || target_color[1] != 1.0
            || target_color[2] != 1.0
            || segment
                .end_rotation_z
                .is_some_and(|angle| !matches!(angle, ExplosionAngle::Fixed(v) if v.to_bits() == 0))
            || !matches!(segment.end_visible, None | Some(true))
        {
            return None;
        }

        let duration = segment.duration.max(0.0);
        if duration <= 0.0 || time > duration {
            return Some(ExplosionVisualState {
                zoom: 1.0,
                diffuse: [1.0, 1.0, 1.0, target_color[3].clamp(0.0, 1.0)],
                glow: [0.0; 4],
                rotation_z: 0.0,
                visible: true,
            });
        }

        let progress = (time / duration).clamp(0.0, 1.0);
        let eased = segment.tween.ease(progress);
        let alpha = (target_color[3] - 1.0).mul_add(eased, 1.0);
        Some(ExplosionVisualState {
            zoom: 1.0,
            diffuse: [1.0, 1.0, 1.0, alpha.clamp(0.0, 1.0)],
            glow: [0.0; 4],
            rotation_z: 0.0,
            visible: true,
        })
    }
}

struct PendingSegment {
    tween: TweenType,
    duration: f32,
    start: ExplosionState,
    target_zoom: Option<f32>,
    target_color: Option<[f32; 4]>,
    target_rotation_z: Option<ExplosionAngle>,
    target_visible: Option<bool>,
}

impl PendingSegment {
    const fn end_state(&self) -> ExplosionState {
        let mut end_state = self.start;
        if let Some(z) = self.target_zoom {
            end_state.zoom = z;
        }
        if let Some(color) = self.target_color {
            end_state.color = color;
        }
        if let Some(rotation_z) = self.target_rotation_z {
            end_state.rotation_z = rotation_z;
        }
        if let Some(visible) = self.target_visible {
            end_state.visible = visible;
        }
        end_state
    }

    const fn into_segment(self) -> ExplosionSegment {
        ExplosionSegment {
            duration: self.duration.max(0.0),
            tween: self.tween,
            start: self.start,
            end_zoom: self.target_zoom,
            end_color: self.target_color,
            end_rotation_z: self.target_rotation_z,
            end_visible: self.target_visible,
        }
    }
}

#[must_use]
pub fn parse_explosion_animation(script: &str) -> ExplosionAnimation {
    let script = normalized_script_command(script);
    parse_explosion_animation_parts([script.as_ref()])
}

pub(crate) fn parse_explosion_animation_with_init(
    init_command: Option<&str>,
    command: &str,
) -> Option<ExplosionAnimation> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let init_command = init_command
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if !command.contains("self:")
        && init_command.is_none_or(|init_command| !init_command.contains("self:"))
    {
        return Some(parse_explosion_animation_parts(
            init_command.into_iter().chain([command]),
        ));
    }

    itg_command_with_init(init_command, command)
        .as_deref()
        .map(parse_explosion_animation)
}

fn parse_explosion_animation_parts<'a>(
    scripts: impl IntoIterator<Item = &'a str>,
) -> ExplosionAnimation {
    parse_explosion_animation_parts_with_clock(
        scripts.into_iter().map(|script| (script, true)),
        false,
    )
}

fn parse_explosion_animation_parts_with_clock<'a>(
    scripts: impl IntoIterator<Item = (&'a str, bool)>,
    screen_clock: bool,
) -> ExplosionAnimation {
    let mut animation = ExplosionAnimation {
        initial: ExplosionState::default(),
        segments: Vec::new(),
        glow: None,
        blend_add: false,
        animation_seconds: None,
        animation_uses_screen_clock: screen_clock,
        draw_order: 0,
        parents: Vec::new(),
    };

    let mut current_state = ExplosionState::default();
    let mut initial_locked = false;
    let mut recognized_command = false;
    let mut rotation_sample = 0;
    let mut pending: Option<PendingSegment> = None;

    let finish_pending = |pending: &mut Option<PendingSegment>,
                          animation: &mut ExplosionAnimation,
                          current_state: &mut ExplosionState,
                          emit_segment: bool| {
        if let Some(segment) = pending.take() {
            let end_state = segment.end_state();
            if emit_segment {
                animation.segments.push(segment.into_segment());
            }
            *current_state = end_state;
        }
    };

    for (raw_token, hit_event) in scripts
        .into_iter()
        .flat_map(|(script, hit)| script.split(';').map(move |token| (token, hit)))
    {
        let token = raw_token.trim();
        if token.is_empty() {
            continue;
        }

        let Some(token) = split_script_token(token) else {
            continue;
        };
        let command = token.command();
        let args = token.args();

        // Sprite::rate forwards to the movie texture. Raster textures and
        // sprite-sheet state delays are unaffected, including pending tweens.
        if command == ScriptCommand::Rate {
            recognized_command = true;
            continue;
        }
        if command == ScriptCommand::DrawOrder {
            if let Some(order) = args.first().and_then(|arg| parse_script_number(arg)) {
                // Actor::SetDrawOrder writes an integer immediately, even
                // after linear/sleep. It does not flush or join the tween,
                // change Z, or automatically sort the enclosing ActorFrame.
                animation.draw_order = order as i32;
                recognized_command = true;
            }
            continue;
        }
        if command == ScriptCommand::SetSecondsIntoAnimation {
            if let Some(seconds) = args.first().and_then(|arg| parse_script_number(arg)) {
                // This setter executes immediately, even after linear/sleep.
                if hit_event {
                    animation.animation_seconds = Some(seconds);
                    animation.animation_uses_screen_clock = false;
                }
                recognized_command = true;
            }
            continue;
        }

        if let Some((tween, duration)) = parse_script_tween(command, args) {
            recognized_command = true;
            finish_pending(&mut pending, &mut animation, &mut current_state, true);
            pending = Some(PendingSegment {
                tween: tween_type_from_script_tween(tween),
                duration: duration.max(0.0),
                start: current_state,
                target_zoom: None,
                target_color: None,
                target_rotation_z: None,
                target_visible: None,
            });
            if !initial_locked {
                animation.initial = current_state;
                initial_locked = true;
            }
            continue;
        }
        if let Some(duration) = parse_script_sleep(command, args) {
            recognized_command = true;
            finish_pending(&mut pending, &mut animation, &mut current_state, true);
            animation.segments.push(ExplosionSegment {
                duration: duration.max(0.0),
                tween: TweenType::Linear,
                start: current_state,
                end_zoom: None,
                end_color: None,
                end_rotation_z: None,
                end_visible: None,
            });
            // Actor::Sleep adds a hold followed by a zero-duration destination.
            // A setter after sleep jumps at its end instead of fading across it.
            pending = Some(PendingSegment {
                tween: TweenType::Linear,
                duration: 0.0,
                start: current_state,
                target_zoom: None,
                target_color: None,
                target_rotation_z: None,
                target_visible: None,
            });
            if !initial_locked {
                animation.initial = current_state;
                initial_locked = true;
            }
            continue;
        }
        if let Some(control) = parse_script_control(command) {
            recognized_command = true;
            if control == ScriptControl::SetState && hit_event {
                animation.animation_uses_screen_clock = false;
            }
            match control {
                ScriptControl::FinishTweening => {
                    finish_pending(&mut pending, &mut animation, &mut current_state, false);
                }
                ScriptControl::StopTweening => {
                    pending = None;
                }
                ScriptControl::SetAllStateDelays => {}
                _ => finish_pending(&mut pending, &mut animation, &mut current_state, true),
            }
            continue;
        }
        if command == ScriptCommand::RotationZ
            && let Some(angle) = args
                .first()
                .and_then(|raw| parse_explosion_angle(raw, rotation_sample))
        {
            recognized_command = true;
            rotation_sample += 1;
            if let Some(segment) = pending.as_mut() {
                segment.target_rotation_z = Some(angle);
            } else {
                current_state.rotation_z = angle;
                if !initial_locked {
                    animation.initial = current_state;
                }
            }
            continue;
        }
        if let Some(mod_cmd) = parse_script_actor_mod(command, args) {
            recognized_command = true;
            match mod_cmd {
                ScriptActorMod::DiffuseAlpha(value) => {
                    if let Some(segment) = pending.as_mut() {
                        let mut target_color = segment.target_color.unwrap_or(segment.start.color);
                        target_color[3] = value;
                        segment.target_color = Some(target_color);
                    } else {
                        current_state.color[3] = value;
                        if !initial_locked {
                            animation.initial = current_state;
                        }
                    }
                }
                ScriptActorMod::Zoom(value) => {
                    if let Some(segment) = pending.as_mut() {
                        segment.target_zoom = Some(value);
                    } else {
                        current_state.zoom = value;
                        if !initial_locked {
                            animation.initial = current_state;
                        }
                    }
                }
                ScriptActorMod::Visible(value) => {
                    if let Some(segment) = pending.as_mut() {
                        segment.target_visible = Some(value);
                    } else {
                        current_state.visible = value;
                        if !initial_locked {
                            animation.initial = current_state;
                        }
                    }
                }
                ScriptActorMod::Diffuse(parsed) => {
                    if let Some(segment) = pending.as_mut() {
                        segment.target_color = Some(parsed);
                    } else {
                        current_state.color = parsed;
                        if !initial_locked {
                            animation.initial = current_state;
                        }
                    }
                }
                ScriptActorMod::BlendAdd(v) => {
                    animation.blend_add = v;
                    finish_pending(&mut pending, &mut animation, &mut current_state, true);
                }
                _ => {}
            }
            continue;
        }
        if command == ScriptCommand::Diffuse && args.len() >= 3 {
            recognized_command = true;
            let mut parsed = [0.0f32; 4];
            let mut ok = true;
            for i in 0..3 {
                if let Some(v) = parse_script_number(args[i]) {
                    parsed[i] = v;
                } else {
                    warn!(
                        "Failed to parse diffuse component '{}' in explosion commands",
                        args[i]
                    );
                    ok = false;
                    break;
                }
            }
            if ok {
                parsed[3] = if args.len() >= 4 {
                    parse_script_number(args[3]).unwrap_or(current_state.color[3])
                } else {
                    current_state.color[3]
                };

                if let Some(segment) = pending.as_mut() {
                    segment.target_color = Some(parsed);
                } else {
                    current_state.color = parsed;
                    if !initial_locked {
                        animation.initial = current_state;
                    }
                }
            }
            continue;
        }
        if let Some(effect_mod) = parse_script_effect_mod(command, args) {
            recognized_command = true;
            match effect_mod {
                ScriptEffectMod::GlowShift => {
                    animation.glow.get_or_insert(GlowEffect {
                        period: 0.0,
                        color1: [1.0, 1.0, 1.0, 0.0],
                        color2: [1.0, 1.0, 1.0, 0.0],
                    });
                }
                ScriptEffectMod::EffectPeriod(period) => {
                    if let Some(glow) = animation.glow.as_mut() {
                        glow.period = period.max(0.0);
                    } else {
                        animation.glow = Some(GlowEffect {
                            period: period.max(0.0),
                            color1: [1.0, 1.0, 1.0, 0.0],
                            color2: [1.0, 1.0, 1.0, 0.0],
                        });
                    }
                }
                ScriptEffectMod::EffectColor1(color) => {
                    if let Some(glow) = animation.glow.as_mut() {
                        glow.color1 = color;
                    } else {
                        animation.glow = Some(GlowEffect {
                            period: 0.0,
                            color1: color,
                            color2: color,
                        });
                    }
                }
                ScriptEffectMod::EffectColor2(color) => {
                    if let Some(glow) = animation.glow.as_mut() {
                        glow.color2 = color;
                    } else {
                        animation.glow = Some(GlowEffect {
                            period: 0.0,
                            color1: color,
                            color2: color,
                        });
                    }
                }
                _ => {}
            }
            continue;
        }
        warn!("Unhandled explosion command '{command}'.");
    }

    finish_pending(&mut pending, &mut animation, &mut current_state, true);

    if !initial_locked {
        animation.initial = current_state;
    }

    if animation.segments.is_empty() && recognized_command {
        animation.initial = current_state;
        animation.segments.push(ExplosionSegment {
            duration: 0.0,
            tween: TweenType::Linear,
            start: current_state,
            end_zoom: Some(current_state.zoom),
            end_color: Some(current_state.color),
            end_rotation_z: Some(current_state.rotation_z),
            end_visible: Some(current_state.visible),
        });
    } else if animation.segments.is_empty() {
        animation.segments.push(ExplosionSegment {
            duration: 0.3,
            tween: TweenType::Linear,
            start: animation.initial,
            end_zoom: Some(animation.initial.zoom),
            end_color: Some([
                animation.initial.color[0],
                animation.initial.color[1],
                animation.initial.color[2],
                0.0,
            ]),
            end_rotation_z: Some(animation.initial.rotation_z),
            end_visible: None,
        });
    }

    animation
}

fn parse_explosion_angle(raw: &str, sample: u32) -> Option<ExplosionAngle> {
    if let Some(value) = parse_script_number(raw) {
        return Some(ExplosionAngle::Fixed(value));
    }
    let scale = if raw.trim() == "math.random()" {
        1.0
    } else {
        let (left, right) = raw.split_once('*')?;
        if left.trim() == "math.random()" {
            parse_script_number(right)?
        } else if right.trim() == "math.random()" {
            parse_script_number(left)?
        } else {
            return None;
        }
    };
    scale
        .is_finite()
        .then_some(ExplosionAngle::Random { scale, sample })
}

pub fn itg_command_with_init(init_command: Option<&str>, command: &str) -> Option<String> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let init_command = init_command
        .map(str::trim)
        .filter(|value| !value.is_empty());
    Some(match init_command {
        Some(init) => [init, command].join(";"),
        None => command.to_owned(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItgTapExplosionMode {
    Dim,
    Bright,
}

impl ItgTapExplosionMode {
    #[must_use]
    pub const fn command_key(self) -> &'static str {
        match self {
            Self::Dim => "dimcommand",
            Self::Bright => "brightcommand",
        }
    }

    #[must_use]
    pub const fn metric_section(self) -> &'static str {
        match self {
            Self::Dim => "GhostArrowDim",
            Self::Bright => "GhostArrowBright",
        }
    }
}

#[derive(Clone)]
pub struct ItgTapExplosionSource<T> {
    pub element: String,
    pub payload: T,
    pub commands: HashMap<String, String>,
    pub mode: ItgTapExplosionMode,
}

// Construction only borrows metadata; final animation layers own their slots.
pub(crate) struct ItgTapExplosionSourceRef<'a, T> {
    pub element: &'a str,
    pub payload: &'a T,
    pub commands: &'a HashMap<String, String>,
    pub mode: ItgTapExplosionMode,
}

impl<'a, T> ItgTapExplosionSourceRef<'a, T> {
    pub fn new(element: &'a str, payload: &'a T, commands: &'a HashMap<String, String>) -> Self {
        let mode = itg_tap_explosion_mode(element)
            .or_else(|| itg_tap_explosion_mode_from_commands(commands))
            .unwrap_or(ItgTapExplosionMode::Dim);
        Self {
            element,
            payload,
            commands,
            mode,
        }
    }

    pub fn matches_window(&self, window: &str) -> bool {
        itg_tap_explosion_element_window(self.element)
            .is_some_and(|value| value.eq_ignore_ascii_case(window))
    }

    pub fn is_generic_tap_explosion(&self) -> bool {
        let element = self.element.trim();
        element.eq_ignore_ascii_case("tap explosion dim")
            || element.eq_ignore_ascii_case("tap explosion bright")
    }
}

impl<T> ItgTapExplosionSource<T> {
    pub(crate) fn as_ref(&self) -> ItgTapExplosionSourceRef<'_, T> {
        ItgTapExplosionSourceRef {
            element: &self.element,
            payload: &self.payload,
            commands: &self.commands,
            mode: self.mode,
        }
    }
    pub fn new(element: String, payload: T, commands: HashMap<String, String>) -> Self {
        let mode = itg_tap_explosion_mode(&element)
            .or_else(|| itg_tap_explosion_mode_from_commands(&commands))
            .unwrap_or(ItgTapExplosionMode::Dim);
        Self {
            element,
            payload,
            commands,
            mode,
        }
    }

    pub fn matches_window(&self, window: &str) -> bool {
        self.as_ref().matches_window(window)
    }

    pub fn applies_to_window(&self, window: &str, command_key: &str) -> bool {
        self.commands.contains_key(command_key)
            || self.matches_window(window)
            || self.is_generic_tap_explosion()
    }

    pub fn is_generic_tap_explosion(&self) -> bool {
        self.as_ref().is_generic_tap_explosion()
    }
}

#[must_use]
pub fn itg_has_tap_explosion_command(commands: &HashMap<String, String>) -> bool {
    [
        "w1command",
        "w2command",
        "w3command",
        "w4command",
        "w5command",
        "heldcommand",
    ]
    .iter()
    .any(|key| commands.contains_key(*key))
}

#[must_use]
pub fn itg_has_hit_mine_command(commands: &HashMap<String, String>) -> bool {
    commands.contains_key("hitminecommand")
}

#[must_use]
pub fn itg_is_hit_mine_explosion_element(element: &str) -> bool {
    crate::actor::element_contains_hint(element, "hitmine explosion")
}

#[must_use]
pub fn itg_mine_explosion_commands(commands: &HashMap<String, String>) -> Vec<String> {
    ["ecommand", "e2command"]
        .iter()
        .filter_map(|key| {
            itg_command_with_init(
                commands.get("initcommand").map(String::as_str),
                commands.get(*key)?,
            )
        })
        .collect()
}

pub(crate) fn itg_mine_explosion_command_refs(
    commands: &HashMap<String, String>,
) -> [Option<&str>; 2] {
    [
        commands.get("ecommand").map(String::as_str),
        commands.get("e2command").map(String::as_str),
    ]
}

#[must_use]
pub fn itg_hit_mine_command_with_init(
    commands: Option<&HashMap<String, String>>,
    metric_command: Option<String>,
) -> Option<String> {
    let command = commands
        .and_then(|commands| commands.get("hitminecommand").map(String::as_str))
        .or(metric_command.as_deref())?;
    itg_command_with_init(
        commands.and_then(|commands| commands.get("initcommand").map(String::as_str)),
        command,
    )
}

pub fn itg_partition_tap_explosion_sources<T>(
    sources: impl IntoIterator<Item = ItgTapExplosionSource<T>>,
) -> (Vec<ItgTapExplosionSource<T>>, Vec<ItgTapExplosionSource<T>>) {
    let mut dim = Vec::new();
    let mut bright = Vec::new();
    for source in sources {
        match source.mode {
            ItgTapExplosionMode::Dim => dim.push(source),
            ItgTapExplosionMode::Bright => bright.push(source),
        }
    }
    (dim, bright)
}

pub(crate) fn parse_itg_tap_explosion_animation_commands(
    commands: &HashMap<String, String>,
    mode: ItgTapExplosionMode,
    command_key: &str,
    command: &str,
) -> ExplosionAnimation {
    let mut animation = parse_itg_tap_explosion_actor_commands(commands, mode, command);
    if let Some(parents) = commands
        .get(crate::actor::ITG_PARENT_COMMANDS)
        .and_then(|value| {
            deadlib_serialize::json::decode_str::<Vec<HashMap<String, String>>>(value).ok()
        })
    {
        animation.parents = parents
            .iter()
            .map(|parent| {
                parse_itg_tap_explosion_actor_commands(
                    parent,
                    mode,
                    parent.get(command_key).map_or("", String::as_str),
                )
            })
            .collect();
    }
    animation
}

fn parse_itg_tap_explosion_actor_commands(
    commands: &HashMap<String, String>,
    mode: ItgTapExplosionMode,
    command: &str,
) -> ExplosionAnimation {
    let sequence = [
        (
            commands.get("initcommand").map_or("", String::as_str),
            false,
        ),
        (
            commands.get("judgmentcommand").map_or("", String::as_str),
            true,
        ),
        (
            commands.get(mode.command_key()).map_or("", String::as_str),
            true,
        ),
        (command, true),
    ];
    if sequence.iter().all(|(script, _)| {
        !script.contains("self:")
            && !script
                .as_bytes()
                .windows(11)
                .any(|word| word.eq_ignore_ascii_case(b"playcommand"))
    }) {
        return parse_explosion_animation_parts_with_clock(sequence, true);
    }

    // Keep Init separate from hit events: its initial state offset persists
    // across hits, while a seek in Wn/Judgment/Bright/Dim restarts the states.
    let mut expanded: [String; 4] = std::array::from_fn(|_| String::new());
    let mut stack = [""; 16];
    let mut remaining = 4096;
    for ((script, _), output) in sequence.iter().zip(&mut expanded) {
        if !expand_explosion_cmd(commands, script, &mut stack, 0, &mut remaining, output) {
            break;
        }
    }
    parse_explosion_animation_parts_with_clock(
        expanded
            .iter()
            .zip(sequence)
            .map(|(script, (_, hit))| (script.as_str(), hit)),
        true,
    )
}

// Actor::playcommand runs the target immediately on the same actor. Inline its
// setters into the current tween rather than treating the call as a boundary.
// This runs at skin load; bound both recursion and expansion of untrusted scripts.
fn expand_explosion_cmd<'a>(
    commands: &'a HashMap<String, String>,
    script: &str,
    stack: &mut [&'a str; 16],
    depth: usize,
    remaining: &mut usize,
    output: &mut String,
) -> bool {
    let script = normalized_script_command(script);
    for raw in script
        .split(';')
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        if *remaining == 0 || output.len().saturating_add(raw.len() + 1) > 256 * 1024 {
            warn!("Noteskin explosion command expansion exceeds its size limit");
            return false;
        }
        *remaining -= 1;
        if raw
            .trim_start_matches(|ch: char| ch == ',' || ch.is_whitespace())
            .get(.."playcommand".len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("playcommand"))
            && let Some(token) = split_script_token(raw)
            && token.command() == ScriptCommand::PlayCommand
        {
            let Some(name) = token.args().first() else {
                continue;
            };
            let name = name.trim().trim_matches(['\'', '"']);
            // Most actor command names are short. Preserve arbitrary UTF-8
            // and oversized names with one exact-capacity heap fallback.
            let mut inline_key = [0; 128];
            let mut heap_key;
            let len = name.len() + "command".len();
            let key = if let Some(bytes) = inline_key.get_mut(..len) {
                let (prefix, suffix) = bytes.split_at_mut(name.len());
                prefix.copy_from_slice(name.as_bytes());
                prefix.make_ascii_lowercase();
                suffix.copy_from_slice(b"command");
                // ASCII folding preserves UTF-8, and the suffix is ASCII.
                unsafe { str::from_utf8_unchecked(bytes) }
            } else {
                heap_key = String::with_capacity(name.len() + "command".len());
                heap_key.push_str(name);
                heap_key.make_ascii_lowercase();
                heap_key.push_str("command");
                heap_key.as_str()
            };
            let Some((key, command)) = commands.get_key_value(key) else {
                continue;
            };
            if depth == stack.len() || stack[..depth].contains(&key.as_str()) {
                warn!("Recursive noteskin explosion command '{key}' skipped");
                continue;
            }
            stack[depth] = key;
            let complete =
                expand_explosion_cmd(commands, command, stack, depth + 1, remaining, output);
            if !complete {
                return false;
            }
        } else {
            if !output.is_empty() {
                output.push(';');
            }
            output.push_str(raw);
        }
    }
    true
}

pub fn itg_explosion_wrapper<'a, T>(
    layers: &'a [T],
    active_key: &str,
    element_hint: &str,
    mut has_command: impl FnMut(&T, &str) -> bool,
    mut element_matches_hint: impl FnMut(&T, &str) -> bool,
) -> Option<&'a T> {
    layers
        .iter()
        .find(|layer| has_command(layer, active_key))
        .or_else(|| {
            layers
                .iter()
                .find(|layer| element_matches_hint(layer, element_hint))
        })
}

pub fn itg_explosion_source<'a, T>(
    layers: &'a [T],
    active_key: &str,
    mut has_command: impl FnMut(&T, &str) -> bool,
) -> Option<&'a T> {
    layers
        .iter()
        .find(|layer| has_command(layer, active_key))
        .or_else(|| layers.first())
}

pub fn itg_hold_explosion_slot<L, T: Clone>(
    wrapper_layers: &[L],
    source_layers: &[L],
    active_key: &str,
    element_hint: &str,
    blank: bool,
    fallback_slot: Option<T>,
    mut has_command: impl FnMut(&L, &str) -> bool,
    mut element_matches_hint: impl FnMut(&L, &str) -> bool,
    mut layer_slot: impl FnMut(&L) -> T,
    mut apply_commands: impl FnMut(T, &L, &str) -> T,
    mut direct_slot: impl FnMut() -> Option<T>,
    mut wrapped_slots: impl FnMut() -> Vec<T>,
) -> Option<T> {
    let wrapper_has_active = wrapper_layers
        .iter()
        .any(|layer| has_command(layer, active_key));
    let wrapper_has_hint = wrapper_layers
        .iter()
        .any(|layer| element_matches_hint(layer, element_hint));
    let wrapper_has_flash_child = wrapper_layers
        .iter()
        .any(|layer| has_command(layer, "flashcommand"));
    let wrapper = wrapper_layers
        .iter()
        .find(|layer| has_command(layer, active_key))
        .or_else(|| {
            wrapper_layers
                .iter()
                .find(|layer| element_matches_hint(layer, element_hint))
        });

    if let Some(layer) = wrapper.filter(|layer| has_command(layer, active_key)) {
        return Some(apply_commands(layer_slot(layer), layer, active_key));
    }
    if wrapper_has_flash_child && !wrapper_has_active && !wrapper_has_hint {
        return None;
    }
    if blank {
        return None;
    }

    let source = source_layers
        .iter()
        .find(|layer| has_command(layer, active_key))
        .or_else(|| source_layers.first());
    if let Some(layer) = source {
        let commands_layer = wrapper.unwrap_or(layer);
        return Some(apply_commands(
            layer_slot(layer),
            commands_layer,
            active_key,
        ));
    }
    if let Some(layer) = wrapper {
        return Some(apply_commands(layer_slot(layer), layer, active_key));
    }
    if let Some(slot) = direct_slot() {
        return Some(slot);
    }
    if let Some(slot) = wrapped_slots().into_iter().next() {
        return Some(match wrapper {
            Some(layer) => apply_commands(slot, layer, active_key),
            None => slot,
        });
    }
    fallback_slot
}

pub fn itg_hit_mine_explosion_slot<L, T>(
    layers: &[L],
    mut has_hit_mine_command: impl FnMut(&L) -> bool,
    mut is_hit_mine_element: impl FnMut(&L) -> bool,
    mut layer_slot: impl FnMut(&L) -> T,
    mut direct_slot: impl FnMut() -> Option<T>,
    actor_slot: impl FnMut() -> Option<T>,
) -> (Option<&L>, Option<T>) {
    let source = layers
        .iter()
        .find(|layer| has_hit_mine_command(layer))
        .or_else(|| layers.iter().find(|layer| is_hit_mine_element(layer)));
    let slot = source
        .map(&mut layer_slot)
        .or_else(&mut direct_slot)
        .or_else(actor_slot);
    (source, slot)
}

#[must_use]
pub fn itg_tap_explosion_mode(element: &str) -> Option<ItgTapExplosionMode> {
    let starts_with = |prefix: &str| {
        element
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    starts_with("tap explosion bright")
        .then_some(ItgTapExplosionMode::Bright)
        .or_else(|| starts_with("tap explosion dim").then_some(ItgTapExplosionMode::Dim))
}

#[must_use]
pub fn itg_tap_explosion_key(window: &str, mode: ItgTapExplosionMode) -> &str {
    if mode == ItgTapExplosionMode::Bright
        && let Some(key) = crate::bright_tap_explosion_key(window)
    {
        key
    } else {
        window
    }
}

#[must_use]
pub fn itg_tap_explosion_mode_from_commands(
    commands: &HashMap<String, String>,
) -> Option<ItgTapExplosionMode> {
    let bright_visible = commands
        .get("brightcommand")
        .and_then(|cmd| itg_script_visible_command(cmd));
    let dim_visible = commands
        .get("dimcommand")
        .and_then(|cmd| itg_script_visible_command(cmd));
    match (bright_visible, dim_visible) {
        (Some(true), Some(false)) => Some(ItgTapExplosionMode::Bright),
        (Some(false), Some(true)) => Some(ItgTapExplosionMode::Dim),
        (None, Some(true)) => Some(ItgTapExplosionMode::Dim),
        (Some(true), None) => Some(ItgTapExplosionMode::Bright),
        _ => None,
    }
}

fn itg_script_visible_command(script: &str) -> Option<bool> {
    let script = normalized_script_command(script);
    script.split(';').find_map(|token| {
        let token = split_script_token(token)?;
        (token.command() == ScriptCommand::Visible)
            .then(|| token.args().first().map(|arg| parse_script_bool(arg)))
            .flatten()
    })
}

pub fn itg_tap_explosion_element_window(element: &str) -> Option<&str> {
    let element = element.trim();
    element
        .strip_prefix("Tap Explosion Dim ")
        .or_else(|| element.strip_prefix("Tap Explosion Bright "))
        .map(str::trim)
        .filter(|value| {
            let bytes = value.as_bytes();
            bytes.len() == 2
                && bytes[0].eq_ignore_ascii_case(&b'w')
                && matches!(bytes[1], b'1'..=b'5')
        })
}

pub fn itg_direct_tap_explosion_elements(
    base_element: &str,
    base_blank: bool,
    mut is_blank: impl FnMut(&str) -> bool,
) -> Vec<String> {
    let mut out = Vec::new();
    for_each_direct_tap_explosion_element(
        base_element,
        base_blank,
        &mut is_blank,
        &mut |element| {
            out.push(element.to_owned());
        },
    );
    out
}

pub fn itg_direct_tap_explosion_layers<T>(
    base_element: &str,
    base_blank: bool,
    is_blank: impl FnMut(&str) -> bool,
    mut resolve_element: impl FnMut(&str) -> Vec<T>,
) -> Vec<T> {
    let mut is_blank = is_blank;
    let mut out: Option<Vec<T>> = None;
    for_each_direct_tap_explosion_element(
        base_element,
        base_blank,
        &mut is_blank,
        &mut |element| {
            let mut layers = resolve_element(element);
            if let Some(out) = &mut out {
                out.append(&mut layers);
            } else {
                out = Some(layers);
            }
        },
    );
    out.unwrap_or_default()
}

fn for_each_direct_tap_explosion_element(
    base_element: &str,
    base_blank: bool,
    is_blank: &mut impl FnMut(&str) -> bool,
    visit: &mut impl FnMut(&str),
) {
    if !base_blank {
        visit(base_element);
    }

    // The runtime requests these two names; custom names retain the same API.
    let fixed = match base_element {
        "Tap Explosion Dim" => Some([
            "Tap Explosion Dim W1",
            "Tap Explosion Dim W2",
            "Tap Explosion Dim W3",
            "Tap Explosion Dim W4",
            "Tap Explosion Dim W5",
        ]),
        "Tap Explosion Bright" => Some([
            "Tap Explosion Bright W1",
            "Tap Explosion Bright W2",
            "Tap Explosion Bright W3",
            "Tap Explosion Bright W4",
            "Tap Explosion Bright W5",
        ]),
        _ => None,
    };
    let mut visit = |element: &str| {
        if !is_blank(element) {
            visit(element);
        }
    };
    if let Some(fixed) = fixed {
        for element in fixed {
            visit(element);
        }
    } else if base_element.len() <= 61 {
        // Leave three of the 64 stack bytes for the " W1" suffix.
        let mut bytes = [0; 64];
        let len = base_element.len();
        bytes[..len].copy_from_slice(base_element.as_bytes());
        bytes[len..len + 2].copy_from_slice(b" W");
        let element = &mut bytes[..len + 3];
        for digit in b'1'..=b'5' {
            element[len + 2] = digit;
            // The input is UTF-8 and the suffix is ASCII.
            visit(unsafe { str::from_utf8_unchecked(element) });
        }
    } else {
        let mut element = String::with_capacity(base_element.len() + 3);
        element.push_str(base_element);
        element.push_str(" W");
        for digit in '1'..='5' {
            element.push(digit);
            visit(&element);
            element.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_seek_and_movie_rate_do_not_split_tweens() {
        let animation = parse_explosion_animation(
            "zoom,1;SetSecondsIntoAnimation,0;rate,2;linear,1;zoom,2;SetSecondsIntoAnimation,0.25;rate,0.5;diffusealpha,0",
        );
        assert_eq!(animation.animation_seconds, Some(0.25));
        assert_eq!(animation.segments.len(), 1);
        assert_eq!(animation.duration(), 1.0);
        let mid = animation.state_at(0.5);
        assert_eq!(mid.zoom, 1.5);
        assert_eq!(mid.diffuse[3], 0.5);
    }

    #[test]
    fn random_rotation_is_stable_per_hit() {
        let animation = parse_explosion_animation(
            "function(self) self:rotationz(math.random() * 360):linear(1):diffusealpha(0) end",
        );
        let angles: Vec<_> = (0..8)
            .map(|seed| {
                let angle = animation.state_at_seeded(0.0, 0.0, seed).rotation_z;
                assert!((0.0..360.0).contains(&angle));
                for time in [0.1, 0.5, 1.0, 2.0] {
                    let state = animation.state_at_seeded(time, time, seed);
                    assert_eq!(state.rotation_z, angle);
                    assert_eq!(state.diffuse[3], (1.0 - time).max(0.0));
                }
                angle
            })
            .collect();
        assert!(angles.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn random_rotation_tweens_to_fixed_and_independent_random_targets() {
        let animation = parse_explosion_animation(
            "rotationz,360 * math.random();linear,1;rotationz,90;linear,1;rotationz,math.random() * 180",
        );
        for seed in [0, 13, 127] {
            let angle = |time| animation.state_at_seeded(time, time, seed).rotation_z;
            let start = angle(0.0);
            let end = angle(2.0);
            assert!((0.0..360.0).contains(&start));
            assert!((0.0..180.0).contains(&end));
            assert_ne!(start / 2.0, end, "commands sample independently");
            assert!((angle(0.5) - (start + 90.0) / 2.0).abs() < 1e-5);
            assert!((angle(1.0) - 90.0).abs() < 1e-5);
            assert!((angle(1.5) - (90.0 + end) / 2.0).abs() < 1e-5);
            assert!((angle(3.0) - end).abs() < 1e-5);
        }
        let fixed = parse_explosion_animation("rotationz,math.random();rotationz,42");
        assert_eq!(fixed.state_at_seeded(0.0, 0.0, 7).rotation_z, 42.0);
        for invalid in [
            "math.random() * nope",
            "math.random() * inf",
            "unknown() * 360",
        ] {
            assert!(parse_explosion_angle(invalid, 0).is_none());
        }
    }

    #[test]
    fn parse_explosion_animation_builds_tween_segments() {
        let anim =
            parse_explosion_animation("diffusealpha,1;zoom,0.5;linear,0.2;diffusealpha,0;zoom,1.5");

        assert_eq!(anim.initial.color[3], 1.0);
        assert_eq!(anim.initial.zoom, 0.5);
        assert_eq!(anim.segments.len(), 1);
        assert_eq!(anim.segments[0].duration, 0.2);
        assert_eq!(anim.segments[0].end_color, Some([1.0, 1.0, 1.0, 0.0]));
        assert_eq!(anim.segments[0].end_zoom, Some(1.5));
    }

    #[test]
    fn parse_explosion_animation_tracks_glowshift_and_blend() {
        let anim = parse_explosion_animation(
            "blend,'BlendMode_Add';glowshift;effectperiod,0.5;effectcolor1,#ff000080;effectcolor2,#00ff0080",
        );

        assert!(anim.blend_add);
        let glow = anim.glow.expect("glow");
        assert_eq!(glow.period, 0.5);
        assert_eq!(glow.color1, [1.0, 0.0, 0.0, 0.501_960_8]);
        assert_eq!(glow.color2, [0.0, 1.0, 0.0, 0.501_960_8]);

        let normal = parse_explosion_animation("blend,'BlendMode_Normal';diffusealpha,1");
        assert!(!normal.blend_add);
    }

    #[test]
    fn parse_explosion_animation_handles_function_duration_and_blend() {
        let anim = parse_explosion_animation(
            "function (self) self:finishtweening():diffusealpha(1.0):blend(Blend.Add):linear(12/60):diffusealpha(0.0) end",
        );

        assert!(anim.blend_add);
        assert!((anim.initial.color[3] - 1.0).abs() <= 1e-6);
        assert_eq!(anim.segments.len(), 1);
        assert!((anim.segments[0].duration - 0.2).abs() <= 1e-6);
        assert_eq!(anim.segments[0].end_color.map(|c| c[3]), Some(0.0));
    }

    #[test]
    fn parse_explosion_animation_finish_tweening_resets_prior_segments() {
        let anim = parse_explosion_animation(
            "diffusealpha,1;linear,0.2;diffusealpha,0;finishtweening;diffusealpha,1;linear,0.1;diffusealpha,0",
        );

        assert_eq!(anim.segments.len(), 1);
        assert!((anim.duration() - 0.1).abs() <= 1e-6);
        assert!((anim.state_at(0.05).diffuse[3] - 0.5).abs() <= 1e-6);

        let canceled =
            parse_explosion_animation("diffusealpha,1;linear,0.2;diffusealpha,0;finishtweening");
        assert_eq!(canceled.duration(), 0.0);
        assert_eq!(canceled.state_at(0.0).diffuse[3], 0.0);
    }

    #[test]
    fn parse_explosion_animation_honors_visible_commands() {
        let anim = parse_explosion_animation("visible,false;sleep,0.1;visible,true");

        assert!(!anim.state_at(0.0).visible);
        assert!(!anim.state_at(0.05).visible);
        assert!(anim.state_at(0.11).visible);
    }

    #[test]
    fn parse_explosion_animation_accepts_paused_sprite_state() {
        let anim = parse_explosion_animation("pause;setstate,2;diffusealpha,1");

        assert_eq!(anim.duration(), 0.0);
        assert_eq!(anim.state_at(0.0).diffuse[3], 1.0);
    }

    #[test]
    fn parse_explosion_animation_parses_judgment_line_color() {
        let anim = parse_explosion_animation(
            r#"finishtweening;diffuse,JudgmentLineToColor("JudgmentLine_W5");diffusealpha,1;sleep,.1;decelerate,.2;diffusealpha,0"#,
        );

        assert_eq!(anim.initial.color, [228.0 / 255.0, 77.0 / 255.0, 1.0, 1.0]);
    }

    #[test]
    fn parse_explosion_animation_clamps_overbright_color() {
        let anim = parse_explosion_animation(
            "diffuse,1.5,1.25,1.75,1.2;glowshift;effectperiod,0.05;effectcolor1,1,1,1,1;effectcolor2,1,1,1,1",
        );
        let state = anim.state_at(0.0);

        assert_eq!(state.diffuse, [1.0, 1.0, 1.0, 1.0]);
        assert!(state.glow.iter().all(|c| *c >= 0.0 && *c <= 1.0));
    }

    #[test]
    fn named_commands_preserve_pending_tweens() {
        let commands = HashMap::from([
            ("initcommand".into(), "diffusealpha,0".into()),
            ("judgmentcommand".into(), "finishtweening".into()),
            ("dimcommand".into(), "visible,true".into()),
            (
                "flashcommand".into(),
                "diffusealpha,1;linear,0.4;playcommand,'Fade'".into(),
            ),
            (
                "fadecommand".into(),
                "function(self) self:diffusealpha(0):zoom(2) end".into(),
            ),
        ]);
        let animation = parse_itg_tap_explosion_animation_commands(
            &commands,
            ItgTapExplosionMode::Dim,
            "w1command",
            "playcommand,\"Flash\"",
        );
        assert_eq!(animation.segments.len(), 1);
        assert!((animation.duration() - 0.4).abs() < 1e-6);
        for (time, alpha, zoom) in [(0.0, 1.0, 1.0), (0.2, 0.5, 1.5), (0.4, 0.0, 2.0)] {
            let state = animation.state_at(time);
            assert!((state.diffuse[3] - alpha).abs() < 1e-6, "{time}: {state:?}");
            assert!((state.zoom - zoom).abs() < 1e-6, "{time}: {state:?}");
        }
    }

    #[test]
    fn missing_command_keeps_pending_tween() {
        let animation = parse_itg_tap_explosion_animation_commands(
            &HashMap::new(),
            ItgTapExplosionMode::Dim,
            "w1command",
            "diffusealpha,1;linear,0.4;playcommand,'Missing';diffusealpha,0",
        );
        assert!((animation.state_at(0.2).diffuse[3] - 0.5).abs() < 1e-6);
        assert_eq!(animation.segments.len(), 1);
    }

    #[test]
    fn recursive_commands_are_bounded() {
        let commands = HashMap::from([(
            "loopcommand".into(),
            "playcommand,'Loop';diffusealpha,0".into(),
        )]);
        let animation = parse_itg_tap_explosion_animation_commands(
            &commands,
            ItgTapExplosionMode::Dim,
            "w1command",
            "diffusealpha,1;linear,0.4;playcommand,'Loop'",
        );
        assert!((animation.state_at(0.2).diffuse[3] - 0.5).abs() < 1e-6);

        // Acyclic calls can also grow exponentially; cap total expanded work.
        let mut commands = HashMap::new();
        for depth in 0..14 {
            commands.insert(
                format!("c{depth}command"),
                format!("playcommand,'C{}';playcommand,'C{}'", depth + 1, depth + 1),
            );
        }
        commands.insert("c14command".into(), "linear,0.01;diffusealpha,0".into());
        let animation = parse_itg_tap_explosion_animation_commands(
            &commands,
            ItgTapExplosionMode::Dim,
            "w1command",
            "playcommand,'C0'",
        );
        assert!(!animation.segments.is_empty());
        assert!(animation.segments.len() < 4096);
        assert!(animation.duration().is_finite());
    }

    #[test]
    fn itg_command_with_init_prepends_nonempty_init() {
        assert_eq!(
            itg_command_with_init(Some(" zoom,2 "), " diffusealpha,0 "),
            Some("zoom,2;diffusealpha,0".to_string())
        );
        assert_eq!(
            itg_command_with_init(Some("  "), " diffusealpha,0 "),
            Some("diffusealpha,0".to_string())
        );
        assert_eq!(itg_command_with_init(Some("zoom,2"), "  "), None);
    }

    #[test]
    fn tap_explosion_source_uses_visibility_for_mode() {
        let commands = HashMap::from([
            ("brightcommand".to_string(), "visible,true".to_string()),
            ("dimcommand".to_string(), "visible,false".to_string()),
        ]);
        let source = ItgTapExplosionSource::new("Explosion".to_string(), 7, commands);

        assert_eq!(source.mode, ItgTapExplosionMode::Bright);
    }

    #[test]
    fn explosion_element_classifiers_preserve_ascii_case_rules() {
        assert_eq!(
            itg_tap_explosion_mode("tAp ExPlOsIoN BrIgHt W1"),
            Some(ItgTapExplosionMode::Bright)
        );
        assert_eq!(itg_tap_explosion_mode("aaaaaaaaaaaaaaaaaaaé"), None);
        assert!(itg_is_hit_mine_explosion_element(
            "Fallback HITMINE EXPLOSION glow"
        ));
        assert!(!itg_is_hit_mine_explosion_element("Hit Mine Explosion"));

        let generic =
            ItgTapExplosionSource::new(" tAp ExPlOsIoN dIm ".to_string(), (), HashMap::new());
        assert!(generic.is_generic_tap_explosion());
        assert_eq!(
            itg_tap_explosion_element_window(" Tap Explosion Bright w5 "),
            Some("w5")
        );
        assert_eq!(
            itg_tap_explosion_element_window("tap explosion bright W5"),
            None
        );
        assert_eq!(
            itg_tap_explosion_element_window("Tap Explosion Bright W6"),
            None
        );
    }

    #[test]
    fn tap_explosion_sources_partition_by_mode() {
        let sources = [
            ItgTapExplosionSource::new("Tap Explosion Dim W1".to_string(), "dim", HashMap::new()),
            ItgTapExplosionSource::new(
                "Tap Explosion Bright W1".to_string(),
                "bright",
                HashMap::new(),
            ),
        ];
        let (dim, bright) = itg_partition_tap_explosion_sources(sources);

        assert_eq!(
            dim.iter().map(|source| source.payload).collect::<Vec<_>>(),
            vec!["dim"]
        );
        assert_eq!(
            bright
                .iter()
                .map(|source| source.payload)
                .collect::<Vec<_>>(),
            vec!["bright"]
        );
    }

    #[test]
    fn mine_explosion_commands_include_init_for_each_layer() {
        let commands = HashMap::from([
            ("initcommand".to_string(), "zoom,2".to_string()),
            ("ecommand".to_string(), "diffusealpha,1".to_string()),
            ("e2command".to_string(), "diffusealpha,0".to_string()),
        ]);

        assert_eq!(
            itg_mine_explosion_commands(&commands),
            vec!["zoom,2;diffusealpha,1", "zoom,2;diffusealpha,0"]
        );
    }

    #[test]
    fn explosion_animation_ignores_all_state_delay_control() {
        let anim = parse_explosion_animation("linear,0.1;SetAllStateDelays,0.05;diffusealpha,0");

        assert_eq!(anim.segments.len(), 1);
        assert!((anim.state_at(0.1).diffuse[3] - 0.0).abs() <= f32::EPSILON);
    }

    #[test]
    fn hit_mine_command_prefers_source_then_metric() {
        let commands = HashMap::from([
            ("initcommand".to_string(), "zoom,2".to_string()),
            ("hitminecommand".to_string(), "diffusealpha,1".to_string()),
        ]);

        assert_eq!(
            itg_hit_mine_command_with_init(Some(&commands), Some("diffusealpha,0".to_string())),
            Some("zoom,2;diffusealpha,1".to_string())
        );
        assert_eq!(
            itg_hit_mine_command_with_init(None, Some("diffusealpha,0".to_string())),
            Some("diffusealpha,0".to_string())
        );
    }

    #[test]
    fn hit_mine_command_preserves_empty_overrides_and_trimmed_fallbacks() {
        for (source, init, metric, expected) in [
            (Some(""), Some("zoom,2"), Some("diffusealpha,1"), None),
            (Some(" \t "), None, Some("diffusealpha,1"), None),
            (
                None,
                Some(" zoom,2 "),
                Some(" diffusealpha,1 "),
                Some("zoom,2;diffusealpha,1"),
            ),
            (
                Some(" diffusealpha,1 "),
                Some(" \t "),
                None,
                Some("diffusealpha,1"),
            ),
            (None, Some("zoom,2"), None, None),
            (None, Some("zoom,2"), Some(" \n "), None),
        ] {
            let mut commands = HashMap::new();
            if let Some(source) = source {
                commands.insert("hitminecommand".to_owned(), source.to_owned());
            }
            if let Some(init) = init {
                commands.insert("initcommand".to_owned(), init.to_owned());
            }
            assert_eq!(
                itg_hit_mine_command_with_init(Some(&commands), metric.map(str::to_owned))
                    .as_deref(),
                expected,
            );
        }
    }

    #[test]
    fn explosion_wrapper_prefers_active_command_then_element_hint() {
        #[derive(Debug)]
        struct Layer {
            commands: HashMap<String, String>,
            element: &'static str,
        }
        let hinted = Layer {
            commands: HashMap::new(),
            element: "Down Hold Explosion",
        };
        let active = Layer {
            commands: HashMap::from([("holdingoncommand".to_string(), String::new())]),
            element: "Down Sprite",
        };
        let layers = [hinted, active];

        let selected = itg_explosion_wrapper(
            &layers,
            "holdingoncommand",
            "hold explosion",
            |layer, key| layer.commands.contains_key(key),
            |layer, hint| crate::actor::element_contains_hint(layer.element, hint),
        )
        .expect("wrapper should resolve");

        assert_eq!(selected.element, "Down Sprite");
    }

    #[test]
    fn explosion_source_prefers_active_command_then_first_layer() {
        #[derive(Debug)]
        struct Layer {
            id: u8,
            commands: HashMap<String, String>,
        }
        let layers = [
            Layer {
                id: 1,
                commands: HashMap::new(),
            },
            Layer {
                id: 2,
                commands: HashMap::from([("rolloncommand".to_string(), String::new())]),
            },
        ];

        let active = itg_explosion_source(&layers, "rolloncommand", |layer, key| {
            layer.commands.contains_key(key)
        });
        let first = itg_explosion_source(&layers, "holdingoncommand", |layer, key| {
            layer.commands.contains_key(key)
        });

        assert_eq!(active.map(|layer| layer.id), Some(2));
        assert_eq!(first.map(|layer| layer.id), Some(1));
    }

    #[test]
    fn hold_explosion_slot_prefers_wrapper_and_source_before_fallbacks() {
        #[derive(Debug, Clone)]
        struct Layer {
            id: &'static str,
            element: &'static str,
            active: bool,
        }

        let wrapper_layers = [Layer {
            id: "wrapper",
            element: "Hold Explosion Wrapper",
            active: true,
        }];
        let source_layers = [Layer {
            id: "source",
            element: "Hold Explosion",
            active: true,
        }];
        let slot = itg_hold_explosion_slot(
            &wrapper_layers,
            &source_layers,
            "holdingoncommand",
            "hold explosion",
            false,
            Some("fallback".to_string()),
            |layer, _| layer.active,
            |layer, hint| layer.element.to_ascii_lowercase().contains(hint),
            |layer| layer.id.to_string(),
            |slot, layer, key| format!("{slot}+{}:{key}", layer.id),
            || Some("direct".to_string()),
            || vec!["wrapped".to_string()],
        );

        assert_eq!(slot, Some("wrapper+wrapper:holdingoncommand".to_string()));
    }

    #[test]
    fn hold_explosion_slot_uses_source_with_wrapper_commands() {
        #[derive(Debug, Clone)]
        struct Layer {
            id: &'static str,
            element: &'static str,
            active: bool,
        }

        let wrapper_layers = [Layer {
            id: "wrapper",
            element: "Hold Explosion Wrapper",
            active: false,
        }];
        let source_layers = [Layer {
            id: "source",
            element: "Hold Explosion",
            active: true,
        }];
        let slot = itg_hold_explosion_slot(
            &wrapper_layers,
            &source_layers,
            "holdingoncommand",
            "hold explosion",
            false,
            None,
            |layer, _| layer.active,
            |layer, hint| layer.element.to_ascii_lowercase().contains(hint),
            |layer| layer.id.to_string(),
            |slot, layer, key| format!("{slot}+{}:{key}", layer.id),
            || None,
            Vec::new,
        );

        assert_eq!(slot, Some("source+wrapper:holdingoncommand".to_string()));
    }

    #[test]
    fn hold_explosion_slot_skips_child_flash_emitters_without_active_command() {
        #[derive(Debug, Clone)]
        struct Layer {
            id: &'static str,
            element: &'static str,
            active: bool,
            flash: bool,
        }

        let wrapper_layers = [Layer {
            id: "holdflash",
            element: "Flash Dim",
            active: false,
            flash: true,
        }];
        let source_layers = [Layer {
            id: "source",
            element: "Hold Explosion",
            active: true,
            flash: false,
        }];
        let slot = itg_hold_explosion_slot(
            &wrapper_layers,
            &source_layers,
            "holdingoncommand",
            "hold explosion",
            false,
            Some("fallback".to_string()),
            |layer, key| match key {
                "holdingoncommand" => layer.active,
                "flashcommand" => layer.flash,
                _ => false,
            },
            |layer, hint| layer.element.to_ascii_lowercase().contains(hint),
            |layer| layer.id.to_string(),
            |slot, layer, key| format!("{slot}+{}:{key}", layer.id),
            || Some("direct".to_string()),
            || vec!["wrapped".to_string()],
        );

        assert_eq!(slot, None);
    }

    #[test]
    fn hold_explosion_slot_respects_blank_and_late_fallbacks() {
        #[derive(Debug, Clone)]
        struct Layer;

        let blank = itg_hold_explosion_slot(
            &[] as &[Layer],
            &[],
            "holdingoncommand",
            "hold explosion",
            true,
            Some("fallback".to_string()),
            |_, _| false,
            |_, _| false,
            |_| "layer".to_string(),
            |slot, _, _| slot,
            || Some("direct".to_string()),
            || vec!["wrapped".to_string()],
        );
        let late = itg_hold_explosion_slot(
            &[] as &[Layer],
            &[],
            "holdingoncommand",
            "hold explosion",
            false,
            Some("fallback".to_string()),
            |_, _| false,
            |_, _| false,
            |_| "layer".to_string(),
            |slot, _, _| slot,
            || None,
            || vec!["wrapped".to_string()],
        );

        assert_eq!(blank, None);
        assert_eq!(late, Some("wrapped".to_string()));
    }

    #[test]
    fn hit_mine_explosion_slot_prefers_command_source() {
        #[derive(Debug)]
        struct Layer {
            id: &'static str,
            has_command: bool,
            is_hit_mine: bool,
        }
        let layers = [
            Layer {
                id: "element",
                has_command: false,
                is_hit_mine: true,
            },
            Layer {
                id: "command",
                has_command: true,
                is_hit_mine: false,
            },
        ];

        let (source, slot) = itg_hit_mine_explosion_slot(
            &layers,
            |layer| layer.has_command,
            |layer| layer.is_hit_mine,
            |layer| layer.id.to_string(),
            || Some("direct".to_string()),
            || Some("actor".to_string()),
        );

        assert_eq!(source.map(|layer| layer.id), Some("command"));
        assert_eq!(slot, Some("command".to_string()));
    }

    #[test]
    fn hit_mine_explosion_slot_uses_direct_then_actor_fallback() {
        #[derive(Debug)]
        struct Layer;

        let (_, direct) = itg_hit_mine_explosion_slot(
            &[] as &[Layer],
            |_| false,
            |_| false,
            |_| "layer".to_string(),
            || Some("direct".to_string()),
            || Some("actor".to_string()),
        );
        let (_, actor) = itg_hit_mine_explosion_slot(
            &[] as &[Layer],
            |_| false,
            |_| false,
            |_| "layer".to_string(),
            || None,
            || Some("actor".to_string()),
        );

        assert_eq!(direct, Some("direct".to_string()));
        assert_eq!(actor, Some("actor".to_string()));
    }

    #[test]
    fn direct_tap_explosion_elements_skip_blank_variants() {
        let elements = itg_direct_tap_explosion_elements("Tap Explosion Dim", true, |element| {
            element == "Tap Explosion Dim W1" || element == "Tap Explosion Dim W4"
        });

        assert_eq!(
            elements,
            vec![
                "Tap Explosion Dim W2",
                "Tap Explosion Dim W3",
                "Tap Explosion Dim W5"
            ]
        );
    }

    #[test]
    fn direct_tap_explosion_layers_resolve_selected_elements() {
        let layers = itg_direct_tap_explosion_layers(
            "Tap Explosion Bright",
            false,
            |element| element == "Tap Explosion Bright W2",
            |element| vec![element.to_string()],
        );

        assert_eq!(
            layers,
            vec![
                "Tap Explosion Bright",
                "Tap Explosion Bright W1",
                "Tap Explosion Bright W3",
                "Tap Explosion Bright W4",
                "Tap Explosion Bright W5",
            ]
        );
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn frame_child_flash_retains_native_sleep_timing() {
        let parent = HashMap::from([
            ("initcommand".to_owned(), "diffusealpha,0".to_owned()),
            ("w1command".to_owned(), "diffusealpha,1".to_owned()),
        ]);
        let command = "diffusealpha,1;sleep,0.31;diffusealpha,0";
        let commands = HashMap::from([
            ("w1command".into(), command.into()),
            (
                crate::actor::ITG_PARENT_COMMANDS.into(),
                serde_json::to_string(&[parent]).unwrap(),
            ),
        ]);
        let animation = parse_itg_tap_explosion_animation_commands(
            &commands,
            ItgTapExplosionMode::Dim,
            "w1command",
            command,
        );
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/actor-layers/native-timing-expected.json"
        ))
        .unwrap();
        assert!((animation.duration() - 0.31).abs() < 1e-6);
        for sample in expected["samples"].as_array().unwrap() {
            assert_eq!(
                animation
                    .state_at(sample["time"].as_f64().unwrap() as f32)
                    .diffuse[3],
                sample["alpha"].as_f64().unwrap() as f32
            );
        }
    }

    #[test]
    fn sprite_clock_only_restarts_for_hit_animation_seeks() {
        let commands = HashMap::from([
            ("initcommand".into(), "SetSecondsIntoAnimation,1".into()),
            ("resetcommand".into(), "setstate,0".into()),
        ]);
        for (command, screen_clock, seconds) in [
            ("diffusealpha,1;linear,0.22;diffusealpha,0", true, None),
            ("setstate,0;diffusealpha,1", false, None),
            ("playcommand,'Reset';diffusealpha,1", false, None),
            (
                "SetSecondsIntoAnimation,0.15;diffusealpha,1",
                false,
                Some(0.15),
            ),
        ] {
            let animation = parse_itg_tap_explosion_animation_commands(
                &commands,
                ItgTapExplosionMode::Dim,
                "w1command",
                command,
            );
            assert_eq!(
                animation.animation_uses_screen_clock, screen_clock,
                "{command}"
            );
            assert_eq!(animation.animation_seconds, seconds, "{command}");
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn draw_order_is_immediate_metadata_and_preserves_native_tweens() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/draw-order/cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let script = case["script"].as_str().unwrap();
            let animation = parse_explosion_animation(script);
            assert_eq!(
                animation.draw_order,
                case["order"].as_i64().unwrap() as i32,
                "{script}"
            );
            assert!(
                (animation.duration() - case["duration"].as_f64().unwrap() as f32).abs() < 1e-6
            );
            for sample in case["samples"].as_array().unwrap() {
                let state = animation.state_at(sample[0].as_f64().unwrap() as f32);
                assert!(
                    (state.diffuse[3] - sample[1].as_f64().unwrap() as f32).abs() < 1e-6,
                    "{script}: {sample}"
                );
            }
        }
        assert_eq!(parse_explosion_animation("draworder,90").duration(), 0.0);
    }
}
