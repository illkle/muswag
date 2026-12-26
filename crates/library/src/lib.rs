//! Local-first music library. Only the API worker talks to Subsonic.
mod api;
pub mod audio;
mod catalog;
pub mod engine;
pub mod personal;
pub mod player;
pub mod playlists;
mod profile;
mod queue;
mod search;
mod songs;
mod sync;

pub use api::{Change, Client, Credentials, Playlist, ServerFeatures, Snapshot};
pub use catalog::{AlbumOrder, Hit, Kind, PlaylistLayout, Record};
pub use queue::{Occurrence, Queue, QueueGap, SourceRef, SourceWindow};
pub use search::{SearchLimit, search_limit};
pub use songs::{FromSong, SongField, SongOrder, SongPage};

pub struct Library {
    db: rusqlite::Connection,
    search_keys: search::Cache,
}
