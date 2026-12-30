use super::http::header;
use super::*;
use crate::Credentials;
use anyhow::ensure;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::mpsc,
    time::Instant,
};
use tiny_http::Request;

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
fn same_recording_shares_download_and_progress_across_occurrences() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(100000)?;
    let (client, server) = upstream(tone())?;
    let source = cache.source(&client, "track", true)?;
    let other = cache.source(&client, "track", false)?;
    let different = cache.source(&client, "other", false)?;
    assert!(Arc::ptr_eq(source.track(), other.track()));
    let progress = source.progress();
    drop(source);
    server.join().unwrap();
    wait_for(|| progress.finished());
    assert_eq!(other.progress().fraction(), Some(1.));
    assert_eq!(different.progress().fraction(), None);
    assert_eq!(fetch(&other, "bytes=0-")?, tone());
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
            .manager
            .store()
            .unwrap()
            .lookup(&source.track().key, Default::default())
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
fn a_revoked_route_cannot_invalidate_a_new_download_of_the_same_track() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    let download = |body: &str| -> Result<_> {
        cache.resize(1000)?;
        let source = cache.source(&origin.client, "track", true)?;
        let mut socket = origin.request("track", "bytes=0-")?;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        assert_eq!(fetch(&source, "bytes=0-")?, body.as_bytes());
        Ok(source)
    };
    let old = download("first")?;
    cache.clear()?;
    drop(download("second")?);
    old.invalidate();
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 1);
    let replay = cache.source(&origin.client, "track", true)?;
    assert_eq!(fetch(&replay, "bytes=0-")?, b"second");
    origin.quiet();
    replay.invalidate();
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
    Ok(())
}

#[test]
fn cached_recording_follows_catalog_versions_without_disturbing_an_active_lease() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let mut db = crate::Library::open(dir.path(), None)?;
    let mut catalog = crate::Snapshot {
        songs: vec![crate::Record {
            id: "track".into(),
            duration: 31.,
            size: Some(1000),
            ..Default::default()
        }],
        ..Default::default()
    };
    db.replace(&catalog)?;
    let open = || -> Result<_> {
        let cache = AudioCache::open(dir.path())?;
        cache.resize(1000)?;
        Ok(cache)
    };
    let serve = |body: &str| -> Result<()> {
        let mut socket = origin.request("track", "bytes=0-")?;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        Ok(())
    };
    let cache = open()?;
    let source = cache.source(&origin.client, "track", true)?;
    serve("first")?;
    assert_eq!(fetch(&source, "bytes=0-")?, b"first");
    drop((source, cache));
    // Rounding and presentation-only metadata are not evidence of new audio.
    catalog.songs[0].title = "Renamed".into();
    catalog.songs[0].cover = "other".into();
    catalog.songs[0].duration = 31.7;
    db.replace(&catalog)?;
    let cache = open()?;
    let current = cache.source(&origin.client, "track", true)?;
    assert_eq!(fetch(&current, "bytes=0-")?, b"first");
    catalog.songs[0].duration = 75.;
    db.replace(&catalog)?;
    assert_eq!(fetch(&current, "bytes=1-3")?, b"irs");
    origin.quiet();
    drop(current);
    // Same ID and same response length, new duration. Revalidate on replay.
    let updated = cache.source(&origin.client, "track", true)?;
    serve("newer")?;
    assert_eq!(fetch(&updated, "bytes=0-")?, b"newer");
    drop((updated, cache));
    let cache = open()?;
    assert_eq!(
        fetch(&cache.source(&origin.client, "track", true)?, "bytes=0-")?,
        b"newer"
    );
    origin.quiet();
    // Pinned copies remain user-managed even if only the source size changes.
    assert!(cache.set_pinned(&origin.client, "track", true)?);
    catalog.songs[0].size = Some(2000);
    db.replace(&catalog)?;
    assert_eq!(
        fetch(&cache.source(&origin.client, "track", true)?, "bytes=0-")?,
        b"newer"
    );
    origin.quiet();
    assert!(cache.set_pinned(&origin.client, "track", false)?);
    let latest = cache.source(&origin.client, "track", true)?;
    serve("latest")?;
    assert_eq!(fetch(&latest, "bytes=0-")?, b"latest");
    drop((latest, cache));
    catalog.songs[0].duration = 0.;
    catalog.songs[0].size = None;
    db.replace(&catalog)?;
    let cache = open()?;
    assert_eq!(
        fetch(&cache.source(&origin.client, "track", true)?, "bytes=2-")?,
        b"test"
    );
    origin.quiet();
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 1);
    Ok(())
}

