//! The app's functions (docs/features/plugins.md, "How a plugin is built"), as safe calls that
//! keep within what the app takes: a call past one of its limits would stop the module, so
//! these cut the text, split the buffer or refuse the key first.
//!
//! Built for `wasm32` they are the module's `marquee` imports. Elsewhere they are stand-ins for
//! a plugin's own tests: the log goes to standard error, the random bytes are not secure, and
//! the storage is in memory, each thread its own, so each test starts with none.

/// The most of a log line the app keeps, in characters.
pub const LOG_TEXT: usize = 2000;
/// The most bytes one `random` call takes.
pub const RANDOM_MAX: usize = 4096;
/// The most bytes a stored value holds.
pub const STORAGE_VALUE: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error = 1,
    Warn,
    Info,
    Debug,
    Trace,
}

/// A line in the app's log, cut to [`LOG_TEXT`] characters. The app keeps 120 a minute.
pub fn log(level: Level, text: &str) {
    let end = text.char_indices().nth(LOG_TEXT).map_or(text.len(), |(i, _)| i);
    sys::log(level, &text[..end]);
}

pub fn error(text: &str) {
    log(Level::Error, text);
}

pub fn warn(text: &str) {
    log(Level::Warn, text);
}

pub fn info(text: &str) {
    log(Level::Info, text);
}

pub fn debug(text: &str) {
    log(Level::Debug, text);
}

/// Milliseconds since 1970.
pub fn now() -> i64 {
    sys::now()
}

/// Fills `buf` from the system's secure random source.
pub fn random(buf: &mut [u8]) {
    for chunk in buf.chunks_mut(RANDOM_MAX) {
        sys::random(chunk);
    }
}

/// A value the app did not keep: a key that is not 1 to 64 of `a-z 0-9 - _ . :`, a value over
/// [`STORAGE_VALUE`], or no room left (the app logs which).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

/// The plugin's own keys and values, kept by the app from one run to the next.
pub mod storage {
    use super::{Refused, STORAGE_VALUE, sys};

    pub fn get(key: &str) -> Option<String> {
        plugin_api::valid_key(key).then(|| sys::storage_get(key)).flatten()
    }

    pub fn set(key: &str, value: &str) -> Result<(), Refused> {
        if !plugin_api::valid_key(key) || value.len() > STORAGE_VALUE || !sys::storage_set(key, value) {
            return Err(Refused);
        }
        Ok(())
    }

    pub fn remove(key: &str) {
        if plugin_api::valid_key(key) {
            sys::storage_remove(key);
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod sys {
    use super::Level;

    #[link(wasm_import_module = "marquee")]
    unsafe extern "C" {
        #[link_name = "log"]
        fn host_log(level: i32, ptr: *const u8, len: usize);
        #[link_name = "now"]
        fn host_now() -> i64;
        #[link_name = "random"]
        fn host_random(ptr: *mut u8, len: usize);
        #[link_name = "storage_get"]
        fn host_storage_get(ptr: *const u8, len: usize) -> i64;
        #[link_name = "storage_set"]
        fn host_storage_set(kp: *const u8, kl: usize, vp: *const u8, vl: usize) -> i32;
        #[link_name = "storage_remove"]
        fn host_storage_remove(ptr: *const u8, len: usize);
    }

    // SAFETY (all below): each pointer and length is a live slice of ours, within the limits
    // the callers keep to.
    pub fn log(level: Level, text: &str) {
        unsafe { host_log(level as i32, text.as_ptr(), text.len()) }
    }

    pub fn now() -> i64 {
        unsafe { host_now() }
    }

    pub fn random(buf: &mut [u8]) {
        unsafe { host_random(buf.as_mut_ptr(), buf.len()) }
    }

    pub fn storage_get(key: &str) -> Option<String> {
        let at = unsafe { host_storage_get(key.as_ptr(), key.len()) };
        if at < 0 {
            return None;
        }
        // SAFETY: the app placed the value with our mp_alloc, and it is ours from now on.
        let bytes = unsafe { crate::__abi::take((at >> 32) as i32, at as i32) }.into_vec();
        Some(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }

    pub fn storage_set(key: &str, value: &str) -> bool {
        unsafe { host_storage_set(key.as_ptr(), key.len(), value.as_ptr(), value.len()) == 0 }
    }

    pub fn storage_remove(key: &str) {
        unsafe { host_storage_remove(key.as_ptr(), key.len()) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod sys {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::hash::{BuildHasher, RandomState};

    use super::Level;

    std::thread_local! {
        static VALUES: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
    }

    pub fn log(level: Level, text: &str) {
        eprintln!("plugin {level:?}: {text}");
    }

    pub fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
    }

    /// Each `RandomState` is keyed afresh, which is random enough for a test and no more.
    pub fn random(buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            chunk.copy_from_slice(&RandomState::new().hash_one(0u8).to_le_bytes()[..chunk.len()]);
        }
    }

    pub fn storage_get(key: &str) -> Option<String> {
        VALUES.with_borrow(|v| v.get(key).cloned())
    }

    pub fn storage_set(key: &str, value: &str) -> bool {
        VALUES.with_borrow_mut(|v| v.insert(key.into(), value.into()));
        true
    }

    pub fn storage_remove(key: &str) {
        VALUES.with_borrow_mut(|v| v.remove(key));
    }
}
