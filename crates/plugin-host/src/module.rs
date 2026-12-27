//! One plugin's module, loaded and running.
//!
//! The module and the app exchange bytes (JSON) through the module's own memory. It exports
//! `memory`, `mp_alloc(len) -> ptr` and `mp_event(ptr, len) -> i64`, and may export
//! `mp_free(ptr, len)`. For each call the host asks `mp_alloc` for room, writes the message
//! there (the module owns it from then on) and calls `mp_event`, whose answer is where the
//! reply is, `ptr << 32 | len`; the reply is copied at once and handed to `mp_free` if there
//! is one. A module may import the [`IMPORTS`] from `marquee` and nothing else: one that
//! imports more (WASI's `fd_write`, say) is refused with the import's name.
//!
//! Each call may spend [`FUEL`], its calls of the host functions too: a module that runs past it
//! is stopped. Its memory is capped at [`MEMORY`], and each of its tables at [`TABLE`] elements.

use std::sync::Arc;

use wasmi::{AsContext, AsContextMut, Caller, Config, Engine, Error, Extern, ExternType, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TrapCode, TypedFunc, ValType};

use crate::Storage;

/// Larger modules are refused before they are read.
pub const MAX_MODULE: usize = 32 * 1024 * 1024;
pub const MEMORY: usize = 64 * 1024 * 1024;
/// A table's elements, at most: a module with a larger one is refused, and `table.grow` past it
/// gives -1.
pub const TABLE: usize = 100_000;
/// What one call may cost: about a second and a half of a fast machine's time. An ordinary
/// event costs a ten-thousandth of it.
pub const FUEL: u64 = 200_000_000;
/// Larger replies are refused.
pub const MAX_REPLY: usize = 4 * 1024 * 1024;
/// A `log` line is cut at this many characters, and a minute's lines stop at [`LOG_LINES`].
pub const LOG_TEXT: usize = 2000;
pub const LOG_LINES: u32 = 120;
/// A stored value, at most; the app's [`Storage`] caps them all together.
pub const STORAGE_VALUE: usize = 1024 * 1024;
/// What a call of the app's functions costs, from the call's [`FUEL`], besides a unit for each
/// byte it reads or writes.
const CALL_FUEL: u64 = 1_000;
/// What `storage_set` and `storage_remove` cost besides, for a key and value that may be kept, so
/// one call's fuel covers a hundred of them.
const WRITE_FUEL: u64 = FUEL / 100;

/// The host functions a module may import from `marquee`, with their parameters and results.
const IMPORTS: &[(&str, &[ValType], &[ValType])] = &[
    ("log", &[ValType::I32, ValType::I32, ValType::I32], &[]),
    ("now", &[], &[ValType::I64]),
    ("random", &[ValType::I32, ValType::I32], &[]),
    ("storage_get", &[ValType::I32, ValType::I32], &[ValType::I64]),
    ("storage_set", &[ValType::I32, ValType::I32, ValType::I32, ValType::I32], &[ValType::I32]),
    ("storage_remove", &[ValType::I32, ValType::I32], &[]),
];

type Log = Arc<dyn Fn(log::Level, String) + Send + Sync>;

struct HostState {
    limits: StoreLimits,
    storage: Box<dyn Storage>,
    log: Log,
    lines: Lines,
    /// `storage_get` is placing a value with the module's `mp_alloc`, which may not ask for
    /// another: each would enter the module again, deeper, until the thread's stack ran out.
    giving: bool,
}

/// Counts the lines of each minute against [`LOG_LINES`].
#[derive(Default)]
pub struct Lines {
    minute: u64,
    count: u32,
}

impl Lines {
    /// True while this minute's lines are within [`LOG_LINES`]; `say_over` is called once, for the
    /// first past it, to say the rest are left out.
    pub fn take(&mut self, say_over: impl FnOnce(String)) -> bool {
        let minute = now_ms() as u64 / 60_000;
        if minute != self.minute {
            (self.minute, self.count) = (minute, 0);
        }
        self.count += 1;
        if self.count == LOG_LINES + 1 {
            say_over(format!("more than {LOG_LINES} lines this minute; the rest are left out"));
        }
        self.count <= LOG_LINES
    }
}

impl HostState {
    fn say(&mut self, level: log::Level, text: String) {
        let log = &self.log;
        if self.lines.take(|over| log(log::Level::Warn, over)) {
            log(level, text);
        }
    }
}

