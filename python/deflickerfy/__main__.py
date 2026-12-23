import os
import signal
import sys

from . import _ffmpeg, _native


def main() -> int:
    # stop at once on ctrl-C, like any other command
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    words = sys.argv[1:]
    if not any(w.split("=")[0] == "--ffmpeg" for w in words) and (found := _ffmpeg()):
        os.environ["DEFLICKERFY_FFMPEG"] = found
    return _native.command(words)


if __name__ == "__main__":
    sys.exit(main())
