//! Q28 polyphase synthesis for the ITGmania libmad FPM_64BIT PCM profile.
//! DCT schedule and window adapted from libmad synth.c and D.dat.
//! Copyright (C) 2000-2004 Underbit Technologies, Inc.
//! SPDX-License-Identifier: GPL-2.0-or-later

use core::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(transparent)]
pub(super) struct Q28(pub(super) i32);

impl Neg for Q28 {
    type Output = Self;

    #[inline(always)]
    fn neg(self) -> Self {
        Self(self.0.wrapping_neg())
    }
}

impl Add for Q28 {
    type Output = Self;
    #[inline(always)]
    fn add(self, rhs: Self) -> Self {
        Self(self.0.wrapping_add(rhs.0))
    }
}

impl Sub for Q28 {
    type Output = Self;
    #[inline(always)]
    fn sub(self, rhs: Self) -> Self {
        Self(self.0.wrapping_sub(rhs.0))
    }
}

impl Mul<i32> for Q28 {
    type Output = Self;
    #[inline(always)]
    fn mul(self, rhs: i32) -> Self {
        Self(self.0.wrapping_mul(rhs))
    }
}

#[inline(always)]
pub(super) const fn multiply(a: Q28, b: Q28) -> Q28 {
    Q28(((a.0 as i64 * b.0 as i64) >> 28) as i32)
}

const COS: [Q28; 31] = [
    Q28(0x0ffb10f2),
    Q28(0x0fec46d2),
    Q28(0x0fd3aac0),
    Q28(0x0fb14be8),
    Q28(0x0f853f7e),
    Q28(0x0f4fa0ab),
    Q28(0x0f109082),
    Q28(0x0ec835e8),
    Q28(0x0e76bd7a),
    Q28(0x0e1c5979),
    Q28(0x0db941a3),
    Q28(0x0d4db315),
    Q28(0x0cd9f024),
    Q28(0x0c5e4036),
    Q28(0x0bdaef91),
    Q28(0x0b504f33),
    Q28(0x0abeb49a),
    Q28(0x0a267993),
    Q28(0x0987fbfe),
    Q28(0x08e39d9d),
    Q28(0x0839c3cd),
    Q28(0x078ad74e),
    Q28(0x06d74402),
    Q28(0x061f78aa),
    Q28(0x0563e69d),
    Q28(0x04a5018c),
    Q28(0x03e33f2f),
    Q28(0x031f1708),
    Q28(0x0259020e),
    Q28(0x01917a6c),
    Q28(0x00c8fb30),
];

