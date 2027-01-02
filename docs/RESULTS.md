# Test results

Date: 2026-12-31. SNR is in 3 kHz. The tests use the CPU only.

## Name rate

Each value is the number of right names in 10 runs of 10 s. Slow modes get the
time that one message needs. No run gave a wrong name.

AWGN:

| Mode | -5 dB | 0 dB | 5 dB | 10 dB |
|---|---|---|---|---|
| PSK31, FT8, SITOR-B, DSC, 2G ALE, HFDL | 10 | 10 | 10 | 10 |
| STANAG 4285, STANAG 4529 | 10 | 10 | 10 | 10 |
| MIL-STD-188-110 serial, STANAG 4539 | 10 | 10 | 10 | 10 |
| 3G ALE, Link-11 SLEW, Link-22, CIS-1200, CIS-3000 | 10 | 10 | 10 | 10 |
| STANAG 4415 | 7 | 8 | 10 | 10 |
| CIS-12 | 0 | 0 | 10 | 10 |
| Link-11 CLEW | 0 | 0 | 0 | 10 |
| DRM, 10 kHz | 0 | 0 | 0 | 10 |
| MIL-STD-188-110 16-tone and 39-tone | 0 | 0 | 0 | 10 |
| CW | 3 | 10 | 10 | 10 |
| RTTY | 6 | 6 | 6 | 10 |
| WEFAX | 0 | 0 | 6 | 10 |
| ARQ-M4-242, ARQ-M4-342, POL-ARQ | 0 | 10 | 10 | 10 |
| ARQ-E3, asynchronous FSK | 0 | 5 | 10 | 10 |
| ARQ-M2-242, ARQ-M2-342, SI-FEC, ARQ-N | 0 | 0 | 10 | 10 |
| ARQ-E | 0 | 0 | 5 | 10 |
| CIS-50-50 | 0 | 0 | 0 | 10 |
| 4G ALE, SITOR-A, ARQ6-90, ARQ6-98 | 10 | 10 | 10 | 10 |
| SWED-ARQ, packet 300 Bd | 0 | 10 | 10 | 10 |
| Packet 1200 Bd | 0 | 0 | 10 | 10 |
| CIS-20, CIS-45, CIS-60, CIS-93 | 0 | 9 to 10 | 10 | 10 |
| CIS-112, CIS-128, CIS OFDM-121 | 0 | 0 | 10 | 10 |
| CIS-16 | 0 | 0 | 0 | 9 |
| CIS-11 | 9 | 10 | 10 | 10 |
| CIS-14 | 7 | 8 | 8 | 8 |
| CIS-36-50, CIS 3xBaudot VFT | 0 | 10 | 10 | 10 |
| CIS 3x144 VFT | 0 | 0 | 10 | 10 |
| CIS MFSK-20 | 10 | 10 | 10 | 10 |
| CIS MFSK-21-13 | 7 | 10 | 10 | 10 |
| CIS MFSK-16, CIS MFSK-68 | 0 | 8 to 10 | 10 | 10 |
| CROWD36 | 4 | 10 | 10 | 10 |
| CIS MFSK-11 | 0 | 2 | 10 | 10 |
| Chirpsounder, trading comb, CLOVER-II, CLOVER-2000 | 10 | 10 | 10 | 10 |
| CLOVER-2500 | 1 | 10 | 10 | 10 |
| ALIS | - | 10 | 10 | 10 |
| PLUTO II, Kontayner, trading FMCW | 0 | 0 | 10 | 10 |
| SuperDARN | 0 | 2 | 10 | 10 |
| Foghorn | 0 | 0 | 3 | 10 |
| ROTHR | 0 | 5 | 6 | 8 |
| SkyOFDM | 0 | 0 | 10 | 10 |
| CHN 4+4 | 0 | 0 | 0 | 10 |
| CHN OFDM-30 | 0 | 10 | 10 | 10 |

Fading (ITU-R F.1487, mid-latitude, moderate):

