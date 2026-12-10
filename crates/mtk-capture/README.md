# mtk-capture

Client for MediaTek's TV capture HAL, `vendor.mediatek.hardware.capture.ICapture`.
It's the second of the workspace's two isolated low-level crates allowed to
contain unsafe Rust (the first is `kms-egl`). All unsafe code is in the
Android-only `android` module. The public API (`Capture`, `CaptureOptions`,
`RgbFrame`) is safe, and pixel conversion in `convert` is portable and tested on
the host.

Per frame, the session sends `setCaptureInfo` (capture point, source size,
output size and format, and the destination DMA-BUF), then `captureOnce`, copies
the frame out of the uncached buffer in one go, and converts it to RGB8:

- `output` point: BGRA8888 → RGB8.
- `source` point: the input's own 10-bit encoding, `YCbCr` or RGB as reported by
  the PQ HAL. SDR is decoded as BT.709; PQ/BT.2020 is tone-mapped to SDR BT.709
  RGB8 using lookup tables and the same tone curve as `kms-egl`.

Safety invariants (detailed in `src/android.rs`):

- one strong binder reference per session, released exactly once;
- every transaction parcel is consumed by `AIBinder_transact` or deleted, and
  every reply parcel and `AStatus` is owned by a guard;
- the `AIBinder` class descriptor is a `'static` C string;
- the DMA-BUF mapping has the buffer's exact length, is unmapped before its
  descriptor closes, and is read only after `captureOnce` has returned;
- sessions are neither `Send` nor `Sync`.

Platform-only binder symbols (`AServiceManager_checkService`) are resolved with
`dlsym` from the device's `libbinder_ndk.so`, since the public NDK doesn't
export them. The wire format is documented in `docs/mediatek-tv/findings.md`.
