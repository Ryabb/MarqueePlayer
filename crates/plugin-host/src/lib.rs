//! Runs plugins (docs/writing-plugins.md, "How a module talks to the app"). Nothing here touches
//! the window, the network or the disk: the app supplies a [`Net`] and a [`Storage`].
//!
//! - `module.rs`: loading and checking a module (what it imports and exports), the host
//!   functions it may import, and calling it within its time ([`FUEL`]) and memory
//!   ([`MEMORY`]) budget.
//! - `worker.rs`: a plugin's thread, which calls its module with one event at a time and keeps
//!   its timers and requests.
//! - `policy.rs`: where a plugin's requests may go.

mod module;
pub mod policy;
mod worker;

use plugin_api::{Action, HttpRequest, HttpResult};

pub use module::{FUEL, Fault, Instance, LOG_LINES, Lines, MAX_MODULE, MEMORY, TABLE};
pub use worker::{MAX_BEHIND, MAX_HELD_BODIES, MAX_IN_FLIGHT, MAX_QUEUED, MAX_QUEUED_BODIES, MAX_TIMERS, MAX_TOLD, MIN_ADD_MS, Setup, Worker, keep_last};

/// Given a request's answer, once, from any thread.
pub type Done = Box<dyn FnOnce(HttpResult) + Send>;

/// How the app sends a plugin's requests (through `crates/http`).
pub trait Net: Send + Sync {
    fn request(&self, req: HttpRequest, done: Done);
}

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
    /// Called after each call of the module: what `set` changed during it is written down, once,
    /// however many values it set. An error is why it was not.
    fn flush(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// When what `flush` held back is to be written, if it held anything back: the worker
    /// calls `flush` again then, with no call of the module.
    fn due(&self) -> Option<std::time::Instant> {
        None
    }
}
