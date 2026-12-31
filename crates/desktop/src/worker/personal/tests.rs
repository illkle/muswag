use super::*;

#[test]
fn quitting_records_a_successful_reply_behind_the_shutdown_request() -> Result<()> {
    let server = tiny_http::Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?;
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.client = Some(Client::new(Credentials::new(
        &format!("http://{}", server.server_addr()),
        "fixture",
        "fixture",
    )?)?);
    state.db.log_listen("song", 1, 35.)?;
    state.db.log_listen("backlog", 2, 35.)?;
    let (tx, work) = unbounded();
    state.tx = tx.clone();
    state.submit_next()?;
    let request = server
        .recv_timeout(Duration::from_secs(3))?
        .context("no listen")?;
    ensure!(request.url() == "/rest/scrobble.view", "unexpected method");
    tx.try_send(Request::Shutdown).unwrap();
    request.respond(tiny_http::Response::from_string(
        r#"{"subsonic-response":{"status":"ok"}}"#,
    ))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while work.len() < 2 {
        ensure!(Instant::now() < deadline, "no reply");
        thread::yield_now();
    }
    state.process(work)?;
    state.db.recover_listens()?;
    assert!(
        state.db.diagnostics()?.is_empty(),
        "a successful reply was lost during shutdown"
    );
    assert_eq!(state.db.claim_listen()?.unwrap().song, "backlog");
    assert!(server.try_recv()?.is_none());
    Ok(())
}

#[test]
fn quitting_does_not_start_the_next_listen_when_a_reply_is_already_queued() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    state.db.log_listen("first", 1, 35.)?;
    state.db.log_listen("second", 2, 35.)?;
    let seq = state.db.claim_listen()?.unwrap().seq;
    let (done, reply) = mpsc::channel();
    done.send(Ok(())).unwrap();
    state.personal.submitting = Some(Submission { seq, reply });
    let (tx, work) = unbounded();
    state.tx = tx.clone();
    tx.try_send(Request::Personal(
        state.personal.epoch,
        Message::Submitted(seq),
    ))
    .unwrap();
    tx.try_send(Request::Shutdown).unwrap();
    tx.close();
    state.process(work)?;
    assert!(state.db.diagnostics()?.is_empty());
    assert_eq!(state.db.claim_listen()?.unwrap().song, "second");
    Ok(())
}

#[test]
fn quitting_stops_waiting_for_a_hung_request_and_records_the_interruption() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.db.log_listen("song", 1, 35.)?;
    let seq = state.db.claim_listen()?.unwrap().seq;
    let (done, reply) = mpsc::channel();
    state.personal.submitting = Some(Submission { seq, reply });
    let (tx, work) = unbounded();
    tx.try_send(Request::Shutdown).unwrap();
    let start = Instant::now();
    state.process(work)?;
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(done.send(Ok(())).is_err());
    state.db.recover_listens()?;
    let events = state.db.diagnostics()?;
    assert_eq!(events.len(), 1);
    assert!(events[0].reason.contains("App closed"));
    assert!(state.db.claim_listen()?.is_none());
    Ok(())
}

#[test]
fn quitting_leaves_deferred_listens_for_the_next_session() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    let (tx, work) = unbounded();
    state.tx = tx.clone();
    state.deferred = Some(Deferred {
        listens: vec![PendingListen {
            id: "song".into(),
            key: 1,
            started: 1,
            heard: 35.,
        }],
        ..Default::default()
    });
    tx.try_send(Request::Shutdown).unwrap();
    state.process(work)?;
    assert!(
        state.db.claim_listen()?.is_some(),
        "started a new submission while exiting"
    );
    Ok(())
}

#[test]
fn late_favorites_do_not_undo_newer_stats_in_the_ui() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, events) = super::super::tests::state(dir.path())?;
    let revision = state.personal.stats_revision;
    let mut writer = state.db.sync_connection()?;
    let counts = writer.log_listen("s", 1, 35.)?;
    let reply = api::Applied {
        counts,
        ..Default::default()
    };
    let latest = state.db.log_listen("s", 2, 35.)?;
    state.publish_stats(latest.clone())?;
    state.handle_personal(Message::Favorites(revision, Ok(reply)))?;
    let published: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Stats(counts, _) => Some(counts),
            _ => None,
        })
        .collect();
    assert_eq!(published, [latest, state.db.counts()?]);
    assert_eq!(published[1][&Media::Song]["s"], 2);
    Ok(())
}

