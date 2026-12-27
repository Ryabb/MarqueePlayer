//! Plugins (docs/features/plugins.md): WebAssembly modules from the plugins folder, and those
//! that come with the app, each run
//! by `plugin-host` on a thread of its own, and Settings > Connections > Plugins, where each is
//! allowed or not.
//!
//! - `artist.rs`: artist pages a plugin arranges.
//! - `bundled.rs`: the plugins that come with the app.
//! - `catalog.rs`: what is in the plugins folder.
//! - `controls.rs`: what a plugin adds to the app's own places: entries in the menus of songs,
//!   albums, artists and playlists, a button in the queue panel and on the player bar.
//! - `images.rs`: the pictures of a plugin's tiles.
//! - `net.rs`: a plugin's requests, through `crates/http`.
//! - `pages.rs`: a plugin's pages, in the sidebar and on screen.
//! - `queue.rs`: what plays from the queue and how much of it is left, and songs added to it.
//! - `search.rs`: a plugin's section of Search.
//! - `storage.rs`: a plugin's keys and values, in a file of its own.
//! - `update.rs`: a plugin's updates, from where its manifest says they are published.
//!
//! A plugin runs only once the user allowed it, with what it asks for (settings.json,
//! `plugins`); one that asks for more than was allowed waits until that is allowed too.

pub mod artist;
mod bundled;
mod catalog;
pub mod controls;
mod images;
mod net;
pub mod pages;
pub mod queue;
pub mod search;
mod storage;
pub mod update;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Read;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use plugin_api::{Action, Event, Manifest, Network, Permissions, Place, ServerInfo, TrackInfo};
use plugin_host::{Output, Setup, Worker};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::state::{self, State};
use crate::{PluginRow, Plugins};

/// What the user allowed a plugin (settings.json, `plugins`, by ID).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grant {
    /// The `network` entries of its manifest that were allowed, as written there.
    pub network: Vec<String>,
    /// It may be told what plays.
    pub listening: bool,
    /// It may read the library.
    pub library: bool,
    /// It may be told what is searched for.
    pub search: bool,
    /// It may be told what plays from the queue and how much of it is left, and add to its end.
    pub queue: bool,
    /// It may be given hosts the user types (`user_network`).
    pub user_network: bool,
    /// The hosts the user typed for it and allowed (Settings > Connections > Plugins), as
    /// `plugin_api::manifest::host` reads them. They are the user's, so an update keeps them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
}

impl Grant {
    /// All that a manifest asks for.
    fn of(p: &Permissions) -> Grant {
        Grant { network: p.network.iter().map(Network::to_string).collect(), listening: p.listening, library: p.library, search: p.search, queue: p.queue, user_network: p.user_network.is_some(), hosts: Vec::new() }
    }

    fn covers(&self, p: &Permissions) -> bool {
        p.network.iter().all(|n| self.network.contains(&n.to_string())) && (self.listening || !p.listening) && (self.library || !p.library) && (self.search || !p.search) && (self.queue || !p.queue) && (self.user_network || p.user_network.is_none())
    }

    /// What a plugin asking `p` runs with: `p`, and the hosts the user typed for it when it asks
    /// for them.
    fn granted(&self, p: &Permissions) -> Permissions {
        let mut granted = p.clone();
        if p.user_network.is_some() {
            granted.network.extend(self.typed(p).iter().map(|h| Network::Host(h.clone())));
        }
        granted
    }

    /// The hosts the user typed for a plugin asking `p`: none unless it asks for them.
    fn typed(&self, p: &Permissions) -> &[String] {
        if p.user_network.is_some() { &self.hosts } else { &[] }
    }
}

/// Why an allowed plugin is not running.
#[derive(Clone, Copy, PartialEq)]
enum Problem {
    /// It asks for more than was allowed (it was updated).
    AsksMore,
    /// Its module did not load, or it stopped with an error.
    Failed,
}

struct Entry {
    found: catalog::Found,
    worker: Option<Worker>,
    problem: Option<Problem>,
    /// Its worker's run (`start`), 0 while none runs. What a worker hands over is carried out
    /// only while its run is this one: a plugin turned off is not heard from again, even when
    /// its worker answers before it has stopped.
    run: u64,
    /// The thread last started for it, to start or stop a worker: the next waits for it, so
    /// that two of its workers never run on its storage at once.
    pending: Option<JoinHandle<()>>,
    /// What its worker runs with: its manifest's permissions and the hosts the user typed.
    granted: Permissions,
}

