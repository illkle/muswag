//! Share the actual mpv request with the disk cache.
//! URLs handed to mpv are short-lived loopback capabilities. Never persist
//! Subsonic credentials or put them in the loopback request or error messages.
mod store;

use crate::Client;
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};
use store::Store;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

type Shared = Arc<Mutex<Store>>;
type Registry = Arc<Mutex<HashMap<String, Weak<Track>>>>;

pub struct AudioCache {
    store: Shared,
    routes: Registry,
    server: Arc<Server>,
}

struct Track {
    token: u128,
    upstream: String,
    key: String,
    store: Shared,
    active: AtomicBool,
    busy: AtomicBool,
    current: AtomicBool,
    played: AtomicI64,
    progress: DownloadProgress,
}

/// Shared with the UI for the initial open, before mpv can report a
/// buffer level. Holds no track data, URLs, or references to the store.
#[derive(Clone, Default)]
pub struct DownloadProgress(Arc<AtomicU32>);

impl DownloadProgress {
    /// Zero encodes an unknown length, 1..=10001 a fraction in basis points.
    pub fn fraction(&self) -> Option<f32> {
        self.0
            .load(Relaxed)
            .checked_sub(1)
            .map(|p| p as f32 / 10000.)
    }

    fn set(&self, bytes: u64, length: u64) {
        if length > 0 {
            self.0.store(
                1 + (10000. * bytes.min(length) as f64 / length as f64) as u32,
                Relaxed,
            );
        }
    }
}

/// Keep one handle for the current queue occurrence and one for mpv's successor.
pub struct Source {
    track: Arc<Track>,
    pub url: String,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.track.active.store(false, Relaxed);
        // Release space now, even if the server is stuck in a network read.
        let _ = self
            .track
            .store
            .lock()
            .unwrap()
            .finish(self.track.token, false, 0);
    }
}

impl Source {
    pub fn progress(&self) -> DownloadProgress {
        self.track.progress.clone()
    }

    pub fn listen(&self) {
        let t = &self.track;
        t.current.store(true, Relaxed);
        if t.played.load(Relaxed) == 0 {
            let mut store = t.store.lock().unwrap();
            if let Ok(seq) = store.listen(&t.key) {
                t.played.store(seq, Relaxed);
            }
        }
    }

    pub fn invalidate(&self) {
        self.track.active.store(false, Relaxed);
        let _ = self.track.store.lock().unwrap().evict(&self.track.key);
    }
}

impl AudioCache {
    pub fn open(root: &Path) -> Result<Self> {
        let store = Arc::new(Mutex::new(Store::open(root)?));
        let routes = Registry::default();
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?);
        let listener = server.clone();
        let registry = routes.clone();
        thread::Builder::new()
            .name("audio-cache".into())
            .spawn(move || {
                while let Ok(req) = listener.recv() {
                    let t = registry
                        .lock()
                        .unwrap()
                        .get(req.url())
                        .and_then(Weak::upgrade);
                    if let Some(t) = t.filter(|t| t.active.load(Relaxed))
                        && matches!(req.method(), Method::Get | Method::Head)
                    {
                        thread::spawn(move || {
                            let _ = t.serve(req);
                        });
                    } else {
                        let _ = req.respond(Response::empty(404));
                    }
                }
            })?;
        Ok(Self {
            store,
            routes,
            server,
        })
    }

    pub fn resize(&self, bytes: u64) -> Result<()> {
        self.store.lock().unwrap().resize(bytes)
    }

    pub fn source(&self, client: &Client, id: &str, current: bool) -> Result<Source> {
        let account = client.credentials();
        let key = format!(
            "{:x}",
            md5::compute(format!("{}\0{}\0{id}", account.url, account.username))
        );
        let track = Arc::new(Track {
            token: rand::random(),
            upstream: client.stream(id)?,
            key,
            store: self.store.clone(),
            active: AtomicBool::new(true),
            busy: AtomicBool::new(false),
            current: AtomicBool::new(current),
            played: AtomicI64::new(0),
            progress: DownloadProgress::default(),
        });
        let path = format!("/{:032x}", track.token);
        let url = format!("http://{}{path}", self.server.server_addr());
        let mut routes = self.routes.lock().unwrap();
        routes.retain(|_, t| t.strong_count() > 0);
        routes.insert(path, Arc::downgrade(&track));
        Ok(Source { track, url })
    }
}

impl Drop for AudioCache {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).unwrap()
}

