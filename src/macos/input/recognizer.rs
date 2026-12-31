mod driver;

use super::capture::{Capture, RecipientLookup};
use super::replay::{Post, ReplayBatch, ReplayQueue};
use super::startup::{Lifecycle, Startup};
use super::tap::{InputEvent, InputKind};
use crate::macos::timer::{Timer, elapsed_ns};
use crate::replay::ReplayMode;
use crate::{Effect, Event, InvalidOptions, Matcher, Options, Point, SessionReport, Status, Trace};
use driver::{Delivery, Driver, Host};
use objc2::MainThreadMarker;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// What to do with one press.
pub struct Selection<L> {
    /// Whether the press may start a stroke.
    pub enabled: bool,
    /// Whether the required modifier keys are held. Recording ignores this.
    pub modifiers_satisfied: bool,
    /// The patterns for this stroke. `None` keeps the previous ones.
    pub matcher: Option<Matcher>,
    /// Anything to keep until this stroke ends.
    pub lease: Option<L>,
}

impl<L> Default for Selection<L> {
    fn default() -> Self {
        Self {
            enabled: true,
            modifiers_satisfied: true,
            matcher: None,
            lease: None,
        }
    }
}

/// Your side of a [`Recognizer`]. Every call comes on the main thread, inside the input
/// callback, so return quickly.
pub trait RecognizerHost {
    /// Anything a selected press carries to its match, such as the front app.
    type Lease;

    /// Decides about a press before it reaches the app under the pointer.
    ///
    /// `modifiers` adds up Command (1), Option (2), Control (4) and Shift (8).
    fn select(&self, point: Point, modifiers: u32, recording: bool) -> Selection<Self::Lease>;

    /// Reports a match, with the lease of its press.
    fn matched(&self, identifier: u64, lease: Option<&Self::Lease>);

    /// Reports a change of the trace or the state. It may call the recognizer.
    fn observe(&self, update: Update<'_>);
}

/// The state of a recognizer.
pub struct Snapshot<'a> {
    /// Whether input is being received.
    pub lifecycle: Lifecycle,
    /// Whether the last attempt to install the event tap failed.
    pub start_failed: bool,
    /// The state of the engine.
    pub status: &'a Status,
    /// The stroke to show.
    pub trace: &'a Trace,
    /// The latest finished stroke or click.
    pub last_session: Option<&'a SessionReport>,
    /// Whether a trace you have not drawn yet is outdated and should be dropped.
    pub discard_pending_visible_trace: bool,
}

/// What changed.
pub enum Update<'a> {
    /// Drop a trace you have not drawn yet.
    DiscardVisible,
    /// The trace to show before the effects that follow.
    Trace(Snapshot<'a>),
    /// The state after all effects.
    Snapshot(Snapshot<'a>),
}

/// How recovered input reaches its original window. The defaults look up the front
/// window and post each event at once.
#[derive(Default)]
pub struct ReplayOptions {
    /// Finds the window under a point. Input is replayed only while the window that
    /// received the press is still there.
    pub recipient: Option<RecipientLookup>,
    /// Posts one event.
    pub post: Option<Post>,
    /// Takes over the replay instead of running it inside the input callback. It
    /// must run every operation once, in order, on the main thread, even after the
    /// recognizer closes. [`DeferredEffects`](super::DeferredEffects) provides one.
    pub queue: Option<ReplayQueue>,
}

/// Why options could not be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecognizerError {
    /// The options are not valid.
    Options(InvalidOptions),
    /// The recognizer is closed.
    Closed,
}

impl fmt::Display for RecognizerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Options(error) => error.fmt(formatter),
            Self::Closed => formatter.write_str("the recognizer is closed"),
        }
    }
}

impl std::error::Error for RecognizerError {}

/// Captures one mouse button in every app and recognizes gestures.
///
/// Requires the Accessibility permission. Installing the event tap fails without it
/// and is tried again on the schedule you set. Escape cancels a stroke.
pub struct Recognizer<H: RecognizerHost + 'static>(Rc<Runtime<H>>);

