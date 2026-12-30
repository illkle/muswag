//! Keep a bounded playback window in the immutable source order. The
//! original rank distinguishes repeated IDs even after a shuffle or restart.
use super::{Draw, Queue, QueueGap, QueueRemoval, source_positions};
use crate::Library;
use anyhow::{Context, Result, ensure};
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    sync::{Arc, OnceLock},
};

const BEHIND: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SourceRef {
    Favorites,
    Songs(crate::SongOrder),
    Playlist(String),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceWindow {
    pub source: SourceRef,
    /// The saved source order in SQLite. Older queues acquire it on restore.
    #[serde(default)]
    pub(super) snapshot: i64,
    /// A new source selected while a catalog transaction owns the writer.
    /// Keep the exact IDs until the next queue checkpoint can freeze them.
    #[serde(skip)]
    pub(super) staged: Option<Arc<[String]>>,
    pub start: usize,
    /// Absolute source offset, independent of edits to the live list.
    #[serde(default)]
    pub end: usize,
    #[serde(default)]
    pub last: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
    pub has_more: bool,
    pub(super) seed: Option<u64>,
    /// When shuffle was disabled after edits, keep the same set of unseen
    /// IDs, but read them in original source order.
    #[serde(default)]
    pub(super) ordered_from: Option<usize>,
    first: Option<(String, usize)>,
    // Sharing a cloned window or an Undo checkpoint must not copy all IDs.
    // Rebuild lazily from the seed and the frozen prefix after a restart.
    #[serde(skip)]
    order: OnceLock<Arc<[(usize, String)]>>,
}

impl SourceWindow {
    fn last_entry(&self, db: &Library) -> Result<Option<(usize, String)>> {
        use rusqlite::OptionalExtension;
        if let Some(ids) = &self.staged {
            return Ok(ids.last().map(|id| (ids.len(), id.clone())));
        }
        Ok(db.db.query_row(
            "SELECT position+1,id FROM queue_source WHERE snapshot=? ORDER BY position DESC LIMIT 1",
            [self.snapshot],
            |r| Ok((r.get::<_, u32>(0)? as usize, r.get(1)?)),
        ).optional()?)
    }

    pub fn read(&self, db: &Library, range: Range<usize>) -> Result<Vec<String>> {
        if let Some(ids) = &self.staged {
            return Ok(ids
                .get(range.start..range.end.min(ids.len()))
                .unwrap_or_default()
                .to_vec());
        }
        db.queued_source(self.snapshot, range)
    }

    fn offset(&self, db: &Library, id: &str, index: usize) -> Result<Option<usize>> {
        if let Some(ids) = &self.staged {
            return Ok(ids
                .iter()
                .enumerate()
                .filter(|(_, s)| *s == id)
                .min_by_key(|(i, _)| i.abs_diff(index))
                .map(|(i, _)| i));
        }
        db.queued_offset(self.snapshot, id, index)
    }
}

enum Page {
    Around(usize),
    Next,
    Remaining,
}

impl SourceWindow {
    pub const PAGE: usize = 50;

    pub fn saved(source: SourceRef, snapshot: i64) -> Self {
        Self {
            source,
            snapshot,
            staged: None,
            start: 0,
            end: 0,
            last: None,
            next: None,
            has_more: false,
            seed: None,
            first: None,
            ordered_from: None,
            order: OnceLock::new(),
        }
    }

    pub fn staged(source: SourceRef, ids: Arc<[String]>) -> Self {
        Self {
            staged: Some(ids),
            ..Self::saved(source, 0)
        }
    }

    pub fn snapshot(&self) -> i64 {
        self.snapshot
    }

    pub fn staged_ids(&self) -> Option<&Arc<[String]>> {
        self.staged.as_ref()
    }

    fn set_next(&mut self, next: Option<String>) {
        self.has_more = next.is_some();
        self.next = next;
    }

    /// Keep the loaded prefix in draw order, including deleted queue items.
    /// Reserve exact duplicate occurrences before matching legacy entries.
    pub(super) fn reconcile_shuffle(draws: &[Draw], ids: &mut Vec<(usize, String)>) -> usize {
        if draws.is_empty() {
            return 0;
        }
        let positions = source_positions(ids, draws.iter().map(Draw::id));
        let mut used = HashSet::new();
        let mut unmatched = HashMap::<&str, VecDeque<usize>>::new();
        let mut prefix = Vec::with_capacity(draws.len());
        for draw in draws {
            let id = draw.id();
            let rank = match draw {
                Draw::Occurrence(_, n) => positions[id].get(*n).copied(),
                Draw::Legacy(_) => None,
            };
            let rank = rank.filter(|&rank| used.insert(rank));
            if rank.is_none() {
                unmatched.entry(id).or_default().push_back(prefix.len());
            }
            prefix.push((rank.unwrap_or(usize::MAX), id.to_owned()));
        }
        ids.retain(|(rank, id)| {
            if used.contains(rank) {
                return false;
            }
            if let Some(i) = unmatched.get_mut(id.as_str()).and_then(VecDeque::pop_front) {
                prefix[i].0 = *rank;
                return false;
            }
            true
        });
        prefix.append(ids);
        *ids = prefix;
        draws.len()
    }
    fn shuffled_ids(&self, db: &Library, draws: &[Draw], seed: u64) -> Result<&[(usize, String)]> {
        if let Some(ids) = self.order.get() {
            return Ok(ids);
        }
        let mut ids: Vec<_> = self
            .read(db, 0..u32::MAX as usize)?
            .into_iter()
            .enumerate()
            .collect();
        ids.shuffle(&mut StdRng::seed_from_u64(seed));
        if let Some((first, original)) = &self.first
            && let Some(i) = ids
                .iter()
                .position(|(pos, id)| id == first && pos == original)
                .or_else(|| ids.iter().position(|(_, id)| id == first))
        {
            ids.swap(0, i);
        }
        let frozen = Self::reconcile_shuffle(draws, &mut ids);
        if let Some(from) = self.ordered_from
            && let Some(tail) = ids.get_mut(from.max(frozen)..)
        {
            tail.sort_unstable_by_key(|(index, _)| *index);
        }
        Ok(self.order.get_or_init(|| ids.into()))
    }

    fn read_order(&self, db: &Library, draws: &[Draw], range: Range<usize>) -> Result<Vec<String>> {
        let Some(seed) = self.seed else {
            return self.read(db, range);
        };
        let order = self.shuffled_ids(db, draws, seed)?;
        Ok(order
            .get(range.start..range.end.min(order.len()))
            .unwrap_or_default()
            .iter()
            .map(|(_, id)| id.clone())
            .collect())
    }

    fn load(&mut self, db: &Library, draws: &[Draw], page: Page) -> Result<Vec<String>> {
        let (start, end) = match page {
            Page::Around(at) => (at.saturating_sub(BEHIND), at.saturating_add(1 + Self::PAGE)),
            Page::Next => (self.end, self.end.saturating_add(Self::PAGE)),
            Page::Remaining => (self.end, u32::MAX as usize),
        };
        // One lookahead establishes the continuation, without consuming it.
        // Leave the previous window untouched if the read fails.
        let mut ids = self.read_order(db, draws, start..end.saturating_add(1))?;
        let limit = end.saturating_sub(start);
        let next = if ids.len() > limit { ids.pop() } else { None };
        if matches!(page, Page::Around(_)) {
            self.start = start;
            self.last = None;
        }
        self.end = start + ids.len();
        if let Some(last) = ids.last() {
            self.last = Some(last.clone());
        }
        self.set_next(next);
        Ok(ids)
    }
}

/// The number of occurrences still in the source snapshot, outside the UI.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueTail {
    pub snapshot: i64,
    pub count: usize,
}

