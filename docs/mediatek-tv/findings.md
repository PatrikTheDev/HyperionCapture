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

### Detecting RGB input

Capture point 0 keeps the input's own encoding. An HDMI source may send RGB
instead of `YCbCr`; the Xbox Series does so in SDR (and `YCbCr` in HDR). RGB
lands in the same ARGB2101010 container as R (bits 20–29), G (10–19), B (0–9),
limited range: dashboard black reads `72, 72, 72` instead of `64, 512, 512`.
Decoding that as `YCbCr` turns the whole picture green with magenta highlights.

The PQ HAL reports the encoding. `getCapturePointInfo(int id,
EN_PQ_DIP_CAPTURE_POINT point, out RetCapturePointInfo)` is transaction 31;
call it with id 0 and point 0 (other points return error 3). The reply, after
the status header, is a non-null marker and size, the return code, then two
more marker/size pairs before the fields `width, height, enColorFormat,
u8pEngine, enDataRange, enColorSpace, enTransferCharacter, enMatrixCoef,
u8Aid` (all `int`). The colorimetry fields use H.273 (CICP) code points:

| Xbox Series X, 4K | enColorFormat | enDataRange | enColorSpace | enTransferCharacter | enMatrixCoef | input fps |
| --- | --- | --- | --- | --- | --- | --- |
| SDR dashboard, 120 Hz (RGB) | 0 | 0 | 9 | 1 (BT.709) | 1 | 120000 |
| HDR calibration, 60 Hz (`YCbCr`) | 1 | 0 | 9 | 16 (PQ) | 9 (BT.2020 NCL) | 60000 |

The backend treats `enColorFormat` 0 as RGB and anything else as `YCbCr`.

The Xbox's Dolby Vision game mode (TV-led) reports `enColorFormat` 1,
`enColorSpace` 9, `enMatrixCoef` 9 but `enTransferCharacter` 2 (unspecified).
Capture point 0 still decodes cleanly as PQ BT.2020 `YCbCr`: hues match the
output point, and it is less saturated than the decode by the same ratio as an
SDR BT.709 input, because the output point holds panel-gamut drive values.

### Accuracy, checked against an HDR10 test pattern

