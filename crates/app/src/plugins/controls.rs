//! What a running plugin adds to the app's own places (docs/writing-plugins.md, "Controls"):
//! entries in the menu of a song, under its name. Choosing one tells the plugin, as a press on
//! one of its pages would.

use plugin_api::{Event, Place};

/// Where `open_page` in answer to an entry chosen in a menu was asked from (`pages::open_page`).
pub(super) const MENU: &str = "$menu";

/// A running plugin's entries for the menu of a song.
pub struct SongEntries {
    pub plugin: String,
    pub name: String,
    /// Each entry's ID and label.
    pub entries: Vec<(String, String)>,
}

/// The running plugins' entries for the menu of a song, by plugin in order.
pub fn song_entries() -> Vec<SongEntries> {
    let mut out = Vec::new();
    super::each_running(|m| {
        let entries: Vec<(String, String)> = m.controls.iter().filter(|c| c.place == Place::Song).map(|c| (c.id.clone(), c.label.clone())).collect();
        if !entries.is_empty() {
            out.push(SongEntries { plugin: m.id.clone(), name: m.name.clone(), entries });
        }
    });
    out
}

/// The entry `id` of `plugin` chosen in the menu of `track`.
pub fn chosen(plugin: &str, id: &str, track: &library::Track) {
    super::pages::pressed_in(plugin, MENU);
    super::send(plugin, Event::MenuChosen { id: id.into(), track: super::info(track) });
}