/// Why a module did not load or a call did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Not a module this app can run; the reason is for the plugin's author.
    Load(String),
    /// Ran past its [`FUEL`].
    TooSlow,
    /// Stopped by its own error (a Rust `panic!`, an `unreachable`), a bad pointer or a reply
    /// too large.
    Crashed(String),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Load(why) => write!(f, "could not be loaded: {why}"),
            Fault::TooSlow => write!(f, "took too long to answer and was stopped"),
            Fault::Crashed(why) => write!(f, "stopped with an error: {why}"),
        }
    }
}

fn short(e: impl std::fmt::Display) -> String {
    plugin_api::label(&e.to_string(), 300)
}

fn fault(e: Error) -> Fault {
    match e.as_trap_code() {
        Some(TrapCode::OutOfFuel) => Fault::TooSlow,
        Some(code) => Fault::Crashed(code.to_string()),
        None => Fault::Crashed(short(e)),
    }
}

fn pack(ptr: u32, len: u32) -> i64 {
    ((u64::from(ptr) << 32) | u64::from(len)) as i64
}

fn unpack(v: i64) -> (u32, u32) {
    ((v as u64 >> 32) as u32, v as u32)
}

fn memory_of<T>(caller: &Caller<'_, T>) -> Result<Memory, Error> {
    caller.get_export("memory").and_then(Extern::into_memory).ok_or_else(|| Error::new("no memory export"))
}

fn read(memory: &Memory, ctx: impl AsContext, ptr: i32, len: i32, max: usize) -> Result<Vec<u8>, Error> {
    let len = len as u32 as usize;
    if len > max {
        return Err(Error::new(format!("a {len}-byte buffer, over the {max} allowed")));
    }
    let mut buf = vec![0; len];
    memory.read(ctx, ptr as u32 as usize, &mut buf).map_err(|_| Error::new("a pointer outside its memory"))?;
    Ok(buf)
}

/// Spends `fuel` of the call's: running out of it is the same fault as running out in the module.
fn charge(caller: &mut Caller<'_, HostState>, fuel: u64) -> Result<(), Error> {
    let left = caller.get_fuel()?;
    caller.set_fuel(left.saturating_sub(fuel))?;
    if left < fuel {
        return Err(TrapCode::OutOfFuel.into());
    }
    Ok(())
}

/// What the module stored, written down; a failure is logged, within the minute's lines.
fn flush(store: &mut Store<HostState>) {
    if let Err(why) = store.data_mut().storage.flush() {
        store.data_mut().say(log::Level::Warn, format!("storage: {why}"));
    }
}

/// Puts `bytes` in the module's memory, in room its `mp_alloc` gives.
fn give(mut ctx: impl AsContextMut, memory: &Memory, alloc: &TypedFunc<i32, i32>, bytes: &[u8]) -> Result<i64, Error> {
    let len = i32::try_from(bytes.len()).map_err(|_| Error::new("too large"))?;
    let ptr = alloc.call(&mut ctx, len)?;
    memory.write(&mut ctx, ptr as u32 as usize, bytes).map_err(|_| Error::new("mp_alloc gave a pointer outside its memory"))?;
    Ok(pack(ptr as u32, len as u32))
}

/// A storage key, or why it is not one; only a pointer outside the memory is an error.
fn key(memory: &Memory, ctx: impl AsContext, ptr: i32, len: i32) -> Result<Result<String, String>, Error> {
    if len as u32 as usize > 64 {
        return Ok(Err("a key over 64 bytes".into()));
    }
    Ok(String::from_utf8(read(memory, ctx, ptr, len, 64)?).map_err(|_| "a key that is not UTF-8".into()))
}