impl<H: RecognizerHost + 'static> Recognizer<H> {
    /// Creates a stopped recognizer. `retry_delays` are the waits between attempts to
    /// install the event tap. The last one repeats, and an empty list never retries.
    pub fn new(
        main: MainThreadMarker,
        options: Options,
        retry_delays: &[Duration],
        host: H,
        replay: ReplayOptions,
    ) -> Result<Self, RecognizerError> {
        let driver = Driver::new(options).map_err(RecognizerError::Options)?;
        let startup = Startup::new(retry_delays);
        let origin = Instant::now();
        let owner = Rc::new_cyclic(move |owner: &Weak<Runtime<H>>| {
            let capture_owner = owner.clone();
            let capture = Capture::new(
                main,
                [options.button],
                Box::new(move |input| {
                    capture_owner
                        .upgrade()
                        .is_some_and(|recognizer| recognizer.input(input))
                }),
                replay.recipient,
                replay.post,
            );
            Runtime {
                owner: owner.clone(),
                host,
                replay_queue: replay.queue,
                driver,
                capture,
                startup: RefCell::new(startup),
                retry_delays: RefCell::new(retry_delays.to_vec()),
                start_failed: Cell::new(false),
                closing: Cell::new(false),
                stopping: Cell::new(false),
                restart_after_stop: Cell::new(false),
                origin,
                retry_timer: Timer::new(main, move || elapsed_ns(origin)),
                expiry_timer: Timer::new(main, move || elapsed_ns(origin)),
                expiry_deadline: Cell::new(None),
            }
        });
        Ok(Self(owner))
    }

    /// Installs the event tap. Returns whether the recognizer was stopped.
    pub fn start(&self) -> bool {
        !self.0.closing.get() && self.0.start(false)
    }

    /// Stops capturing and gives back the input held so far. Returns whether the
    /// recognizer was running.
    pub fn stop(&self) -> bool {
        !self.0.closing.get() && self.0.stop()
    }

    /// Tries to install the event tap now instead of waiting for the next attempt.
    pub fn retry_now(&self) -> bool {
        !self.0.closing.get() && self.0.start(true)
    }

    /// Ends the current stroke and gives its input back.
    pub fn cancel(&self) -> bool {
        let owner = self.0.as_ref();
        !owner.closing.get() && owner.driver.cancel(owner)
    }

    /// Sets whether the next strokes are recorded instead of matched.
    pub fn set_recording(&self, enabled: bool) -> bool {
        let owner = self.0.as_ref();
        !owner.closing.get() && owner.driver.recording(owner, enabled)
    }

    /// Reads the current state. Returns `None` once closed.
    pub fn snapshot<R>(&self, read: impl FnOnce(Snapshot<'_>) -> R) -> Option<R> {
        (!self.0.closing.get()).then(|| self.0.snapshot(read))
    }

    /// Replaces the options and retry delays. Returns whether anything changed.
    pub fn set_options(
        &self,
        options: Options,
        retry_delays: &[Duration],
    ) -> Result<bool, RecognizerError> {
        if self.0.closing.get() {
            return Err(RecognizerError::Closed);
        }
        self.0.set_options(options, retry_delays)
    }

    /// Stops for good and gives back the input held so far. Dropping does the same.
    pub fn close(&self) {
        self.0.close();
    }
}

impl<H: RecognizerHost + 'static> Drop for Recognizer<H> {
    fn drop(&mut self) {
        self.close();
    }
}

struct Runtime<H: RecognizerHost> {
    owner: Weak<Self>,
    host: H,
    replay_queue: Option<ReplayQueue>,
    driver: Driver<H::Lease>,
    capture: Rc<Capture>,
    startup: RefCell<Startup>,
    retry_delays: RefCell<Vec<Duration>>,
    start_failed: Cell<bool>,
    closing: Cell<bool>,
    stopping: Cell<bool>,
    restart_after_stop: Cell<bool>,
    origin: Instant,
    retry_timer: Timer,
    expiry_timer: Timer,
    expiry_deadline: Cell<Option<u64>>,
}

