//! Page song and playlist playback independently of the visible view. A
//! shuffled source keeps a transient permutation of IDs, never full records.
//! All paged sources keep a stable copy of their original order in SQLite.
use super::*;
use crate::QUEUE_LOW_WATER;
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};

const BEHIND: usize = 16;
const AHEAD: usize = 50;

impl State {
    fn snapshot(&mut self, source: &SourceRef) -> Result<i64> {
        match source {
            SourceRef::Songs(order) => self.db.snapshot_songs(*order),
            SourceRef::Favorites => self.db.snapshot_favorites(),
            SourceRef::Playlist(id) => {
                let ids = self.playlist_ids(id, std::iter::once(0..usize::MAX).collect())?;
                self.db.snapshot_ids(&ids)
            }
        }
    }

    fn shuffled_ids(&mut self, window: &SourceWindow, seed: u64) -> Result<&[(usize, String)]> {
        if self.shuffled_source.is_none() {
            let mut ids: Vec<_> = window
                .read(&self.db, 0..u32::MAX as usize)?
                .into_iter()
                .enumerate()
                .collect();
            ids.shuffle(&mut StdRng::seed_from_u64(seed));
            if let Some((first, original)) = &window.first
                && let Some(i) = ids
                    .iter()
                    .position(|(pos, id)| id == first && pos == original)
                    .or_else(|| ids.iter().position(|(_, id)| id == first))
            {
                ids.swap(0, i);
            }
            let frozen = self.queue.reconcile_shuffle(seed, &mut ids);
            if let Some(from) = window.ordered_from
                && let Some(tail) = ids.get_mut(from.max(frozen)..)
            {
                tail.sort_unstable_by_key(|(index, _)| *index);
            }
            self.shuffled_source = Some(ids);
        }
        Ok(self.shuffled_source.as_deref().unwrap())
    }

    fn window_ids(&mut self, window: &mut SourceWindow, gap: usize) -> Result<Vec<String>> {
        window.start = gap.saturating_sub(BEHIND);
        let end = gap + 1 + AHEAD;
        let range = window.start..end + 1;
        let mut ids = self.read_range(window, range)?;
        let limit = end - window.start;
        window.next = ids.get(limit).cloned();
        window.has_more = window.next.is_some();
        ids.truncate(limit);
        window.end = window.start + ids.len();
        window.last = ids.last().cloned();
        Ok(ids)
    }

    pub(super) fn start_source(&mut self, view: View, from: PlayFrom) -> Result<()> {
        let (index, expected, shuffle) = match &from {
            PlayFrom::First => (Some(0), None, false),
            PlayFrom::Shuffle => (None, None, true),
            PlayFrom::Row { index, id } => (Some(*index), Some(id.as_str()), self.queue.shuffled),
        };
        let (source, index) = match &view {
            View::Songs(SongList::All(sort)) => (SourceRef::Songs(*sort), index),
            View::Songs(_) => (SourceRef::Favorites, index),
            View::Playlist { id, .. } => {
                // The header starts at the first playable entry in the snapshot.
                // A row activation, including row 0, must honor the clicked ID.
                let at = match from {
                    PlayFrom::Row { index, .. } => Some(self.playlist_start(id, index)?),
                    _ => index,
                };
                (SourceRef::Playlist(id.clone()), at)
            }
            _ => {
                let ids = match &view {
                    View::Album { id, .. } => self.db.album_song_ids(id)?,
                    View::Artist { id, .. } | View::Discography { id, .. } => {
                        self.db.artist_song_ids(id)?
                    }
                    _ => bail!("No playback source for this view"),
                };
                let index = match expected {
                    Some(id) => Some(
                        ids.iter()
                            .position(|k| k == id)
                            .context("This track is no longer available")?,
                    ),
                    None => index,
                };
                ensure!(
                    !ids.is_empty() && index.is_none_or(|i| i < ids.len()),
                    "No songs in this view"
                );
                self.shuffled_source = None;
                self.queue.shuffled = shuffle;
                self.queue.start(ids, index);
                self.queue.source_name = view.name().to_owned();
                return Ok(());
            }
        };
        // A catalog publish can hold SQLite's single writer for seconds.
        // Read the selected order from the last committed version and play
        // immediately. Only the durable checkpoint needs to wait.
        let (snapshot, staged) = match &source {
            SourceRef::Favorites => {
                let (_, order) = view
                    .favorite_order(self.prefs.album_order)
                    .context("Missing favorite order")?;
                let index = self.personal.filtered(&self.db, order)?;
                if self.deferred.is_some() {
                    (0, Some(Arc::from(index.ids())))
                } else {
                    (self.db.snapshot_ids(index.ids())?, None)
                }
            }
            SourceRef::Songs(order) if self.deferred.is_some() => {
                let ids = self
                    .db
                    .song_ids(*order, std::iter::once(0..u32::MAX).collect())?;
                (0, Some(ids.into()))
            }
            SourceRef::Playlist(id) if self.deferred.is_some() => {
                let ids = self.playlist_ids(id, std::iter::once(0..usize::MAX).collect())?;
                (0, Some(ids.into()))
            }
            _ => (self.snapshot(&source)?, None),
        };
        let mut window = SourceWindow {
            source,
            snapshot,
            staged,
            start: 0,
            end: 0,
            last: None,
            next: None,
            has_more: false,
            seed: shuffle.then(rand::random),
            first: None,
            ordered_from: None,
        };
        let index = if let (Some(id), Some(i)) = (expected, index) {
            if window
                .read(&self.db, i..i + 1)?
                .first()
                .is_some_and(|s| s == id)
            {
                Some(i)
            } else {
                Some(
                    window
                        .offset(&self.db, id, i)?
                        .context("This track is no longer available")?,
                )
            }
        } else {
            index
        };
        window.first = if shuffle && let Some(i) = index {
            let id = window
                .read(&self.db, i..i + 1)?
                .pop()
                .context("No songs in this view")?;
            Some((id, i))
        } else {
            None
        };
        let at = if shuffle {
            0
        } else {
            index.unwrap_or_default()
        };
        self.shuffled_source = None;
        let ids = self.window_ids(&mut window, at)?;
        let local = at - window.start;
        if local >= ids.len() {
            self.shuffled_source = None;
            bail!("No songs in this view");
        }
        if expected.is_some_and(|id| ids[local] != id) {
            self.shuffled_source = None;
            bail!("Tracks changed. Select the track again");
        }
        self.queue.shuffled = false;
        self.queue.start(ids, Some(local));
        self.queue.shuffled = shuffle;
        self.queue.window = Some(window);
        self.queue.source_name = view.name().to_owned();
        Ok(())
    }

