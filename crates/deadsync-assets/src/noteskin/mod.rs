mod mask;
mod texture;

pub use self::texture::{
    SpriteSlot, SpriteSource, build_model_geometry, load_itg_model_slots, test_model_slot,
};
use self::texture::{
    apply_model_slot_plan, itg_apply_actor_frame_override, itg_apply_state_properties_from_commands,
    itg_note_animation_source, itg_slot_from_path, itg_slot_from_path_all_frames,
    itg_slot_from_path_animated, itg_slot_from_path_with_frame, mine_fill_slots,
};
#[cfg(test)]
use self::texture::{itg_apply_state_properties_from_script, itg_register_texture_dims_for_path};
use deadsync_noteskin::compiler::PlayerContext;
use deadsync_noteskin::pack::{self, InstalledPack, Selection};
use deadsync_noteskin::runtime::SkinParts;
pub use deadsync_noteskin::{
    AnimationRate, ExplosionAnimation, ExplosionSegment, ExplosionState, ExplosionVisualState,
    GlowEffect, ModelAutoRotKey, ModelDrawState, ModelEffectClock, ModelEffectMode,
    ModelEffectState, ModelMesh, ModelTweenSegment, ModelVertex, NOTE_ANIM_PART_COUNT,
    NUM_QUANTIZATIONS, NoteAnimPart, NoteColorType, NoteDisplayMetrics, NotePartAnimation,
    NotePartTextureTranslate, Quantization, ReceptorGlowBehavior, ReceptorIdleGlow, ReceptorPulse,
    ReceptorReverseBehavior, ReceptorReverseState, ReceptorStepBehavior, ReceptorStepBehaviors,
    SpriteDefinition, Style, TweenType,
};
use deadsync_noteskin::{
    compiled as noteskin_compiled, compiler as noteskin_compiler, itg as noteskin_itg,
    script as noteskin_script,
};
use deadlib_log::warn;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

// Session catalog snapshots, capped at 16 installed skins. Startup discovers
// metadata; a Downloads worker may replace it after validating an installation.
// RwLock publishes immutable Arc snapshots to menu/load workers. No gameplay
// scanning or eviction; old metadata is freed when its last menu/load owner drops.
// Stable lookup takes one read lock and clones one Arc. Refresh logs skin count.
static PACKS: OnceLock<RwLock<Arc<[InstalledPack]>>> = OnceLock::new();

pub fn pack_catalog() -> Arc<[InstalledPack]> {
    let Some(paths) = crate::PATHS.get() else {
        return Arc::from([]);
    };
    Arc::clone(
        &PACKS
            .get_or_init(|| RwLock::new(pack::discover(&paths.noteskin_pack_roots).into()))
            .read()
            .expect("noteskin catalog lock poisoned"),
    )
}

/// Reload installed pack metadata from a Downloads worker. Player Options loads
/// native noteskin components on demand; installed atlas pixels stay on disk.
///
/// # Errors
/// Returns an error if asset paths are unavailable or the installation is invalid.
pub fn refresh_packs(installed: &Path) -> Result<(), String> {
    let paths = crate::PATHS
        .get()
        .ok_or("asset paths are not initialized")?;
    let packs = pack::discover(&paths.noteskin_pack_roots);
    let installed = installed.canonicalize().map_err(|e| e.to_string())?;
    if !packs.iter().any(|pack| pack.root == installed) {
        return Err("Installed pack could not be activated: check duplicate skin IDs and the 16-skin catalog limit".into());
    }
    deadlib_log::info!("Loaded {} installed noteskin packs", packs.len());
    *PACKS
        .get_or_init(|| RwLock::new(Arc::from([])))
        .write()
        .expect("noteskin catalog lock poisoned") = packs.into();
    Ok(())
}

pub fn is_pack_skin(skin: &str) -> bool {
    pack_catalog().iter().any(|pack| pack.skin(skin).is_some())
}

pub type TapExplosion = deadsync_noteskin::TapExplosion<SpriteSlot>;
pub type HoldVisuals = deadsync_noteskin::HoldVisuals<SpriteSlot>;
pub type Noteskin = deadsync_noteskin::NoteskinRuntime<SpriteSlot>;

static ITG_SKIN_CACHE: OnceLock<noteskin_itg::ItgSkinRuntimeCache<Noteskin>> = OnceLock::new();

