#[cfg(windows)]
mod window;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
pub use worker::{Overlay, WindowState};

use crate::Point;
use crate::drawing::{Bounds, OverlayStyle, Path, raster};

fn validate(style: OverlayStyle) -> Result<OverlayStyle, OverlayError> {
    if !raster::validate_line_width(style.line_width)
        || !style.corners.radius_scale.is_finite()
        || style.corners.radius_scale < 0.0
        || style.color.iter().any(|value| !(0.0..=1.0).contains(value))
    {
        return Err(OverlayError::InvalidStyle);
    }
    Ok(OverlayStyle {
        timing: style.timing.normalized(),
        ..style
    })
}

fn rasterize_layered_window(
    path: &Path,
    bounds: Bounds,
    style: OverlayStyle,
) -> Result<raster::RasterImage, OverlayError> {
    let [red, green, blue, alpha] = style.color.map(|value| (value * 255.0).round() as u8);
    // The layered window consumes premultiplied BGRA. The rasterizer blends each
    // color channel independently, so put them in native order before drawing.
    raster::stroke(
        path,
        raster::Canvas {
            width: (bounds.max_x - bounds.min_x) as u32,
            height: (bounds.max_y - bounds.min_y) as u32,
            origin: Point {
                x: bounds.min_x,
                y: bounds.min_y,
            },
            scale: 1.0,
        },
        style.line_width,
        [blue, green, red, alpha],
    )
    .map_err(|_| OverlayError::InvalidTrace)
}

/// Why an overlay could not be shown. The overlay hides after an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverlayError {
    /// A color component, the line width or the corner scale is out of range.
    InvalidStyle,
    /// The trace is too long or cannot be drawn.
    InvalidTrace,
    /// The overlay is not activated.
    Inactive,
    /// A Windows operation failed with this error code.
    System(u32),
    /// The overlay thread stopped.
    WorkerStopped,
}

impl std::fmt::Display for OverlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidStyle => f.write_str("the overlay style is out of range"),
            Self::InvalidTrace => f.write_str("the trace cannot be drawn"),
            Self::Inactive => f.write_str("the overlay is not activated"),
            Self::System(code) => write!(f, "Windows error {code}"),
            Self::WorkerStopped => f.write_str("the overlay thread stopped"),
        }
    }
}

impl std::error::Error for OverlayError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::{CornerStyle, OverlayTiming, PathCommand};
    use std::time::Duration;

    #[test]
    fn layered_window_pixels_match_premultiplied_bgra_after_rasterization() {
        let path = Path {
            commands: vec![
                PathCommand::Move(Point { x: -4., y: 3.5 }),
                PathCommand::Line(Point { x: 11.8, y: 5.2 }),
                PathCommand::Cubic {
                    control1: Point { x: 6.2, y: 19.1 },
                    control2: Point { x: 3.9, y: -7.7 },
                    to: Point { x: 5.4, y: 10.9 },
                },
            ],
        };
        let bounds = Bounds {
            min_x: -5.,
            min_y: -8.,
            max_x: 28.,
            max_y: 24.,
        };
        let canvas = raster::Canvas {
            width: 33,
            height: 32,
            origin: Point { x: -5., y: -8. },
            scale: 1.,
        };
        for alpha in [1, 64, 127, 224, 255] {
            let color = [9, 117, 238, alpha];
            let style = OverlayStyle {
                color: color.map(|value| f64::from(value) / 255.),
                line_width: 2.75,
                ..OverlayStyle::default()
            };
            let expected = raster::stroke(&path, canvas, 2.75, color)
                .unwrap()
                .into_bgra();
            assert!(
                expected
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[3] != 0)
            );
            assert_eq!(
                rasterize_layered_window(&path, bounds, style)
                    .unwrap()
                    .pixels(),
                expected
            );
        }
    }

    #[test]
    fn appearance_is_validated_before_native_resource_creation() {
        let style = OverlayStyle::default();
        assert_eq!(validate(style), Ok(style));
        let invalid = |style| assert_eq!(validate(style), Err(OverlayError::InvalidStyle));
        for line_width in [f64::MIN_POSITIVE, 0., -1., f64::NAN, f64::INFINITY, 4097.] {
            invalid(OverlayStyle {
                line_width,
                ..style
            });
        }
        for radius_scale in [-1., f64::NAN, f64::INFINITY] {
            invalid(OverlayStyle {
                corners: CornerStyle { radius_scale },
                ..style
            });
        }
        for value in [-0.1, 1.1, f64::NAN] {
            invalid(OverlayStyle {
                color: [0., 0., value, 1.],
                ..style
            });
        }
        let normalized = validate(OverlayStyle {
            timing: OverlayTiming {
                interval: Duration::ZERO,
                max_lag: -1.,
            },
            ..style
        });
        assert_eq!(normalized, Ok(style));
    }
}
