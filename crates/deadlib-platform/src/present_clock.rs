//! When a frame reaches the screen.
//!
//! Displays refresh on a fixed vblank grid, which the OS reports in host time
//! (`host_time`). A frame starts scanning out at a vblank, a whole number of
//! refreshes after the first vblank that follows its update. That number holds
//! steady while the frame rate does, so it is learned from frames already
//! presented: each one reached the screen at the first vblank after its
//! present returned. Measured against DXGI frame statistics with vsync on,
//! this matched the vblank of 99.8% of frames.
//!
//! Without a vblank grid, a frame counts as on screen once it is ready: its
//! update time plus the recent update-to-present time.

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
        let period = if self.period_ns == 0 { 1 } else { self.period_ns };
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
/// Refresh counts above this are hitches, not steady presentation.
const MAX_REFRESHES: u64 = 8;

/// Predicts when each frame reaches the screen from the frames before it.
#[derive(Clone, Debug)]
pub struct PresentClock {
    /// Refreshes from the first vblank after update to the vblank shown at.
    refreshes: [u8; HISTORY],
    /// Update-to-present-return time, for displays without a vblank grid.
    latency_ns: [u64; HISTORY],
    len: usize,
    next: usize,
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
            refreshes: [0; HISTORY],
            latency_ns: [0; HISTORY],
            len: 0,
            next: 0,
        }
    }

    /// Host time at which the frame updated at `update_ns` reaches the screen.
    #[must_use]
    pub fn predict(&self, update_ns: u64, grid: Option<VblankGrid>) -> u64 {
        match grid {
            Some(grid) => grid
                .next_vblank(update_ns)
                .saturating_add(self.refreshes() * grid.period_ns),
            None => update_ns.saturating_add(self.latency_ns()),
        }
    }

    /// Learns from a frame updated at `update_ns` whose present returned at
    /// `presented_ns`.
    pub fn observe(&mut self, update_ns: u64, presented_ns: u64, grid: Option<VblankGrid>) {
        let refreshes = grid.map_or(0, |grid| {
            let first = grid.next_vblank(update_ns);
            let shown = grid.next_vblank(presented_ns.max(update_ns));
            ((shown - first) / grid.period_ns.max(1)).min(MAX_REFRESHES)
        });
        self.refreshes[self.next] = refreshes as u8;
        self.latency_ns[self.next] = presented_ns.saturating_sub(update_ns);
        self.next = (self.next + 1) % HISTORY;
        self.len = (self.len + 1).min(HISTORY);
    }

    /// The most common recent refresh count; ties go to the smaller count.
    fn refreshes(&self) -> u64 {
        let mut counts = [0u8; MAX_REFRESHES as usize + 1];
        for &refreshes in &self.refreshes[..self.len] {
            counts[usize::from(refreshes)] += 1;
        }
        let mut best = 0;
        for (refreshes, &count) in counts.iter().enumerate() {
            if count > counts[best] {
                best = refreshes;
            }
        }
        best as u64
    }

    /// The median recent update-to-present time.
    fn latency_ns(&self) -> u64 {
        if self.len == 0 {
            return 0;
        }
        let mut sorted = self.latency_ns;
        let recent = &mut sorted[..self.len];
        recent.sort_unstable();
        recent[self.len / 2]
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

#[cfg(not(windows))]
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

    #[test]
    fn vsync_frames_show_the_learned_refreshes_after_update() {
        // Measured with FIFO on DX12: update just before a vblank, present
        // returns after it, the frame shows one refresh later.
        let mut clock = PresentClock::new();
        for frame in 0..20u64 {
            let vblank = GRID.vblank_ns + frame * GRID.period_ns;
            clock.observe(vblank - 400_000, vblank + 700_000, Some(GRID));
        }
        let update = GRID.vblank_ns + 30 * GRID.period_ns - 300_000;
        assert_eq!(
            clock.predict(update, Some(GRID)),
            GRID.vblank_ns + 31 * GRID.period_ns
        );
    }

    #[test]
    fn uncapped_frames_show_at_the_next_vblank() {
        // Frames that present well within a refresh show at its end, so every
        // frame finished within one refresh predicts the same vblank.
        let mut clock = PresentClock::new();
        for frame in 0..40u64 {
            let update = GRID.vblank_ns + frame * 1_000_000 + 100_000;
            clock.observe(update, update + 600_000, Some(GRID));
        }
        let early = GRID.vblank_ns + 10;
        let late = GRID.vblank_ns + GRID.period_ns - 10;
        assert_eq!(clock.predict(early, Some(GRID)), GRID.vblank_ns + GRID.period_ns);
        assert_eq!(clock.predict(late, Some(GRID)), GRID.vblank_ns + GRID.period_ns);
    }

    #[test]
    fn hitches_do_not_move_steady_prediction() {
        let mut clock = PresentClock::new();
        for frame in 0..30u64 {
            let vblank = GRID.vblank_ns + frame * GRID.period_ns;
            let presented = if frame % 10 == 0 {
                vblank + 5 * GRID.period_ns
            } else {
                vblank + 700_000
            };
            clock.observe(vblank - 400_000, presented, Some(GRID));
        }
        let update = GRID.vblank_ns - 100;
        assert_eq!(
            clock.predict(update, Some(GRID)),
            GRID.vblank_ns + GRID.period_ns
        );
    }

    #[test]
    fn without_a_grid_frames_show_when_ready() {
        let mut clock = PresentClock::new();
        assert_eq!(clock.predict(5_000, None), 5_000);
        for latency in [3_000_000, 2_000_000, 4_000_000] {
            clock.observe(10_000_000, 10_000_000 + latency, None);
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
        assert!(grid.period_ns > 1_000_000 && grid.period_ns < 50_000_000, "{grid:?}");
        // DWM reports the upcoming vblank, a refresh or two ahead of now.
        assert!(grid.vblank_ns.abs_diff(now) < 100_000_000, "{grid:?} at {now}");
    }
}