    // Prefer the closest duplicate to the previous position when a playlist
    // changes. Manual playback must never move the source cursor.
    fn anchor_index(
        &mut self,
        window: &SourceWindow,
        index: usize,
        id: &str,
    ) -> Result<Option<usize>> {
        window.offset(&self.db, id, index)
    }
    fn read_range(&mut self, w: &SourceWindow, range: Range<usize>) -> Result<Vec<String>> {
        if let Some(seed) = w.seed {
            Ok(self
                .shuffled_ids(w, seed)?
                .iter()
                .skip(range.start)
                .take(range.len())
                .map(|(_, id)| id.clone())
                .collect())
        } else {
            w.read(&self.db, range)
        }
    }

    // The source gap counts playable tracks, while a playlist also displays
    // missing entries. Only use the gap while the queue follows its source.
    pub(super) fn playing_playlist_row(&mut self) -> Result<Option<(String, usize)>> {
        let Some(window) = &self.queue.window else {
            return Ok(None);
        };
        let SourceRef::Playlist(id) = &window.source else {
            return Ok(None);
        };
        let Some(now) = &self.queue.current else {
            return Ok(None);
        };
        if self.queue.custom_order()
            || self.queue.anchor().map(|anchor| anchor.key) != Some(now.key)
        {
            return Ok(None);
        }
        let id = id.clone();
        let song = now.id.clone();
        let mut index = self.queue.source_gap().saturating_sub(1);
        if let Some(seed) = window.seed {
            let window = window.clone();
            let Some((original, _)) = self.shuffled_ids(&window, seed)?.get(index) else {
                return Ok(None);
            };
            index = *original;
        }
        let Some((playlist, layout)) = self.playlist_layout(&id)? else {
            return Ok(None);
        };
        Ok(layout
            .positions
            .get(index)
            .copied()
            .filter(|&i| playlist.songs[i] == song)
            .map(|i| (id, i)))
    }

    pub(super) fn queue_tail(&mut self) -> Result<QueueTail> {
        let Some(w) = self.queue.window.as_ref() else {
            return Ok(QueueTail::default());
        };
        let snapshot = w.snapshot;
        let start = w.end;
        // A shuffle normally has the same length as the snapshot. Don't
        // rebuild its permutation on launch just to display a count. Only a
        // reconciled playlist can also contain draws absent from the snapshot.
        let count = if !w.has_more {
            0
        } else if let Some(seed) = w.seed
            && self.queue.has_frozen_draws()
        {
            self.shuffled_ids(&w.clone(), seed)?
                .len()
                .saturating_sub(start)
        } else {
            w.last_entry(&self.db)?
                .map_or(0, |(len, _)| len.saturating_sub(start))
        };
        Ok(QueueTail { snapshot, count })
    }

    // A scroll may have loaded more of the selected source while an action
    // was in flight. Resolve only that continuation, never a new order.
    fn queue_rows(&mut self, rows: QueueRows) -> Result<(Vec<u64>, Option<SourceWindow>)> {
        let QueueRows {
            mut keys,
            remaining,
        } = rows;
        let Some((prefix, before)) = remaining else {
            return Ok((keys, None));
        };
        let tail = self.queue_tail()?;
        let loaded = self.queue.upcoming();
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
        Ok((keys, self.queue.window.clone().filter(|w| w.has_more)))
    }

    pub(super) fn queued_ids(&mut self, rows: QueueRows) -> Result<Vec<String>> {
        let (keys, tail) = self.queue_rows(rows)?;
        let mut ids = self.queue.selected_ids(&keys);
        if let Some(w) = tail {
            ids.extend(self.read_range(&w, w.end..u32::MAX as usize)?);
        }
        Ok(ids)
    }

    pub(super) fn remove_queue_rows(&mut self, rows: QueueRows) -> Result<()> {
        let (keys, tail) = self.queue_rows(rows)?;
        let end = if let Some(w) = tail {
            if let Some(seed) = w.seed {
                let order = self.shuffled_ids(&w, seed)?;
                order.last().map(|(_, id)| (order.len(), id.clone()))
            } else {
                w.last_entry(&self.db)?
            }
        } else {
            None
        };
        if let Some(removed) = self.queue.take_queued(&keys, end) {
            self.remember_removal(undo::Removal::Queue(removed));
        }
        Ok(())
    }

    pub(super) fn move_queue_rows(&mut self, rows: QueueRows, gap: QueueGap) -> Result<()> {
        let (mut keys, tail) = self.queue_rows(rows)?;
        if let Some(mut w) = tail {
            let old = self.queue.upcoming().len();
            let ids = self.read_range(&w, w.end..u32::MAX as usize)?;
            w.end += ids.len();
            w.last = ids.last().cloned();
            w.next = None;
            w.has_more = false;
            self.queue.set_window(w);
            self.queue.extend(ids);
            keys.extend(self.queue.upcoming()[old..].iter().map(|o| o.key));
        }
        self.queue.move_queued(&keys, gap);
        Ok(())
    }

