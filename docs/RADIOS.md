# SDR receivers

Select "Radio" in the window, then the receiver, then "Start". The panel shows the controls of
that receiver. DecSIG keeps the settings.

- The band strip shows all that the receiver gets. The green box is the channel of the decoder.
- Click or drag in the strip to tune. Turn the wheel to zoom.
- Drag with the right button to move the band: the receiver gets a new centre. The green box
  keeps its frequency while it is inside the band. The RX-888 always gives the full band, thus
  only a zoomed view moves.
- Use the frequency display for an exact frequency.
- The coloured row shows the names of the bands (ITU table, amateur bands at their widest).
- Auto prefers a signal from 2.5 kHz below to 3 kHz above the dial. With no signal there, it
  takes the strongest one in the channel.
- A new rate or width starts the receiver again.

The command line can use the receivers too:

```
decsig radio                                  the receivers, and which ones are connected
decsig radio rtlsdr --khz 8957
decsig radio rx888 --khz 3826 --file SDDC_FX3.img
decsig radio airspy --khz 7100 --converter 120
decsig radio rtltcp --address 192.168.1.10:1234 --khz 8957
```

| Receiver | HF reception | Test with real hardware |
|---|---|---|
| RTL-SDR Blog V4, V4L | Internal up-converter | V4: yes, see below |
| RTL-SDR Blog V3, others | Direct sampling, Q input, below 24 MHz | No |
| RX-888, RX-888 MkII | 0 to 32 MHz at one time | No |
| Airspy HF+ | Direct | No |
| Airspy R2, Mini, HydraSDR | Needs an up-converter | No (driver from DecDAB) |
| HackRF | From 1 MHz | No (driver from DecDAB) |
| SDRplay RSP | Direct, needs the SDRplay API | No (driver from DecDAB) |
| rtl_tcp server | As the RTL-SDR | Simulated server only |
| SDR++ server | As its receiver | Simulated server only |

- DecSIG never switches the antenna power (bias tee) on.
- On Windows, the USB receivers need the WinUSB driver (Zadig). The SDRplay does not.
- The RX-888 needs USB 3. At 64 MS/s, signals from 32 to 64 MHz can also show in the HF band,
  because the filter of the receiver ends near 60 MHz.

## Test of the RTL-SDR Blog V4

- Date: 2026-12-31, on Windows, at 2.048 and 2.4 MS/s, with no lost blocks.
- The V4 refuses a write that is the first USB request after about 250 ms. It is good again after
  one read. DecSIG does this read and sends the write again. The librtlsdr of SDR++ shows the same
  fault on this computer.
- With an HF antenna in Australia at 05:20 UTC, about 22 seconds on each channel:

| Channel | Result |
|---|---|
| 14074, 21074 kHz | FT8, proved, with messages from Japan, Australia and New Zealand |
| 13351, 17916 kHz | HFDL, proved, with messages of the Auckland ground station and aircraft |
| 1008 kHz | An AM carrier, measured 10 Hz low with no correction |

## RX-888 firmware

The RX-888 has no program when it starts. The program file contains parts of the Cypress FX3 SDK,
and its licence does not agree with the GPL. Thus DecSIG does not contain the file, and the user
selects it:

- All models: `SDDC_FX3.img` from the project `ik1xpv/ExtIO_sddc`.
- MkII only: the image of the project `ringof/rx888-firmware`.

DecSIG checks the structure and the check sum of the file before it sends it.

## The wide channel filter

One FFT with bins of about 250 Hz makes the band view and the channel for the decoder
(overlap-save). A second channel needs only one more small FFT, thus 8 channels are possible later.
Measured on a Ryzen 7 9800X3D with a channel of 192 kHz:

| Input | Load of one core |
|---|---|
| 128 MS/s, real | 21 % |
| 64 MS/s, real (RX-888) | 12 % |
| 10 MS/s, I/Q | 2.3 % |
| 2 MS/s, I/Q (RTL-SDR) | 0.5 % |

The test band puts a recording between noise and carriers. The Link-22 recording from 3826 kHz has
its name after 3.2 s at 2.048 MS/s I/Q and at 64 MS/s real, with no lost blocks.

## Sources

- RTL-SDR: librtlsdr (GPL-2.0-or-later) and its RTL-SDR Blog version, through DecDAB and DecAero.
- RX-888: ka9q-radio, rx888_stream and ExtIO_sddc. Only the facts, new code.
- Airspy HF+: libairspyhf (BSD). Only the facts, new code.
- SDR++ server: the protocol of SDR++ (GPL-3.0), through DecAero.
