//! Column-major floating-point math for the presentation and rendering pipeline.
//! Matrix products act on column vectors, so the rightmost transform applies first.

mod fma;
mod matrix;
mod vector;
mod wrap;

pub use fma::Fma;
pub use matrix::{Mat2, Mat3, Mat4};
pub use vector::{Vec2, Vec3, Vec4};
pub use wrap::Wrap;

#[cfg(test)]
mod tests;
