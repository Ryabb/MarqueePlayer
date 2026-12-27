//! A plugin's worker thread (`mp-plugin-<id>`). It loads the module, sends it `started`, then
//! waits on its channel for the next event or timer and calls the module with each in turn,
//! one at a time. It never polls: with no timer set it sleeps until it is sent something.
//!
//! Timers are the worker's own, [`MIN_TIMER_MS`] apart at the least so a plugin cannot keep an
//! idle app awake, and so are requests: checked ([`policy::check`]), at most [`MAX_IN_FLIGHT`]
//! at once with the rest waiting their turn, sent by the app's [`Net`], and answered as events.
//! A request is answered no sooner than [`MIN_TIMER_MS`] after it was made (one refused before
//! it is sent, or one that fails at once, would be answered straight away), and [`MAX_TOLD`]
//! such held answers at most each [`MIN_TIMER_MS`], so a plugin cannot keep itself busy by
//! answering each answer with another request.
//! Every other action is checked and handed to the app through
//! [`Output::Actions`]. A module that faults is not called again; the app hears
//! [`Output::Failed`] once. A plugin that falls [`MAX_BEHIND`] of the app's events behind
//! misses those after them until it catches up.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use plugin_api::{API, Action, Event, HttpRequest, HttpResult, Network, Permissions, Reply, ServerInfo, label, valid_key};

use crate::module::Lines;
use crate::{Fault, Instance, Net, Output, Storage, policy};

pub const MIN_TIMER_MS: u64 = 250;
pub const MAX_TIMERS: usize = 32;
pub const MAX_IN_FLIGHT: usize = 8;
/// Requests waiting their turn, and answers to refused ones waiting to be told, at most: more
/// requests are refused, and not answered.
pub const MAX_QUEUED: usize = 256;
/// The bodies of the requests waiting their turn, at most, in bytes; more are refused.
pub const MAX_QUEUED_BODIES: usize = 8 * 1024 * 1024;
/// No request is sent while the answers not yet told hold more than this, in bytes.
pub const MAX_HELD_BODIES: usize = 32 * 1024 * 1024;
/// The `refused` events sent for one reply, at most: each is a call of its own.
pub const MAX_TOLD: usize = 8;
/// One `queue_add` at most this often, and none while the last is not answered.
pub const MIN_ADD_MS: u64 = 1000;
/// The app's events waiting for a plugin, at most: one that is slower than they come misses
/// what comes after, but for the answers to what it did (`queue_added`, `refused`).
pub const MAX_BEHIND: usize = 256;

enum Msg {
    Event(Event),
    Server(Option<ServerInfo>),
    /// A request's answer, and when it was sent.
    HttpDone(String, HttpResult, Instant),
    Stop,
}

/// What a worker starts with.
pub struct Setup {
    pub id: String,
    pub wasm: Vec<u8>,
    pub storage: Box<dyn Storage>,
    /// What the user allowed, which may be less than the manifest asks.
    pub granted: Permissions,
    pub net: Arc<dyn Net>,
    /// The IDs of its manifest's pages, the only ones `show_page` may name.
    pub pages: Vec<String>,
    /// The IDs of its manifest's buttons, the only ones `set_control` may name.
    pub controls: Vec<String>,
}

pub struct Worker {
    tx: Sender<Msg>,
    /// The app's events waiting (`MAX_BEHIND`), and those left out since the worker last said so.
    behind: Arc<(AtomicUsize, AtomicUsize)>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    granted: Permissions,
}

struct Timer {
    next: Instant,
    every: Option<Duration>,
}

type Out = Arc<dyn Fn(Output) + Send + Sync>;

struct Run {
    instance: Instance,
    timers: BTreeMap<String, Timer>,
    granted: Permissions,
    server: Option<String>,
    net: Arc<dyn Net>,
    in_flight: usize,
    queued: VecDeque<HttpRequest>,
    /// The bytes of their bodies.
    queued_bodies: usize,
    /// Answers held back, in order of when each is to be told: of requests refused before they
    /// were sent, and of those answered sooner than [`MIN_TIMER_MS`] after they were.
    answers: VecDeque<(Instant, String, HttpResult)>,
    /// The bytes of their bodies.
    held_bodies: usize,
    tx: Sender<Msg>,
    /// Set by [`Worker::stop`]: what is under way ends, and nothing more is begun.
    stop: Arc<AtomicBool>,
    out: Out,
    pages: Vec<String>,
    controls: Vec<String>,
    /// What the reply being carried out had refused, to tell the plugin.
    refusals: Vec<(String, String)>,
    /// The refusals logged this minute.
    lines: Lines,
    /// When the last `queue_add` went to the app, and whether it is still to be answered.
    added: Option<(Instant, bool)>,
}

