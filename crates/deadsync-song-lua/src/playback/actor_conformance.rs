//! Read-only access to production actor math for native ITGmania fixtures.
//!
//! ITGmania serializes matrices by row while the renderer stores columns. The adapter
//! below transposes storage only; actor coordinates and projected positions are
//! compared in ITGmania's logical top-left screen space without exemptions.

use super::*;
use deadlib_assets::AssetManager;

#[derive(Clone, Copy, Debug)]
pub struct EffectSample {
    pub tint: [f32; 4],
    pub glow: [f32; 4],
    pub position: [f32; 3],
    pub scale: [f32; 3],
    pub rotation: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct SpriteVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[must_use]
pub fn effect_sample(state: SongLuaOverlayState, time: f32, beat: f32) -> EffectSample {
    let mut sample = EffectSample {
        tint: state.diffuse,
        glow: state.glow,
        position: [state.x, state.y, state.z],
        scale: {
            let [x, y] = song_lua_overlay_axis_scale(state);
            [x, y, song_lua_overlay_z_scale(state)]
        },
        rotation: [state.rot_x_deg, state.rot_y_deg, state.rot_z_deg],
    };
    song_lua_apply_overlay_effect(
        state,
        time,
        beat,
        0,
        &mut sample.tint,
        &mut sample.glow,
        &mut sample.position,
        &mut sample.scale,
        &mut sample.rotation,
    );
    sample
}

/// Read the deterministic draw transform, keeping the base Lua state unchanged.
#[must_use]
pub fn transform_state(state: SongLuaOverlayState, clock: [f32; 2]) -> SongLuaOverlayState {
    song_lua_pulse_parent(song_lua_pre_draw_state(state, clock), clock)
}

#[must_use]
pub fn vibration_sample(mut position: [f32; 3], magnitude: [f32; 3], jitter: [f32; 3]) -> [f32; 3] {
    for axis in 0..3 {
        position[axis] += magnitude[axis] * jitter[axis];
    }
    position
}

#[must_use]
pub fn actor_matrix(
    position: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
    skew: [f32; 2],
) -> [[f32; 4]; 4] {
    matrix_rows(
        Matrix4::from_translation(Vector3::from(position))
            * song_lua_overlay_local_transform(rotation, skew[0], skew[1])
            * Matrix4::from_scale(Vector3::from(scale)),
    )
}

#[must_use]
pub fn sprite_matrix(
    position: [f32; 3],
    rotation: [f32; 3],
    base_rotation: [f32; 3],
    zoom: [f32; 3],
    base_zoom: [f32; 3],
    size: [f32; 2],
    alignment: [f32; 2],
    skew: [f32; 2],
) -> [[f32; 4]; 4] {
    let rotation = std::array::from_fn(|axis| rotation[axis] + base_rotation[axis]);
    let scale = std::array::from_fn(|axis| zoom[axis] * base_zoom[axis]);
    let align = Vector3::new(
        (0.5 - alignment[0]) * size[0],
        (0.5 - alignment[1]) * size[1],
        0.0,
    );
    matrix_rows(
        Matrix4::from_translation(Vector3::from(position))
            * song_lua_overlay_local_transform(rotation, 0.0, 0.0)
            * Matrix4::from_scale(Vector3::from(scale))
            * Matrix4::from_translation(align)
            * song_lua_overlay_local_transform([0.0; 3], skew[0], skew[1]),
    )
}

#[must_use]
pub fn overlay_sprite_matrix(state: SongLuaOverlayState, size: [f32; 2]) -> [[f32; 4]; 4] {
    matrix_rows(song_lua_overlay_sprite_matrix(
        state,
        size,
        [state.x, state.y, state.z],
        [state.rot_x_deg, state.rot_y_deg, state.rot_z_deg],
        [1.0; 3],
    ))
}

#[must_use]
pub fn multiply_matrices(left: [[f32; 4]; 4], right: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    matrix_rows(matrix_from_rows(left) * matrix_from_rows(right))
}

#[must_use]
pub fn matrix_rows(matrix: Matrix4) -> [[f32; 4]; 4] {
    let columns = matrix.to_cols_array_2d();
    std::array::from_fn(|row| std::array::from_fn(|column| columns[column][row]))
}

fn matrix_from_rows(rows: [[f32; 4]; 4]) -> Matrix4 {
    Matrix4::from_cols_array_2d(&std::array::from_fn(|column| {
        std::array::from_fn(|row| rows[row][column])
    }))
}

#[must_use]
pub fn view_projection(
    screen: [u32; 2],
    fov: f32,
    vanishpoint: [f32; 2],
) -> ([[f32; 4]; 4], [[f32; 4]; 4]) {
    deadlib_present::space::set_current_window_px(screen[0], screen[1]);
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        screen[0] as f32,
        screen[1] as f32,
    ));
    let (view, projection) = song_lua_overlay_view_proj(
        SongLuaOverlayState {
            fov: Some(fov),
            vanishpoint: Some(vanishpoint),
            ..SongLuaOverlayState::default()
        },
        screen[0] as f32,
        screen[1] as f32,
    )
    .expect("valid conformance camera");
    (matrix_rows(view), matrix_rows(projection))
}

