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

/// Phase estimates a [`VblankTracker`] keeps: estimate `n` moves `1/2^n` of
/// the way to each stamp.
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    test
))]
const PHASE_ESTIMATES: usize = 7;

/// Follows a display's vblank grid from the OS's stamps of some of its
/// vblanks.
///
/// The period is the mean over the current run of stamps, so it gains
/// precision as the run grows. A stamp that puts the period more than 1% off
/// is set aside; three in a row start a new run, as a new refresh rate does.
///
/// Where each vblank falls is harder, because stamps err in two ways. Linux
/// kernel stamps scatter about 4 us around a steady line (one scanline at
/// 60 Hz), so averaging them helps. DWM stamps step within 0.25 us of each
/// other but wander 5-10 us together over seconds, so only following each
/// one keeps up. The tracker keeps seven estimates, from following each
/// stamp to averaging over 64, scores each by how far it missed recent
/// stamps, and uses the best. Replayed, that matched the best fixed choice
/// on both: 0.25 us median from DXGI's displayed times on Windows, and the
/// kernel stamps' own scatter on Linux.
///
/// Stamps a thread takes on waking for each vblank can only be late, by its
/// wake-up time. For those the tracker also follows where the earliest
/// stamps fall from the best estimate, and moves the phase there.
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    test
))]
#[derive(Clone, Copy, Debug)]
struct VblankTracker {
    /// The run's first stamp.
    first_ns: u64,
    /// Refreshes from the run's first stamp to its latest.
    refreshes: u64,
    /// The latest stamp.
    last_ns: u64,
    /// The OS's count of the latest stamp's vblank, where it counts them.
    last_count: Option<u32>,
    /// Stamps in a row that disagreed with the measured period.
    disagreements: u8,
    /// Each estimate's time of the latest stamped vblank.
    phases_ns: [u64; PHASE_ESTIMATES],
    /// Each estimate's recent mean squared miss, in ns².
    misses: [u64; PHASE_ESTIMATES],
    /// For stamps taken on waking: the 5th percentile of the best estimate's
    /// misses, where the earliest stamps fall from it.
    early_ns: Option<i64>,
}

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    test
))]
impl VblankTracker {
    /// Stamps the misses are averaged over.
    const MISS_MEMORY: u64 = 256;
    /// How far `early_ns` moves when a stamp lands below it; it moves a
    /// nineteenth of that up otherwise, so one stamp in twenty lands below.
    const EARLY_STEP_NS: i64 = 380;
    /// Stamps in a row that must disagree with the measured period before
    /// a new run starts. A stray stamp, such as a thread woken late, is set
    /// aside; a new refresh rate keeps disagreeing.
    const DISAGREEMENTS: u8 = 3;

    /// A tracker for stamps that err either way, starting from the stamp of
    /// vblank `count`, where the OS counts them.
    const fn new(at_ns: u64, count: Option<u32>) -> Self {
        Self {
            first_ns: at_ns,
            refreshes: 0,
            last_ns: at_ns,
            last_count: count,
            disagreements: 0,
            phases_ns: [at_ns; PHASE_ESTIMATES],
            misses: [0; PHASE_ESTIMATES],
            early_ns: None,
        }
    }

    /// A tracker for stamps taken on waking for each vblank.
    #[cfg(any(target_os = "linux", target_os = "freebsd", test))]
    const fn after_waking(at_ns: u64, count: Option<u32>) -> Self {
        Self {
            early_ns: Some(0),
            ..Self::new(at_ns, count)
        }
    }

    /// Starts a new run at `at_ns`, keeping how stamps err.
    const fn restart(&mut self, at_ns: u64, count: Option<u32>) {
        *self = Self {
            early_ns: self.early_ns,
            ..Self::new(at_ns, count)
        };
    }

    /// The estimate that has missed the least lately; ties go to the one
    /// that averages more.
    fn best(&self) -> usize {
        let mut best = PHASE_ESTIMATES - 1;
        for estimate in (0..PHASE_ESTIMATES).rev() {
            if self.misses[estimate] < self.misses[best] {
                best = estimate;
            }
        }
        best
    }

    /// The latest stamped vblank's time.
    fn phase_ns(&self) -> u64 {
        self.phases_ns[self.best()].saturating_add_signed(self.early_ns.unwrap_or(0))
    }

