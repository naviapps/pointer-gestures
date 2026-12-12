//! Optional transparent Windows desktop overlay. Shared geometry, rasterization
//! and presentation cadence stay in Rust; hosts own activation and appearance.
#![warn(missing_docs)]
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod window;
#[cfg(windows)]
pub use desktop::{Overlay, WindowState};
#[cfg(any(windows, test))]
use pointer_gesture_rendering::{Bounds, Path, Point, raster};
use pointer_gesture_rendering::{CornerStyle, OverlayTiming};

/// Host-supplied appearance in physical pixels, independent of product policy.
#[derive(Debug, Clone, Copy)]
pub struct Configuration {
    /// Straight red, green, blue and alpha bytes.
    pub color: [u8; 4],
    /// Positive f32-representable stroke width in physical pixels, at most 4096.
    pub line_width: f64,
    /// Shared live-trace corner geometry.
    pub corners: CornerStyle,
    /// Shared movement coalescing and final-trace cadence.
    pub timing: OverlayTiming,
}
impl Configuration {
    /// Validate appearance before allocating any OS resources.
    pub fn validate(self) -> Result<Self, Error> {
        if !pointer_gesture_rendering::raster::validate_line_width(self.line_width)
            || !self.corners.radius_scale.is_finite()
            || self.corners.radius_scale < 0.
        {
            return Err(Error::InvalidConfiguration);
        }
        Ok(Self {
            timing: OverlayTiming::new(self.timing.interval_seconds, self.timing.maximum_point_lag),
            ..self
        })
    }
}

#[cfg(any(windows, test))]
fn rasterize_layered_window(
    path: &Path,
    bounds: Bounds,
    configuration: Configuration,
) -> Result<raster::RasterImage, Error> {
    let [red, green, blue, alpha] = configuration.color;
    // The layered window consumes premultiplied BGRA. The rasterizer blends each
    // color channel independently, so put them in native order before drawing.
    raster::stroke(
        path,
        (bounds.max_x - bounds.min_x) as u32,
        (bounds.max_y - bounds.min_y) as u32,
        Point {
            x: bounds.min_x,
            y: bounds.min_y,
        },
        1.,
        configuration.line_width,
        [blue, green, red, alpha],
    )
    .map_err(|_| Error::InvalidConfiguration)
}

/// Native overlay failures. A failed presentation hides stale geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Invalid appearance, excessive trace or raster bounds.
    InvalidConfiguration,
    /// Activate before submitting geometry or querying native state.
    Inactive,
    /// A native operation failed with its Windows error code.
    System(u32),
    /// The owner thread ended before a request completed.
    WorkerStopped,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Windows gesture overlay: {self:?}")
    }
}
impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;
    use pointer_gesture_rendering::Command;

    #[test]
    fn layered_window_pixels_match_premultiplied_bgra_after_rasterization() {
        let path = Path {
            commands: vec![
                Command::Move(Point { x: -4., y: 3.5 }),
                Command::Line(Point { x: 11.8, y: 5.2 }),
                Command::Cubic {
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
        let origin = Point { x: -5., y: -8. };
        for alpha in [1, 64, 127, 224, 255] {
            let configuration = Configuration {
                color: [9, 117, 238, alpha],
                line_width: 2.75,
                corners: CornerStyle::default(),
                timing: OverlayTiming::default(),
            };
            let expected = raster::stroke(&path, 33, 32, origin, 1., 2.75, configuration.color)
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
                rasterize_layered_window(&path, bounds, configuration)
                    .unwrap()
                    .pixels(),
                expected
            );
        }
    }

    #[test]
    fn appearance_is_validated_before_native_resource_creation() {
        let configuration = Configuration {
            color: [0, 20, 255, 128],
            line_width: 4.,
            corners: CornerStyle::default(),
            timing: OverlayTiming::default(),
        };
        assert_eq!(configuration.validate().unwrap().line_width, 4.);
        for width in [f64::MIN_POSITIVE, 0., -1., f64::NAN, f64::INFINITY, 4097.] {
            assert!(matches!(
                Configuration {
                    line_width: width,
                    ..configuration
                }
                .validate(),
                Err(Error::InvalidConfiguration)
            ));
        }
        for radius_scale in [-1., f64::NAN, f64::INFINITY] {
            assert!(matches!(
                Configuration {
                    corners: CornerStyle { radius_scale },
                    ..configuration
                }
                .validate(),
                Err(Error::InvalidConfiguration)
            ));
        }
        let normalized = Configuration {
            timing: OverlayTiming {
                interval_seconds: f64::NAN,

                maximum_point_lag: -1.,
            },
            ..configuration
        }
        .validate()
        .unwrap();
        assert_eq!(
            normalized.timing.interval_seconds,
            OverlayTiming::default().interval_seconds
        );
        assert_eq!(normalized.timing.maximum_point_lag, 24.);
    }
}
