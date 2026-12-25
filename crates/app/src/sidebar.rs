//! Settings > Interface > Sidebar: which of the sidebar's entries it lists. The entries themselves
//! (their ids, glyphs, names and pages) are in chrome.slint, `SidebarEntries.all`: a page added
//! later is one line there, and its switch comes with it. settings.json keeps the ids left out
//! (`sidebar_hidden`), so everything shows by default and an entry added later shows until the
//! user turns it off. An id the list does not have does nothing (and is kept, for the version
//! that has it); a fixed entry (Home, Settings) always shows. The running plugins' pages are
//! listed among them, each with its switch, by its entry's id (`plugin:<id>/<page>`).

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::state::State;
use crate::{SidebarEntries, SidebarEntry};

/// The entries as the settings have them: each one's `hidden`, and the sidebar's own list
/// (`shown`) without those left out.
pub fn refresh(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let g = app.global::<SidebarEntries>();
    let hidden = st.settings.borrow().sidebar_hidden.clone();
    let mut all: Vec<SidebarEntry> = g.get_all().iter().filter(|e| e.page != crate::Page::Plugin).collect();
    // The running plugins' pages, after the app's own and before Now playing and Settings.
    let at = all.iter().position(|e| e.id == "now_playing" || e.id == "settings").unwrap_or(all.len());
    all.splice(at..at, crate::plugins::pages::sidebar_entries(&app));
    let all: Vec<SidebarEntry> = all.into_iter().map(|e| SidebarEntry { hidden: left_out(&e, &hidden), ..e }).collect();
    let shown: Vec<SidebarEntry> = all.iter().filter(|e| !e.hidden).cloned().collect();
    if !same(&g.get_shown(), &shown) {
        g.set_shown(ModelRc::from(Rc::new(VecModel::from(shown))));
    }
    if !same(&g.get_all(), &all) {
        g.set_all(ModelRc::from(Rc::new(VecModel::from(all))));
    }
    g.set_playlists_list(!hidden.iter().any(|h| h == PLAYLISTS_LIST));
    g.set_stations_list(!hidden.iter().any(|h| h == STATIONS_LIST));
}

/// The playlists listed under the entries: not an entry, but left out the same way.
pub const PLAYLISTS_LIST: &str = "playlists_list";
/// Your radio stations under the playlists (the STATIONS heading and its list): the same.
pub const STATIONS_LIST: &str = "stations_list";

fn left_out(e: &SidebarEntry, hidden: &[String]) -> bool {
    !e.fixed && hidden.iter().any(|h| h.as_str() == e.id.as_str())
}

fn same(model: &ModelRc<SidebarEntry>, entries: &[SidebarEntry]) -> bool {
    model.row_count() == entries.len() && model.iter().zip(entries).all(|(a, b)| a == *b)
}

/// Its switch in Settings > Interface: the entry `id` shown, or left out (or the playlists' list,
/// `PLAYLISTS_LIST`, or the stations', `STATIONS_LIST`). A fixed entry, or one the sidebar
/// does not have, is left as it is.
pub fn toggle(st: &Rc<State>, id: &str) {
    let Some(app) = st.app.upgrade() else { return };
    if id != PLAYLISTS_LIST && id != STATIONS_LIST {
        let Some(entry) = app.global::<SidebarEntries>().get_all().iter().find(|e| e.id.as_str() == id) else { return };
        if entry.fixed {
            return;
        }
    }
    flip(&mut st.settings.borrow_mut().sidebar_hidden, id);
    st.save_settings_soon();
    refresh(st);
}

/// `id` into the list left out, or out of it.
fn flip(hidden: &mut Vec<String>, id: &str) {
    if hidden.iter().any(|h| h == id) {
        hidden.retain(|h| h != id);
    } else {
        hidden.push(id.to_owned());
    }
}
