//! Only this worker mutates playlist state. Network threads receive immutable plans,
// never the live queue of local edits. Playback and browsing remain available.
use super::*;
use crate::PlaylistIssue;
use muswag_library::playlists::{Operation, Plan, Remote};
use std::time::SystemTime;

#[derive(Default)]
pub(super) struct Writes {
    pub(super) running: Option<String>,
    queued: bool,
    pauses: HashMap<String, Retry>,
    wakeup: Option<Instant>,
    pub(super) logout: bool,
}

struct Retry {
    attempts: u32,
    at: Instant,
    message: String,
}

impl State {
    pub(super) fn schedule_edits(&mut self) -> Result<()> {
        let mut issues = HashMap::new();
        let mut oldest: Option<SystemTime> = None;
        let pending = self.db.edit_statuses()?;
        self.writes.queued = !pending.is_empty() || self.writes.logout;
        for edit in pending {
            oldest = Some(oldest.map_or(edit.queued_at, |time| time.min(edit.queued_at)));
            if let Some(message) = edit.issue {
                issues.insert(
                    edit.id,
                    PlaylistIssue {
                        message,
                        retrying: false,
                    },
                );
            } else if let Some(retry) = self.writes.pauses.get(&edit.id) {
                issues.insert(
                    edit.id,
                    PlaylistIssue {
                        message: retry.message.clone(),
                        retrying: true,
                    },
                );
            }
        }
        self.emit(Event::PlaylistIssues(issues, oldest));
        Ok(())
    }

    fn check_edit(&self, id: &str, expected: Option<&Playlist>) -> Result<()> {
        ensure!(
            self.client.is_some() && !self.writes.logout,
            "Sign in before editing playlists"
        );
        ensure!(
            self.playlists.iter().find(|p| p.id == id) == expected,
            "Playlist changed while editing. Try again"
        );
        Ok(())
    }

    pub(super) fn edit(&mut self, change: Change) -> Result<()> {
        self.check_edit(change.id(), change.base.as_ref())?;
        self.db.enqueue_edit(change, None)?;
        self.playlists()
    }

    pub(super) fn edit_rows(
        &mut self,
        base: &Playlist,
        operation: Operation,
        edit: Option<u64>,
    ) -> Result<()> {
        self.check_edit(&base.id, Some(base))?;
        let Some(applied) = operation.apply_local(base)? else {
            return Ok(());
        };
        let removal = match &operation {
            Operation::Remove(rows) => Some(undo::Removal::Playlist {
                id: base.id.clone(),
                tracks: playlists::RemovedTracks::new(base, rows),
            }),
            _ => None,
        };
        self.db.enqueue_edit(applied.change, Some(operation))?;
        if let Some(removal) = removal {
            self.remember_removal(removal);
        }
        self.publish_playlists(edit.zip(applied.placement))
    }

    pub(super) fn append(&mut self, id: String, ids: Vec<String>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let playlists = self.playlists.clone();
        let p = playlists
            .iter()
            .find(|p| p.id == id)
            .context("Playlist missing")?;
        self.edit_rows(p, Operation::Insert(p.songs.len(), ids), None)?;
        self.emit(Event::PlaylistAppended(id));
        Ok(())
    }

    pub(super) fn flush_edits(&mut self) -> Result<()> {
        if !self.writes.queued
            || self.writes.running.is_some()
            || self.busy
            || self.reading_playlists
            || self.client.is_none()
        {
            return Ok(());
        }
        self.writes.queued = false;
        let pending = self.db.edit_statuses()?;
        let now = Instant::now();
        let mut next_retry = None;
        for edit in &pending {
            if edit.issue.is_some() {
                continue;
            }
            let id = &edit.id;
            if let Some(retry) = self.writes.pauses.get(id)
                && retry.at > now
            {
                next_retry = Some(retry.at.min(next_retry.unwrap_or(retry.at)));
                continue;
            }
            let outbox = self.db.outbox(id)?.context("Missing pending edit")?;
            let id = id.clone();
            let client = self.client()?;
            let tx = self.tx.clone();
            let reply_id = id.clone();
            if let Err(error) = background("playlist-inspect", move || {
                let _ = tx.try_send(Request::Inspected(
                    reply_id,
                    client.inspect_playlist(&outbox),
                ));
            }) {
                return self.failed_write(id, error);
            }
            self.writes.running = Some(id);
            return Ok(());
        }
        // Coalesce retries across all pending playlists. A long offline
        // session must not require one sleeping thread per playlist.
        if let Some(at) = next_retry
            && self.writes.wakeup.is_none_or(|t| t <= now || t > at)
        {
            let weak = self.tx.downgrade();
            if let Err(error) = background("playlist-retry", move || {
                thread::sleep(at.saturating_duration_since(Instant::now()));
                if let Some(tx) = weak.upgrade() {
                    let _ = tx.try_send(Request::FlushEdits);
                }
            }) {
                self.writes.queued = true;
                return Err(error);
            }
            self.writes.wakeup = Some(at);
        }
        if self.writes.logout {
            if self.favorite_edits_busy() {
                self.writes.queued = true;
                return Ok(());
            }
            ensure!(
                pending.is_empty(),
                "Playlist changes couldn’t sync. You’re still signed in."
            );
            let remaining = self.db.personal_pending()?;
            if !remaining.is_empty() {
                let message = if !remaining.issues.is_empty() {
                    "The server rejected a favorite change. You’re still signed in."
                } else {
                    "Couldn’t sync favorites. Check your connection and try again."
                };
                self.emit(Event::PersonalPending(remaining));
                bail!(message);
            }
            self.logout(vec![])?;
        }
        Ok(())
    }

