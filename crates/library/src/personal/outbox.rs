//! Durable favorite edits and listen submissions. A lost scrobble reply must
//! remain distinguishable from a request that never reached the server.
use super::refresh::advance_version;
use super::*;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct Edit {
    pub revision: i64,
    pub kind: Media,
    pub id: String,
    pub wanted: bool,
}
#[derive(Debug)]
pub struct Listen {
    pub seq: i64,
    pub song: String,
    pub started: i64,
}

impl Client {
    pub fn set_star(&self, kind: Media, id: &str, wanted: bool) -> Result<()> {
        let key = match kind {
            Media::Song => "id",
            Media::Album => "albumId",
            Media::Artist => "artistId",
        };
        self.json(if wanted { "star" } else { "unstar" }, &[(key, id)])?;
        Ok(())
    }
    pub fn scrobble(&self, listen: &Listen) -> Result<()> {
        self.json(
            "scrobble",
            &[
                ("id", &listen.song),
                ("submission", "true"),
                ("time", &listen.started.to_string()),
            ],
        )
        .map_err(|error| {
            if matches!(
                error.downcast_ref::<ureq::Error>(),
                Some(ureq::Error::StatusCode(401 | 403))
            ) {
                ListenRefused::Access.into()
            } else {
                error
            }
        })?;
        Ok(())
    }
}
#[derive(Debug)]
pub enum ListenRefused {
    Access,
    Rejected,
}
impl std::fmt::Display for ListenRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Access => "Listen sync paused. Check your login and scrobbling permissions.",
            Self::Rejected => "The server rejected a listen. Review it in Library sync.",
        })
    }
}
impl std::error::Error for ListenRefused {}

#[derive(Debug)]
pub struct StarRefused;
impl std::fmt::Display for StarRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The server rejected the favorite change")
    }
}
impl std::error::Error for StarRefused {}

