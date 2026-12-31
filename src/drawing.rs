//! Paths for pattern previews and live traces, and the pacing of an overlay.
//!
//! Everything here is plain geometry in your own coordinate unit. Draw the
//! resulting [`Path`] with any graphics library, or rasterize it with the
//! `raster` feature.

mod pacing;
mod path;
mod pattern;
#[cfg(feature = "raster")]
pub mod raster;
mod style;
mod trace;

pub use pacing::{OverlayState, OverlayTiming, OverlayUpdate};
#[cfg(all(target_os = "macos", feature = "overlay"))]
pub(crate) use path::non_negative;
pub use path::{Bounds, CornerStyle, GeometryError, Path, PathCommand, live_trace};
pub use pattern::{PatternLayout, PatternPath, pattern};
pub use style::OverlayStyle;
pub use trace::OverlayTrace;
