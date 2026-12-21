use pointer_gesture_recognition::{Configuration, Engine, Event, Trace};
use pointer_gesture_rendering::{
    Bounds, Command, CornerStyle, Direction, GeometryError, OverlayState, OverlayTiming,
    OverlayTrace, Point, live_trace,
};
fn trace(x: f64) -> OverlayTrace {
    OverlayTrace::new(
        &[Direction::Right],
        &[Point { x: 0.0, y: 0.0 }, Point { x, y: 0.0 }],
        None,
    )
    .unwrap()
}
#[test]
fn coalesces_and_presents_final_trace_before_hiding() {
    let mut overlay = OverlayState::new(OverlayTiming::new(0.01, 24.0), None, 0);
    assert!(overlay.update(Some(trace(1.0)), 0).changed);
    let pending = overlay.update(Some(trace(2.0)), 1_000_000);
    assert!(!pending.changed);
    assert_eq!(pending.deadline_ns, Some(10_000_000));
    let pending = overlay.update(Some(trace(3.0)), 2_000_000);
    assert_eq!(pending.deadline_ns, Some(10_000_000));
    let final_frame = overlay.update(None, 3_000_000);
    assert_eq!(final_frame.trace, Some(trace(3.0)));
    assert_eq!(final_frame.deadline_ns, Some(23_000_000));
    assert!(!overlay.tick(22_999_999).changed);
    assert!(overlay.tick(23_000_000).trace.is_none());
    assert_eq!(final_frame.trace, Some(trace(3.0))); // owned snapshot
}
#[test]
fn returning_to_presented_geometry_cancels_older_pending_movement() {
    let mut overlay = OverlayState::new(OverlayTiming::new(0.01, 24.0), Some(trace(1.0)), 0);
    let queued = overlay.update(Some(trace(2.0)), 1);
    assert!(!queued.changed);
    assert_eq!(queued.deadline_ns, Some(10_000_000));

    let returned = overlay.update(Some(trace(1.0)), 2);
    assert!(!returned.changed);
    assert_eq!(returned.deadline_ns, None);
    let elapsed = overlay.tick(10_000_000);
    assert!(!elapsed.changed);
    assert_eq!(elapsed.trace, Some(trace(1.0)));
}
#[test]
fn resumed_trace_cancels_hide_and_lag_bypasses_are_rate_limited() {
    let mut overlay = OverlayState::new(OverlayTiming::new(0.01, 2.0), Some(trace(1.0)), 0);
    assert!(overlay.update(Some(trace(10.0)), 1).changed);
    assert!(!overlay.update(Some(trace(20.0)), 2).changed);
    let hide = overlay.update(None, 3);
    assert_eq!(hide.trace, Some(trace(20.0)));
    assert!(!overlay.update(Some(trace(20.0)), 4).changed);
    assert!(overlay.tick(100_000_000).trace.is_some());
    assert!(overlay.update(Some(trace(30.0)), 100_000_001).changed);
}
#[test]
fn direction_changes_are_immediate_and_clocks_never_regress() {
    let mut overlay = OverlayState::new(OverlayTiming::default(), Some(trace(1.0)), 100);
    let next = OverlayTrace::new(
        &[Direction::Down],
        &[Point { x: 0.0, y: 0.0 }, Point { x: 0.0, y: 3.0 }],
        None,
    )
    .unwrap();
    assert!(overlay.update(Some(next), 0).changed);
    assert_eq!(
        overlay.update(None, 0).deadline_ns,
        Some(
            100 + pointer_gesture_recognition::duration_nanoseconds(
                OverlayTiming::default().interval_seconds
            ) * 2
        )
    );
}
#[test]
fn trace_constructor_requires_nonempty_directions_matching_counts_and_finite_points() {
    let directions = &[Direction::Right];
    let origin = Point { x: 0.0, y: 0.0 };
    let end = Point {
        x: f64::MAX,
        y: -f64::MAX,
    };
    let tail = Point {
        x: -f64::MAX,
        y: f64::MAX,
    };
    for points in [&[][..], &[origin]] {
        assert_eq!(
            OverlayTrace::new(&[], points, None),
            Err(GeometryError::Empty)
        );
    }
    for points in [&[origin][..], &[origin, end, tail]] {
        assert_eq!(
            OverlayTrace::new(directions, points, None),
            Err(GeometryError::PointCount)
        );
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for invalid in [Point { x: value, y: 0.0 }, Point { x: 0.0, y: value }] {
            assert_eq!(
                OverlayTrace::new(directions, &[origin, invalid], None),
                Err(GeometryError::NonFinite)
            );
            assert_eq!(
                OverlayTrace::new(directions, &[origin, end], Some(invalid)),
                Err(GeometryError::NonFinite)
            );
        }
    }
    let valid = OverlayTrace::new(directions, &[origin, end], Some(tail)).unwrap();
    assert_eq!(valid.points(), &[origin, end]);
    assert_eq!(valid.tail(), Some(tail));
}

