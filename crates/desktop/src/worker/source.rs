//! Page song and playlist playback independently of the visible view. A
//! shuffled source keeps a transient permutation of IDs, never full records.
//! Only the seed and the local window need to be persisted.
use super::*;
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};

const BEHIND: usize = 16;
const AHEAD: usize = 128;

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

    fn shuffled_ids(&mut self, window: &SourceWindow, seed: u64) -> Result<&[String]> {
        if self.shuffled_source.is_none() {
            let mut ids = self.source_ids(&window.source, 0..u32::MAX as usize)?;
            ids.shuffle(&mut StdRng::seed_from_u64(seed));
            if let Some((first, _)) = &window.first
                && let Some(i) = ids.iter().position(|id| id == first)
            {
                ids.swap(0, i);
            }
            self.shuffled_source = Some(ids);
        }
        Ok(self.shuffled_source.as_deref().unwrap())
    }

    fn window_ids(&mut self, window: &mut SourceWindow, gap: usize) -> Result<Vec<String>> {
        window.start = gap.saturating_sub(BEHIND);
        let end = gap + AHEAD;
        let range = window.start..end + 1;
        let mut ids = if let Some(seed) = window.seed {
            self.shuffled_ids(window, seed)?
                .iter()
                .skip(range.start)
                .take(range.len())
                .cloned()
                .collect()
        } else {
            self.source_ids(&window.source, range)?
        };
        let limit = end - window.start;
        window.has_more = ids.len() > limit;
        ids.truncate(limit);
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
            has_more: false,
            seed: shuffle.then(rand::random),
            first,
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
                .filter(|(_, song)| *song == id)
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
    pub(super) fn refresh_source(&mut self, force: bool) -> Result<()> {
        if !force && !self.queue.needs_window() {
            return Ok(());
        }
        let Some(mut window) = self.queue.window.clone() else {
            return Ok(());
        };
        let mut gap = self.queue.source_gap();
        if force {
            self.shuffled_source = None;
            if let SourceRef::Playlist(id) = &window.source
                && let Some(p) = self.playlists.iter().find(|p| &p.id == id)
            {
                self.queue.source_name = p.name.clone();
            }
            if let Some(anchor) = self.queue.anchor().map(|o| o.id.clone()) {
                gap = self
                    .anchor_index(&window, gap - 1, &anchor)?
                    .map_or(gap - 1, |i| i + 1);
            }
        }
        let ids = self.window_ids(&mut window, gap)?;
        self.queue.replace_window(window, ids, gap);
        if force {
            self.prefetch()?;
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
        self.queue.replace_window(window, ids, gap);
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
            let key = s.queue.upcoming().next().unwrap().key;
            assert!(s.queue.advance());
            s.refresh_source(false)?;
            let current = s.queue.current.as_ref().unwrap();
            assert_eq!(current.key, key);
            assert_eq!(current.id, format!("{i:04}"));
            assert!(s.queue.upcoming().count() <= AHEAD);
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
        s.queue.enqueue(vec!["manual".into()]);
        assert!(s.queue.advance());
        let next = s.queue.upcoming().cloned().collect::<Vec<_>>();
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
                .take(next.len())
                .cloned()
                .collect::<Vec<_>>(),
            next
        );
        s.shuffle_source(false)?;
        assert_eq!(s.queue.upcoming().next().unwrap().id, "0401");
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
        assert_eq!(s.queue.upcoming().next().unwrap().id, "c");
        Ok(())
    }
}
