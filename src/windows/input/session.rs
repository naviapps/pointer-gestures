use super::{Error, Policy, SessionContext};
use crate::replay::{ReplayMode, ReplayPhase, replay_plan};
use crate::{Disposition, Effect, Engine, Event, InvalidOptions, Matcher, Options, Output, Point};

// Side-specific modifier virtual keys, in the same order as native snapshots.
#[cfg(windows)]
pub(crate) const MODIFIER_KEYS: [u16; 8] = [0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0x5b, 0x5c];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MouseAction {
    Move,
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Injection {
    Mouse {
        point: Point,
        action: MouseAction,
        time: u32,
    },
    Key {
        index: usize,
        down: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pointer {
    pub point: Point,
    pub modifiers: u8,
    pub time: u32,
}

pub(crate) struct Delivery {
    pub output: Output,
    pub epoch: Option<u64>,
    pub press_id: u64,
    pub release: Option<Pointer>,
    pub consume: bool,
    pub injections: Vec<Injection>,
    pub logical_before: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogicalPress {
    Up,
    Down,
    // An accepted down still requires a confirmed recovery close. While closing,
    // later physical input cannot change the native logical state.
    Closing,
}

impl LogicalPress {
    fn is_down(self) -> bool {
        self != Self::Up
    }
}

/// Checks the limits of native input on top of the engine's own.
pub(crate) fn validate(options: Options) -> Result<Options, Error> {
    options.validate().map_err(Error::Options)?;
    if options.button > 4 {
        return Err(Error::Options(InvalidOptions::Button));
    }
    if options.max_points > 4096 {
        return Err(Error::Options(InvalidOptions::MaxPoints));
    }
    Ok(options)
}

/// Session metadata belongs to the adapter, independently of engine snapshots.
pub(crate) struct Session {
    pub engine: Engine,
    pub button: u32,
    pub policy: Policy,
    epoch: Option<u64>,
    pub physical_down: bool,
    pub last: Pointer,
    press: Option<Pointer>,
    press_id: u64,
    captured: bool,
    logical: LogicalPress,
}
impl Session {
    #[cfg(windows)]
    pub(crate) fn current_press_id(&self) -> u64 {
        self.press_id
    }

    #[cfg(windows)]
    pub(crate) fn diagnostic_state(&self) -> super::DiagnosticState {
        super::DiagnosticState {
            physical_down: self.physical_down,
            captured: self.captured,
            logical_down: self.logical.is_down(),
            epoch: self.epoch,
        }
    }

    pub fn new(options: Options, matcher: &Matcher) -> Result<Self, Error> {
        let mut engine = Engine::new(validate(options)?).map_err(Error::Options)?;
        engine.set_matcher(matcher);
        Ok(Self {
            engine,
            button: options.button,
            policy: Policy::default(),
            epoch: None,
            physical_down: false,
            last: Pointer {
                point: Point { x: 0., y: 0. },
                modifiers: 0,
                time: 0,
            },
            press: None,
            press_id: 0,
            captured: false,
            logical: LogicalPress::Up,
        })
    }

    pub fn use_context(&mut self, context: SessionContext) -> Result<(), Error> {
        if context.policy.required_modifiers > 15 {
            return Err(Error::InvalidModifiers);
        }
        self.engine.set_matcher(&context.matcher);
        self.policy = context.policy;
        self.epoch = Some(context.epoch);
        Ok(())
    }

    pub fn pointer(&mut self, action: MouseAction, pointer: Pointer, now: u64) -> Delivery {
        self.last = pointer;
        let is_tracked_release = action == MouseAction::Up && self.physical_down;
        if action == MouseAction::Down && self.physical_down {
            // A repeated native down is still part of the original held press.
            // Cancel recognition without replacing its capture/replay lifetime;
            // only the balancing up permits a fresh recognition generation.
            let mut delivery = self.control(Event::Cancel, now);
            delivery.consume = true;
            delivery.output.disposition = Disposition::Consume;
            return delivery;
        }
        let was_logical = self.logical.is_down();
        let output = match action {
            MouseAction::Down => {
                self.press_id = self.press_id.wrapping_add(1);
                self.physical_down = true;
                self.press = Some(pointer);
                let groups = modifier_groups(pointer.modifiers);
                let output = self.engine.press(
                    self.button,
                    pointer.point,
                    now,
                    self.policy.enabled,
                    groups & self.policy.required_modifiers == self.policy.required_modifiers,
                );
                self.captured = output.disposition == Disposition::Consume;
                output
            }
            MouseAction::Move => self.engine.step(
                Event::Move {
                    button: self.button,
                    point: pointer.point,
                },
                now,
            ),
            MouseAction::Up => {
                self.physical_down = false;
                self.engine.step(
                    Event::Up {
                        button: self.button,
                        point: pointer.point,
                    },
                    now,
                )
            }
        };
        let mut delivery = self.deliver(output);
        // A low-level Windows move must pass while the original press is hidden:
        // suppressing it freezes the system cursor and makes the next relative
        // packet/up refer to the old location. No target button-down was delivered.
        if action == MouseAction::Move && !was_logical && delivery.injections.is_empty() {
            delivery.consume = false;
        }
        if self.logical != LogicalPress::Closing && self.captured && was_logical {
            // Restored input remains an ordered native stream until physical up.
            // Suppress and queue its tail too: it may arrive before a deferred
            // down has been submitted outside the hook callback.
            if !delivery.injections.iter().any(|x| {
                matches!(
                    x,
                    Injection::Mouse {
                        action: MouseAction::Up,
                        ..
                    }
                )
            }) {
                delivery.injections.push(Injection::Mouse {
                    point: pointer.point,
                    action,
                    time: pointer.time,
                });
            }
            delivery.consume = true;
        } else if action == MouseAction::Up && self.captured {
            delivery.consume = true;
        }
        if action == MouseAction::Move && !delivery.injections.is_empty() && self.captured {
            delivery.consume = true;
        }
        if action == MouseAction::Up {
            // An up with no tracked down cannot close an earlier replay batch.
            delivery.release = is_tracked_release.then_some(pointer);
            if self.logical != LogicalPress::Closing {
                self.logical = LogicalPress::Up;
            }
            self.press = None;
            self.captured = false;
        }
        delivery.output.disposition = if delivery.consume {
            Disposition::Consume
        } else {
            Disposition::PassThrough
        };
        delivery
    }

    /// Keep a normally passed press behind native work already in flight.
    /// Its original up must follow the deferred down through the same queue.
    pub fn defer_passthrough_down(&mut self, delivery: &mut Delivery) {
        debug_assert!(self.physical_down && !self.captured && !delivery.consume);
        debug_assert_eq!(delivery.press_id, self.press_id);
        let press = self.press.unwrap_or(self.last);
        self.captured = true;
        delivery.consume = true;
        delivery.output.disposition = Disposition::Consume;
        if self.logical != LogicalPress::Closing {
            self.logical = LogicalPress::Down;
            delivery.injections.push(Injection::Mouse {
                point: press.point,
                action: MouseAction::Down,
                time: press.time,
            });
        }
    }

    pub fn control(&mut self, event: Event, now: u64) -> Delivery {
        let output = self.engine.step(event, now);
        self.deliver(output)
    }

    pub fn shutdown(&mut self, now: u64) -> Delivery {
        let mut delivery = self.control(Event::Stop, now);
        // Once hooks are removed, the remaining real release must have a down
        // to balance. Restore a held press instead of injecting a complete click
        // and letting a second real release escape after teardown.
        if self.logical == LogicalPress::Up && self.physical_down && self.captured {
            let origin = self.press.unwrap_or(self.last).point;
            self.recover_points(
                &[origin, self.last.point],
                ReplayMode::Open,
                &mut delivery.injections,
            );
        }
        if self.logical == LogicalPress::Down && !self.physical_down {
            self.recover_points(
                &[self.last.point],
                ReplayMode::Release,
                &mut delivery.injections,
            );
        }
        delivery
    }

    fn deliver(&mut self, mut output: Output) -> Delivery {
        let consume = output.disposition == Disposition::Consume;
        let logical_before = self.logical.is_down();
        let mut injections = vec![];
        // Input effects have already been applied by this adapter. Exposing them
        // as host work would invite duplicate input injection.
        output.effects.retain(|effect| {
            if matches!(effect, Effect::Match(_) | Effect::Publish { .. }) {
                return true;
            }
            if self.logical != LogicalPress::Closing {
                self.recover(effect, &mut injections);
            }
            false
        });
        Delivery {
            output,
            epoch: self.epoch,
            press_id: self.press_id,
            release: None,
            consume,
            injections,
            logical_before,
        }
    }

    fn recover(&mut self, effect: &Effect, result: &mut Vec<Injection>) {
        let recovered_press = if self.physical_down {
            ReplayMode::Open
        } else {
            ReplayMode::Complete
        };
        let (points, mode) = match effect {
            Effect::Click { point, .. } => (std::slice::from_ref(point), recovered_press),
            Effect::Drag { points, .. } => (points.as_ref(), recovered_press),
            Effect::DragStart { points, .. } => (points.as_ref(), ReplayMode::Open),
            Effect::Release { point, .. } if self.logical.is_down() && !self.physical_down => {
                (std::slice::from_ref(point), ReplayMode::Release)
            }
            _ => return,
        };
        self.recover_points(points, mode, result);
    }

    fn recover_points(&mut self, points: &[Point], mode: ReplayMode, result: &mut Vec<Injection>) {
        let Some(steps) = replay_plan(points, mode) else {
            return;
        };
        let press = self.press.unwrap_or(self.last);
        for step in steps {
            let (action, time) = match step.phase {
                ReplayPhase::Down => {
                    modifiers(self.last.modifiers, press.modifiers, result);
                    self.logical = LogicalPress::Down;
                    (MouseAction::Down, press.time)
                }
                ReplayPhase::Move => (MouseAction::Move, self.last.time),
                ReplayPhase::Up => {
                    self.logical = LogicalPress::Up;
                    (MouseAction::Up, self.last.time)
                }
            };
            result.push(Injection::Mouse {
                point: step.point,
                action,
                time,
            });
            if action == MouseAction::Down {
                modifiers(press.modifiers, self.last.modifiers, result);
            }
        }
        if !matches!(mode, ReplayMode::Release) && points.last() != Some(&self.last.point) {
            result.push(Injection::Mouse {
                point: self.last.point,
                action: MouseAction::Move,
                time: self.last.time,
            });
        }
    }

    pub fn injection_failed(&mut self, logical_before: bool, accepted: &[Injection]) {
        self.logical = if logical_before {
            LogicalPress::Down
        } else {
            LogicalPress::Up
        };
        for event in accepted {
            match event {
                Injection::Mouse {
                    action: MouseAction::Down,
                    ..
                } => self.logical = LogicalPress::Down,
                Injection::Mouse {
                    action: MouseAction::Up,
                    ..
                } => self.logical = LogicalPress::Up,
                _ => {}
            }
        }
    }

    /// Reconcile one failed native batch before discarding speculative queued work.
    /// A released older press must close before restoring the currently held one.
    pub fn reconcile_failed(
        &mut self,
        press_id: u64,
        logical_before: bool,
        accepted: &[Injection],
        release: Option<Pointer>,
    ) -> Option<Injection> {
        self.injection_failed(logical_before, accepted);
        if self.logical.is_down()
            && let Some(release) = release
        {
            self.logical = LogicalPress::Closing;
            return Some(Injection::Mouse {
                point: release.point,
                action: MouseAction::Up,
                time: release.time,
            });
        }
        // A changed identity requires a prior physical up. If its metadata was
        // lost, retain the open native state and forbid a replacement down.
        if self.logical.is_down() && self.press_id != press_id {
            self.logical = LogicalPress::Closing;
        }
        None
    }

    /// Only actual acceptance of the old up permits current-press recovery.
    pub fn replay_close_completed(&mut self, accepted: bool) {
        if self.logical == LogicalPress::Closing && accepted {
            self.logical = LogicalPress::Up;
        }
    }
}

fn modifiers(from: u8, to: u8, out: &mut Vec<Injection>) {
    for index in 0..8 {
        let bit = 1 << index;
        if from & bit != 0 && to & bit == 0 {
            out.push(Injection::Key { index, down: false });
        }
    }
    for index in 0..8 {
        let bit = 1 << index;
        if from & bit == 0 && to & bit != 0 {
            out.push(Injection::Key { index, down: true });
        }
    }
}

pub(crate) fn modifier_groups(sides: u8) -> u32 {
    (0..4).fold(0, |groups, i| {
        groups
            | if sides & (3 << (i * 2)) != 0 {
                1 << i
            } else {
                0
            }
    })
}

/// Map physical pixels, including negative monitor origins, to SendInput's
/// inclusive virtual-desktop coordinate range.
pub(crate) fn absolute(value: f64, origin: i32, extent: i32) -> i32 {
    if extent <= 1 {
        return 0;
    }
    ((value - f64::from(origin)) * 65535. / f64::from(extent - 1))
        .round()
        .clamp(0., 65535.) as i32
}

#[cfg(test)]
mod tests;