    /// Takes the stamp of vblank `count`, where the OS counts them. Without
    /// counts, the time since the latest stamp is counted in the measured
    /// period, or in `nominal_ns` until there is one. A nonzero `nominal_ns`
    /// is the OS's own idea of the period; when it parts from the measured
    /// one by more than 1%, the refresh rate has changed.
    fn observe(&mut self, at_ns: u64, count: Option<u32>, nominal_ns: u64) {
        if at_ns < self.last_ns {
            self.restart(at_ns, count);
            return;
        }
        let measured = self.period_ns(0);
        let period = measured.unwrap_or(nominal_ns);
        let elapsed = match (count, self.last_count) {
            (Some(count), Some(last)) => {
                let elapsed = count.wrapping_sub(last);
                if elapsed >= u32::MAX / 2 {
                    // The counter went back: the display was reset.
                    self.restart(at_ns, Some(count));
                    return;
                }
                u64::from(elapsed)
            }
            _ if period > 0 => (at_ns - self.last_ns + period / 2) / period,
            _ => return,
        };
        if elapsed == 0 {
            return;
        }
        let recent = (at_ns - self.last_ns) / elapsed;
        let off = |period: u64, other: u64| period.abs_diff(other) > period / 100;
        if measured.is_some_and(|period| {
            off(period, recent) || (nominal_ns > 0 && off(period, nominal_ns))
        }) {
            self.disagreements += 1;
            if self.disagreements >= Self::DISAGREEMENTS {
                self.restart(at_ns, count);
            }
            return;
        }
        self.disagreements = 0;
        match self.ratio(0) {
            Some(ratio) => {
                let step = span(elapsed, ratio);
                let best = self.best();
                let mut best_miss = 0;
                for (shift, (phase_ns, misses)) in
                    self.phases_ns.iter_mut().zip(&mut self.misses).enumerate()
                {
                    let expected = *phase_ns + step;
                    let miss = at_ns as i64 - expected as i64;
                    if shift == best {
                        best_miss = miss;
                    }
                    *phase_ns = expected.saturating_add_signed(miss / (1 << shift));
                    let squared = miss.unsigned_abs().saturating_mul(miss.unsigned_abs());
                    *misses = *misses - *misses / Self::MISS_MEMORY + squared / Self::MISS_MEMORY;
                }
                if let Some(early_ns) = &mut self.early_ns {
                    *early_ns += if best_miss < *early_ns {
                        -Self::EARLY_STEP_NS
                    } else {
                        Self::EARLY_STEP_NS / 19
                    };
                }
            }
            None => self.phases_ns = [at_ns; PHASE_ESTIMATES],
        }
        self.refreshes += elapsed;
        self.last_ns = at_ns;
        self.last_count = count;
    }

    /// The grid at the vblank nearest `near_ns`, once the run spans two
    /// refreshes or `nominal_ns` stands in. That vblank is stepped from the
    /// phase at the run's exact mean period, so the whole-nanosecond period
    /// in the grid only has to carry the few refreshes from there.
    fn grid(&self, near_ns: u64, nominal_ns: u64) -> Option<VblankGrid> {
        let ratio = self.ratio(nominal_ns)?;
        let (span_ns, refreshes) = ratio;
        let phase_ns = self.phase_ns();
        let distance = phase_ns.abs_diff(near_ns);
        let steps = div_round(
            u128::from(distance) * u128::from(refreshes),
            u128::from(span_ns),
        );
        let offset = span(u64::try_from(steps).ok()?, ratio);
        let vblank_ns = if near_ns >= phase_ns {
            phase_ns.checked_add(offset)?
        } else {
            phase_ns.checked_sub(offset)?
        };
        Some(VblankGrid {
            vblank_ns,
            period_ns: self.period_ns(nominal_ns)?,
        })
    }

    /// The mean period as nanoseconds over refreshes: the run's, once it
    /// spans two refreshes, or else a nonzero `nominal_ns`.
    fn ratio(&self, nominal_ns: u64) -> Option<(u64, u64)> {
        if self.refreshes >= 2 {
            Some((self.last_ns - self.first_ns, self.refreshes))
        } else {
            (nominal_ns > 0).then_some((nominal_ns, 1))
        }
    }

    /// The mean period to the nearest nanosecond.
    fn period_ns(&self, nominal_ns: u64) -> Option<u64> {
        Some(span(1, self.ratio(nominal_ns)?))
    }
}

