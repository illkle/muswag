//! Durable per-playlist outbox. The flattened Change remains readable by existing
//! native profiles. An attempt freezes exactly what went over the wire, while
//! later operations and the latest local view can still be saved during a write.
use crate::{Change, Client, Library, Playlist};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::SystemTime;

/// A server error response is distinct from losing a connection during a
/// mutation. Only a definite refusal permits a new create without inspection.
#[derive(Debug)]
pub(crate) struct Refusal(pub String);
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refusal {}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Operation {
    Insert(usize, Vec<String>),
    Move(Vec<usize>, usize),
    Remove(Vec<usize>),
}

/// The displayed order and its placement are derived from the same journal entry.
pub struct AppliedEdit {
    pub change: Change,
    pub placement: Option<std::ops::Range<usize>>,
}

impl Operation {
    /// Skip empty edits and dropping an intact block back onto itself.
    /// Equal song IDs can also hide a move. Only apply_local can detect that.
    pub fn is_trivial(&self) -> bool {
        match self {
            Self::Insert(_, ids) => ids.is_empty(),
            Self::Remove(rows) => rows.is_empty(),
            Self::Move(rows, gap) => rows.first().is_none_or(|&first| {
                gap.checked_sub(first)
                    .is_some_and(|offset| offset <= rows.len())
                    && rows.windows(2).all(|p| p[0].checked_add(1) == Some(p[1]))
            }),
        }
    }

    /// Indices and the drop gap refer to the unmodified order. Only server
    /// reconciliation needs to map occurrences between two different orders.
    pub fn apply_local(&self, base: &Playlist) -> Result<Option<AppliedEdit>> {
        ensure!(!base.readonly, "This playlist is read-only");
        let len = base.songs.len();
        match self {
            Self::Insert(gap, _) => ensure!(*gap <= len, "Invalid playlist insertion"),
            Self::Move(rows, _) | Self::Remove(rows) => {
                ensure!(
                    rows.last().is_none_or(|&i| i < len)
                        && rows.windows(2).all(|pair| pair[0] < pair[1]),
                    "Invalid playlist selection"
                );
                if let Self::Move(_, gap) = self {
                    ensure!(*gap <= len, "Invalid playlist move");
                }
            }
        }
        if self.is_trivial() {
            return Ok(None);
        }
        let mut local = base.clone();
        let placement = match self {
            Self::Insert(gap, ids) => {
                local.songs.splice(*gap..*gap, ids.iter().cloned());
                Some(*gap..*gap + ids.len())
            }
            Self::Move(rows, _) | Self::Remove(rows) => {
                let mut selected = rows.iter().copied().peekable();
                let mut index = 0;
                let removed = local.songs.extract_if(.., |_| {
                    let take = selected.next_if_eq(&index).is_some();
                    index += 1;
                    take
                });
                if let Self::Move(_, gap) = self {
                    let at = gap - rows.partition_point(|i| i < gap);
                    let moved = removed.collect::<Vec<_>>();
                    local.songs.splice(at..at, moved);
                    Some(at..at + rows.len())
                } else {
                    removed.for_each(drop);
                    None
                }
            }
        };
        if local.songs == base.songs {
            return Ok(None);
        }
        Ok(Some(AppliedEdit {
            change: Change {
                base: Some(base.clone()),
                local: Some(local),
                attempted: false,
            },
            placement,
        }))
    }
}

/// Positions refer to occurrences in the order before the removal. Keep one
/// exact order for validation, without retaining any other playlist metadata.
pub struct RemovedTracks {
    before: Vec<String>,
    rows: Vec<usize>,
}

impl RemovedTracks {
    pub fn new(playlist: &Playlist, rows: &[usize]) -> Self {
        Self {
            before: playlist.songs.clone(),
            rows: rows.to_vec(),
        }
    }

    pub fn count(&self) -> usize {
        self.rows.len()
    }
}

