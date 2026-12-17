import CPointerGestureRecognition

/// Owns native macOS pointer capture, gesture recognition and input recovery.
/// Observers and host policy callbacks run on the main actor.
@MainActor
public final class MacOSGestureRecognizer<Match: Sendable>: GestureRecognizerObserving {
  private let handle: OpaquePointer
  private let projection = MacOSRecognizerProjection()
  private let button: PointerButton
  private let passesThroughEmptyMatcher: Bool

  /// Creates a stopped recognizer. Call `start()` after the host permits capture.
  ///
  /// `makeMatchHandler` may capture host resources scoped to each selected press. When omitted,
  /// the configuration's match callback receives commands. Native replay bypasses the
  /// configuration's request callback and gives `enqueueReplay` owned operations. The queue must
  /// accept each operation synchronously, deliver it later exactly once in FIFO order on the main
  /// actor, and keep it alive through recognizer shutdown and cancellation of unrelated host work.
  public init(
    configuration: GestureRecognizerConfiguration<Match>,
    makeMatchHandler: (@MainActor @Sendable () -> (@MainActor @Sendable (Match) -> Void))? = nil,
    enqueueReplay:
      @escaping @MainActor @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void
  ) {
    RecognitionABI.requireSupported()
    button = configuration.recognitionButton
    passesThroughEmptyMatcher = configuration.passesThroughEmptyMatcher
    let host = MacOSRecognizerHost(
      configuration: configuration, makeMatchHandler: makeMatchHandler, enqueueReplay: enqueueReplay
    )
    let context = Unmanaged.passRetained(host)
    let config = Self.nativeConfig(configuration.tuning, button, passesThroughEmptyMatcher)
    let created = configuration.tuning.eventSourceStartRetryDelays.withUnsafeBufferPointer {
      pointer_gesture_recognition_macos_recognizer_create(
        config, $0.baseAddress, $0.count, MacOSRecognizerHost.callbacks, context.toOpaque())
    }
    guard let created else {
      context.release()
      preconditionFailure("Unable to create a native macOS gesture recognizer")
    }
    handle = created
    projection.handle = created
    host.projection = projection
  }

  isolated deinit {
    projection.handle = nil
    pointer_gesture_recognition_macos_recognizer_destroy(handle)
  }

  /// Current state, including any in-progress trace publication.
  public var snapshot: GestureRecognizerState { projection.state }

  /// Recording mode for future presses. A retained press keeps its current mode.
  public var isRecordingModeEnabled: Bool {
    get { snapshot.status.isRecordingModeEnabled }
    set { command(.recording, value: newValue ? 1 : 0) }
  }

  /// Starts capture or retries a failed start, using the configured retry schedule.
  public func start() { command(.start) }

  /// Stops capture and delivers any required recovery to the host queue.
  public func stop() { command(.stop) }

  /// Retries an outstanding startup request immediately.
  public func retryStartNow() { command(.retryNow) }

  /// Cancels the retained press and recovers any consumed pointer input.
  public func cancelActiveGesture() { command(.cancel) }

  /// Applies changed tuning and restarts current input deadlines and pending retry scheduling.
  @discardableResult
  public func updateTuning(_ tuning: GestureRecognizerTuning) -> Bool {
    let config = Self.nativeConfig(tuning, button, passesThroughEmptyMatcher)
    return tuning.eventSourceStartRetryDelays.withUnsafeBufferPointer {
      pointer_gesture_recognition_macos_recognizer_tune(handle, config, $0.baseAddress, $0.count)
        == 1
    }
  }

  /// Observes an initial snapshot and coalesced later state updates.
  @discardableResult
  public func observe(_ handler: @escaping @MainActor @Sendable (GestureRecognizerState) -> Void)
    -> GestureObservationToken
  {
    projection.observations.observeSnapshot(currentState: snapshot, handler: handler)
  }

  /// Observes distinct trace states in native delivery order.
  @discardableResult
  public func observeTrace(
    _ handler: @escaping @MainActor @Sendable (GestureRecognizerState.Trace) -> Void
  ) -> GestureObservationToken {
    projection.observations.observeTrace(currentTrace: snapshot.trace, handler: handler)
  }

  private enum Command: UInt32 {
    case start = 1
    case stop, retryNow, cancel, recording
  }

  private func command(_ command: Command, value: UInt32 = 0) {
    _ = pointer_gesture_recognition_macos_recognizer_command(handle, command.rawValue, value)
  }

  private static func nativeConfig(
    _ tuning: GestureRecognizerTuning, _ button: PointerButton, _ passEmpty: Bool
  ) -> PointerGestureRecognitionConfig {
    .init(
      start_distance: tuning.minimumGestureStartAxisDistance,
      change_distance: tuning.minimumDirectionChangeAxisDistance,
      total_ns: tuning.maximumGestureSessionDuration.map(
        GestureRecognizerTiming.taskSleepNanoseconds) ?? 0,
      idle_ns: tuning.maximumGestureIdleDuration.map(GestureRecognizerTiming.taskSleepNanoseconds)
        ?? 0,
      maximum_points: tuning.maximumRawPointCount, button: button.coreCode,
      pass_empty: passEmpty ? 1 : 0,
      maximum_directions: tuning.maximumDirectionCount)
  }
}
