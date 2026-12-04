#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveInputSlot {
    pub source: InputSource,
    pub input_slot: u32,
    pub lane_mask: LaneMask,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaneInputUpdate {
    pub was_down: bool,
    pub is_down: bool,
    pub slot_was_down: bool,
    pub slot_table_full: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum GameplayInputDrain {
    /// Deterministic callers deliver input directly, without a live queue.
    #[default]
    Direct,
    /// Live input is tracked, but no usable drain boundary is available.
    Pending,
    /// The raw host time through which the shell has drained live input.
    Drained(u64),
}

#[derive(Clone, Copy, Debug)]
struct GameplayInputDrainTiming {
    lag_music_ns: SongTimeNs,
    seconds_per_second: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GameplayInputSettlementKey {
    debounce_bits: u32,
    audio_rate_bits: u32,
    step_resolution_distance_ns: SongTimeNs,
    players: usize,
    press_windows: [[SongTimeNs; 2]; MAX_PLAYERS],
}

#[derive(Clone, Copy)]
struct GameplayInputSettlement {
    key: GameplayInputSettlementKey,
    margin_ns: SongTimeNs,
    debounce_music_ns: SongTimeNs,
}

impl GameplayInputSettlement {
    #[cold]
    fn new(key: GameplayInputSettlementKey) -> Self {
        let press_reach_ns = key.press_windows[..key.players]
            .iter()
            .map(|&[tap, mine]| tap.max(mine))
            .max()
            .unwrap_or(0);
        // Tap misses and mine avoids share ITG's late-resolution distance,
        // which ordinarily leaves ample time for a debounced press to arrive.
        let margin_ns = key
            .step_resolution_distance_ns
            .saturating_sub(press_reach_ns);
        let debounce = Duration::try_from_secs_f32(clamp_input_debounce_seconds(f32::from_bits(
            key.debounce_bits,
        )))
        .unwrap_or_default();
        let debounce_music_ns = clamp_song_time_ns(scaled_song_delta_ns(
            debounce.as_nanos() as i128,
            f32::from_bits(key.audio_rate_bits),
        ));
        Self {
            key,
            margin_ns,
            debounce_music_ns,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GameplayInputState {
    pub prev_inputs: [bool; MAX_COLS],
    // Keep timestamp updates paired with held-miss scan invalidation.
    lane_pressed_since_ns: [Option<SongTimeNs>; MAX_COLS],
    held_miss_press_changes: LaneMask,
    /// InputFilter GetSecsHeld snapshot: age of the reported physical transition.
    pub input_age_seconds: [f32; MAX_COLS],
    /// Current InputFilter down state, including input held before Player load.
    pub physical_pressed_lane_mask: Option<LaneMask>,
    drain: GameplayInputDrain,
    /// Transport lag and rate from the same song-clock snapshot.
    drain_timing: Option<GameplayInputDrainTiming>,
    replay_input_ages: ReplayInputAgeState,
    active_slots: ActiveInputSlots,
    lane_counts: [u16; MAX_COLS],
    // Bit `i` is set exactly when `lane_counts[i] != 0`; `update_slot` owns both.
    pressed_lane_mask: LaneMask,
}

impl Default for GameplayInputState {
    fn default() -> Self {
        Self {
            prev_inputs: [false; MAX_COLS],
            lane_pressed_since_ns: [None; MAX_COLS],
            held_miss_press_changes: 0,
            input_age_seconds: [0.0; MAX_COLS],
            physical_pressed_lane_mask: None,
            drain: GameplayInputDrain::Direct,
            drain_timing: None,
            replay_input_ages: ReplayInputAgeState::default(),
            active_slots: ActiveInputSlots::default(),
            lane_counts: [0; MAX_COLS],
            pressed_lane_mask: 0,
        }
    }
}

impl GameplayInputState {
    #[inline(always)]
    #[must_use]
    pub fn lane_is_pressed(&self, col: usize) -> bool {
        self.lane_counts.get(col).copied().unwrap_or(0) != 0
    }

    #[inline(always)]
    #[must_use]
    pub const fn lane_counts(&self) -> &[u16; MAX_COLS] {
        &self.lane_counts
    }

    #[inline(always)]
    #[must_use]
    pub const fn pressed_lane_mask(&self) -> LaneMask {
        self.pressed_lane_mask
    }

    #[inline(always)]
    #[must_use]
    pub fn slot_lane_is_down(&self, lane_idx: usize, source: InputSource, input_slot: u32) -> bool {
        self.active_slots
            .slot_lane_is_down(lane_idx, source, input_slot)
    }

    #[inline(always)]
    pub(crate) fn prepare_slot_update(
        &self,
        lane_idx: usize,
        source: InputSource,
        input_slot: u32,
    ) -> PreparedInputSlotUpdate {
        self.active_slots.prepare(lane_idx, source, input_slot)
    }

    #[inline(always)]
    pub(crate) fn update_prepared_slot(
        &mut self,
        prepared: PreparedInputSlotUpdate,
        pressed: bool,
    ) -> LaneInputUpdate {
        let lane_idx = prepared.lane_idx();
        let update = self
            .active_slots
            .update_prepared(&mut self.lane_counts, prepared, pressed);
        self.update_pressed_lane_mask(lane_idx, update.is_down);
        update
    }

    #[inline(always)]
    pub fn update_slot(
        &mut self,
        lane_idx: usize,
        source: InputSource,
        input_slot: u32,
        pressed: bool,
    ) -> LaneInputUpdate {
        let prepared = self.prepare_slot_update(lane_idx, source, input_slot);
        self.update_prepared_slot(prepared, pressed)
    }

    #[inline(always)]
    const fn update_pressed_lane_mask(&mut self, lane_idx: usize, is_down: bool) {
        if lane_idx < MAX_COLS {
            let bit = input_lane_bit(lane_idx);
            if is_down {
                self.pressed_lane_mask |= bit;
            } else {
                self.pressed_lane_mask &= !bit;
            }
        }
    }

    #[inline(always)]
    pub fn press_lane(&mut self, lane_idx: usize, event_music_time_ns: SongTimeNs) {
        if let Some(slot) = self.lane_pressed_since_ns.get_mut(lane_idx) {
            if slot.is_none_or(|previous| event_music_time_ns < previous) {
                self.held_miss_press_changes |= input_lane_bit(lane_idx);
            }
            *slot = Some(event_music_time_ns);
        }
    }

    #[inline]
    fn take_held_miss_press_changes(&mut self) -> LaneMask {
        std::mem::take(&mut self.held_miss_press_changes)
    }

    #[inline(always)]
    pub fn release_lane(&mut self, lane_idx: usize) {
        if let Some(slot) = self.lane_pressed_since_ns.get_mut(lane_idx) {
            *slot = None;
        }
    }

    #[inline(always)]
    pub fn reset_live_state(&mut self) {
        self.prev_inputs.fill(false);
        self.lane_pressed_since_ns.fill(None);
        self.held_miss_press_changes = 0;
        self.input_age_seconds.fill(0.0);
        self.physical_pressed_lane_mask = None;
        if self.drain != GameplayInputDrain::Direct {
            self.drain = GameplayInputDrain::Pending;
        }
        self.drain_timing = None;
        self.replay_input_ages.clear();
        self.active_slots.clear();
        self.lane_counts.fill(0);
        self.pressed_lane_mask = 0;
    }
}
