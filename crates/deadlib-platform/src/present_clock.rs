//! When a frame reaches the screen.
//!
//! Displays refresh on a fixed vblank grid, which the OS reports in host time
//! (`host_time`). A frame starts scanning out at the first vblank after it is
//! ready, and while the frame rate holds it is ready a steady time after its
//! update: rendering, the present queue and any compositor each take their
//! usual time. So each frame is predicted to reach the screen at the first
//! vblank at or after its update time plus a delay learned from the frames
//! already shown.
//!
//! The OS's own reports of when frames reached the screen are the truth to
//! learn from where it gives them (Wayland's presentation-time protocol).
//! Under KWin they put 99.8–100% of shown frames on their exact vblank, with
//! vsync on or off. Elsewhere a frame counts as shown at the first vblank
//! after its present returned. That cannot see a compositor's or a vsync
//! queue's delay, but replayed against DXGI frame statistics at 240 Hz it put
//! 99–100% of FIFO and borderless frames on their exact vblank.
//!
//! Without a vblank grid, a frame counts as on screen once it is ready: its
//! update time plus the recent update-to-shown time.

/// A display's vblank grid in host nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VblankGrid {
    /// A vblank near now; DWM reports the upcoming one.
    pub vblank_ns: u64,
    /// The refresh period.
    pub period_ns: u64,
}

impl VblankGrid {
    /// The first vblank at or after `at_ns`.
    #[inline]
    #[must_use]
    pub const fn next_vblank(self, at_ns: u64) -> u64 {
        let period = if self.period_ns == 0 {
            1
        } else {
            self.period_ns
        };
        if at_ns <= self.vblank_ns {
            self.vblank_ns - (self.vblank_ns - at_ns) / period * period
        } else {
            self.vblank_ns + (at_ns - self.vblank_ns).div_ceil(period) * period
        }
    }
}

/// The primary display's vblank grid, if the OS reports one.
#[must_use]
pub fn vblank_grid() -> Option<VblankGrid> {
    platform::vblank_grid()
}

/// Recent frames kept for learning.
const HISTORY: usize = 32;

/// Predicts when each frame reaches the screen from the frames before it.
#[derive(Clone, Debug)]
pub struct PresentClock {
    /// Update-to-shown times of recent frames.
    latency_ns: [u64; HISTORY],
    len: usize,
    next: usize,
    /// Whether the OS has reported a shown time. Present returns are only an
    /// estimate, so they stop counting once it has.
    reported: bool,
}

impl Default for PresentClock {
    fn default() -> Self {
        Self::new()
    }
}

