# Test results

Date: 2026-12-30. SNR is in 3 kHz. The tests use the CPU only.

## Name rate

Each value is the number of right names in 10 runs of 10 s. Slow modes get the
time that one message needs. No run gave a wrong name.

AWGN:

| Mode | -5 dB | 0 dB | 5 dB | 10 dB |
|---|---|---|---|---|
| PSK31, FT8, SITOR-B, DSC, 2G ALE, HFDL | 10 | 10 | 10 | 10 |
| STANAG 4285, STANAG 4529 | 10 | 10 | 10 | 10 |
| MIL-STD-188-110 serial, STANAG 4539 | 10 | 10 | 10 | 10 |
| STANAG 4415 | 7 | 8 | 10 | 10 |
| CIS-12 | 0 | 0 | 10 | 10 |
| MIL-STD-188-110 16-tone and 39-tone | 0 | 0 | 0 | 10 |
| CW | 3 | 10 | 10 | 10 |
| RTTY | 6 | 6 | 6 | 10 |
| WEFAX | 0 | 0 | 6 | 10 |

Fading (ITU-R F.1487, mid-latitude, moderate):

| Mode | -5 dB | 0 dB | 5 dB | 10 dB |
|---|---|---|---|---|
| FT8, 2G ALE, STANAG 4285, STANAG 4529 | 10 | 10 | 10 | 10 |
| STANAG 4539 | 10 | 10 | 10 | 10 |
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

CW, RTTY, WEFAX and the parallel modes do not reach the -5 dB target. SITOR-B and
DSC reach it only without fading. A parallel mode divides its power between its tones,
so each tone is weak. The values of the military
modes, CW and WEFAX are new. The other modes did not change after their last curves.

The tests for PSK31, RTTY, SITOR-B and the two STANAG modes changed after these curves.
New runs gave the same values for PSK31, RTTY and SITOR-B in AWGN, and for PSK31 and
the STANAG modes in fading up to 5 dB. The RTTY and SITOR-B values in fading are from
before the change.

## Real clips

The score uses the audio clips of the Signal Identification Wiki that were on
the computer: 698, 30 s maximum of each. 59 clips are "proved":

- The names agree with the wiki names for almost all of these clips.
- One selective call of ITU-R M.493-4 shows as DSC, which uses related symbols.
- Five clips of the Israeli Navy hybrid modem show as MIL-STD-188-110 serial (3),
  16-tone (1) and STANAG 4415 (1). That modem is a changed form of this family.
- One clip of STANAG 4481 PSK shows as STANAG 4285. The sync sequence is the same.
- Three clips (4605 kHz, 13.045 MHz unidentified, 6.363 MHz HFXL) agree with CIS-12 or
  STANAG 4539, but their file names do not confirm it.

After the last changes, the score ran again only for the clips with a changed test.
About 110 clips are "probable". This state is not reliable: some of these names are
wrong.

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

The statistics are for English and Russian text. MTK-2 text with only one shift
to Cyrillic can show as ITA2 in Latin letters. Auto does not decrypt.

## Live

- Sound card, through a virtual cable: RTTY as mono audio, and STANAG 4539 as I/Q at
  9 kHz from the centre. The two gave their text. No real receiver was used.
- KiwiSDR, 8937 kHz: an HFDL aircraft message with a correct check sum.
- KiwiSDR, 8453 kHz: STANAG 4285, "probable".
- The window draws at about 60 Hz. It used 0.6 of one CPU core and 200 MB.