    pub(super) fn inspected(&mut self, id: String, result: Result<Remote>) -> Result<()> {
        self.writes.running = None;
        self.writes.queued = true;
        let Some(mut outbox) = self.db.outbox(&id)? else {
            return Ok(());
        };
        let remote = match result {
            Ok(r) => r,
            Err(e) => return self.failed_write(id, e),
        };
        let observed = remote.matches.first();
        let contested = if outbox.change.base.is_none()
            && let Some(candidate) = observed
        {
            self.db.contested_creation(&outbox, candidate)?
        } else {
            false
        };
        let snapshot = observed.cloned();
        let plan = if contested {
            Err(anyhow::anyhow!(
                "Several drafts could match the same newly created playlist"
            ))
        } else {
            outbox.plan(remote)
        };
        match plan {
            Err(error) => {
                self.writes.pauses.remove(&id);
                outbox.issue = Some(error.to_string());
                if outbox.change.base.is_some() {
                    self.db.finish_edit(&id, snapshot.as_ref(), Some(&outbox))?;
                } else {
                    self.db.save_outbox(&id, &outbox)?;
                }
                self.playlists()
            }
            Ok(Plan::Complete(playlist)) => {
                let old = id.clone();
                self.db.finish_edit(&id, playlist.as_ref(), None)?;
                self.writes.pauses.remove(&id);
                if let Some(p) = playlist
                    && p.id != old
                {
                    self.rename_source(&old, &p.id)?;
                    self.rename_removals(&old, &p.id);
                    self.emit(Event::PlaylistRenamed(old, p.id));
                }
                self.playlists()
            }
            Ok(Plan::Write(write)) => {
                // Reserve a worker before marking a creation as attempted.
                // Dropping the sender on a failed commit cancels the write.
                let client = self.client()?;
                let tx = self.tx.clone();
                let next_id = outbox.change.id().to_owned();
                let reply_id = next_id.clone();
                let (start, ready) = std::sync::mpsc::channel::<Change>();
                if let Err(error) = background("playlist-write", move || {
                    if let Ok(change) = ready.recv() {
                        let _ =
                            tx.try_send(Request::Saved(reply_id, client.write_playlist(&change)));
                    }
                }) {
                    return self.failed_write(id, error);
                }
                // Commit the attempt first, including any new server ID obtained
                // during creation. A crash now will be reconciled by reading.
                self.db
                    .finish_edit(&id, outbox.change.base.as_ref(), Some(&outbox))?;
                if id != next_id {
                    self.writes.pauses.remove(&id);
                    self.rename_source(&id, &next_id)?;
                    self.rename_removals(&id, &next_id);
                    self.emit(Event::PlaylistRenamed(id, next_id.clone()));
                }
                self.playlists()?;
                start
                    .send(write)
                    .map_err(|_| anyhow::anyhow!("Playlist worker stopped"))?;
                self.writes.running = Some(next_id);
                Ok(())
            }
        }
    }

    pub(super) fn saved(&mut self, id: String, result: Result<Option<String>>) -> Result<()> {
        self.writes.running = None;
        self.writes.queued = true;
        match result {
            Err(e) => {
                let mut outbox = self.db.outbox(&id)?.context("Missing playlist write")?;
                if !outbox.refused(&e) {
                    return self.failed_write(id, e);
                }
                self.db.save_outbox(&id, &outbox)?;
                self.writes.pauses.remove(&id);
                self.playlists()
            }
            Ok(created) => {
                let mut outbox = self.db.outbox(&id)?.context("Missing playlist write")?;
                outbox.confirmed(created)?;
                self.db.save_outbox(&id, &outbox)?;
                self.writes.pauses.remove(&id);
                Ok(())
            }
        }
    }