thread_local! {
    static PLUGINS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    /// What the plugins were last told of the signed-in server.
    static SERVER: RefCell<Option<ServerInfo>> = const { RefCell::new(None) };
    /// Whether the plugins were last told the player is playing.
    static PLAYING: Cell<bool> = const { Cell::new(false) };
    /// The last run started, of any plugin.
    static RUNS: Cell<u64> = const { Cell::new(0) };
    /// The lines each plugin's actions left out have had this minute.
    static LEFT_OUT: RefCell<BTreeMap<String, plugin_host::Lines>> = const { RefCell::new(BTreeMap::new()) };
}

/// Logged, at info: what `plugin` asked for left out, and why; within the lines a minute its
/// own log may have, so a plugin asking again and again does not fill the log.
fn left_out(plugin: &str, what: &str, why: &str) {
    LEFT_OUT.with(|l| {
        let mut l = l.borrow_mut();
        let lines = l.entry(plugin.into()).or_default();
        if lines.take(|over| log::info!("plugin {plugin}: {over}")) {
            log::info!("plugin {plugin}: {what} left out: {why}");
        }
    });
}

/// At start: the plugins folder read, and the plugins the user allowed started.
pub fn install(st: &Rc<State>) {
    let dir = st.paths.plugins();
    update::recover(&dir);
    let (mut found, mut skipped) = catalog::scan(&dir);
    // Those that come with the app first. A folder under one's ID is not taken for it, so what
    // the user allowed it is never given another plugin.
    let bundled = bundled::found();
    found.retain(|f| {
        let theirs = bundled.iter().any(|b| b.manifest.id == f.manifest.id);
        if theirs {
            skipped.push((f.manifest.id.clone(), "the ID of a plugin that comes with Marquee Player".into()));
        }
        !theirs
    });
    let found: Vec<catalog::Found> = bundled.into_iter().chain(found).collect();
    // A folder gone takes what it was allowed with it: another plugin put there later under its
    // ID is not allowed for it. Not when the folder cannot be read at all.
    if std::fs::read_dir(&dir).map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |_| true) {
        let gone: Vec<String> = st.settings.borrow().plugins.keys().filter(|id| !found.iter().any(|f| f.manifest.id == **id) && !skipped.iter().any(|(n, _)| n == *id)).cloned().collect();
        if !gone.is_empty() {
            log::info!("plugins: no longer in the plugins folder, so no longer allowed: {}", gone.join(", "));
            st.settings.borrow_mut().plugins.retain(|id, _| !gone.contains(id));
            st.save_settings_soon();
        }
    }
    for (folder, why) in skipped {
        log::warn!("plugins: {} left out: {why}", plugin_api::label(&folder, 64));
    }
    let server = current_server();
    net::set_server(server.as_ref().and_then(|s| s.url.as_deref()));
    SERVER.with(|s| *s.borrow_mut() = server);
    let mut entries: Vec<Entry> = found.into_iter().map(|found| Entry { found, worker: None, problem: None, run: 0, pending: None, granted: Permissions::default() }).collect();
    // Read again (the bench): the workers already running stop first.
    let mut old = PLUGINS.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for o in &mut old {
        stop_worker(o);
        if let Some(e) = entries.iter_mut().find(|e| e.found.manifest.id == o.found.manifest.id) {
            e.pending = o.pending.take();
        }
    }
    for e in &mut entries {
        let m = &e.found.manifest;
        if !m.unknown.is_empty() {
            log::info!("plugin {}: plugin.toml keys this version does not know: {}", m.id, m.unknown.join(", "));
        }
        match st.settings.borrow().plugins.get(&m.id) {
            None => log::info!("plugin {} {} not allowed", m.id, m.version),
            Some(g) if !g.covers(&m.permissions) => {
                log::info!("plugin {} {} not started: it asks for more than was allowed", m.id, m.version);
                e.problem = Some(Problem::AsksMore);
            }
            Some(_) => start(st, e),
        }
    }
    PLUGINS.with(|p| *p.borrow_mut() = entries);
    show(st);
    crate::sidebar::refresh(st);
}

/// Each plugin found, running or not, in order.
fn found() -> Vec<catalog::Found> {
    PLUGINS.with(|p| p.borrow().iter().map(|e| e.found.clone()).collect())
}

/// `f` with each running plugin's manifest, in order.
fn each_running(mut f: impl FnMut(&Manifest)) {
    PLUGINS.with(|p| p.borrow().iter().filter(|e| e.worker.is_some()).for_each(|e| f(&e.found.manifest)));
}

/// The first of `f`'s answers for the running plugins' pages (plugin ID, page ID, title).
fn each_page<T>(mut f: impl FnMut(&str, &str, &str) -> Option<T>) -> Option<T> {
    let mut found = None;
    each_running(|m| {
        if found.is_none() {
            found = m.pages.iter().find_map(|p| f(&m.id, &p.id, &p.title));
        }
    });
    found
}

