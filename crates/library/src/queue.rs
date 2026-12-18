use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Occurrence {
    pub key: u64,
    pub id: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Queue {
    serial: u64,
    pub current: Option<Occurrence>,
    #[serde(default)]
    manual: VecDeque<Occurrence>,
    #[serde(default)]
    consumed: usize,
    #[serde(skip)]
    edited: bool,
    source: Vec<Occurrence>,
    order: Vec<usize>,
    cursor: usize,
    pub shuffled: bool,
    #[serde(default)]
    pub source_name: String,
    #[serde(default)]
    pub window: Option<SourceWindow>,
}
/// The library order, or the ID of the playlist, backing the loaded source.
/// Old saved queues contain their entire source and have no window.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SourceRef {
    Songs(String),
    Playlist(String),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceWindow {
    pub source: SourceRef,
    pub start: usize,
    pub has_more: bool,
    pub seed: Option<u64>,
    /// Pinned song and its original index, to disambiguate playlist duplicates.
    pub first: Option<(String, usize)>,
}

impl crate::Library {
    pub fn load_queue(&self) -> anyhow::Result<Queue> {
        let mut queue: Queue = self.load("queue")?;
        if !queue.manual.is_empty() {
            // Previous native versions embedded pending occurrences in the
            // queue. Split them out atomically on the next save.
            queue.edited = true;
        } else {
            queue.manual = self.load("queue_manual")?;
            anyhow::ensure!(queue.consumed <= queue.manual.len(), "Invalid queue cursor");
            queue.manual.drain(..queue.consumed);
        }
        Ok(queue)
    }

    /// Moving to another track only changes the small source window and
    /// cursor. Rewrite pending IDs on edits, or to compact a consumed prefix.
    pub fn save_queue(
        &self,
        queue: &mut Queue,
        position: f64,
        volume: (u8, bool),
    ) -> anyhow::Result<()> {
        let tx = self.db.unchecked_transaction()?;
        if queue.edited || (queue.consumed > 0 && queue.consumed >= queue.manual.len()) {
            self.save("queue_manual", &queue.manual)?;
            queue.edited = true;
            queue.consumed = 0;
        }
        let manual = std::mem::take(&mut queue.manual);
        let saved = self.save("queue", queue);
        queue.manual = manual;
        saved?;
        self.save("position", &position)?;
        self.save("volume", &volume)?;
        tx.commit()?;
        queue.edited = false;
        Ok(())
    }
}

impl Queue {
    pub fn manual(&self) -> &VecDeque<Occurrence> {
        &self.manual
    }
    fn occurrence(&mut self, id: String) -> Occurrence {
        self.serial += 1;
        Occurrence {
            key: self.serial,
            id,
        }
    }
    pub fn selected_ids(&self, keys: &[u64]) -> Vec<String> {
        let selected = keys.iter().copied().collect::<HashSet<_>>();
        self.current
            .iter()
            .chain(&self.manual)
            .chain(self.upcoming())
            .filter(|item| selected.contains(&item.key))
            .map(|item| item.id.clone())
            .collect()
    }
    pub fn enqueue(&mut self, ids: Vec<String>) {
        self.insert_before(ids, None);
    }
    /// A vanished anchor makes a stale drop a no-op, not an accidental append.
    pub fn insert_before(&mut self, ids: Vec<String>, before: Option<u64>) {
        let at = if let Some(key) = before {
            let Some(i) = self.manual.iter().position(|o| o.key == key) else {
                return;
            };
            i
        } else {
            self.manual.len()
        };
        self.edited = true;
        let tail = self.manual.split_off(at);
        for id in ids {
            let item = self.occurrence(id);
            self.manual.push_back(item);
        }
        self.manual.extend(tail);
    }
    pub fn remove_queued(&mut self, keys: &[u64]) {
        let selected = keys.iter().copied().collect::<HashSet<_>>();
        self.edited = true;
        self.manual.retain(|i| !selected.contains(&i.key))
    }
    pub fn move_queued(&mut self, keys: &[u64], before: Option<u64>) {
        let selected = keys.iter().copied().collect::<HashSet<_>>();
        // Count unselected occurrences to the original gap. The anchor
        // itself may be part of the selection.
        let at = if let Some(key) = before {
            let Some(gap) = self.manual.iter().position(|o| o.key == key) else {
                return;
            };
            self.manual
                .iter()
                .take(gap)
                .filter(|o| !selected.contains(&o.key))
                .count()
        } else {
            self.manual.len()
        };
        let (moving, mut rest): (VecDeque<_>, VecDeque<_>) = self
            .manual
            .drain(..)
            .partition(|o| selected.contains(&o.key));
        let tail = rest.split_off(at.min(rest.len()));
        rest.extend(moving);
        rest.extend(tail);
        self.manual = rest;
        self.edited = true;
    }
    /// The absolute gap after the last source track. Manual tracks don't
    /// advance it, even when they have the same song ID as a source track.
    pub fn source_gap(&self) -> usize {
        self.window.as_ref().map_or(0, |w| w.start) + self.cursor
    }
    pub fn anchor(&self) -> Option<&Occurrence> {
        let i = self.cursor.checked_sub(1)?;
        self.source.get(self.order[i])
    }
    pub fn needs_window(&self) -> bool {
        self.window.as_ref().is_some_and(|w| {
            (w.start > 0 && self.cursor <= 2) || (w.has_more && self.order.len() - self.cursor < 32)
        })
    }
    /// Replace the buffered tracks but retain occurrence keys in the overlap,
    /// so the prefetched track and any in-flight clicks remain valid.
    pub fn replace_window(&mut self, window: SourceWindow, ids: Vec<String>, gap: usize) {
        let left = self.window.as_ref().map_or(0, |w| w.start);
        let mut old = std::mem::take(&mut self.source)
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();
        // Keep the playing occurrence attached when it moved because of
        // shuffle or an edit before it, even among duplicate song IDs.
        let mut anchor = self
            .cursor
            .checked_sub(1)
            .and_then(|i| old.get_mut(i))
            .and_then(|slot| {
                let position = gap.checked_sub(window.start + 1)?;
                (slot.as_ref()?.id == *ids.get(position)?).then(|| slot.take().unwrap())
            });
        self.source = ids
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                if window.start + i + 1 == gap
                    && let Some(o) = anchor.take()
                {
                    return o;
                }
                if let Some(j) = (window.start + i).checked_sub(left)
                    && let Some(slot) = old.get_mut(j)
                    && slot.as_ref().is_some_and(|o| o.id == id)
                {
                    return slot.take().unwrap();
                }
                self.occurrence(id)
            })
            .collect();
        self.order = (0..self.source.len()).collect();
        self.cursor = gap.saturating_sub(window.start).min(self.source.len());
        self.window = Some(window);
    }
    pub fn upcoming(&self) -> impl Iterator<Item = &Occurrence> {
        self.order
            .iter()
            .skip(self.cursor)
            .map(|&i| &self.source[i])
    }
    pub fn start(&mut self, ids: Vec<String>, at: Option<usize>) {
        self.source_name.clear();
        self.window = None;
        self.source = ids.into_iter().map(|id| self.occurrence(id)).collect();
        self.order = (0..self.source.len()).collect();
        self.cursor = at.unwrap_or(0);
        if at.is_none() || self.shuffled {
            self.shuffled = true;
            self.order.shuffle(&mut rand::rng());
            if let Some(index) = at
                && let Some(i) = self.order.iter().position(|&x| x == index)
            {
                self.order.swap(i, 0)
            }
            self.cursor = 0;
        }
        let current = self.upcoming().next().cloned();
        self.current = current;
        if self.current.is_some() {
            self.cursor += 1;
        }
    }
    pub fn shuffle(&mut self, enabled: bool) {
        if enabled == self.shuffled {
            return;
        }
        self.shuffled = enabled;
        if enabled {
            let first = self.cursor.checked_sub(1).map(|i| self.order[i]);
            self.order.shuffle(&mut rand::rng());
            if let Some(index) = first {
                let position = self.order.iter().position(|&i| i == index).unwrap();
                self.order.swap(0, position);
                self.cursor = 1;
            }
        } else {
            self.cursor = self.cursor.checked_sub(1).map_or(0, |n| self.order[n] + 1);
            self.order = (0..self.source.len()).collect();
        }
    }
    pub fn clear(&mut self) {
        // Don't reuse keys from before a clear while the UI still holds them.
        *self = Self {
            serial: self.serial,
            edited: true,
            ..Self::default()
        };
    }
    pub fn advance(&mut self) -> bool {
        if let Some(manual) = self.manual.pop_front() {
            self.consumed += 1;
            self.current = Some(manual);
        } else if let Some(&index) = self.order.get(self.cursor) {
            self.current = Some(self.source[index].clone());
            self.cursor += 1;
        } else {
            return false;
        }
        true
    }
    /// A manual track steps back into the source it interrupted. Consumed
    /// queue items are never reinserted into the user queue.
    pub fn previous(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        if self.current.as_ref() == self.anchor() {
            if self.cursor == 1 {
                return false;
            }
            self.cursor -= 1;
        }
        self.current = self.anchor().cloned();
        true
    }
    /// Only pending occurrences are selectable. Clicking the current row or
    /// receiving a stale click after playback advanced must not duplicate it.
    pub fn select(&mut self, key: u64) -> bool {
        if self.current.as_ref().is_some_and(|item| item.key == key) {
            return false;
        }
        let next = if let Some(i) = self.manual.iter().position(|i| i.key == key) {
            self.consumed += i + 1;
            self.manual.drain(..i);
            self.manual.pop_front().unwrap()
        } else if let Some(offset) = self.order[self.cursor..]
            .iter()
            .position(|&i| self.source[i].key == key)
        {
            self.edited = true;
            self.manual.clear();
            let i = self.cursor + offset;
            self.cursor = i + 1;
            self.source[self.order[i]].clone()
        } else {
            return false;
        };
        self.current = Some(next);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disjoint_queue_edits_use_occurrence_order_and_original_gaps() {
        let mut q = Queue::default();
        q.enqueue(["a", "b", "a", "c", "d"].map(String::from).to_vec());
        let keys = |q: &Queue| q.manual.iter().map(|o| o.key).collect::<Vec<_>>();
        q.move_queued(&[4, 1], Some(3));
        assert_eq!(keys(&q), [2, 1, 4, 3, 5]);
        q.move_queued(&[1, 4], Some(4));
        assert_eq!(keys(&q), [2, 1, 4, 3, 5]);
        q.insert_before(vec!["z".to_owned()], Some(1));
        q.remove_queued(&[3, 5]);
        q.move_queued(&[6, 1], None);
        q.insert_before(vec!["vanished".to_owned()], Some(3));
        assert_eq!(keys(&q), [2, 4, 6, 1]);
        assert_eq!(q.selected_ids(&[6, 1, 2]), ["b", "z", "a"]);
    }
    #[test]
    fn selecting_current_or_consumed_rows_cannot_duplicate_history() {
        let mut queue = Queue::default();
        queue.start(vec!["A".into(), "B".into(), "C".into()], Some(0));
        let a = queue.current.as_ref().unwrap().key;
        assert!(!queue.select(a));
        queue.previous();
        queue.advance();
        assert_eq!(queue.current.as_ref().unwrap().id, "B");
        assert!(!queue.select(a));
        let c = queue.upcoming().next().unwrap().key;
        assert!(queue.select(c));
        assert_eq!(queue.current.as_ref().unwrap().id, "C");
        assert!(queue.upcoming().next().is_none());
    }
    #[test]
    fn skipping_consumes_exact_prefix_and_previous_returns_to_source() {
        let mut q = Queue::default();
        q.start(["a", "b", "c"].map(String::from).to_vec(), Some(0));
        q.enqueue(["x", "x", "y"].map(String::from).to_vec());
        let keys = q.manual.iter().map(|o| o.key).collect::<Vec<_>>();
        let current = q.current.as_ref().unwrap().key;
        let next = q.upcoming().next().unwrap().key;
        assert_eq!(
            q.selected_ids(&[next, keys[2], current, keys[0]]),
            ["a", "x", "y", "b"]
        );
        assert!(q.select(keys[1]));
        assert_eq!(q.current.as_ref().unwrap().key, keys[1]);
        assert_eq!(q.manual.len(), 1);
        assert!(q.previous());
        assert_eq!(q.current.as_ref().unwrap().id, "a");
        assert_eq!(q.manual[0].key, keys[2]);
        let key = q.upcoming().last().unwrap().key;
        assert!(q.select(key));
        assert!(q.manual.is_empty());
        assert!(!q.advance());
        assert_eq!(q.current.as_ref().unwrap().id, "c");
        assert!(q.previous());
        assert_eq!(q.current.as_ref().unwrap().id, "b");
        q.clear();
        q.enqueue(vec!["z".to_owned()]);
        assert!(q.manual[0].key > keys[2]);
        assert!(q.current.is_none());
        assert!(q.upcoming().next().is_none());
    }
    #[test]
    fn cursor_saves_do_not_rewrite_a_long_manual_tail() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::Library::open(dir.path(), None)?;
        let mut q = Queue::default();
        q.enqueue((0..400).map(|i| i.to_string()).collect());
        db.save("queue", &q)?; // old native profile
        let mut q = db.load_queue()?;
        db.save_queue(&mut q, 0., (50, false))?;
        let selected = q.manual[75].key;
        assert!(q.select(selected));
        assert!(q.advance());
        db.save_queue(&mut q, 3.5, (75, true))?;
        assert_eq!(db.load::<Vec<Occurrence>>("queue_manual")?.len(), 400);
        let mut q = db.load_queue()?;
        assert_eq!(q.current.as_ref().unwrap().id, "76");
        assert_eq!(q.manual[0].id, "77");
        assert_eq!(db.load::<f64>("position")?, 3.5);
        q.insert_before(vec!["new".into()], Some(q.manual[0].key));
        db.save_queue(&mut q, 0., (50, false))?;
        assert_eq!(db.load_queue()?.manual[0].id, "new");
        q.clear();
        db.save_queue(&mut q, 0., (50, false))?;
        assert!(db.load_queue()?.manual.is_empty());
        Ok(())
    }
    #[test]
    fn manual_duplicates_and_source_survive_restart() {
        let mut q = Queue::default();
        q.start(vec!["1".into(), "2".into(), "3".into()], Some(0));
        q.enqueue(vec!["x".into(), "x".into()]);
        let (a, b) = (q.manual[0].key, q.manual[1].key);
        q.move_queued(&[b], Some(a));
        assert_eq!(q.manual[0].key, b);
        q.move_queued(&[b], None);
        assert_eq!(q.manual[1].key, b);
        q.move_queued(&[b], Some(u64::MAX));
        assert_eq!(q.manual[1].key, b);
        q.remove_queued(&[a]);
        q.shuffle(true);
        let mut restored: Queue = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        restored.advance();
        assert_eq!(restored.current.as_ref().unwrap().key, b);
        restored.shuffle(false);
        restored.advance();
        assert_eq!(restored.current.as_ref().unwrap().id, "2");
        restored.previous();
        assert_eq!(restored.current.as_ref().unwrap().id, "1");
        assert!(restored.manual.is_empty());
    }
}
