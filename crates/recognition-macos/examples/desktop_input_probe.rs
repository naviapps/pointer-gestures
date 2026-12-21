//! Opt-in ordinary pointer replay through the macOS session tap and AppKit.
use std::process::ExitCode;

fn main() -> ExitCode {
    let source = std::env::var("POINTER_GESTURES_NATIVE_INPUT").unwrap_or_default();
    if !matches!(source.as_str(), "physical" | "vm-virtual") {
        eprintln!(
            "Set POINTER_GESTURES_NATIVE_INPUT to physical or vm-virtual in an owned isolated desktop."
        );
        return ExitCode::from(77);
    }
    #[cfg(target_os = "macos")]
    if probe::run(&source) {
        return ExitCode::SUCCESS;
    }
    #[cfg(not(target_os = "macos"))]
    eprintln!("The desktop input probe requires macOS.");
    ExitCode::FAILURE
}

#[cfg(target_os = "macos")]
mod probe {
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
        rc::{Retained, autoreleasepool},
    };
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask,
        NSScreen, NSView, NSWindow, NSWindowStyleMask,
    };
    use objc2_core_foundation::{
        CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CGPoint, CGRect, CGSize,
        kCFRunLoopCommonModes,
    };
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
        CGEventTapProxy, CGEventType, CGMouseButton, CGPreflightListenEventAccess,
        CGPreflightPostEventAccess,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPointInRect, ns_string};
    use pointer_gesture_recognition::{
        Configuration, DEFAULT_CHANGE_DISTANCE, DEFAULT_MAXIMUM_DIRECTIONS, DEFAULT_MAXIMUM_POINTS,
        DEFAULT_START_DISTANCE, Lifecycle, Point, SessionOutcome,
    };
    use pointer_gesture_recognition_macos::{
        Command, DeferredEffects, Recognizer, RecognizerHost, RecognizerOptions, ReplayOperation,
        Selection, Update,
    };
    use std::{
        cell::RefCell,
        ffi::c_void,
        io::{self, Write},
        ptr::NonNull,
        rc::Rc,
        time::{Duration, Instant},
    };

    #[derive(Default)]
    struct Sequence {
        downs: usize,
        drags: usize,
        ups: usize,
        marker: i64,
        pid: i64,
        start: CGPoint,
        end: CGPoint,
        released_at: u64,
        invalid: bool,
    }

    impl Sequence {
        fn record(&mut self, phase: CGEventType, event: &CGEvent) {
            let marker =
                CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData);
            if phase == CGEventType::RightMouseDown {
                self.invalid |= self.downs != 0 || self.drags != 0 || self.ups != 0;
                self.downs += 1;
                self.marker = marker;
                self.pid = CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::EventSourceUnixProcessID,
                );
                self.start = CGEvent::location(Some(event));
            } else {
                self.invalid |= self.downs != 1 || self.ups != 0 || self.marker != marker;
                if phase == CGEventType::RightMouseDragged {
                    self.drags += 1;
                } else {
                    self.ups += 1;
                    self.end = CGEvent::location(Some(event));
                    self.released_at = CGEvent::timestamp(Some(event));
                }
            }
        }

        fn complete(&self, drag: bool) -> bool {
            !self.invalid && self.downs == 1 && self.ups == 1 && (self.drags != 0) == drag
        }

        fn print(&self, endpoint: &str) {
            println!(
                "{endpoint} source_pid={} marker={} down={} drag={} up={} start={:.1},{:.1} end={:.1},{:.1} release_ns={}",
                self.pid,
                self.marker,
                self.downs,
                self.drags,
                self.ups,
                self.start.x,
                self.start.y,
                self.end.x,
                self.end.y,
                self.released_at,
            );
        }
    }

    #[derive(Default)]
    struct Evidence {
        input: Sequence,
        delivery: Sequence,
        tap_disabled: bool,
    }

    struct TargetState {
        desktop_height: f64,
        evidence: RefCell<Evidence>,
    }

    define_class!(
        // SAFETY: The view uses NSView's initializers and has no custom deallocator.
        #[unsafe(super = NSView)]
        #[name = "NaviPointerGesturesInputProbeTarget"]
        #[thread_kind = MainThreadOnly]
        #[ivars = TargetState]
        struct InputTarget;

        impl InputTarget {
            #[unsafe(method(rightMouseDown:))]
            fn down(&self, event: &NSEvent) {
                self.delivered(CGEventType::RightMouseDown, event);
            }

            #[unsafe(method(rightMouseDragged:))]
            fn drag(&self, event: &NSEvent) {
                self.delivered(CGEventType::RightMouseDragged, event);
            }

            #[unsafe(method(rightMouseUp:))]
            fn up(&self, event: &NSEvent) {
                self.delivered(CGEventType::RightMouseUp, event);
            }
        }
    );

    impl InputTarget {
        fn new(main: MainThreadMarker, size: CGSize, desktop_height: f64) -> Retained<Self> {
            let this = Self::alloc(main).set_ivars(TargetState {
                desktop_height,
                evidence: RefCell::default(),
            });
            // SAFETY: This is NSView's designated initializer.
            unsafe { msg_send![super(this), initWithFrame: CGRect::new(CGPoint::ZERO, size)] }
        }

        fn delivered(&self, phase: CGEventType, event: &NSEvent) {
            let delivery = &mut self.ivars().evidence.borrow_mut().delivery;
            if let Some(event) = event.CGEvent() {
                delivery.record(phase, &event);
            } else {
                delivery.invalid = true;
            }
        }

        fn screen_bounds(&self, window: &NSWindow) -> CGRect {
            window.convertRectToScreen(self.convertRect_toView(self.bounds(), None))
        }

        fn recipient(&self, point: CGPoint) -> Option<i64> {
            let window = self.window()?;
            let screen = CGPoint::new(point.x, self.ivars().desktop_height - point.y);
            let main = self.mtm();
            let app = NSApplication::sharedApplication(main);
            let number = window.windowNumber();
            (app.isActive()
                && window.isKeyWindow()
                && NSPointInRect(screen, self.screen_bounds(&window))
                && NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(screen, 0, main)
                    == number)
                .then_some(number as i64)
        }
    }

    struct Host(Retained<InputTarget>);

    impl RecognizerHost for Host {
        type Lease = ();

        fn select(&self, point: Point, modifiers: u32, _: bool) -> Selection<()> {
            Selection {
                enabled: self.0.recipient(CGPoint::new(point.x, point.y)).is_some(),
                modifiers: modifiers == 0,
                ..Selection::default()
            }
        }

        fn matched(&self, _: u64, _: Option<&()>) {}

        fn observe(&self, _: Update<'_>) {}
    }

    struct InputObserver {
        port: CFRetained<CFMachPort>,
        run_loop: CFRetained<CFRunLoop>,
        source: CFRetained<CFRunLoopSource>,
        _target: Retained<InputTarget>,
    }

    impl InputObserver {
        fn start(target: &InputTarget) -> Option<Self> {
            let target = target.retain();
            let run_loop = CFRunLoop::main()?;
            let mask = [
                CGEventType::RightMouseDown,
                CGEventType::RightMouseDragged,
                CGEventType::RightMouseUp,
            ]
            .into_iter()
            .fold(0, |mask, phase| mask | (1 << phase.0));
            // Install last at the head, upstream of the production tap.
            // SAFETY: The main-thread observer owns the target until the port is invalidated.
            let port = unsafe {
                CGEvent::tap_create(
                    CGEventTapLocation::SessionEventTap,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::ListenOnly,
                    mask,
                    Some(observe_input),
                    Retained::as_ptr(&target).cast_mut().cast(),
                )?
            };
            let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
                port.invalidate();
                return None;
            };
            // SAFETY: Core Foundation initializes this process-lifetime constant.
            run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            Some(Self {
                port,
                run_loop,
                source,
                _target: target,
            })
        }
    }

    impl Drop for InputObserver {
        fn drop(&mut self) {
            self.port.invalidate();
            // SAFETY: Core Foundation initializes this process-lifetime constant.
            self.run_loop
                .remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        }
    }

    unsafe extern "C-unwind" fn observe_input(
        _: CGEventTapProxy,
        phase: CGEventType,
        event: NonNull<CGEvent>,
        context: *mut c_void,
    ) -> *mut CGEvent {
        // SAFETY: The main run loop owns this callback and the observer retains the target.
        let target = unsafe { &*context.cast::<InputTarget>() };
        let mut evidence = target.ivars().evidence.borrow_mut();
        if matches!(
            phase,
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
        ) {
            evidence.tap_disabled = true;
            return event.as_ptr();
        }
        // SAFETY: Quartz keeps the borrowed event alive throughout this callback.
        let input = &mut evidence.input;
        let incoming = unsafe { event.as_ref() };
        let belongs_to_trial = if input.downs == 0 {
            phase == CGEventType::RightMouseDown
                && target
                    .recipient(CGEvent::location(Some(incoming)))
                    .is_some()
        } else {
            // Default HID replay also passes through the passive session tap.
            CGEvent::integer_value_field(Some(incoming), CGEventField::EventSourceUserData)
                == input.marker
                && CGEvent::integer_value_field(
                    Some(incoming),
                    CGEventField::EventSourceUnixProcessID,
                ) == input.pid
        };
        if belongs_to_trial {
            input.record(phase, incoming);
        }
        event.as_ptr()
    }

    fn finish_replay(scheduled: &RefCell<Option<ReplayOperation>>) {
        let drain = scheduled.take();
        if let Some(drain) = drain {
            drain();
        }
    }

    fn pump(app: &NSApplication, scheduled: &RefCell<Option<ReplayOperation>>) {
        autoreleasepool(|_| {
            // SAFETY: Foundation initializes this process-lifetime constant.
            if let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&NSDate::dateWithTimeIntervalSinceNow(0.02)),
                unsafe { NSDefaultRunLoopMode },
                true,
            ) {
                app.sendEvent(&event);
            }
            finish_replay(scheduled);
        });
    }

    fn same_point(left: CGPoint, right: CGPoint) -> bool {
        (left.x - right.x).abs() <= 1.0 && (left.y - right.y).abs() <= 1.0
    }

    fn run_trial(
        app: &NSApplication,
        window: &NSWindow,
        target: &InputTarget,
        recognizer: &Recognizer<Host>,
        scheduled: &RefCell<Option<ReplayOperation>>,
        drag: bool,
    ) -> bool {
        let content = target.screen_bounds(window);
        let desktop_height = target.ivars().desktop_height;
        let center = CGPoint::new(content.mid().x, desktop_height - content.mid().y);
        let activation_deadline = Instant::now() + Duration::from_secs(2);
        while target.recipient(center).is_none() {
            if Instant::now() >= activation_deadline {
                eprintln!("The fixture window is not frontmost in the active session.");
                return false;
            }
            pump(app, scheduled);
        }

        let evidence = &target.ivars().evidence;
        let mut current = evidence.borrow_mut();
        current.input = Sequence::default();
        current.delivery = Sequence::default();
        drop(current);
        let previous_generation = recognizer
            .snapshot(|state| state.last_session.map_or(0, |report| report.generation))
            .expect("read the active recognizer");
        let trial = if drag {
            window.setTitle(ns_string!(
                "Hold right button, drag across this window, release"
            ));
            "drag"
        } else {
            window.setTitle(ns_string!("Right click once inside this window"));
            "click"
        };
        println!(
            "READY trial={trial} target={:.1},{:.1},{:.1},{:.1}",
            content.min().x,
            desktop_height - content.max().y,
            content.size.width,
            content.size.height
        );
        if let Err(error) = io::stdout().flush() {
            eprintln!("Could not report the input target: {error}");
            return false;
        }

        let deadline = Instant::now() + Duration::from_secs(20);
        let mut settle = None;
        while Instant::now() < settle.unwrap_or(deadline) && !evidence.borrow().tap_disabled {
            pump(app, scheduled);
            let current = evidence.borrow();
            if current.input.ups != 0 && current.delivery.ups != 0 && settle.is_none() {
                settle = Some(Instant::now() + Duration::from_millis(300));
            }
        }

        let current = evidence.borrow();
        let input = &current.input;
        let delivery = &current.delivery;
        input.print("input");
        delivery.print("AppKit");
        let (lifecycle, report) = recognizer
            .snapshot(|state| {
                (
                    state.lifecycle,
                    state
                        .last_session
                        .map(|report| (report.generation, report.outcome)),
                )
            })
            .expect("read the resulting recognizer state");
        println!(
            "recognizer lifecycle={lifecycle:?} report={report:?} observer_disabled={}",
            current.tap_disabled,
        );
        let outcome = if drag {
            SessionOutcome::UnmatchedPrefix
        } else {
            SessionOutcome::BelowThreshold
        };
        !current.tap_disabled
            && lifecycle == Lifecycle::Ready
            && report == Some((previous_generation + 1, outcome))
            && input.complete(drag)
            && delivery.complete(drag)
            && input.marker != delivery.marker
            && same_point(input.start, delivery.start)
            && same_point(if drag { input.end } else { input.start }, delivery.end)
    }

    pub(super) fn run(source: &str) -> bool {
        autoreleasepool(|_| {
            if !CGPreflightListenEventAccess() || !CGPreflightPostEventAccess() {
                eprintln!(
                    "The fixture needs existing macOS permissions to observe and replay pointer input."
                );
                return false;
            }
            let main = MainThreadMarker::new().expect("run the probe on the main thread");
            let app = NSApplication::sharedApplication(main);
            let Some(screen) = NSScreen::screens(main).firstObject() else {
                eprintln!("The fixture requires a connected primary display.");
                return false;
            };
            let center = screen.visibleFrame().mid();
            let size = CGSize::new(360.0, 180.0);
            let frame = CGRect::new(CGPoint::new(center.x - 180.0, center.y - 90.0), size);
            // SAFETY: The frame is finite and the AppKit objects belong to the main thread.
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer_screen(
                    NSWindow::alloc(main),
                    frame,
                    NSWindowStyleMask::Titled,
                    NSBackingStoreType::Buffered,
                    false,
                    Some(&screen),
                )
            };
            // SAFETY: Rust owns the window through its retained handle.
            unsafe { window.setReleasedWhenClosed(false) };
            let target = InputTarget::new(main, size, screen.frame().size.height);
            window.setContentView(Some(&target));
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
            app.finishLaunching();
            window.makeKeyAndOrderFront(None);
            app.activate();

            let configuration = Configuration {
                start_distance: DEFAULT_START_DISTANCE,
                change_distance: DEFAULT_CHANGE_DISTANCE,
                total_duration_ns: 0,
                idle_duration_ns: 0,
                maximum_points: DEFAULT_MAXIMUM_POINTS,
                maximum_directions: DEFAULT_MAXIMUM_DIRECTIONS,
                button: CGMouseButton::Right.0,
                passes_through_empty_matcher: false,
            };
            let recipient = target.clone();
            let scheduled = Rc::new(RefCell::new(None));
            let wake = Rc::clone(&scheduled);
            let effects = DeferredEffects::new(main, move |drain| {
                assert!(wake.replace(Some(drain)).is_none());
            });
            let recognizer = Recognizer::new(
                main,
                configuration,
                &[],
                Host(target.clone()),
                RecognizerOptions {
                    recipient: Some(Rc::new(move |point| {
                        recipient.recipient(CGPoint::new(point.x, point.y))
                    })),
                    replay_queue: Some(effects.replay_queue()),
                    ..RecognizerOptions::default()
                },
            )
            .expect("construct the production recognizer");
            let passed = if !recognizer.command(Command::Start)
                || recognizer.snapshot(|state| state.lifecycle) != Some(Lifecycle::Ready)
            {
                eprintln!("Could not start the production session event tap.");
                false
            } else if let Some(_observer) = InputObserver::start(&target) {
                println!("declared_source={source}");
                run_trial(&app, &window, &target, &recognizer, &scheduled, false)
                    && run_trial(&app, &window, &target, &recognizer, &scheduled, true)
            } else {
                eprintln!("Could not observe input ahead of the production tap.");
                false
            };
            recognizer.command(Command::Stop);
            recognizer.close();
            finish_replay(&scheduled);
            window.orderOut(None);
            if passed {
                println!(
                    "PASS: native tap consumed the click and drag and AppKit received their replay."
                );
            } else {
                eprintln!("FAIL: expected one restored right click and one restored right drag.");
            }
            passed
        })
    }
}
