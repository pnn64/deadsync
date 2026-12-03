// K-weighting coefficients and gating behavior adapted from ebur128 0.1.11.
// Copyright (c) 2011 Jan Kokemüller
// Copyright (c) 2020 Sebastian Dröge <sebastian@centricular.com>
// MIT license: see THIRD_PARTY_LICENSES.txt.

const ABSOLUTE_GATE: f64 = 1.172_465_304_582_298_1e-7;

pub(crate) struct Integrated {
    channels: usize,
    a: [f64; 5],
    b: [f64; 5],
    state: [[f64; 4]; 8],
    weights: [f64; 8],
    // Planar circular buffer of filtered samples. Keep the reference's
    // summation order at wrapped gates, including rates not divisible by 10.
    audio: Vec<f64>,
    stride: usize,
    step: usize,
    index: usize,
    needed: usize,
    history: Vec<f64>,
}

fn coefficients(rate: f64) -> ([f64; 5], [f64; 5]) {
    let k = (std::f64::consts::PI * 1681.974450955533 / rate).tan();
    let q = 0.7071752369554196;
    let vh = 10.0_f64.powf(3.999843853973347 / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let pb = [
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
    ];
    let pa = [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
    let k = (std::f64::consts::PI * 38.13547087602444 / rate).tan();
    let q = 0.5003270373238773;
    let ra = [
        1.0,
        2.0 * (k * k - 1.0) / (1.0 + k / q + k * k),
        (1.0 - k / q + k * k) / (1.0 + k / q + k * k),
    ];
    let rb = [1.0, -2.0, 1.0];
    let convolve = |p: [f64; 3], r: [f64; 3]| {
        [
            p[0] * r[0],
            p[0] * r[1] + p[1] * r[0],
            p[0] * r[2] + p[1] * r[1] + p[2] * r[0],
            p[1] * r[2] + p[2] * r[1],
            p[2] * r[2],
        ]
    };
    (convolve(pa, ra), convolve(pb, rb))
}

// Same thread-local denormal mode as the reference on SSE2. Restore the
// caller's exact MXCSR even during unwinding. On other targets the filter
// clears subnormal states at processing boundaries, as ebur128 does.
#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "sse2"
))]
mod ftz {
    #[cfg(target_arch = "x86")]
    #[allow(deprecated)]
    use std::arch::x86::{_MM_FLUSH_ZERO_ON, _mm_getcsr, _mm_setcsr};
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    use std::arch::x86_64::{_MM_FLUSH_ZERO_ON, _mm_getcsr, _mm_setcsr};
    pub(super) struct Guard(u32);
    impl Guard {
        #[allow(deprecated)]
        pub(super) fn new() -> Self {
            // SAFETY: SSE2 is a compile-time requirement; this changes only
            // the current thread and the guard restores the register.
            unsafe {
                let csr = _mm_getcsr();
                _mm_setcsr(csr | _MM_FLUSH_ZERO_ON);
                Self(csr)
            }
        }
    }
    impl Drop for Guard {
        #[allow(deprecated)]
        fn drop(&mut self) {
            // SAFETY: this is the original MXCSR value of the current thread.
            unsafe { _mm_setcsr(self.0) }
        }
    }
    pub(super) const ACTIVE: bool = true;
}

#[cfg(not(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "sse2"
)))]
mod ftz {
    pub(super) struct Guard;
    impl Guard {
        pub(super) fn new() -> Self {
            Self
        }
    }
    pub(super) const ACTIVE: bool = false;
}

#[inline]
fn filter_channel<const C: usize>(
    pcm: &[i16],
    channel: usize,
    output: &mut [f64],
    state: &mut [f64; 4],
    a: &[f64; 5],
    b: &[f64; 5],
) {
    let [mut s1, mut s2, mut s3, mut s4] = *state;
    for (frame, dest) in pcm.as_chunks::<C>().0.iter().zip(output) {
        let s0 = f64::from(frame[channel]) * (1.0 / 32768.0)
            - a[1] * s1
            - a[2] * s2
            - a[3] * s3
            - a[4] * s4;
        *dest = b[0] * s0 + b[1] * s1 + b[2] * s2 + b[3] * s3 + b[4] * s4;
        s4 = s3;
        s3 = s2;
        s2 = s1;
        s1 = s0;
    }
    *state = [s1, s2, s3, s4];
    if !ftz::ACTIVE {
        for s in state {
            if s.abs() < f64::MIN_POSITIVE {
                *s = 0.0;
            }
        }
    }
}

