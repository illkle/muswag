use super::*;

const MAX_SKIPS: u8 = 3;
const EARLY_FAILURE: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct SeekState {
    pending: std::collections::VecDeque<f64>,
    confirmed: f64,
    hold_paused: bool,
}

#[derive(Default)]
pub(super) struct Attempt {
    started: Option<Instant>,
    backward: bool,
    retried: bool,
    skipped: u8,
}

impl Attempt {
    fn start(backward: bool) -> Self {
        Self {
            started: Some(Instant::now()),
            backward,
            ..Default::default()
        }
    }

    fn loaded(&mut self) {
        self.started = None;
        self.skipped = 0;
        self.backward = false;
    }

    // Only skip a track that never started playing. A slow connection, a
    // mid-track interruption, or a broken player must not consume the queue.
    fn failed_early(&self) -> bool {
        self.started.is_some_and(|at| at.elapsed() <= EARLY_FAILURE)
    }
}

impl State {
    fn rows(&self, slots: Vec<&Occurrence>) -> Result<Vec<Item>> {
        let mut available = self
            .db
            .tracks(slots.iter().map(|s| &s.id))?
            .into_iter()
            .peekable();
        Ok(slots
            .into_iter()
            .map(|s| {
                let mut item = if let Some(song) = available.next_if(|song| song.id == s.id) {
                    Item::from(song)
                } else {
                    Item {
                        id: s.id.clone(),
                        title: "Unavailable song".into(),
                        unavailable: true,
                        ..Default::default()
                    }
                };
                item.key = s.key;
                item
            })
            .collect())
    }

    pub(super) fn queue_page(&self, start: usize) -> Result<Vec<Item>> {
        self.rows(
            self.queue
                .upcoming()
                .iter()
                .skip(start)
                .take(PAGE)
                .collect(),
        )
    }

    pub(super) fn transport(&mut self) -> Result<()> {
        // Source refreshes and queue extensions also change the lookahead.
        self.prefetch()?;
        if self
            .queue_keys
            .iter()
            .copied()
            .ne(self.queue.upcoming().iter().map(|o| o.key))
        {
            self.queue_keys = self.queue.upcoming().iter().map(|o| o.key).collect();
        }
        // An unavailable playlist position should not block playback updates.
        let playlist_row = self.playing_playlist_row().unwrap_or_default();
        let queue_tail = self.queue_tail()?;
        self.emit(Event::Transport(Box::new(Transport {
            playlist_row,
            now: self.rows(self.queue.current.iter().collect())?.pop(),
            upcoming: self.queue_page(0)?,
            queue_keys: self.queue_keys.clone(),
            manual_len: self.queue.manual_len(),
            source_name: self.queue.source_name.clone(),
            queue_tail,
            buffering: self.buffering,
            download: self.source.as_ref().map(audio::Source::progress),
            recovering: self.recovering,
            shuffled: self.queue.shuffled,
            playing: self.playing,
            position: self.position,
        })));
        Ok(())
    }
    pub(super) fn sync_meter(&mut self) {
        let enabled = self.meter_visible
            && self.playing
            && !self.buffering
            && !self.recovering
            && self.meter_ready;
        if let Some(player) = &mut self.player {
            // A disconnected player is recovered through the normal exit event.
            let _ = player.set_meter(enabled);
        }
    }

    fn emit_position(&self) {
        let bands = self
            .player
            .as_ref()
            .map_or(Spectrum::default(), |player| player.bands(self.position));
        self.emit(Event::Position(self.position, bands));
    }

