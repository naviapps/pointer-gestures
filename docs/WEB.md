# Pointer Gestures for JavaScript and TypeScript

Use the Web SDK to recognize pointer patterns, record new gestures and draw live
traces or previews in a browser. Node can use the same API for tests and static
illustrations. See the [SDK overview](https://github.com/naviapps/pointer-gestures#readme)
for native integrations. The installed package's `index.d.ts` lists the
TypeScript signatures. For the source and examples matching an installed
package, open the repository at the revision recorded in `provenance.json`.

## Consume an artifact

Use a complete package directory from a trusted build or
[build one from source](#build-and-verify). For a received artifact, obtain the
full source revision and SHA-256 of the original `provenance.json` bytes from a
trusted source. Set `source_revision` to that commit and `provenance_sha256` to
that digest. Set `sdk_checkout` to the absolute path to a trusted checkout at
the pinned revision and `sdk_package` to the absolute path to the package
directory. Put rustup's Cargo on `PATH` and run the verifier from the SDK
checkout to select its pinned Rust toolchain.

```sh
(
  cd "$sdk_checkout" &&
    cargo run --locked --manifest-path distribution/web-package/Cargo.toml -- \
      verify "$sdk_package" "$source_revision" "$provenance_sha256"
)
```

To [serve ES modules directly](#serve-es-modules-directly), use the verified
directory as a static asset. For an npm application, run the following commands
from its directory to install the verified package as a local dependency. The
archive includes the JavaScript, TypeScript declarations, Wasm, license,
third-party notices and provenance.

```sh
archive_dir="./vendor/pointer-gestures/$source_revision"
mkdir -p "$archive_dir"
package_archive="$(npm pack --ignore-scripts --offline --json=false \
  --pack-destination "$archive_dir" "$sdk_package")"
npm install --ignore-scripts "$archive_dir/$package_archive"
```

npm installs the SDK from the local archive and can still fetch your
application's other dependencies using its registry configuration. Add
`--offline` to `npm install` if all other dependencies are available locally.
Keep the `.tgz` at that path for lockfile-based installs. If you share the
archive, record its SHA-256 with its source revision.

## Initialize Wasm

Initialize the SDK before creating a session, validating a pattern or planning
a path. In a browser, `await init()` fetches the Wasm asset next to the generated
loader. `init` also accepts a request, response, bytes or a compiled Wasm module.
Serve Wasm with `Content-Type: application/wasm`. When using a Content Security
Policy, allow the loader, the asset request and Wasm compilation with
`'wasm-unsafe-eval'` in `script-src`. Handle initialization failures in the
host so ordinary controls and static previews remain available.

Await a pending `init()` before calling `initSync()`, which throws during
asynchronous initialization.

### Serve ES modules directly

Copy the verified package directory to `pointer-gestures/` beside your page and
serve it over HTTP. Put `preview.js` beside that directory and load it from the
page with `<script type="module" src="./preview.js"></script>`.

```javascript
import init, { patternPath } from "./pointer-gestures/index.js";

await init();
const preview = patternPath(["down", "right"], { width: 120, height: 80 });
console.log(preview.commands);
```

### Bundle a browser application

If your bundler relocates the Wasm asset, import its URL with the bundler's
asset loader and call `await init(wasmUrl)`. For bundlers that support `?url`,
the import is `@naviapps/pointer-gestures/pointer_gestures_wasm_bg.wasm?url`.

### Node and build-time use

Initialize synchronously from verified local bytes or a compiled
`WebAssembly.Module`. The package exports both the Wasm and `provenance.json`
as subpaths.

If your TypeScript project sets `compilerOptions.lib`, keep your ECMAScript
library and add `"DOM"`. For example, use `"lib": ["ES2022", "DOM"]` in an ES2022
project. The SDK declarations use WebAssembly and Fetch API types from `"DOM"`.

```javascript
import { readFile } from "node:fs/promises";
import { initSync, patternPath } from "@naviapps/pointer-gestures";

const wasm = import.meta.resolve("@naviapps/pointer-gestures/pointer_gestures_wasm_bg.wasm");
initSync(await readFile(new URL(wasm)));
const preview = patternPath(["down", "right"], { width: 120, height: 80 });
```

## Recognize a gesture

Register the direction sequence and an ID. Feed a complete press, movement and
release using a single monotonic millisecond clock. Dispatch a host command when
`matchId !== null`, since zero is a valid ID.

The example initializes Wasm in a browser. In Node, import `GestureSession` and
`tracePath` with `initSync` and use the [local-byte initialization](#node-and-build-time-use)
in place of `await init()`. The session calls are the same.

```javascript
import init, { GestureSession, tracePath } from "@naviapps/pointer-gestures";

await init();
const session = new GestureSession();
try {
  session.register(["down", "right"], 0);
  session.begin({ x: 0, y: 0 }, 0);
  session.move({ x: 0, y: 80 }, 20);
  session.move({ x: 100, y: 80 }, 40);
  const result = session.end({ x: 120, y: 80 }, 60);
  if (result.matchId !== null) {
    console.log(result.matchId, tracePath(result.trace));
  }
} finally {
  session.dispose();
}
```

The default tuning starts at 10 coordinate units and accepts a turn at 25 units.
The default limits are 256 points, 64 direction runs and a 1000 ms total
deadline. The idle deadline defaults to zero. Pass any subset of the six tuning
fields to the constructor. Distances and durations are finite and nonnegative,
`maximumPoints` is a positive uint32, and `maximumDirections` is 1 through 4096.
Set either duration to zero to disable that deadline. Allow enough direction runs
for the longest gesture you register.

Use `cancel(nowMs)` to interrupt the current stroke and apply its terminal
update while keeping the session reusable. Call `dispose()` when finished.
Disposal releases Wasm memory, takes no timestamp and is safe to repeat. Apply
any needed cancellation update first, then release host resources. Copied
results remain usable after disposal.

## Manage patterns and record new gestures

Patterns match the complete sequence. Use 1 through 4096 runs of `up`, `down`,
`left` and `right`, with distinct adjacent directions. IDs accept uint32 values.
Registering a second ID for the same pattern replaces the first. Use
`remove(pattern)` to get its former ID or `null`, and `clear()` to delete all
registrations. The current stroke keeps the registrations and recording mode it
captured at `begin`.

Use `validatePattern(directions)` before saving editor input. It returns `null`
or a `GesturePatternError` with reason `empty`, `too-long`, `repeated-direction`
or `invalid-direction`. An error associated with a direction includes its zero-based
`index`. `register` throws the same structured error for invalid patterns.
Numeric and geometry checks can throw `RangeError`. Invalid JavaScript shapes can
throw `TypeError`, and loading and Wasm runtime errors retain their original types.

Start a dedicated editor session with
`new GestureSession({ recording: true, totalDurationMs: 0 })` or call
`setRecording(true, nowMs)` on an existing session and apply the returned update.
Unregistered directions are accepted in recording mode. On release, use a
completed report with `outcome === "recorded"` and its directions to offer a
preview or save a new binding.

```javascript
import { validatePattern } from "@naviapps/pointer-gestures";

function saveBinding(session, result, previousGeneration, commandId) {
  const report = result.lastSession;
  if (report?.outcome !== "recorded" || report.generation === previousGeneration) return;
  const issue = validatePattern(report.directions);
  if (issue) return issue;
  session.register(report.directions, commandId);
}
```

Pass the result of the editor's `end` and the previous update's
`lastSession?.generation`. Call `setRecording(false, nowMs)` to match future
strokes in that session.
To change thresholds or budgets during use, keep the full
`{ startDistance, changeDistance, maximumPoints, maximumDirections, totalDurationMs, idleDurationMs }`
tuning object and call `session.updateTuning({ ...tuning, idleDurationMs: 300 }, nowMs)`.
Apply its returned update. Changed tuning restarts active deadlines from `nowMs`.
Pass `{ resetUnchanged: true }` as the third argument to restart them even when
the tuning values are unchanged. The current stroke keeps its direction budget.
Rejected tuning or timestamps leave the session unchanged.

## Connect pointer events, deadlines and drawing

For a dedicated touch gesture surface that recognizes movement in any direction,
set `touch-action: none` on the surface in CSS before the pointer goes down.
Keep this rule scoped to the gesture surface so the rest of the page can still
scroll and zoom. If the browser handles a pan or zoom, it can send
`pointercancel` even while the pointer is captured. See
[Pointer Events on touch behavior](https://www.w3.org/TR/pointerevents3/#declaring-direct-manipulation-behavior).

1. Use `pointerdown` for `begin`, `pointermove` for `move` and `pointerup`
   for `end`. Track the input's `pointerId` and capture that pointer to receive
   release outside your surface. Transform the events to consistent local
   coordinates that increase right and down. Pass `performance.now()` to every
   timed call on the session. `active` includes the time before recognition.
2. Use `cancel(performance.now())` on `pointercancel` or unexpected capture loss.
   Whenever an update is inactive, clear the tracked pointer before releasing
   capture. A move that rejects the current pattern can end recognition before
   `pointerup`. Press and movement coordinates must be finite. A non-finite
   release with a valid timestamp interrupts input and discards geometry.
3. After each update, cancel the previous timer and schedule `tick` for its
   absolute `deadlineMs`, when present. Feed the result of `tick` through the
   same update handler. Sample the real clock again in the callback.
4. Process matches and terminal updates immediately in order. Coalesce live
   drawing with `requestAnimationFrame` if needed. On
   `discardPendingVisibleTrace`, drop queued geometry and clear visible
   geometry before applying the update. On successful completion, present the
   final returned trace before hiding it, including in recording mode.
5. On teardown, apply cancellation if needed, clear the timer and queued frame,
   release pointer capture, remove listeners and dispose of the session.

This timer helper assumes `applyUpdate` also calls it for each incoming result.

```javascript
let deadlineTimer;
function scheduleDeadline(session, update, applyUpdate) {
  clearTimeout(deadlineTimer);
  if (update.deadlineMs === null) return;
  const delay = Math.ceil(update.deadlineMs - performance.now());
  deadlineTimer = setTimeout(
    () => applyUpdate(session.tick(performance.now())),
    Math.max(0, Math.min(delay, 2_147_483_647)),
  );
}
```

See the [Canvas consumer](https://github.com/naviapps/pointer-gestures/blob/main/fixtures/acceptance/browser/consumer.mjs) for
pointer capture, drawing and teardown with deadlines disabled. The host
decides which browser events to suppress and how to execute matched commands.

### Draw a trace or preview

Pass the latest `update.trace` to `tracePath(trace, { cornerRadiusScale: 1 })`
when drawing it. A null trace returns an empty path. Traces are independent,
deeply immutable copies with directions, points and a nullable `tailPoint`.
Save a trace to draw it later, including after disposal.

Use `patternPath(directions, { width, height })` for thumbnails, gesture editors
and static fallbacks. It returns `commands` for the shaft and `arrowhead` for
the head. Stroke the shaft and fill the head as separate paths. Options are
`padding` (default 8), `lineWidth` (3), `showsArrowhead` (true) and
`cornerRadiusScale` (1). A hidden or absent arrowhead returns an empty array.
Commands map to Canvas `moveTo`, `lineTo`, `bezierCurveTo` and `closePath`,
or SVG `M`, `L`, `C` and `Z`. Use `to` for the destination,
`control1` and `control2` for the cubic controls, and no coordinates for `close`.

## Read session measurements

`lastSession` is initially `null` and persists after a stroke ends. Process a
report once by comparing `generation` with the last one handled for that
session. For example, show `outcome` and `rejectedDirection` when a recording
exceeds the direction budget. `expired` identifies a timeout update.
`elapsedMs` and `idleMs` are in milliseconds. Convert `generation` and
`pointCount` from `bigint` for JSON, for example with
`JSON.stringify(report, (_, value) => typeof value === "bigint" ? String(value) : value)`.
See [session measurements and budgets](https://github.com/naviapps/pointer-gestures#session-measurements-and-budgets)
for the report fields and limits.

## Build and verify

On macOS or Linux, use a [source checkout](https://github.com/naviapps/pointer-gestures)
at the full revision to package. Review [`mise.toml`](https://github.com/naviapps/pointer-gestures/blob/main/mise.toml) and use
mise 2026.10.15 or later. The build installs the pinned Web tools, prepares the
Wasm target, and fetches locked product dependencies into a fresh private Cargo
home for each package build.
The Web producer uses
[Cargo License Notices](https://crates.io/crates/cargo-license-notices)
at the version pinned in `distribution/web-package/Cargo.toml` and `Cargo.lock`.

From the SDK checkout, build the package and read its provenance digest.

```sh
mise trust mise.toml
mise run build-web-package
sdk_checkout="$(pwd)"
sdk_package="$sdk_checkout/.web-build/package"
source_revision="$(git rev-parse HEAD)"
mise exec -- cargo run --locked --manifest-path distribution/web-package/Cargo.toml -- \
  verify "$sdk_package" "$source_revision"
```

Set `provenance_sha256` to `summary.provenanceSha256` from the verifier's output
to follow [the artifact installation steps](#consume-an-artifact) in your app
directory. For a custom build location, use
`mise run build-web-package -- --output /path/to/package` and set `sdk_package`
to that absolute path. Build from a clean commit for a package others will pin.
In a local build with uncommitted edits the source revision is the baseline,
and the provenance records the actual inputs. The package includes the original
notices for its compiled Cargo dependencies and Rust runtime in
`THIRD_PARTY_NOTICES`, with their sources and hashes recorded in `manifest.json`
in that directory. The producer uses the SDK's retained legal inputs under
`legal/registry-supplements` and `legal/rust-runtime`, and records their actual
repository-relative paths and hashes in the package provenance.

## Inspect package provenance

From the SDK checkout, use the standalone verifier for artifact audits.

```sh
cargo run --locked --manifest-path distribution/web-package/Cargo.toml -- \
  inventory "$sdk_package"
cargo run --locked --manifest-path distribution/web-package/Cargo.toml -- \
  compare "$first_package" "$second_package"
```

`inventory` prints a JSON map of file hashes, excluding `provenance.json`.
`compare` compares literal provenance from two previously verified packages.
For local inspection, `verify` accepts omitted pins or `-` for a specific
un-pinned argument. Supply both trusted pins when [consuming an artifact](#consume-an-artifact).

See [Web package development and acceptance](https://github.com/naviapps/pointer-gestures/blob/main/docs/WEB-DEVELOPMENT.md)
for contributor checks.
