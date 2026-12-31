//! The WebAssembly side of the `@naviapps/pointer-gestures` package.
//!
//! `index.ts` is the only caller. It checks argument types, and this crate checks values.

use pointer_gestures::drawing::{
    CornerStyle, Path, PathCommand, PatternLayout, live_trace, pattern,
};
use pointer_gestures::{
    Direction, Disposition, Effect, Engine, Event, Failure, InputStage, InvalidDirection,
    MAX_DIRECTIONS, Options, Output, PatternError, Point, SessionOutcome, SessionReport, Trace,
    validate_pattern as validate_directions,
};
use std::time::Duration;
use wasm_bindgen::prelude::*;

/// Runs an operation on a pattern and returns an error code with an index, or
/// `u32::MAX` without one. The length is checked first, then the codes.
fn pattern_result(
    values: &[u32],
    operation: impl FnOnce(&[Direction]) -> Result<(), PatternError>,
) -> Vec<u32> {
    let result = if values.len() > MAX_DIRECTIONS {
        Err(PatternError::TooLong)
    } else {
        match directions(values) {
            Ok(pattern) => operation(&pattern),
            Err(index) => return vec![4, index as u32],
        }
    };
    match result {
        Ok(()) => vec![0, u32::MAX],
        Err(PatternError::Empty) => vec![1, u32::MAX],
        Err(PatternError::TooLong) => vec![2, u32::MAX],
        Err(PatternError::RepeatedDirection { index }) => vec![3, index as u32],
    }
}

#[wasm_bindgen(js_name = rawValidatePattern)]
pub fn validate_pattern(values: &[u32]) -> Vec<u32> {
    pattern_result(values, validate_directions)
}

/// Returns the index of the first invalid code as the error.
fn directions(values: &[u32]) -> Result<Vec<Direction>, usize> {
    values
        .iter()
        .enumerate()
        .map(|(index, &code)| Direction::try_from(code).map_err(|_| index))
        .collect()
}

fn known_directions(values: &[u32]) -> Result<Vec<Direction>, String> {
    directions(values).map_err(|_| InvalidDirection.to_string())
}

fn commands(path: &Path) -> Vec<f64> {
    let mut values = Vec::new();
    for command in &path.commands {
        match command {
            PathCommand::Move(point) => values.extend([1., point.x, point.y]),
            PathCommand::Line(point) => values.extend([2., point.x, point.y]),
            PathCommand::Cubic {
                control1,
                control2,
                to,
            } => values.extend([
                3., control1.x, control1.y, control2.x, control2.y, to.x, to.y,
            ]),
            PathCommand::Close => values.push(4.),
        }
    }
    values
}

/// Rounds up, so that a deadline read in milliseconds has always passed when it returns.
fn nanoseconds(milliseconds: f64) -> Result<u64, String> {
    if !milliseconds.is_finite() || milliseconds < 0. {
        return Err("time must be finite and not negative".into());
    }
    Ok((milliseconds * 1_000_000.).ceil() as u64)
}

/// Infinity means no limit.
fn limit(milliseconds: f64) -> Result<Option<Duration>, String> {
    if milliseconds == f64::INFINITY {
        return Ok(None);
    }
    Ok(Some(Duration::from_nanos(nanoseconds(milliseconds)?)))
}

/// Missing values fall back to the defaults of the Rust crate.
fn options(
    start_distance: Option<f64>,
    turn_distance: Option<f64>,
    max_points: Option<usize>,
    max_directions: Option<usize>,
    time_limit_ms: Option<f64>,
    idle_limit_ms: Option<f64>,
) -> Result<Options, String> {
    let defaults = Options::default();
    Ok(Options {
        start_distance: start_distance.unwrap_or(defaults.start_distance),
        turn_distance: turn_distance.unwrap_or(defaults.turn_distance),
        time_limit: time_limit_ms.map_or(Ok(defaults.time_limit), limit)?,
        idle_limit: idle_limit_ms.map_or(Ok(defaults.idle_limit), limit)?,
        max_points: max_points.unwrap_or(defaults.max_points),
        max_directions: max_directions.unwrap_or(defaults.max_directions),
        button: 0,
        pass_through_when_empty: true,
    })
}

#[wasm_bindgen]
pub struct RawUpdate {
    matched: Option<u32>,
    trace: Option<Trace>,
    active: bool,
    deadline_ms: Option<f64>,
    discard_pending_visible_trace: bool,
    expired: bool,
    last_session: Option<SessionReport>,
}

#[wasm_bindgen]
pub struct RawTrace {
    trace: Trace,
}
#[wasm_bindgen]
impl RawTrace {
    pub fn directions(&self) -> Vec<u8> {
        self.trace.directions.iter().map(|d| *d as u8).collect()
    }
    pub fn coordinates(&self) -> Vec<f64> {
        self.trace
            .endpoints
            .iter()
            .copied()
            .chain(self.trace.tail)
            .flat_map(|p| [p.x, p.y])
            .collect()
    }
}

