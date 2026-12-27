//! A plugin's own keys and values (docs/writing-plugins.md, "How a module talks to the app"), in
//! a JSON file of its own in the data folder, written whole after a call that changed it (once,
//! however many it set; within `BUDGET` a minute, the rest when the minute is over or it stops),
//! as a file only the user can read (`platform::secret::write_private`, then renamed over the
//! last). One that does not read, or is larger than `LIMIT` allows, is kept as `<id>.json.bad`
//! and the plugin starts with none; one that cannot be opened, or kept so, is never written
//! over this run. One that could not be written is tried again when the minute is over.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// All of a plugin's keys and values together, at most, as the file holds them.
pub const LIMIT: usize = 8 * 1024 * 1024;
/// What the file may be written with in a minute, at most: one rewritten more often (a large
/// value changed at every timer) is written once the minute is over (`due`), and as it stops.
const BUDGET: usize = 8 * LIMIT;
const MINUTE: Duration = Duration::from_secs(60);

pub struct FileStorage {
    path: PathBuf,
    values: BTreeMap<String, String>,
    size: usize,
    /// Changed since it was last written.
    dirty: bool,
    /// When this minute began, and what was written in it.
    minute: (Instant, usize),
    budget: usize,
    /// Why the file is not written this run: it holds what could not be read or kept aside.
    kept: Option<String>,
}

/// What a key and its value take in the file: each as a JSON string, with the `:` and `,`.
fn cost(key: &str, value: &str) -> usize {
    let quoted = |s: &str| serde_json::to_string(s).map_or(0, |q| q.len());
    quoted(key) + quoted(value) + 2
}

/// Set aside as `.json.bad`: the plugin starts with nothing stored. Not written over this run
/// (the reason) if it could not be.
fn bad(path: &Path, why: &str) -> (BTreeMap<String, String>, Option<String>) {
    let id = path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    log::warn!("plugin {id}: what it stored {why}; kept as .json.bad, and it starts with nothing stored");
    let kept = std::fs::rename(path, path.with_extension("json.bad")).err().map(|e| format!("not saved: what it stored before was not kept aside ({e})"));
    (BTreeMap::new(), kept)
}

impl FileStorage {
    pub fn open(path: PathBuf) -> Self {
        let mut bytes = Vec::new();
        // No more read than `LIMIT` lets the file hold (its braces too).
        let read = std::fs::File::open(&path).and_then(|f| f.take(LIMIT as u64 + 3).read_to_end(&mut bytes));
        let (values, kept) = match read {
            Ok(n) if n > LIMIT + 2 => bad(&path, "larger than a plugin may keep"),
            Ok(_) => serde_json::from_slice(&bytes).map(|v| (v, None)).unwrap_or_else(|e| bad(&path, &e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (BTreeMap::new(), None),
            Err(e) => {
                let id = path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
                log::warn!("plugin {id}: what it stored could not be read ({e}); it starts with nothing stored");
                (BTreeMap::new(), Some(format!("not saved: what it stored before could not be read ({e})")))
            }
        };
        let size = values.iter().map(|(k, v): (&String, &String)| cost(k, v)).sum();
        Self { path, values, size, dirty: false, minute: (Instant::now(), 0), budget: BUDGET, kept }
    }

    /// Written now; still to be written, when the minute is over, if that fails.
    fn write(&mut self) -> Result<(), String> {
        if let Some(why) = &self.kept {
            self.dirty = false;
            return Err(why.clone());
        }
        self.minute.1 += self.size;
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = serde_json::to_vec(&self.values).expect("strings serialize");
        let tmp = self.path.with_extension("json.tmp");
        crate::platform::secret::write_private(&tmp, &json).and_then(|()| std::fs::rename(&tmp, &self.path)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("not saved: {e}")
        })?;
        self.dirty = false;
        Ok(())
    }
}

impl Drop for FileStorage {
    fn drop(&mut self) {
        if self.dirty
            && let Err(e) = self.write()
        {
            let id = self.path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
            log::warn!("plugin {id}: what it stored was {e}");
        }
    }
}

impl plugin_host::Storage for FileStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        if !plugin_api::valid_key(key) {
            return Err("a key that is not 1 to 64 of a-z 0-9 - _ . :".into());
        }
        if self.values.get(key).map(String::as_str) == value {
            return Ok(());
        }
        let old = self.values.get(key).map_or(0, |v| cost(key, v));
        let new = value.map_or(0, |v| cost(key, v));
        if self.size - old + new > LIMIT {
            return Err(format!("over the {} MiB a plugin may keep", LIMIT >> 20));
        }
        match value {
            Some(v) => self.values.insert(key.into(), v.into()),
            None => self.values.remove(key),
        };
        self.size = self.size - old + new;
        self.dirty = true;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        if self.minute.0.elapsed() >= MINUTE {
            self.minute = (Instant::now(), 0);
        }
        if !self.dirty || (self.minute.1 > 0 && self.minute.1 + self.size > self.budget) {
            return Ok(());
        }
        let done = self.write();
        // Failed: tried again once the minute is over, not after each call.
        if done.is_err() {
            self.minute.1 = self.budget;
        }
        done
    }

    fn due(&self) -> Option<Instant> {
        self.dirty.then_some(self.minute.0 + MINUTE)
    }
}

