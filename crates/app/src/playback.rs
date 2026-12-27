//! Glue between the queue, the engine and the now-playing UI.
//!
//! The engine plays one track and, gaplessly, the one handed to it with `set_next`.
//! `sync_next` keeps that "next" in step with the queue after every change, and on
//! every track start, so the engine always has the following track pre-opened, with how
//! to go into it (gapless, or a crossfade: `crossfade.rs`).
//!
//! A track only the server has is requested through `streaming` (its cached file, or the file
//! growing as it downloads); `sync_next` also tells it which server tracks the queue plays now,
//! next and after (`streaming::follow_queue`), so the next one is fetched as it becomes next.
//! One that cannot be requested (signed out) is skipped with a word in the pill when the queue
//! moves on by itself, and stops playback where it is when it was asked for, or when the one
//! after it fails for the same reason (`refused`): a queue of them is never raced through.
//!
//! A radio station plays beside the queue (`radio`): while one is the source, its engine events
//! are the station's (`radio::event`), the queue's place waits in `State::resume`, no next track
//! is handed over, and play/pause, previous and next act on the station.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use library::{Track, query};
use player_core::{Event, PlayState, TrackRequest, Transition};
use slint::{ComponentHandle, ModelRc};

use crate::covers::{self, Kind};
use crate::queue::Repeat;
use crate::rows::format_time;
use crate::state::{self, Listening, State};
use crate::{Player, Queue as QueueStore, views};

/// Listening needed before a play counts: three quarters of the track or four minutes,
/// whichever comes first.
fn counts_after(duration: f64) -> f64 {
    (duration * 0.75).clamp(1.0, 240.0)
}

/// The engine's request for a track: its file, or for a track only the server has, what
/// `streaming` gives (`Err`: why it cannot be played now, in words for the pill).
fn request(st: &State, uid: u64, track: &Track) -> Result<TrackRequest, String> {
    let token = st.new_token(uid);
    if track.is_remote() {
        return crate::server::streaming::track_request(st, token, track);
    }
    Ok(TrackRequest::new(token, PathBuf::from(&track.path)))
}

thread_local! {
    /// Play was requested for the queue, including while the engine opens a local or server file.
    static QUEUE_ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// How the engine was told to go into the requested next track.
    static NEXT_VIA: Cell<Transition> = const { Cell::new(Transition::Gapless) };
    /// The path that track had then.
    static NEXT_PATH: RefCell<String> = const { RefCell::new(String::new()) };
    /// The queue moves on by itself (a track ended or could not be played), not by a choice.
    static ADVANCING: Cell<bool> = const { Cell::new(false) };
    /// Why the last track could not be played, until one starts: the same reason twice in a
    /// row stops playback there.
    static LAST_FAILURE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The track that failed is not to be moved past at the `Ended` that follows.
    static HOLD: Cell<bool> = const { Cell::new(false) };
    /// Tracks refused in a row while the queue moved on by itself: only the first is skipped
    /// (whatever the reasons, so a queue of them on repeat never goes round and round).
    static REFUSED_IN_ROW: Cell<usize> = const { Cell::new(0) };
    /// A server track handed to the engine that has not started yet (its token): shown as
    /// loading, and play/pause pauses it rather than starting it again.
    static STARTING: Cell<Option<u64>> = const { Cell::new(None) };
    /// Counts the waits for a server track's bytes (the pill says so after a second of one).
    static WAITING: Cell<u64> = const { Cell::new(0) };
}

/// Records why a track could not be played; true when the one before failed for the same.
fn failed_again(why: &str) -> bool {
    LAST_FAILURE.with(|l| l.replace(Some(why.to_owned()))).as_deref() == Some(why)
}

/// A track that cannot be requested (`request`'s `Err`): said, then skipped when the queue was
/// moving on by itself, unless the one before failed for the same reason or was refused too;
/// else playback stops here, on this item (play tries it again).
fn refused(st: &Rc<State>, item: &crate::queue::Item, why: &str) {
    log::warn!("cannot play {:?}: {why}", item.track.title);
    views::flash_long(st, &tr!("{}: {}", cannot_play(Some(&item.track.title)), why));
    let again = failed_again(why);
    let in_row = REFUSED_IN_ROW.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    if ADVANCING.with(Cell::get) && !again && in_row == 1 && st.queue.borrow_mut().skip_next().is_some() {
        play_current(st);
        return;
    }
    stop(st);
}

/// Stop where the queue is: nothing plays, starts (a server track loading) or waits to resume,
/// and the player bar, the media controls and the downloads kept follow.
pub fn stop(st: &Rc<State>) {
    keep_heard(st, true);
    // A station plays on: only the queue's place is let go.
    if !crate::radio::on_air() {
        st.player.stop();
    }
    st.resume.set(None);
    st.requested_next.set(None);
    STARTING.with(|s| s.set(None));
    crate::metadata::details::ended();
    release_queue_streams();
    show_loading(st);
    refresh_now_playing(st);
    refresh_queue(st);
}

/// The queue moved on by itself (`Ended`): a server track that cannot be played is skipped.
fn advance(st: &Rc<State>) {
    REFUSED_IN_ROW.with(|c| c.set(0));
    ADVANCING.with(|a| a.set(true));
    play_current(st);
    ADVANCING.with(|a| a.set(false));
}

/// A server track is loading: not started yet, or waiting for its download.
pub fn loading(st: &State) -> bool {
    STARTING.with(Cell::get).is_some() || st.player.status().buffering
}

/// What the pill says after a second of loading.
pub const LOADING: &str = tr_noop!("Loading from the server\u{2026}");

/// Show loading on the player bar, and after a second of it, say so in the pill.
fn show_loading(st: &Rc<State>) {
    let on = loading(st);
    let Some(app) = st.app.upgrade() else { return };
    let p = app.global::<Player>();
    if p.get_buffering() == on {
        return;
    }
    p.set_buffering(on);
    let generation = WAITING.with(|w| {
        w.set(w.get() + 1);
        w.get()
    });
    if on {
        slint::Timer::single_shot(std::time::Duration::from_secs(1), move || {
            state::with(|st| {
                if WAITING.with(Cell::get) == generation && loading(st) {
                    views::flash_hold(st, marquee_i18n::tr_static(LOADING));
                }
            });
        });
    } else {
        views::flash_clear(st, marquee_i18n::tr_static(LOADING));
    }
}

/// The queue stopped or a station took over. Queue edits may still arrive while it is idle.
pub fn release_queue_streams() {
    QUEUE_ACTIVE.set(false);
    crate::server::streaming::stop_queue();
}

/// Start the queue's current item now. While something plays, with crossfade on (and on
/// skips), it crossfades from what is heard (a skip, a track chosen).
pub fn play_current(st: &Rc<State>) {
    // A track is played: a station on air ends, and the queue goes on where it waited.
    crate::radio::leave(st);
    let item = st.queue.borrow().current().cloned();
    let Some(item) = item else {
        stop(st);
        return;
    };
    crate::ticker::kick();
    if !ADVANCING.with(Cell::get) {
        // Asked for: a refusal of this one is the first of its row.
        REFUSED_IN_ROW.with(|c| c.set(0));
        LAST_FAILURE.with(|l| l.borrow_mut().take());
        st.play_failures.set(0);
    }
    let req = match request(st, item.uid, &item.track) {
        Ok(req) => req,
        Err(why) => return refused(st, &item, &why),
    };
    QUEUE_ACTIVE.set(true);
    STARTING.with(|s| s.set(item.track.is_remote().then_some(req.token)));
    let playing = st.player.status().state == PlayState::Playing && !st.player.is_paused();
    let skip_fade = crate::crossfade::skip_secs(&st.settings.borrow().crossfade).filter(|_| playing);
    // A restored session starts where it left off (see session.rs).
    match st.resume.take().filter(|(uid, _)| *uid == item.uid) {
        Some((_, secs)) if secs > 0.0 => st.player.play_from(req, secs),
        _ => match skip_fade {
            Some(secs) => st.player.play_crossfade(req, secs),
            None => st.player.play(req),
        },
    }
    st.requested_next.set(None);
    sync_next(st);
    show_loading(st);
    refresh_now_playing(st);
    refresh_queue(st);
}