impl QueueTail {
    pub fn follows(self, before: Self, loaded: usize) -> bool {
        self.snapshot == before.snapshot && self.count.checked_add(loaded) == Some(before.count)
    }
}

/// A Ctrl+A action covers the rest of the paged playback source as well.
/// Keep its loaded prefix so an in-flight page can be included without
/// applying the action to an unrelated order.
#[derive(Clone, Default)]
pub struct QueueRows {
    pub keys: Vec<u64>,
    pub remaining: Option<(Arc<[u64]>, QueueTail)>,
}

impl From<Vec<u64>> for QueueRows {
    fn from(keys: Vec<u64>) -> Self {
        Self {
            keys,
            remaining: None,
        }
    }
}

impl QueueRows {
    pub fn all(upcoming: &Arc<[u64]>, tail: QueueTail) -> Self {
        Self {
            keys: upcoming.to_vec(),
            remaining: (tail.count > 0).then(|| (upcoming.clone(), tail)),
        }
    }

    pub fn len(&self) -> usize {
        self.keys.len() + self.remaining.as_ref().map_or(0, |(_, tail)| tail.count)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Queue {
    /// Resolve a clicked row against the snapshot that will actually play.
    /// A shuffled start pins that exact occurrence to the first draw.
    pub fn start_source(
        &mut self,
        db: &Library,
        mut w: SourceWindow,
        selected: Option<(usize, &str)>,
        seed: Option<u64>,
    ) -> Result<()> {
        let mut at = 0;
        w.seed = seed;
        w.order.take();
        w.first = None;
        w.ordered_from = None;
        if let Some((index, id)) = selected {
            let position = if w
                .read(db, index..index.saturating_add(1))?
                .first()
                .is_some_and(|s| s == id)
            {
                index
            } else {
                w.offset(db, id, index)?
                    .context("This track is no longer available")?
            };
            if seed.is_some() {
                w.first = Some((id.to_owned(), position));
            } else {
                at = position;
            }
        }
        let ids = w.load(db, &[], Page::Around(at))?;
        let local = at - w.start;
        let song = ids.get(local).context("No songs in this view")?;
        ensure!(
            selected.is_none_or(|(_, id)| song == id),
            "Tracks changed. Select the track again"
        );
        // The window has already supplied the playback order.
        self.shuffled = false;
        self.start(ids, Some(local));
        self.shuffled = seed.is_some();
        self.window = Some(w);
        Ok(())
    }

    /// The absolute position in the original list, excluding manual songs.
    pub fn playing_source_row(&self, db: &Library) -> Result<Option<(usize, &str)>> {
        let (Some(w), Some(now)) = (&self.window, &self.current) else {
            return Ok(None);
        };
        if self.custom_order() || self.anchor().map(|anchor| anchor.key) != Some(now.key) {
            return Ok(None);
        }
        let index = self.source_gap().saturating_sub(1);
        let original = match w.seed {
            Some(seed) => w
                .shuffled_ids(db, &self.shuffle_prefix, seed)?
                .get(index)
                .map(|(original, _)| *original)
                .filter(|&i| i != usize::MAX),
            None => Some(index),
        };
        Ok(original.map(|i| (i, now.id.as_str())))
    }

    pub fn tail(&self, db: &Library) -> Result<QueueTail> {
        let Some(w) = &self.window else {
            return Ok(QueueTail::default());
        };
        // Most shuffles have exactly the snapshot length. Avoid building the
        // permutation on launch unless a frozen prefix can contain absent songs.
        let count = if !w.has_more {
            0
        } else if let Some(seed) = w.seed
            && !self.shuffle_prefix.is_empty()
        {
            w.shuffled_ids(db, &self.shuffle_prefix, seed)?
                .len()
                .saturating_sub(w.end)
        } else {
            w.last_entry(db)?
                .map_or(0, |(len, _)| len.saturating_sub(w.end))
        };
        Ok(QueueTail {
            snapshot: w.snapshot,
            count,
        })
    }

    // A scroll may have loaded more of the selected source while an action
    // was in flight. Resolve only that continuation, never a new order.
    fn queue_rows(
        &self,
        db: &Library,
        rows: QueueRows,
    ) -> Result<(Vec<u64>, Option<&SourceWindow>)> {
        let QueueRows {
            mut keys,
            remaining,
        } = rows;
        let Some((prefix, before)) = remaining else {
            return Ok((keys, None));
        };
        let tail = self.tail(db)?;
        let loaded = self.upcoming();
        ensure!(
            loaded.len() >= prefix.len()
                && tail.follows(before, loaded.len() - prefix.len())
                && loaded
                    .iter()
                    .take(prefix.len())
                    .map(|o| o.key)
                    .eq(prefix.iter().copied()),
            "The queue changed. Select the songs again."
        );
        keys.extend(loaded[prefix.len()..].iter().map(|o| o.key));
        Ok((keys, self.window.as_ref().filter(|w| w.has_more)))
    }

    /// Read a range in playback order, independent of manual queue edits.
    pub fn source_ids(&self, db: &Library, range: Range<usize>) -> Result<Vec<String>> {
        let w = self.window.as_ref().context("Missing playback source")?;
        w.read_order(db, &self.shuffle_prefix, range)
    }

    pub fn queued_ids(&self, db: &Library, rows: QueueRows) -> Result<Vec<String>> {
        let (keys, tail) = self.queue_rows(db, rows)?;
        let mut ids = self.selected_ids(&keys);
        if let Some(w) = tail {
            ids.extend(self.source_ids(db, w.end..u32::MAX as usize)?);
        }
        Ok(ids)
    }

    pub fn remove_queue_rows(
        &mut self,
        db: &Library,
        rows: QueueRows,
    ) -> Result<Option<QueueRemoval>> {
        let (keys, tail) = self.queue_rows(db, rows)?;
        let end = if let Some(w) = tail {
            if let Some(seed) = w.seed {
                let order = w.shuffled_ids(db, &self.shuffle_prefix, seed)?;
                order.last().map(|(_, id)| (order.len(), id.clone()))
            } else {
                w.last_entry(db)?
            }
        } else {
            None
        };
        Ok(self.take_queued(&keys, end))
    }

    pub fn move_queue_rows(&mut self, db: &Library, rows: QueueRows, gap: QueueGap) -> Result<()> {
        let (mut keys, tail) = self.queue_rows(db, rows)?;
        if tail.is_some() {
            let old = self.upcoming().len();
            self.append_source(db, Page::Remaining)?;
            keys.extend(self.upcoming()[old..].iter().map(|o| o.key));
        }
        self.move_queued(&keys, gap);
        Ok(())
    }

    fn append_source(&mut self, db: &Library, page: Page) -> Result<()> {
        if let Some(w) = self.window.as_mut().filter(|w| w.has_more) {
            let trim = matches!(page, Page::Next);
            let ids = w.load(db, &self.shuffle_prefix, page)?;
            self.extend(ids);
            if trim {
                self.trim_history(BEHIND);
            }
        }
        Ok(())
    }

    pub fn extend_source(&mut self, db: &Library) -> Result<()> {
        self.append_source(db, Page::Next)
    }

    /// A playlist edit can add/remove unseen tracks while preserving loaded
    /// draws. Prefer the closest duplicate to the last or next known position.
    pub fn replace_source_snapshot(&mut self, db: &Library, snapshot: i64) -> Result<()> {
        let Some(mut w) = self.window.clone() else {
            return Ok(());
        };
        if let Some(seed) = w.seed {
            let order = w.shuffled_ids(db, &self.shuffle_prefix, seed)?;
            self.freeze_shuffle(order);
        }
        w.snapshot = snapshot;
        w.staged = None;
        w.order.take();
        if w.seed.is_none() {
            if let Some(id) = &w.last
                && let Some(i) = w.offset(db, id, w.end.saturating_sub(1))?
            {
                w.end = i + 1;
            } else if let Some(id) = &w.next
                && let Some(i) = w.offset(db, id, w.end)?
            {
                w.end = i;
            }
        }
        self.set_window(w);
        Ok(())
    }

    /// Older saved windows predate snapshots. Keep the saved page even if
    /// the original playlist disappeared before it could acquire a snapshot.
    pub fn restore_source_snapshot(&mut self, snapshot: Option<i64>) {
        if let Some(snapshot) = snapshot
            && let Some(w) = &mut self.window
        {
            w.snapshot = snapshot;
            w.order.take();
        } else {
            self.window = None;
        }
        self.rewrite_items();
    }

    pub fn refresh_source(&mut self, db: &Library, force: bool) -> Result<()> {
        let Some(mut w) = self.window.clone() else {
            return Ok(());
        };
        // Even a previously exhausted playlist may have gained new songs.
        // Old queue windows also need their first unseen ID on restore.
        if (force && matches!(w.source, SourceRef::Playlist(..)))
            || (w.seed.is_none() && w.has_more && w.next.is_none())
        {
            w.set_next(
                w.read_order(db, &self.shuffle_prefix, w.end..w.end.saturating_add(1))?
                    .pop(),
            );
        }
        if self.needs_history() {
            let start = w.start.saturating_sub(BEHIND);
            let history = w.read_order(db, &self.shuffle_prefix, start..w.start)?;
            self.prepend_history(history);
            w.start = start;
        }
        self.window = Some(w);
        Ok(())
    }

    pub fn shuffle_source(&mut self, db: &Library, enabled: bool) -> Result<()> {
        if self.shuffled == enabled {
            return Ok(());
        }
        let Some(mut window) = self.window.clone() else {
            self.shuffle(enabled);
            return Ok(());
        };
        if self.custom_order() {
            // Keep the live list and its keys. If playback began shuffled,
            // restore catalog order for the unseen suffix of that permutation
            // without admitting any already loaded (or deleted) tracks.
            if !enabled
                && window.ordered_from.is_none()
                && let Some(seed) = window.seed
            {
                let order = window.shuffled_ids(db, &self.shuffle_prefix, seed)?;
                self.restore_ranks(&order[..window.end.min(order.len())]);
                window.ordered_from = Some(window.end);
                window.order.take();
                self.window = Some(window);
            }
            self.shuffle(enabled);
            return Ok(());
        }
        let anchor = self.anchor().map(|o| o.id.clone());
        let index = self.source_gap().saturating_sub(1);
        let gap = if enabled {
            window.first = anchor.map(|id| (id, index));
            usize::from(window.first.is_some())
        } else if let Some(id) = anchor {
            // Recover the exact occurrence from the permutation, including after
            // restart. The index in shuffled order has no relation to album order.
            let seed = window.seed.context("Missing shuffle seed")?;
            let original = window
                .shuffled_ids(db, &self.shuffle_prefix, seed)?
                .get(index)
                .filter(|(rank, song)| *rank != usize::MAX && *song == id)
                .map(|(rank, _)| *rank);
            window.first = None;
            match original {
                Some(i) => i + 1,
                None => window.offset(db, &id, index)?.map_or(0, |i| i + 1),
            }
        } else {
            window.first = None;
            0
        };
        window.seed = enabled.then(rand::random);
        window.order.take();
        let ids = window.load(db, &[], Page::Around(gap))?;
        self.replace_order(window, ids, gap);
        self.shuffled = enabled;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookahead_is_consumed_once_and_empty_continuation_keeps_the_anchor() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Library::open(home.path(), None)?;
        let ids: Arc<[_]> = (0..=71).map(|i| i.to_string()).collect();
        let mut w = SourceWindow::staged(SourceRef::Favorites, ids.clone());
        assert_eq!(w.load(&db, &[], Page::Around(20))?, ids[4..71]);
        assert_eq!((w.start, w.end), (4, 71));
        assert_eq!(w.last.as_deref(), Some("70"));
        assert_eq!(w.next.as_deref(), Some("71"));
        assert!(w.has_more);
        assert_eq!(w.load(&db, &[], Page::Next)?, ["71"]);
        assert_eq!(w.end, 72);
        assert!(w.next.is_none() && !w.has_more);
        assert!(w.load(&db, &[], Page::Next)?.is_empty());
        assert_eq!(w.last.as_deref(), Some("71"));
        assert_eq!(w.end, 72);
        assert!(w.load(&db, &[], Page::Around(100))?.is_empty());
        assert!(w.last.is_none());
        Ok(())
    }

    #[test]
    fn restoring_a_shuffle_only_rebuilds_the_permutation_when_needed() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Library::open(home.path(), None)?;
        let ids: Vec<_> = (0..120).map(|i| (i % 10).to_string()).collect();
        let w = SourceWindow::saved(SourceRef::Playlist("p".into()), db.snapshot_ids(&ids)?);
        let mut q = Queue::default();
        q.start_source(&db, w, Some((64, "4")), Some(17))?;
        let order = q.source_ids(&db, 0..120)?;
        assert_eq!(q.playing_source_row(&db)?, Some((64, "4")));
        db.save_queue(&mut q, 0., (70, false))?;
        let mut q = db.load_queue()?;
        assert_eq!(q.tail(&db)?.count, 69);
        assert!(q.window.as_ref().unwrap().order.get().is_none());
        q.extend_source(&db)?;
        assert_eq!(q.source_ids(&db, 0..120)?, order);
        assert_eq!(q.playing_source_row(&db)?, Some((64, "4")));
        let mut updated = ids;
        updated.push("new".into());
        q.replace_source_snapshot(&db, db.snapshot_ids(&updated)?)?;
        q.refresh_source(&db, true)?;
        let amended = q.source_ids(&db, 0..121)?;
        assert_eq!(amended.len(), 121);
        assert_eq!(amended[..101], order[..101]);
        assert!(amended[101..].iter().any(|id| id == "new"));
        Ok(())
    }

    #[test]
    fn a_failed_start_preserves_the_previous_shuffle() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Library::open(home.path(), None)?;
        let mut q = Queue::default();
        let ids: Arc<[_]> = (0..120).map(|i| i.to_string()).collect();
        let w = SourceWindow::staged(SourceRef::Favorites, ids);
        q.start_source(&db, w, None, Some(41))?;
        let before = q.source_ids(&db, 0..120)?;
        let empty = SourceWindow::staged(SourceRef::Favorites, Arc::from([]));
        assert!(q.start_source(&db, empty, None, Some(42)).is_err());
        assert_eq!(q.source_ids(&db, 0..120)?, before);
        q.extend_source(&db)?;
        assert!(q.upcoming().iter().map(|o| &o.id).eq(&before[1..101]));
        Ok(())
    }
}