#[must_use]
pub fn project_world(view_projection: [[f32; 4]; 4], world: [f32; 4]) -> [f32; 4] {
    (matrix_from_rows(view_projection) * Vector4::from(world)).to_array()
}

#[must_use]
pub fn screen_matrix(state: SongLuaOverlayState, clock: [f32; 2]) -> [[f32; 4]; 4] {
    matrix_rows(song_lua_draw_matrix(state, clock).0)
}

#[must_use]
pub fn crop_fade_vertices(state: SongLuaOverlayState, size: [f32; 2]) -> Vec<SpriteVertex> {
    let (center, cropped_size) =
        song_lua_overlay_rect(state, size, 1.0, 1.0, 1.0, 1.0).expect("visible sprite");
    let actor = song_lua_flat_skewed_overlay_actor(
        Arc::from("conformance"),
        state.diffuse,
        BlendMode::Alpha,
        0,
        center,
        cropped_size,
        [state.rot_x_deg, state.rot_y_deg, state.rot_z_deg],
        song_lua_overlay_uvs(state, None, &[], false, false, 0.0, 0.0),
        state,
        false,
        false,
        0.0,
        None,
    )
    .expect("visible conformance sprite");
    let Actor::TexturedMesh { vertices, .. } = actor else {
        panic!("crop/fade conformance actor did not produce a textured mesh");
    };
    vertices
        .iter()
        .map(|vertex| SpriteVertex {
            position: vertex.pos,
            uv: vertex.uv,
            color: vertex.color,
        })
        .collect()
}

#[must_use]
pub fn stable_draw_order(input: &[(String, i32)]) -> Vec<String> {
    let overlays: Vec<
        crate::SongLuaOverlayActor<
            crate::SongLuaOverlayKind<(), TexturedMeshVertex, TextAttribute>,
        >,
    > = input
        .iter()
        .map(|(name, draw_order)| SongLuaOverlayActor {
            kind: SongLuaOverlayKind::Actor,
            name: Some(name.clone()),
            parent_index: None,
            initial_state: SongLuaOverlayState {
                draw_order: *draw_order,
                ..SongLuaOverlayState::default()
            },
            message_commands: Vec::new(),
        })
        .collect::<Vec<_>>();
    let mut indices = (0..overlays.len()).collect::<Vec<_>>();
    song_lua_sort_static_children(&overlays, &mut indices);
    indices
        .into_iter()
        .map(|index| overlays[index].name.clone().expect("test actor name"))
        .collect()
}

/// Compose a complete layer through the same parent-inheritance path used by
/// gameplay. Whole-song archive tests feed sampled local states into this
/// adapter; no test-only transform implementation is involved.
#[must_use]
pub fn compose_overlay_states<S: NoteskinSlot + Clone>(
    overlays: &[SongLuaOverlayActor<S>],
    local_states: &[SongLuaOverlayState],
    screen: [f32; 2],
    clock: [f32; 2],
) -> Vec<SongLuaOverlayState> {
    compose_layer_overlay_states(overlays, local_states, screen, clock, [SongLuaOverlayState::default(); 2])
}

