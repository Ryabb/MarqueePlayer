//! Marquee Player: local-first, artwork-forward music player.
//!
//! `main` builds the window and the state, then `wire` attaches every UI callback.
//! Pages are filled by `views`, playback is driven by `playback`, scans by `scanning`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod activity;
mod autoscroll;
mod cjk_fonts;
// The scripted bench and measurement harness (`MP_BENCH`), only with the `bench` feature.
#[cfg(feature = "bench")]
mod bench;
mod connections;
mod covers;
mod crash;
mod crossfade;
mod dates;
mod deletion;
mod dnd;
mod edition;
mod eq;
mod explorer;
mod keys;
mod language;
mod logging;
mod lyrics;
mod media;
mod menus;
mod metadata;
mod nav;
mod opener;
mod output;
mod paths;
mod mini;
mod placement;
mod platform;
mod playback;
mod playlists;
mod plugins;
mod queue;
mod radio;
mod rows;
mod scanning;
mod search;
mod selected;
mod selection;
mod server;
mod session;
mod settings;
mod sidebar;
mod sound;
mod state;
mod stats;
mod theme;
mod ticker;
mod tray;
mod updates;
mod views;
mod visualizer;
mod wakes;
mod zoom;

// `tr!` and `tr_noop!` (crates/i18n), everywhere in the app.
#[macro_use]
extern crate marquee_i18n;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use library::{ArtCache, ShelfQuery, query};
use player_core::Player as Engine;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};

use crate::covers::AlbumModel;
use crate::rows::{QueueModel, TrackModel};
use crate::settings::{CloseAction, GainSetting, ShelfConfig, Settings, TrayClick};
use crate::state::{Lists, Models, State};

// The generated UI (ui/*.slint), compiled in its own crate so that it can be optimized for
// size (see crates/ui); its types are used here as `crate::AppWindow` and so on.
use marquee_ui::*;

fn main() {
    // A panic on this thread unwinds out of the event loop to here, where its message (kept by
    // the hook, `crash`) is shown: not from inside the hook, whose message box would run a
    // modal loop in the middle of a window callback.
    if std::panic::catch_unwind(run).is_err() {
        let message = crash::pending().unwrap_or_else(|| crash::message(&tr!("Marquee Player ran into an internal error while starting.")));
        crash::show(&message);
        crash::die(101);
    }
}

fn run() {
    // `--version`: the name and version, and nothing else (no window, no files). The AppImage's
    // launcher runs it to see that the system's libraries load before starting the app.
    if std::env::args_os().nth(1).is_some_and(|a| a == "--version") {
        println!("{} {}", about::NAME, about::VERSION);
        return;
    }
    let paths = paths::Paths::resolve();
    // The portable edition keeps everything beside itself or nowhere: a folder it cannot
    // write to is said, not swapped for the profile (`edition`).
    // Every other edition too: a data folder it cannot write to (permissions, a full or
    // read-only disk) is said at start, rather than settings and plays quietly not being kept.
    let unwritable = edition::check_writable(&paths).err();
    if unwritable.is_none() {
        paths.ensure();
    }
    // To stderr until this is known to be the instance that runs: a second launch must not
    // rewrite the log of the one it hands over to.
    logging::init();
    if let Some(e) = unwritable {
        // In the system's language (or the benches', MP_LANG): the settings, which may name
        // another, are not read from a folder that is not as it should be.
        language::init(&std::env::var("MP_LANG").unwrap_or_default());
        let message = match edition::get().portable() {
            Some(p) if !paths::Paths::overridden() => edition::not_writable_message(p, &e),
            _ => tr!(
                "Marquee Player cannot write to the folder where it keeps your library and settings:\n{}\n\n\
                 Check that the folder is not read-only and that you may change it (and that the disk is not full), then start Marquee Player again.",
                e
            ),
        };
        log::error!("{message}");
        crash::show(&message);
        std::process::exit(1);
    }

    // Audio files, playlist files or folders on the command line (an "Open with", a drop on
    // the exe).
    let open_args = opener::args();
    // One instance per data folder: a second launch brings the first one's window back,
    // and hands it the files it was given.
    match platform::instance::acquire(&paths.config, &open_args) {
        platform::instance::Instance::First(guard) => {
            INSTANCE.with(|i| *i.borrow_mut() = Some(guard));
            logging::open_file(&paths.log());
            crash::install(paths.log());
            log::info!("{} {} ({}) on {}", about::NAME, about::VERSION, edition::get().short(), about::os_version());
            log::info!("config {}, data {}, cache {}, log {}", paths.config.display(), paths.data.display(), paths.cache.display(), paths.state.display());
            wakes::start();
        }
        platform::instance::Instance::Second { signalled } => {
            log::info!(
                "already running on {}; {}",
                paths.config.display(),
                if signalled { "asked it to show its window" } else { "could not reach its window" }
            );
            return;
        }
    }
    platform::devwindow::init();
    // A tag edit a crash or power cut interrupted: finished or undone (its own records only;
    // only the first instance, which no other instance can be saving beside).
    metadata::tagedit::recover_at_start(&paths.edits());

    let (mut settings, settings_problems, settings_replaceable) = Settings::load_with_problems(&paths.settings());
    // First run convenience for testing: MP_MUSIC adds a library folder.
    if let Some(dir) = std::env::var_os("MP_MUSIC") {
        let dir = PathBuf::from(dir);
        if !settings.folders.contains(&dir) {
            settings.folders.push(dir);
        }
    }
    if let Some(v) = std::env::var("MP_VOLUME").ok().and_then(|v| v.parse().ok()) {
        settings.volume = v;
    }
    // The benches' language (MP_LANG=pseudo, fr, ...; docs/testing.md), as if chosen.
    if let Ok(v) = std::env::var("MP_LANG") {
        settings.language = v;
    }
    language::init(&settings.language);
    let (keymap, problems) = keys::map::Keymap::from_overrides(&settings.shortcuts);
    for p in problems {
        log::warn!("settings.json shortcuts: {p}; ignored");
    }

    let mut db = match open_database(&paths.database()) {
        Some(c) => c,
        None => std::process::exit(1),
    };
    // Portable: library folders on its drive follow the drive to a new letter.
    if edition::follow_drive(&mut settings, &mut db) && settings_replaceable {
        settings.save(&paths.settings());
    }
    let art = ArtCache::new(paths.art());
    covers::init(art.clone());

    let glass = select_renderer();
    let app = AppWindow::new().unwrap_or_else(|e| {
        crash::fatal_at_start(&tr!(
            "Marquee Player could not open its window ({}).\n\nThis is usually the graphics driver: updating it, or restarting the computer, often helps. The details are in the log:\n{}",
            e,
            paths.log().display()
        ))
    });
    language::apply_to_window(&app, &settings.language);
    app.global::<Theme>().set_glass_supported(glass);
    app.global::<Theme>().set_reduced_motion(visualizer::reduced());
    // Linux: no decorations from the system (Slint asks again for them whenever the window's
    // properties change, unless the window says `no-frame`).
    app.global::<Chrome>().set_frameless(cfg!(target_os = "linux"));
    set_platform_words(&app);
    app.set_app_icon(tray::icon::app_icon(64));
    let (themes, theme_watch) = theme::install(&app, &paths, &settings);

    // What the desktop's mixer shows beside the stream (Linux: PipeWire's application name
    // and icon).
    player_core::output::set_identity(about::NAME, platform::APP_ID);
    let (engine, events) = Engine::new();
    // Engine events are handled as they come, whatever the tick rate (ticker.rs).
    let events = ticker::forward(events);
    engine.set_volume(if settings.muted { 0.0 } else { settings.volume });
    engine.set_gain_config(settings.gain_config());
    engine.set_output(output::config(&settings));
    // The shared equalizer setting until the device is known (eq::install picks its own).
    engine.set_eq(&eq::params(&settings.equalizer.all));

    let queue = Rc::new(RefCell::default());
    let st = Rc::new(State {
        app: app.as_weak(),
        paths: paths.clone(),
        settings: RefCell::new(settings),
        themes: RefCell::new(themes),
        settings_dirty: Cell::new(true),
        settings_delay: Cell::default(),
        settings_held: !settings_replaceable,
        db,
        art,
        player: engine,
        events,
        queue: queue.clone(),
        tokens: RefCell::default(),
        next_token: Cell::new(0),
        requested_next: Cell::new(None),
        listening: RefCell::default(),
        play_failures: Cell::new(0),
        history: RefCell::default(),
        lists: Lists {
            album: TrackModel::new(false),
            artist: TrackModel::new(true),
            search: TrackModel::new(true),
            playlist: TrackModel::new(true),
            tracks: TrackModel::new(true),
            smart: TrackModel::new(true),
            preview: TrackModel::new(true),
        },
        models: Models {
            home: RefCell::default(),
            grid: AlbumModel::new(Vec::new()),
            shelf: AlbumModel::new(Vec::new()),
            artist: RefCell::default(),
            search_albums: AlbumModel::new(Vec::new()),
            artists: AlbumModel::new(Vec::new()),
            groups: AlbumModel::new(Vec::new()),
            queue: QueueModel::new(queue),
        },
        open_album: Cell::new(None),
        open_playlist: Cell::new(None),
        scanning: Cell::new(false),
        rescan_pending: Cell::new(false),
        pending_paths: RefCell::default(),
        pending_forget: RefCell::default(),
        confirm_removal: Cell::new(false),
        resume: Cell::new(None),
        session: RefCell::default(),
        searcher: search::Searcher::new(paths.database()),
        hwnd: Cell::new(0),
        grid_loaded: Cell::new(false),
        grid: RefCell::default(),
        shelf_seeds: RefCell::new(HashMap::new()),
        watch: RefCell::new(None),
        media: RefCell::new(None),
        keymap: RefCell::new(keymap),
    });
    state::install(st.clone());
    check_database_soon(&st.paths.database());
    if let Some(note) = RESTORED.take() {
        state::post(move |st| views::flash_long(st, &note));
    }
    if !settings_problems.is_empty() {
        // Said once the window is up: what was reset, and that the old file is kept.
        let what = settings_problems.join("; ");
        state::post(move |st| {
            let kept = if settings_replaceable { tr!("The old file is kept as settings.json.bad.") } else { tr!("The file is left as it is, and settings changed now are not saved until the app is started again.") };
            views::flash_long(st, &tr!("Settings: {}. {}", what, kept));
        });
    }
    playlists::smart::install(&st);
    // Smart playlists saved with rules about ratings (no longer kept): those rules dropped.
    if let Err(e) = library::query::forget_rating_rules(&st.db) {
        log::warn!("smart playlists: rules about ratings not dropped ({e})");
    }
    connections::scrobble::install(&st);
    connections::listens::install(&st);
    server::install(&st);
    connections::presence::install(&st);
    lyrics::install(&st);
    server::streaming::install_app(&st);
    visualizer::install(&st);
    tray::anim::install();
    about::install(&st);
    updates::install(&st);
    eq::install(&st);
    plugins::install(&st);
    // The installed edition: setup and uninstall can find it and ask it to quit.
    platform::integration::installed_running(edition::get(), || {
        let _ = slint::quit_event_loop();
    });
    // Which device is the default (an equalizer setting may be its own), now and as it
    // changes.
    output::watch_devices();
    output::rescan_devices();

    wire(&app);
    mini::install(&st);
    autoscroll::install(&app);
    keys::edit::refresh(&st);
    views::refresh_player_settings(&st);
    sidebar::refresh(&st);
    output::refresh(&st);
    views::refresh_folders(&st);
    metadata::tagedit::sync_settings(&st);
    views::refresh_all(&st);
    // The queue as it was at exit, paused where it was (nothing plays until asked).
    session::restore(&st);
    // Your radio stations, and a station that was on air (back stopped, the queue under it).
    radio::install(&st);

    // Position, play counting, settings and session saves: as often as needed (ticker.rs).
    ticker::install();

    // Files from the command line play now, after the restored queue is in place (playlist
    // files among them are imported).
    if !open_args.is_empty() {
        opener::open_given(&st, open_args, opener::Mode::Play);
    }

    // Scan on start (incremental: fast when nothing changed), then watch.
    scanning::rescan(&st);
    scanning::restart_watch(&st);
    // The server's catalog a few seconds later (server/mod.rs), when signed in.
    server::start_soon();

    // Tray: closing the window hides it (unless Settings says Quit); music keeps playing;
    // Quit is in the tray menu. A click plays or pauses (`tray/mod.rs`).
    let has_tray = tray::install();
    app.window().on_close_requested(move || {
        let quit = state::with(|st| st.settings.borrow().close_action == CloseAction::Quit).unwrap_or(false);
        // Hiding needs a tray to come back from: where the desktop shows none (GNOME
        // without an extension, a panel without a system tray), closing quits instead.
        if has_tray && !quit && !bench_run() && platform::system::tray_host() {
            CloseRequestResponse::HideWindow
        } else if bench_run() || request_quit() {
            if bench_run() {
                let _ = slint::quit_event_loop();
            }
            CloseRequestResponse::HideWindow
        } else {
            // Unsaved tag edits: the window stays, asking about them.
            CloseRequestResponse::KeepWindowShown
        }
    });

    // Where the system restores a window through the toolkit (Linux), before it is shown.
    let saved = st.settings.borrow().window;
    placement::before_show(&app, saved);
    if let Err(e) = app.show() {
        crash::fatal_at_start(&tr!(
            "Marquee Player could not show its window ({}).\n\nThis is usually the graphics driver: updating it, or restarting the computer, often helps.",
            e
        ));
    }
    // "Start with Windows" starts it in the tray: the window is made (so a second launch
    // and the tray find it) but not shown. Only with a tray to come back from.
    if edition::started_minimized() && has_tray && platform::system::tray_host() && !bench_run() {
        let _ = app.hide();
        log::info!("started in the tray ({})", edition::MINIMIZED_FLAG);
    }
    // The native window exists once the event loop runs. The frame goes first (the
    // title bar should not show for long), media keys a little later.
    {
        // Polled: the window appears a few milliseconds into the event loop.
        let weak = app.as_weak();
        let native = Timer::default();
        native.start(TimerMode::Repeated, Duration::from_millis(5), move || {
            if let Some(app) = weak.upgrade()
                && set_native_icon(&app)
            {
                NATIVE_TIMER.with(|t| t.borrow_mut().take());
            }
        });
        NATIVE_TIMER.with(|t| *t.borrow_mut() = Some(native));
        let weak = app.as_weak();
        Timer::single_shot(Duration::from_millis(200), move || {
            if let Some(app) = weak.upgrade() {
                state::with(|st| media::install(st, &app));
            }
        });
    }
    #[cfg(feature = "bench")]
    bench::install(&app);
    #[cfg(not(feature = "bench"))]
    if let Some(mode) = std::env::var_os("MP_BENCH") {
        log::warn!("MP_BENCH={}: this build has no bench harness (build with --features bench); running normally", mode.to_string_lossy());
    }
    if let Err(e) = slint::run_event_loop_until_quit() {
        log::error!("event loop: {e}");
    }

    session::autosave(&st, true);
    server::timeline::stop();
    // Downloads stop; what they wrote stays for the next start to go on from.
    server::downloads::stop_all(&st);
    server::streaming::shutdown();
    server::downloads::wait(Duration::from_secs(2));
    plugins::stop();
    server::write::wait_for_timeline(Duration::from_secs(1));
    st.settings_dirty.set(true);
    st.flush_settings();
    tray::remove();
    drop(theme_watch);
    drop(st);
    state::drop_state();
    #[cfg(feature = "bench")]
    if let Some(code) = bench::exit_code()
        && code != 0
    {
        std::process::exit(code);
    }
}

