use crate::explosion::{
    ItgTapExplosionMode, ItgTapExplosionSource, ItgTapExplosionSourceRef,
    for_each_direct_tap_explosion_element, itg_direct_tap_explosion_layers,
    itg_has_hit_mine_command, itg_has_tap_explosion_command, itg_hit_mine_explosion_slot,
    itg_hold_explosion_slot, itg_is_hit_mine_explosion_element, itg_mine_explosion_command_refs,
    itg_partition_tap_explosion_sources, itg_tap_explosion_key,
    parse_explosion_animation_with_init, parse_itg_tap_explosion_animation_commands,
};
use crate::script::{model_draw_program, model_draw_program_from_scripts};
use crate::{
    ExplosionAnimation, ModelDrawState, ModelEffectState, ModelTweenSegment, NoteAnimPart,
    NoteColorType, NoteDisplayMetrics, Quantization,
    ReceptorGlowBehavior, ReceptorIdleGlow, ReceptorPulse, ReceptorReverseBehavior,
    ReceptorStepBehavior, ReceptorStepBehaviors,
};
use crate::{actor, compiled, itg, load_files, model, receptor};
use deadlib_collection::SmallVec;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Index;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct TapExplosionLayer<T> {
    pub slot: T,
    pub animation: ExplosionAnimation,
}

#[derive(Debug, Clone)]
pub struct TapExplosion<T> {
    pub slot: T,
    pub animation: ExplosionAnimation,
    pub layers: Arc<[TapExplosionLayer<T>]>,
}

impl<T: Clone> TapExplosion<T> {
    pub fn from_single(slot: T, animation: ExplosionAnimation) -> Self {
        let layers: Arc<[TapExplosionLayer<T>]> = Arc::new([TapExplosionLayer {
            slot: slot.clone(),
            animation: animation.clone(),
        }]);
        Self {
            slot,
            animation,
            layers,
        }
    }

    fn from_pair(
        slot: T,
        animation: ExplosionAnimation,
        second_animation: ExplosionAnimation,
    ) -> Self {
        let layers: Arc<[TapExplosionLayer<T>]> = Arc::new([
            TapExplosionLayer {
                slot: slot.clone(),
                animation: animation.clone(),
            },
            TapExplosionLayer {
                slot: slot.clone(),
                animation: second_animation,
            },
        ]);
        Self {
            slot,
            animation,
            layers,
        }
    }

    fn from_inline_layers(layers: SmallVec<[TapExplosionLayer<T>; 4]>) -> Option<Self> {
        let first = layers.first()?.clone();
        let len = layers.len();
        let mut output = Arc::<[TapExplosionLayer<T>]>::new_uninit_slice(len);
        let slots = Arc::get_mut(&mut output).expect("new Arc slice must be uniquely owned");
        for (slot, layer) in slots.iter_mut().zip(layers) {
            slot.write(layer);
        }
        // SAFETY: `output` and `layers` have the same length, and the loop
        // moves exactly one initialized layer into every output slot.
        let layers = unsafe { output.assume_init() };
        Some(Self {
            slot: first.slot,
            animation: first.animation,
            layers,
        })
    }

    pub fn duration(&self) -> f32 {
        self.layers
            .iter()
            .map(|layer| layer.animation.duration())
            .fold(0.0, f32::max)
    }
}

const TAP_EXPLOSION_KEYS: [&str; 13] = [
    "W1",
    "W1Bright",
    "W2",
    "W2Bright",
    "W3",
    "W3Bright",
    "W4",
    "W4Bright",
    "W5",
    "W5Bright",
    "Miss",
    "Held",
    "HeldBright",
];
const MISSING_TAP_EXPLOSION: u8 = u8::MAX;

#[inline(always)]
fn tap_explosion_key_index(key: &str) -> Option<usize> {
    match key {
        "W1" => Some(0),
        "W1Bright" => Some(1),
        "W2" => Some(2),
        "W2Bright" => Some(3),
        "W3" => Some(4),
        "W3Bright" => Some(5),
        "W4" => Some(6),
        "W4Bright" => Some(7),
        "W5" => Some(8),
        "W5Bright" => Some(9),
        "Miss" => Some(10),
        "Held" => Some(11),
        "HeldBright" => Some(12),
        _ => None,
    }
}

#[inline(always)]
fn tap_explosion_window_indices(window: &str) -> Option<(usize, Option<usize>)> {
    match window {
        "W1" => Some((0, Some(1))),
        "W2" => Some((2, Some(3))),
        "W3" => Some((4, Some(5))),
        "W4" => Some((6, Some(7))),
        "W5" => Some((8, Some(9))),
        "Miss" => Some((10, None)),
        "Held" => Some((11, Some(12))),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct TapExplosionMap<T> {
    known: Vec<TapExplosion<T>>,
    known_indices: [u8; TAP_EXPLOSION_KEYS.len()],
    custom: HashMap<String, TapExplosion<T>>,
}

impl<T> TapExplosionMap<T> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.known.len() + self.custom.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.known.is_empty() && self.custom.is_empty()
    }

    #[inline(always)]
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&TapExplosion<T>> {
        if let Some(index) = tap_explosion_key_index(key) {
            return self.get_known(index);
        }
        self.custom.get(key)
    }

    #[must_use]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn insert(&mut self, key: String, explosion: TapExplosion<T>) -> Option<TapExplosion<T>> {
        if let Some(index) = tap_explosion_key_index(&key) {
            return self.replace_known(index, explosion);
        }
        self.custom.insert(key, explosion)
    }

    pub fn insert_window(
        &mut self,
        key: &str,
        explosion: TapExplosion<T>,
    ) -> Option<TapExplosion<T>> {
        if let Some(index) = tap_explosion_key_index(key) {
            return self.replace_known(index, explosion);
        }
        self.custom.insert(key.to_owned(), explosion)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.known_indices
            .iter()
            .enumerate()
            .filter_map(|(index, &value_index)| {
                (value_index != MISSING_TAP_EXPLOSION).then_some(TAP_EXPLOSION_KEYS[index])
            })
            .chain(self.custom.keys().map(String::as_str))
    }

    pub fn values(&self) -> impl Iterator<Item = &TapExplosion<T>> {
        self.known.iter().chain(self.custom.values())
    }

    #[inline(always)]
    fn get_known(&self, index: usize) -> Option<&TapExplosion<T>> {
        let value_index = self.known_indices[index];
        (value_index != MISSING_TAP_EXPLOSION).then(|| &self.known[usize::from(value_index)])
    }

    fn replace_known(
        &mut self,
        index: usize,
        explosion: TapExplosion<T>,
    ) -> Option<TapExplosion<T>> {
        let value_index = self.known_indices[index];
        if value_index != MISSING_TAP_EXPLOSION {
            return Some(std::mem::replace(
                &mut self.known[usize::from(value_index)],
                explosion,
            ));
        }
        if self.known.is_empty() {
            self.known.reserve_exact(TAP_EXPLOSION_KEYS.len());
        }
        let value_index =
            u8::try_from(self.known.len()).expect("tap explosion registry index must fit in u8");
        self.known_indices[index] = value_index;
        self.known.push(explosion);
        None
    }
}

impl<T> Default for TapExplosionMap<T> {
    fn default() -> Self {
        Self {
            known: Vec::new(),
            known_indices: [MISSING_TAP_EXPLOSION; TAP_EXPLOSION_KEYS.len()],
            custom: HashMap::new(),
        }
    }
}

impl<T, K, const N: usize> From<[(K, TapExplosion<T>); N]> for TapExplosionMap<T>
where
    K: AsRef<str>,
{
    fn from(entries: [(K, TapExplosion<T>); N]) -> Self {
        let mut map = Self::new();
        for (key, explosion) in entries {
            map.insert_window(key.as_ref(), explosion);
        }
        map
    }
}

impl<T> Index<&str> for TapExplosionMap<T> {
    type Output = TapExplosion<T>;

    fn index(&self, key: &str) -> &Self::Output {
        self.get(key)
            .unwrap_or_else(|| panic!("no tap explosion found for key {key:?}"))
    }
}

#[derive(Debug, Clone)]
pub struct HoldVisuals<T> {
    pub head_inactive: Option<T>,
    pub head_active: Option<T>,
    pub head_inactive_layers: Option<Arc<[T]>>,
    pub head_active_layers: Option<Arc<[T]>>,
    pub body_inactive: Option<T>,
    pub body_active: Option<T>,
    pub topcap_inactive: Option<T>,
    pub topcap_active: Option<T>,
    pub bottomcap_inactive: Option<T>,
    pub bottomcap_active: Option<T>,
    pub explosion: Option<T>,
    pub emitter: Option<HoldEmitter<T>>,
}

#[derive(Debug, Clone)]
pub struct HoldEmitter<T> {
    pub flash: TapExplosionLayer<T>,
    pub interval_s: f32,
    pub count: usize,
}

fn hold_emitter<T: Clone>(layers: &[ItgResolvedSprite<T>], key: &str) -> Option<HoldEmitter<T>> {
    let layer = layers
        .iter()
        .find(|layer| layer.commands.contains_key(key))?;
    let (interval, count) = layer.commands.get(key)?.split_once(',')?;
    let interval_s: f32 = interval.parse().ok()?;
    let count = count.parse().ok()?;
    if !interval_s.is_finite()
        || interval_s <= 0.0
        || !(1..=actor::MAX_HOLD_FLASHES).contains(&count)
    {
        return None;
    }
    let animation = parse_explosion_animation_with_init(
        layer.commands.get("initcommand").map(String::as_str),
        layer.commands.get("flashcommand")?,
    )?;
    Some(HoldEmitter {
        flash: TapExplosionLayer {
            slot: layer.slot.clone(),
            animation,
        },
        interval_s,
        count,
    })
}

#[derive(Debug, Clone)]
pub struct HoldVisualParts<T> {
    pub head_inactive: Option<T>,
    pub head_active: Option<T>,
    pub head_inactive_layers: Option<Arc<[T]>>,
    pub head_active_layers: Option<Arc<[T]>>,
    pub body_inactive: Option<T>,
    pub body_active: Option<T>,
    pub topcap_inactive: Option<T>,
    pub topcap_active: Option<T>,
    pub bottomcap_inactive: Option<T>,
    pub bottomcap_active: Option<T>,
}

#[derive(Debug, Clone)]
pub struct ItgTapNoteColumn<T> {
    pub notes: Vec<T>,
    pub note_layers: Vec<Arc<[T]>>,
    pub layers: Vec<T>,
    pub base: T,
}

#[derive(Debug, Clone)]
pub struct ItgResolvedSprite<T> {
    pub element: String,
    pub slot: T,
    pub commands: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ItgReceptorColumn<T> {
    pub off: T,
    pub glow: Option<T>,
    pub idle_glow_layer: Option<T>,
    pub overlays: Arc<[ReceptorOverlay<T>]>,
    pub off_reverse: ReceptorReverseBehavior,
    pub glow_reverse: ReceptorReverseBehavior,
    pub idle_glow_reverse: ReceptorReverseBehavior,
    pub step_behaviors: ReceptorStepBehaviors,
    pub pulse_command: Option<String>,
    pub idle_glow: ReceptorIdleGlow,
}

/// Independent receptor artwork drawn after the press highlight.
#[derive(Debug, Clone)]
pub struct ReceptorOverlay<T> {
    pub slot: T,
    pub reverse: ReceptorReverseBehavior,
    pub before_target: bool,
}

#[derive(Debug, Clone)]
pub struct ItgRuntimeColumns<T> {
    pub notes: Vec<T>,
    pub note_layers: Vec<Arc<[T]>>,
    pub lift_note_layers: Vec<Arc<[T]>>,
    pub receptor_off: Vec<T>,
    pub receptor_glow: Vec<Option<T>>,
    pub receptor_idle_glow_layers: Vec<Option<T>>,
    pub receptor_overlays: Vec<Arc<[ReceptorOverlay<T>]>>,
    pub receptor_off_reverse: Vec<ReceptorReverseBehavior>,
    pub receptor_glow_reverse: Vec<ReceptorReverseBehavior>,
    pub receptor_idle_glow_reverse: Vec<ReceptorReverseBehavior>,
    pub receptor_step_behaviors: Vec<ReceptorStepBehaviors>,
    pub receptor_idle_glow: ReceptorIdleGlow,
    pub mines: Vec<Option<T>>,
    pub mine_layers: Vec<Arc<[T]>>,
    pub hold_columns: Vec<HoldVisuals<T>>,
    pub roll_columns: Vec<HoldVisuals<T>>,
    pub receptor_pulse_command: Option<String>,
}

pub struct ItgCompiledSpriteOps<T> {
    pub prepare_commands: fn(&mut HashMap<String, String>),
    pub load_texture: fn(&Path) -> Option<T>,
    pub load_frame: fn(&Path, usize) -> Option<T>,
    pub load_animated: fn(&Path, usize, usize, Option<&[usize]>, Option<&[f32]>, bool) -> Option<T>,
    pub load_all_frames: fn(&Path, Option<f32>, bool) -> Option<T>,
    pub apply_model: fn(&mut T, model::ItgModelSlotPlan),
    pub apply_model_draw: fn(&mut T, ModelDrawState, Arc<[ModelTweenSegment]>, ModelEffectState),
    pub apply_receptor_init: fn(&mut T, &str),
    pub apply_xy_rotation: fn(&mut T, Option<i32>, Option<i32>),
    pub apply_rotation: fn(&mut T, i32),
    pub apply_frame: fn(&mut T, usize),
    pub apply_state: fn(&mut T, &HashMap<String, String>),
    pub apply_masks: fn(&mut Vec<ItgResolvedSprite<T>>),
    pub apply_loader_command: fn(&mut [ItgResolvedSprite<T>], Option<&str>),
    pub apply_active_cmd: fn(&T, &HashMap<String, String>, &str) -> T,
    pub mine_fill_slots: fn(&[Option<T>]) -> Vec<Option<T>>,
    pub base_zoom: fn(&T) -> f32,
    pub model_info: fn(&T) -> (bool, [f32; 2]),
    pub texture_key: fn(&T) -> String,
}

impl<T> Clone for ItgCompiledSpriteOps<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ItgCompiledSpriteOps<T> {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItgHoldKind {
    Hold,
    Roll,
}

impl<T> Default for HoldVisualParts<T> {
    fn default() -> Self {
        Self {
            head_inactive: None,
            head_active: None,
            head_inactive_layers: None,
            head_active_layers: None,
            body_inactive: None,
            body_active: None,
            topcap_inactive: None,
            topcap_active: None,
            bottomcap_inactive: None,
            bottomcap_active: None,
        }
    }
}

impl<T> Default for HoldVisuals<T> {
    fn default() -> Self {
        Self {
            head_inactive: None,
            head_active: None,
            head_inactive_layers: None,
            head_active_layers: None,
            body_inactive: None,
            body_active: None,
            topcap_inactive: None,
            topcap_active: None,
            bottomcap_inactive: None,
            bottomcap_active: None,
            explosion: None,
            emitter: None,
        }
    }
}

impl ItgHoldKind {
    #[must_use]
    pub const fn head_inactive(self) -> &'static str {
        match self {
            Self::Hold => "Hold Head Inactive",
            Self::Roll => "Roll Head Inactive",
        }
    }

    #[must_use]
    pub const fn head_active(self) -> &'static str {
        match self {
            Self::Hold => "Hold Head Active",
            Self::Roll => "Roll Head Active",
        }
    }

    #[must_use]
    pub const fn body_inactive(self) -> &'static str {
        match self {
            Self::Hold => "Hold Body Inactive",
            Self::Roll => "Roll Body Inactive",
        }
    }

    #[must_use]
    pub const fn body_active(self) -> &'static str {
        match self {
            Self::Hold => "Hold Body Active",
            Self::Roll => "Roll Body Active",
        }
    }

    #[must_use]
    pub const fn topcap_inactive(self) -> &'static str {
        match self {
            Self::Hold => "Hold TopCap Inactive",
            Self::Roll => "Roll TopCap Inactive",
        }
    }

    #[must_use]
    pub const fn topcap_active(self) -> &'static str {
        match self {
            Self::Hold => "Hold TopCap Active",
            Self::Roll => "Roll TopCap Active",
        }
    }

    #[must_use]
    pub const fn bottomcap_inactive(self) -> &'static str {
        match self {
            Self::Hold => "Hold BottomCap Inactive",
            Self::Roll => "Roll BottomCap Inactive",
        }
    }

    #[must_use]
    pub const fn bottomcap_active(self) -> &'static str {
        match self {
            Self::Hold => "Hold BottomCap Active",
            Self::Roll => "Roll BottomCap Active",
        }
    }
}

pub fn itg_hold_visual_parts<T>(
    kind: ItgHoldKind,
    mut maps_head_to_tap: impl FnMut(&str) -> bool,
    mut resolve_head: impl FnMut(&str) -> (Option<T>, Option<Arc<[T]>>),
    mut resolve_single: impl FnMut(&str) -> Option<T>,
) -> HoldVisualParts<T> {
    let (head_inactive, head_inactive_layers) = if maps_head_to_tap(kind.head_inactive()) {
        (None, None)
    } else {
        resolve_head(kind.head_inactive())
    };
    let (head_active, head_active_layers) = if maps_head_to_tap(kind.head_active()) {
        (None, None)
    } else {
        resolve_head(kind.head_active())
    };
    HoldVisualParts {
        head_inactive,
        head_active,
        head_inactive_layers,
        head_active_layers,
        body_inactive: resolve_single(kind.body_inactive()),
        body_active: resolve_single(kind.body_active()),
        topcap_inactive: resolve_single(kind.topcap_inactive()),
        topcap_active: resolve_single(kind.topcap_active()),
        bottomcap_inactive: resolve_single(kind.bottomcap_inactive()),
        bottomcap_active: resolve_single(kind.bottomcap_active()),
    }
}

#[must_use]
pub fn itg_hold_head_layers<T: Clone>(layers: Vec<T>) -> (Option<T>, Option<Arc<[T]>>) {
    match layers.len() {
        0 => (None, None),
        1 => (layers.into_iter().next(), None),
        _ => (layers.first().cloned(), Some(Arc::from(layers))),
    }
}

pub fn itg_hold_visuals_from_parts<T: Clone>(parts: HoldVisualParts<T>) -> HoldVisuals<T> {
    let head_active_layers = if parts.head_active.is_some() {
        parts.head_active_layers
    } else {
        parts
            .head_active_layers
            .or_else(|| parts.head_inactive_layers.clone())
    };
    HoldVisuals {
        head_active: parts.head_active.or_else(|| parts.head_inactive.clone()),
        head_inactive: parts.head_inactive,
        head_inactive_layers: parts.head_inactive_layers,
        head_active_layers,
        body_active: parts.body_active.or_else(|| parts.body_inactive.clone()),
        body_inactive: parts.body_inactive,
        topcap_active: parts
            .topcap_active
            .or_else(|| parts.topcap_inactive.clone()),
        topcap_inactive: parts.topcap_inactive,
        bottomcap_active: parts
            .bottomcap_active
            .or_else(|| parts.bottomcap_inactive.clone()),
        bottomcap_inactive: parts.bottomcap_inactive,
        explosion: None,
        emitter: None,
    }
}

pub fn itg_roll_visuals_from_parts<T: Clone>(
    parts: HoldVisualParts<T>,
    hold: &HoldVisuals<T>,
) -> HoldVisuals<T> {
    let head_inactive_has_slot = parts.head_inactive.is_some();
    let head_active_has_slot = parts.head_active.is_some();
    let head_active_layers = if head_active_has_slot {
        parts.head_active_layers
    } else if head_inactive_has_slot {
        parts.head_inactive_layers.clone()
    } else {
        parts
            .head_active_layers
            .or_else(|| parts.head_inactive_layers.clone())
            .or_else(|| hold.head_active_layers.clone())
            .or_else(|| hold.head_inactive_layers.clone())
    };
    let head_inactive_layers = if head_inactive_has_slot {
        parts.head_inactive_layers
    } else {
        parts
            .head_inactive_layers
            .or_else(|| hold.head_inactive_layers.clone())
    };
    HoldVisuals {
        head_active: parts
            .head_active
            .or_else(|| parts.head_inactive.clone())
            .or_else(|| hold.head_active.clone())
            .or_else(|| hold.head_inactive.clone()),
        head_inactive: parts.head_inactive.or_else(|| hold.head_inactive.clone()),
        head_inactive_layers,
        head_active_layers,
        body_active: parts
            .body_active
            .or_else(|| parts.body_inactive.clone())
            .or_else(|| hold.body_active.clone())
            .or_else(|| hold.body_inactive.clone()),
        body_inactive: parts.body_inactive.or_else(|| hold.body_inactive.clone()),
        topcap_active: parts
            .topcap_active
            .or_else(|| parts.topcap_inactive.clone())
            .or_else(|| hold.topcap_active.clone())
            .or_else(|| hold.topcap_inactive.clone()),
        topcap_inactive: parts
            .topcap_inactive
            .or_else(|| hold.topcap_inactive.clone()),
        bottomcap_active: parts
            .bottomcap_active
            .or_else(|| parts.bottomcap_inactive.clone())
            .or_else(|| hold.bottomcap_active.clone())
            .or_else(|| hold.bottomcap_inactive.clone()),
        bottomcap_inactive: parts
            .bottomcap_inactive
            .or_else(|| hold.bottomcap_inactive.clone()),
        explosion: None,
        emitter: None,
    }
}

pub fn default_hold_visuals<T: Clone>(
    hold_columns: &[HoldVisuals<T>],
    roll_columns: &[HoldVisuals<T>],
    down_col: usize,
) -> (HoldVisuals<T>, HoldVisuals<T>) {
    let hold = hold_columns
        .get(down_col)
        .cloned()
        .or_else(|| hold_columns.first().cloned())
        .unwrap_or_default();
    let roll = roll_columns
        .get(down_col)
        .cloned()
        .or_else(|| roll_columns.first().cloned())
        .unwrap_or_else(|| HoldVisuals {
            head_inactive: hold.head_inactive.clone(),
            head_active: hold.head_active.clone(),
            head_inactive_layers: hold.head_inactive_layers.clone(),
            head_active_layers: hold.head_active_layers.clone(),
            body_inactive: hold.body_inactive.clone(),
            body_active: hold.body_active.clone(),
            topcap_inactive: hold.topcap_inactive.clone(),
            topcap_active: hold.topcap_active.clone(),
            bottomcap_inactive: hold.bottomcap_inactive.clone(),
            bottomcap_active: hold.bottomcap_active.clone(),
            explosion: None,
            emitter: None,
        });
    (hold, roll)
}

#[must_use]
pub fn default_tap_explosions<T: Clone>(
    tap_explosions_by_col: &[TapExplosionMap<T>],
    down_col: usize,
) -> TapExplosionMap<T> {
    tap_explosions_by_col
        .get(down_col)
        .filter(|by_window| !by_window.is_empty())
        .cloned()
        .or_else(|| {
            tap_explosions_by_col
                .iter()
                .find(|by_window| !by_window.is_empty())
                .cloned()
        })
        .unwrap_or_default()
}

#[must_use]
pub fn itg_is_common_fallback_hold_explosion_key(texture_key: &str) -> bool {
    deadlib_text::contains_ignore_ascii_case(
        texture_key.as_bytes(),
        b"noteskins/common/common/fallback hold explosion",
    )
}

#[must_use]
pub fn itg_is_common_noteskin_key(texture_key: &str) -> bool {
    deadlib_text::contains_ignore_ascii_case(texture_key.as_bytes(), b"noteskins/common/common/")
}

#[must_use]
pub fn itg_roll_explosion_should_use_hold(roll_key: &str, hold_key: &str) -> bool {
    itg_is_common_fallback_hold_explosion_key(roll_key) && !itg_is_common_noteskin_key(hold_key)
}

pub fn itg_roll_explosion_commands(
    actor_commands: Option<&HashMap<String, String>>,
    mut metric: impl FnMut(&str) -> Option<String>,
) -> Option<HashMap<String, String>> {
    actor_commands.cloned().or_else(|| {
        let mut metric_commands = HashMap::new();
        if let Some(v) = metric("RollOnCommand") {
            metric_commands.insert("rolloncommand".to_string(), v);
        }
        if let Some(v) = metric("RollOffCommand") {
            metric_commands.insert("rolloffcommand".to_string(), v);
        }
        (!metric_commands.is_empty()).then_some(metric_commands)
    })
}

pub fn itg_roll_explosion_from_resolved<T: Clone>(
    roll_blank: bool,
    roll_slot: Option<T>,
    hold_slot: Option<T>,
    mut texture_key: impl FnMut(&T) -> String,
    actor_commands: Option<&HashMap<String, String>>,
    metric: impl FnMut(&str) -> Option<String>,
    mut apply_commands: impl FnMut(&T, &HashMap<String, String>, &str) -> T,
) -> Option<T> {
    if roll_blank {
        return None;
    }
    let Some(roll_slot) = roll_slot else {
        return hold_slot;
    };
    let Some(hold_slot) = hold_slot else {
        return Some(roll_slot);
    };
    if !itg_roll_explosion_should_use_hold(&texture_key(&roll_slot), &texture_key(&hold_slot)) {
        return Some(roll_slot);
    }

    itg_roll_explosion_commands(actor_commands, metric)
        .map(|commands| apply_commands(&hold_slot, &commands, "rolloncommand"))
        .or(Some(hold_slot))
}

pub fn itg_roll_explosion_from_resolved_layers<T: Clone>(
    wrapper_layers: &[ItgResolvedSprite<T>],
    roll_blank: bool,
    roll_slot: Option<T>,
    hold_slot: Option<T>,
    texture_key: impl FnMut(&T) -> String,
    metric: impl FnMut(&str) -> Option<String>,
    apply_commands: impl FnMut(&T, &HashMap<String, String>, &str) -> T,
) -> Option<T> {
    let actor_commands = wrapper_layers
        .iter()
        .find(|sprite| sprite.commands.contains_key("rolloncommand"))
        .map(|sprite| &sprite.commands);
    itg_roll_explosion_from_resolved(
        roll_blank,
        roll_slot,
        hold_slot,
        texture_key,
        actor_commands,
        metric,
        apply_commands,
    )
}

pub fn itg_hold_explosion_from_resolved_layers<T: Clone>(
    wrapper_layers: &[ItgResolvedSprite<T>],
    source_layers: &[ItgResolvedSprite<T>],
    active_key: &str,
    element_hint: &str,
    blank: bool,
    fallback_slot: Option<T>,
    direct_slot: impl FnMut() -> Option<T>,
    wrapped_slots: impl FnMut() -> Vec<T>,
    mut apply_commands: impl FnMut(T, &HashMap<String, String>, &str) -> T,
) -> Option<T> {
    itg_hold_explosion_slot(
        wrapper_layers,
        source_layers,
        active_key,
        element_hint,
        blank,
        fallback_slot,
        |sprite, key| sprite.commands.contains_key(key),
        |sprite, hint| actor::element_contains_hint(&sprite.element, hint),
        |sprite| sprite.slot.clone(),
        |slot, sprite, key| apply_commands(slot, &sprite.commands, key),
        direct_slot,
        wrapped_slots,
    )
}

