/// A platform-neutral pointer button.
public struct PointerButton: Hashable, Sendable {
  /// The primary pointer button.
  public static let primary = Self(coreCode: 0)
  /// The secondary pointer button.
  public static let secondary = Self(coreCode: 1)
  /// The middle pointer button.
  public static let middle = Self(coreCode: 2)

  package let coreCode: UInt32

  /// The platform-neutral identifier for an auxiliary pointer button.
  ///
  /// Primary, secondary, and middle buttons return `nil` because they are modeled explicitly.
  public var auxiliaryButtonID: UInt32? {
    coreCode > Self.middle.coreCode ? coreCode : nil
  }

  /// Creates an auxiliary pointer button.
  ///
  /// Returns `nil` for identifiers already modeled by ``primary``, ``secondary``, and
  /// ``middle``.
  public init?(auxiliaryButtonID: UInt32) {
    guard auxiliaryButtonID > Self.middle.coreCode else { return nil }
    self.init(coreCode: auxiliaryButtonID)
  }

  package init(coreCode: UInt32) {
    self.coreCode = coreCode
  }
}
