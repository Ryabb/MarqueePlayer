//! A plugin's section of Search (docs/writing-plugins.md, "Search"). What is searched is told to
//! the running plugins allowed `search` (`searched`) once typing has stopped (`QUIET_MS`), and
//! only a query of 2 to `MAX_QUERY` characters without operators: one with them is a rule for
//! the library, not words to look for. A plugin's `show_search` for that query is drawn under
//! the library's results, in the plugins list's order; one for an older query is dropped. A
//! press, Enter or turn in it is told to that plugin with the page `$search`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use plugin_api::ui::Node;
use plugin_api::{Event, MAX_QUERY, SEARCH};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::state::State;
use crate::{PluginSection, Search};

/// How long typing must have stopped for a query to be told: no request a keystroke.
const QUIET_MS: u64 = 600;

thread_local! {
    /// What the plugins were last told, and what they will be once typing stops.
    static TOLD: RefCell<String> = const { RefCell::new(String::new()) };
    static NEXT: RefCell<String> = const { RefCell::new(String::new()) };
    static QUIET: slint::Timer = slint::Timer::default();
    /// Each plugin's section for the query told, in the plugins list's order.
    static SHOWN: RefCell<Vec<(String, Vec<Node>)>> = const { RefCell::new(Vec::new()) };
}

/// What a query is told as: itself, or empty for one that is too short or long, or has
/// operators.
fn told_as(query: &str, operators: bool) -> String {
    let q = query.trim();
    let n = q.chars().count();
    if operators || !(2..=MAX_QUERY).contains(&n) { String::new() } else { q.to_string() }
}

/// Search's results for `query` were shown (`views::show_search`). The plugins' sections, for
/// what was searched before, go at once; the plugins are told once typing stops.
pub fn searched(st: &Rc<State>, query: &str, operators: bool) {
    let next = told_as(query, operators);
    if NEXT.with(|n| n.replace(next.clone())) == next {
        return;
    }
    SHOWN.with(|s| s.borrow_mut().clear());
    redraw(st);
    QUIET.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(QUIET_MS), || {
            let next = NEXT.with(|n| n.borrow().clone());
            if TOLD.with(|t| t.replace(next.clone())) != next {
                let e = Event::Searched { query: next };
                super::workers(|w| w.send(e.clone()));
            }
        })
    });
}

/// A plugin's `show_search`: drawn, if it answers what is searched now.
pub fn shown(st: &Rc<State>, plugin: &str, query: String, children: Vec<Node>) {
    if query.is_empty() || TOLD.with(|t| *t.borrow() != query) || NEXT.with(|n| *n.borrow() != query) {
        return log::debug!("plugin {plugin}: show_search for a query no longer searched");
    }
    SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|(p, _)| p != plugin);
        if !children.is_empty() {
            s.push((plugin.into(), children));
        }
        s.sort_by_key(|(p, _)| super::order(p));
    });
    redraw(st);
}

/// A plugin stopped: its section goes.
pub fn forget(st: &Rc<State>, plugin: &str) {
    SHOWN.with(|s| s.borrow_mut().retain(|(p, _)| p != plugin));
    redraw(st);
}

/// Pictures of `plugin`'s came in (`images.rs`): its section shows them.
pub fn pictures_came(st: &Rc<State>, plugin: &str) {
    if SHOWN.with(|s| s.borrow().iter().any(|(p, _)| p == plugin)) {
        redraw(st);
    }
}

pub fn pressed(plugin: &str, id: &str) {
    super::send(plugin, Event::Pressed { page: SEARCH.into(), id: id.into() });
}

pub fn submitted(plugin: &str, id: &str, value: &str) {
    super::send(plugin, Event::Submitted { page: SEARCH.into(), id: id.into(), value: value.chars().take(plugin_api::ui::MAX_VALUE).collect() });
}

/// A switch in a plugin's section turned: so at once, and told.
pub fn toggled(st: &Rc<State>, plugin: &str, id: &str, on: bool) {
    SHOWN.with(|s| {
        if let Some((_, tree)) = s.borrow_mut().iter_mut().find(|(p, _)| p == plugin) {
            super::pages::turn(tree, id, on);
        }
    });
    redraw(st);
    super::send(plugin, Event::Toggled { page: SEARCH.into(), id: id.into(), on });
}

fn redraw(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let sections: Vec<PluginSection> = SHOWN.with(|s| s.borrow().iter().map(|(p, nodes)| PluginSection { plugin: p.as_str().into(), blocks: super::pages::blocks(p, nodes) }).collect());
    app.global::<Search>().set_plugins(ModelRc::new(VecModel::from(sections)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_to_look_for_are_told() {
        assert_eq!(told_as("  aardvark quartet ", false), "aardvark quartet");
        assert_eq!(told_as("a", false), "", "too short");
        assert_eq!(told_as(&"x".repeat(MAX_QUERY + 1), false), "", "too long");
        assert_eq!(told_as("aardvark year:1990s", true), "", "operators");
        assert_eq!(told_as("", false), "");
    }
}
