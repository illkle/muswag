//! Account changes, restored playback state and preferences.
use super::*;

impl State {
    pub(super) fn client(&self) -> Result<Client> {
        self.client.clone().context("Please sign in")
    }
    fn resize_cache(&self, mb: u32) {
        let Some(cache) = &self.audio else { return };
        let result = if self.client.is_some() {
            cache.resize(u64::from(mb) * 1_000_000)
        } else {
            cache.clear()
        };
        if result.is_err() {
            self.emit(Event::Error("Could not resize the audio cache".into()));
        }
    }
    pub(super) fn restore(&mut self) -> Result<()> {
        self.writes = Default::default();
        self.player = None;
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
        self.resize_cache(prefs.audio_cache_mb);
        self.prefs = prefs.clone();
        self.emit(Event::Preferences(prefs));
        self.queue = self.db.load_queue()?;
        self.shuffled_source = None;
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
        if let Some(client) = self.client.clone() {
            if let Some(features) = self.db.load("server_features")? {
                self.emit(Event::Features(features));
            } else {
                // Older profiles and imported logins have no cached handshake.
                let tx = self.tx.clone();
                thread::spawn(move || {
                    if let Ok(features) = client.server_features() {
                        let _ = tx.try_send(Request::Features(
                            client.credentials().url.clone(),
                            features,
                        ));
                    }
                });
            }
        }
        self.emit(Event::AlbumArt(self.db.album_art()?));
        self.restore_personal()?;
        self.library()?;
        // Use the persisted source window on startup. Rebuilding a shuffled
        // library is only necessary at the boundary or on a catalog change.
        self.refresh_source(false)?;
        self.transport()?;
        if self.client.is_some() && (self.last_sync == 0 || self.sync_due()?) {
            self.sync()?
        }
        Ok(())
    }
    pub(super) fn persist(&mut self) -> Result<()> {
        self.db.save_playback(
            &mut self.queue,
            self.position,
            (self.volume, self.muted),
            Some(&self.personal.clock),
        )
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
        self.emit(Event::Status("Checking login…".into()));
        if let Some(old) = &self.client {
            let a = old.credentials();
            let b = client.credentials();
            ensure!(
                a.username == b.username && a.url == b.url,
                "Sign out before switching accounts"
            );
        }
        self.busy = true;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.try_send(Request::LoginChecked(
                client.server_features().map(|features| (client, features)),
            ));
        });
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
            !self.personal_busy(),
            "Wait for favorite changes and listens to finish"
        );
        ensure!(
            !self.busy && !self.reading_playlists && self.writes.running.is_none(),
            "Please wait for sync to finish"
        );
        self.db.logout_all(&expected, &pending)?;
        self.db.save("preferences", &self.prefs)?;
        self.restore()
    }
}