#[wasm_bindgen]
pub struct RawSessionReport {
    report: SessionReport,
}
#[wasm_bindgen]
impl RawSessionReport {
    #[wasm_bindgen(getter)]
    pub fn generation(&self) -> u64 {
        self.report.generation
    }
    #[wasm_bindgen(getter)]
    pub fn outcome(&self) -> u32 {
        self.report.outcome as u32
    }
    #[wasm_bindgen(getter, js_name = elapsedMs)]
    pub fn elapsed_ms(&self) -> f64 {
        self.report.elapsed.as_nanos() as f64 / 1_000_000.
    }
    #[wasm_bindgen(getter, js_name = idleMs)]
    pub fn idle_ms(&self) -> f64 {
        self.report.idle.as_nanos() as f64 / 1_000_000.
    }
    #[wasm_bindgen(getter, js_name = pointCount)]
    pub fn point_count(&self) -> u64 {
        self.report.point_count
    }
    #[wasm_bindgen(getter, js_name = maxDistance)]
    pub fn max_distance(&self) -> f64 {
        self.report.max_distance
    }
    #[wasm_bindgen(getter)]
    pub fn captured(&self) -> bool {
        self.report.captured
    }
    #[wasm_bindgen(getter)]
    pub fn recording(&self) -> bool {
        self.report.recording
    }
    #[wasm_bindgen(getter, js_name = rejectedDirection)]
    pub fn rejected_direction(&self) -> Option<u8> {
        self.report.rejected_direction.map(|d| d as u8)
    }
    pub fn directions(&self) -> Vec<u8> {
        self.report.directions.iter().map(|d| *d as u8).collect()
    }
}

#[wasm_bindgen]
impl RawUpdate {
    #[wasm_bindgen(js_name = takeLastSession)]
    pub fn take_last_session(&mut self) -> Option<RawSessionReport> {
        self.last_session
            .take()
            .map(|report| RawSessionReport { report })
    }
    #[wasm_bindgen(getter)]
    pub fn matched(&self) -> Option<u32> {
        self.matched
    }
    #[wasm_bindgen(getter)]
    pub fn active(&self) -> bool {
        self.active
    }
    #[wasm_bindgen(getter, js_name = deadlineMs)]
    pub fn deadline_ms(&self) -> Option<f64> {
        self.deadline_ms
    }
    #[wasm_bindgen(getter, js_name = discardPendingTrace)]
    pub fn discard_pending_visible_trace(&self) -> bool {
        self.discard_pending_visible_trace
    }
    #[wasm_bindgen(getter)]
    pub fn expired(&self) -> bool {
        self.expired
    }
    #[wasm_bindgen(js_name = takeTrace)]
    pub fn take_trace(&mut self) -> Option<RawTrace> {
        self.trace.take().map(|trace| RawTrace { trace })
    }
}

#[wasm_bindgen]
pub struct RawSession {
    engine: Engine,
    last_time: u64,
}

#[wasm_bindgen]
impl RawSession {
    #[wasm_bindgen(constructor)]
    pub fn new(
        start_distance: Option<f64>,
        turn_distance: Option<f64>,
        max_points: Option<usize>,
        max_directions: Option<usize>,
        time_limit_ms: Option<f64>,
        idle_limit_ms: Option<f64>,
        recording: bool,
    ) -> Result<Self, String> {
        let options = options(
            start_distance,
            turn_distance,
            max_points,
            max_directions,
            time_limit_ms,
            idle_limit_ms,
        )?;
        let mut engine = Engine::new(options).map_err(|error| error.to_string())?;
        engine.step(Event::Start, 0);
        engine.step(Event::Recording(recording), 0);
        Ok(Self {
            engine,
            last_time: 0,
        })
    }

    pub fn register(&mut self, values: &[u32], identifier: u32) -> Vec<u32> {
        pattern_result(values, |pattern| {
            self.engine
                .matcher_mut()
                .register(pattern, u64::from(identifier))
        })
    }

    pub fn remove(&mut self, pattern: &[u32]) -> Result<Option<u32>, String> {
        Ok(self
            .engine
            .matcher_mut()
            .remove(&known_directions(pattern)?)
            .map(|id| id as u32))
    }

    pub fn clear(&mut self) {
        self.engine.matcher_mut().clear();
    }

    #[wasm_bindgen(js_name = setRecording)]
    pub fn set_recording(&mut self, enabled: bool, now_ms: f64) -> Result<RawUpdate, String> {
        self.process(Event::Recording(enabled), now_ms)
    }

