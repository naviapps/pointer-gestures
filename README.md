# Pointer Gestures

Independently consumable pointer gesture recognition and rendering libraries for
Rust, with a browser binding. Hosts own application commands, permission
onboarding, product policy, persistence and style. Optional macOS and Windows
adapters own overlay resources when selected.

## Documentation

- Installation and integration for [Rust](#rust-installation),
  [macOS input](#native-macos-recognizer), [Windows](docs/WINDOWS.md) and
  [the browser](docs/WEB.md).
- Shared [session measurements and budgets](#session-measurements-and-budgets)
  and [input and geometry](#input-and-geometry-contracts).
- SDK [development and acceptance](#development-and-acceptance),
  [browser builds](docs/WEB.md#build-and-verify) and [Windows acceptance](docs/WINDOWS.md#run-native-acceptance).

## Interfaces

| Interface                                  | Responsibility                                                                     |
| ------------------------------------------ | ---------------------------------------------------------------------------------- |
| Rust `pointer-gesture-recognition`         | Safe matcher, movement, serial state machine, startup and ordered replay policy    |
| Rust `pointer-gesture-recognition-macos`   | macOS event tap, run-loop deadlines, startup retries and native input recovery     |
| Rust `pointer-gesture-recognition-windows` | Windows hooks, bounded delivery and native input recovery                          |
| Rust `pointer-gesture-rendering-windows`   | Optional transparent desktop overlay and dedicated native resource ownership       |
| Rust `pointer-gesture-rendering`           | Pattern/live geometry, bounds, presentation cadence and optional CPU rasterization |
| Rust `pointer-gesture-rendering-macos`     | Optional AppKit overlay windows, display lifecycle and presentation                |
| Web `@naviapps/pointer-gestures`           | Shared recognition/geometry through an independent Wasm adapter                    |

Windows native checks target x64 and record whether the host ran the executable
natively or under x64 emulation on ARM64.

For an existing C consumer pinned to the previous SDK, see the
[installation and acceptance guide at that revision](https://github.com/naviapps/pointer-gestures/blob/f583682d9bf9eb37d837aaf2a59d0015b03a91a2/README.md#c-installation-on-macos).

## Repository layout

The recognition and rendering packages under `crates` separately own portable
logic and macOS and Windows resources.
`bindings/web` owns the browser adapter and its Wasm crate in the shared Rust workspace.
External package consumers live in `fixtures/consumers`. Distribution
drivers and their tests live in `distribution`, and integration guides live in
`docs`. The pinned SDK Tooling package supplies the original Rust runtime notices
and their provenance. Git ignores generated output under `.native-build` and
`.web-build`.

## Rust installation

Select either or both workspace packages from the same Git source:

```toml
[dependencies]
pointer-gesture-recognition = { git = "https://github.com/naviapps/pointer-gestures", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
pointer-gesture-rendering = { git = "https://github.com/naviapps/pointer-gestures", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
```

Replace both placeholders with the same complete 40-character published revision
accepted by your host. The recognition engine accepts monotonic
nanoseconds and returns ordered effects; it has no OS input, wall-clock, callback,
UI or persistence dependency. Rendering depends on that safe crate for shared values.
Rendering's default feature set is geometry only. Enable `features = ["raster"]`
on the rendering dependency to draw shared paths into bounded premultiplied
RGBA8 images with antialiasing and round joins and caps. It uses tiny-skia
without PNG, file or network dependencies.

From a clean, complete SDK checkout with the pinned compiler, fetch the locked
registry helper dependencies from an SDK Tooling checkout at the revision in
[`sdk-tooling.toml`](sdk-tooling.toml). Run both commands with the same Cargo home.

```sh
mise exec -- cargo fetch --locked --manifest-path ../sdk-tooling/crates/cargo-registry/Cargo.toml
mise run sdk-tooling -- rust-c-consumers --language rust
```

The check validates recognition-only, default geometry and explicit raster
consumers in an isolated workspace.
Ordinary Cargo users need no SDK developer tools. See the
[native macOS recognizer](#native-macos-recognizer) for AppKit input integration.

### Native macOS recognizer

Add `pointer-gesture-recognition-macos` from the same Git revision as the
portable crates. Pass a `MainThreadMarker`, a recognition configuration, retry
delays and a `RecognizerHost` to `Recognizer::new`. Use
`RecognizerOptions::default()` for standard native delivery. After permission
and activation checks, call `command(Command::Start)` on the AppKit main thread.
An accepted start can schedule a retry. Read the current lifecycle and failure
state with `Recognizer::snapshot` via `Snapshot.lifecycle` and `start_failed`.

Press selection supplies enablement, modifier approval, a matcher snapshot and a
host lease. The recognizer keeps that selection for the press and delivers
ordered `Update` values with borrowed trace and session data.

Copy or clone borrowed data during a callback before keeping it. Replay posts
immediately by default. A host that supplies a replay queue takes ownership
synchronously and delivers each operation once in FIFO order on the main thread,
including after capture stops. Call `command(Command::Stop)` before deactivation
and `Recognizer::close` when finished.

#### Native macOS input acceptance

Run in an owned, isolated graphical session where the fixture already has
permission to observe and post pointer events (Input Monitoring and Accessibility
as required by the OS). Use a physical pointer or a separately provisioned VM
pointer driver and name the source on the command line.

```sh
POINTER_GESTURES_NATIVE_INPUT=physical mise run check-macos-input
```

Use `vm-virtual` for a VM pointer driver. Confirm its input coordinates against
the guest pointer before starting and retain the driver log with the result.
Each `READY` line gives the target bounds in guest screen points from the primary
display's top-left. Right-click once in the fixture window, wait for the next
`READY`, then right-drag horizontally at least 40 points and release inside the
same window. Keep the window frontmost and leave other input idle. Each trial
allows 20 seconds. Record the exact SDK revision and macOS build with the output.

A passive session tap records incoming input while the SDK's active tap handles
it. The fixture checks the below-threshold click and unmatched drag outcomes,
the delivered event order and endpoints, and the distinct replay markers AppKit
receives. It finishes offered operations in FIFO order through the SDK's default
HID delivery path, reports the declared source and leaves input driving to the
operator or VM.
A run without the environment variable only compiles the Rust example. This
check covers ordinary right-button input in one owned window.

### Native macOS overlay

Add `pointer-gesture-rendering-macos` from the same Git revision as the portable
rendering crate. Create a `DesktopOverlay` on the main thread and supply sRGB
appearance and cadence for each display. Activate it and pass a Rust
`OverlayTrace` to `update`. Pass `None` for an ordinary hide or set `discard`
to clear immediately. The adapter owns display observation, click-through windows
and scheduled presentation. Use `request_refresh` after changing host preferences
and `deactivate` to close the windows.

Run the native overlay fixture in an owned, isolated macOS desktop with a
logged-in user.

```sh
POINTER_GESTURES_NATIVE_WINDOWS=1 mise run check-macos-overlay
```

The Rust probe checks the window's attributes, painted and cleared pixels,
and cancellation of queued work on deactivation. Without the flag the task
compiles the probe. For an offline VM, transfer that same executable and run it
with `POINTER_GESTURES_NATIVE_WINDOWS=1` and `--owned-desktop`.

### Host-driven recognition

Use `Engine::press` to submit a button-down with the enablement and modifier flags
for that press. Use `Event::Policy` to set admission for future ordinary downs.
Apply each output's disposition, deliver effects in order and schedule
`Event::Tick` at the reported deadline.

Use `replay_plan` to turn a replay request into a bounded sequence of native
button phases and coordinates. Deliver the recovery effects from `Event::Stop`
or `Engine::close` before tearing down host input. Returned outputs own their
data and can outlive the engine.

Use `Matcher::register` to replace an existing exact registration, or
`Matcher::register_if_absent` to keep its identifier and use the proposed one
only for a new pattern.

## Browser usage

The separate Web binding reuses the safe Rust recognition and rendering libraries.
Its source-pinned package includes JS, TypeScript declarations, Wasm, checksums and
runtime notices. Consumers can vendor that artifact without building Rust or accessing
private Git during ordinary website builds. DOM events, drawing and product examples
remain host-owned. See the [browser binding guide](docs/WEB.md) for the API and build checks.

## Session measurements and budgets

Recognition retains a coordinate-free report of the latest completed retained
session in `Output.last_session` in Rust and `GestureUpdate.lastSession` on the
Web. It distinguishes matches,
recording, ordinary clicks, unmatched prefixes, cancellation, stop, replacement,
total and idle expiration, malformed releases and direction-budget recovery. Elapsed
time starts at the original press and idle time at the last changed finite point;
tuning resets do not rewrite measurements. Sample count includes admitted finite
press, move and release events. Maximum axis displacement uses the caller's
coordinate units. The report includes the accepted direction runs, any rejected
direction, whether the start threshold was crossed and the recording mode at the press.

Reports own their data. They persist through later
snapshots and input until another retained session ends. Compare the nonzero,
wrapping engine-local generation; this is a latest value, not an event history or
proof of successful OS input recovery or host command execution. No measurements
are persisted or transmitted by the SDK.

The direction budget defaults to 64 and must be in 1..4096. It is captured at
button-down, independently of the raw point budget, so unlimited-duration recording
cannot grow accepted directions or endpoints indefinitely. Attempting another
turn requests ordinary input recovery, hides the trace and never matches. Tuning
changes apply the new direction budget to subsequent sessions. Registration accepts
1..4096 direction runs and rejects consecutive equal directions that recognition
cannot emit. Choose a session budget large enough for registered patterns.
Reducing the raw point limit trims the current trace immediately and bounds
recovery. Recovery retains the press and at least one recent point.

## Input and geometry contracts

Patterns match exactly; duplicate registration replaces the previous command.
Matchers support exact removal and clearing. Copies and active sessions keep their
captured registrations, and removed slots are reused during repeated edits.
Use Rust `validate_pattern` or Web `validatePattern` to validate without
mutation. Rejected registrations preserve commands and captured sessions.
Repeated-run errors identify the zero-based second run of the first pair.
Invalid lengths have no error index, and invalid foreign values identify
their first input index.

Recognition context identifiers are opaque, exact strings, including empty strings.
Hosts own validation and normalization. Use an absent context when no identity exists.
Web passes through normal pointer input when the active matcher has no patterns.
Rust hosts select `Configuration::passes_through_empty_matcher` explicitly.
Recording still admits input when recognition policy allows it.
Active input retains its matcher, context, recording mode and press metadata.
Changing future policy must not silently replace an in-progress session. In
recording mode, a finite release may reach the start distance after an earlier
changed drag sample. A release alone does not start recording, and releases never
start normal matching. Non-finite presses and motion pass through. A non-finite release for retained input consumes
and interrupts it, using only finite history for recovery and never emitting a match.
Cancellation ignores pointer coordinates. Cancellation/overflow must preserve consumed-input recovery.
Keep native replay outside hook callbacks and report partial injection explicitly.

Coordinates increase downward. Finite endpoints keep their dominant direction
when the axis distance exceeds the representable range. Pattern previews and
live traces project straight segments onto the X/Y axes; platform/view transforms
belong at adapter boundaries.
Visible traces require at least one direction, finite points and matching
point/direction counts. Deliver recognition publications in order. Rust's
presentation reducer coalesces ordinary motion and publishes direction changes
and rate-limited large movements immediately.

Use `OverlayTrace::path_relative_to` to plan an immutable trace relative to a
drawing origin. The origin is subtracted before geometry projection and rounding.
The resulting path owns its commands and can outlive the trace.

A normal hide publishes any queued final trace first. When a trace is visible,
its hide deadline is two cadence intervals after the last visible publication.
A discard clears visible and queued geometry and cancels pending deadlines
immediately. Interrupted sessions do not emit matches. Configuration and
previously returned snapshots remain valid after a discard.

Hosts supply cadence in seconds and pointer lag in their coordinate units.
Reconfiguring cadence preserves visible and queued geometry and recomputes
deadlines from the last presentation. It returns any newly due update immediately.
Rust owns the geometry, visibility bounds and nanosecond deadlines. Native
adapters own clocks and graphics/window resources.

See the [Windows integration guide](docs/WINDOWS.md) for ownership and
desktop-input requirements.
Private SDK diagnostics must not contain host secrets or unrelated user input.
Do not change global DPI, sharing, permissions or security settings for validation.

## Development and acceptance

For Rust changes, use the [pinned Rust toolchain](rust-toolchain.toml), run
`cargo fetch --locked` once, and run `mise run --skip-tools check-source` for workspace
formatting, tests and Clippy, including the Web Rust features. The task only uses Cargo.

For the full macOS checks, review [`mise.toml`](mise.toml) and run these commands
from the checkout with mise 2026.10.15 or later.

```sh
mise trust mise.toml
mise install
mise exec -- cargo fetch --locked
mise run check
```

`mise run check` runs the Rust source checks and shared quality checks. Use
`mise run sdk-tooling -- quality check` to run quality checks alone or
`mise run sdk-tooling -- quality format` to apply formatting. The first run
downloads the public SDK Tooling revision pinned in [`sdk-tooling.toml`](sdk-tooling.toml)
without GitHub credentials. The quality checks exclude vendored code and original
notices.

### Distribution verification

The `[distribution]` section of [`sdk-tooling.toml`](sdk-tooling.toml) defines the
hosted acceptance commands. From a clean, committed checkout with full Git
history on macOS ARM64, run the hosted distribution gate locally.

```sh
mise run check-distribution
```

The gate checks retained macOS dependency notices and Rust documentation. It
compiles both macOS probes for Apple Silicon and Intel without opening a desktop
and exercises installed Rust and Web consumers. The Rust fixture resolves the
selected Git revision into an isolated cache.

The Web producer and package verifier live in `distribution/web-package`.
The Web tasks fetch its locked Rust dependencies
before invoking Cargo offline. Run `mise run check-web-verifier` to test the shared
package contract and the pinned Node Wasm validator. For a pinned package, see the
[standalone Rust verifier](docs/WEB.md#consume-an-artifact).

Run the hosted macOS and Windows distribution checks from the SDK checkout at
the intended commit on `main`:

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/sdk-tooling \
  -f sdk=pointer-gestures -f "revision=$(git rev-parse HEAD)"
```

See [Windows native acceptance](docs/WINDOWS.md#run-native-acceptance) to build
and run the x64 Rust tests. Run opt-in desktop probes in an owned, isolated
session. Record native execution and exact-source CI separately from compilation.
For documentation-only edits, check Rust API documentation with
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked --offline`.

The [registry upstream notice inventory](ThirdParty/registry-upstream-notices.json)
supplies original license files and source provenance for native Rust consumers.
The Web package includes original notices selected from the locked archives of
packages reported by Cargo during compilation. The build reads
`COPYRIGHT-library.html` from the installed Rust compiler and checks it against
the [pinned Rust notice provenance](https://github.com/naviapps/sdk-tooling/blob/9835b18588399fb4469507954c869ffcbe44694c/sdk_tooling/rust-notices/1.100.0/provenance.json).

### Test responsibilities

See [AGENTS.md](AGENTS.md#test-ownership) for test ownership. GitHub Actions runs
Rust source checks on macOS and Windows x64 for pushes and pull requests targeting
`main`. The maintainer distribution workflow also verifies the independent Rust
consumer and checks the Web package in Chromium on macOS.
Use the distribution setup for `mise run check-web`. See the
[Windows native checks](docs/WINDOWS.md#run-native-acceptance) for local x64 or emulated
x64 validation and opt-in desktop probes.

## Shared tail updates and Windows observations

Use `OverlayTrace::with_tail` when only the latest pointer position changes.
The returned immutable snapshot
shares geometry and cached bounds. Non-finite tails are rejected. Previous
snapshots stay valid. Run `cargo bench -p pointer-gesture-rendering --bench trace_updates`
to measure geometry-update allocations and CPU time.

Windows Rust consumers can duplicate a wait-only notification handle and
integrate it with their own event loop. Consume frames serially and deliver
effects in order. Drain until the reader reports pending before waiting again.
Stop capture explicitly and drain final frames before handling completion or a
terminal error. The adapter resets readiness and consumers close their duplicates.

The Windows guide covers [press context](docs/WINDOWS.md#native-rust-press-context),
[bounded delivery and recovery](docs/WINDOWS.md#native-input-recovery) and
[diagnostic evidence](docs/WINDOWS.md#native-rust-diagnostic-evidence).

## License

This SDK is licensed under the [MIT License](LICENSE). Keep each artifact's
bundled third-party notices when redistributing it.