// The wire protocol has no entry IDs. Match duplicate IDs in encounter order.
// Replay on two timelines: local edits use indices in the previous local view,
// while server additions and removals must not shift those indices.
fn replay(base: &[String], remote: &[String], ops: &[Operation]) -> Result<Vec<String>> {
    let mut keys = HashMap::<&str, VecDeque<usize>>::new();
    for (i, song) in base.iter().enumerate() {
        keys.entry(song).or_default().push_back(i);
    }
    let mut local: Vec<_> = (0..base.len()).collect();
    let mut next = base.len() + remote.len();
    let mut result: Vec<_> = remote
        .iter()
        .enumerate()
        .map(|(i, song)| {
            let id = keys
                .get_mut(song.as_str())
                .and_then(VecDeque::pop_front)
                .unwrap_or(base.len() + i);
            (id, song.clone())
        })
        .collect();
    for op in ops {
        let (rows, gap) = match op {
            Operation::Insert(at, songs) => {
                let target = local
                    .get(*at)
                    .and_then(|k| result.iter().position(|(id, _)| id == k))
                    .unwrap_or(result.len());
                ensure!(*at <= local.len(), "Invalid playlist insertion");
                local.splice(*at..*at, next..next + songs.len());
                result.splice(target..target, (next..).zip(songs.iter().cloned()));
                next += songs.len();
                continue;
            }
            Operation::Move(rows, gap) => (rows, Some(*gap)),
            Operation::Remove(rows) => (rows, None),
        };
        let mut selected = HashSet::with_capacity(rows.len());
        for &row in rows {
            selected.insert(*local.get(row).context("Invalid playlist edit")?);
        }
        let anchor = gap.and_then(|i| {
            local
                .get(i..)?
                .iter()
                .find(|k| !selected.contains(k))
                .copied()
        });
        let local_items = local
            .extract_if(.., |id| selected.contains(id))
            .collect::<Vec<_>>();
        let moving = result
            .extract_if(.., |(id, _)| selected.contains(id))
            .collect::<Vec<_>>();
        if gap.is_some() {
            let at = anchor
                .and_then(|k| local.iter().position(|&id| k == id))
                .unwrap_or(local.len());
            local.splice(at..at, local_items);
            let target = anchor
                .and_then(|k| result.iter().position(|(id, _)| *id == k))
                .unwrap_or(result.len());
            result.splice(target..target, moving);
        }
    }
    Ok(result.into_iter().map(|(_, song)| song).collect())
}

#[derive(Clone, Serialize, Deserialize)]
struct Attempt {
    expected: Option<Playlist>,
    known_ids: Vec<String>,
    confirmed: bool,
    created_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Outbox {
    #[serde(flatten)]
    pub change: Change,
    /// Time of the first unacknowledged edit. Retries and re-keying a new
    /// playlist must not restart the notification delay.
    #[serde(default = "SystemTime::now")]
    pub queued_at: SystemTime,
    #[serde(default)]
    ops: Vec<Operation>,
    #[serde(default)]
    attempt: Option<Attempt>,
    #[serde(default)]
    pub issue: Option<String>,
}

pub struct Remote {
    pub known_ids: Vec<String>,
    pub matches: Vec<Playlist>,
}

impl Client {
    /// Only read the playlist being written. Before a create record all existing
    /// IDs so a lost reply can never be resolved by name alone.
    pub fn inspect_playlist(&self, outbox: &Outbox) -> Result<Remote> {
        let ids = self.playlist_ids()?;
        let mut matches = vec![];
        if let Some(base) = &outbox.change.base {
            if ids.contains(&base.id) {
                let mut remote = self.playlist(&base.id)?;
                // A successful write can briefly read back the old metadata.
                // Retry only the read, never the mutation.
                if let Some(attempt) = &outbox.attempt
                    && attempt.confirmed
                    && let Some(expected) = &attempt.expected
                    && ((expected.comment != base.comment && remote.comment == base.comment)
                        || (expected.name != base.name && remote.name == base.name))
                {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    remote = self.playlist(&base.id)?;
                }
                matches.push(remote);
            }
        } else if let Some(a) = &outbox.attempt {
            let wanted = a.expected.as_ref().context("Missing creation details")?;
            let known: HashSet<_> = a.known_ids.iter().collect();
            for id in &ids {
                if known.contains(id) || a.created_id.as_ref().is_some_and(|created| created != id)
                {
                    continue;
                }
                let p = self.playlist(id)?;
                if p.name == wanted.name && p.songs == wanted.songs && !p.readonly {
                    matches.push(p)
                }
            }
        }
        Ok(Remote {
            known_ids: ids,
            matches,
        })
    }
}

pub enum Plan {
    Write(Change),
    Complete(Option<Playlist>),
}

impl Outbox {
    fn new(change: Change) -> Self {
        Self {
            change,
            queued_at: SystemTime::now(),
            ops: vec![],
            attempt: None,
            issue: None,
        }
    }

    pub fn refused(&mut self, error: &anyhow::Error) -> bool {
        if !error.is::<Refusal>() {
            return false;
        }
        self.change.attempted = false;
        self.attempt = None;
        self.issue = Some(error.to_string());
        true
    }

    pub fn confirmed(&mut self, created_id: Option<String>) -> Result<()> {
        let attempt = self.attempt.as_mut().context("No pending playlist write")?;
        attempt.confirmed = true;
        attempt.created_id = created_id;
        Ok(())
    }