#[test]
fn relative_path_preserves_signed_zero_at_the_stroke_origin() {
    let start = Point { x: -0.0, y: -0.0 };
    let end = Point { x: 4.0, y: -0.0 };
    let trace = OverlayTrace::new(&[Direction::Right], &[start, end], None).unwrap();
    let origin = Point { x: 0.0, y: -0.0 };

    let path = trace
        .path_relative_to(origin, CornerStyle::default())
        .unwrap();
    let Command::Move(point) = path.commands[0] else {
        panic!("A live path must start with a move.");
    };
    assert_eq!(point.x.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(point.y.to_bits(), 0.0_f64.to_bits());
}

#[test]
fn relative_path_matches_planning_with_translated_coordinates() {
    let base = 2.0_f64.powi(56);
    let origin = Point { x: base, y: base };
    let directions = [Direction::Right, Direction::Down];
    let points = [
        origin,
        Point {
            x: base + 32.0,
            y: base,
        },
        Point {
            x: base + 32.0,
            y: base + 32.0,
        },
    ];
    let tail = Point {
        x: base + 48.0,
        y: base + 64.0,
    };
    let translate = |point: Point| Point {
        x: point.x - origin.x,
        y: point.y - origin.y,
    };
    let style = CornerStyle::default();
    let expected = live_trace(
        &directions,
        &points.map(translate),
        Some(translate(tail)),
        style,
    )
    .unwrap();
    let actual = OverlayTrace::new(&directions, &points, Some(tail))
        .unwrap()
        .path_relative_to(origin, style)
        .unwrap();

    // The global coordinates cannot represent the locally rounded cubic controls.
    assert_eq!(actual, expected);
    let control_bits = |commands: &[Command]| {
        commands.iter().find_map(|command| match command {
            Command::Cubic {
                control1, control2, ..
            } => Some([
                control1.x.to_bits(),
                control1.y.to_bits(),
                control2.x.to_bits(),
                control2.y.to_bits(),
            ]),
            _ => None,
        })
    };
    assert_eq!(
        control_bits(&actual.commands).unwrap(),
        control_bits(&expected.commands).unwrap()
    );
}

#[test]
fn relative_path_rejects_overflow_even_for_unused_coordinates() {
    let origin = Point {
        x: 0.0,
        y: -f64::MAX,
    };
    let end = Point {
        x: 1.0,
        y: -f64::MAX,
    };
    let overflow_y = Point {
        x: 1.0,
        y: f64::MAX,
    };
    let overflow_x = Point {
        x: f64::MAX,
        y: 0.0,
    };
    let origin_x = Point {
        x: -f64::MAX,
        y: 0.0,
    };

    for (origin, end, tail) in [
        (origin, overflow_y, None),
        (origin, end, Some(overflow_y)),
        (origin_x, overflow_x, Some(origin_x)),
    ] {
        let trace = OverlayTrace::new(&[Direction::Right], &[origin, end], tail).unwrap();
        assert_eq!(
            trace.path_relative_to(origin, CornerStyle::default()),
            Err(GeometryError::NonFinite)
        );
    }
}

#[test]
fn relative_path_rejects_a_nonfinite_origin() {
    assert_eq!(
        trace(1.0).path_relative_to(
            Point {
                x: f64::NAN,
                y: 0.0
            },
            CornerStyle::default()
        ),
        Err(GeometryError::NonFinite)
    );
}

#[test]
fn normalizes_cadence_and_saturates_hide_deadlines() {
    assert_eq!(
        OverlayTiming::new(f64::INFINITY, -1.0),
        OverlayTiming::default()
    );
    assert_eq!(
        OverlayTiming::new(f64::NAN, f64::NAN),
        OverlayTiming::default()
    );
    let t = trace(1.0);
    assert!(t.intersects(
        Bounds {
            min_x: 2.0,
            min_y: 0.0,
            max_x: 3.0,
            max_y: 1.0
        },
        2.0
    ));
    let mut overlay = OverlayState::new(OverlayTiming::new(0.1, 24.0), Some(t), u64::MAX - 1);
    assert_eq!(
        overlay.update(None, u64::MAX - 1).deadline_ns,
        Some(u64::MAX)
    );
    assert!(overlay.tick(u64::MAX).trace.is_none());
}

#[test]
fn large_finite_lag_uses_distance_without_squaring_overflow() {
    let mut overlay = OverlayState::new(OverlayTiming::new(0.01, 1.0e308), Some(trace(1.0)), 0);
    assert!(overlay.update(Some(trace(1.6e308)), 1).changed);
    assert_eq!(pointer_gesture_rendering::finite_or_zero(-10.0), -10.0);
    assert_eq!(pointer_gesture_rendering::non_negative(f64::NAN), 0.0);
}

#[test]
fn reconfiguration_preserves_pending_geometry_and_anchors_deadlines_to_presentation() {
    let mut state = OverlayState::new(OverlayTiming::new(0.01, 24.0), Some(trace(1.0)), 0);
    state.update(Some(trace(2.0)), 1_000_000);
    let slower = state.reconfigure(OverlayTiming::new(0.02, 24.0), 2_000_000);
    assert!(!slower.changed);
    assert_eq!(slower.trace, Some(trace(1.0)));
    assert_eq!(slower.deadline_ns, Some(20_000_000));
    let faster = state.reconfigure(OverlayTiming::new(0.001, 24.0), 3_000_000);
    assert!(faster.changed);
    assert_eq!(faster.trace, Some(trace(2.0)));
    assert_eq!(faster.deadline_ns, None);
    state.update(None, 3_500_000);
    let hidden = state.reconfigure(OverlayTiming::new(0.0001, 24.0), 4_000_000);
    assert!(hidden.changed && hidden.trace.is_none() && hidden.deadline_ns.is_none());
}

#[test]
fn reconfiguration_never_restarts_final_hide_or_drops_final_geometry() {
    let mut state = OverlayState::new(OverlayTiming::new(0.01, 24.0), Some(trace(1.0)), 0);
    state.update(Some(trace(2.0)), 1_000_000);
    let final_frame = state.update(None, 2_000_000);
    assert_eq!(final_frame.trace, Some(trace(2.0)));
    let slower = state.reconfigure(OverlayTiming::new(0.02, 24.0), 3_000_000);
    assert_eq!(slower.trace, final_frame.trace);
    assert_eq!(slower.deadline_ns, Some(42_000_000));
    let same = state.reconfigure(OverlayTiming::new(0.02, 24.0), 30_000_000);
    assert_eq!(same.deadline_ns, slower.deadline_ns);
    assert!(!same.changed);
    assert!(state.tick(42_000_000).trace.is_none());
}

#[test]
fn reconfiguration_normalizes_timing_clamps_clock_and_reconsiders_lag() {
    let mut state = OverlayState::new(OverlayTiming::new(0.01, 24.0), Some(trace(1.0)), 100);
    state.update(Some(trace(10.0)), 101);
    let lag = state.reconfigure(OverlayTiming::new(0.01, 0.0), 0);
    assert!(lag.changed);
    assert_eq!(lag.trace, Some(trace(10.0)));
    state.update(Some(trace(11.0)), 102);
    let normalized = state.reconfigure(
        OverlayTiming {
            interval_seconds: f64::NAN,

            maximum_point_lag: -1.0,
        },
        0,
    );
    assert_eq!(
        normalized.deadline_ns,
        Some(
            101 + pointer_gesture_recognition::duration_nanoseconds(
                OverlayTiming::default().interval_seconds
            )
        )
    );
    assert_eq!(normalized.trace, lag.trace);
}

#[test]
fn scalar_normalization_preserves_finite_boundaries_and_rejects_nonfinite_values() {
    for value in [
        -f64::MAX,
        -f64::MIN_POSITIVE,
        -f64::from_bits(1),
        0.0,
        f64::from_bits(1),
        f64::MIN_POSITIVE,
        f64::MAX,
    ] {
        assert_eq!(pointer_gesture_rendering::finite_or_zero(value), value);
        assert_eq!(
            pointer_gesture_rendering::non_negative(value),
            value.max(0.0)
        );
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(pointer_gesture_rendering::finite_or_zero(value), 0.0);
        assert_eq!(pointer_gesture_rendering::non_negative(value), 0.0);
    }
}

#[test]
fn clear_discards_pending_movement_and_hide_without_resurrection() {
    for hide_first in [false, true] {
        let mut overlay = OverlayState::new(OverlayTiming::new(0.01, 24.), None, 10);
        let retained = overlay.update(Some(trace(1.)), 10);
        overlay.update(Some(trace(2.)), 11);
        if hide_first {
            overlay.update(None, 12);
        }
        let cleared = overlay.clear(9); // regressing clocks still clamp
        assert!(cleared.changed);
        assert_eq!(cleared.trace, None);
        assert_eq!(cleared.deadline_ns, None);
        assert!(!overlay.clear(13).changed);
        assert_eq!(overlay.tick(u64::MAX).trace, None);
        let resumed = overlay.update(Some(trace(3.)), u64::MAX);
        assert!(resumed.changed);
        assert_eq!(resumed.deadline_ns, None);
        assert_eq!(retained.trace, Some(trace(1.)));
    }
    let mut overlay = OverlayState::new(OverlayTiming::new(0.01, 24.), None, 0);
    overlay.clear(0);
    overlay.update(Some(trace(1.)), 1);
    assert_eq!(
        overlay.update(Some(trace(2.)), 2).deadline_ns,
        Some(10_000_001)
    );
}

#[test]
fn tail_replacement_shares_geometry_preserves_bounds_and_rejects_invalid_values() {
    let original = trace(2.);
    let next = original.with_tail(Some(Point { x: 200., y: 30. })).unwrap();
    let viewport = Bounds {
        min_x: 199.,
        min_y: 29.,
        max_x: 201.,
        max_y: 31.,
    };
    assert_eq!(original.directions().as_ptr(), next.directions().as_ptr());
    assert_eq!(original.points().as_ptr(), next.points().as_ptr());
    assert_eq!(original.tail(), None);
    assert!(next.intersects(viewport, 0.));
    assert!(!original.intersects(viewport, 0.));
    let outside = next.with_tail(Some(Point { x: 180., y: 30. })).unwrap();
    let removed = next.with_tail(None).unwrap();
    assert!(!outside.intersects(viewport, 0.));
    assert!(!removed.intersects(viewport, 0.));
    assert_eq!(removed, original);
    assert_eq!(
        OverlayTrace::new(original.directions(), original.points(), None).unwrap(),
        original
    );
    assert_eq!(
        original.with_tail(Some(Point { x: -0.0, y: 0.0 })).unwrap(),
        original.with_tail(Some(Point { x: 0.0, y: -0.0 })).unwrap()
    );
    assert_ne!(next, original);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(next.with_tail(Some(Point { x: value, y: 0. })).is_err());
    }
    drop(original);
    assert_eq!(next.points().last().unwrap().x, 2.);
    assert!(next.intersects(viewport, 0.));
}

