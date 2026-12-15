use crate::OverlayTrace;

/// Presentation cadence inputs in seconds and the host's coordinate units.
/// States normalize supplied values; nanoseconds are derived internally.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayTiming {
    /// Animation interval in seconds, defaulting to 1/60 second.
    pub interval_seconds: f64,
    /// Coordinate distance allowing a rate-limited immediate update, defaulting to 24.
    pub maximum_point_lag: f64,
}
impl OverlayTiming {
    /// Normalize invalid/non-positive/oversized intervals to 1/60 second and
    /// negative or non-finite lag distances to 24. Zero lag remains valid.
    pub fn new(interval_seconds: f64, maximum_point_lag: f64) -> Self {
        let defaults = Self::default();
        let interval_seconds = if interval_seconds.is_finite()
            && interval_seconds > 0.0
            && interval_seconds <= (i64::MAX / 4) as f64 / 1_000_000_000.0
        {
            interval_seconds
        } else {
            defaults.interval_seconds
        };
        let maximum_point_lag = if maximum_point_lag.is_finite() && maximum_point_lag >= 0.0 {
            maximum_point_lag
        } else {
            defaults.maximum_point_lag
        };
        Self {
            interval_seconds,
            maximum_point_lag,
        }
    }
}
impl Default for OverlayTiming {
    fn default() -> Self {
        Self {
            interval_seconds: 1.0 / 60.0,
            maximum_point_lag: 24.0,
        }
    }
}

/// A value snapshot, valid independently of later updates and reducer destruction.
#[derive(Debug, Clone)]
pub struct OverlayUpdate {
    /// Whether the presented trace changed during this call.
    pub changed: bool,
    /// Current presented trace; none means hidden. Retain it when `changed` is false.
    pub trace: Option<OverlayTrace>,
    /// Next absolute monotonic nanosecond deadline, or none when no tick is needed.
    pub deadline_ns: Option<u64>,
}

struct PendingUpdate {
    // Queued geometry differs from the presented trace.
    trace: Option<OverlayTrace>,
    deadline_ns: u64,
}