#[test]
fn replay_after_eof_starts_a_new_listen_for_the_same_queue_item() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.queue.start(vec!["song".to_owned()], Some(0));
    let start = Instant::now();
    for pass in 1..=2 {
        state.playing = true;
        state.playback(Update::Duration(32.))?;
        state.listen_tick(start, 0.)?;
        state.listen_tick(start + Duration::from_secs(16), 16.)?;
        state.playback(Update::Ended)?;
        assert_eq!(state.db.queued_listens()?, pass);
    }
    Ok(())
}

#[test]
fn restart_preserves_partial_and_already_submitted_listening_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || super::super::tests::state(dir.path()).map(|pair| pair.0);
    let start = Instant::now();
    let mut state = open()?;
    state.queue.start(vec!["song".to_owned()], Some(0));
    state.playing = true;
    state.playback(Update::Duration(32.))?;
    state.listen_tick(start, 0.)?;
    let started = state.personal.clock.started;
    state.listen_tick(start + Duration::from_secs(10), 10.)?;
    state.position = 10.;
    state.persist()?;
    assert!(state.db.claim_listen()?.is_none());
    drop(state);

    let mut state = open()?;
    state.restore()?;
    state.playing = true;
    state.playback(Update::Duration(32.))?;
    state.listen_tick(start, state.position)?;
    state.listen_tick(start + Duration::from_secs(5), 15.)?;
    assert!(state.db.claim_listen()?.is_none());
    state.listen_tick(start + Duration::from_secs(6), 16.)?;
    let sent = state
        .db
        .claim_listen()?
        .context("missing listen after restart")?;
    assert_eq!(sent.started, started);
    state.db.finish_listen(sent.seq, true)?;
    // No clean shutdown or extra progress checkpoint after reaching the threshold.
    drop(state);

    let mut state = open()?;
    state.restore()?;
    state.playing = true;
    state.playback(Update::Duration(32.))?;
    state.listen_tick(start, state.position)?;
    state.listen_tick(start + Duration::from_secs(21), 31.)?;
    assert!(state.db.claim_listen()?.is_none());
    assert_eq!(state.db.counts()?[&Media::Song]["song"], 1);
    Ok(())
}

