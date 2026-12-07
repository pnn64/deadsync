//! Baseline SSE2 and runtime-checked AVX2 scanning.
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;
use core::sync::atomic::{AtomicU8, Ordering};

// 0 unknown, 1 no AVX2, 2 AVX2, 3 AVX2+POPCNT.
static FEATURES: AtomicU8 = AtomicU8::new(0);
#[cold]
fn detect() -> u8 {
    // SAFETY: CPUID is supported on our x86/SSE2 targets. XGETBV is
    // executed only when CPUID reports OSXSAVE and hardware AVX.
    let flags = unsafe {
        let max = __cpuid(0).eax;
        let leaf = __cpuid(1).ecx;
        if max < 7
            || leaf & ((1 << 27) | (1 << 28)) != ((1 << 27) | (1 << 28))
            || _xgetbv(0) & 6 != 6
            || __cpuid_count(7, 0).ebx & (1 << 5) == 0
        {
            1
        } else if leaf & (1 << 23) != 0 {
            3
        } else {
            2
        }
    };
    FEATURES.store(flags, Ordering::Relaxed);
    flags
}
#[inline(always)]
fn features() -> u8 {
    let flags = FEATURES.load(Ordering::Relaxed);
    if flags == 0 { detect() } else { flags }
}
#[inline(always)]
pub(super) fn has_avx2() -> bool {
    cfg!(target_feature = "avx2") || features() >= 2
}
#[inline(always)]
pub(super) fn has_avx2_popcnt() -> bool {
    cfg!(all(target_feature = "avx2", target_feature = "popcnt")) || features() >= 3
}

#[inline(always)]
pub(super) fn mask16<const N: usize>(bytes: &[u8], at: usize, needles: [u8; N]) -> u16 {
    debug_assert!(at <= bytes.len() - 16);
    // SAFETY: SSE2 is baseline on the selected targets; the caller
    // proves this full 16-byte load lies within the slice.
    unsafe {
        let v = _mm_loadu_si128(bytes.as_ptr().add(at).cast());
        let mut eq = _mm_setzero_si128();
        for needle in needles {
            eq = _mm_or_si128(eq, _mm_cmpeq_epi8(v, _mm_set1_epi8(needle as i8)));
        }
        _mm_movemask_epi8(eq) as u16
    }
}