// mpv/FFmpeg uses single byte ranges for probing and seeking.
fn range(value: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = if a.is_empty() {
        (len.saturating_sub(b.parse().ok()?), len)
    } else {
        (
            a.parse().ok()?,
            if b.is_empty() {
                len
            } else {
                b.parse::<u64>().ok()?.saturating_add(1).min(len)
            },
        )
    };
    (start < end).then_some((start, end))
}

fn serve_range<R: Read>(
    req: Request,
    requested: Option<&str>,
    len: u64,
    mut headers: Vec<Header>,
    open: impl FnOnce(u64) -> io::Result<R>,
) -> io::Result<()> {
    headers.push(header("Accept-Ranges", "bytes"));
    let (status, start, end) = if let Some(value) = requested {
        let Some((a, b)) = range(value, len) else {
            req.respond(
                Response::empty(416)
                    .with_header(header("Content-Range", &format!("bytes */{len}"))),
            )?;
            return Ok(());
        };
        headers.push(header(
            "Content-Range",
            &format!("bytes {a}-{}/{len}", b - 1),
        ));
        (206, a, b)
    } else {
        (200, 0, len)
    };
    let reader = open(start)?;
    let size = end - start;
    req.respond(
        Response::new(
            StatusCode(status),
            headers,
            reader.take(size),
            Some(size as usize),
            None,
        )
        .with_chunked_threshold(usize::MAX),
    )?;
    Ok(())
}

impl Track {
    fn priority(&self) -> i64 {
        if self.current.load(Relaxed) {
            i64::MAX
        } else {
            0
        }
    }

    fn serve(self: Arc<Self>, req: Request) -> Result<()> {
        let requested = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("Range"))
            .map(|h| h.value.as_str().to_owned());
        let hit = self.store.lock().unwrap().lookup(&self.key).unwrap_or(None);
        if let Some(file) = hit {
            let len = file.metadata()?.len();
            self.progress.set(len, len);
            serve_range(req, requested.as_deref(), len, Vec::new(), |start| {
                let mut file = file;
                file.seek(SeekFrom::Start(start))?;
                Ok(file)
            })?;
            return Ok(());
        }
        let mut get = ureq::get(&self.upstream)
            .config()
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build()
            .header("Accept-Encoding", "identity");
        if let Some(value) = &requested {
            get = get.header("Range", value);
        }
        let response = get.call()?;
        let status = response.status().as_u16();
        ensure!(matches!(status, 200 | 206), "Unexpected media response");
        let fields = response.headers();
        let value = |name: &str| fields.get(name).and_then(|v| v.to_str().ok());
        let length = response.body().content_length();
        let full = status == 200
            || length.is_some_and(|n| {
                n > 0 && value("Content-Range") == Some(&format!("bytes 0-{}/{n}", n - 1))
            });
        let emulate = status == 200 && length.is_some();
        let headers = ["Content-Type", "Accept-Ranges", "Content-Range"]
            .into_iter()
            .filter(|name| !emulate || *name == "Content-Type")
            .filter_map(|name| value(name).map(|v| header(name, v)))
            .collect();
        let capture = full
            && req.method() == &Method::Get
            && !value("Content-Type")
                .is_some_and(|v| v.starts_with("text/") || v.contains("json") || v.contains("xml"))
            && !self.busy.swap(true, Relaxed);
        let mut reader = response.into_body().into_reader();
        let send = |r: &mut dyn Read| {
            // Some servers ignore Range. Expose a seekable stream to mpv
            // anyway, so it can locate an MP4 index at the end of the file.
            if let (200, Some(len)) = (status, length) {
                return serve_range(req, requested.as_deref(), len, headers, |start| {
                    if start != 0 && io::copy(&mut r.take(start), &mut io::sink())? != start {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    Ok(r)
                });
            }
            req.respond(
                Response::new(
                    StatusCode(status),
                    headers,
                    r,
                    length.map(|n| n as usize),
                    None,
                )
                .with_chunked_threshold(usize::MAX),
            )
        };
        if !capture {
            send(&mut reader)?;
            return Ok(());
        }
        let mut tee = Tee::new(&self, &mut reader, length);
        let sent = send(&mut tee);
        // A seek may close mpv's first socket and open a range request.
        // Finish the original download while this occurrence is still active.
        if sent.is_ok() && !tee.eof && tee.token.is_some() && self.active.load(Relaxed) {
            let _ = io::copy(&mut tee, &mut io::sink());
        }
        let complete = length.map_or(tee.eof, |n| n == tee.bytes) && self.active.load(Relaxed);
        tee.finish(complete);
        if !complete {
            self.busy.store(false, Relaxed);
        }
        sent?;
        Ok(())
    }
}