#[test]
fn failed_replacement_preserves_the_last_complete_recording_and_retries_later() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let mut db = crate::Library::open(dir.path(), None)?;
    let mut catalog = crate::Snapshot {
        songs: vec![crate::Record {
            id: "x".into(),
            duration: 31.,
            ..Default::default()
        }],
        ..Default::default()
    };
    db.replace(&catalog)?;
    let open = || -> Result<_> {
        let cache = AudioCache::open(dir.path())?;
        cache.resize(100)?;
        let source = cache.source(&origin.client, "x", true)?;
        Ok((cache, source))
    };
    let reply = |body: &str| -> Result<()> {
        let mut socket = origin.request("x", "bytes=0-")?;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n{body}"
        )?;
        Ok(())
    };
    let (cache, source) = open()?;
    reply("first")?;
    assert_eq!(fetch(&source, "bytes=0-")?, b"first");
    drop((source, cache));
    catalog.songs[0].duration = 65.;
    db.replace(&catalog)?;
    // Part of the new response was exposed. Never complete it with old bytes.
    let (cache, source) = open()?;
    reply("new")?;
    wait_for(|| source.progress().finished());
    assert!(source.interrupted());
    source.invalidate();
    drop((source, cache));
    for offline in [false, true] {
        let (cache, source) = open()?;
        if offline {
            let mut socket = origin.request("x", "bytes=0-")?;
            write!(
                socket,
                "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )?;
        } else {
            reply("")?;
        }
        assert_eq!(fetch(&source, "bytes=0-")?, b"first");
        assert_eq!(source.progress().fraction(), Some(1.));
        drop((source, cache));
    }
    let (cache, source) = open()?;
    reply("newer")?;
    assert_eq!(fetch(&source, "bytes=0-")?, b"newer");
    drop((source, cache));
    let (_cache, source) = open()?;
    assert_eq!(fetch(&source, "bytes=0-")?, b"newer");
    origin.quiet();
    Ok(())
}

#[test]
fn truncated_stream_is_unavailable_offline_and_can_be_downloaded_again() -> Result<()> {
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
    wait_for(|| source.progress().finished());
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
            .manager
            .store()
            .unwrap()
            .lookup(&source.track().key, Default::default())
            .unwrap()
            .is_some()
    });
    drop((source, cache));
    let (_cache, source) = open()?;
    assert_eq!(fetch(&source, "bytes=0-")?, tone());
    Ok(())
}

#[test]
fn seek_works_without_disk_when_server_ignores_range() -> Result<()> {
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
    for cache in [AudioCache::open(dir.path())?, AudioCache::streaming()?] {
        let (client, server) = upstream(tone())?;
        cache.resize(0)?;
        let source = cache.source(&client, "track", true)?;
        assert!(source.url.starts_with("http://127.0.0.1:") && !source.url.contains('?'));
        assert_eq!(fetch(&source, "bytes=0-")?, tone());
        assert!(source.progress().ranges().is_empty());
        server.join().unwrap();
    }
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
    Ok(())
}

#[test]
fn oversized_recording_reuses_the_initial_range_for_a_plain_get() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (client, server) = upstream(data())?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(BLOCK as u64)?;
    let source = cache.source(&client, "track", true)?;
    let response = ureq::get(&source.url)
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()?;
    assert_eq!(response.status(), 200);
    assert!(!response.headers().contains_key("content-range"));
    let mut bytes = vec![];
    response.into_body().into_reader().read_to_end(&mut bytes)?;
    assert_eq!(bytes, data());
    server.join().unwrap();
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
    Ok(())
}

#[test]
fn diskless_seek_rejects_an_incorrect_upstream_offset() -> Result<()> {
    let (client, server) = upstream(vec![0; 1024])?;
    let cache = AudioCache::streaming()?;
    let source = cache.source(&client, "track", true)?;
    let response = ureq::get(&source.url)
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .build()
        .header("Range", "bytes=900-999")
        .call()?;
    assert_eq!(response.status(), 502);
    server.join().unwrap();
    Ok(())
}