/// Include the retained SongBackground/SongForeground parent and the layer's
/// own captured parent. AFT contents keep the capture's texture-space boundary,
/// as in the ordinary production layer builder.
#[must_use]
pub fn compose_layer_overlay_states<S: NoteskinSlot + Clone>(
    overlays: &[SongLuaOverlayActor<S>],
    local_states: &[SongLuaOverlayState],
    screen: [f32; 2],
    clock: [f32; 2],
    parents: [SongLuaOverlayState; 2],
) -> Vec<SongLuaOverlayState> {
    let mut out = Vec::with_capacity(overlays.len());
    song_lua_overlay_states_from_local_all_into(
        overlays,
        local_states,
        screen[0],
        screen[1],
        &mut out,
        clock,
    );
    // Audit the same texture-space states used by the capture renderer.
    // Global composition alone includes placement that BeginRenderingTo resets.
    let topology = SongLuaOverlayTopologyIndex::new(overlays);
    if topology
        .aft_ancestors
        .iter()
        .any(|index| index.get().is_some())
    {
        let order = song_lua_overlay_order_cache_from(overlays, &[]);
        let mut capture = out.clone();
        for (index, overlay) in overlays.iter().enumerate() {
            if !matches!(overlay.kind, SongLuaOverlayKind::ActorFrameTexture { .. }) {
                continue;
            }
            song_lua_fill_capture_overlay_states(
                overlays,
                &out,
                local_states,
                &order,
                index,
                screen[0],
                screen[1],
                &mut capture,
                clock,
            );
            for (child, ancestor) in topology.aft_ancestors.iter().enumerate() {
                if ancestor.get() == Some(index) {
                    out[child] = capture[child];
                }
            }
        }
    }
    let parent = song_lua_layer_parent_state::<S>(parents[0], parents[1], screen, clock);
    if parent != SongLuaOverlayState::default() {
        for (index, state) in out.iter_mut().enumerate() {
            if topology.aft_ancestors[index].get().is_none() {
                *state = song_lua_layer_parent_state::<S>(parent, *state, screen, clock);
            }
        }
    }
    out
}

/// Headless production overlay builder used by whole-song archives. Texture
/// dimensions come from the source image/movie or normal compilation registry;
/// one transparent pixel buffer per compiled key is enough because actor
/// composition consumes metadata and handles, not sampled pixels.
pub struct WholeSongComposer {
    assets: AssetManager,
    movie_dimensions: Option<crate::SongLuaMovieDimensionsProbe>,
    mesh_scratch: Vec<SongLuaProjectedMeshScratch>,
    topology: SongLuaOverlayTopologyIndex,
    manual: SongLuaManualScratch,
}

impl WholeSongComposer {
    fn refresh_layout<S: NoteskinSlot + Clone>(&mut self, overlays: &[SongLuaOverlayActor<S>]) {
        // The GPU shell refreshes live Sprite and AMV resources before composition.
        // Headless playback owns its own registry; refresh current published keys
        // at this shared entry point, including recorded and AFT-layer draws.
        // This scans the current overlay slice; existing keys return immediately.
        for overlay in overlays {
            match &overlay.kind {
                SongLuaOverlayKind::Sprite { texture_key, .. }
                | SongLuaOverlayKind::ActorMultiVertex {
                    texture_key: Some(texture_key), ..
                } => queue_texture(&mut self.assets, texture_key, self.movie_dimensions),
                _ => {}
            }
        }
        if self.mesh_scratch.len() == overlays.len() {
            self.topology.refresh_texture_bindings(overlays);
            return;
        }
        self.topology.refresh_wrappers(overlays);
        // A newly owned wrapper may gain or change its camera on later updates.
        self.topology.dynamic_camera_scope = true;
        self.manual.refresh_owners(overlays);
        self.mesh_scratch.extend(song_lua_projected_mesh_scratch_for(
            &overlays[self.mesh_scratch.len()..],
        ));
    }

