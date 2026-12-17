//! Restore the compiler's chronological queue after speculative discovery.
use super::*;
use crate::{SongLuaOverlayState, SongStartupState};

// Before the first positive update, preparation getters still expose the
// exported frame-zero fields, while tween interpolation owns a different tail.
#[derive(Clone, Default)]
pub(super) struct State {
    pub(super) getters: Option<TweenPose>,
    pub(super) progress: Vec<Vec<[f32; 2]>>,
    pub(super) targets: u128,
    pub(super) capture_open: bool,
}

#[derive(Clone)]
struct Setup {
    scene: u64,
    overlays: Vec<(TableId, SongLuaOverlayState)>,
    startup: HashMap<TableId, SongStartupState>,
    spin: HashMap<TableId, [f32; 3]>,
}

impl Actors {
    pub(crate) fn begin_song_replay(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        overlays: &[(TableId, SongLuaOverlayState)],
        startup: &HashMap<TableId, SongStartupState>,
    ) -> Result<(), Error> {
        let invalid = {
            let store = vm.store();
            if store.clock.live.load(std::sync::atomic::Ordering::Relaxed) {
                Some(b"song preparation replay is unavailable in live mode".as_slice())
            } else if store.playback {
                Some(b"song replay has already started".as_slice())
            } else if !store.scenes[&screen.id]
                .song_session
                .as_ref()
                .is_some_and(|session| session.activated && session.discovery_started)
            {
                Some(b"song replay requires startup discovery".as_slice())
            } else if overlays
                .iter()
                .map(|(id, _)| id)
                .chain(startup.keys())
                .any(|id| {
                    store
                        .actors
                        .get(id)
                        .is_none_or(|actor| actor.scene != screen.id)
                })
            {
                Some(b"song replay actor belongs to another scene".as_slice())
            } else {
                None
            }
        };
        if let Some(message) = invalid {
            return vm.with_native_stack(|stack| Err(stack.error(message)));
        }
        let spin = {
            let store = vm.store();
            overlays
                .iter()
                .filter_map(|(id, _)| {
                    let actor = &store.actors[id];
                    actor.effects.spin_baked.then_some((
                        *id,
                        [
                            actor.current.rot_x_deg,
                            actor.current.rot_y_deg,
                            actor.current.rot_z_deg,
                        ],
                    ))
                })
                .collect()
        };
        self.restore_song_startup_locals(vm, screen)?;
        let (roots, pin) = retained::values(
            vm,
            overlays
                .iter()
                .map(|(id, _)| Value::Table(*id))
                .chain(startup.keys().map(|id| Value::Table(*id))),
        )?;
        let function = vm.new_host_function_with_data(
            setup,
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                Value::Table(roots),
            ],
            Setup {
                scene: screen.id,
                overlays: overlays.to_vec(),
                startup: startup.clone(),
                spin,
            },
        );
        vm.unpin(pin)?;
        let function = function?;
        // General playback removes discovery queues. The saved Init/On queues
        // below are the only queues which may enter chronological preparation.
        self.begin_playback(vm);
        vm.call(function, &[])?;
        let store = vm.store();
        store.replay_frame = Some((screen.id, 0.));
        store
            .scenes
            .get_mut(&screen.id)
            .unwrap()
            .song_session
            .as_mut()
            .unwrap()
            .messages = Some(song_messages::Capture::new(
            overlays.iter().enumerate().map(|(i, (id, _))| (*id, i)),
        ));
        Ok(())
    }
}

fn setup(call: &mut HostCall<'_>) -> Result<(), Error> {
    let setup = call.function_data::<Setup>().unwrap().clone();
    for &(id, state) in &setup.overlays {
        for key in [
            "__songlua_capture_cursor",
            "__songlua_capture_duration",
            "__songlua_capture_tween_time_left",
        ] {
            raw_set(call, id, key, Value::Number(0.))?;
        }
        for key in [
            "__songlua_startup_queue_seconds",
            "__songlua_capture_easing",
            "__songlua_capture_opt1",
            "__songlua_capture_opt2",
            "__songlua_capture_block",
            "__songlua_capture_immediate_block",
        ] {
            raw_set(call, id, key, Value::Nil)?;
        }
        let blocks = call.try_new_table()?;
        raw_set(call, id, "__songlua_capture_blocks", Value::Table(blocks))?;
        let binding = get_static(call, id, b"__songlua_startup_sprite")?;
        if binding != Value::Nil {
            call.with_roots(&[binding], |call| {
                let binding = table(call, binding)?;
                for key in [
                    "Texture",
                    "Frames",
                    "__songlua_state_sprite_default_states",
                    "__songlua_state_sprite_texture_epoch",
                    "__songlua_state_sprite_frame_sheet",
                ] {
                    let value = get(call, binding, key.as_bytes())?;
                    raw_set(call, id, key, value)?;
                }
                Ok(())
            })?;
        }
        restore_getters(call, id, state)?;
    }
    let store = call.store();
    store.replay_clock = None;
    // Native chronological queues are installed only for actors with startup
    // steps. Other actors retain command capture until frame-driven queueing.
    for actor in store.actors.values_mut().filter(|a| a.scene == setup.scene) {
        actor.capture = Some(capture::Capture::default());
        effects::prepare_spin_capture(actor);
    }
    for (&id, startup) in setup
        .startup
        .iter()
        .filter(|(_, state)| !state.steps.is_empty())
    {
        let mut current = setup
            .overlays
            .iter()
            .find(|(actor, _)| *actor == id)
            .map_or_else(
                || crate::overlay_state_after_blocks(startup.initial, &startup.blocks, 0.),
                |(_, state)| *state,
            );
        let mut to = current;
        let actor = store.actors.get_mut(&id).unwrap();
        actor.capture = None;
        let getters = *actor.destination();
        let replay = actor.replay.get_or_insert(State {
            getters: Some(getters),
            ..Default::default()
        });
        replay.progress = vec![Vec::new(); startup.steps.len()];
        replay.targets = 0;
        actor.queue.clear();
        for (index, &duration) in startup.steps.iter().enumerate() {
            let mut easing = None;
            let mut opt1 = None;
            for (block, step) in startup.blocks.iter().zip(&startup.block_steps) {
                if *step == Some(index + 1) {
                    crate::apply_overlay_delta(&mut to, &block.delta);
                    for target in crate::tween_pose::TARGETS {
                        if block.delta.has_update_target(target) {
                            replay.targets |= 1u128 << target as usize;
                        }
                    }
                    easing.clone_from(&block.easing);
                    opt1 = block.opt1;
                }
            }
            actor.queue.push_back(TweenStep::startup(
                index,
                duration,
                to.into(),
                easing,
                opt1,
                startup
                    .commands
                    .get(index)
                    .cloned()
                    .flatten()
                    .map(String::into_bytes),
            ));
        }
        if let Some(rotation) = setup.spin.get(&id) {
            [current.rot_x_deg, current.rot_y_deg, current.rot_z_deg] = *rotation;
        }
        actor.current = current.into();
    }
    Ok(())
}