/// How the engine was told to go into the next track (for the bench).
#[cfg(feature = "bench")]
pub fn next_transition() -> Transition {
    NEXT_VIA.with(Cell::get)
}

/// How the engine is to go from the current item into `next`.
fn transition_to(st: &Rc<State>, next: &crate::queue::Item) -> Transition {
    let cfg = st.settings.borrow().crossfade;
    if !cfg.enabled {
        return Transition::Gapless;
    }
    let Some(cur) = st.queue.borrow().current().cloned() else { return Transition::Gapless };
    let album_next = if cur.track.id > 0 && cur.track.album_id == next.track.album_id && cfg.album_gapless {
        let album = query::album_tracks(&st.db, cur.track.album_id).unwrap_or_default();
        crate::crossfade::album_successor(&cur.track, &next.track, &album)
    } else {
        crate::crossfade::album_successor(&cur.track, &next.track, &[])
    };
    crate::crossfade::transition(&cfg, &cur, next, album_next)
}

/// Hand the engine the item after the current one, if it changed (or how to go into it).
pub fn sync_next(st: &Rc<State>) {
    // A stopped queue or a station has no upcoming track to open or to prefetch.
    if !QUEUE_ACTIVE.get() || crate::radio::on_air() {
        if st.requested_next.take().is_some() {
            st.player.set_next(None);
        }
        return;
    }
    crate::server::streaming::follow_queue(st);
    let next = st.queue.borrow().peek_next().cloned();
    let wanted = next.as_ref().map(|i| i.uid);
    let via = next.as_ref().map_or(Transition::Gapless, |n| transition_to(st, n));
    // The same track may have another file by now (downloaded, or its download removed).
    let same_file = next.as_ref().is_some_and(|n| NEXT_PATH.with(|p| *p.borrow() == n.track.path));
    if st.requested_next.get().map(|(_, uid)| uid) == wanted && same_file && NEXT_VIA.with(Cell::get) == via {
        return;
    }
    match next {
        Some(item) => match request(st, item.uid, &item.track) {
            Ok(req) => {
                st.requested_next.set(Some((req.token, item.uid)));
                NEXT_VIA.with(|v| v.set(via));
                NEXT_PATH.with(|p| p.replace(item.track.path.clone()));
                st.player.set_next_with(Some(req), via);
            }
            // Not handed over: the current track ends, and the queue says why when it gets there.
            Err(_) => {
                st.requested_next.set(None);
                st.player.set_next(None);
            }
        },
        None => {
            st.requested_next.set(None);
            st.player.set_next(None);
        }
    }
}

pub fn play_tracks(st: &Rc<State>, tracks: Vec<Track>, start: usize) {
    if tracks.is_empty() {
        return;
    }
    st.queue.borrow_mut().replace(tracks, start);
    play_current(st);
}

pub fn enqueue(st: &Rc<State>, tracks: Vec<Track>, next: bool) {
    // While a station plays, an empty queue gets its tracks without starting them.
    let was_empty = st.queue.borrow().current().is_none() && !crate::radio::on_air();
    {
        let mut q = st.queue.borrow_mut();
        let at = if next { q.insert_next(tracks) } else { q.append(tracks) };
        // Nothing current (also with items left, its last one removed): what was added plays.
        if was_empty {
            q.jump(at);
        }
    }
    if was_empty {
        play_current(st);
    } else {
        sync_next(st);
        refresh_queue(st);
    }
}

/// Tracks added to the end of the queue without starting anything, as `enqueue` would an
/// empty queue's: a stopped or paused queue stays so (a plugin's, plugins/queue.rs).
pub fn append(st: &Rc<State>, tracks: Vec<Track>) {
    st.queue.borrow_mut().append(tracks);
    sync_next(st);
    refresh_queue(st);
}

pub fn toggle_play(st: &Rc<State>) {
    crate::ticker::kick();
    if crate::radio::on_air() {
        crate::radio::toggle(st);
        return;
    }
    let status = st.player.status();
    // A server track still loading is paused like a playing one, not started again.
    if status.state == PlayState::Stopped && STARTING.with(Cell::get).is_none() {
        // Nothing loaded: start the queue's current item, if any.
        if st.queue.borrow().current().is_some() {
            play_current(st);
        }
        return;
    }
    st.player.set_paused(!st.player.is_paused());
    tick(st);
}

pub fn set_paused(st: &Rc<State>, paused: bool) {
    crate::ticker::kick();
    if crate::radio::on_air() {
        crate::radio::set_playing(st, !paused);
        return;
    }
    if st.player.status().state == PlayState::Stopped && STARTING.with(Cell::get).is_none() {
        if !paused {
            toggle_play(st);
        }
        return;
    }
    st.player.set_paused(paused);
}

pub fn next(st: &Rc<State>) {
    if crate::radio::on_air() {
        return crate::radio::step(st, 1);
    }
    if st.queue.borrow_mut().skip_next().is_some() {
        play_current(st);
    }
}

pub fn previous(st: &Rc<State>) {
    if crate::radio::on_air() {
        return crate::radio::step(st, -1);
    }
    // Past the first few seconds, "previous" restarts the track (a restored one stays
    // paused, back at its start).
    if let Some((_, secs)) = st.resume.get()
        && secs > 3.0
        && seek_unloaded(st, 0.0)
    {
        return;
    }
    if st.player.status().position > 3.0 {
        crate::ticker::kick();
        st.player.seek(0.0);
        return;
    }
    if st.queue.borrow_mut().skip_previous().is_some() {
        play_current(st);
    }
}

thread_local! {
    /// When the last scrub seek went out, and the trailing one waiting to go.
    static SCRUB: RefCell<(Option<std::time::Instant>, Option<f64>)> = const { RefCell::new((None, None)) };
}

/// Seeks while the seek bar is dragged: at most one per `SCRUB_EVERY`, and the last
/// position always lands. A seek takes ~15 ms end to end, so the audio keeps up.
const SCRUB_EVERY: std::time::Duration = std::time::Duration::from_millis(50);

/// The restored track, not yet handed to the engine (see session.rs): a seek moves the
/// position it will start from, and shows it. False when the engine has a track.
fn seek_unloaded(st: &Rc<State>, secs: f64) -> bool {
    if st.player.status().token.is_some() {
        return false;
    }
    let Some(item) = st.queue.borrow().current().cloned() else { return false };
    let secs = secs.clamp(0.0, item.track.duration.max(0.0));
    st.resume.set(Some((item.uid, secs)));
    show_position(st, secs, item.track.duration);
    true
}

pub fn seek(st: &Rc<State>, secs: f64) {
    crate::ticker::kick();
    if !seek_unloaded(st, secs) {
        st.player.seek(secs);
    }
    crate::media::seeked(st, secs);
}

/// Position and duration in the player bar.
pub fn show_position(st: &Rc<State>, position: f64, duration: f64) {
    let Some(app) = st.app.upgrade() else { return };
    let p = app.global::<Player>();
    p.set_position(position as f32);
    p.set_duration(duration as f32);
    p.set_position_text(format_time(position).into());
    p.set_duration_text(format_time(duration).into());
}

pub fn scrub(st: &Rc<State>, secs: f64) {
    crate::ticker::kick();
    if seek_unloaded(st, secs) {
        return;
    }
    let now = std::time::Instant::now();
    let wait = SCRUB.with(|s| {
        let mut s = s.borrow_mut();
        match s.0 {
            Some(last) if now.duration_since(last) < SCRUB_EVERY => {
                let first_pending = s.1.is_none();
                s.1 = Some(secs);
                first_pending.then(|| SCRUB_EVERY - now.duration_since(last))
            }
            _ => {
                s.0 = Some(now);
                s.1 = None;
                st.player.seek(secs);
                None
            }
        }
    });
    if let Some(wait) = wait {
        slint::Timer::single_shot(wait, || {
            state::with(|st| {
                let pending = SCRUB.with(|s| {
                    let mut s = s.borrow_mut();
                    s.0 = Some(std::time::Instant::now());
                    s.1.take()
                });
                if let Some(secs) = pending {
                    st.player.seek(secs);
                }
            });
        });
    }
}

