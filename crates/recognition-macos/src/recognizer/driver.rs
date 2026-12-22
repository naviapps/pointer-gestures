use super::Selection;
use pointer_gesture_recognition::{
    Configuration, Disposition, Effect, Engine, Event, InputStage, InvalidConfiguration, Output,
    Point, Status, Trace,
};
use std::cell::{Cell, RefCell};

pub(super) trait Host<L> {
    fn now(&self) -> u64;
    fn ready_revision(&self) -> Option<u64>;
    fn select(&self, point: Point, modifiers: u32, recording: bool) -> Selection<L>;
    fn deliver(&self, delivery: Delivery<'_, L>);
    fn schedule_expiration(&self, deadline: Option<u64>) -> bool;
}

pub(super) enum Delivery<'a, L> {
    DiscardVisible,
    Replay(&'a Effect),
    Match(u64, Option<&'a L>),
    Trace {
        status: &'a Status,
        trace: &'a Trace,
    },
    Frame(&'a Output),
}

struct State<L> {
    engine: Engine,
    input_generation: u64,
    lease: Option<L>,
    projected: Output,
}

impl<L> State<L> {
    fn retain(&mut self, generation: u64, candidate: &mut Option<L>) -> Option<L> {
        if generation == self.input_generation {
            return None;
        }
        self.input_generation = generation;
        let retired = self.lease.take();
        if generation != 0 {
            self.lease = candidate.take();
        }
        retired
    }
}

pub(super) struct Driver<L> {
    button: u32,
    state: RefCell<State<L>>,
    projection_revision: Cell<u64>,
    match_revision: Cell<u64>,
    press_revision: Cell<u64>,
}

impl<L> Driver<L> {
    pub(super) fn new(config: Configuration) -> Result<Self, InvalidConfiguration> {
        let mut engine = Engine::new(config)?;
        let projected = engine.step(Event::Snapshot, 0);
        Ok(Self {
            button: config.button,
            state: RefCell::new(State {
                engine,
                input_generation: 0,
                lease: None,
                projected,
            }),
            projection_revision: Cell::new(0),
            match_revision: Cell::new(0),
            press_revision: Cell::new(0),
        })
    }

    pub(super) fn start(&self, host: &impl Host<L>) {
        self.step(host, Event::Start);
    }

    pub(super) fn stop(&self, host: &impl Host<L>) {
        self.step(host, Event::Stop);
    }

    pub(super) fn cancel(&self, host: &impl Host<L>) -> bool {
        let should_cancel = {
            let state = self.state.borrow();
            state.input_generation != 0 || state.projected.status.capturing
        };
        should_cancel && self.step(host, Event::Cancel)
    }

    pub(super) fn tick(&self, host: &impl Host<L>) {
        self.step(host, Event::Tick);
    }

    pub(super) fn snapshot(&self) -> Output {
        self.state.borrow().projected.clone()
    }

    pub(super) fn recording(&self, host: &impl Host<L>, enabled: bool) -> bool {
        let now = host.now();
        let output = {
            let mut state = self.state.borrow_mut();
            if state.projected.status.recording == enabled {
                return false;
            }
            state.engine.step(Event::Recording(enabled), now)
        };
        self.deliver(host, output, None, true);
        true
    }

    pub(super) fn tune(
        &self,
        host: &impl Host<L>,
        config: Configuration,
        reset_unchanged: bool,
        update_startup: impl FnOnce(),
    ) -> Result<bool, InvalidConfiguration> {
        let now = host.now();
        let output = {
            let mut state = self.state.borrow_mut();
            if !state.engine.update_tuning(config, now, reset_unchanged)? {
                return Ok(false);
            }
            state.engine.step(Event::Snapshot, now)
        };
        update_startup();
        self.deliver(host, output, None, true);
        Ok(true)
    }

    pub(super) fn input(&self, host: &impl Host<L>, event: Event, modifiers: u32) -> bool {
        let Some(ready) = host.ready_revision() else {
            return false;
        };
        match event {
            Event::Down { point, .. } if !point.is_finite() => false,
            Event::Down { button, point } if button == self.button => {
                self.press(host, ready, point, modifiers)
            }
            Event::Move { button, point } | Event::Up { button, point }
                if button != self.button && !point.is_finite() =>
            {
                false
            }
            Event::Down { .. } | Event::Move { .. } | Event::Up { .. } | Event::Cancel => {
                let now = host.now();
                host.ready_revision() == Some(ready)
                    && self.transition(host, None, |engine| engine.step(event, now))
            }
            _ => false,
        }
    }

    fn press(&self, host: &impl Host<L>, ready: u64, point: Point, flags: u32) -> bool {
        let press = self.press_revision.get().wrapping_add(1);
        self.press_revision.set(press);
        let now = host.now();
        if !self.press_is_current(host, ready, press) {
            return false;
        }
        self.transition(host, None, |engine| engine.prepare_replacement_press(now));
        if !self.press_is_current(host, ready, press) {
            return false;
        }

        // Recovery may revise policy. During selection, any intervening operation
        // that changes the projection can make the returned policy stale.
        let revision = self.projection_revision.get();
        let recording = self.state.borrow().projected.status.recording;
        let Selection {
            enabled,
            modifiers,
            matcher,
            lease,
        } = host.select(point, flags, recording);
        let now = host.now();
        if !self.press_is_current(host, ready, press) || self.projection_revision.get() != revision
        {
            return false;
        }

        let can_match = enabled && modifiers && !recording;
        let mut lease = lease;
        let candidate = if can_match { lease.take() } else { None };
        self.transition(host, candidate, |engine| {
            if can_match {
                if let Some(matcher) = matcher {
                    engine.use_matcher(&matcher);
                } else {
                    engine.matcher_mut().clear();
                }
            }
            engine.press(self.button, point, now, enabled, modifiers)
        })
    }

    fn press_is_current(&self, host: &impl Host<L>, ready: u64, press: u64) -> bool {
        host.ready_revision() == Some(ready) && self.press_revision.get() == press
    }

    fn step(&self, host: &impl Host<L>, event: Event) -> bool {
        let now = host.now();
        self.transition(host, None, |engine| engine.step(event, now))
    }

    fn transition(
        &self,
        host: &impl Host<L>,
        mut candidate: Option<L>,
        step: impl FnOnce(&mut Engine) -> Output,
    ) -> bool {
        let (output, retired) = {
            let mut state = self.state.borrow_mut();
            let output = step(&mut state.engine);
            let retired = state.retain(output.input_generation, &mut candidate);
            (output, retired)
        };
        // Host delivery and lease destruction can both reenter the driver.
        let consumed = output.disposition == Disposition::Consume;
        self.deliver(host, output, retired.as_ref(), false);
        consumed
    }

    fn deliver(
        &self,
        host: &impl Host<L>,
        mut output: Output,
        retired: Option<&L>,
        preserve_match: bool,
    ) {
        let revision = self.projection_revision.get().wrapping_add(1);
        self.projection_revision.set(revision);
        // Recording and tuning can replace a projection while a completed match
        // is still awaiting delivery with its captured lease.
        if !preserve_match {
            self.match_revision.set(revision);
        }
        let match_revision = self.match_revision.get();
        if output.discard_pending_visible_trace {
            host.deliver(Delivery::DiscardVisible);
        }
        for effect in std::mem::take(&mut output.effects) {
            match &effect {
                Effect::Match(id) => {
                    if self.match_revision.get() == match_revision {
                        host.deliver(Delivery::Match(*id, retired));
                    }
                }
                Effect::Publish { status, trace } => {
                    if self.projection_revision.get() == revision {
                        let mut projection = output.clone();
                        projection.status = status.clone();
                        projection.trace = trace.clone();
                        if status.capturing {
                            projection.stage = InputStage::Active;
                        }
                        self.state.borrow_mut().projected = projection;
                        host.deliver(Delivery::Trace { status, trace });
                    }
                }
                // Recovery remains owed to the original physical input across reentry.
                _ => host.deliver(Delivery::Replay(&effect)),
            }
        }
        if self.projection_revision.get() == revision {
            self.state.borrow_mut().projected = output.clone();
            host.deliver(Delivery::Frame(&output));
            if self.projection_revision.get() == revision
                && !host.schedule_expiration(output.deadline_ns)
                && self.projection_revision.get() == revision
            {
                // Do not retain consumed input without a way to expire it.
                self.cancel(host);
            }
        }
    }
}

#[cfg(test)]
mod tests;