impl PresentClock {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            latency_ns: [0; HISTORY],
            len: 0,
            next: 0,
            reported: false,
        }
    }

    /// Host time at which the frame updated at `update_ns` reaches the screen.
    #[must_use]
    pub fn predict(&self, update_ns: u64, grid: Option<VblankGrid>) -> u64 {
        match grid {
            Some(grid) => {
                grid.next_vblank(update_ns.saturating_add(self.fitted_latency(grid.period_ns)))
            }
            None => update_ns.saturating_add(self.median_latency()),
        }
    }

    /// Learns from a frame updated at `update_ns` whose present returned at
    /// `returned_ns`, taking it as shown at the next vblank. Ignored once the
    /// OS has reported a shown time.
    pub fn observe_returned(&mut self, update_ns: u64, returned_ns: u64, grid: Option<VblankGrid>) {
        if self.reported {
            return;
        }
        let returned_ns = returned_ns.max(update_ns);
        let shown_ns = grid.map_or(returned_ns, |grid| grid.next_vblank(returned_ns));
        self.push(shown_ns - update_ns);
    }

    /// Learns from the OS's report that the frame updated at `update_ns`
    /// reached the screen at `shown_ns`.
    pub fn observe_shown(&mut self, update_ns: u64, shown_ns: u64) {
        if !self.reported {
            self.reported = true;
            self.len = 0;
            self.next = 0;
        }
        self.push(shown_ns.saturating_sub(update_ns));
    }

    fn push(&mut self, latency_ns: u64) {
        self.latency_ns[self.next] = latency_ns;
        self.next = (self.next + 1) % HISTORY;
        self.len = (self.len + 1).min(HISTORY);
    }

    /// The update-to-shown delay that puts the most recent frames on the
    /// vblanks they were shown at.
    ///
    /// A frame shown `latency` after its update fits any delay in
    /// `(latency - period, latency]`, so frames whose latencies lie within
    /// one period of each other share a delay. The largest such group wins,
    /// which leaves out hitches. Within the range its frames share, the
    /// middle leaves the next frame's timing the most room either way.
    /// Replayed DXGI captures put 2.8–4.6% more frames on the wrong vblank
    /// when the range's top, the shortest latency, was used instead.
    fn fitted_latency(&self, period_ns: u64) -> u64 {
        let mut sorted = self.latency_ns;
        let recent = &mut sorted[..self.len];
        recent.sort_unstable();
        let (mut count, mut low, mut high) = (0, 0, 0);
        let mut end = 0;
        for start in 0..recent.len() {
            let limit = recent[start].saturating_add(period_ns);
            end = end.max(start);
            while end + 1 < recent.len() && recent[end + 1] < limit {
                end += 1;
            }
            if end + 1 - start > count {
                (count, low, high) = (end + 1 - start, recent[start], recent[end]);
            }
        }
        low.saturating_sub(period_ns.saturating_sub(high - low) / 2)
    }

    /// The median recent update-to-shown time.
    fn median_latency(&self) -> u64 {
        if self.len == 0 {
            return 0;
        }
        let mut sorted = self.latency_ns;
        let recent = &mut sorted[..self.len];
        recent.sort_unstable();
        recent[self.len / 2]
    }
}

/// The OS's reports of when frames drawn to a window reached the screen.
/// Wayland compositors report them through the presentation-time protocol;
/// other platforms report none yet.
pub struct PresentReports(Option<reports::Reports>);

impl Default for PresentReports {
    fn default() -> Self {
        Self::none()
    }
}

impl PresentReports {
    /// No reports, as for a platform without them.
    #[must_use]
    pub const fn none() -> Self {
        Self(None)
    }

    /// Reports for the frames drawn to `window`. On Wayland they share the
    /// window's display connection and keep the window alive.
    #[must_use]
    pub fn new(window: &std::sync::Arc<winit::window::Window>) -> Self {
        Self(reports::Reports::new(window))
    }

    /// Asks for a report on the next frame presented to the window, updated
    /// at `update_ns`. Call before presenting it.
    pub fn request(&mut self, update_ns: u64) {
        if let Some(reports) = &mut self.0 {
            reports.request(update_ns);
        }
    }

    /// Passes the reports that have arrived to `clock`.
    pub fn deliver(&mut self, clock: &mut PresentClock) {
        if let Some(reports) = &mut self.0 {
            reports.deliver(clock);
        }
    }

