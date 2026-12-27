use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use plugin_api::{Action, Event, HttpRequest, HttpResult, Network, Permissions, ServerInfo, TrackInfo};
use plugin_host::{Done, Fault, LOG_LINES, MAX_BEHIND, MAX_HELD_BODIES, MAX_IN_FLIGHT, MAX_QUEUED, MAX_QUEUED_BODIES, MAX_TIMERS, MAX_TOLD, Net, Output, Setup, Worker};

use crate::guests::{LOG, echo, guest};
use crate::module::Values;

/// Answers every request with 200 and its URL as the body, and keeps what it was sent.
#[derive(Default)]
struct FakeNet(Mutex<Vec<HttpRequest>>);

impl Net for FakeNet {
    fn request(&self, req: HttpRequest, done: Done) {
        let body = req.url.clone();
        self.0.lock().unwrap().push(req);
        std::thread::spawn(move || done(HttpResult::Ok { status: 200, headers: Default::default(), body }));
    }
}

/// Holds every answer until told.
#[derive(Default)]
struct Held(Mutex<Vec<Done>>);

impl Net for Held {
    fn request(&self, _: HttpRequest, done: Done) {
        self.0.lock().unwrap().push(done);
    }
}

fn start_with(wasm: Vec<u8>, net: Arc<dyn Net>) -> (Worker, Receiver<Output>) {
    let (tx, rx) = crossbeam_channel::unbounded();
    let granted = Permissions { network: vec![Network::Host("api.example.com".into()), Network::SignedInServer], ..Default::default() };
    let setup = Setup { id: "test".into(), wasm, storage: Box::new(Values::default()), granted, net, pages: vec!["picks".into()], controls: vec![] };
    let w = Worker::start(setup, move |o| {
        let _ = tx.send(o);
    }).unwrap();
    (w, rx)
}

fn start(wasm: Vec<u8>) -> (Worker, Receiver<Output>) {
    start_with(wasm, Arc::new(FakeNet::default()))
}

/// What the worker hands the app until `until` holds for one (included), or 5 s pass.
fn until(rx: &Receiver<Output>, until: impl Fn(&Output) -> bool) -> Vec<Output> {
    let mut seen = vec![];
    while let Ok(o) = rx.recv_timeout(Duration::from_secs(5)) {
        let done = until(&o);
        seen.push(o);
        if done {
            return seen;
        }
    }
    panic!("not seen; had {seen:#?}");
}

fn logs(outputs: &[Output]) -> Vec<&str> {
    outputs.iter().filter_map(|o| if let Output::Log { text, .. } = o { Some(text.as_str()) } else { None }).collect()
}

fn logged(text: &str) -> impl Fn(&Output) -> bool + '_ {
    move |o| matches!(o, Output::Log { text: t, .. } if t.contains(text))
}

