import CoreGraphics
import PointerGestureRecognition
import XCTest

@testable import PointerGestureRecognitionMacOS

@MainActor
final class GestureEventTapOrderedContinuationBarrierTests: XCTestCase {
  func testNewPressCannotPassAheadOfAnOwnedReleaseAwaitingDelivery() throws {
    let fifo = BarrierReplayQueue()
    let tap = GestureEventTap(capturedButtons: [.secondary]) { fifo.posted.append($0) }
    installDragContinuation(on: tap, queue: fifo)
    defer { tap.stop() }

    let source = try XCTUnwrap(CGEventSource(stateID: .privateState))
    let physical: [(CGEventType, CGFloat)] = [
      (.rightMouseDown, 200), (.rightMouseDragged, 120), (.rightMouseUp, 100),
      (.rightMouseDown, 300), (.rightMouseDragged, 320), (.rightMouseUp, 340),
    ]
    let inputs = try physical.map { try makeBarrierInput($0.0, x: $0.1, source: source) }
    for event in inputs {
      XCTAssertNil(tap.handleTapEvent(type: event.type, event: event))
    }
    XCTAssertTrue(fifo.posted.isEmpty)

    fifo.drain()

    XCTAssertEqual(fifo.posted.map(\.type), physical.map { $0.0 })
    XCTAssertEqual(fifo.posted.map { $0.location.x }, physical.map { $0.1 })
    XCTAssertTrue(fifo.posted.allSatisfy(ReplayedEventMarker.isPresent(on:)))
    XCTAssertTrue(fifo.pending.isEmpty)

    let ordinary = try makeBarrierInput(.rightMouseDown, x: 400, source: source)
    XCTAssertTrue(
      tap.handleTapEvent(type: ordinary.type, event: ordinary)?.takeUnretainedValue()
        === ordinary)
    XCTAssertTrue(fifo.pending.isEmpty)
  }

  func testTerminalReplayKeepsItsOriginalRecipientThroughQueueDelivery() throws {
    let fifo = BarrierReplayQueue()
    fifo.windowNumbers = [200: 17, 100: 92]
    let tap = GestureEventTap(
      capturedButtons: [.secondary],
      windowNumberAtPoint: { point in fifo.windowNumbers[point.x] },
      postReplayedEvent: { fifo.posted.append($0) })
    tap.installHandler { [weak tap] input in
      guard case .buttonUp(.secondary) = input.kind else { return .consume }
      let request = GestureReplayRequest.drag(
        button: .secondary, points: [.init(x: 200, y: 30), .init(x: 160, y: 30), input.location])
      let accepted = tap?.enqueueReplayFollowingThrough(
        request, inOrder: { fifo.pending.append($0) })
      XCTAssertEqual(accepted, true)
      return .passThrough
    }
    defer { tap.stop() }

    let source = try XCTUnwrap(CGEventSource(stateID: .privateState))
    let physical: [(CGEventType, CGFloat)] = [
      (.rightMouseDown, 200), (.rightMouseDragged, 160), (.rightMouseUp, 100),
    ]
    for recipientChanges in [true, false] {
      let inputs = try physical.map { try makeBarrierInput($0.0, x: $0.1, source: source) }
      for event in inputs {
        XCTAssertNil(tap.handleTapEvent(type: event.type, event: event))
      }
      XCTAssertTrue(fifo.posted.isEmpty)

      // The first receiver changes after acceptance. The later press starts on the new
      // window and still replays its complete drag even though its Up is over another window.
      if recipientChanges { fifo.windowNumbers[200] = 18 }
      fifo.drain()
      let replayTypes: [CGEventType] = [
        .rightMouseDown, .rightMouseDragged, .rightMouseDragged, .rightMouseUp,
      ]
      XCTAssertEqual(
        fifo.posted.map(\.type), recipientChanges ? [] : replayTypes)
      XCTAssertEqual(
        fifo.posted.map { $0.location.x }, recipientChanges ? [] : [200, 160, 100, 100])
      XCTAssertTrue(fifo.posted.allSatisfy(ReplayedEventMarker.isPresent(on:)))
    }
  }

