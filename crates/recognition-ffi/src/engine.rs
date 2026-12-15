use pointer_gesture_recognition::{
    Configuration, Direction, Effect, Engine, Event as InputEvent, Matcher, Output, Point,
    SessionReport, Status, Trace,
};

pub const POINTER_GESTURE_RECOGNITION_PREPARE_REPLACEMENT_PRESS: u32 = 11;
pub const POINTER_GESTURE_RECOGNITION_PRESS_WITH_POLICY: u32 = 12;

/// Distances are finite/nonnegative and maximum_points is positive. Raw traces
/// obey that limit, and replay retains at least the origin and latest location.
/// Zero durations disable limits. Pass_empty is 0/1, and button is a host-defined
/// ID. Neither field changes after construction.
#[repr(C)]
pub struct Config {
    pub start_distance: f64,
    pub change_distance: f64,
    pub total_ns: u64,
    pub idle_ns: u64,
    pub maximum_points: usize,
    pub button: u32,
    pub pass_empty: u32,
    pub maximum_directions: usize,
}
impl Config {
    pub(crate) fn decode(self) -> Option<Configuration> {
        (self.pass_empty <= 1).then_some(Configuration {
            start_distance: self.start_distance,
            change_distance: self.change_distance,
            total_duration_ns: self.total_ns,
            idle_duration_ns: self.idle_ns,
            maximum_points: self.maximum_points,
            maximum_directions: self.maximum_directions,
            button: self.button,
            passes_through_empty_matcher: self.pass_empty != 0,
        })
    }
}
/// Kinds: down=1, move=2, up=3, cancel=4, stop=5, start=6, recording=7,
/// host policy=8, snapshot=9, timer-tick=10, prepare replacement press=11,
/// press with policy=12.
/// Control events ignore pointer coordinates. Preparation expires deadlines
/// and recovers remaining input as superseded without admitting a new press.
/// Deliver recovery before resolving new policy and submitting button-down.
/// Non-finite down/move points pass through. A non-finite up for retained input
/// consumes the release, interrupts without matching and recovers finite history.
/// Unretained or unrelated-button releases pass through. Unknown kinds return
/// null without changing the engine. Now_ns is relative monotonic nanoseconds.
/// Value is nonzero for recording. Policy bits are enabled=1 and modifiers=2.
/// Kind 8 sets the default for subsequent presses. Kind 12 applies these two
/// bits to this down only. Any other bits on kind 12 cause a null result.
/// Tick expires deadlines. Snapshot reads state without expiring input.
#[repr(C)]
pub struct Event {
    pub kind: u32,
    pub button: u32,
    pub x: f64,
    pub y: f64,
    pub now_ns: u64,
    pub value: u32,
}
impl Event {
    fn point(&self) -> Point {
        Point {
            x: self.x,
            y: self.y,
        }
    }

    fn decode(&self) -> Option<InputEvent> {
        match self.kind {
            1 => Some(InputEvent::Down {
                button: self.button,
                point: self.point(),
            }),
            2 => Some(InputEvent::Move {
                button: self.button,
                point: self.point(),
            }),
            3 => Some(InputEvent::Up {
                button: self.button,
                point: self.point(),
            }),
            4 => Some(InputEvent::Cancel),
            5 => Some(InputEvent::Stop),
            6 => Some(InputEvent::Start),
            7 => Some(InputEvent::Recording(self.value != 0)),
            8 => Some(InputEvent::Policy {
                enabled: self.value & 1 != 0,
                modifiers_satisfied: self.value & 2 != 0,
            }),
            9 => Some(InputEvent::Snapshot),
            10 => Some(InputEvent::Tick),
            _ => None,
        }
    }
}
#[repr(C)]
#[derive(Default)]
pub struct DirectionsView {
    data: *const u32,
    count: usize,
}
#[repr(C)]
#[derive(Default)]
pub struct PointsView {
    data: *const Point,
    count: usize,
}
/// Last completed retained session. Outcomes: matched=1, recorded=2,
/// below-threshold=3, unmatched=4, unmatched-prefix=5, cancelled=6, stopped=7,
/// superseded=8, total-deadline=9, idle-deadline=10, invalid-release=11,
/// direction-limit=12. Ordinary clicks are below-threshold.
/// The report measures admitted finite input. It retains no coordinates and
/// confirms neither OS replay nor command execution. Generation wraps locally
/// and never returns zero. Rejected_direction zero means none. The report
/// persists across snapshots and new presses until another session completes.
#[repr(C)]
#[derive(Default)]
pub struct SessionReportView {
    present: u32,
    outcome: u32,
    captured: u32,
    recording: u32,
    rejected_direction: u32,
    generation: u64,
    elapsed_ns: u64,
    idle_ns: u64,
    point_count: u64,
    maximum_axis_distance: f64,
    directions: DirectionsView,
}

