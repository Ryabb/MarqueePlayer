//! `MP_BENCH=plugins`: Settings > Connections > Plugins and the plugins it starts, end to end in
//! the real app, with plugins it writes into the plugins folder itself (WAT, made into modules
//! here). Nothing leaves the machine: the one host a plugin is allowed is never asked, and
//! another's pictures come from a stand-in on a loopback port.
//! `bench-plugins.txt` and `plugins-*.png`:
//!
//! - the list: each plugin with what it asks for in view and what it says of itself under
//!   More, none allowed, nothing running, one allowed whose folder is gone forgotten; Find a
//!   setting;
//! - one allowed: settings.json keeps what it was allowed; its row changed in place; it starts,
//!   shows its notice, keeps a value in `plugin-data`; its page in the sidebar, opened, drawn,
//!   a button on it pressed, Enter in its field, its switch turned, shown again as a busy
//!   notice; told what plays, paused and resumed;
//! - one whose module does not load: allowed, marked as stopped with an error; one that stops
//!   with an error on its page: marked, its page gone from the sidebar and the screen;
//! - one allowed the library: told the artist page opened, and the page in its sections, with
//!   the albums it left out in the page's own; turned off, the page as the app arranges it,
//!   and an answer that comes after it was turned off left out;
//! - Release sections, which comes with the app: listed off, asking only for the library;
//!   allowed, the arranged artist's page (one album made live, one a single) in Albums, Singles
//!   and Live albums; its page of settings on its page in Settings, a switch a kind; Live albums
//!   switched off there, the live album back in Albums, and kept;
//! - one with a page of tiles: drawn as the app's album tiles, a round one for an artist; their
//!   pictures asked only of the hosts it was allowed (stand-ins on this machine), a
//!   placeholder for the one that is not there, one sent on to another host it may reach
//!   shown, one sent elsewhere never asked for; Tab, Right and Enter press the second; a
//!   secret field, its text hidden; a domain it may reach all of shown in its row as written;
//! - one allowed `search`: told what is searched once typing stops, its section under the
//!   library's results; told again when typed on and back; an answer for another query left
//!   out; gone for a search with operators, and once turned off; one not allowed it, never
//!   told;
//! - one with a page kept out of the sidebar (`sidebar = false`): no entry for it, an Open
//!   button on its page in Settings that opens it, `open_page` in answer to a press on its other page; its
//!   other page's entry listed in Settings > Interface > Sidebar, and left out by its switch;
//! - one asking for hosts the user types: a field on its row; an address with a scheme refused;
//!   a host typed and allowed kept, told, and reached (a stand-in on this machine); kept when
//!   its plugin.toml is replaced, as an update does; its own page in Settings opened from its
//!   row, with the field and the host; removed, no longer reached, gone from its page; back to
//!   the list with its row outlined, and closed by another section;
//! - one with a page of settings (`settings = true`): none on its own page while it is off;
//!   turned on there, its page of settings drawn on it, told it is open, no sidebar entry; its
//!   switch turned there, told; turned off there, the page stays, without it;
//! - one that names where its updates are published, against a stand-in for GitHub on
//!   127.0.0.1: not asked about with Check for plugin updates off; asked once turned on, the
//!   newer release offered on its row; one whose module is not signed with its key refused, the
//!   plugin left as it was; the signed one put in its place, off and marked for asking more;
//! - one allowed the queue: told which queue plays, how much of it is left and Repeat, and
//!   told it is another once cleared; one adding to it: a stopped queue topped up without
//!   starting, a song the library lacks named, a second add within a second refused, the songs
//!   then ahead told by their IDs, and an add for a queue replaced while it was coming refused;
//! - one playing songs at a press on its page: the queue replaced, the first playing, a song
//!   the library lacks left out; one adding to the menu of a song: its row says so, its entry
//!   last under its name, chosen: told the song, and its answer played; one with a button in
//!   the queue panel: named by its plugin, pressed and told, shown on in place as it answered,
//!   gone once it is off; and one on the player bar, the same; an artist's tile with no menu while no
//!   plugin adds to it; one adding to the menus of albums, artists and playlists: its row says
//!   so, its entry last in an album's, chosen: told the album with the server's ID and its
//!   songs, and its answer played; told a playlist's songs in order; an artist's tile with only
//!   its entry, chosen: told the artist and its songs;
//! - one updated to ask for more: not started, marked, until allowed again;
//! - turned off and on again at once: started again once the last worker has stopped;
//! - turned off: out of settings.json, stopped, told nothing more, its page gone.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle, Model};

use crate::bench::{Step, run_steps, snapshot, write_report};
use crate::state::State;
use crate::{Actions, AppWindow, Nav, Page, Plugins, settings, views};

type Report = Rc<RefCell<String>>;

thread_local! {
    static FAILS: Cell<u32> = const { Cell::new(0) };
    static KEPT: RefCell<String> = const { RefCell::new(String::new()) };
    /// The plugins list before a switch is turned.
    static LIST: RefCell<Option<slint::ModelRc<crate::PluginRow>>> = const { RefCell::new(None) };
    /// The language chosen before the bench changes it, and Home's entry in it.
    static LANG: RefCell<(String, String)> = const { RefCell::new((String::new(), String::new())) };
}

const NOTICE: &str = "Hello from a bench plugin";

const PRESSED: &str = "Pressed refresh";
const LOOKING: &str = "Looking for new picks";
const HELLO: &str = "network = [\"api.example.test\"]\nlistening = true\n\n[[pages]]\nid = \"picks\"\ntitle = \"Picks\"\nicon = \"sparkle\"";

/// Keeps each event under the first three letters of its type (`tra` for track_started, `pau`
/// for paused), by storage_set. Answers `started` with a notice, `page_opened` with its page,
/// and `pressed` with another notice and its page as a busy notice.
fn module() -> Vec<u8> {
    let started = format!(r#"{{"actions": [{{"type": "notify", "text": "{NOTICE}"}}]}}"#);
    let page = r#"{"actions": [{"type": "show_page", "page": "picks", "children": [{"kind": "section", "title": "This week", "note": "From the bench", "children": [
        {"kind": "text", "text": "Three albums for you.", "tone": "dim"}, {"id": "refresh", "kind": "button", "label": "Refresh", "primary": true},
        {"kind": "row", "title": "First Light", "line": "Aardvark Quartet", "status": "New", "buttons": [{"id": "keep:1", "label": "Keep"}, {"id": "skip:1", "label": "Skip"}]},
        {"kind": "row", "title": "Second Wind", "line": "Not found yet", "tone": "attention", "buttons": [{"id": "keep:2", "label": "Keep"}]}]},
        {"kind": "section", "title": "Look for more", "children": [{"id": "find", "kind": "field", "label": "Artist", "placeholder": "An artist or a band"},
        {"id": "new-only", "kind": "switch", "label": "Only new releases", "hint": "Leave out what is in your library"}]}]}]}"#.replace('\n', "");
    let pressed = format!(r#"{{"actions": [{{"type": "notify", "text": "{PRESSED}"}}, {{"type": "show_page", "page": "picks", "children": [{{"kind": "notice", "title": "{LOOKING}",
        "text": "Asking api.example.test for new albums.", "busy": true, "button": {{"id": "cancel", "label": "Cancel"}}}}]}}]}}"#).replace('\n', "");
    // Each in the 1024 bytes before the next.
    assert!([&started, &page, &pressed].iter().all(|r| r.len() < 1024), "a bench plugin reply over 1024 bytes");
    let data = |s: &str| s.replace('"', "\\22");
    // The reply at `at`, of `len` bytes, when the type's first three letters are `a b c`.
    let answer = |a: u8, b: u8, c: u8, at: u32, len: usize| format!(
        "(if (i32.and (i32.and (i32.eq (local.get $a) (i32.const {a})) (i32.eq (local.get $b) (i32.const {b}))) (i32.eq (local.get $c) (i32.const {c})))
          (then (return (i64.or (i64.shl (i64.const {at}) (i64.const 32)) (i64.const {len})))))");
    let wat = format!(r#"(module
  (import "marquee" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 2)
  (data (i32.const 1024) "{}")
  (data (i32.const 2048) "{}")
  (data (i32.const 3072) "{}")
  (func (export "mp_alloc") (param i32) (result i32) (i32.const 4096))
  (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
    (local $a i32) (local $b i32) (local $c i32)
    (drop (call $set (i32.add (local.get $ptr) (i32.const 9)) (i32.const 3) (local.get $ptr) (local.get $len)))
    (local.set $a (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))))
    (local.set $b (i32.load8_u (i32.add (local.get $ptr) (i32.const 10))))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (i32.const 11))))
    {}
    {}
    {}
    (i64.const 0)))"#, data(&started), data(&page), data(&pressed),
        answer(b's', b't', b'a', 1024, started.len()), answer(b'p', b'a', b'g', 2048, page.len()), answer(b'p', b'r', b'e', 3072, pressed.len()));
    wat::parse_str(wat).expect("the bench plugin's WAT")
}

/// Answers an event whose type starts with `a b` (`ar` for artist_opened, `pa` for
/// page_opened) with `reply`, and anything else with nothing. Keeps each event as `module`
/// does.
fn answering(a: u8, b: u8, reply: &str) -> Vec<u8> {
    let wat = format!(r#"(module
  (import "marquee" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 2)
  (data (i32.const 1024) "{}")
  (func (export "mp_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
    (drop (call $set (i32.add (local.get $ptr) (i32.const 9)) (i32.const 3) (local.get $ptr) (local.get $len)))
    (if (i32.and (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const {a})) (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 10))) (i32.const {b})))
      (then (return (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {})))))
    (i64.const 0)))"#, reply.replace('"', "\\22"), reply.len());
    wat::parse_str(wat).expect("the bench plugin's WAT")
}

/// Answers `queue_changed` (an event whose type starts with `q` and has `c` as its seventh
/// letter) with `reply`, and anything else with nothing. Keeps each event under the first seven
/// letters of its type (`queue_c`, `queue_a`, `refused`).
fn topping_up(reply: &str) -> Vec<u8> {
    let wat = format!(r#"(module
  (import "marquee" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 2)
  (data (i32.const 1024) "{}")
  (func (export "mp_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
    (drop (call $set (i32.add (local.get $ptr) (i32.const 9)) (i32.const 7) (local.get $ptr) (local.get $len)))
    (if (i32.and (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const 113)) (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 15))) (i32.const 99)))
      (then (return (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {})))))
    (i64.const 0)))"#, reply.replace('"', "\\22"), reply.len());
    wat::parse_str(wat).expect("the bench plugin's WAT")
}

