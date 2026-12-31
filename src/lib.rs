#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]

pub mod drawing;
mod engine;
mod event;
mod geometry;
#[cfg(all(target_os = "macos", any(feature = "input", feature = "overlay")))]
pub mod macos;
mod matcher;
mod options;
mod output;
#[cfg(all(feature = "input", any(target_os = "macos", windows, test)))]
mod replay;
mod report;
#[cfg(all(any(feature = "input", feature = "overlay"), any(windows, test)))]
pub mod windows;

pub use engine::Engine;
pub use event::Event;
pub use geometry::{Direction, InvalidDirection, Point};
pub use matcher::{Matcher, PatternError, validate_pattern};
pub use options::{InvalidOptions, MAX_DIRECTIONS, Options};
pub use output::{Disposition, Effect, Failure, InputStage, Output, Status, Trace};
pub use report::{SessionOutcome, SessionReport};
