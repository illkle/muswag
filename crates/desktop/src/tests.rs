use super::*;
use muswag_library::player::Update;

fn model() -> (Model<()>, async_channel::Receiver<Request>) {
    let (worker, requests) = worker::test_worker();
    let mut model = Model::with_worker(worker);
    model.online = true;
    model.view = View::songs();
    (model, requests)
}

#[test]
fn diagnostics_fetch_details_only_while_the_log_is_open() {
    let (mut m, requests) = model();
    m.act(Action::Settings(Section::Diagnostics));
    assert!(matches!(requests.try_recv(), Ok(Request::DiagnosticStats)));
    m.update(Event::DiagnosticsChanged, drop);
    assert!(matches!(requests.try_recv(), Ok(Request::DiagnosticStats)));
    m.act(Action::ClearDiagnostics);
    assert!(requests.is_empty());

    m.act(Action::OpenDiagnosticLog);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Diagnostics { clear: false })
    ));
    m.update(Event::DiagnosticsChanged, drop);
    assert!(matches!(requests.try_recv(), Ok(Request::DiagnosticStats)));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Diagnostics { clear: false })
    ));
    m.act(Action::Cancel);
    m.update(Event::Diagnostics(Ok(Vec::new())), drop);
    assert!(
        m.diagnostics.is_none(),
        "late log reply reached the summary"
    );
    m.act(Action::Cancel);
    m.update(Event::DiagnosticsChanged, drop);
    m.update(Event::DiagnosticStats(Ok(Default::default())), drop);
    assert!(m.diagnostic_stats.is_none());
    assert!(requests.is_empty());
}

#[test]
fn volume_drag_unmutes_skips_duplicate_steps_and_commits_on_release() {
    let (mut m, requests) = model();
    m.update(Event::Volume(70, true), drop);
    m.act(Action::Volume {
        fraction: 0.703,
        save: false,
    });
    assert!(!m.muted);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::Volume {
            percent: 70,
            muted: false,
            save: false
        }))
    ));
    m.act(Action::Volume {
        fraction: 0.704,
        save: false,
    });
    assert!(requests.is_empty());
    m.update(Event::Transport(Default::default()), drop);
    assert_eq!(m.volume, 0.704);
    m.act(Action::Volume {
        fraction: 0.704,
        save: true,
    });
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::Volume {
            percent: 70,
            muted: false,
            save: true
        }))
    ));
    m.act(Action::Mute);
    assert!(m.muted);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::Volume {
            percent: 70,
            muted: true,
            save: true
        }))
    ));
}

#[test]
fn album_preferences_preserve_saved_names_and_default() {
    for (name, order) in [
        ("year", AlbumOrder::Year),
        ("year-desc", AlbumOrder::YearDesc),
        ("artist", AlbumOrder::Artist),
        ("artist-desc", AlbumOrder::ArtistDesc),
        ("added", AlbumOrder::Added),
    ] {
        let prefs: Preferences =
            serde_json::from_value(serde_json::json!({"album_order":name})).unwrap();
        assert_eq!(prefs.album_order, order);
        assert_eq!(serde_json::to_value(prefs).unwrap()["album_order"], name);
    }
    let prefs: Preferences =
        serde_json::from_str(r#"{"album_order":"unknown","zoom_steps":2}"#).unwrap();
    assert_eq!(prefs.album_order, AlbumOrder::YearDesc);
    assert_eq!(prefs.zoom_steps, 2);
    assert_eq!(Preferences::default().album_order, AlbumOrder::YearDesc);
}

#[test]
fn song_headers_toggle_direction_and_find_uses_the_visible_order() {
    let (mut m, requests) = model();
    for (field, descending) in [
        (SongField::Title, true),
        (SongField::Artist, false),
        (SongField::Artist, true),
        (SongField::Artist, false),
    ] {
        m.act(Action::Sort(field));
        let expected = SongOrder { field, descending };
        assert_eq!(m.view, View::Songs(SongList::All(expected)));
        assert_eq!(
            m.sort_icon(field),
            Some(if descending {
                Icon::CaretDown
            } else {
                Icon::CaretUp
            })
        );
        assert!(
            matches!(requests.try_recv(), Ok(Request::Page(_, View::Songs(SongList::All(order)), 0)) if order == expected)
        );
        assert!(m.key("x", false, false));
        assert!(
            matches!(requests.try_recv(), Ok(Request::Find(_, SongList::All(order), text)) if order == expected && text == "x")
        );
    }
}

#[test]
fn read_errors_release_only_the_matching_request_and_allow_an_explicit_retry() {
    let (mut m, requests) = model();
    m.show(View::songs());
    let generation = m.generation;
    assert!(matches!(requests.try_recv(), Ok(Request::Page(_, _, 0))));
    m.load(PAGE);
    assert!(matches!(requests.try_recv(), Ok(Request::Page(_, _, PAGE))));
    m.update(Event::Error("unrelated playback error".into()), drop);
    m.load(0);
    m.load(PAGE);
    assert!(requests.is_empty() && m.loading);

    let failure = |g| Event::ReadFailed(ReadKey::Library(g, 0), "page failure".into());
    m.update(failure(generation), drop);
    assert!(m.can_retry_library() && !m.loading);
    assert!(m.pages.pending(PAGE));
    m.load(0);
    assert!(requests.is_empty()); // no retry loop when the view renders
    m.act(Action::RetryLibrary);
    let Request::Page(current, _, 0) = requests.try_recv().unwrap() else {
        panic!()
    };
    assert_ne!(generation, current);
    m.update(failure(generation), drop);
    assert!(m.loading && m.error.is_empty() && m.pages.pending(0));
    m.update(Event::Page(current, 0, Box::default()), drop);
    assert!(!m.can_retry_library() && !m.loading);
}

#[test]
fn a_failed_queue_extension_can_retry_without_duplicating_a_page_request() {
    let (mut m, requests) = model();
    let keys: Arc<[u64]> = (0..=PAGE as u64).collect();
    let transport = || {
        Event::Transport(Box::new(Transport {
            queue_keys: keys.clone(),
            queue_tail: QueueTail {
                count: 1,
                snapshot: 1,
            },
            ..Default::default()
        }))
    };
    m.update(transport(), drop);
    m.queue_item(PAGE);
    assert!(matches!(requests.try_recv(), Ok(Request::ExtendQueue(_))));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::QueuePage(_, PAGE))
    ));
    let failure = |keys| Event::ReadFailed(ReadKey::Queue(keys, PageSlot::Extend), "failed".into());
    m.update(failure(Arc::from(&keys[..])), drop);
    assert!(m.error.is_empty()); // same numerical keys, different snapshot
    m.update(failure(keys.clone()), drop);
    m.queue_item(PAGE);
    assert!(requests.is_empty());
    m.update(transport(), drop);
    m.queue_item(PAGE);
    assert!(matches!(requests.try_recv(), Ok(Request::ExtendQueue(_))));
    assert!(requests.is_empty());
}

