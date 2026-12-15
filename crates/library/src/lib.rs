//! SQLite library queries shared by the desktop UI and playback.
mod profile;
mod songs;
pub use profile::{FirstLaunch, ProfileError};
use rusqlite::{Connection, OpenFlags, Result};
pub use songs::{Credit, FromSong, Song, SongField, SongOrder, SongPage};
use std::path::Path;

pub struct Library(Connection);

impl Library {
    /// Read an existing library without creating, resetting or migrating it.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map(Self)
    }
}
