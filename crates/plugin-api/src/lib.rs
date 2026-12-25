//! What a plugin and the app say to each other (docs/writing-plugins.md). No runtime here.
//!
//! - [`Manifest`]: a plugin's `plugin.toml`, read and checked once ([`Manifest::parse`]); only
//!   with the feature `manifest` (on by default), which the app needs and a plugin does not.
//! - [`Event`]: what the app tells a plugin; [`Reply`]: its answer, a list of [`Action`]s.
//! - [`ui::Node`]: what a plugin's pages hold.
//!
//! A plugin's strings are shown as given (they are not in the app's catalogs), with control
//! characters removed and their length capped ([`label`]).

#[cfg(feature = "manifest")]
pub mod manifest;
pub mod message;
pub mod ui;

#[cfg(feature = "manifest")]
pub use manifest::{Manifest, ManifestError, Network, PageDecl, Permissions};
pub use message::{Action, AlbumGroup, AlbumInfo, Event, HttpMethod, HttpRequest, HttpResult, MAX_QUERY, Reply, SEARCH, ServerInfo, TrackInfo};

/// The API this app speaks. A manifest's `api` above it needs a newer app.
pub const API: u32 = 1;

/// A plugin's text as the app shows it: trimmed, no control characters, at most `limit`
/// characters.
pub fn label(s: &str, limit: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(limit).collect()
}

/// A plugin's own name for a timer, a request or a node: 1 to 64 of `a-z 0-9 - _ . :`. Only
/// ever compared, never made into a path.
pub fn valid_key(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lose_control_characters_and_stop_at_the_limit() {
        assert_eq!(label("  Now\u{7}\nplaying  ", 80), "Nowplaying");
        assert_eq!(label("ééé", 2), "éé");
    }

    #[test]
    fn keys_are_short_and_plain() {
        assert!(valid_key("discover.refresh") && valid_key("row:12"));
        assert!(!valid_key("") && !valid_key("Upper") && !valid_key("a/b") && !valid_key(&"x".repeat(65)));
    }
}
