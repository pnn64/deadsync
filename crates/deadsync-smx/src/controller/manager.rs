use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::controller::connection::{self, HidEnumerator, NativeEnumerator, PollHandle};
use crate::controller::device::{SmxDevice, SmxEvent, SmxInfo};
use crate::controller::protocol::{
    BYTES_PER_PAD_16, BYTES_PER_PAD_25, ENUMERATION_INTERVAL_SECONDS, LEGACY_LIGHTS_PAYLOAD_SIZE,
    LIGHTS_FRAME_INTERVAL, LIGHTS_LEGACY_COMMAND_DELAY, NUM_PANELS, PANEL_TEST_REFRESH_SECONDS,
    PLATFORM_STRIP_LEDS, SERIAL_SIZE, SMX_USB_PRODUCT_ID, SMX_USB_PRODUCT_STRING,
    SMX_USB_VENDOR_ID,
};

/// Panel-side diagnostic test modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PanelTestMode {
    Off = b'0',
    PressureTest = b'1',
}

/// A scheduled lights command for both pads.
struct PendingLightsCommand {
    send_at: Instant,
    pad_command: [[u8; 256]; 2], // max command size is 245 bytes
    pad_command_len: [usize; 2],
}

/// Manages the lifecycle of all connected StepManiaX devices.
pub struct SmxManager {
    shared: Arc<ManagerShared>,
    main_thread: Option<thread::JoinHandle<()>>,
    anim_thread: Mutex<Option<thread::JoinHandle<()>>>,
}

/// A running per-pad USB poll thread plus the flag used to stop it. The thread
/// owns its `PollHandle` and does blocking reads, so each pad's input is read
/// independently (one pad's blocking read never delays the other's).
struct PollThread {
    stop: Arc<AtomicBool>,
    handle: thread::JoinHandle<()>,
}

impl PollThread {
    /// Signals the thread to stop and waits for it to exit. The thread checks the
    /// flag after each read returns (within one read timeout), so this returns
    /// promptly; on a read error the thread is already exiting on its own.
    fn stop_and_join(self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.handle.join();
    }
}

/// State shared between the manager's threads and the public API.
struct ManagerShared {
    // Shutdown signal.
    shutdown: AtomicBool,
    wake: Condvar,
    // Protected state.
    state: Mutex<ManagerState>,
    // One USB poll thread per pad. Each thread owns its `PollHandle` and reads
    // its device with blocking reads, entirely off the `state` lock, so a slow
    // USB write on the main thread (which holds `state`) can't stall input reads,
    // and the two pads never block on each other. This collection is just the
    // thread/stop bookkeeping; the main thread touches it only briefly to spawn
    // on connect, reap on read error, swap on reorder, and join on shutdown.
    // Kept index-aligned with `state.devices`. Lock order is always `state` then
    // `poll_threads`.
    poll_threads: Mutex<[Option<PollThread>; 2]>,
    // Enumerator has its own lock so enumeration doesn't block USB polling.
    enumerator: Mutex<Box<dyn HidEnumerator>>,
    // Main-thread loop cadence (ms); atomic for lock-free access from threads.
    main_thread_sleep_ms: AtomicI32,
    // Animation state.
    animation: Mutex<crate::controller::lights::AnimationState>,
    anim_running: AtomicBool,
    anim_pause_until: Mutex<Option<Instant>>,
}

struct ManagerState {
    devices: [SmxDevice; 2],
    callback: Arc<dyn Fn(SmxEvent) + Send + Sync>,
    last_enumeration: Option<Instant>,

    // Panel test mode.
    panel_test_mode: PanelTestMode,
    last_sent_panel_test_mode: PanelTestMode,
    last_panel_test_sent_at: Option<Instant>,

    // Lights command queue.
    pending_lights: Vec<PendingLightsCommand>,
    delay_lights_until: Option<Instant>,

    // Input state tracking for change detection.
    last_input_state: [u16; 2],
    always_fire_input: bool,

    // Paths that failed to open (removed when the device disappears from enumeration).
    failed_paths: Vec<String>,

    // Optional user-pinned serial->slot assignment, index = desired slot
    // (0 = P1, 1 = P2). When both connected pads' serials are covered by this,
    // `correct_device_order` orders strictly by it (overriding the P1/P2 jumper);
    // otherwise it falls back to jumper-based ordering. `[None, None]` = no override.
    player_assignment: [Option<String>; 2],
}