pub fn seek_by(st: &Rc<State>, delta: f64) {
    crate::ticker::kick();
    if let Some((_, at)) = st.resume.get()
        && seek_unloaded(st, at + delta)
    {
        return;
    }
    let s = st.player.status();
    if s.token.is_some() {
        let to = (s.position + delta).clamp(0.0, s.duration.unwrap_or(f64::MAX));
        st.player.seek(to);
        crate::media::seeked(st, to);
    }
}

pub fn cycle_repeat(st: &Rc<State>) {
    let r = {
        let mut q = st.queue.borrow_mut();
        q.repeat = q.repeat.cycle();
        q.repeat
    };
    st.settings.borrow_mut().repeat = crate::session::repeat_to(r);
    st.save_settings_soon();
    if let Some(app) = st.app.upgrade() {
        app.global::<Player>().set_repeat(repeat_index(r));
    }
    sync_next(st);
    crate::media::update_options(st);
    crate::plugins::queue::changed();
}

/// The player bar's repeat button state.
pub fn repeat_index(r: Repeat) -> i32 {
    match r {
        Repeat::Off => 0,
        Repeat::All => 1,
        Repeat::One => 2,
    }
}

/// A new random number for a shuffle: the system's randomness (the keys std gives its
/// hash maps, new for every call) hashed with the clock. Not the clock alone: it ticks in
/// steps (100 ns on Windows, coarser elsewhere), so its low digits are not random, and a
/// shuffle of 10 or 100 tracks then always started on the first.
pub fn seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(nanos);
    h.finish()
}

/// Shuffle on or off (see `Queue`): the playing track keeps playing either way.
pub fn toggle_shuffle(st: &Rc<State>) {
    let on = !st.queue.borrow().shuffled();
    set_shuffle(st, on);
}

pub fn set_shuffle(st: &Rc<State>, on: bool) {
    st.queue.borrow_mut().set_shuffle(on, seed());
    show_shuffle(st, on);
    sync_next(st);
    refresh_queue(st);
}

/// The setting, the player bar's button and the media controls follow the queue's shuffle.
fn show_shuffle(st: &Rc<State>, on: bool) {
    if st.settings.borrow().shuffle != on {
        st.settings.borrow_mut().shuffle = on;
        st.save_settings_soon();
    }
    if let Some(app) = st.app.upgrade() {
        app.global::<Player>().set_shuffle(on);
    }
    crate::media::update_options(st);
}

/// Play an album shuffled (`Queue::replace_shuffled`): shuffle on, starting from a random
/// track; shuffle off later gives the album's order.
pub fn shuffle_tracks(st: &Rc<State>, tracks: Vec<Track>) {
    if tracks.is_empty() {
        return;
    }
    st.queue.borrow_mut().replace_shuffled(tracks, seed());
    show_shuffle(st, true);
    play_current(st);
}

/// Insert tracks so the first lands at `index` (a drop on the queue).
pub fn queue_insert(st: &Rc<State>, index: usize, tracks: Vec<Track>) {
    if tracks.is_empty() {
        return;
    }
    let was_empty = st.queue.borrow().current().is_none() && !crate::radio::on_air();
    {
        let mut q = st.queue.borrow_mut();
        let at = q.insert_at(index, tracks);
        if was_empty {
            q.jump(at);
        }
    }
    if was_empty {
        play_current(st);
    } else {
        sync_next(st);
        refresh_queue(st);
    }
}

/// Move the queue row at `from` to index `to` (after the move). Playback continues.
pub fn queue_move(st: &Rc<State>, from: usize, to: usize) {
    st.queue.borrow_mut().move_item(from, to);
    sync_next(st);
    refresh_queue(st);
}

/// Move the queue rows `rows` as one block to the line before `at` (`Queue::move_block`).
/// Where the block starts now. Playback continues.
pub fn queue_move_block(st: &Rc<State>, rows: &[usize], at: usize) -> usize {
    let start = st.queue.borrow_mut().move_block(rows, at);
    sync_next(st);
    refresh_queue(st);
    start
}

pub fn queue_play(st: &Rc<State>, index: usize) {
    if st.queue.borrow_mut().jump(index).is_some() {
        play_current(st);
    }
}

/// Remove a queue item. The current one: the item taking its place plays if playback
/// was going, and otherwise waits, ready, as a restored session does (paused or
/// stopped stays that way; play starts it from the beginning).
pub fn queue_remove(st: &Rc<State>, index: usize) {
    queue_remove_many(st, &[index]);
}

/// Remove several queue items at once (a selection), the current one as `queue_remove` does.
pub fn queue_remove_many(st: &Rc<State>, rows: &[usize]) {
    let was_current = st.queue.borrow().current_index().is_some_and(|c| rows.contains(&c));
    // A station playing is not the queue playing: the item taking the place waits.
    let playing = st.player.status().state != PlayState::Stopped && !st.player.is_paused() && !crate::radio::on_air();
    st.queue.borrow_mut().remove_many(rows);
    if was_current && playing {
        play_current(st);
    } else if was_current {
        // Also a server track still loading. The engine forgets its next track on stop;
        // play_current hands it over again.
        stop(st);
    } else {
        sync_next(st);
        refresh_queue(st);
    }
}

pub fn queue_clear(st: &Rc<State>) {
    // Keep what is playing; drop everything else.
    let current = st.queue.borrow().current().cloned();
    {
        let mut q = st.queue.borrow_mut();
        q.clear();
        if let Some(c) = current {
            q.append(vec![c.track]);
            q.jump(0);
            // The engine still knows the old uid; map its token to the new one.
            let new_uid = q.current().map(|i| i.uid).unwrap_or(0);
            if let Some((uid, secs)) = st.resume.get()
                && uid == c.uid
            {
                st.resume.set(Some((new_uid, secs)));
            }
            for v in st.tokens.borrow_mut().values_mut() {
                if *v == c.uid {
                    *v = new_uid;
                }
            }
        }
    }
    sync_next(st);
    refresh_queue(st);
}

/// The current track has just ended (a hand-over or the end): if that was well short of its
/// length, the rest of its file could not be read, and the user hears why a song "stopped half
/// way". A crossfade switches at least nine tenths in; an MP3 without a VBR header can be a
/// little shorter than its estimated length: hence 70%, and at least 2 s short.
fn say_if_ended_early(st: &Rc<State>) {
    let at = st.listening.borrow().last_position;
    let gone = st.queue.borrow().current().map(|i| (i.track.title.clone(), i.track.duration));
    if let Some((title, duration)) = gone
        && duration > 0.0
        && at > 0.0
        && at < duration * 0.7
        && duration - at >= 2.0
    {
        log::warn!("{title:?} ended at {at:.1} s of {duration:.1} s: the rest of its file could not be decoded");
        views::flash_long(st, &tr!("\u{201c}{}\u{201d} stopped early: the rest of its file could not be read", title));
    }
}

/// Drop stale queued events that were sent before a newer play, seek or stop.
/// `is_current_track`: whether `token` belongs to the queue's current item (so a seek
/// before the current track's first `TrackStarted` still lets that first start through).
fn queue_event(ev: &Event, active: bool, is_current_track: impl FnOnce(u64) -> bool, request_id: u64) -> bool {
    match ev {
        Event::Ended { request } => active && *request == request_id,
        Event::TrackStarted { token, request } => active && (*request == request_id || is_current_track(*token)),
        Event::Error { .. } | Event::Buffering { .. } => active,
        Event::Output(_) | Event::NoOutput(_) => true,
    }
}

/// A natural end honors Repeat One; a failed track skips past it just as Next does.
fn after_end(q: &mut crate::queue::Queue, failed: bool) -> bool {
    if failed {
        return q.skip_next().is_some();
    }
    let Some(uid) = q.peek_next().map(|item| item.uid) else { return false };
    q.moved_on_to(uid);
    true
}

