//! First launch creates a separate native profile. Only a complete profile gets its final name.
use crate::Library;
use rusqlite::{Connection, MAIN_DB, OpenFlags};
use std::{fs, io, path::Path};
use thiserror::Error;

const VERSION: i32 = 1;
const DATABASE: &str = "library.db";
const SETTINGS: [&str; 3] = [
    "player-settings.json",
    "sync-settings.json",
    "update-settings.json",
];

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("Could not access the library files: {0}")]
    Files(#[from] io::Error),
    #[error("Could not prepare SQLite library: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Unrecognized library version. The original data was left in place.")]
    Unsupported,
    #[error("The library failed its SQLite consistency check.")]
    Inconsistent,
}

type Result<T> = std::result::Result<T, ProfileError>;

/// The desktop must distinguish a new user from an inaccessible existing profile.
/// A missing database at an explicit import path is an error.
pub enum FirstLaunch<'a> {
    New,
    Import {
        database: &'a Path,
        settings_dir: &'a Path,
    },
}

impl Library {
    /// `directory` is a dedicated native subdirectory, never Electron's user data root.
    /// Once published, even a damaged profile must not trigger another import.
    pub fn open_profile(directory: &Path, first: FirstLaunch<'_>) -> Result<Self> {
        if !directory.try_exists()? {
            initialize(directory, first)?;
        }
        let db = Connection::open_with_flags(
            directory.join(DATABASE),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != VERSION {
            return Err(ProfileError::Unsupported);
        }
        db.pragma_update(None, "foreign_keys", true)?;
        Ok(Self(db))
    }

    /// The future sync worker must reconcile these before issuing any remote writes.
    pub fn has_pending_playlists(&self) -> rusqlite::Result<bool> {
        self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlist_operations) OR EXISTS(SELECT 1 FROM playlist_attempts)",
            [], |row| row.get(0),
        )
    }
}

fn initialize(directory: &Path, first: FirstLaunch<'_>) -> Result<()> {
    let parent = directory.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".muswag-")
        .tempdir_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700))?;
    }
    let path = staging.path().join(DATABASE);
    let imported = matches!(first, FirstLaunch::Import { .. });
    if let FirstLaunch::Import {
        database,
        settings_dir,
    } = first
    {
        // Copy committed WAL pages as well as the main file. Never migrate the source.
        let source = Library::open_read_only(database)?;
        source
            .0
            .backup(MAIN_DB, &path, rusqlite::backup::NO_PROGRESS)?;
        for name in SETTINGS {
            let from = settings_dir.join(name);
            if from.try_exists()? {
                fs::copy(from, staging.path().join(name))?;
            }
        }
    }

    let mut db = Connection::open(&path)?;
    let applied = if imported { legacy_version(&db)? } else { 0 };
    let tx = db.transaction()?;
    if imported {
        remove_mirror(&tx)?;
    }
    for (_, sql) in &LEGACY[applied..] {
        tx.execute_batch(sql)?;
    }
    // quick_check alone accepts a database with missing tables. Don't publish one
    // that lost local edits or playback state, even with a complete migration log.
    for table in [
        "albums",
        "artists",
        "credentials",
        "playlists",
        "playlist_operations",
        "playlist_attempts",
        "queue_items",
        "queue_resume",
        "queue_state",
        "songs",
        "sync_state",
    ] {
        if !tx.table_exists(None, table)? {
            return Err(ProfileError::Inconsistent);
        }
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    let ok: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if ok != "ok" || db.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(ProfileError::Inconsistent);
    }
    db.close().map_err(|(_, err)| err)?;
    // Same filesystem. A concurrent initializer cannot replace a nonempty directory.
    fs::rename(staging.path(), directory)?;
    Ok(())
}

