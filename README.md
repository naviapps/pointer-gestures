# Pointer Gestures

Recognize pointer gestures, draw pattern previews and live traces, or combine both
in a desktop or browser application. The host supplies its commands, preferences
and permissions onboarding.

| Use case                                                        | Package and guide                                                                                |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| Recognize input delivered by your own event loop                | [`pointer-gesture-recognition`](#host-driven-recognition)                                        |
| Draw previews, traces or CPU raster images                      | [`pointer-gesture-rendering`](#portable-rendering)                                               |
| Capture macOS desktop input and replay ordinary clicks or drags | [`pointer-gesture-recognition-macos`](#native-macos-recognizer)                                  |
| Present native click-through overlays on macOS                  | [`pointer-gesture-rendering-macos`](#native-macos-overlay)                                       |
| Capture Windows input or draw a desktop overlay                 | [`pointer-gesture-recognition-windows` and `pointer-gesture-rendering-windows`](docs/WINDOWS.md) |
| Recognize or render in JavaScript, TypeScript or Wasm           | [`@naviapps/pointer-gestures`](docs/WEB.md)                                                      |

See [session measurements](#session-measurements-and-budgets) for report
interpretation and [distribution verification](#distribution-verification)
to verify a published SDK revision.

## Rust installation

Choose one revision from the
[published commit history](https://github.com/naviapps/pointer-gestures/commits/main/).
Replace `<PUBLISHED_COMMIT_SHA>` with its complete 40-character SHA. Add the
platform adapters from the same Git URL and revision to your target-specific
dependencies. The [workspace manifest](Cargo.toml) declares the minimum Rust
version. Published source is installed by Git revision. Rust crate packages are
verified locally with Cargo before any crates.io publication.

```toml
[dependencies]
pointer-gesture-recognition = { git = "https://github.com/naviapps/pointer-gestures", rev = "<PUBLISHED_COMMIT_SHA>" }
pointer-gesture-rendering = { git = "https://github.com/naviapps/pointer-gestures", rev = "<PUBLISHED_COMMIT_SHA>" }
```

Rendering provides geometry by default. Add `features = ["raster"]` to the
rendering dependency to also draw CPU images.

To try a standalone example, use the Rust release in the selected revision's
[toolchain file](rust-toolchain.toml). Start outside any Cargo workspace with
Rustup installed.

Use these commands on macOS or Linux.

```sh
sdk_rust=1.100.1
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
rustup toolchain install "$sdk_rust" --profile minimal
cargo +"$sdk_rust" new --edition 2024 pointer-gestures-example
cd pointer-gestures-example
```

On Windows, use the Rust MSVC toolchain, install its
[MSVC prerequisites](https://rust-lang.github.io/rustup/installation/windows-msvc.html)
and use PowerShell for setup.

```powershell
$sdkRust = '1.100.1'
$cargoHome = if ($env:CARGO_HOME) {
    $env:CARGO_HOME
} else {
    Join-Path $env:USERPROFILE '.cargo'
}
$env:Path = "$(Join-Path $cargoHome 'bin');$env:Path"
rustup toolchain install $sdkRust --profile minimal
cargo "+$sdkRust" new --edition 2024 pointer-gestures-example
Set-Location pointer-gestures-example
```

Add the dependency for your chosen example under `[dependencies]` in
`Cargo.toml`. Copy the
[recognition](#host-driven-recognition) or [rendering](#portable-rendering)
example into `src/main.rs` and run `cargo +1.100.1 run` with the selected release.

### macOS adapters

On macOS, use the Xcode command-line tools and create the recognizer or overlay
on the AppKit main thread. Add the adapter for the part you use at the same
revision as the portable crates. Both adapters re-export `MainThreadMarker`.

```toml
[target.'cfg(target_os = "macos")'.dependencies]
pointer-gesture-recognition-macos = { git = "https://github.com/naviapps/pointer-gestures", rev = "<PUBLISHED_COMMIT_SHA>" }
pointer-gesture-rendering-macos = { git = "https://github.com/naviapps/pointer-gestures", rev = "<PUBLISHED_COMMIT_SHA>" }
```

Use the [recognizer guide](#native-macos-recognizer) to configure input capture
and the [overlay guide](#native-macos-overlay) to present traces.

Existing C consumers can find the C installation guide in the README at the
revision they pin.

## Host-driven recognition

Use a single serial engine and one monotonic clock in nanoseconds. Configure one
host-defined button, the start and turn distances in your coordinate units, and
total and idle durations. Zero disables a duration. The button and empty-matcher
policy are fixed when the engine is created. This example submits one synthetic
stroke and checks its command output.

```rust
use pointer_gesture_recognition::{
    Configuration, Direction, Disposition, Effect, Engine, Event, Matcher, Point,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut matcher = Matcher::default();
    matcher.register(&[Direction::Right], 42)?;
    let mut engine = Engine::new(Configuration {
        start_distance: 10.0,
        change_distance: 25.0,
        total_duration_ns: 1_000_000_000,
        idle_duration_ns: 0,
        maximum_points: 256,
        maximum_directions: 64,
        button: 1,
        passes_through_empty_matcher: true,
    })?;
    engine.use_matcher(&matcher);
    engine.step(Event::Start, 0);

    let origin = Point { x: 4.0, y: 8.0 };
    let end = Point { x: 24.0, y: 8.0 };
    let press = engine.press(1, origin, 1_000_000, true, true);
    assert_eq!(press.disposition, Disposition::Consume);
    let motion = engine.step(Event::Move { button: 1, point: end }, 2_000_000);
    assert!(motion.trace.visible);
    let release = engine.step(Event::Up { button: 1, point: end }, 3_000_000);
    assert!(release.effects.iter().any(|effect| matches!(effect, Effect::Match(42))));
    engine.close(4_000_000);
    Ok(())
}
```

### Admission, editing and timing

- Use `press` for per-press enablement and modifier checks, or send
  `Event::Policy` before ordinary `Event::Down`. Use `use_matcher` to select a
  matcher for future presses and `matcher_mut` to edit it in place. If choosing
  the next matcher needs a host callback, call `prepare_replacement_press` and
  deliver its recovery first. Associate host context or commands with the
  retained `input_generation` when their meaning can change mid-stroke.
- Validate a pattern with `validate_pattern` before accepting an edit, or use
  `validate_pattern_length` if only the run count is available. Decode foreign
  direction arrays with `Direction::try_from_codes`, which reports the first
  invalid index.
  `Matcher::register` replaces the identifier for that exact pattern.
  `register_if_absent` returns the existing identifier or inserts the proposed
  one. Use `match_pattern` to query the complete pattern, `remove` to erase one
  registration, and `clear` to remove all registrations. The active session
  keeps its captured matcher through edits.
- Use `Event::Recording(true)` to accept unregistered patterns, including with
  an empty matcher. Enabled recording bypasses the modifier check. Read the
  resulting directions from a new generation in `Output::last_session` with
  `SessionOutcome::Recorded`. The original mode stays with an active press.
- After each output, replace the wakeup with `deadline_ns`, or cancel it when
  absent. Send `Event::Tick` at that deadline. `update_tuning` restarts active
  deadlines when tuning changes or `reset_unchanged` is true. Call
  `Event::Snapshot` afterward to get the current deadline and trace. Invalid
  tuning leaves state intact. Use `validate_tuning`, `validate_direction_limit`
  and `duration_nanoseconds` when accepting settings in seconds, and
  `elapsed_nanoseconds` for a host clock split into seconds and attoseconds.

### Deliver decisions and recover input

Forward physical input with disposition `PassThrough` and suppress input
with disposition `Consume`. Process `Output.effects` in
order. `Publish` carries intermediate trace changes, `Match` identifies a host
command, and the remaining effects restore consumed input. Apply the final
`Output.trace` after those effects. A discard flag clears deferred visible
frames immediately. `InputStage::Pending` means the press is already retained
even before recognition crosses the start threshold.

| Effect                     | Host delivery                                                                                       |
| -------------------------- | --------------------------------------------------------------------------------------------------- |
| `Click { point, .. }`      | Plan the original press and release with `replay_plan` and `ReplayMode::Complete`.                  |
| `Drag { points, .. }`      | Plan a complete drag. It delivers the final move and release at the same location.                  |
| `DragStart { points, .. }` | Use `ReplayMode::Open` to restore a held drag and preserve the order of subsequent physical events. |
| `Release { point, .. }`    | Use `ReplayMode::Release` for a single-point release.                                               |

The replay plan caps sampled coordinates at 64 and preserves the origin and end.
Use `replay_samples` or `replay_points` if you need the sampled coordinates
without button phases.
Exclude your injected events from capture. With a deferred replay FIFO, use
[`OrderedDragState`](crates/recognition/src/ordered_drag.rs) to guard the pending
down, coalesce continuation motion and preserve the release when ownership ends.
The host owns concrete events, release barriers and delivery failures. A custom
event-source adapter can use [`Startup`](crates/recognition/src/startup.rs) to
bind a retry and its completion to the request revision. Schedule the returned
nanosecond delay, yield on zero, and stop and invalidate outstanding attempts
before detaching the source. If retry scheduling fails, report it with
`retry_unscheduled(revision)` so an explicit retry remains available.

Send `Event::Cancel` on interruption, `Event::Stop` when the engine should be
reusable, or call `close` for final teardown. Deliver all recovery effects before
releasing the host input resources. Outputs own their data and can outlive the
engine.

## Portable rendering

Use `pattern` for a fitted static preview. Draw the returned `path` with
the requested stroke width and fill `arrowhead` when present. A small canvas
can omit the arrowhead.

```rust
use pointer_gesture_rendering::{Direction, pattern};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let preview = pattern(&[Direction::Down, Direction::Right], 96.0, 64.0, 8.0, 3.0, true, 1.0)?;
    assert!(preview.path.is_finite());
    assert!(preview.arrowhead.is_some());
    Ok(())
}
```

For live drawing, convert each recognition publication with
`OverlayTrace::from_recognition(previous.as_ref(), trace)`, where `previous`
is your last converted `Option<OverlayTrace>`. The result owns shared direction
and endpoint buffers from the recognition trace and reuses endpoint bounds
when the endpoint buffer is unchanged. A hidden snapshot returns `Ok(None)`.
For raw input geometry, use `OverlayTrace::new` or call `live_trace` directly.
`with_tail` updates just the latest position while sharing coordinates and bounds.

To draw in your view, test `intersects` against its bounds, then use `path`
in the input space or `path_relative_to` to subtract your view origin before
projection. Map the owned `Command` values to your graphics API. Use
`CornerStyle { radius_scale: 0.0 }` for sharp corners. `Path::bounds` encloses
endpoints and cubic control points.

For a CPU bitmap, enable `raster` and pass the path, physical pixel dimensions,
the path-space origin, scale, physical stroke width and straight RGBA8 color to
`raster::stroke`. The returned `RasterImage` contains tightly packed
premultiplied RGBA8 bytes. Use `into_bgra` for native BGRA surfaces. See the
[raster limits](crates/rendering/src/raster.rs) and the
[working recognition, geometry and raster example](fixtures/consumers/rust/portable/src/main.rs).

### Input and geometry contracts

Coordinates increase right and down. Keep one coordinate space for input and
bounds and transform to the view at the drawing boundary. Live geometry requires
finite coordinates and one more endpoint than direction. Non-finite presses and
motion pass through. A non-finite release for retained input interrupts it, uses
finite recovery samples and never matches. Cancellation needs no coordinates.
Recording can cross the start threshold at a finite release after an earlier
changed move. A release alone cannot start recording or normal matching.
Use `resolve_movement` for the dominant direction of two finite points. Equal
axis displacements have no dominant direction.

Use `OverlayState` to coalesce drawing independently of recognition.
Submit each converted publication with `update` and draw when `changed` is
true. Replace the presentation timer with the returned `deadline_ns` even when
`changed` is false. Call `tick` at that deadline. A normal `update(None, now)`
presents any queued final geometry before hiding, up to two cadence intervals
after its visible publication. Use `clear` on a discard for immediate removal.
`reconfigure` recomputes the deadline from the last presentation and can emit
an update during the call. Cadence is in seconds and maximum point lag is in
host coordinate units.

## Native macOS recognizer

Add `pointer-gesture-recognition-macos` and use the AppKit main thread.
Obtain `main` with `pointer_gesture_recognition_macos::MainThreadMarker::new()`
and pass it to
`Recognizer::new(main, configuration, &[0.1, 0.5], host, RecognizerOptions::default())`.
The retry delays are seconds. An empty list disables retries, while a nonempty
list reuses its final delay after exhaustion. Verify that the host can observe and
post input with the required system permissions before starting.

Implement [`RecognizerHost`](crates/recognition-macos/src/recognizer.rs) as follows.

- `select(point, modifiers, recording)` returns the enabled flag, modifier
  decision, matcher and optional application lease for the original press.
  Modifier bits are Command 1, Option 2, Control 4 and Shift 8. Quartz screen
  coordinates use the primary display's top-left origin.
- `matched(identifier, lease)` executes the host command using the saved lease.
- `observe(update)` handles `Update::DiscardVisible` before
  `Update::Trace` and `Update::Snapshot` in callback order. Clone borrowed
  trace, status or report values during the callback if you need them later.
  Host callbacks run synchronously and may reenter the recognizer.

Call `command(Command::Start)` to request capture. A successful return means
the request was accepted. Read `snapshot` or observe lifecycle updates to
distinguish ready, retrying and failed startup. If a retry cannot be scheduled,
the recognizer reports failed startup. If an expiry timer cannot be scheduled,
it cancels the retained input and recovers consumed input. Use `RetryNow` after
a prior start request, `Cancel` to interrupt a press, `Recording(bool)` for
future presses, and `tune` to change mutable recognition settings and retry
delays.
Call `Stop` before deactivation so capture can recover input, and `close` at
final teardown.

The default recognizer looks up the front window and posts replay immediately.
`RecognizerOptions` can override recipient lookup and posting.

To run host actions and replay later in the same FIFO, construct
[`DeferredEffects`](crates/recognition-macos/src/deferred_effects.rs) with your
main-thread scheduler and set `replay_queue: Some(effects.replay_queue())` in
`RecognizerOptions`. The scheduler accepts each drain immediately and runs it
once on a later turn, including drains requested during or before teardown.
Queue host work with `enqueue_action`. Call `cancel_actions` when the host
invalidates queued actions and `close_actions` during teardown to also reject
future actions. Both leave accepted replay in order, and the replay adapter
stays available for late input recovery. Accepted replay keeps its drain alive
after the queue and recognizer are released. An action-only drain releases its
pending work if the last queue owner is dropped. See the
[macOS input example](crates/recognition-macos/examples/desktop_input_probe.rs)
for a scheduler using an AppKit event pump.

A custom `replay_queue` takes ownership synchronously and runs every operation
once, FIFO on the main thread, including after stop or close.

For host-managed recognition with the native event tap, create
[`Capture`](crates/recognition-macos/src/capture.rs) for your button numbers
and return whether each `InputEvent` was consumed. Call `start` to install the
tap. Use `ReplayBatch::new` for replay and `enqueue` for FIFO delivery including
continued motion and release of an open drag. `offer` also supports a
single replay callback that can accept or decline ownership. `inject` dispatches
a supplied Core Graphics event through the same input path. Use `reset_handler`
to invalidate an in-flight dispatch and reset Escape ownership. Call
`stop(recover)` to detach and deliver recovery before releasing the last owner.
The shared [main-run-loop timer](crates/macos-run-loop/src/lib.rs) is available
to native adapters as `pointer-gesture-macos-run-loop`. Use `elapsed_ns` with
one `Instant` origin and `Timer::arm` for one replaceable deadline. Check the
return value for initial scheduling. A callback receives its monotonic time on
a later run-loop turn, or a `TimerError` if an early wake cannot be rescheduled.
`cancel` or dropping the timer removes the pending callback.

## Native macOS overlay

Add `pointer-gesture-rendering-macos` and create `DesktopOverlay::new` on the
main thread with a style provider. The provider receives the display's maximum
refresh rate and returns `MacosOverlayStyle` with straight sRGB color, AppKit
point width, corner scale and cadence. Call `activate` to open click-through
windows and track display changes. You can use the overlay with input from any
source in Quartz screen coordinates.

```rust
use pointer_gesture_rendering_macos::{DesktopOverlay, MacosOverlayStyle, MainThreadMarker};

fn overlay(main: MainThreadMarker) -> DesktopOverlay {
    DesktopOverlay::new(main, |maximum_frames_per_second| MacosOverlayStyle {
        red: 0.2,
        green: 0.5,
        blue: 1.0,
        alpha: 0.9,
        line_width: 4.0,
        corner_radius_scale: 1.0,
        interval_seconds: if maximum_frames_per_second > 0 {
            1.0 / maximum_frames_per_second as f64
        } else {
            1.0 / 60.0
        },
        maximum_point_lag: 24.0,
    })
}
```

Use `is_active` to check whether the overlay accepts updates. While active,
pass each converted recognition trace to `update(trace, false)`
in publication order. Use `update(None, false)` for an ordinary hide and
`update(None, true)` for immediate discard. Call `request_refresh` after host
preference changes. `deactivate` cancels pending frames and permits later
reactivation. `close` permanently deactivates the shared overlay, including any
clones. See the
[macOS overlay example](crates/rendering-macos/examples/macos_overlay_probe.rs)
and [desktop acceptance procedure](#native-macos-input-and-overlay-acceptance).

## Session measurements and budgets

`Output.last_session` in Rust and `GestureUpdate.lastSession` on the Web
retain the latest completed retained session. Compare the nonzero, wrapping
generation to detect a new completion. A report describes recognition and the
requested effects. The host observes input delivery and command success
separately. Reports own their data and contain no pointer coordinates.

Elapsed time starts at the original press and idle time at the last changed
finite point, even when a tuning change resets the timers. Sample count includes
admitted finite presses, moves and releases. Maximum axis displacement uses
the input coordinate units. The report also gives the outcome, directions,
rejected direction when present, whether the start threshold was crossed, and
whether the press was recorded.

Register 1 through 4096 direction runs. Consecutive equal runs are rejected with
the zero-based index of the second run. The independent session direction
budget defaults to 64. Choose one large enough for the registered patterns.
It is captured at the press. An attempt to exceed it interrupts capture and
requests input recovery. Reducing the positive raw point limit trims the
current history immediately. Recovery keeps the origin and at least one recent
point when available.

## Development and acceptance

See the [SDK development guide](docs/DEVELOPMENT.md) for source checks and
acceptance procedures.

### Distribution verification

Use [distribution verification](docs/DEVELOPMENT.md#distribution-verification)
to check a published commit in independent Rust and Web consumers. Run the
[SDK distribution workflow](.github/workflows/check-distribution.yml) for hosted
Linux, macOS and Windows results.

### Native input and overlay acceptance

Use the [macOS desktop probes](docs/DEVELOPMENT.md#native-macos-input-and-overlay-acceptance)
and [Windows desktop probes](docs/DEVELOPMENT.md#desktop-probes) to verify input
delivery and overlay presentation in an owned, isolated desktop.

## License

[MIT](LICENSE). Include the SDK license and dependency notices generated by
[Cargo License Notices](https://crates.io/crates/cargo-license-notices)
for the redistributed native packages and targets. See the
[legal notice inputs](docs/DEVELOPMENT.md#legal-notice-inputs) and the
[Web guide](docs/WEB.md) for the notices included in the Web package.
