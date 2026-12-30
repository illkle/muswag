//! Exercise the real worker, IPC and HTTP stack with a gated, silent WAV.
//! Waiting for the entire successor, or opening it twice, fails the test.
use super::*;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::mpsc;
use tiny_http::{Header, Response, Server, StatusCode};

fn silence(seconds: u32) -> Vec<u8> {
    let length = 176400 * seconds;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + length).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend(44100_u32.to_le_bytes());
    wav.extend(176400_u32.to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend(length.to_le_bytes());
    wav.resize(44 + length as usize, 0);
    wav
}

struct Gated {
    data: io::Cursor<Vec<u8>>,
    gate: Option<mpsc::Receiver<()>>,
}

impl Read for Gated {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.data.position() >= 256 * 1024
            && let Some(gate) = self.gate.take()
        {
            gate.recv_timeout(Duration::from_secs(12))
                .map_err(|_| io::ErrorKind::TimedOut)?;
        }
        self.data.read(buf)
    }
}

fn until(state: &mut State, rx: &Receiver<Request>, ready: impl Fn(&State) -> bool) -> Result<()> {
    let start = Instant::now();
    while !ready(state) {
        ensure!(start.elapsed() < Duration::from_secs(8), "playback timeout");
        if let Ok(request) = rx.try_recv() {
            state.handle(request)?;
        } else {
            thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(())
}

fn fixture(dir: &std::path::Path) -> Result<(State, Receiver<Request>, Server)> {
    let server = Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?;
    let (state, rx) = playback(dir, &format!("http://{}", server.server_addr()))?;
    Ok((state, rx, server))
}

fn playback(dir: &std::path::Path, url: &str) -> Result<(State, Receiver<Request>)> {
    let (mut s, _events) = state(dir)?;
    let (tx, rx) = unbounded();
    s.tx = tx;
    s.client = Some(Client::new(Credentials::new(url, "fixture", "fixture")?)?);
    s.engine = Some(engine::discover("", "")?);
    s.prefs.audio_device = "null".into();
    let cache = audio::AudioCache::open(dir)?;
    cache.resize(10_000_000)?;
    s.audio = Some(cache);
    Ok((s, rx))
}

#[test]
#[ignore = "requires mpv"]
fn consecutive_remote_skips_replace_the_prefetch_and_resume_playback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, rx, server) = fixture(dir.path())?;
    let server = Arc::new(server);
    let responder = thread::spawn({
        let server = server.clone();
        move || {
            while let Ok(Some(req)) = server.recv_timeout(Duration::from_secs(12)) {
                // Rapid navigation can cancel a speculative request mid-response.
                let _ = req
                    .respond(Response::from_data(silence(10)).with_chunked_threshold(usize::MAX));
            }
        }
    });
    s.play_group(
        ["a", "b", "c", "d", "e"].map(str::to_owned).to_vec(),
        "fixture".into(),
        false,
    )?;
    let playing = |s: &State| s.playing && !s.buffering && s.position > 0.1;
    until(&mut s, &rx, playing)?;
    let session = s.session;
    for expected in ["c", "e"] {
        let load = s.player.as_ref().unwrap().generation();
        // Both keys were read before the worker got around to the first one.
        let mut press = |key| s.handle(Request::Playback(session, load, Update::Remote(key)));
        press(Remote::Next)?;
        press(Remote::SetPlaying(false))?;
        press(Remote::Next)?;
        assert!(!s.playing);
        s.handle(Request::Playback(session, load, Update::Ended))?;
        s.handle(Request::Playback(
            session - 1,
            load,
            Update::Remote(Remote::Previous),
        ))?;
        s.handle(Request::Playback(
            session,
            load,
            Update::Remote(Remote::SetPlaying(true)),
        ))?;
        until(&mut s, &rx, playing)?;
        assert_eq!(s.queue.current.as_ref().unwrap().id, expected);
        assert_eq!(s.session, session);
    }
    s.control(Control::SetPlaying(false))?;
    let load = s.player.as_ref().unwrap().generation();
    s.handle(Request::Playback(
        session,
        load,
        Update::Remote(Remote::Previous),
    ))?;
    until(&mut s, &rx, |s| !s.buffering)?;
    assert!(!s.playing);
    assert_eq!(s.queue.current.as_ref().unwrap().id, "d");
    s.control(Control::SetPlaying(true))?;
    until(&mut s, &rx, playing)?;
    server.unblock();
    responder.join().unwrap();
    Ok(())
}

#[test]
#[ignore = "requires mpv"]
fn premature_eof_retries_the_current_recording_from_its_position() -> Result<()> {
    retry_after_interruption(true)?;
    retry_after_interruption(false)
}

