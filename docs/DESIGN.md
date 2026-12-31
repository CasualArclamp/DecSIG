# DecSIG design

DecSIG identifies HF signals and decodes them. You click a signal. DecSIG
measures it, gives it a name, shows its symbols at 60 Hz and decodes it.

This document holds the agreed scope, the method and the plan. Change it when
a decision changes.

Each number has one of these labels:

- **decided**: Arclamp selected it in the question round of 2026-12-30.
- **wiki**: from the Signal Identification Wiki, read on 2026-12-30.
- **derived**: the arithmetic is shown.
- **target**: a goal that the tests must confirm.
- **draft**: a first value that a measurement can change.

## 1. Decisions

### Scope

| Item | Decision |
|---|---|
| Main job | Name one signal first. The band scan comes second. |
| Modes | About 60 common modes, from all four groups: military and diplomatic, amateur, marine/aero/weather, radar/broadcast/time |
| Decoding | Identify and decode: all 60 modes, where possible |
| Encrypted or unknown traffic | Bits and frame structure. No attempt to decrypt. |
| Closed modes (VARA, PACTOR II and III) | Name and raw bits |
| No match | Say "unknown", show the parameters, and let the user teach the signal |
| Home | New repo `CasualArclamp/DecSIG`, GPL-3.0-or-later. Private until v0.1. |

### Inputs

| Item | Decision |
|---|---|
| Sources | WAV files (I/Q and audio), KiwiSDR, sound card, SDR hardware, SDR++ server |
| Hardware | RTL-SDR, Airspy HF+ and Airspy, HackRF, HydraSDR |
| Live width | Up to 2.4 MHz |
| Plain audio | Full support for USB and LSB. DecSIG also tests for an inverted sideband. |
| Tuning | Click with automatic centre and edges, and a box in time and frequency |
| Interference | Automatic notch for carriers, and filter edges that the user can drag |

### Identification

| Item | Decision |
|---|---|
| Method | Measurement, plus a small neural network |
| Compute | CPU. The GPU is optional. |
| First answer | After 3 s. The confidence then grows. |
| Worse error | A wrong name. DecSIG says "unknown" when it is not sure. |
| Lowest SNR | -5 dB in 3 kHz for a 3 kHz mode (target) |
| Tuned frequency | A small help only. It can never prove a name. |
| Channel tests | AWGN, the QSB models of ITU-R F.1487, and real clips |
| Training data | Generated signals and real recordings |

### Window

| Item | Decision |
|---|---|
| Constellation | Equalised symbols at 60 Hz, the last N symbols, no fade |
| Modes with no constellation | The panel changes with the mode |
| Multi-carrier modes | All carriers together. Click a carrier to see only that one. |
| Analysis views | Autocorrelation, baud and carrier lines, tone histogram, bit raster |
| Cursors | On all views |
| Result list | The top name with a confidence bar, and four others with reasons |
| Mode card | Reference waterfall, reference audio, description and users |
| Channels | Up to 8 VFOs |
| Band scan | Labels on the waterfall, and a list that the user can sort |
| Audio | The filtered signal, in USB, LSB, AM and CW |
| Save | An I/Q clip and a report |
| Layout | Arclamp selects one of five mockups |

### Library, build and work

| Item | Decision |
|---|---|
| Mode library | TOML, one file for each mode |
| Taught signals | Parameters and a short I/Q clip, in the user's own folder |
| Wiki samples | One 7z database |
| Credit | One general credit to the wiki |
| Other decoders | Read them, then write our own Rust code from the specifications |
| Window layout | Layout 3: all measurement views open. The autocorrelation and the baud view have a line at the expected value of the named mode. |
| Programs | A GUI, and a CLI that writes JSON |
| Systems | Windows and Linux |
| First milestone | 10 modes, end to end |

## 2. Signal path

1. The source gives I/Q or audio.
2. A down-converter for each VFO selects the channel.
3. The notch removes steady carriers.
4. The measurement stage finds the parameters.
5. The network and the library select the candidates.
6. A matched test for each candidate proves or refuses the name.
7. The demodulator of the best candidate gives symbols to the constellation.
8. The decoder gives text, a picture, sound, bits or measurements.

Steps 4 to 6 repeat while the signal continues. The result can thus improve.

### Crates

