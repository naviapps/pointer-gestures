use super::ordered_drag::{OrderedDragEffect, OrderedDragEvent, OrderedDragState};
use super::tap::REPLAY_MARKER;
use crate::Point;
use crate::replay::{ReplayMode, ReplayPhase, replay_plan};
use objc2_core_foundation::{CFRetained, CGPoint, Type};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventType, CGMouseButton,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[cfg(test)]
mod tests;

/// Work to run once on the main thread.
pub type ReplayOperation = Box<dyn FnOnce()>;
/// Accepts replay operations. See [`ReplayOptions::queue`](super::ReplayOptions::queue).
pub type ReplayQueue = Rc<dyn Fn(ReplayOperation)>;
/// Posts an event.
pub type Post = Rc<dyn Fn(&CGEvent)>;

/// Native events prepared for replay through a capture.
pub(super) struct ReplayBatch {
    pub(super) button: u32,
    mode: ReplayMode,
    events: Vec<CFRetained<CGEvent>>,
}

impl ReplayBatch {
    /// Creates replay events from the supplied points in Quartz screen coordinates.
    /// Returns no batch if the replay plan is invalid or an event cannot be created.
    pub(super) fn new(button: u32, points: &[Point], mode: ReplayMode) -> Option<Self> {
        let plan = replay_plan(points, mode)?;
        let source = replay_source();
        let mut events = Vec::with_capacity(plan.len());
        for step in plan {
            let event = mouse_event(source.as_deref(), button, step.phase, step.point)?;
            CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventClickState, 1);
            events.push(event);
        }
        Some(Self {
            button,
            mode,
            events,
        })
    }

    pub(super) fn ends_capture(&self) -> bool {
        self.mode != ReplayMode::Open
    }

    pub(super) fn is_release_only(&self) -> bool {
        self.mode == ReplayMode::Release
    }

    pub(super) fn apply_capture(
        &self,
        click_count: i64,
        down_flags: CGEventFlags,
        latest_flags: CGEventFlags,
    ) {
        for (index, event) in self.events.iter().enumerate() {
            let flags = if index == 0 && !self.is_release_only() {
                down_flags
            } else {
                latest_flags
            };
            set_metadata(event, flags, click_count);
        }
    }

    pub(super) fn fallback_release(
        &self,
        flags: CGEventFlags,
        click_count: i64,
    ) -> Option<CFRetained<CGEvent>> {
        let location = CGEvent::location(Some(self.events.last()?));
        continuation_release(
            self.button,
            Point {
                x: location.x,
                y: location.y,
            },
            flags,
            click_count,
        )
    }

    pub(super) fn post(&self, post: &Post) {
        for event in &self.events {
            post(event);
        }
    }
}

pub(super) fn continuation_release(
    button: u32,
    point: Point,
    flags: CGEventFlags,
    click_count: i64,
) -> Option<CFRetained<CGEvent>> {
    if !point.is_finite() {
        return None;
    }
    let source = replay_source();
    let event = mouse_event(source.as_deref(), button, ReplayPhase::Up, point)?;
    set_metadata(&event, flags, click_count);
    Some(event)
}

pub(super) fn copy_for_delivery(original: &CGEvent) -> CFRetained<CGEvent> {
    // The original stays suppressed. Retaining it if a copy fails preserves the promised release.
    let event = CGEvent::new_copy(Some(original)).unwrap_or_else(|| original.retain());
    mark(&event);
    event
}

pub(super) fn post_to_hid(event: &CGEvent) {
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
}

fn replay_source() -> Option<CFRetained<CGEventSource>> {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)?;
    CGEventSource::set_local_events_suppression_interval(Some(&source), 0.0);
    Some(source)
}

fn mouse_event(
    source: Option<&CGEventSource>,
    button: u32,
    phase: ReplayPhase,
    point: Point,
) -> Option<CFRetained<CGEvent>> {
    use CGEventType as Event;
    use ReplayPhase::{Down, Move, Up};
    let kind = match (button, phase) {
        (0, Down) => Event::LeftMouseDown,
        (0, Move) => Event::LeftMouseDragged,
        (0, Up) => Event::LeftMouseUp,
        (1, Down) => Event::RightMouseDown,
        (1, Move) => Event::RightMouseDragged,
        (1, Up) => Event::RightMouseUp,
        (_, Down) => Event::OtherMouseDown,
        (_, Move) => Event::OtherMouseDragged,
        (_, Up) => Event::OtherMouseUp,
    };
    let event = CGEvent::new_mouse_event(
        source,
        kind,
        CGPoint::new(point.x, point.y),
        CGMouseButton(button),
    )?;
    mark(&event);
    Some(event)
}

fn mark(event: &CGEvent) {
    CGEvent::set_integer_value_field(
        Some(event),
        CGEventField::EventSourceUserData,
        REPLAY_MARKER,
    );
}

fn set_metadata(event: &CGEvent, flags: CGEventFlags, click_count: i64) {
    CGEvent::set_flags(Some(event), flags);
    CGEvent::set_integer_value_field(
        Some(event),
        CGEventField::MouseEventClickState,
        click_count.max(1),
    );
}

