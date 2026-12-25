use crate::holds::{tap_part_for_note_type, tap_replacement_head};
use crate::noteskin_model::SlotCacheIndex;
use deadlib_hash::FxHashMap;
use deadsync_core::{input::MAX_COLS, note::NoteType};
use deadsync_noteskin::{NUM_QUANTIZATIONS, NoteAnimPart, NoteskinRuntime, NoteskinSlot};
use std::ops::Range;

const TAP_TYPES: [NoteType; 3] = [NoteType::Tap, NoteType::Lift, NoteType::Fake];
const ROW_FLAG_COUNT: usize = 4;

#[derive(Clone, Copy)]
enum TapAsset {
    Layers(usize),
    LiftLayers(usize),
    Slot(usize),
    HeadLayers { roll: bool, active: bool },
    HeadSlot { roll: bool, active: bool },
}

pub(crate) enum TapLayers<'a, S> {
    Layers(&'a [S]),
    Slot(&'a S),
    HeadSlot(&'a S),
}

impl TapAsset {
    #[inline]
    fn resolve<S>(self, skin: &NoteskinRuntime<S>, column: usize) -> Option<TapLayers<'_, S>> {
        Some(match self {
            Self::Layers(index) => TapLayers::Layers(skin.note_layers.get(index)?),
            Self::LiftLayers(index) => TapLayers::Layers(skin.lift_note_layers.get(index)?),
            Self::Slot(index) => TapLayers::Slot(skin.notes.get(index)?),
            Self::HeadLayers { roll, active } => {
                let hold = skin.hold_visuals_for_col(column, roll);
                TapLayers::Layers(if active {
                    hold.head_active_layers.as_deref()?
                } else {
                    hold.head_inactive_layers.as_deref()?
                })
            }
            Self::HeadSlot { roll, active } => {
                let hold = skin.hold_visuals_for_col(column, roll);
                TapLayers::HeadSlot(if active {
                    hold.head_active.as_ref()?
                } else {
                    hold.head_inactive.as_ref()?
                })
            }
        })
    }
}

#[derive(Clone, Copy)]
enum TapBinding {
    Unbound,
    Slot(SlotCacheIndex),
    Layers(usize),
}

#[derive(Clone, Copy)]
struct TapRecipe {
    asset: TapAsset,
    part: NoteAnimPart,
    binding: TapBinding,
}

pub(crate) enum PreparedTapColumn {
    // These lanes share a contiguous run of layers across all three note kinds.
    SingleLayers {
        start: usize,
        slots: [Option<SlotCacheIndex>; NUM_QUANTIZATIONS],
    },
    Choices(Box<TapChoices>),
}

pub(crate) struct TapChoices {
    regular: [[Option<TapRecipe>; NUM_QUANTIZATIONS]; TAP_TYPES.len()],
    replacement: Option<[Option<TapRecipe>; ROW_FLAG_COUNT]>,
}

impl PreparedTapColumn {
    #[inline]
    pub(crate) fn uses_row_flags(&self) -> bool {
        matches!(self, Self::Choices(choices) if choices.replacement.is_some())
    }
}

/// Immutable note choices and authored Model draw boundaries for a stage skin.
pub(crate) struct NoteLayerPlan {
    columns: Box<[PreparedTapColumn]>,
    /// Each lane's mine layers, and the same layers behind a gradient fill.
    mines: Box<[(usize, Option<usize>)]>,
    layers: LayerBindings,
    pub(crate) has_fixed_model_notes: bool,
}

impl NoteLayerPlan {
    pub(crate) fn new<S: NoteskinSlot>(
        skin: &NoteskinRuntime<S>,
        mut slot_index: impl FnMut(&S) -> Option<SlotCacheIndex>,
    ) -> Self {
        let mut bindings = LayerBindings::default();
        let note_layers = || skin.note_layers.iter().chain(&skin.lift_note_layers);
        let has_fixed_model_notes = note_layers().flat_map(|layers| layers.iter()).any(|slot| {
            slot.model().is_some() && slot.fixed_model_draw().is_some_and(|draw| draw.visible)
        });
        for layers in note_layers() {
            bindings.register(layers, &mut slot_index);
        }
        for hold in [&skin.hold, &skin.roll]
            .into_iter()
            .chain(&skin.hold_columns)
            .chain(&skin.roll_columns)
        {
            for layers in [&hold.head_inactive_layers, &hold.head_active_layers]
                .into_iter()
                .flatten()
            {
                bindings.register(layers, &mut slot_index);
            }
        }
        let mines = skin
            .mine_layers
            .iter()
            .map(|layers| {
                let all = bindings.register(layers, &mut slot_index);
                let tail = layers
                    .get(1..)
                    .map(|tail| bindings.register(tail, &mut slot_index));
                (all, tail)
            })
            .collect();
        let mut prepare = |column, recipe: Option<TapRecipe>| {
            let mut recipe = recipe?;
            recipe.binding = match recipe.asset.resolve(skin, column)? {
                TapLayers::Layers(slots) => bindings
                    .index(slots)
                    .map_or(TapBinding::Unbound, TapBinding::Layers),
                TapLayers::Slot(slot) | TapLayers::HeadSlot(slot) => {
                    slot_index(slot).map_or(TapBinding::Unbound, TapBinding::Slot)
                }
            };
            Some(recipe)
        };
        let columns = (0..skin.column_xs.len().min(MAX_COLS))
            .map(|column| {
                let replacement = std::array::from_fn(|flags| {
                    prepare(
                        column,
                        replacement_tap(skin, column, NoteType::Tap, flags as u8),
                    )
                });
                let replacement = replacement
                    .iter()
                    .any(Option::is_some)
                    .then_some(replacement);
                let start = column * NUM_QUANTIZATIONS;
                if replacement.is_none()
                    && start >= skin.lift_note_layers.len()
                    && skin
                        .note_layers
                        .get(start..start + NUM_QUANTIZATIONS)
                        .is_some_and(|layers| layers.iter().all(|slots| slots.len() == 1))
                {
                    let slots = std::array::from_fn(|quant| {
                        bindings
                            .index(&skin.note_layers[start + quant])
                            .and_then(|index| bindings.get(index).slot(0))
                    });
                    return PreparedTapColumn::SingleLayers { start, slots };
                }
                let regular = TAP_TYPES.map(|kind| {
                    std::array::from_fn(|quant| {
                        prepare(column, regular_tap(skin, column, kind, quant))
                    })
                });
                PreparedTapColumn::Choices(Box::new(TapChoices {
                    regular,
                    replacement,
                }))
            })
            .collect();
        Self {
            columns,
            mines,
            layers: bindings,
            has_fixed_model_notes,
        }
    }

    #[inline]
    pub(crate) fn column(&self, column: usize) -> Option<&PreparedTapColumn> {
        self.columns.get(column)
    }

    /// Return the prepared material groups and slot indices for a layer slice.
    #[inline]
    pub(crate) fn bindings_for<S>(&self, slots: &[S]) -> Option<CachedLayerSlice<'_>> {
        self.layers.index(slots).map(|index| self.layers.get(index))
    }

    /// Bindings for all of a lane's mine layers, and for those after the first.
    #[inline]
    pub(crate) fn mine_bindings(&self, column: usize) -> [Option<CachedLayerSlice<'_>>; 2] {
        let Some(&(all, tail)) = self.mines.get(column) else {
            return [None; 2];
        };
        [
            Some(self.layers.get(all)),
            tail.map(|tail| self.layers.get(tail)),
        ]
    }
}