    /// Read the actual resource identity bound by production composition.
    #[must_use]
    pub fn texture_key(&self, handle: deadlib_render_core::TextureHandle) -> &str {
        self.assets.texture_context().texture_key(handle)
    }

    /// Read the world-space basis and camera view used by the production Model
    /// builder. The actor instance supplies its own local-to-world transform.
    #[must_use]
    pub fn model_matrices(
        &self,
        states: &[SongLuaOverlayState],
        index: usize,
        screen: [f32; 2],
    ) -> [[[f32; 4]; 4]; 2] {
        let [_, view, space] = song_lua_model_camera(
            self.topology.camera_state(states, index),
            screen_width() / screen[0].max(1.0),
            screen_height() / screen[1].max(1.0),
        );
        [matrix_rows(space), matrix_rows(view)]
    }

    /// Stable resource identity allocated by the production song topology.
    #[must_use]
    pub fn capture_handle(&self, index: usize) -> Option<deadlib_render_core::TextureHandle> {
        self.topology
            .aft_texture_handles
            .get(index)
            .copied()
            .filter(|handle| *handle != 0)
    }

    #[must_use]
    pub fn new<S: NoteskinSlot + Clone>(
        overlays: &[SongLuaOverlayActor<S>],
        movie_dimensions: Option<crate::SongLuaMovieDimensionsProbe>,
    ) -> Self {
        let mut assets = AssetManager::<()>::new();
        let mut queue = |key: &str| queue_texture(&mut assets, key, movie_dimensions);
        for overlay in overlays {
            match &overlay.kind {
                SongLuaOverlayKind::Quad => queue(&white_texture_key()),
                SongLuaOverlayKind::Sprite {
                    texture_key,
                    textures,
                    ..
                } => {
                    queue(texture_key);
                    for texture in textures.iter() {
                        queue(&texture.key);
                    }
                }
                SongLuaOverlayKind::ActorMultiVertex {
                    texture_key: Some(texture_key),
                    ..
                } => queue(texture_key),
                SongLuaOverlayKind::NoteskinActor { slots, .. } => {
                    for slot in slots.iter() {
                        queue(slot.texture_key_shared().as_ref());
                        if let Some((key, _)) = slot.model_additive(0.0) {
                            queue(&key);
                        }
                        for key in slot
                            .model_texture_keys()
                            .iter()
                            .chain(slot.model_additive_keys())
                        {
                            queue(key);
                        }
                    }
                }
                SongLuaOverlayKind::Model { layers } => {
                    for layer in layers.iter() {
                        queue(&layer.texture_key);
                        if let Some(key) = &layer.additive {
                            queue(key);
                        }
                        for key in layer
                            .texture_frames
                            .iter()
                            .chain(layer.additive_frames.iter())
                            .filter_map(|frame| frame.texture_key.as_ref())
                        {
                            queue(key);
                        }
                    }
                }
                _ => {}
            }
        }
        Self {
            assets,
            movie_dimensions,
            mesh_scratch: song_lua_projected_mesh_scratch_for(overlays),
            topology: SongLuaOverlayTopologyIndex::new(overlays),
            manual: SongLuaManualScratch::new(overlays),
        }
    }

    /// Initialize the same song-entry draw plan as gameplay from compile data.
    pub fn set_draw_frames<S: NoteskinSlot + Clone>(
        &mut self,
        overlays: &[SongLuaOverlayActor<S>],
        frames: &[SongLuaDrawFrame],
    ) {
        self.refresh_layout(overlays);
        self.manual = SongLuaManualScratch::with_frames(overlays, Arc::from(frames));
    }

