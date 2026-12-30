//! Download each raw recording once. Publish only intervals actually written:
//! the length of a sparse file says nothing about a hole before its last byte.
use super::*;
use anyhow::{Context, ensure};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    time::Instant,
};

pub(super) type Response = ureq::http::Response<ureq::Body>;

pub(super) enum State {
    Idle,
    // A speculative request failed or could not reserve space. Retry when
    // the track is selected, without first passing that failure to mpv.
    Deferred,
    Opening,
    Local(Local),
    // Caching disabled, file too large or disk unavailable. The first
    // request can reuse the response that revealed the length.
    Stream(Option<Box<Response>>),
    Failed { opened: bool },
    Cancelled,
}

pub(super) struct Local {
    file: File,
    pub length: Option<u64>,
    pub mime: Option<String>,
    spans: Vec<Range<u64>>,
    seekable: bool,
    pub(super) validator: Option<String>,
    // At most one extra reader. The latest seek takes precedence and
    // the sequential download waits until that hole is filled.
    pub(super) seek: Option<u64>,
    range_worker: bool,
    // A seek command can arrive while mpv is blocked in its previous
    // HTTP read. Give that read a chance to finish before intervening.
    wake_reader: Option<(u64, Instant)>,
}

impl Local {
    pub(super) fn seeking(&mut self, pending: bool) {
        self.wake_reader = (pending && self.seekable && !self.range_worker)
            .then(|| (self.prefix(), Instant::now() + Duration::from_millis(150)));
    }

    fn insert(&mut self, range: Range<u64>) {
        let start = self.spans.partition_point(|r| r.end < range.start);
        let end = self.spans.partition_point(|r| r.start <= range.end);
        if start == end {
            self.spans.insert(start, range);
        } else {
            let from = range.start.min(self.spans[start].start);
            let to = range.end.max(self.spans[end - 1].end);
            self.spans[start] = from..to;
            self.spans.drain(start + 1..end);
        }
    }

    fn available(&self, pos: u64) -> u64 {
        self.spans
            .iter()
            .find(|r| r.contains(&pos))
            .map_or(0, |r| r.end - pos)
    }

    fn next_span(&self, pos: u64) -> Option<u64> {
        self.spans
            .iter()
            .find(|r| r.start > pos)
            .map(|r| r.start)
            .or(self.length)
    }

    fn prefix(&self) -> u64 {
        self.available(0)
    }
}

fn field<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

pub(super) fn validator(response: &Response) -> Option<&str> {
    field(response, "etag")
        .filter(|s| !s.starts_with("W/"))
        .or_else(|| field(response, "last-modified"))
}

// Validate the origin's byte offsets before combining two responses. A
// partial response's Content-Length is not the size of the recording.
pub(super) fn interval(response: &Response) -> Option<(Range<u64>, u64)> {
    let (range, length) = field(response, "content-range")?
        .strip_prefix("bytes ")?
        .split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let range = start.parse().ok()?..end.parse::<u64>().ok()?.checked_add(1)?;
    let length = length.parse().ok()?;
    (range.start < range.end
        && range.end <= length
        && response
            .body()
            .content_length()
            .is_none_or(|n| n == range.end - range.start))
    .then_some((range, length))
}

pub(super) fn verified_range(
    response: &Response,
    start: u64,
    total: Option<u64>,
    tag: Option<&str>,
) -> Result<Range<u64>> {
    ensure!(response.status().as_u16() == 206, "Range unsupported");
    let (span, len) = interval(response).context("Missing range")?;
    ensure!(
        span.start == start
            && total.is_none_or(|n| n == len)
            && tag.zip(validator(response)).is_none_or(|(a, b)| a == b),
        "Mismatched audio range"
    );
    Ok(span)
}

impl Track {
    pub(super) fn get(&self, request: Option<&str>, validator: Option<&str>) -> Result<Response> {
        self.request(request, validator, false)
    }

