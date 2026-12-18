# Browser binding

The browser package adapts the existing Rust recognition engine and geometry planners.
It owns no DOM, pointer capture, permissions, operating-system input recovery, commands,
SVG serialization, colors or product examples. The `pointer-gestures-wasm` crate
shares the SDK workspace and uses its `web` feature to enable wasm-bindgen.

For the other consumer interfaces and shared contracts, see the
[SDK overview](https://github.com/naviapps/pointer-gestures#readme).

## Consume an artifact

Copy the complete verified package directory to a consumer-controlled vendor directory
and depend on it through a `file:` npm dependency. The package includes the generated
JS, declarations, Wasm, `LICENSE` and `THIRD_PARTY_NOTICES`. Consumer builds need neither
Rust nor private Git credentials. Pin the full source revision and the SHA-256 of the
literal `provenance.json` bytes. Its version 2 `outputs` map binds every other package
file by relative path and SHA-256. Verify the inventory and hashes before using the package.
Run the Rust verifier from a trusted SDK source checkout, supplying the package
directory, full source revision and literal provenance SHA-256. It checks the
complete inventory and returns the provenance and verified summary as JSON
without executing package code.

```sh
cargo run --locked --manifest-path distribution/web-package/Cargo.toml -- \
  verify "$sdk_package" "$source_revision" "$provenance_sha256"
```

Use `mise run check-web-consumer -- "$sdk_package"` to also check the
Wasm in the pinned Node runtime and test the package installed through npm.

For example, install an already generated and verified vendored directory or tarball:

```sh
npm install --ignore-scripts --offline ./vendor/pointer-gestures
# Or pack that directory and install its local immutable archive:
npm pack --ignore-scripts --offline ./vendor/pointer-gestures
npm install --ignore-scripts --offline ./naviapps-pointer-gestures-0.1.0.tgz
```

These paths refer to local artifacts. No public npm registry package is required or
published by these commands. Retain the archive's SHA-256 alongside its source revision.

```javascript
import init, { GestureSession, tracePath, patternPath } from "@naviapps/pointer-gestures";

await init();
const session = new GestureSession({
  startDistance: 10, changeDistance: 25, maximumPoints: 256,
  totalDurationMs: 1000, idleDurationMs: 0,
});
session.register(["down", "right"], 42);
session.begin({ x: 0, y: 0 }, 0);
session.move({ x: 0, y: 80 }, 20);
session.move({ x: 100, y: 80 }, 40);
const result = session.end({ x: 120, y: 80 }, 60);
// result.matchId === 42. Recognition has not calculated a drawing path.
const commands = tracePath(result.trace, { cornerRadiusScale: 1 });
// commands contains portable move/line/cubic/close data.
session.dispose();
```

`init()` defaults to the colocated Wasm URL. Pass a URL for bundlers that emit the asset
separately; for example, a bundler with a `?url` asset loader can import
`@naviapps/pointer-gestures/pointer_gestures_wasm_bg.wasm?url` and pass that URL to `init`.
`initSync(bytesOrModule)` initializes verified bytes in build-time or Node
hosts without fetching. Serve Wasm as `application/wasm`; a production CSP needs
`'wasm-unsafe-eval'` in `script-src` as well as authorization for the loader. Do not
enable general JavaScript evaluation. Loading failures must leave ordinary site content
and static illustrations available.

## Recognition and lifecycle

Register arbitrary nonempty direction patterns with uint32 identifiers, including zero.
`remove(pattern)` returns the removed identifier or `null`; `clear()` removes all
future registrations. Active sessions preserve their captured matcher. Repeated
edits reuse vacant Rust trie storage. Invalid direction names are rejected.
Matching is exact and duplicate registration replaces future matches. An active session
retains its matcher snapshot. `begin`, `move`, `end`, `cancel` and `tick` return plain
copied values; no native handle escapes the adapter. Coordinates increase right/down;
distances use the host's chosen coordinate units. Timestamps are finite, nonnegative,
monotonic milliseconds from one host-owned clock. Total and idle durations use
milliseconds; zero disables each deadline. Call `tick` at `deadlineMs`, replacing the
previous host timer after every result. `active` includes pending input before the start
threshold as well as recognized capture. `expired` identifies native timeout policy.

`trace` is nullable, deeply immutable copied geometry: cardinal `directions`,
origin/run endpoint `points` and optional `tailPoint`. It remains valid after later
updates and session disposal. Recognition performs no path planning or command
encoding. Call `tracePath(trace, { cornerRadiusScale })` only when presenting a
snapshot; a null trace produces no commands. Curvature is presentation policy,
independent of recognition tuning. Feed every input synchronously, retain the
latest snapshot and plan/draw once in the host's animation frame. Apply match and
terminal/discard results immediately and in order; drawing coalescing must never
discard those decisions. DOM resources and animation-frame scheduling stay in hosts.

`dispose()` releases Wasm memory without processing input or producing a cancellation
update. It needs no timestamp and is safe to repeat. Call `cancel(nowMs)` first when
the host needs a terminal update; that operation leaves the session reusable.
After disposal, session operations are rejected and copied results remain valid.
Hosts release their pointer capture, event listeners and scheduled drawing separately.

### Live policy and recording

`setRecording(enabled, nowMs)` changes future strokes and returns a current update;
an active stroke retains its captured mode and matcher. `updateTuning(tuning,
nowMs, { resetUnchanged })` replaces all six `GestureTuning` fields without
reconstructing the session or its registrations. Changed tuning restarts active
deadlines at the supplied time; unchanged values do so only with `resetUnchanged`.
Use the returned `deadlineMs` to replace the host timer. Invalid tuning or time
leaves configuration, input and the accepted clock unchanged. Active strokes
retain their captured direction budget. Both calls use the same monotonic clock
as input; appearance options belong to the planner.
Rust numeric/geometry rejections surface as JavaScript `RangeError` objects;
invalid JavaScript argument shapes and structured `GesturePatternError` remain
distinct. Wasm loading/runtime errors retain their original exception identity.

Set `recording: true` in `SessionConfiguration` for unrestricted pattern input, such
as an editor or playground. It uses the native recording mode, accepts unregistered
prefixes and empty matchers, and returns the completed directions and geometry
without a `matchId`. Hosts may map those directions to their own example labels;
this does not execute an action. Use zero deadlines when exploration should not be
time-limited. Cancellation, malformed release and expiry still clear the trace.
The default remains matching mode with the native one-second deadline.

`begin` and `move` reject non-finite coordinates without changing the session.
`end` accepts a non-finite release location as an interruption: it clears retained
input and geometry without matching, even when both deadlines are disabled. This
prevents a malformed terminal event from leaving capture active or matching on a
later release. All calls still require a valid monotonic timestamp; rejected times
leave the session unchanged. `cancel` needs no location.

## Host presentation

Feed every input event synchronously to retain native recognition semantics; coalesce
only DOM drawing. Before applying a result with `discardPendingVisibleTrace`, discard
any queued visible drawing. A valid completed stroke retains the last visible publication
before the native engine hides it, including an unassigned recorded pattern. Cancellation, expiration and rejected prefixes never
resurrect that geometry or emit a match. Browser hosts do not replay native click/drag
effects: they own browser event handling and this binding performs no OS action.

`patternPath(directions, { width, height, padding, lineWidth, showsArrowhead,
cornerRadiusScale })` calls the shared planner and returns shaft `commands` plus an
optional `arrowhead` command array. Defaults are padding 8, line width 3, arrowhead on
and corner scale 1. Commands contain `type` and `to`; cubic commands also contain
`control1` and `control2`. A close command has no points. The host converts these to
SVG or its drawing API. Static fallback paths can use this same function at build time.

## Session Reports

Every update includes nullable `lastSession`. See the
[shared report and budget contract](https://github.com/naviapps/pointer-gestures/blob/main/README.md#session-measurements-and-budgets)
for outcomes and the meaning of its fields. The Web binding exposes `elapsedMs`
and `idleMs` in milliseconds. Convert `generation` and `pointCount` from
`bigint` to strings before JSON serialization.

Use `maximumDirections` for the direction budget and `maximumPoints` for the
raw point limit. When the direction budget is exceeded, discard queued geometry
as directed by `discardPendingVisibleTrace`.

## Build and verify

These are SDK development commands. Clone the
[source repository](https://github.com/naviapps/pointer-gestures) and run them from
its root. On macOS or Linux, use `build-web-package` to build with the producer's pinned tools.

```sh
mise run build-web-package -- --output /path/to/package
```

Omit `--output` to use `.web-build/package`. The task selects the pinned Node.js,
TypeScript compiler and matching `wasm-bindgen` archive for the host. It also
prepares the Wasm target and fetches locked Cargo dependencies.
Consumers can run the same task from a checkout of their pinned revision.

On macOS ARM64, use the [development setup](https://github.com/naviapps/pointer-gestures/blob/main/README.md#development-and-acceptance)
and run the full acceptance task.

```sh
mise run check-web-distribution
```

The task builds the package from the committed HEAD in two fresh source paths,
including one with spaces, and compares every package file, including Wasm,
provenance and checksums. The driver compiles the Rust producer and verifier from the first
snapshot and uses that binary to build and verify both snapshots.
The binding tests, npm consumer, TypeScript checks and Chromium fixture use
the same package and verifier from the first snapshot. Commit changes to the browser
fixture before running this check. The hosted macOS distribution job uses the
mise version pinned in SDK Tooling.

The task removes its temporary builds and browser evidence on exit. To keep the
browser receipt, screenshots, traces and logs, pass an absolute path outside the
checkout.

```sh
mise run check-web-distribution -- --artifacts /absolute/path/outside/checkout
```

For just the two-build comparison, use the already-installed pinned Web tools.
This mode skips the Node tests, npm consumer and browser checks.

```sh
mise run check-web-distribution -- --reproduce-only
```

The package build and distribution tasks use the
[official host archives and SHA-256 pins](https://github.com/naviapps/pointer-gestures/blob/main/mise.toml)
for the `wasm-bindgen` version in the [workspace lockfile](https://github.com/naviapps/pointer-gestures/blob/main/Cargo.lock).
Use the following commands for a focused build, receipt check or test.

```sh
mise run build-web-package
mise run build-web-package -- --verify
mise run --skip-tools check-web-source
mise run check-web-consumer -- --binding-tests
```

The Rust package builder runs Cargo offline with the workspace lockfile and matching wasm-bindgen CLI.
SDK Tooling verifies the original notices from the compiled registry crates and the
pinned Rust release.
Cargo builds the Wasm member with the browser release profile. wasm-bindgen omits
the debug `name` section so host-specific symbol names do not change the packaged
Wasm bytes. TypeScript checks the public adapter against
the generated Wasm declarations and emits both `index.js` and `index.d.ts` from
[`bindings/web/src/index.ts`](https://github.com/naviapps/pointer-gestures/blob/main/bindings/web/src/index.ts).
The builder remaps build paths, copies notices for dependencies compiled into
the browser build and emits `.web-build/package` with the full source snapshot
revision, source hashes, tool versions, dependency provenance and artifact hashes.
The source revision identifies the Git HEAD at build start, or the controller's
frozen commit identity when Git metadata is omitted. For local uncommitted edits,
HEAD identifies the baseline; the input hashes identify the actual build bytes. Identical inputs and toolchain should reproduce the
same runtime bytes; verify the hashes after copying. Tests execute the generated Wasm
in Node using binding tests in `bindings/web/tests`. Browser integration, HTTP CSP,
pointer capture, loading and accessibility need
separate consumer browser checks. Run `mise run check` for the native and
Web source suites.

`mise run check-web` verifies the package and runs the binding tests in Node.
The Rust acceptance tool then packs the generated directory with npm and installs that tarball
offline into an unrelated temporary client with an empty npm cache and lifecycle
scripts disabled. The clients under `fixtures/consumers/web` import the package
by name. The Node client resolves its explicit Wasm
and provenance exports, and executes recognition and rendering without a compiler or
native-library search path. Every retained package output is checked after installation.
The same installed client runs the TypeScript compiler pinned in `mise.toml` with
`--noEmit` against the package name and its exported declarations. The compile-only
fixture checks initialization, configuration, recognition results, rendering unions and structured pattern failures;
seven `@ts-expect-error` cases require invalid inputs and unsafe result use to fail
type checking. The fixture never executes.
`mise run check-web-consumer -- --types-only` runs the
pack/install and static declaration checks against an existing generated package.
Supply a different generated directory as the last argument to
`mise run check-web-consumer --` when needed. Set `TSC_BIN` to
an absolute path to the pinned compiler to override the executable. The builder checks
the version in `mise.toml`. The consumer fixture checks the version recorded in the
package's provenance. Ordinary consumers only need the generated package and their JS host.

## Browser acceptance

On macOS ARM64, build the package with `mise run check-web`, then run
the browser fixture using the runtimes pinned in `mise.toml`.

```sh
evidence_dir="$(mktemp -d)"
MISE_ENABLE_TOOLS=node,rust mise run check-web-browser -- --artifacts "$evidence_dir"
```

This checks `.web-build/package` and writes receipts, screenshots, traces and
logs under `web-browser` in the evidence directory. GitHub Actions can choose a
fresh path under `RUNNER_TEMP` for evidence. The browser runs headless.

Without `--artifacts`, the standalone browser verifier retains a temporary
evidence directory and prints its path. A previously verified SDK package can be checked by
running `mise run check-web-browser --`
with `--artifacts`, `--package`, `--source-revision` and `--provenance-sha256`.
The receipt records the commits of the fixture and the SDK. The browser gate
uses the Rust acceptance tool to pack and install the SDK offline. It verifies the
installed package against its provenance and checksums and serves the verified
JS/Wasm bytes and the independent static fixture on `127.0.0.1`.

The flow under test is: independent page loads the installed SDK and colocated
Wasm over HTTP, a trusted mouse drag moves down then right outside the canvas under
pointer capture, release matches command 42 and draws the returned trace, and the
dispose control releases the SDK and host listeners while preserving the copied
trace. The same input after disposal must leave state and pixels unchanged.
The gate checks page identity, meaningful visible content, absent framework error
overlays, console/page/network health, capture/release events, recognition/report
state and Canvas pixels at 1000×760 and 390×844. Screenshots and traces support
later visual inspection; pixel assertions do not replace that inspection.

The [browser fixture's lockfile](https://github.com/naviapps/pointer-gestures/blob/main/fixtures/acceptance/browser/package-lock.json)
pins the Playwright package and its registry integrity. The [browser descriptor](https://github.com/naviapps/pointer-gestures/blob/main/fixtures/acceptance/browser/package.json)
pins the Chromium version and revision with links to the upstream release and manifest.
Use the package's `sourceRevision` to read these files at the matching commit.
Provisioning runs `npm ci --ignore-scripts` and the official
`playwright install --no-shell chromium` in fresh job-local directories. It installs
no global tools, OS dependencies, security policy or base-image changes. The
browser's new headless mode uses the full Chromium browser with `channel: "chromium"`.
No SDK compiler or native framework is used by the consumer. Each provisioning
command and the browser flow have explicit time bounds. The browser receipt
records the runtime versions, source and package hashes, and the hashes of six
viewport/state screenshots and two traces. The receipt and command logs stay
under `web-browser` in the evidence directory. On failure the same receipt
records the failed result alongside available screenshots, traces and logs.

## Migrating package names

The JavaScript distribution replaces `@naviapps/pointer-gestures-web`; update npm
dependencies and imports to `@naviapps/pointer-gestures`. The Rust adapter replaces
`pointer-gestures-web` with `pointer-gestures-wasm`. Its compiled module is
`pointer_gestures_wasm.wasm`; wasm-bindgen produces `pointer_gestures_wasm.js`,
`pointer_gestures_wasm.d.ts`, `pointer_gestures_wasm_bg.wasm` and
`pointer_gestures_wasm_bg.wasm.d.ts`. Replace direct asset imports as shown above.
Rebuild and verify the complete package to regenerate matching provenance and
checksums before vendoring it; renaming generated files does not migrate an artifact.
If the default output still contains the previous package, use a fresh directory:

```sh
mise run build-web-package -- --output .web-build/pointer-gestures
mise run build-web-package -- --verify --output .web-build/pointer-gestures
mise run check-web-consumer -- .web-build/pointer-gestures --binding-tests
```

Source API
values and host-owned session data retain their existing representation.
