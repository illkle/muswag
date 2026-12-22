//! Catalog and playlist refreshes run independently and publish their own results.
use super::*;

impl State {
    pub(super) fn library(&mut self) -> Result<()> {
        self.search.invalidate();
        self.queue_keys = Arc::default();
        self.song_count = None;
        let artists = self.db.artists()?.into_iter().map(Item::portrait).collect();
        self.refresh_playlists(self.db.playlists()?.into())?;
        self.emit(Event::Library(
            self.playlists.clone(),
            artists,
            self.db.pending()?,
        ));
        Ok(())
    }
    fn refresh_playlists(&mut self, playlists: Arc<[Playlist]>) -> Result<()> {
        self.playlists = playlists;
        self.layouts.clear();
        self.schedule_edits()
    }
    pub(super) fn playlists(&mut self) -> Result<()> {
        let playlists = self.db.playlists()?;
        let changed = match self.queue.window.as_ref().map(|w| &w.source) {
            Some(SourceRef::Playlist(id)) => {
                self.playlists.iter().find(|p| &p.id == id)
                    != playlists.iter().find(|p| &p.id == id)
            }
            _ => false,
        };
        if changed {
            self.prepare_source_change()?;
        }
        self.refresh_playlists(playlists.into())?;
        if changed {
            self.refresh_source(true)?;
            self.persist()?;
            self.transport()?;
        }
        self.emit(Event::Playlists(self.playlists.clone(), self.db.pending()?));
        Ok(())
    }
    pub(super) fn sync_due(&self) -> Result<bool> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        Ok(self.prefs.interval > 0
            && now.saturating_sub(self.last_sync) / 60 >= self.prefs.interval)
    }
    pub(super) fn sync(&mut self) -> Result<()> {
        if self.busy || self.writes.running.is_some() {
            return Ok(());
        }
        let client = self.client()?;
        self.prepare_source_change()?;
        let mut writer = self.db.sync_connection()?;
        self.busy = true;
        self.sync_playlists()?;
        self.emit(Event::Status("Checking library…".into()));
        let (tx, events) = (self.tx.clone(), self.events.clone());
        thread::spawn(move || {
            let result = writer.sync_from(&client, |s| {
                let _ = events.try_send(Event::Status(s));
            });
            let _ = tx.try_send(Request::Synced(result));
        });
        Ok(())
    }
    pub(super) fn sync_playlists(&mut self) -> Result<()> {
        if self.reading_playlists || self.writes.running.is_some() {
            return Ok(());
        }
        let client = self.client()?;
        self.reading_playlists = true;
        if !self.busy {
            self.emit(Event::Status("Reading playlists…".into()));
        }
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.try_send(Request::PlaylistsRefreshed(client.playlists()));
        });
        Ok(())
    }
    pub(super) fn playlists_refreshed(&mut self, remote: Result<Vec<Playlist>>) -> Result<()> {
        self.reading_playlists = false;
        if !self.busy {
            self.emit(Event::Status(String::new()));
        }
        self.db.replace_playlists(&remote?)?;
        self.playlists()
    }
    pub(super) fn synced(&mut self, result: Result<bool>) -> Result<()> {
        self.busy = false;
        self.emit(Event::Status(if self.reading_playlists {
            "Reading playlists…".into()
        } else {
            String::new()
        }));
        let changed = result?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        self.db.save("synced_at", &now)?;
        self.last_sync = now;
        self.emit(Event::SyncedAt(now));
        if changed {
            self.emit(Event::AlbumArt(self.db.album_art()?));
            self.library()?;
            self.refresh_source(true)?;
            self.persist()?;
            self.transport()?;
        }
        Ok(())
    }
}
