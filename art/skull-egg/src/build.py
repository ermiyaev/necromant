"""Encode the rendered frames into every format the two apps might want.

    python build.py
Inputs:  ../frames/f_0000.png .. f_0239.png (512x512 RGBA, 60 fps, 4 s loop)
Outputs: ../out/
"""
from __future__ import annotations

import base64
import json
import shutil
import subprocess
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
FRAMES = ROOT / "frames"
OUT = ROOT / "out"
SRC = ROOT / "src"

FPS = 60


def run(args: list[str]) -> None:
    print("[ffmpeg]", " ".join(args[:5]), "...")
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *args], check=True)


def encode(name: str, rate: int, codec: list[str], size: int | None = None) -> Path:
    dst = OUT / name
    args = ["-framerate", str(FPS), "-i", str(FRAMES / "f_%04d.png"), "-r", str(rate)]
    if size:
        args += ["-vf", f"scale={size}:{size}:flags=lanczos"]
    run([*args, *codec, "-an", str(dst)])
    return dst


def sprite_sheet(px: int, fps: int, cols: int, name: str) -> Path:
    """One PNG of square frames — a single texture to animate by uv."""
    files = sorted(FRAMES.glob("f_*.png"))[:: FPS // fps]
    rows = -(-len(files) // cols)
    sheet = Image.new("RGBA", (cols * px, rows * px), (0, 0, 0, 0))
    for i, f in enumerate(files[: cols * rows]):
        im = Image.open(f).convert("RGBA").resize((px, px), Image.LANCZOS)
        sheet.paste(im, ((i % cols) * px, (i // cols) * px))
    dst = OUT / name
    sheet.save(dst, optimize=True)
    meta = {"cols": cols, "rows": rows, "frame_px": px, "fps": fps,
            "frames": cols * rows, "seconds": cols * rows / fps,
            "order": "row-major, left to right, top to bottom"}
    (OUT / (dst.stem + ".json")).write_text(json.dumps(meta, indent=2), encoding="utf-8")
    return dst


def preview() -> Path:
    """Self-contained page: the skull sprite is inlined so file:// works."""
    html = (SRC / "scene.html").read_text(encoding="utf-8")
    data = base64.b64encode((SRC / "skull.png").read_bytes()).decode()
    inject = f"<script>window.__SKULL_DATA='data:image/png;base64,{data}';</script>\n"
    html = html.replace("<script>\nconst canvas", inject + "<script>\nconst canvas", 1)
    dst = OUT / "necromant-skull-preview.html"
    dst.write_text(html, encoding="utf-8")
    return dst


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    made: list[tuple[str, Path]] = []
    made.append(("webm 512, 60 fps, alpha", encode(
        "necromant-skull-512-60fps.webm", 60,
        ["-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p", "-b:v", "0", "-crf", "26",
         "-row-mt", "1", "-auto-alt-ref", "0", "-lag-in-frames", "0"])))
    made.append(("webp 512, 30 fps, alpha", encode(
        "necromant-skull-512-30fps.webp", 30,
        ["-c:v", "libwebp_anim", "-pix_fmt", "yuva420p", "-lossless", "0",
         "-q:v", "72", "-loop", "0"])))
    made.append(("webp 256, 25 fps, alpha", encode(
        "necromant-skull-256-25fps.webp", 25,
        ["-c:v", "libwebp_anim", "-pix_fmt", "yuva420p", "-lossless", "0",
         "-q:v", "70", "-loop", "0"], size=256)))
    gif = OUT / "necromant-skull-256-25fps.gif"
    run(["-framerate", str(FPS), "-i", str(FRAMES / "f_%04d.png"), "-r", "25",
         "-vf", "scale=256:256:flags=lanczos,split[a][b];[a]palettegen="
                "reserve_transparent=1:stats_mode=diff[p];[b][p]paletteuse="
                "dither=sierra2_4a:alpha_threshold=128",
         "-loop", "0", str(gif)])
    made.append(("gif 256, 25 fps", gif))
    made.append(("sheet 256 px, 30 fps", sprite_sheet(
        256, 30, 15, "necromant-skull-sheet-256px-30fps.png")))
    made.append(("sheet 192 px, 24 fps (light)", sprite_sheet(
        192, 24, 12, "necromant-skull-sheet-192px-24fps.png")))
    poster = OUT / "necromant-skull-poster.png"
    shutil.copyfile(FRAMES / "f_0000.png", poster)
    made.append(("poster png", poster))
    made.append(("preview html", preview()))

    print()
    for label, path in made:
        kb = path.stat().st_size / 1024
        size = f"{kb/1024:.1f} MB" if kb > 1024 else f"{kb:.0f} KB"
        print(f"{label:32} {path.name:42} {size:>8}")


if __name__ == "__main__":
    sys.exit(main())
