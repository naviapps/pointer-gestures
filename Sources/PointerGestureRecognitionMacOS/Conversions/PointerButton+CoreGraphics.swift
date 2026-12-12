import PointerGestureRecognition

import enum CoreGraphics.CGEventType
import enum CoreGraphics.CGMouseButton

extension PointerButton {
  init?(cgButtonNumber: Int64) {
    guard let coreCode = UInt32(exactly: cgButtonNumber) else { return nil }
    self.init(coreCode: coreCode)
  }

  var cgMouseButton: CGMouseButton? {
    CGMouseButton(rawValue: coreCode)
  }

  var cgEventTypes: PointerButtonCGEventTypes {
    if self == .primary {
      return PointerButtonCGEventTypes(
        down: .leftMouseDown,
        moved: .leftMouseDragged,
        up: .leftMouseUp
      )
    }
    if self == .secondary {
      return PointerButtonCGEventTypes(
        down: .rightMouseDown,
        moved: .rightMouseDragged,
        up: .rightMouseUp
      )
    }
    return PointerButtonCGEventTypes(
      down: .otherMouseDown,
      moved: .otherMouseDragged,
      up: .otherMouseUp
    )
  }
}

struct PointerButtonCGEventTypes: Sendable {
  let down: CGEventType
  let moved: CGEventType
  let up: CGEventType
}
