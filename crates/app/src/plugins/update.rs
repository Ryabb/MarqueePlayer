//! A plugin's updates (docs/features/plugins.md, "Updates"; docs/writing-plugins.md, "Updates").
//! With Check for plugin updates on (Settings > Connections > Plugins; off unless turned on),
//! GitHub is asked once a day (`updates::due`) for the latest release of each plugin turned on
//! whose manifest has an `[update]`, as for the app's own (`updates.rs`): one request each, with the
//! app's client name and nothing else. A release whose tag is a later version is offered on the
//! plugin's row; nothing is downloaded until the user clicks Update.
//!
//! Update downloads the release's `plugin.toml`, then its module, each with its signature, and
//! takes them only when each is signed with the key the installed manifest names, for this plugin
//! and this version (the signature's trusted comment, `<id> <version>`), and the new manifest
//! names the same repository and key. They are written beside the plugin (`.<id>.update`) and put
//! in its place with two renames; the plugin then starts again, unless it asks for more than was
//! allowed.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use minisign_verify::{PublicKey, Signature};
use plugin_api::Manifest;

use crate::state::{self, State};

/// The most of a signature file read: a minisign 2 one is about 10 KiB.
const MAX_SIGNATURE: usize = 32 * 1024;
const TIMEOUT_MS: u32 = 30_000;

thread_local! {
    /// The later release found for each plugin, by ID: its tag.
    static OFFERS: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
    static CHECKING: Cell<bool> = const { Cell::new(false) };
    /// The plugins whose update is under way.
    static UPDATING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// A version as 1 to 4 numbers (`1.2.0`; a tag's leading `v` left out).
fn numbers(s: &str) -> Option<Vec<u64>> {
    let s = s.trim();
    let n: Option<Vec<u64>> = s.strip_prefix('v').unwrap_or(s).split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten()).collect();
    n.filter(|n| (1..=4).contains(&n.len()))
}

/// Whether version `a` comes after `b` (`1.10` after `1.9`, `1.0.1` after `1`).
fn later(a: &[u64], b: &[u64]) -> bool {
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..4).map(|i| at(a, i).cmp(&at(b, i))).find(|o| o.is_ne()) == Some(Ordering::Greater)
}

