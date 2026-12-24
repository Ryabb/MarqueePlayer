//! What a plugin and the app say to each other (docs/features/plugins.md). No runtime here.
//!
//! - [`Manifest`]: a plugin's `plugin.toml`, read and checked once ([`Manifest::parse`]).
//!
//! A plugin's strings are shown as given (they are not in the app's catalogs), with control
//! characters removed and their length capped ([`label`]).

pub mod manifest;

pub use manifest::{Manifest, ManifestError, Network, Permissions};

/// The API this app speaks. A manifest's `api` above it needs a newer app.
pub const API: u32 = 1;

/// A plugin's text as the app shows it: trimmed, no control characters, at most `limit`
/// characters.
pub fn label(s: &str, limit: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(limit).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn labels_lose_control_characters_and_stop_at_the_limit() {
        assert_eq!(super::label("  Now\u{7}\nplaying  ", 80), "Nowplaying");
        assert_eq!(super::label("ééé", 2), "éé");
    }
}
