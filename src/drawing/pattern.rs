use super::path::{non_negative, offset, rounded_path, vector};
use super::{Bounds, CornerStyle, GeometryError, Path, PathCommand};
use crate::{Direction, Point};
use std::collections::HashSet;

struct PreviewHead {
    size: f64,
    base: Point,
    vertices: [Point; 3],
}

/// The canvas and stroke of a pattern preview, in one coordinate unit.
/// Negative and non-finite values count as zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternLayout {
    /// Canvas width.
    pub width: f64,
    /// Canvas height.
    pub height: f64,
    /// Space kept free along each edge.
    pub padding: f64,
    /// Stroke width.
    pub line_width: f64,
    /// Whether to return an arrowhead. The stroke stays the same without it.
    pub arrowhead: bool,
    /// How turns are rounded. A scale of 1 is a tenth of the shorter canvas side.
    pub corners: CornerStyle,
}

impl PatternLayout {
    /// A canvas with a padding of 8, a line width of 3 and an arrowhead.
    pub fn new(width: f64, height: f64) -> Self {
        Self {
            width,
            height,
            padding: 8.0,
            line_width: 3.0,
            arrowhead: true,
            corners: CornerStyle::default(),
        }
    }
}

/// A pattern preview made by [`pattern`].
#[derive(Debug, Clone, PartialEq)]
pub struct PatternPath {
    /// The path to stroke. It ends at the base of the arrowhead.
    pub stroke: Path,
    /// The closed path to fill, unless it was turned off or does not fit.
    pub arrowhead: Option<Path>,
}

