//! Runs plugins (docs/features/plugins.md, "How a plugin is built"). Nothing here touches the
//! window, the network or the disk.
//!
//! - `module.rs`: loading and checking a module (what it imports and exports), the host
//!   functions it may import, and calling it within its time ([`FUEL`]) and memory
//!   ([`MEMORY`]) budget.

mod module;

pub use module::{FUEL, Fault, Instance, LOG_LINES, MEMORY, STORAGE_VALUE};

/// A plugin's own keys and values; the app keeps them in a file of the plugin's.
pub trait Storage: Send {
    fn get(&self, key: &str) -> Option<String>;
    /// `None` removes. An error (a key the app does not take, no room left) keeps the old value.
    fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), String>;
}
