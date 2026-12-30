# DecSIG

DecSIG identifies HF signals and decodes them. It measures a signal, names it,
shows its symbols at 60 Hz and decodes it.

> **Work in progress.** Milestone 1 is complete: ten modes, files and KiwiSDR.
> There is no release yet.

Modes: CW, RTTY, PSK31, FT8, SITOR-B, DSC, 2G ALE, HFDL, STANAG 4285,
STANAG 4529 and WEFAX.

## Use

```
cargo run --release -p decsig-gui
cargo run --release -p decsig-cli -- identify recording.mp3
```

- Click a signal on the waterfall to select it. Drag to set the edges.
- Turn the wheel on the waterfall to zoom.
- Select a code in the DECODER panel to read raw bits: ASCII, ITA1, ITA2, MTK-2,
  CCIR 476, hex or binary. "Auto" finds the correct code, start bit, bit order and
  polarity. "Find strings" lists each readable string.
- The dashed lines show where the frame and the baud of the named mode must be.

## Documents

- [Design and plan](docs/DESIGN.md)
- [Test results](docs/RESULTS.md)

The mode data and samples are from the
[Signal Identification Wiki](https://www.sigidwiki.com/).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE). The HFDL sequences follow
[dumphfdl](https://github.com/szpajder/dumphfdl) (GPL-3.0-or-later). The FT8
tables and message format follow [ft8_lib](https://github.com/kgoba/ft8_lib)
(MIT).
