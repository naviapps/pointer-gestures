mod context;
mod diagnostics;
#[cfg(windows)]
mod injector;
#[cfg(windows)]
mod notification;
mod observation;
#[cfg(windows)]
mod recognizer;
mod session;
#[cfg(windows)]
mod target;

pub use context::{Frame, PressContext, ReadResult, SessionContext};
pub use diagnostics::{
    DiagnosticPhase, DiagnosticReader, DiagnosticRecord, DiagnosticSnapshot, DiagnosticState,
};
#[cfg(windows)]
pub use recognizer::Recognizer;

use crate::InvalidOptions;

/// Whether presses may start a stroke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// Whether gestures are allowed at all.
    pub enabled: bool,
    /// The keys that must be held: the sum of Shift (1), Control (2), Alt (4) and
    /// Windows (8). More keys may be held.
    pub required_modifiers: u32,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: true,
            required_modifiers: 0,
        }
    }
}

/// Why input could not be captured. Capture stops and held input is given back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The options are not valid.
    Options(InvalidOptions),
    /// The policy uses unknown modifier bits.
    InvalidModifiers,
    /// Another recognizer is running in this process.
    AlreadyRunning,
    /// A Windows operation failed with this error code.
    System(u32),
    /// Windows accepted only part of a replay.
    Replay {
        /// The Windows error code, which may be zero.
        system: u32,
        /// How many events were accepted.
        sent: u32,
        /// How many events were sent.
        expected: u32,
    },
    /// Frames were not read in time.
    ConsumerLagged,
    /// The window that received a press was gone before the replay, so nothing was sent to
    /// another window.
    ReplayTargetChanged,
    /// The input thread stopped.
    WorkerStopped,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Options(error) => error.fmt(f),
            Self::InvalidModifiers => f.write_str("unknown modifier bits"),
            Self::AlreadyRunning => f.write_str("another recognizer is running in this process"),
            Self::System(code) => write!(f, "Windows error {code}"),
            Self::Replay {
                system,
                sent,
                expected,
            } => write!(
                f,
                "Windows accepted {sent} of {expected} replayed events (error {system})"
            ),
            Self::ConsumerLagged => f.write_str("frames were not read in time"),
            Self::ReplayTargetChanged => {
                f.write_str("the window that received the press is no longer there")
            }
            Self::WorkerStopped => f.write_str("the input thread stopped"),
        }
    }
}
impl std::error::Error for Error {}
