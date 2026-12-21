use pointer_gesture_recognition::{Configuration, Lifecycle, Point};
use pointer_gesture_recognition_macos::{
    DeferredEffects, MainThreadMarker, Recognizer, RecognizerHost, RecognizerOptions, Selection,
    Update,
};
use pointer_gesture_rendering::OverlayTrace;
use pointer_gesture_rendering_macos::{DesktopOverlay, MacosOverlayStyle};
use std::cell::RefCell;
use std::rc::Rc;

struct Host;

impl RecognizerHost for Host {
    type Lease = ();

    fn select(&self, _: Point, _: u32, _: bool) -> Selection<Self::Lease> {
        Selection::default()
    }

    fn matched(&self, _: u64, _: Option<&Self::Lease>) {}

    fn observe(&self, _: Update<'_>) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let main: pointer_gesture_rendering_macos::MainThreadMarker =
        MainThreadMarker::new().expect("run on the AppKit main thread");
    let pending = Rc::new(RefCell::new(None));
    let effects = DeferredEffects::new(main, {
        let pending = Rc::clone(&pending);
        move |drain| assert!(pending.replace(Some(drain)).is_none(), "extra wake")
    });
    let replay = effects.replay_queue();
    let recognizer = Recognizer::new(
        main,
        Configuration {
            start_distance: 10.0,
            change_distance: 5.0,
            total_duration_ns: 1_000_000_000,
            idle_duration_ns: 0,
            maximum_points: 32,
            maximum_directions: 16,
            button: 1,
            passes_through_empty_matcher: true,
        },
        &[],
        Host,
        RecognizerOptions {
            replay_queue: Some(Rc::clone(&replay)),
            ..RecognizerOptions::default()
        },
    )?;
    let overlay = DesktopOverlay::new(main, |_| MacosOverlayStyle {
        red: 0.2,
        green: 0.5,
        blue: 1.0,
        alpha: 0.9,
        line_width: 4.0,
        corner_radius_scale: 1.0,
        interval_seconds: 1.0 / 60.0,
        maximum_point_lag: 24.0,
    });

    recognizer
        .snapshot(|snapshot| {
            assert_eq!(snapshot.lifecycle, Lifecycle::Idle);
            let trace = snapshot.trace;
            let geometry = OverlayTrace::from_snapshot(
                None,
                trace.visible,
                &trace.directions,
                &trace.endpoints,
                trace.tail,
            )
            .unwrap();
            assert!(geometry.is_none());
            assert!(!overlay.is_active());
            assert!(!overlay.update(geometry.map(|(trace, _)| trace), false));
        })
        .expect("a stopped recognizer should expose a snapshot");

    let delivered = Rc::new(RefCell::new(Vec::new()));
    let record = |entry| {
        let delivered = Rc::clone(&delivered);
        move || delivered.borrow_mut().push(entry)
    };
    assert!(effects.is_idle());
    replay(Box::new(record("first replay")));
    assert!(effects.enqueue_action(record("action")));
    replay(Box::new(record("second replay")));
    assert!(delivered.borrow().is_empty());
    assert!(!effects.is_idle());
    pending.take().expect("wake for queued effects")();
    assert_eq!(
        *delivered.borrow(),
        ["first replay", "action", "second replay"]
    );
    assert!(effects.is_idle());

    delivered.borrow_mut().clear();
    assert!(effects.enqueue_action(|| panic!("canceled action ran")));
    replay(Box::new(record("queued recovery")));
    effects.cancel_actions();
    assert!(effects.enqueue_action(|| panic!("closed action ran")));
    effects.close_actions();
    assert!(!effects.enqueue_action(|| panic!("accepted an action after close")));
    recognizer.close();
    assert!(recognizer.snapshot(|_| ()).is_none());
    replay(Box::new(record("recovery after close")));
    assert!(delivered.borrow().is_empty());
    pending.take().expect("wake for queued recovery")();
    assert_eq!(
        *delivered.borrow(),
        ["queued recovery", "recovery after close"]
    );
    assert!(effects.is_idle());

    overlay.close();
    println!("PointerGestures macOS Git consumer passed");
    Ok(())
}