#[test]
fn play_waits_for_the_album_once_and_yields_to_newer_controls() -> Result<()> {
    for cancel in [false, true] {
        let dir = tempfile::tempdir()?;
        let (mut state, _) = super::super::tests::state(dir.path())?;
        state.client = Some(Client::new(Credentials::new(
            "http://127.0.0.1:1",
            "fixture",
            "fixture",
        )?)?);
        let r = Resource::Album("new".into());
        state.personal.running.insert(r.clone());
        let (worker, requests) = test_worker();
        let mut model = crate::Model::<()>::with_worker(worker);
        model.online = true;
        model.view = View::Album {
            id: "new".into(),
            name: "New".into(),
        };
        model.set_page(
            0,
            Page {
                detail: Some(Item::default()),
                ..Default::default()
            },
        );
        model.act(crate::Action::PlaySource);
        state.handle(requests.try_recv()?)?;
        assert_eq!(state.personal.selections.len(), 1);
        assert!(state.personal.waiting.is_empty());
        assert!(state.queue.current.is_none());
        if cancel {
            state.control(Control::Next)?;
        }
        state.db.replace(&Snapshot {
            songs: ["a", "b"]
                .map(|id| Record {
                    id: id.into(),
                    album_id: "new".into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        })?;
        state.page_read(
            r,
            0,
            state.db.favorite_version()?,
            1,
            Ok(api::Update::default()),
        )?;
        assert!(state.personal.selections.is_empty());
        if cancel {
            assert!(state.queue.current.is_none());
        } else {
            assert_eq!(state.queue.current.as_ref().unwrap().id, "a");
            assert_eq!(state.queue.upcoming()[0].id, "b");
            assert_eq!(state.queue.source_name, "New");
            assert!(!state.queue.shuffled);
        }
    }
    Ok(())
}

#[test]
fn uncatalogued_selection_waits_for_the_open_album_and_keeps_original_ids() -> Result<()> {
    for success in [true, false] {
        let dir = tempfile::tempdir()?;
        let (mut state, events) = super::super::tests::state(dir.path())?;
        state.client = Some(Client::new(Credentials::new(
            "http://127.0.0.1:1",
            "fixture",
            "fixture",
        )?)?);
        let item = |id: &str| Record {
            id: id.into(),
            album_id: id.into(),
            ..Default::default()
        };
        state.db.replace(&Snapshot {
            songs: vec![item("first")],
            ..Default::default()
        })?;
        let r = Resource::Album("new".into());
        state.personal.running.insert(r.clone());
        state.db.want_star(Media::Album, "new", true)?;
        for _ in 0..2 {
            state.handle(Request::Selection(
                crate::SelectedRows::Items(Media::Album, vec!["new".into()]),
                Destination::Add(AddTo::Queue(QueueGap::Enqueue)),
            ))?;
        }
        assert_eq!(state.personal.selections.len(), 2);
        assert!(state.queue.upcoming().is_empty());
        state.db.want_star(Media::Album, "new", false)?;
        state.db.want_star(Media::Album, "first", true)?;
        state.handle(Request::OpenPersonal(View::songs(), false))?;
        let reply = if success {
            state.db.replace(&Snapshot {
                songs: vec![item("first"), item("new")],
                ..Default::default()
            })?;
            Ok(api::Update::default())
        } else {
            Err(anyhow::anyhow!("offline"))
        };
        state.page_read(r, 0, state.db.favorite_version()?, 1, reply)?;
        assert!(state.personal.selections.is_empty());
        if success {
            assert_eq!(
                state
                    .queue
                    .upcoming()
                    .iter()
                    .map(|o| o.id.as_str())
                    .collect::<Vec<_>>(),
                ["new", "new"]
            );
        } else {
            assert!(state.queue.upcoming().is_empty());
            assert!(matches!(events.try_recv(), Ok(Event::Error(_))));
        }
    }
    Ok(())
}

fn receive_reply(rx: &Receiver<Request>) -> Result<Request> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(request) = rx.try_recv() {
            return Ok(request);
        }
        ensure!(Instant::now() < deadline, "missing HTTP completion");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn previous_accounts_late_favorites_cannot_repopulate_the_profile() -> Result<()> {
    use tiny_http::{Response, Server};
    let dir = tempfile::tempdir()?;
    let (mut state, events) = super::super::tests::state(dir.path())?;
    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.server_addr());
    let (tx, rx) = unbounded();
    state.tx = tx;
    let open = |state: &mut State, user: &str| -> Result<_> {
        state.db.login(&Credentials::new(&url, user, "fixture")?)?;
        state.db.save("synced_at", &(millis() / 1000))?;
        state.db.save(
            "server_features",
            &ServerFeatures {
                playlist_comments: true,
            },
        )?;
        state.restore()?;
        let req = server
            .recv_timeout(Duration::from_secs(5))?
            .context("no favorites request")?;
        ensure!(req.url() == "/rest/getStarred2.view", "unexpected method");
        Ok(req)
    };
    let old = open(&mut state, "first")?;
    state.handle(Request::Logout)?;
    let new = open(&mut state, "second")?;
    new.respond(Response::from_string(r#"{"subsonic-response":{"status":"ok","starred2":{"song":[{"id":"shared","title":"New","starred":"2026","playCount":2}]}}}"#))?;
    state.handle(receive_reply(&rx)?)?;
    assert!(state.db.is_starred(Media::Song, "shared")?);
    while events.try_recv().is_ok() {}
    old.respond(Response::from_string(r#"{"subsonic-response":{"status":"ok","starred2":{"song":[{"id":"shared","title":"Old","starred":"2025","playCount":99},{"id":"private","starred":"2025"}]}}}"#))?;
    let request = receive_reply(&rx)?;
    ensure!(
        matches!(&request, Request::Personal(_, Message::Favorites(_, Ok(_)))),
        "old response did not reach the writer"
    );
    state.handle(request)?;
    assert!(events.is_empty());
    drop(state);
    let db = Library::open(dir.path(), None)?;
    assert_eq!(db.credentials()?.unwrap().username, "second");
    let (songs, total) = db.favorite_page(Media::Song, 0, 10)?;
    assert_eq!(total, 1);
    assert_eq!(songs[0].title, "New");
    assert_eq!(db.counts()?[&Media::Song]["shared"], 2);
    Ok(())
}

#[test]
fn pending_reads_follow_the_last_open_page() -> Result<()> {
    use tiny_http::{Response, Server};
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    let server = Server::http("127.0.0.1:0").unwrap();
    state.client = Some(Client::new(Credentials::new(
        &format!("http://{}", server.server_addr()),
        "fixture",
        "fixture",
    )?)?);
    let (tx, rx) = unbounded();
    state.tx = tx;
    let receive = || -> Result<_> {
        let mut req = server
            .recv_timeout(Duration::from_secs(5))?
            .context("no album request")?;
        ensure!(req.url() == "/rest/getAlbum.view", "unexpected method");
        let mut body = String::new();
        req.as_reader().read_to_string(&mut body)?;
        let id = body
            .split('&')
            .find_map(|p| p.strip_prefix("id="))
            .context("missing album ID")?
            .parse::<usize>()?;
        Ok((id, req))
    };
    let reply = |(id, req): (usize, tiny_http::Request)| -> Result<()> {
        req.respond(Response::from_string(serde_json::json!({"subsonic-response":{"status":"ok","album":{"id":id,"songCount":0}}}).to_string()))?;
        Ok(())
    };
    // Saturate the four read slots, then navigate away before any complete.
    let mut held = vec![];
    for id in 0..100 {
        state.handle(Request::OpenPersonal(
            View::Album {
                id: id.to_string(),
                name: String::new(),
            },
            false,
        ))?;
        if id < 4 {
            held.push(receive()?);
        }
    }
    reply(held.pop().unwrap())?;
    state.handle(receive_reply(&rx)?)?;
    let latest = receive()?;
    assert_eq!(latest.0, 99);
    held.push(latest);
    state.handle(Request::OpenPersonal(View::Home, false))?;
    state.handle(Request::OpenPersonal(View::songs(), false))?;
    for request in held {
        reply(request)?;
        state.handle(receive_reply(&rx)?)?;
    }
    assert!(
        state
            .db
            .fresh(&Resource::Album("99".into()), 1, millis() / 1000)?
    );
    assert!(state.personal.running.is_empty());
    Ok(())
}

fn reply(state: &mut State, seq: i64, result: Result<()>) -> Result<()> {
    let (done, reply) = mpsc::channel();
    done.send(
        result.map_err(|error| api::ListenFailure::request(&error, Duration::from_millis(32))),
    )
    .unwrap();
    state.personal.submitting = Some(Submission { seq, reply });
    state.handle_personal(Message::Submitted(seq))
}

#[test]
fn access_failure_preserves_the_backlog_and_unknown_outcome_is_not_replayed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, events) = super::super::tests::state(dir.path())?;
    for i in 1..=3 {
        state.db.log_listen("s", i, 35.)?;
    }
    let first = state.db.claim_listen()?.unwrap();
    state.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    reply(
        &mut state,
        first.seq,
        Err(api::ListenRefused::Http(401).into()),
    )?;
    state.submit_next()?;
    assert!(state.personal.submitting.is_none());
    assert_eq!(state.db.queued_listens()?, 3);
    assert!(state.db.personal_pending()?.is_empty());
    state.handle_personal(Message::ListenProbe(false))?;
    assert!(state.personal.submitting.is_none());
    state.handle_personal(Message::ListenProbe(true))?;
    assert_eq!(state.personal.submitting.as_ref().unwrap().seq, first.seq);
    reply(
        &mut state,
        first.seq,
        Err(ureq::Error::StatusCode(502).into()),
    )?;
    assert!(state.personal.submitting.is_none());
    let second = state.db.claim_listen()?.unwrap();
    assert_eq!(second.started, 2);
    state.client = None;
    reply(
        &mut state,
        second.seq,
        Err(api::ListenRefused::Subsonic(70).into()),
    )?;
    assert_eq!(state.db.claim_listen()?.unwrap().started, 3);
    let diagnostics = state.db.diagnostics()?;
    assert_eq!(diagnostics.len(), 3);
    for (row, code) in diagnostics
        .iter()
        .zip(["Subsonic 70", "HTTP 502", "HTTP 401"])
    {
        assert!(row.reason.contains(code));
        assert_eq!(row.elapsed_ms, Some(32));
    }
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .all(|e| matches!(e, Event::DiagnosticsChanged))
    );
    Ok(())
}

#[test]
fn logout_waits_for_favorites_but_never_for_a_listen_or_probe() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    let auth = Credentials::new("http://127.0.0.1:1", "fixture", "fixture")?;
    state.db.login(&auth)?;
    state.client = Some(Client::new(auth)?);
    state.db.want_star(Media::Song, "a", true)?;
    let star = state.db.next_star()?.unwrap();
    state.personal.writing = true;
    state.db.log_listen("a", 1, 35.)?;
    let seq = state.db.claim_listen()?.unwrap().seq;
    let (done, reply) = mpsc::channel();
    let epoch = state.personal.epoch;
    state.personal.submitting = Some(Submission { seq, reply });
    state.personal.probing = true;
    state.sync_logout()?;
    state.flush_edits()?;
    assert!(state.db.credentials()?.is_some());
    state.handle_personal(Message::Star(star, Ok(())))?;
    state.flush_edits()?;
    assert!(state.db.credentials()?.is_none());
    assert!(done.send(Ok(())).is_err());
    state.handle(Request::Personal(epoch, Message::Submitted(seq)))?;
    assert!(state.db.diagnostics()?.is_empty());
    Ok(())
}

#[test]
fn listen_threshold_counts_audio_and_skips_seek_jumps() {
    let mut clock = Clock::default();
    let now = Instant::now();
    let tick = |c: &mut Clock, s, p| c.tick(now + Duration::from_secs(s), p);
    clock.duration(1, 30.);
    assert!(!tick(&mut clock, 0, 0.));
    assert!(!tick(&mut clock, 30, 30.));
    clock.duration(2, 120.);
    assert!(!tick(&mut clock, 31, 0.));
    assert!(!tick(&mut clock, 41, 10.));
    assert!(!tick(&mut clock, 42, 60.));
    clock.break_run();
    assert!(!tick(&mut clock, 60, 60.));
    assert!(!tick(&mut clock, 109, 109.));
    assert!(tick(&mut clock, 110, 110.));
    clock.sent = true;
    assert!(!tick(&mut clock, 111, 111.));
    clock.duration(3, 1200.);
    assert!(!tick(&mut clock, 112, 0.));
    assert!(tick(&mut clock, 352, 240.));
}

#[test]
fn restored_timeouts_are_independent_and_force_bypasses_cache() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    let account = Credentials::new("http://127.0.0.1:1", "fixture", "fixture")?;
    state.db.login(&account)?;
    state.db.save("synced_at", &1_u64)?;
    state.handle(Request::Preferences(Preferences {
        album_minutes: 2,
        artist_minutes: 3,
        home_minutes: 4,
        favorites_minutes: 5,
        interval: 0,
        ..Default::default()
    }))?;
    let resources = [
        Resource::Favorites,
        Resource::Album("a".into()),
        Resource::Artist("a".into()),
        Resource::Recent,
        Resource::Frequent,
    ];
    // Each entry has 30 seconds left under its own policy.
    for (r, age) in resources.iter().zip([270, 90, 150, 210, 210]) {
        state
            .db
            .apply_personal(r, api::Update::default(), millis() / 1000 - age)?;
    }
    drop(state);
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.restore()?;
    for r in &resources {
        state.read_personal(r.clone(), false)?;
    }
    assert!(state.personal.running.is_empty());
    assert_eq!(
        [
            state.prefs.album_minutes,
            state.prefs.artist_minutes,
            state.prefs.home_minutes,
            state.prefs.favorites_minutes
        ],
        [2, 3, 4, 5]
    );
    state.prefs.home_minutes = 0;
    state.handle(Request::OpenPersonal(View::Home, false))?;
    state.handle(Request::OpenPersonal(View::Home, false))?;
    assert_eq!(state.personal.running.len(), 2);
    state.handle(Request::OpenPersonal(
        View::Songs(SongList::Favorites(SongOrder::default())),
        true,
    ))?;
    assert!(state.personal.running.contains(&Resource::Favorites));
    Ok(())
}

