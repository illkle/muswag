//! Bound and coalesce page reads, serialize account writes and deliver
//! committed changes to the UI only for the active account.
use super::*;
use muswag_library::personal::{self as api, Media, Resource};
use std::collections::{HashSet, VecDeque};
use std::sync::mpsc;

pub enum Message {
    Read {
        resource: Resource,
        listen_revision: u64,
        version: i64,
        received_at: i64,
        result: Result<api::Update>,
    },
    Favorites(u64, Result<api::Applied>),
    Star(api::Edit, Result<()>),
    Submitted(i64),
    ListenProbe(bool),
}

pub(super) struct PendingListen {
    id: String,
    key: u64,
    started: i64,
    heard: f64,
}

// Keep the reply available independently of the worker wakeup. A quit can
// overtake that wakeup, even after the server has already replied.
struct Submission {
    seq: i64,
    reply: mpsc::Receiver<Result<(), api::ListenFailure>>,
}

#[derive(Default)]
pub(super) struct Personal {
    pub(super) epoch: u64,
    favorite_albums: Option<FavoriteIndex>,
    favorite_songs: Option<FavoriteIndex>,
    running: HashSet<Resource>,
    waiting: VecDeque<Resource>,
    pub(super) selections: Vec<(Resource, selection::Selection)>,
    retry_stars: bool,
    listen_revision: u64,
    stats_revision: u64,
    writing: bool,
    submitting: Option<Submission>,
    listens_paused: bool,
    probing: bool,
    reconcile: bool,
    pub(super) clock: Clock,
}

impl View {
    pub(super) fn favorite_order(&self, albums: AlbumOrder) -> Option<(Media, FavoriteOrder)> {
        match self {
            View::Albums { favorites: true } => Some((Media::Album, FavoriteOrder::Albums(albums))),
            View::Songs(SongList::Favorites(order)) => {
                Some((Media::Song, FavoriteOrder::Songs(*order)))
            }
            View::Songs(SongList::ByDateAdded { descending }) => Some((
                Media::Song,
                FavoriteOrder::SongsByDate {
                    descending: *descending,
                },
            )),
            _ => None,
        }
    }
}

impl Personal {
    pub(super) fn filtered(
        &mut self,
        db: &Library,
        order: FavoriteOrder,
    ) -> Result<&FavoriteIndex> {
        let revision = db.filtered_revision()?;
        let cache = match order {
            FavoriteOrder::Songs(_) | FavoriteOrder::SongsByDate { .. } => &mut self.favorite_songs,
            FavoriteOrder::Albums(_) => &mut self.favorite_albums,
        };
        if cache
            .as_ref()
            .is_none_or(|index| !index.matches(order, revision))
        {
            *cache = Some(db.favorite_index(order, revision)?);
        }
        Ok(cache.as_ref().expect("favorite index loaded"))
    }
}

fn millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Clock {
    key: Option<u64>,
    started: i64,
    heard: f64,
    pub(super) duration: f64,
    sent: bool,
    #[serde(skip)]
    last: Option<(Instant, f64)>,
}
impl Clock {
    pub(super) fn break_run(&mut self) {
        self.last = None;
    }
    pub(super) fn duration(&mut self, key: u64, seconds: f64) {
        if self.key != Some(key) {
            *self = Self {
                key: Some(key),
                ..Self::default()
            };
        }
        self.duration = seconds;
    }
    fn tick(&mut self, now: Instant, pos: f64) -> bool {
        if self.sent {
            return false;
        }
        if self.started == 0 {
            self.started = millis();
        }
        if let Some((prev, from)) = self.last.replace((now, pos)) {
            let delta = pos - from;
            let elapsed = now.duration_since(prev).as_secs_f64();
            if delta > 0. && delta <= elapsed + 0.75 {
                self.heard += delta;
            }
        }
        self.duration > 30. && self.heard >= (self.duration / 2.).min(240.)
    }
}

