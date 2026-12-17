//! Native actor effect selection, phase and spin, before tween advancement.
use super::{Actor, Host, Store, arg, float_scalar, helper, render, table};
use crate::{Clock, SongLuaOverlayState, SongLuaOverlayUpdateTarget as Target};
use deadlib_lua::{Error, HostCall, TableId, Value};
use deadlib_present::anim::{EffectClock, EffectMode};
use std::sync::atomic::Ordering;

pub(super) const METHODS: &[&str] = &[
    "diffuseblink",
    "diffuseshift",
    "diffuseramp",
    "glowblink",
    "glowshift",
    "glowramp",
    "rainbow",
    "wag",
    "bounce",
    "bob",
    "pulse",
    "spin",
    "vibrate",
    "stopeffect",
    "effectcolor1",
    "effectcolor2",
    "effectperiod",
    "effecttiming",
    "effect_hold_at_full",
    "effectoffset",
    "effectclock",
    "effectmagnitude",
    "geteffectmagnitude",
    "GetSecsIntoEffect",
    "GetEffectDelta",
];

#[derive(Clone, Copy, Default)]
pub(super) struct State {
    // Native Actor initializes both accumulators to zero before its first update.
    motion: Option<Motion>,
    clock_visible: bool,
    spin_seen: bool,
    pub(super) spin_baked: bool,
    replay_epoch: Option<f32>,
}

pub(super) fn snapshot_position_ready(actor: &Actor) -> bool {
    !actor.effects.spin_seen
        && actor.state.render.effect_mode == EffectMode::None
        && !actor.state.render.rainbow
}

pub(super) fn prepare_spin_capture(actor: &mut Actor) {
    if actor.effects.spin_seen {
        super::capture::start_spin(actor);
    }
}

pub(super) fn sync_preparation_motion(actor: &mut Actor, epoch: f32, seconds: f32) {
    if actor.state.render.effect_timer
        && let Some(motion) = actor.effects.motion.as_mut()
        && actor.effects.replay_epoch != Some(epoch)
    {
        actor.effects.replay_epoch = Some(epoch);
        motion.units = Some((seconds - epoch).max(0.));
    }
}

#[derive(Clone, Copy, Default)]
struct Motion {
    // A failed first external-clock read leaves the clock created but without
    // units, as in the production host. Its delta getter still defaults to zero.
    units: Option<f32>,
    delta: f32,
}

fn set_period(render: &mut SongLuaOverlayState, period: f32) {
    render.effect_period = period;
    if render.effect_timing.is_some() {
        render.effect_timing = Some([period / 2.0, 0.0, period / 2.0, 0.0, 0.0]);
    }
}

fn select(actor: &mut Actor, name: &str) -> deadlib_collection::SmallVec<[Target; 8]> {
    let mut fields =
        deadlib_collection::smallvec![Target::Vibrate, Target::Rainbow, Target::EffectMode];
    if name == "spin" {
        super::capture::start_spin(actor);
    }
    let render = &mut actor.state.render;
    let mode = crate::parse_overlay_effect_mode(name).unwrap_or(EffectMode::None);
    let motion = matches!(name, "bob" | "bounce" | "wag");
    let color = matches!(
        name,
        "diffuseblink" | "diffuseshift" | "diffuseramp" | "glowblink" | "glowshift" | "glowramp"
    );
    let reset = (motion
        && (name == "bounce"
            || mode != render.effect_mode
            || (name == "bob" && render.effect_period != 2.0)))
        || (color && mode != render.effect_mode)
        || (name == "rainbow" && !render.rainbow);
    if motion || color || matches!(name, "pulse" | "rainbow") {
        actor.effects.clock_visible = true;
        let clock = actor.effects.motion.get_or_insert(Motion {
            units: Some(0.0),
            delta: 0.0,
        });
        if reset {
            clock.units = Some(0.0);
        }
    }
    render.effect_mode = mode;
    render.vibrate = name == "vibrate";
    render.rainbow = name == "rainbow";
    match name {
        "glowblink" | "glowshift" | "glowramp" => {
            set_period(render, 1.0);
            fields.push(Target::EffectPeriod);
            if render.effect_timing.is_some() {
                fields.push(Target::EffectTiming);
            }
            fields.extend([Target::EffectColor1, Target::EffectColor2]);
            render.effect_color1 = [1.0, 1.0, 1.0, 0.2];
            render.effect_color2 = [1.0, 1.0, 1.0, 0.8];
        }
        "diffuseblink" | "diffuseshift" | "diffuseramp" => {
            set_period(render, 1.0);
            fields.push(Target::EffectPeriod);
            if render.effect_timing.is_some() {
                fields.push(Target::EffectTiming);
            }
            fields.extend([Target::EffectColor1, Target::EffectColor2]);
            render.effect_color1 = if name == "diffuseblink" {
                [0.5; 4]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            };
            render.effect_color2 = [1.0; 4];
        }
        "bob" | "bounce" | "wag" | "pulse" => {
            if name != "bob" || reset {
                set_period(render, 2.0);
                fields.push(Target::EffectPeriod);
                if render.effect_timing.is_some() {
                    fields.push(Target::EffectTiming);
                }
            }
            fields.push(Target::EffectMagnitude);
            render.effect_magnitude = match name {
                "pulse" => [0.5, 1.0, 1.0],
                "wag" => [0.0, 0.0, 20.0],
                _ => [0.0, 20.0, 0.0],
            };
        }
        "rainbow" => {
            set_period(render, 2.0);
            fields.push(Target::EffectPeriod);
            if render.effect_timing.is_some() {
                fields.push(Target::EffectTiming);
            }
        }
        "spin" => {
            fields.push(Target::EffectMagnitude);
            actor.effects.spin_seen = true;
            render.effect_magnitude = [0.0, 0.0, 180.0];
        }
        "vibrate" => {
            fields.push(Target::EffectMagnitude);
            render.effect_magnitude = [10.0; 3];
        }
        _ => {}
    }
    fields
}