pub fn not_sent(error: &anyhow::Error) -> bool {
    match error.downcast_ref::<ureq::Error>() {
        Some(
            ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::ConnectProxyFailed(_)
            | ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve),
        ) => true,
        Some(ureq::Error::Io(e)) => matches!(
            e.kind(),
            std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::NetworkUnreachable
                | std::io::ErrorKind::HostUnreachable
        ),
        _ => false,
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    pub edits: i64,
    pub oldest_edit: Option<SystemTime>,
    pub listens: i64,
    pub issues: Vec<Issue>,
    last_edit: i64,
    last_listen: i64,
}
impl Pending {
    pub fn is_empty(&self) -> bool {
        self.edits == 0 && self.listens == 0
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub revision: i64,
    pub listen: bool,
    pub retryable: bool,
    pub title: String,
}

pub(super) const PENDING_LISTENS: &str = "SELECT count(*),coalesce(max(seq),0) FROM listens
     WHERE delivery='pending' OR delivery='uncertain' OR delivery='rejected'";

pub(crate) fn pending(db: &rusqlite::Connection, sending: Option<i64>) -> Result<Pending> {
    let (edits, last_edit, oldest) = db.query_row(
        "SELECT count(*),coalesce(max(revision),0),unixepoch(min(changed),'subsec')
         FROM favorite_edits",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<f64>>(2)?)),
    )?;
    let (listens, last_listen) =
        db.query_row(PENDING_LISTENS, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut issues = Vec::new();
    if edits > 0 {
        let mut rejected = db.prepare(
            "SELECT e.revision, coalesce(
                json_extract(s.data,'$.title'), json_extract(a.data,'$.title'),
                json_extract(r.data,'$.title'), json_extract(d.data,'$.title'), e.id)
             FROM favorite_edits e JOIN star_failures f USING(revision)
             LEFT JOIN songs s ON e.kind='song' AND s.id=e.id
             LEFT JOIN albums a ON e.kind='album' AND a.id=e.id
             LEFT JOIN artists r ON e.kind='artist' AND r.id=e.id
             LEFT JOIN favorite_info d ON d.kind=e.kind AND d.id=e.id
             WHERE f.refused ORDER BY e.revision LIMIT 50",
        )?;
        let mut rows = rejected.query([])?;
        while let Some(row) = rows.next()? {
            issues.push(Issue {
                revision: row.get(0)?,
                listen: false,
                retryable: true,
                title: row.get(1)?,
            });
        }
    }
    let mut uncertain = db.prepare(
        "SELECT l.seq,coalesce(json_extract(s.data,'$.title'),json_extract(d.data,'$.title'),l.song),
             datetime(l.started/1000,'unixepoch','localtime'),l.delivery='rejected'
         FROM listens l LEFT JOIN songs s ON s.id=l.song
         LEFT JOIN favorite_info d ON d.kind='song' AND d.id=l.song
         WHERE (l.delivery='uncertain' OR l.delivery='rejected') AND l.seq IS NOT ?
         ORDER BY l.seq LIMIT 50",
    )?;
    for row in uncertain.query_map([sending], |r| {
        Ok(Issue {
            revision: r.get(0)?,
            listen: true,
            retryable: r.get(3)?,
            title: format!("{} · {}", r.get::<_, String>(1)?, r.get::<_, String>(2)?),
        })
    })? {
        issues.push(row?);
    }
    Ok(Pending {
        edits,
        oldest_edit: oldest
            .and_then(|secs| Duration::try_from_secs_f64(secs).ok())
            .map(|age| UNIX_EPOCH + age),
        listens,
        issues,
        last_edit,
        last_listen,
    })
}

impl Library {
    pub fn want_star(&self, kind: Media, id: &str, wanted: bool) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO favorite_edits(kind,id,wanted,changed)
             VALUES(?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            params![kind.key(), id, wanted],
        )?;
        Ok(())
    }
    pub fn reconcile_stars(&self) -> Result<usize> {
        Ok(self.db.execute(
            "DELETE FROM favorite_edits WHERE wanted=EXISTS
             (SELECT 1 FROM favorites f WHERE f.kind=favorite_edits.kind AND f.id=favorite_edits.id)",
            [],
        )?)
    }
    pub fn personal_pending(&self, sending: Option<i64>) -> Result<Pending> {
        pending(&self.db, sending)
    }
    pub fn fail_star(&self, revision: i64, refused: bool) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO star_failures
             SELECT revision,? FROM favorite_edits WHERE revision=?",
            params![refused, revision],
        )?;
        Ok(())
    }
    pub fn retry_transient(&self) -> Result<()> {
        self.db
            .execute("DELETE FROM star_failures WHERE NOT refused", [])?;
        Ok(())
    }
    pub fn resolve_issue(&self, issue: &Issue, retry: bool) -> Result<()> {
        if issue.listen {
            ensure!(
                !retry || issue.retryable,
                "Cannot resend an unconfirmed listen"
            );
            self.db.execute(
                "UPDATE listens SET delivery=? WHERE delivery=? AND seq=?",
                params![
                    if retry { "pending" } else { "local" },
                    if issue.retryable {
                        "rejected"
                    } else {
                        "uncertain"
                    },
                    issue.revision
                ],
            )?;
        } else if retry {
            self.db.execute(
                "DELETE FROM star_failures WHERE revision=?",
                [issue.revision],
            )?;
        } else {
            self.db.execute(
                "DELETE FROM favorite_edits WHERE revision=?
                 AND revision IN (SELECT revision FROM star_failures)",
                [issue.revision],
            )?;
        }
        Ok(())
    }
    pub fn overlay_edits(&self, changes: &mut [(Media, String, bool)]) -> Result<()> {
        let mut stmt = self
            .db
            .prepare("SELECT kind,id,wanted FROM favorite_edits")?;
        let mut rows = stmt.query([])?;
        let mut edits: HashMap<Media, HashMap<String, bool>> = HashMap::new();
        while let Some(r) = rows.next()? {
            edits
                .entry(Media::parse(r.get_ref(0)?.as_str()?)?)
                .or_default()
                .insert(r.get(1)?, r.get(2)?);
        }
        if !edits.is_empty() {
            for (kind, id, wanted) in changes {
                if let Some(value) = edits.get(kind).and_then(|map| map.get(id)) {
                    *wanted = *value;
                }
            }
        }
        Ok(())
    }
    pub fn next_star(&self) -> Result<Option<Edit>> {
        let mut stmt = self.db.prepare(
            "SELECT revision,kind,id,wanted FROM favorite_edits
             WHERE revision NOT IN (SELECT revision FROM star_failures)
             ORDER BY revision LIMIT 1",
        )?;
        let mut rows = stmt.query([])?;
        Ok(if let Some(r) = rows.next()? {
            Some(Edit {
                revision: r.get(0)?,
                kind: Media::parse(r.get_ref(1)?.as_str()?)?,
                id: r.get(2)?,
                wanted: r.get(3)?,
            })
        } else {
            None
        })
    }
    /// Returns true if removing the fallback record made a track unavailable.
    pub fn confirm_star(&mut self, edit: &Edit) -> Result<bool> {
        let tx = self.db.transaction()?;
        if edit.wanted {
            tx.execute(
                "INSERT INTO favorites VALUES(?,?,coalesce(
                    (SELECT changed FROM favorite_edits WHERE revision=?),strftime('%Y-%m-%dT%H:%M:%fZ','now')))
                 ON CONFLICT(kind,id) DO UPDATE SET starred=excluded.starred",
                params![edit.kind.key(), edit.id,edit.revision],
            )?;
        } else {
            tx.execute(
                "DELETE FROM favorites WHERE kind=? AND id=?",
                params![edit.kind.key(), edit.id],
            )?;
        }
        tx.execute(
            "DELETE FROM favorite_edits WHERE revision=?",
            [edit.revision],
        )?;
        let removed = !edit.wanted
            && edit.kind != Media::Album
            && tx.execute(
                "DELETE FROM favorite_info WHERE kind=?1 AND id=?2 AND NOT EXISTS
                (SELECT 1 FROM favorite_edits WHERE kind=?1 AND id=?2)
                AND (?1<>'song' OR EXISTS (SELECT 1 FROM songs WHERE id=?2)
                     OR NOT EXISTS (SELECT 1 FROM referenced_tracks WHERE id=?2))",
                params![edit.kind.key(), edit.id],
            )? > 0;
        let unavailable = removed
            && edit.kind == Media::Song
            && !tx
                .prepare("SELECT 1 FROM songs WHERE id=?")?
                .exists([&edit.id])?;
        let revision = advance_version(&tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO favorite_changes VALUES(?,?,?)",
            params![edit.kind.key(), edit.id, revision],
        )?;
        tx.commit()?;
        Ok(unavailable)
    }
}