#[test]
fn snapshot_conversion_reuses_matching_directions_and_geometry() {
    let directions = [Direction::Right, Direction::Down];
    let points = [
        Point { x: 0., y: 0. },
        Point { x: 40., y: 0. },
        Point { x: 40., y: 20. },
    ];
    let tail = Point { x: 40., y: 30. };
    let convert = |previous, directions: &[Direction], points: &[Point], tail| {
        OverlayTrace::from_snapshot(previous, true, directions, points, tail)
            .unwrap()
            .unwrap()
    };
    let (first, reused) = convert(None, &directions, &points, None);
    assert!(!reused);
    let (next, reused) = convert(Some(&first), &directions, &points, Some(tail));
    assert!(reused);
    assert_eq!(next.directions().as_ptr(), first.directions().as_ptr());
    assert_eq!(next.points().as_ptr(), first.points().as_ptr());
    assert_eq!(first.tail(), None);
    assert_eq!(next.tail(), Some(tail));
    assert_eq!(convert(Some(&next), &directions, &points, None).0, first);

    let viewport = Bounds {
        min_x: -2.,
        min_y: -1.,
        max_x: 0.5,
        max_y: 1.,
    };
    let mut changed_points = points;
    changed_points[0].x = 2.;
    let changed_directions = [Direction::Left, Direction::Down];
    for (directions, points, shared_directions, intersects) in [
        (&directions, &changed_points, true, false),
        (&changed_directions, &points, false, true),
    ] {
        let (updated, reused) = convert(Some(&first), directions, points, None);
        assert!(!reused);
        assert_eq!(
            updated.directions().as_ptr() == first.directions().as_ptr(),
            shared_directions
        );
        assert_ne!(updated.points().as_ptr(), first.points().as_ptr());
        assert_eq!(updated.directions(), directions);
        assert_eq!(updated.points(), points);
        assert_eq!(updated.intersects(viewport, 0.), intersects);
        assert!(first.intersects(viewport, 0.));
    }
    drop(first);
    assert_eq!(next.directions(), directions);
    assert_eq!(next.points(), points);
}

