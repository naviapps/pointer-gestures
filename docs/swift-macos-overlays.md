# `PointerGestureRenderingMacOS`

Optional macOS overlay resources for the shared pointer gesture renderer.

## Overview

`GestureOverlayCoordinator` owns one trace subscription, primary-first display
snapshots, per-display filtered delivery, transparent SwiftUI windows and coalesced
screen/configuration invalidations. Appearance and cadence update existing resources;
changed display frames rebuild them. Selecting this product does not add AppKit to the
portable rendering product or to recognition-only consumers.

Construction is inactive. Retain a coordinator and explicitly call
`GestureOverlayCoordinator.configureOverlays(gestureRecognizer:)` after the host
has selected its activation and permission policy. The configuration closure receives
`GestureOverlayDisplay` values; return the host's chosen styling and cadence.
The adapter reads no preferences and requests no permissions.

Call `GestureOverlayCoordinator.removeOverlays()` to invalidate queued rebuilds,
cancel trace delivery and close windows synchronously. Reconfiguration replaces the
old subscription. Release performs the same teardown. Resource callbacks may remove
or replace the active overlays without an older build reclaiming ownership.

## Display and presentation contracts

Display frames use AppKit desktop points. Preserve primary-first ordering, matching
`NSScreen.screens`. Recognition uses the top-left of that primary display, including
negative y values for displays above it. The adapter applies the same transform for
viewport filtering and SwiftUI drawing. Refresh capability is reported as a value;
the host chooses how to bound its rendering rate.

AppKit windows use `GestureOverlayModel` for presentation. Windows remain ordered
and click-through until their explicit display lifetime ends.

Per-display subscriptions suppress duplicate filtered payloads. A callback may cancel
itself, add a subscriber, or publish newer recognition state. Newer state invalidates
older fanout before another display receives it. Snapshot conversion happens once
per recognition update, independently of display count.

## Injection and native validation

Inject `screensProvider`, `notificationCenter`, `configurationChangeEvents` and
`makeWindow` to exercise the lifecycle without native windows. Factories receive
`GestureOverlayWindowTraceSource` and return `GestureOverlayWindowResource`
resources. Implement `configure(traceSource:configuration:)` to rebind filtered input
and update style/cadence without resetting presentation. Retain each observation
token and cancel it when rebinding or closing a custom resource.
Configuration streams are captured at observation start and cancelled at removal;
a delayed consumer never creates a replacement stream after teardown.

The default factory uses a borderless `NSWindow` and `NSHostingController`.
Run the window suite in an owned isolated macOS desktop with the SDK's prepared
frameworks and a logged-in user:

```sh
POINTER_GESTURES_NATIVE_WINDOWS=1 swift test \
  --filter 'GestureOverlayWindowTests|RustGestureOverlayWindowTests' -Xswiftc -warnings-as-errors
```

Require the native window cases to run with zero skips and failures. With
[VM Runner](https://github.com/naviapps/vm-runner/blob/main/docs/LOCAL-VERIFICATION.md),
capture the clean SDK sources with `verify-workspace` in an owned Tart profile.
To reuse the host build offline, verify it with
`mise run sdk-tooling -- xcframework --verify`, archive `Artifacts/` with TAR
to preserve symlinks, and pass the archive with `--guest-stdin`. Check its
recorded SHA-256, extract it at the guest source root, and run the same command.
The source snapshot, artifact receipts and guest log identify the inputs and
the result.

The Windows adapter uses the same Rust geometry, trace filtering and presentation state.
Hosts may draw into their own controls or explicitly activate the optional native
Windows overlay. This macOS product is independent of that resource adapter.
The [native macOS C overlay](../README.md#native-macos-overlay) uses the same Rust
presentation state through a flipped AppKit view.

## Immediate Cancellation

The default resource forwards recognition's discard flag to its SwiftUI model.
Custom resources must honor
`GestureOverlayWindowTraceSource.initiallyDiscardsPendingPresentation` when
binding, and the Boolean from its `observe` closure on later updates. Call
`GestureOverlayModel.clear()` for a discard and `GestureOverlayModel.update(_:)`
for ordinary trace or hide updates.
See [shared presentation behavior](../README.md#input-and-geometry-contracts).