/// Drain engine events and refresh position. Runs as each engine event arrives and on
/// the ticker's timer (ticker.rs: 100 ms while playing, less often or not at all when
/// nothing moves).
pub fn tick(st: &Rc<State>) {
    crate::wakes::note(&crate::wakes::TICKS);
    while let Ok(ev) = st.events.try_recv() {
        // A station's events are its own: never the queue's, never counted or scrobbled.
        if crate::radio::event(st, &ev) {
            continue;
        }
        let is_current = |token: u64| {
            let current_uid = st.queue.borrow().current().map(|i| i.uid);
            current_uid.is_some() && st.tokens.borrow().get(&token).copied() == current_uid
        };
        if !queue_event(&ev, QUEUE_ACTIVE.get(), is_current, st.player.request_id()) {
            continue;
        }
        match ev {
            Event::TrackStarted { token, .. } => {
                // The gapless hand-over: the track before may have stopped well short of its
                // length (`say_if_ended_early`).
                let handed_over = st.requested_next.get().map(|(t, _)| t) == Some(token);
                if handed_over {
                    say_if_ended_early(st);
                }
                crate::metadata::details::track_started(token);
                LAST_FAILURE.with(|l| l.borrow_mut().take());
                HOLD.with(|h| h.set(false));
                REFUSED_IN_ROW.with(|c| c.set(0));
                STARTING.with(|s| s.set(None));
                let uid = st.tokens.borrow().get(&token).copied();
                if let Some(uid) = uid {
                    // The next track `sync_next` handed over: the queue moves on to it as at
                    // the end of a track (`Queue::moved_on_to`: a new shuffled pass).
                    let mut q = st.queue.borrow_mut();
                    if handed_over { q.moved_on_to(uid) } else { q.set_current_uid(uid) }
                }
                st.track_started(token);
                if handed_over {
                    // The gapless hand-over happened; the engine needs the one after.
                    st.requested_next.set(None);
                }
                st.play_failures.set(0);
                sync_next(st);
                refresh_now_playing(st);
                refresh_queue(st);
                let track = st.queue.borrow().current().map(|i| i.track.clone());
                if let Some(t) = &track {
                    crate::server::write::now_playing(st, t);
                    crate::plugins::track_started(t);
                }
                let scrobble = track.as_ref().and_then(|t| crate::connections::scrobble::track_started(t, crate::connections::scrobble::allowed(&st.settings.borrow(), t, &st.db), Some(&st.db)));
                // The track before is done: its play keeps the time it was heard in all.
                keep_heard(st, true);
                *st.listening.borrow_mut() = Listening { token, scrobble, ..Default::default() };
            }
            Event::Ended { .. } => {
                keep_heard(st, true);
                // A track that could not be opened was said already (`Error`); one that ran out
                // of readable audio before its end (reached before its successor was set) here.
                if st.play_failures.get() == 0 {
                    say_if_ended_early(st);
                }
                crate::metadata::details::ended();
                STARTING.with(|s| s.set(None));
                if HOLD.with(|h| h.replace(false)) {
                    // A server track failed for the same reason as the one before (the server
                    // unreachable): playback stops on it rather than trying the whole queue.
                    st.play_failures.set(0);
                    release_queue_streams();
                    refresh_now_playing(st);
                    continue;
                }
                // Normally the next track is already playing gaplessly. This is the
                // end of the queue, a track too short for the hand-over, or a track
                // that could not be played (the engine reports it, then ends): the one
                // place the queue moves past it.
                let failures = st.play_failures.get();
                let (len, repeat) = {
                    let q = st.queue.borrow();
                    (q.items().len(), q.repeat)
                };
                if repeat != Repeat::Off && failures > 0 && failures >= len {
                    // Every item failed in a row: with repeat on this would go round for
                    // ever. Stop here. (Without repeat the queue simply runs out.)
                    st.play_failures.set(0);
                    views::flash_long(st, &tr!("Nothing in the queue could be played"));
                    release_queue_streams();
                    refresh_now_playing(st);
                    continue;
                }
                let more = after_end(&mut st.queue.borrow_mut(), failures > 0);
                if more {
                    advance(st);
                } else {
                    release_queue_streams();
                    refresh_now_playing(st);
                }
            }
            Event::Output(info) => crate::output::on_info(st, info),
            Event::NoOutput(why) => crate::output::on_no_output(st, why),
            // A server track waiting for its download: the player bar shows it (`show_loading`,
            // below), the position holds, and listening does not accrue meanwhile.
            Event::Buffering { .. } => {}
            Event::Error { token, message } => {
                // Reported only. The engine moves on by itself (`Event::Error`): the
                // `Ended` it sends after a failed play advances the queue. Skipping here
                // as well skipped the track after the bad one.
                log::warn!("playback error: {message}");
                if st.requested_next.get().is_some_and(|(t, _)| t == token) {
                    // The gapless next track failed to pre-open. It is reported when it
                    // is reached (played, it fails again), not now, while the track
                    // before it is still playing.
                    continue;
                }
                let uid = st.tokens.borrow().get(&token).copied();
                if uid.is_some() && uid == st.queue.borrow().current().map(|i| i.uid) {
                    st.play_failures.set(st.play_failures.get() + 1);
                }
                let track = uid.and_then(|uid| st.queue.borrow().items().iter().find(|i| i.uid == uid).map(|i| i.track.clone()));
                if STARTING.with(Cell::get) == Some(token) {
                    STARTING.with(|s| s.set(None));
                }
                let mut note = cannot_play(track.as_ref().map(|t| t.title.as_str()));
                // A server track's download failed: why, in its words (server unreachable,
                // signed out, the file gone). Twice in a row for the same: stop there.
                if let Some(t) = track.as_ref().filter(|t| t.is_remote()) {
                    let why = crate::server::streaming::failure_words(t, &message);
                    note = format!("{}: {}", note, why);
                    if uid == st.queue.borrow().current().map(|i| i.uid) && failed_again(&why) {
                        HOLD.with(|h| h.set(true));
                    }
                    views::flash_long(st, &note);
                    continue;
                }
                // When the format is the reason (5.1 AAC), say so: the file is not broken.
                if let Some(why) = track.as_ref().and_then(|t| library::audio::unplayable_format(&t.audio, Some(&message))) {
                    note = format!("{note}: {}", why.split(':').next().unwrap_or(&why));
                }
                views::flash_long(st, &note);
            }
        }
    }

    if crate::radio::on_air() {
        // A station: no position, no length, nothing counted; to plugins, which are never told
        // of a station, the queue's track is paused.
        crate::server::timeline::stop();
        crate::plugins::playing(false);
        crate::radio::tick(st);
        let s = st.player.status();
        crate::media::update_playback(st, &s, !crate::radio::heard(), 0.0);
        crate::connections::presence::update(st, &s);
        crate::visualizer::wake(st);
        crate::sync_tray();
        st.save_settings_when_due();
        crate::session::autosave(st, false);
        return;
    }
    show_loading(st);
    let s = st.player.status();
    crate::server::timeline::update(st, &s, STARTING.with(Cell::get));
    let Some(app) = st.app.upgrade() else { return };
    let p = app.global::<Player>();
    // A server track not started yet shows as playing (pause pauses it) unless paused.
    let playing = s.state == PlayState::Playing || (STARTING.with(Cell::get).is_some() && !st.player.is_paused());
    p.set_playing(playing);
    crate::plugins::playing(playing);
    let mut position = s.position;
    if let Some(starting) = STARTING.with(Cell::get)
        && s.token != Some(starting)
    {
        // A server track not started yet: its own start, not where the one before it was.
        let dur = st.queue.borrow().current().map_or(0.0, |i| i.track.duration);
        show_position(st, 0.0, dur);
        position = 0.0;
    } else if let Some(token) = s.token {
        let dur = s.duration.unwrap_or_else(|| st.queue.borrow().current().map_or(0.0, |i| i.track.duration));
        // The seek bar draws only when it would move (`bar_moves`), and on macOS with the time
        // label or a few pixels on (`bar_due`); just after a seek, a pause or a new track, every
        // tick, as the slider's hold on a released target waits for it.
        let scale = app.window().scale_factor();
        // The mini player's progress line spans the strip (`mini.rs`), the player bar's seek bar
        // is hidden meanwhile.
        let seek_width = if crate::mini::active() { crate::mini::STRIP_W } else { p.get_seek_width() };
        let (bar_px, step_px) = (seek_width * scale, crate::platform::system::SEEK_STEP * scale);
        if crate::ticker::settling() || bar_due((p.get_position(), p.get_duration()), (s.position as f32, dur as f32), bar_px, step_px) {
            p.set_position(s.position as f32);
        }
        p.set_duration(dur as f32);
        p.set_position_text(format_time(s.position).into());
        p.set_duration_text(format_time(dur).into());
        count_listening(st, token, s.position, dur, s.state == PlayState::Playing);
        crate::lyrics::tick(st, s.position);
    }
    // A server track loading is paused to the media controls (`media::shown_state`).
    crate::media::update_playback(st, &s, loading(st), position);
    crate::connections::presence::update(st, &s);
    crate::visualizer::wake(st);
    crate::sync_tray();
    st.save_settings_when_due();
    crate::session::autosave(st, false);
}