#[test]
fn a_module_is_told_it_started_each_event_and_that_it_is_stopping() {
    let (w, rx) = start(echo(""));
    w.send(Event::Timer { id: "x".into() });
    let seen = until(&rx, logged("timer"));
    assert_eq!(logs(&seen), [r#"{"type":"started","api":1}"#, r#"{"type":"timer","id":"x"}"#]);
    drop(w);
    let rest: Vec<_> = rx.iter().collect();
    assert_eq!(logs(&rest), [r#"{"type":"stopping"}"#]);
    assert_eq!(rest.last(), Some(&Output::Stopped));
}

#[test]
fn stopping_leaves_what_is_queued() {
    // Each event takes a while: a loop of a million.
    let body = r#"(local $i i32) (call $log (i32.const 3) (local.get $ptr) (local.get $len))
        (loop $l (local.set $i (i32.add (local.get $i) (i32.const 1))) (br_if $l (i32.lt_u (local.get $i) (i32.const 1000000))))"#;
    let (w, rx) = start(guest(LOG, body, ""));
    until(&rx, logged("started"));
    for _ in 0..1000 {
        w.send(Event::Timer { id: "x".into() });
    }
    let t = Instant::now();
    w.stop();
    let rest = until(&rx, |o| matches!(o, Output::Stopped));
    let timers = logs(&rest).iter().filter(|l| l.contains("timer")).count();
    assert!(timers < 10, "{timers} of the 1000 queued were sent");
    assert_eq!(logs(&rest).last(), Some(&r#"{"type":"stopping"}"#));
    drop(w);
    assert!(t.elapsed() < Duration::from_secs(5), "stopped in {:?}", t.elapsed());
}

#[test]
fn a_plugin_too_far_behind_misses_the_events_after() {
    let body = r#"(local $i i32)
        (loop $l (local.set $i (i32.add (local.get $i) (i32.const 1))) (br_if $l (i32.lt_u (local.get $i) (i32.const 1000000))))"#;
    let (w, rx) = start(guest(LOG, body, ""));
    for _ in 0..1000 {
        w.send(Event::Timer { id: "x".into() });
    }
    let seen = until(&rx, logged("of the app's events left out"));
    let n: usize = logs(&seen).last().and_then(|l| l.split(' ').next()?.parse().ok()).unwrap();
    assert!((1000 - MAX_BEHIND - 8..=1000 - MAX_BEHIND).contains(&n), "{n} left out");
}

#[test]
fn checked_actions_go_to_the_app_and_the_rest_are_refused() {
    let (_w, rx) = start(echo(r#"{"actions": [{"type": "fly"}, {"type": "notify", "text": " "}, {"type": "notify", "text": "\u0007\u200d"}, {"type": "notify", "text": "Done"}]}"#));
    let seen = until(&rx, |o| matches!(o, Output::Actions(_)));
    let refused: Vec<_> = seen.iter().filter_map(|o| if let Output::Refused { action, .. } = o { Some(action.as_str()) } else { None }).collect();
    assert_eq!(refused, ["fly", "notify", "notify"]);
    assert_eq!(seen.last(), Some(&Output::Actions(vec![Action::Notify { text: "Done".into() }])));
}

#[test]
fn a_page_goes_to_the_app_only_when_it_can_be_drawn() {
    let (_w, rx) = start(echo(r#"{"actions": [
        {"type": "show_page", "page": "picks", "children": [{"kind": "button", "label": "No id"}]},
        {"type": "show_page", "page": "picks", "children": [{"kind": "text", "text": " Hello\u0007 "}]}
    ]}"#));
    let seen = until(&rx, |o| matches!(o, Output::Actions(_)));
    assert!(seen.iter().any(|o| matches!(o, Output::Refused { action, why } if action == "show_page" && why.contains("id"))));
    let text = plugin_api::ui::Node { id: None, body: plugin_api::ui::Body::Text { text: "Hello".into(), tone: Default::default() } };
    assert_eq!(seen.last(), Some(&Output::Actions(vec![Action::ShowPage { page: "picks".into(), children: vec![text] }])));
}

#[test]
fn only_the_last_of_what_replaces_itself_goes_to_the_app() {
    let page = |t: &str| format!(r#"{{"type": "show_page", "page": "picks", "children": [{{"kind": "text", "text": "{t}"}}]}}"#);
    let (_w, rx) = start(echo(&format!(r#"{{"actions": [{}, {{"type": "notify", "text": "One"}}, {}, {{"type": "notify", "text": "Two"}}]}}"#, page("A"), page("B"))));
    let seen = until(&rx, |o| matches!(o, Output::Actions(_)));
    let text = plugin_api::ui::Node { id: None, body: plugin_api::ui::Body::Text { text: "B".into(), tone: Default::default() } };
    assert_eq!(seen.last(), Some(&Output::Actions(vec![Action::ShowPage { page: "picks".into(), children: vec![text] }, Action::Notify { text: "Two".into() }])));
}

#[test]
fn a_page_is_opened_only_in_answer_to_a_press_or_enter() {
    let (w, rx) = start(echo(r#"{"actions": [{"type": "open_page", "page": "picks"}, {"type": "open_page", "page": "nope"}]}"#));
    let seen = until(&rx, |o| matches!(o, Output::Refused { why, .. } if why.contains("no page")));
    assert!(seen.iter().any(|o| matches!(o, Output::Refused { action, why } if action == "open_page" && why.contains("in answer to a press"))), "told it started: {seen:?}");
    assert!(!seen.iter().any(|o| matches!(o, Output::Actions(_))));
    for event in [Event::Pressed { page: "picks".into(), id: "b".into() }, Event::Submitted { page: "$search".into(), id: "f".into(), value: "v".into() }] {
        w.send(event);
        let seen = until(&rx, |o| matches!(o, Output::Actions(_)));
        assert_eq!(seen.last(), Some(&Output::Actions(vec![Action::OpenPage { page: "picks".into() }])));
    }
    w.send(Event::Toggled { page: "picks".into(), id: "s".into(), on: true });
    let seen = until(&rx, |o| matches!(o, Output::Refused { action, why } if action == "open_page" && why.contains("in answer")));
    assert!(!seen.iter().any(|o| matches!(o, Output::Actions(_))), "a switch turned is not a press: {seen:?}");
}

#[test]
fn a_module_that_faults_is_not_called_again() {
    let (w, rx) = start(guest("", "unreachable", ""));
    let seen = until(&rx, |o| matches!(o, Output::Stopped));
    assert!(matches!(&seen[0], Output::Failed(Fault::Crashed(_))), "{seen:?}");
    w.send(Event::Timer { id: "x".into() });
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_module_that_does_not_load_is_failed_and_stopped() {
    let (_w, rx) = start(b"\0asm garbage".to_vec());
    let seen = until(&rx, |o| matches!(o, Output::Stopped));
    assert!(matches!(&seen[..], [Output::Failed(Fault::Load(_)), Output::Stopped]), "{seen:?}");
}

#[test]
fn timers_fire_on_the_worker_and_repeat() {
    // Every reply sets the timer again: 10 ms is taken as 250.
    let (_w, rx) = start(echo(r#"{"actions": [{"type": "set_timer", "id": "poll", "after": 10}]}"#));
    let t = Instant::now();
    until(&rx, logged(r#""id":"poll""#));
    let first = t.elapsed();
    assert!(first >= Duration::from_millis(250), "{first:?}");
    until(&rx, logged(r#""id":"poll""#));
    assert!(t.elapsed() >= first + Duration::from_millis(250));
}

#[test]
fn no_more_timers_are_set_than_the_limit() {
    let timers: Vec<String> = (0..=MAX_TIMERS).map(|i| format!(r#"{{"type": "set_timer", "id": "t{i}", "after": 60000}}"#)).collect();
    let (_w, rx) = start(echo(&format!(r#"{{"actions": [{}]}}"#, timers.join(","))));
    let seen = until(&rx, |o| matches!(o, Output::Refused { .. }));
    assert_eq!(seen.last(), Some(&Output::Refused { action: "set_timer".into(), why: format!("more than {MAX_TIMERS} timers") }));
}

#[test]
fn a_cancelled_timer_does_not_fire() {
    let reply = r#"{"actions": [{"type": "set_timer", "id": "a", "after": 300}, {"type": "cancel_timer", "id": "a"}, {"type": "set_timer", "id": "Bad Id", "after": 300}]}"#;
    let (_w, rx) = start(echo(reply));
    let seen = until(&rx, |o| matches!(o, Output::Refused { .. }));
    assert!(matches!(seen.last(), Some(Output::Refused { action, .. }) if action == "set_timer"));
    // Told of the bad ID (and answering that the same way), but no timer fires.
    std::thread::sleep(Duration::from_millis(600));
    let rest: Vec<_> = rx.try_iter().collect();
    assert!(logs(&rest).iter().all(|l| !l.contains(r#""type":"timer""#)), "{rest:?}");
}

#[test]
fn a_timer_cancelled_by_one_due_with_it_does_not_fire() {
    // Sets two timers due together; the first to fire cancels the other.
    let cancel = r#"{"actions": [{"type": "cancel_timer", "id": "b"}]}"#;
    let imports = format!(r#"{LOG} (data (i32.const 4096) "{}")"#, cancel.replace('"', "\\22"));
    let body = format!(r#"(call $log (i32.const 3) (local.get $ptr) (local.get $len))
        (if (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const 116))
            (then (return (i64.or (i64.shl (i64.const 4096) (i64.const 32)) (i64.const {})))))"#, cancel.len());
    let set = r#"{"actions": [{"type": "set_timer", "id": "a", "after": 300}, {"type": "set_timer", "id": "b", "after": 300}]}"#;
    let (_w, rx) = start(guest(&imports, &body, set));
    until(&rx, logged(r#""type":"timer""#));
    std::thread::sleep(Duration::from_millis(400));
    let rest: Vec<_> = rx.try_iter().collect();
    assert!(logs(&rest).iter().all(|l| !l.contains(r#""type":"timer""#)), "{rest:?}");
}

#[test]
fn requests_go_out_through_the_apps_net_and_come_back_as_events() {
    let net = Arc::new(FakeNet::default());
    // Asks only when told it started (byte 9 of the event is "s"), so its answers are not asked again.
    let body = r#"(call $log (i32.const 3) (local.get $ptr) (local.get $len))
        (if (i32.ne (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const 115)) (then (return (i64.const 0))))"#;
    let reply = r#"{"actions": [
        {"type": "http", "id": "picks", "method": "GET", "url": "https://api.example.com/picks"},
        {"type": "http", "id": "home", "method": "GET", "url": "http://music.example:4600/api"},
        {"type": "http", "id": "nope", "method": "GET", "url": "https://elsewhere.example/"}
    ]}"#;
    let (w, rx) = start_with(guest(LOG, body, reply), net.clone());
    let mut seen = vec![];
    while ["picks", "home", "nope"].iter().any(|id| !logs(&seen).iter().any(|l| l.contains(&format!(r#""http_done","id":"{id}""#)))) {
        seen.push(rx.recv_timeout(Duration::from_secs(5)).expect("all three answered"));
    }
    assert!(seen.iter().any(|o| matches!(o, Output::Refused { action, why } if action == "http" && why.contains("elsewhere.example"))));
    assert!(logs(&seen).iter().any(|l| l.contains(r#""id":"nope","result":{"refused""#)), "a refusal is answered too");
    assert!(logs(&seen).iter().any(|l| l.contains(r#""id":"home","result":{"refused""#)), "not signed in to that server");
    assert_eq!(net.0.lock().unwrap().iter().map(|r| (r.url.as_str(), r.timeout)).collect::<Vec<_>>(), [("https://api.example.com/picks", Some(30))]);

    // Signed in, it is told where, and the same request reaches the server.
    w.server_changed(Some(ServerInfo { kind: "subsonic".into(), url: Some("http://music.example:4600/".into()) }));
    until(&rx, logged(r#"{"type":"server_changed","server":{"kind":"subsonic","url":"http://music.example:4600/"}}"#));
    w.send(Event::Started { api: 1 });
    until(&rx, logged(r#""id":"home","result":{"ok""#));
    w.server_changed(None);
    until(&rx, logged(r#"{"type":"server_changed","server":null}"#));
}

#[test]
fn a_request_that_cannot_be_read_is_told_as_refused() {
    // No method: there is nothing to answer with http_done.
    let (_w, rx) = start(guest(LOG, r#"(call $log (i32.const 3) (local.get $ptr) (local.get $len))
        (if (i32.ne (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const 115)) (then (return (i64.const 0))))"#, r#"{"actions": [{"type": "http", "id": "x", "url": "https://api.example.com/"}]}"#));
    let seen = until(&rx, logged(r#""type":"refused""#));
    assert!(logs(&seen).last().unwrap().contains(r#""action":"http""#), "{seen:?}");
}

#[test]
fn only_a_plugin_allowed_the_server_is_told_its_address() {
    let (tx, rx) = crossbeam_channel::unbounded();
    let setup = Setup { id: "test".into(), wasm: echo(""), storage: Box::new(Values::default()), granted: Permissions::default(), net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
    let w = Worker::start(setup, move |o| {
        let _ = tx.send(o);
    }).unwrap();
    w.server_changed(Some(ServerInfo { kind: "plex".into(), url: Some("https://plex.example/".into()) }));
    until(&rx, logged(r#"{"type":"server_changed","server":{"kind":"plex"}}"#));
}

#[test]
fn requests_waiting_for_a_server_signed_out_of_are_refused() {
    // Asks the server for ten things whenever it is told of one (byte 10 of the event is "e").
    let requests: Vec<String> = (0..10).map(|i| format!(r#"{{"type": "http", "id": "r{i}", "method": "GET", "url": "http://music.example:4600/{i}"}}"#)).collect();
    let body = r#"(call $log (i32.const 3) (local.get $ptr) (local.get $len))
        (if (i32.ne (i32.load8_u (i32.add (local.get $ptr) (i32.const 10))) (i32.const 101)) (then (return (i64.const 0))))"#;
    let net = Arc::new(Held::default());
    let (w, rx) = start_with(guest(LOG, body, &format!(r#"{{"actions": [{}]}}"#, requests.join(","))), net.clone());
    w.server_changed(Some(ServerInfo { kind: "subsonic".into(), url: Some("http://music.example:4600".into()) }));
    let t = Instant::now();
    while net.0.lock().unwrap().len() < MAX_IN_FLIGHT && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    w.server_changed(None);
    // The two waiting, then the ten asked for again, which no server allows now.
    let seen = until(&rx, logged(r#""server":null"#));
    let refused = |o: &&Output| matches!(o, Output::Refused { .. });
    let later: Vec<_> = std::iter::from_fn(|| rx.recv_timeout(Duration::from_millis(300)).ok()).collect();
    assert_eq!(seen.iter().chain(&later).filter(refused).count(), 10 - MAX_IN_FLIGHT + 10);
    // Once those out are answered, nothing that was waiting goes out.
    for done in net.0.lock().unwrap().drain(..) {
        done(HttpResult::Failed { why: "x".into() });
    }
    std::thread::sleep(Duration::from_millis(400));
    assert!(net.0.lock().unwrap().is_empty());
}

#[test]
fn no_more_than_eight_requests_are_out_at_once() {
    let requests: Vec<String> = (0..10).map(|i| format!(r#"{{"type": "http", "id": "r{i}", "method": "GET", "url": "https://api.example.com/{i}"}}"#)).collect();
    let net = Arc::new(Held::default());
    let (tx, rx) = crossbeam_channel::unbounded();
    let granted = Permissions { network: vec![Network::Host("api.example.com".into())], ..Default::default() };
    let setup = Setup { id: "test".into(), wasm: echo(&format!(r#"{{"actions": [{}]}}"#, requests.join(","))), storage: Box::new(Values::default()), granted, net: net.clone(), pages: vec![], controls: vec![] };
    let _w = Worker::start(setup, move |o| {
        let _ = tx.send(o);
    }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(net.0.lock().unwrap().len(), 8);
    // One answered: one more goes out (and the answer's reply asks for ten more, of which none go yet).
    let done = net.0.lock().unwrap().remove(0);
    done(HttpResult::Failed { why: "test".into() });
    until(&rx, logged(r#""id":"r0""#));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(net.0.lock().unwrap().len(), 8);
}

#[test]
fn no_more_requests_wait_than_the_queue_allows_nor_answers_to_refused_ones() {
    let net = Arc::new(Held::default());
    let requests: Vec<String> = (0..256).map(|i| format!(r#"{{"type": "http", "id": "r{i}", "method": "GET", "url": "https://api.example.com/{i}"}}"#)).collect();
    let (w, rx) = start_with(echo(&format!(r#"{{"actions": [{}]}}"#, requests.join(","))), net.clone());
    until(&rx, logged("started"));
    // 8 out and 248 waiting; of the next 256, 8 more wait and the rest are refused, unanswered.
    w.send(Event::Timer { id: "again".into() });
    let mut seen = until(&rx, logged("again"));
    std::thread::sleep(Duration::from_millis(300));
    seen.extend(rx.try_iter());
    assert_eq!(net.0.lock().unwrap().len(), MAX_IN_FLIGHT);
    assert!(seen.iter().any(|o| matches!(o, Output::Refused { action, why } if action == "http" && why.contains(&format!("more than {MAX_QUEUED}")))));
    assert!(logs(&seen).iter().all(|l| !l.contains("http_done")), "{:?}", logs(&seen));
}

/// Answers each request at once with a body of this many bytes, counting them.
struct Answers(usize, std::sync::atomic::AtomicUsize);

impl Net for Answers {
    fn request(&self, _: HttpRequest, done: Done) {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let body = "x".repeat(self.0);
        std::thread::spawn(move || done(HttpResult::Ok { status: 200, headers: Default::default(), body }));
    }
}

#[test]
fn answers_not_yet_told_count_as_waiting_and_their_bodies_are_capped() {
    // Each event is answered with 8 requests, answered at once; none of the answers may be told
    // for a quarter of a second, so with 100 events in that time they would pile up.
    let requests: Vec<String> = (0..8).map(|i| format!(r#"{{"type": "http", "id": "r{i}", "method": "GET", "url": "https://api.example.com/{i}"}}"#)).collect();
    let reply = format!(r#"{{"actions": [{}]}}"#, requests.join(","));
    for (body, most) in [(16, MAX_QUEUED + MAX_IN_FLIGHT), (256 << 10, MAX_HELD_BODIES / (256 << 10) + 1 + MAX_IN_FLIGHT)] {
        let net = Arc::new(Answers(body, Default::default()));
        let (w, rx) = start_with(echo(&reply), net.clone());
        until(&rx, logged("started"));
        for _ in 0..100 {
            w.send(Event::Timer { id: "go".into() });
        }
        std::thread::sleep(Duration::from_millis(120));
        let sent = net.1.load(std::sync::atomic::Ordering::Relaxed);
        assert!(sent <= most, "{body} bytes each: {sent} sent, at most {most} may wait");
    }
}

#[test]
fn the_bodies_of_requests_waiting_are_capped() {
    // Answers each event with a POST of 3 MiB, built in its memory.
    let body = 3 * 1024 * 1024;
    let (head, tail) = (r#"{"actions": [{"type": "http", "id": "b", "method": "POST", "url": "https://api.example.com/", "body": ""#, r#""}]}"#);
    let q = |s: &str| s.replace('"', "\\\"");
    let wasm = crate::guests::wat(&format!(r#"(module {LOG} (memory (export "memory") 128) (global $bump (mut i32) (i32.const 0x500000))
        (data (i32.const 1024) "{head}") (data (i32.const {at}) "{tail}")
        (func (export "mp_alloc") (param $n i32) (result i32) (local $p i32)
            (local.set $p (global.get $bump)) (global.set $bump (i32.add (global.get $bump) (local.get $n))) (local.get $p))
        (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
            (call $log (i32.const 3) (local.get $ptr) (local.get $len))
            (memory.fill (i32.const {fill}) (i32.const 120) (i32.const {body}))
            (global.set $bump (i32.const 0x500000))
            (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {len}))))"#,
        head = q(head), tail = q(tail), fill = 1024 + head.len(), at = 1024 + head.len() + body, len = head.len() + body + tail.len()));
    let net = Arc::new(Held::default());
    let (w, rx) = start_with(wasm, net.clone());
    // 8 out, then two wait (6 MiB), and the third would make 9.
    for i in 0..10 {
        w.send(Event::Timer { id: format!("t{i}") });
    }
    let seen = until(&rx, |o| matches!(o, Output::Refused { .. }));
    assert!(logs(&seen).last().unwrap().contains("t9"), "{:?}", logs(&seen));
    assert_eq!(seen.last(), Some(&Output::Refused { action: "http".into(), why: format!("more than {} MiB of requests waiting", MAX_QUEUED_BODIES / (1024 * 1024)) }));
    assert_eq!(net.0.lock().unwrap().len(), MAX_IN_FLIGHT);
}

/// Counts the module's calls: the test modules below store a value at each.
struct Calls(Arc<std::sync::atomic::AtomicUsize>);

impl plugin_host::Storage for Calls {
    fn get(&self, _: &str) -> Option<String> {
        None
    }

    fn set(&mut self, _: &str, _: Option<&str>) -> Result<(), String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}

const COUNTED: &str = r#"(import "marquee" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))"#;
const COUNT: &str = "(drop (call $set (i32.const 512) (i32.const 1) (i32.const 513) (i32.const 1)))";

fn start_counted(wasm: Vec<u8>, net: Arc<dyn Net>) -> (Worker, Receiver<Output>, Arc<std::sync::atomic::AtomicUsize>) {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (tx, rx) = crossbeam_channel::unbounded();
    let granted = Permissions { network: vec![Network::Host("api.example.com".into())], ..Default::default() };
    let setup = Setup { id: "test".into(), wasm, storage: Box::new(Calls(calls.clone())), granted, net, pages: vec![], controls: vec![] };
    let w = Worker::start(setup, move |o| {
        let _ = tx.send(o);
    }).unwrap();
    (w, rx, calls)
}

#[test]
fn stopping_leaves_the_timers_due_and_the_refusals_still_to_tell() {
    // Every answer sets all its timers again, holds actions it cannot read (each refusal is a
    // call of its own) and a request; each call takes a while.
    let timers: Vec<String> = (0..MAX_TIMERS).map(|i| format!(r#"{{"type": "set_timer", "id": "t{i}", "after": 250}}"#)).collect();
    let reply = format!(r#"{{"actions": [{}, {}, {{"type": "http", "id": "r", "method": "GET", "url": "https://api.example.com/"}}]}}"#, timers.join(","), [r#"{"type": "fly"}"#; MAX_TOLD].join(","));
    let body = format!("(local $i i32) {COUNT} (loop $l (local.set $i (i32.add (local.get $i) (i32.const 1))) (br_if $l (i32.lt_u (local.get $i) (i32.const 300000))))");
    let net = Arc::new(Held::default());
    let (w, rx, calls) = start_counted(guest(COUNTED, &body, &reply), net.clone());
    // Into the timers, all due at once: 32 calls, each with 8 refusals to tell.
    let into = |n: usize| {
        let t = Instant::now();
        while calls.load(std::sync::atomic::Ordering::Relaxed) < n && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    into(1 + MAX_TOLD + 3);
    w.stop();
    let (at_stop, sent) = (calls.load(std::sync::atomic::Ordering::Relaxed), net.0.lock().unwrap().len());
    until(&rx, |o| matches!(o, Output::Stopped));
    let after = calls.load(std::sync::atomic::Ordering::Relaxed) - at_stop;
    assert!(after <= 2, "{after} calls after it was told to stop (the one under way, then stopping)");
    assert!(net.0.lock().unwrap().len() <= sent + 1, "no request sent but the one under way's");
}

#[test]
fn a_plugin_cannot_keep_itself_busy_with_answers_that_come_at_once() {
    // Each answer asks for another: refused before it is sent, or answered at once.
    for url in ["https://elsewhere.example/", "https://api.example.com/"] {
        let reply = format!(r#"{{"actions": [{{"type": "http", "id": "n", "method": "GET", "url": "{url}"}}]}}"#);
        let (_w, _rx, calls) = start_counted(guest(COUNTED, COUNT, &reply), Arc::new(FakeNet::default()));
        let t = Instant::now();
        std::thread::sleep(Duration::from_millis(1100));
        let n = calls.load(std::sync::atomic::Ordering::Relaxed);
        // Answered a quarter of a second after each was made: started and four answers, about.
        assert!((3..=1 + t.elapsed().as_millis() as usize / 250 + 1).contains(&n), "{url}: {n} calls in {:?}", t.elapsed());
    }
}

#[test]
fn refusals_are_logged_at_most_so_many_a_minute() {
    // Each answer to a refused request asks for ten more.
    let reply = format!(r#"{{"actions": [{}]}}"#, [r#"{"type": "http", "id": "n", "method": "GET", "url": "https://elsewhere.example/"}"#; 10].join(","));
    let (_w, rx) = start(guest("", "", &reply));
    let seen = until(&rx, |o| matches!(o, Output::Log { text, .. } if text.contains("left out")));
    assert_eq!(seen.iter().filter(|o| matches!(o, Output::Refused { .. })).count(), LOG_LINES as usize);
    std::thread::sleep(Duration::from_millis(300));
    assert!(rx.try_iter().all(|o| !matches!(o, Output::Refused { .. })));
}

#[test]
fn only_a_plugin_allowed_listening_is_told_what_plays() {
    let track = plugin_api::TrackInfo { title: "Song".into(), artist: "A".into(), album: "B".into(), album_artist: "A".into(), duration: 200.0, library_id: 4, remote_id: None };
    for listening in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let granted = Permissions { listening, ..Default::default() };
        let setup = Setup { id: "test".into(), wasm: echo(""), storage: Box::new(Values::default()), granted, net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
        let w = Worker::start(setup, move |o| {
            let _ = tx.send(o);
        }).unwrap();
        w.send(Event::TrackStarted { track: track.clone() });
        w.send(Event::Paused);
        w.send(Event::Timer { id: "after".into() });
        let seen = until(&rx, logged("after"));
        let told: Vec<_> = logs(&seen).into_iter().filter(|l| l.contains("track_started") || l.contains("paused")).collect();
        assert_eq!(told.len(), if listening { 2 } else { 0 }, "{told:?}");
    }
}

#[test]
fn only_a_plugin_allowed_the_library_sees_and_arranges_an_artist_page() {
    let arrange = r#"{"actions": [{"type": "arrange_artist", "artist": "a", "sections": [{"title": "Singles", "albums": [7]}]}]}"#;
    for library in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let granted = Permissions { library, ..Default::default() };
        let setup = Setup { id: "test".into(), wasm: echo(arrange), storage: Box::new(Values::default()), granted, net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
        let w = Worker::start(setup, move |o| {
            let _ = tx.send(o);
        }).unwrap();
        let album = plugin_api::AlbumInfo { id: 7, title: "One".into(), year: None, release_type: Some("single".into()), appears: false };
        w.send(Event::ArtistOpened { artist: "a".into(), name: "A".into(), albums: vec![album] });
        w.send(Event::Timer { id: "after".into() });
        let seen = until(&rx, logged("after"));
        assert_eq!(logs(&seen).iter().any(|l| l.contains("artist_opened")), library, "{seen:?}");
        let arranged = seen.iter().any(|o| matches!(o, Output::Actions(a) if matches!(&a[..], [Action::ArrangeArtist { .. }])));
        let refused = seen.iter().any(|o| matches!(o, Output::Refused { action, .. } if action == "arrange_artist"));
        assert_eq!((arranged, refused), (library, !library));
    }
}

#[test]
fn only_a_plugin_allowed_the_queue_is_told_how_much_is_left() {
    for queue in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let granted = Permissions { queue, ..Default::default() };
        let setup = Setup { id: "test".into(), wasm: echo(""), storage: Box::new(Values::default()), granted, net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
        let w = Worker::start(setup, move |o| {
            let _ = tx.send(o);
        }).unwrap();
        w.send(Event::QueueChanged { queue: 1, ahead: 2, repeat: false, current: None, upcoming: vec![] });
        w.send(Event::Timer { id: "after".into() });
        let seen = until(&rx, logged("after"));
        assert_eq!(logs(&seen).iter().any(|l| l.contains("queue_changed")), queue, "{seen:?}");
    }
}

#[test]
fn a_plugin_adds_to_the_queue_only_when_allowed_and_one_at_a_time() {
    let add = r#"{"actions": [{"type": "queue_add", "queue": 2, "remote_ids": ["a1", "a1", "b2"]}, {"type": "queue_add", "queue": 2, "remote_ids": ["c3"]}]}"#;
    let adds = |seen: &[Output]| seen.iter().filter_map(|o| if let Output::Actions(a) = o { Some(a.clone()) } else { None }).flatten().collect::<Vec<_>>();
    let refused = |seen: &[Output]| seen.iter().filter_map(|o| if let Output::Refused { action, why } = o { (action == "queue_add").then(|| why.clone()) } else { None }).collect::<Vec<_>>();
    for queue in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let granted = Permissions { queue, ..Default::default() };
        let setup = Setup { id: "test".into(), wasm: echo(add), storage: Box::new(Values::default()), granted, net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
        let w = Worker::start(setup, move |o| {
            let _ = tx.send(o);
        }).unwrap();
        w.send(Event::Timer { id: "after".into() });
        let seen = until(&rx, logged("after"));
        if !queue {
            assert!(adds(&seen).is_empty() && refused(&seen).iter().all(|w| w == "not allowed the queue"), "{seen:?}");
            continue;
        }
        // `started` sent the first; the second in its reply, and the whole reply to `after`,
        // wait for its answer.
        assert_eq!(adds(&seen), [Action::QueueAdd { queue: 2, remote_ids: vec!["a1".into(), "b2".into()] }]);
        assert!(refused(&seen).iter().all(|w| w == "the last is not answered yet"), "{seen:?}");
        w.send(Event::QueueAdded { queue: 2, added: 1, missing: vec!["b2".into()] });
        w.send(Event::Timer { id: "soon".into() });
        let seen = until(&rx, logged("soon"));
        assert!(adds(&seen).is_empty() && refused(&seen).iter().any(|w| w == "at most one a second"), "{seen:?}");
        std::thread::sleep(Duration::from_millis(plugin_host::MIN_ADD_MS));
        // What a reply asks for comes after the event's line in the log: `end` follows it.
        w.send(Event::Timer { id: "later".into() });
        w.send(Event::Timer { id: "end".into() });
        let seen = until(&rx, logged("end"));
        assert_eq!(adds(&seen).len(), 1, "{seen:?}");
    }
}

#[test]
fn a_plugin_plays_songs_only_when_allowed_the_queue_and_at_a_press() {
    let play = r#"{"actions": [{"type": "queue_play", "remote_ids": ["a1", "a1", "b2"]}]}"#;
    let refused = |seen: &[Output]| seen.iter().filter_map(|o| if let Output::Refused { action, why } = o { (action == "queue_play").then(|| why.clone()) } else { None }).collect::<Vec<_>>();
    for queue in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let granted = Permissions { queue, ..Default::default() };
        let setup = Setup { id: "test".into(), wasm: echo(play), storage: Box::new(Values::default()), granted, net: Arc::new(FakeNet::default()), pages: vec!["picks".into()], controls: vec![] };
        let w = Worker::start(setup, move |o| {
            let _ = tx.send(o);
        }).unwrap();
        // Not a press: `started`, a timer, a switch turned, and its own answer.
        w.send(Event::Toggled { page: "picks".into(), id: "s".into(), on: true });
        w.send(Event::QueueAdded { queue: 1, added: 1, missing: vec![] });
        w.send(Event::Pressed { page: "picks".into(), id: "radio".into() });
        let track = TrackInfo { title: "T".into(), artist: "A".into(), album: "B".into(), album_artist: "A".into(), duration: 1.0, library_id: 3, remote_id: Some("a1".into()) };
        w.send(Event::MenuChosen { id: "radio".into(), track: track.clone() });
        w.send(Event::SongsChosen { id: "radio".into(), place: "album".into(), name: "B".into(), remote_id: None, tracks: vec![track] });
        w.send(Event::Timer { id: "end".into() });
        let seen = until(&rx, logged("end"));
        let played: Vec<_> = seen.iter().filter_map(|o| if let Output::Actions(a) = o { Some(a.clone()) } else { None }).flatten().collect();
        if queue {
            // A press, and an entry of its chosen in the menu of a song and of an album.
            assert_eq!(played, vec![Action::QueuePlay { remote_ids: vec!["a1".into(), "b2".into()] }; 3], "{seen:?}");
            assert!(refused(&seen).iter().filter(|w| w.contains("only in answer to a press")).count() >= 3, "{seen:?}");
        } else {
            assert!(played.is_empty() && refused(&seen).iter().all(|w| w == "not allowed the queue"), "{seen:?}");
        }
    }
}

#[test]
fn events_a_plugin_is_not_allowed_take_no_room() {
    let (w, rx) = start(echo(r#"{"actions": []}"#));
    until(&rx, logged("started"));
    for _ in 0..4 * MAX_BEHIND {
        w.send(Event::Paused);
    }
    w.send(Event::Pressed { page: "p".into(), id: "go".into() });
    let seen = until(&rx, logged(r#""type":"pressed""#));
    assert!(logs(&seen).iter().all(|l| !l.contains("left out")), "{:?}", logs(&seen));
}

#[test]
fn a_fault_of_the_app_s_own_on_the_thread_still_ends_the_run() {
    let (tx, rx) = crossbeam_channel::unbounded();
    let setup = Setup { id: "test".into(), wasm: echo(r#"{"actions": [{"type": "notify", "text": "Hi"}]}"#), storage: Box::new(Values::default()), granted: Permissions::default(), net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
    let _w = Worker::start(setup, move |o| {
        assert!(!matches!(o, Output::Actions(_)), "the app's fault");
        let _ = tx.send(o);
    }).unwrap();
    let seen = until(&rx, |o| matches!(o, Output::Stopped));
    assert!(seen.iter().any(|o| matches!(o, Output::Failed(Fault::Crashed(_)))), "{seen:?}");
}

#[test]
fn timers_fire_while_events_keep_coming() {
    // Sets its timer at `started` (the message's tenth byte is its type's first letter); takes a
    // while over each other event, so they come faster than it answers them.
    let slow = r#"(local $i i32)
        (call $log (i32.const 3) (local.get $ptr) (local.get $len))
        (if (i32.ne (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))) (i32.const 115)) (then
            (local.set $i (i32.const 300000))
            (loop $l (local.set $i (i32.sub (local.get $i) (i32.const 1))) (br_if $l (local.get $i)))
            (return (i64.const 0))))"#;
    let (w, rx) = start(guest(LOG, slow, r#"{"actions": [{"type": "set_timer", "id": "tick", "after": 250, "every": 250}]}"#));
    until(&rx, logged("started"));
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(1500) {
        w.send(Event::PageOpened { page: "p".into() });
        std::thread::sleep(Duration::from_millis(1));
    }
    // About five on a fast machine; none at all if the events kept the timer from its turn.
    let fired = logs(&rx.try_iter().collect::<Vec<_>>()).iter().filter(|l| l.contains(r#""id":"tick""#)).count();
    assert!(fired >= 1, "{fired} timer events in 1.5 s");
}

#[test]
fn a_plugin_shows_on_only_the_buttons_its_manifest_lists() {
    let reply = r#"{"actions": [{"type": "set_control", "id": "keep", "on": true}, {"type": "set_control", "id": "made-up", "on": true}]}"#;
    let (tx, rx) = crossbeam_channel::unbounded();
    let setup = Setup { id: "test".into(), wasm: echo(reply), storage: Box::new(Values::default()), granted: Permissions::default(), net: Arc::new(FakeNet::default()), pages: vec![], controls: vec!["keep".into()] };
    let _w = Worker::start(setup, move |o| {
        let _ = tx.send(o);
    }).unwrap();
    let seen = until(&rx, |o| matches!(o, Output::Actions(_)));
    let shown: Vec<_> = seen.iter().filter_map(|o| if let Output::Actions(a) = o { Some(a.clone()) } else { None }).flatten().collect();
    assert_eq!(shown, [Action::SetControl { id: "keep".into(), on: true }], "{seen:?}");
    assert!(seen.iter().any(|o| matches!(o, Output::Refused { action, why } if action == "set_control" && why.contains("made-up"))), "{seen:?}");
}

#[test]
fn only_a_plugin_allowed_search_sees_and_answers_what_is_searched() {
    let answer = r#"{"actions": [{"type": "show_search", "query": "aardvark", "children": [{"kind": "text", "text": "Found"}]}]}"#;
    for search in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let granted = Permissions { search, ..Default::default() };
        let setup = Setup { id: "test".into(), wasm: echo(answer), storage: Box::new(Values::default()), granted, net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
        let w = Worker::start(setup, move |o| {
            let _ = tx.send(o);
        }).unwrap();
        w.send(Event::Searched { query: "aardvark".into() });
        w.send(Event::Timer { id: "after".into() });
        let seen = until(&rx, logged("after"));
        assert_eq!(logs(&seen).iter().any(|l| l.contains("searched")), search, "{seen:?}");
        let shown = seen.iter().any(|o| matches!(o, Output::Actions(a) if a.iter().any(|a| matches!(a, Action::ShowSearch { .. }))));
        let refused = seen.iter().any(|o| matches!(o, Output::Refused { action, .. } if action == "show_search"));
        assert_eq!((shown, refused), (search, !search));
    }
}

#[test]
fn a_plugin_is_told_of_no_more_refusals_than_the_limit_for_one_reply() {
    let (_w, rx) = start(echo(&format!(r#"{{"actions": [{}]}}"#, [r#"{"type": "fly"}"#; 10].join(","))));
    until(&rx, logged("started"));
    std::thread::sleep(Duration::from_millis(300));
    let told = logs(&rx.try_iter().collect::<Vec<_>>()).iter().filter(|l| l.contains(r#""type":"refused""#)).count();
    assert_eq!(told, MAX_TOLD);
}

#[test]
fn a_reply_of_too_many_actions_stops_the_module() {
    let (_w, rx) = start(echo(&format!(r#"{{"actions": [{}]}}"#, [r#"{"type": "notify", "text": "x"}"#; plugin_api::message::MAX_ACTIONS + 1].join(","))));
    let seen = until(&rx, |o| matches!(o, Output::Stopped));
    assert!(seen.iter().any(|o| matches!(o, Output::Failed(Fault::Crashed(why)) if why.contains("actions"))), "{seen:?}");
    assert!(!seen.iter().any(|o| matches!(o, Output::Actions(_))));
}

#[test]
fn a_plugin_is_told_what_was_refused_but_not_over_and_over() {
    // Answers every event, `refused` too, with an unknown action, a page its manifest lacks and
    // an empty notice.
    let (_w, rx) = start(echo(r#"{"actions": [{"type": "fly"}, {"type": "show_page", "page": "nope"}, {"type": "notify", "text": ""}]}"#));
    let seen = until(&rx, logged(r#""action":"notify""#));
    let told: Vec<_> = logs(&seen).into_iter().filter(|l| l.contains(r#""type":"refused""#)).collect();
    assert_eq!(told.len(), 3, "{told:?}");
    assert!(told[1].contains("no page") && told[1].contains("nope"), "{told:?}");
    // Its answers to being told were refused too, but it was not told again.
    std::thread::sleep(Duration::from_millis(300));
    let rest: Vec<_> = rx.try_iter().collect();
    assert!(logs(&rest).iter().all(|l| !l.contains("refused")), "{rest:?}");
    let refused = seen.iter().chain(&rest).filter(|o| matches!(o, Output::Refused { .. })).count();
    assert_eq!(refused, 3 + 3 * 3, "each logged, the first reply's and the three answers'");
}

/// Holds back what it has until `at`, and counts the writes made from then on.
struct Later(Instant, Arc<std::sync::atomic::AtomicUsize>);

impl plugin_host::Storage for Later {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str, _: Option<&str>) -> Result<(), String> {
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        if Instant::now() >= self.0 {
            self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0 = Instant::now() + Duration::from_secs(3600);
        }
        Ok(())
    }
    fn due(&self) -> Option<Instant> {
        Some(self.0)
    }
}

#[test]
fn what_storage_held_back_is_written_when_due_without_a_call() {
    let written = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (tx, rx) = crossbeam_channel::unbounded();
    let storage = Box::new(Later(Instant::now() + Duration::from_millis(300), written.clone()));
    let setup = Setup { id: "test".into(), wasm: echo(""), storage, granted: Permissions::default(), net: Arc::new(FakeNet::default()), pages: vec![], controls: vec![] };
    let w = Worker::start(setup, move |o| {
        let _ = tx.send(o);
    }).unwrap();
    until(&rx, logged("started"));
    assert_eq!(written.load(std::sync::atomic::Ordering::Relaxed), 0);
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(written.load(std::sync::atomic::Ordering::Relaxed), 1, "written once it was due, with nothing sent");
    drop(w);
}