// Match the preparation getter export, not a wholesale render-state reset:
// discovery also writes non-tween properties which the compiler keeps.
fn restore_getters(
    call: &mut HostCall<'_>,
    id: TableId,
    state: SongLuaOverlayState,
) -> Result<(), Error> {
    for (key, value) in [
        ("__songlua_visible", state.visible),
        ("__songlua_state_sprite_texture", state.sprite_texture),
        ("__songlua_state_aft_preserve", state.aft_preserve),
        ("__songlua_state_aft_created", state.aft_created),
        ("__songlua_state_effect_timer", state.effect_timer),
        ("__songlua_state_effect_no_offset", state.effect_no_offset),
    ] {
        sprites::set(call, id, key, Value::Boolean(value))?;
    }
    for (key, value) in [
        ("__songlua_state_aux", state.aux),
        ("__songlua_aux", state.aux),
        ("__songlua_state_x", state.x),
        ("__songlua_state_y", state.y),
        ("__songlua_state_z", state.z),
        ("__songlua_current_x", state.x),
        ("__songlua_current_y", state.y),
        ("__songlua_current_z", state.z),
        ("__songlua_state_zoom", state.zoom),
        ("__songlua_state_zoom_x", state.zoom_x),
        ("__songlua_state_zoom_y", state.zoom_y),
        ("__songlua_state_zoom_z", state.zoom_z),
        ("__songlua_state_basezoom", state.basezoom),
        ("__songlua_state_basezoom_x", state.basezoom_x),
        ("__songlua_state_basezoom_y", state.basezoom_y),
        ("__songlua_state_basezoom_z", state.basezoom_z),
        ("__songlua_state_base_alpha", state.base_alpha),
        ("__songlua_state_rot_x_deg", state.rot_x_deg),
        ("__songlua_state_rot_y_deg", state.rot_y_deg),
        ("__songlua_state_rot_z_deg", state.rot_z_deg),
        ("__songlua_state_halign", state.halign),
        ("__songlua_state_valign", state.valign),
        ("__songlua_state_effect_period", state.effect_period),
    ] {
        sprites::set(call, id, key, Value::Number(f64::from(value)))?;
    }
    for (key, values) in [
        ("__songlua_state_quaternion", state.quaternion.as_slice()),
        (
            "__songlua_state_base_rotation",
            state.base_rotation.as_slice(),
        ),
        ("__songlua_state_glow", state.glow.as_slice()),
        (
            "__songlua_state_effect_magnitude",
            state.effect_magnitude.as_slice(),
        ),
    ]
    .into_iter()
    .chain(
        state
            .size
            .as_ref()
            .map(|size| ("__songlua_state_size", size.as_slice())),
    )
    .chain(
        state
            .stretch_rect
            .as_ref()
            .map(|rect| ("__songlua_state_stretch_rect", rect.as_slice())),
    ) {
        let value = sprites::vector_value(call, values)?;
        call.with_roots(&[value], |call| sprites::set(call, id, key, value))?;
    }
    let diffuse = sprites::vector_value(call, &state.diffuse)?;
    call.with_roots(&[diffuse], |call| {
        sprites::set(call, id, "__songlua_state_diffuse", diffuse)?;
        sprites::set(call, id, "__songlua_diffuse", diffuse)
    })?;
    for (key, label) in [
        (
            "__songlua_state_effect_mode",
            crate::effect_mode_label(state.effect_mode),
        ),
        (
            "__songlua_state_effect_clock",
            crate::effect_clock_label(state.effect_clock),
        ),
    ] {
        let value = call.try_intern(label.as_bytes())?;
        call.with_roots(&[value], |call| sprites::set(call, id, key, value))?;
    }
    let store = call.store();
    let actor = store.actors.get_mut(&id).unwrap();
    actor.synced_getters = None;
    actor.capture_timing_zero_at = None;
    actor.motion_default_at = None;
    actor.current.x = state.x;
    actor.current.y = state.y;
    actor.current.z = state.z;
    actor.current.aux = state.aux;
    actor.current.zoom = state.zoom;
    actor.current.zoom_x = state.zoom_x;
    actor.current.zoom_y = state.zoom_y;
    actor.current.zoom_z = state.zoom_z;
    actor.current.rot_x_deg = state.rot_x_deg;
    actor.current.rot_y_deg = state.rot_y_deg;
    actor.current.rot_z_deg = state.rot_z_deg;
    actor.current.quaternion = state.quaternion;
    actor.current.diffuse = state.diffuse;
    actor.current.glow = state.glow;
    actor.replay = Some(State {
        getters: Some(actor.current),
        ..Default::default()
    });
    actor.preparation_getters = Some([state.x, state.y, state.z, state.aux]);
    actor.state.rotation = [state.rot_x_deg, state.rot_y_deg, state.rot_z_deg];
    actor.state.visible = state.visible;
    let render = &mut actor.state.render;
    render.sprite_texture = state.sprite_texture;
    render.aft_preserve = state.aft_preserve;
    render.aft_created = state.aft_created;
    render.basezoom = state.basezoom;
    render.basezoom_x = state.basezoom_x;
    render.basezoom_y = state.basezoom_y;
    render.basezoom_z = state.basezoom_z;
    render.base_alpha = state.base_alpha;
    render.base_rotation = state.base_rotation;
    render.halign = state.halign;
    render.valign = state.valign;
    render.effect_mode = state.effect_mode;
    render.effect_clock = state.effect_clock;
    render.effect_timer = state.effect_timer;
    render.effect_no_offset = state.effect_no_offset;
    render.effect_period = state.effect_period;
    render.effect_magnitude = state.effect_magnitude;
    if let Some(size) = state.size {
        actor.state.size = size;
        render.size = Some(size);
    }
    if state.stretch_rect.is_some() {
        render.stretch_rect = state.stretch_rect;
    }
    Ok(())
}