// Hold the origin at a known byte boundary. A reader must make progress
// while the gate is closed, including when mpv has not opened the URL yet.
struct Origin {
    client: Client,
    listener: TcpListener,
}

const BLOCK: usize = 32768;
const SIZE: usize = BLOCK * 16;
fn data() -> Vec<u8> {
    (0..SIZE).map(|i| (i % 251) as u8).collect()
}

impl Origin {
    fn new() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}", listener.local_addr()?);
        Ok(Self {
            client: Client::new(Credentials::new(&url, "user", "test")?)?,
            listener,
        })
    }

    fn request(&self, id: &str, range: &str) -> Result<std::net::TcpStream> {
        let start = Instant::now();
        let mut socket = loop {
            match self.listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    ensure!(start.elapsed() < Duration::from_secs(5), "no request");
                    thread::sleep(Duration::from_millis(2));
                }
                Err(e) => return Err(e.into()),
            }
        };
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        socket.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut lines = BufReader::new(&mut socket).lines();
        let path = lines.next().unwrap()?;
        ensure!(path.contains(&format!("&id={id}&")), "wrong track");
        let mut found = false;
        for line in lines {
            let line = line?;
            if line.is_empty() {
                break;
            }
            found |= line.eq_ignore_ascii_case(&format!("range: {range}"));
        }
        ensure!(found, "wrong range, expected {range}");
        Ok(socket)
    }

    fn quiet(&self) {
        assert!(matches!(self.listener.accept(),Err(e) if e.kind()==io::ErrorKind::WouldBlock));
    }

    fn begin(&self, id: &str, ranges: bool) -> Result<std::net::TcpStream> {
        let mut s = self.request(id, "bytes=0-")?;
        if ranges {
            write!(
                s,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{SIZE}\r\n",
                SIZE - 1
            )?;
        } else {
            write!(s, "HTTP/1.1 200 OK\r\n")?;
        }
        write!(s, "Content-Length: {SIZE}\r\nConnection: close\r\n\r\n")?;
        s.write_all(&data()[..BLOCK])?;
        Ok(s)
    }

    fn partial(&self, id: &str, from: usize, end: usize) -> Result<std::net::TcpStream> {
        let mut s = self.request(id, &format!("bytes={from}-{}", end - 1))?;
        write!(
            s,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{SIZE}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            end - 1,
            end - from
        )?;
        Ok(s)
    }
}

#[test]
fn sparse_seek_reads_before_eof_and_replays_every_byte_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let mut first = origin.begin("a", true)?;
    let progress = source.progress();
    wait_for(|| progress.fraction() == Some(1. / 16.));
    assert_eq!(fetch(&source, "bytes=44-200")?, &data()[44..201]);
    let offset = SIZE * 3 / 4;
    thread::scope(|scope| -> Result<()> {
        let seek = scope.spawn(|| fetch(&source, &format!("bytes={offset}-")));
        let mut extra = origin.request("a", &format!("bytes={offset}-{}", SIZE - 1))?;
        write!(
            extra,
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {offset}-{}/{SIZE}\r\nConnection: close\r\n\r\n",
            SIZE - offset,
            SIZE - 1
        )?;
        extra.write_all(&data()[offset..])?;
        assert_eq!(seek.join().unwrap()?, &data()[offset..]);
        Ok(())
    })?;
    assert_eq!(progress.ranges(), [(0., 1. / 16.), (0.75, 1.)]);
    assert!(!progress.finished());
    assert!(!cache.set_pinned(&origin.client, "a", true)?);
    assert_eq!(fetch(&source, "bytes=-64")?, &data()[SIZE - 64..]);
    first.write_all(&data()[BLOCK..offset])?;
    wait_for(|| progress.finished());
    assert_eq!(progress.ranges(), [(0., 1.)]);
    origin.quiet();
    drop((source, cache, first));
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    assert_eq!(fetch(&source, "bytes=0-")?, data());
    origin.quiet();
    Ok(())
}

