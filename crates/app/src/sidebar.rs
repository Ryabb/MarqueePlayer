//! Settings > Interface > Sidebar: which of the sidebar's entries it lists. The entries themselves
//! (their ids, groups, glyphs, names and pages) are in chrome.slint, `SidebarEntries.all`: a page
//! added later is one line there, and its switch comes with it. settings.json keeps the ids left
//! out (`sidebar_hidden`), so everything shows by default and an entry added later shows until
//! the user turns it off. An id the list does not have does nothing (and is kept, for the version
//! that has it); a fixed entry (Home, Settings) always shows. The running plugins' pages are
//! listed among them, each with its switch, by its entry's id (`plugin:<id>/<page>`).
//!
//! The sidebar shows them in groups (docs/features/navigation.md, "The window"): Home, Search and
//! Now playing at the top without a heading, then LIBRARY, LISTEN, and a group for each running
//! plugin with entries, headed by its name; then the playlists and the stations; Settings stays
//! at the foot. A heading folds its group away, or back: settings.json keeps those folded
//! (`sidebar_folded`: the groups' ids, and the lists' below). A group with nothing to show has no
//! heading either.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::state::State;
use crate::{SidebarEntries, SidebarEntry, SidebarGroup};

/// The group shown at the foot of the sidebar, under what scrolls.
const FOOT: &str = "foot";

/// A group: its id, heading ("" for none), whether it is folded, and its entries (none while
/// folded).
type Group = (String, String, bool, Vec<SidebarEntry>);

/// The entries as the settings have them: each one's `hidden`, the sidebar's own list (`shown`)
/// without those left out, and the same by group.
pub fn refresh(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let g = app.global::<SidebarEntries>();
    let (hidden, folded) = {
        let s = st.settings.borrow();
        (s.sidebar_hidden.clone(), s.sidebar_folded.clone())
    };
    let mut all: Vec<SidebarEntry> = g.get_all().iter().filter(|e| e.page != crate::Page::Plugin).collect();
    // The running plugins' pages, after the app's own and before Settings.
    let at = all.iter().position(|e| e.group == FOOT).unwrap_or(all.len());
    let plugins = crate::plugins::pages::sidebar_entries(&app);
    all.splice(at..at, plugins.iter().map(|(_, e)| e.clone()));
    let all: Vec<SidebarEntry> = all.into_iter().map(|e| SidebarEntry { hidden: left_out(&e, &hidden), ..e }).collect();
    let shown: Vec<SidebarEntry> = all.iter().filter(|e| !e.hidden).cloned().collect();
    let mut titles = vec![("top".to_string(), String::new()), ("library".into(), tr!("LIBRARY")), ("listen".into(), tr!("LISTEN"))];
    for (name, e) in &plugins {
        if !titles.iter().any(|(id, _)| *id == e.group.as_str()) {
            titles.push((e.group.to_string(), name.to_uppercase()));
        }
    }
    let is_folded = |id: &str| folded.iter().any(|f| f == id);
    let groups = grouped(&shown, &titles, &is_folded);
    // The same groups: each changed one in place, so a heading just pressed keeps the keyboard
    // focus.
    let now = g.get_groups();
    let changed = |a: &SidebarGroup, b: &Group| !(a.title == b.1.as_str() && a.folded == b.2 && same(&a.entries, &b.3));
    let model = |(id, title, folded, entries): Group| SidebarGroup { id: id.into(), title: title.into(), folded, entries: ModelRc::from(Rc::new(VecModel::from(entries))) };
    if now.row_count() == groups.len() && now.iter().zip(&groups).all(|(a, b)| a.id == b.0.as_str()) {
        for (i, b) in groups.into_iter().enumerate() {
            if now.row_data(i).is_some_and(|a| changed(&a, &b)) {
                now.set_row_data(i, model(b));
            }
        }
    } else {
        g.set_groups(ModelRc::from(Rc::new(VecModel::from(groups.into_iter().map(model).collect::<Vec<_>>()))));
    }
    let foot: Vec<SidebarEntry> = shown.iter().filter(|e| e.group == FOOT).cloned().collect();
    if !same(&g.get_foot(), &foot) {
        g.set_foot(ModelRc::from(Rc::new(VecModel::from(foot))));
    }
    if !same(&g.get_shown(), &shown) {
        g.set_shown(ModelRc::from(Rc::new(VecModel::from(shown))));
    }
    if !same(&g.get_all(), &all) {
        g.set_all(ModelRc::from(Rc::new(VecModel::from(all))));
    }
    g.set_playlists_list(!hidden.iter().any(|h| h == PLAYLISTS_LIST));
    g.set_stations_list(!hidden.iter().any(|h| h == STATIONS_LIST));
    g.set_playlists_folded(is_folded(PLAYLISTS_LIST));
    g.set_stations_folded(is_folded(STATIONS_LIST));
}