pub(super) fn raw_set(
    call: &mut HostCall<'_>,
    actor: TableId,
    key: &'static str,
    value: Value,
) -> Result<(), Error> {
    if matches!(value, Value::Nil | Value::Boolean(_) | Value::Number(_)) {
        // Nothing to keep alive while the name is found.
        let key = call.intern_static(key.as_bytes())?;
        return call.raw_table_set(actor, key, value);
    }
    call.with_roots(&[value], |call| {
        let key = call.intern_static(key.as_bytes())?;
        call.raw_table_set(actor, key, value)
    })
}
/// Preparation exports the sampled current pose and queued destination to
/// Lua. No store borrow survives allocation or a host API operation.
pub(super) fn sync_getters(call: &mut HostCall<'_>, id: TableId) -> Result<(), Error> {
    sync_getters_inner(call, id, false)
}

/// The chronological writer owns this callback and has yet to open its stack.
pub(super) fn sync_frame_getters(call: &mut HostCall<'_>, id: TableId) -> Result<(), Error> {
    sync_getters_inner(call, id, true)
}

pub(super) const GETTER_SCALAR_COUNT: usize = 25;

#[derive(Clone, Copy)]
pub(super) struct SyncedGetters {
    pub(super) fields_version: u32,
    scalars: [f32; GETTER_SCALAR_COUNT],
    diffuse: [f32; 4],
    glow: [f32; 4],
    quaternion: [f32; 4],
    vertex_colors: Option<[[f32; 4]; 4]>,
}

impl SyncedGetters {
    #[inline]
    pub(super) fn current_aux(&self) -> f32 {
        self.scalars[21]
    }
    #[inline]
    pub(super) fn current_xyz(&self) -> [f32; 3] {
        [self.scalars[22], self.scalars[23], self.scalars[24]]
    }
    #[inline]
    pub(super) fn advance_version(&mut self, ver_before: u32, ver_after: u32) {
        if self.fields_version == ver_before {
            self.fields_version = ver_after;
        }
    }
    #[inline]
    pub(super) fn patch_current_xyz(&mut self, ver_before: u32, ver_after: u32, xyz: [f32; 3]) {
        if self.fields_version != ver_before {
            return;
        }
        self.scalars[22] = xyz[0];
        self.scalars[23] = xyz[1];
        self.scalars[24] = xyz[2];
        self.fields_version = ver_after;
    }
    pub(super) fn patch_perframe_write(
        &mut self,
        ver_before: u32,
        ver_after: u32,
        s: &crate::SongLuaOverlayState,
    ) {
        if self.fields_version != ver_before {
            return;
        }
        self.scalars[0] = s.aux;
        self.scalars[1] = s.x;
        self.scalars[2] = s.y;
        self.scalars[3] = s.z;
        self.scalars[4] = s.zoom;
        self.scalars[5] = s.zoom_x;
        self.scalars[6] = s.zoom_y;
        self.scalars[7] = s.zoom_z;
        self.scalars[8] = s.rot_x_deg;
        self.scalars[9] = s.rot_y_deg;
        self.scalars[10] = s.rot_z_deg;
        self.scalars[21] = s.aux;
        self.scalars[22] = s.x;
        self.scalars[23] = s.y;
        self.scalars[24] = s.z;
        self.diffuse = s.diffuse;
        self.glow = s.glow;
        self.quaternion = s.quaternion;
        self.fields_version = ver_after;
    }
}

