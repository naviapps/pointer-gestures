import CPointerGestureRecognition

@MainActor
final class MacOSRecognizerHost {
  weak var projection: MacOSRecognizerProjection?
  private var revision: UInt64 = 0
  private let select:
    @MainActor (MacOSRecognizerHost, GesturePoint, GestureModifierFlags, Bool)
      -> PointerGestureMacosGestureSelection
  fileprivate let enqueueReplay:
    @MainActor @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void

  init<Match: Sendable>(
    configuration: GestureRecognizerConfiguration<Match>,
    makeMatchHandler: (@MainActor @Sendable () -> (@MainActor @Sendable (Match) -> Void))?,
    enqueueReplay:
      @escaping @MainActor @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void
  ) {
    self.enqueueReplay = enqueueReplay
    select = { host, point, modifiers, recording in
      let revision = host.revision
      let context = configuration.recognitionContext(point)
      guard host.revision == revision else { return .init() }
      let enabled = configuration.isRecognitionEnabled(context)
      guard host.revision == revision, enabled else { return .init() }
      if recording { return .init(enabled: 1, modifiers: 1, matcher: nil, lease: nil) }
      let approved = configuration.areModifiersSatisfied(modifiers, context)
      guard host.revision == revision else { return .init() }
      guard approved else { return .init(enabled: 1, modifiers: 0, matcher: nil, lease: nil) }

      let matcher = configuration.makeMatcher(context)
      guard host.revision == revision else { return .init() }
      guard !matcher.isEmpty else {
        return .init(enabled: 1, modifiers: 1, matcher: nil, lease: nil)
      }
      let onMatch = makeMatchHandler?() ?? configuration.onMatch
      guard host.revision == revision else { return .init() }
      let lease = MatchLease(context: context) { identifier in
        guard let match = matcher.value(for: identifier) else {
          preconditionFailure("Core match has no retained Swift command")
        }
        onMatch(match)
      }
      // The callback's retained lease keeps the matcher storage live until Rust copies it.
      return matcher.withForeignHandle {
        .init(
          enabled: 1, modifiers: 1, matcher: $0, lease: Unmanaged.passRetained(lease).toOpaque())
      }
    }
  }

  static var callbacks: PointerGestureMacosRecognizerCallbacks {
    .init(
      select: selectMacOSPress, matched: deliverMacOSMatch, observe: observeMacOSRecognizer,
      offer: offerMacOSReplay, recipient: nil, post: nil,
      release_context: releaseMacOSRecognizerHost, release_selection: releaseMacOSMatchLease)
  }

  fileprivate func select(
    _ point: GesturePoint, _ modifiers: UInt32, recording: Bool
  ) -> PointerGestureMacosGestureSelection {
    select(self, point, .init(rawValue: Int(modifiers)), recording)
  }

  fileprivate func receive(_ update: PointerGestureMacosRecognizerUpdate) {
    revision &+= 1
    let operation = revision
    projection?.receive(update) { self.revision == operation }
  }
}

@MainActor
final class MacOSRecognizerProjection {
  let observations = GestureRecognizerObservationCenter()
  private(set) var state = GestureRecognizerState()
  var handle: OpaquePointer?

  func receive(_ update: PointerGestureMacosRecognizerUpdate, isCurrent: () -> Bool) {
    if update.kind == 2 {
      observations.discardPendingVisibleTraceSnapshots()
      return
    }
    guard let handle else { return }
    let previous = state
    let next = Self.decode(update, handle: handle)
    state = next
    let traceChanged = previous.trace != next.trace
    let visibilityChanged = previous.trace.isVisible != next.trace.isVisible
    if traceChanged || previous.status != next.status
      || previous.lastSessionReport != next.lastSessionReport
    {
      observations.scheduleSnapshot(next, retainingTransition: visibilityChanged)
    }
    guard traceChanged,
      update.kind == 1 || visibilityChanged || next.trace.discardsPendingPresentation
    else { return }
    observations.deliverTrace(next.trace) { hasDeliveredVisibleTrace in
      isCurrent()
        && (next.trace.discardsPendingPresentation
          || next.trace.isVisible && !previous.trace.isVisible
          || hasDeliveredVisibleTrace)
    }
  }