/// Its place in the plugins list.
fn order(id: &str) -> usize {
    PLUGINS.with(|p| p.borrow().iter().position(|e| e.found.manifest.id == id).unwrap_or(usize::MAX))
}

/// Sent to the plugin `id`, if it runs.
fn send(id: &str, event: Event) {
    PLUGINS.with(|p| p.borrow().iter().filter(|e| e.found.manifest.id == id).filter_map(|e| e.worker.as_ref()).for_each(|w| w.send(event.clone())));
}

/// Off the UI thread (`mp-plugin-start`), once its last worker has stopped: its module read,
/// and its storage; then its worker started (`started`).
fn start(st: &Rc<State>, e: &mut Entry) {
    let run = RUNS.with(|r| {
        r.set(r.get() + 1);
        r.get()
    });
    let m = &e.found.manifest;
    let (id, source, entry, data) = (m.id.clone(), e.found.source.clone(), m.entry.clone(), st.paths.plugin_data().join(format!("{}.json", m.id)));
    let last = e.pending.take();
    let thread = std::thread::Builder::new().name("mp-plugin-start".into()).spawn(move || {
        if let Some(t) = last {
            let _ = t.join();
        }
        let read = match source {
            catalog::Source::Bundled(wasm) => Ok(wasm.to_vec()),
            catalog::Source::Folder(dir) => {
                let mut wasm = Vec::new();
                std::fs::File::open(dir.join(entry)).and_then(|file| file.take(plugin_host::MAX_MODULE as u64 + 1).read_to_end(&mut wasm)).map(|_| wasm)
            }
        };
        let storage = storage::FileStorage::open(data);
        state::post(move |st| started(st, &id, run, read, storage));
    });
    match thread {
        Ok(t) => {
            e.run = run;
            e.pending = Some(t);
        }
        Err(err) => {
            log::warn!("plugin {}: no thread ({err})", m.id);
            e.problem = Some(Problem::Failed);
        }
    }
}

/// On the UI thread: the module of `id`'s `run` read, or not. Its worker starts, unless the
/// plugin was turned off (or off and on again) meanwhile.
fn started(st: &Rc<State>, id: &str, run: u64, wasm: std::io::Result<Vec<u8>>, storage: storage::FileStorage) {
    let this = PLUGINS.with(|p| {
        let mut p = p.borrow_mut();
        let Some(e) = p.iter_mut().find(|e| e.found.manifest.id == id && e.run == run) else { return false };
        let m = &e.found.manifest;
        let wasm = match wasm {
            Ok(wasm) => wasm,
            Err(err) => {
                log::warn!("plugin {}: {}: {err}", m.id, m.entry);
                e.problem = Some(Problem::Failed);
                e.run = 0;
                return true;
            }
        };
        let pages = m.pages.iter().map(|p| p.id.clone()).collect();
        let controls = m.controls.iter().filter(|c| matches!(c.place, Place::Queue | Place::Player)).map(|c| c.id.clone()).collect();
        let grant = st.settings.borrow().plugins.get(id).cloned().unwrap_or_default();
        let typed = grant.typed(&m.permissions).to_vec();
        e.granted = grant.granted(&m.permissions);
        net::set_chosen(id, e.granted.network.contains(&Network::SignedInServer), typed.clone());
        let setup = Setup { id: id.into(), wasm, storage: Box::new(storage), granted: e.granted.clone(), net: Arc::new(net::HttpNet { plugin: id.into() }), pages, controls };
        let of = id.to_string();
        match Worker::start(setup, move |o| output(&of, run, o)) {
            Ok(w) => {
                log::info!("plugin {} {} started", m.id, m.version);
                if let Some(server) = SERVER.with(|s| s.borrow().clone()) {
                    w.server_changed(Some(server));
                }
                w.send(language());
                if m.permissions.user_network.is_some() {
                    w.send(Event::HostsChanged { hosts: typed });
                }
                // What it would have been told had it run already (its worker leaves out what
                // it is not allowed).
                search::told().into_iter().chain(artist::on_screen(st)).chain(queue::now(st)).for_each(|e| w.send(e));
                e.worker = Some(w);
                e.problem = None;
            }
            Err(err) => {
                log::warn!("plugin {}: no thread ({err})", m.id);
                e.problem = Some(Problem::Failed);
                e.run = 0;
            }
        }
        true
    });
    if this {
        show(st);
        crate::sidebar::refresh(st);
        // Started from its own page in Settings: its page of settings drawn there.
        if st.app.upgrade().is_some_and(|app| app.global::<Plugins>().get_detail().id == id) {
            pages::settings_opened(st, id);
        }
    }
}

