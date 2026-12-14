import CoreGraphics
import XCTest

@testable import PointerGestureRenderingSwiftUI

final class GestureOverlayCoordinateMappingTests: XCTestCase {
  func testViewportLocatesTheCanvasInDisplaySpace() {
    let mapping = GestureOverlayCoordinateMapping(
      windowOrigin: CGPoint(x: 20, y: 30),
      displayCoordinateMaxY: 180
    )

    XCTAssertEqual(
      mapping.traceViewport(canvasSize: CGSize(width: 200, height: 120)),
      CGRect(x: 20, y: 30, width: 200, height: 120))
  }

  func testInitializerPreservesNegativeFiniteCoordinates() {
    let mapping = GestureOverlayCoordinateMapping(
      windowOrigin: CGPoint(x: -200, y: -100),
      displayCoordinateMaxY: -50
    )

    XCTAssertEqual(
      mapping.traceViewport(canvasSize: CGSize(width: 80, height: 60)),
      CGRect(x: -200, y: -10, width: 80, height: 60))
  }

  func testInitializerNormalizesNonFiniteValues() {
    let mapping = GestureOverlayCoordinateMapping(
      windowOrigin: CGPoint(x: CGFloat.nan, y: CGFloat.infinity),
      displayCoordinateMaxY: -CGFloat.infinity
    )

    XCTAssertEqual(mapping.traceViewport(canvasSize: .zero), .zero)
  }

  func testViewportComputesTheWindowTopBeforeSubtractingItFromDisplayHeight() {
    let mapping = GestureOverlayCoordinateMapping(
      windowOrigin: CGPoint(x: 0, y: 1e16), displayCoordinateMaxY: 1e16)

    // Adding this height to the window origin rounds back to the origin.
    XCTAssertEqual(mapping.traceViewport(canvasSize: CGSize(width: 1, height: 1)).origin, .zero)
  }

  func testEqualityIncludesMappingInputs() {
    let mapping = GestureOverlayCoordinateMapping(
      windowOrigin: CGPoint(x: 12, y: 34),
      displayCoordinateMaxY: 1_020
    )

    XCTAssertEqual(mapping, mapping)
    XCTAssertNotEqual(
      mapping,
      GestureOverlayCoordinateMapping(
        windowOrigin: CGPoint(x: 13, y: 34),
        displayCoordinateMaxY: 1_020
      )
    )
    XCTAssertNotEqual(
      mapping,
      GestureOverlayCoordinateMapping(
        windowOrigin: CGPoint(x: 12, y: 34),
        displayCoordinateMaxY: 1_021
      )
    )
  }
}