pub fn clear_itg_runtime_caches() {
    if let Some(cache) = ITG_SKIN_CACHE.get() {
        cache.clear();
    }
    noteskin_itg::clear_data_cache();
    noteskin_compiler::clear_source_cache();
    noteskin_itg::clear_lookup_caches();
    texture::clear_source_caches();
    *NOTESKIN_ROOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

// The noteskin search roots. Finding the workspace ones asks the file system
// about every ancestor of three directories, and song Lua can ask whether a
// skin exists on a gameplay frame, so the list is kept like the other source
// lookups: until `clear_itg_runtime_caches`. A hit is one lock and one Arc
// clone.
static NOTESKIN_ROOTS: Mutex<Option<Arc<[PathBuf]>>> = Mutex::new(None);

fn noteskin_roots() -> Arc<[PathBuf]> {
    let mut kept = NOTESKIN_ROOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    kept.get_or_insert_with(|| find_noteskin_roots().into())
        .clone()
}

fn find_noteskin_roots() -> Vec<PathBuf> {
    let mut roots = crate::paths().noteskin_roots.clone();
    if let Ok(cwd) = std::env::current_dir() {
        add_workspace_noteskin_roots(&mut roots, &cwd);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        add_workspace_noteskin_roots(&mut roots, exe_dir);
    }
    add_workspace_noteskin_roots(&mut roots, Path::new(env!("CARGO_MANIFEST_DIR")));
    roots
}

fn add_workspace_noteskin_roots(roots: &mut Vec<PathBuf>, base: &Path) {
    for ancestor in base.ancestors() {
        for root in [
            ancestor.join("assets").join("noteskins"),
            ancestor.join("deadsync").join("assets").join("noteskins"),
        ] {
            if root.is_dir() && !roots.iter().any(|existing| existing == &root) {
                roots.push(root);
            }
        }
    }
}

#[must_use]
pub fn song_lua_noteskin_resolve_path(skin: &str, button: &str, element: &str) -> Option<PathBuf> {
    let roots = noteskin_roots();
    noteskin_itg::song_lua_noteskin_resolve_path_from_roots(&roots, "dance", skin, button, element)
}

#[must_use]
pub fn song_lua_noteskin_metric(skin: &str, element: &str, value: &str) -> Option<String> {
    let roots = noteskin_roots();
    noteskin_itg::song_lua_noteskin_metric_from_roots(&roots, "dance", skin, element, value)
}

#[must_use]
pub fn song_lua_noteskin_metric_f(skin: &str, element: &str, value: &str) -> Option<f32> {
    let roots = noteskin_roots();
    noteskin_itg::song_lua_noteskin_metric_f_from_roots(&roots, "dance", skin, element, value)
}

#[must_use]
pub fn song_lua_noteskin_metric_b(skin: &str, element: &str, value: &str) -> Option<bool> {
    let roots = noteskin_roots();
    noteskin_itg::song_lua_noteskin_metric_b_from_roots(&roots, "dance", skin, element, value)
}

#[must_use]
pub fn song_lua_noteskin_exists(skin: &str) -> bool {
    let roots = noteskin_roots();
    noteskin_itg::song_lua_noteskin_exists_from_roots(&roots, "dance", skin)
}

#[must_use]
pub fn song_lua_noteskin_names() -> Vec<String> {
    let roots = noteskin_roots();
    noteskin_itg::song_lua_noteskin_names_from_roots(&roots, "dance")
}

pub fn load_itg_skin_cached(style: &Style, skin: &str) -> Result<Arc<Noteskin>, String> {
    if let Some(pack) = pack_catalog().iter().find(|pack| pack.skin(skin).is_some()) {
        let selection = Selection::parse(skin).map_err(|e| e.to_string())?;
        let key = pack.runtime_key(&selection);
        return ITG_SKIN_CACHE
            .get_or_init(noteskin_itg::ItgSkinRuntimeCache::default)
            .get_or_load(style, &key, || load_pack_skin(pack, &selection, style));
    }
    ITG_SKIN_CACHE
        .get_or_init(noteskin_itg::ItgSkinRuntimeCache::default)
        .get_or_load(style, skin, || load_itg_skin(style, skin))
}

/// Load native preview components, reusing a full gameplay runtime when resident.
/// A partial result is never inserted in the gameplay runtime cache. Its omitted
/// fields are empty; use it only for the requested components' presentation.
pub fn load_itg_preview(
    style: &Style,
    skin: &str,
    parts: SkinParts,
) -> Result<Arc<Noteskin>, String> {
    let catalog = pack_catalog();
    let key = if let Some(pack) = catalog.iter().find(|pack| pack.skin(skin).is_some()) {
        pack.runtime_key(&Selection::parse(skin).map_err(|e| e.to_string())?)
    } else {
        skin.to_owned()
    };
    if let Some(cached) = ITG_SKIN_CACHE
        .get()
        .and_then(|cache| cache.get(style, &key))
    {
        return Ok(cached);
    }
    load_itg_skin_parts(style, skin, Some(parts)).map(Arc::new)
}

pub type CompileAllItgSummary = noteskin_compiler::CompileAllItgSummary;

pub fn compile_all_itg_caches_with_progress<F>(mut on_progress: F) -> CompileAllItgSummary
where
    F: FnMut(usize, usize, &str, &str),
{
    clear_itg_runtime_caches();
    let roots = noteskin_roots();
    let cache_dir = &crate::paths().noteskin_cache;
    noteskin_compiler::compile_all_itg_caches_with_progress(
        cache_dir,
        &roots,
        "dance",
        &mut on_progress,
    )
}

pub fn load_itg_default(style: &Style) -> Result<Noteskin, String> {
    let roots = noteskin_roots();
    let game = style.game_name();
    let loaded = noteskin_itg::load_itg_default_from_roots(&roots, game, |root, game, skin| {
        load_itg(root, game, skin, style)
    })?;
    if loaded.used_default_fallback {
        warn!(
            "ITG default noteskin load failed; using {game}/{} fallback",
            loaded.skin,
        );
    }
    Ok(loaded.value)
}

pub fn load_itg_skin(style: &Style, skin: &str) -> Result<Noteskin, String> {
    load_itg_skin_parts(style, skin, None)
}

/// Load a chart's override on the transition worker. Song-local runtimes and
/// compiled actors belong to that play only, so equal names in different songs
/// never alias the session cache. Existing texture prewarming handles uploads.
pub fn load_song_skin(
    style: &Style,
    song_dir: &Path,
    skin: &str,
    player_options: &str,
) -> Result<Arc<Noteskin>, String> {
    load_song_skin_for_player(style, song_dir, skin, player_options.into())
}

pub(crate) fn load_song_skin_for_player(
    style: &Style,
    song_dir: &Path,
    skin: &str,
    player: PlayerContext<'_>,
) -> Result<Arc<Noteskin>, String> {
    let game = style.game_name();
    let roots = noteskin_roots();
    if is_pack_skin(skin) {
        return load_itg_skin_for_player(style, skin, player);
    }
    let data = match noteskin_itg::load_noteskin_data_cached_from_roots(&roots, game, skin) {
        Some(data) => data,
        None => Arc::new(noteskin_itg::load_song_skin_data(
            song_dir, &roots, game, skin,
        )?),
    };
    // A loader can select different assets from the player's options. Keep
    // that compiled selection per play even when the source skin is installed.
    load_player_skin(style, &data, player)
}

fn load_player_skin(
    style: &Style,
    data: &noteskin_itg::NoteskinData,
    player: PlayerContext<'_>,
) -> Result<Arc<Noteskin>, String> {
    let bundle = noteskin_compiler::compile_data_for_player(style.game_name(), data, "", player)?;
    load_itg_sprite_noteskin_parts_compiled(data, style, &bundle.loader, &bundle.actors, None)
        .map(Arc::new)
}

/// Keep player-dependent results local to this play. Ordinary skins still
/// share the full runtime with previews, other parts and other players.
pub(crate) fn load_itg_skin_for_player(
    style: &Style,
    skin: &str,
    player: PlayerContext<'_>,
) -> Result<Arc<Noteskin>, String> {
    let cache = ITG_SKIN_CACHE.get_or_init(noteskin_itg::ItgSkinRuntimeCache::default);
    if let Some(pack) = pack_catalog().iter().find(|pack| pack.skin(skin).is_some()) {
        let selection = Selection::parse(skin).map_err(|e| e.to_string())?;
        let (mut data, key) = resolve_pack_skin(pack, &selection, style)?;
        if noteskin_compiler::uses_player(style.game_name(), &data)? {
            data.name = key;
            return load_player_skin(style, &data, player);
        }
        return cache.get_or_load(style, &key, || load_resolved_pack(data, &key, style, None));
    }
    load_from_roots(style, skin, |root, game, name| {
        let data = noteskin_itg::load_noteskin_data_cached(root, game, name)?;
        if noteskin_compiler::uses_player(game, &data)? {
            return load_player_skin(style, &data, player);
        }
        cache.get_or_load(style, skin, || load_itg(root, game, name, style))
    })
}

fn load_itg_skin_parts(
    style: &Style,
    skin: &str,
    parts: Option<SkinParts>,
) -> Result<Noteskin, String> {
    if let Some(pack) = pack_catalog().iter().find(|pack| pack.skin(skin).is_some()) {
        let selection = Selection::parse(skin).map_err(|e| e.to_string())?;
        return load_pack_skin_parts(pack, &selection, style, parts);
    }
    load_from_roots(style, skin, |root, game, skin| {
        load_itg_parts(root, game, skin, style, parts)
    })
}

fn load_from_roots<T>(
    style: &Style,
    skin: &str,
    mut load: impl FnMut(&Path, &str, &str) -> Result<T, String>,
) -> Result<T, String> {
    let roots = noteskin_roots();
    let game = style.game_name();
    let loaded = noteskin_itg::load_itg_skin_from_roots(&roots, game, skin, &mut load).or_else(
        |requested_error| {
            if game == "pump" {
                noteskin_itg::load_itg_default_from_roots(&roots, game, load)
                    .map_err(|_| requested_error)
            } else {
                Err(requested_error)
            }
        },
    )?;
    if loaded.used_default_fallback {
        warn!(
            "ITG noteskin '{skin}' unavailable; using {game}/{} fallback",
            loaded.skin,
        );
    }
    Ok(loaded.value)
}

fn load_pack_skin(
    pack: &InstalledPack,
    selection: &Selection,
    style: &Style,
) -> Result<Noteskin, String> {
    load_pack_skin_parts(pack, selection, style, None)
}

fn load_pack_skin_parts(
    pack: &InstalledPack,
    selection: &Selection,
    style: &Style,
    parts: Option<SkinParts>,
) -> Result<Noteskin, String> {
    let (data, runtime_name) = resolve_pack_skin(pack, selection, style)?;
    load_resolved_pack(data, &runtime_name, style, parts)
}

fn resolve_pack_skin(
    pack: &InstalledPack,
    selection: &Selection,
    style: &Style,
) -> Result<(noteskin_itg::NoteskinData, String), String> {
    if style.game_name() != "dance" {
        return Err("this noteskin pack only supports dance".into());
    }
    let mut data = pack
        .resolve(selection, &noteskin_roots())
        .map_err(|e| e.to_string())?;
    let runtime_name = std::mem::replace(&mut data.name, pack.compiler_key(selection));
    Ok((data, runtime_name))
}

fn load_resolved_pack(
    mut data: noteskin_itg::NoteskinData,
    runtime_name: &str,
    style: &Style,
    parts: Option<SkinParts>,
) -> Result<Noteskin, String> {
    let bundle =
        noteskin_compiler::load_or_compile(&crate::paths().noteskin_cache, "dance", &data)?;
    runtime_name.clone_into(&mut data.name);
    load_itg_sprite_noteskin_parts_compiled(&data, style, &bundle.loader, &bundle.actors, parts)
}

pub fn load_itg(root: &Path, game: &str, skin: &str, style: &Style) -> Result<Noteskin, String> {
    load_itg_parts(root, game, skin, style, None)
}

fn load_itg_parts(
    root: &Path,
    game: &str,
    skin: &str,
    style: &Style,
    parts: Option<SkinParts>,
) -> Result<Noteskin, String> {
    let data = noteskin_itg::load_noteskin_data_cached(root, game, skin)?;
    let cache_dir = &crate::paths().noteskin_cache;
    let bundle = noteskin_compiler::load_or_compile(cache_dir, game, &data)?;
    load_itg_sprite_noteskin_parts_compiled(&data, style, &bundle.loader, &bundle.actors, parts)
        .map_err(|err| {
            format!(
                "failed to load compiled noteskin '{}/{}': {}",
                game, data.name, err
            )
        })
}

fn load_itg_sprite_noteskin_parts_compiled(
    data: &noteskin_itg::NoteskinData,
    style: &Style,
    compiled: &noteskin_compiled::CompiledLoader,
    compiled_actors: &noteskin_compiled::CompiledActors,
    parts: Option<SkinParts>,
) -> Result<Noteskin, String> {
    let mut noteskin = if let Some(parts) = parts {
        deadsync_noteskin::runtime::itg_noteskin_preview_with_ops_compiled(
            data,
            *style,
            compiled,
            compiled_actors,
            NUM_QUANTIZATIONS,
            itg_compiled_sprite_ops(),
            parts,
        )
    } else {
        deadsync_noteskin::itg_noteskin_runtime_with_ops_compiled(
            data,
            *style,
            compiled,
            compiled_actors,
            NUM_QUANTIZATIONS,
            itg_compiled_sprite_ops(),
        )
    }?;
    apply_note_animation(&mut noteskin, NUM_QUANTIZATIONS);
    Ok(noteskin)
}

fn apply_note_animation(noteskin: &mut Noteskin, quantizations: usize) {
    if quantizations == 0 {
        return;
    }
    let tap_animation = noteskin.note_display_metrics.part_animation(NoteAnimPart::Tap);
    let tap_translate =
        noteskin.note_display_metrics.part_texture_translate(NoteAnimPart::Tap);
    animate_layer_groups(
        &mut noteskin.note_layers,
        quantizations,
        tap_animation,
        tap_translate,
    );
    for (note, layers) in noteskin.notes.iter_mut().zip(&noteskin.note_layers) {
        if let Some(first) = layers.first() {
            *note = first.clone();
        }
    }

    let lift_animation = noteskin.note_display_metrics.part_animation(NoteAnimPart::Lift);
    let lift_translate =
        noteskin.note_display_metrics.part_texture_translate(NoteAnimPart::Lift);
    animate_layer_groups(
        &mut noteskin.lift_note_layers,
        quantizations,
        lift_animation,
        lift_translate,
    );
}

fn animate_layer_groups(
    groups: &mut [Arc<[SpriteSlot]>],
    quantizations: usize,
    animation: NotePartAnimation,
    translate: NotePartTextureTranslate,
) {
    for group in groups.chunks_exact_mut(quantizations) {
        // Atlas skins share one layer set across quants; Var("Color") skins
        // have distinct sets. Animate each set without replacing its neighbors.
        for shared in group.chunk_by_mut(Arc::ptr_eq) {
            let (layers, rest) = shared.split_first_mut().expect("nonempty layer group");
            let mut changed = false;
            for index in 0..layers.len() {
                if let Some(source) = itg_note_animation_source(
                    &layers[index],
                    animation,
                    translate,
                    animation.beat_based,
                ) {
                    // Keep no-op groups intact and copy shared slots only when
                    // their source changes. Unique color variants stay in place.
                    Arc::make_mut(layers)[index].source = source;
                    changed = true;
                }
            }
            if changed {
                for entry in rest {
                    *entry = Arc::clone(layers);
                }
            }
        }
    }
}

fn itg_apply_loader_command(sprites: &mut [ItgLuaResolvedSprite], command: Option<&str>) {
    deadsync_noteskin::itg_apply_loader_command(sprites, command, |slot, command| {
        noteskin_script::itg_apply_parent_command(&mut slot.def, &mut slot.model_draw, command);
    });
}

type ItgLuaResolvedSprite = deadsync_noteskin::ItgResolvedSprite<SpriteSlot>;

fn itg_slot_with_active_cmd(
    slot: &SpriteSlot,
    commands: &HashMap<String, String>,
    active_key: &str,
) -> SpriteSlot {
    let mut out = deadsync_noteskin::itg_slot_with_active_model_draw(
        slot,
        commands,
        active_key,
        itg_apply_model_draw,
    );
    if matches!(active_key, "holdingoncommand" | "rolloncommand") {
        out.actor_frame_programs =
            noteskin_script::itg_active_parent_model_programs(commands, active_key);
    }
    out
}

fn itg_compiled_sprite_ops() -> deadsync_noteskin::ItgCompiledSpriteOps<SpriteSlot> {
    deadsync_noteskin::ItgCompiledSpriteOps {
        prepare_commands: itg_prepare_commands,
        load_texture: itg_slot_from_path,
        load_frame: itg_slot_from_path_with_frame,
        load_animated: itg_slot_from_path_animated,
        load_all_frames: itg_slot_from_path_all_frames,
        apply_model: apply_model_slot_plan,
        apply_model_draw: itg_apply_model_draw,
        apply_receptor_init: itg_apply_receptor_init,
        apply_xy_rotation: itg_apply_xy_rotation,
        apply_rotation: itg_apply_rotation,
        apply_frame: itg_apply_actor_frame_override,
        apply_state: itg_apply_state_properties_from_commands,
        apply_masks: mask::apply_sprite_masks,
        apply_loader_command: itg_apply_loader_command,
        apply_active_cmd: itg_slot_with_active_cmd,
        mine_fill_slots: |mines| mine_fill_slots(mines, &texture::MINE_SAMPLES),
        base_zoom: itg_slot_base_zoom,
        model_info: itg_slot_model_info,
        texture_key: itg_slot_texture_key,
    }
}

fn itg_prepare_commands(commands: &mut HashMap<String, String>) {
    noteskin_script::resolve_screen_args(
        commands,
        deadlib_present::space::screen_width(),
        deadlib_present::space::screen_height(),
    );
    if !commands
        .values()
        .any(|s| s.contains("math.random") || s.contains("PREFSMAN"))
    {
        return;
    }
    use std::hash::{BuildHasher, Hasher};
    let seed = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    let offset = deadsync_config::runtime::get().global_offset_seconds;
    noteskin_script::resolve_effect_args(commands, offset, seed);
}

fn itg_apply_model_draw(
    slot: &mut SpriteSlot,
    draw: ModelDrawState,
    timeline: Arc<[ModelTweenSegment]>,
    effect: ModelEffectState,
) {
    slot.model_draw = draw;
    slot.model_timeline = timeline;
    slot.model_effect = effect;
}

fn itg_apply_receptor_init(slot: &mut SpriteSlot, command: &str) {
    // Init belongs to the child actor: alpha/zoom setters replace its state.
    // Keep loader transforms separate, and retain timed commands for sampling.
    let commands = HashMap::from([("initcommand".to_owned(), command.to_owned())]);
    let (mut draw, mut timeline, mut effect) = noteskin_script::model_draw_program(&commands);
    // The target's color pulse already runs through ReceptorPulse in the
    // notefield. Independent idle overlays keep their own full effect program.
    if matches!(
        effect.mode,
        ModelEffectMode::DiffuseRamp | ModelEffectMode::DiffuseShift
    ) {
        effect.mode = ModelEffectMode::None;
    }
    let parent = slot.model_draw;
    if draw.zoom[0] < 0.0 {
        slot.def.mirror_h = !slot.def.mirror_h;
    }
    if draw.zoom[1] < 0.0 {
        slot.def.mirror_v = !slot.def.mirror_v;
    }
    let apply_parent = |draw: &mut ModelDrawState| {
        for axis in 0..3 {
            draw.pos[axis] += parent.pos[axis];
            draw.rot[axis] += parent.rot[axis];
            draw.zoom[axis] = draw.zoom[axis].abs() * parent.zoom[axis];
        }
        for channel in 0..4 {
            draw.tint[channel] *= parent.tint[channel];
        }
        draw.visible &= parent.visible;
    };
    apply_parent(&mut draw);
    for segment in Arc::make_mut(&mut timeline) {
        apply_parent(&mut segment.from);
        apply_parent(&mut segment.to);
    }
    itg_apply_model_draw(slot, draw, timeline, effect);
}

fn itg_apply_xy_rotation(slot: &mut SpriteSlot, rotation_x: Option<i32>, rotation_y: Option<i32>) {
    let flip_v = rotation_x.is_some_and(|degrees| degrees.rem_euclid(360) == 180);
    let flip_h = rotation_y.is_some_and(|degrees| degrees.rem_euclid(360) == 180);
    if flip_v {
        slot.def.mirror_v = !slot.def.mirror_v;
    }
    if flip_h {
        slot.def.mirror_h = !slot.def.mirror_h;
    }
    if flip_h != flip_v {
        // Actor::BeginDraw applies native X/Y rotations after Z. Our texture
        // mirrors happen before Z, so a single reflection reverses that turn.
        slot.set_rotation_deg((-slot.def.rotation_deg.rem_euclid(360)).rem_euclid(360));
    }
}

fn itg_apply_rotation(slot: &mut SpriteSlot, rotation_z: i32) {
    slot.set_rotation_deg(rotation_z);
}

const fn itg_slot_base_zoom(slot: &SpriteSlot) -> f32 {
    slot.model_draw.zoom[0]
}

const fn itg_slot_model_info(slot: &SpriteSlot) -> (bool, [f32; 2]) {
    (slot.uv_uses_phase(), slot.uv_velocity)
}

fn itg_slot_texture_key(slot: &SpriteSlot) -> String {
    slot.texture_key().to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        AnimationRate, ModelEffectClock, ModelEffectMode, NUM_QUANTIZATIONS, NoteAnimPart,
        NoteColorType, Quantization, ReceptorIdleGlow, SpriteSlot, SpriteSource, Style,
        clear_itg_runtime_caches, itg_apply_state_properties_from_script,
        itg_register_texture_dims_for_path, load_itg, load_itg_model_slots, load_itg_skin,
        noteskin_itg,
    };
    use std::collections::HashSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::init_asset_paths;

    fn temp_noteskin_root(name: &str) -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deadsync-noteskin-mod-{name}-{}-{suffix}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn rainbow_receptors_keep_native_colors_after_compiling_and_caching() {
        use deadsync_noteskin::runtime::{SkinPart, SkinParts};
        use deadsync_noteskin::{compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("rainbow-effect");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../deadsync-noteskin/tests/fixtures/rainbow-effect");
        for name in ["NoteSkin.lua", "Down Receptor.lua", "White.png"] {
            fs::copy(fixture.join(name), root.join(name)).unwrap();
        }
        let native: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("native-output.json")).unwrap()).unwrap();
        let data = noteskin_itg::NoteskinData {
            name: "rainbow-effect-fixture".into(),
            overrides: Vec::new(),
            search_dirs: vec![root.clone()],
            metrics: noteskin_itg::IniData::default(),
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let path = root.join("compiled.bin");
        compiled::save_compiled_bundle(&path, &bundle).unwrap();
        let cached = compiled::load_compiled_bundle(&path).unwrap();
        for bundle in [&bundle, &cached] {
            for parts in [None, Some(SkinParts::default().with(SkinPart::Receptors))] {
                let skin = super::load_itg_sprite_noteskin_parts_compiled(
                    &data,
                    &Style {
                        num_cols: 4,
                        num_players: 1,
                    },
                    &bundle.loader,
                    &bundle.actors,
                    parts,
                )
                .unwrap();
                assert_eq!(skin.receptor_off.len(), 4);
                for target in &skin.receptor_off {
                    assert_eq!(target.model_effect.mode, ModelEffectMode::Rainbow);
                    assert_eq!(target.model_effect.clock, ModelEffectClock::Beat);
                    assert_eq!(target.model_effect.period, 4.0);
                    for sample in native["samples"].as_array().unwrap() {
                        let time = sample["time"].as_f64().unwrap() as f32;
                        let beat = sample["beat"].as_f64().unwrap() as f32;
                        let draw = target.model_draw_at(time, beat);
                        let expected = &sample["colors"]["BeatReceptor"];
                        for (channel, actual) in draw.tint.into_iter().enumerate() {
                            let expected = expected[channel].as_f64().unwrap() as f32;
                            assert!((actual - expected).abs() <= 1e-6);
                        }
                        assert_eq!(skin.receptor_pulse.color_for_beat(beat), [1.0; 4]);
                    }
                }
                assert_eq!(skin.receptor_glow.len(), 4);
                for press in &skin.receptor_glow {
                    let press = press.as_ref().expect("separate press overlay");
                    assert_eq!(press.model_effect.mode, ModelEffectMode::None);
                    assert_eq!(press.model_draw.tint, [1.0; 4]);
                }
                assert_eq!(skin.receptor_glow_behavior.press_alpha_start, 0.2);
                assert_eq!(skin.receptor_glow_behavior.alpha_end, 0.0);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn note_color_uvs_match_native_texture_allocation() {
        use deadsync_noteskin::runtime::{SkinPart, SkinParts};
        use deadsync_noteskin::{NoteskinSlot, compiled, compiler};
        init_asset_paths();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../deadsync-noteskin/tests/fixtures/note-color-texture");
        let native: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("native-output.json")).unwrap()).unwrap();
        let input: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("native-input.json")).unwrap()).unwrap();
        for (spec, case) in input["texture_files"]
            .as_array()
            .unwrap()
            .iter()
            .zip(native["cases"].as_array().unwrap())
        {
            let slot =
                super::itg_slot_from_path(&fixture.join(spec["file"].as_str().unwrap())).unwrap();
            let scale = slot.uv_translation_scale();
            for axis in 0..2 {
                let allocation = case["dimensions"]["texture"][axis].as_f64().unwrap() as f32;
                let image = case["dimensions"]["image"][axis].as_f64().unwrap() as f32;
                assert!(
                    (scale[axis] - allocation / image).abs() < 1e-6,
                    "{} axis {axis}: {scale:?}",
                    case["name"]
                );
            }
        }

        let root = temp_noteskin_root("note-color-texture");
        for name in [
            "NoteSkin.lua",
            "metrics.ini",
            "Down Tap Note.lua",
            "_Down Tap Note 2x9.png",
        ] {
            fs::copy(fixture.join(name), root.join(name)).unwrap();
        }
        let data = noteskin_itg::NoteskinData {
            name: "note-color-texture-fixture".into(),
            overrides: Vec::new(),
            metrics: noteskin_itg::IniData::parse_file(&root.join("metrics.ini")).unwrap(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let cached = compiled::load_compiled_bundle(&cache).unwrap();
        let image = image::open(fixture.join("_Down Tap Note 2x9.png"))
            .unwrap()
            .to_rgba8();
        let beats = [
            0.0,
            0.5,
            1.0 / 3.0,
            0.25,
            1.0 / 6.0,
            0.125,
            1.0 / 12.0,
            0.0625,
            1.0 / 48.0,
        ];
        for (bundle, parts) in [&bundle, &cached].into_iter().flat_map(|bundle| {
            [Some(SkinParts::default().with(SkinPart::Arrows)), None].map(|parts| (bundle, parts))
        }) {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &Style {
                    num_cols: 4,
                    num_players: 1,
                },
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            for col in 0..4 {
                for (quant, beat) in beats.into_iter().enumerate() {
                    let layers = &skin.note_layers[col * NUM_QUANTIZATIONS + quant];
                    assert_eq!(layers.len(), 1);
                    let slot = &layers[0];
                    assert_eq!(slot.logical_size(), [16.0; 2]);
                    let translation = skin.part_uv_translation(NoteAnimPart::Tap, beat, false);
                    assert_eq!(translation, [0.0, quant as f32 * 0.0625]);
                    for time in [0.0, 0.25, 0.75, 3.5] {
                        let phase = skin.part_uv_phase(NoteAnimPart::Tap, time, time, beat);
                        let frame = slot.frame_index_from_phase(phase);
                        let uv = slot.uv_for_note_at(frame, time, translation);
                        let native_rect = &native["cases"][0]["frame_rects"][quant * 2 + frame];
                        for edge in [1, 3] {
                            let inset = if edge == 1 { 0.5 } else { -0.5 };
                            let expected =
                                (native_rect[edge].as_f64().unwrap() as f32 * 256.0 + inset) / 144.0;
                            assert!(
                                (uv[edge] - expected).abs() < 1e-6,
                                "col {col} quant {quant} time {time}: {uv:?}"
                            );
                        }
                        let color = image.get_pixel(8, quant as u32 * 16 + 8);
                        for y in [uv[1], (uv[1] + uv[3]) * 0.5, uv[3]] {
                            let x = ((uv[0] + uv[2]) * 0.5 * image.width() as f32) as u32;
                            assert_eq!(
                                image.get_pixel(x, (y * image.height() as f32) as u32),
                                color,
                                "col {col} quant {quant} time {time} UV {uv:?} pixel ({x}, {}): the entire note must sample its color row",
                                (y * image.height() as f32) as u32
                            );
                        }
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn shock_mines_preserve_horizontal_sparks_and_continuous_hit_animation() {
        use deadsync_noteskin::runtime::{SkinPart, SkinParts};
        use deadsync_noteskin::{NoteskinSlot, compiled, compiler};
        init_asset_paths();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../deadsync-noteskin/tests/fixtures/shock-mine");
        let cases: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("cases.json")).unwrap()).unwrap();
        let native: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("native-rotation-output.json")).unwrap())
                .unwrap();
        let root = temp_noteskin_root("shock-mine");
        for file in fs::read_dir(&fixture).unwrap().flatten() {
            let path = file.path();
            if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("lua" | "ini" | "png")
            ) {
                fs::copy(&path, root.join(file.file_name())).unwrap();
            }
        }
        let data = noteskin_itg::NoteskinData {
            name: "shock-mine-fixture".into(),
            overrides: Vec::new(),
            search_dirs: vec![root.clone()],
            metrics: noteskin_itg::IniData::parse_file(&root.join("metrics.ini")).unwrap(),
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let path = root.join("compiled.bin");
        compiled::save_compiled_bundle(&path, &bundle).unwrap();
        let cached = compiled::load_compiled_bundle(&path).unwrap();
        for (bundle, parts) in [&bundle, &cached].into_iter().flat_map(|bundle| {
            [None, Some(SkinParts::default().with(SkinPart::Mines))].map(|parts| (bundle, parts))
        }) {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &Style {
                    num_cols: 4,
                    num_players: 1,
                },
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            for (col, case) in cases.as_array().unwrap().iter().enumerate() {
                let layers = &skin.mine_layers[col];
                assert_eq!(layers.len(), 2);
                let spark = &layers[1];
                assert!(spark.actor_frame_child && !spark.animation_is_beat_based());
                assert_eq!(spark.frame_count(), 16);
                let draw = spark.model_draw_at(0.0, 0.0);
                assert_eq!(
                    spark.def.rotation_deg,
                    case["base_rotation"].as_i64().unwrap() as i32
                );
                assert_eq!(draw.rot[2], case["spark_rotation"].as_f64().unwrap() as f32);
                let (sin, cos) = (spark.def.rotation_deg as f32 + draw.rot[2])
                    .to_radians()
                    .sin_cos();
                for (corner, vertex) in [[-6.0, -2.0], [-6.0, 2.0], [6.0, 2.0], [6.0, -2.0]]
                    .into_iter()
                    .zip(native["cases"][col]["vertices"].as_array().unwrap())
                {
                    let point = [
                        (corner[0] * cos - corner[1] * sin) * draw.zoom[0],
                        (corner[0] * sin + corner[1] * cos) * draw.zoom[1],
                    ];
                    for axis in 0..2 {
                        assert!(
                            (point[axis] - vertex[axis].as_f64().unwrap() as f32).abs() < 1e-4,
                            "{}: {point:?} != {vertex}",
                            case["button"]
                        );
                    }
                }
                for (time, step) in [(0.001, 0), (0.101, 2), (0.251, 5)] {
                    assert_eq!(
                        spark.frame_index(time, 999.0),
                        (case["start_state"].as_u64().unwrap() as usize + step) % 16
                    );
                }
            }
            if parts.is_some() {
                assert!(skin.mine_hit_explosion.is_none());
                continue;
            }
            let explosion = skin.mine_hit_explosion.as_ref().unwrap();
            assert_eq!(explosion.layers.len(), 1);
            let layer = &explosion.layers[0];
            assert_eq!(layer.slot.frame_count(), 16);
            assert!(
                layer.animation.animation_uses_screen_clock,
                "HitMine fades must not restart Sprite frames"
            );
            assert!((explosion.duration() - 0.6).abs() < 1e-6);
            for frame in 0..16 {
                assert_eq!(
                    layer.slot.frame_index((frame as f32 + 0.5) * 0.05, 999.0),
                    frame
                );
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn base_xy_half_turns_match_native_vertices_and_keep_hold_animation() {
        use deadsync_noteskin::runtime::{SkinPart, SkinParts};
        use deadsync_noteskin::{NoteskinSlot, compiled, compiler};
        init_asset_paths();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../deadsync-noteskin/tests/fixtures/base-xy-rotation");
        let native: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("native-output.json")).unwrap()).unwrap();
        let compare = |slot: &SpriteSlot, case: &serde_json::Value| {
            let (sin, cos) = (slot.def.rotation_deg as f32).to_radians().sin_cos();
            for (corner, vertex) in [[-8.0, -8.0], [-8.0, 8.0], [8.0, 8.0], [8.0, -8.0]]
                .into_iter()
                .zip(case["vertices"].as_array().unwrap())
            {
                let x = if slot.def.mirror_h {
                    -corner[0]
                } else {
                    corner[0]
                };
                let y = if slot.def.mirror_v {
                    -corner[1]
                } else {
                    corner[1]
                };
                let actual = [x * cos - y * sin, x * sin + y * cos];
                for axis in 0..2 {
                    assert!(
                        (actual[axis] - vertex[axis].as_f64().unwrap() as f32).abs() < 1e-4,
                        "{} axis {axis}: {actual:?} != {vertex}",
                        case["name"]
                    );
                }
            }
        };
        for case in native["cases"].as_array().unwrap() {
            let mut slot = super::test_model_slot();
            slot.model = None;
            super::itg_apply_rotation(&mut slot, case["rotation"][2].as_f64().unwrap() as i32);
            super::itg_apply_xy_rotation(
                &mut slot,
                Some(case["rotation"][0].as_f64().unwrap() as i32),
                Some(case["rotation"][1].as_f64().unwrap() as i32),
            );
            compare(&slot, case);
        }

        let root = temp_noteskin_root("base-xy-rotation");
        for name in [
            "NoteSkin.lua",
            "Down Tap Note.lua",
            "metrics.ini",
            "_Down Tap Note 16x8.png",
        ] {
            fs::copy(fixture.join(name), root.join(name)).unwrap();
        }
        for button in ["Left", "Down", "Up", "Right"] {
            for kind in ["Hold", "Roll"] {
                for state in ["Active", "Inactive"] {
                    for part in ["Body", "BottomCap"] {
                        fs::copy(
                            fixture.join("Body 16x1.png"),
                            root.join(format!("{button} {kind} {part} {state} 16x1.png")),
                        )
                        .unwrap();
                    }
                }
            }
        }
        let data = noteskin_itg::NoteskinData {
            name: "base-xy-rotation-fixture".into(),
            overrides: Vec::new(),
            search_dirs: vec![root.clone()],
            metrics: noteskin_itg::IniData::parse_file(&root.join("metrics.ini")).unwrap(),
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let path = root.join("compiled.bin");
        compiled::save_compiled_bundle(&path, &bundle).unwrap();
        let cached = compiled::load_compiled_bundle(&path).unwrap();
        let preview = SkinParts::default()
            .with(SkinPart::Arrows)
            .with(SkinPart::HoldActive)
            .with(SkinPart::HoldInactive)
            .with(SkinPart::RollActive)
            .with(SkinPart::RollInactive);
        for bundle in [&bundle, &cached] {
            for (col, button) in ["Left", "Down", "Up", "Right"].into_iter().enumerate() {
                for element in [
                    "Tap Note",
                    "Tap Fake",
                    "Hold Head Active",
                    "Roll Head Inactive",
                ] {
                    let layers =
                        deadsync_noteskin::runtime::itg_resolve_actor_sprites_with_ops_compiled(
                            &data,
                            &bundle.loader,
                            &bundle.actors,
                            button,
                            element,
                            None,
                            "dance-single",
                            super::itg_compiled_sprite_ops(),
                        );
                    assert_eq!(layers.len(), 1, "{button} {element}");
                    compare(&layers[0].slot, &native["cases"][col]);
                }
            }
            for parts in [None, Some(preview)] {
                let skin = super::load_itg_sprite_noteskin_parts_compiled(
                    &data,
                    &Style {
                        num_cols: 4,
                        num_players: 1,
                    },
                    &bundle.loader,
                    &bundle.actors,
                    parts,
                )
                .unwrap();
                for col in 0..4 {
                    for quant in 0..NUM_QUANTIZATIONS {
                        compare(
                            &skin.notes[col * NUM_QUANTIZATIONS + quant],
                            &native["cases"][col],
                        );
                    }
                    for roll in [false, true] {
                        let visuals = skin.hold_visuals_for_col(col, roll);
                        for (part, slot) in [
                            (NoteAnimPart::HoldBody, visuals.body_active.as_ref()),
                            (NoteAnimPart::HoldBody, visuals.body_inactive.as_ref()),
                            (
                                NoteAnimPart::HoldBottomCap,
                                visuals.bottomcap_active.as_ref(),
                            ),
                            (
                                NoteAnimPart::HoldBottomCap,
                                visuals.bottomcap_inactive.as_ref(),
                            ),
                        ] {
                            let Some(slot) = slot else {
                                assert!(
                                    parts.is_some() && matches!(part, NoteAnimPart::HoldBottomCap),
                                    "missing column {col} roll={roll} {part:?}"
                                );
                                continue;
                            };
                            assert_eq!(slot.frame_count(), 16);
                            for (beat, expected) in [(0.0, 0), (1.0, 4), (2.0, 8), (3.0, 12)] {
                                let phase = skin.part_uv_phase(part, 0.0, beat, 0.0);
                                let frame = slot.frame_index_from_phase(phase);
                                assert_eq!(frame, expected);
                                if frame != 0 {
                                    assert_ne!(
                                        slot.uv_for_frame_at(frame, 0.0),
                                        slot.uv_for_frame_at(0, 0.0)
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn nested_sprite_cutouts_keep_fill_clock_and_quant_uvs() {
        use deadsync_noteskin::runtime::{SkinPart, SkinParts};
        use deadsync_noteskin::{NoteskinSlot, compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("sprite-cutout");
        let art = root.join("Arrow Art");
        fs::create_dir_all(&art).unwrap();
        let mut mask = deadlib_image::RgbaImage::from_pixel(16, 8, deadlib_image::Rgba([255; 4]));
        for frame in 0..2 {
            for y in 2..6 {
                for x in 2..6 {
                    mask.put_pixel(frame * 8 + x, y, deadlib_image::Rgba([255, 255, 255, 0]));
                }
            }
            // Alpha=1 still writes depth in ITG; it must punch a hole in the fill.
            mask.put_pixel(frame * 8 + 3, 3, deadlib_image::Rgba([255, 255, 255, 1]));
        }
        deadlib_image_io::save_png(&art.join("mask 2x1.png"), &mask).unwrap();
        for name in ["fill", "gloss", "frame"] {
            image::RgbaImage::from_pixel(16, 8, image::Rgba([128; 4]))
                .save(art.join(format!("{name} 2x1.png")))
                .unwrap();
        }
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    return LoadActor(NOTESKIN:GetPath("Down", "Tap Note"))
end }
"#,
        )
        .unwrap();
        fs::write(root.join("Down Tap Note.lua"), r#"
return Def.ActorFrame { children = {
    Def.Sprite {
        Texture=NOTESKIN:GetPath('arrow art/mask','');
        Frame0000=0; Delay0000=0;
        InitCommand=function(self) self:clearzbuffer(true):SetTextureFiltering(false):zwrite(1):blend("BlendMode_NoEffect") end;
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath('arrow art/fill','');
        Frame0000=0; Delay0000=0;
        InitCommand=function(self) self:ztest(true):customtexturerect(0,1,0.5,1):texcoordvelocity(0,-1) end;
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath('arrow art/gloss','');
        Frame0000=0; Delay0000=0;
        InitCommand=function(self) self:blend("BlendMode_Add") end;
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath('arrow art/frame','');
        Frame0000=0; Delay0000=0;
    };
} }
"#).unwrap();
        let data = noteskin_itg::NoteskinData {
            name: "cutout-fixture".into(),
            search_dirs: vec![root.clone()],
            metrics: noteskin_itg::IniData::default(),
            overrides: Vec::new(),
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let path = root.join("compiled.bin");
        compiled::save_compiled_bundle(&path, &bundle).unwrap();
        let cached = compiled::load_compiled_bundle(&path).unwrap();
        for bundle in [&bundle, &cached] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &Style {
                    num_cols: 4,
                    num_players: 1,
                },
                &bundle.loader,
                &bundle.actors,
                Some(SkinParts::default().with(SkinPart::Arrows)),
            )
            .unwrap();
            for layers in &skin.note_layers {
                assert_eq!(layers.len(), 3, "the depth-only mask must not be visible");
                let fill = &layers[0];
                assert!(fill.texture_key().ends_with("fill 2x1.png"));
                assert!(fill.actor_frame_child && fill.sprite_mesh);
                assert!(!fill.uv_uses_phase());
                assert!(!<SpriteSlot as NoteskinSlot>::uv_uses_phase(fill));
                assert!(!<SpriteSlot as NoteskinSlot>::model_cull_back(fill));
                assert_eq!(fill.source.frame_count(), 1);
                assert_eq!(fill.logical_size(), [8.0; 2]);
                let uv = fill.uv_for_frame_at(0, 0.25);
                assert_eq!(uv, [0.0, 0.75, 0.5, 0.75]);
                assert_eq!(fill.uv_for_frame_at(0, 1.25), uv);
                assert_eq!(fill.uv_for_frame_at(0, 0.5), [0.0, 0.5, 0.5, 0.5]);
                let mesh = fill.model.as_ref().unwrap();
                assert_eq!(mesh.bounds, [-4.0, -4.0, 0.0, 4.0, 4.0, 0.0]);
                let area: f32 = mesh
                    .vertices
                    .chunks_exact(3)
                    .map(|tri| {
                        let [a, b, c] = [tri[0].pos, tri[1].pos, tri[2].pos];
                        ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() * 0.5
                    })
                    .sum();
                assert_eq!(area, 15.0, "16 open pixels minus the alpha=1 pixel");
                assert!(mesh.vertices.iter().all(|v| v.uv[0] >= 0.25
                    && v.uv[0] <= 0.75
                    && v.uv[1] >= 0.25
                    && v.uv[1] <= 0.75));
                let (scale, offset, _) = fill.model_uv_params([0.5, uv[1], 1.0, uv[3]]);
                assert_eq!(
                    scale,
                    [0.5, 0.0],
                    "quant translation retains the collapsed fill row"
                );
                assert_eq!(offset, [0.5, 0.75]);
                assert!(layers[1].texture_key().ends_with("gloss 2x1.png"));
                assert!(layers[1].model_draw.blend_add);
                assert!(layers[2].texture_key().ends_with("frame 2x1.png"));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn implicit_explosion_sheets_animate_without_overriding_explicit_states() {
        use deadsync_noteskin::{compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("implicit-animation");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../deadsync-noteskin/tests/fixtures/implicit-animation");
        for name in [
            "NoteSkin.lua",
            "Fallback Explosion.lua",
            "Down Tap Explosion 2x1.png",
        ] {
            fs::copy(fixture.join(name), root.join(name)).unwrap();
        }
        let data = noteskin_itg::NoteskinData {
            name: "implicit-animation".into(),
            overrides: Vec::new(),
            search_dirs: vec![root.clone()],
            metrics: noteskin_itg::IniData::default(),
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let path = root.join("compiled.bin");
        compiled::save_compiled_bundle(&path, &bundle).unwrap();
        let cached = compiled::load_compiled_bundle(&path).unwrap();
        for bundle in [&bundle, &cached] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &Style {
                    num_cols: 4,
                    num_players: 1,
                },
                &bundle.loader,
                &bundle.actors,
                None,
            )
            .unwrap();
            for col in 0..4 {
                for bright in [false, true] {
                    for window in ["W1", "W2", "W3", "W4", "W5"] {
                        let explosion = skin
                            .tap_explosion_for_col_with_bright(col, window, bright)
                            .unwrap();
                        let visible = explosion
                            .layers
                            .iter()
                            .filter(|layer| {
                                let state = layer.animation.state_at(0.05);
                                state.visible && state.diffuse[3] > 0.0
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(
                            visible.len(),
                            1,
                            "{window} {bright}: only the selected judgment flashes"
                        );
                        let slot = &visible[0].slot;
                        assert_eq!(
                            visible[0].animation.draw_order,
                            if window == "W1" { 90 } else { 0 }
                        );
                        assert_eq!(
                            visible[0].animation.animation_uses_screen_clock,
                            window != "W5"
                        );
                        assert!((explosion.duration() - 0.22).abs() < 1e-6);
                        if matches!(window, "W3" | "W4") {
                            assert_eq!(slot.source.frame_count(), 1);
                            assert_eq!(slot.def.src, [64, 0]);
                            let uv = slot.uv_for_frame_at(0, 0.0);
                            for seconds in [0.0, 0.05, 0.15, 0.35] {
                                assert_eq!(
                                    slot.uv_for_frame_at(slot.frame_index(seconds, 99.0), seconds),
                                    uv
                                );
                            }
                        } else {
                            assert_eq!(
                                slot.source.frame_count(),
                                2,
                                "{window}: retain both texture frames"
                            );
                            for (seconds, frame) in [
                                (0.0, 0),
                                (0.05, 0),
                                (0.1, 1),
                                (0.15, 1),
                                (0.2, 0),
                                (0.35, 1),
                            ] {
                                assert_eq!(
                                    slot.frame_index(seconds, 99.0),
                                    frame,
                                    "{window}: native frame at {seconds}s"
                                );
                            }
                        }
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_arrow_preview_omits_unrelated_components() {
        use deadsync_noteskin::runtime::{SkinPart, SkinParts};
        init_asset_paths();
        for (num_cols, name) in [(4, "default"), (4, "cel"), (4, "metal"), (5, "default")] {
            let style = Style {
                num_cols,
                num_players: 1,
            };
            let full = load_itg_skin(&style, name).unwrap();
            let partial = super::load_itg_skin_parts(
                &style,
                name,
                Some(SkinParts::default().with(SkinPart::Arrows)),
            )
            .unwrap();
            assert_eq!(partial.notes.len(), full.notes.len());
            for (actual, expected) in partial.notes.iter().zip(&full.notes) {
                assert_eq!(actual.texture_key(), expected.texture_key());
                assert_eq!(format!("{:?}", actual.def), format!("{:?}", expected.def));
                assert_eq!(actual.logical_size(), expected.logical_size());
                assert_eq!(actual.base_rot_sin_cos(), expected.base_rot_sin_cos());
                assert_eq!(actual.uv_velocity, expected.uv_velocity);
            }
            assert!(partial.lift_note_layers.is_empty());
            assert!(partial.receptor_off.is_empty());
            assert!(partial.hold_columns.is_empty());
            assert!(partial.roll_columns.is_empty());
            assert!(partial.mines.is_empty());
            assert!(partial.mine_fill_slots.is_empty());
            assert!(partial.tap_explosions_by_col.is_empty());
            assert!(partial.mine_hit_explosion.is_none());
            assert!(partial.hold.explosion.is_none());
            assert!(!full.receptor_off.is_empty());
            assert!(!full.hold_columns.is_empty());
        }
    }

    fn write_noteskin_png(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let image = deadlib_image::RgbaImage::from_pixel(64, 64, deadlib_image::Rgba([255; 4]));
        deadlib_image_io::save_png(path, &image).unwrap();
        itg_register_texture_dims_for_path(path);
    }

    #[test]
    fn loader_color_rotation_reaches_each_column() {
        use deadsync_noteskin::{
            Quantization, compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("loader-color-rotation");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local actor = LoadActor(NOTESKIN:GetPath("Down", Var "Element"))
    if Var "Color" == "8th" and Var "Element" == "Tap Note" then
        actor.BaseRotationZ = ({Left=90, Down=0, Up=180, Right=-90})[Var "Button"]
    end
    return actor
end }
"#,
        )
        .unwrap();
        // No child Var Color: the loader alone must enable per-quant loading.
        write_noteskin_png(&root.join("Down Tap Note.png"));
        write_noteskin_png(&root.join("Down Receptor.png"));
        fs::write(
            root.join("Down Tap Lift.lua"),
            "return NOTESKIN:LoadActor(Var 'Button', 'Tap Note')",
        )
        .unwrap();
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "loader-color-rotation".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        assert!(bundle.loader.has_color_variants());
        assert!(!bundle.actors.has_color_variants());
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let parts = SkinParts::default()
            .with(SkinPart::Arrows)
            .with(SkinPart::Lifts);
        for parts in [None, Some(parts)] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            for (col, rotation) in [90, 0, 180, -90].into_iter().enumerate() {
                for quant in Quantization::ALL {
                    let index = col * NUM_QUANTIZATIONS + quant as usize;
                    let expected = if quant == Quantization::Q8th {
                        rotation
                    } else {
                        0
                    };
                    for layers in [&skin.note_layers[index], &skin.lift_note_layers[index]] {
                        assert_eq!(layers.len(), 1);
                        assert_eq!(
                            layers[0].def.rotation_deg, expected,
                            "column {col}, {quant:?}"
                        );
                        let (sin, cos) = (-(expected as f32)).to_radians().sin_cos();
                        for (actual, expected) in
                            layers[0].base_rot_sin_cos().into_iter().zip([sin, cos])
                        {
                            assert!((actual - expected).abs() < 1e-6);
                        }
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn color_models_keep_quant_materials_through_loading() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("color-materials");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local element = Var "Element"
    if element == "Tap Note" or element == "Tap Lift" then
        local actor = LoadActor(NOTESKIN:GetPath("Down", element))
        if Var "Color" == "8th" then
            actor.BaseRotationZ = ({Left=90, Down=0, Up=180, Right=-90})[Var "Button"]
        end
        return actor
    end
    if element == "Receptor" then return LoadActor(NOTESKIN:GetPath("", "border.png")) end
    return Def.Actor {}
end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Tap Note.lua"),
            "return LoadActor(NOTESKIN:GetPath('', 'Color Actor'))",
        )
        .unwrap();
        fs::write(
            root.join("Down Tap Lift.lua"),
            "return NOTESKIN:LoadActor(Var 'Button', 'Tap Note')",
        )
        .unwrap();
        fs::write(
            root.join("Color Actor.lua"),
            r#"
local quant = Var "Color"
local palette = { ["192nd"] = "64th" }
local side = Var "Button" == "Left" and "left" or "other"
return Def.Model {
    Meshes = NOTESKIN:GetPath('', 'geometry'),
    Materials = NOTESKIN:GetPath(side .. ' ' .. (palette[quant] or quant), 'materials'),
    Bones = NOTESKIN:GetPath('', 'geometry'),
    InitCommand = function(self) self:zoom(0.75) end
}
"#,
        )
        .unwrap();
        let mut geometry = String::from("MilkShape 3D ASCII\nMeshes: 2\n");
        for material in 0..2 {
            geometry.push_str(&format!(
                r#""layer{material}" 0 {material}
3
0 -32 -32 0 0 0 -1
0 32 -32 0 1 0 -1
0 0 32 0 0 1 -1
0
1
0 0 1 2 0 0 0 1
"#
            ));
        }
        fs::write(root.join("geometry.txt"), geometry).unwrap();
        write_noteskin_png(&root.join("border.png"));
        for color in ["4th", "8th", "12th", "16th", "24th", "32nd", "48th", "64th"] {
            for side in ["left", "other"] {
                let name = format!("{side}-{color}");
                write_noteskin_png(&root.join(format!("{name}.png")));
                fs::write(
                    root.join(format!("{name}.ini")),
                    format!(
                        "[AnimatedTexture]\nTexVelocityY=-1\nFrame0000={name}.png\nDelay0000=1\n"
                    ),
                )
                .unwrap();
                let mut materials = String::from("Materials: 2\n");
                for texture in ["border.png".to_owned(), format!("{name}.ini")] {
                    materials.push_str(&format!(
                        r#""material"
0 0 0 1
1 1 1 1
0 0 0 1
0 0 0 1
0
1
"{texture}"
""
"#
                    ));
                }
                fs::write(
                    root.join(format!("{side} {color} materials.txt")),
                    materials,
                )
                .unwrap();
            }
        }
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "color-fixture".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        // Round-trip the cache: quant variants must survive a later process load.
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let parts = SkinParts::default()
            .with(SkinPart::Arrows)
            .with(SkinPart::Lifts);
        for parts in [None, Some(parts)] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            assert_eq!(skin.notes.len(), 4 * NUM_QUANTIZATIONS);
            for (col, rotation) in [90, 0, 180, -90].into_iter().enumerate() {
                for (quant, color) in [
                    "4th", "8th", "12th", "16th", "24th", "32nd", "48th", "64th", "64th",
                ]
                .into_iter()
                .enumerate()
                {
                    let index = col * NUM_QUANTIZATIONS + quant;
                    let side = if col == 0 { "left" } else { "other" };
                    for layers in [&skin.note_layers[index], &skin.lift_note_layers[index]] {
                        assert_eq!(layers.len(), 2);
                        assert!(
                            crate::textures::texture_source_key(layers[0].texture_key()).ends_with("border.png"),
                            "keep authored material order"
                        );
                        assert!(
                            crate::textures::texture_source_key(layers[1].texture_key())
                                .ends_with(&format!("{side}-{color}.png")),
                            "column {col}, quant {quant}: {}",
                            layers[1].texture_key()
                        );
                        assert_eq!(layers[0].uv_velocity, [0.0, 0.0]);
                        assert_eq!(layers[1].uv_velocity, [0.0, -1.0]);
                        for slot in layers.iter() {
                            assert!(slot.model.is_some());
                            assert_eq!(slot.logical_size(), [64.0; 2]);
                            assert_eq!(
                                slot.def.rotation_deg,
                                if quant == 1 { rotation } else { 0 }
                            );
                            assert_eq!(slot.model_draw.zoom, [0.75; 3]);
                        }
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mine_models_keep_all_meshes_through_loading() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("mine-meshes");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    if Var "Element" == "Tap Mine" then
        return LoadActor(NOTESKIN:GetPath("Down", "Tap Mine"))
    end
    return LoadActor(NOTESKIN:GetPath("", "plain.png"))
end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Tap Mine.lua"),
            r#"
return Def.Model {
    Meshes = NOTESKIN:GetPath('', 'geometry'),
    Materials = NOTESKIN:GetPath('', 'materials'),
    InitCommand = function(self)
        self:basezoomx(0.8):basezoomy(0.6):zoom(0.75):spin():effectmagnitude(0,0,30)
    end
}
"#,
        )
        .unwrap();
        // Five distinct meshes deliberately reuse only two materials.
        let mut geometry = String::from("MilkShape 3D ASCII\nMeshes: 5\n");
        for (index, material) in [0, 0, 1, 0, 1].into_iter().enumerate() {
            geometry.push_str(&format!(
                r#""layer{index}" 0 {material}
3
0 -32 -32 {index} 0 0 -1
0 32 -32 {index} 1 0 -1
0 0 32 {index} 0 1 -1
0
1
0 0 1 2 0 0 0 1
"#
            ));
        }
        fs::write(root.join("geometry.txt"), geometry).unwrap();
        write_noteskin_png(&root.join("plain.png"));
        write_noteskin_png(&root.join("moving.png"));
        fs::write(
            root.join("moving.ini"),
            "[AnimatedTexture]\nTexVelocityY=-1\nFrame0000=moving.png\nDelay0000=1\n",
        )
        .unwrap();
        let mut materials = String::from("Materials: 2\n");
        for texture in ["plain.png", "moving.ini"] {
            materials.push_str(&format!(
                r#""material"
0 0 0 1
1 1 1 1
0 0 0 1
0 0 0 1
0
1
"{texture}"
""
"#
            ));
        }
        fs::write(root.join("materials.txt"), materials).unwrap();
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "mine-fixture".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        for parts in [None, Some(SkinParts::default().with(SkinPart::Mines))] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            assert_eq!(skin.mine_layers.len(), 4);
            for layers in &skin.mine_layers {
                assert_eq!(layers.len(), 5);
                for (index, slot) in layers.iter().enumerate() {
                    let moving = matches!(index, 2 | 4);
                    assert!(crate::textures::texture_source_key(slot.texture_key()).ends_with(if moving {
                        "moving.png"
                    } else {
                        "plain.png"
                    }));
                    assert_eq!(slot.uv_velocity, [0.0, if moving { -1.0 } else { 0.0 }]);
                    assert_eq!(slot.logical_size(), [64.0; 2]);
                    assert_eq!(slot.model_draw.zoom, [0.8 * 0.75, 0.6 * 0.75, 0.75]);
                    assert!((slot.model_draw_at(1.0, 0.0).rot[2] - 30.0).abs() < 1e-5);
                    let model = slot.model.as_ref().unwrap();
                    assert!(
                        model
                            .vertices
                            .iter()
                            .all(|vertex| vertex.pos[2] == index as f32)
                    );
                    let mut warmed = false;
                    skin.for_each_slot(|candidate| {
                        warmed |= candidate
                            .model
                            .as_ref()
                            .is_some_and(|mesh| Arc::ptr_eq(mesh, model));
                    });
                    assert!(warmed, "mesh {index} reaches resource prewarming");
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn model_frames_and_grade_redirects_survive_cache_reload() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("material-frames-and-grades");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local element = Var "Element"
    if element == "Tap Mine" then
        return LoadActor(NOTESKIN:GetPath("Down", "Tap Mine"))
    elseif element == "Explosion" then
        return LoadActor(NOTESKIN:GetPath("", "Fallback Explosion"))
    elseif string.find(element, "Tap Explosion Dim") then
        return LoadActor(NOTESKIN:GetPath("Down", "Tap Explosion Dim"))
    elseif string.find(element, "Tap Explosion Bright") then
        return LoadActor(NOTESKIN:GetPath("Down", "Tap Explosion Bright"))
    end
    return LoadActor(NOTESKIN:GetPath("", "plain.png"))
end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Tap Mine.lua"),
            r#"
return Def.Model {
    Meshes = NOTESKIN:GetPath('', 'geometry'),
    Materials = NOTESKIN:GetPath('', 'geometry'),
}
"#,
        )
        .unwrap();
        fs::write(
            root.join("geometry.txt"),
            r#"MilkShape 3D ASCII
Meshes: 1
"flame" 0 0
3
0 -32 -32 0 0 0 -1
0 32 -32 0 1 0 -1
0 0 32 0 0 1 -1
0
1
0 0 1 2 0 0 0 1
Materials: 1
"fire"
0 0 0 1
1 1 1 1
0 0 0 1
0 0 0 1
0
1
"frames.ini"
""
Bones: 0
"#,
        )
        .unwrap();
        fs::write(root.join("frames.ini"), "[AnimatedTexture]\nFrame0000=red.png\nDelay0000=0.125\nFrame0001=green.png\nDelay0001=0.125\nFrame0002=blue.png\nDelay0002=0.25\n").unwrap();
        for (name, color) in [
            ("red", [255, 0, 0, 255]),
            ("green", [0, 255, 0, 255]),
            ("blue", [0, 0, 255, 255]),
        ] {
            image::RgbaImage::from_pixel(4, 4, image::Rgba(color))
                .save(root.join(format!("{name}.png")))
                .unwrap();
        }
        for name in [
            "plain",
            "Down Tap Explosion Dim",
            "Down Tap Explosion Bright",
        ] {
            write_noteskin_png(&root.join(format!("{name}.png")));
        }
        let mut actors = String::from("return Def.ActorFrame {\n");
        for grade in 1..=5 {
            for (mode, bright, dim) in [("Dim", "false", "true"), ("Bright", "true", "false")] {
                actors.push_str(&format!(
                    r#"
    NOTESKIN:LoadActor(Var "Button", "Tap Explosion {mode} W{grade}") .. {{
        InitCommand=cmd(diffusealpha,0);
        W{grade}Command=cmd(diffusealpha,1;sleep,0.1;linear,0.1;diffusealpha,0);
        BrightCommand=cmd(visible,{bright});
        DimCommand=cmd(visible,{dim});
    }};
"#
                ));
            }
        }
        actors.push('}');
        fs::write(root.join("Fallback Explosion.lua"), actors).unwrap();
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "synthetic-frames-and-grades".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        for parts in [
            None,
            Some(
                SkinParts::default()
                    .with(SkinPart::Mines)
                    .with(SkinPart::TapExplosions),
            ),
        ] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            for col in 0..4 {
                let mine = &skin.mine_layers[col][0];
                assert_eq!(mine.model_texture_states().len(), 3);
                assert_eq!(mine.model_texture_keys.len(), 3);
                assert_eq!(mine.logical_size(), [64.0; 2]);

                for (phase, expected, color) in [
                    (0.0, 0, [255, 0, 0, 255]),
                    (0.249, 0, [255, 0, 0, 255]),
                    (0.25, 1, [0, 255, 0, 255]),
                    (0.5, 2, [0, 0, 255, 255]),
                    (0.999, 2, [0, 0, 255, 255]),
                    (1.0, 0, [255, 0, 0, 255]),
                ] {
                    let frame = mine.frame_index_from_phase(phase);
                    assert_eq!(frame, expected);
                    let uv = mine.uv_for_frame_at(frame, phase);
                    assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);
                    let job = crate::textures::texture_decode_job(&mine.model_texture_keys[frame], true);
                    let image = deadlib_assets::decode_texture_image(&job.path, &job.hints).unwrap();
                    assert_eq!(image.get_pixel(image.width() / 2, image.height() / 2).0, color);
                }
                let mut warmed = HashSet::new();
                skin.for_each_slot(|slot| {
                    warmed.insert(slot.texture_key().to_owned());
                    warmed.extend(slot.model_texture_keys.iter().map(ToString::to_string));
                });
                assert!(mine.model_texture_keys.iter().all(|key| warmed.contains(key.as_ref())),
                    "all material images reach texture prewarming after cache reload");
                for grade in 1..=5 {
                    for bright in [false, true] {
                        let explosion = skin
                            .tap_explosion_for_col_with_bright(col, &format!("W{grade}"), bright)
                            .unwrap();
                        let visible: Vec<_> = explosion
                            .layers
                            .iter()
                            .filter(|layer| {
                                let state = layer.animation.state_at(0.05);
                                state.visible && state.diffuse[3] > 0.0
                            })
                            .collect();
                        assert_eq!(
                            visible.len(),
                            1,
                            "col={col}, grade={grade}, bright={bright}"
                        );
                        let suffix = if bright { "Bright.png" } else { "Dim.png" };
                        assert!(visible[0].slot.texture_key().ends_with(suffix));
                        assert_eq!(visible[0].animation.state_at(0.2).diffuse[3], 0.0);
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn named_explosion_fades_survive_cache_reload() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("named-explosion-fades");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    if Var "Element" == "Explosion" then
        return LoadActor(NOTESKIN:GetPath("", "Fallback Explosion"))
    end
    return LoadActor(NOTESKIN:GetPath("", "plain.png"))
end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Fallback Explosion.lua"),
            r#"
return Def.ActorFrame {
    NOTESKIN:LoadActor("Down", "Tap Glow") .. {
        InitCommand=cmd(diffusealpha,0);
        DimGlowCommand=NOTESKIN:GetMetricA("Glow", "FadeCommand");
        W1Command=function(self) self:diffuse(1,0.5,0,1):playcommand("DimGlow") end;
        W2Command=function(self) self:diffuse(0,1,0.5,1):playcommand("DimGlow") end;
        W3Command=function(self) self:diffuse(0.5,0,1,1):playcommand("DimGlow") end;
        JudgmentCommand=function(self) self:finishtweening() end;
    };
    NOTESKIN:LoadActor("Down", "Tap Particle Base") .. {
        InitCommand=cmd(diffusealpha,0);
        GenericCommand=NOTESKIN:GetMetricA("Particle", "DimCommand");
        W1Command=cmd(playcommand,"Generic");
        W2Command=cmd(playcommand,"Generic");
        JudgmentCommand=function(self) self:finishtweening():rotationz(math.random() * 360) end;
        BrightCommand=cmd(visible,true);
        DimCommand=cmd(visible,true);
    };
    NOTESKIN:LoadActor("Down", "Tap Particle Extra") .. {
        InitCommand=cmd(diffusealpha,0);
        GenericCommand=NOTESKIN:GetMetricA("Particle", "BrightCommand");
        W1Command=cmd(playcommand,"Generic");
        JudgmentCommand=function(self) self:finishtweening():rotationz(math.random() * 360) end;
        BrightCommand=cmd(visible,true);
        DimCommand=cmd(visible,true);
    };
}
"#,
        )
        .unwrap();
        fs::write(root.join("metrics.ini"), "\
[Glow]\n\
FadeCommand=finishtweening;zoom,1.1;diffusealpha,1;sleep,0.1;decelerate,0.2;diffusealpha,0;zoom,1.4\n\
[Particle]\n\
DimCommand=blend,'BlendMode_Add';diffusealpha,0.6;zoom,0.75;decelerate,0.25;zoom,1.25;linear,0.06;diffusealpha,0\n\
BrightCommand=blend,'BlendMode_Add';diffusealpha,1;zoom,0.75;decelerate,0.25;zoom,1.5;linear,0.06;diffusealpha,0\n").unwrap();
        for name in [
            "plain",
            "Down Tap Glow",
            "Down Tap Particle Base",
            "Down Tap Particle Extra",
        ] {
            write_noteskin_png(&root.join(format!("{name}.png")));
        }
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "named-explosion-fixture".into(),
            metrics: noteskin_itg::IniData::parse_file(&root.join("metrics.ini")).unwrap(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        for parts in [
            None,
            Some(SkinParts::default().with(SkinPart::TapExplosions)),
        ] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            for col in 0..4 {
                for bright in [false, true] {
                    for (grade, alphas) in [
                        ("W1", [1.0, 0.6, 1.0]),
                        ("W2", [1.0, 0.6, 0.0]),
                        ("W3", [1.0, 0.0, 0.0]),
                    ] {
                        let explosion = skin
                            .tap_explosion_for_col_with_bright(col, grade, bright)
                            .unwrap();
                        assert_eq!(explosion.layers.len(), 3);
                        for (index, layer) in explosion.layers.iter().enumerate() {
                            let animation = &layer.animation;
                            let initial = animation.state_at_seeded(0.0, 0.0, 17);
                            assert!(
                                (initial.diffuse[3] - alphas[index]).abs() < 1e-6,
                                "{grade}, layer {index}: {initial:?}"
                            );
                            if alphas[index] == 0.0 {
                                continue;
                            }
                            let duration = if index == 0 { 0.3 } else { 0.31 };
                            assert!((animation.duration() - duration).abs() < 1e-6);
                            assert!(animation.state_at(0.05).diffuse[3] > 0.0);
                            let (time, alpha) = if index == 0 {
                                (0.2, 0.25)
                            } else {
                                (0.28, alphas[index] * 0.5)
                            };
                            assert!((animation.state_at(time).diffuse[3] - alpha).abs() < 1e-6);
                            assert!(animation.state_at(0.32).diffuse[3] < 1e-6);
                            if index > 0 {
                                assert!(animation.blend_add);
                                assert!((initial.zoom - 0.75).abs() < 1e-6);
                                assert!(animation.state_at(0.2).zoom > 1.0);
                                assert_eq!(
                                    animation.state_at_seeded(0.2, 0.2, 17).rotation_z,
                                    initial.rotation_z
                                );
                                assert_ne!(
                                    animation.state_at_seeded(0.0, 0.0, 18).rotation_z,
                                    initial.rotation_z
                                );
                            }
                        }
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explosion_aliases_keep_metric_animation_after_cache_reload() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("explosion-alias");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    if Var "Element" == "Explosion" then
        return LoadActor(NOTESKIN:GetPath("", "Fallback Explosion"))
    end
    if Var "Element" == "Tap Explosion Bright W1" then
        return LoadActor(NOTESKIN:GetPath("Down", "Tap Explosion Bright W1"))
    end
    return LoadActor(NOTESKIN:GetPath("", "plain.png"))
end }
"#,
        )
        .expect("write fixture loader");
        fs::write(
            root.join("Fallback Explosion.lua"),
            r#"
local Flash = function(self) self:visible(true) end
local BrightName = "Bright W1"
if ProductFamily() == "OutFox" then
    Flash = function(self) self:diffusealpha(0) end
elseif ProductFamily() == "ITGmania" then
    Flash = NOTESKIN:GetMetricA("GhostArrowBright", "W1Command")
else
    Flash = function(self) self:visible(false) end
end
return Def.ActorFrame {
    NOTESKIN:LoadActor(Var "Button", "Tap Explosion " .. BrightName) .. {
        InitCommand=cmd(diffusealpha,0);
        JudgmentCommand=function(self)
            if self:getaux() > 0 then Other:Notify() end
            self:finishtweening():rotationz(math.random() * 360)
        end;
        W1Command=cmd(diffusealpha,0);
        BrightCommand=Flash;
        DimCommand=cmd(visible,false);
    };
}
"#,
        )
        .expect("write fixture explosion");
        let command = "visible,true;diffusealpha,1;zoom,1.4;linear,0.2;zoom,1;diffusealpha,0";
        fs::write(
            root.join("metrics.ini"),
            format!("[GhostArrowBright]\nW1Command={command}\n"),
        )
        .expect("write fixture metrics");
        write_noteskin_png(&root.join("plain.png"));
        write_noteskin_png(&root.join("Down Tap Explosion Bright W1.png"));
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "alias-fixture".into(),
            metrics: noteskin_itg::IniData::parse_file(&root.join("metrics.ini"))
                .expect("read fixture metrics"),
            search_dirs: vec![root.clone()],
        };
        let bundle =
            compiler::compile_data("dance", &data, "fixture", "").expect("compile fixture");
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).expect("save fixture cache");
        let bundle = compiled::load_compiled_bundle(&cache).expect("reload fixture cache");
        for file in &bundle.actors.files {
            for reference in &file.decl.refs {
                assert_eq!(reference.element, "Tap Explosion Bright W1");
                assert_eq!(
                    reference.commands.get("brightcommand").map(String::as_str),
                    Some(command)
                );
                assert_eq!(
                    reference.commands["judgmentcommand"],
                    "finishtweening;rotationz,math.random() * 360"
                );
            }
        }
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        for parts in [
            None,
            Some(SkinParts::default().with(SkinPart::TapExplosions)),
        ] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .expect("load fixture runtime");
            for col in 0..4 {
                let bright = skin
                    .tap_explosion_for_col_with_bright(col, "W1", true)
                    .expect("bright W1 explosion");
                assert_eq!(bright.layers.len(), 1);
                let animation = &bright.layers[0].animation;
                assert!((animation.duration() - 0.2).abs() < 1e-6);
                let angle = animation.state_at_seeded(0.0, 0.0, 17).rotation_z;
                assert!((0.0..360.0).contains(&angle));
                assert_ne!(animation.state_at_seeded(0.0, 0.0, 18).rotation_z, angle);
                for (time, alpha, zoom) in [(0.0, 1.0, 1.4), (0.1, 0.5, 1.2), (0.2, 0.0, 1.0)] {
                    let state = animation.state_at_seeded(time, time, 17);
                    assert_eq!(state.rotation_z, angle);
                    assert!(state.visible);
                    assert!((state.diffuse[3] - alpha).abs() < 1e-6, "{time}: {state:?}");
                    assert!((state.zoom - zoom).abs() < 1e-6, "{time}: {state:?}");
                }
                let dim = skin
                    .tap_explosion_for_col_with_bright(col, "W1", false)
                    .expect("dim W1 explosion");
                assert!(
                    !dim.layers[0].animation.state_at(0.0).visible,
                    "parts={parts:?}, col={col}: {:?}",
                    dim.layers[0].animation
                );
            }
        }
        fs::remove_dir_all(root).expect("remove fixture");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn hold_caps_keep_column_redirects_after_cache_reload() {
        use deadsync_noteskin::{compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("column-hold-caps");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local button = Var "Button"
    local element = Var "Element"
    if string.find(element, " Topcap ") or string.find(element, " Tail ") then
        return Def.Actor {}
    end
    if not string.find(element, " Body ") and not string.find(element, " Bottomcap ") then
        button = "Down"
    end
    return LoadActor(NOTESKIN:GetPath(button, element))
end }
"#,
        )
        .expect("write synthetic loader");
        let buttons = ["Left", "Down", "Up", "Right"];
        for button in buttons {
            for kind in ["Hold", "Roll"] {
                for state in ["Active", "Inactive"] {
                    for part in ["Body", "BottomCap", "TopCap"] {
                        let path = root.join(format!("{button} {kind} {part} {state}.png"));
                        let height = if part == "Body" { 64 } else { 32 };
                        image::RgbaImage::from_pixel(64, height, image::Rgba([255; 4]))
                            .save(path)
                            .expect("write synthetic hold texture");
                    }
                }
            }
        }
        for element in ["Tap Note", "Receptor"] {
            write_noteskin_png(&root.join(format!("Down {element}.png")));
        }
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "column-caps".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle =
            compiler::compile_data("dance", &data, "fixture", "").expect("compile synthetic skin");
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).expect("save synthetic cache");
        let bundle = compiled::load_compiled_bundle(&cache).expect("reload synthetic cache");
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let skin = super::load_itg_sprite_noteskin_parts_compiled(
            &data,
            &style,
            &bundle.loader,
            &bundle.actors,
            None,
        )
        .expect("load synthetic skin");
        for (col, button) in buttons.into_iter().enumerate() {
            for (is_roll, kind) in [(false, "Hold"), (true, "Roll")] {
                let visuals = skin.hold_visuals_for_col(col, is_roll);
                assert!(visuals.topcap_active.is_none());
                assert!(visuals.topcap_inactive.is_none());
                for (state, body, cap) in [
                    ("Active", &visuals.body_active, &visuals.bottomcap_active),
                    (
                        "Inactive",
                        &visuals.body_inactive,
                        &visuals.bottomcap_inactive,
                    ),
                ] {
                    for (part, slot, size) in
                        [("Body", body, [64, 64]), ("BottomCap", cap, [64, 32])]
                    {
                        let expected = format!("{button} {kind} {part} {state}.png");
                        let slot = slot
                            .as_ref()
                            .unwrap_or_else(|| panic!("missing {expected}"));
                        assert!(
                            slot.texture_key().ends_with(&expected),
                            "expected {expected}, got {}",
                            slot.texture_key(),
                        );
                        assert_eq!(slot.def.size, size);
                    }
                }
            }
        }
        fs::remove_dir_all(root).expect("remove synthetic skin");
    }

    #[test]
    fn game_aware_loader_resolves_runtime_assets_after_cache_reload() {
        use deadsync_noteskin::{compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("game-aware");
        fs::write(
            root.join("NoteSkin.lua"),
            include_str!("../../../deadsync-noteskin/tests/fixtures/game-aware/NoteSkin.lua"),
        )
        .unwrap();
        for button in ["Outer", "Inner"] {
            fs::write(
                root.join(format!("{button} Tap Note.lua")),
                format!("return Def.ActorFrame {{\n    Def.Sprite {{\n        Texture=\"_{button}Note\";\n        Frame0000=0;\n        Delay0000=1;\n    }};\n}}\n"),
            )
            .unwrap();
            write_noteskin_png(&root.join(format!("_{button}Note.png")));
            write_noteskin_png(&root.join(format!("{button} Receptor.png")));
            for kind in ["Hold", "Roll"] {
                for part in ["Body", "BottomCap", "TopCap"] {
                    for state in ["Active", "Inactive"] {
                        write_noteskin_png(
                            &root.join(format!("{button} {kind} {part} {state}.png")),
                        );
                    }
                }
            }
        }
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "game-aware".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "")
            .expect("compile synthetic loader");
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let skin = super::load_itg_sprite_noteskin_parts_compiled(
            &data,
            &style,
            &bundle.loader,
            &bundle.actors,
            None,
        )
        .expect("load synthetic runtime from cache");
        for (col, target) in ["Outer", "Inner", "Outer", "Inner"].into_iter().enumerate() {
            let note = format!("_{target}Note.png");
            for quant in 0..NUM_QUANTIZATIONS {
                assert!(
                    skin.notes[col * NUM_QUANTIZATIONS + quant]
                        .texture_key()
                        .ends_with(&note)
                );
            }
            assert!(
                skin.receptor_off[col]
                    .texture_key()
                    .ends_with(&format!("{target} Receptor.png"))
            );
            for (is_roll, kind) in [(false, "Hold"), (true, "Roll")] {
                let visuals = skin.hold_visuals_for_col(col, is_roll);
                // Heads redirected to Tap Note reuse the quantized arrow slots.
                assert!(visuals.head_active.is_none());
                assert!(visuals.head_inactive.is_none());
                for (state, body, cap) in [
                    ("Active", &visuals.body_active, &visuals.bottomcap_active),
                    (
                        "Inactive",
                        &visuals.body_inactive,
                        &visuals.bottomcap_inactive,
                    ),
                ] {
                    for (part, slot) in [("Body", body), ("BottomCap", cap)] {
                        let expected = format!("{target} {kind} {part} {state}.png");
                        assert!(
                            slot.as_ref()
                                .expect("redirected hold part")
                                .texture_key()
                                .ends_with(&expected)
                        );
                    }
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn screen_height_receptor_transform_survives_cache_reload_and_logical_sizes() {
        use deadlib_present::space::{self, Metrics};
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("screen-globals");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local element = Var "Element"
    if element == "Receptor" then
        return LoadActor(NOTESKIN:GetPath("Down", "Receptor"))
    end
    return LoadActor(NOTESKIN:GetPath("", "_arrow"))
end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Receptor.lua"),
            include_str!("../../../deadsync-noteskin/tests/fixtures/screen-globals/Receptor.lua"),
        )
        .unwrap();
        image::RgbaImage::from_pixel(64, 1, image::Rgba([255; 4]))
            .save(root.join("_backdrop.png"))
            .unwrap();
        write_noteskin_png(&root.join("_arrow.png"));
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "screen-globals".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        assert!(
            bundle.actors.files.iter().any(|file| {
                file.decl.sprites.iter().any(|sprite| {
                    sprite
                        .commands
                        .values()
                        .any(|script| script.contains("SCREEN_HEIGHT"))
                })
            }),
            "cached commands must retain screen globals"
        );
        let original_metrics = Metrics::centered(space::screen_width(), space::screen_height());
        for (width, height) in [(640.0, 480.0), (800.0, 600.0)] {
            space::set_current_metrics(Metrics::centered(width, height));
            for parts in [None, Some(SkinParts::default().with(SkinPart::Receptors))] {
                let skin = super::load_itg_sprite_noteskin_parts_compiled(
                    &data,
                    &Style {
                        num_cols: 4,
                        num_players: 1,
                    },
                    &bundle.loader,
                    &bundle.actors,
                    parts,
                )
                .unwrap();
                for background in &skin.receptor_off {
                    let draw = background.model_draw_at(0.0, 0.0);
                    assert_eq!(background.def.size, [64, 1]);
                    assert_eq!(draw.zoom, [1.0, height, 1.0]);
                    assert_eq!(draw.vert_align, 1.0);
                    assert_eq!(draw.rot, [0.0, 0.0, 180.0]);
                    assert_eq!(background.logical_size()[1] * draw.zoom[1], height);
                }
            }
        }
        space::set_current_metrics(original_metrics);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn layered_receptor_and_frame_explosion_keep_visible_children() {
        use deadlib_present::space::{self, Metrics};
        use deadsync_noteskin::{compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("actor-layers");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local element = Var "Element"
    if element == "Receptor" or element == "Explosion" then
        return LoadActor(NOTESKIN:GetPath("Down", element))
    end
    if string.find(element, "Tap Explosion") then
        return LoadActor(NOTESKIN:GetPath("Down", "Flash"))
    end
    return LoadActor(NOTESKIN:GetPath("", "_note"))
end }
"#,
        )
        .unwrap();
        for (name, source) in [
            (
                "Receptor",
                include_str!("../../../deadsync-noteskin/tests/fixtures/actor-layers/Receptor.lua"),
            ),
            (
                "Flash",
                include_str!("../../../deadsync-noteskin/tests/fixtures/actor-layers/Flash.lua"),
            ),
            (
                "Explosion",
                include_str!(
                    "../../../deadsync-noteskin/tests/fixtures/actor-layers/Explosion.lua"
                ),
            ),
        ] {
            fs::write(root.join(format!("Down {name}.lua")), source).unwrap();
        }
        for (name, width, height) in [
            ("_rail", 64, 1),
            ("_press", 64, 64),
            ("_target 4x1", 256, 32),
            ("_flash 16x1", 1024, 64),
            ("_note", 64, 20),
        ] {
            image::RgbaImage::from_pixel(width, height, image::Rgba([255; 4]))
                .save(root.join(format!("{name}.png")))
                .unwrap();
        }
        let data = noteskin_itg::NoteskinData {
            name: "actor-layers".into(),
            overrides: Vec::new(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "fixture", "").unwrap();
        let path = root.join("compiled.bin");
        compiled::save_compiled_bundle(&path, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&path).unwrap();
        let old = Metrics::centered(space::screen_width(), space::screen_height());
        space::set_current_metrics(Metrics::centered(854.0, 480.0));
        let skin = super::load_itg_sprite_noteskin_parts_compiled(
            &data,
            &Style {
                num_cols: 4,
                num_players: 1,
            },
            &bundle.loader,
            &bundle.actors,
            None,
        )
        .unwrap();
        for col in 0..4 {
            assert!(
                skin.receptor_off[col]
                    .texture_key()
                    .ends_with("_target 4x1.png")
            );
            assert!(
                skin.receptor_glow[col]
                    .as_ref()
                    .unwrap()
                    .texture_key()
                    .ends_with("_press.png")
            );
            assert!(skin.receptor_idle_glow_layers[col].is_none());
            assert_eq!(skin.receptor_overlays[col].len(), 1);
            let rail = &skin.receptor_overlays[col][0];
            assert!(rail.before_target);
            assert_eq!(rail.slot.model_draw.zoom, [1.0, 480.0, 1.0]);
            for bright in [false, true] {
                let flash = skin
                    .tap_explosion_for_col_with_bright(col, "W1", bright)
                    .unwrap();
                assert!((flash.duration() - 0.31).abs() < 1e-6);
                assert!(
                    flash.layers.iter().any(|layer| {
                        let state = layer.animation.state_at(0.05);
                        state.visible && state.diffuse[3] > 0.99
                    }),
                    "{bright}: {flash:?}"
                );
                assert!(
                    flash
                        .layers
                        .iter()
                        .all(|layer| layer.animation.state_at(0.32).diffuse[3] == 0.0)
                );
                let hidden = skin
                    .tap_explosion_for_col_with_bright(col, "W2", bright)
                    .unwrap();
                assert!(
                    hidden
                        .layers
                        .iter()
                        .all(|layer| layer.animation.state_at(0.0).diffuse[3] == 0.0)
                );
            }
        }
        assert!(skin.receptor_glow_behavior.draw_before_target);
        space::set_current_metrics(old);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn texture_header_probe_is_reused_before_upload() {
        init_asset_paths();
        let root = temp_noteskin_root("header-cache");
        let path = root.join("sheet 2x2.png");
        image::RgbaImage::new(128, 96).save(&path).unwrap();
        let key = super::texture::itg_texture_key(&path, &Default::default()).unwrap();
        assert!(crate::texture_dims(&key).is_none());
        assert_eq!(super::texture::texture_dimensions(&key), Some((128, 96)));
        // No GPU upload has happened. Removing the file proves that subsequent
        // component construction uses the first probe, without reopening it.
        fs::remove_file(&path).unwrap();
        assert_eq!(super::texture::texture_dimensions(&key), Some((128, 96)));
        assert_eq!(crate::sprite_sheet_dims(&key), (2, 2));
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn texture_path_cache_reuses_hits_and_misses_until_clear() {
        use super::texture::itg_texture_key;
        init_asset_paths();
        let root = temp_noteskin_root("texture-keys");
        let first = root.join("first.png");
        let second = root.join("second.png");
        let keys = Default::default();
        fs::write(&first, []).unwrap();
        let original = itg_texture_key(&first, &keys).unwrap();
        assert_eq!(itg_texture_key(&second, &keys), None);
        fs::rename(&first, &second).unwrap();
        assert_eq!(itg_texture_key(&first, &keys), Some(original.clone()));
        assert_eq!(itg_texture_key(&second, &keys), None);
        keys.write().unwrap().clear();
        assert_eq!(itg_texture_key(&first, &keys), None);
        let renamed = itg_texture_key(&second, &keys).unwrap();
        assert_ne!(renamed, original);
        assert!(renamed.ends_with("/second.png"));
        // Relative asset identities do not require an existing file.
        assert_eq!(
            itg_texture_key(Path::new("assets/noteskins/missing/tap.png"), &keys),
            Some("noteskins/missing/tap.png".to_string())
        );
        fs::remove_file(&second).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn mine_samples_reuse_sources_and_keep_regions_distinct() {
        init_asset_paths();
        let root = temp_noteskin_root("mine-samples");
        let path = root.join("mine.png");
        image::RgbaImage::from_fn(4, 2, |x, _| {
            image::Rgba(if x < 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        })
        .save(&path)
        .unwrap();
        let mut red = super::texture::itg_slot_from_path(&path).unwrap();
        red.def.size = [2, 2];
        let samples = Default::default();
        assert!(
            super::texture::mine_fill_slots(&[Some(red.clone())], &samples)
                .iter()
                .all(Option::is_none),
            "authored sprite artwork must not be replaced by a circular fill"
        );
        // The sampled approximation is reserved for unparsed model geometry.
        red.model_fallback = true;
        let mut blue = red.clone();
        blue.def.src = [2, 0];
        let mines = [Some(red), Some(blue)];
        let fills = super::texture::mine_fill_slots(&mines, &samples);
        let keys: Vec<_> = fills
            .iter()
            .map(|slot| slot.as_ref().unwrap().texture_key())
            .collect();
        assert_ne!(keys[0], keys[1]);
        fs::remove_file(&path).unwrap();
        let reused = super::texture::mine_fill_slots(&mines, &samples);
        assert_eq!(
            keys,
            reused
                .iter()
                .map(|slot| slot.as_ref().unwrap().texture_key())
                .collect::<Vec<_>>()
        );
        samples.lock().unwrap().clear();
        assert!(
            super::texture::mine_fill_slots(&mines, &samples)
                .iter()
                .all(Option::is_none)
        );
        fs::remove_dir(&root).unwrap();
    }

    fn load_fixture_itg_skin(
        style: &Style,
        skin: &str,
        textures: &[&str],
    ) -> (super::Noteskin, PathBuf) {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/noteskins/dance")
            .join(skin);
        let root = temp_noteskin_root(skin);
        let target = root.join("dance").join(skin);
        fs::create_dir_all(&target).unwrap();
        for entry in fs::read_dir(&source).unwrap() {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
        }
        for texture in textures {
            write_noteskin_png(&target.join(texture));
        }
        let noteskin = load_itg(&root, "dance", skin, style)
            .unwrap_or_else(|err| panic!("fixture dance/{skin} should load: {err}"));
        (noteskin, root)
    }

    #[test]
    fn bundled_explosions_use_authored_window_commands() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        for skin in ["ddr-note", "ddr-rainbow", "ddr-vivid", "lambda"] {
            let ns = load_itg_skin(&style, skin).expect("bundled skin");
            for window in ["W1", "W2"] {
                let explosion = ns
                    .tap_explosion_for_col_with_bright(0, window, false)
                    .expect("authored judgment");
                let animated: Vec<_> = explosion
                    .layers
                    .iter()
                    .filter(|layer| layer.animation.duration() > 0.0)
                    .collect();
                assert_eq!(
                    animated.len(),
                    // Lambda explicitly plays W2 on both tap actors in Dim
                    // mode. Its separate Held-only actor must stay inactive.
                    if skin == "lambda" && window == "W2" {
                        2
                    } else {
                        1
                    },
                    "{skin} {window}: no invented fallback flash"
                );
                if skin != "lambda" {
                    let expected = if window == "W1" {
                        "Tap Explosion Bright"
                    } else {
                        "Tap Explosion Dim"
                    };
                    assert!(
                        animated[0].slot.texture_key().contains(expected),
                        "{skin} {window}"
                    );
                }
            }
        }
    }

    #[test]
    fn delta_mines_keep_the_authored_base_disc() {
        init_asset_paths();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/noteskins");
        let style = Style {
            num_cols: 5,
            num_players: 1,
        };
        for skin in [
            "delta",
            "delta-note",
            "delta-routine-p1",
            "delta-routine-p2",
        ] {
            let ns = load_itg(&root, "pump", skin, &style).expect("bundled delta skin");
            assert!(
                ns.mine_fill_slots.iter().all(Option::is_none),
                "{skin}: no generated oval"
            );
            for mine in &ns.mines {
                let mine = mine.as_ref().expect("mine disc");
                assert!(
                    mine.texture_key().contains("Mine_Base"),
                    "{skin}: {}",
                    mine.texture_key()
                );
                assert!(!mine.model_fallback);
            }
        }
    }

    #[test]
    fn loads_default_and_cel_itg_noteskins() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        assert!(load_itg_skin(&style, "default").is_ok());
        assert!(load_itg_skin(&style, "cel").is_ok());
    }

    #[test]
    fn loads_bundled_pump_default_noteskin() {
        init_asset_paths();
        let style = Style {
            num_cols: 5,
            num_players: 1,
        };
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/noteskins");
        let ns = load_itg(&root, "pump", "default", &style)
            .expect("bundled pump/default should compile and load");
        assert_eq!(ns.column_xs, vec![-96, -48, 0, 48, 96]);
        assert_eq!(ns.receptor_off.len(), 5);
        assert_eq!(ns.receptor_idle_glow, ReceptorIdleGlow::BeatFade);
        assert!(!ns.receptor_off[0].def.mirror_h);
        assert!(!ns.receptor_off[1].def.mirror_h);
        assert!(!ns.receptor_off[2].def.mirror_h);
        assert!(ns.receptor_off[3].def.mirror_h);
        assert!(ns.receptor_off[4].def.mirror_h);
        assert!(
            ns.receptor_off[2]
                .texture_key()
                .ends_with("Center Ready Receptor 1x3.png"),
            "center receptor should use the ready panel instead of the outline-only layer"
        );
        let center_glow = ns.receptor_glow[2]
            .as_ref()
            .expect("center receptor should keep its pressed glow layer");
        assert_eq!(
            [ns.receptor_off[2].def.src[1], center_glow.def.src[1]],
            [0, 64]
        );
        for quantization in 0..NUM_QUANTIZATIONS {
            assert!(!ns.notes[quantization].def.mirror_h);
            assert!(!ns.notes[NUM_QUANTIZATIONS + quantization].def.mirror_h);
            assert!(ns.notes[3 * NUM_QUANTIZATIONS + quantization].def.mirror_h);
            assert!(ns.notes[4 * NUM_QUANTIZATIONS + quantization].def.mirror_h);
        }
        let up_left = &ns.notes[NUM_QUANTIZATIONS + Quantization::Q4th as usize];
        assert_eq!(up_left.source.frame_count(), 6);
        assert_ne!(
            up_left.uv_for_frame_at(up_left.frame_index_from_phase(0.0), 0.0),
            up_left.uv_for_frame_at(up_left.frame_index_from_phase(0.8), 0.0)
        );
        assert_eq!(ns.notes.len(), 5 * NUM_QUANTIZATIONS);
    }

    #[test]
    fn loads_every_bundled_pump_noteskin() {
        init_asset_paths();
        const PUMP_SKINS: [&str; 14] = [
            "default",
            "cmd",
            "cmd-routine-p1",
            "cmd-routine-p2",
            "complex",
            "delta",
            "delta-note",
            "delta-routine-p1",
            "delta-routine-p2",
            "frame5p",
            "newextra",
            "pad",
            "rhythm",
            "simple",
        ];

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/noteskins");
        let names = noteskin_itg::discover_skins(std::slice::from_ref(&root), "pump");
        assert_eq!(names, PUMP_SKINS);
        for num_cols in [5, 10] {
            let style = Style {
                num_cols,
                num_players: 1,
            };
            for skin in PUMP_SKINS {
                load_itg(&root, "pump", skin, &style).unwrap_or_else(|err| {
                    panic!("bundled {num_cols}-panel pump/{skin} should compile and load: {err}")
                });
            }
        }
    }

    #[test]
    fn pump_delta_keeps_tap_note_fade() {
        init_asset_paths();
        let style = Style {
            num_cols: 5,
            num_players: 1,
        };
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/noteskins");
        let ns = load_itg(&root, "pump", "delta", &style)
            .expect("bundled pump/delta should compile and load");

        assert!(
            ns.note_layers
                .iter()
                .flat_map(|layers| layers.iter())
                .any(|slot| (slot.model_draw.fade[2] - 1.0).abs() <= f32::EPSILON),
            "delta tap-note layers should retain fadetop,1"
        );
        let tap = ns.receptor_glow[2]
            .as_ref()
            .expect("delta should expose its Tap receptor layer");
        let idle = ns.receptor_idle_glow_layers[2]
            .as_ref()
            .expect("delta should expose its animated Glow receptor layer");
        assert_eq!(ns.receptor_off[2].def.src[0], 0);
        assert_eq!(idle.def.src[0], 64);
        assert_eq!(tap.def.src[0], 128);
        assert_eq!(ns.receptor_idle_glow, ReceptorIdleGlow::ActorEffect);
        // Press sets an opaque diffuse before tweening alpha and zoom together.
        assert!((ns.receptor_glow_behavior.press_alpha_start - 1.0).abs() <= 1e-6);
        assert!((ns.receptor_glow_behavior.press_alpha_end - 0.6).abs() <= 1e-6);
        assert_eq!(ns.receptor_glow_behavior.lift_alpha_start, Some(0.6));
        assert_eq!(ns.receptor_glow_behavior.lift_zoom_start, Some(1.0));
    }

    #[test]
    fn cel_exposes_model_and_uv_motion() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        assert!(!ns.notes.is_empty());
        assert!(ns.notes.iter().any(|slot| slot.model.is_some()));
        assert!(
            ns.note_layers
                .iter()
                .flat_map(|layers| layers.iter())
                .any(|slot| {
                    slot.uv_velocity[0].abs() > f32::EPSILON
                        || slot.uv_velocity[1].abs() > f32::EPSILON
                })
        );
    }

    #[test]
    fn untextured_model_loads() {
        init_asset_paths();
        let dir = temp_noteskin_root("untextured-model");
        let path = dir.join("piece.txt");
        fs::write(
            &path,
            r#"// MilkShape 3D ASCII
Frames: 1
Frame: 1
Meshes: 1
"piece" 0 -1
3
0 -1 -1 0 0 0 -1
0 1 -1 0 1 0 -1
0 0 1 0 0 1 -1
1
0 0 1
1
0 0 1 2 0 0 0 1
Materials: 0
Bones: 0
"#,
        )
        .unwrap();
        let slots = load_itg_model_slots(&path, &path, &path).unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].texture_key(), deadlib_assets::WHITE_TEXTURE_KEY);
        let mesh = slots[0].model.as_ref().unwrap();
        assert_eq!(mesh.vertices.len(), 3);
        assert_eq!(mesh.bounds, [-1.0, -1.0, 0.0, 1.0, 1.0, 0.0]);
    }

    #[test]
    fn shared_background_arrow_model_loads_with_texture_scroll() {
        init_asset_paths();
        let path = Path::new("assets/graphics/menu_bg_technique/arrow_model.txt");
        let slots =
            load_itg_model_slots(path, path, path).expect("technique arrow model should load");
        assert_eq!(slots.len(), 1, "expected one arrow model layer");
        let slot = &slots[0];
        assert!(
            slot.model.is_some(),
            "shared model slot should contain geometry"
        );
        assert_eq!(
            slot.texture_key(),
            crate::textures::model_texture_key("graphics/menu_bg_technique/arrow_tex.png")
        );
        assert!(
            slot.uv_velocity[1] < -0.9 && slot.uv_velocity[1] > -1.1,
            "expected AnimatedTexture TexVelocityY to carry through, got {:?}",
            slot.uv_velocity
        );
        assert_eq!(slot.uv_cycle_seconds, Some(10.0));
    }

    #[test]
    fn shared_background_arrow_model_uv_scroll_uses_animation_cycle() {
        init_asset_paths();
        let path = Path::new("assets/graphics/menu_bg_technique/arrow_model.txt");
        let slots =
            load_itg_model_slots(path, path, path).expect("technique arrow model should load");
        let slot = &slots[0];
        let uv_0 = slot.uv_for_frame_at(0, 0.0);
        let uv_5 = slot.uv_for_frame_at(0, 5.0);
        let uv_10 = slot.uv_for_frame_at(0, 10.0);
        assert!(
            (uv_5[1] - (uv_0[1] - 0.5)).abs() <= 1e-6 && (uv_5[3] - (uv_0[3] - 0.5)).abs() <= 1e-6,
            "expected half-cycle UV shift after 5 seconds, got {uv_0:?} -> {uv_5:?}"
        );
        assert!(
            (uv_10[1] - uv_0[1]).abs() <= 1e-6 && (uv_10[3] - uv_0[3]).abs() <= 1e-6,
            "expected UVs to wrap after one 10-second cycle, got {uv_0:?} -> {uv_10:?}"
        );
    }

    #[test]
    fn cel_model_tap_note_uses_multiple_material_layers() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let layers = ns
            .note_layers
            .first()
            .expect("cel should expose at least one tap note layer set");
        let model_layers = layers
            .iter()
            .filter(|slot| slot.model.is_some())
            .collect::<Vec<_>>();
        assert!(
            model_layers.len() >= 2,
            "expected cel tap note model to expose multiple material layers; got {}",
            model_layers.len()
        );
        assert!(
            model_layers.iter().all(|slot| {
                deadsync_noteskin::NoteskinSlot::fixed_model_draw(*slot).is_some()
            }),
            "cel tap models can retain their pose while their textures animate"
        );
        let textures = model_layers
            .iter()
            .map(|slot| slot.texture_key().to_string())
            .collect::<HashSet<_>>();
        assert!(
            textures.contains(&crate::textures::model_texture_key(
                "noteskins/dance/cel/textures/Tap Note parts (mipmaps).png")),
            "expected cel model tap note layers to resolve Tap Note parts texture; got {textures:?}"
        );
    }

    #[test]
    fn cel_model_tap_note_honors_nomove_material() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let layers = ns
            .note_layers
            .first()
            .expect("cel should expose at least one tap note layer set");
        let mut saw_model = false;
        let mut saw_moving = false;
        let mut saw_nomove = false;
        for layer in layers.iter().filter(|slot| slot.model.is_some()) {
            saw_model = true;
            let moving = layer.uv_velocity[0].abs() > f32::EPSILON
                || layer.uv_velocity[1].abs() > f32::EPSILON;
            if moving {
                saw_moving = true;
            } else {
                saw_nomove = true;
            }
        }
        assert!(
            saw_model,
            "expected at least one model-backed tap-note layer"
        );
        assert!(
            saw_moving,
            "expected at least one scrolling model material in cel tap note"
        );
        assert!(
            saw_nomove,
            "expected at least one nomove model material in cel tap note"
        );
    }

    #[test]
    fn default_exposes_multi_layer_tap_note() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        assert_eq!(ns.notes.len(), ns.note_layers.len());
        assert!(ns.note_layers.iter().any(|layers| layers.len() > 1));
        let q4_layers = ns
            .note_layers
            .first()
            .expect("default should expose 4th-note tap layers");
        assert_eq!(
            q4_layers.len(),
            5,
            "default tap note should have arrow + four circles"
        );
        let circle_layers = q4_layers
            .iter()
            .filter(|slot| slot.texture_key().to_ascii_lowercase().contains("_circle"))
            .count();
        assert_eq!(
            circle_layers, 4,
            "default tap note should keep four circle layers"
        );
    }

    #[test]
    fn default_exposes_lift_layers_for_each_quantization() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        assert_eq!(ns.lift_note_layers.len(), ns.note_layers.len());
        assert!(ns.lift_note_layers.iter().all(|layers| !layers.is_empty()));
    }

    #[test]
    fn lambda_tap_note_uses_source_size_hints() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "lambda")
            .expect("dance/lambda should load from assets/noteskins");
        let q4_layers = ns
            .note_layers
            .first()
            .expect("lambda should expose 4th-note tap layers");
        assert_eq!(
            q4_layers.len(),
            5,
            "lambda tap note should have arrow + four circles"
        );
        let arrow = q4_layers
            .first()
            .expect("lambda should expose primary arrow layer");
        assert_eq!(
            arrow.logical_size(),
            [64.0, 64.0],
            "lambda arrow logical size should use '(res 64x512)' source frame dimensions"
        );
        let circle = q4_layers
            .iter()
            .find(|slot| slot.texture_key().to_ascii_lowercase().contains("_circle"))
            .expect("lambda should expose circle layers");
        assert_eq!(
            circle.logical_size(),
            [16.0, 16.0],
            "lambda circle logical size should honor '(doubleres)' source dimensions"
        );
    }

    #[test]
    fn default_receptor_overlay_press_and_lift_behavior_is_parsed() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let behavior = ns.receptor_glow_behavior;

        assert!(
            (behavior.press_duration - 0.2).abs() <= 1e-6,
            "default press command duration should be 0.2s"
        );
        assert!(
            (behavior.press_alpha_start - 0.8).abs() <= 1e-6,
            "default press command should start overlay alpha at 0.8"
        );
        assert!(
            (behavior.press_alpha_end - 0.4).abs() <= 1e-6,
            "default press command should settle overlay alpha at 0.4 while held"
        );
        assert!(
            (behavior.duration - 0.2).abs() <= 1e-6,
            "default lift command duration should be 0.2s"
        );
        assert!(
            behavior.alpha_end.abs() <= 1e-6,
            "default lift command should fade overlay alpha to 0"
        );

        let (press_start_alpha, press_start_zoom) = behavior.sample_press(behavior.press_duration);
        let (press_end_alpha, press_end_zoom) = behavior.sample_press(0.0);
        assert!((press_start_alpha - behavior.press_alpha_start).abs() <= 1e-6);
        assert!((press_end_alpha - behavior.press_alpha_end).abs() <= 1e-6);
        assert!((press_start_zoom - behavior.press_zoom_start).abs() <= 1e-6);
        assert!((press_end_zoom - behavior.press_zoom_end).abs() <= 1e-6);

        let (lift_start_alpha, lift_start_zoom) = behavior.sample_lift(
            behavior.duration,
            behavior.press_alpha_end,
            behavior.press_zoom_end,
        );
        let (lift_end_alpha, lift_end_zoom) =
            behavior.sample_lift(0.0, behavior.press_alpha_end, behavior.press_zoom_end);
        assert!((lift_start_alpha - behavior.press_alpha_end).abs() <= 1e-6);
        assert!((lift_start_zoom - behavior.press_zoom_end).abs() <= 1e-6);
        assert!((lift_end_alpha - behavior.alpha_end).abs() <= 1e-6);
        assert!((lift_end_zoom - behavior.zoom_end).abs() <= 1e-6);
    }

    #[test]
    fn default_receptor_overlay_keeps_source_size_ratio() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");

        let receptor = ns
            .receptor_off
            .first()
            .expect("dance/default should resolve receptor sprite");
        let overlay = ns
            .receptor_glow
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("dance/default should resolve receptor overlay sprite");

        assert_eq!(
            receptor.logical_size(),
            [64.0, 64.0],
            "default receptor should use logical source-frame size"
        );
        assert_eq!(
            overlay.logical_size(),
            [74.0, 74.0],
            "default overlay should preserve larger source-frame size than receptor"
        );
    }

    #[test]
    fn howdy_receptor_none_command_keeps_init_zoom_static() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let (ns, root) =
            load_fixture_itg_skin(&style, "howdy", &["Down Tap Note.png", "Down Receptor.png"]);
        let receptor = ns
            .receptor_off
            .first()
            .expect("dance/howdy should resolve receptor sprite");
        assert!(
            (receptor.model_draw.zoom[0] - 0.8).abs() <= 1e-6,
            "howdy receptor InitCommand should set base zoom to 0.8"
        );

        let behavior = ns.receptor_step_behavior_for_col(0, None);
        assert_eq!(behavior.duration, 0.0);
        assert!(
            (behavior.sample_zoom(0.8) - 1.0).abs() <= 1e-6,
            "howdy constant-size NoneCommand should not start a shrink/return pulse"
        );

        clear_itg_runtime_caches();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn command_stack_receptor_none_command_drives_press_pulse() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let (ns, root) = load_fixture_itg_skin(
            &style,
            "command-stack",
            &["Down Tap Note.png", "Down Receptor.png"],
        );
        let behavior = ns.receptor_step_behavior_for_col(0, None);

        assert!((behavior.duration - 0.11).abs() <= 1e-6);
        assert!((behavior.sample_zoom(behavior.duration) - 0.75).abs() <= 1e-6);
        assert!((behavior.sample_zoom(0.0) - 1.0).abs() <= 1e-6);

        clear_itg_runtime_caches();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn reverse_guarded_receptor_follows_the_loading_sides_preferred_mods() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let (neutral, root) = load_fixture_itg_skin(
            &style,
            "reverse-guard",
            &[
                "Down Tap Note.png",
                "_staticbg_inner.png",
                "a.png",
                "_Down Receptor Go 4x1.png",
            ],
        );
        let data = noteskin_itg::load_noteskin_data(&root, "dance", "reverse-guard").unwrap();
        assert!(super::noteskin_compiler::uses_player("dance", &data).unwrap());
        // Only P2 prefers Reverse. Each side must see its own mods string.
        let preferred = ["1.5x, Split", "2x, Reverse"];
        let player = |is_p2| {
            super::load_player_skin(&style, &data, super::PlayerContext { is_p2, preferred })
                .unwrap()
        };
        for (label, skin, reverse) in [
            ("neutral", Arc::new(neutral), false),
            ("P1", player(false), false),
            ("P2", player(true), true),
        ] {
            // Without Reverse, IIDX turns the whole receptor so its lane
            // background and key beam extend down from the top receptors.
            let turn = if reverse { 0.0 } else { 180.0 };
            for col in 0..4 {
                let target = &skin.receptor_off[col];
                let beam = skin.receptor_glow[col].as_ref().unwrap();
                let lane = &skin.receptor_overlays[col][0].slot;
                assert!(target.texture_key().contains("Receptor Go"));
                assert!(beam.texture_key().ends_with("/a.png"));
                assert!(lane.texture_key().contains("_staticbg_inner"));
                for (name, slot, valign) in [
                    ("target", target, 0.5),
                    ("beam", beam, 1.0),
                    ("lane", lane, 1.0),
                ] {
                    let draw = slot.model_draw_at(0.0, 0.0);
                    assert_eq!(draw.rot[2], turn, "{label} {name} col {col}");
                    assert_eq!(draw.vert_align, valign, "{label} {name} col {col}");
                }
                // Press/Lift own the beam's alpha; Init's diffusealpha(0)
                // must not also hide the placed sprite.
                assert_eq!(beam.model_draw_at(0.0, 0.0).tint[3], 1.0);
            }
        }

        clear_itg_runtime_caches();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn devcel_receptor_hit_commands_do_not_use_none_zoom_pulse() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "devcel-2024")
            .expect("dance/devcel-2024 should load from assets/noteskins");
        let none = ns.receptor_step_behavior_for_col(0, None);
        let w1 = ns.receptor_step_behavior_for_col(0, Some("W1"));
        let w3 = ns.receptor_step_behavior_for_col(0, Some("W3"));

        assert!(none.duration > 0.0);
        assert!((none.sample_zoom(none.duration) - 0.75).abs() <= 1e-6);
        assert_eq!(w1.duration, 0.0);
        assert_eq!(w3.duration, 0.0);
        assert!(w1.interrupts);
        assert!(w3.interrupts);
        assert!((w1.sample_zoom(0.0) - 1.0).abs() <= 1e-6);
        assert!((w3.sample_zoom(0.0) - 1.0).abs() <= 1e-6);

        clear_itg_runtime_caches();
    }

    fn assert_devcel_roll_active_sequence(slot: &SpriteSlot, label: &str) {
        let SpriteSource::Animated {
            frame_count,
            frame_indices,
            frame_durations,
            ..
        } = slot.source.as_ref()
        else {
            panic!("{label} should be animated");
        };

        assert_eq!(*frame_count, 6, "{label} should keep every ITG state");
        assert_eq!(
            frame_indices.as_deref(),
            Some([0, 1, 2, 3, 2, 1].as_slice()),
            "{label} should preserve repeated texture frames"
        );
        let delays = frame_durations
            .as_deref()
            .unwrap_or_else(|| panic!("{label} should preserve state delays"));
        assert_eq!(delays, [0.44, 0.03, 0.03, 0.44, 0.03, 0.03]);
        assert!((delays.iter().sum::<f32>() - 1.0).abs() <= 1e-6);
        assert_eq!(slot.frame_index_from_phase(0.955), 4);
        assert_eq!(slot.uv_for_frame_at(2, 0.0), slot.uv_for_frame_at(4, 0.0));
        assert_eq!(slot.uv_for_frame_at(1, 0.0), slot.uv_for_frame_at(5, 0.0));
    }

    #[test]
    fn devcel_roll_active_preserves_repeated_frame_states() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "devcel-2024")
            .expect("dance/devcel-2024 should load from assets/noteskins");
        let body = ns
            .roll
            .body_active
            .as_ref()
            .expect("devcel roll body active should resolve");
        let bottom = ns
            .roll
            .bottomcap_active
            .as_ref()
            .expect("devcel roll bottomcap active should resolve");

        assert_devcel_roll_active_sequence(body, "devcel roll body active");
        assert_devcel_roll_active_sequence(bottom, "devcel roll bottomcap active");

        clear_itg_runtime_caches();
    }

    #[test]
    fn receptor_pulse_uses_actor_init_command_not_fallback_metric() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("receptor-init-command");
        let skin_dir = root.join("dance/steady");
        let common_dir = root.join("common/common");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::create_dir_all(&common_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n[ReceptorArrow]\nNoneCommand=\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}
skin.ButtonRedir = { Up = "Down", Down = "Down", Left = "Down", Right = "Down" }

function skin.Load()
    local button = skin.ButtonRedir[Var "Button"] or Var "Button"
    return LoadActor(NOTESKIN:GetPath(button, Var "Element"))
end

return skin
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("Down Receptor.lua"),
            r#"local t = Def.ActorFrame {
    Def.Sprite {
        Texture=NOTESKIN:GetPath("_down", "go receptor");
        Frame0000=0;
        Delay0000=0;
        NoneCommand=NOTESKIN:GetMetricA("ReceptorArrow", "NoneCommand");
    };
};
return t
"#,
        )
        .unwrap();
        fs::write(
            common_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n[ReceptorArrow]\nInitCommand=effectclock,'beat';diffuseramp;effectcolor1,color(\"0,0,0,1\");effectcolor2,color(\"1,1,1,1\");effecttiming,.5,0,.5,0\n",
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("_down go receptor.png"));

        let data = noteskin_itg::load_noteskin_data_cached(&root, "dance", "steady")
            .expect("steady test noteskin data should load");
        assert!(
            data.metrics
                .get("ReceptorArrow", "InitCommand")
                .is_some_and(|cmd| cmd.contains("diffuseramp")),
            "test skin should inherit a pulsing fallback metric"
        );

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns =
            load_itg(&root, "dance", "steady", &style).expect("steady test noteskin should load");
        let receptor = ns
            .receptor_off
            .first()
            .expect("steady test noteskin should resolve a receptor");
        assert_eq!(
            receptor.source.frame_count(),
            1,
            "Frame0000-only receptor actor should stay on a single frame"
        );
        for beat in [0.0, 0.25, 0.5, 0.75] {
            let color = ns.receptor_pulse.color_for_beat(beat);
            assert!(
                color.iter().all(|channel| (*channel - 1.0).abs() <= 1e-6),
                "receptor pulse should ignore fallback InitCommand at beat {beat}, got {color:?}"
            );
        }

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn loader_init_command_applies_to_resolved_receptor() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("loader-init-command");
        let skin_dir = root.join("dance/mirror");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=mirror\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}

function skin.Load()
    local button = Var "Button"
    local element = Var "Element"
    if element == "Receptor" and button == "Right" then
        local t = LoadActor(NOTESKIN:GetPath("Left", "Receptor"))
        t.InitCommand=function(self) self:SetTextureFiltering(false); self:y(1); self:zoomx(-1); end
        return t
    end
    if element == "Receptor" and button == "Left" then
        return LoadActor(NOTESKIN:GetPath("Left", "Receptor"))
    end
    return LoadActor(NOTESKIN:GetPath("Down", element))
end

return skin
"#,
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("Down Receptor.png"));
        write_noteskin_png(&skin_dir.join("Left Receptor.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns =
            load_itg(&root, "dance", "mirror", &style).expect("mirror test noteskin should load");
        let left = ns
            .receptor_off
            .first()
            .expect("left receptor should resolve");
        let right = ns
            .receptor_off
            .get(3)
            .expect("right receptor should resolve");

        assert!(!left.def.mirror_h);
        assert!(right.def.mirror_h);
        assert!((right.model_draw.pos[1] - 1.0).abs() <= f32::EPSILON);
        let uv = right.uv_for_frame_at(0, 0.0);
        assert!(
            uv[0] < uv[2],
            "mirroring stays as actor scale, not a reversed UV rect; got {uv:?}"
        );

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn cached_actor_effects_resolve_numeric_locals_and_preferences() {
        use deadsync_noteskin::{compiled, compiler};
        init_asset_paths();
        let root = temp_noteskin_root("effect-arguments");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load=function() return LoadActor(NOTESKIN:GetPath("Down", Var "Element")) end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Tap Note.lua"),
            r#"
local Scale = 100
return Def.Sprite {
    Texture=NOTESKIN:GetPath("Down", "Sheet");
    InitCommand=function(self)
        self:spin():effectmagnitude(0,0,math.random(0.75*Scale,0.75*Scale)/Scale)
            :effectoffset(PREFSMAN:GetPreference("GlobalOffsetSeconds"))
    end;
}
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Tap Lift.lua"),
            r#"
local Scale = 100
return LoadActor("Down Sheet.png") .. {
    InitCommand=function(self)
        self:pulse():effectmagnitude(math.random(0.75*Scale,0.75*Scale)/Scale,1,1)
    end;
}
"#,
        )
        .unwrap();
        write_noteskin_png(&root.join("Down Sheet.png"));
        write_noteskin_png(&root.join("Down Receptor.png"));
        let data = noteskin_itg::NoteskinData {
            name: "effect-arguments".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
            overrides: Vec::new(),
        };
        let bundle = compiler::compile_data("dance", &data, "test", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let skin = super::load_itg_sprite_noteskin_parts_compiled(
            &data,
            &Style {
                num_cols: 4,
                num_players: 1,
            },
            &bundle.loader,
            &bundle.actors,
            None,
        )
        .unwrap();
        let effect = skin.notes[0].model_effect;
        assert_eq!(effect.magnitude, [0.0, 0.0, 0.75]);
        assert_eq!(
            effect.offset,
            deadsync_config::runtime::get().global_offset_seconds
        );
        assert_eq!(
            skin.lift_note_layers[0][0].model_effect.magnitude,
            [0.75, 1.0, 1.0]
        );
        assert!(
            bundle
                .actors
                .files
                .iter()
                .any(|file| file.decl.sprites.iter().any(|s| s
                    .commands
                    .values()
                    .any(|command| command.contains("math.random"))))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn receptor_intro_keeps_loader_transform_and_static_mirror() {
        init_asset_paths();
        let root = temp_noteskin_root("receptor-transform");
        let texture = root.join("target.png");
        write_noteskin_png(&texture);
        let mut slot = super::itg_slot_from_path(&texture).unwrap();
        super::noteskin_script::itg_apply_parent_command(
            &mut slot.def,
            &mut slot.model_draw,
            "y,2;zoom,0.5;diffusealpha,0.5",
        );
        super::itg_apply_receptor_init(
            &mut slot,
            "zoom,0.8;zoomx,-0.8;diffusealpha,0;sleep,1;linear,2;diffusealpha,1",
        );
        assert!(slot.def.mirror_h);
        assert!(!slot.def.mirror_v);
        for (time, alpha) in [(0.0, 0.0), (2.0, 0.25), (3.0, 0.5)] {
            let draw = slot.model_draw_at(time, 0.0);
            assert_eq!(draw.pos, [0.0, 2.0, 0.0]);
            assert_eq!(draw.zoom, [0.4; 3]);
            assert_eq!(draw.tint[3], alpha);
        }
        let command =
            "diffuseramp;effectclock,beat;effectcolor1,0.25,0.25,0.25,1;effectcolor2,1,1,1,1";
        let mut slot = super::itg_slot_from_path(&texture).unwrap();
        super::itg_apply_receptor_init(&mut slot, command);
        let pulse = deadsync_noteskin::receptor::receptor_pulse_from_script(command);
        for beat in [0.0, 0.25, 0.5, 0.75] {
            let color = pulse.color_for_beat(beat);
            assert_eq!(slot.model_draw_at(0.0, beat).tint[0] * color[0], color[0]);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn receptor_intro_preserves_layers_timing_and_frame_rotation() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("receptor-intro");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    return LoadActor(NOTESKIN:GetPath(Var "Button", Var "Element"))
end }
"#,
        )
        .unwrap();
        for (button, rotation, delay) in [
            ("Left", 90, 0.75),
            ("Down", 0, 1.0),
            ("Up", 180, 1.25),
            ("Right", -90, 1.5),
        ] {
            fs::write(
                root.join(format!("{button} Receptor.lua")),
                format!(
                    r#"
return Def.ActorFrame {{
    InitCommand=function(self) self:rotationz({rotation}) end,
    Def.Sprite {{
        Texture=NOTESKIN:GetPath("Down", "Target"),
        InitCommand=function(self)
            self:diffusealpha(0):sleep({delay}):linear(1.5):diffusealpha(1)
        end,
        NoneCommand=cmd(finishtweening;zoom,1.15;linear,0.12;zoom,1)
    }},
    Def.Sprite {{
        Texture=NOTESKIN:GetPath("Down", "Idle"),
        InitCommand=cmd(diffusealpha,0;sleep,1;smooth,8;diffusealpha,1;thump;effectclock,'beat'),
        NoneCommand=cmd(finishtweening;zoom,1.15;linear,0.12;zoom,1)
    }},
    Def.Sprite {{
        Texture=NOTESKIN:GetPath("Down", "Press"),
        InitCommand=cmd(diffusealpha,0;blend,'BlendMode_Add'),
        PressCommand=cmd(stoptweening;diffusealpha,0.6),
        LiftCommand=cmd(stoptweening;diffusealpha,0)
    }}
}}
"#
                ),
            )
            .unwrap();
            write_noteskin_png(&root.join(format!("{button} Tap Note.png")));
        }
        for element in ["Target", "Idle", "Press"] {
            write_noteskin_png(&root.join(format!("Down {element}.png")));
        }
        let data = noteskin_itg::NoteskinData {
            name: "receptor-intro".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
            overrides: Vec::new(),
        };
        let bundle = compiler::compile_data("dance", &data, "test", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        for parts in [None, Some(SkinParts::default().with(SkinPart::Receptors))] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &Style {
                    num_cols: 4,
                    num_players: 1,
                },
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            assert_eq!(skin.receptor_idle_glow, ReceptorIdleGlow::ActorEffect);
            assert_eq!(skin.receptor_glow_behavior.press_alpha_start, 0.6);
            for (col, rotation, delay) in
                [(0, 90, 0.75), (1, 0, 1.0), (2, 180, 1.25), (3, -90, 1.5)]
            {
                let base = &skin.receptor_off[col];
                let idle = skin.receptor_idle_glow_layers[col].as_ref().unwrap();
                let press = skin.receptor_glow[col].as_ref().unwrap();
                for (slot, texture) in [(base, "Target"), (idle, "Idle"), (press, "Press")] {
                    assert!(slot.texture_key().ends_with(&format!("Down {texture}.png")));
                    assert_eq!(slot.def.rotation_deg, rotation);
                    // Texture-down is (0,-1) in the renderer's y-up space.
                    // ITG +90 must turn that tip left, and -90 right.
                    let [sin, cos] = slot.base_rot_sin_cos();
                    let expected = [[-1.0, 0.0], [0.0, -1.0], [0.0, 1.0], [1.0, 0.0]][col];
                    for (actual, expected) in [sin, -cos].into_iter().zip(expected) {
                        assert!((actual - expected).abs() < 1e-6);
                    }
                }
                for (time, alpha) in [
                    (0.0, 0.0),
                    (delay, 0.0),
                    (delay + 0.75, 0.5),
                    (delay + 1.5, 1.0),
                    (20.0, 1.0),
                ] {
                    let draw = base.model_draw_at(time, 0.0);
                    assert!(
                        (draw.tint[3] - alpha).abs() < 1e-5,
                        "column {col} at {time}: {draw:?}"
                    );
                    assert_eq!(
                        draw.zoom, [1.0; 3],
                        "NoneCommand is an input event, not an intro"
                    );
                }
                // Actor:smooth is Bezier [0,0,1,1]; thump peaks on the beat
                // and settles to unit scale for the last quarter of each beat.
                for (time, alpha) in [
                    (0.0, 0.0),
                    (1.0, 0.0),
                    (3.0, 0.15625),
                    (5.0, 0.5),
                    (7.0, 0.84375),
                    (9.0, 1.0),
                ] {
                    let draw = idle.model_draw_at(time, 0.0);
                    assert!((draw.tint[3] - alpha).abs() < 1e-5);
                    assert_eq!(draw.zoom, [1.125; 3]);
                }
                assert_eq!(idle.model_draw_at(10.0, 0.875).zoom, [1.0; 3]);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn receptor_aliases_keep_all_layers_and_column_rotations() {
        use deadsync_noteskin::{
            compiled, compiler,
            runtime::{SkinPart, SkinParts},
        };
        init_asset_paths();
        let root = temp_noteskin_root("layered-receptor");
        fs::write(
            root.join("NoteSkin.lua"),
            r#"
return { Load = function()
    local element = Var "Element"
    local actor = LoadActor(NOTESKIN:GetPath("Down", element))
    actor.BaseRotationZ = ({Left=90, Down=0, Up=180, Right=-90})[Var "Button"]
    return actor
end }
"#,
        )
        .unwrap();
        fs::write(
            root.join("Down Receptor.lua"),
            r#"
local Button = "Down"
local Sheet = "ReceptorSheet"
return Def.ActorFrame {
    Def.Sprite {
        Texture=NOTESKIN:GetPath(Button, Sheet);
        Frame0000=0;
        InitCommand=cmd(diffusealpha,1);
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath(Button, Sheet);
        Frame0000=1;
        InitCommand=function(self)
            self:effectclock("beat"):diffuseramp()
                :effectcolor1(1,1,1,1):effectcolor2(1,1,1,0)
                :effecttiming(0.0625, 0, 0.0625, 0.125, 0.75)
        end;
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath(Button, Sheet);
        Frame0000=2;
        InitCommand=cmd(diffusealpha,0);
        PressCommand=cmd(diffusealpha,0.75);
        LiftCommand=cmd(diffusealpha,0);
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath(Button, 'ReceptorAdd');
        Frames=Sprite.LinearFrames(2,1);
        Delay0000=0.25;
        Delay0001=0.75;
        InitCommand=cmd(blend,'BlendMode_Add';diffusealpha,0.25);
        ReverseOnCommand=cmd(baserotationz,180);
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath(Button, 'ReceptorAdd');
        Frame0000=1;
        InitCommand=cmd(diffusealpha,0.5);
    };
}
"#,
        )
        .unwrap();
        for (name, width) in [
            ("Down ReceptorSheet 3x1.png", 192),
            ("Down ReceptorAdd 2x1.png", 128),
        ] {
            image::RgbaImage::from_pixel(width, 64, image::Rgba([255; 4]))
                .save(root.join(name))
                .unwrap();
        }
        write_noteskin_png(&root.join("Down Tap Note.png"));
        let data = noteskin_itg::NoteskinData {
            overrides: Vec::new(),
            name: "layered-receptor".into(),
            metrics: noteskin_itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let bundle = compiler::compile_data("dance", &data, "test", "").unwrap();
        let cache = root.join("compiled.bin");
        compiled::save_compiled_bundle(&cache, &bundle).unwrap();
        let bundle = compiled::load_compiled_bundle(&cache).unwrap();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        for parts in [None, Some(SkinParts::default().with(SkinPart::Receptors))] {
            let skin = super::load_itg_sprite_noteskin_parts_compiled(
                &data,
                &style,
                &bundle.loader,
                &bundle.actors,
                parts,
            )
            .unwrap();
            assert_eq!(skin.receptor_idle_glow, ReceptorIdleGlow::ActorEffect);
            assert_eq!(skin.receptor_glow_behavior.press_alpha_start, 0.75);
            for (col, rotation) in [90, 0, 180, -90].into_iter().enumerate() {
                for (frame, slot) in [
                    (0, &skin.receptor_off[col]),
                    (1, skin.receptor_idle_glow_layers[col].as_ref().unwrap()),
                    (2, skin.receptor_glow[col].as_ref().unwrap()),
                ] {
                    assert!(slot.texture_key().ends_with("Down ReceptorSheet 3x1.png"));
                    assert_eq!(slot.def.src, [frame * 64, 0]);
                    assert_eq!(slot.def.rotation_deg, rotation);
                }
                let idle = skin.receptor_idle_glow_layers[col].as_ref().unwrap();
                // ITG Actor::PreDraw ramps color2 -> color1, then holds at
                // full before zero; effecttiming's fourth argument is hold-zero.
                for (beat, alpha) in [(0.0, 0.0), (0.1, 0.8), (0.5, 1.0), (0.9, 0.0)] {
                    assert!((idle.model_draw_at(0.0, beat).tint[3] - alpha).abs() < 1e-5);
                }
                let overlays = &skin.receptor_overlays[col];
                assert_eq!(overlays.len(), 2);
                let slot = &overlays[0].slot;
                assert_eq!(slot.def.rotation_deg, rotation);
                assert_eq!(slot.model_draw.tint[3], 0.25);
                assert!(slot.model_draw.blend_add);
                assert_eq!(slot.frame_index(0.1, 0.1), 0);
                assert_eq!(slot.frame_index(0.4, 0.4), 1);
                assert_eq!(overlays[0].reverse.state(true).base_rotation_z(), 180.0);
                assert_eq!(overlays[1].slot.model_draw.tint[3], 0.5);
                assert!(!overlays[1].slot.model_draw.blend_add);
            }
            let mut textures = Vec::new();
            skin.for_each_slot(|slot| textures.push(slot.texture_key().to_owned()));
            assert!(
                textures
                    .iter()
                    .any(|key| key.ends_with("Down ReceptorAdd 2x1.png"))
            );
            let mut copied = skin.clone();
            copied.receptor_overlays.clear();
            copied.apply_part(&skin, SkinPart::Receptors);
            assert_eq!(copied.receptor_overlays.len(), 4);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loader_base_rotation_y_mirrors_receptor() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("loader-base-rotation-y");
        let skin_dir = root.join("dance/mirror-y");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=mirror-y\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}

function skin.Load()
    local button = Var "Button"
    local element = Var "Element"
    if element == "Receptor" then
        local t = LoadActor(NOTESKIN:GetPath("Left", "Receptor"))
        t.BaseRotationY = button == "Right" and 180 or 0
        return t
    end
    return LoadActor(NOTESKIN:GetPath("Down", element))
end

return skin
"#,
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("Down Receptor.png"));
        write_noteskin_png(&skin_dir.join("Left Receptor.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg(&root, "dance", "mirror-y", &style)
            .expect("BaseRotationY test noteskin should load");

        assert!(!ns.receptor_off[0].def.mirror_h);
        assert!(ns.receptor_off[3].def.mirror_h);

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn explosion_children_keep_per_button_rotation() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("explosion-child-rotation");
        let skin_dir = root.join("dance/ghostrot");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=ghostrot\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}
skin.ButtonRedir = { Up = "Down", Down = "Down", Left = "Down", Right = "Down" }
skin.PartsToRotate = { ["Tap Explosion Dim W1"] = true, ["Hold Explosion"] = true }
skin.Rotate = { Up = 180, Down = 0, Left = 90, Right = -90 }

function skin.Load()
    local button = Var "Button"
    local element = Var "Element"
    local load_button = skin.ButtonRedir[button] or button
    local path = element == "Explosion" and NOTESKIN:GetPath("", "Fallback Explosion") or NOTESKIN:GetPath(load_button, element)
    local t = LoadActor(path)
    if skin.PartsToRotate[element] then
        t.BaseRotationZ = skin.Rotate[button]
    end
    return t
end

return skin
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("Fallback Explosion.lua"),
            r#"return Def.ActorFrame {
    NOTESKIN:LoadActor(Var "Button", "Tap Explosion Dim W1") .. {
        InitCommand=cmd(diffusealpha,0);
        W1Command=cmd(diffusealpha,1);
        JudgmentCommand=cmd(finishtweening);
        DimCommand=cmd(visible,true);
    };
    NOTESKIN:LoadActor(Var "Button", "Hold Explosion") .. {
        InitCommand=cmd(diffusealpha,0);
        HoldingOnCommand=cmd(diffusealpha,1);
    };
    NOTESKIN:LoadActor(Var "Button", "Hold Explosion") .. {
        InitCommand=cmd(diffusealpha,0);
        RollOnCommand=cmd(diffusealpha,1);
    };
}"#,
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("Down Receptor.png"));
        write_noteskin_png(&skin_dir.join("Down Tap Explosion Dim W1.png"));
        write_noteskin_png(&skin_dir.join("Down Hold Explosion.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg(&root, "dance", "ghostrot", &style).expect("test noteskin should load");
        let rotations = (0..4)
            .map(|col| {
                ns.tap_explosion_for_col(col, "W1")
                    .expect("W1 explosion should resolve for each column")
                    .slot
                    .def
                    .rotation_deg
            })
            .collect::<Vec<_>>();
        assert_eq!(rotations, vec![90, 0, 180, -90]);
        let hold_rotations = (0..4)
            .map(|col| {
                ns.hold_visuals_for_col(col, false)
                    .explosion
                    .as_ref()
                    .expect("hold explosion should resolve for each column")
                    .def
                    .rotation_deg
            })
            .collect::<Vec<_>>();
        assert_eq!(hold_rotations, vec![90, 0, 180, -90]);
        let roll_rotations = (0..4)
            .map(|col| {
                ns.hold_visuals_for_col(col, true)
                    .explosion
                    .as_ref()
                    .expect("roll explosion should resolve for each column")
                    .def
                    .rotation_deg
            })
            .collect::<Vec<_>>();
        assert_eq!(roll_rotations, vec![90, 0, 180, -90]);

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn child_flash_hold_emitter_does_not_fall_back_to_static_explosion() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("hold-child-flash-emitter");
        let skin_dir = root.join("dance/flashhold");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=flashhold\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}
skin.ButtonRedir = { Up = "Down", Down = "Down", Left = "Down", Right = "Down" }

function skin.Load()
    local button = skin.ButtonRedir[Var "Button"] or Var "Button"
    local element = Var "Element"
    local path = element == "Explosion" and NOTESKIN:GetPath("", "Fallback Explosion") or NOTESKIN:GetPath(button, element)
    return LoadActor(path)
end

return skin
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("Fallback Explosion.lua"),
r#"local holdflash = NOTESKIN:LoadActor(Var "Button", "Flash Dim") .. {
    InitCommand=function(self) self:blend(Blend.Add):diffuse(0,0,0,0) end;
    FlashCommand=function(self) self:diffuse(1,1,1,1):linear(0.05):diffuse(1,1,1,0) end;
}

return Def.ActorFrame {
    Def.ActorFrame {
        HoldingOnCommand=function(self) self.emitting=true; self:finishtweening():playcommand("Emit") end;
        HoldingOffCommand=function(self) self.emitting=false end;
        RollOnCommand=function(self) self.emitting=true; self:finishtweening():playcommand("Emit") end;
        RollOffCommand=function(self) self.emitting=false end;
        EmitCommand=function(self) self:queuecommand("Emit") end;
        holdflash;
    };
}"#,
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("Down Receptor.png"));
        write_noteskin_png(&skin_dir.join("Down Flash Dim.png"));
        write_noteskin_png(&skin_dir.join("Down Hold Explosion.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg(&root, "dance", "flashhold", &style).expect("test noteskin should load");
        for col in 0..4 {
            assert!(
                ns.hold_visuals_for_col(col, false).explosion.is_none(),
                "hold column {col} should not use a static fallback for child FlashCommand emitters"
            );
            assert!(
                ns.hold_visuals_for_col(col, true).explosion.is_none(),
                "roll column {col} should not use a static fallback for child FlashCommand emitters"
            );
        }

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn receptor_reverse_commands_are_kept_per_layer() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("receptor-reverse-command");
        let skin_dir = root.join("dance/revbar");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=revbar\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}
skin.ButtonRedir = { Up = "Down", Down = "Down", Left = "Down", Right = "Down" }

function skin.Load()
    local button = skin.ButtonRedir[Var "Button"] or Var "Button"
    return LoadActor(NOTESKIN:GetPath(button, Var "Element"))
end

return skin
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("Down Receptor.lua"),
            r#"local t = Def.ActorFrame {
    Def.Sprite {
        Texture=NOTESKIN:GetPath("_down", "go receptor");
        Frame0000=0;
        Delay0000=0;
        ReverseOnCommand=function(self)
            self:baserotationz(180)
        end;
        ReverseOffCommand=function(self)
            self:baserotationz(0)
        end;
    };
    Def.Sprite {
        Texture=NOTESKIN:GetPath("_down", "tap flash");
        Frame0000=0;
        Delay0000=1;
        ReverseOnCommand=function(self)
            self:baserotationz(180):vertalign("bottom")
        end;
        ReverseOffCommand=function(self)
            self:baserotationz(0):vertalign("top")
        end;
    };
};
return t
"#,
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("_down go receptor.png"));
        write_noteskin_png(&skin_dir.join("_down tap flash.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns =
            load_itg(&root, "dance", "revbar", &style).expect("revbar test noteskin should load");
        let off = ns
            .receptor_off_reverse
            .first()
            .copied()
            .expect("revbar should keep receptor reverse commands");
        assert_eq!(off.state(false).base_rotation_z, Some(0.0));
        assert_eq!(off.state(true).base_rotation_z, Some(180.0));

        let glow = ns
            .receptor_glow_reverse
            .first()
            .copied()
            .expect("revbar should keep receptor glow reverse commands");
        assert_eq!(glow.state(false).base_rotation_z, Some(0.0));
        assert_eq!(glow.state(false).vert_align, Some(0.0));
        assert_eq!(glow.state(true).base_rotation_z, Some(180.0));
        assert_eq!(glow.state(true).vert_align, Some(1.0));

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn default_and_cel_parse_notedisplay_flags() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let default_ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        assert!(
            default_ns
                .note_display_metrics
                .draw_hold_head_for_taps_on_same_row
        );
        assert!(
            default_ns
                .note_display_metrics
                .draw_roll_head_for_taps_on_same_row
        );
        assert!(
            default_ns
                .note_display_metrics
                .tap_hold_roll_on_row_means_hold
        );
        assert!(
            default_ns
                .note_display_metrics
                .flip_head_and_tail_when_reverse
        );
        assert!(default_ns.note_display_metrics.flip_hold_body_when_reverse);

        let cel_ns =
            load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        assert!(
            !cel_ns
                .note_display_metrics
                .draw_hold_head_for_taps_on_same_row
        );
        assert!(
            !cel_ns
                .note_display_metrics
                .draw_roll_head_for_taps_on_same_row
        );
        assert!(cel_ns.note_display_metrics.flip_head_and_tail_when_reverse);
        assert!(cel_ns.note_display_metrics.flip_hold_body_when_reverse);
        assert!(cel_ns.note_display_metrics.top_hold_anchor_when_reverse);
    }

    #[test]
    fn ddr_note_and_cel_keep_distinct_reverse_hold_flags() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ddr_note_ns = load_itg_skin(&style, "ddr-note")
            .expect("dance/ddr-note should load from assets/noteskins");
        assert!(
            !ddr_note_ns
                .note_display_metrics
                .flip_head_and_tail_when_reverse
        );
        assert!(!ddr_note_ns.note_display_metrics.flip_hold_body_when_reverse);
        assert!(
            !ddr_note_ns
                .note_display_metrics
                .top_hold_anchor_when_reverse
        );

        let cel_ns =
            load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        assert!(cel_ns.note_display_metrics.flip_head_and_tail_when_reverse);
        assert!(cel_ns.note_display_metrics.flip_hold_body_when_reverse);
        assert!(cel_ns.note_display_metrics.top_hold_anchor_when_reverse);
    }

    #[test]
    fn default_and_cel_parse_note_color_translation_metrics() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let default_ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let default_tap =
            default_ns.note_display_metrics.part_texture_translate(NoteAnimPart::Tap);
        assert_eq!(default_tap.note_color_count, 8);
        assert_eq!(default_tap.note_color_type, NoteColorType::Denominator);
        assert!((default_tap.note_color_spacing[1] - 0.125).abs() <= 1e-6);
        let default_tap_8th = default_ns.part_uv_translation(NoteAnimPart::Tap, 0.5, false);
        assert!(default_tap_8th[0].abs() <= f32::EPSILON);
        assert!((default_tap_8th[1] - 0.125).abs() <= 1e-6);

        let cel_ns =
            load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let cel_roll_head =
            cel_ns.note_display_metrics.part_texture_translate(NoteAnimPart::RollHead);
        assert_eq!(cel_roll_head.note_color_count, 8);
        assert_eq!(cel_roll_head.note_color_type, NoteColorType::Denominator);
        assert!((cel_roll_head.note_color_spacing[0] - 0.03125).abs() <= 1e-6);
        let cel_roll_head_8th = cel_ns.part_uv_translation(NoteAnimPart::RollHead, 0.5, false);
        assert!((cel_roll_head_8th[0] - 0.03125).abs() <= 1e-6);
        assert!(cel_roll_head_8th[1].abs() <= f32::EPSILON);
    }

    #[test]
    fn default_and_cel_resolve_hold_topcaps() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let default_ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let default_visuals = default_ns.hold_visuals_for_col(0, false);
        assert!(
            default_visuals.topcap_inactive.is_none() && default_visuals.topcap_active.is_none(),
            "dance/default should honor ret.Blank and keep hold topcap visuals unresolved"
        );
        assert!(
            default_visuals.bottomcap_inactive.is_some()
                || default_visuals.bottomcap_active.is_some(),
            "dance/default should resolve hold bottomcap visuals"
        );

        let cel_ns =
            load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let cel_visuals = cel_ns.hold_visuals_for_col(0, false);
        assert!(
            cel_visuals.topcap_inactive.is_none() && cel_visuals.topcap_active.is_none(),
            "dance/cel should honor ret.Blank and keep hold topcap visuals unresolved"
        );
        assert!(
            cel_visuals.bottomcap_inactive.is_some() || cel_visuals.bottomcap_active.is_some(),
            "dance/cel should still resolve hold bottomcap visuals"
        );
    }

    #[test]
    fn default_does_not_bake_quantization_uv_shift_into_slots() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let q4 = ns
            .note_layers
            .first()
            .and_then(|layers| layers.first())
            .expect("default should expose first 4th-note layer");
        let q8 = ns
            .note_layers
            .get(1)
            .and_then(|layers| layers.first())
            .expect("default should expose first 8th-note layer");
        assert_eq!(q4.def.src, q8.def.src);
        assert!(
            (q4.uv_offset[0] - q8.uv_offset[0]).abs() <= f32::EPSILON
                && (q4.uv_offset[1] - q8.uv_offset[1]).abs() <= f32::EPSILON
        );
    }

    #[test]
    fn ddr_vivid_parses_hold_body_offsets() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-vivid")
            .expect("dance/ddr-vivid should load from assets/noteskins");
        assert!(
            (ns.note_display_metrics
                .start_drawing_hold_body_offset_from_head
                - 0.0)
                .abs()
                <= f32::EPSILON
        );
        assert!(
            (ns.note_display_metrics
                .stop_drawing_hold_body_offset_from_tail
                + 32.0)
                .abs()
                <= 1e-6
        );
        assert!((ns.note_display_metrics.hold_let_go_gray_percent - 0.33).abs() <= 1e-6);
        assert!(
            (ns.note_display_metrics.part_animation(NoteAnimPart::HoldBody).length - 4.0)
                .abs()
                <= 1e-6
        );
        // ITG NoteDisplay uses NotePart_HoldBody for both holds and rolls.
        assert!(
            (ns.note_display_metrics.part_animation(NoteAnimPart::RollBody).length - 4.0)
                .abs()
                <= 1e-6
        );
        assert!(
            !ns.note_display_metrics.part_animation(NoteAnimPart::HoldBody).vivid
                && !ns.note_display_metrics.part_animation(NoteAnimPart::RollBody).vivid
        );
    }

    #[test]
    fn vivid_zero_spacing_keeps_model_uv_offsets_across_quants() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns =
            load_itg_skin(&style, "vivid").expect("dance/vivid should load from assets/noteskins");
        let q4 = ns
            .note_layers
            .first()
            .and_then(|layers| layers.iter().find(|slot| slot.model.is_some()))
            .expect("vivid should expose model-backed tap note layer for 4th notes");
        let q8 = ns
            .note_layers
            .get(1)
            .and_then(|layers| layers.iter().find(|slot| slot.model.is_some()))
            .expect("vivid should expose model-backed tap note layer for 8th notes");
        assert!(
            (q4.uv_offset[0] - q8.uv_offset[0]).abs() <= f32::EPSILON,
            "vivid should not force note-color X offset when spacing metrics are zero"
        );
        assert!(
            (q4.uv_offset[1] - q8.uv_offset[1]).abs() <= f32::EPSILON,
            "vivid should not force note-color Y offset when spacing metrics are zero"
        );
    }

    #[test]
    fn vivid_tap_note_honors_vertex_tex_matrix_scale_flags() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns =
            load_itg_skin(&style, "vivid").expect("dance/vivid should load from assets/noteskins");
        let layers = ns
            .note_layers
            .first()
            .expect("vivid should expose at least one tap note layer set");
        let mut saw_static_uv_vertex = false;
        let mut saw_scrolling_uv_vertex = false;
        for layer in layers.iter().filter_map(|slot| slot.model.as_ref()) {
            for vertex in layer.vertices.iter() {
                let sx = vertex.tex_matrix_scale[0];
                let sy = vertex.tex_matrix_scale[1];
                if sx < 0.5 || sy < 0.5 {
                    saw_static_uv_vertex = true;
                } else {
                    saw_scrolling_uv_vertex = true;
                }
            }
        }
        assert!(
            saw_static_uv_vertex,
            "vivid tap note should include vertices that ignore texture-matrix scroll"
        );
        assert!(
            saw_scrolling_uv_vertex,
            "vivid tap note should include vertices that follow texture-matrix scroll"
        );
    }

    #[test]
    fn ddr_note_receptor_uses_beat_clock_with_mixed_delays() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-note")
            .expect("dance/ddr-note should load from assets/noteskins");
        let slot = ns
            .receptor_off
            .first()
            .expect("ddr-note should define receptor_off for first column");
        let SpriteSource::Animated {
            rate,
            frame_durations,
            ..
        } = slot.source.as_ref()
        else {
            panic!("ddr-note receptor should resolve to animated sprite");
        };
        assert!(
            matches!(rate, AnimationRate::FramesPerBeat(_)),
            "ddr-note receptor expected beat clock animation, got {rate:?}"
        );
        let delays = frame_durations
            .as_ref()
            .expect("ddr-note receptor should preserve per-frame delays");
        assert!(
            delays.len() >= 2,
            "expected at least 2 receptor delays, got {delays:?}"
        );
        assert!(
            (delays[0] - 0.2).abs() < 0.01,
            "expected first frame delay near 0.2 beat, got {}",
            delays[0]
        );
        assert!(
            (delays[1] - 0.8).abs() < 0.01,
            "expected second frame delay near 0.8 beat, got {}",
            delays[1]
        );
        assert_eq!(slot.frame_index(0.0, 0.00), 0);
        assert_eq!(slot.frame_index(0.0, 0.19), 0);
        assert_eq!(slot.frame_index(0.0, 0.25), 1);
        assert_eq!(slot.frame_index(0.0, 0.95), 1);
        assert_eq!(slot.frame_index(0.0, 1.05), 0);
    }

    #[test]
    fn ddr_note_receptor_phase_index_uses_weighted_delays() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-note")
            .expect("dance/ddr-note should load from assets/noteskins");
        let slot = ns
            .receptor_off
            .first()
            .expect("ddr-note should define receptor_off for first column");
        assert_eq!(slot.frame_index_from_phase(0.00), 0);
        assert_eq!(slot.frame_index_from_phase(0.19), 0);
        assert_eq!(slot.frame_index_from_phase(0.20), 1);
        assert_eq!(slot.frame_index_from_phase(0.95), 1);
        assert_eq!(slot.frame_index_from_phase(1.05), 0);
        assert_eq!(slot.frame_index_from_phase(-0.05), 1);
    }

    #[test]
    fn ddr_note_hold_body_and_cap_use_per_column_assets() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-note")
            .expect("dance/ddr-note should load from assets/noteskins");

        let expected = [
            ("left hold body inactive", "left hold bottomcap inactive"),
            ("down hold body inactive", "down hold bottomcap inactive"),
            ("up hold body inactive", "up hold bottomcap inactive"),
            ("right hold body inactive", "right hold bottomcap inactive"),
        ];

        for (col, (want_body, want_cap)) in expected.into_iter().enumerate() {
            let visuals = ns.hold_visuals_for_col(col, false);
            let body = visuals
                .body_inactive
                .as_ref()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .expect("ddr-note should provide hold body inactive per column");
            let cap = visuals
                .bottomcap_inactive
                .as_ref()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .expect("ddr-note should provide hold bottomcap inactive per column");
            assert!(
                body.contains(want_body),
                "column {col} expected body containing '{want_body}', got '{body}'"
            );
            assert!(
                cap.contains(want_cap),
                "column {col} expected cap containing '{want_cap}', got '{cap}'"
            );
        }
    }

    #[test]
    fn ddr_note_hold_head_uses_down_hold_head_sheet() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-note")
            .expect("dance/ddr-note should load from assets/noteskins");

        for col in 0..style.num_cols {
            let visuals = ns.hold_visuals_for_col(col, false);
            let inactive = visuals
                .head_inactive
                .as_ref()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .expect("ddr-note should provide hold head inactive");
            let active = visuals
                .head_active
                .as_ref()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .expect("ddr-note should provide hold head active");
            assert!(
                inactive.contains("down hold head inactive"),
                "column {col} expected Down hold head inactive sheet, got '{inactive}'"
            );
            assert!(
                active.contains("down hold head active"),
                "column {col} expected Down hold head active sheet, got '{active}'"
            );
        }
    }

    #[test]
    fn multi_layer_hold_heads_keep_model_layers() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("multi-layer-hold-head");
        let skin_dir = root.join("dance/multilayer");
        fs::create_dir_all(skin_dir.join("textures")).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=multilayer\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local ret = ... or {}
ret.Redir = function(sButton, sElement)
    return "Down", sElement
end
ret.Load = function()
    local button, element = ret.Redir(Var "Button", Var "Element")
    return LoadActor(NOTESKIN:GetPath(button, element))
end
return ret
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("Down Tap Note.lua"),
            r#"return Def.Model {
    Meshes=NOTESKIN:GetPath('_down','tap note model');
    Materials=NOTESKIN:GetPath('_down','tap note model');
    Bones=NOTESKIN:GetPath('_down','tap note model');
};
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("Down Hold Head Inactive.lua"),
            r#"return Def.Model {
    Meshes=NOTESKIN:GetPath('_down','tap note model');
    Materials=NOTESKIN:GetPath('_down','tap note model');
    Bones=NOTESKIN:GetPath('_down','tap note model');
};
"#,
        )
        .unwrap();
        fs::write(
            skin_dir.join("_down tap note model.txt"),
            r#"MilkShape 3D ASCII
Meshes: 2
"fill" 0 0
3
0 -1.0 -1.0 0.0 0.0 0.0 -1
0 1.0 -1.0 0.0 1.0 0.0 -1
0 0.0 1.0 0.0 0.0 1.0 -1
0
1
0 0 1 2 0 0 0 1
"frame" 0 1
3
0 -1.0 -1.0 0.0 0.0 0.0 -1
0 1.0 -1.0 0.0 1.0 0.0 -1
0 0.0 1.0 0.0 0.0 1.0 -1
0
1
0 0 1 2 0 0 0 1
Materials: 2
"fill_mat"
0.0 0.0 0.0 1.0
1.0 1.0 1.0 1.0
0.0 0.0 0.0 1.0
0.0 0.0 0.0 1.0
0.0
1.0
"textures/fill.png"
""
"frame_mat"
0.0 0.0 0.0 1.0
1.0 1.0 1.0 1.0
0.0 0.0 0.0 1.0
0.0 0.0 0.0 1.0
0.0
1.0
"textures/frame.png"
""
"#,
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("textures/fill.png"));
        write_noteskin_png(&skin_dir.join("textures/frame.png"));
        write_noteskin_png(&skin_dir.join("Down Receptor.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg(&root, "dance", "multilayer", &style)
            .expect("temp multilayer noteskin should load");

        for col in 0..style.num_cols {
            let note_idx = col * NUM_QUANTIZATIONS + Quantization::Q4th as usize;
            let tap_keys = ns.note_layers[note_idx]
                .iter()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .collect::<Vec<_>>();
            let visuals = ns.hold_visuals_for_col(col, false);
            let head_layers = visuals
                .head_inactive_layers
                .as_deref()
                .expect("hold heads should keep all model layers");
            let head_keys = head_layers
                .iter()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .collect::<Vec<_>>();

            assert_eq!(
                head_keys, tap_keys,
                "column {col} hold head should use the full tap-note model layer stack"
            );
            assert!(
                head_keys.iter().any(|key| key.contains("fill.png")),
                "column {col} hold head is missing the fill layer: {head_keys:?}"
            );
            assert!(
                head_keys.iter().any(|key| key.contains("frame.png")),
                "column {col} hold head is missing the frame layer: {head_keys:?}"
            );
        }

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn default_skin_blanks_hold_and_roll_explosion() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        assert!(
            ns.hold.explosion.is_none(),
            "default hold explosion should stay blank per NoteSkin.lua"
        );
        assert!(
            ns.roll.explosion.is_none(),
            "default roll explosion should stay blank per NoteSkin.lua"
        );
        for col in 0..style.num_cols {
            let hold_visuals = ns.hold_visuals_for_col(col, false);
            let roll_visuals = ns.hold_visuals_for_col(col, true);
            assert!(
                hold_visuals.explosion.is_none(),
                "default hold visuals should not resolve explosion for col {col}"
            );
            assert!(
                roll_visuals.explosion.is_none(),
                "default roll visuals should not resolve explosion for col {col}"
            );
        }
    }

    #[test]
    fn default_mine_hit_explosion_comes_from_noteskin_actor_and_commands() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let mine = ns
            .mine_hit_explosion
            .as_ref()
            .expect("default should resolve HitMine Explosion actor");
        let key = mine.slot.texture_key().to_ascii_lowercase();
        assert!(
            key.contains("noteskins/common/common/fallback hitmine explosion"),
            "default mine hit explosion should resolve to common fallback actor texture, got '{key}'"
        );
        assert!(
            (mine.animation.duration() - 0.6).abs() <= 1e-6,
            "default mine hit explosion should follow HitMineCommand duration (0.6s), got {}",
            mine.animation.duration()
        );
    }

    #[test]
    fn blank_tap_explosions_do_not_fall_back_to_common() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let root = temp_noteskin_root("blank-tap-explosion");
        let skin_dir = root.join("dance/blanktap");
        let common_dir = root.join("common/common");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::create_dir_all(&common_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n",
        )
        .unwrap();
        fs::write(
            skin_dir.join("NoteSkin.lua"),
            r#"local skin = {}
skin.ButtonRedir = { Up = "Down", Down = "Down", Left = "Down", Right = "Down" }
skin.ElementRedir = { ["Tap Explosion Dim"] = "Tap Explosion Bright" }
skin.Blank = { ["Tap Explosion Bright"] = true, ["Tap Explosion Dim"] = true }

function skin.Load()
    local button = skin.ButtonRedir[Var "Button"] or Var "Button"
    local element = skin.ElementRedir[Var "Element"] or Var "Element"
    local t = LoadActor(NOTESKIN:GetPath(button, element))
    if skin.Blank[Var "Element"] then
        t = Def.Actor {}
        if Var "SpriteOnly" then
            t = LoadActor(NOTESKIN:GetPath("", "_blank"))
        end
    end
    return t
end

return skin
"#,
        )
        .unwrap();
        fs::write(
            common_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n",
        )
        .unwrap();
        write_noteskin_png(&skin_dir.join("Down Tap Note.png"));
        write_noteskin_png(&skin_dir.join("Down Receptor.png"));
        write_noteskin_png(&common_dir.join("Fallback Tap Explosion Dim.png"));
        write_noteskin_png(&common_dir.join("Fallback Tap Explosion Bright.png"));

        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg(&root, "dance", "blanktap", &style)
            .expect("blanktap test noteskin should load");
        assert!(
            ns.tap_explosions.is_empty(),
            "blank tap explosions should not leak common fallback sprites: {:?}",
            ns.tap_explosions.keys().collect::<Vec<_>>()
        );

        let _ = fs::remove_dir_all(&root);
        clear_itg_runtime_caches();
    }

    #[test]
    fn cel_hold_heads_remap_to_tap_layers() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        for col in 0..style.num_cols {
            let visuals = ns.hold_visuals_for_col(col, false);
            assert!(
                visuals.head_inactive.is_none() && visuals.head_active.is_none(),
                "cel hold heads should use tap-note fallback layers, got inactive={:?} active={:?}",
                visuals
                    .head_inactive
                    .as_ref()
                    .map(|slot| slot.texture_key().to_string()),
                visuals
                    .head_active
                    .as_ref()
                    .map(|slot| slot.texture_key().to_string())
            );
        }
    }

    #[test]
    fn cel_hold_body_resolves_for_all_columns() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        for col in 0..style.num_cols {
            let visuals = ns.hold_visuals_for_col(col, false);
            let body = visuals
                .body_inactive
                .as_ref()
                .map(|slot| slot.texture_key().to_ascii_lowercase())
                .expect("cel should provide hold body inactive for each column");
            assert!(
                body.contains("down hold body inactive"),
                "column {col} expected down hold body inactive, got '{body}'"
            );
        }
    }

    #[test]
    fn enchantment_tap_note_uses_linear_frames_animation() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "enchantment")
            .expect("dance/enchantment should load from assets/noteskins");
        let idx = 2 * NUM_QUANTIZATIONS + Quantization::Q4th as usize;
        let slot = ns
            .note_layers
            .get(idx)
            .and_then(|layers| layers.first())
            .expect("enchantment should expose first tap note layer for 4th quant");
        let SpriteSource::Animated {
            frame_count,
            frame_durations,
            ..
        } = slot.source.as_ref()
        else {
            panic!("enchantment tap note should resolve to animated sprite");
        };
        assert_eq!(
            *frame_count, 16,
            "enchantment tap note should use 16 linear frames"
        );
        let delays = frame_durations
            .as_ref()
            .expect("enchantment tap note should preserve linear frame delays");
        assert_eq!(delays.len(), 16, "expected one delay per linear frame");
        assert!(
            (delays[0] - 0.0625).abs() < 1e-4,
            "expected linear frame delay 1/16 beat, got {}",
            delays[0]
        );
        assert_eq!(slot.frame_index(0.0, 0.00), 0);
        assert_eq!(slot.frame_index(0.0, 0.06), 0);
        assert_eq!(slot.frame_index(0.0, 0.07), 1);
        assert_eq!(slot.frame_index(0.0, 1.01), 0);
    }

    #[test]
    fn enchantment_tap_mine_uses_linear_frames_animation() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "enchantment")
            .expect("dance/enchantment should load from assets/noteskins");
        let mine = ns
            .mines
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("enchantment should define first-column mine slot");
        let SpriteSource::Animated {
            frame_count,
            frame_durations,
            ..
        } = mine.source.as_ref()
        else {
            panic!("enchantment mine should resolve to animated sprite");
        };
        assert_eq!(
            *frame_count, 8,
            "enchantment mine should use 8 linear frames"
        );
        let delays = frame_durations
            .as_ref()
            .expect("enchantment mine should preserve linear frame delays");
        assert_eq!(delays.len(), 8, "expected one delay per mine frame");
        assert!(
            (delays[0] - 0.125).abs() < 1e-4,
            "expected linear frame delay 1/8 second, got {}",
            delays[0]
        );
        // ActorFrame does not forward NoteDisplay's beat-phase seek; the
        // child's default effect clock remains the timer.
        assert!(mine.actor_frame_child);
        assert_eq!(mine.frame_index(0.00, 200.0), 0);
        assert_eq!(mine.frame_index(0.12, 200.0), 0);
        assert_eq!(mine.frame_index(0.13, 200.0), 1);
        assert_eq!(mine.frame_index(1.01, 200.0), 0);
    }

    #[test]
    fn ddr_vivid_hold_explosion_uses_four_animated_frames() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-vivid")
            .expect("dance/ddr-vivid should load from assets/noteskins");
        let hold = ns
            .hold
            .explosion
            .as_ref()
            .expect("ddr-vivid should define hold explosion slot");
        let SpriteSource::Animated {
            frame_count,
            frame_durations,
            rate,
            ..
        } = hold.source.as_ref()
        else {
            panic!("ddr-vivid hold explosion should resolve to animated sprite");
        };
        assert_eq!(
            *frame_count, 4,
            "ddr-vivid hold explosion should use 4 frames"
        );
        let delays = frame_durations
            .as_ref()
            .expect("ddr-vivid hold explosion should preserve frame delays");
        assert_eq!(
            delays.len(),
            4,
            "expected one delay per hold explosion frame"
        );
        assert!(
            delays.iter().all(|delay| (*delay - 0.01).abs() < 1e-4),
            "expected all hold explosion frame delays to be 0.01, got {delays:?}"
        );
        assert_eq!(hold.frame_index(0.0, 0.0), 0);
        let advanced = match rate {
            AnimationRate::FramesPerSecond(_) => hold.frame_index(0.011, 0.0),
            AnimationRate::FramesPerBeat(_) => hold.frame_index(0.0, 0.011),
        };
        assert_eq!(
            advanced, 1,
            "ddr-vivid hold explosion should advance to frame 1 after one delay"
        );
    }

    #[test]
    fn setstateproperties_linear_frames_applies_to_synthetic_8x8_slot() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let mut slot = ns
            .mine_hit_explosion
            .as_ref()
            .expect("default should define mine hit explosion")
            .slot
            .clone();
        let key = "tests/fake/Fallback HitMine Explosion 8x8 (res 1536x1536).png".to_string();
        slot.source = Arc::new(SpriteSource::Atlas {
            texture_key: Arc::<str>::from(key.as_str()),
            tex_dims: (2048, 2048),
            texel_scale: [1.0 / 2048.0, 1.0 / 2048.0],
            uv_cache: deadsync_noteskin::SpriteAtlasUvCache::new(
                [1.0 / 2048.0, 1.0 / 2048.0],
                &slot.def,
            ),
            cached_handle: AtomicU64::new(deadlib_render_core::INVALID_TEXTURE_HANDLE),
            cached_generation: AtomicU64::new(u64::MAX),
            cached_actor_texture: AtomicU64::new(0),
        });
        slot.model = None;
        let (cols, rows) = crate::sprite_sheet_dims(&key);
        let available = (cols.max(1) as usize).saturating_mul(rows.max(1) as usize);
        assert!(
            available > 1,
            "expected synthetic mine explosion texture to have multiple frames, got {available} for '{key}'"
        );

        itg_apply_state_properties_from_script(
            &mut slot,
            "setstateproperties,Sprite.LinearFrames(64,(64/60))",
            false,
        );

        let SpriteSource::Animated {
            frame_count,
            frame_durations,
            rate,
            ..
        } = slot.source.as_ref()
        else {
            panic!("setstateproperties should convert mine slot source to animated");
        };
        let expected_frames = available.min(64);
        assert_eq!(
            *frame_count, expected_frames,
            "setstateproperties should clamp frame count by available frames"
        );
        let delays = frame_durations
            .as_ref()
            .expect("setstateproperties should preserve linear frame delays");
        assert_eq!(
            delays.len(),
            expected_frames,
            "expected one delay per mine animation frame"
        );
        assert!(
            delays
                .iter()
                .all(|delay| (*delay - (1.0 / 60.0)).abs() < 1e-4),
            "expected setstateproperties delays to be 1/60s, got {delays:?}"
        );
        match rate {
            AnimationRate::FramesPerSecond(fps) => {
                assert!(
                    (fps - 60.0).abs() < 1e-3,
                    "expected setstateproperties mine animation to run at 60fps, got {fps}"
                );
            }
            AnimationRate::FramesPerBeat(v) => panic!("expected time-based animation, got {v} fpb"),
        }
        assert_eq!(slot.frame_index(0.0, 0.0), 0);
        assert_eq!(
            slot.frame_index((1.0 / 60.0) + 0.001, 0.0),
            1,
            "mine animation should advance after one frame delay"
        );
    }

    #[test]
    fn setallstatedelays_overrides_existing_sprite_animation() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "default")
            .expect("dance/default should load from assets/noteskins");
        let mut slot = ns
            .mine_hit_explosion
            .as_ref()
            .expect("default should define mine hit explosion")
            .slot
            .clone();
        let key = "tests/fake/Fallback HitMine Explosion 8x8 (res 1536x1536).png".to_string();
        slot.source = Arc::new(SpriteSource::Atlas {
            texture_key: Arc::<str>::from(key.as_str()),
            tex_dims: (2048, 2048),
            texel_scale: [1.0 / 2048.0, 1.0 / 2048.0],
            uv_cache: deadsync_noteskin::SpriteAtlasUvCache::new(
                [1.0 / 2048.0, 1.0 / 2048.0],
                &slot.def,
            ),
            cached_handle: AtomicU64::new(deadlib_render_core::INVALID_TEXTURE_HANDLE),
            cached_generation: AtomicU64::new(u64::MAX),
            cached_actor_texture: AtomicU64::new(0),
        });
        slot.model = None;

        itg_apply_state_properties_from_script(
            &mut slot,
            "setstateproperties,Sprite.LinearFrames(4,0.4);SetAllStateDelays,0.05",
            false,
        );

        let SpriteSource::Animated {
            frame_count,
            frame_durations,
            rate,
            ..
        } = slot.source.as_ref()
        else {
            panic!("setallstatedelays should keep the source animated");
        };
        assert_eq!(*frame_count, 4);
        let delays = frame_durations
            .as_ref()
            .expect("setallstatedelays should preserve explicit frame durations");
        assert_eq!(delays.as_ref(), [0.05, 0.05, 0.05, 0.05]);
        match rate {
            AnimationRate::FramesPerSecond(fps) => {
                assert!((*fps - 20.0).abs() < 1e-3, "expected 20fps, got {fps}");
            }
            AnimationRate::FramesPerBeat(v) => panic!("expected time-based animation, got {v} fpb"),
        }
        assert_eq!(slot.frame_index(0.0, 0.0), 0);
        assert_eq!(slot.frame_index(0.051, 0.0), 1);
    }

    #[test]
    fn cel_roll_glowshift_keeps_diffuse_and_uses_glow_channel() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let roll = ns
            .roll
            .explosion
            .as_ref()
            .expect("cel should define roll explosion");
        assert!(
            roll.texture_key()
                .to_ascii_lowercase()
                .contains("down hold explosion"),
            "cel roll explosion should resolve to down hold explosion texture"
        );

        let draw_0 = roll.model_draw_at(0.0, 0.0);
        let draw_1 = roll.model_draw_at(0.0125, 0.0);
        assert!(
            draw_0.visible && draw_1.visible,
            "roll explosion should be visible while active"
        );
        assert!(
            (draw_0.tint[3] - draw_1.tint[3]).abs() <= 1e-6,
            "glowshift should not modulate diffuse alpha"
        );

        let glow_alphas = [0.0f32, 0.0125, 0.025, 0.0375]
            .iter()
            .filter_map(|&t| {
                roll.model_glow_at(t, 0.0, draw_0.tint[3])
                    .map(|glow| glow[3])
            })
            .collect::<Vec<_>>();
        assert!(
            glow_alphas.len() >= 2,
            "glowshift should emit visible glow for at least part of its cycle"
        );
        let min_alpha = glow_alphas.iter().copied().fold(f32::INFINITY, f32::min);
        let max_alpha = glow_alphas
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            (max_alpha - min_alpha) > 0.05,
            "glow alpha should animate over time for glowshift; got {glow_alphas:?}"
        );
    }

    #[test]
    fn cel_w1_tap_explosion_resolves_dim_and_bright_paths() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let w1 = ns
            .tap_explosions
            .get("W1")
            .expect("cel should define W1 tap explosion");
        assert!(
            w1.animation.initial.visible,
            "cel W1 tap explosion should start visible"
        );
        assert!(
            w1.animation.initial.color[3] > 0.9,
            "cel W1 tap explosion should start from the dim W1 alpha path"
        );
        assert!(
            !w1.animation.blend_add,
            "cel W1 tap explosion should render with normal blend like ITG GhostArrow sprites"
        );
        assert!(
            w1.slot
                .texture_key()
                .to_ascii_lowercase()
                .contains("tap explosion dim w1"),
            "cel dim W1 tap explosion should use the dim W1 actor first"
        );

        let w1_bright = ns
            .tap_explosion_for_col_with_bright(0, "W1", true)
            .expect("cel should define bright W1 tap explosion");
        // Bright/Dim changes visibility, not the actor tree's draw order.
        assert_eq!(
            w1_bright.layers[0].slot.texture_key(),
            w1.slot.texture_key()
        );
        assert!(!w1_bright.layers[0].animation.initial.visible);
        let bright_layer = w1_bright
            .layers
            .iter()
            .find(|layer| {
                layer
                    .slot
                    .texture_key()
                    .to_ascii_lowercase()
                    .contains("tap explosion bright w1")
            })
            .expect("cel bright W1 actor");
        assert!(
            bright_layer.animation.initial.color[3] > 0.9,
            "cel bright W1 tap explosion should start from the bright W1 alpha path"
        );

        let mine = ns
            .mine_hit_explosion
            .as_ref()
            .expect("cel should define hit-mine explosion");
        assert!(
            mine.animation.blend_add,
            "cel hit-mine explosion should keep additive blend from noteskin commands"
        );
    }

    #[test]
    fn command_stack_tap_explosions_keep_button_rotation() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let (ns, root) = load_fixture_itg_skin(
            &style,
            "command-stack",
            &[
                "Down Tap Note.png",
                "Down Receptor.png",
                "Down Flash.png",
                "Down Glow.png",
                "Down Spark.png",
                "Down Mine Emitter.png",
            ],
        );

        for window in ["W1", "W2", "W3", "W4", "W5"] {
            for (col, expected_rotation) in [90, 0, 180, -90].into_iter().enumerate() {
                let explosion = ns.tap_explosion_for_col(col, window).unwrap_or_else(|| {
                    panic!("{window} tap explosion should resolve for column {col}")
                });
                let mut rotated_child_count = 0usize;
                for layer in explosion.layers.iter() {
                    let key = layer.slot.texture_key().to_ascii_lowercase();
                    if key.contains("flash") || key.contains("glow") {
                        rotated_child_count += 1;
                        assert_eq!(
                            layer.slot.def.rotation_deg, expected_rotation,
                            "{window} column {col} should keep per-button rotation for {key}"
                        );
                    } else if key.contains("spark") {
                        assert_eq!(
                            layer.slot.def.rotation_deg, 0,
                            "{window} column {col} Spark should remain unrotated per PartsToRotate"
                        );
                    }
                    assert!(
                        !key.contains("tap explosion dim"),
                        "{window} column {col} should not replace the actor stack with direct Tap Explosion art"
                    );
                }
                assert!(
                    rotated_child_count > 0,
                    "{window} column {col} should keep at least one rotated Flash/Glow child"
                );
            }
        }

        clear_itg_runtime_caches();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn command_stack_mine_explosion_uses_emitter_commands_without_spin() {
        init_asset_paths();
        clear_itg_runtime_caches();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let (ns, root) = load_fixture_itg_skin(
            &style,
            "command-stack",
            &[
                "Down Tap Note.png",
                "Down Receptor.png",
                "Down Flash.png",
                "Down Glow.png",
                "Down Spark.png",
                "Down Mine Emitter.png",
            ],
        );
        let mine = ns
            .mine_hit_explosion
            .as_ref()
            .expect("command-stack should define a hit-mine explosion");

        assert!(
            mine.layers.iter().any(|layer| !layer.animation.blend_add),
            "fixture mine explosion should keep the normal ECommand layer"
        );
        assert!(
            mine.layers.iter().any(|layer| layer.animation.blend_add),
            "fixture mine explosion should keep the additive E2Command layer"
        );
        assert!(
            (mine.duration() - 64.0 / 60.0).abs() <= 1e-6,
            "fixture mine explosion should use the emitter E/E2 duration, got {}",
            mine.duration()
        );
        for (idx, layer) in mine.layers.iter().enumerate() {
            assert!(
                layer.animation.initial.color[3] > 0.99,
                "mine layer {idx} should become visible when E/E2Command fires"
            );
            assert_eq!(
                layer.animation.initial.rotation_z,
                deadsync_noteskin::ExplosionAngle::Fixed(0.0),
                "mine layer {idx} should not inherit the common rotating HitMineCommand"
            );
            assert!(
                layer
                    .animation
                    .segments
                    .iter()
                    .all(|segment| segment.end_rotation_z.is_none()),
                "mine layer {idx} should not animate rotation"
            );
        }

        clear_itg_runtime_caches();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cel_tap_mine_prefers_model_actor_over_texture_fallback() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let mine = ns
            .mines
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("cel should define first-column mine slot");
        assert!(
            mine.model.is_some(),
            "cel mine should come from Tap Mine model actor, not _mine texture fallback"
        );
        assert!(
            ns.mine_layers
                .first()
                .is_some_and(|layers| layers.len() == 1),
            "cel mine uses a single model actor and should not duplicate it as a frame layer"
        );
    }

    #[test]
    fn cel_tap_mine_uv_phase_uses_beat_clock_from_metrics() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        assert!(
            ns.note_display_metrics.part_animation(NoteAnimPart::Mine).beat_based,
            "cel metrics use beat-based noteskin animation"
        );
        assert!(
            (ns.note_display_metrics.part_animation(NoteAnimPart::Mine).length - 1.0)
                .abs()
                <= f32::EPSILON,
            "cel tap mine animation length should be 1 beat"
        );
        let phase = ns.tap_mine_uv_phase(0.5, 1.0, 0.0);
        assert!(
            phase <= 1e-6,
            "one beat should wrap tap mine phase to 0 for cel; got {phase}"
        );
    }

    #[test]
    fn cel_tap_mine_does_not_set_model_spin_effect() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let mine = ns
            .mines
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("cel should define first-column mine slot");
        assert!(
            matches!(mine.model_effect.mode, ModelEffectMode::None),
            "cel mine should not set model spin effect via parser commands"
        );
    }

    #[test]
    fn cel_tap_mine_uses_milkshape_bone_rotation_timing() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "cel").expect("dance/cel should load from assets/noteskins");
        let mine = ns
            .mines
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("cel should define first-column mine slot");
        assert!(
            (mine.model_auto_rot_total_frames - 120.0).abs() <= f32::EPSILON,
            "cel mine should use milkshape total frame count for auto-rotation"
        );
        assert!(
            mine.model_auto_rot_z_keys.len() >= 2,
            "cel mine should expose at least two auto-rotation keys"
        );
        assert!(deadsync_noteskin::NoteskinSlot::fixed_model_draw(mine).is_none());
        let rot_0 = mine.model_draw_at(0.0, 0.0).rot[2];
        let rot_1 = mine.model_draw_at(1.0, 0.0).rot[2];
        let delta = (rot_1 - rot_0 + 540.0).rem_euclid(360.0) - 180.0;
        assert!(
            (delta - 87.3).abs() <= 0.5,
            "cel mine should rotate by ~87.3 degrees after one second; got delta={delta}"
        );
    }

    #[test]
    fn lambda_tap_mine_spin_uses_beat_clock_and_magnitude() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "lambda")
            .expect("dance/lambda should load from assets/noteskins");
        let mine = ns
            .mines
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("lambda should define first-column mine slot");
        assert!(
            matches!(mine.model_effect.mode, ModelEffectMode::Spin),
            "lambda mine init command should enable spin effect"
        );
        assert!(
            matches!(mine.model_effect.clock, ModelEffectClock::Beat),
            "lambda mine spin should run on beat clock"
        );
        let rot_0 = mine.model_draw_at(0.0, 0.0).rot[2];
        let rot_1 = mine.model_draw_at(0.0, 1.0).rot[2];
        let delta = (rot_1 - rot_0 + 540.0).rem_euclid(360.0) - 180.0;
        assert!(
            (delta + 33.0).abs() <= 1e-3,
            "one beat should rotate lambda mine by -33 degrees; got delta={delta}"
        );
    }

    #[test]
    fn ddr_note_tap_mine_keeps_both_model_layers() {
        init_asset_paths();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let ns = load_itg_skin(&style, "ddr-note")
            .expect("dance/ddr-note should load from assets/noteskins");
        let mine = ns
            .mines
            .first()
            .and_then(|slot| slot.as_ref())
            .expect("ddr-note should define first-column mine slot");
        let frame = ns
            .mine_layers
            .first()
            .and_then(|layers| layers.get(1))
            .expect("ddr-note should preserve second mine layer");
        assert!(
            mine.model.is_some(),
            "ddr-note mine fill should be model-backed"
        );
        assert!(
            frame.model.is_some(),
            "ddr-note mine frame should be model-backed second layer"
        );
    }
}
