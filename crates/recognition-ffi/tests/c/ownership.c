#include "pointer_gesture_recognition.h"
#ifdef _WIN32
#include "windows/pointer_gesture_recognition_windows.h"
#endif
#include <assert.h>
#include <float.h>
#include <math.h>
#include <stdio.h>

static PointerGestureRecognitionConfig config(void) {
    return (PointerGestureRecognitionConfig){.start_distance = 10,
                                             .change_distance = 25,
                                             .maximum_points = 4,
                                             .maximum_directions = 128,
                                             .button = 1};
}
static PointerGestureRecognitionFrame *step(PointerGestureRecognitionEngine *engine, uint32_t kind,
                                            double x, double y) {
    return pointer_gesture_recognition_engine_step(
        engine, (PointerGestureRecognitionEvent){.kind = kind, .button = 1, .x = x, .y = y});
}
/* Stop returns owned recovery before memory-only destruction. */
static PointerGestureRecognitionFrame *stop_and_destroy(PointerGestureRecognitionEngine *engine,
                                                        uint64_t now) {
    PointerGestureRecognitionFrame *frame = pointer_gesture_recognition_engine_step(
        engine, (PointerGestureRecognitionEvent){.kind = 5, .now_ns = now});
    pointer_gesture_recognition_engine_destroy(engine);
    return frame;
}

static void check_ordered_drag_storage(void) {
    PointerGestureOrderedDragState state = {0};
    assert(pointer_gesture_recognition_ordered_drag_transition(
               NULL, POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED, 0) ==
           POINTER_GESTURE_ORDERED_DRAG_INVALID);
    assert(pointer_gesture_recognition_ordered_drag_transition(&state, UINT8_MAX, 0) ==
           POINTER_GESTURE_ORDERED_DRAG_INVALID);
    assert(pointer_gesture_recognition_ordered_drag_transition(
               &state, POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED, 1) ==
           POINTER_GESTURE_ORDERED_DRAG_INVALID);
    assert(pointer_gesture_recognition_ordered_drag_transition(
               &state, POINTER_GESTURE_ORDERED_DRAG_RELEASE, 2) ==
           POINTER_GESTURE_ORDERED_DRAG_INVALID);
    assert(state.reserved == 0);
    state.reserved = UINT8_MAX;
    assert(pointer_gesture_recognition_ordered_drag_transition(
               &state, POINTER_GESTURE_ORDERED_DRAG_MARK_STARTED, 0) ==
           POINTER_GESTURE_ORDERED_DRAG_INVALID);
    assert(state.reserved == UINT8_MAX);
}

static void check_matcher_batch_ranges(void) {
    PointerGestureRecognitionMatcher *matcher = pointer_gesture_recognition_matcher_create();
    assert(matcher != NULL);
    uint32_t directions[] = {1, 4, 4};
    PointerGestureRecognitionMatcherEdit edits[] = {
        {.offset = 0, .count = 1, .kind = 1, .value = 0},
        {.offset = SIZE_MAX, .count = 1, .kind = 1, .value = 1},
        {.offset = 2, .count = 2, .kind = 1, .value = 2},
        {.offset = 1, .count = 2, .kind = 1, .value = 3},
        {.offset = 1, .count = 1, .kind = 9, .value = 4},
        {.offset = 1, .count = 1, .kind = 1, .value = UINT64_MAX}};
    const size_t count = sizeof edits / sizeof edits[0];
    PointerGestureRecognitionMatcherEditResult results[6];
    assert(pointer_gesture_recognition_matcher_apply(matcher, NULL, 0, NULL, 0, NULL));
    assert(!pointer_gesture_recognition_matcher_apply(matcher, directions, 3, edits, count, NULL));
    assert(!pointer_gesture_recognition_matcher_apply(matcher, directions, 3, edits, SIZE_MAX,
                                                      results));
    assert(!pointer_gesture_recognition_matcher_apply(matcher, directions, SIZE_MAX, edits, count,
                                                      results));
    assert(pointer_gesture_recognition_matcher_is_empty(matcher));

    assert(pointer_gesture_recognition_matcher_apply(matcher, directions, 3, edits, count,
                                                     results));
    assert(results[0].validation.code == 0 && results[0].entry.present && results[0].entry.value == 0);
    assert(results[1].validation.code == 5 && !results[1].entry.present);
    assert(results[2].validation.code == 5 && !results[2].entry.present);
    assert(results[3].validation.code == 3 && results[3].validation.index == 1);
    assert(results[4].validation.code == 6 && !results[4].entry.present);
    assert(results[5].validation.code == 0 && results[5].entry.present &&
           results[5].entry.value == UINT64_MAX);
    assert(pointer_gesture_recognition_matcher_match(matcher, directions, 1).value == 0);
    assert(pointer_gesture_recognition_matcher_match(matcher, directions + 1, 1).value == UINT64_MAX);
    pointer_gesture_recognition_matcher_destroy(matcher);
}

