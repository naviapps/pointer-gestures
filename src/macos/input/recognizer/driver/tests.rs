use super::*;
use crate::{Direction, Failure, InputStage, Matcher, SessionOutcome};
use std::rc::{Rc, Weak};
use std::time::Duration;

const BUTTON: u32 = 2;

#[derive(Clone, Debug, PartialEq)]
enum Notice {
    Select(f64),
    Discard,
    Visible(f64),
    Hidden,
    Replay(Effect),
    Match(u64, Option<u64>),
    Frame(InputStage),
    Deadline(Option<u64>),
    Drop(u64),
}

struct Lease {
    owner: Weak<Fixture>,
    id: u64,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            owner.notice(Notice::Drop(self.id));
        }
    }
}

type Hook = fn(&Fixture, &Notice);

struct Fixture {
    driver: Driver<Lease>,
    weak: Weak<Self>,
    now: Cell<u64>,
    revision: Cell<Option<u64>>,
    selection: Cell<u64>,
    enabled: Cell<bool>,
    fail_expiration: Cell<bool>,
    hook: Cell<Option<Hook>>,
    notices: RefCell<Vec<Notice>>,
}

impl Fixture {
    fn new() -> Rc<Self> {
        let fixture = Rc::new_cyclic(|weak| Self {
            driver: Driver::new(config()).unwrap(),
            weak: weak.clone(),
            now: Cell::new(0),
            revision: Cell::new(Some(1)),
            selection: Cell::new(7),
            enabled: Cell::new(true),
            fail_expiration: Cell::new(false),
            hook: Cell::new(None),
            notices: RefCell::new(Vec::new()),
        });
        fixture.driver.start(fixture.as_ref());
        fixture.notices.take();
        fixture
    }

    fn notice(&self, notice: Notice) {
        self.notices.borrow_mut().push(notice.clone());
        if let Some(hook) = self.hook.get() {
            hook(self, &notice);
        }
    }

    fn input(&self, event: Event) -> bool {
        self.driver.input(self, event, 0)
    }

    fn down(&self, x: f64) -> bool {
        self.input(Event::Down {
            button: BUTTON,
            point: point(x),
        })
    }

    fn move_to(&self, x: f64) -> bool {
        self.input(Event::Move {
            button: BUTTON,
            point: point(x),
        })
    }

    fn up(&self, x: f64) -> bool {
        self.input(Event::Up {
            button: BUTTON,
            point: point(x),
        })
    }
}

impl Host<Lease> for Fixture {
    fn now(&self) -> u64 {
        self.now.get()
    }

    fn ready_revision(&self) -> Option<u64> {
        self.revision.get()
    }

    fn select(&self, point: Point, _modifiers: u32, recording: bool) -> Selection<Lease> {
        let id = self.selection.get();
        let mut matcher = Matcher::default();
        matcher.register(&[Direction::Right], id).unwrap();
        self.notice(Notice::Select(point.x));
        Selection {
            enabled: self.enabled.get(),
            modifiers_satisfied: true,
            matcher: (!recording).then_some(matcher),
            lease: (!recording).then(|| Lease {
                owner: self.weak.clone(),
                id,
            }),
        }
    }

    fn deliver(&self, delivery: Delivery<'_, Lease>) {
        let notice = match delivery {
            Delivery::DiscardVisible => Notice::Discard,
            Delivery::Replay(effect) => Notice::Replay(effect.clone()),
            Delivery::Match(id, lease) => Notice::Match(id, lease.map(|lease| lease.id)),
            Delivery::Trace { status, trace } => {
                let snapshot = self.driver.snapshot();
                assert_eq!(&snapshot.status, status);
                assert_eq!(&snapshot.trace, trace);
                if trace.visible {
                    Notice::Visible(trace.tail.unwrap().x)
                } else {
                    Notice::Hidden
                }
            }
            Delivery::Frame(output) => Notice::Frame(output.stage),
        };
        self.notice(notice);
    }

    fn schedule_expiration(&self, deadline: Option<u64>) -> bool {
        self.notice(Notice::Deadline(deadline));
        deadline.is_none() || !self.fail_expiration.get()
    }
}

fn config() -> Options {
    Options {
        start_distance: 10.0,
        turn_distance: 10.0,
        time_limit: Some(Duration::from_nanos(100)),
        idle_limit: None,
        max_points: 8,
        max_directions: 4,
        button: BUTTON,
        pass_through_when_empty: true,
    }
}

fn point(x: f64) -> Point {
    Point { x, y: 0.0 }
}