pub fn itg_mine_explosion_from_commands<T: Clone>(
    slot: T,
    commands: &HashMap<String, String>,
) -> Option<TapExplosion<T>> {
    let init_command = commands.get("initcommand").map(String::as_str);
    let [first, second] = itg_mine_explosion_command_refs(commands).map(|command| {
        command.and_then(|command| parse_explosion_animation_with_init(init_command, command))
    });
    match (first, second) {
        (None, None) => None,
        (Some(animation), None) | (None, Some(animation)) => {
            Some(TapExplosion::from_single(slot, animation))
        }
        (Some(animation), Some(second_animation)) => {
            Some(TapExplosion::from_pair(slot, animation, second_animation))
        }
    }
}

pub fn itg_hit_mine_explosion_from_slot<T: Clone>(
    slot: T,
    commands: Option<&HashMap<String, String>>,
    metric_command: Option<String>,
) -> TapExplosion<T> {
    let empty = HashMap::new();
    let commands = commands.unwrap_or(&empty);
    let command = commands
        .get("hitminecommand")
        .map(String::as_str)
        .or(metric_command.as_deref());
    TapExplosion::from_single(
        slot,
        command
            .map(|command| {
                // GhostArrowRow sends Judgment, Dim and HitMine to the loaded
                // actor. Init runs only at load; a fade does not seek its Sprite.
                parse_itg_tap_explosion_animation_commands(
                    commands,
                    ItgTapExplosionMode::Dim,
                    "hitminecommand",
                    command,
                )
            })
            .unwrap_or_default(),
    )
}

pub fn itg_tap_explosion_map_from_sources<T: Clone>(
    sources: impl IntoIterator<Item = ItgTapExplosionSource<T>>,
    metric_command: impl FnMut(ItgTapExplosionMode, &str) -> Option<String>,
) -> TapExplosionMap<T> {
    let (dim_sprites, bright_sprites) = itg_partition_tap_explosion_sources(sources);
    itg_tap_explosion_map_from_partitioned_sources(
        dim_sprites,
        bright_sprites,
        false,
        metric_command,
    )
}

fn itg_tap_explosion_map_from_partitioned_sources<T: Clone>(
    dim_sprites: Vec<ItgTapExplosionSource<T>>,
    bright_sprites: Vec<ItgTapExplosionSource<T>>,
    actor_sources: bool,
    metric_command: impl FnMut(ItgTapExplosionMode, &str) -> Option<String>,
) -> TapExplosionMap<T> {
    itg_tap_explosion_map_from_source_refs(
        &dim_sprites,
        &bright_sprites,
        actor_sources,
        metric_command,
    )
}

// Both public owned sources and construction-time borrowed sources use one
// selection algorithm, without copying either representation into another Vec.
trait TapSource<T> {
    fn view(&self) -> ItgTapExplosionSourceRef<'_, T>;
}

impl<T> TapSource<T> for ItgTapExplosionSource<T> {
    fn view(&self) -> ItgTapExplosionSourceRef<'_, T> {
        self.as_ref()
    }
}

impl<T> TapSource<T> for ItgTapExplosionSourceRef<'_, T> {
    fn view(&self) -> ItgTapExplosionSourceRef<'_, T> {
        ItgTapExplosionSourceRef {
            element: self.element,
            payload: self.payload,
            commands: self.commands,
            mode: self.mode,
        }
    }
}

#[derive(Clone, Copy)]
struct ItgTapExplosionMatch<'a, S> {
    source: &'a S,
    direct_command: Option<&'a str>,
}

#[inline]
fn itg_tap_explosion_source_match<'a, T: 'a, S: TapSource<T>>(
    source: &'a S,
    window: &str,
    command_key: &str,
    actor_sources: bool,
) -> Option<ItgTapExplosionMatch<'a, S>> {
    let view = source.view();
    let direct_command = view.commands.get(command_key).map(String::as_str);
    (actor_sources
        || direct_command.is_some()
        || view.matches_window(window)
        || view.is_generic_tap_explosion())
    .then_some(ItgTapExplosionMatch {
        source,
        direct_command,
    })
}

fn itg_tap_explosion_matches<'a, T: 'a, S: TapSource<T>>(
    sources: &'a [S],
    window: &str,
    command_key: &str,
    actor_sources: bool,
) -> SmallVec<[ItgTapExplosionMatch<'a, S>; 4]> {
    sources
        .iter()
        .filter_map(|source| {
            itg_tap_explosion_source_match(source, window, command_key, actor_sources)
        })
        .collect()
}

fn itg_tap_explosion_map_from_source_refs<T: Clone, S: TapSource<T>>(
    dim_sprites: &[S],
    bright_sprites: &[S],
    actor_sources: bool,
    mut metric_command: impl FnMut(ItgTapExplosionMode, &str) -> Option<String>,
) -> TapExplosionMap<T> {
    if dim_sprites.is_empty() && bright_sprites.is_empty() {
        return TapExplosionMap::new();
    }

    let mut tap_explosions = TapExplosionMap::new();
    for (window, key, metric_key) in [
        ("W1", "w1command", "W1Command"),
        ("W2", "w2command", "W2Command"),
        ("W3", "w3command", "W3Command"),
        ("W4", "w4command", "W4Command"),
        ("W5", "w5command", "W5Command"),
        ("Miss", "misscommand", "MissCommand"),
        ("Held", "heldcommand", "HeldCommand"),
    ] {
        // Player never sends Miss to GhostArrowRow. For other judgments the
        // actor tree receives Judgment, Bright/Dim, then the score command.
        if actor_sources && window == "Miss" {
            continue;
        }
        for mode in [ItgTapExplosionMode::Dim, ItgTapExplosionMode::Bright] {
            if !actor_sources && mode == ItgTapExplosionMode::Bright && bright_sprites.is_empty() {
                continue;
            }
            let (preferred, fallback_sprites) = match mode {
                ItgTapExplosionMode::Dim => (&dim_sprites, &bright_sprites),
                ItgTapExplosionMode::Bright => (&bright_sprites, &dim_sprites),
            };
            let preferred_matches =
                itg_tap_explosion_matches(preferred, window, key, actor_sources);
            let has_preferred = !preferred_matches.is_empty();
            if !actor_sources && mode == ItgTapExplosionMode::Bright && !has_preferred {
                continue;
            }
            let fallback_matches =
                itg_tap_explosion_matches(fallback_sprites, window, key, actor_sources);

            let mut layers = SmallVec::new();
            let mut add_source = |matched: &ItgTapExplosionMatch<'_, S>| {
                let source = matched.source.view();
                let fallback;
                let command = if let Some(command) = matched.direct_command {
                    command
                } else if actor_sources {
                    // GetMetricA calls have already been resolved into the
                    // actor's commands. A missing command is not a metric lookup.
                    ""
                } else {
                    let Some(command) = metric_command(source.mode, metric_key) else {
                        return;
                    };
                    fallback = command;
                    fallback.as_str()
                };
                let has_actor_event = actor_sources
                    && ["judgmentcommand", mode.command_key()].iter().any(|key| {
                        source
                            .commands
                            .get(*key)
                            .is_some_and(|value| !value.trim().is_empty())
                    });
                if command.trim().is_empty() && !has_actor_event {
                    return;
                }
                layers.push(TapExplosionLayer {
                    slot: source.payload.clone(),
                    animation: parse_itg_tap_explosion_animation_commands(
                        source.commands,
                        mode,
                        key,
                        command,
                    ),
                });
            };

            if has_preferred {
                for matched in preferred_matches.iter().chain(&fallback_matches) {
                    add_source(matched);
                }
            } else if fallback_matches.is_empty() {
                if let Some(source) = preferred.first().or_else(|| fallback_sprites.first()) {
                    add_source(&ItgTapExplosionMatch {
                        source,
                        direct_command: source.view().commands.get(key).map(String::as_str),
                    });
                }
            } else {
                for matched in &fallback_matches {
                    add_source(matched);
                }
            }
            if let Some(explosion) = TapExplosion::from_inline_layers(layers) {
                tap_explosions.insert_window(itg_tap_explosion_key(window, mode), explosion);
            }
        }
    }
    tap_explosions
}

#[inline]
fn push_tap_explosion_source<T>(
    source: ItgTapExplosionSource<T>,
    dim_sources: &mut Vec<ItgTapExplosionSource<T>>,
    bright_sources: &mut Vec<ItgTapExplosionSource<T>>,
) {
    match source.mode {
        ItgTapExplosionMode::Dim => dim_sources.push(source),
        ItgTapExplosionMode::Bright => bright_sources.push(source),
    }
}

fn itg_partition_tap_explosion_layers<L, T>(
    explosion_layers: &[L],
    mut layer_has_tap_command: impl FnMut(&L) -> bool,
    mut direct_layers: impl FnMut(ItgTapExplosionMode) -> Vec<L>,
    mut source_from_layer: impl FnMut(&L) -> ItgTapExplosionSource<T>,
) -> (
    Vec<ItgTapExplosionSource<T>>,
    Vec<ItgTapExplosionSource<T>>,
    bool,
) {
    let mut dim_sources = Vec::new();
    let mut bright_sources = Vec::new();
    let mut has_actor_sources = false;
    for layer in explosion_layers {
        if layer_has_tap_command(layer) {
            has_actor_sources = true;
            // GhostArrowRow broadcasts to the tree without reordering actors
            // for Bright/Dim. Keep authored draw order in one source list.
            dim_sources.push(source_from_layer(layer));
        }
    }

    if !has_actor_sources {
        for mode in [ItgTapExplosionMode::Dim, ItgTapExplosionMode::Bright] {
            for layer in direct_layers(mode) {
                push_tap_explosion_source(
                    source_from_layer(&layer),
                    &mut dim_sources,
                    &mut bright_sources,
                );
            }
        }
    }
    (dim_sources, bright_sources, has_actor_sources)
}

pub fn itg_tap_explosion_map_from_layers<L, T: Clone>(
    explosion_layers: &[L],
    mut layer_has_tap_command: impl FnMut(&L) -> bool,
    mut direct_layers: impl FnMut(ItgTapExplosionMode) -> Vec<L>,
    mut source_from_layer: impl FnMut(&L) -> ItgTapExplosionSource<T>,
    metric_command: impl FnMut(ItgTapExplosionMode, &str) -> Option<String>,
) -> TapExplosionMap<T> {
    let (dim_sources, bright_sources, actor_sources) = itg_partition_tap_explosion_layers(
        explosion_layers,
        &mut layer_has_tap_command,
        &mut direct_layers,
        &mut source_from_layer,
    );
    itg_tap_explosion_map_from_partitioned_sources(
        dim_sources,
        bright_sources,
        actor_sources,
        metric_command,
    )
}

pub fn itg_tap_explosion_map_from_resolved_layers<T: Clone>(
    explosion_layers: &[ItgResolvedSprite<T>],
    mut direct_layers: impl FnMut(&str) -> Vec<ItgResolvedSprite<T>>,
    metric_command: impl FnMut(ItgTapExplosionMode, &str) -> Option<String>,
) -> TapExplosionMap<T> {
    tap_explosion_map_from_layers(
        explosion_layers,
        |element| SmallVec::from_iter([direct_layers(element)]),
        metric_command,
    )
}