fn session_report_view(report: Option<&SessionReport>) -> SessionReportView {
    match report {
        Some(report) => SessionReportView {
            present: 1,
            outcome: report.outcome as u32,
            captured: u32::from(report.captured),
            recording: u32::from(report.recording),
            rejected_direction: report.rejected_direction.map_or(0, |d| d as u32),
            generation: report.generation,
            elapsed_ns: report.elapsed_ns,
            idle_ns: report.idle_ns,
            point_count: report.point_count,
            maximum_axis_distance: report.maximum_axis_distance,
            directions: directions(&report.directions),
        },
        None => SessionReportView::default(),
    }
}
/// Disposition: pass-through=0, consume=1, control/no physical input=2.
/// Stage: idle=0, pending threshold=1, capturing=2.
/// Input_generation is zero when idle, otherwise a nonzero wrapping session ID.
/// Discard_visible clears a host-coalesced visible update after interruption.
/// When deadline_present is set, schedule a tick at absolute deadline_ns.
#[repr(C)]
pub struct FrameView {
    disposition: u32,
    stage: u32,
    input_generation: u64,
    discard_visible: u32,
    state: StateView,
    session_report: SessionReportView,
    effect_count: usize,
    deadline_present: u32,
    deadline_ns: u64,
}
#[repr(C)]
#[derive(Default)]
pub struct TraceView {
    visible: u32,
    directions: DirectionsView,
    endpoints: PointsView,
    raw: PointsView,
    tail_present: u32,
    tail: Point,
}
/// An independent trace owner and the immutable view it keeps alive.
#[repr(C)]
pub struct TraceSnapshot {
    pub owner: *mut Trace,
    pub view: TraceView,
}
/// Status and trace at a publication or at the end of a frame.
/// Failure: none=0, disabled=1, modifiers=2, expired=3.
#[repr(C)]
#[derive(Default)]
pub struct StateView {
    ready: u32,
    capturing: u32,
    recording: u32,
    failure: u32,
    recorded: DirectionsView,
    trace: TraceView,
}
/// Deliver in order: click=1, complete drag=2, held drag start=3, release=4,
/// host command match=5, trace/status publication=6. A held drag start leaves the
/// real release to pass through. Match_value accepts every uint64_t, including zero.
/// Only fields for the current kind are meaningful. Publication status can differ
/// from the final frame. Trace views borrow their containing frame.
#[repr(C)]
#[derive(Default)]
pub struct EffectView {
    kind: u32,
    button: u32,
    match_value: u64,
    points: PointsView,
    state: StateView,
}
fn points(value: &[Point]) -> PointsView {
    PointsView {
        data: if value.is_empty() {
            std::ptr::null()
        } else {
            value.as_ptr()
        },
        count: value.len(),
    }
}
fn directions(value: &[Direction]) -> DirectionsView {
    DirectionsView {
        data: if value.is_empty() {
            std::ptr::null()
        } else {
            value.as_ptr().cast()
        },
        count: value.len(),
    }
}
fn state_view(status: &Status, trace: &Trace) -> StateView {
    StateView {
        ready: u32::from(status.ready),
        capturing: u32::from(status.capturing),
        recording: u32::from(status.recording),
        failure: status.failure.map_or(0, |failure| failure as u32),
        recorded: directions(&status.recorded_directions),
        trace: trace_view(trace),
    }
}

fn trace_view(trace: &Trace) -> TraceView {
    TraceView {
        visible: u32::from(trace.visible),
        directions: directions(&trace.directions),
        endpoints: points(&trace.endpoints),
        raw: points(&trace.raw_points),
        tail_present: u32::from(trace.tail.is_some()),
        tail: trace.tail.unwrap_or_default(),
    }
}

