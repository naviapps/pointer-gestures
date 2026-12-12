# Windows SDK development

Recognition and rendering share one Cargo workspace and one native build driver.
Run these commands from the repository root. Both libraries remain independently
consumable; rendering uses recognition's shared values. Fetch the locked registry
dependencies (`cargo fetch --locked`) before offline builds. Tools are preinstalled;
the driver starts no VM, uses no hosted CI and publishes no package. It sets
`RUSTUP_AUTO_INSTALL=0` for child commands to prevent implicit installation.

See the [SDK overview](../README.md) for consumer installation and portable API
examples and the [development setup](../README.md#development-and-acceptance)
for pinned tools and offline use. Commands use the SDK Tooling revision pinned in
[`sdk-tooling.toml`](../sdk-tooling.toml). In a prepared Windows developer shell, run the same commands using
the source launcher from a clean checkout at that revision:

```powershell
$sdkTooling = Join-Path 'C:/src/sdk-tooling' 'ci/run_sdk_tooling.py'
```

Run Windows commands with the prepared tools on `PATH`. On macOS and Linux,
`mise run sdk-tooling` selects the pinned CLI automatically.

## Requirements and validation boundaries

On Windows, clone the repository with `git clone -c core.longpaths=true <repository-url>`.
The included macOS frameworks have long paths; this repository-local Git setting
avoids changing Windows policy.

- The Windows SDK runtime is `win-x64`. Install the pinned native Python and Rust toolchain and its `x86_64-pc-windows-msvc` standard library. Put the cbindgen version pinned in `mise.toml` on `PATH` to generate the C headers.
- Select host-native MSVC tools for the x64 target. The Windows ARM64 acceptance
  host uses ARM64 MSVC and executes x64 test programs under emulation.

In an MSVC developer shell, use the prepared `python` executable to run the
launcher. On macOS, install the x64 Windows Rust standard library once after the
development setup. `make check-windows` then checks the x64 Windows Rust target
and C layouts when Clang is present. Run the native host gate to link and execute
Windows binaries. The PE inspector's synthetic fixtures test malformed
files, architecture, exports and dependencies; they are never shipped as DLLs.

```sh
mise exec -- rustup target add x86_64-pc-windows-msvc
mise exec -- make check-windows test-distribution-tools
```

## Native desktop rendering

The Rust crate `pointer-gesture-rendering-windows` and the C header
`windows/pointer_gesture_rendering_windows.h` expose the optional resource adapter.
Rust `Overlay::new` and C `pointer_gesture_rendering_windows_create` validate
appearance and return an inactive owner. Call Rust `activate` or C
`pointer_gesture_rendering_windows_activate` to create a hidden, topmost, layered,
click-through, nonactivating window on a dedicated per-monitor-DPI-aware thread.
Only that thread's DPI context changes. The host owns input capture and permission
onboarding.

Coordinates and width use physical virtual-desktop pixels, including negative
origins. Convert host view coordinates at its boundary. Rust plans the same live
geometry, clips its padded raster rectangle to the current virtual desktop and
rasterizes with premultiplied alpha. Native display/DPI notifications reclip and
repaint the presented geometry without rescaling physical coordinates. The adapter
supports up to 4096 directions, 16384 pixels per raster axis and 16 million raster
pixels. Excessive or unrepresentable geometry returns an explicit error. Native
presentation failure hides stale geometry. A failed worker preserves its terminal
error for the next caller. Deactivate to join it before reactivation.

The bounded, synchronous command boundary must be called outside input hooks.
The worker owns `OverlayState` deadlines and waits on a kernel event/native messages,
without idle polling. Forward recognition `Publish` effects in order using the
[shared presentation contract](../README.md#input-and-geometry-contracts).
Pass `None` to Rust `update` or a null trace to C
`pointer_gesture_rendering_windows_update` for an ordinary hide. Call Rust
`clear` or C `pointer_gesture_rendering_windows_clear` before applying an update
that discards pending visible geometry. Rust `deactivate` and C
`pointer_gesture_rendering_windows_deactivate` hide, destroy native resources
and join. Repeated calls are harmless. Explicit deactivation reports failures
before Rust drop or C `pointer_gesture_rendering_windows_destroy`.

Reactivation starts fresh resources. Rust `state` and C
`pointer_gesture_rendering_windows_view` report submitted visibility and bounds
plus a borrowed HWND. The handle expires on deactivation or worker failure.
Leave it under adapter ownership and wait for compositor evidence separately if
a host test needs to verify pixels on screen. Use the
[opt-in desktop probes](#run-native-acceptance) to exercise native resources on
an owned Windows desktop.

### Reconfiguring overlays

Rust `Configuration` and C `PointerGestureRenderingWindowsOverlayConfiguration`
contain host-selected color, physical stroke width, rounding and cadence.
Pass configuration at creation and update it with Rust `set_configuration` or C
`pointer_gesture_rendering_windows_configure`. Configuration before activation
allocates no window. Configuration while active repaints the same HWND, preserves
pending geometry and recomputes deadlines from the last presentation. Invalid
appearance leaves the previous configuration and resources intact. Rust
`OverlayState::reconfigure` provides the portable timing update for hosts that own
their UI. The portable header declares `POINTER_GESTURE_RENDERING_ABI_VERSION` and
the optional Windows overlay declares `POINTER_GESTURE_RENDERING_WINDOWS_ABI_VERSION`
in its Windows header. Use the headers and DLL from the same verified candidate.

## Native input recovery

Native input hooks stay on their message-loop owner. A separate ordered worker
submits replay batches while the owner continues dispatching hook messages.
This also handles a compound move/button packet whose later button event arrives
while an earlier replay is still in flight. Delayed button-down targets are
revalidated immediately before native submission. Normal stop drains required
recovery before removing hooks and joining both workers.

Rust recognition reports native runtime failures as `Error`. C reports them with
`PointerGestureRecognitionWindowsError`. The kind distinguishes duplicate capture,
OS failure, incomplete recovery, consumer lag, worker termination and a changed
replay recipient. `system` retains the system code, and `sent` and `expected`
retain partial replay progress. Hosts select recovery and restart policy from the
typed error fields. A lagged reader still drains final observations before the
terminal failure. A changed recipient ends recovery for that press.

Observation buffering is bounded: 256 ordinary frames plus two reserved closing
slots. Overflow stops capture immediately, recovers input, and retains the
triggering observation and final shutdown frame in order before reporting
consumer lag. Hosts must drain promptly; no native hook waits on their processing.

## Native Rust diagnostic evidence

`Recognizer::set_diagnostics_enabled(true)` enables a preallocated 64-record
atomic history; it is disabled by default. `diagnostic_reader()` returns a cloned,
readonly `DiagnosticReader` whose `snapshot()` does not schedule worker commands
or wait for a callback. The reader remains usable after recognizer teardown.
`Recognizer::diagnostics()` copies the same snapshot directly.

Records retain button-down/up and move callback entry, final forwarding/suppression
result, packet timestamp and age, callback duration, physical/captured/logical input
state, keyboard forwarding, observation publication, replay submission and accepted
counts, command entry/completion, and hook/worker teardown. Replay records include
their retained `delivery_epoch`
separately from the current input state's epoch. No coordinates, paths, input text
or host context contents are retained. Only the native owner thread writes records;
the hook adds no diagnostic allocation, lock, I/O or retry loop. Copying a snapshot
allocates only on the calling thread.

`records_written` counts enabled reservations, `overwritten` counts history older
than the retention window, and `unavailable` counts retained reservations omitted
because publication or overwrite raced the snapshot. Snapshots are bounded copies,
not an input-delivery fence. A record's elapsed clock and the snapshot's current
clock can identify an unfinished callback or cleanup phase; absence of a callback
alone does not establish why Windows passed an event. Synthetic input can supply
timestamps, so event age is evidence rather than a timeout verdict. Successful
native submission records report `SendInput` acceptance, not recipient delivery;
owned receiver hooks must establish actual event provenance and delivery.
Submission start/completion records bracket the ordered worker request and the
owner's message dispatch as well as the native call; they are not isolated API
latency measurements.

## Native Rust press context

`Recognizer::start_with_context` accepts a `FnMut(PressContext) -> SessionContext`
resolver. Before each eligible configured button-down, the adapter supplies the
physical press position, the native input recipient's process ID (including native
capture), and the foreground window's process ID when available. These IDs are
lookup hints; hosts validate process identity and choose application/profile policy.
The SDK does not interpret executable paths or host configuration.

A repeated configured button-down while that physical press remains held cancels
its recognition and is consumed until the balancing button-up. The adapter keeps
the original recipient, host epoch and recovery metadata, and does not call the
context resolver or start another recognition generation for repeated downs.
Pending input restores its original native down at most once; active recognition
keeps the remaining release hidden. A fresh press after the up can recognize normally.

The resolver runs synchronously inside the low-level hook. It must finish promptly
using bounded native identity queries and immutable lookups. Do not perform UI,
IPC, blocking locks, filesystem/network work, actions, or recognizer/overlay calls.
Return a prebuilt O(1)-cloned `Matcher`, a `Policy`, and an opaque host `epoch`.
A resolver panic or invalid modifier mask stops capture and passes the new original
press through. Existing input recovery still completes through the adapter.

Use `set_context_resolver` to publish a closure owning a new immutable host snapshot
on the adapter thread. The engine captures matching and policy at button-down;
changing future registrations, enablement or the resolver cannot redirect a held
gesture. Resolver policy is authoritative at the next press, including enablement,
so a contextual host publishes pause changes through the resolver too.

`try_read_with_context` drains `ContextReadResult::Frame(ContextOutput)` from the
same queue as `try_read`. Each frame carries the epoch selected for its press through
release, cancellation and shutdown. Before the first resolved press, the epoch is
absent. Hosts retain immutable command tables until all associated observations are
drained, and execute effects outside the hook in their original order. Queued older
frames retain their epochs even after a new resolver or press. Use `start` and
`try_read` for basic recognition without an epoch.

### C press context

C hosts use `pointer_gesture_recognition_windows_start_with_context` and
`pointer_gesture_recognition_windows_set_context_resolver` to install resolvers.
In the callback, call `pointer_gesture_recognition_windows_select_context` once
with the selected matcher, policy and epoch. The SDK clones the matcher before the
call returns. The selection handle belongs to that callback only. Keep callback
data valid until successful replacement or until stop joins the worker.
`pointer_gesture_recognition_windows_read_with_context` delivers the owned frame
and an optional epoch. As with the original reader, destroy the frame after copying.
The epoch's presence flag distinguishes an absent epoch from a selected value of
zero. Keep host command tables until their observations drain. Consume either the
basic or contextual reader serially. A callback that makes no selection stops
capture with a worker error. An invalid selection reports a configuration error.
The Windows adapter owns replay recovery and observation ordering.

## Build and inspect Windows x64

Use host-native Windows Python and the x64 targets of the host-native Rust and
MSVC toolchains.

```powershell
python -I -B $sdkTooling python -m distribution.windows_sdk build
```

The build generates the C headers from Rust and emits both SDK libraries for
`win-x64`. Use `--sdk recognition` or `--sdk rendering` to select one.
Each `.native-build/windows/<recognition|rendering>/win-x64/` directory contains the
DLL, its `.dll.lib` import library, public headers under `include/`, license and
runtime notices, and `native-build.json`. Each build uses the pinned compiler,
locked/offline Cargo dependencies and static CRT. The tool checks PE
architecture, exactly the public C exports, and system-only imports before replacing
a previous candidate. Missing tools/targets fail without an installation attempt.
The receipt identifies native sources, Windows build scripts, immutable dependency
sources, compiler and output hashes. Keep the full RID directory when moving a
candidate between hosts. Reuse a candidate after verifying its native receipt
against the intended checkout. Receipt paths use forward slashes on every host.
Run `python -I -B $sdkTooling python -m distribution.windows_sdk verify` to detect
drift in an existing candidate without executing the DLL.

C callers add the matching candidate's `include/` to their include path, link
its `.dll.lib`, and keep its DLL beside the x64 application executable. Include
`pointer_gesture_recognition.h` or `pointer_gesture_rendering.h` for the portable
API. The optional native adapters have corresponding `windows/` headers.
See the independent [recognition](../fixtures/consumers/c/recognition.c) and
[rendering](../fixtures/consumers/c/rendering.c) callers for example C code.

### Run native acceptance

On the owned Windows host, run from the checkout used to build the libraries:

```powershell
python -I -B $sdkTooling python -m distribution.windows_sdk test-native
```

The driver compiles and runs the C layout, ownership and standalone consumer
fixtures against the verified DLL and headers. It checks each executable's PE
architecture, verifies that tested DLL bytes match the build and runs the x64
Rust tests. Each `.native-build/windows/<recognition|rendering>/test-win-x64/result.json`
records the host architecture, target architecture, execution mode and native
receipt hash.

Use the opt-in desktop probes **only in an owned, isolated, unlocked Windows
desktop**:

```powershell
python -I -B $sdkTooling python -m distribution.windows_sdk test-desktop
```

The command builds and runs the Rust `desktop_probe` and `desktop_overlay_probe`.
Use `--sdk recognition` or `--sdk rendering` to run one probe. The rendering probe
samples composited pixels over its own receiver, checks click-through and foreground
ownership, and exercises reconfiguration, final-frame hiding, cancellation and
repeated teardown. The recognition probe starts a separate, uniquely owned
receiver process with private pipes.
Windows `SendInput` exercises all five configured buttons, matched/rejected gestures,
cancellation, Escape, modifier preservation, expiry, observation overflow and
64 start/stop cycles with a native-handle check. Replay ordering covers button-only
releases, compound move/releases at unchanged and changed positions, and a single
batch containing separate move/release inputs. Each mode
uses eight cancelled presses followed by fresh matching gestures. The example's
`--held-release-stress` mode runs only this matrix, with 32 cycles per mode.
The receiver also checks replay coordinates and native mouse capture outside its
window. Covered, hidden, moved or terminated recipients must not redirect a
retained press into another window. `ReplayTargetChanged` is the terminal result.
The target check is best effort before
`SendInput`, which does not atomically address a window.
The probe installs global hooks during the check; do not run it in a desktop
containing unsaved user work. It does not test physical hardware, secure desktops,
elevated windows or product commands. The default native acceptance runs headless.

### Machine-level acceptance

The built `desktop_probe.exe --acceptance <owned-control-directory>` adds a manual
controller protocol after the normal input regression. Use a disposable unlocked
guest, hold its exclusive execution lease and restore its baseline afterward.
The directory must be new, private to this run and empty of `resumed.txt`.

1. At `stage.txt` = `external-escape`, deliver an Escape down/up from the VM's
   virtual keyboard. A passive hook must observe both events without
   `LLKHF_INJECTED`; the receiver must receive neither, and the pending click
   must recover. Sending another `SendInput` key cannot satisfy this check.
2. At `stage.txt` = `suspend`, suspend and resume that same owned VM, then create
   `resumed.txt`. The pending click must finish balanced in the same receiver.
3. The fixture temporarily selects an enumerated alternate display resolution,
   verifies replay coordinates, restores the original mode, and runs 256
   alternating click/match sessions. Results include both resolutions, elapsed
   time and match count. No persistent display configuration is written.

Each wait is bounded. Reap the owned process and restore the guest even on failure.
Hypervisor suspend/resume is separate from Windows system sleep; a virtual
keyboard is separate from physical devices. These checks do not establish
multi-monitor or mixed-DPI hardware support.

## Native host gate

GitHub Actions runs this gate on Windows x64. The same command runs on a prepared
x64 or ARM64 Windows host. On ARM64, the x64 test programs run under emulation:

```powershell
python -I -B $sdkTooling python -m distribution.verify_native_host
```

The gate builds both x64 SDKs, runs C and Rust acceptance and checks that source,
local tooling inputs and the retained notice index stay unchanged. Its receipts
distinguish x64 emulation from native x64 execution. Pass `--desktop-input` to
include both [desktop probes](#run-native-acceptance) in an owned isolated desktop.

See [Rust MSVC targets](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html)
and [Rust native linkage](https://doc.rust-lang.org/reference/linkage.html).

[Rustup environment controls](https://rust-lang.github.io/rustup/environment-variables.html) describe the toolchain installation opt-out.