/// SQLite's check of the whole library database, off the UI thread at a low priority, once a
/// start. A file damaged inside (its header still reads, so it opened) is not used on: the
/// damage is recorded beside it (`library::db::damaged_marker`), the user is told, and the app
/// closes the normal way; the next start then offers a backup or a new library (`open_database`),
/// the damaged file kept. Writing on into a damaged file can only lose more.
///
/// A healthy library is then copied beside itself on the same thread, once a day while the app
/// runs (`library::backup::routine`; docs/troubleshooting.md, "Backups of the library").
fn check_database_soon(path: &std::path::Path) {
    let path = path.to_path_buf();
    let _ = std::thread::Builder::new().name("mp-dbcheck".into()).spawn(move || {
        library::background_thread();
        let t0 = std::time::Instant::now();
        match library::db::check(&path) {
            Ok(()) => log::info!("library.db checked in {:.0} ms: ok", t0.elapsed().as_secs_f64() * 1000.0),
            // A busy file is not a damaged one (another program reading it): nothing to say.
            Err(found) if found.contains("locked") || found.contains("busy") => log::warn!("library.db could not be checked: {found}"),
            Err(found) => {
                log::error!("library.db is damaged: {found}");
                let _ = std::fs::write(library::db::damaged_marker(&path), &found);
                let text = tr!(
                    "Marquee Player found its library database damaged ({}):\n{}\n\n\
                     It closes now, before anything more is written into it. When you start it again, it offers to restore a backup \
                     or to start with a new library, keeping the damaged file beside it; your music files are not touched.",
                    found,
                    path.display()
                );
                state::post(move |_| {
                    crash::show(&text);
                    let _ = slint::quit_event_loop();
                });
                return;
            }
        }
        // Not in a bench run: a copy of the library would disturb what it measures at start
        // and at idle.
        if bench_run() {
            return;
        }
        loop {
            let t0 = std::time::Instant::now();
            let hours = match library::backup::routine(&path) {
                Ok(Some(copy)) => {
                    log::info!("library.db copied to {} in {:.0} ms", copy.display(), t0.elapsed().as_secs_f64() * 1000.0);
                    1
                }
                Ok(None) => 1,
                Err(e) => {
                    log::warn!("library.db could not be copied for a backup: {e}");
                    24
                }
            };
            std::thread::sleep(Duration::from_secs(hours * 3600));
        }
    });
}