    pub(super) fn extend_queue(&mut self) -> Result<()> {
        let Some(mut w) = self.queue.window.clone().filter(|w| w.has_more) else {
            return Ok(());
        };
        let mut ids = self.read_range(&w, w.end..w.end + AHEAD + 1)?;
        w.next = ids.get(AHEAD).cloned();
        w.has_more = w.next.is_some();
        ids.truncate(AHEAD);
        w.end += ids.len();
        if let Some(last) = ids.last() {
            w.last = Some(last.clone());
        }
        self.queue.window = Some(w);
        self.queue.extend(ids);
        self.queue.trim_history(BEHIND);
        Ok(())
    }

    // Catalog scans never move the cursor in a saved playlist. An actual
    // playlist edit can add/remove unseen tracks while preserving loaded draws.
    pub(super) fn refresh_playlist_source(&mut self) -> Result<()> {
        let Some(mut w) = self.queue.window.clone() else {
            return Ok(());
        };
        let SourceRef::Playlist(id) = &w.source else {
            return Ok(());
        };
        let Some(p) = self.playlists.iter().find(|p| &p.id == id) else {
            return Ok(());
        };
        self.queue.source_name = p.name.clone();
        if let Some(seed) = w.seed {
            self.shuffled_ids(&w, seed)?;
            if let Some(order) = self.shuffled_source.take() {
                self.queue.freeze_shuffle(&order);
            }
        }
        w.snapshot = self.snapshot(&w.source)?;
        w.staged = None;
        if w.seed.is_none() {
            if let Some(id) = &w.last
                && let Some(i) = self.anchor_index(&w, w.end.saturating_sub(1), id)?
            {
                w.end = i + 1;
            } else if let Some(id) = &w.next
                && let Some(i) = self.anchor_index(&w, w.end, id)?
            {
                w.end = i;
            }
        }
        self.queue.set_window(w);
        self.refresh_source(true)
    }

    pub(super) fn refresh_source(&mut self, force: bool) -> Result<()> {
        let Some(mut w) = self.queue.window.clone() else {
            return Ok(());
        };
        if w.snapshot == 0 && w.staged.is_none() {
            if let SourceRef::Playlist(id) = &w.source
                && !self.playlists.iter().any(|p| &p.id == id)
            {
                // Preserve the saved page even if the playlist disappeared.
                self.queue.window = None;
                return Ok(());
            }
            w.snapshot = self.snapshot(&w.source)?;
            self.queue.set_window(w.clone());
        }
        if force
            && let SourceRef::Playlist(id) = &w.source
            && let Some(p) = self.playlists.iter().find(|p| &p.id == id)
        {
            self.queue.source_name = p.name.clone();
        }
        // Even a previously exhausted source may have gained new songs.
        // Old queue windows also need their first unseen ID on restore.
        if (force && matches!(w.source, SourceRef::Playlist(..)))
            || (w.seed.is_none() && w.has_more && w.next.is_none())
        {
            w.next = self.read_range(&w, w.end..w.end + 1)?.pop();
            w.has_more = w.next.is_some();
        }
        if self.queue.needs_history() {
            let start = w.start.saturating_sub(BEHIND);
            let history = self.read_range(&w, start..w.start)?;
            self.queue.prepend_history(history);
            w.start = start;
        }
        self.queue.window = Some(w);
        if self.queue.upcoming().len() < QUEUE_LOW_WATER {
            self.extend_queue()?;
        }
        Ok(())
    }
    pub(super) fn shuffle_source(&mut self, enabled: bool) -> Result<()> {
        if self.queue.shuffled == enabled {
            return Ok(());
        }
        let Some(mut window) = self.queue.window.clone() else {
            self.queue.shuffle(enabled);
            return Ok(());
        };
        if self.queue.custom_order() {
            // Keep the live list and its keys. If playback began shuffled,
            // restore catalog order for the unseen suffix of that permutation
            // without admitting any already loaded (or deleted) tracks.
            if !enabled
                && window.ordered_from.is_none()
                && let Some(seed) = window.seed
            {
                self.shuffled_ids(&window, seed)?;
                let order = self.shuffled_source.as_deref().unwrap();
                self.queue
                    .restore_ranks(&order[..window.end.min(order.len())]);
                window.ordered_from = Some(window.end);
                self.shuffled_source = None;
                self.queue.window = Some(window);
            }
            self.queue.shuffle(enabled);
            return Ok(());
        }
        let anchor = self.queue.anchor().map(|o| o.id.clone());
        let index = self.queue.source_gap().saturating_sub(1);
        let gap = if enabled {
            window.first = anchor.map(|id| (id, index));
            usize::from(window.first.is_some())
        } else if let Some(id) = anchor {
            // Recover the exact occurrence from the permutation, including after
            // restart. The index in shuffled order has no relation to album order.
            let seed = window.seed.context("Missing shuffle seed")?;
            let original = self
                .shuffled_ids(&window, seed)?
                .get(index)
                .filter(|(rank, song)| *rank != usize::MAX && *song == id)
                .map(|(rank, _)| *rank);
            window.first = None;
            match original {
                Some(i) => i + 1,
                None => self.anchor_index(&window, index, &id)?.map_or(0, |i| i + 1),
            }
        } else {
            window.first = None;
            0
        };
        window.seed = enabled.then(rand::random);
        self.shuffled_source = None;
        let ids = self.window_ids(&mut window, gap)?;
        self.queue.replace_order(window, ids, gap);
        self.queue.shuffled = enabled;
        Ok(())
    }