/// Whether the seek bar, `px` physical pixels wide, draws the position `to` (and its track's
/// length) other than `from`: its fill ends on a whole pixel (widgets.slint's `Slider`), so a
/// step within one changes nothing on screen and setting it would only redraw the window (on
/// macOS the whole window, every time: ten a second while playing). Across a pixel it moves, as
/// before; a long track crosses few a second (a 4 minute one on a 960 px bar, four; 3 hours,
/// one in 11 s), a 30 s one about one a tick. An unknown width (0) or length: any change.
fn bar_moves(from: (f32, f32), to: (f32, f32), px: f32) -> bool {
    if from.1 != to.1 || px <= 0.0 || to.1 <= 0.0 {
        return from != to;
    }
    let end = |position: f32| (px * (position / to.1).clamp(0.0, 1.0)).round();
    end(from.0) != end(to.0)
}

/// Whether the tick sets the seek bar now: when it would move (`bar_moves`) and, where every
/// frame is the whole window drawn again (`platform::system::SEEK_STEP`, macOS; `step` is it in
/// physical pixels, 0 elsewhere: every pixel, as `bar_moves`), not for each pixel but with the
/// time label as its second turns over (that frame is drawn anyway), or once the bar is `step`
/// behind (a short track, a wide bar). So a track of some minutes draws once a second where a
/// pixel at a time drew four or five. Back (a repeat, a seek) or another length: at once.
fn bar_due(from: (f32, f32), to: (f32, f32), px: f32, step: f32) -> bool {
    if !bar_moves(from, to, px) {
        return false;
    }
    if step <= 0.0 || from.1 != to.1 || px <= 0.0 || to.1 <= 0.0 {
        return true;
    }
    let behind = px * (to.0 - from.0) / to.1;
    !(0.0..step).contains(&behind) || to.0.floor() != from.0.floor()
}

/// Slack above elapsed wall-clock time when accepting a position step: allows small jitter
/// between the audio clock and UI ticks while still rejecting seeks and crossfade jumps.
const LISTEN_SLACK: f64 = 0.25;

/// One position report of the playing track at `now`: listening accrues from steady forward
/// progress only (not seeks, not the jump to the middle of a crossfade, and not paused spans),
/// bounded by the wall-clock time since the previous playing report so UI stalls or throttled
/// timers still count what actually played. Returns whether the scrobbling rule is met (half
/// or four minutes, longer than 30 s: Last.fm's and ListenBrainz's) and whether the play
/// counts now (once).
fn listen(l: &mut Listening, position: f64, duration: f64, playing: bool, now: std::time::Instant) -> (bool, bool) {
    let step = position - l.last_position;
    l.last_position = position;
    if playing {
        if let Some(prev) = l.last_report {
            let wall = now.saturating_duration_since(prev).as_secs_f64();
            if (0.0..=wall + LISTEN_SLACK).contains(&step) {
                l.listened += step.min(wall);
            }
        }
        l.last_report = Some(now);
    } else {
        l.last_report = None;
    }
    let scrobble = crate::connections::scrobble::counts(duration, l.listened);
    let count = !l.counted && l.listened >= counts_after(duration);
    if count {
        l.counted = true;
    }
    (scrobble, count)
}

/// A position report of track `token`, as `listen` takes it. A report of a track older than the
/// one started last is ignored: the engine's status still names the track before for a moment
/// after `TrackStarted`, and starting afresh there would drop the play to be scrobbled. A newer
/// track (one whose start was not seen) starts a play of its own, with nothing to scrobble.
fn report(l: &mut Listening, token: u64, position: f64, duration: f64, playing: bool, now: std::time::Instant) -> Option<(bool, bool)> {
    if token < l.token {
        return None;
    }
    if token > l.token {
        *l = Listening { token, ..Default::default() };
    }
    Some(listen(l, position, duration, playing, now))
}

fn count_listening(st: &Rc<State>, token: u64, position: f64, duration: f64, playing: bool) {
    if st.listening.borrow().token < token {
        // A track whose start was not seen: the one before is done.
        keep_heard(st, true);
    }
    let mut l = st.listening.borrow_mut();
    let Some((scrobble, count)) = report(&mut l, token, position, duration, playing, std::time::Instant::now()) else { return };
    if scrobble && let Some(s) = l.scrobble.take() {
        crate::connections::scrobble::scrobble(s);
    }
    if count {
        let uid = st.tokens.borrow().get(&token).copied();
        let track = uid.and_then(|uid| st.queue.borrow().items().iter().find(|i| i.uid == uid).map(|i| {
            crate::plugins::play_counted(&i.track);
            (i.track.id, i.track.remote_id.clone())
        }));
        // A file played from outside the library (negative id) records nothing.
        if let Some((id, remote_id)) = track.filter(|(id, _)| *id > 0) {
            // Skip queueing `/:/scrobble` when Plex already counted this token online via `/:/timeline`.
            let report = !remote_id.as_deref().is_some_and(crate::server::provider::is_plex_identity)
                || !crate::server::timeline::was_counted(token);
            // Kept and tried again if the library cannot take it now.
            let ms = heard_ms(l.listened);
            l.play = Some((id, crate::session::record_play_with(st, id, ms, report)));
            l.written_ms = ms;
        }
    }
}

/// While a play goes on after it counted, its heard time is written again once it has grown
/// this much (as often as the session's position is written).
const HEARD_EVERY_MS: i64 = 5_000;

fn heard_ms(listened: f64) -> i64 {
    (listened * 1000.0).round() as i64
}

/// Bring the heard time of the play the current track counted up to date (`plays.listened_ms`):
/// every `HEARD_EVERY_MS` of listening, and with `force` whatever it is (the track stopped, or
/// another started; the app quits). Nothing before the play counted, nor once it is written.
pub fn keep_heard(st: &Rc<State>, force: bool) {
    let (play, ms, written) = {
        let l = st.listening.borrow();
        let Some(play) = l.play else { return };
        (play, heard_ms(l.listened), l.written_ms)
    };
    if ms == written || (!force && ms - written < HEARD_EVERY_MS) {
        return;
    }
    if crate::session::heard(st, play, ms, force) {
        st.listening.borrow_mut().written_ms = ms;
    }
}

/// The note shown when a track cannot be played.
fn cannot_play(title: Option<&str>) -> String {
    match title.map(str::trim) {
        Some(t) if !t.is_empty() => tr!("Can\u{2019}t play \u{201c}{}\u{201d}", t),
        _ => tr!("Can\u{2019}t play this track"),
    }
}