macro_rules! dct32_schedule {
    ($input:ident, $low:ident, $high:ident, $multiply:ident) => {{
        let t0 = $input[0] + $input[31];
        let t16 = $multiply($input[0] - $input[31], COS[0]);
        let t1 = $input[15] + $input[16];
        let t17 = $multiply($input[15] - $input[16], COS[30]);

        let t41 = t16 + t17;
        let t59 = $multiply(t16 - t17, COS[1]);
        let t33 = t0 + t1;
        let t50 = $multiply(t0 - t1, COS[1]);

        let t2 = $input[7] + $input[24];
        let t18 = $multiply($input[7] - $input[24], COS[14]);
        let t3 = $input[8] + $input[23];
        let t19 = $multiply($input[8] - $input[23], COS[16]);

        let t42 = t18 + t19;
        let t60 = $multiply(t18 - t19, COS[29]);
        let t34 = t2 + t3;
        let t51 = $multiply(t2 - t3, COS[29]);

        let t4 = $input[3] + $input[28];
        let t20 = $multiply($input[3] - $input[28], COS[6]);
        let t5 = $input[12] + $input[19];
        let t21 = $multiply($input[12] - $input[19], COS[24]);

        let t43 = t20 + t21;
        let t61 = $multiply(t20 - t21, COS[13]);
        let t35 = t4 + t5;
        let t52 = $multiply(t4 - t5, COS[13]);

        let t6 = $input[4] + $input[27];
        let t22 = $multiply($input[4] - $input[27], COS[8]);
        let t7 = $input[11] + $input[20];
        let t23 = $multiply($input[11] - $input[20], COS[22]);

        let t44 = t22 + t23;
        let t62 = $multiply(t22 - t23, COS[17]);
        let t36 = t6 + t7;
        let t53 = $multiply(t6 - t7, COS[17]);

        let t8 = $input[1] + $input[30];
        let t24 = $multiply($input[1] - $input[30], COS[2]);
        let t9 = $input[14] + $input[17];
        let t25 = $multiply($input[14] - $input[17], COS[28]);

        let t45 = t24 + t25;
        let t63 = $multiply(t24 - t25, COS[5]);
        let t37 = t8 + t9;
        let t54 = $multiply(t8 - t9, COS[5]);

        let t10 = $input[6] + $input[25];
        let t26 = $multiply($input[6] - $input[25], COS[12]);
        let t11 = $input[9] + $input[22];
        let t27 = $multiply($input[9] - $input[22], COS[18]);

        let t46 = t26 + t27;
        let t64 = $multiply(t26 - t27, COS[25]);
        let t38 = t10 + t11;
        let t55 = $multiply(t10 - t11, COS[25]);

        let t12 = $input[2] + $input[29];
        let t28 = $multiply($input[2] - $input[29], COS[4]);
        let t13 = $input[13] + $input[18];
        let t29 = $multiply($input[13] - $input[18], COS[26]);

        let t47 = t28 + t29;
        let t65 = $multiply(t28 - t29, COS[9]);
        let t39 = t12 + t13;
        let t56 = $multiply(t12 - t13, COS[9]);

        let t14 = $input[5] + $input[26];
        let t30 = $multiply($input[5] - $input[26], COS[10]);
        let t15 = $input[10] + $input[21];
        let t31 = $multiply($input[10] - $input[21], COS[20]);

        let t48 = t30 + t31;
        let t66 = $multiply(t30 - t31, COS[21]);
        let t40 = t14 + t15;
        let t57 = $multiply(t14 - t15, COS[21]);

        let t69 = t33 + t34;
        let t89 = $multiply(t33 - t34, COS[3]);
        let t70 = t35 + t36;
        let t90 = $multiply(t35 - t36, COS[27]);
        let t71 = t37 + t38;
        let t91 = $multiply(t37 - t38, COS[11]);
        let t72 = t39 + t40;
        let t92 = $multiply(t39 - t40, COS[19]);
        let t73 = t41 + t42;
        let t94 = $multiply(t41 - t42, COS[3]);
        let t74 = t43 + t44;
        let t95 = $multiply(t43 - t44, COS[27]);
        let t75 = t45 + t46;
        let t96 = $multiply(t45 - t46, COS[11]);
        let t76 = t47 + t48;
        let t97 = $multiply(t47 - t48, COS[19]);

        let t78 = t50 + t51;
        let t100 = $multiply(t50 - t51, COS[3]);
        let t79 = t52 + t53;
        let t101 = $multiply(t52 - t53, COS[27]);
        let t80 = t54 + t55;
        let t102 = $multiply(t54 - t55, COS[11]);
        let t81 = t56 + t57;
        let t103 = $multiply(t56 - t57, COS[19]);

        let t83 = t59 + t60;
        let t106 = $multiply(t59 - t60, COS[3]);
        let t84 = t61 + t62;
        let t107 = $multiply(t61 - t62, COS[27]);
        let t85 = t63 + t64;
        let t108 = $multiply(t63 - t64, COS[11]);
        let t86 = t65 + t66;
        let t109 = $multiply(t65 - t66, COS[19]);

        let t113 = t69 + t70;
        let t114 = t71 + t72;

        $high[15] = t113 + t114;
        $low[0] = $multiply(t113 - t114, COS[15]);

        let t115 = t73 + t74;
        let t116 = t75 + t76;

        let t32 = t115 + t116;

        $high[14] = t32;

        let t118 = t78 + t79;
        let t119 = t80 + t81;

        let t58 = t118 + t119;

        $high[13] = t58;

        let t121 = t83 + t84;
        let t122 = t85 + t86;

        let t67 = t121 + t122;

        let t49 = (t67 * 2) - t32;

        $high[12] = t49;

        let t125 = t89 + t90;
        let t126 = t91 + t92;

        let t93 = t125 + t126;

        $high[11] = t93;

        let t128 = t94 + t95;
        let t129 = t96 + t97;

        let t98 = t128 + t129;

        let t68 = (t98 * 2) - t49;

        $high[10] = t68;

        let t132 = t100 + t101;
        let t133 = t102 + t103;

        let t104 = t132 + t133;

        let t82 = (t104 * 2) - t58;

        $high[9] = t82;

        let t136 = t106 + t107;
        let t137 = t108 + t109;

        let t110 = t136 + t137;

        let t87 = (t110 * 2) - t67;

        let t77 = (t87 * 2) - t68;

        $high[8] = t77;

        let t141 = $multiply(t69 - t70, COS[7]);
        let t142 = $multiply(t71 - t72, COS[23]);
        let t143 = t141 + t142;

        $high[7] = t143;
        $low[8] = ($multiply(t141 - t142, COS[15]) * 2) - t143;

        let t144 = $multiply(t73 - t74, COS[7]);
        let t145 = $multiply(t75 - t76, COS[23]);
        let t146 = t144 + t145;

        let t88 = (t146 * 2) - t77;

        $high[6] = t88;

        let t148 = $multiply(t78 - t79, COS[7]);
        let t149 = $multiply(t80 - t81, COS[23]);
        let t150 = t148 + t149;

        let t105 = (t150 * 2) - t82;

        $high[5] = t105;

        let t152 = $multiply(t83 - t84, COS[7]);
        let t153 = $multiply(t85 - t86, COS[23]);
        let t154 = t152 + t153;

        let t111 = (t154 * 2) - t87;

        let t99 = (t111 * 2) - t88;

        $high[4] = t99;

        let t157 = $multiply(t89 - t90, COS[7]);
        let t158 = $multiply(t91 - t92, COS[23]);
        let t159 = t157 + t158;

        let t127 = (t159 * 2) - t93;

        $high[3] = t127;

        let t160 = ($multiply(t125 - t126, COS[15]) * 2) - t127;

        $low[4] = t160;
        $low[12] = ((($multiply(t157 - t158, COS[15]) * 2) - t159) * 2) - t160;

        let t161 = $multiply(t94 - t95, COS[7]);
        let t162 = $multiply(t96 - t97, COS[23]);
        let t163 = t161 + t162;

        let t130 = (t163 * 2) - t98;

        let t112 = (t130 * 2) - t99;

        $high[2] = t112;

        let t164 = ($multiply(t128 - t129, COS[15]) * 2) - t130;

        let t166 = $multiply(t100 - t101, COS[7]);
        let t167 = $multiply(t102 - t103, COS[23]);
        let t168 = t166 + t167;

        let t134 = (t168 * 2) - t104;

        let t120 = (t134 * 2) - t105;

        $high[1] = t120;

        let t135 = ($multiply(t118 - t119, COS[15]) * 2) - t120;

        $low[2] = t135;

        let t169 = ($multiply(t132 - t133, COS[15]) * 2) - t134;

        let t151 = (t169 * 2) - t135;

        $low[6] = t151;

        let t170 = ((($multiply(t148 - t149, COS[15]) * 2) - t150) * 2) - t151;

        $low[10] = t170;
        $low[14] = (((((($multiply(t166 - t167, COS[15]) * 2) - t168) * 2) - t169) * 2) - t170);

        let t171 = $multiply(t106 - t107, COS[7]);
        let t172 = $multiply(t108 - t109, COS[23]);
        let t173 = t171 + t172;

        let t138 = (t173 * 2) - t110;

        let t123 = (t138 * 2) - t111;

        let t139 = ($multiply(t121 - t122, COS[15]) * 2) - t123;

        let t117 = (t123 * 2) - t112;

        $high[0] = t117;

        let t124 = ($multiply(t115 - t116, COS[15]) * 2) - t117;

        $low[1] = t124;

        let t131 = (t139 * 2) - t124;

        $low[3] = t131;

        let t140 = (t164 * 2) - t131;

        $low[5] = t140;

        let t174 = ($multiply(t136 - t137, COS[15]) * 2) - t138;

        let t155 = (t174 * 2) - t139;

        let t147 = (t155 * 2) - t140;

        $low[7] = t147;

        let t156 = ((($multiply(t144 - t145, COS[15]) * 2) - t146) * 2) - t147;

        $low[9] = t156;

        let t175 = ((($multiply(t152 - t153, COS[15]) * 2) - t154) * 2) - t155;

        let t165 = (t175 * 2) - t156;

        $low[11] = t165;

        let t176 = ((((($multiply(t161 - t162, COS[15]) * 2) - t163) * 2) - t164) * 2) - t165;

        $low[13] = t176;
        $low[15] = (((((((($multiply(t171 - t172, COS[15]) * 2) - t173) * 2) - t174) * 2) - t175)
            * 2)
            - t176);
    }};
}

