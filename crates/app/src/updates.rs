//! Settings > About > Updates (docs/features/settings.md, "Updates"): whether a newer release is published on the project's GitHub
//! page, and a way to open it. The app never downloads or installs anything itself: Open release
//! page shows the release in the browser, where the user picks the download for their edition.
//!
//! One request, `GET https://api.github.com/repos/<owner>/<repo>/releases/latest` (the repository
//! is `about::SOURCE`), with the client name `MarqueePlayer/<version>` and nothing else; GitHub
//! answers with the newest published release (never a draft or a pre-release). It is sent:
//!
//! - when the user clicks **Check now** in Settings > About (a page they open, in the README's terms);
//! - with **Check for updates automatically** on (off unless turned on): a few seconds after start
//!   (`LAUNCH`) and on an hourly tick whenever a day has gone since the last check (`due`). A newer
//!   version found this way is announced once, in the pill (`update_announced`).
//!
//! While a newer version is known (from either check, for the rest of the run), the navigation
//! pill shows a download button that opens the release page like About's Open release page; when
//! already up to date (or before checking), no update button is shown in the pill. A bench run
//! never asks GitHub itself: only the bench's stand-in (`set_bench_api`).
//!
//! The link opened is made here from the repository and the release's tag (`release_url`), never
//! taken from the answer. A development build compares by date only (`running`): a release
//! made the same day as the build is not offered to it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Timer, TimerMode};

use crate::AboutView;
use crate::state::{self, State};

/// The shortest time between two automatic checks.
const EVERY_SECS: u64 = 24 * 3600;
/// The check at each start, once the window is up and the library is read.
const LAUNCH: Duration = Duration::from_secs(5);
/// How often the automatic check looks whether a day has gone by.
const TICK: Duration = Duration::from_secs(3600);
const TIMEOUT_MS: u32 = 15_000;
/// A check that was clicked shows as checking (the pill's icon spinning) at least this long, so
/// a quick answer does not just flicker.
const MIN_SPIN: Duration = Duration::from_millis(700);
pub(crate) const API: &str = "https://api.github.com";

/// A version as numbers: year, month, day, that day's count.
pub type Version = [u32; 4];

/// The newest published release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// "2026.12.3.1".
    pub version: String,
    /// Its page on GitHub, made from the repository and the tag.
    pub url: String,
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A newer release than this one.
    Newer(Release),
    /// This is the newest release (or a newer build).
    Current,
    /// No release published yet.
    NoRelease,
    /// GitHub could not be reached, or refused (`Failure`).
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No connection, a timeout.
    Network,
    /// Any other answer: too many requests (403, 429), a server error, an answer not understood.
    Answer,
}

/// What About shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Shown {
    /// Not checked during this run.
    #[default]
    Never,
    Checking,
    Done(Outcome),
}

thread_local! {
    static SHOWN: RefCell<Shown> = const { RefCell::new(Shown::Never) };
    /// A check is on its way (a second click waits for it).
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// When the clicked check started (`MIN_SPIN`).
    static STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static TIMER: RefCell<Option<Timer>> = const { RefCell::new(None) };
}

// ---- versions ------------------------------------------------------------------------------

/// "2026.12.3.1" or "v2026.12.3.1" as numbers; None for anything else.
pub fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim();
    let s = s.strip_prefix('v').unwrap_or(s);
    let mut parts = s.split('.');
    let mut v = [0u32; 4];
    for slot in &mut v {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().ok()?;
    }
    (parts.next().is_none() && v[1] >= 1 && v[1] <= 12 && v[2] >= 1 && v[2] <= 31 && v[3] >= 1).then_some(v)
}

/// A version this build counts as: a release's own number, or for a development build
/// ("2026.11.30-dev") its date with every count of that day (a release made the same day is not
/// newer). None for a build without a date.
pub fn running(version: &str) -> Option<Version> {
    if let Some(date) = version.strip_suffix("-dev") {
        let mut parts = date.split('.');
        let mut v = [0u32; 4];
        for slot in &mut v[..3] {
            *slot = parts.next()?.parse().ok()?;
        }
        v[3] = u32::MAX;
        return parts.next().is_none().then_some(v);
    }
    parse_version(version)
}

/// "OffbeatDX/MarqueePlayer" from the repository's address; None for one not on GitHub.
pub fn repository(source: &str) -> Option<String> {
    let rest = source.trim().strip_prefix("https://github.com/")?.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    match rest.split_once('/') {
        Some((owner, repo)) if ok(owner) && ok(repo) => Some(format!("{owner}/{repo}")),
        _ => None,
    }
}

/// What the app asks GitHub (`root` is `API`, or a stand-in in tests).
pub fn api_url(root: &str, repo: &str) -> String {
    format!("{}/repos/{repo}/releases/latest", root.trim_end_matches('/'))
}