/// After a scan: the queued tracks as the library now has them (a moved or renamed file
/// has a new path under the same id; without this the queue would play the old one).
pub fn refresh_queue_tracks(st: &Rc<State>) {
    // One query for the whole queue (a long one after a scan of thousands of files).
    let ids: Vec<i64> = st.queue.borrow().items().iter().map(|i| i.track.id).collect();
    let fresh = match query::tracks_by_id(&st.db, &ids) {
        Ok(f) => f,
        Err(e) => {
            log::warn!("the queue's tracks could not be read again: {e}");
            return;
        }
    };
    let (any, current) = st.queue.borrow_mut().update_tracks(|id| fresh.get(&id).cloned());
    if any {
        st.models.queue.invalidate();
        refresh_queue(st);
    }
    if current {
        refresh_now_playing(st);
    }
}

pub fn refresh_queue(st: &Rc<State>) {
    let Some(app) = st.app.upgrade() else { return };
    let store = app.global::<QueueStore>();
    if st.models.queue.refresh() {
        let summary = {
            let q = st.queue.borrow();
            queue_summary(q.items().len(), q.items().iter().map(|i| i.track.duration).sum())
        };
        store.set_rows(ModelRc::from(st.models.queue.clone()));
        store.set_summary(summary.into());
    }
    let current = st.queue.borrow().current_index();
    store.set_current(current.map_or(-1, |i| i as i32));
    crate::plugins::queue::changed();
}

/// "1 track · 4 min", "180 tracks · 32 h 24 min"; "" for an empty queue.
pub fn queue_summary(n: usize, seconds: f64) -> String {
    if n == 0 {
        return String::new();
    }
    let minutes = (seconds / 60.0).round() as u64;
    let length = if minutes >= 60 { tr!("{} h {} min", minutes / 60, minutes % 60) } else { tr!("{} min", minutes) };
    tr!("{n} track · {}" | "{n} tracks · {}" % n, length)
}

pub fn refresh_now_playing(st: &Rc<State>) {
    if crate::radio::on_air() {
        return crate::radio::show(st);
    }
    let Some(app) = st.app.upgrade() else { return };
    let p = app.global::<Player>();
    let current = st.queue.borrow().current().cloned();
    let playing_id = current.as_ref().map_or(-1, |i| i.track.id);
    for list in st.lists.all() {
        list.set_playing(playing_id);
    }
    let Some(item) = current else {
        p.set_has_track(false);
        p.set_playing(false);
        show_position(st, 0.0, 0.0);
        p.set_title("".into());
        p.set_artist("".into());
        p.set_track_id(0);
        p.set_album("".into());
        p.set_album_id(0);
        p.set_has_cover(false);
        p.set_favourite(false);
        p.set_cover(Default::default());
        p.set_full(Default::default());
        crate::metadata::details::now_playing(st);
        crate::media::update_metadata(st, None);
        crate::lyrics::track_changed(st, None);
        views::update_backdrop(st);
        crate::theme::accent::follow(&st.art, None);
        crate::visualizer::follow_art(st, None);
        crate::sync_tray();
        return;
    };
    let t = &item.track;
    p.set_has_track(true);
    p.set_title(t.title.as_str().into());
    p.set_artist(t.artist.as_str().into());
    p.set_track_id(t.id.max(0) as i32);
    p.set_album(t.album.as_str().into());
    p.set_album_id(t.album_id as i32);
    p.set_has_cover(t.art.is_some());
    p.set_favourite(t.id > 0 && query::is_favourite_track(&st.db, t.id).unwrap_or(false));
    p.set_cover(Default::default());
    p.set_full(Default::default());
    crate::theme::accent::follow(&st.art, t.art.clone());
    crate::visualizer::follow_art(st, t.art.clone());
    if let Some(stem) = &t.art {
        for kind in [Kind::Thumb, Kind::Full] {
            let weak = st.app.clone();
            let id = t.album_id as i32;
            covers::with_image(stem, kind, move |img| {
                if let Some(app) = weak.upgrade() {
                    let p = app.global::<Player>();
                    if p.get_album_id() == id {
                        if kind == Kind::Thumb {
                            p.set_cover(img);
                        } else {
                            p.set_full(img);
                        }
                    }
                }
            });
        }
    }
    crate::media::update_metadata(st, Some(t));
    crate::lyrics::track_changed(st, Some(t));
    views::update_backdrop(st);
    crate::sync_tray();
    crate::metadata::details::now_playing(st);
}

/// The playing track's favourite turned over; its new state, or `None` when it was not (said in
/// the pill).
pub fn toggle_favourite_current(st: &Rc<State>) -> Option<bool> {
    // A station: into your stations, or out.
    if crate::radio::on_air() {
        return crate::radio::toggle_saved_current(st);
    }
    let id = st.queue.borrow().current().map(|i| i.track.id)?;
    if id < 0 {
        views::flash(st, &tr!("Not in the library"));
        return None;
    }
    let fav = match query::toggle_favourite_track(&st.db, id) {
        Ok(fav) => fav,
        Err(e) => {
            views::not_written(st, &tr!("Could not change the favourite"), &e);
            return None;
        }
    };
    // The lists, the player bar and the server (server/write.rs) in step.
    crate::selected::favourites_written(st, &[id], fav);
    Some(fav)
}

/// Set the volume (0..1), from the slider or the keys. A change while muted unmutes.
pub fn set_volume(st: &Rc<State>, v: f32) {
    if !v.is_finite() {
        return;
    }
    {
        let mut s = st.settings.borrow_mut();
        s.volume = v;
        s.muted = false;
    }
    st.player.set_volume(v);
    st.save_settings_soon();
    views::refresh_player_settings(st);
    crate::media::update_options(st);
}

/// Step the volume by `steps` of 5% (the volume keys, the wheel over the tray icon), on
/// the 5% grid so up and down retrace each other. Returns the new volume.
pub fn nudge_volume(st: &Rc<State>, steps: i32) -> f32 {
    let v = st.settings.borrow().volume;
    let v = ((v + 0.05 * steps as f32) * 20.0).round() / 20.0;
    set_volume(st, v.clamp(0.0, 1.0));
    st.settings.borrow().volume
}

/// Mute or unmute; the volume is kept to come back to.
pub fn toggle_mute(st: &Rc<State>) {
    let (muted, volume) = {
        let mut s = st.settings.borrow_mut();
        s.muted = !s.muted;
        (s.muted, s.volume)
    };
    st.player.set_volume(if muted { 0.0 } else { volume });
    st.save_settings_soon();
    views::refresh_player_settings(st);
    crate::media::update_options(st);
}

/// The crossfade settings changed: the next track is handed over again with how to go
/// into it now.
pub fn crossfade_changed(st: &Rc<State>) {
    sync_next(st);
}

pub fn apply_gain(st: &Rc<State>) {
    let cfg = st.settings.borrow().gain_config();
    st.player.set_gain_config(cfg);
    // The adjustment shown with the details follows.
    crate::metadata::details::now_playing(st);
}

#[cfg(test)]
mod tests {
    use super::counts_after;

    #[test]
    fn forwarded_events_ignore_stale_ends_and_handovers() {
        use player_core::Event;
        let is_cur = |t| t == 11;
        assert!(super::queue_event(&Event::Ended { request: 7 }, true, is_cur, 7));
        assert!(!super::queue_event(&Event::Ended { request: 6 }, true, is_cur, 7));
        assert!(!super::queue_event(&Event::Ended { request: 7 }, false, is_cur, 7));
        assert!(super::queue_event(&Event::TrackStarted { token: 11, request: 6 }, true, is_cur, 7), "first start of current track after seek");
        assert!(super::queue_event(&Event::TrackStarted { token: 13, request: 7 }, true, is_cur, 7), "current request handover");
        assert!(!super::queue_event(&Event::TrackStarted { token: 13, request: 6 }, true, is_cur, 7), "stale handover dropped");
        assert!(!super::queue_event(&Event::TrackStarted { token: 10, request: 6 }, true, is_cur, 7), "previous track start dropped");
        assert!(super::queue_event(&Event::NoOutput(None), false, is_cur, 7));
    }

