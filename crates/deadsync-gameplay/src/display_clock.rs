/// The shown song time jumps instead of holding when the clock lands more
/// than this far from it: a seek, a restart or a stall, not an estimate that
/// slipped.
const DISPLAY_CLOCK_RESET_ERROR_S: f32 = 0.100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayClockDiagEventKind {
    /// The clock moved past the reset limit, so the display jumped to it.
    ResetJump,
    /// The clock stepped back slightly, so the display holds still.
    HoldStart,
}

impl std::fmt::Display for DisplayClockDiagEventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self {
            Self::ResetJump => "reset_jump",
            Self::HoldStart => "hold_start",
        };
        f.write_str(label)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DisplayClockStepEvent {
    pub kind: DisplayClockDiagEventKind,
    pub target_time_sec: f32,
    pub previous_time_sec: f32,
    pub current_time_sec: f32,
    pub error_seconds: f32,
    pub step_seconds: f32,
    pub limit_seconds: f32,
}

const DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT: usize = 32;
static DISPLAY_CLOCK_STUTTER_DIAG_TRIGGER_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
pub struct DisplayClockDiagEvent {
    pub at_host_nanos: u64,
    pub kind: DisplayClockDiagEventKind,
    pub target_time_sec: f32,
    pub previous_time_sec: f32,
    pub current_time_sec: f32,
    pub error_seconds: f32,
    pub step_seconds: f32,
    pub limit_seconds: f32,
}

