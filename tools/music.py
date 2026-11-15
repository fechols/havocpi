#!/usr/bin/env python3
"""Builds assets/music/*.ogg from H.A.V.O.C.'s original recordings.

The recordings (../havoc/assets/music/source/*.m4a) are Opus in an MP4 container, which the game's
decoder (symphonia) does not read; this transcodes each one to Ogg Vorbis at quality 10 (the encoder's highest) with ffmpeg.

    python tools/music.py [source-directory]
"""
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "assets" / "music"
QUALITY = "10"


def main() -> None:
    source = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT.parent / "havoc" / "assets" / "music" / "source"
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise SystemExit("ffmpeg not found on PATH")
    recordings = sorted(source.glob("*.m4a"))
    if not recordings:
        raise SystemExit(f"no .m4a recordings in {source}")
    OUT.mkdir(parents=True, exist_ok=True)
    for recording in recordings:
        target = OUT / (recording.stem + ".ogg")
        subprocess.run(
            [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", str(recording), "-vn", "-map_metadata", "-1",
             "-c:a", "libvorbis", "-q:a", QUALITY, "-ar", "48000", str(target)],
            check=True,
        )
        print(f"{recording.name} -> {target.relative_to(ROOT)} ({target.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
