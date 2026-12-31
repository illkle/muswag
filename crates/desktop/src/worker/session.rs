//! Account changes, restored playback state and preferences.
use super::*;

#[derive(Default)]
pub(super) struct CacheMaintenance {
    pub unopened: Option<PathBuf>,
    retry_queued: bool,
    delay: u64,
}

impl State {
    pub(super) fn client(&self) -> Result<Client> {
        self.client.clone().context("Please sign in")
    }
    fn apply_cache_limit(&mut self, mb: u32) -> Result<()> {
        if let Some(root) = &self.cache.unopened {
            // A streaming-only listener may still be serving the current song.
            if self.source.is_none()
                && let Ok(cache) = audio::AudioCache::open(root)
            {
                self.audio = Some(cache);
                self.cache.unopened = None;
            } else if self.client.is_none() {
                if let Some(streaming) = &self.audio {
                    streaming.clear()?;
                }
                return audio::AudioCache::clear_unavailable(root);
            } else {
                bail!("Audio cache unavailable");
            }
        }
        let Some(cache) = &self.audio else {
            return Ok(());
        };
        if self.client.is_some() {
            cache.resize(u64::from(mb) * 1_000_000)
        } else {
            cache.clear()
        }
    }

    fn resize_cache(&mut self, mb: u32) {
        let Err(error) = self.apply_cache_limit(mb) else {
            if self.cache.delay > 0 {
                self.emit(Event::AudioCacheWarning(None));
                self.cache.delay = 0;
            }
            return;
        };
        let message = if let Some(audio::PendingRemoval(count)) = error.downcast_ref() {
            let prefix = if self.client.is_none() {
                "Signed out. "
            } else {
                ""
            };
            let files = if *count == 1 { "file" } else { "files" };
            format!("{prefix}Could not remove {count} audio {files}. Retrying…")
        } else if self.client.is_none() {
            "Signed out. Could not clear the audio cache. Retrying…".into()
        } else if self.cache.unopened.is_some() {
            "Audio cache unavailable. Playing without disk storage.".into()
        } else {
            "Could not resize the audio cache. Retrying…".into()
        };
        self.emit(Event::AudioCacheWarning(Some(message)));
        self.cache.delay = self.cache.delay.max(1);
        if !self.cache.retry_queued {
            let delay = Duration::from_secs(self.cache.delay);
            let tx = self.tx.downgrade();
            self.cache.retry_queued = background("audio-cache-retry", move || {
                thread::sleep(delay);
                if let Some(tx) = tx.upgrade() {
                    let _ = tx.try_send(Request::RetryAudioCache { timer: true });
                }
            })
            .is_ok();
        }
    }

    pub(super) fn retry_cache(&mut self, timer: bool) {
        if timer {
            self.cache.retry_queued = false;
            self.cache.delay = (self.cache.delay * 2).min(60);
        }
        // A sign-in or another edit can happen before the timer fires.
        // Re-evaluate the current policy and the live cache index.
        if self.cache.delay > 0 {
            self.resize_cache(self.prefs.audio_cache_mb);
        }
    }
    pub(super) fn restore(&mut self) -> Result<()> {
        // Do not expose a half-restored session or start background writes if
        // a later read fails. Only an opened session accepts user commands.
        let (buffer, initial) = unbounded();
        let events = std::mem::replace(&mut self.events, buffer);
        let loaded = self.restore_local();
        self.events = events;
        loaded?;
        while let Ok(event) = initial.try_recv() {
            self.emit(event);
        }
        // A failed refresh must not stop an otherwise usable local session.
        if self.client.is_some() {
            if let Err(error) = self.resume_personal() {
                self.emit(Event::Error(format!("{error:#}")));
            }
            if let Err(error) = self.sync_if_due() {
                self.emit(Event::catalog_failed(error));
            }
        }
        Ok(())
    }

    fn sync_if_due(&mut self) -> Result<()> {
        if self.last_sync == 0 || self.sync_due()? {
            self.sync(false)?;
        }
        Ok(())
    }

