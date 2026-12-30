//! Publish personal reads and their cache timestamps atomically. Bulk
//! favorites are staged on a separate connection before taking a write lock.
use super::*;
use rusqlite::Connection;

// Do not roll back a local listen when an earlier read finishes late.
// Fields omitted by a server leave the previous values intact.
const UPSERT_STATS: &str = "INSERT INTO play_stats VALUES(?,?,?,?)
    ON CONFLICT(kind,id) DO UPDATE SET
    plays=coalesce(excluded.plays,plays),played=coalesce(excluded.played,played)
    WHERE (plays IS NULL OR excluded.plays IS NULL OR excluded.plays>=plays
        OR (?5 AND NOT EXISTS (SELECT 1 FROM listens WHERE (delivery='pending' OR delivery='rejected')
            AND ((?1='song' AND song=?2) OR (?1='album' AND album=?2)))))
    AND ((excluded.plays IS NOT NULL AND plays IS NOT excluded.plays)
      OR (excluded.played IS NOT NULL AND played IS NOT excluded.played))";
#[derive(Default)]
pub(crate) struct Pruned {
    pub any: bool,
    tracks: bool,
}

// Evaluate the set of playlist and queue references once per batch, and
// only when an uncatalogued track would otherwise lose its last metadata.
pub(crate) fn prune_info(db: &Connection) -> Result<Pruned> {
    let mut prune = db.prepare(
        "DELETE FROM favorite_info AS f
        WHERE NOT EXISTS (SELECT 1 FROM favorites WHERE kind=f.kind AND id=f.id)
        AND NOT EXISTS (SELECT 1 FROM favorite_edits WHERE kind=f.kind AND id=f.id)
        AND (f.kind<>'song' OR EXISTS (SELECT 1 FROM songs WHERE id=f.id)
             OR f.id NOT IN (SELECT id FROM referenced_tracks WHERE id IS NOT NULL))
        AND (f.kind<>'album' OR f.id NOT IN (
           SELECT json_extract(j.value,'$.id') FROM state s,json_each(s.value) j
           WHERE s.key IN ('recent','frequent') AND json_extract(j.value,'$.id') IS NOT NULL
           UNION ALL SELECT json_extract(j.value,'$.id') FROM artist_pages p,json_each(p.extras) j
           WHERE json_extract(j.value,'$.id') IS NOT NULL))
        RETURNING kind='song' AND NOT EXISTS (SELECT 1 FROM songs WHERE id=favorite_info.id)",
    )?;
    let mut removed = Pruned::default();
    let mut rows = prune.query([])?;
    while let Some(row) = rows.next()? {
        removed.any = true;
        removed.tracks |= row.get::<_, bool>(0)?;
    }
    Ok(removed)
}

// Keep only releases that need a temporary card. Existing album metadata
// comes from the catalog and its track list, not the shorter artist response.
fn update_artist(
    db: &Connection,
    id: &str,
    albums: &[Record],
    started: i64,
) -> Result<Option<bool>> {
    if db
        .prepare(
            "SELECT 1 FROM album_updates WHERE id='' AND requested_at>?1
         UNION ALL SELECT 1 FROM artist_pages WHERE id=?2 AND requested_at>?1",
        )?
        .exists(params![started, id])?
    {
        return Ok(None);
    }
    let mut missing = Vec::new();
    let mut known = db.prepare("SELECT 1 FROM albums WHERE id=?")?;
    for album in albums {
        if !known.exists([&album.id])? {
            missing.push(album);
        }
    }
    let extras = serde_json::to_string(&missing)?;
    let previous: Option<String> = db
        .query_row("SELECT extras FROM artist_pages WHERE id=?", [id], |r| {
            r.get(0)
        })
        .optional()?;
    db.execute(
        "INSERT OR REPLACE INTO artist_pages VALUES(?,?,?)",
        params![id, started, extras],
    )?;
    Ok(Some(previous.as_deref().unwrap_or("[]") != extras))
}