impl EffectView {
    fn from_effect(effect: &Effect) -> Self {
        let mut view = Self::default();
        match effect {
            Effect::Click { button, point } => {
                view.kind = 1;
                view.button = *button;
                view.points = points(std::slice::from_ref(point));
            }
            Effect::Drag {
                button,
                points: value,
            } => {
                view.kind = 2;
                view.button = *button;
                view.points = points(value);
            }
            Effect::DragStart {
                button,
                points: value,
            } => {
                view.kind = 3;
                view.button = *button;
                view.points = points(value);
            }
            Effect::Release { button, point } => {
                view.kind = 4;
                view.button = *button;
                view.points = points(std::slice::from_ref(point));
            }
            Effect::Match(value) => {
                view.kind = 5;
                view.match_value = *value;
            }
            Effect::Publish { status, trace } => {
                view.kind = 6;
                view.state = state_view(status, trace);
            }
        }
        view
    }
}
fn frame_view(frame: &Output) -> FrameView {
    FrameView {
        disposition: frame.disposition as u32,
        stage: frame.stage as u32,
        input_generation: frame.input_generation,
        discard_visible: u32::from(frame.discard_pending_visible_trace),
        state: state_view(&frame.status, &frame.trace),
        session_report: session_report_view(frame.last_session.as_ref()),
        effect_count: frame.effects.len(),
        deadline_present: u32::from(frame.deadline_ns.is_some()),
        deadline_ns: frame.deadline_ns.unwrap_or(0),
    }
}

/// Return an owned engine, or null for invalid configuration.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_engine_create(config: Config) -> *mut Engine {
    config
        .decode()
        .and_then(|c| Engine::new(c).ok())
        .map_or(std::ptr::null_mut(), |e| Box::into_raw(Box::new(e)))
}
/// Result: unchanged=0, updated=1, invalid configuration or immutable policy change=2.
///
/// # Safety
/// The engine is live and exclusively accessed; button and empty-matcher policy are immutable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_engine_update_tuning(
    engine: *mut Engine,
    config: Config,
    now_ns: u64,
    reset_unchanged: u32,
) -> u32 {
    match config.decode().and_then(|c| {
        unsafe { &mut *engine }
            .update_tuning(c, now_ns, reset_unchanged != 0)
            .ok()
    }) {
        Some(false) => 0,
        Some(true) => 1,
        None => 2,
    }
}
/// # Safety
/// Destroy a null or live exclusive engine exactly once. This only frees memory.
/// Obtain Stop output and deliver recovery before tearing down a host input adapter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_engine_destroy(engine: *mut Engine) {
    if !engine.is_null() {
        drop(unsafe { Box::from_raw(engine) });
    }
}
/// Frames own their storage and remain valid after later calls and engine destruction.
///
/// # Safety
/// The engine is live and exclusive. Destroy each owned frame exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_engine_step(
    engine: *mut Engine,
    event: Event,
) -> *mut Output {
    let output = match event.kind {
        POINTER_GESTURE_RECOGNITION_PREPARE_REPLACEMENT_PRESS => {
            unsafe { &mut *engine }.prepare_replacement_press(event.now_ns)
        }
        POINTER_GESTURE_RECOGNITION_PRESS_WITH_POLICY if event.value <= 3 => {
            unsafe { &mut *engine }.press(
                event.button,
                event.point(),
                event.now_ns,
                event.value & 1 != 0,
                event.value & 2 != 0,
            )
        }
        _ => {
            let Some(input) = event.decode() else {
                return std::ptr::null_mut();
            };
            unsafe { &mut *engine }.step(input, event.now_ns)
        }
    };
    Box::into_raw(Box::new(output))
}
/// Retain the immutable trie in O(1). Active input keeps its captured matcher.
///
/// # Safety
/// The engine is live/exclusive; the matcher is live and immutable for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_engine_use_matcher(
    engine: *mut Engine,
    matcher: *const Matcher,
) {
    unsafe { &mut *engine }.use_matcher(unsafe { &*matcher });
}
/// # Safety
/// The frame is live. Returned immutable views borrow it until destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_frame_view(frame: *const Output) -> FrameView {
    frame_view(unsafe { &*frame })
}
/// # Safety
/// The frame is live; effect views borrow the same frame, including single points.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_frame_effect(
    frame: *const Output,
    index: usize,
) -> EffectView {
    unsafe { &*frame }
        .effects
        .get(index)
        .map_or_else(EffectView::default, EffectView::from_effect)
}

