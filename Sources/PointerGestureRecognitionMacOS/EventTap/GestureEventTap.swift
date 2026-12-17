import CPointerGestureRecognition
import CoreGraphics
import Foundation
import PointerGestureRecognition

/// Captures macOS Core Graphics events for pointer gesture recognition.
///
/// The tap translates configured pointer-button mouse events and initial Escape presses into
/// platform-neutral `GestureInputEvent` values synchronously on the main run loop.
/// Call `stop()` on the main actor to end capture before releasing the source.
@MainActor
public final class GestureEventTap: GestureEventSource {
  private let capture: OpaquePointer?
  private let callbacks: CaptureCallbacks

  /// Creates an event tap for the provided pointer buttons.
  ///
  /// Passing an empty set creates a tap configuration that captures no input.
  public convenience init(capturedButtons: Set<PointerButton> = [.secondary]) {
    self.init(capturedButtons: capturedButtons, windowNumberAtPoint: nil, postReplayedEvent: nil)
  }

  init(
    capturedButtons: Set<PointerButton>,
    windowNumberAtPoint: (@MainActor @Sendable (CGPoint) -> Int?)? = { _ in nil },
    postReplayedEvent: (@MainActor @Sendable (CGEvent) -> Void)?
  ) {
    let callbacks = CaptureCallbacks(
      windowNumberAtPoint: windowNumberAtPoint, postReplayedEvent: postReplayedEvent)
    self.callbacks = callbacks

    let context = Unmanaged.passRetained(callbacks)
    let buttons = capturedButtons.map(\.coreCode)
    let capture = buttons.withUnsafeBufferPointer { buttons in
      pointer_gesture_recognition_macos_capture_create(
        buttons.baseAddress, buttons.count, captureInput,
        windowNumberAtPoint == nil ? nil : captureRecipient,
        postReplayedEvent == nil ? nil : capturePost, releaseCaptureCallbacks, context.toOpaque())
    }
    if capture == nil { context.release() }
    self.capture = capture
  }

  isolated deinit {
    callbacks.handler = nil
    if let capture { pointer_gesture_recognition_macos_capture_destroy(capture) }
  }

  /// Starts the macOS event tap.
  ///
  /// A successful start replaces any previously active event tap and handler.
  /// Returns `false` when no pointer buttons are configured, or when Core Graphics cannot create or
  /// install the event tap, for example when the process is missing the required Accessibility
  /// permission.
  public func start(
    handler: @escaping @MainActor @Sendable (GestureInputEvent) -> GestureEventDisposition
  ) -> Bool {
    stop()
    guard let capture else { return false }
    callbacks.handler = handler
    guard pointer_gesture_recognition_macos_capture_start(capture) == 1 else {
      callbacks.handler = nil
      return false
    }
    return true
  }

  /// Disconnects the macOS event tap before delivering consumed-input recovery.
  ///
  /// The handler and native resources are released first. Capture metadata remains available to
  /// replay APIs only for the duration of `recoveringInput`.
  /// The closure runs exactly once, even when already stopped. A new capture started by the closure
  /// remains running after this method returns.
  public func stop(recoveringInput: @MainActor () -> Void) {
    callbacks.handler = nil
    guard let capture else {
      recoveringInput()
      return
    }
    withoutActuallyEscaping(recoveringInput) { recover in
      withUnsafePointer(to: recover) { context in
        pointer_gesture_recognition_macos_capture_stop(
          capture, recoverCapturedInput, UnsafeMutableRawPointer(mutating: context))
      }
    }
  }

