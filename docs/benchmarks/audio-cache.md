# Historical audio cache and spectrum CPU cost

These measurements describe the earlier Symphonia and FFT prototype. Muswag now uses [live analysis in mpv](mpv-live.md). The Rust prototype and its benchmark harness have been removed.

Apple M1, macOS 27.2.1, Rust 1.100.1 release, mpv 0.42.0 with null audio output. Both 180-second stereo fixtures contain the same synthetic pink noise and tone at 44.1 kHz. [Raw measurements](audio-cache.csv).

| Median per track | MP3 256 kbps | FLAC 16-bit |
|---|---:|---:|
| Decode and spectrum alone | 173.8 ms CPU | 154.9 ms CPU |
| Direct HTTP transfer | 3.6 ms CPU | 18.2 ms CPU |
| First transfer, caching and analysis combined | 192.5 ms CPU | 217.2 ms CPU |
| Replay from disk with spectrum | 4.9 ms CPU | 13.9 ms CPU |
| Analysis averaged over playback, share of one core | 0.097% | 0.086% |
| mpv steady playback, share of one core | 5.47% | 2.40% |
| Extra analysis CPU relative to mpv alone | 1.8% | 3.6% |

Each Rust row uses five runs and counts CPU time across the benchmark process, including its threads. The transfer test runs a local HTTP fixture and a reader in the same process, drains the response as fast as possible and waits for the spectrum file. The warm pass reads the same recording after the fixture server exits. The cold pass already includes analysis. Subtracting the direct transfer gives approximately 0.19–0.20 CPU seconds of added work.

The separate mpv baseline uses the median of three consecutive 15-second intervals of local playback, starting two seconds into the track. The relative figures are estimates from those measurements. Device drivers, networking, scheduling and actual music can change the results. The test excludes Rune, the shader and GPU time.

Decoding follows the rate at which mpv reads the stream. A fast download can briefly occupy a core, and prefetch may analyze a second track. The percentages averaged over a full listen are much lower than that peak. Skipping tracks early reduces the time over which to spread the cost. Each saved spectrum is 22,500 bytes for these three-minute tracks.

## Audio fixtures and mpv baseline

Run from the repository root with ffmpeg and mpv installed.

```sh
dir=$(mktemp -d)
ffmpeg -loglevel error -f lavfi -i "anoisesrc=color=pink:seed=40:duration=180:sample_rate=44100" \
  -f lavfi -i "sine=frequency=210:sample_rate=44100:duration=180" \
  -filter_complex "[0][1]amix,pan=stereo|c0=c0|c1=0.95*c0" -sample_fmt s16 "$dir/sample.flac"
ffmpeg -loglevel error -i "$dir/sample.flac" -b:a 256k "$dir/sample.mp3"

for file in "$dir"/sample.*; do
  mpv --no-config --no-video --no-terminal --no-ytdl --audio-display=no --gapless-audio=weak --prefetch-playlist=yes --ao=null "$file" &
  pid=$!
  sleep 2
  ps -p "$pid" -o time=
  for interval in 1 2 3; do
    sleep 15
    ps -p "$pid" -o time=
  done
  kill "$pid"
done
```

For each interval, subtract the previous cumulative CPU time and divide by 15 seconds. Divide the median analysis CPU time by 180 seconds for the equivalent analysis share.
