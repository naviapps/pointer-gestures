use crate::Point;

/// Pointer input or a command for [`Engine::step`](crate::Engine::step).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// A button was pressed.
    Down {
        /// The button number.
        button: u32,
        /// Where the pointer was.
        point: Point,
    },
    /// The pointer moved while the button was held.
    Move {
        /// The button number.
        button: u32,
        /// Where the pointer is.
        point: Point,
    },
    /// A button was released. A location that is not finite ends the stroke without a
    /// match.
    Up {
        /// The button number.
        button: u32,
        /// Where the pointer was released.
        point: Point,
    },
    /// Ends the stroke in progress and gives its input back.
    Cancel,
    /// Like [`Cancel`](Self::Cancel), and lets later presses pass until
    /// [`Start`](Self::Start).
    Stop,
    /// Starts a stopped engine.
    Start,
    /// Sets whether the next strokes are recorded instead of matched.
    Recording(bool),
    /// Sets whether the next presses may start a stroke.
    Policy {
        /// Whether gestures are allowed at all.
        enabled: bool,
        /// Whether the required modifier keys are held. Recording ignores this.
        modifiers_satisfied: bool,
    },
    /// Checks the time limits. Send it at [`Output::deadline_ns`](crate::Output::deadline_ns).
    Tick,
    /// Reads the state without changing it.
    Snapshot,
}
