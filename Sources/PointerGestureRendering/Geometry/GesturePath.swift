import CPointerGestureRendering
import CoreGraphics
import Foundation
import PointerGestureRecognition

/// A portable command stream planned by Rust. Coordinates use the caller's drawing space.
public struct GesturePath: Equatable, Sendable {
  /// A native-renderer-independent drawing operation in the path's coordinate space.
  public enum Command: Equatable, Sendable {
    /// Starts a subpath at the supplied point without drawing a segment.
    case move(to: CGPoint)
    /// Draws a line from the current location to the supplied point.
    case line(to: CGPoint)
    /// Draws a cubic Bézier segment using two control points and an endpoint.
    case cubic(control1: CGPoint, control2: CGPoint, to: CGPoint)
    /// Closes the current subpath to its initial point.
    case close
  }

  /// Copied command values in drawing order, independent of native handle lifetimes.
  public let commands: [Command]

  /// Plans finite live geometry with cardinal runs and an optional tail projected onto them.
  ///
  /// Points must contain the stroke origin and one finite endpoint per direction.
  /// The default corner radius is bounded by 24 coordinate units and half of each
  /// adjacent run. Segment lengths are checked after projection, including with a tail.
  /// A failure describes invalid input or unrepresentable computed geometry.
  public static func planLiveTrace(
    directions: [GestureDirection], points: [CGPoint],
    cornerRadiusScale: CGFloat = 1,
    tailPoint: CGPoint? = nil
  ) -> Result<GesturePath, GestureGeometryError> {
    RenderingABI.requireSupported()
    let result = points.withRenderingPoints(converting: PointerGestureRenderingPoint.init) {
      points in
      directions.withDirectionCodes { codes in
        pointer_gesture_rendering_live_trace(
          codes.baseAddress, codes.count, points.baseAddress, points.count,
          cornerRadiusScale,
          tailPoint.map(PointerGestureRenderingPoint.init) ?? .init(x: 0, y: 0),
          tailPoint == nil ? 0 : 1)
      }
    }
    return decode(result).map(\.path)
  }

  package static func liveTracePath(
    trace: GestureOverlayTrace, origin: CGPoint, cornerRadiusScale: CGFloat
  ) -> CGPath? {
    RenderingABI.requireSupported()
    let result = withExtendedLifetime(trace) {
      pointer_gesture_rendering_trace_path(
        trace.nativeHandle, PointerGestureRenderingPoint(origin), cornerRadiusScale)
    }
    return try? withGeometry(result) { view in
      makeCGPath(commands(view.path, count: view.path_count))
    }.get()
  }

  /// Fits preview geometry and its separate arrowhead without constructing a UI path.
  ///
  /// Canvas dimensions, padding and stroke width share one coordinate unit; negative
  /// or non-finite scalar inputs become zero. The result reports empty directions
  /// or unrepresentable geometry as failures. Disabling the head preserves the shaft's layout.
  /// Corner scale multiplies one tenth of the smaller canvas dimension; zero
  /// keeps sharp turns, and negative or non-finite scales become zero.
  public static func planPattern(
    _ directions: [GestureDirection], canvasSize: CGSize, padding: CGFloat = 8,
    lineWidth: CGFloat = 3,
    showsArrowhead: Bool = true,
    cornerRadiusScale: CGFloat = 1
  ) -> Result<GesturePatternGeometry, GestureGeometryError> {
    decode(
      patternGeometry(
        directions, canvasSize: canvasSize, padding: padding, lineWidth: lineWidth,
        showsArrowhead: showsArrowhead, cornerRadiusScale: cornerRadiusScale))
  }

  package static func patternPaths(
    _ directions: [GestureDirection], canvasSize: CGSize, padding: CGFloat,
    lineWidth: CGFloat, showsArrowhead: Bool, cornerRadiusScale: CGFloat
  ) -> (path: CGPath, arrowhead: CGPath?)? {
    let result = patternGeometry(
      directions, canvasSize: canvasSize, padding: padding, lineWidth: lineWidth,
      showsArrowhead: showsArrowhead, cornerRadiusScale: cornerRadiusScale)
    return try? withGeometry(result) { view in
      (
        path: makeCGPath(commands(view.path, count: view.path_count)),
        arrowhead: view.arrowhead_count == 0
          ? nil : makeCGPath(commands(view.arrowhead, count: view.arrowhead_count))
      )
    }.get()
  }

  package var cgPath: CGPath { Self.makeCGPath(commands) }

  private static func patternGeometry(
    _ directions: [GestureDirection], canvasSize: CGSize, padding: CGFloat,
    lineWidth: CGFloat, showsArrowhead: Bool, cornerRadiusScale: CGFloat
  ) -> PointerGestureRenderingResult {
    RenderingABI.requireSupported()
    return directions.withDirectionCodes {
      pointer_gesture_rendering_pattern(
        $0.baseAddress, $0.count, canvasSize.width, canvasSize.height,
        padding, lineWidth, showsArrowhead ? 1 : 0, cornerRadiusScale)
    }
  }

  static func decode(_ result: PointerGestureRenderingResult)
    -> Result<GesturePatternGeometry, GestureGeometryError>
  {
    withGeometry(result) { view in
      GesturePatternGeometry(
        path: Self(commands: Array(commands(view.path, count: view.path_count))),
        arrowhead: view.arrowhead_count == 0
          ? nil : Self(commands: Array(commands(view.arrowhead, count: view.arrowhead_count))))
    }
  }

  /// Consume borrowed geometry synchronously. Returned values own their points.
  private static func withGeometry<Value>(
    _ result: PointerGestureRenderingResult,
    _ consume: (PointerGestureRenderingGeometryView) -> Value
  ) -> Result<Value, GestureGeometryError> {
    guard result.code == 0 else { return .failure(GestureGeometryError(nativeCode: result.code)) }
    guard let geometry = result.geometry else {
      return .failure(.invalidNativeResult)
    }
    defer { pointer_gesture_rendering_geometry_destroy(geometry) }
    return .success(consume(pointer_gesture_rendering_geometry_view(geometry)))
  }

  private static func commands(
    _ data: UnsafePointer<PointerGestureRenderingCommand>?, count: Int
  ) -> some Sequence<Command> {
    UnsafeBufferPointer(start: data, count: count).lazy.map { command in
      switch command.kind {
      case 1: .move(to: point(command.point))
      case 2: .line(to: point(command.point))
      case 3:
        .cubic(
          control1: point(command.control1), control2: point(command.control2),
          to: point(command.point))
      case 4: .close
      default: preconditionFailure("Unsupported rendering command")
      }
    }
  }

  private static func makeCGPath(_ commands: some Sequence<Command>) -> CGPath {
    let path = CGMutablePath()
    for command in commands {
      switch command {
      case .move(let point): path.move(to: point)
      case .line(let point): path.addLine(to: point)
      case .cubic(let first, let second, let point):
        path.addCurve(to: point, control1: first, control2: second)
      case .close: path.closeSubpath()
      }
    }
    return path
  }

  private static func point(_ value: PointerGestureRenderingPoint) -> CGPoint {
    CGPoint(x: value.x, y: value.y)
  }
}
