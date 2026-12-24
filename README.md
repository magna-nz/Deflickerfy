<div align="center">
  <img src="docs/mark.svg" alt="Deflickerfy mark" width="104" />
  <h1>Deflickerfy</h1>
  <p><strong>Removes LED flicker and rolling bands from video. Free, and everything stays on your computer.</strong></p>
  <p>
    <a href="https://github.com/magna-nz/Deflickerfy/actions/workflows/ci.yml"><img src="https://github.com/magna-nz/Deflickerfy/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" /></a>
    <a href="https://github.com/magna-nz/Deflickerfy/releases/latest"><img src="https://img.shields.io/github/v/release/magna-nz/Deflickerfy?label=release" alt="Release" /></a>
    <a href="https://magna-nz.github.io/Deflickerfy/#install"><img src="https://img.shields.io/badge/runs%20on-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-3E5470" alt="Runs on macOS, Windows and Linux" /></a>
    <a href="https://magna-nz.github.io/Deflickerfy/#python"><img src="https://img.shields.io/badge/Python-3.9%2B-3776AB" alt="Python 3.9+" /></a>
    <a href="https://wgpu.rs"><img src="https://img.shields.io/badge/Rust%20%2B%20WGSL-B7410E" alt="Rust and WGSL" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="MIT License" /></a>
  </p>
  <p><a href="https://magna-nz.github.io/Deflickerfy/">Documentation</a> · <a href="https://magna-nz.github.io/Deflickerfy/how-it-works.html">How it works</a></p>
</div>

<br />

<div align="center">
  <img src="docs/web.jpg" alt="The Deflickerfy page in a browser: a cafe with dark bands left of a divider and even light on the right, with two chosen parts marked above the timeline" width="820" />
  <br /><br />
  <img src="docs/hallway.gif" alt="A hallway with black bands rolling over it, and the same hallway without them" width="820" />
  <br /><br />
  <img src="docs/pan.gif" alt="A camera drifting through a cafe with soft bands, and the same cafe without them" width="820" />
  <br />
  <sub>Top: <code>deflickerfy web</code>. Hallway: real flicker. Cafe: simulated on a real photo. <a href="samples/README.md">Credits</a>.</sub>
</div>

## Install

### 1. Mac app

1. Download [Deflickerfy.dmg](https://github.com/magna-nz/Deflickerfy/releases/latest/download/Deflickerfy.dmg), open it, and drag Deflickerfy to Applications.
2. Open it. The first time, macOS blocks it because it has no certificate from Apple: allow it in **System Settings → Privacy & Security → Open Anyway**.
3. Drop a video on the window.

### 2. Command line

For macOS, Windows and Linux. It needs [ffmpeg](https://ffmpeg.org): `brew install ffmpeg`, `winget install ffmpeg` or `sudo apt install ffmpeg`.

On a Mac with Apple silicon, download it and give it a video:

```sh
curl -L https://github.com/magna-nz/Deflickerfy/releases/latest/download/deflickerfy-macos-arm64.tar.gz | tar xz
./deflickerfy clip.mp4      # writes clip-deflickered.mp4 next to it
```

For Windows, Linux and Intel Macs, get the file from the [latest release](https://github.com/magna-nz/Deflickerfy/releases/latest) and unpack it.

### 3. pip

For Python 3.9 and newer. It brings its own ffmpeg, and gives you the same command and a Python module:

```sh
pip install deflickerfy
deflickerfy clip.mp4
```

To build it from source, see the [docs](https://magna-nz.github.io/Deflickerfy/#install).

## Use

```sh
deflickerfy clip.mp4                                         # writes clip-deflickered.mp4 next to it
deflickerfy *.mov                                            # as many as you like
deflickerfy clip.mp4 --compare --start 1:30 --duration 5     # try 5 seconds, original and result side by side
deflickerfy clip.mov --codec prores                          # for editing
```

(`./deflickerfy` if you downloaded the command and have not put it on your PATH.) All options: `deflickerfy --help`, or the [docs](https://magna-nz.github.io/Deflickerfy/#options).

### Keep flicker that belongs there

A strobe, lightning, a neon sign: name the parts to correct, and the rest stays as it is.

```sh
deflickerfy party.mp4 --only 0:05-0:12,1:30-1:45             # correct only these two parts
deflickerfy party.mp4 --only "[0:05-0:12, 1:30-1:45]"        # the same, written as a list
deflickerfy party.mp4 --only 0-0:20,0:31-                    # everything but a strobe from 0:20 to 0:31
```

### In the browser

```sh
deflickerfy web
```

Opens a page that runs on your own computer: drop videos on it, compare, download. Nothing is uploaded.

To keep a strobe, choose **Some parts** and drag the ends of each part above the timeline:

<div align="center">
  <img src="docs/web-parts.jpg" alt="The Deflickerfy page with Some parts chosen: two parts are marked above the timeline, with a gap between them, and listed with their times" width="820" />
</div>

### From Python

```python
import deflickerfy

deflickerfy.clean("clip.mp4")                                # a file
deflickerfy.clean("party.mp4", only=[(5, 12), (90, 105)])    # only these parts, in seconds
fixed = deflickerfy.fix(frames)                              # a numpy array: frames x height x width x 3, uint8
```

## Try it on a sample

```sh
samples/fetch.sh
deflickerfy samples/data/hallway.mp4 --compare
```

## License

MIT. The sample videos and the GIFs made from them have [their own licences](samples/README.md).