/// Settings' switch: allowed with all it asks for, and started; or no longer, and stopped.
pub fn allow(st: &Rc<State>, id: &str, on: bool) {
    PLUGINS.with(|p| {
        let mut p = p.borrow_mut();
        let Some(e) = p.iter_mut().find(|e| e.found.manifest.id == id) else { return };
        if on {
            // Allowed again (it asked for more): the hosts the user typed stay.
            let hosts = st.settings.borrow().plugins.get(id).map(|g| g.hosts.clone()).unwrap_or_default();
            st.settings.borrow_mut().plugins.insert(id.into(), Grant { hosts, ..Grant::of(&e.found.manifest.permissions) });
            if e.run == 0 {
                start(st, e);
            }
        } else {
            st.settings.borrow_mut().plugins.remove(id);
            e.problem = None;
            stop_worker(e);
        }
    });
    if !on {
        forget(st, id);
    }
    st.save_settings_soon();
    show(st);
    crate::sidebar::refresh(st);
}

/// Its worker stopped, off the UI thread (`mp-plugin-stop`): a call under way may take up to
/// its fuel to end. The next to start waits for it.
fn stop_worker(e: &mut Entry) {
    e.run = 0;
    if let Some(w) = e.worker.take() {
        w.stop();
        let last = e.pending.take();
        let stop = move || {
            if let Some(t) = last {
                let _ = t.join();
            }
            drop(w);
        };
        e.pending = std::thread::Builder::new().name("mp-plugin-stop".into()).spawn(stop).ok();
    }
}

/// What the plugin `id` showed and arranged, and its pictures, let go.
fn forget(st: &Rc<State>, id: &str) {
    pages::forget(st, id);
    artist::forget(st, id);
    images::forget(id);
    search::forget(st, id);
    controls::forget(id);
    net::set_chosen(id, false, Vec::new());
}

/// The plugin `id`, changed in its folder (updated): read again, what it showed forgotten, and
/// started again when what was allowed covers what it now asks.
fn reload(st: &Rc<State>, id: &str) {
    let read = catalog::read(&st.paths.plugins().join(id), id);
    forget(st, id);
    PLUGINS.with(|p| {
        let mut p = p.borrow_mut();
        let Some(e) = p.iter_mut().find(|e| e.found.manifest.id == id) else { return };
        stop_worker(e);
        e.problem = None;
        match read {
            Ok(manifest) => e.found.manifest = manifest,
            Err(why) => {
                log::warn!("plugin {id}: {why}");
                e.problem = Some(Problem::Failed);
                return;
            }
        }
        match st.settings.borrow().plugins.get(id) {
            None => {}
            Some(g) if !g.covers(&e.found.manifest.permissions) => {
                log::info!("plugin {id} {} not started: it asks for more than was allowed", e.found.manifest.version);
                e.problem = Some(Problem::AsksMore);
            }
            Some(_) => start(st, e),
        }
    });
    show(st);
    crate::sidebar::refresh(st);
}

/// A host typed for the plugin `id` on its row in Settings, and Allow clicked: kept with what it
/// was allowed, and the plugin started again with it. Said so when it is not a host, or one too
/// many: false then, so what was typed stays to be put right.
pub fn add_host(st: &Rc<State>, id: &str, typed: &str) -> bool {
    let Some(host) = plugin_api::manifest::host(typed) else {
        crate::views::flash(st, &tr!("Not a host: type a name or address, with its port if it needs one, such as music.example.net:4533"));
        return false;
    };
    let asks = PLUGINS.with(|p| p.borrow().iter().any(|e| e.found.manifest.id == id && e.found.manifest.permissions.user_network.is_some()));
    {
        let mut settings = st.settings.borrow_mut();
        let Some(g) = settings.plugins.get_mut(id).filter(|_| asks) else { return false };
        if g.hosts.contains(&host) {
            return true;
        }
        if g.hosts.len() >= plugin_api::manifest::MAX_USER_HOSTS {
            drop(settings);
            crate::views::flash(st, &tr!("A plugin may be allowed at most {} hosts you type", plugin_api::manifest::MAX_USER_HOSTS));
            return false;
        }
        g.hosts.push(host);
    }
    // Not which: the log goes into Copy diagnostics.
    log::info!("plugin {id}: a host the user typed allowed");
    hosts_changed(st, id);
    true
}

/// Remove clicked by one of the hosts the user typed for the plugin `id`: no longer reached,
/// once the plugin has started again without it.
pub fn remove_host(st: &Rc<State>, id: &str, host: &str) {
    let removed = st.settings.borrow_mut().plugins.get_mut(id).is_some_and(|g| {
        let before = g.hosts.len();
        g.hosts.retain(|h| h != host);
        g.hosts.len() < before
    });
    if removed {
        log::info!("plugin {id}: a host the user typed no longer allowed");
        hosts_changed(st, id);
    }
}

