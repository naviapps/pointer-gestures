use super::path::{projected_trace, validate_trace_shape};
use super::{Bounds, CornerStyle, GeometryError, Path};
use crate::{Direction, Point, Trace};
use std::sync::Arc;

/// A stroke ready to be drawn. Cloning it is cheap.
#[derive(Debug, Clone)]
pub struct OverlayTrace {
    directions: Arc<[Direction]>,
    points: Arc<[Point]>,
    tail: Option<Point>,
    bounds: Bounds,
}
impl PartialEq for OverlayTrace {
    fn eq(&self, other: &Self) -> bool {
        // Validation excludes NaN and storage is immutable, so shared identity is
        // a valid equality shortcut. Check the changing tail before stable arrays.
        self.tail == other.tail
            && self.has_same_directions(other)
            && (Arc::ptr_eq(&self.points, &other.points) || self.points == other.points)
    }
}
impl OverlayTrace {
    /// Makes a trace from directions, their points and the latest pointer position, like
    /// [`live_trace`](super::live_trace).
    pub fn new(
        directions: &[Direction],
        points: &[Point],
        tail: Option<Point>,
    ) -> Result<Self, GeometryError> {
        validate_trace_shape(directions, points, tail)?;
        Ok(Self {
            directions: directions.into(),
            points: points.into(),
            tail,
            bounds: Bounds::from_points(points).ok_or(GeometryError::NonFinite)?,
        })
    }

    /// Makes a trace from an engine's [`Trace`], or `None` when it is hidden.
    ///
    /// Pass the previous trace to avoid measuring unchanged points again.
    pub fn from_recognition(
        previous: Option<&Self>,
        trace: &Trace,
    ) -> Result<Option<Self>, GeometryError> {
        if !trace.visible {
            return Ok(None);
        }
        validate_trace_shape(&trace.directions, &trace.endpoints, trace.tail)?;
        let bounds = match previous {
            Some(previous) if Arc::ptr_eq(&previous.points, &trace.endpoints) => previous.bounds,
            _ => Bounds::from_points(&trace.endpoints).ok_or(GeometryError::NonFinite)?,
        };
        Ok(Some(Self {
            directions: Arc::clone(&trace.directions),
            points: Arc::clone(&trace.endpoints),
            tail: trace.tail,
            bounds,
        }))
    }

    /// The same trace with another pointer position.
    pub fn with_tail(&self, tail: Option<Point>) -> Result<Self, GeometryError> {
        if tail.is_some_and(|p| !p.is_finite()) {
            return Err(GeometryError::NonFinite);
        }
        Ok(Self {
            tail,
            ..self.clone()
        })
    }
    /// The directions, in drawing order.
    pub fn directions(&self) -> &[Direction] {
        &self.directions
    }
    pub(crate) fn has_same_directions(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.directions, &other.directions) || self.directions == other.directions
    }
    /// The start, followed by the end of each direction.
    pub fn points(&self) -> &[Point] {
        &self.points
    }
    /// The latest pointer position.
    pub fn tail(&self) -> Option<Point> {
        self.tail
    }
    /// Whether the stroke may be visible in a viewport. See [`Bounds::intersects`].
    pub fn intersects(&self, viewport: Bounds, line_width: f64) -> bool {
        self.bounds.intersects(self.tail, viewport, line_width)
    }
    /// The path to draw, like [`live_trace`](super::live_trace).
    pub fn path(&self, style: CornerStyle) -> Result<Path, GeometryError> {
        projected_trace(
            &self.directions,
            &self.points,
            self.tail,
            style,
            std::convert::identity,
        )
    }
    /// The path to draw, moved so that `origin` becomes zero.
    pub fn path_relative_to(
        &self,
        origin: Point,
        style: CornerStyle,
    ) -> Result<Path, GeometryError> {
        let translate = |point: Point| Point {
            x: point.x - origin.x,
            y: point.y - origin.y,
        };
        let Bounds {
            min_x,
            min_y,
            max_x,
            max_y,
        } = self.bounds;
        // Subtraction is monotonic, so finite translated extrema prove all input
        // points are finite, including coordinates unused by the projection.
        if !translate(Point { x: min_x, y: min_y }).is_finite()
            || !translate(Point { x: max_x, y: max_y }).is_finite()
            || self.tail.is_some_and(|tail| !translate(tail).is_finite())
        {
            return Err(GeometryError::NonFinite);
        }
        projected_trace(&self.directions, &self.points, self.tail, style, translate)
    }
    pub(crate) fn leading_point(&self) -> Point {
        self.tail
            .unwrap_or(*self.points.last().expect("validated trace"))
    }
}
