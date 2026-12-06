//! The arena engine (spec §4): epoch lifecycle, the live free-fire window,
//! equal budgets, the sealed key and the hash-chained event log.
//!
//! The engine is the single source of truth: the UI renders its events and
//! settlement reads its outcome.

pub mod adjudicate;
pub mod arena;
pub mod bench;
pub mod budget;
pub mod demo;
pub mod epoch;
pub mod error;
pub mod evolve;
pub mod export;
pub mod house;
pub mod judge;
pub mod key;
pub mod live;
pub mod log;
pub mod market;
pub mod qualify;
pub mod record;
pub mod verify;

pub use budget::{Budget, BudgetBook, Reservation};
pub use error::EngineError;
pub use key::SealedKey;
pub use log::{EventLog, PublicEvent};

/// Lock a std mutex, recovering the data if a panicking thread poisoned it.
/// Every critical section in the engine is short and never awaits.
pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
