//! Agent cards, prompts and gated prompt patches (spec §5).
//!
//! Pure functions only: no I/O, no model calls. The engine owns the loops that
//! call models; this crate decides what those calls say and what changes to a
//! prompt are allowed.

pub mod card;
pub mod handoff;
pub mod parse;
pub mod patch;
pub mod prompt;
pub mod screen;

pub use card::{AgentCard, BoundedConfig, CardError, Part, Section};
pub use patch::{OpKind, PatchOp, PatchPolicy, PromptPatch, Rejection};