#[test]
fn an_exhausted_source_can_later_grow_without_changing_visible_keys() {
    let (mut m, requests) = model();
    let keys: Arc<[u64]> = (0..=PAGE as u64).collect();
    let transport = |snapshot, count| {
        Event::Transport(Box::new(Transport {
            queue_keys: keys.clone(),
            queue_tail: QueueTail { snapshot, count },
            ..Default::default()
        }))
    };
    m.update(transport(1, 1), drop);
    m.queue_item(PAGE);
    assert!(matches!(requests.try_recv(), Ok(Request::ExtendQueue(_))));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::QueuePage(_, PAGE))
    ));
    // The playlist lost its last unseen track before the worker could append it.
    m.update(transport(2, 0), drop);
    m.update(transport(3, 5), drop);
    m.queue_item(PAGE);
    assert!(matches!(requests.try_recv(), Ok(Request::ExtendQueue(_))));
    assert!(requests.is_empty()); // The original row read is still pending.
}

#[test]
fn approaching_queue_end_requests_only_one_page_per_order() {
    let (mut m, requests) = model();
    let transport = |len, has_more: bool| {
        Event::Transport(Box::new(worker::Transport {
            queue_keys: (1..=len).collect(),
            queue_tail: QueueTail {
                count: usize::from(has_more),
                ..Default::default()
            },
            ..Default::default()
        }))
    };
    m.update(transport(50, true), |_| ());
    m.queue_item(39);
    assert!(requests.is_empty());
    m.queue_item(40);
    m.queue_item(49);
    let Request::ExtendQueue(keys) = requests.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(keys.len(), 50);
    assert!(requests.is_empty());
    m.update(transport(100, true), |_| ());
    m.queue_item(90);
    assert!(matches!(requests.try_recv(), Ok(Request::ExtendQueue(_))));
    m.update(transport(101, false), |_| ());
    m.queue_item(100);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::QueuePage(_, 100))
    ));
    assert!(requests.is_empty());
}
#[test]
fn rapid_seeks_keep_the_latest_target_until_the_worker_catches_up() {
    let (mut m, _requests) = model();
    let track = |key| {
        Event::Transport(Box::new(worker::Transport {
            now: Some(Item {
                key,
                seconds: 100.,
                ..Default::default()
            }),
            position: 4.,
            ..Default::default()
        }))
    };
    m.update(track(1), drop);
    for fraction in [0.25, 0.75, 0.25] {
        m.act(Action::Seek(fraction));
    }
    m.update(track(1), drop);
    assert_eq!(m.playhead(), 25.);
    for seconds in [25., 75., 25.] {
        m.update(Event::Position(seconds, Default::default()), drop);
        m.update(Event::SeekHandled(1), drop);
        assert_eq!(m.playhead(), 25.);
    }
    m.update(Event::Position(26., Default::default()), drop);
    assert_eq!(m.playhead(), 26.);
    m.act(Action::Seek(0.5));
    m.update(track(2), drop);
    assert_eq!(m.playhead(), 4.);
}

#[test]
fn audio_cache_defaults_to_one_gb_and_accepts_zero() {
    let prefs: Preferences = serde_json::from_str("{}").unwrap();
    assert_eq!(prefs.audio_cache_mb, 1000);
    let (mut m, requests) = model();
    m.act(Action::Settings(Section::Playback));
    assert_eq!(
        m.form.fields[NumericSetting::AudioCacheMb.index()].1,
        "1000"
    );
    m.apply_setting(NumericSetting::AudioCacheMb, "-1");
    assert!(NumericSetting::AudioCacheMb.parse("-1").is_err());
    assert!(requests.try_recv().is_err());
    m.apply_setting(NumericSetting::AudioCacheMb, "0");
    assert_eq!(m.dialog, None);
    assert!(matches!(requests.try_recv(),Ok(Request::Preferences(p)) if p.audio_cache_mb==0));
}

#[test]
fn retrying_an_unchanged_cache_limit_does_not_save_or_clear_other_errors() {
    let (mut m, requests) = model();
    m.act(Action::Settings(Section::Playback));
    m.apply_setting(NumericSetting::AudioCacheMb, "1000");
    assert!(requests.is_empty());
    m.update(Event::AudioCacheWarning(Some("File busy".into())), drop);
    assert_eq!(m.error, "File busy");
    m.apply_setting(NumericSetting::AudioCacheMb, "1000");
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::RetryAudioCache { timer: false })
    ));
    m.update(Event::Error("Other error".into()), drop);
    m.update(Event::AudioCacheWarning(None), drop);
    assert_eq!(m.error, "Other error");
    m.apply_setting(NumericSetting::AudioCacheMb, "1000");
    assert!(requests.is_empty());
}

