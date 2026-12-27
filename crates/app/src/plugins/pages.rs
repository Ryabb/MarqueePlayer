//! A plugin's pages (docs/writing-plugins.md, "Pages"): an entry in the sidebar for each page
//! of a running plugin, after the app's own, and the page itself (Page.plugin, plugin.slint),
//! drawn from what the plugin last showed on it. The plugin hears `page_opened` each time it is
//! opened, `pressed` for a button pressed on it, `submitted` for Enter in a field, and `toggled`
//! for a switch turned. A tile's picture comes from `images.rs`. A page declared with
//! `sidebar = false` has no entry; it opens from the plugin's row in Settings, or by its
//! `open_page`. A page declared with `settings = true` is drawn on the plugin's own page in
//! Settings instead (`settings_opened`), and hears and is told the same.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use plugin_api::Event;
use plugin_api::ui::{Body, MAX_VALUE, Node, RowButton, Tile};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::nav::Route;
use crate::state::State;
use crate::{AppWindow, Icons, Page, PluginBlock, PluginButton, PluginTile, Plugins, SidebarEntry};

/// Tiles of a page (or of a Search section) shown with a picture, at most: what they take in
/// memory is bounded (`images::KEEP_PX`), and all of them can be kept at once (`images::MAX_KEPT`).
pub(super) const MAX_PICTURED: usize = 120;

thread_local! {
    /// What each page last showed, by plugin and page.
    static SHOWN: RefCell<HashMap<(String, String), Vec<Node>>> = RefCell::new(HashMap::new());
    /// The plugin page on screen, if one is.
    static OPEN: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// Where the user last pressed a button or Enter for a plugin: its ID and the page (or
    /// `$search`), which an `open_page` in answer needs the user to be on still; and when.
    static PRESSED_IN: RefCell<Option<(String, String, Instant)>> = const { RefCell::new(None) };
}

/// The longest after a press that its answer may still open a page or play songs: one later
/// is not taken for the user's.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// A page's sidebar entry's id (`Plugins.open`).
fn entry_id(plugin: &str, page: &str) -> String {
    format!("plugin:{plugin}/{page}")
}

/// The app's own icon of that name, or a plain one.
pub(super) fn glyph(app: &AppWindow, name: &str) -> SharedString {
    let i = app.global::<Icons>();
    match name {
        "albums" => i.get_albums(),
        "bar-chart" => i.get_bar_chart(),
        "clock" => i.get_clock(),
        "cloud" => i.get_cloud(),
        "download" => i.get_download(),
        "flame" => i.get_flame(),
        "heart" => i.get_heart(),
        "link" => i.get_link(),
        "person" => i.get_person(),
        "playlist" => i.get_playlist(),
        "radio" => i.get_radio(),
        "search" => i.get_search(),
        "sparkle" => i.get_sparkle(),
        "tag" => i.get_tag(),
        _ => i.get_note(),
    }
}

/// The sidebar entries of the running plugins' pages, by plugin in order (`sidebar::refresh`):
/// its group's id (`plugin:<id>`), its name, and its entries.
pub fn sidebar_entries(app: &AppWindow) -> Vec<(String, String, Vec<SidebarEntry>)> {
    let mut out = Vec::new();
    super::each_running(|m| {
        let entries: Vec<SidebarEntry> = m.pages.iter().filter(|p| p.sidebar).map(|p| SidebarEntry { id: entry_id(&m.id, &p.id).into(), glyph: glyph(app, &p.icon), text: p.title.as_str().into(), page: Page::Plugin, hint: tr!("A page of {}.", m.name).into(), ..Default::default() }).collect();
        if !entries.is_empty() {
            out.push((format!("plugin:{}", m.id), m.name.clone(), entries));
        }
    });
    out
}

/// The entry id and title of the plugin's first page without a sidebar entry, for its row in
/// Settings, to open it from.
pub(super) fn unlisted(m: &plugin_api::Manifest) -> Option<(String, String)> {
    m.pages.iter().find(|p| !p.sidebar && !p.settings).map(|p| (entry_id(&m.id, &p.id), p.title.clone()))
}

/// A press or Enter for `plugin` on its page `page`, or in its section of Search (`$search`).
pub(super) fn pressed_in(plugin: &str, page: &str) {
    PRESSED_IN.with(|p| *p.borrow_mut() = Some((plugin.into(), page.into(), Instant::now())));
}

