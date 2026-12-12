import CPointerGestureRecognition
import Foundation

/// Swift owns the handle; Rust alone owns recognition. No borrowed pointer escapes a call.
@MainActor
final class RustGestureCore<Match: Sendable> {
  private var handle: OpaquePointer?
  private var now: UInt64 = 0
  private var matcher = GesturePatternMatcher<Match>()
  private var inputMatcher: GesturePatternMatcher<Match>?
  private var inputGeneration: UInt64 = 0
  private let onAbandonedInput: @MainActor @Sendable ([GestureReplayRequest]) -> Void

  init?(
    config: PointerGestureRecognitionConfig,
    onAbandonedInput: @escaping @MainActor @Sendable ([GestureReplayRequest]) -> Void
  ) {
    guard pointer_gesture_recognition_abi_version() == POINTER_GESTURE_RECOGNITION_ABI_VERSION
    else { return nil }
    guard let handle = pointer_gesture_recognition_engine_create(config) else { return nil }
    self.handle = handle
    self.onAbandonedInput = onAbandonedInput
  }

  isolated deinit {
    if let frame = close() {
      onAbandonedInput(
        frame.deliveries.compactMap {
          if case .replay(let request) = $0 { request } else { nil }
        })
    }
  }

  func useMatcher(_ matcher: GesturePatternMatcher<Match>) {
    guard let handle else { return }
    matcher.withForeignHandle { pointer_gesture_recognition_engine_use_matcher(handle, $0) }
    self.matcher = matcher
  }

  func updateTuning(
    _ config: PointerGestureRecognitionConfig, now: UInt64, resetUnchanged: Bool = false
  ) -> Bool {
    guard let handle else { return false }
    self.now = now
    return pointer_gesture_recognition_engine_update_tuning(
      handle, config, now, resetUnchanged ? 1 : 0) == 1
  }

  func step(_ event: PointerGestureRecognitionEvent) -> GestureCoreFrame<Match>? {
    guard let handle else { return nil }
    now = event.now_ns
    let lookup = inputMatcher ?? matcher
    let frame = GestureCoreFrame(
      taking: pointer_gesture_recognition_engine_step(handle, event)!, resolve: lookup.value)
    if frame.inputGeneration == 0 {
      inputMatcher = nil
    } else if frame.inputGeneration != inputGeneration {
      inputMatcher = matcher
    }
    inputGeneration = frame.inputGeneration
    return frame
  }

  /// Consume once, before any host callbacks; repeated close and later input are harmless.
  func close() -> GestureCoreFrame<Match>? {
    guard let handle else { return nil }
    self.handle = nil
    let lookup = inputMatcher ?? matcher
    inputMatcher = nil
    let frame = pointer_gesture_recognition_engine_step(
      handle, .init(kind: 5, button: 0, x: 0, y: 0, now_ns: now, value: 0))!
    pointer_gesture_recognition_engine_destroy(handle)
    return GestureCoreFrame(taking: frame, resolve: lookup.value)
  }
}

enum GestureCoreDelivery<Match: Sendable>: Sendable {
  case replay(GestureReplayRequest)
  case match(Match)
  case trace(GestureRecognizerState)
}

/// A complete value copy releases the foreign frame before the host can reenter the adapter.
struct GestureCoreFrame<Match: Sendable>: Sendable {
  let disposition: UInt32
  let inputGeneration: UInt64
  let discardVisible: Bool
  let state: GestureRecognizerState
  let deadline: UInt64?
  let deliveries: [GestureCoreDelivery<Match>]