#[test]
fn ignored_range_waits_for_one_copy_and_shutdown_revokes_routes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let mut first = origin.begin("a", false)?;
    assert_eq!(fetch(&source, "bytes=100-199")?, &data()[100..200]);
    thread::scope(|scope| -> Result<()> {
        let pending = scope.spawn(|| fetch(&source, "bytes=-64"));
        first.write_all(&data()[BLOCK..])?;
        assert_eq!(pending.join().unwrap()?, &data()[SIZE - 64..]);
        Ok(())
    })?;
    origin.quiet();
    let route = source.url.clone();
    drop(source);
    assert!(matches!(
        ureq::get(route).call(),
        Err(ureq::Error::StatusCode(404))
    ));
    Ok(())
}

#[test]
fn full_response_advertising_ranges_can_still_seek_immediately() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let mut first = origin.request("a", "bytes=0-")?;
    write!(
        first,
        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {SIZE}\r\nConnection: close\r\n\r\n"
    )?;
    first.write_all(&data()[..BLOCK])?;
    thread::scope(|scope| -> Result<()> {
        let seek = scope.spawn(|| fetch(&source, "bytes=-64"));
        let mut tail = origin.partial("a", SIZE - 64, SIZE)?;
        tail.write_all(&data()[SIZE - 64..])?;
        assert_eq!(seek.join().unwrap()?, &data()[SIZE - 64..]);
        Ok(())
    })?;
    first.write_all(&data()[BLOCK..SIZE - 64])?;
    wait_for(|| source.progress().finished());
    assert_eq!(fetch(&source, "bytes=0-")?, data());
    origin.quiet();
    Ok(())
}

#[test]
fn preload_two_in_order_and_promote_without_reopening() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(3 * SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let upcoming = [
        cache.source(&origin.client, "b", false)?,
        cache.source(&origin.client, "c", false)?,
    ];
    cache.preload(&source, &upcoming);
    let mut a = origin.begin("a", true)?;
    wait_for(|| source.progress().fraction() == Some(1. / 16.));
    source.playhead(1., 120.);
    origin.quiet();
    a.write_all(&data()[BLOCK..BLOCK * 4])?;
    wait_for(|| source.progress().fraction() == Some(0.25));
    source.playhead(1., 120.);
    let mut b = origin.begin("b", true)?;
    a.write_all(&data()[BLOCK * 4..])?;
    wait_for(|| source.progress().finished());
    wait_for(|| upcoming[0].progress().fraction() == Some(1. / 16.));
    origin.quiet();
    let current = cache.source(&origin.client, "b", true)?;
    cache.preload(&current, &upcoming[1..]);
    drop((upcoming, source));
    assert_eq!(fetch(&current, "bytes=0-200")?, &data()[..201]);
    b.write_all(&data()[BLOCK..])?;
    wait_for(|| current.progress().finished());
    assert_eq!(fetch(&current, "bytes=0-")?, data());
    origin.quiet();
    Ok(())
}

#[test]
fn queue_reorder_pauses_the_demoted_transfer_and_reuses_both_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(3 * SIZE as u64)?;
    let current = cache.source(&origin.client, "a", true)?;
    let mut next = [
        cache.source(&origin.client, "b", false)?,
        cache.source(&origin.client, "c", false)?,
    ];
    cache.preload(&current, &next);
    let mut a = origin.begin("a", true)?;
    a.write_all(&data()[BLOCK..])?;
    let mut b = origin.begin("b", true)?;
    wait_for(|| next[0].progress().fraction() == Some(1. / 16.));
    next.swap(0, 1);
    cache.preload(&current, &next);
    let mut c = origin.begin("c", true)?;
    b.write_all(&data()[BLOCK..2 * BLOCK])?;
    let (release, resumed) = mpsc::channel();
    thread::scope(|scope| -> Result<()> {
        scope.spawn(|| {
            cache.manager.wait_for_turn(next[1].track());
            release.send(()).unwrap();
        });
        assert!(resumed.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(!next[1].progress().finished());
        c.write_all(&data()[BLOCK..])?;
        resumed.recv_timeout(Duration::from_secs(3))?;
        Ok(())
    })?;
    b.write_all(&data()[2 * BLOCK..])?;
    assert_eq!(fetch(&next[1], "bytes=0-")?, data());
    assert_eq!(fetch(&next[0], "bytes=0-")?, data());
    origin.quiet();
    Ok(())
}

