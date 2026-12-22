mod driver;

use super::{Capture, InputEvent, InputKind, Post, RecipientLookup, ReplayBatch, ReplayQueue};
use driver::{Delivery, Driver, Host};
use objc2::MainThreadMarker;
use pointer_gesture_macos_run_loop::{Timer, elapsed_ns};
use pointer_gesture_recognition::{
    Configuration, Effect, Event, InvalidConfiguration, InvalidRetryDelay, Lifecycle, Matcher,
    Point, ReplayMode, SessionReport, Startup, Status, Trace, validate_retry_delays,
};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::Instant;

/// Admission and owned matching state for one pointer press.
pub struct Selection<L> {
    pub enabled: bool,
    pub modifiers: bool,
    pub matcher: Option<Matcher>,
    pub lease: Option<L>,
}

impl<L> Default for Selection<L> {
    fn default() -> Self {
        Self {
            enabled: true,
            modifiers: true,
            matcher: None,
            lease: None,
        }
    }
}

/// Main-thread callbacks. An update may synchronously reenter the recognizer.
pub trait RecognizerHost {
    /// Owned state that follows a selected press through its matching callback.
    type Lease;

    /// Resolve a press once, after recovery for any superseded press. Modifier
    /// bits are command=1, option=2, control=4 and shift=8.
    fn select(&self, point: Point, modifiers: u32, recording: bool) -> Selection<Self::Lease>;

    /// Deliver a valid match with the lease from the original press.
    fn matched(&self, identifier: u64, lease: Option<&Self::Lease>);

    /// Observe ordered trace and status changes synchronously.
    fn observe(&self, update: Update<'_>);
}

/// A borrowed projection. Clone any values needed beyond the callback.
pub struct Snapshot<'a> {
    pub lifecycle: Lifecycle,
    pub start_failed: bool,
    pub status: &'a Status,
    pub trace: &'a Trace,
    pub last_session: Option<&'a SessionReport>,
    pub discard_pending_visible_trace: bool,
}

/// Recognizer publications in the order in which the host receives them.
pub enum Update<'a> {
    /// Drop deferred visible-trace notifications before the next frame.
    DiscardVisible,
    /// A trace published at its position among the step's effects.
    Trace(Snapshot<'a>),
    /// The end-of-step or current lifecycle snapshot.
    Snapshot(Snapshot<'a>),
}

/// Optional delivery overrides. Defaults use the front window and HID posting.
#[derive(Default)]
pub struct RecognizerOptions {
    pub recipient: Option<RecipientLookup>,
    pub post: Option<Post>,
    /// Take ownership synchronously and deliver once in FIFO order on the main
    /// thread, including after the recognizer closes. The default posts immediately.
    pub replay_queue: Option<ReplayQueue>,
}

/// Requests for the main-thread recognizer.
pub enum Command {
    Start,
    Stop,
    RetryNow,
    Cancel,
    Recording(bool),
}

/// Failure to create or retune a recognizer.
#[derive(Debug, PartialEq, Eq)]
pub enum RecognizerError {
    Configuration(InvalidConfiguration),
    RetryDelay(InvalidRetryDelay),
    Closed,
}

impl fmt::Display for RecognizerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(error) => error.fmt(formatter),
            Self::RetryDelay(error) => error.fmt(formatter),
            Self::Closed => formatter.write_str("the recognizer is closed"),
        }
    }
}

impl std::error::Error for RecognizerError {}

/// A stopped or active recognizer confined to the AppKit main thread.
pub struct Recognizer<H: RecognizerHost + 'static>(Rc<Runtime<H>>);

impl<H: RecognizerHost + 'static> Recognizer<H> {
    /// Create a stopped recognizer using retry delays in seconds.
    pub fn new(
        main: MainThreadMarker,
        configuration: Configuration,
        delays: &[f64],
        host: H,
        options: RecognizerOptions,
    ) -> Result<Self, RecognizerError> {
        let driver = Driver::new(configuration).map_err(RecognizerError::Configuration)?;
        let startup = Startup::new(delays).map_err(RecognizerError::RetryDelay)?;
        let origin = Instant::now();
        let owner = Rc::new_cyclic(move |owner: &Weak<Runtime<H>>| {
            let capture_owner = owner.clone();
            let capture = Capture::new(
                main,
                [configuration.button],
                Box::new(move |input| {
                    capture_owner
                        .upgrade()
                        .is_some_and(|recognizer| recognizer.input(input))
                }),
                options.recipient,
                options.post,
            );
            Runtime {
                owner: owner.clone(),
                host,
                replay_queue: options.replay_queue,
                driver,
                capture,
                startup: RefCell::new(startup),
                retry_delays: RefCell::new(delays.to_vec()),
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

    /// Returns whether the command was accepted. Starting can lead to a retry.
    pub fn command(&self, command: Command) -> bool {
        let owner = self.0.as_ref();
        if owner.closing.get() {
            return false;
        }
        match command {
            Command::Start => owner.start(false),
            Command::Stop => owner.stop(),
            Command::RetryNow => owner.start(true),
            Command::Cancel => owner.driver.cancel(owner),
            Command::Recording(enabled) => owner.driver.recording(owner, enabled),
        }
    }

    /// Read the current projection synchronously without stepping the engine
    /// or expiring input. A closed recognizer has no readable snapshot.
    pub fn snapshot<R>(&self, read: impl FnOnce(Snapshot<'_>) -> R) -> Option<R> {
        (!self.0.closing.get()).then(|| self.0.snapshot(read))
    }

    /// Apply mutable tuning and retry delays. Returns false if unchanged.
    pub fn tune(
        &self,
        configuration: Configuration,
        delays: &[f64],
    ) -> Result<bool, RecognizerError> {
        if self.0.closing.get() {
            return Err(RecognizerError::Closed);
        }
        self.0.tune(configuration, delays)
    }

    /// Stop permanently and recover consumed input, also on drop. Previously
    /// queued replay remains owned by its recipient.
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
    retry_delays: RefCell<Vec<f64>>,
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

    fn tune(&self, configuration: Configuration, delays: &[f64]) -> Result<bool, RecognizerError> {
        validate_retry_delays(delays).map_err(RecognizerError::RetryDelay)?;
        let changed_delays = self.retry_delays.borrow().as_slice() != delays;
        self.driver
            .tune(self, configuration, changed_delays, || {
                if changed_delays {
                    self.retry_delays.replace(delays.to_vec());
                    let reset = self
                        .startup
                        .borrow_mut()
                        .set_delays(delays)
                        .unwrap_or(false);
                    if reset {
                        self.schedule_retry();
                    }
                }
            })
            .map_err(RecognizerError::Configuration)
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
