"""Makes the simulated samples: a camera drifting over a real photo, with and without LED bands.

usage: python make_pan.py <clean cafe clip> <output folder>      (needs numpy, opencv-python and ffmpeg)

Every row of a frame is exposed a little later than the one above it.  A dimmed LED switches on and off hundreds of times a
second, so each row catches a different amount of its light: that is where bands come from.  The light of every row is worked
out from the lamp's speed and the camera's timing, applied to the light itself (not to stored values), and camera noise is added."""
import subprocess
import sys
from pathlib import Path

import cv2
import numpy as np

W, H, N, FPS = 1280, 720, 75, 30
to_light = lambda v: np.where(v < 0.081, v / 4.5, ((v + 0.099) / 1.099) ** (1 / 0.45)).astype(np.float32)
to_stored = lambda l: np.where(l < 0.018, l * 4.5, 1.099 * np.maximum(l, 0.018) ** 0.45 - 0.099).astype(np.float32)


def bands(lamp_hz, duty, low, readout, exposure):
    """brightness of every row of every frame; on average 1"""
    t = np.arange(N)[:, None] / FPS + np.arange(H)[None] / H * readout
    lit = lambda x: np.floor(x) * (duty + (1 - duty) * low) + np.minimum(x % 1, duty) + np.maximum(x % 1 - duty, 0) * low
    g = (lit((t + exposure) * lamp_hz) - lit(t * lamp_hz)) / (exposure * lamp_hz)
    return (g / (duty + (1 - duty) * low)).astype(np.float32)


def save(path, frames):
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-",
                    "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p", "-c:v", "libx264", "-crf", "14", "-preset", "slow",
                    "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", str(path)], input=np.stack(frames).tobytes(), check=True)


def main(photo, folder):
    ok, p = cv2.VideoCapture(photo).read()
    assert ok, f"{photo} could not be read"
    light, rng = to_light(p[..., ::-1] / np.float32(255)), np.random.default_rng(1)
    s = np.linspace(0, 1, N)
    drift = [np.float32([[1.18 + 0.05 * a, 0, -20 - 170 * a], [0, 1.18 + 0.05 * a, -60 - 25 * np.sin(5 * a)]]) for a in s]
    view = [np.maximum(cv2.warpAffine(light, m, (W, H), flags=cv2.INTER_CUBIC), 0) for m in drift]
    g = bands(lamp_hz=251.3, duty=0.45, low=0.25, readout=1 / 90, exposure=1 / 700)
    noisy = lambda l: (to_stored(np.clip(l + rng.normal(size=l.shape, scale=1).astype(np.float32) * np.sqrt(2e-6 + 2e-4 * l), 0, 1)) * 255 + 0.5).astype(np.uint8)
    folder = Path(folder)
    save(folder / "pan.mp4", [noisy(v * g[i][:, None, None]) for i, v in enumerate(view)])
    save(folder / "pan.clean.mp4", [noisy(v) for v in view])


if __name__ == "__main__":
    main(*sys.argv[1:])