#[test]
fn completed_preloads_chain_without_player_and_pins_survive_cache_clear() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(3 * SIZE as u64)?;
    let current = cache.source(&origin.client, "a", true)?;
    let next = [
        cache.source(&origin.client, "b", false)?,
        cache.source(&origin.client, "c", false)?,
    ];
    cache.preload(&current, &next);
    for id in ["a", "b", "c"] {
        let mut s = origin.begin(id, true)?;
        s.write_all(&data()[BLOCK..])?;
    }
    wait_for(|| next[1].progress().finished());
    assert!(cache.set_pinned(&origin.client, "b", true)?);
    drop((current, next));
    cache.resize(0)?;
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 1);
    drop(cache);
    let cache = AudioCache::open(dir.path())?;
    let saved = cache.source(&origin.client, "b", true)?;
    assert_eq!(fetch(&saved, "bytes=0-")?, data());
    origin.quiet();
    drop(saved);
    cache.clear()?;
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
    Ok(())
}

#[test]
fn abandoned_partial_releases_space_and_wakes_pending_readers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let _a = origin.begin("a", false)?;
    wait_for(|| source.progress().fraction().is_some());
    let track = source.track().clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = track.read(SIZE as u64 - 1, true, &mut [0]);
        let _ = tx.send(result);
    });
    drop(source);
    assert!(rx.recv_timeout(Duration::from_secs(2))?.is_err());
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
    let next = cache.source(&origin.client, "b", true)?;
    let mut b = origin.begin("b", false)?;
    b.write_all(&data()[BLOCK..])?;
    wait_for(|| next.progress().finished());
    assert_eq!(next.progress().fraction(), Some(1.));
    Ok(())
}

#[test]
fn interrupted_range_resumes_at_first_missing_byte() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    drop(origin.begin("a", true)?);
    let mut resume = origin.partial("a", BLOCK, SIZE)?;
    resume.write_all(&data()[BLOCK..])?;
    assert_eq!(fetch(&source, "bytes=0-")?, data());
    assert!(cache.set_pinned(&origin.client, "a", true)?);
    origin.quiet();
    Ok(())
}

#[test]
fn failed_preload_retries_on_promotion_before_mpv_opens_the_url() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(2 * SIZE as u64)?;
    let current = cache.source(&origin.client, "a", true)?;
    let next = [
        cache.source(&origin.client, "b", false)?,
        cache.source(&origin.client, "c", false)?,
    ];
    cache.preload(&current, &next);
    let mut a = origin.begin("a", true)?;
    a.write_all(&data()[BLOCK..])?;
    let mut b = origin.request("b", "bytes=0-")?;
    write!(
        b,
        "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;
    let mut c = origin.begin("c", true)?;
    c.write_all(&data()[BLOCK..])?;
    wait_for(|| next[1].progress().finished());
    assert!(next[0].progress().ranges().is_empty());
    assert_eq!(next[1].progress().fraction(), Some(1.));
    cache.preload(&next[0], &next[1..]);
    let mut retry = origin.begin("b", true)?;
    retry.write_all(&data()[BLOCK..])?;
    assert_eq!(fetch(&next[0], "bytes=0-")?, data());
    origin.quiet();
    Ok(())
}

#[test]
fn shrinking_cache_keeps_current_or_continues_streaming_at_the_reader_offset() -> Result<()> {
    resize_while_streaming(SIZE, "original")
}

#[test]
fn disabling_cache_during_playback_rejects_a_changed_size_or_tag() -> Result<()> {
    resize_while_streaming(SIZE + 1, "original")?;
    resize_while_streaming(SIZE, "changed")
}