#[inline]
fn vec4_bits_eq(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0].to_bits() == b[0].to_bits()
        && a[1].to_bits() == b[1].to_bits()
        && a[2].to_bits() == b[2].to_bits()
        && a[3].to_bits() == b[3].to_bits()
}

#[inline]
fn vertex_colors_bits_eq(a: Option<[[f32; 4]; 4]>, b: Option<[[f32; 4]; 4]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            vec4_bits_eq(a[0], b[0])
                && vec4_bits_eq(a[1], b[1])
                && vec4_bits_eq(a[2], b[2])
                && vec4_bits_eq(a[3], b[3])
        }
        _ => false,
    }
}

pub(super) fn scalar_index(key: &str) -> Option<usize> {
    Some(match key {
        "__songlua_state_aux" => 0,
        "__songlua_state_x" => 1,
        "__songlua_state_y" => 2,
        "__songlua_state_z" => 3,
        "__songlua_state_zoom" => 4,
        "__songlua_state_zoom_x" => 5,
        "__songlua_state_zoom_y" => 6,
        "__songlua_state_zoom_z" => 7,
        "__songlua_state_rot_x_deg" => 8,
        "__songlua_state_rot_y_deg" => 9,
        "__songlua_state_rot_z_deg" => 10,
        "__songlua_state_skew_x" => 11,
        "__songlua_state_skew_y" => 12,
        "__songlua_state_cropleft" => 13,
        "__songlua_state_cropright" => 14,
        "__songlua_state_croptop" => 15,
        "__songlua_state_cropbottom" => 16,
        "__songlua_state_fadeleft" => 17,
        "__songlua_state_faderight" => 18,
        "__songlua_state_fadetop" => 19,
        "__songlua_state_fadebottom" => 20,
        "__songlua_aux" => 21,
        "__songlua_current_x" => 22,
        "__songlua_current_y" => 23,
        "__songlua_current_z" => 24,
        _ => return None,
    })
}

const GETTER_SCALAR_FIELDS: [Option<fields::Field>; GETTER_SCALAR_COUNT] = [
    Some(fields::Field::STATE_AUX),
    Some(fields::Field::STATE_X),
    Some(fields::Field::STATE_Y),
    Some(fields::Field::STATE_Z),
    Some(fields::Field::STATE_ZOOM),
    Some(fields::Field::STATE_ZOOM_X),
    Some(fields::Field::STATE_ZOOM_Y),
    Some(fields::Field::STATE_ZOOM_Z),
    Some(fields::Field::STATE_ROT_X_DEG),
    Some(fields::Field::STATE_ROT_Y_DEG),
    Some(fields::Field::STATE_ROT_Z_DEG),
    Some(fields::Field::STATE_SKEW_X),
    Some(fields::Field::STATE_SKEW_Y),
    Some(fields::Field::STATE_CROPLEFT),
    Some(fields::Field::STATE_CROPRIGHT),
    Some(fields::Field::STATE_CROPTOP),
    Some(fields::Field::STATE_CROPBOTTOM),
    Some(fields::Field::STATE_FADELEFT),
    Some(fields::Field::STATE_FADERIGHT),
    Some(fields::Field::STATE_FADETOP),
    Some(fields::Field::STATE_FADEBOTTOM),
    None,
    None,
    None,
    None,
];

#[allow(clippy::too_many_arguments)]
pub(super) fn propagate_raw_existing_write(
    actor: &mut Actor,
    id: TableId,
    ver_before: u32,
    ver_after: u32,
    same_keys_added: bool,
    key: &str,
    value: Value,
    update: &crate::SongLuaOverlayUpdateValue,
) {
    if actor.known.matches(id, ver_before) {
        if let Some(field) = fields::Field::from_key(key) {
            actor.known.patch(id, field, value);
        }
        actor.known.advance_version(id, ver_before, ver_after);
    }
    if same_keys_added
        && let Some(reset) = &mut actor.baked_capture_reset
        && reset.fields == ver_before
    {
        reset.fields = ver_after;
    }
    if actor.capture_timing_zero_at == Some(ver_before) {
        actor.capture_timing_zero_at = Some(ver_after);
    }
    if let Some(motion) = &mut actor.motion_default_at
        && motion.fields_ver == ver_before
        && !matches!(
            key,
            "__songlua_state_rainbow" | "__songlua_state_effect_mode" | "__songlua_state_spin"
        )
    {
        motion.fields_ver = ver_after;
    }
    if let Some(synced) = &mut actor.synced_getters
        && synced.fields_version == ver_before
    {
        let mut valid = true;
        if let Some(idx) = scalar_index(key) {
            if let crate::SongLuaOverlayUpdateValue::F32(v) = update {
                synced.scalars[idx] = *v;
            } else {
                valid = false;
            }
        } else if matches!(key, "__songlua_state_diffuse" | "__songlua_diffuse") {
            if let crate::SongLuaOverlayUpdateValue::Vec4(v) = update {
                synced.diffuse = *v;
            } else {
                valid = false;
            }
        } else if key == "__songlua_state_quaternion" {
            if let crate::SongLuaOverlayUpdateValue::Quaternion(v) = update {
                synced.quaternion = *v;
            } else {
                valid = false;
            }
        } else if key == "__songlua_state_glow" {
            if let crate::SongLuaOverlayUpdateValue::Vec4(v) = update {
                synced.glow = *v;
            } else {
                valid = false;
            }
        } else if key == "__songlua_state_vertex_colors" {
            valid = false;
        }
        if valid {
            synced.fields_version = ver_after;
        } else {
            actor.synced_getters = None;
        }
    }
}

