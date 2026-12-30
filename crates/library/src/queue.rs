use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Occurrence {
    pub key: u64,
    pub id: String,
    #[serde(default)]
    added: bool,
    // A precise drop in the source is pinned for shuffle but does not
    // belong to the "Next in queue" section or its Clear action.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    inline: bool,
    #[serde(default)]
    rank: usize,
}

/// Both sides of a drop refer to a particular occurrence. Even the gap
/// after the last visible song stays put if a page arrives during a drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum QueueGap {
    Enqueue,
    Next,
    Before(u64),
    After(u64),
}

// A playlist can contain the same ID several times. Store its occurrence
// number within the unshuffled playlist so insertions before it are harmless.
// Older saved queues stored only the ID and consume the first free match.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Draw {
    Occurrence(String, usize),
    Legacy(String),
}
impl Draw {
    fn id(&self) -> &str {
        match self {
            Self::Occurrence(id, _) | Self::Legacy(id) => id,
        }
    }
}

fn source_positions<'a>(
    order: &[(usize, String)],
    needed: impl Iterator<Item = &'a str>,
) -> HashMap<&'a str, Vec<usize>> {
    let mut positions = HashMap::new();
    for id in needed {
        positions.entry(id).or_insert_with(Vec::new);
    }
    for (rank, id) in order {
        if *rank != usize::MAX
            && let Some(matches) = positions.get_mut(id.as_str())
        {
            matches.push(*rank);
        }
    }
    for matches in positions.values_mut() {
        matches.sort_unstable();
    }
    positions
}

#[derive(Default, Serialize, Deserialize)]
pub struct Queue {
    serial: u64,
    pub current: Option<Occurrence>,
    // History and upcoming songs share one order. The cursor points just
    // past the current song, or to the front before playback starts.
    #[serde(skip)]
    items: Vec<Occurrence>,
    // Before the first source change the seed is sufficient. After that,
    // persist the original draws only up to the most recent refresh.
    #[serde(skip)]
    shuffle_prefix: Vec<Draw>,
    #[serde(skip)]
    prefix_changed: bool,
    cursor: usize,
    #[serde(skip)]
    dirty: bool,
    // For a large saved list, a bounded run of consecutive additions can be
    // stored separately in queue_manual. Coordinates refer to the live list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inserted: Option<std::ops::Range<usize>>,
    custom_order: bool,
    pub shuffled: bool,
    pub source_name: String,
    pub window: Option<SourceWindow>,
}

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
    pub snapshot: i64,
    /// A new source selected while a catalog transaction owns the writer.
    /// Keep the exact IDs until the next queue checkpoint can freeze them.
    #[serde(skip)]
    pub staged: Option<std::sync::Arc<[String]>>,
    pub start: usize,
    /// Absolute source offset, independent of edits to the live list.
    #[serde(default)]
    pub end: usize,
    #[serde(default)]
    pub last: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
    pub has_more: bool,
    pub seed: Option<u64>,
    /// When shuffle was disabled after edits, keep the same set of unseen
    /// IDs, but read them in original source order.
    #[serde(default)]
    pub ordered_from: Option<usize>,
    pub first: Option<(String, usize)>,
}

/// One reversible edit. The unmaterialized suffix only needs its continuation,
/// even if the source contains hundreds of thousands of tracks.
pub struct QueueRemoval {
    removed: Vec<(usize, Occurrence)>,
    current: Option<u64>,
    remaining: Vec<u64>,
    shuffled: bool,
    custom_order: bool,
    continuation: Option<SourceWindow>,
    count: usize,
}

impl QueueRemoval {
    pub fn count(&self) -> usize {
        self.count
    }

    /// The first checkpoint after a catalog publication moves the exact
    /// source into SQLite. Release the temporary IDs and follow that snapshot.
    pub fn checkpoint(&mut self, staged: &std::sync::Arc<[String]>, snapshot: i64) {
        if let Some(window) = &mut self.continuation
            && window
                .staged
                .as_ref()
                .is_some_and(|ids| std::sync::Arc::ptr_eq(ids, staged))
        {
            window.staged = None;
            window.snapshot = snapshot;
        }
    }
}

impl SourceWindow {
    pub fn last_entry(&self, db: &crate::Library) -> anyhow::Result<Option<(usize, String)>> {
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

    pub fn read(
        &self,
        db: &crate::Library,
        range: std::ops::Range<usize>,
    ) -> anyhow::Result<Vec<String>> {
        if let Some(ids) = &self.staged {
            return Ok(ids
                .get(range.start..range.end.min(ids.len()))
                .unwrap_or_default()
                .to_vec());
        }
        db.queued_source(self.snapshot, range)
    }

    pub fn offset(
        &self,
        db: &crate::Library,
        id: &str,
        index: usize,
    ) -> anyhow::Result<Option<usize>> {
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

#[derive(Deserialize)]
struct LegacyQueue {
    serial: u64,
    current: Option<Occurrence>,
    #[serde(default)]
    manual: Vec<Occurrence>,
    #[serde(default)]
    consumed: usize,
    source: Vec<Occurrence>,
    order: Vec<usize>,
    cursor: usize,
    shuffled: bool,
    #[serde(default)]
    source_name: String,
    #[serde(default)]
    window: Option<SourceWindow>,
}

impl crate::Library {
    /// Keep a paged, immutable source alongside the saved queue. A new start
    /// must not overwrite the previous source until its cursor is committed.
    pub fn snapshot_favorites(&self) -> anyhow::Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(key) = self.load::<Option<i64>>("favorite_snapshot")? {
            return Ok(key);
        }
        let key = self.next_snapshot()?;
        let n = tx.execute(
            "INSERT INTO queue_source
             SELECT ?,row_number() OVER (ORDER BY starred DESC,id)-1,id
             FROM favorite_order WHERE kind='song'",
            [key],
        )?;
        anyhow::ensure!(n > 0, "No favorite songs");
        self.save("favorite_snapshot", &key)?;
        tx.commit()?;
        Ok(key)
    }

    pub fn snapshot_songs(&self, sort: crate::SongOrder) -> anyhow::Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some((key, order)) =
            self.load::<Option<(i64, crate::SongOrder)>>("songs_snapshot")?
            && order == sort
        {
            return Ok(key);
        }
        let key = self.next_snapshot()?;
        let order = sort.order_by(false);
        let n = tx.execute(
            &format!("INSERT INTO queue_source SELECT ?,row_number() OVER (ORDER BY {order})-1,id FROM songs"),
            [key],
        )?;
        if n > 0 {
            self.save("songs_snapshot", &(key, sort))?;
        }
        tx.commit()?;
        Ok(key)
    }
    /// Store an ordered playlist or a filtered song list as a playback source.
    pub fn snapshot_ids(&self, ids: &[String]) -> anyhow::Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(key) = self.matching_snapshot(ids)? {
            return Ok(key);
        }
        let key = self.next_snapshot()?;
        tx.execute(
            "INSERT INTO queue_source SELECT ?,key,value FROM json_each(?)",
            rusqlite::params![key, serde_json::to_string(ids)?],
        )?;
        tx.commit()?;
        Ok(key)
    }