    fn prefetch(&mut self) -> Result<()> {
        if self.player.is_none() || self.queue.current.is_none() {
            self.source = None;
            self.preloads.clear();
            self.prefetched = None;
            return Ok(());
        }
        let upcoming = self.queue.upcoming();
        let keys = std::array::from_fn(|i| upcoming.get(i).map(|item| item.key));
        if self.prefetched == Some(keys) {
            return Ok(());
        }
        // Acquire the new window before releasing the old one. Promotion,
        // reordering and repeated songs all retain their in-flight files.
        let client = self.client()?;
        let cache = self
            .audio
            .as_ref()
            .context("Local audio server unavailable")?;
        let current = self
            .source
            .as_ref()
            .context("Missing current audio source")?;
        let sources = upcoming
            .iter()
            .take(2)
            .map(|item| cache.source(&client, &item.id, false))
            .collect::<Result<Vec<_>>>()?;
        cache.preload(current, &sources);
        self.preloads = sources;
        if keys[0] != self.prefetched.and_then(|k| k[0]) {
            let url = self.preloads.first().map(|s| s.url.as_str());
            self.player.as_mut().unwrap().prefetch(url)?;
        }
        self.prefetched = Some(keys);
        Ok(())
    }
    pub(super) fn restart_player(&mut self) -> Result<()> {
        if self.player.take().is_some() {
            self.session += 1;
            self.attempt = Default::default();
            self.begin(!self.playing)?;
            self.transport()?;
        }
        Ok(())
    }
    fn begin(&mut self, paused: bool) -> Result<()> {
        self.attempt.retried = false;
        self.recovering = false;
        let replacing = self.player.is_some();
        if let Err(error) = self.play(paused) {
            if replacing {
                // A disconnected pipe can surface before the asynchronous
                // exit event. Retry the requested occurrence in a new player.
                self.playing = !paused;
                return self.recover(false);
            }
            self.playing = false;
            self.buffering = false;
            self.player = None;
            self.transport()?;
            return Err(error);
        }
        Ok(())
    }
    fn play(&mut self, paused: bool) -> Result<()> {
        self.personal.clock.break_run();
        self.seek = Default::default();
        self.prefetched = None;
        if let Some(player) = &mut self.player {
            player.set_meter(false)?;
        }
        self.emit_position();
        let Some(current) = &self.queue.current else {
            self.player = None;
            self.playing = false;
            self.buffering = false;
            return Ok(());
        };
        let client = self.client()?;
        // Overlap the first network round trip with starting mpv.
        if self.audio.is_none() {
            self.audio =
                Some(audio::AudioCache::streaming().context("Local audio server unavailable")?);
        }
        let source = self
            .audio
            .as_ref()
            .unwrap()
            .source(&client, &current.id, true)?;
        let url = source.url.clone();
        // Previous can put the old current recording back in the window.
        // Keep its lease through prefetch so it can be reused there too.
        let _previous = self.source.replace(source);
        if self.player.is_none() {
            self.session += 1;
            let tx = self.tx.clone();
            let generation = self.session;
            let audio = std::env::var("MUSWAG_AUDIO_DEVICE")
                .unwrap_or_else(|_| self.prefs.audio_device.clone());
            let engine = self
                .engine
                .as_ref()
                .context("Open Playback engine to check mpv")?;
            #[cfg(windows)]
            let system_controls = {
                if self.media.is_none() {
                    self.media = super::media::Session::open(&self.tx);
                }
                self.media.is_some()
            };
            #[cfg(not(windows))]
            let system_controls = false;
            self.player = Some(Player::with_engine(
                engine,
                &audio,
                system_controls,
                move |load, update| {
                    let _ = tx.try_send(Request::Playback(generation, load, update));
                },
            )?);
        }
        let player = self.player.as_mut().unwrap();
        player.volume(self.volume, self.muted)?;
        player.load_at(&url, self.position, paused)?;
        self.playing = !paused;
        self.buffering = true;
        self.prefetch()
    }

