"""Probe the five-band mpv tap on macOS/Linux. Only reads local fixtures."""
import argparse
import collections
import json
import math
from pathlib import Path
import re
import resource
import socket
import statistics
import struct
import subprocess
import tempfile
import threading
import time
import wave

BASE = [
    "mpv", "--no-config", "--no-video", "--no-terminal", "--no-ytdl",
    "--audio-display=no", "--gapless-audio=weak", "--prefetch-playlist=yes",
]
# One output for mpv, one private sink for analysis. Only the latter is resampled.
TAP = (
    "--af=@meter:lavfi=[asplit=2[out][s];[s]"
    "aformat=channel_layouts=mono,aresample=24000,asetnsamples=n=960:p=0,"
    "acrossover=split=125 400 1500 5000:order=4th[b0][b1][b2][b3][b4];"
    "[b0][b1][b2][b3][b4]join=inputs=5:channel_layout=5.0:"
    "map=0.0-FL|1.0-FR|2.0-FC|3.0-BL|4.0-BR,"
    "astats=metadata=1:reset=1:measure_perchannel=RMS_level:measure_overall=none,"
    "ametadata=mode=print:direct=1:file=-,anullsink]:o=[threads=1]"
)
FAST = ["--ao=null", "--ao-null-untimed=yes", "--untimed"]


def frames(lines):
    pts, values = None, {}
    for line in lines:
        if line.startswith(b"frame:") and b"pts_time:" in line:
            pts = float(line.split(b"pts_time:")[1].split()[0])
            values.clear()
        match = re.fullmatch(rb"lavfi\.astats\.([1-5])\.RMS_level=(\S+)", line.strip())
        if match and pts is not None:
            db = float(match[2])
            values[int(match[1])] = db if math.isfinite(db) else -120.
            if len(values) == 5:
                yield pts, [values[i] for i in range(1, 6)]
                pts = None


def check(directory):
    source = directory / "tones.wav"
    with wave.open(str(source), "wb") as w:
        w.setparams((2, 2, 44100, 0, "NONE", "NONE"))
        for hz in [75, 250, 900, 3000, 8000]:
            w.writeframes(b"".join(
                struct.pack("<h", round(10000 * math.sin(math.tau * i * hz / 44100))) * 2
                for i in range(44100)
            ))
    for ext in ["wav", "flac", "mp3", "m4a", "opus"]:
        song = source.with_suffix("." + ext)
        if song != source:
            subprocess.run(["ffmpeg", "-v", "error", "-i", source, song], check=True)
        output = directory / "decoded.wav"
        command = BASE + ["--ao=pcm", f"--ao-pcm-file={output}", "--volume=100"]
        subprocess.run(command + [song], check=True, timeout=15)
        reference = output.read_bytes()
        output.unlink()
        data = subprocess.check_output(command + [TAP, song], timeout=15)
        if output.read_bytes() != reference:
            raise RuntimeError(f"{ext} output changed")
        points = list(frames(data.splitlines()))
        if not 123 <= len(points) <= 126:
            raise RuntimeError(f"{ext} produced {len(points)} readings")
        for pts, rms in points:
            if 0.1 < pts % 1 < 0.9 and rms.index(max(rms)) != int(pts):
                raise RuntimeError(f"{ext} wrong band at {pts}s")
        print(f"{ext}: identical output, {len(points)} frames, correct band order")


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def bench(song):
    # Alternate order to avoid giving either run a systematic warm-cache advantage.
    results = [[], []]
    for i in range(5):
        for live in (i % 2, 1 - i % 2):
            start = cpu()
            data = subprocess.check_output(BASE + FAST + ([TAP] if live else []) + [song])
            elapsed = cpu() - start
            if live and b"pts_time:" not in data:
                raise RuntimeError("No readings on stdout")
            results[live].append(elapsed)
    off, on = map(statistics.median, results)
    print(f"{song.name}: mpv CPU seconds off={off:.4f} on={on:.4f} extra={on-off:.4f}")


def playback(song, live=True, measure=False):
    # As in the Unix desktop player, fd 0 carries bidirectional JSON IPC.
    # Drain stdout continuously, even while the display is idle.
    pending = collections.deque(maxlen=64)
    lead, restarts = [], []
    cmd = BASE + ["--ao=null", "--input-ipc-client=fd://0", "--idle=yes"]
    if live:
        cmd.append(TAP)
    parent, child = socket.socketpair()
    with parent, child, subprocess.Popen(cmd, stdin=child, stdout=subprocess.PIPE) as player:
        child.close()

        def send(*args):
            parent.sendall((json.dumps({"command": args}) + "\n").encode())

        def collect():
            for pts, rms in frames(player.stdout):
                pending.append((pts, rms))
                if measure and restarts:
                    elapsed = time.monotonic() - restarts[0]
                    if elapsed > 1:
                        lead.append(pts - elapsed)

        reader = threading.Thread(target=collect, daemon=True)
        reader.start()
        send("observe_property", 1, "time-pos")
        send("loadfile", str(song))
        timer = threading.Timer(10.4, send, args=("quit",))
        if measure:
            timer.start()
        last = 0.
        try:
            with parent.makefile() as events:
                for line in events:
                    event = json.loads(line)
                    if event.get("event") == "end-file":
                        break
                    if event.get("event") == "playback-restart":
                        restarts.append(time.monotonic())
                    pos = event.get("data")
                    if event.get("name") != "time-pos" or not isinstance(pos, (int, float)):
                        continue
                    last = pos
                    if measure:
                        continue
                    # Select by player clock, never by arrival order alone.
                    sample = next((v for t, v in reversed(list(pending)) if 0 <= pos-t < 0.08), None)
                    if sample:
                        bars = "".join(" ▁▂▃▄▅▆▇█"[int(max(0, min(8, (db+56)/6)))] for db in sample)
                        print(f"\r{pos:7.2f} {bars}", end="", flush=True)
        finally:
            timer.cancel()
            if player.poll() is None:
                try:
                    send("quit")
                except OSError:
                    pass
        reader.join(timeout=3)
        if player.wait(timeout=3) or not restarts or (live and not pending):
            raise RuntimeError("mpv playback or filter failed")
        if measure and last < 9:
            raise RuntimeError("Use a local track longer than 11 seconds")
        if not measure:
            print()
        return statistics.median(lead) if lead else None


def realtime(songs):
    print("track live cpu_seconds median_lead_seconds")
    for trial in range(3):
        for song in songs:
            for live in (trial % 2, 1 - trial % 2):
                start = cpu()
                lead = playback(song, live, measure=True)
                print(song.name, live, round(cpu()-start, 5), round(lead, 3) if lead else "-", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--bench", type=Path, nargs="+", help="time local audio files")
    group.add_argument("--demo", type=Path, help="silent real-time meter for a local file")
    group.add_argument("--realtime", type=Path, nargs="+", help="time 10.4 s sessions")
    args = parser.parse_args()
    if args.demo:
        playback(args.demo.resolve(strict=True))
    elif args.realtime:
        realtime([p.resolve(strict=True) for p in args.realtime])
    elif args.bench:
        for path in args.bench:
            bench(path.resolve(strict=True))
    else:
        with tempfile.TemporaryDirectory() as tmp:
            check(Path(tmp))