/// Retain the immutable trace from a publication effect. Select the frame's
/// final trace with the index equal to its effect count. Other selections return
/// a null owner. The retained buffers share the original allocation and stay
/// valid after the engine and frame are destroyed.
///
/// # Safety
/// The frame is live. Destroy the returned owner exactly once after all readers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_frame_copy_trace(
    frame: *const Output,
    index: usize,
) -> TraceSnapshot {
    let frame = unsafe { &*frame };
    let trace = if index == frame.effects.len() {
        Some(&frame.trace)
    } else {
        match frame.effects.get(index) {
            Some(Effect::Publish { trace, .. }) => Some(trace),
            _ => None,
        }
    };
    trace.map_or_else(
        || TraceSnapshot {
            owner: std::ptr::null_mut(),
            view: TraceView::default(),
        },
        |trace| {
            let owner = Box::new(trace.clone());
            let view = trace_view(&owner);
            TraceSnapshot {
                owner: Box::into_raw(owner),
                view,
            }
        },
    )
}

/// Compare two live immutable trace snapshots by value.
///
/// # Safety
/// Both owners must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_trace_equals(
    first: *const Trace,
    second: *const Trace,
) -> u32 {
    let (first, second) = unsafe { (&*first, &*second) };
    u32::from(
        first.visible == second.visible
            && first.tail == second.tail
            && (std::sync::Arc::ptr_eq(&first.directions, &second.directions)
                || first.directions == second.directions)
            && (std::sync::Arc::ptr_eq(&first.endpoints, &second.endpoints)
                || first.endpoints == second.endpoints)
            && (std::sync::Arc::ptr_eq(&first.raw_points, &second.raw_points)
                || first.raw_points == second.raw_points),
    )
}

/// # Safety
/// Destroy a null or live owned trace exactly once, after all readers finish.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_trace_destroy(trace: *mut Trace) {
    if !trace.is_null() {
        drop(unsafe { Box::from_raw(trace) });
    }
}

/// # Safety
/// Destroy a null or live owned frame exactly once, after all readers finish.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_frame_destroy(frame: *mut Output) {
    if !frame.is_null() {
        drop(unsafe { Box::from_raw(frame) });
    }
}

#[cfg(test)]
mod destruction_tests {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    struct CountingAllocator;
    thread_local! {
        static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
    }
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|count| {
                if let Some(value) = count.get() {
                    count.set(Some(value + 1));
                }
            });
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            unsafe { System.dealloc(pointer, layout) }
        }
    }
    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    #[test]
    fn memory_only_engine_destruction_allocates_no_frames() {
        let mut measured = [0; 3];
        for (stage, measured_allocations) in measured.iter_mut().enumerate() {
            let engine = pointer_gesture_recognition_engine_create(Config {
                start_distance: 10.0,
                change_distance: 5.0,
                total_ns: 0,
                idle_ns: 0,
                maximum_points: 256,
                maximum_directions: 64,
                button: 1,
                pass_empty: 0,
            });
            assert!(!engine.is_null());
            unsafe {
                let event = |kind, x, value| Event {
                    kind,
                    button: 1,
                    x,
                    y: 0.0,
                    now_ns: 0,
                    value,
                };
                if stage > 0 {
                    pointer_gesture_recognition_frame_destroy(
                        pointer_gesture_recognition_engine_step(engine, event(6, 0.0, 0)),
                    );
                    pointer_gesture_recognition_frame_destroy(
                        pointer_gesture_recognition_engine_step(engine, event(7, 0.0, 1)),
                    );
                    pointer_gesture_recognition_frame_destroy(
                        pointer_gesture_recognition_engine_step(engine, event(1, 0.0, 0)),
                    );
                }
                if stage > 1 {
                    pointer_gesture_recognition_frame_destroy(
                        pointer_gesture_recognition_engine_step(engine, event(2, 40.0, 0)),
                    );
                }
                let saved = pointer_gesture_recognition_engine_step(engine, event(9, 0.0, 0));
                let view = pointer_gesture_recognition_frame_view(saved);
                ALLOCATIONS.with(|count| count.set(Some(0)));
                pointer_gesture_recognition_engine_destroy(engine);
                let allocations = ALLOCATIONS.with(|count| count.replace(None).unwrap());
                *measured_allocations = allocations;
                assert_eq!(view.stage as usize, stage);
                if stage == 2 {
                    assert_eq!(*view.state.trace.directions.data, Direction::Right as u32);
                    assert_eq!((*view.state.trace.endpoints.data.add(1)).x, 40.0);
                }
                pointer_gesture_recognition_frame_destroy(saved);
            }
        }
        assert_eq!(measured, [0; 3], "stopped/pending/capturing");
        unsafe { pointer_gesture_recognition_engine_destroy(std::ptr::null_mut()) };
    }
}