    pub(super) fn rename_source(&mut self, old: &str, new: &str) -> Result<()> {
        if let Some(window) = &mut self.queue.window
            && let SourceRef::Playlist(id) = &mut window.source
            && id == old
        {
            new.clone_into(id);
            self.persist()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::state;
    use super::*;

    #[test]
    fn undo_tracks_a_staged_queue_through_its_first_checkpoint() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = playlist_state(dir.path(), 125)?;
        s.deferred = Some(Deferred::default());
        s.start_source(View::songs(), PlayFrom::First)?;
        s.transport()?;
        let all = QueueRows::all(&s.queue_keys.clone(), s.queue_tail()?);
        assert_eq!(all.len(), 134);
        assert!(s.queue.window.as_ref().unwrap().staged.is_some());
        let before = s.queued_ids(all.clone())?;
        s.during_publication(Request::Control(Control::Remove(all)));
        assert!(s.queue.upcoming().is_empty());
        s.during_publication(Request::UndoRemoval);
        let (tx, rx) = unbounded();
        tx.try_send(Request::Shutdown).unwrap();
        s.process(rx)?;
        let (mut s, _) = state(dir.path())?;
        s.restore()?;
        let all = QueueRows::all(&s.queue_keys.clone(), s.queue_tail()?);
        assert_eq!(s.queued_ids(all)?, before);
        Ok(())
    }

    #[test]
    fn select_all_cannot_remove_a_different_unseen_playlist_suffix() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = playlist_state(dir.path(), 125)?;
        s.transport()?;
        let all = QueueRows::all(&s.queue_keys.clone(), s.queue_tail()?);
        let mut edited = s.playlists[0].clone();
        edited.songs.swap(100, 105);
        s.db.replace_playlists(&[edited])?;
        s.playlists()?;
        // The entire visible page and the number of matches are unchanged.
        assert_eq!(&*s.queue_keys, all.keys.as_slice());
        assert_eq!(all.len(), s.queue_tail()?.count + s.queue_keys.len());
        assert!(s.remove_queue_rows(all).is_err());
        assert_eq!(s.queue.upcoming().len(), AHEAD);
        assert!(s.removals.is_empty());
        Ok(())
    }

    #[test]
    fn select_all_spans_in_flight_pages_and_preserves_a_shuffled_playlist() -> Result<()> {
        for shuffle in [false, true] {
            let dir = tempfile::tempdir()?;
            let (mut s, _events) = state(dir.path())?;
            let songs = (0..35)
                .map(|i| Record {
                    id: i.to_string(),
                    title: format!("Track {i}"),
                    ..Default::default()
                })
                .collect();
            let playlist = Playlist {
                id: "p".into(),
                name: "Repeat".into(),
                songs: (0..207).map(|i| (i % 35).to_string()).collect(),
                ..Default::default()
            };
            let view = View::Playlist {
                id: playlist.id.clone(),
                name: playlist.name.clone(),
            };
            s.db.replace(&Snapshot {
                songs,
                playlists: vec![playlist],
                ..Default::default()
            })?;
            s.library()?;
            s.start_source(
                view,
                if shuffle {
                    PlayFrom::Shuffle
                } else {
                    PlayFrom::First
                },
            )?;
            s.transport()?;
            let window = s.queue.window.clone().unwrap();
            let expected = s.read_range(&window, 1..207)?;
            let first = s.queue_keys.clone();
            assert_eq!(first.len(), AHEAD);
            let all = QueueRows::all(&first, s.queue_tail()?);
            assert_eq!(all.len(), 206);
            s.handle(Request::ExtendQueue(first.clone()))?;
            assert_eq!(s.queue.upcoming().len(), AHEAD * 2);
            assert_eq!(s.queued_ids(all.clone())?, expected);
            // Toggling one row out keeps exactly that occurrence, even with repeated IDs.
            let mut except_one = all.clone();
            except_one.keys.remove(7);
            s.control(Control::Remove(except_one))?;
            assert_eq!(s.queue.upcoming().len(), 1);
            assert_eq!(s.queue.upcoming()[0].key, first[7]);
            assert!(!s.queue.window.as_ref().unwrap().has_more);
            s.handle(Request::UndoRemoval)?;
            assert_eq!(s.queued_ids(all.clone())?, expected);
            s.control(Control::Remove(all))?;
            assert!(s.queue.upcoming().is_empty());
            drop(s);
            let (mut s, _events) = state(dir.path())?;
            s.restore()?;
            assert!(s.queue.upcoming().is_empty());
            assert!(!s.queue.window.as_ref().unwrap().has_more);
            assert!(!s.queue.advance());
        }
        Ok(())
    }

    #[test]
    fn scroll_append_edits_and_restore_share_one_cursor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let songs = (0..135)
            .map(|i| Record {
                id: format!("{i:03}"),
                title: format!("Song {i:03}"),
                ..Default::default()
            })
            .collect();
        s.db.replace(&Snapshot {
            songs,
            ..Default::default()
        })?;
        s.start_source(View::songs(), PlayFrom::First)?;
        s.transport()?;
        assert_eq!(s.queue.upcoming().len(), AHEAD);
        let page = s.queue_keys.clone();
        let boundary = page[AHEAD - 1];
        s.handle(Request::ExtendQueue(page.clone()))?;
        s.handle(Request::ExtendQueue(page.clone()))?;
        assert_eq!(s.queue.upcoming().len(), 2 * AHEAD);
        let loaded = s.queue.upcoming()[AHEAD].key;
        s.control(Control::Move(
            vec![loaded].into(),
            QueueGap::Before(page[0]),
        ))?;
        s.control(Control::Enqueue(
            vec!["insert".into()],
            QueueGap::After(boundary),
        ))?;
        s.control(Control::Remove(vec![boundary, page[2]].into()))?;
        s.refresh_source(true)?;
        let order = s.queue.upcoming().to_vec();
        assert_eq!(order[0].id, "051");
        assert_eq!(order[AHEAD - 1].id, "insert");
        s.shuffle_source(true)?;
        s.shuffle_source(false)?;
        assert_eq!(
            s.queue.upcoming().iter().map(|o| o.key).collect::<Vec<_>>(),
            order.iter().map(|o| o.key).collect::<Vec<_>>()
        );
        s.persist()?;
        drop(s);
        let (mut s, _events) = state(dir.path())?;
        s.restore()?;
        assert_eq!(s.queue.upcoming().len(), order.len());
        assert!(s.queue.advance());
        assert_eq!(s.queue.current.as_ref().unwrap().key, loaded);
        s.extend_queue()?;
        let ids = s
            .queue
            .upcoming()
            .iter()
            .map(|o| o.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(&ids[..3], ["001", "002", "004"]);
        assert_eq!(
            ids.iter().position(|&id| id == "101"),
            Some(order.len() - 1)
        );
        assert_eq!(ids.last(), Some(&"134"));
        assert!(!ids.contains(&"050") && !ids.contains(&"051"));
        assert!(!s.queue.window.as_ref().unwrap().has_more);
        Ok(())
    }