/// Normalize a raw `SMX_CAPTURE_DIR` value: trim surrounding whitespace and
/// treat empty/whitespace-only as unset. On Windows `set VAR=path && app`
/// captures the trailing space before `&&` into the value, which otherwise
/// lands mid-path (".../dir \device_0.smxhid") and makes the capture file
/// unresolvable (os error 3, path not found).
fn capture_dir_from_value(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

impl SmxManager {
    /// Creates a manager using the real deadlib-hid enumerator.
    /// If `SMX_CAPTURE_DIR` is set, wraps it with a recording layer that writes
    /// `.smxhid` files directly into that directory (overwriting previous captures).
    pub fn start(
        callback: impl Fn(SmxEvent) + Send + Sync + 'static,
    ) -> Result<Self, crate::controller::error::SmxError> {
        let enumerator: Box<dyn HidEnumerator> = {
            let real = Box::new(NativeEnumerator::new()?);
            match std::env::var("SMX_CAPTURE_DIR") {
                Ok(raw) => match capture_dir_from_value(&raw) {
                    Some(dir) => Box::new(crate::controller::recorder::RecordingEnumerator::new(
                        real,
                        std::path::Path::new(dir),
                        false,
                    )),
                    None => real,
                },
                Err(_) => real,
            }
        };
        Ok(Self::new(enumerator, callback))
    }

    /// Creates a new manager with a custom enumerator and starts background threads.
    pub fn new(
        enumerator: Box<dyn HidEnumerator>,
        callback: impl Fn(SmxEvent) + Send + Sync + 'static,
    ) -> Self {
        let callback: Arc<dyn Fn(SmxEvent) + Send + Sync> = Arc::new(callback);

        let mut devices = [SmxDevice::new(0), SmxDevice::new(1)];
        for device in &mut devices {
            let cb = Arc::clone(&callback);
            device.set_update_callback(Box::new(move |event| cb(event)));
        }

        let state = ManagerState {
            devices,
            callback: Arc::clone(&callback),
            last_enumeration: None,
            panel_test_mode: PanelTestMode::Off,
            last_sent_panel_test_mode: PanelTestMode::Off,
            last_panel_test_sent_at: None,
            pending_lights: Vec::new(),
            delay_lights_until: None,
            last_input_state: [0; 2],
            always_fire_input: false,
            failed_paths: Vec::new(),
            player_assignment: [None, None],
        };

        let shared = Arc::new(ManagerShared {
            shutdown: AtomicBool::new(false),
            wake: Condvar::new(),
            state: Mutex::new(state),
            poll_threads: Mutex::new([None, None]),
            enumerator: Mutex::new(enumerator),
            main_thread_sleep_ms: AtomicI32::new(50),
            animation: Mutex::new(crate::controller::lights::AnimationState::new()),
            anim_running: AtomicBool::new(false),
            anim_pause_until: Mutex::new(None),
        });

        let shared_main = Arc::clone(&shared);
        let main_thread = thread::spawn(move || main_thread_loop(shared_main));

        // Per-pad poll threads are spawned on connect (see attempt_connections),
        // not here, since they each own a connection's read handle.

        Self {
            shared,
            main_thread: Some(main_thread),
            anim_thread: Mutex::new(None),
        }
    }

    /// Gets info for a pad (0 or 1).
    pub fn get_info(&self, pad: usize) -> SmxInfo {
        if pad > 1 {
            return SmxInfo::default();
        }
        let state = self.shared.state.lock().unwrap();
        state.devices[pad].get_info()
    }

    /// Gets the current input state for a pad.
    pub fn get_input_state(&self, pad: usize) -> u16 {
        if pad > 1 {
            return 0;
        }
        let state = self.shared.state.lock().unwrap();
        state.devices[pad].input_state()
    }

    /// Gets the current config for a pad.
    pub fn get_config(&self, pad: usize) -> Option<crate::controller::config::SmxConfig> {
        if pad > 1 {
            return None;
        }
        let state = self.shared.state.lock().unwrap();
        state.devices[pad].get_config()
    }

    /// Sets config for a pad.
    pub fn set_config(&self, pad: usize, config: crate::controller::config::SmxConfig) {
        if pad > 1 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        state.devices[pad].set_config(config);
    }

    /// Sets the main-thread loop cadence (milliseconds), which paces lifecycle
    /// work: enumeration, command writes, lights, and config/sensor responses.
    ///
    /// Input reads are no longer paced by a poll interval: each pad's poll thread
    /// blocks on the device and wakes the instant a report arrives, so there is no
    /// USB poll rate to tune.
    pub fn set_main_thread_sleep_ms(&self, main_thread_ms: i32) {
        self.shared
            .main_thread_sleep_ms
            .store(main_thread_ms, Ordering::Relaxed);
    }

    /// Re-enables automatic panel lighting on both pads.
    pub fn reenable_auto_lights(&self) {
        for pad in 0..2 {
            self.reenable_auto_lights_for_pad(pad);
        }
    }

    /// Re-enables automatic panel lighting on a single pad, leaving the other
    /// pad's lighting (and any frame queued for it) untouched.
    ///
    /// Drops `pad`'s share of every queued lights frame first: a frame already
    /// pending would otherwise land after the command below and immediately
    /// re-disable the auto-lighting we just asked for. The other pad's share of
    /// those same frames is preserved, so its animation neither stalls nor skips.
    pub fn reenable_auto_lights_for_pad(&self, pad: usize) {
        if pad >= 2 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        for cmd in &mut state.pending_lights {
            cmd.pad_command_len[pad] = 0;
        }
        if let Some(conn) = state.devices[pad].connection_mut() {
            // The main thread loop can have already moved a frame out of the staging
            // list above and into this pad's own connection queue before we got the
            // lock; drop it there too, or a queued frame still lands and immediately
            // re-disables the lighting we're enabling.
            conn.drop_queued_lights();
            conn.send_command(b"S 1\n", None);
        }
    }

    /// Sets panel test mode on all pads.
    pub fn set_panel_test_mode(&self, mode: PanelTestMode) {
        let mut state = self.shared.state.lock().unwrap();
        state.panel_test_mode = mode;
        drop(state);
        self.shared.wake.notify_all();
    }

    /// Sets whether input callbacks fire on every packet.
    pub fn set_input_state_mode(&self, always_fire: bool) {
        let mut state = self.shared.state.lock().unwrap();
        state.always_fire_input = always_fire;
        for device in &state.devices {
            if let Some(conn) = device.connection() {
                conn.set_always_fire_input(always_fire);
            }
        }
    }

    /// Pin pad serials to player slots (`p1_serial` -> slot 0, `p2_serial` -> slot 1),
    /// overriding the hardware P1/P2 jumper when ordering the two slots.
    ///
    /// The override only takes effect when both connected pads' serials are the two
    /// given serials; otherwise (no override, a single pad, or an unrecognized serial)
    /// ordering falls back to the jumper. Passing `None, None` clears the override.
    ///
    /// Applies immediately: if the two connected pads are in the wrong slots they are
    /// swapped now, and `Connected`/`ConfigUpdated` events are fired for the affected
    /// slots so listeners re-read per-slot identity — no reconnect required.
    pub fn set_player_assignment(&self, p1_serial: Option<String>, p2_serial: Option<String>) {
        let mut state = self.shared.state.lock().unwrap();
        state.player_assignment = [p1_serial, p2_serial];
        if correct_device_order(&self.shared, &mut state) {
            for i in 0..2 {
                if state.devices[i].is_connected() {
                    let info = state.devices[i].get_info();
                    (state.callback)(SmxEvent::Connected { pad: i, info });
                    (state.callback)(SmxEvent::ConfigUpdated { pad: i });
                }
            }
        }
        drop(state);
        self.shared.wake.notify_all();
    }

    /// Assigns random serial numbers to devices that don't have one.
    pub fn set_serial_numbers(&self) {
        let mut state = self.shared.state.lock().unwrap();
        for device in &mut state.devices {
            let Some(conn) = device.connection_mut() else {
                continue;
            };
            let mut cmd = Vec::with_capacity(1 + SERIAL_SIZE + 1);
            cmd.push(b's');
            cmd.extend_from_slice(&generate_serial());
            cmd.push(b'\n');
            conn.send_command(&cmd, None);
        }
    }

    /// Sets platform edge LED strip colors (264 bytes: 2 pads × 44 LEDs × 3 RGB).
    pub fn set_platform_lights(&self, light_data: &[u8]) {
        if light_data.len() < PLATFORM_STRIP_LEDS * 3 * 2 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        for (pad, device) in state.devices.iter_mut().enumerate() {
            if !device.is_connected() {
                continue;
            }
            let Some(config) = device.get_config() else {
                continue;
            };
            if config.master_version < 4 {
                continue;
            }
            let offset = pad * PLATFORM_STRIP_LEDS * 3;
            let mut cmd = [0; 3 + PLATFORM_STRIP_LEDS * 3];
            cmd[..3].copy_from_slice(&[b'L', 0, PLATFORM_STRIP_LEDS as u8]);
            cmd[3..].copy_from_slice(&light_data[offset..offset + PLATFORM_STRIP_LEDS * 3]);
            let conn = device.connection_mut().unwrap();
            conn.send_command(&cmd, None);
        }
    }

    /// Sets panel LED colors for both pads.
    pub fn set_lights(&self, light_data: &[u8]) {
        self.set_lights_for_pads(light_data, [true; 2]);
    }

    /// Sets panel LED colors for the pads selected by `pads`.
    ///
    /// `light_data` always covers both pads (the same layout `set_lights`
    /// takes); a pad whose entry in `pads` is `false` has its slice ignored and
    /// receives no lights command at all. Because a pad returns to its firmware
    /// auto-lighting once it stops receiving lights commands, deselecting a pad
    /// hands its LEDs back rather than lighting it black. Use
    /// `reenable_auto_lights_for_pad` to skip the firmware's timeout.
    ///
    /// Both pads' commands are still queued together, so a frame sent to one pad
    /// never drifts out of phase with the other's.
    pub fn set_lights_for_pads(&self, light_data: &[u8], pads: [bool; 2]) {
        // Pause auto-animation when lights are set directly.
        if self.shared.anim_running.load(Ordering::Relaxed) {
            *self.shared.anim_pause_until.lock().unwrap() = Some(
                Instant::now()
                    + Duration::from_secs_f64(
                        crate::controller::protocol::ANIMATION_PAUSE_DURATION,
                    ),
            );
        }
        let mut state = self.shared.state.lock().unwrap();
        set_lights_inner(&mut state, light_data, pads);
        drop(state);
        self.shared.wake.notify_all();
    }

    /// Loads a GIF animation for a pad.
    pub fn load_animation(
        &self,
        gif_data: &[u8],
        pad: usize,
        lights_type: crate::controller::lights::LightsType,
    ) -> Result<(), &'static str> {
        let mut anim = self.shared.animation.lock().unwrap();
        anim.load(gif_data, pad, lights_type)
    }

    /// Enables or disables automatic animation playback at 30 FPS.
    pub fn set_animation_auto(&self, enable: bool) {
        if enable {
            if self.shared.anim_running.load(Ordering::Relaxed) {
                return; // Already running.
            }
            self.shared.anim_running.store(true, Ordering::Relaxed);
            let shared = Arc::clone(&self.shared);
            *self.anim_thread.lock().unwrap() =
                Some(thread::spawn(move || animation_thread_loop(shared)));
        } else {
            if !self.shared.anim_running.load(Ordering::Relaxed) {
                return; // Not running.
            }
            self.shared.anim_running.store(false, Ordering::Relaxed);
            if let Some(t) = self.anim_thread.lock().unwrap().take() {
                let _ = t.join();
            }
        }
    }

    /// Forces recalibration on a pad.
    pub fn force_recalibration(&self, pad: usize) {
        if pad > 1 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        state.devices[pad].force_recalibration();
    }

    /// Factory resets a pad.
    pub fn factory_reset(&self, pad: usize) {
        if pad > 1 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        state.devices[pad].factory_reset();
    }

    /// Sends a raw command to a pad. Used for animation upload and other low-level operations.
    /// This is not part of the stable public API.
    #[doc(hidden)]
    pub fn send_command(
        &self,
        pad: usize,
        cmd: &[u8],
        callback: Option<crate::controller::connection::CommandCallback>,
    ) {
        if pad > 1 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        if let Some(conn) = state.devices[pad].connection_mut() {
            conn.send_command(cmd, callback);
        }
    }

    /// Sets sensor test mode for a pad.
    pub fn set_test_mode(&self, pad: usize, mode: crate::controller::device::SensorTestMode) {
        if pad > 1 {
            return;
        }
        let mut state = self.shared.state.lock().unwrap();
        state.devices[pad].set_sensor_test_mode(mode);
    }

    /// Gets sensor test data for a pad.
    pub fn get_test_data(&self, pad: usize) -> Option<crate::controller::device::SensorTestData> {
        if pad > 1 {
            return None;
        }
        let state = self.shared.state.lock().unwrap();
        state.devices[pad].get_test_data().cloned()
    }
}

