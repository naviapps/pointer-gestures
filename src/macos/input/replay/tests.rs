use super::*;
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
struct DeliveredEvent {
    kind: CGEventType,
    location: CGPoint,
    flags: CGEventFlags,
    click_count: i64,
}

impl DeliveredEvent {
    fn from_event(event: &CGEvent) -> Self {
        assert_eq!(
            CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData),
            REPLAY_MARKER
        );
        Self {
            kind: CGEvent::r#type(Some(event)),
            location: CGEvent::location(Some(event)),
            flags: CGEvent::flags(Some(event)),
            click_count: CGEvent::integer_value_field(
                Some(event),
                CGEventField::MouseEventClickState,
            ),
        }
    }
}

#[derive(Default)]
struct Fixture {
    pending: Rc<RefCell<VecDeque<ReplayOperation>>>,
    delivered: Rc<RefCell<Vec<DeliveredEvent>>>,
}

impl Fixture {
    fn open_drag(&self) -> Rc<OrderedDrag> {
        let batch = ReplayBatch::new(1, &[Point::default()], ReplayMode::Open).unwrap();
        let fallback = batch
            .fallback_release(CGEventFlags::MaskCommand, 2)
            .unwrap();
        let post = self.post();
        let drag = OrderedDrag::new(self.queue(), post.clone(), fallback);
        drag.queue_start(move |begin_posting| {
            if begin_posting() {
                batch.post(&post);
            }
        });
        drag
    }

    fn queue(&self) -> ReplayQueue {
        let pending = self.pending.clone();
        Rc::new(move |operation| pending.borrow_mut().push_back(operation))
    }

    fn post(&self) -> Post {
        let delivered = self.delivered.clone();
        Rc::new(move |event| {
            delivered
                .borrow_mut()
                .push(DeliveredEvent::from_event(event))
        })
    }

    fn drain_one(&self) -> bool {
        let operation = self.pending.borrow_mut().pop_front();
        let Some(operation) = operation else {
            return false;
        };
        operation();
        true
    }

    fn drain(&self) {
        while self.drain_one() {}
    }
}

fn physical_event(kind: CGEventType, x: f64, flags: CGEventFlags) -> CFRetained<CGEvent> {
    let event =
        CGEvent::new_mouse_event(None, kind, CGPoint::new(x, 0.0), CGMouseButton::Right).unwrap();
    set_metadata(&event, flags, 3);
    event
}

#[test]
fn batches_preserve_press_metadata_in_the_replayed_native_events() {
    let fixture = Fixture::default();
    let batch = ReplayBatch::new(
        1,
        &[Point::default(), Point { x: 10.0, y: 20.0 }],
        ReplayMode::Complete,
    )
    .unwrap();
    batch.apply_capture(3, CGEventFlags::MaskControl, CGEventFlags::MaskShift);
    batch.post(&fixture.post());

    assert_eq!(
        *fixture.delivered.borrow(),
        [
            DeliveredEvent {
                kind: CGEventType::RightMouseDown,
                location: CGPoint::ZERO,
                flags: CGEventFlags::MaskControl,
                click_count: 3,
            },
            DeliveredEvent {
                kind: CGEventType::RightMouseDragged,
                location: CGPoint::new(10.0, 20.0),
                flags: CGEventFlags::MaskShift,
                click_count: 3,
            },
            DeliveredEvent {
                kind: CGEventType::RightMouseUp,
                location: CGPoint::new(10.0, 20.0),
                flags: CGEventFlags::MaskShift,
                click_count: 3,
            },
        ],
    );
}

