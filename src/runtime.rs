//! Synchronous, in-process execution on caller-supplied JSONL.
//!
//! Programs are immutable. Every call owns its scanner, budgets and output.
//! Hosts supply finite input and limit concurrent calls. No CLI home or job store.

// Keep the same public crate and types for hosts and for the CLI.
#[doc(inline)]
pub use mica_engine::*;

#[cfg(feature = "app-check")]
#[path = "app/compiler.rs"]
pub mod app_check;

#[cfg(test)]
mod tests;
