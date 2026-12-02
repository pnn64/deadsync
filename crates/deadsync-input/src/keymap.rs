//! Configurable bindings and allocation-free logical input mapping.
//!
//! [`InputState::new`] compiles and preallocates the mutable state needed by the
//! event path. Events processed by that application-owned state
//! map, debounce, normalize, and drain without heap allocation for keyboard
//! input and game pad IDs below [`crate::PAD_ID_COUNT_CAP`]. Reconfiguration
//! remains an intentionally cold path.

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use deadlib_platform::input::KeyCode;
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::debounce::{
    DebounceEdges, DebounceStore, DebounceWindows, DebouncedEdge, debounce_input_edge_in_store_mut,
    next_due_edge, next_due_edge_between_snapshots,
};
use crate::{
    GamepadCodeBinding, InputEvent, PAD_ID_COUNT_CAP, SYSTEM_ACTION_MASK, VirtualAction,
    clamp_input_debounce_seconds, normalized_actions,
};
use deadlib_platform::input::{PadCode, PadDir, PadEvent, PadId, RawKeyboardEvent};
use deadsync_core::input::InputSource;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputBinding {
    Key(KeyCode),
    PadDir(PadDir),
    PadDirOn { device: usize, dir: PadDir },
    GamepadCode(GamepadCodeBinding),
}

#[derive(Clone, Copy, Debug)]
struct PadCodeRev {
    act: VirtualAction,
    device: Option<usize>,
    uuid: Option<[u8; 16]>,
}

const KEY_CODE_CAP: usize = KeyCode::F35 as usize + 1;

#[inline(always)]
fn new_key_rev() -> Box<[Vec<VirtualAction>]> {
    vec![Vec::new(); KEY_CODE_CAP].into_boxed_slice()
}

const UNMAPPED_DEBOUNCE_SLOT: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct CompiledBindingRev {
    mask: u32,
    system_mask: u32,
    slot: u32,
}

impl CompiledBindingRev {
    const UNMAPPED: Self = Self {
        mask: 0,
        system_mask: 0,
        slot: UNMAPPED_DEBOUNCE_SLOT,
    };

    #[inline(always)]
    const fn mapped(self) -> bool {
        self.mask != 0
    }
}

impl Default for CompiledBindingRev {
    fn default() -> Self {
        Self::UNMAPPED
    }
}

#[inline(always)]
fn new_compiled_key_rev() -> Box<[CompiledBindingRev]> {
    vec![CompiledBindingRev::UNMAPPED; KEY_CODE_CAP].into_boxed_slice()
}

#[inline(always)]
const fn dense_key_ix(code: KeyCode) -> Option<usize> {
    let ix = code as usize;
    if ix < KEY_CODE_CAP { Some(ix) } else { None }
}

#[derive(Clone, Copy, Debug)]
struct CompiledPadCodeRev {
    mask: u32,
    device: Option<usize>,
    uuid: Option<[u8; 16]>,
}

#[derive(Clone, Debug)]
struct CompiledPadCodeMap {
    slot: u32,
    wildcard_mask: u32,
    device_masks: Box<[u32]>,
    entries: Box<[CompiledPadCodeRev]>,
}

#[inline]
fn compile_pad_code_map(entries: &[PadCodeRev], slot: u32) -> CompiledPadCodeMap {
    let mut wildcard_mask = 0;
    let device_mask_len = entries
        .iter()
        .filter(|entry| {
            !entry.act.is_system()
                && entry.uuid.is_none()
                && entry.device.is_some_and(|device| device < PAD_ID_COUNT_CAP)
        })
        .filter_map(|entry| entry.device)
        .max()
        .map_or(0, |device| device + 1);
    let mut device_masks = vec![0; device_mask_len].into_boxed_slice();
    let specific_capacity = entries
        .iter()
        .filter(|entry| {
            !entry.act.is_system()
                && (entry.uuid.is_some()
                    || entry
                        .device
                        .is_some_and(|device| device >= PAD_ID_COUNT_CAP))
        })
        .count();
    let mut compiled_entries = Vec::with_capacity(specific_capacity);
    for entry in entries {
        if entry.act.is_system() {
            continue;
        }
        if entry.device.is_none() && entry.uuid.is_none() {
            wildcard_mask |= entry.act.bit();
            continue;
        }
        if entry.uuid.is_none()
            && let Some(mask) = entry.device.and_then(|device| device_masks.get_mut(device))
        {
            *mask |= entry.act.bit();
            continue;
        }
        if let Some(existing) =
            compiled_entries
                .iter_mut()
                .find(|item: &&mut CompiledPadCodeRev| {
                    item.device == entry.device && item.uuid == entry.uuid
                })
        {
            existing.mask |= entry.act.bit();
            continue;
        }
        compiled_entries.push(CompiledPadCodeRev {
            mask: entry.act.bit(),
            device: entry.device,
            uuid: entry.uuid,
        });
    }
    CompiledPadCodeMap {
        slot,
        wildcard_mask,
        device_masks,
        entries: compiled_entries.into_boxed_slice(),
    }
}

const PAD_DIR_ON_CAP: usize = PAD_ID_COUNT_CAP * 4;
// Pad codes preserve backend identity in their high bits. Projecting the low
// byte covers normal button/usage ranges across backends; validation plus
// binary-search fallback makes collisions and uncommon codes exact.
const PAD_CODE_LOOKUP_CAP: usize = 256;
const PAD_CODE_LOOKUP_MASK: usize = PAD_CODE_LOOKUP_CAP - 1;
const COLLIDING_PAD_CODE_INDEX: u16 = u16::MAX - 1;
const UNMAPPED_PAD_CODE_INDEX: u16 = u16::MAX;

const _: () = assert!(PAD_CODE_LOOKUP_CAP.is_power_of_two());

#[derive(Clone, Debug)]
struct CompiledKeymap {
    key_rev: Box<[CompiledBindingRev]>,
    key_rev_extra: HashMap<KeyCode, CompiledBindingRev>,
    pad_dir_rev: [u32; 4],
    pad_dir_on_rev: [u32; PAD_DIR_ON_CAP],
    pad_dir_on_extra: FxHashMap<(usize, PadDir), u32>,
    pad_code_rev: Box<[(u32, CompiledPadCodeMap)]>,
    pad_code_lookup: [u16; PAD_CODE_LOOKUP_CAP],
    key_slot_count: usize,
    pad_stride: usize,
    pad_slot_count: usize,
    pad_slot_capacity: usize,
}

