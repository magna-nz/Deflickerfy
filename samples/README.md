# Sample videos

`samples/fetch.sh` downloads them into `samples/data` from the [samples-v1 release](https://github.com/magna-nz/Deflickerfy/releases/tag/samples-v1) and checks them
against `SHA256SUMS`. The tests in `cli/tests/samples.rs` measure every result against the clean version.

| File | What it is | Made by | Licence |
|---|---|---|---|
| `hallway`, `door`, `cafe`, `counter` | 10 photos in a row under a flickering lamp, and the scene without flicker (`.clean`). Pairs 0338, 0262, 0121 and 0112, scaled to 1280x720 | [BurstDeflicker](https://github.com/qulishen/BurstDeflicker), Lishen Qu and others, NeurIPS 2025 | [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0) |
| `pan` | A camera drifting over the clean `cafe` photo, with simulated bands. Made by `make_pan.py` | as above, changed | Apache 2.0 |
| `grow-light` | 4 seconds of a phone filming under an LED grow light, from [RollingShutterGrowLight.webm](https://commons.wikimedia.org/wiki/File:RollingShutterGrowLight.webm), re-encoded | Justin Ormont | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |

The GIFs in `docs/` are made from these files by `make_gifs.py` and have the same licences: `grow-light.gif` is CC BY-SA 4.0, the others Apache 2.0. `web.jpg` and `web-parts.jpg` show `pan`, `hallway` and a small `grow-light`: CC BY-SA 4.0.

## Adding one

Clips that come out badly are welcome. Only add what you filmed yourself or what has a licence that allows sharing, and say where it is from.
Upload the file to the samples release, add its checksum to `SHA256SUMS`, a line to the table, and a limit to `cli/tests/samples.rs`.
