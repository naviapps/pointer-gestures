mod driver;

use super::capture::Capture;
use super::replay::ReplayBatch;
use super::tap::{InputEvent, InputKind};
use super::{
    Context, MacosOffer, MacosPost, MacosRecipient, MacosRelease, MacosReplayOperation, read_slice,
};
use crate::engine::{
    Config, SessionReportView, StateView, TraceSnapshot, session_report_view, state_view,
};
use driver::{Delivery, Driver, Host, Selection};
use objc2::MainThreadMarker;
use pointer_gesture_macos_run_loop::{Timer, elapsed_ns};
use pointer_gesture_recognition::{
    Configuration, Effect, Event, Lifecycle, Matcher, Point, ReplayMode, Startup,
    validate_retry_delays,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::Instant;

/// Admission for a single press. The matcher is read as the callback returns.
/// A nonnull lease is passed to the match callback and released after that
/// press finishes. A lease without a release callback must stay live until then.
#[repr(C)]
pub struct MacosGestureSelection {
    pub enabled: u32,
    pub modifiers: u32,
    pub matcher: *const Matcher,
    pub lease: *mut c_void,
}

/// Resolves the current press after any older press is recovered. Modifiers are
/// command=1, option=2, control=4 and shift=8. Recording skips modifier approval.
pub type MacosSelect = Option<
    extern "C" fn(
        context: *mut c_void,
        point: Point,
        modifiers: u32,
        recording: u32,
    ) -> MacosGestureSelection,
>;

pub type MacosMatch =
    Option<extern "C" fn(context: *mut c_void, identifier: u64, lease: *mut c_void)>;

/// Snapshot and trace views are borrowed through the callback only. Kind 0
/// is an end-of-step or lifecycle frame, 1 is an ordered trace publication,
/// and 2 discards coalesced visible trace updates. The other fields of kind 2
/// are zero. Lifecycle values match the shared startup view.
#[repr(C)]
#[derive(Default)]
pub struct MacosRecognizerUpdate {
    pub kind: u32,
    pub lifecycle: u32,
    pub start_failed: u32,
    pub state: StateView,
    pub session_report: SessionReportView,
}

pub type MacosObserve =
    Option<extern "C" fn(context: *mut c_void, update: *const MacosRecognizerUpdate)>;

/// Optional callbacks for admission, observation and native delivery. An offer
/// owns each replay and must accept it for later FIFO delivery on the main
/// thread. Without an offer, replay is immediate. A post override borrows the
/// event. The callback context is retained until the last operation using it
/// finishes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MacosRecognizerCallbacks {
    pub select: MacosSelect,
    pub matched: MacosMatch,
    pub observe: MacosObserve,
    pub offer: MacosOffer,
    pub recipient: MacosRecipient,
    pub post: MacosPost,
    pub release_context: MacosRelease,
    pub release_selection: MacosRelease,
}

/// An owned recognizer and its main-thread session event tap.
pub struct MacosRecognizer(Rc<Recognizer>);

struct Lease {
    value: *mut c_void,
    release: MacosRelease,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(release) = self.release {
            release(self.value);
        }
    }
}

struct Recognizer {
    owner: Weak<Self>,
    callbacks: MacosRecognizerCallbacks,
    context: Rc<Context>,
    driver: Driver<Lease>,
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

impl Recognizer {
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
            self.retry_timer
                .arm(self.now().saturating_add(delay), move |_| {
                    if let Some(recognizer) = owner.upgrade() {
                        let accepted = recognizer.startup.borrow_mut().retry(revision);
                        if accepted {
                            recognizer.notify_state();
                            recognizer.attempt_start(revision);
                        }
                    }
                });
        }
    }

    fn tune(&self, configuration: Configuration, delays: &[f64]) -> u32 {
        if validate_retry_delays(delays).is_err() {
            return 2;
        }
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
            .map_or(2, u32::from)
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
        if let Some(observe) = self.callbacks.observe.filter(|_| !self.closing.get()) {
            self.snapshot(observe, self.context.value());
        }
    }

    fn snapshot(
        &self,
        observe: extern "C" fn(*mut c_void, *const MacosRecognizerUpdate),
        context: *mut c_void,
    ) {
        let frame = self.driver.snapshot();
        let value = self.update(0, &frame.status, &frame.trace, frame.last_session.as_ref());
        observe(context, &value);
    }

    fn update(
        &self,
        kind: u32,
        status: &pointer_gesture_recognition::Status,
        trace: &pointer_gesture_recognition::Trace,
        report: Option<&pointer_gesture_recognition::SessionReport>,
    ) -> MacosRecognizerUpdate {
        MacosRecognizerUpdate {
            kind,
            lifecycle: self.startup.borrow().lifecycle() as u32,
            start_failed: self.start_failed.get().into(),
            state: state_view(status, trace),
            session_report: session_report_view(report),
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
        if let Some(offer) = self.callbacks.offer {
            let context = self.context.clone();
            self.capture.enqueue(
                batch,
                Rc::new(move |operation| {
                    offer(
                        context.value(),
                        Box::into_raw(Box::new(MacosReplayOperation(operation))),
                    );
                }),
            );
        } else {
            self.capture.offer(batch, |operation| {
                operation();
                true
            });
        }
    }
}

