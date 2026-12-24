use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use plugin_api::{Action, Event};
use plugin_host::{Fault, Output, Worker};

use crate::guests::{echo, guest};
use crate::module::Values;

fn start(wasm: Vec<u8>) -> (Worker, Receiver<Output>) {
    let (tx, rx) = crossbeam_channel::unbounded();
    let w = Worker::start("test", wasm, Box::new(Values::default()), move |o| {
        let _ = tx.send(o);
    }).unwrap();
    (w, rx)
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
fn checked_actions_go_to_the_app_and_the_rest_are_refused() {
    let (_w, rx) = start(echo(r#"{"actions": [{"type": "fly"}, {"type": "notify", "text": " "}, {"type": "notify", "text": "Done"}]}"#));
    let seen = until(&rx, |o| matches!(o, Output::Actions(_)));
    let refused: Vec<_> = seen.iter().filter_map(|o| if let Output::Refused { action, .. } = o { Some(action.as_str()) } else { None }).collect();
    assert_eq!(refused, ["fly", "notify"]);
    assert_eq!(seen.last(), Some(&Output::Actions(vec![Action::Notify { text: "Done".into() }])));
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
fn a_cancelled_timer_does_not_fire() {
    let reply = r#"{"actions": [{"type": "set_timer", "id": "a", "after": 300}, {"type": "cancel_timer", "id": "a"}, {"type": "set_timer", "id": "Bad Id", "after": 300}]}"#;
    let (_w, rx) = start(echo(reply));
    let seen = until(&rx, |o| matches!(o, Output::Refused { .. }));
    assert!(matches!(seen.last(), Some(Output::Refused { action, .. }) if action == "set_timer"));
    assert!(rx.recv_timeout(Duration::from_millis(600)).is_err(), "nothing fired");
}
