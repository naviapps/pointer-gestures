import PointerGestureRecognition
import XCTest

final class GesturePatternMatcherTests: XCTestCase {
  func testRegisterRejectsEmptyPattern() {
    var matcher = GesturePatternMatcher<String>()
    let result = matcher.register(pattern: [], match: "A")

    XCTAssertEqual(result, .empty)
    XCTAssertNil(matcher.match(pattern: []))
  }

  func testRegisterAcceptsNonEquatableSendableMatchValues() {
    var matcher = GesturePatternMatcher<NonEquatableMatch>()

    let result = matcher.register(pattern: [.down], match: NonEquatableMatch(id: 1))

    XCTAssertNil(result)
  }

  func testMatcherCopiesPreserveExistingSessionSnapshotsWhenHostUpdatesPatterns() {
    var matcher = GesturePatternMatcher<String>()
    matcher.register(pattern: [.down], match: "original")
    let captured = matcher
    matcher.register(pattern: [.down], match: "replacement")
    matcher.register(pattern: [.down, .right], match: "new")
    XCTAssertEqual(captured.match(pattern: [.down]), "original")
    XCTAssertNil(captured.match(pattern: [.down, .right]))
    XCTAssertEqual(matcher.match(pattern: [.down]), "replacement")
    XCTAssertEqual(matcher.match(pattern: [.down, .right]), "new")
  }

  func testRemoveAndClearPreserveCopiesAndReuseVacatedCommands() {
    var matcher = GesturePatternMatcher<String?>()
    XCTAssertTrue(matcher.isEmpty)
    matcher.register(pattern: [.up], match: nil)
    matcher.register(pattern: [.up, .right], match: "long")
    let captured = matcher
    let removed = matcher.remove(pattern: [.up])
    XCTAssertNotNil(removed as Any?)
    XCTAssertNil(removed!)
    XCTAssertNil(matcher.remove(pattern: [.left]) as Any?)
    XCTAssertNil(matcher.remove(pattern: []) as Any?)
    XCTAssertEqual(matcher.match(pattern: [.up, .right]), "long")
    XCTAssertNotNil(captured.match(pattern: [.up]) as Any?)
    XCTAssertNil(matcher.register(pattern: [.down], match: "reused"))
    XCTAssertEqual(matcher.remove(pattern: [.down]), "reused")
    matcher.removeAll()
    matcher.removeAll()
    XCTAssertTrue(matcher.isEmpty)
    XCTAssertEqual(captured.match(pattern: [.up, .right]), "long")
    matcher.register(pattern: [.left], match: "new")
    XCTAssertEqual(matcher.match(pattern: [.left]), "new")
  }

  func testStructuredValidationAndRejectionPreserveCommands() {
    var matcher = GesturePatternMatcher<String>()
    XCTAssertNil(matcher.register(pattern: [.up], match: "retained"))
    let error = GesturePatternMatcher<String>.validationError(for: [.up, .right, .right])
    XCTAssertEqual(error, .repeatedDirection(index: 2))
    XCTAssertEqual(matcher.register(pattern: [.up, .right, .right], match: "rejected"), error)
    XCTAssertEqual(matcher.match(pattern: [.up]), "retained")
  }

  func testBatchEditsPreserveCopiesAndReturnErrorsInEditOrder() {
    var matcher = GesturePatternMatcher<String?>()
    matcher.register(pattern: [.up], match: "retained")
    matcher.register(pattern: [.up, .right], match: "prefix child")
    matcher.register(pattern: [.down], match: "vacated")
    matcher.remove(pattern: [.down])
    let captured = matcher

    let errors = matcher.apply([
      .register(pattern: [.up], match: "replacement"),
      .remove(pattern: [.up]),
      .register(pattern: [.up], match: nil),
      .register(pattern: [], match: "empty"),
      .remove(pattern: [.up, .up]),
      .register(pattern: Array(repeating: .down, count: 4097), match: "long"),
      .remove(pattern: [.left]),
      .register(pattern: [.down], match: "new"),
    ])
    XCTAssertEqual(
      errors, [nil, nil, nil, .empty, .repeatedDirection(index: 1), .tooLong, nil, nil])
    XCTAssertNotNil(matcher.match(pattern: [.up]) as Any?)
    XCTAssertNil(matcher.match(pattern: [.up])!)
    XCTAssertEqual(matcher.match(pattern: [.up, .right]), "prefix child")
    XCTAssertEqual(matcher.match(pattern: [.down]), "new")
    XCTAssertEqual(captured.match(pattern: [.up]), "retained")
    XCTAssertNil(captured.match(pattern: [.down]) as Any?)

    XCTAssertTrue(matcher.apply([]).isEmpty)
    XCTAssertNil(matcher.register(pattern: [.right], match: "reused"))
    XCTAssertEqual(matcher.remove(pattern: [.right]), "reused")
    XCTAssertEqual(matcher.remove(pattern: [.down]), "new")
  }

  private struct NonEquatableMatch: Sendable {
    let id: Int
  }
}
