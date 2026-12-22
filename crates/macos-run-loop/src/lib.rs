//! Main-run-loop deadlines shared by macOS input and presentation.
#![cfg(target_os = "macos")]

use objc2::MainThreadMarker;
use objc2_core_foundation::{
    CFAbsoluteTimeGetCurrent, CFRetained, CFRunLoop, CFRunLoopTimer, CFRunLoopTimerContext,
    kCFRunLoopCommonModes,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Elapsed monotonic nanoseconds in the caller's clock domain.
pub fn elapsed_ns(origin: Instant) -> u64 {
    u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// A pending deadline could not be scheduled again after an early wake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimerError;

impl std::fmt::Display for TimerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("could not reschedule the run-loop deadline")
    }
}
impl std::error::Error for TimerError {}

type Callback = Box<dyn FnOnce(Result<u64, TimerError>)>;

/// One scheduled deadline on the main run loop, in the supplied clock's nanoseconds.
pub struct Timer(Rc<TimerState>);

impl Timer {
    pub fn new(_main: MainThreadMarker, now: impl Fn() -> u64 + 'static) -> Self {
        Self::with_run_loop(CFRunLoop::main().expect("main thread run loop"), now)
    }

    fn with_run_loop(run_loop: CFRetained<CFRunLoop>, now: impl Fn() -> u64 + 'static) -> Self {
        Self(Rc::new_cyclic(|owner| TimerState {
            owner: owner.clone(),
            now: Box::new(now),
            run_loop,
            generation: Cell::new(0),
            pending: RefCell::new(None),
        }))
    }