#[test]
fn media_buttons_keep_the_search_editor_intact() {
    use rune::MediaKey;
    let (mut m, requests) = model();
    assert!(!m.media_key(MediaKey::PlayPause));
    m.url = "fixture".into();
    m.search.focused = true;
    m.search.text = "test".into();
    assert!(m.media_key(MediaKey::PlayPause));
    assert!(m.media_key(MediaKey::Next));
    assert!(m.media_key(MediaKey::Previous));
    assert!(m.media_key(MediaKey::Pause));
    assert!(m.media_key(MediaKey::Play));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::Toggle))
    ));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::Next))
    ));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::Previous))
    ));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::SetPlaying(false)))
    ));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Control(Control::SetPlaying(true)))
    ));
    assert!(requests.is_empty());
    assert!(m.search.focused);
    assert_eq!(m.search.text, "test");
}

#[test]
fn playlist_forms_respect_server_comment_support() {
    let (mut m, requests) = model();
    m.update(
        Event::Features(muswag_library::ServerFeatures {
            playlist_comments: false,
        }),
        drop,
    );
    m.act(Action::Create);
    assert_eq!(m.form.fields.len(), 1);
    m.form.fields[0].1 = "Mix".into();
    m.act(Action::Submit);
    let Request::Change(created) = requests.try_recv().unwrap() else {
        panic!()
    };
    let mut p = created.local.unwrap();
    assert!(p.comment.is_empty());
    p.comment = "old offline edit".into();
    m.entries = vec![p.clone()].into();
    m.act(Action::Edit(p.id.clone()));
    assert_eq!(m.form.fields.len(), 1);
    m.form.fields[0].1 = "Renamed".into();
    m.act(Action::Submit);
    let Request::Change(edited) = requests.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(edited.local.unwrap().comment, p.comment);
    m.update(Event::Session("other".into(), "user".into()), drop);
    m.act(Action::Create);
    assert_eq!(m.form.fields[1].0, "Description");
}

#[test]
fn song_art_when_album_has_no_cover() {
    let (mut m, _rx) = model();
    m.update(
        Event::AlbumArt([("album".to_string(), String::new())].into()),
        |_| (),
    );
    let song = Item {
        album_id: "album".into(),
        cover: "track-cover".into(),
        ..Default::default()
    };
    assert_eq!(m.art.cover_id(&song), "track-cover");
}

#[test]
fn lengths_display_hours_and_drop_partial_seconds() {
    assert_eq!(time(59.94), "0:59");
    assert_eq!(time(3725.5), "1:02:05");
    assert_eq!(time(94500.), "26:15:00");
    assert_eq!(time(f64::NAN), "-");
}
fn playlist() -> Playlist {
    Playlist {
        id: "mix".into(),
        name: "Before".into(),
        ..Default::default()
    }
}
#[test]
fn initial_page_is_requested_once_and_history_does_not_restore_stale_rows() {
    let (mut m, requests) = model();
    m.load(0);
    m.update(Event::Library(Arc::default(), vec![], vec![]), |_| ());
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Page(0, View::Songs(SongList::All(_)), 0))
    ));
    assert!(requests.is_empty());
    let page = |id: &str| {
        Box::new(Page {
            rows: vec![Item {
                id: id.into(),
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        })
    };
    m.update(Event::Page(0, 0, page("track")), |_| ());
    m.act(Action::Open(View::Albums { favorites: false }));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Page(1, View::Albums { favorites: false }, 0))
    ));
    m.update(Event::Page(1, 0, page("album")), |_| ());
    m.act(Action::Back);
    assert_eq!(m.item(0).unwrap().id, "track");
    m.update(Event::Page(1, 0, page("stale")), |_| ());
    assert_eq!(m.item(0).unwrap().id, "track");
    m.act(Action::Forward);
    assert_eq!(m.item(0).unwrap().id, "album");
    assert!(requests.is_empty());
    m.update(Event::Library(Arc::default(), vec![], vec![]), |_| ());
    assert!(m.item(0).is_none());
    assert!(m.recent.is_empty());
    m.act(Action::Back);
    assert!(m.loading && m.item(0).is_none());
}

