# Contributor guidance

## Scope

This is a Rust 2024 workspace. Keep the executable focused on orchestration and
put reusable Hyperion protocol behavior in `crates/hyperion-client`.

## Architecture

- Keep capture backends behind `capture::CaptureSource`.
- The production Linux path is direct DRM/KMS. Do not add X11, portal, or
  compositor-specific behavior as a silent fallback.
- The production Android path is the MediaTek capture HAL (`crates/mtk-capture`).
  It runs as the `shell` user from `/data/local/tmp`, without root, on a 32-bit
  (`armv7-linux-androideabi`) userspace; don't assume system privileges.
- The HAL's parcel layout was reverse-engineered (`docs/mediatek-tv/findings.md`).
  `CaptureInfo` field order and types must match it exactly. Try changes on the
  device with `tools/mediatek-tv/capgrab` before porting them to Rust.
- Re-enumeration after DRM modesets is required; Gamescope and monitor changes
  must not require restarting the service.
- Avoid unnecessary full-frame copies. Document any unavoidable format
  conversion at the boundary where it occurs.
- Never log API tokens or include them in error messages.

## Workflow

Run `just check` before handing off changes. Use `just format` to apply Rust
formatting. Add unit tests for protocol serialization and capture-independent
logic; gate hardware tests so ordinary CI does not require `/dev/dri`.

Run `just android-check` when touching `crates/mtk-capture`, the MediaTek
backend, or feature gating: its Android-only module isn't compiled on host
builds. Hardware validation needs the TV (`just android-deploy`, then
`just android-run`; HAL logs come from `adb logcat -s CAPTURE_HIDL`).

Use `just integration` when changing Hyperion transport behavior. It builds and
starts the pinned local Hyperion deployment, then runs the ignored live API
test. Use `just hyperion-down` when finished or `just hyperion-reset` when a
clean Hyperion database is required.

Unsafe Rust is forbidden at the workspace level. It is allowed only in the
dedicated low-level crates `kms-egl` (EGL/GBM) and `mtk-capture` (binder NDK,
DMA-BUF), each of which documents its safety invariants. Put any new FFI in
such a crate, document every invariant, and change the lint only for that
crate after review.
