//! A plugin's own keys and values (docs/writing-plugins.md, "How a module talks to the app"), in
//! a JSON file of its own in the data folder, written whole and durably at each change. One that
//! does not read is kept as `<id>.json.bad` and the plugin starts with none.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::settings::write_durably;

/// All of a plugin's keys and values together, at most.
pub const LIMIT: usize = 8 * 1024 * 1024;

pub struct FileStorage {
    path: PathBuf,
    values: BTreeMap<String, String>,
    size: usize,
}

impl FileStorage {
    pub fn open(path: PathBuf) -> Self {
        let values = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                log::warn!("{}: {e}; kept as .json.bad, and the plugin starts with nothing stored", path.display());
                let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
        let size = values.iter().map(|(k, v): (&String, &String)| k.len() + v.len()).sum();
        Self { path, values, size }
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
        let old = self.values.get(key).map_or(0, |v| key.len() + v.len());
        let new = value.map_or(0, |v| key.len() + v.len());
        if self.size - old + new > LIMIT {
            return Err(format!("over the {} MiB a plugin may keep", LIMIT >> 20));
        }
        match value {
            Some(v) => self.values.insert(key.into(), v.into()),
            None => self.values.remove(key),
        };
        self.size = self.size - old + new;
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = serde_json::to_vec(&self.values).expect("strings serialize");
        write_durably(&self.path, &json).map_err(|e| format!("not saved: {e}"))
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
}
