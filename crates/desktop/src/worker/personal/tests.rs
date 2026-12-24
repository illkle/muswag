use super::*;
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
    let key = state.queue.current.as_ref().unwrap().key;
    let start = Instant::now();
    for pass in 0..2 {
        state.playback(Update::Duration(32.))?;
        let clock = &mut state.personal.clock;
        assert_eq!(clock.key, Some(key));
        assert!(!clock.tick(start, 0.));
        assert!(
            clock.tick(start + Duration::from_secs(16), 16.),
            "pass {pass}"
        );
        clock.sent = true;
        state.playback(Update::Ended)?;
        assert_eq!(state.queue.current.as_ref().unwrap().key, key);
    }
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
        state.handle(Request::Selection(
            crate::selection::SelectedRows::Items(Media::Album, vec!["new".into()]),
            None,
            QueueGap::Enqueue,
        ))?;
        state.handle(Request::AddAlbum("new".into(), None, QueueGap::Enqueue))?;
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

#[test]
fn pending_reads_follow_the_last_open_page() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    state.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    for id in 0..4 {
        state
            .personal
            .running
            .insert(Resource::Album(id.to_string()));
    }
    for id in 4..100 {
        state.handle(Request::OpenPersonal(
            View::Album {
                id: id.to_string(),
                name: String::new(),
            },
            false,
        ))?;
    }
    assert_eq!(state.personal.waiting, [Resource::Album("99".into())]);
    state.handle(Request::OpenPersonal(View::Home, false))?;
    assert_eq!(
        state.personal.waiting,
        [Resource::Recent, Resource::Frequent]
    );
    state.handle(Request::OpenPersonal(View::songs(), false))?;
    assert!(state.personal.waiting.is_empty());
    Ok(())
}

#[test]
fn access_failure_preserves_the_backlog_and_unknown_outcome_is_not_replayed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = super::super::tests::state(dir.path())?;
    for i in 1..=3 {
        state.db.log_listen("s", i, 35.)?;
    }
    let first = state.db.claim_listen()?.unwrap();
    state.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    state.handle_personal(Message::Submitted(
        first.seq,
        Err(api::ListenRefused::Access.into()),
    ))?;
    state.submit_next()?;
    assert!(state.personal.submitting.is_none());
    let pending = state.db.personal_pending(None)?;
    assert_eq!(pending.listens, 3);
    assert!(pending.issues.is_empty());
    state.handle_personal(Message::ListenProbe(false))?;
    assert!(state.personal.submitting.is_none());
    state.handle_personal(Message::ListenProbe(true))?;
    assert_eq!(state.personal.submitting, Some(first.seq));
    state.handle_personal(Message::Submitted(
        first.seq,
        Err(anyhow::anyhow!("lost response")),
    ))?;
    assert!(state.personal.submitting.is_none());
    let issue = state.db.personal_pending(None)?.issues.remove(0);
    assert!(!issue.retryable);
    assert!(state.db.resolve_issue(&issue, true).is_err());
    let second = state.db.claim_listen()?.unwrap();
    assert_eq!(second.started, 2);
    state.client = None;
    state.handle_personal(Message::Submitted(
        second.seq,
        Err(api::ListenRefused::Rejected.into()),
    ))?;
    let rejected = state.db.personal_pending(None)?.issues.remove(1);
    assert!(rejected.retryable);
    state.resolve_personal(rejected, true)?;
    assert_eq!(state.db.claim_listen()?.unwrap().started, 2);
    Ok(())
}

#[test]
fn logout_waits_for_both_writes_and_stops_on_uncertainty() -> Result<()> {
    for success in [true, false] {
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
        state.personal.submitting = Some(seq);
        state.sync_logout()?;
        state.flush_edits()?;
        assert!(state.db.credentials()?.is_some());
        state.handle_personal(Message::Star(star, Ok(())))?;
        state.flush_edits()?;
        assert!(state.db.credentials()?.is_some());
        let reply = if success {
            Ok(())
        } else {
            Err(anyhow::anyhow!("lost response"))
        };
        state.handle_personal(Message::Submitted(seq, reply))?;
        assert_eq!(state.flush_edits().is_ok(), success);
        assert_eq!(state.db.credentials()?.is_none(), success);
        if !success {
            assert!(state.db.claim_listen()?.is_none());
            assert_eq!(state.db.personal_pending(None)?.issues.len(), 1);
        }
    }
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
    for r in &resources {
        state
            .db
            .apply_personal(r, api::Update::default(), millis() / 1000)?;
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
    state.handle(Request::OpenPersonal(View::Favorites(Media::Song), true))?;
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