/// A call past a limit is refused and logged (within the lines a minute may have), not a fault:
/// the module goes on.
fn refused(caller: &mut Caller<'_, HostState>, why: String) {
    caller.data_mut().say(log::Level::Warn, format!("storage: {why}"));
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn linker(engine: &Engine) -> Linker<HostState> {
    let mut l = Linker::new(engine);
    l.func_wrap("marquee", "log", |mut caller: Caller<'_, HostState>, level: i32, ptr: i32, len: i32| -> Result<(), Error> {
        // Cut, not refused: no more is read than the longest line kept could take.
        let len = (len as u32).min(LOG_TEXT as u32 * 4) as i32;
        charge(&mut caller, CALL_FUEL + len as u64)?;
        let bytes = read(&memory_of(&caller)?, &caller, ptr, len, LOG_TEXT * 4)?;
        let text: String = String::from_utf8_lossy(&bytes).chars().filter(|c| !c.is_control()).take(LOG_TEXT).collect();
        let level = match level {
            ..=1 => log::Level::Error,
            2 => log::Level::Warn,
            3 => log::Level::Info,
            4 => log::Level::Debug,
            _ => log::Level::Trace,
        };
        caller.data_mut().say(level, text);
        Ok(())
    }).expect("one definition");
    l.func_wrap("marquee", "now", |mut caller: Caller<'_, HostState>| -> Result<i64, Error> {
        charge(&mut caller, CALL_FUEL)?;
        Ok(now_ms())
    }).expect("one definition");
    // As many bytes as asked: a buffer can be no larger than the module's memory.
    l.func_wrap("marquee", "random", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> Result<(), Error> {
        let memory = memory_of(&caller)?;
        let (ptr, len) = (ptr as u32 as usize, len as u32 as usize);
        charge(&mut caller, CALL_FUEL + len as u64)?;
        if ptr.checked_add(len).is_none_or(|end| end > memory.data_size(&caller)) {
            return Err(Error::new("a pointer outside its memory"));
        }
        let mut buf = vec![0; len];
        getrandom::getrandom(&mut buf).map_err(|e| Error::new(format!("random: {e}")))?;
        memory.write(&mut caller, ptr, &buf).map_err(|_| Error::new("a pointer outside its memory"))
    }).expect("one definition");
    // -1 when there is no value (or no such key can be); else where it was put, with the
    // module's own mp_alloc.
    l.func_wrap("marquee", "storage_get", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> Result<i64, Error> {
        charge(&mut caller, CALL_FUEL)?;
        let memory = memory_of(&caller)?;
        let key = match key(&memory, &caller, ptr, len)? {
            Ok(k) => k,
            Err(why) => {
                refused(&mut caller, why);
                return Ok(-1);
            }
        };
        if caller.data().giving {
            return Err(Error::new("storage_get called from mp_alloc"));
        }
        let Some(value) = caller.data().storage.get(&key) else { return Ok(-1) };
        charge(&mut caller, value.len() as u64)?;
        let alloc = caller.get_export("mp_alloc").and_then(Extern::into_func).ok_or_else(|| Error::new("no mp_alloc export"))?.typed(&caller)?;
        caller.data_mut().giving = true;
        let given = give(&mut caller, &memory, &alloc, value.as_bytes());
        caller.data_mut().giving = false;
        given
    }).expect("one definition");
    // 0 when kept; 1 when refused (a key that is not plain, a value over STORAGE_VALUE or not
    // UTF-8, or no room left), which is logged.
    l.func_wrap("marquee", "storage_set", |mut caller: Caller<'_, HostState>, kp: i32, kl: i32, vp: i32, vl: i32| -> Result<i32, Error> {
        charge(&mut caller, CALL_FUEL + (vl as u32 as usize).min(STORAGE_VALUE) as u64)?;
        let memory = memory_of(&caller)?;
        let value = if vl as u32 as usize > STORAGE_VALUE {
            Err(format!("a value over {} KiB", STORAGE_VALUE / 1024))
        } else {
            String::from_utf8(read(&memory, &caller, vp, vl, STORAGE_VALUE)?).map_err(|_| "a value that is not UTF-8".into())
        };
        let kept = match (key(&memory, &caller, kp, kl)?, value) {
            (Ok(key), Ok(value)) => {
                charge(&mut caller, WRITE_FUEL)?;
                caller.data_mut().storage.set(&key, Some(&value))
            }
            (Err(why), _) | (_, Err(why)) => Err(why),
        };
        match kept {
            Ok(()) => Ok(0),
            Err(why) => {
                refused(&mut caller, why);
                Ok(1)
            }
        }
    }).expect("one definition");
    l.func_wrap("marquee", "storage_remove", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> Result<(), Error> {
        charge(&mut caller, CALL_FUEL)?;
        match key(&memory_of(&caller)?, &caller, ptr, len)? {
            Ok(key) => {
                charge(&mut caller, WRITE_FUEL)?;
                let _ = caller.data_mut().storage.set(&key, None);
            }
            Err(why) => refused(&mut caller, why),
        }
        Ok(())
    }).expect("one definition");
    l
}

