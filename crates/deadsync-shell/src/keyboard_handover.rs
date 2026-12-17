//! Splits keyboard keys between evdev and window events, also while evdev
//! takes keys over or hands them back.

use deadlib_input_native::UnixKeyboardOwner;
use deadlib_platform::input::{KeyCode, RawKeyboardEvent};

// Longest a window event may trail the evdev read of the same key.
const SETTLE_NANOS: u64 = 250_000_000;

/// evdev drops keys it doesn't own as it reads them, but window events carry
/// no usable timestamp. A window key from around a switch may have come
/// through evdev as well, so until window events have moved past the switch
/// window presses are dropped and only releases of held keys pass.
#[derive(Default)]
pub(crate) struct KeyboardHandover {
    owner: UnixKeyboardOwner,
    // Host nanos at which the last two window pumps started, oldest first.
    pumps: [u64; 2],
    // Window events may still hold keys from before the last switch.
    settling: bool,
    held: Vec<KeyCode>,
}

impl KeyboardHandover {
    /// Before the event loop reads window events again.
    pub(crate) fn pump_starting(&mut self, now_nanos: u64) {
        self.pumps = [self.pumps[1], now_nanos];
    }

    /// After window events are read, before any event of the batch.
    pub(crate) fn begin_batch(&mut self, owner: UnixKeyboardOwner) {
        self.owner = owner;
        // A pump starting SETTLE after the switch reads every window key from
        // before it, so batches after that pump's own are clean.
        self.settling = owner.since_nanos != 0
            && self.pumps[0] < owner.since_nanos.saturating_add(SETTLE_NANOS);
    }

    /// Whether to handle a key from evdev, which only sends keys it owns.
    pub(crate) fn evdev_key(&mut self, key: &RawKeyboardEvent) -> bool {
        // Window events may have delivered this edge of a key held across the
        // switch already.
        if self.settling && !key.repeat && key.pressed == self.held.contains(&key.code) {
            return false;
        }
        self.track(key);
        true
    }

    /// Whether to handle a key from window events.
    pub(crate) fn window_key(&mut self, key: &RawKeyboardEvent) -> bool {
        if !self.settling {
            if self.owner.evdev {
                return false;
            }
            self.track(key);
            return true;
        }
        // Losing a press beats doubling it; letting go of held keys keeps
        // any from sticking.
        !key.pressed && self.release(key.code)
    }

    /// When live input is cleared, as releases stop arriving.
    pub(crate) fn clear(&mut self) {
        self.held.clear();
    }

    fn track(&mut self, key: &RawKeyboardEvent) {
        if !key.pressed {
            self.release(key.code);
        } else if !key.repeat && !self.held.contains(&key.code) {
            self.held.push(key.code);
        }
    }