impl Drop for SmxManager {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Relaxed);
        self.shared.anim_running.store(false, Ordering::Relaxed);
        self.shared.wake.notify_all();
        if let Some(t) = self.anim_thread.lock().unwrap().take() {
            let _ = t.join();
        }
        if let Some(t) = self.main_thread.take() {
            let _ = t.join();
        }
        // Stop and join the per-pad poll threads. They observe `shutdown` after
        // their current read returns (within one read timeout). Collect them out
        // of the lock first so the joins don't hold it.
        let threads: Vec<PollThread> = {
            let mut guard = self.shared.poll_threads.lock().unwrap();
            guard.iter_mut().filter_map(Option::take).collect()
        };
        for thread in threads {
            thread.stop_and_join();
        }
    }
}

// ─── Threading ───────────────────────────────────────────────────────────────

/// One USB poll thread per connected pad. Owns the connection's `PollHandle` and
/// blocks on the device, so the thread wakes the instant a report arrives and the
/// two pads read fully independently. Exits when told to stop, on global
/// shutdown, or when its device hits a read error (the main thread then closes
/// the device and reaps this thread).
fn pad_poll_loop(poll: PollHandle, stop: Arc<AtomicBool>, shared: Arc<ManagerShared>) {
    while !stop.load(Ordering::Relaxed) && !shared.shutdown.load(Ordering::Relaxed) {
        let buffered_report6 = poll.poll(crate::controller::protocol::POLL_READ_TIMEOUT_MS);
        // Input changes already fired via the inline callback; wake the main
        // thread only to process buffered Report 6 data or a read error promptly.
        if buffered_report6 || poll.has_read_error() {
            shared.wake.notify_all();
        }
        if poll.has_read_error() {
            break;
        }
    }
}