#[cfg(test)]
mod tests {
    use plugin_host::Storage;

    use super::*;

    #[test]
    fn values_are_kept_across_opens_and_a_damaged_file_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("mp-plugin-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("p.json");
        let mut s = FileStorage::open(path.clone());
        s.set("session", Some("abc")).unwrap();
        s.set("gone", Some("x")).unwrap();
        s.set("gone", None).unwrap();
        assert!(s.set("Not A Key", Some("x")).is_err());
        assert!(!path.exists(), "written once the call is over");
        s.flush().unwrap();
        let s2 = FileStorage::open(path.clone());
        assert_eq!((s2.get("session").as_deref(), s2.get("gone")), (Some("abc"), None));
        // Unchanged: nothing to write. Changed again past the minute's budget: written once it is
        // due, or as it stops.
        s.set("session", Some("abc")).unwrap();
        assert!(!s.dirty && s.due().is_none());
        s.budget = s.minute.1 + 1;
        s.set("session", Some("def")).unwrap();
        s.flush().unwrap();
        assert_eq!(FileStorage::open(path.clone()).get("session").as_deref(), Some("abc"), "held back");
        assert!(s.due().is_some_and(|at| at > Instant::now()));
        drop(s);
        let s = FileStorage::open(path.clone());
        assert_eq!(s.get("session").as_deref(), Some("def"));

        std::fs::write(&path, b"{not json").unwrap();
        let s = FileStorage::open(path.clone());
        assert_eq!(s.get("session"), None);
        assert!(path.with_extension("json.bad").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_not_written_is_tried_again_and_one_not_read_is_never_written_over() {
        let dir = std::env::temp_dir().join(format!("mp-plugin-storage-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // In the way of the file: what is there cannot be read, so it is not written over.
        let path = dir.join("p.json");
        std::fs::create_dir_all(path.join("held")).unwrap();
        let mut s = FileStorage::open(path.clone());
        s.set("a", Some("1")).unwrap();
        assert!(s.flush().is_err() && path.join("held").exists());
        // A write that fails (the folder in the way of its temporary file) stays to be done.
        let path = dir.join("q.json");
        std::fs::create_dir_all(path.with_extension("json.tmp")).unwrap();
        let mut s = FileStorage::open(path.clone());
        s.set("a", Some("1")).unwrap();
        assert!(s.flush().is_err() && s.dirty && s.due().is_some());
        assert!(s.flush().is_ok() && !path.exists(), "not tried again before the minute is over");
        std::fs::remove_dir_all(path.with_extension("json.tmp")).unwrap();
        s.minute.0 = Instant::now().checked_sub(MINUTE).unwrap();
        s.flush().unwrap();
        assert_eq!(FileStorage::open(path).get("a").as_deref(), Some("1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_keeps_no_more_than_the_limit() {
        let dir = std::env::temp_dir().join(format!("mp-plugin-storage-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = FileStorage::open(dir.join("p.json"));
        let mb = "x".repeat(1 << 20);
        for i in 0..7 {
            s.set(&format!("k{i}"), Some(&mb)).unwrap();
        }
        assert!(s.set("k7", Some(&mb)).is_err(), "8 MiB with the keys");
        s.set("k0", Some("small")).unwrap();
        s.set("k7", Some(&mb)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_limit_counts_what_the_file_holds() {
        let dir = std::env::temp_dir().join(format!("mp-plugin-storage-escaped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("p.json");
        let mut s = FileStorage::open(path.clone());
        // Each a byte, and six in the file (\u0000).
        let nul = "\0".repeat(1 << 20);
        s.set("a", Some(&nul)).unwrap();
        assert!(s.set("b", Some(&nul)).is_err(), "12 MiB in the file");
        s.flush().unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= LIMIT as u64);
        assert_eq!(FileStorage::open(path.clone()).get("a").map(|v| v.len()), Some(1 << 20));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "only the user's");
        }
        // One larger than a plugin may keep is set aside.
        std::fs::write(&path, format!("{{\"a\":\"{}\"}}", "x".repeat(LIMIT))).unwrap();
        assert_eq!(FileStorage::open(path.clone()).get("a"), None);
        assert!(path.with_extension("json.bad").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
