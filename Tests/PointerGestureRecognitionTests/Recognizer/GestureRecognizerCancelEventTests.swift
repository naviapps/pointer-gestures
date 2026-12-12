import PointerGestureRecognition
import XCTest

@MainActor
final class GestureRecognizerCancelEventTests: XCTestCase {
  func testCancelEventReplaysPendingButtonInput() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer()

    recognizer.start()

    XCTAssertEqual(
      eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10)),
      .consume
    )
    XCTAssertEqual(eventSource.send(makeCancelGestureInputEvent()), .consume)
    XCTAssertEqual(
      eventSource.send(.buttonUp(.secondary), at: .init(x: 10, y: 10)),
      .passThrough
    )

    XCTAssertEqual(probe.requests, [.click(button: .secondary, at: .init(x: 10, y: 10))])
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)
  }

  func testCancelEventCancelsActiveSessionAndRequestsReleaseReplay() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      areModifiersSatisfied: { modifiers, _ in
        modifiers.contains(.command)
      },
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 100
      )
    )
    recognizer.isRecordingModeEnabled = true

    recognizer.start()

    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10), modifiers: [.command])
    eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 10), modifiers: [.command])
    XCTAssertTrue(recognizer.snapshot.status.isCapturingGesture)

    let result = eventSource.send(makeCancelGestureInputEvent())
    XCTAssertEqual(result, .consume)
    XCTAssertEqual(probe.requests, [.release(button: .secondary, at: .init(x: 40, y: 10))])
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)
    XCTAssertTrue(recognizer.snapshot.trace.rawPoints.isEmpty)
  }

  func testCancelEventPassesThroughWhenNoButtonInputExists() {
    let eventSource = GestureEventSourceDouble(startResult: true)

    let configuration: GestureRecognizerConfiguration<UUID> =
      makeGestureRecognizerTestConfiguration()

    let recognizer = GestureRecognizer<UUID>(
      eventSource: eventSource,
      configuration: configuration
    )

    recognizer.start()

    let result = eventSource.send(makeCancelGestureInputEvent())
    XCTAssertEqual(result, .passThrough)
  }
}
