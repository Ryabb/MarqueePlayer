//! What plays from the queue and how much of it is left, for the plugins allowed `queue`
//! (docs/writing-plugins.md, "The queue"): `queue_changed` after `started`, and whenever the
//! queue is replaced, the track playing from it changes, or what is left, or Repeat; and
//! the songs such a plugin adds to its end (`queue_add`), or plays in its place at the user's
//! press (`queue_play`). With no such plugin running, nothing is done.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use plugin_api::Event;
use plugin_api::message::MAX_AHEAD;

use crate::queue::{Queue, Repeat};
use crate::state::{self, State};

thread_local! {
    /// What the plugins were last told; none while a station plays.
    static TOLD: RefCell<Option<Event>> = const { RefCell::new(None) };
    /// Telling them is due at the next turn of the event loop.
    static DUE: Cell<bool> = const { Cell::new(false) };
}

/// The queue may have changed (`playback::refresh_queue`, `playback::cycle_repeat`): the
/// plugins are told once the changes made together are done, if what they would be told is
/// new.
pub fn changed() {
    if !super::any_running(|p| p.queue) {
        // So that the next one started is told the next change, whatever it was told.
        TOLD.with(|t| t.borrow_mut().take());
        return;
    }
    if DUE.with(|d| d.replace(true)) {
        return;
    }
    slint::Timer::single_shot(Duration::ZERO, || {
        DUE.with(|d| d.set(false));
        state::with(|st| {
            let now = now(st);
            let was = TOLD.with(|t| t.replace(now.clone()));
            if let Some(e) = now
                && was.as_ref() != Some(&e)
            {
                super::workers(|w| w.send(e.clone()));
            }
        });
    });
}

/// The queue as a plugin is told it; none while a station plays.
pub fn now(st: &Rc<State>) -> Option<Event> {
    if crate::radio::on_air() {
        return None;
    }
    let q = st.queue.borrow();
    let ahead = u32::try_from(q.ahead()).unwrap_or(u32::MAX);
    let after = q.current_index().map_or(&[][..], |c| &q.items()[c + 1..]);
    let upcoming = after.iter().take(MAX_AHEAD).filter_map(|i| i.track.remote_id.clone()).collect();
    Some(Event::QueueChanged { queue: q.replaced(), ahead, repeat: q.repeat != Repeat::Off, current: q.current().map(|i| super::info(&i.track)), upcoming })
}

/// A plugin's `queue_add`: the songs the library has, by their server IDs, added to the end of
/// the queue it was told of, without starting anything; answered with `queue_added`, or with
/// `refused` (`refusal`).
pub fn add(st: &Rc<State>, plugin: &str, queue: u64, ids: Vec<String>) {
    let why = refusal(&st.queue.borrow(), queue, crate::radio::on_air());
    let answer = match why {
        Some(why) => Event::Refused { action: "queue_add".into(), why },
        None => {
            let (tracks, missing) = look_up(st, ids);
            let added = u32::try_from(tracks.len()).unwrap_or(u32::MAX);
            if !tracks.is_empty() {
                log::info!("plugin {plugin}: {added} songs added to the queue");
                crate::playback::append(st, tracks);
            }
            Event::QueueAdded { queue, added, missing }
        }
    };
    super::send(plugin, answer);
}

/// A plugin's `queue_play`, in answer to the user's press (the worker checks): the songs the
/// library has, by their server IDs, played in place of the queue as `playback::play_tracks`
/// plays any list (a station on air ends); with none, nothing changes. Answered with
/// `queue_added` for the queue it then is.
pub fn play(st: &Rc<State>, plugin: &str, ids: Vec<String>) {
    if !super::pages::pressed_lately(plugin) {
        super::left_out(plugin, "queue_play", "it came more than 10 s after the press");
        return super::send(plugin, Event::Refused { action: "queue_play".into(), why: "more than 10 s after the press".into() });
    }
    let (tracks, missing) = look_up(st, ids);
    let added = u32::try_from(tracks.len()).unwrap_or(u32::MAX);
    if !tracks.is_empty() {
        log::info!("plugin {plugin}: {added} songs played in place of the queue");
        crate::playback::play_tracks(st, tracks, 0);
    }
    let queue = st.queue.borrow().replaced();
    super::send(plugin, Event::QueueAdded { queue, added, missing });
}

/// The library's tracks with these server IDs, in order, and the IDs it has none for.
fn look_up(st: &State, ids: Vec<String>) -> (Vec<library::Track>, Vec<String>) {
    let (mut tracks, mut missing) = (Vec::new(), Vec::new());
    for id in ids {
        match library::query::track_by_remote(&st.db, &id) {
            Ok(Some(t)) => tracks.push(t),
            _ => missing.push(id),
        }
    }
    (tracks, missing)
}

/// Why nothing may be added to the queue now for a plugin told `asked`, if it may not: while a
/// station plays, once the user has replaced the queue, with nothing current to go on from, or
/// with `MAX_AHEAD` tracks ahead already.
fn refusal(q: &Queue, asked: u64, on_air: bool) -> Option<String> {
    if on_air {
        Some("a radio station is playing".into())
    } else if asked != q.replaced() {
        Some("the queue was replaced since".into())
    } else if q.current().is_none() {
        Some("nothing in the queue to go on from".into())
    } else if q.ahead() >= MAX_AHEAD {
        Some(format!("{MAX_AHEAD} tracks or more are ahead"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks(n: i64) -> Vec<library::Track> {
        (1..=n).map(|id| library::Track { id, ..Default::default() }).collect()
    }

    #[test]
    fn songs_are_added_only_to_the_queue_told_with_one_playing_and_room_ahead() {
        let mut q = Queue::default();
        assert!(refusal(&q, q.replaced(), false).is_some_and(|w| w.contains("nothing")), "empty");
        q.replace(tracks(3), 0);
        let told = q.replaced();
        assert_eq!(refusal(&q, told, false), None);
        assert!(refusal(&q, told, true).is_some_and(|w| w.contains("station")));
        assert!(refusal(&q, told - 1, false).is_some_and(|w| w.contains("replaced")), "a late answer for the last queue");
        // Repeat and shuffle change neither the queue nor what is ahead of it.
        q.repeat = Repeat::All;
        q.set_shuffle(true, 7);
        assert_eq!((refusal(&q, told, false), q.ahead()), (None, 2));
        q.append(tracks(MAX_AHEAD as i64 - 2));
        assert!(refusal(&q, told, false).is_some_and(|w| w.contains("ahead")));
        q.clear();
        assert!(refusal(&q, told, false).is_some_and(|w| w.contains("replaced")));
    }
}
