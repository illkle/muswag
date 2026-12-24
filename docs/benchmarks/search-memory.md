# Search in the Rune desktop on macOS

## Tantivy ranking changes

The [launch measurements](search-ranking.csv) and [individual query times](search-queries.csv) compare two development builds of Muswag with Tantivy 0.27.0. Both use a short-lived child process to build the catalog index. The earlier build (v2) applied transliteration and keyboard corrections to the entire query. The revised build (v3) handles each word independently, indexes initials, keeps numbers literal and ranks word prefixes ahead of substrings. It skips broader matching when the best 20 results are already known.

| Metric | Before (v2) | After (v3) |
|---|---:|---:|
| Median query (ms) | 22.3 | 18.3 |
| 95th percentile query (ms) | 48.2 | 51.3 |
| Peak footprint during first launch, including children (MiB) | 127.0 | 126.3 |
| App footprint after dismissing search (MiB) | 59.8 | 57.5 |
| Prepare a new index (ms) | 942.1 | 932.0 |
| Reopen an existing index (ms) | 2.1 | 1.9 |
| Index size (bytes) | 5,461,017 | 5,436,364 |

Common prefixes benefited most. For example, the median for `radi` fell from 19.3 to 0.7 ms. Some queries still need the broader search. The median for `gruppa krovi live` rose from 23.5 to 33.5 ms and the revised search found the recording that v2 missed. Small differences in memory and tail latency should be interpreted with care given the run-to-run variation.

- Both instrumented release builds ran on an Apple M1 with 16 GB of RAM (macOS 27.2.1, Rust 1.100.1). Each of four trials alternated which build ran first. Each build started with a fresh copy of the same offline database, then reopened the resulting profile in a new process. OS caches stayed enabled.
- The synthetic catalog had 100,000 tracks, 10,000 albums and 2,500 artists with many repeated words and a mix of English and Russian test cases. The app opened Songs with no playback, artwork, playlists or server sync.
- Each launch issued the same 32 queries through the desktop model. Timings cover the search worker's call through SQLite record loading, excluding UI scheduling and rendering. The percentiles above pool all 256 queries per build. The launch CSV also gives percentiles for each run separately.
- An external sampler read macOS `ri_phys_footprint` roughly every 10 ms. Startup peak sums the app and its immediate children at each sample through 1.5 seconds after the first song appeared. Steady-state samples cover the app alone, with a 500 ms window starting 1.45 seconds after search closed. The table reports median peaks for the four first launches and median closed footprint over all eight launches per build.
- Preparation covers the worker opening or building the index and can overlap window creation. Each preparation time is the median of four launches. The earlier prototype below used a different query set and measured only the main process.

## Earlier experiment with an in-process writer

[Per-launch samples](search-memory.csv) for Muswag at `7288574` and an experimental build with Tantivy 0.27.0. Both ran the full desktop in release mode on an Apple M1 with 16 GB of RAM (macOS 27.2.1, Rust 1.100.1). The benchmark used temporary copies of the workspace.

### Results

Median macOS footprint in MiB across four runs per case. Search preparation is in milliseconds.

| Build and launch | Startup peak | Idle in Songs | Results open | Search dismissed | Run peak | Prepare (ms) |
|---|---:|---:|---:|---:|---:|---:|
| Original, first launch | 58.4 | 56.4 | 61.0 | 60.9 | 63.4 | 127.0 |
| Tantivy, build | 86.3 | 84.2 | 83.2 | 83.1 | 86.3 | 390.2 |
| Original, relaunch | 56.5 | 54.4 | 58.9 | 58.9 | 61.4 | 130.0 |
| Tantivy, reopen | 50.0 | 49.0 | 49.2 | 49.2 | 50.3 | 0.65 |

After dismissing search, the build that created the index used 22.2 MiB more than the original in-memory search. On relaunch it used 9.7 MiB less. The disk index occupied about 4.8 MiB. The benefit depends on how often the catalog changes. These short runs do not establish how much memory the allocator would return over a longer session.

### Protocol

- Each trial ran both builds twice, alternating which build went first. Each pair started with a copy of the same offline SQLite database. The second launch reused that profile in a new process. The initial smoke tests are excluded. OS caches stayed enabled.
- The synthetic catalog held 100,000 songs, 10,000 albums and 2,500 artists. Titles and artist names contained one to four words drawn from a fixed vocabulary with frequent repeated terms. Both apps opened Songs in the default 1180 × 760 window. There was no playback, artwork, server sync or playlist content.
- The original search loaded its in-memory index on each launch. In the experiment the existing library-search thread built a disk index with one writer thread and a 20,000,000-byte budget. It committed the index, joined the writer, dropped the build handles and opened the files via mmap in the same process. The second launch opened the existing files. The experiment used the system allocator throughout.
- The prototype used text fields for album, song and artist names, artist credits, album metadata and year, plus a numeric fast field to locate SQLite rows. It required all query terms and allowed one edit per term. The catalog was immutable. Cache invalidation, live playlist changes, ranking parity and cross-platform behavior were outside this test.
- A temporary driver waited for the first song and entered 20 queries through the desktop model, waiting for each response. It kept the last results open for 1.1 seconds and then cleared the field. The queries included common words, combinations and misspellings such as `dark side`, `shien` and `mooon`.
- An external sampler read the app PID with `proc_pid_rusage` roughly every 10 ms. Footprint is `ri_phys_footprint`. RSS is `ri_resident_size`. Both include Rune and the driver. The two metrics overlap and must not be added. External processes are excluded.
- Each steady-state sample is the median over 500 ms, starting 1.45 seconds after the first song was available, 0.5 seconds after the last result or 1.45 seconds after closing search. Startup peak covers launch through 1.5 seconds after the first song. Full-run peak covers launch through the final idle period. Brief spikes between samples may be missed.
- Preparation time measures the interval between worker markers around index loading or construction. It can overlap window creation. It does not measure application launch time.
