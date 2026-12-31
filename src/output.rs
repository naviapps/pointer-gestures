use crate::{Direction, Point, SessionReport};
use std::sync::Arc;

/// What to do with the event that was passed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Disposition {
    /// Deliver it as usual.
    PassThrough = 0,
    /// Hold it back. The effects replace it.
    Consume = 1,
    /// The event was a command, not input.
    Control = 2,
}
/// How far the held button has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum InputStage {
    /// No press is held back.
    Idle = 0,
    /// A press is held back, but the pointer has not moved far enough.
    Pending = 1,
    /// A stroke is being drawn.
    Active = 2,
}
/// Why the latest stroke was not allowed or did not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Failure {
    /// Gestures were disabled by [`Event::Policy`](crate::Event::Policy).
    Disabled = 1,
    /// The required modifier keys were not held.
    ModifiersNotSatisfied = 2,
    /// A time limit ran out.
    Expired = 3,
}
/// The state of the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// Whether the engine is started.
    pub ready: bool,
    /// Whether a stroke is being drawn.
    pub capturing: bool,
    /// Whether the next strokes are recorded instead of matched.
    pub recording: bool,
    /// What went wrong last. The next press clears it.
    pub failure: Option<Failure>,
}
/// The stroke so far. Cloning it is cheap.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trace {
    /// Whether there is a stroke to show.
    pub visible: bool,
    /// The directions, in drawing order.
    pub directions: Arc<[Direction]>,
    /// Where the stroke started, followed by the end of each direction.
    pub endpoints: Arc<[Point]>,
    /// The recorded pointer positions, at most [`Options::max_points`](crate::Options::max_points).
    /// They are published in batches and completely at the end.
    pub raw_points: Arc<[Point]>,
    /// The latest pointer position.
    pub tail: Option<Point>,
}
impl Trace {
    pub(crate) fn snapshot_eq(&self, other: &Self) -> bool {
        // Engine snapshots contain only finite points, so shared immutable
        // buffers compare equal. Check the changing tail before those buffers.
        self.visible == other.visible
            && self.tail == other.tail
            && (Arc::ptr_eq(&self.directions, &other.directions)
                || self.directions == other.directions)
            && (Arc::ptr_eq(&self.endpoints, &other.endpoints) || self.endpoints == other.endpoints)
            && (Arc::ptr_eq(&self.raw_points, &other.raw_points)
                || self.raw_points == other.raw_points)
    }
}
/// Something to do in response to an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Replay the press and release that were held back.
    Click {
        /// The button number.
        button: u32,
        /// Where the button was pressed.
        point: Point,
    },
    /// Replay a whole drag, including its release.
    Drag {
        /// The button number.
        button: u32,
        /// The path, starting at the press.
        points: Arc<[Point]>,
    },
    /// Replay a press and the movement so far. The button stays down, and the rest of
    /// the drag passes through.
    DragStart {
        /// The button number.
        button: u32,
        /// The path so far, starting at the press.
        points: Arc<[Point]>,
    },
    /// Release the button.
    Release {
        /// The button number.
        button: u32,
        /// Where to release it.
        point: Point,
    },
    /// The stroke matched the pattern with this identifier.
    Match(u64),
    /// Show this state before the effects that follow.
    Publish {
        /// The status to show.
        status: Status,
        /// The trace to show or hide.
        trace: Trace,
    },
}
/// The result of one step.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// The latest finished stroke or click. A new [`generation`](SessionReport::generation)
    /// marks a new one.
    pub last_session: Option<SessionReport>,
    /// What to do with the event.
    pub disposition: Disposition,
    /// How far the held button has come.
    pub stage: InputStage,
    /// The status after all effects.
    pub status: Status,
    /// The trace after all effects.
    pub trace: Trace,
    /// Identifies the held press. Zero while no press is held.
    pub input_generation: u64,
    /// Whether a trace you have not drawn yet is outdated and should be dropped.
    pub discard_pending_visible_trace: bool,
    /// When to send [`Event::Tick`](crate::Event::Tick) next, on the clock passed to the
    /// engine.
    pub deadline_ns: Option<u64>,
    /// What to do now, in this order.
    pub effects: Vec<Effect>,
}
