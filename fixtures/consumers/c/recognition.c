#ifdef _WIN32
#include "pointer_gesture_recognition.h"
#else
#include <CPointerGestureRecognition/pointer_gesture_recognition.h>
#endif
#include <assert.h>
#include <stdio.h>

#ifdef __APPLE__
struct SnapshotExpectation {
    uint32_t recording;
    unsigned calls;
};

static void check_idle_snapshot(void *context, const PointerGestureMacosRecognizerUpdate *update) {
    struct SnapshotExpectation *expected = context;
    ++expected->calls;
    assert(update->kind == 0 && update->lifecycle == 0 && update->start_failed == 0);
    assert(update->state.ready == 0 && update->state.capturing == 0);
    assert(update->state.recording == expected->recording);
    assert(update->session_report.present == 0);
}

static void expect_idle(PointerGestureMacosRecognizer *recognizer, uint32_t recording) {
    struct SnapshotExpectation expected = {.recording = recording};
    assert(pointer_gesture_recognition_macos_recognizer_snapshot(
               recognizer, check_idle_snapshot, &expected) == 1);
    assert(expected.calls == 1);
}

static void release_recognizer_context(void *context) {
    unsigned *releases = context;
    ++*releases;
}

struct StartInterruption {
    PointerGestureMacosRecognizer *recognizer;
    unsigned updates;
};

static void stop_during_start(void *context, const PointerGestureMacosRecognizerUpdate *update) {
    enum { IDLE = 0, STARTING = 1, START = 1, STOP = 2 };
    struct StartInterruption *fixture = context;
    assert(update->kind == 0 && update->start_failed == 0 && update->state.ready == 0);
    switch (++fixture->updates) {
    case 1:
    case 3:
        assert(update->lifecycle == STARTING);
        assert(pointer_gesture_recognition_macos_recognizer_command(fixture->recognizer, STOP, 0) ==
               1);
        break;
    case 2:
        assert(update->lifecycle == IDLE);
        assert(pointer_gesture_recognition_macos_recognizer_command(fixture->recognizer, START, 0) ==
               1);
        assert(fixture->updates == 2);
        break;
    case 4:
        assert(update->lifecycle == IDLE);
        break;
    default:
        assert(0 && "Stopped startup must not install a tap or publish a late completion");
    }
}

static void check_macos_recognizer(void) {
    enum { START = 1, STOP = 2, RECORDING = 5 };
    enum { TUNING_UNCHANGED = 0, TUNING_UPDATED = 1, TUNING_INVALID = 2 };
    const PointerGestureRecognitionConfig config = {
        .start_distance = POINTER_GESTURE_RECOGNITION_DEFAULT_START_DISTANCE,
        .change_distance = POINTER_GESTURE_RECOGNITION_DEFAULT_CHANGE_DISTANCE,
        .maximum_points = POINTER_GESTURE_RECOGNITION_DEFAULT_MAXIMUM_POINTS,
        .maximum_directions = POINTER_GESTURE_RECOGNITION_DEFAULT_MAXIMUM_DIRECTIONS,
        .button = 1,
    };
    const PointerGestureMacosRecognizerCallbacks callbacks = {
        .release_context = release_recognizer_context,
    };
    unsigned releases = 0;
    const double original_delay = 0.25;
    double delay = original_delay;

    PointerGestureRecognitionConfig invalid = config;
    invalid.maximum_points = 0;
    assert(pointer_gesture_recognition_macos_recognizer_create(
               invalid, &delay, 1, callbacks, &releases) == NULL);
    assert(releases == 0);

    /* Exercise the native recognizer through its C framework without starting an event tap. */
    PointerGestureMacosRecognizer *recognizer = pointer_gesture_recognition_macos_recognizer_create(
        config, &delay, 1, callbacks, &releases);
    assert(recognizer != NULL && releases == 0);
    expect_idle(recognizer, 0);

    PointerGestureRecognitionConfig changed = config;
    changed.start_distance += 1;
    delay = -1;
    assert(pointer_gesture_recognition_macos_recognizer_tune(recognizer, changed, &delay, 1) ==
           TUNING_INVALID);
    assert(pointer_gesture_recognition_macos_recognizer_tune(
               recognizer, config, &original_delay, 1) == TUNING_UNCHANGED);
    assert(pointer_gesture_recognition_macos_recognizer_tune(
               recognizer, changed, &original_delay, 1) == TUNING_UPDATED);
    assert(pointer_gesture_recognition_macos_recognizer_command(recognizer, RECORDING, 1) == 1);
    assert(pointer_gesture_recognition_macos_recognizer_command(recognizer, RECORDING, 2) == 0);
    expect_idle(recognizer, 1);
    assert(pointer_gesture_recognition_macos_recognizer_command(recognizer, RECORDING, 0) == 1);
    assert(pointer_gesture_recognition_macos_recognizer_command(recognizer, STOP, 0) == 0);
    expect_idle(recognizer, 0);
    assert(releases == 0);
    pointer_gesture_recognition_macos_recognizer_destroy(recognizer);
    assert(releases == 1);

    // Stop the request from its starting callback before any tap is installed.
    struct StartInterruption interrupted = {0};
    interrupted.recognizer = pointer_gesture_recognition_macos_recognizer_create(
        config, NULL, 0, (PointerGestureMacosRecognizerCallbacks){.observe = stop_during_start},
        &interrupted);
    assert(interrupted.recognizer != NULL);
    assert(pointer_gesture_recognition_macos_recognizer_command(interrupted.recognizer, START, 0) ==
           1);
    assert(interrupted.updates == 4);
    expect_idle(interrupted.recognizer, 0);
    pointer_gesture_recognition_macos_recognizer_destroy(interrupted.recognizer);
}
#endif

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
#ifdef __APPLE__
    check_macos_recognizer();
    puts("Standalone installed C PointerGestureRecognition consumer passed inactive macOS "
         "recognizer lifecycle and ownership.");
#endif
    return 0;
}