/// The hosts the user typed for the plugin `id` changed: kept, and the plugin started again with
/// them, as when it is turned off and on.
fn hosts_changed(st: &Rc<State>, id: &str) {
    st.save_settings_soon();
    forget(st, id);
    PLUGINS.with(|p| {
        let mut p = p.borrow_mut();
        let Some(e) = p.iter_mut().find(|e| e.found.manifest.id == id) else { return };
        let running = e.run != 0;
        stop_worker(e);
        if running {
            start(st, e);
        }
    });
    show(st);
    crate::sidebar::refresh(st);
}

/// The plugin `id` stopped with an error: its worker let go, what it showed forgotten (its
/// pages leave the sidebar), and its row says so.
fn failed(st: &Rc<State>, id: &str) {
    PLUGINS.with(|p| {
        if let Some(e) = p.borrow_mut().iter_mut().find(|e| e.found.manifest.id == id) {
            e.problem = Some(Problem::Failed);
            stop_worker(e);
        }
    });
    forget(st, id);
    show(st);
    crate::sidebar::refresh(st);
}

pub fn open_folder(st: &Rc<State>) {
    let path = st.paths.plugins();
    if std::fs::create_dir_all(&path).is_err() || !crate::explorer::open_folder(&path) {
        crate::views::flash(st, &tr!("Could not open the plugins folder"));
    }
}

/// What a plugin asks to be allowed, and what it adds to the app's own places, for Settings.
fn asks(m: &Manifest) -> String {
    let p = &m.permissions;
    let mut parts = Vec::new();
    if !p.network.is_empty() {
        let hosts: Vec<String> = p.network.iter().map(|n| match n {
            Network::Host(h) => h.clone(),
            Network::Domain(_) => n.to_string(),
            Network::SignedInServer => tr!("the server you are signed in to"),
        }).collect();
        parts.push(tr!("Reaches {}.", hosts.join(", ")));
    }
    if p.listening {
        parts.push(tr!("Is told what you play."));
    }
    if p.library {
        parts.push(tr!("Reads your library."));
    }
    if p.search {
        parts.push(tr!("Is told what you search for."));
    }
    if p.queue {
        parts.push(tr!("Is told what plays from your queue and what comes next, adds songs to its end, and plays songs when you press its buttons."));
    }
    if p.user_network.is_some() {
        parts.push(tr!("Reaches the hosts you type for it."));
    }
    // Quoted by the words around them, as each language quotes; between two, the closing and
    // opening quotes of the language too.
    let between = tr!("\u{201d}, \u{201c}");
    let named = |place: Place| m.controls.iter().filter(|c| c.place == place).map(|c| c.label.as_str()).collect::<Vec<_>>().join(&between);
    let songs = named(Place::Song);
    if !songs.is_empty() {
        parts.push(tr!("Adds \u{201c}{}\u{201d} to the menus of songs.", songs));
    }
    let albums = named(Place::Album);
    if !albums.is_empty() {
        parts.push(tr!("Adds \u{201c}{}\u{201d} to the menus of albums.", albums));
    }
    let artists = named(Place::Artist);
    if !artists.is_empty() {
        parts.push(tr!("Adds \u{201c}{}\u{201d} to the menus of artists.", artists));
    }
    let playlists = named(Place::Playlist);
    if !playlists.is_empty() {
        parts.push(tr!("Adds \u{201c}{}\u{201d} to the menus of playlists.", playlists));
    }
    let queue = named(Place::Queue);
    if !queue.is_empty() {
        parts.push(tr!("Adds the button \u{201c}{}\u{201d} to the queue.", queue));
    }
    let player = named(Place::Player);
    if !player.is_empty() {
        parts.push(tr!("Adds the button \u{201c}{}\u{201d} to the player bar.", player));
    }
    if parts.is_empty() {
        parts.push(tr!("Asks for nothing more."));
    }
    parts.join(" ")
}

