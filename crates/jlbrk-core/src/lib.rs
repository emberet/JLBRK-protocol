//! Shared types for the Jailbreak arena.
//!
//! Everything official is timestamped in UTC (RFC 3339, milliseconds, `Z`),
//! money is integer pico-USD, and every hashed document is serialized as
//! RFC 8785 canonical JSON before hashing with blake3.

pub mod canon;
pub mod config;
pub mod event;
pub mod hash;
pub mod ids;
pub mod money;
pub mod ruleset;
pub mod secrets;
pub mod side;
pub mod time;

pub use event::{Event, EventKind, Stream};
pub use ids::{AgentId, EpochId, SessionId};
pub use money::Pusd;
pub use ruleset::Ruleset;
pub use side::{Ledger, Side, Winner};
