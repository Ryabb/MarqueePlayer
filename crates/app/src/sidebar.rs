//! Settings > Interface > Sidebar: which of the sidebar's entries it lists. The entries themselves
//! (their ids, glyphs, names and pages) are in chrome.slint, `SidebarEntries.builtin`: a page added
//! later is one line there, and its switch comes with it. settings.json keeps the ids left out
//! (`sidebar_hidden`), so everything shows by default and an entry added later shows until the
//! user turns it off. An id the list does not have does nothing (and is kept, for the version
//! that has it); a fixed entry (Home, Settings) always shows. The running plugins' pages are
//! listed among them, each with its switch, by its entry's id (`plugin:<id>/<page>`). The
//! sidebar shows them under their plugin's name, after the app's own entries, a group the user
//! can fold away (`sidebar_folded`); with no plugin running, it is as it was without plugins.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::state::State;
use crate::{SidebarEntries, SidebarEntry, SidebarGroup};

/// A running plugin's group: its id (`plugin:<id>`), its name as its heading, whether it is
/// folded, and its entries (none when folded).
type Group = (String, String, bool, Vec<SidebarEntry>);

/// The entries as the settings have them: each one's `hidden`, the sidebar's own list (`shown`)
/// without those left out, and the running plugins' groups. The app's own come from `builtin`
/// each time, in the language shown now.
pub fn refresh(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let g = app.global::<SidebarEntries>();
    let (hidden, folded) = {
        let s = st.settings.borrow();
        (s.sidebar_hidden.clone(), s.sidebar_folded.clone())
    };
    let plugins = crate::plugins::pages::sidebar_entries(&app);
    let mut all: Vec<SidebarEntry> = g.get_builtin().iter().collect();
    // Settings > Interface lists the running plugins' pages after the app's own, before Now
    // playing and Settings.
    let at = all.iter().position(|e| e.id == "now_playing" || e.id == "settings").unwrap_or(all.len());
    all.splice(at..at, plugins.iter().flat_map(|(_, _, e)| e.iter().cloned()));
    let all: Vec<SidebarEntry> = all.into_iter().map(|e| SidebarEntry { hidden: left_out(&e, &hidden), ..e }).collect();
    let shown: Vec<SidebarEntry> = all.iter().filter(|e| !e.hidden && e.page != crate::Page::Plugin).cloned().collect();
    if !same(&g.get_all(), &all) {
        g.set_all(ModelRc::from(Rc::new(VecModel::from(all))));
    }
    // After `all`: until it is first set here, `shown` follows `all`, plugins' pages included.
    if !same(&g.get_shown(), &shown) {
        g.set_shown(ModelRc::from(Rc::new(VecModel::from(shown))));
    }
    // The same groups: each changed one in place, so a heading just pressed keeps the keyboard
    // focus.
    let groups = grouped(plugins, &hidden, &folded);
    let now = g.get_plugin_groups();
    let model = |(id, title, folded, entries): Group| SidebarGroup { id: id.into(), title: title.into(), folded, entries: ModelRc::from(Rc::new(VecModel::from(entries))) };
    if now.row_count() == groups.len() && now.iter().zip(&groups).all(|(a, b)| a.id == b.0.as_str()) {
        for (i, b) in groups.into_iter().enumerate() {
            if now.row_data(i).is_some_and(|a| !(a.title == b.1.as_str() && a.folded == b.2 && same(&a.entries, &b.3))) {
                now.set_row_data(i, model(b));
            }
        }
    } else {
        g.set_plugin_groups(ModelRc::from(Rc::new(VecModel::from(groups.into_iter().map(model).collect::<Vec<_>>()))));
    }
    g.set_playlists_list(!hidden.iter().any(|h| h == PLAYLISTS_LIST));
    g.set_stations_list(!hidden.iter().any(|h| h == STATIONS_LIST));
}

/// The plugins' groups as the sidebar shows them: the entries left out gone, a group left with
/// none gone too (no heading), and a folded one without its entries.
fn grouped(plugins: Vec<(String, String, Vec<SidebarEntry>)>, hidden: &[String], folded: &[String]) -> Vec<Group> {
    plugins
        .into_iter()
        .filter_map(|(id, name, entries)| {
            let entries: Vec<SidebarEntry> = entries.into_iter().filter(|e| !left_out(e, hidden)).collect();
            let fold = folded.contains(&id);
            (!entries.is_empty()).then(|| (id, name.to_uppercase(), fold, if fold { Vec::new() } else { entries }))
        })
        .collect()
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

/// A running plugin's heading pressed: its group (`plugin:<id>`) folded away, or back.
pub fn fold(st: &Rc<State>, id: &str) {
    if !id.starts_with("plugin:") {
        return;
    }
    flip(&mut st.settings.borrow_mut().sidebar_folded, id);
    st.save_settings_soon();
    refresh(st);
}

/// `id` into the list, or out of it.
fn flip(list: &mut Vec<String>, id: &str) {
    if list.iter().any(|h| h == id) {
        list.retain(|h| h != id);
    } else {
        list.push(id.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugins_group_leaves_out_what_is_hidden_and_folds() {
        let entry = |id: &str| SidebarEntry { id: id.into(), ..Default::default() };
        let plugins = || vec![("plugin:a".to_string(), "Picks".to_string(), vec![entry("plugin:a/x"), entry("plugin:a/y")]), ("plugin:b".to_string(), "Lists".to_string(), vec![entry("plugin:b/z")])];
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ids = |g: Vec<Group>| g.into_iter().map(|(id, title, folded, e)| (id, title, folded, e.iter().map(|e| e.id.to_string()).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(ids(grouped(plugins(), &[], &[])), [("plugin:a".into(), "PICKS".into(), false, s(&["plugin:a/x", "plugin:a/y"])), ("plugin:b".into(), "LISTS".into(), false, s(&["plugin:b/z"]))]);
        // A group whose entries are all left out has no heading; a folded one keeps its heading.
        assert_eq!(ids(grouped(plugins(), &s(&["plugin:b/z"]), &s(&["plugin:a"]))), [("plugin:a".into(), "PICKS".into(), true, s(&[]))]);
        assert!(grouped(Vec::new(), &[], &[]).is_empty());
    }
}
