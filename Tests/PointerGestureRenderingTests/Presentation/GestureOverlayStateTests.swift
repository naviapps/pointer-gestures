import CoreGraphics
import XCTest

@testable import PointerGestureRendering

final class GestureOverlayStateTests: XCTestCase {
  func testTailOnlyPresentationRetainsTheCopiedGeometry() throws {
    let first = try XCTUnwrap(
      GestureOverlayTrace(directions: [.right], points: [.zero, CGPoint(x: 20, y: 0)]))
    let tail = CGPoint(x: 21, y: 0)
    let next = try XCTUnwrap(first.replacingTailPoint(with: tail))
    let state = GestureOverlayState(trace: first, nowNanoseconds: 0)
    let pending = state.update(next, nowNanoseconds: 1)
    XCTAssertFalse(pending.changed)
    let presented = try XCTUnwrap(
      state.tick(nowNanoseconds: try XCTUnwrap(pending.deadlineNanoseconds)).trace)

    func assertSharedStorage<T>(_ previous: [T], _ current: [T]) {
      previous.withUnsafeBufferPointer { previous in
        current.withUnsafeBufferPointer { current in
          XCTAssertEqual(previous.baseAddress, current.baseAddress)
        }
      }
    }
    assertSharedStorage(first.directions, presented.directions)
    assertSharedStorage(first.points, presented.points)
    XCTAssertNil(first.tailPoint)
    XCTAssertEqual(presented.tailPoint, tail)
  }

  func testFinalSnapshotOutlivesReducerAndPendingTrace() throws {
    let first = try XCTUnwrap(
      GestureOverlayTrace(directions: [.right], points: [.zero, CGPoint(x: 1, y: 0)]))
    let final = try XCTUnwrap(
      GestureOverlayTrace(directions: [.right], points: [.zero, CGPoint(x: 2, y: 0)]))
    let update: GestureOverlayUpdate
    do {
      let state = GestureOverlayState(
        timing: .init(minimumAnimationInterval: 0.01), trace: first, nowNanoseconds: 0)
      XCTAssertFalse(state.update(final, nowNanoseconds: 1).changed)
      update = state.update(nil, nowNanoseconds: 2)
      let configured = state.configure(
        timing: .init(minimumAnimationInterval: 0.02), nowNanoseconds: 3)
      let deadline = try XCTUnwrap(configured.deadlineNanoseconds)
      XCTAssertGreaterThan(deadline, try XCTUnwrap(update.deadlineNanoseconds))
      let hidden = state.tick(nowNanoseconds: deadline)
      XCTAssertTrue(hidden.changed)
      XCTAssertNil(hidden.trace)
      XCTAssertNil(hidden.deadlineNanoseconds)
    }
    XCTAssertEqual(update.trace, final)
    XCTAssertTrue(
      try XCTUnwrap(update.trace).intersects(viewport: CGRect(x: 1, y: -1, width: 2, height: 2)))
  }
}
