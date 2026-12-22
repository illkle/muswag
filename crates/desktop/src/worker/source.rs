//! Page song and playlist playback independently of the visible view. A
//! shuffled source keeps a transient permutation of IDs, never full records.
//! Only the seed and the local window need to be persisted.
use super::*;
use crate::QUEUE_LOW_WATER;
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};

const BEHIND: usize = 16;
const AHEAD: usize = 50;

impl State {
    fn source_ids(&mut self, source: &SourceRef, range: Range<usize>) -> Result<Vec<String>> {
        match source {
            SourceRef::Songs(sort) => Ok(self.db.song_ids(
                SongOrder::parse(sort),
                std::iter::once(range.start as u32..range.end as u32).collect(),
            )?),
            SourceRef::Playlist(id) => {
                let Some((playlist, layout)) = self.playlist_layout(id)? else {
                    return Ok(Vec::new());
                };
                Ok(layout
                    .positions
                    .iter()
                    .skip(range.start)
                    .take(range.len())
                    .map(|&i| playlist.songs[i].clone())
                    .collect())
            }
        }
    }

    fn shuffled_ids(&mut self, window: &SourceWindow, seed: u64) -> Result<&[(usize, String)]> {
        if self.shuffled_source.is_none() {
            let mut ids: Vec<_> = self
                .source_ids(&window.source, 0..u32::MAX as usize)?
                .into_iter()
                .enumerate()
                .collect();
            ids.shuffle(&mut StdRng::seed_from_u64(seed));
            if let Some((first, _)) = &window.first
                && let Some(i) = ids.iter().position(|(_, id)| id == first)
            {
                ids.swap(0, i);
            }
            if let Some(from) = window.ordered_from
                && let Some(tail) = ids.get_mut(from..)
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
        window.has_more = ids.len() > limit;
        ids.truncate(limit);
        window.end = window.start + ids.len();
        window.last = ids.last().cloned();
        Ok(ids)
    }

    pub(super) fn start_source(&mut self, view: View, index: Option<usize>) -> Result<()> {
        let (source, index) = match &view {
            View::Songs(sort) => (SourceRef::Songs(sort.clone()), index),
            View::Playlist { id, .. } => (
                SourceRef::Playlist(id.clone()),
                self.playlist_start(id, index)?,
            ),
            _ => {
                let ids = match &view {
                    View::Album { id, .. } => self.db.album_song_ids(id)?,
                    View::Artist { id, .. } | View::Discography { id, .. } => {
                        self.db.artist(id)?.into_iter().map(|r| r.id).collect()
                    }
                    _ => bail!("No playback source for this view"),
                };
                ensure!(
                    !ids.is_empty() && index.is_none_or(|i| i < ids.len()),
                    "No songs in this view"
                );
                self.shuffled_source = None;
                self.queue.start(ids, index);
                self.queue.source_name = view.name().to_owned();
                return Ok(());
            }
        };
        let shuffle = index.is_none() || self.queue.shuffled;
        let first = if shuffle && let Some(i) = index {
            let id = self
                .source_ids(&source, i..i + 1)?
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
        let mut window = SourceWindow {
            source,
            start: 0,
            end: 0,
            last: None,
            has_more: false,
            seed: shuffle.then(rand::random),
            first,
            ordered_from: None,
        };
        self.shuffled_source = None;
        let ids = self.window_ids(&mut window, at)?;
        let local = at - window.start;
        if local >= ids.len() {
            self.shuffled_source = None;
            bail!("No songs in this view");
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
        if let Some(seed) = window.seed {
            return Ok(self
                .shuffled_ids(window, seed)?
                .iter()
                .enumerate()
                .filter(|(_, (_, song))| song == id)
                .map(|(i, _)| i)
                .min_by_key(|i| i.abs_diff(index)));
        }
        match &window.source {
            SourceRef::Songs(sort) => Ok(self.db.song_offset(SongOrder::parse(sort), id)?),
            SourceRef::Playlist(playlist) => {
                Ok(self.playlist_layout(playlist)?.and_then(|(p, layout)| {
                    layout
                        .positions
                        .iter()
                        .enumerate()
                        .filter(|(_, j)| p.songs[**j] == id)
                        .map(|(i, _)| i)
                        .min_by_key(|i| i.abs_diff(index))
                }))
            }
        }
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
            self.source_ids(&w.source, range)
        }
    }

    pub(super) fn extend_queue(&mut self) -> Result<()> {
        let Some(mut w) = self.queue.window.clone().filter(|w| w.has_more) else {
            return Ok(());
        };
        let mut ids = self.read_range(&w, w.end..w.end + AHEAD + 1)?;
        w.has_more = ids.len() > AHEAD;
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

    pub(super) fn refresh_source(&mut self, force: bool) -> Result<()> {
        let Some(mut w) = self.queue.window.clone() else {
            return Ok(());
        };
        // A refresh may move the continuation, but never regenerate the
        // live list: even the original last row may have been moved/deleted.
        if force {
            self.shuffled_source = None;
            if let SourceRef::Playlist(id) = &w.source
                && let Some(p) = self.playlists.iter().find(|p| &p.id == id)
            {
                self.queue.source_name = p.name.clone();
            }
            if let Some(id) = &w.last
                && let Some(i) = self.anchor_index(&w, w.end.saturating_sub(1), id)?
            {
                w.end = i + 1;
            }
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
        self.shuffled_source = None;
        let anchor = self.queue.anchor().map(|o| o.id.clone());
        let index = self.queue.source_gap().saturating_sub(1);
        window.seed = enabled.then(rand::random);
        let gap = if enabled {
            window.first = anchor.map(|id| (id, index));
            usize::from(window.first.is_some())
        } else if let Some(id) = anchor {
            let at = window
                .first
                .take()
                .filter(|(first, _)| index == 0 && first == &id)
                .map_or(index, |(_, at)| at);
            self.anchor_index(&window, at, &id)?.map_or(0, |i| i + 1)
        } else {
            window.first = None;
            0
        };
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
        s.start_source(View::songs(), Some(0))?;
        s.transport()?;
        assert_eq!(s.queue.upcoming().len(), AHEAD);
        let page = s.queue_keys.clone();
        let boundary = page[AHEAD - 1];
        s.handle(Request::ExtendQueue(page.clone()))?;
        s.handle(Request::ExtendQueue(page.clone()))?;
        assert_eq!(s.queue.upcoming().len(), 2 * AHEAD);
        let loaded = s.queue.upcoming()[AHEAD].key;
        s.control(Control::Move(vec![loaded], QueueGap::Before(page[0])))?;
        s.control(Control::Enqueue(
            vec!["insert".into()],
            QueueGap::After(boundary),
        ))?;
        s.control(Control::Remove(vec![boundary, page[2]]))?;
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
        s.start_source(View::songs(), None)?;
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
        s.start_source(View::songs(), Some(500))?;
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
        assert!(s.start_source(view.clone(), Some(1)).is_err());
        s.start_source(view, Some(3))?;
        s.refresh_source(true)?;
        assert_eq!(s.queue.current.as_ref().unwrap().id, "a");
        s.shuffle_source(true)?;
        assert_eq!(s.queue.source_gap(), 1);
        s.shuffle_source(false)?;
        assert_eq!(s.queue.upcoming().first().unwrap().id, "c");
        Ok(())
    }
}