impl Worker {
    /// Starts the thread. `out` is called on it, for everything the app is to do or know.
    pub fn start(setup: Setup, out: impl Fn(Output) + Send + Sync + 'static) -> std::io::Result<Worker> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (out, own): (Out, _) = (Arc::new(out), tx.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, behind) = (stop.clone(), Arc::new((AtomicUsize::new(0), AtomicUsize::new(0))));
        let (waiting, granted) = (behind.clone(), setup.granted.clone());
        let thread = std::thread::Builder::new().name(format!("mp-plugin-{}", setup.id)).spawn(move || {
            // A fault of the app's own on this thread (the panic is logged as any is) still
            // ends the run as the app expects: failed, then stopped.
            let told = out.clone();
            if catch_unwind(AssertUnwindSafe(|| run(setup, rx, own, out, stopped, waiting))).is_err() {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    told(Output::Failed(Fault::Crashed("the app's plugin host failed".into())));
                    told(Output::Stopped);
                }));
            }
        })?;
        Ok(Worker { tx, behind, stop, thread: Some(thread), granted })
    }

    /// Tells the worker to stop without waiting for it: what is still queued is left, as are
    /// the timers due and the refusals still to tell; requests in the reply under way are not
    /// sent. The module is sent `stopping` (after the call under way, which ends within its
    /// fuel), and the app hears [`Output::Stopped`]. Dropping the worker then waits for that.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Stop);
    }

    pub fn send(&self, event: Event) {
        // What the plugin is not allowed is left out here, so it takes none of the room the
        // user's presses need.
        if !allowed(&event, &self.granted) {
            return;
        }
        if counted(&event) && self.behind.0.fetch_add(1, Ordering::Relaxed) >= MAX_BEHIND {
            self.behind.0.fetch_sub(1, Ordering::Relaxed);
            self.behind.1.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let _ = self.tx.send(Msg::Event(event));
    }

    /// Signed in to `server` (with its address), or signed out: the plugin is told, with the
    /// address only if it was allowed `$server`, which then reaches that host.
    pub fn server_changed(&self, server: Option<ServerInfo>) {
        let _ = self.tx.send(Msg::Server(server));
    }
}

