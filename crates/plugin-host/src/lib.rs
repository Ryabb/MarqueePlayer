//! Runs plugins (docs/features/plugins.md, "How a plugin is built"). Nothing here touches the
//! window, the network or the disk.
//!
//! - `module.rs`: loading and checking a module (what it imports and exports), the host
//!   functions it may import, and calling it within its time ([`FUEL`]) and memory
//!   ([`MEMORY`]) budget.

mod module;

pub use module::{FUEL, Fault, Instance, LOG_LINES, MEMORY};