struct Tee<'a> {
    track: &'a Track,
    reader: &'a mut dyn Read,
    token: Option<u128>,
    bytes: u64,
    length: Option<u64>,
    eof: bool,
}

impl<'a> Tee<'a> {
    fn new(track: &'a Track, reader: &'a mut dyn Read, length: Option<u64>) -> Self {
        let token = {
            let mut store = track.store.lock().unwrap();
            (track.active.load(Relaxed)
                && store
                    .start(track.token, &track.key, length, track.priority())
                    .is_ok())
            .then_some(track.token)
        };
        Self {
            track,
            reader,
            token,
            bytes: 0,
            length,
            eof: false,
        }
    }

    fn finish(self, complete: bool) {
        if let Some(token) = self.token {
            let _ = self.track.store.lock().unwrap().finish(
                token,
                complete && self.track.active.load(Relaxed),
                self.track.played.load(Relaxed),
            );
        }
    }
}

impl Read for Tee<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.track.active.load(Relaxed) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        let n = self.reader.read(buf)?;
        if n == 0 {
            self.eof = true;
            return Ok(0);
        }
        self.bytes += n as u64;
        if let Some(total) = self.length {
            self.track.progress.set(self.bytes, total);
        }
        if let Some(token) = self.token {
            let mut store = self.track.store.lock().unwrap();
            if store
                .append(token, &buf[..n], self.track.priority())
                .is_err()
            {
                let _ = store.finish(token, false, 0);
                self.token = None;
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Credentials;
    use std::{fs, time::Instant};

    fn upstream(bytes: Vec<u8>) -> Result<(Client, thread::JoinHandle<()>)> {
        let server = Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?;
        let url = format!("http://{}", server.server_addr());
        let client = Client::new(Credentials::new(&url, "user", "test")?)?;
        let serve = thread::spawn(move || {
            let req = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let n = bytes.len();
            req.respond(
                Response::from_data(bytes)
                    .with_status_code(206)
                    .with_header(header("Content-Range", &format!("bytes 0-{}/{n}", n - 1)))
                    .with_chunked_threshold(usize::MAX),
            )
            .unwrap();
        });
        Ok((client, serve))
    }

    fn tone() -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(16036_u32.to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend(8000_u32.to_le_bytes());
        bytes.extend(16000_u32.to_le_bytes());
        bytes.extend(b"\x02\0\x10\0data");
        bytes.extend(16000_u32.to_le_bytes());
        for i in 0..8000 {
            let sample = (std::f32::consts::TAU * 900. * i as f32 / 8000.).sin();
            bytes.extend(((sample * 16000.) as i16).to_le_bytes());
        }
        bytes
    }

    fn fetch(source: &Source, range: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let res = ureq::get(&source.url)
            .config()
            .timeout_global(Some(Duration::from_secs(8)))
            .build()
            .header("Connection", "close")
            .header("Range", range)
            .call()?;
        ensure!(res.status() == 206);
        res.into_body().into_reader().read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn wait_for(f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "cache did not settle"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn download_progress_counts_only_the_current_stream() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = AudioCache::open(dir.path())?;
        let client = Client::new(Credentials::new("http://127.0.0.1:1", "user", "test")?)?;
        let source = cache.source(&client, "track", true)?;
        let other = cache.source(&client, "track", false)?;
        let progress = source.progress();
        assert_eq!(progress.fraction(), None);
        let mut data = &b"abcdefgh"[..];
        let mut tee = Tee::new(&source.track, &mut data, Some(8));
        tee.read_exact(&mut [0; 2])?;
        assert_eq!(progress.fraction(), Some(0.25));
        assert_eq!(other.progress().fraction(), None);
        tee.read_exact(&mut [0; 6])?;
        assert_eq!(progress.fraction(), Some(1.));
        let mut data = &b"xyz"[..];
        Tee::new(&other.track, &mut data, None).read_exact(&mut [0; 3])?;
        assert_eq!(other.progress().fraction(), None);
        Ok(())
    }

    #[test]
    fn one_stream_feeds_player_then_replays_offline() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (client, server) = upstream(tone())?;
        let cache = AudioCache::open(dir.path())?;
        cache.resize(100000)?;
        let source = cache.source(&client, "track", true)?;
        assert_eq!(fetch(&source, "bytes=0-")?, tone());
        assert_eq!(source.progress().fraction(), Some(1.));
        server.join().unwrap();
        wait_for(|| {
            cache
                .store
                .lock()
                .unwrap()
                .lookup(&source.track.key)
                .unwrap()
                .is_some()
        });
        source.listen();
        drop(source);
        drop(cache);

        let cache = AudioCache::open(dir.path())?;
        cache.resize(100000)?;
        let source = cache.source(&client, "track", true)?;
        assert_eq!(fetch(&source, "bytes=400-799")?, &tone()[400..800]);
        assert_eq!(source.progress().fraction(), Some(1.));
        assert_eq!(fetch(&source, "bytes=-64")?, &tone()[15980..]);
        assert!(fetch(&source, "bytes=99999-").is_err());
        let other = Client::new(Credentials::new(
            &client.credentials().url,
            "other",
            "test",
        )?)?;
        let other = cache.source(&other, "track", true)?;
        assert!(fetch(&other, "bytes=0-").is_err());
        cache.resize(0)?;
        assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
        Ok(())
    }

    #[test]
    fn truncated_stream_is_unavailable_offline_and_can_be_downloaded_again() -> Result<()> {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };

        let dir = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let client = Client::new(Credentials::new(&url, "user", "test")?)?;
        let open = || -> Result<_> {
            let cache = AudioCache::open(dir.path())?;
            cache.resize(100000)?;
            let source = cache.source(&client, "track", true)?;
            Ok((cache, source))
        };
        let (cache, source) = open()?;
        let cut = thread::spawn(move || -> io::Result<_> {
            let (mut socket, _) = listener.accept()?;
            socket.set_read_timeout(Some(Duration::from_secs(5)))?;
            for line in BufReader::new(&socket).lines() {
                if line?.is_empty() {
                    break;
                }
            }
            let bytes = tone();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )?;
            socket.write_all(&bytes[..bytes.len() / 2])?;
            Ok(listener)
        });
        assert!(fetch(&source, "bytes=0-").is_err());
        assert!(matches!(source.progress().fraction(), Some(f) if f > 0. && f < 1.));
        let listener = cut.join().unwrap()?;
        wait_for(|| !source.track.busy.load(Relaxed));
        drop((source, cache));

        // Keep the address and account unchanged through the outage and retry.
        let server = Server::from_listener(listener, None).map_err(anyhow::Error::from_boxed)?;
        let serve = thread::spawn(move || -> io::Result<()> {
            let next = || -> io::Result<Request> {
                server
                    .recv_timeout(Duration::from_secs(5))?
                    .ok_or(io::ErrorKind::TimedOut.into())
            };
            next()?.respond(Response::empty(503))?;
            next()?.respond(Response::from_data(tone()).with_chunked_threshold(usize::MAX))
        });
        let (cache, source) = open()?;
        assert!(fetch(&source, "bytes=0-").is_err());
        assert_eq!(fetch(&source, "bytes=0-")?, tone());
        serve.join().unwrap()?;
        wait_for(|| {
            cache
                .store
                .lock()
                .unwrap()
                .lookup(&source.track.key)
                .unwrap()
                .is_some()
        });
        drop((source, cache));
        let (_cache, source) = open()?;
        assert_eq!(fetch(&source, "bytes=0-")?, tone());
        Ok(())
    }

    #[test]
    fn seek_works_when_server_ignores_range() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = AudioCache::open(dir.path())?;
        let server = Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?;
        let url = format!("http://{}", server.server_addr());
        let client = Client::new(Credentials::new(&url, "user", "test")?)?;
        let source = cache.source(&client, "track", true)?;
        let serve = thread::spawn(move || {
            for _ in 0..2 {
                let req = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                req.respond(Response::from_data(tone()).with_chunked_threshold(usize::MAX))
                    .unwrap();
            }
        });
        assert_eq!(fetch(&source, "bytes=0-")?, tone());
        assert_eq!(fetch(&source, "bytes=700-800")?, &tone()[700..801]);
        serve.join().unwrap();
        Ok(())
    }

    #[test]
    fn disabling_disk_cache_keeps_streaming() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (client, server) = upstream(tone())?;
        let cache = AudioCache::open(dir.path())?;
        cache.resize(0)?;
        let source = cache.source(&client, "track", true)?;
        assert_eq!(fetch(&source, "bytes=0-")?, tone());
        assert_eq!(source.progress().fraction(), Some(1.));
        server.join().unwrap();
        assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
        Ok(())
    }
}