impl State {
    pub(super) fn listen_tick(&mut self, now: Instant, pos: f64) -> Result<()> {
        if !self.playing || self.buffering || self.recovering {
            self.personal.clock.break_run();
            return Ok(());
        }
        let Some(item) = &self.queue.current else {
            return Ok(());
        };
        if self.personal.clock.key != Some(item.key) {
            let duration = self
                .db
                .tracks([&item.id])?
                .first()
                .map_or(0., |s| s.duration);
            self.personal.clock.duration(item.key, duration);
        }
        let clock = &mut self.personal.clock;
        if clock.tick(now, pos) {
            clock.sent = true;
            let listen = PendingListen {
                id: item.id.clone(),
                key: item.key,
                started: clock.started,
                heard: clock.heard,
            };
            if let Some(pending) = &mut self.deferred {
                pending.listens.push(listen);
            } else {
                self.store_listen(listen)?;
            }
        }
        Ok(())
    }

    pub(super) fn store_listen(&mut self, listen: PendingListen) -> Result<()> {
        let clock = &mut self.personal.clock;
        let current = clock.key == Some(listen.key) && clock.started == listen.started;
        let stored = current.then(|| serde_json::to_string(clock)).transpose()?;
        let counts =
            match self
                .db
                .record_listen(&listen.id, listen.started, listen.heard, stored.as_deref())
            {
                Ok(counts) => counts,
                Err(error) => {
                    if current {
                        clock.sent = false;
                    }
                    return Err(error);
                }
            };
        self.publish_stats(counts)?;
        self.retry_listens()
    }
    pub(super) fn publish_stats(&mut self, counts: Counts) -> Result<()> {
        if !counts.is_empty() {
            self.personal.stats_revision += 1;
        }
        let list = |key| -> Result<Vec<Item>> {
            Ok(self
                .db
                .load::<Vec<Record>>(key)?
                .into_iter()
                .map(Item::from)
                .collect())
        };
        self.emit(Event::Stats(counts, [list("recent")?, list("frequent")?]));
        Ok(())
    }
    pub(super) fn restore_personal(&mut self) -> Result<()> {
        self.personal = Personal {
            epoch: self.personal.epoch + 1,
            clock: self.db.load("listen_clock")?,
            ..Default::default()
        };
        if self.client.is_some() {
            self.db.recover_listens()?;
            self.db.begin_personal_session()?;
            self.db.retry_transient()?;
            self.emit(Event::Stars(self.db.stars()?));
            self.publish_stats(self.db.counts()?)?;
            self.personal.reconcile = self.db.next_star()?.is_some();
        }
        Ok(())
    }

    pub(super) fn resume_personal(&mut self) -> Result<()> {
        self.read_personal(Resource::Favorites, self.personal.reconcile)?;
        self.submit_next()?;
        self.pending_personal()
    }

    pub(super) fn favorite_edits_busy(&self) -> bool {
        !self.personal.selections.is_empty()
            || self.personal.writing
            || (self.personal.reconcile
                && (self.personal.running.contains(&Resource::Favorites)
                    || self.personal.waiting.contains(&Resource::Favorites)))
    }
    fn pending_personal(&self) -> Result<()> {
        self.emit(Event::PersonalPending(self.db.personal_pending()?));
        Ok(())
    }
    pub(super) fn resolve_personal(&mut self, issue: api::Issue, retry: bool) -> Result<()> {
        self.db.resolve_issue(&issue, retry)?;
        if retry {
            self.send_star()?;
        } else {
            self.emit(Event::Stars(self.db.stars()?));
        }
        self.pending_personal()
    }
    fn task(&self, job: impl FnOnce(Client) -> Message + Send + 'static) -> Result<()> {
        let client = self.client()?;
        let tx = self.tx.clone();
        let epoch = self.personal.epoch;
        background("personal-sync", move || {
            let _ = tx.try_send(Request::Personal(epoch, job(client)));
        })
    }