    fn request(
        &self,
        request: Option<&str>,
        validator: Option<&str>,
        refreshing: bool,
    ) -> Result<Response> {
        let mut get = self
            .manager
            .http
            .get(&self.upstream)
            .header("Accept-Encoding", "identity");
        if refreshing || request.is_some_and(|value| !value.starts_with("bytes=0-")) {
            // A server that only permits one active stream may not answer
            // while our first socket is open. Fall back to it promptly.
            let wait = Some(Duration::from_secs(if refreshing { 2 } else { 5 }));
            get = get
                .config()
                .timeout_resolve(wait)
                .timeout_connect(wait)
                .timeout_send_request(wait)
                .timeout_recv_response(wait)
                .timeout_per_read(wait)
                .build();
        }
        if let Some(value) = request {
            get = get.header("Range", value);
        }
        if let Some(value) = validator {
            get = get.header("If-Range", value);
        }
        let response = get.call()?;
        ensure!(
            matches!(response.status().as_u16(), 200 | 206),
            "Unexpected media response"
        );
        let mime = field(&response, "content-type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            !mime.starts_with("text/") && !mime.contains("json") && !mime.contains("xml"),
            "Server did not return media"
        );
        Ok(response)
    }

    fn priority(&self) -> i64 {
        if self.current.load(Relaxed) {
            i64::MAX
        } else {
            0
        }
    }

    pub(super) fn start(self: &Arc<Self>, demand: bool) {
        let mut state = self.state.lock().unwrap();
        if !(matches!(*state, State::Idle) || demand && matches!(*state, State::Deferred)) {
            return;
        }
        if self.manager.store.is_none() {
            self.progress.0.lock().unwrap().finished = true;
            *state = State::Stream(None);
            return;
        }
        *state = State::Opening;
        *self.progress.0.lock().unwrap() = Progress::default();
        let t = self.clone();
        let launch = thread::Builder::new()
            .name("audio-download".into())
            .spawn(move || {
                if t.download(demand).is_err() {
                    let mut state = t.state.lock().unwrap();
                    if !matches!(*state, State::Cancelled) && !t.complete.load(Relaxed) {
                        let opened = matches!(*state, State::Local(_));
                        t.release();
                        *state = if !demand && !opened {
                            State::Deferred
                        } else {
                            State::Failed { opened }
                        };
                        t.progress.0.lock().unwrap().finished = true;
                        t.changed.notify_all();
                    }
                }
                if !t.complete.load(Relaxed) {
                    t.manager.advance();
                }
            });
        if launch.is_err() {
            self.progress.0.lock().unwrap().finished = true;
            *state = State::Failed { opened: false };
            self.changed.notify_all();
        }
    }

    fn release(&self) {
        if let Some(mut store) = self.manager.store() {
            let _ = store.finish(self.token, None, 0);
        }
    }

    pub(super) fn cancel(&self, invalidate: bool) {
        let mut state = self.state.lock().unwrap();
        if matches!(*state, State::Cancelled) {
            return;
        }
        if matches!(*state, State::Opening | State::Local(_)) && !self.complete.load(Relaxed) {
            self.release();
        }
        *state = State::Cancelled;
        // Only the active owner can invalidate its file. A late playback
        // error after logout must not discard a newer copy under the same key.
        if invalidate
            && self.stored.load(Relaxed)
            && let Some(store) = self.manager.store()
        {
            let _ = store.invalidate(&self.key);
        }
        self.progress.0.lock().unwrap().finished = true;
        self.changed.notify_all();
        drop(state);
        self.manager.remove(self);
    }

    fn download(&self, demand: bool) -> Result<()> {
        let (version, cached) = {
            let mut state = self.state.lock().unwrap();
            if !matches!(*state, State::Opening) {
                return Ok(());
            }
            let store = self.manager.store().context("Missing audio store")?;
            let version = store.version(&self.id);
            let cached = store.lookup(&self.key, version).ok().flatten();
            if cached.is_none() && !store.enabled() {
                self.progress.0.lock().unwrap().finished = true;
                *state = State::Stream(None);
                self.changed.notify_all();
                return Ok(());
            }
            (version, cached)
        };
        let Some(cached) = cached else {
            return self.transfer(demand, version, false);
        };
        if cached.stale {
            let result = self.transfer(demand, version, true);
            // Once readers have seen the new headers, never mix recordings
            // on this route. The previous file is still safe on disk.
            if result.is_ok() || !matches!(*self.state.lock().unwrap(), State::Opening) {
                return result;
            }
            self.release();
        }
        let mut state = self.state.lock().unwrap();
        if !matches!(*state, State::Opening) {
            return Ok(());
        }
        self.stored.store(!cached.stale, Relaxed);
        *state = State::Local(Local {
            file: cached.file,
            length: Some(cached.bytes),
            spans: std::iter::once(0..cached.bytes).collect(),
            mime: None,
            seekable: false,
            validator: None,
            seek: None,
            range_worker: false,
            wake_reader: None,
        });
        self.done();
        drop(state);
        self.manager.advance();
        Ok(())
    }