fn animation_thread_loop(shared: Arc<ManagerShared>) {
    let frame_duration = Duration::from_millis(33); // ~30 FPS

    while shared.anim_running.load(Ordering::Relaxed) && !shared.shutdown.load(Ordering::Relaxed) {
        let frame_start = Instant::now();

        // Check if paused (direct set_lights was called).
        let paused = shared
            .anim_pause_until
            .lock()
            .unwrap()
            .is_some_and(|until| Instant::now() < until);
        if paused {
            thread::sleep(frame_duration);
            continue;
        }

        // Get input states and build frame.
        let (input_states, has_animation) = {
            let state = shared.state.lock().unwrap();
            let _hold =
                crate::controller::profile::hold(crate::controller::profile::Site::AnimInputs);
            let inputs = [
                state.devices[0].input_state(),
                state.devices[1].input_state(),
            ];
            let has_anim = state.devices[0].is_connected() || state.devices[1].is_connected();
            (inputs, has_anim)
        };

        if !has_animation {
            thread::sleep(frame_duration);
            continue;
        }

        let frame = {
            let mut anim = shared.animation.lock().unwrap();
            anim.build_frame(input_states)
        };

        // Send lights (bypasses the pause logic by going directly to set_lights_inner).
        {
            let mut state = shared.state.lock().unwrap();
            let _hold =
                crate::controller::profile::hold(crate::controller::profile::Site::AnimLights);
            set_lights_inner(&mut state, &frame, [true; 2]);
        }
        shared.wake.notify_all();

        // Sleep for remainder of frame.
        let elapsed = frame_start.elapsed();
        if elapsed < frame_duration {
            thread::sleep(frame_duration - elapsed);
        }
    }
}

fn main_thread_loop(shared: Arc<ManagerShared>) {
    while !shared.shutdown.load(Ordering::Relaxed) {
        crate::controller::profile::maybe_report();
        // Attempt connections (releases state lock during enumeration).
        attempt_connections(&shared);

        let wait_ms = {
            let mut state = shared.state.lock().unwrap();
            let _hold =
                crate::controller::profile::hold(crate::controller::profile::Site::MainUpdate);

            let was_connected = [
                state.devices[0].is_connected(),
                state.devices[1].is_connected(),
            ];

            // Update devices.
            for (i, device) in state.devices.iter_mut().enumerate() {
                if let Err(e) = device.update() {
                    deadlib_log::error!("Device {i} error: {e}");
                    device.close();
                    // Reap this pad's poll thread. It set the read error and is
                    // already exiting, so the join returns promptly.
                    let thread = shared.poll_threads.lock().unwrap()[i].take();
                    if let Some(thread) = thread {
                        thread.stop_and_join();
                    }
                }
            }

            // Detect new connections and correct ordering.
            let just_connected_any = (!was_connected[0] && state.devices[0].is_connected())
                || (!was_connected[1] && state.devices[1].is_connected());

            let swapped = just_connected_any && correct_device_order(&shared, &mut state);

            let mut just_connected = [
                !was_connected[0] && state.devices[0].is_connected(),
                !was_connected[1] && state.devices[1].is_connected(),
            ];
            if swapped {
                just_connected = [
                    !was_connected[1] && state.devices[0].is_connected(),
                    !was_connected[0] && state.devices[1].is_connected(),
                ];
            }

            for (i, &connected) in just_connected.iter().enumerate() {
                if connected {
                    let info = state.devices[i].get_info();
                    (state.callback)(SmxEvent::Connected { pad: i, info });
                    (state.callback)(SmxEvent::ConfigUpdated { pad: i });
                }
            }

            // Detect input state changes (fired from USB thread via callback,
            // but also check here for devices that connected without the callback wired).
            for i in 0..2 {
                if state.devices[i].is_connected() {
                    let new_state = state.devices[i].input_state();
                    if new_state != state.last_input_state[i] {
                        state.last_input_state[i] = new_state;
                        // Already fired by PollHandle callback, skip duplicate.
                    }
                }
            }

            update_panel_test_mode(&mut state);
            send_pending_lights(&mut state);

            // Determine wait time.
            let mut wait = shared.main_thread_sleep_ms.load(Ordering::Relaxed).max(1) as u64;
            // Only wake early for the next light frame if we could actually send it.
            // If a previous frame is still un-sent on the wire (coalescing gate in
            // send_pending_lights), the frame here is past-due and would drive the
            // wait to ~0 and busy-spin; instead let the ack/poll notify wake us when
            // the connection drains.
            let lights_gated = (0..2).any(|pad| {
                state.devices[pad]
                    .connection()
                    .is_some_and(|c| c.has_unsent_lights())
            });
            if !lights_gated && let Some(next) = state.pending_lights.first() {
                let until = next.send_at.saturating_duration_since(Instant::now());
                let ms = until.as_millis() as u64 + 1;
                wait = wait.min(ms);
            }
            // While sensor test mode is active, wake exactly when the next sensor
            // request is due so polling holds its target rate (a coarse fixed
            // poll interval would round the period up, e.g. a 33ms target served
            // on 20ms ticks lands at 40ms => ~25Hz instead of ~30Hz).
            for device in &state.devices {
                if let Some(secs) = device.next_sensor_request_in_secs() {
                    let ms = (secs * 1000.0).ceil() as u64;
                    wait = wait.min(ms.max(1));
                }
            }
            wait
        };

        // Wait with condvar (releases lock implicitly since we dropped state above).
        let state = shared.state.lock().unwrap();
        let _ = shared
            .wake
            .wait_timeout(state, Duration::from_millis(wait_ms));
    }
}

