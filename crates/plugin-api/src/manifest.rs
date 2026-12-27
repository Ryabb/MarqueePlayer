//! A plugin's `plugin.toml` (docs/writing-plugins.md, "The manifest"). Everything in it is
//! checked here, once: an ID that is safe as a folder name, an entry beside the manifest, hosts
//! that are host names. Keys this app does not know are listed and otherwise left alone, as
//! settings.json does, so a plugin written for a later version still loads where it can.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;

use crate::{API, label, valid_key};

/// Larger manifests are refused before they are parsed.
pub const MAX_BYTES: usize = 64 * 1024;
pub const MAX_HOSTS: usize = 16;
/// The sidebar has room for a few.
pub const MAX_PAGES: usize = 8;
/// Entries a plugin may add to the menu of a song, and to that of an album, an artist or a
/// playlist.
pub const MAX_MENU_ENTRIES: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// `a-z`, `0-9` and `-`, 3 to 48, not starting or ending with `-`; also its folder's name.
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: u32,
    pub author: String,
    pub description: String,
    /// The module's file name, beside the manifest.
    pub entry: String,
    pub permissions: Permissions,
    /// Its pages, in order; each has an entry in the sidebar unless `sidebar = false`.
    pub pages: Vec<PageDecl>,
    /// What it adds to the app's own places (`[[controls]]`), in order.
    pub controls: Vec<ControlDecl>,
    /// Where its updates are published (`[update]`), if anywhere.
    pub update: Option<Update>,
    /// Keys this app does not know (`plugin.homepage`), for the log.
    pub unknown: Vec<String>,
}

/// What a plugin may do beyond what every plugin may. The user agrees to it before the plugin
/// first runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub network: Vec<Network>,
    /// What is played: each track as it starts and once it counts as a play, pause and resume.
    pub listening: bool,
    /// `library = "read"`: what the library holds: the albums of each artist page opened, which
    /// it may arrange.
    pub library: bool,
    /// `search = true`: what is searched for, to add a section of its own to Search's results.
    pub search: bool,
    /// `queue = true`: what plays from the queue and how much of it is left, and songs added to
    /// its end (`queue_add`).
    pub queue: bool,
    /// `user_network = "<label>"`: the user may type hosts for it in Settings, in a field so
    /// labelled ("Your server's address"), and allow them. They are the user's, kept with what
    /// was allowed, not in the manifest.
    pub user_network: Option<String>,
}

/// The most hosts the user may type for one plugin.
pub const MAX_USER_HOSTS: usize = 4;

/// A page the plugin draws (`[[pages]]`), and its entry in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageDecl {
    /// A key ([`valid_key`]), unique among its pages.
    pub id: String,
    pub title: String,
    /// A name from the app's own icons (`sparkle`, `radio`); a plain one for a name it lacks.
    pub icon: String,
    /// `sidebar = false`: no entry in the sidebar. It opens from the plugin's page in Settings,
    /// or by `open_page`.
    pub sidebar: bool,
    /// `settings = true`: drawn on the plugin's own page in Settings, where the user sets what
    /// it offers to set, and never in the sidebar. A plugin has one such page at most.
    pub settings: bool,
}

/// What a plugin adds to one of the app's own places (`[[controls]]`): choosing it tells the
/// plugin, as a press on its page would.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlDecl {
    /// A key ([`valid_key`]), unique among its controls.
    pub id: String,
    pub label: String,
    pub place: Place,
    /// A button's: a name from the app's own icons, as a page's is.
    pub icon: String,
}

/// Where a control goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// `song`: an entry in the menu of a song (in a list, or in the queue), under the plugin's
    /// name; choosing it is `menu_chosen`, with the song.
    Song,
    /// `album`: an entry in the menu of an album; choosing it is `songs_chosen`, with its songs.
    Album,
    /// `artist`: an entry in the menu of an artist on Artists, as an album's.
    Artist,
    /// `playlist`: an entry in the menu of a playlist, as an album's.
    Playlist,
    /// `queue`: a button in the queue panel's header; pressing it is `pressed` with the page
    /// [`QUEUE`](crate::message::QUEUE).
    Queue,
    /// `player`: a button on the player bar, before Sound; pressing it is `pressed` with the
    /// page [`PLAYER`](crate::message::PLAYER).
    Player,
}

