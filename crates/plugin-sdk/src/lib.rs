//! Writing a Marquee Player plugin in Rust (docs/writing-plugins.md, "Writing it in Rust"). A
//! plugin is a type that answers each [`Event`] with a list of [`Action`]s; [`export!`]
//! makes it the module's, with the exports the app calls and the JSON read and written for it.
//!
//! ```
//! use marquee_plugin::{Action, Event, Plugin};
//!
//! #[derive(Default)]
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn event(&mut self, event: Event) -> Vec<Action> {
//!         match event {
//!             Event::Started { .. } => vec![marquee_plugin::notify("Hello")],
//!             _ => vec![],
//!         }
//!     }
//! }
//!
//! marquee_plugin::export!(Hello);
//! ```
//!
//! The app's functions ([`log`], [`now`], [`random`], [`storage`]) are the module's `marquee`
//! imports when built for `wasm32`. Built for anything else they are stand-ins (standard error,
//! the system clock, a store in memory), so a plugin's own logic can be tried with `cargo test`.

mod host;
pub mod ui;

pub use host::{Level, Refused, debug, error, info, log, now, random, storage, warn};
pub use plugin_api::message::{MAX_ACTIONS, MAX_AHEAD, MAX_CHOSEN, MAX_QUEUE_ADD};
pub use plugin_api::{API, Action, AlbumGroup, AlbumInfo, Event, HttpMethod, HttpRequest, HttpResult, MAX_QUERY, PLAYER, QUEUE, SEARCH, ServerInfo, TrackInfo, label, valid_key};

/// A plugin: made with [`Default`] before the first event (`started`), then sent each event in
/// turn, never two at once. The actions it answers with are carried out in order.
pub trait Plugin: Default {
    fn event(&mut self, event: Event) -> Vec<Action>;
}

/// One message in, the reply's JSON out, as the module's `mp_event` answers: empty when there is
/// nothing to do. An event of a later app than the plugin was built for comes to it as
/// [`Event::Unknown`]; one that does not read at all is logged and gets an empty reply. Past
/// [`MAX_ACTIONS`], which the app would refuse the whole reply for, actions are left out and
/// that is logged.
pub fn handle<P: Plugin>(plugin: &mut P, message: &[u8]) -> Vec<u8> {
    let event = match serde_json::from_slice::<Event>(message) {
        Ok(event) => event,
        Err(e) => {
            warn(&format!("an event that does not read: {e}"));
            return Vec::new();
        }
    };
    let mut actions = plugin.event(event);
    if actions.len() > MAX_ACTIONS {
        warn(&format!("{} actions in one reply: those past {MAX_ACTIONS} are left out", actions.len()));
        actions.truncate(MAX_ACTIONS);
    }
    if actions.is_empty() {
        return Vec::new();
    }
    let mut reply = b"{\"actions\":".to_vec();
    serde_json::to_writer(&mut reply, &actions).expect("actions serialize");
    reply.push(b'}');
    reply
}

/// A short message at the bottom of the window.
pub fn notify(text: impl Into<String>) -> Action {
    Action::Notify { text: text.into() }
}

/// What the page `page` (an ID from the manifest's `[[pages]]`) shows, in place of what it showed.
pub fn show_page(page: impl Into<String>, children: Vec<ui::Node>) -> Action {
    Action::ShowPage { page: page.into(), children }
}

/// The page `page` opened on screen, as its sidebar entry would; the app takes it only in answer
/// to a `pressed`, `submitted`, `menu_chosen` or `songs_chosen` (a "Sign in" button opening a
/// page kept out of the sidebar).
pub fn open_page(page: impl Into<String>) -> Action {
    Action::OpenPage { page: page.into() }
}

/// Songs added to the end of the queue `queue` (as the last `queue_changed` told it), by the music
/// server's IDs: 1 to [`MAX_QUEUE_ADD`], one at a time and at most one a second, none while
/// [`MAX_AHEAD`] tracks are ahead. Answered with `queue_added`, which names the IDs the library
/// does not have, or `refused`. Needs the `queue` permission.
pub fn queue_add(queue: u64, remote_ids: impl IntoIterator<Item = impl Into<String>>) -> Action {
    Action::QueueAdd { queue, remote_ids: remote_ids.into_iter().map(Into::into).collect() }
}

/// Songs played in place of the queue, from the first, by the music server's IDs (1 to
/// [`MAX_QUEUE_ADD`]); the app takes it only in answer to a `pressed`, `submitted`,
/// `menu_chosen` or `songs_chosen` (a Play button on a mix, "Start radio" in the menu of a
/// song or an album). Answered with `queue_added` for the queue it then is, which names the IDs
/// the library does not have, or `refused`. Needs the `queue` permission.
pub fn queue_play(remote_ids: impl IntoIterator<Item = impl Into<String>>) -> Action {
    Action::QueuePlay { remote_ids: remote_ids.into_iter().map(Into::into).collect() }
}

/// Its button `id` (`[[controls]]`) shown on, as a switch is, or off.
pub fn set_control(id: impl Into<String>, on: bool) -> Action {
    Action::SetControl { id: id.into(), on }
}

/// Makes `$plugin` (a [`Plugin`]) the module's: on `wasm32` it exports `mp_alloc`, `mp_free` and
/// `mp_event`, and a panic is logged as an error before the module stops. Elsewhere it exports
/// nothing, so a plugin's crate still builds for its tests. Use it once, at the crate's root.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        #[cfg(target_arch = "wasm32")]
        const _: () = {
            ::std::thread_local! {
                static PLUGIN: ::core::cell::RefCell<::core::option::Option<$plugin>> = const { ::core::cell::RefCell::new(::core::option::Option::None) };
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn mp_alloc(len: i32) -> i32 {
                $crate::__abi::alloc(len)
            }

            /// # Safety
            /// What `mp_alloc` or `mp_event` gave, once.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn mp_free(ptr: i32, len: i32) {
                unsafe { $crate::__abi::free(ptr, len) }
            }

            /// # Safety
            /// A message the app placed with `mp_alloc`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn mp_event(ptr: i32, len: i32) -> i64 {
                PLUGIN.with_borrow_mut(|plugin| unsafe { $crate::__abi::event(plugin, ptr, len) })
            }
        };
        // Elsewhere nothing is exported, but the plugin is in use all the same (no dead code).
        #[cfg(not(target_arch = "wasm32"))]
        const _: fn(&mut $plugin, &[u8]) -> ::std::vec::Vec<u8> = $crate::handle::<$plugin>;
    };
}

