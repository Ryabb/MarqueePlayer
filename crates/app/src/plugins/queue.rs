//! What plays from the queue and how much of it is left, for the plugins allowed `queue`
//! (docs/writing-plugins.md, "The queue"): `queue_changed` after `started`, and whenever the
//! queue is replaced, the track playing from it changes, or how much is left, or Repeat. With
//! no such plugin running, nothing is done.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use plugin_api::Event;

use crate::queue::Repeat;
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
    Some(Event::QueueChanged { queue: q.replaced(), ahead, repeat: q.repeat != Repeat::Off, current: q.current().map(|i| super::info(&i.track)) })
}
