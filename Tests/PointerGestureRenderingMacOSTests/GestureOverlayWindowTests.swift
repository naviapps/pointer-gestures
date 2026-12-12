import AppKit
import PointerGestureRecognition
import PointerGestureRendering
import PointerGestureRenderingSwiftUI
import SwiftUI
import XCTest

@testable import PointerGestureRenderingMacOS

@MainActor
final class GestureOverlayWindowTests: XCTestCase {
  func testDisplayFrameKeepsPrimaryOriginWhenAnotherScreenIsAboveIt() {
    let primary = CGRect(x: 0, y: 0, width: 200, height: 100)
    let above = CGRect(x: 0, y: 100, width: 200, height: 100)

    XCTAssertEqual(
      GestureOverlayWindow.displayCoordinateFrame(for: primary, screenFrames: [primary, above]),
      CGRect(x: 0, y: 0, width: 200, height: 100)
    )
    XCTAssertEqual(
      GestureOverlayWindow.displayCoordinateFrame(for: above, screenFrames: [primary, above]),
      CGRect(x: 0, y: -100, width: 200, height: 100)
    )
  }

  func testPrimaryTraceRemainsVisibleWhenAnotherScreenIsAboveIt() {
    let primary = CGRect(x: 0, y: 0, width: 200, height: 100)
    let above = CGRect(x: 0, y: 100, width: 200, height: 100)
    let recognizer = GestureTestRecognizer()
    recognizer.isTraceVisible = true
    recognizer.gestureDirections = [.right]
    recognizer.normalizedDirectionPoints = [.init(x: 20, y: 30), .init(x: 60, y: 30)]
    let fanout = GestureOverlayTraceFanout(
      gestureRecognizer: recognizer, screenFrames: [primary, above])

    XCTAssertEqual(
      fanout.source(visibleIn: primary, lineWidth: 4).initialTrace?.points,
      [CGPoint(x: 20, y: 30), CGPoint(x: 60, y: 30)])
    XCTAssertNil(fanout.source(visibleIn: above, lineWidth: 4).initialTrace)
  }

  func testPrimaryScreenTopYUsesFirstFrameRatherThanTallestScreen() {
    let bottom = GestureOverlayWindow.primaryScreenTopY(
      screenFrames: [
        CGRect(x: 0, y: 0, width: 100, height: 400),
        CGRect(x: 0, y: 200, width: 100, height: 500),
      ],
      currentScreenFrame: CGRect(x: 0, y: 50, width: 100, height: 100)
    )

    XCTAssertEqual(bottom, 400, accuracy: 0.0001)
  }

  func testPrimaryScreenTopYUsesCurrentFrameWhenNoScreensAreProvided() {
    let bottom = GestureOverlayWindow.primaryScreenTopY(
      screenFrames: [],
      currentScreenFrame: CGRect(x: 10, y: 20, width: 100, height: 300)
    )

    XCTAssertEqual(bottom, 320, accuracy: 0.0001)
  }

  func testNativeWindowClearsCancelledPendingTraceWithoutReplacingResources() async throws {
    let screen = try nativeTestScreen()
    let source = FixedResultGestureEventSource(startResult: true)
    let recognizer = GestureRecognizer<String>(
      eventSource: source,
      configuration: .init(
        makeMatcher: { _ in .init() }, onReplayRequested: { _ in }, onMatch: { _ in }))
    recognizer.isRecordingModeEnabled = true
    recognizer.start()
    let configuration = GestureOverlayConfiguration(
      minimumAnimationInterval: 0.5,
      strokeStyle: .init(color: .red, lineWidth: 8))
    let window = GestureOverlayWindow(
      traceSource: makeWindowTraceSource(
        gestureRecognizer: recognizer, screen: screen, configuration: configuration),
      display: .init(frame: screen.frame), configuration: configuration)
    defer {
      window.close()
      recognizer.stop()
    }
    let controller = window.contentViewController
    let number = window.windowNumber
    _ = source.send(.init(kind: .buttonDown(.secondary), location: .init(x: 80, y: 120)))
    _ = source.send(.init(kind: .buttonMoved(.secondary), location: .init(x: 200, y: 120)))
    await waitUntil { nativeRedPixels(window) > 5 }
    print(
      "Native overlay initial red pixels:",
      nativeRedPixels(window, saveAs: "macos-overlay-before-clear.png"))
    _ = source.send(.init(kind: .buttonMoved(.secondary), location: .init(x: 201, y: 120)))
    recognizer.cancelActiveGesture()
    await waitUntil { nativeRedPixels(window) == 0 }
    try await Task.sleep(for: .milliseconds(550))
    XCTAssertEqual(nativeRedPixels(window, saveAs: "macos-overlay-after-clear.png"), 0)
    XCTAssertTrue(window.contentViewController === controller)
    XCTAssertEqual(window.windowNumber, number)
    XCTAssertTrue(window.isVisible)
  }

