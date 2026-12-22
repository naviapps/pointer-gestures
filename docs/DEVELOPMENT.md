# SDK development and acceptance

Use this guide to verify SDK changes and published commits. For application
integration, see the [Rust and macOS guide](../README.md), the
[Windows guide](WINDOWS.md) or the [Web guide](WEB.md).

## Development setup

Use the [pinned Rust toolchain](../rust-toolchain.toml) and mise 2026.10.15 or
later. See [the task definitions and tool versions](../mise.toml).

```sh
mise trust mise.toml
mise install
mise exec -- cargo fetch --locked
mise run check
RUSTDOCFLAGS="-D warnings" mise exec -- cargo doc --workspace --all-features --no-deps --locked --offline
```

Use `mise run check-source` for Rust checks alone. The quality task installs
its pinned lint tools when needed.

The shared tooling revision and distribution commands are defined in
[`sdk-tooling.toml`](../sdk-tooling.toml).

## Distribution verification

On macOS ARM64 use a clean, committed checkout with full Git history. Run
`mise run check-distribution` for Rust documentation, original dependency
notices, headless probe compilation and independent Rust and Web consumers.
Run the installed Git consumers individually from the SDK checkout.

```sh
mise run sdk-tooling -- rust-consumers --plan portable
mise run sdk-tooling -- rust-consumers --plan rendering
mise run sdk-tooling -- rust-consumers --plan macos
```

The `portable` plan checks recognition alone and combined recognition and raster
rendering, including their shared snapshot type. The `rendering` plan runs the
[standalone preview](../fixtures/consumers/rust/rendering/src/main.rs) with only
the rendering crate declared as a direct dependency. Each mode excludes macOS
and Windows adapters and the macOS run-loop crate from the consumer's normal
dependency graph.
The macOS plan runs the [native adapter fixture](../fixtures/consumers/rust/macos/src/main.rs)
on the main thread. It constructs and closes both adapters without starting
capture or opening windows. It also drives the opt-in deferred effects queue
with a manual scheduler and synthetic callbacks. See [Web package checks](WEB-DEVELOPMENT.md) and
[Windows acceptance](#windows-acceptance) for their specific commands.

To request the maintainer's hosted distribution workflow for a published
commit on `main`, run this from the SDK checkout at that commit.

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/rust-sdk-tooling \
  -f sdk=pointer-gestures -f "revision=$(git rev-parse HEAD)"
```

## Native macOS input and overlay acceptance

The following tasks compile the probes by default. To exercise actual desktop
input or windows, run in an owned, isolated graphical desktop with the
fixture's required permissions already granted.

```sh
POINTER_GESTURES_NATIVE_INPUT=physical mise run check-macos-input
POINTER_GESTURES_NATIVE_WINDOWS=1 mise run check-macos-overlay
```

Use `vm-virtual` for a provisioned VM pointer driver and confirm the driver's
coordinates in the guest. At the first input probe `READY` right-click inside
the fixture bounds. At the next `READY` right-drag horizontally at least 40
points and release inside the same window. Keep it frontmost and finish each
trial within 20 seconds. The input probe verifies the delivered click and drag.
The overlay probe checks window attributes, painted and cleared pixels and
pending-frame cancellation. An offline guest can run the compiled
`macos_overlay_probe` with the same environment variable and `--owned-desktop`.
Record the SDK revision, macOS build and input source separately from
compilation results.

## Windows acceptance

The native acceptance target is `x86_64-pc-windows-msvc`. On Windows ARM64,
the gate uses ARM64 MSVC tools and runs x64 binaries under emulation.

Run from a clean committed checkout with Git history in a prepared Windows
developer shell. Use the [pinned SDK development setup](#development-setup)
and put the pinned Rust toolchain with x64 target libraries on `PATH`.

```powershell
mise trust mise.toml
mise run --skip-tools sdk-tooling -- windows-rust --plan windows
```

The default gate runs headlessly. It fetches locked dependencies, runs x64 Clippy
and workspace tests offline, and links and runs an
[independent Git consumer](../fixtures/consumers/rust/windows/src/main.rs) of both
Windows adapters at the source revision. The fixture checks recognition API
linkage and the inactive overlay's trace boundary. Find the source and target
evidence in the
`pointer-gestures-windows.json` receipt under `.native-build/pointer-gestures-windows-*/`
for local runs. In an owned workspace restored from a verified VM Job Runner
capture, add `--workspace-only` to verify the captured source by fingerprint
and omit the Git consumer.

For a macOS type-check of Windows x64 targets, run the commands below after
development setup. Use the native gate to link and execute the Windows binaries.

```sh
mise exec -- rustup target add x86_64-pc-windows-msvc
mise run check-windows
```

### Desktop probes

Use the desktop probes only in an owned, isolated, unlocked Windows desktop.
This gate builds and runs both probes. The input probe installs global hooks
and sends input to its own receiver. The overlay probe checks pixels,
click-through behavior, focus and teardown.

```powershell
mise run --skip-tools sdk-tooling -- windows-rust --plan windows --desktop
```

In the prepared shell, run just the
[recognition probe](../crates/recognition-windows/examples/desktop_probe.rs)
held-release ordering matrix or just the
[overlay probe](../crates/rendering-windows/examples/desktop_overlay_probe.rs).

```powershell
cargo run --locked --offline --release --target x86_64-pc-windows-msvc --package pointer-gesture-recognition-windows --example desktop_probe -- --held-release-stress
cargo run --locked --offline --release --target x86_64-pc-windows-msvc --package pointer-gesture-rendering-windows --example desktop_overlay_probe -- --owned-desktop
```

### Machine-level acceptance

For virtual keyboard, suspend/resume and display-mode checks, use a disposable
unlocked guest with an exclusive execution lease. Set `$controlDir` to a new
empty directory private to the run. Start the probe from the prepared shell
after `cargo fetch --locked`.

```powershell
cargo run --locked --offline --release --target x86_64-pc-windows-msvc --package pointer-gesture-recognition-windows --example desktop_probe -- --acceptance $controlDir
```

1. When `stage.txt` contains `external-escape`, send an Escape down/up from
   the VM's virtual keyboard within 45 seconds. The passive hook must observe
   both events without `LLKHF_INJECTED`. The receiver must receive neither
   key event and the pending click must recover.
2. When `stage.txt` contains `suspend`, suspend and resume the same guest.
   Create `resumed.txt` in the control directory within the 60-second wait.
   The same receiver must see a balanced click.
3. The fixture selects a temporary alternate resolution, checks replay
   coordinates, restores the display mode and runs 256 click/match sessions.
   Retain the result with the source revision and guest configuration.

Reap the probe and restore the guest baseline even on failure. These probes
cover owned-window input and composition. Physical devices, secure desktops,
elevated windows, mixed-DPI multi-monitor hardware and product actions require
separate evidence.
