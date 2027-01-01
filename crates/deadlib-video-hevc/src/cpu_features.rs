//! One-time cached runtime CPU feature probes for x86-64 SIMD kernels.

use std::sync::atomic::{AtomicU8, Ordering};

const UNKNOWN: u8 = 0;
const ON: u8 = 1;
const OFF: u8 = 2;

struct FeatureCache(AtomicU8);

impl FeatureCache {
    const fn new() -> Self {
        Self(AtomicU8::new(UNKNOWN))
    }

    #[cold]
    #[inline(never)]
    fn init(&self, probe: fn() -> bool) -> bool {
        let on = probe();
        self.0.store(if on { ON } else { OFF }, Ordering::Relaxed);
        on
    }

    #[inline(always)]
    fn get(&self, probe: fn() -> bool) -> bool {
        match self.0.load(Ordering::Relaxed) {
            ON => true,
            OFF => false,
            _ => self.init(probe),
        }
    }
}

#[cold]
#[inline(never)]
fn probe_ssse3() -> bool {
    std::arch::is_x86_feature_detected!("ssse3")
}

#[cold]
#[inline(never)]
fn probe_avx2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

#[inline(always)]
pub(crate) fn have_ssse3() -> bool {
    static CACHE: FeatureCache = FeatureCache::new();
    CACHE.get(probe_ssse3)
}

#[inline(always)]
pub(crate) fn have_avx2() -> bool {
    static CACHE: FeatureCache = FeatureCache::new();
    CACHE.get(probe_avx2)
}