impl Place {
    /// The most controls a plugin may have there.
    pub fn most(self) -> usize {
        match self {
            Place::Song | Place::Album | Place::Artist | Place::Playlist => MAX_MENU_ENTRIES,
            Place::Queue | Place::Player => 1,
        }
    }
}

/// Where a plugin's updates are published, and the key each is signed with (`[update]`). An
/// update is taken only when signed with the key the installed manifest names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// A GitHub repository, `owner/name`, whose latest release is the update.
    pub repository: String,
    /// A minisign public key, the second line of its `.pub` file.
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Network {
    /// A host name, lower case, with a port when it is not the scheme's own.
    Host(String),
    /// `*.<domain>`: any host under the domain (at least two labels, a name, not an address),
    /// on the scheme's own port; not the domain itself.
    Domain(String),
    /// `$server`: whichever music server the user is signed in to.
    SignedInServer,
}

impl Permissions {
    /// Whether a request may go to `host` (as `host` or `host:port`, the scheme's own port left
    /// out), given the signed-in server's.
    pub fn may_reach(&self, host: &str, signed_in: Option<&str>) -> bool {
        self.network.iter().any(|n| match n {
            Network::Host(h) => h.eq_ignore_ascii_case(host),
            Network::Domain(d) => !host.contains(':') && host.len() > d.len() + 1 && host.is_char_boundary(host.len() - d.len() - 1) && host[host.len() - d.len() - 1..].eq_ignore_ascii_case(&format!(".{d}")),
            Network::SignedInServer => signed_in.is_some_and(|s| s.eq_ignore_ascii_case(host)),
        })
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Network::Host(h) => f.write_str(h),
            Network::Domain(d) => write!(f, "*.{d}"),
            Network::SignedInServer => f.write_str("$server"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    TooLarge,
    Syntax(String),
    Missing(&'static str),
    Invalid { key: &'static str, why: String },
    /// Written for an API this app does not speak yet.
    NewerApi(u32),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::TooLarge => write!(f, "plugin.toml is larger than {} KiB", MAX_BYTES / 1024),
            ManifestError::Syntax(e) => write!(f, "plugin.toml: {e}"),
            ManifestError::Missing(k) => write!(f, "plugin.toml has no {k}"),
            ManifestError::Invalid { key, why } => write!(f, "plugin.toml: {key}: {why}"),
            ManifestError::NewerApi(n) => write!(f, "written for plugin API {n}; this version of Marquee Player speaks up to {API}"),
        }
    }
}

impl std::error::Error for ManifestError {}

#[derive(Deserialize)]
struct Raw {
    plugin: Option<RawPlugin>,
    #[serde(default)]
    permissions: RawPermissions,
    #[serde(default)]
    pages: Vec<RawPage>,
    #[serde(default)]
    controls: Vec<RawControl>,
    update: Option<RawUpdate>,
}

#[derive(Deserialize)]
struct RawControl {
    id: Option<String>,
    label: Option<String>,
    place: Option<String>,
    #[serde(default)]
    icon: String,
}

#[derive(Deserialize)]
struct RawUpdate {
    repository: Option<String>,
    key: Option<String>,
}

#[derive(Deserialize)]
struct RawPage {
    id: Option<String>,
    title: Option<String>,
    #[serde(default)]
    icon: String,
    sidebar: Option<bool>,
    #[serde(default)]
    settings: bool,
}

#[derive(Deserialize)]
struct RawPlugin {
    id: Option<String>,
    name: Option<String>,
    version: Option<String>,
    api: Option<i64>,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    entry: Option<String>,
}

#[derive(Default, Deserialize)]
struct RawPermissions {
    #[serde(default)]
    network: Vec<String>,
    #[serde(default)]
    listening: bool,
    library: Option<String>,
    #[serde(default)]
    search: bool,
    #[serde(default)]
    queue: bool,
    user_network: Option<String>,
}

const KNOWN: &[(&str, &[&str])] = &[
    ("plugin", &["id", "name", "version", "api", "author", "description", "entry"]),
    ("pages", &[]),
    ("controls", &[]),
    ("permissions", &["network", "listening", "library", "search", "queue", "user_network"]),
    ("update", &["repository", "key"]),
];
const PAGE_KEYS: &[&str] = &["id", "title", "icon", "sidebar", "settings"];
const CONTROL_KEYS: &[&str] = &["id", "label", "place", "icon"];

/// The most keys [`Manifest::unknown`] names.
const MAX_UNKNOWN: usize = 20;

fn unknown_keys(table: &toml::Table) -> Vec<String> {
    let mut out = BTreeSet::new();
    for (key, value) in table {
        let Some((_, known)) = KNOWN.iter().find(|(s, _)| s == key) else {
            out.insert(key.clone());
            continue;
        };
        if let Some(t) = value.as_table() {
            out.extend(t.keys().filter(|k| !known.contains(&k.as_str())).map(|k| format!("{key}.{k}")));
        }
    }
    for page in table.get("pages").and_then(|p| p.as_array()).into_iter().flatten() {
        out.extend(page.as_table().into_iter().flat_map(|t| t.keys()).filter(|k| !PAGE_KEYS.contains(&k.as_str())).map(|k| format!("pages.{k}")));
    }
    for control in table.get("controls").and_then(|c| c.as_array()).into_iter().flatten() {
        out.extend(control.as_table().into_iter().flat_map(|t| t.keys()).filter(|k| !CONTROL_KEYS.contains(&k.as_str())).map(|k| format!("controls.{k}")));
    }
    // Each as it may be shown (a key may be any string), and a few at most: they go in the log.
    let n = out.len();
    let mut shown: Vec<String> = out.into_iter().take(MAX_UNKNOWN).map(|k| crate::label(&k, 64)).collect();
    if n > MAX_UNKNOWN {
        shown.push(format!("and {} more", n - MAX_UNKNOWN));
    }
    shown
}

fn valid_id(id: &str) -> bool {
    (3..=48).contains(&id.len()) && id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) && !id.starts_with('-') && !id.ends_with('-') && !windows_device(id)
}

/// A name Windows keeps for a device, which no folder or file there may have.
fn windows_device(id: &str) -> bool {
    matches!(id, "con" | "prn" | "aux" | "nul") || (id.len() == 4 && (id.starts_with("com") || id.starts_with("lpt")) && id.as_bytes()[3].is_ascii_digit())
}

/// `owner/name`, as GitHub allows them: an owner of 1 to 39 letters, digits and `-`, not starting
/// with `-`; a name of 1 to 100 letters, digits, `-`, `_` and `.`, other than `.` and `..`.
fn valid_repository(s: &str) -> bool {
    let Some((owner, name)) = s.split_once('/') else { return false };
    (1..=39).contains(&owner.len()) && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !owner.starts_with('-')
        && (1..=100).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && name != "." && name != ".."
}

/// A minisign public key as its `.pub` file's second line has it: 56 characters of base64,
/// Ed25519 (`RW…`) or minisign 2's SLH-DSA (`U0…`).
fn valid_key_text(s: &str) -> bool {
    s.len() == 56 && (s.starts_with("RW") || s.starts_with("U0")) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// A file name for the module: not one Windows keeps for a device (`nul.wasm`, `COM1.wasm`),
/// which would read nothing there.
fn valid_entry(entry: &str) -> bool {
    let device = |stem: &str| windows_device(&stem.split('.').next().unwrap_or(stem).to_ascii_lowercase());
    entry.strip_suffix(".wasm").is_some_and(|stem| (1..=64).contains(&stem.len()) && !stem.starts_with('.') && !device(stem) && stem.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
}

/// Whether a host is read as an IPv4 address, as a URL's is when its last label is a number,
/// decimal or `0x` hex (`2130706433`, `0x7f.1`).
fn numeric(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or(name);
    !last.is_empty() && (last.bytes().all(|b| b.is_ascii_digit()) || last.strip_prefix("0x").is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit())))
}

/// An IPv4 address as four decimal numbers of 0 to 255, without leading zeros.
fn dotted_quad(name: &str) -> bool {
    name.split('.').count() == 4 && name.split('.').all(|l| l.parse::<u8>().is_ok_and(|n| n.to_string() == l))
}

/// A host name, lower case, with a port unless it is 80 or 443 (a request's address is
/// compared without the scheme's own): letters, digits and `-` in labels of 1 to 63. One read as
/// an IPv4 address is taken only as four plain numbers (`192.0.2.1`), so it can be only one
/// address however it is written. Also how a host the user types is read.
pub fn host(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    let (name, port) = match s.rsplit_once(':') {
        Some((n, p)) => (n, Some(p.parse::<u16>().ok().filter(|&p| p > 0)?)),
        None => (s.as_str(), None),
    };
    let ok = name.len() <= 253 && name.split('.').all(|l| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !l.starts_with('-') && !l.ends_with('-'));
    let ok = ok && (!numeric(name) || dotted_quad(name));
    ok.then(|| match port {
        None | Some(80 | 443) => name.to_string(),
        Some(p) => format!("{name}:{p}"),
    })
}

/// The domain of a `network` entry `*.<domain>`: a host name of two labels or more, not an
/// address, with no port, and not under a suffix kept for local names (whose hosts the app
/// reaches without asking where they lead).
fn domain(s: &str) -> Option<String> {
    let local = |d: &str| ["local", "lan", "home.arpa", "internal", "localhost"].iter().any(|l| d == *l || d.ends_with(&format!(".{l}")));
    host(s).filter(|d| !s.contains(':') && d.split('.').count() >= 2 && !numeric(d) && !local(d))
}

fn required(v: Option<String>, key: &'static str, limit: usize) -> Result<String, ManifestError> {
    let v = label(&v.ok_or(ManifestError::Missing(key))?, limit);
    if v.is_empty() { Err(ManifestError::Invalid { key, why: "empty".into() }) } else { Ok(v) }
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
        if text.len() > MAX_BYTES {
            return Err(ManifestError::TooLarge);
        }
        let syntax = |e: toml::de::Error| ManifestError::Syntax(label(e.message(), 200));
        let table: toml::Table = toml::from_str(text).map_err(syntax)?;
        let unknown = unknown_keys(&table);
        let raw: Raw = toml::Value::Table(table).try_into().map_err(syntax)?;
        let p = raw.plugin.ok_or(ManifestError::Missing("[plugin]"))?;

        let id = p.id.ok_or(ManifestError::Missing("plugin.id"))?;
        if !valid_id(&id) {
            return Err(ManifestError::Invalid { key: "plugin.id", why: "3 to 48 of a-z, 0-9 and -, not starting or ending with -".into() });
        }
        let api = p.api.ok_or(ManifestError::Missing("plugin.api"))?;
        let api = u32::try_from(api).ok().filter(|&a| a > 0).ok_or(ManifestError::Invalid { key: "plugin.api", why: "not a version number".into() })?;
        if api > API {
            return Err(ManifestError::NewerApi(api));
        }
        let entry = p.entry.unwrap_or_else(|| "plugin.wasm".into());
        if !valid_entry(&entry) {
            return Err(ManifestError::Invalid { key: "plugin.entry", why: "a .wasm file name beside plugin.toml".into() });
        }
        if raw.permissions.network.len() > MAX_HOSTS {
            return Err(ManifestError::Invalid { key: "permissions.network", why: format!("more than {MAX_HOSTS} hosts") });
        }
        let mut network = BTreeSet::new();
        for n in &raw.permissions.network {
            network.insert(match n.trim() {
                "$server" => Network::SignedInServer,
                n if n.starts_with("*.") => Network::Domain(domain(&n[2..]).ok_or_else(|| ManifestError::Invalid { key: "permissions.network", why: format!("{:?} is not *. and a domain of two labels or more, such as *.example.com (no port)", label(n, 80)) })?),
                _ => Network::Host(host(n).ok_or_else(|| ManifestError::Invalid { key: "permissions.network", why: format!("{:?} is not a host name or an address such as 192.0.2.1 (no scheme or path)", label(n, 80)) })?),
            });
        }
        let user_network = match raw.permissions.user_network.as_deref().map(|l| label(l, 60)) {
            Some(l) if l.is_empty() => return Err(ManifestError::Invalid { key: "permissions.user_network", why: "the label of the field the user types a host in, not empty".into() }),
            l => l,
        };
        let library = match raw.permissions.library.as_deref().map(str::trim) {
            None | Some("none") => false,
            Some("read") => true,
            Some(other) => return Err(ManifestError::Invalid { key: "permissions.library", why: format!("{:?} is not none or read", label(other, 20)) }),
        };
        if raw.pages.len() > MAX_PAGES {
            return Err(ManifestError::Invalid { key: "pages", why: format!("more than {MAX_PAGES} pages") });
        }
        let mut pages: Vec<PageDecl> = Vec::new();
        for p in raw.pages {
            let id = p.id.ok_or(ManifestError::Missing("pages.id"))?;
            if !valid_key(&id) || pages.iter().any(|o| o.id == id) {
                return Err(ManifestError::Invalid { key: "pages.id", why: format!("{:?} is not 1 to 64 of a-z 0-9 - _ . :, or is there twice", label(&id, 64)) });
            }
            if p.settings && pages.iter().any(|o| o.settings) {
                return Err(ManifestError::Invalid { key: "pages.settings", why: "more than one page of settings".into() });
            }
            pages.push(PageDecl { id, title: required(p.title, "pages.title", 40)?, icon: label(&p.icon, 32), sidebar: p.sidebar.unwrap_or(true) && !p.settings, settings: p.settings });
        }
        let mut controls: Vec<ControlDecl> = Vec::new();
        let mut unknown = unknown;
        for c in raw.controls {
            let id = c.id.ok_or(ManifestError::Missing("controls.id"))?;
            if !valid_key(&id) || controls.iter().any(|o| o.id == id) {
                return Err(ManifestError::Invalid { key: "controls.id", why: format!("{:?} is not 1 to 64 of a-z 0-9 - _ . :, or is there twice", label(&id, 64)) });
            }
            let label = required(c.label, "controls.label", 40)?;
            let place = match c.place.as_deref().map(str::trim) {
                Some("song") => Place::Song,
                Some("album") => Place::Album,
                Some("artist") => Place::Artist,
                Some("playlist") => Place::Playlist,
                Some("queue") => Place::Queue,
                Some("player") => Place::Player,
                // One of a later app's places: left out here, as an unknown key is.
                Some(other) => {
                    // Within the first `MAX_UNKNOWN` the log lists, as the keys are.
                    if unknown.len() < MAX_UNKNOWN {
                        unknown.push(format!("controls.place {:?}", crate::label(other, 32)));
                    }
                    continue;
                }
                None => return Err(ManifestError::Missing("controls.place")),
            };
            if controls.iter().filter(|o| o.place == place).count() >= place.most() {
                return Err(ManifestError::Invalid { key: "controls", why: format!("more than {} for the place {:?}", place.most(), c.place.as_deref().unwrap_or_default().trim()) });
            }
            controls.push(ControlDecl { id, label, place, icon: crate::label(&c.icon, 32) });
        }
        let update = match raw.update {
            None => None,
            Some(u) => {
                let repository = u.repository.map(|r| r.trim().to_string()).ok_or(ManifestError::Missing("update.repository"))?;
                if !valid_repository(&repository) {
                    return Err(ManifestError::Invalid { key: "update.repository", why: "a GitHub repository, owner/name".into() });
                }
                let key = u.key.map(|k| k.trim().to_string()).ok_or(ManifestError::Missing("update.key"))?;
                if !valid_key_text(&key) {
                    return Err(ManifestError::Invalid { key: "update.key", why: "the second line of a minisign public key file".into() });
                }
                Some(Update { repository, key })
            }
        };
        Ok(Manifest {
            id,
            name: required(p.name, "plugin.name", 60)?,
            version: required(p.version, "plugin.version", 32)?,
            api,
            author: label(&p.author, 60),
            description: label(&p.description, 500),
            entry,
            permissions: Permissions { network: network.into_iter().collect(), listening: raw.permissions.listening, library, search: raw.permissions.search, queue: raw.permissions.queue, user_network },
            pages,
            controls,
            update,
            unknown,
        })
    }
}

#[cfg(test)]
mod tests;
