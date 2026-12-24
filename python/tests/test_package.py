import subprocess
import sys

import deflickerfy
import numpy as np
import pytest


def banded(frames=24, w=320, h=180):
    """a still, textured picture with dark bands rolling over it; and the same without them"""
    rng = np.random.default_rng(3)
    coarse = rng.uniform(60, 190, (h // 12, w // 16, 3)).repeat(12, 0).repeat(16, 1)[:h, :w]
    clean = np.clip(coarse[None] + rng.normal(0, 1.5, (frames, h, w, 3)), 0, 255)
    wave = 1 + 0.35 * np.sin(2 * np.pi * (np.arange(frames)[:, None] * 0.37 + np.arange(h)[None] / h * 2.2))
    return np.clip(clean * wave[:, :, None, None] ** 0.45, 0, 255).astype(np.uint8), clean.astype(np.uint8)


def unsteady(v):
    """how much the brightness of a row changes over time, in percent"""
    rows = v.astype(np.float64).mean((2, 3))
    return 100 * (rows.std(0) / rows.mean(0)).mean()


def test_frames():
    bad, _ = banded()
    out = deflickerfy.fix(bad)
    assert out.shape == bad.shape and out.dtype == np.uint8
    assert unsteady(out) < unsteady(bad) / 4


def test_steady_frames_come_back_untouched():
    _, good = banded()
    assert np.array_equal(deflickerfy.fix(good), good)


def test_wrong_shape():
    with pytest.raises(ValueError):
        deflickerfy.fix(np.zeros((3, 20, 20), np.uint8))


def test_file(tmp_path):
    ffmpeg = deflickerfy._ffmpeg() or "ffmpeg"
    bad, _ = banded()
    n, h, w, _ = bad.shape
    source, target, heard = tmp_path / "in.mp4", tmp_path / "out.mp4", []
    subprocess.run([ffmpeg, "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{w}x{h}", "-r", "25", "-i", "-", "-pix_fmt", "yuv420p", source], input=bad.tobytes(), check=True)
    r = deflickerfy.clean(source, target, progress=lambda i, total: heard.append((i, total)))
    assert r.output == target and target.stat().st_size > 0 and (r.frames, r.changed) == (n, n)
    assert heard[-1] == (n, n)
    with pytest.raises(RuntimeError, match="already exists"):
        deflickerfy.clean(source, target)
    with pytest.raises(ZeroDivisionError):  # what the callback raises comes through, and nothing is left behind
        deflickerfy.clean(source, tmp_path / "never.mp4", progress=lambda *_: 1 / 0)
    assert sorted(p.name for p in tmp_path.iterdir()) == ["in.mp4", "out.mp4"]


def test_only_some_parts(tmp_path):
    ffmpeg = deflickerfy._ffmpeg() or "ffmpeg"
    bad, _ = banded()
    n, h, w, _ = bad.shape
    source = tmp_path / "in.mp4"
    subprocess.run([ffmpeg, "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{w}x{h}", "-r", "25", "-i", "-", "-pix_fmt", "yuv420p", source], input=bad.tobytes(), check=True)
    r = deflickerfy.clean(source, only=[(0.48, None)])
    assert (r.frames, r.changed) == (n, n - 12)
    with pytest.raises(RuntimeError, match="none of the times"):
        deflickerfy.clean(source, tmp_path / "never.mp4", only=[(60, 70)])


def test_command():
    r = subprocess.run([sys.executable, "-m", "deflickerfy", "--version"], capture_output=True, text=True, check=True)
    assert r.stdout.strip() == f"deflickerfy {deflickerfy.__version__}"
    r = subprocess.run([sys.executable, "-m", "deflickerfy", "nowhere.mp4"], capture_output=True, text=True)
    assert r.returncode == 1 and "no file called" in r.stderr
