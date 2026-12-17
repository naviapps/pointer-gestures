#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#include <CPointerGestureRecognition/pointer_gesture_recognition.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { START = 1, STOP = 2, ACTIVE = 2, BELOW_THRESHOLD = 3, UNMATCHED_PREFIX = 5 };

typedef struct {
    size_t downs, drags, ups;
    int64_t marker, pid;
    CGPoint start, end;
    CGEventTimestamp released_at;
    BOOL invalid;
} Sequence;

typedef struct {
    Sequence input, delivery;
    uint32_t lifecycle, outcome;
    uint64_t generation;
    BOOL tap_disabled;
} Evidence;

static void record(Sequence *sequence, CGEventType type, CGEventRef event) {
    if (event == NULL) {
        sequence->invalid = YES;
        return;
    }
    int64_t marker = CGEventGetIntegerValueField(event, kCGEventSourceUserData);
    if (type == kCGEventRightMouseDown) {
        sequence->invalid |= sequence->downs != 0 || sequence->drags != 0 || sequence->ups != 0;
        ++sequence->downs;
        sequence->marker = marker;
        sequence->pid = CGEventGetIntegerValueField(event, kCGEventSourceUnixProcessID);
        sequence->start = CGEventGetLocation(event);
        return;
    }
    sequence->invalid |= sequence->downs != 1 || sequence->ups != 0 || sequence->marker != marker;
    if (type == kCGEventRightMouseDragged) {
        ++sequence->drags;
    } else {
        ++sequence->ups;
        sequence->end = CGEventGetLocation(event);
        sequence->released_at = CGEventGetTimestamp(event);
    }
}

@interface InputTarget : NSView
@property(nonatomic) Evidence *evidence;
@property(nonatomic) CGFloat desktop_height;
@property(nonatomic) NSMutableArray<NSValue *> *replays;
@end

@implementation InputTarget
- (void)rightMouseDown:(NSEvent *)event {
    record(&_evidence->delivery, kCGEventRightMouseDown, event.CGEvent);
}
- (void)rightMouseDragged:(NSEvent *)event {
    record(&_evidence->delivery, kCGEventRightMouseDragged, event.CGEvent);
}
- (void)rightMouseUp:(NSEvent *)event {
    record(&_evidence->delivery, kCGEventRightMouseUp, event.CGEvent);
}
@end

static NSRect screen_bounds(InputTarget *target) {
    return [target.window convertRectToScreen:[target convertRect:target.bounds toView:nil]];
}

static BOOL owns_point(InputTarget *target, CGPoint point) {
    NSWindow *window = target.window;
    NSPoint screen = NSMakePoint(point.x, target.desktop_height - point.y);
    return NSApp.isActive && window.isKeyWindow && NSPointInRect(screen, screen_bounds(target)) &&
           [NSWindow windowNumberAtPoint:screen belowWindowWithWindowNumber:0] == window.windowNumber;
}

static uint32_t recipient(void *context, PointerGestureRecognitionPoint point, int64_t *window) {
    InputTarget *target = (__bridge InputTarget *)context;
    if (!owns_point(target, CGPointMake(point.x, point.y))) {
        return 0;
    }
    *window = target.window.windowNumber;
    return 1;
}

static PointerGestureMacosGestureSelection select_press(void *context,
                                                        PointerGestureRecognitionPoint point,
                                                        uint32_t modifiers, uint32_t recording) {
    (void)recording;
    int64_t window;
    return (PointerGestureMacosGestureSelection){
        .enabled = recipient(context, point, &window), .modifiers = modifiers == 0,
    };
}

static void observe(void *context, const PointerGestureMacosRecognizerUpdate *update) {
    InputTarget *target = (__bridge InputTarget *)context;
    if (update->kind == 0) {
        target.evidence->lifecycle = update->lifecycle;
        target.evidence->generation = update->session_report.generation;
        target.evidence->outcome = update->session_report.outcome;
    }
}

static uint32_t offer_replay(void *context, PointerGestureMacosReplayOperation *operation) {
    InputTarget *target = (__bridge InputTarget *)context;
    [target.replays addObject:[NSValue valueWithPointer:operation]];
    return 1;
}

static void finish_replays(InputTarget *target) {
    while (target.replays.count != 0) {
        void *operation = target.replays.firstObject.pointerValue;
        [target.replays removeObjectAtIndex:0];
        pointer_gesture_recognition_macos_replay_finish(operation, 1);
    }
}