    #[test]
    fn disabling_shuffle_after_deletion_does_not_repeat_the_loaded_page() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let songs = (0..160)
            .map(|i| Record {
                id: format!("{i:03}"),
                title: format!("Song {i:03}"),
                ..Default::default()
            })
            .collect();
        s.db.replace(&Snapshot {
            songs,
            ..Default::default()
        })?;
        s.start_source(View::songs(), PlayFrom::Shuffle)?;
        let removed = s.queue.upcoming()[7].clone();
        s.queue.remove_queued(&[removed.key]);
        s.shuffle_source(false)?;
        assert_eq!(s.queue.upcoming().len(), AHEAD - 1);
        while s.queue.window.as_ref().unwrap().has_more {
            s.extend_queue()?;
        }
        let ids = s
            .queue
            .current
            .iter()
            .chain(s.queue.upcoming())
            .map(|o| &o.id)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 159);
        assert!(!ids.contains(&removed.id));
        assert!(
            s.queue.upcoming()[AHEAD - 1..]
                .windows(2)
                .all(|pair| pair[0].id < pair[1].id)
        );
        Ok(())
    }
    #[test]
    fn album_click_uses_id_even_after_reordering_or_removal() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _) = state(dir.path())?;
        let view = View::Album {
            id: "a".into(),
            name: "Album".into(),
        };
        let catalog = |ids: [&str; 2]| Snapshot {
            songs: ids
                .into_iter()
                .enumerate()
                .map(|(i, id)| Record {
                    id: id.into(),
                    album_id: "a".into(),
                    track: Some(i + 1),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        s.db.replace(&catalog(["one", "two"]))?;
        let clicked = s.page(&view, 0)?.rows[0].id.clone();
        s.db.replace(&catalog(["two", "one"]))?;
        s.start_source(
            view.clone(),
            PlayFrom::Row {
                index: 0,
                id: clicked.clone(),
            },
        )?;
        assert_eq!(s.queue.current.as_ref().unwrap().id, "one");
        s.db.replace(&catalog(["two", "three"]))?;
        assert!(
            s.start_source(
                view,
                PlayFrom::Row {
                    index: 0,
                    id: clicked.clone()
                }
            )
            .is_err()
        );
        assert_eq!(s.queue.current.as_ref().unwrap().id, "one");
        Ok(())
    }

    #[test]
    fn shuffled_catalog_and_playlist_have_a_stable_tail_across_restart() -> Result<()> {
        for playlist in [true, false] {
            let dir = tempfile::tempdir()?;
            let (mut s, _) = state(dir.path())?;
            let mut catalog = Snapshot {
                songs: (0..180)
                    .map(|i| Record {
                        id: format!("s{i:03}"),
                        title: format!("Song {i:03}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let view = if playlist {
                let mut ids: Vec<_> = catalog.songs.iter().map(|s| s.id.clone()).collect();
                ids.push(ids[0].clone());
                catalog.playlists.push(Playlist {
                    id: "p".into(),
                    songs: ids,
                    ..Default::default()
                });
                View::Playlist {
                    id: "p".into(),
                    name: "Playlist".into(),
                }
            } else {
                View::songs()
            };
            s.db.replace(&catalog)?;
            s.library()?;
            s.start_source(view, PlayFrom::Shuffle)?;
            let original: Vec<_> = s
                .shuffled_source
                .as_ref()
                .unwrap()
                .iter()
                .map(|(_, id)| id.clone())
                .collect();
            let mut expected = if playlist {
                catalog.playlists[0].songs.clone()
            } else {
                catalog.songs.iter().map(|song| song.id.clone()).collect()
            };
            let mut drawn = original.clone();
            expected.sort();
            drawn.sort();
            assert_eq!(drawn, expected);
            catalog.songs.push(Record {
                id: "new".into(),
                title: "AAA".into(),
                ..Default::default()
            });
            if playlist {
                catalog.playlists[0].songs.insert(0, "new".into());
            }
            s.db.replace(&catalog)?;
            s.library()?;
            s.refresh_source(true)?;
            s.extend_queue()?;
            s.persist()?;
            drop(s);
            let (mut s, _) = state(dir.path())?;
            s.restore()?;
            while s.queue.window.as_ref().unwrap().has_more {
                s.extend_queue()?;
            }
            let actual: Vec<_> = s
                .queue
                .current
                .iter()
                .chain(s.queue.upcoming())
                .map(|o| o.id.clone())
                .collect();
            assert_eq!(actual, original);
        }
        Ok(())
    }

    #[test]
    fn favorite_pages_keep_the_original_order_across_edits_and_restart() -> Result<()> {
        for shuffle in [false, true] {
            let dir = tempfile::tempdir()?;
            let (mut s, _) = state(dir.path())?;
            let songs = (0..180)
                .map(|i| Record {
                    id: format!("s{i:03}"),
                    title: format!("Song {:03}", (17 * i) % 180),
                    ..Default::default()
                })
                .collect();
            s.db.replace(&Snapshot {
                songs,
                ..Default::default()
            })?;
            for i in 0..180 {
                s.db.want_star(Media::Song, &format!("s{i:03}"), true)?;
            }
            let order = SongOrder {
                field: SongField::Title,
                descending: true,
            };
            let view = View::Songs(SongList::Favorites(order));
            let sorted = s.db.song_ids(order, std::iter::once(0..180).collect())?;
            assert_ne!(sorted, s.db.favorite_range(Media::Song, 0..180)?);
            let mut original = sorted.clone();
            s.start_source(
                view.clone(),
                if shuffle {
                    PlayFrom::Shuffle
                } else {
                    PlayFrom::First
                },
            )?;
            if shuffle {
                original = s
                    .shuffled_source
                    .as_ref()
                    .unwrap()
                    .iter()
                    .map(|(_, id)| id.clone())
                    .collect();
            }
            let removed = &original[AHEAD];
            s.db.want_star(Media::Song, removed, false)?;
            s.refresh_source(true)?;
            s.extend_queue()?;
            assert_eq!(s.queue.upcoming()[AHEAD].id, original[AHEAD + 1]);
            s.db.want_star(Media::Song, "new", true)?;
            s.db.want_star(Media::Artist, "artist", true)?;
            s.refresh_source(true)?;
            s.persist()?;
            drop(s);
            let (mut s, _) = state(dir.path())?;
            s.restore()?;
            while s.queue.window.as_ref().unwrap().has_more {
                s.extend_queue()?;
            }
            let actual: Vec<_> = s
                .queue
                .current
                .iter()
                .chain(s.queue.upcoming())
                .map(|o| o.id.clone())
                .collect();
            assert_eq!(actual, original);
            s.queue.clear();
            s.start_source(view, PlayFrom::First)?;
            while s.queue.window.as_ref().unwrap().has_more {
                s.extend_queue()?;
            }
            let ids: Vec<_> = s
                .queue
                .current
                .iter()
                .chain(s.queue.upcoming())
                .map(|o| o.id.clone())
                .collect();
            let mut updated = sorted;
            updated.retain(|id| id != removed);
            // The new favorite has no metadata yet, so it follows known songs.
            updated.push("new".to_owned());
            assert_eq!(ids, updated);
            assert!(!ids.contains(removed));
        }
        Ok(())
    }

    #[test]
    fn favorites_start_by_id_and_only_load_a_window() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _) = state(dir.path())?;
        for i in 0..250 {
            s.db.want_star(Media::Song, &format!("{i:03}"), true)?;
        }
        let view = View::Songs(SongList::Favorites(SongOrder::default()));
        let id = s.db.favorite_range(Media::Song, 75..76)?.remove(0);
        let index = 75;
        s.db.want_star(Media::Song, "newer", true)?;
        s.start_source(
            view.clone(),
            PlayFrom::Row {
                index,
                id: id.clone(),
            },
        )?;
        assert_eq!(s.queue.current.as_ref().unwrap().id, id);
        assert_eq!(s.queue.upcoming().len(), AHEAD);
        assert!(s.queue.window.as_ref().unwrap().has_more);
        s.extend_queue()?;
        assert_eq!(s.queue.upcoming().len(), AHEAD * 2);
        s.db.want_star(Media::Song, &id, false)?;
        assert!(
            s.start_source(
                view,
                PlayFrom::Row {
                    index,
                    id: id.clone()
                }
            )
            .is_err()
        );
        assert_eq!(s.queue.current.as_ref().unwrap().id, id);
        Ok(())
    }
    #[test]
    fn source_pages_both_ways_and_restarts_in_same_shuffled_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let songs = (0..1000)
            .map(|i| Record {
                id: format!("{i:04}"),
                title: format!("Song {i:04}"),
                ..Default::default()
            })
            .collect();
        s.db.replace(&Snapshot {
            songs,
            ..Default::default()
        })?;
        s.start_source(
            View::songs(),
            PlayFrom::Row {
                index: 500,
                id: "0500".into(),
            },
        )?;
        for i in 501..810 {
            let key = s.queue.upcoming().first().unwrap().key;
            assert!(s.queue.advance());
            s.refresh_source(false)?;
            let current = s.queue.current.as_ref().unwrap();
            assert_eq!(current.key, key);
            assert_eq!(current.id, format!("{i:04}"));
            assert!(s.queue.upcoming().len() < AHEAD + QUEUE_LOW_WATER);
        }
        for i in (400..809).rev() {
            assert!(s.queue.previous());
            s.refresh_source(false)?;
            assert_eq!(s.queue.current.as_ref().unwrap().id, format!("{i:04}"));
        }
        let anchor = s.queue.current.clone();
        s.shuffle_source(true)?;
        assert_eq!(s.queue.anchor(), anchor.as_ref());
        assert!(!s.queue.previous());
        s.queue.insert(vec!["manual".into()], QueueGap::Enqueue);
        assert!(s.queue.advance());
        let next = s.queue.upcoming().to_vec();
        s.persist()?;
        drop(s);
        let (mut s, _events) = state(dir.path())?;
        s.restore()?;
        assert!(s.shuffled_source.is_none());
        assert_eq!(s.queue.current.as_ref().unwrap().id, "manual");
        assert_eq!(s.queue.anchor(), anchor.as_ref());
        assert_eq!(
            s.queue
                .upcoming()
                .iter()
                .take(next.len())
                .cloned()
                .collect::<Vec<_>>(),
            next
        );
        s.shuffle_source(false)?;
        assert_eq!(s.queue.upcoming().first().unwrap().id, "0401");
        Ok(())
    }
    #[test]
    fn play_starts_at_the_first_available_song_and_clears_shuffle() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _) = state(dir.path())?;
        s.db.replace(&Snapshot {
            songs: vec![Record {
                id: "a".into(),
                ..Default::default()
            }],
            playlists: vec![Playlist {
                id: "mix".into(),
                songs: vec!["missing".into(), "a".into()],
                ..Default::default()
            }],
            ..Default::default()
        })?;
        s.library()?;
        let view = View::Playlist {
            id: "mix".into(),
            name: "Mix".into(),
        };
        s.queue.shuffled = true;
        assert!(
            s.start_source(
                view.clone(),
                PlayFrom::Row {
                    index: 0,
                    id: "missing".into()
                }
            )
            .is_err()
        );
        assert!(s.queue.shuffled);
        s.start_source(view, PlayFrom::First)?;
        assert_eq!(s.queue.current.as_ref().unwrap().id, "a");
        assert!(!s.queue.shuffled);
        Ok(())
    }

    #[test]
    fn playlist_start_skips_missing_and_retains_duplicate_cursor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let songs = ["a", "b", "c"]
            .map(|id| Record {
                id: id.into(),
                ..Default::default()
            })
            .to_vec();
        let playlist = Playlist {
            id: "mix".into(),
            name: "Mix".into(),
            songs: ["a", "missing", "b", "a", "c"].map(String::from).to_vec(),
            ..Default::default()
        };
        s.db.replace(&Snapshot {
            songs,
            playlists: vec![playlist],
            ..Default::default()
        })?;
        s.library()?;
        let view = View::Playlist {
            id: "mix".into(),
            name: "Mix".into(),
        };
        assert!(
            s.start_source(
                view.clone(),
                PlayFrom::Row {
                    index: 1,
                    id: "missing".into()
                }
            )
            .is_err()
        );
        s.start_source(
            view,
            PlayFrom::Row {
                index: 3,
                id: "a".into(),
            },
        )?;
        s.refresh_source(true)?;
        assert_eq!(s.queue.current.as_ref().unwrap().id, "a");
        assert_eq!(s.playing_playlist_row()?, Some(("mix".into(), 3)));
        s.shuffle_source(true)?;
        assert_eq!(s.queue.source_gap(), 1);
        assert_eq!(s.playing_playlist_row()?, Some(("mix".into(), 3)));
        s.shuffle_source(false)?;
        assert_eq!(s.playing_playlist_row()?, Some(("mix".into(), 3)));
        assert_eq!(s.queue.upcoming().first().unwrap().id, "c");
        Ok(())
    }

    #[test]
    fn unshuffle_resumes_after_the_exact_duplicate_even_after_restart() -> Result<()> {
        for append in [false, true] {
            let dir = tempfile::tempdir()?;
            let mut s = playlist_state(dir.path(), 6)?;
            let mut p = s.playlists[0].clone();
            p.songs[4] = "000".into();
            s.db.replace_playlists(&[p])?;
            s.playlists()?;
            let mut w = s.queue.window.clone().unwrap();
            // Force the second occurrence to be near the *first* in shuffled order.
            let seed = (0..1000)
                .find(|seed| {
                    let mut ranks = [0, 1, 2, 3, 4, 5];
                    ranks.shuffle(&mut StdRng::seed_from_u64(*seed));
                    let mut extended = [0, 1, 2, 3, 4, 5, 6];
                    extended.shuffle(&mut StdRng::seed_from_u64(*seed));
                    ranks[1] == 4
                        && ranks[0] != 0
                        && extended.iter().find(|&&i| i == 0 || i == 4) == Some(&0)
                })
                .unwrap();
            w.seed = Some(seed);
            let ids = s.window_ids(&mut w, 0)?;
            s.queue.start(ids, Some(0));
            s.queue.window = Some(w);
            s.queue.shuffled = true;
            assert!(s.queue.advance());
            assert_eq!(s.queue.current.as_ref().unwrap().id, "000");
            if append {
                let mut p = s.playlists[0].clone();
                p.songs.push("006".into());
                s.db.replace_playlists(&[p])?;
                s.playlists()?;
            }
            s.persist()?;
            drop(s);
            let (mut s, _) = state(dir.path())?;
            s.restore()?;
            s.shuffle_source(false)?;
            assert_eq!(
                s.queue
                    .upcoming()
                    .iter()
                    .map(|o| o.id.as_str())
                    .collect::<Vec<_>>(),
                if append {
                    vec!["005", "006"]
                } else {
                    vec!["005"]
                }
            );
        }
        Ok(())
    }

    #[test]
    fn unshuffle_after_edit_preserves_both_duplicate_ranks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = playlist_state(dir.path(), 120)?;
        let mut p = s.playlists[0].clone();
        p.songs[98] = "001".into();
        let mut expected = p.songs.clone();
        s.db.replace_playlists(&[p])?;
        s.playlists()?;
        s.shuffle_source(true)?;
        let removed = s
            .queue
            .upcoming()
            .iter()
            .find(|o| o.id != "001")
            .unwrap()
            .clone();
        s.queue.remove_queued(&[removed.key]);
        s.extend_queue()?;
        s.extend_queue()?;
        s.shuffle_source(false)?;
        expected.remove(0);
        expected.retain(|id| *id != removed.id);
        assert_eq!(
            s.queue
                .upcoming()
                .iter()
                .map(|o| o.id.clone())
                .collect::<Vec<_>>(),
            expected
        );
        Ok(())
    }

    fn playlist_state(dir: &std::path::Path, n: usize) -> Result<State> {
        let (mut s, _rx) = state(dir)?;
        let songs: Vec<_> = (0..135)
            .map(|i| Record {
                id: format!("{i:03}"),
                title: format!("song {i:03}"),
                ..Default::default()
            })
            .collect();
        let p = Playlist {
            id: "p".into(),
            songs: songs.iter().take(n).map(|r| r.id.clone()).collect(),
            ..Default::default()
        };
        s.db.replace(&Snapshot {
            songs,
            playlists: vec![p],
            ..Default::default()
        })?;
        s.library()?;
        s.start_source(
            View::Playlist {
                id: "p".into(),
                name: "mix".into(),
            },
            PlayFrom::First,
        )?;
        Ok(s)
    }
    #[test]
    fn staged_playback_keeps_the_selected_order_through_publish_and_restart() -> Result<()> {
        for view in [
            View::songs(),
            View::Playlist {
                id: "p".into(),
                name: "mix".into(),
            },
            View::Songs(SongList::Favorites(SongOrder::default())),
        ] {
            let dir = tempfile::tempdir()?;
            let mut s = playlist_state(dir.path(), 135)?;
            s.persist()?;
            if view.favorites() {
                for id in ["021", "022", "023", "024"] {
                    s.db.want_star(Media::Song, id, true)?;
                }
            }
            if matches!(view, View::Playlist { .. }) {
                let mut p = s.playlists[0].clone();
                p.songs.insert(0, "missing".into());
                p.songs[82] = "022".into();
                s.db.replace_playlists(&[p])?;
                s.playlists()?;
            }
            s.deferred = Some(Deferred::default());
            let index = if view.favorites() {
                1
            } else if matches!(view, View::Playlist { .. }) {
                83
            } else {
                22
            };
            s.start_source(
                view.clone(),
                PlayFrom::Row {
                    index,
                    id: "022".into(),
                },
            )?;
            s.refresh_source(false)?;
            let window = s.queue.window.as_ref().unwrap();
            let ids = window.staged.clone().unwrap();
            if matches!(view, View::Playlist { .. }) {
                assert_eq!(s.queue.source_gap(), 82);
                assert_eq!(s.playing_playlist_row()?, Some(("p".into(), 82)));
            }
            s.shuffle_source(true)?;
            s.shuffle_source(false)?;
            s.extend_queue()?;
            s.queue.insert(vec!["extra".into()], QueueGap::Enqueue);
            s.persist()?;
            assert_eq!(s.db.load_queue()?.current.unwrap().id, "000");
            let upcoming = s.queue.upcoming().to_vec();
            // Replace the visible catalog before the writer becomes available.
            s.db.sync_connection()?.replace(&Snapshot::default())?;
            s.deferred = None;
            s.persist()?;
            assert!(s.queue.window.as_ref().unwrap().staged.is_none());
            drop(s);
            let db = Library::open(dir.path(), None)?;
            let queue = db.load_queue()?;
            assert_eq!(queue.current.as_ref().unwrap().id, "022");
            assert_eq!(queue.upcoming(), upcoming);
            let window = queue.window.unwrap();
            assert_ne!(window.snapshot, 0);
            assert_eq!(db.queued_source(window.snapshot, 0..1000)?, ids.as_ref());
        }
        Ok(())
    }

    #[test]
    fn metadata_only_edit_preserves_playlist_layout_and_shuffled_source() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut s = playlist_state(d.path(), 125)?;
        s.shuffle_source(true)?;
        s.persist()?;
        let snapshot = s.queue.window.as_ref().unwrap().snapshot;
        let upcoming = s.queue.upcoming().to_vec();
        let layout = s.playlist_layout("p")?.unwrap().1.positions.as_ptr();
        let mut p = s.playlists[0].clone();
        p.name = "New title".into();
        p.comment = "New description".into();
        s.db.replace_playlists(&[p.clone()])?;
        s.playlists()?;
        assert_eq!(s.layouts["p"].positions.as_ptr(), layout);
        assert_eq!(s.queue.upcoming(), upcoming);
        let saved = s.db.load_queue()?;
        assert_eq!(saved.source_name, p.name);
        assert_eq!(saved.window.unwrap().snapshot, snapshot);
        p.songs.swap(3, 10);
        s.db.replace_playlists(&[p])?;
        s.playlists()?;
        assert_ne!(s.queue.window.as_ref().unwrap().snapshot, snapshot);
        Ok(())
    }

    #[test]
    fn removed_page_boundary_keeps_the_first_unseen_song() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut s = playlist_state(d.path(), 100)?;
        let mut p = s.playlists[0].clone();
        p.songs.remove(50);
        s.db.replace_playlists(&[p])?;
        s.playlists()?;
        s.extend_queue()?;
        assert_eq!(s.queue.upcoming()[50].id, "051");
        Ok(())
    }
    #[test]
    fn exhausted_playlist_picks_up_new_songs() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut s = playlist_state(d.path(), 30)?;
        let mut p = s.playlists[0].clone();
        p.songs.push("099".into());
        s.db.replace_playlists(&[p])?;
        s.playlists()?;
        s.extend_queue()?;
        assert_eq!(s.queue.upcoming().last().unwrap().id, "099");
        Ok(())
    }
    #[test]
    fn shuffled_refresh_keeps_loaded_occurrences_out_of_the_tail() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut s = playlist_state(d.path(), 120)?;
        s.shuffle_source(true)?;
        let mut p = s.playlists[0].clone();
        p.songs.push("120".into());
        s.db.replace_playlists(&[p])?;
        s.playlists()?;
        drop(s);
        let (mut s, _events) = state(d.path())?;
        s.restore()?;
        while s.queue.window.as_ref().unwrap().has_more {
            s.extend_queue()?;
        }
        let all: Vec<_> = s
            .queue
            .current
            .iter()
            .chain(s.queue.upcoming())
            .map(|r| &r.id)
            .collect();
        let unique = all.iter().collect::<std::collections::HashSet<_>>().len();
        assert_eq!((all.len(), unique), (121, 121));
        Ok(())
    }

    #[test]
    fn refresh_after_restart_preserves_queue_deletions_and_source_duplicates() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut s = playlist_state(d.path(), 120)?;
        s.shuffle_source(true)?;
        let removed = s.queue.upcoming()[0].clone();
        s.queue.remove_queued(&[removed.key]);
        s.persist()?;
        drop(s);
        let (mut s, _events) = state(d.path())?;
        s.restore()?;
        let mut p = s.playlists[0].clone();
        p.songs.push("000".into());
        s.db.replace_playlists(&[p])?;
        s.playlists()?;
        while s.queue.window.as_ref().unwrap().has_more {
            s.extend_queue()?;
        }
        let rows = s.queue.upcoming();
        assert_eq!(rows.len(), 119);
        assert_eq!(rows.iter().filter(|o| o.id == "000").count(), 1);
        assert!(!rows.iter().any(|o| o.id == removed.id));
        Ok(())
    }
}