#[test]
fn playlist_selection_includes_unloaded_pages_and_edits_invalidate_history() {
    let (mut m, requests) = model();
    let p = playlist();
    let v = View::Playlist {
        id: p.id.clone(),
        name: p.name.clone(),
    };
    m.view = v.clone();
    m.set_page(
        0,
        Page {
            total: 500,
            rows: vec![Item::default(); PAGE],
            ..Default::default()
        },
    );
    assert!(m.item(405).is_none());
    assert!(matches!(requests.try_recv(), Ok(Request::Page(_, _, 400))));
    m.selected.select(0, false, false);
    m.selected.select(499, true, false);
    m.act(Action::Add(AddTo::Queue(QueueGap::Enqueue)));
    let Request::Selection(
        selection::SelectedRows::Playlist { id, ranges, .. },
        worker::Destination::Add(AddTo::Queue(QueueGap::Enqueue)),
    ) = requests.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(id, p.id);
    assert_eq!(ranges, std::iter::once(0..500).collect::<Vec<_>>());
    m.act(Action::Open(View::songs()));
    assert_eq!(m.recent.len(), 1);
    m.update(Event::Playlists(vec![p].into(), vec![], None), |_| ());
    assert!(m.recent.is_empty());
}
#[test]
fn playlist_drop_stages_one_edit_and_preserves_selection_on_acknowledgement() {
    let (mut m, requests) = model();
    let mut p = playlist();
    p.songs = (0..250).map(|i| i.to_string()).collect();
    m.view = View::Playlist {
        id: p.id.clone(),
        name: p.name.clone(),
    };
    m.entries = vec![p.clone()].into();
    m.total = p.songs.len();
    m.act(Action::Select(2, false, false));
    m.act(Action::MoveSongs(3));
    assert!(requests.is_empty());
    m.act(Action::Select(120, false, true));
    m.act(Action::MoveSongs(250));
    let Request::Order {
        entries,
        id,
        operation,
        edit,
    } = requests.try_recv().unwrap()
    else {
        panic!()
    };
    assert!(Arc::ptr_eq(&entries, &m.entries));
    assert_eq!(id, p.id);
    let applied = operation.apply_local(&entries[0]).unwrap().unwrap();
    let change = applied.change;
    let local = change.local.clone().unwrap();
    assert_eq!(&local.songs[248..], ["2", "120"]);
    assert!(requests.is_empty());
    // A failure in a different task cannot cancel this edit's placement.
    m.update(Event::Error("unrelated".into()), drop);
    m.update(
        Event::Playlists(
            vec![local].into(),
            vec![change],
            Some((edit, applied.placement.unwrap())),
        ),
        drop,
    );
    assert_eq!(m.selected.iter().collect::<Vec<_>>(), [248, 249]);
    assert_eq!(m.scroll, None);
    m.update(Event::Playlists(vec![p].into(), vec![], None), |_| ());
    assert!(m.selected.is_empty());
    assert_eq!(m.scroll, Some(0));
}
#[test]
fn late_placement_does_not_select_rows_after_reopening_the_same_playlist() {
    let (mut m, requests) = model();
    let mut p = playlist();
    p.songs = vec!["a".into(), "b".into()];
    m.view = View::Playlist {
        id: p.id.clone(),
        name: p.name.clone(),
    };
    m.entries = vec![p.clone()].into();
    m.total = p.songs.len();
    m.act(Action::InsertSongs(1, vec!["c".into()]));
    let Request::Order { edit, .. } = requests.try_recv().unwrap() else {
        panic!()
    };
    m.show(m.view.clone());
    p.songs.insert(1, "c".into());
    m.update(
        Event::Playlists(vec![p].into(), vec![], Some((edit, 1..2))),
        drop,
    );
    assert!(m.selected.is_empty());
    assert_eq!(m.scroll, Some(0));
}

#[test]
fn playlist_drop_rejects_missing_rows_and_invalid_gaps() {
    let (mut m, requests) = model();
    let mut p = playlist();
    p.songs = vec!["a".into(), "b".into()];
    m.view = View::Playlist {
        id: p.id.clone(),
        name: p.name.clone(),
    };
    m.entries = vec![p].into();
    m.total = 1;
    m.act(Action::Select(0, false, false));
    m.act(Action::MoveSongs(1));
    assert!(!m.error.is_empty());
    m.total = 2;
    m.act(Action::MoveSongs(3));
    assert!(requests.is_empty());
    m.act(Action::InsertSongs(1, vec!["b".into(), "c".into()]));
    let Request::Order {
        entries, operation, ..
    } = requests.try_recv().unwrap()
    else {
        panic!()
    };
    let applied = operation.apply_local(&entries[0]).unwrap().unwrap();
    assert_eq!(applied.change.local.unwrap().songs, ["a", "b", "c", "b"]);
}
#[test]
fn playlist_creation_captures_the_selection_when_the_dialog_opens() {
    let (mut model, requests) = model();
    model.total = 500;
    model.act(Action::Select(2, false, false));
    model.act(Action::Select(300, false, true));
    model.act(Action::CreateSelected);
    model.form.fields[0].1 = "Long mix".into();
    model.selected = Selection::default();
    model.act(Action::Submit);
    let Request::Selection(
        selection::SelectedRows::Ranges { ranges, .. },
        worker::Destination::Create(p),
    ) = requests.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(p.name, "Long mix");
    assert_eq!(ranges, [2..3, 300..301]);
    assert!(model.dialog.is_none());
}

#[test]
fn logout_requires_an_explicit_choice_for_pending_edits() {
    let (mut model, requests) = model();
    model.pending_changes = vec![Change {
        base: None,
        local: Some(playlist()),
        attempted: false,
    }];
    model.act(Action::Settings(Section::Logout));
    model.act(Action::ConfirmLogout);
    assert!(requests.is_empty());
    model.act(Action::SyncLogout);
    assert!(matches!(requests.try_recv(), Ok(Request::SyncLogout)));
    assert!(model.logout_status.is_some());
    model.act(Action::DiscardLogout);
    model.act(Action::Cancel);
    assert!(model.settings == Some(Section::Logout));
    assert!(requests.is_empty());
    model.update(Event::LogoutFailed("Offline".into()), |_| ());
    model.act(Action::DiscardLogout);
    assert!(
        matches!(requests.try_recv(),Ok(Request::DiscardLogout(expected, _)) if expected == model.pending_changes)
    );
}

#[test]
fn sync_logout_retries_paused_edits_and_stops_for_conflicts() {
    let (mut model, requests) = model();
    model.act(Action::Settings(Section::Logout));
    let draft = playlist();
    let id = draft.id.clone();
    model.pending_changes.push(Change {
        base: None,
        local: Some(draft),
        attempted: false,
    });
    model.playlist_issues.insert(
        id.clone(),
        PlaylistIssue {
            message: "Playlist changed".into(),
            retrying: false,
        },
    );
    model.act(Action::SyncLogout);
    assert!(requests.is_empty());
    model.playlist_issues.get_mut(&id).unwrap().retrying = true;
    model.act(Action::SyncLogout);
    assert!(matches!(requests.try_recv(), Ok(Request::SyncLogout)));
}

#[test]
fn readonly_playlists_reject_keyboard_and_menu_edits() {
    let (mut model, requests) = model();
    let mut p = playlist();
    p.readonly = true;
    p.songs = vec!["track".into()];
    model.view = View::Playlist {
        id: p.id.clone(),
        name: p.name.clone(),
    };
    model.entries = vec![p].into();
    model.total = 1;
    model.act(Action::Select(0, false, false));
    for action in [
        Action::Edit("mix".into()),
        Action::Delete("mix".into()),
        Action::RemoveSongs,
    ] {
        model.act(action);
        assert!(model.error.contains("read-only"));
        assert!(model.dialog.is_none());
    }
    assert!(requests.is_empty());
}