/// The time `refreshes` take at a period of `span_ns / per` nanoseconds, to
/// the nearest nanosecond.
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    test
))]
fn span(refreshes: u64, (span_ns, per): (u64, u64)) -> u64 {
    let time = div_round(u128::from(refreshes) * u128::from(span_ns), u128::from(per));
    u64::try_from(time).unwrap_or(u64::MAX)
}

/// `numerator / denominator` to the nearest integer.
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    test
))]
const fn div_round(numerator: u128, denominator: u128) -> u128 {
    (numerator + denominator / 2) / denominator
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

/// The DWM's composition timing, which holds for every renderer and window
/// mode; DXGI frame statistics put displayed frames within a microsecond of
/// its grid.
///
/// While the DWM composes, `qpcVBlank` is the upcoming vblank. While the
/// desktop is still, it keeps an old one, over a second old at times. Its
/// period is rounded to the QPC tick, 100 ns here, and its refresh counter
/// can advance once across two refreshes. So the tracker counts refreshes
/// from the time between stamps and measures the period itself.
#[cfg(windows)]
mod platform {
    use super::{VblankGrid, VblankTracker};
    use deadlib_os::host_time::qpc_ticks_to_nanos;
    use std::sync::Mutex;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};

    static VBLANKS: Mutex<Option<VblankTracker>> = Mutex::new(None);

    pub(super) fn vblank_grid() -> Option<VblankGrid> {
        let mut info = DWM_TIMING_INFO {
            cbSize: size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a live, sized DWM_TIMING_INFO; a null window asks
        // for the composition-wide timing.
        unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }.ok()?;
        let nominal_ns = qpc_ticks_to_nanos(info.qpcRefreshPeriod)?;
        let vblank_ns = qpc_ticks_to_nanos(info.qpcVBlank)?;
        if nominal_ns == 0 || vblank_ns == 0 {
            return None;
        }
        let mut vblanks = VBLANKS.lock().ok()?;
        let vblanks = vblanks.get_or_insert_with(|| VblankTracker::new(vblank_ns, None));
        vblanks.observe(vblank_ns, None, nominal_ns);
        vblanks.grid(crate::host_time::now_nanos(), nominal_ns)
    }
}

