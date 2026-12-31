//! Draws paths into an image on the CPU.
use super::{Path, PathCommand};
use crate::Point;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// The canvas, stroke width or path cannot be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RasterError;
impl std::fmt::Display for RasterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the canvas, stroke width or path cannot be drawn")
    }
}
impl std::error::Error for RasterError {}

pub(crate) fn validate_line_width(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= 4096.0 && (value as f32) > 0.0
}

/// A premultiplied RGBA image with 8 bits per channel.
pub struct RasterImage {
    pixmap: Pixmap,
}
impl RasterImage {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }
    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }
    /// The pixels, row by row and without padding.
    pub fn pixels(&self) -> &[u8] {
        self.pixmap.data()
    }
    /// The pixels with red and blue swapped.
    pub fn into_bgra(self) -> Vec<u8> {
        let mut pixels = self.pixmap.take();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        pixels
    }
}

/// The pixels to draw into, and the part of the path they show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Canvas {
    /// Width in pixels, up to 16384.
    pub width: u32,
    /// Height in pixels, up to 16384. The whole image has at most 16 million pixels.
    pub height: u32,
    /// The path coordinate at the top left corner.
    pub origin: Point,
    /// Pixels for each path unit.
    pub scale: f64,
}

/// Draws an antialiased stroke with round caps and joins on a transparent image.
///
/// `line_width` is in pixels, up to 4096. `color` is red, green, blue and alpha,
/// not premultiplied. An empty path gives an empty image. A path with more than
/// 32768 commands, without a starting [`PathCommand::Move`], or too far outside the
/// canvas for precise drawing returns an error.
pub fn stroke(
    path: &Path,
    canvas: Canvas,
    line_width: f64,
    color: [u8; 4],
) -> Result<RasterImage, RasterError> {
    let Canvas {
        width,
        height,
        origin,
        scale,
    } = canvas;
    if width == 0
        || height == 0
        || width > 16384
        || height > 16384
        || u64::from(width) * u64::from(height) > 16_000_000
        || !origin.is_finite()
        || !scale.is_finite()
        || scale <= 0.0
        || !validate_line_width(line_width)
        || path.commands.len() > 32768
    {
        return Err(RasterError);
    }
    let convert = |p: Point| -> Result<(f32, f32), RasterError> {
        let x = (p.x - origin.x) * scale;
        let y = (p.y - origin.y) * scale;
        if !x.is_finite() || !y.is_finite() || x.abs() > 16_777_216.0 || y.abs() > 16_777_216.0 {
            return Err(RasterError);
        }
        Ok((x as f32, y as f32))
    };
    let mut builder = PathBuilder::new();
    let mut started = false;
    for command in &path.commands {
        match *command {
            PathCommand::Move(p) => {
                let (x, y) = convert(p)?;
                builder.move_to(x, y);
                started = true;
            }
            PathCommand::Line(p) if started => {
                let (x, y) = convert(p)?;
                builder.line_to(x, y);
            }
            PathCommand::Cubic {
                control1,
                control2,
                to,
            } if started => {
                let (a, b) = convert(control1)?;
                let (c, d) = convert(control2)?;
                let (x, y) = convert(to)?;
                builder.cubic_to(a, b, c, d, x, y);
            }
            PathCommand::Close if started => builder.close(),
            _ => return Err(RasterError),
        }
    }
    let mut pixmap = Pixmap::new(width, height).ok_or(RasterError)?;
    if let Some(path) = builder.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
        let style = Stroke {
            width: line_width as f32,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &style, Transform::identity(), None);
    }
    Ok(RasterImage { pixmap })
}