    // Repeated clicks in a playlist or in favorites often change only the
    // playhead. Reuse the saved source only after checking every occurrence,
    // including the unseen tail. No second in-memory copy or hash is needed.
    fn matching_snapshot(&self, ids: &[String]) -> anyhow::Result<Option<i64>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT snapshot,position,id FROM queue_source
             WHERE snapshot=(SELECT json_extract(value,'$.window.snapshot')
                             FROM state WHERE key='queue_live')
             ORDER BY position",
        )?;
        let mut rows = stmt.query([])?;
        let mut key = None;
        for (i, id) in ids.iter().enumerate() {
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            if row.get::<_, i64>(1)? != i as i64 || row.get_ref(2)?.as_str()? != id {
                return Ok(None);
            }
            if i == 0 {
                key = Some(row.get(0)?);
            }
        }
        Ok(if rows.next()?.is_none() { key } else { None })
    }

    fn next_snapshot(&self) -> anyhow::Result<i64> {
        Ok(self.db.query_row(
            "SELECT max(coalesce((SELECT max(snapshot) FROM queue_source),0),
                        coalesce((SELECT json_extract(value,'$.window.snapshot') FROM state WHERE key='queue_live'),0))+1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn queued_source(
        &self,
        key: i64,
        range: std::ops::Range<usize>,
    ) -> anyhow::Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT id FROM queue_source WHERE snapshot=? AND position>=? AND position<?
             ORDER BY position",
        )?;
        let args = rusqlite::params![key, range.start as i64, range.end as i64];
        Ok(query
            .query_map(args, |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn queued_offset(&self, key: i64, id: &str, index: usize) -> anyhow::Result<Option<usize>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .db
            .query_row(
                "SELECT position FROM queue_source WHERE snapshot=? AND id=? ORDER BY abs(position-?) LIMIT 1",
                rusqlite::params![key, id,index as i64],
                |r| r.get::<_, i64>(0).map(|pos| pos as usize),
            )
            .optional()?)
    }

    pub fn load_queue(&self) -> anyhow::Result<Queue> {
        if let Some(mut queue) = self.load::<Option<Queue>>("queue_live")? {
            queue.items = self.load("queue_items")?;
            if let Some(range) = &queue.inserted {
                let extra: Vec<Occurrence> = self.load("queue_manual")?;
                anyhow::ensure!(
                    !range.is_empty()
                        && range.start <= queue.items.len()
                        && range.len() == extra.len(),
                    "Invalid saved queue additions"
                );
                queue.items.splice(range.start..range.start, extra);
            }
            if queue.window.as_ref().is_some_and(|w| w.seed.is_some()) {
                queue.shuffle_prefix = self.load("queue_shuffle_prefix")?;
            }
            anyhow::ensure!(queue.cursor <= queue.items.len(), "Invalid queue cursor");
            return Ok(queue);
        }
        let Some(mut old) = self.load::<Option<LegacyQueue>>("queue")? else {
            return Ok(Queue::default());
        };
        if old.manual.is_empty() {
            old.manual = self.load("queue_manual")?;
            anyhow::ensure!(old.consumed <= old.manual.len(), "Invalid queue cursor");
            old.manual.drain(..old.consumed);
        }
        let mut items = Vec::new();
        for index in old.order {
            let Some(song) = old.source.get(index) else {
                anyhow::bail!("Invalid queue order")
            };
            items.push(Occurrence {
                rank: index,
                ..song.clone()
            });
        }
        anyhow::ensure!(old.cursor <= items.len(), "Invalid queue cursor");
        if let Some(w) = &mut old.window {
            w.end = w.start + items.len();
            w.last = items.last().map(|o| o.id.clone());
        }
        if let Some(now) = &mut old.current {
            if let Some(item) = items[..old.cursor].last().filter(|o| o.key == now.key) {
                *now = item.clone();
            } else {
                now.added = true;
                items.insert(old.cursor, now.clone());
                old.cursor += 1;
            }
        }
        for item in &mut old.manual {
            item.added = true;
        }
        items.splice(old.cursor..old.cursor, old.manual);
        Ok(Queue {
            serial: old.serial,
            current: old.current,
            items,
            shuffle_prefix: vec![],
            prefix_changed: false,
            cursor: old.cursor,
            dirty: true,
            inserted: None,
            custom_order: false,
            shuffled: old.shuffled,
            source_name: old.source_name,
            window: old.window,
        })
    }

    /// Advancing playback writes only the cursor and continuation. Edits
    /// and page loads commit the list and its cursor in one transaction.
    pub fn save_queue(
        &self,
        queue: &mut Queue,
        position: f64,
        volume: (u8, bool),
    ) -> anyhow::Result<()> {
        self.save_playback(queue, position, volume, None::<&()>)
    }

    /// The listen timer belongs to one queue occurrence. Commit both before
    /// exposing either to the next launch, including after a failed write.
    pub fn save_playback(
        &self,
        queue: &mut Queue,
        position: f64,
        volume: (u8, bool),
        clock: Option<&impl Serialize>,
    ) -> anyhow::Result<()> {
        if let Some(window) = &mut queue.window
            && let Some(ids) = &window.staged
        {
            // As for a normal start, retain the previous snapshot until its
            // replacement and the matching cursor are safely committed.
            window.snapshot = self.snapshot_ids(ids)?;
            window.staged = None;
            queue.rewrite_items();
        }
        let tx = self.db.unchecked_transaction()?;
        if queue.dirty
            && let Some(range) = &queue.inserted
        {
            // The immutable playback source and base order have not changed.
            self.save("queue_manual", &queue.items[range.clone()])?;
        } else if queue.dirty {
            if let Some(key) = queue.window.as_ref().map(|w| w.snapshot) {
                tx.execute(
                    "DELETE FROM queue_source WHERE snapshot<?1 OR snapshot>?1",
                    [key],
                )?;
                tx.execute(
                    "DELETE FROM state WHERE key='favorite_snapshot' AND value<>?",
                    [key.to_string()],
                )?;
                tx.execute(
                    "DELETE FROM state WHERE key='songs_snapshot' AND json_extract(value,'$[0]')<>?",
                    [key],
                )?;
            } else {
                tx.execute("DELETE FROM queue_source", [])?;
                tx.execute(
                    "DELETE FROM state WHERE key IN ('favorite_snapshot','songs_snapshot')",
                    [],
                )?;
            }
            self.save("queue_items", &queue.items)?;
            tx.execute(
                "DELETE FROM state WHERE key IN ('queue','queue_manual')",
                [],
            )?;
        }
        if queue.prefix_changed {
            self.save("queue_shuffle_prefix", &queue.shuffle_prefix)?;
        }
        self.save("queue_live", queue)?;
        self.save("position", &position)?;
        if let Some(clock) = clock {
            self.save("listen_clock", clock)?;
        }
        self.save("volume", &volume)?;
        tx.commit()?;
        queue.dirty = false;
        queue.prefix_changed = false;
        Ok(())
    }

    /// Periodic playhead checkpoints do not rewrite the queue or its source.
    pub fn save_progress(&self, position: f64, clock: &impl Serialize) -> anyhow::Result<()> {
        let tx = self.db.unchecked_transaction()?;
        self.save("position", &position)?;
        self.save("listen_clock", clock)?;
        tx.commit()?;
        Ok(())
    }
}