impl Host<Lease> for Recognizer {
    fn now(&self) -> u64 {
        elapsed_ns(self.origin)
    }

    fn ready_revision(&self) -> Option<u64> {
        let startup = self.startup.borrow();
        (!self.closing.get() && startup.lifecycle() == Lifecycle::Ready).then(|| startup.revision())
    }

    fn select(&self, point: Point, modifiers: u32, recording: bool) -> Selection<Lease> {
        let Some(select) = self.callbacks.select else {
            return Selection {
                enabled: true,
                modifiers: true,
                matcher: None,
                lease: None,
            };
        };
        let selection = select(self.context.value(), point, modifiers, recording.into());
        // SAFETY: Selection leaves its matcher live until the recognizer copies it.
        let matcher = unsafe { selection.matcher.as_ref() }.cloned();
        Selection {
            enabled: selection.enabled != 0,
            modifiers: selection.modifiers != 0,
            matcher,
            lease: (!selection.lease.is_null()).then(|| Lease {
                value: selection.lease,
                release: self.callbacks.release_selection,
            }),
        }
    }

    fn deliver(&self, delivery: Delivery<'_, Lease>) {
        match delivery {
            Delivery::Replay(effect) => self.replay(effect),
            Delivery::Match(identifier, lease) => {
                if let Some(matched) = self.callbacks.matched.filter(|_| !self.closing.get()) {
                    matched(
                        self.context.value(),
                        identifier,
                        lease.map_or(ptr::null_mut(), |lease| lease.value),
                    );
                }
            }
            _ => {
                if let Some(observe) = self.callbacks.observe.filter(|_| !self.closing.get()) {
                    let value = match delivery {
                        Delivery::DiscardVisible => MacosRecognizerUpdate {
                            kind: 2,
                            ..MacosRecognizerUpdate::default()
                        },
                        Delivery::Trace { status, trace } => {
                            let frame = self.driver.snapshot();
                            self.update(1, status, trace, frame.last_session.as_ref())
                        }
                        Delivery::Frame(frame) => {
                            self.update(0, &frame.status, &frame.trace, frame.last_session.as_ref())
                        }
                        _ => unreachable!(),
                    };
                    observe(self.context.value(), &value);
                }
            }
        }
    }

    fn schedule_expiration(&self, deadline: Option<u64>) {
        if self.expiry_deadline.replace(deadline) == deadline {
            return;
        }
        let Some(deadline) = deadline else {
            self.expiry_timer.cancel();
            return;
        };
        let owner = self.owner.clone();
        if !self.expiry_timer.arm(deadline, move |_| {
            if let Some(recognizer) = owner.upgrade() {
                recognizer.expiry_deadline.set(None);
                recognizer.driver.tick(recognizer.as_ref());
            }
        }) {
            self.expiry_deadline.set(None);
        }
    }
}

