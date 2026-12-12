import CPointerGestureRendering
import CoreGraphics

package enum RenderingInputNormalizer {
  package static func finiteOrZero(_ value: CGFloat) -> CGFloat {
    RenderingABI.requireSupported()
    return pointer_gesture_rendering_finite_or_zero(value)
  }
  package static func nonNegativeFiniteOrZero(_ value: CGFloat) -> CGFloat {
    RenderingABI.requireSupported()
    return pointer_gesture_rendering_non_negative(value)
  }
}