fn tap_explosion_map_from_layers<T: Clone, S: AsRef<[ItgResolvedSprite<T>]>>(
    explosion_layers: &[ItgResolvedSprite<T>],
    mut direct_layers: impl FnMut(&str) -> SmallVec<[S; 2]>,
    metric_command: impl FnMut(ItgTapExplosionMode, &str) -> Option<String>,
) -> TapExplosionMap<T> {
    let direct_dim;
    let direct_bright;
    let mut dim = SmallVec::<[_; 4]>::new();
    let mut bright = SmallVec::<[_; 4]>::new();
    fn add<'a, T>(
        sprite: &'a ItgResolvedSprite<T>,
        dim: &mut SmallVec<[ItgTapExplosionSourceRef<'a, T>; 4]>,
        bright: &mut SmallVec<[ItgTapExplosionSourceRef<'a, T>; 4]>,
    ) {
        let source = ItgTapExplosionSourceRef::new(&sprite.element, &sprite.slot, &sprite.commands);
        match source.mode {
            ItgTapExplosionMode::Dim => dim.push(source),
            ItgTapExplosionMode::Bright => bright.push(source),
        }
    }
    // Keep direct fallback storage alive until its borrowed sources are consumed.
    // Resolve both modes in the original order, only when no actor has a tap command.
    let actor_sources = explosion_layers
        .iter()
        .any(|sprite| itg_has_tap_explosion_command(&sprite.commands));
    if actor_sources {
        for sprite in explosion_layers {
            if itg_has_tap_explosion_command(&sprite.commands) {
                dim.push(ItgTapExplosionSourceRef::new(
                    &sprite.element,
                    &sprite.slot,
                    &sprite.commands,
                ));
            }
        }
    } else {
        direct_dim = direct_layers("Tap Explosion Dim");
        direct_bright = direct_layers("Tap Explosion Bright");
        for sprite in direct_dim
            .iter()
            .chain(&direct_bright)
            .flat_map(AsRef::as_ref)
        {
            add(sprite, &mut dim, &mut bright);
        }
    }
    itg_tap_explosion_map_from_source_refs(&dim, &bright, actor_sources, metric_command)
}

pub fn itg_direct_tap_explosion_resolved_layers<T>(
    base_element: &str,
    base_blank: bool,
    is_blank: impl FnMut(&str) -> bool,
    resolve_element: impl FnMut(&str) -> Vec<ItgResolvedSprite<T>>,
) -> Vec<ItgResolvedSprite<T>> {
    itg_direct_tap_explosion_layers(base_element, base_blank, is_blank, resolve_element)
}

pub fn itg_hit_mine_explosion_from_layers<T: Clone>(
    layers: &[ItgResolvedSprite<T>],
    direct_fallback: impl FnMut() -> Option<T>,
    actor_fallback: impl FnMut() -> Option<T>,
    metric_command: Option<String>,
) -> Option<TapExplosion<T>> {
    let (source, slot) = itg_hit_mine_explosion_slot(
        layers,
        |sprite| itg_has_hit_mine_command(&sprite.commands),
        |sprite| itg_is_hit_mine_explosion_element(&sprite.element),
        |sprite| sprite.slot.clone(),
        direct_fallback,
        actor_fallback,
    );
    source
        .and_then(|source| itg_mine_explosion_from_commands(source.slot.clone(), &source.commands))
        .or_else(|| {
            slot.map(|slot| {
                itg_hit_mine_explosion_from_slot(
                    slot,
                    source.map(|sprite| &sprite.commands),
                    metric_command,
                )
            })
        })
}

pub fn itg_tap_note_layers<T>(mut layers: Vec<T>, fallback: impl FnOnce() -> Option<T>) -> Vec<T> {
    if layers.is_empty()
        && let Some(fallback) = fallback()
    {
        layers.push(fallback);
    }
    layers
}

fn sort_tap_note_layers<T>(layers: &mut [T], mut layer_info: impl FnMut(&T) -> (bool, [f32; 2])) {
    // A Model's meshes already follow authored material order. UV motion must
    // not move an animated material in front of its border/overlay meshes.
    if layers.len() > 1 && !layers.iter().all(|layer| layer_info(layer).0) {
        layers.sort_by_key(|layer| {
            let (has_model, uv_velocity) = layer_info(layer);
            if !has_model {
                2
            } else if uv_velocity[0].abs() > f32::EPSILON || uv_velocity[1].abs() > f32::EPSILON {
                0
            } else {
                1
            }
        });
    }
}

fn shared_tap_note_layers<T: Clone>(layers: &[T]) -> Arc<[T]> {
    Arc::from(layers)
}

pub fn itg_tap_note_column<T: Clone>(
    mut layers: Vec<T>,
    quantizations: usize,
    layer_info: impl FnMut(&T) -> (bool, [f32; 2]),
) -> Option<ItgTapNoteColumn<T>> {
    sort_tap_note_layers(&mut layers, layer_info);
    let base = layers.first()?.clone();
    let notes = (0..quantizations).map(|_| layers[0].clone()).collect();
    let note_layers = if quantizations == 0 {
        Vec::new()
    } else {
        let shared = shared_tap_note_layers(&layers);
        vec![shared; quantizations]
    };
    Some(ItgTapNoteColumn {
        notes,
        note_layers,
        layers,
        base,
    })
}

struct PreparedTapNoteColumn<T> {
    shared_layers: Arc<[T]>,
}

fn emit_tap_note_column<T: Clone>(
    mut layers: Vec<T>,
    quantizations: usize,
    layer_info: impl FnMut(&T) -> (bool, [f32; 2]),
    notes: &mut Vec<T>,
    note_layers: &mut Vec<Arc<[T]>>,
) -> Option<PreparedTapNoteColumn<T>> {
    sort_tap_note_layers(&mut layers, layer_info);
    let first = layers.first()?;
    notes.extend((0..quantizations).map(|_| first.clone()));
    // These resolved slots are owned by this column. Move them into shared
    // storage instead of cloning every slot's Arc handles and fresh identity.
    let shared_layers: Arc<[T]> = layers.into();
    note_layers.extend((0..quantizations).map(|_| Arc::clone(&shared_layers)));
    Some(PreparedTapNoteColumn { shared_layers })
}

pub fn itg_resolved_slots_with_model_draw<T>(
    sprites: impl IntoIterator<Item = ItgResolvedSprite<T>>,
    mut apply: impl FnMut(&mut T, ModelDrawState, Arc<[ModelTweenSegment]>, ModelEffectState),
) -> Vec<T> {
    sprites
        .into_iter()
        .map(|mut sprite| {
            let (draw, timeline, effect) = model_draw_program(&sprite.commands);
            apply(&mut sprite.slot, draw, timeline, effect);
            sprite.slot
        })
        .collect()
}

fn slots_with_model_draw<T: Clone>(
    sprites: &[ItgResolvedSprite<T>],
    mut apply: impl FnMut(&mut T, ModelDrawState, Arc<[ModelTweenSegment]>, ModelEffectState),
) -> Vec<T> {
    sprites
        .iter()
        .map(|sprite| {
            let (draw, timeline, effect) = model_draw_program(&sprite.commands);
            let mut slot = sprite.slot.clone();
            apply(&mut slot, draw, timeline, effect);
            slot
        })
        .collect()
}

pub fn itg_apply_loader_command<T>(
    sprites: &mut [ItgResolvedSprite<T>],
    command: Option<&str>,
    mut apply: impl FnMut(&mut T, &str),
) {
    let Some(command) = command.filter(|cmd| !cmd.trim().is_empty()) else {
        return;
    };
    for sprite in sprites {
        apply(&mut sprite.slot, command);
    }
}

pub fn itg_apply_child_actor_commands<T>(
    sprites: &mut [ItgResolvedSprite<T>],
    frame_override: Option<usize>,
    command_sets: &[&HashMap<String, String>],
    mut apply_frame: impl FnMut(&mut T, usize),
    mut apply_state: impl FnMut(&mut T, &HashMap<String, String>),
) {
    for sprite in sprites {
        if let Some(frame) = frame_override {
            apply_frame(&mut sprite.slot, frame);
        }
        if sprite.commands.contains_key(actor::ITG_ACTOR_FRAME_CHILD)
            && (itg_has_tap_explosion_command(&sprite.commands)
                || sprite.commands.contains_key("holdingoncommand")
                || sprite.commands.contains_key("rolloncommand"))
        {
            // A wrapper on an ActorFrame changes the frame's commands, not
            // its Sprite children's Init or event commands. GhostArrowRow
            // sends judgments and Holding/Roll commands through both actors.
            let mut parents: Vec<HashMap<String, String>> = sprite
                .commands
                .get(actor::ITG_PARENT_COMMANDS)
                .and_then(|value| deadlib_serialize::json::decode_str(value).ok())
                .unwrap_or_default();
            let mut parent = HashMap::new();
            for commands in command_sets {
                parent.extend(
                    commands
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
            }
            if !parent.is_empty() {
                parents.push(parent);
                sprite.commands.insert(
                    actor::ITG_PARENT_COMMANDS.into(),
                    deadlib_serialize::json::to_string(&parents),
                );
            }
        } else {
            for commands in command_sets {
                for (key, value) in *commands {
                    sprite.commands.insert(key.clone(), value.clone());
                }
            }
        }
        apply_state(&mut sprite.slot, &sprite.commands);
    }
}

pub fn itg_slot_with_active_model_draw<T: Clone>(
    slot: &T,
    commands: &HashMap<String, String>,
    active_key: &str,
    mut apply: impl FnMut(&mut T, ModelDrawState, Arc<[ModelTweenSegment]>, ModelEffectState),
) -> T {
    let mut out = slot.clone();
    let (draw, timeline, effect) = model_draw_program_from_scripts([
        commands.get("initcommand").map(String::as_str),
        commands.get(active_key).map(String::as_str),
    ]);
    apply(&mut out, draw, timeline, effect);
    out
}

pub fn itg_first_resolved_slot_or_fallback<T>(
    sprites: impl IntoIterator<Item = ItgResolvedSprite<T>>,
    blank: bool,
    fallback: impl FnOnce() -> Option<T>,
) -> Option<T> {
    sprites
        .into_iter()
        .next()
        .map(|sprite| sprite.slot)
        .or_else(|| (!blank).then(fallback).flatten())
}

pub fn itg_load_sprite_decl_slot<T>(
    data: &itg::NoteskinData,
    sprite: &actor::ItgLuaSpriteDecl,
    arg0_path: Option<&Path>,
    default_anim_is_beat: bool,
    mut load_texture: impl FnMut(&Path) -> Option<T>,
    mut load_frame: impl FnMut(&Path, usize) -> Option<T>,
    mut load_animated: impl FnMut(
        &Path,
        usize,
        usize,
        Option<&[usize]>,
        Option<&[f32]>,
        bool,
    ) -> Option<T>,
    mut load_all_frames: impl FnMut(&Path, Option<f32>, bool) -> Option<T>,
) -> Option<T> {
    let texture_path = itg::resolve_texture_expr(data, &sprite.texture_expr, arg0_path)?;
    let anim_is_beat = crate::script::sprite_animation_is_beat_based(
        &sprite.commands,
        default_anim_is_beat && !sprite.commands.contains_key(actor::ITG_ACTOR_FRAME_CHILD),
    );
    if sprite.frame_count > 1 {
        load_animated(
            &texture_path,
            sprite.frame0,
            sprite.frame_count,
            sprite.frame_indices.as_deref(),
            sprite.frame_delays.as_deref(),
            anim_is_beat,
        )
        .or_else(|| load_frame(&texture_path, sprite.frame0))
        .or_else(|| load_texture(&texture_path))
    } else if sprite.frame0 == 0 && sprite.frame_indices.is_none() && sprite.frame_delays.is_none()
    {
        // Sprite::LoadStatesFromTexture creates sequential 0.1-second states
        // when the actor does not supply its own Frames/FrameNNNN table.
        load_all_frames(&texture_path, Some(0.1), false)
            .or_else(|| load_frame(&texture_path, 0))
            .or_else(|| load_texture(&texture_path))
    } else {
        load_frame(&texture_path, sprite.frame0).or_else(|| load_texture(&texture_path))
    }
}

pub fn itg_resolve_sprite_decl<T>(
    data: &itg::NoteskinData,
    element: &str,
    sprite: actor::ItgLuaSpriteDecl,
    arg0_path: Option<&Path>,
    default_anim_is_beat: bool,
    rotation_z: Option<i32>,
    load_texture: impl FnMut(&Path) -> Option<T>,
    load_frame: impl FnMut(&Path, usize) -> Option<T>,
    load_animated: impl FnMut(&Path, usize, usize, Option<&[usize]>, Option<&[f32]>, bool) -> Option<T>,
    load_all_frames: impl FnMut(&Path, Option<f32>, bool) -> Option<T>,
    mut apply_rotation: impl FnMut(&mut T, i32),
    mut apply_state: impl FnMut(&mut T, &HashMap<String, String>),
) -> Option<ItgResolvedSprite<T>> {
    let mut slot = itg_load_sprite_decl_slot(
        data,
        &sprite,
        arg0_path,
        default_anim_is_beat,
        load_texture,
        load_frame,
        load_animated,
        load_all_frames,
    )?;
    let frame_rotation = sprite
        .commands
        .get(actor::ITG_FRAME_ROTATION_Z)
        .and_then(|value| value.parse::<f32>().ok());
    if rotation_z.is_some() || frame_rotation.is_some() {
        // Loader and parent-frame rotations share ITG's y-down convention.
        // Retain their sum apart from the child's Init/tweens; presentation
        // converts the stored base rotation to y-up exactly once.
        apply_rotation(
            &mut slot,
            rotation_z.unwrap_or(0) + frame_rotation.unwrap_or(0.0).round() as i32,
        );
    }
    apply_state(&mut slot, &sprite.commands);
    Some(ItgResolvedSprite {
        element: element.to_string(),
        slot,
        commands: sprite.commands,
    })
}

pub fn itg_resolve_model_decl<T>(
    data: &itg::NoteskinData,
    button: &str,
    element: &str,
    model_decl: actor::ItgLuaModelDecl,
    arg0_path: Option<&Path>,
    rotation_z: Option<i32>,
    mut load_texture: impl FnMut(&Path) -> Option<T>,
    mut load_frame: impl FnMut(&Path, usize) -> Option<T>,
    mut apply_model: impl FnMut(&mut T, model::ItgModelSlotPlan),
    mut apply_rotation: impl FnMut(&mut T, i32),
) -> Vec<ItgResolvedSprite<T>> {
    let model_path = model_decl
        .meshes_expr
        .as_deref()
        .or(model_decl.materials_expr.as_deref())
        .or(model_decl.texture_expr.as_deref())
        .and_then(|expr| itg::resolve_texture_expr(data, expr, arg0_path));
    let Some(model_path) = model_path else {
        return Vec::new();
    };
    let resolve_piece = |name, expr: Option<&str>| match expr {
        None => Some(model_path.clone()),
        Some(expr) => {
            let path = itg::resolve_texture_expr(data, expr, arg0_path);
            if path.is_none() {
                deadlib_log::warn!("noteskin model '{button} {element}' could not resolve {name}={expr}");
            }
            path
        }
    };
    // An explicitly declared piece is authoritative, including when it fails
    // to resolve. Never substitute the mesh file for missing materials/bones.
    let Some(materials_path) = resolve_piece("Materials", model_decl.materials_expr.as_deref()) else {
        return Vec::new();
    };
    let Some(bones_path) = resolve_piece("Bones", model_decl.bones_expr.as_deref()) else {
        return Vec::new();
    };

    let (draw, timeline, effect) = model_draw_program(&model_decl.commands);
    let model_auto_rot = model::itg_parse_milkshape_model_auto_rot(&bones_path);
    if let Some(model_layers) =
        model::itg_parse_milkshape_model_layers(data, &model_path, &materials_path)
    {
        let mut out = Vec::new();
        for layer in model_layers {
            let mut slot = load_frame(&layer.texture.texture_path, model_decl.frame0)
                .or_else(|| load_texture(&layer.texture.texture_path));
            let Some(mut slot) = slot.take() else {
                continue;
            };
            apply_model(
                &mut slot,
                model::ItgModelSlotPlan::from_layer(
                    layer,
                    draw,
                    Arc::clone(&timeline),
                    effect,
                    model_auto_rot.as_ref(),
                ),
            );
            if let Some(rotation_z) = rotation_z {
                apply_rotation(&mut slot, rotation_z);
            }
            out.push(ItgResolvedSprite {
                element: element.to_string(),
                slot,
                commands: model_decl.commands.clone(),
            });
        }
        return out;
    }

    if model_decl.meshes_expr.is_some() || model_decl.materials_expr.is_some() {
        deadlib_log::warn!(
            "noteskin model '{}' for '{button} {element}' could not load declared materials '{}'",
            model_path.display(),
            materials_path.display()
        );
        return Vec::new();
    }

    // Retain the legacy Texture-only sprite declaration, without reopening a
    // failed mesh/material pair through the single-file model loader.
    let Some(model_texture) = model::itg_resolve_model_texture_path(data, &materials_path) else {
        deadlib_log::warn!(
            "noteskin model '{}' for '{button} {element}' did not resolve a texture fallback",
            model_path.display()
        );
        return Vec::new();
    };
    let mut slot = load_frame(&model_texture.texture_path, model_decl.frame0)
        .or_else(|| load_texture(&model_texture.texture_path));
    let Some(mut slot) = slot.take() else {
        return Vec::new();
    };
    apply_model(
        &mut slot,
        model::ItgModelSlotPlan::from_texture(
            None,
            model_texture,
            draw,
            timeline,
            effect,
            model_auto_rot.as_ref(),
        ),
    );
    if let Some(rotation_z) = rotation_z {
        apply_rotation(&mut slot, rotation_z);
    }
    vec![ItgResolvedSprite {
        element: element.to_string(),
        slot,
        commands: model_decl.commands,
    }]
}

pub fn itg_resolve_path_ref_decl<T>(
    data: &itg::NoteskinData,
    path_ref: actor::ItgLuaPathRefDecl,
    arg0_path: Option<&Path>,
    mut resolve_file: impl FnMut(&Path, Option<&Path>) -> Vec<ItgResolvedSprite<T>>,
    apply_frame: impl FnMut(&mut T, usize),
    apply_state: impl FnMut(&mut T, &HashMap<String, String>),
) -> Vec<ItgResolvedSprite<T>> {
    let Some(path) = itg::resolve_texture_expr(data, &path_ref.path_expr, arg0_path) else {
        return Vec::new();
    };
    let path_ref_arg = path_ref
        .arg_expr
        .as_deref()
        .and_then(|expr| itg::resolve_texture_expr(data, expr, arg0_path));
    let mut child = resolve_file(&path, path_ref_arg.as_deref());
    itg_apply_child_actor_commands(
        &mut child,
        path_ref.frame_override,
        &[&path_ref.commands],
        apply_frame,
        apply_state,
    );
    child
}

pub fn itg_resolve_ref_decl<T>(
    data: &itg::NoteskinData,
    button: &str,
    steps_type: &str,
    reference: actor::ItgLuaRefDecl,
    arg0_path: Option<&Path>,
    mut resolve_element: impl FnMut(&str, &str) -> Vec<ItgResolvedSprite<T>>,
    apply_frame: impl FnMut(&mut T, usize),
    apply_state: impl FnMut(&mut T, &HashMap<String, String>),
) -> Vec<ItgResolvedSprite<T>> {
    if reference
        .condition_expr
        .as_deref()
        .is_some_and(|condition| !actor::actor_condition_matches(condition, button, steps_type))
    {
        return Vec::new();
    }
    let child_button = reference.button_override.as_deref().unwrap_or(button);
    let wrapper_commands = reference
        .wrapper_expr
        .as_deref()
        .and_then(|expr| itg::resolve_texture_expr(data, expr, arg0_path))
        .and_then(|path| actor::parse_wrapper_commands_from_file(&path, &data.metrics))
        .unwrap_or_default();
    let mut child = resolve_element(child_button, &reference.element);
    itg_apply_child_actor_commands(
        &mut child,
        reference.frame_override,
        &[&wrapper_commands, &reference.commands],
        apply_frame,
        apply_state,
    );
    child
}

pub fn itg_resolve_actor_file_compiled<T>(
    data: &itg::NoteskinData,
    compiled_actors: &compiled::CompiledActors,
    button: &str,
    element: &str,
    color: Option<Quantization>,
    steps_type: &str,
    path: &Path,
    rotation_x: Option<i32>,
    rotation_y: Option<i32>,
    rotation_z: Option<i32>,
    depth: usize,
    visiting: &mut HashSet<String>,
    arg0_path: Option<&Path>,
    mut prepare_commands: impl FnMut(&mut HashMap<String, String>),
    mut load_texture: impl FnMut(&Path) -> Option<T>,
    mut load_frame: impl FnMut(&Path, usize) -> Option<T>,
    mut load_animated: impl FnMut(
        &Path,
        usize,
        usize,
        Option<&[usize]>,
        Option<&[f32]>,
        bool,
    ) -> Option<T>,
    mut load_all_frames: impl FnMut(&Path, Option<f32>, bool) -> Option<T>,
    mut apply_model: impl FnMut(&mut T, model::ItgModelSlotPlan),
    mut apply_xy_rotation: impl FnMut(&mut T, Option<i32>, Option<i32>),
    mut apply_rotation: impl FnMut(&mut T, i32),
    mut apply_frame: impl FnMut(&mut T, usize),
    mut apply_state: impl FnMut(&mut T, &HashMap<String, String>),
    mut resolve_file: impl FnMut(
        &Path,
        Option<&Path>,
        &mut HashSet<String>,
    ) -> Vec<ItgResolvedSprite<T>>,
    mut resolve_element: impl FnMut(&str, &str, &mut HashSet<String>) -> Vec<ItgResolvedSprite<T>>,
) -> Vec<ItgResolvedSprite<T>> {
    if depth > compiled::ACTOR_FILE_RECURSION_MAX_DEPTH {
        deadlib_log::warn!(
            "noteskin lua file recursion depth exceeded at '{}' for '{button} {element}'",
            path.display()
        );
        return Vec::new();
    }

    if !actor::is_lua_path(path) {
        let Some(mut slot) = load_all_frames(path, Some(0.1), false)
            .or_else(|| load_frame(path, 0))
            .or_else(|| load_texture(path))
        else {
            return Vec::new();
        };
        if let Some(rotation_z) = rotation_z {
            apply_rotation(&mut slot, rotation_z);
        }
        apply_xy_rotation(&mut slot, rotation_x, rotation_y);
        return vec![ItgResolvedSprite {
            element: element.to_string(),
            slot,
            commands: HashMap::new(),
        }];
    }

    let path_key = compiled::actor_file_visit_key(path);
    if !visiting.insert(path_key.clone()) {
        deadlib_log::warn!(
            "noteskin lua file recursion loop detected at '{}' for '{button} {element}'",
            path.display()
        );
        return Vec::new();
    }

    let Some(mut decl) =
        compiled_actors.decl_for_path(&data.search_dirs, path, Some(button), color)
    else {
        deadlib_log::warn!("compiled noteskin actors are missing '{}'", path.display());
        visiting.remove(&path_key);
        return Vec::new();
    };

    for commands in decl
        .sprites
        .iter_mut()
        .map(|s| &mut s.commands)
        .chain(decl.models.iter_mut().map(|s| &mut s.commands))
        .chain(decl.path_refs.iter_mut().map(|s| &mut s.commands))
        .chain(decl.refs.iter_mut().map(|s| &mut s.commands))
    {
        prepare_commands(commands);
    }
    let mut out = Vec::new();
    let default_anim_is_beat = itg::animation_is_beat_based(data);
    for sprite in decl.sprites {
        if let Some(sprite) = itg_resolve_sprite_decl(
            data,
            element,
            sprite,
            arg0_path,
            default_anim_is_beat,
            rotation_z,
            &mut load_texture,
            &mut load_frame,
            &mut load_animated,
            &mut load_all_frames,
            &mut apply_rotation,
            &mut apply_state,
        ) {
            out.push(sprite);
        }
    }
    for model in decl.models {
        out.extend(itg_resolve_model_decl(
            data,
            button,
            element,
            model,
            arg0_path,
            rotation_z,
            &mut load_texture,
            &mut load_frame,
            &mut apply_model,
            &mut apply_rotation,
        ));
    }
    for path_ref in decl.path_refs {
        out.extend(itg_resolve_path_ref_decl(
            data,
            path_ref,
            arg0_path,
            |path, path_ref_arg| resolve_file(path, path_ref_arg, visiting),
            &mut apply_frame,
            &mut apply_state,
        ));
    }
    for reference in decl.refs {
        out.extend(itg_resolve_ref_decl(
            data,
            button,
            steps_type,
            reference,
            arg0_path,
            |child_button, child_element| resolve_element(child_button, child_element, visiting),
            &mut apply_frame,
            &mut apply_state,
        ));
    }

    if rotation_x.is_some() || rotation_y.is_some() {
        for sprite in &mut out {
            apply_xy_rotation(&mut sprite.slot, rotation_x, rotation_y);
        }
    }

    visiting.remove(&path_key);
    out
}

pub fn itg_first_actor_sprite_slot<T>(
    data: &itg::NoteskinData,
    compiled_actors: &compiled::CompiledActors,
    path: &Path,
    mut load_texture: impl FnMut(&Path) -> Option<T>,
    mut load_frame: impl FnMut(&Path, usize) -> Option<T>,
    mut load_animated: impl FnMut(
        &Path,
        usize,
        usize,
        Option<&[usize]>,
        Option<&[f32]>,
        bool,
    ) -> Option<T>,
    mut load_all_frames: impl FnMut(&Path, Option<f32>, bool) -> Option<T>,
) -> Option<T> {
    if !actor::is_lua_path(path) {
        return load_all_frames(path, Some(0.1), false).or_else(|| load_texture(path));
    }

    let decl = compiled_actors.decl_for_path_ref(&data.search_dirs, path)?;
    let default_anim_is_beat = itg::animation_is_beat_based(data);
    for sprite in &decl.sprites {
        let slot = itg_load_sprite_decl_slot(
            data,
            sprite,
            None,
            default_anim_is_beat,
            &mut load_texture,
            &mut load_frame,
            &mut load_animated,
            &mut load_all_frames,
        );
        if let Some(slot) = slot {
            return Some(slot);
        }
    }
    None
}

#[must_use]
pub fn itg_first_actor_sprite_slot_with_ops<T>(
    data: &itg::NoteskinData,
    compiled_actors: &compiled::CompiledActors,
    path: &Path,
    ops: ItgCompiledSpriteOps<T>,
) -> Option<T> {
    itg_first_actor_sprite_slot(
        data,
        compiled_actors,
        path,
        ops.load_texture,
        ops.load_frame,
        ops.load_animated,
        ops.load_all_frames,
    )
}

pub fn itg_resolve_actor_sprites_compiled<T>(
    data: &itg::NoteskinData,
    compiled: &compiled::CompiledLoader,
    button: &str,
    element: &str,
    mut resolve_file: impl FnMut(
        &Path,
        Option<i32>,
        Option<i32>,
        Option<i32>,
        usize,
        &mut HashSet<String>,
        Option<&Path>,
    ) -> Vec<ItgResolvedSprite<T>>,
    mut apply_loader_command: impl FnMut(&mut [ItgResolvedSprite<T>], Option<&str>),
) -> Vec<ItgResolvedSprite<T>> {
    let mut visiting = HashSet::new();
    itg_resolve_actor_sprites_inner_compiled(
        data,
        compiled,
        button,
        element,
        None,
        0,
        &mut visiting,
        &mut resolve_file,
        &mut apply_loader_command,
    )
}

pub fn itg_resolve_actor_sprites_inner_compiled<T>(
    data: &itg::NoteskinData,
    compiled: &compiled::CompiledLoader,
    button: &str,
    element: &str,
    color: Option<Quantization>,
    depth: usize,
    visiting: &mut HashSet<String>,
    mut resolve_file: impl FnMut(
        &Path,
        Option<i32>,
        Option<i32>,
        Option<i32>,
        usize,
        &mut HashSet<String>,
        Option<&Path>,
    ) -> Vec<ItgResolvedSprite<T>>,
    mut apply_loader_command: impl FnMut(&mut [ItgResolvedSprite<T>], Option<&str>),
) -> Vec<ItgResolvedSprite<T>> {
    if depth > compiled::ACTOR_RECURSION_MAX_DEPTH {
        deadlib_log::warn!("noteskin lua actor recursion depth exceeded at '{button} {element}'");
        return Vec::new();
    }

    let visit_key = compiled::actor_visit_key(button, element);
    if !visiting.insert(visit_key.clone()) {
        deadlib_log::warn!("noteskin lua actor recursion loop detected at '{button} {element}'");
        return Vec::new();
    }

    let request = compiled.load_request_color_ref(button, element, color);
    if request.blank {
        visiting.remove(&visit_key);
        return Vec::new();
    }
    let path = data.resolve_path(request.load_button, request.load_element);
    let Some(path) = path else {
        visiting.remove(&visit_key);
        return Vec::new();
    };

    let mut out = resolve_file(
        &path,
        request.rotation_x,
        request.rotation_y,
        request.rotation_z,
        depth,
        visiting,
        None,
    );
    apply_loader_command(&mut out, request.init_command);

    visiting.remove(&visit_key);
    out
}

#[must_use]
pub fn itg_resolve_actor_sprites_with_ops_compiled<T>(
    data: &itg::NoteskinData,
    compiled: &compiled::CompiledLoader,
    compiled_actors: &compiled::CompiledActors,
    button: &str,
    element: &str,
    color: Option<Quantization>,
    steps_type: &str,
    ops: ItgCompiledSpriteOps<T>,
) -> Vec<ItgResolvedSprite<T>> {
    let mut visiting = HashSet::new();
    itg_resolve_actor_sprites_with_ops_inner(
        data,
        compiled,
        compiled_actors,
        button,
        element,
        color,
        steps_type,
        0,
        &mut visiting,
        &ops,
    )
}

fn itg_resolve_actor_sprites_with_ops_inner<T>(
    data: &itg::NoteskinData,
    compiled: &compiled::CompiledLoader,
    compiled_actors: &compiled::CompiledActors,
    button: &str,
    element: &str,
    color: Option<Quantization>,
    steps_type: &str,
    depth: usize,
    visiting: &mut HashSet<String>,
    ops: &ItgCompiledSpriteOps<T>,
) -> Vec<ItgResolvedSprite<T>> {
    itg_resolve_actor_sprites_inner_compiled(
        data,
        compiled,
        button,
        element,
        color,
        depth,
        visiting,
        |path, rotation_x, rotation_y, rotation_z, depth, visiting, arg0_path| {
            itg_resolve_actor_file_with_ops_inner(
                data,
                compiled,
                compiled_actors,
                button,
                element,
                color,
                steps_type,
                path,
                rotation_x,
                rotation_y,
                rotation_z,
                depth,
                visiting,
                arg0_path,
                ops,
            )
        },
        ops.apply_loader_command,
    )
}

fn itg_resolve_actor_file_with_ops_inner<T>(
    data: &itg::NoteskinData,
    compiled: &compiled::CompiledLoader,
    compiled_actors: &compiled::CompiledActors,
    button: &str,
    element: &str,
    color: Option<Quantization>,
    steps_type: &str,
    path: &Path,
    rotation_x: Option<i32>,
    rotation_y: Option<i32>,
    rotation_z: Option<i32>,
    depth: usize,
    visiting: &mut HashSet<String>,
    arg0_path: Option<&Path>,
    ops: &ItgCompiledSpriteOps<T>,
) -> Vec<ItgResolvedSprite<T>> {
    itg_resolve_actor_file_compiled(
        data,
        compiled_actors,
        button,
        element,
        color,
        steps_type,
        path,
        rotation_x,
        rotation_y,
        rotation_z,
        depth,
        visiting,
        arg0_path,
        ops.prepare_commands,
        ops.load_texture,
        ops.load_frame,
        ops.load_animated,
        ops.load_all_frames,
        ops.apply_model,
        ops.apply_xy_rotation,
        ops.apply_rotation,
        ops.apply_frame,
        ops.apply_state,
        |path, path_ref_arg, visiting| {
            itg_resolve_actor_file_with_ops_inner(
                data,
                compiled,
                compiled_actors,
                button,
                element,
                color,
                steps_type,
                path,
                None,
                None,
                rotation_z,
                depth + 1,
                visiting,
                path_ref_arg,
                ops,
            )
        },
        |child_button, child_element, visiting| {
            itg_resolve_actor_sprites_with_ops_inner(
                data,
                compiled,
                compiled_actors,
                child_button,
                child_element,
                color,
                steps_type,
                depth + 1,
                visiting,
                ops,
            )
        },
    )
}

pub fn itg_resolve_hold_explosion_slot_compiled<T: Clone>(
    data: &itg::NoteskinData,
    compiled_actors: &compiled::CompiledActors,
    wrapper_sprites: &[ItgResolvedSprite<T>],
    source_sprites: &[ItgResolvedSprite<T>],
    button: &str,
    active_key: &str,
    element_hint: &str,
    blank: bool,
    asset_element: Option<&str>,
    texture_prefix: Option<&str>,
    fallback: Option<&T>,
    ops: ItgCompiledSpriteOps<T>,
    mut apply_active_cmd: impl FnMut(&T, &HashMap<String, String>, &str) -> T,
) -> Option<T> {
    itg_hold_explosion_from_resolved_layers(
        wrapper_sprites,
        source_sprites,
        active_key,
        element_hint,
        blank,
        fallback.cloned(),
        || {
            asset_element
                .and_then(|element| data.resolve_path(button, element))
                .and_then(|path| (ops.load_texture)(&path))
        },
        || {
            if let Some(slot) = asset_element
                .and_then(|element| data.resolve_path(button, element))
                .and_then(|path| {
                    itg_first_actor_sprite_slot_with_ops(data, compiled_actors, &path, ops)
                })
            {
                return vec![slot];
            }
            if let Some(slot) = texture_prefix
                .and_then(|prefix| itg::find_texture_with_prefix(data, prefix))
                .and_then(|path| {
                    (ops.load_all_frames)(&path, Some(0.01), itg::animation_is_beat_based(data))
                })
            {
                return vec![slot];
            }
            Vec::new()
        },
        |slot, commands, key| apply_active_cmd(&slot, commands, key),
    )
}

pub fn itg_receptor_column<T: Clone>(
    layers: &[ItgResolvedSprite<T>],
    metrics: &itg::IniData,
    receptor_fallback: impl FnOnce() -> Option<T>,
    rflash_fallback: impl FnOnce() -> Option<T>,
    glow_fallback: impl FnOnce() -> Option<T>,
    mut apply_init: impl FnMut(&mut T, &str),
    mut base_zoom: impl FnMut(&T) -> f32,
) -> Option<ItgReceptorColumn<T>> {
    let idle_glow_layer = itg_receptor_actor_effect_layers(layers);
    let visual_layers = itg_receptor_layer_refs(layers, idle_glow_layer);
    let layer_commands = itg_receptor_command_refs(&visual_layers);
    let visuals = itg_receptor_visuals_from_resolved(
        &visual_layers,
        receptor_fallback,
        rflash_fallback,
        glow_fallback,
    );
    let mut off = visuals.off?;
    let receptor_commands = layer_commands.first().copied();
    if let Some(init_command) = receptor_commands.and_then(|commands| commands.get("initcommand")) {
        apply_init(&mut off, init_command);
    }
    let zoom = base_zoom(&off);
    let mut step_behaviors = receptor::receptor_step_behaviors(metrics, receptor_commands, zoom);
    // Native ReceptorArrow sends Press/Lift to the actor tree itself, not
    // exclusively to a glow layer. A lone receptor sprite can own its zoom
    // tween (e.g. the Schneider skins). Keep it on the base actor's step clock.
    if layers.len() == 1 {
        let behavior = |key: &str| {
            receptor::receptor_step_behavior_for_command(
                receptor_commands.and_then(|commands| commands.get(key).cloned()),
                zoom,
            )
        };
        step_behaviors =
            step_behaviors.with_press_lift(behavior("presscommand"), behavior("liftcommand"));
    }
    let mut glow = visuals.glow;
    if let Some(glow) = glow.as_mut()
        && let Some(placement) = layer_commands
            .get(1)
            .and_then(|commands| commands.get("initcommand"))
            .and_then(|init| receptor::receptor_glow_placement_command(init))
    {
        apply_init(glow, &placement);
    }
    let (off_reverse, glow_reverse) = receptor::itg_receptor_reverse_behaviors(&layer_commands);
    let (idle_glow_layer, idle_glow_reverse, idle_glow) =
        if let Some([_, idle, _]) = idle_glow_layer {
            (
                Some(idle.slot.clone()),
                receptor::receptor_reverse_behavior(&idle.commands),
                ReceptorIdleGlow::ActorEffect,
            )
        } else {
            let idle_glow = visual_layers
                .iter()
                .any(|sprite| {
                    sprite
                        .commands
                        .get(actor::ITG_ACTOR_UPDATE_COMMAND)
                        .is_some_and(|update| update == actor::ITG_BEAT_FADE_GLOW_UPDATE)
                })
                .then_some(ReceptorIdleGlow::BeatFade)
                .unwrap_or_default();
            (None, ReceptorReverseBehavior::default(), idle_glow)
        };
    Some(ItgReceptorColumn {
        off,
        glow,
        idle_glow_layer,
        overlays: {
            let (off, glow, idle) = receptor_layer_indices(layers);
            layers
                .iter()
                .enumerate()
                .filter(|(index, _)| {
                    Some(*index) != off && Some(*index) != glow && Some(*index) != idle
                })
                .map(|(index, layer)| ReceptorOverlay {
                    slot: layer.slot.clone(),
                    reverse: receptor::receptor_reverse_behavior(&layer.commands),
                    before_target: off.is_some_and(|off| index < off),
                })
                .collect()
        },
        off_reverse,
        glow_reverse,
        idle_glow_reverse,
        step_behaviors,
        pulse_command: receptor::itg_receptor_pulse_command(&layer_commands).map(str::to_string),
        idle_glow,
    })
}

type ItgReceptorLayerRefs<'a, T> = SmallVec<[&'a ItgResolvedSprite<T>; 2]>;
type ItgReceptorCommandRefs<'a> = SmallVec<[&'a HashMap<String, String>; 2]>;

fn itg_receptor_layer_refs<'a, T>(
    layers: &'a [ItgResolvedSprite<T>],
    actor_effect_layers: Option<[&'a ItgResolvedSprite<T>; 3]>,
) -> ItgReceptorLayerRefs<'a, T> {
    let mut visual_layers = SmallVec::new();
    if let Some([off, _, glow]) = actor_effect_layers {
        visual_layers.extend([off, glow]);
    } else {
        let (off, glow, _) = receptor_layer_indices(layers);
        visual_layers.extend(off.map(|index| &layers[index]));
        visual_layers.extend(glow.map(|index| &layers[index]));
    }
    visual_layers
}

fn itg_receptor_command_refs<'a, T>(
    layers: &[&'a ItgResolvedSprite<T>],
) -> ItgReceptorCommandRefs<'a> {
    layers.iter().map(|sprite| &sprite.commands).collect()
}

fn itg_receptor_visuals_from_resolved<T: Clone>(
    layers: &[&ItgResolvedSprite<T>],
    receptor_fallback: impl FnOnce() -> Option<T>,
    rflash_fallback: impl FnOnce() -> Option<T>,
    glow_fallback: impl FnOnce() -> Option<T>,
) -> receptor::ItgReceptorVisuals<T> {
    let off = layers
        .first()
        .map(|sprite| sprite.slot.clone())
        .or_else(receptor_fallback);
    let glow = layers.get(1).map(|sprite| sprite.slot.clone()).or_else(|| {
        if layers.is_empty() {
            rflash_fallback().or_else(glow_fallback)
        } else {
            None
        }
    });
    receptor::ItgReceptorVisuals { off, glow }
}

fn itg_receptor_actor_effect_layers<T>(
    layers: &[ItgResolvedSprite<T>],
) -> Option<[&ItgResolvedSprite<T>; 3]> {
    let start = itg_receptor_effect_start(layers)?;
    Some([&layers[start], &layers[start + 1], &layers[start + 2]])
}

fn itg_receptor_effect_start<T>(layers: &[ItgResolvedSprite<T>]) -> Option<usize> {
    layers.windows(3).rposition(|layers| {
        let idle = &layers[1];
        let glow = &layers[2];
        let has_idle_command = ["initcommand", "oncommand"].into_iter().any(|key| {
            idle.commands
                .get(key)
                .is_some_and(|command| !command.trim().is_empty())
        });
        let has_press_glow = has_receptor_press_commands(&glow.commands);
        has_idle_command && has_press_glow
    })
}

fn has_receptor_press_commands(commands: &HashMap<String, String>) -> bool {
    ["presscommand", "liftcommand"].iter().any(|key| {
        commands
            .get(*key)
            .is_some_and(|command| !command.trim().is_empty())
    })
}

fn receptor_layer_indices<T>(
    layers: &[ItgResolvedSprite<T>],
) -> (Option<usize>, Option<usize>, Option<usize>) {
    let len = layers.len();
    // Some skins put a press light below a foreground receptor. Empty metric
    // commands on the foreground do not turn it into a press-only glow.
    if len >= 3
        && has_receptor_press_commands(&layers[len - 2].commands)
        && !has_receptor_press_commands(&layers[len - 1].commands)
        && ["nonecommand", "w1command"].iter().any(|key| {
            layers[len - 1]
                .commands
                .get(*key)
                .is_some_and(|command| !command.trim().is_empty())
        })
    {
        return (Some(len - 1), Some(len - 2), None);
    }
    if let Some(start) = itg_receptor_effect_start(layers) {
        return (Some(start), Some(start + 2), Some(start + 1));
    }
    match len {
        0 => (None, None, None),
        1 => (Some(0), None, None),
        _ => (Some(len - 2), Some(len - 1), None),
    }
}

