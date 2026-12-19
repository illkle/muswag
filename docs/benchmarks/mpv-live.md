# Five live bands from stock mpv

[The prototype](mpv-live.py) runs outside Muswag. It uses the same bidirectional JSON IPC on fd 0 as the Unix player. Muswag implements the same filter in [the player](../../crates/library/src/player/meter.rs).

## How it works

The [mpv lavfi bridge](https://mpv.io/manual/stable/#audio-filters) can run an FFmpeg audio filter graph in the player process. The prototype uses one playback decoder. `asplit` forwards one output to the player's usual audio path. The second branch mixes to mono at 24 kHz, groups 960 samples per frame, then splits the signal at 125, 400, 1500 and 5000 Hz. [acrossover](https://ffmpeg.org/ffmpeg-filters.html#acrossover) uses fourth-order filters. `join` packs the five bands into separate channels for [astats](https://ffmpeg.org/ffmpeg-filters.html#astats) to measure their RMS levels. An [ametadata](https://ffmpeg.org/ffmpeg-filters.html#metadata_002c-ametadata) sink writes timestamps and dB readings to stdout, about 5.4 kB/s. No PCM leaves mpv in this mode. The full graph is the `TAP` constant in the script.

A Lua script or [C plugin](https://mpv.io/manual/stable/#c-plugins) has access to the client API. This API has no general callback for decoded audio samples. Observing `af-metadata/meter` worked with a simple inline level filter. With our analysis branch ending in `anullsink`, the property exposed no readings. The dedicated output pipe worked in both ordinary playback and accelerated tests.

On macOS with mpv 0.42.0 and FFmpeg 9.1, the five test tones peaked in their expected bands. The complete decoded WAV outputs from mpv's PCM audio driver matched byte for byte with and without the graph on WAV, FLAC, MP3, AAC in M4A and Ogg Opus. Additional local checks passed for WavPack, WMA v2, ALAC, AC-3 in Matroska, WebM Opus, mono FLAC and 96 kHz six-channel FLAC. These are fixture results. The alternative crossover and 12 kHz Nyquist limit mean the meter differs from the earlier FFT, especially at the top end.

## Timing and integration

mpv decodes ahead of the audio clock. On null audio output the median lead was about 320 ms. Muswag keeps up to 64 timestamped frames, interpolates at `time-pos` and expires missing readings after 100 ms. A separate reader drains stdout independently of the UI and private IPC. Playback changes and seeks reset the timeline. No spectrum files are written.

Engine discovery tests the filter with a short 900 Hz tone on the null output. If the probe fails, playback remains available with a static icon. The desktop attaches the filter for the visible playing row when its shader is ready. Rune suspends drawing when the window is hidden or the OS reports it as fully covered. Muswag then detaches the filter, as it does on scrolling away, pause, buffering or reduced motion. A change of focus alone leaves both running. On resume the bars wait for the first new samples to reach the playback clock.

## Reproduce

Use Python 3 on macOS or Linux with mpv on PATH. The default check also uses the ffmpeg CLI to create temporary files. The demo and benchmarks need only mpv and local audio files. All commands are silent.

```sh
python3 docs/benchmarks/mpv-live.py
python3 docs/benchmarks/mpv-live.py --demo /path/to/track.opus
# Use the two 180-second fixtures from audio-cache.md
python3 docs/benchmarks/mpv-live.py --bench "$dir/sample.flac" "$dir/sample.mp3"
python3 docs/benchmarks/mpv-live.py --realtime "$dir/sample.flac" "$dir/sample.mp3"
```

## Cost and alternatives

Apple M1, mpv 0.42.0 with FFmpeg 9.1, [same local 180-second fixtures](audio-cache.md). The accelerated run uses the null output with timing disabled. The table shows median process CPU seconds across five runs. The filter cost is the difference of medians. The Symphonia column includes decoding plus FFT from the earlier isolated measurement. These are different algorithms and do not produce identical levels.

| Codec | mpv alone | mpv with tap | Extra CPU | Symphonia + FFT |
|---|---:|---:|---:|---:|
| MP3 | 0.4570 | 1.5669 | 1.1099 | 0.1738 |
| FLAC | 0.4880 | 1.5927 | 1.1047 | 0.1549 |

Accelerated processing measures throughput. Real-time scheduling introduces extra wakeups, so the two experiments should be read separately. The live test uses three alternating runs per mode, a private IPC socket and null output at normal speed. It measures the child process including startup and shutdown, with a quit command at 10.4 seconds. It excludes the parent, rendering and cache writes.

| Codec | mpv CPU seconds off | mpv CPU seconds on | Extra share of one core | Median lead |
|---|---:|---:|---:|---:|
| MP3 | 0.71914 | 0.85088 | 1.27 pp | 322 ms |
| FLAC | 0.72634 | 0.86972 | 1.38 pp | 321 ms |

The live filter works on decoded audio even after a seek or with caching disabled. These measurements cover the time while the filter is attached. Background playback uses the ordinary mpv audio path.