/// Whether the user pressed for `plugin` within [`ANSWER_WITHIN`]: what its answer may do
/// only then.
pub(super) fn pressed_lately(plugin: &str) -> bool {
    PRESSED_IN.with(|p| p.borrow().as_ref().is_some_and(|(p, _, at)| p == plugin && at.elapsed() <= ANSWER_WITHIN))
}

/// The plugin's `open_page`, in answer to a press or Enter of the user's: its page opened, if
/// the user is still where they pressed, on that page or on Search (or at once, for an entry
/// of its chosen in a menu or one of its buttons).
pub fn open_page(st: &Rc<State>, plugin: &str, page: &str) {
    let Some(app) = st.app.upgrade() else { return };
    let here = PRESSED_IN.with(|p| match p.borrow().as_ref() {
        Some((p, from, _)) if p == plugin && from == plugin_api::SEARCH => app.global::<crate::Nav>().get_page() == Page::Search,
        // An entry of its chosen in a menu, or its button in the queue panel or on the player
        // bar: wherever that was.
        Some((p, from, _)) if p == plugin && (from == super::controls::MENU || from == plugin_api::QUEUE || from == plugin_api::PLAYER) => true,
        Some((p, from, _)) if p == plugin => OPEN.with(|o| o.borrow().as_ref().is_some_and(|(op, page)| op == plugin && page == from)),
        _ => false,
    });
    if !pressed_lately(plugin) {
        super::left_out(plugin, "open_page", "it came more than 10 s after the press");
    } else if here {
        open(st, &entry_id(plugin, page));
    } else {
        super::left_out(plugin, "open_page", "the user had gone from where they pressed");
    }
}

/// Its sidebar entry was clicked.
pub fn open(st: &Rc<State>, entry: &str) {
    let found = super::each_page(|plugin, page, title| (entry_id(plugin, page) == entry).then(|| Route::Plugin { plugin: plugin.into(), page: page.into(), title: title.into() }));
    if let Some(route) = found {
        crate::views::navigate(st, route);
    }
}

/// The page shown (`views::show`): false when its plugin no longer runs or has no such page.
pub fn fill(st: &Rc<State>, plugin: &str, page: &str) -> bool {
    let Some(app) = st.app.upgrade() else { return false };
    let Some(title) = super::each_page(|p, id, title| (p == plugin && id == page).then(|| title.to_string())) else { return false };
    let g = app.global::<Plugins>();
    g.set_open(entry_id(plugin, page).into());
    g.set_title(title.into());
    let key = (plugin.to_string(), page.to_string());
    g.set_blocks(SHOWN.with(|s| blocks(plugin, s.borrow().get(&key).map_or(&[][..], Vec::as_slice))));
    OPEN.with(|o| *o.borrow_mut() = Some(key));
    super::send(plugin, Event::PageOpened { page: page.into() });
    true
}

/// The plugin's own page in Settings opened, or it started while that is open: its page of
/// settings, if it has one, drawn there from what it last showed, and the plugin told it is
/// open, as for a page of the sidebar.
pub(super) fn settings_opened(st: &Rc<State>, plugin: &str) {
    let mut page = None;
    super::each_running(|m| {
        if m.id == plugin {
            page = m.pages.iter().find(|p| p.settings).map(|p| p.id.clone());
        }
    });
    let (Some(page), Some(app)) = (page, st.app.upgrade()) else { return };
    let key = (plugin.to_string(), page.clone());
    app.global::<Plugins>().set_blocks(SHOWN.with(|s| blocks(plugin, s.borrow().get(&key).map_or(&[][..], Vec::as_slice))));
    OPEN.with(|o| *o.borrow_mut() = Some(key));
    super::send(plugin, Event::PageOpened { page });
}

/// Another page is shown (`views::show`, once it has filled it), or a plugin's own page in
/// Settings closed.
pub fn leave() {
    OPEN.with(|o| o.borrow_mut().take());
}

