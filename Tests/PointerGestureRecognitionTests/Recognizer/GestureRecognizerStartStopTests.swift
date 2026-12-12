import PointerGestureRecognition
import XCTest

@MainActor
final class GestureRecognizerStartStopTests: XCTestCase {
  func testStopDoesNothingBeforeStart() {
    let eventSource = GestureEventSourceDouble(startResult: true)

    let recognizer = GestureRecognizer<UUID>(
      eventSource: eventSource,
      configuration: makeGestureRecognizerTestConfiguration()
    )

    recognizer.stop()

    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertEqual(eventSource.startCount, 0)
    XCTAssertEqual(eventSource.stopCount, 0)
  }

  func testStopTransitionsReadyRecognizerToIdleAndStopsEventSource() {
    let eventSource = GestureEventSourceDouble(startResult: true)

    let configuration: GestureRecognizerConfiguration<UUID> =
      makeGestureRecognizerTestConfiguration()

    let recognizer = GestureRecognizer<UUID>(
      eventSource: eventSource,
      configuration: configuration
    )

    recognizer.start()
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .ready)
    XCTAssertEqual(eventSource.startCount, 1)

    recognizer.stop()
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertEqual(eventSource.stopCount, 1)
    XCTAssertEqual(
      eventSource.send(.buttonDown(.secondary), at: .zero),
      .passThrough
    )

    recognizer.stop()

    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertEqual(eventSource.startCount, 1)
    XCTAssertEqual(eventSource.stopCount, 1)
  }

  func testStopReleasesActiveButtonDrag() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 100
      )
    )
    recognizer.isRecordingModeEnabled = true

    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 10))

    recognizer.stop()

    XCTAssertEqual(probe.requests, [.release(button: .secondary, at: .init(x: 40, y: 10))])
    XCTAssertEqual(probe.stopCountWhenReplayWasRequested, 1)
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertEqual(eventSource.stopCount, 1)
  }

  func testStopReplaysMovedPendingButtonInputBelowStartDistanceAsClick() {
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

    recognizer.stop()

    XCTAssertEqual(
      probe.requests,
      [.click(button: .secondary, at: .init(x: 10, y: 10))]
    )
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertEqual(eventSource.stopCount, 1)
  }

  func testUnmatchedDragReplaysOnceAcrossCancellationAndStop() {
    enum Interruption {
      case cancel, stop
    }
    for interruption in [Interruption.cancel, .stop] {
      let probe = GestureReplayProbe()
      let eventSource = probe.eventSource
      let recognizer = probe.makeRecognizer(
        pattern: [.right],
        tuning: .testing(
          minimumGestureStartAxisDistance: 0,
          minimumDirectionChangeAxisDistance: 0
        )
      )

      let start = GesturePoint(x: 10, y: 10)
      let end = GesturePoint(x: 10, y: 60)
      recognizer.start()
      eventSource.send(.buttonDown(.secondary), at: start)
      XCTAssertEqual(eventSource.send(.buttonMoved(.secondary), at: end), .consume)
      XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
      XCTAssertFalse(recognizer.snapshot.trace.isVisible)
      XCTAssertTrue(recognizer.snapshot.trace.directions.isEmpty)

      switch interruption {
      case .cancel:
        XCTAssertEqual(eventSource.send(makeCancelGestureInputEvent()), .passThrough)
        XCTAssertEqual(eventSource.send(.buttonUp(.secondary), at: end), .passThrough)
        XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
        XCTAssertTrue(recognizer.snapshot.trace.rawPoints.isEmpty)
      case .stop:
        recognizer.stop()
        XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
        XCTAssertEqual(eventSource.stopCount, 1)
      }

      XCTAssertEqual(
        probe.requests, [.dragStart(button: .secondary, points: [start, end])],
        "\(interruption)"
      )
      XCTAssertFalse(recognizer.snapshot.trace.isVisible)
    }
  }

  func testStopHidesImmediatelyAfterVisibleExactMatchTrace() async {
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

    recognizer.stop()
    try? await Task.sleep(nanoseconds: 30_000_000)

    XCTAssertEqual(traceVisibility, [false, true, false])
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)
  }

  func testStopClearsLastFailure() {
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

    recognizer.stop()

    XCTAssertNil(recognizer.snapshot.status.lastFailure)
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .idle)
  }

  func testStartIsIdempotentUntilStoppedAndCanRestart() {
    let eventSource = GestureEventSourceDouble(startResult: true)

    let recognizer = GestureRecognizer<UUID>(
      eventSource: eventSource,
      configuration: makeGestureRecognizerTestConfiguration()
    )

    recognizer.start()
    recognizer.start()
    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .ready)
    XCTAssertEqual(eventSource.startCount, 1)

    recognizer.stop()
    recognizer.start()

    XCTAssertEqual(recognizer.snapshot.status.lifecycle, .ready)
    XCTAssertEqual(eventSource.startCount, 2)
    XCTAssertEqual(eventSource.stopCount, 1)
  }
}
