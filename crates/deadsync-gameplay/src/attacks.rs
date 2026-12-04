#[derive(Clone, Debug, PartialEq)]
pub struct ChartAttackWindow {
    pub start_second: f32,
    pub len_seconds: f32,
    pub mods: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GameplayAttackMode {
    #[default]
    Off,
    On,
    Random,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AttackFlags {
    pub no_attack: f32,
    pub rand_attack: f32,
}

impl AttackFlags {
    pub const fn from_mode(mode: GameplayAttackMode) -> Self {
        Self {
            no_attack: if matches!(mode, GameplayAttackMode::Off) {
                1.0
            } else {
                0.0
            },
            rand_attack: if matches!(mode, GameplayAttackMode::Random) {
                1.0
            } else {
                0.0
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AttackFlagOverrides {
    pub no_attack: Option<f32>,
    pub rand_attack: Option<f32>,
}

impl AttackFlagOverrides {
    pub const fn any(self) -> bool {
        self.no_attack.is_some() || self.rand_attack.is_some()
    }
}

// PlayerOptions::Approach applies signed float targets, including tiny steps.
fn approach_attack_flags(
    current: &mut AttackFlagOverrides,
    target: AttackFlagOverrides,
    speed: AttackFlagOverrides,
    base: AttackFlags,
    clear_all: bool,
    delta: f32,
) {
    for (value, target, speed, base) in [
        (
            &mut current.no_attack,
            target.no_attack,
            speed.no_attack,
            base.no_attack,
        ),
        (
            &mut current.rand_attack,
            target.rand_attack,
            speed.rand_attack,
            base.rand_attack,
        ),
    ] {
        let mut actual = value.unwrap_or(base);
        let target_value = target.unwrap_or(if clear_all { 0.0 } else { base });
        if target.is_some() && speed.is_none() {
            actual = target_value;
        } else {
            approach_f32(
                &mut actual,
                target_value,
                delta.max(0.0) * speed.unwrap_or(1.0).max(0.0),
            );
        }
        *value = if target.is_none() && !clear_all && actual == base {
            None
        } else {
            Some(actual)
        };
    }
}

// PlayerOptions::Approach owns Tilt and Skew independently, even when a
// perspective alias writes both. An absent override starts at the profile.
fn approach_perspective_overrides(
    current: &mut PerspectiveOverrides,
    target: PerspectiveOverrides,
    speed: PerspectiveOverrides,
    base: PerspectiveEffects,
    clear_all: bool,
    delta: f32,
) {
    for (current, target, speed, base) in [
        (&mut current.tilt, target.tilt, speed.tilt, base.tilt),
        (&mut current.skew, target.skew, speed.skew, base.skew),
    ] {
        approach_attack_value(
            current,
            target.or(clear_all.then_some(0.0)),
            base,
            speed.or(clear_all.then_some(1.0)),
            delta,
            1.0,
        );
    }
}

pub const RANDOM_ATTACK_RUN_TIME_SECONDS: f32 = 6.0;
pub const RANDOM_ATTACK_OVERLAP_SECONDS: f32 = 0.5;
pub const RANDOM_ATTACK_START_SECONDS_INIT: f32 = -1.0;
pub const RANDOM_ATTACK_MIN_GAMEPLAY_SECONDS: f32 = 1.0;

// Mirrors ITGmania Data/RandomAttacks.txt categories for mods deadsync currently supports.
pub const RANDOM_ATTACK_MOD_POOL: [&str; 29] = [
    "0.5x",
    "1x",
    "1.5x",
    "2x",
    "boost",
    "brake",
    "wave",
    "expand",
    "drunk",
    "dizzy",
    "confusion",
    "65% mini",
    "20% flip",
    "30% invert",
    "30% tornado",
    "tipsy",
    "beat",
    "bumpy",
    "50% hidden",
    "50% sudden",
    "30% blink",
    "30% reverse",
    "reverse",
    "centered",
    "hallway",
    "space",
    "incoming",
    "overhead",
    "distant",
];

#[inline(always)]
pub fn chart_effects_from_profile<Profile: GameplayProfileData>(
    profile: &Profile,
) -> ChartAttackEffects {
    profile.chart_effects()
}

#[inline(always)]
pub fn perspective_effects_from_profile<Profile: GameplayProfileData>(
    profile: &Profile,
) -> PerspectiveEffects {
    profile.perspective_effects()
}

#[inline(always)]
#[must_use]
pub fn scroll_effects_from_flags(
    reverse: bool,
    split: bool,
    alternate: bool,
    cross: bool,
    centered: bool,
) -> ScrollEffects {
    ScrollEffects::from_flags(reverse, split, alternate, cross, centered)
}

#[inline(always)]
pub fn base_appearance_effects<Profile: GameplayProfileData>(
    profile: &Profile,
) -> AppearanceEffects {
    profile.appearance_effects()
}

#[inline(always)]
pub fn base_visual_effects<Profile: GameplayProfileData>(profile: &Profile) -> VisualEffects {
    profile.visual_effects()
}

#[inline(always)]
#[must_use]
pub fn build_attack_mask_windows_for_player(
    chart_attacks: Option<&str>,
    attack_mode: GameplayAttackMode,
    player: usize,
    base_seed: u64,
    song_length_seconds: f32,
) -> Vec<AttackMaskWindow> {
    build_attack_mask_windows_for_mode(
        chart_attacks,
        attack_mode,
        player,
        base_seed,
        song_length_seconds,
    )
}

#[inline(always)]
pub fn player_changes_chart<Profile: GameplayProfileData>(
    chart: &GameplayChartData,
    profile: &Profile,
) -> bool {
    player_chart_changes_for_options(
        profile.chart_effects().has_note_masks(),
        profile.turn_option(),
        chart.chart_attacks.as_deref(),
        profile.attack_mode(),
    )
}

#[inline]
fn find_attack_time(raw: &[u8], start: usize) -> Option<usize> {
    let raw = raw.get(start..)?;
    let mut windows = raw.windows(5);
    // Check the common immediate hit before setting up the byte search.
    if windows.next()?.eq_ignore_ascii_case(b"TIME=") {
        return Some(start);
    }
    if raw.len() > 32 {
        return find_attack_time_long(raw).map(|offset| start + offset);
    }
    windows
        .position(|window| window.eq_ignore_ascii_case(b"TIME="))
        .map(|offset| start + 1 + offset)
}

// Keep bulk-search setup out of the small immediate-hit path, including LTO.
#[inline(never)]
fn find_attack_time_long(raw: &[u8]) -> Option<usize> {
    let mut previous = raw[0].eq_ignore_ascii_case(&b't').then_some(0);
    for relative in memchr::memchr2_iter(b'T', b't', &raw[1..raw.len() - 4]) {
        let offset = relative + 1;
        if raw[offset + 1..offset + 5].eq_ignore_ascii_case(b"IME=") {
            return Some(offset);
        }
        // Dense false initials make repeated byte searches more expensive
        // than the original scalar scan. Resume after this rejected window.
        if previous.is_some_and(|previous| offset - previous <= 8) {
            return raw[offset + 1..]
                .windows(5)
                .position(|window| window.eq_ignore_ascii_case(b"TIME="))
                .map(|relative| offset + 1 + relative);
        }
        previous = Some(offset);
    }
    None
}

#[derive(Clone, Copy)]
struct BorrowedChartAttack<'a> {
    start_second: f32,
    len_seconds: f32,
    mods: &'a str,
}

impl BorrowedChartAttack<'_> {
    fn to_owned(self) -> ChartAttackWindow {
        ChartAttackWindow {
            start_second: self.start_second,
            len_seconds: self.len_seconds,
            mods: self.mods.to_string(),
        }
    }
}

struct ChartAttackChunks<'a> {
    raw: &'a str,
    next_start: Option<usize>,
}

impl<'a> ChartAttackChunks<'a> {
    fn new(raw: &'a str) -> Self {
        let raw = raw.trim();
        Self {
            raw,
            next_start: find_attack_time(raw.as_bytes(), 0),
        }
    }
}

impl<'a> Iterator for ChartAttackChunks<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.next_start?;
        let scan = start.saturating_add(5);
        let end = find_attack_time(self.raw.as_bytes(), scan).unwrap_or(self.raw.len());
        self.next_start = (end < self.raw.len()).then_some(end);
        Some(&self.raw[start..end])
    }
}

fn parse_chart_attack_chunk(chunk: &str) -> Option<BorrowedChartAttack<'_>> {
    let mut time = None;
    let mut len = None;
    let mut end_time = None;
    let mut mods = None;
    for part in chunk.split(':') {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().trim_end_matches(',').trim();
        if value.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("TIME") {
            time = value.parse::<f32>().ok();
        } else if key.eq_ignore_ascii_case("LEN") {
            len = value.parse::<f32>().ok();
        } else if key.eq_ignore_ascii_case("END") {
            end_time = value.parse::<f32>().ok();
        } else if key.eq_ignore_ascii_case("MODS") {
            mods = Some(value);
        }
    }

    let (Some(start_second), Some(mods)) = (time, mods) else {
        return None;
    };
    if !start_second.is_finite() || mods.is_empty() {
        return None;
    }
    let mut len_seconds = len.unwrap_or(0.0);
    if let Some(end_second) = end_time
        && end_second.is_finite()
    {
        len_seconds = end_second - start_second;
    }
    if !len_seconds.is_finite() || len_seconds < 0.0 {
        len_seconds = 0.0;
    }
    Some(BorrowedChartAttack {
        start_second,
        len_seconds,
        mods,
    })
}

#[must_use]
pub fn parse_chart_attack_windows(raw: &str) -> Vec<ChartAttackWindow> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let mut starts = Vec::with_capacity(8);
    let mut scan = 0usize;
    while let Some(start) = find_attack_time(raw.as_bytes(), scan) {
        starts.push(start);
        scan = start.saturating_add(5);
        if scan >= raw.len() {
            break;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (index, start) in starts.iter().copied().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(raw.len());
        if let Some(window) = parse_chart_attack_chunk(&raw[start..end]) {
            out.push(window.to_owned());
        }
    }
    out
}

#[inline(always)]
#[must_use]
pub const fn random_attack_seed(base_seed: u64, player: usize, attacks_len: usize) -> u64 {
    base_seed
        ^ (0xC2B2_AE3D_27D4_EB4F_u64.wrapping_mul(player as u64 + 1))
        ^ (attacks_len as u64).wrapping_mul(0x9E37_79B9_u64)
}

#[must_use]
pub fn build_random_attack_windows(
    song_length_seconds: f32,
    player: usize,
    base_seed: u64,
) -> Vec<ChartAttackWindow> {
    if !song_length_seconds.is_finite() || song_length_seconds <= 0.0 {
        return Vec::new();
    }
    let period = (RANDOM_ATTACK_RUN_TIME_SECONDS - RANDOM_ATTACK_OVERLAP_SECONDS).max(0.0);
    if period <= f32::EPSILON || RANDOM_ATTACK_MOD_POOL.is_empty() {
        return Vec::new();
    }
    let first_start =
        (period + RANDOM_ATTACK_START_SECONDS_INIT).max(RANDOM_ATTACK_MIN_GAMEPLAY_SECONDS);
    if first_start >= song_length_seconds {
        return Vec::new();
    }

    let max_windows = ((song_length_seconds - first_start) / period)
        .floor()
        .max(0.0) as usize
        + 1;
    let mut out = Vec::with_capacity(max_windows);
    let mut rng = TurnRng::new(random_attack_seed(base_seed, player, max_windows));
    let mut start = first_start;
    while start < song_length_seconds {
        let mod_idx = rng.gen_range(RANDOM_ATTACK_MOD_POOL.len());
        out.push(ChartAttackWindow {
            start_second: start,
            len_seconds: RANDOM_ATTACK_RUN_TIME_SECONDS,
            mods: RANDOM_ATTACK_MOD_POOL[mod_idx].to_string(),
        });
        start += period;
    }
    out
}

pub fn build_attack_windows_for_mode(
    chart_attacks: Option<&str>,
    attack_mode: GameplayAttackMode,
    player: usize,
    base_seed: u64,
    song_length_seconds: f32,
) -> Vec<ChartAttackWindow> {
    match attack_mode {
        GameplayAttackMode::Off => Vec::new(),
        GameplayAttackMode::On => chart_attacks
            .map(parse_chart_attack_windows)
            .unwrap_or_default()
            .into_iter()
            .map(|mut attack| {
                // Attack.h's ATTACK_STARTS_NOW is -10000 (the stale field
                // comment says -1). LaunchAttack anchors it to the reset
                // PlayerState music position before StartPlayingSong.
                if attack.start_second == -10000.0 { attack.start_second = 0.0; }
                attack
            })
            .collect(),
        GameplayAttackMode::Random => {
            build_random_attack_windows(song_length_seconds, player, base_seed)
        }
    }
}

pub fn build_attack_mask_windows_for_mode(
    chart_attacks: Option<&str>,
    attack_mode: GameplayAttackMode,
    player: usize,
    base_seed: u64,
    song_length_seconds: f32,
) -> Vec<AttackMaskWindow> {
    if attack_mode == GameplayAttackMode::On {
        let Some(raw) = chart_attacks else {
            return Vec::new();
        };
        let mut windows = Vec::new();
        for attack in ChartAttackChunks::new(raw).filter_map(parse_chart_attack_chunk) {
            if let Some(window) = attack_mask_window_from_values(
                attack.start_second,
                attack.len_seconds,
                parse_attack_mods(attack.mods),
            ) {
                if windows.is_empty() {
                    windows.reserve_exact(ChartAttackChunks::new(raw).count());
                }
                windows.push(window);
            }
        }
        return windows;
    }

    let attacks = build_attack_windows_for_mode(
        chart_attacks,
        attack_mode,
        player,
        base_seed,
        song_length_seconds,
    );
    build_attack_mask_windows(&attacks)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParsedAttackMods {
    pub insert_mask: u8,
    pub remove_mask: u8,
    pub holds_mask: u8,
    pub turn_option: GameplayTurnOption,
    pub clear_all: bool,
    pub accel: AccelOverrides,
    pub accel_speed: AccelOverrides,
    pub fail_type: Option<GameplayFailType>,
    pub attack_flags: AttackFlagOverrides,
    pub attack_flag_speed: AttackFlagOverrides,
    pub visual: VisualOverrides,
    pub visual_speed: VisualOverrides,
    pub appearance: AppearanceOverrides,
    pub appearance_speed: AppearanceOverrides,
    pub visibility: VisibilityOverrides,
    pub visibility_speed: VisibilityOverrides,
    pub scroll: ScrollOverrides,
    pub scroll_approach_speed: ScrollOverrides,
    pub perspective: PerspectiveOverrides,
    pub perspective_speed: PerspectiveOverrides,
    pub scroll_speed: Option<ScrollSpeedSetting>,
    pub mini_percent: Option<f32>,
    pub mini_speed: Option<f32>,
}

impl Default for ParsedAttackMods {
    fn default() -> Self {
        Self {
            insert_mask: 0,
            remove_mask: 0,
            holds_mask: 0,
            turn_option: GameplayTurnOption::None,
            clear_all: false,
            accel: AccelOverrides::default(),
            accel_speed: AccelOverrides::default(),
            fail_type: None,
            attack_flags: AttackFlagOverrides::default(),
            attack_flag_speed: AttackFlagOverrides::default(),
            visual: VisualOverrides::default(),
            visual_speed: VisualOverrides::default(),
            appearance: AppearanceOverrides::default(),
            appearance_speed: AppearanceOverrides::default(),
            visibility: VisibilityOverrides::default(),
            visibility_speed: VisibilityOverrides::default(),
            scroll: ScrollOverrides::default(),
            scroll_approach_speed: ScrollOverrides::default(),
            perspective: PerspectiveOverrides::default(),
            perspective_speed: PerspectiveOverrides::default(),
            scroll_speed: None,
            mini_percent: None,
            mini_speed: None,
        }
    }
}

impl ParsedAttackMods {
    #[inline(always)]
    #[must_use]
    pub fn has_chart_effect(self) -> bool {
        self.insert_mask != 0
            || self.remove_mask != 0
            || self.holds_mask != 0
            || self.turn_option != GameplayTurnOption::None
    }

    #[inline(always)]
    #[must_use]
    pub fn has_runtime_mask_effect(self) -> bool {
        self.clear_all
            || self.accel.any()
            || self.fail_type.is_some()
            || self.attack_flags.any()
            || self.visual.any()
            || self.appearance.any()
            || self.visibility.any()
            || self.scroll.any()
            || self.perspective.any()
            || self.scroll_speed.is_some()
            || self.mini_percent.is_some()
    }
}

#[must_use]
pub fn chart_attacks_enabled_for_mode(
    chart_attacks: Option<&str>,
    attack_mode: GameplayAttackMode,
) -> bool {
    match attack_mode {
        GameplayAttackMode::Off => false,
        GameplayAttackMode::On => chart_attacks.is_some_and(|raw| !raw.trim().is_empty()),
        GameplayAttackMode::Random => true,
    }
}

#[must_use]
pub fn player_chart_changes_for_options(
    has_uncommon_masks: bool,
    turn_option: GameplayTurnOption,
    chart_attacks: Option<&str>,
    attack_mode: GameplayAttackMode,
) -> bool {
    has_uncommon_masks
        || turn_option != GameplayTurnOption::None
        || chart_attacks_enabled_for_mode(chart_attacks, attack_mode)
}

pub fn begin_outro_attack_visual_clear(
    attacks_cleared_for_outro: &mut bool,
    num_players: usize,
    active_attack_visual: &[VisualOverrides; MAX_PLAYERS],
    outro_attack_visual: &mut [VisualOverrides; MAX_PLAYERS],
) {
    if *attacks_cleared_for_outro {
        return;
    }
    *attacks_cleared_for_outro = true;
    let player_count = num_players.min(MAX_PLAYERS);
    outro_attack_visual[..player_count].copy_from_slice(&active_attack_visual[..player_count]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackMaskClock {
    /// PlayerState updates before ScreenGameplay samples the next music position.
    NativePlayerState,
    /// Compiled Lua writes are evaluated at this frame's visible song position.
    LuaScreen,
}

impl AttackMaskClock {
    #[inline(always)]
    const fn sample(self, now: f32, native_attack_second: f32) -> f32 {
        match self {
            Self::NativePlayerState => native_attack_second,
            Self::LuaScreen => now,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackMaskWindow {
    pub clock: AttackMaskClock,
    pub start_second: f32,
    pub end_second: f32,
    pub sustain_end_second: f32,
    pub persist_after_end: bool,
    pub clear_all: bool,
    pub chart: ChartAttackEffects,
    pub accel: AccelOverrides,
    pub accel_speed: AccelOverrides,
    pub fail_type: Option<GameplayFailType>,
    pub attack_flags: AttackFlagOverrides,
    pub attack_flag_speed: AttackFlagOverrides,
    pub visual: VisualOverrides,
    pub visual_speed: VisualOverrides,
    pub appearance: AppearanceOverrides,
    pub appearance_speed: AppearanceOverrides,
    pub visibility: VisibilityOverrides,
    pub visibility_speed: VisibilityOverrides,
    pub scroll: ScrollOverrides,
    pub scroll_approach_speed: ScrollOverrides,
    pub perspective: PerspectiveOverrides,
    pub perspective_speed: PerspectiveOverrides,
    pub scroll_speed: Option<ScrollSpeedSetting>,
    pub mini_percent: Option<f32>,
    pub mini_mode: MiniAttackMode,
    pub mini_speed: Option<f32>,
}

#[must_use]
pub fn build_song_lua_constant_attack_mask_window(
    start_second: f32,
    end_second: f32,
    mods: &str,
) -> Option<AttackMaskWindow> {
    if end_second <= start_second {
        return None;
    }
    let mods = parse_song_lua_runtime_mods(mods);
    if !mods.has_runtime_mask_effect() {
        return None;
    }
    Some(AttackMaskWindow {
        clock: AttackMaskClock::LuaScreen,
        start_second,
        end_second,
        sustain_end_second: f32::MAX,
        persist_after_end: true,
        clear_all: mods.clear_all,
        chart: ChartAttackEffects::default(),
        accel: mods.accel,
        accel_speed: mods.accel_speed,
        fail_type: mods.fail_type,
        attack_flags: mods.attack_flags,
        attack_flag_speed: mods.attack_flag_speed,
        visual: mods.visual,
        visual_speed: mods.visual_speed,
        appearance: mods.appearance,
        appearance_speed: mods.appearance_speed,
        visibility: mods.visibility,
        visibility_speed: mods.visibility_speed,
        scroll: mods.scroll,
        scroll_approach_speed: mods.scroll_approach_speed,
        perspective: mods.perspective,
        perspective_speed: mods.perspective_speed,
        scroll_speed: mods.scroll_speed,
        mini_percent: mods.mini_percent,
        // PlayerOptions::Mini and FromString assign the Song value. The
        // profile already initialized that option before Lua construction.
        mini_mode: MiniAttackMode::Absolute,
        mini_speed: mods.mini_speed,
    })
}

#[must_use]
pub fn build_course_modifier_mask_window(modifiers: &str) -> Option<AttackMaskWindow> {
    let mods = parse_attack_mods(modifiers);
    if !mods.has_runtime_mask_effect() {
        return None;
    }
    Some(AttackMaskWindow {
        clock: AttackMaskClock::NativePlayerState,
        start_second: f32::MIN,
        end_second: f32::MAX,
        sustain_end_second: f32::MAX,
        persist_after_end: true,
        clear_all: mods.clear_all,
        chart: ChartAttackEffects::default(),
        accel: mods.accel,
        accel_speed: mods.accel_speed,
        fail_type: mods.fail_type,
        attack_flags: mods.attack_flags,
        attack_flag_speed: mods.attack_flag_speed,
        visual: mods.visual,
        visual_speed: mods.visual_speed,
        appearance: mods.appearance,
        appearance_speed: mods.appearance_speed,
        visibility: mods.visibility,
        visibility_speed: mods.visibility_speed,
        scroll: mods.scroll,
        scroll_approach_speed: mods.scroll_approach_speed,
        perspective: mods.perspective,
        perspective_speed: mods.perspective_speed,
        scroll_speed: mods.scroll_speed,
        mini_percent: mods.mini_percent,
        mini_mode: MiniAttackMode::Absolute,
        mini_speed: mods.mini_speed,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SongLuaEaseMaskTarget {
    AccelBoost,
    AccelBrake,
    AccelWave,
    AccelWavePeriod,
    AccelExpand,
    AccelExpandPeriod,
    AccelBoomerang,
    FailSetting,
    NoAttack,
    RandAttack,
    VisualModTimerType,
    VisualDizzyHolds,
    VisualZBuffer,
    VisualCosecant,
    VisualDrunk,
    VisualDrunkPeriod,
    VisualDrunkSpeed,
    VisualDrunkOffset,
    VisualDizzy,
    VisualTwirl,
    VisualRoll,
    VisualParabolaX,
    VisualAttenuateX,
    VisualParabolaY,
    VisualAttenuateY,
    VisualModTimerMult,
    VisualModTimerOffset,
    VisualBumpyX,
    VisualBumpyXOffset,
    VisualBumpyXPeriod,
    VisualTanBumpy,
    VisualTanBumpyOffset,
    VisualTanBumpyPeriod,
    VisualTanBumpyX,
    VisualTanBumpyXOffset,
    VisualTanBumpyXPeriod,
    VisualDrunkZ,
    VisualDrunkZOffset,
    VisualDrunkZSpeed,
    VisualDrunkZPeriod,
    VisualTanDrunk,
    VisualTanDrunkOffset,
    VisualTanDrunkSpeed,
    VisualTanDrunkPeriod,
    VisualTanDrunkZ,
    VisualTanDrunkZOffset,
    VisualTanDrunkZSpeed,
    VisualTanDrunkZPeriod,
    VisualDrawSize,
    VisualDrawSizeBack,
    VisualSquare,
    VisualDigital,
    VisualSquareOffset,
    VisualDigitalSteps,
    VisualDigitalOffset,
    VisualSquarePeriod,
    VisualDigitalPeriod,
    VisualSquareZ,
    VisualZigzag,
    VisualZigzagZ,
    VisualSquareZOffset,
    VisualZigzagOffset,
    VisualZigzagZOffset,
    VisualSquareZPeriod,
    VisualZigzagPeriod,
    VisualZigzagZPeriod,
    VisualXmode,
    VisualBounce,
    VisualBouncePeriod,
    VisualBounceOffset,
    VisualTornadoPeriod,
    VisualTornadoOffset,
    VisualParabolaZ,
    VisualAttenuateZ,
    VisualConfusion,
    VisualConfusionOffset,
    VisualConfusionXOffset,
    VisualConfusionOffsetColumn(usize),
    VisualConfusionXOffsetColumn(usize),
    VisualConfusionYOffsetColumn(usize),
    VisualFlip,
    VisualInvert,
    VisualTornado,
    VisualTipsy,
    VisualTipsySpeed,
    VisualTipsyOffset,
    VisualTiny,
    VisualBumpy,
    VisualBumpyOffset,
    VisualBumpyPeriod,
    VisualBumpyColumn(usize),
    VisualTinyColumn(usize),
    VisualMoveXColumn(usize),
    VisualMoveYColumn(usize),
    VisualMoveZColumn(usize),
    VisualPulseInner,
    VisualPulseOuter,
    VisualPulsePeriod,
    VisualBeatPeriod,
    VisualShrinkLinear,
    VisualShrinkMult,
    VisualBounceZ,
    VisualBounceZOffset,
    VisualBounceZPeriod,
    VisualDigitalZ,
    VisualDigitalZOffset,
    VisualDigitalZPeriod,
    VisualDigitalZSteps,
    VisualTornadoZ,
    VisualTornadoZOffset,
    VisualTornadoZPeriod,
    VisualSawtooth,
    VisualSawtoothPeriod,
    VisualSawtoothZ,
    VisualSawtoothZPeriod,
    VisualConfusionX,
    VisualConfusionY,
    VisualConfusionYOffset,
    VisualBeatOffset,
    VisualBeatMult,
    VisualBeatY,
    VisualBeatYOffset,
    VisualBeatYMult,
    VisualBeatYPeriod,
    VisualBeatZ,
    VisualBeatZOffset,
    VisualBeatZMult,
    VisualBeatZPeriod,
    VisualPulseOffset,
    VisualBeat,
    VisualRandomSpeed,
    AppearanceHidden,
    AppearanceHiddenOffset,
    AppearanceSudden,
    AppearanceSuddenOffset,
    AppearanceStealth,
    AppearanceStealthColumn(usize),
    AppearanceStealthType,
    AppearanceStealthPastReceptors,
    AppearanceBlink,
    AppearanceRandomVanish,
    VisibilityDark,
    VisibilityDarkColumn(usize),
    VisibilityBlind,
    VisibilityCover,
    ScrollReverse,
    ScrollSplit,
    ScrollAlternate,
    ScrollCross,
    ScrollCentered,
    PerspectiveTilt,
    PerspectiveSkew,
    ScrollSpeedX,
    ScrollSpeedC,
    ScrollSpeedM,
    MiniPercent,
    PlayerX,
    PlayerY,
    PlayerZ,
    PlayerRotationX,
    PlayerRotationZ,
    PlayerRotationY,
    PlayerSkewX,
    PlayerSkewY,
    PlayerZoom,
    PlayerZoomX,
    PlayerZoomY,
    PlayerZoomZ,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SongLuaEaseMaskWindow {
    /// Native option units per second for sampled Song-level targets.
    /// None applies the authored ease directly to Current.
    pub approach_speed: Option<f32>,
    pub start_second: f32,
    pub end_second: f32,
    pub sustain_end_second: f32,
    pub target: SongLuaEaseMaskTarget,
    pub from: f32,
    pub to: f32,
    pub easing: SongLuaEase,
    pub opt1: Option<f32>,
    pub opt2: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongLuaRuntimeEaseTarget<'a> {
    Mod(&'a str),
    Player(SongLuaEaseMaskTarget),
    Function,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SongLuaRuntimeEaseTargetOwned {
    Mod(String),
    Player(SongLuaEaseMaskTarget),
    Function,
}

pub trait SongLuaRuntimeEaseTargetLike {
    fn as_runtime_ease_target(&self) -> SongLuaRuntimeEaseTarget<'_>;
}

impl SongLuaRuntimeEaseTargetLike for SongLuaRuntimeEaseTarget<'_> {
    #[inline(always)]
    fn as_runtime_ease_target(&self) -> SongLuaRuntimeEaseTarget<'_> {
        *self
    }
}

impl SongLuaRuntimeEaseTargetLike for SongLuaRuntimeEaseTargetOwned {
    fn as_runtime_ease_target(&self) -> SongLuaRuntimeEaseTarget<'_> {
        match self {
            Self::Mod(target_name) => SongLuaRuntimeEaseTarget::Mod(target_name.as_str()),
            Self::Player(target) => SongLuaRuntimeEaseTarget::Player(*target),
            Self::Function => SongLuaRuntimeEaseTarget::Function,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongLuaRuntimeEaseAppend {
    Appended,
    Unsupported,
    Ignored,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SongLuaColumnOffsetWindowRuntime {
    pub column: usize,
    pub target: SongLuaColumnTransformTarget,
    pub start_second: f32,
    pub end_second: f32,
    pub sustain_end_second: f32,
    pub from_y: f32,
    pub to_y: f32,
    pub easing: SongLuaEase,
    pub opt1: Option<f32>,
    pub opt2: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SongLuaColumnTransformTarget {
    OffsetX,
    #[default]
    OffsetY,
    Zoom,
    RotationZ,
    PositionPoint {
        point: u8,
        axis: u8,
    },
    PositionEnabled,
    PositionBeatsPerT,
    PositionReceptorT,
    PositionSubtractBeat,
}

/// Immutable snapshot of an enabled column handler.
#[derive(Clone, Debug, PartialEq, bincode::Encode, bincode::Decode)]
pub struct SongLuaSplineData {
    /// Position mode replaces ArrowEffects. Offset mode adds to it.
    pub absolute: bool,
    pub coefficients: SongLuaSplineCoefficients,
    pub constant: bool,
    pub looping: bool,
    pub beats_per_t: f32,
    pub receptor_t: f32,
    pub subtract_song_beat: bool,
}

/// Solve native non-looping cubic coefficients at the load boundary.
pub fn solve_song_lua_spline(points: &[[f32; 3]]) -> Vec<[[f32; 4]; 3]> {
    SongLuaSplineSolver::default().solve(points).to_vec()
}

/// Load-lifetime spline workspace. A solve within retained capacity allocates
/// nothing; callers copy its borrowed coefficients into song-owned storage.
/// Buffers are released with the workspace, with no global cache or locking.
#[derive(Default)]
pub struct SongLuaSplineSolver {
    coefficients: Vec<[[f32; 4]; 3]>,
    factors: SplineFactors,
}

impl SongLuaSplineSolver {
    pub fn solve(&mut self, points: &[[f32; 3]]) -> &[[[f32; 4]; 3]] {
        self.solve_with_loop(points, false)
    }

    pub fn solve_with_loop(&mut self, points: &[[f32; 3]], looping: bool) -> &[[[f32; 4]; 3]] {
        solve_song_lua_spline_into(points, &mut self.coefficients, looping, &mut self.factors);
        &self.coefficients
    }
}

#[derive(Default)]
struct SplineFactors {
    shape: Option<(usize, bool)>,
    diagonals: Vec<f32>,
    multiples: Vec<f32>,
    right_column: Vec<f32>,
}

impl SplineFactors {
    fn prepare(&mut self, size: usize, looping: bool) {
        let shape = (size, looping);
        if self.shape == Some(shape) {
            return;
        }
        self.shape = Some(shape);
        let Self {
            diagonals,
            multiples,
            right_column,
            ..
        } = self;
        diagonals.clear();
        diagonals.resize(size, 4.0);
        if !looping {
            diagonals[0] = 2.0;
            diagonals[size - 1] = 2.0;
            multiples.clear();
            multiples.reserve(size);
            for i in 0..size - 1 {
                let reciprocal = 1.0 / diagonals[i];
                diagonals[i + 1] -= reciprocal;
                multiples.push(reciprocal);
            }
            multiples.push(1.0 / diagonals[size - 1]);
            return;
        }
        // CubicSpline.cpp's cyclic elimination, preserving its float order.
        right_column.clear();
        right_column.resize(size - 1, 0.0);
        right_column[0] = 1.0;
        right_column[size - 2] = 1.0;
        multiples.clear();
        multiples.reserve(3 * size - 3);
        for i in 0..size - 2 {
            let reciprocal = 1.0 / diagonals[i];
            diagonals[i + 1] -= reciprocal;
            right_column[i + 1] -= right_column[i] * reciprocal;
            multiples.push(reciprocal);
        }
        let reciprocal = 1.0 / diagonals[size - 2];
        diagonals[size - 1] -= right_column[size - 2] * reciprocal;
        multiples.push(reciprocal);
        for i in (1..size - 1).rev() {
            let reciprocal = 1.0 / diagonals[i];
            right_column[i - 1] -= right_column[i] * reciprocal;
            multiples.push(reciprocal);
        }
        let reciprocal = 1.0 / diagonals[0];
        right_column[0] -= right_column[1] * reciprocal;
        multiples.push(reciprocal);
        multiples.extend(right_column.iter().map(|value| value / diagonals[size - 1]));
    }
}

fn solve_song_lua_spline_into(
    points: &[[f32; 3]],
    out: &mut Vec<[[f32; 4]; 3]>,
    looping: bool,
    factors: &mut SplineFactors,
) {
    let size = points.len();
    out.clear();
    out.reserve_exact(size);
    out.resize(size, [[0.0; 4]; 3]);
    for (coefficients, point) in out.iter_mut().zip(points) {
        for axis in 0..3 {
            coefficients[axis][0] = point[axis];
        }
    }
    if size < 2 {
        return;
    }
    let active = std::array::from_fn::<_, 3, _>(|axis| {
        !points.iter().all(|point| point[axis] == points[0][axis])
    });
    if size == 2 {
        for axis in 0..3 {
            if active[axis] {
                out[0][axis][1] = points[1][axis] - points[0][axis];
                out[1][axis][1] = -out[0][axis][1];
            }
        }
        return;
    }
    if !active.iter().any(|&axis| axis) {
        return;
    }
    // The tridiagonal matrix depends on size and loop mode alone.
    factors.prepare(size, looping);
    let SplineFactors {
        diagonals,
        multiples,
        ..
    } = factors;
    if looping {
        for axis in 0..3 {
            if !active[axis] { continue; }
            for i in 0..size {
                let next = if i + 1 == size { 0 } else { i + 1 };
                let prior = if i == 0 { size - 1 } else { i - 1 };
                out[i][axis][1] = 3.0 * (points[next][axis] - points[prior][axis]);
            }
            for i in 0..size - 1 {
                out[i + 1][axis][1] -= out[i][axis][1] * multiples[i];
            }
            let mut next = size - 1;
            for i in (1..size - 1).rev() {
                out[i - 1][axis][1] -= out[i][axis][1] * multiples[next];
                next += 1;
            }
            out[size - 1][axis][1] -= out[0][axis][1] * multiples[next];
            next += 1;
            for i in 0..size - 1 {
                out[i][axis][1] -= out[size - 1][axis][1] * multiples[next];
                next += 1;
            }
            for i in 0..size {
                out[i][axis][1] /= diagonals[i];
            }
            for i in 0..size {
                let next = if i + 1 == size { 0 } else { i + 1 };
                let diff = points[next][axis] - points[i][axis];
                let slope = out[i][axis][1];
                let next_slope = out[next][axis][1];
                out[i][axis][2] = 3.0 * diff - 2.0 * slope - next_slope;
                out[i][axis][3] = 2.0 * -diff + slope + next_slope;
                for coefficient in &mut out[i][axis][1..] {
                    if coefficient.is_nan() { *coefficient = 0.0; }
                }
            }
        }
        return;
    }
    if active.iter().filter(|&&axis| axis).count() == 1 {
        let axis = active.iter().position(|&axis| axis).unwrap();
        // A single varying axis needs no inner axis loop. Keep its original
        // arithmetic order while still using output storage for the slopes.
        out[0][axis][1] = 3.0 * (points[1][axis] - points[0][axis]);
        for i in 1..size - 1 {
            out[i][axis][1] = 3.0 * (points[i + 1][axis] - points[i - 1][axis]);
        }
        out[size - 1][axis][1] = 3.0 * (points[size - 1][axis] - points[size - 2][axis]);
        for i in 0..size - 1 {
            let multiple = multiples[i];
            out[i + 1][axis][1] -= out[i][axis][1] * multiple;
        }
        for i in (1..size).rev() {
            out[i - 1][axis][1] -= out[i][axis][1] * multiples[i];
        }
        for i in 0..size {
            out[i][axis][1] /= diagonals[i];
        }
        for i in 0..size {
            let next = if i + 1 == size { 0 } else { i + 1 };
            let diff = points[next][axis] - points[i][axis];
            let slope = out[i][axis][1];
            let next_slope = out[next][axis][1];
            out[i][axis][2] = 3.0 * diff - 2.0 * slope - next_slope;
            out[i][axis][3] = -2.0 * diff + slope + next_slope;
        }
        return;
    }
    for axis in 0..3 {
        if !active[axis] {
            continue;
        }
        out[0][axis][1] = 3.0 * (points[1][axis] - points[0][axis]);
        for i in 1..size - 1 {
            out[i][axis][1] = 3.0 * (points[i + 1][axis] - points[i - 1][axis]);
        }
        out[size - 1][axis][1] = 3.0 * (points[size - 1][axis] - points[size - 2][axis]);
    }
    for i in 0..size - 1 {
        let multiple = multiples[i];
        for axis in 0..3 {
            if active[axis] {
                out[i + 1][axis][1] -= out[i][axis][1] * multiple;
            }
        }
    }
    for i in (1..size).rev() {
        let multiple = multiples[i];
        for axis in 0..3 {
            if active[axis] {
                out[i - 1][axis][1] -= out[i][axis][1] * multiple;
            }
        }
    }
    for i in 0..size {
        for axis in 0..3 {
            if active[axis] {
                out[i][axis][1] /= diagonals[i];
            }
        }
    }
    for i in 0..size {
        let next = if i + 1 == size { 0 } else { i + 1 };
        for axis in 0..3 {
            if active[axis] {
                let diff = points[next][axis] - points[i][axis];
                let slope = out[i][axis][1];
                let next_slope = out[next][axis][1];
                out[i][axis][2] = 3.0 * diff - 2.0 * slope - next_slope;
                out[i][axis][3] = -2.0 * diff + slope + next_slope;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, bincode::Encode, bincode::Decode)]
pub struct SongLuaColumnSplineFrame {
    pub second: f32,
    /// Disabled handlers have no curve.
    pub position: Option<SongLuaSplineData>,
    pub rotation: Option<SongLuaSplineData>,
    pub zoom: Option<SongLuaSplineData>,
}

/// Immutable curves shared with the notefield. Baked tracks retain changed
/// reference frames; Runtime publishes its latest frame per lane.
/// A query does one binary search per lane, then constant-time note sampling.
#[derive(Clone, Debug, PartialEq, bincode::Encode, bincode::Decode)]
pub struct SongLuaColumnSplineTrack {
    pub player: usize,
    pub column: usize,
    pub time_offset: f32,
    pub frames: std::sync::Arc<[SongLuaColumnSplineFrame]>,
}

impl SongLuaColumnSplineTrack {
    pub fn at_second(&self, second: f32) -> Option<&SongLuaColumnSplineFrame> {
        if !second.is_finite() {
            return None;
        }
        let index = self
            .frames
            .partition_point(|frame| frame.second + self.time_offset <= second + 1e-5);
        index.checked_sub(1).map(|index| &self.frames[index])
    }
}

impl SongLuaSplineData {
    pub fn view(&self) -> SongLuaPositionSpline<'_> {
        SongLuaPositionSpline {
            enabled: true,
            absolute: self.absolute,
            coefficients: self.coefficients.view(),
            constant: self.constant,
            looping: self.looping,
            points: std::array::from_fn(|point| {
                std::array::from_fn(|axis| {
                    self.coefficients.view()
                        .get(point)
                        .map_or(0.0, |value| value[axis][0])
                })
            }),
            beats_per_t: self.beats_per_t,
            receptor_t: self.receptor_t,
            subtract_song_beat: self.subtract_song_beat,
        }
    }
}

/// Frame-local spline view, including legacy two-point Offset windows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongLuaPositionSpline<'a> {
    pub enabled: bool,
    pub absolute: bool,
    pub coefficients: SongLuaSplineCoefficientView<'a>,
    pub constant: bool,
    pub looping: bool,
    pub points: [[f32; 3]; 2],
    pub beats_per_t: f32,
    pub receptor_t: f32,
    pub subtract_song_beat: bool,
}

impl Default for SongLuaPositionSpline<'_> {
    fn default() -> Self {
        Self {
            enabled: false,
            absolute: false,
            coefficients: SongLuaSplineCoefficientView::Dense(&[]),
            constant: true,
            looping: false,
            points: [[0.0; 3]; 2],
            beats_per_t: 1.0,
            receptor_t: 0.0,
            subtract_song_beat: true,
        }
    }
}

impl SongLuaPositionSpline<'_> {
    pub fn set(&mut self, target: SongLuaColumnTransformTarget, value: f32) {
        use SongLuaColumnTransformTarget::*;
        match target {
            PositionPoint { point, axis } => {
                if let Some(component) = self
                    .points
                    .get_mut(usize::from(point))
                    .and_then(|point| point.get_mut(usize::from(axis)))
                {
                    *component = value;
                }
            }
            PositionEnabled => self.enabled = value > 0.0,
            PositionBeatsPerT => self.beats_per_t = value,
            PositionReceptorT => self.receptor_t = value,
            PositionSubtractBeat => self.subtract_song_beat = value > 0.5,
            _ => {}
        }
    }

    pub fn receptor(self, song_beat: f32) -> [f32; 3] {
        self.at_t(if self.subtract_song_beat {
            self.receptor_t
        } else {
            song_beat / self.beats_per_t
        })
        .0
    }

    pub fn sample(self, song_beat: f32, note_beat: f32) -> ([f32; 3], [f32; 3]) {
        let t = if self.subtract_song_beat {
            (note_beat - song_beat) / self.beats_per_t - self.receptor_t
        } else {
            note_beat / self.beats_per_t
        };
        self.at_t(t)
    }

    fn at_t(self, t: f32) -> ([f32; 3], [f32; 3]) {
        if !self.enabled || !t.is_finite() {
            return ([0.0; 3], [0.0; 3]);
        }
        if !self.coefficients.is_empty() {
            let integer = t as i64;
            let last = self.coefficients.len() - 1;
            let (index, fraction) = if self.looping {
                let mut wrapped = t % self.coefficients.len() as f32;
                if wrapped < 0.0 { wrapped += self.coefficients.len() as f32; }
                (wrapped as usize, wrapped - wrapped.trunc())
            } else if integer < 0 {
                (0, 0.0)
            } else if integer as usize >= last {
                (last, 0.0)
            } else {
                (integer as usize, t - integer as f32)
            };
            let square = fraction * fraction;
            let cube = square * fraction;
            let coefficients = self.coefficients.get(index).expect("validated spline point");
            return (
                coefficients.map(|[a, b, c, d]| a + b * fraction + c * square + d * cube),
                coefficients.map(|[_, b, c, d]| b + 2.0 * c * fraction + 3.0 * d * square),
            );
        }
        // CubicSpline::check_minimum_size solves two points as straight lines.
        // Its integer conversion truncates toward zero: (-1, 0) extrapolates.
        // The final point has the opposite derivative even without looping.
        let fraction = if t <= -1.0 {
            0.0
        } else if t >= 1.0 {
            1.0
        } else {
            t
        };
        let delta =
            std::array::from_fn::<_, 3, _>(|axis| self.points[1][axis] - self.points[0][axis]);
        let position = if fraction == 1.0 {
            self.points[1]
        } else if fraction == 0.0 {
            self.points[0]
        } else {
            std::array::from_fn(|axis| self.points[0][axis] + delta[axis] * fraction)
        };
        let derivative = if t >= 1.0 {
            delta.map(|value| -value)
        } else {
            delta
        };
        (position, derivative)
    }
}

#[must_use]
pub fn build_song_lua_column_offset_window_runtime(
    column: usize,
    target: SongLuaColumnTransformTarget,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    from_y: f32,
    to_y: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
) -> SongLuaColumnOffsetWindowRuntime {
    SongLuaColumnOffsetWindowRuntime {
        column,
        target,
        start_second,
        end_second,
        sustain_end_second,
        from_y,
        to_y,
        easing: SongLuaEase::from_name(easing),
        opt1,
        opt2,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongLuaNoteHideWindowRuntime {
    pub column: usize,
    pub start_beat: f32,
    pub end_beat: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SongLuaNoteHideRange {
    start: usize,
    end: usize,
}

/// Song-lifetime note-hide windows indexed by lane and start beat.
///
/// The gameplay screen builds this immutable lookup before play and shares it
/// with the game/render thread for the life of the song. Capacity is exactly
/// the number of source windows, with fixed lane ranges and no synchronization,
/// misses, insertion, eviction, or gameplay-time destruction. Each lane stores
/// prefix maximum end beats so finite queries use one binary search and one end
/// comparison, with no allocation. Non-finite source/query values take the
/// behavior-preserving lane scan. The lookup is freed when the gameplay screen
/// is dropped. Worst-case normal query work is O(log n) for the lane's window
/// count.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongLuaNoteHideWindows {
    windows: Box<[SongLuaNoteHideWindowRuntime]>,
    prefix_max_ends: Box<[f32]>,
    lane_ranges: [SongLuaNoteHideRange; MAX_COLS],
    lane_has_nonfinite: [bool; MAX_COLS],
    zoom_splines: [SongLuaZoomSpline; MAX_COLS],
}

/// Immutable song data, built at load and freed at the screen transition. Each
/// lane has at most 65,536 cubic segments; sampling reads one segment, with no
/// allocation, eviction, or runtime cache misses. Owned by gameplay/presentation.
#[derive(Clone, Debug, Default, PartialEq)]
struct SongLuaZoomSpline {
    beats_per_t: f32,
    coefficients: Box<[[f32; 4]]>,
}

impl SongLuaNoteHideWindows {
    #[must_use]
    pub fn new(mut windows: Vec<SongLuaNoteHideWindowRuntime>) -> Self {
        windows.sort_unstable_by(|left, right| {
            left.column
                .cmp(&right.column)
                .then_with(|| left.start_beat.total_cmp(&right.start_beat))
        });
        let mut lane_ranges = [SongLuaNoteHideRange::default(); MAX_COLS];
        let mut lane_has_nonfinite = [false; MAX_COLS];
        let mut prefix_max_ends = Vec::with_capacity(windows.len());
        let mut column = usize::MAX;
        let mut max_end = f32::NEG_INFINITY;
        let mut next_lane = 0usize;
        for (index, window) in windows.iter().enumerate() {
            while next_lane < MAX_COLS && next_lane < window.column {
                lane_ranges[next_lane] = SongLuaNoteHideRange {
                    start: index,
                    end: index,
                };
                next_lane += 1;
            }
            if window.column < MAX_COLS {
                if next_lane == window.column {
                    lane_ranges[next_lane] = SongLuaNoteHideRange {
                        start: index,
                        end: index,
                    };
                    next_lane += 1;
                }
                lane_ranges[window.column].end = index + 1;
                lane_has_nonfinite[window.column] |=
                    !window.start_beat.is_finite() || !window.end_beat.is_finite();
            }
            if window.column != column {
                column = window.column;
                max_end = f32::NEG_INFINITY;
            }
            max_end = max_end.max(window.end_beat);
            prefix_max_ends.push(max_end);
        }
        while next_lane < MAX_COLS {
            lane_ranges[next_lane] = SongLuaNoteHideRange {
                start: windows.len(),
                end: windows.len(),
            };
            next_lane += 1;
        }
        Self {
            windows: windows.into_boxed_slice(),
            prefix_max_ends: prefix_max_ends.into_boxed_slice(),
            lane_ranges,
            lane_has_nonfinite,
            zoom_splines: std::array::from_fn(|_| SongLuaZoomSpline::default()),
        }
    }

    /// Restore the non-looping offset spline used to hide authored note runs.
    /// ITGmania CubicSpline::solve_straight solves for first derivatives, with
    /// natural end conditions (2, 1 / 1, 2), then evaluates a + bt + ctÃ‚Â² + dtÃ‚Â³.
    pub fn set_zoom_spline(&mut self, column: usize, beats_per_t: f32, size: usize) {
        if column >= MAX_COLS
            || !(1..=65_536).contains(&size)
            || !beats_per_t.is_finite()
            || beats_per_t <= 0.0
        {
            return;
        }
        let mut points = vec![[0.0; 4]; size];
        let mut filled_end = 0;
        for window in self.column_windows(column) {
            if !window.start_beat.is_finite() || !window.end_beat.is_finite() {
                continue;
            }
            // Lane windows are ordered by start beat. Paint only the uncovered
            // suffix of overlapping ranges, preserving inclusive rounded ends.
            let start =
                ((window.start_beat / beats_per_t).round().max(0.0) as usize).max(filled_end);
            let end = ((window.end_beat / beats_per_t).round().max(0.0) as usize)
                .saturating_add(1)
                .min(size);
            if start >= end {
                continue;
            }
            for point in &mut points[start..end] {
                point[0] = -1.0;
            }
            filled_end = end;
        }
        if size == 2 {
            points[0][1] = points[1][0] - points[0][0];
        } else if size > 2 {
            // Until the final coefficient pass, the b/c output slots are
            // scratch for the slope and diagonal. Preserve the floating-point
            // calculations without allocating two extra size-element arrays.
            points[0][2] = 2.0;
            points[0][1] = 3.0 * (points[1][0] - points[0][0]);
            for i in 1..size - 1 {
                let slope = 3.0 * (points[i + 1][0] - points[i - 1][0]);
                let multiple = 1.0 / points[i - 1][2];
                points[i][2] = 4.0 - multiple;
                points[i][1] = slope - points[i - 1][1] * multiple;
            }
            let multiple = 1.0 / points[size - 2][2];
            let mut next_diagonal = 2.0 - multiple;
            let mut next_slope =
                3.0 * (points[size - 1][0] - points[size - 2][0]) - points[size - 2][1] * multiple;
            let mut next_b = next_slope / next_diagonal;
            let mut next_a = points[size - 1][0];
            // The terminal segment has no cubic in the original representation.
            // Its zero-initialized slots can stay untouched. Solve backwards and
            // finish each preceding segment once its neighbor's slope is known.
            for point in points[..size - 1].iter_mut().rev() {
                let slope = point[1] - next_slope * (1.0 / next_diagonal);
                let diagonal = point[2];
                let b = slope / diagonal;
                let diff = next_a - point[0];
                point[1] = b;
                point[2] = 3.0 * diff - 2.0 * b - next_b;
                point[3] = -2.0 * diff + b + next_b;
                next_slope = slope;
                next_diagonal = diagonal;
                next_b = b;
                next_a = point[0];
            }
        }
        self.zoom_splines[column] = SongLuaZoomSpline {
            beats_per_t,
            coefficients: points.into_boxed_slice(),
        };
    }

    /// Offset is added to ArrowEffects zoom, before column/field scaling.
    pub fn zoom_offset(&self, column: usize, beat: f32) -> f32 {
        let Some(spline) = self
            .zoom_splines
            .get(column)
            .filter(|spline| !spline.coefficients.is_empty() && beat.is_finite())
        else {
            return if self.hidden(column, beat) { -1.0 } else { 0.0 };
        };
        let t = beat / spline.beats_per_t;
        let index = (t as i64).clamp(0, spline.coefficients.len() as i64 - 1) as usize;
        let fraction = if t <= -1.0 || index == spline.coefficients.len() - 1 {
            0.0
        } else {
            t - index as f32
        };
        let [a, b, c, d] = spline.coefficients[index];
        let square = fraction * fraction;
        a + b * fraction + c * square + d * (square * fraction)
    }

    pub fn has_column_hides(&self, column: usize) -> bool {
        !self.column_windows(column).is_empty()
    }

    #[inline(always)]
    #[must_use]
    pub fn as_slice(&self) -> &[SongLuaNoteHideWindowRuntime] {
        &self.windows
    }

    #[inline(always)]
    pub fn iter(&self) -> std::slice::Iter<'_, SongLuaNoteHideWindowRuntime> {
        self.windows.iter()
    }

    #[inline(always)]
    fn column_windows(&self, column: usize) -> &[SongLuaNoteHideWindowRuntime] {
        if let Some(range) = self.lane_ranges.get(column) {
            return &self.windows[range.start..range.end];
        }
        let start = self
            .windows
            .partition_point(|window| window.column < column);
        let end = self
            .windows
            .partition_point(|window| window.column <= column);
        &self.windows[start..end]
    }

    #[inline(always)]
    fn hidden(&self, column: usize, beat: f32) -> bool {
        const EPS: f32 = 1.0e-4;
        let Some(range) = self.lane_ranges.get(column).copied() else {
            return song_lua_note_hidden_linear(self, column, beat);
        };
        if !beat.is_finite() || self.lane_has_nonfinite[column] {
            return song_lua_note_hidden_linear(self, column, beat);
        }
        let windows = &self.windows[range.start..range.end];
        let started = windows.partition_point(|window| window.start_beat <= beat + EPS);
        started > 0 && self.prefix_max_ends[range.start + started - 1] + EPS >= beat
    }
}

#[inline(always)]
#[must_use]
pub const fn build_song_lua_note_hide_window_runtime(
    column: usize,
    start_beat: f32,
    end_beat: f32,
) -> SongLuaNoteHideWindowRuntime {
    SongLuaNoteHideWindowRuntime {
        column,
        start_beat,
        end_beat,
    }
}

pub fn build_song_lua_note_hide_windows_for_players(
    hides: impl IntoIterator<Item = (usize, usize, f32, f32)>,
) -> [SongLuaNoteHideWindows; MAX_PLAYERS] {
    const PLAYER_RESERVE_CAP: usize = MAX_COLS * 512;

    let hides = hides.into_iter();
    let (lower, upper) = hides.size_hint();
    let player_capacity = upper
        .unwrap_or(lower)
        .div_ceil(MAX_PLAYERS)
        .min(PLAYER_RESERVE_CAP);
    let mut out: [Vec<SongLuaNoteHideWindowRuntime>; MAX_PLAYERS] =
        std::array::from_fn(|_| Vec::new());
    for (player, column, start_beat, end_beat) in hides {
        if player < MAX_PLAYERS {
            if out[player].capacity() == 0 && player_capacity != 0 {
                out[player].reserve(player_capacity);
            }
            out[player].push(build_song_lua_note_hide_window_runtime(
                column, start_beat, end_beat,
            ));
        }
    }
    out.map(SongLuaNoteHideWindows::new)
}

#[must_use]
pub fn build_song_lua_hidden_players(flags: &[bool]) -> [bool; MAX_PLAYERS] {
    let mut out = [false; MAX_PLAYERS];
    out[..flags.len().min(MAX_PLAYERS)].copy_from_slice(&flags[..flags.len().min(MAX_PLAYERS)]);
    out
}

pub fn apply_song_lua_player_actor_overrides<CapturedActor: Clone>(
    player_actors: &mut [CapturedActor; MAX_PLAYERS],
    overrides: &[CapturedActor],
) {
    let count = overrides.len().min(MAX_PLAYERS);
    player_actors[..count].clone_from_slice(&overrides[..count]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongLuaOverlayMessageRuntime {
    pub event_second: f32,
    pub command_index: usize,
}

#[inline(always)]
#[must_use]
pub const fn build_song_lua_overlay_message_runtime(
    event_second: f32,
    command_index: usize,
) -> SongLuaOverlayMessageRuntime {
    SongLuaOverlayMessageRuntime {
        event_second,
        command_index,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SongLuaMessageCommandEntry {
    key_start: usize,
    key_len: usize,
    index: usize,
    order: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SongLuaMessageCommandIndices {
    keys: Vec<u8>,
    entries: Vec<SongLuaMessageCommandEntry>,
}

fn song_lua_message_key<'a>(keys: &'a [u8], entry: &SongLuaMessageCommandEntry) -> &'a [u8] {
    &keys[entry.key_start..entry.key_start + entry.key_len]
}

pub fn build_song_lua_message_command_indices<'a>(
    commands: impl IntoIterator<Item = (usize, &'a str)>,
) -> SongLuaMessageCommandIndices {
    let commands = commands.into_iter();
    let (lower, upper) = commands.size_hint();
    let command_capacity = upper.unwrap_or(lower);
    let mut keys = Vec::with_capacity(command_capacity.saturating_mul(24));
    let mut entries = Vec::with_capacity(command_capacity);
    for (order, (index, command)) in commands.enumerate() {
        let key_start = keys.len();
        keys.extend(command.bytes().map(|byte| byte.to_ascii_lowercase()));
        entries.push(SongLuaMessageCommandEntry {
            key_start,
            key_len: command.len(),
            index,
            order,
        });
    }
    entries.sort_unstable_by(|left, right| {
        song_lua_message_key(&keys, left)
            .cmp(song_lua_message_key(&keys, right))
            .then_with(|| left.order.cmp(&right.order))
    });
    entries.dedup_by(|right, left| {
        song_lua_message_key(&keys, right) == song_lua_message_key(&keys, left)
    });
    SongLuaMessageCommandIndices { keys, entries }
}

#[inline(always)]
#[must_use]
pub fn song_lua_message_command_index(
    indices: &SongLuaMessageCommandIndices,
    message: &str,
) -> Option<usize> {
    let found = if message.bytes().any(|byte| byte.is_ascii_uppercase()) {
        if message.len() <= 128 {
            let mut folded = [0u8; 128];
            for (out, byte) in folded.iter_mut().zip(message.bytes()) {
                *out = byte.to_ascii_lowercase();
            }
            let key = &folded[..message.len()];
            indices
                .entries
                .binary_search_by(|entry| song_lua_message_key(&indices.keys, entry).cmp(key))
        } else {
            // Long authored names keep the original streaming comparison,
            // without allocating temporary storage or imposing a new limit.
            indices.entries.binary_search_by(|entry| {
                song_lua_message_key(&indices.keys, entry)
                    .iter()
                    .copied()
                    .cmp(message.bytes().map(|byte| byte.to_ascii_lowercase()))
            })
        }
    } else {
        indices.entries.binary_search_by(|entry| {
            song_lua_message_key(&indices.keys, entry).cmp(message.as_bytes())
        })
    };
    found.ok().map(|entry| indices.entries[entry].index)
}

pub fn build_song_lua_message_seconds(
    beats: impl IntoIterator<Item = f32>,
    timing_player: &TimingData,
    global_offset_seconds: f32,
) -> Vec<Option<f32>> {
    if !timing_player.has_bpm_changes() {
        return beats
            .into_iter()
            .map(|beat| song_lua_message_second(beat, timing_player, global_offset_seconds))
            .collect();
    }
    timing_player
        .get_times_for_beats_exact(beats.into_iter())
        .map(|second| second.is_finite().then_some(second))
        .collect()
}

pub fn build_song_lua_actor_message_events_with_seconds<'a>(
    messages: impl IntoIterator<Item = (usize, &'a str)>,
    message_seconds: &[Option<f32>],
    commands: impl IntoIterator<Item = (usize, &'a str)>,
) -> Vec<SongLuaOverlayMessageRuntime> {
    let command_indices = build_song_lua_message_command_indices(commands);
    let mut out = Vec::new();
    for (idx, message) in messages {
        let Some(event_second) = message_seconds.get(idx).copied().flatten() else {
            continue;
        };
        let Some(command_index) = song_lua_message_command_index(&command_indices, message) else {
            continue;
        };
        out.push(build_song_lua_overlay_message_runtime(
            event_second,
            command_index,
        ));
    }
    out
}

pub fn build_song_lua_player_message_events<Actor>(
    actors: &[Actor],
    mut events_for_actor: impl FnMut(&Actor) -> Vec<SongLuaOverlayMessageRuntime>,
) -> [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS] {
    let mut out: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS] =
        std::array::from_fn(|_| Vec::new());
    for (player, actor) in actors.iter().take(MAX_PLAYERS).enumerate() {
        out[player] = events_for_actor(actor);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct SongLuaOverlayEaseWindowRuntime<StateDelta> {
    pub overlay_index: usize,
    pub start_second: f32,
    pub end_second: f32,
    pub sustain_end_second: f32,
    pub cutoff_second: Option<f32>,
    pub from: StateDelta,
    pub to: StateDelta,
    pub easing: SongLuaEase,
    pub opt1: Option<f32>,
    pub opt2: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SongLuaVisualLayerRuntime<OverlayActor, CapturedActor, StateDelta> {
    pub start_second: f32,
    pub foreground_beats: Option<std::ops::RangeInclusive<f32>>,
    pub screen_width: f32,
    pub screen_height: f32,
    pub overlays: Vec<OverlayActor>,
    pub overlay_eases: Vec<SongLuaOverlayEaseWindowRuntime<StateDelta>>,
    pub overlay_ease_ranges: Vec<std::ops::Range<usize>>,
    pub overlay_events: Vec<Vec<SongLuaOverlayMessageRuntime>>,
    pub song_foreground: CapturedActor,
    pub song_foreground_events: Vec<SongLuaOverlayMessageRuntime>,
}

#[derive(Clone, Debug)]
pub struct SongLuaRuntimeVisuals<OverlayActor, CapturedActor, StateDelta> {
    pub overlays: Vec<OverlayActor>,
    pub foreground_beats: Option<std::ops::RangeInclusive<f32>>,
    pub screen_overlay_index: Option<usize>,
    pub overlay_eases: Vec<SongLuaOverlayEaseWindowRuntime<StateDelta>>,
    pub overlay_ease_ranges: Vec<std::ops::Range<usize>>,
    pub overlay_events: Vec<Vec<SongLuaOverlayMessageRuntime>>,
    pub background_visual_layers:
        Vec<SongLuaVisualLayerRuntime<OverlayActor, CapturedActor, StateDelta>>,
    pub foreground_visual_layers:
        Vec<SongLuaVisualLayerRuntime<OverlayActor, CapturedActor, StateDelta>>,
    pub player_actors: [CapturedActor; MAX_PLAYERS],
    pub player_events: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS],
    pub player_judgment_events: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS],
    pub player_combo_events: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS],
    pub song_foreground: CapturedActor,
    pub song_foreground_events: Vec<SongLuaOverlayMessageRuntime>,
    pub hidden_players: [bool; MAX_PLAYERS],
    pub screen_layers: [CapturedActor; 4],
    pub screen_layer_events: [Vec<SongLuaOverlayMessageRuntime>; 4],
    pub note_hides: [SongLuaNoteHideWindows; MAX_PLAYERS],
    pub column_offsets: [Vec<SongLuaColumnOffsetWindowRuntime>; MAX_PLAYERS],
    pub column_splines: [Vec<SongLuaColumnSplineTrack>; MAX_PLAYERS],
    pub screen_width: f32,
    pub screen_height: f32,
}

pub type SongLuaRuntimeBuildOutput<OverlayActor, CapturedActor, StateDelta> = (
    [Vec<AttackMaskWindow>; MAX_PLAYERS],
    [Vec<SongLuaEaseMaskWindow>; MAX_PLAYERS],
    SongLuaRuntimeVisuals<OverlayActor, CapturedActor, StateDelta>,
);

pub const fn build_song_lua_runtime_visuals<OverlayActor, CapturedActor, StateDelta>(
    overlays: Vec<OverlayActor>,
    screen_overlay_index: Option<usize>,
    overlay_eases: Vec<SongLuaOverlayEaseWindowRuntime<StateDelta>>,
    overlay_ease_ranges: Vec<std::ops::Range<usize>>,
    overlay_events: Vec<Vec<SongLuaOverlayMessageRuntime>>,
    background_visual_layers: Vec<
        SongLuaVisualLayerRuntime<OverlayActor, CapturedActor, StateDelta>,
    >,
    foreground_visual_layers: Vec<
        SongLuaVisualLayerRuntime<OverlayActor, CapturedActor, StateDelta>,
    >,
    player_actors: [CapturedActor; MAX_PLAYERS],
    player_events: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS],
    player_judgment_events: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS],
    player_combo_events: [Vec<SongLuaOverlayMessageRuntime>; MAX_PLAYERS],
    song_foreground: CapturedActor,
    song_foreground_events: Vec<SongLuaOverlayMessageRuntime>,
    hidden_players: [bool; MAX_PLAYERS],
    screen_layers: [CapturedActor; 4],
    screen_layer_events: [Vec<SongLuaOverlayMessageRuntime>; 4],
    note_hides: [SongLuaNoteHideWindows; MAX_PLAYERS],
    column_offsets: [Vec<SongLuaColumnOffsetWindowRuntime>; MAX_PLAYERS],
    column_splines: [Vec<SongLuaColumnSplineTrack>; MAX_PLAYERS],
    screen_width: f32,
    screen_height: f32,
) -> SongLuaRuntimeVisuals<OverlayActor, CapturedActor, StateDelta> {
    SongLuaRuntimeVisuals {
        overlays,
        foreground_beats: None,
        screen_overlay_index,
        overlay_eases,
        overlay_ease_ranges,
        overlay_events,
        background_visual_layers,
        foreground_visual_layers,
        player_actors,
        player_events,
        player_judgment_events,
        player_combo_events,
        song_foreground,
        song_foreground_events,
        hidden_players,
        screen_layers,
        screen_layer_events,
        note_hides,
        column_offsets,
        column_splines,
        screen_width,
        screen_height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongLuaPlayerActorDefault {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy)]
pub struct SongLuaRuntimeWindowBuild<'a> {
    pub song_title: &'a str,
    pub timing_players: [&'a TimingData; MAX_PLAYERS],
    pub num_players: usize,
    pub machine_global_offset_seconds: f32,
    pub player_global_offset_shift_seconds: &'a [f32; MAX_PLAYERS],
    pub screen_width: f32,
    pub screen_height: f32,
    pub player_actor_defaults: [SongLuaPlayerActorDefault; MAX_PLAYERS],
}

pub trait SongLuaRuntimeBuilder<OverlayActor, CapturedActor, StateDelta> {
    /// True only for a complete, error-free compilation for this play.
    fn song_lua_compile_succeeded(&self) -> bool {
        false
    }

    fn build_song_lua_runtime(
        self,
        params: SongLuaRuntimeWindowBuild<'_>,
    ) -> SongLuaRuntimeBuildOutput<OverlayActor, CapturedActor, StateDelta>;
}

pub fn build_song_lua_runtime_window_build<'a, Profile: GameplayProfileData>(
    song_title: &'a str,
    timing_players: &'a [Arc<TimingData>; MAX_PLAYERS],
    num_players: usize,
    player_profiles: &[Profile; MAX_PLAYERS],
    machine_global_offset_seconds: f32,
    viewport: GameplayViewport,
    session: &GameplaySession,
    center_1player_notefield: bool,
    player_global_offset_shift_seconds: &'a [f32; MAX_PLAYERS],
) -> SongLuaRuntimeWindowBuild<'a> {
    let timing_player_refs = std::array::from_fn(|player| timing_players[player].as_ref());
    let note_field_offsets_x = std::array::from_fn(|player| {
        if player < num_players {
            player_profiles[player].note_field_offset_x()
        } else {
            0.0
        }
    });
    let player_actor_defaults = build_song_lua_player_actor_defaults_like(
        num_players,
        viewport,
        session.play_style,
        gameplay_is_single_p2_side(session.play_style, session.player_side),
        note_field_offsets_x,
        center_1player_notefield,
    );
    SongLuaRuntimeWindowBuild {
        song_title,
        timing_players: timing_player_refs,
        num_players,
        machine_global_offset_seconds,
        player_global_offset_shift_seconds,
        screen_width: viewport.width(),
        screen_height: viewport.height(),
        player_actor_defaults,
    }
}

pub fn build_song_lua_player_actor_defaults_like<PlayStyle>(
    num_players: usize,
    viewport: GameplayViewport,
    play_style: PlayStyle,
    single_player_uses_p2_side: bool,
    note_field_offsets_x: [f32; MAX_PLAYERS],
    center_1player_notefield: bool,
) -> [SongLuaPlayerActorDefault; MAX_PLAYERS]
where
    PlayStyle: SongLuaCompilePlayStyleLike + Copy,
{
    std::array::from_fn(|player_index| SongLuaPlayerActorDefault {
        x: if player_index < num_players {
            song_lua_compile_player_screen_x_like(
                num_players,
                player_index,
                viewport,
                play_style,
                single_player_uses_p2_side,
                note_field_offsets_x[player_index],
                center_1player_notefield,
            )
        } else {
            viewport.center_x()
        },
        y: viewport.center_y(),
    })
}

pub fn build_song_lua_overlay_ease_window_runtime<StateDelta>(
    overlay_index: usize,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    cutoff_second: Option<f32>,
    from: StateDelta,
    to: StateDelta,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
) -> SongLuaOverlayEaseWindowRuntime<StateDelta> {
    SongLuaOverlayEaseWindowRuntime {
        overlay_index,
        start_second,
        end_second,
        sustain_end_second,
        cutoff_second,
        from,
        to,
        easing: SongLuaEase::from_name(easing),
        opt1,
        opt2,
    }
}

pub fn build_song_lua_visual_layer_runtime<OverlayActor, CapturedActor, StateDelta>(
    start_second: f32,
    screen_width: f32,
    screen_height: f32,
    overlays: Vec<OverlayActor>,
    mut overlay_eases: Vec<SongLuaOverlayEaseWindowRuntime<StateDelta>>,
    mut overlay_events: Vec<Vec<SongLuaOverlayMessageRuntime>>,
    song_foreground: CapturedActor,
    mut song_foreground_events: Vec<SongLuaOverlayMessageRuntime>,
) -> SongLuaVisualLayerRuntime<OverlayActor, CapturedActor, StateDelta> {
    offset_song_lua_overlay_eases(&mut overlay_eases, start_second);
    let (overlay_eases, overlay_ease_ranges) =
        group_song_lua_overlay_eases(overlays.len(), overlay_eases);
    for events in &mut overlay_events {
        offset_song_lua_message_events(events, start_second);
    }
    offset_song_lua_message_events(&mut song_foreground_events, start_second);
    SongLuaVisualLayerRuntime {
        start_second,
        foreground_beats: None,
        screen_width,
        screen_height,
        overlays,
        overlay_eases,
        overlay_ease_ranges,
        overlay_events,
        song_foreground,
        song_foreground_events,
    }
}

pub trait SongLuaOverlayDeltaOverlap {
    fn overlaps_song_lua_delta(&self, other: &Self) -> bool;
}

pub type SongLuaOverlayDeltaMask = u128;

#[derive(Clone, Debug, PartialEq)]
pub struct SongLuaRuntimeOverlayStateDelta<Delta> {
    pub overlap_mask: SongLuaOverlayDeltaMask,
    pub delta: Delta,
}

impl SongLuaOverlayDeltaOverlap for SongLuaOverlayDeltaMask {
    #[inline(always)]
    fn overlaps_song_lua_delta(&self, other: &Self) -> bool {
        self & other != 0
    }
}

impl<Delta> SongLuaOverlayDeltaOverlap for SongLuaRuntimeOverlayStateDelta<Delta> {
    #[inline(always)]
    fn overlaps_song_lua_delta(&self, other: &Self) -> bool {
        self.overlap_mask
            .overlaps_song_lua_delta(&other.overlap_mask)
    }
}

pub fn song_lua_overlay_ease_cutoff_second<Delta>(
    start_second: f32,
    from: &Delta,
    to: &Delta,
    blocks: impl IntoIterator<Item = (f32, f32, Delta)>,
) -> Option<f32>
where
    Delta: SongLuaOverlayDeltaOverlap,
{
    const SAME_TICK_CUTOFF_EPSILON: f32 = 0.001;

    let mut cutoff_second: Option<f32> = None;
    for (event_second, block_start, delta) in blocks {
        if !event_second.is_finite() || event_second < start_second {
            continue;
        }
        if !from.overlaps_song_lua_delta(&delta) && !to.overlaps_song_lua_delta(&delta) {
            continue;
        }
        let block_second = event_second + block_start.max(0.0);
        if !block_second.is_finite() || block_second <= start_second + SAME_TICK_CUTOFF_EPSILON {
            continue;
        }
        cutoff_second = Some(match cutoff_second {
            Some(current) => current.min(block_second),
            None => block_second,
        });
    }
    cutoff_second
}

pub trait SongLuaOverlayEaseWindowLike<Delta> {
    fn overlay_index(&self) -> usize;
    fn unit(&self) -> SongLuaRuntimeTimeUnit;
    fn start(&self) -> f32;
    fn limit(&self) -> f32;
    fn span_mode(&self) -> SongLuaRuntimeSpanMode;
    fn sustain(&self) -> Option<f32>;
    fn from(&self) -> &Delta;
    fn to(&self) -> &Delta;
    fn easing(&self) -> Option<&str>;
    fn opt1(&self) -> Option<f32>;
    fn opt2(&self) -> Option<f32>;
}

#[derive(Clone, Debug)]
pub struct SongLuaRuntimeOverlayEaseWindow<Delta> {
    pub overlay_index: usize,
    pub unit: SongLuaRuntimeTimeUnit,
    pub start: f32,
    pub limit: f32,
    pub span_mode: SongLuaRuntimeSpanMode,
    pub sustain: Option<f32>,
    pub from: Delta,
    pub to: Delta,
    pub easing: Option<String>,
    pub opt1: Option<f32>,
    pub opt2: Option<f32>,
}

impl<Delta> SongLuaOverlayEaseWindowLike<Delta> for SongLuaRuntimeOverlayEaseWindow<Delta> {
    fn overlay_index(&self) -> usize {
        self.overlay_index
    }

    fn unit(&self) -> SongLuaRuntimeTimeUnit {
        self.unit
    }

    fn start(&self) -> f32 {
        self.start
    }

    fn limit(&self) -> f32 {
        self.limit
    }

    fn span_mode(&self) -> SongLuaRuntimeSpanMode {
        self.span_mode
    }

    fn sustain(&self) -> Option<f32> {
        self.sustain
    }

    fn from(&self) -> &Delta {
        &self.from
    }

    fn to(&self) -> &Delta {
        &self.to
    }

    fn easing(&self) -> Option<&str> {
        self.easing.as_deref()
    }

    fn opt1(&self) -> Option<f32> {
        self.opt1
    }

    fn opt2(&self) -> Option<f32> {
        self.opt2
    }
}

pub fn build_song_lua_overlay_ease_window_for<Ease, Delta>(
    ease: &Ease,
    timing_player: &TimingData,
    global_offset_seconds: f32,
    cutoff_second: impl FnOnce(f32) -> Option<f32>,
) -> Option<SongLuaOverlayEaseWindowRuntime<Delta>>
where
    Ease: SongLuaOverlayEaseWindowLike<Delta>,
    Delta: Clone,
{
    let (start_second, end_second) = song_lua_window_seconds(
        ease.unit(),
        ease.start(),
        ease.limit(),
        ease.span_mode(),
        timing_player,
        global_offset_seconds,
    )?;
    if end_second < start_second {
        return None;
    }
    let sustain_end_second = song_lua_sustain_end_second(
        ease.unit(),
        ease.start(),
        ease.limit(),
        ease.span_mode(),
        ease.sustain(),
        timing_player,
        global_offset_seconds,
        end_second,
    );
    Some(build_song_lua_overlay_ease_window_runtime(
        ease.overlay_index(),
        start_second,
        end_second,
        sustain_end_second,
        cutoff_second(start_second),
        ease.from().clone(),
        ease.to().clone(),
        ease.easing(),
        ease.opt1(),
        ease.opt2(),
    ))
}

#[inline(always)]
fn song_lua_normalized_value(value: f32) -> f32 {
    value / 100.0
}

fn push_song_lua_ease_target(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    target: SongLuaEaseMaskTarget,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
    capacity_hint: usize,
) {
    if capacity_hint != 0 && out.is_empty() {
        out.reserve_exact(capacity_hint);
    }
    out.push(SongLuaEaseMaskWindow {
        approach_speed: None,
        start_second,
        end_second,
        sustain_end_second,
        target,
        from,
        to,
        easing: SongLuaEase::from_name(easing),
        opt1,
        opt2,
    });
}

pub fn append_song_lua_ease_targets(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    target_name: &str,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
) -> bool {
    append_song_lua_ease_targets_reserved(
        out,
        start_second,
        end_second,
        sustain_end_second,
        target_name,
        from,
        to,
        easing,
        opt1,
        opt2,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn append_song_lua_ease_targets_reserved(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    target_name: &str,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
    capacity_hint: usize,
) -> bool {
    let mut key_buffer = [0u8; ATTACK_KEY_STACK_BYTES];
    let key = buffered_attack_token_key(target_name, &mut key_buffer);
    append_song_lua_ease_targets_key(
        out,
        start_second,
        end_second,
        sustain_end_second,
        key.as_str(),
        from,
        to,
        easing,
        opt1,
        opt2,
        capacity_hint,
    )
}

#[allow(clippy::too_many_arguments)]
fn append_song_lua_ease_targets_key(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    key: &str,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
    capacity_hint: usize,
) -> bool {
    let pct_from = song_lua_normalized_value(from);
    let pct_to = song_lua_normalized_value(to);
    visit_song_lua_mod_targets(key, from, to, pct_from, pct_to, |target, from, to| {
        push_song_lua_ease_target(
            out,
            target,
            start_second,
            end_second,
            sustain_end_second,
            from,
            to,
            easing,
            opt1,
            opt2,
            capacity_hint,
        );
    })
}

/// Share authored-name conversion between baked windows and live Current values.
/// Separate normalized values keep live floats from taking a percentage round trip.
fn visit_song_lua_mod_targets(
    key: &str,
    from: f32,
    to: f32,
    pct_from: f32,
    pct_to: f32,
    mut push: impl FnMut(SongLuaEaseMaskTarget, f32, f32),
) -> bool {
    if key.is_empty() {
        return false;
    }

    if let Some(col) = mod_column_suffix(key, "stealth") {
        push(
            SongLuaEaseMaskTarget::AppearanceStealthColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "dark") {
        push(
            SongLuaEaseMaskTarget::VisibilityDarkColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "bumpy") {
        push(
            SongLuaEaseMaskTarget::VisualBumpyColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "tiny") {
        push(
            SongLuaEaseMaskTarget::VisualTinyColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "movex") {
        push(
            SongLuaEaseMaskTarget::VisualMoveXColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "movey") {
        push(
            SongLuaEaseMaskTarget::VisualMoveYColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "movez") {
        push(
            SongLuaEaseMaskTarget::VisualMoveZColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "confusionoffset") {
        push(
            SongLuaEaseMaskTarget::VisualConfusionOffsetColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "confusionxoffset") {
        push(
            SongLuaEaseMaskTarget::VisualConfusionXOffsetColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }
    if let Some(col) = mod_column_suffix(key, "confusionyoffset") {
        push(
            SongLuaEaseMaskTarget::VisualConfusionYOffsetColumn(col),
            pct_from,
            pct_to,
        );
        return true;
    }

    match key {
        "boost" => push(SongLuaEaseMaskTarget::AccelBoost, pct_from, pct_to),
        "brake" => push(SongLuaEaseMaskTarget::AccelBrake, pct_from, pct_to),
        "wave" => push(SongLuaEaseMaskTarget::AccelWave, pct_from, pct_to),
        "waveperiod" => push(SongLuaEaseMaskTarget::AccelWavePeriod, pct_from, pct_to),
        "expand" => push(SongLuaEaseMaskTarget::AccelExpand, pct_from, pct_to),
        "expandperiod" => push(SongLuaEaseMaskTarget::AccelExpandPeriod, pct_from, pct_to),
        "boomerang" => push(SongLuaEaseMaskTarget::AccelBoomerang, pct_from, pct_to),
        "noattack" | "noattacks" => push(SongLuaEaseMaskTarget::NoAttack, pct_from, pct_to),
        "randattack" | "randomattacks" => push(SongLuaEaseMaskTarget::RandAttack, pct_from, pct_to),
        "failsetting" => push(SongLuaEaseMaskTarget::FailSetting, pct_from, pct_to),
        "modtimersetting" => push(SongLuaEaseMaskTarget::VisualModTimerType, pct_from, pct_to),
        "modtimergame" => push(SongLuaEaseMaskTarget::VisualModTimerType, 0.0, 0.0),
        "modtimerbeat" => push(SongLuaEaseMaskTarget::VisualModTimerType, 1.0, 1.0),
        "modtimersong" => push(SongLuaEaseMaskTarget::VisualModTimerType, 2.0, 2.0),
        "modtimerdefault" => push(SongLuaEaseMaskTarget::VisualModTimerType, 3.0, 3.0),
        "dizzyholds" => push(SongLuaEaseMaskTarget::VisualDizzyHolds, pct_from, pct_to),
        "zbuffer" => push(SongLuaEaseMaskTarget::VisualZBuffer, pct_from, pct_to),
        "cosecant" => push(SongLuaEaseMaskTarget::VisualCosecant, pct_from, pct_to),
        "drunk" => push(SongLuaEaseMaskTarget::VisualDrunk, pct_from, pct_to),
        "drunkperiod" => push(SongLuaEaseMaskTarget::VisualDrunkPeriod, pct_from, pct_to),
        "drunkspeed" => push(SongLuaEaseMaskTarget::VisualDrunkSpeed, pct_from, pct_to),
        "drunkoffset" => push(SongLuaEaseMaskTarget::VisualDrunkOffset, pct_from, pct_to),
        "dizzy" => push(SongLuaEaseMaskTarget::VisualDizzy, pct_from, pct_to),
        "twirl" => push(SongLuaEaseMaskTarget::VisualTwirl, pct_from, pct_to),
        "roll" => push(SongLuaEaseMaskTarget::VisualRoll, pct_from, pct_to),
        "parabolax" => push(SongLuaEaseMaskTarget::VisualParabolaX, pct_from, pct_to),
        "attenuatex" => push(SongLuaEaseMaskTarget::VisualAttenuateX, pct_from, pct_to),
        "parabolay" => push(SongLuaEaseMaskTarget::VisualParabolaY, pct_from, pct_to),
        "attenuatey" => push(SongLuaEaseMaskTarget::VisualAttenuateY, pct_from, pct_to),
        "modtimermult" => push(SongLuaEaseMaskTarget::VisualModTimerMult, pct_from, pct_to),
        "modtimeroffset" => push(
            SongLuaEaseMaskTarget::VisualModTimerOffset,
            pct_from,
            pct_to,
        ),
        "bumpyx" => push(SongLuaEaseMaskTarget::VisualBumpyX, pct_from, pct_to),
        "bumpyxoffset" => push(SongLuaEaseMaskTarget::VisualBumpyXOffset, pct_from, pct_to),
        "bumpyxperiod" => push(SongLuaEaseMaskTarget::VisualBumpyXPeriod, pct_from, pct_to),
        "tanbumpy" => push(SongLuaEaseMaskTarget::VisualTanBumpy, pct_from, pct_to),
        "tanbumpyoffset" => push(
            SongLuaEaseMaskTarget::VisualTanBumpyOffset,
            pct_from,
            pct_to,
        ),
        "tanbumpyperiod" => push(
            SongLuaEaseMaskTarget::VisualTanBumpyPeriod,
            pct_from,
            pct_to,
        ),
        "tanbumpyx" => push(SongLuaEaseMaskTarget::VisualTanBumpyX, pct_from, pct_to),
        "tanbumpyxoffset" => push(
            SongLuaEaseMaskTarget::VisualTanBumpyXOffset,
            pct_from,
            pct_to,
        ),
        "tanbumpyxperiod" => push(
            SongLuaEaseMaskTarget::VisualTanBumpyXPeriod,
            pct_from,
            pct_to,
        ),
        "drunkz" => push(SongLuaEaseMaskTarget::VisualDrunkZ, pct_from, pct_to),
        "drunkzoffset" => push(SongLuaEaseMaskTarget::VisualDrunkZOffset, pct_from, pct_to),
        "drunkzspeed" => push(SongLuaEaseMaskTarget::VisualDrunkZSpeed, pct_from, pct_to),
        "drunkzperiod" => push(SongLuaEaseMaskTarget::VisualDrunkZPeriod, pct_from, pct_to),
        "tandrunk" => push(SongLuaEaseMaskTarget::VisualTanDrunk, pct_from, pct_to),
        "tandrunkoffset" => push(
            SongLuaEaseMaskTarget::VisualTanDrunkOffset,
            pct_from,
            pct_to,
        ),
        "tandrunkspeed" => push(SongLuaEaseMaskTarget::VisualTanDrunkSpeed, pct_from, pct_to),
        "tandrunkperiod" => push(
            SongLuaEaseMaskTarget::VisualTanDrunkPeriod,
            pct_from,
            pct_to,
        ),
        "tandrunkz" => push(SongLuaEaseMaskTarget::VisualTanDrunkZ, pct_from, pct_to),
        "tandrunkzoffset" => push(
            SongLuaEaseMaskTarget::VisualTanDrunkZOffset,
            pct_from,
            pct_to,
        ),
        "tandrunkzspeed" => push(
            SongLuaEaseMaskTarget::VisualTanDrunkZSpeed,
            pct_from,
            pct_to,
        ),
        "tandrunkzperiod" => push(
            SongLuaEaseMaskTarget::VisualTanDrunkZPeriod,
            pct_from,
            pct_to,
        ),
        "drawsize" => push(SongLuaEaseMaskTarget::VisualDrawSize, pct_from, pct_to),
        "drawsizeback" => push(SongLuaEaseMaskTarget::VisualDrawSizeBack, pct_from, pct_to),
        "square" => push(SongLuaEaseMaskTarget::VisualSquare, pct_from, pct_to),
        "digital" => push(SongLuaEaseMaskTarget::VisualDigital, pct_from, pct_to),
        "squareoffset" => push(SongLuaEaseMaskTarget::VisualSquareOffset, pct_from, pct_to),
        "digitalsteps" => push(SongLuaEaseMaskTarget::VisualDigitalSteps, pct_from, pct_to),
        "digitaloffset" => push(SongLuaEaseMaskTarget::VisualDigitalOffset, pct_from, pct_to),
        "squareperiod" => push(SongLuaEaseMaskTarget::VisualSquarePeriod, pct_from, pct_to),
        "digitalperiod" => push(SongLuaEaseMaskTarget::VisualDigitalPeriod, pct_from, pct_to),
        "squarez" => push(SongLuaEaseMaskTarget::VisualSquareZ, pct_from, pct_to),
        "zigzag" => push(SongLuaEaseMaskTarget::VisualZigzag, pct_from, pct_to),
        "zigzagz" => push(SongLuaEaseMaskTarget::VisualZigzagZ, pct_from, pct_to),
        "squarezoffset" => push(SongLuaEaseMaskTarget::VisualSquareZOffset, pct_from, pct_to),
        "zigzagoffset" => push(SongLuaEaseMaskTarget::VisualZigzagOffset, pct_from, pct_to),
        "zigzagzoffset" => push(SongLuaEaseMaskTarget::VisualZigzagZOffset, pct_from, pct_to),
        "squarezperiod" => push(SongLuaEaseMaskTarget::VisualSquareZPeriod, pct_from, pct_to),
        "zigzagperiod" => push(SongLuaEaseMaskTarget::VisualZigzagPeriod, pct_from, pct_to),
        "zigzagzperiod" => push(SongLuaEaseMaskTarget::VisualZigzagZPeriod, pct_from, pct_to),
        "xmode" => push(SongLuaEaseMaskTarget::VisualXmode, pct_from, pct_to),
        "bounce" => push(SongLuaEaseMaskTarget::VisualBounce, pct_from, pct_to),
        "bounceperiod" => push(SongLuaEaseMaskTarget::VisualBouncePeriod, pct_from, pct_to),
        "bounceoffset" => push(SongLuaEaseMaskTarget::VisualBounceOffset, pct_from, pct_to),
        "tornadoperiod" => push(SongLuaEaseMaskTarget::VisualTornadoPeriod, pct_from, pct_to),
        "tornadooffset" => push(SongLuaEaseMaskTarget::VisualTornadoOffset, pct_from, pct_to),
        "parabolaz" => push(SongLuaEaseMaskTarget::VisualParabolaZ, pct_from, pct_to),
        "attenuatez" => push(SongLuaEaseMaskTarget::VisualAttenuateZ, pct_from, pct_to),
        "confusion" => push(SongLuaEaseMaskTarget::VisualConfusion, pct_from, pct_to),
        "confusionoffset" => push(
            SongLuaEaseMaskTarget::VisualConfusionOffset,
            pct_from,
            pct_to,
        ),
        "confusionxoffset" => push(
            SongLuaEaseMaskTarget::VisualConfusionXOffset,
            pct_from,
            pct_to,
        ),
        "flip" => push(SongLuaEaseMaskTarget::VisualFlip, pct_from, pct_to),
        "invert" => push(SongLuaEaseMaskTarget::VisualInvert, pct_from, pct_to),
        "tornado" => push(SongLuaEaseMaskTarget::VisualTornado, pct_from, pct_to),
        "tipsy" => push(SongLuaEaseMaskTarget::VisualTipsy, pct_from, pct_to),
        "tipsyspeed" => push(SongLuaEaseMaskTarget::VisualTipsySpeed, pct_from, pct_to),
        "tipsyoffset" => push(SongLuaEaseMaskTarget::VisualTipsyOffset, pct_from, pct_to),
        "bumpy" => push(SongLuaEaseMaskTarget::VisualBumpy, pct_from, pct_to),
        "bumpyoffset" => push(SongLuaEaseMaskTarget::VisualBumpyOffset, pct_from, pct_to),
        "bumpyperiod" => push(SongLuaEaseMaskTarget::VisualBumpyPeriod, pct_from, pct_to),
        "pulseinner" => push(SongLuaEaseMaskTarget::VisualPulseInner, pct_from, pct_to),
        "pulseouter" => push(SongLuaEaseMaskTarget::VisualPulseOuter, pct_from, pct_to),
        "pulseperiod" => push(SongLuaEaseMaskTarget::VisualPulsePeriod, pct_from, pct_to),
        "beatperiod" => push(SongLuaEaseMaskTarget::VisualBeatPeriod, pct_from, pct_to),
        "shrinklinear" => push(SongLuaEaseMaskTarget::VisualShrinkLinear, pct_from, pct_to),
        "shrinkmult" => push(SongLuaEaseMaskTarget::VisualShrinkMult, pct_from, pct_to),
        "bouncez" => push(SongLuaEaseMaskTarget::VisualBounceZ, pct_from, pct_to),
        "bouncezoffset" => push(SongLuaEaseMaskTarget::VisualBounceZOffset, pct_from, pct_to),
        "bouncezperiod" => push(SongLuaEaseMaskTarget::VisualBounceZPeriod, pct_from, pct_to),
        "digitalz" => push(SongLuaEaseMaskTarget::VisualDigitalZ, pct_from, pct_to),
        "digitalzoffset" => push(
            SongLuaEaseMaskTarget::VisualDigitalZOffset,
            pct_from,
            pct_to,
        ),
        "digitalzperiod" => push(
            SongLuaEaseMaskTarget::VisualDigitalZPeriod,
            pct_from,
            pct_to,
        ),
        "digitalzsteps" => push(SongLuaEaseMaskTarget::VisualDigitalZSteps, pct_from, pct_to),
        "tornadoz" => push(SongLuaEaseMaskTarget::VisualTornadoZ, pct_from, pct_to),
        "tornadozoffset" => push(
            SongLuaEaseMaskTarget::VisualTornadoZOffset,
            pct_from,
            pct_to,
        ),
        "tornadozperiod" => push(
            SongLuaEaseMaskTarget::VisualTornadoZPeriod,
            pct_from,
            pct_to,
        ),
        "sawtooth" => push(SongLuaEaseMaskTarget::VisualSawtooth, pct_from, pct_to),
        "sawtoothperiod" => push(
            SongLuaEaseMaskTarget::VisualSawtoothPeriod,
            pct_from,
            pct_to,
        ),
        "sawtoothz" => push(SongLuaEaseMaskTarget::VisualSawtoothZ, pct_from, pct_to),
        "sawtoothzperiod" => push(
            SongLuaEaseMaskTarget::VisualSawtoothZPeriod,
            pct_from,
            pct_to,
        ),
        "confusionx" => push(SongLuaEaseMaskTarget::VisualConfusionX, pct_from, pct_to),
        "confusiony" => push(SongLuaEaseMaskTarget::VisualConfusionY, pct_from, pct_to),
        "confusionyoffset" => push(
            SongLuaEaseMaskTarget::VisualConfusionYOffset,
            pct_from,
            pct_to,
        ),
        "beatoffset" => push(SongLuaEaseMaskTarget::VisualBeatOffset, pct_from, pct_to),
        "beatmult" => push(SongLuaEaseMaskTarget::VisualBeatMult, pct_from, pct_to),
        "beaty" => push(SongLuaEaseMaskTarget::VisualBeatY, pct_from, pct_to),
        "beatyoffset" => push(SongLuaEaseMaskTarget::VisualBeatYOffset, pct_from, pct_to),
        "beatymult" => push(SongLuaEaseMaskTarget::VisualBeatYMult, pct_from, pct_to),
        "beatyperiod" => push(SongLuaEaseMaskTarget::VisualBeatYPeriod, pct_from, pct_to),
        "beatz" => push(SongLuaEaseMaskTarget::VisualBeatZ, pct_from, pct_to),
        "beatzoffset" => push(SongLuaEaseMaskTarget::VisualBeatZOffset, pct_from, pct_to),
        "beatzmult" => push(SongLuaEaseMaskTarget::VisualBeatZMult, pct_from, pct_to),
        "beatzperiod" => push(SongLuaEaseMaskTarget::VisualBeatZPeriod, pct_from, pct_to),
        "pulseoffset" => push(SongLuaEaseMaskTarget::VisualPulseOffset, pct_from, pct_to),
        "beat" => push(SongLuaEaseMaskTarget::VisualBeat, pct_from, pct_to),
        "randomspeed" => push(SongLuaEaseMaskTarget::VisualRandomSpeed, pct_from, pct_to),
        "hidden" => push(SongLuaEaseMaskTarget::AppearanceHidden, pct_from, pct_to),
        "hiddenoffset" => push(
            SongLuaEaseMaskTarget::AppearanceHiddenOffset,
            pct_from,
            pct_to,
        ),
        "sudden" => push(SongLuaEaseMaskTarget::AppearanceSudden, pct_from, pct_to),
        "suddenoffset" => push(
            SongLuaEaseMaskTarget::AppearanceSuddenOffset,
            pct_from,
            pct_to,
        ),
        "stealth" => push(SongLuaEaseMaskTarget::AppearanceStealth, pct_from, pct_to),
        "stealthtype" => push(
            SongLuaEaseMaskTarget::AppearanceStealthType,
            pct_from,
            pct_to,
        ),
        "stealthpastreceptors" => push(
            SongLuaEaseMaskTarget::AppearanceStealthPastReceptors,
            pct_from,
            pct_to,
        ),
        "blink" => push(SongLuaEaseMaskTarget::AppearanceBlink, pct_from, pct_to),
        "rvanish" | "randomvanish" | "reversevanish" => push(
            SongLuaEaseMaskTarget::AppearanceRandomVanish,
            pct_from,
            pct_to,
        ),
        "dark" => push(SongLuaEaseMaskTarget::VisibilityDark, pct_from, pct_to),
        "blind" => push(SongLuaEaseMaskTarget::VisibilityBlind, pct_from, pct_to),
        "cover" => push(SongLuaEaseMaskTarget::VisibilityCover, pct_from, pct_to),
        "reverse" => push(SongLuaEaseMaskTarget::ScrollReverse, pct_from, pct_to),
        "split" => push(SongLuaEaseMaskTarget::ScrollSplit, pct_from, pct_to),
        "alternate" => push(SongLuaEaseMaskTarget::ScrollAlternate, pct_from, pct_to),
        "cross" => push(SongLuaEaseMaskTarget::ScrollCross, pct_from, pct_to),
        "centered" => push(SongLuaEaseMaskTarget::ScrollCentered, pct_from, pct_to),
        "tilt" => push(SongLuaEaseMaskTarget::PerspectiveTilt, pct_from, pct_to),
        "skew" => push(SongLuaEaseMaskTarget::PerspectiveSkew, pct_from, pct_to),
        "incoming" => {
            push(SongLuaEaseMaskTarget::PerspectiveTilt, -pct_from, -pct_to);
            push(SongLuaEaseMaskTarget::PerspectiveSkew, pct_from, pct_to);
        }
        "space" => {
            push(SongLuaEaseMaskTarget::PerspectiveTilt, pct_from, pct_to);
            push(SongLuaEaseMaskTarget::PerspectiveSkew, pct_from, pct_to);
        }
        "hallway" => {
            push(SongLuaEaseMaskTarget::PerspectiveTilt, -pct_from, -pct_to);
            push(SongLuaEaseMaskTarget::PerspectiveSkew, 0.0, 0.0);
        }
        "distant" => {
            push(SongLuaEaseMaskTarget::PerspectiveTilt, pct_from, pct_to);
            push(SongLuaEaseMaskTarget::PerspectiveSkew, 0.0, 0.0);
        }
        "overhead" => {
            push(SongLuaEaseMaskTarget::PerspectiveTilt, 0.0, 0.0);
            push(SongLuaEaseMaskTarget::PerspectiveSkew, 0.0, 0.0);
        }
        "xmod" => push(SongLuaEaseMaskTarget::ScrollSpeedX, from, to),
        "cmod" => push(SongLuaEaseMaskTarget::ScrollSpeedC, from, to),
        "mmod" => push(SongLuaEaseMaskTarget::ScrollSpeedM, from, to),
        "tiny" => push(SongLuaEaseMaskTarget::VisualTiny, pct_from, pct_to),
        "mini" => push(SongLuaEaseMaskTarget::MiniPercent, from, to),
        "skewx" => push(SongLuaEaseMaskTarget::PlayerSkewX, pct_from, pct_to),
        "skewy" => push(SongLuaEaseMaskTarget::PlayerSkewY, pct_from, pct_to),
        _ => return false,
    }
    true
}

pub fn append_song_lua_runtime_ease_window(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    target: SongLuaRuntimeEaseTarget<'_>,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
) -> SongLuaRuntimeEaseAppend {
    append_song_lua_runtime_ease_window_reserved(
        out,
        start_second,
        end_second,
        sustain_end_second,
        target,
        from,
        to,
        easing,
        opt1,
        opt2,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn append_song_lua_runtime_ease_window_reserved(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    target: SongLuaRuntimeEaseTarget<'_>,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
    capacity_hint: usize,
) -> SongLuaRuntimeEaseAppend {
    match target {
        SongLuaRuntimeEaseTarget::Mod(target_name) => {
            if append_song_lua_ease_targets_reserved(
                out,
                start_second,
                end_second,
                sustain_end_second,
                target_name,
                from,
                to,
                easing,
                opt1,
                opt2,
                capacity_hint,
            ) {
                SongLuaRuntimeEaseAppend::Appended
            } else {
                SongLuaRuntimeEaseAppend::Unsupported
            }
        }
        SongLuaRuntimeEaseTarget::Player(target) => {
            push_song_lua_ease_target(
                out,
                target,
                start_second,
                end_second,
                sustain_end_second,
                from,
                to,
                easing,
                opt1,
                opt2,
                capacity_hint,
            );
            SongLuaRuntimeEaseAppend::Appended
        }
        SongLuaRuntimeEaseTarget::Function => SongLuaRuntimeEaseAppend::Ignored,
    }
}

pub fn append_song_lua_runtime_ease_window_like<Target>(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    target: &Target,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
) -> SongLuaRuntimeEaseAppend
where
    Target: SongLuaRuntimeEaseTargetLike + ?Sized,
{
    append_song_lua_runtime_ease_window_like_reserved(
        out,
        start_second,
        end_second,
        sustain_end_second,
        target,
        from,
        to,
        easing,
        opt1,
        opt2,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn append_song_lua_runtime_ease_window_like_reserved<Target>(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    start_second: f32,
    end_second: f32,
    sustain_end_second: f32,
    target: &Target,
    from: f32,
    to: f32,
    easing: Option<&str>,
    opt1: Option<f32>,
    opt2: Option<f32>,
    capacity_hint: usize,
) -> SongLuaRuntimeEaseAppend
where
    Target: SongLuaRuntimeEaseTargetLike + ?Sized,
{
    append_song_lua_runtime_ease_window_reserved(
        out,
        start_second,
        end_second,
        sustain_end_second,
        target.as_runtime_ease_target(),
        from,
        to,
        easing,
        opt1,
        opt2,
        capacity_hint,
    )
}

pub trait SongLuaEaseWindowLike {
    type Target: SongLuaRuntimeEaseTargetLike + ?Sized;

    fn player(&self) -> Option<u8>;
    fn approach_speed(&self) -> Option<f32> {
        None
    }
    fn unit(&self) -> SongLuaRuntimeTimeUnit;
    fn start(&self) -> f32;
    fn limit(&self) -> f32;
    fn span_mode(&self) -> SongLuaRuntimeSpanMode;
    fn target(&self) -> &Self::Target;
    fn from(&self) -> f32;
    fn to(&self) -> f32;
    fn easing(&self) -> Option<&str>;
    fn sustain(&self) -> Option<f32>;
    fn opt1(&self) -> Option<f32>;
    fn opt2(&self) -> Option<f32>;
}

#[derive(Clone, Debug)]
pub struct SongLuaRuntimeEaseWindow {
    /// Native option units per second for sampled Song-level targets.
    /// None applies the authored ease directly to Current.
    pub approach_speed: Option<f32>,
    pub player: Option<u8>,
    pub unit: SongLuaRuntimeTimeUnit,
    pub start: f32,
    pub limit: f32,
    pub span_mode: SongLuaRuntimeSpanMode,
    pub target: SongLuaRuntimeEaseTargetOwned,
    pub from: f32,
    pub to: f32,
    pub easing: Option<String>,
    pub sustain: Option<f32>,
    pub opt1: Option<f32>,
    pub opt2: Option<f32>,
}

impl SongLuaEaseWindowLike for SongLuaRuntimeEaseWindow {
    fn approach_speed(&self) -> Option<f32> {
        self.approach_speed
    }
    type Target = SongLuaRuntimeEaseTargetOwned;

    #[inline(always)]
    fn player(&self) -> Option<u8> {
        self.player
    }

    #[inline(always)]
    fn unit(&self) -> SongLuaRuntimeTimeUnit {
        self.unit
    }

    #[inline(always)]
    fn start(&self) -> f32 {
        self.start
    }

    #[inline(always)]
    fn limit(&self) -> f32 {
        self.limit
    }

    #[inline(always)]
    fn span_mode(&self) -> SongLuaRuntimeSpanMode {
        self.span_mode
    }

    #[inline(always)]
    fn target(&self) -> &Self::Target {
        &self.target
    }

    #[inline(always)]
    fn from(&self) -> f32 {
        self.from
    }

    #[inline(always)]
    fn to(&self) -> f32 {
        self.to
    }

    #[inline(always)]
    fn easing(&self) -> Option<&str> {
        self.easing.as_deref()
    }

    #[inline(always)]
    fn sustain(&self) -> Option<f32> {
        self.sustain
    }

    #[inline(always)]
    fn opt1(&self) -> Option<f32> {
        self.opt1
    }

    #[inline(always)]
    fn opt2(&self) -> Option<f32> {
        self.opt2
    }
}

pub fn append_song_lua_ease_window_for<Window>(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    window: &Window,
    timing_player: &TimingData,
    global_offset_seconds: f32,
) -> SongLuaRuntimeEaseAppend
where
    Window: SongLuaEaseWindowLike,
{
    append_song_lua_ease_window_for_reserved(out, window, timing_player, global_offset_seconds, 0)
}

fn append_song_lua_ease_window_for_reserved<Window>(
    out: &mut Vec<SongLuaEaseMaskWindow>,
    window: &Window,
    timing_player: &TimingData,
    global_offset_seconds: f32,
    capacity_hint: usize,
) -> SongLuaRuntimeEaseAppend
where
    Window: SongLuaEaseWindowLike,
{
    let Some((start_second, end_second)) = song_lua_window_seconds(
        window.unit(),
        window.start(),
        window.limit(),
        window.span_mode(),
        timing_player,
        global_offset_seconds,
    ) else {
        return SongLuaRuntimeEaseAppend::Ignored;
    };
    let sustain_end_second = song_lua_sustain_end_second(
        window.unit(),
        window.start(),
        window.limit(),
        window.span_mode(),
        window.sustain(),
        timing_player,
        global_offset_seconds,
        end_second,
    );
    if sustain_end_second <= start_second {
        return SongLuaRuntimeEaseAppend::Ignored;
    }
    let first = out.len();
    let result = append_song_lua_runtime_ease_window_like_reserved(
        out,
        start_second,
        end_second,
        sustain_end_second,
        window.target(),
        window.from(),
        window.to(),
        window.easing(),
        window.opt1(),
        window.opt2(),
        capacity_hint,
    );
    for compiled in &mut out[first..] {
        compiled.approach_speed = window.approach_speed();
    }
    result
}

pub fn build_song_lua_ease_windows_for_player<Window>(
    windows: &[Window],
    timing_player: &TimingData,
    player: usize,
    global_offset_seconds: f32,
    constant_windows: &[AttackMaskWindow],
    mut unsupported_window: impl FnMut(&Window),
) -> (Vec<SongLuaEaseMaskWindow>, usize)
where
    Window: SongLuaEaseWindowLike,
{
    let capacity = windows.len().saturating_mul(2);
    let mut out = Vec::new();
    let mut unsupported_targets = 0usize;
    for window in windows {
        if !song_lua_target_matches_player(window.player(), player) {
            continue;
        }
        if append_song_lua_ease_window_for_reserved(
            &mut out,
            window,
            timing_player,
            global_offset_seconds,
            capacity,
        ) == SongLuaRuntimeEaseAppend::Unsupported
        {
            unsupported_targets += 1;
            unsupported_window(window);
        }
    }
    song_lua_extend_ease_tails(&mut out, constant_windows);
    (out, unsupported_targets)
}

#[doc(hidden)]
pub fn build_song_lua_ease_windows_for_player_iter<Window, Windows>(
    windows: Windows,
    timing_player: &TimingData,
    player: usize,
    global_offset_seconds: f32,
    constant_windows: &[AttackMaskWindow],
    mut unsupported_window: impl FnMut(&Window),
) -> (Vec<SongLuaEaseMaskWindow>, usize)
where
    Window: SongLuaEaseWindowLike,
    Windows: IntoIterator<Item = Window>,
{
    let windows = windows.into_iter();
    let (lower, upper) = windows.size_hint();
    let capacity = upper.unwrap_or(lower).saturating_mul(2);
    let mut out = Vec::new();
    let mut unsupported_targets = 0usize;
    for window in windows {
        if !song_lua_target_matches_player(window.player(), player) {
            continue;
        }
        if append_song_lua_ease_window_for_reserved(
            &mut out,
            &window,
            timing_player,
            global_offset_seconds,
            capacity,
        ) == SongLuaRuntimeEaseAppend::Unsupported
        {
            unsupported_targets += 1;
            unsupported_window(&window);
        }
    }
    song_lua_extend_ease_tails(&mut out, constant_windows);
    (out, unsupported_targets)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SongLuaPlayerTransformValues {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub z: Option<f32>,
    pub rotation_x: Option<f32>,
    pub rotation_z: Option<f32>,
    pub rotation_y: Option<f32>,
    pub skew_x: Option<f32>,
    pub skew_y: Option<f32>,
    pub zoom_x: Option<f32>,
    pub zoom_y: Option<f32>,
    pub zoom_z: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongLuaPlayerTransform {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub z: f32,
    pub rotation_x: f32,
    pub rotation_z: f32,
    pub rotation_y: f32,
    pub skew_x: f32,
    pub skew_y: f32,
    pub zoom_x: f32,
    pub zoom_y: f32,
    pub zoom_z: f32,
}

impl Default for SongLuaPlayerTransform {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            z: 0.0,
            rotation_x: 0.0,
            rotation_z: 0.0,
            rotation_y: 0.0,
            skew_x: 0.0,
            skew_y: 0.0,
            zoom_x: 1.0,
            zoom_y: 1.0,
            zoom_z: 1.0,
        }
    }
}

pub type SongLuaPlayerTransforms = [SongLuaPlayerTransform; MAX_PLAYERS];

#[inline(always)]
#[must_use]
pub const fn song_lua_player_transforms_default() -> SongLuaPlayerTransforms {
    [SongLuaPlayerTransform {
        x: None,
        y: None,
        z: 0.0,
        rotation_x: 0.0,
        rotation_z: 0.0,
        rotation_y: 0.0,
        skew_x: 0.0,
        skew_y: 0.0,
        zoom_x: 1.0,
        zoom_y: 1.0,
        zoom_z: 1.0,
    }; MAX_PLAYERS]
}

#[inline(always)]
fn finite_transform_option(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite())
}

#[inline(always)]
fn finite_transform_or(value: Option<f32>, fallback: f32) -> f32 {
    finite_transform_option(value).unwrap_or(fallback)
}

impl SongLuaPlayerTransformValues {
    #[must_use]
    pub fn resolve(self) -> SongLuaPlayerTransform {
        SongLuaPlayerTransform {
            x: finite_transform_option(self.x),
            y: finite_transform_option(self.y),
            z: finite_transform_or(self.z, 0.0),
            rotation_x: finite_transform_or(self.rotation_x, 0.0),
            rotation_z: finite_transform_or(self.rotation_z, 0.0),
            rotation_y: finite_transform_or(self.rotation_y, 0.0),
            skew_x: finite_transform_or(self.skew_x, 0.0),
            skew_y: finite_transform_or(self.skew_y, 0.0),
            zoom_x: finite_transform_or(self.zoom_x, 1.0),
            zoom_y: finite_transform_or(self.zoom_y, 1.0),
            zoom_z: finite_transform_or(self.zoom_z, 1.0),
        }
    }
}

pub const fn song_lua_apply_player_transform_target(
    target: SongLuaEaseMaskTarget,
    value: f32,
    player: &mut SongLuaPlayerTransformValues,
) {
    if !value.is_finite() {
        return;
    }
    match target {
        SongLuaEaseMaskTarget::PlayerX => player.x = Some(value),
        SongLuaEaseMaskTarget::PlayerY => player.y = Some(value),
        SongLuaEaseMaskTarget::PlayerZ => player.z = Some(value),
        SongLuaEaseMaskTarget::PlayerRotationX => player.rotation_x = Some(value),
        SongLuaEaseMaskTarget::PlayerRotationZ => player.rotation_z = Some(value),
        SongLuaEaseMaskTarget::PlayerRotationY => player.rotation_y = Some(value),
        SongLuaEaseMaskTarget::PlayerSkewX => player.skew_x = Some(value),
        SongLuaEaseMaskTarget::PlayerSkewY => player.skew_y = Some(value),
        SongLuaEaseMaskTarget::PlayerZoom => {
            player.zoom_x = Some(value);
            player.zoom_y = Some(value);
            player.zoom_z = Some(value);
        }
        SongLuaEaseMaskTarget::PlayerZoomX => player.zoom_x = Some(value),
        SongLuaEaseMaskTarget::PlayerZoomY => player.zoom_y = Some(value),
        SongLuaEaseMaskTarget::PlayerZoomZ => player.zoom_z = Some(value),
        _ => {}
    }
}

pub fn song_lua_apply_eased_target(
    target: SongLuaEaseMaskTarget,
    value: f32,
    accel: &mut AccelOverrides,
    attack_flags: &mut AttackFlagOverrides,
    fail_type: &mut Option<GameplayFailType>,
    visual: &mut VisualOverrides,
    appearance: &mut AppearanceEffects,
    visibility: &mut VisibilityOverrides,
    scroll: &mut ScrollOverrides,
    perspective: &mut PerspectiveOverrides,
    scroll_speed: &mut Option<ScrollSpeedSetting>,
    mini_percent: &mut Option<f32>,
    player: &mut SongLuaPlayerTransformValues,
) {
    if !value.is_finite() {
        return;
    }
    match target {
        SongLuaEaseMaskTarget::AccelBoost => accel.boost = Some(value),
        SongLuaEaseMaskTarget::AccelBrake => accel.brake = Some(value),
        SongLuaEaseMaskTarget::AccelWave => accel.wave = Some(value),
        SongLuaEaseMaskTarget::AccelWavePeriod => accel.wave_period = Some(value),
        SongLuaEaseMaskTarget::AccelExpand => accel.expand = Some(value),
        SongLuaEaseMaskTarget::AccelExpandPeriod => accel.expand_period = Some(value),
        SongLuaEaseMaskTarget::AccelBoomerang => accel.boomerang = Some(value),
        SongLuaEaseMaskTarget::FailSetting => *fail_type = GameplayFailType::from_value(value),
        SongLuaEaseMaskTarget::NoAttack => attack_flags.no_attack = Some(value),
        SongLuaEaseMaskTarget::RandAttack => attack_flags.rand_attack = Some(value),
        SongLuaEaseMaskTarget::VisualModTimerType => {
            visual.mod_timer_type = ModTimerType::from_value(value)
        }
        SongLuaEaseMaskTarget::VisualDizzyHolds => visual.dizzy_holds = Some(value > 0.5),
        SongLuaEaseMaskTarget::VisualZBuffer => visual.z_buffer = Some(value > 0.5),
        SongLuaEaseMaskTarget::VisualCosecant => visual.cosecant = Some(value > 0.5),
        SongLuaEaseMaskTarget::VisualDrunk => visual.drunk = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkPeriod => visual.drunk_period = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkSpeed => visual.drunk_speed = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkOffset => visual.drunk_offset = Some(value),
        SongLuaEaseMaskTarget::VisualDizzy => visual.dizzy = Some(value),
        SongLuaEaseMaskTarget::VisualTwirl => visual.twirl = Some(value),
        SongLuaEaseMaskTarget::VisualRoll => visual.roll = Some(value),
        SongLuaEaseMaskTarget::VisualParabolaX => visual.parabola_x = Some(value),
        SongLuaEaseMaskTarget::VisualAttenuateX => visual.attenuate_x = Some(value),
        SongLuaEaseMaskTarget::VisualParabolaY => visual.parabola_y = Some(value),
        SongLuaEaseMaskTarget::VisualAttenuateY => visual.attenuate_y = Some(value),
        SongLuaEaseMaskTarget::VisualModTimerMult => visual.mod_timer_mult = Some(value),
        SongLuaEaseMaskTarget::VisualModTimerOffset => visual.mod_timer_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBumpyX => visual.bumpy_x = Some(value),
        SongLuaEaseMaskTarget::VisualBumpyXOffset => visual.bumpy_x_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBumpyXPeriod => visual.bumpy_x_period = Some(value),
        SongLuaEaseMaskTarget::VisualTanBumpy => visual.tan_bumpy = Some(value),
        SongLuaEaseMaskTarget::VisualTanBumpyOffset => visual.tan_bumpy_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTanBumpyPeriod => visual.tan_bumpy_period = Some(value),
        SongLuaEaseMaskTarget::VisualTanBumpyX => visual.tan_bumpy_x = Some(value),
        SongLuaEaseMaskTarget::VisualTanBumpyXOffset => visual.tan_bumpy_x_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTanBumpyXPeriod => visual.tan_bumpy_x_period = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkZ => visual.drunk_z = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkZOffset => visual.drunk_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkZSpeed => visual.drunk_z_speed = Some(value),
        SongLuaEaseMaskTarget::VisualDrunkZPeriod => visual.drunk_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunk => visual.tan_drunk = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkOffset => visual.tan_drunk_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkSpeed => visual.tan_drunk_speed = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkPeriod => visual.tan_drunk_period = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkZ => visual.tan_drunk_z = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkZOffset => visual.tan_drunk_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkZSpeed => visual.tan_drunk_z_speed = Some(value),
        SongLuaEaseMaskTarget::VisualTanDrunkZPeriod => visual.tan_drunk_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualDrawSize => visual.draw_size = Some(value),
        SongLuaEaseMaskTarget::VisualDrawSizeBack => visual.draw_size_back = Some(value),
        SongLuaEaseMaskTarget::VisualSquare => visual.square = Some(value),
        SongLuaEaseMaskTarget::VisualDigital => visual.digital = Some(value),
        SongLuaEaseMaskTarget::VisualSquareOffset => visual.square_offset = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalSteps => visual.digital_steps = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalOffset => visual.digital_offset = Some(value),
        SongLuaEaseMaskTarget::VisualSquarePeriod => visual.square_period = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalPeriod => visual.digital_period = Some(value),
        SongLuaEaseMaskTarget::VisualSquareZ => visual.square_z = Some(value),
        SongLuaEaseMaskTarget::VisualZigzag => visual.zigzag = Some(value),
        SongLuaEaseMaskTarget::VisualZigzagZ => visual.zigzag_z = Some(value),
        SongLuaEaseMaskTarget::VisualSquareZOffset => visual.square_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualZigzagOffset => visual.zigzag_offset = Some(value),
        SongLuaEaseMaskTarget::VisualZigzagZOffset => visual.zigzag_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualSquareZPeriod => visual.square_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualZigzagPeriod => visual.zigzag_period = Some(value),
        SongLuaEaseMaskTarget::VisualZigzagZPeriod => visual.zigzag_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualXmode => visual.xmode = Some(value),
        SongLuaEaseMaskTarget::VisualBounce => visual.bounce = Some(value),
        SongLuaEaseMaskTarget::VisualBouncePeriod => visual.bounce_period = Some(value),
        SongLuaEaseMaskTarget::VisualBounceOffset => visual.bounce_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTornadoPeriod => visual.tornado_period = Some(value),
        SongLuaEaseMaskTarget::VisualTornadoOffset => visual.tornado_offset = Some(value),
        SongLuaEaseMaskTarget::VisualParabolaZ => visual.parabola_z = Some(value),
        SongLuaEaseMaskTarget::VisualAttenuateZ => visual.attenuate_z = Some(value),
        SongLuaEaseMaskTarget::VisualConfusion => visual.confusion = Some(value),
        SongLuaEaseMaskTarget::VisualConfusionOffset => visual.confusion_offset = Some(value),
        SongLuaEaseMaskTarget::VisualConfusionXOffset => visual.confusion_x_offset = Some(value),
        SongLuaEaseMaskTarget::VisualConfusionOffsetColumn(col) => {
            if col < MAX_COLS {
                visual.confusion_offset_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualConfusionXOffsetColumn(col) => {
            if col < MAX_COLS {
                visual.confusion_x_offset_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualConfusionYOffsetColumn(col) => {
            if col < MAX_COLS {
                visual.confusion_y_offset_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualFlip => visual.flip = Some(value),
        SongLuaEaseMaskTarget::VisualInvert => visual.invert = Some(value),
        SongLuaEaseMaskTarget::VisualTornado => visual.tornado = Some(value),
        SongLuaEaseMaskTarget::VisualTipsy => visual.tipsy = Some(value),
        SongLuaEaseMaskTarget::VisualTipsySpeed => visual.tipsy_speed = Some(value),
        SongLuaEaseMaskTarget::VisualTipsyOffset => visual.tipsy_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTiny => visual.tiny = Some(value),
        SongLuaEaseMaskTarget::VisualBumpy => visual.bumpy = Some(value),
        SongLuaEaseMaskTarget::VisualBumpyOffset => visual.bumpy_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBumpyPeriod => visual.bumpy_period = Some(value),
        SongLuaEaseMaskTarget::VisualBumpyColumn(col) => {
            if col < MAX_COLS {
                visual.bumpy_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualTinyColumn(col) => {
            if col < MAX_COLS {
                visual.tiny_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualMoveXColumn(col) => {
            if col < MAX_COLS {
                visual.move_x_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualMoveYColumn(col) => {
            if col < MAX_COLS {
                visual.move_y_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualMoveZColumn(col) => {
            if col < MAX_COLS {
                visual.move_z_cols[col] = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisualPulseInner => visual.pulse_inner = Some(value),
        SongLuaEaseMaskTarget::VisualPulseOuter => visual.pulse_outer = Some(value),
        SongLuaEaseMaskTarget::VisualPulsePeriod => visual.pulse_period = Some(value),
        SongLuaEaseMaskTarget::VisualBeatPeriod => visual.beat_period = Some(value),
        SongLuaEaseMaskTarget::VisualShrinkLinear => visual.shrink_linear = Some(value),
        SongLuaEaseMaskTarget::VisualShrinkMult => visual.shrink_mult = Some(value),
        SongLuaEaseMaskTarget::VisualBounceZ => visual.bounce_z = Some(value),
        SongLuaEaseMaskTarget::VisualBounceZOffset => visual.bounce_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBounceZPeriod => visual.bounce_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalZ => visual.digital_z = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalZOffset => visual.digital_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalZPeriod => visual.digital_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualDigitalZSteps => visual.digital_z_steps = Some(value),
        SongLuaEaseMaskTarget::VisualTornadoZ => visual.tornado_z = Some(value),
        SongLuaEaseMaskTarget::VisualTornadoZOffset => visual.tornado_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualTornadoZPeriod => visual.tornado_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualSawtooth => visual.sawtooth = Some(value),
        SongLuaEaseMaskTarget::VisualSawtoothPeriod => visual.sawtooth_period = Some(value),
        SongLuaEaseMaskTarget::VisualSawtoothZ => visual.sawtooth_z = Some(value),
        SongLuaEaseMaskTarget::VisualSawtoothZPeriod => visual.sawtooth_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualConfusionX => visual.confusion_x = Some(value),
        SongLuaEaseMaskTarget::VisualConfusionY => visual.confusion_y = Some(value),
        SongLuaEaseMaskTarget::VisualConfusionYOffset => visual.confusion_y_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBeatOffset => visual.beat_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBeatMult => visual.beat_mult = Some(value),
        SongLuaEaseMaskTarget::VisualBeatY => visual.beat_y = Some(value),
        SongLuaEaseMaskTarget::VisualBeatYOffset => visual.beat_y_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBeatYMult => visual.beat_y_mult = Some(value),
        SongLuaEaseMaskTarget::VisualBeatYPeriod => visual.beat_y_period = Some(value),
        SongLuaEaseMaskTarget::VisualBeatZ => visual.beat_z = Some(value),
        SongLuaEaseMaskTarget::VisualBeatZOffset => visual.beat_z_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBeatZMult => visual.beat_z_mult = Some(value),
        SongLuaEaseMaskTarget::VisualBeatZPeriod => visual.beat_z_period = Some(value),
        SongLuaEaseMaskTarget::VisualPulseOffset => visual.pulse_offset = Some(value),
        SongLuaEaseMaskTarget::VisualBeat => visual.beat = Some(value),
        SongLuaEaseMaskTarget::VisualRandomSpeed => visual.random_speed = Some(value),
        SongLuaEaseMaskTarget::AppearanceHidden => appearance.hidden = value,
        SongLuaEaseMaskTarget::AppearanceHiddenOffset => appearance.hidden_offset = value,
        SongLuaEaseMaskTarget::AppearanceSudden => appearance.sudden = value,
        SongLuaEaseMaskTarget::AppearanceSuddenOffset => appearance.sudden_offset = value,
        SongLuaEaseMaskTarget::AppearanceStealth => appearance.stealth = value,
        SongLuaEaseMaskTarget::AppearanceStealthColumn(col) => {
            if let Some(amount) = appearance.stealth_cols.get_mut(col) {
                *amount = value;
            }
        }
        SongLuaEaseMaskTarget::AppearanceStealthType => appearance.stealth_type = value > 0.5,
        SongLuaEaseMaskTarget::AppearanceStealthPastReceptors => {
            appearance.stealth_past_receptors = value > 0.5
        }
        SongLuaEaseMaskTarget::AppearanceBlink => appearance.blink = value,
        SongLuaEaseMaskTarget::AppearanceRandomVanish => appearance.random_vanish = value,
        SongLuaEaseMaskTarget::VisibilityDark => visibility.dark = Some(value),
        SongLuaEaseMaskTarget::VisibilityDarkColumn(col) => {
            if let Some(dark) = visibility.dark_cols.get_mut(col) {
                *dark = Some(value);
            }
        }
        SongLuaEaseMaskTarget::VisibilityBlind => visibility.blind = Some(value),
        SongLuaEaseMaskTarget::VisibilityCover => visibility.cover = Some(value),
        SongLuaEaseMaskTarget::ScrollReverse => scroll.reverse = Some(value),
        SongLuaEaseMaskTarget::ScrollSplit => scroll.split = Some(value),
        SongLuaEaseMaskTarget::ScrollAlternate => scroll.alternate = Some(value),
        SongLuaEaseMaskTarget::ScrollCross => scroll.cross = Some(value),
        SongLuaEaseMaskTarget::ScrollCentered => scroll.centered = Some(value),
        SongLuaEaseMaskTarget::PerspectiveTilt => perspective.tilt = Some(value),
        SongLuaEaseMaskTarget::PerspectiveSkew => perspective.skew = Some(value),
        SongLuaEaseMaskTarget::ScrollSpeedX => {
            *scroll_speed = Some(ScrollSpeedSetting::XMod(value));
        }
        SongLuaEaseMaskTarget::ScrollSpeedC => {
            if value > 0.0 {
                *scroll_speed = Some(ScrollSpeedSetting::CMod(value));
            }
        }
        SongLuaEaseMaskTarget::ScrollSpeedM => {
            if value > 0.0 {
                *scroll_speed = Some(ScrollSpeedSetting::MMod(value));
            }
        }
        SongLuaEaseMaskTarget::MiniPercent => *mini_percent = Some(value),
        SongLuaEaseMaskTarget::PlayerX
        | SongLuaEaseMaskTarget::PlayerY
        | SongLuaEaseMaskTarget::PlayerZ
        | SongLuaEaseMaskTarget::PlayerRotationX
        | SongLuaEaseMaskTarget::PlayerRotationZ
        | SongLuaEaseMaskTarget::PlayerRotationY
        | SongLuaEaseMaskTarget::PlayerSkewX
        | SongLuaEaseMaskTarget::PlayerSkewY
        | SongLuaEaseMaskTarget::PlayerZoom
        | SongLuaEaseMaskTarget::PlayerZoomX
        | SongLuaEaseMaskTarget::PlayerZoomY
        | SongLuaEaseMaskTarget::PlayerZoomZ => {
            song_lua_apply_player_transform_target(target, value, player);
        }
    }
}

#[must_use]
pub fn attack_mask_window_from_parts(
    attack: &ChartAttackWindow,
    mods: ParsedAttackMods,
) -> Option<AttackMaskWindow> {
    attack_mask_window_from_values(attack.start_second, attack.len_seconds, mods)
}

fn attack_mask_window_from_values(
    start_second: f32,
    len_seconds: f32,
    mods: ParsedAttackMods,
) -> Option<AttackMaskWindow> {
    if !mods.has_runtime_mask_effect() && !mods.has_chart_effect() {
        return None;
    }
    let end_second = start_second + len_seconds.max(0.0);
    if !start_second.is_finite() || !end_second.is_finite() || end_second <= start_second {
        return None;
    }
    Some(AttackMaskWindow {
        clock: AttackMaskClock::NativePlayerState,
        start_second,
        end_second,
        sustain_end_second: end_second,
        persist_after_end: false,
        clear_all: mods.clear_all,
        chart: ChartAttackEffects {
            insert_mask: mods.insert_mask,
            remove_mask: mods.remove_mask,
            holds_mask: mods.holds_mask,
            turn_bits: turn_option_bits(mods.turn_option),
        },
        accel: mods.accel,
        accel_speed: mods.accel_speed,
        fail_type: mods.fail_type,
        attack_flags: mods.attack_flags,
        attack_flag_speed: mods.attack_flag_speed,
        visual: mods.visual,
        visual_speed: mods.visual_speed,
        appearance: mods.appearance,
        appearance_speed: mods.appearance_speed,
        visibility: mods.visibility,
        visibility_speed: mods.visibility_speed,
        scroll: mods.scroll,
        scroll_approach_speed: mods.scroll_approach_speed,
        perspective: mods.perspective,
        perspective_speed: mods.perspective_speed,
        scroll_speed: mods.scroll_speed,
        mini_percent: mods.mini_percent,
        mini_mode: MiniAttackMode::Absolute,
        mini_speed: mods.mini_speed,
    })
}

#[must_use]
pub fn build_attack_mask_windows(attacks: &[ChartAttackWindow]) -> Vec<AttackMaskWindow> {
    if attacks.is_empty() {
        return Vec::new();
    }
    let mut windows = Vec::with_capacity(attacks.len());
    for attack in attacks {
        if let Some(window) = attack_mask_window_from_parts(attack, parse_attack_mods(&attack.mods))
        {
            windows.push(window);
        }
    }
    windows
}

#[inline(always)]
#[must_use]
pub const fn song_lua_player_transform_target(target: SongLuaEaseMaskTarget) -> bool {
    matches!(
        target,
        SongLuaEaseMaskTarget::PlayerX
            | SongLuaEaseMaskTarget::PlayerY
            | SongLuaEaseMaskTarget::PlayerZ
            | SongLuaEaseMaskTarget::PlayerRotationX
            | SongLuaEaseMaskTarget::PlayerRotationZ
            | SongLuaEaseMaskTarget::PlayerRotationY
            | SongLuaEaseMaskTarget::PlayerSkewX
            | SongLuaEaseMaskTarget::PlayerSkewY
            | SongLuaEaseMaskTarget::PlayerZoom
            | SongLuaEaseMaskTarget::PlayerZoomX
            | SongLuaEaseMaskTarget::PlayerZoomY
            | SongLuaEaseMaskTarget::PlayerZoomZ
    )
}

#[inline(always)]
fn song_lua_constant_sets_target(window: &AttackMaskWindow, target: SongLuaEaseMaskTarget) -> bool {
    if window.clear_all && !song_lua_player_transform_target(target) {
        return true;
    }
    match target {
        SongLuaEaseMaskTarget::AccelBoost => window.accel.boost.is_some(),
        SongLuaEaseMaskTarget::AccelBrake => window.accel.brake.is_some(),
        SongLuaEaseMaskTarget::AccelWave => window.accel.wave.is_some(),
        SongLuaEaseMaskTarget::AccelWavePeriod => window.accel.wave_period.is_some(),
        SongLuaEaseMaskTarget::AccelExpand => window.accel.expand.is_some(),
        SongLuaEaseMaskTarget::AccelExpandPeriod => window.accel.expand_period.is_some(),
        SongLuaEaseMaskTarget::AccelBoomerang => window.accel.boomerang.is_some(),
        SongLuaEaseMaskTarget::FailSetting => window.fail_type.is_some(),
        SongLuaEaseMaskTarget::NoAttack => window.attack_flags.no_attack.is_some(),
        SongLuaEaseMaskTarget::RandAttack => window.attack_flags.rand_attack.is_some(),
        SongLuaEaseMaskTarget::VisualModTimerType => window.visual.mod_timer_type.is_some(),
        SongLuaEaseMaskTarget::VisualDizzyHolds => window.visual.dizzy_holds.is_some(),
        SongLuaEaseMaskTarget::VisualZBuffer => window.visual.z_buffer.is_some(),
        SongLuaEaseMaskTarget::VisualCosecant => window.visual.cosecant.is_some(),
        SongLuaEaseMaskTarget::VisualDrunk => window.visual.drunk.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkPeriod => window.visual.drunk_period.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkSpeed => window.visual.drunk_speed.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkOffset => window.visual.drunk_offset.is_some(),
        SongLuaEaseMaskTarget::VisualDizzy => window.visual.dizzy.is_some(),
        SongLuaEaseMaskTarget::VisualTwirl => window.visual.twirl.is_some(),
        SongLuaEaseMaskTarget::VisualRoll => window.visual.roll.is_some(),
        SongLuaEaseMaskTarget::VisualParabolaX => window.visual.parabola_x.is_some(),
        SongLuaEaseMaskTarget::VisualAttenuateX => window.visual.attenuate_x.is_some(),
        SongLuaEaseMaskTarget::VisualParabolaY => window.visual.parabola_y.is_some(),
        SongLuaEaseMaskTarget::VisualAttenuateY => window.visual.attenuate_y.is_some(),
        SongLuaEaseMaskTarget::VisualModTimerMult => window.visual.mod_timer_mult.is_some(),
        SongLuaEaseMaskTarget::VisualModTimerOffset => window.visual.mod_timer_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBumpyX => window.visual.bumpy_x.is_some(),
        SongLuaEaseMaskTarget::VisualBumpyXOffset => window.visual.bumpy_x_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBumpyXPeriod => window.visual.bumpy_x_period.is_some(),
        SongLuaEaseMaskTarget::VisualTanBumpy => window.visual.tan_bumpy.is_some(),
        SongLuaEaseMaskTarget::VisualTanBumpyOffset => window.visual.tan_bumpy_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTanBumpyPeriod => window.visual.tan_bumpy_period.is_some(),
        SongLuaEaseMaskTarget::VisualTanBumpyX => window.visual.tan_bumpy_x.is_some(),
        SongLuaEaseMaskTarget::VisualTanBumpyXOffset => window.visual.tan_bumpy_x_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTanBumpyXPeriod => window.visual.tan_bumpy_x_period.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkZ => window.visual.drunk_z.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkZOffset => window.visual.drunk_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkZSpeed => window.visual.drunk_z_speed.is_some(),
        SongLuaEaseMaskTarget::VisualDrunkZPeriod => window.visual.drunk_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunk => window.visual.tan_drunk.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkOffset => window.visual.tan_drunk_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkSpeed => window.visual.tan_drunk_speed.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkPeriod => window.visual.tan_drunk_period.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkZ => window.visual.tan_drunk_z.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkZOffset => window.visual.tan_drunk_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkZSpeed => window.visual.tan_drunk_z_speed.is_some(),
        SongLuaEaseMaskTarget::VisualTanDrunkZPeriod => window.visual.tan_drunk_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualDrawSize => window.visual.draw_size.is_some(),
        SongLuaEaseMaskTarget::VisualDrawSizeBack => window.visual.draw_size_back.is_some(),
        SongLuaEaseMaskTarget::VisualSquare => window.visual.square.is_some(),
        SongLuaEaseMaskTarget::VisualDigital => window.visual.digital.is_some(),
        SongLuaEaseMaskTarget::VisualSquareOffset => window.visual.square_offset.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalSteps => window.visual.digital_steps.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalOffset => window.visual.digital_offset.is_some(),
        SongLuaEaseMaskTarget::VisualSquarePeriod => window.visual.square_period.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalPeriod => window.visual.digital_period.is_some(),
        SongLuaEaseMaskTarget::VisualSquareZ => window.visual.square_z.is_some(),
        SongLuaEaseMaskTarget::VisualZigzag => window.visual.zigzag.is_some(),
        SongLuaEaseMaskTarget::VisualZigzagZ => window.visual.zigzag_z.is_some(),
        SongLuaEaseMaskTarget::VisualSquareZOffset => window.visual.square_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualZigzagOffset => window.visual.zigzag_offset.is_some(),
        SongLuaEaseMaskTarget::VisualZigzagZOffset => window.visual.zigzag_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualSquareZPeriod => window.visual.square_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualZigzagPeriod => window.visual.zigzag_period.is_some(),
        SongLuaEaseMaskTarget::VisualZigzagZPeriod => window.visual.zigzag_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualXmode => window.visual.xmode.is_some(),
        SongLuaEaseMaskTarget::VisualBounce => window.visual.bounce.is_some(),
        SongLuaEaseMaskTarget::VisualBouncePeriod => window.visual.bounce_period.is_some(),
        SongLuaEaseMaskTarget::VisualBounceOffset => window.visual.bounce_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTornadoPeriod => window.visual.tornado_period.is_some(),
        SongLuaEaseMaskTarget::VisualTornadoOffset => window.visual.tornado_offset.is_some(),
        SongLuaEaseMaskTarget::VisualParabolaZ => window.visual.parabola_z.is_some(),
        SongLuaEaseMaskTarget::VisualAttenuateZ => window.visual.attenuate_z.is_some(),
        SongLuaEaseMaskTarget::VisualConfusion => window.visual.confusion.is_some(),
        SongLuaEaseMaskTarget::VisualConfusionOffset => window.visual.confusion_offset.is_some(),
        SongLuaEaseMaskTarget::VisualConfusionXOffset => window.visual.confusion_x_offset.is_some(),
        SongLuaEaseMaskTarget::VisualConfusionOffsetColumn(col) => window
            .visual
            .confusion_offset_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualConfusionXOffsetColumn(col) => window
            .visual
            .confusion_x_offset_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualConfusionYOffsetColumn(col) => window
            .visual
            .confusion_y_offset_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualFlip => window.visual.flip.is_some(),
        SongLuaEaseMaskTarget::VisualInvert => window.visual.invert.is_some(),
        SongLuaEaseMaskTarget::VisualTornado => window.visual.tornado.is_some(),
        SongLuaEaseMaskTarget::VisualTipsy => window.visual.tipsy.is_some(),
        SongLuaEaseMaskTarget::VisualTipsySpeed => window.visual.tipsy_speed.is_some(),
        SongLuaEaseMaskTarget::VisualTipsyOffset => window.visual.tipsy_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTiny => window.visual.tiny.is_some(),
        SongLuaEaseMaskTarget::VisualBumpy => window.visual.bumpy.is_some(),
        SongLuaEaseMaskTarget::VisualBumpyOffset => window.visual.bumpy_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBumpyPeriod => window.visual.bumpy_period.is_some(),
        SongLuaEaseMaskTarget::VisualBumpyColumn(col) => window
            .visual
            .bumpy_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualTinyColumn(col) => window
            .visual
            .tiny_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualMoveXColumn(col) => window
            .visual
            .move_x_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualMoveYColumn(col) => window
            .visual
            .move_y_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualMoveZColumn(col) => window
            .visual
            .move_z_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisualPulseInner => window.visual.pulse_inner.is_some(),
        SongLuaEaseMaskTarget::VisualPulseOuter => window.visual.pulse_outer.is_some(),
        SongLuaEaseMaskTarget::VisualPulsePeriod => window.visual.pulse_period.is_some(),
        SongLuaEaseMaskTarget::VisualBeatPeriod => window.visual.beat_period.is_some(),
        SongLuaEaseMaskTarget::VisualShrinkLinear => window.visual.shrink_linear.is_some(),
        SongLuaEaseMaskTarget::VisualShrinkMult => window.visual.shrink_mult.is_some(),
        SongLuaEaseMaskTarget::VisualBounceZ => window.visual.bounce_z.is_some(),
        SongLuaEaseMaskTarget::VisualBounceZOffset => window.visual.bounce_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBounceZPeriod => window.visual.bounce_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalZ => window.visual.digital_z.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalZOffset => window.visual.digital_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalZPeriod => window.visual.digital_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualDigitalZSteps => window.visual.digital_z_steps.is_some(),
        SongLuaEaseMaskTarget::VisualTornadoZ => window.visual.tornado_z.is_some(),
        SongLuaEaseMaskTarget::VisualTornadoZOffset => window.visual.tornado_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualTornadoZPeriod => window.visual.tornado_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualSawtooth => window.visual.sawtooth.is_some(),
        SongLuaEaseMaskTarget::VisualSawtoothPeriod => window.visual.sawtooth_period.is_some(),
        SongLuaEaseMaskTarget::VisualSawtoothZ => window.visual.sawtooth_z.is_some(),
        SongLuaEaseMaskTarget::VisualSawtoothZPeriod => window.visual.sawtooth_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualConfusionX => window.visual.confusion_x.is_some(),
        SongLuaEaseMaskTarget::VisualConfusionY => window.visual.confusion_y.is_some(),
        SongLuaEaseMaskTarget::VisualConfusionYOffset => window.visual.confusion_y_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBeatOffset => window.visual.beat_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBeatMult => window.visual.beat_mult.is_some(),
        SongLuaEaseMaskTarget::VisualBeatY => window.visual.beat_y.is_some(),
        SongLuaEaseMaskTarget::VisualBeatYOffset => window.visual.beat_y_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBeatYMult => window.visual.beat_y_mult.is_some(),
        SongLuaEaseMaskTarget::VisualBeatYPeriod => window.visual.beat_y_period.is_some(),
        SongLuaEaseMaskTarget::VisualBeatZ => window.visual.beat_z.is_some(),
        SongLuaEaseMaskTarget::VisualBeatZOffset => window.visual.beat_z_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBeatZMult => window.visual.beat_z_mult.is_some(),
        SongLuaEaseMaskTarget::VisualBeatZPeriod => window.visual.beat_z_period.is_some(),
        SongLuaEaseMaskTarget::VisualPulseOffset => window.visual.pulse_offset.is_some(),
        SongLuaEaseMaskTarget::VisualBeat => window.visual.beat.is_some(),
        SongLuaEaseMaskTarget::VisualRandomSpeed => window.visual.random_speed.is_some(),
        SongLuaEaseMaskTarget::AppearanceHidden => window.appearance.hidden.is_some(),
        SongLuaEaseMaskTarget::AppearanceHiddenOffset => window.appearance.hidden_offset.is_some(),
        SongLuaEaseMaskTarget::AppearanceSudden => window.appearance.sudden.is_some(),
        SongLuaEaseMaskTarget::AppearanceSuddenOffset => window.appearance.sudden_offset.is_some(),
        SongLuaEaseMaskTarget::AppearanceStealth => window.appearance.stealth.is_some(),
        SongLuaEaseMaskTarget::AppearanceStealthColumn(col) => window
            .appearance
            .stealth_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::AppearanceStealthType => window.appearance.stealth_type.is_some(),
        SongLuaEaseMaskTarget::AppearanceStealthPastReceptors => {
            window.appearance.stealth_past_receptors.is_some()
        }
        SongLuaEaseMaskTarget::AppearanceBlink => window.appearance.blink.is_some(),
        SongLuaEaseMaskTarget::AppearanceRandomVanish => window.appearance.random_vanish.is_some(),
        SongLuaEaseMaskTarget::VisibilityDark => window.visibility.dark.is_some(),
        SongLuaEaseMaskTarget::VisibilityDarkColumn(col) => window
            .visibility
            .dark_cols
            .get(col)
            .is_some_and(Option::is_some),
        SongLuaEaseMaskTarget::VisibilityBlind => window.visibility.blind.is_some(),
        SongLuaEaseMaskTarget::VisibilityCover => window.visibility.cover.is_some(),
        SongLuaEaseMaskTarget::ScrollReverse => window.scroll.reverse.is_some(),
        SongLuaEaseMaskTarget::ScrollSplit => window.scroll.split.is_some(),
        SongLuaEaseMaskTarget::ScrollAlternate => window.scroll.alternate.is_some(),
        SongLuaEaseMaskTarget::ScrollCross => window.scroll.cross.is_some(),
        SongLuaEaseMaskTarget::ScrollCentered => window.scroll.centered.is_some(),
        SongLuaEaseMaskTarget::PerspectiveTilt => window.perspective.tilt.is_some(),
        SongLuaEaseMaskTarget::PerspectiveSkew => window.perspective.skew.is_some(),
        SongLuaEaseMaskTarget::ScrollSpeedX
        | SongLuaEaseMaskTarget::ScrollSpeedC
        | SongLuaEaseMaskTarget::ScrollSpeedM => window.scroll_speed.is_some(),
        SongLuaEaseMaskTarget::MiniPercent => window.mini_percent.is_some(),
        SongLuaEaseMaskTarget::PlayerX
        | SongLuaEaseMaskTarget::PlayerY
        | SongLuaEaseMaskTarget::PlayerZ
        | SongLuaEaseMaskTarget::PlayerRotationX
        | SongLuaEaseMaskTarget::PlayerRotationZ
        | SongLuaEaseMaskTarget::PlayerRotationY
        | SongLuaEaseMaskTarget::PlayerSkewX
        | SongLuaEaseMaskTarget::PlayerSkewY
        | SongLuaEaseMaskTarget::PlayerZoom
        | SongLuaEaseMaskTarget::PlayerZoomX
        | SongLuaEaseMaskTarget::PlayerZoomY
        | SongLuaEaseMaskTarget::PlayerZoomZ => false,
    }
}

fn song_lua_constant_cutoff_second(
    constant: &AttackMaskWindow,
    window: &SongLuaEaseMaskWindow,
    epsilon: f32,
) -> Option<f32> {
    if !constant.start_second.is_finite()
        || !constant.end_second.is_finite()
        || !window.end_second.is_finite()
        || !song_lua_constant_sets_target(constant, window.target)
    {
        return None;
    }
    if constant.end_second <= window.end_second + epsilon {
        return None;
    }
    if constant.start_second <= window.end_second + epsilon {
        Some(window.end_second)
    } else {
        Some(constant.start_second)
    }
}

const SONG_LUA_TAIL_STACK_CAPACITY: usize = 256;

fn with_song_lua_tail_indices<Output>(
    len: usize,
    use_indices: impl FnOnce(&mut [usize]) -> Output,
) -> Output {
    if len <= SONG_LUA_TAIL_STACK_CAPACITY {
        let mut values = [0; SONG_LUA_TAIL_STACK_CAPACITY];
        for (index, value) in values.iter_mut().take(len).enumerate() {
            *value = index;
        }
        use_indices(&mut values[..len])
    } else {
        let mut values = (0..len).collect::<Vec<_>>();
        use_indices(&mut values)
    }
}

fn song_lua_extend_ease_tails_nonfinite(
    out: &mut [SongLuaEaseMaskWindow],
    constants: &[AttackMaskWindow],
) {
    const SAME_TICK_EPSILON: f32 = 0.001;

    for i in 0..out.len() {
        let window = &out[i];
        let default_end = if window.sustain_end_second > window.end_second + SAME_TICK_EPSILON {
            window.sustain_end_second
        } else {
            f32::MAX
        };
        let cutoff_second = out
            .iter()
            .enumerate()
            .filter_map(|(j, other)| {
                if i == j
                    || other.target != window.target
                    || !other.start_second.is_finite()
                    || other.start_second <= window.start_second + SAME_TICK_EPSILON
                {
                    None
                } else {
                    Some(other.start_second)
                }
            })
            .fold(None::<f32>, |acc, start| {
                Some(match acc {
                    Some(current) => current.min(start),
                    None => start,
                })
            });
        let constant_cutoff = constants
            .iter()
            .filter_map(|constant| {
                song_lua_constant_cutoff_second(constant, window, SAME_TICK_EPSILON)
            })
            .fold(cutoff_second, |acc, start| {
                Some(match acc {
                    Some(current) => current.min(start),
                    None => start,
                })
            });
        out[i].sustain_end_second =
            constant_cutoff.map_or(default_end, |cutoff| default_end.min(cutoff));
    }
}

pub fn song_lua_extend_ease_tails(
    out: &mut [SongLuaEaseMaskWindow],
    constants: &[AttackMaskWindow],
) {
    if out.iter().any(|window| !window.start_second.is_finite()) {
        song_lua_extend_ease_tails_nonfinite(out, constants);
        return;
    }
    let compare = |left: &SongLuaEaseMaskWindow, right: &SongLuaEaseMaskWindow| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.start_second.total_cmp(&right.start_second))
    };
    // Existing order already includes stable original-index ties. Reuse it
    // directly instead of allocating and sorting an identity permutation.
    if out
        .windows(2)
        .all(|pair| compare(&pair[0], &pair[1]) != std::cmp::Ordering::Greater)
    {
        song_lua_extend_ease_tails_ordered(out, constants, |position| position);
    } else {
        with_song_lua_tail_indices(out.len(), |indices| {
            indices.sort_unstable_by(|&left, &right| {
                compare(&out[left], &out[right]).then_with(|| left.cmp(&right))
            });
            song_lua_extend_ease_tails_ordered(out, constants, |position| indices[position]);
        });
    }
}

fn song_lua_extend_ease_tails_ordered(
    out: &mut [SongLuaEaseMaskWindow],
    constants: &[AttackMaskWindow],
    index_at: impl Fn(usize) -> usize,
) {
    const SAME_TICK_EPSILON: f32 = 0.001;

    // Bounded stack scratch avoids adding heap traffic to preparation.
    // Larger constant sets retain the scalar scan.
    let mut cutoffs = [(0.0f32, 0.0f32); SONG_LUA_TAIL_STACK_CAPACITY];
    let mut group_start = 0;
    while group_start < out.len() {
        let target = out[index_at(group_start)].target;
        let mut group_end = group_start + 1;
        while group_end < out.len() && out[index_at(group_end)].target == target {
            group_end += 1;
        }
        let indexed_constants = (8..=SONG_LUA_TAIL_STACK_CAPACITY).contains(&constants.len())
            && group_end - group_start >= 32;
        let mut cutoff_len = 0;
        if indexed_constants {
            for constant in constants {
                if constant.start_second.is_finite()
                    && constant.end_second.is_finite()
                    && song_lua_constant_sets_target(constant, target)
                {
                    cutoffs[cutoff_len] = (constant.end_second, constant.start_second);
                    cutoff_len += 1;
                }
            }
            cutoffs[..cutoff_len].sort_unstable_by(|left, right| left.0.total_cmp(&right.0));
            let mut earliest = f32::INFINITY;
            for cutoff in cutoffs[..cutoff_len].iter_mut().rev() {
                earliest = earliest.min(cutoff.1);
                cutoff.1 = earliest;
            }
        }
        let mut next = group_start + 1;
        for position in group_start..group_end {
            next = next.max(position + 1);
            let index = index_at(position);
            let start_second = out[index].start_second;
            while next < group_end
                && out[index_at(next)].start_second <= start_second + SAME_TICK_EPSILON
            {
                next += 1;
            }

            let window = &out[index];
            let default_end = if window.sustain_end_second > window.end_second + SAME_TICK_EPSILON {
                window.sustain_end_second
            } else {
                f32::MAX
            };
            let next_start = (next < group_end).then(|| out[index_at(next)].start_second);
            let cutoff_second = if indexed_constants && window.end_second.is_finite() {
                let boundary = window.end_second + SAME_TICK_EPSILON;
                let first = cutoffs[..cutoff_len].partition_point(|cutoff| cutoff.0 <= boundary);
                let earliest = cutoffs[..cutoff_len].get(first).map(|cutoff| cutoff.1);
                match earliest {
                    Some(start) if start <= boundary => Some(
                        next_start.map_or(window.end_second, |next| next.min(window.end_second)),
                    ),
                    // Retain original fold order for opposite signed zeros.
                    Some(0.0) => constants
                        .iter()
                        .filter_map(|constant| {
                            song_lua_constant_cutoff_second(constant, window, SAME_TICK_EPSILON)
                        })
                        .fold(next_start, |acc, start| {
                            Some(acc.map_or(start, |current| current.min(start)))
                        }),
                    Some(start) => Some(next_start.map_or(start, |next| next.min(start))),
                    None => next_start,
                }
            } else {
                constants
                    .iter()
                    .filter_map(|constant| {
                        song_lua_constant_cutoff_second(constant, window, SAME_TICK_EPSILON)
                    })
                    .fold(next_start, |acc, start| {
                        Some(acc.map_or(start, |current| current.min(start)))
                    })
            };
            out[index].sustain_end_second =
                cutoff_second.map_or(default_end, |cutoff| default_end.min(cutoff));
        }
        group_start = group_end;
    }
}

fn song_lua_extend_column_offset_tails_nonfinite(out: &mut [SongLuaColumnOffsetWindowRuntime]) {
    const SAME_TICK_EPSILON: f32 = 0.001;

    for i in 0..out.len() {
        let window = &out[i];
        let default_end = if window.sustain_end_second > window.end_second + SAME_TICK_EPSILON {
            window.sustain_end_second
        } else {
            f32::MAX
        };
        let cutoff_second = out
            .iter()
            .enumerate()
            .filter_map(|(j, other)| {
                if i == j
                    || other.column != window.column
                    || other.target != window.target
                    || !other.start_second.is_finite()
                    || other.start_second <= window.start_second + SAME_TICK_EPSILON
                {
                    None
                } else {
                    Some(other.start_second)
                }
            })
            .fold(None::<f32>, |acc, start| {
                Some(match acc {
                    Some(current) => current.min(start),
                    None => start,
                })
            });
        out[i].sustain_end_second =
            cutoff_second.map_or(default_end, |cutoff| default_end.min(cutoff));
    }
}

pub fn song_lua_extend_column_offset_tails(out: &mut [SongLuaColumnOffsetWindowRuntime]) {
    if out.iter().any(|window| !window.start_second.is_finite()) {
        song_lua_extend_column_offset_tails_nonfinite(out);
        return;
    }
    let compare = |left: &SongLuaColumnOffsetWindowRuntime,
                   right: &SongLuaColumnOffsetWindowRuntime| {
        left.column
            .cmp(&right.column)
            .then_with(|| left.target.cmp(&right.target))
            .then_with(|| left.start_second.total_cmp(&right.start_second))
    };
    // Ordered input already has the original-index tie order. Extend tails
    // directly, without creating an identity index vector.
    if out
        .windows(2)
        .all(|pair| compare(&pair[0], &pair[1]) != std::cmp::Ordering::Greater)
    {
        song_lua_extend_column_offset_tails_ordered(out, |position| position);
    } else {
        with_song_lua_tail_indices(out.len(), |indices| {
            indices.sort_unstable_by(|&left, &right| {
                compare(&out[left], &out[right]).then_with(|| left.cmp(&right))
            });
            song_lua_extend_column_offset_tails_ordered(out, |position| indices[position]);
        });
    }
}

fn song_lua_extend_column_offset_tails_ordered(
    out: &mut [SongLuaColumnOffsetWindowRuntime],
    index_at: impl Fn(usize) -> usize,
) {
    const SAME_TICK_EPSILON: f32 = 0.001;

    let mut group_start = 0;
    while group_start < out.len() {
        let column = out[index_at(group_start)].column;
        let target = out[index_at(group_start)].target;
        // Groups are contiguous in both traversal orders. Find their end
        // with the parent's binary partition rather than rescanning them.
        let mut group_end = group_start;
        let mut remaining = out.len() - group_start;
        while remaining > 0 {
            let half = remaining / 2;
            let middle = group_end + half;
            let window = &out[index_at(middle)];
            if window.column == column && window.target == target {
                group_end = middle + 1;
                remaining -= half + 1;
            } else {
                remaining = half;
            }
        }
        let mut next = group_start + 1;
        for position in group_start..group_end {
            next = next.max(position + 1);
            let index = index_at(position);
            let start_second = out[index].start_second;
            while next < group_end
                && out[index_at(next)].start_second <= start_second + SAME_TICK_EPSILON
            {
                next += 1;
            }
            let window = &out[index];
            let default_end = if window.sustain_end_second > window.end_second + SAME_TICK_EPSILON {
                window.sustain_end_second
            } else {
                f32::MAX
            };
            out[index].sustain_end_second = if next < group_end {
                default_end.min(out[index_at(next)].start_second)
            } else {
                default_end
            };
        }
        group_start = group_end;
    }
}

#[inline(always)]
#[must_use]
pub fn song_lua_note_hidden(windows: &SongLuaNoteHideWindows, local_col: usize, beat: f32) -> bool {
    windows.hidden(local_col, beat)
}

/// Linear fallback for invalid range metadata and non-finite beat values.
#[inline]
#[must_use]
fn song_lua_note_hidden_linear(
    windows: &SongLuaNoteHideWindows,
    local_col: usize,
    beat: f32,
) -> bool {
    const EPS: f32 = 1.0e-4;
    windows.column_windows(local_col).iter().any(|window| {
        window.column == local_col
            && beat + EPS >= window.start_beat
            && beat <= window.end_beat + EPS
    })
}

#[inline(always)]
pub fn offset_song_lua_message_events(events: &mut [SongLuaOverlayMessageRuntime], delta: f32) {
    if !delta.is_finite() || delta.abs() <= f32::EPSILON {
        return;
    }
    for event in events {
        event.event_second += delta;
    }
}

#[must_use]
pub fn group_song_lua_overlay_eases<StateDelta>(
    overlay_count: usize,
    mut overlay_eases: Vec<SongLuaOverlayEaseWindowRuntime<StateDelta>>,
) -> (
    Vec<SongLuaOverlayEaseWindowRuntime<StateDelta>>,
    Vec<std::ops::Range<usize>>,
) {
    overlay_eases.retain(|ease| ease.overlay_index < overlay_count);
    let compare = |left: &SongLuaOverlayEaseWindowRuntime<StateDelta>,
                   right: &SongLuaOverlayEaseWindowRuntime<StateDelta>| {
        left.overlay_index
            .cmp(&right.overlay_index)
            .then_with(|| left.start_second.total_cmp(&right.start_second))
            .then_with(|| left.end_second.total_cmp(&right.end_second))
            .then_with(|| left.sustain_end_second.total_cmp(&right.sustain_end_second))
    };
    if overlay_eases.len() >= 64
        && std::mem::size_of::<SongLuaOverlayEaseWindowRuntime<StateDelta>>() >= 128
    {
        // Sort compact indices rather than copying large state deltas through
        // stable-sort scratch. Original indices preserve the order of ties.
        if !overlay_eases
            .windows(2)
            .all(|pair| compare(&pair[0], &pair[1]) != std::cmp::Ordering::Greater)
        {
            let mut order: Vec<usize> = (0..overlay_eases.len()).collect();
            order.sort_unstable_by(|&left, &right| {
                compare(&overlay_eases[left], &overlay_eases[right]).then_with(|| left.cmp(&right))
            });
            // Apply each gather cycle in place, marking visited indices with
            // their identity. StateDelta needs neither Clone nor Copy.
            for first in 0..order.len() {
                let mut current = first;
                loop {
                    let next = order[current];
                    order[current] = current;
                    if next == first {
                        break;
                    }
                    overlay_eases.swap(current, next);
                    current = next;
                }
            }
        }
    } else {
        overlay_eases.sort_by(compare);
    }
    let mut ranges = Vec::with_capacity(overlay_count);
    let mut end = 0;
    for overlay_index in 0..overlay_count {
        let start = end;
        while end < overlay_eases.len() && overlay_eases[end].overlay_index == overlay_index {
            end += 1;
        }
        ranges.push(start..end);
    }
    (overlay_eases, ranges)
}

#[inline(always)]
pub fn offset_song_lua_overlay_eases<StateDelta>(
    eases: &mut [SongLuaOverlayEaseWindowRuntime<StateDelta>],
    delta: f32,
) {
    if !delta.is_finite() || delta.abs() <= f32::EPSILON {
        return;
    }
    for ease in eases {
        ease.start_second += delta;
        ease.end_second += delta;
        ease.sustain_end_second += delta;
        ease.cutoff_second = ease.cutoff_second.map(|cutoff| cutoff + delta);
    }
}

#[inline(always)]
fn song_lua_lerp_unclamped(a: f32, b: f32, t: f32) -> f32 {
    (b - a).mul_add(t, a)
}

#[must_use]
pub fn song_lua_ease_window_value(window: &SongLuaEaseMaskWindow, now: f32) -> Option<f32> {
    if !now.is_finite()
        || !window.start_second.is_finite()
        || !window.sustain_end_second.is_finite()
        || !window.from.is_finite()
        || !window.to.is_finite()
        || now < window.start_second
        || now >= window.sustain_end_second
    {
        return None;
    }
    if !window.end_second.is_finite()
        || window.end_second <= window.start_second
        || now >= window.end_second
    {
        return Some(window.to);
    }
    let duration = window.end_second - window.start_second;
    if duration <= f32::EPSILON {
        return Some(window.to);
    }
    let factor = window.easing.factor(
        (now - window.start_second) / duration,
        window.opt1,
        window.opt2,
    );
    let value = song_lua_lerp_unclamped(window.from, window.to, factor);
    if value.is_finite() {
        Some(value)
    } else {
        Some(window.to)
    }
}

#[inline(always)]
#[must_use]
pub fn chart_attack_row_range(
    attack: &ChartAttackWindow,
    timing_player: &TimingData,
) -> Option<(usize, usize)> {
    chart_attack_row_range_values(attack.start_second, attack.len_seconds, timing_player)
}

#[inline(always)]
fn chart_attack_row_range_values(
    start_second: f32,
    len_seconds: f32,
    timing_player: &TimingData,
) -> Option<(usize, usize)> {
    let start_beat = timing_player.get_beat_for_time(start_second);
    let end_beat = timing_player.get_beat_for_time(start_second + len_seconds);
    let rows_per_beat = ROWS_PER_BEAT.max(1) as f32;
    let start_row = (start_beat.max(0.0) * rows_per_beat).round() as usize;
    let end_row = (end_beat.max(0.0) * rows_per_beat).round() as usize;
    (end_row >= start_row).then_some((start_row, end_row))
}

#[inline(always)]
#[must_use]
pub const fn chart_attack_turn_seed(base_seed: u64, player: usize, window_index: usize) -> u64 {
    base_seed
        ^ (0x9E37_79B9_u64.wrapping_mul(player as u64 + 1))
        ^ ((window_index as u64).wrapping_mul(0xA5A5_5A5A_u64))
}

pub fn apply_attack_turn_mod(
    notes: &mut [Note],
    col_offset: usize,
    cols: usize,
    turn_option: GameplayTurnOption,
    seed: u64,
    player: usize,
) {
    if notes.is_empty() || turn_option == GameplayTurnOption::None {
        return;
    }
    let note_range = (0usize, notes.len());
    match turn_option {
        GameplayTurnOption::None => {}
        GameplayTurnOption::Blender => {
            apply_turn_permutation(
                notes,
                note_range,
                col_offset,
                cols,
                GameplayTurnOption::Shuffle,
                seed,
            );
            apply_super_shuffle_taps(
                notes,
                note_range,
                col_offset,
                cols,
                seed ^ (0xD00D_F00D_u64.wrapping_mul(player as u64 + 1)),
            );
        }
        GameplayTurnOption::Random => {
            apply_hyper_shuffle(
                notes,
                note_range,
                col_offset,
                cols,
                seed ^ (0xA5A5_5A5A_u64.wrapping_mul(player as u64 + 1)),
            );
        }
        other => {
            apply_turn_permutation(notes, note_range, col_offset, cols, other, seed);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_chart_attack_window_fallback(
    notes: &mut Vec<Note>,
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    row_bounds: (usize, usize),
    mods: ParsedAttackMods,
    turn_seed: u64,
) {
    let (start_row, end_row) = row_bounds;
    if notes.is_empty() || end_row < start_row || !mods.has_chart_effect() {
        return;
    }
    let mut in_range = Vec::with_capacity(notes.len());
    let mut out_range = Vec::with_capacity(notes.len());
    for note in notes.drain(..) {
        if note.row_index >= start_row && note.row_index <= end_row {
            in_range.push(note);
        } else {
            out_range.push(note);
        }
    }
    if in_range.is_empty() {
        *notes = out_range;
        return;
    }

    apply_uncommon_masks_with_masks(
        &mut in_range,
        mods.insert_mask,
        mods.remove_mask,
        mods.holds_mask,
        timing_player,
        col_offset,
        cols,
        &out_range,
        Some(row_bounds),
        player,
    );
    apply_attack_turn_mod(
        &mut in_range,
        col_offset,
        cols,
        mods.turn_option,
        turn_seed,
        player,
    );

    out_range.extend(in_range);
    *notes = out_range;
    sort_player_notes(notes);
}

#[inline]
fn chart_attack_notes_sorted(notes: &[Note]) -> bool {
    notes
        .windows(2)
        .all(|pair| (pair[0].row_index, pair[0].column) <= (pair[1].row_index, pair[1].column))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChartAttackOrder {
    Canonical,
    Rows,
    Unsorted,
}

#[inline]
fn chart_attack_note_order(notes: &[Note]) -> ChartAttackOrder {
    let Some(first) = notes.first() else {
        return ChartAttackOrder::Canonical;
    };
    let mut order = ChartAttackOrder::Canonical;
    let mut row = first.row_index;
    let mut column = first.column;
    let mut row_local_compatible = column < MAX_COLS && column < u128::BITS as usize;
    let mut columns = if row_local_compatible {
        1u128 << column
    } else {
        0
    };
    for note in &notes[1..] {
        if row > note.row_index {
            return ChartAttackOrder::Unsorted;
        }
        if row != note.row_index {
            row = note.row_index;
            column = note.column;
            if column < MAX_COLS && column < u128::BITS as usize {
                columns = 1u128 << column;
            } else {
                row_local_compatible = false;
                columns = 0;
            }
            continue;
        }
        if note.column >= MAX_COLS || note.column >= u128::BITS as usize {
            row_local_compatible = false;
        } else {
            let bit = 1u128 << note.column;
            if columns & bit != 0 {
                row_local_compatible = false;
            }
            columns |= bit;
        }
        if column > note.column {
            order = ChartAttackOrder::Rows;
        }
        column = note.column;
    }
    if order == ChartAttackOrder::Rows && !row_local_compatible {
        ChartAttackOrder::Unsorted
    } else {
        order
    }
}

fn sort_attack_row_columns(notes: &mut [Note]) {
    debug_assert!(notes_row_sorted(notes));
    let mut start = 0usize;
    while start < notes.len() {
        let row = notes[start].row_index;
        let mut end = start + 1;
        let mut columns =
            if notes[start].column < MAX_COLS && notes[start].column < u128::BITS as usize {
                1u128 << notes[start].column
            } else {
                sort_player_notes(notes);
                return;
            };
        while end < notes.len() && notes[end].row_index == row {
            let column = notes[end].column;
            if column >= MAX_COLS
                || column >= u128::BITS as usize
                || columns & (1u128 << column) != 0
            {
                // Duplicate or invalid cells are compatibility input. Preserve
                // the former whole-slice unstable-sort behavior for them.
                sort_player_notes(notes);
                return;
            }
            columns |= 1u128 << column;
            end += 1;
        }
        notes[start..end].sort_unstable_by_key(|note| note.column);
        start = end;
    }
}

#[inline]
fn prepare_chart_attack_order(notes: &mut [Note]) -> bool {
    match chart_attack_note_order(notes) {
        ChartAttackOrder::Canonical => true,
        ChartAttackOrder::Rows => {
            sort_attack_row_columns(notes);
            true
        }
        ChartAttackOrder::Unsorted => false,
    }
}

#[inline]
fn chart_attack_note_range(
    notes: &[Note],
    start_row: usize,
    end_row: usize,
) -> std::ops::Range<usize> {
    let start = notes.partition_point(|note| note.row_index < start_row);
    let end = notes.partition_point(|note| note.row_index <= end_row);
    start..end
}

#[allow(clippy::too_many_arguments)]
fn apply_chart_attack_window_sorted(
    notes: &mut Vec<Note>,
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    row_bounds: (usize, usize),
    mods: ParsedAttackMods,
    turn_seed: u64,
) {
    let mut scratch = Vec::new();
    apply_chart_attack_window_sorted_with_scratch(
        notes,
        timing_player,
        col_offset,
        cols,
        player,
        row_bounds,
        mods,
        turn_seed,
        &mut scratch,
    );
}

#[allow(clippy::too_many_arguments)]
fn apply_chart_attack_window_sorted_with_scratch(
    notes: &mut Vec<Note>,
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    row_bounds: (usize, usize),
    mods: ParsedAttackMods,
    turn_seed: u64,
    in_range: &mut Vec<Note>,
) {
    let (start_row, end_row) = row_bounds;
    if notes.is_empty() || end_row < start_row || !mods.has_chart_effect() {
        return;
    }
    debug_assert!(chart_attack_notes_sorted(notes));

    let note_range = chart_attack_note_range(notes, start_row, end_row);
    if note_range.is_empty() {
        return;
    }
    if mods.insert_mask == 0 && mods.remove_mask == 0 && mods.holds_mask == 0 {
        apply_attack_turn_mod(
            &mut notes[note_range.clone()],
            col_offset,
            cols,
            mods.turn_option,
            turn_seed,
            player,
        );
        sort_attack_row_columns(&mut notes[note_range]);
        debug_assert!(chart_attack_notes_sorted(notes));
        return;
    }
    if mods.insert_mask == 0
        && mods.remove_mask
            & (REMOVE_MASK_BIT_NO_JUMPS | REMOVE_MASK_BIT_NO_HANDS | REMOVE_MASK_BIT_NO_QUADS)
            == 0
        && mods.holds_mask
            & (HOLDS_MASK_BIT_PLANTED | HOLDS_MASK_BIT_FLOORED | HOLDS_MASK_BIT_TWISTER)
            == 0
    {
        let start = note_range.start;
        let end = apply_simple_attack_masks(notes, note_range, mods.remove_mask, mods.holds_mask);
        apply_attack_turn_mod(
            &mut notes[start..end],
            col_offset,
            cols,
            mods.turn_option,
            turn_seed,
            player,
        );
        if mods.turn_option != GameplayTurnOption::None {
            sort_attack_row_columns(&mut notes[start..end]);
        }
        debug_assert!(chart_attack_notes_sorted(notes));
        return;
    }
    let insert_at = note_range.start;
    debug_assert!(in_range.is_empty());
    in_range.reserve(note_range.len());
    in_range.extend(notes.drain(note_range));
    apply_uncommon_masks_with_masks(
        in_range,
        mods.insert_mask,
        mods.remove_mask,
        mods.holds_mask,
        timing_player,
        col_offset,
        cols,
        notes,
        Some(row_bounds),
        player,
    );
    apply_attack_turn_mod(
        in_range,
        col_offset,
        cols,
        mods.turn_option,
        turn_seed,
        player,
    );
    if mods.turn_option != GameplayTurnOption::None {
        sort_attack_row_columns(in_range);
    }

    let mut insert_at = insert_at;
    if let (Some(first), Some(last)) = (in_range.first(), in_range.last()) {
        let first_key = (first.row_index, first.column);
        let last_key = (last.row_index, last.column);
        let merge_start = notes.partition_point(|note| (note.row_index, note.column) < first_key);
        let merge_end = notes.partition_point(|note| (note.row_index, note.column) <= last_key);
        if merge_start < merge_end {
            in_range.extend(notes.drain(merge_start..merge_end));
            sort_player_notes(in_range);
        }
        insert_at = merge_start;
    }

    // The drain retained the chart's allocation. Splice shifts only the tail
    // following the attacked rows (plus any rows reached by an insert mod) and
    // grows solely when inserted notes exceed the existing capacity.
    drop(notes.splice(insert_at..insert_at, in_range.drain(..)));
    debug_assert!(in_range.is_empty());
    debug_assert!(chart_attack_notes_sorted(notes));
}

// These masks act independently on each note. Compact the attacked interval
// in place, then shift its untouched tail once, retaining the chart allocation.
fn apply_simple_attack_masks(
    notes: &mut Vec<Note>,
    range: std::ops::Range<usize>,
    remove_mask: u8,
    holds_mask: u8,
) -> usize {
    let mut write = range.start;
    for read in range.clone() {
        let note = &mut notes[read];
        if (remove_mask & REMOVE_MASK_BIT_LITTLE != 0
            && beat_to_note_row(note.beat) % ROWS_PER_BEAT != 0)
            || (remove_mask & REMOVE_MASK_BIT_NO_MINES != 0 && note.note_type == NoteType::Mine)
            || (remove_mask & REMOVE_MASK_BIT_NO_FAKES != 0
                && (!note.can_be_judged || note.is_fake))
            || (remove_mask & REMOVE_MASK_BIT_NO_LIFTS != 0 && note.note_type == NoteType::Lift)
        {
            continue;
        }
        if holds_mask & HOLDS_MASK_BIT_NO_ROLLS != 0 && note.note_type == NoteType::Roll {
            note.note_type = NoteType::Hold;
        }
        if remove_mask & REMOVE_MASK_BIT_NO_HOLDS != 0 && note.note_type == NoteType::Hold {
            note.note_type = NoteType::Tap;
            note.hold = None;
        }
        if holds_mask & HOLDS_MASK_BIT_HOLDS_TO_ROLLS != 0 && note.note_type == NoteType::Hold {
            note.note_type = NoteType::Roll;
        }
        if write != read {
            notes[write] = notes[read].clone();
        }
        write += 1;
    }
    if write != range.end {
        drop(notes.drain(write..range.end));
    }
    write
}

#[allow(clippy::too_many_arguments)]
pub fn apply_chart_attack_window(
    notes: &mut Vec<Note>,
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    row_bounds: (usize, usize),
    mods: ParsedAttackMods,
    turn_seed: u64,
) {
    if notes.is_empty() || row_bounds.1 < row_bounds.0 || !mods.has_chart_effect() {
        return;
    }
    if prepare_chart_attack_order(notes) {
        apply_chart_attack_window_sorted(
            notes,
            timing_player,
            col_offset,
            cols,
            player,
            row_bounds,
            mods,
            turn_seed,
        );
    } else {
        apply_chart_attack_window_fallback(
            notes,
            timing_player,
            col_offset,
            cols,
            player,
            row_bounds,
            mods,
            turn_seed,
        );
    }
}

pub fn apply_chart_attack_windows(
    notes: &mut Vec<Note>,
    attacks: &[ChartAttackWindow],
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    base_seed: u64,
) {
    let mut ordered = None;
    let mut scratch = Vec::new();
    for (i, attack) in attacks.iter().enumerate() {
        let mods = parse_attack_mods(&attack.mods);
        if !mods.has_chart_effect() {
            continue;
        }
        let Some(row_bounds) = chart_attack_row_range(attack, timing_player) else {
            continue;
        };
        let turn_seed = chart_attack_turn_seed(base_seed, player, i);
        let notes_ordered = *ordered.get_or_insert_with(|| prepare_chart_attack_order(notes));
        if notes_ordered {
            apply_chart_attack_window_sorted_with_scratch(
                notes,
                timing_player,
                col_offset,
                cols,
                player,
                row_bounds,
                mods,
                turn_seed,
                &mut scratch,
            );
        } else {
            apply_chart_attack_window_fallback(
                notes,
                timing_player,
                col_offset,
                cols,
                player,
                row_bounds,
                mods,
                turn_seed,
            );
            ordered = Some(true);
        }
    }
}

pub fn apply_chart_attacks_for_mode(
    notes: &mut Vec<Note>,
    chart_attacks: Option<&str>,
    attack_mode: GameplayAttackMode,
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    base_seed: u64,
    song_length_seconds: f32,
) {
    if attack_mode == GameplayAttackMode::On {
        if let Some(raw) = chart_attacks {
            apply_borrowed_chart_attacks(
                notes,
                raw,
                timing_player,
                col_offset,
                cols,
                player,
                base_seed,
            );
        }
        return;
    }

    let attacks = build_attack_windows_for_mode(
        chart_attacks,
        attack_mode,
        player,
        base_seed,
        song_length_seconds,
    );
    if !attacks.is_empty() {
        apply_chart_attack_windows(
            notes,
            &attacks,
            timing_player,
            col_offset,
            cols,
            player,
            base_seed,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_borrowed_chart_attacks(
    notes: &mut Vec<Note>,
    raw: &str,
    timing_player: &TimingData,
    col_offset: usize,
    cols: usize,
    player: usize,
    base_seed: u64,
) {
    let mut ordered = None;
    let mut scratch = Vec::new();
    for (index, attack) in ChartAttackChunks::new(raw)
        .filter_map(parse_chart_attack_chunk)
        .enumerate()
    {
        let mods = parse_attack_mods(attack.mods);
        if !mods.has_chart_effect() {
            continue;
        }
        let Some(row_bounds) =
            chart_attack_row_range_values(attack.start_second, attack.len_seconds, timing_player)
        else {
            continue;
        };
        let turn_seed = chart_attack_turn_seed(base_seed, player, index);
        let notes_ordered = *ordered.get_or_insert_with(|| prepare_chart_attack_order(notes));
        if notes_ordered {
            apply_chart_attack_window_sorted_with_scratch(
                notes,
                timing_player,
                col_offset,
                cols,
                player,
                row_bounds,
                mods,
                turn_seed,
                &mut scratch,
            );
        } else {
            apply_chart_attack_window_fallback(
                notes,
                timing_player,
                col_offset,
                cols,
                player,
                row_bounds,
                mods,
                turn_seed,
            );
            ordered = Some(true);
        }
    }
}

#[derive(Clone, Copy)]
pub struct ChartAttackTransformPlayer<'a> {
    pub chart_attacks: Option<&'a str>,
    pub attack_mode: GameplayAttackMode,
    pub timing_player: &'a TimingData,
}

impl ChartAttackTransformPlayer<'_> {
    #[inline(always)]
    #[must_use]
    pub fn has_chart_attacks(self) -> bool {
        chart_attacks_enabled_for_mode(self.chart_attacks, self.attack_mode)
    }
}

pub fn apply_chart_attack_transforms(
    notes: &mut Vec<Note>,
    note_ranges: &mut [(usize, usize); MAX_PLAYERS],
    cols_per_player: usize,
    num_players: usize,
    players: &[ChartAttackTransformPlayer<'_>; MAX_PLAYERS],
    base_seed: u64,
    song_length_seconds: f32,
) {
    let active_players = num_players.min(MAX_PLAYERS);
    if active_players == 0
        || !players
            .iter()
            .take(active_players)
            .any(|player| player.has_chart_attacks())
    {
        return;
    }

    if active_players == 1 {
        let end = note_ranges[0].1.min(notes.len());
        let start = note_ranges[0].0.min(end);
        if start == 0 && end == notes.len() {
            let attack_player = players[0];
            apply_chart_attacks_for_mode(
                notes,
                attack_player.chart_attacks,
                attack_player.attack_mode,
                attack_player.timing_player,
                0,
                cols_per_player,
                0,
                base_seed,
                song_length_seconds,
            );
            *note_ranges = [(0, notes.len()); MAX_PLAYERS];
            return;
        }
    }
    if active_players == 2 {
        let [(first_start, first_end), (second_start, second_end)] = *note_ranges;
        if first_start == 0
            && first_end == second_start
            && second_start <= second_end
            && second_end == notes.len()
        {
            // Normal versus charts occupy adjacent ranges. Keep player one's
            // allocation and move player two, preserving independent transforms.
            let mut second_notes = notes.split_off(first_end);
            for (player, player_notes) in [&mut *notes, &mut second_notes].into_iter().enumerate() {
                let attack_player = players[player];
                if attack_player.has_chart_attacks() {
                    apply_chart_attacks_for_mode(
                        player_notes,
                        attack_player.chart_attacks,
                        attack_player.attack_mode,
                        attack_player.timing_player,
                        player.saturating_mul(cols_per_player),
                        cols_per_player,
                        player,
                        base_seed,
                        song_length_seconds,
                    );
                }
            }
            let second_start = notes.len();
            notes.append(&mut second_notes);
            *note_ranges = [(0, second_start), (second_start, notes.len())];
            return;
        }
    }

    let mut transformed = Vec::with_capacity(notes.len());
    let mut transformed_ranges = [(0usize, 0usize); MAX_PLAYERS];
    for player in 0..active_players {
        let (start, end) = note_ranges[player];
        let slice_end = end.min(notes.len());
        let slice_start = start.min(slice_end);
        let out_start = transformed.len();
        let attack_player = players[player];
        if !attack_player.has_chart_attacks() {
            transformed.extend_from_slice(&notes[slice_start..slice_end]);
            transformed_ranges[player] = (out_start, transformed.len());
            continue;
        }

        let mut player_notes = notes[slice_start..slice_end].to_vec();
        apply_chart_attacks_for_mode(
            &mut player_notes,
            attack_player.chart_attacks,
            attack_player.attack_mode,
            attack_player.timing_player,
            player.saturating_mul(cols_per_player),
            cols_per_player,
            player,
            base_seed,
            song_length_seconds,
        );
        transformed.extend(player_notes);
        transformed_ranges[player] = (out_start, transformed.len());
    }

    if active_players == 1 {
        transformed_ranges[1] = transformed_ranges[0];
    }
    *notes = transformed;
    *note_ranges = transformed_ranges;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AttackActiveTargets {
    pub clear_all: bool,
    pub visual: VisualOverrides,
    pub scroll: ScrollOverrides,
    pub mini_percent: bool,
}

#[inline(always)]
const fn mark_active_target(targets: &mut Option<f32>, value: Option<f32>) {
    if value.is_some() {
        *targets = Some(0.0);
    }
}

fn mark_visual_targets(targets: &mut VisualOverrides, visual: VisualOverrides) {
    if visual.mod_timer_type.is_some() {
        targets.mod_timer_type = Some(ModTimerType::Default);
    }
    if visual.dizzy_holds.is_some() {
        targets.dizzy_holds = Some(false);
    }
    if visual.z_buffer.is_some() {
        targets.z_buffer = Some(false);
    }
    if visual.cosecant.is_some() {
        targets.cosecant = Some(false);
    }
    mark_active_target(&mut targets.drunk, visual.drunk);
    mark_active_target(&mut targets.drunk_period, visual.drunk_period);
    mark_active_target(&mut targets.drunk_speed, visual.drunk_speed);
    mark_active_target(&mut targets.drunk_offset, visual.drunk_offset);
    mark_active_target(&mut targets.dizzy, visual.dizzy);
    mark_active_target(&mut targets.twirl, visual.twirl);
    mark_active_target(&mut targets.roll, visual.roll);
    mark_active_target(&mut targets.parabola_x, visual.parabola_x);
    mark_active_target(&mut targets.attenuate_x, visual.attenuate_x);
    mark_active_target(&mut targets.parabola_y, visual.parabola_y);
    mark_active_target(&mut targets.attenuate_y, visual.attenuate_y);
    mark_active_target(&mut targets.mod_timer_mult, visual.mod_timer_mult);
    mark_active_target(&mut targets.mod_timer_offset, visual.mod_timer_offset);
    mark_active_target(&mut targets.bumpy_x, visual.bumpy_x);
    mark_active_target(&mut targets.bumpy_x_offset, visual.bumpy_x_offset);
    mark_active_target(&mut targets.bumpy_x_period, visual.bumpy_x_period);
    mark_active_target(&mut targets.tan_bumpy, visual.tan_bumpy);
    mark_active_target(&mut targets.tan_bumpy_offset, visual.tan_bumpy_offset);
    mark_active_target(&mut targets.tan_bumpy_period, visual.tan_bumpy_period);
    mark_active_target(&mut targets.tan_bumpy_x, visual.tan_bumpy_x);
    mark_active_target(&mut targets.tan_bumpy_x_offset, visual.tan_bumpy_x_offset);
    mark_active_target(&mut targets.tan_bumpy_x_period, visual.tan_bumpy_x_period);
    mark_active_target(&mut targets.drunk_z, visual.drunk_z);
    mark_active_target(&mut targets.drunk_z_offset, visual.drunk_z_offset);
    mark_active_target(&mut targets.drunk_z_speed, visual.drunk_z_speed);
    mark_active_target(&mut targets.drunk_z_period, visual.drunk_z_period);
    mark_active_target(&mut targets.tan_drunk, visual.tan_drunk);
    mark_active_target(&mut targets.tan_drunk_offset, visual.tan_drunk_offset);
    mark_active_target(&mut targets.tan_drunk_speed, visual.tan_drunk_speed);
    mark_active_target(&mut targets.tan_drunk_period, visual.tan_drunk_period);
    mark_active_target(&mut targets.tan_drunk_z, visual.tan_drunk_z);
    mark_active_target(&mut targets.tan_drunk_z_offset, visual.tan_drunk_z_offset);
    mark_active_target(&mut targets.tan_drunk_z_speed, visual.tan_drunk_z_speed);
    mark_active_target(&mut targets.tan_drunk_z_period, visual.tan_drunk_z_period);
    mark_active_target(&mut targets.draw_size, visual.draw_size);
    mark_active_target(&mut targets.draw_size_back, visual.draw_size_back);
    mark_active_target(&mut targets.square, visual.square);
    mark_active_target(&mut targets.digital, visual.digital);
    mark_active_target(&mut targets.square_offset, visual.square_offset);
    mark_active_target(&mut targets.digital_steps, visual.digital_steps);
    mark_active_target(&mut targets.digital_offset, visual.digital_offset);
    mark_active_target(&mut targets.square_period, visual.square_period);
    mark_active_target(&mut targets.digital_period, visual.digital_period);
    mark_active_target(&mut targets.square_z, visual.square_z);
    mark_active_target(&mut targets.zigzag, visual.zigzag);
    mark_active_target(&mut targets.zigzag_z, visual.zigzag_z);
    mark_active_target(&mut targets.square_z_offset, visual.square_z_offset);
    mark_active_target(&mut targets.zigzag_offset, visual.zigzag_offset);
    mark_active_target(&mut targets.zigzag_z_offset, visual.zigzag_z_offset);
    mark_active_target(&mut targets.square_z_period, visual.square_z_period);
    mark_active_target(&mut targets.zigzag_period, visual.zigzag_period);
    mark_active_target(&mut targets.zigzag_z_period, visual.zigzag_z_period);
    mark_active_target(&mut targets.xmode, visual.xmode);
    mark_active_target(&mut targets.bounce, visual.bounce);
    mark_active_target(&mut targets.bounce_period, visual.bounce_period);
    mark_active_target(&mut targets.bounce_offset, visual.bounce_offset);
    mark_active_target(&mut targets.tornado_period, visual.tornado_period);
    mark_active_target(&mut targets.tornado_offset, visual.tornado_offset);
    mark_active_target(&mut targets.parabola_z, visual.parabola_z);
    mark_active_target(&mut targets.attenuate_z, visual.attenuate_z);
    mark_active_target(&mut targets.confusion, visual.confusion);
    mark_active_target(&mut targets.confusion_offset, visual.confusion_offset);
    mark_active_target(
        &mut targets.confusion_x_offset,
        visual.confusion_x_offset,
    );
    for (target, value) in targets
        .confusion_offset_cols
        .iter_mut()
        .zip(visual.confusion_offset_cols)
    {
        mark_active_target(target, value);
    }
    for (target, value) in targets
        .confusion_x_offset_cols
        .iter_mut()
        .zip(visual.confusion_x_offset_cols)
    {
        mark_active_target(target, value);
    }
    for (target, value) in targets
        .confusion_y_offset_cols
        .iter_mut()
        .zip(visual.confusion_y_offset_cols)
    {
        mark_active_target(target, value);
    }
    mark_active_target(&mut targets.flip, visual.flip);
    mark_active_target(&mut targets.invert, visual.invert);
    mark_active_target(&mut targets.tornado, visual.tornado);
    mark_active_target(&mut targets.tipsy, visual.tipsy);
    mark_active_target(&mut targets.tipsy_speed, visual.tipsy_speed);
    mark_active_target(&mut targets.tipsy_offset, visual.tipsy_offset);
    mark_active_target(&mut targets.tiny, visual.tiny);
    mark_active_target(&mut targets.bumpy, visual.bumpy);
    mark_active_target(&mut targets.bumpy_offset, visual.bumpy_offset);
    mark_active_target(&mut targets.bumpy_period, visual.bumpy_period);
    for (target, value) in targets.bumpy_cols.iter_mut().zip(visual.bumpy_cols) {
        mark_active_target(target, value);
    }
    for (target, value) in targets.tiny_cols.iter_mut().zip(visual.tiny_cols) {
        mark_active_target(target, value);
    }
    for (target, value) in targets.move_x_cols.iter_mut().zip(visual.move_x_cols) {
        mark_active_target(target, value);
    }
    for (target, value) in targets.move_y_cols.iter_mut().zip(visual.move_y_cols) {
        mark_active_target(target, value);
    }
    for (target, value) in targets.move_z_cols.iter_mut().zip(visual.move_z_cols) {
        mark_active_target(target, value);
    }
    mark_active_target(&mut targets.pulse_inner, visual.pulse_inner);
    mark_active_target(&mut targets.pulse_outer, visual.pulse_outer);
    mark_active_target(&mut targets.pulse_period, visual.pulse_period);
    mark_active_target(&mut targets.beat_period, visual.beat_period);
    mark_active_target(&mut targets.shrink_linear, visual.shrink_linear);
    mark_active_target(&mut targets.shrink_mult, visual.shrink_mult);
    mark_active_target(&mut targets.bounce_z, visual.bounce_z);
    mark_active_target(&mut targets.bounce_z_offset, visual.bounce_z_offset);
    mark_active_target(&mut targets.bounce_z_period, visual.bounce_z_period);
    mark_active_target(&mut targets.digital_z, visual.digital_z);
    mark_active_target(&mut targets.digital_z_offset, visual.digital_z_offset);
    mark_active_target(&mut targets.digital_z_period, visual.digital_z_period);
    mark_active_target(&mut targets.digital_z_steps, visual.digital_z_steps);
    mark_active_target(&mut targets.tornado_z, visual.tornado_z);
    mark_active_target(&mut targets.tornado_z_offset, visual.tornado_z_offset);
    mark_active_target(&mut targets.tornado_z_period, visual.tornado_z_period);
    mark_active_target(&mut targets.sawtooth, visual.sawtooth);
    mark_active_target(&mut targets.sawtooth_period, visual.sawtooth_period);
    mark_active_target(&mut targets.sawtooth_z, visual.sawtooth_z);
    mark_active_target(&mut targets.sawtooth_z_period, visual.sawtooth_z_period);
    mark_active_target(&mut targets.confusion_x, visual.confusion_x);
    mark_active_target(&mut targets.confusion_y, visual.confusion_y);
    mark_active_target(&mut targets.confusion_y_offset, visual.confusion_y_offset);
    mark_active_target(&mut targets.beat_offset, visual.beat_offset);
    mark_active_target(&mut targets.beat_mult, visual.beat_mult);
    mark_active_target(&mut targets.beat_y, visual.beat_y);
    mark_active_target(&mut targets.beat_y_offset, visual.beat_y_offset);
    mark_active_target(&mut targets.beat_y_mult, visual.beat_y_mult);
    mark_active_target(&mut targets.beat_y_period, visual.beat_y_period);
    mark_active_target(&mut targets.beat_z, visual.beat_z);
    mark_active_target(&mut targets.beat_z_offset, visual.beat_z_offset);
    mark_active_target(&mut targets.beat_z_mult, visual.beat_z_mult);
    mark_active_target(&mut targets.beat_z_period, visual.beat_z_period);
    mark_active_target(&mut targets.pulse_offset, visual.pulse_offset);
    mark_active_target(&mut targets.beat, visual.beat);
    mark_active_target(&mut targets.random_speed, visual.random_speed);
}

const fn mark_scroll_targets(targets: &mut ScrollOverrides, scroll: ScrollOverrides) {
    mark_active_target(&mut targets.reverse, scroll.reverse);
    mark_active_target(&mut targets.split, scroll.split);
    mark_active_target(&mut targets.alternate, scroll.alternate);
    mark_active_target(&mut targets.cross, scroll.cross);
    mark_active_target(&mut targets.centered, scroll.centered);
}

#[must_use]
pub fn collect_active_attack_targets(
    windows: &[AttackMaskWindow],
    now: f32,
) -> AttackActiveTargets {
    collect_active_attack_targets_selected(windows, None, now, now)
}

#[inline(always)]
fn for_each_selected<T>(values: &[T], indices: Option<&[usize]>, mut visit: impl FnMut(&T)) {
    if let Some(indices) = indices {
        for &index in indices {
            if let Some(value) = values.get(index) {
                visit(value);
            }
        }
    } else {
        for value in values {
            visit(value);
        }
    }
}

fn collect_active_attack_targets_selected(
    windows: &[AttackMaskWindow],
    indices: Option<&[usize]>,
    now: f32,
    native_attack_second: f32,
) -> AttackActiveTargets {
    let mut targets = AttackActiveTargets::default();
    for_each_selected(windows, indices, |window| {
        let second = window.clock.sample(now, native_attack_second);
        if !attack_window_started(window, second) || second >= window.end_second {
            return;
        }
        if window.clear_all {
            targets.clear_all = true;
        }
        mark_visual_targets(&mut targets.visual, window.visual);
        mark_scroll_targets(&mut targets.scroll, window.scroll);
        if window.mini_percent.is_some() {
            targets.mini_percent = true;
        }
    });
    targets
}

#[inline(always)]
#[must_use]
pub const fn persisted_target_allowed(
    persisted: bool,
    active_clear_all: bool,
    active_target: Option<f32>,
) -> bool {
    !persisted || (!active_clear_all && active_target.is_none())
}

#[inline(always)]
#[must_use]
pub const fn persisted_mini_allowed(persisted: bool, active_targets: AttackActiveTargets) -> bool {
    !persisted || (!active_targets.clear_all && !active_targets.mini_percent)
}

#[derive(Clone, Copy, Debug)]
pub struct ActiveAttackMaskValues {
    pub clear_all: bool,
    pub chart: ChartAttackEffects,
    pub accel: AccelOverrides,
    pub accel_speed: AccelOverrides,
    pub fail_type: Option<GameplayFailType>,
    pub attack_flags: AttackFlagOverrides,
    pub attack_flag_speed: AttackFlagOverrides,
    pub visual: VisualOverrides,
    pub visual_speed: VisualOverrides,
    pub appearance_target: AppearanceEffects,
    pub appearance_speed: AppearanceEffects,
    pub visibility: VisibilityOverrides,
    pub visibility_speed: VisibilityOverrides,
    pub scroll: ScrollOverrides,
    pub scroll_approach_speed: ScrollOverrides,
    pub perspective: PerspectiveOverrides,
    pub perspective_speed: PerspectiveOverrides,
    pub scroll_speed: Option<ScrollSpeedSetting>,
    pub mini_percent: Option<f32>,
    pub mini_speed: Option<f32>,
}

impl ActiveAttackMaskValues {
    #[inline(always)]
    #[must_use]
    pub fn new(base_appearance: AppearanceEffects) -> Self {
        Self {
            clear_all: false,
            chart: ChartAttackEffects::default(),
            accel: AccelOverrides::default(),
            accel_speed: AccelOverrides::default(),
            fail_type: None,
            attack_flags: AttackFlagOverrides::default(),
            attack_flag_speed: AttackFlagOverrides::default(),
            visual: VisualOverrides::default(),
            visual_speed: VisualOverrides::default(),
            appearance_target: base_appearance,
            appearance_speed: AppearanceEffects::approach_speeds(),
            visibility: VisibilityOverrides::default(),
            visibility_speed: VisibilityOverrides::default(),
            scroll: ScrollOverrides::default(),
            scroll_approach_speed: ScrollOverrides::default(),
            perspective: PerspectiveOverrides::default(),
            perspective_speed: PerspectiveOverrides::default(),
            scroll_speed: None,
            mini_percent: None,
            mini_speed: None,
        }
    }

    #[inline(always)]
    fn clear_for_window(&mut self) {
        *self = Self::new(AppearanceEffects::default());
        self.clear_all = true;
        self.fail_type = Some(GameplayFailType::Immediate);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ActiveAttackRefreshInput<'a> {
    pub now: f32,
    pub native_attack_second: f32,
    pub delta_time: f32,
    pub attacks_cleared_for_outro: bool,
    pub base_appearance: AppearanceEffects,
    pub base_visual: VisualEffects,
    pub base_accel: AccelEffects,
    pub base_attack_flags: AttackFlags,
    pub base_scroll: ScrollEffects,
    pub base_perspective: PerspectiveEffects,
    pub base_mini_percent: f32,
    pub attack_windows: &'a [AttackMaskWindow],
    pub song_lua_ease_windows: &'a [SongLuaEaseMaskWindow],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AttackBaseEffects {
    pub accel: AccelEffects,
    pub attack_flags: AttackFlags,
    pub visual: VisualEffects,
    pub scroll: ScrollEffects,
    pub perspective: PerspectiveEffects,
    pub mini_percent: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct ActiveAttackRefreshState {
    pub active_attack_accel: AccelOverrides,
    pub active_attack_flags: AttackFlagOverrides,
    pub attack_current_appearance: AppearanceEffects,
    pub active_attack_visual: VisualOverrides,
    pub active_attack_visibility: VisibilityOverrides,
    pub active_attack_scroll: ScrollOverrides,
    pub active_attack_perspective: PerspectiveOverrides,
    pub active_attack_mini_percent: Option<f32>,
    pub outro_attack_visual: VisualOverrides,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveAttackRefreshOutput {
    pub attack_target_appearance: AppearanceEffects,
    pub attack_speed_appearance: AppearanceEffects,
    pub attack_current_appearance: AppearanceEffects,
    pub active_attack_clear_all: bool,
    pub active_attack_chart: ChartAttackEffects,
    pub active_attack_accel: AccelOverrides,
    pub active_fail_type: Option<GameplayFailType>,
    pub active_attack_flags: AttackFlagOverrides,
    pub active_attack_visual: VisualOverrides,
    pub active_attack_appearance: AppearanceEffects,
    pub active_attack_visibility: VisibilityOverrides,
    pub active_attack_scroll: ScrollOverrides,
    pub active_attack_perspective: PerspectiveOverrides,
    pub active_attack_scroll_speed: Option<ScrollSpeedSetting>,
    pub active_attack_mini_percent: Option<f32>,
    pub outro_attack_visual: VisualOverrides,
    pub player_transform: SongLuaPlayerTransformValues,
}

#[derive(Clone, Debug)]
pub struct GameplayAttackRuntimeState {
    /// Authored/random chart attacks retained for Lua PlayerState option rebuilds.
    pub option_windows: [std::sync::Arc<[ChartAttackWindow]>; MAX_PLAYERS],
    pub mask_windows: [Vec<AttackMaskWindow>; MAX_PLAYERS],
    pub song_lua_ease_windows: [Vec<SongLuaEaseMaskWindow>; MAX_PLAYERS],
    window_indices: [GameplayPlayerWindowIndex; MAX_PLAYERS],
    pub cleared_for_outro: bool,
    pub clear_all: [bool; MAX_PLAYERS],
    pub chart: [ChartAttackEffects; MAX_PLAYERS],
    pub accel: [AccelOverrides; MAX_PLAYERS],
    pub fail_type: [Option<GameplayFailType>; MAX_PLAYERS],
    pub attack_flags: [AttackFlagOverrides; MAX_PLAYERS],
    pub visual: [VisualOverrides; MAX_PLAYERS],
    pub outro_visual: [VisualOverrides; MAX_PLAYERS],
    pub current_appearance: [AppearanceEffects; MAX_PLAYERS],
    pub target_appearance: [AppearanceEffects; MAX_PLAYERS],
    pub speed_appearance: [AppearanceEffects; MAX_PLAYERS],
    pub appearance: [AppearanceEffects; MAX_PLAYERS],
    pub visibility: [VisibilityOverrides; MAX_PLAYERS],
    pub scroll: [ScrollOverrides; MAX_PLAYERS],
    pub perspective: [PerspectiveOverrides; MAX_PLAYERS],
    pub scroll_speed: [Option<ScrollSpeedSetting>; MAX_PLAYERS],
    pub mini_percent: [Option<f32>; MAX_PLAYERS],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameplayWindowIndexStats {
    pub source_rebuilds: u64,
    pub time_rebuilds: u64,
    pub activations: u64,
    pub pruned: u64,
    pub max_active: usize,
}

/// Song-lifetime active-window index for one immutable window sequence.
///
/// The game thread owns and updates it. Song setup reserves two index vectors to
/// the source length; two scalar deadlines then skip activation and expiry work
/// until a boundary is crossed. Expiry maintenance scans only the bounded active
/// set. A backwards seek or test-time source replacement rebuilds in O(n),
/// without exceeding reserved capacity; there are no misses, eviction,
/// synchronization, or gameplay-time allocation or destruction. Storage is
/// released with gameplay state. Stats expose rebuild, activation, pruning, and
/// high-water counts. Forward-frame work is bounded by newly crossed windows
/// plus the active set on expiry frames, and otherwise remains O(1).
#[derive(Clone, Debug)]
struct ActiveWindowIndex {
    source_ptr: usize,
    source_len: usize,
    start_order: Vec<usize>,
    active: Vec<usize>,
    next_start: usize,
    next_start_second: f32,
    next_expiry_second: f32,
    last_now: Option<f32>,
    stats: GameplayWindowIndexStats,
}

impl Default for ActiveWindowIndex {
    fn default() -> Self {
        Self {
            source_ptr: 0,
            source_len: 0,
            start_order: Vec::new(),
            active: Vec::new(),
            next_start: 0,
            next_start_second: f32::INFINITY,
            next_expiry_second: f32::INFINITY,
            last_now: None,
            stats: GameplayWindowIndexStats::default(),
        }
    }
}

impl ActiveWindowIndex {
    fn new<T>(windows: &[T], start_second: impl Fn(&T) -> f32 + Copy) -> Self {
        let mut index = Self::default();
        index.rebuild_source(windows, start_second);
        index.stats = GameplayWindowIndexStats::default();
        index
    }

    fn rebuild_source<T>(&mut self, windows: &[T], start_second: impl Fn(&T) -> f32 + Copy) {
        self.source_ptr = windows.as_ptr() as usize;
        self.source_len = windows.len();
        self.start_order.clear();
        self.start_order.reserve(windows.len());
        self.active.clear();
        self.active.reserve(windows.len());
        self.start_order.extend(
            windows
                .iter()
                .enumerate()
                .filter_map(|(index, window)| start_second(window).is_finite().then_some(index)),
        );
        self.start_order.sort_unstable_by(|&left, &right| {
            start_second(&windows[left])
                .total_cmp(&start_second(&windows[right]))
                .then(left.cmp(&right))
        });
        self.next_start = 0;
        self.next_start_second = self
            .start_order
            .first()
            .map_or(f32::INFINITY, |&index| start_second(&windows[index]));
        self.next_expiry_second = f32::INFINITY;
        self.last_now = None;
        self.stats.source_rebuilds = self.stats.source_rebuilds.saturating_add(1);
    }

    fn ensure_source<T>(&mut self, windows: &[T], start_second: impl Fn(&T) -> f32 + Copy) {
        if self.source_ptr != windows.as_ptr() as usize || self.source_len != windows.len() {
            self.rebuild_source(windows, start_second);
        }
    }

    fn reset_time(&mut self) {
        self.active.clear();
        self.next_start = 0;
        self.next_start_second = f32::INFINITY;
        self.next_expiry_second = f32::INFINITY;
        self.last_now = None;
    }

    fn rebuild_time<T>(
        &mut self,
        windows: &[T],
        now: f32,
        start_second: impl Fn(&T) -> f32 + Copy,
        expiry_second: impl Fn(&T) -> f32 + Copy,
        is_active: impl Fn(&T, f32) -> bool + Copy,
    ) {
        self.active.clear();
        if !now.is_finite() {
            self.next_start = 0;
        } else {
            self.next_start = self
                .start_order
                .partition_point(|&index| start_second(&windows[index]) <= now);
            self.active.extend(
                windows
                    .iter()
                    .enumerate()
                    .filter_map(|(index, window)| is_active(window, now).then_some(index)),
            );
        }
        self.next_start_second = self
            .start_order
            .get(self.next_start)
            .map_or(f32::INFINITY, |&index| start_second(&windows[index]));
        self.next_expiry_second = self
            .active
            .iter()
            .map(|&index| expiry_second(&windows[index]))
            .fold(f32::INFINITY, f32::min);
        self.last_now = Some(now);
        self.stats.time_rebuilds = self.stats.time_rebuilds.saturating_add(1);
        self.stats.max_active = self.stats.max_active.max(self.active.len());
    }

    fn update<T>(
        &mut self,
        windows: &[T],
        now: f32,
        start_second: impl Fn(&T) -> f32 + Copy,
        expiry_second: impl Fn(&T) -> f32 + Copy,
        is_active: impl Fn(&T, f32) -> bool + Copy,
    ) {
        self.ensure_source(windows, start_second);
        if !now.is_finite()
            || self
                .last_now
                .is_none_or(|last| !last.is_finite() || now < last)
        {
            self.rebuild_time(windows, now, start_second, expiry_second, is_active);
            return;
        }

        // Small crossings keep individual insertion. After 32 out-of-order
        // activations, append the rest and sort once to bound vector shifting.
        let mut individual_insertions = 0;
        let mut needs_sort = false;
        while self.next_start_second <= now {
            let index = self.start_order[self.next_start];
            self.next_start += 1;
            self.next_start_second = self
                .start_order
                .get(self.next_start)
                .map_or(f32::INFINITY, |&index| start_second(&windows[index]));
            if is_active(&windows[index], now) {
                if self.active.last().is_none_or(|&last| last < index) {
                    self.active.push(index);
                } else if needs_sort || individual_insertions == 32 {
                    self.active.push(index);
                    needs_sort = true;
                } else {
                    let insert_at = self.active.binary_search(&index).unwrap_or_else(|at| at);
                    self.active.insert(insert_at, index);
                    individual_insertions += 1;
                }
                self.next_expiry_second =
                    self.next_expiry_second.min(expiry_second(&windows[index]));
                self.stats.activations = self.stats.activations.saturating_add(1);
            }
        }
        if needs_sort {
            self.active.sort_unstable();
        }
        if self.next_expiry_second <= now {
            let previous_len = self.active.len();
            let mut next_expiry_second = f32::INFINITY;
            self.active.retain(|&index| {
                let active = is_active(&windows[index], now);
                if active {
                    next_expiry_second = next_expiry_second.min(expiry_second(&windows[index]));
                }
                active
            });
            self.next_expiry_second = next_expiry_second;
            self.stats.pruned = self
                .stats
                .pruned
                .saturating_add(previous_len.saturating_sub(self.active.len()) as u64);
        }
        self.stats.max_active = self.stats.max_active.max(self.active.len());
        self.last_now = Some(now);
    }
}

#[derive(Clone, Debug, Default)]
struct GameplayPlayerWindowIndex {
    native_masks: ActiveWindowIndex,
    screen_masks: ActiveWindowIndex,
    // Both sources retain their original indices so overlapping writes keep
    // authored precedence. Rebuild this reserved merge only at index changes.
    merged_masks: Vec<usize>,
    max_active_masks: usize,
    eases: ActiveWindowIndex,
    // Same song-lifetime capacity and counters as eases, sampled at the prior
    // update because native Current advances before Lua changes Song targets.
    approach_eases: ActiveWindowIndex,
}

impl GameplayPlayerWindowIndex {
    fn update_masks(&mut self, windows: &[AttackMaskWindow], now: f32, native_second: f32) {
        let prior_stats = [self.native_masks.stats, self.screen_masks.stats];
        self.native_masks.update(
            windows,
            native_second,
            |window| attack_index_start(window, AttackMaskClock::NativePlayerState),
            attack_window_expiry,
            |window, second| window.clock == AttackMaskClock::NativePlayerState
                && attack_window_active(window, second),
        );
        self.screen_masks.update(
            windows,
            now,
            |window| attack_index_start(window, AttackMaskClock::LuaScreen),
            attack_window_expiry,
            |window, second| window.clock == AttackMaskClock::LuaScreen
                && attack_window_active(window, second),
        );
        if prior_stats == [self.native_masks.stats, self.screen_masks.stats] {
            return;
        }
        self.merged_masks.clear();
        // Normally reserved by new(); this also handles a replaced test source.
        self.merged_masks.reserve(windows.len());
        let mut native = self.native_masks.active.iter().copied().peekable();
        let mut screen = self.screen_masks.active.iter().copied().peekable();
        while let (Some(&left), Some(&right)) = (native.peek(), screen.peek()) {
            if left < right {
                self.merged_masks.push(left);
                native.next();
            } else {
                self.merged_masks.push(right);
                screen.next();
            }
        }
        self.merged_masks.extend(native);
        self.merged_masks.extend(screen);
        self.max_active_masks = self.max_active_masks.max(self.merged_masks.len());
    }

    fn mask_stats(&self) -> GameplayWindowIndexStats {
        let left = self.native_masks.stats;
        let right = self.screen_masks.stats;
        GameplayWindowIndexStats {
            source_rebuilds: left.source_rebuilds.saturating_add(right.source_rebuilds),
            time_rebuilds: left.time_rebuilds.saturating_add(right.time_rebuilds),
            activations: left.activations.saturating_add(right.activations),
            pruned: left.pruned.saturating_add(right.pruned),
            max_active: self.max_active_masks,
        }
    }
}

#[inline(always)]
fn attack_index_start(window: &AttackMaskWindow, clock: AttackMaskClock) -> f32 {
    if window.clock != clock {
        return f32::INFINITY;
    }
    match clock {
        // PlayerState's strict start comparison activates on the next possible
        // f32 music position. Keep an exact-start window queued for that frame.
        AttackMaskClock::NativePlayerState => window.start_second.next_up(),
        AttackMaskClock::LuaScreen => window.start_second,
    }
}

#[inline(always)]
fn attack_window_started(window: &AttackMaskWindow, now: f32) -> bool {
    match window.clock {
        AttackMaskClock::NativePlayerState => now > window.start_second,
        AttackMaskClock::LuaScreen => now >= window.start_second,
    }
}

#[inline(always)]
fn attack_window_active(window: &AttackMaskWindow, now: f32) -> bool {
    attack_window_started(window, now)
        && now < window.sustain_end_second
        && (now < window.end_second || window.persist_after_end)
}

#[inline(always)]
const fn attack_window_expiry(window: &AttackMaskWindow) -> f32 {
    if window.persist_after_end {
        window.sustain_end_second
    } else {
        window.sustain_end_second.min(window.end_second)
    }
}

#[inline(always)]
fn ease_window_active(window: &SongLuaEaseMaskWindow, now: f32) -> bool {
    now >= window.start_second && now < window.sustain_end_second
}

#[inline(always)]
const fn ease_window_expiry(window: &SongLuaEaseMaskWindow) -> f32 {
    window.sustain_end_second
}

impl Default for GameplayAttackRuntimeState {
    fn default() -> Self {
        Self {
            option_windows: std::array::from_fn(|_| std::sync::Arc::from([])),
            mask_windows: std::array::from_fn(|_| Vec::new()),
            song_lua_ease_windows: std::array::from_fn(|_| Vec::new()),
            window_indices: std::array::from_fn(|_| GameplayPlayerWindowIndex::default()),
            cleared_for_outro: false,
            clear_all: [false; MAX_PLAYERS],
            chart: [ChartAttackEffects::default(); MAX_PLAYERS],
            accel: [AccelOverrides::default(); MAX_PLAYERS],
            fail_type: [None; MAX_PLAYERS],
            attack_flags: [AttackFlagOverrides::default(); MAX_PLAYERS],
            visual: [VisualOverrides::default(); MAX_PLAYERS],
            outro_visual: [VisualOverrides::default(); MAX_PLAYERS],
            current_appearance: [AppearanceEffects::default(); MAX_PLAYERS],
            target_appearance: [AppearanceEffects::default(); MAX_PLAYERS],
            speed_appearance: [AppearanceEffects::default(); MAX_PLAYERS],
            appearance: [AppearanceEffects::default(); MAX_PLAYERS],
            visibility: [VisibilityOverrides::default(); MAX_PLAYERS],
            scroll: [ScrollOverrides::default(); MAX_PLAYERS],
            perspective: [PerspectiveOverrides::default(); MAX_PLAYERS],
            scroll_speed: [None; MAX_PLAYERS],
            mini_percent: [None; MAX_PLAYERS],
        }
    }
}

impl GameplayAttackRuntimeState {
    #[must_use]
    pub fn new(
        mask_windows: [Vec<AttackMaskWindow>; MAX_PLAYERS],
        song_lua_ease_windows: [Vec<SongLuaEaseMaskWindow>; MAX_PLAYERS],
    ) -> Self {
        let window_indices = std::array::from_fn(|player| GameplayPlayerWindowIndex {
            native_masks: ActiveWindowIndex::new(&mask_windows[player], |window| {
                attack_index_start(window, AttackMaskClock::NativePlayerState)
            }),
            screen_masks: ActiveWindowIndex::new(&mask_windows[player], |window| {
                attack_index_start(window, AttackMaskClock::LuaScreen)
            }),
            merged_masks: Vec::with_capacity(mask_windows[player].len()),
            max_active_masks: 0,
            eases: ActiveWindowIndex::new(&song_lua_ease_windows[player], |window| {
                window.start_second
            }),
            approach_eases: ActiveWindowIndex::new(&song_lua_ease_windows[player], |window| {
                window.start_second
            }),
        });
        Self {
            mask_windows,
            song_lua_ease_windows,
            window_indices,
            ..Self::default()
        }
    }

    pub fn update_window_indices(&mut self, player: usize, now: f32) {
        self.update_window_indices_at_times(player, now, now);
    }

    fn update_window_indices_at_times(&mut self, player: usize, now: f32, native_second: f32) {
        let Some(indices) = self.window_indices.get_mut(player) else {
            return;
        };
        indices.update_masks(&self.mask_windows[player], now, native_second);
        indices.eases.update(
            &self.song_lua_ease_windows[player],
            now,
            |window| window.start_second,
            ease_window_expiry,
            ease_window_active,
        );
    }

    /// Discard update clocks when evaluating a seek destination.
    pub fn reset_window_times(&mut self) {
        for indices in &mut self.window_indices {
            indices.native_masks.reset_time();
            indices.screen_masks.reset_time();
            indices.merged_masks.clear();
            indices.eases.reset_time();
            indices.approach_eases.reset_time();
        }
    }

    fn reset_for_practice(&mut self, base_appearance: [AppearanceEffects; MAX_PLAYERS]) {
        self.reset_window_times();
        self.cleared_for_outro = false;
        self.clear_all = [false; MAX_PLAYERS];
        self.chart = [ChartAttackEffects::default(); MAX_PLAYERS];
        self.fail_type = [None; MAX_PLAYERS];
        self.attack_flags = [AttackFlagOverrides::default(); MAX_PLAYERS];
        self.accel = [AccelOverrides::default(); MAX_PLAYERS];
        self.visual = [VisualOverrides::default(); MAX_PLAYERS];
        self.outro_visual = [VisualOverrides::default(); MAX_PLAYERS];
        self.current_appearance = base_appearance;
        self.target_appearance = base_appearance;
        self.speed_appearance = [AppearanceEffects::approach_speeds(); MAX_PLAYERS];
        self.appearance = base_appearance;
        self.visibility = [VisibilityOverrides::default(); MAX_PLAYERS];
        self.scroll = [ScrollOverrides::default(); MAX_PLAYERS];
        self.perspective = [PerspectiveOverrides::default(); MAX_PLAYERS];
        self.scroll_speed = [None; MAX_PLAYERS];
        self.mini_percent = [None; MAX_PLAYERS];
    }

    #[inline(always)]
    fn idle_player_settled(
        &self,
        player: usize,
        base_appearance: AppearanceEffects,
        player_transform: SongLuaPlayerTransform,
    ) -> bool {
        self.mask_windows[player].is_empty()
            && self.song_lua_ease_windows[player].is_empty()
            && !self.cleared_for_outro
            && !self.clear_all[player]
            && self.chart[player] == ChartAttackEffects::default()
            && self.accel[player] == AccelOverrides::default()
            && self.attack_flags[player] == AttackFlagOverrides::default()
            && self.visual[player] == VisualOverrides::default()
            && appearance_bits_eq(self.current_appearance[player], base_appearance)
            && appearance_bits_eq(self.target_appearance[player], base_appearance)
            && appearance_bits_eq(
                self.speed_appearance[player],
                AppearanceEffects::approach_speeds(),
            )
            && appearance_bits_eq(self.appearance[player], base_appearance)
            && self.visibility[player] == VisibilityOverrides::default()
            && self.scroll[player] == ScrollOverrides::default()
            && self.perspective[player] == PerspectiveOverrides::default()
            && self.scroll_speed[player].is_none()
            && self.mini_percent[player].is_none()
            && player_transform == SongLuaPlayerTransform::default()
    }

    /// Refreshes one player's attack state and returns a changed transform.
    ///
    /// `None` means the caller should retain `player_transform`; the attack
    /// state was already settled and no source windows can change it.
    /// The remaining base effects are constructed only when a refresh is needed.
    pub fn refresh_player(
        &mut self,
        player: usize,
        now: f32,
        delta_time: f32,
        base_appearance: AppearanceEffects,
        base_effects: impl FnOnce() -> AttackBaseEffects,
        player_transform: SongLuaPlayerTransform,
    ) -> Option<SongLuaPlayerTransform> {
        self.refresh_player_at_times(
            player, now, now, delta_time, base_appearance, base_effects, player_transform,
        )
    }

    /// Timed chart attacks use the prior raw PlayerState position. Lua windows
    /// use the current visible position, after ScreenGameplay updates its clock.
    #[allow(clippy::too_many_arguments)]
    pub fn refresh_player_at_times(
        &mut self,
        player: usize,
        now: f32,
        native_attack_second: f32,
        delta_time: f32,
        base_appearance: AppearanceEffects,
        base_effects: impl FnOnce() -> AttackBaseEffects,
        player_transform: SongLuaPlayerTransform,
    ) -> Option<SongLuaPlayerTransform> {
        if player >= MAX_PLAYERS
            || self.idle_player_settled(player, base_appearance, player_transform)
        {
            return None;
        }

        let base = base_effects();
        let approach_second = self.window_indices[player].eases.last_now
            .filter(|&prior| prior <= now).unwrap_or(now);
        self.window_indices[player].approach_eases.update(
            &self.song_lua_ease_windows[player], approach_second,
            |window| window.start_second, ease_window_expiry, ease_window_active,
        );
        self.update_window_indices_at_times(player, now, native_attack_second);
        let (attack_window_indices, ease_window_indices) = self.active_window_indices(player);
        let output = refresh_active_attack_player_indexed(
            ActiveAttackRefreshInput {
                now,
                native_attack_second,
                delta_time,
                attacks_cleared_for_outro: self.cleared_for_outro,
                base_appearance,
                base_visual: base.visual,
                base_accel: base.accel,
                base_attack_flags: base.attack_flags,
                base_scroll: base.scroll,
                base_perspective: base.perspective,
                base_mini_percent: base.mini_percent,
                attack_windows: &self.mask_windows[player],
                song_lua_ease_windows: &self.song_lua_ease_windows[player],
            },
            ActiveAttackRefreshState {
                active_attack_accel: self.accel[player],
                active_attack_flags: self.attack_flags[player],
                attack_current_appearance: self.current_appearance[player],
                active_attack_visual: self.visual[player],
                active_attack_visibility: self.visibility[player],
                active_attack_scroll: self.scroll[player],
                active_attack_perspective: self.perspective[player],
                active_attack_mini_percent: self.mini_percent[player],
                outro_attack_visual: self.outro_visual[player],
            },
            attack_window_indices,
            ease_window_indices,
            (approach_second, &self.window_indices[player].approach_eases.active),
        );

        self.target_appearance[player] = output.attack_target_appearance;
        self.speed_appearance[player] = output.attack_speed_appearance;
        self.current_appearance[player] = output.attack_current_appearance;
        self.outro_visual[player] = output.outro_attack_visual;
        self.clear_all[player] = output.active_attack_clear_all;
        self.chart[player] = output.active_attack_chart;
        self.accel[player] = output.active_attack_accel;
        self.fail_type[player] = output.active_fail_type;
        self.attack_flags[player] = output.active_attack_flags;
        self.visual[player] = output.active_attack_visual;
        self.appearance[player] = output.active_attack_appearance;
        self.visibility[player] = output.active_attack_visibility;
        self.scroll[player] = output.active_attack_scroll;
        self.perspective[player] = output.active_attack_perspective;
        self.scroll_speed[player] = output.active_attack_scroll_speed;
        self.mini_percent[player] = output.active_attack_mini_percent;
        Some(output.player_transform.resolve())
    }

    #[inline(always)]
    #[must_use]
    pub fn active_window_indices(&self, player: usize) -> (&[usize], &[usize]) {
        self.window_indices
            .get(player)
            .map_or((&[], &[]), |indices| {
                (
                    indices.merged_masks.as_slice(),
                    indices.eases.active.as_slice(),
                )
            })
    }

    #[must_use]
    pub fn window_index_stats(
        &self,
        player: usize,
    ) -> Option<(GameplayWindowIndexStats, GameplayWindowIndexStats)> {
        self.window_indices
            .get(player)
            .map(|indices| (indices.mask_stats(), indices.eases.stats))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NotefieldPlayerOptions {
    pub accel: AccelEffects,
    pub scroll: ScrollEffects,
    pub perspective: PerspectiveEffects,
    pub visual: VisualEffects,
    pub appearance: AppearanceEffects,
    pub visibility: VisibilityEffects,
    pub mini_percent: f32,
}

#[derive(Clone, Debug)]
pub struct GameplayModRuntimeState<OverlayActor, CapturedActor, StateDelta> {
    pub song_lua_compile_succeeded: bool,
    pub song_lua_visuals: SongLuaRuntimeVisuals<OverlayActor, CapturedActor, StateDelta>,
    song_lua_player_transforms: SongLuaPlayerTransforms,
    pub song_lua_fail_types: [Option<crate::GameplayFailType>; MAX_PLAYERS],
    /// Current PlayerOptions already advanced by the retained Lua runtime.
    song_lua_player_options: [Option<SongLuaPlayerOptions>; MAX_PLAYERS],
    /// Independent native ModsGroup timers for the next diagnostic refresh.
    #[cfg(any(test, feature = "test-support"))]
    replay_player_option_clock_deltas: Option<[f32; MAX_PLAYERS]>,
    attacks: GameplayAttackRuntimeState,
    /// Populated after an attack refresh confirms there are no pending
    /// windows and the player's options have settled to their profile.
    settled_notefield_options: [Option<NotefieldPlayerOptions>; MAX_PLAYERS],
    pub expand_seconds: [f32; MAX_PLAYERS],
}

pub fn apply_song_lua_player_eases(
    player: &mut SongLuaPlayerTransformValues,
    windows: &[SongLuaEaseMaskWindow],
    now: f32,
) {
    apply_song_lua_player_eases_selected(player, windows, None, now);
}

fn apply_song_lua_player_eases_selected(
    player: &mut SongLuaPlayerTransformValues,
    windows: &[SongLuaEaseMaskWindow],
    indices: Option<&[usize]>,
    now: f32,
) {
    for_each_selected(windows, indices, |window| {
        if let Some(value) = song_lua_ease_window_value(window, now) {
            song_lua_apply_player_transform_target(window.target, value, player);
        }
    });
}

pub fn apply_song_lua_attack_eases(
    attack: &mut ActiveAttackMaskValues,
    appearance: &mut AppearanceEffects,
    player: &mut SongLuaPlayerTransformValues,
    windows: &[SongLuaEaseMaskWindow],
    now: f32,
) {
    apply_song_lua_attack_eases_selected(
        attack,
        appearance,
        player,
        windows,
        None,
        now,
        false,
    );
}

fn apply_song_lua_attack_eases_selected(
    attack: &mut ActiveAttackMaskValues,
    appearance: &mut AppearanceEffects,
    player: &mut SongLuaPlayerTransformValues,
    windows: &[SongLuaEaseMaskWindow],
    indices: Option<&[usize]>,
    now: f32,
    skip_approached: bool,
) {
    for_each_selected(windows, indices, |window| {
        if skip_approached && window.approach_speed.is_some() {
            return;
        }
        if let Some(value) = song_lua_ease_window_value(window, now) {
            song_lua_apply_eased_target(
                window.target,
                value,
                &mut attack.accel,
                &mut attack.attack_flags,
                &mut attack.fail_type,
                &mut attack.visual,
                appearance,
                &mut attack.visibility,
                &mut attack.scroll,
                &mut attack.perspective,
                &mut attack.scroll_speed,
                &mut attack.mini_percent,
                player,
            );
        }
    });
}

fn apply_song_lua_approach_targets(
    attack: &mut ActiveAttackMaskValues,
    player: &mut SongLuaPlayerTransformValues,
    windows: &[SongLuaEaseMaskWindow],
    indices: Option<&[usize]>,
    now: f32,
) {
    for_each_selected(windows, indices, |window| {
        let Some(speed) = window.approach_speed else {
            return;
        };
        let Some(value) = song_lua_ease_window_value(window, now) else {
            return;
        };
        song_lua_apply_eased_target(
            window.target,
            value,
            &mut attack.accel,
            &mut attack.attack_flags,
            &mut attack.fail_type,
            &mut attack.visual,
            &mut attack.appearance_target,
            &mut attack.visibility,
            &mut attack.scroll,
            &mut attack.perspective,
            &mut attack.scroll_speed,
            &mut attack.mini_percent,
            player,
        );
        match window.target {
            SongLuaEaseMaskTarget::VisibilityDark => attack.visibility_speed.dark = Some(speed),
            SongLuaEaseMaskTarget::VisibilityDarkColumn(col) if col < MAX_COLS => {
                attack.visibility_speed.dark_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisibilityBlind => attack.visibility_speed.blind = Some(speed),
            SongLuaEaseMaskTarget::VisibilityCover => attack.visibility_speed.cover = Some(speed),
            SongLuaEaseMaskTarget::FailSetting
            | SongLuaEaseMaskTarget::VisualModTimerType
            | SongLuaEaseMaskTarget::VisualDizzyHolds
            | SongLuaEaseMaskTarget::VisualZBuffer
            | SongLuaEaseMaskTarget::VisualCosecant => {}
            SongLuaEaseMaskTarget::AccelBoost => attack.accel_speed.boost = Some(speed),
            SongLuaEaseMaskTarget::AccelBrake => attack.accel_speed.brake = Some(speed),
            SongLuaEaseMaskTarget::AccelWave => attack.accel_speed.wave = Some(speed),
            SongLuaEaseMaskTarget::AccelWavePeriod => attack.accel_speed.wave_period = Some(speed),
            SongLuaEaseMaskTarget::AccelExpand => attack.accel_speed.expand = Some(speed),
            SongLuaEaseMaskTarget::AccelExpandPeriod => {
                attack.accel_speed.expand_period = Some(speed)
            }
            SongLuaEaseMaskTarget::AccelBoomerang => attack.accel_speed.boomerang = Some(speed),
            SongLuaEaseMaskTarget::NoAttack => attack.attack_flag_speed.no_attack = Some(speed),
            SongLuaEaseMaskTarget::RandAttack => attack.attack_flag_speed.rand_attack = Some(speed),
            SongLuaEaseMaskTarget::VisualDrunk => attack.visual_speed.drunk = Some(speed),
            SongLuaEaseMaskTarget::VisualDrunkPeriod => {
                attack.visual_speed.drunk_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDrunkSpeed => {
                attack.visual_speed.drunk_speed = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDrunkOffset => {
                attack.visual_speed.drunk_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDizzy => attack.visual_speed.dizzy = Some(speed),
            SongLuaEaseMaskTarget::VisualTwirl => attack.visual_speed.twirl = Some(speed),
            SongLuaEaseMaskTarget::VisualRoll => attack.visual_speed.roll = Some(speed),
            SongLuaEaseMaskTarget::VisualParabolaX => attack.visual_speed.parabola_x = Some(speed),
            SongLuaEaseMaskTarget::VisualAttenuateX => {
                attack.visual_speed.attenuate_x = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualParabolaY => attack.visual_speed.parabola_y = Some(speed),
            SongLuaEaseMaskTarget::VisualAttenuateY => {
                attack.visual_speed.attenuate_y = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualModTimerMult => {
                attack.visual_speed.mod_timer_mult = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualModTimerOffset => {
                attack.visual_speed.mod_timer_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBumpyX => attack.visual_speed.bumpy_x = Some(speed),
            SongLuaEaseMaskTarget::VisualBumpyXOffset => {
                attack.visual_speed.bumpy_x_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBumpyXPeriod => {
                attack.visual_speed.bumpy_x_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanBumpy => attack.visual_speed.tan_bumpy = Some(speed),
            SongLuaEaseMaskTarget::VisualTanBumpyOffset => {
                attack.visual_speed.tan_bumpy_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanBumpyPeriod => {
                attack.visual_speed.tan_bumpy_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanBumpyX => attack.visual_speed.tan_bumpy_x = Some(speed),
            SongLuaEaseMaskTarget::VisualTanBumpyXOffset => {
                attack.visual_speed.tan_bumpy_x_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanBumpyXPeriod => {
                attack.visual_speed.tan_bumpy_x_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDrunkZ => attack.visual_speed.drunk_z = Some(speed),
            SongLuaEaseMaskTarget::VisualDrunkZOffset => {
                attack.visual_speed.drunk_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDrunkZSpeed => {
                attack.visual_speed.drunk_z_speed = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDrunkZPeriod => {
                attack.visual_speed.drunk_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanDrunk => attack.visual_speed.tan_drunk = Some(speed),
            SongLuaEaseMaskTarget::VisualTanDrunkOffset => {
                attack.visual_speed.tan_drunk_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanDrunkSpeed => {
                attack.visual_speed.tan_drunk_speed = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanDrunkPeriod => {
                attack.visual_speed.tan_drunk_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanDrunkZ => attack.visual_speed.tan_drunk_z = Some(speed),
            SongLuaEaseMaskTarget::VisualTanDrunkZOffset => {
                attack.visual_speed.tan_drunk_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanDrunkZSpeed => {
                attack.visual_speed.tan_drunk_z_speed = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTanDrunkZPeriod => {
                attack.visual_speed.tan_drunk_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDrawSize => attack.visual_speed.draw_size = Some(speed),
            SongLuaEaseMaskTarget::VisualDrawSizeBack => {
                attack.visual_speed.draw_size_back = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualSquare => attack.visual_speed.square = Some(speed),
            SongLuaEaseMaskTarget::VisualDigital => attack.visual_speed.digital = Some(speed),
            SongLuaEaseMaskTarget::VisualSquareOffset => {
                attack.visual_speed.square_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDigitalSteps => {
                attack.visual_speed.digital_steps = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDigitalOffset => {
                attack.visual_speed.digital_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualSquarePeriod => {
                attack.visual_speed.square_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDigitalPeriod => {
                attack.visual_speed.digital_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualSquareZ => attack.visual_speed.square_z = Some(speed),
            SongLuaEaseMaskTarget::VisualZigzag => attack.visual_speed.zigzag = Some(speed),
            SongLuaEaseMaskTarget::VisualZigzagZ => attack.visual_speed.zigzag_z = Some(speed),
            SongLuaEaseMaskTarget::VisualSquareZOffset => {
                attack.visual_speed.square_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualZigzagOffset => {
                attack.visual_speed.zigzag_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualZigzagZOffset => {
                attack.visual_speed.zigzag_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualSquareZPeriod => {
                attack.visual_speed.square_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualZigzagPeriod => {
                attack.visual_speed.zigzag_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualZigzagZPeriod => {
                attack.visual_speed.zigzag_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualXmode => attack.visual_speed.xmode = Some(speed),
            SongLuaEaseMaskTarget::VisualBounce => attack.visual_speed.bounce = Some(speed),
            SongLuaEaseMaskTarget::VisualBouncePeriod => {
                attack.visual_speed.bounce_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBounceOffset => {
                attack.visual_speed.bounce_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTornadoPeriod => {
                attack.visual_speed.tornado_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTornadoOffset => {
                attack.visual_speed.tornado_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualParabolaZ => attack.visual_speed.parabola_z = Some(speed),
            SongLuaEaseMaskTarget::VisualAttenuateZ => {
                attack.visual_speed.attenuate_z = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusion => attack.visual_speed.confusion = Some(speed),
            SongLuaEaseMaskTarget::VisualConfusionOffset => {
                attack.visual_speed.confusion_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionXOffset => {
                attack.visual_speed.confusion_x_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualFlip => attack.visual_speed.flip = Some(speed),
            SongLuaEaseMaskTarget::VisualInvert => attack.visual_speed.invert = Some(speed),
            SongLuaEaseMaskTarget::VisualTornado => attack.visual_speed.tornado = Some(speed),
            SongLuaEaseMaskTarget::VisualTipsy => attack.visual_speed.tipsy = Some(speed),
            SongLuaEaseMaskTarget::VisualTipsySpeed => {
                attack.visual_speed.tipsy_speed = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTipsyOffset => {
                attack.visual_speed.tipsy_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTiny => attack.visual_speed.tiny = Some(speed),
            SongLuaEaseMaskTarget::VisualBumpy => attack.visual_speed.bumpy = Some(speed),
            SongLuaEaseMaskTarget::VisualBumpyOffset => {
                attack.visual_speed.bumpy_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBumpyPeriod => {
                attack.visual_speed.bumpy_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualPulseInner => {
                attack.visual_speed.pulse_inner = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualPulseOuter => {
                attack.visual_speed.pulse_outer = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualPulsePeriod => {
                attack.visual_speed.pulse_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeatPeriod => {
                attack.visual_speed.beat_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualShrinkLinear => {
                attack.visual_speed.shrink_linear = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualShrinkMult => {
                attack.visual_speed.shrink_mult = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBounceZ => attack.visual_speed.bounce_z = Some(speed),
            SongLuaEaseMaskTarget::VisualBounceZOffset => {
                attack.visual_speed.bounce_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBounceZPeriod => {
                attack.visual_speed.bounce_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDigitalZ => attack.visual_speed.digital_z = Some(speed),
            SongLuaEaseMaskTarget::VisualDigitalZOffset => {
                attack.visual_speed.digital_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDigitalZPeriod => {
                attack.visual_speed.digital_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualDigitalZSteps => {
                attack.visual_speed.digital_z_steps = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTornadoZ => attack.visual_speed.tornado_z = Some(speed),
            SongLuaEaseMaskTarget::VisualTornadoZOffset => {
                attack.visual_speed.tornado_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTornadoZPeriod => {
                attack.visual_speed.tornado_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualSawtooth => attack.visual_speed.sawtooth = Some(speed),
            SongLuaEaseMaskTarget::VisualSawtoothPeriod => {
                attack.visual_speed.sawtooth_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualSawtoothZ => attack.visual_speed.sawtooth_z = Some(speed),
            SongLuaEaseMaskTarget::VisualSawtoothZPeriod => {
                attack.visual_speed.sawtooth_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionX => {
                attack.visual_speed.confusion_x = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionY => {
                attack.visual_speed.confusion_y = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionYOffset => {
                attack.visual_speed.confusion_y_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeatOffset => {
                attack.visual_speed.beat_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeatMult => attack.visual_speed.beat_mult = Some(speed),
            SongLuaEaseMaskTarget::VisualBeatY => attack.visual_speed.beat_y = Some(speed),
            SongLuaEaseMaskTarget::VisualBeatYOffset => {
                attack.visual_speed.beat_y_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeatYMult => attack.visual_speed.beat_y_mult = Some(speed),
            SongLuaEaseMaskTarget::VisualBeatYPeriod => {
                attack.visual_speed.beat_y_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeatZ => attack.visual_speed.beat_z = Some(speed),
            SongLuaEaseMaskTarget::VisualBeatZOffset => {
                attack.visual_speed.beat_z_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeatZMult => attack.visual_speed.beat_z_mult = Some(speed),
            SongLuaEaseMaskTarget::VisualBeatZPeriod => {
                attack.visual_speed.beat_z_period = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualPulseOffset => {
                attack.visual_speed.pulse_offset = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBeat => attack.visual_speed.beat = Some(speed),
            SongLuaEaseMaskTarget::VisualRandomSpeed => {
                attack.visual_speed.random_speed = Some(speed)
            }
            SongLuaEaseMaskTarget::AppearanceHidden => attack.appearance_speed.hidden = speed,
            SongLuaEaseMaskTarget::AppearanceHiddenOffset => {
                attack.appearance_speed.hidden_offset = speed
            }
            SongLuaEaseMaskTarget::AppearanceSudden => attack.appearance_speed.sudden = speed,
            SongLuaEaseMaskTarget::AppearanceSuddenOffset => {
                attack.appearance_speed.sudden_offset = speed
            }
            SongLuaEaseMaskTarget::AppearanceStealth => attack.appearance_speed.stealth = speed,
            SongLuaEaseMaskTarget::AppearanceStealthColumn(col) if col < MAX_COLS => {
                attack.appearance_speed.stealth_cols[col] = speed
            }
            SongLuaEaseMaskTarget::AppearanceBlink => attack.appearance_speed.blink = speed,
            SongLuaEaseMaskTarget::AppearanceRandomVanish => {
                attack.appearance_speed.random_vanish = speed
            }
            SongLuaEaseMaskTarget::ScrollReverse => {
                attack.scroll_approach_speed.reverse = Some(speed)
            }
            SongLuaEaseMaskTarget::ScrollSplit => attack.scroll_approach_speed.split = Some(speed),
            SongLuaEaseMaskTarget::ScrollAlternate => {
                attack.scroll_approach_speed.alternate = Some(speed)
            }
            SongLuaEaseMaskTarget::ScrollCross => attack.scroll_approach_speed.cross = Some(speed),
            SongLuaEaseMaskTarget::ScrollCentered => {
                attack.scroll_approach_speed.centered = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionOffsetColumn(col) if col < MAX_COLS => {
                attack.visual_speed.confusion_offset_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionXOffsetColumn(col) if col < MAX_COLS => {
                attack.visual_speed.confusion_x_offset_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualConfusionYOffsetColumn(col) if col < MAX_COLS => {
                attack.visual_speed.confusion_y_offset_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualBumpyColumn(col) if col < MAX_COLS => {
                attack.visual_speed.bumpy_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualTinyColumn(col) if col < MAX_COLS => {
                attack.visual_speed.tiny_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualMoveXColumn(col) if col < MAX_COLS => {
                attack.visual_speed.move_x_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualMoveYColumn(col) if col < MAX_COLS => {
                attack.visual_speed.move_y_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::VisualMoveZColumn(col) if col < MAX_COLS => {
                attack.visual_speed.move_z_cols[col] = Some(speed)
            }
            SongLuaEaseMaskTarget::PerspectiveTilt => attack.perspective_speed.tilt = Some(speed),
            SongLuaEaseMaskTarget::PerspectiveSkew => attack.perspective_speed.skew = Some(speed),
            SongLuaEaseMaskTarget::MiniPercent => attack.mini_speed = Some(speed),
            _ => {}
        }
    });
}

pub fn apply_active_attack_mask_window(
    values: &mut ActiveAttackMaskValues,
    window: &AttackMaskWindow,
    active_targets: AttackActiveTargets,
    persisted: bool,
    profile_mini_percent: f32,
) {
    if window.clear_all {
        values.clear_for_window();
    }
    if let Some(mode) = window.fail_type {
        values.fail_type = Some(mode);
    }
    values.chart.insert_mask |= window.chart.insert_mask;
    values.chart.remove_mask |= window.chart.remove_mask;
    values.chart.holds_mask |= window.chart.holds_mask;
    values.chart.turn_bits |= window.chart.turn_bits;

    if let Some(v) = window.accel.boost {
        values.accel.boost = Some(v);
    }
    if let Some(v) = window.accel.brake {
        values.accel.brake = Some(v);
    }
    if let Some(v) = window.accel.wave {
        values.accel.wave = Some(v);
    }
    if let Some(v) = window.accel.wave_period {
        values.accel.wave_period = Some(v);
    }
    if let Some(v) = window.accel.expand_period {
        values.accel.expand_period = Some(v);
    }
    if let Some(v) = window.accel.expand {
        values.accel.expand = Some(v);
    }
    if let Some(v) = window.accel.boomerang {
        values.accel.boomerang = Some(v);
    }

    if window.accel.boost.is_some() {
        values.accel_speed.boost = window.accel_speed.boost;
    }
    if window.accel.brake.is_some() {
        values.accel_speed.brake = window.accel_speed.brake;
    }
    if window.accel.wave.is_some() {
        values.accel_speed.wave = window.accel_speed.wave;
    }
    if window.accel.wave_period.is_some() {
        values.accel_speed.wave_period = window.accel_speed.wave_period;
    }
    if window.accel.expand.is_some() {
        values.accel_speed.expand = window.accel_speed.expand;
    }
    if window.accel.expand_period.is_some() {
        values.accel_speed.expand_period = window.accel_speed.expand_period;
    }
    if window.accel.boomerang.is_some() {
        values.accel_speed.boomerang = window.accel_speed.boomerang;
    }
    if let Some(value) = window.attack_flags.no_attack {
        values.attack_flags.no_attack = Some(value);
        values.attack_flag_speed.no_attack = window.attack_flag_speed.no_attack;
    }
    if let Some(value) = window.attack_flags.rand_attack {
        values.attack_flags.rand_attack = Some(value);
        values.attack_flag_speed.rand_attack = window.attack_flag_speed.rand_attack;
    }
    apply_active_visual_window(values, window, active_targets, persisted);
    apply_appearance_target(
        &mut values.appearance_target,
        &mut values.appearance_speed,
        window.appearance,
        window.appearance_speed,
    );

    if let Some(v) = window.visibility.dark {
        values.visibility.dark = Some(v);
        values.visibility_speed.dark = window.visibility_speed.dark;
    }
    for col in 0..MAX_COLS {
        if let Some(value) = window.visibility.dark_cols[col] {
            values.visibility.dark_cols[col] = Some(value);
            values.visibility_speed.dark_cols[col] = window.visibility_speed.dark_cols[col];
        }
    }
    if let Some(v) = window.visibility.blind {
        values.visibility.blind = Some(v);
        values.visibility_speed.blind = window.visibility_speed.blind;
    }
    if let Some(v) = window.visibility.cover {
        values.visibility.cover = Some(v);
        values.visibility_speed.cover = window.visibility_speed.cover;
    }

    apply_active_scroll_window(values, window, active_targets, persisted);

    if let Some(v) = window.perspective.tilt {
        values.perspective.tilt = Some(v);
        values.perspective_speed.tilt = window.perspective_speed.tilt;
    }
    if let Some(v) = window.perspective.skew {
        values.perspective.skew = Some(v);
        values.perspective_speed.skew = window.perspective_speed.skew;
    }
    if let Some(speed) = window.scroll_speed {
        values.scroll_speed = Some(speed);
    }
    if let Some(mini) = window.mini_percent.filter(|v| v.is_finite())
        && persisted_mini_allowed(persisted, active_targets)
    {
        let base = if values.clear_all {
            0.0
        } else {
            profile_mini_percent
        };
        values.mini_percent = Some(attack_mini_target_percent(mini, window.mini_mode, base));
        values.mini_speed = window.mini_speed;
    }
}

#[must_use]
pub fn refresh_active_attack_player(
    input: ActiveAttackRefreshInput<'_>,
    state: ActiveAttackRefreshState,
) -> ActiveAttackRefreshOutput {
    if input.attack_windows.is_empty()
        && input.song_lua_ease_windows.is_empty()
        && !input.attacks_cleared_for_outro
    {
        return refresh_idle_attack_player(input, state);
    }
    refresh_active_attack_player_full(input, state, None, None, (input.now, None))
}

#[inline(always)]
fn appearance_bits_eq(left: AppearanceEffects, right: AppearanceEffects) -> bool {
    left.hidden.to_bits() == right.hidden.to_bits()
        && left.hidden_offset.to_bits() == right.hidden_offset.to_bits()
        && left.sudden.to_bits() == right.sudden.to_bits()
        && left.sudden_offset.to_bits() == right.sudden_offset.to_bits()
        && left.stealth.to_bits() == right.stealth.to_bits()
        && left.blink.to_bits() == right.blink.to_bits()
        && left.random_vanish.to_bits() == right.random_vanish.to_bits()
        && left.stealth_type == right.stealth_type
        && left.stealth_past_receptors == right.stealth_past_receptors
        && left
            .stealth_cols
            .iter()
            .zip(right.stealth_cols)
            .all(|(left, right)| left.to_bits() == right.to_bits())
}

#[inline]
fn refresh_idle_attack_player(
    input: ActiveAttackRefreshInput<'_>,
    mut state: ActiveAttackRefreshState,
) -> ActiveAttackRefreshOutput {
    let appearance_speed = AppearanceEffects::approach_speeds();
    if !appearance_bits_eq(state.attack_current_appearance, input.base_appearance) {
        approach_appearance_effects(
            &mut state.attack_current_appearance,
            input.base_appearance,
            appearance_speed,
            input.delta_time,
        );
    }
    approach_accel_overrides(
        &mut state.active_attack_accel,
        AccelOverrides::default(),
        AccelOverrides::default(),
        input.base_accel,
        input.delta_time,
    );
    approach_attack_flags(
        &mut state.active_attack_flags,
        AttackFlagOverrides::default(),
        AttackFlagOverrides::default(),
        input.base_attack_flags,
        false,
        input.delta_time,
    );
    if state.active_attack_visual.any() {
        approach_visual_overrides_to_target(
            &mut state.active_attack_visual,
            VisualOverrides::default(),
            VisualOverrides::default(),
            input.base_visual,
            input.delta_time,
        );
    }
    approach_visibility_overrides(
        &mut state.active_attack_visibility,
        VisibilityOverrides::default(),
        VisibilityOverrides::default(),
        input.delta_time,
    );
    approach_scroll_overrides_to_target(
        &mut state.active_attack_scroll,
        ScrollOverrides::default(),
        ScrollOverrides::default(),
        input.base_scroll,
        input.delta_time,
    );
    approach_perspective_overrides(
        &mut state.active_attack_perspective,
        PerspectiveOverrides::default(),
        PerspectiveOverrides::default(),
        input.base_perspective,
        false,
        input.delta_time,
    );
    approach_attack_mini_percent_to_target(
        &mut state.active_attack_mini_percent,
        None,
        input.base_mini_percent,
        None,
        input.delta_time,
    );
    let appearance = state.attack_current_appearance;
    ActiveAttackRefreshOutput {
        attack_target_appearance: input.base_appearance,
        attack_speed_appearance: appearance_speed,
        attack_current_appearance: appearance,
        active_attack_clear_all: false,
        active_attack_chart: ChartAttackEffects::default(),
        active_attack_accel: state.active_attack_accel,
        active_fail_type: None,
        active_attack_flags: state.active_attack_flags,
        active_attack_visual: state.active_attack_visual,
        active_attack_appearance: appearance,
        active_attack_visibility: state.active_attack_visibility,
        active_attack_scroll: state.active_attack_scroll,
        active_attack_perspective: state.active_attack_perspective,
        active_attack_scroll_speed: None,
        active_attack_mini_percent: state.active_attack_mini_percent,
        outro_attack_visual: state.outro_attack_visual,
        player_transform: SongLuaPlayerTransformValues::default(),
    }
}

#[must_use]
pub fn refresh_active_attack_player_indexed(
    input: ActiveAttackRefreshInput<'_>,
    state: ActiveAttackRefreshState,
    attack_window_indices: &[usize],
    ease_window_indices: &[usize],
    approach: (f32, &[usize]),
) -> ActiveAttackRefreshOutput {
    if input.attack_windows.is_empty()
        && input.song_lua_ease_windows.is_empty()
        && !input.attacks_cleared_for_outro
    {
        return refresh_active_attack_player(input, state);
    }
    if attack_window_indices.is_empty()
        && ease_window_indices.is_empty()
        && approach.1.is_empty()
        && !input.attacks_cleared_for_outro
        && appearance_bits_eq(state.attack_current_appearance, input.base_appearance)
    {
        return refresh_idle_attack_player(input, state);
    }
    refresh_active_attack_player_full(
        input,
        state,
        Some(attack_window_indices),
        Some(ease_window_indices),
        (approach.0, Some(approach.1)),
    )
}

/// Evaluates the selected attack and ease windows for one player.
fn refresh_active_attack_player_full(
    input: ActiveAttackRefreshInput<'_>,
    mut state: ActiveAttackRefreshState,
    attack_window_indices: Option<&[usize]>,
    ease_window_indices: Option<&[usize]>,
    approach: (f32, Option<&[usize]>),
) -> ActiveAttackRefreshOutput {
    let active_targets = collect_active_attack_targets_selected(
        input.attack_windows,
        attack_window_indices,
        input.now,
        input.native_attack_second,
    );
    let mut attack = ActiveAttackMaskValues::new(input.base_appearance);
    let mut player_transform = SongLuaPlayerTransformValues::default();
    for_each_selected(input.attack_windows, attack_window_indices, |window| {
        let second = window.clock.sample(input.now, input.native_attack_second);
        let persisted = window.persist_after_end && second >= window.end_second;
        if !input.attacks_cleared_for_outro && attack_window_active(window, second) {
            apply_active_attack_mask_window(
                &mut attack,
                window,
                active_targets,
                persisted,
                input.base_mini_percent,
            );
        }
    });

    if !input.attacks_cleared_for_outro {
        apply_song_lua_approach_targets(
            &mut attack,
            &mut player_transform,
            input.song_lua_ease_windows,
            approach.1,
            approach.0,
        );
    }

    approach_appearance_effects(
        &mut state.attack_current_appearance,
        attack.appearance_target,
        attack.appearance_speed,
        input.delta_time,
    );
    approach_attack_flags(
        &mut state.active_attack_flags,
        attack.attack_flags,
        attack.attack_flag_speed,
        input.base_attack_flags,
        attack.clear_all,
        input.delta_time,
    );
    attack.attack_flags = state.active_attack_flags;
    let mut appearance = state.attack_current_appearance;
    if input.attacks_cleared_for_outro {
        apply_song_lua_player_eases_selected(
            &mut player_transform,
            input.song_lua_ease_windows,
            ease_window_indices,
            input.now,
        );
        let mut visual = state.outro_attack_visual;
        approach_visual_overrides_to_base(&mut visual, input.base_visual, input.delta_time);
        return ActiveAttackRefreshOutput {
            attack_target_appearance: attack.appearance_target,
            attack_speed_appearance: attack.appearance_speed,
            attack_current_appearance: appearance,
            active_attack_clear_all: false,
            active_attack_chart: ChartAttackEffects::default(),
            active_attack_accel: AccelOverrides::default(),
            active_fail_type: None,
            active_attack_flags: state.active_attack_flags,
            active_attack_visual: visual,
            active_attack_appearance: appearance,
            active_attack_visibility: state.active_attack_visibility,
            active_attack_scroll: ScrollOverrides::default(),
            active_attack_perspective: PerspectiveOverrides::default(),
            active_attack_scroll_speed: None,
            active_attack_mini_percent: None,
            outro_attack_visual: visual,
            player_transform,
        };
    }

    let base_accel = if attack.clear_all {
        AccelEffects::default()
    } else {
        input.base_accel
    };
    approach_accel_overrides(
        &mut state.active_attack_accel,
        attack.accel,
        attack.accel_speed,
        base_accel,
        input.delta_time,
    );
    attack.accel = state.active_attack_accel;

    let base_visual = if attack.clear_all {
        VisualEffects::default()
    } else {
        input.base_visual
    };
    approach_visual_overrides_to_target(
        &mut state.active_attack_visual,
        attack.visual,
        attack.visual_speed,
        base_visual,
        input.delta_time,
    );
    attack.visual = state.active_attack_visual;

    approach_visibility_overrides(
        &mut state.active_attack_visibility,
        attack.visibility,
        attack.visibility_speed,
        input.delta_time,
    );
    attack.visibility = state.active_attack_visibility;

    let base_scroll = if attack.clear_all {
        ScrollEffects::default()
    } else {
        input.base_scroll
    };
    approach_scroll_overrides_to_target(
        &mut state.active_attack_scroll,
        attack.scroll,
        attack.scroll_approach_speed,
        base_scroll,
        input.delta_time,
    );
    attack.scroll = state.active_attack_scroll;

    approach_perspective_overrides(
        &mut state.active_attack_perspective,
        attack.perspective,
        attack.perspective_speed,
        input.base_perspective,
        attack.clear_all,
        input.delta_time,
    );
    attack.perspective = state.active_attack_perspective;

    let base_mini_percent = if attack.clear_all {
        0.0
    } else {
        input.base_mini_percent
    };
    approach_attack_mini_percent_to_target(
        &mut state.active_attack_mini_percent,
        attack.mini_percent,
        base_mini_percent,
        attack.mini_speed,
        input.delta_time,
    );
    attack.mini_percent = state.active_attack_mini_percent;

    apply_song_lua_attack_eases_selected(
        &mut attack,
        &mut appearance,
        &mut player_transform,
        input.song_lua_ease_windows,
        ease_window_indices,
        input.now,
        true,
    );

    ActiveAttackRefreshOutput {
        attack_target_appearance: attack.appearance_target,
        attack_speed_appearance: attack.appearance_speed,
        attack_current_appearance: appearance,
        active_attack_clear_all: attack.clear_all,
        active_attack_chart: attack.chart,
        active_attack_accel: attack.accel,
        active_fail_type: attack.fail_type,
        active_attack_flags: attack.attack_flags,
        active_attack_visual: attack.visual,
        active_attack_appearance: appearance,
        active_attack_visibility: attack.visibility,
        active_attack_scroll: attack.scroll,
        active_attack_perspective: attack.perspective,
        active_attack_scroll_speed: attack.scroll_speed,
        active_attack_mini_percent: attack.mini_percent,
        outro_attack_visual: state.outro_attack_visual,
        player_transform,
    }
}

const fn apply_active_visual_target(
    value: &mut Option<f32>,
    speed: &mut Option<f32>,
    incoming: Option<f32>,
    incoming_speed: Option<f32>,
    active_target: Option<f32>,
    active_clear_all: bool,
    persisted: bool,
) {
    if let Some(v) = incoming
        && persisted_target_allowed(persisted, active_clear_all, active_target)
    {
        *value = Some(v);
        *speed = incoming_speed;
    }
}

fn apply_active_visual_cols(
    values: &mut [Option<f32>; MAX_COLS],
    speeds: &mut [Option<f32>; MAX_COLS],
    incoming: [Option<f32>; MAX_COLS],
    incoming_speeds: [Option<f32>; MAX_COLS],
    active: [Option<f32>; MAX_COLS],
    active_clear_all: bool,
    persisted: bool,
) {
    for col in 0..MAX_COLS {
        apply_active_visual_target(
            &mut values[col],
            &mut speeds[col],
            incoming[col],
            incoming_speeds[col],
            active[col],
            active_clear_all,
            persisted,
        );
    }
}

fn apply_active_visual_window(
    values: &mut ActiveAttackMaskValues,
    window: &AttackMaskWindow,
    active_targets: AttackActiveTargets,
    persisted: bool,
) {
    let active_clear_all = active_targets.clear_all;
    if let Some(value) = window.visual.mod_timer_type
        && (!persisted || (!active_clear_all && active_targets.visual.mod_timer_type.is_none()))
    {
        values.visual.mod_timer_type = Some(value);
    }
    if let Some(value) = window.visual.dizzy_holds
        && (!persisted || (!active_clear_all && active_targets.visual.dizzy_holds.is_none()))
    {
        values.visual.dizzy_holds = Some(value);
    }
    if let Some(value) = window.visual.z_buffer
        && (!persisted || (!active_clear_all && active_targets.visual.z_buffer.is_none()))
    {
        values.visual.z_buffer = Some(value);
    }
    if let Some(value) = window.visual.cosecant
        && (!persisted || (!active_clear_all && active_targets.visual.cosecant.is_none()))
    {
        values.visual.cosecant = Some(value);
    }
    apply_active_visual_target(
        &mut values.visual.drunk,
        &mut values.visual_speed.drunk,
        window.visual.drunk,
        window.visual_speed.drunk,
        active_targets.visual.drunk,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_period,
        &mut values.visual_speed.drunk_period,
        window.visual.drunk_period,
        window.visual_speed.drunk_period,
        active_targets.visual.drunk_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_speed,
        &mut values.visual_speed.drunk_speed,
        window.visual.drunk_speed,
        window.visual_speed.drunk_speed,
        active_targets.visual.drunk_speed,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_offset,
        &mut values.visual_speed.drunk_offset,
        window.visual.drunk_offset,
        window.visual_speed.drunk_offset,
        active_targets.visual.drunk_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.dizzy,
        &mut values.visual_speed.dizzy,
        window.visual.dizzy,
        window.visual_speed.dizzy,
        active_targets.visual.dizzy,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.twirl,
        &mut values.visual_speed.twirl,
        window.visual.twirl,
        window.visual_speed.twirl,
        active_targets.visual.twirl,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.roll,
        &mut values.visual_speed.roll,
        window.visual.roll,
        window.visual_speed.roll,
        active_targets.visual.roll,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.parabola_x,
        &mut values.visual_speed.parabola_x,
        window.visual.parabola_x,
        window.visual_speed.parabola_x,
        active_targets.visual.parabola_x,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.attenuate_x,
        &mut values.visual_speed.attenuate_x,
        window.visual.attenuate_x,
        window.visual_speed.attenuate_x,
        active_targets.visual.attenuate_x,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.parabola_y,
        &mut values.visual_speed.parabola_y,
        window.visual.parabola_y,
        window.visual_speed.parabola_y,
        active_targets.visual.parabola_y,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.attenuate_y,
        &mut values.visual_speed.attenuate_y,
        window.visual.attenuate_y,
        window.visual_speed.attenuate_y,
        active_targets.visual.attenuate_y,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.mod_timer_mult,
        &mut values.visual_speed.mod_timer_mult,
        window.visual.mod_timer_mult,
        window.visual_speed.mod_timer_mult,
        active_targets.visual.mod_timer_mult,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.mod_timer_offset,
        &mut values.visual_speed.mod_timer_offset,
        window.visual.mod_timer_offset,
        window.visual_speed.mod_timer_offset,
        active_targets.visual.mod_timer_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bumpy_x,
        &mut values.visual_speed.bumpy_x,
        window.visual.bumpy_x,
        window.visual_speed.bumpy_x,
        active_targets.visual.bumpy_x,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bumpy_x_offset,
        &mut values.visual_speed.bumpy_x_offset,
        window.visual.bumpy_x_offset,
        window.visual_speed.bumpy_x_offset,
        active_targets.visual.bumpy_x_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bumpy_x_period,
        &mut values.visual_speed.bumpy_x_period,
        window.visual.bumpy_x_period,
        window.visual_speed.bumpy_x_period,
        active_targets.visual.bumpy_x_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_bumpy,
        &mut values.visual_speed.tan_bumpy,
        window.visual.tan_bumpy,
        window.visual_speed.tan_bumpy,
        active_targets.visual.tan_bumpy,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_bumpy_offset,
        &mut values.visual_speed.tan_bumpy_offset,
        window.visual.tan_bumpy_offset,
        window.visual_speed.tan_bumpy_offset,
        active_targets.visual.tan_bumpy_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_bumpy_period,
        &mut values.visual_speed.tan_bumpy_period,
        window.visual.tan_bumpy_period,
        window.visual_speed.tan_bumpy_period,
        active_targets.visual.tan_bumpy_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_bumpy_x,
        &mut values.visual_speed.tan_bumpy_x,
        window.visual.tan_bumpy_x,
        window.visual_speed.tan_bumpy_x,
        active_targets.visual.tan_bumpy_x,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_bumpy_x_offset,
        &mut values.visual_speed.tan_bumpy_x_offset,
        window.visual.tan_bumpy_x_offset,
        window.visual_speed.tan_bumpy_x_offset,
        active_targets.visual.tan_bumpy_x_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_bumpy_x_period,
        &mut values.visual_speed.tan_bumpy_x_period,
        window.visual.tan_bumpy_x_period,
        window.visual_speed.tan_bumpy_x_period,
        active_targets.visual.tan_bumpy_x_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_z,
        &mut values.visual_speed.drunk_z,
        window.visual.drunk_z,
        window.visual_speed.drunk_z,
        active_targets.visual.drunk_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_z_offset,
        &mut values.visual_speed.drunk_z_offset,
        window.visual.drunk_z_offset,
        window.visual_speed.drunk_z_offset,
        active_targets.visual.drunk_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_z_speed,
        &mut values.visual_speed.drunk_z_speed,
        window.visual.drunk_z_speed,
        window.visual_speed.drunk_z_speed,
        active_targets.visual.drunk_z_speed,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.drunk_z_period,
        &mut values.visual_speed.drunk_z_period,
        window.visual.drunk_z_period,
        window.visual_speed.drunk_z_period,
        active_targets.visual.drunk_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk,
        &mut values.visual_speed.tan_drunk,
        window.visual.tan_drunk,
        window.visual_speed.tan_drunk,
        active_targets.visual.tan_drunk,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_offset,
        &mut values.visual_speed.tan_drunk_offset,
        window.visual.tan_drunk_offset,
        window.visual_speed.tan_drunk_offset,
        active_targets.visual.tan_drunk_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_speed,
        &mut values.visual_speed.tan_drunk_speed,
        window.visual.tan_drunk_speed,
        window.visual_speed.tan_drunk_speed,
        active_targets.visual.tan_drunk_speed,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_period,
        &mut values.visual_speed.tan_drunk_period,
        window.visual.tan_drunk_period,
        window.visual_speed.tan_drunk_period,
        active_targets.visual.tan_drunk_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_z,
        &mut values.visual_speed.tan_drunk_z,
        window.visual.tan_drunk_z,
        window.visual_speed.tan_drunk_z,
        active_targets.visual.tan_drunk_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_z_offset,
        &mut values.visual_speed.tan_drunk_z_offset,
        window.visual.tan_drunk_z_offset,
        window.visual_speed.tan_drunk_z_offset,
        active_targets.visual.tan_drunk_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_z_speed,
        &mut values.visual_speed.tan_drunk_z_speed,
        window.visual.tan_drunk_z_speed,
        window.visual_speed.tan_drunk_z_speed,
        active_targets.visual.tan_drunk_z_speed,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tan_drunk_z_period,
        &mut values.visual_speed.tan_drunk_z_period,
        window.visual.tan_drunk_z_period,
        window.visual_speed.tan_drunk_z_period,
        active_targets.visual.tan_drunk_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.draw_size,
        &mut values.visual_speed.draw_size,
        window.visual.draw_size,
        window.visual_speed.draw_size,
        active_targets.visual.draw_size,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.draw_size_back,
        &mut values.visual_speed.draw_size_back,
        window.visual.draw_size_back,
        window.visual_speed.draw_size_back,
        active_targets.visual.draw_size_back,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.square,
        &mut values.visual_speed.square,
        window.visual.square,
        window.visual_speed.square,
        active_targets.visual.square,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital,
        &mut values.visual_speed.digital,
        window.visual.digital,
        window.visual_speed.digital,
        active_targets.visual.digital,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.square_offset,
        &mut values.visual_speed.square_offset,
        window.visual.square_offset,
        window.visual_speed.square_offset,
        active_targets.visual.square_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_steps,
        &mut values.visual_speed.digital_steps,
        window.visual.digital_steps,
        window.visual_speed.digital_steps,
        active_targets.visual.digital_steps,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_offset,
        &mut values.visual_speed.digital_offset,
        window.visual.digital_offset,
        window.visual_speed.digital_offset,
        active_targets.visual.digital_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.square_period,
        &mut values.visual_speed.square_period,
        window.visual.square_period,
        window.visual_speed.square_period,
        active_targets.visual.square_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_period,
        &mut values.visual_speed.digital_period,
        window.visual.digital_period,
        window.visual_speed.digital_period,
        active_targets.visual.digital_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.square_z,
        &mut values.visual_speed.square_z,
        window.visual.square_z,
        window.visual_speed.square_z,
        active_targets.visual.square_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.zigzag,
        &mut values.visual_speed.zigzag,
        window.visual.zigzag,
        window.visual_speed.zigzag,
        active_targets.visual.zigzag,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.zigzag_z,
        &mut values.visual_speed.zigzag_z,
        window.visual.zigzag_z,
        window.visual_speed.zigzag_z,
        active_targets.visual.zigzag_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.square_z_offset,
        &mut values.visual_speed.square_z_offset,
        window.visual.square_z_offset,
        window.visual_speed.square_z_offset,
        active_targets.visual.square_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.zigzag_offset,
        &mut values.visual_speed.zigzag_offset,
        window.visual.zigzag_offset,
        window.visual_speed.zigzag_offset,
        active_targets.visual.zigzag_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.zigzag_z_offset,
        &mut values.visual_speed.zigzag_z_offset,
        window.visual.zigzag_z_offset,
        window.visual_speed.zigzag_z_offset,
        active_targets.visual.zigzag_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.square_z_period,
        &mut values.visual_speed.square_z_period,
        window.visual.square_z_period,
        window.visual_speed.square_z_period,
        active_targets.visual.square_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.zigzag_period,
        &mut values.visual_speed.zigzag_period,
        window.visual.zigzag_period,
        window.visual_speed.zigzag_period,
        active_targets.visual.zigzag_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.zigzag_z_period,
        &mut values.visual_speed.zigzag_z_period,
        window.visual.zigzag_z_period,
        window.visual_speed.zigzag_z_period,
        active_targets.visual.zigzag_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.xmode,
        &mut values.visual_speed.xmode,
        window.visual.xmode,
        window.visual_speed.xmode,
        active_targets.visual.xmode,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bounce,
        &mut values.visual_speed.bounce,
        window.visual.bounce,
        window.visual_speed.bounce,
        active_targets.visual.bounce,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bounce_period,
        &mut values.visual_speed.bounce_period,
        window.visual.bounce_period,
        window.visual_speed.bounce_period,
        active_targets.visual.bounce_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bounce_offset,
        &mut values.visual_speed.bounce_offset,
        window.visual.bounce_offset,
        window.visual_speed.bounce_offset,
        active_targets.visual.bounce_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tornado_period,
        &mut values.visual_speed.tornado_period,
        window.visual.tornado_period,
        window.visual_speed.tornado_period,
        active_targets.visual.tornado_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tornado_offset,
        &mut values.visual_speed.tornado_offset,
        window.visual.tornado_offset,
        window.visual_speed.tornado_offset,
        active_targets.visual.tornado_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.parabola_z,
        &mut values.visual_speed.parabola_z,
        window.visual.parabola_z,
        window.visual_speed.parabola_z,
        active_targets.visual.parabola_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.attenuate_z,
        &mut values.visual_speed.attenuate_z,
        window.visual.attenuate_z,
        window.visual_speed.attenuate_z,
        active_targets.visual.attenuate_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.confusion,
        &mut values.visual_speed.confusion,
        window.visual.confusion,
        window.visual_speed.confusion,
        active_targets.visual.confusion,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.confusion_offset,
        &mut values.visual_speed.confusion_offset,
        window.visual.confusion_offset,
        window.visual_speed.confusion_offset,
        active_targets.visual.confusion_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.confusion_x_offset,
        &mut values.visual_speed.confusion_x_offset,
        window.visual.confusion_x_offset,
        window.visual_speed.confusion_x_offset,
        active_targets.visual.confusion_x_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.confusion_offset_cols,
        &mut values.visual_speed.confusion_offset_cols,
        window.visual.confusion_offset_cols,
        window.visual_speed.confusion_offset_cols,
        active_targets.visual.confusion_offset_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.confusion_x_offset_cols,
        &mut values.visual_speed.confusion_x_offset_cols,
        window.visual.confusion_x_offset_cols,
        window.visual_speed.confusion_x_offset_cols,
        active_targets.visual.confusion_x_offset_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.confusion_y_offset_cols,
        &mut values.visual_speed.confusion_y_offset_cols,
        window.visual.confusion_y_offset_cols,
        window.visual_speed.confusion_y_offset_cols,
        active_targets.visual.confusion_y_offset_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.flip,
        &mut values.visual_speed.flip,
        window.visual.flip,
        window.visual_speed.flip,
        active_targets.visual.flip,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.invert,
        &mut values.visual_speed.invert,
        window.visual.invert,
        window.visual_speed.invert,
        active_targets.visual.invert,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tornado,
        &mut values.visual_speed.tornado,
        window.visual.tornado,
        window.visual_speed.tornado,
        active_targets.visual.tornado,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tipsy,
        &mut values.visual_speed.tipsy,
        window.visual.tipsy,
        window.visual_speed.tipsy,
        active_targets.visual.tipsy,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tipsy_speed,
        &mut values.visual_speed.tipsy_speed,
        window.visual.tipsy_speed,
        window.visual_speed.tipsy_speed,
        active_targets.visual.tipsy_speed,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tipsy_offset,
        &mut values.visual_speed.tipsy_offset,
        window.visual.tipsy_offset,
        window.visual_speed.tipsy_offset,
        active_targets.visual.tipsy_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tiny,
        &mut values.visual_speed.tiny,
        window.visual.tiny,
        window.visual_speed.tiny,
        active_targets.visual.tiny,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bumpy,
        &mut values.visual_speed.bumpy,
        window.visual.bumpy,
        window.visual_speed.bumpy,
        active_targets.visual.bumpy,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bumpy_offset,
        &mut values.visual_speed.bumpy_offset,
        window.visual.bumpy_offset,
        window.visual_speed.bumpy_offset,
        active_targets.visual.bumpy_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bumpy_period,
        &mut values.visual_speed.bumpy_period,
        window.visual.bumpy_period,
        window.visual_speed.bumpy_period,
        active_targets.visual.bumpy_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.bumpy_cols,
        &mut values.visual_speed.bumpy_cols,
        window.visual.bumpy_cols,
        window.visual_speed.bumpy_cols,
        active_targets.visual.bumpy_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.tiny_cols,
        &mut values.visual_speed.tiny_cols,
        window.visual.tiny_cols,
        window.visual_speed.tiny_cols,
        active_targets.visual.tiny_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.move_x_cols,
        &mut values.visual_speed.move_x_cols,
        window.visual.move_x_cols,
        window.visual_speed.move_x_cols,
        active_targets.visual.move_x_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.move_y_cols,
        &mut values.visual_speed.move_y_cols,
        window.visual.move_y_cols,
        window.visual_speed.move_y_cols,
        active_targets.visual.move_y_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_cols(
        &mut values.visual.move_z_cols,
        &mut values.visual_speed.move_z_cols,
        window.visual.move_z_cols,
        window.visual_speed.move_z_cols,
        active_targets.visual.move_z_cols,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.pulse_inner,
        &mut values.visual_speed.pulse_inner,
        window.visual.pulse_inner,
        window.visual_speed.pulse_inner,
        active_targets.visual.pulse_inner,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.pulse_outer,
        &mut values.visual_speed.pulse_outer,
        window.visual.pulse_outer,
        window.visual_speed.pulse_outer,
        active_targets.visual.pulse_outer,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.pulse_period,
        &mut values.visual_speed.pulse_period,
        window.visual.pulse_period,
        window.visual_speed.pulse_period,
        active_targets.visual.pulse_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_period,
        &mut values.visual_speed.beat_period,
        window.visual.beat_period,
        window.visual_speed.beat_period,
        active_targets.visual.beat_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.shrink_linear,
        &mut values.visual_speed.shrink_linear,
        window.visual.shrink_linear,
        window.visual_speed.shrink_linear,
        active_targets.visual.shrink_linear,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.shrink_mult,
        &mut values.visual_speed.shrink_mult,
        window.visual.shrink_mult,
        window.visual_speed.shrink_mult,
        active_targets.visual.shrink_mult,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bounce_z,
        &mut values.visual_speed.bounce_z,
        window.visual.bounce_z,
        window.visual_speed.bounce_z,
        active_targets.visual.bounce_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bounce_z_offset,
        &mut values.visual_speed.bounce_z_offset,
        window.visual.bounce_z_offset,
        window.visual_speed.bounce_z_offset,
        active_targets.visual.bounce_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.bounce_z_period,
        &mut values.visual_speed.bounce_z_period,
        window.visual.bounce_z_period,
        window.visual_speed.bounce_z_period,
        active_targets.visual.bounce_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_z,
        &mut values.visual_speed.digital_z,
        window.visual.digital_z,
        window.visual_speed.digital_z,
        active_targets.visual.digital_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_z_offset,
        &mut values.visual_speed.digital_z_offset,
        window.visual.digital_z_offset,
        window.visual_speed.digital_z_offset,
        active_targets.visual.digital_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_z_period,
        &mut values.visual_speed.digital_z_period,
        window.visual.digital_z_period,
        window.visual_speed.digital_z_period,
        active_targets.visual.digital_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.digital_z_steps,
        &mut values.visual_speed.digital_z_steps,
        window.visual.digital_z_steps,
        window.visual_speed.digital_z_steps,
        active_targets.visual.digital_z_steps,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tornado_z,
        &mut values.visual_speed.tornado_z,
        window.visual.tornado_z,
        window.visual_speed.tornado_z,
        active_targets.visual.tornado_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tornado_z_offset,
        &mut values.visual_speed.tornado_z_offset,
        window.visual.tornado_z_offset,
        window.visual_speed.tornado_z_offset,
        active_targets.visual.tornado_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.tornado_z_period,
        &mut values.visual_speed.tornado_z_period,
        window.visual.tornado_z_period,
        window.visual_speed.tornado_z_period,
        active_targets.visual.tornado_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.sawtooth,
        &mut values.visual_speed.sawtooth,
        window.visual.sawtooth,
        window.visual_speed.sawtooth,
        active_targets.visual.sawtooth,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.sawtooth_period,
        &mut values.visual_speed.sawtooth_period,
        window.visual.sawtooth_period,
        window.visual_speed.sawtooth_period,
        active_targets.visual.sawtooth_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.sawtooth_z,
        &mut values.visual_speed.sawtooth_z,
        window.visual.sawtooth_z,
        window.visual_speed.sawtooth_z,
        active_targets.visual.sawtooth_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.sawtooth_z_period,
        &mut values.visual_speed.sawtooth_z_period,
        window.visual.sawtooth_z_period,
        window.visual_speed.sawtooth_z_period,
        active_targets.visual.sawtooth_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.confusion_x,
        &mut values.visual_speed.confusion_x,
        window.visual.confusion_x,
        window.visual_speed.confusion_x,
        active_targets.visual.confusion_x,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.confusion_y,
        &mut values.visual_speed.confusion_y,
        window.visual.confusion_y,
        window.visual_speed.confusion_y,
        active_targets.visual.confusion_y,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.confusion_y_offset,
        &mut values.visual_speed.confusion_y_offset,
        window.visual.confusion_y_offset,
        window.visual_speed.confusion_y_offset,
        active_targets.visual.confusion_y_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_offset,
        &mut values.visual_speed.beat_offset,
        window.visual.beat_offset,
        window.visual_speed.beat_offset,
        active_targets.visual.beat_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_mult,
        &mut values.visual_speed.beat_mult,
        window.visual.beat_mult,
        window.visual_speed.beat_mult,
        active_targets.visual.beat_mult,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_y,
        &mut values.visual_speed.beat_y,
        window.visual.beat_y,
        window.visual_speed.beat_y,
        active_targets.visual.beat_y,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_y_offset,
        &mut values.visual_speed.beat_y_offset,
        window.visual.beat_y_offset,
        window.visual_speed.beat_y_offset,
        active_targets.visual.beat_y_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_y_mult,
        &mut values.visual_speed.beat_y_mult,
        window.visual.beat_y_mult,
        window.visual_speed.beat_y_mult,
        active_targets.visual.beat_y_mult,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_y_period,
        &mut values.visual_speed.beat_y_period,
        window.visual.beat_y_period,
        window.visual_speed.beat_y_period,
        active_targets.visual.beat_y_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_z,
        &mut values.visual_speed.beat_z,
        window.visual.beat_z,
        window.visual_speed.beat_z,
        active_targets.visual.beat_z,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_z_offset,
        &mut values.visual_speed.beat_z_offset,
        window.visual.beat_z_offset,
        window.visual_speed.beat_z_offset,
        active_targets.visual.beat_z_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_z_mult,
        &mut values.visual_speed.beat_z_mult,
        window.visual.beat_z_mult,
        window.visual_speed.beat_z_mult,
        active_targets.visual.beat_z_mult,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat_z_period,
        &mut values.visual_speed.beat_z_period,
        window.visual.beat_z_period,
        window.visual_speed.beat_z_period,
        active_targets.visual.beat_z_period,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.pulse_offset,
        &mut values.visual_speed.pulse_offset,
        window.visual.pulse_offset,
        window.visual_speed.pulse_offset,
        active_targets.visual.pulse_offset,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.beat,
        &mut values.visual_speed.beat,
        window.visual.beat,
        window.visual_speed.beat,
        active_targets.visual.beat,
        active_clear_all,
        persisted,
    );
    apply_active_visual_target(
        &mut values.visual.random_speed,
        &mut values.visual_speed.random_speed,
        window.visual.random_speed,
        window.visual_speed.random_speed,
        active_targets.visual.random_speed,
        active_clear_all,
        persisted,
    );
}

const fn apply_active_scroll_target(
    value: &mut Option<f32>,
    speed: &mut Option<f32>,
    incoming: Option<f32>,
    incoming_speed: Option<f32>,
    active_target: Option<f32>,
    active_clear_all: bool,
    persisted: bool,
) {
    if let Some(v) = incoming
        && persisted_target_allowed(persisted, active_clear_all, active_target)
    {
        *value = Some(v);
        *speed = incoming_speed;
    }
}

const fn apply_active_scroll_window(
    values: &mut ActiveAttackMaskValues,
    window: &AttackMaskWindow,
    active_targets: AttackActiveTargets,
    persisted: bool,
) {
    let active_clear_all = active_targets.clear_all;
    apply_active_scroll_target(
        &mut values.scroll.reverse,
        &mut values.scroll_approach_speed.reverse,
        window.scroll.reverse,
        window.scroll_approach_speed.reverse,
        active_targets.scroll.reverse,
        active_clear_all,
        persisted,
    );
    apply_active_scroll_target(
        &mut values.scroll.split,
        &mut values.scroll_approach_speed.split,
        window.scroll.split,
        window.scroll_approach_speed.split,
        active_targets.scroll.split,
        active_clear_all,
        persisted,
    );
    apply_active_scroll_target(
        &mut values.scroll.alternate,
        &mut values.scroll_approach_speed.alternate,
        window.scroll.alternate,
        window.scroll_approach_speed.alternate,
        active_targets.scroll.alternate,
        active_clear_all,
        persisted,
    );
    apply_active_scroll_target(
        &mut values.scroll.cross,
        &mut values.scroll_approach_speed.cross,
        window.scroll.cross,
        window.scroll_approach_speed.cross,
        active_targets.scroll.cross,
        active_clear_all,
        persisted,
    );
    apply_active_scroll_target(
        &mut values.scroll.centered,
        &mut values.scroll_approach_speed.centered,
        window.scroll.centered,
        window.scroll_approach_speed.centered,
        active_targets.scroll.centered,
        active_clear_all,
        persisted,
    );
}

#[inline(always)]
#[must_use]
pub const fn turn_option_bits(turn: GameplayTurnOption) -> u16 {
    match turn {
        GameplayTurnOption::None => 0,
        GameplayTurnOption::Mirror => 1 << 0,
        GameplayTurnOption::Left => 1 << 1,
        GameplayTurnOption::Right => 1 << 2,
        GameplayTurnOption::LRMirror => 1 << 3,
        GameplayTurnOption::UDMirror => 1 << 4,
        GameplayTurnOption::Shuffle => 1 << 5,
        GameplayTurnOption::Blender => 1 << 6,
        GameplayTurnOption::Random => 1 << 7,
    }
}

const ATTACK_KEY_STACK_BYTES: usize = 128;

enum BufferedAttackKey<'a> {
    Borrowed(&'a str),
    Heap(String),
}

impl BufferedAttackKey<'_> {
    #[inline(always)]
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(key) => key,
            Self::Heap(key) => key,
        }
    }
}

fn buffered_attack_token_key<'a>(
    token: &'a str,
    buffer: &'a mut [u8; ATTACK_KEY_STACK_BYTES],
) -> BufferedAttackKey<'a> {
    if token.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && token
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        // Already normalized names can be borrowed, including those larger
        // than the stack buffer. Preserve filtering for every other spelling.
        return BufferedAttackKey::Borrowed(token);
    }
    let mut len = 0usize;
    for byte in token.bytes().filter(u8::is_ascii_alphanumeric) {
        if len == 0 && byte.is_ascii_digit() {
            continue;
        }
        if len == buffer.len() {
            return BufferedAttackKey::Heap(attack_token_key(token));
        }
        buffer[len] = byte.to_ascii_lowercase();
        len += 1;
    }
    BufferedAttackKey::Borrowed(
        std::str::from_utf8(&buffer[..len]).expect("attack keys contain only ASCII bytes"),
    )
}

#[must_use]
pub fn attack_token_key(token: &str) -> String {
    let mut key = String::with_capacity(token.len());
    for ch in token.chars() {
        if ch.is_ascii_alphanumeric() {
            if key.is_empty() && ch.is_ascii_digit() {
                continue;
            }
            key.push(ch.to_ascii_lowercase());
        }
    }
    key
}

#[inline(always)]
#[must_use]
pub fn mod_column_suffix(key: &str, prefix: &str) -> Option<usize> {
    let suffix = key.strip_prefix(prefix)?;
    if suffix.is_empty() {
        return None;
    }
    let col = suffix.parse::<usize>().ok()?;
    // Column mods name a lane of the player's own field.
    col.checked_sub(1).filter(|&col| col < MAX_COLS_PER_PLAYER)
}

#[inline(always)]
fn parse_attack_scroll_override(token: &str) -> Option<ScrollSpeedSetting> {
    let trimmed = token.trim();
    let value = trimmed
        .strip_suffix('x')
        .or_else(|| trimmed.strip_suffix('X'))
        .and_then(|v| v.trim().parse::<f32>().ok());
    if let Some(v) = value.filter(|v| v.is_finite()) {
        return Some(ScrollSpeedSetting::XMod(v));
    }
    let kind = trimmed.as_bytes().first()?.to_ascii_lowercase();
    if !matches!(kind, b'c' | b'x' | b'm') {
        return None;
    }
    // An ASCII prefix ends on a UTF-8 boundary. Ordinary modifier names
    // need no floating-point parse or validation of the rest of the token.
    let value = trimmed[1..].trim().parse::<f32>().ok()?;
    if !value.is_finite() || (kind != b'x' && value <= 0.0) {
        return None;
    }
    match kind {
        b'c' => Some(ScrollSpeedSetting::CMod(value)),
        b'x' => Some(ScrollSpeedSetting::XMod(value)),
        b'm' => Some(ScrollSpeedSetting::MMod(value)),
        _ => None,
    }
}

#[inline(always)]
fn parse_attack_approach_prefix(token: &str) -> (f32, &str) {
    let token = token.trim();
    let Some(prefix) = token.split_ascii_whitespace().next() else {
        return (1.0, token);
    };
    if prefix.len() <= 1 || !prefix.starts_with('*') {
        return (1.0, token);
    }
    let Some(speed) = prefix[1..]
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
    else {
        return (1.0, token);
    };
    (speed.max(0.0), token[prefix.len()..].trim_start())
}

#[inline(always)]
fn attack_level(percent_value: Option<f32>) -> Option<f32> {
    let raw = percent_value.unwrap_or(100.0);
    raw.is_finite().then_some(raw / 100.0)
}

/// The number `strtof` reads from the start of `text` ("90%" reads 90), or
/// `None` when no number starts there.
fn float_prefix(text: &str) -> Option<f32> {
    text.parse::<f32>().ok().or_else(|| {
        (1..text.len())
            .rev()
            .find_map(|end| text.get(..end)?.parse::<f32>().ok())
    })
}

/// RageUtil's StringToFloat: a non-finite or missing number reads as zero.
fn itg_string_to_float(text: &str) -> f32 {
    float_prefix(text).filter(|value| value.is_finite()).unwrap_or(0.0)
}

/// One comma-separated mod, read as `PlayerOptions::FromOneModString` reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AttackModWords<'a> {
    approach_speed: f32,
    /// `None` leaves the default level of 100%.
    percent: Option<f32>,
    name: &'a str,
}

/// Every word may set the level ("no", or a number with or without '%') or
/// the approach speed ("*N"), in any order, the last of each winning. The
/// final word names the mod. A bare number such as "90 stealth" is a level,
/// not part of the name. Returns `None` for a mod that native rejects.
fn parse_attack_mod_words(token: &str) -> Option<AttackModWords<'_>> {
    let mut words = AttackModWords {
        approach_speed: 1.0,
        percent: None,
        name: "",
    };
    for word in token.split_ascii_whitespace() {
        words.name = word;
        if word.eq_ignore_ascii_case("no") {
            words.percent = Some(0.0);
        } else if word.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-') {
            let ms_at = word.len().saturating_sub(2);
            if word.get(ms_at..).is_some_and(|tail| tail.eq_ignore_ascii_case("ms")) {
                // Milliseconds become a level in seconds.
                words.percent = Some(itg_string_to_float(&word[..ms_at]) / 10.0);
            } else if word.ends_with('*') {
                // Native rejects "123*" (meant as "*123") and skips the mod.
                return None;
            } else {
                words.percent = Some(itg_string_to_float(word));
            }
        } else if let Some(speed) = word.strip_prefix('*')
            && let Some(speed) = float_prefix(speed)
        {
            words.approach_speed = if speed.is_finite() {
                speed.max(0.0)
            } else {
                1.0
            };
        }
    }
    (!words.name.is_empty()).then_some(words)
}

#[inline(always)]
const fn set_approached_mod(
    value: &mut Option<f32>,
    value_speed: &mut Option<f32>,
    target: Option<f32>,
    approach_speed: f32,
) {
    *value = target;
    if target.is_some() {
        *value_speed = Some(approach_speed.max(0.0));
    }
}

fn apply_runtime_mod(
    out: &mut ParsedAttackMods,
    key: &str,
    percent_value: Option<f32>,
    approach_speed: f32,
) {
    if let Some(col) = mod_column_suffix(key, "stealth") {
        set_approached_mod(
            &mut out.appearance.stealth_cols[col],
            &mut out.appearance_speed.stealth_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "dark") {
        set_approached_mod(
            &mut out.visibility.dark_cols[col],
            &mut out.visibility_speed.dark_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "bumpy") {
        set_approached_mod(
            &mut out.visual.bumpy_cols[col],
            &mut out.visual_speed.bumpy_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "tiny") {
        set_approached_mod(
            &mut out.visual.tiny_cols[col],
            &mut out.visual_speed.tiny_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "movex") {
        set_approached_mod(
            &mut out.visual.move_x_cols[col],
            &mut out.visual_speed.move_x_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "movey") {
        set_approached_mod(
            &mut out.visual.move_y_cols[col],
            &mut out.visual_speed.move_y_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "movez") {
        set_approached_mod(
            &mut out.visual.move_z_cols[col],
            &mut out.visual_speed.move_z_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "confusionoffset") {
        set_approached_mod(
            &mut out.visual.confusion_offset_cols[col],
            &mut out.visual_speed.confusion_offset_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "confusionxoffset") {
        set_approached_mod(
            &mut out.visual.confusion_x_offset_cols[col],
            &mut out.visual_speed.confusion_x_offset_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }
    if let Some(col) = mod_column_suffix(key, "confusionyoffset") {
        set_approached_mod(
            &mut out.visual.confusion_y_offset_cols[col],
            &mut out.visual_speed.confusion_y_offset_cols[col],
            attack_level(percent_value),
            approach_speed,
        );
        return;
    }

    if let Some(mode) = GameplayFailType::from_mod(key) {
        out.fail_type = Some(mode);
        return;
    }
    if key == "failsetting" {
        out.fail_type = attack_level(percent_value).and_then(GameplayFailType::from_value);
        return;
    }
    match key {
        "wide" => out.insert_mask |= INSERT_MASK_BIT_WIDE,
        "big" => out.insert_mask |= INSERT_MASK_BIT_BIG,
        "quick" => out.insert_mask |= INSERT_MASK_BIT_QUICK,
        "bmrize" => out.insert_mask |= INSERT_MASK_BIT_BMRIZE,
        "skippy" => out.insert_mask |= INSERT_MASK_BIT_SKIPPY,
        "echo" => out.insert_mask |= INSERT_MASK_BIT_ECHO,
        "stomp" => out.insert_mask |= INSERT_MASK_BIT_STOMP,
        "mines" => out.insert_mask |= INSERT_MASK_BIT_MINES,
        "little" => out.remove_mask |= REMOVE_MASK_BIT_LITTLE,
        "nomines" => out.remove_mask |= REMOVE_MASK_BIT_NO_MINES,
        "noholds" => out.remove_mask |= REMOVE_MASK_BIT_NO_HOLDS,
        "nojumps" => out.remove_mask |= REMOVE_MASK_BIT_NO_JUMPS,
        "nohands" => out.remove_mask |= REMOVE_MASK_BIT_NO_HANDS,
        "noquads" => out.remove_mask |= REMOVE_MASK_BIT_NO_QUADS,
        "nolifts" => out.remove_mask |= REMOVE_MASK_BIT_NO_LIFTS,
        "nofakes" => out.remove_mask |= REMOVE_MASK_BIT_NO_FAKES,
        "planted" => out.holds_mask |= HOLDS_MASK_BIT_PLANTED,
        "floored" => out.holds_mask |= HOLDS_MASK_BIT_FLOORED,
        "twister" => out.holds_mask |= HOLDS_MASK_BIT_TWISTER,
        "norolls" => out.holds_mask |= HOLDS_MASK_BIT_NO_ROLLS,
        "holdrolls" | "holdstorolls" => out.holds_mask |= HOLDS_MASK_BIT_HOLDS_TO_ROLLS,
        "mirror" => out.turn_option = GameplayTurnOption::Mirror,
        "left" => out.turn_option = GameplayTurnOption::Left,
        "right" => out.turn_option = GameplayTurnOption::Right,
        "lrmirror" => out.turn_option = GameplayTurnOption::LRMirror,
        "udmirror" => out.turn_option = GameplayTurnOption::UDMirror,
        "shuffle" => out.turn_option = GameplayTurnOption::Shuffle,
        "supershuffle" | "blender" => out.turn_option = GameplayTurnOption::Blender,
        "hypershuffle" => out.turn_option = GameplayTurnOption::Random,
        "reverse" => set_approached_mod(
            &mut out.scroll.reverse,
            &mut out.scroll_approach_speed.reverse,
            attack_level(percent_value),
            approach_speed,
        ),
        "split" => set_approached_mod(
            &mut out.scroll.split,
            &mut out.scroll_approach_speed.split,
            attack_level(percent_value),
            approach_speed,
        ),
        "alternate" => set_approached_mod(
            &mut out.scroll.alternate,
            &mut out.scroll_approach_speed.alternate,
            attack_level(percent_value),
            approach_speed,
        ),
        "cross" => set_approached_mod(
            &mut out.scroll.cross,
            &mut out.scroll_approach_speed.cross,
            attack_level(percent_value),
            approach_speed,
        ),
        "centered" => set_approached_mod(
            &mut out.scroll.centered,
            &mut out.scroll_approach_speed.centered,
            attack_level(percent_value),
            approach_speed,
        ),
        "boost" => set_approached_mod(
            &mut out.accel.boost,
            &mut out.accel_speed.boost,
            attack_level(percent_value),
            approach_speed,
        ),
        "brake" => set_approached_mod(
            &mut out.accel.brake,
            &mut out.accel_speed.brake,
            attack_level(percent_value),
            approach_speed,
        ),
        "wave" => set_approached_mod(
            &mut out.accel.wave,
            &mut out.accel_speed.wave,
            attack_level(percent_value),
            approach_speed,
        ),
        "waveperiod" => set_approached_mod(
            &mut out.accel.wave_period,
            &mut out.accel_speed.wave_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "expand" => set_approached_mod(
            &mut out.accel.expand,
            &mut out.accel_speed.expand,
            attack_level(percent_value),
            approach_speed,
        ),
        "noattack" | "noattacks" => set_approached_mod(
            &mut out.attack_flags.no_attack,
            &mut out.attack_flag_speed.no_attack,
            attack_level(percent_value),
            approach_speed,
        ),
        "randattack" | "randomattacks" => set_approached_mod(
            &mut out.attack_flags.rand_attack,
            &mut out.attack_flag_speed.rand_attack,
            attack_level(percent_value),
            approach_speed,
        ),
        "expandperiod" => set_approached_mod(
            &mut out.accel.expand_period,
            &mut out.accel_speed.expand_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "boomerang" => set_approached_mod(
            &mut out.accel.boomerang,
            &mut out.accel_speed.boomerang,
            attack_level(percent_value),
            approach_speed,
        ),
        "modtimergame" => out.visual.mod_timer_type = Some(ModTimerType::Game),
        "modtimerbeat" => out.visual.mod_timer_type = Some(ModTimerType::Beat),
        "modtimersong" => out.visual.mod_timer_type = Some(ModTimerType::Song),
        "modtimerdefault" => out.visual.mod_timer_type = Some(ModTimerType::Default),
        "modtimersetting" => {
            out.visual.mod_timer_type =
                attack_level(percent_value).and_then(ModTimerType::from_value)
        }
        "dizzyholds" => {
            out.visual.dizzy_holds = attack_level(percent_value).map(|level| level > 0.5)
        }
        "zbuffer" => out.visual.z_buffer = attack_level(percent_value).map(|level| level > 0.5),
        "cosecant" => out.visual.cosecant = attack_level(percent_value).map(|level| level > 0.5),
        "drunk" => set_approached_mod(
            &mut out.visual.drunk,
            &mut out.visual_speed.drunk,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkperiod" => set_approached_mod(
            &mut out.visual.drunk_period,
            &mut out.visual_speed.drunk_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkspeed" => set_approached_mod(
            &mut out.visual.drunk_speed,
            &mut out.visual_speed.drunk_speed,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkoffset" => set_approached_mod(
            &mut out.visual.drunk_offset,
            &mut out.visual_speed.drunk_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "dizzy" => set_approached_mod(
            &mut out.visual.dizzy,
            &mut out.visual_speed.dizzy,
            attack_level(percent_value),
            approach_speed,
        ),
        "twirl" => set_approached_mod(
            &mut out.visual.twirl,
            &mut out.visual_speed.twirl,
            attack_level(percent_value),
            approach_speed,
        ),
        "roll" => set_approached_mod(
            &mut out.visual.roll,
            &mut out.visual_speed.roll,
            attack_level(percent_value),
            approach_speed,
        ),
        "parabolax" => set_approached_mod(
            &mut out.visual.parabola_x,
            &mut out.visual_speed.parabola_x,
            attack_level(percent_value),
            approach_speed,
        ),
        "attenuatex" => set_approached_mod(
            &mut out.visual.attenuate_x,
            &mut out.visual_speed.attenuate_x,
            attack_level(percent_value),
            approach_speed,
        ),
        "parabolay" => set_approached_mod(
            &mut out.visual.parabola_y,
            &mut out.visual_speed.parabola_y,
            attack_level(percent_value),
            approach_speed,
        ),
        "attenuatey" => set_approached_mod(
            &mut out.visual.attenuate_y,
            &mut out.visual_speed.attenuate_y,
            attack_level(percent_value),
            approach_speed,
        ),
        "modtimermult" => set_approached_mod(
            &mut out.visual.mod_timer_mult,
            &mut out.visual_speed.mod_timer_mult,
            attack_level(percent_value),
            approach_speed,
        ),
        "modtimeroffset" => set_approached_mod(
            &mut out.visual.mod_timer_offset,
            &mut out.visual_speed.mod_timer_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "bumpyx" => set_approached_mod(
            &mut out.visual.bumpy_x,
            &mut out.visual_speed.bumpy_x,
            attack_level(percent_value),
            approach_speed,
        ),
        "bumpyxoffset" => set_approached_mod(
            &mut out.visual.bumpy_x_offset,
            &mut out.visual_speed.bumpy_x_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "bumpyxperiod" => set_approached_mod(
            &mut out.visual.bumpy_x_period,
            &mut out.visual_speed.bumpy_x_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "tanbumpy" => set_approached_mod(
            &mut out.visual.tan_bumpy,
            &mut out.visual_speed.tan_bumpy,
            attack_level(percent_value),
            approach_speed,
        ),
        "tanbumpyoffset" => set_approached_mod(
            &mut out.visual.tan_bumpy_offset,
            &mut out.visual_speed.tan_bumpy_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "tanbumpyperiod" => set_approached_mod(
            &mut out.visual.tan_bumpy_period,
            &mut out.visual_speed.tan_bumpy_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "tanbumpyx" => set_approached_mod(
            &mut out.visual.tan_bumpy_x,
            &mut out.visual_speed.tan_bumpy_x,
            attack_level(percent_value),
            approach_speed,
        ),
        "tanbumpyxoffset" => set_approached_mod(
            &mut out.visual.tan_bumpy_x_offset,
            &mut out.visual_speed.tan_bumpy_x_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "tanbumpyxperiod" => set_approached_mod(
            &mut out.visual.tan_bumpy_x_period,
            &mut out.visual_speed.tan_bumpy_x_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkz" => set_approached_mod(
            &mut out.visual.drunk_z,
            &mut out.visual_speed.drunk_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkzoffset" => set_approached_mod(
            &mut out.visual.drunk_z_offset,
            &mut out.visual_speed.drunk_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkzspeed" => set_approached_mod(
            &mut out.visual.drunk_z_speed,
            &mut out.visual_speed.drunk_z_speed,
            attack_level(percent_value),
            approach_speed,
        ),
        "drunkzperiod" => set_approached_mod(
            &mut out.visual.drunk_z_period,
            &mut out.visual_speed.drunk_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunk" => set_approached_mod(
            &mut out.visual.tan_drunk,
            &mut out.visual_speed.tan_drunk,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkoffset" => set_approached_mod(
            &mut out.visual.tan_drunk_offset,
            &mut out.visual_speed.tan_drunk_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkspeed" => set_approached_mod(
            &mut out.visual.tan_drunk_speed,
            &mut out.visual_speed.tan_drunk_speed,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkperiod" => set_approached_mod(
            &mut out.visual.tan_drunk_period,
            &mut out.visual_speed.tan_drunk_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkz" => set_approached_mod(
            &mut out.visual.tan_drunk_z,
            &mut out.visual_speed.tan_drunk_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkzoffset" => set_approached_mod(
            &mut out.visual.tan_drunk_z_offset,
            &mut out.visual_speed.tan_drunk_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkzspeed" => set_approached_mod(
            &mut out.visual.tan_drunk_z_speed,
            &mut out.visual_speed.tan_drunk_z_speed,
            attack_level(percent_value),
            approach_speed,
        ),
        "tandrunkzperiod" => set_approached_mod(
            &mut out.visual.tan_drunk_z_period,
            &mut out.visual_speed.tan_drunk_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "drawsize" => set_approached_mod(
            &mut out.visual.draw_size,
            &mut out.visual_speed.draw_size,
            attack_level(percent_value),
            approach_speed,
        ),
        "drawsizeback" => set_approached_mod(
            &mut out.visual.draw_size_back,
            &mut out.visual_speed.draw_size_back,
            attack_level(percent_value),
            approach_speed,
        ),
        "square" => set_approached_mod(
            &mut out.visual.square,
            &mut out.visual_speed.square,
            attack_level(percent_value),
            approach_speed,
        ),
        "digital" => set_approached_mod(
            &mut out.visual.digital,
            &mut out.visual_speed.digital,
            attack_level(percent_value),
            approach_speed,
        ),
        "squareoffset" => set_approached_mod(
            &mut out.visual.square_offset,
            &mut out.visual_speed.square_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitalsteps" => set_approached_mod(
            &mut out.visual.digital_steps,
            &mut out.visual_speed.digital_steps,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitaloffset" => set_approached_mod(
            &mut out.visual.digital_offset,
            &mut out.visual_speed.digital_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "squareperiod" => set_approached_mod(
            &mut out.visual.square_period,
            &mut out.visual_speed.square_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitalperiod" => set_approached_mod(
            &mut out.visual.digital_period,
            &mut out.visual_speed.digital_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "squarez" => set_approached_mod(
            &mut out.visual.square_z,
            &mut out.visual_speed.square_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "zigzag" => set_approached_mod(
            &mut out.visual.zigzag,
            &mut out.visual_speed.zigzag,
            attack_level(percent_value),
            approach_speed,
        ),
        "zigzagz" => set_approached_mod(
            &mut out.visual.zigzag_z,
            &mut out.visual_speed.zigzag_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "squarezoffset" => set_approached_mod(
            &mut out.visual.square_z_offset,
            &mut out.visual_speed.square_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "zigzagoffset" => set_approached_mod(
            &mut out.visual.zigzag_offset,
            &mut out.visual_speed.zigzag_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "zigzagzoffset" => set_approached_mod(
            &mut out.visual.zigzag_z_offset,
            &mut out.visual_speed.zigzag_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "squarezperiod" => set_approached_mod(
            &mut out.visual.square_z_period,
            &mut out.visual_speed.square_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "zigzagperiod" => set_approached_mod(
            &mut out.visual.zigzag_period,
            &mut out.visual_speed.zigzag_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "zigzagzperiod" => set_approached_mod(
            &mut out.visual.zigzag_z_period,
            &mut out.visual_speed.zigzag_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "xmode" => set_approached_mod(
            &mut out.visual.xmode,
            &mut out.visual_speed.xmode,
            attack_level(percent_value),
            approach_speed,
        ),
        "bounce" => set_approached_mod(
            &mut out.visual.bounce,
            &mut out.visual_speed.bounce,
            attack_level(percent_value),
            approach_speed,
        ),
        "bounceperiod" => set_approached_mod(
            &mut out.visual.bounce_period,
            &mut out.visual_speed.bounce_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "bounceoffset" => set_approached_mod(
            &mut out.visual.bounce_offset,
            &mut out.visual_speed.bounce_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "tornadoperiod" => set_approached_mod(
            &mut out.visual.tornado_period,
            &mut out.visual_speed.tornado_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "tornadooffset" => set_approached_mod(
            &mut out.visual.tornado_offset,
            &mut out.visual_speed.tornado_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "parabolaz" => set_approached_mod(
            &mut out.visual.parabola_z,
            &mut out.visual_speed.parabola_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "attenuatez" => set_approached_mod(
            &mut out.visual.attenuate_z,
            &mut out.visual_speed.attenuate_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "confusion" => set_approached_mod(
            &mut out.visual.confusion,
            &mut out.visual_speed.confusion,
            attack_level(percent_value),
            approach_speed,
        ),
        "confusionoffset" => set_approached_mod(
            &mut out.visual.confusion_offset,
            &mut out.visual_speed.confusion_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "confusionxoffset" => set_approached_mod(
            &mut out.visual.confusion_x_offset,
            &mut out.visual_speed.confusion_x_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "flip" => set_approached_mod(
            &mut out.visual.flip,
            &mut out.visual_speed.flip,
            attack_level(percent_value),
            approach_speed,
        ),
        "invert" => set_approached_mod(
            &mut out.visual.invert,
            &mut out.visual_speed.invert,
            attack_level(percent_value),
            approach_speed,
        ),
        "tornado" => set_approached_mod(
            &mut out.visual.tornado,
            &mut out.visual_speed.tornado,
            attack_level(percent_value),
            approach_speed,
        ),
        "tipsy" => set_approached_mod(
            &mut out.visual.tipsy,
            &mut out.visual_speed.tipsy,
            attack_level(percent_value),
            approach_speed,
        ),
        "tipsyspeed" => set_approached_mod(
            &mut out.visual.tipsy_speed,
            &mut out.visual_speed.tipsy_speed,
            attack_level(percent_value),
            approach_speed,
        ),
        "tipsyoffset" => set_approached_mod(
            &mut out.visual.tipsy_offset,
            &mut out.visual_speed.tipsy_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "bumpy" => set_approached_mod(
            &mut out.visual.bumpy,
            &mut out.visual_speed.bumpy,
            attack_level(percent_value),
            approach_speed,
        ),
        "bumpyoffset" => set_approached_mod(
            &mut out.visual.bumpy_offset,
            &mut out.visual_speed.bumpy_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "bumpyperiod" => set_approached_mod(
            &mut out.visual.bumpy_period,
            &mut out.visual_speed.bumpy_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "pulseinner" => set_approached_mod(
            &mut out.visual.pulse_inner,
            &mut out.visual_speed.pulse_inner,
            attack_level(percent_value),
            approach_speed,
        ),
        "pulseouter" => set_approached_mod(
            &mut out.visual.pulse_outer,
            &mut out.visual_speed.pulse_outer,
            attack_level(percent_value),
            approach_speed,
        ),
        "pulseperiod" => set_approached_mod(
            &mut out.visual.pulse_period,
            &mut out.visual_speed.pulse_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatperiod" => set_approached_mod(
            &mut out.visual.beat_period,
            &mut out.visual_speed.beat_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "shrinklinear" => set_approached_mod(
            &mut out.visual.shrink_linear,
            &mut out.visual_speed.shrink_linear,
            attack_level(percent_value),
            approach_speed,
        ),
        "shrinkmult" => set_approached_mod(
            &mut out.visual.shrink_mult,
            &mut out.visual_speed.shrink_mult,
            attack_level(percent_value),
            approach_speed,
        ),
        "bouncez" => set_approached_mod(
            &mut out.visual.bounce_z,
            &mut out.visual_speed.bounce_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "bouncezoffset" => set_approached_mod(
            &mut out.visual.bounce_z_offset,
            &mut out.visual_speed.bounce_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "bouncezperiod" => set_approached_mod(
            &mut out.visual.bounce_z_period,
            &mut out.visual_speed.bounce_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitalz" => set_approached_mod(
            &mut out.visual.digital_z,
            &mut out.visual_speed.digital_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitalzoffset" => set_approached_mod(
            &mut out.visual.digital_z_offset,
            &mut out.visual_speed.digital_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitalzperiod" => set_approached_mod(
            &mut out.visual.digital_z_period,
            &mut out.visual_speed.digital_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "digitalzsteps" => set_approached_mod(
            &mut out.visual.digital_z_steps,
            &mut out.visual_speed.digital_z_steps,
            attack_level(percent_value),
            approach_speed,
        ),
        "tornadoz" => set_approached_mod(
            &mut out.visual.tornado_z,
            &mut out.visual_speed.tornado_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "tornadozoffset" => set_approached_mod(
            &mut out.visual.tornado_z_offset,
            &mut out.visual_speed.tornado_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "tornadozperiod" => set_approached_mod(
            &mut out.visual.tornado_z_period,
            &mut out.visual_speed.tornado_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "sawtooth" => set_approached_mod(
            &mut out.visual.sawtooth,
            &mut out.visual_speed.sawtooth,
            attack_level(percent_value),
            approach_speed,
        ),
        "sawtoothperiod" => set_approached_mod(
            &mut out.visual.sawtooth_period,
            &mut out.visual_speed.sawtooth_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "sawtoothz" => set_approached_mod(
            &mut out.visual.sawtooth_z,
            &mut out.visual_speed.sawtooth_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "sawtoothzperiod" => set_approached_mod(
            &mut out.visual.sawtooth_z_period,
            &mut out.visual_speed.sawtooth_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "confusionx" => set_approached_mod(
            &mut out.visual.confusion_x,
            &mut out.visual_speed.confusion_x,
            attack_level(percent_value),
            approach_speed,
        ),
        "confusiony" => set_approached_mod(
            &mut out.visual.confusion_y,
            &mut out.visual_speed.confusion_y,
            attack_level(percent_value),
            approach_speed,
        ),
        "confusionyoffset" => set_approached_mod(
            &mut out.visual.confusion_y_offset,
            &mut out.visual_speed.confusion_y_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatoffset" => set_approached_mod(
            &mut out.visual.beat_offset,
            &mut out.visual_speed.beat_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatmult" => set_approached_mod(
            &mut out.visual.beat_mult,
            &mut out.visual_speed.beat_mult,
            attack_level(percent_value),
            approach_speed,
        ),
        "beaty" => set_approached_mod(
            &mut out.visual.beat_y,
            &mut out.visual_speed.beat_y,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatyoffset" => set_approached_mod(
            &mut out.visual.beat_y_offset,
            &mut out.visual_speed.beat_y_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatymult" => set_approached_mod(
            &mut out.visual.beat_y_mult,
            &mut out.visual_speed.beat_y_mult,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatyperiod" => set_approached_mod(
            &mut out.visual.beat_y_period,
            &mut out.visual_speed.beat_y_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatz" => set_approached_mod(
            &mut out.visual.beat_z,
            &mut out.visual_speed.beat_z,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatzoffset" => set_approached_mod(
            &mut out.visual.beat_z_offset,
            &mut out.visual_speed.beat_z_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatzmult" => set_approached_mod(
            &mut out.visual.beat_z_mult,
            &mut out.visual_speed.beat_z_mult,
            attack_level(percent_value),
            approach_speed,
        ),
        "beatzperiod" => set_approached_mod(
            &mut out.visual.beat_z_period,
            &mut out.visual_speed.beat_z_period,
            attack_level(percent_value),
            approach_speed,
        ),
        "pulseoffset" => set_approached_mod(
            &mut out.visual.pulse_offset,
            &mut out.visual_speed.pulse_offset,
            attack_level(percent_value),
            approach_speed,
        ),
        "beat" => set_approached_mod(
            &mut out.visual.beat,
            &mut out.visual_speed.beat,
            attack_level(percent_value),
            approach_speed,
        ),
        "randomspeed" => set_approached_mod(
            &mut out.visual.random_speed,
            &mut out.visual_speed.random_speed,
            attack_level(percent_value),
            approach_speed,
        ),
        "tiny" => set_approached_mod(
            &mut out.visual.tiny,
            &mut out.visual_speed.tiny,
            attack_level(percent_value),
            approach_speed,
        ),
        "mini" => {
            let mini = percent_value.unwrap_or(100.0);
            if mini.is_finite() {
                out.mini_percent = Some(mini);
                out.mini_speed = Some(approach_speed.max(0.0));
            }
        }
        "stealthtype" => {
            out.appearance.stealth_type = attack_level(percent_value).map(|level| level > 0.5);
        }
        "stealthpastreceptors" => {
            out.appearance.stealth_past_receptors =
                attack_level(percent_value).map(|level| level > 0.5);
        }
        "hidden" => {
            out.appearance.hidden = attack_level(percent_value);
            out.appearance_speed.hidden = Some(approach_speed);
        }
        "hiddenoffset" => {
            out.appearance.hidden_offset = attack_level(percent_value);
            out.appearance_speed.hidden_offset = Some(approach_speed);
        }
        "sudden" => {
            out.appearance.sudden = attack_level(percent_value);
            out.appearance_speed.sudden = Some(approach_speed);
        }
        "suddenoffset" => {
            out.appearance.sudden_offset = attack_level(percent_value);
            out.appearance_speed.sudden_offset = Some(approach_speed);
        }
        "stealth" => {
            out.appearance.stealth = attack_level(percent_value);
            out.appearance_speed.stealth = Some(approach_speed);
        }
        "blink" => {
            out.appearance.blink = attack_level(percent_value);
            out.appearance_speed.blink = Some(approach_speed);
        }
        "rvanish" | "randomvanish" | "reversevanish" => {
            out.appearance.random_vanish = attack_level(percent_value);
            out.appearance_speed.random_vanish = Some(approach_speed);
        }
        "dark" => set_approached_mod(
            &mut out.visibility.dark,
            &mut out.visibility_speed.dark,
            attack_level(percent_value),
            approach_speed,
        ),
        "blind" => set_approached_mod(
            &mut out.visibility.blind,
            &mut out.visibility_speed.blind,
            attack_level(percent_value),
            approach_speed,
        ),
        "cover" => set_approached_mod(
            &mut out.visibility.cover,
            &mut out.visibility_speed.cover,
            attack_level(percent_value),
            approach_speed,
        ),
        "tilt" => set_approached_mod(
            &mut out.perspective.tilt,
            &mut out.perspective_speed.tilt,
            attack_level(percent_value),
            approach_speed,
        ),
        "skew" => set_approached_mod(
            &mut out.perspective.skew,
            &mut out.perspective_speed.skew,
            attack_level(percent_value),
            approach_speed,
        ),
        "overhead" | "incoming" | "space" | "hallway" | "distant" => {
            let level = attack_level(percent_value).unwrap_or(1.0);
            let (tilt, skew) = match key {
                "overhead" => (0.0, 0.0),
                "incoming" => (-level, level),
                "space" => (level, level),
                "hallway" => (-level, 0.0),
                _ => (level, 0.0),
            };
            set_approached_mod(
                &mut out.perspective.tilt,
                &mut out.perspective_speed.tilt,
                Some(tilt),
                approach_speed,
            );
            set_approached_mod(
                &mut out.perspective.skew,
                &mut out.perspective_speed.skew,
                Some(skew),
                approach_speed,
            );
        }
        _ => {}
    }
}

#[must_use]
pub fn parse_attack_mods(mods: &str) -> ParsedAttackMods {
    let mut out = ParsedAttackMods::default();
    let mut key_buffer = [0u8; ATTACK_KEY_STACK_BYTES];
    for token in mods.split(',') {
        let Some(AttackModWords {
            approach_speed,
            percent: percent_value,
            name,
        }) = parse_attack_mod_words(token)
        else {
            continue;
        };
        if let Some(scroll_speed) = parse_attack_scroll_override(name) {
            out.scroll_speed = Some(scroll_speed);
            continue;
        }
        let key = buffered_attack_token_key(name, &mut key_buffer);
        let key = key.as_str();
        if key.is_empty() {
            continue;
        }
        match key {
            "clearall" => {
                out = ParsedAttackMods {
                    clear_all: true,
                    fail_type: Some(GameplayFailType::Immediate),
                    ..ParsedAttackMods::default()
                };
            }
            _ => apply_runtime_mod(&mut out, key, percent_value, approach_speed),
        }
    }
    out
}

#[inline(always)]
fn parse_song_lua_mod_amount(word: &str) -> Option<f32> {
    let word = word.trim();
    if word.eq_ignore_ascii_case("no") {
        return Some(0.0);
    }
    if let Some(value) = word.strip_suffix('%') {
        return value.trim().parse::<f32>().ok();
    }
    word.parse::<f32>().ok()
}

fn song_lua_runtime_attack_key<'a, const BUFFERED: bool>(
    token: &'a str,
    buffer: &'a mut [u8; ATTACK_KEY_STACK_BYTES],
) -> BufferedAttackKey<'a> {
    if BUFFERED {
        buffered_attack_token_key(token, buffer)
    } else {
        BufferedAttackKey::Heap(attack_token_key(token))
    }
}

#[must_use]
pub fn parse_song_lua_runtime_mods(mods: &str) -> ParsedAttackMods {
    parse_song_lua_runtime_mods_core::<true>(mods)
}

fn parse_song_lua_runtime_mods_core<const BUFFERED: bool>(mods: &str) -> ParsedAttackMods {
    let mut out = ParsedAttackMods::default();
    let mut key_buffer = [0u8; ATTACK_KEY_STACK_BYTES];
    for token in mods.split(',') {
        let mut parts = token.trim().split_ascii_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let Some(second) = parts.next() else {
            if let Some(scroll_speed) = parse_attack_scroll_override(first) {
                out.scroll_speed = Some(scroll_speed);
                continue;
            }
            let key = song_lua_runtime_attack_key::<BUFFERED>(first, &mut key_buffer);
            let key = key.as_str();
            if key.is_empty() {
                continue;
            }
            if key == "clearall" {
                out = ParsedAttackMods {
                    clear_all: true,
                    fail_type: Some(GameplayFailType::Immediate),
                    ..ParsedAttackMods::default()
                };
                continue;
            }
            apply_runtime_mod(&mut out, key, Some(100.0), 1.0);
            continue;
        };

        if first.starts_with('*') {
            let approach_speed = parse_attack_approach_prefix(first).0;
            let Some(third) = parts.next() else {
                if let Some(scroll_speed) = parse_attack_scroll_override(second) {
                    out.scroll_speed = Some(scroll_speed);
                    continue;
                }
                let key = song_lua_runtime_attack_key::<BUFFERED>(second, &mut key_buffer);
                let key = key.as_str();
                if !key.is_empty() {
                    apply_runtime_mod(&mut out, key, Some(100.0), approach_speed);
                }
                continue;
            };
            let key = song_lua_runtime_attack_key::<BUFFERED>(third, &mut key_buffer);
            let key = key.as_str();
            if key.is_empty() {
                continue;
            }
            let amount = parse_song_lua_mod_amount(second).unwrap_or(0.0);
            apply_runtime_mod(&mut out, key, Some(amount), approach_speed);
            continue;
        }

        let key = song_lua_runtime_attack_key::<BUFFERED>(second, &mut key_buffer);
        let key = key.as_str();
        if key.is_empty() {
            continue;
        }
        let amount = parse_song_lua_mod_amount(first).unwrap_or(0.0);
        apply_runtime_mod(&mut out, key, Some(amount), 1.0);
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollEffects {
    pub reverse: f32,
    pub split: f32,
    pub alternate: f32,
    pub cross: f32,
    pub centered: f32,
}

impl ScrollEffects {
    #[inline(always)]
    #[must_use]
    pub fn from_flags(
        reverse: bool,
        split: bool,
        alternate: bool,
        cross: bool,
        centered: bool,
    ) -> Self {
        Self {
            reverse: f32::from(reverse),
            split: f32::from(split),
            alternate: f32::from(alternate),
            cross: f32::from(cross),
            centered: f32::from(centered),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn reverse_percent_for_column(self, local_col: usize, num_cols: usize) -> f32 {
        scroll_reverse_percent_for_column(
            ScrollReverseOptions {
                reverse: self.reverse,
                split: self.split,
                alternate: self.alternate,
                cross: self.cross,
            },
            local_col,
            num_cols,
        )
    }

    #[inline(always)]
    #[must_use]
    pub fn reverse_scale_for_column(self, local_col: usize, num_cols: usize) -> f32 {
        scroll_reverse_scale_for_column(
            ScrollReverseOptions {
                reverse: self.reverse,
                split: self.split,
                alternate: self.alternate,
                cross: self.cross,
            },
            local_col,
            num_cols,
        )
    }
}

pub fn approach_scroll_overrides_to_target(
    current: &mut ScrollOverrides,
    target: ScrollOverrides,
    speed: ScrollOverrides,
    base: ScrollEffects,
    delta_time: f32,
) {
    approach_attack_value(
        &mut current.reverse,
        target.reverse,
        base.reverse,
        speed.reverse,
        delta_time,
        1.0,
    );
    approach_attack_value(
        &mut current.split,
        target.split,
        base.split,
        speed.split,
        delta_time,
        1.0,
    );
    approach_attack_value(
        &mut current.alternate,
        target.alternate,
        base.alternate,
        speed.alternate,
        delta_time,
        1.0,
    );
    approach_attack_value(
        &mut current.cross,
        target.cross,
        base.cross,
        speed.cross,
        delta_time,
        1.0,
    );
    approach_attack_value(
        &mut current.centered,
        target.centered,
        base.centered,
        speed.centered,
        delta_time,
        1.0,
    );
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerspectiveEffects {
    pub tilt: f32,
    pub skew: f32,
}

#[inline(always)]
#[must_use]
pub fn merge_attack_value(base: f32, attack: Option<f32>) -> f32 {
    attack.filter(|v| v.is_finite()).unwrap_or(base)
}

#[inline(always)]
#[must_use]
pub fn merge_attack_accel_effects(base: AccelEffects, attack: AccelOverrides) -> AccelEffects {
    AccelEffects {
        boost: merge_attack_value(base.boost, attack.boost),
        brake: merge_attack_value(base.brake, attack.brake),
        wave: merge_attack_value(base.wave, attack.wave),
        wave_period: merge_attack_value(base.wave_period, attack.wave_period),
        expand: merge_attack_value(base.expand, attack.expand),
        expand_period: merge_attack_value(base.expand_period, attack.expand_period),
        boomerang: merge_attack_value(base.boomerang, attack.boomerang),
    }
}

#[must_use]
pub fn merge_attack_visual_effects(base: VisualEffects, attack: VisualOverrides) -> VisualEffects {
    let mut confusion_offset_cols = base.confusion_offset_cols;
    let mut confusion_x_offset_cols = base.confusion_x_offset_cols;
    let mut confusion_y_offset_cols = base.confusion_y_offset_cols;
    let mut bumpy_cols = base.bumpy_cols;
    let mut tiny_cols = base.tiny_cols;
    let mut move_x_cols = base.move_x_cols;
    let mut move_y_cols = base.move_y_cols;
    let mut move_z_cols = base.move_z_cols;
    for i in 0..MAX_COLS {
        if let Some(v) = attack.confusion_offset_cols[i].filter(|v| v.is_finite()) {
            confusion_offset_cols[i] = v;
        }
        if let Some(v) = attack.confusion_x_offset_cols[i].filter(|v| v.is_finite()) {
            confusion_x_offset_cols[i] = v;
        }
        if let Some(v) = attack.confusion_y_offset_cols[i].filter(|v| v.is_finite()) {
            confusion_y_offset_cols[i] = v;
        }
        if let Some(v) = attack.bumpy_cols[i].filter(|v| v.is_finite()) {
            bumpy_cols[i] = v;
        }
        if let Some(v) = attack.tiny_cols[i].filter(|v| v.is_finite()) {
            tiny_cols[i] = v;
        }
        if let Some(v) = attack.move_x_cols[i].filter(|v| v.is_finite()) {
            move_x_cols[i] = v;
        }
        if let Some(v) = attack.move_y_cols[i].filter(|v| v.is_finite()) {
            move_y_cols[i] = v;
        }
        if let Some(v) = attack.move_z_cols[i].filter(|v| v.is_finite()) {
            move_z_cols[i] = v;
        }
    }
    VisualEffects {
        mod_timer_type: attack.mod_timer_type.unwrap_or(base.mod_timer_type),
        dizzy_holds: attack.dizzy_holds.unwrap_or(base.dizzy_holds),
        z_buffer: attack.z_buffer.unwrap_or(base.z_buffer),
        cosecant: attack.cosecant.unwrap_or(base.cosecant),
        drunk: merge_attack_value(base.drunk, attack.drunk),
        drunk_period: merge_attack_value(base.drunk_period, attack.drunk_period),
        drunk_speed: merge_attack_value(base.drunk_speed, attack.drunk_speed),
        drunk_offset: merge_attack_value(base.drunk_offset, attack.drunk_offset),
        dizzy: merge_attack_value(base.dizzy, attack.dizzy),
        twirl: merge_attack_value(base.twirl, attack.twirl),
        roll: merge_attack_value(base.roll, attack.roll),
        parabola_x: merge_attack_value(base.parabola_x, attack.parabola_x),
        attenuate_x: merge_attack_value(base.attenuate_x, attack.attenuate_x),
        parabola_y: merge_attack_value(base.parabola_y, attack.parabola_y),
        attenuate_y: merge_attack_value(base.attenuate_y, attack.attenuate_y),
        mod_timer_mult: merge_attack_value(base.mod_timer_mult, attack.mod_timer_mult),
        mod_timer_offset: merge_attack_value(base.mod_timer_offset, attack.mod_timer_offset),
        bumpy_x: merge_attack_value(base.bumpy_x, attack.bumpy_x),
        bumpy_x_offset: merge_attack_value(base.bumpy_x_offset, attack.bumpy_x_offset),
        bumpy_x_period: merge_attack_value(base.bumpy_x_period, attack.bumpy_x_period),
        tan_bumpy: merge_attack_value(base.tan_bumpy, attack.tan_bumpy),
        tan_bumpy_offset: merge_attack_value(base.tan_bumpy_offset, attack.tan_bumpy_offset),
        tan_bumpy_period: merge_attack_value(base.tan_bumpy_period, attack.tan_bumpy_period),
        tan_bumpy_x: merge_attack_value(base.tan_bumpy_x, attack.tan_bumpy_x),
        tan_bumpy_x_offset: merge_attack_value(base.tan_bumpy_x_offset, attack.tan_bumpy_x_offset),
        tan_bumpy_x_period: merge_attack_value(base.tan_bumpy_x_period, attack.tan_bumpy_x_period),
        drunk_z: merge_attack_value(base.drunk_z, attack.drunk_z),
        drunk_z_offset: merge_attack_value(base.drunk_z_offset, attack.drunk_z_offset),
        drunk_z_speed: merge_attack_value(base.drunk_z_speed, attack.drunk_z_speed),
        drunk_z_period: merge_attack_value(base.drunk_z_period, attack.drunk_z_period),
        tan_drunk: merge_attack_value(base.tan_drunk, attack.tan_drunk),
        tan_drunk_offset: merge_attack_value(base.tan_drunk_offset, attack.tan_drunk_offset),
        tan_drunk_speed: merge_attack_value(base.tan_drunk_speed, attack.tan_drunk_speed),
        tan_drunk_period: merge_attack_value(base.tan_drunk_period, attack.tan_drunk_period),
        tan_drunk_z: merge_attack_value(base.tan_drunk_z, attack.tan_drunk_z),
        tan_drunk_z_offset: merge_attack_value(base.tan_drunk_z_offset, attack.tan_drunk_z_offset),
        tan_drunk_z_speed: merge_attack_value(base.tan_drunk_z_speed, attack.tan_drunk_z_speed),
        tan_drunk_z_period: merge_attack_value(base.tan_drunk_z_period, attack.tan_drunk_z_period),
        draw_size: merge_attack_value(base.draw_size, attack.draw_size),
        draw_size_back: merge_attack_value(base.draw_size_back, attack.draw_size_back),
        square: merge_attack_value(base.square, attack.square),
        digital: merge_attack_value(base.digital, attack.digital),
        square_offset: merge_attack_value(base.square_offset, attack.square_offset),
        digital_steps: merge_attack_value(base.digital_steps, attack.digital_steps),
        digital_offset: merge_attack_value(base.digital_offset, attack.digital_offset),
        square_period: merge_attack_value(base.square_period, attack.square_period),
        digital_period: merge_attack_value(base.digital_period, attack.digital_period),
        square_z: merge_attack_value(base.square_z, attack.square_z),
        zigzag: merge_attack_value(base.zigzag, attack.zigzag),
        zigzag_z: merge_attack_value(base.zigzag_z, attack.zigzag_z),
        square_z_offset: merge_attack_value(base.square_z_offset, attack.square_z_offset),
        zigzag_offset: merge_attack_value(base.zigzag_offset, attack.zigzag_offset),
        zigzag_z_offset: merge_attack_value(base.zigzag_z_offset, attack.zigzag_z_offset),
        square_z_period: merge_attack_value(base.square_z_period, attack.square_z_period),
        zigzag_period: merge_attack_value(base.zigzag_period, attack.zigzag_period),
        zigzag_z_period: merge_attack_value(base.zigzag_z_period, attack.zigzag_z_period),
        xmode: merge_attack_value(base.xmode, attack.xmode),
        bounce: merge_attack_value(base.bounce, attack.bounce),
        bounce_period: merge_attack_value(base.bounce_period, attack.bounce_period),
        bounce_offset: merge_attack_value(base.bounce_offset, attack.bounce_offset),
        tornado_period: merge_attack_value(base.tornado_period, attack.tornado_period),
        tornado_offset: merge_attack_value(base.tornado_offset, attack.tornado_offset),
        parabola_z: merge_attack_value(base.parabola_z, attack.parabola_z),
        attenuate_z: merge_attack_value(base.attenuate_z, attack.attenuate_z),
        confusion: merge_attack_value(base.confusion, attack.confusion),
        confusion_offset: merge_attack_value(base.confusion_offset, attack.confusion_offset),
        confusion_x_offset: merge_attack_value(
            base.confusion_x_offset,
            attack.confusion_x_offset,
        ),
        confusion_offset_cols,
        confusion_x_offset_cols,
        confusion_y_offset_cols,
        big: base.big,
        flip: merge_attack_value(base.flip, attack.flip),
        invert: merge_attack_value(base.invert, attack.invert),
        tornado: merge_attack_value(base.tornado, attack.tornado),
        tipsy: merge_attack_value(base.tipsy, attack.tipsy),
        tipsy_speed: merge_attack_value(base.tipsy_speed, attack.tipsy_speed),
        tipsy_offset: merge_attack_value(base.tipsy_offset, attack.tipsy_offset),
        tiny: merge_attack_value(base.tiny, attack.tiny),
        bumpy: merge_attack_value(base.bumpy, attack.bumpy),
        bumpy_offset: merge_attack_value(base.bumpy_offset, attack.bumpy_offset),
        bumpy_period: merge_attack_value(base.bumpy_period, attack.bumpy_period),
        bumpy_cols,
        tiny_cols,
        move_x_cols,
        move_y_cols,
        move_z_cols,
        pulse_inner: merge_attack_value(base.pulse_inner, attack.pulse_inner),
        pulse_outer: merge_attack_value(base.pulse_outer, attack.pulse_outer),
        pulse_period: merge_attack_value(base.pulse_period, attack.pulse_period),
        beat_period: merge_attack_value(base.beat_period, attack.beat_period),
        shrink_linear: merge_attack_value(base.shrink_linear, attack.shrink_linear),
        shrink_mult: merge_attack_value(base.shrink_mult, attack.shrink_mult),
        bounce_z: merge_attack_value(base.bounce_z, attack.bounce_z),
        bounce_z_offset: merge_attack_value(base.bounce_z_offset, attack.bounce_z_offset),
        bounce_z_period: merge_attack_value(base.bounce_z_period, attack.bounce_z_period),
        digital_z: merge_attack_value(base.digital_z, attack.digital_z),
        digital_z_offset: merge_attack_value(base.digital_z_offset, attack.digital_z_offset),
        digital_z_period: merge_attack_value(base.digital_z_period, attack.digital_z_period),
        digital_z_steps: merge_attack_value(base.digital_z_steps, attack.digital_z_steps),
        tornado_z: merge_attack_value(base.tornado_z, attack.tornado_z),
        tornado_z_offset: merge_attack_value(base.tornado_z_offset, attack.tornado_z_offset),
        tornado_z_period: merge_attack_value(base.tornado_z_period, attack.tornado_z_period),
        sawtooth: merge_attack_value(base.sawtooth, attack.sawtooth),
        sawtooth_period: merge_attack_value(base.sawtooth_period, attack.sawtooth_period),
        sawtooth_z: merge_attack_value(base.sawtooth_z, attack.sawtooth_z),
        sawtooth_z_period: merge_attack_value(base.sawtooth_z_period, attack.sawtooth_z_period),
        confusion_x: merge_attack_value(base.confusion_x, attack.confusion_x),
        confusion_y: merge_attack_value(base.confusion_y, attack.confusion_y),
        confusion_y_offset: merge_attack_value(base.confusion_y_offset, attack.confusion_y_offset),
        beat_offset: merge_attack_value(base.beat_offset, attack.beat_offset),
        beat_mult: merge_attack_value(base.beat_mult, attack.beat_mult),
        beat_y: merge_attack_value(base.beat_y, attack.beat_y),
        beat_y_offset: merge_attack_value(base.beat_y_offset, attack.beat_y_offset),
        beat_y_mult: merge_attack_value(base.beat_y_mult, attack.beat_y_mult),
        beat_y_period: merge_attack_value(base.beat_y_period, attack.beat_y_period),
        beat_z: merge_attack_value(base.beat_z, attack.beat_z),
        beat_z_offset: merge_attack_value(base.beat_z_offset, attack.beat_z_offset),
        beat_z_mult: merge_attack_value(base.beat_z_mult, attack.beat_z_mult),
        beat_z_period: merge_attack_value(base.beat_z_period, attack.beat_z_period),
        pulse_offset: merge_attack_value(base.pulse_offset, attack.pulse_offset),
        beat: merge_attack_value(base.beat, attack.beat),
        random_speed: merge_attack_value(base.random_speed, attack.random_speed),
    }
}

#[inline(always)]
#[must_use]
pub fn merge_attack_visibility_effects(
    base: VisibilityEffects,
    attack: VisibilityOverrides,
) -> VisibilityEffects {
    VisibilityEffects {
        dark: merge_attack_value(base.dark, attack.dark),
        dark_cols: std::array::from_fn(|col| {
            merge_attack_value(base.dark_cols[col], attack.dark_cols[col])
        }),
        blind: merge_attack_value(base.blind, attack.blind),
        cover: merge_attack_value(base.cover, attack.cover),
    }
}

#[inline(always)]
#[must_use]
pub fn merge_attack_scroll_effects(base: ScrollEffects, attack: ScrollOverrides) -> ScrollEffects {
    ScrollEffects {
        reverse: merge_attack_value(base.reverse, attack.reverse),
        split: merge_attack_value(base.split, attack.split),
        alternate: merge_attack_value(base.alternate, attack.alternate),
        cross: merge_attack_value(base.cross, attack.cross),
        centered: merge_attack_value(base.centered, attack.centered),
    }
}

#[inline(always)]
#[must_use]
pub fn merge_attack_perspective_effects(
    base: PerspectiveEffects,
    attack: PerspectiveOverrides,
) -> PerspectiveEffects {
    PerspectiveEffects {
        tilt: merge_attack_value(base.tilt, attack.tilt),
        skew: merge_attack_value(base.skew, attack.skew),
    }
}

#[inline(always)]
#[must_use]
pub fn effective_attack_accel_effects(
    base_cleared: bool,
    profile_mask_bits: u8,
    attack: AccelOverrides,
) -> AccelEffects {
    let base = if base_cleared {
        AccelEffects::default()
    } else {
        AccelEffects::from_mask_bits(profile_mask_bits)
    };
    merge_attack_accel_effects(base, attack)
}

#[inline(always)]
#[must_use]
pub fn effective_attack_visual_effects(
    base_cleared: bool,
    profile_mask_bits: u16,
    attack: VisualOverrides,
) -> VisualEffects {
    let base = if base_cleared {
        VisualEffects::default()
    } else {
        VisualEffects::from_mask_bits(profile_mask_bits)
    };
    merge_attack_visual_effects(base, attack)
}

#[inline(always)]
#[must_use]
pub fn effective_attack_visibility_effects(attack: VisibilityOverrides) -> VisibilityEffects {
    merge_attack_visibility_effects(VisibilityEffects::default(), attack)
}

#[inline(always)]
#[must_use]
pub fn effective_attack_scroll_effects(
    base_cleared: bool,
    base_scroll: ScrollEffects,
    attack: ScrollOverrides,
) -> ScrollEffects {
    let base = if base_cleared {
        ScrollEffects::default()
    } else {
        base_scroll
    };
    merge_attack_scroll_effects(base, attack)
}

#[inline(always)]
#[must_use]
pub fn effective_attack_perspective_effects(
    base_cleared: bool,
    base_perspective: PerspectiveEffects,
    attack: PerspectiveOverrides,
) -> PerspectiveEffects {
    let base = if base_cleared {
        PerspectiveEffects::default()
    } else {
        base_perspective
    };
    merge_attack_perspective_effects(base, attack)
}

#[inline(always)]
#[must_use]
pub fn effective_attack_scroll_speed(
    base_cleared: bool,
    active_scroll_speed: Option<ScrollSpeedSetting>,
    base_scroll_speed: ScrollSpeedSetting,
) -> ScrollSpeedSetting {
    active_scroll_speed.unwrap_or_else(|| {
        if base_cleared {
            ScrollSpeedSetting::default()
        } else {
            base_scroll_speed
        }
    })
}

pub const SPACING_PERCENT_MIN: i32 = -100;
pub const SPACING_PERCENT_MAX: i32 = 100;

/// Multiplier applied to noteskin per-column lateral offsets for Spacing.
#[inline(always)]
#[must_use]
pub fn spacing_multiplier_for_percent(spacing_percent: i32) -> f32 {
    let clamped = spacing_percent.clamp(SPACING_PERCENT_MIN, SPACING_PERCENT_MAX);
    1.0 + clamped as f32 / 100.0
}

#[inline(always)]
#[must_use]
pub fn toggle_flash_alpha(timer_remaining: f32) -> Option<f32> {
    if timer_remaining <= 0.0 {
        return None;
    }
    let age = TOGGLE_FLASH_DURATION - timer_remaining;
    let alpha = if age < TOGGLE_FLASH_FADE_START {
        1.0
    } else {
        let fade_len = TOGGLE_FLASH_DURATION - TOGGLE_FLASH_FADE_START;
        1.0 - ((age - TOGGLE_FLASH_FADE_START) / fade_len).clamp(0.0, 1.0)
    };
    Some(alpha)
}

#[inline(always)]
pub fn tick_positive_timer(timer: &mut f32, delta_time: f32) {
    if *timer > 0.0 {
        *timer = (*timer - delta_time).max(0.0);
    }
}

#[inline(always)]
pub fn approach_f32(current: &mut f32, target: f32, step: f32) {
    if !current.is_finite() || !target.is_finite() {
        *current = target;
        return;
    }
    let step = step.max(0.0);
    if step == 0.0 || *current == target {
        return;
    }
    let delta = target - *current;
    let step = delta.clamp(-step, step);
    if step.abs() >= delta.abs() {
        *current = target;
    } else {
        *current += step;
    }
}
