use super::*;

#[derive(Clone, Default)]
struct Scheduler(Rc<RefCell<Option<ReplayOperation>>>);

impl Scheduler {
    fn queue(&self) -> DeferredEffects {
        let scheduler = self.clone();
        DeferredEffects::with_scheduler(move |drain| {
            assert!(scheduler.0.borrow_mut().replace(drain).is_none());
        })
    }

    fn run(&self) {
        let drain = self.0.borrow_mut().take().expect("scheduled drain");
        drain();
        assert!(self.0.borrow().is_none());
    }
}

#[test]
fn later_turn_delivers_mixed_work_including_reentrant_enqueues_in_fifo_order() {
    let scheduler = Scheduler::default();
    let queue = scheduler.queue();
    let replay = queue.replay_queue();
    let delivered = Rc::new(RefCell::new(Vec::new()));
    assert!(queue.is_idle());

    let earlier_replay = delivered.clone();
    replay(Box::new(move || earlier_replay.borrow_mut().push(1)));
    let action = delivered.clone();
    let reenter = queue.clone();
    assert!(queue.enqueue_action(move || {
        assert!(!reenter.is_idle());
        action.borrow_mut().push(2);
        assert!(reenter.enqueue_action(move || action.borrow_mut().push(4)));
    }));
    let later_replay = delivered.clone();
    replay(Box::new(move || later_replay.borrow_mut().push(3)));
    assert!(!queue.is_idle());
    assert!(delivered.borrow().is_empty());

    scheduler.run();
    assert_eq!(&*delivered.borrow(), &[1, 2, 3, 4]);
    assert!(queue.is_idle());

    let last = delivered.clone();
    let reenter = queue.clone();
    assert!(queue.enqueue_action(move || {
        assert!(!reenter.is_idle());
        last.borrow_mut().push(5);
    }));
    scheduler.run();
    assert_eq!(&*delivered.borrow(), &[1, 2, 3, 4, 5]);
    assert!(queue.is_idle());
}

#[test]
fn replay_survives_owner_teardown_and_actions_remain_closed() {
    let scheduler = Scheduler::default();
    let queue = scheduler.queue();
    let replay = queue.replay_queue();
    let delivered = Rc::new(RefCell::new(Vec::new()));

    let earlier_replay = delivered.clone();
    replay(Box::new(move || earlier_replay.borrow_mut().push(1)));
    assert!(queue.enqueue_action(|| panic!("stale action ran")));
    queue.close_actions();
    assert!(!queue.enqueue_action(|| panic!("late action ran")));
    drop(queue);

    let teardown_replay = delivered.clone();
    replay(Box::new(move || teardown_replay.borrow_mut().push(2)));
    drop(replay);
    assert!(delivered.borrow().is_empty());

    scheduler.run();
    assert_eq!(&*delivered.borrow(), &[1, 2]);
}

#[test]
fn an_action_only_wake_does_not_keep_unowned_work_alive() {
    let scheduler = Scheduler::default();
    let queue = scheduler.queue();
    let action_state = Rc::new(());
    let pending = Rc::downgrade(&action_state);
    assert!(queue.enqueue_action(move || panic!("unowned action ran: {action_state:?}")));
    assert!(pending.upgrade().is_some());
    drop(queue);
    assert!(pending.upgrade().is_none());
    scheduler.run();
}

#[test]
fn dropping_the_queue_inside_an_action_discards_its_unowned_tail() {
    let scheduler = Scheduler::default();
    let queue = scheduler.queue();
    let owner = Rc::new(RefCell::new(Some(queue.clone())));
    let relinquish = owner.clone();
    assert!(queue.enqueue_action(move || drop(relinquish.take())));
    assert!(queue.enqueue_action(|| panic!("unowned action ran")));
    drop(queue);

    scheduler.run();
    assert!(owner.borrow().is_none());
}

#[test]
fn a_pending_action_wake_takes_ownership_when_replay_joins() {
    let scheduler = Scheduler::default();
    let queue = scheduler.queue();
    let delivered = Rc::new(Cell::new(false));
    assert!(queue.enqueue_action(|| panic!("cancelled action ran")));
    let replayed = delivered.clone();
    queue.replay_queue()(Box::new(move || replayed.set(true)));
    queue.cancel_actions();
    drop(queue);
    assert!(!delivered.get());
    scheduler.run();
    assert!(delivered.get());
}

struct WhenDropped(Option<ReplayOperation>);

impl Drop for WhenDropped {
    fn drop(&mut self) {
        self.0.take().unwrap()();
    }
}

#[test]
fn cancellation_and_rejection_release_captures_outside_the_queue_borrow() {
    let scheduler = Scheduler::default();
    let queue = scheduler.queue();
    let delivered = Rc::new(RefCell::new(Vec::new()));
    let action = delivered.clone();
    let reenter = queue.clone();
    let on_drop = WhenDropped(Some(Box::new(move || {
        assert!(reenter.enqueue_action(move || action.borrow_mut().push(1)));
    })));
    assert!(queue.enqueue_action(move || drop(on_drop)));
    queue.cancel_actions();
    scheduler.run();
    assert_eq!(&*delivered.borrow(), &[1]);

    queue.close_actions();
    let replay = queue.replay_queue();
    let recovery = delivered.clone();
    let on_drop = WhenDropped(Some(Box::new(move || {
        replay(Box::new(move || recovery.borrow_mut().push(2)));
    })));
    assert!(!queue.enqueue_action(move || drop(on_drop)));
    scheduler.run();
    assert_eq!(&*delivered.borrow(), &[1, 2]);
}
