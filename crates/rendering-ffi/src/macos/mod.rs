use crate::trace::TraceHandle;
use objc2::MainThreadMarker;
use pointer_gesture_rendering_macos::{DesktopOverlay, MacosOverlayStyle};
use std::ffi::c_void;
use std::ptr;

pub type MacosOverlayStyleProvider = Option<extern "C" fn(*mut c_void, i64) -> MacosOverlayStyle>;
pub type MacosOverlayRelease = Option<extern "C" fn(*mut c_void)>;

/// An inactive or active desktop overlay. Calls and host callbacks run on the main thread.
pub struct MacosOverlay(DesktopOverlay);

struct Context {
    value: *mut c_void,
    release: MacosOverlayRelease,
}

impl Context {
    fn value(&self) -> *mut c_void {
        self.value
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(release) = self.release {
            release(self.value);
        }
    }
}

/// Create an inactive overlay. A required provider receives each display's
/// reported maximum refresh rate. Context ownership transfers only on success.
/// # Safety
/// Context and callbacks must stay valid until the optional release callback runs.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_rendering_macos_overlay_create(
    provide_style: MacosOverlayStyleProvider,
    context: *mut c_void,
    release: MacosOverlayRelease,
) -> *mut MacosOverlay {
    let (Some(main), Some(provide_style)) = (MainThreadMarker::new(), provide_style) else {
        return ptr::null_mut();
    };
    let host = Context {
        value: context,
        release,
    };
    let desktop = DesktopOverlay::new(main, move |maximum_frames_per_second| {
        provide_style(host.value(), maximum_frames_per_second)
    });
    Box::into_raw(Box::new(MacosOverlay(desktop)))
}

/// Activate=1, request a coalesced style refresh=2, deactivate=3.
/// Activation observes native display changes. Deactivation closes all windows
/// and cancels pending refresh and frame work. Returns 1 for accepted commands.
/// # Safety
/// Overlay must be null or live and accessed on the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_macos_overlay_command(
    overlay: *const MacosOverlay,
    command: u32,
) -> u32 {
    let Some(desktop) = (unsafe { owner(overlay) }) else {
        return 0;
    };
    u32::from(match command {
        1 => desktop.activate(),
        2 => desktop.request_refresh(),
        3 => desktop.deactivate(),
        _ => false,
    })
}

/// Submit geometry or a null trace for an ordinary hide. Discard=1 clears
/// visible and pending geometry immediately. Returns 1 while active.
/// # Safety
/// Overlay and trace must be null or live through this main-thread call. Trace
/// ownership stays with the caller. The overlay retains shared geometry as needed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_macos_overlay_update(
    overlay: *const MacosOverlay,
    trace: *const TraceHandle,
    discard: u32,
) -> u32 {
    let Some(desktop) = (unsafe { owner(overlay) }) else {
        return 0;
    };
    if discard > 1 || !desktop.is_active() {
        return 0;
    }
    let trace = if discard == 0 {
        unsafe { trace.as_ref() }.map(|trace| trace.trace.clone())
    } else {
        None
    };
    u32::from(desktop.update(trace, discard == 1))
}

/// Deactivate and release the overlay.
/// # Safety
/// Release a live handle on the main thread exactly once. Null is accepted.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_macos_overlay_destroy(
    overlay: *mut MacosOverlay,
) {
    if MainThreadMarker::new().is_some() && !overlay.is_null() {
        let overlay = unsafe { Box::from_raw(overlay) };
        overlay.0.close();
    }
}

unsafe fn owner(overlay: *const MacosOverlay) -> Option<DesktopOverlay> {
    MainThreadMarker::new()?;
    let overlay = unsafe { overlay.as_ref()? };
    Some(overlay.0.clone())
}