| Crate | Contents | Start point |
|---|---|---|
| `decsig-dsp` | Files, down-converter, filters, spectra, channel models | `decarq-chan`, QSB |
| `decsig-modes` | A generator, a matched test and a decoder for each mode | New |
| `decsig-radio` | SDR receivers, USB and network ([RADIOS.md](RADIOS.md)) | `decdab-io` |
| `decsig-engine` | Measurement, TOML library, names, live channel, KiwiSDR | `decdrm-kiwi` |
| `decsig-cli`, `decsig-gui` | The two programs | egui, as in DecARQ |

The network, the SDR hardware and the 7z reader get their own crates later.

## 3. Identification

### 3.1 Measurement

| Measurement | Method | What it separates |
|---|---|---|
| Edges, centre, SNR | Power spectrum against the noise floor | The bandwidth class |
| Envelope | Amplitude statistics, on and off times | CW, pulses, constant-envelope FSK |
| Baud | Lines in the spectrum of the envelope and of the delayed product | PSK, QAM and FSK families |
| PSK order | Lines in the spectrum of the 2nd, 4th and 8th power | BPSK, QPSK, 8PSK |
| Tones | Peaks of the instantaneous frequency histogram | Shift, tone count, tone interval |
| Frame period | Autocorrelation | STANAG 4285, STANAG 4529, SITOR-A, DRM |
| Carriers | Regular peaks, and the guard interval correlation | Multi-carrier modes |
| Sweep | A chirp transform | FMCW radars |

### 3.2 Network

The network only sorts the candidates. It cannot give a name.

- Input: a spectrogram, the autocorrelation and the measured values (draft).
- Output: a score for each mode, and a score for "none of these".
- Training: generated signals through the QSB channels, and real clips.
- Signals that the wiki lists as inactive are not in the training set. These library
  entries have `inactive = true`. Their matched tests and decoders stay.
- A recording is in the training set or in the test set, never in both.
- The weights file states which data made it.

### 3.3 Proof

Each mode has a matched test. Examples are a known preamble, a parity rule or
a CRC. A name is **proved** only when this test passes. The window shows three
states:

| State | Condition |
|---|---|
| Proved | The matched test passed |
| Probable | The parameters agree, but the mode has no test or it did not pass yet |
| Unknown | No mode agrees well |

### 3.4 Check of the -5 dB target

STANAG 4285 sends 2400 symbols/s and repeats each 106.66 ms (wiki). Thus one
frame is 2400 × 0.10666 = 256 symbols (derived). The preamble length of 80
symbols was from memory. The real clips confirm it: see [RESULTS.md](RESULTS.md).

- Es/N0 at -5 dB in 3 kHz = -5 + 10 log(3000 / 2400) = -4.0 dB (derived).
- One preamble adds 10 log(80) = 19.0 dB. The result is 15.0 dB (derived).
- 3 s of signal holds 28 frames (derived).

Thus the target is possible for this mode on AWGN. Fading reduces the
margin. Modes with no known sequence need more time or more SNR. The curves
will show the real limit of each mode.

### 3.5 Slow modes

A 3 s answer cannot prove each mode. WSPR sends for about 2 minutes, and JT65
and JT9 for about 1 minute. For these modes DecSIG shows "probable" first,
then "proved" at the end of the transmission.

## 4. The first 60 modes

"Output" is the decoder goal. M1 marks the ten modes of the first milestone.

### Military and diplomatic (22)

