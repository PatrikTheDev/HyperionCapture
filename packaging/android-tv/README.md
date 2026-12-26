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

1. **USB debugging on.** Some TVs start adbd on TCP 5555 at every boot.
   The TCL C8L G17 can keep USB debugging enabled and still lose TCP 5555.
   Use the optional boot recovery below for that case.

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

## Optional boot recovery on the TCL C8L

Use only on a trusted home network. Port 5555 permits authenticated, unencrypted ADB access.
Keep the TV's key authorization enabled. Do not expose the port to the internet.
First configure capture, authorize the app's key and trust the home Wi-Fi network
for Wireless debugging. After installing this build, the owner can opt in from
an authorized ADB session with the following command.

```sh
adb shell pm grant --user 0 io.github.patrikthedev.hyperioncapture android.permission.WRITE_SECURE_SETTINGS
```

This is a broad permission. This build uses it to enable Wireless debugging temporarily
when capture is configured, Wi-Fi is connected and localhost port 5555 refuses a
connection after BOOT_COMPLETED. The app discovers the TV's own wireless ADB
service and authenticates to loopback with the existing key. It requests TCP 5555
and restores the Wireless debugging switch if it turned it on. No Mac or Pi login
is involved. There are at most three attempts in ten minutes after the boot
broadcast. After a successful connection the app leaves 5555 alone for this boot.
Revoked keys, a new Wi-Fi network, or blocked boot broadcasts can require manual setup.

To opt out, revoke the grant. This does not close an already open port.

```sh
adb shell pm revoke --user 0 io.github.patrikthedev.hyperioncapture android.permission.WRITE_SECURE_SETTINGS
```

For a connection-only check with Wireless debugging already on and the supervisor
running, use the following commands. The check does not switch ports or request
a new pairing. A successful check does not prove a cold boot.

```sh
adb shell dumpsys activity service io.github.patrikthedev.hyperioncapture/.SupervisorService --check-local-adb
adb shell logcat -d -s CaptureBoot
```

## Settings

The settings screen is built with Compose for TV and Material 3 (`androidx.tv:tv-material`).
The left pane shows live status: whether frames reach Hyperion, the current
capture source (for example "Input signal · Dolby Vision"), the target, and the
agent's last log lines. The right pane is a list of settings driven by the
D-pad: capture on/off, the Hyperion server (host and port dialog), the capture
source, and frame rate, resolution and priority as stepped sliders that move
with left and right. Changes apply after a short pause, which restarts the
agent.

Protected (HDCP) input can't be captured: the screen then shows "Protected
content: capture blocked", and capture resumes on its own when the protected
source stops.

Every field can also be set from adb:

```sh
adb shell am start -n io.github.patrikthedev.hyperioncapture/.MainActivity \
  --es host 192.168.1.20 --ei port 19400 --ei priority 150 --ei fps 60 \
  --es capture_point auto --ei output_height 180 --ez enabled true
```

`capture_point` is `auto` (the default: the input signal with SDR/HDR10/Dolby
Vision detection, falling back to the TV's picture for menus and TV apps),
`source` (the input signal only, 30 fps) or `output` (the TV's final picture,
60 fps, dim with HDR input). See the main README for details.

## Security

The app holds an adb key that the TV trusts, which gives it shell access to the
TV. That's inherent to this design: shell is what the capture HAL requires.
adbd on 5555 only accepts approved keys, but keep the TV's network isolated and
only allow the Hyperion port out of it.