    fn transfer(&self, demand: bool, version: store::Version, refreshing: bool) -> Result<()> {
        let response = self.request(Some("bytes=0-"), None, refreshing)?;
        let partial = response.status().as_u16() == 206;
        let (length, end) = if partial {
            let (span, total) = interval(&response).context("Invalid audio range")?;
            ensure!(span.start == 0, "Incorrect initial offset");
            (Some(total), Some(span.end))
        } else {
            let n = response.body().content_length();
            (n, n)
        };
        ensure!(length != Some(0), "Empty audio file");
        // Some servers return 200 for a request spanning the entire file,
        // but accept nonzero offsets. Validate every subsequent 206.
        let seekable = partial
            || length.is_some()
                && field(&response, "accept-ranges")
                    .is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
        let local = {
            let mut state = self.state.lock().unwrap();
            if !matches!(*state, State::Opening) {
                return Ok(());
            }
            let file = self.manager.store().context("Missing audio store")?.start(
                self.token,
                &self.key,
                length,
                self.priority(),
                version,
            );
            let Ok(file) = file else {
                self.progress.0.lock().unwrap().finished = true;
                *state = if demand || self.current.load(Relaxed) {
                    State::Stream(Some(Box::new(response)))
                } else {
                    State::Deferred
                };
                self.changed.notify_all();
                return Ok(());
            };
            Local {
                file,
                length,
                spans: Vec::new(),
                seekable,
                mime: field(&response, "content-type").map(str::to_owned),
                validator: validator(&response).map(str::to_owned),
                seek: None,
                range_worker: false,
                wake_reader: None,
            }
        };
        let mut reader = response.into_body().into_reader();
        // A server can send valid headers and drop the connection immediately.
        // Keep the offline copy available until new audio actually arrives.
        let mut first = [0; 8192];
        let n = if refreshing {
            let n = reader.read(&mut first)?;
            ensure!(
                n > 0 && end.is_none_or(|end| n as u64 <= end),
                "Invalid audio body"
            );
            n
        } else {
            0
        };
        let mut state = self.state.lock().unwrap();
        if !matches!(*state, State::Opening) {
            return Ok(());
        }
        *state = State::Local(local);
        self.changed.notify_all();
        drop(state);
        if n > 0 {
            self.write(0, &first[..n])?;
        }
        self.pump(reader, end, n as u64)
    }

    fn done(&self) {
        self.complete.store(true, Relaxed);
        *self.progress.0.lock().unwrap() = Progress {
            ranges: vec![(0., 1.)],
            finished: true,
        };
        self.changed.notify_all();
    }

    // Called with the state locked. Commit before publishing the last span
    // so an immediate skip after EOF cannot discard a complete recording.
    fn finish(&self, length: u64) {
        if let Some(mut store) = self.manager.store() {
            // Keep serving the open handle even if publishing the index fails.
            let stored = store.finish(self.token, Some(length), self.played.load(Relaxed));
            self.stored.store(matches!(stored, Ok(true)), Relaxed);
        }
        self.done();
    }