// ─── Device Discovery ────────────────────────────────────────────────────────

fn attempt_connections(shared: &Arc<ManagerShared>) {
    // Check if we should enumerate (rate limit + slot availability).
    {
        let state = shared.state.lock().unwrap();
        let _hold =
            crate::controller::profile::hold(crate::controller::profile::Site::ConnectCheck);
        let has_slot =
            state.devices[0].connection().is_none() || state.devices[1].connection().is_none();
        if !has_slot {
            return;
        }
        let now = Instant::now();
        if let Some(last) = state.last_enumeration
            && now.duration_since(last).as_secs_f64() < ENUMERATION_INTERVAL_SECONDS
        {
            return;
        }
    }
    // State lock is released here — USB polling thread can run during enumeration.

    // Enumerate (potentially slow syscall, no lock held).
    let devs = {
        let enumerator = shared.enumerator.lock().unwrap();
        enumerator.enumerate(SMX_USB_VENDOR_ID, SMX_USB_PRODUCT_ID)
    };

    // Re-acquire state lock for connection setup.
    let mut state = shared.state.lock().unwrap();
    let _hold = crate::controller::profile::hold(crate::controller::profile::Site::ConnectSetup);
    state.last_enumeration = Some(Instant::now());

    // Clear failed paths that are no longer in the enumeration (device was unplugged).
    state
        .failed_paths
        .retain(|p| devs.iter().any(|d| d.path == *p));

    for dev_info in devs {
        if dev_info.path.is_empty() {
            continue;
        }

        if !dev_info.product.contains(SMX_USB_PRODUCT_STRING) {
            continue;
        }

        if state.failed_paths.contains(&dev_info.path) {
            continue;
        }

        let already_open = state
            .devices
            .iter()
            .any(|d| d.connection().is_some_and(|c| c.path() == dev_info.path));
        if already_open {
            continue;
        }

        let slot = state.devices.iter().position(|d| d.connection().is_none());
        let Some(slot_idx) = slot else {
            break;
        };

        deadlib_log::info!("Opening SMX device: {}", dev_info.path);
        // Open the path twice: a dedicated read handle for the poll thread and a
        // dedicated write handle for the main thread, so a read never waits
        // behind a blocking write. (macOS needs the macos-shared-device feature
        // for the second open; Linux/Windows already allow shared opens.)
        let devices = {
            let enumerator = shared.enumerator.lock().unwrap();
            // First (read) open. A failure here means the device can't be opened
            // at all, so mark the path failed to avoid re-open spam (original
            // behavior).
            let read_device = match enumerator.open(&dev_info.path) {
                Ok(d) => d,
                Err(e) => {
                    deadlib_log::error!("Error opening device {} (read): {e}", dev_info.path);
                    state.failed_paths.push(dev_info.path.clone());
                    continue;
                }
            };
            // Second (write) open. A failure here, after the read open already
            // succeeded, is most likely a transient race right after a
            // disconnect while the OS releases the prior handle. Don't mark the
            // path failed: drop the read handle and retry on the next
            // enumeration so a reconnect isn't lost permanently.
            let write_device = match enumerator.open(&dev_info.path) {
                Ok(d) => d,
                Err(e) => {
                    deadlib_log::warn!(
                        "Write-handle open failed for {} (read handle dropped, will retry): {e}",
                        dev_info.path
                    );
                    continue;
                }
            };
            (read_device, write_device)
        };
        let (read_device, write_device) = devices;

        let input_cb = {
            let callback = Arc::clone(&state.callback);
            let pad_index = state.devices[slot_idx].pad_index_shared();
            Some(Box::new(move |new_state: u16| {
                let pad = pad_index.load(std::sync::atomic::Ordering::Relaxed);
                (callback)(SmxEvent::InputState {
                    pad,
                    state: new_state,
                });
            }) as Box<dyn Fn(u16) + Send>)
        };

        // Wake the main loop the moment a command's packets are on the wire, so
        // the next command (lights stream pacing) isn't left waiting out the
        // loop interval. Weak: the writer thread must not keep the manager
        // alive (the CommandHandle that feeds it lives inside `shared.state`,
        // which would make that a cycle).
        let write_done_notify = {
            let weak = Arc::downgrade(shared);
            Some(Box::new(move || {
                if let Some(s) = weak.upgrade() {
                    s.wake.notify_all();
                }
            }) as Box<dyn Fn() + Send>)
        };

        match connection::open_connection(
            dev_info.path,
            read_device,
            write_device,
            input_cb,
            write_done_notify,
        ) {
            Ok((poll_handle, cmd_handle)) => {
                if state.always_fire_input {
                    cmd_handle.set_always_fire_input(true);
                }
                state.devices[slot_idx].set_connection(cmd_handle);

                // Spawn this pad's poll thread, handing it the read handle. The
                // slot is free (connection was None), so reap any stale entry
                // first to be safe, then store the new thread.
                let stop = Arc::new(AtomicBool::new(false));
                let thread_shared = Arc::clone(shared);
                let thread_stop = Arc::clone(&stop);
                let handle =
                    thread::spawn(move || pad_poll_loop(poll_handle, thread_stop, thread_shared));
                let mut threads = shared.poll_threads.lock().unwrap();
                if let Some(old) = threads[slot_idx].take() {
                    old.stop_and_join();
                }
                threads[slot_idx] = Some(PollThread { stop, handle });
            }
            Err(e) => {
                deadlib_log::error!("Error setting up connection: {e}");
            }
        }
    }
}

