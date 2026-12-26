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
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::state::State;
use crate::{PluginBlock, PluginSection, Search};

/// How long typing must have stopped for a query to be told: no request a keystroke.
const QUIET_MS: u64 = 600;

thread_local! {
    /// What the plugins were last told, and what they will be once typing stops. `None` since
    /// their sections went for another query: told again, even what they were told last.
    static TOLD: RefCell<Option<String>> = const { RefCell::new(None) };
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

/// What was last told, as a plugin that starts after it is told it.
pub(super) fn told() -> Option<Event> {
    TOLD.with(|t| t.borrow().clone()).filter(|q| !q.is_empty()).map(|query| Event::Searched { query })
}

/// Search's results for `query` were shown (`views::show_search`). The plugins' sections, for
/// what was searched before, go at once; the plugins are told once typing stops.
pub fn searched(st: &Rc<State>, query: &str, operators: bool) {
    let next = told_as(query, operators);
    if NEXT.with(|n| n.replace(next.clone())) == next {
        return;
    }
    if !super::any_running(|p| p.search) {
        // Nothing to take away or tell: a plugin started later is told it (`told`).
        TOLD.with(|t| *t.borrow_mut() = Some(next));
        return;
    }
    SHOWN.with(|s| s.borrow_mut().clear());
    TOLD.with(|t| t.borrow_mut().take());
    redraw(st);
    QUIET.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(QUIET_MS), || {
            let next = NEXT.with(|n| n.borrow().clone());
            if TOLD.with(|t| t.replace(Some(next.clone()))).as_ref() != Some(&next) {
                let e = Event::Searched { query: next };
                super::workers(|w| w.send(e.clone()));
            }
        })
    });
}

/// A plugin's `show_search`: drawn, if it answers what is searched now.
pub fn shown(st: &Rc<State>, plugin: &str, query: String, children: Vec<Node>) {
    if query.is_empty() || TOLD.with(|t| t.borrow().as_ref() != Some(&query)) || NEXT.with(|n| *n.borrow() != query) {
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

/// Pictures of `plugin`'s came in (`images.rs`): its section's tiles that were waiting show
/// them, and the rest stays as it is.
pub fn pictures_came(st: &Rc<State>, plugin: &str) {
    if let Some(blocks) = section(st, plugin) {
        super::pages::fill_pictures(plugin, &blocks);
    }
}

/// What `plugin`'s section on screen draws.
fn section(st: &Rc<State>, plugin: &str) -> Option<ModelRc<PluginBlock>> {
    let app = st.app.upgrade()?;
    app.global::<Search>().get_plugins().iter().find(|s| s.plugin == plugin).map(|s| s.blocks)
}

pub fn pressed(plugin: &str, id: &str) {
    super::pages::pressed_in(plugin, SEARCH);
    super::send(plugin, Event::Pressed { page: SEARCH.into(), id: id.into() });
}

pub fn submitted(plugin: &str, id: &str, value: &str) {
    super::pages::pressed_in(plugin, SEARCH);
    super::send(plugin, Event::Submitted { page: SEARCH.into(), id: id.into(), value: value.chars().take(plugin_api::ui::MAX_VALUE).collect() });
}

/// A switch in a plugin's section turned: so at once (that block only, so what its fields hold
/// stays), and told.
pub fn toggled(st: &Rc<State>, plugin: &str, id: &str, on: bool) {
    SHOWN.with(|s| {
        if let Some((_, tree)) = s.borrow_mut().iter_mut().find(|(p, _)| p == plugin) {
            super::pages::turn(tree, id, on);
        }
    });
    if let Some(blocks) = section(st, plugin) {
        super::pages::turn_block(&blocks, id, on);
    }
    super::send(plugin, Event::Toggled { page: SEARCH.into(), id: id.into(), on });
}

/// The sections drawn as `SHOWN` has them: each over what it drew before when the same
/// plugins' sections are on screen and its blocks are the same (`pages::redraw`), so a section's
/// press keeps its focus and the others are left as they are; drawn anew if not.
fn redraw(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let drawn = app.global::<Search>().get_plugins();
    let kept = SHOWN.with(|s| {
        let s = s.borrow();
        s.len() == drawn.row_count()
            && s.iter().enumerate().all(|(i, (p, _))| drawn.row_data(i).is_some_and(|d| d.plugin == p.as_str()))
            && s.iter().enumerate().all(|(i, (p, nodes))| drawn.row_data(i).is_some_and(|d| super::pages::redraw(&d.blocks, p, nodes)))
    });
    if !kept {
        let sections: Vec<PluginSection> = SHOWN.with(|s| s.borrow().iter().map(|(p, nodes)| PluginSection { plugin: p.as_str().into(), name: super::name(p).into(), blocks: super::pages::blocks(p, nodes) }).collect());
        app.global::<Search>().set_plugins(ModelRc::new(VecModel::from(sections)));
    }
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
