//! Canonical noteskin inspection for preview renderers outside gameplay.
//!
//! Computes the exact sprite slots, texture keys, and pre-built model geometry
//! used by a fixed-column preview field so shell workers can decode and prewarm
//! them off the game thread without borrowing a concrete theme crate.

use std::collections::HashMap;
use std::sync::Arc;

use deadsync_notefield::ModelMeshCache;

use crate::noteskin::{NUM_QUANTIZATIONS, NoteAnimPart, Noteskin, SpriteSlot, SpriteSource};

const DANCE_PREVIEW_ARROWS: [(usize, f32, f32); 4] =
    [(0, 0.0, -1.5), (1, 1.0, -0.5), (2, 3.0, 0.5), (3, 2.0, 1.5)];
const PUMP_PREVIEW_ARROWS: [(usize, f32, f32); 5] = [
    (0, 0.0, -2.0),
    (1, 1.0, -1.0),
    (2, 2.0, 0.0),
    (3, 3.0, 1.0),
    (4, 4.0, 2.0),
];

/// Sampled `(column, quantization, x_offset_multiplier)` slots used for
/// Player Options noteskin row previews.
#[must_use]
pub const fn preview_arrows(num_cols: usize) -> &'static [(usize, f32, f32)] {
    if matches!(num_cols, 5 | 10) {
        &PUMP_PREVIEW_ARROWS
    } else {
        &DANCE_PREVIEW_ARROWS
    }
}

/// Deduplicated texture keys required to preview a single Player Options
/// noteskin component (`0..11`), tagged with whether any model slot samples it.
#[must_use]
pub fn preview_part_textures(skin: &Noteskin, part: usize) -> Vec<(Arc<str>, bool)> {
    let mut textures: Vec<(Arc<str>, bool)> = Vec::new();
    let mut add = |slot: &SpriteSlot| {
        for texture_slot in std::iter::once(slot).chain(slot.model_additive.as_deref()) {
            for key in std::iter::once(texture_slot.texture_key_shared())
                .chain(texture_slot.model_texture_keys.iter().cloned())
            {
                if let Some((_, model)) = textures.iter_mut().find(|(source, _)| *source == key) {
                    *model |= slot.model.is_some();
                } else {
                    textures.push((key, slot.model.is_some()));
                }
            }
        }
    };
    match part {
        0 | 10 => {
            let note_part = if part == 10 {
                NoteAnimPart::Lift
            } else {
                NoteAnimPart::Tap
            };
            let arrows = preview_arrows(skin.column_xs.len());
            let count = if part == 10 { 1 } else { arrows.len() };
            for &(col, quant, _) in &arrows[..count] {
                let index = col * NUM_QUANTIZATIONS + quant as usize;
                for slot in preview_note_slots(skin, note_part, index) {
                    add(slot);
                }
            }
        }
        1 => {
            for slot in &skin.receptor_off {
                add(slot);
            }
            for slot in skin
                .receptor_glow
                .iter()
                .chain(&skin.receptor_idle_glow_layers)
                .flatten()
            {
                add(slot);
            }
            for overlays in &skin.receptor_overlays {
                for overlay in overlays.iter() {
                    add(&overlay.slot);
                }
            }
        }
        2 => {
            if let Some(slot) = &skin.hold.body_active {
                add(slot);
            }
        }
        3 => {
            if let Some(slot) = &skin.hold.body_inactive {
                add(slot);
            }
        }
        4 => {
            if let Some(slot) = &skin.roll.body_active {
                add(slot);
            }
        }
        5 => {
            if let Some(slot) = &skin.roll.body_inactive {
                add(slot);
            }
        }
        6 => {
            if let Some(explosion) = skin
                .tap_explosions
                .get("W1")
                .or_else(|| skin.tap_explosions.values().next())
            {
                for layer in explosion.layers.iter() {
                    add(&layer.slot);
                }
            }
        }
        7 => {
            if let Some(slot) = &skin.hold.explosion {
                add(slot);
            }
        }
        8 => {
            let col = usize::from(skin.mine_layers.len() > 1);
            if let Some(layers) = skin.mine_layers.get(col) {
                for slot in layers.iter() {
                    add(slot);
                }
            }
        }
        _ => {}
    }
    textures
}

/// Sorted, deduplicated texture keys required for the bitmask of Player Options
/// noteskin preview `parts`, tagged with whether any model slot samples each key.
#[must_use]
pub fn player_options_preview_textures(skin: &Noteskin, parts: u16) -> Vec<(Arc<str>, bool)> {
    let mut textures = HashMap::<Arc<str>, bool>::new();
    for part in 0..11 {
        if parts & (1 << part) != 0 {
            for (key, model) in preview_part_textures(skin, part) {
                *textures.entry(key).or_default() |= model;
            }
        }
    }
    let mut textures: Vec<_> = textures.into_iter().collect();
    textures.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    textures
}

#[inline(always)]
fn skin_col(skin: &Noteskin, col: usize) -> usize {
    col.min(skin.column_xs.len().saturating_sub(1))
}

