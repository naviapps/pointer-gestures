import CPointerGestureRendering
import Foundation
import XCTest

@testable import PointerGestureRendering

final class GesturePathTests: XCTestCase {
  func testImportedCommandAndTraceLayout() {
    typealias Command = MemoryLayout<PointerGestureRenderingCommand>
    XCTAssertEqual(Command.stride, 56)
    XCTAssertEqual(Command.alignment, 8)
    XCTAssertEqual(Command.offset(of: \.point), 8)

    typealias Trace = MemoryLayout<PointerGestureRenderingTraceView>
    XCTAssertEqual(Trace.stride, 56)
    XCTAssertEqual(Trace.alignment, 8)
    XCTAssertEqual(Trace.offset(of: \.points), 16)
    XCTAssertEqual(Trace.offset(of: \.tail), 32)
    XCTAssertEqual(Trace.offset(of: \.tail_present), 48)
  }

  func testNativeResultWithoutGeometryReturnsTypedFailure() {
    XCTAssertEqual(
      GesturePath.decode(.init(code: 5, geometry: nil)), .failure(.invalidDirection))
    for status in [UInt32(0), 4, .max] {
      let result = GesturePath.decode(PointerGestureRenderingResult(code: status, geometry: nil))
      XCTAssertEqual(result, .failure(.invalidNativeResult))
    }
  }

  func testLivePlanRejectsInvalidTracesAndPlansSharpTurns() throws {
    XCTAssertEqual(GesturePath.planLiveTrace(directions: [], points: [.zero]), .failure(.empty))
    XCTAssertEqual(
      GesturePath.planLiveTrace(directions: [.right], points: [.zero]), .failure(.pointCount))
    let maximum = CGFloat.greatestFiniteMagnitude
    XCTAssertEqual(
      GesturePath.planLiveTrace(
        directions: [.right], points: [CGPoint(x: -maximum, y: 0), CGPoint(x: maximum, y: 0)]),
      .failure(.nonFinite))
    let plan = try GesturePath.planLiveTrace(
      directions: [.right, .down], points: [.zero, CGPoint(x: 80, y: 0), CGPoint(x: 80, y: 80)],
      cornerRadiusScale: 0
    ).get()
    XCTAssertEqual(
      plan.commands,
      [
        .move(to: .zero), .line(to: CGPoint(x: 80, y: 0)),
        .line(to: CGPoint(x: 80, y: 80)),
      ])
  }

  func testLivePlanCopiesTheOptionalTailAndNativeCoordinates() throws {
    let origin = CGPoint(x: 0, y: -CGFloat.greatestFiniteMagnitude)
    let tail = CGPoint(x: 50, y: 20)
    let path = try GesturePath.planLiveTrace(
      directions: [.right], points: [origin, origin], tailPoint: tail
    ).get()
    XCTAssertEqual(path.commands, [.move(to: origin), .line(to: .init(x: tail.x, y: origin.y))])
  }

  func testOwnedTracePathMatchesLocalRoundingAcrossTailReplacements() throws {
    let origin = CGPoint(x: 1e15, y: -1e15)
    let trace = try XCTUnwrap(
      GestureOverlayTrace(
        directions: [.right, .down],
        points: [
          CGPoint(x: origin.x + 5.25, y: origin.y + 10.125),
          CGPoint(x: origin.x + 57.375, y: origin.y + 10.125),
          CGPoint(x: origin.x + 57.375, y: origin.y + 65.125),
        ]))
    let replacement = try XCTUnwrap(
      trace.replacingTailPoint(with: CGPoint(x: origin.x + 64.375, y: origin.y + 81.875)))

    func local(_ point: CGPoint) -> CGPoint {
      CGPoint(x: point.x - origin.x, y: point.y - origin.y)
    }

    for snapshot in [replacement, trace] {
      let expected = try GesturePath.planLiveTrace(
        directions: snapshot.directions, points: snapshot.points.map(local),
        cornerRadiusScale: 0.73, tailPoint: snapshot.tailPoint.map(local)
      ).get()
      let path = try XCTUnwrap(
        GesturePath.liveTracePath(trace: snapshot, origin: origin, cornerRadiusScale: 0.73))
      XCTAssertEqual(path, expected.cgPath)
    }
  }

  func testPreviewGeometryOwnsASeparateClosedArrowhead() throws {
    let canvasSize = CGSize(width: 96, height: 64)
    XCTAssertEqual(GesturePath.planPattern([], canvasSize: canvasSize), .failure(.empty))
    let plan = try GesturePath.planPattern([.right, .down], canvasSize: canvasSize).get()
    XCTAssertTrue(
      plan.path.commands.contains {
        if case .cubic = $0 { return true }
        return false
      })
    XCTAssertEqual(plan.arrowhead?.commands.last, .close)
    let without = try GesturePath.planPattern(
      [.right, .down], canvasSize: canvasSize, showsArrowhead: false
    ).get()
    XCTAssertEqual(plan.path, without.path)
    XCTAssertNil(without.arrowhead)
  }
}