/// Stops with an error (`unreachable`) at an event whose type starts with `a b` (`pa` for
/// page_opened), and answers anything else with nothing.
fn faulting(a: u8, b: u8) -> Vec<u8> {
    let wat = format!(r#"(module
  (memory (export "memory") 2)
  (func (export "mp_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
    (if (i32.and (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const {a})) (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 10))) (i32.const {b})))
      (then unreachable))
    (i64.const 0)))"#);
    wat::parse_str(wat).expect("the bench plugin's WAT")
}

/// The artist page's sections: (title, album IDs).
fn sections(app: &AppWindow) -> Vec<(String, Vec<i64>)> {
    app.global::<crate::ArtistPage>().get_sections().iter().map(|s| (s.title.to_string(), s.albums.iter().map(|a| a.id as i64).collect())).collect()
}

/// The paths a stand-in was asked for.
type Asked = Rc<RefCell<Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>>>;

/// A stand-in for a plugin's picture host, on a loopback port: `/cover.png` is a picture, each
/// of `moved` a redirect to its address, any other path a 404. Its root, and the paths it is
/// asked for.
fn pictures(moved: Vec<(&'static str, String)>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let img = image::RgbaImage::from_fn(240, 240, |x, y| image::Rgba([40 + (x / 2) as u8, 90, 60 + (y / 2) as u8, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("a PNG");
    stand_in("image/png", move |path| match moved.iter().find(|m| m.0 == path) {
        Some((_, to)) => Some(format!("Location: {to}").into_bytes()),
        None => (path == "/cover.png").then(|| png.clone()),
    })
}

/// bench-updating's release 1.1.0 (`plugins/update/fixtures`), signed with `UPDATE_KEY`.
const UPDATE_FILES: [(&str, &[u8]); 4] = [
    ("plugin.toml", include_bytes!("../plugins/update/fixtures/plugin.toml")),
    ("plugin.toml.minisig2", include_bytes!("../plugins/update/fixtures/plugin.toml.minisig2")),
    ("plugin.wasm", include_bytes!("../plugins/update/fixtures/plugin.wasm")),
    ("plugin.wasm.minisig2", include_bytes!("../plugins/update/fixtures/plugin.wasm.minisig2")),
];
const UPDATE_KEY: &str = "U0xPSHB+d/lt/KcIsViEetfmI3xsodKPwk2Wm4r/8stgR1hCEpg9zkUz";

/// A stand-in for GitHub, on a loopback port: bench/updating's latest release is v1.1.0, with
/// `UPDATE_FILES`, its module changed by a byte while `forged` is set. Its root, and the paths it
/// is asked for.
fn releases(forged: std::sync::Arc<std::sync::atomic::AtomicBool>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    stand_in("application/octet-stream", move |path| {
        if path == "/repos/bench/updating/releases/latest" {
            return Some(br#"{"tag_name": "v1.1.0", "draft": false, "prerelease": false}"#.to_vec());
        }
        let name = path.strip_prefix("/bench/updating/releases/download/v1.1.0/")?;
        let mut bytes = UPDATE_FILES.iter().find(|f| f.0 == name)?.1.to_vec();
        if name == "plugin.wasm" && forged.load(std::sync::atomic::Ordering::SeqCst) {
            *bytes.last_mut()? ^= 1;
        }
        Some(bytes)
    })
}

/// A stand-in on a loopback port, answering each path with `serve`'s bytes, as `kind` (a 302
/// to the address of bytes `Location: <address>`), or a 404. Its root, and the paths it is
/// asked for.
fn stand_in(kind: &'static str, serve: impl Fn(&str) -> Option<Vec<u8>> + Send + 'static) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let root = format!("http://{}", listener.local_addr().expect("its address"));
    let paths = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = paths.clone();
    std::thread::Builder::new()
        .name("bench-stand-in".into())
        .spawn(move || {
            for mut c in listener.incoming().flatten() {
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let path = String::from_utf8_lossy(&req).split(' ').nth(1).unwrap_or_default().to_owned();
                let body = serve(&path);
                let to = body.as_ref().and_then(|b| b.strip_prefix(b"Location: ")).map(|to| format!("Location: {}\r\n", String::from_utf8_lossy(to)));
                let status = if to.is_some() { "302 Found" } else if body.is_some() { "200 OK" } else { "404 Not Found" };
                let body = if to.is_some() { Vec::new() } else { body.unwrap_or_default() };
                seen.lock().unwrap().push(path);
                let _ = write!(c, "HTTP/1.1 {status}\r\n{}Content-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", to.unwrap_or_default(), body.len());
                let _ = c.write_all(&body);
            }
        })
        .expect("the stand-in's thread");
    (root, paths)
}

/// `query` typed in Search.
fn search(app: &AppWindow, query: &str) {
    app.global::<crate::Search>().set_query(query.into());
    app.global::<Actions>().invoke_search(query.into());
}

/// The sidebar's entry for a plugin's page: under its plugin's heading, not folded away.
fn sidebar_has(app: &AppWindow, entry: &str) -> bool {
    app.global::<crate::SidebarEntries>().get_plugin_groups().iter().any(|g| g.entries.iter().any(|e| e.id == entry))
}

/// The words on Home's entry in the sidebar.
fn home_entry(app: &AppWindow) -> String {
    app.global::<crate::SidebarEntries>().get_shown().iter().find(|e| e.id == "home").map(|e| e.text.to_string()).unwrap_or_default()
}

fn install(dir: &Path, id: &str, permissions: &str, wasm: &[u8]) {
    let d = dir.join(id);
    let _ = std::fs::create_dir_all(&d);
    let toml = format!("[plugin]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"1.0\"\napi = 1\nauthor = \"Bench\"\ndescription = \"Written by MP_BENCH=plugins.\"\n\n[permissions]\n{permissions}\n");
    let _ = std::fs::write(d.join("plugin.toml"), toml);
    let _ = std::fs::write(d.join("plugin.wasm"), wasm);
}

fn line(r: &Report, text: String) {
    log::info!("plugins bench: {text}");
    r.borrow_mut().push_str(&text);
    r.borrow_mut().push('\n');
}

fn check(r: &Report, what: &str, ok: bool, detail: String) {
    if !ok {
        FAILS.with(|f| f.set(f.get() + 1));
        crate::bench::count_fail();
    }
    line(r, format!("  [{}] {what}: {detail}", if ok { "ok" } else { "FAIL" }));
}

/// (ID, allowed, hint, what it asks) of each row.
fn rows(app: &AppWindow) -> Vec<(String, bool, String, String)> {
    app.global::<Plugins>().get_list().iter().map(|p| (p.id.to_string(), p.allowed, p.hint.to_string(), p.more.to_string())).collect()
}

fn row(app: &AppWindow, id: &str) -> Option<(bool, String, String)> {
    rows(app).into_iter().find(|r| r.0 == id).map(|r| (r.1, r.2, r.3))
}

fn kept(st: &State) -> String {
    std::fs::read_to_string(st.paths.plugin_data().join("bench-hello.json")).unwrap_or_default()
}

/// What bench-queue was last told of the queue.
fn queue_told(st: &State) -> String {
    std::fs::read_to_string(st.paths.plugin_data().join("bench-queue.json")).unwrap_or_default()
}

/// The library's first `n` tracks, album by album.
fn queue_tracks(st: &State, n: usize) -> Vec<library::Track> {
    let albums = library::query::all_albums(&st.db, library::query::AlbumSort::Artist, false).unwrap_or_default();
    albums.iter().flat_map(|a| library::query::album_tracks(&st.db, a.id).unwrap_or_default()).take(n).collect()
}

pub fn run() {
    // It empties the plugins folder and plugin-data, and changes the library's server links.
    assert!(crate::paths::Paths::overridden(), "plugins bench requires a disposable MP_DATA_DIR");
    let r: Report = Rc::default();
    let mut steps: Vec<Step> = Vec::new();
    macro_rules! step {
        ($ms:expr, $f:expr) => {{
            let r = r.clone();
            let f: Box<dyn FnOnce(&Rc<State>, &AppWindow, &Report)> = Box::new($f);
            steps.push(($ms, Box::new(move |st: &Rc<State>, app: &AppWindow| f(st, app, &r))));
        }};
    }

    // ---- the list ------------------------------------------------------------------------
    step!(1500, |st, app, r| {
        let dir = st.paths.plugins();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(st.paths.plugin_data());
        install(&dir, "bench-hello", HELLO, &module());
        install(&dir, "bench-broken", "", b"\0asm not a module");
        st.settings.borrow_mut().plugins.clear();
        // Allowed once, its folder since deleted.
        st.settings.borrow_mut().plugins.insert("bench-gone".into(), crate::plugins::Grant { listening: true, ..Default::default() });
        crate::plugins::install(st);
        let list = rows(app);
        line(r, format!("[start] {list:?}"));
        check(r, "one allowed whose folder is gone is no longer allowed", !st.settings.borrow().plugins.contains_key("bench-gone"), String::new());
        check(r, "both listed, by ID, after those that come with the app, none allowed", list.iter().map(|r| (r.0.as_str(), r.1)).eq([("release-sections", false), ("bench-broken", false), ("bench-hello", false)]), format!("{list:?}"));
        let (_, hint, more) = row(app, "bench-hello").unwrap_or_default();
        check(r, "what it asks for is in view: the host and listening; what it says of itself under More", hint.contains("api.example.test") && hint.contains("what you play") && more.contains("Written by MP_BENCH=plugins.") && !more.contains("api.example.test"), format!("{hint} | {more}"));
        check(r, "nothing running, nothing kept", kept(st).is_empty(), String::new());
        let hits = settings::nav::find("plugins");
        check(r, "Find a setting: \"plugins\" finds the list", hits.first().is_some_and(|h| h.label == "Installed plugins" && h.section == settings::nav::CONNECTIONS), format!("{hits:?}"));
        views::go(st, Page::Settings);
        // As the filter's hit does: the section, the row scrolled into view.
        views::settings_jump(st, settings::nav::CONNECTIONS, "Installed plugins");
    });
    // Once its outline is gone (2.4 s; the row keeps itself in view until then), on to the rows
    // below it.
    step!(2600, |_st, app, _r| {
        let nav = app.global::<Nav>();
        nav.set_page_scroll(nav.get_page_scroll() - 640.0);
    });
    step!(600, |_st, app, _r| {
        snapshot(app, "plugins-01-list");
        LIST.with(|l| *l.borrow_mut() = Some(app.global::<Plugins>().get_list()));
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), true);
    });

    // ---- one allowed -------------------------------------------------------------------------
    step!(1500, |st, app, r| {
        let grant = st.settings.borrow().plugins.get("bench-hello").cloned();
        check(r, "settings keep what it was allowed", grant.as_ref().is_some_and(|g| g.network == ["api.example.test"] && g.listening), format!("{grant:?}"));
        let same = LIST.with(|l| l.borrow_mut().take()).is_some_and(|l| l == app.global::<Plugins>().get_list());
        check(r, "its switch is on, the row changed in place (the switch keeps the focus)", row(app, "bench-hello").is_some_and(|r| r.0) && same, String::new());
        let flash = app.global::<Nav>().get_flash().to_string();
        check(r, "it started and its notice is shown, named by it", flash == format!("bench-hello: {NOTICE}"), flash);
        let k = kept(st);
        check(r, "what it keeps is in plugin-data/bench-hello.json", k.contains(r#""sta":"#), k.clone());
        check(r, "told the app's language after it started", k.contains(&format!(r#"\"language\":\"{}\""#, marquee_i18n::current().code)), k);
        snapshot(app, "plugins-02-allowed");
        check(r, "its page has an entry in the sidebar", sidebar_has(app, "plugin:bench-hello/picks"), String::new());
        // Before any entry is left out or any plugin stops (either sets the app's own list from
        // Rust): its entry only in its group.
        let own: Vec<String> = app.global::<crate::SidebarEntries>().get_shown().iter().filter(|e| e.page == Page::Plugin).map(|e| e.id.to_string()).collect();
        check(r, "not among the app's own entries too", own.is_empty(), format!("{own:?}"));
        app.global::<Actions>().invoke_plugin_page_open("plugin:bench-hello/picks".into());
        // Pinned open for the snapshot: its entry beside the page.
        app.global::<Nav>().set_sidebar_pinned(true);
    });
    step!(1200, |st, app, r| {
        let p = app.global::<Plugins>();
        let blocks: Vec<_> = p.get_blocks().iter().map(|b| (b.kind, b.text.to_string())).collect();
        check(r, "its page opened: told so, and drawn as it showed it", app.global::<Nav>().get_page() == Page::Plugin && p.get_title() == "Picks" && kept(st).contains(r#""pag":"#)
            && blocks == [(0, "This week".into()), (1, "Three albums for you.".into()), (2, "Refresh".into()), (3, "First Light".into()), (3, "Second Wind".into()),
                (0, "Look for more".into()), (4, "Artist".into()), (5, "Only new releases".into())], format!("{blocks:?}"));
        check(r, "the pill names it", st.history.borrow().current.title() == "Picks", String::new());
        snapshot(app, "plugins-02-page");
        app.global::<Nav>().set_sidebar_pinned(false);
        app.global::<Actions>().invoke_plugin_submitted("find".into(), "Aardvark Quartet".into());
        app.global::<Actions>().invoke_plugin_toggled("new-only".into(), true);
    });
    step!(600, |st, app, r| {
        let k = kept(st);
        check(r, "Enter in its field: told what it held", k.contains(r#"\"id\":\"find\",\"value\":\"Aardvark Quartet\""#), k.clone());
        let on = app.global::<Plugins>().get_blocks().iter().find(|b| b.id == "new-only").is_some_and(|b| b.on);
        check(r, "its switch turned: on at once, and told so", on && k.contains(r#"\"id\":\"new-only\",\"on\":true"#), k);
        app.global::<Actions>().invoke_plugin_pressed("skip:1".into());
    });
    step!(600, |st, app, r| {
        check(r, "a row's button pressed: told which", kept(st).contains(r#"\"id\":\"skip:1\""#), String::new());
        app.global::<Actions>().invoke_plugin_pressed("refresh".into());
    });
    step!(1000, |st, app, r| {
        let flash = app.global::<Nav>().get_flash().to_string();
        check(r, "a button pressed: told which, and it answered", flash == format!("bench-hello: {PRESSED}") && kept(st).contains(r#"\"id\":\"refresh\""#), flash);
        let blocks = app.global::<Plugins>().get_blocks();
        let notice = blocks.row_data(0).map(|b| (b.kind, b.text.to_string(), b.busy, b.buttons.row_data(0).map(|x| x.id.to_string())));
        check(r, "the page shown again as a notice: busy, with its button", blocks.row_count() == 1 && notice == Some((6, LOOKING.into(), true, Some("cancel".into()))), format!("{notice:?}"));
        snapshot(app, "plugins-02-notice");
        app.global::<Actions>().invoke_plugin_pressed("cancel".into());
    });
    step!(600, |st, _app, r| {
        check(r, "the notice's button pressed: told which", kept(st).contains(r#"\"id\":\"cancel\""#), String::new());
        views::back(st);
    });
    step!(800, |st, _app, r| {
        let albums = library::query::all_albums(&st.db, library::query::AlbumSort::Artist, false).unwrap_or_default();
        let tracks = albums.first().map(|a| library::query::album_tracks(&st.db, a.id).unwrap_or_default()).unwrap_or_default();
        line(r, format!("[play] {:?}", tracks.first().map(|t| t.title.clone())));
        crate::playback::play_tracks(st, tracks, 0);
    });
    // The first play opens the output device first: a second or two.
    step!(3500, |st, _app, r| {
        let k = kept(st);
        check(r, "told what plays", k.contains(r#""tra":"#) && k.contains("library_id"), k);
        crate::playback::toggle_play(st);
    });
    step!(1500, |st, _app, r| {
        let k = kept(st);
        check(r, "told it paused", k.contains(r#""pau":"#), k);
        crate::playback::toggle_play(st);
    });
    step!(1500, |st, app, r| {
        let k = kept(st);
        check(r, "told it resumed", k.contains(r#""res":"#), k);
        app.global::<Actions>().invoke_plugin_allow("bench-broken".into(), true);
    });

    // ---- a module that does not load ---------------------------------------------------------------
    step!(1500, |_st, app, r| {
        let broken = row(app, "bench-broken");
        check(r, "allowed, and marked as stopped with an error", broken.as_ref().is_some_and(|b| b.0 && b.1.contains("error")), format!("{broken:?}"));
        snapshot(app, "plugins-03-failed");
    });
    // ---- one that stops with an error once it runs: its page opened ---------------------
    step!(500, |st, app, _r| {
        install(&st.paths.plugins(), "bench-faulty", "[[pages]]\nid = \"oops\"\ntitle = \"Oops\"", &faulting(b'p', b'a'));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-faulty".into(), true);
    });
    step!(1200, |_st, app, r| {
        check(r, "running, its page has an entry in the sidebar", sidebar_has(app, "plugin:bench-faulty/oops"), String::new());
        app.global::<Actions>().invoke_plugin_page_open("plugin:bench-faulty/oops".into());
    });
    step!(1200, |_st, app, r| {
        let faulty = row(app, "bench-faulty");
        check(r, "stopped with an error on its page: marked, its page gone from the sidebar and the screen", faulty.as_ref().is_some_and(|f| f.0 && f.1.contains("error"))
            && !sidebar_has(app, "plugin:bench-faulty/oops") && app.global::<Nav>().get_page() == Page::Home, format!("{faulty:?}, {:?}", app.global::<Nav>().get_page()));
    });

    // ---- an artist page arranged -----------------------------------------------------------
    // An artist with two albums or more: the plugin puts the second in a section of its own
    // and names an album that is not theirs.
    let own: Rc<RefCell<Vec<i64>>> = Rc::default();
    let artist: Rc<RefCell<String>> = Rc::default();
    let (o, n) = (own.clone(), artist.clone());
    step!(500, move |st, app, r| {
        let name = library::query::album_artists(&st.db).unwrap_or_default().into_iter().find(|g| g.albums >= 2).map(|g| g.name).unwrap_or_default();
        *n.borrow_mut() = name.clone();
        let artist = library::query::find_artist(&st.db, &name).ok().flatten();
        let (albums, _) = library::query::artist_albums(&st.db, artist.as_ref().map_or(-1, |a| a.id)).unwrap_or_default();
        *o.borrow_mut() = albums.iter().map(|a| a.id).collect();
        let key = artist.map(|a| a.key).unwrap_or_default();
        let second = albums.get(1).map_or(-1, |a| a.id);
        let reply = format!(r#"{{"actions": [{{"type": "arrange_artist", "artist": "{key}", "sections": [{{"title": "Picked", "albums": [{second}, 999999]}}]}}]}}"#);
        line(r, format!("[arrange] {name}: {:?}", o.borrow()));
        install(&st.paths.plugins(), "bench-arranger", "library = \"read\"", &answering(b'a', b'r', &reply));
        crate::plugins::install(st);
        let hint = row(app, "bench-arranger").map(|r| r.1).unwrap_or_default();
        check(r, "what it asks for is shown: the library", hint.contains("Reads your library"), hint);
        app.global::<Actions>().invoke_plugin_allow("bench-arranger".into(), true);
    });
    // Once it has started (its module is read off the UI thread).
    let n = artist.clone();
    step!(500, move |st, _app, _r| views::open_artist(st, &n.borrow()));
    let o = own.clone();
    step!(1500, move |st, app, r| {
        let own = o.borrow().clone();
        let got = sections(app);
        line(r, format!("  sections {got:?}"));
        let picked = own.get(1).copied().unwrap_or_default();
        let want = vec![("Picked".to_owned(), vec![picked]), ("Albums".to_owned(), own.iter().copied().filter(|&id| id != picked).collect())];
        check(r, "the page in its sections, the rest in the page's own, nothing brought in", own.len() >= 2 && got.iter().take(2).cloned().eq(want), String::new());
        check(r, "settings keep that it may read the library", st.settings.borrow().plugins.get("bench-arranger").is_some_and(|g| g.library), String::new());
        snapshot(app, "plugins-04-artist");
        app.global::<Actions>().invoke_plugin_allow("bench-arranger".into(), false);
    });
    let o = own.clone();
    step!(800, move |_st, app, r| {
        let got = sections(app);
        check(r, "turned off: the page as the app arranges it", got.first().is_some_and(|s| s.0 == "Albums" && s.1 == *o.borrow()), format!("{got:?}"));
        app.global::<Actions>().invoke_plugin_allow("bench-arranger".into(), true);
    });
    // Turned off as soon as the page opens: its answer, which comes after, is left out.
    let n = artist.clone();
    step!(800, move |st, app, _r| {
        views::open_artist(st, &n.borrow());
        app.global::<Actions>().invoke_plugin_allow("bench-arranger".into(), false);
    });
    let o = own.clone();
    step!(1000, move |_st, app, r| {
        let got = sections(app);
        check(r, "turned off before it answered: its answer left out", got.first().is_some_and(|s| s.0 == "Albums" && s.1 == *o.borrow()), format!("{got:?}"));
    });

    // ---- one that comes with the app: Release sections ------------------------------------
    // The arranged artist's second album made live and its third a single, for this part only.
    let tides: Rc<RefCell<(Vec<i64>, i64, i64)>> = Rc::default();
    let (t, o) = (tides.clone(), own.clone());
    step!(500, move |st, app, r| {
        let ids = o.borrow().clone();
        let (live, single) = (ids.get(1).copied().unwrap_or(-1), ids.get(2).copied().unwrap_or(-1));
        let _ = st.db.execute("UPDATE albums SET release_type = 'album; live' WHERE id = ?1", [live]);
        let _ = st.db.execute("UPDATE albums SET release_type = 'single' WHERE id = ?1", [single]);
        *t.borrow_mut() = (ids.iter().copied().filter(|&id| id != live && id != single).collect(), live, single);
        let row = row(app, "release-sections").unwrap_or_default();
        check(r, "Release sections listed, off, asking only to read the library, as coming with the app", !row.0 && row.1 == "Reads your library." && row.2.contains("comes with Marquee Player"), format!("{row:?}"));
        app.global::<Actions>().invoke_plugin_allow("release-sections".into(), true);
    });
    let n = artist.clone();
    step!(500, move |st, _app, _r| views::open_artist(st, &n.borrow()));
    let t = tides.clone();
    step!(1500, move |st, app, r| {
        let (rest, live, single) = t.borrow().clone();
        let got = sections(app);
        let want = [("Albums".to_owned(), rest.clone()), ("Singles".to_owned(), vec![single]), ("Live albums".to_owned(), vec![live])];
        check(r, "allowed: the artist's albums in Albums, Singles and Live albums", rest.len() >= 2 && got.iter().take(3).cloned().eq(want), format!("{got:?}"));
        // Below its top tracks, for the snapshot.
        app.global::<Nav>().set_page_scroll(-560.0);
        snapshot(app, "plugins-04-release-sections");
        views::go(st, Page::Settings);
        views::settings_section(st, settings::nav::CONNECTIONS);
        app.global::<Actions>().invoke_plugin_details("release-sections".into());
    });
    step!(800, |_st, app, r| {
        let switches: Vec<_> = app.global::<Plugins>().get_blocks().iter().filter(|b| b.kind == 5).map(|b| (b.id.to_string(), b.on)).collect();
        check(r, "its page in Settings has its page of settings: a switch a kind, all on, then singles and EPs together, off", app.global::<Plugins>().get_detail().settings && switches.len() == 8 && switches.iter().take(7).all(|s| s.1) && switches.last() == Some(&("together".to_string(), false)), format!("{switches:?}"));
        snapshot(app, "plugins-04-release-sections-settings");
        app.global::<Actions>().invoke_plugin_toggled("live".into(), false);
    });
    let n = artist.clone();
    step!(600, move |st, _app, _r| views::open_artist(st, &n.borrow()));
    let t = tides.clone();
    step!(1500, move |st, app, r| {
        let (rest, live, single) = t.borrow().clone();
        let got = sections(app);
        let mut albums = rest.clone();
        albums.push(live);
        let sorted = |mut v: Vec<i64>| { v.sort(); v };
        let first = got.first().map(|s| (s.0.clone(), sorted(s.1.clone())));
        check(r, "Live albums switched off there: the live album back under Albums", first == Some(("Albums".to_owned(), sorted(albums))) && got.get(1) == Some(&("Singles".to_owned(), vec![single])) && !got.iter().any(|s| s.0 == "Live albums"), format!("{got:?}"));
        let kept = std::fs::read_to_string(st.paths.plugin_data().join("release-sections.json")).unwrap_or_default();
        check(r, "and kept in its storage", kept.contains("live"), kept);
        views::go(st, Page::Settings);
        views::settings_section(st, settings::nav::CONNECTIONS);
        app.global::<Actions>().invoke_plugin_details("release-sections".into());
    });
    let t = tides.clone();
    step!(800, move |st, app, _r| {
        app.global::<Actions>().invoke_plugin_toggled("live".into(), true);
        app.global::<Actions>().invoke_plugin_allow("release-sections".into(), false);
        app.global::<Actions>().invoke_plugin_details("".into());
        let (_, live, single) = *t.borrow();
        let _ = st.db.execute("UPDATE albums SET release_type = NULL WHERE id IN (?1, ?2)", [live, single]);
    });

    // ---- a page of tiles -------------------------------------------------------------------
    // Their pictures from a stand-in on this machine, a host the plugin is allowed: one there,
    // one it has not, one on a host the plugin was not allowed, never asked for, and two sent
    // on: to another host it is allowed, followed, and to one it is not, never asked.
    let (asked, there, away): (Asked, Asked, Asked) = Default::default();
    let (a, t, w) = (asked.clone(), there.clone(), away.clone());
    step!(500, move |st, app, _r| {
        let (there_root, there_paths) = pictures(vec![]);
        let (away_root, away_paths) = pictures(vec![]);
        let (root, paths) = pictures(vec![("/moved.png", format!("{there_root}/cover.png")), ("/away.png", format!("{away_root}/cover.png"))]);
        *a.borrow_mut() = Some(paths);
        *t.borrow_mut() = Some(there_paths);
        *w.borrow_mut() = Some(away_paths);
        let reply = format!(r#"{{"actions": [{{"type": "show_page", "page": "discover", "children": [{{"kind": "section", "title": "Picked for you", "children": [{{"kind": "tiles", "tiles": [
            {{"id": "album:1", "title": "First Light", "line": "Aardvark Quartet", "image": "{root}/cover.png"}}, {{"id": "album:2", "title": "Second Wind", "line": "The Example Ensemble", "image": "{root}/missing.png"}},
            {{"id": "artist:1", "title": "Aardvark Quartet", "line": "Artist", "round": true, "image": "https://img.example.test/a.png"}},
            {{"id": "album:3", "title": "Third Way", "line": "Sent on", "image": "{root}/moved.png"}}, {{"id": "album:4", "title": "Fourth Wall", "line": "Sent away", "image": "{root}/away.png"}}]}}]}},
            {{"kind": "section", "title": "Sign in", "children": [{{"id": "password", "kind": "field", "label": "Password", "value": "hunter2", "secret": true}}]}}]}}]}}"#).replace('\n', "");
        let (host, there_host) = (root.trim_start_matches("http://"), there_root.trim_start_matches("http://"));
        install(&st.paths.plugins(), "bench-tiles", &format!("network = [\"{host}\", \"{there_host}\", \"*.example.net\"]\n\n[[pages]]\nid = \"discover\"\ntitle = \"Discover\"\nicon = \"albums\""), &answering(b'p', b'a', &reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-tiles".into(), true);
    });
    step!(500, |_st, app, _r| app.global::<Actions>().invoke_plugin_page_open("plugin:bench-tiles/discover".into()));
    step!(2000, move |_st, app, r| {
        let blocks = app.global::<Plugins>().get_blocks();
        let tiles: Vec<_> = blocks.row_data(1).map(|b| b.tiles.iter().map(|t| (t.id.to_string(), t.title.to_string(), t.round, t.has_image)).collect()).unwrap_or_default();
        check(r, "its tiles drawn as one block, the artist's round, a picture where it could be had and a placeholder where not", blocks.row_count() == 4 && blocks.row_data(1).is_some_and(|b| b.kind == 7)
            && tiles == [("album:1".into(), "First Light".into(), false, true), ("album:2".into(), "Second Wind".into(), false, false), ("artist:1".into(), "Aardvark Quartet".into(), true, false),
                ("album:3".into(), "Third Way".into(), false, true), ("album:4".into(), "Fourth Wall".into(), false, false)], format!("{tiles:?}"));
        let secret = blocks.row_data(3).map(|b| (b.kind, b.id.to_string(), b.secret));
        check(r, "a secret field hides what it holds", secret == Some((4, "password".into(), true)), format!("{secret:?}"));
        let hint = row(app, "bench-tiles").map(|r| r.1).unwrap_or_default();
        check(r, "a domain it may reach all of shown in its row as written", hint.contains(", *.example.net."), hint);
        let mut paths = asked.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        paths.sort();
        check(r, "pictures asked only of the host it was allowed, once each", paths == ["/away.png", "/cover.png", "/missing.png", "/moved.png"], format!("{paths:?}"));
        let sent = |a: &Asked| a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        let (there, away) = (sent(&there), sent(&away));
        check(r, "a picture sent on to another host it may reach followed, one sent elsewhere never asked for", there == ["/cover.png"] && away.is_empty(), format!("{there:?} {away:?}"));
        snapshot(app, "plugins-05-tiles");
        // The keyboard: Tab to the tiles (the page's first stop), Right to the second.
        app.invoke_focus_shortcuts();
        crate::bench::tabs(app, 1);
        crate::bench::press(app, slint::platform::Key::RightArrow, &[]);
    });
    step!(500, |_st, app, _r| {
        snapshot(app, "plugins-05-tiles-keys");
        crate::bench::press(app, slint::platform::Key::Return, &[]);
    });
    step!(600, |st, _app, r| {
        let k = std::fs::read_to_string(st.paths.plugin_data().join("bench-tiles.json")).unwrap_or_default();
        check(r, "the keyboard: Tab to its tiles, Right, Enter presses the second", k.contains(r#"\"id\":\"album:2\""#), k);
    });

    // ---- a section of Search ------------------------------------------------------------------
    // One allowed `search` answers "aardvark" with a section of its own; bench-hello, not
    // allowed it, is never told what is searched (it keeps every event it is told).
    step!(500, |st, app, _r| {
        let reply = r#"{"actions": [{"type": "show_search", "query": "aardvark", "children": [{"kind": "section", "title": "Beyond your library", "children": [{"kind": "tiles", "tiles": [
            {"id": "artist:9", "title": "Aardvark Quartet", "line": "Jazz, from 1994", "round": true}, {"id": "artist:10", "title": "Aardvarks United", "line": "Rock", "round": true}]}]}]}]}"#.replace('\n', "");
        install(&st.paths.plugins(), "bench-search", "search = true", &answering(b's', b'e', &reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-search".into(), true);
        views::go(st, Page::Search);
        app.global::<crate::Search>().set_query("aardvark".into());
        app.global::<Actions>().invoke_search("aardvark".into());
    });
    step!(2000, |st, app, r| {
        let hint = row(app, "bench-search").map(|r| r.1).unwrap_or_default();
        check(r, "what it asks for is shown: what you search for", hint.contains("what you search for"), hint);
        let sections: Vec<_> = app.global::<crate::Search>().get_plugins().iter().map(|s| (s.name.to_string(), s.blocks.iter().map(|b| (b.kind, b.text.to_string(), b.tiles.row_count())).collect::<Vec<_>>())).collect();
        check(r, "told what was searched once typing stopped, and its section shown under the library's, headed by its name", sections == [("bench-search".to_owned(), vec![(0, "Beyond your library".to_owned(), 0), (7, "Beyond your library".to_owned(), 2)])], format!("{sections:?}"));
        check(r, "a plugin not allowed search is not told what is searched", !kept(st).contains(r#""sea":"#), String::new());
        snapshot(app, "plugins-06-search");
        // Typed on, and back, before typing stopped: told again.
        search(app, "aardvarks");
        search(app, "aardvark");
    });
    step!(2000, |_st, app, r| {
        let n = app.global::<crate::Search>().get_plugins().row_count();
        check(r, "typed on and back before typing stopped: told again, its section back", n == 1, format!("{n} sections"));
        search(app, "zebra crossing");
    });
    // It answers every search with its section for "aardvark".
    step!(1500, |_st, app, r| {
        let n = app.global::<crate::Search>().get_plugins().row_count();
        check(r, "its answer for another query than the one searched: left out", n == 0, format!("{n} sections"));
        search(app, "aardvark year:1990s");
    });
    step!(1500, |_st, app, r| {
        let n = app.global::<crate::Search>().get_plugins().row_count();
        check(r, "a search with operators: its section gone, and nothing told", n == 0, format!("{n} sections"));
        search(app, "aardvark");
    });
    step!(2000, |_st, app, _r| app.global::<Actions>().invoke_plugin_allow("bench-search".into(), false));
    step!(800, |_st, app, r| {
        let n = app.global::<crate::Search>().get_plugins().row_count();
        check(r, "turned off: its section gone", n == 0, format!("{n} sections"));
        search(app, "");
    });

    // ---- a page kept out of the sidebar ----------------------------------------------------------
    // bench-account's Account page has `sidebar = false`; a press on its other page answers with
    // `open_page` for it.
    step!(500, |st, app, _r| {
        let pages = "[[pages]]\nid = \"main\"\ntitle = \"Main\"\n\n[[pages]]\nid = \"account\"\ntitle = \"Account\"\nsidebar = false";
        install(&st.paths.plugins(), "bench-account", pages, &answering(b'p', b'r', r#"{"actions": [{"type": "open_page", "page": "account"}]}"#));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-account".into(), true);
    });
    step!(1200, |st, app, r| {
        let g = app.global::<crate::SidebarEntries>();
        let group = g.get_plugin_groups().iter().find(|g| g.id == "plugin:bench-account").map(|g| (g.title.to_string(), g.entries.iter().map(|e| e.id.to_string()).collect::<Vec<_>>()));
        let apart = !g.get_shown().iter().any(|e| e.page == Page::Plugin);
        check(r, "in the sidebar under its name, after the app's own entries", apart && group == Some(("BENCH-ACCOUNT".into(), vec!["plugin:bench-account/main".into()])), format!("{group:?}"));
        let row = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-account").map(|p| (p.page.to_string(), p.page_title.to_string()));
        check(r, "its page with sidebar = false: no entry, the other one has; Open on its row", sidebar_has(app, "plugin:bench-account/main") && !sidebar_has(app, "plugin:bench-account/account") && row == Some(("plugin:bench-account/account".into(), "Account".into())), format!("{row:?}"));
        let listed = app.global::<crate::SidebarEntries>().get_all().iter().any(|e| e.id == "plugin:bench-account/main" && e.hint.contains("bench-account"));
        check(r, "Settings > Interface > Sidebar lists its entry", listed, String::new());
        app.global::<Actions>().invoke_sidebar_toggle("plugin:bench-account/main".into());
        let hidden = !sidebar_has(app, "plugin:bench-account/main") && st.settings.borrow().sidebar_hidden.iter().any(|h| h == "plugin:bench-account/main");
        app.global::<Actions>().invoke_sidebar_toggle("plugin:bench-account/main".into());
        check(r, "its switch there leaves the entry out, kept in sidebar_hidden, and back", hidden && sidebar_has(app, "plugin:bench-account/main"), String::new());
        app.global::<Actions>().invoke_sidebar_fold("plugin:bench-account".into());
        let folded = !sidebar_has(app, "plugin:bench-account/main") && g.get_plugin_groups().iter().any(|g| g.id == "plugin:bench-account" && g.folded) && st.settings.borrow().sidebar_folded.iter().any(|f| f == "plugin:bench-account");
        app.global::<Actions>().invoke_sidebar_fold("plugin:bench-account".into());
        check(r, "its heading folds its entries away, kept in sidebar_folded, and back", folded && sidebar_has(app, "plugin:bench-account/main") && st.settings.borrow().sidebar_folded.is_empty(), String::new());
        app.global::<Nav>().set_sidebar_forced(true);
    });
    // Another language while a plugin's entries are in the sidebar: the app's own follow it.
    let said: Rc<RefCell<String>> = Rc::default();
    let s = said.clone();
    step!(300, move |st, app, _r| {
        let home = home_entry(app);
        let was = st.settings.borrow().language.clone();
        let other = if marquee_i18n::current().code == "de" { "fr" } else { "de" };
        LANG.with(|l| *l.borrow_mut() = (was, home));
        *s.borrow_mut() = row(app, "bench-account").map(|r| r.1 + &r.2).unwrap_or_default();
        crate::language::choose(st, other.into());
    });
    step!(500, move |st, app, r| {
        let (was, before) = LANG.with(|l| l.borrow().clone());
        let now = home_entry(app);
        check(r, "with its entries in the sidebar, the app's own follow a change of language", !now.is_empty() && now != before && sidebar_has(app, "plugin:bench-account/main"), format!("{before:?} then {now:?}"));
        let row_now = row(app, "bench-account").map(|r| r.1 + &r.2).unwrap_or_default();
        check(r, "and so does its row in Settings", !row_now.is_empty() && row_now != *said.borrow(), format!("{:?} then {row_now:?}", said.borrow()));
        crate::language::choose(st, was);
    });
    step!(800, |st, app, _r| {
        snapshot(app, "plugins-07-sidebar");
        app.global::<Nav>().set_sidebar_forced(false);
        views::go(st, Page::Settings);
        views::settings_jump(st, settings::nav::CONNECTIONS, "Check for plugin updates");
    });
    step!(2600, |_st, app, _r| app.global::<Nav>().set_page_scroll(-1200.0));
    step!(600, |_st, app, _r| {
        snapshot(app, "plugins-07-account-row");
        app.global::<Actions>().invoke_plugin_page_open("plugin:bench-account/account".into());
    });
    step!(800, |st, app, r| {
        let open = app.global::<Plugins>().get_open().to_string();
        check(r, "Open on its row: the page on screen, told it opened", app.global::<Nav>().get_page() == Page::Plugin && open == "plugin:bench-account/account" && std::fs::read_to_string(st.paths.plugin_data().join("bench-account.json")).unwrap_or_default().contains("account"), open);
        app.global::<Actions>().invoke_plugin_page_open("plugin:bench-account/main".into());
    });
    step!(600, |_st, app, _r| app.global::<Actions>().invoke_plugin_pressed("sign-in".into()));
    step!(800, |_st, app, r| {
        let open = app.global::<Plugins>().get_open().to_string();
        check(r, "a press on its other page answered with open_page: that page on screen", app.global::<Nav>().get_page() == Page::Plugin && open == "plugin:bench-account/account", open);
        snapshot(app, "plugins-07-account-page");
        app.global::<Actions>().invoke_plugin_allow("bench-account".into(), false);
    });

    // ---- hosts the user types ---------------------------------------------------------------------
    // bench-hosts asks for `user_network`, and answers `hosts_changed` with a request to the
    // stand-in on this machine, which only a host the user typed lets it reach.
    let hosts_asked: Asked = Rc::default();
    let stand_in: Rc<RefCell<String>> = Rc::default();
    let (a, h) = (hosts_asked.clone(), stand_in.clone());
    step!(500, move |st, app, _r| {
        let (root, paths) = pictures(vec![]);
        *a.borrow_mut() = Some(paths);
        let reply = format!(r#"{{"actions": [{{"type": "http", "id": "h", "method": "GET", "url": "{root}/cover.png"}}]}}"#);
        *h.borrow_mut() = root.trim_start_matches("http://").to_string();
        install(&st.paths.plugins(), "bench-hosts", "user_network = \"Your server's address\"", &answering(b'h', b'o', &reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-hosts".into(), true);
    });
    let (a, h) = (hosts_asked.clone(), stand_in.clone());
    step!(1200, move |st, app, r| {
        let p = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-hosts");
        let paths = a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-hosts.json")).unwrap_or_default();
        check(r, "allowed: a field on its row for a host, none typed yet, so not reached", p.as_ref().is_some_and(|p| p.host_label == "Your server's address" && p.hosts.row_count() == 0 && p.hint.contains("hosts you type")) && paths.is_empty() && told.contains(r#"\"hosts\":[]"#), format!("{paths:?} {told}"));
        let taken = app.global::<Actions>().invoke_plugin_add_host("bench-hosts".into(), "http://192.0.2.1/rest".into());
        let flash = app.global::<Nav>().get_flash().to_string();
        let none = st.settings.borrow().plugins.get("bench-hosts").is_some_and(|g| g.hosts.is_empty());
        check(r, "an address with a scheme and path: not a host, said so, and left in the field", none && flash.contains("Not a host") && !taken, flash);
        let taken = app.global::<Actions>().invoke_plugin_add_host("bench-hosts".into(), h.borrow().as_str().into());
        check(r, "a host: taken, so the field is cleared", taken, String::new());
    });
    let (a, h) = (hosts_asked.clone(), stand_in.clone());
    step!(1500, move |st, app, r| {
        let host = h.borrow().clone();
        let paths = a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        let kept = st.settings.borrow().plugins.get("bench-hosts").map(|g| g.hosts.clone()).unwrap_or_default();
        let row: Vec<String> = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-hosts").map(|p| p.hosts.iter().map(|h| h.to_string()).collect()).unwrap_or_default();
        check(r, "a host typed and allowed: kept in settings.json, on its row, told, and reached", kept == [host.clone()] && row == [host] && paths == ["/cover.png"], format!("{kept:?} {row:?} {paths:?}"));
        if let Some(p) = a.borrow().as_ref() {
            p.lock().unwrap().clear();
        }
        // Updated: a new plugin.toml, as an update writes it.
        let dir = st.paths.plugins().join("bench-hosts");
        let toml = std::fs::read_to_string(dir.join("plugin.toml")).unwrap_or_default().replace("version = \"1.0\"", "version = \"1.1\"");
        let _ = std::fs::write(dir.join("plugin.toml"), toml);
        crate::plugins::install(st);
    });
    let (a, h) = (hosts_asked.clone(), stand_in.clone());
    step!(1500, move |st, app, r| {
        let paths = a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        let p = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-hosts");
        check(r, "updated: the host it was allowed kept, and reached again", p.as_ref().is_some_and(|p| p.more.starts_with("1.1") && p.hosts.iter().any(|x| x == h.borrow().as_str())) && paths == ["/cover.png"], format!("{paths:?}"));
        views::go(st, Page::Settings);
        views::settings_section(st, settings::nav::CONNECTIONS);
        app.global::<Actions>().invoke_plugin_details("bench-hosts".into());
    });
    let (a, h) = (hosts_asked.clone(), stand_in.clone());
    step!(600, move |_st, app, r| {
        let d = app.global::<Plugins>().get_detail();
        let typed: Vec<String> = d.hosts.iter().map(|x| x.to_string()).collect();
        check(r, "its row clicked: its own page, with what it asks, the field and the host typed for it", d.id == "bench-hosts" && d.allowed && d.hint.contains("hosts you type") && d.host_label == "Your server's address" && typed == [h.borrow().clone()], format!("{typed:?}"));
        snapshot(app, "plugins-07-hosts");
        if let Some(p) = a.borrow().as_ref() {
            p.lock().unwrap().clear();
        }
        app.global::<Actions>().invoke_plugin_remove_host("bench-hosts".into(), h.borrow().as_str().into());
    });
    let a = hosts_asked.clone();
    step!(1500, move |st, app, r| {
        let paths = a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        let none = st.settings.borrow().plugins.get("bench-hosts").is_some_and(|g| g.hosts.is_empty());
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-hosts.json")).unwrap_or_default();
        check(r, "removed: out of settings.json, started again without it, not reached", none && paths.is_empty() && told.contains(r#"\"hosts\":[]"#), format!("{paths:?}"));
        let d = app.global::<Plugins>().get_detail();
        check(r, "and gone from its page, which stays open", d.id == "bench-hosts" && d.hosts.row_count() == 0, String::new());
        app.global::<Actions>().invoke_plugin_details("".into());
        let (d, lit) = (app.global::<Plugins>().get_detail(), app.global::<crate::SettingsView>().get_highlight());
        check(r, "back to the list: its page closed, its row outlined", d.id.is_empty() && lit == "bench-hosts" && app.global::<crate::SettingsView>().get_section() == settings::nav::CONNECTIONS as i32, lit.to_string());
        app.global::<Actions>().invoke_plugin_details("bench-hosts".into());
        views::settings_section(st, settings::nav::LIBRARY);
        check(r, "another section shown: its page closed", app.global::<Plugins>().get_detail().id.is_empty(), String::new());
        app.global::<Actions>().invoke_plugin_allow("bench-hosts".into(), false);
    });

    // ---- a page of settings ------------------------------------------------------------------
    // bench-options draws its page of settings when told it is open, and keeps what it is told.
    step!(500, |st, app, _r| {
        let reply = r#"{"actions": [{"type": "show_page", "page": "options", "children": [{"kind": "switch", "id": "tidy", "label": "Tidy", "on": true}]}]}"#;
        install(&st.paths.plugins(), "bench-options", "\n[[pages]]\nid = \"options\"\ntitle = \"Options\"\nsettings = true", &answering(b'p', b'a', reply));
        crate::plugins::install(st);
        views::settings_section(st, settings::nav::CONNECTIONS);
        app.global::<Actions>().invoke_plugin_details("bench-options".into());
    });
    step!(600, |st, app, r| {
        let d = app.global::<Plugins>().get_detail();
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-options.json")).unwrap_or_default();
        check(r, "off, its own page has no page of settings, and nothing is told", d.id == "bench-options" && !d.allowed && !d.settings && told.is_empty(), told);
        app.global::<Actions>().invoke_plugin_allow("bench-options".into(), true);
    });
    step!(1500, |st, app, r| {
        let (d, blocks) = (app.global::<Plugins>().get_detail(), app.global::<Plugins>().get_blocks());
        let drawn: Vec<_> = blocks.iter().map(|b| (b.kind, b.text.to_string(), b.on)).collect();
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-options.json")).unwrap_or_default();
        check(r, "turned on from its own page: its page of settings drawn there as it showed it, told it is open", d.allowed && d.settings && drawn == [(5, "Tidy".to_string(), true)] && told.contains(r#""pag":"#) && told.contains(r#"\"page\":\"options\""#), format!("{drawn:?} {told}"));
        let entries = crate::plugins::pages::sidebar_entries(app);
        check(r, "and no entry in the sidebar for it", entries.iter().all(|(g, ..)| g != "plugin:bench-options"), String::new());
        snapshot(app, "plugins-07-settings");
        app.global::<Actions>().invoke_plugin_toggled("tidy".into(), false);
    });
    step!(600, |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-options.json")).unwrap_or_default();
        let on = app.global::<Plugins>().get_blocks().iter().find(|b| b.id == "tidy").map(|b| b.on);
        check(r, "its switch turned there: off at once, and told so with its page", on == Some(false) && told.contains(r#"\"page\":\"options\",\"id\":\"tidy\",\"on\":false"#), told);
        app.global::<Actions>().invoke_plugin_allow("bench-options".into(), false);
    });
    step!(800, |_st, app, r| {
        let d = app.global::<Plugins>().get_detail();
        check(r, "turned off there: its page stays open, in Settings, without its page of settings", app.global::<Nav>().get_page() == Page::Settings && d.id == "bench-options" && !d.settings && app.global::<Plugins>().get_blocks().row_count() == 0, String::new());
        app.global::<Actions>().invoke_plugin_details("".into());
    });

    // ---- the queue -----------------------------------------------------------------------------
    // bench-queue may see the queue, and keeps what it is told as the others do.
    step!(500, |st, app, _r| {
        crate::playback::stop(st);
        st.queue.borrow_mut().replace(queue_tracks(st, 3), 0);
        crate::playback::refresh_queue(st);
        install(&st.paths.plugins(), "bench-queue", "queue = true", &answering(b'z', b'z', ""));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-queue".into(), true);
    });
    step!(1200, |st, _app, r| {
        let (told, n) = (queue_told(st), st.queue.borrow().replaced());
        check(r, "allowed the queue: told as it starts which queue, how much is left and what is current", told.contains(&format!(r#"\"queue\":{n},\"ahead\":2,\"repeat\":false"#)) && told.contains("library_id"), told);
        crate::playback::queue_remove_many(st, &[2]);
        crate::playback::cycle_repeat(st);
    });
    step!(800, |st, _app, r| {
        let (told, n) = (queue_told(st), st.queue.borrow().replaced());
        check(r, "a track ahead removed and Repeat turned on: told, the same queue", told.contains(&format!(r#"\"queue\":{n},\"ahead\":1,\"repeat\":true"#)), told);
        for _ in 0..2 {
            crate::playback::cycle_repeat(st);
        }
        crate::playback::queue_clear(st);
    });
    step!(800, |st, app, r| {
        let (told, n) = (queue_told(st), st.queue.borrow().replaced());
        check(r, "cleared, but for the track it is on: told it is another queue, nothing ahead", n > 0 && told.contains(&format!(r#"\"queue\":{n},\"ahead\":0,\"repeat\":false,\"current\":{{"#)), told);
        app.global::<Actions>().invoke_plugin_allow("bench-queue".into(), false);
    });

    // ---- adding to the queue -------------------------------------------------------------------
    // bench-adds answers each `queue_changed` with a `queue_add` for the queue below
    // (`topping_up`): two songs the library has (given server IDs here) and one it has not.
    let ids: Rc<RefCell<Vec<i64>>> = Rc::default();
    let i = ids.clone();
    step!(500, move |st, app, _r| {
        crate::playback::stop(st);
        let tracks = queue_tracks(st, 4);
        for (n, t) in tracks.iter().enumerate().skip(2) {
            let _ = st.db.execute("UPDATE tracks SET remote_id = ?1 WHERE id = ?2", (format!("bench-q{n}"), t.id));
        }
        *i.borrow_mut() = tracks.iter().map(|t| t.id).collect();
        st.queue.borrow_mut().replace(tracks[..2].to_vec(), 0);
        crate::playback::refresh_queue(st);
        let n = st.queue.borrow().replaced();
        let reply = format!(r#"{{"actions": [{{"type": "queue_add", "queue": {n}, "remote_ids": ["bench-q2", "bench-q3", "bench-gone"]}}]}}"#);
        install(&st.paths.plugins(), "bench-adds", "queue = true", &topping_up(&reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-adds".into(), true);
    });
    let i = ids.clone();
    step!(1500, move |st, app, r| {
        let now: Vec<i64> = st.queue.borrow().items().iter().map(|t| t.track.id).collect();
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-adds.json")).unwrap_or_default();
        let stopped = !app.global::<crate::Player>().get_playing() && st.queue.borrow().current_index() == Some(0);
        check(r, "a stopped queue topped up: the songs the library has at its end, the one it lacks named, nothing started", now == *i.borrow() && stopped && told.contains(r#"\"added\":2,\"missing\":[\"bench-gone\"]"#), format!("{now:?} {told}"));
        check(r, "one add a second at most: the next, at once, refused", told.contains("at most one a second"), String::new());
        check(r, "told which songs are ahead: the server's IDs of those that have one, in order", told.contains(r#"\"upcoming\":[\"bench-q2\",\"bench-q3\"]"#), told.clone());
        // Replaced (the track on kept): its next add is for the queue it was told before.
        crate::playback::queue_clear(st);
    });
    step!(1500, |st, _app, r| {
        let len = st.queue.borrow().items().len();
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-adds.json")).unwrap_or_default();
        check(r, "the queue replaced while an add was coming: refused, nothing added", len == 1 && told.contains("the queue was replaced since"), format!("{len} {told}"));
    });
    // bench-plays answers a press on its page with a `queue_play` of two songs the library has
    // and one it has not.
    step!(500, |st, app, _r| {
        app.global::<Actions>().invoke_plugin_allow("bench-adds".into(), false);
        let reply = r#"{"actions": [{"type": "queue_play", "remote_ids": ["bench-q3", "bench-q2", "bench-gone"]}]}"#;
        install(&st.paths.plugins(), "bench-plays", "queue = true\n\n[[pages]]\nid = \"mix\"\ntitle = \"Mix\"\nicon = \"albums\"", &answering(b'p', b'r', reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-plays".into(), true);
    });
    step!(600, |_st, app, _r| app.global::<Actions>().invoke_plugin_page_open("plugin:bench-plays/mix".into()));
    let was: Rc<Cell<u64>> = Rc::default();
    let w = was.clone();
    step!(600, move |st, app, _r| {
        w.set(st.queue.borrow().replaced());
        app.global::<Actions>().invoke_plugin_pressed("play".into());
    });
    let (i, w) = (ids.clone(), was.clone());
    step!(2500, move |st, app, r| {
        let q = st.queue.borrow();
        let now: Vec<i64> = q.items().iter().map(|t| t.track.id).collect();
        let want = i.borrow().get(2..4).map(|x| vec![x[1], x[0]]).unwrap_or_default();
        let playing = app.global::<crate::Player>().get_playing();
        check(r, "a press answered with songs to play: they replace the queue, the first plays, the one it lacks left out", now == want && q.current_index() == Some(0) && q.replaced() > w.get() && playing, format!("{now:?} {want:?} playing {playing}"));
        drop(q);
        crate::playback::stop(st);
    });
    // bench-menus adds "Start radio" to the menu of a song, and answers it with that song's
    // `queue_play`.
    step!(500, |st, app, _r| {
        app.global::<Actions>().invoke_plugin_allow("bench-plays".into(), false);
        let reply = r#"{"actions": [{"type": "queue_play", "remote_ids": ["bench-q2"]}]}"#;
        install(&st.paths.plugins(), "bench-menus", "queue = true\n\n[[controls]]\nid = \"radio\"\nlabel = \"Start radio\"\nplace = \"song\"", &answering(b'm', b'e', reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-menus".into(), true);
    });
    step!(800, |st, app, r| {
        let hint = row(app, "bench-menus").map(|r| r.1).unwrap_or_default();
        check(r, "one adding to the menu of a song: its row says so", hint.contains("Adds \u{201c}Start radio\u{201d} to the menus of songs."), hint);
        crate::menus::request(st, "queue", "", 0, 0, 100.0, 100.0);
        let labels: Vec<String> = app.global::<crate::MenuStore>().get_items().iter().map(|m| m.label.to_string()).collect();
        let at = labels.iter().position(|l| l == "Start radio");
        check(r, "the menu of a queued song: its entry at the end, under its name", at.is_some_and(|i| i + 1 == labels.len() && i > 0 && labels[i - 1] == "bench-menus"), format!("{labels:?}"));
        if let Some(i) = at {
            crate::menus::activate(st, i as i32, -1);
        }
    });
    let i = ids.clone();
    step!(2500, move |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-menus.json")).unwrap_or_default();
        let now: Vec<i64> = st.queue.borrow().items().iter().map(|t| t.track.id).collect();
        let want = i.borrow().get(2).map(|x| vec![*x]).unwrap_or_default();
        let playing = app.global::<crate::Player>().get_playing();
        check(r, "its entry chosen: told which, with the song, and its answer played", told.contains(r#"\"id\":\"radio\""#) && told.contains(r#"\"remote_id\":\"bench-q3\""#) && now == want && playing, format!("{now:?} {want:?} playing {playing} {told}"));
        crate::playback::stop(st);
    });
    // bench-switch puts a button in the queue panel, and shows it on when pressed.
    step!(500, |st, app, _r| {
        let reply = r#"{"actions": [{"type": "set_control", "id": "keep", "on": true}]}"#;
        install(&st.paths.plugins(), "bench-switch", "[[controls]]\nid = \"keep\"\nlabel = \"Keep going\"\nplace = \"queue\"\nicon = \"radio\"", &answering(b'p', b'r', reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-switch".into(), true);
    });
    let model: Rc<RefCell<Option<slint::ModelRc<crate::PluginControl>>>> = Rc::default();
    let m = model.clone();
    step!(800, move |_st, app, r| {
        let b: Vec<_> = app.global::<Plugins>().get_queue_buttons().iter().collect();
        *m.borrow_mut() = Some(app.global::<Plugins>().get_queue_buttons());
        let hint = row(app, "bench-switch").map(|r| r.1).unwrap_or_default();
        let radio = app.global::<crate::Icons>().get_radio();
        check(r, "one with a button in the queue panel: shown, named by its plugin, off, its row says so", b.len() == 1 && b[0].tip == "bench-switch: Keep going" && b[0].glyph == radio && !b[0].on && hint.contains("Adds the button \u{201c}Keep going\u{201d} to the queue."), format!("{} {hint}", b.len()));
        app.global::<Nav>().set_queue_open(true);
        app.global::<Actions>().invoke_plugin_control_pressed("bench-switch".into(), "$queue".into(), "keep".into());
    });
    step!(1000, move |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-switch.json")).unwrap_or_default();
        let on = app.global::<Plugins>().get_queue_buttons().row_data(0).is_some_and(|b| b.on && b.switch);
        check(r, "its button pressed: told so, as the queue's, and shown on as it answered, a switch to a screen reader", told.contains(r#"\"page\":\"$queue\",\"id\":\"keep\""#) && on, told);
        // Changed in place, so a button pressed with the keyboard keeps it.
        let same = model.borrow().as_ref() == Some(&app.global::<Plugins>().get_queue_buttons());
        check(r, "shown on in place: the same buttons, not new ones", same, String::new());
        snapshot(app, "plugins-08-queue-button");
        app.global::<Nav>().set_queue_open(false);
        app.global::<Actions>().invoke_plugin_allow("bench-switch".into(), false);
    });
    step!(600, |_st, app, r| check(r, "turned off: its button gone", app.global::<Plugins>().get_queue_buttons().row_count() == 0, String::new()));
    // bench-bar puts a button on the player bar.
    step!(500, |st, app, _r| {
        install(&st.paths.plugins(), "bench-bar", "[[controls]]\nid = \"radio\"\nlabel = \"Radio\"\nplace = \"player\"\nicon = \"radio\"", &answering(b'z', b'z', ""));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-bar".into(), true);
    });
    step!(800, |_st, app, r| {
        let b: Vec<_> = app.global::<Plugins>().get_player_buttons().iter().collect();
        let hint = row(app, "bench-bar").map(|r| r.1).unwrap_or_default();
        check(r, "one with a button on the player bar: shown, named by its plugin, its row says so", b.len() == 1 && b[0].tip == "bench-bar: Radio" && hint.contains("Adds the button \u{201c}Radio\u{201d} to the player bar."), format!("{} {hint}", b.len()));
        snapshot(app, "plugins-09-player-button");
        app.global::<Actions>().invoke_plugin_control_pressed("bench-bar".into(), "$player".into(), "radio".into());
    });
    step!(800, |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-bar.json")).unwrap_or_default();
        check(r, "its button pressed: told so, as the player bar's", told.contains(r#"\"page\":\"$player\",\"id\":\"radio\""#), told);
        app.global::<Actions>().invoke_plugin_allow("bench-bar".into(), false);
    });
    step!(600, |_st, app, r| check(r, "turned off: the bar's button gone", app.global::<Plugins>().get_player_buttons().row_count() == 0, String::new()));
    // bench-lists adds entries to the menus of albums and playlists, and answers one with a
    // `queue_play`.
    let (album, list): (Rc<Cell<i64>>, Rc<Cell<i64>>) = Default::default();
    let was = Rc::new(Cell::new(Page::Home));
    let (i, al, pl) = (ids.clone(), album.clone(), list.clone());
    step!(500, move |st, app, r| {
        // Before any plugin adds to them, an artist's tile has no menu, as ever.
        app.global::<crate::MenuStore>().set_open(false);
        crate::menus::request(st, "artist", "", 0, 0, 400.0, 300.0);
        check(r, "no plugin adding to the menus of artists: an artist's tile opens none", !app.global::<crate::MenuStore>().get_open(), String::new());
        let reply = r#"{"actions": [{"type": "queue_play", "remote_ids": ["bench-q2"]}]}"#;
        let controls = "queue = true\n\n[[controls]]\nid = \"al\"\nlabel = \"Album radio\"\nplace = \"album\"\n\n[[controls]]\nid = \"pl\"\nlabel = \"Playlist radio\"\nplace = \"playlist\"\n\n[[controls]]\nid = \"ar\"\nlabel = \"Artist radio\"\nplace = \"artist\"";
        install(&st.paths.plugins(), "bench-lists", controls, &answering(b's', b'o', reply));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-lists".into(), true);
        let ids = i.borrow();
        let (Some(&q3), Some(&q2)) = (ids.get(3), ids.get(2)) else { return };
        al.set(st.db.query_row("SELECT album_id FROM tracks WHERE id = ?1", [q3], |r| r.get(0)).unwrap_or(0));
        let _ = st.db.execute("UPDATE albums SET remote_id = 'bench-al' WHERE id = ?1", [al.get()]);
        pl.set(library::query::create_playlist_with(&st.db, "Bench mix", &[q3, q2]).unwrap_or(0));
    });
    let al = album.clone();
    step!(800, move |st, app, r| {
        let hint = row(app, "bench-lists").map(|r| r.1).unwrap_or_default();
        check(r, "one adding to the menus of albums, artists and playlists: its row says so", hint.contains("Adds \u{201c}Album radio\u{201d} to the menus of albums.") && hint.contains("Adds \u{201c}Artist radio\u{201d} to the menus of artists.") && hint.contains("Adds \u{201c}Playlist radio\u{201d} to the menus of playlists."), hint);
        crate::menus::request(st, "album", "", 0, al.get() as i32, 400.0, 300.0);
        let labels: Vec<String> = app.global::<crate::MenuStore>().get_items().iter().map(|m| m.label.to_string()).collect();
        let at = labels.iter().position(|l| l == "Album radio");
        check(r, "the menu of an album: its entry at the end, under its name", at.is_some_and(|i| i + 1 == labels.len() && labels[i - 1] == "bench-lists") && !labels.contains(&"Playlist radio".to_string()), format!("{labels:?}"));
        if let Some(i) = at {
            crate::menus::activate(st, i as i32, -1);
        }
    });
    let (i, pl) = (ids.clone(), list.clone());
    step!(2500, move |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-lists.json")).unwrap_or_default();
        let now: Vec<i64> = st.queue.borrow().items().iter().map(|t| t.track.id).collect();
        let want = i.borrow().get(2).map(|x| vec![*x]).unwrap_or_default();
        let playing = app.global::<crate::Player>().get_playing();
        check(r, "its album entry chosen: told the album, with the server's ID, and its songs; its answer played", told.contains(r#"\"place\":\"album\""#) && told.contains(r#"\"remote_id\":\"bench-al\""#) && told.contains(r#"\"remote_id\":\"bench-q3\""#) && now == want && playing, format!("{now:?} {want:?} playing {playing} {told}"));
        crate::playback::stop(st);
        crate::menus::request(st, "playlist", "", 0, pl.get() as i32, 400.0, 300.0);
        let labels: Vec<String> = app.global::<crate::MenuStore>().get_items().iter().map(|m| m.label.to_string()).collect();
        if let Some(i) = labels.iter().position(|l| l == "Playlist radio") {
            crate::menus::activate(st, i as i32, -1);
        }
    });
    let (al, pl, w) = (album.clone(), list.clone(), was.clone());
    step!(1500, move |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-lists.json")).unwrap_or_default();
        // In what it was told last, not the queue it was told of before.
        let son = told.split(r#""son":"#).nth(1).unwrap_or_default();
        let order = son.find("bench-q3").zip(son.find("bench-q2")).is_some_and(|(a, b)| a < b);
        check(r, "its playlist entry chosen: told the playlist by name, and its songs in order", told.contains(r#"\"place\":\"playlist\",\"name\":\"Bench mix\""#) && order, told);
        crate::playback::stop(st);
        let _ = library::query::delete_playlist(&st.db, pl.get());
        let _ = st.db.execute("UPDATE albums SET remote_id = NULL WHERE id = ?1", [al.get()]);
        w.set(app.global::<Nav>().get_page());
        views::go(st, Page::Artists);
    });
    step!(800, |st, app, r| {
        crate::menus::request(st, "artist", "", 0, 0, 400.0, 300.0);
        let labels: Vec<String> = app.global::<crate::MenuStore>().get_items().iter().map(|m| m.label.to_string()).collect();
        check(r, "the menu of an artist's tile: only its entry, under its name", labels == ["bench-lists", "Artist radio"], format!("{labels:?}"));
        snapshot(app, "plugins-10-artist-menu");
        crate::menus::activate(st, 1, -1);
    });
    let w = was.clone();
    step!(1500, move |st, app, r| {
        let told = std::fs::read_to_string(st.paths.plugin_data().join("bench-lists.json")).unwrap_or_default();
        let name = crate::views::artist_at(0).and_then(|k| library::query::find_artist(&st.db, &k).ok().flatten()).map(|a| a.name).unwrap_or_default();
        let want = format!(r#"\"place\":\"artist\",\"name\":{}"#, serde_json::to_string(&name).unwrap_or_default().replace('"', "\\\""));
        check(r, "its artist entry chosen: told the artist by name, and its songs", !name.is_empty() && told.contains(&want) && told.contains(r#"\"tracks\":[{"#), format!("{want} {told}"));
        crate::playback::stop(st);
        app.global::<Actions>().invoke_plugin_allow("bench-lists".into(), false);
        views::go(st, w.get());
    });
    let i = ids.clone();
    step!(500, move |st, app, _r| {
        app.global::<Actions>().invoke_plugin_allow("bench-menus".into(), false);
        for id in i.borrow().iter() {
            let _ = st.db.execute("UPDATE tracks SET remote_id = NULL WHERE id = ?1", [id]);
        }
    });

    // ---- an update -----------------------------------------------------------------------------
    // bench-updating 1.0 names where its updates are published: a stand-in for GitHub whose
    // latest release, 1.1.0, asks to be told what plays.
    let releases_asked: Asked = Rc::default();
    let forged = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (a, f) = (releases_asked.clone(), forged.clone());
    step!(500, move |st, app, r| {
        let (root, paths) = releases(f);
        crate::updates::set_bench_api(Some(root));
        *a.borrow_mut() = Some(paths.clone());
        st.settings.borrow_mut().plugin_update_check = false;
        install(&st.paths.plugins(), "bench-updating", &format!("\n[update]\nrepository = \"bench/updating\"\nkey = \"{UPDATE_KEY}\""), &answering(b'z', b'z', ""));
        // One never turned on, whose releases are not asked for either.
        install(&st.paths.plugins(), "bench-idle", &format!("\n[update]\nrepository = \"bench/idle\"\nkey = \"{UPDATE_KEY}\""), &answering(b'z', b'z', ""));
        crate::plugins::install(st);
        app.global::<Actions>().invoke_plugin_allow("bench-updating".into(), true);
        crate::plugins::update::check_if_due(st);
        let seen = paths.lock().unwrap().clone();
        check(r, "with Check for plugin updates off, its releases are not asked for", !seen.iter().any(|p| p.contains("bench/updating")), format!("{seen:?}"));
        paths.lock().unwrap().clear();
        app.global::<Actions>().invoke_plugins_check_updates(true);
    });
    let a = releases_asked.clone();
    step!(1500, move |st, app, r| {
        let up = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-updating").map(|p| (p.update.to_string(), p.updating));
        let paths = a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        check(r, "turned on: its latest release asked for at once, 1.1.0 offered on its row; none for a plugin never turned on", up == Some(("1.1.0".into(), false)) && paths == ["/repos/bench/updating/releases/latest"] && st.settings.borrow().plugin_update_checked_at > 0, format!("{up:?} {paths:?}"));
        let _ = std::fs::remove_dir_all(st.paths.plugins().join("bench-idle"));
        crate::plugins::install(st);
        views::go(st, Page::Settings);
        views::settings_jump(st, settings::nav::CONNECTIONS, "Check for plugin updates");
    });
    // Once its outline is gone, down to the plugins.
    step!(2600, |_st, app, _r| app.global::<Nav>().set_page_scroll(-1200.0));
    let f = forged.clone();
    step!(600, move |_st, app, _r| {
        snapshot(app, "plugins-08-update");
        f.store(true, std::sync::atomic::Ordering::SeqCst);
        app.global::<Actions>().invoke_plugin_update("bench-updating".into());
    });
    let f = forged.clone();
    step!(1500, move |st, app, r| {
        let dir = st.paths.plugins();
        let toml = std::fs::read_to_string(dir.join("bench-updating/plugin.toml")).unwrap_or_default();
        let up = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-updating").map(|p| (p.update.to_string(), p.updating));
        let flash = app.global::<Nav>().get_flash().to_string();
        check(r, "a module not signed with its key: not taken, the plugin as it was, still offered", toml.contains("version = \"1.0\"") && up == Some(("1.1.0".into(), false)) && !dir.join(".bench-updating.update").exists() && flash.contains("not updated"), format!("{up:?} {flash}"));
        f.store(false, std::sync::atomic::Ordering::SeqCst);
        app.global::<Actions>().invoke_plugin_update("bench-updating".into());
    });
    let a = releases_asked.clone();
    step!(1500, move |st, app, r| {
        let dir = st.paths.plugins();
        let toml = std::fs::read(dir.join("bench-updating/plugin.toml")).unwrap_or_default();
        let wasm = std::fs::read(dir.join("bench-updating/plugin.wasm")).unwrap_or_default();
        check(r, "signed with its key: put in its place, nothing left beside it", toml == UPDATE_FILES[0].1 && wasm == UPDATE_FILES[2].1 && !dir.join(".bench-updating.update").exists() && !dir.join(".bench-updating.old").exists(), String::new());
        let p = app.global::<Plugins>().get_list().iter().find(|p| p.id == "bench-updating");
        let flash = app.global::<Nav>().get_flash().to_string();
        check(r, "its row: 1.1.0, no longer offered; asking for more, off and marked", p.as_ref().is_some_and(|p| p.update.is_empty() && p.more.starts_with("1.1.0") && !p.allowed && p.hint.contains("more than you allowed")) && flash.contains("updated to 1.1.0"), format!("{p:?} {flash}"));
        let paths = a.borrow().as_ref().map(|p| p.lock().unwrap().clone()).unwrap_or_default();
        check(r, "only its release's files asked for besides", paths.iter().skip(1).all(|p| p.starts_with("/bench/updating/releases/download/v1.1.0/plugin.")), format!("{paths:?}"));
        app.global::<Actions>().invoke_plugins_check_updates(false);
        crate::updates::set_bench_api(None);
    });

    // ---- updated to ask for more -------------------------------------------------------------------
    step!(500, |st, app, r| {
        install(&st.paths.plugins(), "bench-hello", &HELLO.replace("\"api.example.test\"", "\"api.example.test\", \"$server\""), &module());
        crate::plugins::install(st);
        let hello = row(app, "bench-hello");
        check(r, "asking for more: off, and marked", hello.as_ref().is_some_and(|h| !h.0 && h.1.contains("more than you allowed")), format!("{hello:?}"));
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), true);
    });
    step!(1200, |st, app, r| {
        let grant = st.settings.borrow().plugins.get("bench-hello").cloned();
        check(r, "allowed again, with the server too", grant.as_ref().is_some_and(|g| g.network.iter().any(|n| n == "$server")), format!("{grant:?}"));
        check(r, "started again", app.global::<Nav>().get_flash() == format!("bench-hello: {NOTICE}"), String::new());
        // Off and on again at once: the new worker starts once the last has stopped.
        app.global::<Nav>().set_flash("".into());
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), false);
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), true);
    });
    step!(1500, |st, app, r| {
        let k = kept(st);
        check(r, "turned off and on at once: started again, with what it kept", app.global::<Nav>().get_flash() == format!("bench-hello: {NOTICE}") && row(app, "bench-hello").is_some_and(|h| h.0) && k.contains(r#""pag":"#) && k.contains(r#""sto":"#), k);
        // Turned off with its page on screen: Home in its place.
        app.global::<Actions>().invoke_plugin_page_open("plugin:bench-hello/picks".into());
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), false);
    });

    // ---- turned off ---------------------------------------------------------------------------
    step!(1500, |st, app, r| {
        check(r, "out of settings.json, its switch off", !st.settings.borrow().plugins.contains_key("bench-hello") && row(app, "bench-hello").is_some_and(|h| !h.0), String::new());
        check(r, "its page gone from the sidebar, and from the screen", !sidebar_has(app, "plugin:bench-hello/picks") && app.global::<Nav>().get_page() == Page::Home, format!("{:?}", app.global::<Nav>().get_page()));
        KEPT.with(|k| *k.borrow_mut() = kept(st));
        crate::playback::toggle_play(st);
    });
    step!(1000, |st, _app, r| {
        check(r, "stopped: told nothing more", KEPT.with(|k| *k.borrow() == kept(st)), String::new());
        crate::playback::toggle_play(st);
        let _ = std::fs::remove_dir_all(st.paths.plugins());
        st.settings.borrow_mut().plugins.clear();
        let fails = FAILS.with(Cell::get);
        line(r, if fails == 0 { "ALL OK".into() } else { format!("{fails} FAILED") });
        write_report("plugins", &r.borrow());
        let _ = slint::quit_event_loop();
    });
    run_steps(steps);
}
