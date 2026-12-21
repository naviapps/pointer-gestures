# Windows integration

Use the recognition adapter to capture desktop gestures, the rendering adapter
to display an overlay, or both. The host owns command execution, onboarding,
settings and appearance. Build with MSVC tools that run on your build host
and target `x86_64-pc-windows-msvc`.

## Install the crates

Create a project by following the PowerShell setup in
[Rust installation](../README.md#rust-installation).
Add the packages your host uses to the existing `[dependencies]` table, all
from the same Git revision. The portable crates supply the matcher,
configuration and trace types used in the examples.

```toml
[dependencies]
pointer-gesture-recognition = { git = "https://github.com/naviapps/pointer-gestures", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
pointer-gesture-recognition-windows = { git = "https://github.com/naviapps/pointer-gestures", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
pointer-gesture-rendering = { git = "https://github.com/naviapps/pointer-gestures", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
pointer-gesture-rendering-windows = { git = "https://github.com/naviapps/pointer-gestures", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
```

Replace the placeholders with the full published commit SHA. Check the
integration with the same Rust release you selected for the project.

```powershell
rustup target add x86_64-pc-windows-msvc --toolchain $sdkRust
cargo "+$sdkRust" check --target x86_64-pc-windows-msvc
```

Both adapters use physical virtual-desktop pixels, including negative screen
origins. Convert logical coordinates at the host boundary.

## Capture and handle gestures

Start in an accessible interactive desktop with `Recognizer::start`. The adapter
installs mouse and Escape hooks for one button. One recognizer can run per process.
Button IDs are left (0), right (1), middle (2), X1 (3) and X2 (4).

```rust
use pointer_gesture_recognition::{Configuration, Direction, Effect, Matcher};
use pointer_gesture_recognition_windows::{Error, ReadResult, Recognizer};

fn start_capture() -> Result<Recognizer, Box<dyn std::error::Error>> {
    let mut matcher = Matcher::default();
    matcher.register(&[Direction::Right], 42)?;
    let config = Configuration {
        start_distance: 15.,
        change_distance: 5.,
        total_duration_ns: 2_000_000_000,
        idle_duration_ns: 0,
        maximum_points: 256,
        maximum_directions: 64,
        button: 1,
        passes_through_empty_matcher: true,
    };
    Ok(Recognizer::start(config, &matcher)?)
}

fn drain_ready(
    recognizer: &Recognizer,
    mut dispatch: impl FnMut(u64),
) -> Result<ReadResult, Error> {
    loop {
        match recognizer.try_read()? {
            ReadResult::Frame(output) => {
                for effect in output.effects {
                    if let Effect::Match(command) = effect {
                        dispatch(command);
                    }
                }
            }
            state => return Ok(state),
        }
    }
}
```

Drag right while holding the right button to match command 42. Register a wait
source with the host event loop using `recognizer.duplicate_notification_handle()`.
The returned `OwnedHandle` is wait-only and signals queued frames, completion
or failure. On wakeup call `drain_ready`, handling each owned frame and its
effects in order. Wait again after `Pending`. On `Completed` or a terminal
error, remove the wait source and drop the duplicated handle. The adapter
manages readiness and the duplicate remains valid through teardown. Keep
dispatch short by queuing slow host actions outside the reader.

Use `use_matcher` to publish future registrations and `set_policy` to set
enablement and a mask of required modifiers (Shift = 1, Control = 2, Alt = 4,
Windows = 8). Combine required groups with bitwise OR. Additional held
modifiers are allowed. A held gesture retains its matching snapshot.

Call `set_recording(true)` before the next press to record a pattern. Recording
still requires enablement and can start with an empty matcher and without the
required modifiers. Detect a new generation in `output.last_session` with
`SessionOutcome::Recorded`, then read `output.status.recorded_directions`.
Call `set_recording(false)` when done.
See the [shared session measurements](../README.md#session-measurements-and-budgets).

`update_tuning` adjusts distances, deadlines and budgets. Keep `button` and
`passes_through_empty_matcher` fixed for the life of the recognizer. Zero
disables a duration and `maximum_points` must be between 1 and 4096. The
adapter schedules recognition deadlines. Use `now_ns` to compare an
observation deadline to the recognizer's monotonic clock. Escape or `cancel`
interrupts a gesture and keeps capture available for the next press.

When shutting down, save the result of `stop()` and still drain through
`Completed` or the terminal read error. Keep command tables and overlay
resources alive until the drain finishes. `stop` joins capture and completes
the adapter's recovery attempt. Repeated calls return the terminal result
without replaying twice. To start again, create a fresh recognizer.

## Native Rust press context

For per-application rules, start with `start_with_context(config, resolver)`.
The resolver receives a `PressContext` with press coordinates, the recipient
process ID (including native capture) and an optional foreground process ID.
Use these lookup hints to select a prebuilt `SessionContext` containing a
`Matcher`, `Policy` and an opaque host `epoch`. Clone the matcher from an
immutable rules snapshot and validate process identity before selecting rules.

The resolver runs synchronously in the input hook. Keep it bounded to native
identity checks and immutable lookups. Run UI, actions, IPC, blocking locks,
file/network I/O and adapter calls outside the hook. Use
`try_start_with_context` when resolution can return a terminal error. A
returned error, panic or invalid modifier mask stops capture and passes the
new original press through while previously consumed input is recovered.

Publish a new snapshot with `set_context_resolver` or
`set_fallible_context_resolver`. Publish enablement changes there too, since
the resolver's policy governs the next eligible press. Repeated downs during
the same held press cancel recognition and are consumed until the balancing
up. They retain the original recipient and recovery context.

Read contextual frames with `try_read_with_context`. This drains the same
queue as `try_read` and preserves the epoch in `ContextReadResult::Frame`.
The epoch is absent before the first resolved press and remains associated
through release, cancellation and shutdown. Dispatch `Match` against the
frame's epoch and keep its command table until the associated frames have
drained, even after publishing another snapshot.

## Native input recovery

The recognizer owns hook disposition and replay. Observations contain the
host's `Match` and `Publish` effects, with replay handled in order outside the
input hook. If cancellation interrupts a pending held click, recovery restores
its down so the later physical up balances it.

The observation queue holds 256 ordinary frames plus slots for the frame
that overflowed it and the final shutdown frame. Overflow stops capture and
attempts recovery, so drain promptly. Reads deliver all retained frames
before returning the terminal result. Handle `Error::ConsumerLagged` as a
capture failure and address the backlog before starting again.

`Error::System(code)` retains a Windows error. `Error::Replay { system, sent,
expected }` reports partial `SendInput` acceptance. A delayed down is
revalidated against its original recipient before submission. If that recipient
changed, `Error::ReplayTargetChanged` ends recovery for the retained press.
The target check is best effort because `SendInput` has no atomic window
target. Use the typed failure to decide how to restart.

## Native desktop rendering

Call `Overlay::new` with appearance, then `activate` to create a hidden,
topmost, click-through window that leaves focus with the host or other apps.
The adapter owns the window and uses a per-monitor DPI context on its own
thread. Call its synchronous methods outside input hooks.

```rust
use pointer_gesture_recognition::Trace;
use pointer_gesture_rendering::{CornerStyle, OverlayTiming, OverlayTrace};
use pointer_gesture_rendering_windows::{Configuration, Error, Overlay};

fn start_overlay() -> Result<Overlay, Error> {
    let mut overlay = Overlay::new(Configuration {
        color: [50, 120, 255, 220],
        line_width: 4.,
        corners: CornerStyle::default(),
        timing: OverlayTiming::default(),
    })?;
    overlay.activate()?;
    Ok(overlay)
}

fn present(
    overlay: &mut Overlay,
    previous: &mut Option<OverlayTrace>,
    trace: &Trace,
) -> Result<(), Box<dyn std::error::Error>> {
    let snapshot = OverlayTrace::from_recognition(previous.as_ref(), trace)?;
    overlay.update(snapshot.clone())?;
    *previous = snapshot;
    Ok(())
}
```

Keep `previous` between calls, starting with `None`. For each observation,
call `clear` and set `previous` to `None` first if
`output.discard_pending_visible_trace` is set. Walk `output.effects` in order,
calling `present` for each `Effect::Publish { trace, .. }` and dispatching
each `Match`. Then apply the final `output.trace`. A hidden snapshot becomes
`update(None)`, which presents any queued final geometry before hiding it.
`clear` discards queued geometry and hides immediately. To feed geometry
directly, use `OverlayTrace::new` with finite endpoints (one more than the
number of direction runs) and an optional tail point.

The overlay owns timing, rasterization and clipping to the virtual desktop.
Display and DPI events reclip geometry in physical coordinates. Updates
accept up to 4096 directions. Excessive geometry returns an error, including
raster bounds over 16384 pixels on either axis or 16 million pixels in total.
Use `state()` for the submitted visibility and bounds. Its non-owning HWND
expires on deactivation or worker failure. Pixel tests need compositor
evidence from the desktop probe.

### Reconfiguring overlays

Supply straight RGBA bytes, a positive stroke width up to 4096 physical pixels,
a corner style and timing in seconds and physical pixels. Use
`Configuration::validate` to check appearance before allocating resources.
`set_configuration` stores values on an inactive overlay and repaints the
same window when active, preserving pending geometry and recalculating its
deadlines. Invalid appearance leaves the prior configuration intact.

A presentation failure hides stale geometry. After a terminal worker failure,
call `deactivate` to join the worker before activating fresh resources. Use
explicit `deactivate` at shutdown to observe teardown errors. It hides and
destroys the window and is safe to call again.

## Native Rust diagnostic evidence

Use `set_diagnostics_enabled(true)` before reproducing an issue. Diagnostics
default to off and keep up to 64 coordinate-free records. `diagnostics()`
copies a snapshot. Use `diagnostic_reader()` to retain a reader that can call
`snapshot()` during a stalled callback or after teardown. Disabling capture of
diagnostics leaves previously retained records available.

Records show hook forwarding and suppression, timing, physical/captured/logical
button state, publication, replay counts and teardown. Compare a replay record's
`delivery_epoch` with the press's epoch. `records_written` counts sequence
reservations, `overwritten` counts sequences outside the retention window, and
`unavailable` counts retained reservations omitted due to a concurrent write.
Use the record and snapshot clocks to identify unfinished phases. Synthetic
timestamps affect packet age. A replay completion reports Windows acceptance,
so use an owned receiver for evidence of event provenance and delivery.

## Run native acceptance

Use [Windows acceptance](DEVELOPMENT.md#windows-acceptance) to verify your
published revision in an independent Windows Git consumer and record evidence
for the x64 target.

### Desktop probes

The [desktop probes](DEVELOPMENT.md#desktop-probes) check input delivery and
overlay presentation in an owned, isolated, unlocked Windows desktop.

### Machine-level acceptance

See [machine-level acceptance](DEVELOPMENT.md#machine-level-acceptance) for
virtual keyboard, suspend/resume and display-mode checks in a disposable guest.
