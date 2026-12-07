# Capturing the video plane on the TCL 55C7L (for Hyperion/HyperHDR)

Goal: use the TV itself as the capture device for an ambilight (Hyperion/HyperHDR),
including HDMI inputs and hardware-decoded app video.

## Device

| | |
|---|---|
| Model | TCL `Smart_TV_Pro`, product `G08_4K_GB`, device `G08` |
| SoC | MediaTek MT5896 (platform `mt5896`, hardware `merak`) |
| OS | Android TV 14 (SDK 34), build `UTT2.250416.001`, `user`/`release-keys` |
| Userspace ABI | 32-bit only (`armeabi-v7a`), kernel `armv8l` |
| Root | none: `ro.debuggable=0`, `adb root` refused, no `su` |

## Why scrcpy / screencap show black

On this platform there are two separate display paths:

1. **SurfaceFlinger**, which composites only the Android UI (OSD/graphics planes).
2. **The MediaTek video plane**, which carries HDMI, tuner, and hardware-decoded
   app video (tunneled/sideband). It is blended with the UI by the display
   hardware *after* Android's compositor.

`screencap`, `scrcpy`, and MediaProjection only read path 1, so video areas are
black. On this TV, `screencap -p` from the `shell` user writes a **0-byte file**
while `com.tcl.tv/.TVActivity` (the HDMI/tuner input) is in front.

## The hardware capture path

MediaTek ships a dedicated capture engine behind an AIDL HAL:

- Service: `vendor.mediatek.hardware.capture.ICapture/default` (VINTF-declared in
  `/vendor/etc/vintf/manifest.xml`, AIDL interface version 1)
- Server: `/vendor/bin/hw/vendor.mediatek.hardware.capture-V1-service`
  (domain `hal_capture_default`, user `system`, groups `system camera graphics`)
- Impl: `/vendor/lib/vendor.mediatek.hardware.capture-V1-impl.so`,
  `/vendor/lib/libmi3_capture_hal.so` (MI = MediaTek "MI" display middleware)
- Client stubs: `/vendor/lib/` and `/system_ext/lib/vendor.mediatek.hardware.capture-V1-ndk.so`
- Config: `/vendor/etc/captureconfig.ini` (a bandwidth limit, disabled by default)
- Test tool: `/vendor/bin/CaptureCmd.bin` (shell cannot read or execute it)

`dumpsys vendor.mediatek.hardware.capture.ICapture/default` shows the engine's
capture slots (`index:[n]: DRAM-->DRAM`, each with SRC and DST width, height,
format, pitch, and crop).

The engine is MediaTek's **DIP** (`dip0`/`dip1` in the device tree). It has two modes:

- `setCaptureFrameInfo` (src + dst frame): **DRAM→DRAM**, a hardware resize of a
  buffer the client already owns. `libmtkAiVisionManager.so` (virtual background)
  uses this as a resizer (`HwResize`). It does not look at the screen.
- `setCaptureInfo` + `captureOnce` / `startCapture`: **STREAM→DRAM**, a capture
  of the live picture at a "capture point" in the display pipeline, with hardware
  crop and downscale into a client-provided dma-buf. This is the screen-capture path.

Clients that link the capture stubs (found by grepping for the interface descriptor):
`libthal_display.so`, `libthal_pq.so` (TCL display/PQ HAL wrappers),
`vendor.mediatek.hardware.pq-impl.so` (AI-PQ, continuous `startCapture` for
scene detection), `libmtkAiVisionManager.so`, `libcodec2_capturelink.so`,
`libstagefrighthw_detile.so`, `mtk.camera.device-external-impl.so`.

TCL's screenshot function `thal_display_capture` in `libthal_display.so` is the
reference client:
1. Allocate a buffer from dma-heap `mtk_dip_capture_uncached`.
2. Wrap its fd in a `NativeHandle`.
3. Ask the render HAL for the source size, format, fps, engine, and secure flag.
4. Refuse secure sources (`source is secure(from pq) so it CAN NOT be captured`).
5. `open` → `setCaptureInfo` → `captureOnce` → `mmap` the buffer → `close`.

I have not confirmed which package does ACR on this firmware. This capture engine
is the obvious mechanism, and it is what the prototype uses.

### ICapture methods (from the NDK proxy symbols)

```
initLib() -> CaptureReturn
open() -> CaptureOpenReturn
close(int id) -> CaptureReturn
getCaptureCapabilityInfo(int id, SetQueryInfo) -> CaptureCapabilityInfo
setCaptureInfo(int id, CaptureInfo) -> CaptureReturn
setCaptureFrameInfo(int id, CaptureSrcFrameInfo, CaptureDstFrameInfo) -> CaptureFrameInfoReturn
setCallback(int id, ICaptureCallback)
startCapture(int id, ICaptureCallback) -> CaptureReturn
stopCapture(int id) -> CaptureReturn
captureOnce(int id) -> CaptureReturn
captureOnceWithCallback(int id, ICaptureCallback) -> CaptureReturn
notifyContinueCapture(int id) -> CaptureReturn
frameProcessDone(int id, int bufIdx) -> CaptureReturn
getOsdCaptureInfo() -> OsdInfo
setVideoZoomEnable(int id, VideoZoomInfo) -> CaptureReturn
startAllSourceRotation(int id, SourceRotationInfo) -> CaptureReturn
stopAllSourceRotation(int id) -> CaptureReturn
```