impl Drop for Worker {
    /// [`Worker::stop`], and waits for the worker.
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Whether `e` counts towards `MAX_BEHIND`: not an answer to what the plugin did, which it may
/// be waiting for.
/// Whether a plugin allowed `granted` is told `e`.
fn allowed(e: &Event, granted: &Permissions) -> bool {
    !(e.is_listening() && !granted.listening || e.is_library() && !granted.library || e.is_search() && !granted.search || e.is_queue() && !granted.queue)
}

fn counted(e: &Event) -> bool {
    !matches!(e, Event::QueueAdded { .. } | Event::Refused { .. })
}

fn run(setup: Setup, rx: Receiver<Msg>, tx: Sender<Msg>, out: Out, stop: Arc<AtomicBool>, behind: Arc<(AtomicUsize, AtomicUsize)>) {
    let log = out.clone();
    let instance = match Instance::load(&setup.wasm, setup.storage, move |level, text| log(Output::Log { level, text })) {
        Ok(i) => i,
        Err(f) => {
            out(Output::Failed(f));
            return out(Output::Stopped);
        }
    };
    let mut run = Run { instance, timers: BTreeMap::new(), granted: setup.granted, server: None, net: setup.net, in_flight: 0, queued: VecDeque::new(), queued_bodies: 0, answers: VecDeque::new(), held_bodies: 0, tx, stop, out, pages: setup.pages, controls: setup.controls, refusals: Vec::new(), lines: Lines::default(), added: None };
    let mut ok = run.event(&Event::Started { api: API });
    while ok {
        let next = run.timers.values().map(|t| t.next).chain(run.answers.front().map(|a| a.0)).chain(run.instance.storage_due()).min();
        let msg = match next {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            // Events coming without a pause would keep the deadline from ever passing.
            Some(at) if at <= Instant::now() => Err(RecvTimeoutError::Timeout),
            Some(at) => rx.recv_deadline(at),
        };
        if run.stopped() {
            break;
        }
        if let Ok(Msg::Event(e)) = &msg
            && counted(e)
        {
            behind.0.fetch_sub(1, Ordering::Relaxed);
            let left_out = behind.1.swap(0, Ordering::Relaxed);
            if left_out > 0 {
                (run.out)(Output::Log { level: log::Level::Warn, text: format!("{left_out} of the app's events left out: it was {MAX_BEHIND} behind") });
            }
        }
        ok = match msg {
            Ok(Msg::Event(e)) if !allowed(&e, &run.granted) => true,
            Ok(Msg::Event(e)) => {
                // The app's answer to its `queue_add`: another may follow.
                let answer = match &e {
                    Event::QueueAdded { .. } => true,
                    Event::Refused { action, .. } => action == "queue_add",
                    _ => false,
                };
                if answer && let Some((_, waiting)) = &mut run.added {
                    *waiting = false;
                }
                run.event(&e)
            }
            Ok(Msg::Server(s)) => {
                run.server = s.as_ref().and_then(|s| s.url.as_deref()).and_then(|u| policy::authority(u).ok());
                run.check_queued();
                let told = s.map(|s| ServerInfo { url: s.url.filter(|_| run.granted.network.contains(&Network::SignedInServer)), ..s });
                run.event(&Event::ServerChanged { server: told })
            }
            Ok(Msg::HttpDone(id, result, sent)) => {
                run.in_flight -= 1;
                run.hold(sent + Duration::from_millis(MIN_TIMER_MS), id, result);
                let ok = run.answer_held();
                run.send_queued();
                ok
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                run.instance.flush_storage();
                let ok = run.answer_held();
                run.send_queued();
                ok && run.fire_timers()
            }
        };
    }
    if ok {
        run.event(&Event::Stopping);
    }
    (run.out)(Output::Stopped);
}

/// Of what is for the app, the last of each that replaces what was shown before: a page's, an
/// artist's sections, Search's section, a button's state; and one notice, one page to open, one
/// `queue_add` and one `queue_play` at most. The rest keep their order.
pub fn keep_last(actions: &mut Vec<Action>) {
    let mut seen = BTreeSet::new();
    actions.reverse();
    actions.retain(|a| {
        seen.insert(match a {
            Action::ShowPage { page, .. } => (0, page.clone()),
            Action::ArrangeArtist { artist, .. } => (1, artist.clone()),
            Action::ShowSearch { .. } => (2, String::new()),
            Action::OpenPage { .. } => (4, String::new()),
            Action::QueueAdd { .. } => (5, String::new()),
            Action::QueuePlay { .. } => (6, String::new()),
            Action::SetControl { id, .. } => (7, id.clone()),
            _ => (3, String::new()),
        })
    });
    actions.reverse();
}

/// The bytes an answer held back keeps.
fn held(result: &HttpResult) -> usize {
    if let HttpResult::Ok { body, .. } = result { body.len() } else { 0 }
}

fn body_len(req: &HttpRequest) -> usize {
    req.body.as_ref().map_or(0, String::len)
}

impl Run {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Calls the module with one event and carries out its reply. False once it has faulted.
    /// Once the worker is told to stop, what the call refused is not told.
    fn event(&mut self, event: &Event) -> bool {
        let reply = self.instance.call(&serde_json::to_vec(event).expect("events serialize")).map_err(Output::Failed).and_then(|bytes| {
            Reply::parse(&bytes).map_err(|why| Output::Failed(crate::Fault::Crashed(why)))
        });
        match reply {
            Ok(reply) => {
                for (action, why) in reply.refused {
                    self.refuse(&action, why);
                }
                self.act(reply.actions, matches!(event, Event::Pressed { .. } | Event::Submitted { .. } | Event::MenuChosen { .. } | Event::SongsChosen { .. }));
                // Told, but not of what its answer to being told had refused: that could go on.
                let refusals = std::mem::take(&mut self.refusals);
                if matches!(event, Event::Refused { .. } | Event::Stopping) {
                    return true;
                }
                refusals.into_iter().take(MAX_TOLD).all(|(action, why)| self.stopped() || self.event(&Event::Refused { action, why }))
            }
            Err(failed) => {
                (self.out)(failed);
                false
            }
        }
    }

    /// Logged, and kept to tell the plugin once its reply is carried out.
    fn refuse(&mut self, action: &str, why: String) {
        self.note(action, &why);
        self.refusals.push((action.into(), why));
    }

    /// Logged only, within the lines a minute may have: a request, which `http_done` answers.
    fn note(&mut self, action: &str, why: &str) {
        let out = &self.out;
        if self.lines.take(|over| out(Output::Log { level: log::Level::Warn, text: over })) {
            out(Output::Refused { action: action.into(), why: why.into() });
        }
    }

