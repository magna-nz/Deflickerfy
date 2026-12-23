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
  <img src="docs/hallway.gif" alt="A hallway with black bands rolling over it, and the same hallway without them" width="820" />
  <br /><br />
  <img src="docs/pan.gif" alt="A camera drifting through a cafe with soft bands, and the same cafe without them" width="820" />
  <br /><br />
  <img src="docs/grow-light.gif" alt="Plants under a pink grow light with dark upright bands, and the same scene without the bands" width="560" />
  <br />
  <sub>Hallway and grow light: real flicker. Hard, slow bands like the grow light's do not go away completely. Cafe: simulated on a real photo. <a href="samples/README.md">Credits</a>.</sub>
</div>

## Install

### Mac app

Download [Deflickerfy.dmg](https://github.com/magna-nz/Deflickerfy/releases/latest/download/Deflickerfy.dmg), drag it to Applications, and drop a video on it. The first time, macOS blocks it because it has no certificate from Apple: allow it in **System Settings → Privacy & Security → Open Anyway**.

### Command

You need [ffmpeg](https://ffmpeg.org) (macOS: `brew install ffmpeg`, Windows: `winget install ffmpeg`, Linux: your package manager).

macOS (Apple silicon):

```sh
curl -L https://github.com/magna-nz/Deflickerfy/releases/latest/download/deflickerfy-macos-arm64.tar.gz | tar xz
```

Windows and Linux: get the file for your computer from the [latest release](https://github.com/magna-nz/Deflickerfy/releases/latest).

With pip, or from source: see [Install](https://magna-nz.github.io/Deflickerfy/#install).

## Use

```sh
deflickerfy clip.mp4                                         # writes clip-deflickered.mp4 next to it
deflickerfy *.mov                                            # as many as you like
deflickerfy clip.mp4 --compare --start 1:30 --duration 5     # try 5 seconds, original and result side by side
deflickerfy clip.mov --codec prores                          # for editing
```

(`./deflickerfy` if you have not put it on your PATH.) All options: `deflickerfy --help`, or the [docs](https://magna-nz.github.io/Deflickerfy/#options).

### In the browser

```sh
deflickerfy web
```

<img src="docs/web.jpg" alt="The Deflickerfy page: a cafe with dark bands left of a divider and even light on the right" width="820" />

Opens a page that runs on your own computer: drop videos on it, compare, download. Nothing is uploaded. (Newer than version 0.1.0: until the next release, [build it](https://magna-nz.github.io/Deflickerfy/#install).)

### From Python

```python
import deflickerfy

deflickerfy.clean("clip.mp4")          # a file
fixed = deflickerfy.fix(frames)        # a numpy array: frames x height x width x 3, uint8
```

## Try it on a sample

```sh
samples/fetch.sh
deflickerfy samples/data/hallway.mp4 --compare
```

## License

MIT. The sample videos and the GIFs made from them have [their own licences](samples/README.md).