// All of these raw helpers run only inside AVX2-enabled functions.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn vector<const N: usize>(p: *const u8, needles: [__m256i; N]) -> __m256i {
    unsafe {
        let v = _mm256_loadu_si256(p.cast());
        let mut eq = _mm256_setzero_si256();
        for needle in needles {
            eq = _mm256_or_si256(eq, _mm256_cmpeq_epi8(v, needle));
        }
        eq
    }
}
#[target_feature(enable = "avx2")]
pub(super) unsafe fn find_avx2<const N: usize>(bytes: &[u8], needles: [u8; N]) -> Option<usize> {
    let len = bytes.len();
    if len < 32 {
        return super::find_any(needles, bytes);
    }
    let needles = needles.map(|n| _mm256_set1_epi8(n as i8));
    let p = bytes.as_ptr();
    // Check the first unaligned block, then align the bulk scan to 32
    // bytes. Any overlap is known not to contain a match.
    let first = unsafe { _mm256_movemask_epi8(vector(p, needles)) as u32 };
    if first != 0 {
        return Some(first.trailing_zeros() as usize);
    }
    let mut at = 32 - ((p as usize) & 31);
    unsafe {
        while at + 128 <= len {
            let a = vector(p.add(at), needles);
            let b = vector(p.add(at + 32), needles);
            let c = vector(p.add(at + 64), needles);
            let d = vector(p.add(at + 96), needles);
            if _mm256_movemask_epi8(_mm256_or_si256(
                _mm256_or_si256(a, b),
                _mm256_or_si256(c, d),
            )) != 0
            {
                for (i, v) in [a, b, c, d].into_iter().enumerate() {
                    let mask = _mm256_movemask_epi8(v) as u32;
                    if mask != 0 {
                        return Some(at + i * 32 + mask.trailing_zeros() as usize);
                    }
                }
            }
            at += 128;
        }
        while at + 32 <= len {
            let mask = _mm256_movemask_epi8(vector(p.add(at), needles)) as u32;
            if mask != 0 {
                return Some(at + mask.trailing_zeros() as usize);
            }
            at += 32;
        }
        if at < len {
            let tail = len - 32;
            let mask = _mm256_movemask_epi8(vector(p.add(tail), needles)) as u32;
            if mask != 0 {
                return Some(tail + mask.trailing_zeros() as usize);
            }
        }
    }
    None
}
#[target_feature(enable = "avx2")]
pub(super) unsafe fn rfind_avx2(bytes: &[u8], needle: u8) -> Option<usize> {
    let len = bytes.len();
    if len < 32 {
        return super::rfind(needle, bytes);
    }
    let needles = [_mm256_set1_epi8(needle as i8)];
    let p = bytes.as_ptr();
    let last = unsafe { _mm256_movemask_epi8(vector(p.add(len - 32), needles)) as u32 };
    if last != 0 {
        return Some(len - 1 - last.leading_zeros() as usize);
    }
    let end_misalignment = (p as usize + len) & 31;
    let mut at = len
        - if end_misalignment == 0 {
            32
        } else {
            end_misalignment
        };
    unsafe {
        while at >= 128 {
            at -= 128;
            let a = vector(p.add(at), needles);
            let b = vector(p.add(at + 32), needles);
            let c = vector(p.add(at + 64), needles);
            let d = vector(p.add(at + 96), needles);
            if _mm256_movemask_epi8(_mm256_or_si256(
                _mm256_or_si256(a, b),
                _mm256_or_si256(c, d),
            )) != 0
            {
                for (i, v) in [a, b, c, d].into_iter().enumerate().rev() {
                    let mask = _mm256_movemask_epi8(v) as u32;
                    if mask != 0 {
                        return Some(at + i * 32 + 31 - mask.leading_zeros() as usize);
                    }
                }
            }
        }
        while at >= 32 {
            at -= 32;
            let mask = _mm256_movemask_epi8(vector(p.add(at), needles)) as u32;
            if mask != 0 {
                return Some(at + 31 - mask.leading_zeros() as usize);
            }
        }
        if at != 0 {
            let mask = _mm256_movemask_epi8(vector(p, needles)) as u32;
            if mask != 0 {
                return Some(31 - mask.leading_zeros() as usize);
            }
        }
    }
    None
}

