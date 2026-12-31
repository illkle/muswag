## muswag 0.6.0

This is the first stable release of the native Rust and Rune desktop app.

**Sync your playlist edits before quitting Electron.** On first launch, muswag imports your saved login and fetches your library and playlists from the server. Your old database stays on disk. Unsynced edits, your queue, playback position and preferences stay in the Electron profile. If you've already used the native preview or nightly, muswag opens that profile.

### What's new

- Search songs, albums, artists and playlists as you type. Search handles typos, accents and Russian keyboard layout mistakes.
- Play a track next, reorder the queue and undo removals from the queue or a playlist.
- Keep listening offline with cached audio. Playlist changes sync when you reconnect.
- Check download progress and install signed updates from Settings → General.

### Installation

Install **mpv 0.38 or newer** for playback. On macOS, run `brew install mpv`. You can also choose an existing mpv executable in Settings → Playback.

- **macOS on Apple silicon** — open the DMG and drag muswag to Applications. The app uses the same signing certificate as 0.5.2 and is not notarized by Apple. Users on 0.5.1 need to install manually.
- **Windows x64** — run the Setup installer. It has no Authenticode signature.
- **Linux x64** — choose the AppImage or Debian package. Debian updates require confirmation in the system installer.

[Setup and shortcuts](https://github.com/illkle/muswag/blob/v0.6.0/docs/guide.md) · [Full changelog](https://github.com/illkle/muswag/compare/v0.5.2...v0.6.0)