    fn restore_local(&mut self) -> Result<()> {
        self.writes = Default::default();
        self.removals.clear();
        self.player = None;
        #[cfg(windows)]
        {
            self.media = None;
        }
        self.source = None;
        self.preloads.clear();
        self.prefetched = None;
        self.buffering = false;
        self.recovering = false;
        self.attempt = Default::default();
        self.seek = Default::default();
        self.playing = false;
        self.session += 1;
        self.client = self.db.credentials()?.map(Client::new).transpose()?;
        let mut prefs: Preferences = self.db.load("preferences")?;
        if self.client.is_some() && self.engine.is_some() && !prefs.setup_done {
            prefs.setup_done = true;
            self.db.save("preferences", &prefs)?;
        }
        self.last_sync = self.db.load("synced_at")?;
        self.emit(Event::SyncedAt(self.last_sync));
        self.prefs = prefs.clone();
        self.emit(Event::Preferences(prefs));
        self.queue = self.db.load_queue()?;
        self.position = self.db.load("position")?;
        (self.volume, self.muted) = self
            .db
            .load::<Option<(u8, bool)>>("volume")?
            .unwrap_or((70, false));
        // The UI owns volume after restore. A queued transport snapshot must
        // never pull a moving slider back to an earlier value.
        self.emit(Event::Volume(self.volume, self.muted));
        let account = self.client.as_ref().map(|c| c.credentials());
        self.emit(Event::Session(
            account.map(|a| a.url.clone()).unwrap_or_default(),
            account.map(|a| a.username.clone()).unwrap_or_default(),
        ));
        self.emit(Event::AlbumArt(self.db.album_art()?));
        self.restore_personal()?;
        self.library()?;
        // Use the persisted source window on startup. Rebuilding a shuffled
        // library is only necessary at the boundary or on a catalog change.
        self.refresh_source(false)?;
        self.transport()?;
        self.resize_cache(self.prefs.audio_cache_mb);
        if let Some(client) = self.client.clone() {
            if let Some(features) = self.db.load("server_features")? {
                self.emit(Event::Features(features));
            } else {
                // Older profiles and imported logins have no cached handshake.
                let tx = self.tx.clone();
                if let Err(error) = background("server-features", move || {
                    if let Ok(features) = client.server_features() {
                        let _ = tx.try_send(Request::Features(
                            client.credentials().url.clone(),
                            features,
                        ));
                    }
                }) {
                    self.emit(Event::Error(format!("{error:#}")));
                }
            }
        }
        Ok(())
    }
    pub(super) fn persist(&mut self) -> Result<()> {
        if self.defer_checkpoint() {
            return Ok(());
        }
        let staged = self
            .queue
            .window
            .as_ref()
            .and_then(|w| w.staged_ids().cloned());
        self.db.save_playback(
            &mut self.queue,
            self.position,
            (self.volume, self.muted),
            Some(&self.personal.clock),
        )?;
        if let Some(ids) = staged
            && let Some(w) = &self.queue.window
        {
            for entry in &mut self.removals {
                if let undo::Removal::Queue(removal) = entry {
                    removal.checkpoint(&ids, w.snapshot());
                }
            }
        }
        Ok(())
    }
    pub(super) fn save_preferences(&mut self, mut p: Preferences) -> Result<()> {
        // A theme or layout change may have crossed a probe in flight.
        // Only discovery writes the validated player path.
        p.mpv_path.clone_from(&self.prefs.mpv_path);
        p.setup_done |= self.prefs.setup_done;
        let reset = self.prefs.audio_device != p.audio_device;
        self.db.save("preferences", &p)?;
        if self.prefs.audio_cache_mb != p.audio_cache_mb {
            self.resize_cache(p.audio_cache_mb);
        }
        self.prefs = p;
        if reset {
            self.restart_player()?;
        }
        Ok(())
    }
    pub(super) fn login(&mut self, auth: Credentials) -> Result<()> {
        ensure!(
            self.writes.running.is_none(),
            "Wait for playlist sync to finish"
        );
        ensure!(
            !self.busy && !self.reading_playlists,
            "Please wait for sync to finish"
        );
        let client = Client::new(auth)?;
        if let Some(old) = &self.client {
            let a = old.credentials();
            let b = client.credentials();
            ensure!(
                a.username == b.username && a.url == b.url,
                "Sign out before switching accounts"
            );
        }
        self.emit(Event::Status("Checking login…".into()));
        let tx = self.tx.clone();
        background("check-login", move || {
            let _ = tx.try_send(Request::LoginChecked(
                client.server_features().map(|features| (client, features)),
            ));
        })?;
        self.busy = true;
        Ok(())
    }
    pub(super) fn login_checked(&mut self, result: Result<(Client, ServerFeatures)>) -> Result<()> {
        self.busy = false;
        let (client, features) = result?;
        self.db.login(client.credentials())?;
        self.db.save("server_features", &features)?;
        self.db.save("synced_at", &0_u64)?;
        self.restore()
    }
    pub(super) fn save_features(&mut self, url: String, features: ServerFeatures) -> Result<()> {
        if self
            .client
            .as_ref()
            .is_some_and(|c| c.credentials().url == url)
        {
            self.db.save("server_features", &features)?;
            self.emit(Event::Features(features));
        }
        Ok(())
    }
    pub(super) fn logout(&mut self, expected: Vec<Change>) -> Result<()> {
        self.logout_all(expected, Default::default())
    }
    pub(super) fn logout_all(
        &mut self,
        expected: Vec<Change>,
        pending: muswag_library::personal::Pending,
    ) -> Result<()> {
        ensure!(
            !self.favorite_edits_busy(),
            "Wait for favorite changes to finish"
        );
        ensure!(
            !self.busy && !self.reading_playlists && self.writes.running.is_none(),
            "Please wait for sync to finish"
        );
        if let Err(error) = self.db.logout_all(&expected, &pending) {
            // A stale confirmation must present the latest snapshot on the next click.
            self.emit(Event::PersonalPending(self.db.personal_pending()?));
            self.playlists()?;
            return Err(error);
        }
        self.db.save("preferences", &self.prefs)?;
        self.restore()
    }
}