fn retry_after_interruption(disk: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let (mut s, rx) = playback(dir.path(), &format!("http://{}", listener.local_addr()?))?;
    if !disk {
        s.audio.as_ref().unwrap().resize(0)?;
    }
    let (release, gate) = mpsc::channel();
    let server = thread::spawn(move || -> Result<()> {
        let wav = silence(20);
        let (mut socket, _) = listener.accept()?;
        socket.set_read_timeout(Some(Duration::from_secs(8)))?;
        for line in BufReader::new(&socket).lines() {
            if line?.is_empty() {
                break;
            }
        }
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            wav.len()
        )?;
        socket.write_all(&wav[..300_000])?;
        gate.recv_timeout(Duration::from_secs(8))?;
        drop(socket);
        let server = Server::from_listener(listener, None).map_err(anyhow::Error::from_boxed)?;
        let retry = server
            .recv_timeout(Duration::from_secs(8))?
            .context("no retry")?;
        retry.respond(Response::from_data(wav).with_chunked_threshold(usize::MAX))?;
        Ok(())
    });
    s.play_group(vec!["broken".into()], "fixture".into(), false)?;
    until(&mut s, &rx, |s| s.position > 0.1 && !s.buffering)?;
    let key = s.queue.current.as_ref().unwrap().key;
    release.send(())?;
    if disk {
        until(&mut s, &rx, |s| s.recovering)?;
        assert!(s.position > 0.1);
    }
    until(&mut s, &rx, |s| s.position >= 2. && !s.buffering)?;
    assert_eq!(s.queue.current.as_ref().unwrap().key, key);
    assert!(s.playing && !s.recovering);
    if disk {
        assert_eq!(s.source.as_ref().unwrap().progress().fraction(), Some(1.));
    }
    server.join().unwrap()
}

#[test]
#[ignore = "requires mpv"]
fn manual_next_plays_partial_then_auto_advances_offline() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, rx, server) = fixture(dir.path())?;
    let (release, gate) = mpsc::channel();
    let fixture = thread::spawn(move || -> Result<_> {
        let request = |id: &str| -> Result<_> {
            let req = server
                .recv_timeout(Duration::from_secs(10))?
                .context("missing request")?;
            ensure!(
                req.url().contains(&format!("&id={id}&")),
                "unexpected request, expected {id}"
            );
            Ok(req)
        };
        request("a")?
            .respond(Response::from_data(silence(12)).with_chunked_threshold(usize::MAX))?;
        let data = silence(3);
        let len = data.len();
        let body = Gated {
            data: io::Cursor::new(data),
            gate: Some(gate),
        };
        request("b")?.respond(
            Response::new(StatusCode(200), vec![], body, Some(len), None)
                .with_chunked_threshold(usize::MAX),
        )?;
        request("c")?
            .respond(Response::from_data(silence(2)).with_chunked_threshold(usize::MAX))?;
        Ok(server)
    });
    s.play_group(
        vec!["a".into(), "b".into(), "c".into()],
        "fixture".into(),
        false,
    )?;
    until(&mut s, &rx, |s| {
        s.position > 0.1 && s.preloads[0].progress().fraction().is_some_and(|p| p > 0.3)
    })?;
    let warmed = s.preloads[0].url.clone();
    s.control(Control::Next)?;
    assert!(s.source.as_ref().unwrap().url == warmed);
    until(&mut s, &rx, |s| s.position > 0.1 && !s.buffering)?;
    assert_eq!(s.queue.current.as_ref().unwrap().id, "b");
    assert!(!s.source.as_ref().unwrap().progress().finished());
    release.send(())?;
    until(&mut s, &rx, |s| {
        s.preloads
            .first()
            .is_some_and(|next| next.progress().finished())
    })?;
    let server = fixture.join().unwrap()?;
    assert!(server.try_recv()?.is_none());
    drop(server);
    let generation = s.player.as_ref().unwrap().generation();
    until(&mut s, &rx, |s| {
        s.queue.current.as_ref().is_some_and(|item| item.id == "c") && s.position > 0.1
    })?;
    assert_eq!(s.player.as_ref().unwrap().generation(), generation);
    assert!(!s.buffering && s.playing);
    Ok(())
}