    /// Materialize every pass together before inspecting leaves. Repeated RGB
    /// draws therefore cannot pass by mutating one shared geometry buffer.
    /// Each result retains the world basis and view from its compiled draw
    /// camera, which may differ from the actor's automatic ancestor camera.
    #[must_use]
    pub fn render_manual_frame<S: NoteskinSlot + Clone>(
        &mut self,
        overlays: &[SongLuaOverlayActor<S>],
        states: &[SongLuaOverlayState],
        screen: [f32; 2],
        seconds: f32,
        beat: f32,
    ) -> Vec<(usize, deadlib_render_core::RenderFrame, [[[f32; 4]; 4]; 2])> {
        deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
            screen[0], screen[1],
        ));
        let Some(index) = self.manual.frame_at(seconds) else {
            return Vec::new();
        };
        self.render_recorded_index(overlays, states, screen, seconds, beat, index, false)
    }

    /// Compose a recorded command/update submission through gameplay's draw
    /// program. Native observations are never used to construct these actors.
    pub fn render_recorded_frame<S: NoteskinSlot + Clone>(
        &mut self, overlays: &[SongLuaOverlayActor<S>], states: &[SongLuaOverlayState],
        frame: &SongLuaDrawFrame, screen: [f32; 2], seconds: f32, beat: f32,
    ) -> Vec<(usize, deadlib_render_core::RenderFrame)> {
        deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(screen[0], screen[1]));
        self.manual = SongLuaManualScratch::with_frames(overlays, Arc::from([frame.clone()]));
        self.render_recorded_index(overlays, states, screen, seconds, beat, 0, true)
            .into_iter().map(|(actor, frame, _)| (actor, frame)).collect()
    }

    /// Exercise the complete production layer path, retaining each target pass
    /// separately so an early Draw and the later automatic draw stay observable.
    pub fn render_layer_capture_frames<S: NoteskinSlot + Clone>(
        &mut self, overlays: &[SongLuaOverlayActor<S>], local: &[SongLuaOverlayState],
        screen: [f32; 2], seconds: f32, beat: f32,
    ) -> Vec<deadlib_render_core::RenderFrame> {
        self.refresh_layout(overlays);
        deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(screen[0], screen[1]));
        let states = compose_overlay_states(overlays, local, screen, [seconds, beat]);
        let mut order = song_lua_overlay_order_cache_from(overlays, &[]);
        let mut aft = SongLuaAftCaptureScratch::new(overlays, &self.topology);
        std::mem::swap(&mut aft.manual, &mut self.manual);
        let mut actors = Vec::new();
        let mut targets = Vec::new();
        push_song_lua_layer_actors(&mut actors, &mut targets, overlays, &mut order,
            &self.topology, local, &states, SongLuaOverlayState::default(), None, &mut Vec::new(),
            None, &SongLuaScreenProxySources::default(), None, None, &self.assets,
            screen[0], screen[1], seconds, beat, seconds, &mut Vec::new(),
            &mut Vec::new(), &mut Vec::new(), &mut aft, &mut self.mesh_scratch,
            SONG_LUA_FOREGROUND_DEPTH);
        std::mem::swap(&mut aft.manual, &mut self.manual);
        targets.into_iter().map(|target| {
            deadlib_present::compose::build_screen_with_texture_context(
                &target.children, [0.0; 4],
                &deadlib_present::space::Metrics::centered(target.logical_size[0], target.logical_size[1]),
                &font::FontMap::default(), seconds, self.assets.texture_context())
        }).collect()
    }

    fn render_recorded_index<S: NoteskinSlot + Clone>(
        &mut self, overlays: &[SongLuaOverlayActor<S>], states: &[SongLuaOverlayState],
        screen: [f32; 2], seconds: f32, beat: f32, index: usize, simple: bool,
    ) -> Vec<(usize, deadlib_render_core::RenderFrame, [[[f32; 4]; 4]; 2])> {
        self.refresh_layout(overlays);
        self.manual.begin_frame();
        let mut actors = Vec::new();
        let mut targets = Vec::new();
        for batch in 0..self.manual.frames[index].owners.len() {
            let owner = self.manual.frames[index].owners[batch];
            song_lua_draw_owner(
                &mut actors,
                &mut targets,
                overlays,
                states,
                &self.topology,
                &mut self.manual,
                index,
                owner,
                &SongLuaScreenProxySources::default(),
                &self.assets,
                screen,
                [seconds, beat],
                seconds,
                0,
            );
        }
        self.manual.frames[index]
            .ops
            .iter()
            .enumerate()
            .filter_map(|(op, draw)| {
                let SongLuaDrawOp::Draw {
                    source: SongLuaDrawSource::Overlay(overlay),
                    camera,
                    ..
                } = draw
                else {
                    return None;
                };
                if !simple && !matches!(
                    overlays[overlay].kind,
                    SongLuaOverlayKind::ActorMultiVertex { .. }
                        | SongLuaOverlayKind::Model { .. }
                        | SongLuaOverlayKind::NoteskinActor { .. }
                ) {
                    return None;
                }
                let slot = &self.manual.banks[self.manual.bank][op];
                let viewport = slot.viewport;
                let camera = SongLuaDrawCamera::from(camera).resolve_for(screen);
                let metrics = deadlib_present::space::Metrics::centered(viewport[0], viewport[1]);
                Some(deadlib_present::space::with_current_metrics(metrics, || {
                    let [_, view, space] = song_lua_model_camera(camera, 1.0, 1.0);
                    (
                        overlay,
                        deadlib_present::compose::build_screen_with_texture_context(
                            &slot.actors,
                            [0.0; 4],
                            &metrics,
                            &font::FontMap::default(),
                            seconds,
                            self.assets.texture_context(),
                        ),
                        [matrix_rows(space), matrix_rows(view)],
                    )
                }))
            })
            .collect()
    }

    /// Exercise the warmed gameplay builder and final draw-pass composition,
    /// including the inherited camera and noteskin model textures.
    #[must_use]
    pub fn render_overlay<S: NoteskinSlot + Clone>(
        &mut self,
        overlays: &[SongLuaOverlayActor<S>],
        states: &[SongLuaOverlayState],
        index: usize,
        screen: [f32; 2],
        seconds: f32,
        beat: f32,
    ) -> deadlib_render_core::RenderFrame {
        self.render_screen_overlay(overlays, states, index, screen, seconds, beat, None)
    }

    /// Include the same screen projection applied to gameplay fragments.
    #[must_use]
    pub fn render_screen_overlay<S: NoteskinSlot + Clone>(
        &mut self,
        overlays: &[SongLuaOverlayActor<S>],
        states: &[SongLuaOverlayState],
        index: usize,
        screen: [f32; 2],
        seconds: f32,
        beat: f32,
        screen_state: Option<SongLuaOverlayState>,
    ) -> deadlib_render_core::RenderFrame {
        self.refresh_layout(overlays);
        deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
            screen[0], screen[1],
        ));
        let mut actors = Vec::new();
        let camera_state =
            song_lua_overlay_camera_state(overlays, states, overlays[index].parent_index)
                .or(screen_state.filter(|state| state.fov.is_some()));
        if matches!(overlays[index].kind, SongLuaOverlayKind::AftSprite { .. }) {
            if let Some(target) = self.topology.aft_sprite_targets[index].get()
                && let Some(size) = song_lua_aft_size(&overlays[target], states[target])
                && let Some(built) = build_song_lua_aft_sprite_actor(
                    states[index],
                    self.topology.aft_texture_handles[target],
                    size,
                    0,
                    screen[0],
                    screen[1],
                    seconds,
                    beat,
                    seconds,
                    self.mesh_scratch.get_mut(index),
                )
            {
                actors.extend(built);
            }
        } else {
            append_song_lua_overlay_output(
                &mut actors, &overlays[index], states[index],
                SongLuaDrawCamera::with_screen(camera_state, screen_state, [seconds, beat]),
                &self.assets, 0, screen, [seconds, beat], seconds,
                self.topology.texture_handle(index), self.mesh_scratch.get_mut(index),
            );
        }
        let projection = screen_state.map_or(Matrix4::IDENTITY, |state| {
            if matches!(overlays[index].kind, SongLuaOverlayKind::AftSprite { .. }) {
                song_lua_screen_projection(state, screen, [seconds, beat])
            } else {
                Matrix4::IDENTITY
            }
        });
        deadlib_present::compose::build_passes(
            std::iter::once(ActorSegment::new(&actors).with_projection(&projection)),
            &[],
            [0.0; 4],
            &deadlib_present::space::Metrics::centered(screen[0], screen[1]),
            &font::FontMap::default(),
            seconds,
            &mut TextLayoutCache::default(),
            &mut deadlib_present::compose::ComposeScratch::default(),
            self.assets.texture_context(),
            None,
        )
    }

    #[must_use]
    pub fn actor_count<S: NoteskinSlot + Clone>(
        &self,
        overlays: &[SongLuaOverlayActor<S>],
        states: &[SongLuaOverlayState],
        screen: [f32; 2],
        seconds: f32,
        beat: f32,
    ) -> usize {
        overlays
            .iter()
            .enumerate()
            .map(|(index, overlay)| {
                let state = states.get(index).copied().unwrap_or_default();
                // AFT sprites are built from capture topology in gameplay,
                // rather than from an uploaded image texture.
                if matches!(overlay.kind, SongLuaOverlayKind::AftSprite { .. }) {
                    return self.topology.aft_sprite_targets[index]
                        .get()
                        .and_then(|target| {
                            let size = song_lua_aft_size(&overlays[target], states[target])?;
                            build_song_lua_aft_sprite_actor(
                                state,
                                self.topology.aft_texture_handles[target],
                                size,
                                0,
                                screen[0],
                                screen[1],
                                seconds,
                                beat,
                                seconds,
                                None,
                            )
                        })
                        .map_or(0, |actors| actors.len());
                }
                let camera = song_lua_overlay_camera_state(overlays, states, overlay.parent_index);
                build_song_lua_overlay_actor(
                    overlay,
                    state,
                    camera,
                    &self.assets,
                    i16::try_from(index).unwrap_or(i16::MAX),
                    screen[0],
                    screen[1],
                    seconds,
                    beat,
                    seconds,
                )
                .map_or(0, |actors| actors.len())
            })
            .sum()
    }
}