/// What is wrong with a module's imports and exports, before it is started.
fn check_shape(module: &Module) -> Result<(), String> {
    for import in module.imports() {
        let name = format!("{}.{}", import.module(), import.name());
        let known = IMPORTS.iter().find(|(n, _, _)| import.module() == "marquee" && *n == import.name());
        match (known, import.ty()) {
            (Some((_, params, results)), ExternType::Func(f)) if f.params() == *params && f.results() == *results => {}
            (Some(_), _) => return Err(format!("it imports {name} with the wrong type")),
            (None, _) if import.module().starts_with("wasi") => return Err(format!("it imports {name}: it was built for WASI; build it for wasm32-unknown-unknown")),
            (None, _) => return Err(format!("it imports {name}, which Marquee Player does not have")),
        }
    }
    let export = |n: &str| module.exports().find(|e| e.name() == n).map(|e| e.ty().clone());
    let func = |n: &str, params: &[ValType], results: &[ValType]| match export(n) {
        Some(ExternType::Func(f)) if f.params() == params && f.results() == results => Ok(true),
        Some(_) => Err(format!("its {n} has the wrong type")),
        None => Ok(false),
    };
    if !matches!(export("memory"), Some(ExternType::Memory(_))) {
        return Err("it exports no memory".into());
    }
    if !func("mp_alloc", &[ValType::I32], &[ValType::I32])? {
        return Err("it exports no mp_alloc".into());
    }
    if !func("mp_event", &[ValType::I32, ValType::I32], &[ValType::I64])? {
        return Err("it exports no mp_event".into());
    }
    func("mp_free", &[ValType::I32, ValType::I32], &[])?;
    Ok(())
}

pub struct Instance {
    store: Store<HostState>,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
    event: TypedFunc<(i32, i32), i64>,
    free: Option<TypedFunc<(i32, i32), ()>>,
}

impl Instance {
    /// Checks and starts a module; its start function runs on the same budget as a call.
    /// `storage` holds its values; `log` is given each line it logs, control characters removed.
    pub fn load(wasm: &[u8], storage: Box<dyn Storage>, log: impl Fn(log::Level, String) + Send + Sync + 'static) -> Result<Instance, Fault> {
        if wasm.len() > MAX_MODULE {
            return Err(Fault::Load(format!("larger than {} MiB", MAX_MODULE / (1024 * 1024))));
        }
        if !wasm.starts_with(b"\0asm") {
            return Err(Fault::Load("not a WebAssembly module".into()));
        }
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, wasm).map_err(|e| Fault::Load(short(e)))?;
        check_shape(&module).map_err(Fault::Load)?;
        let limits = StoreLimitsBuilder::new().memory_size(MEMORY).table_elements(TABLE).instances(1).memories(1).tables(4).build();
        let mut store = Store::new(&engine, HostState { limits, storage, log: Arc::new(log), lines: Lines::default(), giving: false });
        store.limiter(|s| &mut s.limits);
        store.set_fuel(FUEL).map_err(|e| Fault::Load(short(e)))?;
        let started = linker(&engine).instantiate_and_start(&mut store, &module);
        flush(&mut store);
        let instance = started.map_err(|e| match fault(e) {
            Fault::Crashed(why) => Fault::Load(why),
            f => f,
        })?;
        let load = |e: Error| Fault::Load(short(e));
        let memory = instance.get_memory(&store, "memory").ok_or_else(|| Fault::Load("it exports no memory".into()))?;
        let alloc = instance.get_typed_func(&store, "mp_alloc").map_err(load)?;
        let event = instance.get_typed_func(&store, "mp_event").map_err(load)?;
        let free = instance.get_typed_func(&store, "mp_free").ok();
        Ok(Instance { store, memory, alloc, event, free })
    }

    /// One message in, the reply's bytes out. What it stored during the call is written down
    /// once the call has ended, whether or not it ended well.
    pub fn call(&mut self, message: &[u8]) -> Result<Vec<u8>, Fault> {
        let reply = self.answer(message);
        flush(&mut self.store);
        reply
    }

    /// When what it stored and was held back is to be written ([`Storage::due`]).
    pub fn storage_due(&self) -> Option<std::time::Instant> {
        self.store.data().storage.due()
    }

    /// What it stored and was held back, written down if it may be now.
    pub fn flush_storage(&mut self) {
        flush(&mut self.store);
    }

    fn answer(&mut self, message: &[u8]) -> Result<Vec<u8>, Fault> {
        self.store.set_fuel(FUEL).map_err(|e| Fault::Crashed(short(e)))?;
        // `mp_alloc` placing the event may not ask for a value either.
        self.store.data_mut().giving = true;
        let given = give(&mut self.store, &self.memory, &self.alloc, message);
        self.store.data_mut().giving = false;
        let (ptr, len) = unpack(given.map_err(fault)?);
        let (ptr, len) = unpack(self.event.call(&mut self.store, (ptr as i32, len as i32)).map_err(fault)?);
        let bytes = read(&self.memory, &self.store, ptr as i32, len as i32, MAX_REPLY).map_err(|e| Fault::Crashed(short(e)))?;
        if let Some(free) = &self.free
            && len > 0
        {
            free.call(&mut self.store, (ptr as i32, len as i32)).map_err(fault)?;
        }
        Ok(bytes)
    }
}
