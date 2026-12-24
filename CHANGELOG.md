# Changelog

## Not released yet

- `--only 0:05-0:12,1:30-1:45` corrects just these parts, for flicker that belongs in the video. The page has it as *Some parts*, Python as `only=[(5, 12), (90, 105)]`.
- The page on touch screens: the crosses on the small pictures were drawn far too large.

## 1.0.1

- On PyPI: `pip install deflickerfy`.
- The README and the docs show the three ways to install.
- The program and its results are the same as in 0.2.0.

## 0.2.0

- `deflickerfy web`: the same in your browser, on your own computer. Drop videos on the page, watch, compare, download.
- Windows: stopping halfway could leave an unfinished `.partial` file behind. It no longer does.

## 0.1.0

First version.

- Removes rolling bands (across or upright) and pulsing from video of any length and size.
- A Mac app, a command for macOS, Windows and Linux, and a Python package.
- Side-by-side comparison, trying a part of a video, h264, hevc and ProRes output.
- `--protect-motion`, for things that move by themselves and come out smeared.
- iPhone HDR and rotated video, uneven frame times, sound copied as it is.