    pub(super) fn read_personal(&mut self, r: Resource, force: bool) -> Result<()> {
        let minutes = match &r {
            Resource::Favorites => self.prefs.favorites_minutes,
            Resource::Recent | Resource::Frequent => self.prefs.home_minutes,
            Resource::Artist(_) => self.prefs.artist_minutes,
            Resource::Album(_) => self.prefs.album_minutes,
        };
        if self.client.is_none()
            || self.personal.running.contains(&r)
            || self.personal.waiting.contains(&r)
            || (!force && self.db.fresh(&r, minutes.into(), millis() / 1000)?)
        {
            return Ok(());
        }
        self.personal.waiting.push_back(r);
        self.start_reads()
    }
    fn start_reads(&mut self) -> Result<()> {
        while self.personal.running.len() < 4 {
            let Some(r) = self.personal.waiting.pop_front() else {
                break;
            };
            let version = self.db.favorite_version()?;
            let revision = self.personal.listen_revision;
            if r == Resource::Favorites {
                let mut db = self.db.sync_connection()?;
                let stats_revision = self.personal.stats_revision;
                self.task(move |client| {
                    let result = client.personal(&Resource::Favorites).and_then(|mut data| {
                        data.expected_version = Some(version);
                        db.apply_personal(&Resource::Favorites, data, millis() / 1000)
                    });
                    Message::Favorites(stats_revision, result)
                })?;
            } else {
                let resource = r.clone();
                self.task(move |c| {
                    let result = c.personal(&resource);
                    Message::Read {
                        resource,
                        listen_revision: revision,
                        version,
                        received_at: millis() / 1000,
                        result,
                    }
                })?;
            }
            self.personal.running.insert(r);
        }
        Ok(())
    }
    fn send_star(&mut self) -> Result<()> {
        if self.personal.writing || self.personal.reconcile {
            return Ok(());
        }
        if let Some(edit) = self.db.next_star()? {
            self.task(move |c| {
                let result = c.set_star(edit.kind, &edit.id, edit.wanted);
                Message::Star(edit, result)
            })?;
            self.personal.writing = true;
        }
        Ok(())
    }
    pub(super) fn submit_next(&mut self) -> Result<()> {
        if self.shutting_down
            || self.writes.logout
            || self.personal.listens_paused
            || self.personal.submitting.is_some()
            || self.client.is_none()
        {
            return Ok(());
        }
        if let Some(listen) = self.db.claim_listen()? {
            let seq = listen.seq;
            let (done, reply) = mpsc::channel();
            let start = self.task(move |client| {
                let sent = Instant::now();
                let result = client
                    .scrobble(&listen)
                    .map_err(|error| api::ListenFailure::request(&error, sent.elapsed()));
                let _ = done.send(result);
                Message::Submitted(seq)
            });
            if start.is_err() {
                self.db
                    .fail_listen(seq, api::ListenFailure::worker_unavailable())?;
                self.emit(Event::DiagnosticsChanged);
            } else {
                self.personal.submitting = Some(Submission { seq, reply });
            }
        }
        Ok(())
    }

    pub(super) fn retry_favorites(&mut self) -> Result<()> {
        if self.client.is_some() && !self.personal.writing {
            if self.personal.retry_stars || self.personal.reconcile {
                self.personal.reconcile = true;
                self.read_personal(Resource::Favorites, true)?;
            } else {
                self.send_star()?;
            }
        }
        Ok(())
    }

    fn retry_listens(&mut self) -> Result<()> {
        if self.client.is_none() || self.shutting_down || self.writes.logout {
            return Ok(());
        }
        if self.personal.listens_paused {
            // Check connectivity before risking the next item in an offline backlog.
            if !self.personal.probing && self.db.queued_listens()? > 0 {
                self.personal.probing = self
                    .task(|client| Message::ListenProbe(client.ping().is_ok()))
                    .is_ok();
            }
            Ok(())
        } else {
            self.submit_next()
        }
    }

