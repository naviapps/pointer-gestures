import CPointerGestureRendering
import CoreGraphics
import PointerGestureRecognition

/// An immutable trace validated by Rust, with shared native coordinates and cached bounds.
public struct GestureOverlayTrace: Equatable, Sendable {
  private final class Storage: @unchecked Sendable {
    let handle: OpaquePointer
    init(taking handle: OpaquePointer) { self.handle = handle }
    deinit { pointer_gesture_rendering_trace_destroy(handle) }
  }
  private let storage: Storage

  /// Copies the captured cardinal runs in recognition order.
  public var directions: [GestureDirection] {
    withNativeView { view in
      UnsafeBufferPointer(start: view.directions, count: view.count).map {
        GestureDirection(coreCode: $0)
      }
    }
  }

  /// Copies the stroke origin and one endpoint per direction in display coordinates.
  public var points: [CGPoint] {
    withNativeView { view in
      UnsafeBufferPointer(start: view.points, count: view.point_count).map {
        CGPoint(x: $0.x, y: $0.y)
      }
    }
  }

  /// Latest pointer location when supplied separately from captured endpoints.
  public var tailPoint: CGPoint? {
    withNativeView { view in
      view.tail_present == 0 ? nil : CGPoint(x: view.tail.x, y: view.tail.y)
    }
  }

  /// Fails for empty directions, mismatched point counts or non-finite coordinates.
  public init?(directions: [GestureDirection], points: [CGPoint], tailPoint: CGPoint? = nil) {
    RenderingABI.requireSupported()
    let handle = points.withRenderingPoints(converting: PointerGestureRenderingPoint.init) {
      points in
      directions.withDirectionCodes { codes in
        pointer_gesture_rendering_trace_create(
          codes.baseAddress, codes.count, points.baseAddress, points.count,
          PointerGestureRenderingPoint(x: Double(tailPoint?.x ?? 0), y: Double(tailPoint?.y ?? 0)),
          tailPoint == nil ? 0 : 1)
      }
    }
    guard let handle else { return nil }
    self.init(taking: handle)
  }

  init?(snapshot: GestureRecognizerState.Trace, previous: Self?) {
    RenderingABI.requireSupported()
    guard snapshot.isVisible else { return nil }
    let point = snapshot.tailPoint
    let tail = PointerGestureRenderingPoint(x: point?.x ?? 0, y: point?.y ?? 0)
    let tailPresent: UInt32 = point == nil ? 0 : 1
    let converted = withExtendedLifetime(previous) {
      if let native = snapshot.withNativeRenderGeometry({ codes, points, pointCount in
        // Both headers declare the same Rust repr(C) Point under distinct C names.
        pointer_gesture_rendering_trace_from_snapshot(
          previous?.nativeHandle, 1, codes.baseAddress, codes.count,
          points, pointCount, tail, tailPresent)
      }) {
        return native
      }
      return snapshot.directions.withDirectionCodes { codes in
        snapshot.directionEndpoints.withRenderingPoints(converting: { .init(x: $0.x, y: $0.y) }) {
          points in
          pointer_gesture_rendering_trace_from_snapshot(
            previous?.nativeHandle, 1, codes.baseAddress, codes.count,
            points.baseAddress, points.count, tail, tailPresent)
        }
      }
    }
    guard let handle = converted.trace else { return nil }
    self.init(taking: handle)
  }

  /// Returns an immutable tail replacement sharing native geometry and cached bounds.
  /// Non-finite points return `nil`; prior traces remain independently valid.
  public func replacingTailPoint(with tailPoint: CGPoint?) -> Self? {
    guard
      let handle = pointer_gesture_rendering_trace_with_tail(
        storage.handle,
        .init(x: Double(tailPoint?.x ?? 0), y: Double(tailPoint?.y ?? 0)), tailPoint == nil ? 0 : 1)
    else { return nil }
    return Self(taking: handle)
  }

  /// Borrows the rendering C handle for the call. The closure must not retain or destroy it.
  public func withNativeHandle<Result>(_ body: (OpaquePointer) -> Result) -> Result {
    withExtendedLifetime(storage) { body(storage.handle) }
  }

  init(taking handle: OpaquePointer) { storage = Storage(taking: handle) }

  var nativeHandle: OpaquePointer { storage.handle }

  private func withNativeView<Value>(_ copy: (PointerGestureRenderingTraceView) -> Value) -> Value {
    withExtendedLifetime(storage) {
      copy(pointer_gesture_rendering_trace_view(storage.handle))
    }
  }

  /// Conservative stroke/tail visibility in the trace's coordinate space.
  ///
  /// Bounds include the tail and half the nonnegative line width; edge contact counts.
  /// Non-finite coordinates reject visibility. Invalid widths use zero padding.
  public func intersects(viewport: CGRect, lineWidth: CGFloat = 0) -> Bool {
    pointer_gesture_rendering_trace_intersects(
      storage.handle,
      PointerGestureRenderingBounds(
        min_x: viewport.minX, min_y: viewport.minY, max_x: viewport.maxX, max_y: viewport.maxY),
      lineWidth) != 0
  }

  public static func == (lhs: Self, rhs: Self) -> Bool {
    withExtendedLifetime((lhs, rhs)) {
      pointer_gesture_rendering_trace_equals(lhs.nativeHandle, rhs.nativeHandle) != 0
    }
  }
}
