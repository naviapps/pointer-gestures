use super::{
    Context, MacosOffer, MacosPost, MacosRecipient, MacosRelease, MacosReplayOperation, read_slice,
};
use crate::engine::{
    Config, SessionReportView, StateView, TraceSnapshot, session_report_view, state_view,
};
use objc2::MainThreadMarker;
use pointer_gesture_recognition::{Matcher, Point};
use pointer_gesture_recognition_macos::{
    Command, Recognizer, RecognizerHost, RecognizerOptions, Selection, Snapshot, Update,
};
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;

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
pub struct MacosRecognizer(Rc<Recognizer<Callbacks>>);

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

struct Callbacks {
    native: MacosRecognizerCallbacks,
    context: Rc<Context>,
}

impl RecognizerHost for Callbacks {
    type Lease = Lease;

    fn select(&self, point: Point, modifiers: u32, recording: bool) -> Selection<Lease> {
        let Some(select) = self.native.select else {
            return Selection::default();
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
                release: self.native.release_selection,
            }),
        }
    }

    fn matched(&self, identifier: u64, lease: Option<&Lease>) {
        if let Some(matched) = self.native.matched {
            matched(
                self.context.value(),
                identifier,
                lease.map_or(ptr::null_mut(), |lease| lease.value),
            );
        }
    }

    fn observe(&self, update: Update<'_>) {
        if let Some(observe) = self.native.observe {
            let update = match update {
                Update::DiscardVisible => MacosRecognizerUpdate {
                    kind: 2,
                    ..MacosRecognizerUpdate::default()
                },
                Update::Trace(snapshot) => update_view(1, snapshot),
                Update::Snapshot(snapshot) => update_view(0, snapshot),
            };
            observe(self.context.value(), &update);
        }
    }
}

fn update_view(kind: u32, snapshot: Snapshot<'_>) -> MacosRecognizerUpdate {
    MacosRecognizerUpdate {
        kind,
        lifecycle: snapshot.lifecycle as u32,
        start_failed: snapshot.start_failed.into(),
        state: state_view(snapshot.status, snapshot.trace),
        session_report: session_report_view(snapshot.last_session),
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
    let context = Rc::new(Context {
        value: context,
        release: Cell::new(None),
    });
    let options = RecognizerOptions {
        recipient: context.recipient(callbacks.recipient),
        post: context.post(callbacks.post),
        replay_queue: callbacks.offer.map(|offer| {
            let context = context.clone();
            Rc::new(move |operation| {
                offer(
                    context.value(),
                    Box::into_raw(Box::new(MacosReplayOperation(operation))),
                );
            }) as _
        }),
    };
    let host = Callbacks {
        native: callbacks,
        context: context.clone(),
    };
    let Ok(recognizer) = Recognizer::new(main, configuration, delays, host, options) else {
        return ptr::null_mut();
    };
    // Validation succeeded, so the caller's context now belongs to the recognizer.
    context.release.set(callbacks.release_context);
    Box::into_raw(Box::new(MacosRecognizer(Rc::new(recognizer))))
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
    let command = match (command, value) {
        (1, 0) => Command::Start,
        (2, 0) => Command::Stop,
        (3, 0) => Command::RetryNow,
        (4, 0) => Command::Cancel,
        (5, 0 | 1) => Command::Recording(value != 0),
        _ => return 0,
    };
    owner.command(command).into()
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
    owner
        .snapshot(|snapshot| observe(context, &update_view(0, snapshot)))
        .is_some()
        .into()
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
    owner
        .snapshot(|snapshot| {
            // SAFETY: The caller supplies a writable pointer or null.
            if let Some(discard) = unsafe { discard.as_mut() } {
                *discard = snapshot.discard_pending_visible_trace.into();
            }
            TraceSnapshot::retain(snapshot.trace.visible.then_some(snapshot.trace))
        })
        .unwrap_or_else(|| TraceSnapshot::retain(None))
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
    owner.tune(configuration, delays).map_or(2, u32::from)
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
        recognizer.0.close();
    }
}

unsafe fn owner(recognizer: *const MacosRecognizer) -> Option<Rc<Recognizer<Callbacks>>> {
    MainThreadMarker::new()?;
    // SAFETY: The caller keeps the handle live while we clone its owner.
    // Reentrant host code may destroy the outer handle while this call is active.
    unsafe { recognizer.as_ref() }.map(|recognizer| recognizer.0.clone())
}