fn correct_device_order(shared: &ManagerShared, state: &mut ManagerState) -> bool {
    let info0 = state.devices[0].get_info();
    let info1 = state.devices[1].get_info();

    let should_swap = match override_should_swap(&state.player_assignment, &info0, &info1) {
        // User-pinned serial->slot assignment covers both pads: order by it,
        // ignoring the jumper (this is the only path that can order two pads
        // that share a jumper).
        Some(swap) => swap,
        // No applicable override: fall back to jumper-based ordering.
        None => {
            // If both connected with same player setting, can't determine order.
            if info0.connected && info1.connected && info0.is_player2 == info1.is_player2 {
                return false;
            }
            (info0.connected && info0.is_player2) || (info1.connected && !info1.is_player2)
        }
    };

    if should_swap {
        state.devices.swap(0, 1);
        // Keep poll threads index-aligned with devices. The threads keep reading
        // their own devices; only the slot bookkeeping swaps. Events still report
        // the right pad because the input callback reads the shared pad-index
        // atomic, updated by set_pad_index below. (Lock order: state → poll_threads.)
        shared.poll_threads.lock().unwrap().swap(0, 1);
        // Update pad indices so events report the correct pad number.
        state.devices[0].set_pad_index(0);
        state.devices[1].set_pad_index(1);
    }
    should_swap
}

/// Decide ordering from a user-pinned serial->slot assignment.
///
/// Returns `Some(should_swap)` when the assignment determines the order, or
/// `None` to defer to jumper ordering (no assignment set, or a connected pad's
/// serial isn't covered by the assignment).
///
/// - **Two pads connected:** only a full two-serial assignment forces an order
///   (the one case that can separate two pads sharing a jumper).
/// - **One pad connected:** a single-sided assignment relocates it to its pinned
///   slot, so a lone stage pinned to P2 moves to slot 1 (and one pinned to P1
///   moves to slot 0), regardless of its hardware jumper. This is how a single
///   pad is played as P2.
fn override_should_swap(
    assignment: &[Option<String>; 2],
    info0: &SmxInfo,
    info1: &SmxInfo,
) -> Option<bool> {
    let p1 = assignment[0].as_deref();
    let p2 = assignment[1].as_deref();
    if p1.is_none() && p2.is_none() {
        return None; // no assignment at all
    }
    match (info0.connected, info1.connected) {
        // Two pads: require the complete pair to force an order; a single pinned
        // side is ambiguous with two pads present, so defer to the jumper.
        (true, true) => {
            let (Some(p1), Some(p2)) = (p1, p2) else {
                return None;
            };
            let (s0, s1) = (info0.serial.as_str(), info1.serial.as_str());
            if s0 == p1 && s1 == p2 {
                Some(false) // already in the desired order
            } else if s0 == p2 && s1 == p1 {
                Some(true) // pads are swapped relative to the assignment
            } else {
                None // a serial isn't covered by the assignment -> jumper fallback
            }
        }
        // Lone pad in slot 0: keep it there if it's the P1 pad, move it to slot 1
        // if it's the P2 pad. An unassigned serial defers to the jumper.
        (true, false) => match info0.serial.as_str() {
            s if p1 == Some(s) => Some(false),
            s if p2 == Some(s) => Some(true),
            _ => None,
        },
        // Lone pad in slot 1: keep it there if it's the P2 pad, move it to slot 0
        // if it's the P1 pad.
        (false, true) => match info1.serial.as_str() {
            s if p2 == Some(s) => Some(false),
            s if p1 == Some(s) => Some(true),
            _ => None,
        },
        (false, false) => None,
    }
}

// ─── Panel Test Mode ─────────────────────────────────────────────────────────

fn update_panel_test_mode(state: &mut ManagerState) {
    let mode = state.panel_test_mode;
    let last = state.last_sent_panel_test_mode;

    if mode == last {
        if mode == PanelTestMode::Off {
            return;
        }
        if let Some(sent_at) = state.last_panel_test_sent_at
            && sent_at.elapsed().as_secs_f64() < PANEL_TEST_REFRESH_SECONDS
        {
            return;
        }
    }

    // When transitioning to active, send lights-off first.
    if last == PanelTestMode::Off && mode != PanelTestMode::Off {
        let mut cmd = Vec::with_capacity(2 + LEGACY_LIGHTS_PAYLOAD_SIZE);
        cmd.push(b'l');
        cmd.resize(1 + LEGACY_LIGHTS_PAYLOAD_SIZE, 0);
        cmd.push(b'\n');
        for device in &mut state.devices {
            if let Some(conn) = device.connection_mut() {
                conn.send_command(&cmd, None);
            }
        }
    }

    state.last_panel_test_sent_at = Some(Instant::now());
    state.last_sent_panel_test_mode = mode;

    let cmd = [b't', b' ', mode as u8, b'\n'];
    for device in &mut state.devices {
        if let Some(conn) = device.connection_mut() {
            conn.send_command(&cmd, None);
        }
    }
}

// ─── Lights ──────────────────────────────────────────────────────────────────

// Each enabled pad receives three commands. The first carries the
// inner 9 LEDs (black for a 16-LED source), then two outer 8-LED rows.
type LightCommands = ([[[u8; 256]; 2]; 3], [[usize; 2]; 3]);

fn pack_lights(light_data: &[u8], pads: [bool; 2]) -> LightCommands {
    let mut cmds = [[[0; 256]; 2]; 3];
    let mut lens = [[0; 2]; 3];
    let stride = light_data.len() / 2;
    let per_panel = stride / NUM_PANELS;
    let [inner, top, bottom] = &mut cmds;
    for (pad, enabled) in pads.into_iter().enumerate() {
        if !enabled {
            continue;
        }
        let data = &light_data[pad * stride..(pad + 1) * stride];
        for (p, pixels) in data.chunks_exact(per_panel).enumerate() {
            let row = 1 + p * 24;
            scale_into(&mut top[pad][row..row + 24], &pixels[..24]);
            scale_into(&mut bottom[pad][row..row + 24], &pixels[24..48]);
            if per_panel == 75 {
                let base = 1 + p * 27;
                scale_into(&mut inner[pad][base..base + 27], &pixels[48..]);
            }
        }
        for (i, (cmd, id, n)) in [
            (&mut inner[pad], b'4', 27),
            (&mut top[pad], b'2', 24),
            (&mut bottom[pad], b'3', 24),
        ]
        .into_iter()
        .enumerate()
        {
            cmd[0] = id;
            cmd[1 + NUM_PANELS * n] = b'\n';
            lens[i][pad] = 2 + NUM_PANELS * n;
        }
    }
    (cmds, lens)
}

