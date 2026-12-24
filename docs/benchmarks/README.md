# Desktop benchmarks

[Compare search latency and memory in the full Rune app](search-memory.md) across the Tantivy ranking changes and the earlier in-process prototype.

[Compare GPUI and Rune](gpui-rune.md) for paired launch, navigation and memory measurements on the same catalogs.

## Electron and GPUI comparison

[Raw measurements](electron-gpui.csv) compare Electron master at `c77bbf7` with Rust GPUI at `d71893e` on an Apple M1 Mac with 16 GB of RAM. Both used instrumented builds, 1180 × 760 windows, and matching offline catalogs of 10,000 and 100,000 synthetic songs. Artwork was cached on disk. Electron used production Vite bundles in the Electron runtime. GPUI used a Rust release build.

### Reading the results

- **Launch** measures process start to a populated Songs or Albums view. Each build ran five times per library and starting view. Electron normally starts on Albums and GPUI on Songs. The three fresh-profile trials used the 100,000-song catalog and existing artwork with OS caches enabled. They exclude initial sync and do not measure post-reboot startup.
- **Navigation** includes three rounds per Songs launch. Round 1 is the first visit in that process. Rounds 2 and 3 include cache hits. Timings end at populated DOM layout in Electron and scene preparation in GPUI. They exclude display presentation. Artwork timing starts when opening the album grid and ends when the first eight covers are decoded and available.
- **Search** uses `sun 00001` in rounds 1 and 2, then `sun 00002` in round 3. Electron can redisplay the previous results for identical input. The engines differ in ranking and searchable fields. These timings measure when results appear, without assessing relevance.
- **Memory** samples the app and its child processes after launch and after browsing through the first search. Each metric uses three trials. Prefer the macOS footprint for comparisons because summed resident set size can count shared pages more than once.

For a typical latency, take the median within each app, catalog size, scenario, and measurement. Group navigation by round to distinguish first visits from revisits.

[See the separate Rune measurements](rune.md) for the desktop before and after the Electron visual review.