  /// Replays the concrete Core Graphics events for a recognizer replay request.
  ///
  /// Click requests post down and up. Drags post down, movement and up; empty drags do nothing
  /// and single-point drags become clicks. Drag starts omit up. Releases post only up. A release
  /// for a live press that remained fully consumed ends capture without posting an up.
  /// Events are marked to bypass capture and preserve the captured press's click count.
  /// When the native recipient at the captured press location changes, a replay does not
  /// post a new down or its associated events.
  /// Down uses the original press's native modifier flags. Movement and up use the latest captured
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
    withoutActuallyEscaping(accept) { accept in
      offerReplay(request, ordered: false, offer: ReplayOffer(accept))
    }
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
    offerReplay(
      request, ordered: true,
      offer: ReplayOffer { deliver in
        enqueue(deliver)
        return true
      })
  }

  private func offerReplay(
    _ request: GestureReplayRequest, ordered: Bool, offer: ReplayOffer
  ) -> Bool {
    guard let capture else { return false }
    let button: PointerButton
    let points: [GesturePoint]
    let mode: ReplayMode
    switch request {
    case .click(let capturedButton, let point):
      (button, points, mode) = (capturedButton, [point], .complete)
    case .drag(let capturedButton, let path):
      (button, points, mode) = (capturedButton, path, .complete)
    case .dragStart(let capturedButton, let path):
      (button, points, mode) = (capturedButton, path, .open)
    case .release(let capturedButton, let point):
      (button, points, mode) = (capturedButton, [point], .release)
    }

    // The normal offer is synchronous. Ordered continuations transfer the offer to Rust.
    let context = ordered ? Unmanaged.passRetained(offer) : Unmanaged.passUnretained(offer)
    let nativePoints = points.map { PointerGestureRecognitionPoint(x: $0.x, y: $0.y) }
    return withExtendedLifetime(offer) {
      nativePoints.withUnsafeBufferPointer { buffer in
        pointer_gesture_recognition_macos_capture_replay(
          capture, button.coreCode, mode.rawValue, buffer.baseAddress, buffer.count,
          ordered ? 1 : 0, offerReplayOperation, ordered ? releaseReplayOffer : nil,
          context.toOpaque()) == 1
      }
    }
  }

  // Inject a handler and borrowed Core Graphics events through the native path in tests.
  func installHandler(
    _ handler: @escaping @MainActor @Sendable (GestureInputEvent) -> GestureEventDisposition
  ) {
    if let capture { pointer_gesture_recognition_macos_capture_reset_handler(capture) }
    callbacks.handler = handler
  }

  nonisolated func handleTapEvent(type: CGEventType, event: CGEvent) -> Unmanaged<CGEvent>? {
    guard Thread.isMainThread else { return Unmanaged.passUnretained(event) }
    nonisolated(unsafe) let eventPointer = Unmanaged.passUnretained(event).toOpaque()
    let consumed = withExtendedLifetime(event) {
      MainActor.assumeIsolated {
        guard let capture else { return false }
        return pointer_gesture_recognition_macos_capture_dispatch(
          capture, type.rawValue, eventPointer) == 1
      }
    }
    return consumed ? nil : Unmanaged.passUnretained(event)
  }
}

@MainActor
private final class CaptureCallbacks {
  var handler: (@MainActor @Sendable (GestureInputEvent) -> GestureEventDisposition)?
  let windowNumberAtPoint: (@MainActor @Sendable (CGPoint) -> Int?)?
  let postReplayedEvent: (@MainActor @Sendable (CGEvent) -> Void)?

  init(
    windowNumberAtPoint: (@MainActor @Sendable (CGPoint) -> Int?)?,
    postReplayedEvent: (@MainActor @Sendable (CGEvent) -> Void)?
  ) {
    self.windowNumberAtPoint = windowNumberAtPoint
    self.postReplayedEvent = postReplayedEvent
  }
}