/// A tag as the version it is (`v1.2.0` is 1.2.0).
fn version(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// GitHub's answer for a repository's latest release: its tag, when it is a version after
/// `installed` (never a draft or a pre-release). An installed version that is not plain numbers
/// is never offered one.
fn newer(status: u16, body: &str, installed: &str) -> Option<String> {
    if status != 200 {
        return None;
    }
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    let flagged = |k: &str| json.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let tag = json.get("tag_name")?.as_str()?.trim();
    (!flagged("draft") && !flagged("prerelease") && is_later(tag, installed)).then(|| tag.to_string())
}

/// What its row offers: the version out (empty: none), and whether it is being updated.
pub(super) fn offered(id: &str) -> (String, bool) {
    let tag = OFFERS.with(|o| o.borrow().get(id).cloned()).unwrap_or_default();
    (version(&tag).to_string(), UPDATING.with(|u| u.borrow().contains(id)))
}

/// Check for plugin updates, turned on (a check at once, when one is due) or off.
pub fn set_checking(st: &Rc<State>, on: bool) {
    st.settings.borrow_mut().plugin_update_check = on;
    st.save_settings_soon();
    if !on {
        OFFERS.with(|o| o.borrow_mut().clear());
    }
    super::show(st);
    // Asked at once, as Settings says, though the last check was within the day.
    if on {
        check(st);
    }
}

/// The daily check (from `updates::check_if_due`, at start and each hour), when on and due.
pub fn check_if_due(st: &Rc<State>) {
    let (on, last) = {
        let s = st.settings.borrow();
        (s.plugin_update_check, s.plugin_update_checked_at)
    };
    if crate::updates::due(on, last, crate::updates::now_secs()) {
        check(st);
    }
}

fn check(st: &Rc<State>) {
    // Only those the user turned on (or did, before an update asked for more): a plugin merely
    // copied into the folder is not looked up for them.
    let on = |id: &str| st.settings.borrow().plugins.contains_key(id);
    let wanted: Vec<(String, String, String)> = super::found().into_iter().filter(|f| on(&f.manifest.id)).filter_map(|f| f.manifest.update.map(|u| (f.manifest.id, u.repository, f.manifest.version))).collect();
    let root = crate::updates::api_root();
    if wanted.is_empty() || CHECKING.with(Cell::get) {
        return;
    }
    if crate::bench_run() && root == crate::updates::API {
        return log::info!("bench run: GitHub not asked about plugin updates");
    }
    CHECKING.with(|c| c.set(true));
    let agent = crate::about::agent();
    let spawned = std::thread::Builder::new().name("mp-plugin-updates".into()).spawn(move || {
        let mut answered = false;
        let mut found = BTreeMap::new();
        for (id, repo, installed) in wanted {
            let url = crate::updates::api_url(&root, &repo);
            let headers = ["Accept: application/vnd.github+json", "X-GitHub-Api-Version: 2022-11-28"];
            let req = http_client::Request { method: "GET", url: &url, headers: &headers, body: &[], user_agent: &agent, timeout_ms: TIMEOUT_MS };
            match http_client::request(&req) {
                Ok(r) => {
                    answered = true;
                    if let Some(tag) = newer(r.status, &r.body, &installed) {
                        log::info!("plugin {id}: {} is out", version(&tag));
                        found.insert(id, tag);
                    }
                }
                Err(e) => log::info!("plugin {id}: its releases not reached ({e})"),
            }
        }
        state::post(move |st| checked(st, answered, found));
    });
    if spawned.is_err() {
        CHECKING.with(|c| c.set(false));
    }
}

fn checked(st: &Rc<State>, answered: bool, found: BTreeMap<String, String>) {
    CHECKING.with(|c| c.set(false));
    if answered {
        st.settings.borrow_mut().plugin_update_checked_at = crate::updates::now_secs();
        st.save_settings_soon();
    }
    if st.settings.borrow().plugin_update_check {
        // One updated while this check ran is already at what it found.
        let installed: BTreeMap<String, String> = super::found().into_iter().map(|f| (f.manifest.id, f.manifest.version)).collect();
        let found = found.into_iter().filter(|(id, tag)| installed.get(id).is_some_and(|v| is_later(tag, v))).collect();
        OFFERS.with(|o| *o.borrow_mut() = found);
        super::show(st);
    }
}

/// Whether the release `tag` is later than the version `installed`.
fn is_later(tag: &str, installed: &str) -> bool {
    numbers(tag).zip(numbers(installed)).is_some_and(|(t, i)| later(&t, &i))
}

/// Update, clicked on the plugin `id`'s row: its release downloaded and checked off the UI
/// thread (`mp-plugin-update`), then put in its place.
pub fn update(st: &Rc<State>, id: &str) {
    let Some(tag) = OFFERS.with(|o| o.borrow().get(id).cloned()) else { return };
    let Some(found) = super::found().into_iter().find(|f| f.manifest.id == id && is_later(&tag, &f.manifest.version)) else { return };
    let Some(repo) = found.manifest.update.as_ref().map(|u| u.repository.clone()) else { return };
    let root = crate::updates::api_root();
    if crate::bench_run() && root == crate::updates::API {
        return log::info!("bench run: GitHub not asked for a plugin's update");
    }
    if !UPDATING.with(|u| u.borrow_mut().insert(id.into())) {
        return;
    }
    super::show(st);
    // Where a release's files are: github.com, or the stand-in asked instead of its API.
    let files = if root == crate::updates::API { "https://github.com".to_string() } else { root.trim_end_matches('/').to_string() };
    let (agent, plugins, id) = (crate::about::agent(), st.paths.plugins(), id.to_string());
    let spawned = std::thread::Builder::new().name("mp-plugin-update".into()).spawn({
        let id = id.clone();
        move || {
            let get = |name: &str, max: usize| fetch(&format!("{files}/{repo}/releases/download/{tag}/{name}"), name, &agent, max);
            let done = signed_update(&found.manifest, &tag, get).and_then(|(toml, entry, wasm)| put(&plugins, &id, &toml, &entry, &wasm));
            state::post(move |st| updated(st, &id, &found.manifest.name, &tag, done));
        }
    });
    if spawned.is_err() {
        UPDATING.with(|u| u.borrow_mut().remove(&id));
        super::show(st);
    }
}

/// A release file's body, let go once it would be over its most, or takes longer than
/// `http_client::MAX_TIME`.
struct Capped {
    body: Vec<u8>,
    max: usize,
    too_big: bool,
    deadline: std::time::Instant,
}

impl http_client::Sink for Capped {
    fn head(&mut self, head: &http_client::Head) -> std::ops::ControlFlow<()> {
        self.too_big = head.status == 200 && head.content_length.is_some_and(|n| n > self.max as u64);
        if self.too_big { std::ops::ControlFlow::Break(()) } else { std::ops::ControlFlow::Continue(()) }
    }

    fn chunk(&mut self, bytes: &[u8]) -> std::ops::ControlFlow<()> {
        self.too_big = self.body.len() + bytes.len() > self.max;
        if self.too_big || std::time::Instant::now() >= self.deadline {
            return std::ops::ControlFlow::Break(());
        }
        self.body.extend_from_slice(bytes);
        std::ops::ControlFlow::Continue(())
    }
}

fn fetch(url: &str, name: &str, agent: &str, max: usize) -> Result<Vec<u8>, String> {
    let req = http_client::Request { method: "GET", url, headers: &[], body: &[], user_agent: agent, timeout_ms: TIMEOUT_MS };
    let mut sink = Capped { body: Vec::new(), max, too_big: false, deadline: std::time::Instant::now() + http_client::MAX_TIME };
    let d = http_client::download(&req, &mut sink).map_err(|e| format!("{name} not downloaded ({e})"))?;
    match d.head.status {
        200 if sink.too_big => Err(format!("{name} is larger than {} KiB", max / 1024)),
        200 if d.stopped => Err(format!("{name} took longer than {} s", http_client::MAX_TIME.as_secs())),
        200 => Ok(sink.body),
        s => Err(format!("{name}: the answer was {s}")),
    }
}

/// Whether `bytes` (the file `name`) are signed, by `sig`, with the minisign key `key` for
/// `comment` (`<id> <version>`).
fn signed_by(key: &str, name: &str, bytes: &[u8], sig: &[u8], comment: &str) -> Result<(), String> {
    let key = PublicKey::from_base64(key).map_err(|_| "the key its manifest names does not read".to_string())?;
    let sig = std::str::from_utf8(sig).ok().and_then(|s| Signature::decode(s).ok()).ok_or_else(|| format!("the signature of {name} does not read"))?;
    key.verify(bytes, &sig, false).map_err(|_| format!("{name} is not signed with the key its manifest names"))?;
    if sig.trusted_comment() != comment {
        return Err(format!("{name} is signed for {:?}, not {comment:?}", plugin_api::label(sig.trusted_comment(), 80)));
    }
    Ok(())
}

/// The release `tag` of the plugin `m`, its files from `get` (a file's name, and the most of it
/// to read): the new manifest, its module's name and the module, each signed with the key `m`
/// names, for this plugin and version.
fn signed_update(m: &Manifest, tag: &str, get: impl Fn(&str, usize) -> Result<Vec<u8>, String>) -> Result<(Vec<u8>, String, Vec<u8>), String> {
    let Some(up) = &m.update else { return Err("its manifest names no updates".into()) };
    let comment = format!("{} {}", m.id, version(tag));
    // minisign's own name for a signature: `.minisig` for an Ed25519 key, `.minisig2` for
    // minisign 2's.
    let ext = if up.key.starts_with("RW") { "minisig" } else { "minisig2" };
    let signed = |name: &str, max: usize| -> Result<Vec<u8>, String> {
        let bytes = get(name, max)?;
        signed_by(&up.key, name, &bytes, &get(&format!("{name}.{ext}"), MAX_SIGNATURE)?, &comment)?;
        Ok(bytes)
    };
    let toml = signed("plugin.toml", plugin_api::manifest::MAX_BYTES)?;
    let new = std::str::from_utf8(&toml).map_err(|_| "its plugin.toml is not text".to_string()).and_then(|t| Manifest::parse(t).map_err(|e| e.to_string()))?;
    if new.id != m.id || new.version != version(tag) {
        return Err(format!("its plugin.toml is {} {}, not {comment}", new.id, new.version));
    }
    if new.update != m.update {
        return Err("its plugin.toml names another repository or key for its updates".into());
    }
    let wasm = signed(&new.entry, plugin_host::MAX_MODULE)?;
    Ok((toml, new.entry, wasm))
}

/// An update's files written beside the plugin `id` in `plugins`, then put in its place: its
/// folder moved aside, the new one moved in, the old one removed. As it was, if a step fails;
/// and at the next start (`recover`) if the app stops between the two moves.
fn put(plugins: &Path, id: &str, toml: &[u8], entry: &str, wasm: &[u8]) -> Result<(), String> {
    let (here, next, old) = (plugins.join(id), plugins.join(format!(".{id}.update")), plugins.join(format!(".{id}.old")));
    let _ = fs::remove_dir_all(&next);
    let _ = fs::remove_dir_all(&old);
    let write = |name: &str, bytes: &[u8]| fs::File::create(next.join(name)).and_then(|mut f| f.write_all(bytes).and_then(|_| f.sync_all()));
    let written = fs::create_dir(&next).and_then(|_| write("plugin.toml", toml)).and_then(|_| write(entry, wasm));
    let moved = written.map_err(|e| format!("not written beside it ({e})")).and_then(|_| fs::rename(&here, &old).map_err(|e| format!("its folder not moved aside ({e})")));
    if let Err(why) = moved {
        let _ = fs::remove_dir_all(&next);
        return Err(why);
    }
    if let Err(e) = fs::rename(&next, &here) {
        let _ = fs::rename(&old, &here);
        let _ = fs::remove_dir_all(&next);
        return Err(format!("not put in its place ({e})"));
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// At start, before the plugins folder is read: a plugin's folder moved aside by an update the
/// app stopped in the middle of put back, and what such an update left beside it removed.
pub(super) fn recover(plugins: &Path) {
    let Ok(dir) = fs::read_dir(plugins) else { return };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(n) = name.strip_prefix('.') else { continue };
        let Some((id, old)) = n.strip_suffix(".old").map(|id| (id, true)).or_else(|| n.strip_suffix(".update").map(|id| (id, false))) else { continue };
        // Only a name `put` gives: a plugin's ID.
        if id.len() < 3 || !id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) {
            continue;
        }
        if old && !plugins.join(id).exists() {
            match fs::rename(e.path(), plugins.join(id)) {
                Ok(()) => log::info!("plugin {id}: put back as it was before an update that did not finish"),
                Err(err) => log::warn!("plugin {id}: not put back from before an update that did not finish ({err})"),
            }
        } else {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn updated(st: &Rc<State>, id: &str, name: &str, tag: &str, done: Result<(), String>) {
    UPDATING.with(|u| u.borrow_mut().remove(id));
    match done {
        Ok(()) => {
            log::info!("plugin {id}: updated to {}", version(tag));
            OFFERS.with(|o| o.borrow_mut().remove(id));
            super::reload(st, id);
            crate::views::flash(st, &tr!("{} updated to {}", name, version(tag)));
        }
        Err(why) => {
            log::warn!("plugin {id}: not updated to {}: {why}", version(tag));
            super::show(st);
            crate::views::flash(st, &tr!("{} was not updated; the log says why", name));
        }
    }
}

#[cfg(test)]
mod tests;