| Mode | -5 dB | 0 dB | 5 dB | 10 dB |
|---|---|---|---|---|
| FT8, 2G ALE, STANAG 4285, STANAG 4529 | 10 | 10 | 10 | 10 |
| STANAG 4539 | 10 | 10 | 10 | 10 |
| 3G ALE, Link-11 SLEW, Link-22, CIS-1200, CIS-3000 | 10 | 10 | 10 | 10 |
| Link-11 CLEW | 0 | 0 | 6 | 10 |
| DRM, 10 kHz | 0 | 0 | 0 | 9 |
| MIL-STD-188-110 serial | 9 | 10 | 10 | 10 |
| STANAG 4415 | 7 | 8 | 9 | 10 |
| CIS-12 | 0 | 0 | 10 | 10 |
| MIL-STD-188-110 16-tone | 0 | 0 | 0 | 4 |
| MIL-STD-188-110 39-tone | 0 | 0 | 0 | 3 |
| PSK31 | 7 | 10 | 10 | 10 |
| HFDL | 7 | 10 | 10 | 10 |
| DSC | 1 | 4 | 8 | 10 |
| SITOR-B | 0 | 2 | 7 | 10 |
| CW | 0 | 0 | 5 | 10 |
| RTTY | 0 | 0 | 4 | 6 |
| WEFAX | 0 | 0 | 0 | 5 |
| Asynchronous FSK | 0 | 0 | 2 | 7 |
| ARQ-M4-242, ARQ-M4-342, POL-ARQ | 0 | 0 | 1 to 3 | 4 to 5 |
| ARQ-M2, SI-FEC, ARQ-N, ARQ-E, ARQ-E3 | 0 | 0 | 0 to 1 | 1 to 2 |
| CIS-50-50 | 0 | 0 | 0 | 0 |
| 4G ALE | 10 | 10 | 10 | 10 |
| SITOR-A, ARQ6-98 | 5 to 8 | 8 to 9 | 8 to 9 | 7 to 8 |
| ARQ6-90 | 0 | 0 | 1 | 1 |
| SWED-ARQ | 0 | 2 | 3 | 5 |
| Packet 300 Bd | 0 | 3 | 9 | 10 |
| Packet 1200 Bd | 0 | 0 | 9 | 10 |
| CIS-20, CIS-45 | 0 | 7 to 8 | 10 | 10 |
| CIS-60, CIS-93 | 0 | 3 to 5 | 10 | 10 |
| CIS-112, CIS-128, CIS OFDM-121 | 0 | 0 | 8 to 10 | 10 |
| CIS-16 | 0 | 0 | 0 | 1 |
| CIS-11, CIS-14 | 0 | 0 to 1 | 2 to 3 | 3 to 4 |
| CIS-36-50, CIS 3xBaudot VFT | 0 | 0 | 4 | 8 |
| CIS 3x144 VFT | 0 | 0 | 0 | 7 |
| CIS MFSK-20 | 1 | 10 | 10 | 10 |
| CIS MFSK-21-13 | 0 | 7 | 10 | 10 |
| CIS MFSK-16, CIS MFSK-68 | 0 | 0 to 1 | 10 | 10 |
| CROWD36 | 2 | 5 | 10 | 10 |
| CIS MFSK-11 | 0 | 0 | 0 | 9 |
| CLOVER-II, CLOVER-2000, CLOVER-2500 | - | 9 | 9 to 10 | 10 |
| ALIS | - | 7 | 9 | 9 |
| PLUTO II | - | 0 | 10 | 10 |
| Kontayner, SuperDARN, chirpsounder, trading FMCW and comb | - | - | 10 | 10 |
| ROTHR | - | - | 9 | 10 |
| Foghorn | - | - | 4 | 10 |
| SkyOFDM | - | 0 | 2 | 10 |
| CHN OFDM-30 | - | 1 | 0 | 10 |
| CHN 4+4 | - | 0 | 0 | 7 |

A "-" shows that there was no run.

The curves of the CIS modes are from before the last changes to their rules for radars and
rare tones. CIS-40.5 and CIS 81-81 have no known frame, so their name is never "proved".

CW, RTTY, WEFAX, DRM, the FSK teleprinter modes and the parallel modes do not reach the -5 dB target. SITOR-B and
DSC reach it only without fading. A parallel mode divides its power between its tones,
so each tone is weak. The values of the military
modes, CW and WEFAX are new.

The tests for PSK31, RTTY, SITOR-B and the two STANAG modes changed after these curves.
New runs gave the same values for PSK31, RTTY and SITOR-B in AWGN, and for PSK31 and
the STANAG modes in fading up to 5 dB. The RTTY and SITOR-B values in fading are from
before the change.

## Real clips

The score uses the audio clips of the Signal Identification Wiki that were on
the computer: 852, 30 s maximum of each. 244 clips are "proved":

- The names agree with the wiki names for almost all of these clips.
- One selective call of ITU-R M.493-4 shows as DSC, which uses related symbols.
- Five clips of the Israeli Navy hybrid modem show as MIL-STD-188-110 serial (3),
  16-tone (1) and STANAG 4415 (1). That modem is a changed form of this family.
- One clip of STANAG 4481 PSK shows as STANAG 4285. The sync sequence is the same.
- One clip (Nov 28) shows as Link-11 SLEW with 10 known start sequences. Its file name does
  not confirm it.
- Three clips (4605 kHz, 13.045 MHz unidentified, 6.363 MHz HFXL) agree with CIS-12 or
  STANAG 4539, but their file names do not confirm it.

The score ran for all clips after the radars and the data modes came in. No clip lost its proved name.
163 clips are "probable". This state is not reliable: some of these names are
wrong.

