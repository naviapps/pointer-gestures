#import <AppKit/AppKit.h>
#include <CPointerGestureRendering/pointer_gesture_rendering.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { ACTIVATE = 1, REFRESH = 2, DEACTIVATE = 3 };

static PointerGestureMacosOverlayStyle provide_style(void *context, int64_t refresh_rate) {
    (void)refresh_rate;
    ++*(size_t *)context;
    return (PointerGestureMacosOverlayStyle){
        .red = 1,
        .alpha = 1,
        .line_width = 8,
        .corner_radius_scale = 1,
        .interval_seconds = 1.0 / 60.0,
        .maximum_point_lag = 6,
    };
}

static NSInteger red_pixels(NSView *view, NSRect sample) {
    NSBitmapImageRep *bitmap = [view bitmapImageRepForCachingDisplayInRect:sample];
    if (bitmap == nil) {
        return -1;
    }
    [view cacheDisplayInRect:sample toBitmapImageRep:bitmap];
    NSInteger count = 0;
    for (NSInteger y = 0; y < bitmap.pixelsHigh; y += 2) {
        for (NSInteger x = 0; x < bitmap.pixelsWide; x += 2) {
            NSColor *color = [[bitmap colorAtX:x y:y] colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
            if (color.alphaComponent > 0.5 && color.redComponent > 0.7 &&
                color.greenComponent < 0.2 && color.blueComponent < 0.2) {
                ++count;
            }
        }
    }
    return count;
}

static void pump_run_loop(void) {
    const NSTimeInterval interval = 0.002;
    if (CFRunLoopRunInMode(kCFRunLoopDefaultMode, interval, false) == kCFRunLoopRunFinished) {
        [NSThread sleepForTimeInterval:interval];
    }
}

static BOOL wait_for_pixels(NSView *view, NSRect sample, BOOL painted) {
    NSTimeInterval deadline = NSProcessInfo.processInfo.systemUptime + 1;
    do {
        @autoreleasepool {
            NSInteger count = red_pixels(view, sample);
            if (painted ? count > 5 : count == 0) {
                return YES;
            }
            pump_run_loop();
        }
    } while (NSProcessInfo.processInfo.systemUptime < deadline);
    return NO;
}

static const char *exercise_overlay(PointerGestureMacosOverlay *overlay, size_t *style_requests,
                                    NSApplication *app, NSRect screen) {
    NSArray<NSWindow *> *existing_windows = app.windows;
    if (pointer_gesture_rendering_macos_overlay_command(overlay, ACTIVATE) != 1 ||
        *style_requests == 0) {
        return "Overlay activation did not request a display style.";
    }

    NSWindow *window = nil;
    for (NSWindow *candidate in app.orderedWindows) {
        if ([existing_windows indexOfObjectIdenticalTo:candidate] == NSNotFound &&
            NSEqualRects(candidate.frame, screen)) {
            window = candidate;
            break;
        }
    }
    if (window == nil || !window.isVisible) {
        return "The primary display overlay was not ordered on screen.";
    }
    if (window.styleMask != NSWindowStyleMaskBorderless || window.level != NSScreenSaverWindowLevel ||
        window.isOpaque || window.backgroundColor.alphaComponent != 0 || window.hasShadow ||
        !window.ignoresMouseEvents) {
        return "The overlay must be borderless, transparent, shadowless and click-through at screen saver level.";
    }

    NSView *view = window.contentView;
    if (view == nil) {
        return "The overlay has no content view.";
    }
    NSRect sample = NSMakeRect(NSMidX(view.bounds) - 32, NSMidY(view.bounds) - 12, 64, 24);

    // Trace coordinates increase down from the primary display's top-left.
    const double y = NSHeight(screen) / 2;
    const uint32_t right = 4;
    const PointerGestureRenderingPoint points[] = {
        {NSMidX(screen) - 20, y},
        {NSMidX(screen) + 20, y},
    };
    PointerGestureRenderingTrace *trace = pointer_gesture_rendering_trace_create(
        &right, 1, points, 2, (PointerGestureRenderingPoint){0}, 0);
    if (trace == NULL) {
        return "Could not create the rendering trace.";
    }
    uint32_t accepted = pointer_gesture_rendering_macos_overlay_update(overlay, trace, 0);
    pointer_gesture_rendering_trace_destroy(trace);
    if (accepted != 1 || !wait_for_pixels(view, sample, YES)) {
        return "The overlay did not paint the trace after the caller released it.";
    }
    if (pointer_gesture_rendering_macos_overlay_update(overlay, NULL, 1) != 1 ||
        !wait_for_pixels(view, sample, NO) || !window.isVisible) {
        return "Discard did not clear the trace while keeping the overlay ordered.";
    }

    size_t requests_before_deactivation = *style_requests;
    if (pointer_gesture_rendering_macos_overlay_command(overlay, REFRESH) != 1 ||
        pointer_gesture_rendering_macos_overlay_command(overlay, DEACTIVATE) != 1 ||
        window.isVisible) {
        return "The overlay did not deactivate with a queued refresh.";
    }
    NSTimeInterval deadline = NSProcessInfo.processInfo.systemUptime + 0.15;
    do {
        pump_run_loop();
        if (window.isVisible || *style_requests != requests_before_deactivation) {
            return "The overlay reopened or requested another style after deactivation.";
        }
    } while (NSProcessInfo.processInfo.systemUptime < deadline);
    return NULL;
}

int main(void) {
    const char *opt_in = getenv("POINTER_GESTURES_NATIVE_WINDOWS");
    if (opt_in == NULL || strcmp(opt_in, "1") != 0) {
        fputs("SKIP: Set POINTER_GESTURES_NATIVE_WINDOWS=1 only in an owned isolated desktop.\n", stderr);
        return 77;
    }

    @autoreleasepool {
        NSApplication *app = NSApplication.sharedApplication;
        NSScreen *screen = NSScreen.screens.firstObject;
        if (screen == nil) {
            fputs("The fixture requires a connected primary display.\n", stderr);
            return EXIT_FAILURE;
        }
        size_t style_requests = 0;
        PointerGestureMacosOverlay *overlay =
            pointer_gesture_rendering_macos_overlay_create(provide_style, &style_requests, NULL);
        if (overlay == NULL) {
            fputs("Could not create the native overlay.\n", stderr);
            return EXIT_FAILURE;
        }
        const char *failure = exercise_overlay(overlay, &style_requests, app, screen.frame);
        pointer_gesture_rendering_macos_overlay_destroy(overlay);
        if (failure != NULL) {
            fprintf(stderr, "%s\n", failure);
            return EXIT_FAILURE;
        }
        puts("PASS: macOS overlay painted, cleared and closed with its queued refresh cancelled.");
        return EXIT_SUCCESS;
    }
}