fn resize_while_streaming(total: usize, tag: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(2 * SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    cache.preload(&source, &[]);
    let mut first = origin.request("a", "bytes=0-")?;
    write!(
        first,
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{SIZE}\r\nContent-Length: {SIZE}\r\nETag: \"original\"\r\nConnection: close\r\n\r\n",
        SIZE - 1
    )?;
    first.write_all(&data()[..BLOCK])?;
    wait_for(|| source.progress().fraction() == Some(1. / 16.));
    cache.resize(SIZE as u64)?;
    first.write_all(&data()[BLOCK..2 * BLOCK])?;
    wait_for(|| source.progress().fraction() == Some(2. / 16.));
    let mut reader = ureq::get(&source.url)
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .header("Connection", "close")
        .call()?
        .into_body()
        .into_reader();
    let mut bytes = vec![0; 2 * BLOCK];
    reader.read_exact(&mut bytes)?;
    cache.resize(0)?;
    first.write_all(&data()[2 * BLOCK..3 * BLOCK])?;
    let offset = 2 * BLOCK;
    let mut s = origin.request("a", &format!("bytes={offset}-"))?;
    write!(
        s,
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {offset}-{}/{total}\r\nContent-Length: {}\r\nETag: \"{tag}\"\r\nConnection: close\r\n\r\n",
        SIZE - 1,
        SIZE - offset
    )?;
    if total == SIZE && tag == "original" {
        s.write_all(&data()[offset..])?;
        reader.read_to_end(&mut bytes)?;
        assert_eq!(bytes, data());
    } else {
        let _ = s.write_all(&vec![255; SIZE - offset]);
        drop(s);
        assert!(reader.read_to_end(&mut bytes).is_err());
        assert_eq!(bytes, &data()[..offset]);
    }
    assert!(source.progress().ranges().is_empty());
    assert_eq!(fs::read_dir(dir.path().join("audio"))?.count(), 0);
    origin.quiet();
    Ok(())
}

#[test]
fn returning_to_the_beginning_does_not_wait_for_a_stalled_tail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let mut first = origin.begin("a", true)?;
    let middle = SIZE / 2;
    thread::scope(|scope| -> Result<()> {
        let seek = scope.spawn(|| fetch(&source, &format!("bytes={middle}-{}", middle + 99)));
        let mut extra = origin.partial("a", middle, SIZE)?;
        extra.write_all(&data()[middle..middle + BLOCK])?;
        assert_eq!(seek.join().unwrap()?, &data()[middle..middle + 100]);
        wait_for(|| source.progress().fraction() == Some(2. / 16.));
        assert_eq!(fetch(&source, "bytes=0-99")?, &data()[..100]);
        first.write_all(&data()[BLOCK..middle])?;
        let mut hole = origin.partial("a", middle + BLOCK, SIZE)?;
        hole.write_all(&data()[middle + BLOCK..])?;
        assert_eq!(fetch(&source, "bytes=0-")?, data());
        Ok(())
    })?;
    origin.quiet();
    Ok(())
}

#[test]
fn second_seek_keeps_intermediate_span_and_only_requests_the_hole() -> Result<()> {
    seek_twice(AfterSeek::Finish)
}

#[test]
fn interrupted_old_range_does_not_cancel_the_latest_seek() -> Result<()> {
    seek_twice(AfterSeek::InterruptOldRange)
}

#[test]
fn replaying_a_partial_span_continues_before_the_first_response_resumes() -> Result<()> {
    seek_twice(AfterSeek::ReplayMiddle)
}

enum AfterSeek {
    Finish,
    InterruptOldRange,
    ReplayMiddle,
}

fn seek_twice(scenario: AfterSeek) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let mut first = origin.begin("a", true)?;
    let progress = source.progress();
    wait_for(|| progress.fraction() == Some(1. / 16.));
    let middle = SIZE / 2;
    let tail = SIZE - BLOCK;
    let respond = |from: usize, end: usize| -> Result<_> {
        let mut s = origin.request("a", &format!("bytes={from}-{}", end - 1))?;
        // Serve all bytes after the requested start, even for a bounded
        // range. Some servers only honor the first half of a Range header.
        write!(
            s,
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{SIZE}\r\nConnection: close\r\n\r\n",
            SIZE - from,
            SIZE - 1
        )?;
        Ok(s)
    };
    thread::scope(|scope| -> Result<()> {
        let seek = scope.spawn(|| fetch(&source, &format!("bytes={middle}-{}", middle + 99)));
        let mut extra = respond(middle, SIZE)?;
        extra.write_all(&data()[middle..middle + BLOCK])?;
        assert_eq!(seek.join().unwrap()?, &data()[middle..middle + 100]);
        wait_for(|| progress.fraction() == Some(2. / 16.));
        let next = scope.spawn(|| fetch(&source, &format!("bytes={tail}-")));
        wait_for(
            || matches!(&*source.track().state.lock().unwrap(),State::Local(l) if l.seek==Some(tail as u64)),
        );
        // The outstanding read on the old connection can either succeed
        // or fail after the player has requested another offset.
        if matches!(scenario, AfterSeek::InterruptOldRange) {
            drop(extra);
        } else {
            extra.write_all(&data()[middle + BLOCK..middle + 2 * BLOCK])?;
        }
        let mut last = respond(tail, SIZE)?;
        last.write_all(&data()[tail..])?;
        assert_eq!(next.join().unwrap()?, &data()[tail..]);
        Ok(())
    })?;
    let spans = progress.ranges();
    assert_eq!(spans.len(), 3);
    let from = (spans[1].1 * SIZE as f32) as usize;
    let fill_hole = || -> Result<()> {
        respond(from, tail)?.write_all(&data()[from..])?;
        Ok(())
    };
    if matches!(scenario, AfterSeek::ReplayMiddle) {
        thread::scope(|scope| -> Result<()> {
            let replay = scope.spawn(|| fetch(&source, &format!("bytes={middle}-")));
            fill_hole()?;
            assert_eq!(replay.join().unwrap()?, &data()[middle..]);
            Ok(())
        })?;
        first.write_all(&data()[BLOCK..middle])?;
    } else {
        first.write_all(&data()[BLOCK..middle])?;
        fill_hole()?;
    }
    wait_for(|| progress.finished());
    assert_eq!(fetch(&source, "bytes=0-")?, data());
    assert_eq!(progress.ranges(), [(0., 1.)]);
    origin.quiet();
    Ok(())
}

