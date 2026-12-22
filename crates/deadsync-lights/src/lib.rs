pub mod cabinet_chart;
pub mod gameplay;

mod fusion;
mod gpb;
mod hid_blue_dot;
mod linux_leds;
mod litboard;
mod minimaid_hid;
mod pac_drive;
mod snek;
mod stac2;

pub use deadsync_core::lights::{
    DEFAULT_LITBOARD_PORT, DEFAULT_WIN32_SERIAL_PORT, DriverKind, GameplayPadLightMode,
    PacDriveLightOrdering, SerialPortName,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::{self, JoinHandle};

const PLAYER_COUNT: usize = 2;
const CABINET_COUNT: usize = 6;
const BUTTON_COUNT: usize = 6;
// `State` bits: cabinet, P1 and P2 buttons, then P1 and P2 menu buttons.
const BUTTON_SHIFT: usize = CABINET_COUNT;
const MENU_BUTTON_SHIFT: usize = BUTTON_SHIFT + PLAYER_COUNT * BUTTON_COUNT;
const STATE_BITS: usize = MENU_BUTTON_SHIFT + PLAYER_COUNT * BUTTON_COUNT;
const CABINET_MASK: u32 = (1 << CABINET_COUNT) - 1;
const MARQUEE_MASK: u32 = (1 << 4) - 1;
const BASS_MASK: u32 = CABINET_MASK & !MARQUEE_MASK;
const DIRECTION_BUTTON_MASK: u32 = (1 << 4) - 1;
const PAD_DIRECTIONS_MASK: u32 =
    (DIRECTION_BUTTON_MASK | (DIRECTION_BUTTON_MASK << BUTTON_COUNT)) << BUTTON_SHIFT;
/// Cabinet lights and pad buttons blink; menu buttons do not.
const BLINK_COUNT: usize = MENU_BUTTON_SHIFT;
const BLINK_SECONDS: f32 = 0.1;
const TEST_AUTO_CYCLE_SECONDS: f32 = 1.0;

/// Report bytes in lamp order: byte `i` holds the source bits that light it.
const fn lamp_bytes(lamps: &[u32]) -> u64 {
    let mut bytes = 0;
    let mut ix = 0;
    while ix < lamps.len() {
        assert!(lamps[ix] < 0x80);
        bytes |= (lamps[ix] as u64) << (8 * ix);
        ix += 1;
    }
    bytes
}

const BYTE_ONES: u64 = 0x0101_0101_0101_0101;

/// Sets each byte to 1 if `bits` contains any of that byte's source bits.
const fn light_bytes(bits: u8, lamps: u64) -> u64 {
    // Lamp bytes stay below 0x80, so adding 0x7f sets the top bit of every
    // nonzero byte and never carries into the next one.
    (((bits as u64 * BYTE_ONES) & lamps) + BYTE_ONES * 0x7f) >> 7 & BYTE_ONES
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Attract,
    MenuStartOnly,
    MenuStartAndDirections,
    Gameplay,
    Stage,
    Cleared,
    TestAutoCycle,
    TestManualCycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenLightContext {
    Init,
    Gameplay,
    TestLights,
    OverscanAdjustment,
    Results,
    GameOver,
    Options,
    OperatorLocked,
    SmxAssignPads,
    SongSelect,
    Menu,
}

#[must_use]
pub const fn screen_light_mode(context: ScreenLightContext) -> Mode {
    match context {
        ScreenLightContext::Init => Mode::Attract,
        ScreenLightContext::Gameplay => Mode::Gameplay,
        ScreenLightContext::TestLights => Mode::TestAutoCycle,
        ScreenLightContext::Results => Mode::Cleared,
        ScreenLightContext::GameOver => Mode::Stage,
        ScreenLightContext::OverscanAdjustment
        | ScreenLightContext::Options
        | ScreenLightContext::OperatorLocked
        | ScreenLightContext::SmxAssignPads
        | ScreenLightContext::SongSelect
        | ScreenLightContext::Menu => Mode::MenuStartAndDirections,
    }
}

/// Which named SMX background animation a screen shows (the role half of the
/// `<role>_<size>.gif` asset name), or `None` where pad lights are owned by
/// something else.
#[must_use]
pub const fn screen_smx_background_role(context: ScreenLightContext) -> Option<&'static str> {
    match context {
        ScreenLightContext::Init
        | ScreenLightContext::TestLights
        | ScreenLightContext::SmxAssignPads => None,
        ScreenLightContext::Gameplay => Some("gameplay"),
        ScreenLightContext::SongSelect => Some("song_select"),
        ScreenLightContext::Results => Some("results"),
        ScreenLightContext::Options => Some("options"),
        ScreenLightContext::OverscanAdjustment
        | ScreenLightContext::GameOver
        | ScreenLightContext::OperatorLocked
        | ScreenLightContext::Menu => Some("default"),
    }
}

#[inline(always)]
#[must_use]
pub const fn screen_allows_operator_menu_button(context: ScreenLightContext) -> bool {
    !matches!(
        context,
        ScreenLightContext::Options
            | ScreenLightContext::OperatorLocked
            | ScreenLightContext::TestLights
            | ScreenLightContext::OverscanAdjustment
            | ScreenLightContext::SmxAssignPads
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Player {
    P1,
    P2,
}

impl Player {
    const fn ix(self) -> usize {
        match self {
            Self::P1 => 0,
            Self::P2 => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CabinetLight {
    MarqueeUpperLeft,
    MarqueeUpperRight,
    MarqueeLowerLeft,
    MarqueeLowerRight,
    BassLeft,
    BassRight,
}

impl CabinetLight {
    const fn ix(self) -> usize {
        match self {
            Self::MarqueeUpperLeft => 0,
            Self::MarqueeUpperRight => 1,
            Self::MarqueeLowerLeft => 2,
            Self::MarqueeLowerRight => 3,
            Self::BassLeft => 4,
            Self::BassRight => 5,
        }
    }

    const fn bit(self) -> u32 {
        1 << self.ix()
    }
}

const TEST_CABINET_LIGHTS: [CabinetLight; CABINET_COUNT] = [
    CabinetLight::MarqueeUpperLeft,
    CabinetLight::MarqueeUpperRight,
    CabinetLight::MarqueeLowerLeft,
    CabinetLight::MarqueeLowerRight,
    CabinetLight::BassLeft,
    CabinetLight::BassRight,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonLight {
    Left,
    Down,
    Up,
    Right,
    Start,
    Select,
}

impl ButtonLight {
    const fn ix(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Down => 1,
            Self::Up => 2,
            Self::Right => 3,
            Self::Start => 4,
            Self::Select => 5,
        }
    }

    const fn bit(self) -> u32 {
        1 << self.ix()
    }
}

/// Full-saturation, full-value rainbow colour for a hue phase in `0.0..1.0`
/// (wraps). Callers apply any separate luminance/brightness scale.
#[must_use]
pub fn rainbow_rgb(phase: f32) -> [u8; 3] {
    let h = phase.rem_euclid(1.0) * 6.0;
    let sector = h as u32 % 6;
    let f = h - h.floor();
    let up = (f * 255.0 + 0.5) as u8;
    let down = (1.0 - f).mul_add(255.0, 0.5) as u8;
    match sector {
        0 => [255, up, 0],
        1 => [down, 255, 0],
        2 => [0, 255, up],
        3 => [0, down, 255],
        4 => [up, 0, 255],
        _ => [255, 0, down],
    }
}

const TEST_BUTTON_LIGHTS: [(Player, ButtonLight); PLAYER_COUNT * BUTTON_COUNT] = [
    (Player::P1, ButtonLight::Left),
    (Player::P1, ButtonLight::Down),
    (Player::P1, ButtonLight::Up),
    (Player::P1, ButtonLight::Right),
    (Player::P1, ButtonLight::Start),
    (Player::P1, ButtonLight::Select),
    (Player::P2, ButtonLight::Left),
    (Player::P2, ButtonLight::Down),
    (Player::P2, ButtonLight::Up),
    (Player::P2, ButtonLight::Right),
    (Player::P2, ButtonLight::Start),
    (Player::P2, ButtonLight::Select),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HideFlags {
    pub all: bool,
    pub marquee: bool,
    pub bass: bool,
}

const fn hidden_cabinet_mask(joined: [bool; PLAYER_COUNT], hide: [HideFlags; PLAYER_COUNT]) -> u32 {
    let mut mask = 0;
    let mut player = 0;
    while player < PLAYER_COUNT {
        let hide = hide[player];
        mask |= (joined[player] & (hide.all | hide.marquee)) as u32 * MARQUEE_MASK;
        mask |= (joined[player] & (hide.all | hide.bass)) as u32 * BASS_MASK;
        player += 1;
    }
    mask
}

/// Every output light, packed into the low `STATE_BITS` bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State(u32);

impl State {
    #[must_use]
    pub const fn cabinet(self, light: CabinetLight) -> bool {
        self.0 & light.bit() != 0
    }

    #[must_use]
    pub const fn button(self, player: Player, button: ButtonLight) -> bool {
        self.0 & button_bit(player, button) != 0
    }

    #[must_use]
    pub const fn menu_button(self, player: Player, button: ButtonLight) -> bool {
        self.0 & menu_button_bit(player, button) != 0
    }

    /// Cabinet lights in `CabinetLight` order.
    const fn cabinet_bits(self) -> u8 {
        (self.0 & CABINET_MASK) as u8
    }

    /// One player's buttons in `ButtonLight` order.
    const fn button_bits(self, player: Player) -> u8 {
        self.group(BUTTON_SHIFT + player.ix() * BUTTON_COUNT)
    }

    /// One player's menu buttons in `ButtonLight` order.
    const fn menu_button_bits(self, player: Player) -> u8 {
        self.group(MENU_BUTTON_SHIFT + player.ix() * BUTTON_COUNT)
    }

    // The pads are bits 6-9 and 12-15, each as Left, Down, Up, Right. Menu Start
    // is bit 22 for P1 and 28 for P2.

    /// Both pads as Up, Down, Left, Right, with P1 in the low nibble.
    const fn pads_udlr(self) -> u8 {
        let lights = self.0;
        ((lights >> 8 & 0xa1) | (lights >> 6 & 0x4a) | (lights >> 4 & 0x04) | (lights >> 10 & 0x10))
            as u8
    }

    /// Both pads as Left, Right, Up, Down, with P1 in the low nibble.
    const fn pads_lrud(self) -> u8 {
        let lights = self.0;
        ((lights >> 6 & 0x85) | (lights >> 8 & 0x52) | (lights >> 4 & 0x08) | (lights >> 10 & 0x20))
            as u8
    }

    /// The four marquee lamps, then P1 and P2 menu Start.
    const fn marquee_and_starts(self) -> u8 {
        ((self.0 & MARQUEE_MASK) | (self.0 >> 18 & 0x10) | (self.0 >> 23 & 0x20)) as u8
    }

    /// Bit 4 if either bass light is on.
    const fn bass_bit(self) -> u8 {
        ((self.0 | self.0 >> 1) & 0x10) as u8
    }

    const fn group(self, shift: usize) -> u8 {
        (self.0 >> shift) as u8 & ((1 << BUTTON_COUNT) - 1)
    }

    const fn set_cabinet(&mut self, light: CabinetLight, on: bool) {
        set_flag(&mut self.0, light.bit(), on);
    }

    const fn set_button(&mut self, player: Player, button: ButtonLight, on: bool) {
        set_flag(&mut self.0, button_bit(player, button), on);
    }

    const fn set_menu_button(&mut self, player: Player, button: ButtonLight, on: bool) {
        set_flag(&mut self.0, menu_button_bit(player, button), on);
    }

    const fn set_any_button(&mut self, player: Player, button: ButtonLight, on: bool) {
        self.set_button(player, button, on);
        self.set_menu_button(player, button, on);
    }
}

const fn button_bit(player: Player, button: ButtonLight) -> u32 {
    button.bit() << (BUTTON_SHIFT + player.ix() * BUTTON_COUNT)
}

const fn menu_button_bit(player: Player, button: ButtonLight) -> u32 {
    button.bit() << (MENU_BUTTON_SHIFT + player.ix() * BUTTON_COUNT)
}

const fn set_flag(bits: &mut u32, flag: u32, on: bool) {
    if on {
        *bits |= flag;
    } else {
        *bits &= !flag;
    }
}

/// Main-thread lights state owner.
///
/// Owner: app/game logic thread. Thread-safety: single-threaded manager with a
/// state snapshot posted to one driver worker's mailbox. Lifetime:
/// process/session. Capacity: latest `State`; the driver only writes changed
/// snapshots. Warmup: constructed at app startup. Gameplay miss behavior: no
/// disk or GPU work, only timer math and a mailbox post. Eviction/pruning:
/// none. Destruction: `Drop` sends all-off and joins the worker. Worst-case
/// frame cost is O(1) over fixed two-player cabinet/button/menu-button arrays.
pub struct Manager {
    worker: Option<Worker>,
    driver_kind: DriverKind,
    litboard_port: String,
    pac_drive_light_ordering: PacDriveLightOrdering,
    gameplay_pad_lights: GameplayPadLightMode,
    mode: Mode,
    joined: [bool; PLAYER_COUNT],
    hide: [HideFlags; PLAYER_COUNT],
    /// Held buttons and menu buttons, in `State` bit order.
    pressed: u32,
    /// Seconds left per blinking light, in `State` bit order.
    blink_seconds: [f32; BLINK_COUNT],
    /// Lights whose `blink_seconds` is above zero.
    blinking: u32,
    test_auto_seconds: f32,
    test_cabinet_ix: usize,
    test_button_ix: usize,
    last_sent: Option<State>,
}

impl Manager {
    #[must_use]
    pub fn new(
        kind: DriverKind,
        litboard_port: &str,
        pac_drive_light_ordering: PacDriveLightOrdering,
    ) -> Self {
        Self {
            worker: Worker::new(kind, litboard_port, pac_drive_light_ordering),
            driver_kind: kind,
            litboard_port: litboard_port.to_owned(),
            pac_drive_light_ordering,
            gameplay_pad_lights: GameplayPadLightMode::Input,
            mode: Mode::Attract,
            joined: [false; PLAYER_COUNT],
            hide: [HideFlags::default(); PLAYER_COUNT],
            pressed: 0,
            blink_seconds: [0.0; BLINK_COUNT],
            blinking: 0,
            test_auto_seconds: 0.0,
            test_cabinet_ix: 0,
            test_button_ix: 0,
            last_sent: None,
        }
    }

    pub fn set_driver(
        &mut self,
        kind: DriverKind,
        litboard_port: &str,
        pac_drive_light_ordering: PacDriveLightOrdering,
    ) {
        if self.driver_kind == kind
            && self.litboard_port == litboard_port
            && self.pac_drive_light_ordering == pac_drive_light_ordering
        {
            return;
        }
        if let Some(worker) = self.worker.take() {
            worker.shutdown();
        }
        self.worker = Worker::new(kind, litboard_port, pac_drive_light_ordering);
        self.driver_kind = kind;
        self.litboard_port.clear();
        self.litboard_port.push_str(litboard_port);
        self.pac_drive_light_ordering = pac_drive_light_ordering;
        self.last_sent = None;
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode && mode == Mode::TestAutoCycle {
            self.test_auto_seconds = 0.0;
        }
        self.mode = mode;
    }

    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    #[must_use]
    pub fn state_snapshot(&self) -> State {
        self.last_sent.unwrap_or_default()
    }

    /// Chart pulses before physical input is merged into the cabinet state.
    /// Native pad lighting can select chart mode independently of the cabinet.
    pub fn chart_directions(&self) -> [[bool; 4]; PLAYER_COUNT] {
        std::array::from_fn(|p| {
            std::array::from_fn(|b| {
                self.blinking & (1 << (BUTTON_SHIFT + p * BUTTON_COUNT + b)) != 0
            })
        })
    }

    pub const fn set_test_auto_cycle(&mut self) {
        self.mode = Mode::TestAutoCycle;
        self.test_auto_seconds = 0.0;
    }

    pub const fn step_test_cabinet(&mut self, delta: i8) {
        self.mode = Mode::TestManualCycle;
        self.test_cabinet_ix = step_index(self.test_cabinet_ix, delta, TEST_CABINET_LIGHTS.len());
    }

    pub const fn step_test_button(&mut self, delta: i8) {
        self.mode = Mode::TestManualCycle;
        self.test_button_ix = step_index(self.test_button_ix, delta, TEST_BUTTON_LIGHTS.len());
    }

    pub const fn set_gameplay_pad_lights(&mut self, mode: GameplayPadLightMode) {
        self.gameplay_pad_lights = mode;
    }

    pub const fn set_joined(&mut self, joined: [bool; PLAYER_COUNT]) {
        self.joined = joined;
    }

    pub const fn set_hide_flags(&mut self, hide: [HideFlags; PLAYER_COUNT]) {
        self.hide = hide;
    }

    pub const fn set_button_pressed(&mut self, player: Player, button: ButtonLight, pressed: bool) {
        set_flag(&mut self.pressed, button_bit(player, button), pressed);
    }

    pub const fn set_menu_button_pressed(
        &mut self,
        player: Player,
        button: ButtonLight,
        pressed: bool,
    ) {
        set_flag(&mut self.pressed, menu_button_bit(player, button), pressed);
    }

    pub const fn clear_button_pressed(&mut self) {
        self.pressed = 0;
    }

    pub const fn clear_blinks(&mut self) {
        self.blink_seconds = [0.0; BLINK_COUNT];
        self.blinking = 0;
    }

    pub const fn blink_cabinet(&mut self, light: CabinetLight) {
        self.blink(light.ix());
    }

    pub const fn blink_button(&mut self, player: Player, button: ButtonLight) {
        self.blink(BUTTON_SHIFT + player.ix() * BUTTON_COUNT + button.ix());
    }

    const fn blink(&mut self, ix: usize) {
        self.blink_seconds[ix] = BLINK_SECONDS;
        self.blinking |= 1 << ix;
    }

    pub fn tick(&mut self, delta_seconds: f32, elapsed_seconds: f32) {
        let delta = delta_seconds.max(0.0);
        if self.blinking != 0 {
            self.blinking = fade_blinks(&mut self.blink_seconds, delta);
        }
        if self.mode == Mode::TestAutoCycle {
            self.test_auto_seconds = (self.test_auto_seconds + delta)
                % (TEST_AUTO_CYCLE_SECONDS * CABINET_COUNT as f32 * 100.0);
        }
        let state = self.build_state(elapsed_seconds);
        self.push_state(state);
    }

    fn build_state(&self, elapsed_seconds: f32) -> State {
        let mut state = State::default();
        match self.mode {
            Mode::Attract => self.build_attract(&mut state, elapsed_seconds),
            Mode::MenuStartOnly => self.build_menu(&mut state, elapsed_seconds, false),
            Mode::MenuStartAndDirections => self.build_menu(&mut state, elapsed_seconds, true),
            Mode::Gameplay => self.build_gameplay(&mut state),
            Mode::Stage | Mode::Cleared => self.build_stage(&mut state),
            Mode::TestAutoCycle => self.build_test_auto(&mut state),
            Mode::TestManualCycle => self.build_test_manual(&mut state),
        }
        self.apply_physical_buttons(&mut state);
        state
    }

    fn build_attract(&self, state: &mut State, elapsed_seconds: f32) {
        state.0 |= marquee_chase(elapsed_seconds.max(0.0) as usize) | BASS_MASK;
    }

    fn build_menu(&self, state: &mut State, elapsed_seconds: f32, directions: bool) {
        let half_seconds = elapsed_seconds.max(0.0) * 2.0;
        state.0 |= marquee_chase(half_seconds as usize);
        // Above 2^23 every float is whole, and `fract` handles the rest.
        let fraction = if half_seconds < 8_388_608.0 {
            half_seconds - half_seconds as i32 as f32
        } else {
            half_seconds.fract()
        };
        if fraction < 0.5 {
            for player in [Player::P1, Player::P2] {
                state.0 |= menu_button_bit(player, ButtonLight::Start);
                if directions && self.joined[player.ix()] {
                    state.0 |=
                        DIRECTION_BUTTON_MASK << (MENU_BUTTON_SHIFT + player.ix() * BUTTON_COUNT);
                }
            }
        }
    }

    const fn build_gameplay(&self, state: &mut State) {
        let mut visible = CABINET_MASK & !hidden_cabinet_mask(self.joined, self.hide);
        if matches!(self.gameplay_pad_lights, GameplayPadLightMode::Chart) {
            visible |= PAD_DIRECTIONS_MASK;
        }
        state.0 |= self.blinking & visible;
    }

    const fn build_stage(&self, state: &mut State) {
        state.0 |= CABINET_MASK;
        state.set_menu_button(Player::P1, ButtonLight::Start, self.joined[0]);
        state.set_menu_button(Player::P2, ButtonLight::Start, self.joined[1]);
    }

    fn build_test_auto(&self, state: &mut State) {
        let step = (self.test_auto_seconds / TEST_AUTO_CYCLE_SECONDS) as usize;
        let cabinet = TEST_CABINET_LIGHTS[step % TEST_CABINET_LIGHTS.len()];
        let (player, button) = TEST_BUTTON_LIGHTS[step % TEST_BUTTON_LIGHTS.len()];
        state.set_cabinet(cabinet, true);
        state.set_any_button(player, button, true);
    }

    const fn build_test_manual(&self, state: &mut State) {
        let cabinet = TEST_CABINET_LIGHTS[self.test_cabinet_ix % TEST_CABINET_LIGHTS.len()];
        let (player, button) = TEST_BUTTON_LIGHTS[self.test_button_ix % TEST_BUTTON_LIGHTS.len()];
        state.set_cabinet(cabinet, true);
        state.set_any_button(player, button, true);
    }

    fn apply_physical_buttons(&self, state: &mut State) {
        if matches!(self.mode, Mode::TestAutoCycle | Mode::TestManualCycle) {
            return;
        }
        let chart_pad_lights =
            self.mode == Mode::Gameplay && self.gameplay_pad_lights == GameplayPadLightMode::Chart;
        state.0 |= if chart_pad_lights {
            self.pressed & !PAD_DIRECTIONS_MASK
        } else {
            self.pressed
        };
    }

    fn push_state(&mut self, state: State) {
        if self.last_sent == Some(state) {
            return;
        }
        if let Some(worker) = &self.worker {
            worker.send(state);
        }
        self.last_sent = Some(state);
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.shutdown();
        }
    }
}

/// Counts every timer down to zero and returns the ones still running.
fn fade_blinks(timers: &mut [f32; BLINK_COUNT], delta: f32) -> u32 {
    let mut running = 0;
    for (ix, timer) in timers.iter_mut().enumerate() {
        let left = *timer - delta;
        *timer = if left > 0.0 { left } else { 0.0 };
        running |= u32::from(left > 0.0) << ix;
    }
    running
}

/// Lights one marquee lamp per step, in `CabinetLight` order.
const fn marquee_chase(step: usize) -> u32 {
    1 << (step % 4)
}

const fn step_index(index: usize, delta: i8, len: usize) -> usize {
    ((index as isize + delta as isize).rem_euclid(len as isize)) as usize
}

/// Single-sender slot that holds only the newest undelivered `State`.
#[derive(Default)]
struct Mailbox(AtomicU32);

const MAIL_PENDING: u32 = 1 << STATE_BITS;
const MAIL_SHUTDOWN: u32 = 1 << (STATE_BITS + 1);

impl Mailbox {
    /// Replaces any undelivered state. Returns whether the slot was empty, in
    /// which case the receiver may be parked and must be woken.
    fn post(&self, state: State, flags: u32) -> bool {
        self.0
            .swap(state.0 | MAIL_PENDING | flags, Ordering::AcqRel)
            == 0
    }

    /// Waits for a state. The flag tells whether it is the last one.
    fn take(&self) -> (State, bool) {
        loop {
            // The slot is always checked before parking, so a wake-up token
            // used up by the driver's own blocking calls cannot lose a state.
            let mail = self.0.swap(0, Ordering::AcqRel);
            if mail != 0 {
                return (State(mail & (MAIL_PENDING - 1)), mail & MAIL_SHUTDOWN != 0);
            }
            thread::park();
        }
    }
}

struct Worker {
    mailbox: Arc<Mailbox>,
    join: JoinHandle<()>,
}

impl Worker {
    fn new(
        kind: DriverKind,
        litboard_port: &str,
        pac_drive_light_ordering: PacDriveLightOrdering,
    ) -> Option<Self> {
        if kind == DriverKind::Off {
            return None;
        }
        let mailbox = Arc::new(Mailbox::default());
        let worker_mailbox = Arc::clone(&mailbox);
        let litboard_port = litboard_port.to_owned();
        let join = thread::Builder::new()
            .name("deadsync-lights".to_owned())
            .spawn(move || {
                run_worker(
                    kind,
                    litboard_port,
                    pac_drive_light_ordering,
                    &worker_mailbox,
                )
            })
            .ok()?;
        Some(Self { mailbox, join })
    }

    fn send(&self, state: State) {
        if self.mailbox.post(state, 0) {
            self.join.thread().unpark();
        }
    }

    fn shutdown(self) {
        if self.mailbox.post(State::default(), MAIL_SHUTDOWN) {
            self.join.thread().unpark();
        }
        let _ = self.join.join();
    }
}

fn run_worker(
    kind: DriverKind,
    litboard_port: String,
    pac_drive_light_ordering: PacDriveLightOrdering,
    mailbox: &Mailbox,
) {
    let Some(mut driver) = Driver::new(kind, litboard_port, pac_drive_light_ordering) else {
        return;
    };
    loop {
        let (state, shutdown) = mailbox.take();
        driver.set(&state);
        if shutdown {
            break;
        }
    }
}

enum Driver {
    Snek(snek::Driver),
    Litboard(litboard::Driver),
    Win32Serial(litboard::Driver),
    Fusion(fusion::Driver),
    Gpb(gpb::Driver),
    PacDrive(pac_drive::Driver),
    PiuioLeds(linux_leds::Driver),
    Itgio(linux_leds::Driver),
    HidBlueDot(hid_blue_dot::Driver),
    Stac2(stac2::Driver),
    MinimaidHid(minimaid_hid::Driver),
}

impl Driver {
    fn new(
        kind: DriverKind,
        litboard_port: String,
        pac_drive_light_ordering: PacDriveLightOrdering,
    ) -> Option<Self> {
        match kind {
            DriverKind::Off => None,
            DriverKind::Snek => Some(Self::Snek(snek::Driver::new())),
            DriverKind::Litboard => Some(Self::Litboard(litboard::Driver::new(litboard_port))),
            DriverKind::Win32Serial => Some(Self::Win32Serial(litboard::Driver::win32_serial(
                litboard_port,
            ))),
            DriverKind::Fusion => Some(Self::Fusion(fusion::Driver::new())),
            DriverKind::Gpb => Some(Self::Gpb(gpb::Driver::new())),
            DriverKind::PacDrive => Some(Self::PacDrive(pac_drive::Driver::new(
                pac_drive_light_ordering,
            ))),
            DriverKind::PiuioLeds => Some(Self::PiuioLeds(linux_leds::Driver::piuio())),
            DriverKind::Itgio => Some(Self::Itgio(linux_leds::Driver::itgio())),
            DriverKind::HidBlueDot => Some(Self::HidBlueDot(hid_blue_dot::Driver::new())),
            DriverKind::Stac2 => Some(Self::Stac2(stac2::Driver::new())),
            DriverKind::MinimaidHid => Some(Self::MinimaidHid(minimaid_hid::Driver::new())),
        }
    }

    fn set(&mut self, state: &State) {
        match self {
            Self::Snek(driver) => driver.set(state),
            Self::Litboard(driver) => driver.set(state),
            Self::Win32Serial(driver) => driver.set(state),
            Self::Fusion(driver) => driver.set(state),
            Self::Gpb(driver) => driver.set(state),
            Self::PacDrive(driver) => driver.set(state),
            Self::PiuioLeds(driver) => driver.set(state),
            Self::Itgio(driver) => driver.set(state),
            Self::HidBlueDot(driver) => driver.set(state),
            Self::Stac2(driver) => driver.set(state),
            Self::MinimaidHid(driver) => driver.set(state),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rainbow_rgb_wraps_full_value_hues() {
        assert_eq!(rainbow_rgb(0.0), [255, 0, 0]);
        assert_eq!(rainbow_rgb(1.0), [255, 0, 0]);
        assert_eq!(rainbow_rgb(-0.5), [0, 255, 255]);
        assert_eq!(rainbow_rgb(0.5), [0, 255, 255]);
    }

    #[test]
    fn screen_light_context_selects_mode_and_smx_role() {
        assert_eq!(screen_light_mode(ScreenLightContext::Init), Mode::Attract);
        assert_eq!(
            screen_light_mode(ScreenLightContext::Gameplay),
            Mode::Gameplay
        );
        assert_eq!(
            screen_light_mode(ScreenLightContext::Results),
            Mode::Cleared
        );
        assert_eq!(screen_light_mode(ScreenLightContext::GameOver), Mode::Stage);
        assert_eq!(
            screen_light_mode(ScreenLightContext::Menu),
            Mode::MenuStartAndDirections
        );

        assert_eq!(
            screen_smx_background_role(ScreenLightContext::Gameplay),
            Some("gameplay")
        );
        assert_eq!(
            screen_smx_background_role(ScreenLightContext::SongSelect),
            Some("song_select")
        );
        assert_eq!(
            screen_smx_background_role(ScreenLightContext::Results),
            Some("results")
        );
        assert_eq!(
            screen_smx_background_role(ScreenLightContext::Options),
            Some("options")
        );
        assert_eq!(
            screen_smx_background_role(ScreenLightContext::SmxAssignPads),
            None
        );
    }

    #[test]
    fn screen_light_context_gates_operator_menu_button() {
        assert!(!screen_allows_operator_menu_button(
            ScreenLightContext::Options
        ));
        assert!(!screen_allows_operator_menu_button(
            ScreenLightContext::OperatorLocked
        ));
        assert!(!screen_allows_operator_menu_button(
            ScreenLightContext::TestLights
        ));
        assert!(!screen_allows_operator_menu_button(
            ScreenLightContext::OverscanAdjustment
        ));

        assert!(screen_allows_operator_menu_button(ScreenLightContext::Menu));
        assert!(screen_allows_operator_menu_button(
            ScreenLightContext::Gameplay
        ));
        assert!(screen_allows_operator_menu_button(
            ScreenLightContext::SongSelect
        ));
    }

    #[test]
    fn hide_flags_apply_only_to_joined_players() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_mode(Mode::Gameplay);
        lights.blink_cabinet(CabinetLight::MarqueeUpperLeft);
        lights.set_hide_flags([
            HideFlags {
                marquee: true,
                ..HideFlags::default()
            },
            HideFlags::default(),
        ]);
        let visible = lights.build_state(0.0);
        assert!(visible.cabinet(CabinetLight::MarqueeUpperLeft));

        lights.set_joined([true, false]);
        let hidden = lights.build_state(0.0);
        assert!(!hidden.cabinet(CabinetLight::MarqueeUpperLeft));

        lights.set_joined([false, false]);
        assert!(
            lights
                .build_state(0.0)
                .cabinet(CabinetLight::MarqueeUpperLeft)
        );

        lights.set_joined([true, false]);
        lights.set_hide_flags([HideFlags::default(); PLAYER_COUNT]);
        assert!(
            lights
                .build_state(0.0)
                .cabinet(CabinetLight::MarqueeUpperLeft)
        );
    }

    #[test]
    fn light_bytes_marks_each_byte_with_a_lit_source() {
        let sources = [0x01, 0x30, 0, 0x20, 0x3f, 0x02, 0x0c, 0x10];
        for bits in 0..1 << CABINET_COUNT {
            let expected = sources.map(|source| u8::from(u32::from(bits) & source != 0));
            assert_eq!(
                light_bytes(bits, lamp_bytes(&sources)).to_le_bytes(),
                expected
            );
        }
    }

    #[test]
    fn mailbox_keeps_only_the_newest_state() {
        let mut first = State::default();
        first.set_cabinet(CabinetLight::BassLeft, true);
        let mut second = State::default();
        second.set_menu_button(Player::P2, ButtonLight::Select, true);

        let mailbox = Mailbox::default();
        assert!(mailbox.post(first, 0));
        assert!(!mailbox.post(second, 0));
        assert_eq!(mailbox.take(), (second, false));

        // An all-off state still counts as mail.
        assert!(mailbox.post(State::default(), 0));
        assert!(!mailbox.post(State::default(), MAIL_SHUTDOWN));
        assert_eq!(mailbox.take(), (State::default(), true));
    }

    #[test]
    fn mailbox_wakes_a_receiver_that_loses_wake_up_tokens() {
        const ROUNDS: u32 = 20_000;
        let mailbox = Arc::new(Mailbox::default());
        let inbox = Arc::clone(&mailbox);
        let (seen, progress) = std::sync::mpsc::channel();
        let receiver = thread::spawn(move || {
            loop {
                let (state, shutdown) = inbox.take();
                // A driver may use up a pending token while it writes.
                thread::park_timeout(std::time::Duration::ZERO);
                seen.send(state.0).expect("the test outlives the receiver");
                if shutdown {
                    break;
                }
            }
        });
        let send = |state, flags| {
            if mailbox.post(State(state), flags) {
                receiver.thread().unpark();
            }
        };
        let wait_for = |state| {
            let mut last = 0;
            while last != state {
                let next = progress
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .expect("the receiver should not miss a state");
                assert!(next > last, "states arrive in order");
                last = next;
            }
        };
        for round in 0..ROUNDS {
            // Vary the burst so posts land before, during and after parking.
            let burst = round % 4 + 1;
            for state in 1..=burst {
                send(state, 0);
            }
            wait_for(burst);
        }
        send(1, MAIL_SHUTDOWN);
        wait_for(1);
        receiver.join().expect("the receiver should stop");
    }

    #[test]
    fn compact_state_keeps_light_domains_independent() {
        assert_eq!(std::mem::size_of::<State>(), 4);

        let mut state = State::default();
        state.set_cabinet(CabinetLight::BassRight, true);
        state.set_button(Player::P1, ButtonLight::Left, true);
        state.set_menu_button(Player::P2, ButtonLight::Select, true);

        assert!(state.cabinet(CabinetLight::BassRight));
        assert!(!state.cabinet(CabinetLight::BassLeft));
        assert!(state.button(Player::P1, ButtonLight::Left));
        assert!(!state.menu_button(Player::P1, ButtonLight::Left));
        assert!(state.menu_button(Player::P2, ButtonLight::Select));

        state.set_button(Player::P1, ButtonLight::Left, false);
        assert!(!state.button(Player::P1, ButtonLight::Left));
        assert!(state.cabinet(CabinetLight::BassRight));
        assert!(state.menu_button(Player::P2, ButtonLight::Select));
    }

    #[test]
    fn gameplay_pad_lights_use_selected_source() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_mode(Mode::Gameplay);
        lights.set_button_pressed(Player::P1, ButtonLight::Left, true);
        lights.blink_button(Player::P1, ButtonLight::Right);

        let input = lights.build_state(0.0);
        assert!(input.button(Player::P1, ButtonLight::Left));
        assert!(!input.button(Player::P1, ButtonLight::Right));
        assert_eq!(
            lights.chart_directions(),
            [[false, false, false, true], [false; 4]]
        );

        lights.set_gameplay_pad_lights(GameplayPadLightMode::Chart);
        let chart = lights.build_state(0.0);
        assert!(!chart.button(Player::P1, ButtonLight::Left));
        assert!(chart.button(Player::P1, ButtonLight::Right));
    }

    #[test]
    fn chart_lights_only_suppress_physical_directions() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_mode(Mode::Gameplay);
        lights.set_gameplay_pad_lights(GameplayPadLightMode::Chart);
        lights.set_button_pressed(Player::P1, ButtonLight::Left, true);
        lights.set_button_pressed(Player::P1, ButtonLight::Start, true);
        lights.set_menu_button_pressed(Player::P2, ButtonLight::Up, true);

        let state = lights.build_state(0.0);
        assert!(!state.button(Player::P1, ButtonLight::Left));
        assert!(state.button(Player::P1, ButtonLight::Start));
        assert!(state.menu_button(Player::P2, ButtonLight::Up));

        lights.clear_button_pressed();
        let cleared = lights.build_state(0.0);
        assert!(!cleared.button(Player::P1, ButtonLight::Start));
        assert!(!cleared.menu_button(Player::P2, ButtonLight::Up));
    }

    #[test]
    fn clearing_blinks_cancels_disabled_output_transients() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_mode(Mode::Gameplay);
        lights.set_gameplay_pad_lights(GameplayPadLightMode::Chart);
        lights.blink_cabinet(CabinetLight::MarqueeUpperLeft);
        lights.blink_button(Player::P1, ButtonLight::Right);
        assert!(
            lights
                .build_state(0.0)
                .cabinet(CabinetLight::MarqueeUpperLeft)
        );
        assert!(
            lights
                .build_state(0.0)
                .button(Player::P1, ButtonLight::Right)
        );

        lights.clear_blinks();
        let cleared = lights.build_state(0.0);
        assert!(!cleared.cabinet(CabinetLight::MarqueeUpperLeft));
        assert!(!cleared.button(Player::P1, ButtonLight::Right));
    }

    #[test]
    fn menu_lights_do_not_drive_pad_outputs() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_mode(Mode::MenuStartAndDirections);
        lights.set_joined([true, false]);

        let pulse_on = lights.build_state(0.0);
        assert!(pulse_on.menu_button(Player::P1, ButtonLight::Start));
        assert!(pulse_on.menu_button(Player::P1, ButtonLight::Left));
        assert!(pulse_on.menu_button(Player::P2, ButtonLight::Start));
        assert!(!pulse_on.menu_button(Player::P2, ButtonLight::Left));
        assert!(!pulse_on.button(Player::P1, ButtonLight::Start));
        assert!(!pulse_on.button(Player::P1, ButtonLight::Left));

        let pulse_off = lights.build_state(0.3);
        assert!(!pulse_off.menu_button(Player::P1, ButtonLight::Start));
        assert!(!pulse_off.menu_button(Player::P1, ButtonLight::Left));
    }

    #[test]
    fn physical_pad_presses_light_pads_in_menu() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_mode(Mode::MenuStartAndDirections);
        lights.set_button_pressed(Player::P1, ButtonLight::Left, true);

        let state = lights.build_state(0.3);
        assert!(state.button(Player::P1, ButtonLight::Left));
        assert!(!state.menu_button(Player::P1, ButtonLight::Left));
    }

    #[test]
    fn test_auto_cycle_lights_fixed_outputs() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.set_test_auto_cycle();
        lights.set_button_pressed(Player::P2, ButtonLight::Start, true);

        let first = lights.build_state(0.0);
        assert!(first.cabinet(CabinetLight::MarqueeUpperLeft));
        assert!(first.button(Player::P1, ButtonLight::Left));
        assert!(!first.button(Player::P2, ButtonLight::Start));

        lights.tick(1.0, 0.0);
        let second = lights.state_snapshot();
        assert!(second.cabinet(CabinetLight::MarqueeUpperRight));
        assert!(second.button(Player::P1, ButtonLight::Down));
    }

    #[test]
    fn test_manual_cycle_steps_outputs() {
        let mut lights = Manager::new(
            DriverKind::Off,
            DEFAULT_LITBOARD_PORT,
            PacDriveLightOrdering::default(),
        );
        lights.step_test_cabinet(1);
        lights.step_test_button(4);

        let state = lights.build_state(0.0);
        assert!(state.cabinet(CabinetLight::MarqueeUpperRight));
        assert!(state.button(Player::P1, ButtonLight::Start));
    }
}
