//! A plugin's pages (docs/features/plugins.md, "Pages"): an entry in the sidebar for each page
//! of a running plugin, after the app's own, and the page itself (Page.plugin, plugin.slint),
//! drawn from what the plugin last showed on it. The plugin hears `page_opened` each time it is
//! opened, and `pressed` for a button pressed on it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use plugin_api::Event;
use plugin_api::ui::{Body, Node};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::nav::Route;
use crate::state::State;
use crate::{AppWindow, Icons, Page, PluginBlock, PluginButton, Plugins, SidebarEntry};

thread_local! {
    /// What each page last showed, by plugin and page.
    static SHOWN: RefCell<HashMap<(String, String), Vec<Node>>> = RefCell::new(HashMap::new());
    /// The plugin page on screen, if one is.
    static OPEN: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

/// A page's sidebar entry's id (`Plugins.open`).
fn entry_id(plugin: &str, page: &str) -> String {
    format!("plugin:{plugin}/{page}")
}

/// The app's own icon of that name, or a plain one.
fn glyph(app: &AppWindow, name: &str) -> SharedString {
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

/// The sidebar entries of the running plugins' pages, in order (`sidebar::refresh`).
pub fn sidebar_entries(app: &AppWindow) -> Vec<SidebarEntry> {
    let mut out = Vec::new();
    super::each_running(|m| {
        for p in &m.pages {
            out.push(SidebarEntry { id: entry_id(&m.id, &p.id).into(), glyph: glyph(app, &p.icon), text: p.title.as_str().into(), page: Page::Plugin, ..Default::default() });
        }
    });
    out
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
    g.set_blocks(SHOWN.with(|s| blocks(s.borrow().get(&key).map_or(&[][..], Vec::as_slice))));
    OPEN.with(|o| *o.borrow_mut() = Some(key));
    super::send(plugin, Event::PageOpened { page: page.into() });
    true
}

/// Another page is shown (`views::show`, before it fills the next).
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
        app.global::<Plugins>().set_blocks(blocks(&children));
    }
    SHOWN.with(|s| s.borrow_mut().insert(key, children));
}

/// A button of the page on screen was pressed.
pub fn pressed(id: &str) {
    if let Some((plugin, page)) = OPEN.with(|o| o.borrow().clone()) {
        super::send(&plugin, Event::Pressed { page, id: id.into() });
    }
}

/// A plugin stopped: what its pages showed is forgotten, and one on screen gives way to Home.
pub fn forget(st: &Rc<State>, plugin: &str) {
    SHOWN.with(|s| s.borrow_mut().retain(|(p, _), _| p != plugin));
    if OPEN.with(|o| o.borrow().as_ref().is_some_and(|(p, _)| p == plugin)) {
        crate::views::go(st, Page::Home);
    }
}

fn blocks(nodes: &[Node]) -> ModelRc<PluginBlock> {
    let mut out = Vec::new();
    flatten(nodes, 0, &mut out);
    ModelRc::new(VecModel::from(out))
}

fn flatten(nodes: &[Node], depth: i32, out: &mut Vec<PluginBlock>) {
    for n in nodes {
        let b = PluginBlock { depth, id: n.id.as_deref().unwrap_or("").into(), ..Default::default() };
        match &n.body {
            Body::Section { title, note, children } => {
                out.push(PluginBlock { kind: 0, text: title.into(), note: note.into(), ..b });
                flatten(children, depth + 1, out);
            }
            Body::Text { text, tone } => out.push(PluginBlock { kind: 1, text: text.into(), tone: *tone as i32, ..b }),
            Body::Button { label, primary } => out.push(PluginBlock { kind: 2, text: label.into(), primary: *primary, ..b }),
            Body::Row { title, line, tone, status, buttons } => {
                let joined = out.last().is_some_and(|l| l.kind == 3 && l.depth == depth);
                let buttons: Vec<PluginButton> = buttons.iter().map(|x| PluginButton { id: x.id.as_str().into(), label: x.label.as_str().into() }).collect();
                out.push(PluginBlock { kind: 3, text: title.into(), note: line.into(), tone: *tone as i32, status: status.into(), buttons: ModelRc::new(VecModel::from(buttons)), joined, ..b });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use plugin_api::ui::Tone;
    use slint::Model;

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
        flatten(&tree, 0, &mut out);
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
        flatten(&tree, 0, &mut out);
        assert_eq!(out.iter().map(|b| b.joined).collect::<Vec<_>>(), [false, true, false, false]);
        assert_eq!((out[0].status.as_str(), out[0].buttons.row_data(0).map(|b| b.id)), ("New", Some("ok:1".into())));
    }
}
