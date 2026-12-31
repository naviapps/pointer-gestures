use crate::{Direction, Point};

/// One drawing command.
#[derive(Debug, Clone, PartialEq)]
pub enum PathCommand {
    /// Start a new subpath here.
    Move(Point),
    /// Draw a line to this point.
    Line(Point),
    /// Draw a cubic Bézier curve.
    Cubic {
        /// First control point.
        control1: Point,
        /// Second control point.
        control2: Point,
        /// The end of the curve.
        to: Point,
    },
    /// Draw back to the start of the subpath.
    Close,
}

/// A list of drawing commands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    /// Commands in drawing order.
    pub commands: Vec<PathCommand>,
}

/// How turns are rounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerStyle {
    /// Multiplies the largest corner radius, which is 24 units for live traces. Zero
    /// keeps turns sharp.
    pub radius_scale: f64,
}

impl Default for CornerStyle {
    fn default() -> Self {
        Self { radius_scale: 1.0 }
    }
}

/// Why a path cannot be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    /// There are no directions.
    Empty,
    /// There must be one more point than directions.
    PointCount,
    /// A coordinate is not finite, or the result would not be.
    NonFinite,
}

impl std::fmt::Display for GeometryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "a gesture requires at least one direction",
            Self::PointCount => "points must contain one more element than directions",
            Self::NonFinite => "coordinates or computed geometry are not finite",
        })
    }
}
impl std::error::Error for GeometryError {}

pub(crate) fn non_negative(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}
pub(crate) fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point {
        x: a.x * (1.0 - t) + b.x * t,
        y: a.y * (1.0 - t) + b.y * t,
    }
}
pub(crate) fn vector(d: Direction) -> Point {
    match d {
        Direction::Up => Point { x: 0.0, y: -1.0 },
        Direction::Down => Point { x: 0.0, y: 1.0 },
        Direction::Left => Point { x: -1.0, y: 0.0 },
        Direction::Right => Point { x: 1.0, y: 0.0 },
    }
}
pub(crate) fn offset(p: Point, v: Point, distance: f64) -> Point {
    Point {
        x: p.x + v.x * distance,
        y: p.y + v.y * distance,
    }
}

pub(crate) fn validate_trace_shape(
    directions: &[Direction],
    points: &[Point],
    tail: Option<Point>,
) -> Result<(), GeometryError> {
    if directions.is_empty() {
        return Err(GeometryError::Empty);
    }
    if directions.len().checked_add(1) != Some(points.len()) {
        return Err(GeometryError::PointCount);
    }
    if tail.is_some_and(|point| !point.is_finite()) {
        return Err(GeometryError::NonFinite);
    }
    Ok(())
}

/// Straightens a stroke along its directions and rounds the turns.
///
/// `points` holds the start followed by the end of each direction, and `tail`
/// replaces the last point.
pub fn live_trace(
    directions: &[Direction],
    points: &[Point],
    tail: Option<Point>,
    style: CornerStyle,
) -> Result<Path, GeometryError> {
    validate_trace_shape(directions, points, tail)?;
    if points.iter().any(|point| !point.is_finite()) {
        return Err(GeometryError::NonFinite);
    }
    projected_trace(directions, points, tail, style, std::convert::identity)
}

/// Plan an already validated trace without another pass over its input points.
pub(crate) fn projected_trace(
    directions: &[Direction],
    points: &[Point],
    tail: Option<Point>,
    style: CornerStyle,
    map_point: impl Fn(Point) -> Point,
) -> Result<Path, GeometryError> {
    let point_at = |index| {
        map_point(if index + 1 == points.len() {
            tail.unwrap_or(points[index])
        } else {
            points[index]
        })
    };
    let horizontal = |direction| matches!(direction, Direction::Left | Direction::Right);
    let origin = point_at(0);
    let projected = directions
        .iter()
        .enumerate()
        .scan(origin, |previous, (index, &direction)| {
            let along_x = horizontal(direction);
            let target = if directions
                .get(index + 1)
                .is_some_and(|&next| horizontal(next) != along_x)
            {
                point_at(index + 2)
            } else {
                point_at(index + 1)
            };
            let next = if along_x {
                Point {
                    x: target.x,
                    y: previous.y,
                }
            } else {
                Point {
                    x: previous.x,
                    y: target.y,
                }
            };
            *previous = next;
            Some(next)
        });
    let radius = (24.0 * non_negative(style.radius_scale)).min(f64::MAX);
    rounded_path(std::iter::once(origin).chain(projected), radius)
}

