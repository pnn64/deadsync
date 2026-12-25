//! Inline, fixed-capacity and dense hash collections without runtime dependencies.
//!
//! The compact storage and capacity contracts follow SmallVec and ArrayVec.
//! See LICENSE-smallvec-MIT and LICENSE-arrayvec-MIT for their licensing.
#![no_std]

#[doc(hidden)]
pub extern crate alloc;

mod array_vec;
#[doc(hidden)]
pub mod bit_mask;
pub mod hash_map;
mod hash_set;
mod move_front;
mod raw;
mod small_vec;

pub use array_vec::{ArrayVec, CapacityError};
pub use hash_map::{Equivalent, HashMap};
pub use hash_set::HashSet;
pub use move_front::move_front;
pub use small_vec::{Array, SmallVec};

/// Construct an inline vector with the same capacity and repetition semantics
/// as the previous collection API.
#[macro_export]
macro_rules! smallvec {
    (@one $element:expr) => { 1usize };
    () => { $crate::SmallVec::new() };
    ($element:expr; $n:expr) => { $crate::SmallVec::from_elem($element, $n) };
    ($($element:expr),+ $(,)?) => {{
        let count = 0usize $(+ $crate::smallvec!(@one $element))+;
        let mut v = $crate::SmallVec::new();
        if count <= v.inline_size() {
            $(v.push($element);)*
            v
        } else {
            $crate::SmallVec::from_vec($crate::alloc::vec![$($element),+])
        }
    }};
}