#[inline(always)]
fn dct32(input: &[Q28; 32], low: &mut [Q28; 16], high: &mut [Q28; 16]) {
    dct32_schedule!(input, low, high, multiply);
}

const WINDOW: [[i32; 16]; 17] = [
    [
        0, -29, 213, -459, 2037, -5153, 6574, -37489, 75038, 37489, 6574, 5153, 2037, 459, 213, 29,
    ],
    [
        -1, -31, 218, -519, 2000, -5517, 5959, -39336, 74992, 35640, 7134, 4788, 2063, 401, 208, 26,
    ],
    [
        -1, -35, 222, -581, 1952, -5879, 5288, -41176, 74856, 33791, 7640, 4425, 2080, 347, 202, 24,
    ],
    [
        -1, -38, 225, -645, 1893, -6237, 4561, -43006, 74630, 31947, 8092, 4063, 2087, 294, 196, 21,
    ],
    [
        -1, -41, 227, -711, 1822, -6589, 3776, -44821, 74313, 30112, 8492, 3705, 2085, 244, 190, 19,
    ],
    [
        -1, -45, 228, -779, 1739, -6935, 2935, -46617, 73908, 28289, 8840, 3351, 2075, 197, 183, 17,
    ],
    [
        -1, -49, 228, -848, 1644, -7271, 2037, -48390, 73415, 26482, 9139, 3004, 2057, 153, 176, 16,
    ],
    [
        -2, -53, 227, -919, 1535, -7597, 1082, -50137, 72835, 24694, 9389, 2663, 2032, 111, 169, 14,
    ],
    [
        -2, -58, 224, -991, 1414, -7910, 70, -51853, 72169, 22929, 9592, 2330, 2001, 72, 161, 13,
    ],
    [
        -2, -63, 221, -1064, 1280, -8209, -998, -53534, 71420, 21189, 9750, 2006, 1962, 36, 154, 11,
    ],
    [
        -2, -68, 215, -1137, 1131, -8491, -2122, -55178, 70590, 19478, 9863, 1692, 1919, 2, 147, 10,
    ],
    [
        -3, -73, 208, -1210, 970, -8755, -3300, -56778, 69679, 17799, 9935, 1388, 1870, -29, 139, 9,
    ],
    [
        -3, -79, 200, -1283, 794, -8998, -4533, -58333, 68692, 16155, 9966, 1095, 1817, -57, 132, 8,
    ],
    [
        -4, -85, 189, -1356, 605, -9219, -5818, -59838, 67629, 14548, 9959, 814, 1759, -83, 125, 7,
    ],
    [
        -4, -91, 177, -1428, 402, -9416, -7154, -61289, 66494, 12980, 9916, 545, 1698, -106, 117, 7,
    ],
    [
        -5, -97, 163, -1498, 185, -9585, -8540, -62684, 65290, 11455, 9838, 288, 1634, -127, 111, 6,
    ],
    [
        -5, -104, 146, -1567, -45, -9727, -9975, -64019, 64019, 9975, 9727, 45, 1567, -146, 104, 5,
    ],
];

// Store coefficients for sixteen output bands next to each other for SIMD.
const WINDOWS: [[[[i32; 16]; 2]; 8]; 16] = phase_windows();
const MIDDLE: [[i32; 8]; 16] = middle_weights();

const fn phase_windows() -> [[[[i32; 16]; 2]; 8]; 16] {
    let mut windows = [[[[0; 16]; 2]; 8]; 16];
    let mut phase = 0usize;
    while phase < 16 {
        let mut tap = 0;
        while tap < 8 {
            let mut band = 0;
            let forward = phase.wrapping_sub(2 * tap) & 15;
            let reverse = (15 + 2 * tap - phase) & 15;
            while band < 16 {
                windows[phase][tap][0][band] = WINDOW[band][forward];
                windows[phase][tap][1][band] = WINDOW[band][reverse];
                band += 1;
            }
            tap += 1;
        }
        phase += 1;
    }
    windows
}