#[test]
#[ignore = "requires mpv"]
fn seeks_near_the_end_and_middle_while_the_first_response_is_blocked() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, rx, server) = fixture(dir.path())?;
    let (release, gate) = mpsc::channel();
    let (stop, done) = mpsc::channel();
    let fixture = thread::spawn(move || -> Result<_> {
        let wav = silence(40);
        let size = wav.len();
        let headers = |start, end: usize| {
            vec![
                Header::from_bytes("Content-Range", format!("bytes {start}-{}/{size}", end - 1))
                    .unwrap(),
            ]
        };
        let first = server
            .recv_timeout(Duration::from_secs(8))?
            .context("missing initial request")?;
        let data = Gated {
            data: io::Cursor::new(wav.clone()),
            gate: Some(gate),
        };
        let response = Response::new(StatusCode(206), headers(0, size), data, Some(size), None)
            .with_chunked_threshold(usize::MAX);
        let initial = thread::spawn(move || first.respond(response));
        let mut offsets = Vec::new();
        while matches!(done.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            let Some(req) = server.recv_timeout(Duration::from_millis(50))? else {
                continue;
            };
            let (start, end) = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("Range"))
                .and_then(|h| h.value.as_str().strip_prefix("bytes="))
                .and_then(|s| s.split_once('-'))
                .context("expected byte range")?;
            let start: usize = start.parse()?;
            let end = end.parse::<usize>()? + 1;
            ensure!((1..end).contains(&start) && end <= size);
            offsets.push((start, end));
            req.respond(
                Response::new(
                    StatusCode(206),
                    headers(start, end),
                    &wav[start..end],
                    Some(end - start),
                    None,
                )
                .with_chunked_threshold(usize::MAX),
            )?;
        }
        initial.join().unwrap()?;
        Ok(offsets)
    });
    s.play_group(vec!["seek".into()], "fixture".into(), false)?;
    until(&mut s, &rx, |s| s.position > 0.1 && !s.buffering)?;
    let key = s.queue.current.as_ref().unwrap().key;
    let progress = s.source.as_ref().unwrap().progress();
    let generation = s.session;
    for seconds in [36., 20., 36.] {
        s.control(Control::Seek(key, seconds))?;
        until(&mut s, &rx, |s| {
            !s.buffering && s.position > seconds + 0.1 && s.position < seconds + 1.
        })?;
        assert_eq!(s.session, generation);
        assert!(!progress.finished());
    }
    release.send(())?;
    until(&mut s, &rx, |_| progress.finished())?;
    assert_eq!(progress.ranges(), [(0., 1.)]);
    stop.send(())?;
    let offsets = fixture.join().unwrap()?;
    // One small block releases the blocked read. mpv can then ask for
    // both exact offsets, and the last seek reuses the downloaded tail.
    let jumps: Vec<_> = offsets
        .iter()
        .filter(|(start, _)| *start > 10 * 176400)
        .collect();
    assert_eq!(jumps.len(), 2);
    assert!(jumps[0].0 > 35 * 176400);
    assert!((19 * 176400..21 * 176400).contains(&jumps[1].0));
    assert_eq!(jumps[1].1, jumps[0].0);
    let wake = offsets.iter().filter(|(start, _)| *start == 256 * 1024);
    assert!(wake.count() <= 1);
    Ok(())
}

#[test]
#[ignore = "requires mpv"]
fn playback_controls_reach_mpv_before_catalog_publication_finishes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, rx, server) = fixture(dir.path())?;
    s.db.replace(&Snapshot {
        songs: vec![Record {
            id: "new".into(),
            duration: 10.,
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let serve = thread::spawn(move || -> Result<()> {
        for _ in 0..3 {
            server
                .recv_timeout(Duration::from_secs(8))?
                .context("missing stream")?
                .respond(Response::from_data(silence(10)).with_chunked_threshold(usize::MAX))?;
        }
        Ok(())
    });
    s.play_group(vec!["first".into(), "next".into()], "fixture".into(), false)?;
    until(&mut s, &rx, |s| {
        s.position > 0.1 && !s.buffering && s.preloads[0].progress().finished()
    })?;
    let writer = s.db.sync_connection()?;
    let gate = writer.publication_lock();
    let guard = gate.lock().unwrap();
    let generation = s.player.as_ref().unwrap().generation();
    let start = Instant::now();
    s.during_publication(Request::Control(Control::Toggle));
    assert!(!s.playing);
    let paused = start.elapsed();
    s.during_publication(Request::Control(Control::Next));
    let next = start.elapsed() - paused;
    assert!(s.player.as_ref().unwrap().generation() > generation);
    assert_eq!(s.queue.current.as_ref().unwrap().id, "next");
    let before_start = Instant::now();
    s.during_publication(Request::Control(Control::Start(
        View::songs(),
        PlayFrom::First,
    )));
    let play = before_start.elapsed();
    assert_eq!(s.queue.current.as_ref().unwrap().id, "new");
    assert!(s.queue.window.as_ref().unwrap().staged_ids().is_some());
    until(&mut s, &rx, |s| {
        s.playing && !s.buffering && s.position > 0.1
    })?;
    serve.join().unwrap()?;
    assert_eq!(writer.load_queue()?.current.unwrap().id, "first");
    eprintln!(
        "Control dispatch with publication locked: pause {paused:?}, next {next:?}, play {play:?}"
    );
    drop(guard);
    s.tx.try_send(Request::Shutdown).unwrap();
    s.process(rx)?;
    let saved = writer.load_queue()?;
    assert_eq!(saved.current.unwrap().id, "new");
    assert_eq!(
        writer.queued_source(saved.window.unwrap().snapshot(), 0..10)?,
        ["new"]
    );
    Ok(())
}