#[test]
fn stale_playlist_dialog_cannot_write_after_refresh() {
    for action in [Action::Edit("mix".into()), Action::Delete("mix".into())] {
        for deleted in [false, true] {
            let (mut m, requests) = model();
            let mut p = playlist();
            m.view = View::Playlist {
                id: p.id.clone(),
                name: p.name.clone(),
            };
            m.entries = vec![p.clone()].into();
            m.act(action.clone());
            p.public = true;
            let rows = if deleted { vec![] } else { vec![p] };
            m.update(Event::Library(rows.into(), vec![], vec![]), |_| ());
            m.act(Action::Submit);
            assert!(m.error.contains("playlist changed"));
            assert!(
                !std::iter::from_fn(|| requests.try_recv().ok())
                    .any(|r| matches!(r, Request::Change(_)))
            );
        }
    }
}
#[test]
fn unrelated_playlist_update_keeps_the_current_page() {
    let (mut m, requests) = model();
    m.total = 500;
    m.scroll = Some(240);
    m.selected.select(240, false, false);
    m.update(
        Event::Playlists(vec![playlist()].into(), vec![], None),
        |_| (),
    );
    assert_eq!(m.total, 500);
    assert_eq!(m.scroll, Some(240));
    assert!(m.selected.contains(240));
    assert!(requests.is_empty());
}
#[test]
fn measured_duration_follows_the_current_occurrence() {
    let (mut m, _) = model();
    let playing = |key| {
        Event::Transport(Box::new(worker::Transport {
            now: Some(Item {
                key,
                ..Default::default()
            }),
            ..Default::default()
        }))
    };
    m.update(playing(1), |_| ());
    m.update(Event::Player(Update::Duration(42.)), |_| ());
    m.update(playing(1), |_| ());
    assert_eq!(m.duration, 42.);
    m.update(playing(2), |_| ());
    assert_eq!(m.duration, 0.);
}
#[test]
fn cover_resolution_follows_display_scale_and_reuses_one_image_per_id() {
    let (mut m, requests) = model();
    let item = Item {
        cover: "cover".into(),
        ..Default::default()
    };
    for (scale, side) in [(1., 200), (1.25, 256), (1.5, 256), (2., 400)] {
        m.art.set_layout(scale, 186.);
        assert_eq!(m.art.grid_side(), side);
        assert_eq!(m.art.side(170.), side);
        assert_eq!(m.art.side(40.), Art::THUMBNAIL);
    }
    let key = m.art.key(&item, 200).unwrap();
    m.update(
        Event::CachedImage(key, RgbaImage::new(200, 200), covers::LIFETIME),
        drop,
    );
    // Keep painting the current image while the larger one is prepared.
    for _ in 0..2 {
        assert!(m.artwork(&item, Art::FULL).is_some());
    }
    let Request::Art(key, _) = requests.try_recv().unwrap() else {
        panic!("no upgrade")
    };
    assert_eq!(key.side, Art::FULL);
    // The source may have fewer pixels than we requested.
    let released = m.update(
        Event::CachedImage(key, RgbaImage::new(300, 300), covers::LIFETIME),
        drop,
    );
    assert_eq!(released.len(), 1);
    assert_eq!(m.art.image_count(), 1);
    for side in [Art::THUMBNAIL, 200, Art::FULL] {
        assert!(m.artwork(&item, side).is_some());
    }
    assert!(requests.is_empty());
}