A generated HDR10 clip (HEVC Main 10, PQ, BT.2020, flat full-screen patches
with known 10-bit codes) played from USB in the Xbox Media Player app arrived
at capture point 0 as HDR10 `YCbCr` (`enColorFormat` 1, transfer 16, matrix 9).
Every captured component of a flat patch was a multiple of 8: the source point
carries about 7 bits per component. Values landed within about ±10 codes of the
encoded ones, with black at 72 instead of 64. Decoded with the backend's
pipeline, the colour patches averaged 0.997 of the ideal saturation; the
residual error is the quantisation (up to about 25° of hue on low-saturation
patches), not a bias. Textured content dithers this out when the DIP
downscales.
Full-range RGB (the Xbox's "PC RGB" setting) is untested; both inputs above
report `enDataRange` 0.

`getSignalFormatData(int id, out ret[], out byte[] in, out byte[] out, out
byte[] range)` holds `InputDataFormat`, `OutputDataFormat` and
`InputDataRange` (names from the implementation's log strings) in element 1 of
each array. It also tracks the encoding (input format 0 for RGB, 2 for the
Xbox's HDR10 `YCbCr`) and briefly reads `4, 4, 2` during a mode switch. The
proxy's transaction codes were read from the `movs r1, #code` before each
`AIBinder_transact` in `vendor.mediatek.hardware.pq-V1-ndk.so`.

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

### Protected input and session leaks

- **Error 31 indicates a capture refusal.** With an Apple TV connected directly,
  `captureOnce` fails with `CaptureReturn` 31 (sub-HAL error 5) at every capture
  point, and the render HAL's `GetCaptureInfo` reports `bIsSecurity = 1`. TCL's
  own screenshot code treats 31 as "source is secure, cannot be captured". The
  same Apple TV through an HDMI splitter captures normally (`bIsSecurity = 0`),
  presumably because of how the splitter negotiates HDCP. A TCL C8L also
  returned 31 while the PS5 and the active HDMI receiver both reported an
  unencrypted link. The agent reports the HAL code and retries twice a second.
- **The HAL keeps a killed client's session open.** Each `open` without a
  matching `close` uses up a session (IDs count up from `0x73000000`). After
  nine leaked sessions, every capture failed with error 31. The agent closes
  its session when it gets SIGTERM, and the app stops it with SIGTERM before
  falling back to SIGKILL. Leaked sessions can be released with
  `service call vendor.mediatek.hardware.capture.ICapture/default 3 i32 <id>`
  (`close`, transaction 3), or by rebooting.

## Render HAL (`vendor.mediatek.hardware.render.IRender`)

Also reachable from shell. Methods probed:

- `GetCaptureInfo(handle 0, point)` (code 66) returns `ST_CAPTURE_INFO`: width,
  height (char16), an int, fps, engine, secure flag, panel format, and more.
  Render points 0–2 all describe the panel output (3840x2160, 120 Hz, engine 2,
  not secure); other values return error 8. None reports the input resolution.
- `GetAvailableRenderCustomizedParamKeys` (code 115) returns an empty list.

## Ambilight and ambient-light engines (not usable without root)

The DRM driver (`/vendor_dlkm/lib/modules/mediatek-drm-tv.ko`, unstripped, with
`.BTF` type info) has two separate features. The module is world-readable but
SELinux blocks `adb pull`; `adb exec-out cat` works.

### "Ambilight": window statistics from local dimming

- ioctl `MTK_TV_GET_AMBILIGHT_DATA` → `mtk_tv_drm_ambilight_get_data`, also
  reachable from shell through the render HAL's
  `GetCustomizedAttrAmbiLightData` (transaction 138).
- Argument `struct drm_mtk_tv_ambilight_data` (44 bytes): `vidwin_rect`
  (x, y, w, h as 16-bit values) and `pixels_report` (nine 32-bit values:
  `RCrMin`, `RCrMax`, `GYMin`, `GYMax`, `BCbMin`, `BCbMax`, `RCrSum`, `GYSum`,
  `BCbSum`). In other words: the average colour (plus min/max) of one window,
  one call per LED zone.
- The data comes from the **local-dimming (LDM) algorithm's shared memory**
  ("LDM phyAddress", "Local Diming Physical Address/Size = 0",
  "ALG is not enable"). On the 55C7L the calls return zeros, and the kernel logs
  `DRAM write done timeout`, `window not supported` and `Buffer failed`: the
  LDM statistics this relies on aren't running on this model.
- `/sys/devices/platform/mediatek-drm-tv-kms/mtk_dbg/ambilight` is a write-only,
  root-only debug hook (`ambilight_store`) for the same path.

### "Ambient light": a hardware block-statistics engine

- ioctl `MTK_TV_GET_AMBIENTLIGHT_DATA` → `mtk_video_ambientlight_get_data`.
  `struct drm_mtk_tv_ambientlight_data` is a single `amb_dma_fd`: the driver
  returns a **DMA-BUF** that the hardware ("AUL" unit) fills with statistics.
- It's configured by `hwregAmbientFrameInfo { ambientType (AMBIENT_TYPE_VIDEO |
  AMBIENT_TYPE_GOP), framewidth, frameheight, blockwidth, blockheight }`: the
  video plane (or the OSD plane) is averaged over a grid of blocks, which is
  exactly what an ambilight needs.
- It's gated by a capability flag (`global_pq/support_ambient_light`, "Not
  support ambientlight"). Shell can't read that attribute or the kernel log,
  so whether this TV has the block enabled is unknown.
- Only `/dev/dri/card0` (`root:graphics 0660`) reaches the ioctl, and shell
  isn't in `graphics`. No userspace library on the TV mentions it, so no HAL
  exposes it.

Neither is needed: the DIP capture at 160x90 costs about 0.3 ms of CPU per
frame, and the ambient-light engine would produce the same kind of block
averages. With root, the ambient-light ioctl would be worth a try as a
zero-copy alternative.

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
- How capture point 0 behaves on hardware with a non-4K input. The agent
  follows supported stable timings where `HDMI_INFO` is available, but
  only the 4K path has been verified on the C8L.
- HLG input, and what the PQ HAL reports for it. The backend decodes any
  non-zero HDR type as PQ.
- Full-range RGB input, and which `enDataRange` value reports it.
- Streaming mode (`startCapture` with a callback), which might lift capture
  point 0 to the full input rate. It needs a VINTF-stable callback binder.
- Whether a normal installed app (`untrusted_app`) can reach the HAL. If not,
  the agent has to be started from adb (shell domain).