  fileprivate init(taking frame: OpaquePointer, resolve: (UInt64) -> Match?) {
    defer { pointer_gesture_recognition_frame_destroy(frame) }
    let value = pointer_gesture_recognition_frame_view(frame)
    disposition = value.disposition
    inputGeneration = value.input_generation
    let discard = value.discard_visible != 0
    discardVisible = discard
    deadline = value.deadline_present == 0 ? nil : value.deadline_ns
    let recordedDirections = Self.directions(value.recorded)
    let reportView = pointer_gesture_recognition_frame_session_report(frame)
    let report = GestureSessionReport(
      reportView,
      directions: Self.directions(
        reportView.directions, reusing: value.recorded, recordedDirections))
    func project(
      _ trace: PointerGestureRecognitionTraceView, ready: UInt32, capturing: UInt32,
      recording: UInt32, failure: UInt32, recorded: PointerGestureRecognitionDirectionsView,
      reusing copy: GestureRecognizerState? = nil
    ) -> GestureRecognizerState {
      .init(
        status: .init(
          lifecycle: ready == 0 ? .idle : .ready,
          isCapturingGesture: capturing != 0,
          isRecordingModeEnabled: recording != 0,
          lastRecordedDirections: Self.directions(
            recorded, reusing: value.recorded, recordedDirections),
          lastFailure: Self.failure(failure)),
        trace: .init(
          isVisible: trace.visible != 0, discardsPendingPresentation: discard,
          rawPoints: Self.points(trace.raw, reusing: value.raw, copy?.trace.rawPoints),
          directions: Self.directions(
            trace.directions, reusing: value.directions, copy?.trace.directions),
          directionEndpoints: Self.points(
            trace.endpoints, reusing: value.endpoints, copy?.trace.directionEndpoints),
          tailPoint: trace.tail_present == 0 ? nil : Self.point(trace.tail)),
        lastSessionReport: report)
    }
    let finalState = project(
      .init(
        visible: value.visible, directions: value.directions, endpoints: value.endpoints,
        raw: value.raw, tail_present: value.tail_present, tail: value.tail),
      ready: value.ready, capturing: value.capturing, recording: value.recording,
      failure: value.failure, recorded: value.recorded)
    state = finalState
    deliveries = (0..<value.effect_count).map { index in
      let effect = pointer_gesture_recognition_frame_effect(frame, index)
      switch effect.kind {
      case 5:
        guard let match = resolve(effect.match_value) else {
          preconditionFailure("Core match has no retained Swift command")
        }
        return .match(match)
      case 6:
        return .trace(
          project(
            effect.trace, ready: effect.ready, capturing: effect.capturing,
            recording: effect.recording, failure: effect.failure, recorded: effect.recorded,
            reusing: finalState))
      case 1, 4:
        let button = PointerButton(coreCode: effect.button)
        let point = Self.point(
          UnsafeBufferPointer(start: effect.points.data, count: effect.points.count)[0])
        return .replay(
          effect.kind == 1 ? .click(button: button, at: point) : .release(button: button, at: point)
        )
      case 2, 3:
        let button = PointerButton(coreCode: effect.button)
        let points = Self.points(effect.points)
        return .replay(
          effect.kind == 2
            ? .drag(button: button, points: points) : .dragStart(button: button, points: points))
      default: preconditionFailure("Unknown core delivery")
      }
    }
  }

  private static func failure(_ code: UInt32) -> GestureRecognizerFailure? {
    switch code {
    case 0: nil
    case 1: .recognitionDisabled
    case 2: .modifiersNotSatisfied
    case 3: .gestureSessionExpired
    default: preconditionFailure("Unknown core failure")
    }
  }

  private static func directions(
    _ view: PointerGestureRecognitionDirectionsView,
    reusing original: PointerGestureRecognitionDirectionsView = .init(),
    _ copy: [GestureDirection]? = nil
  ) -> [GestureDirection] {
    // Native views stay inside their owner; only an existing owned Swift array is reused.
    if let copy, view.data == original.data, view.count == original.count { return copy }
    return UnsafeBufferPointer(start: view.data, count: view.count).map {
      GestureDirection(coreCode: $0)
    }
  }

  private static func point(_ value: PointerGestureRecognitionPoint) -> GesturePoint {
    .init(x: value.x, y: value.y)
  }

  private static func points(
    _ view: PointerGestureRecognitionPointsView,
    reusing original: PointerGestureRecognitionPointsView = .init(),
    _ copy: [GesturePoint]? = nil
  ) -> [GesturePoint] {
    if let copy, view.data == original.data, view.count == original.count { return copy }
    return UnsafeBufferPointer(start: view.data, count: view.count).map(point)
  }
}
