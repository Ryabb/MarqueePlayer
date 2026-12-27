//! The play queue: an ordered list with a current position. Pure logic, no UI and no
//! engine, so it is unit-tested on its own.

use library::Track;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn cycle(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Unique per queue entry, stable while it moves around.
    pub uid: u64,
    pub track: Track,
}

/// Shuffle is a mode. Turning it on remembers the order (by uid) and shuffles what is
/// still to come; the playing item keeps playing. Turning it off puts the remembered
/// order back and playback continues from the playing item's place in it.
///
/// While shuffle is on:
/// - Items added go back, when it is turned off, right after the item they followed in
///   the shuffled order. "Play next" therefore still plays next after turning it off.
/// - Items moved by hand return to their original place when it is turned off: the
///   original order wins. Removed items stay removed.
/// - A new queue (playing an album) is remembered as its own original order and
///   shuffled, since the mode stays on. `replace_shuffled` (an album's Shuffle) remembers
///   the list's order too, and starts on a random item with the rest shuffled after it.
/// - With Repeat All, each pass is a new order. On the last item, `peek_next` is a random
///   other item (not the same track, when there is another), chosen ahead so the engine
///   can go into it gaplessly. When it starts (`skip_next`, or `moved_on_to` for the
///   engine's own hand-over), the queue is reordered: it first, the rest shuffled after
///   it. Items added while shuffled join the order turned back to at that point, where
///   turning shuffle off would have put them.
#[derive(Debug, Default)]
pub struct Queue {
    items: Vec<Item>,
    current: Option<usize>,
    next_uid: u64,
    pub repeat: Repeat,
    /// The order before shuffle, while shuffle is on.
    original: Option<Vec<u64>>,
    rng: u64,
    /// Bumped by every change to the items, their order or the shuffle state (not by
    /// the current item moving), so the saved queue is rewritten only when it changed.
    revision: u64,
    /// Bumped only when the queue is replaced or cleared, or each of its items removed: what a
    /// plugin adds is for the queue it was told of (plugins/queue.rs).
    replaced: u64,
}