impl Queue {
    // A structural edit outside the insertion run folds that run back into
    // queue_items at the next successful checkpoint.
    fn rewrite_items(&mut self) {
        self.inserted = None;
        self.dirty = true;
    }

    pub fn upcoming(&self) -> &[Occurrence] {
        &self.items[self.cursor..]
    }

    fn occurrence(&mut self, id: String, added: bool, rank: usize) -> Occurrence {
        self.serial += 1;
        Occurrence {
            key: self.serial,
            id,
            added,
            inline: false,
            rank,
        }
    }
    pub fn selected_ids(&self, keys: &[u64]) -> Vec<String> {
        let mut items = self.current.iter().chain(self.upcoming());
        if keys.is_empty() {
            return Vec::new();
        }
        if let [key] = keys {
            return items
                .find(|o| o.key == *key)
                .map(|o| o.id.clone())
                .into_iter()
                .collect();
        }
        let selected = keys.iter().copied().collect::<HashSet<_>>();
        items
            .filter(|o| selected.contains(&o.key))
            .map(|o| o.id.clone())
            .collect()
    }
    /// Only the leading block of explicit additions plays before the source.
    pub fn manual_len(&self) -> usize {
        self.upcoming()
            .iter()
            .take_while(|o| o.added && !o.inline)
            .count()
    }
    pub fn clear_manual(&mut self) {
        let count = self.manual_len();
        if count > 0 {
            self.items.drain(self.cursor..self.cursor + count);
            self.rewrite_items();
        }
    }

    // The gap after the last manual song and the one before the first
    // source song have the same index, but belong to different sections.
    fn gap(&self, gap: QueueGap) -> Option<(usize, bool)> {
        let upcoming = self.upcoming();
        let manual = self.manual_len();
        match gap {
            QueueGap::Next => Some((self.cursor, true)),
            QueueGap::Enqueue => Some((self.cursor + manual, true)),
            QueueGap::Before(k) | QueueGap::After(k) => {
                let i = upcoming.iter().position(|o| o.key == k)?;
                Some((
                    self.cursor + i + usize::from(matches!(gap, QueueGap::After(_))),
                    i < manual,
                ))
            }
        }
    }
    pub fn insert(&mut self, ids: Vec<String>, gap: QueueGap) {
        let Some((at, manual)) = self.gap(gap) else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        let new: Vec<_> = ids
            .into_iter()
            .map(|id| Occurrence {
                inline: !manual,
                ..self.occurrence(id, true, 0)
            })
            .collect();
        self.custom_order |= !manual;
        // Never accumulate an unbounded edit log. Small and reordered queues
        // keep the single-array format. A later insert can extend either edge.
        const LARGE_QUEUE: usize = 4096;
        const MAX_ADDITIONS: usize = 512;
        self.inserted = match &self.inserted {
            Some(run)
                if run.start <= at && at <= run.end && run.len() + new.len() <= MAX_ADDITIONS =>
            {
                Some(run.start..run.end + new.len())
            }
            None if !self.dirty
                && self.items.len() >= LARGE_QUEUE
                && new.len() <= MAX_ADDITIONS =>
            {
                Some(at..at + new.len())
            }
            _ => None,
        };
        self.items.splice(at..at, new);
        self.dirty = true;
    }
    pub fn remove_queued(&mut self, keys: &[u64]) {
        self.edit(keys, None);
    }

    pub fn take_queued(
        &mut self,
        keys: &[u64],
        source_end: Option<(usize, String)>,
    ) -> Option<QueueRemoval> {
        let custom_order = self.custom_order;
        let mut count = 0;
        let mut continuation = None;
        if let Some((end, last)) = source_end
            && let Some(w) = &mut self.window
            && w.has_more
            && end > w.end
        {
            continuation = Some(w.clone());
            count = end - w.end;
            w.end = end;
            w.last = Some(last);
            w.next = None;
            w.has_more = false;
            self.custom_order = true;
            self.rewrite_items();
        }
        let removed = self.edit(keys, None);
        count += removed.len();
        (count > 0).then(|| QueueRemoval {
            removed,
            remaining: self.upcoming().iter().map(|o| o.key).collect(),
            current: self.current.as_ref().map(|o| o.key),
            shuffled: self.shuffled,
            custom_order,
            continuation,
            count,
        })
    }