    /// The vblank grid of the latest report that names one, for displays
    /// whose vblanks cannot be read directly.
    #[must_use]
    pub fn vblank_grid(&self) -> Option<VblankGrid> {
        self.0.as_ref()?.vblank_grid()
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod wayland;
#[cfg(all(unix, not(target_os = "macos")))]
use wayland as reports;

#[cfg(not(all(unix, not(target_os = "macos"))))]
mod reports {
    use super::{PresentClock, VblankGrid};

    /// This platform reports no shown times yet.
    pub(super) enum Reports {}

    impl Reports {
        pub(super) const fn new(_window: &std::sync::Arc<winit::window::Window>) -> Option<Self> {
            None
        }

        pub(super) const fn request(&mut self, _update_ns: u64) {
            match *self {}
        }

        pub(super) const fn deliver(&mut self, _clock: &mut PresentClock) {
            match *self {}
        }

        pub(super) const fn vblank_grid(&self) -> Option<VblankGrid> {
            match *self {}
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::VblankGrid;
    use deadlib_os::host_time::qpc_ticks_to_nanos;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};

    /// The DWM's vblank grid, which holds for every renderer and window
    /// mode. Its `qpcVBlank` is the upcoming vblank; DXGI frame statistics
    /// put displayed frames within a microsecond of this grid.
    pub(super) fn vblank_grid() -> Option<VblankGrid> {
        let mut info = DWM_TIMING_INFO {
            cbSize: size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a live, sized DWM_TIMING_INFO; a null window asks
        // for the composition-wide timing.
        unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }.ok()?;
        let period_ns = qpc_ticks_to_nanos(info.qpcRefreshPeriod)?;
        let vblank_ns = qpc_ticks_to_nanos(info.qpcVBlank)?;
        (period_ns > 0 && vblank_ns > 0).then_some(VblankGrid {
            vblank_ns,
            period_ns,
        })
    }
}

/// The kernel's DRM vblank counter and timestamps, which the display driver
/// stamps in `CLOCK_MONOTONIC`, the host clock. This works under X11 and
/// Wayland alike, for any user with access to the display's card device.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod platform {
    use super::VblankGrid;
    use crate::host_time::timeval_nanos;
    use std::ffi::{c_int, c_long, c_uint};
    use std::fs::{File, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::sync::Mutex;

    /// `union drm_wait_vblank`: a request, answered in place by its reply.
    #[repr(C)]
    #[derive(Default)]
    struct WaitVblank {
        kind: c_uint,
        sequence: c_uint,
        tval_sec: c_long,
        tval_usec: c_long,
    }

    const DRM_VBLANK_RELATIVE: c_uint = 0x1;
    const DRM_VBLANK_HIGH_CRTC_SHIFT: c_uint = 1;
    const DRM_VBLANK_HIGH_CRTC_MASK: c_uint = 0x3e;
    /// `DRM_IOWR(0x3a, union drm_wait_vblank)`. Read-write requests encode
    /// the same on Linux and FreeBSD.
    const DRM_IOCTL_WAIT_VBLANK: u32 =
        0xC000_0000 | ((size_of::<WaitVblank>() as u32) << 16) | (0x64 << 8) | 0x3a;

    #[cfg(not(target_env = "musl"))]
    type Request = std::ffi::c_ulong;
    #[cfg(target_env = "musl")]
    type Request = c_int;

    unsafe extern "C" {
        fn ioctl(fd: c_int, request: Request, ...) -> c_int;
    }

    /// A stamp moves the phase this fraction of its difference. Kernel stamps
    /// scatter by a few microseconds around the true vblank; averaging over
    /// many refreshes removes most of that.
    const PHASE_GAIN: i64 = 64;

    /// One display pipe's vblank counter.
    struct Pipe {
        card: File,
        pipe: c_uint,
        /// The first vblank stamp seen, which the period is measured from.
        first: (u32, u64),
        /// The latest vblank stamp seen.
        last: (u32, u64),
        /// The smoothed host time of vblank `last.0`.
        phase_ns: u64,
    }

    impl Pipe {
        /// The latest vblank's count and host time.
        fn latest(card: &File, pipe: c_uint) -> Option<(u32, u64)> {
            let mut wait = WaitVblank {
                kind: DRM_VBLANK_RELATIVE
                    | ((pipe << DRM_VBLANK_HIGH_CRTC_SHIFT) & DRM_VBLANK_HIGH_CRTC_MASK),
                ..WaitVblank::default()
            };
            // SAFETY: `wait` is a live `drm_wait_vblank` of the size the
            // request encodes; a relative wait for zero vblanks returns at once.
            let status = unsafe {
                ioctl(
                    card.as_raw_fd(),
                    DRM_IOCTL_WAIT_VBLANK as Request,
                    &mut wait,
                )
            };
            (status == 0).then_some(())?;
            Some((wait.sequence, timeval_nanos(wait.tval_sec, wait.tval_usec)?))
        }

        /// The first card and pipe with a running display.
        fn open() -> Option<Self> {
            for index in 0..8 {
                let Ok(card) = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(format!("/dev/dri/card{index}"))
                else {
                    continue;
                };
                for pipe in 0..4 {
                    if let Some(latest) = Self::latest(&card, pipe) {
                        return Some(Self {
                            card,
                            pipe,
                            first: latest,
                            last: latest,
                            phase_ns: latest.1,
                        });
                    }
                }
            }
            None
        }

        fn grid(&mut self) -> Option<VblankGrid> {
            let latest = Self::latest(&self.card, self.pipe)?;
            let (count, at_ns) = latest;
            let (last_count, last_ns) = self.last;
            let refreshes = count.wrapping_sub(last_count);
            if refreshes > 0 && refreshes < u32::MAX / 2 && at_ns > last_ns {
                let period = self.period();
                // Restart the measurement when the refresh rate changes.
                let recent = (at_ns - last_ns) / u64::from(refreshes);
                if period.is_some_and(|period| recent.abs_diff(period) > period / 100) {
                    self.restart(latest);
                } else {
                    self.last = latest;
                    self.phase_ns = match period {
                        Some(period) => {
                            let expected = self.phase_ns + u64::from(refreshes) * period;
                            let miss = at_ns as i64 - expected as i64;
                            expected.saturating_add_signed(miss / PHASE_GAIN)
                        }
                        None => at_ns,
                    };
                }
            } else if refreshes != 0 {
                // The counter went back: the display was reset.
                self.restart(latest);
            }
            Some(VblankGrid {
                vblank_ns: self.phase_ns,
                period_ns: self.period()?,
            })
        }

        fn restart(&mut self, latest: (u32, u64)) {
            self.first = latest;
            self.last = latest;
            self.phase_ns = latest.1;
        }

        /// The mean refresh period since the first vblank, which gains
        /// precision as the baseline grows.
        fn period(&self) -> Option<u64> {
            let refreshes = u64::from(self.last.0.wrapping_sub(self.first.0));
            (refreshes >= 2).then(|| (self.last.1 - self.first.1) / refreshes)
        }
    }

    /// `None` until a card has been tried; then the open pipe, if any.
    static PIPE: Mutex<Option<Option<Pipe>>> = Mutex::new(None);

    pub(super) fn vblank_grid() -> Option<VblankGrid> {
        let mut pipe = PIPE.lock().ok()?;
        let pipe = pipe.get_or_insert_with(Pipe::open).as_mut()?;
        pipe.grid()
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "freebsd")))]
mod platform {
    use super::VblankGrid;

