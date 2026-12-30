//! Catalog and playlist refreshes run independently and publish their own results.
use super::*;

impl State {
    pub(super) fn library(&mut self) -> Result<()> {
        self.search.invalidate(&self.db);
        self.queue_keys = Arc::default();
        self.song_count = None;
        self.song_cursor = None;
        let artists = self.db.artists()?.into_iter().map(Item::portrait).collect();
        let (playlists, edits) = self.db.playlist_view()?;
        self.layouts.clear();
        self.playlists = playlists.into();
        self.schedule_edits()?;
        self.emit(Event::Library(self.playlists.clone(), artists, edits));
        Ok(())
    }
    pub(super) fn playlists(&mut self) -> Result<()> {
        let (playlists, edits) = self.db.playlist_view()?;
        // A playlist-only refresh cannot change track availability or duration.
        // Preserve the computed layout and frozen draw order for metadata edits.
        let mut order_changed = false;
        let mut renamed = false;
        if !self.layouts.is_empty()
            || matches!(
                self.queue.window.as_ref().map(|w| &w.source),
                Some(SourceRef::Playlist(_))
            )
        {
            let old: HashMap<_, _> = self.playlists.iter().map(|p| (&p.id, p)).collect();
            let new: HashMap<_, _> = playlists.iter().map(|p| (&p.id, p)).collect();
            let same_tracks = |id: &String| {
                old.get(id)
                    .zip(new.get(id))
                    .is_some_and(|(a, b)| a.songs == b.songs)
            };
            self.layouts.retain(|id, _| same_tracks(id));
            if let Some(SourceRef::Playlist(id)) = self.queue.window.as_ref().map(|w| &w.source) {
                order_changed = !same_tracks(id) && (old.contains_key(id) || new.contains_key(id));
                if let Some(p) = new.get(id)
                    && self.queue.source_name != p.name
                {
                    self.queue.source_name.clone_from(&p.name);
                    renamed = true;
                }
            }
        }
        self.playlists = playlists.into();
        self.schedule_edits()?;
        if order_changed {
            self.refresh_playlist_source()?;
        }
        if order_changed || renamed {
            self.persist()?;
            self.transport()?;
        }
        self.emit(Event::Playlists(self.playlists.clone(), edits));
        Ok(())
    }
    pub(super) fn sync_due(&self) -> Result<bool> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        Ok(self.prefs.interval > 0
            && now.saturating_sub(self.last_sync) / 60 >= self.prefs.interval)
    }
    pub(super) fn sync(&mut self, force: bool) -> Result<()> {
        if self.busy || self.writes.running.is_some() {
            return Ok(());
        }
        let client = self.client()?;
        let mut writer = self.db.sync_connection()?;
        self.emit(Event::CatalogStarted { force });
        let (tx, events) = (self.tx.clone(), self.events.clone());
        background("catalog-sync", move || {
            let result = writer.sync_catalog_with_progress(&client, force, |stage| {
                let _ = events.try_send(Event::CatalogProgress(stage));
            });
            let _ = tx.try_send(Request::Synced(result));
        })?;
        self.busy = true;
        // The catalog job is already running, even if the second job cannot start.
        if let Err(error) = self.sync_playlists() {
            self.emit(Event::PlaylistsFinished(Err(format!("{error:#}"))));
        }
        Ok(())
    }
    pub(super) fn sync_playlists(&mut self) -> Result<()> {
        if self.reading_playlists || self.writes.running.is_some() {
            return Ok(());
        }
        let client = self.client()?;
        self.emit(Event::PlaylistsStarted);
        let tx = self.tx.clone();
        background("playlists-refresh", move || {
            let _ = tx.try_send(Request::PlaylistsRefreshed(client.playlists()));
        })?;
        self.reading_playlists = true;
        Ok(())
    }
    pub(super) fn playlists_refreshed(&mut self, remote: Result<Vec<Playlist>>) -> Result<()> {
        self.reading_playlists = false;
        self.db.replace_playlists(&remote?)?;
        self.playlists()?;
        self.emit(Event::PlaylistsFinished(Ok(())));
        Ok(())
    }
    pub(super) fn synced(&mut self, result: Result<bool>) -> Result<()> {
        self.busy = false;
        let changed = result?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        self.db.save("synced_at", &now)?;
        self.last_sync = now;
        self.publish_stats(self.db.counts()?)?;
        self.emit(Event::SyncedAt(now));
        if changed {
            self.emit(Event::AlbumArt(self.db.album_art()?));
            self.library()?;
            self.refresh_source(true)?;
            self.persist()?;
            self.transport()?;
        }
        self.emit(Event::CatalogFinished(Ok(())));
        Ok(())
    }
}