pub(crate) fn rounded_path(
    points: impl IntoIterator<Item = Point>,
    radius: f64,
) -> Result<Path, GeometryError> {
    let mut points = points.into_iter();
    let first = points.next().ok_or(GeometryError::Empty)?;
    let radius = non_negative(radius);
    let mut commands = vec![PathCommand::Move(first)];
    let delta = |from: Point, to: Point| Point {
        x: to.x - from.x,
        y: to.y - from.y,
    };
    let segment = |from, to| {
        let delta = delta(from, to);
        let length = delta.x.hypot(delta.y);
        length
            .is_finite()
            .then_some((delta, length))
            .ok_or(GeometryError::NonFinite)
    };
    let mut previous = first;
    let mut current = points.next();
    let mut incoming = None;
    while let Some(b) = current {
        let a = previous;
        let Some(c) = points.next() else {
            // A one-segment path has no corner but still checks its actual delta.
            if incoming.is_none() && !delta(a, b).is_finite() {
                return Err(GeometryError::NonFinite);
            }
            commands.push(PathCommand::Line(b));
            break;
        };
        previous = b;
        current = Some(c);
        let (incoming_delta, before) = match incoming {
            Some(segment) => segment,
            None => segment(a, b)?,
        };
        let (outgoing, after) = segment(b, c)?;
        incoming = Some((outgoing, after));
        if before == 0.0 || after == 0.0 || radius == 0.0 {
            commands.push(PathCommand::Line(b));
            continue;
        }
        let cross = (incoming_delta.x / before) * (outgoing.y / after)
            - (incoming_delta.y / before) * (outgoing.x / after);
        if cross.abs() < 1e-12 {
            commands.push(PathCommand::Line(b));
            continue;
        }
        let limit = before.min(after) * 0.5;
        let cut = radius.min(limit);
        if cut == 0.0 {
            commands.push(PathCommand::Line(b));
            continue;
        }
        let start = lerp(b, a, cut / before);
        let end = lerp(b, c, cut / after);
        commands.push(PathCommand::Line(start));
        commands.push(PathCommand::Cubic {
            control1: lerp(start, b, 2.0 / 3.0),
            control2: lerp(end, b, 2.0 / 3.0),
            to: end,
        });
    }
    let path = Path { commands };
    if !path.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    Ok(path)
}

impl Path {
    fn points(&self) -> impl Iterator<Item = &Point> {
        self.commands
            .iter()
            .flat_map(|command| match command {
                PathCommand::Move(point) | PathCommand::Line(point) => [Some(point), None, None],
                PathCommand::Cubic {
                    control1,
                    control2,
                    to,
                } => [Some(control1), Some(control2), Some(to)],
                PathCommand::Close => [None; 3],
            })
            .flatten()
    }

    /// Whether every coordinate is finite.
    pub fn is_finite(&self) -> bool {
        self.points().all(|point| point.is_finite())
    }
    /// A rectangle around all points and curve controls, or `None` for an empty path or a
    /// coordinate that is not finite. Curves may not reach its edges.
    pub fn bounds(&self) -> Option<Bounds> {
        Bounds::enclosing(self.points().copied())
    }
    // Move a finished path into its canvas, checking the translated points as
    // they are written. Discard the path if a translation fails.
    pub(crate) fn translate(&mut self, origin: Point) -> bool {
        let apply = |point: &mut Point| {
            point.x += origin.x;
            point.y += origin.y;
            point.is_finite()
        };
        self.commands.iter_mut().all(|command| match command {
            PathCommand::Move(point) | PathCommand::Line(point) => apply(point),
            PathCommand::Cubic {
                control1,
                control2,
                to,
            } => apply(control1) && apply(control2) && apply(to),
            PathCommand::Close => true,
        })
    }
}

/// A rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    /// Left edge.
    pub min_x: f64,
    /// Top edge.
    pub min_y: f64,
    /// Right edge.
    pub max_x: f64,
    /// Bottom edge.
    pub max_y: f64,
}
impl Bounds {
    /// The smallest rectangle around the points, or `None` without points or with a
    /// coordinate that is not finite.
    pub fn from_points(points: &[Point]) -> Option<Self> {
        Self::enclosing(points.iter().copied())
    }
    fn enclosing(mut points: impl Iterator<Item = Point>) -> Option<Self> {
        let first = points.next()?;
        if !first.is_finite() {
            return None;
        }
        let mut value = Self {
            min_x: first.x,
            min_y: first.y,
            max_x: first.x,
            max_y: first.y,
        };
        for point in points {
            if !point.is_finite() {
                return None;
            }
            value.include(point);
        }
        Some(value)
    }
    pub(crate) fn include(&mut self, p: Point) {
        self.min_x = self.min_x.min(p.x);
        self.min_y = self.min_y.min(p.y);
        self.max_x = self.max_x.max(p.x);
        self.max_y = self.max_y.max(p.y);
    }
    /// Whether a stroke with these bounds, extended to `tail`, may be visible in a
    /// viewport. Touching edges count, and invalid rectangles never intersect.
    pub fn intersects(mut self, tail: Option<Point>, viewport: Self, line_width: f64) -> bool {
        if ![
            self.min_x,
            self.min_y,
            self.max_x,
            self.max_y,
            viewport.min_x,
            viewport.min_y,
            viewport.max_x,
            viewport.max_y,
        ]
        .iter()
        .all(|x| x.is_finite())
            || self.max_x < self.min_x
            || self.max_y < self.min_y
            || viewport.max_x < viewport.min_x
            || viewport.max_y < viewport.min_y
        {
            return false;
        }
        if let Some(tail) = tail {
            if !tail.is_finite() {
                return false;
            }
            self.include(tail);
        }
        let padding = non_negative(line_width) / 2.0;
        self.max_x >= viewport.min_x - padding
            && viewport.max_x + padding >= self.min_x
            && self.max_y >= viewport.min_y - padding
            && viewport.max_y + padding >= self.min_y
    }
}
