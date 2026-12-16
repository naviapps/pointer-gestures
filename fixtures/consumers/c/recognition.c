#ifdef _WIN32
#include "pointer_gesture_recognition.h"
#else
#include <CPointerGestureRecognition/pointer_gesture_recognition.h>
#endif
#include <assert.h>
#include <stdio.h>

int main(void) {
    _Static_assert(POINTER_GESTURE_RECOGNITION_ABI_VERSION == 15U,
                   "The installed recognition header must declare ABI 15");
    assert(pointer_gesture_recognition_abi_version() == POINTER_GESTURE_RECOGNITION_ABI_VERSION);
    PointerGestureRecognitionPoint point = {4, 2};
    PointerGestureRecognitionReplayStep replay[2];
    assert(pointer_gesture_recognition_replay_plan(2, &point, 1, replay, 2) == 2);
    assert(replay[0].phase == 1 && replay[0].point.x == point.x);
    assert(replay[1].phase == 3 && replay[1].point.y == point.y);

    PointerGestureOrderedDragState drag = {0};
    assert(pointer_gesture_recognition_ordered_drag_transition(
               &drag, POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED, 0) ==
           POINTER_GESTURE_ORDERED_DRAG_YES);
    assert(pointer_gesture_recognition_ordered_drag_transition(
               &drag, POINTER_GESTURE_ORDERED_DRAG_OBSERVE_MOVEMENT, 1) ==
           POINTER_GESTURE_ORDERED_DRAG_QUEUE);
    assert(pointer_gesture_recognition_ordered_drag_transition(
               &drag, POINTER_GESTURE_ORDERED_DRAG_LOSE_OWNERSHIP, 0) ==
           POINTER_GESTURE_ORDERED_DRAG_FALLBACK);

    enum { UP = 1, DOWN = 2, RIGHT = 4 };
    uint32_t supplied[] = {RIGHT, DOWN};
    const uint32_t exact[] = {RIGHT, DOWN};
    const size_t count = sizeof exact / sizeof exact[0];

    PointerGestureRecognitionMatcher *matcher = pointer_gesture_recognition_matcher_create();
    assert(matcher != NULL);
    const PointerGestureRecognitionMatcherRegistration registered =
        pointer_gesture_recognition_matcher_register(matcher, supplied, count, 0, 0);
    assert(registered.validation.code == 0 && registered.validation.index == UINT32_MAX);
    assert(registered.value == 0);
    supplied[1] = UP;

    PointerGestureRecognitionMatcher *snapshot = pointer_gesture_recognition_matcher_clone(matcher);
    assert(snapshot != NULL);
    const PointerGestureRecognitionMatcherRegistration retained =
        pointer_gesture_recognition_matcher_register(matcher, exact, count, UINT64_MAX, 1);
    assert(retained.validation.code == 0 && retained.value == 0);
    const PointerGestureRecognitionMatcherRegistration replaced =
        pointer_gesture_recognition_matcher_register(matcher, exact, count, UINT64_MAX, 0);
    assert(replaced.validation.code == 0 && replaced.value == UINT64_MAX);
    assert(pointer_gesture_recognition_matcher_match(matcher, exact, count).value == UINT64_MAX);
    pointer_gesture_recognition_matcher_destroy(matcher);

    const PointerGestureRecognitionLookup matched =
        pointer_gesture_recognition_matcher_match(snapshot, exact, count);
    const PointerGestureRecognitionLookup prefix =
        pointer_gesture_recognition_matcher_match(snapshot, exact, count - 1);
    const PointerGestureRecognitionLookup changed =
        pointer_gesture_recognition_matcher_match(snapshot, supplied, count);
    pointer_gesture_recognition_matcher_destroy(snapshot);

    assert(matched.present == 1 && matched.value == 0);
    assert(prefix.present == 0 && changed.present == 0);
    puts("Standalone installed C PointerGestureRecognition consumer passed exact matcher "
         "ownership.");
    return 0;
}