  private static func decode(_ update: PointerGestureMacosRecognizerUpdate, handle: OpaquePointer)
    -> GestureRecognizerState
  {
    let native = update.state
    var discard: UInt32 = 0
    let retainedTrace = pointer_gesture_recognition_macos_recognizer_copy_trace(handle, &discard)
    let trace: GestureRecognizerState.Trace =
      retainedTrace.owner == nil
      ? .init(discardsPendingPresentation: discard != 0)
      : .init(taking: retainedTrace, discard: discard != 0)
    let lifecycle: GestureRecognizerState.Status.Lifecycle =
      switch update.lifecycle {
      case 0: .idle
      case 1: .starting
      case 2: .ready
      case 3: .retrying
      case 4: .failed
      default: preconditionFailure("Unknown native startup lifecycle")
      }
    let failure: GestureRecognizerFailure? =
      if update.start_failed != 0 {
        .eventSourceStartFailed
      } else {
        switch native.failure {
        case 0: nil
        case 1: .recognitionDisabled
        case 2: .modifiersNotSatisfied
        case 3: .gestureSessionExpired
        default: preconditionFailure("Unknown native recognition failure")
        }
      }
    let recorded = directions(native.recorded)
    let report = update.session_report
    return .init(
      status: .init(
        lifecycle: lifecycle, isCapturingGesture: native.capturing != 0,
        isRecordingModeEnabled: native.recording != 0, lastRecordedDirections: recorded,
        lastFailure: failure),
      trace: trace,
      lastSessionReport: .init(
        report,
        directions: report.directions.data == native.recorded.data
          && report.directions.count == native.recorded.count
          ? recorded : directions(report.directions)))
  }

  private static func directions(_ view: PointerGestureRecognitionDirectionsView)
    -> [GestureDirection]
  {
    UnsafeBufferPointer(start: view.data, count: view.count).map(GestureDirection.init(coreCode:))
  }
}

@MainActor
private final class MatchLease {
  let context: GestureRecognitionContext?
  let deliver: @MainActor (UInt64) -> Void

  init(context: GestureRecognitionContext?, deliver: @escaping @MainActor (UInt64) -> Void) {
    self.context = context
    self.deliver = deliver
  }
}

@MainActor
private final class MacOSReplayOperation {
  private var handle: OpaquePointer?

  init(_ handle: OpaquePointer) { self.handle = handle }

  isolated deinit { finish(deliver: false) }

  func finish(deliver: Bool) {
    guard let handle else { return }
    self.handle = nil
    pointer_gesture_recognition_macos_replay_finish(handle, deliver ? 1 : 0)
  }
}

private func selectMacOSPress(
  _ context: UnsafeMutableRawPointer?, _ nativePoint: PointerGestureRecognitionPoint,
  _ modifiers: UInt32, _ recording: UInt32
) -> PointerGestureMacosGestureSelection {
  guard let context else { return .init() }
  let host = Unmanaged<MacOSRecognizerHost>.fromOpaque(context).takeUnretainedValue()
  let point = GesturePoint(x: nativePoint.x, y: nativePoint.y)
  var value = PointerGestureMacosGestureSelection()
  withUnsafeMutablePointer(to: &value) { result in
    nonisolated(unsafe) let result = result
    MainActor.assumeIsolated {
      result.pointee = host.select(point, modifiers, recording: recording != 0)
    }
  }
  return value
}

private func deliverMacOSMatch(
  _: UnsafeMutableRawPointer?, _ identifier: UInt64, _ selection: UnsafeMutableRawPointer?
) {
  guard let selection else { return }
  let lease = Unmanaged<MatchLease>.fromOpaque(selection).takeUnretainedValue()
  MainActor.assumeIsolated { lease.deliver(identifier) }
}

private func observeMacOSRecognizer(
  _ context: UnsafeMutableRawPointer?, _ update: UnsafePointer<PointerGestureMacosRecognizerUpdate>?
) {
  guard let context, let update else { return }
  let host = Unmanaged<MacOSRecognizerHost>.fromOpaque(context).takeUnretainedValue()
  nonisolated(unsafe) let borrowedUpdate = update
  MainActor.assumeIsolated { host.receive(borrowedUpdate.pointee) }
}

private func offerMacOSReplay(_ context: UnsafeMutableRawPointer?, _ handle: OpaquePointer?)
  -> UInt32
{
  guard let handle else { return 0 }
  guard let context else {
    pointer_gesture_recognition_macos_replay_finish(handle, 0)
    return 0
  }
  let host = Unmanaged<MacOSRecognizerHost>.fromOpaque(context).takeUnretainedValue()
  nonisolated(unsafe) let replayHandle = handle
  MainActor.assumeIsolated {
    let replay = MacOSReplayOperation(replayHandle)
    host.enqueueReplay { replay.finish(deliver: true) }
  }
  return 1
}

private func releaseMacOSRecognizerHost(_ context: UnsafeMutableRawPointer?) {
  if let context { Unmanaged<MacOSRecognizerHost>.fromOpaque(context).release() }
}

private func releaseMacOSMatchLease(_ lease: UnsafeMutableRawPointer?) {
  if let lease { Unmanaged<MatchLease>.fromOpaque(lease).release() }
}