thread_local! {
    /// The library was restored from a backup at this start: said in the pill once the window is up.
    static RESTORED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Open the library database, or say plainly why it cannot be and what to do (None: the app
/// does not start). A damaged one can be set aside for a new library, after asking.
fn open_database(path: &std::path::Path) -> Option<rusqlite::Connection> {
    use library::db::OpenProblem;
    let e = match library::db::open(path) {
        Ok(c) => return Some(c),
        Err(e) => e,
    };
    log::error!("cannot open the library database {}: {e}", path.display());
    let file = path.display();
    let backups = library::db::backups(path);
    let backup_note = match backups.first() {
        Some(b) => tr!("\n\nA copy from before the last update is kept as {}.", b.display()),
        None => String::new(),
    };
    let text = match library::db::problem(&e) {
        OpenProblem::Newer { found } => {
            let what = tr!(
                "This library was last opened by a newer version of Marquee Player (its database is format {}; this version reads up to {}).\n\n\
                 Start the newer version again, or, to go back to this version, see \u{201c}To go back\u{201d} in the README.",
                found,
                library::db::SCHEMA_VERSION
            );
            format!("{what}{backup_note}\n\n{}", tr!("The library: {}", file))
        }
        OpenProblem::Busy => tr!(
            "Another program is using the library database, so Marquee Player cannot open it:\n{}\n\n\
             Close that program (another copy of Marquee Player using the same folder, or a backup or sync tool working on it) and start Marquee Player again.",
            file
        ),
        OpenProblem::ReadOnly(why) => tr!(
            "Marquee Player cannot write to its library database ({}):\n{}\n\n\
             Check that the file and its folder are not read-only and that you may change them, then start Marquee Player again.",
            why,
            file
        ),
        OpenProblem::Full => tr!("The disk holding Marquee Player's library is full:\n{}\n\nMake some room on it and start Marquee Player again.", file),
        OpenProblem::Damaged(why) => return recover_damaged(path, &why),
        OpenProblem::Other(why) => tr!("Marquee Player cannot open its library database ({}):\n{}", why, file),
    };
    crash::show(&text);
    None
}

/// The library database is damaged: ask whether to go back to the newest backup that is whole
/// (`library::backup::restorable`), to start with a new library, or to close and leave everything
/// as it is.
fn recover_damaged(path: &std::path::Path, why: &str) -> Option<rusqlite::Connection> {
    enum Answer {
        Restore,
        New,
        Close,
    }
    let file = path.display();
    let backup = library::backup::restorable(path);
    let date = backup.as_ref().map(|b| metadata::details::date_text(b.made));
    let ask = match &date {
        Some(date) => tr!(
            "The library database is damaged and cannot be read ({}):\n{}\n\n\
             Restore the backup from {}? Plays, favourites and playlists changed since then are lost.\n\n\
             Yes: restore the backup.\n\
             No: start with a new library, where plays, favourites and playlists start afresh.\n\
             Cancel: close Marquee Player and leave everything as it is.\n\n\
             Your music files are not touched, and the damaged file is kept beside the library, renamed.",
            why,
            file,
            date
        ),
        None => tr!(
            "The library database is damaged and cannot be read ({}):\n{}\n\n\
             Start with a new library? Your music files are not touched; the damaged file is kept beside the new one, renamed, \
             and your music folders are read again. Plays, favourites and playlists start afresh.\n\n\
             Choose No to close Marquee Player and leave everything as it is.",
            why,
            file
        ),
    };
    log::error!("{ask}");
    let answer = if bench_run() {
        match std::env::var("MP_BENCH_ANSWER").as_deref() {
            Ok("restore") if backup.is_some() => Answer::Restore,
            Ok("yes") => Answer::New,
            _ => Answer::Close,
        }
    } else {
        let dialog = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Marquee Player").set_description(&ask);
        match (dialog.set_buttons(if backup.is_some() { rfd::MessageButtons::YesNoCancel } else { rfd::MessageButtons::YesNo }).show(), &backup) {
            (rfd::MessageDialogResult::Yes, Some(_)) => Answer::Restore,
            (rfd::MessageDialogResult::Yes, None) | (rfd::MessageDialogResult::No, Some(_)) => Answer::New,
            _ => Answer::Close,
        }
    };
    let opened = match (answer, backup) {
        (Answer::Restore, Some(backup)) => match library::backup::restore(path, &backup) {
            Ok(aside) => {
                log::warn!("the damaged library database is kept as {}; restored {}", aside.display(), backup.file.display());
                RESTORED.set(date.map(|date| tr!("Library restored from the backup of {}", date)));
                library::db::open(path).map_err(|e| tr!("The restored library database could not be opened ({}):\n{}", e, file))
            }
            Err(e) => Err(tr!("The backup could not be restored ({}):\n{}\n\nRestart Marquee Player.", e, file)),
        },
        (Answer::New, _) => match library::backup::start_new(path) {
            Ok(aside) => {
                log::warn!("the damaged library database is kept as {}; starting a new one", aside.display());
                library::db::open(path).map_err(|e| tr!("A new library database could not be made either ({}):\n{}", e, file))
            }
            Err(e) => Err(tr!("The damaged library database could not be renamed ({}):\n{}\n\nQuit any program using it and try again.", e, file)),
        },
        _ => return None,
    };
    opened.map_err(|text| crash::show(&text)).ok()
}

/// A scripted bench run (`MP_BENCH`, in a build with the `bench` feature): closing quits,
/// and nothing opens the browser.
pub fn bench_run() -> bool {
    cfg!(feature = "bench") && std::env::var_os("MP_BENCH").is_some()
}

/// A test override from the environment that sends requests elsewhere (`MP_LASTFM_API`,
/// `MP_LRCLIB_API`: a local mock), honoured only in a build with the bench harness or a test
/// build. A release build never lets the environment point Last.fm's calls, the session key
/// with them, or the lyrics lookups at another host.
pub fn test_override(name: &str) -> Option<String> {
    if cfg!(any(test, feature = "bench")) { std::env::var(name).ok().filter(|v| !v.is_empty()) } else { None }
}

/// A native file dialog may open: never in a bench run, where it would wait for a person
/// (and stop the run) on whatever screen it opened on. Says so in the log.
pub fn dialog_allowed(what: &str) -> bool {
    if bench_run() {
        log::warn!("bench run: the {what} dialog was asked for and not opened");
        return false;
    }
    true
}

/// ReplayGain off, track or album (Settings, or the player bar's Sound panel).
fn set_gain(st: &Rc<State>, gain: GainSetting) {
    st.settings.borrow_mut().gain = gain;
    st.save_settings_soon();
    playback::apply_gain(st);
    views::refresh_player_settings(st);
}

/// Settings > Now playing > Visualizer, its key, or Now playing's visualizer menu.
pub fn toggle_visualizer(st: &Rc<State>) {
    {
        let mut s = st.settings.borrow_mut();
        s.visualizer = !s.visualizer;
    }
    st.save_settings_soon();
    views::refresh_player_settings(st);
    visualizer::wake(st);
}

/// Skia draws `backdrop-blur` (live frosted glass); the software renderer is the fallback
/// and cannot. The renderers are tried in the system's order (`platform::system::RENDERERS`).
/// Windows: Skia through wgpu (Direct3D 12), not OpenGL: on AMD's OpenGL driver some of
/// Skia's dual-source-blend shaders fail to link ("all must have location qualifiers"),
/// and the draws that need them, the backdrop blur of a moving panel among them, are
/// silently dropped. Linux: Skia through wgpu (Vulkan), else Skia on OpenGL (EGL or GLX:
/// GPUs and drivers without Vulkan), else software. macOS: Skia on Metal, else software.
/// Returns whether glass is available.
/// `SLINT_BACKEND` still wins when set (`winit-skia-opengl` to time the bench's frames on
/// OpenGL; the wgpu surface calls their rendering notifier only in `bench` builds, with
/// Slint's `unstable-wgpu-30`; on Windows that renderer is only in builds with the
/// `bench-opengl` feature).
fn select_renderer() -> bool {
    if let Ok(forced) = std::env::var("SLINT_BACKEND") {
        if forced.contains("skia-opengl") && !cfg!(feature = "bench-opengl") && !platform::system::HAS_SKIA_OPENGL {
            log::warn!("SLINT_BACKEND={forced}: this build has no Skia OpenGL renderer (build with --features bench-opengl)");
        }
        if platform::devwindow::enabled() {
            // Same backend and renderer, through the selector so the placement applies
            // ("winit-skia-opengl": backend "winit", renderer "skia-opengl").
            let (backend, renderer) = forced.split_once('-').unwrap_or((forced.as_str(), ""));
            let mut s = platform::devwindow::backend(slint::BackendSelector::new().backend_name(backend.into())).with_winit_window_attributes_hook(platform::devwindow::attributes);
            if !renderer.is_empty() {
                s = s.renderer_name(renderer.into());
            }
            if let Err(e) = s.select() {
                log::warn!("MP_WINDOW with SLINT_BACKEND={forced}: {e}");
            }
        }
        about::set_renderer(&format!("SLINT_BACKEND={forced}"));
        return forced.contains("skia") && !forced.contains("software");
    }
    let mut last = String::new();
    for (name, label) in platform::system::RENDERERS {
        match selector().renderer_name((*name).into()).select() {
            Ok(()) => {
                about::set_renderer(label);
                return true;
            }
            Err(e) => {
                last = e.to_string();
                log::info!("renderer {name}: {e}");
            }
        }
    }
    log::warn!("Skia renderer unavailable ({last}); software renderer, no live blur");
    let _ = selector().renderer_name("software".into()).select();
    about::set_renderer("software renderer (Skia unavailable)");
    false
}

/// The winit backend, with the `MP_WINDOW=secondary` placement when asked for.
fn selector() -> slint::BackendSelector {
    let s = slint::BackendSelector::new().backend_name("winit".into());
    if platform::devwindow::enabled() {
        platform::devwindow::backend(s).with_winit_window_attributes_hook(platform::devwindow::attributes)
    } else {
        s.with_winit_window_attributes_hook(platform::window::attributes)
    }
}

/// The UI's words that name the system ("Show in Explorer", "Exclusive mode"), from the
/// platform (`platform::Words`).
pub fn set_platform_words(app: &AppWindow) {
    let w = platform::system::words();
    let p = app.global::<PlatformWords>();
    p.set_show_in(w.show_in.into());
    p.set_show_file(w.show_file.into());
    p.set_show_folder(w.show_folder.into());
    p.set_open_folder_in(w.open_folder_in.into());
    p.set_copy_names(w.copy_names.into());
    p.set_copy_label(w.copy_label.into());
    p.set_exclusive_title(w.exclusive_title.into());
    p.set_exclusive_hint(w.exclusive_hint.into());
    p.set_exclusive_more(w.exclusive_more.into());
    p.set_tray_place(w.tray_place.into());
    p.set_output_more(w.output_more.into());
    p.set_autostart(w.autostart.into());
}

/// What Rust wrote into the window, written again in a new language (`language.rs`): the
/// settings' and the player's lines, the sidebar, the output, the library's pages.
pub fn refresh_words(st: &Rc<State>) {
    keys::edit::refresh(st);
    views::refresh_player_settings(st);
    sidebar::refresh(st);
    output::refresh(st);
    // The equalizer's preset name, note and rate line; the Now playing lines (output, levelling).
    eq::refresh(st);
    playback::refresh_now_playing(st);
    visualizer::publish(st);
    about::refresh_words(st);
    views::refresh_folders(st);
    views::refresh_all(st);
    updates::show(st);
    sync_tray();
}

/// Ctrl+B / Ctrl+Q: pin or unpin a sidebar, the same as its pin button (same state,
/// saved the same way). Pinning a sidebar open by hover keeps it where it is; unpinning
/// one under the pointer leaves it open until the pointer leaves (hover holds it).
fn on_pin_shortcut(side: platform::PinSide) {
    // The sidebars are hidden with the full window while the mini player shows.
    if mini::active() {
        return;
    }
    state::with(|st| {
        let Some(app) = st.app.upgrade() else { return };
        let nav = app.global::<Nav>();
        match side {
            platform::PinSide::Left => nav.set_sidebar_pinned(!nav.get_sidebar_pinned()),
            platform::PinSide::Right => nav.set_queue_pinned(!nav.get_queue_pinned()),
        }
        pins_changed(&app);
    });
}

/// A side button or browser key arrived (see `platform::window`): log it, show it in the
/// readout (Ctrl+Shift+D), and navigate.
fn on_nav_input(what: String, nav: Option<platform::NavInput>) {
    state::with(|st| {
        // The mini player's strip has no pages to go back and forth in.
        let nav = if mini::active() { None } else { nav };
        let action = match nav {
            Some(platform::NavInput::Back) => {
                if views::back(st) { "went back" } else { "Back: nothing to go back to" }
            }
            Some(platform::NavInput::Forward) => {
                if views::forward(st) { "went forward" } else { "Forward: nothing to go forward to" }
            }
            None => "",
        };
        let line = if action.is_empty() { what.clone() } else { format!("{} → {}", what, action) };
        log::info!("input: {line}");
        if let Some(app) = st.app.upgrade() {
            app.global::<Nav>().set_input_readout(line.into());
        }
    });
}

/// The frame (`platform::window`) reporting the maximize button's hover and press, the
/// pointer near the caption buttons, and the maximized state, for the app-drawn caption; and
/// the system asking for the window while the mini player's strip shows.
fn on_frame_event(e: platform::FrameEvent) {
    state::with(|st| {
        let Some(app) = st.app.upgrade() else { return };
        let c = app.global::<Chrome>();
        match e {
            platform::FrameEvent::MaxHover(v) => c.set_max_hover(v),
            platform::FrameEvent::MaxPressed(v) => c.set_max_pressed(v),
            platform::FrameEvent::Maximized(v) => c.set_maximized(v),
            platform::FrameEvent::CaptionZone(v) => c.set_caption_zone(v),
            // Out of the system's event (an Apple event, a focus change): the window changes
            // shape and place.
            platform::FrameEvent::Reopen => Timer::single_shot(std::time::Duration::ZERO, || {
                state::with(crate::mini::reopen);
            }),
        }
    });
}

/// The tray's tooltip and play/pause label follow the player bar (`tray::sync`).
pub fn sync_tray() {
    tray::sync();
}

/// The tray's "About Marquee Player": the window, on Settings > About.
pub fn show_about(app: &AppWindow) {
    show_window(app);
    state::with(|st| views::settings_section(st, settings::nav::ABOUT));
    ticker::kick();
}

/// Quit, asked for by the user (the tray's Quit, the close button set to quit): unless that
/// would lose unsaved tag edits or cut a save short. Then the window comes back with the panel
/// asking about them, and nothing quits. True when it quits.
fn request_quit() -> bool {
    let held = state::with(|st| {
        let why = metadata::view::blocks_quit()?;
        if let Some(app) = st.app.upgrade() {
            show_window(&app);
        }
        metadata::view::close_request(st);
        views::flash_long(st, why);
        Some(())
    })
    .flatten()
    .is_some();
    if !held {
        let _ = slint::quit_event_loop();
    }
    !held
}

/// Show the window (the tray's Show, About): where it was saved, the first time after a
/// start in the tray.
fn show_window(app: &AppWindow) {
    if let Some(hwnd) = state::with(|st| st.hwnd.get()) {
        platform::placement::show_pending(hwnd);
    }
    let was_hidden = !app.window().is_visible();
    let _ = app.show();
    // Back from hours in the tray: the server may have changed meanwhile.
    state::with(|st| server::window_shown(st, was_hidden));
}

/// The tray icon's tooltip as it stands (for the bench).
#[cfg(feature = "bench")]
pub fn tray_tooltip() -> Option<String> {
    tray::tooltip()
}

/// Is there a tray icon (the shell may refuse one)?
pub fn has_tray() -> bool {
    tray::exists()
}

/// Replace the tray icon's picture (`trayanim`).
pub fn set_tray_image(img: slint::Image) {
    tray::set_image(img);
}

/// A sidebar was pinned or unpinned (its button, or Ctrl+B / Ctrl+Q): keep the settings
/// in step.
fn pins_changed(app: &AppWindow) {
    let nav = app.global::<Nav>();
    let (pinned, queue_pinned) = (nav.get_sidebar_pinned(), nav.get_queue_pinned());
    state::with(|st| {
        let mut s = st.settings.borrow_mut();
        if s.sidebar_pinned != pinned || s.queue_pinned != queue_pinned {
            s.sidebar_pinned = pinned;
            s.queue_pinned = queue_pinned;
            drop(s);
            st.save_settings_soon();
        }
    });
}

thread_local! {
    static NATIVE_TIMER: RefCell<Option<Timer>> = const { RefCell::new(None) };
    /// The single-instance guard, held for the whole run (see `instance`).
    static INSTANCE: RefCell<Option<platform::instance::Guard>> = const { RefCell::new(None) };
}

/// Windows is ending the session, or an installer's Restart Manager closes the app: save
/// what a normal exit saves, now (the process may end as soon as this returns), and quit
/// when only the app was asked to close.
fn on_end_session(close_app: bool) {
    log::info!("{}: saving", if close_app { "asked to close (Restart Manager)" } else { "the session is ending" });
    state::with(|st| {
        session::autosave(st, true);
        st.settings_dirty.set(true);
        st.flush_settings();
    });
    if close_app {
        let _ = slint::quit_event_loop();
    }
}

/// A second launch asked for the window (`platform::instance`).
fn on_show_request(hwnd: isize) {
    state::with(|st| {
        if let Some(app) = st.app.upgrade() {
            platform::window::bring_back(&app, hwnd);
        }
    });
    ticker::kick();
}

/// The native window exists: the system's hooks (`platform::window::install`: on Windows
/// the taskbar icon from the exe's resource, the window procedure and the app-drawn frame;
/// on Linux the caption's resize edges and buttons, the side buttons, drops), the
/// single-instance mark, the saved placement. False while the window does not exist yet.
fn set_native_icon(app: &AppWindow) -> bool {
    let hooks = platform::Hooks {
        pin: on_pin_shortcut,
        nav: on_nav_input,
        frame: on_frame_event,
        show: on_show_request,
        files: opener::from_outside,
        end_session: on_end_session,
    };
    let Some(hwnd) = platform::window::install(app, hooks) else { return false };
    INSTANCE.with(|i| {
        if let Some(g) = i.borrow().as_ref() {
            g.mark_window(hwnd as *mut std::ffi::c_void);
        }
    });
    state::with(|st| {
        st.hwnd.set(hwnd);
        let saved = st.settings.borrow().window;
        placement::restore(hwnd, saved);
    });
    platform::devwindow::maximize(hwnd as *mut std::ffi::c_void);
    // The saved interface size (if the window's first events have not applied it already).
    zoom::install(app);
    // Closed as the mini player: opens as it.
    state::with(mini::restore_at_start);
    log::info!("window hooks installed");
    true
}

/// Attach every UI callback.
fn wire(app: &AppWindow) {
    radio::wire(app);
    let chrome = app.global::<Chrome>();
    chrome.on_minimize(platform::window::minimize);
    chrome.on_toggle_maximize(platform::window::toggle_maximize);
    chrome.on_close(platform::window::close);
    chrome.on_system_menu(platform::window::system_menu);
    chrome.on_mini_toggle(|| {
        state::with(mini::toggle);
    });
    chrome.on_toggle_on_top(|| {
        state::with(mini::toggle_on_top);
    });
    chrome.on_mini_volume(|steps| {
        state::with(|st| {
            let v = playback::nudge_volume(st, steps);
            views::flash(st, &tr!("Volume {}%", (v * 100.0).round()));
        });
    });
    let nav = app.global::<Nav>();
    nav.on_go(|page| {
        state::with(|st| views::go(st, page));
    });
    nav.on_back(|| {
        state::with(views::back);
    });
    nav.on_forward(|| {
        state::with(views::forward);
    });
    let weak = app.as_weak();
    nav.on_pins_changed(move || {
        if let Some(app) = weak.upgrade() {
            pins_changed(&app);
        }
    });

    playlists::smart::wire(app);
    stats::wire(app);
    let a = app.global::<Actions>();

    a.on_open_album(|id| {
        state::with(|st| views::open_album(st, i64::from(id)));
    });
    a.on_open_artist(|name| {
        state::with(|st| views::open_artist(st, &name));
    });
    a.on_first_track_at(rows::first_track_at);
    a.on_matching_groups(views::matching_groups);
    a.on_matching_playlists(views::matching_playlists);
    a.on_artist_links(|kind, id, shown| {
        let links = state::with(|st| views::artist_links(st, &kind, id, &shown)).unwrap_or_default();
        slint::ModelRc::new(slint::VecModel::from(links))
    });
    a.on_hero_select(|i, j| views::hero_select(i.max(0) as usize, j.max(0) as usize));
    a.on_sidebar_toggle(|id| {
        state::with(|st| sidebar::toggle(st, &id));
    });
    a.on_sidebar_fold(|id| {
        state::with(|st| sidebar::fold(st, &id));
    });
    a.on_open_artist_at(|i| {
        state::with(|st| views::open_artist_at(st, i.max(0) as usize));
    });
    a.on_open_playlist(|id| {
        state::with(|st| views::open_playlist(st, i64::from(id)));
    });
    a.on_play_playlist(|id, shuffle| {
        state::with(|st| menus::play_playlist(st, i64::from(id), shuffle));
    });

    // Albums.
    a.on_play_album(|id| {
        state::with(|st| {
            let Some(tracks) = views::album_tracks(st, i64::from(id)) else { return };
            playback::play_tracks(st, tracks, 0);
        });
    });
    a.on_shuffle_album(|id| {
        state::with(|st| {
            let Some(tracks) = views::album_tracks(st, i64::from(id)) else { return };
            playback::shuffle_tracks(st, tracks);
        });
    });
    a.on_enqueue_album(|id, next| {
        state::with(|st| {
            let Some(tracks) = views::album_tracks(st, i64::from(id)) else { return };
            playback::enqueue(st, tracks, next);
        });
    });
    a.on_add_album_to_playlist(|album, pid| {
        state::with(|st| {
            let Some(tracks) = views::album_tracks(st, i64::from(album)) else { return };
            let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
            if let Err(e) = query::add_to_playlist(&st.db, i64::from(pid), &ids) {
                return views::not_written(st, &tr!("Could not add to the playlist"), &e);
            }
            views::playlists_changed(st);
        });
    });
    a.on_toggle_favourite_album(|id| {
        state::with(|st| {
            let fav = match query::toggle_favourite_album(&st.db, i64::from(id)) {
                Ok(fav) => fav,
                Err(e) => return views::not_written(st, &tr!("Could not change the favourite"), &e),
            };
            playlists::smart::changed(st);
            if let Some(app) = st.app.upgrade() {
                app.global::<AlbumPage>().set_favourite(fav);
            }
            views::refresh_home(st);
        });
    });

    // Track lists.
    a.on_play_in(|ctx, index| {
        state::with(|st| {
            let Some(list) = st.lists.by_ctx(&ctx) else { return };
            let tracks = list.tracks();
            playback::play_tracks(st, tracks, index.max(0) as usize);
        });
    });
    a.on_shuffle_in(|ctx| {
        state::with(|st| {
            let Some(list) = st.lists.by_ctx(&ctx) else { return };
            playback::shuffle_tracks(st, list.tracks());
        });
    });
    a.on_enqueue_in(|ctx, index, next| {
        state::with(|st| {
            let Some(t) = st.lists.by_ctx(&ctx).and_then(|l| l.get(index as usize)) else { return };
            playback::enqueue(st, vec![t], next);
        });
    });
    a.on_favourite_in(|ctx, index| {
        state::with(|st| {
            let Some(t) = st.lists.by_ctx(&ctx).and_then(|l| l.get(index as usize)) else { return };
            let fav = match query::toggle_favourite_track(&st.db, t.id) {
                Ok(fav) => fav,
                Err(e) => return views::not_written(st, &tr!("Could not change the favourite"), &e),
            };
            // The lists, the player bar and the server (server/write.rs) in step.
            selected::favourites_written(st, &[t.id], fav);
        });
    });
    // The selection of a track list or the queue ("queue"): selected.rs.
    a.on_select_press(|ctx, row, ctrl, shift| {
        state::with(|st| selected::press(st, &ctx, row.max(0) as usize, ctrl, shift));
    });
    a.on_select_release(|ctx, row| {
        state::with(|st| selected::release(st, &ctx, row.max(0) as usize));
    });
    a.on_select_cursor(|ctx, from, to, extend| {
        state::with(|st| selected::cursor(st, &ctx, from.max(0) as usize, to.max(0) as usize, extend));
    });
    a.on_select_all(|ctx| {
        state::with(|st| selected::all(st, &ctx));
    });
    a.on_select_clear(|ctx| state::with(|st| selected::clear(st, &ctx)).unwrap_or(false));
    a.on_delete_selected(|ctx, at| {
        state::with(|st| selected::delete(st, &ctx, at.max(0) as usize));
    });
    a.on_add_to_playlist(|ctx, index, pid| {
        state::with(|st| {
            let Some(t) = st.lists.by_ctx(&ctx).and_then(|l| l.get(index as usize)) else { return };
            if let Err(e) = query::add_to_playlist(&st.db, i64::from(pid), &[t.id]) {
                return views::not_written(st, &tr!("Could not add to the playlist"), &e);
            }
            views::playlists_changed(st);
        });
    });

    // Transport.
    a.on_toggle_play(|| {
        state::with(playback::toggle_play);
    });
    a.on_next(|| {
        state::with(playback::next);
    });
    a.on_previous(|| {
        state::with(playback::previous);
    });
    a.on_seek(|secs| {
        state::with(|st| playback::seek(st, f64::from(secs)));
    });
    a.on_scrub(|secs| {
        state::with(|st| playback::scrub(st, f64::from(secs)));
    });
    a.on_seek_by(|d| {
        state::with(|st| playback::seek_by(st, f64::from(d)));
    });
    // Moving the slider while muted unmutes.
    a.on_set_volume(|v| {
        state::with(|st| playback::set_volume(st, v));
    });
    a.on_toggle_mute(|| {
        state::with(playback::toggle_mute);
    });
    a.on_set_gain_mode(|mode| {
        let gain = match mode {
            0 => GainSetting::Off,
            2 => GainSetting::Album,
            _ => GainSetting::Track,
        };
        state::with(|st| set_gain(st, gain));
    });
    a.on_preamp_step(|delta| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.preamp_db = (s.preamp_db.round() + delta as f32).clamp(-12.0, 12.0);
            }
            st.save_settings_soon();
            playback::apply_gain(st);
            views::refresh_player_settings(st);
        });
    });
    a.on_toggle_prevent_clipping(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.prevent_clipping = !s.prevent_clipping;
            }
            st.save_settings_soon();
            playback::apply_gain(st);
            views::refresh_player_settings(st);
        });
    });
    a.on_toggle_close_action(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.close_action = match s.close_action {
                    CloseAction::Hide => CloseAction::Quit,
                    CloseAction::Quit => CloseAction::Hide,
                };
            }
            st.save_settings_soon();
            views::refresh_player_settings(st);
        });
    });
    a.on_toggle_tray_click(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.tray_click = match s.tray_click {
                    TrayClick::PlayPause => TrayClick::ShowWindow,
                    TrayClick::ShowWindow => TrayClick::PlayPause,
                };
            }
            st.save_settings_soon();
            views::refresh_player_settings(st);
        });
    });
    a.on_output_menu(output::open_menu);
    a.on_language_menu(|x, y| {
        state::with(|st| language::open_menu(st, x, y));
    });
    a.on_lastfm_connect(|key, secret| connections::scrobble::connect(&key, &secret));
    a.on_lastfm_cancel(connections::scrobble::cancel);
    a.on_lastfm_disconnect(|| {
        state::with(connections::scrobble::disconnect);
    });
    a.on_lastfm_retry(connections::scrobble::retry);
    a.on_listenbrainz_connect(|token, server| connections::listens::connect(&token, &server));
    a.on_listenbrainz_disconnect(connections::listens::disconnect);
    a.on_listenbrainz_retry(connections::listens::retry);
    a.on_listenbrainz_token_page(connections::listens::open_token_page);
    a.on_listenbrainz_server_edited(|text| {
        state::with(|st| connections::listens::server_edited(st, &text));
    });
    a.on_toggle_listenbrainz_love(|| {
        state::with(connections::listens::toggle_love);
    });
    a.on_server_connect(|url, user, password| {
        state::with(|st| server::connect(st, &url, &user, &password));
    });
    a.on_plex_sign_in(|| {
        state::with(server::browser::start);
    });
    a.on_plex_cancel(|| {
        state::with(server::browser::cancel);
    });
    a.on_plex_select_server(|index| {
        state::with(|st| server::browser::select(st, index));
    });
    a.on_plex_select_library(|index| {
        state::with(|st| server::libraries::select(st, index));
    });
    a.on_server_address_edited(|text| {
        state::with(|st| server::address_edited(st, &text));
    });
    a.on_server_sync(|| {
        state::with(server::sync_now);
    });
    a.on_server_open_sign_in(|| {
        state::with(server::open_sign_in);
    });
    a.on_server_stop(|| {
        state::with(server::stop);
    });
    a.on_server_sign_out(|| {
        // Asked first (deletion.rs).
        state::with(deletion::ask_sign_out);
    });
    a.on_server_toggle(|which| {
        let which = match which {
            0 => server::Switch::Marks,
            1 => server::Switch::Plays,
            _ => server::Switch::Scrobbles,
        };
        state::with(|st| server::toggle(st, which));
    });
    a.on_server_confirm_removal(|| {
        state::with(server::confirm_removal);
    });
    a.on_plugin_allow(|id, on| {
        state::with(|st| plugins::allow(st, &id, on));
    });
    a.on_plugin_details(|id| {
        state::with(|st| plugins::details(st, &id));
    });
    a.on_plugins_check_updates(|on| {
        state::with(|st| plugins::update::set_checking(st, on));
    });
    a.on_plugin_add_host(|id, typed| state::with(|st| plugins::add_host(st, &id, &typed)).unwrap_or(false));
    a.on_plugin_remove_host(|id, host| {
        state::with(|st| plugins::remove_host(st, &id, &host));
    });
    a.on_plugin_update(|id| {
        state::with(|st| plugins::update::update(st, &id));
    });
    a.on_plugins_open_folder(|| {
        state::with(plugins::open_folder);
    });
    a.on_plugin_page_open(|entry| {
        state::with(|st| plugins::pages::open(st, &entry));
    });
    a.on_plugin_pressed(|id| plugins::pages::pressed(&id));
    a.on_plugin_submitted(|id, value| plugins::pages::submitted(&id, &value));
    a.on_plugin_toggled(|id, on| {
        state::with(|st| plugins::pages::toggled(st, &id, on));
    });
    a.on_plugin_search_pressed(|plugin, id| plugins::search::pressed(&plugin, &id));
    a.on_plugin_control_pressed(|plugin, place, id| plugins::controls::pressed(&plugin, &place, &id));
    a.on_plugin_search_submitted(|plugin, id, value| plugins::search::submitted(&plugin, &id, &value));
    a.on_plugin_search_toggled(|plugin, id, on| {
        state::with(|st| plugins::search::toggled(st, &plugin, &id, on));
    });
    a.on_discord_set(|enabled, id| {
        state::with(|st| connections::presence::set(st, enabled, &id));
    });
    a.on_lyrics_seek(|i| {
        state::with(|st| lyrics::seek(st, i.max(0) as usize));
    });
    a.on_lyrics_reject(|| {
        state::with(lyrics::reject);
    });
    a.on_lyrics_menu(|x, y, keys| {
        state::with(|st| lyrics::save::menu(st, x, y, keys));
    });
    a.on_lyrics_nudge(|steps| {
        state::with(|st| lyrics::nudge(st, steps, false));
    });
    a.on_lyrics_reset_offset(|| {
        state::with(lyrics::save::reset_offset);
    });
    a.on_lyrics_answer(|answer| {
        state::with(|st| lyrics::save::answer(st, &answer));
    });
    a.on_lyrics_retry(|| {
        state::with(lyrics::retry);
    });
    a.on_toggle_lyrics_online(|| {
        state::with(|st| {
            let on = !st.settings.borrow().lyrics_online;
            lyrics::set_online(st, on);
        });
    });
    a.on_lyrics_offer(|yes| {
        state::with(|st| lyrics::answer_offer(st, yes));
    });
    a.on_toggle_visualizer(|| {
        state::with(toggle_visualizer);
    });
    a.on_visualizer_wake(|| {
        state::with(visualizer::wake);
    });
    a.on_viz_preset(|i| {
        state::with(|st| visualizer::choose_preset(st, i.max(0) as usize));
    });
    a.on_viz_choose(|what, i| {
        state::with(|st| visualizer::choose(st, &what, i.max(0) as usize));
    });
    a.on_viz_toggle(|what| {
        state::with(|st| visualizer::toggle(st, &what));
    });
    a.on_viz_step(|what, by| {
        state::with(|st| visualizer::step(st, &what, by));
    });
    a.on_viz_custom(|slot, by| {
        state::with(|st| visualizer::custom_step(st, slot.max(0) as usize, by));
    });
    a.on_viz_reset(|| {
        state::with(visualizer::reset);
    });
    a.on_viz_menu(|x, y, keys| {
        state::with(|st| visualizer::menu(st, x, y, keys));
    });
    a.on_viz_presets_menu(|x, y| {
        state::with(|st| visualizer::presets::open_menu(st, x, y));
    });
    a.on_viz_trial(|answer| {
        state::with(|st| visualizer::presets::trial_answer(st, &answer));
    });
    a.on_menu_sub(|i| {
        state::with(|st| menus::open_sub(st, i));
    });
    a.on_toggle_exclusive(|| {
        state::with(output::toggle_exclusive);
    });
    a.on_toggle_limit_peaks(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.limit_peaks = !s.limit_peaks;
            }
            st.save_settings_soon();
            playback::apply_gain(st);
            views::refresh_player_settings(st);
        });
    });
    // Settings > Playback > Crossfade.
    fn crossfade_edit(f: impl FnOnce(&mut settings::CrossfadeSettings)) {
        state::with(|st| {
            f(&mut st.settings.borrow_mut().crossfade);
            st.save_settings_soon();
            views::refresh_player_settings(st);
            playback::crossfade_changed(st);
        });
    }
    a.on_crossfade_toggle(|| crossfade_edit(|c| c.enabled = !c.enabled));
    a.on_crossfade_step(|d| {
        crossfade_edit(|c| c.secs = (c.secs.round() + d.signum() as f32).clamp(crossfade::MIN_SECS, crossfade::MAX_SECS));
    });
    a.on_crossfade_album_toggle(|| crossfade_edit(|c| c.album_gapless = !c.album_gapless));
    a.on_crossfade_skip_toggle(|| crossfade_edit(|c| c.on_skip = !c.on_skip));

    // Settings > Library > Music from the server (server/streaming.rs).
    a.on_stream_quality_step(|d| {
        state::with(|st| server::streaming::step_quality(st, d));
    });
    a.on_stream_cap_step(|d| {
        state::with(|st| server::streaming::step_cap(st, d));
    });
    a.on_download_folder(|| {
        state::with(server::downloads::choose_folder);
    });
    a.on_download_album(|id| {
        state::with(|st| server::downloads::start(st, i64::from(id)));
    });
    a.on_stop_download(|id| {
        state::with(|st| server::downloads::stop(st, i64::from(id)));
    });
    a.on_stream_clear(|| {
        server::streaming::clear_unused();
    });

    // Settings > Equalizer (eq.rs).
    a.on_eq_toggle(|| {
        state::with(eq::toggle);
    });
    a.on_eq_gain(|i, db| {
        state::with(|st| eq::set_gain(st, i.max(0) as usize, db));
    });
    a.on_eq_preset_menu(|x, y| {
        state::with(|st| eq::open_menu(st, x, y));
    });
    a.on_eq_mode(|i| {
        state::with(|st| eq::set_mode(st, i == 1));
    });
    a.on_eq_reset(|| {
        state::with(eq::reset);
    });
    a.on_eq_band_kind(|i, k| {
        state::with(|st| eq::set_kind(st, i.max(0) as usize, k));
    });
    a.on_eq_band_step(|i, field, d| {
        state::with(|st| eq::step_band(st, i.max(0) as usize, &field, d));
    });
    a.on_eq_band_remove(|i| {
        state::with(|st| eq::remove_band(st, i.max(0) as usize));
    });
    a.on_eq_band_add(|| {
        state::with(eq::add_band);
    });
    a.on_eq_preamp_mode(|i| {
        state::with(|st| eq::set_preamp_mode(st, i == 1));
    });
    a.on_eq_preamp_step(|d| {
        state::with(|st| eq::step_preamp(st, d));
    });
    a.on_eq_per_device(|| {
        state::with(eq::toggle_per_device);
    });
    a.on_eq_copy(|| {
        state::with(|st| eq::copy(st, eq::CopyAs::Apo));
    });
    a.on_eq_copy_menu(|x, y| {
        state::with(|st| eq::open_copy_menu(st, x, y));
    });
    a.on_eq_paste(|| {
        state::with(eq::paste);
    });
    a.on_eq_band_kind_menu(|i, x, y| {
        state::with(|st| eq::open_kind_menu(st, i.max(0) as usize, x, y));
    });
    a.on_eq_preview_accept(|| {
        state::with(eq::preview_accept);
    });
    a.on_eq_preview_cancel(|| {
        state::with(eq::preview_cancel);
    });
    a.on_eq_curve_pick(|x, y, w, h| state::with(|st| eq::curve_pick(st, x, y, w, h)).unwrap_or(-1));
    a.on_eq_curve_press(|x, y, w, h| {
        state::with(|st| eq::curve_press(st, x, y, w, h));
    });
    a.on_eq_curve_drag(eq::curve_drag);
    a.on_eq_curve_release(|| {
        state::with(eq::curve_release);
    });
    a.on_eq_curve_zero(|| {
        state::with(eq::curve_zero);
    });
    a.on_eq_curve_wheel(|i, dx, dy, fine| {
        state::with(|st| eq::curve_wheel(st, i, dx, dy, fine));
    });
    a.on_open_equalizer(|| {
        state::with(eq::open_panel);
    });
    a.on_sound_opened(|| {
        state::with(metadata::details::sound);
    });
    a.on_sound_list_opened(|| {
        state::with(sound::list_opened);
    });
    a.on_sound_preset(|i| {
        state::with(|st| sound::choose_preset(st, i));
    });
    a.on_sound_device(|i| {
        state::with(|st| sound::choose_device(st, i));
    });
    a.on_cycle_repeat(|| {
        state::with(playback::cycle_repeat);
    });
    a.on_toggle_shuffle(|| {
        state::with(playback::toggle_shuffle);
    });
    a.on_toggle_favourite_current(|| {
        state::with(playback::toggle_favourite_current);
    });

    // Queue.
    a.on_queue_play(|i| {
        state::with(|st| playback::queue_play(st, i.max(0) as usize));
    });
    a.on_queue_remove(|i| {
        state::with(|st| playback::queue_remove(st, i.max(0) as usize));
    });
    a.on_queue_clear(|| {
        state::with(playback::queue_clear);
    });

    // Context menus (menus.rs, ui/menu.slint).
    a.on_menu_request(|kind, ctx, index, id, x, y| {
        state::with(|st| menus::request(st, &kind, &ctx, index, id, x, y));
    });
    a.on_menu_request_keys(|kind, ctx, index, id, x, y| {
        state::with(|st| menus::request_keys(st, &kind, &ctx, index, id, x, y));
    });
    a.on_menu_activate(|i, sub| {
        state::with(|st| menus::activate(st, i, sub));
    });
    a.on_menu_key(|k| {
        state::with(|st| menus::key(st, &k));
    });

    // The name prompt of "New playlist…" (playlists/newplaylist.rs) and "View metadata" (metadata/view.rs).
    // The prompt names a playlist, or an equalizer preset when eq.rs asked.
    a.on_prompt_edited(|text| {
        state::with(|st| {
            if eq::prompt_active() {
                eq::prompt_edited(st, &text)
            } else if visualizer::presets::prompt_active() {
                visualizer::presets::prompt_edited(st, &text)
            } else {
                playlists::newplaylist::edited(st, &text)
            }
        });
    });
    a.on_prompt_confirm(|text| {
        state::with(|st| {
            if eq::prompt_active() {
                eq::prompt_confirm(st, &text)
            } else if visualizer::presets::prompt_active() {
                visualizer::presets::prompt_confirm(st, &text)
            } else {
                playlists::newplaylist::confirm(st, &text)
            }
        });
    });
    a.on_prompt_cancel(|| {
        state::with(|st| {
            if eq::prompt_active() {
                eq::prompt_cancel(st)
            } else if visualizer::presets::prompt_active() {
                visualizer::presets::prompt_cancel(st)
            } else {
                playlists::newplaylist::cancel(st)
            }
        });
    });
    a.on_meta_close(|| {
        // With unsaved tag edits it asks first (metadata::view::close_request).
        state::with(metadata::view::close_request);
    });
    a.on_meta_copy(|i| {
        state::with(|st| metadata::view::copy(st, i));
    });
    a.on_meta_copy_all(|| {
        state::with(metadata::view::copy_everything);
    });
    a.on_meta_explore(|| {
        state::with(metadata::view::explore);
    });
    a.on_meta_activate(|i| {
        state::with(|st| metadata::view::activate(st, i));
    });
    a.on_meta_toggle(|i| {
        state::with(|st| metadata::view::toggle(st, i));
    });
    a.on_meta_key(|k| {
        state::with(|st| metadata::view::key(st, &k));
    });
    a.on_meta_back(|| {
        state::with(metadata::view::back);
    });
    a.on_meta_select(|i| {
        state::with(|st| metadata::view::select(st, i));
    });
    a.on_toggle_details(|| {
        state::with(metadata::details::toggle);
    });
    // Tag editing (metadata/view.rs, metadata/tagedit.rs). Each does nothing with tag editing off.
    a.on_meta_edit(|i| {
        state::with(|st| metadata::view::edit_start(st, i));
    });
    a.on_meta_edit_text(|slot, text| {
        state::with(|st| metadata::view::edit_text(st, slot, &text));
    });
    a.on_meta_edit_commit(|| {
        // Enter in a field: kept, and the list has the keyboard again.
        state::with(|st| {
            if metadata::view::edit_commit(st) {
                metadata::view::focus_list(st);
            }
        });
    });
    a.on_meta_edit_cancel(|| {
        state::with(metadata::view::edit_cancel);
    });
    a.on_meta_edit_next(|slot, dir| {
        state::with(|st| metadata::view::edit_next(st, slot, dir));
    });
    a.on_meta_edit_vertical(|dir| {
        state::with(|st| metadata::view::edit_vertical(st, dir));
    });
    a.on_meta_edit_add(|slot| {
        state::with(|st| metadata::view::edit_add_value(st, slot));
    });
    a.on_meta_edit_remove(|slot| {
        state::with(|st| metadata::view::edit_remove_value(st, slot));
    });
    a.on_meta_edit_move(|slot, dir| {
        state::with(|st| metadata::view::edit_move_value(st, slot, dir));
    });
    a.on_meta_remove_field(|i| {
        state::with(|st| metadata::view::remove_field(st, i));
    });
    a.on_meta_review(|| {
        state::with(metadata::view::review);
    });
    a.on_meta_save(|| {
        state::with(metadata::view::save);
    });
    a.on_meta_cancel_save(|| {
        state::with(metadata::view::cancel_save);
    });
    a.on_meta_back_to_edit(|| {
        state::with(metadata::view::back_to_edit);
    });
    a.on_meta_discard(|| {
        state::with(metadata::view::discard);
    });
    a.on_meta_result_done(|| {
        state::with(metadata::view::result_done);
    });
    a.on_meta_undo_result(|| {
        state::with(metadata::view::undo_result);
    });
    a.on_meta_discard_close(|| {
        state::with(metadata::view::discard_and_close);
    });
    a.on_meta_shortcut(|text, ctrl, shift, alt| state::with(|st| metadata::view::shortcut(st, &text, ctrl, shift, alt)).unwrap_or(false));
    a.on_toggle_tag_editing(|| {
        state::with(metadata::tagedit::toggle);
    });
    a.on_clear_edit_history(|| {
        state::with(metadata::tagedit::clear_history);
    });

    // Drag and drop.
    a.on_album_payload(|id| slint::SharedString::from(dnd::Payload::Album(i64::from(id)).encode()).into());
    a.on_track_payload(|ctx, index, track| {
        let index = dnd::Grabbed { index: index.max(0) as usize, track: Some(i64::from(track)) };
        slint::SharedString::from(dnd::Payload::Track { ctx: ctx.to_string(), index }.encode()).into()
    });
    a.on_queue_payload(|i| slint::SharedString::from(dnd::Payload::QueueRow(i.max(0) as usize).encode()).into());
    a.on_accepts(|data| data.plain_text().ok().and_then(|t| dnd::Payload::decode(&t)).is_some());
    a.on_queue_drop(|data, at| {
        let Some(payload) = data.plain_text().ok().and_then(|t| dnd::Payload::decode(&t)) else { return };
        let at = at.max(0) as usize;
        state::with(|st| match payload {
            dnd::Payload::Album(id) => {
                let Some(tracks) = views::album_tracks(st, id) else { return };
                playback::queue_insert(st, at, tracks);
            }
            // A dragged row carries the rows chosen with it (selected.rs).
            dnd::Payload::Track { ctx, index } => {
                let tracks = selected::dragged(st, &ctx, index);
                let n = tracks.len();
                playback::queue_insert(st, at, tracks);
                if n > 1 {
                    views::flash(st, &tr!("Added {} to the queue", selected::tracks_word(n)));
                }
            }
            dnd::Payload::QueueRow(from) => selected::reorder_queue(st, from, at),
        });
    });

    // Keyboard (keys/shortcuts.rs): a key nothing on the page took, and list cursors.
    a.on_shortcut(|text, ctrl, shift, alt| {
        let Some(s) = state::with(|st| keys::shortcuts::action(&st.keymap.borrow(), &text, ctrl, shift, alt)).flatten() else { return false };
        state::with(|st| keys::shortcuts::run(st, s));
        true
    });
    a.on_list_key(|text, index, count, layout, cols, page| {
        keys::shortcuts::list_key(&text, index, count, keys::shortcuts::Layout::from_index(layout), cols, page).unwrap_or(-1)
    });
    a.on_reveal(|y, h| {
        state::with(|st| views::reveal(st, y, h));
    });

    // Browse.
    a.on_open_group(|name| {
        state::with(|st| views::open_group(st, &name));
    });
    a.on_grid_filter(|f| {
        state::with(|st| views::filter_grid(st, &f));
    });
    a.on_grid_sort_menu(|x, y| {
        state::with(|st| menus::request_sort(st, x, y));
    });
    a.on_grid_toggle_direction(|| {
        state::with(views::flip_grid);
    });
    a.on_search_all(|kind| {
        state::with(|st| views::open_search_all(st, &kind));
    });
    a.on_search_save_smart(|| {
        state::with(playlists::smart::open_from_search);
    });

    // Search after a short pause in typing, not on every keystroke, and off the UI
    // thread (search.rs): a romaji query takes ~22 ms, and typing never waits on it.
    let search_timer = Rc::new(Timer::default());
    a.on_search(move |q| {
        search_timer.start(TimerMode::SingleShot, Duration::from_millis(120), move || {
            state::with(|st| views::search(st, &q));
        });
    });

    // Library.
    a.on_add_folder(|| {
        state::with(scanning::pick_and_add_folder);
    });
    a.on_remove_folder(|i, shown| {
        // Asked first, by the folder's path rather than its row (deletion.rs).
        state::with(|st| deletion::ask_remove_folder(st, i.max(0) as usize, &shown));
    });
    a.on_rescan(|| {
        state::with(scanning::rescan);
    });
    a.on_refresh_library(|| {
        state::with(scanning::refresh_library);
    });
    a.on_stop_scan(|| {
        state::with(scanning::stop);
    });
    a.on_confirm_removal(|| {
        state::with(scanning::confirm_removal);
    });
    a.on_shelf_open(|index| {
        state::with(|st| views::open_shelf(st, index.max(0) as usize));
    });
    a.on_shelf_page_reshuffle(|| {
        state::with(views::reshuffle_shelf_page);
    });
    a.on_shelf_reshuffle(|index| {
        state::with(|st| views::reshuffle_shelf(st, index.max(0) as usize));
    });
    // Settings > Keys (keys/edit.rs).
    a.on_key_capture(|row, slot| {
        state::with(|st| keys::edit::capture(st, row, slot));
    });
    a.on_key_captured(|text, ctrl, shift, alt| {
        state::with(|st| keys::edit::captured(st, &text, ctrl, shift, alt));
    });
    a.on_key_capture_cancel(|| {
        state::with(keys::edit::cancel);
    });
    a.on_key_clear(|| {
        state::with(keys::edit::clear);
    });
    a.on_key_reassign(|| {
        state::with(keys::edit::reassign);
    });
    a.on_key_reset(|row| {
        state::with(|st| keys::edit::reset(st, row));
    });
    a.on_key_reset_all(|| {
        state::with(keys::edit::reset_all);
    });
    // Settings' sections and its filter box (views.rs, settings/nav.rs).
    a.on_settings_section(|section| {
        state::with(|st| views::settings_section(st, section.max(0) as usize));
    });
    a.on_settings_filter(|text| {
        state::with(|st| views::settings_filter(st, &text));
    });
    a.on_settings_jump(|section, label| {
        state::with(|st| views::settings_jump(st, section.max(0) as usize, &label));
    });
    a.on_about_diagnostics(|| {
        state::with(about::copy_diagnostics);
    });
    a.on_about_copy(|| {
        state::with(about::copy);
    });
    a.on_about_open(|i| {
        state::with(|st| about::open(st, i.max(0) as usize));
    });
    a.on_update_check(|| {
        state::with(updates::check_now);
    });
    a.on_update_open(|| {
        state::with(updates::open);
    });
    a.on_update_auto_toggle(|| {
        state::with(updates::toggle_automatic);
    });
    a.on_toggle_autoscroll(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.autoscroll = !s.autoscroll;
            }
            st.save_settings_soon();
            views::refresh_player_settings(st);
        });
    });
    a.on_toggle_autostart(|| {
        state::with(|st| {
            let edition = edition::get();
            let on = !platform::integration::autostart(edition).unwrap_or(false);
            match platform::integration::set_autostart(edition, on) {
                Ok(()) => log::info!("start with the system: {}", if on { "on" } else { "off" }),
                Err(e) => {
                    log::warn!("start with the system: {e}");
                    views::flash(st, &tr!("Could not change it: {}", e));
                }
            }
            views::refresh_player_settings(st);
        });
    });
    a.on_choose_default_apps(|| {
        state::with(|st| {
            if !platform::integration::open_default_apps(edition::get()) {
                views::flash(st, &tr!("Could not open Windows' Default apps settings"));
            }
        });
    });
    a.on_toggle_tray_animation(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.tray_animation = !s.tray_animation;
            }
            st.save_settings_soon();
            views::refresh_player_settings(st);
            tray::anim::wake(st);
        });
    });
    {
        let weak = app.as_weak();
        app.global::<Autoscroll>().on_stop(move || {
            if let Some(app) = weak.upgrade() {
                autoscroll::away(&app);
            }
        });
    }
    a.on_zoom_step(|d| {
        state::with(|st| zoom::step_by(st, d.signum()));
    });
    a.on_toggle_bar_autohide(|| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                s.bar_autohide = !s.bar_autohide;
            }
            st.save_settings_soon();
            views::refresh_player_settings(st);
        });
    });

    // Playlists.
    a.on_create_playlist(|name| {
        state::with(|st| playlists::nameclash::create(st, &name));
    });
    a.on_delete_playlist(|id| {
        state::with(|st| deletion::ask_delete_playlist(st, i64::from(id)));
    });
    a.on_playlist_undo_delete(|| {
        state::with(deletion::undo_delete_playlist);
    });
    a.on_playlist_undo_dismiss(|| {
        state::with(deletion::dismiss_deleted_playlist);
    });
    a.on_rename_playlist(|id, name| {
        state::with(|st| playlists::nameclash::rename(st, i64::from(id), &name));
    });
    a.on_clash_choose(|choice, for_rest| {
        state::with(|st| playlists::nameclash::choose(st, playlists::nameclash::Choice::from_index(choice), for_rest));
    });
    a.on_confirm_answer(|yes| {
        state::with(|st| deletion::answer(st, yes));
    });
    a.on_playlist_move(|from, at| {
        state::with(|st| views::move_in_playlist(st, from.max(0) as usize, at.max(0) as usize));
    });
    a.on_playlist_reorder(|data, at| {
        let Some(dnd::Payload::Track { ctx, index }) = data.plain_text().ok().and_then(|t| dnd::Payload::decode(&t)) else { return };
        if ctx == "playlist" {
            state::with(|st| {
                if let Some(index) = selected::regrab(st, &ctx, index) {
                    selected::reorder_playlist(st, index, at.max(0) as usize);
                }
            });
        }
    });
    a.on_is_playlist_row(|data| {
        matches!(data.plain_text().ok().and_then(|t| dnd::Payload::decode(&t)), Some(dnd::Payload::Track { ctx, .. }) if ctx == "playlist")
    });
    a.on_playlist_drop_new(|data, x, y| {
        let Some(payload) = data.plain_text().ok().and_then(|t| dnd::Payload::decode(&t)) else { return };
        state::with(|st| playlists::newplaylist::open_from_drop(st, payload, x, y));
    });
    a.on_playlist_drop(|data, pid| {
        let Some(payload) = data.plain_text().ok().and_then(|t| dnd::Payload::decode(&t)) else { return };
        state::with(|st| views::drop_on_playlist(st, payload, i64::from(pid)));
    });
    a.on_new_smart_playlist(|| {
        state::with(playlists::smart::open_new);
    });
    a.on_import_playlist(|| {
        state::with(playlists::file::import_dialog);
    });
    a.on_import_playlist_dismiss(|| {
        state::with(playlists::file::dismiss);
    });
    a.on_playlist_export_menu(|id, x, y| {
        state::with(|st| menus::request_export(st, i64::from(id), x, y));
    });
    a.on_playlist_remove(|index| {
        state::with(|st| selected::remove_from_playlist(st, &[index.max(0) as usize]));
    });

    // Shelf editor.
    a.on_shelf_move(|i, delta| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                let i = i as usize;
                let j = i as i64 + i64::from(delta);
                if i < s.shelves.len() && j >= 0 && (j as usize) < s.shelves.len() {
                    s.shelves.swap(i, j as usize);
                    drop(s);
                    let j = j as usize;
                    views::shelves_moved(st, |k| Some(if k == i { j } else if k == j { i } else { k }));
                }
            }
            views::shelves_changed(st);
        });
    });
    a.on_shelf_toggle(|i| {
        state::with(|st| {
            if let Some(s) = st.settings.borrow_mut().shelves.get_mut(i as usize) {
                s.visible = !s.visible;
            }
            views::shelves_changed(st);
        });
    });
    a.on_shelf_remove(|i| {
        state::with(|st| {
            {
                let mut s = st.settings.borrow_mut();
                let i = i as usize;
                if i < s.shelves.len() {
                    s.shelves.remove(i);
                    drop(s);
                    views::shelves_moved(st, |k| if k == i { None } else if k > i { Some(k - 1) } else { Some(k) });
                }
            }
            views::shelves_changed(st);
        });
    });
    a.on_shelf_layout(|i, layout| {
        state::with(|st| {
            if let Some(s) = st.settings.borrow_mut().shelves.get_mut(i as usize) {
                s.layout = match layout {
                    ShelfLayout::Row => settings::ShelfLayout::Row,
                    ShelfLayout::Grid => settings::ShelfLayout::Grid,
                    ShelfLayout::Hero => settings::ShelfLayout::Hero,
                };
            }
            views::shelves_changed(st);
        });
    });
    a.on_shelf_limit(|i, limit| {
        state::with(|st| {
            if let Some(s) = st.settings.borrow_mut().shelves.get_mut(i as usize) {
                s.limit = limit.clamp(6, 120) as usize;
            }
            views::shelves_changed(st);
        });
    });
    a.on_shelf_rows(|i, rows| {
        state::with(|st| {
            if let Some(s) = st.settings.borrow_mut().shelves.get_mut(i as usize) {
                s.rows = rows.clamp(1, settings::GRID_ROWS_MAX as i32) as usize;
            }
            views::shelves_changed(st);
        });
    });
    a.on_home_grid_columns(|n| {
        state::with(|st| views::home_grid_cols(st, n.max(1) as usize));
    });
    a.on_shelf_title(|i, title| {
        state::with(|st| {
            if let Some(s) = st.settings.borrow_mut().shelves.get_mut(i as usize) {
                let t = title.trim();
                // The default title, in English or as shown in the language in use, stays the default.
                let default = s.query.default_title();
                s.title = (!t.is_empty() && t != default && t != marquee_i18n::tr_str(&default)).then(|| t.to_owned());
            }
            views::shelves_changed(st);
        });
    });
    a.on_shelf_add(|kind, param| {
        state::with(|st| {
            let q = match kind.as_str() {
                "recently_added" => ShelfQuery::RecentlyAdded,
                "recently_released" => ShelfQuery::RecentlyReleased,
                "recently_played" => ShelfQuery::RecentlyPlayed,
                "most_played" => ShelfQuery::MostPlayed,
                "random" => ShelfQuery::Random,
                "favourites" => ShelfQuery::Favourites,
                "genre" => ShelfQuery::Genre { name: param.to_string() },
                "label" => ShelfQuery::Label { name: param.to_string() },
                "playlist" => match param.parse() {
                    Ok(id) => ShelfQuery::Playlist { id },
                    Err(_) => return,
                },
                _ => return,
            };
            st.settings.borrow_mut().shelves.push(ShelfConfig::new(q, settings::ShelfLayout::Row, 18));
            views::shelves_changed(st);
        });
    });
    a.on_shelves_reset(|| {
        state::with(views::reset_shelves);
    });
}
