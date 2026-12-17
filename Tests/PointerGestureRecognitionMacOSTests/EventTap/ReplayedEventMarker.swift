import class CoreGraphics.CGEvent
import enum CoreGraphics.CGEventField

/// Tags injected events and recognizes the marker added by native replay.
enum ReplayedEventMarker {
  private static let value: Int64 = 0x5047_4B54

  static func mark(_ event: CGEvent) {
    event.setIntegerValueField(.eventSourceUserData, value: value)
  }

  static func isPresent(on event: CGEvent) -> Bool {
    event.getIntegerValueField(.eventSourceUserData) == value
  }
}