    /// Retry this same occurrence once, including its seek position and pause
    /// state. Duplicate end-file / exit events are filtered by session.
    fn recover(&mut self, stream_error: bool) -> Result<()> {
        if stream_error && let Some(source) = &self.source {
            source.invalidate();
        }
        self.player = None;
        self.session += 1;
        let failed_twice = self.attempt.retried;
        if !failed_twice && self.queue.current.is_some() {
            self.attempt.retried = true;
            self.recovering = true;
            if self.play(!self.playing).is_ok() {
                return self.transport();
            }
        }
        self.player = None;
        if failed_twice && stream_error && self.playing && self.attempt.failed_early() {
            if let Some(item) = &self.queue.current {
                self.emit(Event::Unplayable(item.id.clone(), true));
            }
            let skip = self.attempt.skipped < MAX_SKIPS
                && if self.attempt.backward {
                    self.queue.previous()
                } else {
                    self.queue.advance()
                };
            if skip {
                self.attempt.skipped += 1;
                self.attempt.started = Some(Instant::now());
                self.position = 0.;
                self.refresh_source(false)?;
                self.persist()?;
                self.begin(false)?;
                return self.transport();
            }
        }
        self.buffering = false;
        self.playing = false;
        self.recovering = false;
        self.transport()?;
        bail!("Playback failed after retrying. Check mpv and your server connection")
    }
    pub(super) fn playback(&mut self, u: Update) -> Result<()> {
        if !matches!(
            u,
            Update::Position(_) | Update::CacheFill(_) | Update::Buffered(_) | Update::Duration(_)
        ) {
            self.personal.clock.break_run();
        }
        if let Update::Duration(d) = u
            && let Some(item) = &self.queue.current
        {
            self.personal.clock.duration(item.key, d);
        }
        match u {
            Update::SeekResult(success) => {
                let Some(target) = self.seek.pending.pop_front() else {
                    return Ok(());
                };
                if success {
                    self.seek.confirmed = target;
                    if let Some(source) = &self.source {
                        source.seeking(true);
                    }
                } else if self.seek.pending.is_empty() {
                    self.seek.hold_paused = false;
                    self.set_position(self.seek.confirmed)?;
                    bail!("mpv could not seek in this track");
                }
                return Ok(());
            }
            Update::Position(pos) => {
                // Discard pre-seek ticks still in the IPC pipe. While paused
                // mpv can subtract buffered audio until playback resumes.
                if !self.seek.pending.is_empty() || (self.seek.hold_paused && !self.playing) {
                    return Ok(());
                }
                self.seek.hold_paused = false;
                self.position = pos;
                self.listen_tick(Instant::now(), pos)?;
                if self.playing
                    && pos > 0.
                    && let Some(source) = &self.source
                {
                    source.listen();
                    if !self.buffering {
                        source.playhead(pos, self.personal.clock.duration);
                    }
                }
                self.emit_position();
                if self.last_save.elapsed() > Duration::from_secs(3) && !self.defer_checkpoint() {
                    self.db.save_progress(pos, &self.personal.clock)?;
                    self.last_save = Instant::now();
                }
                return Ok(());
            }
            Update::Buffered(_)
                if self
                    .source
                    .as_ref()
                    .is_some_and(|s| s.progress().fraction().is_some()) =>
            {
                return Ok(());
            }
            Update::CacheFill(_) | Update::Buffered(_) => {
                self.emit(Event::Player(u));
                return Ok(());
            }
            Update::Pause(p) => self.playing = !p && self.queue.current.is_some(),
            Update::Loaded => {
                self.attempt.loaded();
                self.recovering = false;
                if let Some(item) = &self.queue.current {
                    self.emit(Event::Unplayable(item.id.clone(), false));
                }
            }
            Update::Buffering(value) => {
                self.buffering = value;
                if let Some(source) = &self.source {
                    if value {
                        source.stalled();
                    } else {
                        source.seeking(false);
                    }
                }
            }
            Update::Ended
                if self.source.as_ref().is_some_and(audio::Source::interrupted)
                    && (self.personal.clock.duration <= 0.
                        || self.position + 0.5 < self.personal.clock.duration) =>
            {
                return self.recover(true);
            }
            Update::Ended => {
                self.seek = Default::default();
                if !self.queue.advance() {
                    self.source = None;
                    self.preloads.clear();
                    self.player = None;
                    self.playing = false;
                    self.buffering = false;
                    self.position = 0.;
                    // Another Play after EOF starts a new listen even when the
                    // last occurrence remains selected.
                    self.personal.clock = Default::default();
                    self.persist()?;
                    return self.transport();
                }
                self.attempt = Attempt::start(false);
                self.refresh_source(false)?;
                self.position = 0.;
                let next = self.queue.current.as_ref().map(|o| o.key);
                if next.is_some() && next == self.prefetched.take().and_then(|keys| keys[0]) {
                    self.source = (!self.preloads.is_empty()).then(|| self.preloads.remove(0));
                    self.buffering = true;
                    self.sync_meter();
                    self.emit_position();
                    self.playing = true;
                    self.attempt.retried = false;
                    self.recovering = false;
                    self.prefetch()?;
                } else {
                    self.begin(false)?
                }
                self.persist()?;
                return self.transport();
            }
            Update::Exited | Update::Error => return self.recover(matches!(u, Update::Error)),
            _ => (),
        }
        self.sync_meter();
        self.emit(Event::Player(u));
        Ok(())
    }
    fn seek_to(&mut self, seconds: f64) -> Result<()> {
        if let Some(p) = &mut self.player {
            self.personal.clock.break_run();
            p.seek(seconds)?;
            if let Some(source) = &self.source {
                source.playhead(seconds, self.personal.clock.duration);
            }
            if self.seek.pending.is_empty() {
                self.seek.confirmed = self.position;
            }
            self.seek.pending.push_back(seconds);
            self.seek.hold_paused = !self.playing;
        }
        self.set_position(seconds)
    }

