import CoreGraphics
import PointerGestureRecognition
import PointerGestureRendering
import XCTest

final class GestureOverlayTraceConverterTests: XCTestCase {
  @MainActor
  func testRetainedRecognizerTraceConvertsAfterEngineDestruction() async throws {
    let source = InjectedEventSource()
    var recognizer: GestureRecognizer<Int>? = .init(
      eventSource: source,
      configuration: .init(
        makeMatcher: { _ in .init() }, onReplayRequested: { _ in }, onMatch: { _ in }))
    recognizer?.start()
    recognizer?.isRecordingModeEnabled = true
    XCTAssertEqual(source.send(.buttonDown(.secondary), at: .zero), .consume)
    let end = GesturePoint(x: 40, y: 0)
    XCTAssertEqual(source.send(.buttonMoved(.secondary), at: end), .consume)
    let owned = try XCTUnwrap(recognizer?.snapshot.trace)
    recognizer?.stop()
    recognizer = nil

    let values = GestureRecognizerState.Trace(
      isVisible: true, rawPoints: owned.rawPoints, directions: [.right],
      directionEndpoints: [.zero, end], tailPoint: owned.tailPoint)
    XCTAssertEqual(owned, values)
    let converter = GestureOverlayTraceConverter()
    let converted = try XCTUnwrap(converter.convert(owned))
    XCTAssertEqual(converted, converter.convert(values))
    XCTAssertEqual(converted.points, [.zero, CGPoint(x: 40, y: 0)])
  }

  func testOverlayTraceUsesPointerTraceTailPointAsLiveTail() throws {
    let trace = try XCTUnwrap(
      GestureOverlayTraceConverter().convert(
        GestureRecognizerState.Trace(
          isVisible: true,
          rawPoints: [
            .zero,
            GesturePoint(x: .nan, y: 0),
          ],
          directions: [.right],
          directionEndpoints: [.zero, GesturePoint(x: 40, y: 0)],
          tailPoint: GesturePoint(x: 45, y: 10)
        )
      )
    )

    XCTAssertEqual(trace.points, [CGPoint(x: 0, y: 0), CGPoint(x: 40, y: 0)])
    XCTAssertEqual(trace.tailPoint, CGPoint(x: 45, y: 10))
  }

  func testTailOnlyUpdatesKeepThePreviousTraceAndItsGeometry() throws {
    let converter = GestureOverlayTraceConverter()
    let first = try XCTUnwrap(
      converter.convert(
        GestureRecognizerState.Trace(
          isVisible: true,
          directions: [.right],
          directionEndpoints: [.zero, GesturePoint(x: 40, y: 0)],
          tailPoint: GesturePoint(x: 45, y: 0)
        )))
    let second = try XCTUnwrap(
      converter.convert(
        GestureRecognizerState.Trace(
          isVisible: true,
          directions: [.right],
          directionEndpoints: [.zero, GesturePoint(x: 40, y: 0)],
          tailPoint: GesturePoint(x: 70, y: 10)
        )))

    XCTAssertEqual(first.directions, [.right])
    XCTAssertEqual(first.directions, second.directions)
    XCTAssertEqual(first.points, [.zero, CGPoint(x: 40, y: 0)])
    XCTAssertEqual(first.points, second.points)
    XCTAssertEqual(first.tailPoint, CGPoint(x: 45, y: 0))
    XCTAssertEqual(second.tailPoint, CGPoint(x: 70, y: 10))
  }

  func testHiddenSnapshotClearsTheBindingCacheWithoutInvalidatingOwnedTraces() throws {
    let endpoints = [GesturePoint.zero, GesturePoint(x: 40, y: 0)]
    let original = GestureRecognizerState.Trace(
      isVisible: true, directions: [.right], directionEndpoints: endpoints,
      tailPoint: GesturePoint(x: 45, y: 10))
    let next = GestureRecognizerState.Trace(
      isVisible: true, directions: [.right], directionEndpoints: endpoints,
      tailPoint: GesturePoint(x: 70, y: 10))
    let converter = GestureOverlayTraceConverter()
    let first = try XCTUnwrap(converter.convert(original))
    XCTAssertNil(converter.convert(.init()))
    let restored = try XCTUnwrap(converter.convert(next))

    XCTAssertEqual(first.points, restored.points)
    XCTAssertEqual(first.tailPoint, CGPoint(x: 45, y: 10))
    XCTAssertEqual(restored.tailPoint, CGPoint(x: 70, y: 10))
    XCTAssertTrue(first.intersects(viewport: CGRect(x: 44, y: 9, width: 2, height: 2)))
  }
}

@MainActor
private final class InjectedEventSource: GestureEventSource {
  private var handler: (@MainActor @Sendable (GestureInputEvent) -> GestureEventDisposition)?

  func start(
    handler: @escaping @MainActor @Sendable (GestureInputEvent) -> GestureEventDisposition
  ) -> Bool {
    self.handler = handler
    return true
  }

  func stop(recoveringInput: @MainActor () -> Void) {
    handler = nil
    recoveringInput()
  }

  func send(_ kind: GestureInputEvent.Kind, at point: GesturePoint) -> GestureEventDisposition {
    handler?(.init(kind: kind, location: point)) ?? .passThrough
  }
}
