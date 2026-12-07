# capgrab: capture prototype for the TCL 55C7L

`capgrab` is a small native program that grabs the live picture (HDMI, tuner,
or app video) through MediaTek's `ICapture` HAL. It runs from `adb shell`
without root. Background is in [`findings.md`](findings.md).

## Build and run

```fish
tools/mediatek-tv/build-capgrab.sh           # needs the Android NDK (r28 used)
adb push tools/mediatek-tv/out/capgrab /data/local/tmp/
adb shell chmod 755 /data/local/tmp/capgrab

# one frame, 160x90 BGRA, written to a raw file
adb shell /data/local/tmp/capgrab once w=160 h=90 f.hwEngine=2 f.outFormat=4 out=/data/local/tmp/frame.raw
adb pull /data/local/tmp/frame.raw

# benchmark: 300 frames of capture plus a full read of each frame
adb shell /data/local/tmp/capgrab bench w=160 h=90 n=300 reinfo=1 f.hwEngine=2 f.outFormat=4
```

Settings that work (confirmed on the device):

| Field | Value | Notes |
|---|---|---|
| `hwEngine` | `2` (also `3`, `4`) | `0` is rejected (`u8pEngine(0) is invalid`). `1` times out after 1 s. |
| `outFormat` | bitmask-style enum, one bit per format | |
| | `4` | 8-bit, **BGRA byte order** (ARGB8888 as a little-endian word) |
| | `8` / `16` / `32` | 8-bit, ABGR / RGBA / ARGB byte order |
| | `64` | **10-bit ARGB2101010** (little-endian word: A2, R10, G10, B10; B in bits 0–9) |
| | `4194304` (bit 22) | 10-bit ABGR2101010 |
| | `256` | 3 B/px (RGB888 or BGR888, order not checked) |
| | `1` | 16-bit YUYV |
| | `128`, `512`, `1024` | 2 B/px, not decoded |
| | `2048`, `4096` | 1.5 B/px (NV12/NV21), not decoded |
| | `2`, `8192` | about 2.5 and 2.25 B/px, not decoded |
| | other values | rejected (ret 3 or 32) |
| `capPoint` | `10` | tone-mapped output picture, 60 fps (`9`, `11`, `13` look similar; `11` looks warmer) |
| | `0` | **source signal before the TV's processing**. With an HDR10 input and `outFormat=64` this is the raw HDR10 signal; see below. Locked to the input frame rate. |
| | `2`, `3` | same as `0` |
| | `4`–`8` | intermediate buffers, garbage as RGB |
| | `1` | times out. `12`, `14`, `15` are rejected |
| `reinfo` | `1` | `captureOnce` only works once per `setCaptureInfo`, so re-send it every frame |

`capgrab fields` lists every `CaptureInfo` field. Any of them can be overridden
with `f.<name>=<value>`.

Decode a raw dump on the Mac: `python3 tools/mediatek-tv/raw2png.py frame.raw frame.png 160 90 bgra`.

## Benchmark (2026-12-07, HDMI input with live content)

Android reports a 60 Hz display; the panel itself runs at 120 Hz with motion
interpolation, and capture at the output point is paced at 60 Hz.

Each frame is `setCaptureInfo` + `captureOnce` + a CPU read of every pixel.
300 frames per row; every frame came back distinct from the previous one.

| Output size | fps | capture avg / p95 | read avg |
|---|---|---|---|
| 64x36 | **59.9** | 16.6 / 16.8 ms | 0.05 ms |
| 160x90 | **60.0** | 16.4 / 16.6 ms | 0.3 ms |
| 320x180 | **60.0** | 15.6 / 15.8 ms | 1.1 ms |
| 640x360 | **59.8** | 12.6 / 13.0 ms | 4.1 ms |
| 1280x720 | 33.0 | 14.6 / 17.9 ms | 15.7 ms |
| 1920x1080 | 20.0 | 14.8 / 17.5 ms | 35.3 ms |

- Capture is locked to the panel's 60 Hz refresh. The hardware downscale is free.
- Large frames are limited by CPU reads from the **uncached** dma-heap buffer,
  not by the capture itself. An ambilight needs about 160x90, which costs 0.3 ms.
- CPU at 160x90 and 60 fps: about 3% of one core for `capgrab` and about 3% for
  the HAL service (4-core SoC).

Conclusion: fast enough for an ambilight with plenty of headroom.

## Protected content over HDMI

Tested with a movie playing from an Apple TV app over HDMI, which uses HDCP.
Frames captured correctly: opening credits and scenes, with letterbox bars.
The HAL reported no errors, and the benchmark held 60.0 fps (300/300 frames,
all distinct). The frames look dim and warm. That may just be the scene, or it
may be HDR signal captured before tone mapping. Not checked yet.

## HDR capture

Tested with an HDR test video from the Apple TV over HDMI. To capture the source
signal untouched, use `f.capPoint=0 f.outFormat=64`. Each pixel is a 32-bit
little-endian word:

| Bits | Content |
|---|---|
| 30–31 | `11` (alpha) |
| 20–29 | Cr |
| 10–19 | Y |
| 0–9 | Cb |

Each component is 10 bits, limited range (Y 64–940), BT.2020, PQ transfer.
Decoding it as HDR10 gives plausible luminance: on the test frame the mean was
about 32 nits, the 99th percentile about 290 nits, and the peak about 870 nits.
The decoded colours match the TV's own output. In other words, this is the
HDR10 signal as it arrives, before the TV tone-maps it.

It runs at 30 fps at both 160x90 and 640x360 (300/300 frames, distinct). The
HDMI input was 60 Hz at the time (from the display driver's `frame_sync_status`),
so this point delivers every other input frame. Dolby Vision output from the
Apple TV decodes the same way; see `findings.md`.

For an 8-bit view of the TV's processed picture, use `f.capPoint=10 f.outFormat=4`
(60 fps). For processed 10-bit RGB, use `f.capPoint=10 f.outFormat=64`.

Decode on the Mac with `tools/mediatek-tv/raw2png.py frame.raw out.png W H hdr10`
(capPoint 0) or `rgb10` (capPoint 10).

## Not tested yet

- Whether the YCbCr at `capPoint=0` stays 4:4:4 for 4:2:2 or 4:2:0 HDMI input.
  The DIP scales it either way.

- DRM apps running on the TV itself (Netflix with Widevine L1, secure video
  path). TCL's screenshot code refuses secure sources from PQ, so these may
  still come back black.
- Whether the UI/OSD is included, and what `hwEngine` 2/3/4 and `capPoint` 9/10
  select. All of them returned the same live video during the test.
- Streaming mode (`startCapture` + `ICaptureCallback` + `frameProcessDone`).
  It needs a VINTF-stable callback binder, which is possible via
  `AIBinder_markVintfStability` from `dlsym`. The re-arm loop already reaches 60 fps.
- Network output to HyperHDR.
