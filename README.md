# DecSIG

DecSIG identifies HF signals and decodes them. It measures a signal, names it,
shows its symbols at 60 Hz and decodes it.

> **Work in progress.** Inputs: files, sound card (audio, IF or I/Q) and KiwiSDR.
> There is no release yet.

Modes: CW, RTTY, PSK31, FT8, SITOR-B, DSC, 2G ALE, HFDL, STANAG 4285,
STANAG 4415, STANAG 4529, STANAG 4539, MIL-STD-188-110 (serial, 16-tone and
39-tone), CIS-12, CIS-1200, CIS-3000, 3G ALE, Link-11 (CLEW and SLEW), DRM and
WEFAX. FSK teleprinter modes: ARQ-E, ARQ-E3, ARQ-N, ARQ-M2, ARQ-M4, POL-ARQ, SI-FEC,
CIS-50-50 and asynchronous links. DecSIG also gives the baud, the shift and the bits of an unknown two-tone FSK
signal.

## Use

```
cargo run --release -p decsig-gui
cargo run --release -p decsig-cli -- identify recording.mp3
```

- Select "Sound card", the input device and the type of signal, then "Start".
- Select "KiwiSDR", then a receiver in the list. The list shows only receivers whose
  owners permit apps.
- Click a signal on the waterfall to select it. Drag to set the edges.
- Turn the wheel on the waterfall to zoom.
- Select a code in the DECODER panel to read raw bits: ASCII, ITA1, ITA2, MTK-2,
  CCIR 476, hex or binary. "Auto" finds the correct code, start bit, bit order and
  polarity. "Find strings" lists each readable string.
- "Auto" also unpacks e-mails that an HF mail link sends as gzip data.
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
(MIT). The military modem modes follow MIL-STD-188-110C and are checked
against [gr-digitalhf](https://github.com/ohleck/gr-digitalhf) (GPL-3.0-or-later). 3G ALE follows MIL-STD-188-141B. The DRM receiver is the core of
[DecDRM](https://github.com/CasualArclamp/DecDRM) (GPL-2.0-or-later). The Link-11 SLEW
sequence is from the [i56578-swl blog](https://i56578-swl.blogspot.com/).