pub fn itg_receptor_glow_behavior_from_layers<T>(
    layers: &[ItgResolvedSprite<T>],
    metric_command: impl FnMut(&str) -> Option<String>,
) -> ReceptorGlowBehavior {
    let (off, glow, _) = receptor_layer_indices(layers);
    let draw_before_target = matches!((off, glow), (Some(off), Some(glow)) if glow < off);
    let layers = itg_receptor_layer_refs(layers, itg_receptor_actor_effect_layers(layers));
    let mut behavior = receptor::receptor_glow_behavior(
        layers.get(1).map(|sprite| &sprite.commands),
        metric_command,
    );
    behavior.draw_before_target = draw_before_target;
    behavior
}

pub fn itg_receptor_pulse_from_command(command: Option<&str>) -> ReceptorPulse {
    command
        .map(receptor::receptor_pulse_from_script)
        .unwrap_or_default()
}

pub fn itg_lift_layers_for_col<T: Clone>(lift_layers: Vec<T>, note_layers: &[T]) -> Arc<[T]> {
    if lift_layers.is_empty() {
        Arc::from(note_layers.to_vec())
    } else {
        Arc::from(lift_layers)
    }
}

fn itg_lift_layers_for_col_shared<T>(lift_layers: Vec<T>, note_layers: &Arc<[T]>) -> Arc<[T]> {
    if lift_layers.is_empty() {
        Arc::clone(note_layers)
    } else {
        Arc::from(lift_layers)
    }
}

pub fn itg_runtime_columns_compiled<T: Clone, S: AsRef<[ItgResolvedSprite<T>]>>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    quantizations: usize,
    resolve_sprites: impl FnMut(&str, &str) -> S,
    mut resolve_slots: impl FnMut(&str, &str) -> Vec<T>,
    resolve_direct_slot: impl FnMut(&str, &str) -> Option<T>,
    resolve_prefix_slot: impl FnMut(&str) -> Option<T>,
    apply_receptor_init: impl FnMut(&mut T, &str),
    receptor_base_zoom: impl FnMut(&T) -> f32,
    tap_layer_info: impl FnMut(&T) -> (bool, [f32; 2]),
) -> Result<ItgRuntimeColumns<T>, String> {
    itg_runtime_columns_selected(
        data,
        style,
        compiled,
        quantizations,
        resolve_sprites,
        |button, element, _| resolve_slots(button, element),
        resolve_direct_slot,
        resolve_prefix_slot,
        apply_receptor_init,
        receptor_base_zoom,
        tap_layer_info,
        false,
        RuntimeLoad::GAMEPLAY,
    )
}

fn itg_runtime_columns_selected<T: Clone, S: AsRef<[ItgResolvedSprite<T>]>>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    quantizations: usize,
    mut resolve_sprites: impl FnMut(&str, &str) -> S,
    mut resolve_slots: impl FnMut(&str, &str, Option<Quantization>) -> Vec<T>,
    mut resolve_direct_slot: impl FnMut(&str, &str) -> Option<T>,
    mut resolve_prefix_slot: impl FnMut(&str) -> Option<T>,
    mut apply_receptor_init: impl FnMut(&mut T, &str),
    mut receptor_base_zoom: impl FnMut(&T) -> f32,
    mut tap_layer_info: impl FnMut(&T) -> (bool, [f32; 2]),
    color_variants: bool,
    load: RuntimeLoad,
) -> Result<ItgRuntimeColumns<T>, String> {
    let mut notes = Vec::new();
    let mut note_layers = Vec::new();
    let mut lift_note_layers: Vec<Arc<[T]>> = Vec::new();
    let mut receptor_off = Vec::new();
    let mut receptor_glow = Vec::new();
    let mut receptor_idle_glow_layers = Vec::new();
    let mut receptor_overlays = Vec::new();
    let mut receptor_off_reverse = Vec::new();
    let mut receptor_glow_reverse = Vec::new();
    let mut receptor_idle_glow_reverse = Vec::new();
    let mut receptor_step_behaviors = Vec::new();
    let mut mines = Vec::new();
    let mut mine_layers = Vec::new();
    let mut hold_columns = Vec::new();
    let mut roll_columns = Vec::new();
    let mut receptor_pulse_command: Option<String> = None;
    let mut receptor_idle_glow = ReceptorIdleGlow::None;

    if load.has(SkinPart::Arrows) || load.has(SkinPart::Lifts) {
        notes.reserve(style.num_cols * quantizations);
        note_layers.reserve(style.num_cols * quantizations);
    }
    if load.has(SkinPart::Lifts) {
        lift_note_layers.reserve(style.num_cols * quantizations);
    }
    if load.has(SkinPart::Receptors) {
        receptor_off.reserve(style.num_cols);
        receptor_glow.reserve(style.num_cols);
        receptor_idle_glow_layers.reserve(style.num_cols);
        receptor_overlays.reserve(style.num_cols);
        receptor_off_reverse.reserve(style.num_cols);
        receptor_glow_reverse.reserve(style.num_cols);
        receptor_idle_glow_reverse.reserve(style.num_cols);
        receptor_step_behaviors.reserve(style.num_cols);
    }
    if load.has(SkinPart::Mines) {
        mines.reserve(style.num_cols);
        mine_layers.reserve(style.num_cols);
    }
    let bodies = load.has(SkinPart::HoldActive)
        || load.has(SkinPart::HoldInactive)
        || load.has(SkinPart::RollActive)
        || load.has(SkinPart::RollInactive);
    if bodies {
        hold_columns.reserve(style.num_cols);
        roll_columns.reserve(style.num_cols);
    }

    for col in 0..style.num_cols {
        let button = itg::button_for_col(style.num_cols, col);
        if load.has(SkinPart::Arrows) || load.has(SkinPart::Lifts) {
            let variants = if color_variants { quantizations } else { 1 };
            let repeats = if color_variants { 1 } else { quantizations };
            for quant in 0..variants {
                let color = color_variants
                    .then(|| Quantization::ALL[quant.min(crate::NUM_QUANTIZATIONS - 1)]);
                let note_sprites = resolve_slots(button, "Tap Note", color);
                let note_sprites =
                    itg_tap_note_layers(note_sprites, || resolve_prefix_slot("_arrow"));
                let note_column = emit_tap_note_column(
                    note_sprites,
                    repeats,
                    &mut tap_layer_info,
                    &mut notes,
                    &mut note_layers,
                )
                .ok_or_else(|| {
                    format!("failed to resolve Tap Note for button '{button}' ({color:?})")
                })?;
                if load.has(SkinPart::Lifts) {
                    let lift_sprites = resolve_slots(button, "Tap Lift", color);
                    let lift_layers_for_col =
                        itg_lift_layers_for_col_shared(lift_sprites, &note_column.shared_layers);
                    for _ in 0..repeats {
                        lift_note_layers.push(Arc::clone(&lift_layers_for_col));
                    }
                }
            }
        }

        if load.has(SkinPart::Receptors) {
            let receptor_sprites = resolve_sprites(button, "Receptor");
            let receptor_fallback = resolve_prefix_slot("_receptor");
            let rflash_fallback = resolve_prefix_slot("_rflash");
            let glow_fallback = resolve_prefix_slot("_glow");
            let receptor_column = itg_receptor_column(
                receptor_sprites.as_ref(),
                &data.metrics,
                || receptor_fallback,
                || rflash_fallback,
                || glow_fallback,
                &mut apply_receptor_init,
                &mut receptor_base_zoom,
            )
            .ok_or_else(|| format!("failed to resolve Receptor for button '{button}'"))?;
            if receptor_pulse_command.is_none() {
                receptor_pulse_command.clone_from(&receptor_column.pulse_command);
            }
            if receptor_idle_glow == ReceptorIdleGlow::None {
                receptor_idle_glow = receptor_column.idle_glow;
            }
            receptor_off.push(receptor_column.off);
            receptor_glow.push(receptor_column.glow);
            receptor_idle_glow_layers.push(receptor_column.idle_glow_layer);
            receptor_overlays.push(receptor_column.overlays);
            receptor_off_reverse.push(receptor_column.off_reverse);
            receptor_glow_reverse.push(receptor_column.glow_reverse);
            receptor_idle_glow_reverse.push(receptor_column.idle_glow_reverse);
            receptor_step_behaviors.push(receptor_column.step_behaviors);
        }

        if load.has(SkinPart::Mines) {
            let mut layers = resolve_slots(button, "Tap Mine", None);
            if layers.is_empty() {
                layers.extend(resolve_prefix_slot("_mine"));
            }
            mines.push(layers.first().cloned());
            mine_layers.push(Arc::from(layers));
        }

        if bodies {
            let mut resolve_head_slots = |element: &str| {
                let slots = resolve_slots(button, element, None);
                itg_hold_head_layers(slots)
            };
            let mut resolve_single_slot = |element: &str| {
                if load.preview
                    && !match element {
                        "Hold Body Active" => {
                            load.has(SkinPart::HoldActive) || load.has(SkinPart::RollActive)
                        }
                        "Hold Body Inactive" => bodies,
                        "Roll Body Active" => load.has(SkinPart::RollActive),
                        "Roll Body Inactive" => {
                            load.has(SkinPart::RollActive) || load.has(SkinPart::RollInactive)
                        }
                        _ => false,
                    }
                {
                    return None;
                }
                let request = compiled.load_request_ref(button, element);
                resolve_sprites(button, element)
                    .as_ref()
                    .first()
                    .map(|sprite| sprite.slot.clone())
                    .or_else(|| {
                        (!request.blank)
                            .then(|| resolve_direct_slot(request.load_button, request.load_element))
                            .flatten()
                    })
            };
            let hold_parts = itg_hold_visual_parts(
                ItgHoldKind::Hold,
                |element| {
                    load.preview
                        || compiled
                            .load_request_ref(button, element)
                            .maps_head_to_tap()
                },
                &mut resolve_head_slots,
                &mut resolve_single_slot,
            );
            let hold_visual = itg_hold_visuals_from_parts(hold_parts);

            let roll_parts = itg_hold_visual_parts(
                ItgHoldKind::Roll,
                |element| {
                    load.preview
                        || compiled
                            .load_request_ref(button, element)
                            .maps_head_to_tap()
                },
                &mut resolve_head_slots,
                &mut resolve_single_slot,
            );
            let roll_visual = itg_roll_visuals_from_parts(roll_parts, &hold_visual);

            hold_columns.push(hold_visual);
            roll_columns.push(roll_visual);
        }
    }

    Ok(ItgRuntimeColumns {
        notes,
        note_layers,
        lift_note_layers,
        receptor_off,
        receptor_glow,
        receptor_idle_glow_layers,
        receptor_overlays,
        receptor_off_reverse,
        receptor_glow_reverse,
        receptor_idle_glow_reverse,
        receptor_step_behaviors,
        receptor_idle_glow,
        mines,
        mine_layers,
        hold_columns,
        roll_columns,
        receptor_pulse_command,
    })
}

pub fn itg_apply_hold_explosions_by_col<T: Clone>(
    num_cols: usize,
    hold_columns: &mut [HoldVisuals<T>],
    roll_columns: &mut [HoldVisuals<T>],
    default_hold_explosion: Option<&T>,
    default_roll_explosion: Option<&T>,
    mut resolve: impl FnMut(&str, &str, &str, &str, Option<&T>) -> Option<T>,
) {
    for (col, visuals) in hold_columns.iter_mut().enumerate() {
        let button = itg::button_for_col(num_cols, col);
        visuals.explosion = resolve(
            button,
            "holdingoncommand",
            "hold explosion",
            "Hold Explosion",
            default_hold_explosion,
        );
    }
    for (col, visuals) in roll_columns.iter_mut().enumerate() {
        let button = itg::button_for_col(num_cols, col);
        visuals.explosion = resolve(
            button,
            "rolloncommand",
            "roll explosion",
            "Roll Explosion",
            default_roll_explosion,
        );
    }
}

pub fn itg_tap_explosions_by_col_compiled<T: Clone, S: AsRef<[ItgResolvedSprite<T>]>>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    down_explosion_sprites: &[ItgResolvedSprite<T>],
    mut resolve_sprites: impl FnMut(&str, &str) -> S,
) -> Vec<TapExplosionMap<T>> {
    let mut out = Vec::with_capacity(style.num_cols);
    for col in 0..style.num_cols {
        let button = itg::button_for_col(style.num_cols, col);
        let resolved;
        let column_explosion_sprites = if button.eq_ignore_ascii_case("Down") {
            down_explosion_sprites
        } else {
            resolved = resolve_sprites(button, "Explosion");
            resolved.as_ref()
        };
        out.push(tap_explosion_map_from_layers(
            column_explosion_sprites,
            |base_element| {
                let base_request = compiled.load_request_ref(button, base_element);
                let mut layers = SmallVec::new();
                for_each_direct_tap_explosion_element(
                    base_element,
                    base_request.blank,
                    &mut |element| compiled.load_request_ref(button, element).blank,
                    &mut |element| layers.push(resolve_sprites(button, element)),
                );
                layers
            },
            |mode, metric_key| {
                data.metrics
                    .get(mode.metric_section(), metric_key)
                    .map(str::to_string)
            },
        ));
    }
    out
}

pub fn itg_noteskin_runtime_compiled<T: Clone, S: AsRef<[ItgResolvedSprite<T>]>>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    note_display_metrics: NoteDisplayMetrics,
    animation_is_beat_based: bool,
    columns: ItgRuntimeColumns<T>,
    resolve_sprites: impl FnMut(&str, &str) -> S,
    resolve_hold_explosion: impl FnMut(
        &[ItgResolvedSprite<T>],
        &[ItgResolvedSprite<T>],
        &str,
        &str,
        &str,
        bool,
        Option<&str>,
        Option<&str>,
        Option<&T>,
    ) -> Option<T>,
    resolve_direct_slot: impl FnMut(&str, &str) -> Option<T>,
    resolve_actor_first_sprite: impl FnMut(&str, &str) -> Option<T>,
    mine_fill_slots: impl FnMut(&[Option<T>]) -> Vec<Option<T>>,
    texture_key: impl FnMut(&T) -> String,
    apply_active_cmd: impl FnMut(&T, &HashMap<String, String>, &str) -> T,
) -> NoteskinRuntime<T> {
    itg_noteskin_runtime_selected(
        data,
        style,
        compiled,
        note_display_metrics,
        animation_is_beat_based,
        columns,
        resolve_sprites,
        resolve_hold_explosion,
        resolve_direct_slot,
        resolve_actor_first_sprite,
        mine_fill_slots,
        texture_key,
        apply_active_cmd,
        RuntimeLoad::GAMEPLAY,
    )
}

fn itg_noteskin_runtime_selected<T: Clone, S: AsRef<[ItgResolvedSprite<T>]>>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    mut note_display_metrics: NoteDisplayMetrics,
    animation_is_beat_based: bool,
    columns: ItgRuntimeColumns<T>,
    mut resolve_sprites: impl FnMut(&str, &str) -> S,
    mut resolve_hold_explosion: impl FnMut(
        &[ItgResolvedSprite<T>],
        &[ItgResolvedSprite<T>],
        &str,
        &str,
        &str,
        bool,
        Option<&str>,
        Option<&str>,
        Option<&T>,
    ) -> Option<T>,
    mut resolve_direct_slot: impl FnMut(&str, &str) -> Option<T>,
    mut resolve_actor_first_sprite: impl FnMut(&str, &str) -> Option<T>,
    mut mine_fill_slots: impl FnMut(&[Option<T>]) -> Vec<Option<T>>,
    mut texture_key: impl FnMut(&T) -> String,
    mut apply_active_cmd: impl FnMut(&T, &HashMap<String, String>, &str) -> T,
    load: RuntimeLoad,
) -> NoteskinRuntime<T> {
    let ItgRuntimeColumns {
        notes,
        note_layers,
        lift_note_layers,
        receptor_off,
        receptor_glow,
        receptor_idle_glow_layers,
        receptor_overlays,
        receptor_off_reverse,
        receptor_glow_reverse,
        receptor_idle_glow_reverse,
        receptor_step_behaviors,
        receptor_idle_glow,
        mines,
        mine_layers,
        mut hold_columns,
        mut roll_columns,
        receptor_pulse_command,
    } = columns;
    let down_col = itg::down_col(style.num_cols);
    let base_button = if style.is_pump() { "Center" } else { "Down" };
    let (mut hold, mut roll) = default_hold_visuals(&hold_columns, &roll_columns, down_col);

    let explosion_sprites =
        (!load.preview || load.has(SkinPart::TapExplosions) || load.has(SkinPart::HoldExplosions))
            .then(|| resolve_sprites(base_button, "Explosion"));
    let explosion_sprites = explosion_sprites.as_ref().map_or(&[][..], AsRef::as_ref);
    if !load.preview || load.has(SkinPart::HoldExplosions) {
        hold.emitter = hold_emitter(explosion_sprites, actor::ITG_HOLD_EMITTER);
        roll.emitter = hold_emitter(explosion_sprites, actor::ITG_ROLL_EMITTER);
        let hold_explosion_request = compiled.load_request_ref(base_button, "Hold Explosion");
        let hold_explosion_blank = hold_explosion_request.blank;
        let hold_explosion_sprites = resolve_sprites(base_button, "Hold Explosion");
        hold.explosion = resolve_hold_explosion(
            explosion_sprites,
            hold_explosion_sprites.as_ref(),
            base_button,
            "holdingoncommand",
            "hold explosion",
            hold_explosion_blank,
            Some("Hold Explosion"),
            Some("_down hold explosion"),
            None,
        );
        if !load.preview {
            let roll_explosion_blank = compiled
                .load_request_ref(base_button, "Roll Explosion")
                .blank;
            let roll_explosion_sprites = resolve_sprites(base_button, "Roll Explosion");
            let roll_explosion = resolve_hold_explosion(
                explosion_sprites,
                roll_explosion_sprites.as_ref(),
                base_button,
                "rolloncommand",
                "roll explosion",
                roll_explosion_blank,
                Some("Roll Explosion"),
                Some("_down hold explosion"),
                None,
            );
            roll.explosion = itg_roll_explosion_from_resolved_layers(
                explosion_sprites,
                roll_explosion_blank,
                roll_explosion,
                hold.explosion.clone(),
                &mut texture_key,
                |key| {
                    data.metrics
                        .get("HoldGhostArrow", key)
                        .map(ToString::to_string)
                },
                &mut apply_active_cmd,
            );

            {
                let mut hold_emitters = SmallVec::<[Option<HoldEmitter<T>>; 10]>::new();
                let mut roll_emitters = SmallVec::<[Option<HoldEmitter<T>>; 10]>::new();
                let mut resolve_hold_explosion_for_button =
                    |button: &str,
                     active_key: &str,
                     element_hint: &str,
                     request_element: &str,
                     fallback: Option<&T>| {
                        let resolved;
                        let column_explosion_sprites = if button.eq_ignore_ascii_case("Down") {
                            explosion_sprites
                        } else {
                            resolved = resolve_sprites(button, "Explosion");
                            resolved.as_ref()
                        };
                        if active_key == "holdingoncommand" {
                            hold_emitters.push(hold_emitter(
                                column_explosion_sprites,
                                actor::ITG_HOLD_EMITTER,
                            ));
                        } else {
                            roll_emitters.push(hold_emitter(
                                column_explosion_sprites,
                                actor::ITG_ROLL_EMITTER,
                            ));
                        }
                        let request = compiled.load_request_ref(button, request_element);
                        let source_sprites =
                            (!request.blank).then(|| resolve_sprites(button, request_element));
                        resolve_hold_explosion(
                            column_explosion_sprites,
                            source_sprites.as_ref().map_or(&[], AsRef::as_ref),
                            button,
                            active_key,
                            element_hint,
                            request.blank,
                            None,
                            None,
                            fallback,
                        )
                    };
                itg_apply_hold_explosions_by_col(
                    style.num_cols,
                    &mut hold_columns,
                    &mut roll_columns,
                    hold.explosion.as_ref(),
                    roll.explosion.as_ref(),
                    &mut resolve_hold_explosion_for_button,
                );
                for (visuals, emitter) in hold_columns
                    .iter_mut()
                    .zip(hold_emitters)
                    .chain(roll_columns.iter_mut().zip(roll_emitters))
                {
                    visuals.emitter = emitter;
                }
            }
        }
    }
    let tap_explosions_by_col = if load.has(SkinPart::TapExplosions) {
        itg_tap_explosions_by_col_compiled(
            data,
            style,
            compiled,
            explosion_sprites,
            |button, element| resolve_sprites(button, element),
        )
    } else {
        Vec::new()
    };
    let mine_hit_explosion = if !load.preview {
        itg_hit_mine_explosion_from_layers(
            explosion_sprites,
            || resolve_direct_slot(base_button, "HitMine Explosion"),
            || resolve_actor_first_sprite(base_button, "HitMine Explosion"),
            data.metrics
                .get("GhostArrowBright", "HitMineCommand")
                .map(str::to_string),
        )
    } else {
        None
    };
    let tap_explosions = default_tap_explosions(&tap_explosions_by_col, down_col);
    let hold_let_go_gray_percent =
        crate::parts::clamped_hold_let_go_gray_percent(&note_display_metrics);
    let receptor = load
        .has(SkinPart::Receptors)
        .then(|| resolve_sprites(base_button, "Receptor"));
    let receptor = receptor.as_ref().map_or(&[][..], AsRef::as_ref);
    let receptor_glow_behavior = itg_receptor_glow_behavior_from_layers(receptor, |metric_key| {
        data.metrics
            .get("ReceptorOverlay", metric_key)
            .map(str::to_string)
    });
    let receptor_pulse = itg_receptor_pulse_from_command(receptor_pulse_command.as_deref());
    let mine_fill_slots = if !load.preview {
        mine_fill_slots(&mines)
    } else {
        Vec::new()
    };
    let column_xs = crate::parts::itg_column_xs(style.num_cols);
    note_display_metrics.update_part_animations(|_, mut animation| {
        animation.beat_based = animation_is_beat_based;
        animation
    });

    NoteskinRuntime {
        notes,
        note_layers,
        lift_note_layers,
        receptor_off,
        receptor_glow,
        receptor_idle_glow_layers,
        receptor_overlays,
        receptor_off_reverse,
        receptor_glow_reverse,
        receptor_idle_glow_reverse,
        receptor_step_behaviors,
        tap_explosions,
        tap_explosions_by_col,
        mine_hit_explosion,
        hold,
        roll,
        mine_fill_slots,
        mines,
        mine_layers,
        hold_columns,
        roll_columns,
        receptor_glow_behavior,
        receptor_idle_glow,
        receptor_pulse,
        column_xs,
        note_display_metrics,
        custom_parts: SkinParts::default(),
        hold_let_go_gray_percent,
    }
}

pub fn itg_noteskin_runtime_with_ops_compiled<T: Clone>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    compiled_actors: &compiled::CompiledActors,
    quantizations: usize,
    ops: ItgCompiledSpriteOps<T>,
) -> Result<NoteskinRuntime<T>, String> {
    itg_noteskin_runtime_with_ops_selected(
        data,
        style,
        compiled,
        compiled_actors,
        quantizations,
        ops,
        RuntimeLoad::GAMEPLAY,
    )
}

/// Build only requested preview components, preserving native loader commands,
/// fallbacks, and animation. Omitted gameplay fields remain empty.
pub fn itg_noteskin_preview_with_ops_compiled<T: Clone>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    compiled_actors: &compiled::CompiledActors,
    quantizations: usize,
    ops: ItgCompiledSpriteOps<T>,
    parts: SkinParts,
) -> Result<NoteskinRuntime<T>, String> {
    itg_noteskin_runtime_with_ops_selected(
        data,
        style,
        compiled,
        compiled_actors,
        quantizations,
        ops,
        RuntimeLoad {
            parts,
            preview: true,
        },
    )
}

fn itg_noteskin_runtime_with_ops_selected<T: Clone>(
    data: &itg::NoteskinData,
    style: crate::Style,
    compiled: &compiled::CompiledLoader,
    compiled_actors: &compiled::CompiledActors,
    quantizations: usize,
    ops: ItgCompiledSpriteOps<T>,
    load: RuntimeLoad,
) -> Result<NoteskinRuntime<T>, String> {
    let _files = load_files::Scope::new();
    let note_display_metrics = itg::note_display_metrics(&data.metrics);
    let animation_is_beat_based = itg::animation_is_beat_based(data);
    // Load-worker scratch: requested button/element pairs each retain at most
    // nine colors, then release everything when the runtime is assembled. Hold,
    // roll, tap and mine effects often refer to the same actor tree; resolve it
    // once per color before cloning slots for component state. No live-song I/O.
    type ColorSprites<T> = [Option<Rc<[ItgResolvedSprite<T>]>>; crate::NUM_QUANTIZATIONS];
    let resolved = RefCell::new(HashMap::<String, HashMap<String, ColorSprites<T>>>::new());
    let resolve_color_sprites = |button: &str, element: &str, color: Option<Quantization>| {
        let index = color.unwrap_or(Quantization::Q4th) as usize;
        if let Some(sprites) = resolved
            .borrow()
            .get(button)
            .and_then(|parts| parts.get(element))
            .and_then(|colors| colors[index].as_ref())
        {
            return Rc::clone(sprites);
        }
        let mut sprites = itg_resolve_actor_sprites_with_ops_compiled(
            data,
            compiled,
            compiled_actors,
            button,
            element,
            color,
            style.steps_type(),
            ops,
        );
        (ops.apply_masks)(&mut sprites);
        if element.eq_ignore_ascii_case("Receptor") {
            let (off, glow, _) = receptor_layer_indices(&sprites);
            // Independent overlays run Init/On once at load, then retain their
            // animation programs for allocation-free frame sampling.
            for index in
                (0..sprites.len()).filter(|index| Some(*index) != off && Some(*index) != glow)
            {
                let sprite = &mut sprites[index];
                sprite.slot = (ops.apply_active_cmd)(&sprite.slot, &sprite.commands, "oncommand");
            }
        }
        let sprites = Rc::from(sprites);
        resolved
            .borrow_mut()
            .entry(button.to_string())
            .or_default()
            .entry(element.to_string())
            .or_default()[index] = Some(Rc::clone(&sprites));
        sprites
    };
    let resolve_sprites =
        |button: &str, element: &str| resolve_color_sprites(button, element, None);
    let columns = itg_runtime_columns_selected(
        data,
        style,
        compiled,
        quantizations,
        resolve_sprites,
        |button, element, color| {
            slots_with_model_draw(
                &resolve_color_sprites(button, element, color),
                ops.apply_model_draw,
            )
        },
        |button, element| {
            data.resolve_path(button, element)
                .and_then(|path| (ops.load_texture)(&path))
        },
        |prefix| {
            itg::find_texture_with_prefix(data, prefix).and_then(|path| (ops.load_texture)(&path))
        },
        ops.apply_receptor_init,
        ops.base_zoom,
        ops.model_info,
        compiled_actors.has_color_variants() || compiled.has_color_variants(),
        load,
    )?;

    Ok(itg_noteskin_runtime_selected(
        data,
        style,
        compiled,
        note_display_metrics,
        animation_is_beat_based,
        columns,
        resolve_sprites,
        |wrapper_sprites,
         source_sprites,
         button,
         active_key,
         element_hint,
         blank,
         asset_element,
         texture_prefix,
         fallback| {
            itg_resolve_hold_explosion_slot_compiled(
                data,
                compiled_actors,
                wrapper_sprites,
                source_sprites,
                button,
                active_key,
                element_hint,
                blank,
                asset_element,
                texture_prefix,
                fallback,
                ops,
                ops.apply_active_cmd,
            )
        },
        |button, element| {
            data.resolve_path(button, element)
                .and_then(|path| (ops.load_texture)(&path))
        },
        |button, element| {
            data.resolve_path(button, element).and_then(|path| {
                itg_first_actor_sprite_slot_with_ops(data, compiled_actors, &path, ops)
            })
        },
        ops.mine_fill_slots,
        ops.texture_key,
        ops.apply_active_cmd,
        load,
    ))
}

