//! Session-local undo. Serialize it with the original edit, even when the
//! database writer is busy or the user presses Ctrl+Z before the next frame.
use super::*;

pub(super) enum Removal {
    Playlist {
        id: String,
        tracks: playlists::RemovedTracks,
    },
    Queue(QueueRemoval),
}

impl State {
    pub(super) fn remember_removal(&mut self, removal: Removal) {
        let (count, target) = match &removal {
            Removal::Playlist { tracks, id } => (
                tracks.count(),
                self.playlists
                    .iter()
                    .find(|p| p.id == *id)
                    .map_or("playlist", |p| p.name.as_str()),
            ),
            Removal::Queue(undo) => (undo.count(), "queue"),
        };
        let noun = if count == 1 { "song" } else { "songs" };
        self.emit(Event::RemovalFeedback(
            format!("Removed {count} {noun} from {target}"),
            true,
        ));
        // Bound history independently of library size and session duration.
        if self.removals.len() == 10 {
            self.removals.remove(0);
        }
        self.removals.push(removal);
    }

    pub(super) fn rename_removals(&mut self, old: &str, new: &str) {
        for entry in &mut self.removals {
            if let Removal::Playlist { id, .. } = entry
                && id == old
            {
                *id = new.to_owned();
            }
        }
    }

    pub(super) fn undo_removal(&mut self) -> Result<()> {
        ensure!(!self.writes.logout, "Wait for sign out to finish");
        let Some(entry) = self.removals.pop() else {
            return Ok(());
        };
        match entry {
            Removal::Playlist { id, tracks } => {
                let current = self
                    .playlists
                    .iter()
                    .find(|p| p.id == id)
                    .context("This playlist is no longer available")?;
                self.db.restore_tracks(current, tracks)?;
                self.playlists()?;
            }
            Removal::Queue(undo) => {
                self.queue.restore_removed(undo)?;
                self.queue_changed()?;
            }
        }
        self.emit(Event::RemovalFeedback(
            "Restored removed songs".into(),
            false,
        ));
        Ok(())
    }
}