    // Fill any remaining gaps after a seek without rereading a downloaded tail.
    fn pump(
        &self,
        mut reader: ureq::BodyReader<'static>,
        mut end: Option<u64>,
        mut pos: u64,
    ) -> Result<()> {
        let mut resumed = false;
        let mut buf = [0; 64 * 1024];
        loop {
            self.manager.wait_for_turn(self);
            let mut state = self.state.lock().unwrap();
            while matches!(&*state, State::Local(local) if local.seek.is_some())
                && !self.complete.load(Relaxed)
            {
                state = self.changed.wait(state).unwrap();
            }
            if self.complete.load(Relaxed) {
                return Ok(());
            }
            let State::Local(local) = &mut *state else {
                return Ok(());
            };
            let prefix = local.prefix();
            if pos != prefix || end == Some(pos) {
                let total = local.length.context("Missing audio length")?;
                let wanted = prefix..local.next_span(prefix).unwrap_or(total);
                let tag = local.validator.clone();
                drop(state);
                let (response, limit) = self.range_request(wanted, total, tag.as_deref())?;
                reader = response.into_body().into_reader();
                pos = prefix;
                end = Some(limit);
                continue;
            }
            let limit = local
                .next_span(pos)
                .unwrap_or(u64::MAX)
                .min(end.unwrap_or(u64::MAX));
            let can_resume = local.seekable && !resumed && pos != 0;
            drop(state);
            let take = (limit - pos).min(buf.len() as u64) as usize;
            let n = match reader.read(&mut buf[..take]) {
                // A suspended response can expire while the seek is served.
                // Resume once at the first missing byte, never at byte zero.
                Ok(0) | Err(_) if can_resume => {
                    end = Some(pos);
                    resumed = true;
                    continue;
                }
                n => n?,
            };
            if n == 0 {
                ensure!(end.is_none() && pos > 0, "Truncated audio");
                let mut state = self.state.lock().unwrap();
                if let State::Local(local) = &mut *state {
                    local.length = Some(pos);
                    self.finish(pos);
                    drop(state);
                    self.manager.advance();
                }
                return Ok(());
            } else {
                self.write(pos, &buf[..n])?;
                pos += n as u64;
            }
        }
    }

