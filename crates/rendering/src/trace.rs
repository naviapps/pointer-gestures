use crate::path::{projected_trace, validate_trace_shape};
use crate::{Bounds, CornerStyle, Direction, GeometryError, Path, Point};
use pointer_gesture_recognition::Trace;
use std::sync::Arc;

/// An immutable, validated trace. Clones share coordinates and cached bounds.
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
    /// Copy a nonempty direction sequence, one more finite point than directions,
    /// and an optional finite tail. Invalid input returns [`GeometryError`].
    pub fn new(
        directions: &[Direction],
        points: &[Point],
        tail: Option<Point>,
    ) -> Result<Self, GeometryError> {
        Self::from_geometry(None, directions, points, tail).map(|(trace, _)| trace)
    }

    fn from_geometry(
        previous: Option<&Self>,
        directions: &[Direction],
        points: &[Point],
        tail: Option<Point>,
    ) -> Result<(Self, bool), GeometryError> {
        let previous = previous.filter(|trace| trace.directions() == directions);
        if let Some(previous) = previous
            && previous.points() == points
        {
            return previous.with_tail(tail).map(|trace| (trace, true));
        }
        validate_trace_shape(directions, points, tail)?;
        let bounds = Bounds::from_points(points).ok_or(GeometryError::NonFinite)?;
        let trace = Self {
            directions: previous
                .map_or_else(|| directions.into(), |trace| Arc::clone(&trace.directions)),
            points: points.into(),
            tail,
            bounds,
        };
        Ok((trace, false))
    }
    /// Convert a recognition snapshot into an owned rendering trace.
    ///
    /// Hidden snapshots return `Ok(None)` without using their geometry.
    /// Visible snapshots share matching direction sequences with the previous
    /// trace. When points also match, they share points and bounds and report
    /// full geometry reuse to bindings.
    /// An invalid visible snapshot returns a geometry error.
    pub fn from_snapshot(
        previous: Option<&Self>,
        visible: bool,
        directions: &[Direction],
        points: &[Point],
        tail: Option<Point>,
    ) -> Result<Option<(Self, bool)>, GeometryError> {
        if !visible {
            return Ok(None);
        }
        Self::from_geometry(previous, directions, points, tail).map(Some)
    }

    /// Convert a recognition snapshot by sharing its directions and endpoints.
    ///
    /// Hidden snapshots return `Ok(None)`. Visible snapshots validate their shape
    /// and tail. If the previous trace shares the endpoints, reuse its bounds.
    /// Otherwise, compute bounds from the endpoints and reject non-finite points.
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

    /// Return a new immutable trace sharing coordinates and cached bounds.
    /// Only the optional tail is replaced; non-finite tails leave this trace intact.
    pub fn with_tail(&self, tail: Option<Point>) -> Result<Self, GeometryError> {
        if tail.is_some_and(|p| !p.is_finite()) {
            return Err(GeometryError::NonFinite);
        }
        Ok(Self {
            tail,
            ..self.clone()
        })
    }
    /// Cardinal runs in drawing order, borrowing this trace's shared storage.
    pub fn directions(&self) -> &[Direction] {
        &self.directions
    }
    pub(crate) fn has_same_directions(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.directions, &other.directions) || self.directions == other.directions
    }
    /// Stroke origin followed by one endpoint per direction, borrowing this trace.
    pub fn points(&self) -> &[Point] {
        &self.points
    }
    /// Latest pointer location, when provided separately from captured endpoints.
    pub fn tail(&self) -> Option<Point> {
        self.tail
    }
    /// Conservative cached-bounds visibility including tail and stroke padding.
    /// See [`Bounds::intersects`] for invalid inputs and edge-contact behavior.
    pub fn intersects(&self, viewport: Bounds, line_width: f64) -> bool {
        self.bounds.intersects(self.tail, viewport, line_width)
    }
    /// Plan this validated trace using the same projection as [`crate::live_trace`].
    /// Returns an error if the projected segments cannot be represented.
    pub fn path(&self, style: CornerStyle) -> Result<Path, GeometryError> {
        projected_trace(
            &self.directions,
            &self.points,
            self.tail,
            style,
            std::convert::identity,
        )
    }
    /// Subtract the drawing origin before projecting segments and rounding corners.
    /// Any non-finite translated coordinate, including an endpoint replaced by the
    /// tail, returns [`GeometryError::NonFinite`]. The trace stays unchanged.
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