    /// `answering`: the reply is to a press or Enter of the user's in this plugin, or to an
    /// entry of its chosen in a menu: the only answer that may open one of its pages or play
    /// songs.
    fn act(&mut self, actions: Vec<Action>, answering: bool) {
        let mut for_app = Vec::new();
        for action in actions {
            match action {
                Action::Http(_) if self.stopped() => {}
                Action::Http(req) => self.http(req),
                Action::SetTimer { id, after, every } => self.set_timer(id, after, every),
                Action::CancelTimer { id } => {
                    self.timers.remove(&id);
                }
                Action::Notify { text } => match label(&text, 200) {
                    text if text.trim().is_empty() => self.refuse("notify", "an empty message".into()),
                    text => for_app.push(Action::Notify { text }),
                },
                Action::ShowPage { page, .. } if !self.pages.contains(&page) => self.refuse("show_page", format!("its manifest has no page {:?}", label(&page, 64))),
                Action::ShowPage { page, mut children } => match plugin_api::ui::prepare(&mut children) {
                    Ok(()) => for_app.push(Action::ShowPage { page, children }),
                    Err(why) => self.refuse("show_page", why),
                },
                Action::OpenPage { page } if !self.pages.contains(&page) => self.refuse("open_page", format!("its manifest has no page {:?}", label(&page, 64))),
                Action::OpenPage { .. } if !answering => self.refuse("open_page", "only in answer to a press or Enter on one of its pages".into()),
                Action::OpenPage { page } => for_app.push(Action::OpenPage { page }),
                Action::ArrangeArtist { .. } if !self.granted.library => self.refuse("arrange_artist", "not allowed the library".into()),
                Action::ArrangeArtist { artist, mut sections } => match plugin_api::message::prepare_groups(&mut sections) {
                    Ok(()) => for_app.push(Action::ArrangeArtist { artist, sections }),
                    Err(why) => self.refuse("arrange_artist", why),
                },
                Action::ShowSearch { .. } if !self.granted.search => self.refuse("show_search", "not allowed to see searches".into()),
                Action::ShowSearch { query, mut children } => match plugin_api::ui::prepare(&mut children) {
                    Ok(()) => for_app.push(Action::ShowSearch { query, children }),
                    Err(why) => self.refuse("show_search", why),
                },
                Action::QueueAdd { .. } if !self.granted.queue => self.refuse("queue_add", "not allowed the queue".into()),
                Action::QueueAdd { .. } if self.added.is_some_and(|(_, waiting)| waiting) => self.refuse("queue_add", "the last is not answered yet".into()),
                Action::QueueAdd { .. } if self.added.is_some_and(|(at, _)| at.elapsed() < Duration::from_millis(MIN_ADD_MS)) => self.refuse("queue_add", "at most one a second".into()),
                Action::QueueAdd { queue, mut remote_ids } => match plugin_api::message::prepare_remote_ids(&mut remote_ids) {
                    Ok(()) => {
                        self.added = Some((Instant::now(), true));
                        for_app.push(Action::QueueAdd { queue, remote_ids });
                    }
                    Err(why) => self.refuse("queue_add", why),
                },
                Action::SetControl { id, .. } if !self.controls.contains(&id) => self.refuse("set_control", format!("its manifest has no button {:?}", label(&id, 64))),
                Action::SetControl { id, on } => for_app.push(Action::SetControl { id, on }),
                Action::QueuePlay { .. } if !self.granted.queue => self.refuse("queue_play", "not allowed the queue".into()),
                Action::QueuePlay { .. } if !answering => self.refuse("queue_play", "only in answer to a press or Enter on one of its pages".into()),
                Action::QueuePlay { mut remote_ids } => match plugin_api::message::prepare_remote_ids(&mut remote_ids) {
                    Ok(()) => for_app.push(Action::QueuePlay { remote_ids }),
                    Err(why) => self.refuse("queue_play", why),
                },
            }
        }
        keep_last(&mut for_app);
        if !for_app.is_empty() {
            (self.out)(Output::Actions(for_app));
        }
    }

