//! What is in the plugins folder (docs/features/plugins.md, "Install or remove a plugin"): one
//! folder per plugin, named as its ID, holding `plugin.toml` and the module it names. A folder that
//! is a link, a manifest that is not a plain file or does not read, or one whose ID is not its
//! folder's name, is left out with the reason. Nothing here runs a plugin.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use plugin_api::Manifest;
use plugin_api::manifest::MAX_BYTES;

/// Where a plugin's module is.
#[derive(Clone)]
pub enum Source {
    /// In its folder, in the plugins folder.
    Folder(PathBuf),
    /// In the app: one that comes with it (`bundled.rs`).
    Bundled(&'static [u8]),
}

#[derive(Clone)]
pub struct Found {
    pub source: Source,
    pub manifest: Manifest,
}

/// The plugins in `dir`, by ID, and the folders left out, with why.
pub fn scan(dir: &Path) -> (Vec<Found>, Vec<(String, String)>) {
    let (mut found, mut skipped) = (Vec::new(), Vec::new());
    let Ok(entries) = fs::read_dir(dir) else { return (found, skipped) };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // file_type() does not follow links: a link to a folder is not a folder here, and is
        // said so, so that its plugin is not taken to be gone (and what it was allowed with it).
        match entry.file_type() {
            Ok(t) if t.is_symlink() => {
                skipped.push((name, "a link, not a folder".into()));
                continue;
            }
            Ok(t) if t.is_dir() => {}
            _ => continue,
        }
        match read(&entry.path(), &name) {
            Ok(manifest) => found.push(Found { source: Source::Folder(entry.path()), manifest }),
            Err(why) => skipped.push((name, why)),
        }
    }
    found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    skipped.sort();
    (found, skipped)
}

fn regular_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// The plugin in `dir`, whose ID must be `name`.
pub(super) fn read(dir: &Path, name: &str) -> Result<Manifest, String> {
    let path = dir.join("plugin.toml");
    if !regular_file(&path) {
        return Err("no plugin.toml".into());
    }
    let mut text = String::new();
    fs::File::open(&path).and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_string(&mut text)).map_err(|e| format!("plugin.toml: {e}"))?;
    let manifest = Manifest::parse(&text).map_err(|e| e.to_string())?;
    if manifest.id != name {
        return Err(format!("its ID is {}, not the folder's name", manifest.id));
    }
    if !regular_file(&dir.join(&manifest.entry)) {
        return Err(format!("no {}", manifest.entry));
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(root: &Path, folder: &str, id: &str) -> PathBuf {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("plugin.toml"), format!("[plugin]\nid = \"{id}\"\nname = \"N\"\nversion = \"1\"\napi = 1\n")).unwrap();
        fs::write(dir.join("plugin.wasm"), b"\0asm").unwrap();
        dir
    }

    #[test]
    fn plugins_are_found_by_folder_and_the_rest_say_why() {
        let root = std::env::temp_dir().join(format!("mp-plugins-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        plugin(&root, "b-plugin", "b-plugin");
        plugin(&root, "a-plugin", "a-plugin");
        plugin(&root, "renamed", "other-id");
        fs::remove_file(plugin(&root, "no-module", "no-module").join("plugin.wasm")).unwrap();
        fs::write(plugin(&root, "broken", "broken").join("plugin.toml"), "[plugin").unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join("stray.toml"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a-plugin"), root.join("linked")).unwrap();

        let (found, skipped) = scan(&root);
        assert_eq!(found.iter().map(|f| f.manifest.id.as_str()).collect::<Vec<_>>(), ["a-plugin", "b-plugin"]);
        assert!(matches!(&found[0].source, Source::Folder(d) if *d == root.join("a-plugin")));
        let names: Vec<_> = skipped.iter().map(|(n, _)| n.as_str()).filter(|n| *n != "linked").collect();
        assert_eq!(names, ["broken", "empty", "no-module", "renamed"]);
        assert!(skipped.iter().any(|(n, why)| n == "renamed" && why.contains("other-id")));
        #[cfg(unix)]
        assert!(skipped.iter().any(|(n, why)| n == "linked" && why.contains("link")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn no_folder_is_no_plugins() {
        let (found, skipped) = scan(Path::new("/nonexistent/mp-plugins"));
        assert!(found.is_empty() && skipped.is_empty());
    }
}