/// The kernel's DRM vblank counter and timestamps, which the display driver
/// stamps in `CLOCK_MONOTONIC`, the host clock. This works under X11 and
/// Wayland alike, for any user with access to the display's card device.
/// Without one, an X11 session falls back to GLX's video sync.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod platform {
    use super::{VblankGrid, VblankTracker};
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

    /// One display pipe's vblank counter.
    struct Pipe {
        card: File,
        pipe: c_uint,
        vblanks: VblankTracker,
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
                    if let Some((count, at_ns)) = Self::latest(&card, pipe) {
                        return Some(Self {
                            card,
                            pipe,
                            vblanks: VblankTracker::new(at_ns, Some(count)),
                        });
                    }
                }
            }
            None
        }

        fn grid(&mut self) -> Option<VblankGrid> {
            let (count, at_ns) = Self::latest(&self.card, self.pipe)?;
            self.vblanks.observe(at_ns, Some(count), 0);
            self.vblanks.grid(crate::host_time::now_nanos(), 0)
        }
    }

    /// `None` until a card has been tried; then the open pipe, if any.
    static PIPE: Mutex<Option<Option<Pipe>>> = Mutex::new(None);

    pub(super) fn vblank_grid() -> Option<VblankGrid> {
        if let Some(pipe) = PIPE.lock().ok()?.get_or_insert_with(Pipe::open) {
            return pipe.grid();
        }
        super::glx::vblank_grid()
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod glx;

/// The display driver's vblank stamps from a framebuffer's shared memory,
/// on Intel Macs: an exact vblank count and the time of the vblank
/// interrupt that last updated it.
///
/// CVDisplayLink, the usual macOS display timer, cannot stand in. On a
/// MacBook Air with Intel HD 5000, its vblank stamps came from a software
/// timer: 0.2-0.4 ms of jitter, 0.13 ms of drift either way over seconds,
/// and half a refresh before the times Metal reported frames shown. The
/// framebuffer's stamps fell 6-59 us before those times. There they update
/// only every 301 vblanks, and the tracker carries the grid in between.
///
/// Apple silicon has no IOFramebuffer, so those Macs get no grid here.
#[cfg(target_os = "macos")]
mod platform {
    use super::{VblankGrid, VblankTracker};
    use crate::host_time::mach_ticks_to_nanos;
    use std::ffi::{c_char, c_void};
    use std::sync::Mutex;

    type MachPort = u32;
    type KernReturn = i32;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOServiceMatching(name: *const c_char) -> *mut c_void;
        fn IOServiceGetMatchingServices(
            main_port: MachPort,
            matching: *mut c_void,
            existing: *mut MachPort,
        ) -> KernReturn;
        fn IOIteratorNext(iterator: MachPort) -> MachPort;
        fn IOObjectRelease(object: MachPort) -> KernReturn;
        fn IOServiceOpen(
            service: MachPort,
            owning_task: MachPort,
            kind: u32,
            connect: *mut MachPort,
        ) -> KernReturn;
        fn IOServiceClose(connect: MachPort) -> KernReturn;
        fn IOConnectMapMemory64(
            connect: MachPort,
            memory_type: u32,
            into_task: MachPort,
            address: *mut u64,
            size: *mut u64,
            options: u32,
        ) -> KernReturn;
    }

    unsafe extern "C" {
        static mach_task_self_: MachPort;
    }

    /// `kIOFBSharedConnectType`: read-only access to the shared memory.
    const SHARED_CONNECT: u32 = 1;
    /// `kIOFBCursorMemory`: the `StdFBShmem_t` slice.
    const CURSOR_MEMORY: u32 = 100;
    const MAP_ANYWHERE: u32 = 1;
    /// `StdFBShmem_t` offsets, the same in its version 2 and 3 layouts.
    const VBL_TIME: usize = 64;
    const VBL_DELTA: usize = 72;
    const VBL_COUNT: usize = 80;

    /// A framebuffer's mapped `StdFBShmem_t`, kept for the process's life.
    struct Framebuffer {
        shmem: *const u8,
        vblanks: Option<VblankTracker>,
    }

    // SAFETY: the mapping is memory the kernel writes and this process only
    // reads; any thread may read it.
    unsafe impl Send for Framebuffer {}

    impl Framebuffer {
        /// The first framebuffer whose shared memory counts vblanks.
        fn open() -> Option<Self> {
            // SAFETY: the class name is NUL-terminated.
            let matching = unsafe { IOServiceMatching(c"IOFramebuffer".as_ptr()) };
            let mut iterator = 0;
            // SAFETY: the matching dictionary is consumed; a null main port
            // is the default one.
            if matching.is_null()
                || unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator) } != 0
            {
                return None;
            }
            let mut found = None;
            loop {
                // SAFETY: `iterator` came from IOServiceGetMatchingServices.
                let service = unsafe { IOIteratorNext(iterator) };
                if service == 0 {
                    break;
                }
                if found.is_none() {
                    // SAFETY: `service` is a live IOFramebuffer.
                    found = unsafe { Self::map(service) };
                }
                // SAFETY: each service from the iterator is released once.
                unsafe { IOObjectRelease(service) };
            }
            // SAFETY: as above.
            unsafe { IOObjectRelease(iterator) };
            found
        }

        /// Maps `service`'s shared memory if it counts vblanks.
        ///
        /// # Safety
        ///
        /// `service` must be a live IOFramebuffer service.
        unsafe fn map(service: MachPort) -> Option<Self> {
            // SAFETY: the task's own port, set before `main` and never written.
            let task = unsafe { mach_task_self_ };
            let mut connect = 0;
            // SAFETY: the caller vouches for `service`.
            if unsafe { IOServiceOpen(service, task, SHARED_CONNECT, &mut connect) } != 0 {
                return None;
            }
            let (mut address, mut size) = (0, 0);
            // SAFETY: `connect` is open; the kernel picks the address.
            let mapped = unsafe {
                IOConnectMapMemory64(
                    connect,
                    CURSOR_MEMORY,
                    task,
                    &mut address,
                    &mut size,
                    MAP_ANYWHERE,
                )
            } == 0;
            let framebuffer = Self {
                shmem: address as *const u8,
                vblanks: None,
            };
            // Only the framebuffer driving a display counts vblanks.
            if mapped && size >= (VBL_COUNT + 8) as u64 && framebuffer.read(VBL_COUNT) != 0 {
                return Some(framebuffer);
            }
            // SAFETY: `connect` is open and unused from here; closing it
            // releases its mapping.
            unsafe { IOServiceClose(connect) };
            None
        }

        /// A 64-bit field of the shared memory.
        fn read(&self, offset: usize) -> u64 {
            // SAFETY: the mapping holds the whole `StdFBShmem_t`, whose
            // 64-bit fields are 8-byte aligned in page-aligned memory.
            unsafe { std::ptr::read_volatile(self.shmem.add(offset).cast::<u64>()) }
        }

        /// The latest stamped vblank's count, its host time, and the
        /// driver's refresh period, read whole.
        fn latest(&self) -> Option<(u64, u64, u64)> {
            for _ in 0..4 {
                let count = self.read(VBL_COUNT);
                let (time, delta) = (self.read(VBL_TIME), self.read(VBL_DELTA));
                if self.read(VBL_COUNT) == count {
                    return (count != 0 && time != 0)
                        .then(|| (count, mach_ticks_to_nanos(time), mach_ticks_to_nanos(delta)));
                }
            }
            None
        }

        fn grid(&mut self) -> Option<VblankGrid> {
            let (count, at_ns, period_ns) = self.latest()?;
            // The tracker follows the count's low 32 bits, which wrap.
            let count = count as u32;
            match &mut self.vblanks {
                Some(vblanks) => vblanks.observe(at_ns, Some(count), period_ns),
                None => self.vblanks = Some(VblankTracker::new(at_ns, Some(count))),
            }
            self.vblanks
                .as_ref()?
                .grid(crate::host_time::now_nanos(), period_ns)
        }
    }

    /// `None` until a framebuffer has been tried; then the mapped one, if any.
    static FRAMEBUFFER: Mutex<Option<Option<Framebuffer>>> = Mutex::new(None);

    pub(super) fn vblank_grid() -> Option<VblankGrid> {
        let mut framebuffer = FRAMEBUFFER.lock().ok()?;
        framebuffer
            .get_or_insert_with(Framebuffer::open)
            .as_mut()?
            .grid()
    }
}

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
)))]
mod platform {
    use super::VblankGrid;

