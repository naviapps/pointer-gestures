use pointer_gesture_recognition::{Configuration, Lifecycle, Point};
use pointer_gesture_recognition_macos::{
    MainThreadMarker, Recognizer, RecognizerHost, RecognizerOptions, Selection, Update,
};
use pointer_gesture_rendering::OverlayTrace;
use pointer_gesture_rendering_macos::{DesktopOverlay, MacosOverlayStyle};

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
        RecognizerOptions::default(),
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
    recognizer.close();
    assert!(recognizer.snapshot(|_| ()).is_none());
    overlay.close();
    println!("PointerGestures macOS Git consumer passed");
    Ok(())
}
