#ifdef _WIN32
#include "pointer_gesture_rendering.h"
#else
#include <CPointerGestureRendering/pointer_gesture_rendering.h>
#endif
#include <assert.h>
#include <stdio.h>

#ifdef __APPLE__
struct OverlayContext {
    unsigned style_requests;
    unsigned releases;
};

static PointerGestureMacosOverlayStyle overlay_style(void *context,
                                                     int64_t maximum_frames_per_second) {
    struct OverlayContext *state = context;
    ++state->style_requests;
    (void)maximum_frames_per_second;
    return (PointerGestureMacosOverlayStyle){
        .red = 0.25,
        .green = 0.5,
        .blue = 0.75,
        .alpha = 1.0,
        .line_width = 3.0,
        .corner_radius_scale = 1.0,
        .interval_seconds = 1.0 / 60.0,
        .maximum_point_lag = 8.0,
    };
}

static void release_overlay_context(void *context) {
    struct OverlayContext *state = context;
    ++state->releases;
}

static void check_macos_overlay(const uint32_t *directions,
                                const PointerGestureRenderingPoint *points) {
    enum { REFRESH = 2 };
    struct OverlayContext state = {0};
    assert(pointer_gesture_rendering_macos_overlay_create(NULL, &state, release_overlay_context) ==
           NULL);
    assert(state.releases == 0);

    /* Construction stays inactive so this installed client needs no desktop windows. */
    PointerGestureMacosOverlay *overlay = pointer_gesture_rendering_macos_overlay_create(
        overlay_style, &state, release_overlay_context);
    assert(overlay != NULL);
    assert(pointer_gesture_rendering_macos_overlay_command(overlay, REFRESH) == 0);

    PointerGestureRenderingTrace *trace = pointer_gesture_rendering_trace_create(
        directions, 2, points, 3, (PointerGestureRenderingPoint){0, 0}, 0);
    assert(trace != NULL);
    assert(pointer_gesture_rendering_macos_overlay_update(overlay, trace, 0) == 0);
    assert(pointer_gesture_rendering_macos_overlay_update(overlay, NULL, 1) == 0);
    const PointerGestureRenderingTraceView view = pointer_gesture_rendering_trace_view(trace);
    assert(view.count == 2 && view.point_count == 3 && view.points[2].y == points[2].y);
    pointer_gesture_rendering_trace_destroy(trace);

    assert(state.style_requests == 0 && state.releases == 0);
    pointer_gesture_rendering_macos_overlay_destroy(overlay);
    assert(state.style_requests == 0 && state.releases == 1);
}
#endif

int main(void) {
    _Static_assert(POINTER_GESTURE_RENDERING_ABI_VERSION == 10U,
                   "The installed rendering header must declare ABI 10");
    assert(pointer_gesture_rendering_abi_version() == POINTER_GESTURE_RENDERING_ABI_VERSION);

    const uint32_t directions[] = {4, 2}; /* Right, down. */
    const PointerGestureRenderingPoint points[] = {{-10, 5}, {30, 5}, {30, 25}};
    const PointerGestureRenderingResult result = pointer_gesture_rendering_live_trace(
        directions, 2, points, 3, 0, (PointerGestureRenderingPoint){0, 0}, 0);
    assert(result.code == 0 && result.geometry != NULL);

    const PointerGestureRenderingGeometryView view =
        pointer_gesture_rendering_geometry_view(result.geometry);
    assert(view.path != NULL && view.path_count == 3 && view.arrowhead_count == 0);
    const PointerGestureRenderingCommand commands[] = {view.path[0], view.path[1], view.path[2]};
    pointer_gesture_rendering_geometry_destroy(result.geometry);

    /* The client owns the copied commands after the framework releases its geometry. */
    assert(commands[0].kind == 1 && commands[1].kind == 2 && commands[2].kind == 2);
    assert(commands[1].point.x == 30 && commands[1].point.y == 5);
    const PointerGestureRenderingPoint vertices[] = {commands[0].point, commands[1].point,
                                                     commands[2].point};
    const PointerGestureRenderingBoundsResult extents =
        pointer_gesture_rendering_bounds(vertices, 3);
    assert(extents.valid == 1);
    assert(extents.bounds.min_x == -10 && extents.bounds.min_y == 5);
    assert(extents.bounds.max_x == 30 && extents.bounds.max_y == 25);
    puts("Standalone installed C PointerGestures rendering consumer passed owned geometry and "
         "bounds.");
#ifdef __APPLE__
    check_macos_overlay(directions, points);
    puts("Standalone installed C PointerGestures rendering consumer passed inactive macOS overlay "
         "lifecycle and ownership.");
#endif
    return 0;
}