fn queue_texture(
    assets: &mut AssetManager,
    key: &str,
    movie_dimensions: Option<crate::SongLuaMovieDimensionsProbe>,
) {
    if assets.has_texture_key(key) {
        return;
    }
    // A live executable replay has not run the GPU preloader. Read the
    // independent source image/movie's logical size before reserving its handle;
    // a 1px placeholder would overwrite the registry and shrink live sprites.
    let source_key = key.strip_suffix("#itg-model").unwrap_or(key);
    // Song assets can have a misleading extension. Use the same content-aware
    // source dimensions as live Sprite loading before publishing the metadata.
    let path = Path::new(source_key);
    let source_dims = deadlib_assets::texture_source_size(path)
        .ok()
        .or_else(|| {
            let probe = movie_dimensions?;
            if crate::is_song_lua_video_path(path) {
                probe(path).ok()
            } else {
                None
            }
        });
    let dims = source_dims.map(|(w,h)| deadlib_assets::TexMeta { w,h })
        .or_else(|| deadlib_assets::texture_dims(key));
    let width = dims.map_or(1, |dims| dims.w.max(1));
    let height = dims.map_or(1, |dims| dims.h.max(1));
    assets.queue_texture_upload(key.to_owned(), deadlib_image::RgbaImage::new(width, height));
}

#[cfg(test)]
playback_fixture_tests! {
    #[path = "image_metadata_tests.rs"]
    mod image_metadata_tests;
    #[path = "movie_metadata_tests.rs"]
    mod movie_metadata_tests;
    #[path = "layer_parent_tests.rs"]
    mod layer_parent_tests;
}

/// Wrap an already compiled primary fixture without selecting additional layers.
pub fn prepared_primary<S: NoteskinSlot + Clone>(
    compiled: Option<CompiledSongLua<S>>,
) -> PreparedGameplaySongLua<S> {
    PreparedGameplaySongLua {
        primary: compiled.map(|compiled| super::prepare::GameplayCompiledSongLua {
            compiled,
            compile_ms: 0.0,
        }),
        ..Default::default()
    }
}