#[test]
fn failed_expiration_scheduling_recovers_pending_or_captured_input() {
    for active in [false, true] {
        let host = Fixture::new();
        if active {
            assert!(host.down(0.0));
            assert!(host.move_to(20.0));
        }
        host.notices.take();
        host.fail_expiration.set(true);
        if active {
            let mut updated = config();
            updated.time_limit = Some(Duration::from_nanos(200));
            assert!(
                host.driver
                    .tune(host.as_ref(), updated, false, || {})
                    .unwrap()
            );
        } else {
            assert!(host.down(0.0));
        }
        let output = host.driver.snapshot();
        assert_eq!(output.stage, InputStage::Idle);
        assert_eq!(output.deadline_ns, None);
        assert_eq!(
            output.last_session.unwrap().outcome,
            SessionOutcome::Cancelled
        );
        let notices = host.notices.take();
        let recovery = if active {
            Effect::Release {
                button: BUTTON,
                point: point(20.0),
            }
        } else {
            Effect::Click {
                button: BUTTON,
                point: point(0.0),
            }
        };
        let expected = Notice::Replay(recovery);
        assert_eq!(
            notices.iter().filter(|notice| *notice == &expected).count(),
            1
        );
        assert!(!host.up(20.0));
        host.fail_expiration.set(false);
        assert!(host.down(0.0));
        assert!(host.move_to(20.0));
        assert!(host.up(20.0));
        assert!(host.notices.take().contains(&Notice::Match(7, Some(7))));
    }
}

#[test]
fn final_trace_and_recovery_precede_match_with_the_press_lease() {
    let host = Fixture::new();
    assert!(host.down(0.0));
    assert!(host.move_to(20.0));
    host.selection.set(9);
    host.notices.take();
    assert!(host.up(30.0));
    assert_eq!(
        host.notices.take(),
        [
            Notice::Visible(30.0),
            Notice::Hidden,
            Notice::Replay(Effect::Release {
                button: BUTTON,
                point: point(30.0)
            }),
            Notice::Match(7, Some(7)),
            Notice::Frame(InputStage::Idle),
            Notice::Deadline(None),
            Notice::Drop(7),
        ]
    );
    assert_eq!(
        host.driver.snapshot().last_session.unwrap().outcome,
        SessionOutcome::Matched
    );
}

#[test]
fn final_trace_callback_can_change_recording_without_suppressing_the_match() {
    let host = Fixture::new();
    assert!(host.down(0.0));
    assert!(host.move_to(20.0));
    host.notices.take();
    host.hook.set(Some(|host, notice| {
        if *notice == Notice::Visible(30.0) {
            assert!(host.driver.recording(host, true));
        }
    }));
    assert!(host.up(30.0));
    let notices = host.notices.take();
    assert!(notices.contains(&Notice::Match(7, Some(7))));
    assert!(notices.contains(&Notice::Replay(Effect::Release {
        button: BUTTON,
        point: point(30.0)
    })));
    assert_eq!(
        notices
            .iter()
            .filter(|notice| **notice == Notice::Frame(InputStage::Idle))
            .count(),
        1
    );
    assert!(host.driver.snapshot().status.recording);
}

#[test]
fn a_new_press_from_final_trace_keeps_recovery_and_supersedes_the_old_match() {
    let host = Fixture::new();
    assert!(host.down(0.0));
    assert!(host.move_to(20.0));
    host.notices.take();
    host.selection.set(9);
    host.hook.set(Some(|host, notice| {
        if *notice == Notice::Visible(30.0) {
            assert!(host.down(50.0));
        }
    }));
    assert!(host.up(30.0));
    let notices = host.notices.take();
    assert!(
        !notices
            .iter()
            .any(|notice| matches!(notice, Notice::Match(..)))
    );
    assert!(notices.contains(&Notice::Replay(Effect::Release {
        button: BUTTON,
        point: point(30.0)
    })));
    assert!(notices.contains(&Notice::Drop(7)));
    assert_eq!(host.driver.snapshot().stage, InputStage::Pending);
    assert!(host.move_to(70.0));
    assert!(host.up(80.0));
    assert!(host.notices.take().contains(&Notice::Match(9, Some(9))));
}

#[test]
fn cancel_from_final_trace_hides_the_projection_and_preserves_recovery() {
    let host = Fixture::new();
    assert!(!host.driver.cancel(host.as_ref()));
    assert!(host.notices.take().is_empty());
    assert!(host.down(0.0));
    assert!(host.move_to(20.0));
    host.notices.take();
    host.hook.set(Some(|host, notice| {
        if *notice == Notice::Visible(30.0) {
            assert!(!host.driver.cancel(host));
            assert!(!host.driver.snapshot().trace.visible);
        }
    }));
    assert!(host.up(30.0));
    assert!(!host.driver.snapshot().trace.visible);
    assert_eq!(
        host.notices.take(),
        [
            Notice::Visible(30.0),
            Notice::Frame(InputStage::Idle),
            Notice::Deadline(None),
            Notice::Replay(Effect::Release {
                button: BUTTON,
                point: point(30.0)
            }),
            Notice::Drop(7),
        ]
    );
}