    fn release(&mut self, code: KeyCode) -> bool {
        let idx = self.held.iter().position(|held| *held == code);
        if let Some(idx) = idx {
            self.held.swap_remove(idx);
        }
        idx.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const MS: u64 = 1_000_000;

    fn key(code: KeyCode, pressed: bool) -> RawKeyboardEvent {
        RawKeyboardEvent {
            code,
            pressed,
            repeat: false,
            timestamp: Instant::now(),
            host_nanos: 0,
        }
    }

    fn owner(evdev: bool, since_nanos: u64) -> UnixKeyboardOwner {
        UnixKeyboardOwner { evdev, since_nanos }
    }

    // One event loop pass: the pump starts at `pump`, then a batch begins.
    fn pass(gate: &mut KeyboardHandover, pump: u64, owner: UnixKeyboardOwner) {
        gate.pump_starting(pump);
        gate.begin_batch(owner);
    }

    fn settled(evdev: bool) -> KeyboardHandover {
        let mut gate = KeyboardHandover::default();
        pass(&mut gate, 1000 * MS, owner(evdev, 0));
        gate
    }

    #[test]
    fn window_keys_pass_before_any_batch() {
        let mut gate = KeyboardHandover::default();
        assert!(gate.window_key(&key(KeyCode::KeyA, true)));
        assert!(gate.window_key(&key(KeyCode::KeyA, false)));
    }

    #[test]
    fn steady_owner_gets_every_key() {
        let mut gate = settled(false);
        assert!(gate.window_key(&key(KeyCode::KeyA, true)));
        assert!(gate.window_key(&key(KeyCode::KeyA, false)));
        // Releases of keys pressed before focus still reach the game.
        assert!(gate.window_key(&key(KeyCode::KeyB, false)));

        let mut gate = settled(true);
        assert!(!gate.window_key(&key(KeyCode::KeyA, true)));
        assert!(!gate.window_key(&key(KeyCode::KeyA, false)));
        assert!(gate.evdev_key(&key(KeyCode::KeyA, true)));
        assert!(gate.evdev_key(&key(KeyCode::KeyA, true)));
        assert!(gate.evdev_key(&key(KeyCode::KeyA, false)));
    }

    #[test]
    fn window_release_late_for_evdev_still_lets_go() {
        let mut gate = settled(false);
        assert!(gate.window_key(&key(KeyCode::ControlLeft, true)));
        // evdev takes over before the queued release is handled.
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        assert!(gate.window_key(&key(KeyCode::ControlLeft, false)));
        assert!(!gate.window_key(&key(KeyCode::ControlLeft, false)));
        assert!(!gate.window_key(&key(KeyCode::KeyA, true)));
        assert!(gate.evdev_key(&key(KeyCode::KeyA, true)));
    }

    #[test]
    fn window_copy_of_an_evdev_tap_is_dropped() {
        let mut gate = settled(true);
        assert!(gate.evdev_key(&key(KeyCode::KeyA, true)));
        assert!(gate.evdev_key(&key(KeyCode::KeyA, false)));
        // evdev hands keys back while the window copies are still queued.
        pass(&mut gate, 1010 * MS, owner(false, 1005 * MS));
        assert!(!gate.window_key(&key(KeyCode::KeyA, true)));
        assert!(!gate.window_key(&key(KeyCode::KeyA, false)));
    }

    #[test]
    fn key_held_across_a_switch_is_pressed_and_released_once() {
        let mut gate = settled(true);
        assert!(gate.evdev_key(&key(KeyCode::KeyA, true)));
        pass(&mut gate, 1010 * MS, owner(false, 1005 * MS));
        assert!(!gate.window_key(&key(KeyCode::KeyA, true)));
        assert!(gate.window_key(&key(KeyCode::KeyA, false)));

        let mut gate = settled(false);
        assert!(gate.window_key(&key(KeyCode::KeyB, true)));
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        assert!(!gate.evdev_key(&key(KeyCode::KeyB, true)));
        let repeat = RawKeyboardEvent {
            repeat: true,
            ..key(KeyCode::KeyB, true)
        };
        assert!(gate.evdev_key(&repeat));
        assert!(gate.evdev_key(&key(KeyCode::KeyB, false)));
        assert!(!gate.window_key(&key(KeyCode::KeyB, false)));
    }

    #[test]
    fn release_held_across_a_switch_reaches_the_game_once() {
        let mut gate = settled(false);
        assert!(gate.window_key(&key(KeyCode::ControlLeft, true)));
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        assert!(gate.window_key(&key(KeyCode::ControlLeft, false)));
        assert!(!gate.evdev_key(&key(KeyCode::ControlLeft, false)));

        let mut gate = settled(false);
        assert!(gate.window_key(&key(KeyCode::ControlLeft, true)));
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        assert!(gate.evdev_key(&key(KeyCode::ControlLeft, false)));
        assert!(!gate.window_key(&key(KeyCode::ControlLeft, false)));
    }

    #[test]
    fn window_settles_after_a_pump_that_starts_late_enough() {
        let since = 1005 * MS;
        let mut gate = settled(true);
        pass(&mut gate, 1010 * MS, owner(false, since));
        // A pump just short of SETTLE after the switch can leave old keys.
        pass(&mut gate, since + SETTLE_NANOS - 1, owner(false, since));
        pass(
            &mut gate,
            since + SETTLE_NANOS + 50 * MS,
            owner(false, since),
        );
        assert!(!gate.window_key(&key(KeyCode::KeyA, true)));
        // The previous pump started late enough to read the rest.
        pass(
            &mut gate,
            since + SETTLE_NANOS + 60 * MS,
            owner(false, since),
        );
        assert!(gate.window_key(&key(KeyCode::KeyA, true)));
    }

    #[test]
    fn a_long_stall_does_not_settle_the_batch_it_delays() {
        let since = 1005 * MS;
        let mut gate = settled(true);
        // The game stalls past SETTLE; the pump after it reads old keys.
        pass(&mut gate, since + 2 * SETTLE_NANOS, owner(false, since));
        assert!(!gate.window_key(&key(KeyCode::KeyA, true)));
        pass(
            &mut gate,
            since + 2 * SETTLE_NANOS + MS,
            owner(false, since),
        );
        assert!(gate.window_key(&key(KeyCode::KeyA, true)));
    }

    #[test]
    fn cleared_keys_no_longer_pass_mid_switch() {
        let mut gate = settled(false);
        assert!(gate.window_key(&key(KeyCode::KeyA, true)));
        gate.clear();
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        assert!(!gate.window_key(&key(KeyCode::KeyA, false)));
    }
}
