//! What a running plugin adds to the app's own places (docs/writing-plugins.md, "Controls"):
//! entries in the menu of a song, under its name, and a button in the queue panel's header and
//! on the player bar.
//! Choosing one tells the plugin, as a press on one of its pages would.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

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

/// The running plugins' buttons drawn (`plugins::show`, as plugins start and stop, and as one is
/// shown on or off); the model is left as it is when they are the same.
pub fn show(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let (mut queue, mut player) = (Vec::new(), Vec::new());
    super::each_running(|m| {
        for c in m.controls.iter().filter(|c| c.place != Place::Song) {
            let on = ON.with(|o| o.borrow().get(&(m.id.clone(), c.id.clone())).copied().unwrap_or(false));
            // Named by its plugin, so it is not taken for the app's own.
            let tip = tr!("{}: {}", m.name, c.label);
            let b = PluginControl { plugin: m.id.as_str().into(), id: c.id.as_str().into(), tip: tip.into(), glyph: super::pages::glyph(&app, &c.icon), on };
            if c.place == Place::Queue { queue.push(b) } else { player.push(b) }
        }
    });
    queue.truncate(MAX_BUTTONS);
    player.truncate(MAX_BUTTONS);
    let g = app.global::<Plugins>();
    if differ(&g.get_queue_buttons(), &queue) {
        g.set_queue_buttons(ModelRc::new(VecModel::from(queue)));
    }
    if differ(&g.get_player_buttons(), &player) {
        g.set_player_buttons(ModelRc::new(VecModel::from(player)));
    }
}

fn differ(was: &ModelRc<PluginControl>, now: &[PluginControl]) -> bool {
    was.row_count() != now.len() || was.iter().zip(now).any(|(a, b)| a != *b)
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