impl Integrated {
    pub(crate) fn new(channels: usize, rate: u32) -> Self {
        let (a, b) = coefficients(rate as f64);
        let step = (rate as usize + 5) / 10;
        // ebur128 rounds its 400 ms storage up to a whole 100 ms step;
        // very low artificial rates can round below four steps. Ensure
        // enough storage even there, instead of panicking on a valid input.
        let stride = ((rate as usize * 400 / 1000).div_ceil(step) * step).max(step * 4);
        let weights = match channels {
            4 => [1.0, 1.0, 1.41, 1.41, 0.0, 0.0, 0.0, 0.0],
            5 => [1.0, 1.0, 1.0, 1.41, 1.41, 0.0, 0.0, 0.0],
            _ => [1.0, 1.0, 1.0, 0.0, 1.41, 1.41, 0.0, 0.0],
        };
        Self {
            channels,
            a,
            b,
            state: [[0.0; 4]; 8],
            weights,
            audio: vec![0.0; stride * channels],
            stride,
            step,
            index: 0,
            needed: step * 4,
            history: Vec::with_capacity(5000),
        }
    }

    pub(crate) fn add(&mut self, pcm: &[i16]) {
        match self.channels {
            1 => self.process::<1>(pcm),
            2 => self.process::<2>(pcm),
            3 => self.process::<3>(pcm),
            4 => self.process::<4>(pcm),
            5 => self.process::<5>(pcm),
            6 => self.process::<6>(pcm),
            7 => self.process::<7>(pcm),
            8 => self.process::<8>(pcm),
            _ => unreachable!("validated channel count"),
        }
    }

    fn process<const C: usize>(&mut self, mut pcm: &[i16]) {
        while !pcm.is_empty() {
            let frames = (pcm.len() / C).min(self.needed);
            let (current, rest) = pcm.split_at(frames * C);
            pcm = rest;
            {
                let _guard = ftz::Guard::new();
                for (ch, plane) in self.audio.chunks_exact_mut(self.stride).enumerate() {
                    if self.weights[ch] == 0.0 {
                        continue;
                    }
                    filter_channel::<C>(
                        current,
                        ch,
                        &mut plane[self.index..self.index + frames],
                        &mut self.state[ch],
                        &self.a,
                        &self.b,
                    );
                }
            }
            self.index += frames;
            self.needed -= frames;
            if self.needed == 0 {
                let block = self.step * 4;
                let mut energy = 0.0;
                for (ch, plane) in self.audio.chunks_exact(self.stride).enumerate() {
                    let weight = self.weights[ch];
                    if weight == 0.0 {
                        continue;
                    }
                    let mut sum = 0.0;
                    if self.index < block {
                        for &v in &plane[..self.index] {
                            sum += v * v;
                        }
                        for &v in &plane[self.stride - block + self.index..] {
                            sum += v * v;
                        }
                    } else {
                        for &v in &plane[self.index - block..self.index] {
                            sum += v * v;
                        }
                    }
                    energy += sum * weight;
                }
                energy /= block as f64;
                // The reference retains NaN blocks (unordered with the
                // absolute gate) and returns NaN for their relative gate.
                if energy >= ABSOLUTE_GATE || energy.is_nan() {
                    self.history.push(energy);
                }
                if self.index == self.stride {
                    self.index = 0;
                }
                self.needed = self.step;
            }
        }
    }

    pub(crate) fn loudness(&self) -> f64 {
        if self.history.is_empty() {
            return f64::NEG_INFINITY;
        }
        let sum: f64 = self.history.iter().sum();
        if sum.is_nan() {
            return f64::NAN;
        }
        let threshold = (sum / self.history.len() as f64) * 0.1;
        let mut count = 0;
        let mut gated = 0.0;
        for &energy in &self.history {
            if energy >= threshold {
                count += 1;
                gated += energy;
            }
        }
        if count == 0 {
            return f64::NEG_INFINITY;
        }
        10.0 * (gated / count as f64).log10() - 0.691
    }
}