    pub fn conflicts_with_creation(&self, other: &Self, p: &Playlist) -> bool {
        self.change.id() != other.change.id()
            && other.change.base.is_none()
            && other.attempt.as_ref().is_some_and(|a| {
                !a.known_ids.contains(&p.id)
                    && a.created_id.as_ref().is_none_or(|id| id == &p.id)
                    && a.expected
                        .as_ref()
                        .is_some_and(|wanted| wanted.name == p.name && wanted.songs == p.songs)
            })
    }

    // Previous native versions stored only the attempted snapshot. Freeze
    // that snapshot before accepting a new operation or interpreting a retry.
    fn upgrade_attempt(&mut self) -> Result<()> {
        if self.change.attempted && self.attempt.is_none() {
            ensure!(
                self.change.base.is_some(),
                "Review the interrupted creation before saving a copy"
            );
            self.attempt = Some(Attempt {
                expected: self.change.local.clone(),
                known_ids: vec![],
                confirmed: false,
                created_id: None,
            });
        }
        Ok(())
    }

    /// Check an uncertain write before issuing any new mutation. A divergent
    /// read-back is an explicit conflict, never grounds for blindly replaying.
    pub fn plan(&mut self, mut state: Remote) -> Result<Plan> {
        ensure!(
            state.matches.len() <= 1,
            "Several playlists match the interrupted creation"
        );
        let remote = state.matches.pop();
        self.upgrade_attempt()?;
        let base = self.change.base.as_ref();
        let Some(remote) = remote else {
            if self.attempt.is_some() && base.is_none() {
                bail!("Creation was interrupted. Verify the server before making a copy");
            }
            if self.change.local.is_none() {
                return Ok(Plan::Complete(None));
            }
            ensure!(base.is_none(), "This playlist was deleted on the server");
            return self.freeze(None, self.change.local.clone(), state.known_ids);
        };
        ensure!(!remote.readonly, "This playlist is read-only");
        let mut patch_create = false;
        let previous = if let Some(attempt) = &self.attempt {
            let expected = attempt.expected.as_ref();
            if !attempt.confirmed && base == Some(&remote) && expected != base {
                return Ok(Plan::Write(Change {
                    base: base.cloned(),
                    local: expected.cloned(),
                    attempted: false,
                }));
            }
            let expected = expected.context("Playlist changed during deletion")?;
            ensure!(
                (expected.songs == remote.songs || base.is_some_and(|b| b.songs == expected.songs))
                    && (expected.name == remote.name
                        || base.is_some_and(|b| b.name == expected.name)),
                "The playlist changed during a write. Review your edits"
            );
            patch_create = base.is_none();
            ensure!(
                patch_create
                    || expected.public == remote.public
                    || base.is_some_and(|b| b.public == expected.public),
                "Review the playlist visibility on the server"
            );
            ensure!(
                patch_create
                    || expected.comment == remote.comment
                    || base.is_some_and(|b| b.comment == expected.comment),
                "Review the playlist description on the server"
            );
            expected
        } else {
            base.context("Unexpected playlist during creation")?
        };
        let local = if let Some(local) = &self.change.local {
            // Merge different fields independently. A later offline edit must not
            // silently overwrite another client's edit to the same field.
            ensure!(
                previous.name == local.name
                    || previous.name == remote.name
                    || local.name == remote.name,
                "The playlist was renamed on both devices. Review your edits"
            );
            ensure!(
                patch_create
                    || previous.comment == local.comment
                    || previous.comment == remote.comment
                    || local.comment == remote.comment,
                "The playlist description changed on both devices. Review your edits"
            );
            let mut merged = remote.clone();
            if previous.name != local.name {
                merged.name.clone_from(&local.name);
            }
            if patch_create || previous.comment != local.comment {
                merged.comment.clone_from(&local.comment);
            }
            if patch_create || previous.public != local.public {
                merged.public = local.public;
            }
            if previous.songs == remote.songs {
                merged.songs.clone_from(&local.songs);
            } else if !self.ops.is_empty() {
                ensure!(
                    replay(&previous.songs, &previous.songs, &self.ops)? == local.songs,
                    "Some local operations predate this version. Review the playlist"
                );
                merged.songs = replay(&previous.songs, &remote.songs, &self.ops)?;
            } else {
                ensure!(
                    previous.songs == local.songs,
                    "Cannot merge a legacy playlist reorder"
                );
            }
            if merged == remote {
                return Ok(Plan::Complete(Some(remote)));
            }
            Some(merged)
        } else {
            ensure!(
                previous.songs == remote.songs
                    && previous.name == remote.name
                    && previous.comment == remote.comment
                    && previous.public == remote.public,
                "This playlist changed before deletion"
            );
            None
        };
        self.freeze(Some(remote), local, vec![])
    }

