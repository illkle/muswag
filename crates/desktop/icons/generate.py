# /// script
# dependencies = ["pillow==13.0.0", "resvg-py==0.6.0"]
# ///
"""Rebuild the checked-in atlas with uv run generate.py /path/to/iconoteka.

Source: https://github.com/iconoteka/iconoteka/tree/918e835e98a03a4781a07856533a1d03cac1b2ae
"""
import io
import json
import sys
from pathlib import Path

import resvg_py
from PIL import Image

HERE = Path(__file__).resolve().parent
SIDE = 32
source = json.loads((Path(sys.argv[1]) / "icons.json").read_text())
assert source["meta"]["version"] == "02.01.00"
paths = {icon["name"].split("-")[0]: icon["variants"] for icon in source["icons"]}


def mask(name, style="stroke", weight="regular", scale=1, dx=0):
    variants = paths[name][weight]
    if style == "fill" and name in ("house", "heart", "triangle_right"):
        # Stroke-only shapes. Keep just the outer contour for selected states
        # and Play. The triangle's outer contour comes second in this version.
        first, second = variants["stroke"].split("ZM")
        path = "M" + second if name == "triangle_right" else first + "Z"
    else:
        path = variants[style]
    transform = f"translate({12 + dx} 12) scale({scale}) translate(-12 -12)"
    svg = f'''<svg xmlns="http://www.w3.org/2000/svg" width="{SIDE}" height="{SIDE}" viewBox="0 0 24 24">
        <path transform="{transform}" d="{path}"/></svg>'''
    png = resvg_py.svg_to_bytes(svg_string=svg, skip_system_fonts=True)
    return Image.open(io.BytesIO(png)).getchannel("A")


icons = {
    "VinylRecord": mask("compact_disc"),
    "MicrophoneStage": mask("microphone_vocal"),
    "MusicNotes": mask("music_note"),
    "Playlist": mask("list_music"),
    "ArrowsClockwise": mask("sync"),
    "Plus": mask("plus"),
    "HardDrives": mask("server"),
    "CaretUpDown": mask("unfold"),
    "MagnifyingGlass": mask("search"),
    "Shuffle": mask("shuffle"),
    "Queue": mask("playlist"),
    "SlidersHorizontal": mask("sliders_3"),
    "ArrowDown": mask("arrow_down"),
    "ArrowUp": mask("arrow_up"),
    "CaretUp": mask("chevron_up"),
    "CaretDown": mask("chevron_down"),
    "X": mask("cross"),
    "VinylRecordFill": mask("compact_disc", "fill"),
    "MicrophoneStageFill": mask("microphone_vocal", "fill"),
    "MusicNotesFill": mask("music_note", "fill"),
    "PlaylistFill": mask("list_music", "fill", "medium"),
    "CaretLeftFill": mask("chevron_left"),
    "CaretRightFill": mask("chevron_right"),
    "PlayFill": mask("triangle_right", "fill", scale=0.9, dx=1),
    "PauseFill": mask("pause", weight="bold", scale=0.8),
    "SkipBackFill": mask("skip_previous", "fill", "medium"),
    "SkipForwardFill": mask("skip_next", "fill", "medium"),
    "SpeakerHighFill": mask("speaker_volume_2", "fill"),
    "SpeakerLowFill": mask("speaker_volume_1", "fill"),
    "SpeakerXFill": mask("mute", "fill"),
    "QueueFill": mask("playlist", "fill", "medium"),
    "GearSix": mask("gear"),
    "Waveform": mask("noise"),
    "SignOut": mask("exit_right"),
    "CircleHalf": mask("circle_half_left", "fill"),
    "Package": mask("cardboard"),
    "Sun": mask("sun"),
    "Laptop": mask("laptop"),
    "Moon": mask("crescent"),
    "FolderOpen": mask("folder_opened"),
    "WarningCircle": mask("alert"),
    "CheckCircle": mask("checkmark_in_circle"),
    "Copy": mask("copy"),
    "ArrowSquareOut": mask("open_in_new_window"),
    "ArrowCounterClockwise": mask("rotate_ccw"),
    "PencilSimple": mask("pen"),
    "Trash": mask("trash"),
    "Check": mask("checkmark", weight="medium", scale=0.8),
    "Heart": mask("heart"),
    "HeartFill": mask("heart", "fill"),
    "House": mask("house"),
    "HouseFill": mask("house", "fill"),
    "Minus": mask("minus"),
}

rust = (HERE.parent / "src/icons.rs").read_text()
enum = rust.split("pub enum Icon {", 1)[1].split("}", 1)[0]
order = [name.strip() for name in enum.split(",") if name.strip()]
assert set(order) == icons.keys()
atlas = Image.new("LA", (len(order) * SIDE, SIDE))
for i, name in enumerate(order):
    assert icons[name].getbbox(), name
    atlas.paste((0, 255), (i * SIDE, 0), icons[name])
atlas.save(HERE / "iconoteka.png", optimize=True)