    pub(super) const fn vblank_grid() -> Option<VblankGrid> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{PresentClock, VblankGrid, VblankTracker};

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

    /// Stamp `n` of a display refreshing every `period` ns, scattered by up
    /// to 6 us the way kernel stamps are.
    fn stamp(n: u64, period: u64) -> u64 {
        const SCATTER: [i64; 7] = [0, 5_000, -6_000, 2_000, -3_000, 6_000, -1_000];
        (1_000_000_000 + n * period).saturating_add_signed(SCATTER[(n % 7) as usize])
    }

    #[test]
    fn counted_stamps_measure_the_period_over_the_whole_run() {
        let period = 4_166_713;
        let mut vblanks = VblankTracker::new(stamp(0, period), Some(0));
        for n in 1..=2_000 {
            vblanks.observe(stamp(n, period), Some(n as u32), 0);
        }
        // Frames ask a few refreshes past the latest stamp.
        let target = 1_000_000_000 + 2_003 * period;
        let grid = vblanks.grid(target - 1_000_000, 0).unwrap();
        assert!(grid.period_ns.abs_diff(period) <= 10, "{grid:?}");
        let predicted = grid.next_vblank(target - 1_000_000);
        assert!(
            predicted.abs_diff(target) < 2_000,
            "{predicted} for {target}"
        );
    }

    #[test]
    fn the_phase_follows_wandering_stamps_and_averages_scattered_ones() {
        let period = 4_166_667;
        let line = |n: u64| 1_000_000_000 + n * period;
        // Exact stamps wandering 7 us each way over 4 s, as DWM's do.
        let wander = |n: u64| {
            let cycle = (n % 960) as i64;
            let ramp = if cycle < 480 { cycle } else { 960 - cycle } - 240;
            line(n).saturating_add_signed(ramp * 30)
        };
        // Stamps scattered 6 us about a steady line, as kernel stamps are.
        let scatter = |n: u64| stamp(n, period);
        for (stamps, truth, tolerance) in [
            (
                &wander as &dyn Fn(u64) -> u64,
                &wander as &dyn Fn(u64) -> u64,
                500,
            ),
            (&scatter, &line, 1_500),
        ] {
            let mut vblanks = VblankTracker::new(stamps(0), Some(0));
            for n in 1..=2_000 {
                vblanks.observe(stamps(n), Some(n as u32), 0);
            }
            let target = truth(2_001);
            let grid = vblanks.grid(target - 1_000_000, 0).unwrap();
            let predicted = grid.next_vblank(target - 1_000_000);
            assert!(
                predicted.abs_diff(target) < tolerance,
                "{predicted} for {target}"
            );
        }
    }