    fn write(&self, pos: u64, bytes: &[u8]) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if self.complete.load(Relaxed) {
            return Ok(());
        }
        let State::Local(local) = &mut *state else {
            return Ok(());
        };
        let result = self.manager.store().context("Missing audio store")?.write(
            self.token,
            pos,
            bytes,
            self.priority(),
        );
        if result.is_err() {
            self.release();
            *state = State::Stream(None);
            *self.progress.0.lock().unwrap() = Progress {
                finished: true,
                ..Default::default()
            };
        } else {
            local.insert(pos..pos + bytes.len() as u64);
            if let Some(length) = local.length {
                if local.prefix() == length {
                    self.finish(length);
                    drop(state);
                    self.manager.advance();
                    return Ok(());
                }
                let mut p = self.progress.0.lock().unwrap();
                p.ranges.clear();
                p.ranges.extend(
                    local
                        .spans
                        .iter()
                        .map(|r| (r.start as f32 / length as f32, r.end as f32 / length as f32)),
                );
            }
        }
        self.changed.notify_all();
        Ok(())
    }

    fn range_request(
        &self,
        wanted: Range<u64>,
        total: u64,
        tag: Option<&str>,
    ) -> Result<(Response, u64)> {
        let range = format!("bytes={}-{}", wanted.start, wanted.end - 1);
        let response = self.get(Some(&range), tag)?;
        let span = verified_range(&response, wanted.start, Some(total), tag)?;
        // Some servers honor the start but always send through EOF.
        // Consume only the hole and keep the already downloaded suffix.
        Ok((response, span.end.min(wanted.end)))
    }

    // A speculative range can fail without making the recording unplayable.
    // Keep the first response open and resume it if the server ignores Range.
    fn seek_worker(&self) {
        let mut buf = [0; 64 * 1024];
        loop {
            let mut state = self.state.lock().unwrap();
            let State::Local(local) = &mut *state else {
                return;
            };
            let Some(mut pos) = local
                .seek
                .filter(|&pos| local.available(pos) == 0 && local.length != Some(pos))
            else {
                local.seek = None;
                local.range_worker = false;
                self.changed.notify_all();
                return;
            };
            let wake = pos == local.prefix();
            let mut limit = local.next_span(pos).unwrap();
            if wake {
                limit = limit.min(pos.saturating_add(buf.len() as u64));
            }
            let total = local.length.unwrap();
            let tag = local.validator.clone();
            drop(state);

            let result = self.fill_range(&mut pos, limit, total, tag.as_deref(), &mut buf);
            // The socket we just read may belong to a superseded seek.
            // Its timeout or early EOF must not discard the new target.
            if (wake || result.is_err())
                && let State::Local(local) = &mut *self.state.lock().unwrap()
                && local.seek == Some(pos)
            {
                if result.is_err() {
                    local.seekable = false;
                }
                local.seek = None;
                self.changed.notify_all();
            }
        }
    }

    fn fill_range(
        &self,
        pos: &mut u64,
        limit: u64,
        total: u64,
        tag: Option<&str>,
        buf: &mut [u8],
    ) -> Result<()> {
        let (response, end) = self.range_request(*pos..limit, total, tag)?;
        let mut reader = response.into_body().into_reader();
        while *pos < end {
            let take = (end - *pos).min(buf.len() as u64) as usize;
            let n = reader.read(&mut buf[..take])?;
            ensure!(n > 0, "Incomplete seek response");
            self.write(*pos, &buf[..n])?;
            let mut state = self.state.lock().unwrap();
            let State::Local(local) = &mut *state else {
                break;
            };
            if local.seek != Some(*pos) {
                break;
            }
            *pos += n as u64;
            local.seek = Some(*pos);
        }
        Ok(())
    }

    fn boost(self: &Arc<Self>, local: &mut Local, pos: u64) {
        // Small probes and short skips can use the already open stream.
        if !local.seekable {
            return;
        }
        if pos <= local.prefix().saturating_add(64 * 1024) {
            // Returning to the prefix must not wait for a long tail read.
            if local.seek.take().is_some() {
                self.changed.notify_all();
            }
            return;
        }
        if local.available(pos) > 0 {
            return;
        }
        self.request_range(local, pos);
    }

    fn request_range(self: &Arc<Self>, local: &mut Local, pos: u64) {
        local.wake_reader = None;
        local.seek = Some(pos);
        if local.range_worker {
            return;
        }
        local.range_worker = true;
        let t = self.clone();
        if thread::Builder::new()
            .name("audio-seek".into())
            .spawn(move || t.seek_worker())
            .is_err()
        {
            // The sequential reader waits while seek is set.
            local.range_worker = false;
            local.seek = None;
            local.seekable = false;
            self.changed.notify_all();
        }
    }

    pub(super) fn read(
        self: &Arc<Self>,
        pos: u64,
        first: bool,
        buf: &mut [u8],
    ) -> io::Result<Option<usize>> {
        let mut state = self.state.lock().unwrap();
        let mut first = first;
        loop {
            match &mut *state {
                State::Local(local) => {
                    if first {
                        self.boost(local, pos);
                        first = false;
                    }
                    let available = local.available(pos);
                    if available > 0 {
                        local.file.seek(SeekFrom::Start(pos))?;
                        let take = available.min(buf.len() as u64) as usize;
                        let n = local.file.read(&mut buf[..take])?;
                        if n == 0 {
                            return Err(io::ErrorKind::UnexpectedEof.into());
                        }
                        return Ok(Some(n));
                    }
                    if local.length.is_some_and(|len| pos >= len) {
                        return Ok(Some(0));
                    }
                    // This reader may have started inside a cached middle
                    // span. Continue at its first hole without waiting for
                    // the sequential download or preempting a newer seek.
                    if local.seekable
                        && !local.range_worker
                        && pos > local.prefix()
                        && local.spans.iter().any(|r| r.end == pos)
                    {
                        self.request_range(local, pos);
                    }
                    // mpv cannot request the actual seek offset until its old
                    // read returns. Fetch one bounded block only if that exact
                    // byte is still missing after the seek grace period.
                    if let Some((at, deadline)) = local.wake_reader
                        && pos == at
                        && pos == local.prefix()
                        && !local.range_worker
                    {
                        let wait = deadline.saturating_duration_since(Instant::now());
                        if !wait.is_zero() {
                            state = self.changed.wait_timeout(state, wait).unwrap().0;
                            continue;
                        }
                        self.request_range(local, pos);
                    }
                }
                State::Stream(_) => return Ok(None),
                _ => return Err(io::ErrorKind::ConnectionAborted.into()),
            }
            state = self.changed.wait(state).unwrap();
        }
    }
}