## Radars and sounders

| Name | Rule | Real clips |
|---|---|---|
| 29B6 Kontayner | 10, 40 or 50 sweeps/s with its slope | 7 wiki clips, and a recording on 10512.5 kHz |
| PLUTO II | 12.5, 25 or 50 sweeps/s with its slope | 11 clips |
| Foghorn | Its sweep rates and slope | 7 clips. The 42 Hz clips show as "Radar, FMCW" |
| ROTHR | Its sweep rates and slope | 4 clips |
| SuperDARN | The pulse tables with 7 and 8 pulses | 3 clips. One clip (WAL) has no name |
| Chirpsounder | One straight line of 100 kHz/s | 3 clips of other signals, with a line at 100.0 to 100.4 kHz/s |
| JORN | "Probable" at most | 23 clips. One clip of a different mode (SYS3000 FEC) also shows as JORN |
| Sunflower | "Probable" at most | No clip |
| Radar, FMCW | A sweep that repeats, with no known name | 10 clips, and 13 "probable". Five of the 10 are JORN clips |

- The delay-Doppler view takes the place of the bit raster. It shows the echoes against
  the strongest path. The absolute range is not known.
- No name yet: CODAR, Ghadir, Podsolnukh, one PLUTO II clip and one ionosonde clip.

## Trading links

| Signal | Result |
|---|---|
| 192 kHz wiki clip | OQPSK, 48000 Bd |
| Recording, 10790 kHz | OQPSK, 48000 Bd, symbol SNR 6 dB |
| Recordings, 10850.1 kHz and 10635 kHz | OQPSK, 12000 Bd, 4 ms frame |
| FMCW and comb clips | Proved. Two "oddity" clips have no name |

The reader cannot tell OQPSK from MSK. A strong echo decreases the symbol SNR.

## Unknown PSK

A blind reader finds BPSK, QPSK, 8PSK and OQPSK with no known name. It shows the symbols,
the autocorrelation and the raw bits. The state stays "unknown". The proof is with generated
signals.

## CLOVER, ALIS and OFDM modes

| Mode | Real clips |
|---|---|
| CLOVER-II | 7 clips |
| CLOVER-2000 | 7 of 8. The weak clip has no name |
| CLOVER-2500 | 1 of 1 |
| ALIS | 1 of 1: 56 of 59 blocks have the correct fixed bits |
| CHN 4+4 | 3 of 3 |
| CHN OFDM-30 | 5 of 5 |
| SkyOFDM | 1 of 1. The rule comes from this same clip |
| JPN OFDM-30+1+2 | No recording was available: "probable" at most |

Each CHN OFDM-30 burst starts with four tones, 600 Hz apart, for 0.5 s. They have QPSK with
60 Bd. DecSIG tests this start, so a weak or short burst also gets its name:

- In moderate fading, the results are 3, 10, 10 and 10 of 10 at -5, 0, 5 and 10 dB.
- The start symbols are the same in all bursts of one recording. Two different
  recordings had the same symbols, and the others did not.
- No other clip of the 852 passes the test of the start.
- The pilot is 75 Hz above the highest carrier, or below the lowest one in mirrored audio.

The output of these modes is the name and the symbols, with raw bits for some of them.

## CPU time

The values are for one 16-thread PC, as a part of one core:

| Condition | Before | Now |
|---|---|---|
| Window, no signal | 12.8 % | 0.6 % |
| Window, live file | 557 % | 253 % |
| Command line, noise only | 447 % | 215 % |

The tests share their filters, use at most 6 threads, and do not repeat equal work. All
clips that had a proved name kept it.

## Military PSK modes

| Clip | Setting found | Payload |
|---|---|---|
| MIL-STD-188-110B, QAM 8000 | 32QAM, 8000 bit/s, 18 frames | "QUICK BROWN FOX" test text |
| MIL-STD-188-110A serial | BPSK, 300 bit/s, short | No readable text |
| STANAG 4415 | 75 bit/s, long | Not examined |
| CIS-12, 8 clips | BPSK turns, 120 Bd, 200 Hz spacing | Raw bits |
| 16-tone, 4 clips | QPSK turns, 75 Bd, 110 Hz spacing | Raw bits |
| 39-tone, 1 clip; the others stay "probable" or unknown | QPSK turns, 44.44 Bd, 56.25 Hz spacing | Raw bits |

- All 14 rate and interleaver settings of the serial modem, and 10 settings of
  STANAG 4539, give their text from generated signals.
- A STANAG 4539 signal needs some seconds before its rate is sure. In shorter clips
  DecSIG gives the name, and the constellation set can be wrong.
- The 16-tone and 39-tone modes have no error correction yet. The start phase of the
  39-tone bits is not known, so these bits can be turned by a multiple of 90 degrees.