    fn set_position(&mut self, seconds: f64) -> Result<()> {
        self.position = seconds;
        self.emit_position();
        if !self.defer_checkpoint() {
            self.db.save_progress(seconds, &self.personal.clock)?;
        }
        self.last_save = Instant::now();
        Ok(())
    }

    pub(super) fn play_group(
        &mut self,
        ids: Vec<String>,
        name: String,
        shuffle: bool,
    ) -> Result<()> {
        self.shuffled_source = None;
        self.queue.shuffled = false;
        self.queue.start(ids, (!shuffle).then_some(0));
        self.queue.source_name = name;
        self.load_current(false, false)
    }

    fn load_current(&mut self, backward: bool, paused: bool) -> Result<()> {
        self.attempt = Attempt::start(backward);
        self.position = 0.;
        self.refresh_source(false)?;
        self.begin(paused)?;
        self.persist()?;
        self.transport()
    }

    pub(super) fn control(&mut self, c: Control) -> Result<()> {
        use Control::*;
        if matches!(c, Start(..) | Next | Previous | Select(_) | Toggle) {
            self.cancel_pending_play();
        }
        let paused = matches!(c, Next | Previous) && self.queue.current.is_some() && !self.playing;
        let mut load = false;
        let mut backward = false;
        match c {
            Start(view, from) => {
                // A header can be active before the album's first row exists.
                // Attach it to the same read as any pending queue additions.
                if !matches!(from, PlayFrom::Row { .. }) {
                    let group = match &view {
                        View::Artist { id, .. } | View::Discography { id, .. } => {
                            Some((Media::Artist, id))
                        }
                        View::Album { id, .. } => Some((Media::Album, id)),
                        _ => None,
                    };
                    if let Some((kind, id)) = group {
                        return self.select_groups(
                            kind,
                            vec![id.clone()],
                            Destination::Play {
                                name: view.name().to_owned(),
                                shuffle: matches!(from, PlayFrom::Shuffle),
                            },
                        );
                    }
                }
                self.start_source(view, from)?;
                load = true;
            }
            SetPlaying(wanted) => {
                return if wanted == self.playing {
                    Ok(())
                } else {
                    self.control(Toggle)
                };
            }
            Toggle => {
                if self.queue.current.is_none() {
                    if !self.queue.advance() {
                        return Ok(());
                    }
                    load = true
                } else if let Some(p) = &mut self.player {
                    p.pause(self.playing)?;
                    self.playing = !self.playing;
                    self.sync_meter();
                    self.emit(Event::Player(Update::Pause(!self.playing)));
                    return Ok(());
                } else {
                    self.attempt = Default::default();
                    self.begin(false)?;
                    // A first play attempted during engine discovery can leave
                    // a selected occurrence that has never been saved.
                    self.persist()?;
                    return self.transport();
                }
            }
            Next => {
                if !self.queue.advance() {
                    return Ok(());
                }
                load = true
            }
            Previous => {
                if self.queue.current.is_none() {
                    return Ok(());
                }
                if self.position > 5. || !self.queue.previous() {
                    self.personal.clock = Default::default();
                    self.seek_to(0.)?;
                    return Ok(());
                }
                backward = true;
                load = true
            }
            Select(key) => {
                if self
                    .queue
                    .current
                    .as_ref()
                    .is_some_and(|item| item.key == key)
                {
                    self.personal.clock = Default::default();
                    self.seek_to(0.)?;
                    if !self.playing {
                        return self.control(Toggle);
                    }
                    return Ok(());
                }
                if !self.queue.select(key) {
                    return Ok(());
                }
                load = true
            }
            Seek(key, seconds) => {
                if self.queue.current.as_ref().is_some_and(|it| it.key == key) {
                    let result = self.seek_to(seconds);
                    self.emit(Event::SeekHandled(key));
                    return result;
                }
                return Ok(());
            }
            Volume {
                percent,
                muted,
                save,
            } => {
                if (self.volume, self.muted) != (percent, muted) {
                    if let Some(p) = &mut self.player {
                        p.volume(percent, muted)?;
                    }
                    self.volume = percent;
                    self.muted = muted;
                }
                if save && !self.defer_checkpoint() {
                    self.db.save("volume", &(percent, muted))?;
                }
                return Ok(());
            }
            Enqueue(ids, before) => self.queue.insert(ids, before),
            Remove(keys) => {
                self.remove_queue_rows(keys)?;
                self.refresh_source(false)?;
            }
            Move(keys, before) => self.move_queue_rows(keys, before)?,
            Shuffle(on) => self.shuffle_source(on)?,
            ClearManual => {
                let keys: Vec<_> = self.queue.upcoming()[..self.queue.manual_len()]
                    .iter()
                    .map(|o| o.key)
                    .collect();
                self.remove_queue_rows(keys.into())?;
                self.refresh_source(false)?;
            }
        }
        if load {
            return self.load_current(backward, paused);
        }
        self.queue_changed()
    }

