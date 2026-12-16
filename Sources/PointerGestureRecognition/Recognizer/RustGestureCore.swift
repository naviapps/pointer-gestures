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
    guard RecognitionABI.isSupported else { return nil }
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

/// Project values and retain immutable traces before the host can reenter the adapter.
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
    let final = value.state
    let recordedDirections = Self.directions(final.recorded)
    let reportView = value.session_report
    let report = GestureSessionReport(
      reportView,
      directions: Self.directions(
        reportView.directions, reusing: final.recorded, recordedDirections))
    func retainTrace(
      _ view: PointerGestureRecognitionTraceView, index: Int
    ) -> GestureRecognizerState.Trace {
      if view.visible == 0 && view.directions.count == 0 && view.endpoints.count == 0
        && view.raw.count == 0 && view.tail_present == 0
      {
        return .init(discardsPendingPresentation: discard)
      }
      return .init(
        taking: pointer_gesture_recognition_frame_copy_trace(frame, index), discard: discard)
    }
    func project(
      _ state: PointerGestureRecognitionStateView, trace: GestureRecognizerState.Trace
    ) -> GestureRecognizerState {
      return .init(
        status: .init(
          lifecycle: state.ready == 0 ? .idle : .ready,
          isCapturingGesture: state.capturing != 0,
          isRecordingModeEnabled: state.recording != 0,
          lastRecordedDirections: Self.directions(
            state.recorded, reusing: final.recorded, recordedDirections),
          lastFailure: Self.failure(state.failure)),
        trace: trace,
        lastSessionReport: report)
    }
    let finalTrace = retainTrace(final.trace, index: value.effect_count)
    state = project(final, trace: finalTrace)
    deliveries = (0..<value.effect_count).map { index in
      let effect = pointer_gesture_recognition_frame_effect(frame, index)
      switch effect.kind {
      case 5:
        guard let match = resolve(effect.match_value) else {
          preconditionFailure("Core match has no retained Swift command")
        }
        return .match(match)
      case 6:
        let view = effect.state.trace
        let trace =
          Self.sharesTrace(view, final.trace) ? finalTrace : retainTrace(view, index: index)
        return .trace(project(effect.state, trace: trace))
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

  private static func sharesTrace(
    _ first: PointerGestureRecognitionTraceView, _ second: PointerGestureRecognitionTraceView
  ) -> Bool {
    // The borrowed buffers are immutable and both views still belong to the live frame.
    first.visible == second.visible && first.tail_present == second.tail_present
      && first.tail.x.bitPattern == second.tail.x.bitPattern
      && first.tail.y.bitPattern == second.tail.y.bitPattern
      && first.directions.data == second.directions.data
      && first.directions.count == second.directions.count
      && first.endpoints.data == second.endpoints.data
      && first.endpoints.count == second.endpoints.count
      && first.raw.data == second.raw.data && first.raw.count == second.raw.count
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

  private static func points(_ view: PointerGestureRecognitionPointsView) -> [GesturePoint] {
    return UnsafeBufferPointer(start: view.data, count: view.count).map(point)
  }
}
