import CPointerGestureRecognition

/// A platform-neutral request to replay consumed pointer-button input.
public enum GestureReplayRequest: Equatable, Sendable {
  /// A request to replay a full pointer-button click at the provided location.
  case click(button: PointerButton, at: GesturePoint)
  /// A request to replay consumed pointer-button locations as a drag sequence.
  ///
  /// Platform adapters deliver the shared replay plan as native events.
  case drag(button: PointerButton, points: [GesturePoint])
  /// A request to replay the beginning of a consumed pointer-button drag without a release.
  ///
  /// Use this when recognition stops before the physical button is released. Platform adapters
  /// should replay the button-down and consumed drag movement, then allow later real events through.
  case dragStart(button: PointerButton, points: [GesturePoint])
  /// A request to replay only the pointer-button release at the provided location.
  case release(button: PointerButton, at: GesturePoint)
}

package enum GestureReplayPhase: UInt32 {
  case down = 1
  case move = 2
  case up = 3
}

extension GestureReplayRequest {
  private enum Mode: UInt32 {
    case open = 1
    case complete = 2
    case release = 3
  }

  /// The initialized replay steps are valid only for the duration of `body`.
  package func withUnsafeReplayPlan<Result>(
    _ body: (PointerButton, UnsafeBufferPointer<PointerGestureRecognitionReplayStep>) -> Result?
  ) -> Result? {
    let button: PointerButton
    let points: [GesturePoint]
    let mode: Mode
    switch self {
    case .click(let capturedButton, let point):
      (button, points, mode) = (capturedButton, [point], .complete)
    case .drag(let capturedButton, let path):
      (button, points, mode) = (capturedButton, path, .complete)
    case .dragStart(let capturedButton, let path):
      (button, points, mode) = (capturedButton, path, .open)
    case .release(let capturedButton, let point):
      (button, points, mode) = (capturedButton, [point], .release)
    }

    let input = points.map { PointerGestureRecognitionPoint(x: $0.x, y: $0.y) }
    return input.withUnsafeBufferPointer { source in
      withUnsafeTemporaryAllocation(
        of: PointerGestureRecognitionReplayStep.self,
        capacity: Int(POINTER_GESTURE_RECOGNITION_MAX_REPLAY_STEPS)
      ) { output in
        let count = pointer_gesture_recognition_replay_plan(
          mode.rawValue, source.baseAddress, source.count, output.baseAddress, output.count)
        guard count > 0, count <= output.count else { return nil }

        return body(button, UnsafeBufferPointer(start: output.baseAddress, count: count))
      }
    }
  }
}