private func captureInput(
  _ context: UnsafeMutableRawPointer?, _ kindCode: UInt32, _ buttonCode: UInt32,
  _ point: PointerGestureRecognitionPoint, _ modifiers: UInt32
) -> UInt32 {
  guard let context else { return 0 }
  let callbacks = Unmanaged<CaptureCallbacks>.fromOpaque(context).takeUnretainedValue()
  let button = PointerButton(coreCode: buttonCode)
  let kind: GestureInputEvent.Kind
  switch kindCode {
  case 1: kind = .buttonDown(button)
  case 2: kind = .buttonMoved(button)
  case 3: kind = .buttonUp(button)
  case 4: kind = .cancel
  default: return 0
  }

  let event = GestureInputEvent(
    kind: kind, location: GesturePoint(x: point.x, y: point.y),
    modifiers: GestureModifierFlags(rawValue: Int(modifiers)))
  return MainActor.assumeIsolated {
    callbacks.handler?(event) == .consume ? 1 : 0
  }
}

private func captureRecipient(
  _ context: UnsafeMutableRawPointer?, _ point: PointerGestureRecognitionPoint,
  _ recipient: UnsafeMutablePointer<Int64>?
) -> UInt32 {
  guard let context, let recipient else { return 0 }
  let callbacks = Unmanaged<CaptureCallbacks>.fromOpaque(context).takeUnretainedValue()
  let location = CGPoint(x: point.x, y: point.y)
  let windowNumber = MainActor.assumeIsolated { callbacks.windowNumberAtPoint?(location) }
  guard let windowNumber else { return 0 }
  recipient.pointee = Int64(windowNumber)
  return 1
}

private func capturePost(_ context: UnsafeMutableRawPointer?, _ event: UnsafeRawPointer?) {
  guard let context, let event else { return }
  let callbacks = Unmanaged<CaptureCallbacks>.fromOpaque(context).takeUnretainedValue()
  nonisolated(unsafe) let borrowedEvent = Unmanaged<CGEvent>.fromOpaque(event).takeUnretainedValue()
  MainActor.assumeIsolated { callbacks.postReplayedEvent?(borrowedEvent) }
}

private func releaseCaptureCallbacks(_ context: UnsafeMutableRawPointer?) {
  guard let context else { return }
  Unmanaged<CaptureCallbacks>.fromOpaque(context).release()
}

private func recoverCapturedInput(_ context: UnsafeMutableRawPointer?) {
  guard let context else { return }
  nonisolated(unsafe) let recovery = context.assumingMemoryBound(to: (@MainActor () -> Void).self)
  MainActor.assumeIsolated { recovery.pointee() }
}

private enum ReplayMode: UInt32 {
  case open = 1
  case complete = 2
  case release = 3
}

@MainActor
private final class ReplayOffer {
  let accept: (@escaping @MainActor @Sendable () -> Void) -> Bool

  init(_ accept: @escaping (@escaping @MainActor @Sendable () -> Void) -> Bool) {
    self.accept = accept
  }
}

private func offerReplayOperation(
  _ context: UnsafeMutableRawPointer?, _ handle: OpaquePointer?
) -> UInt32 {
  guard let handle else { return 0 }
  guard let context else {
    pointer_gesture_recognition_macos_replay_finish(handle, 0)
    return 0
  }
  let offer = Unmanaged<ReplayOffer>.fromOpaque(context).takeUnretainedValue()
  nonisolated(unsafe) let pointer = handle
  return MainActor.assumeIsolated {
    let operation = ReplayOperation(pointer)
    let accepted = offer.accept { operation.finish(deliver: true) }
    if !accepted { operation.finish(deliver: false) }
    return accepted ? 1 : 0
  }
}

private func releaseReplayOffer(_ context: UnsafeMutableRawPointer?) {
  guard let context else { return }
  Unmanaged<ReplayOffer>.fromOpaque(context).release()
}

@MainActor
private final class ReplayOperation {
  private var handle: OpaquePointer?

  init(_ handle: OpaquePointer) { self.handle = handle }

  isolated deinit { finish(deliver: false) }

  func finish(deliver: Bool) {
    guard let handle else { return }
    self.handle = nil
    pointer_gesture_recognition_macos_replay_finish(handle, deliver ? 1 : 0)
  }
}
