use super::*;
use crate::{Direction, Point};

// This fixture allocates kernel events but never installs hooks or injects input.
fn worker() -> Worker {
    let mut matcher = Matcher::default();
    matcher.register(&[Direction::Right], 1).unwrap();
    let mut session = Session::new(
        Options {
            start_distance: 10.,
            turn_distance: 5.,
            time_limit: None,
            idle_limit: None,
            max_points: 256,
            max_directions: 64,
            button: 1,
            pass_through_when_empty: true,
        },
        &matcher,
    )
    .unwrap();
    session.control(Event::Start, 0);
    let origin = Instant::now();
    let raw = unsafe { CreateEventW(null_mut(), 1, 0, std::ptr::null()) };
    assert!(!raw.is_null());
    let (outputs, _) = notification::channel(OBSERVATIONS).unwrap();
    Worker::new(
        session,
        None,
        Arc::new(EventHandle(raw as usize)),
        outputs,
        Arc::new(Diagnostics::new(origin)),
        0,
    )
}
fn pointer(x: f64, time: u32) -> Pointer {
    Pointer {
        point: Point { x, y: 0. },
        modifiers: 0,
        time,
    }
}
fn downs(delivery: &Delivery) -> usize {
    delivery
        .injections
        .iter()
        .filter(|event| {
            matches!(
                event,
                Injection::Mouse {
                    action: MouseAction::Down,
                    ..
                }
            )
        })
        .count()
}

#[test]
fn an_untracked_release_does_not_replace_the_owed_replay_release() {
    for untracked_release in [false, true] {
        let mut worker = worker();
        let down = worker
            .session
            .pointer(MouseAction::Down, pointer(20., 1), 1);
        let release = pointer(20., 2);
        let up = worker.session.pointer(MouseAction::Up, release, 2);
        assert!(down.consume && up.consume);
        assert_eq!(up.injections.len(), 2);
        worker
            .begin_submission(&up, None)
            .store(1, Ordering::Release);
        if untracked_release {
            // The second down passed without obtaining a tracked input target.
            let other_up = worker.session.pointer(MouseAction::Up, pointer(40., 4), 4);
            assert!(!worker.defer(other_up));
        }
        assert_eq!(
            worker.reconcile_submission().map(|close| close.up),
            Some(Injection::Mouse {
                action: MouseAction::Up,
                point: release.point,
                time: release.time,
            })
        );
    }
}

fn stop_with_newer_held_press() -> (Worker, Delivery, Delivery) {
    let mut worker = worker();
    worker.session.pointer(MouseAction::Down, pointer(0., 1), 1);
    worker
        .session
        .pointer(MouseAction::Move, pointer(30., 2), 2);
    worker.finish();
    let (old, _) = worker.pending.pop_front().unwrap();
    assert_eq!(downs(&old), 1);
    let up = worker.session.pointer(MouseAction::Up, pointer(30., 3), 3);
    assert!(up.consume);
    worker.session.policy.enabled = false;
    let mut next = worker
        .session
        .pointer(MouseAction::Down, pointer(40., 4), 4);
    worker.session.defer_passthrough_down(&mut next);
    (worker, old, up)
}

#[test]
fn failed_stop_recovery_restores_a_newer_held_press_once() {
    let (mut worker, old, up) = stop_with_newer_held_press();
    worker.defer(up);
    worker
        .begin_submission(&old, None)
        .store(1, Ordering::Release);
    assert!(matches!(
        worker.reconcile_submission().map(|close| close.up),
        Some(Injection::Mouse {
            action: MouseAction::Up,
            ..
        })
    ));
    worker.submission = Submission::Close(Arc::new(AtomicU32::new(1)));
    assert!(worker.recovery_pending());
    assert!(worker.reconcile_submission().is_none());
    worker.pending.clear();
    worker.finish();
    let (new, _) = worker
        .pending
        .pop_front()
        .expect("a newer held press needs its own final restoration");
    assert_ne!(new.press_id, old.press_id);
    assert_eq!(downs(&new), 1);
    // Reject this final batch. Stop must not retry the same physical press.
    worker.begin_submission(&new, None);
    assert!(worker.reconcile_submission().is_none());
    worker.finish();
    assert!(worker.pending.is_empty());
}

#[test]
fn accepted_old_up_still_allows_a_newer_held_stop_recovery() {
    let (mut worker, old, up) = stop_with_newer_held_press();
    // The closing up completed before an independent worker/queue failure.
    worker
        .begin_submission(&up, None)
        .store(up.injections.len() as u32, Ordering::Release);
    assert!(worker.reconcile_submission().is_none());
    worker.pending.clear();
    worker.finish();
    let (new, _) = worker.pending.pop_front().unwrap();
    assert_ne!(new.press_id, old.press_id);
    assert_eq!(downs(&new), 1);
    worker.finish();
    assert!(worker.pending.is_empty());
}

#[test]
fn an_unconfirmed_release_blocks_newer_recovery_without_another_up() {
    let (mut worker, old, up) = stop_with_newer_held_press();
    worker
        .begin_submission(&old, None)
        .store(1, Ordering::Release);
    let Submission::Delivery(batch) = &mut worker.submission else {
        panic!("missing submission");
    };
    batch.release = PhysicalRelease::Unconfirmed(up.release.unwrap());
    assert!(worker.reconcile_submission().is_none());
    worker.finish();
    assert!(worker.pending.is_empty());
}

#[test]
fn an_empty_terminal_frame_cannot_clear_a_failed_old_close() {
    let mut worker = worker();
    worker.session.pointer(MouseAction::Down, pointer(0., 1), 1);
    let old = worker.session.control(Event::Cancel, 2);
    let up = worker.session.pointer(MouseAction::Up, pointer(0., 3), 3);
    worker.session.policy.enabled = false;
    let mut next = worker
        .session
        .pointer(MouseAction::Down, pointer(40., 4), 4);
    worker.session.defer_passthrough_down(&mut next);
    assert!(
        worker
            .session
            .reconcile_failed(
                old.press_id,
                old.logical_before,
                &old.injections[..1],
                up.release
            )
            .is_some()
    );
    worker.session.replay_close_completed(false);
    worker.error = Some(Error::WorkerStopped);
    worker.finish();
    assert!(
        worker
            .pending
            .iter()
            .all(|(delivery, _)| delivery.injections.is_empty())
    );
    WORKER.with(|slot| *slot.borrow_mut() = Some(worker));
    // No hooks, injector or native input: exercise only empty-frame draining.
    flush();
    let mut worker = WORKER.with(|slot| slot.borrow_mut().take().unwrap());
    assert!(worker.pending.is_empty());
    assert!(worker.session.shutdown(5).injections.is_empty());
}
