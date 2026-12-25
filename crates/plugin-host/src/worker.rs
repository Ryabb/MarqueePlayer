//! A plugin's worker thread (`mp-plugin-<id>`). It loads the module, sends it `started`, then
//! waits on its channel for the next event or timer and calls the module with each in turn,
//! one at a time. It never polls: with no timer set it sleeps until it is sent something.
//!
//! Timers are the worker's own, [`MIN_TIMER_MS`] apart at the least so a plugin cannot keep an
//! idle app awake, and so are requests: checked ([`policy::check`]), at most [`MAX_IN_FLIGHT`]
//! at once with the rest waiting their turn, sent by the app's [`Net`], and answered as events.
//! Every other action is checked and handed to the app through
//! [`Output::Actions`]. A module that faults is not called again; the app hears
//! [`Output::Failed`] once.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use plugin_api::{API, Action, Event, HttpRequest, HttpResult, Network, Permissions, Reply, ServerInfo, label, valid_key};

use crate::module::Lines;
use crate::{Instance, Net, Output, Storage, policy};

pub const MIN_TIMER_MS: u64 = 250;
pub const MAX_TIMERS: usize = 32;
pub const MAX_IN_FLIGHT: usize = 8;
/// Requests waiting their turn, and answers to refused ones waiting to be told, at most: more
/// requests are refused, and not answered.
pub const MAX_QUEUED: usize = 256;
/// The bodies of the requests waiting their turn, at most, in bytes; more are refused.
pub const MAX_QUEUED_BODIES: usize = 8 * 1024 * 1024;
/// The `refused` events sent for one reply, at most: each is a call of its own.
pub const MAX_TOLD: usize = 8;

enum Msg {
    Event(Event),
    Server(Option<ServerInfo>),
    HttpDone(String, HttpResult),
    /// A request refused before it was sent, to answer.
    Refused(String, String),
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
}

pub struct Worker {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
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
    /// Refused requests whose answers are on their way.
    answers: usize,
    tx: Sender<Msg>,
    /// Set by [`Worker::stop`]: what is under way ends, and nothing more is begun.
    stop: Arc<AtomicBool>,
    out: Out,
    pages: Vec<String>,
    /// What the reply being carried out had refused, to tell the plugin.
    refusals: Vec<(String, String)>,
    /// The refusals logged this minute.
    lines: Lines,
}

impl Worker {
    /// Starts the thread. `out` is called on it, for everything the app is to do or know.
    pub fn start(setup: Setup, out: impl Fn(Output) + Send + Sync + 'static) -> std::io::Result<Worker> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (out, own): (Out, _) = (Arc::new(out), tx.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new().name(format!("mp-plugin-{}", setup.id)).spawn(move || run(setup, rx, own, out, stopped))?;
        Ok(Worker { tx, stop, thread: Some(thread) })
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

fn run(setup: Setup, rx: Receiver<Msg>, tx: Sender<Msg>, out: Out, stop: Arc<AtomicBool>) {
    let log = out.clone();
    let instance = match Instance::load(&setup.wasm, setup.storage, move |level, text| log(Output::Log { level, text })) {
        Ok(i) => i,
        Err(f) => {
            out(Output::Failed(f));
            return out(Output::Stopped);
        }
    };
    let mut run = Run { instance, timers: BTreeMap::new(), granted: setup.granted, server: None, net: setup.net, in_flight: 0, queued: VecDeque::new(), queued_bodies: 0, answers: 0, tx, stop, out, pages: setup.pages, refusals: Vec::new(), lines: Lines::default() };
    let mut ok = run.event(&Event::Started { api: API });
    while ok {
        let msg = match run.timers.values().map(|t| t.next).min() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => rx.recv_deadline(at),
        };
        if run.stopped() {
            break;
        }
        ok = match msg {
            Ok(Msg::Event(e)) if e.is_listening() && !run.granted.listening => true,
            Ok(Msg::Event(e)) if e.is_library() && !run.granted.library => true,
            Ok(Msg::Event(e)) if e.is_search() && !run.granted.search => true,
            Ok(Msg::Event(e)) => run.event(&e),
            Ok(Msg::Server(s)) => {
                run.server = s.as_ref().and_then(|s| s.url.as_deref()).and_then(|u| policy::authority(u).ok());
                let told = s.map(|s| ServerInfo { url: s.url.filter(|_| run.granted.network.contains(&Network::SignedInServer)), ..s });
                run.event(&Event::ServerChanged { server: told })
            }
            Ok(Msg::HttpDone(id, result)) => {
                run.in_flight -= 1;
                run.send_queued();
                run.event(&Event::HttpDone { id, result })
            }
            Ok(Msg::Refused(id, why)) => {
                run.answers -= 1;
                run.event(&Event::HttpDone { id, result: HttpResult::Refused { why } })
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => run.fire_timers(),
        };
    }
    if ok {
        run.event(&Event::Stopping);
    }
    (run.out)(Output::Stopped);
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
                self.act(reply.actions, matches!(event, Event::Pressed { .. } | Event::Submitted { .. }));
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

    /// `answering`: the reply is to a press or Enter of the user's in this plugin, the only
    /// answer that may open one of its pages.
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
                Action::Notify { text } if text.trim().is_empty() => self.refuse("notify", "an empty message".into()),
                Action::Notify { text } => for_app.push(Action::Notify { text: label(&text, 200) }),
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
            }
        }
        // Each replaces what was shown before, so only the last of each counts: a page's, an
        // artist's sections, Search's section; and one notice at most.
        let mut seen = BTreeSet::new();
        for_app.reverse();
        for_app.retain(|a| {
            seen.insert(match a {
                Action::ShowPage { page, .. } => (0, page.clone()),
                Action::ArrangeArtist { artist, .. } => (1, artist.clone()),
                Action::ShowSearch { .. } => (2, String::new()),
                Action::OpenPage { .. } => (4, String::new()),
                _ => (3, String::new()),
            })
        });
        for_app.reverse();
        if !for_app.is_empty() {
            (self.out)(Output::Actions(for_app));
        }
    }

    fn http(&mut self, req: HttpRequest) {
        let id = req.id.clone();
        let waiting = self.queued.len() + self.answers;
        let refused = match policy::check(req, &self.granted, self.server.as_deref()) {
            Ok(req) if self.in_flight < MAX_IN_FLIGHT => return self.send(req),
            Ok(_) if waiting >= MAX_QUEUED => format!("more than {MAX_QUEUED} requests waiting"),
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
            self.answers += 1;
            let _ = self.tx.send(Msg::Refused(id, refused));
        }
    }

    fn send(&mut self, req: HttpRequest) {
        self.in_flight += 1;
        let (tx, id) = (self.tx.clone(), req.id.clone());
        self.net.request(req, Box::new(move |result| {
            let _ = tx.send(Msg::HttpDone(id, result));
        }));
    }

    fn send_queued(&mut self) {
        while self.in_flight < MAX_IN_FLIGHT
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
            // From now, not from when it was due, so a slow event does not bunch the next ones up.
            match self.timers.get(&id).and_then(|t| t.every) {
                Some(every) => self.timers.get_mut(&id).expect("due").next = now + every,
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
