//! Apply worker replies on the UI thread and return images released by the model.
use super::*;

impl<I> Model<I> {
    pub fn update(&mut self, event: Event, make: impl FnOnce(RgbaImage) -> I) -> Vec<I> {
        let mut removed = vec![];
        match event {
            Event::MeterAvailable(available) => self.meter_available = available,
            Event::EnginePath(path) => self.prefs.mpv_path = path,
            Event::Installers(options) => {
                self.installers = options;
                self.installer = 0;
                self.copied_install = false;
            }
            Event::Engine(value) => {
                self.engine = value.map(|r| r.map_err(|e| e.to_string()));
                if matches!(self.engine, Some(Ok(_)))
                    && !self.url.is_empty()
                    && !self.prefs.setup_done
                {
                    self.prefs.setup_done = true;
                }
                if matches!(self.engine, Some(Err(_)))
                    && !self.url.is_empty()
                    && !self.prefs.setup_done
                    && self.dialog.is_none()
                    && self.settings.is_none()
                {
                    self.dialog = Some(Dialog::Setup);
                }
            }
            Event::Volume(n, muted) => {
                self.volume = n as f32 / 100.;
                self.muted = muted;
            }
            Event::ServerChecked(id, reachable) if id == self.server_probe => {
                self.server_reachable = Some(reachable);
            }
            Event::SyncedAt(time) => self.synced_at = time,
            Event::Preferences(p) => {
                self.prefs = p;
                #[cfg(feature = "snap")]
                if std::env::var("MUSWAG_QUEUE").as_deref() == Ok("1") {
                    self.prefs.queue_open = true;
                }
            }
            Event::PlaylistAppended(_) | Event::RemovalFeedback(..) => (),
            Event::PlaylistRenamed(old, new) => self.rename_playlist(old, new),
            Event::PlaylistIssues(issues, oldest) => {
                self.playlist_issues = issues;
                self.oldest_playlist_edit = oldest;
            }
            Event::LoggingOut(active) => self.logging_out = active,
            Event::Stats(counts, home) => {
                for (kind, values) in counts {
                    self.counts.entry(kind).or_default().extend(values);
                }
                self.home = home;
            }
            Event::StarChanged(kind, id, wanted) => {
                if let Some(map) = self.star_intents.get_mut(&kind)
                    && let Some((_, count)) = map.get_mut(&id)
                {
                    *count -= 1;
                    if *count == 0 {
                        map.remove(&id);
                    }
                }
                let ids = self.stars.entry(kind).or_default();
                if wanted {
                    ids.insert(id);
                } else {
                    ids.remove(&id);
                }
                self.invalidate_favorites(kind == Media::Artist);
            }
            Event::Stars(stars) => {
                self.stars = stars;
                self.invalidate_favorites(true);
            }
            Event::StarBatch(changes) => {
                let artists = changes.iter().any(|(kind, ..)| *kind == Media::Artist);
                for (kind, id, wanted) in changes {
                    let ids = self.stars.entry(kind).or_default();
                    if wanted {
                        ids.insert(id);
                    } else {
                        ids.remove(&id);
                    }
                }
                // A changed star timestamp also changes the position of a row.
                self.invalidate_favorites(artists);
            }
            Event::FavoriteArtists(session, artists) if self.session == session => {
                self.favorite_artists = artists;
                if self.view.library_filter() == Some((Media::Artist, true)) {
                    let target = self.resolve_artist(&self.view, true);
                    if self.view != target {
                        self.show(target);
                        if let View::Discography { id, name, .. } = &self.view {
                            // Membership already came from the shared favorites read.
                            self.send(Request::OpenPersonal(
                                View::Artist {
                                    id: id.clone(),
                                    name: name.clone(),
                                },
                                false,
                            ));
                        }
                    }
                }
            }
            Event::PersonalPending(pending) => self.personal_pending = pending,
            Event::PersonalError(r) => {
                self.failures.insert(r);
            }
            Event::AlbumUpdated {
                id,
                cover,
                moved_from,
            } => {
                self.failed.remove(&cover);
                self.album_art.insert(id.clone(), cover);
                let affected = |view: &View| match view {
                    View::Album { id: other, .. } => other == &id || moved_from.contains(other),
                    View::Home | View::Artists { .. } => false,
                    _ => true,
                };
                self.recent.retain(|(v, _)| !affected(v));
                if affected(&self.view) {
                    self.keep_search_selection();
                    self.show(self.view.clone());
                    self.scroll = None;
                }
                if self.search.focused && !self.search.text.is_empty() {
                    self.send(Request::Search(self.search.text.clone()));
                }
            }
            Event::TrackAvailability => {
                self.recent
                    .retain(|(v, _)| !matches!(v, View::Playlist { .. }));
                if matches!(self.view, View::Playlist { .. }) {
                    self.show(self.view.clone());
                    self.scroll = None;
                }
            }
            Event::ArtistUpdated(id) => {
                let matches_artist = |v: &View| matches!(v,View::Artist{id:key,..} if key==&id);
                self.recent.retain(|(v, _)| !matches_artist(v));
                if matches_artist(&self.view) {
                    self.show(self.view.clone());
                }
            }
            Event::PersonalReady(r) => {
                self.failures.remove(&r);
            }
            Event::Features(features) => self.playlist_comments = features.playlist_comments,
            Event::Session(url, user) => return self.start_session(url, user),
            Event::AlbumArt(map) => {
                self.album_art = map;
                self.failed.clear();
            }
            Event::Library(playlists, artists, edits) => {
                self.artists = artists;
                if !self.favorite_artists.is_empty() {
                    self.send(Request::FavoriteArtists(self.session));
                }
                self.update_playlists(playlists, edits, true, None);
                // Let Rune finish creating the window before the background
                // reader competes with it for CPU and disk bandwidth.
                if self.synced_at > 0 && !self.url.is_empty() {
                    self.send(Request::PrepareSearch);
                }
            }
            Event::Playlists(playlists, edits, placement) => {
                let range = placement
                    .filter(|(edit, _)| *edit == self.playlist_edit)
                    .map(|(_, r)| r);
                self.update_playlists(playlists, edits, false, range);
            }
            Event::InsertQueued(generation, gap, songs) if generation == self.generation => {
                self.act(Action::InsertSongs(gap, songs))
            }
            Event::QueuePage(keys, start, rows) if Arc::ptr_eq(&keys, &self.queue_keys) => {
                self.queue_pages.insert(start, rows);
            }
            Event::Transport(t) => self.update_transport(*t),
            Event::Unplayable(id, failed) => {
                if failed {
                    self.unplayable.insert(id);
                } else {
                    self.unplayable.remove(&id);
                }
            }
            Event::SeekHandled(key) if self.now.as_ref().is_some_and(|it| it.key == key) => {
                self.seek_handled();
            }
            Event::Position(p, _) => self.pos = p,
            Event::Player(u) => self.update_player(u),
            Event::CatalogStarted { force } => self.start_catalog(force),
            Event::CatalogProgress(stage) => {
                if let Some(catalog) = &mut self.sync.catalog {
                    catalog.stage = Some(stage);
                    self.progress = stage.to_string();
                }
            }
            Event::PlaylistsStarted => {
                self.sync.playlists = true;
                self.sync.playlist_error = None;
                if self.sync.catalog.is_none() {
                    self.progress = "Reading playlists…".into();
                }
            }
            Event::CatalogFinished(result) => {
                self.sync.catalog = None;
                self.sync.catalog_error = result.err();
                self.progress = if self.sync.playlists {
                    "Reading playlists…".into()
                } else {
                    String::new()
                };
                if self.settings.is_none()
                    && let Some(error) = &self.sync.catalog_error
                {
                    self.error.clone_from(error);
                }
            }
            Event::PlaylistsFinished(result) => {
                self.sync.playlists = false;
                self.sync.playlist_error = result.err();
                if self.sync.catalog.is_none() {
                    self.progress.clear();
                }
                if self.settings.is_none()
                    && let Some(error) = &self.sync.playlist_error
                {
                    self.error.clone_from(error);
                }
            }
            Event::Status(s) => self.progress = s,
            Event::Results(q, hits) => self.search.set(q, hits),
            Event::Page(g, start, data) if self.generation == g => {
                self.set_page(start, *data);
            }
            Event::Jump(g, i) if self.find_id == g && i < self.total => {
                self.selected.select(i, false, false);
                self.scroll = Some(i)
            }
            Event::Skipped(key) if key.session == self.session => {
                self.waiting.get_mut().remove(&key.id);
            }
            Event::AudioCacheWarning(warning) => {
                if self.audio_cache_warning != warning {
                    if self.error.is_empty()
                        || self.audio_cache_warning.as_ref() == Some(&self.error)
                    {
                        self.error = warning.clone().unwrap_or_default();
                    }
                    self.audio_cache_warning = warning;
                }
            }
            Event::CoversCleared(session, success) if session == self.session => {
                if !success && self.settings.is_none() {
                    self.error = "Some cached covers could not be removed.".into();
                }
                self.cover_cache = if success {
                    CoverCache::Cleared
                } else {
                    CoverCache::Failed
                };
                let released = self.reset_art();
                // Resetting the artwork epoch also invalidates any artist
                // index request in flight for the current account.
                self.send(Request::FavoriteArtists(self.session));
                return released;
            }
            Event::CachedImage(key, img, remaining) if key.session == self.session => {
                if !remaining.is_zero() {
                    self.waiting.get_mut().remove(&key.id);
                }
                removed.extend(self.cache_image(key, make(img), remaining));
            }
            Event::Image(key, img) if key.session == self.session => {
                self.waiting.get_mut().remove(&key.id);
                if let Some(img) = img {
                    removed.extend(self.cache_image(key, make(img), covers::LIFETIME));
                } else {
                    self.failed.insert(key.id, Instant::now());
                }
            }
            Event::ReadFailed(key, error) => {
                match key {
                    ReadKey::Library(generation, start)
                        if generation == self.generation
                            && self.pages.fail(PageSlot::Rows(start)) =>
                    {
                        if start == 0 {
                            self.loading = false;
                        }
                    }
                    ReadKey::Queue(keys, slot)
                        if Arc::ptr_eq(&keys, &self.queue_keys) && self.queue_pages.fail(slot) => {}
                    _ => return removed,
                }
                self.error = error;
            }
            Event::Error(e) => {
                if !self.online {
                    self.loading = false;
                }
                self.error = e;
                if !self.sync.active() {
                    self.progress.clear();
                }
            }

            // Ignore late replies from a previous view, session or playback order.
            Event::InsertQueued(..)
            | Event::QueuePage(..)
            | Event::FavoriteArtists(..)
            | Event::SeekHandled(_)
            | Event::Page(..)
            | Event::Jump(..)
            | Event::Skipped(_)
            | Event::CachedImage(..)
            | Event::CoversCleared(..)
            | Event::ServerChecked(..)
            | Event::Image(..) => (),
        }
        removed
    }

