//! What a running plugin adds to the app's own places (docs/writing-plugins.md, "Controls"):
//! entries in the menu of a song, an album, an artist or a playlist, under its name, and a
//! button in the queue panel's header and on the player bar.
//! Choosing one tells the plugin, as a press on one of its pages would.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use library::query;
use plugin_api::message::MAX_CHOSEN;
use plugin_api::{Event, PLAYER, Place, QUEUE};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::state::State;
use crate::{PluginControl, Plugins};

/// Where `open_page` in answer to an entry chosen in a menu was asked from (`pages::open_page`).
pub(super) const MENU: &str = "$menu";
/// Buttons in the queue panel's header, and on the player bar, of all the plugins together, at
/// most: the first plugins' in the list.
const MAX_BUTTONS: usize = 2;

thread_local! {
    /// The buttons a plugin showed on (`set_control`), by plugin and button.
    static ON: RefCell<BTreeMap<(String, String), bool>> = const { RefCell::new(BTreeMap::new()) };
}

/// A running plugin's entries for a menu.
pub struct MenuEntries {
    pub plugin: String,
    pub name: String,
    /// Each entry's ID and label.
    pub entries: Vec<(String, String)>,
}

/// The running plugins' entries for the menus of `place` (a song, an album, an artist, a
/// playlist), by plugin in order.
pub fn menu_entries(place: Place) -> Vec<MenuEntries> {
    let mut out = Vec::new();
    super::each_running(|m| {
        let entries: Vec<(String, String)> = m.controls.iter().filter(|c| c.place == place).map(|c| (c.id.clone(), c.label.clone())).collect();
        if !entries.is_empty() {
            out.push(MenuEntries { plugin: m.id.clone(), name: m.name.clone(), entries });
        }
    });
    out
}

/// The entry `id` of `plugin` chosen in the menu of `track`.
pub fn chosen(plugin: &str, id: &str, track: &library::Track) {
    super::pages::pressed_in(plugin, MENU);
    super::send(plugin, Event::MenuChosen { id: id.into(), track: super::info(track) });
}

/// The entry `id` of `plugin` chosen in the menu of album or playlist `of` (`place`: "album",
/// "playlist"); a smart playlist's songs are worked out first. Nothing is sent for one gone
/// since its menu opened.
pub fn chosen_in(st: &Rc<State>, place: &str, of: i64, plugin: &str, id: &str) {
    let (name, remote_id, tracks) = match place {
        "album" => {
            let Ok(Some(a)) = query::album(&st.db, of) else { return };
            (a.title, a.remote_id, query::album_tracks(&st.db, of))
        }
        _ if crate::playlists::smart::is_smart(st, of) => {
            let act = crate::playlists::smart::Act::Plugin { plugin: plugin.into(), id: id.into() };
            return crate::playlists::smart::act(st, of, act);
        }
        _ => {
            let Ok(Some(name)) = query::playlist_name(&st.db, of) else { return };
            (name, None, query::playlist_tracks(&st.db, of))
        }
    };
    songs(plugin, id, place, name, remote_id, &tracks.unwrap_or_default());
}

/// The entry `id` of `plugin` chosen in the menu of the artist `key`'s tile: their most
/// played songs.
pub fn chosen_artist(st: &Rc<State>, key: &str, plugin: &str, id: &str) {
    let Ok(Some(a)) = query::find_artist(&st.db, key) else { return };
    let tracks = query::artist_top_tracks(&st.db, a.id, MAX_CHOSEN).unwrap_or_default();
    songs(plugin, id, "artist", a.name, None, &tracks);
}

/// Tells `plugin` its entry `id` was chosen for `name`'s songs, the first [`MAX_CHOSEN`].
pub fn songs(plugin: &str, id: &str, place: &str, name: String, remote_id: Option<String>, tracks: &[library::Track]) {
    super::pages::pressed_in(plugin, MENU);
    let tracks = tracks.iter().take(MAX_CHOSEN).map(super::info).collect();
    super::send(plugin, Event::SongsChosen { id: id.into(), place: place.into(), name, remote_id, tracks });
}

/// The running plugins' buttons drawn (`plugins::show`, as plugins start and stop, and as one is
/// shown on or off); the model is left as it is when they are the same.
pub fn show(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let (mut queue, mut player) = (Vec::new(), Vec::new());
    super::each_running(|m| {
        for c in m.controls.iter().filter(|c| matches!(c.place, Place::Queue | Place::Player)) {
            let set = ON.with(|o| o.borrow().get(&(m.id.clone(), c.id.clone())).copied());
            // Named by its plugin, so it is not taken for the app's own.
            let tip = tr!("{}: {}", m.name, c.label);
            let b = PluginControl { plugin: m.id.as_str().into(), id: c.id.as_str().into(), tip: tip.into(), glyph: super::pages::glyph(&app, &c.icon), on: set == Some(true), switch: set.is_some() };
            if c.place == Place::Queue { queue.push(b) } else { player.push(b) }
        }
    });
    queue.truncate(MAX_BUTTONS);
    player.truncate(MAX_BUTTONS);
    let g = app.global::<Plugins>();
    if let Some(new) = changed(&g.get_queue_buttons(), queue) {
        g.set_queue_buttons(new);
    }
    if let Some(new) = changed(&g.get_player_buttons(), player) {
        g.set_player_buttons(new);
    }
}

/// The buttons `was` shows changed in place to `now` when they are the same buttons, so one
/// shown on or off keeps the keyboard; a new model when they are not.
fn changed(was: &ModelRc<PluginControl>, now: Vec<PluginControl>) -> Option<ModelRc<PluginControl>> {
    if was.row_count() != now.len() || was.iter().zip(&now).any(|(a, b)| a.plugin != b.plugin || a.id != b.id) {
        return Some(ModelRc::new(VecModel::from(now)));
    }
    for (i, b) in now.into_iter().enumerate() {
        if was.row_data(i).as_ref() != Some(&b) {
            was.set_row_data(i, b);
        }
    }
    None
}

/// Its button `id` was pressed where `page` says (`$queue`, `$player`).
pub fn pressed(plugin: &str, page: &str, id: &str) {
    if page == QUEUE || page == PLAYER {
        super::pages::pressed_in(plugin, page);
        super::send(plugin, Event::Pressed { page: page.into(), id: id.into() });
    }
}

/// Its `set_control`: the button shown on or off.
pub fn set(st: &Rc<State>, plugin: &str, id: &str, on: bool) {
    ON.with(|o| o.borrow_mut().insert((plugin.into(), id.into()), on));
    show(st);
}

/// Turned off: what it showed on is forgotten.
pub fn forget(plugin: &str) {
    ON.with(|o| o.borrow_mut().retain(|(p, _), _| p != plugin));
}