#[derive(Debug, Clone)]
pub struct NoteskinRuntime<T> {
    pub notes: Vec<T>,
    pub note_layers: Vec<Arc<[T]>>,
    pub lift_note_layers: Vec<Arc<[T]>>,
    pub receptor_off: Vec<T>,
    pub receptor_glow: Vec<Option<T>>,
    pub receptor_idle_glow_layers: Vec<Option<T>>,
    pub receptor_overlays: Vec<Arc<[ReceptorOverlay<T>]>>,
    pub receptor_off_reverse: Vec<ReceptorReverseBehavior>,
    pub receptor_glow_reverse: Vec<ReceptorReverseBehavior>,
    pub receptor_idle_glow_reverse: Vec<ReceptorReverseBehavior>,
    pub receptor_step_behaviors: Vec<ReceptorStepBehaviors>,
    pub mines: Vec<Option<T>>,
    pub mine_fill_slots: Vec<Option<T>>,
    pub mine_layers: Vec<Arc<[T]>>,
    pub column_xs: Vec<i32>,
    pub tap_explosions: TapExplosionMap<T>,
    pub tap_explosions_by_col: Vec<TapExplosionMap<T>>,
    pub mine_hit_explosion: Option<TapExplosion<T>>,
    pub receptor_glow_behavior: ReceptorGlowBehavior,
    pub receptor_idle_glow: ReceptorIdleGlow,
    pub receptor_pulse: ReceptorPulse,
    pub hold_let_go_gray_percent: f32,
    pub hold_columns: Vec<HoldVisuals<T>>,
    pub roll_columns: Vec<HoldVisuals<T>>,
    pub hold: HoldVisuals<T>,
    pub roll: HoldVisuals<T>,
    /// Components replaced after loading. Tap-backed heads in a mixed skin must
    /// use the selected arrows' metrics, not the hold provider's texture layout.
    pub custom_parts: SkinParts,
    pub note_display_metrics: NoteDisplayMetrics,
}

/// Independently selectable visual components of a noteskin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinPart {
    Arrows,
    Receptors,
    HoldActive,
    HoldInactive,
    RollActive,
    RollInactive,
    TapExplosions,
    HoldExplosions,
    Mines,
    Lifts,
}

/// Components to resolve through the native noteskin loader.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkinParts(u16);

impl SkinParts {
    pub const ALL: Self = Self((1 << 10) - 1);

    #[must_use]
    pub const fn with(self, part: SkinPart) -> Self {
        Self(self.0 | (1 << part as u16))
    }

    #[must_use]
    pub const fn contains(self, part: SkinPart) -> bool {
        self.0 & (1 << part as u16) != 0
    }
}

#[derive(Clone, Copy)]
struct RuntimeLoad {
    parts: SkinParts,
    preview: bool,
}

impl RuntimeLoad {
    const GAMEPLAY: Self = Self {
        parts: SkinParts::ALL,
        preview: false,
    };

    const fn has(self, part: SkinPart) -> bool {
        self.parts.contains(part)
    }
}

impl<T: Clone> NoteskinRuntime<T> {
    /// Copy a compiled component, retaining the base skin's column layout.
    pub fn apply_part(&mut self, source: &Self, part: SkinPart) {
        use SkinPart::*;
        self.custom_parts = self.custom_parts.with(part);
        match part {
            Arrows => {
                self.notes.clone_from(&source.notes);
                self.note_layers.clone_from(&source.note_layers);
            }
            Lifts => self.lift_note_layers.clone_from(&source.lift_note_layers),
            Receptors => {
                self.receptor_off.clone_from(&source.receptor_off);
                self.receptor_glow.clone_from(&source.receptor_glow);
                self.receptor_idle_glow_layers
                    .clone_from(&source.receptor_idle_glow_layers);
                self.receptor_overlays.clone_from(&source.receptor_overlays);
                self.receptor_off_reverse
                    .clone_from(&source.receptor_off_reverse);
                self.receptor_glow_reverse
                    .clone_from(&source.receptor_glow_reverse);
                self.receptor_idle_glow_reverse
                    .clone_from(&source.receptor_idle_glow_reverse);
                self.receptor_step_behaviors
                    .clone_from(&source.receptor_step_behaviors);
                self.receptor_glow_behavior = source.receptor_glow_behavior;
                self.receptor_idle_glow = source.receptor_idle_glow;
                self.receptor_pulse = source.receptor_pulse;
            }
            Mines => {
                self.mines.clone_from(&source.mines);
                self.mine_fill_slots.clone_from(&source.mine_fill_slots);
                self.mine_layers.clone_from(&source.mine_layers);
                self.mine_hit_explosion
                    .clone_from(&source.mine_hit_explosion);
            }
            TapExplosions => {
                self.tap_explosions.clone_from(&source.tap_explosions);
                self.tap_explosions_by_col
                    .clone_from(&source.tap_explosions_by_col);
            }
            HoldActive | HoldInactive | RollActive | RollInactive => {
                let (target, columns, original, source_columns) = match part {
                    HoldActive | HoldInactive => (
                        &mut self.hold,
                        &mut self.hold_columns,
                        &source.hold,
                        &source.hold_columns,
                    ),
                    _ => (
                        &mut self.roll,
                        &mut self.roll_columns,
                        &source.roll,
                        &source.roll_columns,
                    ),
                };
                for (target, original) in std::iter::once((target, original))
                    .chain(columns.iter_mut().zip(source_columns))
                {
                    if matches!(part, HoldActive | RollActive) {
                        target.head_active.clone_from(&original.head_active);
                        target
                            .head_active_layers
                            .clone_from(&original.head_active_layers);
                        target.body_active.clone_from(&original.body_active);
                        target.topcap_active.clone_from(&original.topcap_active);
                        target
                            .bottomcap_active
                            .clone_from(&original.bottomcap_active);
                    } else {
                        target.head_inactive.clone_from(&original.head_inactive);
                        target
                            .head_inactive_layers
                            .clone_from(&original.head_inactive_layers);
                        target.body_inactive.clone_from(&original.body_inactive);
                        target.topcap_inactive.clone_from(&original.topcap_inactive);
                        target
                            .bottomcap_inactive
                            .clone_from(&original.bottomcap_inactive);
                    }
                }
            }
            HoldExplosions => {
                for (target, original) in std::iter::once((&mut self.hold, &source.hold))
                    .chain(std::iter::once((&mut self.roll, &source.roll)))
                    .chain(self.hold_columns.iter_mut().zip(&source.hold_columns))
                    .chain(self.roll_columns.iter_mut().zip(&source.roll_columns))
                {
                    target.explosion.clone_from(&original.explosion);
                    target.emitter.clone_from(&original.emitter);
                }
            }
        }
        let metrics = match part {
            Arrows => &[NoteAnimPart::Tap, NoteAnimPart::Fake][..],
            Lifts => &[NoteAnimPart::Lift],
            Mines => &[NoteAnimPart::Mine],
            HoldActive | HoldInactive => &[
                NoteAnimPart::HoldHead,
                NoteAnimPart::HoldTopCap,
                NoteAnimPart::HoldBody,
                NoteAnimPart::HoldBottomCap,
                NoteAnimPart::HoldTail,
            ],
            RollActive | RollInactive => &[
                NoteAnimPart::RollHead,
                NoteAnimPart::RollTopCap,
                NoteAnimPart::RollBody,
                NoteAnimPart::RollBottomCap,
                NoteAnimPart::RollTail,
            ],
            _ => &[],
        };
        if !metrics.is_empty() {
            self.note_display_metrics.update_part_animations(|part, animation| {
                if metrics.contains(&part) {
                    source.note_display_metrics.part_animation(part)
                } else {
                    animation
                }
            });
        }
        for &part in metrics {
            self.note_display_metrics
                .copy_part_texture_translate(part, &source.note_display_metrics);
        }
    }
}

#[inline(always)]
fn tap_explosion_for_col_in_maps<'a, T>(
    tap_explosions: &'a TapExplosionMap<T>,
    tap_explosions_by_col: &'a [TapExplosionMap<T>],
    col: usize,
    window: &str,
    bright: bool,
) -> Option<&'a TapExplosion<T>> {
    let by_col = tap_explosions_by_col.get(col);
    if let Some((dim_index, bright_index)) = tap_explosion_window_indices(window) {
        if bright
            && let Some(bright_index) = bright_index
            && let Some(explosion) = by_col
                .and_then(|map| map.get_known(bright_index))
                .or_else(|| tap_explosions.get_known(bright_index))
        {
            return Some(explosion);
        }
        return by_col
            .and_then(|map| map.get_known(dim_index))
            .or_else(|| tap_explosions.get_known(dim_index));
    }
    by_col
        .and_then(|map| map.get(window))
        .or_else(|| tap_explosions.get(window))
}

impl<T> NoteskinRuntime<T> {
    #[inline(always)]
    pub fn tap_explosion_for_col(&self, col: usize, window: &str) -> Option<&TapExplosion<T>> {
        self.tap_explosion_for_col_with_bright(col, window, false)
    }

    #[inline(always)]
    pub fn tap_explosion_for_col_with_bright(
        &self,
        col: usize,
        window: &str,
        bright: bool,
    ) -> Option<&TapExplosion<T>> {
        tap_explosion_for_col_in_maps(
            &self.tap_explosions,
            &self.tap_explosions_by_col,
            col,
            window,
            bright,
        )
    }

    #[inline(always)]
    pub fn for_each_slot(&self, mut visit: impl FnMut(&T)) {
        for slot in &self.notes {
            visit(slot);
        }
        for layer in &self.note_layers {
            for slot in layer.iter() {
                visit(slot);
            }
        }
        for layer in &self.lift_note_layers {
            for slot in layer.iter() {
                visit(slot);
            }
        }
        for slot in &self.receptor_off {
            visit(slot);
        }
        for slot in &self.receptor_glow {
            if let Some(slot) = slot.as_ref() {
                visit(slot);
            }
        }
        for slot in &self.receptor_idle_glow_layers {
            if let Some(slot) = slot.as_ref() {
                visit(slot);
            }
        }
        for overlays in &self.receptor_overlays {
            for overlay in overlays.iter() {
                visit(&overlay.slot);
            }
        }
        for slot in &self.mines {
            if let Some(slot) = slot.as_ref() {
                visit(slot);
            }
        }
        for slot in &self.mine_fill_slots {
            if let Some(slot) = slot.as_ref() {
                visit(slot);
            }
        }
        for layers in &self.mine_layers {
            for slot in layers.iter() {
                visit(slot);
            }
        }
        for explosion in self.tap_explosions.values() {
            for layer in explosion.layers.iter() {
                visit(&layer.slot);
            }
        }
        for by_col in &self.tap_explosions_by_col {
            for explosion in by_col.values() {
                for layer in explosion.layers.iter() {
                    visit(&layer.slot);
                }
            }
        }
        if let Some(explosion) = self.mine_hit_explosion.as_ref() {
            visit(&explosion.slot);
        }
        let mut visit_hold = |h: &HoldVisuals<T>| {
            for slot in [
                h.head_inactive.as_ref(),
                h.head_active.as_ref(),
                h.body_inactive.as_ref(),
                h.body_active.as_ref(),
                h.topcap_inactive.as_ref(),
                h.topcap_active.as_ref(),
                h.bottomcap_inactive.as_ref(),
                h.bottomcap_active.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                visit(slot);
            }
            for layers in [
                h.head_inactive_layers.as_deref(),
                h.head_active_layers.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                for slot in layers {
                    visit(slot);
                }
            }
            if let Some(slot) = h.explosion.as_ref() {
                visit(slot);
            }
            if let Some(emitter) = h.emitter.as_ref() {
                visit(&emitter.flash.slot);
            }
        };
        visit_hold(&self.hold);
        visit_hold(&self.roll);
        for col in &self.hold_columns {
            visit_hold(col);
        }
        for col in &self.roll_columns {
            visit_hold(col);
        }
    }

    #[inline(always)]
    pub fn part_uv_phase(
        &self,
        part: NoteAnimPart,
        song_seconds: f32,
        song_beat: f32,
        note_beat: f32,
    ) -> f32 {
        self.note_display_metrics
            .sample_part_animation_phase(part, song_seconds, song_beat)
            .preview_phase(note_beat)
    }

    #[inline(always)]
    pub fn tap_note_uv_phase(&self, song_seconds: f32, song_beat: f32, note_beat: f32) -> f32 {
        self.part_uv_phase(NoteAnimPart::Tap, song_seconds, song_beat, note_beat)
    }

    /// Metrics for a head that falls back to the tap graphics. Unmixed skins
    /// retain ITG's separate head metrics, even when the graphics are shared.
    #[must_use]
    pub const fn head_fallback_part(&self, is_roll: bool, active: bool) -> NoteAnimPart {
        let part = match (is_roll, active) {
            (false, false) => SkinPart::HoldInactive,
            (false, true) => SkinPart::HoldActive,
            (true, false) => SkinPart::RollInactive,
            (true, true) => SkinPart::RollActive,
        };
        if self.custom_parts.contains(SkinPart::Arrows) || self.custom_parts.contains(part) {
            NoteAnimPart::Tap
        } else if is_roll {
            NoteAnimPart::RollHead
        } else {
            NoteAnimPart::HoldHead
        }
    }

    #[inline(always)]
    pub fn tap_mine_uv_phase(&self, song_seconds: f32, song_beat: f32, note_beat: f32) -> f32 {
        self.part_uv_phase(NoteAnimPart::Mine, song_seconds, song_beat, note_beat)
    }

    #[inline(always)]
    pub fn part_uv_translation(
        &self,
        part: NoteAnimPart,
        note_beat: f32,
        is_addition: bool,
    ) -> [f32; 2] {
        let metrics = self.note_display_metrics.part_texture_translate(part);
        let quantization_idx = if metrics.note_color_type == NoteColorType::Denominator {
            beat_to_note_type_index(note_beat)
        } else {
            0
        };
        self.note_display_metrics.part_uv_translation_for_quantization(
            part,
            note_beat,
            quantization_idx,
            is_addition,
        )
    }

    #[inline(always)]
    pub fn hold_visuals_for_col(&self, col: usize, is_roll: bool) -> &HoldVisuals<T> {
        if is_roll {
            self.roll_columns
                .get(col)
                .or_else(|| self.roll_columns.first())
                .unwrap_or(&self.roll)
        } else {
            self.hold_columns
                .get(col)
                .or_else(|| self.hold_columns.first())
                .unwrap_or(&self.hold)
        }
    }

    #[inline(always)]
    pub fn hold_explosion_for_col(&self, col: usize, is_roll: bool) -> Option<&T> {
        self.hold_visuals_for_col(col, is_roll)
            .explosion
            .as_ref()
            .or({
                if is_roll {
                    self.roll.explosion.as_ref()
                } else {
                    self.hold.explosion.as_ref()
                }
            })
    }

    #[inline(always)]
    pub fn receptor_step_behavior_for_col(
        &self,
        col: usize,
        window: Option<&str>,
    ) -> ReceptorStepBehavior {
        self.receptor_step_behaviors
            .get(col)
            .copied()
            .or_else(|| self.receptor_step_behaviors.first().copied())
            .unwrap_or_default()
            .for_window(window)
    }
}

#[inline(always)]
#[must_use]
pub fn bright_tap_explosion_key(window: &str) -> Option<&'static str> {
    match window {
        "W1" => Some("W1Bright"),
        "W2" => Some("W2Bright"),
        "W3" => Some("W3Bright"),
        "W4" => Some("W4Bright"),
        "W5" => Some("W5Bright"),
        "Held" => Some("HeldBright"),
        _ => None,
    }
}

const NOTE_TYPE_BY_48TH: [u8; 48] = [
    0, 8, 8, 7, 6, 8, 5, 8, 4, 7, 8, 8, 3, 8, 8, 7, 2, 8, 5, 8, 6, 7, 8, 8, 1, 8, 8, 7, 6, 8, 5, 8,
    2, 7, 8, 8, 3, 8, 8, 7, 4, 8, 5, 8, 6, 7, 8, 8,
];

#[inline(always)]
fn beat_to_note_type_index(beat: f32) -> u8 {
    let row = (beat * 48.0).round() as i32;
    NOTE_TYPE_BY_48TH[row.rem_euclid(48) as usize]
}

#[cfg(test)]
mod tests {
    use super::{
        HoldVisualParts, HoldVisuals, ItgCompiledSpriteOps, ItgHoldKind, ItgResolvedSprite,
        ItgRuntimeColumns, NoteskinRuntime, SkinParts, TapExplosion, TapExplosionLayer,
        TapExplosionMap, bright_tap_explosion_key, default_hold_visuals, default_tap_explosions,
        itg_apply_child_actor_commands, itg_apply_hold_explosions_by_col, itg_apply_loader_command,
        itg_direct_tap_explosion_resolved_layers, itg_first_actor_sprite_slot,
        itg_first_resolved_slot_or_fallback, itg_hit_mine_explosion_from_layers,
        itg_hit_mine_explosion_from_slot, itg_hold_explosion_from_resolved_layers,
        itg_hold_head_layers, itg_hold_visual_parts, itg_hold_visuals_from_parts,
        itg_lift_layers_for_col, itg_lift_layers_for_col_shared, itg_load_sprite_decl_slot,
        itg_mine_explosion_from_commands, itg_noteskin_runtime_compiled, itg_receptor_column,
        itg_receptor_glow_behavior_from_layers, itg_receptor_pulse_from_command,
        itg_resolve_actor_file_compiled, itg_resolve_actor_sprites_compiled,
        itg_resolve_actor_sprites_with_ops_compiled, itg_resolve_model_decl,
        itg_resolve_path_ref_decl, itg_resolve_ref_decl, itg_resolve_sprite_decl,
        itg_resolved_slots_with_model_draw, itg_roll_explosion_commands,
        itg_roll_explosion_from_resolved, itg_roll_explosion_from_resolved_layers,
        itg_roll_visuals_from_parts, itg_runtime_columns_compiled, itg_slot_with_active_model_draw,
        itg_tap_explosion_map_from_layers, itg_tap_explosion_map_from_resolved_layers,
        itg_tap_explosion_map_from_sources, itg_tap_explosions_by_col_compiled,
        itg_tap_note_column, itg_tap_note_layers,
    };
    use crate::explosion::{
        ItgTapExplosionMode, ItgTapExplosionSource, itg_has_tap_explosion_command,
    };
    use crate::{
        ExplosionAnimation, ExplosionSegment, ExplosionState, NoteAnimPart, NoteDisplayMetrics,
        NotePartAnimation, NotePartTextureTranslate, ReceptorGlowBehavior, ReceptorIdleGlow,
        ReceptorPulse, ReceptorReverseBehavior, ReceptorStepBehavior, ReceptorStepBehaviors, Style,
        TweenType, actor, compiled, itg,
    };
    use deadlib_collection::SmallVec;
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Slot(u8);

    #[test]
    fn hold_visuals_default_does_not_require_default_slot() {
        let visuals = HoldVisuals::<Slot>::default();
        assert!(visuals.head_inactive.is_none());
        assert!(visuals.head_active.is_none());
        assert!(visuals.explosion.is_none());
    }

