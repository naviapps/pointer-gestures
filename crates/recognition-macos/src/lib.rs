//! Main-thread macOS pointer capture, recognition and replay.
#![cfg(target_os = "macos")]

mod capture;
mod deferred_effects;
mod recognizer;
mod replay;
mod tap;

pub use capture::{Capture, RecipientLookup};
pub use deferred_effects::DeferredEffects;
pub use objc2::MainThreadMarker;
pub use recognizer::{
    Command, Recognizer, RecognizerError, RecognizerHost, RecognizerOptions, Selection, Snapshot,
    Update,
};
pub use replay::{Operation as ReplayOperation, Post, Queue as ReplayQueue, ReplayBatch};
pub use tap::{InputEvent, InputKind};
