import AppKit
import CPointerGestureRendering
import XCTest

@MainActor
final class RustGestureOverlayWindowTests: XCTestCase {
  func testNativeOverlayPaintsBorrowedTraceAndCancelsQueuedRefresh() async throws {
    try XCTSkipUnless(
      ProcessInfo.processInfo.environment["POINTER_GESTURES_NATIVE_WINDOWS"] == "1",
      "Native windows require explicit opt-in in an owned isolated desktop.")
    let app = NSApplication.shared
    let screen = try XCTUnwrap(NSScreen.screens.first)
    let existingWindows = Set(app.windows.map(ObjectIdentifier.init))

    let styleRequests = UnsafeMutablePointer<Int>.allocate(capacity: 1)
    styleRequests.initialize(to: 0)
    defer {
      styleRequests.deinitialize(count: 1)
      styleRequests.deallocate()
    }
    let overlay = try XCTUnwrap(
      pointer_gesture_rendering_macos_overlay_create(
        { context, _ in
          context?.assumingMemoryBound(to: Int.self).pointee += 1
          return PointerGestureMacosOverlayStyle(
            red: 1, green: 0, blue: 0, alpha: 1, line_width: 8, corner_radius_scale: 1,
            interval_seconds: 1.0 / 60.0, maximum_point_lag: 6)
        }, styleRequests, nil))
    defer { pointer_gesture_rendering_macos_overlay_destroy(overlay) }

    XCTAssertEqual(pointer_gesture_rendering_macos_overlay_command(overlay, 1), 1)
    XCTAssertGreaterThan(styleRequests.pointee, 0)
    let window = try XCTUnwrap(
      app.windows.first {
        !existingWindows.contains(ObjectIdentifier($0)) && $0.frame == screen.frame
      })
    XCTAssertTrue(app.orderedWindows.contains { $0 === window })
    XCTAssertEqual(window.styleMask, .borderless)
    XCTAssertEqual(window.level, .screenSaver)
    XCTAssertFalse(window.isOpaque)
    XCTAssertEqual(window.backgroundColor.alphaComponent, 0)
    XCTAssertFalse(window.hasShadow)
    XCTAssertTrue(window.ignoresMouseEvents)
    let view = try XCTUnwrap(window.contentView)
    let sample = CGRect(x: view.bounds.midX - 32, y: view.bounds.midY - 12, width: 64, height: 24)

    try submitTrace(overlay, screenFrame: screen.frame)
    await waitUntil { (redPixels(view, in: sample) ?? 0) > 5 }
    XCTAssertEqual(pointer_gesture_rendering_macos_overlay_update(overlay, nil, 1), 1)
    await waitUntil { redPixels(view, in: sample) == 0 }
    XCTAssertTrue(window.isVisible)

    let requestsBeforeDeactivation = styleRequests.pointee
    XCTAssertEqual(pointer_gesture_rendering_macos_overlay_command(overlay, 2), 1)
    XCTAssertEqual(pointer_gesture_rendering_macos_overlay_command(overlay, 3), 1)
    XCTAssertFalse(window.isVisible)
    await assertNotEventually(timeout: 0.15) {
      styleRequests.pointee != requestsBeforeDeactivation
        || app.orderedWindows.contains {
          !existingWindows.contains(ObjectIdentifier($0)) && $0.level == .screenSaver
        }
    }
  }

  private func submitTrace(_ overlay: OpaquePointer, screenFrame: CGRect) throws {
    // The primary display's top-left is the trace origin.
    let y = screenFrame.height / 2
    let points = [
      PointerGestureRenderingPoint(x: screenFrame.midX - 20, y: y),
      PointerGestureRenderingPoint(x: screenFrame.midX + 20, y: y),
    ]
    let trace = try XCTUnwrap(
      pointer_gesture_rendering_trace_create([4], 1, points, points.count, .init(), 0))
    defer { pointer_gesture_rendering_trace_destroy(trace) }
    XCTAssertEqual(pointer_gesture_rendering_macos_overlay_update(overlay, trace, 0), 1)
  }

  private func redPixels(_ view: NSView, in rect: CGRect) -> Int? {
    guard let bitmap = view.bitmapImageRepForCachingDisplay(in: rect) else { return nil }
    view.cacheDisplay(in: rect, to: bitmap)
    var count = 0
    for y in stride(from: 0, to: bitmap.pixelsHigh, by: 2) {
      for x in stride(from: 0, to: bitmap.pixelsWide, by: 2) {
        if let color = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
          color.alphaComponent > 0.5, color.redComponent > 0.7,
          color.greenComponent < 0.2, color.blueComponent < 0.2
        {
          count += 1
        }
      }
    }
    return count
  }
}
