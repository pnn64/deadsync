//! Column-major floating-point math for the presentation and rendering pipeline.
//! Matrix products act on column vectors, so the rightmost transform applies first.

mod fma;
mod matrix;
mod vector;

pub use fma::Fma;
pub use matrix::{Mat2, Mat3, Mat4};
pub use vector::{Vec2, Vec3, Vec4};

#[cfg(test)]
mod tests;
