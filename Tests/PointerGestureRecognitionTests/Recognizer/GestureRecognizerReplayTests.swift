import PointerGestureRecognition
import XCTest

@MainActor
final class GestureRecognizerReplayTests: XCTestCase {
  func testUnmatchedGestureReplaysDragStartAndPassesThroughLaterInput() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 0,
        maximumRawPointCount: 3
      )
    )

    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 0, y: 0))
    XCTAssertEqual(
      eventSource.send(.buttonMoved(.secondary), at: .init(x: 20, y: 0)),
      .consume
    )
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)

    for point in [
      GesturePoint(x: 40, y: 0),
      GesturePoint(x: 60, y: 0),
      GesturePoint(x: 80, y: 0),
    ] {
      XCTAssertEqual(
        eventSource.send(.buttonMoved(.secondary), at: point),
        .passThrough
      )
    }
    XCTAssertEqual(
      eventSource.send(.buttonUp(.secondary), at: .init(x: 100, y: 0)),
      .passThrough
    )

    XCTAssertEqual(
      probe.requests,
      [
        .dragStart(
          button: .secondary,
          points: [.init(x: 0, y: 0), .init(x: 20, y: 0)]
        )
      ]
    )
  }

  func testUnmatchedPrimaryButtonGestureRequestsPrimaryButtonDragStartReplay() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      button: .primary,
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 0
      )
    )

    recognizer.start()

    eventSource.send(.buttonDown(.primary), at: .init(x: 10, y: 10))
    XCTAssertEqual(
      eventSource.send(.buttonMoved(.primary), at: .init(x: 100, y: 10)),
      .consume
    )
    XCTAssertEqual(
      eventSource.send(.buttonUp(.primary), at: .init(x: 120, y: 10)),
      .passThrough
    )

    XCTAssertEqual(
      probe.requests,
      [
        .dragStart(
          button: .primary,
          points: [.init(x: 10, y: 10), .init(x: 100, y: 10)]
        )
      ]
    )
  }

  func testIncompletePatternRequestsButtonDragReplay() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      pattern: [.right, .down],
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 0
      )
    )

    recognizer.start()

    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    XCTAssertEqual(eventSource.send(.buttonMoved(.secondary), at: .init(x: 100, y: 10)), .consume)
    XCTAssertEqual(eventSource.send(.buttonUp(.secondary), at: .init(x: 120, y: 10)), .consume)

    XCTAssertEqual(
      probe.requests,
      [
        .drag(
          button: .secondary,
          points: [.init(x: 10, y: 10), .init(x: 100, y: 10), .init(x: 120, y: 10)]
        )
      ]
    )
  }

  func testEqualAxisDragStaysPendingUntilButtonDragReplay() {
    let probe = GestureReplayProbe()
    let eventSource = probe.eventSource
    let recognizer = probe.makeRecognizer(
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 0
      )
    )

    recognizer.start()

    eventSource.send(.buttonDown(.secondary), at: .zero)
    XCTAssertEqual(
      eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 40)),
      .consume
    )
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertEqual(recognizer.snapshot.trace.directions, [])

    XCTAssertEqual(
      eventSource.send(.buttonUp(.secondary), at: .init(x: 40, y: 40)),
      .consume
    )

    XCTAssertEqual(
      probe.requests,
      [.drag(button: .secondary, points: [.zero, .init(x: 40, y: 40)])]
    )
  }

  func testDominantDragAfterEqualAxisDragRequestsButtonReleaseReplay() {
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

    eventSource.send(.buttonDown(.secondary), at: .zero)
    XCTAssertEqual(
      eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 40)),
      .consume
    )
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)

    XCTAssertEqual(
      eventSource.send(.buttonMoved(.secondary), at: .init(x: 80, y: 40)),
      .consume
    )
    XCTAssertEqual(recognizer.snapshot.trace.directions, [.right])

    XCTAssertEqual(
      eventSource.send(.buttonUp(.secondary), at: .init(x: 100, y: 40)),
      .consume
    )
    XCTAssertEqual(probe.requests, [.release(button: .secondary, at: .init(x: 100, y: 40))])
  }

  func testExtremeFiniteEndpointsAndMeasurementReachTypedSnapshots() throws {
    let eventSource = GestureEventSourceDouble(startResult: true)
    let recognizer = GestureRecognizer<Int>(
      eventSource: eventSource,
      configuration: makeGestureRecognizerTestConfiguration(
        makeMatcher: { _ in
          var matcher = GesturePatternMatcher<Int>()
          matcher.register(pattern: [.right], match: 42)
          return matcher
        },
        tuning: .testing(maximumGestureSessionDuration: nil)))
    recognizer.start()

    let maximum = Double.greatestFiniteMagnitude
    let start = GesturePoint(x: -maximum, y: -maximum)
    let end = GesturePoint(x: maximum, y: maximum / 2)
    eventSource.send(.buttonDown(.secondary), at: start)
    eventSource.send(.buttonMoved(.secondary), at: end)
    let active = recognizer.snapshot.trace
    eventSource.send(.buttonUp(.secondary), at: end)
    let report = recognizer.snapshot.lastSessionReport
    recognizer.stop()

    XCTAssertEqual(active.directionEndpoints, [start, end])
    XCTAssertEqual(try XCTUnwrap(report).maximumAxisDistance, maximum)
  }

  func testInvalidGestureRequestsDragStartReplayBeforeFurtherInput() {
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
    XCTAssertEqual(eventSource.send(.buttonMoved(.secondary), at: .init(x: 10, y: 60)), .consume)
    let replay = GestureReplayRequest.dragStart(
      button: .secondary,
      points: [.init(x: 10, y: 10), .init(x: 10, y: 60)]
    )
    XCTAssertEqual(probe.requests, [replay])

    XCTAssertEqual(
      eventSource.send(.buttonMoved(.secondary), at: .init(x: 10, y: 80)), .passThrough)
    XCTAssertEqual(eventSource.send(.buttonUp(.secondary), at: .init(x: 10, y: 100)), .passThrough)
    XCTAssertEqual(probe.requests, [replay])
    XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    XCTAssertFalse(recognizer.snapshot.trace.isVisible)
  }
}
