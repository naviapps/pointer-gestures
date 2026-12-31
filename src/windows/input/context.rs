use super::{Error, Policy};
use crate::{Matcher, Output, Point};

/// Where a press landed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressContext {
    /// The press, in physical desktop pixels.
    pub point: Point,
    /// The process of the window that would receive the press.
    pub recipient_process_id: u32,
    /// The process of the foreground window.
    pub foreground_process_id: Option<u32>,
}

/// The patterns and policy for one press.
#[derive(Clone)]
pub struct SessionContext {
    /// The patterns.
    pub matcher: Matcher,
    /// Whether the press may start a stroke.
    pub policy: Policy,
    /// A number of your choice, returned with every frame of this press. Use it to find the
    /// commands that were current then.
    pub epoch: u64,
}

/// One step of the recognizer.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The state and the effects meant for you.
    pub output: Output,
    /// The epoch of the press, if a resolver chose one.
    pub epoch: Option<u64>,
}

/// One nonblocking read, distinguishing temporary silence from drained completion.
#[derive(Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "Transient reads keep frames inline to avoid per-input allocation"
)]
/// The result of reading a frame.
pub enum ReadResult {
    /// A frame. Handle it before reading the next one.
    Frame(Frame),
    /// Nothing to read yet.
    Pending,
    /// The recognizer has stopped and every frame has been read.
    Completed,
}

pub(crate) fn resolve(
    resolver: &mut dyn FnMut(PressContext) -> Result<SessionContext, Error>,
    press: PressContext,
) -> Result<SessionContext, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resolver(press)))
        .unwrap_or(Err(Error::WorkerStopped))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolver_failure_is_reported_without_leaving_the_hook_boundary() {
        let press = PressContext {
            point: Point { x: 1., y: 2. },
            recipient_process_id: 42,
            foreground_process_id: None,
        };
        let result = resolve(&mut |_| panic!("Host resolver failed"), press);
        assert!(matches!(result, Err(Error::WorkerStopped)));
        let result = resolve(&mut |_| Err(Error::InvalidModifiers), press);
        assert!(matches!(result, Err(Error::InvalidModifiers)));
    }
}