fn write_vertex_colors(
    call: &mut HostCall<'_>,
    id: TableId,
    colors: Option<[[f32; 4]; 4]>,
) -> Result<Value, Error> {
    if let Some(colors) = colors {
        let table = call.try_new_table()?;
        let val = Value::Table(table);
        call.with_roots(&[val], |call| {
            for (i, color) in colors.iter().enumerate() {
                let value = sprites::vector_value(call, color)?;
                call.raw_table_set(table, Value::Number((i + 1) as f64), value)?;
            }
            raw_set(call, id, "__songlua_state_vertex_colors", val)
        })?;
        Ok(val)
    } else {
        raw_set(call, id, "__songlua_state_vertex_colors", Value::Nil)?;
        Ok(Value::Nil)
    }
}

fn sync_getters_inner(
    call: &mut HostCall<'_>,
    id: TableId,
    presize_arrays: bool,
) -> Result<(), Error> {
    let poses = {
        let store = call.store();
        let fallback = song_pose::mode(&store, id);
        let actor = store.actors.get_mut(&id).unwrap();
        if actor.replay.is_some() {
            actor.sync_rotation_getters();
            let dest = if fallback {
                *actor.getter_destination()
            } else {
                *actor.destination()
            };
            if fallback {
                actor.state.rotation = [dest.rot_x_deg, dest.rot_y_deg, dest.rot_z_deg];
            }
            Some((
                actor.current,
                dest,
                actor.synced_getters.as_deref().copied(),
            ))
        } else {
            None
        }
    };
    let Some((current, dest, prev_synced)) = poses else {
        return Ok(());
    };
    const SCALAR_NAMES: [&str; GETTER_SCALAR_COUNT] = [
        "__songlua_state_aux",
        "__songlua_state_x",
        "__songlua_state_y",
        "__songlua_state_z",
        "__songlua_state_zoom",
        "__songlua_state_zoom_x",
        "__songlua_state_zoom_y",
        "__songlua_state_zoom_z",
        "__songlua_state_rot_x_deg",
        "__songlua_state_rot_y_deg",
        "__songlua_state_rot_z_deg",
        "__songlua_state_skew_x",
        "__songlua_state_skew_y",
        "__songlua_state_cropleft",
        "__songlua_state_cropright",
        "__songlua_state_croptop",
        "__songlua_state_cropbottom",
        "__songlua_state_fadeleft",
        "__songlua_state_faderight",
        "__songlua_state_fadetop",
        "__songlua_state_fadebottom",
        "__songlua_aux",
        "__songlua_current_x",
        "__songlua_current_y",
        "__songlua_current_z",
    ];
    const SCALARS: [&[u8]; GETTER_SCALAR_COUNT] = [
        b"__songlua_state_aux",
        b"__songlua_state_x",
        b"__songlua_state_y",
        b"__songlua_state_z",
        b"__songlua_state_zoom",
        b"__songlua_state_zoom_x",
        b"__songlua_state_zoom_y",
        b"__songlua_state_zoom_z",
        b"__songlua_state_rot_x_deg",
        b"__songlua_state_rot_y_deg",
        b"__songlua_state_rot_z_deg",
        b"__songlua_state_skew_x",
        b"__songlua_state_skew_y",
        b"__songlua_state_cropleft",
        b"__songlua_state_cropright",
        b"__songlua_state_croptop",
        b"__songlua_state_cropbottom",
        b"__songlua_state_fadeleft",
        b"__songlua_state_faderight",
        b"__songlua_state_fadetop",
        b"__songlua_state_fadebottom",
        b"__songlua_aux",
        b"__songlua_current_x",
        b"__songlua_current_y",
        b"__songlua_current_z",
    ];
    let scalars = [
        dest.aux,
        dest.x,
        dest.y,
        dest.z,
        dest.zoom,
        dest.zoom_x,
        dest.zoom_y,
        dest.zoom_z,
        dest.rot_x_deg,
        dest.rot_y_deg,
        dest.rot_z_deg,
        dest.skew_x,
        dest.skew_y,
        dest.cropleft,
        dest.cropright,
        dest.croptop,
        dest.cropbottom,
        dest.fadeleft,
        dest.faderight,
        dest.fadetop,
        dest.fadebottom,
        current.aux,
        current.x,
        current.y,
        current.z,
    ];
    let ver_before = call.raw_fields_version(id)?;
    let added_before = call.raw_string_keys_added(id)?;
    if let Some(prev) = prev_synced
        && prev.fields_version == ver_before
    {
        let mut known_patches: deadlib_collection::SmallVec<[(fields::Field, Value); 8]> =
            deadlib_collection::SmallVec::new();
        for i in 0..GETTER_SCALAR_COUNT {
            if scalars[i].to_bits() != prev.scalars[i].to_bits() {
                let value = Value::Number(f64::from(scalars[i]));
                raw_set(call, id, SCALAR_NAMES[i], value)?;
                if let Some(field) = GETTER_SCALAR_FIELDS[i] {
                    known_patches.push((field, value));
                }
            }
        }
        if !vec4_bits_eq(dest.diffuse, prev.diffuse) {
            let value = sprites::vector_value(call, &dest.diffuse)?;
            raw_set(call, id, "__songlua_diffuse", value)?;
            let value = sprites::vector_value(call, &dest.diffuse)?;
            raw_set(call, id, "__songlua_state_diffuse", value)?;
            known_patches.push((fields::Field::STATE_DIFFUSE, value));
        }
        if !vec4_bits_eq(dest.glow, prev.glow) {
            let value = sprites::vector_value(call, &dest.glow)?;
            raw_set(call, id, "__songlua_state_glow", value)?;
            known_patches.push((fields::Field::STATE_GLOW, value));
        }
        if !vec4_bits_eq(dest.quaternion, prev.quaternion) {
            let value = sprites::vector_value(call, &dest.quaternion)?;
            raw_set(call, id, "__songlua_state_quaternion", value)?;
            known_patches.push((fields::Field::STATE_QUATERNION, value));
        }
        let vc_changed = !vertex_colors_bits_eq(dest.vertex_colors, prev.vertex_colors);
        if vc_changed {
            let value = write_vertex_colors(call, id, dest.vertex_colors)?;
            known_patches.push((fields::Field::STATE_VERTEX_COLORS, value));
        }
        let ver_after = call.raw_fields_version(id)?;
        let same_keys_added =
            added_before < u32::MAX && call.raw_string_keys_added(id)? == added_before;
        let actor = call.store().actors.get_mut(&id).unwrap();
        if actor.known.matches(id, ver_before) {
            for (field, value) in known_patches {
                actor.known.patch(id, field, value);
            }
            actor.known.advance_version(id, ver_before, ver_after);
        }
        let state = SyncedGetters {
            fields_version: ver_after,
            scalars,
            diffuse: dest.diffuse,
            glow: dest.glow,
            quaternion: dest.quaternion,
            vertex_colors: dest.vertex_colors,
        };
        if let Some(slot) = &mut actor.synced_getters {
            **slot = state;
        } else {
            actor.synced_getters = Some(Box::new(state));
        }
        if actor.capture_timing_zero_at == Some(ver_before) {
            actor.capture_timing_zero_at = Some(ver_after);
        }
        if let Some(motion) = &mut actor.motion_default_at
            && motion.fields_ver == ver_before
        {
            motion.fields_ver = ver_after;
        }
        if !vc_changed
            && same_keys_added
            && let Some(reset) = &mut actor.baked_capture_reset
            && reset.fields == ver_before
        {
            reset.fields = ver_after;
        }
        return Ok(());
    }
    let known_valid = call
        .store_ref()
        .actors
        .get(&id)
        .is_some_and(|a| a.known.matches(id, ver_before));
    let known_vecs = if known_valid {
        let known = &call.store_ref().actors[&id].known;
        [
            None,
            known.find(fields::Field::STATE_DIFFUSE),
            known.find(fields::Field::STATE_GLOW),
            known.find(fields::Field::STATE_QUATERNION),
        ]
    } else {
        [None; 4]
    };
    let numbers = scalars.map(f64::from);
    let mut fields = call
        .store()
        .replay_getter_fields
        .take()
        .unwrap_or_else(|| Box::new(deadlib_lua::NumberFields::new(&SCALARS)));
    let result = call.raw_table_write_number_fields(id, &mut fields, &numbers);
    call.store().replay_getter_fields = Some(fields);
    result?;
    let vectors = [
        ("__songlua_diffuse", dest.diffuse),
        ("__songlua_state_diffuse", dest.diffuse),
        ("__songlua_state_glow", dest.glow),
        ("__songlua_state_quaternion", dest.quaternion),
    ];
    let mut vec_values = [Value::Nil; 4];
    let mut need_write = [false; 4];
    let mut any_write = false;
    for i in 0..4 {
        let prior = match known_vecs[i] {
            Some(v) => v,
            None => call.raw_table_get_static(id, vectors[i].0.as_bytes())?,
        };
        if perframes::existing_vector_matches(call, prior, &vectors[i].1)? {
            vec_values[i] = prior;
        } else {
            need_write[i] = true;
            any_write = true;
        }
    }
    if any_write {
        if presize_arrays {
            // These are final raw publications. All authored assignments have
            // returned, and each temporary table is popped after publication.
            let mut stack = call.native_stack()?;
            let top = stack.top();
            stack.push(Value::Table(id))?;
            let actor = stack.top_offset();
            for i in 0..4 {
                if !need_write[i] {
                    continue;
                }
                let (key, values) = vectors[i];
                stack.create_number_array(&values.map(f64::from))?;
                let value = stack.value(-1).unwrap();
                stack.raw_set_static(actor, key.as_bytes(), value)?;
                vec_values[i] = value;
                stack.set_top(top + 1)?;
            }
            stack.set_top(top)?;
            stack.finish(0)?;
        } else {
            for i in 0..4 {
                if !need_write[i] {
                    continue;
                }
                let (key, values) = vectors[i];
                let key = call.intern_static(key.as_bytes())?;
                let value = sprites::vector_value(call, &values)?;
                call.raw_table_set(id, key, value)?;
                vec_values[i] = value;
            }
        }
    }
    let vc_val = write_vertex_colors(call, id, dest.vertex_colors)?;
    let ver_after = call.raw_fields_version(id)?;
    let same_keys_added =
        added_before < u32::MAX && call.raw_string_keys_added(id)? == added_before;
    let actor = call.store().actors.get_mut(&id).unwrap();
    if actor.known.matches(id, ver_before) {
        for i in 0..GETTER_SCALAR_COUNT {
            if let Some(field) = GETTER_SCALAR_FIELDS[i] {
                actor
                    .known
                    .patch(id, field, Value::Number(f64::from(scalars[i])));
            }
        }
        actor
            .known
            .patch(id, fields::Field::STATE_DIFFUSE, vec_values[1]);
        actor
            .known
            .patch(id, fields::Field::STATE_GLOW, vec_values[2]);
        actor
            .known
            .patch(id, fields::Field::STATE_QUATERNION, vec_values[3]);
        actor
            .known
            .patch(id, fields::Field::STATE_VERTEX_COLORS, vc_val);
        actor.known.advance_version(id, ver_before, ver_after);
    }
    let state = SyncedGetters {
        fields_version: ver_after,
        scalars,
        diffuse: dest.diffuse,
        glow: dest.glow,
        quaternion: dest.quaternion,
        vertex_colors: dest.vertex_colors,
    };
    if let Some(slot) = &mut actor.synced_getters {
        **slot = state;
    } else {
        actor.synced_getters = Some(Box::new(state));
    }
    if actor.capture_timing_zero_at == Some(ver_before) {
        actor.capture_timing_zero_at = Some(ver_after);
    }
    if let Some(motion) = &mut actor.motion_default_at
        && motion.fields_ver == ver_before
    {
        motion.fields_ver = ver_after;
    }
    if same_keys_added
        && let Some(reset) = &mut actor.baked_capture_reset
        && reset.fields == ver_before
    {
        reset.fields = ver_after;
    }
    Ok(())
}