/// Creates a stopped recognizer. Retry delays are seconds and copied on success.
/// The caller's context transfers only on success. All calls and callbacks use
/// the main thread. A nonnull selection matcher remains live through the press
/// resolver's return so the recognizer can clone it.
///
/// # Safety
/// A nonempty retry delay buffer is readable through the call. Context and
/// callbacks follow the lifetime rules of the corresponding C types.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_recognizer_create(
    configuration: Config,
    delays: *const f64,
    delay_count: usize,
    callbacks: MacosRecognizerCallbacks,
    context: *mut c_void,
) -> *mut MacosRecognizer {
    let Some(main) = MainThreadMarker::new() else {
        return ptr::null_mut();
    };
    let Some(configuration) = configuration.decode() else {
        return ptr::null_mut();
    };
    // SAFETY: The caller supplies the readable retry delay buffer.
    let Some(delays) = (unsafe { read_slice(delays, delay_count) }) else {
        return ptr::null_mut();
    };
    let (Ok(driver), Ok(startup)) = (Driver::new(configuration), Startup::new(delays)) else {
        return ptr::null_mut();
    };
    let host = Rc::new(Context {
        value: context,
        release: callbacks.release_context,
    });
    let origin = Instant::now();
    let recognizer = Rc::new_cyclic(move |owner: &Weak<Recognizer>| {
        let capture_owner = owner.clone();
        let capture = Capture::new(
            [configuration.button],
            Box::new(move |input| {
                capture_owner
                    .upgrade()
                    .is_some_and(|recognizer| recognizer.input(input))
            }),
            host.recipient(callbacks.recipient),
            host.post(callbacks.post),
        );
        Recognizer {
            owner: owner.clone(),
            callbacks,
            context: host,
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
    Box::into_raw(Box::new(MacosRecognizer(recognizer)))
}

/// Command kinds are start=1, stop=2, retry-now=3, cancel-input=4 and recording=5.
/// Value is zero except recording accepts 0 or 1. Returns whether the request
/// was accepted. A start request can lead to an asynchronous retry.
///
/// # Safety
/// The recognizer must be live or null and accessed on the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_recognizer_command(
    recognizer: *const MacosRecognizer,
    command: u32,
    value: u32,
) -> u32 {
    // SAFETY: The caller supplies a live or null main-thread handle.
    let Some(owner) = (unsafe { owner(recognizer) }) else {
        return 0;
    };
    match (command, value) {
        (1, 0) => owner.start(false),
        (2, 0) => owner.stop(),
        (3, 0) => owner.start(true),
        (4, 0) => owner.driver.cancel(owner.as_ref()),
        (5, 0 | 1) => owner.driver.recording(owner.as_ref(), value != 0),
        _ => false,
    }
    .into()
}

/// Reads the current snapshot synchronously through the supplied callback,
/// without replacing the recognizer's observer or expiring input.
///
/// # Safety
/// The recognizer must be live or null and accessed on the main thread.
/// The supplied context is borrowed through the callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_recognizer_snapshot(
    recognizer: *const MacosRecognizer,
    observe: MacosObserve,
    context: *mut c_void,
) -> u32 {
    // SAFETY: The caller supplies a live or null main-thread handle.
    let (Some(owner), Some(observe)) = (unsafe { owner(recognizer) }, observe) else {
        return 0;
    };
    owner.snapshot(observe, context);
    1
}

/// Retains the projected trace during a snapshot or ordered trace callback.
/// The trace owner is null when hidden or when the recognizer is unavailable.
/// A nonnull discard pointer receives the projected discard intent when the
/// recognizer is available. The retained buffers outlive the recognizer.
///
/// # Safety
/// The recognizer must be live or null and accessed on the main thread.
/// The discard pointer must be writable or null. Destroy the returned owner
/// exactly once after all readers finish.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_recognizer_copy_trace(
    recognizer: *const MacosRecognizer,
    discard: *mut u32,
) -> TraceSnapshot {
    // SAFETY: The caller supplies a live or null main-thread handle.
    let Some(owner) = (unsafe { owner(recognizer) }) else {
        return TraceSnapshot::retain(None);
    };
    let frame = owner.driver.snapshot();
    // SAFETY: The caller supplies a writable pointer or null.
    if let Some(discard) = unsafe { discard.as_mut() } {
        *discard = frame.discard_pending_visible_trace.into();
    }
    TraceSnapshot::retain(frame.trace.visible.then_some(&frame.trace))
}

/// Applies tuning and retry delays in seconds. Returns unchanged=0, updated=1
/// or invalid=2. Button and empty-matcher policy stay fixed after construction.
///
/// # Safety
/// The recognizer must be live or null and accessed on the main thread.
/// A nonempty retry delay buffer is readable through the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_recognizer_tune(
    recognizer: *const MacosRecognizer,
    configuration: Config,
    delays: *const f64,
    delay_count: usize,
) -> u32 {
    // SAFETY: The caller supplies a live or null main-thread handle.
    let (Some(owner), Some(configuration)) = (unsafe { owner(recognizer) }, configuration.decode())
    else {
        return 2;
    };
    // SAFETY: The caller supplies the readable retry delay buffer.
    let Some(delays) = (unsafe { read_slice(delays, delay_count) }) else {
        return 2;
    };
    owner.tune(configuration, delays)
}

/// Stops the event source and consumes the recognizer. Previously offered
/// replay operations remain owned by their recipient.
///
/// # Safety
/// The caller gives up ownership of a live or null handle exactly once on the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_recognizer_destroy(
    recognizer: *mut MacosRecognizer,
) {
    if MainThreadMarker::new().is_some() && !recognizer.is_null() {
        // SAFETY: The caller relinquishes its uniquely owned handle.
        let recognizer = unsafe { Box::from_raw(recognizer) };
        recognizer.0.closing.set(true);
        recognizer.0.stop();
    }
}

unsafe fn owner(recognizer: *const MacosRecognizer) -> Option<Rc<Recognizer>> {
    MainThreadMarker::new()?;
    // SAFETY: The caller keeps the handle live while we clone its owner.
    let recognizer = unsafe { recognizer.as_ref()? };
    (!recognizer.0.closing.get()).then(|| recognizer.0.clone())
}