impl CompiledKeymap {
    #[inline(always)]
    fn from_keymap(km: &Keymap) -> Self {
        let mut key_rev = new_compiled_key_rev();
        let mut next_key_slot = 0u32;
        for (ix, actions) in km.key_rev.iter().enumerate() {
            key_rev[ix] = compile_key_binding(actions, &mut next_key_slot);
        }
        let key_rev_extra = km
            .key_rev_extra
            .iter()
            .map(|(&code, actions)| (code, compile_key_binding(actions, &mut next_key_slot)))
            .collect();
        let mut pad_dir_rev = [0; 4];
        for (ix, actions) in km.pad_dir_rev.iter().enumerate() {
            let mut mask = 0;
            for &action in actions {
                mask |= action.bit();
            }
            pad_dir_rev[ix] = mask & !SYSTEM_ACTION_MASK;
        }
        let mut pad_dir_on_rev = [0; PAD_DIR_ON_CAP];
        let extra_dir_count = km
            .pad_dir_on_rev
            .keys()
            .filter(|(device, _)| *device >= PAD_ID_COUNT_CAP)
            .count();
        let mut pad_dir_on_extra =
            FxHashMap::with_capacity_and_hasher(extra_dir_count, FxBuildHasher::default());
        let mut max_pad_device: Option<usize> = None;
        for (&key, actions) in &km.pad_dir_on_rev {
            let mut mask = 0;
            for &action in actions {
                mask |= action.bit();
            }
            mask &= !SYSTEM_ACTION_MASK;
            if mask == 0 {
                continue;
            }
            max_pad_device = Some(max_pad_device.map_or(key.0, |max| max.max(key.0)));
            if key.0 < PAD_ID_COUNT_CAP {
                pad_dir_on_rev[key.0 * 4 + key.1.ix()] = mask;
            } else {
                pad_dir_on_extra.insert(key, mask);
            }
        }
        let mut pad_code_rev = Vec::with_capacity(km.pad_code_rev.len());
        let mut next_pad_button_slot = 0u32;
        for (&code, entries) in &km.pad_code_rev {
            let compiled = compile_pad_code_map(entries, next_pad_button_slot);
            for entry in entries {
                if !entry.act.is_system()
                    && let Some(device) = entry.device
                {
                    max_pad_device = Some(max_pad_device.map_or(device, |max| max.max(device)));
                }
            }
            pad_code_rev.push((code, compiled));
            next_pad_button_slot = next_pad_button_slot.saturating_add(1);
        }
        pad_code_rev.sort_unstable_by_key(|&(code, _)| code);
        let pad_code_rev = pad_code_rev.into_boxed_slice();
        let mut pad_code_lookup = [UNMAPPED_PAD_CODE_INDEX; PAD_CODE_LOOKUP_CAP];
        for (index, &(code, _)) in pad_code_rev
            .iter()
            .take(COLLIDING_PAD_CODE_INDEX as usize)
            .enumerate()
        {
            let projected = code as usize & PAD_CODE_LOOKUP_MASK;
            match pad_code_lookup[projected] {
                UNMAPPED_PAD_CODE_INDEX => pad_code_lookup[projected] = index as u16,
                COLLIDING_PAD_CODE_INDEX => {}
                _ => pad_code_lookup[projected] = COLLIDING_PAD_CODE_INDEX,
            }
        }
        let pad_stride = 4 + next_pad_button_slot as usize;
        let has_pad_bindings = pad_dir_rev.iter().any(|&mask| mask != 0)
            || pad_dir_on_rev.iter().any(|&mask| mask != 0)
            || !pad_dir_on_extra.is_empty()
            || !pad_code_rev.is_empty();
        let pad_slot_count = if has_pad_bindings {
            pad_stride.saturating_mul(max_pad_device.map_or(1, |max| max.saturating_add(1)))
        } else {
            0
        };
        let pad_slot_capacity = if has_pad_bindings {
            pad_stride.saturating_mul(max_pad_device.map_or(PAD_ID_COUNT_CAP, |max| {
                max.saturating_add(1).max(PAD_ID_COUNT_CAP)
            }))
        } else {
            0
        };
        Self {
            key_rev,
            key_rev_extra,
            pad_dir_rev,
            pad_dir_on_rev,
            pad_dir_on_extra,
            pad_code_rev,
            pad_code_lookup,
            key_slot_count: next_key_slot as usize,
            pad_stride,
            pad_slot_count,
            pad_slot_capacity,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Keymap {
    map: [Box<[InputBinding]>; VirtualAction::COUNT],
    key_rev: Box<[Vec<VirtualAction>]>,
    key_rev_extra: HashMap<KeyCode, Vec<VirtualAction>>,
    pad_dir_rev: [Vec<VirtualAction>; 4],
    pad_dir_on_rev: HashMap<(usize, PadDir), Vec<VirtualAction>>,
    pad_code_rev: HashMap<u32, Vec<PadCodeRev>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            map: std::array::from_fn(|_| Box::default()),
            key_rev: new_key_rev(),
            key_rev_extra: HashMap::new(),
            pad_dir_rev: std::array::from_fn(|_| Vec::new()),
            pad_dir_on_rev: HashMap::new(),
            pad_code_rev: HashMap::new(),
        }
    }
}

static KEYMAP: std::sync::LazyLock<RwLock<Keymap>> =
    std::sync::LazyLock::new(|| RwLock::new(Keymap::default()));
#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn with_keymap<R>(f: impl FnOnce(&Keymap) -> R) -> R {
    f(&KEYMAP.read().unwrap())
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn get_keymap() -> Keymap {
    KEYMAP.read().unwrap().clone()
}

/// Publishes editable bindings for settings and persistence.
///
/// Runtime owners must also call [`InputState::set_keymap`] at this boundary.
///
/// # Panics
///
/// Panics if the editable keymap lock is poisoned.
pub fn set_keymap(new_map: Keymap) {
    *KEYMAP.write().expect("editable keymap lock poisoned") = new_map;
}

#[inline(always)]
fn player_has_action_set(actions: &[VirtualAction]) -> bool {
    with_keymap(|km| {
        actions
            .iter()
            .all(|action| km.binding_at(*action, 0).is_some())
    })
}

/// Returns `true` if at least one player has dedicated left/right menu buttons
/// plus Start bound.
#[must_use]
pub fn any_player_has_three_key_menu_buttons() -> bool {
    player_has_action_set(&[
        VirtualAction::p1_menu_left,
        VirtualAction::p1_menu_right,
        VirtualAction::p1_start,
    ]) || player_has_action_set(&[
        VirtualAction::p2_menu_left,
        VirtualAction::p2_menu_right,
        VirtualAction::p2_start,
    ])
}

/// Returns `true` if at least one player has all four dedicated menu
/// directional buttons (`menu_up`, `menu_down`, `menu_left`, `menu_right`) bound.
#[must_use]
pub fn any_player_has_four_way_menu_buttons() -> bool {
    player_has_action_set(&[
        VirtualAction::p1_menu_up,
        VirtualAction::p1_menu_down,
        VirtualAction::p1_menu_left,
        VirtualAction::p1_menu_right,
    ]) || player_has_action_set(&[
        VirtualAction::p2_menu_up,
        VirtualAction::p2_menu_down,
        VirtualAction::p2_menu_left,
        VirtualAction::p2_menu_right,
    ])
}

#[inline(always)]
#[must_use]
pub fn any_player_has_dedicated_menu_buttons_for_mode(three_key_navigation: bool) -> bool {
    if three_key_navigation {
        any_player_has_three_key_menu_buttons()
    } else {
        any_player_has_four_way_menu_buttons()
    }
}

// Defaults are provided by config.rs; keep this module free of config.

impl Keymap {
    #[inline(always)]
    fn key_actions(&self, code: KeyCode) -> &[VirtualAction] {
        match dense_key_ix(code) {
            Some(ix) => &self.key_rev[ix],
            None => self.key_rev_extra.get(&code).map_or(&[], Vec::as_slice),
        }
    }