#[inline(always)]
fn hold_part_drawn(slot: &SpriteSlot) -> bool {
    slot.model.is_none()
}

/// Every layer authored for a tap or lift. Lifts fall back to the tap layers
/// and both fall back to the legacy single-sprite note when a skin has no
/// layered note for `index` (`col * NUM_QUANTIZATIONS + quant`).
#[must_use]
pub fn preview_note_slots(skin: &Noteskin, part: NoteAnimPart, index: usize) -> &[SpriteSlot] {
    let layers = if part == NoteAnimPart::Lift {
        skin.lift_note_layers.get(index)
    } else {
        None
    };
    layers
        .or_else(|| skin.note_layers.get(index))
        .map(AsRef::as_ref)
        .or_else(|| skin.notes.get(index).map(std::slice::from_ref))
        .unwrap_or_default()
}

/// Every slot a preview field can draw in columns `0..cols`: taps and lifts at
/// every quantization, hold and roll heads, bodies and bottom caps, the mine,
/// the receptor's layers and the W1 explosion.
pub fn for_each_field_slot<'a>(
    skin: &'a Noteskin,
    cols: usize,
    mut visit: impl FnMut(&'a SpriteSlot),
) {
    for col in 0..cols {
        let col = skin_col(skin, col);
        for part in [NoteAnimPart::Tap, NoteAnimPart::Lift] {
            for quant in 0..NUM_QUANTIZATIONS {
                preview_note_slots(skin, part, col * NUM_QUANTIZATIONS + quant)
                    .iter()
                    .for_each(&mut visit);
            }
        }
        for roll in [false, true] {
            let visuals = skin.hold_visuals_for_col(col, roll);
            for layers in [&visuals.head_inactive_layers, &visuals.head_active_layers]
                .into_iter()
                .flatten()
            {
                layers.iter().for_each(&mut visit);
            }
            for slot in [&visuals.head_inactive, &visuals.head_active]
                .into_iter()
                .flatten()
            {
                visit(slot);
            }
            for slot in [
                &visuals.body_inactive,
                &visuals.body_active,
                &visuals.bottomcap_inactive,
                &visuals.bottomcap_active,
            ]
            .into_iter()
            .flatten()
            .filter(|slot| hold_part_drawn(slot))
            {
                visit(slot);
            }
        }
        if let Some(layers) = skin.mine_layers.get(col) {
            layers.iter().for_each(&mut visit);
        }
        if let Some(slot) = skin.receptor_off.get(col) {
            visit(slot);
        }
        for slot in [
            skin.receptor_idle_glow_layers.get(col),
            skin.receptor_glow.get(col),
        ]
        .into_iter()
        .flatten()
        .flatten()
        {
            visit(slot);
        }
        for layer in skin
            .receptor_overlays
            .get(col)
            .into_iter()
            .flat_map(|layers| layers.iter())
        {
            visit(&layer.slot);
        }
        if let Some(explosion) = skin.tap_explosion_for_col(col, "W1") {
            for layer in explosion.layers.iter() {
                visit(&layer.slot);
            }
        }
    }
}

/// Pre-built model geometry for a preview field, sealed for game-thread draws.
pub struct PreviewSkinModels(ModelMeshCache);

impl PreviewSkinModels {
    #[must_use]
    pub fn into_cache(self) -> ModelMeshCache {
        self.0
    }
}

/// Build the sealed model geometry cache for a `cols`-column preview field.
#[must_use]
pub fn preview_skin_models(skin: &Noteskin, cols: usize) -> PreviewSkinModels {
    let mut slots: Vec<&SpriteSlot> = Vec::new();
    for_each_field_slot(skin, cols, |slot| {
        if slot.model.is_some() && !slots.iter().any(|known| std::ptr::eq(*known, slot)) {
            slots.push(slot);
        }
    });
    let mut cache = ModelMeshCache::with_capacity(slots.len());
    for slot in slots {
        let _ = cache.prewarm_slot(slot);
    }
    cache.seal();
    cache.reset_stats();
    PreviewSkinModels(cache)
}

/// Deduplicated texture keys sampled by a `cols`-column preview field, tagged
/// with whether any model slot samples each texture.
#[must_use]
pub fn preview_skin_textures(skin: &Noteskin, cols: usize) -> Vec<(Arc<str>, bool)> {
    let mut textures: Vec<(Arc<str>, bool)> = Vec::new();
    for_each_field_slot(skin, cols, |slot: &SpriteSlot| {
        for texture_slot in std::iter::once(slot).chain(slot.model_additive.as_deref()) {
            let primary = match texture_slot.source.as_ref() {
                SpriteSource::Atlas { texture_key, .. }
                | SpriteSource::Animated { texture_key, .. } => texture_key,
            };
            for key in std::iter::once(primary).chain(texture_slot.model_texture_keys.iter()) {
                match textures.iter_mut().find(|(known, _)| *known == *key) {
                    Some((_, model)) => *model |= slot.model.is_some(),
                    None => textures.push((Arc::clone(key), slot.model.is_some())),
                }
            }
        }
    });
    textures
}
