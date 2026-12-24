"""Removes LED flicker and rolling bands from video.

>>> import deflickerfy
>>> deflickerfy.clean("clip.mp4")                      # writes clip-deflickered.mp4
>>> fixed = deflickerfy.fix(frames)                    # numpy array: frames x height x width x 3, uint8
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path
from typing import Callable, NamedTuple, Optional, Sequence, Tuple, Union

from . import _native
from ._native import __version__

__all__ = ["Result", "clean", "fix", "__version__"]


class Result(NamedTuple):
    output: Path
    frames: int
    changed: int
    """frames that were corrected; 0 when no flicker was found"""
    cuts: list
    """first frame of every new scene"""


def _ffmpeg() -> Optional[str]:
    """the installed ffmpeg if there is one, else the one that came with this package"""
    if os.environ.get("DEFLICKERFY_FFMPEG") or shutil.which("ffmpeg"):
        return None
    import imageio_ffmpeg

    return imageio_ffmpeg.get_ffmpeg_exe()


def clean(
    input: Union[str, os.PathLike],
    output: Union[str, os.PathLike, None] = None,
    *,
    compare: bool = False,
    start: float = 0,
    duration: Optional[float] = None,
    only: Sequence[Tuple[float, Optional[float]]] = (),
    codec: str = "h264",
    quality: Optional[int] = None,
    protect_motion: bool = False,
    overwrite: bool = False,
    ffmpeg: Union[str, os.PathLike, None] = None,
    progress: Optional[Callable[[int, Optional[int]], object]] = None,
) -> Result:
    """Corrects a video file and says where the result is.

    compare puts the original on the left and the result on the right. only is a list of
    parts to correct, (from, to) in seconds, with None for the end: everything else stays as it is, for flicker that
    belongs in the video. codec is h264, hevc or prores. quality goes
    from 0 (best) to 51 (smallest). protect_motion spares things that move by themselves: less smearing, but some shade
    may stay on them. progress is called with the number of frames done and the number there are, or None
    when that is not known. Raises RuntimeError when something is wrong with the video.
    """
    return Result(*_native.clean(input, output, compare, start, duration, list(only), codec, quality, protect_motion, overwrite, ffmpeg or _ffmpeg(), progress))


def fix(frames):
    """Corrects frames held in a numpy array of shape (frames, height, width, 3) and type uint8; returns a new one."""
    import numpy as np

    a = np.ascontiguousarray(frames)
    if a.dtype != np.uint8 or a.ndim != 4 or a.shape[3] != 3:
        raise ValueError(f"expected uint8 frames of shape (frames, height, width, 3), not {a.dtype} {a.shape}")
    return np.frombuffer(_native.fix(a.tobytes(), a.shape[2], a.shape[1]), np.uint8).reshape(a.shape).copy()
