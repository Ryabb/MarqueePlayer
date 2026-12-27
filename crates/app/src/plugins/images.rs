//! The pictures of a plugin's tiles (pages.rs): each fetched from where the tile says, only
//! from a host the plugin may reach (its `network`, as its own requests, `net::inside` too; a
//! redirect is followed only to a host it may reach, checked as the first is, and never from
//! https to http), on a few threads of their own (`mp-plugin-images`, `WORKERS`).
//! What comes is decoded as a station logo is (`radio::logos`: at most its `MAX_BYTES`), with
//! a tile's limits (`MAX_SIDE`, `MAX_ALLOC`), scaled to `KEEP_PX` at most, and kept for the
//! session, in memory only, the last `MAX_KEPT` of them. One that cannot be had is not asked
//! for again this session: its tile keeps its placeholder. A plugin's pictures wait their turn
//! (`MAX_ASKED` of its own at a time, `QUEUE` of all plugins'): one not asked for yet is asked
//! for when another of its plugin's comes in. A plugin turned off is forgotten, and so are all
//! plugins' asks when the server changes: what was asked for before that and is still waiting
//! is not fetched (`TURNS`), and what comes for it after is let go.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use crossbeam_channel::{Sender, bounded};

use crate::state::State;

/// Pictures are kept at most this big: a tile's, twice over.
const KEEP_PX: u32 = 400;
/// Pictures kept, of all plugins together: the oldest go first. A page's and a Search
/// section's (`pages::MAX_PICTURED` each) together, so neither is asked for again in turn.
const MAX_KEPT: usize = 2 * super::pages::MAX_PICTURED;
const WORKERS: usize = 4;
/// Pictures waiting for a worker, of all plugins together.
const QUEUE: usize = 64;
/// One plugin's pictures asked for and not settled, at most.
const MAX_ASKED: usize = 16;
/// The largest picture decoded, in pixels a side, and the most decoding it may take: a tile's,
/// not a poster's.
const MAX_SIDE: u32 = 2048;
const MAX_ALLOC: u64 = 32 << 20;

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
    static WORKER: RefCell<Option<Sender<Job>>> = const { RefCell::new(None) };
}

/// A picture to fetch, with what its plugin might reach then, and the turn it was asked in.
type Job = (Key, super::Reach, u64);

/// Each plugin's turn: one more each time it is forgotten. A job of an earlier turn is not
/// fetched, as what its plugin may reach may have changed.
static TURNS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

fn turn(plugin: &str) -> u64 {
    TURNS.lock().unwrap_or_else(PoisonError::into_inner).as_ref().and_then(|t| t.get(plugin).copied()).unwrap_or(0)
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
    let reach = super::reach(plugin).filter(|r| r.allows(url))?;
    let ask = ASKED.with(|a| {
        let mut a = a.borrow_mut();
        !a.contains(&key) && a.iter().filter(|(p, _)| p == plugin).count() < MAX_ASKED && a.insert(key.clone())
    });
    if ask {
        let tx = WORKER.with(|w| w.borrow_mut().get_or_insert_with(spawn_workers).clone());
        if tx.try_send((key.clone(), reach, turn(plugin))).is_err() {
            ASKED.with(|a| a.borrow_mut().remove(&key));
        }
    }
    None
}

/// A plugin turned off: its pictures are let go.
pub fn forget(plugin: &str) {
    LOADED.with(|l| l.borrow_mut().retain(|(p, _), _| p != plugin));
    ORDER.with(|o| o.borrow_mut().retain(|(p, _)| p != plugin));
    ASKED.with(|a| a.borrow_mut().retain(|(p, _)| p != plugin));
    *TURNS.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new).entry(plugin.into()).or_default() += 1;
}

/// The server changed: what each plugin asked for and is still waiting is not fetched, since
/// `$server` led elsewhere then; it is asked for again when its tile is drawn.
pub fn server_changed() {
    let asked: Vec<String> = ASKED.with(|a| a.borrow_mut().drain().map(|(p, _)| p).collect());
    let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    for p in asked {
        *turns.get_or_insert_with(HashMap::new).entry(p).or_default() += 1;
    }
}

fn spawn_workers() -> Sender<Job> {
    let (tx, rx) = bounded::<Job>(QUEUE);
    for _ in 0..WORKERS {
        let rx = rx.clone();
        let _ = std::thread::Builder::new().name("mp-plugin-images".into()).spawn(move || {
            // Ends when the app's side is gone.
            while let Ok((key, reach, asked_in)) = rx.recv() {
                if turn(&key.0) != asked_in {
                    continue;
                }
                // The first address and each it is sent on to, alike.
                let allowed = |url: &str| reach.allows(url) && super::net::inside(&key.0, url).is_none();
                let pixels = if !allowed(&key.1) { None } else { crate::radio::logos::fetch(&key.1, Some(&allowed)).and_then(|b| picture(&b)) };
                crate::state::post(move |st| settled(st, key, asked_in, pixels));
            }
        });
    }
    tx
}

/// Decoded, and scaled to `KEEP_PX` at most. Blocking: a worker's.
fn picture(bytes: &[u8]) -> Option<Pixels> {
    let img = crate::radio::logos::decode_within(bytes, MAX_SIDE, MAX_ALLOC)?;
    let img = if img.width().max(img.height()) > KEEP_PX { img.thumbnail(KEEP_PX, KEEP_PX).to_rgba8() } else { img.to_rgba8() };
    Some(Pixels::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// On the UI thread: a picture has come (or not), and its tiles on screen show it; let go when
/// its plugin may no longer reach it (turned off), or it was asked for before its plugin was
/// forgotten.
fn settled(st: &Rc<State>, key: Key, asked_in: u64, pixels: Option<Pixels>) {
    if turn(&key.0) != asked_in {
        return;
    }
    ASKED.with(|a| a.borrow_mut().remove(&key));
    if !super::may_reach(&key.0, &key.1) {
        return;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::new(w, h).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn a_picture_is_scaled_to_a_tile_and_a_huge_one_refused() {
        let size = |b: &[u8]| picture(b).map(|p| (p.width(), p.height()));
        assert_eq!(size(&png(1000, 500)), Some((400, 200)));
        assert_eq!(size(&png(120, 60)), Some((120, 60)), "a small one as it is");
        assert_eq!(size(&png(MAX_SIDE + 1, 8)), None);
        assert_eq!(size(b"not a picture"), None);
    }
}