    fn freeze(
        &mut self,
        base: Option<Playlist>,
        local: Option<Playlist>,
        known_ids: Vec<String>,
    ) -> Result<Plan> {
        self.ops.clear();
        self.attempt = Some(Attempt {
            expected: local.clone(),
            known_ids,
            confirmed: false,
            created_id: None,
        });
        self.change = Change {
            base,
            local,
            attempted: true,
        };
        let mut send = self.change.clone();
        send.attempted = false;
        Ok(Plan::Write(send))
    }
}

/// Scheduling only needs the ID, age and any persistent failure. Skipping
/// the playlist bodies also skips their potentially large operation journals.
pub struct EditStatus {
    pub id: String,
    pub queued_at: SystemTime,
    pub issue: Option<String>,
}

impl Library {
    pub fn edit_statuses(&self) -> Result<Vec<EditStatus>> {
        #[derive(Deserialize)]
        struct Status {
            #[serde(default = "SystemTime::now")]
            queued_at: SystemTime,
            issue: Option<String>,
        }
        let mut stmt = self
            .db
            .prepare_cached("SELECT id,data FROM edits ORDER BY rowid")?;
        let mut rows = stmt.query([])?;
        let mut statuses = Vec::new();
        while let Some(row) = rows.next()? {
            let status: Status = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
            statuses.push(EditStatus {
                id: row.get(0)?,
                queued_at: status.queued_at,
                issue: status.issue,
            });
        }
        Ok(statuses)
    }

    pub fn outbox(&self, id: &str) -> Result<Option<Outbox>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT data FROM edits WHERE id=?")?;
        let mut rows = stmt.query([id])?;
        rows.next()?
            .map(|row| Ok(serde_json::from_str(row.get_ref(0)?.as_str()?)?))
            .transpose()
    }

    pub fn contested_creation(&self, edit: &Outbox, candidate: &Playlist) -> Result<bool> {
        let mut stmt = self.db.prepare_cached(
            "SELECT data FROM edits WHERE id<>? AND json_type(data,'$.base')='null'
             AND json_type(data,'$.attempt')='object'",
        )?;
        let mut rows = stmt.query([edit.change.id()])?;
        while let Some(row) = rows.next()? {
            let other = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            if edit.conflicts_with_creation(&other, candidate) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Since one worker owns this connection, a single replacement durably
    /// saves both the operation journal and the resulting local view.
    pub fn enqueue_edit(&self, change: Change, op: Option<Operation>) -> Result<()> {
        self.enqueue_operations(change, op)
    }

    pub fn restore_tracks(&self, current: &Playlist, removed: RemovedTracks) -> Result<()> {
        ensure!(!current.readonly, "This playlist is read-only");
        let RemovedTracks { before, rows } = removed;
        let mut positions = rows.iter().copied().peekable();
        let kept = before
            .iter()
            .enumerate()
            .filter_map(|(i, id)| positions.next_if_eq(&i).is_none().then_some(id));
        ensure!(
            kept.eq(&current.songs) && positions.next().is_none(),
            "The playlist changed. Cannot undo this removal."
        );
        let mut local = current.clone();
        local.songs = before;
        // If a write hasn't begun, cancel just the last operation. Older
        // edits, including a pending creation, must stay in the outbox.
        if let Some(mut pending) = self.outbox(&current.id)?
            && pending.change.local.as_ref() == Some(current)
            && matches!(pending.ops.last(), Some(Operation::Remove(last)) if last == &rows)
        {
            pending.ops.pop();
            if pending.change.base.as_ref() == Some(&local)
                && !pending.change.attempted
                && pending.attempt.is_none()
                && pending.issue.is_none()
                && pending.ops.is_empty()
            {
                self.db
                    .execute("DELETE FROM edits WHERE id=?", [&current.id])?;
                return Ok(());
            }
            pending.change.local = Some(local);
            return self.save_outbox(&current.id, &pending);
        }
        // The server may already have the removal. Journal contiguous runs
        // in ascending order, so each gap is in the partially restored list.
        let mut inserts = Vec::new();
        for &i in &rows {
            if let Some(Operation::Insert(at, ids)) = inserts.last_mut()
                && *at + ids.len() == i
            {
                ids.push(local.songs[i].clone());
            } else {
                inserts.push(Operation::Insert(i, vec![local.songs[i].clone()]));
            }
        }
        self.enqueue_operations(
            Change {
                base: Some(current.clone()),
                local: Some(local),
                attempted: false,
            },
            inserts,
        )
    }

    fn enqueue_operations(
        &self,
        change: Change,
        ops: impl IntoIterator<Item = Operation>,
    ) -> Result<()> {
        ensure!(
            change.base.is_some() || change.local.is_some(),
            "Empty playlist edit"
        );
        let id = change.id().to_owned();
        ensure!(
            !id.is_empty() && change.local.as_ref().is_none_or(|p| p.id == id),
            "Invalid playlist edit"
        );
        ensure!(
            !change.base.as_ref().is_some_and(|p| p.readonly),
            "This playlist is read-only"
        );
        let mut pending = if let Some(mut pending) = self.outbox(&id)? {
            ensure!(
                change.base == pending.change.local,
                "Playlist changed while editing"
            );
            if pending.change.base.is_none()
                && pending.attempt.is_none()
                && !pending.change.attempted
                && change.local.is_none()
            {
                self.db.execute("DELETE FROM edits WHERE id=?", [&id])?;
                return Ok(());
            }
            pending.upgrade_attempt()?;
            ensure!(
                pending.change.base.is_some() || change.local.is_some(),
                "Wait for playlist creation to finish or discard the draft"
            );
            pending.change.local = change.local;
            pending
        } else {
            Outbox::new(change)
        };
        pending.ops.extend(ops);
        self.save_outbox(&id, &pending)
    }
    pub fn save_outbox(&self, id: &str, pending: &Outbox) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO edits VALUES (?,?)",
            params![id, serde_json::to_string(pending)?],
        )?;
        Ok(())
    }

