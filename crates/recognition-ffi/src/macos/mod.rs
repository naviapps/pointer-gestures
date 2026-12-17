mod capture;
mod recognizer;
mod replay;
mod scheduler;
mod tap;

use capture::Capture;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSScreen, NSWindow};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGEvent, CGEventType};
use pointer_gesture_recognition::Point;
use replay::{Operation, ReplayBatch, post_to_hid};
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;
use tap::{InputKind, is_main_thread};

pub type MacosInput = Option<
    extern "C" fn(
        context: *mut c_void,
        kind: u32,
        button: u32,
        point: Point,
        modifiers: u32,
    ) -> u32,
>;
pub type MacosRecipient =
    Option<extern "C" fn(context: *mut c_void, point: Point, window: *mut i64) -> u32>;
pub type MacosPost = Option<extern "C" fn(context: *mut c_void, event: *const c_void)>;
pub type MacosRelease = Option<extern "C" fn(context: *mut c_void)>;
pub type MacosOffer =
    Option<extern "C" fn(context: *mut c_void, operation: *mut MacosReplayOperation) -> u32>;

/// A macOS capture and all its callbacks are confined to the main thread.
pub struct MacosCapture(Rc<Capture>);

/// An owned native replay operation. It may outlive the capture that created it.
pub struct MacosReplayOperation(Operation);

struct Context {
    value: *mut c_void,
    release: MacosRelease,
}

impl Context {
    fn value(&self) -> *mut c_void {
        self.value
    }

    fn recipient(self: &Rc<Self>, callback: MacosRecipient) -> capture::RecipientLookup {
        if let Some(recipient) = callback {
            let host = self.clone();
            Rc::new(move |point| {
                let mut window = 0;
                (recipient(host.value, point, &mut window) != 0).then_some(window)
            })
        } else {
            Rc::new(front_window)
        }
    }

    fn post(self: &Rc<Self>, callback: MacosPost) -> replay::Post {
        if let Some(post) = callback {
            let host = self.clone();
            Rc::new(move |event| post(host.value, ptr::from_ref(event).cast()))
        } else {
            Rc::new(post_to_hid)
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(release) = self.release {
            release(self.value);
        }
    }
}

/// Copies the button list. Takes ownership of the context only on success.
/// Input kinds are down=1, move=2, up=3 and cancel=4.
/// A post callback borrows the Core Graphics event for the duration of the call.
///
/// # Safety
/// A nonempty button list must point to that many readable values for this call.
/// The context must remain valid until its release callback runs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_create(
    buttons: *const u32,
    count: usize,
    input: MacosInput,
    recipient: MacosRecipient,
    post: MacosPost,
    release: MacosRelease,
    context: *mut c_void,
) -> *mut MacosCapture {
    if !is_main_thread() {
        return ptr::null_mut();
    }
    let Some(input) = input else {
        return ptr::null_mut();
    };
    // SAFETY: The caller provides the button list for this call.
    let Some(buttons) = (unsafe { read_slice(buttons, count) }) else {
        return ptr::null_mut();
    };
    let context = Rc::new(Context {
        value: context,
        release,
    });
    let host = context.clone();
    let handler = Box::new(move |input_event: tap::InputEvent<'_>| {
        let (kind, button) = match input_event.kind {
            InputKind::Down(button) => (1, button),
            InputKind::Move(button) => (2, button),
            InputKind::Up(button) => (3, button),
            InputKind::EscapeDown | InputKind::Disabled => (4, 0),
        };
        input(
            host.value,
            kind,
            button,
            input_event.point,
            input_event.modifiers,
        ) != 0
    });
    Box::into_raw(Box::new(MacosCapture(Capture::new(
        buttons.iter().copied(),
        handler,
        context.recipient(recipient),
        context.post(post),
    ))))
}

/// Starts the session event tap on the main run loop.
///
/// # Safety
/// Capture must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_start(
    capture: *const MacosCapture,
) -> u32 {
    // SAFETY: The caller supplies a live handle or null.
    unsafe { capture_owner(capture) }
        .is_some_and(|capture| capture.start())
        .into()
}

/// Detaches capture before running recovery. A valid callback runs once even when stopped.
///
/// # Safety
/// Capture must be null or live. The context must remain valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_stop(
    capture: *const MacosCapture,
    recover: MacosRelease,
    context: *mut c_void,
) {
    // SAFETY: The caller supplies a live handle or null.
    if let Some(capture) = unsafe { capture_owner(capture) } {
        capture.stop(|| {
            if let Some(recover) = recover {
                recover(context);
            }
        });
    }
}

