//! A plugin's worker thread (`mp-plugin-<id>`). It loads the module, sends it `started`, then
//! waits on its channel for the next event or timer and calls the module with each in turn,
//! one at a time. It never polls: with no timer set it sleeps until it is sent something.
//!
//! Timers are the worker's own, [`MIN_TIMER_MS`] apart at the least so a plugin cannot keep an
//! idle app awake. Every other action is checked and handed to the app through
//! [`Output::Actions`]. A module that faults is not called again; the app hears
//! [`Output::Failed`] once.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use plugin_api::{API, Action, Event, Reply, label, valid_key};

use crate::{Instance, Output, Storage};

pub const MIN_TIMER_MS: u64 = 250;
pub const MAX_TIMERS: usize = 32;

enum Msg {
    Event(Event),
    Stop,
}

pub struct Worker {
    tx: Sender<Msg>,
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
    out: Out,
}

impl Worker {
    /// Starts the thread for plugin `id`. `out` is called on it, for everything the app is to
    /// do or know.
    pub fn start(id: &str, wasm: Vec<u8>, storage: Box<dyn Storage>, out: impl Fn(Output) + Send + Sync + 'static) -> std::io::Result<Worker> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let out: Out = Arc::new(out);
        let thread = std::thread::Builder::new().name(format!("mp-plugin-{id}")).spawn(move || run(&wasm, storage, rx, out))?;
        Ok(Worker { tx, thread: Some(thread) })
    }

    pub fn send(&self, event: Event) {
        let _ = self.tx.send(Msg::Event(event));
    }
}

impl Drop for Worker {
    /// Sends `stopping` and waits for the worker (an event under way ends within its fuel).
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Event(Event::Stopping));
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(wasm: &[u8], storage: Box<dyn Storage>, rx: Receiver<Msg>, out: Out) {
    let log = out.clone();
    let instance = match Instance::load(wasm, storage, move |level, text| log(Output::Log { level, text })) {
        Ok(i) => i,
        Err(f) => {
            out(Output::Failed(f));
            return out(Output::Stopped);
        }
    };
    let mut run = Run { instance, timers: BTreeMap::new(), out };
    let mut ok = run.event(&Event::Started { api: API });
    while ok {
        let msg = match run.timers.values().map(|t| t.next).min() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => rx.recv_deadline(at),
        };
        ok = match msg {
            Ok(Msg::Event(e)) => run.event(&e),
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => run.fire_timers(),
        };
    }
    (run.out)(Output::Stopped);
}

impl Run {
    /// Calls the module with one event and carries out its reply. False once it has faulted.
    fn event(&mut self, event: &Event) -> bool {
        let reply = self.instance.call(&serde_json::to_vec(event).expect("events serialize")).map_err(Output::Failed).and_then(|bytes| {
            Reply::parse(&bytes).map_err(|why| Output::Failed(crate::Fault::Crashed(why)))
        });
        match reply {
            Ok(reply) => {
                for (action, why) in reply.refused {
                    (self.out)(Output::Refused { action, why });
                }
                self.act(reply.actions);
                true
            }
            Err(failed) => {
                (self.out)(failed);
                false
            }
        }
    }

    fn act(&mut self, actions: Vec<Action>) {
        let mut for_app = Vec::new();
        for action in actions {
            match action {
                Action::SetTimer { id, after, every } => self.set_timer(id, after, every),
                Action::CancelTimer { id } => {
                    self.timers.remove(&id);
                }
                Action::Notify { text } if text.trim().is_empty() => (self.out)(Output::Refused { action: "notify".into(), why: "an empty message".into() }),
                Action::Notify { text } => for_app.push(Action::Notify { text: label(&text, 200) }),
            }
        }
        if !for_app.is_empty() {
            (self.out)(Output::Actions(for_app));
        }
    }

    fn set_timer(&mut self, id: String, after: u64, every: Option<u64>) {
        let refuse = |why: String| Output::Refused { action: "set_timer".into(), why };
        if !valid_key(&id) {
            return (self.out)(refuse("a timer ID that is not a key".into()));
        }
        if !self.timers.contains_key(&id) && self.timers.len() >= MAX_TIMERS {
            return (self.out)(refuse(format!("more than {MAX_TIMERS} timers")));
        }
        let ms = |v: u64| Duration::from_millis(v.max(MIN_TIMER_MS));
        self.timers.insert(id, Timer { next: Instant::now() + ms(after), every: every.map(ms) });
    }

    fn fire_timers(&mut self) -> bool {
        let now = Instant::now();
        let due: Vec<String> = self.timers.iter().filter(|(_, t)| t.next <= now).map(|(id, _)| id.clone()).collect();
        for id in due {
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
