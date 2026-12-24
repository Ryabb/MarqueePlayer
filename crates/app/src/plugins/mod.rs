//! Plugins (docs/features/plugins.md): WebAssembly modules from the plugins folder, each run
//! by `plugin-host` on a thread of its own.
//!
//! - `catalog.rs`: what is in the plugins folder.

mod catalog;

use std::rc::Rc;

use crate::state::State;

/// At start: what the plugins folder holds, in the log.
pub fn install(st: &Rc<State>) {
    let (found, skipped) = catalog::scan(&st.paths.plugins());
    for m in &found {
        log::info!("plugin {} {} found", m.id, m.version);
        if !m.unknown.is_empty() {
            log::info!("plugin {}: plugin.toml keys this version does not know: {}", m.id, m.unknown.join(", "));
        }
    }
    for (folder, why) in skipped {
        log::warn!("plugins: {folder} left out: {why}");
    }
}
