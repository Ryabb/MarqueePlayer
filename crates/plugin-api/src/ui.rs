//! What a plugin's pages hold (docs/features/plugins.md, "Pages"): a tree of nodes the app
//! draws with its own widgets, so a plugin's page looks and reads like the rest of the app,
//! follows the theme and works with the keyboard and a screen reader. A plugin never brings
//! markup or code into the window.
//!
//! ```json
//! {"type": "show_page", "page": "picks", "children": [
//!   {"kind": "section", "title": "This week", "children": [
//!     {"kind": "text", "text": "Three albums for you.", "tone": "dim"},
//!     {"id": "refresh", "kind": "button", "label": "Refresh"}
//!   ]}
//! ]}
//! ```

use serde::{Deserialize, Serialize};

use crate::{label, valid_key};

/// Larger or deeper trees are refused whole: the page keeps what it showed.
pub const MAX_NODES: usize = 2000;
pub const MAX_DEPTH: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// The plugin's name for it, which a press reports ([`Event::Pressed`](crate::Event)).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(flatten)]
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    /// A heading and a line under it, over what it holds.
    Section {
        title: String,
        #[serde(default)]
        note: String,
        #[serde(default)]
        children: Vec<Node>,
    },
    Text {
        text: String,
        #[serde(default)]
        tone: Tone,
    },
    /// Reports a press, by its `id`.
    Button {
        label: String,
        #[serde(default)]
        primary: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Plain,
    /// Quieter: a note, a date.
    Dim,
    /// Something gone wrong, or waiting for the user.
    Attention,
}

/// A tree as the app may draw it: at most [`MAX_NODES`] nodes and [`MAX_DEPTH`] deep, IDs that
/// are keys, a button with an ID; its text as [`label`] has it.
pub fn prepare(nodes: &mut [Node]) -> Result<(), String> {
    let mut count = 0;
    walk(nodes, 1, &mut count)
}

fn walk(nodes: &mut [Node], depth: usize, count: &mut usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("nested more than {MAX_DEPTH} deep"));
    }
    for node in nodes {
        *count += 1;
        if *count > MAX_NODES {
            return Err(format!("more than {MAX_NODES} nodes"));
        }
        if let Some(id) = &node.id
            && !valid_key(id)
        {
            return Err(format!("node ID {:?} is not 1 to 64 of a-z 0-9 - _ . :", label(id, 64)));
        }
        match &mut node.body {
            Body::Section { title, note, children } => {
                *title = label(title, 120);
                *note = label(note, 500);
                walk(children, depth + 1, count)?;
            }
            Body::Text { text, .. } => *text = label(text, 2000),
            Body::Button { label: l, .. } => {
                if node.id.is_none() {
                    return Err("a button without an id".into());
                }
                *l = label(l, 60);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(json: &str) -> Vec<Node> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_tree_reads_as_a_plugin_writes_it() {
        let mut tree = nodes(r#"[{"kind": "section", "title": " This week\n", "children": [
            {"kind": "text", "text": "Three albums", "tone": "dim"},
            {"id": "refresh", "kind": "button", "label": "Refresh", "primary": true}
        ]}]"#);
        prepare(&mut tree).unwrap();
        let Body::Section { title, children, .. } = &tree[0].body else { panic!() };
        assert_eq!(title, "This week");
        assert_eq!(children[1], Node { id: Some("refresh".into()), body: Body::Button { label: "Refresh".into(), primary: true } });
        let back = serde_json::to_value(&tree).unwrap();
        assert_eq!(serde_json::from_value::<Vec<Node>>(back).unwrap(), tree);
    }

    #[test]
    fn large_deep_or_badly_named_trees_are_refused() {
        let text = r#"{"kind": "text", "text": "x"}"#;
        let mut big = nodes(&format!("[{}]", vec![text; MAX_NODES + 1].join(",")));
        assert!(prepare(&mut big).unwrap_err().contains("nodes"));
        let mut deep = text.to_string();
        for _ in 0..MAX_DEPTH {
            deep = format!(r#"{{"kind": "section", "title": "s", "children": [{deep}]}}"#);
        }
        assert!(prepare(&mut nodes(&format!("[{deep}]"))).unwrap_err().contains("deep"));
        assert!(prepare(&mut nodes(r#"[{"id": "Bad Id", "kind": "text", "text": "x"}]"#)).is_err());
        assert!(prepare(&mut nodes(r#"[{"kind": "button", "label": "Go"}]"#)).unwrap_err().contains("id"));
    }

    #[test]
    fn an_unknown_kind_is_an_error_for_its_whole_tree() {
        assert!(serde_json::from_str::<Vec<Node>>(r#"[{"kind": "video", "src": "x"}]"#).is_err());
    }
}