  func testInitConfiguresWindowProperties() throws {
    let screen = try nativeTestScreen()
    let overlay = NativeOverlayFixture(screen: screen)
    let window = overlay.window
    defer { window.close() }

    XCTAssertEqual(window.level, .screenSaver)
    XCTAssertEqual(window.ignoresMouseEvents, true)
    XCTAssertEqual(window.isOpaque, false)
    XCTAssertEqual(window.hasShadow, false)
    XCTAssertNotNil(window.contentViewController)
    XCTAssertNotNil(window.contentView)
    XCTAssertTrue(window.isVisible)

    let controller = window.contentViewController
    let number = window.windowNumber
    window.configure(
      traceSource: makeWindowTraceSource(
        gestureRecognizer: GestureTestRecognizer(), screen: screen, configuration: .liveOverlay),
      configuration: .init(strokeStyle: .init(lineWidth: 12), turnStyle: .rightAngle))
    XCTAssertTrue(window.contentViewController === controller)
    XCTAssertEqual(window.windowNumber, number)
    XCTAssertTrue(window.isVisible)
  }

  func testWindowShowsImmediatelyWhenRecognizerSnapshotAlreadyHasRenderableTrace() throws {
    let overlay = NativeOverlayFixture(screen: try nativeTestScreen(), initiallyVisible: true)
    defer { overlay.window.close() }
    XCTAssertTrue(overlay.window.isVisible)
  }

  func testWindowCloseCancelsTraceObservationAndIgnoresLaterTraceUpdates() async throws {
    let overlay = NativeOverlayFixture(screen: try nativeTestScreen())
    XCTAssertEqual(overlay.recognizer.observerCount, 1)
    overlay.publish(.visible)
    XCTAssertTrue(overlay.window.isVisible)

    overlay.publish(.hidden)
    XCTAssertTrue(overlay.window.isVisible)
    overlay.window.close()
    XCTAssertEqual(overlay.recognizer.observerCount, 0)
    XCTAssertFalse(overlay.window.isVisible)

    overlay.publish(.visible)
    await assertNotEventually(timeout: 0.18) { overlay.window.isVisible }
    XCTAssertFalse(overlay.window.isVisible)
  }

  func testWindowStaysOrderedAfterTraceStopsRendering() async throws {
    let screen = try nativeTestScreen()
    for hiddenState in [NativeOverlayFixture.TraceState.hidden, .hiddenWithStalePath] {
      let overlay = NativeOverlayFixture(screen: screen)
      defer { overlay.window.close() }
      overlay.publish(.visible)
      XCTAssertTrue(overlay.window.isVisible)

      overlay.publish(hiddenState)
      XCTAssertTrue(overlay.window.isVisible)
      await assertNotEventually(timeout: 0.18) { !overlay.window.isVisible }
      XCTAssertTrue(overlay.window.isVisible)
    }
  }

  func testWindowKeepsOverlayOrderedAcrossBriefHiddenGap() async throws {
    let overlay = NativeOverlayFixture(screen: try nativeTestScreen())
    defer { overlay.window.close() }
    overlay.publish(.visible)
    XCTAssertTrue(overlay.window.isVisible)

    overlay.publish(.hidden)
    XCTAssertTrue(overlay.window.isVisible)
    await assertNotEventually(timeout: 0.06) { !overlay.window.isVisible }

    overlay.publish(.visible)
    await assertNotEventually(timeout: 0.18) { !overlay.window.isVisible }
    XCTAssertTrue(overlay.window.isVisible)
  }

  func testWindowStaysOrderedAcrossRepeatedHiddenCycles() async throws {
    let overlay = NativeOverlayFixture(screen: try nativeTestScreen())
    defer { overlay.window.close() }
    for _ in 0..<4 {
      overlay.publish(.visible)
      XCTAssertTrue(overlay.window.isVisible)
      overlay.publish(.hidden)
      await assertNotEventually(timeout: 0.18) { !overlay.window.isVisible }
      XCTAssertTrue(overlay.window.isVisible)
    }
  }

  func testScreenSourceFiltersByStrokeBoundsAndTail() {
    let frame = CGRect(x: 0, y: 0, width: 100, height: 100)
    let recognizer = GestureTestRecognizer()
    recognizer.isTraceVisible = true
    recognizer.gestureDirections = [.right]
    let fanout = GestureOverlayTraceFanout(gestureRecognizer: recognizer, screenFrames: [frame])
    let cases: [(start: Double, end: Double, tail: Double?, width: CGFloat, visible: Bool)] = [
      (250, 300, nil, 4, false),
      (96, 140, nil, 4, true),
      (106, 140, nil, 10, false),
      (105, 140, nil, 10, true),
      (150, 180, 96, 4, true),
    ]
    for (start, end, tail, width, visible) in cases {
      recognizer.normalizedDirectionPoints = [.init(x: start, y: 10), .init(x: end, y: 10)]
      recognizer.tailPoint = tail.map { .init(x: $0, y: 10) }
      recognizer.notifyObservers()

      let trace = fanout.source(visibleIn: frame, lineWidth: width).initialTrace
      XCTAssertEqual(
        trace?.points, visible ? [CGPoint(x: start, y: 10), CGPoint(x: end, y: 10)] : nil)
      XCTAssertEqual(trace?.tailPoint, tail.map { CGPoint(x: $0, y: 10) })
    }
  }

}

