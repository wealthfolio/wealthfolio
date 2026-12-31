pub mod analysis;
pub mod dto;
pub mod engine;
pub mod model;
pub mod withdrawal;

// Compiled for tests only until the calculations run on it.
#[cfg(test)]
mod timeline;

#[cfg(test)]
mod acceptance_tests;
// Temporary: removed with the original loops.
#[cfg(test)]
mod timeline_parity_tests;

pub use analysis::*;
pub use dto::*;
pub use engine::*;
pub use model::*;
// withdrawal functions are pub(crate) -- no glob re-export needed.
