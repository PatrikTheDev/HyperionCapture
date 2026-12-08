set dotenv-load := true

default: check

check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace --all-features
    python3 -m unittest discover -s packaging/decky/tests

format:
    cargo fmt --all

# Build the Decky Game Mode frontend after installing its JS dependencies.
decky-build:
    bun run --cwd packaging/decky build

# Assemble a Decky ZIP after the Flatpak bundle has been placed in bin/.
decky-package:
    packaging/decky/build-package.sh

# Build the production OCI image used by the rootful Podman deployment.
podman-build:
    podman build --file packaging/podman/Containerfile --tag localhost/hyperion-capture:dev .

run *args:
    cargo run -- {{args}}

android_target := "armv7-linux-androideabi"

# Lint the MediaTek Android TV build with warnings denied (needs rustup's armv7 Android target).
android-check:
    #!/usr/bin/env bash
    set -euo pipefail
    # Use rustup's toolchain even when another cargo (e.g. Homebrew's) comes first on PATH.
    export PATH="$(dirname "$(rustup which cargo --toolchain stable)"):$PATH"
    cargo clippy --target {{android_target}} --no-default-features --all-targets -- -D warnings

# Build the Android TV agent (needs the Android NDK; set ANDROID_NDK_HOME if not in the default SDK path).
android-build:
    #!/usr/bin/env bash
    set -euo pipefail
    export PATH="$(dirname "$(rustup which cargo --toolchain stable)"):$PATH"
    ndk="${ANDROID_NDK_HOME:-$HOME/Library/Android/sdk/ndk/28.2.13676358}"
    prebuilt="$(find "$ndk/toolchains/llvm/prebuilt" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
    export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$prebuilt/bin/armv7a-linux-androideabi34-clang"
    cargo build --release --target {{android_target}} --no-default-features
    echo "built target/{{android_target}}/release/hyperion-capture"

# Push the Android TV agent to /data/local/tmp (set ADB_SERIAL when several devices are connected).
android-deploy: android-build
    #!/usr/bin/env bash
    set -euo pipefail
    adb ${ADB_SERIAL:+-s "$ADB_SERIAL"} push target/{{android_target}}/release/hyperion-capture /data/local/tmp/hyperion-capture
    adb ${ADB_SERIAL:+-s "$ADB_SERIAL"} shell chmod 755 /data/local/tmp/hyperion-capture

# Build the Android TV app that bundles and supervises the agent (needs JDK 17 and the Android SDK).
android-app: android-build
    #!/usr/bin/env bash
    set -euo pipefail
    export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
    cd packaging/android-tv && ./gradlew --no-daemon assembleRelease
    echo "built packaging/android-tv/app/build/outputs/apk/release/app-release.apk"

# Run the deployed agent on the TV in the foreground, e.g. `just android-run --hyperion-url http://hyperhdr.local:8090/ --fps 60`.
android-run *args:
    #!/usr/bin/env bash
    set -euo pipefail
    adb ${ADB_SERIAL:+-s "$ADB_SERIAL"} shell /data/local/tmp/hyperion-capture {{args}}

# Start a persistent local Hyperion 2.2.1 deployment.
hyperion-up:
    docker compose up --build --detach --wait hyperion

# Stop Hyperion while preserving its configuration volume.
hyperion-down:
    docker compose down

# Remove Hyperion and its persisted test configuration.
hyperion-reset:
    docker compose down --volumes

# Validate HTTP image and FlatBuffers streaming against the local daemon.
integration: hyperion-up
    HYPERION_INTEGRATION_URL=http://127.0.0.1:8090/ HYPERION_INTEGRATION_FLATBUFFER_PORT=19400 cargo test -p hyperion-client --test live_hyperion -- --ignored

# Clone and configure the Ubuntu DRM/KMS test VM (downloads a large Tart image).
tart-vm-build:
    vm/tart/manage.sh build

# Run the Tart VM in the foreground with its normal display; keep this open.
tart-vm-up:
    vm/tart/manage.sh start

# Run Linux checks, inspect KMS state, and exercise live framebuffer capture.
tart-vm-test:
    vm/tart/manage.sh test

# Stop the Tart VM while preserving its provisioned disk.
tart-vm-down:
    vm/tart/manage.sh stop

# Provision a running guest, or re-run the idempotent provisioner after changes.
tart-vm-provision:
    vm/tart/manage.sh provision

# Open an interactive shell in the running Tart VM.
tart-vm-shell:
    vm/tart/manage.sh shell
