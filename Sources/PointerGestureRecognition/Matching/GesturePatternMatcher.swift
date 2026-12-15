import CPointerGestureRecognition

/// The trie lives in Rust. Swift retains only generic command values and an immutable snapshot.
public struct GesturePatternMatcher<Match: Sendable>: Sendable {
  // Sharing is immutable. A mutating value first obtains its own handle and Swift
  // command array; Rust then copies its shared trie only if a snapshot still uses it.
  private final class Storage: @unchecked Sendable {
    let handle: OpaquePointer
    var values: [Match?]
    var freeIDs: [UInt64]

    init() {
      RecognitionABI.requireSupported()
      handle = pointer_gesture_recognition_matcher_create()!
      values = []
      freeIDs = []
    }

    init(copying other: Storage) {
      handle = pointer_gesture_recognition_matcher_clone(other.handle)!
      values = other.values
      freeIDs = other.freeIDs
    }

    deinit { pointer_gesture_recognition_matcher_destroy(handle) }
  }

  private var storage = Storage()

  /// Creates an empty exact-pattern matcher.
  public init() {}

  /// Whether no pattern is registered.
  public var isEmpty: Bool { pointer_gesture_recognition_matcher_is_empty(storage.handle) != 0 }

  /// An ordered change to a matcher. Registration replaces the prior match for its pattern.
  public enum Edit: Sendable {
    case register(pattern: [GestureDirection], match: Match)
    case remove(pattern: [GestureDirection])
  }

  /// Applies edits in order and returns one validation result per edit.
  /// An invalid edit leaves its registration intact. `nil` includes removal of an
  /// absent registration. Active sessions and matcher copies keep their snapshots.
  @discardableResult
  public mutating func apply(_ edits: [Edit]) -> [GesturePatternError?] {
    guard !edits.isEmpty else { return [] }
    makeStorageUnique()
    let maximum = Int(POINTER_GESTURE_RECOGNITION_MAX_PATTERN_DIRECTIONS)
    var directions: [UInt32] = []
    let nativeEdits = edits.map { edit -> PointerGestureRecognitionMatcherEdit in
      let offset = directions.count
      let pattern: [GestureDirection]
      let kind: UInt32
      let proposed: UInt64
      switch edit {
      case .register(let value, _):
        pattern = value
        kind = 1
        proposed = storage.freeIDs.popLast() ?? UInt64(storage.values.count)
        if proposed == UInt64(storage.values.count) { storage.values.append(nil) }
      case .remove(let value):
        pattern = value
        kind = 0
        proposed = 0
      }
      // Rust reports oversized patterns from their lengths without reading codes.
      if pattern.count <= maximum { directions.append(contentsOf: pattern.lazy.map(\.coreCode)) }
      return .init(offset: offset, count: pattern.count, kind: kind, value: proposed)
    }
    let handle = storage.handle
    let results = [PointerGestureRecognitionMatcherEditResult](
      unsafeUninitializedCapacity: edits.count
    ) { output, initialized in
      let applied = directions.withUnsafeBufferPointer { codes in
        nativeEdits.withUnsafeBufferPointer { inputs in
          pointer_gesture_recognition_matcher_apply(
            handle, codes.baseAddress, codes.count, inputs.baseAddress, inputs.count,
            output.baseAddress)
        }
      }
      precondition(applied == 1, "Invalid native matcher buffers")
      initialized = edits.count
    }
    return edits.indices.map { index in
      let result = results[index]
      let error = GesturePatternError.decode(result.validation)
      switch edits[index] {
      case .register(_, let value):
        let proposed = nativeEdits[index].value
        if result.entry.present == 0 || result.entry.value != proposed {
          storage.freeIDs.append(proposed)
        }
        if result.entry.present != 0 { storage.values[Int(result.entry.value)] = .some(value) }
      case .remove:
        if result.entry.present != 0 { _ = removeValue(id: result.entry.value) }
      }
      return error
    }
  }

  /// Registers an exact pattern of 1...4096 direction runs, replacing its previous match.
  ///
  /// Empty, excessive or consecutive equal directions return a structured error without changing the matcher.
  /// A successful registration returns `nil`.
  /// Recognition cannot produce consecutive equal runs. Choose a session direction budget
  /// large enough for the registered patterns. Copies and active
  /// recognition sessions retain their captured values after later registrations.
  @discardableResult
  public mutating func register(pattern: [GestureDirection], match: Match) -> GesturePatternError? {
    makeStorageUnique()
    return pattern.withDirectionCodes { buffer in
      let candidate = storage.freeIDs.last ?? UInt64(storage.values.count)
      let registration = pointer_gesture_recognition_matcher_register(
        storage.handle, buffer.baseAddress, buffer.count, candidate, 1)
      if let error = GesturePatternError.decode(registration.validation) { return error }
      let id = registration.value
      if id == UInt64(storage.values.count) {
        storage.values.append(.some(match))
      } else {
        if id == storage.freeIDs.last { storage.freeIDs.removeLast() }
        storage.values[Int(id)] = .some(match)
      }
      return nil
    }
  }

  /// Validates without changing registrations. `nil` means valid.
  public static func validationError(for pattern: [GestureDirection]) -> GesturePatternError? {
    RecognitionABI.requireSupported()
    return pattern.withDirectionCodes {
      GesturePatternError.decode(
        pointer_gesture_recognition_pattern_validate($0.baseAddress, $0.count))
    }
  }

  /// Removes an exact registration and returns its command, or `nil` when absent.
  /// Copies and active recognition retain their previously captured registrations.
  @discardableResult
  public mutating func remove(pattern: [GestureDirection]) -> Match? {
    guard !pattern.isEmpty else { return nil }
    makeStorageUnique()
    return pattern.withDirectionCodes { buffer in
      let removed = pointer_gesture_recognition_matcher_remove(
        storage.handle, buffer.baseAddress, buffer.count)
      return removed.present == 0 ? nil : removeValue(id: removed.value)
    }
  }

  /// Removes all registrations and releases this value's retained commands/storage.
  /// Copies and active sessions remain valid.
  public mutating func removeAll() {
    if !isKnownUniquelyReferenced(&storage) {
      storage = Storage()
      return
    }
    pointer_gesture_recognition_matcher_clear(storage.handle)
    storage.values.removeAll()
    storage.freeIDs.removeAll()
  }

  /// Returns the match for an exact pattern, or `nil` for empty input and unmatched prefixes.
  public func match(pattern: [GestureDirection]) -> Match? {
    guard !pattern.isEmpty else { return nil }
    return pattern.withDirectionCodes {
      let result = pointer_gesture_recognition_matcher_match(
        storage.handle, $0.baseAddress, $0.count)
      return result.present == 0 ? nil : value(for: result.value)
    }
  }

  func value(for id: UInt64) -> Match? {
    guard id < UInt64(storage.values.count) else { return nil }
    return storage.values[Int(id)]
  }

  private mutating func makeStorageUnique() {
    if !isKnownUniquelyReferenced(&storage) { storage = Storage(copying: storage) }
  }

  private func removeValue(id: UInt64) -> Match? {
    let index = Int(id)
    let value = storage.values[index]
    storage.values[index] = nil
    storage.freeIDs.append(id)
    return value
  }

  // The receiving engine retains its own Arc. It never mutates or retains this handle.
  func withForeignHandle<Result>(_ body: (OpaquePointer) -> Result) -> Result {
    body(storage.handle)
  }

}