#[test]
fn scrolling_keeps_the_overlap_and_releases_covers_outside_the_rendered_rows() {
    let (mut m, requests) = model();
    let rows = (0..100)
        .map(|i| Item {
            cover: i.to_string(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    for (i, row) in rows.iter().enumerate() {
        let key = m.art.key(row, Art::FULL).unwrap();
        let image = RgbaImage::new(1, 1);
        let event = if i % 2 == 0 {
            Event::CachedImage(key, image, covers::LIFETIME)
        } else {
            Event::Image(key, Some(image))
        };
        m.update(event, drop);
    }
    m.art.begin_frame();
    // A thumbnail used by the player stays resident alongside the grid.
    assert!(m.artwork(&rows[0], Art::THUMBNAIL).is_some());
    for row in &rows[20..80] {
        assert!(m.artwork(row, Art::FULL).is_some());
    }
    m.art.begin_frame();
    assert_eq!(m.art.image_count(), 61);
    assert!(m.artwork(&rows[0], Art::THUMBNAIL).is_some());
    for row in &rows[30..80] {
        assert!(m.artwork(row, Art::FULL).is_some());
    }
    assert!(requests.is_empty());
    assert!(m.artwork(&rows[19], Art::FULL).is_none());
    assert!(matches!(requests.try_recv(), Ok(Request::Art(..))));
}

#[test]
fn a_large_visible_grid_does_not_evict_itself() {
    let (mut m, requests) = model();
    let rows = (0..220)
        .map(|i| Item {
            cover: i.to_string(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    for row in &rows {
        let key = Art {
            epoch: m.art.epoch,
            id: row.cover.clone(),
            side: Art::FULL,
        };
        m.update(Event::Image(key, Some(RgbaImage::new(1, 1))), |_| ());
    }
    for _ in 0..3 {
        m.art.begin_frame();
        for row in &rows {
            assert!(m.artwork(row, Art::FULL).is_some());
        }
    }
    assert!(requests.is_empty());
    m.art.begin_frame();
    m.artwork(&rows[0], Art::FULL);
    m.art.begin_frame();
    assert_eq!(m.art.image_count(), 1);
    assert!(m.artwork(&rows[0], Art::FULL).is_some());
}
#[test]
fn select_all_captures_virtual_ranges_without_loading_their_rows() {
    let (mut m, requests) = model();
    m.total = 10_000_000;
    m.row_revision = 79;
    m.pages.insert(0, vec![Item::default(); PAGE]);
    m.selected.select_range(0..m.total);
    assert_eq!(m.selected.cursor, Some(m.total - 1));
    m.selected.select(500, false, true);
    assert_eq!(m.selected.len(), m.total - 1);
    let SelectedRows::Ranges {
        ranges, revision, ..
    } = m.selected_rows()
    else {
        panic!("expected virtual rows")
    };
    assert_eq!(ranges, [0..500, 501..m.total]);
    assert_eq!(revision, m.row_revision);
    assert!(requests.is_empty());

    // A small selection can still straddle a missing page.
    m.selected.select_range(PAGE - 1..PAGE + 1);
    assert!(matches!(m.selected_rows(), SelectedRows::Ranges { .. }));
    assert!(requests.is_empty());
    m.pages.insert(
        PAGE,
        vec![Item {
            id: "last".into(),
            ..Item::default()
        }],
    );
    let SelectedRows::Items(Media::Song, ids) = m.selected_rows() else {
        panic!("expected cached IDs")
    };
    assert_eq!(ids, ["", "last"]);
    m.selected.select_range(0..0);
    assert!(m.selected.is_empty() && m.selected.cursor.is_none());
}

#[test]
fn popup_arrows_start_at_the_edges_and_wrap() {
    assert_eq!(popup_row("up", None, 0), None);
    assert_eq!(popup_row("down", None, 4), Some(0));
    assert_eq!(popup_row("up", None, 4), Some(3));
    assert_eq!(popup_row("down", Some(3), 4), Some(0));
    assert_eq!(popup_row("up", Some(0), 4), Some(3));
    assert_eq!(popup_row("up", Some(2), 4), Some(1));
}

#[test]
fn list_keys_start_in_the_viewport_and_keep_the_range_anchor() {
    let (mut m, _) = model();
    m.total = 54;
    assert!(m.key_in_view("pageup", false, false, 40, 10));
    assert_eq!(m.selected.cursor, Some(40));
    assert!(m.key_in_view("pagedown", true, false, 40, 10));
    assert_eq!(m.selected.len(), 11);
    assert!(m.key_in_view("end", false, true, 40, 10));
    assert_eq!(m.selected.cursor, Some(53));
    assert!(!m.selected.contains(53));
    assert!(m.key_in_view("down", true, false, 40, 10));
    assert!(m.selected.iter().eq(40..54));
    assert_eq!(list_row("up", None, 0, 0, 10), None);
    assert_eq!(list_row("up", None, 3, 8, 10), Some(2));
    assert_eq!(list_row("home", None, 3, 2, 10), Some(0));
    assert_eq!(list_row("end", None, 3, 0, 10), Some(2));
}

#[test]
fn disjoint_selection_resolves_in_library_order() {
    let mut s = Selection::default();
    s.select(500, false, false);
    s.select(98, true, false);
    s.select(101, false, true);
    s.select(4, false, true);
    assert_eq!(s.ranges(), vec![4..5, 98..101, 102..501]);
}
#[test]
fn replacing_range_preserves_anchor() {
    let mut s = Selection::default();
    s.select(200, false, false);
    s.select(10, true, false);
    s.select(210, true, false);
    assert_eq!(s.ranges().as_slice(), std::slice::from_ref(&(200..211)));
}

#[test]
fn album_order_invalidates_cached_rows_and_rejects_late_pages() {
    let (mut m, requests) = model();
    m.act(Action::Open(View::Albums { favorites: false }));
    let old = m.generation;
    let page = || {
        Box::new(Page {
            total: 1,
            rows: vec![Item::default()],
            ..Default::default()
        })
    };
    m.update(Event::Page(old, 0, page()), |_| ());
    assert!(m.item(0).is_some());
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Page(_, View::Albums { favorites: false }, 0))
    ));
    m.act(Action::AlbumOrder(AlbumOrder::ArtistDesc));
    assert!(
        matches!(requests.try_recv(), Ok(Request::Preferences(p)) if p.album_order == AlbumOrder::ArtistDesc)
    );
    assert!(
        matches!(requests.try_recv(), Ok(Request::Page(g, View::Albums { favorites: false }, 0)) if g != old)
    );
    m.update(Event::Page(old, 0, page()), |_| ());
    assert!(m.loading && m.item(0).is_none());
    m.update(Event::Page(m.generation, 0, page()), |_| ());
    assert!(m.item(0).is_some());
}

#[test]
fn new_session_releases_images_and_ignores_late_artwork() {
    let (mut m, _) = model();
    let key = Art {
        epoch: m.art.epoch,
        id: "art".into(),
        side: Art::THUMBNAIL,
    };
    m.update(
        Event::Image(key.clone(), Some(RgbaImage::default())),
        |_| (),
    );
    let account = m.account;
    let released = m.update(
        Event::Session("https://example.test:1234/music".into(), "user".into()),
        |_| (),
    );
    assert_eq!(released.len(), 1);
    assert_eq!(m.server, "example.test");
    m.update(Event::FavoriteArtists(account, vec![Item::default()]), drop);
    assert!(m.favorite_artists.is_empty());
    m.update(Event::Image(key, Some(RgbaImage::default())), |_| {
        panic!("stale image")
    });
    assert_eq!(m.art.image_count(), 0);
}

#[test]
fn expired_art_survives_refresh_failure_and_clear_rejects_late_downloads() {
    let (mut m, requests) = model();
    let item = Item {
        cover: "image".into(),
        ..Default::default()
    };
    m.art.begin_frame();
    let key = m.art.key(&item, Art::THUMBNAIL).unwrap();
    assert!(m.artwork(&item, Art::THUMBNAIL).is_none());
    assert!(matches!(requests.try_recv(), Ok(Request::Art(..))));
    m.update(
        Event::CachedImage(key.clone(), RgbaImage::default(), Duration::ZERO),
        |_| (),
    );
    assert!(m.artwork(&item, Art::THUMBNAIL).is_some());
    assert!(requests.is_empty());
    m.update(Event::Image(key.clone(), None), |_| ());
    assert!(m.artwork(&item, Art::THUMBNAIL).is_some());
    assert!(requests.is_empty());
    let account = m.account;
    m.act(Action::ClearCovers);
    m.act(Action::ClearCovers);
    assert_eq!(m.cover_cache, CoverCache::Clearing);
    assert!(matches!(requests.try_recv(),Ok(Request::ClearCovers(s)) if s==key.epoch));
    assert_eq!(
        m.update(Event::CoversCleared(key.epoch, true), |_| ())
            .len(),
        1
    );
    assert_eq!(m.cover_cache, CoverCache::Cleared);
    assert!(requests.is_empty());
    // The pending artist response is still valid for this account.
    m.update(Event::FavoriteArtists(account, vec![Item::default()]), drop);
    assert_eq!(m.favorite_artists.len(), 1);
    m.update(Event::Image(key, Some(RgbaImage::default())), |_| {
        panic!("late image")
    });
    assert_eq!(m.art.image_count(), 0);
}
#[test]
fn every_numeric_editor_round_trips_its_own_setting_and_accepts_its_presets() {
    let (mut m, _requests) = model();
    m.act(Action::Settings(Section::ServerSync));
    for (i, field) in NumericSetting::ALL.into_iter().enumerate() {
        assert_eq!(field.index(), i);
        for &(value, _) in field.presets() {
            assert_eq!(field.parse(&value.to_string()), Ok(value));
        }
        m.apply_setting(field, &(100 + i).to_string());
    }
    m.act(Action::Cancel);
    m.act(Action::Settings(Section::ServerSync));
    for (i, (_, value)) in m.form.fields.iter().enumerate() {
        assert_eq!(value, &(100 + i).to_string());
    }
    assert_eq!(NumericSetting::AutoSync.presets()[0], (0, "Never"));
    assert_eq!(
        NumericSetting::Refresh(RefreshPage::Home).presets()[0],
        (0, "Always")
    );
    assert!(NumericSetting::AudioCacheMb.presets().is_empty());
}

#[test]
fn settings_apply_independently_and_reset_only_global_preferences() {
    let (mut m, requests) = model();
    m.prefs.tile_size = 3;
    m.prefs.audio_device = "null".into();
    m.prefs.setup_done = true;
    m.prefs.queue_open = true;
    m.act(Action::Settings(Section::ServerSync));
    for input in ["", "-1", "4", "525601", "18446744073709551615"] {
        m.apply_setting(NumericSetting::AutoSync, input);
    }
    assert!(requests.is_empty());
    m.apply_setting(NumericSetting::AutoSync, "20160");
    assert_eq!(m.prefs.interval, 20160);
    m.apply_setting(NumericSetting::Refresh(RefreshPage::Album), "15");
    m.apply_setting(NumericSetting::Refresh(RefreshPage::Artist), "-1");
    m.apply_setting(NumericSetting::Refresh(RefreshPage::Favorites), "0");
    assert_eq!(m.prefs.album_minutes, 15);
    assert_eq!(m.prefs.artist_minutes, 0);
    assert_eq!(m.prefs.favorites_minutes, 0);
    assert_eq!(requests.len(), 3);
    m.act(Action::ResetSettings);
    assert_eq!(m.dialog, Some(Dialog::ResetSettings));
    m.act(Action::Cancel);
    assert_eq!(m.settings, Some(Section::ServerSync));
    assert_eq!(m.prefs.interval, 20160);
    assert_eq!(requests.len(), 3);
    m.act(Action::ResetSettings);
    m.act(Action::Submit);
    assert_eq!(m.dialog, None);
    assert_eq!(requests.len(), 4);
    assert_eq!(m.prefs.interval, Preferences::default().interval);
    assert_eq!(m.prefs.album_minutes, 0);
    assert_eq!(m.prefs.favorites_minutes, 1);
    assert_eq!(m.prefs.tile_size, 3);
    assert_eq!(m.prefs.audio_device, "null");
    assert!(m.prefs.setup_done && m.prefs.queue_open);
}

#[test]
fn heart_sends_the_rendered_intent_and_preserves_a_second_click() {
    let (mut m, requests) = model();
    let kind = Media::Song;
    let click = || Action::SetStar(kind, "a".into(), true);
    m.update(Event::StarBatch(vec![(kind, "a".into(), true)]), drop);
    m.act(click());
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::SetStar(Media::Song, _, true))
    ));
    m.act(click());
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::SetStar(Media::Song, _, false))
    ));
    m.update(Event::StarChanged(kind, "a".into(), true), drop);
    assert!(!m.starred(kind, "a"));
    m.update(Event::StarChanged(kind, "a".into(), false), drop);
    assert!(!m.starred(kind, "a"));
}

