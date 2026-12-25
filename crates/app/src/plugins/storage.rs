//! A plugin's own keys and values (docs/writing-plugins.md, "How a module talks to the app"), in
//! a JSON file of its own in the data folder, written whole after a call that changed it (once,
//! however many it set), as a file only the user can read (`platform::secret::write_private`,
//! then renamed over the last). One that does
//! not read, or is larger than `LIMIT` allows, is kept as `<id>.json.bad` and the plugin starts
//! with none.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// All of a plugin's keys and values together, at most, as the file holds them.
pub const LIMIT: usize = 8 * 1024 * 1024;

pub struct FileStorage {
    path: PathBuf,
    values: BTreeMap<String, String>,
    size: usize,
    /// Changed since it was last written.
    dirty: bool,
}

/// What a key and its value take in the file: each as a JSON string, with the `:` and `,`.
fn cost(key: &str, value: &str) -> usize {
    let quoted = |s: &str| serde_json::to_string(s).map_or(0, |q| q.len());
    quoted(key) + quoted(value) + 2
}

/// Set aside as `.json.bad`: the plugin starts with nothing stored.
fn bad(path: &Path, why: &str) -> BTreeMap<String, String> {
    log::warn!("{}: {why}; kept as .json.bad, and the plugin starts with nothing stored", path.display());
    let _ = std::fs::rename(path, path.with_extension("json.bad"));
    BTreeMap::new()
}

impl FileStorage {
    pub fn open(path: PathBuf) -> Self {
        let mut bytes = Vec::new();
        // No more read than `LIMIT` lets the file hold (its braces too).
        let read = std::fs::File::open(&path).and_then(|f| f.take(LIMIT as u64 + 3).read_to_end(&mut bytes));
        let values = match read {
            Ok(n) if n > LIMIT + 2 => bad(&path, "larger than a plugin may keep"),
            Ok(_) => serde_json::from_slice(&bytes).unwrap_or_else(|e| bad(&path, &e.to_string())),
            Err(_) => BTreeMap::new(),
        };
        let size = values.iter().map(|(k, v): (&String, &String)| cost(k, v)).sum();
        Self { path, values, size, dirty: false }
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
        if !self.dirty {
            return Ok(());
        }
        self.dirty = false;
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = serde_json::to_vec(&self.values).expect("strings serialize");
        let tmp = self.path.with_extension("json.tmp");
        crate::platform::secret::write_private(&tmp, &json).and_then(|()| std::fs::rename(&tmp, &self.path)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("not saved: {e}")
        })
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
        let s = FileStorage::open(path.clone());
        assert_eq!((s.get("session").as_deref(), s.get("gone")), (Some("abc"), None));

        std::fs::write(&path, b"{not json").unwrap();
        let s = FileStorage::open(path.clone());
        assert_eq!(s.get("session"), None);
        assert!(path.with_extension("json.bad").exists());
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
