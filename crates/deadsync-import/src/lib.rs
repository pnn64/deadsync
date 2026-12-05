//! Importing `ITGmania` + Simply Love profile data into `DeadSync` DTOs.
//!
//! This crate reads `ITGmania` profile files and translates their data into
//! `DeadSync` profile, score, and chart-resolution structures. It does not write
//! local profiles or mutate global game state; root import orchestration owns
//! that boundary.

pub mod app_runtime;
pub mod detect;
pub mod itg;
pub mod options;
pub mod pipeline;
pub mod resolver;
pub use deadlib_serialize::xml;

#[cfg(test)]
mod pipeline_tests;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../tests/support/allocations.rs"]
mod perf_alloc;