    #[test]
    fn a_natural_end_repeats_one_while_a_failure_moves_on() {
        use crate::queue::{Queue, Repeat};
        let mut q = Queue::default();
        q.replace(vec![library::Track::default(); 3], 0);
        q.repeat = Repeat::One;
        assert!(super::after_end(&mut q, false));
        assert_eq!(q.current_index(), Some(0));
        assert!(super::after_end(&mut q, true));
        assert_eq!(q.current_index(), Some(1));
        q.repeat = Repeat::Off;
        q.jump(2);
        assert!(!super::after_end(&mut q, false));
    }

    /// A shuffled album of ten starts on any of its tracks (the clock's nanoseconds alone
    /// always gave the first on Windows, where they come in hundreds).
    #[test]
    fn a_shuffle_starts_anywhere() {
        let mut starts = [0usize; 10];
        for _ in 0..10_000 {
            starts[crate::queue::below(super::seed(), 10)] += 1;
        }
        assert!(starts.iter().all(|&n| (800..1200).contains(&n)), "{starts:?}");
    }

    #[test]
    fn queue_summary_reads_as_a_count() {
        assert_eq!(super::queue_summary(0, 0.0), "");
        assert_eq!(super::queue_summary(1, 238.0), "1 track · 4 min");
        assert_eq!(super::queue_summary(180, 116_640.0), "180 tracks · 32 h 24 min");
    }

    #[test]
    fn unplayable_track_note_names_it() {
        assert_eq!(super::cannot_play(Some("Usseewa")), "Can\u{2019}t play \u{201c}Usseewa\u{201d}");
        assert_eq!(super::cannot_play(Some("  ")), "Can\u{2019}t play this track");
        assert_eq!(super::cannot_play(None), "Can\u{2019}t play this track");
    }

    /// A track measured against its own length through crossfades: it is current from the
    /// middle of the overlap with the one before (it shows from there) to the middle of the
    /// one after, the engine keeping each overlap within a fifth of each track. Every track
    /// is still counted (75% or four minutes) and scrobbled (half or four minutes), with
    /// the longest crossfade, at any length the crossfade applies to.
    #[test]
    fn crossfaded_tracks_are_counted_and_scrobbled_by_their_own_length() {
        for duration in [3.0f64, 10.0, 31.0, 61.0, 180.0, 300.0, 1200.0] {
            let rate = 48_000u32;
            let total = (duration * f64::from(rate)) as u64;
            let len = player_core::crossfade::overlap_frames(12.0, rate, Some(total), total, Some(total)).unwrap_or(0) as f64 / f64::from(rate);
            // Shown from the middle of the incoming overlap to the middle of the outgoing.
            let (from, to) = (len / 2.0, duration - len / 2.0);
            let mut l = super::Listening::default();
            let (mut scrobbled_at, mut counted_at) = (None, None);
            let mut pos = from;
            let mut now = std::time::Instant::now();
            while pos <= to {
                let (s, c) = super::listen(&mut l, pos, duration, true, now);
                if s && scrobbled_at.is_none() {
                    scrobbled_at = Some(pos);
                }
                if c {
                    counted_at = Some(pos);
                }
                pos += 0.1;
                now += std::time::Duration::from_millis(100);
            }
            assert!(counted_at.is_some(), "{duration} s with a {len:.2} s crossfade each side: counted");
            if duration > 30.0 {
                assert!(scrobbled_at.is_some(), "{duration} s: scrobbled");
            }
        }
    }

    /// Each play is scrobbled once: not lost when a position report of the track before comes
    /// just after the next one started (gapless, crossfade, a skip), not twice across seeks
    /// within it, and once again when it is played again (repeat: a new start, a new token).
    #[test]
    fn a_play_is_scrobbled_once_across_track_changes_and_seeks() {
        let t = library::query::Track { title: "Lantern".into(), artist: "A".into(), duration: 200.0, ..Default::default() };
        let play = || crate::connections::scrobble::Play { lastfm: crate::connections::scrobble::scrobble_of(&t, 0), listenbrainz: crate::connections::listens::listen_of(&t, 0, None) };
        let mut scrobbled = Vec::new();
        let mut now = std::time::Instant::now();
        let mut tick = |l: &mut super::Listening, token: u64, pos: f64, advance: std::time::Duration| {
            now += advance;
            if let Some((true, _)) = super::report(l, token, pos, 200.0, true, now)
                && l.scrobble.take().is_some()
            {
                scrobbled.push(token);
            }
        };
        for token in 1..=3u64 {
            // `TrackStarted`, then a report still of the track before, then the track itself.
            let mut l = super::Listening { token, scrobble: Some(play()), ..Default::default() };
            tick(&mut l, token - 1, 199.0, std::time::Duration::from_millis(100));
            let mut pos = 0.0;
            while pos < 200.0 {
                tick(&mut l, token, pos, std::time::Duration::from_millis(500));
                pos += if (50.0..50.5).contains(&pos) { 60.0 } else { 0.5 };
                if (150.0..150.5).contains(&pos) {
                    // A seek back to the start, and on.
                    tick(&mut l, token, 0.0, std::time::Duration::from_millis(100));
                    tick(&mut l, token, 160.0, std::time::Duration::from_millis(100));
                }
            }
        }
        assert_eq!(scrobbled, [1, 2, 3]);
    }

    #[test]
    fn the_seek_bar_is_set_when_its_fill_would_end_on_another_pixel() {
        use super::bar_moves;
        // 240 s on 960 px: a pixel a quarter of a second.
        assert!(!bar_moves((10.0, 240.0), (10.1, 240.0), 960.0));
        assert!(bar_moves((10.0, 240.0), (10.25, 240.0), 960.0));
        assert!(bar_moves((10.0, 240.0), (9.75, 240.0), 960.0), "back");
        assert!(bar_moves((10.0, 240.0), (10.0, 180.0), 960.0), "another track's length");
        assert!(bar_moves((10.0, 240.0), (10.1, 240.0), 0.0), "the width not known yet");
        assert!(!bar_moves((10.0, 240.0), (10.0, 240.0), 0.0));
        assert!(!bar_moves((240.0, 240.0), (241.0, 240.0), 960.0), "past the end");
    }

    /// Ticked every 100 ms, the bar as set ends where the exact position would have it at every
    /// tick, for short and long tracks, narrow and wide bars and fractional scale factors (the
    /// zoom); and the frames asked for drop with the track's length.
    #[test]
    fn the_seek_bar_as_set_always_draws_the_exact_position() {
        use super::bar_moves;
        let mut sets = Vec::new();
        for duration in [20.0f32, 240.0, 3.0 * 3600.0] {
            for px in [300.0f32, 960.0, 1234.5, 2600.0] {
                let mut shown = (0.0f32, duration);
                let mut n = 0;
                for tick in 0..6000 {
                    // Round again at the end (repeat).
                    let now = ((tick as f32 * 0.1) % duration, duration);
                    if bar_moves(shown, now, px) {
                        shown = now;
                        n += 1;
                    }
                    let end = |p: f32| (px * (p / duration).clamp(0.0, 1.0)).round();
                    assert_eq!(end(shown.0), end(now.0), "{duration} s on {px} px, tick {tick}");
                }
                sets.push((duration, px, n));
            }
        }
        // 10 minutes of ticks (6000): 20 s tracks move every tick; 4 minutes on 960 px, four
        // times a second, on 300 px under one and a half; 3 hours on 960 px, 53 times in all.
        let at = |d: f32, px: f32| sets.iter().find(|s| s.0 == d && s.1 == px).unwrap().2;
        assert!(at(20.0, 300.0) >= 5900, "{sets:?}");
        assert!((2350..=2450).contains(&at(240.0, 960.0)), "{sets:?}");
        assert!((700..=800).contains(&at(240.0, 300.0)), "{sets:?}");
        assert!((50..=60).contains(&at(3.0 * 3600.0, 960.0)), "{sets:?}");
    }

