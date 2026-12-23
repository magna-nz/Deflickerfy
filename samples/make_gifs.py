"""Makes the before/after GIFs in docs/. usage: python samples/make_gifs.py   (needs numpy, opencv-python, pillow, ffmpeg and a built deflickerfy)"""
import subprocess
import tempfile
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
GAP, BAR = 8, 34


def read(path):
    v, o = cv2.VideoCapture(str(path)), []
    while True:
        ok, f = v.read()
        if not ok:
            return o
        o.append(f[..., ::-1])


def make(name, width, first=0, last=None, step=1, fps=10, colours=128):
    """width: of one of the two pictures"""
    with tempfile.TemporaryDirectory() as t:
        out = Path(t) / "out.mp4"
        subprocess.run([ROOT / "target/release/deflickerfy", ROOT / f"samples/data/{name}.mp4", "-o", out, "-q"], check=True)
        pair = [read(ROOT / f"samples/data/{name}.mp4"), read(out)]
        h = round(pair[0][0].shape[0] * width / pair[0][0].shape[1])
        font = ImageFont.load_default(18)
        for i, k in enumerate(range(first, last or len(pair[0]), step)):
            page = Image.new("RGB", (2 * width + GAP, h + BAR), (17, 20, 26))
            draw = ImageDraw.Draw(page)
            for side, (word, colour) in enumerate((("Before", (255, 176, 120)), ("After", (120, 225, 170)))):
                x = side * (width + GAP)
                page.paste(Image.fromarray(cv2.resize(pair[side][k], (width, h), interpolation=cv2.INTER_AREA)), (x, BAR))
                draw.text((x + width / 2, BAR / 2), word, colour, font, "mm")
            page.save(f"{t}/{i:03d}.png")
        gif = ROOT / f"docs/{name}.gif"
        subprocess.run(["ffmpeg", "-y", "-v", "error", "-framerate", str(fps), "-i", f"{t}/%03d.png", "-filter_complex",
                        f"split[a][b];[a]palettegen=max_colors={colours}:stats_mode=full[p];[b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle", "-loop", "0", gif], check=True)
        print(gif.name, f"{gif.stat().st_size / 1e6:.1f} MB")


make("hallway", 440)
make("door", 440)
make("pan", 440, step=2, fps=15)
make("grow-light", 300, last=84, step=3)