/// A plugin's `show_page`: kept, and drawn if the page is on screen.
pub fn shown(st: &Rc<State>, plugin: &str, page: String, children: Vec<Node>) {
    if super::each_page(|p, id, _| (p == plugin && id == page).then_some(())).is_none() {
        return log::warn!("plugin {plugin}: show_page refused: its manifest has no page {page:?}");
    }
    let key = (plugin.to_string(), page);
    if OPEN.with(|o| o.borrow().as_ref() == Some(&key))
        && let Some(app) = st.app.upgrade()
    {
        let g = app.global::<Plugins>();
        if !redraw(&g.get_blocks(), plugin, &children) {
            g.set_blocks(blocks(plugin, &children));
        }
        g.set_shown(g.get_shown().wrapping_add(1));
    }
    SHOWN.with(|s| s.borrow_mut().insert(key, children));
}

/// Sent to the plugin of the page on screen, with that page's ID.
fn tell(event: impl FnOnce(String) -> Event) {
    if let Some((plugin, page)) = OPEN.with(|o| o.borrow().clone()) {
        pressed_in(&plugin, &page);
        super::send(&plugin, event(page));
    }
}

/// A button of the page on screen was pressed.
pub fn pressed(id: &str) {
    tell(|page| Event::Pressed { page, id: id.into() });
}

/// Enter in a field of the page on screen.
pub fn submitted(id: &str, value: &str) {
    tell(|page| Event::Submitted { page, id: id.into(), value: value.chars().take(MAX_VALUE).collect() });
}

/// A switch of the page on screen was turned. It shows so at once, and again when the page is
/// opened, until the plugin shows the page again.
pub fn toggled(st: &Rc<State>, id: &str, on: bool) {
    let Some(key) = OPEN.with(|o| o.borrow().clone()) else { return };
    SHOWN.with(|s| {
        if let Some(tree) = s.borrow_mut().get_mut(&key) {
            turn(tree, id, on);
        }
    });
    if let Some(app) = st.app.upgrade() {
        turn_block(&app.global::<Plugins>().get_blocks(), id, on);
    }
    tell(|page| Event::Toggled { page, id: id.into(), on });
}

/// The switch `id` drawn turned: only that block, so the rest, and what fields hold, stays as
/// it is.
pub(super) fn turn_block(blocks: &ModelRc<PluginBlock>, id: &str, on: bool) {
    if let Some(i) = blocks.iter().position(|b| b.kind == 5 && b.id == id) {
        blocks.set_row_data(i, PluginBlock { on, ..blocks.row_data(i).unwrap_or_default() });
    }
}

/// The switch `id` in a tree, turned.
pub(super) fn turn(nodes: &mut [Node], id: &str, on: bool) {
    for n in nodes {
        match &mut n.body {
            Body::Switch { on: o, .. } if n.id.as_deref() == Some(id) => *o = on,
            Body::Section { children, .. } => turn(children, id, on),
            _ => {}
        }
    }
}

/// Pictures of `plugin`'s came in (`images.rs`): its tiles on screen that were waiting show
/// them, and the rest of the page stays as it is.
pub fn pictures_came(st: &Rc<State>, plugin: &str) {
    if OPEN.with(|o| o.borrow().as_ref().is_none_or(|(p, _)| p != plugin)) {
        return;
    }
    let Some(app) = st.app.upgrade() else { return };
    fill_pictures(plugin, &app.global::<Plugins>().get_blocks());
}

/// Each tile of `blocks` waiting for its picture given it, if it has come.
pub(super) fn fill_pictures(plugin: &str, blocks: &ModelRc<PluginBlock>) {
    for b in blocks.iter().filter(|b| b.kind == 7) {
        for (i, t) in b.tiles.iter().enumerate() {
            if !t.has_image
                && let Some(image) = super::images::get(plugin, &t.url)
            {
                b.tiles.set_row_data(i, PluginTile { image, has_image: true, ..t });
            }
        }
    }
}

/// A plugin stopped: what its pages showed is forgotten, and one on screen gives way to Home.
/// Its page of settings, on its own page in Settings, is only no longer drawn.
pub fn forget(st: &Rc<State>, plugin: &str) {
    SHOWN.with(|s| s.borrow_mut().retain(|(p, _), _| p != plugin));
    if OPEN.with(|o| o.borrow().as_ref().is_some_and(|(p, _)| p == plugin)) {
        let Some(app) = st.app.upgrade() else { return };
        if app.global::<crate::Nav>().get_page() == Page::Plugin {
            crate::views::go(st, Page::Home);
        } else {
            leave();
            app.global::<Plugins>().set_blocks(ModelRc::default());
        }
    }
}