#[test]
fn page_cache_age_starts_when_http_finishes_even_if_the_worker_was_busy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    let r = Resource::Recent;
    state.handle_personal(Message::Read {
        resource: r.clone(),
        listen_revision: 0,
        version: state.db.favorite_version()?,
        received_at: 100,
        result: Ok(api::Update::default()),
    })?;
    assert!(state.db.fresh(&r, 1, 159)?);
    assert!(!state.db.fresh(&r, 1, 160)?);
    Ok(())
}

#[test]
fn publication_keeps_transport_live_and_drains_user_edits_on_shutdown() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, events) = super::super::tests::state(dir.path())?;
    s.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    s.busy = true;
    s.personal.writing = true; // Keep delivery offline.
    let reader = s.db.sync_connection()?;
    let gate = reader.publication_lock();
    let (send, work) = unbounded();
    let edit = Change {
        base: None,
        local: Some(Playlist {
            id: "local".into(),
            name: "Mix".into(),
            ..Default::default()
        }),
        attempted: false,
    };
    thread::scope(|scope| -> Result<()> {
        let edit = edit.clone();
        let task = scope.spawn(move || -> Result<()> {
            let _guard = gate.lock().unwrap();
            send.try_send(Request::SetStar(Media::Song, "s".into(), true))
                .unwrap();
            send.try_send(Request::Change(edit)).unwrap();
            for percent in [40, 51, 80] {
                send.try_send(Request::Control(Control::Volume {
                    percent,
                    muted: false,
                    save: true,
                }))
                .unwrap();
            }
            send.try_send(Request::Control(Control::Enqueue(
                vec!["s".into()],
                QueueGap::Enqueue,
            )))
            .unwrap();
            send.try_send(Request::Shutdown).unwrap();
            let mut notified = false;
            let start = Instant::now();
            loop {
                ensure!(
                    start.elapsed() < Duration::from_secs(3),
                    "transport blocked behind catalog"
                );
                match events.try_recv() {
                    Ok(Event::Status(text)) => notified |= text.contains("waiting"),
                    Ok(Event::Transport(t)) => {
                        assert!(notified);
                        assert_eq!(t.manual_len, 1);
                        break;
                    }
                    _ => {}
                }
                thread::sleep(Duration::from_millis(1));
            }
            assert!(reader.pending()?.is_empty());
            assert!(!reader.is_starred(Media::Song, "s")?);
            assert!(reader.load_queue()?.upcoming().is_empty());
            assert_eq!(reader.load::<Option<(u8, bool)>>("volume")?, None);
            Ok(())
        });
        s.process(work)?;
        task.join().unwrap()
    })?;
    drop(s);
    let db = Library::open(dir.path(), None)?;
    assert_eq!(db.pending()?, [edit]);
    assert!(db.is_starred(Media::Song, "s")?);
    assert_eq!(db.load_queue()?.upcoming()[0].id, "s");
    assert_eq!(db.load::<(u8, bool)>("volume")?, (80, false));
    Ok(())
}

#[test]
fn deferred_listen_survives_track_change_without_marking_the_next_one_sent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state
        .queue
        .start(vec!["first".into(), "next".into()], Some(0));
    state.deferred = Some(Deferred::default());
    state.playing = true;
    state.playback(Update::Duration(32.))?;
    let start = Instant::now();
    for seconds in [0, 16, 17] {
        state.listen_tick(start + Duration::from_secs(seconds), seconds as f64)?;
    }
    assert_eq!(state.db.queued_listens()?, 0);
    assert!(state.queue.advance());
    state.playback(Update::Duration(35.))?;
    state.persist()?;
    let (tx, rx) = unbounded();
    tx.try_send(Request::Meter(false)).unwrap();
    tx.try_send(Request::Shutdown).unwrap();
    state.process(rx)?;
    assert_eq!(state.db.queued_listens()?, 1);
    let clock: Clock = state.db.load("listen_clock")?;
    assert!(!clock.sent);
    assert_eq!(clock.key, state.queue.current.as_ref().map(|item| item.key));
    assert_eq!(state.db.claim_listen()?.unwrap().song, "first");
    Ok(())
}