pub(crate) fn catalog_counts(
    db: &Connection,
    catalog: &Snapshot,
    protected: &HashSet<String>,
    protected_songs: &HashSet<String>,
) -> Result<()> {
    let mut stats = db.prepare(UPSERT_STATS)?;
    for (kind, records) in [
        ("song", &catalog.songs),
        ("album", &catalog.albums),
        ("artist", &catalog.artists),
    ] {
        for r in records {
            if (kind == "album" && protected.contains(&r.id))
                || (kind == "song"
                    && (protected.contains(&r.album_id) || protected_songs.contains(&r.id)))
            {
                continue;
            }
            if r.plays.is_some_and(|p| p > 0) || r.played.as_ref().is_some_and(|d| !d.is_empty()) {
                stats.execute(params![kind, r.id, r.plays, r.played, false])?;
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Applied {
    pub fallback_tracks_changed: bool,
    pub catalog_changed: bool,
    pub moved_from: Vec<String>,
    pub counts: Counts,
    pub changed: Vec<(Media, String, bool)>,
    pub superseded: bool,
    pub outdated: bool,
    pub version: i64,
}

fn version(db: &Connection) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT value FROM state WHERE key='favorite_version'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or_default())
}
// A full list replaces the baseline. Between lists, only changes to the
// same IDs can invalidate an overlapping album or artist response.
pub(super) fn advance_version(db: &Connection) -> Result<i64> {
    let next = version(db)?
        .checked_add(1)
        .context("Favorite revision overflow")?;
    db.execute(
        "INSERT OR REPLACE INTO state VALUES('favorite_version',?)",
        [next.to_string()],
    )?;
    Ok(next)
}
fn reset_changes(db: &Connection, revision: i64) -> Result<()> {
    db.execute("DELETE FROM favorite_changes", [])?;
    db.execute(
        "INSERT OR REPLACE INTO state VALUES('favorite_baseline',?)",
        [revision.to_string()],
    )?;
    Ok(())
}
fn conflicts(
    db: &Connection,
    data: &Update,
    full: bool,
    expected: i64,
    current: i64,
) -> Result<bool> {
    if expected == current {
        return Ok(false);
    }
    // A logout clears the revision. A different account or full refresh
    // replaces the baseline, so an earlier response must never be published.
    if current == 0
        || expected > current
        || db
            .prepare(
                "SELECT 1 FROM state WHERE key='favorite_baseline' AND CAST(value AS INTEGER)>?",
            )?
            .exists([expected])?
    {
        return Ok(true);
    }
    if full {
        // An album opened during a large getStarred2 request usually agrees
        // with that response. Retry only when an overlapping heart differs.
        return Ok(db
            .prepare(
                "SELECT 1 FROM favorite_changes c
             LEFT JOIN favorites f USING(kind,id)
             LEFT JOIN incoming_stars i USING(kind,id)
             WHERE c.revision>? AND i.starred IS NOT f.starred",
            )?
            .exists([expected])?);
    }
    let mut changed = db.prepare(
        "SELECT 1 FROM favorite_changes c LEFT JOIN favorites f USING(kind,id)
         WHERE c.kind=? AND c.id=? AND c.revision>? AND f.starred IS NOT ?",
    )?;
    for (kind, item) in &data.items {
        if changed.exists(params![kind.key(), item.id, expected, item.starred])? {
            return Ok(true);
        }
    }
    Ok(false)
}

// A response that confirms the current state also supersedes older, conflicting
// responses. This revision is independent of changes to the visible row order.
fn remember_read(db: &Connection, full: bool, data: &Update) -> Result<i64> {
    let revision = advance_version(db)?;
    if full {
        reset_changes(db, revision)?;
    } else {
        let mut record = db.prepare("INSERT OR REPLACE INTO favorite_changes VALUES(?,?,?)")?;
        for (kind, item) in &data.items {
            record.execute(params![kind.key(), item.id, revision])?;
        }
    }
    Ok(revision)
}

impl Library {
    pub fn favorite_version(&self) -> Result<i64> {
        version(&self.db)
    }
    pub fn begin_personal_session(&self) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        // Never reuse an earlier account's version after logout.
        let revision = rand::random::<u64>() as i64 >> 1;
        tx.execute(
            "INSERT OR REPLACE INTO state VALUES('favorite_version',?)",
            [revision.to_string()],
        )?;
        reset_changes(&tx, revision)?;
        tx.commit()?;
        Ok(())
    }

    pub fn fresh(&self, r: &Resource, minutes: i64, now: i64) -> Result<bool> {
        if minutes == 0 {
            return Ok(false);
        }
        let last: Option<i64> = self
            .db
            .query_row(
                "SELECT updated_at FROM refresh_times WHERE resource=?",
                [r.key()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(last.is_some_and(|t| now >= t && now - t < minutes.saturating_mul(60)))
    }

    /// The server may not yet know about listens queued while offline.
    pub fn include_pending_albums(&self, data: &mut Update, sending: Option<i64>) -> Result<()> {
        let mut albums = Vec::new();
        let mut recent = self.load::<Vec<Record>>("recent")?;
        let mut stmt = self.db.prepare(
            "SELECT album FROM listens WHERE album<>'' AND
            (delivery='pending' OR seq=?) GROUP BY album ORDER BY max(seq) DESC LIMIT 20",
        )?;
        for id in stmt.query_map([sending], |r| r.get::<_, String>(0))? {
            let id = id?;
            if let Some(album) = self.album_info(&id)? {
                albums.push(album);
            } else if let Some(i) = recent.iter().position(|a| a.id == id) {
                albums.push(recent.swap_remove(i));
            }
        }
        if !albums.is_empty() {
            data.albums
                .retain(|a| !albums.iter().any(|local| local.id == a.id));
            albums.append(&mut data.albums);
            albums.truncate(20);
            data.albums = albums;
        }
        Ok(())
    }

    pub fn apply_personal(
        &mut self,
        r: &Resource,
        data: Update,
        received_at: i64,
    ) -> Result<Applied> {
        let mut result = Applied::default();
        let full = *r == Resource::Favorites;
        if full {
            stage_favorites(&mut self.db, &data)?;
        }
        let publication = full.then(|| self.publication.lock().unwrap_or_else(|e| e.into_inner()));
        ensure!(
            !publication.as_ref().is_some_and(|p| p.closed),
            "Library session closed"
        );
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let started = if data.requested_at == 0 {
            crate::sync::request_time()
        } else {
            data.requested_at
        };
        if let Resource::Artist(id) = r {
            let Some(changed) = update_artist(&tx, id, &data.albums, started)? else {
                result.outdated = true;
                return Ok(result);
            };
            result.catalog_changed = changed;
        }
        let mut retired = None;
        if let Resource::Album(id) = r
            && let Some(album) = data.albums.first()
        {
            ensure!(id == &album.id, "Unexpected album");
            retired = crate::search::cache_path(&tx)?;
            let Some(change) = crate::sync::replace_album(&tx, album, &data.songs, started)? else {
                result.outdated = true;
                return Ok(result);
            };
            result.catalog_changed = change.changed;
            result.moved_from = change.moved_from;
            if change.changed {
                crate::sync::invalidate_catalog(&tx)?;
            }
        }
        if full || matches!(r, Resource::Album(_) | Resource::Artist(_)) {
            if let Some(expected) = data.expected_version
                && conflicts(&tx, &data, full, expected, version(&tx)?)?
            {
                // Dropping the transaction also rolls back the detail metadata.
                return Ok(Applied {
                    superseded: true,
                    ..Default::default()
                });
            }
            result.version = remember_read(&tx, full, &data)?;
        }
        if full {
            apply_favorites(&tx, &mut result)?;
        } else {
            apply_page(&tx, r, data, &mut result)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO refresh_times VALUES(?,?)",
            params![r.key(), received_at],
        )?;
        let search_changed = result.catalog_changed
            && matches!(r, Resource::Album(_))
            && retired != crate::search::cache_path(&tx)?;
        tx.commit()?;
        drop(publication);
        if search_changed {
            self.search_keys = Default::default();
            crate::search::retire(retired);
        }
        Ok(result)
    }
}

fn stage_favorites(db: &mut Connection, data: &Update) -> Result<()> {
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS incoming_stars(
            kind TEXT,id TEXT,starred TEXT,data TEXT,plays INTEGER,played TEXT,
            PRIMARY KEY(kind,id)) WITHOUT ROWID;
         DELETE FROM incoming_stars;",
    )?;
    let stage = db.transaction()?;
    {
        let mut add = stage.prepare("INSERT OR REPLACE INTO incoming_stars VALUES(?,?,?,?,?,?)")?;
        for (i, (kind, a)) in data.items.iter().enumerate() {
            add.execute(params![
                kind.key(),
                a.id,
                a.starred.as_deref().unwrap_or_default(),
                data.metadata.get(i),
                a.plays,
                a.played
            ])?;
        }
    }
    stage.commit()?;
    Ok(())
}

fn apply_favorites(tx: &Connection, result: &mut Applied) -> Result<()> {
    // Include date-only changes because the timestamp determines row order.
    let mut changes = tx.prepare(
        "SELECT f.kind,f.id,0,0 FROM favorites f LEFT JOIN incoming_stars i USING(kind,id)
         WHERE i.id IS NULL
         UNION ALL
         SELECT i.kind,i.id,1,
             i.kind='song' AND i.data IS NOT NULL AND i.data IS NOT d.data
                 AND NOT EXISTS(SELECT 1 FROM songs WHERE id=i.id)
         FROM incoming_stars i LEFT JOIN favorites f USING(kind,id)
         LEFT JOIN favorite_info d USING(kind,id)
         WHERE i.starred IS NOT f.starred OR (i.data IS NOT NULL AND i.data IS NOT d.data)",
    )?;
    let mut rows = changes.query([])?;
    while let Some(row) = rows.next()? {
        let kind = Media::parse(row.get_ref(0)?.as_str()?)?;
        result.changed.push((kind, row.get(1)?, row.get(2)?));
        result.fallback_tracks_changed |= row.get::<_, bool>(3)?;
    }
    if !result.changed.is_empty() {
        tx.execute_batch(
            "DELETE FROM favorites WHERE NOT EXISTS(
                SELECT 1 FROM incoming_stars i WHERE i.kind=favorites.kind AND i.id=favorites.id);
             INSERT INTO favorites SELECT kind,id,starred FROM incoming_stars WHERE true
                ON CONFLICT(kind,id) DO UPDATE SET starred=excluded.starred WHERE starred<>excluded.starred;
             INSERT INTO favorite_info SELECT kind,id,data FROM incoming_stars WHERE data IS NOT NULL
                ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data WHERE data<>excluded.data;
             -- Renaming a fallback record can reorder a filter without changing a heart.
             UPDATE state SET value=value+1 WHERE key='favorite_rows_revision' AND changes()>0;",
        )?;
    }
    if result.changed.iter().any(|(_, _, wanted)| !*wanted) {
        result.fallback_tracks_changed |= prune_info(tx)?.tracks;
    }
    // Bulk refreshes may predate a local listen. Only detail reads
    // can lower counters. Do not send unchanged values to the UI.
    let mut stats = tx.prepare(
        "INSERT INTO play_stats(kind,id,plays,played)
         SELECT i.kind,i.id,i.plays,i.played FROM incoming_stars i
         LEFT JOIN play_stats p ON p.kind=i.kind AND p.id=i.id
         WHERE (i.plays IS NULL OR p.plays IS NULL OR i.plays>=p.plays)
           AND ((i.plays IS NOT NULL AND i.plays IS NOT p.plays)
             OR (i.played IS NOT NULL AND i.played IS NOT p.played))
         ON CONFLICT(kind,id) DO UPDATE SET plays=coalesce(excluded.plays,plays),
             played=coalesce(excluded.played,played)
         RETURNING kind,id,plays",
    )?;
    let mut rows = stats.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(plays) = row.get::<_, Option<i64>>(2)? {
            result
                .counts
                .entry(Media::parse(row.get_ref(0)?.as_str()?)?)
                .or_default()
                .insert(row.get(1)?, plays);
        }
    }
    Ok(())
}