pub(crate) struct SelectedTapLayers<'a, S> {
    pub part: NoteAnimPart,
    pub layers: TapLayers<'a, S>,
    pub bindings: Option<CachedLayerSlice<'a>>,
    pub slot_index: Option<SlotCacheIndex>,
}

/// A missing plan or unusual quantization takes the same asset-resolution
/// path used to build the plan. Skin slots remain borrowed from the runtime.
/// The caller handles hold, roll, and mine notes before this selection.
#[inline]
pub(crate) fn select_tap_layers<'a, S>(
    skin: &'a NoteskinRuntime<S>,
    plan: Option<&'a NoteLayerPlan>,
    column_plan: Option<&'a PreparedTapColumn>,
    column: usize,
    kind: NoteType,
    quant: u8,
    flags: u8,
) -> Option<SelectedTapLayers<'a, S>> {
    let quant = usize::from(quant);
    if let Some(PreparedTapColumn::SingleLayers { start, slots }) = column_plan
        && quant < NUM_QUANTIZATIONS
    {
        return Some(SelectedTapLayers {
            part: tap_part_for_note_type(kind),
            layers: TapLayers::Layers(skin.note_layers.get(start + quant)?),
            bindings: Some(CachedLayerSlice {
                groups: &[],
                slots: std::slice::from_ref(&slots[quant]),
            }),
            slot_index: None,
        });
    }
    let kind_index = match kind {
        NoteType::Tap => 0,
        NoteType::Lift => 1,
        NoteType::Fake => 2,
        _ => return None,
    };
    let (recipe, bindings, slot_index) = if let Some((plan, PreparedTapColumn::Choices(lane))) =
        plan.zip(column_plan)
        && quant < NUM_QUANTIZATIONS
    {
        let replacement = if flags != 0 && kind != NoteType::Fake {
            lane.replacement
                .as_ref()
                .and_then(|choices| choices[usize::from(flags & 3)])
        } else {
            None
        };
        let recipe = replacement.or_else(|| lane.regular[kind_index][quant])?;
        match recipe.binding {
            TapBinding::Layers(index) => (recipe, Some(plan.layers.get(index)), None),
            TapBinding::Slot(index) => (recipe, None, Some(index)),
            TapBinding::Unbound => (recipe, None, None),
        }
    } else {
        let recipe = replacement_tap(skin, column, kind, flags)
            .or_else(|| regular_tap(skin, column, kind, quant))?;
        (recipe, None, None)
    };
    Some(SelectedTapLayers {
        part: recipe.part,
        layers: recipe.asset.resolve(skin, column)?,
        bindings,
        slot_index,
    })
}

