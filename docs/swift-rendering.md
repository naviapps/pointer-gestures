# `PointerGestureRendering`

Plan pointer gesture geometry with the shared Rust implementation.

## Overview

Use `GesturePath.planLiveTrace` for a validated live path and
`GesturePath.planPattern` for a compact preview. Coordinates use the caller's
drawing space. Paths own command
values copied from owned native geometry. Commands use moves, lines, cubic Bézier curves
and closing a subpath, with identical planning for native renderers. Captured runs
are projected onto cardinal axes from the stroke origin. Segment lengths are
checked after projection, including when the live tail replaces the final
endpoint. Default corners use a 24-point radius limit, bounded by half of
neighboring segments. The planner includes optional tail updates along the
captured axes and conservative visibility checks. Paths do not create windows,
views, colors or animation tasks.

Both planners return a typed `Result`. The shared Rust planner reports missing
directions, a mismatched point count, or coordinates that cannot be represented
as finite geometry. Unknown native statuses or results missing their geometry
owner report an invalid native result.

`PointerGestureRenderingSwiftUI` offers `swiftUIPath` for copied command values.
Its live overlay and preview views build owned native paths directly from the
Rust command buffer. The optional `PointerGestureRenderingMacOS`
adapter owns macOS overlay resources and display lifecycle. Hosts own recognition,
activation, permissions and appearance policy.

## Portable presentation

`GestureOverlayTrace` retains immutable Rust trace data and cached bounds.
Its `directions` and `points` properties copy the arrays when read. The live
renderer and trace equality operate on the native snapshot.
`GestureOverlayTraceConverter` converts recognition snapshots without retaining
their raw history or a recognizer. Native snapshots lend their direction and
endpoint buffers directly to the Rust renderer. Use one serial converter to reuse endpoint
storage while the tail changes. Hidden, empty or invalid inputs release the
converter's cached geometry and return `nil`. Previously returned traces remain valid.
The Rust renderer determines whether the directions and endpoints can share the
previous snapshot's geometry.
`GestureOverlayTrace.replacingTailPoint(with:)` shares native coordinates and cached
bounds with a prior immutable trace, avoiding their repeated copies on tail-only motion.
Access one `GestureOverlayState` serially. Pass monotonic nanoseconds to `update`
and `tick` and schedule the next tick at `GestureOverlayUpdate.deadlineNanoseconds`.
Snapshots outlive later calls and the state object. Rust clamps clock regressions
and saturates deadlines. Hosts own timers and callbacks.
Presentation updates compare their change flag, trace value and deadline.
Returning to the currently presented geometry cancels an older queued movement or hide;
an unchanged trace can therefore clear the next deadline.

`GestureOverlayTiming` normalizes non-positive, non-finite or unrepresentable
intervals to 1/60 second and invalid lag distances to 24 points. Use
`GestureOverlayState.configure(timing:nowNanoseconds:)` to change cadence and
schedule the deadline returned by the shared reducer.

- `GestureOverlayTrace`
- `GestureOverlayTrace.replacingTailPoint(with:)`
- `GestureOverlayTraceConverter`
- `GestureOverlayTraceConverter.init()`
- `GestureOverlayTraceConverter.convert(_:)`
- `GestureOverlayTiming`
- `GestureOverlayState`
- `GestureOverlayUpdate`

Viewport filtering uses immutable, Sendable `GestureOverlayTraceFilter` values
over each trace's Rust-owned bounds. Filters select payloads without UI or window state.

- `GestureOverlayTraceFilter`

## Immediate Cancellation

Pass `nil` to `update(_:nowNanoseconds:)` for a normal hide. When recognition
reports `discardsPendingPresentation`, call `clear(nowNanoseconds:)`. See
[shared presentation behavior](../README.md#input-and-geometry-contracts).
