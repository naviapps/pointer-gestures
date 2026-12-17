import CoreGraphics
import PointerGestureRecognition
import XCTest

@testable import PointerGestureRecognitionMacOS

@MainActor
final class GestureEventTapEventMappingTests: XCTestCase {
  func testForwardsNativeInputToSwiftHandler() throws {
    let tap = GestureEventTap(capturedButtons: [.secondary]) { _ in }
    var inputs: [GestureInputEvent] = []
    tap.installHandler { input in
      inputs.append(input)
      return .consume
    }
    let event = try XCTUnwrap(
      CGEvent(
        mouseEventSource: nil, mouseType: .rightMouseDown,
        mouseCursorPosition: CGPoint(x: 12, y: 34), mouseButton: .right))
    event.flags = [.maskCommand, .maskShift]

    XCTAssertNil(tap.handleTapEvent(type: .rightMouseDown, event: event))
    XCTAssertEqual(
      inputs,
      [
        GestureInputEvent(
          kind: .buttonDown(.secondary), location: GesturePoint(x: 12, y: 34),
          modifiers: [.command, .shift])
      ])
  }
}