    fn failed_write(&mut self, id: String, error: anyhow::Error) -> Result<()> {
        let attempts = self
            .writes
            .pauses
            .get(&id)
            .map_or(0, |retry| retry.attempts);
        let seconds = (5_u64 << attempts.min(6)).min(300);
        self.writes.pauses.insert(
            id,
            Retry {
                attempts: attempts.saturating_add(1),
                at: Instant::now() + Duration::from_secs(seconds),
                message: format!("{error}. Retrying automatically."),
            },
        );
        self.schedule_edits()
    }

    pub(super) fn resolve_edit(&mut self, expected: Change, copy: bool) -> Result<()> {
        ensure!(
            self.writes.running.as_deref() != Some(expected.id()),
            "Playlist write still running"
        );
        self.db.review_edit(&expected, copy)?;
        self.writes.pauses.remove(expected.id());
        self.playlists()
    }

    pub(super) fn retry_edit(&mut self, id: String) -> Result<()> {
        ensure!(
            self.writes.running.as_deref() != Some(&id),
            "Playlist write still running"
        );
        if let Some(mut edit) = self.db.outbox(&id)? {
            edit.issue = None;
            self.db.save_outbox(&id, &edit)?;
            self.writes.pauses.remove(&id);
        }
        self.schedule_edits()
    }

    pub(super) fn sync_logout(&mut self) -> Result<()> {
        ensure!(self.client.is_some(), "Sign in before syncing changes");
        if !self.db.personal_pending()?.is_empty() {
            self.retry_favorites()?;
        }
        self.writes.logout = true;
        self.writes.pauses.clear();
        self.writes.queued = true;
        Ok(())
    }
}

#[test]
fn order_acknowledges_only_the_snapshot_that_was_edited() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, events) = tests::state(dir.path())?;
    s.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    s.db.replace_playlists(&[Playlist {
        id: "p".into(),
        name: "Mix".into(),
        songs: ["a", "b", "a", "c"].map(String::from).to_vec(),
        ..Default::default()
    }])?;
    s.library()?;
    let original = s.playlists.clone();
    let request = |edit| Request::Order {
        id: "p".into(),
        entries: original.clone(),
        operation: Operation::Move(vec![2], 1),
        edit,
    };
    s.handle(request(1))?;
    assert!(s.handle(request(2)).is_err());
    let saved = s.db.pending()?;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].local.as_ref().unwrap().songs, ["a", "a", "b", "c"]);
    let mut replies = std::iter::from_fn(|| events.try_recv().ok()).filter_map(|event| {
        if let Event::Playlists(entries, _, Some(placement)) = event {
            assert!(Arc::ptr_eq(&entries, &s.playlists));
            Some(placement)
        } else {
            None
        }
    });
    assert_eq!(replies.next(), Some((1, 1..2)));
    assert_eq!(replies.next(), None);
    Ok(())
}

#[test]
fn edits_continue_during_a_refresh_and_failed_signout_keeps_the_outbox() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let auth = Credentials::new("http://127.0.0.1:1", "fixture", "fixture")?;
    db.login(&auth)?;
    let p = Playlist {
        id: "p".into(),
        name: "Mix".into(),
        ..Default::default()
    };
    db.replace_playlists(std::slice::from_ref(&p))?;
    let (events, rx) = unbounded();
    let mut state = State::new(db, events, unbounded().0, unbounded().0);
    state.client = Some(Client::new(auth)?);
    state.library()?;
    state.reading_playlists = true;
    state.append("p".into(), vec!["a".into()])?;
    let stale = state.db.pending()?;
    state.append("p".into(), vec!["b".into(), "a".into()])?;
    state.flush_edits()?;
    assert!(state.writes.running.is_none());
    state.reading_playlists = false;
    state.db.replace_playlists(&[p])?;
    state.playlists()?;
    assert_eq!(state.playlists[0].songs, ["a", "b", "a"]);
    assert!(state.logout(stale).is_err());
    state.sync_logout()?;
    state.failed_write("p".into(), anyhow::anyhow!("offline"))?;
    state.dispatch(Request::FlushEdits);
    assert!(!state.writes.logout && state.writes.running.is_none());
    assert!(
        std::iter::from_fn(|| rx.try_recv().ok())
            .any(|event| matches!(event, Event::LogoutFailed(_)))
    );
    assert!(state.db.credentials()?.is_some());
    let latest = state.db.pending()?;
    assert_eq!(latest.len(), 1);
    state.logout(latest)?;
    assert!(state.db.pending()?.is_empty());
    assert!(state.db.credentials()?.is_none());
    Ok(())
}