    #[inline(always)]
    fn remove_rev(&mut self, action: VirtualAction, prev: &[InputBinding]) {
        for b in prev {
            match *b {
                InputBinding::Key(code) => {
                    if let Some(ix) = dense_key_ix(code) {
                        let v = &mut self.key_rev[ix];
                        v.retain(|a| *a != action);
                    } else if let Some(v) = self.key_rev_extra.get_mut(&code) {
                        v.retain(|a| *a != action);
                        if v.is_empty() {
                            self.key_rev_extra.remove(&code);
                        }
                    }
                }
                InputBinding::PadDir(dir) => {
                    self.pad_dir_rev[dir.ix()].retain(|a| *a != action);
                }
                InputBinding::PadDirOn { device, dir } => {
                    let key = (device, dir);
                    if let Some(v) = self.pad_dir_on_rev.get_mut(&key) {
                        v.retain(|a| *a != action);
                        if v.is_empty() {
                            self.pad_dir_on_rev.remove(&key);
                        }
                    }
                }
                InputBinding::GamepadCode(binding) => {
                    if let Some(v) = self.pad_code_rev.get_mut(&binding.code_u32) {
                        v.retain(|e| {
                            e.act != action || e.device != binding.device || e.uuid != binding.uuid
                        });
                        if v.is_empty() {
                            self.pad_code_rev.remove(&binding.code_u32);
                        }
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn add_rev(&mut self, action: VirtualAction, inputs: &[InputBinding]) {
        for b in inputs {
            match *b {
                InputBinding::Key(code) => {
                    if let Some(ix) = dense_key_ix(code) {
                        self.key_rev[ix].push(action);
                    } else {
                        self.key_rev_extra.entry(code).or_default().push(action);
                    }
                }
                InputBinding::PadDir(dir) => self.pad_dir_rev[dir.ix()].push(action),
                InputBinding::PadDirOn { device, dir } => self
                    .pad_dir_on_rev
                    .entry((device, dir))
                    .or_default()
                    .push(action),
                InputBinding::GamepadCode(binding) => self
                    .pad_code_rev
                    .entry(binding.code_u32)
                    .or_default()
                    .push(PadCodeRev {
                        act: action,
                        device: binding.device,
                        uuid: binding.uuid,
                    }),
            }
        }
    }

    #[inline(always)]
    pub fn bind(&mut self, action: VirtualAction, inputs: &[InputBinding]) {
        self.bind_owned(action, inputs.to_vec());
    }

    #[inline]
    pub(crate) fn bind_owned(&mut self, action: VirtualAction, inputs: Vec<InputBinding>) {
        let prev = std::mem::take(&mut self.map[action.ix()]);
        self.remove_rev(action, &prev);
        drop(prev);
        self.add_rev(action, &inputs);
        self.map[action.ix()] = inputs.into_boxed_slice();
    }

    #[inline]
    pub(crate) fn bindings_for_action(&self, action: VirtualAction) -> &[InputBinding] {
        &self.map[action.ix()]
    }

    /// Compares ordered bindings for every action, treating missing and empty
    /// lists alike, as INI serialization does. Reverse lookup storage is ignored.
    #[must_use]
    pub fn has_same_bindings(&self, other: &Self) -> bool {
        crate::ALL_VIRTUAL_ACTIONS
            .iter()
            .all(|&action| self.bindings_for_action(action) == other.bindings_for_action(action))
    }

    /// Returns the first keyboard key bound to this virtual action, if any.
    /// This reflects the first `KeyCode::...` token listed for the action
    /// in `deadsync.ini` (or the hardcoded default keymap).
    #[inline(always)]
    #[must_use]
    pub fn first_key_binding(&self, action: VirtualAction) -> Option<KeyCode> {
        self.bindings_for_action(action).iter().find_map(|b| {
            if let InputBinding::Key(code) = b {
                Some(*code)
            } else {
                None
            }
        })
    }

    /// Returns the raw binding at the given index for this virtual action,
    /// preserving the order parsed from deadsync.ini.
    #[inline(always)]
    #[must_use]
    pub fn binding_at(&self, action: VirtualAction, index: usize) -> Option<InputBinding> {
        self.bindings_for_action(action).get(index).copied()
    }

    #[inline(always)]
    #[must_use]
    pub fn keycode_mapped(&self, code: KeyCode) -> bool {
        !self.key_actions(code).is_empty()
    }

    #[inline(always)]
    pub fn keycode_has_action(&self, code: KeyCode, keep: impl Fn(VirtualAction) -> bool) -> bool {
        for &action in self.key_actions(code) {
            if keep(action) {
                return true;
            }
        }
        false
    }

    #[inline(always)]
    #[must_use]
    pub fn raw_key_event_mapped(&self, ev: &RawKeyboardEvent) -> bool {
        self.keycode_mapped(ev.code)
    }

    #[inline(always)]
    pub fn raw_key_event_has_action(
        &self,
        ev: &RawKeyboardEvent,
        keep: impl Fn(VirtualAction) -> bool,
    ) -> bool {
        self.keycode_has_action(ev.code, keep)
    }

    #[inline(always)]
    #[must_use]
    pub fn pad_event_mapped(&self, ev: &PadEvent) -> bool {
        match *ev {
            PadEvent::Dir { id, dir, .. } => {
                let dev = usize::from(id);
                !self.pad_dir_rev[dir.ix()].is_empty()
                    || self.pad_dir_on_rev.contains_key(&(dev, dir))
            }
            PadEvent::RawButton { id, code, uuid, .. } => {
                let dev = usize::from(id);
                let Some(entries) = self.pad_code_rev.get(&code.into_u32()) else {
                    return false;
                };
                for entry in entries {
                    if let Some(d_expected) = entry.device
                        && d_expected != dev
                    {
                        continue;
                    }
                    if let Some(u_expected) = entry.uuid
                        && u_expected != uuid
                    {
                        continue;
                    }
                    return true;
                }
                false
            }
            PadEvent::RawAxis { .. } => false,
        }
    }
}

// INI parsing and default emission moved to config.rs

#[inline(always)]
fn collect_pad_dir_mask_from_compiled(km: &CompiledKeymap, id: PadId, dir: PadDir) -> u32 {
    let dev = usize::from(id);
    let device_mask = if dev < PAD_ID_COUNT_CAP {
        km.pad_dir_on_rev[dev * 4 + dir.ix()]
    } else {
        km.pad_dir_on_extra.get(&(dev, dir)).copied().unwrap_or(0)
    };
    km.pad_dir_rev[dir.ix()] | device_mask
}

#[inline(always)]
fn find_pad_code_map(km: &CompiledKeymap, code: u32) -> Option<&CompiledPadCodeMap> {
    let candidate = km.pad_code_lookup[code as usize & PAD_CODE_LOOKUP_MASK];
    if candidate == UNMAPPED_PAD_CODE_INDEX {
        return None;
    }
    if candidate != COLLIDING_PAD_CODE_INDEX {
        let (candidate_code, code_map) = &km.pad_code_rev[candidate as usize];
        return (*candidate_code == code).then_some(code_map);
    }
    let index = km
        .pad_code_rev
        .binary_search_by_key(&code, |&(candidate, _)| candidate)
        .ok()?;
    Some(&km.pad_code_rev[index].1)
}

#[inline(always)]
fn collect_pad_code_mask(code_map: &CompiledPadCodeMap, dev: usize, uuid: [u8; 16]) -> u32 {
    let mut mask = code_map.wildcard_mask | code_map.device_masks.get(dev).copied().unwrap_or(0);
    for entry in &code_map.entries {
        if let Some(d_expected) = entry.device
            && d_expected != dev
        {
            continue;
        }
        if let Some(u_expected) = entry.uuid
            && u_expected != uuid
        {
            continue;
        }
        mask |= entry.mask;
    }
    mask
}

#[inline(always)]
fn collect_pad_button_binding_from_compiled(
    km: &CompiledKeymap,
    id: PadId,
    code: PadCode,
    uuid: [u8; 16],
) -> Option<CompiledBindingRev> {
    let code = code.into_u32();
    let code_map = find_pad_code_map(km, code)?;
    let dev = usize::from(id);
    let mask = collect_pad_code_mask(code_map, dev, uuid);
    if mask == 0 {
        return None;
    }
    Some(CompiledBindingRev {
        mask,
        system_mask: 0,
        slot: code_map.slot,
    })
}

#[inline(always)]
fn pad_slot_base(km: &CompiledKeymap, id: PadId) -> usize {
    usize::from(id).saturating_mul(km.pad_stride)
}

#[inline(always)]
fn pad_dir_slot_from_compiled(km: &CompiledKeymap, id: PadId, dir: PadDir) -> usize {
    pad_slot_base(km, id).saturating_add(dir.ix())
}

#[inline(always)]
fn pad_button_slot_from_compiled(km: &CompiledKeymap, id: PadId, code_slot: u32) -> usize {
    pad_slot_base(km, id)
        .saturating_add(4)
        .saturating_add(code_slot as usize)
}

fn compile_key_binding(actions: &[VirtualAction], next_slot: &mut u32) -> CompiledBindingRev {
    let actions = actions.iter().fold(0, |mask, action| mask | action.bit());
    let mask = actions & !SYSTEM_ACTION_MASK;
    let slot = if mask == 0 {
        UNMAPPED_DEBOUNCE_SLOT
    } else {
        let slot = *next_slot;
        *next_slot += 1;
        slot
    };
    CompiledBindingRev {
        mask,
        system_mask: actions & SYSTEM_ACTION_MASK,
        slot,
    }
}

/// A physical key event with its compiled system and logical bindings.
///
/// Read system actions before raw shortcuts; pass unconsumed events to
/// [`InputState::map_key`] without another lookup. Discard this value if the
/// keymap is replaced before dispatch.
#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    /// Raw system-action bits, including on repeats and undebounced releases.
    pub system_mask: u32,
    raw: RawKeyboardEvent,
    binding: CompiledBindingRev,
}

/// Physical identity retained across delayed debounce delivery.
#[derive(Clone, Copy, Debug)]
pub enum PhysicalInput {
    Key(KeyCode),
    PadDirection(PadId, PadDir),
    PadButton(PadId, PadCode),
}

/// Application-owned bindings and debounce state for one input stream.
///
/// The application thread exclusively owns this session-lifetime state; no
/// locks, publication, or thread-local refresh is needed for mapping or draining.
/// Construction and rebinding preallocate keyboard slots and all native pad IDs
/// below [`PAD_ID_COUNT_CAP`]. Unmapped input is ignored. Larger synthetic pad
/// IDs can grow storage. Rebinding discards pending edges and frees the old map
/// on the caller's thread, so it belongs at a settings/load boundary.
///
/// Mapping uses indexed lookup (with exact fallback for uncommon pad codes) and
/// at most two debounce edges. Due work uses a bounded per-slot heap and drains
/// one edge at a time; debug logging reports debounce activity. [`Self::clear`]
/// reuses storage without scanning slots except on epoch wraparound.
#[derive(Debug)]
pub struct InputState {
    compiled: CompiledKeymap,
    keyboard: DebounceStore,
    pad: DebounceStore,
    windows: DebounceWindows,
    physical_keys: Vec<Option<PhysicalInput>>,
    physical_pads: Vec<Option<PhysicalInput>>,
}

impl InputState {
    /// Compiles bindings and prepares debounce storage before processing input.
    pub fn new(keymap: &Keymap, debounce_seconds: f32) -> Self {
        let mut state = Self {
            compiled: CompiledKeymap::from_keymap(keymap),
            physical_keys: Vec::new(),
            physical_pads: Vec::new(),
            keyboard: DebounceStore::new(),
            pad: DebounceStore::new(),
            windows: DebounceWindows::uniform(Duration::from_secs_f32(
                clamp_input_debounce_seconds(debounce_seconds),
            )),
        };
        state.clear();
        state
    }

    /// Recompiles bindings and discards pending edges at a settings boundary.
    pub fn set_keymap(&mut self, keymap: &Keymap) {
        self.compiled = CompiledKeymap::from_keymap(keymap);
        self.clear();
    }

    /// Updates the debounce window while preserving held and pending edges.
    pub fn set_debounce_seconds(&mut self, seconds: f32) {
        let windows = DebounceWindows::uniform(Duration::from_secs_f32(
            clamp_input_debounce_seconds(seconds),
        ));
        if self.windows != windows {
            self.windows = windows;
            self.keyboard.reschedule_deadlines(windows);
            self.pad.reschedule_deadlines(windows);
        }
    }

    /// Clears held and pending input, retaining preallocated debounce storage.
    pub fn clear(&mut self) {
        self.physical_keys.resize(self.compiled.key_slot_count, None);
        self.physical_pads.resize(self.compiled.pad_slot_capacity, None);
        self.keyboard.prepare_slots(self.compiled.key_slot_count);
        self.pad.prepare_slots(self.compiled.pad_slot_capacity);
        log::debug!(
            "INPUT DEBOUNCE CLEAR: key_slots={} pad_slots={}",
            self.compiled.key_slot_count,
            self.compiled.pad_slot_count
        );
    }

    /// Current debounced state, including edges received while a screen loads.
    pub fn is_down(&self, event: &InputEvent) -> bool {
        match event.source {
            InputSource::Keyboard => self.keyboard.is_down(event.input_slot as usize),
            InputSource::Gamepad => self.pad.is_down(event.input_slot as usize),
        }
    }

    /// Actions with at least one reported-down physical binding, including
    /// inputs held before gameplay starts. Bits use [`VirtualAction::bit`].
    /// Released entries can retain an input age without contributing here.
    #[must_use]
    pub fn pressed_action_mask(&self) -> u32 {
        self.keyboard.pressed_action_mask() | self.pad.pressed_action_mask()
    }

    /// Maximum age of each action's reported physical input, in wall seconds.
    ///
    /// Entries use the bit indices from [`VirtualAction::bit`]. Like ITGmania's
    /// `InputMapper::GetSecsHeld`, this measures from the original timestamp of
    /// the last reported transition and includes released slots through the
    /// snapshot that prunes them. Missing inputs contribute zero. Multiple bindings
    /// contribute their maximum age rather than a continuous logical hold time.
    #[must_use]
    pub fn input_age_by_action(&self, now: Instant) -> [f32; 32] {
        let mut ages = [0.0; 32];
        self.keyboard.accumulate_input_ages(now, &mut ages);
        self.pad.accumulate_input_ages(now, &mut ages);
        ages
    }

    /// Starts the input snapshot for one update, before draining delayed edges.
    ///
    /// ITGmania builds its snapshot before pruning expired releases. Their ages
    /// remain visible for that update, until the next update or raw input rebuild.
    pub fn begin_input_snapshot(&mut self) {
        self.keyboard.begin_input_snapshot();
        self.pad.begin_input_snapshot();
    }

    fn rebuild_input_snapshot(&mut self) {
        self.keyboard.rebuild_input_snapshot(false);
        self.pad.rebuild_input_snapshot(false);
    }

    /// Identity of the physical source that produced a normalized edge.
    pub fn physical_input(&self, event: &InputEvent) -> Option<PhysicalInput> {
        let slots = match event.source { InputSource::Keyboard => &self.physical_keys,
            InputSource::Gamepad => &self.physical_pads };
        slots.get(event.input_slot as usize).copied().flatten()
    }

    /// Resolves system controls and logical bindings with one keyboard lookup.
    pub fn key_event(&self, raw: RawKeyboardEvent) -> KeyEvent {
        let binding = match dense_key_ix(raw.code) {
            Some(ix) => self.compiled.key_rev[ix],
            None => self
                .compiled
                .key_rev_extra
                .get(&raw.code)
                .copied()
                .unwrap_or_default(),
        };
        KeyEvent {
            system_mask: binding.system_mask,
            raw,
            binding,
        }
    }

    /// Debounces an unconsumed mapped key, retaining the original edge timestamps.
    ///
    /// `now` supplies the application-thread receipt time only when an edge needs
    /// processing. Pass `Instant::now` in production or a fixed-time closure in
    /// tests. The owned iterator permits reconfiguration between dispatched events.
    pub fn map_key<F: FnOnce() -> Instant>(
        &mut self,
        key: KeyEvent,
        now: F,
    ) -> impl Iterator<Item = InputEvent> + use<F> {
        self.rebuild_input_snapshot();
        let ev = key.raw;
        let binding = key.binding;
        if binding.mapped() { self.physical_keys[binding.slot as usize] = Some(PhysicalInput::Key(ev.code)); }
        let edges = if (ev.pressed && ev.repeat) || !binding.mapped() {
            DebounceEdges::default()
        } else {
            debounce_input_edge_in_store_mut(
                &mut self.keyboard,
                binding.slot as usize,
                binding.mask,
                InputSource::Keyboard,
                ev.pressed,
                ev.timestamp,
                ev.host_nanos,
                self.windows,
                now,
            )
        };
        edges
            .first
            .into_iter()
            .chain(edges.second)
            .flat_map(input_events)
    }

    /// Maps and debounces a pad edge, ignoring raw axes and unmapped buttons.
    ///
    /// `now` is called at most once, after unmapped and settled duplicate exits.
    pub fn map_pad<F: FnOnce() -> Instant>(
        &mut self,
        ev: &PadEvent,
        now: F,
    ) -> impl Iterator<Item = InputEvent> + use<F> {
        self.rebuild_input_snapshot();
        let km = &self.compiled;
        let binding = match *ev {
            PadEvent::Dir {
                id,
                dir,
                pressed,
                timestamp,
                host_nanos,
            } => {
                let mask = collect_pad_dir_mask_from_compiled(km, id, dir);
                (mask != 0).then_some((
                    pad_dir_slot_from_compiled(km, id, dir),
                    mask,
                    pressed,
                    timestamp,
                    host_nanos,
                ))
            }
            PadEvent::RawButton {
                id,
                code,
                uuid,
                pressed,
                timestamp,
                host_nanos,
                ..
            } => collect_pad_button_binding_from_compiled(km, id, code, uuid).map(|binding| {
                (
                    pad_button_slot_from_compiled(km, id, binding.slot),
                    binding.mask,
                    pressed,
                    timestamp,
                    host_nanos,
                )
            }),
            PadEvent::RawAxis { .. } => None,
        };
        if let Some((slot, ..)) = binding {
            if slot >= self.physical_pads.len() { self.physical_pads.resize(slot+1, None); }
            self.physical_pads[slot] = match *ev {
                PadEvent::Dir { id, dir, .. } => Some(PhysicalInput::PadDirection(id, dir)),
                PadEvent::RawButton { id, code, .. } => Some(PhysicalInput::PadButton(id, code)),
                PadEvent::RawAxis { .. } => None,
            };
        }
        let edges = binding.map_or_else(
            DebounceEdges::default,
            |(slot, mask, pressed, timestamp, host_nanos)| {
                debounce_input_edge_in_store_mut(
                    &mut self.pad,
                    slot,
                    mask,
                    InputSource::Gamepad,
                    pressed,
                    timestamp,
                    host_nanos,
                    self.windows,
                    now,
                )
            },
        );
        edges
            .first
            .into_iter()
            .chain(edges.second)
            .flat_map(input_events)
    }

    /// Reports pending edges or debounce cleanup before the caller reads its clock.
    pub const fn has_pending(&self) -> bool {
        self.keyboard.has_scheduled_work() || self.pad.has_scheduled_work()
    }

    /// Removes the next edge due by `settled_at` and returns its logical events.
    ///
    /// Keyboard edges drain before pad edges, preserving source and alias order.
    /// The caller first processes queued raw events through that boundary. Delayed
    /// edges retain their raw timestamps; `emitted_at` records delivery only.
    pub fn next_due(
        &mut self,
        settled_at: Instant,
        emitted_at: Instant,
    ) -> Option<impl Iterator<Item = InputEvent> + use<>> {
        next_due_edge(&mut self.keyboard, settled_at, emitted_at, self.windows)
            .or_else(|| next_due_edge(&mut self.pad, settled_at, emitted_at, self.windows))
            .map(input_events)
    }

    /// Drains timer-driven input between Player updates using the same settled
    /// boundary as `next_due`. Cleanup's last timestamp survives the next snapshot.
    pub fn next_due_between_snapshots(
        &mut self,
        settled_at: Instant,
        emitted_at: Instant,
    ) -> Option<impl Iterator<Item = InputEvent> + use<>> {
        next_due_edge_between_snapshots(&mut self.keyboard, settled_at, emitted_at, self.windows)
            .or_else(|| {
                next_due_edge_between_snapshots(&mut self.pad, settled_at, emitted_at, self.windows)
            })
            .map(input_events)
    }
}

fn input_events(edge: DebouncedEdge) -> impl Iterator<Item = InputEvent> {
    normalized_actions(edge.action_mask, edge.pressed).map(move |action| {
        InputEvent::new(
            action,
            edge.input_slot,
            edge.pressed,
            edge.source,
            edge.timestamp,
            edge.timestamp_host_nanos,
            edge.stored_at,
            edge.emitted_at,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report_age_test_key(
        input: &mut InputState,
        code: KeyCode,
        pressed: bool,
        timestamp: Instant,
        reported_at: Instant,
    ) -> usize {
        let event = input.key_event(RawKeyboardEvent {
            code,
            pressed,
            repeat: false,
            timestamp,
            host_nanos: 0,
        });
        input.map_key(event, || reported_at).count()
    }

    #[test]
    fn input_age_snapshot_ignores_suppressed_raw_chatter() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        assert_eq!(report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start), 1);
        let release = start + Duration::from_millis(1);
        assert_eq!(report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release), 0);
        let repress = start + Duration::from_millis(5);
        assert_eq!(report_age_test_key(&mut input, KeyCode::ArrowLeft, true, repress, repress), 0);

        let ages = input.input_age_by_action(start + Duration::from_millis(50));
        assert_eq!(ages[VirtualAction::p1_left.ix()], 0.05);
        assert_eq!(ages[VirtualAction::p2_left.ix()], 0.0);
    }

    #[test]
    fn input_age_snapshot_retains_original_delayed_release_through_pruning() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        assert_eq!(input.pressed_action_mask(), 0);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        assert_eq!(input.pressed_action_mask(), VirtualAction::p1_left.bit());
        let release = start + Duration::from_millis(1);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
        assert_eq!(input.pressed_action_mask(), VirtualAction::p1_left.bit());

        input.begin_input_snapshot();
        let due = start + Duration::from_millis(20);
        let events: Vec<_> = input.next_due(due, due).unwrap().collect();
        assert_eq!(events.iter().map(|event| event.action).collect::<Vec<_>>(), [
            VirtualAction::p1_left,
            VirtualAction::p1_menu_left,
        ]);
        assert!(events.iter().all(|event| !event.pressed && event.timestamp == release));
        assert_eq!(input.input_age_by_action(due)[VirtualAction::p1_left.ix()], 0.019);
        assert_eq!(input.pressed_action_mask(), 0);
        assert!(input.next_due(due, due).is_none());

        input.begin_input_snapshot();
        let cleanup = start + Duration::from_millis(41);
        assert!(input.next_due(cleanup, cleanup).is_none());
        assert!(!input.has_pending());
        assert_eq!(input.input_age_by_action(cleanup)[VirtualAction::p1_left.ix()], 0.04);
        assert_eq!(input.pressed_action_mask(), 0);

        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(cleanup)[VirtualAction::p1_left.ix()], 0.0);
    }

    #[test]
    fn pressed_snapshot_keeps_action_until_both_bindings_release() {
        let action = VirtualAction::p1_left;
        let mut keymap = Keymap::default();
        keymap.bind(action, &[
            InputBinding::Key(KeyCode::ArrowLeft),
            InputBinding::Key(KeyCode::ArrowRight),
        ]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        report_age_test_key(&mut input, KeyCode::ArrowRight, true, start, start);
        let release = start + Duration::from_millis(1);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
        assert_eq!(input.pressed_action_mask(), action.bit());

        let due = start + Duration::from_millis(20);
        input.next_due(due, due).unwrap().for_each(drop);
        assert_eq!(input.pressed_action_mask(), action.bit());

        report_age_test_key(&mut input, KeyCode::ArrowRight, false, due, due);
        assert_eq!(input.pressed_action_mask(), 0);
    }

    #[test]
    fn input_age_snapshot_takes_maximum_over_physical_bindings_and_sources() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[
            InputBinding::Key(KeyCode::ArrowLeft),
            InputBinding::Key(KeyCode::ArrowRight),
            InputBinding::PadDir(PadDir::Left),
        ]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        let second = start + Duration::from_millis(10);
        report_age_test_key(&mut input, KeyCode::ArrowRight, true, second, second);
        let third = start + Duration::from_millis(20);
        input.map_pad(&PadEvent::Dir {
            id: PadId(0), dir: PadDir::Left, pressed: true, timestamp: third, host_nanos: 0,
        }, || third).for_each(drop);
        let now = start + Duration::from_millis(30);
        assert_eq!(input.input_age_by_action(now)[VirtualAction::p1_left.ix()], 0.03);

        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, now, now);
        assert_eq!(input.input_age_by_action(now)[VirtualAction::p1_left.ix()], 0.02);
        report_age_test_key(&mut input, KeyCode::ArrowRight, false, now, now);
        assert_eq!(input.input_age_by_action(now)[VirtualAction::p1_left.ix()], 0.01);
        assert_eq!(input.pressed_action_mask(), VirtualAction::p1_left.bit());

        input.clear();
        assert_eq!(input.input_age_by_action(now), [0.0; 32]);
        assert_eq!(input.pressed_action_mask(), 0);
    }

    #[test]
    fn raw_input_rebuild_invalidates_pruned_releases_across_sources() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
        keymap.bind(VirtualAction::p1_right, &[InputBinding::PadDir(PadDir::Right)]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        let release = start + Duration::from_millis(30);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
        input.begin_input_snapshot();
        let cleanup = start + Duration::from_millis(51);
        assert!(input.next_due(cleanup, cleanup).is_none());
        assert_eq!(input.input_age_by_action(cleanup)[VirtualAction::p1_left.ix()], 0.021);

        input.map_pad(&PadEvent::Dir {
            id: PadId(0), dir: PadDir::Right, pressed: true, timestamp: cleanup, host_nanos: 0,
        }, || cleanup).for_each(drop);
        let later = cleanup + Duration::from_millis(10);
        let ages = input.input_age_by_action(later);
        assert_eq!(ages[VirtualAction::p1_left.ix()], 0.0);
        assert_eq!(ages[VirtualAction::p1_right.ix()], 0.01);
        assert_eq!(input.pressed_action_mask(), VirtualAction::p1_right.bit());
    }

    #[test]
    fn between_frame_cleanup_survives_the_next_snapshot_then_expires() {
        for clear_with_raw_input in [false, true] {
            let mut keymap = Keymap::default();
            keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
            keymap.bind(VirtualAction::p1_right, &[InputBinding::Key(KeyCode::ArrowRight)]);
            let mut input = InputState::new(&keymap, 0.02);
            let start = Instant::now();
            report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
            let release = start + Duration::from_millis(30);
            report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
            input.begin_input_snapshot();
            let before_cleanup = start + Duration::from_millis(40);
            assert!(input.next_due(before_cleanup, before_cleanup).is_none());

            let cleanup = start + Duration::from_millis(51);
            assert!(input.next_due_between_snapshots(cleanup, cleanup).is_none());
            let after_cleanup = start + Duration::from_millis(52);
            assert!(input.next_due_between_snapshots(after_cleanup, after_cleanup).is_none());
            input.begin_input_snapshot();
            let next_frame = start + Duration::from_millis(60);
            assert!(input.next_due(next_frame, next_frame).is_none());
            assert_eq!(input.input_age_by_action(next_frame)[VirtualAction::p1_left.ix()], 0.03);

            if clear_with_raw_input {
                report_age_test_key(&mut input, KeyCode::ArrowRight, true, next_frame, next_frame);
            } else {
                input.begin_input_snapshot();
            }
            assert_eq!(input.input_age_by_action(next_frame)[VirtualAction::p1_left.ix()], 0.0);
        }
    }

    #[test]
    fn zero_debounce_release_survives_one_update_snapshot_and_repress_replaces_it() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
        let mut input = InputState::new(&keymap, 0.0);
        let start = Instant::now();
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        let release = start + Duration::from_millis(10);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
        let now = release + Duration::from_millis(20);
        input.begin_input_snapshot();
        assert!(input.next_due(now, now).is_none());
        assert_eq!(input.input_age_by_action(now)[VirtualAction::p1_left.ix()], 0.02);
        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(now)[VirtualAction::p1_left.ix()], 0.0);

        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, now, now);
        let released_again = now + Duration::from_millis(10);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, released_again, released_again);
        let repressed = released_again + Duration::from_millis(10);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, repressed, repressed);
        assert_eq!(input.input_age_by_action(repressed)[VirtualAction::p1_left.ix()], 0.0);
        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(repressed + Duration::from_millis(5))[VirtualAction::p1_left.ix()], 0.005);
    }

    #[test]
    fn released_input_at_exact_debounce_boundary_survives_next_snapshot() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        let release = start + Duration::from_millis(30);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
        let boundary = start + Duration::from_millis(50);
        input.begin_input_snapshot();
        assert!(input.next_due(boundary, boundary).is_none());
        assert_eq!(input.input_age_by_action(boundary)[VirtualAction::p1_left.ix()], 0.02);
        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(boundary + Duration::from_millis(1))[VirtualAction::p1_left.ix()], 0.021);
        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(boundary + Duration::from_millis(2))[VirtualAction::p1_left.ix()], 0.0);
    }

    #[test]
    fn release_flushed_after_disabling_debounce_keeps_native_snapshot_lifetime() {
        let mut keymap = Keymap::default();
        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::ArrowLeft)]);
        let mut input = InputState::new(&keymap, 0.02);
        let start = Instant::now();
        report_age_test_key(&mut input, KeyCode::ArrowLeft, true, start, start);
        let release = start + Duration::from_millis(1);
        report_age_test_key(&mut input, KeyCode::ArrowLeft, false, release, release);
        input.set_debounce_seconds(0.0);
        input.begin_input_snapshot();
        // Disabling debounce makes the release due immediately, before its old
        // 20 ms deadline, while preserving the native snapshot lifetime.
        let flush = start + Duration::from_millis(10);
        let events: Vec<_> = input.next_due(flush, flush).unwrap().collect();
        assert_eq!(events.iter().map(|event| event.action).collect::<Vec<_>>(), [
            VirtualAction::p1_left,
            VirtualAction::p1_menu_left,
        ]);
        assert!(events.iter().all(|event| !event.pressed && event.timestamp == release));
        assert_eq!(input.input_age_by_action(flush)[VirtualAction::p1_left.ix()], 0.009);
        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(flush + Duration::from_millis(1))[VirtualAction::p1_left.ix()], 0.01);
        input.begin_input_snapshot();
        assert_eq!(input.input_age_by_action(flush + Duration::from_millis(2))[VirtualAction::p1_left.ix()], 0.0);
    }

    #[test]
    fn rebinding_replaces_reverse_entries_without_disturbing_shared_bindings() {
        let mut km = Keymap::default();
        let shared = [
            InputBinding::Key(KeyCode::ArrowLeft),
            InputBinding::PadDir(PadDir::Left),
            InputBinding::PadDirOn {
                device: 2,
                dir: PadDir::Left,
            },
            InputBinding::GamepadCode(GamepadCodeBinding {
                code_u32: 77,
                device: Some(2),
                uuid: Some([1; 16]),
            }),
        ];
        km.bind(VirtualAction::p1_left, &shared);
        km.bind(VirtualAction::p2_left, &shared);
        let replacement = [InputBinding::Key(KeyCode::ArrowRight)];
        km.bind(VirtualAction::p1_left, &replacement);
        km.bind(VirtualAction::p1_left, &replacement);

        assert_eq!(km.bindings_for_action(VirtualAction::p1_left), replacement);
        assert_eq!(km.bindings_for_action(VirtualAction::p2_left), shared);
        assert_eq!(km.key_actions(KeyCode::ArrowLeft), [VirtualAction::p2_left]);
        assert_eq!(
            km.key_actions(KeyCode::ArrowRight),
            [VirtualAction::p1_left]
        );
        assert_eq!(km.pad_dir_rev[PadDir::Left.ix()], [VirtualAction::p2_left]);
        assert_eq!(
            km.pad_dir_on_rev[&(2, PadDir::Left)],
            [VirtualAction::p2_left]
        );
        assert_eq!(km.pad_code_rev[&77].len(), 1);
        assert_eq!(km.pad_code_rev[&77][0].act, VirtualAction::p2_left);

        km.bind(VirtualAction::p1_left, &[]);
        assert!(km.bindings_for_action(VirtualAction::p1_left).is_empty());
        assert!(km.key_actions(KeyCode::ArrowRight).is_empty());
        assert_eq!(km.key_actions(KeyCode::ArrowLeft), [VirtualAction::p2_left]);
    }

    #[test]
    fn set_keymap_prepares_dense_debounce_slots() {
        let mut km = Keymap::default();
        km.bind(
            VirtualAction::p1_left,
            &[
                InputBinding::Key(KeyCode::ArrowLeft),
                InputBinding::PadDir(PadDir::Left),
            ],
        );
        km.bind(
            VirtualAction::p1_down,
            &[InputBinding::PadDirOn {
                device: 2,
                dir: PadDir::Down,
            }],
        );
        km.bind(
            VirtualAction::p1_up,
            &[InputBinding::GamepadCode(GamepadCodeBinding {
                code_u32: 77,
                device: None,
                uuid: None,
            })],
        );
        km.bind(
            VirtualAction::p2_right,
            &[InputBinding::Key(KeyCode::Numpad6)],
        );

        let input = InputState::new(&km, 0.02);
        let (key_slot_count, pad_stride, pad_slot_count) = {
            let compiled = &input.compiled;
            (
                compiled.key_slot_count,
                compiled.pad_stride,
                compiled.pad_slot_count,
            )
        };

        assert_eq!(key_slot_count, 2);
        assert_eq!(pad_stride, 5);
        assert_eq!(pad_slot_count, 15);
    }

    #[test]
    fn device_specific_button_contributes_to_compiled_pad_slot_count() {
        let mut km = Keymap::default();
        km.bind(
            VirtualAction::p1_start,
            &[InputBinding::GamepadCode(GamepadCodeBinding {
                code_u32: 77,
                device: Some(5),
                uuid: None,
            })],
        );

        let input = InputState::new(&km, 0.02);
        let (pad_stride, pad_slot_count) =
            (input.compiled.pad_stride, input.compiled.pad_slot_count);

        assert_eq!(pad_stride, 5);
        assert_eq!(pad_slot_count, 30);
    }
}

#[cfg(test)]
#[path = "perf_tests.rs"]
pub(crate) mod perf_tests;
