# DecSIG

DecSIG identifies HF signals and decodes them. It measures a signal, names it,
shows its symbols at 60 Hz and decodes it.

[![release](https://img.shields.io/github/v/release/CasualArclamp/DecSIG?logo=github&label=release)](https://github.com/CasualArclamp/DecSIG/releases/latest) [![downloads](https://img.shields.io/github/downloads/CasualArclamp/DecSIG/total?logo=github&label=downloads)](https://github.com/CasualArclamp/DecSIG/releases)

![DecSIG with a 29B6 Kontayner radar](docs/decsig.png)

Inputs: files, sound card (audio, IF or I/Q), KiwiSDR and [SDR receivers](docs/RADIOS.md).

DecSIG names [95 modes](docs/MODES.md):

- Military: 2G, 3G and 4G ALE (with the stations and the messages of 2G calls), ALIS, STANAG, MIL-STD-188-110, Link-11, Link-22,
  XSL (Japanese Slot Machine), Panther-H, Yakhta, Codan, MHF-50 and others.
- CIS: 25 modes with phase modulation or tones.
- Asian modems: CHN 4+4, CHN OFDM-30, Chinese 64-tone MFSK, JPN OFDM-30+1+2, Japan 8-channel FSK.
- FSK teleprinters, SkyOFDM and CLOVER-II, 2000 and 2500.
- Radars: Kontayner, PLUTO II, Foghorn, ROTHR, JORN, SuperDARN and others, with a view of
  the delay and the Doppler shift.
- HF trading links: FMCW, comb and OQPSK.
- Interference: VDSL2 broadband that leaks from telephone lines, with the state of each tone. Solar MPPT noise, with its switching rate.
  Networks over power lines.
- General: CW, RTTY, PSK31, FT8, SITOR, DSC, HFDL (with an aircraft list and a map), WEFAX,
  DRM and packet radio.

DecSIG also reads unknown signals. For PSK, OQPSK and two-tone FSK it gives the baud, the
symbols, the autocorrelation and the bits.

A "proved" name passed a test for a known sequence, frame or rate. A "probable" name can be
wrong. The [test results](docs/RESULTS.md) show the names of real recordings.

## Use

Get the program for Windows or Linux from the
[releases](https://github.com/CasualArclamp/DecSIG/releases). No installation is necessary.

- Select "Sound card", the input device and the type of signal, then "Start".
- Select "KiwiSDR", then a receiver in the list. The list shows only receivers whose
  owners permit apps.
- To tune the KiwiSDR, turn the wheel on a digit of the frequency display. You can also click
  the top or the bottom half of a digit. Right click a digit to set it and all digits on its
  right to zero.
- Click a signal on the waterfall to select it, or drag to make a box. Drag an edge of the
  box to change it, and drag its top bar to move it. "Auto" finds the signal again.
- Turn the wheel on the waterfall to zoom.
- "Monitor" plays the band-pass filter of the decoder. Right click it to select the sound
  output.
- Select "Radio" for an SDR receiver, then "Start". Click the band strip to tune. Turn the wheel
  on the strip to zoom.
- "Stop" stops the file, the sound card or the receiver.
- Weather fax: "Save PNG" above the picture saves all its lines. Use the wheel, a drag or the bar at
  the right to see earlier lines. Double-click the picture to follow the newest line.
- Radar: the bar below the echoes goes back through the last 300 looks. "Moving echoes" removes
  the still echoes and shows what moves.
- "History" in the DECODER panel shows the earlier messages.
- Select a code in the DECODER panel to read raw bits: ASCII, ITA1, ITA2, MTK-2,
  CCIR 476, hex or binary. "Auto" finds the correct code, start bit, bit order and
  polarity. "Find strings" lists each readable string.
- "Auto" also unpacks e-mails that an HF mail link sends as gzip data.
- The dashed lines show where the frame and the baud of the named mode must be.

## Build

Install [Rust](https://rustup.rs), then run:

```
cargo run --release -p decsig-gui
cargo run --release -p decsig-cli -- identify recording.mp3
```

- Linux needs the packages in the [CI file](.github/workflows/ci.yml).
- `scripts/build-portable.ps1` puts the portable Windows files in `exe`.

## Documents

- [Modes](docs/MODES.md)
- [Design and plan](docs/DESIGN.md)
- [SDR receivers](docs/RADIOS.md)
- [Test results](docs/RESULTS.md)

The mode data is from the
[Signal Identification Wiki](https://www.sigidwiki.com/).

If this software is useful to you, please think about a
[donation through PayPal](https://www.paypal.me/Arclamp).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE). The coastline of the
map is [Natural Earth](https://www.naturalearthdata.com) (public domain). The HFDL sequences and message fields follow
[dumphfdl](https://github.com/szpajder/dumphfdl) (GPL-3.0-or-later). The FT8
tables and message format follow [ft8_lib](https://github.com/kgoba/ft8_lib)
(MIT). The military modem modes follow MIL-STD-188-110C and are checked
against [gr-digitalhf](https://github.com/ohleck/gr-digitalhf) (GPL-3.0-or-later). 3G ALE
follows MIL-STD-188-141B. 4G ALE follows MIL-STD-188-141D and is checked against
[hermes-radio-daemon](https://github.com/Rhizomatica/hermes-radio-daemon) (GPL-3.0-or-later). The DRM receiver is the core of
[DecDRM](https://github.com/CasualArclamp/DecDRM) (GPL-2.0-or-later). The Link-11 SLEW
sequence and the data of the Japanese modem are from the
[i56578-swl blog](https://i56578-swl.blogspot.com/). The HomePlug headers follow the
HomePlug Green PHY specification and [gr-plc](https://github.com/roeebar/gr-plc) (GPL-3.0).
