use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plugin_host::{Fault, Instance, LOG_LINES};

use crate::guests::{LOG, echo, guest, wat};

type Lines = Arc<Mutex<Vec<(log::Level, String)>>>;

fn load(wasm: &[u8]) -> (Result<Instance, Fault>, Lines) {
    let lines: Lines = Default::default();
    let l = lines.clone();
    (Instance::load(wasm, move |level, text| l.lock().unwrap().push((level, text))), lines)
}

fn texts(lines: &Lines) -> Vec<String> {
    lines.lock().unwrap().iter().map(|(_, t)| t.clone()).collect()
}

#[test]
fn a_call_hands_the_message_over_and_takes_the_reply_back() {
    let (i, lines) = load(&echo(r#"{"actions": []}"#));
    let mut i = i.unwrap();
    assert_eq!(i.call(br#"{"type":"paused"}"#).unwrap(), br#"{"actions": []}"#);
    assert_eq!(i.call(b"second").unwrap(), br#"{"actions": []}"#, "room is given afresh each call");
    assert_eq!(texts(&lines), [r#"{"type":"paused"}"#, "second"]);
    assert_eq!(lines.lock().unwrap()[0].0, log::Level::Info);
}

#[test]
fn a_module_that_never_answers_is_stopped() {
    let mut i = load(&guest("", "(loop $l (br $l))", "")).0.unwrap();
    let t = Instant::now();
    assert_eq!(i.call(b"x"), Err(Fault::TooSlow));
    // Debug builds interpret many times slower; what matters is the release's time.
    if !cfg!(debug_assertions) {
        assert!(t.elapsed() < Duration::from_secs(10), "stopped in {:?}", t.elapsed());
    }
}

#[test]
fn a_crash_is_an_error_not_a_panic() {
    let mut i = load(&guest("", "unreachable", "")).0.unwrap();
    assert!(matches!(i.call(b"x"), Err(Fault::Crashed(_))));
    // A reply said to be outside its memory.
    let mut i = load(&guest("", "(return (i64.const 0x7fff000000000010))", "")).0.unwrap();
    assert!(matches!(i.call(b"x"), Err(Fault::Crashed(_))));
}

#[test]
fn modules_that_cannot_run_here_say_why() {
    let why = |wasm: &[u8]| match load(wasm).0 {
        Err(Fault::Load(why)) => why,
        other => panic!("{:?}", other.err()),
    };
    let module = |imports: &str, memory: u32| wat(&format!(r#"(module {imports} (memory (export "memory") {memory})
        (func (export "mp_alloc") (param i32) (result i32) (i32.const 0)) (func (export "mp_event") (param i32 i32) (result i64) (i64.const 0)))"#));
    assert!(why(&module(r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#, 1)).contains("WASI"));
    assert!(why(&module(r#"(import "marquee" "launch" (func))"#, 1)).contains("marquee.launch"));
    assert!(why(&module(r#"(import "marquee" "now" (func (result i32)))"#, 1)).contains("wrong type"));
    assert!(!why(&module("", 2000)).is_empty(), "125 MiB of memory to start with");
    assert!(why(&wat(r#"(module (memory (export "memory") 1) (func (export "mp_alloc") (param i32) (result i32) (i32.const 0)))"#)).contains("mp_event"));
    assert!(why(b"(module)").contains("not a WebAssembly module"), "text is not taken");
    assert!(!why(b"\0asm\x01\0\0\0garbage").is_empty());
}

#[test]
fn memory_past_the_limit_is_not_given() {
    // Growing by 1100 pages (69 MiB with the 4 it has) gives -1, which it logs.
    let body = r#"(if (i32.eq (memory.grow (i32.const 1100)) (i32.const -1)) (then (call $log (i32.const 2) (i32.const 512) (i32.const 2))))"#;
    let (i, lines) = load(&guest(LOG, body, ""));
    i.unwrap().call(b"x").unwrap();
    assert_eq!(texts(&lines), ["kv"]);
}

#[test]
fn a_chatty_module_is_cut_short_in_the_log() {
    let body = r#"(local $i i32)
        (loop $l (call $log (i32.const 4) (i32.const 512) (i32.const 2))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br_if $l (i32.lt_u (local.get $i) (i32.const 500))))"#;
    let (i, lines) = load(&guest(LOG, body, ""));
    i.unwrap().call(b"x").unwrap();
    let texts = texts(&lines);
    assert_eq!(texts.len(), LOG_LINES as usize + 1);
    assert!(texts.last().unwrap().contains("left out"));
}
