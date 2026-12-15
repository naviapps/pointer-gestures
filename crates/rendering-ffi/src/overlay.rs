use crate::trace::TraceHandle;
use pointer_gesture_rendering::{OverlayState, OverlayTiming, OverlayUpdate};

/// Code: success=0, null overlay=1. On success, the trace is null when hidden.
/// Every non-null trace is independently owned, even when changed is zero.
/// Release it once with pointer_gesture_rendering_trace_destroy.
#[repr(C)]
pub struct OverlayResult {
    pub trace: *mut TraceHandle,
    pub changed: u32,
    pub deadline_present: u32,
    pub deadline_ns: u64,
    pub code: u32,
}

impl OverlayResult {
    fn from_update(update: Option<OverlayUpdate>) -> Self {
        match update {
            Some(update) => Self {
                trace: update.trace.map_or(std::ptr::null_mut(), |trace| {
                    Box::into_raw(Box::new(TraceHandle::new(trace)))
                }),
                changed: u32::from(update.changed),
                deadline_present: u32::from(update.deadline_ns.is_some()),
                deadline_ns: update.deadline_ns.unwrap_or(0),
                code: 0,
            },
            None => Self {
                trace: std::ptr::null_mut(),
                changed: 0,
                deadline_present: 0,
                deadline_ns: 0,
                code: 1,
            },
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_rendering_overlay_configuration(
    interval_seconds: f64,
    maximum_point_lag: f64,
) -> OverlayTiming {
    OverlayTiming::new(interval_seconds, maximum_point_lag)
}
/// Create a serial reducer and normalize cadence from interval_seconds and lag.
/// Supply monotonic nanoseconds, schedule returned deadlines and publish changed
/// results. Clock regressions are clamped. Null traces mean hidden and Boolean
/// outputs use 0/1.
///
/// # Safety
/// Initial trace is null (hidden) or live; it is cloned, never retained by pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_overlay_create(
    configuration: OverlayTiming,
    trace: *const TraceHandle,
    now_ns: u64,
) -> *mut OverlayState {
    Box::into_raw(Box::new(OverlayState::new(
        configuration,
        unsafe { trace.as_ref() }.map(|t| t.trace.clone()),
        now_ns,
    )))
}
/// # Safety
/// OverlayState must be null or live and exclusively accessed.
/// The input trace must be null or live and immutable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_overlay_update(
    overlay: *mut OverlayState,
    trace: *const TraceHandle,
    now_ns: u64,
) -> OverlayResult {
    OverlayResult::from_update(
        unsafe { overlay.as_mut() }
            .map(|state| state.update(unsafe { trace.as_ref() }.map(|t| t.trace.clone()), now_ns)),
    )
}
/// Immediately discard visible and queued geometry and pending deadlines.
///
/// # Safety
/// OverlayState must be null or live and exclusively accessed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_overlay_clear(
    overlay: *mut OverlayState,
    now_ns: u64,
) -> OverlayResult {
    OverlayResult::from_update(unsafe { overlay.as_mut() }.map(|state| state.clear(now_ns)))
}
/// # Safety
/// OverlayState must be null or live and exclusively accessed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_overlay_tick(
    overlay: *mut OverlayState,
    now_ns: u64,
) -> OverlayResult {
    OverlayResult::from_update(unsafe { overlay.as_mut() }.map(|state| state.tick(now_ns)))
}
/// Recompute pending cadence from the last actual presentation, retaining trace
/// and pending final hiding. The host owns its clock and window.
///
/// # Safety
/// OverlayState must be null or live and exclusively accessed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_overlay_configure(
    overlay: *mut OverlayState,
    configuration: OverlayTiming,
    now_ns: u64,
) -> OverlayResult {
    OverlayResult::from_update(
        unsafe { overlay.as_mut() }.map(|state| state.reconfigure(configuration, now_ns)),
    )
}
/// # Safety
/// OverlayState must be null or exclusively owned and destroyed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_rendering_overlay_destroy(overlay: *mut OverlayState) {
    if !overlay.is_null() {
        drop(unsafe { Box::from_raw(overlay) });
    }
}