@MainActor
private func makeWindowTraceSource(
  gestureRecognizer: any GestureRecognizerObserving,
  screen: NSScreen,
  configuration: GestureOverlayConfiguration
) -> GestureOverlayWindowTraceSource {
  let screenFrames = NSScreen.screens.map(\.frame)
  let filter = GestureOverlayTraceFilter(
    displayCoordinateFrame: GestureOverlayWindow.displayCoordinateFrame(
      for: screen.frame, screenFrames: screenFrames),
    lineWidth: configuration.strokeStyle.lineWidth
  )
  return GestureOverlayWindowTraceSource(
    initialTrace: filter.filteredTrace(
      GestureOverlayTraceConverter().convert(gestureRecognizer.snapshot.trace)),
    initiallyDiscardsPendingPresentation: gestureRecognizer.snapshot.trace
      .discardsPendingPresentation,
    screenFrames: screenFrames,
    observe: { handler in
      gestureRecognizer.observeTrace { trace in
        handler(
          filter.filteredTrace(GestureOverlayTraceConverter().convert(trace)),
          trace.discardsPendingPresentation
        )
      }
    }
  )
}

@MainActor
private func nativeTestScreen() throws -> NSScreen {
  try XCTSkipUnless(
    ProcessInfo.processInfo.environment["POINTER_GESTURES_NATIVE_WINDOWS"] == "1",
    "Native windows require explicit opt-in in an owned isolated desktop.")
  guard let screen = NSScreen.screens.first else { throw XCTSkip("No screens available.") }
  _ = NSApplication.shared
  return screen
}

@MainActor
private struct NativeOverlayFixture {
  enum TraceState {
    case visible, hidden, hiddenWithStalePath
  }

  let recognizer: GestureTestRecognizer
  let window: GestureOverlayWindow
  private let tracePoints: [GesturePoint]

  init(screen: NSScreen, initiallyVisible: Bool = false) {
    let recognizer = GestureTestRecognizer()
    let frame = GestureOverlayWindow.displayCoordinateFrame(
      for: screen.frame, screenFrames: NSScreen.screens.map(\.frame))
    let points = [
      GesturePoint(x: frame.midX - 10, y: frame.midY),
      GesturePoint(x: frame.midX + 10, y: frame.midY),
    ]
    self.recognizer = recognizer
    tracePoints = points
    if initiallyVisible {
      recognizer.isTraceVisible = true
      recognizer.gestureDirections = [.right]
      recognizer.normalizedDirectionPoints = points
    }
    window = GestureOverlayWindow(
      traceSource: makeWindowTraceSource(
        gestureRecognizer: recognizer, screen: screen, configuration: .liveOverlay),
      display: .init(frame: screen.frame), configuration: .liveOverlay)
  }

  func publish(_ state: TraceState) {
    recognizer.isTraceVisible = state == .visible
    recognizer.gestureDirections = state == .hidden ? [] : [.right]
    recognizer.normalizedDirectionPoints = state == .hidden ? [] : tracePoints
    recognizer.notifyObservers()
  }
}

@MainActor
private func nativeRedPixels(_ window: NSWindow, saveAs: String? = nil) -> Int {
  // Render the actual native window's SwiftUI root, including Canvas content.
  guard let hosting = window.contentViewController as? NSHostingController<GestureOverlayView>,
    let image = ImageRenderer(
      content: hosting.rootView.frame(
        width: window.frame.width, height: window.frame.height)
    ).cgImage
  else { return -1 }
  let bitmap = NSBitmapImageRep(cgImage: image)
  if let saveAs, let directory = ProcessInfo.processInfo.environment["POINTER_GESTURE_UI_RESULTS"],
    let png = bitmap.representation(using: .png, properties: [:])
  {
    try? png.write(to: URL(fileURLWithPath: directory).appendingPathComponent(saveAs))
  }
  var count = 0
  for y in stride(from: 0, to: bitmap.pixelsHigh, by: 4) {
    for x in stride(from: 0, to: bitmap.pixelsWide, by: 4) {
      if let color = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
        color.alphaComponent > 0.5, color.redComponent > 0.7,
        color.redComponent > color.greenComponent * 1.5,
        color.redComponent > color.blueComponent * 1.5
      {
        count += 1
      }
    }
  }
  return count
}