#[inline]
fn scale_into(out: &mut [u8], input: &[u8]) {
    const TABLE: [u8; 256] = {
        let mut values = [0; 256];
        let mut i = 0;
        while i < 256 {
            values[i] = super::lights::scale_color(i as u8);
            i += 1;
        }
        values
    };
    for (dst, &src) in out.iter_mut().zip(input) {
        *dst = TABLE[usize::from(src)]
    }
}

#[allow(clippy::needless_range_loop)]
/// Builds and queues the lights commands for the pads selected by `pads`.
///
/// A deselected pad keeps `cmd_lens` at zero, which becomes `pad_command_len == 0`
/// on the queued frame; `send_pending_lights` skips any pad whose length is zero,
/// so nothing reaches it and its firmware auto-lighting resumes. The selected pad's
/// commands still share the frame, keeping the two pads in phase.
fn set_lights_inner(state: &mut ManagerState, light_data: &[u8], pads: [bool; 2]) {
    if state.panel_test_mode != PanelTestMode::Off {
        return;
    }

    if light_data.len() != 2 * BYTES_PER_PAD_16 && light_data.len() != 2 * BYTES_PER_PAD_25 {
        return;
    }
    let (cmds, cmd_lens) = pack_lights(light_data, pads);

    // Rate limiting: replace last 3 pending if full, otherwise append.
    let now = Instant::now();

    if state.pending_lights.len() < 3 {
        let send_at = state.delay_lights_until.unwrap_or(now).max(now);

        let mut is_v4 = false;
        let mut any_connected = false;
        let mut has_config = [false; 2];
        let mut configs = [None, None];
        for pad in 0..2 {
            if let Some(cfg) = state.devices[pad].get_config() {
                has_config[pad] = true;
                any_connected = true;
                if cfg.master_version >= 4 {
                    is_v4 = true;
                }
                configs[pad] = Some(cfg);
            }
        }

        if !any_connected {
            return;
        }

        let mut times = [send_at; 3];
        if !is_v4 {
            times[1] = send_at;
            times[2] = send_at + Duration::from_secs_f64(LIGHTS_LEGACY_COMMAND_DELAY);
        }

        state.delay_lights_until = Some(send_at + Duration::from_secs_f64(LIGHTS_FRAME_INTERVAL));

        for time in times {
            state.pending_lights.push(PendingLightsCommand {
                send_at: time,
                pad_command: [[0; 256]; 2],
                pad_command_len: [0; 2],
            });
        }

        let base = state.pending_lights.len() - 3;
        for pad in 0..2 {
            if !has_config[pad] {
                continue;
            }
            let master_v = configs[pad].map_or(0, |c| c.master_version);
            if master_v >= 4 {
                state.pending_lights[base].pad_command[pad][..cmd_lens[0][pad]]
                    .copy_from_slice(&cmds[0][pad][..cmd_lens[0][pad]]);
                state.pending_lights[base].pad_command_len[pad] = cmd_lens[0][pad];
            }
            state.pending_lights[base + 1].pad_command[pad][..cmd_lens[1][pad]]
                .copy_from_slice(&cmds[1][pad][..cmd_lens[1][pad]]);
            state.pending_lights[base + 1].pad_command_len[pad] = cmd_lens[1][pad];
            state.pending_lights[base + 2].pad_command[pad][..cmd_lens[2][pad]]
                .copy_from_slice(&cmds[2][pad][..cmd_lens[2][pad]]);
            state.pending_lights[base + 2].pad_command_len[pad] = cmd_lens[2][pad];
        }
    } else {
        // Replace last 3.
        let base = state.pending_lights.len() - 3;
        for pad in 0..2 {
            let Some(cfg) = state.devices[pad].get_config() else {
                continue;
            };
            if cfg.master_version >= 4 {
                state.pending_lights[base].pad_command[pad][..cmd_lens[0][pad]]
                    .copy_from_slice(&cmds[0][pad][..cmd_lens[0][pad]]);
                state.pending_lights[base].pad_command_len[pad] = cmd_lens[0][pad];
            } else {
                state.pending_lights[base].pad_command_len[pad] = 0;
            }
            state.pending_lights[base + 1].pad_command[pad][..cmd_lens[1][pad]]
                .copy_from_slice(&cmds[1][pad][..cmd_lens[1][pad]]);
            state.pending_lights[base + 1].pad_command_len[pad] = cmd_lens[1][pad];
            state.pending_lights[base + 2].pad_command[pad][..cmd_lens[2][pad]]
                .copy_from_slice(&cmds[2][pad][..cmd_lens[2][pad]]);
            state.pending_lights[base + 2].pad_command_len[pad] = cmd_lens[2][pad];
        }
    }
}