#[test]
fn favorite_date_change_invalidates_pages_and_play_carries_id() {
    let (mut m, requests) = model();
    m.act(Action::Open(View::Songs(SongList::Favorites(
        SongOrder::default(),
    ))));
    while requests.try_recv().is_ok() {}
    m.update(
        Event::Page(
            m.generation,
            0,
            Box::new(Page {
                rows: vec![Item {
                    id: "a".into(),
                    ..Default::default()
                }],
                total: 1,
                ..Default::default()
            }),
        ),
        |_| (),
    );
    m.stars.entry(Media::Song).or_default().insert("a".into());
    m.act(Action::Activate(0));
    assert!(
        matches!(requests.try_recv(),Ok(Request::Control(Control::Start(View::Songs(SongList::Favorites(_)), PlayFrom::Row {index:0,id}))) if id=="a")
    );
    let previous = m.generation;
    m.update(
        Event::StarBatch(vec![(Media::Song, "a".into(), true)]),
        |_| (),
    );
    assert!(m.generation > previous);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Page(_, View::Songs(SongList::Favorites(_)), 0))
    ));
}

#[test]
fn album_update_reads_local_rows_once_without_reopening_the_server_page() {
    let (mut m, requests) = model();
    let album = View::Album {
        id: "a".into(),
        name: "Album".into(),
    };
    m.act(Action::Open(album.clone()));
    while requests.try_recv().is_ok() {}
    m.update(
        Event::AlbumUpdated {
            id: "other".into(),
            cover: "art".into(),
            moved_from: vec![],
        },
        drop,
    );
    assert!(requests.is_empty());
    m.update(
        Event::AlbumUpdated {
            id: "a".into(),
            cover: "new".into(),
            moved_from: vec![],
        },
        drop,
    );
    assert!(matches!(requests.try_recv(),Ok(Request::Page(_,v,0)) if v==album));
    assert!(requests.is_empty());
    assert_eq!(
        m.art.cover_id(&Item {
            album_id: "a".into(),
            ..Item::default()
        }),
        "new"
    );
    m.update(
        Event::AlbumUpdated {
            id: "b".into(),
            cover: "art".into(),
            moved_from: vec!["a".into()],
        },
        drop,
    );
    assert!(matches!(requests.try_recv(),Ok(Request::Page(_,v,0)) if v==album));
    assert!(requests.is_empty());
}

