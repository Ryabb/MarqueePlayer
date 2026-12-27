//! Artist pages a plugin arranges (docs/writing-plugins.md, "Artist pages"). Each artist page
//! opened is told to the running plugins allowed the library (`artist_opened`), with its
//! albums; a plugin's `arrange_artist` puts them in sections of its own, and the albums it
//! leaves out stay in the page's own two, Albums and Appears on, after them. A plugin can
//! neither hide an album nor bring one in.
//!
//! The page is shown at once as the app arranges it, then again as the plugin does, once it
//! answers; an artist opened again (Back) is shown at once as the plugin last arranged it.
//! When two plugins arrange one artist, the first in the plugins list has it. An artist whose
//! page was not opened this session (the plugins were never told of it) is not arranged.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use library::Album;
use plugin_api::{AlbumGroup, AlbumInfo, Event};
use slint::ComponentHandle;

use crate::state::State;

/// Arrangements kept, by artist, before they are all forgotten.
const KEPT: usize = 256;

struct Open {
    key: String,
    name: String,
    /// Its albums, kept only while a plugin runs (`on_screen` reads them again otherwise).
    albums: Option<(Vec<Album>, Vec<Album>)>,
}

thread_local! {
    /// The artist page last opened.
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    /// Each artist's last arrangement, by artist key: the plugin's ID and its sections.
    static ARRANGED: RefCell<HashMap<String, (String, Vec<AlbumGroup>)>> = RefCell::new(HashMap::new());
    /// The artists the plugins were told of (`opened`), by key, the last `KEPT` or so.
    static TOLD: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// An artist's page opened (`views::fill_artist`): its sections as last arranged, and the
/// plugins told, of an artist in the library (`name`).
pub fn opened(key: &str, name: Option<&str>, own: Vec<Album>, appears: Vec<Album>) -> Vec<(String, Vec<Album>)> {
    let Some(name) = name else {
        OPEN.with(|o| *o.borrow_mut() = None);
        return unarranged(own, appears);
    };
    TOLD.with(|t| {
        let mut t = t.borrow_mut();
        if t.len() >= KEPT && !t.contains(key) {
            t.clear();
        }
        t.insert(key.into());
    });
    // With no plugin running, the page as the app has it, nothing copied.
    if !super::any_running(|_| true) {
        OPEN.with(|o| *o.borrow_mut() = Some(Open { key: key.into(), name: name.into(), albums: None }));
        return unarranged(own, appears);
    }
    if super::any_running(|p| p.library) {
        let event = told(key, name, &own, &appears);
        super::workers(|w| w.send(event.clone()));
    }
    let groups = ARRANGED.with(|a| a.borrow().get(key).map(|(_, g)| g.clone())).unwrap_or_default();
    let sections = arrange(&groups, &own, &appears);
    OPEN.with(|o| *o.borrow_mut() = Some(Open { key: key.into(), name: name.into(), albums: Some((own, appears)) }));
    sections
}

/// The page's own two sections, Albums and Appears on.
fn unarranged(own: Vec<Album>, appears: Vec<Album>) -> Vec<(String, Vec<Album>)> {
    let mut out = vec![(tr!("Albums"), own), (tr!("Appears on"), appears)];
    out.retain(|(_, albums)| !albums.is_empty());
    out
}

fn told(key: &str, name: &str, own: &[Album], appears: &[Album]) -> Event {
    let info = |a: &Album, appears: bool| AlbumInfo { id: a.id, title: a.title.clone(), year: a.year().map(str::to_owned), release_type: a.release_type.clone(), appears };
    let albums: Vec<AlbumInfo> = own.iter().map(|a| info(a, false)).chain(appears.iter().map(|a| info(a, true))).collect();
    Event::ArtistOpened { artist: key.into(), name: name.into(), albums }
}

/// The artist page on screen, as a plugin that starts while it is open is told it.
pub(super) fn on_screen(st: &Rc<State>) -> Option<Event> {
    let app = st.app.upgrade()?;
    if app.global::<crate::Nav>().get_page() != crate::Page::Artist {
        return None;
    }
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let o = o.as_mut()?;
        if o.albums.is_none() {
            let artist = library::query::find_artist(&st.db, &o.key).ok().flatten()?;
            o.albums = library::query::artist_albums(&st.db, artist.id).ok();
        }
        let (own, appears) = o.albums.as_ref()?;
        Some(told(&o.key, &o.name, own, appears))
    })
}

/// A plugin's `arrange_artist`: kept, and drawn if that artist's page is the one open.
pub fn arranged(st: &Rc<State>, plugin: &str, artist: String, groups: Vec<AlbumGroup>) {
    if keep(plugin, &artist, &groups) {
        redraw(st, |key| key == artist, &groups);
    }
}