fn send_pending_lights(state: &mut ManagerState) {
    // Bound the light backlog: don't hand a new frame to the per-connection
    // command queue while a previous frame is still unsent there. Lights are
    // last-writer-wins state, so the newest frame stays in pending_lights (which
    // coalesces) until the connections drain. Without this, light frames pile up
    // behind the prioritized sensor request and flush late (panels go dark mid
    // song, then dump on exit).
    let lights_in_flight = (0..2).any(|pad| {
        state.devices[pad]
            .connection()
            .is_some_and(|c| c.has_unsent_lights())
    });
    if lights_in_flight {
        return;
    }

    let now = Instant::now();
    let mut consumed = 0;

    while consumed < state.pending_lights.len() {
        if state.pending_lights[consumed].send_at > now {
            break;
        }
        let cmd = &state.pending_lights[consumed];
        for pad in 0..2 {
            if cmd.pad_command_len[pad] > 0
                && let Some(conn) = state.devices[pad].connection_mut()
            {
                conn.send_command_lights(&cmd.pad_command[pad][..cmd.pad_command_len[pad]]);
            }
        }
        consumed += 1;
    }

    if consumed > 0 {
        state.pending_lights.drain(..consumed);
    }
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

fn generate_serial() -> [u8; SERIAL_SIZE] {
    let mut serial = [0u8; SERIAL_SIZE];
    // Use system time as entropy source for serial assignment.
    // This doesn't need to be cryptographically secure — just unique per device.
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut state = seed as u64;
    for byte in &mut serial {
        // xorshift64
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    serial
}

#[cfg(test)]
mod tests {
    use super::{capture_dir_from_value, override_should_swap};
    use crate::controller::device::SmxInfo;

    #[test]
    fn capture_dir_trims_and_rejects_empty() {
        // The whole point: a trailing space (the `set VAR=path && app` gotcha)
        // is stripped so the capture path stays resolvable.
        assert_eq!(
            capture_dir_from_value("C:\\tmp\\smx-capture "),
            Some("C:\\tmp\\smx-capture")
        );
        assert_eq!(capture_dir_from_value("  /tmp/cap  "), Some("/tmp/cap"));
        assert_eq!(capture_dir_from_value("/tmp/cap"), Some("/tmp/cap"));
        // Empty or whitespace-only means "not set": no recording.
        assert_eq!(capture_dir_from_value(""), None);
        assert_eq!(capture_dir_from_value("   "), None);
    }

    fn info(connected: bool, is_player2: bool, serial: &str) -> SmxInfo {
        SmxInfo {
            connected,
            is_player2,
            has_serial_number: true,
            serial: serial.to_string(),
            firmware_version: 5,
        }
    }

    fn assignment(p1: &str, p2: &str) -> [Option<String>; 2] {
        [Some(p1.to_string()), Some(p2.to_string())]
    }

    #[test]
    fn no_override_defers_to_jumper() {
        let none: [Option<String>; 2] = [None, None];
        let a = info(true, false, "aaaa");
        let b = info(true, true, "bbbb");
        assert_eq!(override_should_swap(&none, &a, &b), None);
    }

    #[test]
    fn override_already_in_order_no_swap() {
        let asn = assignment("aaaa", "bbbb");
        // slot0 = P1 serial, slot1 = P2 serial -> already correct.
        let a = info(true, false, "aaaa");
        let b = info(true, true, "bbbb");
        assert_eq!(override_should_swap(&asn, &a, &b), Some(false));
    }

    #[test]
    fn override_reversed_requests_swap() {
        let asn = assignment("aaaa", "bbbb");
        // slot0 holds the P2 serial, slot1 the P1 serial -> swap.
        let a = info(true, true, "bbbb");
        let b = info(true, false, "aaaa");
        assert_eq!(override_should_swap(&asn, &a, &b), Some(true));
    }

    #[test]
    fn override_orders_two_same_jumper_pads() {
        // The key new capability: both pads report the same jumper (both P1),
        // which the jumper path can't order, but the override still does.
        let asn = assignment("aaaa", "bbbb");
        let reversed_a = info(true, false, "bbbb");
        let reversed_b = info(true, false, "aaaa");
        assert_eq!(
            override_should_swap(&asn, &reversed_a, &reversed_b),
            Some(true)
        );

        let ordered_a = info(true, false, "aaaa");
        let ordered_b = info(true, false, "bbbb");
        assert_eq!(
            override_should_swap(&asn, &ordered_a, &ordered_b),
            Some(false)
        );
    }

    #[test]
    fn lone_pad_unassigned_serial_defers_to_jumper() {
        // A lone pad whose serial isn't in the assignment follows its jumper.
        let asn = assignment("aaaa", "bbbb");
        let other = info(true, false, "cccc");
        let empty = info(false, false, "");
        assert_eq!(override_should_swap(&asn, &other, &empty), None);
        assert_eq!(override_should_swap(&asn, &empty, &other), None);
    }

    #[test]
    fn lone_pad_pinned_to_p2_relocates_to_slot1() {
        // The single-pad-as-P2 case: a lone P1-jumpered pad assigned to P2 (only
        // the P2 serial set) must move from slot 0 to slot 1.
        let p2_only: [Option<String>; 2] = [None, Some("aaaa".to_string())];
        let a = info(true, false, "aaaa"); // jumper P1, connected at slot 0
        let empty = info(false, false, "");
        assert_eq!(override_should_swap(&p2_only, &a, &empty), Some(true));
        // Already at slot 1 (e.g. after a prior relocate): stay put.
        assert_eq!(override_should_swap(&p2_only, &empty, &a), Some(false));
    }

    #[test]
    fn lone_pad_pinned_to_p1_stays_at_slot0() {
        let p1_only: [Option<String>; 2] = [Some("aaaa".to_string()), None];
        let a = info(true, true, "aaaa"); // jumper P2, but pinned to P1
        let empty = info(false, false, "");
        assert_eq!(override_should_swap(&p1_only, &a, &empty), Some(false));
        // Lone pad at slot 1 pinned to P1 -> relocate to slot 0.
        assert_eq!(override_should_swap(&p1_only, &empty, &a), Some(true));
    }

    #[test]
    fn unknown_serial_defers_to_jumper() {
        // One connected pad's serial isn't part of the assignment (e.g. a freshly
        // swapped-in pad) -> fall back to jumper ordering.
        let asn = assignment("aaaa", "bbbb");
        let a = info(true, false, "aaaa");
        let other = info(true, true, "cccc");
        assert_eq!(override_should_swap(&asn, &a, &other), None);
    }

    #[test]
    fn partial_assignment_defers_to_jumper() {
        // Only one slot pinned -> not a complete override, defer to jumper.
        let half: [Option<String>; 2] = [Some("aaaa".to_string()), None];
        let a = info(true, false, "aaaa");
        let b = info(true, true, "bbbb");
        assert_eq!(override_should_swap(&half, &a, &b), None);
    }
}
