# Pointer Gestures

Pointer gesture recognition and rendering libraries. One
repository coordinates their shared contracts; the libraries remain independently
consumable. Hosts own application commands, permission onboarding, product policy,
persistence and style. Optional macOS and Windows adapters own overlay resources when selected.

## Documentation

- Installation and consumer examples: [Swift](#swift-installation),
  [Rust](#rust-installation), [C on macOS](#c-installation-on-macos),
  [C on Windows](docs/WINDOWS.md#build-and-inspect-windows-x64) and
  [browser](https://github.com/naviapps/pointer-gestures/blob/main/docs/WEB.md).
- Swift API guides: [recognition](https://github.com/naviapps/pointer-gestures/blob/main/docs/swift-recognition.md),
  [macOS input](https://github.com/naviapps/pointer-gestures/blob/main/docs/swift-macos-input.md),
  [portable rendering](https://github.com/naviapps/pointer-gestures/blob/main/docs/swift-rendering.md),
  [SwiftUI](https://github.com/naviapps/pointer-gestures/blob/main/docs/swiftui.md)
  and [macOS overlays](https://github.com/naviapps/pointer-gestures/blob/main/docs/swift-macos-overlays.md).
- Shared contracts: [session measurements and budgets](#session-measurements-and-budgets)
  and [input and geometry](#input-and-geometry-contracts).
- SDK work: [development and acceptance](#development-and-acceptance),
  [browser builds](https://github.com/naviapps/pointer-gestures/blob/main/docs/WEB.md#build-and-verify) and [Windows development](https://github.com/naviapps/pointer-gestures/blob/main/docs/WINDOWS.md).

## Interfaces

| Interface                                  | Responsibility                                                                     |
| ------------------------------------------ | ---------------------------------------------------------------------------------- |
| Rust `pointer-gesture-recognition`         | Safe matcher, movement, serial state machine, startup and ordered replay policy    |
| Rust `pointer-gesture-recognition-ffi`     | C interface and a complete macOS recognizer with native capture and replay         |
| Rust `pointer-gesture-recognition-windows` | Windows hooks, bounded delivery and native input recovery                          |
| Rust `pointer-gesture-rendering-windows`   | Optional transparent desktop overlay and dedicated native resource ownership       |
| Rust `pointer-gesture-rendering`           | Pattern/live geometry, bounds, presentation cadence and optional CPU rasterization |
| Rust `pointer-gesture-rendering-macos`     | Optional AppKit overlay windows, display lifecycle and presentation                |
| Rust `pointer-gesture-rendering-ffi`       | C interface for portable rendering and native overlays                             |
| Swift `PointerGestureRecognition`          | Main-actor recognition, callbacks and observation                                  |
| Swift `PointerGestureRecognitionMacOS`     | Main-actor bridge for macOS capture and host replay queues                         |
| Swift `PointerGestureRendering`            | Portable rendering values and Rust planning                                        |
| Swift `PointerGestureRenderingSwiftUI`     | Native paths, styling and presentation delivery                                    |
| Swift `PointerGestureRenderingMacOS`       | Optional macOS overlay windows, display lifecycle and trace fanout                 |
| Web `@naviapps/pointer-gestures`           | Shared recognition/geometry through an independent Wasm adapter                    |

Swift requires 6.3 or later on macOS 26 or later.
Windows native artifacts target x64. Native checks record x64 execution on an x64 host
or emulated x64 execution on ARM64. Universal
macOS artifacts include arm64 and x86_64; compilation is separate from native
runtime coverage. The two C ABI crates own their handles independently and export
only their declared functions. Safe Rust consumers do not emit C exports.

## Repository layout

`Sources/<Target>` and `Tests/<TargetTests>` own the Swift interfaces and tests.
The recognition/rendering packages under `crates` separately own portable logic,
C ABI callers in `tests/c`, and Windows resources.
`bindings/web` owns the browser adapter and its Wasm crate in the shared Rust workspace.
External package consumers live in `fixtures/consumers`. Distribution
drivers and their tests live in `distribution`, and cross-language guides live
in `docs`. The pinned SDK Tooling package supplies the original Rust runtime
notices and their provenance.
Git ignores generated output under `Artifacts`, `.native-build` and `.web-build`.

## Swift installation

Check out the published SDK revision in a sibling `pointer-gestures` directory.
Install the [pinned developer tools](#development-and-acceptance), then prepare
both macOS frameworks from the SDK checkout:

```sh
mise exec -- rustup target add aarch64-apple-darwin x86_64-apple-darwin
mise exec -- cargo fetch --locked
mise run prepare-native
```

Add the prepared checkout to the host package:

```swift
.package(path: "../pointer-gestures")
```

Select only the products used by the target:

```swift
.product(name: "PointerGestureRecognition", package: "pointer-gestures"),
.product(name: "PointerGestureRecognitionMacOS", package: "pointer-gestures"),
.product(name: "PointerGestureRendering", package: "pointer-gestures"),
.product(name: "PointerGestureRenderingSwiftUI", package: "pointer-gestures"),
.product(name: "PointerGestureRenderingMacOS", package: "pointer-gestures")
```

Recognition does not require rendering or SwiftUI.

```swift
import PointerGestureRecognition
import PointerGestureRecognitionMacOS

@MainActor
func makeRecognizer() -> GestureRecognizer<String> {
  let source = GestureEventTap()
  var matcher = GesturePatternMatcher<String>()
  precondition(matcher.register(pattern: [.down, .right], match: "show-inspector") == nil)
  return GestureRecognizer(
    eventSource: source,
    configuration: GestureRecognizerConfiguration(
      makeMatcher: { [matcher] _ in matcher },
      onReplayRequested: { source.replay($0) },
      onMatch: { command in print(command) }
    )
  )
}
```

Retain the recognizer and observation tokens. Start/stop capture explicitly. Stop
disconnects the source before delivering consumed-input recovery and retains press
metadata until recovery returns. Custom sources implement the same ordering.
Direct Core Graphics replay can replace a physical release if it already posts
the release for that captured press. A host that queues replay can opt in with
`enqueueReplay(_:accepting:)` when its queue delivers accepted operations once,
in order, including after capture shutdown or host teardown. If the queue refuses
an operation, the host can still replay it directly in the same callback.
Observation cancellation is synchronous on the main actor. No further callback for
that subscription starts after `cancel()` returns, including within the current
notification; a running callback may finish. Destruction elsewhere schedules
actor-owned cleanup. Hosts own permission requests and command execution.

A replacement press recovers the old input before Swift asks for the new press's
host context. The retained session reports `.superseded` in Swift,
`SessionOutcome::Superseded` in Rust and `"superseded"` on the Web.
If recovery handles a newer press or restarts capture, the earlier press passes
through without asking for its host context.

Swift `register(pattern:match:)` returns `nil` on success and Rust
`Matcher::register` returns `Result`. Swift `validationError(for:)`, Rust
`validate_pattern` and Web `validatePattern` validate without mutation.
Empty and excessive patterns have no
index; repeated-run errors identify the zero-based second run of the first pair.
Foreign invalid direction values identify their first input index. Rejected
registrations preserve commands and captured sessions. Web registration throws
`GesturePatternError` with `reason` and `index` for invalid patterns.

## Optional macOS overlay resources

```swift
import PointerGestureRenderingMacOS
import PointerGestureRenderingSwiftUI

@MainActor
func makeOverlays() -> GestureOverlayCoordinator {
  GestureOverlayCoordinator(configurationProvider: { display in
    GestureOverlayConfiguration(
      minimumAnimationInterval: 1.0 / Double(max(60, display.maximumFramesPerSecond)),
      strokeStyle: GestureStrokeStyle(lineWidth: 4)
    )
  })
}
```

Retain the coordinator. Call `configureOverlays(gestureRecognizer:)` only when the
host's activation and permission policy allows it; call `removeOverlays()` at the
end of that lifetime. Construction is inactive. The adapter shares one recognition
subscription across primary-first display snapshots, filters through Rust, and
owns transparent, nonactivating, click-through windows. Removal synchronously
cancels subscriptions before closing resources; release also tears down the adapter.
See the [macOS overlay guide](https://github.com/naviapps/pointer-gestures/blob/main/docs/swift-macos-overlays.md)
for configuration changes, injected resources and native validation.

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

From a clean, complete SDK checkout with the pinned compiler,
`mise run sdk-tooling -- python -m distribution.rust_consumer` validates recognition-only, default geometry and explicit
raster consumers in an isolated workspace. Ordinary Cargo users need no SDK developer tools.

## C installation on macOS

[Prepare the frameworks](#swift-installation) at the selected revision. Copy the
desired `.framework` from the `macos-arm64_x86_64` slice of its
`Artifacts/*.xcframework` into a client-owned framework directory. Preserve its
symlinks and resources. Each framework includes its own public header and runtime
notices and supports arm64 and x86_64 on macOS 26 or later.

For recognition, include `<CPointerGestureRecognition/pointer_gesture_recognition.h>`.
Set `FRAMEWORKS` to the absolute directory containing the copied framework and
compile your own `client.c`:

```sh
xcrun clang -std=c11 -mmacosx-version-min=26.0 -F "$FRAMEWORKS" client.c \
  -framework CPointerGestureRecognition -Xlinker -rpath -Xlinker "$FRAMEWORKS" -o client
```

For rendering, include `<CPointerGestureRendering/pointer_gesture_rendering.h>`
and link `-framework CPointerGestureRendering`. Link both only if the client uses
both APIs. Keep the framework and header from the same SDK revision. Once the
framework has been built, the installed C client uses only the native artifact
and macOS system tools.

### Native macOS recognizer

`pointer_gesture_recognition_macos_recognizer_create` combines the recognition
engine, session event tap, run-loop deadlines, startup retries and replay. Call
the recognizer on the main thread and start it after the host's permission and
activation checks. The press selection callback can supply enablement, modifier
approval, a matcher and a host lease. Rust takes a matcher snapshot for the
press and holds the lease through any matching callback. Stop capture before
deactivation and destroy the handle when finished.

Observe ordered trace publications and final state through the borrowed update.
Copy any retained values during the callback. Replay posts immediately by
default. A host that supplies an offer callback owns the operations and must
finish them once in FIFO order on the main thread, including after stop.
The installed header documents the command and update fields.

### Native macOS overlay

The recognition and rendering frameworks link independently. A graphical AppKit
host can create an inactive overlay with
`pointer_gesture_rendering_macos_overlay_create` and supply sRGB appearance and
cadence for each display. Activate it on the main thread and submit rendering
trace handles, ordinary hides or immediate discards. The adapter owns display
observation, click-through windows and scheduled presentation. Refresh the
style after changing host preferences and deactivate to close the windows.

The rendering framework retains trace geometry while it needs it. The caller
can release the submitted trace handle after each update. A native recognizer
observer can retain its current trace with
`pointer_gesture_recognition_macos_recognizer_copy_trace` and convert the
borrowed geometry through `pointer_gesture_rendering_trace_from_snapshot`.
Keep the headers and frameworks at matching SDK revisions.

### Host-driven recognition

Use `POINTER_GESTURE_RECOGNITION_PRESS_WITH_POLICY` for
submitting a button-down and its enabled/modifier flags in one step. The flags
apply only to that press. Event kind 8 still sets the policy for ordinary down
events.

Use `pointer_gesture_recognition_replay_plan` to turn a replay request into native input phases.
Pass a caller-owned buffer of `POINTER_GESTURE_RECOGNITION_MAX_REPLAY_STEPS`
elements to receive the bounded sequence of button phases and coordinates.
Matcher registration returns the assigned identifier alongside validation.
Pass zero for `keep_existing`
to replace an identifier, or pass a nonzero value to keep an existing registration's
identifier and use the proposed one only for a new pattern.

For recognition, deliver the recovery output from the Stop event
(`PointerGestureRecognitionEvent.kind = 5`) before tearing down host input.
`pointer_gesture_recognition_engine_destroy` releases the engine without
requesting recovery. Owned output frames remain valid after engine destruction.
`pointer_gesture_recognition_matcher_apply` applies ordered edits using
caller-owned direction, edit and result buffers. Each rejected edit reports a
validation failure and later edits still run. Recognition ABI 15 includes
ordered drag transitions for adapters that retain Core Graphics events.

`pointer_gesture_recognition_frame_view` includes the final state and last session
report. Publication effects use the same state layout for intermediate snapshots.
Use `pointer_gesture_recognition_frame_copy_trace` to retain immutable trace
buffers after freeing a frame, and release the returned owner with
`pointer_gesture_recognition_trace_destroy`.

From a clean committed SDK checkout on owned macOS,
`mise run sdk-tooling -- python -m distribution.c_consumer` validates separate
recognition and rendering clients against copies of the prepared frameworks
with Clang from the macOS developer tools.

## Browser usage

The separate Web binding reuses the safe Rust recognition and rendering libraries.
Its source-pinned package includes JS, TypeScript declarations, Wasm, checksums and
runtime notices. Consumers can vendor that artifact without building Rust or accessing
private Git during ordinary website builds. DOM events, drawing and product examples
remain host-owned. See [Browser binding](https://github.com/naviapps/pointer-gestures/blob/main/docs/WEB.md) for the API and build checks.

## Session measurements and budgets

Recognition retains a coordinate-free report of the latest completed retained
session: `Output.last_session` in Rust, `PointerGestureRecognitionFrameView.session_report` in C,
`GestureRecognizerState.lastSessionReport` in Swift and `GestureUpdate.lastSession`
on the Web. It distinguishes matches, recording, ordinary clicks, unmatched
prefixes, cancellation, stop, replacement,
total/idle expiration, malformed releases and direction-budget recovery. Elapsed
time starts at the original press and idle time at the last changed finite point;
tuning resets do not rewrite measurements. Sample count includes admitted finite
press, move and release events. Maximum axis displacement uses the caller's
coordinate units. The report includes the accepted direction runs, any rejected
direction, whether the start threshold was crossed and the recording mode at the press.

Reports own their data (C views borrow the frame). They persist through later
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
captured registrations; removed slots are reused during repeated edits. Swift
retains only its generic commands while Rust owns matching and mutation.
Recognition context identifiers are opaque, exact strings, including empty strings.
Hosts own validation/normalization; use an absent context when no identity exists.
Swift and Web pass through normal pointer input when the active matcher has no
patterns. Swift enables this by default and lets hosts set `passesThroughEmptyMatcher`
to false. Rust hosts select `Configuration::passes_through_empty_matcher` explicitly.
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

Plan an existing immutable rendering trace relative to a drawing origin with
Rust `OverlayTrace::path_relative_to` or C `pointer_gesture_rendering_trace_path`.
The origin is subtracted before geometry projection and rounding. The path owns
its commands and can outlive the trace. Free the resulting geometry with
`pointer_gesture_rendering_geometry_destroy`. Rendering ABI 10 returns overlay
updates by value. Each non-null result trace is owned, including when the trace
is unchanged. Release it with `pointer_gesture_rendering_trace_destroy`.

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

See the Swift API guides linked [above](#documentation), C fixtures under `crates/*-ffi/tests/c`, and
[Windows integration](https://github.com/naviapps/pointer-gestures/blob/main/docs/WINDOWS.md) for ownership and desktop-input requirements.
Private SDK diagnostics must not contain host secrets or unrelated user input.
Do not change global DPI, sharing, permissions or security settings for validation.

## Development and acceptance

For Rust changes, use the [pinned Rust toolchain](rust-toolchain.toml), run
`cargo fetch --locked` once, and run `mise run --skip-tools check-source` for workspace
formatting, tests and Clippy, including the Web Rust features. The task only uses Cargo.

For the full macOS checks, review `mise.toml` and run these commands from the
checkout with mise 2026.10.15 or later.

```sh
mise trust mise.toml
mise install
mise exec -- cargo fetch --locked
```

Run `mise run sdk-tooling -- quality check` or `mise run sdk-tooling -- quality format`.
These commands use the public SDK Tooling revision pinned in
[`sdk-tooling.toml`](sdk-tooling.toml). The first run downloads it without GitHub credentials.
The quality checks exclude vendored code, native artifacts and original notices.

On macOS, install the [Darwin Rust targets](#swift-installation) and run
`mise run check`. The check prepares the native frameworks and runs
the Rust source checks, binding validation, strict Swift tests and standalone Swift
consumers. Run `mise run check-bindings` for shared lint and both SDKs' C ABI
fixtures. SDK Tooling compiles the layout fixtures against the generated headers
and runs the ownership fixtures against the XCFrameworks with AddressSanitizer.
The binding check reads the frameworks from `Artifacts/` by default and accepts
an `ARTIFACTS` directory override.

### Distribution verification

The `[distribution]` section of [`sdk-tooling.toml`](sdk-tooling.toml) defines the
hosted acceptance commands. From a clean, committed checkout with full Git
history on macOS ARM64, run the hosted distribution gate locally.

```sh
mise run check-distribution
```

The gate prepares the frameworks, verifies their receipts, runs the distribution-driver tests,
checks Rust documentation and a Swift release build, and exercises installed
Rust, C and Web consumers. The Rust consumer fetches its dependencies into an
isolated cache. The C fixtures load the verified macOS framework binaries.

Run the hosted macOS and Windows distribution checks from the SDK checkout at
the intended commit on `main`:

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/sdk-tooling \
  -f sdk=pointer-gestures -f "revision=$(git rev-parse HEAD)"
```

Run `mise run sdk-tooling -- c-headers generate` to generate the portable and
Windows C headers and Swift module maps locally. The checkout ignores these
copies. `mise run prepare-native` generates or reuses the verified frameworks
and receipts under `Artifacts/`. Use `mise run sdk-tooling -- xcframework --verify`
to verify the frameworks and receipts, and `mise run sdk-tooling -- c-headers check`
to compare portable headers and module maps with the frameworks. To prepare only
recognition, run `mise run sdk-tooling -- xcframework --ensure --product recognition`.
See [Windows native acceptance](docs/WINDOWS.md#run-native-acceptance) to build
and test the x64 SDKs. Windows input and overlay probes require explicit opt-in
in an owned isolated desktop.
Local builds, actual native fixtures and exact-source CI are distinct evidence.
For documentation-only edits, check Rust API documentation with
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked --offline`.

SDK Tooling reads dependency notices from verified Cargo archives at build time.
Each macOS framework includes the original notice bodies verbatim in
`Resources/ThirdPartyNotices.txt`. Windows packages stage the original files in
`licenses/`. The Web package includes original notices selected from the locked
archives of packages reported by Cargo during compilation. The build reads
`COPYRIGHT-library.html` from the installed Rust compiler and checks it against
the [pinned Rust notice provenance](https://github.com/naviapps/sdk-tooling/blob/9835b18588399fb4469507954c869ffcbe44694c/sdk_tooling/rust-notices/1.100.0/provenance.json).

### Test responsibilities

See [AGENTS.md](https://github.com/naviapps/pointer-gestures/blob/main/AGENTS.md#test-ownership)
for test ownership. GitHub Actions runs the same strict Swift tests and standalone
Swift consumers on macOS 26 and 27 after preparing native frameworks from source.
The Windows x64 source job runs Rust checks.
These workflows run on pushes and pull requests targeting `main`.
The maintainer distribution workflow also builds Windows x64 libraries and tests
them with Rust and C consumers. The macOS job verifies the frameworks, runs
installed Rust and C consumers and checks the Web package in Chromium.
Use the distribution setup for `mise run check-web`. See the
[Windows native checks](docs/WINDOWS.md#run-native-acceptance) for local x64 or emulated
x64 validation and opt-in desktop probes.

## Shared tail updates and Windows observations

`OverlayTrace::with_tail` and Swift `replacingTailPoint(with:)`
return immutable snapshots sharing geometry and cached bounds. Use them when only
the latest pointer position changes. Non-finite tails are rejected. Swift's
`GestureOverlayTraceConverter` reuses geometry automatically and clears its
cache on hidden, empty or invalid snapshots. Previous snapshots stay valid.
Swift retains the native snapshot and copies its public direction and point
arrays on demand. Live drawing and snapshot comparison use the native trace.
Run `cargo bench -p pointer-gesture-rendering --bench trace_updates` to compare
allocations and CPU time; it does not measure complete UI/input latency.

Windows Rust and C consumers can duplicate a wait-only notification handle and
integrate it with their own event loop. Consume frames serially and deliver
effects in order. Drain until the reader reports pending before waiting again.
Stop capture explicitly and drain final frames before handling completion or a
terminal error. The adapter resets readiness and consumers close their duplicates.

The Windows guide owns [press context](https://github.com/naviapps/pointer-gestures/blob/main/docs/WINDOWS.md#native-rust-press-context),
[bounded delivery and recovery](https://github.com/naviapps/pointer-gestures/blob/main/docs/WINDOWS.md#native-input-recovery)
and [diagnostic evidence](https://github.com/naviapps/pointer-gestures/blob/main/docs/WINDOWS.md#native-rust-diagnostic-evidence).

## License

This SDK is licensed under the [MIT License](LICENSE). Keep each artifact's
bundled third-party notices when redistributing it.
