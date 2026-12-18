The nightly channel now runs the native Rust and Rune application. This update replaces the Electron app.

**Sync playlist changes before quitting Electron.** The first native launch imports the saved login and fetches your library and playlists from the server. It leaves the old database in place. Local edits, queue, playback position and preferences stay in the old profile. If you already tried the Rust preview, the nightly uses that native profile.

Install mpv 0.38 or newer for playback. The Mac ZIP is for Apple silicon, signed with the project's existing certificate without Apple notarization. Windows x64 uses the Setup installer. Linux x64 offers AppImage and Debian packages.

Rust checks for signed nightly updates at launch. Updates install on quit or from **Updates**. Debian packages require approval in the system installer.
