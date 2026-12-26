# Hyperion Capture for Android TV

An Android app that runs the `hyperion-capture` agent on MediaTek Android TVs
and keeps it running across reboots. It was developed on a TCL 55C7L (MT5896,
Android TV 14).

## Why an app and adb

Only the `shell` user (and platform-signed system apps) may call the MediaTek
capture HAL, so the agent can't run inside an ordinary app. The app therefore:

1. starts at boot (`BOOT_COMPLETED`), then runs a small foreground service;
2. connects to the TV's own adbd on `127.0.0.1:5555` with its own adb key;
3. pushes the bundled agent to `/data/local/tmp` when its SHA-256 differs;
4. starts it as `shell` with `setsid nohup`, so it outlives the adb session;
5. checks every 10 seconds and restarts it if it's missing or its settings
   changed.

The agent's output goes to `/data/local/tmp/hyperion-capture.log`, and the
settings screen shows the last lines.

## Build

```sh
just android-app        # builds the Rust agent, then the APK
```

Needs the Android SDK and NDK, and JDK 17 (`JAVA_HOME`). The APK is
`packaging/android-tv/app/build/outputs/apk/release/app-release.apk`. It is
signed with the debug key; use your own key before distributing it.

## One-time TV setup

Run these from a computer that already has adb access to the TV.

1. **USB debugging on.** Turning it on persistently starts adbd at every boot,
   and adbd then also listens on TCP 5555:

   ```sh
   adb shell settings put global adb_enabled 1
   ```

2. **Install the app and set it up:**

   ```sh
   adb install app-release.apk
   adb shell cmd deviceidle whitelist +io.github.patrikthedev.hyperioncapture
   adb shell am start -n io.github.patrikthedev.hyperioncapture/.MainActivity --es host <hyperhdr-host>
   ```

   To make HDR brighter or darker, set the HDR white level (default 203 nits;
   lower is brighter). The app restarts the agent with the new value:

   ```sh
   adb shell am start -n io.github.patrikthedev.hyperioncapture/.MainActivity --ei hdr_white_nits 150
   ```

   The allowlist entry lets the app start its foreground service from the boot
   broadcast. Without it the agent still starts, but nothing restarts it if it
   crashes.

3. **Approve the app's adb key.** The TV asks "Allow USB debugging?" the first
   time the app connects. Tick "Always allow" and accept.

4. **TCL TVs only: turn off TCL's app-boot control.** TCL's `TclAppBoot`
   (in `tcl-service.jar`) blocks boot broadcasts and service binds for
   third-party apps unless TCL's app-op 136 `AUTO_START` allows them, and it
   resets that op at every boot. The overseas build of TCL Guard has no UI for
   it. When `Settings.Global` `tcl_test` is non-zero and `test_config` is unset,
   TCL falls back to its built-in default, which disables the control
   (`init default config, disable app boot control`), so the TV behaves like
   stock Android for app starts:

   ```sh
   adb shell settings put global tcl_test 1
   ```

   It takes effect after a reboot. To restore TCL's behaviour, run
   `adb shell settings delete global tcl_test`. TCL also delays boot-time app
   starts by about a minute (`tboost`), so the agent comes up roughly 70 seconds
   after boot.

5. **Firewall.** The TV must be able to open TCP 19400 (FlatBuffers) to the
   Hyperion/HyperHDR host.

## Settings

With MediaTek capture and FlatBuffers, the agent acquires the next picture while
waiting for the server's reply. Only the newest waiting frame is kept. The FPS
slider sets a target. Check the HyperHDR instance counter for the actual rate,
since WLED output can include repeated frames. A capture height of 72 gives
128 × 72 lighting samples on a 16:9 input and leaves HDMI resolution unchanged.

The settings screen is built with Compose for TV and Material 3 (`androidx.tv:tv-material`).
The left pane shows live status: whether frames reach Hyperion, the current
capture source (for example "Input signal · Dolby Vision"), the target, and the
agent's last log lines. The right pane is a list of settings driven by the
D-pad: capture on/off, the Hyperion server (host and port dialog), the capture
source, and frame rate, resolution and priority as stepped sliders that move
with left and right. Changes apply after a short pause, which restarts the
agent.

When the TV refuses a frame with HAL error 31, the app reports "TV refused
capture (HAL 31)" and retries. Protected video can cause this error. Some
TCL firmware also reports it on unencrypted HDMI inputs.

Every field can also be set from adb:

```sh
adb shell am start -n io.github.patrikthedev.hyperioncapture/.MainActivity \
  --es host 192.168.1.20 --ei port 19400 --ei priority 150 --ei fps 60 \
  --es capture_point auto --ei output_height 180 --ez enabled true
```

`capture_point` is `auto` (the default: the input signal with SDR/HDR10/Dolby
Vision detection, falling back to the TV's picture for menus and TV apps),
`source` (the input signal only, 30 fps), `output` (the TV's final picture,
60 fps, dim with HDR input), or `ps5` for this TCL C8L. PS5 mode uses faster
processed capture with a fixed brightness and saturation correction only on
stable HDMI 3 RGB with the BT_2020_EC6 colourimetry tag. This tag matches the
tested PS5 and does not establish the transfer function on its own. Other
stable inputs use Auto. The curve approximates this TV's lighting colours
and cannot track every change in local dimming. Choose Automatic to undo it
before reverting to an older APK. No TV picture settings are changed.

## Security

The app holds an adb key that the TV trusts, which gives it shell access to the
TV. That's inherent to this design: shell is what the capture HAL requires.
adbd on 5555 only accepts approved keys, but keep the TV's network isolated and
only allow the Hyperion port out of it.