#[target_feature(enable = "avx2,popcnt")]
pub(super) unsafe fn count_avx2<const N: usize>(bytes: &[u8], q: [u8; N]) -> usize {
    let needles = q.map(|n| _mm256_set1_epi8(n as i8));
    let p = bytes.as_ptr();
    let mut at = 0;
    let mut total = 0usize;
    unsafe {
        while at + 128 <= bytes.len() {
            let a = _mm256_movemask_epi8(vector(p.add(at), needles)) as u32 as u64;
            let b = _mm256_movemask_epi8(vector(p.add(at + 32), needles)) as u32 as u64;
            let c = _mm256_movemask_epi8(vector(p.add(at + 64), needles)) as u32 as u64;
            let d = _mm256_movemask_epi8(vector(p.add(at + 96), needles)) as u32 as u64;
            total += (a | b << 32).count_ones() as usize + (c | d << 32).count_ones() as usize;
            at += 128;
        }
        while at + 32 <= bytes.len() {
            total +=
                (_mm256_movemask_epi8(vector(p.add(at), needles)) as u32).count_ones() as usize;
            at += 32;
        }
    }
    total + super::count_any(q, &bytes[at..])
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn find_short_avx2(
    bytes: &[u8],
    needle: &[u8],
    pattern: &super::ShortNeedle,
    starts: usize,
) -> Option<usize> {
    let last = needle.len() - 1;
    let mid = last - 1;
    let firstv = _mm256_set1_epi8(needle[0] as i8);
    if needle[0] == needle[last] {
        // One mask supplies both bookends. For repeated interiors (the
        // Lua bracket terminators and paired slashes), bitwise runs
        // prove the whole match without per-candidate string comparisons.
        let repeated = last == 1 || needle[1..last].iter().all(|&b| b == needle[1]);
        let inside = if last == 1 { needle[0] } else { needle[1] };
        let middle = _mm256_set1_epi8(if repeated { inside } else { needle[mid] } as i8);
        let p = bytes.as_ptr();
        let mut at = 0;
        let advance = 64 - last;
        unsafe {
            while at + 64 <= bytes.len() {
                let a = _mm256_loadu_si256(p.add(at).cast());
                let b = _mm256_loadu_si256(p.add(at + 32).cast());
                let ea = _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, firstv)) as u32 as u64;
                let eb = _mm256_movemask_epi8(_mm256_cmpeq_epi8(b, firstv)) as u32 as u64;
                let ends = ea | eb << 32;
                let mut candidates = ends & (ends >> last);
                if candidates != 0 {
                    if last == 1 {
                        return Some(at + candidates.trailing_zeros() as usize);
                    }
                    let mids = if (if repeated { inside } else { needle[mid] }) == needle[0] {
                        ends
                    } else {
                        let ma = _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, middle)) as u32 as u64;
                        let mb = _mm256_movemask_epi8(_mm256_cmpeq_epi8(b, middle)) as u32 as u64;
                        ma | mb << 32
                    };
                    if repeated {
                        // Form a run of last-1 consecutive interior bytes:
                        // doubling then one overlapping residual shift.
                        let count = last - 1;
                        let mut run = mids;
                        let mut width = 1;
                        while width * 2 <= count {
                            run &= run >> width;
                            width *= 2;
                        }
                        if width < count {
                            run &= run >> (count - width);
                        }
                        candidates &= run >> 1;
                        if candidates != 0 {
                            return Some(at + candidates.trailing_zeros() as usize);
                        }
                    } else {
                        candidates &= mids >> mid;
                        if needle[1] == needle[mid] {
                            candidates &= mids >> 1;
                        }
                        while candidates != 0 {
                            let pos = at + candidates.trailing_zeros() as usize;
                            if pattern.matches(bytes, pos) {
                                return Some(pos);
                            }
                            candidates &= candidates - 1;
                        }
                    }
                }
                at += advance;
            }
        }
        while at < starts {
            if bytes[at] == needle[0]
                && bytes[at + last] == needle[last]
                && pattern.matches(bytes, at)
            {
                return Some(at);
            }
            at += 1;
        }
        return None;
    }
    let midv = _mm256_set1_epi8(needle[mid] as i8);
    let lastv = _mm256_set1_epi8(needle[last] as i8);
    let p = bytes.as_ptr();
    let mut at = 0;
    unsafe {
        while at + 32 <= starts {
            let a = _mm256_cmpeq_epi8(_mm256_loadu_si256(p.add(at).cast()), firstv);
            let b = _mm256_cmpeq_epi8(_mm256_loadu_si256(p.add(at + mid).cast()), midv);
            let c = _mm256_cmpeq_epi8(_mm256_loadu_si256(p.add(at + last).cast()), lastv);
            let mut mask = _mm256_movemask_epi8(_mm256_and_si256(_mm256_and_si256(a, b), c)) as u32;
            while mask != 0 {
                let pos = at + mask.trailing_zeros() as usize;
                if pattern.matches(bytes, pos) {
                    return Some(pos);
                }
                mask &= mask - 1;
            }
            at += 32;
        }
    }
    while at < starts {
        if bytes[at] == needle[0] && bytes[at + last] == needle[last] && pattern.matches(bytes, at)
        {
            return Some(at);
        }
        at += 1;
    }
    None
}