    /// Replaces the pending callback. Returns false if initial scheduling fails.
    /// A due callback runs on a later run-loop turn with its monotonic timestamp,
    /// or receives an error if an early wake cannot be scheduled again.
    pub fn arm(
        &self,
        deadline_ns: u64,
        callback: impl FnOnce(Result<u64, TimerError>) + 'static,
    ) -> bool {
        let generation = self.0.cancel();
        let now = (self.0.now)();
        self.0.generation.get() == generation
            && self.0.install(deadline_ns, Box::new(callback), now).is_ok()
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct TimerState {
    owner: Weak<Self>,
    now: Box<dyn Fn() -> u64>,
    run_loop: CFRetained<CFRunLoop>,
    generation: Cell<u64>,
    pending: RefCell<Option<Pending>>,
}

struct Pending {
    timer: CFRetained<CFRunLoopTimer>,
    deadline_ns: u64,
    callback: Callback,
}

impl TimerState {
    fn cancel(&self) -> u64 {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let pending = self.pending.borrow_mut().take();
        if let Some(pending) = pending {
            pending.timer.invalidate();
        }
        generation
    }

    fn install(&self, deadline_ns: u64, callback: Callback, now: u64) -> Result<(), Callback> {
        let delay = Duration::from_nanos(deadline_ns.saturating_sub(now));
        let fire_date = CFAbsoluteTimeGetCurrent() + delay.as_secs_f64();
        let mut context = CFRunLoopTimerContext {
            version: 0,
            info: ptr::from_ref(self).cast_mut().cast(),
            retain: None,
            release: None,
            copyDescription: None,
        };
        // SAFETY: Core Foundation copies the context. The timer is installed on the owner's
        // run loop and invalidated before its Rust owner can release the context pointer.
        let Some(timer) = (unsafe {
            CFRunLoopTimer::new(
                None,
                fire_date,
                0.0,
                0,
                0,
                Some(timer_callback),
                &mut context,
            )
        }) else {
            return Err(callback);
        };
        // SAFETY: Core Foundation initializes the constant for its process lifetime.
        self.run_loop
            .add_timer(Some(&timer), unsafe { kCFRunLoopCommonModes });
        self.pending.replace(Some(Pending {
            timer,
            deadline_ns,
            callback,
        }));
        Ok(())
    }

    fn wake(&self, fired: *mut CFRunLoopTimer) {
        self.wake_with(fired, |deadline, callback, now| {
            self.install(deadline, callback, now)
        });
    }

    fn wake_with(
        &self,
        fired: *mut CFRunLoopTimer,
        rearm: impl FnOnce(u64, Callback, u64) -> Result<(), Callback>,
    ) {
        let pending = self
            .pending
            .borrow_mut()
            .take_if(|pending| CFRetained::as_ptr(&pending.timer).as_ptr() == fired);
        let Some(Pending {
            timer,
            deadline_ns,
            callback,
        }) = pending
        else {
            return;
        };
        timer.invalidate();

        let generation = self.generation.get();
        let now = (self.now)();
        if self.generation.get() != generation {
            return;
        }
        if now < deadline_ns {
            // The run loop's floating-point fire date is only a wake-up hint.
            if let Err(callback) = rearm(deadline_ns, callback, now) {
                callback(Err(TimerError));
            }
        } else {
            callback(Ok(now));
        }
    }
}

unsafe extern "C-unwind" fn timer_callback(timer: *mut CFRunLoopTimer, context: *mut c_void) {
    // SAFETY: Only the timer's run loop calls this function, while its Rust owner is live.
    let context = unsafe { &*context.cast::<TimerState>() };
    // Keep the state alive if the callback invalidates the timer and drops its owner.
    if let Some(state) = context.owner.upgrade() {
        state.wake(timer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::kCFRunLoopDefaultMode;

    fn timer(now: Rc<Cell<u64>>) -> Timer {
        Timer::with_run_loop(CFRunLoop::current().unwrap(), move || now.get())
    }

    fn pending_timer(timer: &Timer) -> CFRetained<CFRunLoopTimer> {
        timer.0.pending.borrow().as_ref().unwrap().timer.clone()
    }

    #[test]
    fn replacement_and_cancellation_discard_old_wakes() {
        let now = Rc::new(Cell::new(0));
        let timer = timer(now.clone());
        assert!(timer.arm(10, |_| panic!("replaced callback")));
        let replaced = pending_timer(&timer);
        assert!(timer.arm(20, |_| panic!("cancelled callback")));
        let cancelled = pending_timer(&timer);

        now.set(20);
        assert!(!replaced.is_valid());
        timer.0.wake(CFRetained::as_ptr(&replaced).as_ptr());
        assert!(cancelled.is_valid());

        timer.cancel();
        assert!(!cancelled.is_valid());
        timer.0.wake(CFRetained::as_ptr(&cancelled).as_ptr());
        assert!(timer.0.pending.borrow().is_none());
    }

    #[test]
    fn deadline_is_monotonic_and_delivered_at_most_once() {
        let now = Rc::new(Cell::new(0));
        let delivered = Rc::new(Cell::new(None));
        let timer = timer(now.clone());
        let output = delivered.clone();
        assert!(timer.arm(20, move |result| output.set(Some(result))));
        let early = pending_timer(&timer);

        now.set(19);
        timer.0.wake(CFRetained::as_ptr(&early).as_ptr());
        assert_eq!(delivered.get(), None);
        let due = pending_timer(&timer);
        assert!(!early.is_valid());

        now.set(20);
        timer.0.wake(CFRetained::as_ptr(&early).as_ptr());
        assert_eq!(delivered.get(), None);
        timer.0.wake(CFRetained::as_ptr(&due).as_ptr());
        assert_eq!(delivered.take(), Some(Ok(20)));
        timer.0.wake(CFRetained::as_ptr(&due).as_ptr());
        assert_eq!(delivered.get(), None);
    }

    #[test]
    fn early_wake_reports_rescheduling_failure_once() {
        let now = Rc::new(Cell::new(0));
        let delivered = Rc::new(Cell::new(None));
        let timer = timer(now.clone());
        let output = delivered.clone();
        assert!(timer.arm(20, move |result| output.set(Some(result))));
        let early = pending_timer(&timer);

        now.set(19);
        let fired = CFRetained::as_ptr(&early).as_ptr();
        timer.0.wake_with(fired, |_, callback, _| Err(callback));
        assert_eq!(delivered.take(), Some(Err(TimerError)));
        assert!(!early.is_valid());
        assert!(timer.0.pending.borrow().is_none());
        timer.0.wake(fired);
        assert_eq!(delivered.take(), None);
    }

    #[test]
    fn common_mode_callbacks_can_rearm_and_drop_the_timer() {
        let timer = timer(Rc::new(Cell::new(20)));
        let run_loop = timer.0.run_loop.clone();
        let owner = Rc::new(RefCell::new(Some(timer)));
        let weak = Rc::downgrade(&owner);
        assert!(owner.borrow().as_ref().unwrap().arm(10, move |now| {
            assert_eq!(now, Ok(20));
            let owner = weak.upgrade().unwrap();
            assert!(owner.borrow().as_ref().unwrap().arm(20, move |now| {
                assert_eq!(now, Ok(20));
                weak.upgrade().unwrap().borrow_mut().take();
            }));
        }));
        let first = pending_timer(owner.borrow().as_ref().unwrap());
        // SAFETY: Core Foundation initializes both constants for its process lifetime.
        let (common_mode, default_mode) = unsafe { (kCFRunLoopCommonModes, kCFRunLoopDefaultMode) };
        assert!(run_loop.contains_timer(Some(&first), common_mode));

        CFRunLoop::run_in_mode(default_mode, 0.2, false);
        assert!(owner.borrow().is_none());
    }
}
