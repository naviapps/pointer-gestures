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

Use `mise run check-source` for Rust checks alone. Its `check-features` task uses
the pinned cargo-hack to compile all targets of the rendering and Web crates
individually, with and without their optional features. Use `mise run check-quality`
for document/config formatting, unused dependency checks and workflow lint.
Use `mise run format` to format Rust sources, documents and configuration.
The source check also verifies formatting in the Web packager and Rust consumer workspaces.
The feature, quality and format tasks install their pinned tools when needed.

The [SDK checks workflow](../.github/workflows/check.yml) runs `check-quality` and
`check-web-verifier` on Ubuntu, `check-source` on macOS 27, and x64 Rust workspace
tests on Windows.
Push and pull request checks also verify Markdown links. A manual workflow run
includes the quality job when selecting all platforms.

## Distribution verification

Run `mise run check-package` to assemble and verify the seven Rust crate
archives with Cargo, with their optional features enabled. The Web binding
and package producer are private; the npm package has its own checks. Git
checkout dependencies remain the development installation method until crates.io
versions are published. Cargo resolves the packaged interdependent crates from
its temporary registry during verification.

On macOS ARM64 use a clean, committed checkout with full history for
`mise run check-distribution`. It runs package checks, Rust documentation,
original dependency notice collection, headless probe compilation, and independent
Rust and Web consumer checks. The direct `check-notices` task uses the exact
[Cargo License Notices](https://crates.io/crates/cargo-license-notices) version
in [`mise.toml`](../mise.toml).

The standalone Cargo workspace in `fixtures/consumers/rust` tests independently
resolved Rust dependencies. Run its portable consumers on macOS or Linux and
the matching native consumer on macOS or Windows.

```sh
mise run check-rust-consumers
mise run check-macos-consumer
```

The portable fixture checks recognition alone and combined recognition and
raster rendering, including their shared snapshot type. Cargo tree verifies the
recognition-only and geometry-only graphs exclude raster and native dependencies,
and that the raster graph activates tiny-skia. The macOS and Windows consumer
graphs verify the expected native adapters and their rendering backends. The
[standalone preview](../fixtures/consumers/rust/rendering/src/main.rs) declares
only the rendering crate as a direct dependency. The macOS
[native adapter fixture](../fixtures/consumers/rust/macos/src/main.rs) runs on
its main thread. It constructs and closes both adapters without starting capture
or opening windows. It also exercises the opt-in deferred effects queue with a
manual scheduler and synthetic callbacks. See [Web package checks](WEB-DEVELOPMENT.md)
and [Windows acceptance](#windows-acceptance) for their specific commands.

The [manual distribution workflow](../.github/workflows/check-distribution.yml)
runs the SDK's Linux, macOS and Windows distribution checks at the selected
Git revision. To check the current published `main` revision, run:

```sh
gh workflow run check-distribution.yml --ref main
```

To test the independent clients and SDK from the same published commit, run
`sh scripts/check-git-consumers.sh FULL_COMMIT_SHA`.

On Linux, use `mise run check-linux-distribution` to run the package, portable
Rust and installed npm checks. On Windows use `mise run check-windows-distribution`
from the prepared shell described below.

## Legal notice inputs

The repository retains the upstream originals and their provenance in
[`legal/registry-supplements`](../legal/registry-supplements/catalog.json) and
[`legal/rust-runtime`](../legal/rust-runtime/provenance.json). Distribution checks
supply the registry catalog explicitly. Every catalog entry must match a package
identity and archive checksum in the product workspace's `Cargo.lock`. When
changing dependencies, review the affected entries, original files and Git
provenance. When changing the Rust toolchain pin, update the retained originals
and provenance together. Keep original bytes intact. The Web producer verifies
the retained runtime version against `rust-toolchain.toml`, checks the installed
Rust library copyright report and records the repository-relative legal input
hashes in its package receipt.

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

The native acceptance target is `x86_64-pc-windows-msvc`. Use native 64-bit
PowerShell on Windows and select the Visual Studio developer environment with
`-host_arch=x64 -arch=x64` on x64 or `-host_arch=arm64 -arch=x64` on ARM64
for `VsDevCmd.bat`. The gate checks its selected linker and the pinned native
Rust toolchain. On ARM64, the x64 binaries run under emulation.

Run from a clean committed checkout in a prepared Windows developer shell.
Use the [pinned SDK development setup](#development-setup) and put the pinned
Rust toolchain with x64 target libraries on `PATH`.

```powershell
rustup target add x86_64-pc-windows-msvc
mise run check-windows-native
```

The headless gate fetches locked dependencies, runs x64 Clippy and workspace
tests offline, and builds and runs an [independent Rust consumer](../fixtures/consumers/rust/windows/src/main.rs)
of both Windows adapters from its own Cargo workspace. It checks recognition API
linkage and the inactive overlay's trace boundary. Each run builds into a fresh
temporary target directory, links both release probes without executing them
by default, and writes the accepted source revision, input hashes, architecture,
linked executable hashes and any live probe results to `pointer-gestures-windows.json` under
`.native-build/pointer-gestures-windows-*/`. The hosted job uploads the receipt.
Use `-ArtifactsDirectory` with an absolute path to retain evidence elsewhere.

The [native gate](../scripts/check-windows.ps1) also accepts a verified source
capture without Git metadata on an owned worker. Pass its full source commit
and workspace SHA-256 as `-SourceCommit` and `-SourceFingerprint`, or use
`POINTER_GESTURES_SOURCE_COMMIT` and `POINTER_GESTURES_SOURCE_FINGERPRINT`.
The gate records that capture identity and checks its input hashes again before writing the receipt. The independent consumer can also run from the capture.
If an external runner exports a verified capture, map its observed commit, content
SHA-256 and artifact directory to the gate's own arguments. For example, inside
an owned Kiseki VM Runner guest with the SDK source and developer shell prepared:

```powershell
./scripts/check-windows.ps1 -SourceCommit $env:VM_JOB_RUNNER_SOURCE_COMMIT -SourceFingerprint $env:VM_JOB_RUNNER_SOURCE_FINGERPRINT -ArtifactsDirectory $env:VM_JOB_RUNNER_ARTIFACTS_DIR
```

Match the receipt's capture identity against the runner's `workspace.source.contentSha256`
and observed Git commit. Add `-OwnedDesktop` only for an exclusively leased isolated desktop.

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
mise run check-windows-native -- -OwnedDesktop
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
