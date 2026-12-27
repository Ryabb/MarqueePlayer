//! What a plugin and the app say to each other (docs/writing-plugins.md). No runtime here.
//!
//! - [`Manifest`]: a plugin's `plugin.toml`, read and checked once ([`Manifest::parse`]); only
//!   with the feature `manifest` (on by default), which the app needs and a plugin does not.
//! - [`Event`]: what the app tells a plugin; [`Reply`]: its answer, a list of [`Action`]s.
//! - [`ui::Node`]: what a plugin's pages hold.
//!
//! A plugin's strings are shown as given (they are not in the app's catalogs), with control and
//! unseen format characters removed and their length capped ([`label`]).

#[cfg(feature = "manifest")]
pub mod manifest;
pub mod message;
pub mod ui;

#[cfg(feature = "manifest")]
pub use manifest::{ControlDecl, Manifest, ManifestError, Network, PageDecl, Permissions, Place, Update};
pub use message::{Action, AlbumGroup, AlbumInfo, Event, HttpMethod, HttpRequest, HttpResult, MAX_QUERY, PLAYER, QUEUE, Reply, SEARCH, ServerInfo, TrackInfo};

/// The API this app speaks. A manifest's `api` above it needs a newer app.
pub const API: u32 = 1;

/// A plugin's text as the app shows it: without [`unseen`] characters, each run of control
/// characters and spaces one space (so words do not run together), trimmed, at most `limit`
/// characters; empty if none of them is seen.
pub fn label(s: &str, limit: usize) -> String {
    let mut out = String::new();
    for c in s.chars().filter(|&c| !unseen(c)) {
        let space = c.is_control() || c.is_whitespace();
        if !(space && (out.is_empty() || out.ends_with(' '))) {
            out.push(if space { ' ' } else { c });
        }
    }
    let out = out.chars().take(limit).collect::<String>().trim_end().to_string();
    if out.chars().any(seen) { out } else { String::new() }
}

/// Drawn as something: not a space, nor what only changes the characters beside it (the
/// joiners, variation selectors, tags), nor the braille blank.
fn seen(c: char) -> bool {
    !(c.is_whitespace() || matches!(c, '\u{180b}'..='\u{180f}' | '\u{200c}' | '\u{200d}' | '\u{2800}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}'))
}

/// Format characters that are not seen but change how the text around them reads: the
/// direction marks, embeddings, overrides and isolates, zero-width spaces and the byte order
/// mark; and the fillers drawn as nothing (Hangul's, the combining grapheme joiner). The
/// joiners (U+200C, U+200D) stay, as emoji and several scripts need them.
pub(crate) fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}')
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
        assert_eq!(label("  Now\u{7}\nplaying  ", 80), "Now playing");
        assert_eq!(label("Line one\n\nLine\u{2028}two", 80), "Line one Line two");
        assert_eq!(label("ééé", 2), "éé");
        assert_eq!(label("ab cd", 3), "ab");
        assert_eq!(label("\u{202e}gpj.exe\u{2066}\u{200b}x\u{feff}", 80), "gpj.exex");
        assert_eq!(label("\u{200b} Name", 80), "Name");
        assert_eq!(label("\u{200b} \u{3164}", 80), "", "nothing but what is not seen");
        assert_eq!(label("👩\u{200d}💻", 80), "👩\u{200d}💻");
        for blank in ["\u{200d}", "\u{200c}\u{200d}", "\u{2800}", "\u{e0041}\u{e0042}", "\u{fe0f} \u{7}\u{200b}"] {
            assert_eq!(label(blank, 80), "", "{blank:?} is drawn as nothing");
        }
    }

    #[test]
    fn keys_are_short_and_plain() {
        assert!(valid_key("discover.refresh") && valid_key("row:12"));
        assert!(!valid_key("") && !valid_key("Upper") && !valid_key("a/b") && !valid_key(&"x".repeat(65)));
    }
}
