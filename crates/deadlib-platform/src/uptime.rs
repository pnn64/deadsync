//! Time since process start, for UI animation such as arrow effects. Sync
//! timing (audio, input, judgments, presents) uses `host_time` instead.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Fixes the start time; call it early in `main`.
#[inline]
pub fn init() {
    LazyLock::force(&START);
}

/// Time from process start to `at`, or zero for earlier instants.
#[inline(always)]
#[must_use]
pub fn since_start(at: Instant) -> Duration {
    at.saturating_duration_since(*START)
}

#[cfg(test)]
mod tests {
    use super::{init, since_start};
    use std::time::{Duration, Instant};

    #[test]
    fn measures_from_process_start() {
        let before = Instant::now();
        init();
        let start = since_start(Instant::now());
        assert!(since_start(Instant::now() + Duration::from_millis(5)) > start);
        assert!(since_start(before) <= start);
    }
}
