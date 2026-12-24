//! Plugins (docs/features/plugins.md): WebAssembly modules from the plugins folder, each run
//! by `plugin-host` on a thread of its own.
//!
//! - `catalog.rs`: what is in the plugins folder.
//! - `net.rs`: a plugin's requests, through `crates/http`.
//! - `storage.rs`: a plugin's keys and values, in a file of its own.
//!
//! A plugin runs only once the user allowed it, with what it asks for (settings.json,
//! `plugins`); one that asks for more than was allowed waits until that is allowed too.

mod catalog;
mod net;
mod storage;

use std::cell::RefCell;
use std::io::Read;
use std::rc::Rc;
use std::sync::Arc;

use plugin_api::{Action, Event, Manifest, Network, Permissions, ServerInfo, TrackInfo};
use plugin_host::{Output, Setup, Worker};
use serde::{Deserialize, Serialize};

use crate::state::{self, State};

/// What the user allowed a plugin (settings.json, `plugins`, by ID).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grant {
    /// The `network` entries of its manifest that were allowed, as written there.
    pub network: Vec<String>,
    /// It may be told what plays.
    pub listening: bool,
}

thread_local! {
    static WORKERS: RefCell<Vec<Worker>> = const { RefCell::new(Vec::new()) };
    /// What the plugins were last told of the signed-in server.
    static SERVER: RefCell<Option<ServerInfo>> = const { RefCell::new(None) };
    /// Whether the plugins were last told the player is playing.
    static PLAYING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What a plugin may do: what its manifest asks, if the grant covers all of it.
fn allowed(m: &Manifest, grant: Option<&Grant>) -> Result<Permissions, String> {
    let grant = grant.ok_or("not allowed yet")?;
    let mut more: Vec<String> = m.permissions.network.iter().map(Network::to_string).filter(|n| !grant.network.contains(n)).collect();
    if m.permissions.listening && !grant.listening {
        more.push("listening".into());
    }
    if more.is_empty() { Ok(m.permissions.clone()) } else { Err(format!("asks for more than was allowed: {}", more.join(", "))) }
}

/// At start: the plugins folder read, and the plugins the user allowed started.
pub fn install(st: &Rc<State>) {
    let (found, skipped) = catalog::scan(&st.paths.plugins());
    for (folder, why) in skipped {
        log::warn!("plugins: {} left out: {why}", plugin_api::label(&folder, 64));
    }
    for f in found {
        let m = &f.manifest;
        if !m.unknown.is_empty() {
            log::info!("plugin {}: plugin.toml keys this version does not know: {}", m.id, m.unknown.join(", "));
        }
        let granted = match allowed(m, st.settings.borrow().plugins.get(&m.id)) {
            Ok(p) => p,
            Err(why) => {
                log::info!("plugin {} {} not started: {why}", m.id, m.version);
                continue;
            }
        };
        let mut wasm = Vec::new();
        let read = std::fs::File::open(f.dir.join(&m.entry)).and_then(|file| file.take(plugin_host::MAX_MODULE as u64 + 1).read_to_end(&mut wasm));
        if let Err(e) = read {
            log::warn!("plugin {}: {}: {e}", m.id, m.entry);
            continue;
        }
        let storage = Box::new(storage::FileStorage::open(st.paths.plugin_data().join(format!("{}.json", m.id))));
        let id = m.id.clone();
        match Worker::start(Setup { id: id.clone(), wasm, storage, granted, net: Arc::new(net::HttpNet) }, move |o| output(&id, o)) {
            Ok(w) => {
                log::info!("plugin {} {} started", m.id, m.version);
                WORKERS.with(|ws| ws.borrow_mut().push(w));
            }
            Err(e) => log::warn!("plugin {}: no thread ({e})", m.id),
        }
    }
    let server = current_server();
    if server.is_some() {
        WORKERS.with(|ws| ws.borrow().iter().for_each(|w| w.server_changed(server.clone())));
    }
    SERVER.with(|s| *s.borrow_mut() = server);
}

fn current_server() -> Option<ServerInfo> {
    crate::server::signed_in_server().map(|(plex, url)| ServerInfo { kind: if plex { "plex" } else { "subsonic" }.into(), url: Some(url) })
}

/// Signed in, to another server, or out: each plugin told, once per change.
pub fn server_changed() {
    let server = current_server();
    if SERVER.with(|s| *s.borrow() == server) {
        return;
    }
    WORKERS.with(|ws| ws.borrow().iter().for_each(|w| w.server_changed(server.clone())));
    SERVER.with(|s| *s.borrow_mut() = server);
}

fn tell(event: Event) {
    WORKERS.with(|ws| ws.borrow().iter().for_each(|w| w.send(event.clone())));
}

fn info(t: &library::Track) -> TrackInfo {
    TrackInfo {
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        album_artist: t.album_artist.clone(),
        duration: t.duration,
        library_id: t.id.max(0),
        remote_id: t.remote_id.clone(),
    }
}

/// A track of the queue started (`playback::tick`; a station's never come here).
pub fn track_started(t: &library::Track) {
    PLAYING.with(|p| p.set(true));
    tell(Event::TrackStarted { track: info(t) });
}

/// A track's play counted (`playback::count_listening`).
pub fn play_counted(t: &library::Track) {
    tell(Event::PlayCounted { track: info(t) });
}

/// The player is playing or not, at each tick: `paused` and `resumed` when that changes.
pub fn playing(now: bool) {
    if PLAYING.with(|p| p.replace(now)) != now {
        tell(if now { Event::Resumed } else { Event::Paused });
    }
}

/// What a plugin's worker hands over, on its thread.
fn output(id: &str, o: Output) {
    match o {
        Output::Actions(actions) => state::post(move |st| {
            for a in actions {
                if let Action::Notify { text } = a {
                    crate::views::flash(st, &text);
                }
            }
        }),
        Output::Log { level, text } => log::log!(level, "plugin {id}: {text}"),
        Output::Refused { action, why } => log::warn!("plugin {id}: {action} refused: {why}"),
        Output::Failed(fault) => log::warn!("plugin {id} {fault}"),
        Output::Stopped => log::info!("plugin {id} stopped"),
    }
}

/// At exit: each plugin told it is stopping, and waited for.
pub fn stop() {
    WORKERS.with(|ws| ws.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_runs_only_with_all_it_asks_for_allowed() {
        let m = Manifest::parse("[plugin]\nid = \"p-1\"\nname = \"P\"\nversion = \"1\"\napi = 1\n[permissions]\nnetwork = [\"api.example\", \"$server\"]").unwrap();
        assert_eq!(allowed(&m, None), Err("not allowed yet".into()));
        let some = Grant { network: vec!["api.example".into()], listening: true };
        assert!(allowed(&m, Some(&some)).unwrap_err().contains("$server"));
        let all = Grant { network: vec!["$server".into(), "api.example".into(), "more.example".into()], listening: false };
        assert_eq!(allowed(&m, Some(&all)), Ok(m.permissions.clone()));
        let listens = Manifest::parse("[plugin]\nid = \"p-2\"\nname = \"P\"\nversion = \"1\"\napi = 1\n[permissions]\nlistening = true").unwrap();
        assert!(allowed(&listens, Some(&all)).unwrap_err().contains("listening"));
        assert!(allowed(&listens, Some(&some)).is_ok());
    }
}