#[test]
fn accepted_physical_release_keeps_the_pair_deliverable_after_capture_loss() {
    let fixture = Fixture::default();
    let drag = fixture.open_drag();
    let movement = physical_event(
        CGEventType::RightMouseDragged,
        4.0,
        CGEventFlags::MaskAlternate,
    );
    let release = physical_event(CGEventType::RightMouseUp, 8.0, CGEventFlags::MaskControl);
    drag.movement(&movement);
    let barrier = drag.release(&release).unwrap();
    assert!(drag.lose_ownership().is_none());
    drop(drag);

    let finished = Rc::new(Cell::new(false));
    let signal = finished.clone();
    barrier.on_finish(Box::new(move || signal.set(true)));
    fixture.drain();
    assert!(finished.get());
    assert!(!barrier.is_pending());
    let delivered = fixture.delivered.borrow();
    assert_eq!(delivered.len(), 3);
    assert_eq!(delivered[0].kind, CGEventType::RightMouseDown);
    assert_eq!(delivered[1].kind, CGEventType::RightMouseDragged);
    assert_eq!(delivered[1].location, CGPoint::new(4.0, 0.0));
    assert_eq!(delivered[2].kind, CGEventType::RightMouseUp);
    assert_eq!(delivered[2].location, CGPoint::new(8.0, 0.0));
    assert_eq!(delivered[2].flags, CGEventFlags::MaskControl);
    assert_eq!(delivered[2].click_count, 3);
    assert_eq!(
        CGEvent::integer_value_field(Some(&release), CGEventField::EventSourceUserData),
        0
    );
}

#[test]
fn fallback_release_uses_last_finite_location_and_physical_up_flags() {
    let fixture = Fixture::default();
    let drag = fixture.open_drag();
    drag.movement(&physical_event(
        CGEventType::RightMouseDragged,
        4.0,
        CGEventFlags::MaskShift,
    ));
    drag.movement(&physical_event(
        CGEventType::RightMouseDragged,
        8.0,
        CGEventFlags::MaskAlternate,
    ));
    let release = physical_event(
        CGEventType::RightMouseUp,
        f64::NAN,
        CGEventFlags::MaskControl,
    );
    let barrier = drag.release(&release).unwrap();
    fixture.drain();
    assert!(!barrier.is_pending());

    let delivered = fixture.delivered.borrow();
    assert_eq!(delivered.len(), 3);
    assert_eq!(delivered[1].location, CGPoint::new(4.0, 0.0));
    assert_eq!(
        delivered[2],
        DeliveredEvent {
            kind: CGEventType::RightMouseUp,
            location: CGPoint::new(8.0, 0.0),
            flags: CGEventFlags::MaskControl,
            click_count: 2,
        }
    );
}

#[test]
fn an_unposted_replacement_keeps_predecessor_release_pending() {
    let fixture = Fixture::default();
    let drag = fixture.open_drag();
    assert!(fixture.drain_one());
    let old_release = drag.lose_ownership().unwrap();
    let fallback = continuation_release(1, Point::default(), CGEventFlags::empty(), 1).unwrap();
    let replacement = drag.successor(fallback, old_release.clone());
    let remaining = replacement.lose_ownership().unwrap();
    assert!(Rc::ptr_eq(&remaining, &old_release));
    replacement.queue_start(|_| panic!("a superseded replacement cannot begin posting"));
    fixture.drain();
    assert!(!remaining.is_pending());
    let delivered = fixture.delivered.borrow();
    assert_eq!(delivered.len(), 2);
    assert_eq!(delivered[0].kind, CGEventType::RightMouseDown);
    assert_eq!(delivered[1].kind, CGEventType::RightMouseUp);
}

#[test]
fn capture_loss_during_recipient_validation_prevents_the_down() {
    let fixture = Fixture::default();
    let fallback = continuation_release(1, Point::default(), CGEventFlags::empty(), 1).unwrap();
    let drag = OrderedDrag::new(fixture.queue(), fixture.post(), fallback);
    let capture = drag.clone();
    drag.queue_start(move |begin_posting| {
        assert!(capture.lose_ownership().is_none());
        assert!(!begin_posting());
    });
    fixture.drain();
    assert!(fixture.delivered.borrow().is_empty());
}