/// Kept as `artist`'s arrangement, unless the plugins were not told of that artist, or an
/// earlier plugin arranges it.
fn keep(plugin: &str, artist: &str, groups: &[AlbumGroup]) -> bool {
    if !TOLD.with(|t| t.borrow().contains(artist)) {
        super::left_out(plugin, "arrange_artist", "an artist whose page was not opened");
        return false;
    }
    let earlier = ARRANGED.with(|a| a.borrow().get(artist).is_some_and(|(by, _)| by != plugin && super::order(by) < super::order(plugin)));
    if earlier {
        super::left_out(plugin, "arrange_artist", "an earlier plugin arranges that artist");
        return false;
    }
    ARRANGED.with(|a| {
        let mut a = a.borrow_mut();
        if a.len() >= KEPT {
            a.clear();
        }
        a.insert(artist.into(), (plugin.into(), groups.to_vec()));
    });
    true
}

/// A plugin stopped: its arrangements are forgotten, and the page open shown as the app arranges it.
pub fn forget(st: &Rc<State>, plugin: &str) {
    let mut keys = Vec::new();
    ARRANGED.with(|a| {
        a.borrow_mut().retain(|k, (by, _)| {
            let mine = by == plugin;
            if mine {
                keys.push(k.clone());
            }
            !mine
        })
    });
    redraw(st, |key| keys.iter().any(|k| k == key), &[]);
}

fn redraw(st: &Rc<State>, this: impl Fn(&str) -> bool, groups: &[AlbumGroup]) {
    let sections = OPEN.with(|o| o.borrow().as_ref().filter(|o| this(&o.key)).and_then(|o| o.albums.as_ref()).map(|(own, appears)| arrange(groups, own, appears)));
    if let Some(sections) = sections {
        crate::views::show_artist_sections(st, sections);
    }
}

/// The page's sections: the plugin's, with the albums of `own` and `appears` it names (each
/// once, in its order), then the page's own two with the rest.
fn arrange(groups: &[AlbumGroup], own: &[Album], appears: &[Album]) -> Vec<(String, Vec<Album>)> {
    let mut left: HashMap<i64, &Album> = own.iter().chain(appears).map(|a| (a.id, a)).collect();
    let mut out: Vec<(String, Vec<Album>)> = Vec::new();
    for g in groups {
        let albums: Vec<Album> = g.albums.iter().filter_map(|id| left.remove(id)).cloned().collect();
        out.push((g.title.clone(), albums));
    }
    let rest = |of: &[Album], left: &HashMap<i64, &Album>| of.iter().filter(|a| left.contains_key(&a.id)).cloned().collect::<Vec<_>>();
    out.push((tr!("Albums"), rest(own, &left)));
    out.push((tr!("Appears on"), rest(appears, &left)));
    out.retain(|(_, albums)| !albums.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: i64) -> Album {
        Album { id, title: format!("A{id}"), ..Default::default() }
    }

    fn ids(sections: &[(String, Vec<Album>)]) -> Vec<(&str, Vec<i64>)> {
        sections.iter().map(|(t, a)| (t.as_str(), a.iter().map(|a| a.id).collect())).collect()
    }

    #[test]
    fn unarranged_the_page_has_its_albums_then_those_it_appears_on() {
        assert_eq!(ids(&arrange(&[], &[album(1), album(2)], &[album(3)])), [("Albums", vec![1, 2]), ("Appears on", vec![3])]);
        assert_eq!(ids(&arrange(&[], &[], &[album(3)])), [("Appears on", vec![3])]);
    }

    #[test]
    fn only_an_artist_the_plugins_were_told_of_is_arranged() {
        let groups = [AlbumGroup { title: "Singles".into(), albums: vec![1] }];
        assert!(!keep("p", "n:never opened", &groups));
        opened("n:opened", Some("Opened"), vec![album(1)], vec![]);
        assert!(keep("p", "n:opened", &groups));
        assert!(ARRANGED.with(|a| a.borrow().contains_key("n:opened") && !a.borrow().contains_key("n:never opened")));
    }

    #[test]
    fn a_plugin_arranges_the_albums_it_names_and_the_rest_stay() {
        let groups = [
            AlbumGroup { title: "Singles".into(), albums: vec![2, 99, 2] },
            AlbumGroup { title: "Empty".into(), albums: vec![] },
            AlbumGroup { title: "Guest".into(), albums: vec![4] },
        ];
        let got = arrange(&groups, &[album(1), album(2)], &[album(3), album(4)]);
        assert_eq!(ids(&got), [("Singles", vec![2]), ("Guest", vec![4]), ("Albums", vec![1]), ("Appears on", vec![3])], "each once, none brought in");
    }
}
