use std::{fmt, time::Duration};

/// The most direction runs a stroke or a registered pattern can have.
pub const MAX_DIRECTIONS: usize = 4096;

/// How an [`Engine`](crate::Engine) turns pointer movement into directions.
///
/// Distances use the same unit as the points you supply and compare the larger
/// of the horizontal and vertical distance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// How far the pointer moves from the press before a gesture starts.
    pub start_distance: f64,
    /// How far the pointer moves from the last turn before a new direction counts.
    pub turn_distance: f64,
    /// Ends a stroke this long after the press.
    pub time_limit: Option<Duration>,
    /// Ends a stroke when the pointer has not moved for this long.
    pub idle_limit: Option<Duration>,
    /// The most points kept for [`Trace::raw_points`](crate::Trace::raw_points) and
    /// for replaying a drag. A replay always keeps the press and the latest point.
    pub max_points: usize,
    /// The most directions in one stroke, from 1 through [`MAX_DIRECTIONS`].
    /// One more direction ends the stroke and gives the input back.
    pub max_directions: usize,
    /// The button that draws. Native input uses 0 for left, 1 for right and 2 for
    /// middle. It cannot change after the engine is created.
    pub button: u32,
    /// Whether presses pass straight through while no pattern is registered.
    /// Recording still captures them. It cannot change after the engine is created.
    pub pass_through_when_empty: bool,
}

impl Default for Options {
    /// The right button with a one second time limit.
    fn default() -> Self {
        Self {
            start_distance: 10.0,
            turn_distance: 25.0,
            time_limit: Some(Duration::from_secs(1)),
            idle_limit: None,
            max_points: 256,
            max_directions: 64,
            button: 1,
            pass_through_when_empty: true,
        }
    }
}

impl Options {
    /// Reports the first invalid field, in declaration order.
    pub fn validate(&self) -> Result<(), InvalidOptions> {
        let distance = |value: f64| value.is_finite() && value >= 0.0;
        if !distance(self.start_distance) {
            Err(InvalidOptions::StartDistance)
        } else if !distance(self.turn_distance) {
            Err(InvalidOptions::TurnDistance)
        } else if self.time_limit == Some(Duration::ZERO) {
            Err(InvalidOptions::TimeLimit)
        } else if self.idle_limit == Some(Duration::ZERO) {
            Err(InvalidOptions::IdleLimit)
        } else if self.max_points == 0 {
            Err(InvalidOptions::MaxPoints)
        } else if !(1..=MAX_DIRECTIONS).contains(&self.max_directions) {
            Err(InvalidOptions::MaxDirections)
        } else {
            Ok(())
        }
    }
}

/// The option that was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InvalidOptions {
    /// The start distance is negative or not finite.
    StartDistance,
    /// The turn distance is negative or not finite.
    TurnDistance,
    /// The time limit is zero.
    TimeLimit,
    /// The idle limit is zero.
    IdleLimit,
    /// The point limit is zero, or larger than native input supports.
    MaxPoints,
    /// The direction limit is outside 1 through [`MAX_DIRECTIONS`].
    MaxDirections,
    /// The button is not supported, or differs from the one the engine was created with.
    Button,
    /// The empty-matcher behavior differs from the one the engine was created with.
    PassThroughWhenEmpty,
}

impl fmt::Display for InvalidOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::StartDistance => "start distance must be finite and not negative",
            Self::TurnDistance => "turn distance must be finite and not negative",
            Self::TimeLimit => "time limit must be longer than zero",
            Self::IdleLimit => "idle limit must be longer than zero",
            Self::MaxPoints => "point limit is out of range",
            Self::MaxDirections => "direction limit must be from 1 through 4096",
            Self::Button => "button is not supported or cannot change",
            Self::PassThroughWhenEmpty => "empty-matcher behavior cannot change",
        })
    }
}

impl std::error::Error for InvalidOptions {}

/// Saturates after about 584 years.
pub(crate) fn nanoseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}
