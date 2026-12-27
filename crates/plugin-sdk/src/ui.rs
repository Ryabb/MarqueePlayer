//! What a page holds (docs/writing-plugins.md, "Pages"): [`plugin_api::ui`]'s nodes, and
//! short ways to make the common ones.

pub use plugin_api::ui::{Body, MAX_DEPTH, MAX_NODES, MAX_ROW_BUTTONS, MAX_VALUE, Node, RowButton, Tile, Tone};

/// A heading over what it holds.
pub fn section(title: impl Into<String>, children: Vec<Node>) -> Node {
    Node { id: None, body: Body::Section { title: title.into(), note: String::new(), children } }
}

/// A paragraph, in the plain tone.
pub fn text(text: impl Into<String>) -> Node {
    Node { id: None, body: Body::Text { text: text.into(), tone: Tone::Plain } }
}

/// A button, whose press comes back as [`Event::Pressed`](crate::Event) with this `id`.
pub fn button(id: impl Into<String>, label: impl Into<String>) -> Node {
    Node { id: Some(id.into()), body: Body::Button { label: label.into(), primary: false } }
}
