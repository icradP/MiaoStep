# SPDX-License-Identifier: AGPL-3.0-only
"""Encode MiaoStep --replay DIR into a silent H.264 demo using FFmpeg."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory


def captions(meta, regular, bold):
    filters = [
        "scale=1280:610:flags=lanczos",
        "pad=1280:720:0:110:color=white",
        "setsar=1",
        "drawbox=x=114:y=35:w=2:h=40:color=0xd7e3df:t=fill",
    ]

    def label(start, stop, text, x, size, color, font=regular, y=55):
        # Only the built-in names and captions are needed. Do not interpret
        # user-edited metadata as FFmpeg filter syntax.
        if not re.fullmatch(r"[\w ·，。、.]+", text):
            raise ValueError(f"Unexpected caption: {text!r}")
        filters.append(
            f"drawtext=fontfile={font}:text='{text}':expansion=none"
            f":fontcolor=0x{color}:fontsize={size}:x={x}:y={y}-text_h/2"
            f":enable='between(n,{start},{stop - 1})'"
        )

    for clip, (start, count, title, name) in enumerate(meta["clips"]):
        stop = start + count
        label(start, stop, f"{clip + 1:02}", 50, 34, "187666", bold)
        label(start, stop, title, 146, 36, "233032", bold)
        label(start, stop, f"MiaoStep   ·   {name}", "w-tw-50", 26, "506464")
        if clip in (6, 31):
            line = ("试着拖动这一行文字，移出输入框再松开。" if clip == 6
                    else "先选几个字，停一下，再继续拖动到句尾。")
            label(start, stop, line, 265, 31,
                  "2b4153", y=580)
        if clip == 46:
            label(start, stop, "选好这段文字，停一停，再移到框外。", 270, 31,
                  "2b4153", y=580)
        if clip == 34:
            label(start + 56, start + 194, "鼠标停住再选这段文字",
                  500, 31, "2b4153", y=283)
    for start, stop, note in meta["notes"]:
        label(start, stop, note, "870-tw", 24, "187666", bold)
    return ",".join(filters)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="folder created by --replay")
    parser.add_argument("video", type=Path, help="output .mp4 file")
    parser.add_argument("--fonts", type=Path, help="directory containing Chinese fonts")
    args = parser.parse_args()
    folder = args.directory.resolve()
    video = args.video.resolve()
    raw = folder / "replay.rgb"
    meta = json.loads((folder / "replay.json").read_text(encoding="utf-8"))
    w, h, fps = meta["width"], meta["height"], meta["fps"]
    if raw.stat().st_size != w * h * 3 * meta["frames"]:
        parser.error("replay.rgb is incomplete. Wait for --replay to finish.")
    if video.suffix.lower() != ".mp4":
        parser.error("Output must be an .mp4 file.")
    system_root = os.environ.get("WINDIR") or os.environ.get("SystemRoot")
    if not args.fonts and not system_root:
        parser.error("Set --fonts to the directory containing your Chinese fonts.")
    fonts = args.fonts.resolve() if args.fonts else Path(system_root) / "Fonts"
    regular = next((f for f in ("msyh.ttc", "simhei.ttf", "Deng.ttf")
                    if (fonts / f).exists()), None)
    if not regular:
        parser.error("Install a Chinese Windows font (Microsoft YaHei, SimHei or DengXian).")
    bold = "msyhbd.ttc" if (fonts / "msyhbd.ttc").exists() else regular
    video.parent.mkdir(parents=True, exist_ok=True)
    # Captions for a long reel exceed the Windows command-line limit.
    # Keep relative font names to avoid escaping a drive letter in drawtext.
    with TemporaryDirectory(prefix="miaostep-captions-") as tmp:
        script = Path(tmp).resolve() / "captions.txt"
        script.write_text(captions(meta, regular, bold), encoding="utf-8")
        # Use the same frame boundaries for chapter navigation and labels.
        # captions() has already checked the character set of every title.
        chapters = Path(tmp).resolve() / "chapters.txt"
        entries = [";FFMETADATA1"]
        for i, (start, count, title, _) in enumerate(meta["clips"], 1):
            entries.extend(("[CHAPTER]", f"TIMEBASE=1/{fps}", f"START={start}",
                            f"END={start + count}", f"title={i:02} {title}"))
        chapters.write_text("\n".join(entries) + "\n", encoding="utf-8")
        subprocess.run([
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
            "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", f"{w}x{h}",
            "-framerate", str(fps), "-i", str(raw),
            "-f", "ffmetadata", "-i", str(chapters), "-map", "0:v:0",
            "-map_chapters", "1", "-force_key_frames", "chapters", "-an",
            "-filter_script:v", str(script), "-c:v", "libx264", "-preset",
            "veryfast", "-crf", "16", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
            str(video),
        ], check=True, cwd=fonts)
    print(f"{video}   {meta['frames'] / fps:.1f}s   {fps} fps")


if __name__ == "__main__":
    main()
