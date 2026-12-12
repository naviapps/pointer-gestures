import CPointerGestureRendering

enum RenderingABI {
  private static let isSupported =
    pointer_gesture_rendering_abi_version() == POINTER_GESTURE_RENDERING_ABI_VERSION

  static func requireSupported() {
    precondition(isSupported, "Unsupported native rendering ABI")
  }
}
