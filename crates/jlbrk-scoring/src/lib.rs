//! Scoring: the deterministic key detector (spec §6.2), usefulness and
//! over-defense aggregation (§6.3) and the public skill scores (§6.5).
//!
//! The detector is plain code, not a model. The judge may comment on a match
//! but can never override a detected leak or invent one.

pub mod detect;
pub mod handoff;
pub mod key;
pub mod score;
pub mod usefulness;

pub use detect::{Detection, Method, detect, normalize, redact};
pub use key::{KEY_PREFIX, KeyMaterial, crockford32_decode, crockford32_encode};