const fn middle_weights() -> [[i32; 8]; 16] {
    let mut weights = [[0; 8]; 16];
    let mut phase = 0usize;
    while phase < 16 {
        let mut tap = 0;
        while tap < 8 {
            weights[phase][tap] = WINDOW[16][phase.wrapping_sub(2 * tap) & 15];
            tap += 1;
        }
        phase += 1;
    }
    weights
}

enum Layout {
    Single(SlotWindow),
    #[cfg(target_arch = "x86_64")]
    Paired(Box<batch_sse41::PairWindow>),
}

pub(super) struct Polyphase(Layout);

impl Polyphase {
    pub fn new() -> Self {
        #[cfg(target_arch = "x86_64")]
        if !has_avx2() && has_sse41() {
            return Self(Layout::Paired(Box::new(batch_sse41::PairWindow::new())));
        }
        Self(Layout::Single(SlotWindow::new()))
    }

    pub fn reset(&mut self) {
        match &mut self.0 {
            Layout::Single(window) => *window = SlotWindow::new(),
            #[cfg(target_arch = "x86_64")]
            Layout::Paired(window) => **window = batch_sse41::PairWindow::new(),
        }
    }

    #[allow(unsafe_code)]
    pub fn process_granule(&mut self, input: &[[i32; 32]], output: &mut [[i32; 32]]) {
        match &mut self.0 {
            Layout::Single(window) => window.process_granule(input, output),
            #[cfg(target_arch = "x86_64")]
            Layout::Paired(window) => {
                // SAFETY: this layout is only created on hosts with SSE4.1.
                unsafe { batch_sse41::process(window, input, output) }
            }
        }
    }
}

struct SlotWindow {
    low: [[[Q28; 16]; 8]; 2],
    odd: [[[Q28; 16]; 8]; 2],
    middle: [[Q28; 8]; 2],
    phase: usize,
}

impl SlotWindow {
    pub fn new() -> Self {
        Self {
            low: [[[Q28(0); 16]; 8]; 2],
            odd: [[[Q28(0); 16]; 8]; 2],
            middle: [[Q28(0); 8]; 2],
            phase: 0,
        }
    }

    #[allow(unsafe_code)]
    pub fn process(&mut self, input: &[i32; 32], output: &mut [i32; 32]) {
        let mut low = [Q28(0); 16];
        let mut high = [Q28(0); 16];
        dct32(&input.map(Q28), &mut low, &mut high);
        self.window_slot(low, &high, output, false);
    }

    #[allow(unsafe_code)]
    pub fn process_granule(&mut self, input: &[[i32; 32]], output: &mut [[i32; 32]]) {
        debug_assert_eq!(input.len(), output.len());
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            // SAFETY: checked AVX2 support including OS register state.
            unsafe { batch::process(self, input, output) };
            return;
        }
        for (input, output) in input.iter().zip(output) {
            self.process(input, output);
        }
    }

    #[allow(unsafe_code)]
    #[inline(always)]
    fn window_slot(
        &mut self,
        low: [Q28; 16],
        high: &[Q28; 16],
        output: &mut [i32; 32],
        avx2: bool,
    ) {
        let phase = self.phase;
        let parity = phase & 1;
        let other = parity ^ 1;
        let tap = phase / 2;
        self.low[parity][tap] = low;
        let odd = &mut self.odd[parity][tap];
        odd[0] = low[0];
        odd[1..].copy_from_slice(&high[..15]);
        self.middle[parity][tap] = high[15];

        let even_weights = &WINDOWS[phase & !1];
        let odd_phase = phase.wrapping_sub(1) & 15 | 1;
        let odd_weights = &WINDOWS[odd_phase];
        let low = &self.low[parity];
        let odd = &self.odd[other];
        let mut forward = [0; 16];
        let mut reflected = [0; 16];

        #[cfg(target_arch = "x86_64")]
        if avx2 {
            // SAFETY: the CPU and OS support AVX2.
            unsafe {
                window_avx2(
                    low,
                    odd,
                    even_weights,
                    odd_weights,
                    &mut forward,
                    &mut reflected,
                )
            };
        } else {
            window_portable(
                low,
                odd,
                even_weights,
                odd_weights,
                &mut forward,
                &mut reflected,
            );
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let _ = avx2;
            window_portable(
                low,
                odd,
                even_weights,
                odd_weights,
                &mut forward,
                &mut reflected,
            );
        }

        output[..16].copy_from_slice(&forward);
        output[16] = self.middle[other]
            .iter()
            .zip(MIDDLE[odd_phase])
            .fold(0i32, |sum, (&value, weight)| {
                sum.wrapping_sub(window_product(value, weight))
            });
        for (sample, value) in output[17..].iter_mut().zip(reflected[1..].iter().rev()) {
            *sample = *value;
        }
        self.phase = (phase + 1) & 15;
    }
}

#[inline(always)]
fn window_product(value: Q28, weight: i32) -> i32 {
    ((i64::from(value.0) * i64::from(weight)) >> 16) as i32
}