fn regular_tap<S>(
    skin: &NoteskinRuntime<S>,
    column: usize,
    kind: NoteType,
    quant: usize,
) -> Option<TapRecipe> {
    let index = column * NUM_QUANTIZATIONS + quant;
    let asset = if kind == NoteType::Lift && index < skin.lift_note_layers.len() {
        TapAsset::LiftLayers(index)
    } else if index < skin.note_layers.len() {
        TapAsset::Layers(index)
    } else if index < skin.notes.len() {
        TapAsset::Slot(index)
    } else {
        return None;
    };
    Some(TapRecipe {
        asset,
        part: tap_part_for_note_type(kind),
        binding: TapBinding::Unbound,
    })
}

fn replacement_tap<S>(
    skin: &NoteskinRuntime<S>,
    column: usize,
    kind: NoteType,
    flags: u8,
) -> Option<TapRecipe> {
    let metrics = &skin.note_display_metrics;
    let replacement = tap_replacement_head(
        kind,
        flags & 1 != 0,
        flags & 2 != 0,
        metrics.draw_hold_head_for_taps_on_same_row,
        metrics.draw_roll_head_for_taps_on_same_row,
        metrics.tap_hold_roll_on_row_means_hold,
    )?;
    let roll = replacement.is_roll;
    let hold = skin.hold_visuals_for_col(column, roll);
    let asset = if hold.head_inactive_layers.is_some() {
        TapAsset::HeadLayers {
            roll,
            active: false,
        }
    } else if hold.head_active_layers.is_some() {
        TapAsset::HeadLayers { roll, active: true }
    } else if hold.head_inactive.is_some() {
        TapAsset::HeadSlot {
            roll,
            active: false,
        }
    } else if hold.head_active.is_some() {
        TapAsset::HeadSlot { roll, active: true }
    } else {
        return None;
    };
    Some(TapRecipe {
        asset,
        part: replacement.part,
        binding: TapBinding::Unbound,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct CachedLayerSlice<'a> {
    /// An empty list means each layer owns its draw boundary.
    pub groups: &'a [usize],
    slots: &'a [Option<SlotCacheIndex>],
}

impl CachedLayerSlice<'_> {
    #[inline]
    pub(crate) fn slot(self, layer: usize) -> Option<SlotCacheIndex> {
        self.slots[layer]
    }
}

struct LayerBinding {
    slots: Range<usize>,
    groups: Range<usize>,
}

#[derive(Default)]
struct LayerBindings {
    by_slice: FxHashMap<(usize, usize), usize>,
    slices: Vec<LayerBinding>,
    slots: Vec<Option<SlotCacheIndex>>,
    ends: Vec<usize>,
}

impl LayerBindings {
    fn register<S: NoteskinSlot>(
        &mut self,
        slots: &[S],
        slot_index: &mut impl FnMut(&S) -> Option<SlotCacheIndex>,
    ) -> usize {
        *self
            .by_slice
            .entry((slots.as_ptr() as usize, slots.len()))
            .or_insert_with(|| {
                let slot_start = self.slots.len();
                self.slots.extend(slots.iter().map(slot_index));

                let group_start = self.ends.len();
                if slots.len() > 1 {
                    let mut start = 0;
                    while start < slots.len() {
                        start = model_layer_group_end(slots, start);
                        self.ends.push(start);
                    }
                    if self.ends.len() - group_start == slots.len() {
                        self.ends.truncate(group_start);
                    }
                }

                let index = self.slices.len();
                self.slices.push(LayerBinding {
                    slots: slot_start..self.slots.len(),
                    groups: group_start..self.ends.len(),
                });
                index
            })
    }

    #[inline]
    fn index<S>(&self, slots: &[S]) -> Option<usize> {
        self.by_slice
            .get(&(slots.as_ptr() as usize, slots.len()))
            .copied()
    }

    #[inline]
    fn get(&self, index: usize) -> CachedLayerSlice<'_> {
        let binding = &self.slices[index];
        CachedLayerSlice {
            slots: &self.slots[binding.slots.clone()],
            groups: &self.ends[binding.groups.clone()],
        }
    }
}

#[inline]
pub(crate) fn model_layer_group_end<S: NoteskinSlot>(slots: &[S], start: usize) -> usize {
    let mut end = start + 1;
    if let Some(actor) = slots[start].model_actor_id() {
        while end < slots.len() && slots[end].model_actor_id() == Some(actor) {
            end += 1;
        }
    }
    end
}