impl Library {
    pub fn log_listen(&mut self, id: &str, started: i64, seconds: f64) -> Result<Counts> {
        self.record_listen(id, started, seconds, None)
    }
    pub fn record_listen(
        &mut self,
        id: &str,
        started: i64,
        seconds: f64,
        clock: Option<&str>,
    ) -> Result<Counts> {
        let mut counts = Counts::default();
        let track = self.tracks([id])?.pop().unwrap_or_default();
        let album = track.album_id;
        let mut recent: Vec<Record> = self.load("recent")?;
        let record = self.album_info(&album)?.or_else(|| {
            (!album.is_empty() && !track.album.is_empty()).then(|| Record {
                id: album.clone(),
                title: track.album,
                artist: track.artist,
                artist_id: track.artist_id,
                cover: track.cover,
                ..Default::default()
            })
        });
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO listens(song,album,started,seconds,delivery) VALUES(?,?,?,?,'pending')",
            params![id, album, started, seconds],
        )?;
        for (kind, key) in [(Media::Song, id), (Media::Album, &album)] {
            if !key.is_empty() {
                let n = tx.query_row(
                    "INSERT INTO play_stats(kind,id,plays) VALUES(?,?,1)
                    ON CONFLICT(kind,id) DO UPDATE SET plays=coalesce(plays,0)+1 RETURNING plays",
                    params![kind.key(), key],
                    |r| r.get(0),
                )?;
                counts.entry(kind).or_default().insert(key.to_owned(), n);
            }
        }
        if let Some(record) = record {
            recent.retain(|a| a.id != album);
            recent.insert(0, record);
            recent.truncate(20);
            tx.execute(
                "INSERT OR REPLACE INTO state VALUES('recent',?)",
                [serde_json::to_string(&recent)?],
            )?;
        }
        if let Some(clock) = clock {
            tx.execute(
                "INSERT OR REPLACE INTO state VALUES('listen_clock',?)",
                [clock],
            )?;
        }
        tx.commit()?;
        Ok(counts)
    }
    pub fn claim_listen(&mut self) -> Result<Option<Listen>> {
        // Mark before dispatch. A crash or lost response must not automatically
        // submit the same listen twice to servers without idempotency keys.
        Ok(self
            .db
            .query_row(
                "UPDATE listens SET delivery='uncertain'
             WHERE seq=(SELECT seq FROM listens WHERE delivery='pending' ORDER BY seq LIMIT 1)
             RETURNING seq,song,started",
                [],
                |row| {
                    Ok(Listen {
                        seq: row.get(0)?,
                        song: row.get(1)?,
                        started: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }
    pub fn reject_listen(&self, seq: i64) -> Result<()> {
        self.db
            .execute("UPDATE listens SET delivery='rejected' WHERE seq=?", [seq])?;
        Ok(())
    }
    pub fn finish_listen(&self, seq: i64, confirmed: bool) -> Result<()> {
        self.db.execute(
            "UPDATE listens SET delivery=? WHERE seq=?",
            params![if confirmed { "confirmed" } else { "pending" }, seq],
        )?;
        Ok(())
    }
}
