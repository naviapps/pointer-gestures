use super::{CornerStyle, OverlayTiming};

/// How an overlay draws a trace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayStyle {
    /// Red, green, blue and alpha in sRGB, from 0 through 1 and not premultiplied.
    pub color: [f64; 4],
    /// Stroke width. macOS overlays use points and Windows overlays use pixels.
    pub line_width: f64,
    /// How turns are rounded.
    pub corners: CornerStyle,
    /// How often movement is drawn.
    pub timing: OverlayTiming,
}

impl Default for OverlayStyle {
    /// A blue stroke, 4 units wide.
    fn default() -> Self {
        Self {
            color: [0.0, 0.48, 1.0, 1.0],
            line_width: 4.0,
            corners: CornerStyle::default(),
            timing: OverlayTiming::default(),
        }
    }
}