#[test]
fn snapshot_conversion_distinguishes_hidden_geometry_and_invalid_visible_values() {
    let previous = trace(2.);
    let invalid = Point { x: f64::NAN, y: 0. };
    assert_eq!(
        OverlayTrace::from_snapshot(Some(&previous), false, &[], &[], Some(invalid)),
        Ok(None)
    );
    for (directions, points, tail, expected) in [
        (&[][..], &[][..], None, GeometryError::Empty),
        (
            previous.directions(),
            &[][..],
            None,
            GeometryError::PointCount,
        ),
        (
            previous.directions(),
            &[previous.points()[0], invalid],
            None,
            GeometryError::NonFinite,
        ),
        (
            previous.directions(),
            previous.points(),
            Some(invalid),
            GeometryError::NonFinite,
        ),
        (
            previous.directions(),
            previous.points(),
            Some(Point {
                x: 0.,
                y: f64::INFINITY,
            }),
            GeometryError::NonFinite,
        ),
    ] {
        assert_eq!(
            OverlayTrace::from_snapshot(Some(&previous), true, directions, points, tail),
            Err(expected)
        );
    }
    let (reopened, reused) =
        OverlayTrace::from_snapshot(None, true, previous.directions(), previous.points(), None)
            .unwrap()
            .unwrap();
    assert!(!reused);
    assert_eq!(reopened, previous);
    assert_ne!(reopened.points().as_ptr(), previous.points().as_ptr());
}

