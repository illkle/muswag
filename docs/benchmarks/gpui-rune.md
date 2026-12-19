# GPUI and Rune on macOS

[Raw samples](gpui-rune.csv) from GPUI on master (`4780b19`) and Rune (`9ddc022` plus the search, album, sidebar and queue fixes in this change). Both ran locally on an Apple M1 with 16 GB of RAM in release mode. The executable instrumentation was temporary.

## Medians

| Metric | GPUI · 10k | Rune · 10k | GPUI · 100k | Rune · 100k |
|:---|---:|---:|---:|---:|
| Launch to Songs (ms) | 198.77 | 123.14 | 199.34 | 178.84 |
| Launch to Albums (ms) | 189.37 | 126.51 | 197.02 | 173.68 |
| Idle after launch (MiB) | 42.0 | 43.0 | 53.0 | 55.0 |
| After browsing and search (MiB) | 56.0 | 80.0 | 69.0 | 95.0 |
| Album grid (ms) | 1.54 | 1.89 | 2.06 | 2.0 |
| Album detail (ms) | 2.45 | 1.32 | 2.65 | 1.23 |
| Back to grid (ms) | 0.65 | 0.33 | 0.48 | 0.32 |
| Artist (40 tracks) (ms) | 4.38 | 4.74 | 3.71 | 4.83 |
| Playlist (100 tracks) (ms) | 5.99 | 2.77 | 5.59 | 2.59 |
| Playlist (5,000 tracks) (ms) | 6.26 | 7.36 | 6.47 | 7.75 |
| Return to Songs (ms) | 0.53 | 0.31 | 0.47 | 0.3 |

## Protocol and limits

- Each pair used the same offline SQLite profile with 10,000 or 100,000 synthetic songs, ten tracks per album and four albums per artist. Both windows measured 1180 × 760. Covers were cached on disk, OS caches were enabled and audio was off. The order of the apps alternated between trials.
- Launch measures five fresh processes per catalog and starting view, from immediately before process creation to the first populated view. A separate launch pass used no inspector or simulated input. The first run of each executable can include macOS verification.
- Navigation starts in Songs in another five processes per catalog. Each visits Albums, the first album, Back, Artists, the 100-track and 5,000-track playlists, then Songs. There is a 100 ms pause between actions. The table shows round 1. Rounds 2 and 3 include cached views. The driver searches for `sun 00001` after round 1 and dismisses the results before continuing.
- Each navigation timestamp starts at the action handler. Timing stops after GPUI builds the library pane or Rune builds the window view, with loading complete and row zero available. These CPU measurements include waiting for data. They exclude input delivery, layout of virtual rows, remaining artwork and display presentation. They cannot establish which app paints a frame sooner.
- macOS can suspend rendering for background windows. The GPUI driver invokes the action and draws after commands and worker updates. Rune uses the stdin inspector and sends a pointer move after 1 ms without a timing event to drive a frame. Small differences include scheduling and driver overhead.
- Memory is the sum of macOS `footprint` for the process and descendants, sampled 650 ms after Songs loads and 650 ms after the first search result, in three navigation processes per catalog. This includes the automation code. Only Rune needs the inspector for these runs.
- The [earlier Rune trials](rune.md) waited 40 ms between driver wakeups. This delayed transitions that needed another frame, especially the large playlist. Use this paired run for navigation comparisons. The earlier Electron data also has a different timing endpoint.