- The limits of the parallel test come from these same clips. New clips are a better
  proof of them.

## 3G ALE, Link-11, CIS-1200, CIS-3000 and DRM

| Mode | Real clips | Output |
|---|---|---|
| 3G ALE BW0, BW1, BW3, BW4 | BW0, BW3 and BW4 clips agree | Messages or data after error correction |
| 3G ALE BW2 | One clip shows as BW3 | Name only |
| Link-11 SLEW | 4 clips agree (77 % to 100 % of a perfect match) | Raw bits |
| Link-11 CLEW | 3 clips agree | 24-bit words after the parity test |
| CIS-1200 | 3 clips agree | Raw bits |
| CIS-3000 | 1 clip | Raw bits |
| DRM | 2 clips agree (modes A and B) | Mode, bandwidth, service name, language |

- No CRC of a real 3G ALE clip is correct yet. A real BW0 burst has no wrong bit after the
  error correction, but its message is not in MIL-STD-188-141B, so it stays as bits. Only the start sequences and one BW4
  answer agree with the standard. Generated signals give their full messages.
- The known sequence of CIS-3000 comes from the one clip that tests it. This is not an
  independent proof.
- The known symbols of Link-11 SLEW are the scrambler of MIL-STD-188-110. The clips show
  this. No public source that was found gives the error correction.
