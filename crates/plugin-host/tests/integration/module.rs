use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plugin_host::{Fault, Instance, LOG_LINES, Storage, TABLE};

use crate::guests::{LOG, echo, guest, wat};

type Lines = Arc<Mutex<Vec<(log::Level, String)>>>;

/// Keeps values in memory; refuses more than four.
#[derive(Default)]
pub struct Values(pub Arc<Mutex<BTreeMap<String, String>>>);

impl Storage for Values {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }

    fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        let mut values = self.0.lock().unwrap();
        match value {
            Some(_) if values.len() >= 4 && !values.contains_key(key) => return Err("full".into()),
            Some(v) => values.insert(key.into(), v.into()),
            None => values.remove(key),
        };
        Ok(())
    }
}

pub fn load(wasm: &[u8]) -> (Result<Instance, Fault>, Lines) {
    let lines: Lines = Default::default();
    let l = lines.clone();
    (Instance::load(wasm, Box::new(Values::default()), move |level, text| l.lock().unwrap().push((level, text))), lines)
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
    // A reply of one byte more than 4 MiB.
    let mut i = load(&guest("", "(return (i64.const 0x400001))", "")).0.unwrap();
    assert!(matches!(i.call(b"x"), Err(Fault::Crashed(why)) if why.contains("over the 4194304 allowed")));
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
fn tables_past_the_limit_are_not_given() {
    let module = |table: &str, body: &str| wat(&format!(r#"(module (import "marquee" "log" (func $log (param i32 i32 i32))) (memory (export "memory") 1) (table $t {table} funcref)
        (data (i32.const 512) "kv")
        (func (export "mp_alloc") (param i32) (result i32) (i32.const 0)) (func (export "mp_event") (param i32 i32) (result i64) {body} (i64.const 0)))"#));
    assert!(matches!(load(&module("100000000", "")).0, Err(Fault::Load(_))), "a table of 10^8 to start with");
    // Growing to one past the limit gives -1, which it logs.
    let body = format!(r#"(if (i32.eq (table.grow $t (ref.null func) (i32.const {})) (i32.const -1)) (then (call $log (i32.const 2) (i32.const 512) (i32.const 2))))"#, TABLE);
    let (i, lines) = load(&module("1", &body));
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

const STORAGE: &str = r#"(import "marquee" "log" (func $log (param i32 i32 i32)))
    (import "marquee" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))
    (import "marquee" "storage_get" (func $get (param i32 i32) (result i64)))
    (import "marquee" "storage_remove" (func $remove (param i32 i32)))"#;

/// Logs storage_get(key at 512, 1 byte) where the host put it, or "-" for none.
const LOG_K: &str = r#"(local.set $r (call $get (i32.const 512) (i32.const 1)))
    (if (i64.eq (local.get $r) (i64.const -1))
        (then (call $log (i32.const 3) (i32.const 1024) (i32.const 1)))
        (else (call $log (i32.const 3) (i32.wrap_i64 (i64.shr_u (local.get $r) (i64.const 32))) (i32.wrap_i64 (local.get $r)))))"#;

#[test]
fn refused_storage_calls_share_the_logs_lines() {
    // 500 reads of a 65-byte key, each refused.
    let body = r#"(local $i i32)
        (loop $l (drop (call $get (i32.const 0) (i32.const 65)))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br_if $l (i32.lt_u (local.get $i) (i32.const 500))))"#;
    let (i, lines) = load(&guest(STORAGE, body, ""));
    i.unwrap().call(b"x").unwrap();
    let texts = texts(&lines);
    assert_eq!(texts.len(), LOG_LINES as usize + 1);
    assert!(texts.last().unwrap().contains("left out"));
}

#[test]
fn storage_keeps_what_the_module_stores() {
    // "k" = "v", read back, removed, read again.
    let body = format!(r#"(local $r i64)
        (drop (call $set (i32.const 512) (i32.const 1) (i32.const 513) (i32.const 1)))
        {LOG_K}
        (call $remove (i32.const 512) (i32.const 1))
        {LOG_K}"#);
    let values = Values::default();
    let kept = values.0.clone();
    let lines: Lines = Default::default();
    let l = lines.clone();
    let mut i = Instance::load(&guest(STORAGE, &body, "-"), Box::new(values), move |level, text| l.lock().unwrap().push((level, text))).unwrap();
    i.call(b"x").unwrap();
    assert_eq!(texts(&lines), ["v", "-"]);
    assert!(kept.lock().unwrap().is_empty());
}

#[test]
fn a_refused_value_is_told_and_logged() {
    // Five one-byte keys, k v x y z; the store takes four.
    let body = r#"(local $i i32)
        (i32.store8 (i32.const 514) (i32.const 120))
        (i32.store8 (i32.const 515) (i32.const 121))
        (i32.store8 (i32.const 516) (i32.const 122))
        (loop $l
            (if (i32.ne (call $set (i32.add (i32.const 512) (local.get $i)) (i32.const 1) (i32.const 512) (i32.const 1)) (i32.const 0))
                (then (call $log (i32.const 3) (i32.const 1024) (i32.const 7))))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br_if $l (i32.lt_u (local.get $i) (i32.const 5))))"#;
    let (i, lines) = load(&guest(STORAGE, body, "refused"));
    i.unwrap().call(b"x").unwrap();
    assert_eq!(texts(&lines), ["storage: full", "refused"]);
}

#[test]
fn calls_past_a_limit_are_refused_and_the_module_goes_on() {
    // A 65-byte key to set, get and remove, a 2 MiB value, and a log line far over the longest
    // kept; then "kv", to show it went on.
    let body = r#"(if (i32.ne (call $set (i32.const 0) (i32.const 65) (i32.const 513) (i32.const 1)) (i32.const 0))
            (then (call $log (i32.const 3) (i32.const 1024) (i32.const 7))))
        (if (i32.ne (call $set (i32.const 512) (i32.const 1) (i32.const 0) (i32.const 2097152)) (i32.const 0))
            (then (call $log (i32.const 3) (i32.const 1024) (i32.const 7))))
        (if (i64.eq (call $get (i32.const 0) (i32.const 65)) (i64.const -1))
            (then (call $log (i32.const 3) (i32.const 1024) (i32.const 7))))
        (call $remove (i32.const 0) (i32.const 65))
        (call $log (i32.const 3) (i32.const 0) (i32.const 100000))
        (call $log (i32.const 3) (i32.const 512) (i32.const 2))"#;
    let (i, lines) = load(&guest(STORAGE, body, "refused"));
    i.unwrap().call(b"x").unwrap();
    let key = "storage: a key over 64 bytes";
    assert_eq!(texts(&lines), [key, "refused", "storage: a value over 1024 KiB", "refused", key, "refused", key, "kvrefused", "kv"]);
}

/// Counts what it is asked to keep, and how often to write it down.
struct Counted(Arc<AtomicUsize>, Arc<AtomicUsize>);

impl Storage for Counted {
    fn get(&self, _: &str) -> Option<String> {
        None
    }

    fn set(&mut self, _: &str, _: Option<&str>) -> Result<(), String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        self.1.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[test]
fn the_apps_functions_spend_the_calls_fuel() {
    // Storing "k" = "v" over and over: about a hundred are kept before the call is stopped.
    let (sets, flushes) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let body = "(loop $l (drop (call $set (i32.const 512) (i32.const 1) (i32.const 513) (i32.const 1))) (br $l))";
    let mut i = Instance::load(&guest(STORAGE, body, ""), Box::new(Counted(sets.clone(), flushes.clone())), |_, _| {}).unwrap();
    let started = flushes.load(Ordering::Relaxed);
    assert_eq!(i.call(b"x"), Err(Fault::TooSlow));
    assert!((90..=100).contains(&sets.load(Ordering::Relaxed)), "{sets:?}");
    assert_eq!(flushes.load(Ordering::Relaxed) - started, 1, "written down once for the call, however many it kept");
    // Asking the time over and over: 300,000 times is past the call's fuel.
    let imports = r#"(import "marquee" "now" (func $now (result i64)))"#;
    let body = "(local $i i32) (loop $l (drop (call $now)) (local.set $i (i32.add (local.get $i) (i32.const 1))) (br_if $l (i32.lt_u (local.get $i) (i32.const 300000))))";
    assert_eq!(load(&guest(imports, body, "")).0.unwrap().call(b"x"), Err(Fault::TooSlow));
    // 64 KiB of random bytes over and over: stopped once the bytes add up to the call's fuel.
    let imports = r#"(import "marquee" "random" (func $random (param i32 i32)))"#;
    let mut i = load(&guest(imports, "(loop $l (call $random (i32.const 65536) (i32.const 65536)) (br $l))", "")).0.unwrap();
    let t = Instant::now();
    assert_eq!(i.call(b"x"), Err(Fault::TooSlow));
    if !cfg!(debug_assertions) {
        assert!(t.elapsed() < Duration::from_secs(10), "stopped in {:?}", t.elapsed());
    }
}

#[test]
fn a_value_asked_for_from_mp_alloc_stops_the_module_not_the_app() {
    // Once it is sent something, its mp_alloc asks for "k" too, which would place the value
    // with mp_alloc again, and so on down, until the thread's stack ran out.
    let module = wat(r#"(module
        (import "marquee" "storage_get" (func $get (param i32 i32) (result i64)))
        (memory (export "memory") 4)
        (data (i32.const 512) "k")
        (global $bump (mut i32) (i32.const 65536))
        (global $on (mut i32) (i32.const 0))
        (func (export "mp_alloc") (param $n i32) (result i32) (local $p i32)
            (if (global.get $on) (then (drop (call $get (i32.const 512) (i32.const 1)))))
            (local.set $p (global.get $bump))
            (global.set $bump (i32.add (global.get $bump) (local.get $n)))
            (local.get $p))
        (func (export "mp_event") (param i32 i32) (result i64)
            (global.set $on (i32.const 1))
            (drop (call $get (i32.const 512) (i32.const 1)))
            (i64.const 0)))"#);
    let values = Values::default();
    values.0.lock().unwrap().insert("k".into(), "v".into());
    let mut i = Instance::load(&module, Box::new(values), |_, _| {}).unwrap();
    assert!(matches!(i.call(b"x"), Err(Fault::Crashed(why)) if why.contains("mp_alloc")));
    // Asked for, once, while its mp_alloc places the event: the same.
    let early = wat(r#"(module
        (import "marquee" "storage_get" (func $get (param i32 i32) (result i64)))
        (memory (export "memory") 4)
        (data (i32.const 512) "k")
        (global $bump (mut i32) (i32.const 65536))
        (global $once (mut i32) (i32.const 1))
        (func (export "mp_alloc") (param $n i32) (result i32) (local $p i32)
            (if (global.get $once) (then (global.set $once (i32.const 0)) (drop (call $get (i32.const 512) (i32.const 1)))))
            (local.set $p (global.get $bump))
            (global.set $bump (i32.add (global.get $bump) (local.get $n)))
            (local.get $p))
        (func (export "mp_event") (param i32 i32) (result i64) (i64.const 0)))"#);
    let values = Values::default();
    values.0.lock().unwrap().insert("k".into(), "v".into());
    let mut i = Instance::load(&early, Box::new(values), |_, _| {}).unwrap();
    assert!(matches!(i.call(b"x"), Err(Fault::Crashed(why)) if why.contains("mp_alloc")));
}

#[test]
fn random_bytes_come_from_the_system_as_many_as_asked() {
    // Fills 16 bytes and logs whether any is not zero.
    let imports = r#"(import "marquee" "random" (func $random (param i32 i32)))
        (import "marquee" "log" (func $log (param i32 i32 i32)))"#;
    let body = r#"(call $random (i32.const 2048) (i32.const 16))
        (if (i64.ne (i64.or (i64.load (i32.const 2048)) (i64.load (i32.const 2056))) (i64.const 0))
            (then (call $log (i32.const 3) (i32.const 512) (i32.const 2))))"#;
    let (i, lines) = load(&guest(imports, body, ""));
    i.unwrap().call(b"x").unwrap();
    assert_eq!(texts(&lines), ["kv"]);
    load(&guest(imports, "(call $random (i32.const 2048) (i32.const 50000))", "")).0.unwrap().call(b"x").unwrap();
    // Only a buffer past the end of its memory (4 pages) stops it.
    let mut i = load(&guest(imports, "(call $random (i32.const 260000) (i32.const 5000))", "")).0.unwrap();
    assert!(matches!(i.call(b"x"), Err(Fault::Crashed(why)) if why.contains("outside its memory")));
}
