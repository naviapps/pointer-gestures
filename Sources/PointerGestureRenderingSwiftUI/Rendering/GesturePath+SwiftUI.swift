import PointerGestureRendering
import SwiftUI

extension GesturePath {
  /// Constructs a native SwiftUI path from geometry owned by the portable planner.
  public var swiftUIPath: Path { Path(cgPath) }
}
