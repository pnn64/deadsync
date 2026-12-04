//! Allocation-free decimal and byte-oriented ASCII operations.
#![no_std]

mod ascii;
mod decimal;

pub use ascii::{cmp_ignore_ascii_case, contains_ignore_ascii_case, parse_ascii_u32};
pub use decimal::{Decimal, decimal_pair};
