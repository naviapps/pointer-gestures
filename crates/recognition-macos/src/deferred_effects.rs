use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
};

use crate::{MainThreadMarker, ReplayOperation, ReplayQueue};

/// Opt-in main-thread FIFO for deferred gesture actions and native input replay.
///
/// Cancel actions when their host context changes. Replay restores consumed
/// input and stays queued independently of action cancellation or teardown.
/// Callbacks run in the host's scheduler and must return normally to finish
/// delivering the drain.
#[derive(Clone)]
pub struct DeferredEffects {
    pending: Rc<RefCell<Pending>>,
    schedule: Rc<dyn Fn(ReplayOperation)>,
}

impl DeferredEffects {
    /// Create a queue that uses the host's main-thread scheduler. The scheduler
    /// must take ownership of each drain immediately and run it exactly once
    /// on a later turn, including after the recognizer has closed.
    pub fn new(_main: MainThreadMarker, schedule: impl Fn(ReplayOperation) + 'static) -> Self {
        Self::with_scheduler(schedule)
    }

    fn with_scheduler(schedule: impl Fn(ReplayOperation) + 'static) -> Self {
        Self {
            pending: Rc::default(),
            schedule: Rc::new(schedule),
        }
    }

    /// Use this adapter in `RecognizerOptions::replay_queue` or `Capture::enqueue`.
    /// It accepts replay even after [Self::close_actions].
    pub fn replay_queue(&self) -> ReplayQueue {
        let queue = self.clone();
        Rc::new(move |operation| {
            queue.enqueue(Effect::Replay(operation));
        })
    }

    /// Queue host work in the same order as replay. Returns false after
    /// [Self::close_actions], in which case the operation is dropped.
    pub fn enqueue_action(&self, operation: impl FnOnce() + 'static) -> bool {
        self.enqueue(Effect::Action(Box::new(operation)))
    }

    /// Drop queued actions, leaving accepted replay in order. An action that
    /// has started can finish, and later actions can still be enqueued.
    pub fn cancel_actions(&self) {
        self.discard_actions(false);
    }

    /// Drop queued actions and reject future actions. Replay stays available
    /// for recovery first offered while closing the recognizer.
    pub fn close_actions(&self) {
        self.discard_actions(true);
    }

    /// Returns true when no effects are queued or running.
    pub fn is_idle(&self) -> bool {
        let pending = self.pending.borrow();
        pending.effects.is_empty()
            && !pending
                .drain
                .upgrade()
                .is_some_and(|drain| drain.running.get())
    }

    fn enqueue(&self, effect: Effect) -> bool {
        let (drain, needs_schedule) = {
            let mut pending = self.pending.borrow_mut();
            if pending.actions_closed && !effect.is_replay() {
                return false;
            }
            let (drain, needs_schedule) = match pending.drain.upgrade() {
                Some(drain) => (drain, false),
                None => {
                    let drain = Rc::new(Drain {
                        pending: Rc::downgrade(&self.pending),
                        keep_replay: OnceCell::new(),
                        running: Cell::new(false),
                    });
                    pending.drain = Rc::downgrade(&drain);
                    (drain, true)
                }
            };
            if effect.is_replay() {
                drain.keep_replay.get_or_init(|| self.pending.clone());
            }
            pending.effects.push_back(effect);
            (drain, needs_schedule)
        };
        if needs_schedule {
            (self.schedule)(Box::new(move || drain.run()));
        }
        true
    }

    fn discard_actions(&self, close: bool) {
        let discarded = {
            let mut pending = self.pending.borrow_mut();
            pending.actions_closed |= close;
            let (replay, discarded): (_, VecDeque<_>) = std::mem::take(&mut pending.effects)
                .into_iter()
                .partition(Effect::is_replay);
            pending.effects = replay;
            discarded
        };
        // Dropping a host callback can enqueue more work.
        drop(discarded);
    }
}

enum Effect {
    Action(ReplayOperation),
    Replay(ReplayOperation),
}

impl Effect {
    fn is_replay(&self) -> bool {
        matches!(self, Self::Replay(_))
    }

    fn run(self) {
        match self {
            Self::Action(operation) | Self::Replay(operation) => operation(),
        }
    }
}

#[derive(Default)]
struct Pending {
    effects: VecDeque<Effect>,
    drain: Weak<Drain>,
    actions_closed: bool,
}

struct Drain {
    pending: Weak<RefCell<Pending>>,
    // An action-only drain releases its work when the last queue owner goes
    // away. Accepted replay keeps the queue alive until this drain finishes.
    keep_replay: OnceCell<Rc<RefCell<Pending>>>,
    running: Cell<bool>,
}

impl Drain {
    fn run(&self) {
        self.running.set(true);
        while let Some(effect) = self.next() {
            effect.run();
        }
    }

    fn next(&self) -> Option<Effect> {
        self.pending.upgrade()?.borrow_mut().effects.pop_front()
    }
}

#[cfg(test)]
mod tests;
