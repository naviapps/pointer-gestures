use crate::Direction;
use std::{sync::Arc, time::Duration};

/// How a held press ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SessionOutcome {
    /// The stroke matched a pattern.
    Matched = 1,
    /// The stroke was recorded.
    Recorded = 2,
    /// It was a click or a short movement.
    BelowThreshold = 3,
    /// The stroke was only the beginning of a pattern.
    Unmatched = 4,
    /// No pattern starts with these directions.
    UnmatchedPrefix = 5,
    /// It was cancelled.
    Cancelled = 6,
    /// The engine was stopped or closed.
    Stopped = 7,
    /// The button was pressed again without a release.
    Superseded = 8,
    /// The time limit ran out.
    TotalDeadline = 9,
    /// The idle limit ran out.
    IdleDeadline = 10,
    /// The release had no usable location.
    InvalidRelease = 11,
    /// The stroke had too many directions.
    DirectionLimit = 12,
}

/// A summary of a finished stroke or click, without coordinates.
///
/// It describes what the engine decided, not whether a replay arrived or a command ran.
/// Distances use the unit of the supplied points.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionReport {
    /// Identifies the press within its engine. Never zero.
    pub generation: u64,
    /// How it ended.
    pub outcome: SessionOutcome,
    /// Time since the press.
    pub elapsed: Duration,
    /// Time since the pointer last moved.
    pub idle: Duration,
    /// How many positions were received, including the press and the release.
    pub point_count: u64,
    /// The farthest the pointer got from the press, horizontally or vertically.
    pub max_distance: f64,
    /// Whether a stroke started.
    pub captured: bool,
    /// Whether it was being recorded.
    pub recording: bool,
    /// The accepted directions.
    pub directions: Arc<[Direction]>,
    /// The direction that ended the stroke, because no pattern continues with it or the
    /// limit was reached.
    pub rejected_direction: Option<Direction>,
}
