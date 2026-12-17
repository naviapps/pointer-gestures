use super::replay::{
    Operation, OrderedDrag, Post, Queue, ReleaseBarrier, ReplayBatch, continuation_release,
    copy_for_delivery, post_to_hid,
};
use super::tap::{EventDispatcher, InputEvent, InputKind, Tap};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSScreen, NSWindow};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventType};
use pointer_gesture_recognition::Point;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

type InputHandler = Box<dyn Fn(InputEvent<'_>) -> bool>;

/// Looks up the front window number at a point in the input coordinate space.
pub type RecipientLookup = Rc<dyn Fn(Point) -> Option<i64>>;

type Presses = HashMap<u32, Vec<Rc<Press>>>;
type PendingRelease = (Rc<ReleaseBarrier>, Rc<OrderedDrag>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Replayed {
    None,
    DownAccepted,
    DiscardTail,
}

struct Press {
    click_count: i64,
    down_flags: CGEventFlags,
    latest_flags: Cell<CGEventFlags>,
    recipient: Option<(Point, i64)>,
    consumed: Cell<bool>,
    replayed: Cell<Replayed>,
    retired: Cell<bool>,
    drag: RefCell<Option<Rc<OrderedDrag>>>,
}

impl Press {
    fn recipient_matches(&self, lookup: &RecipientLookup) -> bool {
        self.recipient
            .is_none_or(|(point, window)| lookup(point) == Some(window))
    }
}

struct Dispatch {
    kind: InputKind,
    press: Rc<Press>,
    accepted_release: bool,
}

#[derive(Default)]
struct State {
    tap: Option<Tap>,
    presses: Presses,
    recovery: Vec<Presses>,
    recovery_index: Option<usize>,
    depth: usize,
    dispatch: Option<Dispatch>,
    releases: HashMap<u32, PendingRelease>,
}

enum Delivery {
    Offer(Box<dyn FnOnce(Operation) -> bool>),
    Ordered(Queue),
}

impl Delivery {
    fn offer(self, operation: Operation) -> bool {
        match self {
            Self::Offer(offer) => offer(operation),
            Self::Ordered(queue) => {
                queue(operation);
                true
            }
        }
    }
}

/// Main-thread session event capture with recovery for consumed input.
/// Call [`Self::stop`] before releasing the last owner to recover retained input.
pub struct Capture {
    dispatcher: Rc<EventDispatcher>,
    handler: InputHandler,
    recipient: RecipientLookup,
    post: Post,
    press_revision: Cell<u64>,
    state: RefCell<State>,
}

impl Capture {
    /// Creates stopped capture for the selected button numbers and Escape.
    /// The handler returns `true` to consume an input event. Without overrides,
    /// recipient lookup uses the front AppKit window and replay posts to the HID tap.
    pub fn new(
        main: MainThreadMarker,
        buttons: impl IntoIterator<Item = u32>,
        handler: Box<dyn Fn(InputEvent<'_>) -> bool>,
        recipient: Option<RecipientLookup>,
        post: Option<Post>,
    ) -> Rc<Self> {
        Self::with_callbacks(
            buttons,
            handler,
            recipient.unwrap_or_else(|| Rc::new(move |point| front_window(main, point))),
            post.unwrap_or_else(|| Rc::new(post_to_hid)),
        )
    }

    fn with_callbacks(
        buttons: impl IntoIterator<Item = u32>,
        handler: InputHandler,
        recipient: RecipientLookup,
        post: Post,
    ) -> Rc<Self> {
        Rc::new(Self {
            dispatcher: Rc::new(EventDispatcher::new(buttons)),
            handler,
            recipient,
            post,
            press_revision: Cell::new(0),
            state: RefCell::default(),
        })
    }

    /// Restarts the session tap on the main run loop and reports installation success.
    pub fn start(self: &Rc<Self>) -> bool {
        self.stop(|| {});
        self.install()
    }

    pub(super) fn install(self: &Rc<Self>) -> bool {
        let owner = Rc::downgrade(self);
        let Some(tap) = Tap::start(self.dispatcher.clone(), move |event| {
            owner
                .upgrade()
                .is_some_and(|capture| capture.on_input(event))
        }) else {
            return false;
        };
        self.state.borrow_mut().tap = Some(tap);
        true
    }

    /// Detaches the tap and runs recovery once, including when already stopped.
    /// Previously offered replay operations can still be delivered.
    pub fn stop(self: &Rc<Self>, recover: impl FnOnce()) {
        let tap = self.state.borrow_mut().tap.take();
        drop(tap);
        self.reset_handler();
        self.recover(recover);
    }

    /// Invalidates an in-flight dispatch and resets Escape press ownership.
    pub fn reset_handler(&self) {
        self.invalidate_press();
        self.state.borrow_mut().dispatch = None;
        self.dispatcher.reset();
    }

    /// Dispatches a borrowed event through the same path as the native tap.
    /// Returns whether the original event was consumed.
    pub fn inject(self: &Rc<Self>, kind: CGEventType, event: &CGEvent) -> bool {
        self.dispatcher
            .dispatch(kind, event, |input| self.on_input(input))
    }

    fn recover(self: &Rc<Self>, recover: impl FnOnce()) {
        let presses = std::mem::take(&mut self.state.borrow_mut().presses);
        let mut detached = Presses::new();
        let mut drags = Vec::new();
        for (button, presses) in presses {
            for press in presses {
                let drag = press.drag.borrow_mut().take();
                if let Some(drag) = drag {
                    press.retired.set(true);
                    drags.push((button, drag));
                } else {
                    detached.entry(button).or_default().push(press);
                }
            }
        }
        let index = {
            let mut state = self.state.borrow_mut();
            let index = state.recovery.len();
            state.recovery.push(detached);
            index
        };
        for (button, drag) in drags {
            self.retain_release(button, drag.lose_ownership(), drag);
        }
        self.in_context(Some(index), recover);
        self.state.borrow_mut().recovery.pop();
    }

    fn in_context<T>(&self, recovery_index: Option<usize>, run: impl FnOnce() -> T) -> T {
        let previous =
            std::mem::replace(&mut self.state.borrow_mut().recovery_index, recovery_index);
        let result = run();
        self.state.borrow_mut().recovery_index = previous;
        result
    }

    fn on_input(self: &Rc<Self>, input: InputEvent<'_>) -> bool {
        if input.kind == InputKind::Disabled {
            self.invalidate_press();
            self.state.borrow_mut().dispatch = None;
            self.recover(|| {
                (self.handler)(input);
            });
            if let Some(tap) = self.state.borrow().tap.as_ref() {
                tap.enable();
            }
            return false;
        }
        if matches!(input.kind, InputKind::Down(_)) {
            self.invalidate_press();
        }
        let revision = self.press_revision.get();
        if let Some(button) = button(input.kind)
            && self.continue_drag(button, &input, revision)
        {
            return true;
        }
        if self.press_revision.get() != revision {
            return false;
        }
        {
            let mut state = self.state.borrow_mut();
            state.depth += 1;
            state.dispatch = None;
        }
        let consumed = self.dispatch(input, revision);
        let mut state = self.state.borrow_mut();
        state.dispatch = None;
        state.depth -= 1;
        if state.depth == 0 {
            for presses in state.presses.values_mut() {
                if presses.len() > 1 {
                    presses.drain(..presses.len() - 1);
                }
            }
        }
        consumed
    }

    fn invalidate_press(&self) {
        self.press_revision
            .set(self.press_revision.get().wrapping_add(1));
    }

    fn dispatch(&self, input: InputEvent<'_>, revision: u64) -> bool {
        let kind = input.kind;
        let Some(button) = button(kind) else {
            return self.in_context(None, || (self.handler)(input));
        };
        let mut press = self.first_press(button);
        if matches!(kind, InputKind::Down(_)) {
            if let Some(previous) = &press
                && previous.replayed.get() == Replayed::DiscardTail
            {
                self.retire(button, previous);
            }
            let next = self.new_press(input.point, input.event);
            if self.press_revision.get() != revision {
                return false;
            }
            self.add_press(button, next.clone());
            press = Some(next);
        } else if let Some(press) = &press {
            if press.replayed.get() == Replayed::DiscardTail {
                if matches!(kind, InputKind::Up(_)) {
                    self.retire(button, press);
                }
                return true;
            }
            press.latest_flags.set(CGEvent::flags(Some(input.event)));
            let mut state = self.state.borrow_mut();
            if state.depth == 1 && input.point.is_finite() && press.consumed.get() {
                state.dispatch = Some(Dispatch {
                    kind,
                    press: press.clone(),
                    accepted_release: false,
                });
            }
        }
        let consumed = self.in_context(None, || (self.handler)(input));
        if let Some(press) = press {
            match kind {
                InputKind::Down(_) => {
                    press.consumed.set(consumed);
                    if !consumed {
                        self.retire(button, &press);
                    }
                }
                InputKind::Move(_) => {
                    if press.drag.borrow().is_some()
                        || press.replayed.get() == Replayed::DiscardTail
                    {
                        return true;
                    }
                }
                InputKind::Up(_) => self.retire(button, &press),
                _ => {}
            }
        }
        consumed
            || self
                .state
                .borrow()
                .dispatch
                .as_ref()
                .is_some_and(|dispatch| dispatch.accepted_release)
    }

    /// Transfers one replay operation to the callback and reports acceptance.
    /// The callback can run it immediately or retain it for later main-thread delivery.
    pub fn offer(
        self: &Rc<Self>,
        batch: ReplayBatch,
        offer: impl FnOnce(Operation) -> bool + 'static,
    ) -> bool {
        self.replay(batch, Delivery::Offer(Box::new(offer)))
    }

    /// Offers a replay to an ordered queue that accepts every operation.
    /// Continued movement and release of an open drag use the same queue.
    pub fn enqueue(self: &Rc<Self>, batch: ReplayBatch, queue: Queue) -> bool {
        let batch = if batch.ends_capture() {
            batch
        } else {
            match self.start_drag(batch, queue.clone()) {
                Ok(accepted) => return accepted,
                Err(batch) => batch,
            }
        };
        self.replay(batch, Delivery::Ordered(queue))
    }

    fn replay(self: &Rc<Self>, batch: ReplayBatch, delivery: Delivery) -> bool {
        let button = batch.button;
        let press = {
            let state = self.state.borrow();
            let presses = state
                .recovery_index
                .map_or(&state.presses, |i| &state.recovery[i]);
            presses
                .get(&button)
                .and_then(|presses| presses.first())
                .cloned()
        };
        let Some(press) = press else {
            let post = self.post.clone();
            return delivery.offer(Box::new(move || batch.post(&post)));
        };
        batch.apply_capture(
            press.click_count,
            press.down_flags,
            press.latest_flags.get(),
        );
        if !batch.ends_capture() {
            let post = self.post.clone();
            let lookup = self.recipient.clone();
            let captured = press.clone();
            let accepted = delivery.offer(Box::new(move || {
                captured.replayed.set(Replayed::DownAccepted);
                deliver(&batch, &captured, &lookup, &post, &|| true);
            }));
            if accepted && press.replayed.get() != Replayed::DiscardTail {
                press.replayed.set(Replayed::DownAccepted);
            }
            return accepted;
        }

        if batch.is_release_only()
            && self.state.borrow().recovery_index.is_none()
            && press.consumed.get()
            && press.replayed.get() != Replayed::DownAccepted
            && press.drag.borrow().is_none()
        {
            if !delivery.offer(Box::new(|| {})) {
                return false;
            }
            if self.claim_release(button, &press) {
                self.retire(button, &press);
            } else if self
                .state
                .borrow()
                .presses
                .get(&button)
                .and_then(|presses| presses.last())
                .is_some_and(|current| Rc::ptr_eq(current, &press))
            {
                press.replayed.set(Replayed::DiscardTail);
            } else {
                self.retire(button, &press);
            }
            return true;
        }

        let owner = Rc::downgrade(self);
        let captured = press.clone();
        let post = self.post.clone();
        let lookup = self.recipient.clone();
        if !delivery.offer(Box::new(move || {
            if let Some(capture) = owner.upgrade() {
                capture.retire(button, &captured);
            }
            deliver(&batch, &captured, &lookup, &post, &|| true);
        })) {
            return false;
        }
        self.retire(button, &press);
        self.claim_release(button, &press);
        true
    }

    fn claim_release(&self, button: u32, press: &Rc<Press>) -> bool {
        let mut state = self.state.borrow_mut();
        if state.recovery_index.is_none()
            && let Some(dispatch) = &mut state.dispatch
            && dispatch.kind == InputKind::Up(button)
            && Rc::ptr_eq(&dispatch.press, press)
        {
            dispatch.accepted_release = true;
            return true;
        }
        false
    }

    fn start_drag(&self, batch: ReplayBatch, queue: Queue) -> Result<bool, ReplayBatch> {
        let button = batch.button;
        let candidate = || {
            let state = self.state.borrow();
            let dispatch = state.dispatch.as_ref()?;
            if state.recovery_index.is_some()
                || state.depth != 1
                || dispatch.kind != InputKind::Move(button)
            {
                return None;
            }
            let press = state.presses.get(&button)?.first()?;
            if !Rc::ptr_eq(press, &dispatch.press) || press.drag.borrow().is_some() {
                return None;
            }
            Some(press.clone())
        };
        let Some(press) = candidate() else {
            return Err(batch);
        };
        let Some(release) = batch.fallback_release(press.latest_flags.get(), press.click_count)
        else {
            return Ok(false);
        };
        batch.apply_capture(
            press.click_count,
            press.down_flags,
            press.latest_flags.get(),
        );
        let drag = OrderedDrag::new(queue, self.post.clone(), release);
        press.drag.replace(Some(drag.clone()));
        let lookup = self.recipient.clone();
        let post = self.post.clone();
        drag.queue_start(move |begin| deliver(&batch, &press, &lookup, &post, begin));
        Ok(true)
    }

    fn continue_drag(self: &Rc<Self>, button: u32, input: &InputEvent<'_>, revision: u64) -> bool {
        let press = self.first_press(button);
        let drag = press.as_ref().and_then(|press| press.drag.borrow().clone());
        if let (Some(press), Some(drag)) = (press, drag) {
            if matches!(input.kind, InputKind::Move(_)) {
                drag.movement(input.event);
                return true;
            }
            press.drag.replace(None);
            self.retire(button, &press);
            if matches!(input.kind, InputKind::Up(_)) {
                self.retain_release(button, drag.release(input.event), drag);
                return true;
            }
            let barrier = drag.lose_ownership();
            self.retain_release(button, barrier.clone(), drag.clone());
            return barrier
                .is_some_and(|barrier| self.replace_drag(button, input, &drag, barrier, revision));
        }
        if !matches!(input.kind, InputKind::Down(_)) {
            return false;
        }
        let pending = self.state.borrow().releases.get(&button).cloned();
        pending.is_some_and(|(barrier, drag)| {
            barrier.is_pending() && self.replace_drag(button, input, &drag, barrier, revision)
        })
    }

    fn replace_drag(
        &self,
        button: u32,
        input: &InputEvent<'_>,
        previous: &OrderedDrag,
        barrier: Rc<ReleaseBarrier>,
        revision: u64,
    ) -> bool {
        if self.press_revision.get() != revision {
            return false;
        }
        let flags = CGEvent::flags(Some(input.event));
        let click_count =
            CGEvent::integer_value_field(Some(input.event), CGEventField::MouseEventClickState);
        let Some(release) = continuation_release(button, input.point, flags, click_count) else {
            return true;
        };
        let press = self.new_press(input.point, input.event);
        if self.press_revision.get() != revision {
            return false;
        }
        press.consumed.set(true);
        let following = previous.successor(release, barrier);
        press.drag.replace(Some(following.clone()));
        self.add_press(button, press.clone());
        let event = copy_for_delivery(input.event);
        let post = self.post.clone();
        let lookup = self.recipient.clone();
        following.queue_start(move |begin| {
            if press.recipient_matches(&lookup) && begin() {
                post(&event);
            }
        });
        true
    }

    fn retain_release(
        self: &Rc<Self>,
        button: u32,
        barrier: Option<Rc<ReleaseBarrier>>,
        drag: Rc<OrderedDrag>,
    ) {
        let Some(barrier) = barrier.filter(|barrier| barrier.is_pending()) else {
            return;
        };
        let displaced = self
            .state
            .borrow_mut()
            .releases
            .insert(button, (barrier.clone(), drag));
        drop(displaced);
        let owner = Rc::downgrade(self);
        let pending = Rc::downgrade(&barrier);
        barrier.on_finish(Box::new(move || {
            if let (Some(owner), Some(pending)) = (owner.upgrade(), pending.upgrade()) {
                let released = {
                    let mut state = owner.state.borrow_mut();
                    state
                        .releases
                        .get(&button)
                        .is_some_and(|(barrier, _)| Rc::ptr_eq(barrier, &pending))
                        .then(|| state.releases.remove(&button))
                };
                drop(released);
            }
        }));
    }

    fn new_press(&self, point: Point, event: &CGEvent) -> Rc<Press> {
        let flags = CGEvent::flags(Some(event));
        let recipient = point
            .is_finite()
            .then(|| (self.recipient)(point))
            .flatten()
            .map(|window| (point, window));
        Rc::new(Press {
            click_count: CGEvent::integer_value_field(
                Some(event),
                CGEventField::MouseEventClickState,
            )
            .max(1),
            down_flags: flags,
            latest_flags: Cell::new(flags),
            recipient,
            consumed: Cell::new(false),
            replayed: Cell::new(Replayed::None),
            retired: Cell::new(false),
            drag: RefCell::default(),
        })
    }

    fn first_press(&self, button: u32) -> Option<Rc<Press>> {
        self.state.borrow().presses.get(&button)?.first().cloned()
    }

    fn add_press(&self, button: u32, press: Rc<Press>) {
        self.state
            .borrow_mut()
            .presses
            .entry(button)
            .or_default()
            .push(press);
    }

    fn retire(&self, button: u32, press: &Rc<Press>) {
        if press.retired.replace(true) {
            return;
        }
        let mut state = self.state.borrow_mut();
        remove_press(&mut state.presses, button, press);
        for recovery in &mut state.recovery {
            remove_press(recovery, button, press);
        }
    }
}

fn button(kind: InputKind) -> Option<u32> {
    match kind {
        InputKind::Down(button) | InputKind::Move(button) | InputKind::Up(button) => Some(button),
        _ => None,
    }
}

fn remove_press(presses: &mut Presses, button: u32, press: &Rc<Press>) {
    if let Some(captures) = presses.get_mut(&button) {
        captures.retain(|current| !Rc::ptr_eq(current, press));
        if captures.is_empty() {
            presses.remove(&button);
        }
    }
}

fn deliver(
    batch: &ReplayBatch,
    press: &Press,
    lookup: &RecipientLookup,
    post: &Post,
    begin: &dyn Fn() -> bool,
) {
    if press.replayed.get() == Replayed::DiscardTail {
        return;
    }
    if !batch.is_release_only() && !press.recipient_matches(lookup) {
        press.replayed.set(Replayed::DiscardTail);
        return;
    }
    if begin() {
        batch.post(post);
    }
}

fn front_window(main: MainThreadMarker, point: Point) -> Option<i64> {
    let screen = NSScreen::screens(main).firstObject()?;
    let frame = screen.frame();
    let cocoa = CGPoint::new(point.x, frame.origin.y + frame.size.height - point.y);
    Some(NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(cocoa, 0, main) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_graphics::CGMouseButton;
    use std::rc::Weak;

    #[test]
    fn a_recipient_callback_cannot_admit_a_down_after_the_handler_was_reset() {
        let owner: Rc<RefCell<Weak<Capture>>> = Rc::new(RefCell::default());
        let recipient_owner = owner.clone();
        let invalidate_first = Cell::new(true);
        let capture = Capture::with_callbacks(
            [CGMouseButton::Right.0],
            Box::new(|_| true),
            Rc::new(move |_| {
                if invalidate_first.replace(false) {
                    recipient_owner.borrow().upgrade().unwrap().reset_handler();
                }
                Some(1)
            }),
            Rc::new(|_| unreachable!()),
        );
        owner.replace(Rc::downgrade(&capture));
        let kind = CGEventType::RightMouseDown;
        let down =
            CGEvent::new_mouse_event(None, kind, CGPoint::new(1.0, 2.0), CGMouseButton::Right)
                .unwrap();
        assert!(!capture.inject(kind, &down));
        assert!(capture.inject(kind, &down));
    }
}
