//! `MP_BENCH=plugins`: Settings > Connections > Plugins and the plugins it starts, end to end in
//! the real app, with plugins it writes into the plugins folder itself (WAT, made into modules
//! here). Nothing leaves the machine: the one host a plugin is allowed is never asked.
//! `bench-plugins.txt` and `plugins-*.png`:
//!
//! - the list: each plugin with what it asks for, none allowed, nothing running; Find a setting;
//! - one allowed: settings.json keeps what it was allowed; it starts, shows its notice, keeps a
//!   value in `plugin-data`; told what plays, paused and resumed;
//! - one whose module does not load: allowed, marked as stopped with an error;
//! - one updated to ask for more: not started, marked, until allowed again;
//! - turned off: out of settings.json, stopped, told nothing more.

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
}

const NOTICE: &str = "Hello from a bench plugin";

/// Keeps each event under the first two letters of its type (`tr` for track_started, `pa` for
/// paused), by storage_set; on `started`, a notice.
fn module() -> Vec<u8> {
    let reply = format!(r#"{{"actions": [{{"type": "notify", "text": "{NOTICE}"}}]}}"#);
    let wat = format!(r#"(module
  (import "marquee" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 2)
  (data (i32.const 1024) "{}")
  (func (export "mp_alloc") (param i32) (result i32) (i32.const 4096))
  (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
    (drop (call $set (i32.add (local.get $ptr) (i32.const 9)) (i32.const 2) (local.get $ptr) (local.get $len)))
    (if (i32.ne (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const 115))
      (then (return (i64.const 0))))
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {}))))"#, reply.replace('"', "\\22"), reply.len());
    wat::parse_str(wat).expect("the bench plugin's WAT")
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

pub fn run() {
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
        install(&dir, "bench-hello", "network = [\"api.example.test\"]\nlistening = true", &module());
        install(&dir, "bench-broken", "", b"\0asm not a module");
        st.settings.borrow_mut().plugins.clear();
        crate::plugins::install(st);
        let list = rows(app);
        line(r, format!("[start] {list:?}"));
        check(r, "both listed, by ID, none allowed", list.iter().map(|r| (r.0.as_str(), r.1)).eq([("bench-broken", false), ("bench-hello", false)]), String::new());
        let more = row(app, "bench-hello").map(|r| r.2).unwrap_or_default();
        check(r, "what it asks for is shown: the host and listening", more.contains("api.example.test") && more.contains("what you play"), more);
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
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), true);
    });

    // ---- one allowed -------------------------------------------------------------------------
    step!(1500, |st, app, r| {
        let grant = st.settings.borrow().plugins.get("bench-hello").cloned();
        check(r, "settings keep what it was allowed", grant.as_ref().is_some_and(|g| g.network == ["api.example.test"] && g.listening), format!("{grant:?}"));
        check(r, "its switch is on", row(app, "bench-hello").is_some_and(|r| r.0), String::new());
        let flash = app.global::<Nav>().get_flash().to_string();
        check(r, "it started and its notice is shown", flash == NOTICE, flash);
        let k = kept(st);
        check(r, "what it keeps is in plugin-data/bench-hello.json", k.contains(r#""st":"#), k);
        snapshot(app, "plugins-02-allowed");
        let albums = library::query::all_albums(&st.db, library::query::AlbumSort::Artist, false).unwrap_or_default();
        let tracks = albums.first().map(|a| library::query::album_tracks(&st.db, a.id).unwrap_or_default()).unwrap_or_default();
        line(r, format!("[play] {:?}", tracks.first().map(|t| t.title.clone())));
        crate::playback::play_tracks(st, tracks, 0);
    });
    // The first play opens the output device first: a second or two.
    step!(3500, |st, _app, r| {
        let k = kept(st);
        check(r, "told what plays", k.contains(r#""tr":"#) && k.contains("library_id"), k);
        crate::playback::toggle_play(st);
    });
    step!(1500, |st, _app, r| {
        let k = kept(st);
        check(r, "told it paused", k.contains(r#""pa":"#), k);
        crate::playback::toggle_play(st);
    });
    step!(1500, |st, app, r| {
        let k = kept(st);
        check(r, "told it resumed", k.contains(r#""re":"#), k);
        app.global::<Actions>().invoke_plugin_allow("bench-broken".into(), true);
    });

    // ---- a module that does not load ---------------------------------------------------------------
    step!(1500, |_st, app, r| {
        let broken = row(app, "bench-broken");
        check(r, "allowed, and marked as stopped with an error", broken.as_ref().is_some_and(|b| b.0 && b.1.contains("error")), format!("{broken:?}"));
        snapshot(app, "plugins-03-failed");
    });

    // ---- updated to ask for more -------------------------------------------------------------------
    step!(500, |st, app, r| {
        install(&st.paths.plugins(), "bench-hello", "network = [\"api.example.test\", \"$server\"]\nlistening = true", &module());
        crate::plugins::install(st);
        let hello = row(app, "bench-hello");
        check(r, "asking for more: off, and marked", hello.as_ref().is_some_and(|h| !h.0 && h.1.contains("more than you allowed")), format!("{hello:?}"));
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), true);
    });
    step!(1200, |st, app, r| {
        let grant = st.settings.borrow().plugins.get("bench-hello").cloned();
        check(r, "allowed again, with the server too", grant.as_ref().is_some_and(|g| g.network.iter().any(|n| n == "$server")), format!("{grant:?}"));
        check(r, "started again", app.global::<Nav>().get_flash() == NOTICE, String::new());
        app.global::<Actions>().invoke_plugin_allow("bench-hello".into(), false);
    });

    // ---- turned off ---------------------------------------------------------------------------
    step!(1500, |st, app, r| {
        check(r, "out of settings.json, its switch off", !st.settings.borrow().plugins.contains_key("bench-hello") && row(app, "bench-hello").is_some_and(|h| !h.0), String::new());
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