fn apply_page(tx: &Connection, r: &Resource, data: Update, result: &mut Applied) -> Result<()> {
    let detail = matches!(r, Resource::Album(_) | Resource::Artist(_));
    // These album cards can be starred before the catalog knows their IDs.
    if matches!(
        r,
        Resource::Recent | Resource::Frequent | Resource::Artist(_)
    ) {
        let mut cache = tx.prepare(
            "INSERT INTO favorite_info SELECT 'album',?1,?2 WHERE NOT EXISTS(
                SELECT 1 FROM albums WHERE id=?1)
             ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data WHERE data<>excluded.data",
        )?;
        for album in &data.albums {
            cache.execute(params![album.id, serde_json::to_string(album)?])?;
        }
    }
    if matches!(r, Resource::Recent | Resource::Frequent) {
        tx.execute(
            "INSERT OR REPLACE INTO state VALUES(?,?)",
            params![r.key(), serde_json::to_string(&data.albums)?],
        )?;
    }
    let mut add = tx.prepare(
        "INSERT INTO favorites VALUES(?,?,?)
         ON CONFLICT(kind,id) DO UPDATE SET starred=excluded.starred WHERE starred<>excluded.starred",
    )?;
    let mut remove = tx.prepare("DELETE FROM favorites WHERE kind=? AND id=?")?;
    let mut stats = tx.prepare(UPSERT_STATS)?;
    let authoritative = !data.preserve_local_counts && detail;
    for (kind, a) in data.items {
        if detail {
            let changed = match &a.starred {
                Some(date) => add.execute(params![kind.key(), a.id, date])?,
                None => remove.execute(params![kind.key(), a.id])?,
            };
            if changed > 0 {
                result
                    .changed
                    .push((kind, a.id.clone(), a.starred.is_some()));
            }
        }
        if (a.plays.is_some() || a.played.is_some())
            && stats.execute(params![kind.key(), a.id, a.plays, a.played, authoritative])? > 0
            && let Some(n) = a.plays
        {
            result.counts.entry(kind).or_default().insert(a.id, n);
        }
    }
    Ok(())
}