/// Lays out a pattern in the middle of a canvas, as large as fits.
///
/// A turn back along the same axis steps aside so that both strokes stay visible.
/// An empty pattern returns [`GeometryError::Empty`], and a canvas too large for
/// finite coordinates returns [`GeometryError::NonFinite`].
pub fn pattern(
    directions: &[Direction],
    layout: PatternLayout,
) -> Result<PatternPath, GeometryError> {
    let PatternLayout {
        width,
        height,
        padding,
        line_width,
        arrowhead: shows_arrowhead,
        corners,
    } = layout;
    if directions.is_empty() {
        return Err(GeometryError::Empty);
    }
    let width = non_negative(width);
    let height = non_negative(height);
    let line_width = non_negative(line_width);
    let padding = non_negative(padding).max(line_width * 0.5);
    let available_w = (width - padding * 2.0).max(0.0);
    let available_h = (height - padding * 2.0).max(0.0);
    if available_w <= line_width || available_h <= line_width {
        let p = Point {
            x: width / 2.0,
            y: height / 2.0,
        };
        return Ok(PatternPath {
            stroke: Path {
                commands: vec![PathCommand::Move(p), PathCommand::Line(p)],
            },
            arrowhead: None,
        });
    }
    let mut points = vec![Point { x: 0.0, y: 0.0 }];
    let mut current = points[0];
    let vertex = |p: Point| ((p.x * 20.0).round() as i64, (p.y * 20.0).round() as i64);
    let mut visited = HashSet::from([vertex(current)]);
    let mut reversal_side = None;
    for (i, &direction) in directions.iter().enumerate() {
        let next = vector(direction);
        if i > 0 {
            let previous = vector(directions[i - 1]);
            if previous.x == -next.x && previous.y == -next.y {
                let side = *reversal_side.get_or_insert(Point {
                    x: -previous.y,
                    y: previous.x,
                });
                points.push(offset(current, previous, 0.25));
                current = offset(*points.last().unwrap(), side, 0.4);
                points.push(current);
                current = offset(current, next, 0.25);
                points.push(current);
            } else if previous.x * next.x + previous.y * next.y == 0.0 {
                reversal_side = None;
            }
        }
        current = offset(current, next, 1.0);
        if i + 1 == directions.len() {
            break;
        }
        // Leave an already visited vertex slightly before it so the next stroke
        // exits beside the earlier stroke instead of hiding underneath it.
        if !visited.insert(vertex(current)) {
            current = offset(current, next, -0.4);
            visited.insert(vertex(current));
        }
        points.push(current);
    }
    // Fit round caps and the arrowhead against the shaft before its final point.
    let shaft_bounds = Bounds::from_points(&points).ok_or(GeometryError::NonFinite)?;
    let last_direction = *directions.last().unwrap();
    if reversal_side.is_some()
        || points.windows(2).any(|edge| {
            let [a, b] = [edge[0], edge[1]];
            (a.x == b.x
                && (current.x - a.x).abs() < 1e-9
                && current.y >= a.y.min(b.y)
                && current.y <= a.y.max(b.y))
                || (a.y == b.y
                    && (current.y - a.y).abs() < 1e-9
                    && current.x >= a.x.min(b.x)
                    && current.x <= a.x.max(b.x))
        })
    {
        // A final arrow must leave the earlier stroke or reversal lanes.
        match last_direction {
            Direction::Right => current.x = current.x.max(shaft_bounds.max_x + 0.35),
            Direction::Left => current.x = current.x.min(shaft_bounds.min_x - 0.35),
            Direction::Down => current.y = current.y.max(shaft_bounds.max_y + 0.35),
            Direction::Up => current.y = current.y.min(shaft_bounds.min_y - 0.35),
        }
    }
    if !current.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    let final_start = *points.last().unwrap();
    points.push(current);
    let last = vector(last_direction);
    let normal = Point {
        x: -last.y,
        y: last.x,
    };
    let mut bounds = shaft_bounds;
    bounds.include(current);
    let maximum_scale = (available_w / (bounds.max_x - bounds.min_x))
        .min(available_h / (bounds.max_y - bounds.min_y));
    if !maximum_scale.is_finite() || maximum_scale <= 0.0 {
        return Err(GeometryError::NonFinite);
    }
    let final_length = (current.x - final_start.x).hypot(current.y - final_start.y);
    // Include the real, stroke-sized head in the fit. This is constant work per
    // trial: only the polyline bounds and three arrow vertices are needed.
    let endpoint = |scale: f64| Point {
        x: current.x * scale,
        y: current.y * scale,
    };
    let arrow_size = |scale: f64| {
        scale
            .min(width.min(height) * 0.3)
            .max((line_width * 3.0).min(f64::MAX))
    };
    let arrow_at = |scale: f64| {
        let size = arrow_size(scale);
        let end = endpoint(scale);
        let base = offset(end, last, -0.3 * size);
        PreviewHead {
            size,
            base,
            vertices: [
                offset(base, normal, 0.25 * size),
                offset(base, normal, -0.25 * size),
                offset(end, last, 0.15 * size),
            ],
        }
    };
    // Fit the painted shaft, including round caps, and the filled head together.
    // The last centerline point is shortened to the head base before its bounds
    // are measured; counting the original endpoint shifts thick arrows off center.
    let fitted_bounds = |scale: f64, head: Option<&PreviewHead>| {
        let mut fitted = Bounds {
            min_x: shaft_bounds.min_x * scale,
            min_y: shaft_bounds.min_y * scale,
            max_x: shaft_bounds.max_x * scale,
            max_y: shaft_bounds.max_y * scale,
        };
        fitted.include(head.map_or_else(|| endpoint(scale), |head| head.base));
        fitted.min_x -= line_width * 0.5;
        fitted.min_y -= line_width * 0.5;
        fitted.max_x += line_width * 0.5;
        fitted.max_y += line_width * 0.5;
        if let Some(head) = head {
            for point in head.vertices {
                fitted.include(point);
            }
        }
        fitted
    };
    let fits = |bounds: Bounds| {
        bounds.max_x - bounds.min_x <= available_w && bounds.max_y - bounds.min_y <= available_h
    };
    let mut scale = ((available_w - line_width) / (bounds.max_x - bounds.min_x))
        .min((available_h - line_width) / (bounds.max_y - bounds.min_y));
    let mut head = None;
    if final_length * maximum_scale >= arrow_size(maximum_scale) * 0.6
        && fits(fitted_bounds(0.0, Some(&arrow_at(0.0))))
    {
        let mut lower = 0.0;
        let mut upper = maximum_scale;
        for _ in 0..48 {
            let middle = lower + (upper - lower) * 0.5;
            if fits(fitted_bounds(middle, Some(&arrow_at(middle)))) {
                lower = middle;
            } else {
                upper = middle;
            }
        }
        let arrow = arrow_at(lower);
        if final_length * lower >= arrow.size * 0.6 {
            scale = lower;
            head = Some(arrow);
        }
    }
    if head.as_ref().is_some_and(|head| {
        let [left, right, tip] = head.vertices;
        left == right || left == tip || right == tip
    }) {
        return Err(GeometryError::NonFinite);
    }
    let fitted = fitted_bounds(scale, head.as_ref());
    let origin = Point {
        x: padding + (available_w - (fitted.max_x - fitted.min_x)) / 2.0 - fitted.min_x,
        y: padding + (available_h - (fitted.max_y - fitted.min_y)) / 2.0 - fitted.min_y,
    };
    for point in &mut points {
        point.x *= scale;
        point.y *= scale;
    }
    if let Some(head) = &head {
        *points.last_mut().unwrap() = head.base;
    }
    let mut path = rounded_path(
        points,
        (width.min(height) * 0.1 * non_negative(corners.radius_scale)).min(f64::MAX),
    )?;
    let mut arrowhead = head.filter(|_| shows_arrowhead).map(|head| {
        let [left, right, tip] = head.vertices;
        Path {
            commands: vec![
                PathCommand::Move(left),
                PathCommand::Line(right),
                PathCommand::Line(tip),
                PathCommand::Close,
            ],
        }
    });
    if !path.translate(origin)
        || arrowhead
            .as_mut()
            .is_some_and(|path| !path.translate(origin))
    {
        return Err(GeometryError::NonFinite);
    }
    Ok(PatternPath {
        stroke: path,
        arrowhead,
    })
}