  func testSuppressedDragStartKeepsTheSuccessorIndependent() throws {
    for successorWindowChanges in [false, true] {
      let fifo = BarrierReplayQueue()
      fifo.windowNumbers = [200: 17, 300: 24, 340: 83]
      let tap = GestureEventTap(
        capturedButtons: [.secondary],
        windowNumberAtPoint: { point in fifo.windowNumbers[point.x] },
        postReplayedEvent: { fifo.posted.append($0) })
      installDragContinuation(on: tap, queue: fifo)
      defer { tap.stop() }

      let source = try XCTUnwrap(CGEventSource(stateID: .privateState))
      let predecessor: [(CGEventType, CGFloat)] = [
        (.rightMouseDown, 200), (.rightMouseDragged, 120), (.rightMouseDragged, 110),
        (.rightMouseUp, 100),
      ]
      let successor: [(CGEventType, CGFloat)] = [
        (.rightMouseDown, 300), (.rightMouseDragged, 320), (.rightMouseUp, 340),
      ]
      let inputs = try (predecessor + successor).map {
        try makeBarrierInput($0.0, x: $0.1, source: source)
      }
      for event in inputs {
        XCTAssertNil(tap.handleTapEvent(type: event.type, event: event))
      }
      XCTAssertTrue(fifo.posted.isEmpty)

      fifo.windowNumbers[200] = 18
      if successorWindowChanges { fifo.windowNumbers[300] = 25 }
      fifo.drain()
      let expected = successorWindowChanges ? [] : successor
      XCTAssertEqual(fifo.posted.map(\.type), expected.map { $0.0 })
      XCTAssertEqual(fifo.posted.map { $0.location.x }, expected.map { $0.1 })
      XCTAssertTrue(fifo.posted.allSatisfy(ReplayedEventMarker.isPresent(on:)))

      let ordinary = try makeBarrierInput(.rightMouseDown, x: 400, source: source)
      XCTAssertTrue(
        tap.handleTapEvent(type: ordinary.type, event: ordinary)?.takeUnretainedValue()
          === ordinary)
      XCTAssertTrue(fifo.pending.isEmpty)
    }
  }

  func testStoppingDuringRecipientLookupPreservesOnlyAnAcceptedPair() throws {
    for acceptedRelease in [false, true] {
      let fifo = BarrierReplayQueue()
      let tap = GestureEventTap(
        capturedButtons: [.secondary],
        windowNumberAtPoint: { _ in
          fifo.onWindowLookup?()
          return 17
        },
        postReplayedEvent: { fifo.posted.append($0) })
      installDragContinuation(on: tap, queue: fifo)
      defer { tap.stop() }

      let source = try XCTUnwrap(CGEventSource(stateID: .privateState))
      let down = try makeBarrierInput(.rightMouseDown, x: 200, source: source)
      let movement = try makeBarrierInput(.rightMouseDragged, x: 120, source: source)
      XCTAssertNil(tap.handleTapEvent(type: down.type, event: down))
      XCTAssertNil(tap.handleTapEvent(type: movement.type, event: movement))
      if acceptedRelease {
        let up = try makeBarrierInput(.rightMouseUp, x: 100, source: source)
        XCTAssertNil(tap.handleTapEvent(type: up.type, event: up))
      }

      fifo.onWindowLookup = { [weak tap] in tap?.stop() }
      fifo.drain()

      XCTAssertEqual(
        fifo.posted.map(\.type),
        acceptedRelease ? [.rightMouseDown, .rightMouseDragged, .rightMouseUp] : [])
    }
  }

  private func installDragContinuation(on tap: GestureEventTap, queue fifo: BarrierReplayQueue) {
    tap.installHandler { [weak tap] input in
      switch input.kind {
      case .buttonDown(.secondary) where input.location.x == 200:
        return .consume
      case .buttonMoved(.secondary) where input.location.x == 120:
        let request = GestureReplayRequest.dragStart(
          button: .secondary, points: [.init(x: 200, y: 30), input.location])
        let accepted = tap?.enqueueReplayFollowingThrough(
          request, inOrder: { fifo.pending.append($0) })
        XCTAssertEqual(accepted, true)
        return .consume
      default:
        return .passThrough
      }
    }
  }
}

@MainActor
private final class BarrierReplayQueue {
  var windowNumbers: [CGFloat: Int] = [:]
  var onWindowLookup: (@MainActor () -> Void)?
  var pending: [@MainActor @Sendable () -> Void] = []
  var posted: [CGEvent] = []

  func drain() {
    let accepted = pending
    pending.removeAll()
    for delivery in accepted { delivery() }
    XCTAssertTrue(pending.isEmpty)
  }
}

private func makeBarrierInput(_ type: CGEventType, x: CGFloat, source: CGEventSource) throws
  -> CGEvent
{
  try XCTUnwrap(
    CGEvent(
      mouseEventSource: source, mouseType: type, mouseCursorPosition: CGPoint(x: x, y: 30),
      mouseButton: .right))
}