    /// With a step (macOS: 6 physical px at a scale factor of 2), ticked every 100 ms: a track
    /// of some minutes sets the bar once a second, on the tick its second turns over; a short
    /// one every step; the bar is never a step or a second behind; back is at once. Without one
    /// (Windows, Linux) it is `bar_moves` and nothing else.
    #[test]
    fn the_seek_bar_steps_with_the_time_label_where_a_frame_is_the_whole_window() {
        use super::{bar_due, bar_moves};
        let run = |duration: f32, px: f32, step: f32| {
            let mut shown = (0.0f32, duration);
            let mut sets = 0;
            for tick in 1..3000 {
                let now = (tick as f32 * 0.1, duration);
                if now.0 >= duration {
                    break;
                }
                let due = bar_due(shown, now, px, step);
                if step == 0.0 {
                    assert_eq!(due, bar_moves(shown, now, px), "{duration} s on {px} px, tick {tick}");
                }
                if due {
                    shown = now;
                    sets += 1;
                }
                let behind = px * (now.0 - shown.0) / duration;
                assert!(behind < step.max(1.0), "{duration} s on {px} px, tick {tick}: {behind} px behind");
                // A second behind only where that is under a pixel (nothing to draw).
                assert!(now.0.floor() == shown.0.floor() || !bar_moves(shown, now, px), "{duration} s on {px} px, tick {tick}: a second behind");
            }
            sets
        };
        // 4 minutes on 900 px: 3.75 px a second, under the step: once a second (239 in 240 s),
        // where every pixel is 898.
        assert!((235..=240).contains(&run(240.0, 900.0, 6.0)), "{}", run(240.0, 900.0, 6.0));
        assert!((880..=900).contains(&run(240.0, 900.0, 0.0)), "{}", run(240.0, 900.0, 0.0));
        // 30 s on 900 px: 3 px a tick, so every second or third tick (two make the step or fall
        // a hair short of it), every tick without.
        assert!((100..=155).contains(&run(30.0, 900.0, 6.0)), "{}", run(30.0, 900.0, 6.0));
        assert!((295..=300).contains(&run(30.0, 900.0, 0.0)), "{}", run(30.0, 900.0, 0.0));
        // 3 hours: a pixel in 12 s, set as it is crossed, step or none.
        assert_eq!(run(10_800.0, 900.0, 6.0), run(10_800.0, 900.0, 0.0));
        // Back, another length, a width not known: at once.
        assert!(bar_due((100.0, 240.0), (99.7, 240.0), 900.0, 6.0), "back within the second");
        assert!(bar_due((100.0, 240.0), (0.0, 240.0), 900.0, 6.0), "round again");
        assert!(bar_due((100.2, 240.0), (100.3, 200.0), 900.0, 6.0), "another track's length");
        assert!(bar_due((100.2, 240.0), (100.3, 240.0), 0.0, 6.0), "the width not known yet");
        assert!(!bar_due((100.2, 240.0), (100.6, 240.0), 900.0, 6.0), "a pixel and a half on, the same second");
        assert!(bar_due((100.2, 240.0), (101.0, 240.0), 900.0, 6.0), "the second turns over");
    }

    #[test]
    fn listening_counts_steady_steps_and_stalls_but_rejects_seeks_crossfades_and_pauses() {
        use std::time::{Duration, Instant};

        // Steady 100 ms steps (visible window rate).
        let mut l = super::Listening::default();
        let mut now = Instant::now();
        for i in 0..=100 {
            super::listen(&mut l, i as f64 * 0.1, 200.0, true, now);
            now += Duration::from_millis(100);
        }
        assert!((l.listened - 10.0).abs() < 1e-9, "100 ms steps: {}", l.listened);

        // Steady 500 ms steps (hidden window rate).
        let mut l = super::Listening::default();
        let mut now = Instant::now();
        for i in 0..=20 {
            super::listen(&mut l, i as f64 * 0.5, 200.0, true, now);
            now += Duration::from_millis(500);
        }
        assert!((l.listened - 10.0).abs() < 1e-9, "500 ms steps: {}", l.listened);

        // A 3 s stall: counts what actually played, capped at wall-clock time.
        let mut l = super::Listening::default();
        let t0 = Instant::now();
        super::listen(&mut l, 10.0, 200.0, true, t0);
        super::listen(&mut l, 13.0, 200.0, true, t0 + Duration::from_secs(3));
        assert!((l.listened - 3.0).abs() < 1e-9, "3 s stall: {}", l.listened);
        // Slightly ahead of wall clock within slack: still counts, capped at wall time.
        super::listen(&mut l, 16.15, 200.0, true, t0 + Duration::from_secs(6));
        assert!((l.listened - 6.0).abs() < 1e-9, "capped at wall time: {}", l.listened);

        // A 30 s forward seek: counts 0.
        let mut l = super::Listening::default();
        let t0 = Instant::now();
        super::listen(&mut l, 10.0, 200.0, true, t0);
        super::listen(&mut l, 40.0, 200.0, true, t0 + Duration::from_millis(100));
        assert_eq!(l.listened, 0.0, "30 s forward seek must not count");

        // Backward seek: counts 0, and steady progress after it counts normally.
        let mut l = super::Listening::default();
        let t0 = Instant::now();
        super::listen(&mut l, 50.0, 200.0, true, t0);
        super::listen(&mut l, 50.5, 200.0, true, t0 + Duration::from_millis(500));
        super::listen(&mut l, 20.0, 200.0, true, t0 + Duration::from_millis(600));
        assert!((l.listened - 0.5).abs() < 1e-9, "backward seek must not count");
        super::listen(&mut l, 20.5, 200.0, true, t0 + Duration::from_millis(1100));
        assert!((l.listened - 1.0).abs() < 1e-9, "progress after backward seek counts");

        // Crossfade jump: first report mid-track counts 0, and a jump from 0 to 6 s in 100 ms counts 0.
        let mut l = super::Listening::default();
        let t0 = Instant::now();
        super::listen(&mut l, 6.0, 200.0, true, t0);
        assert_eq!(l.listened, 0.0, "first report mid-crossfade counts 0");
        super::listen(&mut l, 6.1, 200.0, true, t0 + Duration::from_millis(100));
        assert!((l.listened - 0.1).abs() < 1e-9);

        let mut l = super::Listening::default();
        super::listen(&mut l, 0.0, 200.0, true, t0);
        super::listen(&mut l, 6.0, 200.0, true, t0 + Duration::from_millis(100));
        assert_eq!(l.listened, 0.0, "crossfade jump from 0 counts 0");

        // Pause and resume: nothing counted while paused, and the first report after resume
        // does not count the paused span (even if position moved while paused or right at resume).
        let mut l = super::Listening::default();
        let t0 = Instant::now();
        super::listen(&mut l, 10.0, 200.0, true, t0);
        super::listen(&mut l, 10.5, 200.0, true, t0 + Duration::from_millis(500));
        assert!((l.listened - 0.5).abs() < 1e-9);
        // Paused for 20 s (with a report while paused, plus a position jump).
        super::listen(&mut l, 10.5, 200.0, false, t0 + Duration::from_secs(1));
        super::listen(&mut l, 15.0, 200.0, false, t0 + Duration::from_secs(10));
        assert!((l.listened - 0.5).abs() < 1e-9, "nothing counted while paused");
        // Resumed 10 s later: even if position advanced by 5 s since the last paused report,
        // the first report after resume only anchors the clock and counts nothing.
        super::listen(&mut l, 20.0, 200.0, true, t0 + Duration::from_secs(20));
        assert!((l.listened - 0.5).abs() < 1e-9, "first report after resume must not count paused span");
        // Subsequent steady playback counts normally.
        super::listen(&mut l, 20.5, 200.0, true, t0 + Duration::from_millis(20_500));
        assert!((l.listened - 1.0).abs() < 1e-9, "steady playback after resume counts");
    }

    #[test]
    fn play_counting_threshold() {
        assert_eq!(counts_after(200.0), 150.0);
        assert_eq!(counts_after(1200.0), 240.0);
        assert_eq!(counts_after(0.5), 1.0);
    }
}