/// `nodes` drawn over `drawn` row by row, if they are the same blocks (kind, ID, depth) as
/// before, so the one pressed keeps the keyboard's focus, as the rest of the app's lists do. False,
/// with nothing changed, if not: then the page is drawn anew.
pub(super) fn redraw(drawn: &ModelRc<PluginBlock>, plugin: &str, nodes: &[Node]) -> bool {
    let mut next = Vec::new();
    flatten(plugin, nodes, 0, &mut next);
    let same = |(i, b): (usize, &PluginBlock)| drawn.row_data(i).is_some_and(|d| (d.kind, d.depth, &d.id) == (b.kind, b.depth, &b.id));
    if next.len() != drawn.row_count() || !next.iter().enumerate().all(same) {
        return false;
    }
    for (i, b) in next.into_iter().enumerate() {
        let d = drawn.row_data(i).unwrap_or_default();
        let (buttons, tiles) = (over(&d.buttons, b.buttons.clone()), over(&d.tiles, b.tiles.clone()));
        drawn.set_row_data(i, PluginBlock { buttons, tiles, ..b });
    }
    true
}

/// A block's buttons or tiles: `next` drawn over `drawn` when as many, so a focused one keeps
/// its focus.
fn over<T: Clone + 'static>(drawn: &ModelRc<T>, next: ModelRc<T>) -> ModelRc<T> {
    if drawn.row_count() != next.row_count() {
        return next;
    }
    for (i, x) in next.iter().enumerate() {
        drawn.set_row_data(i, x);
    }
    drawn.clone()
}

pub(super) fn blocks(plugin: &str, nodes: &[Node]) -> ModelRc<PluginBlock> {
    let mut out = Vec::new();
    flatten(plugin, nodes, 0, &mut out);
    ModelRc::new(VecModel::from(out))
}

fn flatten(plugin: &str, nodes: &[Node], depth: i32, out: &mut Vec<PluginBlock>) {
    for n in nodes {
        let b = PluginBlock { depth, id: n.id.as_deref().unwrap_or("").into(), ..Default::default() };
        match &n.body {
            Body::Section { title, note, children } => {
                out.push(PluginBlock { kind: 0, text: title.into(), note: note.into(), ..b });
                flatten(plugin, children, depth + 1, out);
            }
            Body::Text { text, tone } => out.push(PluginBlock { kind: 1, text: text.into(), tone: *tone as i32, ..b }),
            Body::Button { label, primary } => out.push(PluginBlock { kind: 2, text: label.into(), primary: *primary, ..b }),
            Body::Row { title, line, tone, status, buttons } => {
                let joined = out.last().is_some_and(|l| l.kind == 3 && l.depth == depth);
                out.push(PluginBlock { kind: 3, text: title.into(), note: line.into(), tone: *tone as i32, status: status.into(), buttons: plugin_buttons(buttons), joined, ..b });
            }
            Body::Field { label, value, placeholder, secret } => out.push(PluginBlock { kind: 4, text: label.into(), note: placeholder.into(), value: value.into(), secret: *secret, ..b }),
            Body::Switch { label, hint, on } => {
                let joined = out.last().is_some_and(|l| l.kind == 5 && l.depth == depth);
                out.push(PluginBlock { kind: 5, text: label.into(), note: hint.into(), on: *on, joined, ..b });
            }
            Body::Notice { title, text, tone, busy, button } => {
                out.push(PluginBlock { kind: 6, text: title.into(), note: text.into(), tone: *tone as i32, busy: *busy, buttons: plugin_buttons(button), ..b });
            }
            Body::Tiles { tiles } => {
                // Called by the section it is in, for a screen reader.
                let section = out.iter().rev().find(|h| h.kind == 0 && h.depth < depth).map(|h| h.text.clone()).unwrap_or_default();
                let pictured: usize = out.iter().filter(|h| h.kind == 7).map(|h| h.tiles.iter().filter(|t| !t.url.is_empty()).count()).sum();
                let tiles = plugin_tiles(plugin, tiles, MAX_PICTURED.saturating_sub(pictured));
                out.push(PluginBlock { kind: 7, text: section, tiles, ..b });
            }
        }
    }
}