    #[test]
    fn stamps_taken_on_waking_place_the_grid_at_the_earliest_ones() {
        // Woken threads stamp 5-35 us after the vblank, mostly 5-12 us.
        const LATE_US: [u64; 10] = [5, 8, 13, 6, 35, 7, 10, 9, 17, 11];
        let period = 13_328_892;
        let line = |n: u64| 1_000_000_000 + n * period;
        let late = |n: u64| line(n) + LATE_US[(n % 10) as usize] * 1_000;
        let mut woken = VblankTracker::after_waking(late(0), Some(0));
        let mut plain = VblankTracker::new(late(0), Some(0));
        for n in 1..=3_000 {
            woken.observe(late(n), Some(n as u32), 0);
            plain.observe(late(n), Some(n as u32), 0);
        }
        let target = line(3_002);
        let earliest = target + 5_000;
        let at = |vblanks: VblankTracker| {
            let grid = vblanks.grid(target - 1_000_000, 0).unwrap();
            grid.next_vblank(target - 1_000_000)
        };
        assert!(
            at(woken).abs_diff(earliest) < 2_000,
            "{} for {earliest}",
            at(woken)
        );
        // Averaging alone sits at the mean lateness, 12 us.
        assert!(
            at(plain).abs_diff(earliest) > 4_000,
            "{} for {earliest}",
            at(plain)
        );
    }

    #[test]
    fn uncounted_stamps_are_counted_from_the_time_between() {
        // DWM rounds its period to the 100 ns tick and stamps in whole ticks,
        // sometimes skipping a refresh and sometimes going still for seconds.
        let period = 4_167_153;
        let tick = |n: u64| (1_000_000_000 + n * period) / 100 * 100;
        let nominal = period / 100 * 100;
        let mut vblanks = VblankTracker::new(tick(0), None);
        let mut n = 0;
        for step in (0..600)
            .map(|i| 1 + u64::from(i % 3 == 0))
            .chain([1_000, 1, 1])
        {
            n += step;
            vblanks.observe(tick(n), None, nominal);
        }
        // A still desktop repeats its latest stamp for seconds; asked ten
        // thousand refreshes on, 42 s, the grid still holds.
        let before = vblanks;
        for _ in 0..100 {
            vblanks.observe(tick(n), None, nominal);
        }
        let target = 1_000_000_000 + (n + 10_000) * period;
        let grid = vblanks.grid(target - 1_000_000, nominal).unwrap();
        assert_eq!(before.grid(target - 1_000_000, nominal), Some(grid));
        assert!(grid.period_ns.abs_diff(period) <= 1, "{grid:?}");
        let predicted = grid.next_vblank(target - 1_000_000);
        assert!(
            predicted.abs_diff(target) < 1_000,
            "{predicted} for {target}"
        );
    }

    #[test]
    fn a_new_refresh_rate_starts_a_new_run() {
        // Counted stamps give the change away themselves. Three in a row
        // disagree before the run restarts, and two more measure it.
        let mut vblanks = VblankTracker::new(0, Some(0));
        let (mut at, mut count) = (0, 0);
        for (stamps, period) in [(100, 4_166_667), (5, 6_944_444)] {
            for _ in 0..stamps {
                at += period;
                count += 1;
                vblanks.observe(at, Some(count), 0);
            }
        }
        assert_eq!(vblanks.grid(at, 0).unwrap().period_ns, 6_944_444);
        // Uncounted stamps fit a halved rate too, but the OS's own period
        // moves with it.
        let mut vblanks = VblankTracker::new(0, None);
        let mut at = 0;
        for (stamps, period) in [(100, 4_166_667), (5, 8_333_333)] {
            for _ in 0..stamps {
                at += period;
                vblanks.observe(at, None, period);
            }
        }
        assert_eq!(vblanks.grid(at, 8_333_333).unwrap().period_ns, 8_333_333);
    }

