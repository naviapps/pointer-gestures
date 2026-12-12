import PointerGestureRecognition
import XCTest

@MainActor
final class GestureRecognizerCancellationTests: XCTestCase {
  func testCancelActiveGestureDoesNothingBeforeStart() {
    let probe = GestureReplayProbe()
    let recognizer = probe.makeRecognizer()

    recognizer.cancelActiveGesture()

    XCTAssertTrue(probe.requests.isEmpty)
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertEqual(probe.eventSource.startCount, 0)
    XCTAssertEqual(probe.eventSource.stopCount, 0)
  }

  func testCancelActiveGestureRequestsButtonReleaseForActiveSession() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      pattern: [.right],
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 0
      )
    )

    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 10))
    XCTAssertTrue(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertTrue(recognizer.snapshot.trace.isVisible)

    recognizer.cancelActiveGesture()

    XCTAssertEqual(probe.requests, [.release(button: .secondary, at: .init(x: 40, y: 10))])
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)
    XCTAssertTrue(recognizer.snapshot.trace.rawPoints.isEmpty)
  }

  func testCancelActiveGestureReplaysMovedPendingButtonInputBelowStartDistanceAsClick() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      tuning: .testing(
        minimumGestureStartAxisDistance: 10,
        minimumDirectionChangeAxisDistance: 25
      )
    )

    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    eventSource.send(.buttonMoved(.secondary), at: .init(x: 19, y: 10))

    recognizer.cancelActiveGesture()

    XCTAssertEqual(
      eventSource.send(.buttonUp(.secondary), at: .init(x: 20, y: 10)),
      .passThrough
    )
    XCTAssertEqual(
      probe.requests,
      [.click(button: .secondary, at: .init(x: 10, y: 10))]
    )
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
  }

  func testCancelActiveGestureHidesImmediatelyAfterVisibleExactMatchTrace() async {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    var traceVisibility: [Bool] = []
    let recognizer = probe.makeRecognizer(
      pattern: [.right],
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 0
      )
    )
    let observation = recognizer.observeTrace { trace in
      traceVisibility.append(trace.isVisible)
    }
    defer { observation.cancel() }

    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 10))

    recognizer.cancelActiveGesture()
    try? await Task.sleep(nanoseconds: 30_000_000)

    XCTAssertEqual(traceVisibility, [false, true, false])
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)
  }

  func testCancelActiveGesturePreservesLastFailureWhenNoGestureIsActive() {
    let eventSource = GestureEventSourceDouble(startResult: true)

    let configuration: GestureRecognizerConfiguration<UUID> =
      makeGestureRecognizerTestConfiguration(
        areModifiersSatisfied: { _, _ in false }
      )

    let recognizer = GestureRecognizer<UUID>(
      eventSource: eventSource,
      configuration: configuration
    )

    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    XCTAssertEqual(recognizer.snapshot.status.lastFailure, .modifiersNotSatisfied)

    recognizer.cancelActiveGesture()

    XCTAssertEqual(recognizer.snapshot.status.lastFailure, .modifiersNotSatisfied)
  }

  func testCancelActiveGesturePreservesStartFailureWhenNoGestureIsActive() {
    let eventSource = GestureEventSourceDouble(startResult: false)

    let configuration: GestureRecognizerConfiguration<UUID> =
      makeGestureRecognizerTestConfiguration(
        tuning: .testing(eventSourceStartRetryDelays: [])
      )

    let recognizer = GestureRecognizer<UUID>(
      eventSource: eventSource,
      configuration: configuration
    )

    recognizer.start()
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .failed)
    XCTAssertEqual(recognizer.snapshot.status.lastFailure, .eventSourceStartFailed)

    recognizer.cancelActiveGesture()

    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .failed)
    XCTAssertEqual(recognizer.snapshot.status.lastFailure, .eventSourceStartFailed)
  }
}
