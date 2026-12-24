# Deflickerfy

Removes LED flicker and rolling bands from video. Free, and everything stays on your computer.

![A hallway with black bands rolling over it, and the same hallway without them](https://raw.githubusercontent.com/magna-nz/Deflickerfy/main/docs/hallway.gif)

```sh
pip install deflickerfy
```

```sh
deflickerfy clip.mp4                                         # writes clip-deflickered.mp4 next to it
deflickerfy clip.mp4 --compare --start 1:30 --duration 5     # try 5 seconds, original and result side by side
deflickerfy party.mp4 --only 0:05-0:12,1:30-1:45             # only these parts: a strobe elsewhere stays
deflickerfy web                                              # the same in your browser, on your own computer
```

```python
import deflickerfy

deflickerfy.clean("clip.mp4")          # a file
fixed = deflickerfy.fix(frames)        # a numpy array: frames x height x width x 3, uint8
```

It works on the graphics chip (Metal, DirectX 12 or Vulkan) and fetches its own ffmpeg if you have none.

[Documentation](https://magna-nz.github.io/Deflickerfy/) · [How it works](https://magna-nz.github.io/Deflickerfy/how-it-works.html) · [Source](https://github.com/magna-nz/Deflickerfy)
