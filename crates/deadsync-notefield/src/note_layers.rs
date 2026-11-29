use crate::holds::{tap_part_for_note_type, tap_replacement_head};
use deadsync_core::{input::MAX_COLS, note::NoteType};
use deadsync_noteskin::{NUM_QUANTIZATIONS, NoteAnimPart, NoteskinRuntime, NoteskinSlot};
use std::collections::HashMap;
use std::num::NonZeroUsize;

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
struct TapRecipe {
    asset: TapAsset,
    part: NoteAnimPart,
    group: Option<NonZeroUsize>,
}

pub(crate) enum PreparedTapColumn {
    // These lanes share a contiguous run of layers across all three note kinds.
    SingleLayers(usize),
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
    groups: LayerGroups,
}

impl NoteLayerPlan {
    pub(crate) fn new<S: NoteskinSlot>(skin: &NoteskinRuntime<S>) -> Self {
        let mut groups = LayerGroups::default();
        for layers in skin.note_layers.iter().chain(&skin.lift_note_layers) {
            groups.register(layers);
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
                groups.register(layers);
            }
        }
        for layers in &skin.mine_layers {
            groups.register(layers);
            if let Some(tail) = layers.get(1..) {
                groups.register(tail);
            }
        }
        let prepare = |column, recipe: Option<TapRecipe>| {
            let mut recipe = recipe?;
            if let Some(TapLayers::Layers(slots)) = recipe.asset.resolve(skin, column) {
                recipe.group = groups.index(slots).flatten();
            }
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
                    return PreparedTapColumn::SingleLayers(start);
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
        Self { columns, groups }
    }

    #[inline]
    pub(crate) fn column(&self, column: usize) -> Option<&PreparedTapColumn> {
        self.columns.get(column)
    }

    /// None indicates an unwarmed slice. An empty list means every layer owns
    /// its own draw boundary and can be emitted without scanning actor IDs.
    #[inline]
    pub(crate) fn groups_for<S>(&self, slots: &[S]) -> Option<&[usize]> {
        self.groups
            .index(slots)
            .map(|index| self.groups.ends(index))
    }
}

pub(crate) struct SelectedTapLayers<'a, S> {
    pub part: NoteAnimPart,
    pub layers: TapLayers<'a, S>,
    pub groups: Option<&'a [usize]>,
}

/// A missing plan or unusual quantization takes the same asset-resolution
/// path used to build the plan. Skin slots remain borrowed from the runtime.
/// The caller handles hold, roll, and mine notes before this selection.
#[inline]
pub(crate) fn select_tap_layers<'a, S>(
    skin: &'a NoteskinRuntime<S>,
    plan: Option<&'a NoteLayerPlan>,
    column_plan: Option<&PreparedTapColumn>,
    column: usize,
    kind: NoteType,
    quant: u8,
    flags: u8,
) -> Option<SelectedTapLayers<'a, S>> {
    let quant = usize::from(quant);
    if let Some(PreparedTapColumn::SingleLayers(start)) = column_plan
        && quant < NUM_QUANTIZATIONS
    {
        return Some(SelectedTapLayers {
            part: tap_part_for_note_type(kind),
            layers: TapLayers::Layers(skin.note_layers.get(start + quant)?),
            groups: Some(&[]),
        });
    }
    let kind_index = match kind {
        NoteType::Tap => 0,
        NoteType::Lift => 1,
        NoteType::Fake => 2,
        _ => return None,
    };
    let (recipe, groups) = if let Some((plan, PreparedTapColumn::Choices(lane))) =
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
        (recipe, Some(plan.groups.ends(recipe.group)))
    } else {
        let recipe = replacement_tap(skin, column, kind, flags)
            .or_else(|| regular_tap(skin, column, kind, quant))?;
        (recipe, None)
    };
    Some(SelectedTapLayers {
        part: recipe.part,
        layers: recipe.asset.resolve(skin, column)?,
        groups,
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
        group: None,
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
        group: None,
    })
}

#[derive(Default)]
struct LayerGroups {
    // A registered slice without shared Model materials needs no boundaries.
    by_slice: HashMap<(usize, usize), Option<NonZeroUsize>>,
    ends: Vec<Box<[usize]>>,
}

impl LayerGroups {
    fn register<S: NoteskinSlot>(&mut self, slots: &[S]) {
        if slots.len() <= 1 {
            return;
        }
        self.by_slice
            .entry((slots.as_ptr() as usize, slots.len()))
            .or_insert_with(|| {
                let mut start = 0;
                let mut ends = Vec::new();
                while start < slots.len() {
                    start = model_layer_group_end(slots, start);
                    ends.push(start);
                }
                (ends.len() < slots.len()).then(|| {
                    self.ends.push(ends.into_boxed_slice());
                    NonZeroUsize::new(self.ends.len()).expect("group just added")
                })
            });
    }

    #[inline]
    fn index<S>(&self, slots: &[S]) -> Option<Option<NonZeroUsize>> {
        if slots.len() <= 1 {
            Some(None)
        } else {
            self.by_slice
                .get(&(slots.as_ptr() as usize, slots.len()))
                .copied()
        }
    }

    #[inline]
    fn ends(&self, index: Option<NonZeroUsize>) -> &[usize] {
        index.map_or(&[], |index| &self.ends[index.get() - 1])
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