static CGEventRef observe_input(CGEventTapProxy proxy, CGEventType type, CGEventRef event,
                                void *context) {
    (void)proxy;
    InputTarget *target = (__bridge InputTarget *)context;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        target.evidence->tap_disabled = YES;
        return event;
    }
    Sequence *input = &target.evidence->input;
    if (input->downs == 0) {
        if (type != kCGEventRightMouseDown || !owns_point(target, CGEventGetLocation(event))) {
            return event;
        }
    } else if (CGEventGetIntegerValueField(event, kCGEventSourceUserData) != input->marker ||
               CGEventGetIntegerValueField(event, kCGEventSourceUnixProcessID) != input->pid) {
        // The default HID replay also passes through this passive session tap.
        return event;
    }
    record(input, type, event);
    return event;
}

static void print_sequence(const char *endpoint, Sequence sequence) {
    printf("%s source_pid=%" PRId64 " marker=%" PRId64
           " down=%zu drag=%zu up=%zu start=%.1f,%.1f end=%.1f,%.1f release_ns=%" PRIu64 "\n",
           endpoint, sequence.pid, sequence.marker, sequence.downs, sequence.drags, sequence.ups,
           sequence.start.x, sequence.start.y, sequence.end.x, sequence.end.y, sequence.released_at);
}

static BOOL complete(Sequence sequence, BOOL drag) {
    return !sequence.invalid && sequence.downs == 1 && sequence.ups == 1 &&
           (sequence.drags != 0) == drag;
}

static BOOL same_point(CGPoint lhs, CGPoint rhs) {
    return fabs(lhs.x - rhs.x) <= 1 && fabs(lhs.y - rhs.y) <= 1;
}

static void pump_events(InputTarget *target) {
    @autoreleasepool {
        NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny
                                           untilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]
                                              inMode:NSDefaultRunLoopMode
                                             dequeue:YES];
        if (event != nil) {
            [NSApp sendEvent:event];
        }
        finish_replays(target);
    }
}

static BOOL run_trial(InputTarget *target, BOOL drag) {
    NSRect content = screen_bounds(target);
    CGPoint center = CGPointMake(NSMidX(content), target.desktop_height - NSMidY(content));
    NSTimeInterval activation_deadline = NSProcessInfo.processInfo.systemUptime + 2;
    while (!owns_point(target, center)) {
        if (NSProcessInfo.processInfo.systemUptime >= activation_deadline) {
            fputs("The fixture window is not frontmost in the active session.\n", stderr);
            return NO;
        }
        pump_events(target);
    }

    Evidence *evidence = target.evidence;
    evidence->input = (Sequence){0};
    evidence->delivery = (Sequence){0};
    uint64_t previous_generation = evidence->generation;
    NSWindow *window = target.window;
    window.title = drag ? @"Hold right button, drag across this window, release" :
                          @"Right click once inside this window";
    printf("READY trial=%s target=%.1f,%.1f,%.1f,%.1f\n", drag ? "drag" : "click",
           NSMinX(content), target.desktop_height - NSMaxY(content),
           NSWidth(content), NSHeight(content));
    fflush(stdout);

    NSTimeInterval deadline = NSProcessInfo.processInfo.systemUptime + 20;
    NSTimeInterval settled_at = deadline;
    while (NSProcessInfo.processInfo.systemUptime < settled_at && !evidence->tap_disabled) {
        pump_events(target);
        if (settled_at == deadline && evidence->input.ups != 0 && evidence->delivery.ups != 0) {
            settled_at = NSProcessInfo.processInfo.systemUptime + 0.30;
        }
    }

    print_sequence("input", evidence->input);
    print_sequence("AppKit", evidence->delivery);
    printf("recognizer lifecycle=%u generation=%" PRIu64 " outcome=%u observer_disabled=%d\n",
           evidence->lifecycle, evidence->generation, evidence->outcome, evidence->tap_disabled);
    return !evidence->tap_disabled && evidence->lifecycle == ACTIVE &&
           evidence->generation == previous_generation + 1 &&
           evidence->outcome == (drag ? UNMATCHED_PREFIX : BELOW_THRESHOLD) &&
           complete(evidence->input, drag) && complete(evidence->delivery, drag) &&
           evidence->input.marker != evidence->delivery.marker &&
           same_point(evidence->input.start, evidence->delivery.start) &&
           same_point(drag ? evidence->input.end : evidence->input.start, evidence->delivery.end);
}