impl DisplayClockDiagEvent {
    #[inline(always)]
    const fn empty() -> Self {
        Self {
            at_host_nanos: 0,
            kind: DisplayClockDiagEventKind::ResetJump,
            target_time_sec: 0.0,
            previous_time_sec: 0.0,
            current_time_sec: 0.0,
            error_seconds: 0.0,
            step_seconds: 0.0,
            limit_seconds: 0.0,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn from_step_event(at_host_nanos: u64, event: DisplayClockStepEvent) -> Self {
        Self {
            at_host_nanos,
            kind: event.kind,
            target_time_sec: event.target_time_sec,
            previous_time_sec: event.previous_time_sec,
            current_time_sec: event.current_time_sec,
            error_seconds: event.error_seconds,
            step_seconds: event.step_seconds,
            limit_seconds: event.limit_seconds,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DisplayClockDiagRing {
    events: [DisplayClockDiagEvent; DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT],
    cursor: usize,
    len: usize,
    last_trigger_seq: u64,
}

impl Default for DisplayClockDiagRing {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayClockDiagRing {
    #[inline(always)]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            events: [DisplayClockDiagEvent::empty(); DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT],
            cursor: 0,
            len: 0,
            last_trigger_seq: 0,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn last_trigger_seq(&self) -> u64 {
        self.last_trigger_seq
    }

    #[inline(always)]
    pub fn push(&mut self, event: DisplayClockDiagEvent) {
        self.events[self.cursor] = event;
        self.cursor = (self.cursor + 1) % DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT;
        self.len = self
            .len
            .saturating_add(1)
            .min(DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT);
        self.last_trigger_seq =
            DISPLAY_CLOCK_STUTTER_DIAG_TRIGGER_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    }

    pub fn collect_recent(
        &self,
        now_host_nanos: u64,
        window_ns: u64,
        out: &mut Vec<DisplayClockDiagEvent>,
    ) {
        let start = self
            .cursor
            .saturating_add(DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT)
            .saturating_sub(self.len)
            % DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT;
        for i in 0..self.len {
            let event = self.events[(start + i) % DISPLAY_CLOCK_STUTTER_DIAG_EVENT_COUNT];
            if event.at_host_nanos == 0 {
                continue;
            }
            if now_host_nanos.saturating_sub(event.at_host_nanos) <= window_ns {
                out.push(event);
            }
        }
    }
}

#[inline(always)]
pub fn apply_chart_attacks_transforms(
    notes: &mut Vec<Note>,
    note_ranges: &mut [(usize, usize); MAX_PLAYERS],
    gameplay_charts: &[Arc<GameplayChartData>; MAX_PLAYERS],
    cols_per_player: usize,
    num_players: usize,
    player_attack_modes: &[GameplayAttackMode; MAX_PLAYERS],
    timing_players: &[Arc<TimingData>; MAX_PLAYERS],
    base_seed: u64,
    song_length_seconds: f32,
    course_modifiers: Option<&str>,
) {
    if let Some(modifiers) = course_modifiers.filter(|mods| !mods.trim().is_empty()) {
        let course_attack = format!(
            "TIME=-1000000:LEN={}:MODS={modifiers}",
            song_length_seconds.max(0.0) + 2_000_000.0
        );
        let players = std::array::from_fn(|player| ChartAttackTransformPlayer {
            chart_attacks: Some(course_attack.as_str()),
            attack_mode: GameplayAttackMode::On,
            timing_player: timing_players[player].as_ref(),
        });
        apply_chart_attack_transforms(
            notes,
            note_ranges,
            cols_per_player,
            num_players,
            &players,
            base_seed,
            song_length_seconds,
        );
    }
    let players = std::array::from_fn(|player| ChartAttackTransformPlayer {
        chart_attacks: gameplay_charts[player].chart_attacks.as_deref(),
        attack_mode: player_attack_modes[player],
        timing_player: timing_players[player].as_ref(),
    });
    apply_chart_attack_transforms(
        notes,
        note_ranges,
        cols_per_player,
        num_players,
        &players,
        base_seed,
        song_length_seconds,
    );
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DisplayClockHealth {
    /// The song clock minus the shown time; negative while the display holds.
    pub error_seconds: f32,
    /// The display is holding until the clock passes the shown time again.
    pub catching_up: bool,
}

/// The song time a frame shows: the song clock read at the time the frame
/// reaches the screen. When that estimate slips back by less than the reset
/// limit, the picture holds still instead of running backwards.
#[derive(Clone, Copy, Debug)]
pub struct DisplayClock {
    shown_ns: SongTimeNs,
    target_ns: SongTimeNs,
    holding: bool,
}

impl DisplayClock {
    #[inline(always)]
    #[must_use]
    pub const fn new(time_ns: SongTimeNs) -> Self {
        Self {
            shown_ns: time_ns,
            target_ns: time_ns,
            holding: false,
        }
    }

    #[inline(always)]
    pub const fn reset(&mut self, time_ns: SongTimeNs) -> SongTimeNs {
        self.shown_ns = time_ns;
        self.target_ns = time_ns;
        self.holding = false;
        time_ns
    }

    #[inline(always)]
    #[must_use]
    pub fn health(self) -> DisplayClockHealth {
        DisplayClockHealth {
            error_seconds: song_time_ns_span_seconds(
                i128::from(self.target_ns) - i128::from(self.shown_ns),
            ),
            catching_up: self.holding,
        }
    }

    /// Shows `target_ns`, the song clock at this frame's present time, and
    /// returns the time to draw.
    pub fn step(
        &mut self,
        target_ns: SongTimeNs,
        seconds_per_second: f32,
        first_update: bool,
        mut note_event: impl FnMut(DisplayClockStepEvent),
    ) -> SongTimeNs {
        self.target_ns = target_ns;
        if first_update || song_time_ns_invalid(self.shown_ns) || song_time_ns_invalid(target_ns) {
            return self.reset(target_ns);
        }
        let previous_ns = self.shown_ns;
        let step_ns = i128::from(target_ns) - i128::from(previous_ns);
        let limit_ns = i128::from(scaled_song_time_ns(
            DISPLAY_CLOCK_RESET_ERROR_S,
            normalized_song_rate(seconds_per_second),
        ));
        if step_ns.abs() > limit_ns {
            note_event(display_clock_step_event(
                DisplayClockDiagEventKind::ResetJump,
                target_ns,
                previous_ns,
                target_ns,
                step_ns,
                step_ns,
                limit_ns,
            ));
            return self.reset(target_ns);
        }
        if step_ns >= 0 {
            self.shown_ns = target_ns;
            self.holding = false;
            return target_ns;
        }
        if !self.holding {
            note_event(display_clock_step_event(
                DisplayClockDiagEventKind::HoldStart,
                target_ns,
                previous_ns,
                previous_ns,
                step_ns,
                0,
                limit_ns,
            ));
        }
        self.holding = true;
        previous_ns
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GameplayDisplayClockState {
    clock: DisplayClock,
    diag: DisplayClockDiagRing,
}

impl GameplayDisplayClockState {
    #[inline(always)]
    #[must_use]
    pub const fn new(time_ns: SongTimeNs) -> Self {
        Self {
            clock: DisplayClock::new(time_ns),
            diag: DisplayClockDiagRing::new(),
        }
    }

    #[inline(always)]
    pub const fn reset(&mut self, time_ns: SongTimeNs) -> SongTimeNs {
        self.clock.reset(time_ns)
    }

    #[inline(always)]
    #[must_use]
    pub fn health(self) -> DisplayClockHealth {
        self.clock.health()
    }

    #[inline(always)]
    #[must_use]
    pub const fn diag_trigger_seq(&self) -> u64 {
        self.diag.last_trigger_seq()
    }

    #[inline(always)]
    pub fn collect_diag_events(
        &self,
        now_host_nanos: u64,
        window_ns: u64,
        out: &mut Vec<DisplayClockDiagEvent>,
    ) {
        self.diag.collect_recent(now_host_nanos, window_ns, out);
    }

    /// Shows the song clock at `present_host_nanos`, the host time this
    /// frame reaches the screen; `target_ns` is the clock read at that time.
    #[inline(always)]
    pub fn step(
        &mut self,
        present_host_nanos: u64,
        target_ns: SongTimeNs,
        seconds_per_second: f32,
        first_update: bool,
        diag_enabled: bool,
    ) -> SongTimeNs {
        let diag = &mut self.diag;
        self.clock
            .step(target_ns, seconds_per_second, first_update, |event| {
                if diag_enabled && present_host_nanos != 0 {
                    diag.push(DisplayClockDiagEvent::from_step_event(
                        present_host_nanos,
                        event,
                    ));
                }
            })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameplayBeatPhaseState {
    is_in_freeze: bool,
    is_in_delay: bool,
}

impl GameplayBeatPhaseState {
    #[inline(always)]
    #[must_use]
    pub const fn new(is_in_freeze: bool, is_in_delay: bool) -> Self {
        Self {
            is_in_freeze,
            is_in_delay,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn is_in_freeze(&self) -> bool {
        self.is_in_freeze
    }

    #[inline(always)]
    #[must_use]
    pub const fn is_in_delay(&self) -> bool {
        self.is_in_delay
    }

    #[inline(always)]
    #[must_use]
    pub const fn paused(&self) -> bool {
        self.is_in_freeze || self.is_in_delay
    }

    #[inline(always)]
    pub const fn set(&mut self, is_in_freeze: bool, is_in_delay: bool) {
        self.is_in_freeze = is_in_freeze;
        self.is_in_delay = is_in_delay;
    }
}

#[inline(always)]
fn display_clock_step_event(
    kind: DisplayClockDiagEventKind,
    target_time_ns: SongTimeNs,
    previous_time_ns: SongTimeNs,
    current_time_ns: SongTimeNs,
    error_ns: i128,
    step_ns: i128,
    limit_ns: i128,
) -> DisplayClockStepEvent {
    DisplayClockStepEvent {
        kind,
        target_time_sec: song_time_ns_to_seconds(target_time_ns),
        previous_time_sec: song_time_ns_to_seconds(previous_time_ns),
        current_time_sec: song_time_ns_to_seconds(current_time_ns),
        error_seconds: song_time_ns_span_seconds(error_ns),
        step_seconds: song_time_ns_span_seconds(step_ns),
        limit_seconds: song_time_ns_span_seconds(limit_ns),
    }
}
