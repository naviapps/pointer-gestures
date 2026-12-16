import PointerGestureRecognition

import class CoreGraphics.CGEvent
import enum CoreGraphics.CGEventField
import class CoreGraphics.CGEventSource
import enum CoreGraphics.CGEventSourceStateID
import enum CoreGraphics.CGEventTapLocation
import enum CoreGraphics.CGEventType
import enum CoreGraphics.CGMouseButton

extension GestureEventTap {
  struct ReplayBatch {
    let events: [CGEvent]
    let button: PointerButton
    let endsCapture: Bool

    var isReleaseOnly: Bool { endsCapture && events.count == 1 }
  }

  /// Replays the concrete Core Graphics events for a recognizer replay request.
  ///
  /// Click requests post down and up. Drags post down, movement and up; empty drags do nothing
  /// and single-point drags become clicks. Drag starts omit up. Releases post only up. A release
  /// for a live press that remained fully consumed ends capture without posting an up.
  /// Events are marked to bypass capture and preserve the captured press's click count.
  /// When the native recipient at the captured press location changes, a replay does not
  /// post a new down or its associated events.
  /// Down uses the original press's native modifier flags; movement and up use the latest captured
  /// pointer event's flags. Without captured input, replay uses a single click and source flags.
  /// A terminal batch posted during the original button-up callback may replace that event when
  /// the batch belongs to the same consumed press and capture has not reentered or stopped.
  public func replay(_ request: GestureReplayRequest) {
    enqueueReplay(request) { deliver in
      deliver()
      return true
    }
  }

  /// Offers a complete replay operation for guaranteed delivery during the recognizer callback.
  ///
  /// The synchronous `accept` callback must return `true` only after taking ownership for delivery
  /// exactly once on the main actor and in request order. Accepted operations must survive tap
  /// shutdown, owner teardown and cancellation of unrelated host work. On `false`, do not retain
  /// or execute the operation. Refusal leaves capture metadata available for fallback during
  /// the same callback. An invalid request does not call `accept`.
  ///
  /// Returns whether delivery was accepted. An accepted terminal batch may replace the original
  /// button-up within the same input callback for a previously consumed press. When a release
  /// request ends a live, fully consumed press, the accepted operation posts no native events.
  @discardableResult
  public func enqueueReplay(
    _ request: GestureReplayRequest,
    accepting accept: (@escaping @MainActor @Sendable () -> Void) -> Bool
  ) -> Bool {
    guard let batch = replayBatch(for: request) else { return false }
    return acceptReplayBatch(batch, accepting: accept)
  }

  /// Enqueues a replay in a retained FIFO. An exact live drag-start replay also owns its
  /// original button's subsequent movement and release, so they cannot pass ahead of its Down.
  ///
  /// The queue must take each operation synchronously and run it later exactly once, in order on
  /// the main actor, even after the tap or host shuts down. It must not run the operation inside
  /// `inOrder`. Only one continued movement is pending at a time. The physical release is retained.
  /// If capture is lost before an open start is delivered, that start is discarded; otherwise a
  /// fallback release is queued. A pair whose physical release is already owned remains deliverable.
  /// A change of recipient before a replayed down suppresses the down and its continuation.
  @discardableResult
  public func enqueueReplayFollowingThrough(
    _ request: GestureReplayRequest,
    inOrder enqueue:
      @escaping @MainActor @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void
  ) -> Bool {
    guard let batch = replayBatch(for: request) else { return false }
    if case .dragStart = request, let accepted = acceptOrderedDragStart(batch, enqueue: enqueue) {
      return accepted
    }
    return acceptReplayBatch(batch) { delivery in
      enqueue(delivery)
      return true
    }
  }

  func makeContinuationRelease(button: PointerButton, at location: GesturePoint) -> CGEvent? {
    guard location.isFinite, let mouseButton = button.cgMouseButton else { return nil }
    return replayedButtonEvent(
      type: button.cgEventTypes.up, button: mouseButton, at: location, source: replayEventSource())
  }

  private func replayBatch(for request: GestureReplayRequest) -> ReplayBatch? {
    request.withUnsafeReplayPlan { button, steps in
      guard let mouseButton = button.cgMouseButton else { return nil }
      let source = replayEventSource()
      let types = button.cgEventTypes
      var events: [CGEvent] = []
      events.reserveCapacity(steps.count)
      for step in steps {
        guard let phase = GestureReplayPhase(rawValue: step.phase) else { return nil }
        let type =
          switch phase {
          case .down: types.down
          case .move: types.moved
          case .up: types.up
          }
        let point = GesturePoint(x: step.point.x, y: step.point.y)
        guard
          let event = replayedButtonEvent(
            type: type, button: mouseButton, at: point, source: source)
        else { return nil }
        events.append(event)
      }
      return ReplayBatch(
        events: events, button: button,
        endsCapture: steps.last?.phase == GestureReplayPhase.up.rawValue)
    }
  }
}

private func replayEventSource() -> CGEventSource? {
  let source = CGEventSource(stateID: .hidSystemState)
  source?.localEventsSuppressionInterval = 0
  return source
}

private func replayedButtonEvent(
  type: CGEventType,
  button: CGMouseButton,
  at location: GesturePoint,
  source: CGEventSource?
) -> CGEvent? {
  guard
    let event = CGEvent(
      mouseEventSource: source,
      mouseType: type,
      mouseCursorPosition: location.cgPoint,
      mouseButton: button
    )
  else {
    return nil
  }
  ReplayedEventMarker.mark(event)
  return event
}
