use pointer_gesture_recognition::{OrderedDragEffect, OrderedDragEvent, OrderedDragState};

pub const POINTER_GESTURE_ORDERED_DRAG_MAY_START: u8 = 1;
pub const POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED: u8 = 2;
pub const POINTER_GESTURE_ORDERED_DRAG_OBSERVE_MOVEMENT: u8 = 3;
pub const POINTER_GESTURE_ORDERED_DRAG_CAN_POST: u8 = 4;
pub const POINTER_GESTURE_ORDERED_DRAG_MOVEMENT_DRAINED: u8 = 5;
pub const POINTER_GESTURE_ORDERED_DRAG_RELEASE: u8 = 6;
pub const POINTER_GESTURE_ORDERED_DRAG_LOSE_OWNERSHIP: u8 = 7;

pub const POINTER_GESTURE_ORDERED_DRAG_NONE: u8 = 0;
pub const POINTER_GESTURE_ORDERED_DRAG_YES: u8 = 1;
pub const POINTER_GESTURE_ORDERED_DRAG_FLAGS: u8 = 2;
pub const POINTER_GESTURE_ORDERED_DRAG_POSITION: u8 = 3;
pub const POINTER_GESTURE_ORDERED_DRAG_QUEUE: u8 = 4;
pub const POINTER_GESTURE_ORDERED_DRAG_ORIGINAL: u8 = 5;
pub const POINTER_GESTURE_ORDERED_DRAG_FALLBACK: u8 = 6;
pub const POINTER_GESTURE_ORDERED_DRAG_PREDECESSOR: u8 = 7;
pub const POINTER_GESTURE_ORDERED_DRAG_INVALID: u8 = 255;

/// Start with zeroed state storage for one accepted drag. Do not modify the reserved byte.
/// For OBSERVE_MOVEMENT and RELEASE, condition is 1 for finite coordinates, otherwise 0.
/// For LOSE_OWNERSHIP, condition is 1 if the predecessor release is pending, otherwise 0.
/// For every other event, pass condition 0.
///
/// MAY_START checks before recipient validation. MARK_STARTED checks again and records
/// the Down immediately before posting it. Post only if the respective result is YES.
/// For a queued movement or release, post only if CAN_POST returns YES. Always send
/// MOVEMENT_DRAINED after the queued movement finishes, including a skipped post.
///
/// For movement, FLAGS updates fallback flags, POSITION updates both flags and position,
/// and QUEUE updates both and queues the current movement. For a physical Up, ORIGINAL
/// queues that Up and FALLBACK updates fallback flags from the Up before queuing it.
/// On ownership loss, FALLBACK queues the existing fallback release and PREDECESSOR
/// indicates that the existing predecessor barrier still governs delivery.
/// Returns INVALID for a null state, invalid state byte, or unrecognized event/condition.
///
/// # Safety
/// Nonnull state must point to initialized writable storage and be exclusively accessible
/// for the call. No host callbacks run during a transition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_ordered_drag_transition(
    state: *mut OrderedDragState,
    event: u8,
    condition: u8,
) -> u8 {
    let event = match (event, condition) {
        (POINTER_GESTURE_ORDERED_DRAG_MAY_START, 0) => OrderedDragEvent::MayStart,
        (POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED, 0) => OrderedDragEvent::MarkStarted,
        (POINTER_GESTURE_ORDERED_DRAG_OBSERVE_MOVEMENT, 0 | 1) => {
            OrderedDragEvent::ObserveMovement {
                finite: condition == 1,
            }
        }
        (POINTER_GESTURE_ORDERED_DRAG_CAN_POST, 0) => OrderedDragEvent::CanPost,
        (POINTER_GESTURE_ORDERED_DRAG_MOVEMENT_DRAINED, 0) => OrderedDragEvent::MovementDrained,
        (POINTER_GESTURE_ORDERED_DRAG_RELEASE, 0 | 1) => OrderedDragEvent::Release {
            finite: condition == 1,
        },
        (POINTER_GESTURE_ORDERED_DRAG_LOSE_OWNERSHIP, 0 | 1) => OrderedDragEvent::LoseOwnership {
            predecessor_pending: condition == 1,
        },
        _ => return POINTER_GESTURE_ORDERED_DRAG_INVALID,
    };
    let Some(state) = (unsafe { state.as_mut() }).filter(|state| state.is_valid()) else {
        return POINTER_GESTURE_ORDERED_DRAG_INVALID;
    };
    match state.transition(event) {
        OrderedDragEffect::None => POINTER_GESTURE_ORDERED_DRAG_NONE,
        OrderedDragEffect::Proceed => POINTER_GESTURE_ORDERED_DRAG_YES,
        OrderedDragEffect::RefreshFlags => POINTER_GESTURE_ORDERED_DRAG_FLAGS,
        OrderedDragEffect::RefreshPosition => POINTER_GESTURE_ORDERED_DRAG_POSITION,
        OrderedDragEffect::QueueMovement => POINTER_GESTURE_ORDERED_DRAG_QUEUE,
        OrderedDragEffect::QueueOriginalRelease => POINTER_GESTURE_ORDERED_DRAG_ORIGINAL,
        OrderedDragEffect::QueueFallbackRelease => POINTER_GESTURE_ORDERED_DRAG_FALLBACK,
        OrderedDragEffect::KeepPredecessor => POINTER_GESTURE_ORDERED_DRAG_PREDECESSOR,
    }
}