#[test]
fn history_cache_does_not_skip_refresh_on_open() {
    let (mut m, requests) = model();
    let album = View::Album {
        id: "a".into(),
        name: "Example".into(),
    };
    m.act(Action::Open(album.clone()));
    assert!(matches!(requests.try_recv(), Ok(Request::Page(_, _, 0))));
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::OpenPersonal(_, false))
    ));
    m.update(Event::Page(m.generation, 0, Box::default()), |_| ());
    m.act(Action::Open(View::Home));
    while requests.try_recv().is_ok() {}
    m.act(Action::Back);
    assert!(matches!(requests.try_recv(),Ok(Request::OpenPersonal(v,false)) if v==album));
    assert!(requests.is_empty());
}

#[test]
fn only_the_source_occurrence_is_current_for_repeated_songs() {
    let (mut m, _) = model();
    let song = Item {
        id: "a".into(),
        key: 3,
        ..Default::default()
    };
    m.entries = vec![Playlist {
        id: "p".into(),
        songs: vec!["a".into(), "a".into()],
        ..Default::default()
    }]
    .into();
    m.view = View::Playlist {
        id: "p".into(),
        name: "mix".into(),
    };
    for row in [Some(1), None, Some(0)] {
        m.update_transport(worker::Transport {
            now: Some(song.clone()),
            playlist_row: row.map(|i| ("p".into(), i)),
            ..Default::default()
        });
        for i in 0..2 {
            assert_eq!(m.is_playing_row(i, &song), row == Some(i));
        }
    }
}

#[test]
fn search_play_and_release_play_use_their_own_album() {
    let (mut m, requests) = model();
    m.view = View::Discography {
        id: "artist".into(),
        name: "Artist".into(),
        favorites: false,
    };
    m.act(Action::PlayAlbum("a".into(), "Album".into()));
    assert!(
        matches!(requests.try_recv(),Ok(Request::Control(Control::Start(View::Album{id,..},PlayFrom::First))) if id=="a")
    );
    m.search.text = "echo".into();
    m.search.set(
        "echo".into(),
        vec![muswag_library::Hit {
            kind: muswag_library::Kind::Song,
            record: muswag_library::Record {
                id: "s".into(),
                album_id: "b".into(),
                album: "Live".into(),
                title: "Echo".into(),
                ..Default::default()
            },
        }],
    );
    m.act(Action::PlayHit(0));
    assert!(
        matches!(requests.try_recv(),Ok(Request::Control(Control::Start(View::Album{id,..},PlayFrom::Row{id:song,..}))) if id=="b" && song=="s")
    );
    assert!(matches!(m.view, View::Discography { .. }));
}

#[test]
fn sync_feedback_survives_unrelated_events_and_retry_clears_the_error() {
    let (mut m, requests) = model();
    m.act(Action::Settings(Section::ServerSync));
    m.act(Action::RescanLibrary);
    m.act(Action::SyncLibrary);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Sync { force: true })
    ));
    assert!(requests.is_empty());
    m.update(Event::CatalogStarted { force: true }, drop);
    m.update(Event::PlaylistsStarted, drop);
    m.update(Event::CatalogProgress(CatalogProgress::Songs(500)), drop);
    m.update(Event::Error("Playback error".into()), drop);
    assert_eq!(m.progress, "Reading songs… 500");
    m.act(Action::Cancel);
    m.act(Action::Settings(Section::ServerSync));
    assert!(m.sync.catalog.as_ref().unwrap().force);
    m.update(Event::PlaylistsFinished(Err("offline".into())), drop);
    assert!(m.error.is_empty());
    assert!(m.sync.catalog.as_ref().unwrap().force);
    m.update(Event::CatalogFinished(Err("bad album".into())), drop);
    assert!(!m.sync.active());
    assert_eq!(m.sync.playlist_error.as_deref(), Some("offline"));
    m.update(Event::PlaylistsStarted, drop);
    m.update(Event::PlaylistsFinished(Ok(())), drop);
    assert!(m.sync.playlist_error.is_none());
    assert_eq!(m.sync.catalog_error.as_deref(), Some("bad album"));
    m.act(Action::SyncLibrary);
    assert!(m.sync.catalog_error.is_none());
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Sync { force: false })
    ));
}
