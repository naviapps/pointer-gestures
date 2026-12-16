//! Continuation policy for a restored drag in a host-owned FIFO.

/// Host observations for one ordered drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderedDragEvent {
    /// Check before attempting a deferred Down.
    MayStart,
    /// Record the Down immediately before posting it, if still eligible.
    MarkStarted,
    /// Receive physical movement during owned capture.
    ObserveMovement {
        /// Whether both coordinates can be used for replay.
        finite: bool,
    },
    /// Check if a queued movement or release can post now.
    CanPost,
    /// Release the pending movement slot after the host finishes delivery.
    MovementDrained,
    /// Receive the physical Up during owned capture.
    Release {
        /// Whether both coordinates can be used for replay.
        finite: bool,
    },
    /// Disconnect capture or replace the press before its physical Up.
    LoseOwnership {
        /// Whether an earlier press's queued release still needs to run.
        predecessor_pending: bool,
    },
}

/// The host's next action for the current observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderedDragEffect {
    /// Take no action.
    None,
    /// Proceed with attempted delivery or posting.
    Proceed,
    /// Refresh fallback release flags from movement with unusable coordinates.
    RefreshFlags,
    /// Refresh fallback release flags and position without queuing another movement.
    RefreshPosition,
    /// Refresh fallback release flags and position and queue this movement.
    QueueMovement,
    /// Queue the original physical Up.
    QueueOriginalRelease,
    /// Queue the fallback Up. For a physical Up, refresh flags from that event.
    QueueFallbackRelease,
    /// Keep the existing predecessor release barrier.
    KeepPredecessor,
}

const STARTED: u8 = 1 << 0;
const SUPPRESSED: u8 = 1 << 1;
const CLOSED: u8 = 1 << 2;
const MOTION_PENDING: u8 = 1 << 3;

/// Policy for one accepted open replay. Zeroed storage starts with a Down scheduled.
/// The host retains the FIFO, concrete events, and release barriers.
#[derive(Debug, Default)]
#[repr(C)]
pub struct OrderedDragState {
    reserved: u8,
}

impl OrderedDragState {
    /// Check storage supplied by a foreign caller before applying a transition.
    pub fn is_valid(&self) -> bool {
        self.reserved & !(STARTED | SUPPRESSED | CLOSED | MOTION_PENDING) == 0
            && (self.reserved & SUPPRESSED == 0 || self.reserved & (STARTED | CLOSED) == CLOSED)
    }

    /// Apply one serialized host observation without invoking host code.
    pub fn transition(&mut self, event: OrderedDragEvent) -> OrderedDragEffect {
        use OrderedDragEffect::*;
        use OrderedDragEvent::*;

        match event {
            MayStart if self.reserved & (STARTED | SUPPRESSED) == 0 => Proceed,
            MarkStarted if self.reserved & (STARTED | SUPPRESSED) == 0 => {
                self.reserved |= STARTED;
                Proceed
            }
            CanPost if self.reserved & STARTED != 0 => Proceed,
            MovementDrained => {
                self.reserved &= !MOTION_PENDING;
                None
            }
            ObserveMovement { finite } if self.reserved & CLOSED == 0 => {
                if !finite {
                    RefreshFlags
                } else if self.reserved & MOTION_PENDING != 0 {
                    RefreshPosition
                } else {
                    self.reserved |= MOTION_PENDING;
                    QueueMovement
                }
            }
            Release { finite } if self.reserved & CLOSED == 0 => {
                self.reserved |= CLOSED;
                if finite {
                    QueueOriginalRelease
                } else {
                    QueueFallbackRelease
                }
            }
            LoseOwnership {
                predecessor_pending,
            } if self.reserved & CLOSED == 0 => {
                self.reserved |= CLOSED;
                if self.reserved & STARTED != 0 {
                    QueueFallbackRelease
                } else {
                    self.reserved |= SUPPRESSED;
                    if predecessor_pending {
                        KeepPredecessor
                    } else {
                        None
                    }
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OrderedDragEffect::*, OrderedDragEvent::*, OrderedDragState};

    #[test]
    fn movement_keeps_its_fifo_slot_until_the_host_finishes_posting() {
        let mut drag = OrderedDragState::default();
        let mut step = |event| drag.transition(event);
        assert_eq!(step(ObserveMovement { finite: false }), RefreshFlags);
        assert_eq!(step(ObserveMovement { finite: true }), QueueMovement);
        assert_eq!(step(CanPost), None);
        assert_eq!(step(MayStart), Proceed);
        assert_eq!(step(MarkStarted), Proceed);
        assert_eq!(step(MarkStarted), None);
        assert_eq!(step(CanPost), Proceed);
        assert_eq!(step(ObserveMovement { finite: false }), RefreshFlags);
        assert_eq!(step(ObserveMovement { finite: true }), RefreshPosition);
        assert_eq!(step(MovementDrained), None);
        assert_eq!(step(ObserveMovement { finite: true }), QueueMovement);
    }

    #[test]
    fn retained_up_closes_capture_but_keeps_the_queued_pair_deliverable() {
        for (finite, release) in [(true, QueueOriginalRelease), (false, QueueFallbackRelease)] {
            let mut drag = OrderedDragState::default();
            let mut step = |event| drag.transition(event);
            assert_eq!(step(ObserveMovement { finite: true }), QueueMovement);
            assert_eq!(step(Release { finite }), release);
            assert_eq!(step(Release { finite }), None);
            assert_eq!(
                step(LoseOwnership {
                    predecessor_pending: true,
                }),
                None
            );
            assert_eq!(step(ObserveMovement { finite: true }), None);
            assert_eq!(step(CanPost), None);
            assert_eq!(step(MayStart), Proceed);
            assert_eq!(step(MarkStarted), Proceed);
            assert_eq!(step(CanPost), Proceed);
            assert_eq!(step(MovementDrained), None);
            assert_eq!(step(CanPost), Proceed);
        }
    }

    #[test]
    fn loss_during_start_revalidation_suppresses_the_down_and_its_tail() {
        for (predecessor_pending, effect) in [(true, KeepPredecessor), (false, None)] {
            let mut drag = OrderedDragState::default();
            let mut step = |event| drag.transition(event);
            assert_eq!(step(ObserveMovement { finite: true }), QueueMovement);
            assert_eq!(step(MayStart), Proceed);
            assert_eq!(
                step(LoseOwnership {
                    predecessor_pending
                }),
                effect
            );
            assert_eq!(step(MayStart), None);
            assert_eq!(step(MarkStarted), None);
            assert_eq!(step(CanPost), None);
            assert_eq!(step(MovementDrained), None);
            assert_eq!(step(Release { finite: true }), None);
            assert_eq!(
                step(LoseOwnership {
                    predecessor_pending
                }),
                None
            );
        }
    }

    #[test]
    fn loss_after_down_queues_one_fallback_behind_existing_movement() {
        let mut drag = OrderedDragState::default();
        let mut step = |event| drag.transition(event);
        assert_eq!(step(MarkStarted), Proceed);
        assert_eq!(step(ObserveMovement { finite: true }), QueueMovement);
        assert_eq!(
            step(LoseOwnership {
                predecessor_pending: true,
            }),
            QueueFallbackRelease
        );
        assert_eq!(
            step(LoseOwnership {
                predecessor_pending: false,
            }),
            None
        );
        assert_eq!(step(Release { finite: false }), None);
        assert_eq!(step(ObserveMovement { finite: true }), None);
        assert_eq!(step(CanPost), Proceed);
        assert_eq!(step(MovementDrained), None);
        assert_eq!(step(CanPost), Proceed);
    }
}