    pub(super) fn queue_changed(&mut self) -> Result<()> {
        // An undo can replace the next prefetched song just like an insertion.
        if self.prefetch().is_err() {
            self.persist()?;
            return self.recover(false);
        }
        self.persist()?;
        self.transport()
    }
}

#[cfg(test)]
mod tests {
    mod streaming;

    use super::super::tests::state;
    use super::*;

    #[test]
    fn seek_discards_queued_ticks_and_paused_audio_delay() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        s.seek.pending.extend([90., 12.]);
        s.seek.hold_paused = true;
        s.position = 12.;
        s.playing = true;
        s.playback(Update::Position(3.2))?;
        s.playback(Update::SeekResult(true))?;
        s.playback(Update::Position(90.))?;
        assert_eq!(s.position, 12.);
        s.playing = false;
        s.playback(Update::SeekResult(true))?;
        s.playback(Update::Position(11.82))?;
        assert_eq!(s.position, 12.);
        assert!(events.is_empty());
        s.playing = true;
        s.playback(Update::Position(12.1))?;
        assert!(matches!(events.try_recv()?, Event::Position(12.1, _)));
        Ok(())
    }

    #[test]
    fn failed_seek_restores_last_accepted_position() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        s.seek.pending.extend([90., 12.]);
        s.position = 12.;
        s.playback(Update::SeekResult(true))?;
        assert!(s.playback(Update::SeekResult(false)).is_err());
        assert!(matches!(events.try_recv()?, Event::Position(90., _)));
        assert_eq!(s.db.load::<f64>("position")?, 90.);
        Ok(())
    }

    #[test]
    fn clear_manual_preserves_the_playhead_and_shuffled_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        s.queue
            .start(["now", "a", "b", "c"].map(String::from).to_vec(), Some(0));
        s.position = 67.;
        s.playing = true;
        let current = s.queue.current.clone();
        s.control(Control::Enqueue(
            vec!["a".into(), "extra".into()],
            QueueGap::Enqueue,
        ))?;
        s.control(Control::Shuffle(true))?;
        let source = s.queue.upcoming()[2..].to_vec();
        s.control(Control::ClearManual)?;
        let mut lengths = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let Event::Transport(t) = event {
                assert!(t.playing);
                assert_eq!(t.position, 67.);
                lengths.push(t.manual_len);
            }
        }
        assert_eq!(lengths, [2, 2, 0]);
        assert_eq!(s.queue.current, current);
        assert!(s.queue.shuffled);
        assert_eq!(s.queue.upcoming(), source);
        assert_eq!(s.db.load_queue()?.upcoming(), source);
        assert_eq!(s.db.load::<f64>("position")?, 67.);
        Ok(())
    }

    #[test]
    fn large_queue_resolves_pages_and_selections_by_occurrence() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        let songs = (0..301)
            .map(|i| Record {
                id: i.to_string(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let mut ids = songs.iter().map(|song| song.id.clone()).collect::<Vec<_>>();
        ids[200] = "missing".into();
        s.db.replace(&Snapshot {
            songs,
            ..Default::default()
        })?;
        s.control(Control::Enqueue(ids, QueueGap::Enqueue))?;
        let Event::Transport(t) = events.try_recv()? else {
            panic!()
        };
        assert_eq!(t.upcoming.len(), PAGE);
        assert_eq!(t.queue_keys.len(), 301);
        let keys = t.queue_keys;
        s.handle(Request::QueuePage(keys.clone(), 200))?;
        let Event::QueuePage(_, _, page) = events.try_recv()? else {
            panic!()
        };
        assert!(page[0].unavailable);
        assert_eq!((page[1].key, page[1].id.as_str()), (keys[201], "201"));
        s.handle(Request::DuplicateQueued(
            vec![keys[300], keys[201]].into(),
            QueueGap::Enqueue,
        ))?;
        let Event::Transport(t) = events.try_recv()? else {
            panic!()
        };
        assert_eq!(t.queue_keys.len(), 303);
        assert_eq!(s.queue.selected_ids(&t.queue_keys[301..]), ["201", "300"]);
        s.handle(Request::QueuePage(keys, 200))?;
        assert!(events.try_recv().is_err());
        s.control(Control::ClearManual)?;
        assert!(s.db.load_queue()?.upcoming().is_empty());
        Ok(())
    }

    #[test]
    fn retries_do_not_skip_slow_or_already_playing_streams() {
        let mut a = Attempt::start(true);
        assert!(a.failed_early());
        a.started = Some(Instant::now() - EARLY_FAILURE - Duration::from_secs(1));
        assert!(!a.failed_early());
        a.started = Some(Instant::now());
        a.retried = true;
        a.loaded();
        assert!(!a.failed_early() && !a.backward && a.retried);
    }

    #[test]
    #[ignore = "requires mpv"]
    fn retry_after_discovery_saves_the_selected_track() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        s.client = Some(Client::new(Credentials::new(&url, "fixture", "fixture")?)?);
        s.prefs.audio_device = "null".into();
        s.queue.start(vec!["selected".into()], Some(0));
        assert!(s.control(Control::Toggle).is_err());
        s.engine = Some(engine::discover("", "")?);
        s.control(Control::Toggle)?;
        assert_eq!(s.db.load_queue()?.current, s.queue.current);
        Ok(())
    }

    #[test]
    #[ignore = "requires mpv"]
    fn failed_stream_retries_once_then_skips_only_three_tracks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        let (tx, rx) = unbounded();
        s.tx = tx;
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let auth = Credentials::new(&format!("http://127.0.0.1:{port}"), "fixture", "fixture")?;
        s.client = Some(Client::new(auth)?);
        s.engine = Some(engine::discover("", "")?);
        s.prefs.audio_device = "null".into();
        s.control(Control::Enqueue(
            (0..6).map(|i| i.to_string()).collect(),
            QueueGap::Enqueue,
        ))?;
        s.control(Control::Toggle)?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            ensure!(Instant::now() < deadline, "mpv test timed out");
            if let Ok(request) = rx.try_recv() {
                if let Err(error) = s.handle(request) {
                    assert!(error.to_string().contains("failed after retrying"));
                    break;
                }
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
        let mut retries = Vec::new();
        let mut failures = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Transport(t) if t.recovering => retries.push(t.now.unwrap().id),
                Event::Unplayable(id, true) => failures.push(id),
                _ => (),
            }
        }
        assert_eq!(retries, ["0", "1", "2", "3"]);
        assert_eq!(failures, retries);
        assert_eq!(s.queue.current.as_ref().unwrap().id, "3");
        assert_eq!(s.queue.upcoming().len(), 2);
        assert!(!s.playing && !s.buffering && !s.recovering);
        Ok(())
    }
}