/// The playlists listed under the entries: not an entry, but left out (and folded) the same way.
pub const PLAYLISTS_LIST: &str = "playlists_list";
/// Your radio stations under the playlists (the STATIONS heading and its list): the same.
pub const STATIONS_LIST: &str = "stations_list";

fn left_out(e: &SidebarEntry, hidden: &[String]) -> bool {
    !e.fixed && hidden.iter().any(|h| h.as_str() == e.id.as_str())
}

fn same(model: &ModelRc<SidebarEntry>, entries: &[SidebarEntry]) -> bool {
    model.row_count() == entries.len() && model.iter().zip(entries).all(|(a, b)| a == *b)
}

/// The entries `shown`, by group, in the order of the groups' `(id, heading)`s: a group none of
/// them is in is left out. One without a heading has nothing to unfold it by, so it never folds.
fn grouped(shown: &[SidebarEntry], titles: &[(String, String)], is_folded: &dyn Fn(&str) -> bool) -> Vec<Group> {
    titles
        .iter()
        .filter_map(|(id, title)| {
            let entries: Vec<SidebarEntry> = shown.iter().filter(|e| e.group.as_str() == id).cloned().collect();
            let folded = !title.is_empty() && is_folded(id);
            (!entries.is_empty()).then(|| (id.clone(), title.clone(), folded, if folded { Vec::new() } else { entries }))
        })
        .collect()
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

/// A heading of the sidebar pressed: its group (or the playlists' or the stations' list) folded
/// away, or back.
pub fn fold(st: &Rc<State>, id: &str) {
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
    fn groups_keep_their_order_leave_out_the_empty_and_fold() {
        let entry = |id: &str, group: &str| SidebarEntry { id: id.into(), group: group.into(), ..Default::default() };
        let shown = [entry("home", "top"), entry("radio", "listen"), entry("albums", "library"), entry("plugin:p/a", "plugin:p")];
        let titles: Vec<(String, String)> = [("top", ""), ("library", "LIBRARY"), ("listen", "LISTEN"), ("plugin:q", "Q"), ("plugin:p", "P")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let ids = |g: Vec<Group>| g.into_iter().map(|(id, _, folded, e)| (id, folded, e.iter().map(|e| e.id.to_string()).collect::<Vec<_>>())).collect::<Vec<_>>();
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(ids(grouped(&shown, &titles, &|_| false)), [
            ("top".into(), false, s(&["home"])),
            ("library".into(), false, s(&["albums"])),
            ("listen".into(), false, s(&["radio"])),
            ("plugin:p".into(), false, s(&["plugin:p/a"])),
        ], "in the groups' order; one with nothing to show left out");
        assert_eq!(ids(grouped(&shown, &titles, &|id| id == "library" || id == "top")), [
            ("top".into(), false, s(&["home"])),
            ("library".into(), true, vec![]),
            ("listen".into(), false, s(&["radio"])),
            ("plugin:p".into(), false, s(&["plugin:p/a"])),
        ], "folded, a group keeps its heading; the one without a heading does not fold");
    }

    #[test]
    fn a_list_flips_in_and_out() {
        let mut v = vec!["a".to_string()];
        flip(&mut v, "b");
        flip(&mut v, "a");
        assert_eq!(v, ["b"]);
    }
}