    fn cache_image(&mut self, key: Art, image: I, remaining: Duration) -> Option<I> {
        self.failed.remove(&key.id);
        self.art
            .insert(
                key.id,
                covers::Cached {
                    side: key.side,
                    image,
                    expires: Instant::now() + remaining,
                    last_seen: self.frame.into(),
                },
            )
            .map(|old| old.image)
    }

    fn reset_art(&mut self) -> Vec<I> {
        self.session += 1;
        self.failed.clear();
        for (_, priority) in self.waiting.get_mut().drain() {
            priority.store(0, std::sync::atomic::Ordering::Relaxed);
        }
        self.art.drain().map(|(_, i)| i.image).collect()
    }

    fn start_session(&mut self, url: String, user: String) -> Vec<I> {
        self.personal_pending = Default::default();
        self.oldest_playlist_edit = None;
        self.pending_changes.clear();
        self.stars.clear();
        self.star_intents.clear();
        self.counts.clear();
        self.home = Default::default();
        self.favorite_artists.clear();
        self.song_order = SongOrder::default();
        self.favorite_date_descending = None;
        self.failures.clear();
        self.playlist_comments = true;
        self.unplayable.clear();
        self.playlist_issues.clear();
        self.logging_out = false;
        self.cover_cache = CoverCache::Idle;
        self.audio_cache_warning = None;
        self.sync = SyncState::default();
        self.recent.clear();
        // On startup the first page was already requested before Session.
        if self.online {
            self.pages.clear();
        }
        self.online = true;
        self.server_probe += 1;
        self.server_reachable = None;
        self.error.clear();
        self.progress.clear();
        self.server = url
            .split_once("://")
            .map_or(&*url, |(_, v)| v)
            .split('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        if let Some((host, port)) = self.server.rsplit_once(':')
            && port.parse::<u16>().is_ok()
        {
            self.server = host.to_string()
        }
        self.now = None;
        self.playlist_row = None;
        self.playing_row = None;
        self.pending_seek = None;
        self.download = None;
        self.buffered.clear();
        self.cache_fill = None;
        self.duration = 0.;
        self.url = url;
        self.username = user;
        self.dialog = None;
        self.settings = None;
        self.form = Form::default();
        if self.url.is_empty() {
            self.act(Action::SignIn)
        } else if !self.prefs.setup_done && matches!(self.engine, Some(Ok(_))) {
            self.prefs.setup_done = true;
        } else if !self.prefs.setup_done && matches!(self.engine, Some(Err(_))) {
            self.dialog = Some(Dialog::Setup);
        }
        if self.url.is_empty() {
            self.view = View::songs();
        }
        self.back.clear();
        self.forward.clear();
        self.search = Search::default();
        self.reveal_song = None;
        self.album_art.clear();
        self.reset_art()
    }
}