/// Its row: what it asks for always in view (after what keeps it from running), and what it
/// says of itself behind More, so that its own words cannot pass for what it asks.
fn row(e: &Entry, grant: Option<&Grant>) -> PluginRow {
    let m = &e.found.manifest;
    let asks = asks(m);
    let hint = match e.problem {
        Some(Problem::AsksMore) => format!("{} {asks}", tr!("It asks for more than you allowed. Turn it on to allow that too.")),
        Some(Problem::Failed) => format!("{} {asks}", tr!("It stopped with an error; the log says why. Turn it off and on to start it again.")),
        None => asks,
    };
    let mut by = if m.author.is_empty() { m.version.clone() } else { format!("{} \u{b7} {}", m.version, m.author) };
    if matches!(e.found.source, catalog::Source::Bundled(_)) {
        by = format!("{by} \u{b7} {}", tr!("comes with Marquee Player"));
    }
    let more = if m.description.is_empty() { by } else { format!("{by} \u{b7} {}", m.description) };
    let (update, updating) = update::offered(&m.id);
    let (page, page_title) = if e.worker.is_some() { pages::unlisted(m).unwrap_or_default() } else { Default::default() };
    let allowed = grant.is_some_and(|g| g.covers(&m.permissions));
    let host_label = m.permissions.user_network.as_deref().filter(|_| allowed).unwrap_or_default();
    let hosts: Vec<slint::SharedString> = grant.map(|g| g.typed(&m.permissions).iter().map(|h| h.as_str().into()).collect()).unwrap_or_default();
    let settings = e.worker.is_some() && m.pages.iter().any(|p| p.settings);
    PluginRow { id: m.id.as_str().into(), name: m.name.as_str().into(), hint: hint.into(), more: more.into(), allowed, update: update.into(), updating, page: page.into(), page_title: page_title.into(), host_label: host_label.into(), hosts: ModelRc::new(VecModel::from(hosts)), settings }
}

/// The list in Settings: each row changed in place when the plugins are the same, so the
/// switch just turned keeps the keyboard focus; and the page of the one open, if one is. Also
/// the running plugins' buttons.
fn show(st: &Rc<State>) {
    controls::show(st);
    let Some(app) = st.app.upgrade() else { return };
    let settings = st.settings.borrow();
    app.global::<Plugins>().set_check_updates(settings.plugin_update_check);
    let rows: Vec<PluginRow> = PLUGINS.with(|p| p.borrow().iter().map(|e| row(e, settings.plugins.get(&e.found.manifest.id))).collect());
    let open = app.global::<Plugins>().get_detail().id;
    if !open.is_empty() {
        // Closed when the plugin is gone.
        app.global::<Plugins>().set_detail(rows.iter().find(|r| r.id == open).cloned().unwrap_or_default());
    }
    let list = app.global::<Plugins>().get_list();
    if list.row_count() == rows.len() && list.iter().zip(&rows).all(|(a, b)| a.id == b.id) {
        for (i, r) in rows.into_iter().enumerate() {
            if list.row_data(i).as_ref() != Some(&r) {
                list.set_row_data(i, r);
            }
        }
    } else {
        app.global::<Plugins>().set_list(ModelRc::new(VecModel::from(rows)));
    }
}

/// Its row in Settings > Connections > Plugins clicked: its own page there, in place of the
/// section, from the top, with its page of settings while it runs. With no ID, back to the
/// list, its row in view and outlined for a moment, as a setting found is.
pub fn details(st: &Rc<State>, id: &str) {
    let Some(app) = st.app.upgrade() else { return };
    if id.is_empty() {
        let name = app.global::<Plugins>().get_detail().name;
        return crate::views::settings_jump(st, crate::settings::nav::CONNECTIONS, &name);
    }
    let row = PLUGINS.with(|p| p.borrow().iter().find(|e| e.found.manifest.id == id).map(|e| row(e, st.settings.borrow().plugins.get(id))));
    if let Some(row) = row {
        app.global::<Plugins>().set_detail(row);
        app.global::<crate::Nav>().set_page_scroll(0.0);
        pages::settings_opened(st, id);
    }
}

/// Whether the running plugin `id` may reach `url`'s host, as its requests may
/// (`plugin_host::policy`): a host it was allowed, or the signed-in server for `$server`.
fn may_reach(id: &str, url: &str) -> bool {
    reach(id).is_some_and(|r| r.allows(url))
}

/// What the running plugin `id` may reach, to check addresses with off the UI thread.
fn reach(id: &str) -> Option<Reach> {
    let server = SERVER.with(|s| s.borrow().as_ref().and_then(|s| s.url.as_deref()).and_then(|u| plugin_host::policy::authority(u).ok()));
    PLUGINS.with(|p| p.borrow().iter().find(|e| e.worker.is_some() && e.found.manifest.id == id).map(|e| Reach { granted: e.granted.clone(), server }))
}

/// A running plugin's network as it was allowed, and the signed-in server's host then.
struct Reach {
    granted: Permissions,
    server: Option<String>,
}

impl Reach {
    fn allows(&self, url: &str) -> bool {
        plugin_host::policy::authority(url).is_ok_and(|host| self.granted.may_reach(&host, self.server.as_deref()))
    }
}

fn current_server() -> Option<ServerInfo> {
    crate::server::signed_in_server().map(|(plex, url)| ServerInfo { kind: if plex { "plex" } else { "subsonic" }.into(), url: Some(url) })
}