int main(void) {
    const char *source = getenv("POINTER_GESTURES_NATIVE_INPUT");
    if (source == NULL || (strcmp(source, "physical") != 0 && strcmp(source, "vm-virtual") != 0)) {
        fputs("Set POINTER_GESTURES_NATIVE_INPUT to physical or vm-virtual in an owned isolated desktop.\n",
              stderr);
        return 77;
    }
    @autoreleasepool {
        if (!CGPreflightListenEventAccess() || !CGPreflightPostEventAccess()) {
            fputs("The fixture needs existing macOS permissions to observe and replay pointer input.\n",
                  stderr);
            return EXIT_FAILURE;
        }
        NSApplication *app = NSApplication.sharedApplication;
        NSScreen *screen = NSScreen.screens.firstObject;
        if (screen == nil) {
            fputs("The fixture requires a connected primary display.\n", stderr);
            return EXIT_FAILURE;
        }
        Evidence evidence = {0};
        NSRect frame = NSMakeRect(NSMidX(screen.visibleFrame) - 180, NSMidY(screen.visibleFrame) - 90,
                                  360, 180);
        NSWindow *window = [[NSWindow alloc] initWithContentRect:frame
                                                      styleMask:NSWindowStyleMaskTitled
                                                        backing:NSBackingStoreBuffered
                                                          defer:NO
                                                         screen:screen];
        InputTarget *target = [[InputTarget alloc] initWithFrame:NSMakeRect(0, 0, 360, 180)];
        target.evidence = &evidence;
        target.desktop_height = NSHeight(screen.frame);
        target.replays = [NSMutableArray array];
        window.contentView = target;

        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        [app finishLaunching];
        [window makeKeyAndOrderFront:nil];
        [app activate];

        PointerGestureRecognitionConfig config = {
            .start_distance = POINTER_GESTURE_RECOGNITION_DEFAULT_START_DISTANCE,
            .change_distance = POINTER_GESTURE_RECOGNITION_DEFAULT_CHANGE_DISTANCE,
            .maximum_points = POINTER_GESTURE_RECOGNITION_DEFAULT_MAXIMUM_POINTS,
            .maximum_directions = POINTER_GESTURE_RECOGNITION_DEFAULT_MAXIMUM_DIRECTIONS,
            .button = kCGMouseButtonRight,
        };
        void *context = (__bridge void *)target;
        PointerGestureMacosRecognizerCallbacks callbacks = {
            .select = select_press, .recipient = recipient, .observe = observe, .offer = offer_replay,
        };
        PointerGestureMacosRecognizer *recognizer =
            pointer_gesture_recognition_macos_recognizer_create(config, NULL, 0, callbacks, context);
        if (recognizer == NULL ||
            pointer_gesture_recognition_macos_recognizer_command(recognizer, START, 0) != 1 ||
            evidence.lifecycle != ACTIVE) {
            fputs("Could not start the production session event tap.\n", stderr);
            pointer_gesture_recognition_macos_recognizer_destroy(recognizer);
            return EXIT_FAILURE;
        }

        // Install last at the head, upstream of the recognizer's active session tap.
        CGEventMask mask = CGEventMaskBit(kCGEventRightMouseDown) |
                           CGEventMaskBit(kCGEventRightMouseDragged) |
                           CGEventMaskBit(kCGEventRightMouseUp);
        CFMachPortRef tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap,
                                           kCGEventTapOptionListenOnly, mask, observe_input, context);
        CFRunLoopSourceRef run_loop_source = tap == NULL ? NULL :
            CFMachPortCreateRunLoopSource(NULL, tap, 0);
        BOOL passed = NO;
        if (run_loop_source != NULL) {
            CFRunLoopAddSource(CFRunLoopGetMain(), run_loop_source, kCFRunLoopCommonModes);
            printf("declared_source=%s\n", source);
            passed = run_trial(target, NO) && run_trial(target, YES);
            CFRunLoopRemoveSource(CFRunLoopGetMain(), run_loop_source, kCFRunLoopCommonModes);
            CFRelease(run_loop_source);
        } else {
            fputs("Could not observe input ahead of the production tap.\n", stderr);
        }
        if (tap != NULL) {
            CFMachPortInvalidate(tap);
            CFRelease(tap);
        }
        pointer_gesture_recognition_macos_recognizer_command(recognizer, STOP, 0);
        finish_replays(target);
        pointer_gesture_recognition_macos_recognizer_destroy(recognizer);
        [window orderOut:nil];
        if (!passed) {
            fputs("FAIL: expected one restored right click and one restored right drag.\n", stderr);
            return EXIT_FAILURE;
        }
        puts("PASS: native tap consumed the click and drag and AppKit received their replay.");
        return EXIT_SUCCESS;
    }
}
