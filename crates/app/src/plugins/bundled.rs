//! The plugins that come with the app (docs/features/plugins.md, "Plugins that come with
//! Marquee Player"): each one's `plugin.toml` and module, from `plugins/` in the checkout
//! (`cargo xtask plugins` builds them), taken into the executable, so every edition has them.
//! They are listed before the plugins folder's, and each runs only once the user allows it, as
//! those do; one is updated with the app, never on its own.

use plugin_api::Manifest;

use super::catalog::{Found, Source};

/// Each one's plugin.toml and module.
const ALL: &[(&str, &[u8])] = &[(include_str!("../../../../plugins/release-sections/plugin.toml"), include_bytes!("../../../../plugins/release-sections/plugin.wasm"))];

/// The plugins that come with the app, by ID; one whose manifest does not read is left out
/// with why (a test keeps them reading). Its `[update]` is not taken: the app's own update
/// brings its next version.
pub fn found() -> Vec<Found> {
    let mut found: Vec<Found> = ALL
        .iter()
        .filter_map(|(toml, wasm)| match Manifest::parse(toml) {
            Ok(manifest) => Some(Found { source: Source::Bundled(wasm), manifest: Manifest { update: None, ..manifest } }),
            Err(why) => {
                log::warn!("plugins: one that comes with the app left out: {why}");
                None
            }
        })
        .collect();
    found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct Kept(BTreeMap<String, String>);

    impl plugin_host::Storage for Kept {
        fn get(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
            match value {
                Some(v) => self.0.insert(key.into(), v.into()),
                None => self.0.remove(key),
            };
            Ok(())
        }
    }

    #[test]
    fn each_reads_and_its_module_runs() {
        assert_eq!(found().len(), ALL.len());
        for f in found() {
            let Source::Bundled(wasm) = f.source else { panic!("{}", f.manifest.id) };
            assert!(f.manifest.unknown.is_empty(), "{}: {:?}", f.manifest.id, f.manifest.unknown);
            let mut module = plugin_host::Instance::load(wasm, Box::new(Kept::default()), |_, _| {}).unwrap_or_else(|e| panic!("{}: {e}", f.manifest.id));
            assert!(module.call(br#"{"type": "started", "api": 1}"#).is_ok(), "{}", f.manifest.id);
        }
    }

    #[test]
    fn release_sections_arranges_an_artist_page() {
        let Some(Found { source: Source::Bundled(wasm), manifest }) = found().into_iter().find(|f| f.manifest.id == "release-sections") else { panic!() };
        assert!(manifest.permissions.library && manifest.permissions.network.is_empty() && manifest.pages.iter().any(|p| p.settings));
        let mut module = plugin_host::Instance::load(wasm, Box::new(Kept::default()), |_, _| {}).unwrap();
        module.call(br#"{"type": "started", "api": 1}"#).unwrap();
        let reply = module.call(br#"{"type": "artist_opened", "artist": "a:x", "name": "X", "albums": [{"id": 1, "title": "One"}, {"id": 2, "title": "Two", "release_type": "album; live"}]}"#).unwrap();
        let reply = String::from_utf8(reply).unwrap();
        assert!(reply.contains(r#""type":"arrange_artist""#) && reply.contains(r#"{"title":"Albums","albums":[1]},{"title":"Live albums","albums":[2]}"#), "{reply}");
    }
}
