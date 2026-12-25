use deadlib_present::actors::FlatDraw;
use std::mem::ManuallyDrop;

/// Append a draw by writing it straight into the list.
///
/// `Vec::push` takes the finished value, so a draw of several hundred bytes is
/// built on the stack and then copied. Reserving first gives it a final address.
///
/// Two details keep the optimizer from staging the draw on the stack anyway: the
/// assignment below, which `ptr::write` or `MaybeUninit::write` would undo, and
/// a closure that only assembles the draw. Clone counted fields before the call.
#[inline(always)]
pub(crate) fn push_draw(draws: &mut Vec<FlatDraw>, draw: impl FnOnce() -> FlatDraw) {
    draws.reserve(1);
    let len = draws.len();
    let slot = draws.spare_capacity_mut()[0].as_mut_ptr();
    // SAFETY: the slot at `len` lies within the reserved capacity. Assigning
    // through `ManuallyDrop` initializes it without dropping its old bytes.
    unsafe {
        *slot.cast::<ManuallyDrop<FlatDraw>>() = ManuallyDrop::new(draw());
        draws.set_len(len + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_present::actors::{FlatPreparedU32, InlineU32Text, TextAlign};
    use deadlib_render_core::BlendMode;

    fn number(value: u32) -> FlatDraw {
        FlatDraw::PreparedU32(FlatPreparedU32 {
            align: [0.0; 2],
            offset: [value as f32, 0.0],
            color: [1.0; 4],
            font: "test",
            text: InlineU32Text::new(value),
            slot: 0,
            align_text: TextAlign::Center,
            z: 0,
            scale: [1.0; 2],
            blend: BlendMode::Alpha,
            shadow_len: [0.0; 2],
            shadow_color: [0.0; 4],
        })
    }

    #[test]
    fn push_draw_appends_in_order_and_grows_like_push() {
        let mut pushed = Vec::new();
        let mut placed = Vec::new();
        for value in 0..40 {
            pushed.push(number(value));
            push_draw(&mut placed, || number(value));
            assert_eq!(placed.capacity(), pushed.capacity());
        }
        assert_eq!(format!("{placed:?}"), format!("{pushed:?}"));
    }
}