#[test]
fn recognition_conversion_shares_engine_storage_and_preserves_endpoint_bounds() {
    let origin = Point { x: 0., y: 0. };
    let endpoint = Point { x: 20., y: 0. };
    let tail = Point { x: 18., y: 3. };
    let extended_endpoint = Point { x: 40., y: 0. };
    let extended_tail = Point { x: 38., y: 3. };

    let [first, tail_only, extended, extended_tail_only] = {
        let mut engine = Engine::new(Configuration {
            start_distance: 10.,
            change_distance: 5.,
            total_duration_ns: 0,
            idle_duration_ns: 0,
            maximum_points: 8,
            maximum_directions: 16,
            button: 1,
            passes_through_empty_matcher: true,
        })
        .unwrap();
        engine.step(Event::Start, 0);
        engine.step(Event::Recording(true), 0);
        engine.step(
            Event::Down {
                button: 1,
                point: origin,
            },
            1,
        );

        let mut previous = None;
        [
            (2, endpoint),
            (3, tail),
            (4, extended_endpoint),
            (5, extended_tail),
        ]
        .map(|(time, point)| {
            let output = engine.step(Event::Move { button: 1, point }, time);
            let rendered = OverlayTrace::from_recognition(previous.as_ref(), &output.trace)
                .unwrap()
                .unwrap();
            assert!(std::ptr::eq(
                rendered.directions(),
                output.trace.directions.as_ref()
            ));
            assert!(std::ptr::eq(
                rendered.points(),
                output.trace.endpoints.as_ref()
            ));
            previous = Some(rendered.clone());
            rendered
        })
    };

    for next in [&tail_only, &extended, &extended_tail_only] {
        assert!(std::ptr::eq(first.directions(), next.directions()));
    }
    assert!(std::ptr::eq(first.points(), tail_only.points()));
    assert!(!std::ptr::eq(first.points(), extended.points()));
    assert!(std::ptr::eq(extended.points(), extended_tail_only.points()));
    assert_eq!(first.tail(), Some(endpoint));
    assert_eq!(tail_only.tail(), Some(tail));
    assert_eq!(extended_tail_only.tail(), Some(extended_tail));

    let old_endpoint_view = Bounds::from_points(&[endpoint]).unwrap();
    let tail_view = Bounds::from_points(&[tail]).unwrap();
    let extended_endpoint_view = Bounds::from_points(&[extended_endpoint]).unwrap();
    assert!(tail_only.intersects(old_endpoint_view, 0.));
    assert!(!first.intersects(tail_view, 0.));
    assert!(tail_only.intersects(tail_view, 0.));
    assert!(!tail_only.intersects(extended_endpoint_view, 0.));
    assert!(extended_tail_only.intersects(extended_endpoint_view, 0.));

    assert_eq!(extended_tail_only.directions(), &[Direction::Right]);
    assert_eq!(extended_tail_only.points(), &[origin, extended_endpoint]);
    assert_eq!(
        extended_tail_only
            .path(CornerStyle::default())
            .unwrap()
            .commands,
        [
            Command::Move(origin),
            Command::Line(Point {
                x: extended_tail.x,
                y: origin.y
            }),
        ]
    );
}