- The traffic of CIS-1200 and CIS-3000 is encrypted. DecSIG does not decrypt.
- DecSIG does not play DRM audio. [DecDRM](https://github.com/CasualArclamp/DecDRM) does.
- Some Link-11 clips stay without a name.

## FSK teleprinter modes

One reader gives the bits. Then the rule of the characters names the system. The wiki
clips gave these results:

| Mode | Clips proved | Output |
|---|---|---|
| ARQ-M2-242, ARQ-M2-342, ARQ-M4-242, ARQ-M4-342 | 1 of 1 each | Text of each channel (ITA3) |
| SI-FEC | 1 of 1 | Readable text (ITA3) |
| POL-ARQ | 3 of 4, the idle clip is "probable" | Readable text (CCIR 476) |
| ARQ-E3 | 3 of 4 | Idle or short text |
| ARQ-N | 1 of 1 | Raw bits |
| CIS-50-50 | 1 of 1 | Letters without clear text |
| Asynchronous FSK (ASCII, Bulgarian ASCII, CIS-11) | 4 | Bits, Auto finds ASCII text |

- ARQ-E uses the same rule as ARQ-N with one inverted character in a cycle. No real clip
  confirms it.
- RUM-FEC, STANAG 4481 FSK, HNG-FEC, FEC-A, Datawell buoys and North Korean FSK 600 are
  only "probable": the baud, the shift and the bit period agree, but there is no proof.
- These clips have no name yet: SI-ARQ, HC-ARQ, DUP-ARQ, RAC-ARQ and TT2300.
- One Russian clip (VEZHA) shows as HNG-FEC, "probable". This is probably wrong.
- Fading stops the FSK reader. Its tone filters have no equaliser.

## CIS modes

The values are from the wiki and from measurements on its clips. DecSIG shows the symbols,
the tone numbers or the bits. The content has no public description, so there is no text.

| Mode | Real clips | Proof |
|---|---|---|
| CIS-16, CIS-20, CIS-45, CIS-93 | All "proved" | Guard time, speed and carriers |
| CIS-60 | Traffic "proved", idle has no name | Guard time, speed and carriers |
| CIS-112, CIS-128, CIS OFDM-121 | All "proved" | Guard time, speed and carriers |
| CIS-11, CIS-14 | All "proved" | A fixed bit in each 11 or 14 bits |
| CIS 3x144 VFT | 2 of 2 | Three channels with the same clock |
| CIS 3xBaudot VFT | 1 clip, only its first 20 s | Three channels with the same clock |
| CIS MFSK-16 (XPB), MFSK-20 (XPA), MFSK-21-13, CROWD36 | All "proved" | Tone grid and clock |
| CIS MFSK-11 | 1 "proved", 1 "probable" | Tone grid and clock |
| CIS-36-50 | 1 of 3, near the limit | Four ones in each 7 bits |
| CIS-40.5, CIS 81-81 | "Probable" | Speed and shift only |
| CIS MFSK-68 | Not confirmed, 2 clips have no name | Tone grid and clock |

- No name yet: CIS-48, CIS-300, CIS-1280, CIS 3x100 VFT, the Russian diplomatic VFT PSK
  and CIS-5275.
- CIS FTM-4 is wider than the 12 kHz channel of DecSIG.
- The wiki marks CIS-11, 14, 16, 40.5, 300, 1280, 81-81 and the three VFT modes as
  inactive.

## 4G ALE

The two real clips (Deep and Fast) are "proved". 192 coded bits agree with the standard,
but the check at the end does not. The content of these calls is probably protected.

## Unknown FSK

A two-tone signal without a name gives its baud, shift, repeat period and bits. The test
uses generated signals of 50 to 600 Bd. 13 wiki clips have their speed in the file name:

- 9 clips give this speed, with an error below 0.5 %.
- Two clips (800 and 1000 Bd) give nothing.
- Two clips show a wrong "probable" name (RTTY and 2G ALE).

## STANAG 4285

The real clips confirm these items:

- The frame of 256 symbols, the 80-symbol sync sequence and the scrambler.
- The interleaver: 32 rows, with bit n in row 9n mod 32.
- The delay step of 24 turns for QPSK with the long interleaver.
- The code: rate 1/2, K = 7.

| Clip | Setting found | Payload |
|---|---|---|
| STANAG 4285, 5758.6 kHz | QPSK, 1200 bit/s, long | Looks random, probably encrypted |
| STANAG 4285, idle | BPSK, 600 bit/s, short | All zeros |
| STANAG 4529, coded | BPSK, 600 bit/s, short | No readable text, starts with zeros |
| STANAG 4529, not coded | QPSK, no code | Clear ASCII test text |

The idle clip does not prove its interleaver, because all its bits are equal.
The slow rates (300, 150 and 75 bit/s) have no test.

## HF mail over MIL-STD-188-110

A recording of a link (238 s, 2G ALE, then MIL-STD-188-110 and STANAG 4415) gave these
results:

- With all of a message in the input, DecSIG reads the two long messages. They hold e-mails as gzip data, and Auto shows their
  text. gzip is a compression, so this is not decryption.
- The two e-mails have errors, so the check of the text fails. The text up to the first
  error is correct.
- In a live run, the second e-mail is readable from some start times only. A fade near
  its start makes about 20 wrong bits, and gzip cannot continue after them.
- DecSIG reads five control packets. One burst with 0 dB SNR stays without data.
- The bit mapping at 75 bit/s was wrong before. The generator had the same fault, so only
  the real signal showed it.

## Automatic text format

Auto tries ASCII (7 and 8 bit), ITA1, ITA2, CCIR 476 and MTK-2. For each code it
tries:

- each start bit, the two bit orders and the two polarities
- synchronous characters, start and stop bits, and a parity or second stop bit
- normal and differential bits.

It selects the format with the most evidence for text, and shows its name.

- It finds a test sentence between random bits with each code and format.
- It finds the format of text with gaps between the words and of differential text.
- It finds nothing in 12 sets of 20,000 random bits or in 6 idle patterns.
- On the real STANAG 4529 clip with no code, it finds ASCII, 8 bit, start + stop.

Test loops have RY, SG and rows of numbers, which are rare in usual text. A list of such
words helps to select the code. On a live STANAG 4285 signal of the French Navy, Auto now
stays on ITA2 and reads the full loop ("ALL DE FUE"). ITA1 won before this change.

The statistics are for English and Russian text. MTK-2 text with only one shift
to Cyrillic can show as ITA2 in Latin letters. Auto does not decrypt.

## Live

The recording above, at normal speed:

| Change | Before | Now |
|---|---|---|
| 2G ALE to MIL-STD-188-110 (starts at about 23.5 s) | 26.3 s | 25.1 to 25.7 s |
| STANAG 4415 to MIL-STD-188-110 (starts at about 15 s) | No change | 18.4 s |
| 2G ALE stops | No change | "Unknown" after 4 to 7 s |

Before, the old name stayed in many cases until its signal left the 18 s window. A
generated STANAG 4285 signal after 2G ALE gets its name in 1.3 s.

- Sound card, through a virtual cable: RTTY as mono audio, and STANAG 4539 as I/Q at
  9 kHz from the centre. The two gave their text. No real receiver was used.
- KiwiSDR, 8937 kHz: an HFDL aircraft message with a correct check sum.
- KiwiSDR, 8453 kHz: STANAG 4285, "probable".
- The window draws at about 60 Hz. It used 0.6 of one CPU core and 200 MB.

## The aircraft of HFDL

While the signal is HFDL, a map and a list of aircraft take the place of the autocorrelation,
the baud lines and the bit raster. They go away when DecSIG proves a different mode, when the
receiver tunes to a new frequency, or after five minutes with no HFDL signal.

- The list joins the messages of one aircraft: flight, registration, ICAO address, position,
  age, ground station and last message. A dash or an empty field was not in a message.
- The number of an aircraft (for example "no. 186") is only good with one ground station.
- The map shows the ground stations and each aircraft that sent a position. Turn the wheel to
  zoom, drag to move, and double click to show all aircraft again.
- DecSIG uses only data units with a correct check sum.

Results:

- Wiki clip, 300 bit/s: flight SU0107 at 55.85 N 33.76 E, near Moscow.
- RTL-SDR Blog V4, 17916 kHz, eight minutes, 31 December 2026: 13 aircraft through Auckland.
  Three sent a position. Most aircraft do not send one.

## The contents of ALE calls

DecSIG joins the 2G ALE words into the fields of a call (MIL-STD-188-141C, Appendix A):

- The called stations: one station, a group, or all stations.
- The calling station, and if it accepts an answer.
- Text messages (AMD) and data text messages (DTM). The mark `···` shows a lost word.
- The link quality, time, frequency, power, modem and other command words.
- The 16-bit check sum of the message, when no word is lost.

A lost word gets a second look at its place on the word clock. The standard permits only a
few values there, so the second look can accept more wrong bits. The history keeps the
fields only, not the single words.

| Recording | Result |
|---|---|
| Wiki clip `2G_ALEaudio` | To USMANQ7, a data text message of 73 characters with a correct check sum, from SHAEENQ2 |
| Wiki clip `BR_6028_mid_ALE` | To JCN, link quality word, from RFN |
| A recording of a link (2G ALE, then MIL-STD-188-110) | Calls between BE3 and KA4 with their link quality |

For 3G ALE, DecSIG shows the traffic messages (BW1), the packet place and text (BW3), and
the meaning of the handshake commands and of the answers (BW4). Only generated signals
prove these fields. The data of a BW2 burst is not decoded.

An ALE signal could get the name "CIS MFSK-11" in the first seconds, because the tone
distance and the speed are the same. The 11-tone name now needs more than 8 tones.

## The Auto box on wide signals

An echo can cut the spectrum of a wide trading link. The "Auto" box then took one part of
the signal, and the name became "unknown". DecSIG now keeps the band of a proved wide
signal and tests it first. In three recordings of trading links, the number of changes to
"unknown" went from 27 to 1. The last one is the first look, before the signal has a name.

## Link-22

One real recording tests this mode: 82 s from 3826.0 kHz USB. DecSIG gives the name
"Link-22", and each burst has 15 frames.

- A burst has a preamble of 203 symbols and 15 frames of 270 symbols. The sum is 1.772 s,
  which agrees with the measured length.
- The known symbols come from this same recording. This is not an independent proof. They
  were equal in the 9 bursts that were compared.
- The frame layout agrees with the
  [I-56578 analysis](https://i56578-swl.blogspot.com/2018/06/tdma-waveforms-stanag-4539-annex-d-and.html)
  of the Link-22 waveforms.
- DecSIG reads the layout with four sections in a frame only. The layouts with 1, 3 and 8
  sections have no name yet.
- The output is raw bits. DecSIG does not decrypt.

## VDSL2 leakage

The signal came from an RTL-SDR Blog V4 with an HF antenna. A block of noise went from 9.149
to 11.96 MHz.

| Property | Measured | VDSL2 |
| --- | --- | --- |
| Distance of the tones | 4312.2 and 4312.7 Hz | 4312.5 Hz |
| Symbol rate | 3999.9 Bd | 4000 Bd |
| Superframe | 257 symbols | 257 symbols |

- A proof needs the guard time at 4000 Bd, and a sync symbol that comes again each 257 symbols.
- Three clips from the block get the name. A clip below the block does not.
- Live on 9152 kHz, each look gave the name. DecSIG showed tones 2118, 2120 and 2121 as off.
- Six other I/Q recordings (STANAG 4285, trading links and a radar) keep their correct names.
- Most tones have four points. DecSIG shows the raw bits of one tone, one superframe in a row.
- DecSIG does not decode the traffic. The line can belong to a different person.
- A separate script made a map from 0.2 to 17.3 MHz. Tones 2119 to 2773 (9.138 to 11.959 MHz)
  are clear: 449 have four points and 160 have two points. 29 tones near 10.5 MHz are off,
  because the received level has a dip there.
- The same symbol rate is weak near 5.0 MHz, which is the other upstream band.
- One line only was available. Lines with other settings had no test.

## XSL and more military modes

Nine modes, tested on the wiki clips and on generated signals.

| Mode | Proof | Real clips with the correct name |
| --- | --- | --- |
| Japanese Slot Machine (XSL) | 28 known symbols in each frame of 140 | 4 |
| STANAG 5069 | 32 known symbols in each frame of 288 | 1 |
| Panther-H | A burst layout with parts that repeat | 3 |
| 16-tone modem, 112.5 Hz | 16 tones, and the distance between them | 3 |
| Japan 8-channel FSK | Two copies of each bit, and two halves that are opposite | 2 |
| Yakhta T-219 | A shift register rule with 52 stages | 2 |
| Russian 20 Bd, 7 kHz FSK | A sequence of 255 bits | 2 |
| Chinese 64-tone MFSK | The tone distance and the speed | 2 |
| Saab Grintek MHF-50 | The tone distance and the speed | 2 |

Number of correct names in 6 runs of generated signals. No run gave a wrong name.

| Mode | Noise: -5, 0, 5, 10 dB | Moderate fading: -5, 0, 5, 10 dB |
| --- | --- | --- |
| XSL | 1, 6, 6, 6 | 0, 3, 4, 5 |
| STANAG 5069 | 0, 6, 6, 6 | 0, 0, 3, 6 |
| Panther-H | 6, 6, 6, 6 | 2, 6, 6, 6 |
| 16-tone modem, 112.5 Hz | 0, 0, 0, 6 | 0, 0, 0, 6 |
| Japan 8-channel FSK | 0, 6, 6, 6 | 0, 1, 6, 6 |
| Yakhta T-219 | 6, 6, 6, 6 | 0, 2, 4, 6 |
| Russian 20 Bd, 7 kHz FSK | 6, 6, 6, 6 | 6, 6, 6, 6 |
| Chinese 64-tone MFSK | 0, 6, 6, 6 | 0, 2, 6, 6 |
| MHF-50 | 0, 6, 6, 6 | 0, 0, 6, 6 |

- The known symbols and the layouts come from the same clips. This is not an independent proof.
- Two clips with the label "MIL-STD-188-110 16-tone" have tones 112.5 Hz apart, not 110 Hz.
  They now get the name of the 112.5 Hz modem.
- DecSIG reads only the 3 kHz form of STANAG 5069. The clip is a generated signal.
- The output is raw bits. DecSIG does not decrypt.
- Mains hum no longer gives false text. A short pattern that repeats is not text.

## Weather fax picture

The window puts the left edge of a chart in its place:

- The phasing signal before a chart gives the exact edge.
- After a late start, the edge is the middle of the widest white margin. This needs 200 lines,
  which is 100 seconds at 120 lines a minute.

The check used one recording of 10 minutes with a full chart. The margin was 2 to 7 points of
900 from the phasing signal. A chart with no margin can get a wrong edge.

The picture uses the proportions of index of cooperation 576, the usual value.

The white pulse of the phasing signal fills less than 5 % of a line. The name must stay during
that signal, or the exact edge is lost:

- The level measurement uses the 2 % and 98 % limits when the 5 % limits are too near together.
- A running mean of one second goes away before the test of the line repeats.
- A time signal with ticks also repeats each second. It is silent around each tick, so its lowest
  level in a line is 0.11 of the usual level. The fax clips have 0.92 or more.

The live engine cuts the signal into windows, and a window can start at any time. Each line now
goes to its place from its exact time, so the picture does not jump to the side between windows.

The PNG file has one pixel line for each line of the fax and is 1810 pixels wide. This gives the
true proportions. The window keeps the last 3000 lines, 25 minutes at 120 lines a minute. When the
signal goes away, its last picture stays in memory until the next one or until the window closes.
"Save last fax" saves it.

## Radar views

The live view follows a radar from look to look:

- The sweep stays in place. Before, each look put it at a random place in its period.
- The first strong path stays at 0 ms. The strongest path changes with fading, and the picture
  moved with it. Now the zero goes slowly to a new path, 0.02 ms for each look.
- The width is the median of 15 looks, so the name does not change with each fade.
- Auto measures the middle of the sweep in the spectrum and puts the box there.

"Moving echoes" compares each delay and Doppler shift with the noise round it. The still echoes
are one ridge round 0 Hz, and it leaves the picture. An echo gets a mark when it is 16 dB over
the noise, and stays at its place for 4.5 seconds or more. Noise alone stayed under 15.3 dB.

The check used 80 seconds of an over-the-horizon radar at 23599 kHz from an RTL-SDR V4:

- The box stayed within 10 Hz, the name did not change, and no moving echo was there.
- A test echo that was 32 dB weaker, 4.2 ms later and 9 Hz higher got a mark. The strongest path
  has parts some tenths of a ms apart, so the delay was 4.5 ms.

No real aircraft is confirmed. The sweep rate limits the Doppler shift: 40 sweeps a second show
-20 to +20 Hz, and a faster echo shows at a wrong shift.

## Power-line network noise

Ethernet adapters for power lines fill most of 2 to 28 MHz with OFDM, with gaps at the amateur
bands. DecSIG uses two properties:

- The time plan starts again each two mains cycles, 40 ms at 50 Hz. The power must repeat at 1, 2,
  3 and 5 plans, in all parts of the source at the same time. Noise from the mains alone repeats
  at 10 or 20 ms also, and does not pass.
- The symbols repeat after 40.96 us, because the tones are 24.414 kHz apart. This needs a source
  of 90 kHz or more.

The first property gives a probable name, and both give the proof. A signal that is 5 dB over the
noise does not get this name. HomePlug AV and G.hn have almost the same times, so these two
properties do not show the type.

The check used 20-second recordings of an RTL-SDR V4 from 2 to 29 MHz, at 32 places:

- The repetition was 0.68 to 0.96 in the noise, and the highest other repetition was below 0.51.
- The quiet places, for example 21250, 18050 and 28500 kHz, got no name.
- STANAG 4285, DRM and VDSL2 in the same recordings kept their names.

All recordings are from one house. The source is known: TP-Link AV500 adapters, which use HomePlug
AV. The noise became stronger in the full band at the moment that the owner used them. The 60 Hz
plan has a check with a generated signal only.

### Headers of HomePlug AV

Much traffic hides the time plan. With a speed test on the line, v0.1.13 showed "Unknown". Now
DecSIG also reads the frame headers, from the full band of a radio of 1.9 MS/s or more:

- It finds the start of each frame, and learns the wires from each adapter to the antenna.
- A header has 128 bits on 917 tones, and each code bit is on 7 or 8 of them. Thus a part of
  2 MHz is sufficient.
- Only headers with a correct CRC-24 count. Three in 5 seconds are the proof.
- The signal must also be 6 dB over the calm line at the selected frequency. Thus a station in
  the box does not get this name.

The headers show the network number, the adapters, the frame type and the length. The data is
encrypted (AES-128), and DecSIG does not read it.

| Recording of 0.5 s parts, 2.4 MS/s | Frame starts | Headers read |
|---|---|---|
| 23.42 MHz, idle line | 233 | 194 |
| 22.9 MHz, speed test, first part | 919 | 679 |
| 16.5 MHz, speed test, 2.0 s | 875 | 485 |
| 26.3 MHz, speed test, 1.0 s | 934 | 10 |

The reader works badly at 26.3 MHz, and the cause is not known. All recordings are from one house.
A KiwiSDR or a sound card has a band that is too narrow for the headers. The adapters do not use
the amateur bands, so a part near 21.2 MHz has only 64 tones, and that is not sufficient.

## Noise on one side of a signal

Noise below a strong STANAG 4285 signal made the measured band 4.3 kHz wide, and moved its centre
by 700 Hz. The test of the mode then failed. The signal stayed unknown, or its 106.67 ms frame
got the name "Radar, FMCW" with 9.38 sweeps a second. Two changes correct this:

- The tests also use the centre of the strong part of the band.
- A weak sweep gets no radar name when one symbol rate stands out of the multiples of the sweep
  rate.

Two such signals at 16404 and 18600 kHz, in ten parts of 6 seconds, had three proved names before.
Now nine parts are proved, and one is unknown.

In the 852 wiki clips, MIL-STD-188-110, CIS 3xBaudot, XSL and Link-11 SLEW clips got their correct
names. FreeDV and JT9H clips lost a false radar name. No other name changed.

## Solar MPPT noise

A power converter switches its current at a fixed rate, and makes a band of noise at each
multiple of that rate. The name needs two things:

- Bands at equal distances, up to 24 on each side, 10 to 130 kHz apart.
- The mains in the band: lines 100 or 120 Hz apart, or a power that changes at that rate. Of the
  strong lines in the power, 35 % or more must be at multiples of 50 or 60 Hz.

Very clear bands with no mains lines are only "probable".

The test needs about 500 kHz of band or more, with bins of 600 Hz or less. A KiwiSDR channel is
too narrow, and the full band of an RX-888 has bins that are too wide.

The check used four recordings of a receiver near solar panels, and the live receiver:

| Band | Switching rate | Result |
|---|---|---|
| 12193, 12225 kHz | 32.0 kHz | proved |
| 12187, 12219, 12251 kHz | 16.0 kHz | proved |
| 12232, 12500 kHz | 19.2 kHz | proved |
| 7000 kHz | 19.2 kHz | proved |
| 7240 kHz | 102.0 kHz | proved |
| 20908 to 21152 kHz | 18.75 kHz | probable, no mains lines |
| VDSL2, STANAG 4285 and stations in the same recordings | none | no false name |

The noise with 18.75 kHz steps had a wrong mains frequency until v0.1.14: 60 Hz on a 50 Hz mains.
Its power has about 30 strong lines from 15 to 300 Hz. Most of them move in step with the band
number, so they are beats between clocks that differ by some millionths. One beat came near
120 Hz by accident. Only 3 to 16 % of the lines are at multiples of the mains, and 57 to 100 % in
the other noise of the table.

The limits:

- The pattern does not show which device makes the noise. An air conditioner or a battery charger
  can have the same pattern. Nobody switched the solar system off to check the source.
- Rates at a multiple of 5 or 9 kHz need sharp mains lines, because stations use these steps.
- A weak band can stay without a name, for example at 14020 and 21094 kHz.
- The noise changes with the load, so a band can go away for some minutes.
