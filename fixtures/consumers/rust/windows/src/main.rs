use pointer_gesture_recognition::{Configuration, Direction, Matcher, Point};
use pointer_gesture_recognition_windows::{
    Error as RecognizerError, Policy, ReadResult, Recognizer, SessionContext,
};
use pointer_gesture_rendering::{CornerStyle, OverlayTiming, OverlayTrace};
use pointer_gesture_rendering_windows::{Configuration as OverlayConfiguration, Error, Overlay};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directions = [Direction::Right];
    let mut session = SessionContext {
        matcher: Matcher::default(),
        policy: Policy::default(),
        epoch: 1,
    };
    session.matcher.register(&directions, 42)?;
    assert!(!session.matcher.is_empty());

    // Link the Windows capture entry point while keeping capture stopped.
    std::hint::black_box(
        Recognizer::start as fn(Configuration, &Matcher) -> Result<Recognizer, RecognizerError>,
    );

    std::hint::black_box(
        Recognizer::try_read as fn(&Recognizer) -> Result<ReadResult, RecognizerError>,
    );

    let mut overlay = Overlay::new(OverlayConfiguration {
        color: [50, 120, 255, 220],
        line_width: 4.0,
        corners: CornerStyle::default(),
        timing: OverlayTiming::default(),
    })?;
    let trace = OverlayTrace::new(
        &directions,
        &[Point { x: 4.0, y: 8.0 }, Point { x: 24.0, y: 8.0 }],
        None,
    )?;
    assert!(matches!(overlay.update(Some(trace)), Err(Error::Inactive)));
    overlay.deactivate()?;
    println!("PointerGestures Windows Rust consumer passed");
    Ok(())
}
