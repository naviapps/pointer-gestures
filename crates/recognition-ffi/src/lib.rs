//! C ABI v15. Numeric codes and borrowed views are confined to this boundary.
mod engine;
#[cfg(target_os = "macos")]
mod macos;
mod matcher;
mod ordered_drag;
mod startup;
#[cfg(windows)]
/// cbindgen:ignore
mod windows;
pub use engine::*;
pub use matcher::*;
pub use ordered_drag::*;
use pointer_gesture_recognition::{Point, ReplayMode};

pub const POINTER_GESTURE_RECOGNITION_ABI_VERSION: u32 = 15u32;
pub const POINTER_GESTURE_RECOGNITION_MAX_PATTERN_DIRECTIONS: usize = 4096;
pub const POINTER_GESTURE_RECOGNITION_MAX_REPLAY_STEPS: usize = 65;

const _: () = assert!(
    POINTER_GESTURE_RECOGNITION_MAX_PATTERN_DIRECTIONS
        == pointer_gesture_recognition::MAXIMUM_DIRECTION_RUNS
);

/// Direction zero means equal axis deltas. Valid zero means non-finite input.
#[repr(C)]
pub struct Movement {
    pub valid: u32,
    pub direction: u32,
    pub maximum_axis_delta: f64,
}
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_abi_version() -> u32 {
    POINTER_GESTURE_RECOGNITION_ABI_VERSION
}

/// Direction runs are bounded to 1..4096 and captured at button-down.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_validate_direction_limit(value: i64) -> u32 {
    u32::from(value > 0 && pointer_gesture_recognition::validate_direction_limit(value as usize))
}
/// Finite endpoints can yield an infinite maximum axis delta and a cardinal direction.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_movement(
    sx: f64,
    sy: f64,
    ex: f64,
    ey: f64,
) -> Movement {
    pointer_gesture_recognition::resolve_movement(
        pointer_gesture_recognition::Point { x: sx, y: sy },
        pointer_gesture_recognition::Point { x: ex, y: ey },
    )
    .map_or(
        Movement {
            valid: 0,
            direction: 0,
            maximum_axis_delta: 0.0,
        },
        |m| Movement {
            valid: 1,
            direction: m.direction.map_or(0, |d| d as u32),
            maximum_axis_delta: m.maximum_axis_delta,
        },
    )
}

/// Saturating ceil to nanoseconds. Non-positive or non-finite seconds return zero.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_duration_nanoseconds(seconds: f64) -> u64 {
    pointer_gesture_recognition::duration_nanoseconds(seconds)
}
/// First invalid field: start=1, change=2, total=3, idle=4, points=5, flags=6.
/// Duration flags are total=1 and idle=2. Absent durations are ignored.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_validate_tuning(
    start: f64,
    change: f64,
    total: f64,
    idle: f64,
    durations_present: u32,
    points: i64,
) -> u32 {
    if durations_present > 3 {
        return 6;
    }
    pointer_gesture_recognition::validate_tuning(
        start,
        change,
        (durations_present & 1 != 0).then_some(total),
        (durations_present & 2 != 0).then_some(idle),
        points.max(0) as usize,
    )
    .map_or_else(|error| error as u32, |()| 0)
}

/// One pointer action and its location. Phases are down=1, move=2, and up=3.
#[repr(C)]
pub struct ReplayStepC {
    pub point: Point,
    pub phase: u32,
}

/// Plan open=1, complete=2, or release=3 mode in the caller's output buffer.
/// A buffer of POINTER_GESTURE_RECOGNITION_MAX_REPLAY_STEPS is sufficient.
/// Returns zero for empty/invalid requests or insufficient capacity, without writes.
///
/// # Safety
/// Nonnull, aligned buffers with representable counts must address their
/// declared numbers of initialized input or writable output elements and must
/// not overlap. No buffers are accessed for an unrecognized mode.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_replay_plan(
    mode: u32,
    points: *const Point,
    count: usize,
    output: *mut ReplayStepC,
    capacity: usize,
) -> usize {
    const _: () = assert!(
        POINTER_GESTURE_RECOGNITION_MAX_REPLAY_STEPS
            == pointer_gesture_recognition::MAX_REPLAY_STEPS
    );
    let Some(mode) = replay_mode(mode) else {
        return 0;
    };
    if count == 0
        || points.is_null()
        || !points.is_aligned()
        || count > isize::MAX as usize / size_of::<Point>()
        || capacity == 0
        || output.is_null()
        || !output.is_aligned()
        || capacity > isize::MAX as usize / size_of::<ReplayStepC>()
    {
        return 0;
    }
    let points = unsafe { std::slice::from_raw_parts(points, count) };
    let Some(plan) = pointer_gesture_recognition::replay_plan(points, mode) else {
        return 0;
    };
    let required = plan.len();
    if required > capacity {
        return 0;
    }
    for (index, step) in plan.enumerate() {
        unsafe {
            output.add(index).write(ReplayStepC {
                point: step.point,
                phase: step.phase as u32,
            });
        }
    }
    required
}

fn replay_mode(mode: u32) -> Option<ReplayMode> {
    match mode {
        1 => Some(ReplayMode::Open),
        2 => Some(ReplayMode::Complete),
        3 => Some(ReplayMode::Release),
        _ => None,
    }
}

/// Clamp negative elapsed components, truncate fractions and saturate overflow.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_elapsed_nanoseconds(
    seconds: i64,
    attoseconds: i64,
) -> u64 {
    pointer_gesture_recognition::elapsed_nanoseconds(seconds, attoseconds)
}
