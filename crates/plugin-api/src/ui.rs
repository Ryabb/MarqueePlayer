//! What a plugin's pages hold (docs/writing-plugins.md, "Pages"): a tree of nodes the app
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
    /// The plugin's name for it, which a press reports ([`Event::Pressed`](crate::Event)), and
    /// a field's Enter or a switch's turn.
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
    /// A line of a list: a title, a quieter line under it (in `tone`), a status, and buttons at
    /// its right. Rows one after another stand together, as a list.
    Row {
        title: String,
        #[serde(default)]
        line: String,
        #[serde(default)]
        tone: Tone,
        #[serde(default)]
        status: String,
        #[serde(default)]
        buttons: Vec<RowButton>,
    },
    /// A one-line text box, its `label` over it and a `placeholder` in it while it is empty.
    /// Enter reports what it holds ([`Event::Submitted`](crate::Event)), by its `id`. It shows
    /// `value` each time the page is drawn, in place of what was typed; `secret` hides what is
    /// typed, as a password's box does.
    Field {
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        placeholder: String,
        #[serde(default)]
        secret: bool,
    },
    /// A setting: its `label`, a quieter `hint` under it, and a switch at its right. A turn
    /// reports where it is now ([`Event::Toggled`](crate::Event)), by its `id`. Switches one
    /// after another stand together, as in Settings.
    Switch {
        label: String,
        #[serde(default)]
        hint: String,
        #[serde(default)]
        on: bool,
    },
    /// Where the page stands, on its own and centred: loading (`busy`, with the app's own mark
    /// of work under way), failed (in the `attention` tone) or empty. A `button` under it
    /// reports its `id` as a row's does (Try again).
    Notice {
        title: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        tone: Tone,
        #[serde(default)]
        busy: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<RowButton>,
    },
    /// Tiles side by side, wrapping, as the app's album grids: albums, artists, playlists. Each
    /// tile counts as a node.
    Tiles { tiles: Vec<Tile> },
}

/// One of [`Body::Tiles`]: a picture, with a `title` and a quieter `line` under it. Until it
/// has one, a placeholder in a colour of its title's stands in, as for an album without a cover.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    /// A press reports it, as a button's does; a tile without one is only shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub line: String,
    /// Its picture's `https://` (or `http://`) address, on a host the plugin may reach: the app
    /// fetches it, as it does a station's logo. The placeholder stays when there is none, or it
    /// cannot be had.
    #[serde(default)]
    pub image: String,
    /// Round, for a person, as the app's artist tiles.
    #[serde(default)]
    pub round: bool,
}

/// The most a field holds, in characters: its `value`, and what `submitted` reports. Room for an
/// address pasted from a browser, which for a sign-in can run to a few thousand.
pub const MAX_VALUE: usize = 8192;

/// A row's or a notice's button: a press reports its `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RowButton {
    pub id: String,
    pub label: String,
}

/// A row has room for a few.
pub const MAX_ROW_BUTTONS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Plain,
    /// Quieter: a note, a date.
    Dim,
    /// Something gone wrong, or waiting for the user.
    Attention,
}

/// A tone a later app may add reads as plain, so a page that uses one still draws here.
impl<'de> Deserialize<'de> for Tone {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(d)?.as_str() {
            "dim" => Tone::Dim,
            "attention" => Tone::Attention,
            _ => Tone::Plain,
        })
    }
}

/// A tree as the app may draw it: at most [`MAX_NODES`] nodes and [`MAX_DEPTH`] deep, its
/// text nodes [`MAX_TEXT`] characters at most together, IDs that are keys, a button, field or
/// switch with an ID; its text as [`label`] has it.
pub fn prepare(nodes: &mut [Node]) -> Result<(), String> {
    let (mut count, mut text) = (0, 0);
    walk(nodes, 1, &mut count, &mut text)
}

/// The most characters a page's (or a Search section's) text nodes hold together: a long
/// article's worth, which the window lays out at once.
pub const MAX_TEXT: usize = 64 * 1024;