fn number(call: &mut HostCall<'_>, value: Value) -> Result<f64, Error> {
    if let Value::Number(value) = value {
        return Ok(value);
    }
    match call.call(helper(call, 6)?, &[value])?[0] {
        Value::Number(value) => Ok(value),
        _ => Err(call.error(b"number expected")),
    }
}

fn field(call: &mut HostCall<'_>, runtime: Value, key: &str) -> Result<f64, Error> {
    let key = call.try_intern(key.as_bytes())?;
    let value = call.table_get(runtime, key)?;
    number(call, value)
}

fn runtime<T>(
    call: &mut HostCall<'_>,
    read: impl FnOnce(&mut HostCall<'_>, Value) -> Result<T, Error>,
) -> Result<T, Error> {
    let key = call.try_intern(crate::SONG_LUA_RUNTIME_KEY.as_bytes())?;
    let runtime = call.table_get(helper(call, 5)?, key)?;
    table(call, runtime)?;
    // A global __index may synthesize a table that detaches itself and collects
    // while a later field is read. Root the selected table for the whole read.
    call.with_roots(&[runtime], |call| read(call, runtime))
}

pub(super) fn beat_fast(call: &mut HostCall<'_>) -> Result<Option<f32>, Error> {
    if let Value::Table(globals) = helper(call, 5)?
        && let Value::Table(runtime) =
            call.raw_table_get_static(globals, crate::SONG_LUA_RUNTIME_KEY.as_bytes())?
        && let Value::Number(beat) =
            call.raw_table_get_static(runtime, crate::SONG_LUA_RUNTIME_BEAT_KEY.as_bytes())?
    {
        return Ok(Some(beat as f32));
    }
    Ok(None)
}

pub(super) fn values(call: &mut HostCall<'_>, delta: bool) -> Result<[f32; 2], Error> {
    let (beat, seconds) = if delta {
        (
            crate::SONG_LUA_RUNTIME_DELTA_BEAT_KEY,
            crate::SONG_LUA_RUNTIME_DELTA_SECONDS_KEY,
        )
    } else {
        (
            crate::SONG_LUA_RUNTIME_BEAT_KEY,
            crate::SONG_LUA_RUNTIME_SECONDS_KEY,
        )
    };
    // Normal clocks store both numbers directly. A missing field still goes
    // through the original lookup, coercion and rooting path.
    if let Value::Table(globals) = helper(call, 5)?
        && let Value::Table(runtime) =
            call.raw_table_get_static(globals, crate::SONG_LUA_RUNTIME_KEY.as_bytes())?
        && let Value::Number(beat) = call.raw_table_get_static(runtime, beat.as_bytes())?
        && let Value::Number(seconds) = call.raw_table_get_static(runtime, seconds.as_bytes())?
    {
        return Ok([beat as f32, seconds as f32]);
    }
    runtime(call, |call, runtime| {
        Ok([
            field(call, runtime, beat)? as f32,
            field(call, runtime, seconds)? as f32,
        ])
    })
}

fn music_from_numbers(clock: &Clock, seconds: f64, rate: f32) -> f32 {
    let seconds = if clock.live.load(Ordering::Relaxed) {
        seconds as f32
    } else {
        (seconds * f64::from(rate)) as f32
            + clock
                .timing
                .as_ref()
                .map_or(0.0, |clock| clock.get_time_for_beat_exact(0.0))
    };
    // Preserve the production integer-valued-float path (notably -0).
    if seconds.fract() == 0.0 && seconds.abs() < 1e14 {
        (seconds as i64) as f32
    } else {
        seconds
    }
}

fn music(call: &mut HostCall<'_>, clock: &Clock) -> Result<f32, Error> {
    if let Value::Table(globals) = helper(call, 5)?
        && let Value::Table(runtime) =
            call.raw_table_get_static(globals, crate::SONG_LUA_RUNTIME_KEY.as_bytes())?
        && let Value::Number(seconds) =
            call.raw_table_get_static(runtime, crate::SONG_LUA_RUNTIME_SECONDS_KEY.as_bytes())?
        && let Value::Number(rate) =
            call.raw_table_get_static(runtime, crate::SONG_LUA_RUNTIME_RATE_KEY.as_bytes())?
    {
        return Ok(music_from_numbers(clock, seconds, rate as f32));
    }
    runtime(call, |call, runtime| {
        let seconds = field(call, runtime, crate::SONG_LUA_RUNTIME_SECONDS_KEY)?;
        let rate = field(call, runtime, crate::SONG_LUA_RUNTIME_RATE_KEY)? as f32;
        Ok(music_from_numbers(clock, seconds, rate))
    })
}

pub(super) fn method(call: &mut HostCall<'_>, actor: TableId, name: &str) -> Result<(), Error> {
    let value = arg(call, 1);
    let mut fields = deadlib_collection::SmallVec::<[Target; 8]>::new();
    match name {
        "GetSecsIntoEffect" | "GetEffectDelta" => {
            let state = {
                let store = call.store();
                let actor = &store.actors[&actor];
                actor.effects
            };
            let delta = name == "GetEffectDelta";
            let value = match state.motion {
                Some(motion) if delta => motion.delta,
                Some(motion) => motion
                    .units
                    .ok_or_else(|| call.error(b"effect clock has no units"))?,
                None => 0.0,
            };
            return call.push(Value::Number(value as f64));
        }
        "geteffectmagnitude" => {
            let values = call.store().actors[&actor].state.render.effect_magnitude;
            for value in values {
                call.push(Value::Number(value as f64))?;
            }
            return Ok(());
        }
        "effectcolor1" | "effectcolor2" => {
            let color = render::color(call)?.unwrap_or([1.0; 4]);
            super::action_capture::prepare_write(call, actor)?;
            let store = call.store();
            let render = &mut store.actors.get_mut(&actor).unwrap().state.render;
            if name == "effectcolor1" {
                render.effect_color1 = color;
                fields.push(Target::EffectColor1);
            } else {
                render.effect_color2 = color;
                fields.push(Target::EffectColor2);
            }
        }
        "effectperiod" | "effectoffset" => {
            if let Some(value) = float_scalar(call, value, false) {
                super::action_capture::prepare_write(call, actor)?;
                let store = call.store();
                let render = &mut store.actors.get_mut(&actor).unwrap().state.render;
                if name == "effectperiod" {
                    set_period(render, value);
                    fields.push(Target::EffectPeriod);
                    if render.effect_timing.is_some() {
                        fields.push(Target::EffectTiming);
                    }
                } else {
                    render.effect_offset = value;
                    fields.push(Target::EffectOffset);
                }
            }
        }
        "effectmagnitude" => {
            let magnitude =
                [1, 2, 3].map(|i| float_scalar(call, arg(call, i), false).unwrap_or(0.0));
            super::action_capture::prepare_write(call, actor)?;
            call.store()
                .actors
                .get_mut(&actor)
                .unwrap()
                .state
                .render
                .effect_magnitude = magnitude;
            fields.push(Target::EffectMagnitude);
        }
        "effecttiming" => {
            let mut timing = [0.0; 5];
            for (i, index) in [0, 1, 2, 4].into_iter().enumerate() {
                let Some(value) = float_scalar(call, arg(call, i + 1), false) else {
                    return call.push(Value::Table(actor));
                };
                timing[index] = value.max(0.0);
            }
            timing[3] = float_scalar(call, arg(call, 5), false)
                .unwrap_or(0.0)
                .max(0.0);
            let total = timing.iter().sum::<f32>();
            if total > 0.0 {
                super::action_capture::prepare_write(call, actor)?;
                let store = call.store();
                let render = &mut store.actors.get_mut(&actor).unwrap().state.render;
                render.effect_timing = Some(timing);
                render.effect_period = total;
                fields.extend([Target::EffectTiming, Target::EffectPeriod]);
            }
        }
        "effect_hold_at_full" => {
            let hold = number(call, value)? as f32;
            let render = call.store().actors[&actor].state.render;
            let period = render.effect_period;
            let mut timing =
                render
                    .effect_timing
                    .unwrap_or([period / 2.0, 0.0, period / 2.0, 0.0, 0.0]);
            timing[3] = hold;
            let total = timing.iter().sum::<f32>();
            if hold < 0.0 || total <= 0.0 {
                return Err(call.error(b"effect timings must be nonnegative and not all zero"));
            }
            super::action_capture::prepare_write(call, actor)?;
            let guard = call.store();
            let render = &mut guard.actors.get_mut(&actor).unwrap().state.render;
            render.effect_timing = Some(timing);
            render.effect_period = total;
            fields.extend([Target::EffectTiming, Target::EffectPeriod]);
        }
        "effectclock" => {
            if let Some(raw) = render::text(call, value)
                && let Some(clock) = crate::parse_overlay_effect_clock(raw)
            {
                let no_offset = raw.eq_ignore_ascii_case("beatnooffset");
                let timer = raw.eq_ignore_ascii_case("timer");
                super::action_capture::prepare_write(call, actor)?;
                let store = call.store();
                let render = &mut store.actors.get_mut(&actor).unwrap().state.render;
                render.effect_clock = clock;
                render.effect_no_offset = no_offset;
                render.effect_timer = timer;
                fields.extend([
                    Target::EffectClock,
                    Target::EffectNoOffset,
                    Target::EffectTimer,
                ]);
            }
        }
        _ => {
            super::action_capture::prepare_write(call, actor)?;
            fields = select(call.store().actors.get_mut(&actor).unwrap(), name);
        }
    }
    if !fields.is_empty() {
        let state = call.store().actors[&actor].state.render;
        for target in fields {
            let mut delta = crate::SongLuaOverlayStateDelta::default();
            match target {
                Target::Vibrate => delta.vibrate = Some(state.vibrate),
                Target::Rainbow => delta.rainbow = Some(state.rainbow),
                Target::EffectMode => delta.effect_mode = Some(state.effect_mode),
                Target::EffectColor1 => delta.effect_color1 = Some(state.effect_color1),
                Target::EffectColor2 => delta.effect_color2 = Some(state.effect_color2),
                Target::EffectPeriod => delta.effect_period = Some(state.effect_period),
                Target::EffectMagnitude => delta.effect_magnitude = Some(state.effect_magnitude),
                Target::EffectOffset => delta.effect_offset = Some(state.effect_offset),
                Target::EffectClock => delta.effect_clock = Some(state.effect_clock),
                Target::EffectNoOffset => delta.effect_no_offset = Some(state.effect_no_offset),
                Target::EffectTimer => delta.effect_timer = Some(state.effect_timer),
                Target::EffectTiming => delta.effect_timing = state.effect_timing,
                _ => unreachable!("effect setter published a non-effect target"),
            }
            super::capture::write(call, actor, delta, true);
            if target == Target::EffectClock {
                super::sprites::set(call, actor, "__songlua_state_effect_clock", value)?;
            } else {
                let value = crate::perframe::overlay_state_update_value(&state, target);
                super::state_snapshot::publish(call, actor, target, &value)?;
            }
        }
    }
    call.push(Value::Table(actor))
}

#[derive(Default)]
pub(super) struct FrameClockCache {
    globals_ver: u32,
    runtime_id: Option<TableId>,
    runtime_ver: u32,
    beat: Option<f32>,
    music: Option<f32>,
    no_offset_beat: Option<f32>,
}

impl FrameClockCache {
    fn sync(&mut self, call: &mut HostCall<'_>) -> Result<Option<TableId>, Error> {
        let Value::Table(globals) = helper(call, 5)? else {
            self.runtime_id = None;
            return Ok(None);
        };
        if call.raw_metatable(globals)?.is_some() {
            self.runtime_id = None;
            return Ok(None);
        }
        let g_ver = call.raw_fields_version(globals)?;
        if let Some(rt) = self.runtime_id
            && self.globals_ver == g_ver
            && call.raw_metatable(rt)?.is_none()
            && call.raw_fields_version(rt)? == self.runtime_ver
        {
            return Ok(Some(rt));
        }
        let Value::Table(rt) =
            call.raw_table_get_static(globals, crate::SONG_LUA_RUNTIME_KEY.as_bytes())?
        else {
            self.runtime_id = None;
            return Ok(None);
        };
        if call.raw_metatable(rt)?.is_some() {
            self.runtime_id = None;
            return Ok(None);
        }
        self.globals_ver = g_ver;
        self.runtime_id = Some(rt);
        self.runtime_ver = call.raw_fields_version(rt)?;
        self.beat = None;
        self.music = None;
        self.no_offset_beat = None;
        Ok(Some(rt))
    }

    fn beat(&mut self, call: &mut HostCall<'_>) -> Result<f32, Error> {
        if let Some(rt) = self.sync(call)? {
            if let Some(beat) = self.beat {
                return Ok(beat);
            }
            if let Value::Number(beat) =
                call.raw_table_get_static(rt, crate::SONG_LUA_RUNTIME_BEAT_KEY.as_bytes())?
                && matches!(
                    call.raw_table_get_static(rt, crate::SONG_LUA_RUNTIME_SECONDS_KEY.as_bytes())?,
                    Value::Number(_)
                )
            {
                let beat = beat as f32;
                self.beat = Some(beat);
                return Ok(beat);
            }
        }
        Ok(values(call, false)?[0])
    }

    fn music_seconds(&mut self, call: &mut HostCall<'_>) -> Result<f32, Error> {
        if let Some(rt) = self.sync(call)? {
            if let Some(secs) = self.music {
                return Ok(secs);
            }
            if let Value::Number(seconds) =
                call.raw_table_get_static(rt, crate::SONG_LUA_RUNTIME_SECONDS_KEY.as_bytes())?
                && let Value::Number(rate) =
                    call.raw_table_get_static(rt, crate::SONG_LUA_RUNTIME_RATE_KEY.as_bytes())?
            {
                let secs = music_from_numbers(&call.store_ref().clock, seconds, rate as f32);
                self.music = Some(secs);
                return Ok(secs);
            }
        }
        let clock = call.store_ref().clock.clone();
        music(call, &clock)
    }

    fn no_offset_beat(&mut self, call: &mut HostCall<'_>) -> Result<f32, Error> {
        if self.sync(call)?.is_some()
            && let Some(beat) = self.no_offset_beat
        {
            return Ok(beat);
        }
        let seconds = self.music_seconds(call)?;
        let fallback = self.beat(call)?;
        let beat = call
            .store_ref()
            .clock
            .no_offset
            .as_ref()
            .map_or(fallback, |timing| {
                timing.get_song_position_no_offset(seconds).beat
            });
        if self.runtime_id.is_some() {
            self.no_offset_beat = Some(beat);
        }
        Ok(beat)
    }
}

pub(super) fn advance(call: &mut HostCall<'_>, actor: TableId, delta: f32) -> Result<(), Error> {
    let mut cache = FrameClockCache::default();
    advance_cached(call, actor, delta, &mut cache)
}

#[inline]
pub(super) fn advance_timer_only(entry: &mut Actor, delta: f32) -> bool {
    let render = &entry.state.render;
    if !render.effect_timer || entry.effects.spin_seen {
        return false;
    }
    let motion = entry.effects.motion.get_or_insert_with(Motion::default);
    let mut units = motion.units.unwrap_or(0.0) + delta;
    if units > render.effect_period {
        units -= render.effect_period;
    }
    *motion = Motion {
        units: Some(units),
        delta,
    };
    entry.effects.clock_visible |=
        delta != 0. || render.rainbow || render.effect_mode != EffectMode::None;
    true
}

pub(super) fn advance_cached(
    call: &mut HostCall<'_>,
    actor: TableId,
    delta: f32,
    cache: &mut FrameClockCache,
) -> Result<(), Error> {
    let (previous, clock, no_offset, visible) = {
        let entry = call.store().actors.get_mut(&actor).unwrap();
        let motion = entry.effects.motion.get_or_insert_with(Motion::default);
        let previous = motion.units.unwrap_or(0.0);
        let render = &entry.state.render;
        let visible = delta != 0. || render.rainbow || render.effect_mode != EffectMode::None;
        if render.effect_timer {
            let mut units = previous + delta;
            // Native Actor subtracts once, with strict >, rather than modulo.
            if units > render.effect_period {
                units -= render.effect_period;
            }
            *motion = Motion {
                units: Some(units),
                delta,
            };
            entry.effects.clock_visible |= visible;
            if entry.effects.spin_seen {
                advance_spin(call.store(), actor, delta, delta);
            }
            return Ok(());
        }
        (
            previous,
            render.effect_clock,
            render.effect_no_offset,
            visible,
        )
    };
    // Song clock reads can reenter Lua. Hold only the scalar inputs across them.
    let units = if clock == EffectClock::Beat {
        if no_offset {
            cache.no_offset_beat(call)?
        } else {
            cache.beat(call)?
        }
    } else {
        cache.music_seconds(call)?
    };
    let elapsed = units - previous;
    let store = call.store();
    let entry = store.actors.get_mut(&actor).unwrap();
    entry.effects.motion = Some(Motion {
        units: Some(units),
        delta: elapsed,
    });
    entry.effects.clock_visible |= visible || clock == EffectClock::Time;
    if entry.effects.spin_seen {
        advance_spin(store, actor, elapsed, delta);
    }
    Ok(())
}

fn advance_spin(store: &mut Store, actor: TableId, elapsed: f32, delta: f32) {
    let fallback = super::song_pose::mode(store, actor);
    let actor = store.actors.get_mut(&actor).unwrap();
    if fallback {
        super::capture::advance_spin(actor, elapsed, delta);
    } else if actor.state.render.effect_mode == EffectMode::Spin {
        let magnitude = actor.state.render.effect_magnitude;
        for (angle, speed) in [
            &mut actor.current.rot_x_deg,
            &mut actor.current.rot_y_deg,
            &mut actor.current.rot_z_deg,
        ]
        .into_iter()
        .zip(magnitude)
        {
            *angle = (*angle + elapsed * speed).rem_euclid(360.0);
        }
    }
    actor.effects.spin_baked = true;
}

pub(super) fn render_time(actor: &Actor, frame_clock: [f32; 2], render: &mut SongLuaOverlayState) {
    render.spin_baked = actor.effects.spin_baked;
    render.effect_time = render_effect_time(actor, frame_clock, render);
}

pub(super) fn render_live_time(
    call: &mut HostCall<'_>,
    actor: TableId,
    render: &mut SongLuaOverlayState,
) -> Result<(), Error> {
    if !render.rainbow && matches!(render.effect_mode, EffectMode::None | EffectMode::Spin) {
        return Ok(());
    }
    // Live render snapshots are evaluated at the current music/beat position,
    // but timer effects own an accumulator advanced by this actor's updates.
    // Preserve that phase across pauses, update rates, and effect restarts.
    let [beat, seconds] = values(call, false)?;
    if let Some(actor) = call.store().actors.get(&actor) {
        render.effect_time = render_effect_time(actor, [seconds, beat], render);
    }
    Ok(())
}

pub(super) fn delta(actor: &Actor) -> f32 {
    actor.effects.motion.map_or(0.0, |motion| motion.delta)
}

pub(super) fn render_effect_time(
    actor: &Actor,
    frame_clock: [f32; 2],
    render: &SongLuaOverlayState,
) -> Option<[f32; 2]> {
    if (render.rainbow || !matches!(render.effect_mode, EffectMode::None | EffectMode::Spin))
        && let Some(motion) = actor.effects.motion
    {
        Some([
            frame_clock[usize::from(render.effect_clock == EffectClock::Beat)],
            motion.units.unwrap_or(0.0),
        ])
    } else {
        render.effect_time
    }
}

pub(super) fn has_motion(actor: &Actor) -> bool {
    actor.effects.clock_visible
}