    #[test]
    fn a_stray_stamp_is_set_aside() {
        // A thread woken 300 us late once, over 1% of a 75 Hz refresh.
        let period = 13_328_892;
        let line = |n: u64| 1_000_000_000 + n * period;
        let mut vblanks = VblankTracker::new(line(0), Some(0));
        for n in 1..=200 {
            let stray = if n == 150 { 300_000 } else { 0 };
            vblanks.observe(line(n) + stray, Some(n as u32), 0);
        }
        let grid = vblanks.grid(line(201), 0).unwrap();
        assert_eq!(grid.period_ns, period);
        let predicted = grid.next_vblank(line(201) - 1_000_000);
        assert!(predicted.abs_diff(line(201)) < 100, "{predicted}");
    }

    #[test]
    fn a_stamp_from_before_the_latest_starts_a_new_run() {
        let mut vblanks = VblankTracker::new(0, Some(0));
        for n in 1..=10 {
            vblanks.observe(n * 4_166_667, Some(n as u32), 0);
        }
        vblanks.observe(5_000, Some(11), 0);
        assert_eq!(vblanks.grid(5_000, 0), None);
        assert_eq!(
            vblanks.grid(5_000, 4_000_000),
            Some(VblankGrid {
                vblank_ns: 5_000,
                period_ns: 4_000_000
            })
        );
    }

    /// On an X11 desktop whose vblanks only GLX offers, such as FreeBSD with
    /// NVIDIA's legacy driver:
    /// `cargo test -p deadlib-platform glx_ -- --ignored --nocapture`
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    #[ignore = "needs an X11 display with GLX_SGI_video_sync"]
    fn glx_grid_sits_at_the_earliest_of_its_own_wakes() {
        use super::glx::{tracker, vblank_grid};
        // Start the waiting thread and let its tracker run in. A second
        // waiter would be no yardstick: the driver wakes waiters in turn.
        let settle = crate::host_time::now_nanos() + 5_000_000_000;
        while crate::host_time::now_nanos() < settle {
            let _ = vblank_grid();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Score each new stamp against the grid of the stamps before it.
        let mut before = tracker().expect("an X11 display with GLX_SGI_video_sync");
        let mut lateness = Vec::new();
        while lateness.len() < 900 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            let after = tracker().expect("vblanks");
            if after.last_ns == before.last_ns {
                continue;
            }
            let grid = before.grid(after.last_ns, 0).expect("a grid");
            let vblank = grid.next_vblank(after.last_ns - grid.period_ns / 2);
            lateness.push(after.last_ns as i64 - vblank as i64);
            before = after;
        }
        lateness.sort_unstable();
        let at = |part: usize| lateness[lateness.len() * part / 100] as f64 / 1e3;
        println!(
            "wakes after the grid's vblank, us: p5 {:.2}, p50 {:.2}, p95 {:.2}",
            at(5),
            at(50),
            at(95)
        );
        assert!(at(5).abs() < 3.0 && at(50) < 15.0, "{lateness:?}");
    }

    /// On an Intel Mac. Prints a grid snapshot every 5 ms for 40 s, to score
    /// against Metal's presented times from a probe running alongside:
    /// `cargo test -p deadlib-platform framebuffer_ -- --ignored --nocapture`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs an Intel Mac's display"]
    fn framebuffer_grid_snapshots() {
        let end = crate::host_time::now_nanos() + 40_000_000_000;
        let mut grids = 0;
        while crate::host_time::now_nanos() < end {
            if let Some(grid) = super::vblank_grid() {
                let now = crate::host_time::now_nanos();
                println!("grid {now} {} {}", grid.vblank_ns, grid.period_ns);
                assert!(
                    (1_000_000..50_000_000).contains(&grid.period_ns),
                    "{grid:?}"
                );
                grids += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(grids > 0, "no framebuffer counts vblanks");
    }

    #[cfg(windows)]
    #[test]
    fn dwm_reports_a_vblank_grid() {
        // No composition, as in a service session, reports none.
        for _ in 0..3 {
            if let Some(grid) = super::vblank_grid() {
                assert!(
                    (1_000_000..50_000_000).contains(&grid.period_ns),
                    "{grid:?}"
                );
            }
        }
    }
}