fn workers(f: impl Fn(&Worker)) {
    PLUGINS.with(|p| p.borrow().iter().filter_map(|e| e.worker.as_ref()).for_each(f));
}

/// Whether a plugin runs that was allowed what `f` says.
fn any_running(f: impl Fn(&Permissions) -> bool) -> bool {
    PLUGINS.with(|p| p.borrow().iter().any(|e| e.worker.is_some() && f(&e.granted)))
}

/// Whether the plugin `id` runs, allowed what `f` says.
fn allows(id: &str, f: impl Fn(&Permissions) -> bool) -> bool {
    PLUGINS.with(|p| p.borrow().iter().any(|e| e.found.manifest.id == id && e.worker.is_some() && f(&e.granted)))
}

fn language() -> Event {
    Event::LanguageChanged { language: marquee_i18n::current().code.into() }
}

/// The app's language changed (`language::choose`): each plugin told, to write its own text in
/// it, and its rows in Settings and the tips of its buttons written again in the app's.
pub fn language_changed(st: &Rc<State>) {
    workers(|w| w.send(language()));
    show(st);
}

/// Signed in, to another server, or out: each plugin told, once per change.
pub fn server_changed() {
    let server = current_server();
    if SERVER.with(|s| s.replace(server.clone())) != server {
        net::set_server(server.as_ref().and_then(|s| s.url.as_deref()));
        images::server_changed();
        workers(|w| w.server_changed(server.clone()));
    }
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
    if any_running(|p| p.listening) {
        let e = Event::TrackStarted { track: info(t) };
        workers(|w| w.send(e.clone()));
    }
}

/// A track's play counted (`playback::count_listening`).
pub fn play_counted(t: &library::Track) {
    if any_running(|p| p.listening) {
        let e = Event::PlayCounted { track: info(t) };
        workers(|w| w.send(e.clone()));
    }
}

/// The player is playing or not, at each tick: `paused` and `resumed` when that changes.
pub fn playing(now: bool) {
    if PLAYING.with(|p| p.replace(now)) != now {
        workers(|w| w.send(if now { Event::Resumed } else { Event::Paused }));
    }
}

/// The plugin `id`'s name, as its manifest gives it.
pub(super) fn name(id: &str) -> String {
    PLUGINS.with(|p| p.borrow().iter().find(|e| e.found.manifest.id == id).map(|e| e.found.manifest.name.clone())).unwrap_or_default()
}

/// Whether `run` is the plugin `id`'s, and it is running.
fn current(id: &str, run: u64) -> bool {
    PLUGINS.with(|p| p.borrow().iter().any(|e| e.found.manifest.id == id && e.run == run && e.worker.is_some()))
}

/// What each plugin's worker handed over that the window has not taken yet, by ID, with the run
/// it is from. One post at a time takes it, however fast a plugin answers, so a plugin that
/// answers faster than the window can draw does not queue up work (or memory) without end:
/// what it showed meanwhile is only the last of each (`plugin_host::keep_last`).
static WAITING: Mutex<BTreeMap<String, (u64, Vec<Action>)>> = Mutex::new(BTreeMap::new());

/// What the worker of `id`'s `run` hands over, on its thread; on the UI thread, left out unless
/// that run is still the plugin's (`current`).
fn output(id: &str, run: u64, o: Output) {
    match o {
        Output::Actions(actions) => {
            let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((was, held)) = waiting.get_mut(id) {
                if *was != run {
                    (*was, *held) = (run, Vec::new());
                }
                held.extend(actions);
                return plugin_host::keep_last(held);
            }
            waiting.insert(id.to_string(), (run, actions));
            let id = id.to_string();
            state::post(move |st| {
                let Some((run, actions)) = WAITING.lock().unwrap_or_else(PoisonError::into_inner).remove(&id) else { return };
                if !current(&id, run) {
                    return log::debug!("plugin {id}: what it did after it was stopped is left out");
                }
                for a in actions {
                    match a {
                        // Named by its plugin, so it is not taken for the app's own.
                        Action::Notify { text } => crate::views::flash(st, &tr!("{}: {}", name(&id), text)),
                        Action::ShowPage { page, children } => pages::shown(st, &id, page, children),
                        Action::ArrangeArtist { artist, sections } => artist::arranged(st, &id, artist, sections),
                        Action::ShowSearch { query, children } => search::shown(st, &id, query, children),
                        Action::OpenPage { page } => pages::open_page(st, &id, &page),
                        // Checked by the worker too: the actions that change what the user has.
                        Action::QueueAdd { queue: told, remote_ids } if allows(&id, |p| p.queue) => queue::add(st, &id, told, remote_ids),
                        Action::QueuePlay { remote_ids } if allows(&id, |p| p.queue) => queue::play(st, &id, remote_ids),
                        Action::SetControl { id: control, on } => controls::set(st, &id, &control, on),
                        _ => {}
                    }
                }
            })
        }
        Output::Log { level, text } => log::log!(level, "plugin {id}: {text}"),
        Output::Refused { action, why } => log::warn!("plugin {id}: {action} refused: {}", logged(&action, &why)),
        Output::Failed(fault) => {
            log::warn!("plugin {id} {fault}");
            let id = id.to_string();
            state::post(move |st| {
                if current(&id, run) {
                    failed(st, &id);
                }
            });
        }
        Output::Stopped => log::info!("plugin {id} stopped"),
    }
}

