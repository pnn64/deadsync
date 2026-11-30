//! SILK stereo prediction levels.

use crate::silk::macros::*;
use crate::silk::tables::SILK_STEREO_PRED_QUANT_Q13;

/// Interpolate one Q13 predictor level from the SILK quantization table.
#[inline]
pub(crate) fn stereo_pred_level_q13(i: usize, j: i32) -> i32 {
    let low_q13 = SILK_STEREO_PRED_QUANT_Q13[i] as i32;
    // SILK_FIX_CONST(0.5 / STEREO_QUANT_SUB_STEPS, 16) = round(0.1 * 65536)
    let step_q13 = silk_smulwb(SILK_STEREO_PRED_QUANT_Q13[i + 1] as i32 - low_q13, 6554);
    silk_smlabb(low_q13, step_q13, 2 * j + 1)
}