fn plugin_buttons<'a>(buttons: impl IntoIterator<Item = &'a RowButton>) -> ModelRc<PluginButton> {
    let buttons: Vec<PluginButton> = buttons.into_iter().map(|x| PluginButton { id: x.id.as_str().into(), label: x.label.as_str().into() }).collect();
    ModelRc::new(VecModel::from(buttons))
}

/// Each with its picture if it has come, else asked for (`images::get`); those after the first
/// `pictured` keep their placeholder.
fn plugin_tiles(plugin: &str, tiles: &[Tile], pictured: usize) -> ModelRc<PluginTile> {
    let tiles: Vec<PluginTile> = tiles.iter().enumerate().map(|(i, t)| {
        let url = if i < pictured { t.image.as_str() } else { "" };
        let image = super::images::get(plugin, url);
        PluginTile {
            id: t.id.as_deref().unwrap_or("").into(),
            title: t.title.as_str().into(),
            line: t.line.as_str().into(),
            url: url.into(),
            has_image: image.is_some(),
            image: image.unwrap_or_default(),
            tint: crate::covers::tint_for(&t.title),
            round: t.round,
        }
    }).collect();
    ModelRc::new(VecModel::from(tiles))
}

#[cfg(test)]
mod tests {
    use plugin_api::ui::Tone;

    use super::*;

    #[test]
    fn a_tree_is_drawn_a_block_a_line_with_sections_first() {
        let tree: Vec<Node> = serde_json::from_str(r#"[
            {"kind": "section", "title": "A", "note": "n", "children": [
                {"kind": "text", "text": "t", "tone": "attention"},
                {"kind": "section", "title": "B", "children": [{"id": "go", "kind": "button", "label": "Go", "primary": true}]}
            ]},
            {"kind": "text", "text": "after"}
        ]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        let seen: Vec<_> = out.iter().map(|b| (b.kind, b.depth, b.text.as_str(), b.tone, b.id.as_str())).collect();
        assert_eq!(seen, [(0, 0, "A", 0, ""), (1, 1, "t", Tone::Attention as i32, ""), (0, 1, "B", 0, ""), (2, 2, "Go", 0, "go"), (1, 0, "after", 0, "")]);
        assert!(out[3].primary && out[0].note == "n");
    }

    #[test]
    fn rows_one_after_another_stand_together() {
        let tree: Vec<Node> = serde_json::from_str(r#"[
            {"kind": "row", "title": "1", "status": "New", "buttons": [{"id": "ok:1", "label": "OK"}]},
            {"kind": "row", "title": "2"},
            {"kind": "text", "text": "t"},
            {"kind": "row", "title": "3"}
        ]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        assert_eq!(out.iter().map(|b| b.joined).collect::<Vec<_>>(), [false, true, false, false]);
        assert_eq!((out[0].status.as_str(), out[0].buttons.row_data(0).map(|b| b.id)), ("New", Some("ok:1".into())));
    }

    #[test]
    fn a_field_brings_its_value_and_switches_stand_together() {
        let mut tree: Vec<Node> = serde_json::from_str(r#"[
            {"id": "find", "kind": "field", "label": "Look for", "value": "Aardvark", "placeholder": "An artist"},
            {"kind": "section", "title": "S", "children": [
                {"id": "a", "kind": "switch", "label": "A", "hint": "h", "on": true},
                {"id": "b", "kind": "switch", "label": "B"}
            ]}
        ]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        assert_eq!((out[0].kind, out[0].text.as_str(), out[0].note.as_str(), out[0].value.as_str()), (4, "Look for", "An artist", "Aardvark"));
        let switches: Vec<_> = out[2..].iter().map(|b| (b.kind, b.id.as_str(), b.note.as_str(), b.on, b.joined)).collect();
        assert_eq!(switches, [(5, "a", "h", true, false), (5, "b", "", false, true)]);
        // Turned on the page: kept, for when it is drawn again.
        turn(&mut tree, "b", true);
        let mut again = Vec::new();
        flatten("p", &tree, 0, &mut again);
        assert!(again[3].on && again[2].on);
    }