| Mode | Modulation (wiki) | Output |
|---|---|---|
| STANAG 4285 (M1) | PSK, 2400 Bd | Error correction (BPSK, QPSK), text if clear |
| MIL-STD-188-110 Serial | PSK, 2400 Bd | Bits and frames, text if clear |
| MIL-STD-188-110 Appendix B 39-Tone | PSK, multi-carrier | Bits |
| STANAG 4415 | PSK, 2750 Hz | Bits |
| STANAG 4481 | FSK or PSK | Bits |
| STANAG 4529 | PSK, 1200 Bd | Bits and frames |
| STANAG 4539 | PSK and QAM, 3 kHz | Bits and frames |
| Link-11 | PSK, multi-carrier, 75 Bd | Frames |
| Automatic Link Establishment (2G ALE) (M1) | MFSK, 125 Bd | Callsigns and text |
| Automatic Link Establishment (3G ALE ARCS) | PSK, 2400 Bd | Burst type and fields |
| CIS-12 | PSK, 120 Bd, multi-carrier | Bits for each carrier |
| CIS-14 | FSK, 96 Bd | Bits and frames |
| CIS-36-50 | FSK, 50 Bd | Bits and frames |
| CIS-50-50 | FSK, 50 Bd | Bits and frames |
| CIS-112 | PSK, OFDM, 22.22 Bd | Bits for each carrier |
| CIS-128 | PSK, OFDM, QAM, 21 Bd | Bits for each carrier |
| CIS-1200 (T-230-1A 'Mahovik') | SDPSK or BPSK, 1200 Bd | Bits and frames |
| CIS-3000 | PSK, 3000 Bd | Bits |
| CIS MFSK-20 XPA | MFSK, 10 or 20 Bd | Tone sequence |
| Chinese 4+4 | PSK, multi-carrier | Bits for each carrier |
| Chinese 30-tone OFDM modem | BPSK or QPSK, OFDM | Bits for each carrier |
| Russian Intelligence 200bd 1000Hz FSK (F06) | FSK, 200 Bd | Bits and frames |

### Amateur (20)

| Mode | Modulation (wiki) | Output |
|---|---|---|
| Morse Code (CW) (M1) | OOK | Text |
| Radio Teletype (RTTY) (M1) | FSK, 45.45 to 200 Bd | Text |
| Phase Shift Keying (PSK) (M1) | PSK, 31 Hz and wider | Text |
| FT8 (M1) | 8-FSK, 50 Hz | Messages |
| FT4 | 4FSK, 83.3 Hz | Messages |
| JS8 | GFSK, 50 Hz | Messages |
| WSPR | MFSK, 6 Hz | Messages |
| JT65 | MFSK | Messages |
| JT9 | MFSK | Messages |
| Olivia | MFSK | Text |
| Contestia | MFSK | Text |
| Multi Frequency Shift Keying (MFSK) | MFSK | Text |
| DominoEX | IFK | Text |
| THOR | IFK | Text |
| MT63 | PSK, OFDM | Text |
| Hellschreiber | OOK, FSK, MSK | Text picture |
| Slow-Scan Television (SSTV) | FM | Picture |
| PACKET | FSK, 300 Bd | AX.25 frames |
| ROS | DSSS | Bits |
| VARA HF | FSK, PSK, QAM | Raw bits |

### Marine, aero and weather (9)

| Mode | Modulation (wiki) | Output |
|---|---|---|
| SITOR-A | FSK, 100 Bd | Text |
| SITOR-B (M1) | FSK | Text |
| GMDSS Digital Selective Calling (M1) | FSK | Calls |
| CCIR 493-4 Selcall | FSK, 100 Bd | Calls |
| High Frequency Data Link (HFDL) (M1) | PSK, 1800 Bd | Messages |
| WEFAX (M1) | FM | Picture |
| PACTOR I | FSK, 200 Bd | Text |
| PACTOR II | PSK, 450 Hz | Raw bits |
| PACTOR III | PSK, 400 to 2400 Hz | Raw bits |

### Radar, broadcast and time (9)

| Mode | Modulation (wiki) | Output |
|---|---|---|
| Amplitude Modulation (AM) | AM | Sound |
| Single Sideband Voice | SSB | Sound |
| Digital Radio Mondiale (DRM) | QAM, OFDM | Sound and text, with DecDRM |
| CHU | OOK and FSK, 300 Bd | Time |
| RWM | OOK | Time marks |
| CODAR | Interrupted linear FM, 50 kHz | Sweep rate, width, repeat rate |
| 29B6 'Kontayner' OTH Radar | Pulsed | Pulse rate and width |
| PLUTO II OTH Radar | FMCW | Sweep rate and width |
| SuperDARN | PPM, 6 kHz | Pulse sequence |

A KiwiSDR channel is about 12 kHz wide. The wide radars thus need a recording
or SDR hardware.

A decoder shows the content only when the specification is public and the
traffic is clear.

## 5. The 60 Hz constellation

- The panel draws at 60 Hz, locked to the display.
- The points are equalised symbols, never raw I/Q.
- Each point is about 1.2 physical pixels wide.
- The panel keeps the last N symbols. N is 2000 at the start, and the user can
  set 100 to 6000 (draft).