// Scalar setters export the fields they wrote, without synchronizing unrelated
// destinations. Current XYZ/aux still come from the replay's current pose.
pub(super) fn publish_scalar(
    call: &mut HostCall<'_>,
    id: TableId,
    name: &str,
) -> Result<(), Error> {
    let (poses, initial_live, synced_before) = {
        let store = call.store();
        let actor = &store.actors[&id];
        let initial_live = store.live_sources.is_some() && !store.playback && !actor.raw_live_epoch;
        let live_rotation = store.live_sources.is_some()
            && matches!(
                name,
                "rotationx"
                    | "rotationy"
                    | "rotationz"
                    | "addrotationx"
                    | "addrotationy"
                    | "addrotationz"
            );
        (
            (actor.replay.is_some() || actor.raw_live_epoch || initial_live || live_rotation)
                .then(|| (actor.current, *actor.getter_destination(), actor.state.size)),
            initial_live,
            actor.synced_getters.as_deref().copied(),
        )
    };
    let Some((current, dest, size)) = poses else {
        return Ok(());
    };
    let ver_before = call.raw_fields_version(id)?;
    let added_before = call.raw_string_keys_added(id)?;
    let mut tracked = synced_before.filter(|s| s.fields_version == ver_before);
    let keys: &[(&'static str, usize, f32)] = match name {
        "x" | "addx" => &[("__songlua_state_x", 1, dest.x)],
        "y" | "addy" => &[("__songlua_state_y", 2, dest.y)],
        "z" | "addz" => &[("__songlua_state_z", 3, dest.z)],
        "xy" => &[
            ("__songlua_state_x", 1, dest.x),
            ("__songlua_state_y", 2, dest.y),
        ],
        "aux" => &[("__songlua_state_aux", 0, dest.aux)],
        "zoom" => &[
            ("__songlua_state_zoom", 4, dest.zoom),
            ("__songlua_state_zoom_x", 5, dest.zoom_x),
            ("__songlua_state_zoom_y", 6, dest.zoom_y),
            ("__songlua_state_zoom_z", 7, dest.zoom_z),
        ],
        "zoomx" => &[("__songlua_state_zoom_x", 5, dest.zoom_x)],
        "zoomy" => &[("__songlua_state_zoom_y", 6, dest.zoom_y)],
        "zoomz" => &[("__songlua_state_zoom_z", 7, dest.zoom_z)],
        "rotationx" | "addrotationx" => &[("__songlua_state_rot_x_deg", 8, dest.rot_x_deg)],
        "rotationy" | "addrotationy" => &[("__songlua_state_rot_y_deg", 9, dest.rot_y_deg)],
        "rotationz" | "addrotationz" => &[("__songlua_state_rot_z_deg", 10, dest.rot_z_deg)],
        _ => &[],
    };
    let mut known_patches: deadlib_collection::SmallVec<[(fields::Field, Value); 6]> =
        deadlib_collection::SmallVec::new();
    for &(key, idx, value) in keys {
        let unchanged = tracked
            .as_ref()
            .is_some_and(|s| s.scalars[idx].to_bits() == value.to_bits());
        if !unchanged {
            let v = Value::Number(f64::from(value));
            raw_set(call, id, key, v)?;
            if let Some(field) = GETTER_SCALAR_FIELDS[idx] {
                known_patches.push((field, v));
            }
            if let Some(s) = &mut tracked {
                s.scalars[idx] = value;
            }
        }
        let current = match idx {
            1 => Some(("__songlua_current_x", 22, current.x)),
            2 => Some(("__songlua_current_y", 23, current.y)),
            3 => Some(("__songlua_current_z", 24, current.z)),
            0 => Some(("__songlua_aux", 21, current.aux)),
            _ => None,
        };
        if let Some((key, cur_idx, value)) = current
            && !initial_live
        {
            let unchanged = tracked
                .as_ref()
                .is_some_and(|s| s.scalars[cur_idx].to_bits() == value.to_bits());
            if !unchanged {
                raw_set(call, id, key, Value::Number(f64::from(value)))?;
                if let Some(s) = &mut tracked {
                    s.scalars[cur_idx] = value;
                }
            }
        }
    }
    if matches!(name, "SetWidth" | "SetHeight" | "setsize") {
        let value = sprites::vector_value(call, &size)?;
        raw_set(call, id, "__songlua_state_size", value)?;
        known_patches.push((fields::Field::STATE_SIZE, value));
    }
    let ver_after = call.raw_fields_version(id)?;
    let same_keys_added =
        added_before < u32::MAX && call.raw_string_keys_added(id)? == added_before;
    let actor = call.store().actors.get_mut(&id).unwrap();
    if actor.known.matches(id, ver_before) {
        for (field, value) in known_patches {
            actor.known.patch(id, field, value);
        }
        actor.known.advance_version(id, ver_before, ver_after);
    }
    if let Some(mut s) = tracked {
        s.fields_version = ver_after;
        if let Some(slot) = &mut actor.synced_getters {
            **slot = s;
        } else {
            actor.synced_getters = Some(Box::new(s));
        }
    }
    if actor.capture_timing_zero_at == Some(ver_before) {
        actor.capture_timing_zero_at = Some(ver_after);
    }
    if let Some(motion) = &mut actor.motion_default_at
        && motion.fields_ver == ver_before
    {
        motion.fields_ver = ver_after;
    }
    if same_keys_added
        && let Some(reset) = &mut actor.baked_capture_reset
        && reset.fields == ver_before
    {
        reset.fields = ver_after;
    }
    Ok(())
}

impl Actors {
    pub(crate) fn advance_song_replay(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        seconds: f64,
        delta: f64,
    ) -> Result<bool, Error> {
        let first = {
            let store = vm.store();
            if store
                .replay_frame
                .is_none_or(|(owner, _)| owner != screen.id)
            {
                return vm.with_native_stack(|stack| {
                    Err(stack.error(b"song preparation replay has not started"))
                });
            }
            store.replay_frame = Some((screen.id, seconds));
            store.next
        };
        let previous = std::mem::replace(&mut vm.store().replay_advancing, true);
        let result = self.advance(vm, screen, delta);
        vm.store().replay_advancing = previous;
        song_activation::adopt_created(vm.store(), screen.id, first);
        result
    }

    pub(crate) fn capture_song_tween_replay(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
    ) -> Option<HashMap<TableId, super::super::SongTweenReplay>> {
        let store = vm.store();
        let (owner, time) = store.replay_frame?;
        if owner != screen.id {
            return None;
        }
        let ids = store.scenes.get(&screen.id)?.actors.clone();
        let mut result = HashMap::new();
        for id in ids {
            let actor = store.actors.get_mut(&id).unwrap();
            lifecycle::sample_replay(actor, time as f32);
            let Some(replay) = &actor.replay else {
                continue;
            };
            let values = crate::tween_pose::TARGETS
                .into_iter()
                .filter(|target| replay.targets & (1u128 << *target as usize) != 0)
                .map(|target| (target, actor.current.get(target)))
                .collect();
            result.insert(
                id,
                super::super::SongTweenReplay {
                    progress: replay.progress.clone(),
                    values,
                },
            );
        }
        Some(result)
    }

    pub(crate) fn publish_song_tween_frame(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        actors: &[Value],
        mut poses: Option<&mut [crate::SongLuaOverlayState]>,
    ) -> bool {
        let store = vm.store();
        let Some((owner, second)) = store.replay_frame else {
            return false;
        };
        if owner != screen.id {
            return false;
        }
        let Some(scene) = store.scenes.get_mut(&screen.id) else {
            return false;
        };
        let Some(capture) = scene
            .song_session
            .as_mut()
            .and_then(|session| session.messages.as_mut())
        else {
            return false;
        };
        // Getter-only fallback state also uses State, but has no native queue.
        // Sample the complete native replay set, including callback-only actors.
        for &id in &scene.actors {
            let actor = store.actors.get_mut(&id).unwrap();
            if actor.capture.is_none() {
                lifecycle::sample_replay(actor, second as f32);
            }
        }
        for (pose_index, &value) in actors.iter().enumerate() {
            let Value::Table(id) = value else {
                continue;
            };
            let Some(actor) = store.actors.get(&id).filter(|a| a.capture.is_none()) else {
                continue;
            };
            let Some(replay) = &actor.replay else {
                continue;
            };
            let (targets, pose) = (replay.targets, actor.current);
            if let Some(state) = poses
                .as_deref_mut()
                .and_then(|poses| poses.get_mut(pose_index))
            {
                pose.write_to(state);
            }
            if let Some(&index) = capture.indices.get(&id) {
                capture.immediate.publish_pose(index, targets, pose);
            }
        }
        true
    }
}