Buffers travel as `android.hardware.common.NativeHandle`, that is, dma-buf file
descriptors. The callback interface is
`oneway ICaptureCallback.onNotify(CaptureEventNotify, CaptureCallbackParams)`.

### Wire format (from the NDK stubs)

Transaction codes follow declaration order: `captureOnce`=1,
`captureOnceWithCallback`=2, `close`=3, `frameProcessDone`=4,
`getCaptureCapabilityInfo`=5, `initLib`=6, `open`=7, `setCallback`=8,
`setCaptureFrameInfo`=9, `setCaptureInfo`=10, `startCapture`=11,
`stopCapture`=12, `startAllSourceRotation`=13, `stopAllSourceRotation`=14,
`getOsdCaptureInfo`=15, `notifyContinueCapture`=16, `setVideoZoomEnable`=17.
`CaptureReturn` is an int enum (0 = OK). `open` returns `{captureId, ret}`;
IDs start at `0x73000000`.

`CaptureInfo`, in wire order. Names come from HAL log strings and TCL's client;
`?` means the meaning is unknown and the field is sent as 0:

| # | Type | Field | Value that works |
|---|---|---|---|
| 1 | int | capPoint | 10 (TCL also uses 9) |
| 2 | long | ? | 0 |
| 3–4 | int | source width, height | 3840, 2160 |
| 5 | byte | source format | 0 |
| 6 | byte | hwEngine | 2 (3 and 4 also work) |
| 7 | int | ? | 0 |
| 8 | bool | isSecure | false |
| 9 | int | fps | 60 |
| 10–12 | byte | ? | 0 |
| 13 | int | ? | 0 |
| 14 | CaptureWinInfo {x,y,w,h} | crop, in source pixels | 0, 0, 3840, 2160 |
| 15–16 | int | output width, height | e.g. 160, 90 |
| 17–19 | int | ? | 0 |
| 20 | int | output format | 4 = BGRA, 8 = ABGR, 1 = YUYV |
| 21–22 | int | ? | 0 |
| 23 | NativeHandle | destination dma-buf | fd from `mtk_dip_capture_uncached` |
| 24 | BufInfo {byte,int,byte,int,long,byte} | ? | zeros |
| 25–28 | bool, byte, byte, bool | ? | 0 |
| 29 | GopDispInfo {bool,byte,int,int,byte} | ? | zeros |
| 30–32 | bool | ? | false |
| 33 | int | ? | 0 |
| 34 | bool | ? | true (as TCL sets it) |

Each structured parcelable is framed as an int32 total size followed by its
fields. Nested and `in` parcelables are preceded by an int32 non-null marker (1).

## Who can call it

From `adb shell` (SELinux domain `u:r:shell:s0`, uid 2000):

- `service list` and `service check` find the HAL.
- `dumpsys` on it returns the HAL's dump.
- `service call ... 16777215` (`getInterfaceVersion`) returns `1`, and
  `16777214` (`getInterfaceHash`) returns `acb2d94689dfe3e6...`.
- `service call ... 1` returns a HAL-level error (`-ENODATA`) with no SELinux denial.

So **the shell domain can make binder calls into the capture HAL without root.**
A normal installed app (`untrusted_app`) most likely cannot (not tested yet).
A native binary pushed to `/data/local/tmp` and started over adb runs as shell.

The shell domain can also allocate from `/dev/dma_heap/mtk_dip_capture_uncached`
(every heap node is `cr--r--r--`, labelled `dmabuf_system_heap_device`) and `mmap`
the result.

## Result: it works, at the panel's full 60 fps

The prototype in [`tools/mediatek-tv/`](../../tools/mediatek-tv/) (`capgrab`, run from `adb shell`, no root)
captures the live picture through `setCaptureInfo` + `captureOnce`:

- Frames contain the actual HDMI content, with correct colours.
- `captureOnce` only works once per `setCaptureInfo`. Re-sending `setCaptureInfo`
  each frame gives **60 fps at 160x90, 320x180, and 640x360**, locked to the
  panel's vsync (~16.4 ms per frame), at about 3% CPU for the client and 3% for
  the HAL service.
- Above 640x360, CPU reads from the uncached buffer become the bottleneck
  (33 fps at 720p, 20 fps at 1080p).

Full numbers are in [`prototype-results.md`](prototype-results.md).

## HDR and Dolby Vision

- **Capture point 10** (the default `output` mode) is the TV's processed picture:
  HDR is already tone-mapped to the panel, so it's display-referred RGB, not PQ.
  60 fps.
- **Capture point 0** (`source` mode) is the incoming signal: 10-bit YCbCr,
  limited range, BT.2020, PQ, packed into an ARGB2101010 word (Cr bits 20–29,
  Y 10–19, Cb 0–9). An HDR10 test video decoded to plausible luminance (mean
  about 32 nits, peak about 870 nits).