#[test]
fn recognition_conversion_validates_visible_geometry_even_when_storage_matches() {
    let origin = Point { x: 0., y: 0. };
    let invalid = Point { x: f64::NAN, y: 0. };
    let source = Trace {
        visible: true,
        directions: [Direction::Right].into(),
        endpoints: [origin, Point { x: 20., y: 0. }].into(),
        raw_points: [invalid].into(),
        tail: None,
    };
    let previous = OverlayTrace::from_recognition(None, &source)
        .unwrap()
        .unwrap();
    for (mut snapshot, expected) in [
        (
            Trace {
                directions: [].into(),
                ..source.clone()
            },
            GeometryError::Empty,
        ),
        (
            Trace {
                directions: [Direction::Right, Direction::Down].into(),
                ..source.clone()
            },
            GeometryError::PointCount,
        ),
        (
            Trace {
                endpoints: [origin, invalid].into(),
                ..source.clone()
            },
            GeometryError::NonFinite,
        ),
        (
            Trace {
                tail: Some(invalid),
                ..source.clone()
            },
            GeometryError::NonFinite,
        ),
    ] {
        assert_eq!(
            OverlayTrace::from_recognition(Some(&previous), &snapshot),
            Err(expected)
        );
        snapshot.visible = false;
        assert_eq!(
            OverlayTrace::from_recognition(Some(&previous), &snapshot),
            Ok(None)
        );
    }
}
