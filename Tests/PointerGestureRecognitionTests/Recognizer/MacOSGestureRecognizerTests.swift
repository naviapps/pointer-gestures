import CPointerGestureRecognition
import XCTest

@testable import PointerGestureRecognition

@MainActor
final class MacOSGestureRecognizerTests: XCTestCase {
  func testPressLeaseKeepsItsMatcherAndHostHandlerAcrossLaterSelections() {
    let fixture = MatchFixture()
    fixture.matcher.register(pattern: [.right], match: "first")
    weak let firstTarget = fixture.target
    let host = MacOSRecognizerHost(
      configuration: .init(
        makeMatcher: { context in
          XCTAssertEqual(context?.identifier, "example")
          return fixture.matcher
        },
        onReplayRequested: { _ in XCTFail("Native replay does not emit Swift requests") },
        onMatch: { _ in XCTFail("The press has its own handler") },
        recognitionContext: { _ in .init(identifier: "example") },
        areModifiersSatisfied: { flags, _ in flags == .option }),
      makeMatchHandler: {
        let selectedTarget = fixture.target
        return { value in fixture.matches.append("\(selectedTarget.name): \(value)") }
      },
      enqueueReplay: { _ in XCTFail("Selection does not enqueue replay") })
    let context = Unmanaged.passUnretained(host).toOpaque()
    let callbacks = MacOSRecognizerHost.callbacks
    let first = callbacks.select!(context, .init(), UInt32(GestureModifierFlags.option.rawValue), 0)
    XCTAssertNotNil(first.lease)
    XCTAssertNotNil(first.matcher)
    fixture.matcher.register(pattern: [.right], match: "second")
    fixture.target = PlacementTarget("second target")
    let second = callbacks.select!(
      context, .init(), UInt32(GestureModifierFlags.option.rawValue), 0)
    XCTAssertNotNil(second.lease)
    XCTAssertNotNil(second.matcher)

    let firstMatch = pointer_gesture_recognition_matcher_match(
      first.matcher, [GestureDirection.right.coreCode], 1)
    let secondMatch = pointer_gesture_recognition_matcher_match(
      second.matcher, [GestureDirection.right.coreCode], 1)
    XCTAssertEqual(firstMatch.present, 1)
    XCTAssertEqual(secondMatch.present, 1)
    XCTAssertNotNil(firstTarget)
    callbacks.matched!(context, firstMatch.value, first.lease)
    callbacks.matched!(context, secondMatch.value, second.lease)
    XCTAssertEqual(fixture.matches, ["first target: first", "second target: second"])
    callbacks.release_selection!(first.lease)
    XCTAssertNil(firstTarget)
    callbacks.release_selection!(second.lease)
    withExtendedLifetime(host) {}
  }

  func testNativeRecordingPublishesCurrentAndCoalescedStateWhileStopped() async {
    let recognizer = MacOSGestureRecognizer<Int>(
      configuration: .init(
        makeMatcher: { _ in .init() }, onReplayRequested: { _ in }, onMatch: { _ in }),
      enqueueReplay: { _ in XCTFail("A stopped recognizer has no retained input") })
    let updated = expectation(description: "Observed recording snapshot")
    var states: [GestureRecognizerState.Status] = []
    let token = recognizer.observeStatus { status in
      states.append(status)
      if status.isRecordingModeEnabled { updated.fulfill() }
    }
    XCTAssertEqual(states, [.init()])
    recognizer.isRecordingModeEnabled = true
    recognizer.isRecordingModeEnabled = true
    XCTAssertEqual(recognizer.snapshot.status, .init(isRecordingModeEnabled: true))
    await fulfillment(of: [updated], timeout: 5)
    XCTAssertEqual(states, [.init(), .init(isRecordingModeEnabled: true)])
    withExtendedLifetime(token) {}
  }
}

@MainActor
private final class MatchFixture {
  var matcher = GesturePatternMatcher<String>()
  var target = PlacementTarget("first target")
  var matches: [String] = []
}

@MainActor
private final class PlacementTarget {
  let name: String

  init(_ name: String) { self.name = name }
}
