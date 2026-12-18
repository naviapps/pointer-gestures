//! Opt-in AppKit window and painting check for an isolated macOS desktop.

use std::process::ExitCode;

fn main() -> ExitCode {
    let enabled =
        std::env::var_os("POINTER_GESTURES_NATIVE_WINDOWS").is_some_and(|value| value == "1");
    if !enabled || !std::env::args_os().skip(1).eq(["--owned-desktop"]) {
        eprintln!(
            "SKIP: Run with POINTER_GESTURES_NATIVE_WINDOWS=1 and --owned-desktop only in an owned isolated macOS desktop."
        );
        return ExitCode::from(77);
    }
    #[cfg(target_os = "macos")]
    {
        probe::run();
        ExitCode::SUCCESS
    }
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("The desktop overlay probe requires macOS.");
        ExitCode::FAILURE
    }
}

#[cfg(target_os = "macos")]
mod probe {
    use objc2::{MainThreadMarker, rc::autoreleasepool};
    use objc2_app_kit::{
        NSApplication, NSColorSpace, NSScreen, NSScreenSaverWindowLevel, NSView, NSWindowStyleMask,
    };
    use objc2_core_foundation::{
        CFRunLoop, CFRunLoopRunResult, CGPoint, CGRect, CGSize, kCFRunLoopDefaultMode,
    };
    use pointer_gesture_rendering::{Direction, OverlayTrace, Point};
    use pointer_gesture_rendering_macos::{DesktopOverlay, MacosOverlayStyle};
    use std::{
        cell::Cell,
        ptr,
        rc::Rc,
        thread,
        time::{Duration, Instant},
    };

    pub(super) fn run() {
        autoreleasepool(|_| {
            let main = MainThreadMarker::new().expect("run the probe on the main thread");
            let app = NSApplication::sharedApplication(main);
            let screen = NSScreen::screens(main)
                .firstObject()
                .expect("the probe requires a connected primary display")
                .frame();
            let existing_windows = app.windows().to_vec();
            let style_requests = Rc::new(Cell::new(0));
            let requests = Rc::clone(&style_requests);
            let overlay = DesktopOverlay::new(main, move |_| {
                requests.set(requests.get() + 1);
                MacosOverlayStyle {
                    red: 1.0,
                    green: 0.0,
                    blue: 0.0,
                    alpha: 1.0,
                    line_width: 8.0,
                    corner_radius_scale: 1.0,
                    interval_seconds: 1.0 / 60.0,
                    maximum_point_lag: 6.0,
                }
            });
            assert!(overlay.activate(), "activate the overlay");
            assert!(style_requests.get() > 0, "request a display style");

            let window = app
                .orderedWindows()
                .to_vec()
                .into_iter()
                .find(|window| {
                    window.frame() == screen
                        && !existing_windows
                            .iter()
                            .any(|existing| ptr::eq(&**existing, &**window))
                })
                .expect("order a new overlay covering the primary display");
            assert!(window.isVisible(), "show the primary display overlay");
            assert_eq!(window.styleMask(), NSWindowStyleMask::Borderless);
            assert_eq!(window.level(), NSScreenSaverWindowLevel);
            assert!(!window.isOpaque(), "make the overlay non-opaque");
            assert_eq!(window.backgroundColor().alphaComponent(), 0.0);
            assert!(!window.hasShadow(), "omit the overlay shadow");
            assert!(window.ignoresMouseEvents(), "allow mouse events through");

            let view = window.contentView().expect("install the overlay view");
            let center = view.bounds().mid();
            let sample = CGRect::new(
                CGPoint::new(center.x - 32.0, center.y - 12.0),
                CGSize::new(64.0, 24.0),
            );

            // Trace coordinates start at the top-left of the primary display and increase down.
            let x = screen.size.width / 2.0;
            let y = screen.size.height / 2.0;
            let trace = OverlayTrace::new(
                &[Direction::Right],
                &[Point { x: x - 20.0, y }, Point { x: x + 20.0, y }],
                None,
            )
            .expect("construct the overlay trace");
            assert!(overlay.update(Some(trace), false), "submit the trace");
            assert!(
                wait_for_pixels(&view, sample, |count| count > 5),
                "paint the trace"
            );
            assert!(overlay.update(None, true), "discard the trace");
            assert!(
                wait_for_pixels(&view, sample, |count| count == 0),
                "clear the trace"
            );
            assert!(window.isVisible(), "keep the window ordered after clearing");

            let requests_before_deactivation = style_requests.get();
            assert!(overlay.request_refresh(), "queue a style refresh");
            assert!(overlay.deactivate(), "deactivate with the refresh queued");
            assert!(!window.isVisible(), "close the overlay window");
            let deadline = Instant::now() + Duration::from_millis(150);
            while Instant::now() < deadline {
                autoreleasepool(|_| pump_run_loop());
                assert!(!window.isVisible(), "keep the overlay closed");
                assert_eq!(
                    style_requests.get(),
                    requests_before_deactivation,
                    "cancel style refresh before it reaches the host"
                );
            }
            overlay.close();
        });
        println!(
            "PASS: macOS overlay painted, cleared and closed with its queued refresh cancelled."
        );
    }

    fn wait_for_pixels(view: &NSView, sample: CGRect, matches: impl Fn(usize) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if autoreleasepool(|_| red_pixels(view, sample).is_some_and(&matches)) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            autoreleasepool(|_| pump_run_loop());
        }
    }

    fn red_pixels(view: &NSView, sample: CGRect) -> Option<usize> {
        let bitmap = view.bitmapImageRepForCachingDisplayInRect(sample)?;
        view.cacheDisplayInRect_toBitmapImageRep(sample, &bitmap);
        let srgb = NSColorSpace::sRGBColorSpace();
        let mut count = 0;
        for y in (0..bitmap.pixelsHigh()).step_by(2) {
            for x in (0..bitmap.pixelsWide()).step_by(2) {
                if let Some(color) = bitmap
                    .colorAtX_y(x, y)
                    .and_then(|color| color.colorUsingColorSpace(&srgb))
                    && color.alphaComponent() > 0.5
                    && color.redComponent() > 0.7
                    && color.greenComponent() < 0.2
                    && color.blueComponent() < 0.2
                {
                    count += 1;
                }
            }
        }
        Some(count)
    }

    fn pump_run_loop() {
        let interval = Duration::from_millis(2);
        // SAFETY: Core Foundation initializes the default mode for the process lifetime.
        let mode = unsafe { kCFRunLoopDefaultMode };
        if CFRunLoop::run_in_mode(mode, interval.as_secs_f64(), false)
            == CFRunLoopRunResult::Finished
        {
            thread::sleep(interval);
        }
    }
}