int main(void) {
    assert(pointer_gesture_recognition_abi_version() == POINTER_GESTURE_RECOGNITION_ABI_VERSION);
    check_ordered_drag_storage();
    check_matcher_batch_ranges();
#ifdef _WIN32
    PointerGestureRecognitionWindowsError windows_error = {0};
    assert(pointer_gesture_recognition_windows_abi_version() ==
           POINTER_GESTURE_RECOGNITION_WINDOWS_ABI_VERSION);
    assert(pointer_gesture_recognition_windows_start_with_context(config(), NULL, 0,
                                                                  &windows_error) == NULL);
    assert(windows_error.kind == 1);
    assert(pointer_gesture_recognition_windows_select_context(NULL, NULL, 0, 0, 0) == 0);
#endif
    assert(!pointer_gesture_recognition_validate_direction_limit(0) &&
           !pointer_gesture_recognition_validate_direction_limit(4097));
    assert(pointer_gesture_recognition_validate_direction_limit(1) &&
           pointer_gesture_recognition_validate_direction_limit(4096));
    PointerGestureRecognitionMovement extreme =
        pointer_gesture_recognition_movement(-DBL_MAX, -DBL_MAX, DBL_MAX, DBL_MAX / 2);
    assert(extreme.valid && extreme.direction == 4 && extreme.maximum_axis_delta == INFINITY);
    assert(pointer_gesture_recognition_duration_nanoseconds(0.0000000001) == 1);
    assert(pointer_gesture_recognition_elapsed_nanoseconds(2, 500000000000000000LL) ==
           2500000000ULL);
    assert(pointer_gesture_recognition_elapsed_nanoseconds(INT64_MAX, 0) == UINT64_MAX);
    assert(pointer_gesture_recognition_validate_tuning(1, 2, 0, 0, 0, 256) == 0);
    assert(pointer_gesture_recognition_validate_tuning(1, 2, 0, 0, 1, 256) == 3);
    PointerGestureRecognitionEngine *policy_engine =
        pointer_gesture_recognition_engine_create(config());
    PointerGestureRecognitionFrame *started = step(policy_engine, 6, 0, 0);
    PointerGestureRecognitionSessionReportView no_report =
        pointer_gesture_recognition_frame_view(started).session_report;
    assert(no_report.present == 0 && no_report.generation == 0);
    assert(no_report.directions.count == 0 && no_report.directions.data == NULL);
    pointer_gesture_recognition_frame_destroy(started);
    PointerGestureRecognitionEvent press = {
        .kind = POINTER_GESTURE_RECOGNITION_PRESS_WITH_POLICY, .button = 1, .value = 4};
    assert(pointer_gesture_recognition_engine_step(policy_engine, press) == NULL);
    press.value = 2;
    PointerGestureRecognitionFrame *denied =
        pointer_gesture_recognition_engine_step(policy_engine, press);
    assert(pointer_gesture_recognition_frame_view(denied).state.failure == 1);
    pointer_gesture_recognition_frame_destroy(denied);
    press.value = 3;
    PointerGestureRecognitionFrame *admitted =
        pointer_gesture_recognition_engine_step(policy_engine, press);
    assert(pointer_gesture_recognition_frame_view(admitted).disposition == 1);
    pointer_gesture_recognition_frame_destroy(admitted);
    pointer_gesture_recognition_frame_destroy(stop_and_destroy(policy_engine, 0));
    /* C callers may release or mutate their delay buffers after installation. */
    double delays[] = {0, 0.5};
    assert(pointer_gesture_recognition_validate_retry_delays(delays, 2) == SIZE_MAX);
    PointerGestureRecognitionStartup *startup = pointer_gesture_recognition_startup_create();
    assert(pointer_gesture_recognition_startup_set_delays(startup, delays, 2) == 1);
    delays[0] = NAN;
    assert(pointer_gesture_recognition_validate_retry_delays(delays, 2) == 0);
    assert(pointer_gesture_recognition_startup_request(startup, 1, 0) == 1);
    uint64_t revision = pointer_gesture_recognition_startup_view(startup).revision;
    assert(pointer_gesture_recognition_startup_request(startup, 6, revision) == 1);
    PointerGestureRecognitionStartupView retrying =
        pointer_gesture_recognition_startup_view(startup);
    assert(retrying.revision == revision && retrying.lifecycle == 3 && retrying.requested);
    uint64_t delay = UINT64_MAX;
    assert(pointer_gesture_recognition_startup_next_delay(startup, &delay) == 1 && delay == 0);
    pointer_gesture_recognition_startup_destroy(startup);
    pointer_gesture_recognition_startup_destroy(NULL);
    /* A rejected replay must leave the caller's buffer untouched. */
    PointerGestureRecognitionPoint path[] = {{0, 1}, {2, 3}};
    PointerGestureRecognitionReplayStep steps[POINTER_GESTURE_RECOGNITION_MAX_REPLAY_STEPS] = {
        {.point = {99, 99}, .phase = 99}, {.point = {98, 98}, .phase = 98}};
    assert(pointer_gesture_recognition_replay_plan(2, path, 2, steps, 2) == 0);
    assert(pointer_gesture_recognition_replay_plan(0, path, 2, steps, 3) == 0);
    assert(pointer_gesture_recognition_replay_plan(2, NULL, 2, steps, 3) == 0);
    assert(pointer_gesture_recognition_replay_plan(2, path, SIZE_MAX, steps, 3) == 0);
    assert(pointer_gesture_recognition_replay_plan(2, path, 2, NULL, 3) == 0);
    assert(pointer_gesture_recognition_replay_plan(3, path, 2, steps, 3) == 0);
    path[1].x = NAN;
    assert(pointer_gesture_recognition_replay_plan(2, path, 2, steps, 3) == 0);
    assert(steps[0].point.x == 99 && steps[0].phase == 99);
    assert(steps[1].point.x == 98 && steps[1].phase == 98);
    path[1].x = 2;
    assert(pointer_gesture_recognition_replay_plan(2, path, 2, steps, 3) == 3);
    assert(steps[0].phase == 1 && steps[0].point.x == 0 && steps[0].point.y == 1);
    assert(steps[1].phase == 2 && steps[1].point.x == 2 && steps[1].point.y == 3);
    assert(steps[2].phase == 3 && steps[2].point.x == 2 && steps[2].point.y == 3);
    PointerGestureRecognitionConfig invalid = config();
    invalid.start_distance = NAN;
    assert(pointer_gesture_recognition_engine_create(invalid) == NULL);
    invalid = config();
    invalid.maximum_points = 0;
    assert(pointer_gesture_recognition_engine_create(invalid) == NULL);
    invalid = config();
    invalid.maximum_directions = 0;
    assert(pointer_gesture_recognition_engine_create(invalid) == NULL);

    PointerGestureRecognitionEngine *engine = pointer_gesture_recognition_engine_create(config());
    assert(engine != NULL);
    PointerGestureRecognitionMatcher *matcher = pointer_gesture_recognition_matcher_create();
    uint32_t pattern[128];
    for (size_t i = 0; i < 128; i++)
        pattern[i] = i % 2 == 0 ? 4 : 2;
    assert(pointer_gesture_recognition_matcher_register(matcher, pattern, 128, 999, 0)
               .validation.code == 0);
    assert(pointer_gesture_recognition_matcher_register(matcher, NULL, 0, 1, 1)
               .validation.code != 0);
    uint32_t repeated[] = {4, 4};
    assert(pointer_gesture_recognition_matcher_register(matcher, repeated, 2, 1, 1)
               .validation.code != 0);
    PointerGestureRecognitionPatternValidation empty =
        pointer_gesture_recognition_pattern_validate(NULL, 0);
    assert(empty.code == 1 && empty.index == UINT32_MAX);
    assert(pointer_gesture_recognition_pattern_validate(NULL, 1).code == 5);
    assert(pointer_gesture_recognition_pattern_validate(NULL, SIZE_MAX).code == 2);
    uint32_t duplicate[] = {1, 2, 2};
    PointerGestureRecognitionPatternValidation repeated_error =
        pointer_gesture_recognition_pattern_validate(duplicate, 3);
    assert(repeated_error.code == 3 && repeated_error.index == 2);
    uint32_t bad[] = {4, 4, 9};
    PointerGestureRecognitionPatternValidation invalid_direction =
        pointer_gesture_recognition_matcher_register(matcher, bad, 3, 1, 1).validation;
    assert(invalid_direction.code == 4 && invalid_direction.index == 2);
    pointer_gesture_recognition_engine_use_matcher(engine, matcher);
    pointer_gesture_recognition_frame_destroy(step(engine, 6, 0, 0));
    pointer_gesture_recognition_frame_destroy(step(engine, 1, 0, 0));
    PointerGestureRecognitionFrame *held = step(engine, 2, 30, 0);
    PointerGestureRecognitionTraceView borrowed =
        pointer_gesture_recognition_frame_view(held).state.trace;
    assert(borrowed.directions.count == 1 && borrowed.directions.data[0] == 4);
    assert(borrowed.endpoints.count == 2 && borrowed.endpoints.data[1].x == 30);
    PointerGestureRecognitionEffectView visible = pointer_gesture_recognition_frame_effect(held, 0);
    assert(visible.kind == 6 && visible.state.trace.visible == 1);
    assert(visible.state.trace.endpoints.data[1].x == 30);
    assert(visible.state.trace.directions.data == borrowed.directions.data);
    assert(visible.state.trace.endpoints.data == borrowed.endpoints.data);
    PointerGestureRecognitionTraceSnapshot saved_publication =
        pointer_gesture_recognition_frame_copy_trace(held, 0);
    PointerGestureRecognitionTraceSnapshot saved_final =
        pointer_gesture_recognition_frame_copy_trace(
            held, pointer_gesture_recognition_frame_view(held).effect_count);
    assert(saved_publication.owner && saved_final.owner);
    assert(saved_final.view.directions.data == borrowed.directions.data);
    assert(saved_final.view.endpoints.data == borrowed.endpoints.data);
    /* The active input retains its old matcher even after replacing a duplicate rule. */
    PointerGestureRecognitionMatcherEdit active_edits[] = {
        {.count = 128, .kind = 1, .value = 1000}, {.count = 128, .kind = 0},
        {.count = 128, .kind = 1, .value = 1000}, {.count = 128, .kind = 0}};
    PointerGestureRecognitionMatcherEditResult active_results[4];
    assert(pointer_gesture_recognition_matcher_apply(matcher, pattern, 128, active_edits, 4,
                                                     active_results));
    assert(active_results[0].entry.present && active_results[0].entry.value == 999);
    assert(active_results[1].entry.present && active_results[1].entry.value == 999);
    assert(active_results[2].entry.present && active_results[2].entry.value == 1000);
    assert(active_results[3].entry.present && active_results[3].entry.value == 1000);
    assert(!pointer_gesture_recognition_matcher_remove(matcher, pattern, 128).present);
    pointer_gesture_recognition_matcher_clear(matcher);
    assert(pointer_gesture_recognition_matcher_is_empty(matcher));
    pointer_gesture_recognition_engine_use_matcher(engine, matcher);
    pointer_gesture_recognition_matcher_destroy(matcher);
    pattern[0] = 1; /* Registration must have copied the caller's pattern. */
    double x = 30, y = 0;
    for (size_t i = 1; i < 128; i++) {
        if (i % 2 == 0)
            x += 30;
        else
            y += 30;
        pointer_gesture_recognition_frame_destroy(step(engine, 2, x, y));
    }
    PointerGestureRecognitionFrame *completed = step(engine, 3, x, y);
    PointerGestureRecognitionFrameView completion =
        pointer_gesture_recognition_frame_view(completed);
    PointerGestureRecognitionSessionReportView report = completion.session_report;
    assert(report.present && report.outcome == 1 && report.captured && !report.recording);
    assert(report.point_count == 130 && report.directions.count == 128);
    assert(report.generation != 0 && report.rejected_direction == 0);
    assert(completion.state.recorded.count == 128 && completion.effect_count >= 3);
    size_t release_index = completion.effect_count - 2;
    PointerGestureRecognitionEffectView hidden =
        pointer_gesture_recognition_frame_effect(completed, release_index - 1);
    assert(hidden.kind == 6 && hidden.state.trace.visible == 0);
    assert(pointer_gesture_recognition_frame_effect(completed, release_index).kind == 4);
    PointerGestureRecognitionEffectView match =
        pointer_gesture_recognition_frame_effect(completed, release_index + 1);
    assert(match.kind == 5 && match.match_value == 999 && match.points.count == 0);
    PointerGestureRecognitionEffectView absent =
        pointer_gesture_recognition_frame_effect(completed, completion.effect_count);
    assert(absent.kind == 0 && absent.points.count == 0 && absent.points.data == NULL);
    assert(absent.state.recorded.count == 0 && absent.state.recorded.data == NULL);
    assert(absent.state.trace.visible == 0 && absent.state.trace.tail_present == 0);
    assert(absent.state.trace.tail.x == 0.0 && absent.state.trace.tail.y == 0.0);
    assert(absent.state.trace.raw.count == 0 && absent.state.trace.raw.data == NULL);
    pointer_gesture_recognition_frame_destroy(stop_and_destroy(engine, 0));
    /* Sanitized C reads check the borrowed views after later steps AND engine destruction. */
    assert(borrowed.directions.data[0] == 4 && borrowed.endpoints.data[1].x == 30);
    assert(visible.state.trace.endpoints.data[1].x == 30 &&
           visible.state.trace.directions.data[0] == 4);
    assert(completion.state.recorded.data[127] == 2 &&
           pointer_gesture_recognition_frame_effect(completed, release_index + 1).match_value ==
               999);
    assert(report.directions.data[127] == 2);
    pointer_gesture_recognition_frame_destroy(completed);
    pointer_gesture_recognition_frame_destroy(held);
    assert(pointer_gesture_recognition_trace_equals(saved_publication.owner, saved_final.owner));
    pointer_gesture_recognition_trace_destroy(saved_publication.owner);
    assert(saved_final.view.visible && saved_final.view.raw.count > 0);
    assert(saved_final.view.directions.data[0] == 4 && saved_final.view.endpoints.data[1].x == 30);
    pointer_gesture_recognition_trace_destroy(saved_final.owner);

    for (int active = 0; active < 2; active++) {
        engine = pointer_gesture_recognition_engine_create(config());
        uint32_t right = 4;
        matcher = pointer_gesture_recognition_matcher_create();
        assert(pointer_gesture_recognition_matcher_register(matcher, &right, 1, 1, 0)
                   .validation.code == 0);
        pointer_gesture_recognition_engine_use_matcher(engine, matcher);
        pointer_gesture_recognition_matcher_destroy(matcher);
        pointer_gesture_recognition_frame_destroy(step(engine, 6, 0, 0));
        pointer_gesture_recognition_frame_destroy(step(engine, 1, 0, 0));
        if (active)
            pointer_gesture_recognition_frame_destroy(step(engine, 2, 25, 0));
        PointerGestureRecognitionFrame *closing = stop_and_destroy(engine, 0);
        PointerGestureRecognitionFrameView closed = pointer_gesture_recognition_frame_view(closing);
        assert(closed.state.ready == 0 && closed.stage == 0 &&
               closed.effect_count == (active ? 2u : 1u));
        PointerGestureRecognitionEffectView replay =
            pointer_gesture_recognition_frame_effect(closing, 0);
        assert(replay.kind == (active ? 4u : 1u) && replay.button == 1 && replay.points.count == 1);
        assert(replay.points.data[0].x == (active ? 25.0 : 0.0));
        pointer_gesture_recognition_frame_destroy(closing);
    }
    /* Malformed terminal coordinates cannot retain input or leak into recovery. */
    for (int active = 0; active < 2; active++) {
        engine = pointer_gesture_recognition_engine_create(config());
        pointer_gesture_recognition_frame_destroy(step(engine, 6, 0, 0));
        pointer_gesture_recognition_frame_destroy(pointer_gesture_recognition_engine_step(
            engine, (PointerGestureRecognitionEvent){.kind = 7, .value = 1}));
        pointer_gesture_recognition_frame_destroy(step(engine, 1, 10, 10));
        if (active)
            pointer_gesture_recognition_frame_destroy(step(engine, 2, 40, 10));
        PointerGestureRecognitionFrame *ended = step(engine, 3, NAN, INFINITY);
        PointerGestureRecognitionFrameView end = pointer_gesture_recognition_frame_view(ended);
        assert(end.disposition == 1 && end.stage == 0 && end.input_generation == 0);
        assert(end.state.trace.visible == 0 && end.discard_visible == 1 && end.deadline_present == 0);
        assert(end.effect_count == (active ? 2u : 1u));
        PointerGestureRecognitionEffectView recovery =
            pointer_gesture_recognition_frame_effect(ended, 0);
        assert(recovery.kind == (active ? 4u : 1u));
        assert(recovery.points.count == 1 && recovery.points.data[0].x == (active ? 40 : 10));
        assert(recovery.points.data[0].y == 10);
        PointerGestureRecognitionFrame *late = step(engine, 3, 80, 10);
        assert(pointer_gesture_recognition_frame_view(late).effect_count == 0);
        pointer_gesture_recognition_frame_destroy(late);
        pointer_gesture_recognition_frame_destroy(stop_and_destroy(engine, 0));
        /* Recovery views retain their finite data after the engine has closed. */
        assert(isfinite(recovery.points.data[0].x) && isfinite(recovery.points.data[0].y));
        pointer_gesture_recognition_frame_destroy(ended);
    }
    /* Memory-only destruction also preserves independently owned active frames. */
    engine = pointer_gesture_recognition_engine_create(config());
    pointer_gesture_recognition_frame_destroy(step(engine, 6, 0, 0));
    pointer_gesture_recognition_frame_destroy(pointer_gesture_recognition_engine_step(
        engine, (PointerGestureRecognitionEvent){.kind = 7, .value = 1}));
    pointer_gesture_recognition_frame_destroy(step(engine, 1, 0, 0));
    PointerGestureRecognitionFrame *retained = step(engine, 2, 40, 0);
    PointerGestureRecognitionFrameView retained_view =
        pointer_gesture_recognition_frame_view(retained);
    pointer_gesture_recognition_engine_destroy(engine);
    assert(retained_view.stage == 2 && retained_view.state.trace.visible &&
           retained_view.state.trace.directions.data[0] == 4);
    assert(retained_view.state.trace.endpoints.count == 2 &&
           retained_view.state.trace.endpoints.data[1].x == 40);
    pointer_gesture_recognition_frame_destroy(retained);

    matcher = pointer_gesture_recognition_matcher_create();
    uint32_t down_right[] = {2, 4};
    PointerGestureRecognitionMatcherRegistration registration =
        pointer_gesture_recognition_matcher_register(matcher, down_right, 2, UINT64_MAX, 1);
    assert(registration.validation.code == 0 && registration.value == UINT64_MAX);
    PointerGestureRecognitionMatcher *captured = pointer_gesture_recognition_matcher_clone(matcher);
    assert(pointer_gesture_recognition_matcher_is_empty(captured) == 0);
    registration = pointer_gesture_recognition_matcher_register(matcher, down_right, 2, 0, 1);
    assert(registration.validation.code == 0 && registration.value == UINT64_MAX);
    assert(pointer_gesture_recognition_matcher_match(matcher, down_right, 2).value == UINT64_MAX);
    registration = pointer_gesture_recognition_matcher_register(matcher, down_right, 2, 0, 0);
    assert(registration.validation.code == 0 && registration.value == 0);
    assert(pointer_gesture_recognition_matcher_match(matcher, down_right, 2).present == 1);
    assert(pointer_gesture_recognition_matcher_match(matcher, down_right, 2).value == 0);
    assert(pointer_gesture_recognition_matcher_remove(matcher, down_right, 2).present);
    assert(!pointer_gesture_recognition_matcher_remove(matcher, NULL, 0).present);
    assert(!pointer_gesture_recognition_matcher_remove(matcher, bad, 3).present);
    pointer_gesture_recognition_matcher_clear(matcher);
    pointer_gesture_recognition_matcher_destroy(matcher);
    assert(pointer_gesture_recognition_matcher_match(captured, down_right, 2).value == UINT64_MAX);
    pointer_gesture_recognition_matcher_destroy(captured);
    engine = pointer_gesture_recognition_engine_create(config());
    pointer_gesture_recognition_frame_destroy(step(engine, 6, 0, 0));
    pointer_gesture_recognition_frame_destroy(step(engine, 1, 0, 0));
    /* Invalid protocol input is rejected without advancing time or mutating input. */
    assert(step(engine, 99, NAN, NAN) == NULL);
    PointerGestureRecognitionFrame *snapshot = step(engine, 9, NAN, NAN);
    assert(pointer_gesture_recognition_frame_view(snapshot).stage == 1);
    pointer_gesture_recognition_frame_destroy(snapshot);
    /* Unused coordinates cannot suppress a control event's input recovery. */
    PointerGestureRecognitionFrame *replaced =
        step(engine, POINTER_GESTURE_RECOGNITION_PREPARE_REPLACEMENT_PRESS, NAN, NAN);
    PointerGestureRecognitionFrameView replacement = pointer_gesture_recognition_frame_view(replaced);
    assert(replacement.disposition == 2 && replacement.session_report.outcome == 8);
    assert(pointer_gesture_recognition_frame_effect(replaced, 0).kind == 1);
    pointer_gesture_recognition_frame_destroy(replaced);
    PointerGestureRecognitionConfig tuning = config();
    assert(pointer_gesture_recognition_engine_update_tuning(engine, tuning, 10, 0) == 0);
    tuning.button = 0;
    assert(pointer_gesture_recognition_engine_update_tuning(engine, tuning, 10, 0) == 2);
    tuning = config();
    tuning.change_distance = 30;
    assert(pointer_gesture_recognition_engine_update_tuning(engine, tuning, 10, 0) == 1);
    pointer_gesture_recognition_frame_destroy(stop_and_destroy(engine, 10));
    pointer_gesture_recognition_engine_destroy(NULL);
    pointer_gesture_recognition_matcher_destroy(NULL);
    pointer_gesture_recognition_frame_destroy(NULL);
    puts("{\"ownedFramesSurviveEngineDestruction\":true,\"matcherSnapshotAndInputCopy\":true,"
         "\"orderedEffects\":true,\"stopReplay\":true}");
}