/// What [`export!`] calls: the module's side of docs/writing-plugins.md, "How a module talks to
/// the app". Memory goes back and forth as boxed byte slices, so what one side allocates the
/// other can free.
#[doc(hidden)]
pub mod __abi {
    use std::alloc::Layout;
    use std::ptr::{NonNull, slice_from_raw_parts_mut};

    use crate::Plugin;

    pub fn alloc(len: i32) -> i32 {
        let len = len as u32 as usize;
        if len == 0 {
            return NonNull::<u8>::dangling().as_ptr() as usize as i32;
        }
        let layout = Layout::array::<u8>(len).expect("a 32-bit length");
        // SAFETY: the layout is not zero-sized.
        let ptr = unsafe { std::alloc::alloc(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        ptr as usize as i32
    }

    /// # Safety
    /// `ptr` and `len` are what [`alloc`] or [`give`] gave, not yet taken.
    pub unsafe fn take(ptr: i32, len: i32) -> Box<[u8]> {
        // SAFETY: allocated as `[u8; len]`, which is the layout of a boxed slice of `len`.
        unsafe { Box::from_raw(slice_from_raw_parts_mut(ptr as u32 as usize as *mut u8, len as u32 as usize)) }
    }

    /// # Safety
    /// As [`take`].
    pub unsafe fn free(ptr: i32, len: i32) {
        drop(unsafe { take(ptr, len) });
    }

    /// Hands `bytes` over as `ptr << 32 | len`; [`free`] takes them back.
    pub fn give(bytes: Vec<u8>) -> i64 {
        let len = bytes.len() as u32;
        let ptr = Box::into_raw(bytes.into_boxed_slice()) as *mut u8 as usize as u32;
        (i64::from(ptr) << 32) | i64::from(len)
    }

    /// # Safety
    /// `ptr` and `len` are a message placed with [`alloc`].
    pub unsafe fn event<P: Plugin>(plugin: &mut Option<P>, ptr: i32, len: i32) -> i64 {
        let message = unsafe { take(ptr, len) };
        let plugin = plugin.get_or_insert_with(|| {
            // "panicked at src/lib.rs:12:5: why" (the log keeps no line breaks).
            std::panic::set_hook(Box::new(|info| crate::error(&info.to_string().replace('\n', " "))));
            P::default()
        });
        give(crate::handle(plugin, &message))
    }
}

#[cfg(test)]
mod tests {
    use plugin_api::Reply;

    use super::*;
    use crate::ui::{button, section, text};

    /// Counts presses of its button, the count kept in storage.
    #[derive(Default)]
    struct Counter(u32);

    impl Plugin for Counter {
        fn event(&mut self, event: Event) -> Vec<Action> {
            match event {
                Event::Started { .. } => {
                    self.0 = storage::get("count").and_then(|c| c.parse().ok()).unwrap_or(0);
                    vec![show_page("main", vec![section("Count", vec![text(self.0.to_string()), button("add", "Add")])])]
                }
                Event::Pressed { id, .. } if id == "add" => {
                    self.0 += 1;
                    storage::set("count", &self.0.to_string()).unwrap();
                    vec![notify(format!("{} now", self.0))]
                }
                Event::Pressed { id, .. } if id == "reset" => vec![open_page("reset")],
                _ => vec![],
            }
        }
    }

    fn reply(plugin: &mut impl Plugin, message: &str) -> Vec<Action> {
        let reply = Reply::parse(&handle(plugin, message.as_bytes())).unwrap();
        assert!(reply.refused.is_empty(), "{:?}", reply.refused);
        reply.actions
    }

    #[test]
    fn a_reply_reads_as_the_app_reads_it() {
        let mut c = Counter::default();
        let [Action::ShowPage { page, children }] = &reply(&mut c, r#"{"type":"started","api":1}"#)[..] else { panic!() };
        assert_eq!((page.as_str(), children.len()), ("main", 1));
        assert_eq!(reply(&mut c, r#"{"type":"pressed","page":"main","id":"add"}"#), [notify("1 now")]);
        assert_eq!(reply(&mut c, r#"{"type":"pressed","page":"main","id":"reset"}"#), [open_page("reset")]);
        assert_eq!(reply(&mut Counter::default(), r#"{"type":"started","api":1}"#).len(), 1);
        assert_eq!(storage::get("count").as_deref(), Some("1"));
    }

    #[test]
    fn tiles_an_artist_page_and_search_are_made_with_this_crate_alone() {
        let tile = ui::Tile { id: Some("t".into()), title: "A".into(), line: String::new(), image: String::new(), round: true };
        let node = ui::Node { id: None, body: ui::Body::Tiles { tiles: vec![tile] } };
        let arranged = Action::ArrangeArtist { artist: "a".into(), sections: vec![AlbumGroup { title: "Live".into(), albums: vec![1] }] };
        let searched = Action::ShowSearch { query: "ab".into(), children: vec![node] };
        assert!(serde_json::to_string(&[arranged, searched]).unwrap().contains(r#""round":true"#));
        assert!(SEARCH.starts_with('$') && MAX_QUERY > 2 && ui::MAX_VALUE > MAX_QUERY);
        let _: fn(&AlbumInfo) -> &str = |a| &a.title;
    }

    #[test]
    fn a_plugin_that_keeps_the_queue_going_is_made_with_this_crate_alone() {
        #[derive(Default)]
        struct TopUp;
        impl Plugin for TopUp {
            fn event(&mut self, event: Event) -> Vec<Action> {
                match event {
                    Event::QueueChanged { queue, ahead: 0..2, repeat: false, current: Some(_), .. } => vec![queue_add(queue, ["s-1", "s-2"])],
                    _ => vec![],
                }
            }
        }
        let told = r#"{"type":"queue_changed","queue":7,"ahead":1,"repeat":false,"current":{"title":"T","artist":"A","album":"B","album_artist":"A","duration":1.0,"library_id":3,"remote_id":"s-0"}}"#;
        assert_eq!(reply(&mut TopUp, told), [Action::QueueAdd { queue: 7, remote_ids: vec!["s-1".into(), "s-2".into()] }]);
        assert!(reply(&mut TopUp, r#"{"type":"queue_added","queue":7,"added":1,"missing":["s-2"]}"#).is_empty());
        assert!(told.len() > MAX_AHEAD && MAX_AHEAD > MAX_QUEUE_ADD);
    }

    #[test]
    fn a_plugin_that_plays_a_mix_at_a_press_is_made_with_this_crate_alone() {
        #[derive(Default)]
        struct Mix;
        impl Plugin for Mix {
            fn event(&mut self, event: Event) -> Vec<Action> {
                match event {
                    Event::Pressed { id, .. } if id == "play" => vec![queue_play(["s-1", "s-2"])],
                    // Its button in the queue panel, a switch.
                    Event::Pressed { page, id } if page == QUEUE && id == "keep" => vec![set_control("keep", true)],
                    // Its entry in the menu of a song: radio from that song.
                    Event::MenuChosen { id, track } if id == "radio" => track.remote_id.map(|s| queue_play([s])).into_iter().collect(),
                    // Its entry in the menu of an album: its songs, the last first.
                    Event::SongsChosen { tracks, .. } => vec![queue_play(tracks.into_iter().rev().filter_map(|t| t.remote_id))],
                    _ => vec![],
                }
            }
        }
        let pressed = r#"{"type":"pressed","page":"mix","id":"play"}"#;
        assert_eq!(reply(&mut Mix, pressed), [Action::QueuePlay { remote_ids: vec!["s-1".into(), "s-2".into()] }]);
        let chosen = r#"{"type":"menu_chosen","id":"radio","track":{"title":"T","artist":"A","album":"B","album_artist":"A","duration":1.0,"library_id":3,"remote_id":"s-0"}}"#;
        assert_eq!(reply(&mut Mix, chosen), [Action::QueuePlay { remote_ids: vec!["s-0".into()] }]);
        let album = r#"{"type":"songs_chosen","id":"mix","place":"album","name":"B","remote_id":"al-1","tracks":[{"title":"T","artist":"A","album":"B","album_artist":"A","duration":1.0,"library_id":3,"remote_id":"s-0"},{"title":"U","artist":"A","album":"B","album_artist":"A","duration":1.0,"library_id":4,"remote_id":"s-1"}]}"#;
        assert_eq!(reply(&mut Mix, album), [Action::QueuePlay { remote_ids: vec!["s-1".into(), "s-0".into()] }]);
        assert_eq!(reply(&mut Mix, r#"{"type":"pressed","page":"$queue","id":"keep"}"#), [Action::SetControl { id: "keep".into(), on: true }]);
    }

    #[test]
    fn a_reply_of_too_many_actions_is_cut_to_what_the_app_takes() {
        #[derive(Default)]
        struct Chatty;
        impl Plugin for Chatty {
            fn event(&mut self, _: Event) -> Vec<Action> {
                (0..MAX_ACTIONS + 5).map(|i| notify(i.to_string())).collect()
            }
        }
        assert_eq!(reply(&mut Chatty, r#"{"type":"paused"}"#).len(), MAX_ACTIONS);
    }

    #[test]
    fn nothing_to_do_and_an_unknown_event_are_an_empty_reply() {
        assert!(handle(&mut Counter::default(), br#"{"type":"paused"}"#).is_empty());
        assert!(handle(&mut Counter::default(), br#"{"type":"teleported","to":"moon"}"#).is_empty());
    }

    #[test]
    fn storage_keeps_what_the_app_would_and_refuses_the_rest() {
        assert_eq!(storage::get("k"), None);
        storage::set("k", "v").unwrap();
        assert_eq!(storage::get("k").as_deref(), Some("v"));
        storage::remove("k");
        assert_eq!(storage::get("k"), None);
        assert_eq!(storage::set("Not plain", "v"), Err(Refused));
        assert_eq!(storage::set(&"k".repeat(65), "v"), Err(Refused));
        assert_eq!(storage::set("big", &"x".repeat(host::STORAGE_VALUE + 1)), Err(Refused));
    }

    #[test]
    fn random_fills_all_it_is_given_and_now_is_the_clock() {
        let mut buf = [0; 5000];
        random(&mut buf);
        assert!(buf[4096..].iter().any(|&b| b != 0));
        assert!(now() > 1_700_000_000_000);
    }
}
