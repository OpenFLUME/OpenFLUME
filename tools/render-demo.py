# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow", "imageio-ffmpeg"]
# ///
"""Render the demo animation from the editor itself.

Runs crates/app/tests/demo_animation.rs (kittest, cryogenic-line-cooldown
example), draws the pointer, and writes:

  docs/public/demo.mp4         H.264, 1440 x 900, 15 fps
  docs/public/demo.webm        VP9, same frames
  docs/public/demo-poster.png  a frame part-way through the chilldown
  docs/figures/demo.gif        900 px wide, 12 fps (README)

Usage, from the repository root:

  uv run tools/render-demo.py
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

import imageio_ffmpeg
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUT_W, OUT_H = 1440, 900
FPS = 15

# Arrow pointer, tip at (0, 0), in points.
ARROW = [(0, 0), (0, 17), (4.5, 13), (7.5, 19.5), (10, 18.5), (7, 12), (12.5, 12)]


def render_frames(frames: Path) -> None:
    env = dict(os.environ, OPENFLUME_DEMO_FRAMES=str(frames))
    subprocess.run(
        ["cargo", "test", "-p", "openflume-app", "--test", "demo_animation"],
        cwd=ROOT,
        env=env,
        check=True,
    )


def draw_pointer(img: Image.Image, x: float, y: float, pressed: bool, scale: float) -> None:
    d = ImageDraw.Draw(img, "RGBA")
    if pressed:
        r = 11 * scale
        d.ellipse((x - r, y - r, x + r, y + r), fill=(255, 255, 255, 60), outline=(255, 255, 255, 150), width=2)
    pts = [(x + px * scale, y + py * scale) for px, py in ARROW]
    d.polygon(pts, fill=(255, 255, 255, 255), outline=(0, 0, 0, 255), width=max(1, round(1.2 * scale)))


def compose(frames: Path, out: Path) -> list[Path]:
    lines = (frames / "cursor.txt").read_text().split("\n")
    pngs = sorted(frames.glob("frame-*.png"))
    assert len(pngs) == len([l for l in lines if l.strip()]), "one cursor line per frame"
    done = []
    for i, p in enumerate(pngs):
        x, y, pressed = lines[i].split()
        img = Image.open(p).convert("RGB")
        scale = img.width / OUT_W  # the frames are rendered at 2x
        draw_pointer(img, float(x) * scale, float(y) * scale, pressed == "1", scale)
        img = img.resize((OUT_W, OUT_H), Image.LANCZOS)
        q = out / f"f-{i + 1:04d}.png"
        img.save(q)
        done.append(q)
    return done


def poster_index(frames: Path) -> int:
    """The middle of the longest run of pressed frames (the time scrub)."""
    flags = [l.split()[2] == "1" for l in (frames / "cursor.txt").read_text().split("\n") if l.strip()]
    best, start = (0, 0), None
    for i, f in enumerate(flags + [False]):
        if f and start is None:
            start = i
        elif not f and start is not None:
            if i - start > best[1] - best[0]:
                best = (start, i)
            start = None
    return (best[0] + best[1]) * 11 // 20


def ffmpeg(*args: str) -> None:
    subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-y", "-loglevel", "error", *args], check=True)


def main() -> int:
    public = ROOT / "docs" / "public"
    figures = ROOT / "docs" / "figures"
    with tempfile.TemporaryDirectory() as tmp:
        raw, comp = Path(tmp) / "raw", Path(tmp) / "comp"
        raw.mkdir()
        comp.mkdir()
        render_frames(raw)
        done = compose(raw, comp)
        seq = str(comp / "f-%04d.png")
        ffmpeg("-framerate", str(FPS), "-i", seq, "-c:v", "libx264", "-pix_fmt", "yuv420p",
               "-crf", "26", "-preset", "slow", "-movflags", "+faststart", str(public / "demo.mp4"))
        ffmpeg("-framerate", str(FPS), "-i", seq, "-c:v", "libvpx-vp9", "-crf", "44", "-b:v", "0",
               "-row-mt", "1", str(public / "demo.webm"))
        Image.open(done[poster_index(raw)]).save(public / "demo-poster.png", optimize=True)
        ffmpeg("-framerate", str(FPS), "-i", seq, "-vf",
               "fps=12,scale=900:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];"
               "[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
               str(figures / "demo.gif"))
    for p in [public / "demo.mp4", public / "demo.webm", public / "demo-poster.png", figures / "demo.gif"]:
        print(f"{p.relative_to(ROOT)}  {p.stat().st_size / 1e6:.2f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