    #[test]
    fn tap_explosion_duration_uses_longest_layer() {
        let short = ExplosionAnimation {
            initial: ExplosionState::default(),
            segments: vec![ExplosionSegment {
                duration: 0.25,
                tween: TweenType::Linear,
                start: ExplosionState::default(),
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
        };
        let long = ExplosionAnimation {
            initial: ExplosionState::default(),
            segments: vec![ExplosionSegment {
                duration: 0.75,
                tween: TweenType::Linear,
                start: ExplosionState::default(),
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
        };
        let explosion = TapExplosion::from_inline_layers(SmallVec::from_vec(vec![
            TapExplosionLayer {
                slot: Slot(1),
                animation: short,
            },
            TapExplosionLayer {
                slot: Slot(2),
                animation: long,
            },
        ]))
        .expect("layers should build tap explosion");

        assert_eq!(explosion.slot, Slot(1));
        assert!((explosion.duration() - 0.75).abs() <= f32::EPSILON);
    }

    #[test]
    fn noteskin_runtime_prefers_column_bright_tap_explosions() {
        let dim = TapExplosion::from_single(Slot(1), ExplosionAnimation::default());
        let bright = TapExplosion::from_single(Slot(2), ExplosionAnimation::default());
        let mut by_col = TapExplosionMap::new();
        by_col.insert("W1Bright".to_string(), bright);
        let runtime = NoteskinRuntime {
            tap_explosions: TapExplosionMap::from([("W1", dim)]),
            tap_explosions_by_col: vec![by_col],
            ..empty_runtime()
        };

        let explosion = runtime
            .tap_explosion_for_col_with_bright(0, "W1", true)
            .expect("bright column explosion should resolve");

        assert_eq!(explosion.slot, Slot(2));
        assert_eq!(bright_tap_explosion_key("Held"), Some("HeldBright"));
        assert_eq!(bright_tap_explosion_key("Miss"), None);
    }

    #[test]
    fn tap_explosion_registry_preserves_map_operations_for_custom_keys() {
        let make = |slot| TapExplosion::from_single(Slot(slot), ExplosionAnimation::default());
        let mut map = TapExplosionMap::new();
        assert!(map.insert_window("W1", make(1)).is_none());
        assert_eq!(
            map.insert("W1".to_owned(), make(2))
                .map(|explosion| explosion.slot),
            Some(Slot(1))
        );
        assert!(map.insert_window("Custom", make(3)).is_none());

        assert_eq!(map.len(), 2);
        assert_eq!(
            map.get("W1").map(|explosion| &explosion.slot),
            Some(&Slot(2))
        );
        assert_eq!(
            map.get("Custom").map(|explosion| &explosion.slot),
            Some(&Slot(3))
        );
        let mut keys = map.keys().collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(keys, ["Custom", "W1"]);
    }

    #[test]
    fn noteskin_runtime_falls_back_to_default_hold_visuals() {
        let runtime = NoteskinRuntime {
            hold: HoldVisuals {
                body_inactive: Some(Slot(1)),
                ..HoldVisuals::default()
            },
            roll_columns: vec![HoldVisuals {
                body_inactive: Some(Slot(2)),
                ..HoldVisuals::default()
            }],
            ..empty_runtime()
        };

        assert_eq!(
            runtime.hold_visuals_for_col(4, false).body_inactive,
            Some(Slot(1))
        );
        assert_eq!(
            runtime.hold_visuals_for_col(4, true).body_inactive,
            Some(Slot(2))
        );
    }

    #[test]
    fn noteskin_runtime_selects_column_or_default_hold_explosion() {
        let runtime = NoteskinRuntime {
            hold: HoldVisuals {
                explosion: Some(Slot(1)),
                ..HoldVisuals::default()
            },
            roll: HoldVisuals {
                explosion: Some(Slot(2)),
                ..HoldVisuals::default()
            },
            hold_columns: vec![HoldVisuals {
                explosion: Some(Slot(3)),
                ..HoldVisuals::default()
            }],
            ..empty_runtime()
        };

        assert_eq!(runtime.hold_explosion_for_col(0, false), Some(&Slot(3)));
        assert_eq!(runtime.hold_explosion_for_col(4, false), Some(&Slot(3)));
        assert_eq!(runtime.hold_explosion_for_col(0, true), Some(&Slot(2)));
    }

    #[test]
    fn default_hold_visuals_prefer_down_then_first_and_hold_for_roll() {
        let hold_columns = vec![
            HoldVisuals {
                body_inactive: Some(Slot(1)),
                ..HoldVisuals::default()
            },
            HoldVisuals {
                body_inactive: Some(Slot(2)),
                ..HoldVisuals::default()
            },
        ];
        let (hold, roll) = default_hold_visuals(&hold_columns, &[], 1);

        assert_eq!(hold.body_inactive, Some(Slot(2)));
        assert_eq!(roll.body_inactive, Some(Slot(2)));
    }

    #[test]
    fn hold_visuals_from_parts_fall_back_active_to_inactive() {
        let inactive_layers: Arc<[Slot]> = Arc::from([Slot(10)]);
        let hold = itg_hold_visuals_from_parts(HoldVisualParts {
            head_inactive: Some(Slot(1)),
            head_inactive_layers: Some(Arc::clone(&inactive_layers)),
            body_inactive: Some(Slot(2)),
            topcap_inactive: Some(Slot(3)),
            bottomcap_inactive: Some(Slot(4)),
            ..HoldVisualParts::default()
        });

        assert_eq!(hold.head_active, Some(Slot(1)));
        assert_eq!(hold.body_active, Some(Slot(2)));
        assert_eq!(hold.topcap_active, Some(Slot(3)));
        assert_eq!(hold.bottomcap_active, Some(Slot(4)));
        assert_eq!(hold.head_active_layers, Some(inactive_layers));
    }

    #[test]
    fn hold_visual_parts_skips_head_to_tap_mapped_heads() {
        let parts = itg_hold_visual_parts(
            ItgHoldKind::Hold,
            |element| element == "Hold Head Inactive",
            |element| {
                assert!(element.starts_with("Hold Head"));
                (Some(Slot(1)), Some(Arc::from([Slot(10)])))
            },
            |element| Some(Slot(element.len() as u8)),
        );

        assert_eq!(parts.head_inactive, None);
        assert_eq!(parts.head_inactive_layers, None);
        assert_eq!(parts.head_active, Some(Slot(1)));
        assert_eq!(
            parts.body_inactive,
            Some(Slot("Hold Body Inactive".len() as u8))
        );
        assert_eq!(
            parts.topcap_active,
            Some(Slot("Hold TopCap Active".len() as u8))
        );
    }

    #[test]
    fn hold_visual_parts_uses_roll_element_names() {
        let mut singles = Vec::new();
        let parts = itg_hold_visual_parts(
            ItgHoldKind::Roll,
            |_| false,
            |element| {
                assert!(element.starts_with("Roll Head"));
                (Some(Slot(element.len() as u8)), None)
            },
            |element| {
                singles.push(element.to_string());
                Some(Slot(element.len() as u8))
            },
        );

        assert_eq!(
            parts.head_inactive,
            Some(Slot("Roll Head Inactive".len() as u8))
        );
        assert_eq!(
            singles,
            vec![
                "Roll Body Inactive",
                "Roll Body Active",
                "Roll TopCap Inactive",
                "Roll TopCap Active",
                "Roll BottomCap Inactive",
                "Roll BottomCap Active",
            ]
        );
    }

    #[test]
    fn hold_head_layers_keep_stack_only_for_multi_layer_heads() {
        assert_eq!(itg_hold_head_layers::<Slot>(Vec::new()), (None, None));
        assert_eq!(itg_hold_head_layers(vec![Slot(1)]), (Some(Slot(1)), None));

        let (head, layers) = itg_hold_head_layers(vec![Slot(1), Slot(2)]);

        assert_eq!(head, Some(Slot(1)));
        assert_eq!(layers.as_deref(), Some(&[Slot(1), Slot(2)][..]));
    }

    #[test]
    fn roll_visuals_from_parts_fall_back_to_hold_visuals() {
        let hold = HoldVisuals {
            head_inactive: Some(Slot(1)),
            head_active: Some(Slot(2)),
            head_inactive_layers: Some(Arc::from([Slot(11)])),
            head_active_layers: Some(Arc::from([Slot(12)])),
            body_inactive: Some(Slot(3)),
            body_active: Some(Slot(4)),
            topcap_inactive: Some(Slot(5)),
            topcap_active: Some(Slot(6)),
            bottomcap_inactive: Some(Slot(7)),
            bottomcap_active: Some(Slot(8)),
            explosion: None,
            emitter: None,
        };

        let roll = itg_roll_visuals_from_parts(
            HoldVisualParts {
                body_inactive: Some(Slot(30)),
                ..HoldVisualParts::default()
            },
            &hold,
        );

        assert_eq!(roll.head_inactive, Some(Slot(1)));
        assert_eq!(roll.head_active, Some(Slot(2)));
        assert_eq!(roll.body_inactive, Some(Slot(30)));
        assert_eq!(roll.body_active, Some(Slot(30)));
        assert_eq!(roll.topcap_active, Some(Slot(6)));
        assert_eq!(roll.bottomcap_active, Some(Slot(8)));
    }

    #[test]
    fn default_tap_explosions_prefer_down_then_first_nonempty() {
        let first = TapExplosion::from_single(Slot(1), ExplosionAnimation::default());
        let down = TapExplosion::from_single(Slot(2), ExplosionAnimation::default());

        let selected = default_tap_explosions(
            &[
                TapExplosionMap::from([("W1", first.clone())]),
                TapExplosionMap::from([("W1", down)]),
            ],
            1,
        );
        assert_eq!(
            selected.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(2))
        );

        let selected = default_tap_explosions(
            &[
                TapExplosionMap::from([("W1", first)]),
                TapExplosionMap::new(),
            ],
            1,
        );
        assert_eq!(
            selected.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(1))
        );
    }

    #[test]
    fn roll_explosion_commands_prefer_actor_then_metrics() {
        let actor_commands =
            HashMap::from([("rolloncommand".to_string(), "diffusealpha,1".to_string())]);
        let commands = itg_roll_explosion_commands(Some(&actor_commands), |_| {
            Some("diffusealpha,0".to_string())
        })
        .expect("actor commands should be selected");
        assert_eq!(commands, actor_commands);

        let commands = itg_roll_explosion_commands(None, |key| match key {
            "RollOnCommand" => Some("diffusealpha,1".to_string()),
            "RollOffCommand" => Some("diffusealpha,0".to_string()),
            _ => None,
        })
        .expect("metric commands should be selected");
        assert_eq!(
            commands.get("rolloncommand").map(String::as_str),
            Some("diffusealpha,1")
        );
        assert_eq!(
            commands.get("rolloffcommand").map(String::as_str),
            Some("diffusealpha,0")
        );

        assert!(itg_roll_explosion_commands(None, |_| None).is_none());
    }

    #[test]
    fn roll_explosion_from_resolved_respects_blank_and_fallback_policy() {
        let actor_commands =
            HashMap::from([("rolloncommand".to_string(), "diffusealpha,1".to_string())]);

        assert_eq!(
            itg_roll_explosion_from_resolved::<Slot>(
                true,
                Some(Slot(1)),
                Some(Slot(2)),
                |_| String::new(),
                Some(&actor_commands),
                |_| None,
                |slot, _, _| slot.clone(),
            ),
            None
        );

        let selected = itg_roll_explosion_from_resolved(
            false,
            Some(Slot(1)),
            Some(Slot(2)),
            |slot| match slot.0 {
                1 => "noteskins/common/common/Fallback Hold Explosion.png".to_string(),
                2 => "noteskins/dance/default/Down Hold Explosion.png".to_string(),
                _ => String::new(),
            },
            Some(&actor_commands),
            |_| None,
            |slot, commands, key| {
                assert_eq!(slot, &Slot(2));
                assert!(commands.contains_key(key));
                Slot(9)
            },
        );

        assert_eq!(selected, Some(Slot(9)));

        let selected = itg_roll_explosion_from_resolved(
            false,
            Some(Slot(1)),
            Some(Slot(2)),
            |slot| match slot.0 {
                1 => "noteskins/dance/default/Down Roll Explosion.png".to_string(),
                2 => "noteskins/dance/default/Down Hold Explosion.png".to_string(),
                _ => String::new(),
            },
            Some(&actor_commands),
            |_| None,
            |slot, _, _| slot.clone(),
        );

        assert_eq!(selected, Some(Slot(1)));
    }

    #[test]
    fn roll_explosion_from_resolved_layers_selects_wrapper_commands() {
        let wrapper = [
            ItgResolvedSprite {
                element: "Roll Explosion".to_string(),
                slot: Slot(6),
                commands: HashMap::new(),
            },
            ItgResolvedSprite {
                element: "Explosion".to_string(),
                slot: Slot(7),
                commands: HashMap::from([(
                    "rolloncommand".to_string(),
                    "linear,0.2;diffusealpha,0".to_string(),
                )]),
            },
            ItgResolvedSprite {
                element: "Roll Explosion".to_string(),
                slot: Slot(8),
                commands: HashMap::from([("rolloncommand".to_string(), "zoom,2".to_string())]),
            },
        ];

        let selected = itg_roll_explosion_from_resolved_layers(
            &wrapper,
            false,
            Some(Slot(1)),
            Some(Slot(2)),
            |slot| match slot.0 {
                1 => "noteskins/common/common/Fallback Hold Explosion.png".to_string(),
                2 => "noteskins/dance/default/Down Hold Explosion.png".to_string(),
                _ => String::new(),
            },
            |_| panic!("wrapper commands should take precedence over metrics"),
            |slot, commands, key| {
                assert_eq!(slot, &Slot(2));
                assert_eq!(commands.get(key).unwrap(), "linear,0.2;diffusealpha,0");
                Slot(12)
            },
        );

        assert_eq!(selected, Some(Slot(12)));
    }

    #[test]
    fn roll_explosion_hint_without_on_command_uses_metrics() {
        let wrapper = [ItgResolvedSprite {
            element: "Roll Explosion".to_string(),
            slot: Slot(7),
            commands: HashMap::from([("rolloffcommand".to_string(), "zoom,2".to_string())]),
        }];
        let mut metrics_read = Vec::new();
        let selected = itg_roll_explosion_from_resolved_layers(
            &wrapper,
            false,
            Some(Slot(1)),
            Some(Slot(2)),
            |slot| match slot.0 {
                1 => "noteskins/common/common/Fallback Hold Explosion.png".to_string(),
                2 => "noteskins/dance/default/Down Hold Explosion.png".to_string(),
                _ => String::new(),
            },
            |key| {
                metrics_read.push(key.to_string());
                (key == "RollOnCommand").then(|| "zoom,3".to_string())
            },
            |slot, commands, key| {
                assert_eq!(slot, &Slot(2));
                assert_eq!(commands.len(), 1);
                assert_eq!(commands.get(key).unwrap(), "zoom,3");
                Slot(12)
            },
        );
        assert_eq!(selected, Some(Slot(12)));
        assert_eq!(metrics_read, ["RollOnCommand", "RollOffCommand"]);
    }

    #[test]
    fn hold_explosion_from_resolved_layers_uses_wrapper_command_policy() {
        let wrapper = [ItgResolvedSprite {
            element: "Explosion".to_string(),
            slot: Slot(1),
            commands: HashMap::from([(
                "holdingoncommand".to_string(),
                "linear,0.2;diffusealpha,0".to_string(),
            )]),
        }];
        let source = [ItgResolvedSprite {
            element: "Hold Explosion".to_string(),
            slot: Slot(2),
            commands: HashMap::new(),
        }];

        let selected = itg_hold_explosion_from_resolved_layers(
            &wrapper,
            &source,
            "holdingoncommand",
            "hold explosion",
            false,
            None,
            || panic!("direct fallback should be lazy"),
            || panic!("wrapped fallback should be lazy"),
            |slot, commands, key| {
                assert!(commands.contains_key(key));
                Slot(slot.0 + 10)
            },
        );

        assert_eq!(selected, Some(Slot(11)));
    }

    #[test]
    fn hold_explosion_from_resolved_layers_uses_root_fallbacks() {
        let selected = itg_hold_explosion_from_resolved_layers(
            &[],
            &[],
            "holdingoncommand",
            "hold explosion",
            false,
            Some(Slot(9)),
            || Some(Slot(3)),
            || panic!("wrapped fallback should be lazy after direct slot"),
            |slot, _, _| slot,
        );
        assert_eq!(selected, Some(Slot(3)));

        let blank = itg_hold_explosion_from_resolved_layers(
            &[],
            &[],
            "holdingoncommand",
            "hold explosion",
            true,
            Some(Slot(9)),
            || Some(Slot(3)),
            || vec![Slot(4)],
            |slot, _, _| slot,
        );
        assert_eq!(blank, None);
    }

    #[test]
    fn itg_mine_explosion_builds_layers_from_actor_commands() {
        let explosion = itg_mine_explosion_from_commands(
            Slot(7),
            &HashMap::from([
                (
                    "ecommand".to_string(),
                    "diffusealpha,1;linear,0.2;diffusealpha,0".to_string(),
                ),
                ("initcommand".to_string(), "zoom,0.5".to_string()),
            ]),
        )
        .expect("actor mine command should build explosion");

        assert_eq!(explosion.slot, Slot(7));
        assert_eq!(explosion.layers.len(), 1);
        assert_eq!(explosion.animation.initial.zoom, 0.5);
        assert!((explosion.duration() - 0.2).abs() <= f32::EPSILON);
    }

    #[test]
    fn itg_mine_explosion_preserves_fixed_layer_order_and_primary_animation() {
        let explosion = itg_mine_explosion_from_commands(
            Slot(7),
            &HashMap::from([
                ("initcommand".to_owned(), "zoom,0.5".to_owned()),
                (
                    "ecommand".to_owned(),
                    "linear,0.2;diffusealpha,0".to_owned(),
                ),
                (
                    "e2command".to_owned(),
                    "accelerate,0.4;rotationz,90".to_owned(),
                ),
            ]),
        )
        .expect("two actor mine commands should build two layers");

        assert_eq!(explosion.layers.len(), 2);
        assert_eq!(explosion.layers[0].slot, Slot(7));
        assert_eq!(explosion.layers[1].slot, Slot(7));
        assert_eq!(explosion.animation.initial.zoom, 0.5);
        assert_eq!(explosion.animation.duration(), 0.2);
        assert_eq!(explosion.layers[0].animation.duration(), 0.2);
        assert_eq!(explosion.layers[1].animation.duration(), 0.4);
        assert_eq!(
            explosion.layers[1].animation.segments[0].end_rotation_z,
            Some(crate::ExplosionAngle::Fixed(90.0))
        );
    }

    #[test]
    fn tap_note_layers_only_use_fallback_when_empty() {
        let layers = itg_tap_note_layers(vec![Slot(1)], || panic!("fallback should be lazy"));
        assert_eq!(layers, vec![Slot(1)]);

        let layers = itg_tap_note_layers(Vec::new(), || Some(Slot(2)));
        assert_eq!(layers, vec![Slot(2)]);

        let layers = itg_tap_note_layers::<Slot>(Vec::new(), || None);
        assert!(layers.is_empty());
    }

    #[test]
    fn tap_note_column_sorts_layers_and_expands_quantizations() {
        #[derive(Clone, Debug, PartialEq)]
        struct Layer {
            id: u8,
            has_model: bool,
            uv_velocity: [f32; 2],
        }

        let column = itg_tap_note_column(
            vec![
                Layer {
                    id: 2,
                    has_model: true,
                    uv_velocity: [0.0, 0.0],
                },
                Layer {
                    id: 3,
                    has_model: false,
                    uv_velocity: [0.0, 0.0],
                },
                Layer {
                    id: 1,
                    has_model: true,
                    uv_velocity: [0.5, 0.0],
                },
            ],
            2,
            |layer| (layer.has_model, layer.uv_velocity),
        )
        .expect("tap note column");

        assert_eq!(column.base.id, 1);
        assert_eq!(
            column
                .layers
                .iter()
                .map(|layer| layer.id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(column.notes, vec![column.layers[0].clone(); 2]);
        assert_eq!(&*column.note_layers[0], column.layers.as_slice());
        assert_eq!(&*column.note_layers[1], column.layers.as_slice());
        assert!(Arc::ptr_eq(&column.note_layers[0], &column.note_layers[1]));
    }

    #[test]
    fn resolved_slots_apply_model_draw_programs() {
        let sprites = vec![ItgResolvedSprite {
            element: "Tap Note".to_string(),
            slot: 7,
            commands: HashMap::from([("initcommand".to_string(), "zoom,2".to_string())]),
        }];

        let slots = itg_resolved_slots_with_model_draw(sprites, |slot, draw, _, _| {
            *slot += draw.zoom[0] as i32;
        });

        assert_eq!(slots, vec![9]);
    }

    #[test]
    fn runtime_columns_compiled_builds_column_runtime_state() {
        let data = itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let style = Style {
            num_cols: 1,
            num_players: 1,
        };
        let compiled = compiled::CompiledLoader::default();

        let columns = itg_runtime_columns_compiled(
            &data,
            style,
            &compiled,
            4,
            |_, element| {
                if element == "Receptor" {
                    vec![ItgResolvedSprite {
                        element: element.to_string(),
                        slot: 10,
                        commands: HashMap::from([(
                            "initcommand".to_string(),
                            "zoom,2".to_string(),
                        )]),
                    }]
                } else {
                    Vec::new()
                }
            },
            |_, element| match element {
                "Tap Note" => vec![1],
                "Tap Lift" => vec![2],
                "Tap Mine" => vec![3, 6, 7, 8, 9],
                "Hold Head Inactive" | "Hold Head Active" => vec![4],
                "Roll Head Inactive" | "Roll Head Active" => vec![5],
                _ => Vec::new(),
            },
            |_, _| Some(40),
            |_| Some(90),
            |slot, _| *slot += 100,
            |_| 1.0,
            |_| (false, [0.0, 0.0]),
        )
        .expect("one-column runtime should build");

        assert_eq!(columns.notes, vec![1, 1, 1, 1]);
        assert_eq!(columns.note_layers.len(), 4);
        assert_eq!(columns.lift_note_layers.len(), 4);
        assert_eq!(columns.receptor_off, vec![110]);
        assert_eq!(columns.receptor_pulse_command.as_deref(), Some("zoom,2"));
        assert_eq!(columns.mines, vec![Some(3)]);
        assert_eq!(columns.mine_layers[0].as_ref(), [3, 6, 7, 8, 9]);
        assert_eq!(columns.hold_columns.len(), 1);
        assert_eq!(columns.hold_columns[0].head_inactive, Some(4));
        assert_eq!(columns.roll_columns.len(), 1);
        assert_eq!(columns.roll_columns[0].head_active, Some(5));
    }

    #[test]
    fn hold_explosion_helper_updates_hold_and_roll_columns() {
        let mut hold_columns = vec![HoldVisuals::<i32>::default(), HoldVisuals::default()];
        let mut roll_columns = vec![HoldVisuals::<i32>::default()];
        let mut calls = Vec::new();

        itg_apply_hold_explosions_by_col(
            4,
            &mut hold_columns,
            &mut roll_columns,
            Some(&10),
            Some(&20),
            |button, active_key, element_hint, request_element, fallback| {
                calls.push(format!(
                    "{button}:{active_key}:{element_hint}:{request_element}:{}",
                    fallback.copied().unwrap_or_default()
                ));
                Some(fallback.copied().unwrap_or_default() + button.len() as i32)
            },
        );

        assert_eq!(hold_columns[0].explosion, Some(14));
        assert_eq!(hold_columns[1].explosion, Some(14));
        assert_eq!(roll_columns[0].explosion, Some(24));
        assert_eq!(
            calls,
            [
                "Left:holdingoncommand:hold explosion:Hold Explosion:10",
                "Down:holdingoncommand:hold explosion:Hold Explosion:10",
                "Left:rolloncommand:roll explosion:Roll Explosion:20",
            ]
            .map(str::to_string)
        );
    }

    #[test]
    fn tap_explosions_by_col_compiled_uses_down_cache_and_column_lookups() {
        let data = itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let style = Style {
            num_cols: 2,
            num_players: 1,
        };
        let compiled = compiled::CompiledLoader::default();
        let down = vec![ItgResolvedSprite {
            element: "Explosion".to_string(),
            slot: 1,
            commands: HashMap::from([("w1command".to_string(), "linear,0.1".to_string())]),
        }];
        let mut calls = Vec::new();

        let maps = itg_tap_explosions_by_col_compiled(
            &data,
            style,
            &compiled,
            &down,
            |button, element| {
                calls.push(format!("{button}:{element}"));
                if button == "Down" {
                    return Vec::new();
                }
                vec![ItgResolvedSprite {
                    element: element.to_string(),
                    slot: 2,
                    commands: HashMap::from([("w1command".to_string(), "linear,0.2".to_string())]),
                }]
            },
        );

        assert_eq!(maps.len(), 2);
        assert_eq!(maps[0].get("W1").map(|explosion| explosion.slot), Some(2));
        assert_eq!(maps[1].get("W1").map(|explosion| explosion.slot), Some(1));
        assert!(calls.iter().any(|call| call == "Left:Explosion"));
        assert!(!calls.iter().any(|call| call == "Down:Explosion"));
    }

    #[test]
    fn runtime_compiled_assembles_post_column_state() {
        let data = itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let style = Style {
            num_cols: 1,
            num_players: 1,
        };
        let columns = ItgRuntimeColumns {
            notes: vec![Slot(1)],
            note_layers: vec![Arc::from([Slot(1)])],
            lift_note_layers: vec![Arc::from([Slot(2)])],
            receptor_off: vec![Slot(3)],
            receptor_glow: vec![None],
            receptor_idle_glow_layers: vec![None],
            receptor_overlays: Vec::new(),
            receptor_off_reverse: vec![ReceptorReverseBehavior::default()],
            receptor_glow_reverse: vec![ReceptorReverseBehavior::default()],
            receptor_idle_glow_reverse: vec![ReceptorReverseBehavior::default()],
            receptor_step_behaviors: vec![ReceptorStepBehaviors::default()],
            receptor_idle_glow: ReceptorIdleGlow::None,
            mines: vec![Some(Slot(4))],
            mine_layers: vec![Arc::from([Slot(4)])],
            hold_columns: vec![HoldVisuals {
                head_inactive: Some(Slot(5)),
                ..Default::default()
            }],
            roll_columns: vec![HoldVisuals {
                head_inactive: Some(Slot(6)),
                ..Default::default()
            }],
            receptor_pulse_command: Some("zoom,1".to_string()),
        };
        let mut hold_calls = Vec::new();

        let runtime = itg_noteskin_runtime_compiled(
            &data,
            style,
            &compiled::CompiledLoader::default(),
            NoteDisplayMetrics::default(),
            true,
            columns,
            |_, element| match element {
                "Explosion" => vec![ItgResolvedSprite {
                    element: "Explosion".to_string(),
                    slot: Slot(10),
                    commands: HashMap::from([
                        ("w1command".to_string(), "linear,0.1".to_string()),
                        ("hitminecommand".to_string(), "linear,0.2".to_string()),
                    ]),
                }],
                "Receptor" => vec![ItgResolvedSprite {
                    element: "Receptor".to_string(),
                    slot: Slot(11),
                    commands: HashMap::new(),
                }],
                _ => Vec::new(),
            },
            |_, _, button, active_key, _, _, asset_element, texture_prefix, fallback| {
                hold_calls.push(format!(
                    "{button}:{active_key}:{}:{}",
                    asset_element.unwrap_or("-"),
                    texture_prefix.unwrap_or("-")
                ));
                fallback.cloned().or_else(|| {
                    Some(if active_key == "holdingoncommand" {
                        Slot(21)
                    } else {
                        Slot(31)
                    })
                })
            },
            |_, _| Some(Slot(40)),
            |_, _| Some(Slot(41)),
            |mines| {
                mines
                    .iter()
                    .map(|slot| slot.as_ref().map(|s| Slot(s.0 + 100)))
                    .collect()
            },
            |slot| format!("slot{}", slot.0),
            |slot, _, _| Slot(slot.0 + 1),
        );

        assert_eq!(runtime.hold.explosion, Some(Slot(21)));
        assert_eq!(runtime.roll.explosion, Some(Slot(31)));
        assert_eq!(runtime.hold_columns[0].explosion, Some(Slot(21)));
        assert_eq!(runtime.roll_columns[0].explosion, Some(Slot(31)));
        assert_eq!(
            runtime
                .tap_explosions
                .get("W1")
                .map(|explosion| explosion.slot.clone()),
            Some(Slot(10))
        );
        assert_eq!(
            runtime.mine_hit_explosion.map(|explosion| explosion.slot),
            Some(Slot(10))
        );
        assert_eq!(runtime.mine_fill_slots, vec![Some(Slot(104))]);
        assert_eq!(runtime.column_xs, vec![0]);
        assert!(
            hold_calls.iter().any(|call| {
                call == "Down:holdingoncommand:Hold Explosion:_down hold explosion"
            })
        );
        assert!(
            hold_calls
                .iter()
                .any(|call| call == "Down:rolloncommand:Roll Explosion:_down hold explosion")
        );
    }

    #[test]
    fn actor_sprites_with_ops_compiled_owns_reference_recursion() {
        let root =
            std::env::temp_dir().join(format!("deadsync-noteskin-runtime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create runtime test dir");
        let tap_path = root.join("Down Tap Note.lua");
        let fake_path = root.join("Down Fake.lua");
        let fake_texture = root.join("Down Fake.png");
        std::fs::write(&tap_path, "return {}").expect("write tap actor");
        std::fs::write(&fake_path, "return {}").expect("write fake actor");
        std::fs::write(&fake_texture, []).expect("write fake texture");

        let data = itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let compiled = compiled::CompiledLoader::default();
        let compiled_actors = compiled::CompiledActors {
            version: compiled::CACHE_SCHEMA_VERSION,
            files: vec![
                crate::compiled::CompiledActorFile {
                    key: crate::compiled::actor_manifest_key(&data.search_dirs, &tap_path)
                        .expect("tap manifest key"),
                    decl: crate::actor::ItgLuaActorDecl {
                        refs: vec![crate::actor::ItgLuaRefDecl {
                            button_override: None,
                            element: "Fake".to_string(),
                            wrapper_expr: None,
                            frame_override: None,
                            condition_expr: None,
                            commands: HashMap::new(),
                        }],
                        ..Default::default()
                    },
                },
                crate::compiled::CompiledActorFile {
                    key: crate::compiled::actor_manifest_key(&data.search_dirs, &fake_path)
                        .expect("fake manifest key"),
                    decl: crate::actor::ItgLuaActorDecl {
                        sprites: vec![crate::actor::ItgLuaSpriteDecl {
                            texture_expr: "Down Fake.png".to_string(),
                            frame0: 0,
                            frame_count: 1,
                            frame_indices: None,
                            frame_delays: None,
                            commands: HashMap::new(),
                        }],
                        ..Default::default()
                    },
                },
            ],
        };

        let sprites = itg_resolve_actor_sprites_with_ops_compiled(
            &data,
            &compiled,
            &compiled_actors,
            "Down",
            "Tap Note",
            None,
            "StepsType_Dance_Single",
            ItgCompiledSpriteOps {
                prepare_commands: |_| {},
                load_texture: |_| Some(Slot(7)),
                load_frame: |_, _| None,
                load_animated: |_, _, _, _, _, _| None,
                load_all_frames: |_, _, _| None,
                apply_model: |_, _| {},
                apply_model_draw: |_, _, _, _| {},
                apply_receptor_init: |_, _| {},
                apply_xy_rotation: |_, _, _| {},
                apply_rotation: |_, _| {},
                apply_frame: |_, _| {},
                apply_state: |_, _| {},
                apply_masks: |_| {},
                apply_loader_command: |_, _| {},
                apply_active_cmd: |slot, _, _| slot.clone(),
                mine_fill_slots: |mines| mines.to_vec(),
                base_zoom: |_| 1.0,
                model_info: |_| (false, [0.0, 0.0]),
                texture_key: |slot| format!("slot{}", slot.0),
            },
        );

        assert_eq!(
            sprites
                .iter()
                .map(|sprite| sprite.slot.clone())
                .collect::<Vec<_>>(),
            vec![Slot(7)]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn loader_command_applies_nonempty_command_to_slots() {
        let mut sprites = vec![
            ItgResolvedSprite {
                element: "Tap Note".to_string(),
                slot: 1,
                commands: HashMap::new(),
            },
            ItgResolvedSprite {
                element: "Tap Mine".to_string(),
                slot: 2,
                commands: HashMap::new(),
            },
        ];

        itg_apply_loader_command(&mut sprites, Some("zoom,3"), |slot, command| {
            *slot += command.len() as i32;
        });
        assert_eq!(
            sprites.iter().map(|sprite| sprite.slot).collect::<Vec<_>>(),
            vec![7, 8]
        );

        itg_apply_loader_command(&mut sprites, Some("   "), |slot, _| *slot += 10);
        assert_eq!(
            sprites.iter().map(|sprite| sprite.slot).collect::<Vec<_>>(),
            vec![7, 8]
        );
    }

    #[test]
    fn child_actor_commands_apply_frame_then_merged_state() {
        let first = HashMap::from([
            ("initcommand".to_string(), "zoom,2".to_string()),
            ("diffuse".to_string(), "red".to_string()),
        ]);
        let second = HashMap::from([
            ("initcommand".to_string(), "zoom,4".to_string()),
            ("glow".to_string(), "blue".to_string()),
        ]);
        let mut sprites = vec![ItgResolvedSprite {
            element: "Tap Note".to_string(),
            slot: 1,
            commands: HashMap::from([("base".to_string(), "true".to_string())]),
        }];
        let calls = std::cell::RefCell::new(Vec::new());

        itg_apply_child_actor_commands(
            &mut sprites,
            Some(3),
            &[&first, &second],
            |slot, frame| {
                calls.borrow_mut().push(format!("frame:{frame}:{slot}"));
                *slot += frame as i32;
            },
            |slot, commands| {
                calls.borrow_mut().push(format!(
                    "state:{}:{}",
                    commands.get("initcommand").unwrap(),
                    slot
                ));
                *slot += commands.len() as i32;
            },
        );

        assert_eq!(sprites[0].slot, 8);
        assert_eq!(
            calls.into_inner(),
            ["frame:3:1".to_string(), "state:zoom,4:4".to_string()]
        );
        assert_eq!(
            sprites[0].commands.get("base").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            sprites[0].commands.get("initcommand").map(String::as_str),
            Some("zoom,4")
        );
        assert_eq!(
            sprites[0].commands.get("diffuse").map(String::as_str),
            Some("red")
        );
        assert_eq!(
            sprites[0].commands.get("glow").map(String::as_str),
            Some("blue")
        );
    }

    #[test]
    fn active_model_draw_helper_applies_selected_command() {
        let commands = HashMap::from([
            ("initcommand".to_string(), "zoom,2".to_string()),
            ("holdingoncommand".to_string(), "zoom,4".to_string()),
        ]);

        let slot = itg_slot_with_active_model_draw(
            &1,
            &commands,
            "holdingoncommand",
            |slot, draw, _, _| {
                *slot += draw.zoom[0] as i32;
            },
        );

        assert_eq!(slot, 5);
    }

    #[test]
    fn first_resolved_slot_precedes_fallback_and_blank_suppresses_fallback() {
        let sprites = vec![ItgResolvedSprite {
            element: "Hold Body Active".to_string(),
            slot: 4,
            commands: HashMap::new(),
        }];

        assert_eq!(
            itg_first_resolved_slot_or_fallback(sprites, false, || Some(9)),
            Some(4)
        );
        assert_eq!(
            itg_first_resolved_slot_or_fallback(
                Vec::<ItgResolvedSprite<i32>>::new(),
                false,
                || { Some(9) }
            ),
            Some(9)
        );
        assert_eq!(
            itg_first_resolved_slot_or_fallback(Vec::<ItgResolvedSprite<i32>>::new(), true, || {
                Some(9)
            }),
            None
        );
    }

    #[test]
    fn actor_sprite_resolution_applies_loader_request_policy() {
        let root = std::env::temp_dir().join(format!(
            "deadsync-actor-loader-policy-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let search_dir = root.join("dance").join("default");
        std::fs::create_dir_all(&search_dir).unwrap();
        let actor_path = search_dir.join("Up Tap Note.lua");
        std::fs::write(&actor_path, []).unwrap();

        let data = itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: itg::IniData::default(),
            search_dirs: vec![search_dir],
        };
        let loader = compiled::CompiledLoader {
            version: compiled::CACHE_SCHEMA_VERSION,
            game: "dance".to_string(),
            skin: "default".to_string(),
            entries: vec![compiled::CompiledLoaderEntry {
                button: "Left".to_string(),
                element: "Tap Note".to_string(),
                color: None,
                load_button: "Up".to_string(),
                load_element: "Tap Note".to_string(),
                blank: false,
                rotation_x: Some(10),
                rotation_y: Some(20),
                rotation_z: Some(90),
                init_command: Some("zoom,2".to_string()),
            }],
        };

        let sprites = itg_resolve_actor_sprites_compiled::<i32>(
            &data,
            &loader,
            "Left",
            "Tap Note",
            |path, rotation_x, rotation_y, rotation_z, depth, visiting, arg0_path| {
                assert_eq!(path, actor_path.as_path());
                assert_eq!(rotation_x, Some(10));
                assert_eq!(rotation_y, Some(20));
                assert_eq!(rotation_z, Some(90));
                assert_eq!(depth, 0);
                assert!(arg0_path.is_none());
                assert!(visiting.contains(&compiled::actor_visit_key("Left", "Tap Note")));
                vec![ItgResolvedSprite {
                    element: "Tap Note".to_string(),
                    slot: 7,
                    commands: HashMap::new(),
                }]
            },
            |sprites, command| {
                assert_eq!(command, Some("zoom,2"));
                for sprite in sprites {
                    sprite
                        .commands
                        .insert("initcommand".to_string(), command.unwrap().to_string());
                }
            },
        );

        assert_eq!(sprites.len(), 1);
        assert_eq!(sprites[0].slot, 7);
        assert_eq!(
            sprites[0].commands.get("initcommand").map(String::as_str),
            Some("zoom,2")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn actor_sprite_resolution_suppresses_blank_requests() {
        let data = itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let loader = compiled::CompiledLoader {
            version: compiled::CACHE_SCHEMA_VERSION,
            game: "dance".to_string(),
            skin: "default".to_string(),
            entries: vec![compiled::CompiledLoaderEntry {
                button: "Left".to_string(),
                element: "Tap Note".to_string(),
                color: None,
                load_button: String::new(),
                load_element: String::new(),
                blank: true,
                rotation_x: None,
                rotation_y: None,
                rotation_z: None,
                init_command: Some("zoom,2".to_string()),
            }],
        };

        let sprites = itg_resolve_actor_sprites_compiled::<i32>(
            &data,
            &loader,
            "Left",
            "Tap Note",
            |_, _, _, _, _, _, _| panic!("blank loader requests should not resolve files"),
            |_, _| panic!("blank loader requests should not apply commands"),
        );

        assert!(sprites.is_empty());
    }

    #[test]
    fn first_actor_sprite_slot_uses_texture_loader_for_non_lua_paths() {
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let actors = crate::compiled::CompiledActors::default();
        let slot = itg_first_actor_sprite_slot(
            &data,
            &actors,
            std::path::Path::new("Tap Note.png"),
            |path| Some(format!("texture:{}", path.display())),
            |_, _| panic!("frame loader should not run"),
            |_, _, _, _, _, _| panic!("animated loader should not run"),
            |_, _, _| None,
        );

        assert_eq!(slot.as_deref(), Some("texture:Tap Note.png"));
    }

    #[test]
    fn actor_file_resolver_loads_non_lua_paths() {
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let actors = crate::compiled::CompiledActors::default();
        let mut visiting = HashSet::new();

        let sprites = itg_resolve_actor_file_compiled(
            &data,
            &actors,
            "Down",
            "Tap Note",
            None,
            "StepsType_Dance_Single",
            std::path::Path::new("Tap Note.png"),
            None,
            None,
            Some(90),
            0,
            &mut visiting,
            None,
            |_| {},
            |_| Some(1),
            |path, frame| {
                assert_eq!(path, std::path::Path::new("Tap Note.png"));
                assert_eq!(frame, 0);
                Some(5)
            },
            |_, _, _, _, _, _| panic!("animated loader should not run"),
            |path, delay, beat_based| {
                assert_eq!(path, std::path::Path::new("Tap Note.png"));
                assert_eq!(delay, Some(0.1));
                assert!(!beat_based);
                None
            },
            |_, _| panic!("model plan should not apply"),
            |_, _, _| {},
            |slot, rotation_z| *slot += rotation_z / 10,
            |_, _| panic!("frame override should not apply"),
            |_, _| panic!("state commands should not apply"),
            |_, _, _| panic!("non-lua paths should not recurse"),
            |_, _, _| panic!("non-lua paths should not resolve references"),
        );

        assert!(visiting.is_empty());
        assert_eq!(sprites.len(), 1);
        assert_eq!(sprites[0].element, "Tap Note");
        assert_eq!(sprites[0].slot, 14);
        assert!(sprites[0].commands.is_empty());
    }

    #[test]
    fn actor_file_resolver_uses_compiled_actor_declarations() {
        let root = std::env::temp_dir().join(format!(
            "deadsync-actor-file-resolver-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let search_dir = root.join("dance").join("default");
        std::fs::create_dir_all(&search_dir).unwrap();
        let actor_path = search_dir.join("Down Tap Note.lua");
        let texture_path = search_dir.join("Tap Note.png");
        std::fs::write(&texture_path, []).unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![search_dir],
        };
        let actors = crate::compiled::CompiledActors {
            version: crate::compiled::CACHE_SCHEMA_VERSION,
            files: vec![crate::compiled::CompiledActorFile {
                key: "dance/default/down tap note.lua".to_string(),
                decl: crate::actor::ItgLuaActorDecl {
                    sprites: vec![crate::actor::ItgLuaSpriteDecl {
                        texture_expr: "\"Tap Note.png\"".to_string(),
                        frame0: 2,
                        frame_count: 1,
                        frame_indices: None,
                        frame_delays: None,
                        commands: HashMap::from([(
                            "initcommand".to_string(),
                            "zoom,2".to_string(),
                        )]),
                    }],
                    ..crate::actor::ItgLuaActorDecl::default()
                },
            }],
        };
        let mut visiting = HashSet::new();

        let sprites = itg_resolve_actor_file_compiled(
            &data,
            &actors,
            "Down",
            "Tap Note",
            None,
            "StepsType_Dance_Single",
            &actor_path,
            None,
            None,
            Some(90),
            0,
            &mut visiting,
            None,
            |_| {},
            |_| Some(1),
            |path, frame| {
                assert_eq!(path, texture_path.as_path());
                assert_eq!(frame, 2);
                Some(5)
            },
            |_, _, _, _, _, _| panic!("animated loader should not run"),
            |_, _, _| panic!("explicit frame should not load default states"),
            |_, _| panic!("model plan should not apply"),
            |_, _, _| {},
            |slot, rotation_z| *slot += rotation_z / 10,
            |_, _| panic!("frame override should not apply"),
            |slot, commands| *slot += commands.len() as i32,
            |_, _, _| panic!("sprite-only actor files should not recurse"),
            |_, _, _| panic!("sprite-only actor files should not resolve references"),
        );

        assert!(visiting.is_empty());
        assert_eq!(sprites.len(), 1);
        assert_eq!(sprites[0].element, "Tap Note");
        assert_eq!(sprites[0].slot, 15);
        assert_eq!(
            sprites[0].commands.get("initcommand").map(String::as_str),
            Some("zoom,2")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn first_actor_sprite_slot_uses_compiled_animation_metadata() {
        #[derive(Debug, PartialEq)]
        enum Loaded {
            Texture,
            Frame,
            Animated {
                path: std::path::PathBuf,
                frame0: usize,
                frame_count: usize,
                frame_indices: Option<Vec<usize>>,
                frame_delays: Option<Vec<f32>>,
                beat_based: bool,
            },
        }

        let root = std::env::temp_dir().join(format!(
            "deadsync-first-actor-sprite-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let search_dir = root.join("dance").join("default");
        std::fs::create_dir_all(&search_dir).unwrap();
        let texture_path = search_dir.join("Tap Note.png");
        std::fs::write(&texture_path, []).unwrap();
        let actor_path = search_dir.join("Down Tap Note.lua");
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![search_dir],
        };
        let actors = crate::compiled::CompiledActors {
            version: crate::compiled::CACHE_SCHEMA_VERSION,
            files: vec![crate::compiled::CompiledActorFile {
                key: "dance/default/down tap note.lua".to_string(),
                decl: crate::actor::ItgLuaActorDecl {
                    sprites: vec![crate::actor::ItgLuaSpriteDecl {
                        texture_expr: "\"Tap Note.png\"".to_string(),
                        frame0: 2,
                        frame_count: 4,
                        frame_indices: Some(vec![2, 3, 4, 5]),
                        frame_delays: Some(vec![0.1, 0.2, 0.3, 0.4]),
                        commands: HashMap::new(),
                    }],
                    ..crate::actor::ItgLuaActorDecl::default()
                },
            }],
        };

        let slot = itg_first_actor_sprite_slot(
            &data,
            &actors,
            &actor_path,
            |_| Some(Loaded::Texture),
            |_, _| Some(Loaded::Frame),
            |path, frame0, frame_count, frame_indices, frame_delays, beat_based| {
                Some(Loaded::Animated {
                    path: path.to_path_buf(),
                    frame0,
                    frame_count,
                    frame_indices: frame_indices.map(<[usize]>::to_vec),
                    frame_delays: frame_delays.map(<[f32]>::to_vec),
                    beat_based,
                })
            },
            |_, _, _| panic!("explicit frames should not load default states"),
        );

        assert_eq!(
            slot,
            Some(Loaded::Animated {
                path: texture_path,
                frame0: 2,
                frame_count: 4,
                frame_indices: Some(vec![2, 3, 4, 5]),
                frame_delays: Some(vec![0.1, 0.2, 0.3, 0.4]),
                beat_based: false,
            })
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sprite_decl_slot_falls_back_from_animation_to_frame() {
        let root =
            std::env::temp_dir().join(format!("deadsync-sprite-decl-slot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let texture_path = root.join("Tap Note.png");
        std::fs::write(&texture_path, []).unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let sprite = crate::actor::ItgLuaSpriteDecl {
            texture_expr: "\"Tap Note.png\"".to_string(),
            frame0: 2,
            frame_count: 4,
            frame_indices: Some(vec![2, 3, 4, 5]),
            frame_delays: Some(vec![0.1, 0.2, 0.3, 0.4]),
            commands: HashMap::new(),
        };

        let slot = itg_load_sprite_decl_slot(
            &data,
            &sprite,
            None,
            false,
            |_| Some("texture".to_string()),
            |path, frame| Some(format!("frame:{frame}:{}", path.display())),
            |_, _, _, _, _, _| None,
            |_, _, _| panic!("explicit frames should not load default states"),
        );

        assert_eq!(slot, Some(format!("frame:2:{}", texture_path.display())));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolved_sprite_decl_adds_frame_rotation_before_state() {
        let root = std::env::temp_dir().join(format!(
            "deadsync-resolved-sprite-decl-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Tap Note.png"), []).unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let sprite = crate::actor::ItgLuaSpriteDecl {
            texture_expr: "\"Tap Note.png\"".to_string(),
            frame0: 0,
            frame_count: 1,
            frame_indices: None,
            frame_delays: None,
            commands: HashMap::from([
                ("initcommand".to_string(), "zoom,2".to_string()),
                (actor::ITG_FRAME_ROTATION_Z.to_string(), "30".to_string()),
            ]),
        };
        let calls = std::cell::RefCell::new(Vec::new());

        let resolved = itg_resolve_sprite_decl(
            &data,
            "Tap Note",
            sprite,
            None,
            true,
            Some(90),
            |_| Some(1),
            |_, _| Some(5),
            |_, _, _, _, _, _| panic!("single-frame sprite should not use animation loader"),
            |_, _, _| None,
            |slot, rotation_z| {
                calls
                    .borrow_mut()
                    .push(format!("rotate:{rotation_z}:{slot}"));
                *slot += rotation_z / 10;
            },
            |slot, commands| {
                calls.borrow_mut().push(format!(
                    "state:{}:{}",
                    commands.get("initcommand").unwrap(),
                    slot
                ));
                *slot += commands.len() as i32;
            },
        )
        .expect("resolved sprite");

        assert_eq!(resolved.element, "Tap Note");
        assert_eq!(resolved.slot, 19);
        assert_eq!(
            calls.into_inner(),
            ["rotate:120:5".to_string(), "state:zoom,2:17".to_string()]
        );
        assert_eq!(
            resolved.commands.get("initcommand").map(String::as_str),
            Some("zoom,2")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn model_decl_loads_separate_pieces() {
        let root =
            std::env::temp_dir().join(format!("deadsync-model-pieces-{}", std::process::id()));
        let materials_dir = root.join("materials");
        std::fs::create_dir_all(&materials_dir).unwrap();
        for name in ["first.png", "second.png"] {
            std::fs::write(materials_dir.join(name), []).unwrap();
        }
        std::fs::write(
            root.join("mesh.txt"),
            r#"// MilkShape 3D ASCII
Meshes: 2
"first" 0 1
3
0 -2 -1 0 0 0 0
0 0 -1 0 1 0 0
0 0 1 2 1 1 0
0
1
0 0 1 2 0 0 0 1
"second" 0 0
3
0 0 -1 0 0 0 -1
0 2 -1 0 1 0 -1
0 0 1 2 1 1 -1
0
1
0 0 1 2 0 0 0 1
"#,
        )
        .unwrap();
        std::fs::write(
            materials_dir.join("skin.txt"),
            r#"Materials: 2
"first nomove"
0 0 0 1
1 1 1 1
0 0 0 1
0 0 0 1
0
1
"first.png"
""
"second"
0 0 0 1
1 1 1 1
0 0 0 1
0 0 0 1
0
1
"second.png"
""
"#,
        )
        .unwrap();
        std::fs::write(
            root.join("bones.txt"),
            r#"Bones: 1
"root"
""
0 0 0 0 0 0 0
0
2
0 0 0 0
30 0 0 1.570796327
"#,
        )
        .unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "pieces".into(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![root.clone(), materials_dir.clone()],
        };
        let actor = crate::actor::parse_actor_decl(
            r#"return Def.Model {
    Meshes = "mesh.txt";
    Materials = "skin.txt";
    Bones = "bones.txt";
    InitCommand = cmd(rotationz,10);
}"#,
            &data.metrics,
        );
        let resolved = itg_resolve_model_decl(
            &data,
            "Left",
            "Tap Note",
            actor.models[0].clone(),
            None,
            None,
            |path| Some((path.to_path_buf(), None)),
            |path, _| Some((path.to_path_buf(), None)),
            |slot, plan| slot.1 = Some(plan),
            |_, _| {},
        );
        assert_eq!(resolved.len(), 2);
        for (index, (texture, translate, first_x)) in
            [("second.png", true, -2.0), ("first.png", false, 0.0)]
                .into_iter()
                .enumerate()
        {
            let (path, plan) = &resolved[index].slot;
            assert_eq!(path, &materials_dir.join(texture));
            let plan = plan.as_ref().unwrap();
            let mesh = plan
                .model
                .as_ref()
                .expect("retain geometry with separate materials");
            assert_eq!(mesh.vertices.len(), 3);
            assert_eq!(mesh.vertices[0].pos[0], first_x);
            assert_eq!(mesh.bounds, [-2.0, -1.0, 0.0, 2.0, 1.0, 2.0]);
            assert_eq!(plan.note_color_translate, translate);
            if index == 0 {
                assert_eq!(plan.model_auto_rot_total_frames, 30.0);
                assert_eq!(plan.model_auto_rot_z_keys.len(), 2);
                assert!((plan.model_auto_rot_z_keys[1].z_deg - 90.0).abs() < 1e-4);
            } else {
                assert_eq!(plan.model_auto_rot_total_frames, 0.0);
                assert!(plan.model_auto_rot_z_keys.is_empty());
            }
            for (time, bone_angle) in [(0.0, 0.0), (0.5, 45.0), (1.0, 0.0)] {
                let draw = crate::draw::model_draw_at(
                    plan.model_draw,
                    &plan.model_timeline,
                    plan.model_effect,
                    plan.model_auto_rot_total_frames,
                    &plan.model_auto_rot_z_keys,
                    time,
                    8.0,
                );
                let expected = 10.0 + if index == 0 { bone_angle } else { 0.0 };
                assert!((draw.rot[2] - expected).abs() < 1e-4);
            }
        }
        for file in ["first.png", "second.png", "skin.txt"] {
            std::fs::remove_file(materials_dir.join(file)).unwrap();
        }
        for file in ["mesh.txt", "bones.txt"] {
            std::fs::remove_file(root.join(file)).unwrap();
        }
        std::fs::remove_dir(materials_dir).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn model_decl_resolves_fallback_texture_and_applies_plan() {
        let root = std::env::temp_dir().join(format!("deadsync-model-decl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let texture_path = root.join("Model Texture.png");
        std::fs::write(&texture_path, []).unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let model = crate::actor::ItgLuaModelDecl {
            meshes_expr: None,
            materials_expr: None,
            bones_expr: None,
            texture_expr: Some("\"Model Texture.png\"".to_string()),
            frame0: 3,
            commands: HashMap::from([("initcommand".to_string(), "zoom,2".to_string())]),
        };
        let calls = std::cell::RefCell::new(Vec::new());

        let resolved = itg_resolve_model_decl(
            &data,
            "Down",
            "Tap Note",
            model,
            None,
            Some(90),
            |_| Some(1),
            |path, frame| {
                Some(if path == texture_path.as_path() {
                    frame as i32
                } else {
                    -1
                })
            },
            |slot, plan| {
                calls.borrow_mut().push(format!(
                    "model:{}:{}",
                    plan.model.is_some(),
                    plan.model_draw.zoom[0]
                ));
                *slot += 10;
            },
            |slot, rotation_z| {
                calls
                    .borrow_mut()
                    .push(format!("rotate:{rotation_z}:{slot}"));
                *slot += rotation_z / 10;
            },
        );

        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].element, "Tap Note");
        assert_eq!(resolved[0].slot, 22);
        assert_eq!(
            resolved[0].commands.get("initcommand").map(String::as_str),
            Some("zoom,2")
        );
        assert_eq!(
            calls.into_inner(),
            ["model:false:2", "rotate:90:13"]
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn path_ref_decl_resolves_child_arg_and_commands() {
        let root =
            std::env::temp_dir().join(format!("deadsync-path-ref-decl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let child_path = root.join("Child.lua");
        let arg_path = root.join("Arg.png");
        std::fs::write(&child_path, []).unwrap();
        std::fs::write(&arg_path, []).unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let path_ref = crate::actor::ItgLuaPathRefDecl {
            path_expr: "\"Child.lua\"".to_string(),
            arg_expr: Some("\"Arg.png\"".to_string()),
            frame_override: Some(2),
            commands: HashMap::from([("initcommand".to_string(), "zoom,2".to_string())]),
        };

        let child = itg_resolve_path_ref_decl(
            &data,
            path_ref,
            None,
            |path, arg| {
                assert_eq!(path, child_path.as_path());
                assert_eq!(arg, Some(arg_path.as_path()));
                vec![ItgResolvedSprite {
                    element: "Tap Note".to_string(),
                    slot: 1,
                    commands: HashMap::new(),
                }]
            },
            |slot, frame| *slot += frame as i32,
            |slot, commands| *slot += commands.len() as i32,
        );

        assert_eq!(child.len(), 1);
        assert_eq!(child[0].slot, 4);
        assert_eq!(
            child[0].commands.get("initcommand").map(String::as_str),
            Some("zoom,2")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ref_decl_merges_wrapper_then_reference_commands() {
        let root = std::env::temp_dir().join(format!("deadsync-ref-decl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let wrapper_path = root.join("Wrapper.lua");
        std::fs::write(
            &wrapper_path,
            "return Def.ActorFrame { InitCommand=function(self) self:zoom(2) end }",
        )
        .unwrap();
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: vec![root.clone()],
        };
        let reference = crate::actor::ItgLuaRefDecl {
            button_override: Some("Up".to_string()),
            element: "Explosion".to_string(),
            wrapper_expr: Some("\"Wrapper.lua\"".to_string()),
            frame_override: Some(3),
            condition_expr: None,
            commands: HashMap::from([("initcommand".to_string(), "zoom,4".to_string())]),
        };

        let child = itg_resolve_ref_decl(
            &data,
            "Down",
            "StepsType_Dance_Single",
            reference,
            None,
            |button, element| {
                assert_eq!(button, "Up");
                assert_eq!(element, "Explosion");
                vec![ItgResolvedSprite {
                    element: element.to_string(),
                    slot: 1,
                    commands: HashMap::new(),
                }]
            },
            |slot, frame| *slot += frame as i32,
            |slot, commands| *slot += commands.len() as i32,
        );

        assert_eq!(child.len(), 1);
        assert_eq!(child[0].slot, 5);
        assert_eq!(
            child[0].commands.get("initcommand").map(String::as_str),
            Some("zoom,4")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ref_decl_skips_nonmatching_actor_condition() {
        let data = crate::itg::NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: crate::itg::IniData::default(),
            search_dirs: Vec::new(),
        };
        let reference = crate::actor::ItgLuaRefDecl {
            button_override: Some("Center".to_string()),
            element: "Outline Receptor".to_string(),
            wrapper_expr: None,
            frame_override: None,
            condition_expr: Some("Var \"Button\" == \"Center\"".to_string()),
            commands: HashMap::new(),
        };

        let child: Vec<ItgResolvedSprite<i32>> = itg_resolve_ref_decl(
            &data,
            "UpLeft",
            "StepsType_Pump_Single",
            reference,
            None,
            |_, _| panic!("hidden actor condition should not resolve its child"),
            |_, _| {},
            |_, _| {},
        );

        assert!(child.is_empty());
    }

    #[test]
    fn receptor_column_applies_init_and_builds_column_policy() {
        let metrics = crate::itg::IniData::default();
        let layers = vec![
            ItgResolvedSprite {
                element: "Receptor".to_string(),
                slot: Slot(1),
                commands: HashMap::from([
                    ("initcommand".to_string(), "zoom,2".to_string()),
                    (
                        "reverseoffcommand".to_string(),
                        "linear,0.1;vertalign,top".to_string(),
                    ),
                ]),
            },
            ItgResolvedSprite {
                element: "Receptor".to_string(),
                slot: Slot(2),
                commands: HashMap::from([
                    (
                        "reverseoncommand".to_string(),
                        "linear,0.2;vertalign,bottom".to_string(),
                    ),
                    (
                        actor::ITG_ACTOR_UPDATE_COMMAND.to_string(),
                        actor::ITG_BEAT_FADE_GLOW_UPDATE.to_string(),
                    ),
                ]),
            },
        ];

        let column = itg_receptor_column(
            &layers,
            &metrics,
            || Some(Slot(9)),
            || Some(Slot(10)),
            || Some(Slot(11)),
            |slot, command| {
                if command == "zoom,2" {
                    slot.0 += 10;
                }
            },
            |slot| f32::from(slot.0),
        )
        .expect("receptor column");

        assert_eq!(column.off, Slot(11));
        assert_eq!(column.glow, Some(Slot(2)));
        assert_eq!(column.pulse_command.as_deref(), Some("zoom,2"));
        assert_eq!(column.idle_glow, ReceptorIdleGlow::BeatFade);
        assert_eq!(column.off_reverse.reverse_off.vert_align, Some(0.0));
        assert_eq!(column.glow_reverse.reverse_on.vert_align, Some(1.0));
    }

    #[test]
    fn receptor_column_uses_base_and_glow_after_static_underlay() {
        let layers = [
            ItgResolvedSprite {
                element: "Outline".to_string(),
                slot: Slot(1),
                commands: HashMap::new(),
            },
            ItgResolvedSprite {
                element: "Base".to_string(),
                slot: Slot(2),
                commands: HashMap::new(),
            },
            ItgResolvedSprite {
                element: "Glow".to_string(),
                slot: Slot(3),
                commands: HashMap::new(),
            },
        ];

        let column = itg_receptor_column(
            &layers,
            &crate::itg::IniData::default(),
            || None,
            || None,
            || None,
            |_, _| {},
            |_| 1.0,
        )
        .expect("base receptor should resolve");

        assert_eq!(column.off, Slot(2));
        assert_eq!(column.glow, Some(Slot(3)));
    }

    #[test]
    fn receptor_column_keeps_actor_effect_between_base_and_press_glow() {
        let mut layers = [
            ItgResolvedSprite {
                element: "Base".to_string(),
                slot: Slot(1),
                commands: HashMap::new(),
            },
            ItgResolvedSprite {
                element: "Glow".to_string(),
                slot: Slot(2),
                commands: HashMap::new(),
            },
            ItgResolvedSprite {
                element: "Tap".to_string(),
                slot: Slot(3),
                commands: HashMap::from([(
                    "presscommand".to_string(),
                    "linear,0.1;diffusealpha,0.6".to_string(),
                )]),
            },
        ];

        for key in ["initcommand", "oncommand"] {
            layers[1].commands =
                HashMap::from([(key.to_string(), "effectclock,bgm;diffuseshift".to_string())]);
            let column = itg_receptor_column(
                &layers,
                &crate::itg::IniData::default(),
                || None,
                || None,
                || None,
                |_, _| {},
                |_| 1.0,
            )
            .expect("three-layer receptor should resolve");

            assert_eq!(column.off, Slot(1));
            assert_eq!(column.idle_glow_layer, Some(Slot(2)));
            assert_eq!(column.glow, Some(Slot(3)));
            assert_eq!(column.idle_glow, ReceptorIdleGlow::ActorEffect);
        }
    }

    #[test]
    fn receptor_glow_behavior_uses_second_layer_commands_then_metrics() {
        let layers = vec![
            ItgResolvedSprite {
                element: "Receptor".to_string(),
                slot: Slot(1),
                commands: HashMap::from([(
                    "presscommand".to_string(),
                    "linear,0.1;zoom,3".to_string(),
                )]),
            },
            ItgResolvedSprite {
                element: "Receptor".to_string(),
                slot: Slot(2),
                commands: HashMap::from([(
                    "presscommand".to_string(),
                    "linear,0.2;zoom,4".to_string(),
                )]),
            },
        ];

        let behavior = itg_receptor_glow_behavior_from_layers(&layers, |key| match key {
            "LiftCommand" => Some("linear,0.3;diffusealpha,0".to_string()),
            _ => None,
        });

        assert!((behavior.press_duration - 0.2).abs() <= f32::EPSILON);
        assert!((behavior.press_zoom_end - 4.0).abs() <= f32::EPSILON);
        assert!((behavior.duration - 0.3).abs() <= f32::EPSILON);
        assert_eq!(behavior.alpha_end, 0.0);
    }

    #[test]
    fn receptor_pulse_from_command_uses_script_or_default() {
        let default_pulse = itg_receptor_pulse_from_command(None);
        assert_eq!(default_pulse.effect_color1, [1.0; 4]);
        assert!((default_pulse.effect_period - 1.0).abs() <= f32::EPSILON);

        let pulse = itg_receptor_pulse_from_command(Some(
            "effectcolor1,0.25,0.5,0.75,1;effectcolor2,1,0,0.5,1;effectperiod,2",
        ));

        assert_eq!(pulse.effect_color1, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(pulse.effect_color2, [1.0, 0.0, 0.5, 1.0]);
        assert!((pulse.effect_period - 2.0).abs() <= f32::EPSILON);
        assert!((pulse.ramp_to_half - 1.0).abs() <= f32::EPSILON);
        assert!((pulse.ramp_to_full - 1.0).abs() <= f32::EPSILON);
    }

    #[test]
    fn lift_layers_fall_back_to_note_layers() {
        let note_layers = [Slot(1), Slot(2)];
        let fallback = itg_lift_layers_for_col(Vec::new(), &note_layers);
        let explicit = itg_lift_layers_for_col(vec![Slot(3)], &note_layers);
        let shared: Arc<[Slot]> = Arc::from(note_layers.clone());
        let shared_fallback = itg_lift_layers_for_col_shared(Vec::new(), &shared);
        let shared_explicit = itg_lift_layers_for_col_shared(vec![Slot(3)], &shared);

        assert_eq!(&*fallback, &note_layers);
        assert_eq!(&*explicit, &[Slot(3)]);
        assert_eq!(shared_fallback.as_ref(), fallback.as_ref());
        assert_eq!(shared_explicit.as_ref(), explicit.as_ref());
        assert!(Arc::ptr_eq(&shared_fallback, &shared));
        assert!(!Arc::ptr_eq(&shared_explicit, &shared));
    }

    #[test]
    fn itg_hit_mine_explosion_uses_source_or_metric_command() {
        let source = HashMap::from([
            ("initcommand".to_string(), "zoom,0.5".to_string()),
            (
                "hitminecommand".to_string(),
                "linear,0.2;diffusealpha,0".to_string(),
            ),
        ]);
        let explosion = itg_hit_mine_explosion_from_slot(
            Slot(3),
            Some(&source),
            Some("linear,0.9;diffusealpha,0".to_string()),
        );

        assert_eq!(explosion.slot, Slot(3));
        assert_eq!(explosion.animation.initial.zoom, 0.5);
        assert!(explosion.animation.animation_uses_screen_clock);
        assert!((explosion.duration() - 0.2).abs() <= f32::EPSILON);

        let metric = itg_hit_mine_explosion_from_slot(
            Slot(4),
            None,
            Some("linear,0.4;diffusealpha,0".to_string()),
        );
        assert_eq!(metric.slot, Slot(4));
        assert!(metric.animation.animation_uses_screen_clock);
        assert!((metric.duration() - 0.4).abs() <= f32::EPSILON);
    }

    #[test]
    fn mine_hit_clock_only_restarts_for_hit_animation_seeks() {
        for (hit, continuous, seconds) in [
            (
                "finishtweening;diffusealpha,1;sleep,0.3;linear,0.3;diffusealpha,0",
                true,
                None,
            ),
            ("playcommand,'Reset';diffusealpha,1", false, None),
            (
                "SetSecondsIntoAnimation,0.15;diffusealpha,1",
                false,
                Some(0.15),
            ),
        ] {
            let commands = HashMap::from([
                (
                    "initcommand".into(),
                    "SetSecondsIntoAnimation,0.3;diffusealpha,0".into(),
                ),
                ("hitminecommand".into(), hit.into()),
                ("resetcommand".into(), "setstate,0".into()),
            ]);
            let explosion = itg_hit_mine_explosion_from_slot(Slot(1), Some(&commands), None);
            assert_eq!(
                explosion.animation.animation_uses_screen_clock, continuous,
                "{hit}"
            );
            assert_eq!(explosion.animation.animation_seconds, seconds, "{hit}");
        }
    }

    #[test]
    fn hit_mine_explosion_from_layers_prefers_actor_policy() {
        let layers = vec![ItgResolvedSprite {
            element: "Explosion".to_string(),
            slot: Slot(1),
            commands: HashMap::from([
                ("initcommand".to_string(), "zoom,0.25".to_string()),
                (
                    "hitminecommand".to_string(),
                    "linear,0.4;diffusealpha,0".to_string(),
                ),
            ]),
        }];

        let explosion = itg_hit_mine_explosion_from_layers(
            &layers,
            || panic!("direct fallback should be lazy"),
            || panic!("actor fallback should be lazy"),
            Some("linear,0.9;diffusealpha,0".to_string()),
        )
        .expect("hit mine explosion");

        assert_eq!(explosion.slot, Slot(1));
        assert!((explosion.animation.initial.zoom - 0.25).abs() <= f32::EPSILON);
        assert!((explosion.duration() - 0.4).abs() <= f32::EPSILON);
    }

    #[test]
    fn hit_mine_explosion_from_layers_uses_fallback_and_metric() {
        let explosion = itg_hit_mine_explosion_from_layers(
            &[],
            || None,
            || Some(Slot(2)),
            Some("linear,0.6;diffusealpha,0".to_string()),
        )
        .expect("fallback hit mine explosion");

        assert_eq!(explosion.slot, Slot(2));
        assert!((explosion.duration() - 0.6).abs() <= f32::EPSILON);
    }

    #[test]
    fn itg_tap_explosion_map_builds_dim_and_bright_windows() {
        let map = itg_tap_explosion_map_from_sources(
            [
                ItgTapExplosionSource::new(
                    "Tap Explosion Dim".to_string(),
                    Slot(1),
                    HashMap::from([(
                        "w1command".to_string(),
                        "zoom,0.5;linear,0.2;diffusealpha,0".to_string(),
                    )]),
                ),
                ItgTapExplosionSource::new(
                    "Tap Explosion Bright".to_string(),
                    Slot(2),
                    HashMap::from([(
                        "w1command".to_string(),
                        "zoom,0.75;linear,0.3;diffusealpha,0".to_string(),
                    )]),
                ),
            ],
            |_, _| None,
        );

        assert_eq!(
            map.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(1))
        );
        assert_eq!(
            map.get("W1Bright").map(|explosion| explosion.slot.clone()),
            Some(Slot(2))
        );
        assert_eq!(
            map["W1"]
                .layers
                .iter()
                .map(|layer| layer.slot.clone())
                .collect::<Vec<_>>(),
            vec![Slot(1), Slot(2)]
        );
        assert_eq!(
            map["W1Bright"]
                .layers
                .iter()
                .map(|layer| layer.slot.clone())
                .collect::<Vec<_>>(),
            vec![Slot(2), Slot(1)]
        );
        assert!((map["W1"].duration() - 0.3).abs() <= f32::EPSILON);
        assert!((map["W1Bright"].duration() - 0.3).abs() <= f32::EPSILON);
    }

    #[test]
    fn tap_explosion_map_uses_each_window_command_key() {
        let commands = [
            "w1command",
            "w2command",
            "w3command",
            "w4command",
            "w5command",
            "misscommand",
            "heldcommand",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), "diffusealpha,1".to_owned()))
        .collect();
        let source = ItgTapExplosionSource::new("Tap Explosion Dim".to_owned(), Slot(1), commands);

        let map = itg_tap_explosion_map_from_sources([source], |_, _| None);

        assert_eq!(map.len(), crate::explosion::ITG_TAP_EXPLOSION_WINDOWS.len());
        for window in crate::explosion::ITG_TAP_EXPLOSION_WINDOWS {
            assert!(map.contains_key(window));
        }
    }

    #[test]
    fn tap_explosion_map_drops_blank_held_command_without_metric_fallback() {
        let source = ItgTapExplosionSource::new(
            "Tap Explosion Dim Held".to_owned(),
            Slot(1),
            HashMap::from([("heldcommand".to_owned(), " ".to_owned())]),
        );

        let map = itg_tap_explosion_map_from_sources([source], |_, metric_key| {
            assert_ne!(metric_key, "HeldCommand");
            None
        });

        assert!(map.is_empty());
    }

    #[test]
    fn tap_explosion_map_from_layers_uses_direct_only_without_actor_sources() {
        #[derive(Clone)]
        struct Layer {
            element: &'static str,
            slot: Slot,
            commands: HashMap<String, String>,
        }

        let direct = |mode| match mode {
            ItgTapExplosionMode::Dim => vec![Layer {
                element: "Tap Explosion Dim W1",
                slot: Slot(1),
                commands: HashMap::from([("w1command".to_string(), "diffusealpha,1".to_string())]),
            }],
            ItgTapExplosionMode::Bright => vec![Layer {
                element: "Tap Explosion Bright W1",
                slot: Slot(2),
                commands: HashMap::from([("w1command".to_string(), "diffusealpha,1".to_string())]),
            }],
        };
        let to_source = |layer: &Layer| {
            ItgTapExplosionSource::new(
                layer.element.to_string(),
                layer.slot.clone(),
                layer.commands.clone(),
            )
        };

        let direct_map = itg_tap_explosion_map_from_layers(
            &[] as &[Layer],
            |layer| itg_has_tap_explosion_command(&layer.commands),
            direct,
            to_source,
            |_, _| None,
        );

        assert_eq!(
            direct_map.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(1))
        );
        assert_eq!(
            direct_map
                .get("W1Bright")
                .map(|explosion| explosion.slot.clone()),
            Some(Slot(2))
        );

        let actor = [Layer {
            element: "Explosion",
            slot: Slot(9),
            commands: HashMap::from([("w1command".to_string(), "diffusealpha,1".to_string())]),
        }];
        let actor_map = itg_tap_explosion_map_from_layers(
            &actor,
            |layer| itg_has_tap_explosion_command(&layer.commands),
            |_| panic!("direct layers should not be resolved when actor sources exist"),
            to_source,
            |_, _| None,
        );

        assert_eq!(
            actor_map.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(9))
        );
    }

    #[test]
    fn tap_explosion_map_from_resolved_layers_builds_sources() {
        let direct = |base_element: &str| match base_element {
            "Tap Explosion Dim" => vec![ItgResolvedSprite {
                element: "Tap Explosion Dim W1".to_string(),
                slot: Slot(1),
                commands: HashMap::new(),
            }],
            "Tap Explosion Bright" => vec![ItgResolvedSprite {
                element: "Tap Explosion Bright W1".to_string(),
                slot: Slot(2),
                commands: HashMap::new(),
            }],
            _ => Vec::new(),
        };

        let direct_map =
            itg_tap_explosion_map_from_resolved_layers(&[], direct, |_, metric_key| {
                (metric_key == "W1Command").then(|| "linear,0.2;diffusealpha,0".to_string())
            });

        assert_eq!(
            direct_map.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(1))
        );
        assert_eq!(
            direct_map
                .get("W1Bright")
                .map(|explosion| explosion.slot.clone()),
            Some(Slot(2))
        );

        let actor = [ItgResolvedSprite {
            element: "Explosion".to_string(),
            slot: Slot(9),
            commands: HashMap::from([(
                "w1command".to_string(),
                "linear,0.3;diffusealpha,0".to_string(),
            )]),
        }];
        let actor_map = itg_tap_explosion_map_from_resolved_layers(
            &actor,
            |_| panic!("direct layers should not be resolved when actor sources exist"),
            |_, _| None,
        );

        assert_eq!(
            actor_map.get("W1").map(|explosion| explosion.slot.clone()),
            Some(Slot(9))
        );
        assert!((actor_map["W1"].duration() - 0.3).abs() <= f32::EPSILON);
    }

    #[test]
    fn actor_explosions_do_not_invent_metric_commands() {
        // DDR's Dim actor has no W1/Held command; its Bright command still
        // plays on every bright judgment, before the window's command.
        let actors = [
            ItgResolvedSprite {
                element: "Tap Explosion Dim".into(),
                slot: Slot(1),
                commands: HashMap::from([
                    ("initcommand".into(), "diffusealpha,0".into()),
                    ("judgmentcommand".into(), "finishtweening".into()),
                    (
                        "brightcommand".into(),
                        "diffusealpha,1;linear,0.1;diffusealpha,0".into(),
                    ),
                    (
                        "w2command".into(),
                        "finishtweening;diffusealpha,1;linear,0.2;diffusealpha,0".into(),
                    ),
                ]),
            },
            ItgResolvedSprite {
                element: "Tap Explosion Bright".into(),
                slot: Slot(2),
                commands: HashMap::from([
                    ("initcommand".into(), "diffusealpha,0".into()),
                    ("judgmentcommand".into(), "finishtweening".into()),
                    (
                        "w1command".into(),
                        "diffusealpha,1;linear,0.3;diffusealpha,0".into(),
                    ),
                ]),
            },
        ];
        let map = itg_tap_explosion_map_from_resolved_layers(
            &actors,
            |_| panic!("actor commands already resolved"),
            |_, _| panic!("GhostArrowRow never applies fallback metrics to actors"),
        );
        for (window, visible) in [
            ("W1", vec![Slot(2)]),
            ("W1Bright", vec![Slot(1), Slot(2)]),
            ("W2", vec![Slot(1)]),
            ("W3Bright", vec![Slot(1)]),
        ] {
            assert_eq!(
                map[window]
                    .layers
                    .iter()
                    .filter(|layer| layer.animation.duration() > 0.0)
                    .map(|layer| layer.slot.clone())
                    .collect::<Vec<_>>(),
                visible,
                "{window}"
            );
        }
        let cleared = &map["W3"];
        assert_eq!(
            cleared.duration(),
            0.0,
            "Judgment must still end the preceding flash"
        );
        assert!(
            cleared
                .layers
                .iter()
                .all(|layer| layer.animation.state_at(0.0).diffuse[3] == 0.0)
        );
        assert!(!map.contains_key("Miss"));
    }

    #[test]
    fn direct_tap_explosion_resolved_layers_skip_blank_variants() {
        let layers = itg_direct_tap_explosion_resolved_layers(
            "Tap Explosion Dim",
            true,
            |element| element.ends_with("W2") || element.ends_with("W4"),
            |element| {
                vec![ItgResolvedSprite {
                    element: element.to_string(),
                    slot: Slot(element.len() as u8),
                    commands: HashMap::new(),
                }]
            },
        );

        let elements = layers
            .iter()
            .map(|layer| layer.element.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            elements,
            [
                "Tap Explosion Dim W1",
                "Tap Explosion Dim W3",
                "Tap Explosion Dim W5"
            ]
        );
    }

    #[test]
    fn default_skin_roll_heads_follow_note_quantization() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/noteskins");
        let data = itg::load_noteskin_data(&root, "dance", "default").unwrap();
        let runtime = NoteskinRuntime {
            note_display_metrics: itg::note_display_metrics(&data.metrics),
            ..empty_runtime()
        };

        // The default skin's arrow sheet uses red for quarters, blue for
        // eighths and yellow for sixteenths. Roll heads must select those same
        // rows even though the skin only declares HoldHead color metrics.
        for (beat, expected_y) in [(4.0, 0.0), (4.5, 0.125), (4.25, 0.375)] {
            assert_eq!(
                runtime.part_uv_translation(NoteAnimPart::RollHead, beat, false),
                [0.0, expected_y],
                "roll head at beat {beat}"
            );
        }
    }

    #[test]
    fn noteskin_runtime_samples_uv_phase_and_translation() {
        let mut metrics = NoteDisplayMetrics::default();
        metrics.set_part_animation(
            NoteAnimPart::Tap,
            NotePartAnimation {
                length: 2.0,
                beat_based: true,
                vivid: false,
            },
        );
        metrics.set_part_texture_translate(
            NoteAnimPart::Tap,
            NotePartTextureTranslate {
                addition_offset: [1.0, 2.0],
                note_color_spacing: [0.25, 0.5],
                note_color_count: 8,
                ..NotePartTextureTranslate::default()
            },
        );
        let runtime = NoteskinRuntime {
            note_display_metrics: metrics,
            ..empty_runtime()
        };

        assert!((runtime.tap_note_uv_phase(7.0, 3.0, 0.0) - 0.5).abs() <= f32::EPSILON);
        assert_eq!(
            runtime.part_uv_translation(NoteAnimPart::Tap, 0.25, true),
            [1.75, 3.5]
        );
    }

    #[test]
    fn noteskin_runtime_visits_nested_slots() {
        let runtime = NoteskinRuntime {
            notes: vec![Slot(1)],
            note_layers: vec![Arc::from([Slot(2)])],
            receptor_glow: vec![Some(Slot(3))],
            receptor_idle_glow_layers: vec![Some(Slot(7))],
            receptor_overlays: Vec::new(),
            hold: HoldVisuals {
                head_active_layers: Some(Arc::from([Slot(4), Slot(5)])),
                explosion: Some(Slot(6)),
                ..HoldVisuals::default()
            },
            ..empty_runtime()
        };
        let mut visited = Vec::new();

        runtime.for_each_slot(|slot| visited.push(slot.0));

        assert_eq!(visited, [1, 2, 3, 7, 4, 5, 6]);
    }

    fn empty_runtime() -> NoteskinRuntime<Slot> {
        NoteskinRuntime {
            notes: Vec::new(),
            note_layers: Vec::new(),
            lift_note_layers: Vec::new(),
            receptor_off: Vec::new(),
            receptor_glow: Vec::new(),
            receptor_idle_glow_layers: Vec::new(),
            receptor_overlays: Vec::new(),
            receptor_off_reverse: Vec::new(),
            receptor_glow_reverse: Vec::new(),
            receptor_idle_glow_reverse: Vec::new(),
            receptor_step_behaviors: vec![ReceptorStepBehaviors::new(
                ReceptorStepBehavior {
                    duration: 0.3,
                    delay: 0.0,
                    zoom_start: 1.0,
                    zoom_end: 2.0,
                    tween: TweenType::Linear,
                    interrupts: true,
                },
                ReceptorStepBehavior::identity(),
                [ReceptorStepBehavior::identity(); 5],
            )],
            mines: Vec::new(),
            mine_fill_slots: Vec::new(),
            mine_layers: Vec::new(),
            column_xs: Vec::new(),
            tap_explosions: TapExplosionMap::new(),
            tap_explosions_by_col: Vec::new(),
            mine_hit_explosion: None,
            receptor_glow_behavior: ReceptorGlowBehavior::default(),
            receptor_idle_glow: ReceptorIdleGlow::None,
            receptor_pulse: ReceptorPulse::default(),
            hold_let_go_gray_percent: 0.25,
            hold_columns: Vec::new(),
            roll_columns: Vec::new(),
            hold: HoldVisuals::default(),
            roll: HoldVisuals::default(),
            custom_parts: SkinParts::default(),
            note_display_metrics: NoteDisplayMetrics::default(),
        }
    }

    #[test]
    fn mixed_head_fallback_uses_arrow_metrics_per_state() {
        use super::SkinPart;
        let mut source = empty_runtime();
        source.note_display_metrics.set_part_animation(
            NoteAnimPart::Tap,
            NotePartAnimation {
                length: 4.0,
                beat_based: true,
                vivid: false,
            },
        );
        source.note_display_metrics.set_part_texture_translate(
            NoteAnimPart::Tap,
            NotePartTextureTranslate {
                note_color_spacing: [0.0, 0.125],
                ..Default::default()
            },
        );
        for changed in [
            SkinPart::Arrows,
            SkinPart::HoldActive,
            SkinPart::HoldInactive,
            SkinPart::RollActive,
            SkinPart::RollInactive,
            SkinPart::Receptors,
        ] {
            let mut mixed = source.clone();
            mixed.apply_part(&source, changed);
            for (is_roll, active, state, original) in [
                (false, false, SkinPart::HoldInactive, NoteAnimPart::HoldHead),
                (false, true, SkinPart::HoldActive, NoteAnimPart::HoldHead),
                (true, false, SkinPart::RollInactive, NoteAnimPart::RollHead),
                (true, true, SkinPart::RollActive, NoteAnimPart::RollHead),
            ] {
                assert_eq!(source.head_fallback_part(is_roll, active), original);
                let part = mixed.head_fallback_part(is_roll, active);
                if changed == SkinPart::Arrows || changed == state {
                    assert_eq!(part, NoteAnimPart::Tap);
                    assert_eq!(mixed.part_uv_phase(part, 0.5, 1.0, 8.5), 0.25);
                    assert_eq!(mixed.part_uv_translation(part, 8.5, false), [0.0, 0.125]);
                } else {
                    assert_eq!(part, original);
                }
            }
        }
    }

    #[test]
    fn components_mix_without_replacing_layout_or_other_hold_states() {
        use super::SkinPart;
        let mut base = empty_runtime();
        base.column_xs = vec![-96, -32, 32, 96];
        base.notes = vec![Slot(1)];
        base.hold.head_inactive = Some(Slot(2));
        base.hold.body_inactive = Some(Slot(3));
        base.hold_columns = vec![base.hold.clone()];
        let mut source = empty_runtime();
        source.column_xs = vec![0];
        source.notes = vec![Slot(4)];
        source.note_layers = vec![Arc::from([Slot(4), Slot(5)])];
        source.hold.head_active = Some(Slot(6));
        source.hold.body_active = Some(Slot(7));
        source.hold.explosion = Some(Slot(8));
        source.hold.emitter = Some(super::HoldEmitter {
            flash: TapExplosionLayer {
                slot: Slot(11),
                animation: ExplosionAnimation::default(),
            },
            interval_s: 4.0 / 60.0,
            count: 3,
        });
        source.hold_columns = vec![source.hold.clone()];
        source.mines = vec![Some(Slot(9))];
        source.mine_layers = vec![Arc::from([Slot(9), Slot(10), Slot(12), Slot(13), Slot(14)])];
        source.note_display_metrics.set_part_animation(
            NoteAnimPart::Tap,
            NotePartAnimation {
                length: 4.0,
                beat_based: true,
                vivid: false,
            },
        );
        base.apply_part(&source, SkinPart::Arrows);
        base.apply_part(&source, SkinPart::HoldActive);
        base.apply_part(&source, SkinPart::Mines);
        base.apply_part(&source, SkinPart::HoldExplosions);
        assert_eq!(base.column_xs, [-96, -32, 32, 96]);
        assert_eq!(base.note_layers[0].as_ref(), [Slot(4), Slot(5)]);
        assert_eq!(
            base.note_display_metrics.part_animation(NoteAnimPart::Tap).length,
            4.0
        );
        assert_eq!(
            base.tap_note_uv_phase(0.0, 1.0, 0.0),
            0.25,
            "the arrows retain their provider's beat clock"
        );
        let phases = base.note_display_metrics.sample_animation_phases(0.5, 1.0);
        assert_eq!(phases[NoteAnimPart::Tap as usize].phase_for_note(0.0), 0.25);
        assert_eq!(phases[NoteAnimPart::Mine as usize].phase_for_note(0.0), 0.5);
        let hold = base.hold_visuals_for_col(0, false);
        assert_eq!(hold.body_active, Some(Slot(7)));
        assert_eq!(hold.body_inactive, Some(Slot(3)));
        assert_eq!(hold.head_inactive, Some(Slot(2)));
        assert_eq!(hold.explosion, Some(Slot(8)));
        assert_eq!(hold.emitter.as_ref().unwrap().flash.slot, Slot(11));
        let mut uploaded = Vec::new();
        base.for_each_slot(|slot| uploaded.push(slot.0));
        for id in [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14] {
            assert!(
                uploaded.contains(&id),
                "component slot {id} reaches texture/model prewarming"
            );
        }
    }
}