/// Stops capture and consumes the handle. Accepted replay operations remain owned by the host.
///
/// # Safety
/// Capture must be null or live and must not be destroyed twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_destroy(
    capture: *mut MacosCapture,
) {
    if is_main_thread() && !capture.is_null() {
        // SAFETY: The caller is giving up its unique ownership of the capture handle.
        let capture = unsafe { Box::from_raw(capture) };
        capture.0.stop(|| {});
    }
}

/// Resets in-progress dispatch when replacing an injected input handler.
///
/// # Safety
/// Capture must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_reset_handler(
    capture: *const MacosCapture,
) {
    // SAFETY: The caller supplies a live handle or null.
    if let Some(capture) = unsafe { capture_owner(capture) } {
        capture.reset_handler();
    }
}

/// Injects a borrowed Core Graphics event through the same dispatch as the native tap.
///
/// # Safety
/// Capture and event must be null or live through this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_dispatch(
    capture: *const MacosCapture,
    event_type: u32,
    event: *const c_void,
) -> u32 {
    // SAFETY: The caller supplies a live handle or null.
    let Some(capture) = (unsafe { capture_owner(capture) }) else {
        return 0;
    };
    // SAFETY: The event is borrowed from a live Core Graphics reference for this call.
    unsafe { event.cast::<CGEvent>().as_ref() }
        .is_some_and(|event| capture.inject(CGEventType(event_type), event))
        .into()
}

/// Offers replay operations in request order. Modes are open=1, complete=2 and release=3.
/// The offer callback takes ownership of each operation and must finish it exactly once.
/// Return 1 only after accepting delivery. Ordered offers must always accept, must drain later in
/// FIFO order, and may be called for the continued drag after this call returns.
/// On the main thread the context ownership transfers even when the request cannot be accepted.
/// An unowned context (null release callback) must remain valid for all offers.
///
/// # Safety
/// Capture must be null or live, and points must be readable for this call.
/// The callback context must remain valid until its release callback runs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_capture_replay(
    capture: *const MacosCapture,
    button: u32,
    mode: u32,
    points: *const Point,
    count: usize,
    ordered: u32,
    offer: MacosOffer,
    release: MacosRelease,
    context: *mut c_void,
) -> u32 {
    if !is_main_thread() {
        return 0;
    }
    let host = Context {
        value: context,
        release,
    };
    // SAFETY: The caller supplies a live handle or null.
    let Some(capture) = (unsafe { capture_owner(capture) }) else {
        return 0;
    };
    let (Some(offer), Some(mode)) = (offer, super::replay_mode(mode)) else {
        return 0;
    };
    // SAFETY: The caller provides the points for this call only.
    let Some(points) = (unsafe { read_slice(points, count) }) else {
        return 0;
    };
    let Some(batch) = ReplayBatch::new(button, points, mode) else {
        return 0;
    };
    let enqueue = move |operation: Operation| {
        let operation = Box::into_raw(Box::new(MacosReplayOperation(operation)));
        offer(host.value(), operation) != 0
    };
    if ordered == 0 {
        capture.offer(batch, enqueue).into()
    } else {
        capture
            .enqueue(
                batch,
                Rc::new(move |operation| {
                    enqueue(operation);
                }),
            )
            .into()
    }
}

/// Consumes a replay operation. Deliver=1 runs it on the main thread, deliver=0 releases it.
///
/// # Safety
/// Operation must be null or live, and the caller must give up its ownership.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_macos_replay_finish(
    operation: *mut MacosReplayOperation,
    deliver: u32,
) {
    if is_main_thread() && !operation.is_null() {
        // SAFETY: The host hands back its uniquely owned operation once.
        let MacosReplayOperation(run) = *unsafe { Box::from_raw(operation) };
        if deliver != 0 {
            run();
        }
    }
}

unsafe fn capture_owner(capture: *const MacosCapture) -> Option<Rc<Capture>> {
    if !is_main_thread() {
        return None;
    }
    // SAFETY: The caller guarantees a valid handle for the synchronous clone.
    // Reentrant host code may then stop or destroy the handle while this call is active.
    unsafe { capture.as_ref() }.map(|capture| capture.0.clone())
}

unsafe fn read_slice<'a, T>(values: *const T, count: usize) -> Option<&'a [T]> {
    if count == 0 {
        return Some(&[]);
    }
    if values.is_null() || !values.is_aligned() || count > isize::MAX as usize / size_of::<T>() {
        return None;
    }
    // SAFETY: The caller provides readable aligned storage for all the values.
    Some(unsafe { std::slice::from_raw_parts(values, count) })
}

fn front_window(point: Point) -> Option<i64> {
    let main = MainThreadMarker::new()?;
    let screen = NSScreen::screens(main).firstObject()?;
    let frame = screen.frame();
    let cocoa = CGPoint::new(point.x, frame.origin.y + frame.size.height - point.y);
    Some(NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(cocoa, 0, main) as i64)
}
