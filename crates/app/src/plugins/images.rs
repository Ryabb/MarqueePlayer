//! The pictures of a plugin's tiles (pages.rs): each fetched from where the tile says, only
//! from a host the plugin may reach (its `network`, as its own requests; a redirect is followed
//! only to the same host), on a few threads of their own (`mp-plugin-images`, `WORKERS`).
//! What comes is decoded as a station logo is (`radio::logos`: at most its `MAX_BYTES`, with
//! limits), scaled to `KEEP_PX` at most, and kept for the session, in memory only, the last
//! `MAX_KEPT` of them. One that cannot be had is not asked for again this session: its tile
//! keeps its placeholder. A plugin turned off is forgotten.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crossbeam_channel::{Sender, unbounded};

use crate::state::State;

/// Pictures are kept at most this big: a tile's, twice over.
const KEEP_PX: u32 = 400;
/// Pictures kept, of all plugins together: the oldest go first.
const MAX_KEPT: usize = 300;
const WORKERS: usize = 4;

/// A plugin's picture, by plugin ID and address.
type Key = (String, String);
type Pixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

thread_local! {
    /// Settled pictures: `None` is "none to show" (the placeholder).
    static LOADED: RefCell<HashMap<Key, Option<slint::Image>>> = RefCell::new(HashMap::new());
    /// In the order they came, for `MAX_KEPT`.
    static ORDER: RefCell<VecDeque<Key>> = const { RefCell::new(VecDeque::new()) };
    /// Handed to the workers, not settled yet.
    static ASKED: RefCell<HashSet<Key>> = RefCell::new(HashSet::new());
    static WORKER: RefCell<Option<Sender<Key>>> = const { RefCell::new(None) };
}

/// The picture at `url` for a tile of `plugin`'s, if it has come; otherwise `None` (the
/// placeholder), and it is asked for, once a session, when the plugin may reach its host:
/// `pages::pictures_came` is called when it has come. Never blocks.
pub fn get(plugin: &str, url: &str) -> Option<slint::Image> {
    if url.is_empty() {
        return None;
    }
    let key = (plugin.to_string(), url.to_string());
    if let Some(found) = LOADED.with(|l| l.borrow().get(&key).cloned()) {
        return found;
    }
    if super::may_reach(plugin, url) && ASKED.with(|a| a.borrow_mut().insert(key.clone())) {
        let tx = WORKER.with(|w| w.borrow_mut().get_or_insert_with(spawn_workers).clone());
        let _ = tx.send(key);
    }
    None
}

/// A plugin turned off: its pictures are let go.
pub fn forget(plugin: &str) {
    LOADED.with(|l| l.borrow_mut().retain(|(p, _), _| p != plugin));
    ORDER.with(|o| o.borrow_mut().retain(|(p, _)| p != plugin));
}

fn spawn_workers() -> Sender<Key> {
    let (tx, rx) = unbounded::<Key>();
    for _ in 0..WORKERS {
        let rx = rx.clone();
        let _ = std::thread::Builder::new().name("mp-plugin-images".into()).spawn(move || {
            // Ends when the app's side is gone.
            while let Ok(key) = rx.recv() {
                let pixels = crate::radio::logos::fetch(&key.1, true).and_then(|b| picture(&b));
                crate::state::post(move |st| settled(st, key, pixels));
            }
        });
    }
    tx
}

/// Decoded, and scaled to `KEEP_PX` at most. Blocking: a worker's.
fn picture(bytes: &[u8]) -> Option<Pixels> {
    let img = crate::radio::logos::decode(bytes)?;
    let img = if img.width().max(img.height()) > KEEP_PX { image::DynamicImage::ImageRgba8(img).resize(KEEP_PX, KEEP_PX, image::imageops::FilterType::Lanczos3).to_rgba8() } else { img };
    Some(Pixels::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// On the UI thread: a picture has come (or not), and its tiles on screen show it.
fn settled(st: &Rc<State>, key: Key, pixels: Option<Pixels>) {
    ASKED.with(|a| a.borrow_mut().remove(&key));
    LOADED.with(|l| l.borrow_mut().insert(key.clone(), pixels.map(slint::Image::from_rgba8)));
    ORDER.with(|o| {
        let mut o = o.borrow_mut();
        o.push_back(key.clone());
        while o.len() > MAX_KEPT {
            if let Some(old) = o.pop_front() {
                LOADED.with(|l| l.borrow_mut().remove(&old));
            }
        }
    });
    super::pages::pictures_came(st, &key.0);
    super::search::pictures_came(st, &key.0);
}