impl Queue {
    fn make(&mut self, tracks: Vec<Track>) -> Vec<Item> {
        tracks
            .into_iter()
            .map(|track| {
                self.next_uid += 1;
                Item { uid: self.next_uid, track }
            })
            .collect()
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Replace each item's track data with `fresh(track id)` where that differs (a
    /// rescan moved, renamed or retagged it; the ids stay). Items it returns `None` for
    /// are left as they are. Returns (any changed, the current one changed).
    pub fn update_tracks(&mut self, fresh: impl Fn(i64) -> Option<Track>) -> (bool, bool) {
        let (mut any, mut current) = (false, false);
        for (i, item) in self.items.iter_mut().enumerate() {
            if let Some(t) = fresh(item.track.id)
                && t != item.track
            {
                item.track = t;
                any = true;
                current |= self.current == Some(i);
            }
        }
        (any, current)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    /// How many times the queue was replaced or cleared (not added to, moved or skipped in).
    pub fn replaced(&self) -> u64 {
        self.replaced
    }

    /// The items after the current one, in the order they play (none with nothing current).
    pub fn ahead(&self) -> usize {
        self.current.map_or(0, |c| self.items.len() - c - 1)
    }

    /// What `restore` needs: each item's track id and, while shuffled, its place in the
    /// order from before shuffle (`None` for items added while shuffled).
    pub fn snapshot(&self) -> Vec<(i64, Option<i64>)> {
        let rank: std::collections::HashMap<u64, i64> = self
            .original
            .iter()
            .flatten()
            .enumerate()
            .map(|(i, u)| (*u, i as i64))
            .collect();
        self.items.iter().map(|i| (i.track.id, rank.get(&i.uid).copied())).collect()
    }

    /// A queue as saved by `snapshot` (minus tracks that are gone). With `shuffled`, the
    /// items that have a place in the original order are remembered in that order, so
    /// turning shuffle off restores it; if none has one, the order as given is the
    /// original.
    pub fn restore(items: Vec<(Track, Option<i64>)>, current: Option<usize>, shuffled: bool, repeat: Repeat, seed: u64) -> Self {
        let mut q = Queue { repeat, rng: seed, ..Default::default() };
        let ranks: Vec<Option<i64>> = items.iter().map(|(_, r)| *r).collect();
        q.items = q.make(items.into_iter().map(|(t, _)| t).collect());
        q.current = current.filter(|&c| c < q.items.len());
        if shuffled {
            let mut known: Vec<(i64, u64)> =
                q.items.iter().zip(&ranks).filter_map(|(i, r)| r.map(|r| (r, i.uid))).collect();
            if known.is_empty() {
                q.original = Some(q.uids());
            } else {
                known.sort_by_key(|(r, _)| *r);
                q.original = Some(known.into_iter().map(|(_, u)| u).collect());
            }
        }
        q
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&Item> {
        self.current.and_then(|i| self.items.get(i))
    }

    /// Replace the queue and make `start` current. Under shuffle, what follows `start` is
    /// shuffled and the given order is remembered.
    pub fn replace(&mut self, tracks: Vec<Track>, start: usize) -> Option<&Item> {
        self.touch();
        self.replaced += 1;
        self.items = self.make(tracks);
        self.current = (start < self.items.len()).then_some(start);
        if self.original.is_some() {
            self.original = Some(self.uids());
            let seed = self.next_seed();
            self.shuffle_upcoming(seed);
        }
        self.current()
    }

    /// Replace the queue under shuffle (turned on if it was off): the given order is the
    /// one remembered, a random item (any as likely) is current and first, and the rest
    /// are shuffled after it. `seed` varies both.
    pub fn replace_shuffled(&mut self, tracks: Vec<Track>, seed: u64) -> Option<&Item> {
        self.touch();
        self.replaced += 1;
        self.items = self.make(tracks);
        self.original = Some(self.uids());
        self.rng = seed;
        let mut s = seed;
        let first = below(splitmix(&mut s), self.items.len());
        self.current = (first < self.items.len()).then_some(0);
        if self.current.is_some() {
            self.items[..=first].rotate_right(1);
        }
        let s = self.next_seed();
        self.shuffle_upcoming(s);
        self.current()
    }

    fn uids(&self) -> Vec<u64> {
        self.items.iter().map(|i| i.uid).collect()
    }

    fn current_uid(&self) -> Option<u64> {
        self.current().map(|i| i.uid)
    }

    fn restore_current(&mut self, uid: Option<u64>) {
        self.current = uid.and_then(|u| self.items.iter().position(|i| i.uid == u));
    }

    fn next_seed(&mut self) -> u64 {
        self.rng = seed_after(self.rng);
        self.rng
    }

    pub fn shuffled(&self) -> bool {
        self.original.is_some()
    }

    /// Turn shuffle on or off (see the type's doc). `seed` varies the order.
    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        self.touch();
        match (on, self.original.is_some()) {
            (true, false) => {
                self.original = Some(self.uids());
                self.rng = seed;
                let s = self.next_seed();
                self.shuffle_upcoming(s);
            }
            (false, true) => self.restore_original(),
            _ => {}
        }
    }

    fn restore_original(&mut self) {
        if self.original.is_none() {
            return;
        }
        let uid = self.current_uid();
        self.items = self.original_order();
        self.original = None;
        self.restore_current(uid);
    }

    /// The items in the order turning shuffle off gives (see the type's doc).
    fn original_order(&self) -> Vec<Item> {
        let rank: std::collections::HashMap<u64, usize> = self.original.iter().flatten().enumerate().map(|(i, u)| (*u, i)).collect();
        // Known items in their original order.
        let mut out: Vec<Item> = self.items.iter().filter(|i| rank.contains_key(&i.uid)).cloned().collect();
        out.sort_by_key(|i| rank[&i.uid]);
        // Items added while shuffled: after the item they followed in the shuffled order.
        for (k, item) in self.items.iter().enumerate() {
            if rank.contains_key(&item.uid) {
                continue;
            }
            let at = match k.checked_sub(1).map(|p| self.items[p].uid) {
                Some(pred) => out.iter().position(|i| i.uid == pred).map_or(out.len(), |p| p + 1),
                None => 0,
            };
            out.insert(at, item.clone());
        }
        out
    }

    /// Under shuffle with Repeat All, on the last of two or more items: the index of the
    /// item the next pass starts with. Drawn from the random state without moving it, so
    /// it stays the same until the queue changes. Never the playing item, nor another
    /// entry of its track while there is any other track.
    fn pass_start(&self) -> Option<usize> {
        let c = self.current?;
        if self.original.is_none() || self.repeat != Repeat::All || c == 0 || c + 1 != self.items.len() {
            return None;
        }
        let playing = &self.items[c].track;
        let other = |i: &usize| self.items[*i].track.id != playing.id || self.items[*i].track.path != playing.path;
        let mut s = seed_after(self.rng);
        let x = splitmix(&mut s);
        match (0..c).filter(other).count() {
            0 => Some(below(x, c)),
            k => (0..c).filter(other).nth(below(x, k)),
        }
    }

    /// Start the next pass at `first` (`pass_start`): the order turned back to takes in the
    /// items added while shuffled, then `first` is current and first, and the rest (the
    /// item just played among them) are shuffled after it.
    fn new_pass(&mut self, first: usize) {
        let uid = self.items[first].uid;
        self.items = self.original_order();
        self.original = Some(self.uids());
        self.restore_current(Some(uid));
        let at = self.current.unwrap_or(0);
        self.items[..=at].rotate_right(1);
        self.current = Some(0);
        // The draw `pass_start` used, then a new one for the shuffle.
        self.next_seed();
        let s = self.next_seed();
        self.shuffle_upcoming(s);
    }

    /// Insert at `index` (clamped to the end). The current item stays current.
    pub fn insert_at(&mut self, index: usize, tracks: Vec<Track>) -> usize {
        self.touch();
        let uid = self.current_uid();
        let items = self.make(tracks);
        let at = index.min(self.items.len());
        self.items.splice(at..at, items);
        self.restore_current(uid);
        at
    }

    /// Move the item at `from` so it ends up at index `to` (in the list after the move).
    /// The current item stays current.
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.items.len() {
            return;
        }
        self.touch();
        let uid = self.current_uid();
        let item = self.items.remove(from);
        let to = to.min(self.items.len());
        self.items.insert(to, item);
        self.restore_current(uid);
    }

    /// Move the items at `rows` as one block, in their order, to the line before `at` (in the
    /// list before the move: `selection::move_block`). Where the block starts now. The current
    /// item stays current.
    pub fn move_block(&mut self, rows: &[usize], at: usize) -> usize {
        let (order, start) = crate::selection::move_block(self.items.len(), rows, at);
        if order.iter().enumerate().all(|(i, &j)| i == j) {
            return start;
        }
        self.touch();
        let uid = self.current_uid();
        let mut old: Vec<Option<Item>> = std::mem::take(&mut self.items).into_iter().map(Some).collect();
        self.items = order.into_iter().filter_map(|j| old[j].take()).collect();
        self.restore_current(uid);
        start
    }

    /// Where the first of them is now (as `insert_next` and `insert_at` say).
    pub fn append(&mut self, tracks: Vec<Track>) -> usize {
        self.touch();
        let at = self.items.len();
        let items = self.make(tracks);
        self.items.extend(items);
        at
    }

    /// Insert right after the current item (at the end when there is none).
    pub fn insert_next(&mut self, tracks: Vec<Track>) -> usize {
        self.touch();
        let items = self.make(tracks);
        let at = self.current.map_or(self.items.len(), |c| c + 1);
        self.items.splice(at..at, items);
        at
    }

    #[cfg(test)]
    pub fn remove(&mut self, index: usize) {
        self.remove_many(&[index]);
    }

    /// Remove the items at `rows` (any order; repeats and rows past the end are ignored). If
    /// the current one goes, the first item after it that stays takes its place.
    pub fn remove_many(&mut self, rows: &[usize]) {
        let n = self.items.len();
        let mut gone = vec![false; n];
        for &r in rows {
            if r < n {
                gone[r] = true;
            }
        }
        if !gone.contains(&true) {
            return;
        }
        self.touch();
        self.current = self.current.and_then(|c| {
            let before = gone[..c].iter().filter(|g| **g).count();
            let left = n - gone.iter().filter(|g| **g).count();
            let at = c - before;
            (at < left).then_some(at)
        });
        let mut i = 0;
        self.items.retain(|_| {
            let keep = !gone[i];
            i += 1;
            keep
        });
        // Emptied, as clearing it would: what a plugin adds is for the queue it was told of.
        if self.items.is_empty() {
            self.replaced += 1;
        }
    }

    pub fn clear(&mut self) {
        self.touch();
        self.replaced += 1;
        self.items.clear();
        self.current = None;
        if self.original.is_some() {
            self.original = Some(Vec::new());
        }
    }

    pub fn jump(&mut self, index: usize) -> Option<&Item> {
        if index < self.items.len() {
            self.current = Some(index);
        }
        self.current()
    }

    /// The engine went on by itself to `uid`, the item `peek_next` handed it: it becomes
    /// current as `skip_next` makes it (a new pass under shuffle with Repeat All).
    pub fn moved_on_to(&mut self, uid: u64) {
        match self.pass_start() {
            Some(first) if self.items[first].uid == uid => self.new_pass(first),
            _ => self.set_current_uid(uid),
        }
    }

    pub fn set_current_uid(&mut self, uid: u64) {
        if let Some(i) = self.items.iter().position(|it| it.uid == uid) {
            self.current = Some(i);
        }
    }

    /// The item that follows the current one under the repeat mode, without moving.
    pub fn peek_next(&self) -> Option<&Item> {
        let c = self.current?;
        match self.repeat {
            Repeat::One => self.items.get(c),
            Repeat::All if c + 1 >= self.items.len() => self.pass_start().map_or(self.items.first(), |i| self.items.get(i)),
            _ => self.items.get(c + 1),
        }
    }

    /// Move to the next item for a user skip, or at the end of a track. Repeat-one does not
    /// trap a skip.
    pub fn skip_next(&mut self) -> Option<&Item> {
        if let Some(first) = self.pass_start() {
            self.new_pass(first);
            return self.current();
        }
        let c = self.current?;
        let n = if c + 1 < self.items.len() {
            c + 1
        } else if self.repeat != Repeat::Off {
            0
        } else {
            return None;
        };
        self.current = Some(n);
        self.current()
    }

    pub fn skip_previous(&mut self) -> Option<&Item> {
        let c = self.current?;
        let p = if c > 0 {
            c - 1
        } else if self.repeat != Repeat::Off {
            self.items.len().checked_sub(1)?
        } else {
            0
        };
        self.current = Some(p);
        self.current()
    }

    /// Shuffle everything after the current item.
    pub fn shuffle_upcoming(&mut self, seed: u64) {
        self.touch();
        let start = self.current.map_or(0, |c| c + 1);
        let tail = &mut self.items[start..];
        // Fisher-Yates: every order as likely as any other.
        let mut state = seed;
        for i in (1..tail.len()).rev() {
            tail.swap(i, below(splitmix(&mut state), i + 1));
        }
    }
}

/// The queue's random state after `rng` (a step of an LCG); each step seeds one draw.
fn seed_after(rng: u64) -> u64 {
    rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407)
}

