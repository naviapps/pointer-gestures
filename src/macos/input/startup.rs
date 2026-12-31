use crate::options::nanoseconds;
use std::time::Duration;

/// Whether a recognizer is receiving input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Lifecycle {
    /// Stopped.
    #[default]
    Idle = 0,
    /// Installing the event tap.
    Starting = 1,
    /// Receiving input.
    Ready = 2,
    /// The event tap could not be installed, and another attempt is scheduled.
    Retrying = 3,
    /// The event tap could not be installed, and nothing is scheduled.
    Failed = 4,
}

/// Revision-guarded startup and retry state. Hosts own sleeping, source installation
/// and teardown. A stale completion or scheduled retry can never resurrect a stopped
/// or replaced source. Repeated failures reuse the schedule's last delay.
#[derive(Debug, Default)]
pub(super) struct Startup {
    lifecycle: Lifecycle,
    revision: u64,
    attempt: usize,
    delays: Vec<u64>,
}
impl Startup {
    pub(super) fn new(delays: &[Duration]) -> Self {
        let mut startup = Self::default();
        startup.set_delays(delays);
        startup
    }
    /// Current source lifecycle.
    pub(super) fn lifecycle(&self) -> Lifecycle {
        self.lifecycle
    }
    /// Whether the host still wants the source running.
    pub(super) fn requested(&self) -> bool {
        self.lifecycle != Lifecycle::Idle
    }
    /// Current request revision, used for reentrant and scheduled work.
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }
    fn advance(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
        self.attempt = 0;
    }
    /// Request immediate startup. Ready/starting requests are idempotent.
    pub(super) fn start(&mut self) -> bool {
        if matches!(self.lifecycle, Lifecycle::Ready | Lifecycle::Starting) {
            return false;
        }
        self.advance();
        self.lifecycle = Lifecycle::Starting;
        true
    }
    /// Stop and invalidate all pending attempts. Returns whether teardown is needed.
    pub(super) fn stop(&mut self) -> bool {
        if !self.requested() {
            return false;
        }
        self.advance();
        self.lifecycle = Lifecycle::Idle;
        true
    }
    /// Retry immediately only after an earlier start request.
    pub(super) fn retry_now(&mut self) -> bool {
        self.requested() && self.start()
    }
    /// Accept a scheduled attempt only for the current retrying request.
    pub(super) fn retry(&mut self, revision: u64) -> bool {
        if revision != self.revision || self.lifecycle != Lifecycle::Retrying {
            return false;
        }
        self.lifecycle = Lifecycle::Starting;
        true
    }
    /// Report that a retry could not be scheduled. Keep the policy for explicit
    /// retries, but invalidate outstanding work from the failed request.
    pub(super) fn retry_unscheduled(&mut self, revision: u64) -> bool {
        if revision != self.revision || self.lifecycle != Lifecycle::Retrying {
            return false;
        }
        self.advance();
        self.lifecycle = Lifecycle::Failed;
        true
    }
    /// Record startup completion only if its attempt is still current.
    pub(super) fn complete(&mut self, revision: u64, success: bool) -> bool {
        if revision != self.revision || self.lifecycle != Lifecycle::Starting {
            return false;
        }
        self.lifecycle = if success {
            Lifecycle::Ready
        } else {
            self.failure_state()
        };
        true
    }
    fn failure_state(&self) -> Lifecycle {
        if self.delays.is_empty() {
            Lifecycle::Failed
        } else {
            Lifecycle::Retrying
        }
    }
    /// Next retry delay in nanoseconds. Zero requires a host task yield. Only a
    /// retrying lifecycle advances the schedule; counters saturate without overflow.
    pub(super) fn next_delay(&mut self) -> Option<u64> {
        if self.lifecycle != Lifecycle::Retrying {
            return None;
        }
        let delay = self.delays[self.attempt.min(self.delays.len() - 1)];
        self.attempt = self.attempt.saturating_add(1);
        Some(delay)
    }
    /// Replace retry policy atomically. Pending/failed requests begin the new schedule;
    /// a ready or currently starting source is not restarted. Returns whether pending
    /// task work must be replaced.
    pub(super) fn set_delays(&mut self, delays: &[Duration]) -> bool {
        self.delays = delays.iter().copied().map(nanoseconds).collect();
        if matches!(self.lifecycle, Lifecycle::Retrying | Lifecycle::Failed) {
            self.advance();
            self.lifecycle = self.failure_state();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds<const N: usize>(values: [f64; N]) -> [Duration; N] {
        values.map(Duration::from_secs_f64)
    }

    #[test]
    fn stale_attempts_and_retries_cannot_restart_a_stopped_source() {
        let mut s = Startup::new(&seconds([0., 0.5, 1.]));
        assert!(!s.retry_now());
        assert!(s.start());
        let old = s.revision();
        assert!(!s.start());
        assert!(s.stop());
        assert!(!s.stop());
        assert!(!s.complete(old, true));
        assert!(!s.retry(old));
        assert!(s.start());
        assert!(!s.complete(old, false));
        assert_eq!(s.lifecycle(), Lifecycle::Starting);
        assert!(s.complete(s.revision(), true));
        assert!(!s.retry_now());
    }
    #[test]
    fn retries_repeat_last_delay_and_reconfiguration_invalidates_pending_work() {
        let mut s = Startup::new(&seconds([0., 0.5, 0.5]));
        s.start();
        s.complete(s.revision(), false);
        assert_eq!(s.next_delay(), Some(0));
        for _ in 0..4 {
            assert!(s.retry(s.revision()));
            assert!(s.complete(s.revision(), false));
            assert_eq!(s.next_delay(), Some(500_000_000));
        }
        let old = s.revision();
        assert!(s.set_delays(&[]));
        assert_eq!(s.lifecycle(), Lifecycle::Failed);
        assert_eq!(s.next_delay(), None);
        assert!(!s.retry(old));
        assert!(s.set_delays(&[Duration::MAX]));
        assert_eq!(s.next_delay(), Some(u64::MAX));
        assert!(s.retry_now());
        assert!(s.complete(s.revision(), true));
        assert!(!s.set_delays(&[]));
        assert_eq!(s.lifecycle(), Lifecycle::Ready);
    }
    #[test]
    fn unscheduled_retry_reports_failure_without_losing_policy() {
        let mut s = Startup::new(&seconds([0.5]));
        assert!(s.start());
        let revision = s.revision();
        assert!(s.complete(revision, false));
        assert_eq!(s.next_delay(), Some(500_000_000));
        assert!(!s.retry_unscheduled(revision.wrapping_sub(1)));
        assert!(s.retry_unscheduled(revision));
        assert_eq!(s.lifecycle(), Lifecycle::Failed);
        assert_eq!(s.next_delay(), None);
        assert!(!s.retry(revision));
        assert!(s.retry_now());
        assert!(s.complete(s.revision(), false));
        assert_eq!(s.next_delay(), Some(500_000_000));
    }
}