/// A refusal's reason as the log has it: a request's without the host it was for, which may be
/// a server's address the plugin was given (the log goes into Copy diagnostics).
fn logged(action: &str, why: &str) -> String {
    match why.split_once(' ') {
        Some((_, rest)) if action == "http" && rest.starts_with("is not one of the hosts") => format!("its host {rest}"),
        _ => why.into(),
    }
}

/// At exit: each plugin told it is stopping, and waited for, with any stopping already.
pub fn stop() {
    let all = PLUGINS.with(|p| std::mem::take(&mut *p.borrow_mut()));
    // All told first, so they wind down together and quitting waits for the slowest only.
    for w in all.iter().filter_map(|e| e.worker.as_ref()) {
        w.stop();
    }
    for mut e in all {
        drop(e.worker.take());
        if let Some(t) = e.pending.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use plugin_api::Manifest;

    use super::*;

    fn manifest(perms: &str) -> Manifest {
        Manifest::parse(&format!("[plugin]\nid = \"p-1\"\nname = \"P\"\nversion = \"1\"\napi = 1\n[permissions]\n{perms}")).unwrap()
    }

    #[test]
    fn a_plugin_runs_only_with_all_it_asks_for_allowed() {
        let m = manifest("network = [\"api.example\", \"$server\"]");
        let some = Grant { network: vec!["api.example".into()], listening: true, library: true, search: false, ..Grant::default() };
        assert!(!some.covers(&m.permissions));
        let all = Grant { network: vec!["$server".into(), "api.example".into(), "more.example".into()], listening: false, library: false, search: false, ..Grant::default() };
        assert!(all.covers(&m.permissions));
        assert!(!all.covers(&manifest("listening = true").permissions));
        assert!(!all.covers(&manifest("library = \"read\"").permissions) && some.covers(&manifest("library = \"read\"").permissions));
        assert!(!some.covers(&manifest("search = true").permissions) && Grant { search: true, ..Grant::default() }.covers(&manifest("search = true").permissions));
        assert!(!some.covers(&manifest("queue = true").permissions) && Grant { queue: true, ..Grant::default() }.covers(&manifest("queue = true").permissions));
        assert!(Grant::of(&m.permissions).covers(&m.permissions));
        assert!(Grant::default().covers(&manifest("").permissions));
    }

    #[test]
    fn hosts_the_user_typed_are_reached_only_by_one_asking_for_them() {
        let asks = manifest("network = [\"api.example\"]\nuser_network = \"Your server\"");
        let grant = Grant { hosts: vec!["music.example.net:4533".into()], ..Grant::of(&asks.permissions) };
        assert!(grant.covers(&asks.permissions) && !Grant::default().covers(&asks.permissions), "asking for them is a permission of its own");
        let granted = grant.granted(&asks.permissions);
        assert!(granted.may_reach("music.example.net:4533", None) && granted.may_reach("api.example", None) && !granted.may_reach("music.example.net", None));
        let updated = manifest("network = [\"api.example\"]");
        assert!(!grant.granted(&updated.permissions).may_reach("music.example.net:4533", None), "an update that no longer asks for them does not reach them");
        assert!(grant.typed(&updated.permissions).is_empty() && grant.typed(&asks.permissions) == ["music.example.net:4533"]);
    }

    #[test]
    fn a_refused_request_is_logged_without_its_host() {
        let req = plugin_api::HttpRequest { id: "r".into(), method: plugin_api::HttpMethod::Get, url: "https://music.example.net/rest".into(), headers: Default::default(), body: None, timeout: None };
        let why = plugin_host::policy::check(req, &manifest("network = [\"api.example\"]").permissions, None).unwrap_err();
        let line = logged("http", &why);
        assert!(why.contains("music.example.net") && !line.contains("music.example") && line.contains("not one of the hosts"), "{line}");
        assert_eq!(logged("show_page", "its manifest has no page \"x\""), "its manifest has no page \"x\"");
    }
}