    pub(super) fn retry_personal(&mut self) -> Result<()> {
        self.retry_favorites()?;
        self.retry_listens()
    }

    pub(super) fn handle_personal(&mut self, msg: Message) -> Result<()> {
        match msg {
            Message::Favorites(revision, result) => self.favorites_read(revision, result),
            Message::Read {
                resource,
                listen_revision,
                version,
                received_at,
                result,
            } => self.page_read(resource, listen_revision, version, received_at, result),
            Message::Star(edit, result) => self.star_written(edit, result),
            Message::Submitted(seq) => {
                if self
                    .personal
                    .submitting
                    .as_ref()
                    .is_some_and(|s| s.seq == seq)
                {
                    self.complete_listen(Duration::ZERO)?;
                }
                Ok(())
            }
            Message::ListenProbe(ok) => {
                self.personal.probing = false;
                if ok {
                    self.personal.listens_paused = false;
                    self.submit_next()?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn open_personal(&mut self, v: View, force: bool) -> Result<()> {
        // Keep account-wide reconciliation, drop queued reads for views we left.
        self.personal.waiting.retain(|r| {
            *r == Resource::Favorites || self.personal.selections.iter().any(|(key, _)| key == r)
        });
        if v.favorites() {
            self.read_personal(Resource::Favorites, force)?;
        }
        match v {
            View::Home => {
                self.read_personal(Resource::Recent, force)?;
                self.read_personal(Resource::Frequent, force)?;
            }
            View::Artist { id, .. } | View::Discography { id, .. } => {
                self.read_personal(Resource::Artist(id), force)?
            }
            View::Album { id, .. } => self.read_personal(Resource::Album(id), force)?,
            _ => (),
        }
        Ok(())
    }

    pub(super) fn set_star(&mut self, kind: Media, id: String, wanted: bool) -> Result<()> {
        ensure!(
            self.client.is_some() && !id.is_empty(),
            "Missing account or favorite ID"
        );
        if let Err(e) = self.db.want_star(kind, &id, wanted) {
            self.emit(Event::StarChanged(kind, id, !wanted));
            return Err(e);
        }
        self.emit(Event::StarChanged(kind, id, wanted));
        self.send_star()?;
        self.pending_personal()
    }

    fn favorites_read(&mut self, stats_revision: u64, result: Result<api::Applied>) -> Result<()> {
        self.personal.running.remove(&Resource::Favorites);
        self.start_reads()?;
        let Ok(mut applied) = result else {
            self.emit(Event::PersonalError(Resource::Favorites));
            return Ok(());
        };
        if applied.superseded {
            return self.read_personal(Resource::Favorites, true);
        }
        if self.personal.reconcile {
            // Releasing the local override can change a star's position without
            // changing membership in the remote set.
            if self.db.reconcile_stars()? > 0 && applied.changed.is_empty() {
                self.emit(Event::Stars(self.db.stars()?));
            }
            self.db.retry_transient()?;
            self.personal.reconcile = false;
            self.personal.retry_stars = false;
            self.send_star()?;
            self.pending_personal()?;
        }
        // A local listen or a detail read may have committed between
        // the background transaction and delivery of its reply.
        if !applied.counts.is_empty() && stats_revision != self.personal.stats_revision {
            applied.counts = self.db.counts()?;
        }
        self.publish_update(Resource::Favorites, applied)
    }

    fn page_read(
        &mut self,
        r: Resource,
        revision: u64,
        version: i64,
        received_at: i64,
        result: Result<api::Update>,
    ) -> Result<()> {
        self.personal.running.remove(&r);
        self.start_reads()?;
        let Ok(mut data) = result else {
            self.resume_selections(&r, false);
            self.emit(Event::PersonalError(r));
            return Ok(());
        };
        let changed = revision != self.personal.listen_revision;
        if changed && r == Resource::Recent {
            self.read_personal(r, true)?;
            return Ok(());
        }
        data.expected_version = Some(version);
        data.preserve_local_counts = changed || self.personal.submitting.is_some();
        if r == Resource::Recent {
            self.db.include_pending_albums(
                &mut data,
                self.personal.submitting.as_ref().map(|s| s.seq),
            )?;
        }
        let applied = match self.db.apply_personal(&r, data, received_at) {
            Ok(applied) => applied,
            Err(e) => {
                self.resume_selections(&r, false);
                return Err(e);
            }
        };
        if applied.superseded {
            return self.read_personal(r, true);
        }
        if !applied.outdated {
            self.publish_update(r.clone(), applied)?;
        }
        self.resume_selections(&r, true);
        Ok(())
    }

    fn star_written(&mut self, edit: api::Edit, result: Result<()>) -> Result<()> {
        self.personal.writing = false;
        match result {
            Ok(()) => {
                if self.db.confirm_star(&edit)? {
                    self.layouts.clear();
                    self.emit(Event::TrackAvailability);
                }
            }
            Err(error) => {
                let permanent = error.is::<api::StarRefused>();
                self.db.fail_star(edit.revision, permanent)?;
                self.personal.retry_stars |= !permanent;
                if api::not_sent(&error) {
                    self.personal.reconcile = true;
                }
                self.emit(Event::PersonalError(Resource::Favorites));
            }
        }
        self.send_star()?;
        self.pending_personal()
    }

    /// Called on the library worker. Normal wakeups follow the reply. At quit
    /// allow a short grace period for just this request, never drain the backlog.
    pub(super) fn complete_listen(&mut self, grace: Duration) -> Result<()> {
        let Some(submission) = self.personal.submitting.take() else {
            return Ok(());
        };
        let seq = submission.seq;
        self.personal.listen_revision += 1;
        let result = submission
            .reply
            .recv_timeout(grace)
            .unwrap_or_else(|_| Err(api::ListenFailure::shutdown()));
        let advance = match result {
            Ok(()) => {
                self.db.finish_listen(seq, true)?;
                true
            }
            Err(error) => {
                use api::ListenFailureKind::*;
                let kind = self.db.fail_listen(seq, error)?;
                self.personal.listens_paused = matches!(kind, AccessDenied | UnknownOutcome);
                kind == Rejected
            }
        };
        self.emit(Event::DiagnosticsChanged);
        if advance {
            self.submit_next()?;
        }
        Ok(())
    }

    fn publish_update(&mut self, r: Resource, mut applied: api::Applied) -> Result<()> {
        if !applied.changed.is_empty() {
            if applied.fallback_tracks_changed {
                self.layouts.clear();
                self.emit(Event::TrackAvailability);
            }
            if applied.version != self.db.favorite_version()? {
                // A write finished between the background commit and its reply.
                self.emit(Event::Stars(self.db.stars()?));
            } else {
                self.db.overlay_edits(&mut applied.changed)?;
                self.emit(Event::StarBatch(applied.changed));
            }
        }
        if !applied.counts.is_empty() || matches!(r, Resource::Recent | Resource::Frequent) {
            self.publish_stats(applied.counts)?;
        }
        if applied.catalog_changed
            && let Resource::Artist(id) = &r
        {
            self.emit(Event::ArtistUpdated(id.clone()));
        } else if applied.catalog_changed
            && let Resource::Album(id) = &r
        {
            // A detail refresh cannot change the artists or playlists tables.
            // Invalidate derived data without rereading the entire catalog.
            self.search.invalidate(&self.db);
            self.song_count = None;
            self.song_cursor = None;
            self.layouts.clear();
            self.queue_keys = Arc::default();
            if let Some(album) = self.db.album_info(id)? {
                self.emit(Event::AlbumUpdated {
                    id: id.clone(),
                    cover: album.cover,
                    moved_from: applied.moved_from,
                });
            }
            self.refresh_source(true)?;
            self.transport()?;
        }
        self.emit(Event::PersonalReady(r));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
