//! Windows' media panel sends playlist commands directly to mpv, bypassing
//! its key bindings. Publish the real queue's current item from muswag instead.
use super::*;
use rune::{
    MediaAction, MediaCommand, MediaPlayback, MediaSession, MediaSessionConfig, NowPlaying,
};
use std::cell::Cell;

pub(super) struct Session {
    inner: MediaSession,
    last: Cell<Option<MediaPlayback>>,
}

impl Session {
    pub fn open(tx: &Sender<Request>) -> Option<Self> {
        let inner =
            MediaSession::open(MediaSessionConfig::new("com.muswag.desktop", "muswag")).ok()?;
        let tx = tx.downgrade();
        inner.set_waker(Arc::new(move || {
            if let Some(tx) = tx.upgrade() {
                let _ = tx.try_send(Request::MediaCommands);
            }
        }));
        inner.set_actions(&[
            MediaAction::Play,
            MediaAction::Pause,
            MediaAction::TogglePlayPause,
            MediaAction::Stop,
            MediaAction::NextTrack,
            MediaAction::PreviousTrack,
            MediaAction::SeekTo,
        ]);
        Some(Self {
            inner,
            last: Cell::new(None),
        })
    }

    pub fn publish(&self, state: &State, event: &Event) {
        match event {
            Event::Transport(t) => {
                let Some(item) = t.now.as_ref().filter(|_| state.player.is_some()) else {
                    self.inner.clear();
                    self.last.set(None);
                    return;
                };
                self.inner.set_now_playing(Some(
                    NowPlaying::new()
                        .track_id(item.key.to_string())
                        .title(&item.title)
                        .artist(&item.artist)
                        .album(&item.album)
                        .duration(item.seconds),
                ));
            }
            Event::Position(..) | Event::Player(Update::Pause(_) | Update::Buffering(_)) => (),
            _ => return,
        }
        let status = if !state.playing {
            MediaPlayback::paused(state.position)
        } else if state.buffering {
            MediaPlayback::buffering(state.position)
        } else {
            MediaPlayback::playing(state.position, 1.)
        };
        // The system clock extrapolates between anchors. Don't send every
        // visualizer tick across the WinRT boundary.
        if matches!(event, Event::Position(..))
            && self.last.get().is_some_and(|last| {
                last.state == status.state && (last.position - status.position).abs() < 1.
            })
        {
            return;
        }
        self.last.set(Some(status));
        self.inner.set_playback(status);
    }
}

impl State {
    pub(super) fn media_commands(&mut self) -> Result<()> {
        let Some(session) = self.media.as_ref() else {
            return Ok(());
        };
        for command in session.inner.drain_commands() {
            let control = match command {
                MediaCommand::Play => Control::SetPlaying(true),
                MediaCommand::Pause | MediaCommand::Stop => Control::SetPlaying(false),
                MediaCommand::TogglePlayPause => Control::Toggle,
                MediaCommand::NextTrack => Control::Next,
                MediaCommand::PreviousTrack => Control::Previous,
                MediaCommand::SeekTo(at) => {
                    let Some(current) = &self.queue.current else {
                        continue;
                    };
                    Control::Seek(current.key, at)
                }
                _ => continue,
            };
            self.handle(Request::Control(control))?;
        }
        Ok(())
    }
}
