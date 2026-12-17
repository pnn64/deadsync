//! Splits keyboard keys between evdev and window events, also while evdev
//! takes keys over or hands them back.

use deadlib_input_native::UnixKeyboardOwner;
use deadlib_platform::input::{KeyCode, RawKeyboardEvent};

// Longest a window event may trail the evdev read of the same key.
const SETTLE_NANOS: u64 = 250_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyState {
    Up,
    Down,
    // Held when evdev took over, so its release may still be in the window queue.
    Inherited,
}

/// evdev drops keys it doesn't own as it reads them, but window events carry
/// no usable timestamp. A window key from around a switch may have come
/// through evdev as well, so until window events have moved past the switch
/// window presses are dropped and only releases of held keys pass.
pub(crate) struct KeyboardHandover {
    owner: UnixKeyboardOwner,
    // Host nanos at which the last two window pumps started, oldest first.
    pumps: [u64; 2],
    // Window events may still hold keys from before the last switch.
    settling: bool,
    keys: [KeyState; KeyCode::COUNT],
}

impl Default for KeyboardHandover {
    fn default() -> Self {
        Self {
            owner: UnixKeyboardOwner::default(),
            pumps: [0; 2],
            settling: false,
            keys: [KeyState::Up; KeyCode::COUNT],
        }
    }
}

impl KeyboardHandover {
    /// Before the event loop reads window events again.
    pub(crate) fn pump_starting(&mut self, now_nanos: u64) {
        self.pumps = [self.pumps[1], now_nanos];
    }

    /// After window events are read, before any event of the batch.
    pub(crate) fn begin_batch(&mut self, owner: UnixKeyboardOwner) {
        if owner.evdev && owner != self.owner {
            for state in &mut self.keys {
                if *state == KeyState::Down {
                    *state = KeyState::Inherited;
                }
            }
        }
        self.owner = owner;
        // A pump starting SETTLE after the switch reads every window key from
        // before it, so batches after that pump's own are clean.
        self.settling = owner.since_nanos != 0
            && self.pumps[0] < owner.since_nanos.saturating_add(SETTLE_NANOS);
    }

    /// Whether to handle a key from evdev, which only sends keys it owns.
    pub(crate) fn evdev_key(&mut self, key: &RawKeyboardEvent) -> bool {
        // Even a duplicate down confirms evdev now owns this hold.
        let changed = self.track(key);
        !self.settling || key.repeat || changed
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
        // Native events arrive first. A queued window release must never
        // cancel a newer evdev press of the same key.
        !key.pressed
            && (!self.owner.evdev || self.keys[key.code as usize] == KeyState::Inherited)
            && self.track(key)
    }

    /// When live input is cleared, as releases stop arriving.
    pub(crate) fn clear(&mut self) {
        self.keys.fill(KeyState::Up);
    }

    /// Returns whether the key changed between up and down.
    fn track(&mut self, key: &RawKeyboardEvent) -> bool {
        if key.repeat {
            return false;
        }
        let state = &mut self.keys[key.code as usize];
        let was_down = *state != KeyState::Up;
        *state = if key.pressed {
            KeyState::Down
        } else {
            KeyState::Up
        };
        key.pressed != was_down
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
    fn queued_window_release_does_not_cancel_a_second_evdev_press() {
        let mut gate = settled(false);
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        let down = key(KeyCode::ControlLeft, true);
        let up = key(KeyCode::ControlLeft, false);

        // The desktop loop dispatches the evdev batch before its window copies.
        for edge in [&down, &up, &down] {
            assert!(gate.evdev_key(edge));
        }
        for edge in [&down, &up, &down] {
            assert!(!gate.window_key(edge));
        }
        assert!(gate.evdev_key(&up));
    }

    #[test]
    fn window_release_only_applies_to_the_hold_that_crossed_the_switch() {
        let mut gate = settled(false);
        let down = key(KeyCode::ArrowUp, true);
        let up = key(KeyCode::ArrowUp, false);
        assert!(gate.window_key(&down));
        let evdev = owner(true, 1005 * MS);
        pass(&mut gate, 1010 * MS, evdev);
        assert!(gate.evdev_key(&up));
        assert!(gate.evdev_key(&down));

        // A later batch can still contain the window copy of the first release.
        pass(&mut gate, 1030 * MS, evdev);
        assert!(!gate.window_key(&up));
        assert!(gate.evdev_key(&up));
    }

    #[test]
    fn evdev_repress_can_arrive_before_the_inherited_window_release() {
        let mut gate = settled(false);
        let down = key(KeyCode::ControlLeft, true);
        let up = key(KeyCode::ControlLeft, false);
        assert!(gate.window_key(&down));
        pass(&mut gate, 1010 * MS, owner(true, 1005 * MS));
        // Released just before takeover and pressed again just after it.
        assert!(!gate.evdev_key(&down));
        assert!(!gate.window_key(&up));
        assert!(gate.evdev_key(&up));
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