/// Serial presentation reducer. Hosts supply monotonic time and schedule `tick`;
/// it owns no timer, observer, callback, graphics API or window.
pub struct OverlayState {
    configuration: OverlayTiming,
    interval_ns: u64,
    trace: Option<OverlayTrace>,
    last_visible: Option<u64>,
    last_lag_bypass: Option<u64>,
    pending: Option<PendingUpdate>,
    now: u64,
}
impl OverlayState {
    /// Create a state with an optional initially presented trace and normalized timing.
    /// `now_ns` establishes the host's monotonic time origin; later clock regressions clamp.
    pub fn new(configuration: OverlayTiming, trace: Option<OverlayTrace>, now_ns: u64) -> Self {
        let configuration = OverlayTiming::new(
            configuration.interval_seconds,
            configuration.maximum_point_lag,
        );
        Self {
            configuration,
            interval_ns: pointer_gesture_recognition::duration_nanoseconds(
                configuration.interval_seconds,
            ),
            last_visible: trace.as_ref().map(|_| now_ns),
            trace,
            last_lag_bypass: None,
            pending: None,
            now: now_ns,
        }
    }
    /// Submit new visible geometry or none to hide, at monotonic nanosecond time.
    /// Ordinary movement coalesces; direction changes and rate-limited large
    /// movement publish immediately. Hiding first presents any pending final trace.
    /// Returning to presented geometry cancels older pending movement or hiding.
    /// Schedule [`Self::tick`] at the returned deadline, even when `changed` is false.
    pub fn update(&mut self, trace: Option<OverlayTrace>, now_ns: u64) -> OverlayUpdate {
        self.now = self.now.max(now_ns);
        if self.trace == trace {
            self.pending = None;
            return self.snapshot(false);
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|update| update.trace == trace)
        {
            return self.snapshot(false);
        }
        let Some(next) = trace else {
            let final_trace = self.pending.take().and_then(|update| update.trace);
            let presented_final = final_trace.is_some();
            if presented_final {
                self.publish(final_trace);
            }
            let deadline = self
                .last_visible
                .map(|t| t.saturating_add(self.interval_ns.saturating_mul(2)));
            if let Some(deadline_ns) = deadline.filter(|&t| t > self.now) {
                self.pending = Some(PendingUpdate {
                    trace: None,
                    deadline_ns,
                });
                return self.snapshot(presented_final);
            }
            self.publish(None);
            return self.snapshot(true);
        };
        let direction_change = self
            .trace
            .as_ref()
            .is_some_and(|t| t.directions() != next.directions());
        let lag = self.trace.as_ref().is_some_and(|t| {
            let a = t.leading_point();
            let b = next.leading_point();
            (a.x - b.x).hypot(a.y - b.y) > self.configuration.maximum_point_lag
        });
        let bypass = lag
            && self
                .last_lag_bypass
                .is_none_or(|t| self.now.saturating_sub(t) >= self.interval_ns);
        let resumed = self
            .pending
            .as_ref()
            .is_some_and(|update| update.trace.is_none());
        if let Some(last_visible) = self.last_visible
            && !resumed
            && !direction_change
            && !bypass
            && self.now.saturating_sub(last_visible) < self.interval_ns
        {
            // Replacing pending data never restarts its timer.
            self.pending = Some(PendingUpdate {
                trace: Some(next),
                deadline_ns: last_visible.saturating_add(self.interval_ns),
            });
            return self.snapshot(false);
        }
        self.pending = None;
        self.publish(Some(next));
        if resumed {
            self.last_lag_bypass = None;
        } else if bypass && !direction_change {
            self.last_lag_bypass = Some(self.now);
        }
        self.snapshot(true)
    }
    /// Deliver monotonic nanosecond time to publish an elapsed pending update or hide.
    /// Clock regressions clamp; absolute deadlines saturate at [`u64::MAX`].
    pub fn tick(&mut self, now_ns: u64) -> OverlayUpdate {
        self.now = self.now.max(now_ns);
        let Some(pending) = self
            .pending
            .take_if(|update| update.deadline_ns <= self.now)
        else {
            return self.snapshot(false);
        };
        self.publish(pending.trace);
        self.snapshot(true)
    }
    /// Replace cadence without resetting visible geometry or pending final hiding.
    /// Deadlines are recomputed from the last actual presentation, never from the
    /// configuration change. A newly due update is delivered during this call.
    pub fn reconfigure(&mut self, configuration: OverlayTiming, now_ns: u64) -> OverlayUpdate {
        self.configuration = OverlayTiming::new(
            configuration.interval_seconds,
            configuration.maximum_point_lag,
        );
        self.interval_ns =
            pointer_gesture_recognition::duration_nanoseconds(self.configuration.interval_seconds);
        if let Some(pending) = self.pending.take() {
            self.update(pending.trace, now_ns)
        } else {
            self.now = self.now.max(now_ns);
            self.snapshot(false)
        }
    }
    /// Immediately discard visible and queued geometry, retaining configuration.
    /// Unlike `update(None, ...)`, this never presents a pending final frame.
    /// No deadline remains; later visible input starts a fresh presentation cadence.
    pub fn clear(&mut self, now_ns: u64) -> OverlayUpdate {
        self.now = self.now.max(now_ns);
        let changed = self.trace.is_some();
        self.pending = None;
        self.publish(None);
        self.snapshot(changed)
    }
    fn publish(&mut self, trace: Option<OverlayTrace>) {
        self.trace = trace;
        self.last_visible = self.trace.as_ref().map(|_| self.now);
        if self.trace.is_none() {
            self.last_lag_bypass = None;
        }
    }
    fn snapshot(&self, changed: bool) -> OverlayUpdate {
        OverlayUpdate {
            changed,
            trace: self.trace.clone(),
            deadline_ns: self.pending.as_ref().map(|update| update.deadline_ns),
        }
    }
}
