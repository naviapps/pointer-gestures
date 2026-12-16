import CPointerGestureRecognition
import CoreGraphics

typealias OrderedReplayQueue =
  @MainActor @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void

/// The retained queue owns a restored press and its physical continuation together.
@MainActor
final class OrderedDragReplay {
  @MainActor
  final class ReleaseBarrier {
    var isPending = true
    var didPost: (@MainActor () -> Void)?

    func finish() {
      isPending = false
      let notify = didPost
      didPost = nil
      notify?()
    }
  }

  private let enqueue: OrderedReplayQueue
  private let post: @MainActor @Sendable (CGEvent) -> Void
  private let fallbackRelease: CGEvent
  private let predecessor: ReleaseBarrier?
  private var state = PointerGestureOrderedDragState()

  private var hasPostedDown: Bool {
    transition(POINTER_GESTURE_ORDERED_DRAG_CAN_POST) == POINTER_GESTURE_ORDERED_DRAG_YES
  }

  init(
    enqueue: @escaping OrderedReplayQueue,
    post: @escaping @MainActor @Sendable (CGEvent) -> Void,
    fallbackRelease: CGEvent,
    predecessor: ReleaseBarrier? = nil
  ) {
    self.enqueue = enqueue
    self.post = post
    self.fallbackRelease = fallbackRelease
    self.predecessor = predecessor
  }

  func queueStart(_ deliver: @escaping @MainActor @Sendable (@MainActor () -> Bool) -> Void) {
    enqueue { [self] in
      guard transition(POINTER_GESTURE_ORDERED_DRAG_MAY_START) == POINTER_GESTURE_ORDERED_DRAG_YES
      else { return }
      deliver {
        // Recipient lookup may have ended capture. Mark the Down just before posting it.
        transition(POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED) == POINTER_GESTURE_ORDERED_DRAG_YES
      }
    }
  }

  func makeSuccessor(fallbackRelease: CGEvent, behind barrier: ReleaseBarrier) -> OrderedDragReplay
  {
    OrderedDragReplay(
      enqueue: enqueue, post: post, fallbackRelease: fallbackRelease, predecessor: barrier)
  }

  func queueMovement(_ original: CGEvent) {
    let location = original.location
    let finite = location.x.isFinite && location.y.isFinite
    let action = transition(
      POINTER_GESTURE_ORDERED_DRAG_OBSERVE_MOVEMENT, when: finite)
    guard action != POINTER_GESTURE_ORDERED_DRAG_NONE else { return }
    fallbackRelease.flags = original.flags
    guard action != POINTER_GESTURE_ORDERED_DRAG_FLAGS else { return }
    fallbackRelease.location = location
    guard action == POINTER_GESTURE_ORDERED_DRAG_QUEUE else { return }
    let event = Self.copyForDelivery(original)
    enqueue { [self] in
      defer { transition(POINTER_GESTURE_ORDERED_DRAG_MOVEMENT_DRAINED) }
      if hasPostedDown { post(event) }
    }
  }

  func queueRelease(_ original: CGEvent) -> ReleaseBarrier? {
    let location = original.location
    let finite = location.x.isFinite && location.y.isFinite
    switch transition(POINTER_GESTURE_ORDERED_DRAG_RELEASE, when: finite) {
    case POINTER_GESTURE_ORDERED_DRAG_ORIGINAL:
      return queueTerminal(Self.copyForDelivery(original))
    case POINTER_GESTURE_ORDERED_DRAG_FALLBACK:
      fallbackRelease.flags = original.flags
      return queueTerminal(fallbackRelease)
    default:
      return nil
    }
  }

  func loseOwnership() -> ReleaseBarrier? {
    switch transition(
      POINTER_GESTURE_ORDERED_DRAG_LOSE_OWNERSHIP, when: predecessor?.isPending == true)
    {
    case POINTER_GESTURE_ORDERED_DRAG_FALLBACK: return queueTerminal(fallbackRelease)
    case POINTER_GESTURE_ORDERED_DRAG_PREDECESSOR: return predecessor
    default: return nil
    }
  }

  private func queueTerminal(_ release: CGEvent) -> ReleaseBarrier {
    let barrier = ReleaseBarrier()
    enqueue { [self] in
      if hasPostedDown { post(release) }
      barrier.finish()
    }
    return barrier
  }

  @discardableResult
  private func transition(_ event: Int32, when condition: Bool = false) -> Int32 {
    Int32(
      pointer_gesture_recognition_ordered_drag_transition(&state, UInt8(event), condition ? 1 : 0))
  }

  static func copyForDelivery(_ original: CGEvent) -> CGEvent {
    // We suppress the original. If copying fails, retaining its CF event still gives
    // the guaranteed queue a terminal event instead of leaving an already posted Down held.
    let event = original.copy() ?? original
    ReplayedEventMarker.mark(event)
    return event
  }
}