    pub(super) const fn vblank_grid() -> Option<VblankGrid> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{PresentClock, VblankGrid};

    const GRID: VblankGrid = VblankGrid {
        vblank_ns: 1_000_000_000,
        period_ns: 4_166_667,
    };

    #[test]
    fn next_vblank_rounds_up_onto_the_grid_from_either_side() {
        assert_eq!(GRID.next_vblank(1_000_000_000), 1_000_000_000);
        assert_eq!(GRID.next_vblank(1_000_000_001), 1_004_166_667);
        assert_eq!(GRID.next_vblank(1_004_166_667), 1_004_166_667);
        assert_eq!(GRID.next_vblank(999_999_999), 1_000_000_000);
        assert_eq!(GRID.next_vblank(995_833_333), 995_833_333);
        assert_eq!(GRID.next_vblank(995_833_332), 995_833_333);
    }

    /// Vblank `n` of `GRID`.
    const fn vblank(n: u64) -> u64 {
        GRID.vblank_ns + n * GRID.period_ns
    }

    #[test]
    fn untrained_frames_show_at_the_next_vblank() {
        let clock = PresentClock::new();
        assert_eq!(clock.predict(vblank(3) - 10, Some(GRID)), vblank(3));
        assert_eq!(clock.predict(vblank(3), Some(GRID)), vblank(3));
    }

    #[test]
    fn vsync_frames_show_after_the_learned_delay() {
        // Measured with FIFO on DX12: update just before a vblank, present
        // returns after it, the frame shows one refresh later.
        let mut clock = PresentClock::new();
        for frame in 0..20 {
            clock.observe_returned(vblank(frame) - 400_000, vblank(frame) + 700_000, Some(GRID));
        }
        // Updates that start a little earlier or later in the refresh still
        // make the same vblank.
        for update in [
            vblank(30) - 1_500_000,
            vblank(30) - 300_000,
            vblank(30) + 50_000,
        ] {
            assert_eq!(clock.predict(update, Some(GRID)), vblank(31));
        }
    }