fn walk(nodes: &mut [Node], depth: usize, count: &mut usize, chars: &mut usize) -> Result<(), String> {
    // A section with nothing in it at the deepest level holds nothing deeper.
    if depth > MAX_DEPTH && !nodes.is_empty() {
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
                walk(children, depth + 1, count, chars)?;
            }
            Body::Text { text, .. } => {
                *text = label(text, 2000);
                *chars += text.chars().count();
                if *chars > MAX_TEXT {
                    return Err(format!("more than {MAX_TEXT} characters of text"));
                }
            }
            Body::Button { label: l, .. } => {
                if node.id.is_none() {
                    return Err("a button without an id".into());
                }
                *l = label(l, 60);
            }
            Body::Row { title, line, status, buttons, .. } => {
                if buttons.len() > MAX_ROW_BUTTONS {
                    return Err(format!("a row with more than {MAX_ROW_BUTTONS} buttons"));
                }
                *title = label(title, 200);
                *line = label(line, 500);
                *status = label(status, 30);
                buttons.iter_mut().try_for_each(row_button)?;
            }
            Body::Field { label: l, value, placeholder, .. } => {
                if node.id.is_none() {
                    return Err("a field without an id".into());
                }
                *l = label(l, 120);
                *value = value.chars().filter(|&c| !c.is_control() && !crate::unseen(c)).take(MAX_VALUE).collect();
                *placeholder = label(placeholder, 120);
            }
            Body::Switch { label: l, hint, .. } => {
                if node.id.is_none() {
                    return Err("a switch without an id".into());
                }
                *l = label(l, 120);
                *hint = label(hint, 500);
            }
            Body::Notice { title, text, button, .. } => {
                *title = label(title, 120);
                *text = label(text, 500);
                button.iter_mut().try_for_each(row_button)?;
            }
            Body::Tiles { tiles } => {
                *count += tiles.len();
                if *count > MAX_NODES {
                    return Err(format!("more than {MAX_NODES} nodes"));
                }
                for t in tiles {
                    if let Some(id) = &t.id
                        && !valid_key(id)
                    {
                        return Err(format!("tile ID {:?} is not 1 to 64 of a-z 0-9 - _ . :", label(id, 64)));
                    }
                    t.title = label(&t.title, 200);
                    t.line = label(&t.line, 200);
                    t.image = t.image.trim().to_string();
                    if t.image.len() > 2048 {
                        return Err("a tile's image address over 2048 bytes".into());
                    }
                }
            }
        }
    }
    Ok(())
}