/// The release's page, from the repository and the tag alone.
pub fn release_url(repo: &str, tag: &str) -> String {
    format!("https://github.com/{repo}/releases/tag/{tag}")
}

/// GitHub's answer, read: what it means for a build at `current`.
pub fn read_answer(status: u16, body: &str, repo: &str, current: Option<Version>) -> Outcome {
    match status {
        200 => {}
        // No release published (drafts do not count).
        404 => return Outcome::NoRelease,
        _ => return Outcome::Failed(Failure::Answer),
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else { return Outcome::Failed(Failure::Answer) };
    let Some(tag) = json.get("tag_name").and_then(|t| t.as_str()) else { return Outcome::Failed(Failure::Answer) };
    // A tag that is not a version (not one `release.yml` makes): nothing to offer.
    let Some(latest) = parse_version(tag) else { return Outcome::Failed(Failure::Answer) };
    let flagged = |k: &str| json.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    if flagged("draft") || flagged("prerelease") {
        return Outcome::NoRelease;
    }
    if current.is_some_and(|c| latest <= c) {
        return Outcome::Current;
    }
    let version = format!("{}.{}.{}.{}", latest[0], latest[1], latest[2], latest[3]);
    Outcome::Newer(Release { version, url: release_url(repo, tag.trim()) })
}

/// Ask GitHub (blocking: a thread of its own).
pub fn fetch(root: &str, repo: &str, agent: &str, current: Option<Version>) -> Outcome {
    let url = api_url(root, repo);
    let headers = ["Accept: application/vnd.github+json", "X-GitHub-Api-Version: 2022-11-28"];
    let req = http_client::Request { method: "GET", url: &url, headers: &headers, body: &[], user_agent: agent, timeout_ms: TIMEOUT_MS };
    match http_client::request(&req) {
        Ok(r) => read_answer(r.status, &r.body, repo, current),
        Err(e) => {
            log::info!("updates: GitHub not reached ({e})");
            Outcome::Failed(Failure::Network)
        }
    }
}

/// An automatic check is due: on, and a day gone since the last (or a clock set back).
pub fn due(on: bool, last: u64, now: u64) -> bool {
    on && (now < last || now - last >= EVERY_SECS)
}

/// Where the request goes: GitHub, or a stand-in (`MP_UPDATES_API`, or one the bench sets).
pub(crate) fn api_root() -> String {
    #[cfg(feature = "bench")]
    if let Some(root) = BENCH_API.lock().ok().and_then(|g| g.clone()) {
        return root;
    }
    crate::test_override("MP_UPDATES_API").unwrap_or_else(|| API.into())
}

#[cfg(feature = "bench")]
static BENCH_API: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The bench's stand-in for GitHub (`bench/about.rs`), or None for `api_root`'s usual answer.
#[cfg(feature = "bench")]
pub fn set_bench_api(root: Option<String>) {
    if let Ok(mut g) = BENCH_API.lock() {
        *g = root;
    }
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

// ---- the app -------------------------------------------------------------------------------

/// The check after start (when the automatic check is on and due), then the hourly look at
/// whether another is due. Call once, with the settings loaded.
pub fn install(st: &Rc<State>) {
    show(st);
    Timer::single_shot(LAUNCH, || {
        state::with(check_if_due);
        let t = Timer::default();
        t.start(TimerMode::Repeated, TICK, || {
            state::with(check_if_due);
        });
        TIMER.with(|c| *c.borrow_mut() = Some(t));
    });
}

fn check_if_due(st: &Rc<State>) {
    crate::plugins::update::check_if_due(st);
    let (on, last) = {
        let s = st.settings.borrow();
        (s.update_check, s.update_checked_at)
    };
    if due(on, last, now_secs()) {
        start(st, true);
    }
}

/// Check for updates, clicked.
pub fn check_now(st: &Rc<State>) {
    start(st, false);
}

fn start(st: &Rc<State>, automatic: bool) {
    if BUSY.with(Cell::get) {
        return;
    }
    let Some(repo) = repository(crate::about::SOURCE) else {
        log::warn!("updates: no GitHub repository in Cargo.toml; nothing to ask");
        return;
    };
    let root = api_root();
    if crate::bench_run() && root == API {
        log::info!("bench run: GitHub not asked about updates");
        return;
    }
    BUSY.with(|b| b.set(true));
    if !automatic {
        STARTED.with(|s| s.set(Some(Instant::now())));
        set(st, Shown::Checking);
    }
    let agent = crate::about::agent();
    let current = running(crate::about::VERSION);
    std::thread::Builder::new()
        .name("mp-updates".into())
        .spawn(move || {
            let outcome = fetch(&root, &repo, &agent, current);
            state::post(move |st| done(st, automatic, outcome));
        })
        .map_err(|e| {
            log::warn!("updates: cannot start the check: {e}");
            BUSY.with(|b| b.set(false));
            STARTED.with(|s| s.set(None));
            if !automatic {
                set(st, Shown::Done(Outcome::Failed(Failure::Answer)));
            }
        })
        .ok();
}

/// The answer: shown once a clicked check has spun for `MIN_SPIN`.
fn done(st: &Rc<State>, automatic: bool, outcome: Outcome) {
    let spun = STARTED.with(|s| s.take()).map_or(MIN_SPIN, |t| t.elapsed());
    if !automatic && spun < MIN_SPIN {
        Timer::single_shot(MIN_SPIN - spun, move || {
            state::with(|st| finish(st, automatic, outcome));
        });
        return;
    }
    finish(st, automatic, outcome);
}

fn finish(st: &Rc<State>, automatic: bool, outcome: Outcome) {
    BUSY.with(|b| b.set(false));
    if !matches!(outcome, Outcome::Failed(Failure::Network)) {
        st.settings.borrow_mut().update_checked_at = now_secs();
        st.save_settings_soon();
    }
    match &outcome {
        Outcome::Newer(r) => log::info!("updates: {} is available", r.version),
        Outcome::Current => log::info!("updates: this is the latest release"),
        Outcome::NoRelease => log::info!("updates: no release published"),
        Outcome::Failed(f) => log::info!("updates: check failed ({f:?})"),
    }
    if automatic {
        // An automatic check that failed says nothing, and leaves what About shows.
        let Outcome::Newer(r) = &outcome else {
            if !matches!(outcome, Outcome::Failed(_)) {
                set(st, Shown::Done(outcome));
            }
            return;
        };
        let new = st.settings.borrow().update_announced != r.version;
        if new {
            st.settings.borrow_mut().update_announced = r.version.clone();
            st.save_settings_soon();
            crate::views::flash_long(st, &tr!("Marquee Player {} is available: see Settings > About", r.version));
        }
        set(st, Shown::Done(outcome));
        return;
    }
    // If the user left About while the check ran, flash the answer in the pill.
    let shown = Shown::Done(outcome);
    if st.history.borrow().current != crate::nav::Route::Settings(crate::settings::nav::ABOUT) {
        crate::views::flash_long(st, &said(&shown).1);
    }
    set(st, shown);
}

fn set(st: &Rc<State>, shown: Shown) {
    SHOWN.with(|s| *s.borrow_mut() = shown);
    show(st);
}

/// Open release page, or the navigation pill's download button, clicked.
pub fn open(st: &Rc<State>) {
    let url = SHOWN.with(|s| match &*s.borrow() {
        Shown::Done(Outcome::Newer(r)) => Some(r.url.clone()),
        _ => None,
    });
    let Some(url) = url else { return };
    if crate::bench_run() {
        log::info!("bench run: the release page {url} was not opened");
        return;
    }
    if !crate::platform::shell::open_url(&url) {
        crate::views::flash(st, &tr!("Could not open the browser"));
    }
}

/// Check for updates automatically, switched.
pub fn toggle_automatic(st: &Rc<State>) {
    let on = {
        let mut s = st.settings.borrow_mut();
        s.update_check = !s.update_check;
        s.update_check
    };
    st.save_settings_soon();
    show(st);
    if on {
        check_if_due(st);
    }
}

/// What About's Updates card says: its state ("", "checking", "current", "available",
/// "failed"), the line under it, and the switch. Again on a language change.
pub fn show(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let v = app.global::<AboutView>();
    let shown = SHOWN.with(|s| s.borrow().clone());
    let (state, line) = said(&shown);
    let version = match &shown {
        Shown::Done(Outcome::Newer(r)) => r.version.clone(),
        _ => String::new(),
    };
    v.set_update_state(state.into());
    v.set_update_version(version.into());
    v.set_update_line(line.into());
    v.set_update_auto(st.settings.borrow().update_check);
}

/// What About says for `shown`: its state for the markup, and the line.
fn said(shown: &Shown) -> (&'static str, String) {
    match shown {
        Shown::Never => ("", String::new()),
        Shown::Checking => ("checking", tr!("Checking\u{2026}")),
        Shown::Done(Outcome::Newer(r)) => ("available", tr!("Version {} is available.", r.version)),
        Shown::Done(Outcome::Current) => ("current", tr!("You have the latest version.")),
        Shown::Done(Outcome::NoRelease) => ("current", tr!("No release has been published yet.")),
        Shown::Done(Outcome::Failed(Failure::Network)) => ("failed", tr!("Could not reach GitHub. Try again later.")),
        Shown::Done(Outcome::Failed(Failure::Answer)) => ("failed", tr!("GitHub did not give an answer the app understands. Try again later.")),
    }
}
