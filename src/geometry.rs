use std::cmp::Ordering;

/// A pointer position. Y grows downward.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    /// Grows to the right.
    pub x: f64,
    /// Grows downward.
    pub y: f64,
}
impl Point {
    /// Whether both coordinates are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// One of the four directions a stroke can run in. The numeric values are stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Direction {
    /// Decreasing y.
    Up = 1,
    /// Increasing y.
    Down = 2,
    /// Decreasing x.
    Left = 3,
    /// Increasing x.
    Right = 4,
}
impl TryFrom<u32> for Direction {
    type Error = InvalidDirection;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Up),
            2 => Ok(Self::Down),
            3 => Ok(Self::Left),
            4 => Ok(Self::Right),
            _ => Err(InvalidDirection),
        }
    }
}
/// The number is not a [`Direction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidDirection;
impl std::fmt::Display for InvalidDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a direction must be from 1 through 4")
    }
}
impl std::error::Error for InvalidDirection {}

/// Dominant-axis movement between two finite locations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Movement {
    /// Dominant cardinal direction, or none for equal absolute axis deltas.
    pub direction: Option<Direction>,
    /// Larger absolute axis delta; extreme finite endpoints can overflow to infinity.
    pub max_delta: f64,
}
pub(crate) fn resolve_movement(start: Point, end: Point) -> Movement {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let ax = dx.abs();
    let ay = dy.abs();
    let dominant = if ax.is_infinite() && ay.is_infinite() {
        half_delta_sum(start.x, end.x).partial_cmp(&half_delta_sum(start.y, end.y))
    } else {
        ax.partial_cmp(&ay)
    };
    let direction = match dominant {
        Some(Ordering::Greater) => Some(if dx >= 0.0 {
            Direction::Right
        } else {
            Direction::Left
        }),
        Some(Ordering::Less) => Some(if dy >= 0.0 {
            Direction::Down
        } else {
            Direction::Up
        }),
        _ => None,
    };
    Movement {
        direction,
        max_delta: ax.max(ay),
    }
}

// An overflowing delta between finite endpoints has opposite signs. Halve
// their magnitudes to fit the sum, and keep its rounding error to resolve ties.
fn half_delta_sum(start: f64, end: f64) -> (f64, f64) {
    let start = start.abs() * 0.5;
    let end = end.abs() * 0.5;
    let (large, small) = (start.max(end), start.min(end));
    let sum = large + small;
    (sum, small - (sum - large))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_axis_deltas_have_no_direction() {
        let movement = resolve_movement(Point { x: 0.0, y: 0.0 }, Point { x: 10.0, y: 10.0 });
        assert_eq!(movement.direction, None);
    }

    #[test]
    fn overflowing_finite_axis_deltas_still_resolve_the_dominant_direction() {
        let max = f64::MAX;
        let point = |x, y| Point { x, y };
        let almost_max = max.next_down();
        for (start, end, expected) in [
            (
                point(-max, -max),
                point(max, max / 2.0),
                Some(Direction::Right),
            ),
            (
                point(max, max),
                point(-max, -max / 2.0),
                Some(Direction::Left),
            ),
            (
                point(-max, -max),
                point(max / 2.0, max),
                Some(Direction::Down),
            ),
            (
                point(max, max),
                point(-max / 2.0, -max),
                Some(Direction::Up),
            ),
            (point(-max, max), point(max, -max), None),
            // Both half-scale deltas also round to the same value.
            (
                point(-almost_max, -almost_max),
                point(almost_max, almost_max.next_down()),
                Some(Direction::Right),
            ),
            (point(-max, 0.0), point(max, max), Some(Direction::Right)),
        ] {
            assert_eq!(
                resolve_movement(start, end),
                Movement {
                    direction: expected,
                    max_delta: f64::INFINITY,
                },
            );
        }
    }
}