#[test]
fn changed_or_unsupported_range_falls_back_to_the_open_copy() -> Result<()> {
    for reply in [
        "200 OK\r\nContent-Length: 524288",
        "206 Partial Content\r\nContent-Range: bytes 524224-524287/524289\r\nContent-Length: 64",
        "206 Partial Content\r\nContent-Range: bytes 524224-524287/524288\r\nContent-Length: 64\r\nETag: \"different\"",
    ] {
        let dir = tempfile::tempdir()?;
        let origin = Origin::new()?;
        let cache = AudioCache::open(dir.path())?;
        cache.resize(SIZE as u64)?;
        let source = cache.source(&origin.client, "a", true)?;
        let mut first = origin.request("a", "bytes=0-")?;
        write!(
            first,
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {SIZE}\r\nContent-Range: bytes 0-{}/{SIZE}\r\nETag: \"original\"\r\nConnection: close\r\n\r\n",
            SIZE - 1
        )?;
        first.write_all(&data()[..BLOCK])?;
        thread::scope(|scope| -> Result<()> {
            let seek = scope.spawn(|| fetch(&source, "bytes=-64"));
            let mut s = origin.request("a", &format!("bytes={}-{}", SIZE - 64, SIZE - 1))?;
            write!(s, "HTTP/1.1 {reply}\r\nConnection: close\r\n\r\n")?;
            let _ = s.write_all(&[255; 64]);
            drop(s);
            first.write_all(&data()[BLOCK..])?;
            assert_eq!(seek.join().unwrap()?, &data()[SIZE - 64..]);
            Ok(())
        })?;
        wait_for(|| source.progress().finished());
        assert_eq!(fetch(&source, "bytes=0-")?, data());
        origin.quiet();
    }
    Ok(())
}

#[test]
fn unknown_length_streams_before_the_final_chunk_then_becomes_seekable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let origin = Origin::new()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(SIZE as u64)?;
    let source = cache.source(&origin.client, "a", true)?;
    let mut first = origin.request("a", "bytes=0-")?;
    write!(
        first,
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{BLOCK:x}\r\n"
    )?;
    first.write_all(&data()[..BLOCK])?;
    write!(first, "\r\n")?;
    let mut reader = ureq::get(&source.url)
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()?
        .into_body()
        .into_reader();
    let mut buf = vec![0; 1024];
    reader.read_exact(&mut buf)?;
    assert_eq!(buf, &data()[..1024]);
    assert_eq!(source.progress().fraction(), None);
    write!(first, "{:x}\r\n", SIZE - BLOCK)?;
    first.write_all(&data()[BLOCK..])?;
    write!(first, "\r\n0\r\n\r\n")?;
    reader.read_to_end(&mut buf)?;
    assert_eq!(buf, data());
    wait_for(|| source.progress().finished());
    assert_eq!(fetch(&source, "bytes=-32")?, &data()[SIZE - 32..]);
    origin.quiet();
    Ok(())
}
