use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
};

use super::replay::{ReplayOperation, ReplayQueue};
use objc2::MainThreadMarker;

/// A main-thread queue that keeps your actions and replayed input in order.
///
/// Use it to leave the input callback before running a matched command. Actions can be
/// cancelled, but replayed input is always delivered.
#[derive(Clone)]
pub struct DeferredEffects {
    pending: Rc<RefCell<Pending>>,
    schedule: Rc<dyn Fn(ReplayOperation)>,
}

impl DeferredEffects {
    /// Creates a queue. `schedule` must keep each operation and run it exactly once on a
    /// later turn of the main run loop, even after the recognizer closes.
    pub fn new(_main: MainThreadMarker, schedule: impl Fn(ReplayOperation) + 'static) -> Self {
        Self::with_scheduler(schedule)
    }

    fn with_scheduler(schedule: impl Fn(ReplayOperation) + 'static) -> Self {
        Self {
            pending: Rc::default(),
            schedule: Rc::new(schedule),
        }
    }

    /// The queue to use as [`ReplayOptions::queue`](super::ReplayOptions::queue).
    pub fn replay_queue(&self) -> ReplayQueue {
        let queue = self.clone();
        Rc::new(move |operation| {
            queue.enqueue(Effect::Replay(operation));
        })
    }

    /// Adds an action. Returns false after [`close_actions`](Self::close_actions).
    pub fn enqueue_action(&self, operation: impl FnOnce() + 'static) -> bool {
        self.enqueue(Effect::Action(Box::new(operation)))
    }

    /// Drops the waiting actions.
    pub fn cancel_actions(&self) {
        self.discard_actions(false);
    }

    /// Drops the waiting actions and refuses new ones.
    pub fn close_actions(&self) {
        self.discard_actions(true);
    }

    /// Whether nothing is waiting or running.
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