fn row_button(b: &mut RowButton) -> Result<(), String> {
    if !valid_key(&b.id) {
        return Err(format!("button ID {:?} is not 1 to 64 of a-z 0-9 - _ . :", label(&b.id, 64)));
    }
    b.label = label(&b.label, 40);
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
        // Eight sections, the deepest empty: nothing deeper than eight.
        let mut deepest = r#"{"kind": "section", "title": "s"}"#.to_string();
        for _ in 1..MAX_DEPTH {
            deepest = format!(r#"{{"kind": "section", "title": "s", "children": [{deepest}]}}"#);
        }
        prepare(&mut nodes(&format!("[{deepest}]"))).unwrap();
        assert!(prepare(&mut nodes(r#"[{"id": "Bad Id", "kind": "text", "text": "x"}]"#)).is_err());
        assert!(prepare(&mut nodes(r#"[{"kind": "button", "label": "Go"}]"#)).unwrap_err().contains("id"));
        assert!(prepare(&mut nodes(r#"[{"kind": "row", "title": "x", "buttons": [{"id": "A B", "label": "Go"}]}]"#)).is_err());
        let five = [r#"{"id": "b", "label": "B"}"#; MAX_ROW_BUTTONS + 1].join(",");
        assert!(prepare(&mut nodes(&format!(r#"[{{"kind": "row", "title": "x", "buttons": [{five}]}}]"#))).unwrap_err().contains("buttons"));
        let long = format!(r#"{{"kind": "text", "text": "{}"}}"#, "x".repeat(2000));
        let fits = MAX_TEXT / 2000;
        prepare(&mut nodes(&format!("[{}]", vec![long.as_str(); fits].join(",")))).unwrap();
        assert!(prepare(&mut nodes(&format!("[{}]", vec![long.as_str(); fits + 1].join(",")))).unwrap_err().contains("characters"));
    }

    #[test]
    fn a_tone_this_app_does_not_know_is_drawn_plain() {
        let mut tree = nodes(r#"[{"kind": "text", "text": "Done", "tone": "success"}]"#);
        prepare(&mut tree).unwrap();
        assert_eq!(tree[0].body, Body::Text { text: "Done".into(), tone: Tone::Plain });
    }

    #[test]
    fn a_row_reads_with_its_status_and_buttons() {
        let mut tree = nodes(r#"[{"kind": "row", "title": "An album", "line": "Waiting for you", "tone": "attention", "status": "Requested",
            "buttons": [{"id": "approve:7", "label": "Approve"}, {"id": "decline:7", "label": "Decline"}]}]"#);
        prepare(&mut tree).unwrap();
        let Body::Row { status, buttons, tone, .. } = &tree[0].body else { panic!() };
        assert_eq!((status.as_str(), *tone, buttons[1].id.as_str()), ("Requested", Tone::Attention, "decline:7"));
    }

    #[test]
    fn a_field_and_a_switch_need_an_id_and_keep_their_text_short() {
        let mut tree = nodes(&format!(r#"[{{"id": "find", "kind": "field", "label": "Look for", "value": " {}\u0007", "placeholder": "An artist"}},
            {{"id": "new-only", "kind": "switch", "label": "Only new", "hint": "Leave out what you have", "on": true}}]"#, "x".repeat(MAX_VALUE)));
        prepare(&mut tree).unwrap();
        let Body::Field { label, value, placeholder, secret } = &tree[0].body else { panic!() };
        assert_eq!((label.as_str(), value.chars().count(), value.starts_with(" x"), placeholder.as_str(), *secret), ("Look for", MAX_VALUE, true, "An artist", false));
        assert_eq!(tree[1].body, Body::Switch { label: "Only new".into(), hint: "Leave out what you have".into(), on: true });
        let password = nodes(r#"[{"id": "password", "kind": "field", "label": "Password", "secret": true}]"#);
        assert!(matches!(password[0].body, Body::Field { secret: true, .. }));
        assert!(prepare(&mut nodes(r#"[{"kind": "field"}]"#)).unwrap_err().contains("field"));
        let mut turned = nodes(r#"[{"id": "f", "kind": "field", "label": "L", "value": "a\u202eb\u200bc"}]"#);
        prepare(&mut turned).unwrap();
        assert!(matches!(&turned[0].body, Body::Field { value, .. } if value == "abc"), "no direction overrides nor zero-width spaces");
        assert!(prepare(&mut nodes(r#"[{"kind": "switch", "label": "x"}]"#)).unwrap_err().contains("switch"));
    }

    #[test]
    fn a_notice_reads_with_its_button_or_without_one() {
        let mut tree = nodes(r#"[{"kind": "notice", "title": "Could not reach the server", "text": "It did not answer.", "tone": "attention", "button": {"id": "retry", "label": " Try again "}},
            {"kind": "notice", "title": "Looking", "busy": true}]"#);
        prepare(&mut tree).unwrap();
        let Body::Notice { tone, busy, button, .. } = &tree[0].body else { panic!() };
        assert_eq!((*tone, *busy, button.as_ref().map(|b| (b.id.as_str(), b.label.as_str()))), (Tone::Attention, false, Some(("retry", "Try again"))));
        assert!(matches!(&tree[1].body, Body::Notice { busy: true, button: None, .. }));
        assert!(prepare(&mut nodes(r#"[{"kind": "notice", "title": "x", "button": {"id": "Try Again", "label": "Go"}}]"#)).unwrap_err().contains("button ID"));
    }

    #[test]
    fn tiles_read_and_count_as_nodes() {
        let mut tree = nodes(r#"[{"kind": "tiles", "tiles": [{"id": "album:1", "title": " First Light ", "line": "Aardvark Quartet"},
            {"title": "Aardvark Quartet", "round": true}]}]"#);
        prepare(&mut tree).unwrap();
        let Body::Tiles { tiles } = &tree[0].body else { panic!() };
        assert_eq!((tiles[0].id.as_deref(), tiles[0].title.as_str(), tiles[1].id.is_none(), tiles[1].round), (Some("album:1"), "First Light", true, true));
        assert!(prepare(&mut nodes(r#"[{"kind": "tiles", "tiles": [{"id": "Album 1", "title": "x"}]}]"#)).unwrap_err().contains("tile ID"));
        let mut pictured = nodes(r#"[{"kind": "tiles", "tiles": [{"title": "x", "image": " https://img.example.com/1.jpg "}]}]"#);
        prepare(&mut pictured).unwrap();
        assert!(matches!(&pictured[0].body, Body::Tiles { tiles } if tiles[0].image == "https://img.example.com/1.jpg"));
        let far = format!(r#"[{{"kind": "tiles", "tiles": [{{"title": "x", "image": "https://img.example.com/{}"}}]}}]"#, "x".repeat(2048));
        assert!(prepare(&mut nodes(&far)).unwrap_err().contains("image"));
        let tile = r#"{"title": "x"}"#;
        let mut big = nodes(&format!(r#"[{{"kind": "tiles", "tiles": [{}]}}]"#, vec![tile; MAX_NODES].join(",")));
        assert!(prepare(&mut big).unwrap_err().contains("nodes"), "the node holding them counts too");
    }

    #[test]
    fn an_unknown_kind_is_an_error_for_its_whole_tree() {
        assert!(serde_json::from_str::<Vec<Node>>(r#"[{"kind": "video", "src": "x"}]"#).is_err());
    }
}
