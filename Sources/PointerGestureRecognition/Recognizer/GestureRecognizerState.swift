import CPointerGestureRecognition

/// Combined observable state for a gesture recognizer.
public struct GestureRecognizerState: Equatable, Sendable {
  /// Observable recognizer status.
  public struct Status: Equatable, Sendable {
    /// Event-source lifecycle exposed by ``GestureRecognizer`` state.
    public enum Lifecycle: Equatable, Sendable {
      /// The recognizer is stopped.
      case idle

      /// The recognizer is starting its event source.
      case starting

      /// The recognizer is ready to receive gesture input.
      case ready

      /// The recognizer is waiting to retry event-source startup.
      case retrying

      /// The recognizer failed to start and has no scheduled retry.
      case failed
    }

    /// Event-source lifecycle.
    public let lifecycle: Lifecycle
    /// Whether an active gesture session is currently capturing directions.
    public let isCapturingGesture: Bool
    /// Whether recording mode is enabled.
    public let isRecordingModeEnabled: Bool
    /// Directions recorded by the last completed gesture session, including recording-mode
    /// captures.
    public let lastRecordedDirections: [GestureDirection]
    /// Last startup, enablement-policy, modifier-policy, or input-expiration failure.
    public let lastFailure: GestureRecognizerFailure?

    /// Creates observable recognizer status.
    public init(
      lifecycle: Lifecycle = .idle,
      isCapturingGesture: Bool = false,
      isRecordingModeEnabled: Bool = false,
      lastRecordedDirections: [GestureDirection] = [],
      lastFailure: GestureRecognizerFailure? = nil
    ) {
      self.lifecycle = lifecycle
      self.isCapturingGesture = isCapturingGesture
      self.isRecordingModeEnabled = isRecordingModeEnabled
      self.lastRecordedDirections = lastRecordedDirections
      self.lastFailure = lastFailure
    }
  }

  /// Observable trace state for a gesture recognizer.
  public struct Trace: Equatable, Sendable {
    private final class NativeSnapshot: @unchecked Sendable {
      let owner: OpaquePointer
      let view: PointerGestureRecognitionTraceView

      init(taking snapshot: PointerGestureRecognitionTraceSnapshot) {
        self.owner = snapshot.owner!
        self.view = snapshot.view
      }

      deinit { pointer_gesture_recognition_trace_destroy(owner) }
    }

    private enum Storage: Sendable {
      case values([GesturePoint], [GestureDirection], [GesturePoint])
      case native(NativeSnapshot)
    }

    private let storage: Storage

    /// Whether the trace is visible after recording feedback or a valid matcher prefix.
    public let isVisible: Bool
    /// Hidden traces with this intent discard queued/final rendering immediately.
    /// Normal completion leaves this false so renderers can present the final frame.
    public let discardsPendingPresentation: Bool
    /// Copies the published raw gesture point history.
    public var rawPoints: [GesturePoint] {
      switch storage {
      case .values(let raw, _, _): raw
      case .native(let snapshot):
        withExtendedLifetime(snapshot) { Self.copyPoints(snapshot.view.raw) }
      }
    }
    /// Copies the gesture directions currently shown by the trace.
    public var directions: [GestureDirection] {
      switch storage {
      case .values(_, let directions, _): directions
      case .native(let snapshot):
        withExtendedLifetime(snapshot) {
          UnsafeBufferPointer(
            start: snapshot.view.directions.data, count: snapshot.view.directions.count
          ).map(GestureDirection.init(coreCode:))
        }
      }
    }
    /// Copies the trace start point plus one normalized endpoint per direction.
    public var directionEndpoints: [GesturePoint] {
      switch storage {
      case .values(_, _, let endpoints): endpoints
      case .native(let snapshot):
        withExtendedLifetime(snapshot) { Self.copyPoints(snapshot.view.endpoints) }
      }
    }
    /// Latest pointer point for low-latency live trace rendering.
    public let tailPoint: GesturePoint?

    /// Creates observable trace state.
    public init(
      isVisible: Bool = false,
      discardsPendingPresentation: Bool = false,
      rawPoints: [GesturePoint] = [],
      directions: [GestureDirection] = [],
      directionEndpoints: [GesturePoint] = [],
      tailPoint: GesturePoint? = nil
    ) {
      self.isVisible = isVisible
      self.discardsPendingPresentation = !isVisible && discardsPendingPresentation
      self.storage = .values(rawPoints, directions, directionEndpoints)
      self.tailPoint = tailPoint
    }

    init(taking snapshot: PointerGestureRecognitionTraceSnapshot, discard: Bool) {
      let view = snapshot.view
      isVisible = view.visible != 0
      discardsPendingPresentation = !isVisible && discard
      storage = .native(NativeSnapshot(taking: snapshot))
      tailPoint = view.tail_present == 0 ? nil : .init(x: view.tail.x, y: view.tail.y)
    }

    // The closure borrows immutable buffers only for one Rust rendering call.
    package func withNativeRenderGeometry<Value>(
      _ body: (UnsafeBufferPointer<UInt32>, UnsafeRawPointer?, Int) -> Value
    ) -> Value? {
      guard case .native(let snapshot) = storage else { return nil }
      return withExtendedLifetime(snapshot) {
        body(
          .init(start: snapshot.view.directions.data, count: snapshot.view.directions.count),
          UnsafeRawPointer(snapshot.view.endpoints.data), snapshot.view.endpoints.count)
      }
    }

    private static func copyPoints(_ view: PointerGestureRecognitionPointsView) -> [GesturePoint] {
      UnsafeBufferPointer(start: view.data, count: view.count).map { .init(x: $0.x, y: $0.y) }
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
      guard lhs.isVisible == rhs.isVisible,
        lhs.discardsPendingPresentation == rhs.discardsPendingPresentation
      else { return false }
      if case .native(let left) = lhs.storage, case .native(let right) = rhs.storage {
        if left === right { return true }
        return withExtendedLifetime((left, right)) {
          pointer_gesture_recognition_trace_equals(left.owner, right.owner) != 0
        }
      }
      return lhs.tailPoint == rhs.tailPoint && lhs.directions == rhs.directions
        && lhs.directionEndpoints == rhs.directionEndpoints && lhs.rawPoints == rhs.rawPoints
    }
  }

  /// Status for event-source startup and recognition.
  public let status: Status
  /// Trace state for visual feedback.
  public let trace: Trace
  /// Latest completed retained session; no pointer coordinates or event history.
  public let lastSessionReport: GestureSessionReport?

  /// Creates combined observable recognizer state.
  public init(
    status: Status = .init(), trace: Trace = .init(), lastSessionReport: GestureSessionReport? = nil
  ) {
    self.status = status
    self.trace = trace
    self.lastSessionReport = lastSessionReport
  }
}