    #[wasm_bindgen(js_name = setOptions)]
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen passes plain numbers"
    )]
    pub fn set_options(
        &mut self,
        start_distance: Option<f64>,
        turn_distance: Option<f64>,
        max_points: Option<usize>,
        max_directions: Option<usize>,
        time_limit_ms: Option<f64>,
        idle_limit_ms: Option<f64>,
        now_ms: f64,
        restart_limits: bool,
    ) -> Result<RawUpdate, String> {
        let now = self.validated_time(now_ms)?;
        let options = options(
            start_distance,
            turn_distance,
            max_points,
            max_directions,
            time_limit_ms,
            idle_limit_ms,
        )?;
        self.engine
            .set_options(options, now, restart_limits)
            .map_err(|error| error.to_string())?;
        self.last_time = now;
        let output = self.engine.step(Event::Snapshot, now);
        Ok(Self::project(output, false, None))
    }

    pub fn begin(&mut self, x: f64, y: f64, now_ms: f64) -> Result<RawUpdate, String> {
        let point = finite_point(x, y)?;
        self.process(Event::Down { button: 0, point }, now_ms)
    }
    pub fn moved(&mut self, x: f64, y: f64, now_ms: f64) -> Result<RawUpdate, String> {
        self.process(
            Event::Move {
                button: 0,
                point: finite_point(x, y)?,
            },
            now_ms,
        )
    }
    pub fn end(&mut self, x: f64, y: f64, now_ms: f64) -> Result<RawUpdate, String> {
        self.process(
            Event::Up {
                button: 0,
                point: Point { x, y },
            },
            now_ms,
        )
    }
    pub fn cancel(&mut self, now_ms: f64) -> Result<RawUpdate, String> {
        self.process(Event::Cancel, now_ms)
    }
    pub fn tick(&mut self, now_ms: f64) -> Result<RawUpdate, String> {
        self.process(Event::Tick, now_ms)
    }
}

impl RawSession {
    fn validated_time(&self, now_ms: f64) -> Result<u64, String> {
        let now = nanoseconds(now_ms)?;
        if now < self.last_time {
            return Err("time must not go backwards".into());
        }
        Ok(now)
    }

    fn process(&mut self, event: Event, now_ms: f64) -> Result<RawUpdate, String> {
        let now = self.validated_time(now_ms)?;
        let released = matches!(event, Event::Up { .. });
        // An unchanged release can hide the trace without publishing it again.
        let previous = released
            .then(|| self.engine.trace())
            .filter(|trace| trace.visible)
            .cloned();
        self.last_time = now;
        let output = self.engine.step(event, now);
        Ok(Self::project(output, released, previous))
    }

    fn project(output: Output, released: bool, previous: Option<Trace>) -> RawUpdate {
        // Pass-through releases can still carry an earlier completed session report.
        let completed = released
            && output.disposition == Disposition::Consume
            && output.last_session.as_ref().is_some_and(|report| {
                matches!(
                    report.outcome,
                    SessionOutcome::Matched | SessionOutcome::Recorded | SessionOutcome::Unmatched
                )
            });
        let mut matched = None;
        let mut final_trace = None;
        for effect in output.effects {
            match effect {
                Effect::Publish { trace, .. } if completed && trace.visible => {
                    final_trace = Some(trace)
                }
                Effect::Match(identifier) => matched = Some(identifier as u32),
                _ => {}
            }
        }
        let trace = output
            .trace
            .visible
            .then_some(output.trace)
            .or(final_trace)
            .or(previous.filter(|_| completed && !output.discard_pending_visible_trace));
        RawUpdate {
            matched,
            trace: trace.filter(|trace| !trace.directions.is_empty()),
            active: output.stage != InputStage::Idle,
            deadline_ms: output.deadline_ns.map(|time| time as f64 / 1_000_000.),
            discard_pending_visible_trace: output.discard_pending_visible_trace,
            expired: output.status.failure == Some(Failure::Expired),
            last_session: output.last_session,
        }
    }
}

#[wasm_bindgen(js_name = rawLiveTrace)]
pub fn raw_live_trace(
    values: &[u32],
    coordinates: &[f64],
    has_tail: bool,
    radius_scale: f64,
) -> Result<Vec<f64>, String> {
    let (pairs, []) = coordinates.as_chunks::<2>() else {
        return Err("coordinates must come in pairs".into());
    };
    let mut points: Vec<_> = pairs.iter().map(|&[x, y]| Point { x, y }).collect();
    let tail = if has_tail { points.pop() } else { None };
    live_trace(
        &known_directions(values)?,
        &points,
        tail,
        CornerStyle { radius_scale },
    )
    .map(|path| commands(&path))
    .map_err(|error| error.to_string())
}

fn finite_point(x: f64, y: f64) -> Result<Point, String> {
    let point = Point { x, y };
    if point.is_finite() {
        Ok(point)
    } else {
        Err("coordinates must be finite".into())
    }
}