#[test]
fn older_replacement_passes_through_if_recovery_admits_a_newer_press() {
    let host = Fixture::new();
    assert!(host.down(0.0));
    host.notices.take();
    host.selection.set(9);
    host.hook.set(Some(|host, notice| {
        if matches!(notice, Notice::Replay(Effect::Click { .. })) {
            host.hook.set(None);
            assert!(host.down(30.0));
        }
    }));
    assert!(!host.down(15.0));
    let notices = host.notices.take();
    assert!(notices.contains(&Notice::Select(30.0)));
    assert!(!notices.contains(&Notice::Select(15.0)));
    assert_eq!(
        host.driver.snapshot().last_session.unwrap().outcome,
        SessionOutcome::Superseded
    );
    assert!(host.move_to(50.0));
    assert!(host.up(60.0));
    assert!(host.notices.take().contains(&Notice::Match(9, Some(9))));
}

#[test]
fn rejected_press_releases_the_selection_and_never_reuses_its_matcher() {
    let host = Fixture::new();
    assert!(host.down(0.0));
    host.selection.set(9);
    host.enabled.set(false);
    host.hook.set(Some(|host, notice| {
        if *notice == Notice::Drop(9) {
            let snapshot = host.driver.snapshot();
            assert_eq!(snapshot.stage, InputStage::Idle);
            assert_eq!(snapshot.status.failure, Some(Failure::Disabled));
        }
    }));
    assert!(!host.down(30.0));
    assert!(host.notices.take().contains(&Notice::Drop(9)));
    host.enabled.set(true);
    host.selection.set(10);
    assert!(host.down(40.0));
    assert!(host.move_to(60.0));
    host.hook.set(None);
    assert!(host.up(70.0));
    assert!(host.notices.take().contains(&Notice::Match(10, Some(10))));
}

#[test]
fn stop_and_restart_during_selection_abandons_the_lease_outside_core_state() {
    let host = Fixture::new();
    host.hook.set(Some(|host, notice| match notice {
        Notice::Select(_) => {
            host.revision.set(None);
            host.driver.stop(host);
            host.revision.set(Some(2));
            host.driver.start(host);
        }
        Notice::Drop(7) => {
            assert!(host.driver.recording(host, true));
        }
        _ => {}
    }));
    assert!(!host.down(0.0));
    assert!(host.notices.take().contains(&Notice::Drop(7)));
    let snapshot = host.driver.snapshot();
    assert_eq!(snapshot.stage, InputStage::Idle);
    assert!(snapshot.status.ready);
    assert!(snapshot.status.recording);
}

#[test]
fn snapshots_leave_deadlines_alone_and_tuning_resets_them_before_expiry() {
    let host = Fixture::new();
    assert!(host.down(0.0));
    assert_eq!(host.driver.snapshot().deadline_ns, Some(100));
    host.notices.take();
    host.now.set(101);
    assert_eq!(host.driver.snapshot().deadline_ns, Some(100));
    assert!(host.notices.take().is_empty());
    assert!(
        !host
            .driver
            .tune(host.as_ref(), config(), false, || unreachable!())
            .unwrap()
    );
    assert!(host.notices.take().is_empty());
    assert!(
        host.driver
            .tune(
                host.as_ref(),
                Options {
                    time_limit: Some(Duration::from_nanos(50)),
                    ..config()
                },
                false,
                || {},
            )
            .unwrap()
    );
    assert_eq!(host.driver.snapshot().deadline_ns, Some(151));
    assert!(host.notices.take().contains(&Notice::Deadline(Some(151))));
    host.hook.set(Some(|host, notice| {
        if *notice == Notice::Drop(7) {
            assert!(host.driver.recording(host, true));
        }
    }));
    host.now.set(151);
    host.driver.tick(host.as_ref());
    assert!(host.notices.take().contains(&Notice::Replay(Effect::Click {
        button: BUTTON,
        point: point(0.0)
    })));
    let snapshot = host.driver.snapshot();
    assert_eq!(snapshot.deadline_ns, None);
    assert_eq!(snapshot.status.failure, Some(Failure::Expired));
    assert!(snapshot.status.recording);
}
