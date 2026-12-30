//! Playback state, queue pages and commands for the worker.
use super::*;
use muswag_library::player::Update;

impl<I> Model<I> {
    /// Hardware controls must not blur a search or dismiss an open editor.
    pub fn media_key(&self, key: rune::MediaKey) -> bool {
        use rune::MediaKey;
        if !self.online || self.url.is_empty() {
            return false;
        }
        let control = match key {
            MediaKey::PlayPause => Control::Toggle,
            MediaKey::Play => Control::SetPlaying(true),
            MediaKey::Pause | MediaKey::Stop => Control::SetPlaying(false),
            MediaKey::Next => Control::Next,
            MediaKey::Previous => Control::Previous,
            _ => return false,
        };
        self.control(control);
        true
    }

    /// During the initial open the HTTP reader can report progress first.
    /// For a later stall mpv measures its own buffer up to resumption.
    pub fn buffer_progress(&self) -> Option<f32> {
        if !self.buffering && !self.recovering {
            return None;
        }
        self.cache_fill
            .map(|n| f32::from(n) / 100.)
            .or_else(|| self.download.as_ref()?.fraction())
    }
    /// mpv can provide time ranges even when the server omits the file
    /// size or disk caching is off. Ranges may overlap or arrive unsorted.
    pub fn buffered_ranges(&self) -> Vec<(f32, f32)> {
        if self.duration <= 0. {
            return vec![];
        }
        let fraction = |t: f64| (t / self.duration).clamp(0., 1.) as f32;
        let mut ranges: Vec<_> = self
            .buffered
            .iter()
            .map(|&(a, b)| (fraction(a), fraction(b)))
            .filter(|(a, b)| a < b)
            .collect();
        ranges.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f32, f32)> = Vec::new();
        for (start, end) in ranges {
            if let Some(last) = merged.last_mut()
                && last.1 >= start
            {
                last.1 = last.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        merged
    }

    pub fn set_meter_visible(&self, visible: bool) {
        self.send(Request::Meter(visible))
    }
    pub(super) fn set_volume(&mut self, fraction: f32, muted: bool, save: bool) {
        // Follow the pointer immediately, even between mpv's integer steps.
        let previous = (self.volume * 100.).round() as u8;
        self.volume = fraction.clamp(0., 1.);
        let percent = (self.volume * 100.).round() as u8;
        if save || percent != previous || self.muted != muted {
            self.muted = muted;
            self.control(Control::Volume {
                percent,
                muted,
                save,
            });
        }
    }

    pub fn volume_icon(&self) -> Icon {
        if self.muted || self.volume == 0. {
            Icon::SpeakerXFill
        } else if self.volume < 0.5 {
            Icon::SpeakerLowFill
        } else {
            Icon::SpeakerHighFill
        }
    }
    /// Keep the released thumb visible over any older ticks or queue snapshots
    /// already on their way from the playback worker.
    pub fn playhead(&self) -> f64 {
        self.pending_seek.map_or(self.pos, |(_, target)| target)
    }
    pub(super) fn seek(&mut self, f: f64) {
        if let Some(it) = &self.now {
            let target = f.clamp(0., 0.999) * self.duration;
            let pending = self.pending_seek.map_or(0, |(count, _)| count);
            self.pending_seek = Some((pending + 1, target));
            self.control(Control::Seek(it.key, target));
        }
    }
    pub(super) fn seek_handled(&mut self) {
        // A later seek can return to the same target. Match ordered
        // replies by count rather than comparing timestamps.
        if let Some((count, _)) = &mut self.pending_seek {
            *count -= 1;
            if *count == 0 {
                self.pending_seek = None;
            }
        }
    }
    pub(super) fn update_playing_row(&mut self) {
        self.playing_row = None;
        let (Some(list), Some(now)) = (self.current_playlist(), &self.now) else {
            return;
        };
        // A manual addition or a different source has no reliable position.
        // Highlight a matching song only when it is unambiguous.
        self.playing_row = if let Some((id, i)) = &self.playlist_row
            && id == &list.id
            && list.songs.get(*i) == Some(&now.id)
        {
            Some(*i)
        } else {
            let mut rows = list
                .songs
                .iter()
                .enumerate()
                .filter(|(_, id)| **id == now.id);
            rows.next()
                .map(|(i, _)| i)
                .filter(|_| rows.next().is_none())
        };
    }

    pub fn is_playing_row(&self, index: usize, song: &Item) -> bool {
        self.now.as_ref().is_some_and(|now| now.id == song.id)
            && (!matches!(self.view, View::Playlist { .. }) || self.playing_row == Some(index))
    }

    pub(super) fn update_transport(&mut self, t: worker::Transport) {
        self.shuffle = t.shuffled;
        // Keep mpv's measured duration when only the queue changed.
        let changed = self.now.as_ref().map(|i| i.key) != t.now.as_ref().map(|i| i.key);
        if changed {
            self.pending_seek = None;
        }
        if changed || !t.buffering || t.recovering {
            self.cache_fill = None;
        }
        if changed || t.recovering || t.download.is_none() && !t.playing {
            self.buffered.clear();
        }
        self.download = t.download;
        if changed || self.duration <= 0. {
            self.duration = t.now.as_ref().map_or(0., |i| i.seconds);
        }
        let refresh_row = changed || self.playlist_row != t.playlist_row;
        self.now = t.now;
        self.playlist_row = t.playlist_row;
        if refresh_row {
            self.update_playing_row();
        }
        if !Arc::ptr_eq(&self.queue_keys, &t.queue_keys) {
            if t.queue_keys.len() > self.queue_keys.len()
                && t.queue_keys.starts_with(&self.queue_keys)
            {
                self.queue_pages.retain(|_, rows| rows.len() == PAGE);
            } else {
                self.queue_pages.clear();
            }
            self.queue_keys = t.queue_keys;
            self.extending.set(false);
            self.queue_pending.get_mut().clear();
        }
        self.upcoming = t.upcoming;
        self.manual_len = t.manual_len;
        self.source_name = t.source_name;
        self.queue_tail = t.queue_tail;
        self.buffering = t.buffering;
        self.recovering = t.recovering;
        self.playing = t.playing;
        self.pos = t.position;
    }
    pub(super) fn update_queue_page(&mut self, start: usize, rows: Vec<Item>) {
        self.queue_pending.get_mut().remove(&start);
        self.queue_pages.insert(start, rows);
        if self.queue_pages.len() > 8
            && let Some(&far) = self.queue_pages.keys().max_by_key(|i| i.abs_diff(start))
        {
            self.queue_pages.remove(&far);
        }
    }
    pub(super) fn update_player(&mut self, u: Update) {
        match u {
            Update::Position(p) => self.pos = p,
            Update::Duration(d) => self.duration = d,
            Update::Buffering(buffering) => {
                self.buffering = buffering;
                if !buffering {
                    self.cache_fill = None;
                }
            }
            // mpv can send the first fill level just before paused-for-cache.
            Update::CacheFill(n) => self.cache_fill = (n < 100 || self.buffering).then_some(n),
            Update::Buffered(ranges) => self.buffered = ranges,
            Update::Loaded => self.recovering = false,
            Update::Pause(p) => self.playing = !p && self.now.is_some(),
            _ => (),
        }
    }
    pub fn queue_item(&self, index: usize) -> Option<&Item> {
        if self.queue_tail.count > 0
            && index.saturating_add(QUEUE_LOW_WATER) >= self.queue_keys.len()
            && !self.extending.replace(true)
        {
            self.send(Request::ExtendQueue(self.queue_keys.clone()));
        }
        if index < PAGE {
            return self.upcoming.get(index);
        }
        if index >= self.queue_keys.len() {
            return None;
        }
        let start = index / PAGE * PAGE;
        if let Some(page) = self.queue_pages.get(&start) {
            return page.get(index - start);
        }
        if self.queue_pending.borrow_mut().insert(start) {
            self.send(Request::QueuePage(self.queue_keys.clone(), start));
        }
        None
    }
    pub fn enqueue_queued(&self, keys: QueueRows) {
        self.enqueue_queued_before(keys, QueueGap::Enqueue);
    }
    pub fn enqueue_queued_before(&self, keys: QueueRows, before: QueueGap) {
        self.send(Request::DuplicateQueued(keys, before));
    }
    pub fn insert_queued(&self, keys: QueueRows, gap: usize) {
        self.send(Request::InsertQueued(self.generation, keys, gap));
    }
    pub fn append_queued(&self, keys: QueueRows, playlist: String) {
        self.send(Request::AppendQueued(keys, playlist));
    }
    pub fn drop_album(&self, album: String, playlist: Option<String>) {
        self.send(Request::AddAlbum(album, playlist, QueueGap::Enqueue));
    }
    pub fn drop_album_before(&self, album: String, before: QueueGap) {
        self.send(Request::AddAlbum(album, None, before));
    }
    pub fn enqueue_playlist(&self, id: &str) {
        self.enqueue_playlist_before(id, QueueGap::Enqueue);
    }
    pub fn enqueue_playlist_before(&self, id: &str, before: QueueGap) {
        self.send(Request::EnqueuePlaylist(id.to_owned(), before));
    }
    pub fn drop_song(&self, song: String, playlist: Option<String>) {
        if let Some(id) = playlist {
            self.send(Request::Append(id, vec![song]))
        } else {
            self.drop_song_before(song, QueueGap::Enqueue)
        }
    }
    pub fn drop_song_before(&self, song: String, before: QueueGap) {
        self.control(Control::Enqueue(vec![song], before))
    }
}
