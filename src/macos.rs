//! Native input and overlays for macOS. Everything here runs on the main thread.

#[cfg(feature = "input")]
mod input;
#[cfg(feature = "overlay")]
mod overlay;
mod timer;

#[cfg(feature = "input")]
pub use input::*;
pub use objc2::MainThreadMarker;
#[cfg(feature = "overlay")]
pub use overlay::Overlay;
