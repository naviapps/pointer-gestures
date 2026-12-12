import CPointerGestureRendering
import CoreGraphics

extension PointerGestureRenderingPoint {
  init(_ point: CGPoint) {
    self.init(x: point.x, y: point.y)
  }
}

extension Collection {
  // The native call borrows the converted points for the duration of the closure.
  func withRenderingPoints<Result>(
    converting convert: (Element) -> PointerGestureRenderingPoint,
    _ body: (UnsafeBufferPointer<PointerGestureRenderingPoint>) -> Result
  ) -> Result {
    withUnsafeTemporaryAllocation(of: PointerGestureRenderingPoint.self, capacity: count) {
      points in
      for (index, point) in enumerated() {
        points.initializeElement(at: index, to: convert(point))
      }
      return body(UnsafeBufferPointer(points))
    }
  }
}
