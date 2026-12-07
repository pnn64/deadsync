//! Dependency-free text primitives: decimal, ASCII, and Unicode normalization.
#![no_std]

extern crate alloc;

mod ascii;
pub mod bytes;
mod decimal;
pub mod unicode;

pub use ascii::{cmp_ignore_ascii_case, contains_ignore_ascii_case, parse_ascii_u32};
pub use decimal::{Decimal, decimal_pair};