impl<H: RecognizerHost + 'static> Runtime<H> {
    fn close(&self) {
        if !self.closing.replace(true) {
            self.stop();
        }
    }

    fn start(&self, retry: bool) -> bool {
        if self.stopping.get() {
            return !retry && !self.restart_after_stop.replace(true);
        }
        let revision = {
            let mut startup = self.startup.borrow_mut();
            let accepted = if retry {
                startup.retry_now()
            } else {
                startup.start()
            };
            if !accepted {
                return false;
            }
            startup.revision()
        };
        self.retry_timer.cancel();
        self.notify_state();
        self.attempt_start(revision);
        true
    }

    fn attempt_start(&self, revision: u64) {
        if !self.is_starting(revision) {
            return;
        }
        let started = self.capture.install();
        if !self.startup.borrow_mut().complete(revision, started) {
            return;
        }
        self.start_failed.set(!started);
        if started {
            self.driver.start(self);
        } else {
            self.schedule_retry();
            self.notify_state();
        }
    }

    fn is_starting(&self, revision: u64) -> bool {
        let startup = self.startup.borrow();
        startup.revision() == revision && startup.lifecycle() == Lifecycle::Starting
    }

    fn stop(&self) -> bool {
        if self.stopping.get() {
            return self.restart_after_stop.replace(false);
        }
        if !self.startup.borrow_mut().stop() {
            return false;
        }
        self.start_failed.set(false);
        self.retry_timer.cancel();
        self.schedule_expiration(None);
        // Replay delivery can reenter before the engine has cleared the old press.
        self.stopping.set(true);
        self.capture.stop(|| self.driver.stop(self));
        self.stopping.set(false);
        if self.restart_after_stop.replace(false) && !self.closing.get() {
            self.start(false);
        }
        true
    }

    fn schedule_retry(&self) {
        self.retry_timer.cancel();
        let (revision, delay) = {
            let mut startup = self.startup.borrow_mut();
            (startup.revision(), startup.next_delay())
        };
        if let Some(delay) = delay {
            let owner = self.owner.clone();
            let armed = self
                .retry_timer
                .arm(self.now().saturating_add(delay), move |result| {
                    if let Some(recognizer) = owner.upgrade() {
                        if result.is_err() {
                            let failed =
                                recognizer.startup.borrow_mut().retry_unscheduled(revision);
                            if failed {
                                recognizer.notify_state();
                            }
                        } else {
                            let accepted = recognizer.startup.borrow_mut().retry(revision);
                            if accepted {
                                recognizer.notify_state();
                                recognizer.attempt_start(revision);
                            }
                        }
                    }
                });
            if !armed {
                self.startup.borrow_mut().retry_unscheduled(revision);
            }
        }
    }

    fn set_options(&self, options: Options, delays: &[Duration]) -> Result<bool, RecognizerError> {
        let changed_delays = self.retry_delays.borrow().as_slice() != delays;
        self.driver
            .tune(self, options, changed_delays, || {
                if changed_delays {
                    self.retry_delays.replace(delays.to_vec());
                    let reset = self.startup.borrow_mut().set_delays(delays);
                    if reset {
                        self.schedule_retry();
                    }
                }
            })
            .map_err(RecognizerError::Options)
    }

    fn input(&self, input: InputEvent<'_>) -> bool {
        let point = input.point;
        let event = match input.kind {
            InputKind::Down(button) => Event::Down { button, point },
            InputKind::Move(button) => Event::Move { button, point },
            InputKind::Up(button) => Event::Up { button, point },
            InputKind::EscapeDown | InputKind::Disabled => Event::Cancel,
        };
        self.driver.input(self, event, input.modifiers)
    }

    fn notify_state(&self) {
        if !self.closing.get() {
            self.snapshot(|snapshot| self.host.observe(Update::Snapshot(snapshot)));
        }
    }

    fn snapshot<R>(&self, read: impl FnOnce(Snapshot<'_>) -> R) -> R {
        let frame = self.driver.snapshot();
        read(self.projection(
            &frame.status,
            &frame.trace,
            frame.last_session.as_ref(),
            frame.discard_pending_visible_trace,
        ))
    }

    fn projection<'a>(
        &self,
        status: &'a Status,
        trace: &'a Trace,
        last_session: Option<&'a SessionReport>,
        discard_pending_visible_trace: bool,
    ) -> Snapshot<'a> {
        Snapshot {
            lifecycle: self.startup.borrow().lifecycle(),
            start_failed: self.start_failed.get(),
            status,
            trace,
            last_session,
            discard_pending_visible_trace,
        }
    }

    fn replay(&self, effect: &Effect) {
        let (button, points, mode) = match effect {
            Effect::Click { button, point } => {
                (*button, std::slice::from_ref(point), ReplayMode::Complete)
            }
            Effect::Drag { button, points } => (*button, points.as_ref(), ReplayMode::Complete),
            Effect::DragStart { button, points } => (*button, points.as_ref(), ReplayMode::Open),
            Effect::Release { button, point } => {
                (*button, std::slice::from_ref(point), ReplayMode::Release)
            }
            _ => return,
        };
        let Some(batch) = ReplayBatch::new(button, points, mode) else {
            return;
        };
        if let Some(queue) = &self.replay_queue {
            self.capture.enqueue(batch, queue.clone());
        } else {
            self.capture.offer(batch, |operation| {
                operation();
                true
            });
        }
    }
}