    #[test]
    fn uncapped_frames_show_at_the_first_vblank_after_they_are_ready() {
        // Each frame presents 0.6 ms after its update, at every phase of the
        // refresh; it shows at the first vblank after that.
        let mut clock = PresentClock::new();
        for frame in 0..40 {
            let update = GRID.vblank_ns + frame * 1_000_000 + 100_000;
            clock.observe_returned(update, update + 600_000, Some(GRID));
        }
        assert_eq!(clock.predict(vblank(1) - 1_000_000, Some(GRID)), vblank(1));
        // Too late to be ready for the vblank that follows.
        assert_eq!(clock.predict(vblank(1) - 10, Some(GRID)), vblank(2));
    }

    #[test]
    fn hitches_do_not_move_steady_prediction() {
        let mut clock = PresentClock::new();
        for frame in 0..30 {
            let returned = if frame % 10 == 0 {
                vblank(frame + 5)
            } else {
                vblank(frame) + 700_000
            };
            clock.observe_returned(vblank(frame) - 400_000, returned, Some(GRID));
        }
        assert_eq!(clock.predict(vblank(0) - 100, Some(GRID)), vblank(1));
    }

    #[test]
    fn reported_shown_times_replace_present_returns() {
        // Measured under KWin with vsync: commit returns before the vblank,
        // but the compositor shows the frame one refresh after it.
        let mut clock = PresentClock::new();
        for frame in 0..32 {
            clock.observe_returned(
                vblank(frame) - 3_000_000,
                vblank(frame) - 2_000_000,
                Some(GRID),
            );
        }
        assert_eq!(
            clock.predict(vblank(40) - 3_000_000, Some(GRID)),
            vblank(40)
        );
        for frame in 0..4 {
            clock.observe_shown(vblank(frame) - 3_000_000, vblank(frame + 1));
        }
        for frame in 0..32 {
            clock.observe_returned(
                vblank(frame) - 3_000_000,
                vblank(frame) - 2_000_000,
                Some(GRID),
            );
        }
        assert_eq!(
            clock.predict(vblank(40) - 3_000_000, Some(GRID)),
            vblank(41)
        );
    }

    #[test]
    fn frames_a_compositor_shows_from_an_uncapped_stream_keep_their_vblank() {
        // Committing every 0.5 ms, only the last frame before the
        // compositor's cutoff 2 ms ahead of each vblank is shown; the rest
        // are replaced. The shown frames' latencies span less than a refresh.
        let mut clock = PresentClock::new();
        for frame in 0..32 {
            let update = vblank(frame) - 2_000_000 - (frame % 5) * 100_000;
            clock.observe_shown(update, vblank(frame));
        }
        for late in [0, 400_000, 450_000] {
            let update = vblank(40) - 2_000_000 - late;
            assert_eq!(clock.predict(update, Some(GRID)), vblank(40));
        }
    }

    #[test]
    fn without_a_grid_frames_show_when_ready() {
        let mut clock = PresentClock::new();
        assert_eq!(clock.predict(5_000, None), 5_000);
        for latency in [3_000_000, 2_000_000, 4_000_000] {
            clock.observe_returned(10_000_000, 10_000_000 + latency, None);
        }
        assert_eq!(clock.predict(50_000_000, None), 53_000_000);
    }

    #[cfg(windows)]
    #[test]
    fn dwm_reports_a_recent_vblank_grid() {
        let Some(grid) = super::vblank_grid() else {
            return; // No composition (e.g. a service session).
        };
        let now = crate::host_time::now_nanos();
        assert!(
            grid.period_ns > 1_000_000 && grid.period_ns < 50_000_000,
            "{grid:?}"
        );
        // DWM reports the upcoming vblank, a refresh or two ahead of now.
        assert!(
            grid.vblank_ns.abs_diff(now) < 100_000_000,
            "{grid:?} at {now}"
        );
    }
}