    pub fn finish_edit(
        &mut self,
        id: &str,
        remote: Option<&Playlist>,
        next: Option<&Outbox>,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM edits WHERE id=?", [id])?;
        tx.execute("DELETE FROM playlists WHERE id=?", [id])?;
        if let Some(p) = remote {
            tx.execute(
                "INSERT OR REPLACE INTO playlists VALUES (?,?)",
                params![p.id, serde_json::to_string(p)?],
            )?;
        }
        if let Some(p) = next {
            tx.execute(
                "INSERT INTO edits VALUES (?,?)",
                params![p.change.id(), serde_json::to_string(p)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn review_edit(&mut self, expected: &Change, copy: bool) -> Result<()> {
        let old = self
            .outbox(expected.id())?
            .context("Playlist already resolved")?;
        ensure!(
            old.change == *expected,
            "Playlist changed. Review the latest edit"
        );
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM edits WHERE id=?", [expected.id()])?;
        if copy {
            let mut draft = old.change.local.context("Cannot copy a deletion")?;
            draft.id = format!("local-{:032x}", rand::random::<u128>());
            draft.name.push_str(" (copy)");
            draft.public = false;
            draft.readonly = false;
            draft.owner.clear();
            let copy = Outbox::new(Change {
                base: None,
                local: Some(draft),
                attempted: false,
            });
            tx.execute(
                "INSERT INTO edits VALUES (?,?)",
                params![copy.change.id(), serde_json::to_string(&copy)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Credentials;

    fn playlist(ids: &str) -> Playlist {
        Playlist {
            id: "p".into(),
            name: "Mix".into(),
            songs: ids.chars().map(|c| c.to_string()).collect(),
            ..Default::default()
        }
    }

    fn edit(base: Option<Playlist>, local: Option<Playlist>) -> Change {
        Change {
            base,
            local,
            attempted: false,
        }
    }

    fn listing(matches: &[Playlist]) -> Remote {
        Remote {
            known_ids: matches.iter().map(|p| p.id.clone()).collect(),
            matches: matches.to_vec(),
        }
    }

    #[test]
    fn undo_cancels_only_unsent_removal_and_preserves_a_pending_creation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Library::open(dir.path(), None)?;
        let before = playlist("ababc");
        let after = playlist("bb");
        let rows = vec![0, 2, 4];
        for create in [false, true] {
            if create {
                db.enqueue_edit(edit(None, Some(before.clone())), None)?;
            }
            db.enqueue_edit(
                edit(Some(before.clone()), Some(after.clone())),
                Some(Operation::Remove(rows.clone())),
            )?;
            db.restore_tracks(&after, RemovedTracks::new(&before, &rows))?;
            let pending = db.outbox("p")?;
            assert_eq!(pending.is_some(), create);
            if let Some(p) = pending {
                assert!(p.ops.is_empty());
                assert_eq!(p.change, edit(None, Some(before.clone())));
            }
        }
        Ok(())
    }

    #[test]
    fn undo_after_write_restores_exact_occurrences_and_protects_other_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Library::open(dir.path(), None)?;
        let before = playlist("abbacb");
        let after = playlist("bac");
        let removed = || RemovedTracks::new(&before, &[0, 1, 5]);
        let mut locked = after.clone();
        locked.readonly = true;
        assert!(db.restore_tracks(&locked, removed()).is_err());
        assert!(db.restore_tracks(&playlist("cab"), removed()).is_err());
        assert!(db.outbox("p")?.is_none());
        let mut pending = Outbox::new(edit(Some(before.clone()), Some(after.clone())));
        assert!(matches!(
            pending.plan(listing(std::slice::from_ref(&before)))?,
            Plan::Write(_)
        ));
        pending.confirmed(None)?;
        db.save_outbox("p", &pending)?;
        db.restore_tracks(&after, removed())?;
        let mut pending = db.outbox("p")?.unwrap();
        assert_eq!(pending.ops.len(), 2);
        assert_eq!(
            replay(&after.songs, &after.songs, &pending.ops)?,
            before.songs
        );
        let Plan::Write(write) = pending.plan(listing(std::slice::from_ref(&after)))? else {
            panic!("undo must send an inverse edit")
        };
        assert_eq!(write, edit(Some(after), Some(before)));
        Ok(())
    }

    #[test]
    fn local_edits_match_journal_replay_for_all_gaps_and_duplicate_positions() -> Result<()> {
        for ids in ["", "a", "aaaa", "abbcde", "abababa"] {
            let p = playlist(ids);
            let len = p.songs.len();
            let check = |op: Operation, placement| -> Result<()> {
                let expected = replay(&p.songs, &p.songs, std::slice::from_ref(&op))?;
                let result = op.apply_local(&p)?;
                if expected == p.songs {
                    assert!(result.is_none());
                } else {
                    let edit = result.unwrap();
                    assert_eq!(edit.change.base.as_ref(), Some(&p));
                    assert_eq!(edit.change.local.unwrap().songs, expected);
                    assert_eq!(edit.placement, placement);
                }
                Ok(())
            };
            for gap in 0..=len {
                check(
                    Operation::Insert(gap, vec!["a".into(), "x".into()]),
                    Some(gap..gap + 2),
                )?;
            }
            for mask in 0..1 << len {
                let rows: Vec<_> = (0..len).filter(|i| (mask >> i) & 1 == 1).collect();
                check(Operation::Remove(rows.clone()), None)?;
                for gap in 0..=len {
                    let at = (0..gap).filter(|i| !rows.contains(i)).count();
                    check(
                        Operation::Move(rows.clone(), gap),
                        Some(at..at + rows.len()),
                    )?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn local_edits_require_valid_sorted_positions_and_a_writable_playlist() {
        let mut p = playlist("abc");
        for bad in [
            Operation::Insert(4, vec!["a".into()]),
            Operation::Move(vec![0], 4),
            Operation::Move(vec![2, 1], 0),
            Operation::Remove(vec![1, 1]),
            Operation::Remove(vec![3]),
        ] {
            assert!(bad.apply_local(&p).is_err());
        }
        p.readonly = true;
        assert!(Operation::Remove(vec![0]).apply_local(&p).is_err());
    }

    #[test]
    fn replays_occurrences_around_remote_additions_and_deletions() -> Result<()> {
        let ops = [
            Operation::Move(vec![2], 0),
            Operation::Insert(2, vec!["x".into()]),
            Operation::Remove(vec![1]),
        ];
        let base = playlist("abac");
        assert_eq!(
            replay(&base.songs, &base.songs, &ops)?,
            ["a", "x", "b", "c"]
        );
        // Only one 'a' survived, so the move of the second occurrence is a no-op.
        assert_eq!(
            replay(&base.songs, &playlist("zabc").songs, &ops)?,
            ["z", "x", "b", "c"]
        );
        // The deleted anchor 'b' means the insertion goes at the end.
        assert_eq!(
            replay(&base.songs, &playlist("zac").songs, &ops)?,
            ["z", "c", "x"]
        );
        Ok(())
    }

    #[test]
    fn confirmed_description_requires_readback_even_after_restart() -> Result<()> {
        let base = playlist("ab");
        let mut local = base.clone();
        local.comment = "my description".into();
        let mut draft = Outbox::new(edit(Some(base.clone()), Some(local.clone())));
        assert!(matches!(
            draft.plan(listing(std::slice::from_ref(&base)))?,
            Plan::Write(_)
        ));
        draft.confirmed(None)?;
        let mut resumed: Outbox = serde_json::from_str(&serde_json::to_string(&draft)?)?;
        assert!(resumed.plan(listing(&[base])).is_err());
        assert_eq!(resumed.change.local.as_ref(), Some(&local));
        assert!(matches!(
            resumed.plan(listing(&[local]))?,
            Plan::Complete(Some(_))
        ));
        Ok(())
    }

    #[test]
    fn delayed_description_is_verified_with_one_more_read() -> Result<()> {
        use serde_json::json;
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let client = Client::new(Credentials::new(
            &format!("http://{}", server.server_addr()),
            "fixture",
            "fixture",
        )?)?;
        let base = playlist("");
        let mut local = base.clone();
        local.comment = "note".into();
        let mut draft = Outbox::new(edit(Some(base.clone()), Some(local)));
        draft.plan(listing(&[base]))?;
        draft.confirmed(None)?;
        let task = std::thread::spawn(move || -> Result<()> {
            for (method, mut body) in [
                (
                    "getPlaylists",
                    json!({"playlists":{"playlist":[{"id":"p"}]}}),
                ),
                (
                    "getPlaylist",
                    json!({"playlist":{"id":"p","name":"Mix","songCount":0}}),
                ),
                (
                    "getPlaylist",
                    json!({"playlist":{"id":"p","name":"Mix","songCount":0,"comment":"note"}}),
                ),
            ] {
                let request = server
                    .recv_timeout(std::time::Duration::from_secs(3))?
                    .context("missing read")?;
                assert!(request.url().starts_with(&format!("/rest/{method}.")));
                body["status"] = json!("ok");
                request.respond(tiny_http::Response::from_string(
                    json!({"subsonic-response":body}).to_string(),
                ))?;
            }
            Ok(())
        });
        let remote = client.inspect_playlist(&draft)?;
        task.join().unwrap()?;
        assert!(matches!(draft.plan(remote)?,Plan::Complete(Some(p)) if p.comment=="note"));
        Ok(())
    }

    #[test]
    fn differing_edits_to_the_same_field_require_review_but_identical_ones_converge() -> Result<()>
    {
        for name in [true, false] {
            let base = playlist("ab");
            let mut local = base.clone();
            let mut remote = base.clone();
            if name {
                local.name = "Mine".into();
                remote.name = "Theirs".into();
            } else {
                local.comment = "Mine".into();
                remote.comment = "Theirs".into();
            }
            let mut draft = Outbox::new(edit(Some(base), Some(local.clone())));
            assert!(draft.plan(listing(&[remote])).is_err());
            assert!(draft.attempt.is_none());
            assert!(matches!(
                draft.plan(listing(&[local]))?,
                Plan::Complete(Some(_))
            ));
        }
        Ok(())
    }

    #[test]
    fn merges_local_details_with_remote_rename_and_added_songs() -> Result<()> {
        let mut local = playlist("aba");
        local.comment = "note".into();
        let mut remote = playlist("zab");
        remote.name = "Server rename".into();
        let mut draft = Outbox::new(edit(Some(playlist("ab")), Some(local)));
        draft.ops.push(Operation::Insert(2, vec!["a".into()]));
        let Plan::Write(write) = draft.plan(listing(&[remote]))? else {
            panic!()
        };
        let merged = write.local.unwrap();
        assert_eq!(merged.name, "Server rename");
        assert_eq!(merged.comment, "note");
        assert_eq!(merged.songs, ["z", "a", "b", "a"]);
        Ok(())
    }

    #[test]
    fn older_edits_get_a_single_reminder_deadline_without_reordering_the_queue() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Library::open(dir.path(), None)?;
        db.stage(&edit(Some(playlist("a")), Some(playlist("ab"))))?;
        let mut next = playlist("cd");
        next.id = "q".into();
        db.enqueue_edit(edit(None, Some(next)), None)?;
        let changes = db.pending()?;
        let known = db.outbox("q")?.unwrap().queued_at;
        drop(db);

        let opened = SystemTime::now();
        let db = Library::open(dir.path(), None)?;
        let assigned = db.outbox("p")?.unwrap().queued_at;
        assert!(assigned >= opened);
        drop(db);
        let db = Library::open(dir.path(), None)?;
        assert_eq!(db.pending()?, changes);
        assert_eq!(db.outbox("p")?.unwrap().queued_at, assigned);
        assert_eq!(db.outbox("q")?.unwrap().queued_at, known);
        Ok(())
    }

    #[test]
    fn newer_edits_survive_an_interrupted_write_refresh_and_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let base = playlist("ab");
        let first = playlist("aba");
        let second = playlist("ba");
        db.enqueue_edit(
            edit(Some(base.clone()), Some(first.clone())),
            Some(Operation::Insert(2, vec!["a".into()])),
        )?;
        let mut draft = db.outbox("p")?.unwrap();
        let queued_at = draft.queued_at;
        assert!(matches!(draft.plan(listing(&[base]))?, Plan::Write(_)));
        db.save_outbox("p", &draft)?;
        db.enqueue_edit(
            edit(Some(first.clone()), Some(second.clone())),
            Some(Operation::Remove(vec![0])),
        )?;
        db.replace_playlists(std::slice::from_ref(&first))?;
        drop(db);

        let mut db = Library::open(dir.path(), None)?;
        assert_eq!(db.playlists()?, std::slice::from_ref(&second));
        let mut draft = db.outbox("p")?.unwrap();
        assert_eq!(draft.queued_at, queued_at);
        let Plan::Write(write) = draft.plan(listing(std::slice::from_ref(&first)))? else {
            panic!()
        };
        assert_eq!(write, edit(Some(first), Some(second.clone())));
        draft.confirmed(None)?;
        assert!(
            matches!(draft.plan(listing(std::slice::from_ref(&second)))?, Plan::Complete(Some(p)) if p==second)
        );
        db.finish_edit("p", Some(&second), None)?;
        assert!(db.pending()?.is_empty());
        Ok(())
    }

    #[test]
    fn ambiguous_creation_and_duplicate_claims_require_review() -> Result<()> {
        let mut draft = Outbox::new(edit(None, Some(playlist("aa"))));
        let Plan::Write(_) = draft.plan(listing(&[]))? else {
            panic!()
        };
        assert!(draft.plan(listing(&[])).is_err());
        let mut other = draft.clone();
        other.change.local.as_mut().unwrap().id = "other".into();
        let mut created = playlist("aa");
        created.id = "new".into();
        assert!(draft.conflicts_with_creation(&other, &created));
        let dir = tempfile::tempdir()?;
        let db = Library::open(dir.path(), None)?;
        db.save_outbox(draft.change.id(), &draft)?;
        assert!(!db.contested_creation(&draft, &created)?);
        db.save_outbox(other.change.id(), &other)?;
        assert!(db.contested_creation(&draft, &created)?);
        assert!(
            draft
                .plan(listing(&[created.clone(), created.clone()]))
                .is_err()
        );
        assert!(matches!(draft.plan(listing(&[created]))?, Plan::Complete(Some(p)) if p.id=="new"));
        Ok(())
    }

    #[test]
    fn definite_refusal_allows_correction_and_an_unknown_outcome_does_not() -> Result<()> {
        let mut draft = Outbox::new(edit(None, Some(playlist("a"))));
        draft.plan(listing(&[]))?;
        assert!(!draft.refused(&anyhow::anyhow!("timeout")));
        assert!(draft.plan(listing(&[])).is_err());
        assert!(draft.refused(&Refusal("Invalid playlist name".into()).into()));
        draft.change.local.as_mut().unwrap().name = "New name".into();
        assert!(matches!(draft.plan(listing(&[]))?, Plan::Write(_)));
        Ok(())
    }

    #[test]
    fn paused_conflict_keeps_server_version_and_makes_private_copy() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let mut local = playlist("aba");
        local.public = true;
        let change = edit(Some(playlist("ab")), Some(local));
        let mut draft = Outbox::new(change.clone());
        draft.plan(listing(&[playlist("ab")]))?;
        let remote = playlist("abc");
        let error = draft
            .plan(listing(std::slice::from_ref(&remote)))
            .err()
            .unwrap();
        draft.issue = Some(error.to_string());
        db.finish_edit("p", Some(&remote), Some(&draft))?;
        drop(db);
        let mut db = Library::open(dir.path(), None)?;
        assert!(db.outbox("p")?.unwrap().issue.is_some());
        assert!(db.review_edit(&change, true).is_err());
        db.review_edit(&draft.change, true)?;
        let pending = db.pending()?;
        let copy = pending[0].local.as_ref().unwrap();
        assert_ne!(copy.id, "p");
        assert!(!copy.public);
        assert_eq!(copy.songs, ["a", "b", "a"]);
        assert!(db.playlists()?.contains(&remote));
        Ok(())
    }

    #[test]
    fn refuse_deleting_an_unconfirmed_create_or_losing_edits_on_account_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        db.login(&Credentials::new("http://127.0.0.1:1", "first", "fixture")?)?;
        let p = playlist("a");
        let change = edit(None, Some(p.clone()));
        let mut draft = Outbox::new(change.clone());
        draft.plan(listing(&[]))?;
        db.save_outbox("p", &draft)?;
        assert!(db.enqueue_edit(edit(Some(p), None), None).is_err());
        assert!(db.logout().is_err());
        assert!(db.logout_reviewed(&[change]).is_err());
        assert!(
            db.login(&Credentials::new(
                "http://127.0.0.1:1",
                "second",
                "fixture"
            )?)
            .is_err()
        );
        assert_eq!(db.credentials()?.unwrap().username, "first");
        db.logout_reviewed(&[draft.change])?;
        assert!(db.credentials()?.is_none());
        assert!(db.pending()?.is_empty());
        Ok(())
    }

    #[test]
    fn reject_server_deleted_changed_or_readonly_targets() -> Result<()> {
        let base = playlist("a");
        let mut draft = Outbox::new(edit(Some(base.clone()), Some(playlist("ab"))));
        assert!(draft.plan(listing(&[])).is_err());
        let mut readonly = base.clone();
        readonly.readonly = true;
        assert!(draft.plan(listing(&[readonly])).is_err());
        let mut deletion = Outbox::new(edit(Some(base), None));
        assert!(deletion.plan(listing(&[playlist("ab")])).is_err());
        assert!(matches!(deletion.plan(listing(&[]))?, Plan::Complete(None)));
        Ok(())
    }
}
