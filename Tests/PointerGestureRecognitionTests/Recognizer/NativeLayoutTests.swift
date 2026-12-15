import CPointerGestureRecognition
import XCTest

final class NativeLayoutTests: XCTestCase {
  func testImportedFrameAndEffectLayout() {
    typealias Frame = MemoryLayout<PointerGestureRecognitionFrameView>
    XCTAssertEqual(Frame.stride, 240)
    XCTAssertEqual(Frame.alignment, 8)
    XCTAssertEqual(Frame.offset(of: \.input_generation), 8)
    XCTAssertEqual(Frame.offset(of: \.state), 24)
    XCTAssertEqual(Frame.offset(of: \.session_report), 136)
    XCTAssertEqual(Frame.offset(of: \.deadline_ns), 232)

    typealias State = MemoryLayout<PointerGestureRecognitionStateView>
    XCTAssertEqual(State.stride, 112)
    XCTAssertEqual(State.alignment, 8)
    XCTAssertEqual(State.offset(of: \.recorded), 16)
    XCTAssertEqual(State.offset(of: \.trace), 32)

    typealias Effect = MemoryLayout<PointerGestureRecognitionEffectView>
    XCTAssertEqual(Effect.stride, 144)
    XCTAssertEqual(Effect.alignment, 8)
    XCTAssertEqual(Effect.offset(of: \.state), 32)
  }
}
