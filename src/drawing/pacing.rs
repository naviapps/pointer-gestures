use super::OverlayTrace;
use crate::options::nanoseconds;
use std::time::Duration;

/// How often an overlay redraws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayTiming {
    /// The shortest time between two frames. Zero and very long intervals fall
    /// back to a 60th of a second.
    pub interval: Duration,
    /// Movement longer than this is drawn before the interval ends, at most once per
    /// interval. Negative and non-finite distances fall back to 24.
    pub max_lag: f64,
}
impl OverlayTiming {
    pub(crate) fn normalized(self) -> Self {
        let defaults = Self::default();
        Self {
            interval: if self.interval.is_zero() || nanoseconds(self.interval) > i64::MAX as u64 / 4
            {
                defaults.interval
            } else {
                self.interval
            },
            max_lag: if self.max_lag.is_finite() && self.max_lag >= 0.0 {
                self.max_lag
            } else {
                defaults.max_lag
            },
        }
    }
}
impl Default for OverlayTiming {
    fn default() -> Self {
        Self {
            interval: Duration::from_nanos(16_666_667),
            max_lag: 24.0,
        }
    }
}

/// What to draw now, and when to continue.
#[derive(Debug, Clone)]
pub struct OverlayUpdate {
    /// Whether to draw. Keep the current image otherwise.
    pub changed: bool,
    /// The trace to show, or `None` to hide it.
    pub trace: Option<OverlayTrace>,
    /// When to call [`OverlayState::tick`] next.
    pub deadline_ns: Option<u64>,
}

struct PendingUpdate {
    // Queued geometry differs from the presented trace.
    trace: Option<OverlayTrace>,
    deadline_ns: u64,
}

/// Decides when a moving trace is worth redrawing.
///
/// Movement is collected into frames, a new direction shows at once, and the last
/// frame stays long enough to be seen before the trace hides. It has no clock: pass the
/// time in nanoseconds from any monotonic clock, and call [`tick`](Self::tick) at the
/// returned deadline.
pub struct OverlayState {
    timing: OverlayTiming,
    interval_ns: u64,
    trace: Option<OverlayTrace>,
    last_visible: Option<u64>,
    last_lag_bypass: Option<u64>,
    pending: Option<PendingUpdate>,
    now: u64,
}
impl OverlayState {
    /// Creates a state that already shows `trace`.
    pub fn new(timing: OverlayTiming, trace: Option<OverlayTrace>, now_ns: u64) -> Self {
        let timing = timing.normalized();
        Self {
            timing,
            interval_ns: nanoseconds(timing.interval),
            last_visible: trace.as_ref().map(|_| now_ns),
            trace,
            last_lag_bypass: None,
            pending: None,
            now: now_ns,
        }
    }
    /// Submits the latest trace, or `None` to hide it.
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
            .is_some_and(|t| !t.has_same_directions(&next));
        let lag = self.trace.as_ref().is_some_and(|t| {
            let a = t.leading_point();
            let b = next.leading_point();
            (a.x - b.x).hypot(a.y - b.y) > self.timing.max_lag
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
    /// Shows a frame, or hides the trace, if its time has come.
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
    /// Changes the timing and keeps what is shown and waiting.
    pub fn reconfigure(&mut self, timing: OverlayTiming, now_ns: u64) -> OverlayUpdate {
        self.timing = timing.normalized();
        self.interval_ns = nanoseconds(self.timing.interval);
        if let Some(pending) = self.pending.take() {
            self.update(pending.trace, now_ns)
        } else {
            self.now = self.now.max(now_ns);
            self.snapshot(false)
        }
    }
    /// Hides the trace at once and drops a waiting frame.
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
