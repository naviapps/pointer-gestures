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
