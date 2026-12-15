//! Local-first music library. Only the API worker talks to Subsonic.
mod api;
mod catalog;
pub mod engine;
pub mod player;
mod profile;
mod queue;
mod songs;

pub use api::{Change, Client, Credentials, Playlist, Snapshot};
pub use catalog::{Hit, Kind, Record};
pub use queue::{Occurrence, Queue};
pub use songs::{FromSong, SongField, SongOrder, SongPage};

pub struct Library {
    db: rusqlite::Connection,
    search_keys: Option<Vec<catalog::SearchKey>>,
}