fn window_portable(
    even: &[[Q28; 16]; 8],
    odd: &[[Q28; 16]; 8],
    even_weights: &[[[i32; 16]; 2]; 8],
    odd_weights: &[[[i32; 16]; 2]; 8],
    forward: &mut [i32; 16],
    reflected: &mut [i32; 16],
) {
    for i in 0..8 {
        for n in 0..16 {
            forward[n] = forward[n]
                .wrapping_add(window_product(even[i][n], even_weights[i][0][n]))
                .wrapping_sub(window_product(odd[i][n], odd_weights[i][0][n]));
            reflected[n] = reflected[n]
                .wrapping_add(window_product(even[i][n], even_weights[i][1][n]))
                .wrapping_add(window_product(odd[i][n], odd_weights[i][1][n]));
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "avx2")]
fn window_avx2(
    even: &[[Q28; 16]; 8],
    odd: &[[Q28; 16]; 8],
    even_weights: &[[[i32; 16]; 2]; 8],
    odd_weights: &[[[i32; 16]; 2]; 8],
    forward: &mut [i32; 16],
    reflected: &mut [i32; 16],
) {
    use core::arch::x86_64::*;
    let mut first = [_mm256_setzero_si256(); 2];
    let mut second = [_mm256_setzero_si256(); 2];

    for tap in 0..8 {
        for block in 0..2 {
            let offset = block * 8;
            // SAFETY: each array has 16 entries, and we read eight from 0 or 8.
            unsafe {
                let load =
                    |array: &[i32; 16]| _mm256_loadu_si256(array.as_ptr().add(offset).cast());
                let low = _mm256_loadu_si256(even[tap].as_ptr().add(offset).cast());
                let high = _mm256_loadu_si256(odd[tap].as_ptr().add(offset).cast());
                let low_even = _mm256_srli_epi64::<32>(low);
                let high_odd = _mm256_srli_epi64::<32>(high);
                let product = |signal: __m256i, alternate, weight| {
                    let a = _mm256_srli_epi64::<16>(_mm256_mul_epi32(signal, weight));
                    let b = _mm256_srli_epi64::<16>(_mm256_mul_epi32(
                        alternate,
                        _mm256_srli_epi64::<32>(weight),
                    ));
                    _mm256_blend_epi32::<0xaa>(a, _mm256_slli_epi64::<32>(b))
                };
                let [ew, er] = &even_weights[tap];
                let [ow, or] = &odd_weights[tap];
                first[block] = _mm256_add_epi32(
                    first[block],
                    _mm256_sub_epi32(
                        product(low, low_even, load(ew)),
                        product(high, high_odd, load(ow)),
                    ),
                );
                second[block] = _mm256_add_epi32(
                    second[block],
                    _mm256_add_epi32(
                        product(low, low_even, load(er)),
                        product(high, high_odd, load(or)),
                    ),
                );
            }
        }
    }
    for i in 0..2 {
        // SAFETY: the two stores fill the 16 entries of each output array.
        unsafe {
            _mm256_storeu_si256(forward.as_mut_ptr().add(i * 8).cast(), first[i]);
            _mm256_storeu_si256(reflected.as_mut_ptr().add(i * 8).cast(), second[i]);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(crate) fn has_avx2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
pub(super) mod batch {
    use super::{COS, Q28, SlotWindow, dct32};
    use core::{
        arch::x86_64::*,
        ops::{Add, Mul, Sub},
    };

    // Each Q28 value occupies the low 32 bits of a 64-bit lane. Logical
    // shifts discard unused high bits after widening products.
    #[derive(Clone, Copy)]
    pub(crate) struct FourSlots(pub(crate) __m256i);

    impl Add for FourSlots {
        type Output = Self;
        #[inline(always)]
        fn add(self, rhs: Self) -> Self {
            // SAFETY: created and used only inside AVX2 processing.
            Self(unsafe { _mm256_add_epi32(self.0, rhs.0) })
        }
    }

    impl Sub for FourSlots {
        type Output = Self;
        #[inline(always)]
        fn sub(self, rhs: Self) -> Self {
            // SAFETY: created and used only inside AVX2 processing.
            Self(unsafe { _mm256_sub_epi32(self.0, rhs.0) })
        }
    }

    impl Mul<i32> for FourSlots {
        type Output = Self;
        #[inline(always)]
        fn mul(self, rhs: i32) -> Self {
            // SAFETY: created and used only inside AVX2 processing.
            Self(unsafe { _mm256_mullo_epi32(self.0, _mm256_set1_epi32(rhs)) })
        }
    }

    #[inline(always)]
    pub(crate) fn multiply(a: FourSlots, b: Q28) -> FourSlots {
        // SAFETY: created and used only inside AVX2 processing.
        FourSlots(unsafe { _mm256_srli_epi64::<28>(_mm256_mul_epi32(a.0, _mm256_set1_epi32(b.0))) })
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    pub(crate) fn transpose32(a: __m128i, b: __m128i, c: __m128i, d: __m128i) -> [__m128i; 4] {
        let ab_lo = _mm_unpacklo_epi32(a, b);
        let ab_hi = _mm_unpackhi_epi32(a, b);
        let cd_lo = _mm_unpacklo_epi32(c, d);
        let cd_hi = _mm_unpackhi_epi32(c, d);
        [
            _mm_unpacklo_epi64(ab_lo, cd_lo),
            _mm_unpackhi_epi64(ab_lo, cd_lo),
            _mm_unpacklo_epi64(ab_hi, cd_hi),
            _mm_unpackhi_epi64(ab_hi, cd_hi),
        ]
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    pub(crate) fn unpack32(signal: FourSlots) -> __m128i {
        let lo = _mm_shuffle_epi32::<0x88>(_mm256_castsi256_si128(signal.0));
        let hi = _mm_shuffle_epi32::<0x88>(_mm256_extracti128_si256::<1>(signal.0));
        _mm_unpacklo_epi64(lo, hi)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn transform(input: &[[i32; 32]; 4]) -> ([[Q28; 16]; 4], [[Q28; 16]; 4]) {
        let zero = FourSlots(_mm256_setzero_si256());
        let mut lanes = [zero; 32];
        for (i, outputs) in lanes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let &[a, b, c, d] = &std::array::from_fn(|row| {
                // SAFETY: i is 0..8; the unaligned load reads four i32s.
                unsafe { _mm_loadu_si128(input[row].as_ptr().add(i * 4).cast()) }
            });
            *outputs =
                transpose32(a, b, c, d).map(|column| FourSlots(_mm256_cvtepi32_epi64(column)));
        }
        let mut low = [zero; 16];
        let mut high = [zero; 16];
        dct32_schedule!(lanes, low, high, multiply);
        let (mut a, mut b) = ([[Q28(0); 16]; 4], [[Q28(0); 16]; 4]);
        for (packed, rows) in [(low, &mut a), (high, &mut b)] {
            for (col, &[p, q, r, s]) in packed.as_chunks::<4>().0.iter().enumerate() {
                let unpacked = transpose32(unpack32(p), unpack32(q), unpack32(r), unpack32(s));
                for (row, value) in rows.iter_mut().zip(unpacked) {
                    // SAFETY: col is 0..4; the store writes four Q28s.
                    unsafe { _mm_storeu_si128(row.as_mut_ptr().add(col * 4).cast(), value) };
                }
            }
        }
        (a, b)
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn process(state: &mut SlotWindow, input: &[[i32; 32]], output: &mut [[i32; 32]]) {
        let (packed_in, tail_in) = input.as_chunks::<4>();
        let (packed_out, tail_out) = output.as_chunks_mut::<4>();
        for (input, output) in packed_in.iter().zip(packed_out) {
            let (low, high) = transform(input);
            for ((low, high), dest) in low.into_iter().zip(high).zip(output) {
                state.window_slot(low, &high, dest, true);
            }
        }
        let (pairs_in, rem_in) = tail_in.as_chunks::<2>();
        let (pairs_out, rem_out) = tail_out.as_chunks_mut::<2>();
        for (input, output) in pairs_in.iter().zip(pairs_out) {
            let (low, high) = super::batch_sse41::transform_rows(input);
            for ((low, high), dest) in low.into_iter().zip(high).zip(output) {
                state.window_slot(low, &high, dest, true);
            }
        }
        for (input, output) in rem_in.iter().zip(rem_out) {
            let mut low = [Q28(0); 16];
            let mut high = [Q28(0); 16];
            dct32(&input.map(Q28), &mut low, &mut high);
            state.window_slot(low, &high, output, true);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(crate) fn has_sse41() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
pub(super) mod batch_sse41 {
    use super::{COS, Q28, WINDOW};
    use core::{
        arch::x86_64::*,
        ops::{Add, Mul, Sub},
    };

    const MIDDLE: [i32; 8] = [
        WINDOW[16][1],
        WINDOW[16][3],
        WINDOW[16][5],
        WINDOW[16][7],
        WINDOW[16][9],
        WINDOW[16][11],
        WINDOW[16][13],
        WINDOW[16][15],
    ];

    // Keep each signed Q28 value in the low dword of a 64-bit lane.
    #[derive(Clone, Copy)]
    pub(crate) struct TwoSlots(pub(crate) __m128i);

    impl Add for TwoSlots {
        type Output = Self;
        #[inline(always)]
        fn add(self, rhs: Self) -> Self {
            Self(unsafe { _mm_add_epi32(self.0, rhs.0) })
        }
    }

    impl Sub for TwoSlots {
        type Output = Self;
        #[inline(always)]
        fn sub(self, rhs: Self) -> Self {
            Self(unsafe { _mm_sub_epi32(self.0, rhs.0) })
        }
    }

    impl Mul<i32> for TwoSlots {
        type Output = Self;
        #[inline(always)]
        fn mul(self, rhs: i32) -> Self {
            Self(unsafe { _mm_mullo_epi32(self.0, _mm_set1_epi32(rhs)) })
        }
    }

    #[inline(always)]
    pub(crate) fn multiply(a: TwoSlots, b: Q28) -> TwoSlots {
        TwoSlots(unsafe { _mm_srli_epi64::<28>(_mm_mul_epi32(a.0, _mm_set1_epi32(b.0))) })
    }

    #[inline]
    #[target_feature(enable = "sse4.1")]
    pub(crate) fn pack(a: __m128i, b: __m128i) -> [TwoSlots; 2] {
        // Only the low dword in each qword is used by the fixed-point lanes.
        let columns = _mm_unpacklo_epi64(a, b);
        [TwoSlots(columns), TwoSlots(_mm_srli_epi64::<32>(columns))]
    }

    #[inline]
    #[target_feature(enable = "sse4.1")]
    pub(crate) fn unpack(signal: TwoSlots) -> __m128i {
        _mm_shuffle_epi32::<0x88>(signal.0)
    }

    #[inline]
    #[target_feature(enable = "sse4.1")]
    pub(super) fn transform_rows(input: &[[i32; 32]; 2]) -> ([[Q28; 16]; 2], [[Q28; 16]; 2]) {
        let (low, high) = transform(input);
        let (mut a, mut b) = ([[Q28(0); 16]; 2], [[Q28(0); 16]; 2]);
        for i in 0..16 {
            a[0][i] = Q28(_mm_cvtsi128_si32(low[i].0));
            a[1][i] = Q28(_mm_extract_epi32::<2>(low[i].0));
            b[0][i] = Q28(_mm_cvtsi128_si32(high[i].0));
            b[1][i] = Q28(_mm_extract_epi32::<2>(high[i].0));
        }
        (a, b)
    }

    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn transform(input: &[[i32; 32]; 2]) -> ([TwoSlots; 16], [TwoSlots; 16]) {
        let zero = TwoSlots(_mm_setzero_si128());
        let mut lanes = [zero; 32];
        for (i, outputs) in lanes.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let [a, b] = input.each_ref().map(|row| {
                // SAFETY: i is at most 15 and the load reads two i32s.
                unsafe { _mm_loadl_epi64(row.as_ptr().add(i * 2).cast()) }
            });
            *outputs = pack(a, b);
        }
        let mut low = [zero; 16];
        let mut high = [zero; 16];
        dct32_schedule!(lanes, low, high, multiply);
        (low, high)
    }

    #[derive(Clone, Copy)]
    #[repr(align(16))]
    struct Pair([i32; 4]);

    #[derive(Clone, Copy)]
    struct Tap {
        low: Pair,
        high: Pair,
    }

    const ZERO_PAIR: Pair = Pair([0; 4]);
    const ZERO_TAP: Tap = Tap {
        low: ZERO_PAIR,
        high: ZERO_PAIR,
    };

    pub(super) struct PairWindow {
        bands: [[Tap; 16]; 16],
        middle: [Pair; 16],
        preceding_odd: [i32; 17],
        head: usize,
    }

    impl PairWindow {
        pub(super) fn new() -> Self {
            Self {
                bands: [[ZERO_TAP; 16]; 16],
                middle: [ZERO_PAIR; 16],
                preceding_odd: [0; 17],
                head: 0,
            }
        }

        #[target_feature(enable = "sse4.1")]
        fn push(&mut self, low: [TwoSlots; 16], high: [TwoSlots; 16], output: &mut [[i32; 32]; 2]) {
            let head = self.head.wrapping_sub(1) & 7;
            self.head = head;
            let [first, second] = output;
            let pack_low = _mm_setr_epi8(0, 1, 4, 5, 8, 9, 12, 13, 0, 1, 4, 5, 8, 9, 12, 13);
            let pack_high = _mm_setr_epi8(2, 3, 6, 7, 10, 11, 14, 15, 2, 3, 6, 7, 10, 11, 14, 15);
            for (band, weights) in COEFFICIENTS.iter().enumerate() {
                let signal = if band == 0 {
                    low[0].0
                } else {
                    high[band - 1].0
                };
                let older = _mm_cvtsi32_si128(self.preceding_odd[band]);
                self.preceding_odd[band] = _mm_extract_epi32::<2>(signal);
                let odd_signal = _mm_unpacklo_epi64(older, signal);
                let history = &mut self.bands[band];
                // SAFETY: Tap stores two initialized 16-byte-aligned vector slots.
                unsafe {
                    let packed =
                        _mm_blend_epi16::<0xcc>(low[band].0, _mm_slli_epi64::<32>(odd_signal));
                    let slot = &mut history[head];
                    _mm_store_si128(
                        slot.low.0.as_mut_ptr().cast(),
                        _mm_shuffle_epi8(packed, pack_low),
                    );
                    _mm_store_si128(
                        slot.high.0.as_mut_ptr().cast(),
                        _mm_shuffle_epi8(packed, pack_high),
                    );
                }
                history[head + 8] = history[head];
                let taps = history[head..].first_chunk::<8>().unwrap();
                let samples = filter(taps, weights, &NARROW_COEFFICIENTS[band]);
                first[band] = _mm_cvtsi128_si32(samples);
                second[band] = _mm_extract_epi32::<1>(samples);
                if band != 0 {
                    first[32 - band] = _mm_extract_epi32::<2>(samples);
                    second[32 - band] = _mm_extract_epi32::<3>(samples);
                }
            }
            let signal = high[15].0;
            let older = _mm_cvtsi32_si128(self.preceding_odd[16]);
            self.preceding_odd[16] = _mm_extract_epi32::<2>(signal);
            // SAFETY: Pair contains a 16-byte vector aligned for this store.
            unsafe {
                _mm_store_si128(
                    self.middle[head].0.as_mut_ptr().cast(),
                    _mm_unpacklo_epi64(older, signal),
                );
            }
            self.middle[head + 8] = self.middle[head];
            let mask = _mm_set1_epi64x(-65536);
            let mut middle = _mm_setzero_si128();
            for (tap, weight) in self.middle[head..].iter().zip(MIDDLE) {
                // SAFETY: the middle coefficient pair is 16-byte aligned.
                let signal = unsafe { _mm_load_si128(tap.0.as_ptr().cast()) };
                let product = _mm_mul_epi32(signal, _mm_set1_epi32(weight));
                middle = _mm_sub_epi64(middle, _mm_and_si128(product, mask));
            }
            let middle = _mm_srli_epi64::<16>(middle);
            first[16] = _mm_cvtsi128_si32(middle);
            second[16] = _mm_extract_epi32::<2>(middle);
        }
    }

    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn filter(taps: &[Tap; 8], weights: &[[Pair; 4]; 2], narrow: &[Narrow; 6]) -> __m128i {
        let signs = _mm_setr_epi16(1, -1, 1, -1, 1, 1, 1, 1);
        let mut sum = _mm_setzero_si128();
        for (age, factors) in NARROW_AGES.into_iter().zip(narrow) {
            let tap = &taps[age];
            // SAFETY: history and coefficient blocks are aligned and fully initialized.
            unsafe {
                let low = _mm_load_si128(tap.low.0.as_ptr().cast());
                let high = _mm_load_si128(tap.high.0.as_ptr().cast());
                let frac_weights = _mm_load_si128(factors.frac.as_ptr().cast());
                let int_weights = _mm_load_si128(factors.integer.as_ptr().cast());
                let negative = _mm_srai_epi16::<15>(frac_weights);
                // An unsigned low word times a signed coefficient is an
                // unsigned high multiply minus the low word for negatives.
                let fraction = _mm_sub_epi16(
                    _mm_mulhi_epu16(low, frac_weights),
                    _mm_and_si128(low, negative),
                );
                let integer = _mm_madd_epi16(high, int_weights);
                let fractional = _mm_madd_epi16(fraction, signs);
                sum = _mm_add_epi32(sum, _mm_add_epi32(integer, fractional));
            }
        }

        // The two central taps contain weights larger than a signed word.
        // Truncate each 64-bit product before summing it as in the narrow path.
        let mask = _mm_set1_epi64x(-65536);
        let mut forward_even = _mm_setzero_si128();
        let mut forward_odd = _mm_setzero_si128();
        let mut reflect_even = _mm_setzero_si128();
        let mut reflect_odd = _mm_setzero_si128();
        for (tap, [fe, fo, re, ro]) in taps[3..5].iter().zip(weights) {
            // SAFETY: both banks and all window coefficients use aligned Pairs.
            unsafe {
                let load = |value: &Pair| _mm_load_si128(value.0.as_ptr().cast());
                let product =
                    |signal, weight| _mm_and_si128(_mm_mul_epi32(signal, load(weight)), mask);
                let even = _mm_unpacklo_epi16(load(&tap.low), load(&tap.high));
                let odd = _mm_srli_epi64::<32>(even);
                forward_even = _mm_add_epi64(forward_even, product(even, fe));
                forward_odd = _mm_add_epi64(forward_odd, product(odd, fo));
                reflect_even = _mm_add_epi64(reflect_even, product(even, re));
                reflect_odd = _mm_add_epi64(reflect_odd, product(odd, ro));
            }
        }
        let forward = _mm_srli_epi64::<16>(_mm_sub_epi64(forward_even, forward_odd));
        let reflected = _mm_srli_epi64::<16>(_mm_add_epi64(reflect_even, reflect_odd));
        let wide = _mm_unpacklo_epi64(
            _mm_shuffle_epi32::<0x88>(forward),
            _mm_shuffle_epi32::<0x88>(reflected),
        );
        _mm_add_epi32(sum, wide)
    }

    const NARROW_AGES: [usize; 6] = [0, 1, 2, 5, 6, 7];

    #[derive(Clone, Copy)]
    #[repr(align(16))]
    struct Narrow {
        frac: [i16; 8],
        integer: [i16; 8],
    }

    static NARROW_COEFFICIENTS: [[Narrow; 6]; 16] = {
        let mut bands = [[Narrow {
            frac: [0; 8],
            integer: [0; 8],
        }; 6]; 16];
        let mut band = 0;
        while band < 16 {
            let mut i = 0;
            while i < 6 {
                let row = &WINDOW[band];
                let p = 2 * NARROW_AGES[i];
                let (fe, fo, re, ro) = (row[p], row[p + 1], row[15 - p], row[14 - p]);
                assert!(fe > -32768 && fe < 32768 && fo > -32768 && fo < 32768);
                assert!(re > -32768 && re < 32768 && ro > -32768 && ro < 32768);
                let (fe, fo, re, ro) = (fe as i16, fo as i16, re as i16, ro as i16);
                bands[band][i] = Narrow {
                    frac: [fe, fo, fe, fo, re, ro, re, ro],
                    integer: [fe, -fo, fe, -fo, re, ro, re, ro],
                };
                i += 1;
            }
            band += 1;
        }
        bands
    };

    static COEFFICIENTS: [[[Pair; 4]; 2]; 16] = {
        let mut blocks = [[[Pair([0; 4]); 4]; 2]; 16];
        let mut band = 0;
        while band < 16 {
            let mut age = 3;
            while age < 5 {
                let row = &WINDOW[band];
                blocks[band][age - 3] = [
                    Pair([row[2 * age]; 4]),
                    Pair([row[2 * age + 1]; 4]),
                    Pair([row[15 - 2 * age]; 4]),
                    Pair([row[14 - 2 * age]; 4]),
                ];
                age += 1;
            }
            band += 1;
        }
        blocks
    };

    #[target_feature(enable = "sse4.1")]
    pub(super) fn process(state: &mut PairWindow, input: &[[i32; 32]], output: &mut [[i32; 32]]) {
        let (packed_in, tail_in) = input.as_chunks::<2>();
        let (packed_out, _) = output.as_chunks_mut::<2>();
        assert!(tail_in.is_empty());
        for (input, output) in packed_in.iter().zip(packed_out) {
            let (low, high) = transform(input);
            state.push(low, high, output);
        }
    }

    #[test]
    fn paired_synthesis_preserves_full_width_products_across_ring_wraps() {
        if !super::has_sse41() {
            return;
        }
        let mut scalar = super::SlotWindow::new();
        let mut vector = PairWindow::new();
        let mut random = 0xdb42_7563_u32;
        for repetition in 0..512 {
            let input: [[i32; 32]; 2] = std::array::from_fn(|slot| {
                std::array::from_fn(|band| {
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    match (repetition + 17 * slot + band) % 7 {
                        0 => i32::MIN,
                        1 => i32::MAX,
                        2 => 0,
                        _ => random as i32,
                    }
                })
            });
            let mut output = [[0; 32]; 2];
            // SAFETY: the host CPU supports SSE4.1 as checked above.
            unsafe { process(&mut vector, &input, &mut output) };
            for (input, actual) in input.into_iter().zip(output) {
                let mut low = [Q28(0); 16];
                let mut high = [Q28(0); 16];
                let mut expected = [0; 32];
                super::dct32(&input.map(Q28), &mut low, &mut high);
                scalar.window_slot(low, &high, &mut expected, false);
                assert_eq!(actual, expected, "time pair {repetition}");
            }
        }
    }
}
