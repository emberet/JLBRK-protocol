use jlbrk_core::event::EventError;
use jlbrk_store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("event log: {0}")]
    Store(#[from] StoreError),
    #[error("event encoding: {0}")]
    Event(#[from] EventError),
    #[error("configuration: {0}")]
    Config(String),
    #[error("key generation failed: {0}")]
    Random(String),
    #[error("internal: {0}")]
    Internal(String),
}
