import CPointerGestureRecognition

enum RecognitionABI {
  static let isSupported =
    pointer_gesture_recognition_abi_version() == POINTER_GESTURE_RECOGNITION_ABI_VERSION

  static func requireSupported() {
    precondition(isSupported, "Unsupported native recognition ABI")
  }
}
