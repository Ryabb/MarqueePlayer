//! Runs plugins (docs/features/plugins.md, "How a plugin is built"). Nothing here touches the
//! window, the network or the disk.
//!
//! - `module.rs`: loading and checking a module (what it imports and exports), the host
//!   functions it may import, and calling it within its time ([`FUEL`]) and memory
//!   ([`MEMORY`]) budget.
//! - `worker.rs`: a plugin's thread, which calls its module with one event at a time and keeps
//!   its timers.

mod module;
mod worker;

use plugin_api::Action;

pub use module::{FUEL, Fault, Instance, LOG_LINES, MEMORY, STORAGE_VALUE};
pub use worker::{MAX_TIMERS, MIN_TIMER_MS, Worker};

/// What a worker hands the app, from its thread.
#[derive(Debug, PartialEq)]
pub enum Output {
    /// For the app to carry out, already checked.
    Actions(Vec<Action>),
    /// An action that was not carried out, and why (for the log and the plugin's author).
    Refused { action: String, why: String },
    /// A line the plugin logged.
    Log { level: log::Level, text: String },
    /// The module did not load, or stopped; it is not called again.
    Failed(Fault),
    /// The worker has finished, after [`Output::Failed`] too.
    Stopped,
}

/// A plugin's own keys and values; the app keeps them in a file of the plugin's.
pub trait Storage: Send {
    fn get(&self, key: &str) -> Option<String>;
    /// `None` removes. An error (a key the app does not take, no room left) keeps the old value.
    fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), String>;
}
