import CPointerGestureRecognition
import Foundation

enum GestureRecognizerTiming {
  static func taskSleepNanoseconds(for interval: TimeInterval) -> UInt64 {
    RecognitionABI.requireSupported()
    return pointer_gesture_recognition_duration_nanoseconds(interval)
  }
}
