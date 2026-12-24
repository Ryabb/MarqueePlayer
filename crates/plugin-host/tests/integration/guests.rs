//! Test modules, written as WAT. Each has the same shape: a bump allocator for `mp_alloc`
//! (reset at each call) and an `mp_event` that runs `body` with the message at `$ptr`/`$len`,
//! then answers `reply`. Bytes 512 to 1023 hold `data`.

pub fn guest(imports: &str, body: &str, reply: &str) -> Vec<u8> {
    let escape = |s: &str| -> String { s.bytes().map(|b| if b == b'"' || b == b'\\' || !(0x20..0x7f).contains(&b) { format!("\\{b:02x}") } else { (b as char).to_string() }).collect() };
    wat(&format!(
        r#"(module
            {imports}
            (memory (export "memory") 4)
            (global $bump (mut i32) (i32.const 65536))
            (data (i32.const 512) "kv")
            (data (i32.const 1024) "{reply}")
            (func (export "mp_alloc") (param $n i32) (result i32)
                (local $p i32)
                (local.set $p (global.get $bump))
                (global.set $bump (i32.add (global.get $bump) (local.get $n)))
                (local.get $p))
            (func (export "mp_event") (param $ptr i32) (param $len i32) (result i64)
                {body}
                (global.set $bump (i32.const 65536))
                (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {len}))))"#,
        reply = escape(reply),
        len = reply.len()
    ))
}

pub const LOG: &str = r#"(import "marquee" "log" (func $log (param i32 i32 i32)))"#;

/// Logs each message it is sent, at info, and answers `reply`.
pub fn echo(reply: &str) -> Vec<u8> {
    guest(LOG, "(call $log (i32.const 3) (local.get $ptr) (local.get $len))", reply)
}

pub fn wat(text: &str) -> Vec<u8> {
    wat::parse_str(text).expect("test module")
}
