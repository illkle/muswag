# Rune desktop measurements

[Raw timings and process footprints](rune.csv) for the Rune desktop before and after the Electron visual review. The earlier build is `ee0b270`. The revised build is the UI in this change. Both ran locally on an Apple M1 with 16 GB of RAM using stable Rust, release optimization and Rune's inspector enabled for automation.

The [paired GPUI and Rune run](gpui-rune.md) reduces the automation wakeup interval from 40 ms to 1 ms. The times below include that earlier delay when a background window needed another frame, especially when opening the large playlist.

## Medians

Launch and navigation each have five trials. Navigation below uses round 1 of each process, including any hits for previously visited pages. Memory has three trials per scenario. The first pair of data columns and the last pair each compare the same catalog across revisions.

| Metric | Before · 10k | Revised · 10k | Before · 100k | Revised · 100k |
|:---|---:|---:|---:|---:|
| Launch to Songs (ms) | 125.20 | 132.71 | 132.09 | 129.65 |
| Launch to Albums (ms) | 161.07 | 157.57 | 146.34 | 139.42 |
| Idle after launch (MiB) | 46.00 | 48.00 | 58.00 | 59.00 |
| After browsing and search (MiB) | 78.00 | 77.00 | 94.00 | 94.00 |
| Album grid (ms) | 1.65 | 2.17 | 1.83 | 1.96 |
| Album detail (ms) | 2.02 | 3.32 | 1.48 | 2.43 |
| Back to grid (ms) | 0.32 | 0.34 | 0.34 | 0.44 |
| Artist (40 tracks) (ms) | 5.06 | 5.34 | 4.79 | 8.01 |
| Playlist (100 tracks) (ms) | 3.10 | 3.14 | 1.54 | 3.64 |
| Playlist (5000 tracks) (ms) | 46.61 | 48.54 | 48.00 | 48.89 |
| Return to Songs (ms) | 0.41 | 0.35 | 0.28 | 0.39 |

## Protocol

- Each test profile contained an offline synthetic SQLite library of 10 or 100 thousand songs, ten songs per album, four albums per artist, and playlists of 100 and 5,000 tracks. The 96 and 400 pixel PNG covers were cached on disk. Both revisions reused these profiles. No initial sync or audio playback was included.
- For each catalog and trial, launch a separate 1180 × 760 process for Albums and Songs. Measure from just before process creation to the end of building the first populated Rune view with a loaded first row. Include the first run in the median, even when macOS spends longer opening the new executable. The OS caches were left enabled.
- Starting from Songs, open Albums, the first album, Back, Artists, the short playlist, the long playlist, then Songs. Use the Rune stdin inspector to tap the controls. Repeat three times within the process, with a pause of at least 90 ms between actions. After round 1, search for `sun 00001`, wait for the first result and dismiss search. Rounds 2 and 3 include warm page caches.
- In temporary instrumented builds, record timestamps on entry to the action handler and at the end of view construction when the model has a nonzero count, loading is complete and the first item is available. These are CPU-side timings. They exclude virtual row layout, waiting for artwork, GPU presentation and input delivery. Sub-millisecond results do not imply sub-millisecond screen updates.
- For the first three Songs launches, sample macOS `footprint` for the process and descendants 650 ms after a song row appears, and again 650 ms after the search result appears. Values use the precision reported by the tool. Timing results include ordinary system load and some concurrent compilation. Small differences should be rechecked before attributing them to a particular change.

The [older Electron and GPUI runs](README.md) used different builds, data and timing boundaries. They provide historical context only.