impl<H: RecognizerHost + 'static> Host<H::Lease> for Runtime<H> {
    fn now(&self) -> u64 {
        elapsed_ns(self.origin)
    }

    fn ready_revision(&self) -> Option<u64> {
        let startup = self.startup.borrow();
        (!self.closing.get() && startup.lifecycle() == Lifecycle::Ready).then(|| startup.revision())
    }

    fn select(&self, point: Point, modifiers: u32, recording: bool) -> Selection<H::Lease> {
        self.host.select(point, modifiers, recording)
    }

    fn deliver(&self, delivery: Delivery<'_, H::Lease>) {
        // The host can close capture during a callback. Recovery remains owed.
        match delivery {
            Delivery::Replay(effect) => self.replay(effect),
            _ if self.closing.get() => {}
            Delivery::Match(identifier, lease) => self.host.matched(identifier, lease),
            Delivery::DiscardVisible => self.host.observe(Update::DiscardVisible),
            Delivery::Trace { status, trace } => {
                let frame = self.driver.snapshot();
                self.host.observe(Update::Trace(self.projection(
                    status,
                    trace,
                    frame.last_session.as_ref(),
                    frame.discard_pending_visible_trace,
                )));
            }
            Delivery::Frame(frame) => {
                self.host.observe(Update::Snapshot(self.projection(
                    &frame.status,
                    &frame.trace,
                    frame.last_session.as_ref(),
                    frame.discard_pending_visible_trace,
                )));
            }
        }
    }

    fn schedule_expiration(&self, deadline: Option<u64>) -> bool {
        if self.expiry_deadline.replace(deadline) == deadline {
            return true;
        }
        let Some(deadline) = deadline else {
            self.expiry_timer.cancel();
            return true;
        };
        let owner = self.owner.clone();
        let armed = self.expiry_timer.arm(deadline, move |result| {
            if let Some(recognizer) = owner.upgrade() {
                recognizer.expiry_deadline.set(None);
                if result.is_ok() {
                    recognizer.driver.tick(recognizer.as_ref());
                } else {
                    recognizer.driver.cancel(recognizer.as_ref());
                }
            }
        });
        if !armed {
            self.expiry_deadline.set(None);
        }
        armed
    }
}