pub(super) struct ReleaseBarrier {
    pending: Cell<bool>,
    notify: Cell<Option<ReplayOperation>>,
}

impl ReleaseBarrier {
    pub(super) fn is_pending(&self) -> bool {
        self.pending.get()
    }

    pub(super) fn on_finish(&self, notify: ReplayOperation) {
        if self.is_pending() {
            self.notify.set(Some(notify));
        } else {
            notify();
        }
    }

    fn finish(&self) {
        self.pending.set(false);
        if let Some(notify) = self.notify.take() {
            notify();
        }
    }
}

/// Owns a restored drag's concrete events independently of the live capture.
pub(super) struct OrderedDrag {
    queue: ReplayQueue,
    post: Post,
    fallback_release: CFRetained<CGEvent>,
    predecessor: Option<Rc<ReleaseBarrier>>,
    state: RefCell<OrderedDragState>,
}

impl OrderedDrag {
    pub(super) fn new(
        queue: ReplayQueue,
        post: Post,
        fallback_release: CFRetained<CGEvent>,
    ) -> Rc<Self> {
        Rc::new(Self {
            queue,
            post,
            fallback_release,
            predecessor: None,
            state: RefCell::default(),
        })
    }

    pub(super) fn successor(
        &self,
        fallback_release: CFRetained<CGEvent>,
        predecessor: Rc<ReleaseBarrier>,
    ) -> Rc<Self> {
        Rc::new(Self {
            queue: self.queue.clone(),
            post: self.post.clone(),
            fallback_release,
            predecessor: Some(predecessor),
            state: RefCell::default(),
        })
    }

    pub(super) fn queue_start(self: &Rc<Self>, deliver: impl FnOnce(&dyn Fn() -> bool) + 'static) {
        let drag = self.clone();
        (self.queue)(Box::new(move || {
            if drag.transition(OrderedDragEvent::MayStart) == OrderedDragEffect::Proceed {
                // Recipient lookup can reenter capture. Record the Down only when posting it.
                deliver(&|| {
                    drag.transition(OrderedDragEvent::MarkStarted) == OrderedDragEffect::Proceed
                });
            }
        }));
    }

    pub(super) fn movement(self: &Rc<Self>, original: &CGEvent) {
        let location = CGEvent::location(Some(original));
        let finite = location.x.is_finite() && location.y.is_finite();
        let action = self.transition(OrderedDragEvent::ObserveMovement { finite });
        if action == OrderedDragEffect::None {
            return;
        }
        CGEvent::set_flags(Some(&self.fallback_release), CGEvent::flags(Some(original)));
        if action == OrderedDragEffect::RefreshFlags {
            return;
        }
        CGEvent::set_location(Some(&self.fallback_release), location);
        if action == OrderedDragEffect::QueueMovement {
            let event = copy_for_delivery(original);
            let drag = self.clone();
            (self.queue)(Box::new(move || {
                drag.post_if_started(&event);
                drag.transition(OrderedDragEvent::MovementDrained);
            }));
        }
    }

    pub(super) fn release(self: &Rc<Self>, original: &CGEvent) -> Option<Rc<ReleaseBarrier>> {
        let location = CGEvent::location(Some(original));
        let finite = location.x.is_finite() && location.y.is_finite();
        match self.transition(OrderedDragEvent::Release { finite }) {
            OrderedDragEffect::QueueOriginalRelease => {
                Some(self.queue_terminal(copy_for_delivery(original)))
            }
            OrderedDragEffect::QueueFallbackRelease => {
                CGEvent::set_flags(Some(&self.fallback_release), CGEvent::flags(Some(original)));
                Some(self.queue_terminal(self.fallback_release.clone()))
            }
            _ => None,
        }
    }

    pub(super) fn lose_ownership(self: &Rc<Self>) -> Option<Rc<ReleaseBarrier>> {
        let predecessor_pending = self
            .predecessor
            .as_ref()
            .is_some_and(|barrier| barrier.is_pending());
        match self.transition(OrderedDragEvent::LoseOwnership {
            predecessor_pending,
        }) {
            OrderedDragEffect::QueueFallbackRelease => {
                Some(self.queue_terminal(self.fallback_release.clone()))
            }
            OrderedDragEffect::KeepPredecessor => self.predecessor.clone(),
            _ => None,
        }
    }

    fn queue_terminal(self: &Rc<Self>, event: CFRetained<CGEvent>) -> Rc<ReleaseBarrier> {
        let barrier = Rc::new(ReleaseBarrier {
            pending: Cell::new(true),
            notify: Cell::new(None),
        });
        let finish = barrier.clone();
        let drag = self.clone();
        (self.queue)(Box::new(move || {
            drag.post_if_started(&event);
            finish.finish();
        }));
        barrier
    }

    fn post_if_started(&self, event: &CGEvent) {
        if self.transition(OrderedDragEvent::CanPost) == OrderedDragEffect::Proceed {
            (self.post)(event);
        }
    }

    fn transition(&self, event: OrderedDragEvent) -> OrderedDragEffect {
        self.state.borrow_mut().transition(event)
    }
}