    #[test]
    fn a_notice_brings_its_button_when_it_has_one() {
        let tree: Vec<Node> = serde_json::from_str(r#"[
            {"kind": "notice", "title": "Looking", "text": "A moment.", "busy": true, "button": {"id": "cancel", "label": "Cancel"}},
            {"kind": "notice", "title": "Nothing here", "tone": "dim"}
        ]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        let seen: Vec<_> = out.iter().map(|b| (b.kind, b.text.as_str(), b.note.as_str(), b.tone, b.busy, b.buttons.row_count())).collect();
        assert_eq!(seen, [(6, "Looking", "A moment.", 0, true, 1), (6, "Nothing here", "", Tone::Dim as i32, false, 0)]);
        assert_eq!(out[0].buttons.row_data(0).map(|b| b.id), Some("cancel".into()));
    }

    #[test]
    fn the_same_blocks_shown_again_are_drawn_over_the_last_so_focus_stays() {
        let page = |count: &str, rows: usize| -> Vec<Node> {
            let rows: Vec<String> = (0..rows).map(|i| format!(r#"{{"id": "r{i}", "kind": "row", "title": "R", "buttons": [{{"id": "x", "label": "Remove"}}]}}"#)).collect();
            serde_json::from_str(&format!(r#"[{{"kind": "text", "text": "{count}"}}, {{"id": "add", "kind": "button", "label": "Add"}}, {}]"#, rows.join(","))).unwrap()
        };
        let drawn = blocks("p", &page("1", 2));
        let buttons = drawn.row_data(2).unwrap().buttons;
        assert!(redraw(&drawn, "p", &page("2", 2)));
        assert_eq!(drawn.row_data(0).unwrap().text, "2");
        assert!(drawn.row_data(2).unwrap().buttons == buttons, "a row's buttons drawn over too");
        assert!(!redraw(&drawn, "p", &page("3", 1)), "a row gone: drawn anew");
        assert_eq!(drawn.row_data(0).unwrap().text, "2", "left as it was");
    }

    #[test]
    fn a_secret_field_says_so() {
        let tree: Vec<Node> = serde_json::from_str(r#"[{"id": "password", "kind": "field", "label": "Password", "secret": true}, {"id": "user", "kind": "field", "label": "User name"}]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        assert_eq!(out.iter().map(|b| (b.kind, b.secret)).collect::<Vec<_>>(), [(4, true), (4, false)]);
    }

    #[test]
    fn tiles_come_as_one_block_each_with_its_placeholder() {
        let tree: Vec<Node> = serde_json::from_str(r#"[{"kind": "tiles", "tiles": [{"id": "album:1", "title": "First Light", "line": "Aardvark Quartet"}, {"title": "Aardvark Quartet", "round": true}]}]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        let tiles: Vec<_> = out[0].tiles.iter().map(|t| (t.id.to_string(), t.title.to_string(), t.line.to_string(), t.round, t.has_image)).collect();
        assert_eq!((out.len(), out[0].kind), (1, 7));
        assert_eq!(tiles, [("album:1".into(), "First Light".into(), "Aardvark Quartet".into(), false, false), (String::new(), "Aardvark Quartet".into(), String::new(), true, false)]);
        assert_eq!(out[0].tiles.row_data(0).map(|t| t.tint), Some(crate::covers::tint_for("First Light")));
        let tree: Vec<Node> = serde_json::from_str(r#"[{"kind": "section", "title": "Picks", "children": [{"kind": "section", "title": "Inner", "children": []}, {"kind": "tiles", "tiles": [{"title": "T"}]}]}]"#).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        assert_eq!((out[2].kind, out[2].text.as_str()), (7, "Picks"), "called by the section it is in");
    }

    #[test]
    fn only_the_first_tiles_of_a_page_are_given_their_pictures() {
        let tiles = |n: usize| serde_json::json!({"kind": "tiles", "tiles": (0..n).map(|i| serde_json::json!({"title": "T", "image": format!("https://e.test/{i}.png")})).collect::<Vec<_>>()});
        let tree: Vec<Node> = serde_json::from_value(serde_json::json!([tiles(100), tiles(30)])).unwrap();
        let mut out = Vec::new();
        flatten("p", &tree, 0, &mut out);
        let with = |b: &PluginBlock| b.tiles.iter().filter(|t| !t.url.is_empty()).count();
        assert_eq!((with(&out[0]), with(&out[1]), out[1].tiles.row_count()), (100, MAX_PICTURED - 100, 30));
    }
}
