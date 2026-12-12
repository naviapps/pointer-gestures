import PointerGestureRecognition
import XCTest

@MainActor
final class GestureRecognizerDeinitTests: XCTestCase {
  func testDeinitReleasesActiveButtonDrag() {
    let probe = GestureReplayProbe()

    _ = probe.makeActiveRecognizer()

    XCTAssertEqual(probe.requests, [.release(button: .secondary, at: .init(x: 40, y: 10))])
    XCTAssertEqual(probe.stopCountWhenReplayWasRequested, 1)
    XCTAssertEqual(probe.eventSource.stopCount, 1)
  }

  func testDeinitReplaysMovedPendingButtonInputBelowStartDistanceAsClick() {
    let probe = GestureReplayProbe()

    do {
      let recognizer = probe.makeRecognizer(
        tuning: .testing(
          minimumGestureStartAxisDistance: 10,
          minimumDirectionChangeAxisDistance: 25
        )
      )
      recognizer.start()
      probe.eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
      probe.eventSource.send(.buttonMoved(.secondary), at: .init(x: 19, y: 10))
      XCTAssertFalse(recognizer.snapshot.status.isCapturingGesture)
    }

    XCTAssertEqual(probe.requests, [.click(button: .secondary, at: .init(x: 10, y: 10))])
    XCTAssertEqual(probe.stopCountWhenReplayWasRequested, 1)
    XCTAssertEqual(probe.eventSource.stopCount, 1)
  }

  func testDeinitFromAnotherActorReleasesActiveButtonDrag() async {
    let probe = GestureReplayProbe()

    await Task.detached { @Sendable [probe] in
      let recognizer = await probe.makeActiveRecognizer()
      _ = recognizer
    }.value

    await assertEventually {
      probe.requests == [.release(button: .secondary, at: .init(x: 40, y: 10))]
    }
    XCTAssertEqual(probe.stopCountWhenReplayWasRequested, 1)
    XCTAssertEqual(probe.eventSource.stopCount, 1)
  }
}

extension GestureReplayProbe {
  fileprivate func makeActiveRecognizer() -> GestureRecognizer<UUID> {
    let recognizer = makeRecognizer(
      tuning: .testing(
        minimumGestureStartAxisDistance: 0,
        minimumDirectionChangeAxisDistance: 100
      )
    )
    recognizer.isRecordingModeEnabled = true
    recognizer.start()
    eventSource.send(.buttonDown(.secondary), at: .init(x: 10, y: 10))
    eventSource.send(.buttonMoved(.secondary), at: .init(x: 40, y: 10))
    XCTAssertTrue(recognizer.snapshot.status.isCapturingGesture)
    return recognizer
  }
}
