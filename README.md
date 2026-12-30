# DecSIG

DecSIG identifies HF signals and decodes them. It measures a signal, names it,
shows its symbols at 60 Hz and decodes it.

> **Work in progress.** Inputs: files, sound card (audio, IF or I/Q) and KiwiSDR.
> There is no release yet.

62 modes have a test, a decoder and a mode card:

- General: CW, RTTY, PSK31, FT8, SITOR-A, SITOR-B, DSC, HFDL, WEFAX, DRM, packet radio
  (300 and 1200 Bd).
- Military: 2G, 3G and 4G ALE, STANAG 4285, 4415, 4529 and 4539, MIL-STD-188-110
  (serial, 16-tone and 39-tone), Link-11 (CLEW and SLEW).
- CIS, phase modulation: CIS-12, 16, 20, 45, 60, 93, 112, 128, 1200, 3000 and OFDM-121.
- CIS, tones: CIS-11, 14, 36-50, 40.5, 50-50, 81-81, 3x144 VFT, 3xBaudot VFT, MFSK-11,
  16 (XPB), 20 (XPA), 21-13 and 68, CROWD36.
- FSK teleprinters: ARQ-E, ARQ-E3, ARQ-N, ARQ-M2, ARQ-M4, ARQ6, POL-ARQ, SI-FEC,
  SWED-ARQ and asynchronous links.

DecSIG also gives the baud, the shift and the bits of an unknown two-tone FSK signal.
The [test results](docs/RESULTS.md) show which names are proved on real recordings.

## Use

```
cargo run --release -p decsig-gui
cargo run --release -p decsig-cli -- identify recording.mp3
```

- Select "Sound card", the input device and the type of signal, then "Start".
- Select "KiwiSDR", then a receiver in the list. The list shows only receivers whose
  owners permit apps.
- Click a signal on the waterfall to select it, or drag to make a box. Drag an edge of the
  box to change it, and drag its top bar to move it. "Auto" finds the signal again.
- Turn the wheel on the waterfall to zoom.
- "Monitor" plays the band-pass filter of the decoder. Right click it to select the sound
  output.
- "Stop" stops the file, the sound card or the receiver.
- "History" in the DECODER panel shows the earlier messages.
- Select a code in the DECODER panel to read raw bits: ASCII, ITA1, ITA2, MTK-2,
  CCIR 476, hex or binary. "Auto" finds the correct code, start bit, bit order and
  polarity. "Find strings" lists each readable string.
- "Auto" also unpacks e-mails that an HF mail link sends as gzip data.
- The dashed lines show where the frame and the baud of the named mode must be.

To make the portable Windows files in `exe`, run `scripts/build-portable.ps1`.

## Documents

- [Design and plan](docs/DESIGN.md)
- [Test results](docs/RESULTS.md)

The mode data and samples are from the
[Signal Identification Wiki](https://www.sigidwiki.com/).

If this software is useful to you, please think about a
[donation through PayPal](https://www.paypal.me/Arclamp).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE). The HFDL sequences follow
[dumphfdl](https://github.com/szpajder/dumphfdl) (GPL-3.0-or-later). The FT8
tables and message format follow [ft8_lib](https://github.com/kgoba/ft8_lib)
(MIT). The military modem modes follow MIL-STD-188-110C and are checked
against [gr-digitalhf](https://github.com/ohleck/gr-digitalhf) (GPL-3.0-or-later). 3G ALE
follows MIL-STD-188-141B. 4G ALE follows MIL-STD-188-141D and is checked against
[hermes-radio-daemon](https://github.com/Rhizomatica/hermes-radio-daemon) (GPL-3.0-or-later). The DRM receiver is the core of
[DecDRM](https://github.com/CasualArclamp/DecDRM) (GPL-2.0-or-later). The Link-11 SLEW
sequence is from the [i56578-swl blog](https://i56578-swl.blogspot.com/).
