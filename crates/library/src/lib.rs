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
pub use catalog::{AlbumOrder, Discography, Hit, Kind, PlaylistLayout, Record};
pub use profile::SessionLock;
pub use queue::{
    Occurrence, Queue, QueueGap, QueueRemoval, QueueRows, QueueTail, SourceRef, SourceWindow,
};
pub use search::{SearchLimit, SearchResults, search_limit};
pub use songs::{FromSong, SongField, SongOrder, SongPage};
pub use sync::CatalogProgress;

/// Shared between the command connection and its background readers. A
/// response received after shutdown must never write to a reopened profile.
#[derive(Default)]
pub struct Publication {
    closed: bool,
}

impl Publication {
    pub fn close(&mut self) {
        self.closed = true;
    }
}

pub struct Library {
    db: rusqlite::Connection,
    publication: std::sync::Arc<std::sync::Mutex<Publication>>,
    search_keys: search::Cache,
}
