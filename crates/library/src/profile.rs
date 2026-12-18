use crate::{Credentials, Library};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{fs, path::Path};

const SCHEMA: &str = include_str!("schema.sql");
impl Library {
    /// An empty credentials table after sign out must never resurrect the old session.
    pub fn open(dir: &Path, legacy: Option<&Path>) -> Result<Self> {
        if !dir.try_exists()? {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.recursive(true).create(dir)?;
        }
        let mut db = Connection::open(dir.join("muswag.db"))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;",
        )?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version <= 3, "This library requires a newer Muswag");
        if version == 0 {
            tx.execute_batch(SCHEMA)?;
            if let Some(path) = legacy
                && path.try_exists()?
            {
                let old = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .context("Cannot open the previous login")?;
                if old.table_exists(None, "credentials")?
                    && old
                        .prepare("SELECT * FROM credentials")?
                        .column_names()
                        .any(|n| n == "token")
                    && let Some(auth) = read_auth(&old)?
                {
                    save_auth(&tx, &auth)?;
                }
            }
        }
        if version < 2 {
            tx.execute_batch(include_str!("indexes.sql"))?;
            tx.pragma_update(None, "user_version", 2)?;
        }
        if version < 3 {
            tx.execute_batch("CREATE INDEX IF NOT EXISTS credit_song_lookup ON credits(song);")?;
            tx.pragma_update(None, "user_version", 3)?;
        }
        tx.commit()?;
        Ok(Self {
            db,
            search_keys: Default::default(),
        })
    }
    pub fn credentials(&self) -> Result<Option<Credentials>> {
        read_auth(&self.db)
    }

    pub fn login(&mut self, auth: &Credentials) -> Result<()> {
        let tx = self.db.transaction()?;
        if read_auth(&tx)?.is_some_and(|a| a.url != auth.url || a.username != auth.username) {
            ensure!(
                crate::catalog::pending(&tx)?.is_empty(),
                "Resolve pending playlist edits before changing accounts"
            );
            clear(&tx)?;
            self.search_keys = Default::default();
        }
        save_auth(&tx, auth)?;
        tx.commit()?;
        Ok(())
    }
    pub fn logout(&mut self) -> Result<()> {
        self.logout_reviewed(&[])
    }
    pub fn logout_reviewed(&mut self, expected: &[crate::Change]) -> Result<()> {
        let tx = self.db.transaction()?;
        ensure!(
            crate::catalog::pending(&tx)? == expected,
            "Review the latest playlist edits before signing out"
        );
        clear(&tx)?;
        tx.execute("DELETE FROM credentials", [])?;
        self.search_keys = Default::default();
        tx.commit()?;
        Ok(())
    }
    pub fn load<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let value: Option<String> = self
            .db
            .query_row("SELECT value FROM state WHERE key=?", [key], |r| r.get(0))
            .optional()?;
        Ok(value
            .map(|v| serde_json::from_str(&v))
            .transpose()?
            .unwrap_or_default())
    }
    pub fn save(&self, key: &str, value: &impl serde::Serialize) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO state VALUES (?,?)",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
}
fn clear(db: &Connection) -> Result<()> {
    crate::catalog::clear_catalog(db)?;
    db.execute_batch("DELETE FROM playlists; DELETE FROM state; DELETE FROM edits;")?;
    Ok(())
}
fn read_auth(db: &Connection) -> Result<Option<Credentials>> {
    Ok(db
        .query_row(
            "SELECT url,username,salt,token FROM credentials WHERE id=1 AND token<>'' AND salt<>''",
            [],
            |row| {
                Ok(Credentials {
                    url: row.get(0)?,
                    username: row.get(1)?,
                    salt: row.get(2)?,
                    token: row.get(3)?,
                })
            },
        )
        .optional()?)
}
fn save_auth(db: &Connection, a: &Credentials) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO credentials VALUES(1,?,?,?,?)",
        params![a.url, a.username, a.salt, a.token],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_one_upgrade_preserves_the_catalog_and_pending_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("muswag.db");
        let db = Connection::open(&path)?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(
            "PRAGMA user_version=1;
            INSERT INTO songs VALUES('s','{}','album','artist',1,1,'t','a','b');
            INSERT INTO edits VALUES('pending','{}');",
        )?;
        drop(db);
        let old = dir.path().join("legacy.db");
        let legacy = Connection::open(&old)?;
        legacy.execute_batch(
            "CREATE TABLE credentials(id,url,username,salt,token);
            INSERT INTO credentials VALUES(1,'https://example.test','me','salt','token');",
        )?;
        let db = Library::open(dir.path(), Some(&old))?;
        assert!(db.credentials()?.is_none());
        assert_eq!(
            db.db
                .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))?,
            3
        );
        assert!(
            db.db
                .prepare("SELECT 1 FROM edits WHERE id='pending'")?
                .exists([])?
        );
        assert!(
            db.db
                .prepare("SELECT 1 FROM songs INDEXED BY song_artist_lookup WHERE artist='artist'")?
                .exists([])?
        );
        db.db
            .prepare("SELECT song FROM credits INDEXED BY credit_song_lookup WHERE song='s'")?;
        drop(db);
        Library::open(dir.path(), None)?;
        Ok(())
    }
    #[test]
    fn imports_only_signed_login_once_even_after_logout() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("old.db");
        let old = Connection::open(&path)?;
        old.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE credentials(id,url,username,salt,token);
        INSERT INTO credentials VALUES(1,'https://example.test','me','salt','token');
        CREATE TABLE songs(id); INSERT INTO songs VALUES(42); CREATE TABLE playlist_operations(id); INSERT INTO playlist_operations VALUES(1);")?;
        let open = || Library::open(dir.path(), Some(&path));
        let mut db = open()?;
        assert_eq!(db.credentials()?.unwrap().username, "me");
        assert!(!db.db.prepare("SELECT 1 FROM songs")?.exists([])?);
        assert!(!db.db.table_exists(None, "playlist_operations")?);
        db.logout()?;
        drop(db);
        assert!(open()?.credentials()?.is_none());
        assert_eq!(read_auth(&old)?.unwrap().token, "token");
        Ok(())
    }
}