    fn http(&mut self, req: HttpRequest) {
        let id = req.id.clone();
        let waiting = self.queued.len() + self.answers.len();
        // The answers not yet told count as waiting, so one sent at once does not pass them.
        let refused = match policy::check(req, &self.granted, self.server.as_deref()) {
            Ok(_) if waiting >= MAX_QUEUED => format!("more than {MAX_QUEUED} requests waiting"),
            Ok(_) if self.held_bodies > MAX_HELD_BODIES => format!("more than {} MiB of answers waiting to be told", MAX_HELD_BODIES / (1024 * 1024)),
            Ok(req) if self.in_flight < MAX_IN_FLIGHT => return self.send(req),
            Ok(req) if self.queued_bodies + body_len(&req) > MAX_QUEUED_BODIES => format!("more than {} MiB of requests waiting", MAX_QUEUED_BODIES / (1024 * 1024)),
            Ok(req) => {
                self.queued_bodies += body_len(&req);
                return self.queued.push_back(req);
            }
            Err(why) => why,
        };
        self.note("http", &refused);
        // Answered too, so the plugin is not left waiting, unless the answer would be one more
        // than may wait.
        if waiting < MAX_QUEUED {
            self.hold(Instant::now() + Duration::from_millis(MIN_TIMER_MS), id, HttpResult::Refused { why: refused });
        }
    }

    /// The requests waiting their turn checked again, when the server `$server` means has
    /// changed: those it no longer allows are refused, and answered so.
    fn check_queued(&mut self) {
        self.queued_bodies = 0;
        for req in std::mem::take(&mut self.queued) {
            let id = req.id.clone();
            match policy::check(req, &self.granted, self.server.as_deref()) {
                Ok(req) => {
                    self.queued_bodies += body_len(&req);
                    self.queued.push_back(req);
                }
                Err(why) => {
                    self.note("http", &why);
                    self.hold(Instant::now() + Duration::from_millis(MIN_TIMER_MS), id, HttpResult::Refused { why });
                }
            }
        }
    }

    /// An answer to tell at `due`, after those due sooner.
    fn hold(&mut self, due: Instant, id: String, result: HttpResult) {
        self.held_bodies += held(&result);
        let at = self.answers.partition_point(|a| a.0 <= due);
        self.answers.insert(at, (due, id, result));
    }

    /// Tells the plugin the answers that are due, [`MAX_TOLD`] at most; the rest wait
    /// [`MIN_TIMER_MS`] more. False once it has faulted.
    fn answer_held(&mut self) -> bool {
        for _ in 0..MAX_TOLD {
            if self.stopped() || self.answers.front().is_none_or(|a| a.0 > Instant::now()) {
                return true;
            }
            let (_, id, result) = self.answers.pop_front().expect("one is due");
            self.held_bodies -= held(&result);
            if !self.event(&Event::HttpDone { id, result }) {
                return false;
            }
        }
        let later = Instant::now() + Duration::from_millis(MIN_TIMER_MS);
        for answer in &mut self.answers {
            answer.0 = answer.0.max(later);
        }
        true
    }

    fn send(&mut self, req: HttpRequest) {
        self.in_flight += 1;
        let (tx, id, sent) = (self.tx.clone(), req.id.clone(), Instant::now());
        self.net.request(req, Box::new(move |result| {
            let _ = tx.send(Msg::HttpDone(id, result, sent));
        }));
    }

    /// Those waiting their turn sent, while fewer are out than may be, and the answers not yet
    /// told hold no more than [`MAX_HELD_BODIES`].
    fn send_queued(&mut self) {
        while self.in_flight < MAX_IN_FLIGHT
            && self.held_bodies <= MAX_HELD_BODIES
            && let Some(req) = self.queued.pop_front()
        {
            self.queued_bodies -= body_len(&req);
            self.send(req);
        }
    }

    fn set_timer(&mut self, id: String, after: u64, every: Option<u64>) {
        if !valid_key(&id) {
            return self.refuse("set_timer", "a timer ID that is not a key".into());
        }
        if !self.timers.contains_key(&id) && self.timers.len() >= MAX_TIMERS {
            return self.refuse("set_timer", format!("more than {MAX_TIMERS} timers"));
        }
        let ms = |v: u64| Duration::from_millis(v.max(MIN_TIMER_MS));
        self.timers.insert(id, Timer { next: Instant::now() + ms(after), every: every.map(ms) });
    }

    fn fire_timers(&mut self) -> bool {
        let now = Instant::now();
        let due: Vec<String> = self.timers.iter().filter(|(_, t)| t.next <= now).map(|(id, _)| id.clone()).collect();
        for id in due {
            if self.stopped() {
                return true;
            }
            // One an earlier timer's event cancelled, or set again for later, is not due now.
            let Some(t) = self.timers.get_mut(&id).filter(|t| t.next <= now) else { continue };
            // From now, not from when it was due, so a slow event does not bunch the next ones up.
            match t.every {
                Some(every) => t.next = now + every,
                None => {
                    self.timers.remove(&id);
                }
            }
            if !self.event(&Event::Timer { id }) {
                return false;
            }
        }
        true
    }
}