- **Dolby Vision works at both points.** With the Apple TV reporting Dolby
  Vision output, capture point 0 still decodes cleanly as PQ YCbCr and matches
  the TV's output. Either the TV unpacks the Dolby signal before this point, or
  the Apple TV uses player-led (LLDV) output, which looks like HDR10 on the wire.
- **Capture point 0 runs at half the input rate.** The display driver's
  `frame_sync_status` reports a 60 Hz input and a 120 Hz panel, yet capture
  point 0 delivers exactly 30 fps (33 ms per frame). Re-arming with
  `setCaptureInfo` apparently costs one input frame at this point.

### Detecting the input's HDR type

The source point carries no transfer-function metadata, so SDR must not be
decoded as PQ. MediaTek's picture-quality HAL (`vendor.mediatek.hardware.pq.IPq/default`,
reachable from shell) reports it:

- `getHdrType(int id, out EN_RETURN_VALUE[], out EN_PQ_HDR_TYPE[])` is transaction 34.
  Arguments: `id` 0, then the two `out` array lengths.
- The reply is the status, then the return-code array, then the type array, e.g. `[0, 1]`.

| Apple TV output | Type array | Source decode |
| --- | --- | --- |
| 4K SDR | `[0, 0]` | BT.709 YCbCr, limited range (luma 68–940) |
| 4K Dolby Vision | `[0, 1]` | PQ / BT.2020 |
| 4K HDR10+ | `[0, 2]` | PQ / BT.2020 |

HLG is untested. `getSignalFormatData` (transaction 55) didn't change between
these modes. TCL's own `tcl_tv_display.getTvVideoInfo` returns a struct with
`hdr_type`, but all zeros for every device ID tried.

### Why the output point is dim with HDR

With an HDR or Dolby Vision input, capture point 10 (and 9/13, which are
identical) peaks at about 60% of full scale on bright UI, and point 11 is
brighter but tinted warm. The source point decoded as above matches the real
picture. The output points are panel drive data: the TV raises the backlight
for HDR and lowers the LCD values to match. A fixed gain can't undo that,
because it depends on content and picture settings. The output point does
include the TV's on-screen overlays (input banner, Dolby Vision badge).

The source point only has frames while the input is on screen. With a TV menu
or app in front, `captureOnce` times out after 1 s (HAL error 19).

## Render HAL (`vendor.mediatek.hardware.render.IRender`)

Also reachable from shell. Methods probed:

- `GetCaptureInfo(handle 0, point)` (code 66) returns `ST_CAPTURE_INFO`: width,
  height (char16), an int, fps, engine, secure flag, panel format, and more.
  Render points 0–2 all describe the panel output (3840x2160, 120 Hz, engine 2,
  not secure); other values return error 8. None reports the input resolution.
- `GetAvailableRenderCustomizedParamKeys` (code 115) returns an empty list.

## Ambilight engine (not usable)

The SoC has a hardware ambilight block in its display driver (probably meant for
TV makers with ambient-light products; Philips Android TVs use MediaTek SoCs, but
that connection is an inference):

- The DRM driver exposes `/sys/devices/platform/mediatek-drm-tv-kms/mtk_dbg/ambilight`,
  which is write-only and root-only (`--w------- root`).
- The render HAL has `GetCustomizedAttrAmbiLightData(int, {4 x char16})` (code 138),
  returning a status plus 9 ints. Shell can call it, and it reaches the kernel's
  `mtk_tv_drm_ambilight_get_data`, but the engine isn't configured on this
  model: the kernel logs `DRAM write done timeout`, then `window not supported`
  and `Buffer failed`, and every reply is zeros.
- There is no setter in the HAL and no customized parameter key, so enabling it
  would need root (the sysfs node) and probably panel/device-tree configuration.

It isn't needed anyway: the DIP capture at 160x90 already costs about 0.3 ms
of CPU per frame.

## Production backend

The `mediatek` capture backend of `hyperion-capture` (`crates/mtk-capture`)
implements the `setCaptureInfo` + `captureOnce` loop in Rust and streams to
Hyperion/HyperHDR over FlatBuffers. It was verified end to end on 2026-12-07:
HyperHDR listed the TV as an active input at 60 fps.

## Still unknown

- DRM apps running on the TV itself (Widevine L1, secure video path). TCL's
  client refuses secure sources, so these may come back black. HDCP over HDMI
  is not a problem: protected movies from an Apple TV captured fine at 60 fps.
- What `hwEngine` 2/3/4 select. (The output point includes the OSD layer;
  points 9 and 13 match 10, and 11 is a warmer, brighter variant.)
- How capture point 0 behaves with a non-4K input: the backend always reports
  a 3840x2160 source.
- HLG input, and what the PQ HAL reports for it. The backend decodes any
  non-zero HDR type as PQ.
- Streaming mode (`startCapture` with a callback), which might lift capture
  point 0 to the full input rate. It needs a VINTF-stable callback binder.
- Whether a normal installed app (`untrusted_app`) can reach the HAL. If not,
  the agent has to be started from adb (shell domain).