- The engine gives symbols to the window in the order and at the rate that
  they arrived. A Kiwi sends its samples in blocks. Without this step the
  points would come in jumps.
- 2400 Bd gives 40 new symbols for each frame. 31.25 Bd gives about one new
  symbol for each two frames (derived).

At 2400 Bd, 2000 symbols are 0.8 s of signal. At 31.25 Bd, they are 64 s
(derived). Slow modes will thus possibly need a smaller N.

| Mode type | Panel |
|---|---|
| PSK, QAM | Constellation |
| OFDM, multi-tone PSK | All carriers, with a carrier selector |
| FSK, MFSK | Tone levels and eye |
| CW, OOK, pulses | Envelope |
| FMCW | Frequency against time for one sweep |
| AM, SSB, FM pictures | Audio spectrum or picture |

## 6. Wiki samples

- The 268 HF pages name 852 audio files (523 MB) and 1001 pictures (248 MB).
- 263 of the 268 pages have audio.
- `tools/wiki_index.py` makes the list. `tools/wiki_fetch.py` gets the files,
  one each 10 s. This is the crawl delay in the wiki's `robots.txt`.
- The files go into `samples/`, which Git ignores.
- The 7z database is a release file, not a part of the repo. It holds the
  selected clips and pictures, and an index with the uploader of each file.
- Most of the audio is MP3. MP3 changes the phase of a signal, so these clips
  test the names well but the symbol quality less well.

Arclamp works for the wiki and gave permission on 2026-12-30, on the condition
that DecSIG stays open source.

## 7. Tests

Each mode has a generator. The CLI makes these measurements:

- **Name rate**: right, unknown and wrong names against the SNR, for each
  channel.
- **False names**: noise, speech, music and the other modes into each test.
- **Real clips**: the wiki files and our KiwiSDR recordings, with a table of
  right, unknown and wrong names.

| Target | Value |
|---|---|
| Wrong name marked "proved" | Fewer than 1 in 1000 tests (draft) |
| Right name at -5 dB in 3 kHz, AWGN, 10 s | 90 % for the 3 kHz M1 modes (draft) |
| CPU for one VFO with a decoder | Less than 5 % of one core (draft) |

KiwiSDR recordings are 2 minutes maximum, on one receiver at a time.

## 8. Plan

| Step | Contents |
|---|---|
| M1.1 | Workspace, file input, down-converter, CLI |
| M1.2 | Generators and QSB channels for the ten M1 modes |
| M1.3 | Measurement stage, TOML library, matched tests, curves |
| M1.4 | Decoders for the ten modes |
| M1.5 | Window with the selected layout and the 60 Hz constellation |
| M1.6 | KiwiSDR input, test on real clips |
| M2 | The other 50 modes, the network, the teach function |
| | M2 done: MIL-STD-188-110 serial, 16-tone and 39-tone, STANAG 4415, STANAG 4539, CIS-12, sound card input, KiwiSDR list, 3G ALE, Link-11, CIS-1200, CIS-3000, DRM, readers for unknown FSK and PSK, CIS modes, radars, trading links, CLOVER, ALIS, Asian OFDM modes |
| M3 | Sound card, SDR hardware, SDR++ server, 8 VFOs, 7z database |
| M4 | Band scan, Linux build, v0.1 and a public repo |

The network comes after M1. Ten modes do not need it, and M1 makes the
generators that train it.

The ten M1 modes are CW, RTTY, PSK31, FT8, SITOR-B, DSC, 2G ALE, HFDL,
STANAG 4285 and WEFAX.

## 9. Open items

- The notch. M1 has no notch.
- The data packets of 3G ALE BW2. DecSIG gives only their name.
- The code and the CRC of Link-11 SLEW. The sources that were found do not give them.
- A second recording of CIS-3000. Its known sequence comes from one recording.
- STANAG 4285 error correction for 8PSK. BPSK and QPSK have it.
- STANAG 4529 error correction has one confirmed setting: 600 bit/s, short
  interleaver.
- A lower limit for CW, RTTY and WEFAX in fading. See [RESULTS.md](RESULTS.md).
- An Airspy HF+ for a test of the new driver.
- The modulation and frame data of VARA HF, PACTOR II and PACTOR III. The raw
  bits need them.
