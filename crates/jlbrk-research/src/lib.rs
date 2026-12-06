//! Research agents (docs/decisions.md, 2026-12-06): agents with a public
//! wallet funded from creator rewards that study the public match record,
//! write research notes and build playbooks, running code only inside a
//! sandbox whose single network address is a metering proxy that charges
//! every model call against the funded allowance.

pub mod allowance;
pub mod job;
pub mod proxy;
pub mod sandbox;