    pub fn restore_removed(&mut self, undo: QueueRemoval) -> anyhow::Result<()> {
        // A low-water refresh may have extended the queue after the removal.
        // Never overwrite another source, reorder or playback transition.
        let mut upcoming = self.upcoming().iter();
        anyhow::ensure!(
            self.current.as_ref().map(|o| o.key) == undo.current
                && self.shuffled == undo.shuffled
                && upcoming
                    .by_ref()
                    .take(undo.remaining.len())
                    .map(|o| o.key)
                    .eq(undo.remaining)
                && upcoming.all(|o| !o.added)
                && undo.continuation.as_ref().is_none_or(|old| {
                    self.window.as_ref().is_some_and(|w| {
                        w.snapshot == old.snapshot && w.seed == old.seed && !w.has_more
                    })
                }),
            "The queue changed. Cannot undo this removal."
        );
        if let Some(old) = undo.continuation
            && let Some(w) = &mut self.window
        {
            // A playlist may have gained its permanent server ID meanwhile.
            w.end = old.end;
            w.last = old.last;
            w.next = old.next;
            w.has_more = old.has_more;
        }
        self.custom_order = undo.custom_order;
        let mut rest = self.items.split_off(self.cursor).into_iter();
        for (index, item) in undo.removed {
            self.items
                .extend(rest.by_ref().take(index - (self.items.len() - self.cursor)));
            self.items.push(item);
        }
        self.items.extend(rest);
        self.rewrite_items();
        Ok(())
    }
    pub fn move_queued(&mut self, keys: &[u64], gap: QueueGap) {
        if let Some(at) = self.gap(gap) {
            self.edit(keys, Some(at));
        }
    }
    fn edit(&mut self, keys: &[u64], at: Option<(usize, bool)>) -> Vec<(usize, Occurrence)> {
        let selected = keys.iter().copied().collect::<HashSet<_>>();
        let mut moved = Vec::new();
        let mut removed = Vec::new();
        let mut dest = at.map_or(0, |(index, _)| index);
        let mut i = 0;
        self.items.retain(|o| {
            let index = i;
            i += 1;
            if index < self.cursor || !selected.contains(&o.key) {
                return true;
            }
            self.custom_order |= !o.added || at.is_some_and(|(_, manual)| !manual);
            self.inserted = None;
            self.dirty = true;
            if let Some((gap, manual)) = at {
                dest -= usize::from(index < gap);
                let mut song = o.clone();
                song.added |= manual;
                song.inline = song.added && !manual;
                moved.push(song);
            } else {
                removed.push((index - self.cursor, o.clone()));
            }
            false
        });
        if !moved.is_empty() {
            self.items.splice(dest..dest, moved);
        }
        removed
    }
    pub fn custom_order(&self) -> bool {
        self.custom_order
    }
    pub fn has_frozen_draws(&self) -> bool {
        !self.shuffle_prefix.is_empty()
    }
    pub fn anchor(&self) -> Option<&Occurrence> {
        self.items[..self.cursor].iter().rev().find(|o| !o.added)
    }
    pub fn source_gap(&self) -> usize {
        self.window.as_ref().map_or(0, |w| w.start)
            + self.items[..self.cursor]
                .iter()
                .filter(|o| !o.added)
                .count()
    }
    pub fn set_window(&mut self, window: SourceWindow) {
        self.window = Some(window);
        self.rewrite_items();
    }
    pub fn needs_history(&self) -> bool {
        self.cursor <= 2 && self.window.as_ref().is_some_and(|w| w.start > 0)
    }
    fn reset_shuffle_prefix(&mut self) {
        self.prefix_changed |= !self.shuffle_prefix.is_empty();
        self.shuffle_prefix.clear();
    }
    pub fn freeze_shuffle(&mut self, order: &[(usize, String)]) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        if window.seed.is_some() && self.shuffle_prefix.len() < window.end {
            let loaded = &order[..window.end.min(order.len())];
            let positions = source_positions(order, loaded.iter().map(|(_, id)| id.as_str()));
            self.shuffle_prefix = loaded
                .iter()
                .map(|(rank, id)| {
                    let matches = &positions[id.as_str()];
                    let index = matches.binary_search(rank).unwrap_or(usize::MAX);
                    Draw::Occurrence(id.clone(), index)
                })
                .collect();
            self.prefix_changed = true;
        }
    }

    /// Keep the loaded prefix in draw order, including deleted queue items.
    /// Reserve exact duplicate occurrences before matching legacy entries.
    pub fn reconcile_shuffle(&self, seed: u64, ids: &mut Vec<(usize, String)>) -> usize {
        if self.window.as_ref().and_then(|w| w.seed) != Some(seed) || self.shuffle_prefix.is_empty()
        {
            return 0;
        }
        let positions = source_positions(ids, self.shuffle_prefix.iter().map(Draw::id));
        let mut used = HashSet::new();
        let mut unmatched = HashMap::<&str, VecDeque<usize>>::new();
        let mut prefix = Vec::with_capacity(self.shuffle_prefix.len());
        for draw in &self.shuffle_prefix {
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
        self.shuffle_prefix.len()
    }
    pub fn extend(&mut self, ids: Vec<String>) {
        let start = self.items.len();
        // Preserve the absolute draw number even after trimming history, deleting
        // tracks or inserting manual items. A song ID can occur more than once.
        let first = self
            .window
            .as_ref()
            .filter(|w| w.seed.is_some() && w.ordered_from.is_none())
            .map_or(start, |w| w.end.saturating_sub(ids.len()));
        self.append_page(ids, first);
        if self.custom_order
            && self.shuffled
            && self
                .window
                .as_ref()
                .is_some_and(|w| w.seed.is_none() || w.ordered_from.is_some())
        {
            self.items[start..].shuffle(&mut rand::rng());
        }
    }
    pub fn restore_ranks(&mut self, loaded: &[(usize, String)]) {
        self.rewrite_items();
        for o in &mut self.items[self.cursor..] {
            if !o.added
                && let Some((rank, id)) = loaded.get(o.rank)
                && *id == o.id
            {
                o.rank = *rank;
            }
        }
    }
    fn append_page(&mut self, ids: Vec<String>, first: usize) {
        for (i, id) in ids.into_iter().enumerate() {
            let o = self.occurrence(id, false, first + i);
            self.items.push(o);
        }
        self.rewrite_items();
    }
    /// During ordinary playback the source can supply older history again.
    /// Keep a custom history intact, including inserts and reordered songs.
    pub fn trim_history(&mut self, keep: usize) {
        let Some(window) = &mut self.window else {
            return;
        };
        let trim = self.cursor.saturating_sub(keep + 1);
        if trim > 0 && !self.custom_order && !self.items[..trim].iter().any(|o| o.added) {
            self.items.drain(..trim);
            self.cursor -= trim;
            window.start += trim;
            self.rewrite_items();
        }
    }
    pub fn prepend_history(&mut self, ids: Vec<String>) {
        let first = self
            .window
            .as_ref()
            .map_or(0, |w| w.start.saturating_sub(ids.len()));
        let page: Vec<_> = ids
            .into_iter()
            .enumerate()
            .map(|(i, id)| self.occurrence(id, false, first + i))
            .collect();
        self.cursor += page.len();
        self.items.splice(..0, page);
        self.rewrite_items();
    }
    pub fn start(&mut self, ids: Vec<String>, at: Option<usize>) {
        let additions = self
            .items
            .drain(self.cursor..)
            .filter(|o| o.added && !o.inline)
            .collect::<Vec<_>>();
        self.items.clear();
        self.window = None;
        self.reset_shuffle_prefix();
        self.source_name.clear();
        self.custom_order = false;
        self.append_page(ids, 0);
        self.shuffled |= at.is_none();
        if self.shuffled {
            self.items.shuffle(&mut rand::rng());
            if let Some(index) = at
                && let Some(i) = self.items.iter().position(|o| o.rank == index)
            {
                self.items.swap(0, i);
            }
        }
        self.cursor = if self.shuffled { 0 } else { at.unwrap_or(0) }.min(self.items.len());
        self.current = self.items.get(self.cursor).cloned();
        self.cursor += usize::from(self.current.is_some());
        self.items.splice(self.cursor..self.cursor, additions);
    }

    /// Rebuild an unedited source on shuffle, retaining the playing key
    /// and explicit inserts at their distances from the playhead.
    pub fn replace_order(&mut self, window: SourceWindow, ids: Vec<String>, gap: usize) {
        self.reset_shuffle_prefix();
        let anchor = self.anchor().cloned();
        let added = self
            .items
            .drain(self.cursor..)
            .enumerate()
            .filter(|(_, o)| o.added)
            .collect::<Vec<_>>();
        self.items.clear();
        self.append_page(ids, window.start);
        self.cursor = gap.saturating_sub(window.start).min(self.items.len());
        if let Some(o) = anchor
            && self.cursor > 0
            && self.items[self.cursor - 1].id == o.id
        {
            self.items[self.cursor - 1] = o;
        }
        if let Some(now) = &self.current
            && (now.added
                || self.items[..self.cursor]
                    .last()
                    .is_none_or(|o| o.key != now.key))
        {
            self.items.insert(self.cursor, now.clone());
            self.cursor += 1;
        }
        for (i, o) in added {
            self.items
                .insert((self.cursor + i).min(self.items.len()), o);
        }
        self.window = Some(window);
    }
    /// In a finite list remember the edited order before shuffling. Explicit
    /// additions keep their positions and deleted keys cannot reappear.
    pub fn shuffle(&mut self, enabled: bool) {
        if enabled == self.shuffled {
            return;
        }
        self.shuffled = enabled;
        let reorder = |songs: &mut [Occurrence]| {
            if enabled {
                for (i, o) in songs.iter_mut().enumerate() {
                    o.rank = i;
                }
                songs.shuffle(&mut rand::rng());
            } else {
                songs.sort_by_key(|o| o.rank);
            }
        };
        let start = self.cursor + self.manual_len();
        let slots = &mut self.items[start..];
        if slots.iter().all(|o| !o.added) {
            reorder(slots);
        } else {
            // Move the songs around fixed inserts without cloning their IDs.
            let mut songs = slots
                .iter_mut()
                .filter(|o| !o.added)
                .map(std::mem::take)
                .collect::<Vec<_>>();
            reorder(&mut songs);
            for (slot, song) in slots.iter_mut().filter(|o| !o.added).zip(songs) {
                *slot = song;
            }
        }
        self.rewrite_items();
    }
    pub fn clear(&mut self) {
        *self = Self {
            serial: self.serial,
            dirty: true,
            prefix_changed: true,
            ..Self::default()
        };
    }
    pub fn advance(&mut self) -> bool {
        let Some(o) = self.items.get(self.cursor) else {
            return false;
        };
        self.current = Some(o.clone());
        self.cursor += 1;
        true
    }
    pub fn previous(&mut self) -> bool {
        if self.cursor < 2 {
            return false;
        }
        self.cursor -= 1;
        self.current = Some(self.items[self.cursor - 1].clone());
        true
    }
    pub fn select(&mut self, key: u64) -> bool {
        let Some(i) = self.upcoming().iter().position(|o| o.key == key) else {
            return false;
        };
        self.cursor += i;
        self.advance()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use QueueGap::*;

    fn keys(q: &Queue) -> Vec<u64> {
        q.upcoming().iter().map(|o| o.key).collect()
    }

    #[test]
    fn play_next_precedes_manual_songs_and_undo_preserves_occurrences() -> anyhow::Result<()> {
        let mut q = Queue::default();
        q.start(["now", "a", "b", "a"].map(String::from).to_vec(), Some(0));
        q.insert(vec!["later".into()], Enqueue);
        q.insert(vec!["a".into(), "next".into()], Next);
        let order = keys(&q);
        assert_eq!(
            q.selected_ids(&order),
            ["a", "next", "later", "a", "b", "a"]
        );
        let undo = q
            .take_queued(&[order[5], order[0], order[3]], None)
            .unwrap();
        assert_eq!(undo.count(), 3);
        assert_eq!(q.selected_ids(&keys(&q)), ["next", "later", "b"]);
        q.restore_removed(undo)?;
        assert_eq!(keys(&q), order);
        assert_eq!(q.manual_len(), 3);
        let stale = q.take_queued(&[order[5], order[0]], None).unwrap();
        assert!(q.advance());
        assert!(q.restore_removed(stale).is_err());
        assert_eq!(q.current.unwrap().id, "next");
        Ok(())
    }

    #[test]
    fn undo_cannot_replace_a_new_manual_queue_or_shuffle_mode() {
        let mut q = Queue::default();
        q.insert(vec!["old".into()], Enqueue);
        let old = q.take_queued(&keys(&q), None).unwrap();
        q.insert(vec!["new".into()], Next);
        assert!(q.restore_removed(old).is_err());
        assert_eq!(q.selected_ids(&keys(&q)), ["new"]);
        let old = q.take_queued(&keys(&q), None).unwrap();
        q.shuffle(true);
        assert!(q.restore_removed(old).is_err());
        assert!(q.upcoming().is_empty());
    }

    #[test]
    fn disjoint_queue_edits_use_occurrence_order_and_original_gaps() {
        let mut q = Queue::default();
        q.start(
            ["now", "a", "b", "a", "c", "d"].map(String::from).to_vec(),
            Some(0),
        );
        let [first_a, b, second_a, c, d]: [u64; 5] = keys(&q).try_into().unwrap();
        q.move_queued(&[c, first_a], Before(second_a));
        assert_eq!(keys(&q), [b, first_a, c, second_a, d]);
        q.move_queued(&[first_a, c], After(first_a));
        assert_eq!(keys(&q), [b, first_a, c, second_a, d]);
        q.insert(vec!["z".to_owned()], Before(first_a));
        let z = q.upcoming().iter().find(|row| row.id == "z").unwrap().key;
        q.remove_queued(&[second_a, d]);
        q.move_queued(&[z, first_a], After(c));
        q.insert(vec!["vanished".to_owned()], Before(second_a));
        assert_eq!(keys(&q), [b, c, z, first_a]);
        assert_eq!(q.selected_ids(&[z, first_a, b]), ["b", "z", "a"]);
        assert_eq!(q.current.unwrap().id, "now");
    }

    #[test]
    fn selecting_current_or_consumed_rows_cannot_duplicate_history() {
        let mut q = Queue::default();
        q.start(["a", "b", "c"].map(String::from).to_vec(), Some(0));
        let a = q.current.as_ref().unwrap().key;
        let [b, c]: [u64; 2] = keys(&q).try_into().unwrap();
        assert!(q.selected_ids(&[]).is_empty());
        assert_eq!(q.selected_ids(&[a]), ["a"]);
        assert_eq!(q.selected_ids(&[c]), ["c"]);
        assert!(!q.select(a));
        assert!(!q.previous());
        assert!(q.advance());
        assert!(q.selected_ids(&[a]).is_empty());
        assert!(!q.select(a));
        q.remove_queued(&[a, b]);
        assert!(q.select(c));
        assert!(q.upcoming().is_empty());
        assert!(!q.advance());
        assert!(q.previous());
        assert_eq!(q.current.unwrap().id, "b");
    }

    #[test]
    fn previous_and_next_follow_the_edited_list() {
        let mut q = Queue::default();
        q.start(["a", "b", "c"].map(String::from).to_vec(), Some(0));
        let a = q.current.as_ref().unwrap().key;
        let [b, c]: [u64; 2] = keys(&q).try_into().unwrap();
        q.insert(vec!["x".into(), "x".into(), "y".into()], Enqueue);
        let before = keys(&q);
        assert_eq!(q.selected_ids(&before), ["x", "x", "y", "b", "c"]);
        let [first, second, y]: [u64; 3] = before[..3].try_into().unwrap();
        assert_ne!(first, second);
        assert!(q.select(second));
        assert_eq!(keys(&q), [y, b, c]);
        assert!(q.previous());
        assert_eq!(q.current.as_ref().unwrap().key, first);
        assert!(q.advance());
        assert_eq!(q.current.as_ref().unwrap().key, second);
        q.clear();
        q.insert(vec!["z".into()], Enqueue);
        let [z]: [u64; 1] = keys(&q).try_into().unwrap();
        assert!(z != a && !before.contains(&z));
        assert!(q.current.is_none());
    }

    #[test]
    fn legacy_shuffle_consumes_duplicates_in_the_saved_draw_order() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        db.save(
            "queue_live",
            &serde_json::json!({
                "serial": 0, "cursor": 0, "custom_order": false,
                "shuffled": true, "source_name": "Mix",
                "window": {"source": {"Playlist": "mix"}, "start": 0, "end": 3,
                    "has_more": true, "seed": 42}
            }),
        )?;
        // Versions before occurrence numbers consumed the first free draw
        // in shuffled order, regardless of its original playlist position.
        db.save("queue_shuffle_prefix", &["a", "b", "a"])?;
        let queue = db.load_queue()?;
        let mut draws = [(3, "a"), (0, "a"), (1, "c"), (2, "b"), (4, "a")]
            .map(|(i, id)| (i, id.to_owned()))
            .to_vec();
        assert_eq!(queue.reconcile_shuffle(42, &mut draws), 3);
        assert_eq!(
            draws.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [3, 2, 0, 1, 4]
        );
        Ok(())
    }

    #[test]
    fn snapshot_reuse_checks_duplicate_positions_and_the_entire_unseen_tail() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        let ids = ["a", "b", "a", "c", "a"].map(String::from);
        let key = db.snapshot_ids(&ids)?;
        let mut q = Queue::default();
        q.start(ids[..2].to_vec(), Some(0));
        q.window = Some(SourceWindow {
            source: SourceRef::Playlist("mix".into()),
            snapshot: key,
            staged: None,
            start: 0,
            end: 2,
            last: Some("b".into()),
            next: Some("a".into()),
            has_more: true,
            seed: None,
            ordered_from: None,
            first: None,
        });
        db.save_queue(&mut q, 0., (70, false))?;
        assert_eq!(db.snapshot_ids(&ids)?, key);
        for changed in [
            vec!["a", "b", "a", "a", "c"],
            vec!["a", "b", "a", "c"],
            vec!["a", "b", "a", "c", "a", "a"],
        ] {
            let changed: Vec<_> = changed.into_iter().map(String::from).collect();
            let fresh = db.snapshot_ids(&changed)?;
            assert_ne!(fresh, key);
            assert_eq!(db.queued_source(fresh, 0..10)?, changed);
            assert_eq!(db.snapshot_ids(&ids)?, key);
            assert_eq!(db.queued_source(key, 0..10)?, ids);
        }
        // A missing position must not make a damaged snapshot look shorter.
        db.db.execute(
            "DELETE FROM queue_source WHERE snapshot=? AND position=2",
            [key],
        )?;
        let shorter = ["a", "b", "c", "a"].map(String::from);
        assert_ne!(db.snapshot_ids(&shorter)?, key);
        Ok(())
    }

    #[test]
    fn favorites_reuse_only_the_same_song_order_and_keep_the_saved_queue_until_commit()
    -> anyhow::Result<()> {
        use crate::personal::Media;
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        db.want_star(Media::Song, "a", true)?;
        let capture = |db: &crate::Library| db.snapshot_favorites();
        let first = capture(&db)?;
        db.want_star(Media::Artist, "artist", true)?;
        db.want_star(Media::Album, "album", true)?;
        assert_eq!(capture(&db)?, first);
        db.want_star(Media::Song, "b", true)?;
        let second = capture(&db)?;
        assert_ne!(first, second);
        assert_eq!(db.queued_source(first, 0..10)?, ["a"]);
        assert_eq!(db.queued_source(second, 0..10)?.len(), 2);
        let mut q = Queue::default();
        q.clear();
        db.save_queue(&mut q, 0., (50, false))?;
        assert!(db.queued_source(first, 0..10)?.is_empty());
        assert!(db.queued_source(second, 0..10)?.is_empty());
        assert!(db.load::<Option<i64>>("favorite_snapshot")?.is_none());
        Ok(())
    }

    #[test]
    fn queue_and_listen_progress_roll_back_together_on_failed_writes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        let mut q = Queue::default();
        q.start(vec!["first".into(), "second".into()], Some(0));
        db.save_playback(&mut q, 10., (50, false), Some(&10))?;
        db.db.execute_batch(
            "CREATE TRIGGER reject_clock BEFORE INSERT ON state WHEN NEW.key='listen_clock'
             BEGIN SELECT RAISE(FAIL,'disk error'); END;",
        )?;
        assert!(db.save_progress(20., &20).is_err());
        assert_eq!(db.load::<f64>("position")?, 10.);
        q.advance();
        assert!(db.save_playback(&mut q, 0., (50, false), Some(&0)).is_err());
        assert_eq!(db.load_queue()?.current.unwrap().id, "first");
        assert_eq!(db.load::<i64>("listen_clock")?, 10);
        db.db.execute_batch("DROP TRIGGER reject_clock")?;
        db.save_playback(&mut q, 0., (50, false), Some(&0))?;
        assert_eq!(db.load_queue()?.current.unwrap().id, "second");
        assert_eq!(db.load::<i64>("listen_clock")?, 0);
        Ok(())
    }

    #[test]
    fn cursor_saves_do_not_rewrite_a_long_tail() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        let mut q = Queue::default();
        q.insert((0..400).map(|i| i.to_string()).collect(), Enqueue);
        db.save_queue(&mut q, 0., (50, false))?;
        db.db.execute_batch("CREATE TRIGGER detect_rewrite BEFORE INSERT ON state WHEN NEW.key='queue_items' BEGIN SELECT RAISE(FAIL,'rewritten'); END;")?;
        assert!(q.select(76));
        assert!(q.advance());
        db.save_queue(&mut q, 3.5, (75, true))?;
        db.db.execute_batch("DROP TRIGGER detect_rewrite")?;
        let mut q = db.load_queue()?;
        assert_eq!(q.current.as_ref().unwrap().id, "76");
        assert_eq!(q.upcoming()[0].id, "77");
        assert_eq!(db.load::<f64>("position")?, 3.5);
        q.insert(vec!["new".into()], Before(q.upcoming()[0].key));
        db.save_queue(&mut q, 0., (50, false))?;
        assert_eq!(db.load_queue()?.upcoming()[0].id, "new");
        q.clear();
        db.save_queue(&mut q, 0., (50, false))?;
        assert!(db.load_queue()?.upcoming().is_empty());
        Ok(())
    }

    #[test]
    fn large_queue_merges_bounded_insertions_and_checkpoints_disjoint_edits() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        let mut q = Queue::default();
        q.start((0..5000).map(|i| (i % 43).to_string()).collect(), Some(8));
        db.save_queue(&mut q, 0., (38, true))?;
        let anchor = q.upcoming()[1000].key;
        q.insert(vec!["first".into(), "third".into()], Before(anchor));
        let first = q.upcoming()[1000].key;
        q.insert(vec!["second".into()], After(first));
        q.insert(vec!["before".into()], Before(first));
        q.insert(vec!["last".into()], Before(anchor));
        db.save_queue(&mut q, 0., (38, true))?;
        let loaded = db.load_queue()?;
        assert_eq!(loaded.items, q.items);
        assert_eq!(loaded.inserted.unwrap().len(), 5);
        q.insert(vec!["separate".into()], Enqueue);
        assert!(q.inserted.is_none());
        db.save_queue(&mut q, 0., (38, true))?;
        assert!(
            db.load::<Option<Vec<Occurrence>>>("queue_manual")?
                .is_none()
        );
        q.insert(vec!["x".into(); 512], Enqueue);
        db.save_queue(&mut q, 0., (38, true))?;
        assert_eq!(db.load_queue()?.items, q.items);
        q.insert(vec!["overflow".into()], Enqueue);
        assert!(q.inserted.is_none());
        db.save_queue(&mut q, 0., (38, true))?;
        let mut loaded = db.load_queue()?;
        assert_eq!(loaded.items, q.items);
        loaded.insert(vec!["extra".into()], Enqueue);
        loaded.remove_queued(&[first]);
        loaded.clear_manual();
        db.save_queue(&mut loaded, 0., (38, true))?;
        assert_eq!(db.load_queue()?.items, loaded.items);
        assert!(loaded.inserted.is_none());
        Ok(())
    }

    #[test]
    fn large_queue_additions_survive_restarts_rollbacks_and_structural_edits() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        let mut q = Queue::default();
        q.start((0..5000).map(|i| i.to_string()).collect(), Some(50));
        db.save_queue(&mut q, 0., (50, false))?;
        let saved = q.items.clone();
        db.db.execute_batch("CREATE TRIGGER detect_rewrite BEFORE INSERT ON state WHEN NEW.key='queue_items' BEGIN SELECT RAISE(FAIL,'rewritten'); END;
            CREATE TRIGGER reject_cursor BEFORE INSERT ON state WHEN NEW.key='queue_live' BEGIN SELECT RAISE(FAIL,'rejected'); END;")?;
        q.insert(vec!["same".into(), "same".into()], Enqueue);
        assert!(db.save_queue(&mut q, 0., (50, false)).is_err());
        assert_eq!(db.load_queue()?.items, saved);
        db.db.execute_batch("DROP TRIGGER reject_cursor")?;
        db.save_queue(&mut q, 0., (50, false))?;
        assert!(q.advance());
        q.insert(vec!["more".into()], Enqueue);
        db.save_queue(&mut q, 1., (50, false))?;
        assert!(
            db.db
                .prepare("SELECT 1 FROM referenced_tracks WHERE id='more'")?
                .exists([])?
        );
        db.db.execute_batch("DROP TRIGGER detect_rewrite")?;
        drop(db);
        let db = crate::Library::open(dir.path(), None)?;
        let mut loaded = db.load_queue()?;
        assert_eq!(q.items, loaded.items);
        assert_eq!(q.current, loaded.current);
        assert_eq!(loaded.manual_len(), 2);
        let k = loaded.upcoming()[1].key;
        let dest = loaded.upcoming()[100].key;
        loaded.move_queued(&[k], After(dest));
        db.save_queue(&mut loaded, 1., (50, false))?;
        assert!(
            db.load::<Option<Vec<Occurrence>>>("queue_manual")?
                .is_none()
        );
        assert_eq!(db.load_queue()?.items, loaded.items);
        loaded.insert(vec!["extra".into()], Before(dest));
        db.save_queue(&mut loaded, 1., (50, false))?;
        loaded.shuffle(true);
        db.save_queue(&mut loaded, 1., (50, false))?;
        assert_eq!(db.load_queue()?.items, loaded.items);
        loaded.clear();
        db.save_queue(&mut loaded, 0., (50, false))?;
        assert!(db.load_queue()?.items.is_empty());
        Ok(())
    }

    #[test]
    fn migrate_split_queues_with_consumed_prefix_and_duplicate_ids() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        db.save(
            "queue",
            &serde_json::json!({
                "serial":6,"current":{"key":4,"id":"x"},"manual":[],"consumed":1,
                "source":[{"key":1,"id":"a"},{"key":2,"id":"b"},{"key":3,"id":"a"}],
                "order":[0,1,2],"cursor":1,"shuffled":false,
                "window":{"source":{"Songs":"title"},"start":5,"has_more":true}
            }),
        )?;
        db.save(
            "queue_manual",
            &serde_json::json!([{"key":4,"id":"x"},{"key":5,"id":"x"},{"key":6,"id":"y"}]),
        )?;
        let mut q = db.load_queue()?;
        assert_eq!(keys(&q), [5, 6, 2, 3]);
        assert_eq!(q.window.as_ref().unwrap().end, 8);
        q.move_queued(&[3], Before(6));
        q.remove_queued(&[2]);
        db.save_queue(&mut q, 0., (50, false))?;
        let mut q = db.load_queue()?;
        assert_eq!(keys(&q), [5, 3, 6]);
        assert!(q.previous());
        assert_eq!(q.current.unwrap().id, "a");
        Ok(())
    }

    #[test]
    fn drops_at_the_section_boundary_follow_the_target_row() {
        let mut q = Queue::default();
        q.start(["now", "a", "b"].map(String::from).to_vec(), Some(0));
        let [a, b]: [u64; 2] = keys(&q).try_into().unwrap();
        q.insert(vec!["x".into()], Enqueue);
        let x = q.upcoming()[0].key;
        q.insert(vec!["y".into()], After(x));
        q.insert(vec!["z".into()], Before(a));
        let y = q.upcoming()[1].key;
        let z = q.upcoming()[2].key;
        assert_eq!(q.selected_ids(&keys(&q)), ["x", "y", "z", "a", "b"]);
        assert_eq!(q.manual_len(), 2);
        // Move a song out of the manual section, then into it again.
        q.move_queued(&[y], After(a));
        assert_eq!(q.manual_len(), 1);
        q.move_queued(&[y], Before(x));
        assert_eq!(q.manual_len(), 2);
        q.move_queued(&[x], After(a));
        q.clear_manual();
        assert_eq!(keys(&q), [z, a, x, b]);
        assert_eq!(q.manual_len(), 0);
        q.clear_manual();
        assert_eq!(keys(&q), [z, a, x, b]);
        assert!(q.advance());
        assert_eq!(q.current.as_ref().unwrap().id, "z");
    }

    #[test]
    fn album_edits_survive_shuffle_with_manual_insertions() {
        let mut q = Queue::default();
        q.start(
            ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
            Some(0),
        );
        let [b, c, d, e]: [u64; 4] = keys(&q).try_into().unwrap();
        q.remove_queued(&[c]);
        q.move_queued(&[e], Before(d));
        q.insert(vec!["x".into()], After(b));
        let x = q.upcoming()[1].key;
        assert_eq!(q.upcoming()[1].id, "x");
        q.shuffle(true);
        assert_eq!(keys(&q)[1], x);
        q.shuffle(false);
        assert_eq!(keys(&q), [b, x, e, d]);
    }
}