/// splitmix64's next number from `state`: good for any seed, zero or a small count included.
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `x` (64 random bits) as an index below `n`: its high bits scaled, not a remainder
/// (which takes the low bits and favours small indexes). The bias left is under n / 2^64.
pub fn below(x: u64, n: usize) -> usize {
    ((u128::from(x) * n as u128) >> 64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: i64) -> Track {
        Track {
            id,
            album_id: 1,
            path: format!("{id}.opus"),
            title: format!("t{id}"),
            artist: "a".into(),
            album: "x".into(),
            album_artist: "a".into(),
            disc_no: None,
            track_no: None,
            duration: 1.0,
            art: None,
            ..Track::default()
        }
    }

    fn ids(q: &Queue) -> Vec<i64> {
        q.items().iter().map(|i| i.track.id).collect()
    }

    #[test]
    fn only_replacing_or_clearing_counts_as_another_queue() {
        let mut q = Queue::default();
        q.replace((1..=4).map(t).collect(), 1);
        let (first, ahead) = (q.replaced(), q.ahead());
        assert_eq!(ahead, 2);
        q.append(vec![t(5)]);
        q.insert_next(vec![t(6)]);
        q.move_item(4, 2);
        q.remove_many(&[3]);
        q.skip_next();
        q.set_shuffle(true, 3);
        assert_eq!((q.replaced(), q.ahead()), (first, 2), "{:?}", ids(&q));
        q.replace_shuffled((1..=3).map(t).collect(), 4);
        assert_eq!(q.replaced(), first + 1);
        q.clear();
        assert_eq!((q.replaced(), q.ahead()), (first + 2, 0));
        q.replace((1..=2).map(t).collect(), 0);
        q.remove_many(&[0, 1]);
        assert_eq!(q.replaced(), first + 4, "emptied by removing each item");
    }

    #[test]
    fn replace_and_advance() {
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3)], 1);
        assert_eq!(q.current().unwrap().track.id, 2);
        assert_eq!(q.peek_next().unwrap().track.id, 3);
        assert_eq!(q.skip_next().unwrap().track.id, 3);
        assert!(q.peek_next().is_none());
        assert!(q.skip_next().is_none());
        q.repeat = Repeat::All;
        assert_eq!(q.peek_next().unwrap().track.id, 1);
        q.repeat = Repeat::One;
        assert_eq!(q.peek_next().unwrap().track.id, 3);
        assert_eq!(q.skip_next().unwrap().track.id, 1, "skip escapes repeat-one");
    }

    #[test]
    fn insert_next_goes_after_current() {
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3)], 0);
        q.insert_next(vec![t(9)]);
        assert_eq!(ids(&q), vec![1, 9, 2, 3]);
        let mut e = Queue::default();
        e.insert_next(vec![t(5)]);
        assert_eq!(ids(&e), vec![5]);
    }

    #[test]
    fn remove_keeps_current_pointing_at_the_same_item() {
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3), t(4)], 2);
        q.remove(0);
        assert_eq!(q.current().unwrap().track.id, 3);
        q.remove(3);
        q.remove(1); // the current one: the next item takes its place
        assert_eq!(q.current().unwrap().track.id, 4);
    }

    #[test]
    fn shuffle_toggle_restores_order_and_keeps_the_current_track() {
        let mut q = Queue::default();
        q.replace((1..=10).map(t).collect(), 3);
        q.set_shuffle(true, 7);
        assert!(q.shuffled());
        assert_eq!(&ids(&q)[..4], &[1, 2, 3, 4], "played part and current stay");
        assert_ne!(&ids(&q)[4..], &[5, 6, 7, 8, 9, 10]);
        assert_eq!(q.current().unwrap().track.id, 4);
        // Play on two tracks in shuffled order, then turn shuffle off.
        q.skip_next();
        q.skip_next();
        let playing = q.current().unwrap().track.id;
        q.set_shuffle(false, 0);
        assert!(!q.shuffled());
        assert_eq!(ids(&q), (1..=10).collect::<Vec<_>>());
        assert_eq!(q.current().unwrap().track.id, playing, "the playing track keeps playing");
        assert_eq!(q.current_index(), Some(playing as usize - 1), "and continues from its original place");
    }

    /// Shuffle with Repeat All: on the last item `peek_next` is what plays next, the end of
    /// the pass gives a new order starting with it, and never the track just played.
    #[test]
    fn repeat_all_reshuffles_each_pass() {
        let mut q = Queue { repeat: Repeat::All, ..Default::default() };
        q.replace_shuffled((1..=10).map(t).collect(), 77);
        let mut orders = std::collections::HashSet::new();
        for _ in 0..30 {
            let order = ids(&q);
            let mut sorted = order.clone();
            sorted.sort();
            assert_eq!(sorted, (1..=10).collect::<Vec<_>>());
            orders.insert(order);
            for _ in 0..9 {
                let next = q.peek_next().unwrap().uid;
                assert_eq!(q.skip_next().unwrap().uid, next);
            }
            assert_eq!(q.current_index(), Some(9));
            let last = q.current().unwrap().track.id;
            let next = q.peek_next().unwrap().uid;
            assert_eq!(q.peek_next().unwrap().uid, next, "the same until the queue changes");
            let r = q.revision();
            assert_eq!(q.skip_next().unwrap().uid, next, "what peek_next said plays");
            assert_eq!(q.current_index(), Some(0), "first of the new pass");
            assert_ne!(q.current().unwrap().track.id, last, "not the track just played");
            assert!(q.revision() > r, "the new order is saved");
        }
        assert!(orders.len() > 25, "a new order each pass: {}", orders.len());
    }

    /// After passes in new orders, shuffle off still gives the order from before shuffle,
    /// with an item added while shuffled after what it followed, and the playing track on.
    #[test]
    fn shuffle_off_after_new_passes_restores_the_original_order() {
        let mut q = Queue { repeat: Repeat::All, ..Default::default() };
        q.replace_shuffled((1..=8).map(t).collect(), 11);
        q.skip_next();
        q.insert_next(vec![t(50)]);
        let before_50 = q.current().unwrap().track.id;
        for _ in 0..7 {
            q.skip_next();
        }
        assert_eq!(q.current_index(), Some(8));
        q.skip_next(); // a new pass
        q.skip_next();
        q.skip_next(); // and on into it
        let playing = q.current().unwrap().track.id;
        // Saved and restored on the way.
        let snap = q.snapshot();
        assert!(snap.iter().all(|(_, r)| r.is_some()), "the added item has its place now");
        let mut q = Queue::restore(snap.iter().map(|&(id, r)| (t(id), r)).collect(), q.current_index(), true, Repeat::All, 9);
        q.set_shuffle(false, 0);
        let v = ids(&q);
        assert_eq!(v.iter().copied().filter(|x| *x < 50).collect::<Vec<_>>(), (1..=8).collect::<Vec<_>>());
        let p = v.iter().position(|&x| x == 50).unwrap();
        assert_eq!(v[p - 1], before_50, "the added item follows what it followed");
        assert_eq!(q.current().unwrap().track.id, playing);
    }

    #[test]
    fn insert_and_move_keep_the_current_item() {
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3), t(4)], 1);
        q.insert_at(0, vec![t(9)]);
        assert_eq!(ids(&q), vec![9, 1, 2, 3, 4]);
        assert_eq!(q.current().unwrap().track.id, 2);
        q.move_item(4, 0);
        assert_eq!(ids(&q), vec![4, 9, 1, 2, 3]);
        assert_eq!(q.current().unwrap().track.id, 2);
        q.move_item(3, 4); // the current item itself
        assert_eq!(ids(&q), vec![4, 9, 1, 3, 2]);
        assert_eq!(q.current().unwrap().track.id, 2);
        q.insert_at(99, vec![t(7)]);
        assert_eq!(*ids(&q).last().unwrap(), 7);
    }

    /// What is saved at exit and restored at start: the order, the current item, and
    /// under shuffle the order to go back to, including an item added while shuffled.
    #[test]
    fn snapshot_and_restore_keep_shuffle_and_its_original_order() {
        let mut q = Queue::default();
        q.replace((1..=8).map(t).collect(), 2);
        q.repeat = Repeat::All;
        q.set_shuffle(true, 42);
        q.insert_next(vec![t(50)]);
        let before = ids(&q);
        let snap = q.snapshot();
        let current = q.current_index();
        assert_eq!(snap.iter().filter(|(_, r)| r.is_none()).count(), 1, "only the added item has no original place");

        let tracks = |snap: &[(i64, Option<i64>)]| snap.iter().map(|&(id, r)| (t(id), r)).collect::<Vec<_>>();
        let mut back = Queue::restore(tracks(&snap), current, true, Repeat::All, 7);
        assert_eq!(ids(&back), before);
        assert_eq!(back.current_index(), current);
        assert!(back.shuffled());
        assert_eq!(back.repeat, Repeat::All);
        back.set_shuffle(false, 0);
        let mut expect = Queue::default();
        expect.replace((1..=8).map(t).collect(), 2);
        expect.insert_next(vec![t(50)]);
        assert_eq!(ids(&back), ids(&expect), "shuffle off restores the original order, the added item after its predecessor");
        assert_eq!(back.current().unwrap().track.id, 3);

        // A track gone at restore time is simply missing from both orders.
        let mut fewer = tracks(&snap);
        fewer.retain(|(t, _)| t.id != 5);
        let mut back = Queue::restore(fewer, Some(0), true, Repeat::Off, 1);
        back.set_shuffle(false, 0);
        assert_eq!(ids(&back), vec![1, 2, 3, 50, 4, 6, 7, 8]);

        // Not shuffled: as given.
        let plain = Queue::restore(vec![(t(1), None), (t(2), None)], Some(1), false, Repeat::One, 0);
        assert!(!plain.shuffled());
        assert_eq!((ids(&plain), plain.current_index(), plain.repeat), (vec![1, 2], Some(1), Repeat::One));
        assert!(Queue::restore(vec![], Some(3), false, Repeat::Off, 0).current().is_none());
    }

    #[test]
    fn several_items_go_at_once() {
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3), t(4), t(5)], 2);
        q.remove_many(&[0, 3]);
        assert_eq!(ids(&q), [2, 3, 5]);
        assert_eq!(q.current().unwrap().track.id, 3, "the current item stays current");
        // The current one among them: the first after it that stays.
        q.remove_many(&[1, 0, 9]);
        assert_eq!(ids(&q), [5]);
        assert_eq!(q.current().unwrap().track.id, 5);
        q.remove_many(&[0]);
        assert!(q.current().is_none());
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3)], 2);
        q.remove_many(&[2, 1]);
        assert_eq!(ids(&q), [1]);
        assert!(q.current().is_none(), "nothing after the last one");
    }

    #[test]
    fn a_block_of_items_moves_together() {
        let mut q = Queue::default();
        q.replace(vec![t(1), t(2), t(3), t(4), t(5), t(6)], 3);
        assert_eq!(q.move_block(&[1, 3], 5), 3);
        assert_eq!(ids(&q), [1, 3, 5, 2, 4, 6]);
        assert_eq!(q.current().unwrap().track.id, 4, "the current item moved with the block");
        let r = q.revision();
        assert_eq!(q.move_block(&[3, 4], 3), 3);
        assert_eq!(q.revision(), r, "a move to where it is changes nothing");
    }
}
