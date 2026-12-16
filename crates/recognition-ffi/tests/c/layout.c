#include "pointer_gesture_recognition.h"
#include "../../../test-support/c/layout.h"
#ifdef _WIN32
#include "windows/pointer_gesture_recognition_windows.h"
#endif

int main(void) {
    CHECK_SIZE(PointerGestureRecognitionStartupView, 16);
    CHECK_SIZE(PointerGestureRecognitionPatternValidation, 8);
    CHECK_LAYOUT(PointerGestureRecognitionMatcherRegistration, 16, 8);
    CHECK_OFFSET(PointerGestureRecognitionMatcherRegistration, value, 8);
    CHECK_LAYOUT(PointerGestureRecognitionPoint, 16, 8);
    CHECK_LAYOUT(PointerGestureOrderedDragState, 1, 1);
    CHECK_LAYOUT(PointerGestureRecognitionReplayStep, 24, 8);
    CHECK_OFFSET(PointerGestureRecognitionReplayStep, point, 0);
    CHECK_OFFSET(PointerGestureRecognitionReplayStep, phase, 16);
    CHECK_LAYOUT(PointerGestureRecognitionConfig, 56, 8);
    CHECK_OFFSET(PointerGestureRecognitionConfig, maximum_points, 32);
    CHECK_OFFSET(PointerGestureRecognitionConfig, pass_empty, 44);
    CHECK_OFFSET(PointerGestureRecognitionConfig, maximum_directions, 48);
    CHECK_LAYOUT(PointerGestureRecognitionFrameView, 240, 8);
    CHECK_OFFSET(PointerGestureRecognitionFrameView, input_generation, 8);
    CHECK_OFFSET(PointerGestureRecognitionFrameView, state, 24);
    CHECK_OFFSET(PointerGestureRecognitionFrameView, session_report, 136);
    CHECK_OFFSET(PointerGestureRecognitionFrameView, deadline_ns, 232);
    CHECK_LAYOUT(PointerGestureRecognitionStateView, 112, 8);
    CHECK_OFFSET(PointerGestureRecognitionStateView, recorded, 16);
    CHECK_OFFSET(PointerGestureRecognitionStateView, trace, 32);
    CHECK_LAYOUT(PointerGestureRecognitionEffectView, 144, 8);
    CHECK_OFFSET(PointerGestureRecognitionEffectView, state, 32);
    CHECK_LAYOUT(PointerGestureRecognitionSessionReportView, 80, 8);
    CHECK_OFFSET(PointerGestureRecognitionSessionReportView, generation, 24);
    CHECK_OFFSET(PointerGestureRecognitionSessionReportView, directions, 64);

#ifdef _WIN32
    CHECK_LAYOUT(PointerGestureRecognitionWindowsError, 16, 4);
    CHECK_OFFSET(PointerGestureRecognitionWindowsError, expected, 12);
    CHECK_LAYOUT(PointerGestureRecognitionWindowsPressContext, 24, 8);
    CHECK_OFFSET(PointerGestureRecognitionWindowsPressContext, foreground_process_id, 20);
    CHECK_LAYOUT(PointerGestureRecognitionWindowsEpoch, 16, 8);
    CHECK_OFFSET(PointerGestureRecognitionWindowsEpoch, present, 8);
#endif
    return 0;
}