// Older Electron releases installed change capture triggers. As in database.ts,
// remove these on the copy before any migration can rename a column they use.
fn remove_mirror(db: &Connection) -> rusqlite::Result<()> {
    let names = db.prepare(
        "SELECT name FROM sqlite_master WHERE type='trigger' AND instr(name,'__mirror_changes__')=1"
    )?.query_map([], |row| row.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for name in names {
        db.execute(
            &format!("DROP TRIGGER main.\"{}\"", name.replace('"', "\"\"")),
            [],
        )?;
    }
    db.execute_batch(
        "DROP TABLE IF EXISTS __mirror_changes; DROP TABLE IF EXISTS __mirror_changes_meta;",
    )
}

fn legacy_version(db: &Connection) -> Result<usize> {
    let mut statement = db.prepare("SELECT name FROM __drizzle_migrations ORDER BY id")?;
    let mut applied = 0;
    for row in statement.query_map([], |row| row.get::<_, String>(0))? {
        let name = row?;
        if LEGACY.get(applied).map(|(expected, _)| *expected) != Some(name.as_str()) {
            return Err(ProfileError::Unsupported);
        }
        applied += 1;
    }
    if applied == 0 {
        return Err(ProfileError::Unsupported);
    }
    Ok(applied)
}

// Freeze the Electron baseline. Later Rust versions migrate the native SQLite user_version.
macro_rules! legacy {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!(
                "../../../packages/backend/drizzle/",
                $name,
                "/migration.sql"
            )),
        )
    };
}
const LEGACY: &[(&str, &str)] = &[
    legacy!("20261009124633_init"),
    legacy!("20261009161929_credentials_token"),
    legacy!("20261018102559_library_sync_rework"),
    legacy!("20261019204034_songs_order_keys"),
    legacy!("20261019215208_albums_orders"),
    legacy!("20261026085202_albums_artist_sort"),
    legacy!("20261211215615_playlist_outbox"),
    legacy!("20261212100009_queue_order"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn legacy_db(path: &Path, count: usize) -> Connection {
        let db = Connection::open(path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            CREATE TABLE __drizzle_migrations(id INTEGER PRIMARY KEY, name TEXT);",
        )
        .unwrap();
        for (name, sql) in &LEGACY[..count] {
            db.execute_batch(sql).unwrap();
            db.execute("INSERT INTO __drizzle_migrations(name) VALUES (?)", [name])
                .unwrap();
        }
        db
    }

    #[test]
    fn imports_once_including_wal_and_unsent_operations() {
        let root = tempdir().unwrap();
        let database = root.path().join("electron.db");
        let target = root.path().join("native");
        let source = legacy_db(&database, LEGACY.len());
        source
            .execute_batch(
                "INSERT INTO credentials VALUES (1,'https://example.test','test','salt','token');
            INSERT INTO queue_resume VALUES (1, 23.5);
            INSERT INTO queue_items VALUES ('occurrence','manual',22,'{}');
            INSERT INTO playlists VALUES ('p',NULL,NULL,'{}',1);
            INSERT INTO playlist_operations VALUES (1,'p',1,'{}');
            INSERT INTO playlist_attempts VALUES ('p',1,'{}',0,'review');",
            )
            .unwrap();
        fs::write(root.path().join(SETTINGS[0]), r#"{"volumePercent":42}"#).unwrap();
        let open = || {
            Library::open_profile(
                &target,
                FirstLaunch::Import {
                    database: &database,
                    settings_dir: root.path(),
                },
            )
            .unwrap()
        };
        let native = open();
        assert!(native.has_pending_playlists().unwrap());
        for table in [
            "credentials",
            "queue_items",
            "queue_resume",
            "playlists",
            "playlist_operations",
            "playlist_attempts",
        ] {
            let count: i64 = native
                .0
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 1, "{table}");
        }
        assert_eq!(
            fs::read(target.join(SETTINGS[0])).unwrap(),
            fs::read(root.path().join(SETTINGS[0])).unwrap()
        );
        native
            .0
            .execute("UPDATE queue_resume SET positionSeconds=70", [])
            .unwrap();
        drop(native);
        let resume = |db: &Connection| {
            db.query_row("SELECT positionSeconds FROM queue_resume", [], |row| {
                row.get::<_, f64>(0)
            })
            .unwrap()
        };
        assert_eq!(resume(&source), 23.5);
        drop(source);
        fs::remove_file(&database).unwrap();
        assert_eq!(resume(&open().0), 70.);
    }

    #[test]
    fn old_pending_edits_are_migrated_for_review_only_on_the_copy() {
        let root = tempdir().unwrap();
        let database = root.path().join("old.db");
        let source = legacy_db(&database, 6);
        source
            .execute_batch(
                "CREATE TABLE __mirror_changes(id TEXT);
             CREATE TRIGGER __mirror_changes__playlists AFTER INSERT ON playlists
             BEGIN INSERT INTO __mirror_changes VALUES(new.id); END;",
            )
            .unwrap();
        source
            .execute("INSERT INTO playlists VALUES ('p',NULL,NULL,'{}',1)", [])
            .unwrap();
        let native = Library::open_profile(
            &root.path().join("native"),
            FirstLaunch::Import {
                database: &database,
                settings_dir: root.path(),
            },
        )
        .unwrap();
        assert!(native.has_pending_playlists().unwrap());
        assert!(source.table_exists(None, "__mirror_changes").unwrap());
        assert!(!native.0.table_exists(None, "__mirror_changes").unwrap());
        native
            .0
            .execute(
                "INSERT INTO playlists VALUES ('other',NULL,NULL,'{}',1)",
                [],
            )
            .unwrap();
        assert!(!source.table_exists(None, "playlist_attempts").unwrap());
    }

    #[test]
    fn missing_or_newer_input_never_publishes_a_profile() {
        let root = tempdir().unwrap();
        let database = root.path().join("unknown.db");
        let target = root.path().join("native");
        let open = || {
            Library::open_profile(
                &target,
                FirstLaunch::Import {
                    database: &database,
                    settings_dir: root.path(),
                },
            )
        };
        assert!(open().is_err());
        assert!(!database.exists());
        let source = legacy_db(&database, LEGACY.len());
        source
            .execute(
                "INSERT INTO __drizzle_migrations(name) VALUES ('future')",
                [],
            )
            .unwrap();
        assert!(matches!(open(), Err(ProfileError::Unsupported)));
        assert!(!target.exists());
        source
            .execute("DELETE FROM __drizzle_migrations WHERE name='future'", [])
            .unwrap();
        assert!(open().is_ok());
    }

    #[test]
    fn missing_journal_stops_import_even_with_complete_migration_history() {
        let root = tempdir().unwrap();
        let database = root.path().join("broken.db");
        let source = legacy_db(&database, LEGACY.len());
        source
            .execute("DROP TABLE playlist_operations", [])
            .unwrap();
        let target = root.path().join("native");
        let result = Library::open_profile(
            &target,
            FirstLaunch::Import {
                database: &database,
                settings_dir: root.path(),
            },
        );
        assert!(matches!(result, Err(ProfileError::Inconsistent)));
        assert!(!target.exists());
    }

    #[test]
    fn a_missing_native_database_does_not_restart_the_import() {
        let root = tempdir().unwrap();
        let target = root.path().join("native");
        let db = Library::open_profile(&target, FirstLaunch::New).unwrap();
        assert!(!db.has_pending_playlists().unwrap());
        drop(db);
        fs::remove_file(target.join(DATABASE)).unwrap();
        assert!(Library::open_profile(&target, FirstLaunch::New).is_err());
        assert!(!target.join(DATABASE).exists());
    }
}