#[wasm_bindgen]
pub struct RawPattern {
    stroke: Vec<f64>,
    arrowhead: Vec<f64>,
}

#[wasm_bindgen]
impl RawPattern {
    #[wasm_bindgen(js_name = takeStroke)]
    pub fn take_stroke(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.stroke)
    }
    #[wasm_bindgen(js_name = takeArrowhead)]
    pub fn take_arrowhead(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.arrowhead)
    }
}

#[wasm_bindgen(js_name = rawPattern)]
pub fn raw_pattern(
    values: &[u32],
    width: f64,
    height: f64,
    padding: Option<f64>,
    line_width: Option<f64>,
    arrowhead: Option<bool>,
    radius_scale: Option<f64>,
) -> Result<RawPattern, String> {
    let defaults = PatternLayout::new(width, height);
    let layout = PatternLayout {
        padding: padding.unwrap_or(defaults.padding),
        line_width: line_width.unwrap_or(defaults.line_width),
        arrowhead: arrowhead.unwrap_or(defaults.arrowhead),
        corners: radius_scale.map_or(defaults.corners, |radius_scale| CornerStyle {
            radius_scale,
        }),
        ..defaults
    };
    let path = pattern(&known_directions(values)?, layout).map_err(|error| error.to_string())?;
    Ok(RawPattern {
        stroke: commands(&path.stroke),
        arrowhead: path.arrowhead.as_ref().map(commands).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> RawSession {
        RawSession::new(None, None, None, None, None, None, false).unwrap()
    }

    #[test]
    fn final_match_keeps_the_final_geometry_after_native_hide() {
        let expected = live_trace(
            &[Direction::Down, Direction::Right],
            &[
                Point { x: 30., y: 35. },
                Point { x: 30., y: 100. },
                Point { x: 150., y: 100. },
            ],
            Some(Point { x: 150., y: 100. }),
            CornerStyle::default(),
        )
        .unwrap();
        // Aligned moves leave the final release unchanged when enough samples
        // have already been published. Both paths must return terminal geometry.
        for previous_x in [100., 150.] {
            let mut session = session();
            assert_eq!(session.register(&[2, 4], 7)[0], 0);
            session.begin(30., 35., 0.).unwrap();
            session.moved(30., 100., 10.).unwrap();
            session.moved(previous_x, 100., 20.).unwrap();
            let mut result = session.end(150., 100., 30.).unwrap();
            assert_eq!(result.matched(), Some(7));
            assert!(!result.active());
            let trace = result.take_trace().unwrap();
            assert_eq!(trace.directions(), [2, 4]);
            assert_eq!(
                raw_live_trace(&[2, 4], &trace.coordinates(), true, 1.).unwrap(),
                commands(&expected),
            );
        }
    }

    #[test]
    fn unmatched_release_returns_final_geometry_without_reviving_it_on_later_releases() {
        let mut session = session();
        assert_eq!(session.register(&[4, 2], 7)[0], 0);
        session.begin(0., 0., 0.).unwrap();
        session.moved(40., 0., 1.).unwrap();
        let mut result = session.end(50., 0., 2.).unwrap();
        assert_eq!(result.matched(), None);
        assert_eq!(
            result.take_trace().unwrap().coordinates(),
            [0., 0., 50., 0., 50., 0.]
        );
        let report = result.last_session.unwrap();
        assert_eq!(report.outcome, SessionOutcome::Unmatched);
        assert_eq!(report.directions.as_ref(), &[Direction::Right]);

        let mut duplicate = session.end(60., 0., 3.).unwrap();
        assert_eq!(duplicate.last_session.as_ref(), Some(&report));
        assert_eq!(duplicate.matched(), None);
        assert!(duplicate.take_trace().is_none());

        let pending = session.begin(100., 100., 4.).unwrap();
        assert_eq!(pending.last_session.as_ref(), Some(&report));
        let mut clicked = session.end(101., 100., 5.).unwrap();
        assert_eq!(clicked.matched(), None);
        assert!(clicked.take_trace().is_none());
        let clicked = clicked.last_session.unwrap();
        assert_ne!(clicked.generation, report.generation);
        assert_eq!(clicked.outcome, SessionOutcome::BelowThreshold);
        assert!(clicked.directions.is_empty());
    }

    #[test]
    fn recording_can_publish_its_first_trace_on_release() {
        let mut session = session();
        session.set_recording(true, 0.).unwrap();
        session.begin(0., 0., 1.).unwrap();
        assert!(session.moved(5., 0., 2.).unwrap().take_trace().is_none());
        let mut result = session.end(15., 0., 3.).unwrap();
        assert_eq!(result.matched(), None);
        assert_eq!(
            result.take_trace().unwrap().coordinates(),
            [0., 0., 15., 0., 15., 0.]
        );
    }
}
